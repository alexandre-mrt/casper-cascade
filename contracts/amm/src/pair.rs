//! Constant-product (x*y=k) AMM pair with a CEP-18 LP token and UniswapV2-style
//! cumulative price accumulators (TWAP source).
//!
//! - LP ledger: composed [`Cep18`] submodule — the Pair *is* its own LP token
//!   (standard CEP-18 entry points are delegated below).
//! - Underlying tokens: two external CEP-18 contracts referenced by [`Address`]
//!   and called through [`Cep18ContractRef`]. Reserves are synced from the
//!   pair's actual `balance_of` after every transfer.
//! - Swap fee: 0.3% ([`SWAP_FEE_BPS`]), applied inside
//!   [`cascade_common::math::get_amount_out`] with no early truncation, so the
//!   invariant `reserve0 * reserve1` never decreases.
//! - First liquidity mint permanently locks [`MINIMUM_LIQUIDITY`] LP by
//!   minting it to the pair contract itself (UniswapV2 dead-shares defense
//!   against share-price manipulation of the empty pool).
use cascade_common::errors::Error;
use cascade_common::guards::ReentrancyGuard;
use cascade_common::math::{full_mul, get_amount_out, mul_div, sqrt, wad};
use odra::casper_types::U256;
use odra::prelude::*;
use odra::ContractRef;
use odra_modules::cep18_token::{Cep18, Cep18ContractRef};

/// LP shares permanently locked on the first `add_liquidity`.
pub const MINIMUM_LIQUIDITY: u64 = 1_000;
/// Swap fee in basis points (0.3%).
pub const SWAP_FEE_BPS: u16 = 30;
/// LP token metadata.
pub const LP_NAME: &str = "Cascade LP";
/// LP token symbol.
pub const LP_SYMBOL: &str = "CASC-LP";
/// LP token decimals (Casper convention: 9).
pub const LP_DECIMALS: u8 = 9;

/// Constant-product AMM pair for two CEP-18 tokens.
#[odra::module]
pub struct Pair {
    token0: Var<Address>,
    token1: Var<Address>,
    factory: Var<Address>,
    reserve0: Var<U256>,
    reserve1: Var<U256>,
    /// Sum of `(reserve1 * WAD / reserve0) * elapsed_ms`, wrapping mod 2^256
    /// (UniswapV2 convention — TWAP consumers use differences).
    price0_cumulative: Var<U256>,
    /// Sum of `(reserve0 * WAD / reserve1) * elapsed_ms`, wrapping mod 2^256.
    price1_cumulative: Var<U256>,
    last_block_time: Var<u64>,
    lp_token: SubModule<Cep18>,
    guard: SubModule<ReentrancyGuard>,
}

#[odra::module]
impl Pair {
    delegate! {
        to self.lp_token {
            /// LP token name.
            fn name(&self) -> String;
            /// LP token symbol.
            fn symbol(&self) -> String;
            /// LP token decimals.
            fn decimals(&self) -> u8;
            /// Total LP supply (including the locked minimum liquidity).
            fn total_supply(&self) -> U256;
            /// LP balance of `address`.
            fn balance_of(&self, address: &Address) -> U256;
            /// LP allowance from `owner` to `spender`.
            fn allowance(&self, owner: &Address, spender: &Address) -> U256;
            /// Approves `spender` for `amount` LP on behalf of the caller.
            fn approve(&mut self, spender: &Address, amount: &U256);
            /// Decreases the caller's LP allowance for `spender`.
            fn decrease_allowance(&mut self, spender: &Address, decr_by: &U256);
            /// Increases the caller's LP allowance for `spender`.
            fn increase_allowance(&mut self, spender: &Address, inc_by: &U256);
            /// Transfers `amount` LP from the caller to `recipient`.
            fn transfer(&mut self, recipient: &Address, amount: &U256);
            /// Transfers `amount` LP from `owner` using the caller's allowance.
            fn transfer_from(&mut self, owner: &Address, recipient: &Address, amount: &U256);
        }
    }

