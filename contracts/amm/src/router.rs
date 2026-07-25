//! UniswapV2-style periphery router over [`Factory`](crate::factory::Factory)
//! and [`Pair`](crate::pair::Pair): ratio-preserving liquidity provision,
//! slippage- and deadline-protected single- and multi-hop swaps.
//!
//! # Token flow
//!
//! The [`Pair`] always pulls tokens from **its caller** via CEP-18
//! `transfer_from`. When the router is that caller, the pair pulls from the
//! router, so every mutating entry point here follows the same model:
//!
//! 1. pull the exact input from the user (`transfer_from(user -> router)`,
//!    requires the user's prior CEP-18 approval **for the router**),
//! 2. approve the pair for exactly that amount (approval from the router's
//!    own context),
//! 3. call the pair, which pulls from the router and pays out directly to the
//!    final recipient (`to` on the last hop, the router on intermediate hops).
//!
//! For [`Router::remove_liquidity`] the pair *is* its own CEP-18 LP token, so
//! the router pulls LP with `pair.transfer_from(user -> router)` (user must
//! approve the router on the LP token), then burns as the caller with the
//! payout sent directly to `to`.
//!
//! Exact amounts are approved and pulled every time, so the router never
//! retains token balances or dangling allowances.
use crate::factory::FactoryContractRef;
use crate::pair::{PairContractRef, SWAP_FEE_BPS};
use cascade_common::errors::Error;
use cascade_common::math::{get_amount_in, mul_div};
use odra::casper_types::U256;
use odra::prelude::*;
use odra::ContractRef;
use odra_modules::cep18_token::Cep18ContractRef;

/// Periphery router for the Cascade AMM.
#[odra::module]
pub struct Router {
    factory: Var<Address>,
}

#[odra::module]
impl Router {
    /// Initializes the router against the [`Factory`](crate::factory::Factory)
    /// registry at `factory`.
    pub fn init(&mut self, factory: Address) {
        self.factory.set(factory);
    }

    /// Address of the factory registry this router resolves pairs through.
    pub fn factory(&self) -> Address {
        self.factory.get_or_revert_with(Error::InvalidToken)
    }

    /// Adds liquidity to the `(token_a, token_b)` pair, preserving the current
    /// reserve ratio (UniswapV2 `_addLiquidity`), and mints LP to `to`.
    ///
    /// If the pool is empty both desired amounts are used. Otherwise the
    /// router quotes `amount_b_optimal` for `amount_a_desired`; if it fits
    /// within `amount_b_desired` it is used (must be `>= amount_b_min`),
    /// otherwise the symmetric `amount_a_optimal` is used (must be
    /// `>= amount_a_min`). Returns `(amount_a, amount_b, lp_minted)`.
    ///
    /// Reverts with [`Error::Expired`] past `deadline`,
    /// [`Error::InvalidToken`] when no pair is registered and
    /// [`Error::InsufficientOutput`] when the ratio-preserving amount falls
    /// below the corresponding minimum.
    #[allow(clippy::too_many_arguments)]
    pub fn add_liquidity(
        &mut self,
        token_a: Address,
        token_b: Address,
        amount_a_desired: U256,
        amount_b_desired: U256,
        amount_a_min: U256,
        amount_b_min: U256,
        to: Address,
        deadline: u64,
    ) -> (U256, U256, U256) {
        self.assert_not_expired(deadline);
        let pair = self.pair_for(token_a, token_b);
        let mut pair_ref = PairContractRef::new(self.env(), pair);
        let a_is_token0 = pair_ref.token0() == token_a;
        let (reserve0, reserve1) = pair_ref.get_reserves();
        let (reserve_a, reserve_b) = orient(a_is_token0, reserve0, reserve1);
        let (amount_a, amount_b) = self.optimal_amounts(
            reserve_a,
            reserve_b,
            amount_a_desired,
            amount_b_desired,
            amount_a_min,
            amount_b_min,
        );
        self.pull_and_approve(token_a, amount_a, pair);
        self.pull_and_approve(token_b, amount_b, pair);
        let (amount0, amount1) = orient(a_is_token0, amount_a, amount_b);
        let lp_minted = pair_ref.add_liquidity(amount0, amount1, to);
        (amount_a, amount_b, lp_minted)
    }

