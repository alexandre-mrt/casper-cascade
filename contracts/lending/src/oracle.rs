//! Price oracle for the Cascade lending protocol.
//!
//! Prices are `U256` in WAD (1e18) fixed-point, denominated in "underlying
//! units of account (e.g. USD) per 1 token" — a $1 stablecoin prices at 1e18.
//!
//! Two price paths, in priority order:
//! 1. **Manual (default, deterministic)** — the owner pins a price via
//!    [`PriceOracle::set_price`]. Setting a zero price clears the override,
//!    falling back to the TWAP path (if configured).
//! 2. **AMM TWAP adapter** — the owner binds an asset to a `Pair` via
//!    [`PriceOracle::set_twap_source`]. The oracle snapshots the pair's
//!    cumulative price accumulator (WAD-price × milliseconds, wrapping mod
//!    2^256 by UniswapV2 convention) and prices the asset as the accumulator
//!    difference divided by the elapsed window. The pair-side accumulator is
//!    extrapolated to the current block time with the live spot price, so
//!    windows stay correct even when the pair had no recent trades. Note the
//!    TWAP quotes the asset in units of the pair's *other* token, so the
//!    counter-token is expected to be the unit of account (e.g. a stablecoin).
//!
//! The pair is reached through the [`TwapPair`] external-contract interface —
//! `lending` depends on this local port, not on the `amm` crate (dependency
//! direction per ground truth: `lending → oracle port ← amm adapter`).
//!
//! Zero/stale guard: [`PriceOracle::get_price`] reverts with
//! [`Error::PriceUnavailable`] when no source is configured, the TWAP window
//! is empty (zero elapsed time), or the computed price would be zero. It
//! NEVER returns 0.
use cascade_common::errors::Error;
use cascade_common::guards::Ownable;
use cascade_common::math::{mul_div, wad};
use odra::casper_types::U256;
use odra::prelude::*;
use odra::ContractRef;

/// Minimal interface of `amm::Pair` consumed by the TWAP adapter.
/// OdraVM/livenet dispatch by entry-point name, so any pair exposing these
/// views (such as `amm::pair::Pair`) satisfies the port.
#[odra::external_contract]
pub trait TwapPair {
    /// Cumulative WAD price of token0 (token1 per token0) × elapsed ms.
    fn price0_cumulative_last(&self) -> U256;
    /// Cumulative WAD price of token1 (token0 per token1) × elapsed ms.
    fn price1_cumulative_last(&self) -> U256;
    /// Block time (ms) of the pair's last accumulator update.
    fn last_block_time(&self) -> u64;
    /// Current reserves `(reserve0, reserve1)`.
    fn get_reserves(&self) -> (U256, U256);
    /// First token of the pair.
    fn token0(&self) -> Address;
    /// Second token of the pair.
    fn token1(&self) -> Address;
}

/// WAD-denominated price oracle: owner-set manual prices with an optional
/// AMM-TWAP source per asset.
#[odra::module]
pub struct PriceOracle {
    /// Owner gate for all price/source mutations.
    ownable: SubModule<Ownable>,
    /// Manual WAD price per asset; zero means "not set".
    manual_prices: Mapping<Address, U256>,
    /// TWAP source pair per asset.
    twap_pairs: Mapping<Address, Address>,
    /// Snapshot: pair cumulative accumulator at the start of the TWAP window.
    twap_cumulative: Mapping<Address, U256>,
    /// Snapshot: block time (ms) at the start of the TWAP window.
    twap_timestamp: Mapping<Address, u64>,
}

#[odra::module]
impl PriceOracle {
    /// Initializes the oracle with `admin` as owner.
    pub fn init(&mut self, admin: Address) {
        self.ownable.init(admin);
    }

    /// Owner-only: pins a manual WAD price for `asset` (the default,
    /// deterministic path). A zero `price` clears the manual override so
    /// [`Self::get_price`] falls through to the TWAP source, if any.
    pub fn set_price(&mut self, asset: Address, price: U256) {
        self.ownable.assert_owner(&self.env().caller());
        self.manual_prices.set(&asset, price);
    }

    /// Owner-only: binds `asset` to `pair` as its TWAP source and takes the
    /// initial window snapshot (cumulative + block time). Reverts with
    /// [`Error::InvalidToken`] if `asset` is neither side of the pair.
    pub fn set_twap_source(&mut self, asset: Address, pair: Address) {
        self.ownable.assert_owner(&self.env().caller());
        let pair_ref = TwapPairContractRef::new(self.env(), pair);
        if asset != pair_ref.token0() && asset != pair_ref.token1() {
            self.env().revert(Error::InvalidToken);
        }
        self.twap_pairs.set(&asset, pair);
        self.snapshot(&asset, &pair);
    }