    /// Initializes the pair for `token0`/`token1` (distinct CEP-18 contracts)
    /// created by `factory`, with an empty LP ledger.
    pub fn init(&mut self, token0: Address, token1: Address, factory: Address) {
        if token0 == token1 {
            self.env().revert(Error::InvalidToken);
        }
        self.token0.set(token0);
        self.token1.set(token1);
        self.factory.set(factory);
        self.reserve0.set(U256::zero());
        self.reserve1.set(U256::zero());
        self.price0_cumulative.set(U256::zero());
        self.price1_cumulative.set(U256::zero());
        self.last_block_time.set(self.env().get_block_time());
        self.lp_token.init(
            String::from(LP_SYMBOL),
            String::from(LP_NAME),
            LP_DECIMALS,
            U256::zero(),
        );
    }

    /// Pulls `amount0`/`amount1` from the caller (requires prior CEP-18
    /// approvals for the pair) and mints LP to `to`.
    ///
    /// First provider mints `sqrt(amount0 * amount1) - MINIMUM_LIQUIDITY`
    /// (the minimum is locked forever at the pair's own address); subsequent
    /// providers mint `min(amount_i * total_lp / reserve_i)` — any excess of
    /// the other token is donated to the pool (ratio management is the
    /// router's job). Returns the LP amount minted to `to`.
    pub fn add_liquidity(&mut self, amount0: U256, amount1: U256, to: Address) -> U256 {
        self.guard.start();
        if amount0.is_zero() || amount1.is_zero() {
            self.env().revert(Error::ZeroAmount);
        }
        let caller = self.env().caller();
        let pair = self.env().self_address();
        Cep18ContractRef::new(self.env(), self.token0()).transfer_from(&caller, &pair, &amount0);
        Cep18ContractRef::new(self.env(), self.token1()).transfer_from(&caller, &pair, &amount1);

        let total_lp = self.lp_token.total_supply();
        let minted = if total_lp.is_zero() {
            let product = amount0
                .checked_mul(amount1)
                .unwrap_or_revert_with(self, Error::Overflow);
            let locked = U256::from(MINIMUM_LIQUIDITY);
            let minted = sqrt(product)
                .checked_sub(locked)
                .unwrap_or_revert_with(self, Error::InsufficientLiquidity);
            if minted.is_zero() {
                self.env().revert(Error::InsufficientLiquidity);
            }
            // Permanently lock the minimum liquidity at the pair's own address.
            self.lp_token.raw_mint(&pair, &locked);
            minted
        } else {
            let (reserve0, reserve1) = self.get_reserves();
            let lp0 = mul_div(amount0, total_lp, reserve0)
                .unwrap_or_revert_with(self, Error::Overflow);
            let lp1 = mul_div(amount1, total_lp, reserve1)
                .unwrap_or_revert_with(self, Error::Overflow);
            let minted = lp0.min(lp1);
            if minted.is_zero() {
                self.env().revert(Error::InsufficientLiquidity);
            }
            minted
        };
        self.lp_token.raw_mint(&to, &minted);

        let (balance0, balance1) = self.pool_balances();
        self.update_reserves(balance0, balance1);
        self.guard.end();
        minted
    }

    /// Burns `lp` from the caller and pays out the proportional share of both
    /// reserves (`lp * reserve_i / total_lp`, rounded DOWN — the pool keeps
    /// the dust) to `to`. Returns `(amount0, amount1)`.
    pub fn remove_liquidity(&mut self, lp: U256, to: Address) -> (U256, U256) {
        self.guard.start();
        if lp.is_zero() {
            self.env().revert(Error::ZeroAmount);
        }
        let total_lp = self.lp_token.total_supply();
        if total_lp.is_zero() {
            self.env().revert(Error::InsufficientLiquidity);
        }
        let (reserve0, reserve1) = self.get_reserves();
        let amount0 = mul_div(lp, reserve0, total_lp).unwrap_or_revert_with(self, Error::Overflow);
        let amount1 = mul_div(lp, reserve1, total_lp).unwrap_or_revert_with(self, Error::Overflow);
        if amount0.is_zero() || amount1.is_zero() {
            self.env().revert(Error::InsufficientLiquidity);
        }
        let caller = self.env().caller();
        // Reverts with the CEP-18 InsufficientBalance error if `lp` exceeds
        // the caller's LP balance.
        self.lp_token.raw_burn(&caller, &lp);
        Cep18ContractRef::new(self.env(), self.token0()).transfer(&to, &amount0);
        Cep18ContractRef::new(self.env(), self.token1()).transfer(&to, &amount1);

        let (balance0, balance1) = self.pool_balances();
        self.update_reserves(balance0, balance1);
        self.guard.end();
        (amount0, amount1)
    }

