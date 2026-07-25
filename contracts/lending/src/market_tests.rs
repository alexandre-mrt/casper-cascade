//! OdraVM tests for [`crate::market::Market`] — split out of `market.rs` to
//! respect the file-size limit. Attached as `market::tests` via `#[path]`.
use super::{Market, MarketHostRef, MarketInitArgs, MINIMUM_SHARES};
use cascade_common::errors::Error;
use cascade_common::guards::{AccessError, SecurityError};
use cascade_common::math::RAY;
use mock_token::mock_token::{MockToken, MockTokenHostRef, MockTokenInitArgs};
use odra::casper_types::U256;
use odra::host::{Deployer, HostEnv};
use odra::prelude::*;

const SUPPLY: u64 = 1_000_000_000;
const ADMIN: usize = 0; // deployer, owner and default supplier ("Alice")
const BOB: usize = 1; // borrower
const CAROL: usize = 2; // second supplier

fn ray() -> U256 {
    U256::from(RAY)
}

/// Test rate model (per-second RAY rates, exact-arithmetic friendly):
/// base 1%, slope1 10%, slope2 100%, kink 80%, reserve factor 10%,
/// collateral factor 75%.
fn base_rate() -> U256 {
    ray() / U256::from(100u64)
}
fn slope1() -> U256 {
    ray() / U256::from(10u64)
}
fn slope2() -> U256 {
    ray()
}
fn kink() -> U256 {
    ray() * U256::from(4u64) / U256::from(5u64)
}
fn reserve_factor() -> U256 {
    ray() / U256::from(10u64)
}
fn collateral_factor() -> U256 {
    ray() * U256::from(3u64) / U256::from(4u64)
}

/// Mock underlying + market; ADMIN, BOB and CAROL each hold `SUPPLY`
/// tokens with the market fully approved. Caller is reset to ADMIN.
fn setup() -> (HostEnv, MockTokenHostRef, MarketHostRef) {
    let env = odra_test::env();
    let mut token = MockToken::deploy(
        &env,
        MockTokenInitArgs {
            name: "Cascade USD".to_string(),
            symbol: "CUSD".to_string(),
            decimals: 9,
            initial_supply: SUPPLY.into(),
        },
    );
    let market = Market::deploy(
        &env,
        MarketInitArgs {
            underlying: token.address(),
            admin: env.get_account(ADMIN),
            base_rate: base_rate(),
            slope1: slope1(),
            slope2: slope2(),
            kink: kink(),
            reserve_factor: reserve_factor(),
            collateral_factor: collateral_factor(),
        },
    );
    for account in [BOB, CAROL] {
        token.mint(env.get_account(account), U256::from(SUPPLY));
    }
    for account in [ADMIN, BOB, CAROL] {
        env.set_caller(env.get_account(account));
        token.approve(&market.address(), &U256::from(SUPPLY));
    }
    env.set_caller(env.get_account(ADMIN));
    (env, token, market)
}

/// ADMIN supplies `supplied` (as FIRST supplier her credited shares are
/// `supplied - MINIMUM_SHARES`); BOB borrows `borrowed`. Caller back to
/// ADMIN.
fn seeded(supplied: u64, borrowed: u64) -> (HostEnv, MockTokenHostRef, MarketHostRef) {
    let (env, token, mut market) = setup();
    market.supply(U256::from(supplied), U256::zero());
    env.set_caller(env.get_account(BOB));
    market.borrow(U256::from(borrowed));
    env.set_caller(env.get_account(ADMIN));
    (env, token, market)
}

// --- init & basic views ---