    /// Burns `lp` of the `(token_a, token_b)` pair's LP token (pulled from the
    /// caller — requires prior LP approval for the router) and pays the
    /// proportional reserves directly to `to`. Returns `(amount_a, amount_b)`.
    ///
    /// Reverts with [`Error::Expired`] past `deadline`,
    /// [`Error::InvalidToken`] when no pair is registered and
    /// [`Error::InsufficientOutput`] when either payout is below its minimum.
    #[allow(clippy::too_many_arguments)]
    pub fn remove_liquidity(
        &mut self,
        token_a: Address,
        token_b: Address,
        lp: U256,
        amount_a_min: U256,
        amount_b_min: U256,
        to: Address,
        deadline: u64,
    ) -> (U256, U256) {
        self.assert_not_expired(deadline);
        let pair = self.pair_for(token_a, token_b);
        let caller = self.env().caller();
        let router = self.env().self_address();
        let mut pair_ref = PairContractRef::new(self.env(), pair);
        // The pair is its own LP token: pull the LP, then burn as the caller.
        pair_ref.transfer_from(&caller, &router, &lp);
        let (amount0, amount1) = pair_ref.remove_liquidity(lp, to);
        let a_is_token0 = pair_ref.token0() == token_a;
        let (amount_a, amount_b) = orient(a_is_token0, amount0, amount1);
        if amount_a < amount_a_min || amount_b < amount_b_min {
            self.env().revert(Error::InsufficientOutput);
        }
        (amount_a, amount_b)
    }

    /// Swaps an exact `amount_in` of `path[0]` along `path` (every consecutive
    /// token pair must be registered in the factory), paying the final output
    /// token to `to`. Returns the final output amount.
    ///
    /// Reverts with [`Error::Expired`] past `deadline`,
    /// [`Error::InvalidToken`] for a path shorter than 2 tokens or a missing
    /// pair, and [`Error::InsufficientOutput`] when the final output is below
    /// `amount_out_min`.
    pub fn swap_exact_in(
        &mut self,
        amount_in: U256,
        amount_out_min: U256,
        path: Vec<Address>,
        to: Address,
        deadline: u64,
    ) -> U256 {
        self.assert_not_expired(deadline);
        self.assert_valid_path(&path);
        self.pull_from_caller(path[0], amount_in);
        let amount_out = self.execute_swaps(&path, amount_in, to);
        if amount_out < amount_out_min {
            self.env().revert(Error::InsufficientOutput);
        }
        amount_out
    }

    /// Swaps the minimum input of `path[0]` required to deliver exactly
    /// `amount_out` of the final path token to `to` (hop inputs computed
    /// backwards with [`get_amount_in`]). Returns the input amount spent.
    ///
    /// Reverts with [`Error::Expired`] past `deadline`,
    /// [`Error::InvalidToken`] for a short path or missing pair,
    /// [`Error::ZeroAmount`] for a zero target,
    /// [`Error::InsufficientLiquidity`] when the target exceeds what any hop's
    /// reserves can deliver, and [`Error::InsufficientOutput`] when the
    /// required input exceeds `amount_in_max` (excessive-input slippage).
    pub fn swap_exact_out(
        &mut self,
        amount_out: U256,
        amount_in_max: U256,
        path: Vec<Address>,
        to: Address,
        deadline: u64,
    ) -> U256 {
        self.assert_not_expired(deadline);
        self.assert_valid_path(&path);
        if amount_out.is_zero() {
            self.env().revert(Error::ZeroAmount);
        }
        let amount_in = self.required_input(&path, amount_out);
        if amount_in > amount_in_max {
            self.env().revert(Error::InsufficientOutput);
        }
        self.pull_from_caller(path[0], amount_in);
        let received = self.execute_swaps(&path, amount_in, to);
        // Defense-in-depth: the ceil in `get_amount_in` guarantees this holds.
        if received < amount_out {
            self.env().revert(Error::InsufficientOutput);
        }
        amount_in
    }

    /// Ratio quote: the amount of token B equivalent to `amount_a` at reserves
    /// `(reserve_a, reserve_b)` — `amount_a * reserve_b / reserve_a`.
    ///
    /// Reverts with [`Error::InsufficientLiquidity`] on an empty reserve and
    /// [`Error::Overflow`] if the quote exceeds `U256::MAX`.
    pub fn quote(&self, amount_a: U256, reserve_a: U256, reserve_b: U256) -> U256 {
        if reserve_a.is_zero() || reserve_b.is_zero() {
            self.env().revert(Error::InsufficientLiquidity);
        }
        mul_div(amount_a, reserve_b, reserve_a).unwrap_or_revert_with(self, Error::Overflow)
    }
}

