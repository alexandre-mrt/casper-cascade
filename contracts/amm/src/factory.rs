//! Canonical registry of [`Pair`](crate::pair::Pair) contracts, keyed by the
//! **sorted** token pair so `(A, B)` and `(B, A)` resolve to the same slot.
//!
//! # Why a registry and not an in-contract deployer
//!
//! On Casper, installing new WASM normally happens in a session/transaction,
//! not inside a contract call. Odra 2.9.0 *does* ship a factory pattern
//! (`#[odra::module(factory = true)]` generates a `{Module}Factory` companion
//! whose `new_contract` entry point installs a fresh instance via
//! `odra_casper_wasm_env::host_functions::install_new_contract`), but it has
//! two hard limitations for Cascade:
//!
//! 1. It is **casper-wasm-backend only** — on OdraVM (the required acceptance
//!    backend) the generated `new_contract` returns
//!    `VmError::Other("Factory is not supported for this configuration.")`
//!    (see `odra-macros-2.9.0/src/ast/factory/parts/test_parts.rs`).
//! 2. The generated companion exposes *only* `new_contract`/upgrade entry
//!    points — it cannot host the dedup + lookup logic this registry needs.
//!
//! Therefore `create_pair` **records** an already-deployed [`Pair`] (deployed
//! by the operator via the SDK/session, or `Pair::deploy` in tests) instead of
//! deploying one. To keep the registry trustworthy it is owner-gated and it
//! cross-checks that the registered contract really wraps the claimed tokens
//! in canonical (sorted) order.
//!
//! Token ordering uses `Address`'s derived total order (enum discriminant +
//! underlying `AccountHash`/`ContractPackageHash` bytes) — deterministic on
//! every backend.
use crate::pair::PairContractRef;
use cascade_common::errors::Error;
use cascade_common::guards::Ownable;
use odra::prelude::*;
use odra::ContractRef;

/// Owner-gated registry mapping sorted token pairs to deployed [`Pair`]
/// contracts, with an index for enumeration.
#[odra::module]
pub struct Factory {
    ownable: SubModule<Ownable>,
    /// Sorted `(token0, token1)` -> pair contract.
    pairs: Mapping<(Address, Address), Address>,
    /// Insertion-ordered index -> pair contract.
    all_pairs: Mapping<u32, Address>,
    /// Number of registered pairs.
    pair_count: Var<u32>,
}

#[odra::module]
impl Factory {
    delegate! {
        to self.ownable {
            /// Address allowed to register pairs.
            fn get_owner(&self) -> Address;
            /// Transfers the registry ownership to `new_owner`.
            fn transfer_ownership(&mut self, new_owner: &Address);
        }
    }

    /// Initializes the registry with `admin` as owner and no pairs.
    pub fn init(&mut self, admin: Address) {
        self.ownable.init(admin);
        self.pair_count.set(0);
    }

    /// Registers the already-deployed `pair` contract for `(token_a, token_b)`
    /// and returns its address. Owner-only.
    ///
    /// Tokens are sorted first, so both argument orders land in the same slot.
    /// Reverts with:
    /// - [`Error::InvalidToken`] if `token_a == token_b`, or if `pair` does
    ///   not report exactly the sorted tokens as its `token0`/`token1`
    ///   (pairs must be deployed in canonical sorted order);
    /// - [`Error::PairExists`] if the slot is already taken;
    /// - `CallerNotTheOwner` if the caller is not the owner.
    pub fn create_pair(&mut self, token_a: Address, token_b: Address, pair: Address) -> Address {
        self.ownable.assert_owner(&self.env().caller());
        if token_a == token_b {
            self.env().revert(Error::InvalidToken);
        }
        let (token0, token1) = sort_tokens(token_a, token_b);
        if self.pairs.get(&(token0, token1)).is_some() {
            self.env().revert(Error::PairExists);
        }
        // Integrity check: the registered contract must actually wrap the
        // claimed tokens, in canonical order — a mis-registered pair would
        // poison every `get_pair` lookup for this token combination.
        let pair_ref = PairContractRef::new(self.env(), pair);
        if pair_ref.token0() != token0 || pair_ref.token1() != token1 {
            self.env().revert(Error::InvalidToken);
        }
        self.pairs.set(&(token0, token1), pair);
        let count = self.pair_count.get_or_default();
        self.all_pairs.set(&count, pair);
        let next = count.checked_add(1).unwrap_or_revert_with(self, Error::Overflow);
        self.pair_count.set(next);
        pair
    }

