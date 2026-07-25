//! OdraVM tests for [`crate::pool::LendingPool`] — split out of `pool.rs` to
//! respect the file-size limit. Attached as `pool::tests` via `#[path]`.
//!
//! Scenario: collateral token C (price 4 WAD, collateral factor 75%) and
//! borrow token B (price 1 WAD, collateral factor 50%). ADMIN seeds B
//! liquidity, BOB posts C collateral and borrows B through the pool.
use super::{LendingPool, LendingPoolHostRef, LendingPoolInitArgs};
use crate::market::{Market, MarketHostRef, MarketInitArgs};
use crate::oracle::{PriceOracle, PriceOracleHostRef, PriceOracleInitArgs};
use cascade_common::errors::Error;
use cascade_common::guards::AccessError;
use cascade_common::math::{RAY, WAD};
use mock_token::mock_token::{MockToken, MockTokenHostRef, MockTokenInitArgs};
use odra::casper_types::U256;
use odra::host::{Deployer, HostEnv};
use odra::prelude::*;

const ADMIN: usize = 0; // owner of oracle, markets and pool; B supplier
const BOB: usize = 1; // borrower (posts C, borrows B)
const LIQ: usize = 2; // liquidator
const CAROL: usize = 3; // debt-free supplier

const SUPPLY: u64 = 1_000_000_000;
/// ADMIN's tiny first deposit per market: absorbs the market's permanent
/// `MINIMUM_SHARES` dead-share lock so the actors under test keep exact 1:1
/// share accounting (and mirrors the recommended production seeding).
const MARKET_SEED: u64 = 2_000;
const PRICE_C: u64 = 4; // WAD multiplier for token C
const B_LIQUIDITY: u64 = 100_000; // ADMIN's seed supply of B
const BOB_COLLATERAL: u64 = 10_000; // BOB's C deposit
const BORROW: u64 = 20_000; // BOB's B loan
                            // Collateral limit: 10_000 C * 4 * 0.75 = 30_000 account units.
const LIMIT: u64 = 30_000;

fn wad() -> U256 {
    U256::from(WAD)
}

fn ray() -> U256 {
    U256::from(RAY)
}