    /// Swaps an exact `amount_in` of `token_in` (must be token0 or token1,
    /// pulled from the caller via `transfer_from`) for the other token, paying
    /// the output to `to`. Applies the 0.3% fee, enforces `min_out` slippage
    /// protection and asserts the constant-product invariant never decreases.
    /// Returns the output amount.
    pub fn swap(&mut self, amount_in: U256, token_in: Address, min_out: U256, to: Address) -> U256 {
        self.guard.start();
        if amount_in.is_zero() {
            self.env().revert(Error::ZeroAmount);
        }
        let (reserve0, reserve1) = self.get_reserves();
        let (reserve_in, reserve_out, token_out) = if token_in == self.token0() {
            (reserve0, reserve1, self.token1())
        } else if token_in == self.token1() {
            (reserve1, reserve0, self.token0())
        } else {
            self.env().revert(Error::InvalidToken)
        };
        // `None` here means an empty reserve: the pool has no liquidity.
        let amount_out = get_amount_out(amount_in, reserve_in, reserve_out, SWAP_FEE_BPS)
            .unwrap_or_revert_with(self, Error::InsufficientLiquidity);
        if amount_out.is_zero() || amount_out < min_out {
            self.env().revert(Error::InsufficientOutput);
        }
        let caller = self.env().caller();
        let pair = self.env().self_address();
        Cep18ContractRef::new(self.env(), token_in).transfer_from(&caller, &pair, &amount_in);
        Cep18ContractRef::new(self.env(), token_out).transfer(&to, &amount_out);

        let (balance0, balance1) = self.pool_balances();
        if full_mul(balance0, balance1) < full_mul(reserve0, reserve1) {
            self.env().revert(Error::KInvariantViolated);
        }
        self.update_reserves(balance0, balance1);
        self.guard.end();
        amount_out
    }

    /// Current reserves `(reserve0, reserve1)`.
    pub fn get_reserves(&self) -> (U256, U256) {
        (
            self.reserve0.get_or_default(),
            self.reserve1.get_or_default(),
        )
    }

    /// Address of the first pool token.
    pub fn token0(&self) -> Address {
        self.token0.get_or_revert_with(Error::InvalidToken)
    }

    /// Address of the second pool token.
    pub fn token1(&self) -> Address {
        self.token1.get_or_revert_with(Error::InvalidToken)
    }

    /// Address of the factory that created this pair.
    pub fn factory(&self) -> Address {
        self.factory.get_or_revert_with(Error::Unauthorized)
    }

    /// Total LP supply (including the locked minimum liquidity).
    pub fn total_lp(&self) -> U256 {
        self.lp_token.total_supply()
    }

    /// Quotes the swap output for `amount_in` of `token_in` at current
    /// reserves (0.3% fee included), without executing.
    pub fn get_amount_out_view(&self, amount_in: U256, token_in: Address) -> U256 {
        let (reserve0, reserve1) = self.get_reserves();
        let (reserve_in, reserve_out) = if token_in == self.token0() {
            (reserve0, reserve1)
        } else if token_in == self.token1() {
            (reserve1, reserve0)
        } else {
            self.env().revert(Error::InvalidToken)
        };
        get_amount_out(amount_in, reserve_in, reserve_out, SWAP_FEE_BPS)
            .unwrap_or_revert_with(self, Error::InsufficientLiquidity)
    }

    /// Cumulative token0 price (`reserve1/reserve0`, WAD-scaled, × elapsed
    /// milliseconds), wrapping mod 2^256.
    pub fn price0_cumulative_last(&self) -> U256 {
        self.price0_cumulative.get_or_default()
    }

    /// Cumulative token1 price (`reserve0/reserve1`, WAD-scaled, × elapsed
    /// milliseconds), wrapping mod 2^256.
    pub fn price1_cumulative_last(&self) -> U256 {
        self.price1_cumulative.get_or_default()
    }

    /// Block time (ms) of the last reserve update — pairs with the cumulative
    /// prices for TWAP window math.
    pub fn last_block_time(&self) -> u64 {
        self.last_block_time.get_or_default()
    }
}

impl Pair {
    /// The pair's actual balances of both underlying tokens.
    fn pool_balances(&self) -> (U256, U256) {
        let pair = self.env().self_address();
        let balance0 = Cep18ContractRef::new(self.env(), self.token0()).balance_of(&pair);
        let balance1 = Cep18ContractRef::new(self.env(), self.token1()).balance_of(&pair);
        (balance0, balance1)
    }