impl Router {
    /// Reverts with [`Error::Expired`] when `deadline` is in the past
    /// (block time is in milliseconds, matching `env.get_block_time()`).
    fn assert_not_expired(&self, deadline: u64) {
        if deadline < self.env().get_block_time() {
            self.env().revert(Error::Expired);
        }
    }

    /// A swap path needs at least an input and an output token.
    fn assert_valid_path(&self, path: &[Address]) {
        if path.len() < 2 {
            self.env().revert(Error::InvalidToken);
        }
    }

    /// Resolves the registered pair for `(token_a, token_b)` (either order),
    /// reverting with [`Error::InvalidToken`] when none exists.
    fn pair_for(&self, token_a: Address, token_b: Address) -> Address {
        FactoryContractRef::new(self.env(), self.factory())
            .get_pair(token_a, token_b)
            .unwrap_or_revert_with(self, Error::InvalidToken)
    }

    /// UniswapV2 `_addLiquidity`: chooses the deposit amounts that preserve
    /// the current reserve ratio within the desired/min bounds.
    fn optimal_amounts(
        &self,
        reserve_a: U256,
        reserve_b: U256,
        amount_a_desired: U256,
        amount_b_desired: U256,
        amount_a_min: U256,
        amount_b_min: U256,
    ) -> (U256, U256) {
        if reserve_a.is_zero() && reserve_b.is_zero() {
            return (amount_a_desired, amount_b_desired);
        }
        let amount_b_optimal = self.quote(amount_a_desired, reserve_a, reserve_b);
        if amount_b_optimal <= amount_b_desired {
            if amount_b_optimal < amount_b_min {
                self.env().revert(Error::InsufficientOutput);
            }
            return (amount_a_desired, amount_b_optimal);
        }
        // amount_b_optimal > amount_b_desired implies the symmetric quote
        // fits: amount_a_optimal <= amount_a_desired.
        let amount_a_optimal = self.quote(amount_b_desired, reserve_b, reserve_a);
        if amount_a_optimal < amount_a_min {
            self.env().revert(Error::InsufficientOutput);
        }
        (amount_a_optimal, amount_b_desired)
    }

    /// Pulls `amount` of `token` from the calling user into the router.
    fn pull_from_caller(&mut self, token: Address, amount: U256) {
        let caller = self.env().caller();
        let router = self.env().self_address();
        Cep18ContractRef::new(self.env(), token).transfer_from(&caller, &router, &amount);
    }

    /// Pulls `amount` of `token` from the user and approves `pair` to pull
    /// exactly that amount from the router.
    fn pull_and_approve(&mut self, token: Address, amount: U256, pair: Address) {
        self.pull_from_caller(token, amount);
        Cep18ContractRef::new(self.env(), token).approve(&pair, &amount);
    }

    /// Executes the hops of `path` starting from `amount_in` already held by
    /// the router. Intermediate outputs return to the router; the final hop
    /// pays `to` directly. Returns the final output amount.
    fn execute_swaps(&mut self, path: &[Address], amount_in: U256, to: Address) -> U256 {
        let router = self.env().self_address();
        let last_hop = path.len() - 2;
        let mut current = amount_in;
        for (hop, window) in path.windows(2).enumerate() {
            let (token_in, token_out) = (window[0], window[1]);
            let pair = self.pair_for(token_in, token_out);
            let recipient = if hop == last_hop { to } else { router };
            Cep18ContractRef::new(self.env(), token_in).approve(&pair, &current);
            current = PairContractRef::new(self.env(), pair)
                .swap(current, token_in, U256::zero(), recipient);
        }
        current
    }

    /// Walks `path` backwards computing the input each hop requires to deliver
    /// `amount_out` at the end, at current reserves ([`get_amount_in`], exact
    /// ceiling). Reverts with [`Error::InsufficientLiquidity`] when a hop
    /// cannot deliver its target (empty reserve or target >= reserve_out).
    fn required_input(&self, path: &[Address], amount_out: U256) -> U256 {
        let mut required = amount_out;
        for window in path.windows(2).rev() {
            let (token_in, token_out) = (window[0], window[1]);
            let pair = self.pair_for(token_in, token_out);
            let pair_ref = PairContractRef::new(self.env(), pair);
            let (reserve0, reserve1) = pair_ref.get_reserves();
            let (reserve_in, reserve_out) =
                orient(pair_ref.token0() == token_in, reserve0, reserve1);
            required = get_amount_in(required, reserve_in, reserve_out, SWAP_FEE_BPS)
                .unwrap_or_revert_with(self, Error::InsufficientLiquidity);
        }
        required
    }
}

