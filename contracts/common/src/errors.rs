//! Shared error catalogue for the Cascade protocol.
//! Scaffold stage: canonical variants declared; consumers wired in T2+.
use odra::prelude::*;

/// Errors reverted by Cascade contracts. Stable numeric codes across modules.
#[odra::odra_error]
pub enum Error {
    /// Caller lacks the required role.
    Unauthorized = 1,
    /// Protocol is paused.
    Paused = 2,
    /// Reentrant call detected.
    Reentrancy = 3,
    /// Transaction deadline passed.
    Expired = 4,
    /// Output below the caller's minimum (slippage).
    InsufficientOutput = 5,
    /// Not enough liquidity/reserves.
    InsufficientLiquidity = 6,
    /// Unknown/invalid token for this pair or market.
    InvalidToken = 7,
    /// Constant-product invariant violated by a swap.
    KInvariantViolated = 8,
    /// Position would be under-collateralized.
    InsufficientCollateral = 9,
    /// Cannot liquidate a healthy position.
    HealthyPosition = 10,
    /// Zero amount where a positive amount is required.
    ZeroAmount = 11,
    /// Arithmetic overflow/underflow.
    Overflow = 12,
    /// Oracle has no price for the asset.
    PriceUnavailable = 13,
    /// A pair is already registered for this token combination.
    PairExists = 14,
    /// Index beyond the end of a registry.
    IndexOutOfBounds = 15,
    /// Caller's balance/shares are smaller than the requested amount.
    InsufficientBalance = 16,
    /// Configuration parameter outside its valid range.
    InvalidParameter = 17,
    /// A market is already registered for this underlying asset.
    MarketExists = 18,
}