    /// Accrues the TWAP accumulators over the elapsed time using the *old*
    /// reserves (the price that held during the interval), then stores the new
    /// reserves and timestamp.
    ///
    /// Accumulator units: WAD-scaled price × milliseconds. Multiplication and
    /// addition wrap mod 2^256 by design (UniswapV2 convention); consumers
    /// must compute windowed differences.
    fn update_reserves(&mut self, new_reserve0: U256, new_reserve1: U256) {
        let now = self.env().get_block_time();
        let elapsed = now.saturating_sub(self.last_block_time.get_or_default());
        let (reserve0, reserve1) = self.get_reserves();
        if elapsed > 0 && !reserve0.is_zero() && !reserve1.is_zero() {
            let elapsed = U256::from(elapsed);
            let price0 = mul_div(reserve1, wad(), reserve0)
                .unwrap_or_revert_with(self, Error::Overflow);
            let price1 = mul_div(reserve0, wad(), reserve1)
                .unwrap_or_revert_with(self, Error::Overflow);
            let (delta0, _) = price0.overflowing_mul(elapsed);
            let (delta1, _) = price1.overflowing_mul(elapsed);
            let (cum0, _) = self.price0_cumulative.get_or_default().overflowing_add(delta0);
            let (cum1, _) = self.price1_cumulative.get_or_default().overflowing_add(delta1);
            self.price0_cumulative.set(cum0);
            self.price1_cumulative.set(cum1);
        }
        self.last_block_time.set(now);
        self.reserve0.set(new_reserve0);
        self.reserve1.set(new_reserve1);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Pair, PairContractRef, PairHostRef, PairInitArgs, LP_DECIMALS, LP_NAME, LP_SYMBOL,
        MINIMUM_LIQUIDITY, SWAP_FEE_BPS,
    };
    use cascade_common::errors::Error;
    use cascade_common::math::{get_amount_out, WAD};
    use mock_token::mock_token::{MockToken, MockTokenHostRef, MockTokenInitArgs};
    use odra::casper_types::U256;
    use odra::host::{Deployer, HostEnv, NoArgs};
    use odra::prelude::*;
    use odra::ContractRef;
    use odra_modules::cep18::errors::Error as Cep18Error;

    const SUPPLY: u64 = 1_000_000_000_000;
    const FACTORY_ACCOUNT: usize = 9;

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

    /// Two mock tokens + pair, with the deployer's full supply approved.
    fn setup() -> (HostEnv, MockTokenHostRef, MockTokenHostRef, PairHostRef) {
        let env = odra_test::env();
        let mut token0 = deploy_token(&env, "Token A", "TKA");
        let mut token1 = deploy_token(&env, "Token B", "TKB");
        let pair = Pair::deploy(
            &env,
            PairInitArgs {
                token0: token0.address(),
                token1: token1.address(),
                factory: env.get_account(FACTORY_ACCOUNT),
            },
        );
        token0.approve(&pair.address(), &U256::from(SUPPLY));
        token1.approve(&pair.address(), &U256::from(SUPPLY));
        (env, token0, token1, pair)
    }

    /// Setup + first liquidity `(r0, r1)` provided by the deployer.
    fn seeded(
        r0: u64,
        r1: u64,
    ) -> (HostEnv, MockTokenHostRef, MockTokenHostRef, PairHostRef, U256) {
        let (env, token0, token1, mut pair) = setup();
        let minted = pair.add_liquidity(U256::from(r0), U256::from(r1), env.get_account(0));
        (env, token0, token1, pair, minted)
    }

    // --- init ---

    #[test]
    fn init_sets_tokens_and_empty_state() {
        let (env, token0, token1, pair) = setup();
        assert_eq!(pair.token0(), token0.address());
        assert_eq!(pair.token1(), token1.address());
        assert_eq!(pair.factory(), env.get_account(FACTORY_ACCOUNT));
        assert_eq!(pair.get_reserves(), (U256::zero(), U256::zero()));
        assert_eq!(pair.total_lp(), U256::zero());
        assert_eq!(pair.name(), LP_NAME);
        assert_eq!(pair.symbol(), LP_SYMBOL);
        assert_eq!(pair.decimals(), LP_DECIMALS);
        assert_eq!(pair.price0_cumulative_last(), U256::zero());
        assert_eq!(pair.price1_cumulative_last(), U256::zero());
    }