/// Maps a `(value0, value1)` pair stored in canonical token0/token1 order to
/// the caller's `(a, b)` orientation (and back — the mapping is an involution).
#[inline]
fn orient(a_is_token0: bool, value0: U256, value1: U256) -> (U256, U256) {
    if a_is_token0 {
        (value0, value1)
    } else {
        (value1, value0)
    }
}

#[cfg(test)]
mod tests {
    use super::{Router, RouterHostRef, RouterInitArgs};
    use crate::factory::{Factory, FactoryHostRef, FactoryInitArgs};
    use crate::pair::{Pair, PairHostRef, PairInitArgs, SWAP_FEE_BPS};
    use cascade_common::errors::Error;
    use cascade_common::math::{get_amount_in, get_amount_out, sqrt};
    use mock_token::mock_token::{MockToken, MockTokenHostRef, MockTokenInitArgs};
    use odra::casper_types::U256;
    use odra::host::{Deployer, HostEnv};
    use odra::prelude::*;

    const SUPPLY: u64 = 1_000_000_000_000;
    /// Far-future deadline for happy paths (block time starts at 0 ms).
    const DEADLINE: u64 = u64::MAX;

    fn deploy_token(env: &HostEnv, name: &str, symbol: &str) -> MockTokenHostRef {
        MockToken::deploy(
            env,
            MockTokenInitArgs {
                name: name.to_string(),
                symbol: symbol.to_string(),
                decimals: 9,
                initial_supply: SUPPLY.into(),
            },
        )
    }

    /// Deploys a `Pair` in canonical sorted order and registers it.
    fn register_pair(
        env: &HostEnv,
        factory: &mut FactoryHostRef,
        a: Address,
        b: Address,
    ) -> PairHostRef {
        let (token0, token1) = if a < b { (a, b) } else { (b, a) };
        let pair = Pair::deploy(
            env,
            PairInitArgs {
                token0,
                token1,
                factory: factory.address(),
            },
        );
        factory.create_pair(a, b, pair.address());
        pair
    }

    /// Factory + router + two tokens + registered A/B pair. Account 0 holds
    /// the full supply of both tokens and has approved the ROUTER (never the
    /// pair directly).
    fn setup() -> (
        HostEnv,
        RouterHostRef,
        MockTokenHostRef,
        MockTokenHostRef,
        PairHostRef,
    ) {
        let env = odra_test::env();
        let mut factory = Factory::deploy(
            &env,
            FactoryInitArgs {
                admin: env.get_account(0),
            },
        );
        let router = Router::deploy(
            &env,
            RouterInitArgs {
                factory: factory.address(),
            },
        );
        let mut token_a = deploy_token(&env, "Token A", "TKA");
        let mut token_b = deploy_token(&env, "Token B", "TKB");
        let pair = register_pair(&env, &mut factory, token_a.address(), token_b.address());
        token_a.approve(&router.address(), &U256::from(SUPPLY));
        token_b.approve(&router.address(), &U256::from(SUPPLY));
        (env, router, token_a, token_b, pair)
    }

    /// Setup + first liquidity `(r_a, r_b)` added through the router.
    fn seeded(
        r_a: u64,
        r_b: u64,
    ) -> (
        HostEnv,
        RouterHostRef,
        MockTokenHostRef,
        MockTokenHostRef,
        PairHostRef,
        U256,
    ) {
        let (env, mut router, token_a, token_b, pair) = setup();
        let (.., lp) = router.add_liquidity(
            token_a.address(),
            token_b.address(),
            U256::from(r_a),
            U256::from(r_b),
            U256::zero(),
            U256::zero(),
            env.get_account(0),
            DEADLINE,
        );
        (env, router, token_a, token_b, pair, lp)
    }