    /// Permissionless poke: refreshes the TWAP window snapshot for `asset`
    /// so subsequent reads average over a fresh window. Reverts with
    /// [`Error::PriceUnavailable`] if no TWAP source is configured.
    pub fn update_twap(&mut self, asset: Address) {
        let pair = self
            .twap_pairs
            .get(&asset)
            .unwrap_or_revert_with(self, Error::PriceUnavailable);
        self.snapshot(&asset, &pair);
    }

    /// Current WAD price of `asset`: the manual price when set and non-zero,
    /// else the TWAP from the configured source. Reverts with
    /// [`Error::PriceUnavailable`] instead of ever returning 0.
    pub fn get_price(&self, asset: Address) -> U256 {
        self.compute_price(&asset)
            .unwrap_or_revert_with(self, Error::PriceUnavailable)
    }

    /// True when [`Self::get_price`] would currently succeed for `asset`.
    pub fn has_price(&self, asset: Address) -> bool {
        self.compute_price(&asset).is_some()
    }

    /// Manual WAD price for `asset` (zero when unset) — introspection view.
    pub fn manual_price(&self, asset: Address) -> U256 {
        self.manual_prices.get_or_default(&asset)
    }

    /// Configured TWAP source pair for `asset`, if any.
    pub fn twap_source(&self, asset: Address) -> Option<Address> {
        self.twap_pairs.get(&asset)
    }
}

impl PriceOracle {
    /// Stores a fresh window snapshot: the pair's asset-side cumulative
    /// (extrapolated to now) and the current block time.
    fn snapshot(&mut self, asset: &Address, pair: &Address) {
        let cumulative = self
            .current_cumulative(asset, pair)
            .unwrap_or_revert_with(self, Error::Overflow);
        self.twap_cumulative.set(asset, cumulative);
        self.twap_timestamp.set(asset, self.env().get_block_time());
    }

    /// Manual price if set and non-zero, else the TWAP; `None` when no
    /// source can produce a non-zero price right now.
    fn compute_price(&self, asset: &Address) -> Option<U256> {
        if let Some(price) = self.manual_prices.get(asset) {
            if !price.is_zero() {
                return Some(price);
            }
        }
        let pair = self.twap_pairs.get(asset)?;
        let start_cumulative = self.twap_cumulative.get(asset)?;
        let start_time = self.twap_timestamp.get(asset)?;
        let elapsed = self.env().get_block_time().checked_sub(start_time)?;
        if elapsed == 0 {
            return None;
        }
        let now_cumulative = self.current_cumulative(asset, &pair)?;
        // Accumulators wrap mod 2^256 by design; the windowed difference is
        // still exact under wrapping subtraction.
        let (delta, _) = now_cumulative.overflowing_sub(start_cumulative);
        let twap = mul_div(delta, U256::one(), U256::from(elapsed))?;
        if twap.is_zero() {
            None
        } else {
            Some(twap)
        }
    }

    /// The pair's asset-side cumulative accumulator extrapolated to the
    /// current block time with the live spot price (the pair only accrues on
    /// reserve-changing calls, mirroring UniswapV2's
    /// `currentCumulativePrices`).
    fn current_cumulative(&self, asset: &Address, pair: &Address) -> Option<U256> {
        let pair_ref = TwapPairContractRef::new(self.env(), *pair);
        let (reserve0, reserve1) = pair_ref.get_reserves();
        let (cumulative, asset_reserve, other_reserve) = if *asset == pair_ref.token0() {
            (pair_ref.price0_cumulative_last(), reserve0, reserve1)
        } else {
            (pair_ref.price1_cumulative_last(), reserve1, reserve0)
        };
        let pending = self
            .env()
            .get_block_time()
            .saturating_sub(pair_ref.last_block_time());
        if pending == 0 || asset_reserve.is_zero() || other_reserve.is_zero() {
            return Some(cumulative);
        }
        let spot = mul_div(other_reserve, wad(), asset_reserve)?;
        let (delta, _) = spot.overflowing_mul(U256::from(pending));
        let (extrapolated, _) = cumulative.overflowing_add(delta);
        Some(extrapolated)
    }
}

#[cfg(test)]
mod tests {
    use super::{PriceOracle, PriceOracleHostRef, PriceOracleInitArgs};
    use amm::pair::{Pair, PairHostRef, PairInitArgs};
    use cascade_common::errors::Error;
    use cascade_common::guards::AccessError;
    use cascade_common::math::WAD;
    use mock_token::mock_token::{MockToken, MockTokenHostRef, MockTokenInitArgs};
    use odra::casper_types::U256;
    use odra::host::{Deployer, HostEnv};
    use odra::prelude::*;

