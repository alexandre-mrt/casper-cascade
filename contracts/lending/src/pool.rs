//! Cascade risk engine ("Comptroller"): market registry + cross-market
//! collateral accounting, borrow/withdraw gating and liquidations.
//!
//! # Architecture (per ground-truth refinement)
//! Split into a thin [`MarketRegistry`] submodule (register/lookup/enumerate
//! markets, dependency-free) and the risk-engine methods on [`LendingPool`]
//! (aggregate liquidity, health factor, gates, liquidation routing). The pool
//! owns the oracle reference; markets stay oracle-free.
//!
//! # On-behalf model (documented contract)
//! Markets start standalone; ops binds each to this pool via
//! `Market::set_pool(pool)` after [`LendingPool::register_market`]. Once
//! bound, direct `Market::borrow`/`Market::withdraw` revert and users call
//! [`LendingPool::borrow`] / [`LendingPool::withdraw`] instead: the pool
//! checks the HYPOTHETICAL post-action liquidity, then calls the pool-only
//! `borrow_on_behalf`/`withdraw_on_behalf` on the market — the user is always
//! the borrower/supplier-of-record and receives the tokens directly; the pool
//! never holds positions or funds (except transiently during liquidation
//! repay). `supply`/`repay` remain direct on the market (health-improving).
//!
//! # Fixed-point conventions (pinned by tests)
//! - Oracle prices are **WAD** (1e18): account units per smallest underlying
//!   unit ([`crate::oracle::PriceOracle`]).
//! - `collateral_factor` (per market), `close_factor` and `liquidation_bonus`
//!   are **RAY** (1e27) fractions.
//! - **Values** returned by [`LendingPool::account_liquidity`] are WAD account
//!   units: `value = amount * price` — a raw token amount times a WAD price is
//!   already WAD-scaled, NO division. Collateral is then weighted
//!   `rmul(value, collateral_factor)` (÷ RAY), rounded DOWN (against the
//!   borrower — protocol-safe).
//! - [`LendingPool::health_factor`] is **WAD**:
//!   `collateral_value * 1e18 / borrow_value` (floor); `U256::MAX` when there
//!   is no debt; `< 1e18` ⇔ liquidatable; the borrow/withdraw gates allow the
//!   boundary `borrow_value == collateral_value` (HF exactly 1).
//! - Liquidation seizure rounds UP at each step (value × (1+bonus), value →
//!   collateral units, units → shares) — in the liquidator's favor, so a
//!   liquidation is never under-compensated by rounding dust.
//!
//! # Accrual
//! Market views (`supply_balance_of`/`borrow_balance_of`/`exchange_rate`)
//! simulate accrual to the current block time exactly (pinned by market
//! tests), so the read-only [`LendingPool::account_liquidity`] /
//! [`LendingPool::health_factor`] are always interest-inclusive without
//! mutating. The mutating flows (`borrow`/`withdraw`/`liquidate`) additionally
//! call `accrue_interest()` on the touched markets before acting, so stored
//! state is settled at the gate's valuation.
use crate::market::MarketContractRef;
use crate::oracle::PriceOracleContractRef;
use cascade_common::errors::Error;
use cascade_common::guards::{Ownable, ReentrancyGuard};
use cascade_common::math::{mul_div, mul_div_up, ray, rmul, wad};
use odra::casper_types::U256;
use odra::prelude::*;
use odra::ContractRef;
use odra_modules::cep18_token::Cep18ContractRef;

/// Default close factor: at most 50% of the outstanding debt can be repaid in
/// a single liquidation (Compound-style), as a percentage turned into RAY.
pub const DEFAULT_CLOSE_FACTOR_PERCENT: u64 = 50;
/// Default liquidation bonus: the liquidator seizes collateral worth 108% of
/// the value repaid (8% incentive), as a percentage turned into RAY.
pub const DEFAULT_LIQUIDATION_BONUS_PERCENT: u64 = 8;
/// Percent denominator for the RAY defaults above.
const PERCENT: u64 = 100;

/// Thin market registry: `underlying -> market` with an enumerable index.
/// Dependency-free (no oracle, no cross-contract reads) per the ground-truth
/// split; the risk engine resolves underlyings before registering.
#[odra::module]
pub struct MarketRegistry {
    /// Market address per underlying CEP-18 token.
    by_underlying: Mapping<Address, Address>,
    /// Enumerable index over registered market addresses.
    index: Mapping<u32, Address>,
    /// Number of registered markets.
    count: Var<u32>,
}

