//! Single-asset money market (Compound/Aave-style): interest-bearing supply
//! shares, index-based borrow accrual, utilization kink rate model.
//!
//! # Design
//! - **Units**: token amounts are `U256`; rates, factors and indices are RAY
//!   (1e27) fixed-point. Interest rates are **per second**; block time is
//!   milliseconds, so the accrual factor is `rate * elapsed_ms / 1000` —
//!   computed as one `mul_div`, no early truncation to whole seconds.
//! - **Accrual**: `borrow_index` starts at 1 RAY and compounds by
//!   `(1 + borrow_rate * elapsed)` on every mutation. A user's debt is
//!   `principal * borrow_index / snapshot_index`; principal and snapshot are
//!   refreshed on each borrow/repay. `total_reserves` skims
//!   `reserve_factor` of each interest accrual away from suppliers.
//! - **Shares**: suppliers hold shares over
//!   `total_underlying = cash + total_borrows - total_reserves`. The first
//!   supply mints 1:1 but permanently locks [`MINIMUM_SHARES`] dead shares at
//!   the market's own address (mirroring the AMM pair's minimum-liquidity
//!   lock) so the empty-market share price cannot be inflated by a
//!   supply-1-then-donate attack. `supply` also takes a `min_shares_out`
//!   slippage bound. `cash` is the market's live CEP-18 balance.
//! - **Rounding** (always in the pool's favor): supply shares minted and
//!   supply balances round DOWN; withdraw shares burned and user debt round
//!   UP; aggregate interest and reserve cut round DOWN.
//! - **Views simulate accrual**: `total_borrows()`, `borrow_balance_of()`,
//!   `supply_balance_of()`, `exchange_rate()`, `total_reserves()`,
//!   `utilization()` and the rate views project the stored state to the
//!   current block time without mutating, so quotes are exact even before the
//!   next `accrue_interest()` poke.
//! - **Scope**: cross-market collateral/health gating is the risk engine's
//!   job ([`crate::pool::LendingPool`]) — it reads `supply_balance_of` /
//!   `borrow_balance_of` / `collateral_factor()`. This market only guards its
//!   own liquidity, hence no oracle reference here (the pool owns the oracle).
//! - **Pool binding**: a market starts STANDALONE (direct `borrow`/`withdraw`
//!   open, ungated). Once the owner binds a risk engine via `set_pool`,
//!   direct `borrow`/`withdraw` revert `Unauthorized` and flows must route
//!   through the pool, which performs collateral gating and then calls the
//!   pool-only `borrow_on_behalf`/`withdraw_on_behalf` (the USER stays
//!   borrower/supplier-of-record — the pool never holds a position). `supply`
//!   and `repay` stay direct in both modes (they can only improve a
//!   position's health). Liquidations compose the permissionless
//!   `repay_on_behalf` with the pool-only `seize`.
use cascade_common::errors::Error;
use cascade_common::guards::{Ownable, Pauseable, ReentrancyGuard};
use cascade_common::math::{mul_div, mul_div_up, ray, rmul};
use odra::casper_types::U256;
use odra::prelude::*;
use odra::ContractRef;
use odra_modules::cep18_token::Cep18ContractRef;

/// Block time is milliseconds; interest rates are per second.
pub const MS_PER_SECOND: u64 = 1_000;

/// Dead supply shares permanently locked at the market's own address on the
/// FIRST supply (mirrors the AMM pair's `MINIMUM_LIQUIDITY`). The market
/// never withdraws, borrows against or seizes its own shares, so they are
/// unredeemable forever — keeping `total_supply_shares` bounded away from
/// zero and the share price uninflatable by the classic
/// supply-1-unit-then-donate first-depositor attack.
pub const MINIMUM_SHARES: u64 = 1_000;

/// Aggregate accrual state projected to the current block time.
struct Accrued {
    total_borrows: U256,
    total_reserves: U256,
    borrow_index: U256,
}

