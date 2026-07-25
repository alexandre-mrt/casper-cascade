//! Composable guard modules shared by the Cascade contracts.
//!
//! `Ownable` (+ `Ownable2Step`, `AccessControl`) and `Pauseable` are
//! re-exported from `odra-modules` 2.9.0 — embed them via `SubModule<T>` and
//! call `assert_owner(&caller)` / `require_not_paused()` from your entry
//! points. Their revert codes are the crate's own:
//! [`AccessError::CallerNotTheOwner`] (20_001) and
//! [`SecurityError::UnpausedRequired`] (21_001).
//!
//! `ReentrancyGuard` is local because `odra-modules` ships no composable
//! reentrancy module (Odra core only offers the `#[odra(non_reentrant)]`
//! entry-point attribute). Wrap state-mutating bodies in `start()` / `end()`;
//! a nested `start()` reverts with [`Error::Reentrancy`].
use crate::errors::Error;
use odra::prelude::*;

pub use odra_modules::access::errors::Error as AccessError;
pub use odra_modules::access::{
    AccessControl, Ownable, Ownable2Step, Role, DEFAULT_ADMIN_ROLE,
};
pub use odra_modules::security::errors::Error as SecurityError;
pub use odra_modules::security::Pauseable;

/// Mutex-style reentrancy guard.
///
/// Like `odra_modules::security::Pauseable`, the methods live on a plain
/// `impl` so they stay internal to the embedding contract instead of becoming
/// entry points.
#[odra::module]
pub struct ReentrancyGuard {
    locked: Var<bool>,
}

impl ReentrancyGuard {
    /// Acquires the lock. Reverts with [`Error::Reentrancy`] if it is already
    /// held (i.e. a guarded section re-entered itself).
    pub fn start(&mut self) {
        if self.locked.get_or_default() {
            self.env().revert(Error::Reentrancy);
        }
        self.locked.set(true);
    }

    /// Releases the lock. Call at the end of every guarded section.
    pub fn end(&mut self) {
        self.locked.set(false);
    }

