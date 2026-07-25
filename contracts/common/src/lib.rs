//! Cascade shared library, reused across the AMM and lending contracts:
//!
//! - [`errors`] — the protocol-wide error catalogue with stable revert codes.
//! - [`math`] — checked `U256` math through `U512` intermediates: floor/ceil
//!   `mul_div`, integer `sqrt`, WAD/RAY fixed-point helpers, and the
//!   constant-product `get_amount_out` swap formula.
//! - [`guards`] — composable Odra guard modules: `Ownable`/`Pauseable` (and
//!   friends) re-exported from `odra-modules`, plus a local `ReentrancyGuard`.
#![cfg_attr(not(test), no_std)]
extern crate alloc;

pub mod errors;
pub mod guards;
pub mod math;