impl MarketRegistry {
    /// Registers `market` for `underlying`. Reverts [`Error::MarketExists`]
    /// when the underlying already has a market (dedup).
    pub fn register(&mut self, underlying: Address, market: Address) {
        if self.by_underlying.get(&underlying).is_some() {
            self.env().revert(Error::MarketExists);
        }
        self.by_underlying.set(&underlying, market);
        let count = self.count.get_or_default();
        self.index.set(&count, market);
        self.count.set(count + 1);
    }

    /// Market registered for `underlying`, if any.
    pub fn market_of(&self, underlying: &Address) -> Option<Address> {
        self.by_underlying.get(underlying)
    }

    /// Number of registered markets.
    pub fn market_count(&self) -> u32 {
        self.count.get_or_default()
    }

    /// Market at position `index`; reverts [`Error::IndexOutOfBounds`] past
    /// the end.
    pub fn market_at(&self, index: u32) -> Address {
        self.index
            .get(&index)
            .unwrap_or_revert_with(self, Error::IndexOutOfBounds)
    }
}

/// Risk engine + registry for the Cascade lending protocol (see module docs
/// for the on-behalf model and fixed-point conventions).
#[odra::module]
pub struct LendingPool {
    ownable: SubModule<Ownable>,
    guard: SubModule<ReentrancyGuard>,
    registry: SubModule<MarketRegistry>,
    /// Price oracle consulted for every valuation (the pool owns the oracle).
    oracle: Var<Address>,
    /// Max debt fraction repayable per liquidation, RAY in (0, 1].
    close_factor: Var<U256>,
    /// Extra collateral fraction seized by the liquidator, RAY in [0, 1].
    liquidation_bonus: Var<U256>,
}

#[odra::module]
impl LendingPool {
    /// Initializes the pool with the [`crate::oracle::PriceOracle`] at
    /// `oracle` and `admin` as owner. Close factor and liquidation bonus
    /// start at their defaults (50% / 8%) and are owner-tunable.
    pub fn init(&mut self, oracle: Address, admin: Address) {
        self.ownable.init(admin);
        self.oracle.set(oracle);
        self.close_factor
            .set(ray() * U256::from(DEFAULT_CLOSE_FACTOR_PERCENT) / U256::from(PERCENT));
        self.liquidation_bonus
            .set(ray() * U256::from(DEFAULT_LIQUIDATION_BONUS_PERCENT) / U256::from(PERCENT));
    }

    // --- registry ---

    /// Owner-only: registers `market`, keyed by its own `get_underlying()`.
    /// Reverts [`Error::MarketExists`] when a market is already registered
    /// for that underlying (dedup).
    pub fn register_market(&mut self, market: Address) {
        self.ownable.assert_owner(&self.env().caller());
        let underlying = MarketContractRef::new(self.env(), market).get_underlying();
        self.registry.register(underlying, market);
    }

    /// Market registered for `underlying`, if any.
    pub fn market_of(&self, underlying: Address) -> Option<Address> {
        self.registry.market_of(&underlying)
    }

    /// Number of registered markets.
    pub fn markets_count(&self) -> u32 {
        self.registry.market_count()
    }

    /// Registered market at `index`; reverts [`Error::IndexOutOfBounds`]
    /// past the end.
    pub fn market_at(&self, index: u32) -> Address {
        self.registry.market_at(index)
    }

    // --- risk engine: views ---

    /// `(collateral_value, borrow_value)` of `user` across ALL registered
    /// markets, both in WAD account units (see module docs for scaling):
    /// `collateral += rmul(supply_balance * price, collateral_factor)` and
    /// `borrow += borrow_balance * price`. Markets where the user has no
    /// position are skipped (their price is not consulted). Interest is
    /// included via the markets' simulated-accrual views.
    ///
    /// Missing-price semantics (liquidation-safe by construction):
    /// - a COLLATERAL-only leg whose price is unavailable is valued at ZERO
    ///   (skipped) — conservative, so a lost collateral price can only make
    ///   the account look LESS healthy and can never block its liquidation;
    /// - a DEBT leg whose price is unavailable reverts
    ///   [`Error::PriceUnavailable`] — debt must never be under-counted, so
    ///   assets with open borrows are required to stay priced (ops
    ///   invariant: never unset the price of a borrow-enabled asset).
    pub fn account_liquidity(&self, user: Address) -> (U256, U256) {
        self.liquidity_with(user, None, U256::zero(), U256::zero())
    }

