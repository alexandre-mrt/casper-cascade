#![cfg_attr(not(test), no_std)]
#![cfg_attr(not(test), no_main)]
extern crate alloc;

pub mod market;
pub mod oracle;
pub mod pool;

/// Cross-module (AMM ↔ oracle ↔ risk engine) OdraVM tests; dev-deps only.
#[cfg(test)]
mod integration_tests;