/// Single-asset lending market over one external CEP-18 token.
#[odra::module]
pub struct Market {
    underlying: Var<Address>,
    ownable: SubModule<Ownable>,
    pauseable: SubModule<Pauseable>,
    guard: SubModule<ReentrancyGuard>,
    /// Supply shares per user (interest-bearing claim on the pool).
    supply_shares: Mapping<Address, U256>,
    total_supply_shares: Var<U256>,
    /// Borrow principal per user, valued at the user's snapshot index.
    borrow_principal: Mapping<Address, U256>,
    /// Borrow index (RAY) captured at the user's last borrow/repay.
    borrow_snapshot: Mapping<Address, U256>,
    total_borrows: Var<U256>,
    total_reserves: Var<U256>,
    /// Global borrow index, RAY, starts at 1 RAY.
    borrow_index: Var<U256>,
    /// Block time (ms) of the last stored accrual.
    last_accrual_time: Var<u64>,
    /// Rate model params, all RAY per second (kink is a RAY utilization).
    base_rate: Var<U256>,
    slope1: Var<U256>,
    slope2: Var<U256>,
    kink: Var<U256>,
    /// Share of interest diverted to reserves, RAY in [0, 1].
    reserve_factor: Var<U256>,
    /// Collateral weight for the risk engine, RAY in [0, 1].
    collateral_factor: Var<U256>,
    /// Risk engine (LendingPool) authorized for on-behalf flows.
    /// Unset = standalone mode (direct borrow/withdraw open).
    pool: Var<Address>,
}

#[odra::module]
impl Market {
    /// Initializes the market for `underlying` with `admin` as owner.
    /// `base_rate`/`slope1`/`slope2` are RAY per-second rates, `kink` a RAY
    /// utilization in (0, 1), `reserve_factor`/`collateral_factor` RAY
    /// fractions in [0, 1]. Reverts with [`Error::InvalidParameter`] on
    /// out-of-range params.
    #[allow(clippy::too_many_arguments)]
    pub fn init(
        &mut self,
        underlying: Address,
        admin: Address,
        base_rate: U256,
        slope1: U256,
        slope2: U256,
        kink: U256,
        reserve_factor: U256,
        collateral_factor: U256,
    ) {
        self.assert_valid_kink(kink);
        self.assert_valid_fraction(reserve_factor);
        self.assert_valid_fraction(collateral_factor);
        self.underlying.set(underlying);
        self.ownable.init(admin);
        self.total_supply_shares.set(U256::zero());
        self.total_borrows.set(U256::zero());
        self.total_reserves.set(U256::zero());
        self.borrow_index.set(ray());
        self.last_accrual_time.set(self.env().get_block_time());
        self.base_rate.set(base_rate);
        self.slope1.set(slope1);
        self.slope2.set(slope2);
        self.kink.set(kink);
        self.reserve_factor.set(reserve_factor);
        self.collateral_factor.set(collateral_factor);
    }

    /// Accrues interest up to the current block time: grows `total_borrows`
    /// and `borrow_index` by `borrow_rate * elapsed`, skims `reserve_factor`
    /// of the interest into reserves. Permissionless poke; also called at the
    /// start of every mutation.
    pub fn accrue_interest(&mut self) {
        let accrued = self.simulate_accrual();
        self.total_borrows.set(accrued.total_borrows);
        self.total_reserves.set(accrued.total_reserves);
        self.borrow_index.set(accrued.borrow_index);
        self.last_accrual_time.set(self.env().get_block_time());
    }

    /// Pulls `amount` underlying from the caller (requires prior CEP-18
    /// approval) and mints supply shares. The FIRST supply mints 1:1 but
    /// permanently locks [`MINIMUM_SHARES`] of them at the market's own
    /// address (reverting [`Error::InsufficientLiquidity`] when `amount` is
    /// too small to cover the lock); later supplies mint
    /// `amount * total_shares / total_underlying` rounded DOWN. Reverts
    /// [`Error::InsufficientOutput`] when the shares credited to the caller
    /// fall below `min_shares_out` (pass zero for "no minimum").
    pub fn supply(&mut self, amount: U256, min_shares_out: U256) {
        self.guard.start();
        self.pauseable.require_not_paused();
        self.accrue_interest();
        if amount.is_zero() {
            self.env().revert(Error::ZeroAmount);
        }
        let total_shares = self.total_supply_shares.get_or_default();
        let (minted, locked) = self.shares_for_supply(amount, total_shares);
        if minted < min_shares_out {
            self.env().revert(Error::InsufficientOutput);
        }
        let caller = self.env().caller();
        let market = self.env().self_address();
        Cep18ContractRef::new(self.env(), self.get_underlying())
            .transfer_from(&caller, &market, &amount);
        let user_shares = self
            .supply_shares
            .get_or_default(&caller)
            .checked_add(minted)
            .unwrap_or_revert_with(self, Error::Overflow);
        self.supply_shares.set(&caller, user_shares);
        if !locked.is_zero() {
            // First supply: lock the dead shares at the market's own address
            // (it never withdraws/seizes its own shares — unredeemable).
            self.supply_shares.set(&market, locked);
        }
        let new_total = total_shares
            .checked_add(minted)
            .and_then(|x| x.checked_add(locked))
            .unwrap_or_revert_with(self, Error::Overflow);
        self.total_supply_shares.set(new_total);
        self.guard.end();
    }