#[test]
fn init_sets_empty_state_and_params() {
    let (_env, token, market) = setup();
    assert_eq!(market.get_underlying(), token.address());
    assert_eq!(market.total_supply(), U256::zero());
    assert_eq!(market.total_borrows(), U256::zero());
    assert_eq!(market.total_reserves(), U256::zero());
    assert_eq!(market.cash(), U256::zero());
    assert_eq!(market.utilization(), U256::zero());
    assert_eq!(market.exchange_rate(), ray());
    // Zero utilization: borrow rate is the base rate, supply rate zero.
    assert_eq!(market.borrow_rate(), base_rate());
    assert_eq!(market.supply_rate(), U256::zero());
    assert_eq!(market.collateral_factor(), collateral_factor());
    assert_eq!(market.reserve_factor(), reserve_factor());
    assert_eq!(market.base_rate(), base_rate());
    assert_eq!(market.slope1(), slope1());
    assert_eq!(market.slope2(), slope2());
    assert_eq!(market.kink(), kink());
    assert!(!market.is_paused());
}

#[test]
fn init_with_invalid_params_reverts() {
    let env = odra_test::env();
    let token = MockToken::deploy(
        &env,
        MockTokenInitArgs {
            name: "T".to_string(),
            symbol: "T".to_string(),
            decimals: 9,
            initial_supply: U256::zero(),
        },
    );
    let args = |kink: U256, rf: U256, cf: U256| MarketInitArgs {
        underlying: token.address(),
        admin: env.get_account(ADMIN),
        base_rate: base_rate(),
        slope1: slope1(),
        slope2: slope2(),
        kink,
        reserve_factor: rf,
        collateral_factor: cf,
    };
    for bad in [
        args(U256::zero(), reserve_factor(), collateral_factor()), // kink = 0
        args(ray(), reserve_factor(), collateral_factor()),        // kink = 100%
        args(kink(), ray() + U256::one(), collateral_factor()),    // rf > 100%
        args(kink(), reserve_factor(), ray() + U256::one()),       // cf > 100%
    ] {
        assert_eq!(
            Market::try_deploy(&env, bad).err(),
            Some(Error::InvalidParameter.into())
        );
    }
}

// --- supply ---

#[test]
fn first_supply_mints_one_to_one_but_locks_minimum_shares() {
    let (env, token, mut market) = setup();
    market.supply(U256::from(10_000u64), U256::zero());
    let alice = env.get_account(ADMIN);
    // 10_000 shares minted 1:1; MINIMUM_SHARES locked at the market itself.
    assert_eq!(market.total_supply(), U256::from(10_000u64));
    assert_eq!(
        market.supply_shares_of(alice),
        U256::from(10_000 - MINIMUM_SHARES)
    );
    assert_eq!(
        market.supply_shares_of(market.address()),
        U256::from(MINIMUM_SHARES)
    );
    assert_eq!(
        market.supply_balance_of(alice),
        U256::from(10_000 - MINIMUM_SHARES)
    );
    assert_eq!(market.cash(), U256::from(10_000u64));
    assert_eq!(market.exchange_rate(), ray());
    assert_eq!(token.balance_of(&alice), U256::from(SUPPLY - 10_000));
    assert_eq!(token.balance_of(&market.address()), U256::from(10_000u64));
}

#[test]
fn first_supply_too_small_to_cover_the_lock_reverts() {
    let (_env, _token, mut market) = setup();
    // Below and exactly at the lock: nothing would be left for the supplier.
    assert_eq!(
        market.try_supply(U256::from(MINIMUM_SHARES - 1), U256::zero()),
        Err(Error::InsufficientLiquidity.into())
    );
    assert_eq!(
        market.try_supply(U256::from(MINIMUM_SHARES), U256::zero()),
        Err(Error::InsufficientLiquidity.into())
    );
    assert_eq!(market.total_supply(), U256::zero());
    // One unit above the lock is the smallest viable first supply.
    market.supply(U256::from(MINIMUM_SHARES + 1), U256::zero());
    assert_eq!(market.total_supply(), U256::from(MINIMUM_SHARES + 1));
}