    #[test]
    fn init_with_identical_tokens_reverts() {
        let env = odra_test::env();
        let token = deploy_token(&env, "Token A", "TKA");
        let result = Pair::try_deploy(
            &env,
            PairInitArgs {
                token0: token.address(),
                token1: token.address(),
                factory: env.get_account(FACTORY_ACCOUNT),
            },
        );
        assert_eq!(result.err(), Some(Error::InvalidToken.into()));
    }

    // --- add_liquidity ---

    #[test]
    fn first_add_liquidity_mints_sqrt_and_locks_minimum() {
        let (env, token0, token1, pair, minted) = seeded(10_000, 40_000);
        let provider = env.get_account(0);
        // sqrt(10_000 * 40_000) = 20_000; 1_000 locked at the pair address.
        assert_eq!(minted, U256::from(19_000u64));
        assert_eq!(pair.balance_of(&provider), U256::from(19_000u64));
        assert_eq!(pair.balance_of(&pair.address()), U256::from(MINIMUM_LIQUIDITY));
        assert_eq!(pair.total_lp(), U256::from(20_000u64));
        assert_eq!(
            pair.get_reserves(),
            (U256::from(10_000u64), U256::from(40_000u64))
        );
        // The pair actually holds the tokens.
        assert_eq!(token0.balance_of(&pair.address()), U256::from(10_000u64));
        assert_eq!(token1.balance_of(&pair.address()), U256::from(40_000u64));
        assert_eq!(
            token0.balance_of(&provider),
            U256::from(SUPPLY - 10_000)
        );
        assert_eq!(
            token1.balance_of(&provider),
            U256::from(SUPPLY - 40_000)
        );
    }

    #[test]
    fn second_add_liquidity_mints_proportional_lp() {
        let (env, _token0, _token1, mut pair, _) = seeded(10_000, 40_000);
        let recipient = env.get_account(1);
        // 5_000/10_000 == 20_000/40_000 == 50% of 20_000 total LP.
        let minted = pair.add_liquidity(U256::from(5_000u64), U256::from(20_000u64), recipient);
        assert_eq!(minted, U256::from(10_000u64));
        assert_eq!(pair.balance_of(&recipient), U256::from(10_000u64));
        assert_eq!(pair.total_lp(), U256::from(30_000u64));
        // Ratio preserved: reserves scale together.
        assert_eq!(
            pair.get_reserves(),
            (U256::from(15_000u64), U256::from(60_000u64))
        );
    }

    #[test]
    fn unbalanced_second_add_mints_min_side() {
        let (env, _token0, _token1, mut pair, _) = seeded(10_000, 40_000);
        // lp0 = 5_000*20_000/10_000 = 10_000; lp1 = 40_000*20_000/40_000 = 20_000.
        let minted = pair.add_liquidity(U256::from(5_000u64), U256::from(40_000u64), env.get_account(0));
        assert_eq!(minted, U256::from(10_000u64));
        // The excess token1 stays in the pool (donated), reserves sync to balances.
        assert_eq!(
            pair.get_reserves(),
            (U256::from(15_000u64), U256::from(80_000u64))
        );
    }

    #[test]
    fn add_liquidity_zero_amount_reverts() {
        let (env, _token0, _token1, mut pair) = setup();
        let to = env.get_account(0);
        assert_eq!(
            pair.try_add_liquidity(U256::zero(), U256::from(1_000u64), to),
            Err(Error::ZeroAmount.into())
        );
        assert_eq!(
            pair.try_add_liquidity(U256::from(1_000u64), U256::zero(), to),
            Err(Error::ZeroAmount.into())
        );
    }

    #[test]
    fn first_add_liquidity_below_minimum_reverts() {
        let (env, _token0, _token1, mut pair) = setup();
        let to = env.get_account(0);
        // sqrt(1) = 1 < MINIMUM_LIQUIDITY.
        assert_eq!(
            pair.try_add_liquidity(U256::one(), U256::one(), to),
            Err(Error::InsufficientLiquidity.into())
        );
        // sqrt(1_000_000) = 1_000 leaves exactly zero LP for the provider.
        assert_eq!(
            pair.try_add_liquidity(U256::from(1_000u64), U256::from(1_000u64), to),
            Err(Error::InsufficientLiquidity.into())
        );
        assert_eq!(pair.total_lp(), U256::zero());
    }