    /// Factory + router + three tokens with registered A/B and B/C pairs,
    /// both seeded 100_000/100_000 through the router by account 0.
    fn setup_abc() -> (
        HostEnv,
        RouterHostRef,
        MockTokenHostRef,
        MockTokenHostRef,
        MockTokenHostRef,
    ) {
        let env = odra_test::env();
        let mut factory = Factory::deploy(
            &env,
            FactoryInitArgs {
                admin: env.get_account(0),
            },
        );
        let mut router = Router::deploy(
            &env,
            RouterInitArgs {
                factory: factory.address(),
            },
        );
        let mut token_a = deploy_token(&env, "Token A", "TKA");
        let mut token_b = deploy_token(&env, "Token B", "TKB");
        let mut token_c = deploy_token(&env, "Token C", "TKC");
        register_pair(&env, &mut factory, token_a.address(), token_b.address());
        register_pair(&env, &mut factory, token_b.address(), token_c.address());
        for token in [&mut token_a, &mut token_b, &mut token_c] {
            token.approve(&router.address(), &U256::from(SUPPLY));
        }
        let seed = U256::from(100_000u64);
        for (x, y) in [
            (token_a.address(), token_b.address()),
            (token_b.address(), token_c.address()),
        ] {
            router.add_liquidity(
                x,
                y,
                seed,
                seed,
                U256::zero(),
                U256::zero(),
                env.get_account(0),
                DEADLINE,
            );
        }
        (env, router, token_a, token_b, token_c)
    }

    /// Reserves of `pair` in `(token_a, token_b)` orientation.
    fn reserves_ab(pair: &PairHostRef, token_a: Address) -> (U256, U256) {
        let (r0, r1) = pair.get_reserves();
        if pair.token0() == token_a {
            (r0, r1)
        } else {
            (r1, r0)
        }
    }

    // --- add_liquidity ---

    #[test]
    fn first_add_liquidity_uses_desired_amounts_and_mints_lp() {
        let (env, router, token_a, token_b, pair, lp) = seeded(10_000, 40_000);
        let provider = env.get_account(0);
        assert_eq!(lp, sqrt(U256::from(400_000_000u64)) - U256::from(1_000u64));
        assert_eq!(pair.balance_of(&provider), lp);
        assert_eq!(
            reserves_ab(&pair, token_a.address()),
            (U256::from(10_000u64), U256::from(40_000u64))
        );
        // The user paid, the pair holds the tokens, the router keeps nothing.
        assert_eq!(token_a.balance_of(&provider), U256::from(SUPPLY - 10_000));
        assert_eq!(token_b.balance_of(&provider), U256::from(SUPPLY - 40_000));
        assert_eq!(token_a.balance_of(&router.address()), U256::zero());
        assert_eq!(token_b.balance_of(&router.address()), U256::zero());
        assert_eq!(token_a.balance_of(&pair.address()), U256::from(10_000u64));
        assert_eq!(token_b.balance_of(&pair.address()), U256::from(40_000u64));
    }

    #[test]
    fn second_add_liquidity_trims_excess_b_to_preserve_ratio() {
        let (env, mut router, token_a, token_b, pair, _) = seeded(10_000, 40_000);
        // Desired B (30_000) exceeds the 1:4 ratio for A=5_000 -> trim to 20_000.
        let (amount_a, amount_b, lp) = router.add_liquidity(
            token_a.address(),
            token_b.address(),
            U256::from(5_000u64),
            U256::from(30_000u64),
            U256::from(5_000u64),
            U256::from(15_000u64),
            env.get_account(1),
            DEADLINE,
        );
        assert_eq!((amount_a, amount_b), (U256::from(5_000u64), U256::from(20_000u64)));
        // 50% of the 20_000 initial total LP.
        assert_eq!(lp, U256::from(10_000u64));
        assert_eq!(pair.balance_of(&env.get_account(1)), lp);
        assert_eq!(
            reserves_ab(&pair, token_a.address()),
            (U256::from(15_000u64), U256::from(60_000u64))
        );
        // Only the trimmed amount left the user's balance.
        assert_eq!(
            token_b.balance_of(&env.get_account(0)),
            U256::from(SUPPLY - 40_000 - 20_000)
        );
    }

    #[test]
    fn second_add_liquidity_trims_excess_a_symmetrically() {
        let (env, mut router, token_a, token_b, _pair, _) = seeded(10_000, 40_000);
        // Desired A (5_000) exceeds the ratio for B=10_000 -> trim A to 2_500.
        let (amount_a, amount_b, _) = router.add_liquidity(
            token_a.address(),
            token_b.address(),
            U256::from(5_000u64),
            U256::from(10_000u64),
            U256::from(2_500u64),
            U256::from(10_000u64),
            env.get_account(0),
            DEADLINE,
        );
        assert_eq!((amount_a, amount_b), (U256::from(2_500u64), U256::from(10_000u64)));
    }