    /// Pair registered for `(token_a, token_b)` in either order, or `None`.
    pub fn get_pair(&self, token_a: Address, token_b: Address) -> Option<Address> {
        let (token0, token1) = sort_tokens(token_a, token_b);
        self.pairs.get(&(token0, token1))
    }

    /// Number of registered pairs.
    pub fn all_pairs_length(&self) -> u32 {
        self.pair_count.get_or_default()
    }

    /// Pair at insertion `index`. Reverts with [`Error::IndexOutOfBounds`]
    /// when `index >= all_pairs_length()`.
    pub fn pair_at(&self, index: u32) -> Address {
        self.all_pairs
            .get(&index)
            .unwrap_or_revert_with(self, Error::IndexOutOfBounds)
    }
}

/// Deterministic canonical ordering: `token0 < token1` by `Address`'s derived
/// total order. Callers must reject `a == b` first where that is an error.
fn sort_tokens(a: Address, b: Address) -> (Address, Address) {
    if a < b {
        (a, b)
    } else {
        (b, a)
    }
}

#[cfg(test)]
mod tests {
    use super::{sort_tokens, Factory, FactoryHostRef, FactoryInitArgs};
    use crate::pair::{Pair, PairHostRef, PairInitArgs};
    use cascade_common::errors::Error;
    use cascade_common::guards::AccessError;
    use mock_token::mock_token::{MockToken, MockTokenHostRef, MockTokenInitArgs};
    use odra::casper_types::U256;
    use odra::host::{Deployer, HostEnv};
    use odra::prelude::*;

    fn deploy_token(env: &HostEnv, name: &str, symbol: &str) -> MockTokenHostRef {
        MockToken::deploy(
            env,
            MockTokenInitArgs {
                name: name.to_string(),
                symbol: symbol.to_string(),
                decimals: 9,
                initial_supply: U256::from(1_000_000u64),
            },
        )
    }

    /// Deploys a real `Pair` in canonical (sorted) token order, wired to the
    /// factory contract.
    fn deploy_sorted_pair(env: &HostEnv, factory: &FactoryHostRef, a: Address, b: Address) -> PairHostRef {
        let (token0, token1) = sort_tokens(a, b);
        Pair::deploy(
            env,
            PairInitArgs {
                token0,
                token1,
                factory: factory.address(),
            },
        )
    }

    fn setup() -> (HostEnv, FactoryHostRef, MockTokenHostRef, MockTokenHostRef) {
        let env = odra_test::env();
        let factory = Factory::deploy(
            &env,
            FactoryInitArgs {
                admin: env.get_account(0),
            },
        );
        let token_a = deploy_token(&env, "Token A", "TKA");
        let token_b = deploy_token(&env, "Token B", "TKB");
        (env, factory, token_a, token_b)
    }

    #[test]
    fn init_sets_owner_and_empty_registry() {
        let (env, factory, token_a, token_b) = setup();
        assert_eq!(factory.get_owner(), env.get_account(0));
        assert_eq!(factory.all_pairs_length(), 0);
        assert_eq!(factory.get_pair(token_a.address(), token_b.address()), None);
    }

    #[test]
    fn create_pair_registers_end_to_end_and_reads_back_order_independently() {
        let (env, mut factory, token_a, token_b) = setup();
        let (a, b) = (token_a.address(), token_b.address());
        // Real Pair deployed and validated by the factory via cross-calls.
        let pair = deploy_sorted_pair(&env, &factory, a, b);

        // Register with the REVERSED argument order: sorting must normalize it.
        let returned = factory.create_pair(b, a, pair.address());
        assert_eq!(returned, pair.address());

        assert_eq!(factory.get_pair(a, b), Some(pair.address()));
        assert_eq!(factory.get_pair(b, a), Some(pair.address()));
        assert_eq!(factory.all_pairs_length(), 1);
        assert_eq!(factory.pair_at(0), pair.address());
        // The registered pair is live: it reports the sorted tokens.
        let (token0, token1) = sort_tokens(a, b);
        assert_eq!(pair.token0(), token0);
        assert_eq!(pair.token1(), token1);
    }