    /// Withdraws `amount` underlying to the caller, burning
    /// `amount * total_shares / total_underlying` shares rounded UP (the pool
    /// keeps the dust). Reverts [`Error::InsufficientLiquidity`] when the
    /// market's cash cannot cover `amount` and
    /// [`Error::InsufficientBalance`] when the caller lacks the shares.
    /// Allowed while paused so suppliers can always exit. Reverts
    /// [`Error::Unauthorized`] once a pool is bound — exit then routes
    /// through `LendingPool::withdraw`, which gates on post-withdraw health.
    pub fn withdraw(&mut self, amount: U256) {
        self.assert_standalone();
        let caller = self.env().caller();
        self.do_withdraw(caller, amount);
    }

    /// Pool-only: withdraws `amount` underlying on behalf of `account`
    /// (shares burned from and tokens sent to `account`). The pool gates on
    /// hypothetical post-withdraw liquidity before calling.
    pub fn withdraw_on_behalf(&mut self, account: Address, amount: U256) {
        self.assert_pool();
        self.do_withdraw(account, amount);
    }

    /// Lends `amount` underlying to the caller, recording the debt at the
    /// current borrow index. Reverts [`Error::InsufficientLiquidity`] when
    /// cash cannot cover it. Only available in STANDALONE mode (ungated);
    /// once a pool is bound this reverts [`Error::Unauthorized`] and
    /// borrowing routes through `LendingPool::borrow` (collateral-gated).
    pub fn borrow(&mut self, amount: U256) {
        self.assert_standalone();
        let caller = self.env().caller();
        self.do_borrow(caller, amount);
    }

    /// Pool-only: borrows `amount` on behalf of `account` (debt recorded to
    /// and tokens sent to `account`). The pool performs collateral gating
    /// before calling.
    pub fn borrow_on_behalf(&mut self, account: Address, amount: U256) {
        self.assert_pool();
        self.do_borrow(account, amount);
    }

    /// Repays `min(amount, current debt)` — pulls exactly that much from the
    /// caller (requires prior CEP-18 approval), never more. Reverts
    /// [`Error::ZeroAmount`] when `amount` is zero or the caller has no debt.
    /// Allowed while paused. `total_borrows` uses a saturating subtraction:
    /// per-user debt rounds UP while the aggregate accrues rounded DOWN, so
    /// the last repay may exceed the aggregate by a few units of dust.
    pub fn repay(&mut self, amount: U256) {
        let caller = self.env().caller();
        self.do_repay(caller, amount);
    }

    /// Repays up to `amount` of `borrower`'s debt, pulling the underlying
    /// from the CALLER (requires prior CEP-18 approval). Permissionless —
    /// third-party repayment can only improve the position. Returns the
    /// amount actually pulled/repaid (`min(amount, debt)`). Used by the
    /// pool's liquidation flow with the pool as payer.
    pub fn repay_on_behalf(&mut self, borrower: Address, amount: U256) -> U256 {
        self.do_repay(borrower, amount)
    }

    /// Pool-only: transfers `shares` supply shares from `from` to `to`
    /// WITHOUT moving underlying — the liquidation seizure primitive. Health
    /// checks and seizure sizing are the pool's responsibility. Reverts
    /// [`Error::InsufficientBalance`] when `from` lacks the shares. Allowed
    /// while paused (liquidation is an exit/safety path).
    pub fn seize(&mut self, from: Address, to: Address, shares: U256) {
        self.assert_pool();
        if shares.is_zero() {
            self.env().revert(Error::ZeroAmount);
        }
        let remaining = self
            .supply_shares
            .get_or_default(&from)
            .checked_sub(shares)
            .unwrap_or_revert_with(self, Error::InsufficientBalance);
        self.supply_shares.set(&from, remaining);
        let credited = self
            .supply_shares
            .get_or_default(&to)
            .checked_add(shares)
            .unwrap_or_revert_with(self, Error::Overflow);
        self.supply_shares.set(&to, credited);
    }