#[test]
fn share_inflation_attack_cannot_steal_from_the_next_supplier() {
    let (env, mut token, mut market) = setup();
    let attacker = env.get_account(ADMIN);
    let victim = env.get_account(CAROL);
    const DONATION: u64 = 1_000_000;
    const VICTIM_DEPOSIT: u64 = 1_000_000;
    // Attacker takes the smallest possible first deposit (1 credited share)
    // and donates a large amount straight to the market to inflate the
    // share price — the classic vault-inflation setup.
    market.supply(U256::from(MINIMUM_SHARES + 1), U256::zero());
    assert_eq!(market.supply_shares_of(attacker), U256::one());
    token.transfer(&market.address(), &U256::from(DONATION));
    // The victim still receives shares (the locked MINIMUM_SHARES keep the
    // share price near donation / MINIMUM_SHARES, not donation / 1).
    env.set_caller(victim);
    market.supply(U256::from(VICTIM_DEPOSIT), U256::zero());
    let victim_shares = market.supply_shares_of(victim);
    assert!(victim_shares > U256::from(900u64), "victim got {victim_shares}");
    // Victim's redeemable value is fair within rounding (< 0.1% loss).
    let victim_value = market.supply_balance_of(victim);
    assert!(
        victim_value >= U256::from(VICTIM_DEPOSIT * 999 / 1_000),
        "victim redeems {victim_value}"
    );
    // The attack is a guaranteed loss: the attacker sank the deposit plus
    // the donation but can redeem only a dust-sized claim.
    let attacker_cost = U256::from(MINIMUM_SHARES + 1 + DONATION);
    let attacker_value = market.supply_balance_of(attacker);
    assert!(
        attacker_value * U256::from(100u64) < attacker_cost,
        "attacker keeps {attacker_value} of {attacker_cost}"
    );
}

#[test]
fn supply_below_min_shares_out_reverts_insufficient_output() {
    let (env, _token, mut market) = setup();
    // First supply credits amount - MINIMUM_SHARES: demanding more reverts.
    assert_eq!(
        market.try_supply(U256::from(10_000u64), U256::from(9_001u64)),
        Err(Error::InsufficientOutput.into())
    );
    market.supply(U256::from(10_000u64), U256::from(9_000u64));
    // Later supplies mint 1:1 while the exchange rate is 1 RAY.
    env.set_caller(env.get_account(CAROL));
    assert_eq!(
        market.try_supply(U256::from(5_000u64), U256::from(5_001u64)),
        Err(Error::InsufficientOutput.into())
    );
    market.supply(U256::from(5_000u64), U256::from(5_000u64));
    assert_eq!(
        market.supply_shares_of(env.get_account(CAROL)),
        U256::from(5_000u64)
    );
}

#[test]
fn later_supplier_mints_proportionally_fewer_shares_after_interest() {
    let (env, _token, mut market) = seeded(10_000, 5_000);
    env.advance_block_time(1_000);
    // Pool is now worth 10_326 over 10_000 shares (see accrual test).
    env.set_caller(env.get_account(CAROL));
    market.supply(U256::from(5_163u64), U256::zero()); // exactly half the pool value
    let carol = env.get_account(CAROL);
    assert_eq!(market.total_supply(), U256::from(15_000u64));
    // floor(5_163 * 10_000 / 10_326) = 5_000 shares — fewer than 1:1.
    assert_eq!(market.supply_balance_of(carol), U256::from(5_163u64));
}

// --- withdraw ---

#[test]
fn withdraw_burns_shares_and_returns_underlying() {
    let (env, token, mut market) = setup();
    market.supply(U256::from(10_000u64), U256::zero());
    market.withdraw(U256::from(4_000u64));
    let alice = env.get_account(ADMIN);
    assert_eq!(market.total_supply(), U256::from(6_000u64));
    // Alice holds 9_000 of the 10_000 first-supply shares (1_000 locked);
    // withdrawing 4_000 at rate 1 burns 4_000 of them.
    assert_eq!(market.supply_balance_of(alice), U256::from(5_000u64));
    assert_eq!(market.cash(), U256::from(6_000u64));
    assert_eq!(token.balance_of(&alice), U256::from(SUPPLY - 6_000));
}

