//! Mock CEP-18 fungible token for local tests and demos.
//!
//! Composes `odra_modules::cep18_token::Cep18` and delegates the standard
//! CEP-18 entry points to it, adding an **unrestricted public `mint`**.
//!
//! # Warning
//! Anyone can mint. This contract exists solely as a test/local asset for the
//! Cascade protocol and **must never be deployed to mainnet**.
use cascade_common::errors::Error as CascadeError;
use odra::casper_types::U256;
use odra::prelude::*;
use odra_modules::cep18_token::Cep18;

/// CEP-18 fungible token with an open `mint` entry point, for tests only.
#[odra::module]
pub struct MockToken {
    token: SubModule<Cep18>,
}

#[odra::module]
impl MockToken {
    delegate! {
        to self.token {
            /// Returns the token name.
            fn name(&self) -> String;
            /// Returns the token symbol.
            fn symbol(&self) -> String;
            /// Returns the number of decimals.
            fn decimals(&self) -> u8;
            /// Returns the total supply.
            fn total_supply(&self) -> U256;
            /// Returns the balance of `address`.
            fn balance_of(&self, address: &Address) -> U256;
            /// Returns the amount `spender` may spend on behalf of `owner`.
            fn allowance(&self, owner: &Address, spender: &Address) -> U256;
            /// Approves `spender` to spend `amount` on behalf of the caller.
            fn approve(&mut self, spender: &Address, amount: &U256);
            /// Decreases the caller's allowance for `spender` by `decr_by`.
            fn decrease_allowance(&mut self, spender: &Address, decr_by: &U256);
            /// Increases the caller's allowance for `spender` by `inc_by`.
            fn increase_allowance(&mut self, spender: &Address, inc_by: &U256);
            /// Transfers `amount` from the caller to `recipient`.
            fn transfer(&mut self, recipient: &Address, amount: &U256);
            /// Transfers `amount` from `owner` to `recipient` using the caller's allowance.
            fn transfer_from(&mut self, owner: &Address, recipient: &Address, amount: &U256);
        }
    }

    /// Initializes the token metadata and mints `initial_supply` to the caller.
    pub fn init(&mut self, name: String, symbol: String, decimals: u8, initial_supply: U256) {
        // `Cep18::init` takes (symbol, name, ...) and credits the caller with
        // the initial supply.
        self.token.init(symbol, name, decimals, initial_supply);
    }

    /// Mints `amount` new tokens to `to`, increasing the total supply.
    ///
    /// **Unrestricted on purpose** — this is a mock token for local testing;
    /// it must never be deployed to mainnet. Reverts with
    /// [`CascadeError::ZeroAmount`] when `amount` is zero.
    pub fn mint(&mut self, to: Address, amount: U256) {
        if amount.is_zero() {
            self.env().revert(CascadeError::ZeroAmount);
        }
        self.token.raw_mint(&to, &amount);
    }
}

#[cfg(test)]
mod tests {
    use super::{MockToken, MockTokenHostRef, MockTokenInitArgs};
    use cascade_common::errors::Error as CascadeError;
    use odra::casper_types::U256;
    use odra::host::{Deployer, HostEnv};
    use odra_modules::cep18::errors::Error as Cep18Error;

    const NAME: &str = "Cascade Mock";
    const SYMBOL: &str = "CMOCK";
    const DECIMALS: u8 = 9;
    const INITIAL_SUPPLY: u64 = 1_000_000_000_000;

    fn setup() -> (HostEnv, MockTokenHostRef) {
        let env = odra_test::env();
        let token = MockToken::deploy(
            &env,
            MockTokenInitArgs {
                name: NAME.to_string(),
                symbol: SYMBOL.to_string(),
                decimals: DECIMALS,
                initial_supply: INITIAL_SUPPLY.into(),
            },
        );
        (env, token)
    }

    #[test]
    fn init_sets_metadata_and_mints_initial_supply_to_deployer() {
        let (env, token) = setup();
        let deployer = env.get_account(0);

        assert_eq!(token.name(), NAME);
        assert_eq!(token.symbol(), SYMBOL);
        assert_eq!(token.decimals(), DECIMALS);
        assert_eq!(token.total_supply(), U256::from(INITIAL_SUPPLY));
        assert_eq!(token.balance_of(&deployer), U256::from(INITIAL_SUPPLY));
    }

    #[test]
    fn balance_of_unknown_account_is_zero() {
        let (env, token) = setup();
        let stranger = env.get_account(5);
        assert_eq!(token.balance_of(&stranger), U256::zero());
    }

    #[test]
    fn transfer_moves_balance() {
        let (env, mut token) = setup();
        let deployer = env.get_account(0);
        let alice = env.get_account(1);
        let amount = U256::from(250u64);

        token.transfer(&alice, &amount);

        assert_eq!(token.balance_of(&alice), amount);
        assert_eq!(
            token.balance_of(&deployer),
            U256::from(INITIAL_SUPPLY) - amount
        );
        assert_eq!(token.total_supply(), U256::from(INITIAL_SUPPLY));
    }

    #[test]
    fn transfer_reverts_on_insufficient_balance() {
        let (env, mut token) = setup();
        let alice = env.get_account(1);
        let bob = env.get_account(2);

        env.set_caller(alice);
        let result = token.try_transfer(&bob, &U256::one());
        assert_eq!(result, Err(Cep18Error::InsufficientBalance.into()));
    }

    #[test]
    fn approve_and_transfer_from_respect_allowance() {
        let (env, mut token) = setup();
        let deployer = env.get_account(0);
        let alice = env.get_account(1);
        let bob = env.get_account(2);
        let allowance = U256::from(500u64);

        token.approve(&alice, &allowance);
        assert_eq!(token.allowance(&deployer, &alice), allowance);

        // Spending over the allowance reverts.
        env.set_caller(alice);
        let result = token.try_transfer_from(&deployer, &bob, &(allowance + U256::one()));
        assert_eq!(result, Err(Cep18Error::InsufficientAllowance.into()));

        // Spending within the allowance succeeds and consumes it.
        token.transfer_from(&deployer, &bob, &allowance);
        assert_eq!(token.balance_of(&bob), allowance);
        assert_eq!(
            token.balance_of(&deployer),
            U256::from(INITIAL_SUPPLY) - allowance
        );
        assert_eq!(token.allowance(&deployer, &alice), U256::zero());
    }

    #[test]
    fn mint_increases_recipient_balance_and_total_supply() {
        let (env, mut token) = setup();
        let alice = env.get_account(1);
        let amount = U256::from(1_000u64);

        // Anyone can mint: call from a non-deployer account.
        env.set_caller(alice);
        token.mint(alice, amount);

        assert_eq!(token.balance_of(&alice), amount);
        assert_eq!(token.total_supply(), U256::from(INITIAL_SUPPLY) + amount);
    }

    #[test]
    fn mint_zero_amount_reverts() {
        let (env, mut token) = setup();
        let alice = env.get_account(1);

        let result = token.try_mint(alice, U256::zero());
        assert_eq!(result, Err(CascadeError::ZeroAmount.into()));
    }
}