    // --- admin ---

    /// Owner-only: pauses `supply` and `borrow` (`withdraw`/`repay` stay
    /// open so users can always exit).
    pub fn pause(&mut self) {
        self.ownable.assert_owner(&self.env().caller());
        self.pauseable.pause();
    }

    /// Owner-only: lifts the pause.
    pub fn unpause(&mut self) {
        self.ownable.assert_owner(&self.env().caller());
        self.pauseable.unpause();
    }

    /// Owner-only: replaces the rate model. Accrues first so interest already
    /// earned keeps the old rates. Reverts [`Error::InvalidParameter`] for a
    /// kink outside (0, 1) RAY.
    pub fn set_rate_params(&mut self, base_rate: U256, slope1: U256, slope2: U256, kink: U256) {
        self.ownable.assert_owner(&self.env().caller());
        self.assert_valid_kink(kink);
        self.accrue_interest();
        self.base_rate.set(base_rate);
        self.slope1.set(slope1);
        self.slope2.set(slope2);
        self.kink.set(kink);
    }

    /// Owner-only: sets the collateral factor (RAY in [0, 1]) read by the
    /// risk engine.
    pub fn set_collateral_factor(&mut self, collateral_factor: U256) {
        self.ownable.assert_owner(&self.env().caller());
        self.assert_valid_fraction(collateral_factor);
        self.collateral_factor.set(collateral_factor);
    }

    /// Owner-only: binds the risk engine (LendingPool). From then on direct
    /// `borrow`/`withdraw` revert [`Error::Unauthorized`] — those flows must
    /// route through the pool's collateral-gated entry points, which call
    /// back into [`Self::borrow_on_behalf`] / [`Self::withdraw_on_behalf`].
    pub fn set_pool(&mut self, pool: Address) {
        self.ownable.assert_owner(&self.env().caller());
        self.pool.set(pool);
    }

    // --- views (all simulate accrual to the current block time) ---

    /// Underlying the caller-supplied shares are worth right now:
    /// `shares * total_underlying / total_shares`, rounded DOWN.
    pub fn supply_balance_of(&self, user: Address) -> U256 {
        let shares = self.supply_shares.get_or_default(&user);
        let total_shares = self.total_supply_shares.get_or_default();
        if shares.is_zero() || total_shares.is_zero() {
            return U256::zero();
        }
        let accrued = self.simulate_accrual();
        let total_underlying =
            self.total_underlying_with(accrued.total_borrows, accrued.total_reserves);
        mul_div(shares, total_underlying, total_shares).unwrap_or_revert_with(self, Error::Overflow)
    }

    /// Current debt of `user` including interest accrued to this block:
    /// `principal * borrow_index / snapshot_index`, rounded UP.
    pub fn borrow_balance_of(&self, user: Address) -> U256 {
        let accrued = self.simulate_accrual();
        self.debt_at(&user, accrued.borrow_index)
    }

    /// Pool utilization `total_borrows / (cash + total_borrows)` in RAY
    /// (zero when nothing is borrowed).
    pub fn utilization(&self) -> U256 {
        let accrued = self.simulate_accrual();
        self.utilization_with(accrued.total_borrows)
    }

    /// Current per-second borrow rate (RAY) from the kink model.
    pub fn borrow_rate(&self) -> U256 {
        self.borrow_rate_at(self.utilization())
    }

    /// Current per-second supply rate (RAY):
    /// `borrow_rate * utilization * (1 - reserve_factor)`.
    pub fn supply_rate(&self) -> U256 {
        let utilization = self.utilization();
        let gross = rmul(self.borrow_rate_at(utilization), utilization)
            .unwrap_or_revert_with(self, Error::Overflow);
        let supplier_share = ray() - self.reserve_factor.get_or_default();
        rmul(gross, supplier_share).unwrap_or_revert_with(self, Error::Overflow)
    }