#[test]
fn withdraw_rounds_burned_shares_up_in_favor_of_pool() {
    let (env, token, mut market) = seeded(10_000, 5_000);
    env.advance_block_time(1_000);
    let alice = env.get_account(ADMIN);
    let balance_before = token.balance_of(&alice);
    // Exchange rate 1.0326: 1_032 underlying = 999.42 shares → burn 1_000.
    market.withdraw(U256::from(1_032u64));
    assert_eq!(market.total_supply(), U256::from(9_000u64));
    assert_eq!(
        token.balance_of(&alice),
        balance_before + U256::from(1_032u64)
    );
    // Remaining claim (alice holds 8_000 of 9_000 shares, 1_000 locked):
    // floor(8_000 * (10_326 - 1_032) / 9_000) = 8_261.
    assert_eq!(market.supply_balance_of(alice), U256::from(8_261u64));
}

#[test]
fn withdraw_more_than_cash_reverts() {
    let (_env, _token, mut market) = seeded(10_000, 8_000);
    // Alice's claim is 10_000 but only 2_000 cash remains.
    assert_eq!(
        market.try_withdraw(U256::from(5_000u64)),
        Err(Error::InsufficientLiquidity.into())
    );
}

#[test]
fn withdraw_without_shares_reverts() {
    let (env, _token, mut market) = setup();
    market.supply(U256::from(10_000u64), U256::zero());
    env.set_caller(env.get_account(CAROL));
    assert_eq!(
        market.try_withdraw(U256::one()),
        Err(Error::InsufficientBalance.into())
    );
}

// --- borrow ---

#[test]
fn borrow_transfers_and_records_debt() {
    let (env, token, market) = seeded(10_000, 5_000);
    let bob = env.get_account(BOB);
    assert_eq!(token.balance_of(&bob), U256::from(SUPPLY + 5_000));
    assert_eq!(market.borrow_balance_of(bob), U256::from(5_000u64));
    assert_eq!(market.total_borrows(), U256::from(5_000u64));
    assert_eq!(market.cash(), U256::from(5_000u64));
    // u = 5_000 / 10_000 = 0.5 RAY.
    assert_eq!(market.utilization(), ray() / U256::from(2u64));
}

#[test]
fn borrow_more_than_cash_reverts() {
    let (env, _token, mut market) = setup();
    market.supply(U256::from(10_000u64), U256::zero());
    env.set_caller(env.get_account(BOB));
    assert_eq!(
        market.try_borrow(U256::from(10_001u64)),
        Err(Error::InsufficientLiquidity.into())
    );
    assert_eq!(market.total_borrows(), U256::zero());
}

// --- repay ---

#[test]
fn repay_reduces_debt_and_overpay_pulls_only_the_debt() {
    let (env, token, mut market) = seeded(10_000, 5_000);
    env.advance_block_time(1_000);
    let bob = env.get_account(BOB);
    env.set_caller(bob);

    // Debt after 1s at 7.25%/s: ceil(5_000 * 1.0725) = 5_363.
    assert_eq!(market.borrow_balance_of(bob), U256::from(5_363u64));
    market.repay(U256::from(3_000u64));
    assert_eq!(market.borrow_balance_of(bob), U256::from(2_363u64));
    // Aggregate accrued rounded down: 5_362 - 3_000.
    assert_eq!(market.total_borrows(), U256::from(2_362u64));

    // Overpay: only the outstanding 2_363 is pulled.
    market.repay(U256::from(10_000u64));
    assert_eq!(market.borrow_balance_of(bob), U256::zero());
    assert_eq!(market.total_borrows(), U256::zero());
    // Net: borrowed 5_000, repaid 5_363 → 363 interest paid.
    assert_eq!(token.balance_of(&bob), U256::from(SUPPLY - 363));
}

#[test]
fn repay_with_no_debt_reverts() {
    let (env, _token, mut market) = setup();
    market.supply(U256::from(10_000u64), U256::zero());
    env.set_caller(env.get_account(CAROL));
    assert_eq!(
        market.try_repay(U256::from(5u64)),
        Err(Error::ZeroAmount.into())
    );
}