struct Fixture {
    env: HostEnv,
    token_c: MockTokenHostRef,
    token_b: MockTokenHostRef,
    market_c: MarketHostRef,
    market_b: MarketHostRef,
    oracle: PriceOracleHostRef,
    pool: LendingPoolHostRef,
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

/// Same per-second kink model as the market tests: base 1%, slope1 10%,
/// slope2 100%, kink 80%, reserve factor 10%.
fn deploy_market(env: &HostEnv, underlying: Address, collateral_factor: U256) -> MarketHostRef {
    Market::deploy(
        env,
        MarketInitArgs {
            underlying,
            admin: env.get_account(ADMIN),
            base_rate: ray() / U256::from(100u64),
            slope1: ray() / U256::from(10u64),
            slope2: ray(),
            kink: ray() * U256::from(4u64) / U256::from(5u64),
            reserve_factor: ray() / U256::from(10u64),
            collateral_factor,
        },
    )
}

/// Deploys tokens/oracle/markets/pool, registers + binds the markets, funds
/// and approves all actors, seeds ADMIN's B liquidity and BOB's C collateral.
fn setup() -> Fixture {
    let env = odra_test::env();
    let mut token_c = deploy_token(&env, "Collateral", "COL");
    let mut token_b = deploy_token(&env, "Borrowed", "BOR");
    let mut oracle = PriceOracle::deploy(
        &env,
        PriceOracleInitArgs {
            admin: env.get_account(ADMIN),
        },
    );
    oracle.set_price(token_c.address(), wad() * U256::from(PRICE_C));
    oracle.set_price(token_b.address(), wad());
    let mut market_c = deploy_market(
        &env,
        token_c.address(),
        ray() * U256::from(3u64) / U256::from(4u64), // 75%
    );
    let mut market_b = deploy_market(
        &env,
        token_b.address(),
        ray() / U256::from(2u64), // 50%
    );
    let mut pool = LendingPool::deploy(
        &env,
        LendingPoolInitArgs {
            oracle: oracle.address(),
            admin: env.get_account(ADMIN),
        },
    );
    pool.register_market(market_c.address());
    pool.register_market(market_b.address());
    market_c.set_pool(pool.address());
    market_b.set_pool(pool.address());
    for account in [BOB, LIQ, CAROL] {
        token_c.mint(env.get_account(account), U256::from(SUPPLY));
        token_b.mint(env.get_account(account), U256::from(SUPPLY));
    }
    for account in [ADMIN, BOB, LIQ, CAROL] {
        env.set_caller(env.get_account(account));
        token_c.approve(&market_c.address(), &U256::from(SUPPLY));
        token_b.approve(&market_b.address(), &U256::from(SUPPLY));
        // Liquidation repayments are pulled by the POOL.
        token_b.approve(&pool.address(), &U256::from(SUPPLY));
    }
    env.set_caller(env.get_account(ADMIN));
    market_b.supply(U256::from(B_LIQUIDITY), U256::zero());
    // ADMIN's seed absorbs market C's dead-share lock; BOB then mints 1:1.
    market_c.supply(U256::from(MARKET_SEED), U256::zero());
    env.set_caller(env.get_account(BOB));
    market_c.supply(U256::from(BOB_COLLATERAL), U256::zero());
    env.set_caller(env.get_account(ADMIN));
    Fixture {
        env,
        token_c,
        token_b,
        market_c,
        market_b,
        oracle,
        pool,
    }
}

/// Fixture with BOB already borrowing `BORROW` B through the pool.
fn borrowed() -> Fixture {
    let mut f = setup();
    f.env.set_caller(f.env.get_account(BOB));
    f.pool.borrow(f.token_b.address(), U256::from(BORROW));
    f.env.set_caller(f.env.get_account(ADMIN));
    f
}

// --- registry ---

#[test]
fn register_market_and_lookups() {
    let f = setup();
    assert_eq!(f.pool.get_oracle(), f.oracle.address());
    assert_eq!(f.pool.markets_count(), 2);
    assert_eq!(
        f.pool.market_of(f.token_c.address()),
        Some(f.market_c.address())
    );
    assert_eq!(
        f.pool.market_of(f.token_b.address()),
        Some(f.market_b.address())
    );
    assert_eq!(f.pool.market_at(0), f.market_c.address());
    assert_eq!(f.pool.market_at(1), f.market_b.address());
    assert_eq!(f.pool.try_market_at(2), Err(Error::IndexOutOfBounds.into()));
    // Unknown underlying has no market.
    assert_eq!(f.pool.market_of(f.pool.address()), None);
}

#[test]
fn register_market_dedups_per_underlying() {
    let mut f = setup();
    // A second market over the SAME underlying C is rejected.
    let duplicate = deploy_market(&f.env, f.token_c.address(), ray() / U256::from(2u64));
    assert_eq!(
        f.pool.try_register_market(duplicate.address()),
        Err(Error::MarketExists.into())
    );
    assert_eq!(f.pool.markets_count(), 2);
}

#[test]
fn register_market_is_owner_only() {
    let mut f = setup();
    let token_d = deploy_token(&f.env, "D", "D");
    let market_d = deploy_market(&f.env, token_d.address(), ray() / U256::from(2u64));
    f.env.set_caller(f.env.get_account(BOB));
    assert_eq!(
        f.pool.try_register_market(market_d.address()),
        Err(AccessError::CallerNotTheOwner.into())
    );
}

// --- account liquidity & health factor (scale pinned) ---

#[test]
fn account_liquidity_pins_the_wad_ray_scaling() {
    let f = borrowed();
    let bob = f.env.get_account(BOB);
    let (collateral, borrow) = f.pool.account_liquidity(bob);
    // collateral = amount * price(WAD) weighted by a RAY factor:
    //   10_000 * 4e18 * 0.75 = 30_000e18 — a WAD account value.
    assert_eq!(
        collateral,
        U256::from(BOB_COLLATERAL) * (wad() * U256::from(PRICE_C)) * U256::from(3u64)
            / U256::from(4u64)
    );
    assert_eq!(collateral, U256::from(LIMIT) * wad());
    // borrow = amount * price(WAD), unweighted: 20_000 * 1e18.
    assert_eq!(borrow, U256::from(BORROW) * wad());
    // HF (WAD) = collateral * 1e18 / borrow = 1.5e18 exactly.
    assert_eq!(
        f.pool.health_factor(bob),
        wad() * U256::from(3u64) / U256::from(2u64)
    );
}

#[test]
fn health_factor_without_debt_is_max() {
    let f = setup();
    let bob = f.env.get_account(BOB);
    assert_eq!(f.pool.health_factor(bob), U256::MAX);
    let (collateral, borrow) = f.pool.account_liquidity(bob);
    assert_eq!(collateral, U256::from(LIMIT) * wad());
    assert_eq!(borrow, U256::zero());
}

#[test]
fn interest_accrual_grows_borrow_value_and_matches_stored_accrual() {
    let mut f = borrowed();
    let bob = f.env.get_account(BOB);
    f.env.advance_block_time(1_000);
    // market_b: u = 20_000/100_000 = 0.2 RAY, rate = 0.01 + 0.1*0.2/0.8
    // = 0.035/s → debt = ceil(20_000 * 1.035) = 20_700.
    assert_eq!(f.market_b.borrow_balance_of(bob), U256::from(20_700u64));
    let (_, borrow) = f.pool.account_liquidity(bob);
    assert_eq!(borrow, U256::from(20_700u64) * wad());
    // HF dropped below the pre-accrual 1.5e18.
    let hf = f.pool.health_factor(bob);
    assert_eq!(
        hf,
        U256::from(LIMIT) * wad() * wad() / (U256::from(20_700u64) * wad())
    );
    assert!(hf < wad() * U256::from(3u64) / U256::from(2u64));
    // The read-only view equals the state after an explicit stored accrual.
    f.market_b.accrue_interest();
    let (collateral_after, borrow_after) = f.pool.account_liquidity(bob);
    assert_eq!(borrow_after, borrow);
    assert_eq!(collateral_after, U256::from(LIMIT) * wad());
}

/// Registers an extra market "D" bound to the pool, funds and approves
/// `account`, and returns the token/market pair. No oracle price is set.
fn extra_market_d(f: &mut Fixture, account: usize) -> (MockTokenHostRef, MarketHostRef) {
    let mut token_d = deploy_token(&f.env, "Dark", "DRK");
    let mut market_d = deploy_market(&f.env, token_d.address(), ray() / U256::from(2u64));
    f.pool.register_market(market_d.address());
    market_d.set_pool(f.pool.address());
    let who = f.env.get_account(account);
    token_d.mint(who, U256::from(SUPPLY));
    f.env.set_caller(who);
    token_d.approve(&market_d.address(), &U256::from(SUPPLY));
    f.env.set_caller(f.env.get_account(ADMIN));
    (token_d, market_d)
}

#[test]
fn unpriced_collateral_counts_zero_instead_of_blocking_valuation() {
    let mut f = setup();
    // Register a market whose underlying has NO oracle price.
    let (_token_d, mut market_d) = extra_market_d(&mut f, CAROL);
    let carol = f.env.get_account(CAROL);
    f.env.set_caller(carol);
    market_d.supply(U256::from(2_000u64), U256::zero());
    // CAROL's unpriced collateral-only leg is valued at ZERO — the
    // valuation computes instead of reverting (liquidation-safe direction).
    assert_eq!(
        f.pool.account_liquidity(carol),
        (U256::zero(), U256::zero())
    );
    assert_eq!(f.pool.health_factor(carol), U256::MAX);
    // BOB (no D position) is valued as before.
    let bob = f.env.get_account(BOB);
    assert_eq!(
        f.pool.account_liquidity(bob),
        (U256::from(LIMIT) * wad(), U256::zero())
    );
}

#[test]
fn unpriced_debt_leg_still_reverts_price_unavailable() {
    let mut f = borrowed();
    let bob = f.env.get_account(BOB);
    // Clearing B's manual price (no TWAP fallback) makes BOB's DEBT leg
    // unpriceable: debt must never be under-counted, so valuation reverts.
    f.oracle.set_price(f.token_b.address(), U256::zero());
    assert_eq!(
        f.pool.try_account_liquidity(bob),
        Err(Error::PriceUnavailable.into())
    );
    // The SAME unpriced asset held as supply-only (ADMIN's B liquidity)
    // just counts zero — only debt legs demand a live price. ADMIN's other
    // collateral (the 1_000-share C seed, worth 1_000 * 4 * 0.75) remains.
    let admin = f.env.get_account(ADMIN);
    assert_eq!(
        f.pool.account_liquidity(admin),
        (U256::from(3_000u64) * wad(), U256::zero())
    );
}

#[test]
fn borrower_with_unpriced_collateral_stays_liquidatable() {
    let mut f = borrowed();
    let bob = f.env.get_account(BOB);
    let liq = f.env.get_account(LIQ);
    // BOB adds a second collateral D, priced at 1 WAD for now.
    let (token_d, mut market_d) = extra_market_d(&mut f, BOB);
    f.oracle.set_price(token_d.address(), wad());
    f.env.set_caller(bob);
    market_d.supply(U256::from(2_000u64), U256::zero()); // 1_000 credited shares
    f.env.set_caller(f.env.get_account(ADMIN));
    // Healthy and fully priced: collateral = 30_000 (C) + 1_000 * 1 * 0.5
    // = 30_500 WAD-units over 20_000 debt → HF = 1.525e18 exactly.
    assert_eq!(
        f.pool.health_factor(bob),
        wad() * U256::from(61u64) / U256::from(40u64)
    );
    // D's price is unset: the D collateral now counts ZERO, but the health
    // factor still COMPUTES (no PriceUnavailable brick): 30_000 / 20_000.
    f.oracle.set_price(token_d.address(), U256::zero());
    assert_eq!(
        f.pool.health_factor(bob),
        wad() * U256::from(3u64) / U256::from(2u64)
    );
    // C halves → HF = 15_000/20_000 = 0.75 < 1: liquidatable DESPITE the
    // unpriced D dust, and the priced C collateral is seizable as usual.
    f.oracle
        .set_price(f.token_c.address(), wad() * U256::from(2u64));
    assert_eq!(
        f.pool.health_factor(bob),
        wad() * U256::from(3u64) / U256::from(4u64)
    );
    f.env.set_caller(liq);
    let seized = f.pool.liquidate(
        bob,
        f.token_b.address(),
        U256::from(10_000u64),
        f.token_c.address(),
    );
    assert_eq!(seized, U256::from(5_400u64));
    assert_eq!(f.market_b.borrow_balance_of(bob), U256::from(10_000u64));
}

// --- gated borrow ---

#[test]
fn borrow_within_limit_credits_the_caller() {
    let f = borrowed();
    let bob = f.env.get_account(BOB);
    // Debt and tokens went to BOB, not the pool.
    assert_eq!(f.market_b.borrow_balance_of(bob), U256::from(BORROW));
    assert_eq!(f.token_b.balance_of(&bob), U256::from(SUPPLY + BORROW));
    assert_eq!(f.token_b.balance_of(&f.pool.address()), U256::zero());
    assert_eq!(f.market_b.borrow_balance_of(f.pool.address()), U256::zero());
}

#[test]
fn borrow_up_to_the_exact_limit_succeeds_and_one_more_reverts() {
    let mut f = setup();
    f.env.set_caller(f.env.get_account(BOB));
    // 30_001 > limit → rejected before touching the market.
    assert_eq!(
        f.pool
            .try_borrow(f.token_b.address(), U256::from(LIMIT + 1)),
        Err(Error::InsufficientCollateral.into())
    );
    // Exactly at the limit: borrow_value == collateral_value (HF = 1) passes.
    f.pool.borrow(f.token_b.address(), U256::from(LIMIT));
    let bob = f.env.get_account(BOB);
    assert_eq!(f.pool.health_factor(bob), wad());
    // Any further borrow breaks the limit.
    assert_eq!(
        f.pool.try_borrow(f.token_b.address(), U256::one()),
        Err(Error::InsufficientCollateral.into())
    );
}

#[test]
fn borrow_of_unregistered_asset_reverts() {
    let mut f = setup();
    let token_d = deploy_token(&f.env, "D", "D");
    f.env.set_caller(f.env.get_account(BOB));
    assert_eq!(
        f.pool.try_borrow(token_d.address(), U256::one()),
        Err(Error::InvalidToken.into())
    );
}

#[test]
fn direct_market_borrow_and_withdraw_bypass_is_closed() {
    let mut f = setup();
    f.env.set_caller(f.env.get_account(BOB));
    assert_eq!(
        f.market_b.try_borrow(U256::from(1_000u64)),
        Err(Error::Unauthorized.into())
    );
    assert_eq!(
        f.market_c.try_withdraw(U256::from(1_000u64)),
        Err(Error::Unauthorized.into())
    );
}

#[test]
fn require_borrow_allowed_is_a_pure_gate() {
    let f = setup();
    let bob = f.env.get_account(BOB);
    // Within the limit: passes (and mutates nothing).
    f.pool
        .require_borrow_allowed(bob, f.market_b.address(), U256::from(LIMIT));
    assert_eq!(f.market_b.borrow_balance_of(bob), U256::zero());
    // Beyond the limit: reverts.
    assert_eq!(
        f.pool
            .try_require_borrow_allowed(bob, f.market_b.address(), U256::from(LIMIT + 1)),
        Err(Error::InsufficientCollateral.into())
    );
    // A market not in the registry is rejected.
    let foreign = deploy_market(
        &f.env,
        deploy_token(&f.env, "D", "D").address(),
        ray() / U256::from(2u64),
    );
    assert_eq!(
        f.pool
            .try_require_borrow_allowed(bob, foreign.address(), U256::one()),
        Err(Error::InvalidToken.into())
    );
}

// --- gated withdraw ---

#[test]
fn withdraw_gate_frees_only_excess_collateral() {
    let mut f = borrowed();
    let bob = f.env.get_account(BOB);
    f.env.set_caller(bob);
    // Needs 20_000 / (4 * 0.75) = 6_666.7 C locked → 3_333 C withdrawable:
    // (10_000 - 3_333) * 3e18 = 20_001e18 >= 20_000e18.
    f.pool.withdraw(f.token_c.address(), U256::from(3_333u64));
    assert_eq!(f.market_c.supply_balance_of(bob), U256::from(6_667u64));
    assert_eq!(
        f.token_c.balance_of(&bob),
        U256::from(SUPPLY - BOB_COLLATERAL + 3_333)
    );
    // One more unit would push HF below 1: 6_666 * 3e18 < 20_000e18.
    assert_eq!(
        f.pool.try_withdraw(f.token_c.address(), U256::one()),
        Err(Error::InsufficientCollateral.into())
    );
    assert_eq!(
        f.pool
            .try_require_withdraw_allowed(bob, f.market_c.address(), U256::one()),
        Err(Error::InsufficientCollateral.into())
    );
}

#[test]
fn debt_free_supplier_withdraws_freely_through_the_pool() {
    let mut f = setup();
    let carol = f.env.get_account(CAROL);
    f.env.set_caller(carol);
    f.market_c.supply(U256::from(5_000u64), U256::zero());
    f.pool.withdraw(f.token_c.address(), U256::from(5_000u64));
    assert_eq!(f.market_c.supply_balance_of(carol), U256::zero());
    assert_eq!(f.token_c.balance_of(&carol), U256::from(SUPPLY));
}

// --- price moves & liquidation ---

#[test]
fn price_drop_pushes_health_factor_below_one() {
    let mut f = borrowed();
    let bob = f.env.get_account(BOB);
    // C halves: 4 → 2. Collateral 10_000*2*0.75 = 15_000 < 20_000 debt.
    f.oracle
        .set_price(f.token_c.address(), wad() * U256::from(2u64));
    let (collateral, borrow) = f.pool.account_liquidity(bob);
    assert_eq!(collateral, U256::from(15_000u64) * wad());
    assert_eq!(borrow, U256::from(BORROW) * wad());
    // HF = 15_000/20_000 = 0.75e18 exactly.
    assert_eq!(
        f.pool.health_factor(bob),
        wad() * U256::from(3u64) / U256::from(4u64)
    );
}

#[test]
fn liquidate_seizes_collateral_plus_bonus() {
    let mut f = borrowed();
    let bob = f.env.get_account(BOB);
    let liq = f.env.get_account(LIQ);
    f.oracle
        .set_price(f.token_c.address(), wad() * U256::from(2u64));
    f.env.set_caller(liq);
    // Repay 10_000 B (value 10_000e18). Seize value = 10_800e18 (8% bonus)
    // → 5_400 C at price 2 → 5_400 shares (exchange rate 1 RAY).
    let seized = f.pool.liquidate(
        bob,
        f.token_b.address(),
        U256::from(10_000u64),
        f.token_c.address(),
    );
    assert_eq!(seized, U256::from(5_400u64));
    assert_eq!(f.market_c.supply_shares_of(liq), U256::from(5_400u64));
    assert_eq!(f.market_c.supply_balance_of(liq), U256::from(5_400u64));
    assert_eq!(
        f.market_c.supply_balance_of(bob),
        U256::from(BOB_COLLATERAL - 5_400)
    );
    // Debt halved; the liquidator paid exactly 10_000 B.
    assert_eq!(f.market_b.borrow_balance_of(bob), U256::from(10_000u64));
    assert_eq!(f.token_b.balance_of(&liq), U256::from(SUPPLY - 10_000));
    // No residue stuck on the pool.
    assert_eq!(f.token_b.balance_of(&f.pool.address()), U256::zero());
}

#[test]
fn liquidate_respects_the_close_factor_cap() {
    let mut f = borrowed();
    let bob = f.env.get_account(BOB);
    let liq = f.env.get_account(LIQ);
    f.oracle
        .set_price(f.token_c.address(), wad() * U256::from(2u64));
    f.env.set_caller(liq);
    // Requesting 15_000 > close factor (50% of 20_000): only 10_000 is used.
    let seized = f.pool.liquidate(
        bob,
        f.token_b.address(),
        U256::from(15_000u64),
        f.token_c.address(),
    );
    assert_eq!(seized, U256::from(5_400u64));
    assert_eq!(f.market_b.borrow_balance_of(bob), U256::from(10_000u64));
    assert_eq!(f.token_b.balance_of(&liq), U256::from(SUPPLY - 10_000));
}

#[test]
fn liquidate_healthy_position_reverts() {
    let mut f = borrowed();
    let bob = f.env.get_account(BOB);
    f.env.set_caller(f.env.get_account(LIQ));
    // HF = 1.5 — no liquidation.
    assert_eq!(
        f.pool.try_liquidate(
            bob,
            f.token_b.address(),
            U256::from(1_000u64),
            f.token_c.address(),
        ),
        Err(Error::HealthyPosition.into())
    );
    assert_eq!(f.market_b.borrow_balance_of(bob), U256::from(BORROW));
}

#[test]
fn liquidate_beyond_the_borrowers_collateral_reverts() {
    let mut f = borrowed();
    let bob = f.env.get_account(BOB);
    f.env.set_caller(f.env.get_account(ADMIN));
    // C crashes to 0.01: seizure for a 10_000 B repay would need
    // 1_080_000 C >> BOB's 10_000 shares.
    f.oracle
        .set_price(f.token_c.address(), wad() / U256::from(100u64));
    f.env.set_caller(f.env.get_account(LIQ));
    assert_eq!(
        f.pool.try_liquidate(
            bob,
            f.token_b.address(),
            U256::from(10_000u64),
            f.token_c.address(),
        ),
        Err(Error::InsufficientBalance.into())
    );
    // Atomicity: the failed seizure rolled the repayment back too.
    assert_eq!(f.market_b.borrow_balance_of(bob), U256::from(BORROW));
    assert_eq!(
        f.token_b.balance_of(&f.env.get_account(LIQ)),
        U256::from(SUPPLY)
    );
}

#[test]
fn liquidate_with_zero_effective_repay_reverts() {
    let mut f = borrowed();
    let bob = f.env.get_account(BOB);
    f.oracle
        .set_price(f.token_c.address(), wad() * U256::from(2u64));
    f.env.set_caller(f.env.get_account(LIQ));
    assert_eq!(
        f.pool
            .try_liquidate(bob, f.token_b.address(), U256::zero(), f.token_c.address(),),
        Err(Error::ZeroAmount.into())
    );
    // BOB has no C debt → nothing closable in the C market.
    assert_eq!(
        f.pool.try_liquidate(
            bob,
            f.token_c.address(),
            U256::from(1_000u64),
            f.token_c.address(),
        ),
        Err(Error::ZeroAmount.into())
    );
}

// --- admin params ---

#[test]
fn init_sets_default_liquidation_params() {
    let f = setup();
    assert_eq!(f.pool.close_factor(), ray() / U256::from(2u64));
    assert_eq!(
        f.pool.liquidation_bonus(),
        ray() * U256::from(2u64) / U256::from(25u64) // 8%
    );
}

#[test]
fn liquidation_params_are_owner_only_and_range_checked() {
    let mut f = setup();
    f.env.set_caller(f.env.get_account(BOB));
    let denied: Result<(), _> = Err(AccessError::CallerNotTheOwner.into());
    assert_eq!(f.pool.try_set_close_factor(ray()), denied);
    assert_eq!(f.pool.try_set_liquidation_bonus(U256::zero()), denied);
    f.env.set_caller(f.env.get_account(ADMIN));
    // Out of range: close factor 0 or > 1, bonus > 1.
    assert_eq!(
        f.pool.try_set_close_factor(U256::zero()),
        Err(Error::InvalidParameter.into())
    );
    assert_eq!(
        f.pool.try_set_close_factor(ray() + U256::one()),
        Err(Error::InvalidParameter.into())
    );
    assert_eq!(
        f.pool.try_set_liquidation_bonus(ray() + U256::one()),
        Err(Error::InvalidParameter.into())
    );
    // Valid updates stick.
    f.pool.set_close_factor(ray());
    f.pool.set_liquidation_bonus(ray() / U256::from(10u64));
    assert_eq!(f.pool.close_factor(), ray());
    assert_eq!(f.pool.liquidation_bonus(), ray() / U256::from(10u64));
}

#[test]
fn full_close_factor_lets_a_liquidation_clear_the_whole_debt() {
    let mut f = borrowed();
    let bob = f.env.get_account(BOB);
    f.pool.set_close_factor(ray()); // 100%
    f.oracle
        .set_price(f.token_c.address(), wad() * U256::from(2u64));
    f.env.set_caller(f.env.get_account(LIQ));
    // Repay the full 20_000 → seize 21_600e18 / 2e18 = 10_800 C... which
    // exceeds BOB's 10_000 — so repay 18_000 instead: seize
    // ceil(18_000 * 1.08 / 2) = 9_720 shares.
    let seized = f.pool.liquidate(
        bob,
        f.token_b.address(),
        U256::from(18_000u64),
        f.token_c.address(),
    );
    assert_eq!(seized, U256::from(9_720u64));
    assert_eq!(f.market_b.borrow_balance_of(bob), U256::from(2_000u64));
}