    /// Total supply SHARES outstanding (convert with [`Self::exchange_rate`]).
    pub fn total_supply(&self) -> U256 {
        self.total_supply_shares.get_or_default()
    }

    /// Total outstanding borrows including interest accrued to this block.
    pub fn total_borrows(&self) -> U256 {
        self.simulate_accrual().total_borrows
    }

    /// Protocol reserves accumulated to this block.
    pub fn total_reserves(&self) -> U256 {
        self.simulate_accrual().total_reserves
    }

    /// Underlying per supply share, RAY (1 RAY while no shares exist).
    pub fn exchange_rate(&self) -> U256 {
        let total_shares = self.total_supply_shares.get_or_default();
        if total_shares.is_zero() {
            return ray();
        }
        let accrued = self.simulate_accrual();
        let total_underlying =
            self.total_underlying_with(accrued.total_borrows, accrued.total_reserves);
        mul_div(total_underlying, ray(), total_shares).unwrap_or_revert_with(self, Error::Overflow)
    }

    /// Idle underlying held by the market (its live CEP-18 balance).
    pub fn cash(&self) -> U256 {
        let market = self.env().self_address();
        Cep18ContractRef::new(self.env(), self.get_underlying()).balance_of(&market)
    }

    /// Collateral weight (RAY) for the risk engine.
    pub fn collateral_factor(&self) -> U256 {
        self.collateral_factor.get_or_default()
    }

    /// Share of interest diverted to reserves (RAY).
    pub fn reserve_factor(&self) -> U256 {
        self.reserve_factor.get_or_default()
    }

    /// Base rate of the model (RAY per second).
    pub fn base_rate(&self) -> U256 {
        self.base_rate.get_or_default()
    }

    /// Rate slope below the kink (RAY per second at full kink utilization).
    pub fn slope1(&self) -> U256 {
        self.slope1.get_or_default()
    }

    /// Rate slope above the kink (RAY per second at 100% utilization).
    pub fn slope2(&self) -> U256 {
        self.slope2.get_or_default()
    }

    /// Kink utilization (RAY) where the jump slope starts.
    pub fn kink(&self) -> U256 {
        self.kink.get_or_default()
    }

    /// Raw supply shares held by `user` (convert to underlying with
    /// [`Self::exchange_rate`] or read [`Self::supply_balance_of`]).
    pub fn supply_shares_of(&self, user: Address) -> U256 {
        self.supply_shares.get_or_default(&user)
    }

    /// Bound risk engine (LendingPool), if any. `None` = standalone mode.
    pub fn pool(&self) -> Option<Address> {
        self.pool.get()
    }

    /// Address of the underlying CEP-18 token.
    pub fn get_underlying(&self) -> Address {
        self.underlying.get_or_revert_with(Error::InvalidToken)
    }

    /// True while `supply`/`borrow` are paused.
    pub fn is_paused(&self) -> bool {
        self.pauseable.is_paused()
    }
}

impl Market {
    /// Reverts [`Error::Unauthorized`] once a pool is bound: direct
    /// borrow/withdraw entry is closed, flows route through the pool.
    fn assert_standalone(&self) {
        if self.pool.get().is_some() {
            self.env().revert(Error::Unauthorized);
        }
    }

    /// Reverts [`Error::Unauthorized`] unless the caller IS the bound pool
    /// (including when no pool is bound at all).
    fn assert_pool(&self) {
        let pool = self
            .pool
            .get()
            .unwrap_or_revert_with(self, Error::Unauthorized);
        if self.env().caller() != pool {
            self.env().revert(Error::Unauthorized);
        }
    }

    /// Shares minted for supplying `amount`, as `(credited_to_caller,
    /// locked_dead_shares)`. First supply (no shares outstanding): 1:1 minus
    /// the permanent [`MINIMUM_SHARES`] lock — reverts
    /// [`Error::InsufficientLiquidity`] when nothing would be left for the
    /// supplier. Later supplies: proportional to total underlying BEFORE the
    /// deposit arrives, rounded DOWN, no lock.
    fn shares_for_supply(&self, amount: U256, total_shares: U256) -> (U256, U256) {
        if total_shares.is_zero() {
            let locked = U256::from(MINIMUM_SHARES);
            let minted = amount
                .checked_sub(locked)
                .unwrap_or_revert_with(self, Error::InsufficientLiquidity);
            if minted.is_zero() {
                self.env().revert(Error::InsufficientLiquidity);
            }
            (minted, locked)
        } else {
            let total_underlying = self.stored_total_underlying();
            let minted = mul_div(amount, total_shares, total_underlying)
                .unwrap_or_revert_with(self, Error::Overflow);
            if minted.is_zero() {
                self.env().revert(Error::ZeroAmount);
            }
            (minted, U256::zero())
        }
    }