// --- zero amounts ---

#[test]
fn zero_amount_mutations_revert() {
    let (_env, _token, mut market) = seeded(10_000, 5_000);
    let zero = U256::zero();
    assert_eq!(market.try_supply(zero, zero), Err(Error::ZeroAmount.into()));
    assert_eq!(market.try_withdraw(zero), Err(Error::ZeroAmount.into()));
    assert_eq!(market.try_borrow(zero), Err(Error::ZeroAmount.into()));
    assert_eq!(market.try_repay(zero), Err(Error::ZeroAmount.into()));
}

// --- interest accrual over time ---

#[test]
fn interest_accrues_over_time_for_borrowers_and_suppliers() {
    let (env, _token, mut market) = seeded(10_000, 5_000);
    let alice = env.get_account(ADMIN);
    let bob = env.get_account(BOB);

    // u = 0.5, rate = 0.01 + 0.1 * 0.5/0.8 = 0.0725 RAY per second.
    let rate = ray() * U256::from(725u64) / U256::from(10_000u64);
    assert_eq!(market.borrow_rate(), rate);

    env.advance_block_time(1_000); // exactly one second
                                   // interest = floor(5_000 * 0.0725) = 362; reserves = floor(36.2) = 36.
    assert_eq!(market.total_borrows(), U256::from(5_362u64));
    assert_eq!(market.total_reserves(), U256::from(36u64));
    // Bob's debt: ceil(5_000 * 1.0725) = 5_363.
    assert_eq!(market.borrow_balance_of(bob), U256::from(5_363u64));
    // Suppliers earn: pool = 5_000 cash + 5_362 borrows - 36 reserves
    // = 10_326 over 10_000 shares; alice holds 9_000 (1_000 locked):
    // floor(9_000 * 10_326 / 10_000) = 9_293.
    assert_eq!(market.supply_balance_of(alice), U256::from(9_293u64));
    assert_eq!(
        market.exchange_rate(),
        U256::from(10_326u64) * ray() / U256::from(10_000u64)
    );

    // Storing the accrual matches the simulated views exactly.
    market.accrue_interest();
    assert_eq!(market.total_borrows(), U256::from(5_362u64));
    assert_eq!(market.total_reserves(), U256::from(36u64));
    assert_eq!(market.supply_balance_of(alice), U256::from(9_293u64));
}

#[test]
fn same_block_calls_accrue_nothing_and_growth_compounds_across_windows() {
    let (env, _token, mut market) = seeded(10_000, 5_000);
    market.accrue_interest();
    assert_eq!(market.total_borrows(), U256::from(5_000u64));

    env.advance_block_time(1_000);
    market.accrue_interest();
    let borrows_1 = market.total_borrows();
    let rate_1 = market.exchange_rate();
    market.accrue_interest(); // same block: no double accrual
    assert_eq!(market.total_borrows(), borrows_1);

    env.advance_block_time(1_000);
    // Second window compounds on the grown borrows at higher utilization.
    assert!(market.total_borrows() > borrows_1 + U256::from(362u64));
    assert!(market.exchange_rate() > rate_1);
}

// --- rate model at and above the kink ---

#[test]
fn borrow_rate_at_the_kink_is_base_plus_slope1() {
    let (_env, _token, market) = seeded(10_000, 8_000);
    // u = 8_000 / 10_000 = 0.8 RAY = kink exactly.
    assert_eq!(market.utilization(), kink());
    // rate = 0.01 + 0.1 * (0.8/0.8) = 0.11 RAY.
    assert_eq!(
        market.borrow_rate(),
        ray() * U256::from(11u64) / U256::from(100u64)
    );
}