    /// Health factor of `user` in WAD:
    /// `collateral_value * 1e18 / borrow_value` (floor), or `U256::MAX` with
    /// no debt. `< 1e18` means liquidatable.
    pub fn health_factor(&self, user: Address) -> U256 {
        let (collateral, borrow) = self.account_liquidity(user);
        if borrow.is_zero() {
            return U256::MAX;
        }
        mul_div(collateral, wad(), borrow).unwrap_or_revert_with(self, Error::Overflow)
    }

    /// Reverts [`Error::InsufficientCollateral`] if borrowing `amount` more
    /// underlying from `market` would leave `user` with
    /// `borrow_value > collateral_value` (HF < 1). `market` must be
    /// registered ([`Error::InvalidToken`] otherwise). Direct SDK-callable
    /// gate; [`Self::borrow`] applies it internally.
    pub fn require_borrow_allowed(&self, user: Address, market: Address, amount: U256) {
        self.assert_registered(&market);
        self.assert_liquidity_after(user, market, amount, U256::zero());
    }

    /// Reverts [`Error::InsufficientCollateral`] if withdrawing `amount`
    /// underlying from `market` would leave `user` with
    /// `borrow_value > collateral_value` (HF < 1). `market` must be
    /// registered ([`Error::InvalidToken`] otherwise).
    pub fn require_withdraw_allowed(&self, user: Address, market: Address, amount: U256) {
        self.assert_registered(&market);
        self.assert_liquidity_after(user, market, U256::zero(), amount);
    }

    /// Configured price oracle.
    pub fn get_oracle(&self) -> Address {
        self.oracle.get_or_revert_with(Error::PriceUnavailable)
    }

    /// Max debt fraction repayable per liquidation (RAY).
    pub fn close_factor(&self) -> U256 {
        self.close_factor.get_or_default()
    }

    /// Liquidator's collateral bonus fraction (RAY).
    pub fn liquidation_bonus(&self) -> U256 {
        self.liquidation_bonus.get_or_default()
    }

    // --- risk engine: gated user flows ---

    /// Borrows `amount` of `asset` for the caller from its registered
    /// market, gated on hypothetical post-borrow liquidity
    /// ([`Error::InsufficientCollateral`]). Tokens and debt go directly to
    /// the caller via `Market::borrow_on_behalf`. Reverts
    /// [`Error::InvalidToken`] for an unregistered asset.
    pub fn borrow(&mut self, asset: Address, amount: U256) {
        self.guard.start();
        let market = self.market_of_or_revert(&asset);
        let mut market_ref = MarketContractRef::new(self.env(), market);
        market_ref.accrue_interest();
        let caller = self.env().caller();
        self.assert_liquidity_after(caller, market, amount, U256::zero());
        market_ref.borrow_on_behalf(caller, amount);
        self.guard.end();
    }

    /// Withdraws `amount` of `asset` for the caller from its registered
    /// market, gated on hypothetical post-withdraw liquidity
    /// ([`Error::InsufficientCollateral`]). Suppliers without debt pass the
    /// gate unconditionally.
    pub fn withdraw(&mut self, asset: Address, amount: U256) {
        self.guard.start();
        let market = self.market_of_or_revert(&asset);
        let mut market_ref = MarketContractRef::new(self.env(), market);
        market_ref.accrue_interest();
        let caller = self.env().caller();
        self.assert_liquidity_after(caller, market, U256::zero(), amount);
        market_ref.withdraw_on_behalf(caller, amount);
        self.guard.end();
    }

