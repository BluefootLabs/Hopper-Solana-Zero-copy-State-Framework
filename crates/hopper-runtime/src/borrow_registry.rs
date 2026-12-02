//! Fixed-capacity alias registry for Hopper account borrows.
//!
//! Backends already enforce borrow rules for one canonical account handle.
//! Hopper layers an address-keyed registry on top so duplicate handles that
//! resolve to the same account identity cannot silently mix shared and mutable
//! access across the runtime API.

use crate::address::Address;
use crate::error::ProgramError;
pub(crate) use imp::{check_mutable, check_shared, BorrowToken};

#[cfg(target_os = "solana")]
mod imp {
    use super::{Address, ProgramError};

    #[derive(Debug)]
    pub(crate) struct BorrowToken;

    impl BorrowToken {
        #[inline(always)]
        pub(crate) fn shared(_address: &Address) -> Result<Self, ProgramError> {
            Ok(Self)
        }

        #[inline(always)]
        pub(crate) fn mutable(_address: &Address) -> Result<Self, ProgramError> {
            Ok(Self)
        }
    }

    #[inline(always)]
    pub(crate) fn check_shared(_address: &Address) -> Result<(), ProgramError> {
        Ok(())
    }

    #[inline(always)]
    pub(crate) fn check_mutable(_address: &Address) -> Result<(), ProgramError> {
        Ok(())
    }
}

#[cfg(not(target_os = "solana"))]
mod imp {
    use super::{Address, ProgramError};
    use crate::MAX_TX_ACCOUNTS;

    #[cfg(any(test, feature = "thread-local-registry"))]
    use std::cell::RefCell;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum BorrowAccess {
        Shared,
        Mutable,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) struct BorrowState {
        pub address: Address,
        pub shared_count: u16,
        pub mutable: bool,
    }

    impl BorrowState {
        pub const EMPTY: Self = Self {
            address: Address::new([0; 32]),
            shared_count: 0,
            mutable: false,
        };

        #[inline(always)]
        const fn is_empty(&self) -> bool {
            !self.mutable && self.shared_count == 0
        }
    }

    #[derive(Debug)]
    pub(crate) struct BorrowToken {
        address: Address,
        access: BorrowAccess,
        /// Set when the borrow this token stood for is gone and something
        /// else may own the entry now, so dropping the token must not
        /// touch it.
        detached: bool,
    }

    impl BorrowToken {
        #[inline]
        pub(crate) fn shared(address: &Address) -> Result<Self, ProgramError> {
            with_registry_mut(|registry| registry.register(*address, BorrowAccess::Shared))?;
            Ok(Self {
                address: *address,
                access: BorrowAccess::Shared,
                detached: false,
            })
        }

        #[inline]
        pub(crate) fn mutable(address: &Address) -> Result<Self, ProgramError> {
            with_registry_mut(|registry| registry.register(*address, BorrowAccess::Mutable))?;
            Ok(Self {
                address: *address,
                access: BorrowAccess::Mutable,
                detached: false,
            })
        }

        /// Turn this exclusive entry into a full shared count: a shared
        /// check passes, and no borrow of either kind can be added.
        pub(crate) fn lend(&self) {
            with_registry_mut(|registry| registry.set_lent(self.address, true));
        }

        /// Undo [`lend`](Self::lend).
        pub(crate) fn unlend(&self) {
            with_registry_mut(|registry| registry.set_lent(self.address, false));
        }

        /// Give the exclusive entry up while keeping the token.
        pub(crate) fn suspend(&self) {
            with_registry_mut(|registry| registry.release(self.address, self.access));
        }

        /// Take the exclusive entry back after [`suspend`](Self::suspend).
        pub(crate) fn resume(&self) -> Result<(), ProgramError> {
            with_registry_mut(|registry| registry.register(self.address, self.access))
        }

        /// Make dropping this token a no-op.
        pub(crate) fn detach(&mut self) {
            self.detached = true;
        }
    }

    impl Drop for BorrowToken {
        fn drop(&mut self) {
            if self.detached {
                return;
            }
            with_registry_mut(|registry| registry.release(self.address, self.access));
        }
    }

    pub(crate) fn check_shared(address: &Address) -> Result<(), ProgramError> {
        with_registry(|registry| registry.can_register(*address, BorrowAccess::Shared))
    }

    pub(crate) fn check_mutable(address: &Address) -> Result<(), ProgramError> {
        with_registry(|registry| registry.can_register(*address, BorrowAccess::Mutable))
    }

    struct BorrowRegistry {
        entries: [BorrowState; MAX_TX_ACCOUNTS],
    }

    impl BorrowRegistry {
        const fn new() -> Self {
            Self {
                entries: [BorrowState::EMPTY; MAX_TX_ACCOUNTS],
            }
        }

        fn can_register(&self, address: Address, access: BorrowAccess) -> Result<(), ProgramError> {
            if let Some(index) = self.find(address) {
                let state = self.entries[index];
                return match access {
                    BorrowAccess::Shared if state.mutable => Err(ProgramError::AccountBorrowFailed),
                    BorrowAccess::Mutable if state.mutable || state.shared_count != 0 => {
                        Err(ProgramError::AccountBorrowFailed)
                    }
                    _ => Ok(()),
                };
            }

            if self.first_empty().is_some() {
                Ok(())
            } else {
                Err(ProgramError::AccountBorrowFailed)
            }
        }