    #[test]
    fn add_liquidity_without_allowance_reverts() {
        let (env, mut token0, mut token1, mut pair) = setup();
        let user = env.get_account(1);
        env.set_caller(user);
        token0.mint(user, U256::from(10_000u64));
        token1.mint(user, U256::from(10_000u64));
        // No approvals from `user` for the pair.
        assert_eq!(
            pair.try_add_liquidity(U256::from(10_000u64), U256::from(10_000u64), user),
            Err(Cep18Error::InsufficientAllowance.into())
        );
    }

    // --- swap ---

    #[test]
    fn swap_pays_formula_output_updates_reserves_and_grows_k() {
        let (env, token0, token1, mut pair, _) = seeded(10_000, 10_000);
        let recipient = env.get_account(1);
        let amount_in = U256::from(1_000u64);
        let expected = get_amount_out(
            amount_in,
            U256::from(10_000u64),
            U256::from(10_000u64),
            SWAP_FEE_BPS,
        )
        .unwrap();
        // Canonical UniswapV2 value for (1_000, 10_000, 10_000) @ 0.3%.
        assert_eq!(expected, U256::from(906u64));

        let out = pair.swap(amount_in, token0.address(), expected, recipient);
        assert_eq!(out, expected);
        assert_eq!(token1.balance_of(&recipient), expected);
        let (r0, r1) = pair.get_reserves();
        assert_eq!((r0, r1), (U256::from(11_000u64), U256::from(9_094u64)));
        // k strictly increases thanks to the fee.
        assert!(r0.as_u128() * r1.as_u128() > 10_000u128 * 10_000u128);
    }

    #[test]
    fn swap_reverse_direction_is_symmetric() {
        let (env, token0, token1, mut pair, _) = seeded(10_000, 40_000);
        let recipient = env.get_account(1);
        let amount_in = U256::from(2_000u64);
        let expected =
            get_amount_out(amount_in, U256::from(40_000u64), U256::from(10_000u64), SWAP_FEE_BPS)
                .unwrap();
        let out = pair.swap(amount_in, token1.address(), U256::zero(), recipient);
        assert_eq!(out, expected);
        assert_eq!(token0.balance_of(&recipient), expected);
        assert_eq!(
            pair.get_reserves(),
            (U256::from(10_000u64) - expected, U256::from(42_000u64))
        );
    }

    #[test]
    fn swap_dust_amount_keeps_k_non_decreasing() {
        let (env, token0, _token1, mut pair, _) = seeded(10_000, 40_000);
        let (r0, r1) = pair.get_reserves();
        let k_before = r0.as_u128() * r1.as_u128();
        // Dust input: rounding must never leak value out of the pool.
        pair.swap(U256::from(3u64), token0.address(), U256::zero(), env.get_account(1));
        let (r0, r1) = pair.get_reserves();
        assert!(r0.as_u128() * r1.as_u128() >= k_before);
    }

    #[test]
    fn swap_min_out_too_high_reverts() {
        let (env, token0, _token1, mut pair, _) = seeded(10_000, 10_000);
        // Real output is 906; demanding 907 must revert.
        assert_eq!(
            pair.try_swap(
                U256::from(1_000u64),
                token0.address(),
                U256::from(907u64),
                env.get_account(1)
            ),
            Err(Error::InsufficientOutput.into())
        );
        // Nothing moved.
        assert_eq!(
            pair.get_reserves(),
            (U256::from(10_000u64), U256::from(10_000u64))
        );
    }

    #[test]
    fn swap_with_unknown_token_reverts() {
        let (env, _token0, _token1, mut pair, _) = seeded(10_000, 10_000);
        let intruder = deploy_token(&env, "Intruder", "BAD");
        assert_eq!(
            pair.try_swap(
                U256::from(1_000u64),
                intruder.address(),
                U256::zero(),
                env.get_account(1)
            ),
            Err(Error::InvalidToken.into())
        );
    }

    #[test]
    fn swap_zero_amount_reverts() {
        let (env, token0, _token1, mut pair, _) = seeded(10_000, 10_000);
        assert_eq!(
            pair.try_swap(U256::zero(), token0.address(), U256::zero(), env.get_account(1)),
            Err(Error::ZeroAmount.into())
        );
    }