    /// Returns true while a guarded section is executing.
    pub fn is_locked(&self) -> bool {
        self.locked.get_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal host contract embedding all three guards via `SubModule`,
    /// mirroring how `amm`/`lending` contracts will compose them.
    #[odra::module]
    pub struct GuardedHost {
        ownable: SubModule<Ownable>,
        pauseable: SubModule<Pauseable>,
        guard: SubModule<ReentrancyGuard>,
        counter: Var<u32>,
    }

    #[odra::module]
    impl GuardedHost {
        pub fn init(&mut self) {
            let deployer = self.env().caller();
            self.ownable.init(deployer);
        }

        pub fn owner(&self) -> Address {
            self.ownable.get_owner()
        }

        pub fn transfer_ownership(&mut self, new_owner: Address) {
            self.ownable.transfer_ownership(&new_owner);
        }

        pub fn owner_bump(&mut self) {
            self.ownable.assert_owner(&self.env().caller());
            self.counter.set(self.counter.get_or_default() + 1);
        }

        pub fn pause(&mut self) {
            self.ownable.assert_owner(&self.env().caller());
            self.pauseable.pause();
        }

        pub fn unpause(&mut self) {
            self.ownable.assert_owner(&self.env().caller());
            self.pauseable.unpause();
        }

        pub fn is_paused(&self) -> bool {
            self.pauseable.is_paused()
        }

        pub fn bump_when_not_paused(&mut self) {
            self.pauseable.require_not_paused();
            self.counter.set(self.counter.get_or_default() + 1);
        }

        /// Full guarded section: acquires and releases the lock.
        pub fn guarded_bump(&mut self) {
            self.guard.start();
            self.counter.set(self.counter.get_or_default() + 1);
            self.guard.end();
        }

        /// Acquires the lock WITHOUT releasing it, so the next `start()`
        /// observes the held lock — simulates a reentrant second entry.
        pub fn enter_without_exit(&mut self) {
            self.guard.start();
        }

        pub fn release(&mut self) {
            self.guard.end();
        }

        pub fn is_locked(&self) -> bool {
            self.guard.is_locked()
        }

        pub fn counter(&self) -> u32 {
            self.counter.get_or_default()
        }
    }

    use odra::host::{Deployer, HostEnv, NoArgs};

    fn setup() -> (HostEnv, GuardedHostHostRef) {
        let env = odra_test::env();
        let host = GuardedHost::deploy(&env, NoArgs);
        (env, host)
    }

    // --- Ownable ---

    #[test]
    fn deployer_becomes_owner() {
        let (env, host) = setup();
        assert_eq!(host.owner(), env.get_account(0));
    }

    #[test]
    fn owner_passes_owner_gate() {
        let (_env, mut host) = setup();
        host.owner_bump();
        assert_eq!(host.counter(), 1);
    }

    #[test]
    fn non_owner_reverts_on_owner_gate() {
        let (env, mut host) = setup();
        env.set_caller(env.get_account(1));
        assert_eq!(
            host.try_owner_bump(),
            Err(AccessError::CallerNotTheOwner.into())
        );
        assert_eq!(host.counter(), 0);
    }

    #[test]
    fn ownership_transfer_moves_the_gate() {
        let (env, mut host) = setup();
        let new_owner = env.get_account(1);
        host.transfer_ownership(new_owner);
        assert_eq!(host.owner(), new_owner);

        // Old owner is now locked out; new owner passes.
        assert_eq!(
            host.try_owner_bump(),
            Err(AccessError::CallerNotTheOwner.into())
        );
        env.set_caller(new_owner);
        host.owner_bump();
        assert_eq!(host.counter(), 1);
    }

    #[test]
    fn non_owner_cannot_transfer_ownership() {
        let (env, mut host) = setup();
        let attacker = env.get_account(1);
        env.set_caller(attacker);
        assert_eq!(
            host.try_transfer_ownership(attacker),
            Err(AccessError::CallerNotTheOwner.into())
        );
        assert_eq!(host.owner(), env.get_account(0));
    }

    // --- Pauseable ---

    #[test]
    fn starts_unpaused_and_gate_is_open() {
        let (_env, mut host) = setup();
        assert!(!host.is_paused());
        host.bump_when_not_paused();
        assert_eq!(host.counter(), 1);
    }

    #[test]
    fn pause_closes_the_gate_unpause_reopens_it() {
        let (_env, mut host) = setup();
        host.pause();
        assert!(host.is_paused());
        assert_eq!(
            host.try_bump_when_not_paused(),
            Err(SecurityError::UnpausedRequired.into())
        );
        assert_eq!(host.counter(), 0);

        host.unpause();
        assert!(!host.is_paused());
        host.bump_when_not_paused();
        assert_eq!(host.counter(), 1);
    }

    #[test]
    fn pause_when_paused_and_unpause_when_unpaused_revert() {
        let (_env, mut host) = setup();
        assert_eq!(
            host.try_unpause(),
            Err(SecurityError::PausedRequired.into())
        );
        host.pause();
        assert_eq!(
            host.try_pause(),
            Err(SecurityError::UnpausedRequired.into())
        );
    }

    #[test]
    fn only_owner_can_pause() {
        let (env, mut host) = setup();
        env.set_caller(env.get_account(1));
        assert_eq!(host.try_pause(), Err(AccessError::CallerNotTheOwner.into()));
        assert!(!host.is_paused());
    }

    // --- ReentrancyGuard ---

    #[test]
    fn guarded_section_runs_and_releases_lock() {
        let (_env, mut host) = setup();
        host.guarded_bump();
        host.guarded_bump();
        assert_eq!(host.counter(), 2);
        assert!(!host.is_locked());
    }

    #[test]
    fn reentering_a_held_lock_reverts() {
        let (_env, mut host) = setup();
        host.enter_without_exit();
        assert!(host.is_locked());
        // Second start() while the lock is held == reentrant call.
        assert_eq!(host.try_enter_without_exit(), Err(Error::Reentrancy.into()));
        assert_eq!(host.try_guarded_bump(), Err(Error::Reentrancy.into()));
    }

    #[test]
    fn end_releases_the_lock_for_the_next_section() {
        let (_env, mut host) = setup();
        host.enter_without_exit();
        host.release();
        assert!(!host.is_locked());
        host.guarded_bump();
        assert_eq!(host.counter(), 1);
    }

    #[test]
    fn reverted_guarded_call_does_not_poison_the_lock() {
        let (_env, mut host) = setup();
        host.enter_without_exit();
        // This call reverts; its state changes (none) are rolled back and the
        // pre-existing lock stays held.
        assert_eq!(host.try_guarded_bump(), Err(Error::Reentrancy.into()));
        assert!(host.is_locked());
        host.release();
        host.guarded_bump();
        assert_eq!(host.counter(), 1);
    }
}