    #[test]
    fn add_liquidity_below_min_reverts_on_both_branches() {
        let (env, mut router, token_a, token_b, pair, _) = seeded(10_000, 40_000);
        let to = env.get_account(0);
        // Trimmed B would be 20_000 < min 20_001.
        assert_eq!(
            router.try_add_liquidity(
                token_a.address(),
                token_b.address(),
                U256::from(5_000u64),
                U256::from(30_000u64),
                U256::zero(),
                U256::from(20_001u64),
                to,
                DEADLINE,
            ),
            Err(Error::InsufficientOutput.into())
        );
        // Trimmed A would be 2_500 < min 3_000.
        assert_eq!(
            router.try_add_liquidity(
                token_a.address(),
                token_b.address(),
                U256::from(5_000u64),
                U256::from(10_000u64),
                U256::from(3_000u64),
                U256::zero(),
                to,
                DEADLINE,
            ),
            Err(Error::InsufficientOutput.into())
        );
        // Nothing moved.
        assert_eq!(
            reserves_ab(&pair, token_a.address()),
            (U256::from(10_000u64), U256::from(40_000u64))
        );
    }

    #[test]
    fn add_liquidity_unregistered_pair_reverts() {
        let (env, mut router, token_a, _token_b, _pair, _) = seeded(10_000, 10_000);
        let stranger = deploy_token(&env, "Token X", "TKX");
        assert_eq!(
            router.try_add_liquidity(
                token_a.address(),
                stranger.address(),
                U256::from(1_000u64),
                U256::from(1_000u64),
                U256::zero(),
                U256::zero(),
                env.get_account(0),
                DEADLINE,
            ),
            Err(Error::InvalidToken.into())
        );
    }

    #[test]
    fn expired_deadline_reverts_everywhere() {
        let (env, mut router, token_a, token_b, _pair, lp) = seeded(10_000, 10_000);
        env.advance_block_time(1_000);
        let (a, b) = (token_a.address(), token_b.address());
        let to = env.get_account(0);
        let one = U256::one();
        let expired = 999u64;
        assert_eq!(
            router.try_add_liquidity(a, b, one, one, one, one, to, expired),
            Err(Error::Expired.into())
        );
        assert_eq!(
            router.try_remove_liquidity(a, b, lp, one, one, to, expired),
            Err(Error::Expired.into())
        );
        assert_eq!(
            router.try_swap_exact_in(one, one, vec![a, b], to, expired),
            Err(Error::Expired.into())
        );
        assert_eq!(
            router.try_swap_exact_out(one, one, vec![a, b], to, expired),
            Err(Error::Expired.into())
        );
        // The current block time itself is still accepted.
        router.swap_exact_in(U256::from(100u64), U256::zero(), vec![a, b], to, 1_000);
    }

    // --- remove_liquidity ---

    #[test]
    fn remove_liquidity_pays_at_least_mins_to_recipient() {
        let (env, mut router, token_a, token_b, mut pair, lp) = seeded(10_000, 10_000);
        assert_eq!(lp, U256::from(9_000u64));
        let recipient = env.get_account(2);
        // The router must be approved on the LP token (the pair itself).
        pair.approve(&router.address(), &lp);
        let half = U256::from(4_500u64);
        let (out_a, out_b) = router.remove_liquidity(
            token_a.address(),
            token_b.address(),
            half,
            U256::from(4_500u64),
            U256::from(4_500u64),
            recipient,
            DEADLINE,
        );
        // 4_500 / 10_000 total LP => 45% of both 10_000 reserves.
        assert_eq!((out_a, out_b), (half, half));
        assert_eq!(token_a.balance_of(&recipient), half);
        assert_eq!(token_b.balance_of(&recipient), half);
        assert_eq!(pair.balance_of(&env.get_account(0)), half);
        assert_eq!(pair.balance_of(&router.address()), U256::zero());
        assert_eq!(
            reserves_ab(&pair, token_a.address()),
            (U256::from(5_500u64), U256::from(5_500u64))
        );
    }