    #[test]
    fn swap_on_empty_pool_reverts() {
        let (env, token0, _token1, mut pair) = setup();
        assert_eq!(
            pair.try_swap(
                U256::from(1_000u64),
                token0.address(),
                U256::zero(),
                env.get_account(1)
            ),
            Err(Error::InsufficientLiquidity.into())
        );
    }

    #[test]
    fn get_amount_out_view_matches_swap_output() {
        let (env, token0, _token1, mut pair, _) = seeded(10_000, 40_000);
        let amount_in = U256::from(777u64);
        let quoted = pair.get_amount_out_view(amount_in, token0.address());
        let out = pair.swap(amount_in, token0.address(), quoted, env.get_account(1));
        assert_eq!(out, quoted);
        // Unknown token also reverts on the view.
        let intruder = deploy_token(&env, "Intruder", "BAD");
        assert_eq!(
            pair.try_get_amount_out_view(amount_in, intruder.address()),
            Err(Error::InvalidToken.into())
        );
    }

    // --- remove_liquidity ---

    #[test]
    fn remove_liquidity_pays_proportional_and_burns_lp() {
        let (env, token0, token1, mut pair, minted) = seeded(10_000, 10_000);
        assert_eq!(minted, U256::from(9_000u64));
        let recipient = env.get_account(1);

        // Burn half of the user's LP: 4_500 / 10_000 total => 45% of reserves.
        let (out0, out1) = pair.remove_liquidity(U256::from(4_500u64), recipient);
        assert_eq!((out0, out1), (U256::from(4_500u64), U256::from(4_500u64)));
        assert_eq!(token0.balance_of(&recipient), out0);
        assert_eq!(token1.balance_of(&recipient), out1);
        assert_eq!(pair.balance_of(&env.get_account(0)), U256::from(4_500u64));
        assert_eq!(pair.total_lp(), U256::from(5_500u64));
        assert_eq!(
            pair.get_reserves(),
            (U256::from(5_500u64), U256::from(5_500u64))
        );
    }

    #[test]
    fn remove_liquidity_rounds_down_in_favor_of_pool() {
        let (env, _token0, _token1, mut pair, minted) = seeded(10_000, 30_000);
        // total_lp = sqrt(3e8) = 17_320; user LP = 16_320.
        assert_eq!(minted, U256::from(16_320u64));
        let (out0, out1) = pair.remove_liquidity(U256::from(1_000u64), env.get_account(1));
        // floor(1_000*10_000/17_320) = 577, floor(1_000*30_000/17_320) = 1_732.
        assert_eq!((out0, out1), (U256::from(577u64), U256::from(1_732u64)));
        assert_eq!(
            pair.get_reserves(),
            (U256::from(9_423u64), U256::from(28_268u64))
        );
    }

    #[test]
    fn remove_all_user_lp_leaves_minimum_locked() {
        let (env, _token0, _token1, mut pair, minted) = seeded(10_000, 10_000);
        let provider = env.get_account(0);
        let (out0, out1) = pair.remove_liquidity(minted, provider);
        assert_eq!((out0, out1), (U256::from(9_000u64), U256::from(9_000u64)));
        assert_eq!(pair.balance_of(&provider), U256::zero());
        // The locked minimum keeps the pool initialized forever.
        assert_eq!(pair.total_lp(), U256::from(MINIMUM_LIQUIDITY));
        assert_eq!(
            pair.get_reserves(),
            (U256::from(1_000u64), U256::from(1_000u64))
        );
    }

    #[test]
    fn remove_liquidity_zero_or_excess_reverts() {
        let (env, _token0, _token1, mut pair, minted) = seeded(10_000, 10_000);
        let to = env.get_account(0);
        assert_eq!(
            pair.try_remove_liquidity(U256::zero(), to),
            Err(Error::ZeroAmount.into())
        );
        // More than the caller owns (locked minimum is not theirs).
        assert_eq!(
            pair.try_remove_liquidity(minted + U256::one(), to),
            Err(Cep18Error::InsufficientBalance.into())
        );
    }

    #[test]
    fn remove_liquidity_on_empty_pool_reverts() {
        let (env, _token0, _token1, mut pair) = setup();
        assert_eq!(
            pair.try_remove_liquidity(U256::one(), env.get_account(0)),
            Err(Error::InsufficientLiquidity.into())
        );
    }

    // --- TWAP accumulators ---