    /// Liquidates an unhealthy `borrower` (HF < 1 WAD, else
    /// [`Error::HealthyPosition`]): the caller repays
    /// `min(repay_amount, close_factor * debt)` of the borrower's
    /// `repay_asset` debt (pulled from the caller — approve THIS POOL on the
    /// repay token first) and seizes collateral-market supply shares worth
    /// `repaid_value * (1 + liquidation_bonus)` at oracle prices, credited to
    /// the caller. Seizure sizing rounds in the liquidator's favor; if the
    /// borrower's collateral cannot cover it the whole call reverts
    /// (`InsufficientBalance`) — pick a smaller `repay_amount`. Returns the
    /// seized share amount.
    pub fn liquidate(
        &mut self,
        borrower: Address,
        repay_asset: Address,
        repay_amount: U256,
        collateral_asset: Address,
    ) -> U256 {
        self.guard.start();
        let repay_market = self.market_of_or_revert(&repay_asset);
        let collateral_market = self.market_of_or_revert(&collateral_asset);
        let mut repay_ref = MarketContractRef::new(self.env(), repay_market);
        let mut collateral_ref = MarketContractRef::new(self.env(), collateral_market);
        repay_ref.accrue_interest();
        collateral_ref.accrue_interest();
        if self.health_factor(borrower) >= wad() {
            self.env().revert(Error::HealthyPosition);
        }
        // Close-factor cap: at most `close_factor` of the current debt.
        let debt = repay_ref.borrow_balance_of(borrower);
        let max_close = rmul(debt, self.close_factor.get_or_default())
            .unwrap_or_revert_with(self, Error::Overflow);
        let pay = repay_amount.min(max_close);
        if pay.is_zero() {
            self.env().revert(Error::ZeroAmount);
        }
        // Pull the repayment from the liquidator, then settle the borrower's
        // debt through the market (which pulls the exact amount from us).
        let caller = self.env().caller();
        let this = self.env().self_address();
        let mut repay_token = Cep18ContractRef::new(self.env(), repay_asset);
        repay_token.transfer_from(&caller, &this, &pay);
        repay_token.approve(&repay_market, &pay);
        repay_ref.repay_on_behalf(borrower, pay);
        // Seize collateral shares worth pay * price_repay * (1 + bonus).
        let shares = self.seizable_shares(&collateral_ref, &repay_asset, &collateral_asset, pay);
        collateral_ref.seize(borrower, caller, shares);
        self.guard.end();
        shares
    }

    // --- admin ---

    /// Owner-only: sets the close factor, RAY in (0, 1]. Reverts
    /// [`Error::InvalidParameter`] outside that range.
    pub fn set_close_factor(&mut self, close_factor: U256) {
        self.ownable.assert_owner(&self.env().caller());
        if close_factor.is_zero() || close_factor > ray() {
            self.env().revert(Error::InvalidParameter);
        }
        self.close_factor.set(close_factor);
    }

    /// Owner-only: sets the liquidation bonus, RAY in [0, 1]. Reverts
    /// [`Error::InvalidParameter`] above 100%.
    pub fn set_liquidation_bonus(&mut self, liquidation_bonus: U256) {
        self.ownable.assert_owner(&self.env().caller());
        if liquidation_bonus > ray() {
            self.env().revert(Error::InvalidParameter);
        }
        self.liquidation_bonus.set(liquidation_bonus);
    }
}

impl LendingPool {
    /// Registered market for `asset`, or [`Error::InvalidToken`].
    fn market_of_or_revert(&self, asset: &Address) -> Address {
        self.registry
            .market_of(asset)
            .unwrap_or_revert_with(self, Error::InvalidToken)
    }

    /// Reverts [`Error::InvalidToken`] unless `market` is the registered
    /// market for its own underlying (prevents gating against a foreign
    /// market address).
    fn assert_registered(&self, market: &Address) {
        let underlying = MarketContractRef::new(self.env(), *market).get_underlying();
        if self.registry.market_of(&underlying) != Some(*market) {
            self.env().revert(Error::InvalidToken);
        }
    }

    /// Reverts [`Error::InsufficientCollateral`] when the position after the
    /// hypothetical action (`add_borrow` more debt and/or `sub_supply` less
    /// collateral on `target`) has `borrow_value > collateral_value`.
    fn assert_liquidity_after(
        &self,
        user: Address,
        target: Address,
        add_borrow: U256,
        sub_supply: U256,
    ) {
        let (collateral, borrow) = self.liquidity_with(user, Some(target), add_borrow, sub_supply);
        if borrow > collateral {
            self.env().revert(Error::InsufficientCollateral);
        }
    }