    /// Shared withdraw body: burns `account`'s shares (rounded UP) and sends
    /// `amount` underlying to `account`.
    fn do_withdraw(&mut self, account: Address, amount: U256) {
        self.guard.start();
        self.accrue_interest();
        if amount.is_zero() {
            self.env().revert(Error::ZeroAmount);
        }
        if self.cash() < amount {
            self.env().revert(Error::InsufficientLiquidity);
        }
        let total_shares = self.total_supply_shares.get_or_default();
        if total_shares.is_zero() {
            self.env().revert(Error::InsufficientBalance);
        }
        let total_underlying = self.stored_total_underlying();
        let shares = mul_div_up(amount, total_shares, total_underlying)
            .unwrap_or_revert_with(self, Error::Overflow);
        let remaining = self
            .supply_shares
            .get_or_default(&account)
            .checked_sub(shares)
            .unwrap_or_revert_with(self, Error::InsufficientBalance);
        self.supply_shares.set(&account, remaining);
        self.total_supply_shares.set(total_shares - shares);
        Cep18ContractRef::new(self.env(), self.get_underlying()).transfer(&account, &amount);
        self.guard.end();
    }

    /// Shared borrow body: lends `amount` to `account`, recording the debt
    /// at the current borrow index.
    fn do_borrow(&mut self, account: Address, amount: U256) {
        self.guard.start();
        self.pauseable.require_not_paused();
        self.accrue_interest();
        if amount.is_zero() {
            self.env().revert(Error::ZeroAmount);
        }
        if self.cash() < amount {
            self.env().revert(Error::InsufficientLiquidity);
        }
        let index = self.borrow_index.get_or_default();
        let new_principal = self
            .debt_at(&account, index)
            .checked_add(amount)
            .unwrap_or_revert_with(self, Error::Overflow);
        self.borrow_principal.set(&account, new_principal);
        self.borrow_snapshot.set(&account, index);
        let new_total = self
            .total_borrows
            .get_or_default()
            .checked_add(amount)
            .unwrap_or_revert_with(self, Error::Overflow);
        self.total_borrows.set(new_total);
        Cep18ContractRef::new(self.env(), self.get_underlying()).transfer(&account, &amount);
        self.guard.end();
    }

    /// Shared repay body: pulls `min(amount, debt)` from the CALLER and
    /// credits it against `borrower`'s debt. Returns the paid amount.
    fn do_repay(&mut self, borrower: Address, amount: U256) -> U256 {
        self.guard.start();
        self.accrue_interest();
        if amount.is_zero() {
            self.env().revert(Error::ZeroAmount);
        }
        let index = self.borrow_index.get_or_default();
        let debt = self.debt_at(&borrower, index);
        if debt.is_zero() {
            self.env().revert(Error::ZeroAmount);
        }
        let pay = amount.min(debt);
        let payer = self.env().caller();
        let market = self.env().self_address();
        Cep18ContractRef::new(self.env(), self.get_underlying())
            .transfer_from(&payer, &market, &pay);
        self.borrow_principal.set(&borrower, debt - pay);
        self.borrow_snapshot.set(&borrower, index);
        let total = self.total_borrows.get_or_default();
        self.total_borrows.set(total.saturating_sub(pay));
        self.guard.end();
        pay
    }