    #[test]
    fn remove_liquidity_below_min_reverts_and_rolls_back() {
        let (env, mut router, token_a, token_b, mut pair, lp) = seeded(10_000, 10_000);
        let provider = env.get_account(0);
        pair.approve(&router.address(), &lp);
        // 4_500 LP pays exactly 4_500 of each: min 4_501 must revert.
        assert_eq!(
            router.try_remove_liquidity(
                token_a.address(),
                token_b.address(),
                U256::from(4_500u64),
                U256::from(4_501u64),
                U256::zero(),
                provider,
                DEADLINE,
            ),
            Err(Error::InsufficientOutput.into())
        );
        // The whole call rolled back: LP untouched, reserves intact.
        assert_eq!(pair.balance_of(&provider), lp);
        assert_eq!(
            reserves_ab(&pair, token_a.address()),
            (U256::from(10_000u64), U256::from(10_000u64))
        );
    }

    // --- swap_exact_in ---

    #[test]
    fn swap_exact_in_single_hop_pays_formula_output() {
        let (env, mut router, token_a, token_b, pair, _) = seeded(10_000, 10_000);
        let recipient = env.get_account(1);
        let amount_in = U256::from(1_000u64);
        let expected = get_amount_out(
            amount_in,
            U256::from(10_000u64),
            U256::from(10_000u64),
            SWAP_FEE_BPS,
        )
        .unwrap();
        assert_eq!(expected, U256::from(906u64));
        let out = router.swap_exact_in(
            amount_in,
            expected,
            vec![token_a.address(), token_b.address()],
            recipient,
            DEADLINE,
        );
        assert_eq!(out, expected);
        assert_eq!(token_b.balance_of(&recipient), expected);
        assert_eq!(
            token_a.balance_of(&env.get_account(0)),
            U256::from(SUPPLY - 10_000 - 1_000)
        );
        // No residue on the router.
        assert_eq!(token_a.balance_of(&router.address()), U256::zero());
        assert_eq!(token_b.balance_of(&router.address()), U256::zero());
        assert_eq!(
            reserves_ab(&pair, token_a.address()),
            (U256::from(11_000u64), U256::from(9_094u64))
        );
    }

    #[test]
    fn swap_exact_in_slippage_reverts_and_rolls_back() {
        let (env, mut router, token_a, token_b, pair, _) = seeded(10_000, 10_000);
        // Real output is 906; demanding 907 must revert.
        assert_eq!(
            router.try_swap_exact_in(
                U256::from(1_000u64),
                U256::from(907u64),
                vec![token_a.address(), token_b.address()],
                env.get_account(1),
                DEADLINE,
            ),
            Err(Error::InsufficientOutput.into())
        );
        assert_eq!(
            reserves_ab(&pair, token_a.address()),
            (U256::from(10_000u64), U256::from(10_000u64))
        );
        assert_eq!(
            token_a.balance_of(&env.get_account(0)),
            U256::from(SUPPLY - 10_000)
        );
    }

    #[test]
    fn swap_exact_in_multi_hop_chains_two_pairs() {
        let (env, mut router, mut token_a, token_b, token_c) = setup_abc();

        // Swap from a fresh user so balance deltas are unambiguous.
        let user = env.get_account(3);
        let amount_in = U256::from(5_000u64);
        env.set_caller(user);
        token_a.mint(user, amount_in);
        token_a.approve(&router.address(), &amount_in);

        let hundred_k = U256::from(100_000u64);
        let mid = get_amount_out(amount_in, hundred_k, hundred_k, SWAP_FEE_BPS).unwrap();
        let expected = get_amount_out(mid, hundred_k, hundred_k, SWAP_FEE_BPS).unwrap();
        let out = router.swap_exact_in(
            amount_in,
            expected,
            vec![token_a.address(), token_b.address(), token_c.address()],
            user,
            DEADLINE,
        );
        assert_eq!(out, expected);
        assert_eq!(token_c.balance_of(&user), expected);
        assert_eq!(token_a.balance_of(&user), U256::zero());
        // Intermediate token B never sticks to the router.
        assert_eq!(token_b.balance_of(&router.address()), U256::zero());
    }