    /// Aggregates `(collateral_value, borrow_value)` in WAD account units
    /// over all registered markets, applying the hypothetical deltas on
    /// `target` (see module docs for the scaling convention). `sub_supply`
    /// saturates at zero — the market itself is authoritative for balance
    /// underflow.
    fn liquidity_with(
        &self,
        user: Address,
        target: Option<Address>,
        add_borrow: U256,
        sub_supply: U256,
    ) -> (U256, U256) {
        let oracle = PriceOracleContractRef::new(self.env(), self.get_oracle());
        let mut collateral_value = U256::zero();
        let mut borrow_value = U256::zero();
        for i in 0..self.registry.market_count() {
            let market = self.registry.market_at(i);
            let market_ref = MarketContractRef::new(self.env(), market);
            let mut supplied = market_ref.supply_balance_of(user);
            let mut borrowed = market_ref.borrow_balance_of(user);
            if target == Some(market) {
                supplied = supplied.saturating_sub(sub_supply);
                borrowed = borrowed
                    .checked_add(add_borrow)
                    .unwrap_or_revert_with(self, Error::Overflow);
            }
            if supplied.is_zero() && borrowed.is_zero() {
                continue; // no position: don't require a price for this asset
            }
            let (collateral, borrow) =
                self.position_values(&oracle, &market_ref, supplied, borrowed);
            collateral_value = collateral_value
                .checked_add(collateral)
                .unwrap_or_revert_with(self, Error::Overflow);
            borrow_value = borrow_value
                .checked_add(borrow)
                .unwrap_or_revert_with(self, Error::Overflow);
        }
        (collateral_value, borrow_value)
    }

    /// WAD `(collateral, borrow)` value contribution of one market position
    /// under the missing-price semantics documented on
    /// [`Self::account_liquidity`]: an unpriced collateral-only leg counts
    /// as zero (never blocks liquidation); an unpriced debt leg reverts
    /// [`Error::PriceUnavailable`] (debt is never under-counted).
    fn position_values(
        &self,
        oracle: &PriceOracleContractRef,
        market_ref: &MarketContractRef,
        supplied: U256,
        borrowed: U256,
    ) -> (U256, U256) {
        let underlying = market_ref.get_underlying();
        if borrowed.is_zero() && !oracle.has_price(underlying) {
            // Collateral-only leg with no price: value it at ZERO. This is
            // the conservative direction — the account can only look less
            // healthy, so liquidation of an insolvent borrower holding an
            // unpriced collateral can never be bricked by the oracle.
            return (U256::zero(), U256::zero());
        }
        // Debt legs (and priced collateral) go through get_price, which
        // reverts PriceUnavailable rather than ever returning 0.
        let price = oracle.get_price(underlying);
        let mut collateral = U256::zero();
        if !supplied.is_zero() {
            // amount (raw) * price (WAD) = value (WAD); weight ÷ RAY, floor.
            let value = supplied
                .checked_mul(price)
                .unwrap_or_revert_with(self, Error::Overflow);
            collateral = rmul(value, market_ref.collateral_factor())
                .unwrap_or_revert_with(self, Error::Overflow);
        }
        let mut borrow = U256::zero();
        if !borrowed.is_zero() {
            borrow = borrowed
                .checked_mul(price)
                .unwrap_or_revert_with(self, Error::Overflow);
        }
        (collateral, borrow)
    }

    /// Collateral-market shares worth `pay * price_repay * (1 + bonus)`,
    /// every step rounded UP (liquidator-favoring; module docs).
    fn seizable_shares(
        &self,
        collateral_ref: &MarketContractRef,
        repay_asset: &Address,
        collateral_asset: &Address,
        pay: U256,
    ) -> U256 {
        let oracle = PriceOracleContractRef::new(self.env(), self.get_oracle());
        let repay_price = oracle.get_price(*repay_asset);
        let collateral_price = oracle.get_price(*collateral_asset);
        let repay_value = pay
            .checked_mul(repay_price)
            .unwrap_or_revert_with(self, Error::Overflow);
        let bonus_scale = ray()
            .checked_add(self.liquidation_bonus.get_or_default())
            .unwrap_or_revert_with(self, Error::Overflow);
        let seize_value = mul_div_up(repay_value, bonus_scale, ray())
            .unwrap_or_revert_with(self, Error::Overflow);
        let seize_underlying = mul_div_up(seize_value, U256::one(), collateral_price)
            .unwrap_or_revert_with(self, Error::Overflow);
        mul_div_up(seize_underlying, ray(), collateral_ref.exchange_rate())
            .unwrap_or_revert_with(self, Error::Overflow)
    }
}

#[cfg(test)]
#[path = "pool_tests.rs"]
mod tests;