    /// Projects `total_borrows`/`total_reserves`/`borrow_index` to the
    /// current block time without mutating storage. Interest and the reserve
    /// cut round DOWN; the index compounds by `1 + rate * elapsed`.
    fn simulate_accrual(&self) -> Accrued {
        let total_borrows = self.total_borrows.get_or_default();
        let total_reserves = self.total_reserves.get_or_default();
        let borrow_index = self.borrow_index.get_or_default();
        let elapsed_ms = self
            .env()
            .get_block_time()
            .saturating_sub(self.last_accrual_time.get_or_default());
        if elapsed_ms == 0 || total_borrows.is_zero() {
            return Accrued {
                total_borrows,
                total_reserves,
                borrow_index,
            };
        }
        let rate = self.borrow_rate_at(self.utilization_with(total_borrows));
        let factor = mul_div(rate, U256::from(elapsed_ms), U256::from(MS_PER_SECOND))
            .unwrap_or_revert_with(self, Error::Overflow);
        let interest = rmul(total_borrows, factor).unwrap_or_revert_with(self, Error::Overflow);
        let reserve_cut = rmul(interest, self.reserve_factor.get_or_default())
            .unwrap_or_revert_with(self, Error::Overflow);
        let growth = ray()
            .checked_add(factor)
            .unwrap_or_revert_with(self, Error::Overflow);
        let new_index =
            mul_div(borrow_index, growth, ray()).unwrap_or_revert_with(self, Error::Overflow);
        Accrued {
            total_borrows: total_borrows
                .checked_add(interest)
                .unwrap_or_revert_with(self, Error::Overflow),
            total_reserves: total_reserves
                .checked_add(reserve_cut)
                .unwrap_or_revert_with(self, Error::Overflow),
            borrow_index: new_index,
        }
    }

    /// `principal * index / snapshot_index`, rounded UP; zero for
    /// non-borrowers.
    fn debt_at(&self, user: &Address, index: U256) -> U256 {
        let principal = self.borrow_principal.get_or_default(user);
        if principal.is_zero() {
            return U256::zero();
        }
        let snapshot = self.borrow_snapshot.get_or_default(user);
        mul_div_up(principal, index, snapshot).unwrap_or_revert_with(self, Error::Overflow)
    }

    /// Utilization for a given borrow level against live cash, RAY.
    fn utilization_with(&self, total_borrows: U256) -> U256 {
        if total_borrows.is_zero() {
            return U256::zero();
        }
        let denom = self
            .cash()
            .checked_add(total_borrows)
            .unwrap_or_revert_with(self, Error::Overflow);
        mul_div(total_borrows, ray(), denom).unwrap_or_revert_with(self, Error::Overflow)
    }

    /// Kink model, all RAY: `base + slope1 * u / kink` up to the kink, then
    /// `base + slope1 + slope2 * (u - kink) / (1 - kink)` beyond it.
    fn borrow_rate_at(&self, utilization: U256) -> U256 {
        let base = self.base_rate.get_or_default();
        let slope1 = self.slope1.get_or_default();
        let kink = self.kink.get_or_default();
        if utilization <= kink {
            let variable =
                mul_div(slope1, utilization, kink).unwrap_or_revert_with(self, Error::Overflow);
            base.checked_add(variable)
                .unwrap_or_revert_with(self, Error::Overflow)
        } else {
            let excess = mul_div(
                self.slope2.get_or_default(),
                utilization - kink,
                ray() - kink,
            )
            .unwrap_or_revert_with(self, Error::Overflow);
            base.checked_add(slope1)
                .and_then(|x| x.checked_add(excess))
                .unwrap_or_revert_with(self, Error::Overflow)
        }
    }

    /// `cash + total_borrows - total_reserves` for given aggregates.
    fn total_underlying_with(&self, total_borrows: U256, total_reserves: U256) -> U256 {
        self.cash()
            .checked_add(total_borrows)
            .and_then(|x| x.checked_sub(total_reserves))
            .unwrap_or_revert_with(self, Error::Overflow)
    }

    /// Total underlying from the STORED aggregates (call after
    /// `accrue_interest`).
    fn stored_total_underlying(&self) -> U256 {
        self.total_underlying_with(
            self.total_borrows.get_or_default(),
            self.total_reserves.get_or_default(),
        )
    }

    /// Kink must sit strictly inside (0, 1) RAY — both branch denominators
    /// (`kink`, `1 - kink`) must be non-zero.
    fn assert_valid_kink(&self, kink: U256) {
        if kink.is_zero() || kink >= ray() {
            self.env().revert(Error::InvalidParameter);
        }
    }

    /// RAY fraction in [0, 1].
    fn assert_valid_fraction(&self, fraction: U256) {
        if fraction > ray() {
            self.env().revert(Error::InvalidParameter);
        }
    }
}

#[cfg(test)]
#[path = "market_tests.rs"]
mod tests;