    const ADMIN: usize = 0;
    const STRANGER: usize = 1;
    const SUPPLY: u64 = 1_000_000_000_000;

    fn wad() -> U256 {
        U256::from(WAD)
    }

    fn deploy_oracle(env: &HostEnv) -> PriceOracleHostRef {
        PriceOracle::deploy(
            env,
            PriceOracleInitArgs {
                admin: env.get_account(ADMIN),
            },
        )
    }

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

    /// Two mock tokens + a pair seeded with `(r0, r1)` by the admin.
    fn seeded_pair(
        env: &HostEnv,
        r0: u64,
        r1: u64,
    ) -> (MockTokenHostRef, MockTokenHostRef, PairHostRef) {
        let mut token0 = deploy_token(env, "Token A", "TKA");
        let mut token1 = deploy_token(env, "Token B", "TKB");
        let mut pair = Pair::deploy(
            env,
            PairInitArgs {
                token0: token0.address(),
                token1: token1.address(),
                factory: env.get_account(ADMIN),
            },
        );
        token0.approve(&pair.address(), &U256::from(SUPPLY));
        token1.approve(&pair.address(), &U256::from(SUPPLY));
        pair.add_liquidity(U256::from(r0), U256::from(r1), env.get_account(ADMIN));
        (token0, token1, pair)
    }

    // --- manual path (default) ---

    #[test]
    fn manual_price_roundtrip() {
        let env = odra_test::env();
        let mut oracle = deploy_oracle(&env);
        let asset = env.get_account(5);
        let price = wad() * U256::from(42u64);

        assert!(!oracle.has_price(asset));
        oracle.set_price(asset, price);
        assert_eq!(oracle.get_price(asset), price);
        assert_eq!(oracle.manual_price(asset), price);
        assert!(oracle.has_price(asset));
    }

    #[test]
    fn unauthorized_set_price_reverts() {
        let env = odra_test::env();
        let mut oracle = deploy_oracle(&env);
        let asset = env.get_account(5);

        env.set_caller(env.get_account(STRANGER));
        assert_eq!(
            oracle.try_set_price(asset, wad()),
            Err(AccessError::CallerNotTheOwner.into())
        );
        assert!(!oracle.has_price(asset));
    }

    #[test]
    fn unknown_asset_reverts_price_unavailable() {
        let env = odra_test::env();
        let oracle = deploy_oracle(&env);
        let asset = env.get_account(5);

        assert_eq!(
            oracle.try_get_price(asset),
            Err(Error::PriceUnavailable.into())
        );
        assert!(!oracle.has_price(asset));
    }

    #[test]
    fn zero_manual_price_is_unset_never_returned() {
        let env = odra_test::env();
        let mut oracle = deploy_oracle(&env);
        let asset = env.get_account(5);

        oracle.set_price(asset, U256::zero());
        // get_price NEVER returns 0 — a zero manual price is "unset".
        assert_eq!(
            oracle.try_get_price(asset),
            Err(Error::PriceUnavailable.into())
        );
        assert!(!oracle.has_price(asset));
    }

    // --- TWAP source configuration ---

    #[test]
    fn unauthorized_set_twap_source_reverts() {
        let env = odra_test::env();
        let mut oracle = deploy_oracle(&env);
        let (token0, _token1, pair) = seeded_pair(&env, 10_000, 40_000);

        env.set_caller(env.get_account(STRANGER));
        assert_eq!(
            oracle.try_set_twap_source(token0.address(), pair.address()),
            Err(AccessError::CallerNotTheOwner.into())
        );
    }

    #[test]
    fn twap_source_for_foreign_asset_reverts_invalid_token() {
        let env = odra_test::env();
        let mut oracle = deploy_oracle(&env);
        let (_token0, _token1, pair) = seeded_pair(&env, 10_000, 40_000);
        let foreign = deploy_token(&env, "Foreign", "FRN");

        assert_eq!(
            oracle.try_set_twap_source(foreign.address(), pair.address()),
            Err(Error::InvalidToken.into())
        );
        assert_eq!(oracle.twap_source(foreign.address()), None);
    }

    #[test]
    fn update_twap_without_source_reverts_price_unavailable() {
        let env = odra_test::env();
        let mut oracle = deploy_oracle(&env);
        assert_eq!(
            oracle.try_update_twap(env.get_account(5)),
            Err(Error::PriceUnavailable.into())
        );
    }

    #[test]
    fn zero_elapsed_window_reverts_price_unavailable() {
        let env = odra_test::env();
        let mut oracle = deploy_oracle(&env);
        let (token0, _token1, pair) = seeded_pair(&env, 10_000, 40_000);

        oracle.set_twap_source(token0.address(), pair.address());
        // Snapshot was taken in this same block: no window has elapsed yet.
        assert_eq!(
            oracle.try_get_price(token0.address()),
            Err(Error::PriceUnavailable.into())
        );
        assert!(!oracle.has_price(token0.address()));
    }