        fn register(&mut self, address: Address, access: BorrowAccess) -> Result<(), ProgramError> {
            self.can_register(address, access)?;

            let index = match self.find(address) {
                Some(index) => index,
                None => self
                    .first_empty()
                    .ok_or(ProgramError::AccountBorrowFailed)?,
            };

            let state = &mut self.entries[index];
            if state.is_empty() {
                state.address = address;
            }

            match access {
                BorrowAccess::Shared => {
                    state.shared_count = state
                        .shared_count
                        .checked_add(1)
                        .ok_or(ProgramError::AccountBorrowFailed)?;
                }
                BorrowAccess::Mutable => {
                    state.mutable = true;
                }
            }

            Ok(())
        }

        fn release(&mut self, address: Address, access: BorrowAccess) {
            let Some(index) = self.find(address) else {
                return;
            };

            let state = &mut self.entries[index];
            match access {
                BorrowAccess::Shared => {
                    if state.shared_count != 0 {
                        state.shared_count -= 1;
                    }
                }
                BorrowAccess::Mutable => {
                    state.mutable = false;
                }
            }

            if state.is_empty() {
                *state = BorrowState::EMPTY;
            }
        }

        /// Park an exclusive entry as a full shared count, or restore it.
        fn set_lent(&mut self, address: Address, lent: bool) {
            let Some(index) = self.find(address) else {
                return;
            };
            let state = &mut self.entries[index];
            if lent {
                state.mutable = false;
                state.shared_count = u16::MAX;
            } else {
                state.shared_count = 0;
                state.mutable = true;
            }
        }

        #[inline(always)]
        fn find(&self, address: Address) -> Option<usize> {
            let mut index = 0;
            while index < self.entries.len() {
                let state = self.entries[index];
                if !state.is_empty() && state.address == address {
                    return Some(index);
                }
                index += 1;
            }
            None
        }

        #[inline(always)]
        fn first_empty(&self) -> Option<usize> {
            let mut index = 0;
            while index < self.entries.len() {
                if self.entries[index].is_empty() {
                    return Some(index);
                }
                index += 1;
            }
            None
        }
    }

    // Per-thread registry: hopper-runtime's own unit tests always get it
    // (`test`), and downstream test binaries opt in via the
    // `thread-local-registry` feature in their dev-dependencies. The
    // `#[cfg(test)]` alone is NOT enough for dependents: when e.g.
    // hopper-core's test binary builds, hopper-runtime compiles as a
    // plain dependency (`cfg(test)` false), so without the feature all
    // of that binary's parallel test threads would share the global
    // spinlocked registry below, and two unrelated tests using the same
    // fake address with overlapping ranges would transiently collide
    // into a spurious `AccountBorrowFailed`.
    #[cfg(any(test, feature = "thread-local-registry"))]
    std::thread_local! {
        static REGISTRY: RefCell<BorrowRegistry> = const { RefCell::new(BorrowRegistry::new()) };
    }

    /// Host fallback registry cell (no `test`, no `thread-local-registry`
    /// feature; i.e. `no_std` hosts): an `UnsafeCell` global guarded by a
    /// `core`-only atomic spinlock so the `Sync` impl below is actually
    /// justified. The earlier version handed out `&`/`&mut` from the
    /// bare `UnsafeCell` with no synchronization, which is a data race the
    /// moment a host process (fuzzer, downstream binary) touches accounts
    /// from two threads. Critical sections here are a handful of array
    /// scans, so a spinlock is appropriate; a re-entrant call from inside
    /// the closure now deadlocks loudly instead of aliasing `&mut`.
    #[cfg(not(any(test, feature = "thread-local-registry")))]
    struct RegistryCell {
        lock: core::sync::atomic::AtomicBool,
        cell: core::cell::UnsafeCell<BorrowRegistry>,
    }

    // SAFETY: all access to `cell` goes through `with_lock`, which serializes
    // via the acquire/release spinlock, so no two threads can observe the
    // registry concurrently.
    #[cfg(not(any(test, feature = "thread-local-registry")))]
    unsafe impl Sync for RegistryCell {}

    #[cfg(not(any(test, feature = "thread-local-registry")))]
    static REGISTRY: RegistryCell = RegistryCell {
        lock: core::sync::atomic::AtomicBool::new(false),
        cell: core::cell::UnsafeCell::new(BorrowRegistry::new()),
    };

    #[cfg(not(any(test, feature = "thread-local-registry")))]
    fn with_lock<R>(f: impl FnOnce(&mut BorrowRegistry) -> R) -> R {
        use core::sync::atomic::Ordering;
        while REGISTRY
            .lock
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            core::hint::spin_loop();
        }
        // SAFETY: the spinlock above grants exclusive access to the cell
        // until the store below releases it.
        let result = f(unsafe { &mut *REGISTRY.cell.get() });
        REGISTRY.lock.store(false, Ordering::Release);
        result
    }

    #[cfg(any(test, feature = "thread-local-registry"))]
    fn with_registry<R>(f: impl FnOnce(&BorrowRegistry) -> R) -> R {
        REGISTRY.with(|registry| {
            let registry = registry.borrow();
            f(&registry)
        })
    }

    #[cfg(not(any(test, feature = "thread-local-registry")))]
    fn with_registry<R>(f: impl FnOnce(&BorrowRegistry) -> R) -> R {
        with_lock(|registry| f(registry))
    }

    #[cfg(any(test, feature = "thread-local-registry"))]
    fn with_registry_mut<R>(f: impl FnOnce(&mut BorrowRegistry) -> R) -> R {
        REGISTRY.with(|registry| {
            let mut registry = registry.borrow_mut();
            f(&mut registry)
        })
    }

    #[cfg(not(any(test, feature = "thread-local-registry")))]
    fn with_registry_mut<R>(f: impl FnOnce(&mut BorrowRegistry) -> R) -> R {
        with_lock(f)
    }
}
