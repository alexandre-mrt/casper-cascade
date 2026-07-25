//! End-to-end cross-module integration test on OdraVM: proves the Cascade
//! protocol composes across `amm` (Factory + Router + Pair), the TWAP-fed
//! [`crate::oracle::PriceOracle`] and the lending risk engine
//! ([`crate::pool::LendingPool`] + [`crate::market::Market`]).
//!
//! Flow under test:
//! 1. A `Pair(C, B)` is deployed in canonical order, registered in the
//!    `Factory` and seeded through the `Router`.
//! 2. The oracle prices collateral token C via the pair's REAL cumulative-
//!    price TWAP (`set_twap_source`) — no manual price mirror for C. Borrow
//!    token B is the unit of account and gets a manual 1-WAD price (the TWAP
//!    quotes C in units of B, so B itself must be pinned).
//! 3. A borrower posts C and borrows B near the collateral limit (HF >= 1).
//! 4. A large C -> B swap through the Router crashes C's AMM price; after an
//!    `update_twap` poke and an elapsed window the oracle reflects it.
//! 5. The borrower's health factor drops below 1 WAD and a liquidator
//!    profitably liquidates through the pool, seizing collateral + 8% bonus.
use crate::market::{Market, MarketHostRef, MarketInitArgs};
use crate::oracle::{PriceOracle, PriceOracleInitArgs};
use crate::pool::{LendingPool, LendingPoolInitArgs};
use amm::factory::{Factory, FactoryInitArgs};
use amm::pair::{Pair, PairHostRef, PairInitArgs};
use amm::router::{Router, RouterInitArgs};
use cascade_common::errors::Error;
use cascade_common::math::{RAY, WAD};
use mock_token::mock_token::{MockToken, MockTokenHostRef, MockTokenInitArgs};
use odra::casper_types::U256;
use odra::host::{Deployer, HostEnv};
use odra::prelude::*;

const ADMIN: usize = 0; // owner of factory/oracle/markets/pool; AMM LP + trader
const BORROWER: usize = 1; // posts C collateral, borrows B through the pool
const LIQ: usize = 2; // liquidator

const SUPPLY: u64 = 1_000_000_000; // ADMIN's initial balance of each token
const AMM_C: u64 = 100_000; // pair seed: C side
const AMM_B: u64 = 400_000; // pair seed: B side → price(C) = 4 WAD
const B_LIQUIDITY: u64 = 100_000; // ADMIN's market-B seed supply
const MARKET_SEED: u64 = 2_000; // ADMIN's market-C seed (absorbs the dead-share lock)
const COLLATERAL: u64 = 10_000; // BORROWER's C deposit
const BORROW: u64 = 27_000; // near the 30_000 limit (10_000 * 4 * 0.75)
const SWAP_IN: u64 = 100_000; // C dumped into the pair to crash the price
const LIQ_FUNDS: u64 = 100_000; // liquidator's B war chest
const REPAY: u64 = 5_000; // liquidation repay request
const DEADLINE: u64 = u64::MAX;

fn wad() -> U256 {
    U256::from(WAD)
}