    #[test]
    fn swap_with_short_path_or_missing_pair_reverts() {
        let (env, mut router, token_a, _token_b, _pair, _) = seeded(10_000, 10_000);
        let to = env.get_account(0);
        let one = U256::one();
        assert_eq!(
            router.try_swap_exact_in(one, one, vec![token_a.address()], to, DEADLINE),
            Err(Error::InvalidToken.into())
        );
        assert_eq!(
            router.try_swap_exact_out(one, one, vec![], to, DEADLINE),
            Err(Error::InvalidToken.into())
        );
        let stranger = deploy_token(&env, "Token X", "TKX");
        assert_eq!(
            router.try_swap_exact_in(
                one,
                U256::zero(),
                vec![token_a.address(), stranger.address()],
                to,
                DEADLINE
            ),
            Err(Error::InvalidToken.into())
        );
    }

    // --- swap_exact_out ---

    #[test]
    fn swap_exact_out_spends_computed_input_within_max() {
        let (env, mut router, token_a, token_b, _pair, _) = seeded(10_000, 10_000);
        let recipient = env.get_account(1);
        let target = U256::from(906u64);
        let required = get_amount_in(
            target,
            U256::from(10_000u64),
            U256::from(10_000u64),
            SWAP_FEE_BPS,
        )
        .unwrap();
        assert_eq!(required, U256::from(1_000u64));
        let spent = router.swap_exact_out(
            target,
            U256::from(1_000u64),
            vec![token_a.address(), token_b.address()],
            recipient,
            DEADLINE,
        );
        assert_eq!(spent, required);
        assert!(spent <= U256::from(1_000u64));
        assert!(token_b.balance_of(&recipient) >= target);
        assert_eq!(
            token_a.balance_of(&env.get_account(0)),
            U256::from(SUPPLY - 10_000) - spent
        );
        assert_eq!(token_a.balance_of(&router.address()), U256::zero());
    }

    #[test]
    fn swap_exact_out_above_max_input_reverts() {
        let (env, mut router, token_a, token_b, pair, _) = seeded(10_000, 10_000);
        // Requires 1_000 in; cap at 999 must revert without moving funds.
        assert_eq!(
            router.try_swap_exact_out(
                U256::from(906u64),
                U256::from(999u64),
                vec![token_a.address(), token_b.address()],
                env.get_account(1),
                DEADLINE,
            ),
            Err(Error::InsufficientOutput.into())
        );
        assert_eq!(
            reserves_ab(&pair, token_a.address()),
            (U256::from(10_000u64), U256::from(10_000u64))
        );
    }

    #[test]
    fn swap_exact_out_multi_hop_delivers_exact_target() {
        let (env, mut router, token_a, token_b, token_c) = setup_abc();
        let recipient = env.get_account(4);
        let target = U256::from(500u64);
        let hundred_k = U256::from(100_000u64);
        let mid = get_amount_in(target, hundred_k, hundred_k, SWAP_FEE_BPS).unwrap();
        let required = get_amount_in(mid, hundred_k, hundred_k, SWAP_FEE_BPS).unwrap();
        let spent = router.swap_exact_out(
            target,
            required,
            vec![token_a.address(), token_b.address(), token_c.address()],
            recipient,
            DEADLINE,
        );
        assert_eq!(spent, required);
        assert!(token_c.balance_of(&recipient) >= target);
        assert_eq!(token_b.balance_of(&router.address()), U256::zero());
    }

    #[test]
    fn swap_exact_out_zero_target_or_unreachable_target_reverts() {
        let (env, mut router, token_a, token_b, _pair, _) = seeded(10_000, 10_000);
        let path = vec![token_a.address(), token_b.address()];
        let to = env.get_account(0);
        assert_eq!(
            router.try_swap_exact_out(U256::zero(), U256::MAX, path.clone(), to, DEADLINE),
            Err(Error::ZeroAmount.into())
        );
        // The full reserve can never be extracted.
        assert_eq!(
            router.try_swap_exact_out(U256::from(10_000u64), U256::MAX, path, to, DEADLINE),
            Err(Error::InsufficientLiquidity.into())
        );
    }

    // --- quote ---

    #[test]
    fn quote_matches_ratio_and_guards_empty_reserves() {
        let (_env, router, ..) = seeded(10_000, 40_000);
        assert_eq!(
            router.quote(
                U256::from(2_500u64),
                U256::from(10_000u64),
                U256::from(40_000u64)
            ),
            U256::from(10_000u64)
        );
        assert_eq!(
            router.try_quote(U256::one(), U256::zero(), U256::one()),
            Err(Error::InsufficientLiquidity.into())
        );
        assert_eq!(
            router.try_quote(U256::one(), U256::one(), U256::zero()),
            Err(Error::InsufficientLiquidity.into())
        );
    }
}