    #[test]
    fn duplicate_create_pair_reverts_in_both_orders() {
        let (env, mut factory, token_a, token_b) = setup();
        let (a, b) = (token_a.address(), token_b.address());
        let pair = deploy_sorted_pair(&env, &factory, a, b);
        factory.create_pair(a, b, pair.address());

        let second = deploy_sorted_pair(&env, &factory, a, b);
        assert_eq!(
            factory.try_create_pair(a, b, second.address()),
            Err(Error::PairExists.into())
        );
        assert_eq!(
            factory.try_create_pair(b, a, second.address()),
            Err(Error::PairExists.into())
        );
        // Registry untouched.
        assert_eq!(factory.all_pairs_length(), 1);
        assert_eq!(factory.get_pair(a, b), Some(pair.address()));
    }

    #[test]
    fn identical_tokens_revert_invalid_token() {
        let (env, mut factory, token_a, token_b) = setup();
        let (a, b) = (token_a.address(), token_b.address());
        let pair = deploy_sorted_pair(&env, &factory, a, b);
        assert_eq!(
            factory.try_create_pair(a, a, pair.address()),
            Err(Error::InvalidToken.into())
        );
        assert_eq!(factory.all_pairs_length(), 0);
        // The view stays total: no pair can exist for (x, x).
        assert_eq!(factory.get_pair(a, a), None);
    }

    #[test]
    fn mismatched_or_unsorted_pair_reverts_invalid_token() {
        let (env, mut factory, token_a, token_b) = setup();
        let (a, b) = (token_a.address(), token_b.address());
        let token_c = deploy_token(&env, "Token C", "TKC");
        let c = token_c.address();

        // Pair wraps (a, b) but is registered under (a, c): tokens mismatch.
        let pair_ab = deploy_sorted_pair(&env, &factory, a, b);
        assert_eq!(
            factory.try_create_pair(a, c, pair_ab.address()),
            Err(Error::InvalidToken.into())
        );

        // Pair deployed in REVERSED (non-canonical) token order is rejected.
        let (token0, token1) = sort_tokens(a, b);
        let unsorted = Pair::deploy(
            &env,
            PairInitArgs {
                token0: token1,
                token1: token0,
                factory: factory.address(),
            },
        );
        assert_eq!(
            factory.try_create_pair(a, b, unsorted.address()),
            Err(Error::InvalidToken.into())
        );
        assert_eq!(factory.all_pairs_length(), 0);
    }

    #[test]
    fn registry_enumerates_multiple_pairs_and_bounds_checks() {
        let (env, mut factory, token_a, token_b) = setup();
        let (a, b) = (token_a.address(), token_b.address());
        let token_c = deploy_token(&env, "Token C", "TKC");
        let c = token_c.address();

        let pair_ab = deploy_sorted_pair(&env, &factory, a, b);
        let pair_bc = deploy_sorted_pair(&env, &factory, b, c);
        factory.create_pair(a, b, pair_ab.address());
        factory.create_pair(b, c, pair_bc.address());

        assert_eq!(factory.all_pairs_length(), 2);
        assert_eq!(factory.pair_at(0), pair_ab.address());
        assert_eq!(factory.pair_at(1), pair_bc.address());
        assert_eq!(
            factory.try_pair_at(2),
            Err(Error::IndexOutOfBounds.into())
        );
        // Lookups stay slot-isolated.
        assert_eq!(factory.get_pair(a, b), Some(pair_ab.address()));
        assert_eq!(factory.get_pair(c, b), Some(pair_bc.address()));
        assert_eq!(factory.get_pair(a, c), None);
    }

    #[test]
    fn non_owner_cannot_create_pair() {
        let (env, mut factory, token_a, token_b) = setup();
        let (a, b) = (token_a.address(), token_b.address());
        let pair = deploy_sorted_pair(&env, &factory, a, b);

        env.set_caller(env.get_account(1));
        assert_eq!(
            factory.try_create_pair(a, b, pair.address()),
            Err(AccessError::CallerNotTheOwner.into())
        );
        assert_eq!(factory.all_pairs_length(), 0);
    }

    #[test]
    fn ownership_transfer_moves_the_create_gate() {
        let (env, mut factory, token_a, token_b) = setup();
        let (a, b) = (token_a.address(), token_b.address());
        let pair = deploy_sorted_pair(&env, &factory, a, b);
        let new_owner = env.get_account(1);

        factory.transfer_ownership(&new_owner);
        // Old owner locked out; new owner registers successfully.
        assert_eq!(
            factory.try_create_pair(a, b, pair.address()),
            Err(AccessError::CallerNotTheOwner.into())
        );
        env.set_caller(new_owner);
        factory.create_pair(a, b, pair.address());
        assert_eq!(factory.get_pair(a, b), Some(pair.address()));
    }
}