    #[test]
    fn price_accumulators_accrue_over_elapsed_time() {
        let (env, _token0, _token1, mut pair, _) = seeded(10_000, 40_000);
        assert_eq!(pair.price0_cumulative_last(), U256::zero());
        assert_eq!(pair.last_block_time(), 0);

        env.advance_block_time(1_000);
        // Any reserve-touching call accrues using the OLD reserves.
        pair.add_liquidity(U256::from(10_000u64), U256::from(40_000u64), env.get_account(0));

        let wad = U256::from(WAD);
        // price0 = 40_000/10_000 = 4 WAD over 1_000 ms.
        assert_eq!(pair.price0_cumulative_last(), wad * U256::from(4_000u64));
        // price1 = 10_000/40_000 = 0.25 WAD over 1_000 ms.
        assert_eq!(pair.price1_cumulative_last(), wad * U256::from(250u64));
        assert_eq!(pair.last_block_time(), 1_000);

        // Second window: same 1:4 ratio at doubled depth, 500 ms.
        env.advance_block_time(500);
        pair.swap(U256::from(1u64), pair.token0(), U256::zero(), env.get_account(1));
        assert_eq!(
            pair.price0_cumulative_last(),
            wad * U256::from(4_000u64 + 2_000)
        );
        assert_eq!(pair.last_block_time(), 1_500);
    }

    #[test]
    fn same_block_updates_do_not_accrue_twice() {
        let (env, _token0, _token1, mut pair, _) = seeded(10_000, 40_000);
        env.advance_block_time(1_000);
        pair.add_liquidity(U256::from(1_000u64), U256::from(4_000u64), env.get_account(0));
        let cum0 = pair.price0_cumulative_last();
        // Same block time: no additional accrual.
        pair.add_liquidity(U256::from(1_000u64), U256::from(4_000u64), env.get_account(0));
        assert_eq!(pair.price0_cumulative_last(), cum0);
    }

    // --- reentrancy ---

    /// Fake CEP-18 whose `transfer` re-enters the pair — entry point names and
    /// signatures mirror `Cep18` so the pair's cross-contract calls resolve.
    #[odra::module]
    pub struct ReentrantToken {
        pair: Var<Address>,
        attack: Var<bool>,
    }

    #[odra::module]
    impl ReentrantToken {
        pub fn set_pair(&mut self, pair: Address) {
            self.pair.set(pair);
        }

        pub fn set_attack(&mut self, attack: bool) {
            self.attack.set(attack);
        }

        pub fn balance_of(&self, address: &Address) -> U256 {
            let _ = address;
            U256::from(1_000_000u64)
        }

        pub fn transfer_from(&mut self, owner: &Address, recipient: &Address, amount: &U256) {
            let _ = (owner, recipient, amount);
        }

        pub fn transfer(&mut self, recipient: &Address, amount: &U256) {
            let _ = (recipient, amount);
            if self.attack.get_or_default() {
                let pair_address = self.pair.get_or_revert_with(Error::InvalidToken);
                let mut pair = PairContractRef::new(self.env(), pair_address);
                // Re-enter a guarded entry point while the swap holds the lock.
                pair.remove_liquidity(U256::one(), self.env().self_address());
            }
        }
    }

    #[test]
    fn reentrant_call_during_swap_reverts() {
        let env = odra_test::env();
        let mut evil = ReentrantToken::deploy(&env, NoArgs);
        let mut token1 = deploy_token(&env, "Token B", "TKB");
        let mut pair = Pair::deploy(
            &env,
            PairInitArgs {
                token0: evil.address(),
                token1: token1.address(),
                factory: env.get_account(FACTORY_ACCOUNT),
            },
        );
        evil.set_pair(pair.address());
        token1.approve(&pair.address(), &U256::from(SUPPLY));

        // Seed the pool (attack disabled so transfers are inert no-ops).
        pair.add_liquidity(U256::from(1_000_000u64), U256::from(10_000u64), env.get_account(0));

        // Swap token1 -> evil token: paying out calls evil.transfer, which
        // re-enters remove_liquidity and must hit the reentrancy guard.
        evil.set_attack(true);
        assert_eq!(
            pair.try_swap(
                U256::from(1_000u64),
                token1.address(),
                U256::zero(),
                env.get_account(1)
            ),
            Err(Error::Reentrancy.into())
        );
    }
}