#[test]
fn borrow_rate_above_the_kink_adds_the_jump_slope() {
    let (env, _token, mut market) = seeded(10_000, 8_000);
    env.set_caller(env.get_account(BOB));
    market.borrow(U256::from(1_000u64)); // same block: no interest yet
                                         // u = 9_000 / 10_000 = 0.9 RAY.
    assert_eq!(
        market.utilization(),
        ray() * U256::from(9u64) / U256::from(10u64)
    );
    // rate = 0.01 + 0.1 + 1.0 * (0.9-0.8)/(1-0.8) = 0.61 RAY.
    assert_eq!(
        market.borrow_rate(),
        ray() * U256::from(61u64) / U256::from(100u64)
    );
}

#[test]
fn supply_rate_is_borrow_rate_times_utilization_net_of_reserves() {
    let (_env, _token, market) = seeded(10_000, 5_000);
    // 0.0725 * 0.5 * 0.9 = 0.032625 RAY.
    assert_eq!(
        market.supply_rate(),
        ray() * U256::from(32_625u64) / U256::from(1_000_000u64)
    );
}

// --- pause & admin ---

#[test]
fn pause_blocks_supply_and_borrow_but_not_exit_paths() {
    let (env, _token, mut market) = seeded(10_000, 5_000);
    market.pause();
    assert!(market.is_paused());
    assert_eq!(
        market.try_supply(U256::from(1_000u64), U256::zero()),
        Err(SecurityError::UnpausedRequired.into())
    );
    env.set_caller(env.get_account(BOB));
    assert_eq!(
        market.try_borrow(U256::from(1_000u64)),
        Err(SecurityError::UnpausedRequired.into())
    );
    // Exit paths stay open while paused.
    market.repay(U256::from(1_000u64));
    env.set_caller(env.get_account(ADMIN));
    market.withdraw(U256::from(1_000u64));

    market.unpause();
    market.supply(U256::from(1_000u64), U256::zero());
}

#[test]
fn only_owner_can_pause_and_set_params() {
    let (env, _token, mut market) = setup();
    env.set_caller(env.get_account(BOB));
    let denied: Result<(), _> = Err(AccessError::CallerNotTheOwner.into());
    assert_eq!(market.try_pause(), denied);
    assert_eq!(
        market.try_set_rate_params(U256::zero(), U256::zero(), U256::zero(), kink()),
        denied
    );
    assert_eq!(market.try_set_collateral_factor(ray()), denied);
    assert!(!market.is_paused());
    assert_eq!(market.base_rate(), base_rate());
    assert_eq!(market.kink(), kink());
}

// --- pool binding & on-behalf paths ---

#[test]
fn set_pool_is_owner_only_and_on_behalf_requires_a_bound_pool() {
    let (env, _token, mut market) = setup();
    let pool = env.get_account(3);
    let bob = env.get_account(BOB);
    // Standalone: no on-behalf access for anyone.
    assert_eq!(market.pool(), None);
    assert_eq!(
        market.try_borrow_on_behalf(bob, U256::one()),
        Err(Error::Unauthorized.into())
    );
    env.set_caller(bob);
    assert_eq!(
        market.try_set_pool(pool),
        Err(AccessError::CallerNotTheOwner.into())
    );
    env.set_caller(env.get_account(ADMIN));
    market.set_pool(pool);
    assert_eq!(market.pool(), Some(pool));
}