fn ray() -> U256 {
    U256::from(RAY)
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

/// Same per-second kink model as the pool tests: base 1%/s, slope1 10%,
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

/// Spot price of `token_c` in units of the pair's other token, WAD, from the
/// pair's live reserves (oriented by which side C landed on after sorting).
fn spot_price_of(pair: &PairHostRef, token_c: Address) -> U256 {
    let (r0, r1) = pair.get_reserves();
    if pair.token0() == token_c {
        r1 * wad() / r0
    } else {
        r0 * wad() / r1
    }
}

#[test]
fn amm_swap_moves_twap_oracle_and_enables_liquidation() {
    let env = odra_test::env();
    let admin = env.get_account(ADMIN);
    let borrower = env.get_account(BORROWER);
    let liq = env.get_account(LIQ);

    // --- 1. AMM: tokens + Pair via Factory + Router, liquidity seeded ---
    let mut token_c = deploy_token(&env, "Collateral", "COL");
    let mut token_b = deploy_token(&env, "Borrowed", "BOR");
    let mut factory = Factory::deploy(&env, FactoryInitArgs { admin });
    // The factory only registers pairs deployed in canonical sorted order.
    let (t0, t1) = if token_c.address() < token_b.address() {
        (token_c.address(), token_b.address())
    } else {
        (token_b.address(), token_c.address())
    };
    let pair = Pair::deploy(
        &env,
        PairInitArgs {
            token0: t0,
            token1: t1,
            factory: factory.address(),
        },
    );
    factory.create_pair(token_c.address(), token_b.address(), pair.address());
    let mut router = Router::deploy(
        &env,
        RouterInitArgs {
            factory: factory.address(),
        },
    );
    assert_eq!(
        factory.get_pair(token_c.address(), token_b.address()),
        Some(pair.address())
    );
    token_c.approve(&router.address(), &U256::from(SUPPLY));
    token_b.approve(&router.address(), &U256::from(SUPPLY));
    router.add_liquidity(
        token_c.address(),
        token_b.address(),
        U256::from(AMM_C),
        U256::from(AMM_B),
        U256::zero(),
        U256::zero(),
        admin,
        DEADLINE,
    );
    // 100_000 C : 400_000 B → spot price(C) = 4 WAD (in B units).
    assert_eq!(
        spot_price_of(&pair, token_c.address()),
        wad() * U256::from(4u64)
    );

    // --- 2. Oracle bound to the REAL pair TWAP + lending stack wiring ---
    let mut oracle = PriceOracle::deploy(&env, PriceOracleInitArgs { admin });
    // B is the unit of account: manual 1 WAD. C is priced by the pair TWAP
    // (which quotes C in B units) — the real cross-module price path.
    oracle.set_price(token_b.address(), wad());
    oracle.set_twap_source(token_c.address(), pair.address());
    let mut market_c = deploy_market(
        &env,
        token_c.address(),
        ray() * U256::from(3u64) / U256::from(4u64), // 75%
    );
    let mut market_b = deploy_market(&env, token_b.address(), ray() / U256::from(2u64));
    let mut pool = LendingPool::deploy(
        &env,
        LendingPoolInitArgs {
            oracle: oracle.address(),
            admin,
        },
    );
    pool.register_market(market_c.address());
    pool.register_market(market_b.address());
    market_c.set_pool(pool.address());
    market_b.set_pool(pool.address());

    // Fund + approve the actors, seed both markets (all still at t = 0).
    // ADMIN's small C seed absorbs market C's permanent MINIMUM_SHARES
    // dead-share lock, so the borrower's shares stay exactly 1:1.
    token_c.mint(borrower, U256::from(COLLATERAL));
    token_b.mint(liq, U256::from(LIQ_FUNDS));
    token_b.approve(&market_b.address(), &U256::from(SUPPLY));
    market_b.supply(U256::from(B_LIQUIDITY), U256::zero());
    token_c.approve(&market_c.address(), &U256::from(SUPPLY));
    market_c.supply(U256::from(MARKET_SEED), U256::zero());
    env.set_caller(borrower);
    token_c.approve(&market_c.address(), &U256::from(COLLATERAL));
    market_c.supply(U256::from(COLLATERAL), U256::zero());
    env.set_caller(liq);
    // Liquidation repayments are pulled by the POOL.
    token_b.approve(&pool.address(), &U256::from(LIQ_FUNDS));
    env.set_caller(admin);

    // --- 3. TWAP window elapses; borrower levers up near the limit ---
    env.advance_block_time(1_000);
    // Constant reserves over [0, 1000] ms → TWAP = spot = 4 WAD exactly.
    assert_eq!(
        oracle.get_price(token_c.address()),
        wad() * U256::from(4u64)
    );
    env.set_caller(borrower);
    // Limit: 10_000 C * 4 WAD * 0.75 = 30_000 WAD-units; 27_000 fits.
    pool.borrow(token_b.address(), U256::from(BORROW));
    env.set_caller(admin);
    let hf = pool.health_factor(borrower);
    // HF = 30_000e18 * 1e18 / 27_000e18 = floor(10/9 * 1e18).
    assert_eq!(hf, wad() * U256::from(30_000u64) / U256::from(27_000u64));
    assert!(hf >= wad());
    // The position is healthy → liquidation must revert, changing nothing.
    env.set_caller(liq);
    assert_eq!(
        pool.try_liquidate(
            borrower,
            token_b.address(),
            U256::from(REPAY),
            token_c.address(),
        ),
        Err(Error::HealthyPosition.into())
    );
    env.set_caller(admin);
    assert_eq!(market_b.borrow_balance_of(borrower), U256::from(BORROW));

    // --- 4. AMM swap crashes C; the oracle picks it up via the TWAP ---
    let price_before = oracle.get_price(token_c.address());
    // Dump 100_000 C through the ROUTER (real periphery path):
    // out = 100_000*9970*400_000 / (100_000*10_000 + 100_000*9970) = 199_699
    // → reserves become 200_000 C : 200_301 B.
    let out = router.swap_exact_in(
        U256::from(SWAP_IN),
        U256::zero(),
        vec![token_c.address(), token_b.address()],
        admin,
        DEADLINE,
    );
    assert_eq!(out, U256::from(199_699u64));
    // Permissionless poke starts a fresh TWAP window at the post-swap price.
    env.set_caller(liq);
    oracle.update_twap(token_c.address());
    env.set_caller(admin);
    env.advance_block_time(1_000);
    // New window [1000, 2000] ms at constant post-swap reserves → the TWAP
    // equals the new spot exactly: 200_301 * 1e18 / 200_000 = 1.001505e18.
    let price_after = oracle.get_price(token_c.address());
    assert_eq!(price_after, spot_price_of(&pair, token_c.address()));
    assert_eq!(price_after, U256::from(1_001_505_000_000_000_000u64));
    assert!(price_after < price_before);

    // --- 5. The price drop flows into the risk engine: HF < 1 ---
    // market_b at t=2000: u = 27_000/100_000 = 0.27 RAY, rate = 0.01 +
    // 0.1*0.27/0.8 = 0.04375/s → debt = ceil(27_000 * 1.04375) = 28_182.
    let debt = market_b.borrow_balance_of(borrower);
    assert_eq!(debt, U256::from(28_182u64));
    let (collateral_value, borrow_value) = pool.account_liquidity(borrower);
    // Valuations use the LIVE oracle outputs — TWAP for C, manual for B.
    assert_eq!(
        collateral_value,
        U256::from(COLLATERAL) * price_after * U256::from(3u64) / U256::from(4u64)
    );
    assert_eq!(borrow_value, debt * wad());
    let hf = pool.health_factor(borrower);
    assert!(hf < wad(), "position must be underwater, hf = {hf}");

    // --- 6. Liquidation: repay B, seize C shares + 8% bonus ---
    let borrower_shares_before = market_c.supply_shares_of(borrower);
    assert_eq!(borrower_shares_before, U256::from(COLLATERAL));
    env.set_caller(liq);
    let seized = pool.liquidate(
        borrower,
        token_b.address(),
        U256::from(REPAY),
        token_c.address(),
    );
    env.set_caller(admin);
    // pay = min(5_000, close_factor 50% of 28_182) = 5_000 B (value 5_000e18).
    // Seize value = 5_000e18 * 1.08 = 5_400e18 → underlying =
    // ceil(5_400e18 / 1.001505e18) = 5_392 C → 5_392 shares (rate = 1 RAY,
    // market C has no borrows).
    assert_eq!(seized, U256::from(5_392u64));
    // The liquidator got the shares, the borrower lost exactly those shares.
    assert_eq!(market_c.supply_shares_of(liq), seized);
    assert_eq!(
        market_c.supply_shares_of(borrower),
        borrower_shares_before - seized
    );
    // Bonus check at oracle prices: seized value >= repaid value * 1.08
    // (seizure rounds up in the liquidator's favor).
    let seized_value = seized * price_after;
    let repaid_value = U256::from(REPAY) * wad();
    assert!(seized_value >= repaid_value * U256::from(108u64) / U256::from(100u64));
    // Debt shrank by exactly the repaid amount; the liquidator paid it.
    assert_eq!(market_b.borrow_balance_of(borrower), debt - U256::from(REPAY));
    assert_eq!(
        token_b.balance_of(&liq),
        U256::from(LIQ_FUNDS - REPAY)
    );
    // No repayment residue stuck on the pool contract.
    assert_eq!(token_b.balance_of(&pool.address()), U256::zero());
}