    // --- TWAP computation (advancing block time) ---

    #[test]
    fn twap_reflects_time_weighted_price_across_a_trade() {
        let env = odra_test::env();
        let mut oracle = deploy_oracle(&env);
        // 10_000 : 40_000 → price0 = 4 WAD (token1 per token0).
        let (token0, _token1, mut pair) = seeded_pair(&env, 10_000, 40_000);
        oracle.set_twap_source(token0.address(), pair.address());
        assert_eq!(oracle.twap_source(token0.address()), Some(pair.address()));

        // Window 1: 1000 ms at 4 WAD, no trade — pure extrapolation.
        env.advance_block_time(1_000);
        assert_eq!(oracle.get_price(token0.address()), wad() * U256::from(4u64));
        assert!(oracle.has_price(token0.address()));

        // Reserve-changing action moves the price: 10_000 token0 in.
        // out = 10_000*997*40_000 / (10_000*1000 + 10_000*997) = 19_969
        // → reserves 20_000 : 20_031, spot0 = 1.00155 WAD (exact in WAD).
        pair.swap(
            U256::from(10_000u64),
            token0.address(),
            U256::zero(),
            env.get_account(ADMIN),
        );
        assert_eq!(pair.get_reserves(), (U256::from(20_000u64), U256::from(20_031u64)));

        // Window 2: 1000 ms more at the new spot price.
        env.advance_block_time(1_000);
        // TWAP over [0, 2000] = (4 WAD * 1000 + 1.00155 WAD * 1000) / 2000
        //                     = 2.500775 WAD.
        let spot_after = U256::from(20_031u64) * wad() / U256::from(20_000u64);
        let expected =
            (wad() * U256::from(4_000u64) + spot_after * U256::from(1_000u64))
                / U256::from(2_000u64);
        let twap = oracle.get_price(token0.address());
        assert_eq!(twap, expected);
        assert!(!twap.is_zero());
        // Sanity: strictly between the window's extreme prices.
        assert!(twap > spot_after && twap < wad() * U256::from(4u64));
    }

    #[test]
    fn update_twap_advances_the_window() {
        let env = odra_test::env();
        let mut oracle = deploy_oracle(&env);
        let (token0, _token1, mut pair) = seeded_pair(&env, 10_000, 40_000);
        oracle.set_twap_source(token0.address(), pair.address());

        env.advance_block_time(1_000);
        pair.swap(
            U256::from(10_000u64),
            token0.address(),
            U256::zero(),
            env.get_account(ADMIN),
        );

        // Anyone can poke; the stale 4-WAD window is discarded.
        env.set_caller(env.get_account(STRANGER));
        oracle.update_twap(token0.address());
        env.set_caller(env.get_account(ADMIN));

        // Fresh snapshot in this block → zero elapsed until time advances.
        assert_eq!(
            oracle.try_get_price(token0.address()),
            Err(Error::PriceUnavailable.into())
        );

        // The new window contains only the post-trade price.
        env.advance_block_time(500);
        let spot_after = U256::from(20_031u64) * wad() / U256::from(20_000u64);
        assert_eq!(oracle.get_price(token0.address()), spot_after);
    }

    #[test]
    fn twap_prices_the_token1_side_too() {
        let env = odra_test::env();
        let mut oracle = deploy_oracle(&env);
        let (_token0, token1, _pair) = {
            let (t0, t1, pair) = seeded_pair(&env, 10_000, 40_000);
            oracle.set_twap_source(t1.address(), pair.address());
            (t0, t1, pair)
        };

        env.advance_block_time(1_000);
        // price1 = 10_000/40_000 = 0.25 WAD (token0 per token1).
        assert_eq!(
            oracle.get_price(token1.address()),
            wad() / U256::from(4u64)
        );
    }

    #[test]
    fn manual_price_overrides_twap_and_clearing_restores_it() {
        let env = odra_test::env();
        let mut oracle = deploy_oracle(&env);
        let (token0, _token1, pair) = seeded_pair(&env, 10_000, 40_000);
        oracle.set_twap_source(token0.address(), pair.address());
        env.advance_block_time(1_000);

        // Manual price takes precedence over the live TWAP...
        let pinned = wad() * U256::from(7u64);
        oracle.set_price(token0.address(), pinned);
        assert_eq!(oracle.get_price(token0.address()), pinned);

        // ...and clearing it (zero) falls back to the TWAP (4 WAD here).
        oracle.set_price(token0.address(), U256::zero());
        assert_eq!(oracle.get_price(token0.address()), wad() * U256::from(4u64));
    }
}