#[test]
fn bound_pool_closes_direct_entry_and_acts_on_behalf() {
    let (env, token, mut market) = setup();
    market.supply(U256::from(10_000u64), U256::zero());
    let pool = env.get_account(3);
    market.set_pool(pool);
    // Direct borrow/withdraw are closed for everyone (owner included).
    env.set_caller(env.get_account(BOB));
    assert_eq!(
        market.try_borrow(U256::from(1_000u64)),
        Err(Error::Unauthorized.into())
    );
    env.set_caller(env.get_account(ADMIN));
    assert_eq!(
        market.try_withdraw(U256::from(1_000u64)),
        Err(Error::Unauthorized.into())
    );
    // Non-pool callers cannot use the on-behalf paths.
    let bob = env.get_account(BOB);
    assert_eq!(
        market.try_borrow_on_behalf(bob, U256::from(1_000u64)),
        Err(Error::Unauthorized.into())
    );
    // The pool borrows FOR Bob: debt and tokens land on Bob.
    env.set_caller(pool);
    market.borrow_on_behalf(bob, U256::from(1_000u64));
    assert_eq!(market.borrow_balance_of(bob), U256::from(1_000u64));
    assert_eq!(token.balance_of(&bob), U256::from(SUPPLY + 1_000));
    assert_eq!(market.borrow_balance_of(pool), U256::zero());
    // The pool withdraws FOR Alice: shares burned from and tokens to Alice
    // (she held 9_000 of the 10_000 first-supply shares, 1_000 locked).
    let alice = env.get_account(ADMIN);
    market.withdraw_on_behalf(alice, U256::from(2_000u64));
    assert_eq!(market.supply_balance_of(alice), U256::from(7_000u64));
    assert_eq!(token.balance_of(&alice), U256::from(SUPPLY - 8_000));
}

#[test]
fn repay_on_behalf_lets_third_parties_settle_a_debt() {
    let (env, token, mut market) = seeded(10_000, 5_000);
    let bob = env.get_account(BOB);
    let carol = env.get_account(CAROL);
    // Carol pays part of Bob's debt from her own balance...
    env.set_caller(carol);
    assert_eq!(
        market.repay_on_behalf(bob, U256::from(2_000u64)),
        U256::from(2_000u64)
    );
    assert_eq!(market.borrow_balance_of(bob), U256::from(3_000u64));
    assert_eq!(token.balance_of(&carol), U256::from(SUPPLY - 2_000));
    // ...and an overpay pulls only the outstanding remainder.
    assert_eq!(
        market.repay_on_behalf(bob, U256::from(SUPPLY)),
        U256::from(3_000u64)
    );
    assert_eq!(market.borrow_balance_of(bob), U256::zero());
    assert_eq!(token.balance_of(&carol), U256::from(SUPPLY - 5_000));
}

#[test]
fn seize_moves_shares_and_is_pool_only() {
    let (env, _token, mut market) = setup();
    market.supply(U256::from(10_000u64), U256::zero());
    let pool = env.get_account(3);
    market.set_pool(pool);
    let alice = env.get_account(ADMIN);
    let bob = env.get_account(BOB);
    assert_eq!(
        market.try_seize(alice, bob, U256::one()),
        Err(Error::Unauthorized.into())
    );
    env.set_caller(pool);
    market.seize(alice, bob, U256::from(4_000u64));
    // Pure share transfer: totals and pool cash untouched. Alice started
    // with 9_000 of the 10_000 first-supply shares (1_000 locked).
    assert_eq!(market.supply_shares_of(alice), U256::from(5_000u64));
    assert_eq!(market.supply_shares_of(bob), U256::from(4_000u64));
    assert_eq!(market.total_supply(), U256::from(10_000u64));
    assert_eq!(market.cash(), U256::from(10_000u64));
    // Seizing more than held or nothing at all reverts.
    assert_eq!(
        market.try_seize(alice, bob, U256::from(7_000u64)),
        Err(Error::InsufficientBalance.into())
    );
    assert_eq!(
        market.try_seize(alice, bob, U256::zero()),
        Err(Error::ZeroAmount.into())
    );
}

#[test]
fn owner_set_rate_params_takes_effect_and_validates_kink() {
    let (_env, _token, mut market) = seeded(10_000, 5_000);
    market.set_rate_params(U256::zero(), U256::zero(), U256::zero(), kink());
    assert_eq!(market.borrow_rate(), U256::zero());
    assert_eq!(
        market.try_set_rate_params(U256::zero(), U256::zero(), U256::zero(), ray()),
        Err(Error::InvalidParameter.into())
    );
    market.set_collateral_factor(ray() / U256::from(2u64));
    assert_eq!(market.collateral_factor(), ray() / U256::from(2u64));
}
