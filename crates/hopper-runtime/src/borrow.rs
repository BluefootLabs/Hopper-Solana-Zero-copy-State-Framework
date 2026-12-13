//! Hopper-owned borrow guards for account data.
//!
//! `Ref` and `RefMut` are the safe, drop-guarded handles returned by every
//! Hopper access path: `load()`, `segment_ref()`, `raw_ref()`, and the
//! mutable variants. The representation is backend-sensitive so the hot
//! path stays tight:
//!
//! - **Solana (on-chain)**. `{ ptr, state_ptr }`. Two pointer words, no
//!   extra guards, no slice fat-pointer, no ZSTs. Drop decrements or
//!   restores the single `borrow_state` byte on the `RuntimeAccount`
//!   directly. This is Hopper Native's pointer-shaped hot path with
//!   deterministic RAII release built into the guard.
//!
//! - **non-Solana host tests**.
//!   `{ ptr, guard, token, _marker }`. Shared guards retain the native
//!   guard; exclusive guards retain its release state without retaining a
//!   parent mutable reference that moving the wrapper could retag. Both also
//!   retain Hopper's cross-handle alias registry token until drop.
//!
//! Both reprs expose the same surface: `Deref`/`DerefMut` into `T`,
//! `as_ptr` / `as_mut_ptr`, byte-slice narrowing (`slice`, `slice_from`),
//! and byte-level pointer projection (`project`). Generated accessors use the
//! same API on both targets while the target-specific representation remains
//! internal.

use core::marker::PhantomData;

use crate::borrow_registry::BorrowToken;
use crate::error::ProgramError;
use crate::native_boundary::{BackendRef, BackendRefMut};

// ══════════════════════════════════════════════════════════════════════
//  Ref (shared borrow)
// ══════════════════════════════════════════════════════════════════════

/// Shared (immutable) borrow guard for account data.
///
/// Derefs to the borrowed data. On drop, the shared borrow is released
///. on Solana by decrementing the single `RuntimeAccount.borrow_state`
/// byte, on host targets by dropping the backend guard and the
/// cross-handle alias token.
#[cfg(target_os = "solana")]
pub struct Ref<'a, T: ?Sized> {
    ptr: *const T,
    state: *mut u8,
    _marker: PhantomData<&'a T>,
}

#[cfg(not(target_os = "solana"))]
pub struct Ref<'a, T: ?Sized> {
    ptr: *const T,
    guard: BackendRef<'a, [u8]>,
    token: BorrowToken,
    _marker: PhantomData<&'a T>,
}

impl<'a> Ref<'a, [u8]> {
    /// Wrap an active-backend byte borrow into a Hopper Ref.
    ///
    /// On Solana this extracts the shared-borrow state pointer from the
    /// native guard without any further wrapping. the resulting `Ref`
    /// is `{ ptr, state }` only.
    #[inline(always)]
    pub(crate) fn from_backend(inner: BackendRef<'a, [u8]>, token: BorrowToken) -> Self {
        #[cfg(target_os = "solana")]
        {
            let _ = token; // ZST on Solana, dropped immediately.
            let (bytes, state) = inner.into_raw_parts();
            Self {
                ptr: bytes as *const [u8],
                state,
                _marker: PhantomData,
            }
        }
        #[cfg(not(target_os = "solana"))]
        {
            let ptr = (&*inner) as *const [u8];
            Self {
                ptr,
                guard: inner,
                token,
                _marker: PhantomData,
            }
        }
    }

    /// Project a byte borrow into another typed view over the same
    /// underlying bytes. The new guard owns the same release mechanics
    ///. when the returned `Ref<U>` drops, the underlying account
    /// borrow is released exactly as if the original byte borrow had
    /// dropped.
    ///
    /// # Safety
    ///
    /// `ptr` must point inside the byte slice that this `Ref<[u8]>`
    /// guards (offset bounds checked by the caller), the pointee must
    /// be valid `U` for any bit pattern (`U: Pod`-style), and `ptr`
    /// must satisfy `U`'s alignment requirements. Hopper's typed access
    /// APIs enforce this by requiring alignment-1 wire/pod types. The
    /// returned `Ref<U>` inherits the source guard's lifetime, so the
    /// account stays read-borrowed for as long as the typed view lives.
    #[inline(always)]
    pub unsafe fn project<U: ?Sized>(self, ptr: *const U) -> Ref<'a, U> {
        #[cfg(target_os = "solana")]
        {
            let state = self.state;
            core::mem::forget(self);
            Ref {
                ptr,
                state,
                _marker: PhantomData,
            }
        }
        #[cfg(not(target_os = "solana"))]
        {
            let Self { guard, token, .. } = self;
            Ref {
                ptr,
                guard,
                token,
                _marker: PhantomData,
            }
        }
    }

    /// Narrow a shared byte-slice borrow to a tail starting at `offset`.
    #[inline(always)]
    pub fn slice_from(self, offset: usize) -> Ref<'a, [u8]> {
        // SAFETY: `self.ptr` is a valid slice pointer projected from the
        // currently-held shared borrow; the subslice inherits the same
        // borrow lifetime.
        let bytes = unsafe { &*self.ptr };
        let new_ptr = &bytes[offset..] as *const [u8];
        // SAFETY: `new_ptr` points into the bytes this guard already covers,
        // and `project` moves the guard to it, so the borrow that protects
        // the sub-slice is the one that was taken.
        unsafe { self.project(new_ptr) }
    }

    /// Narrow a shared byte-slice borrow to a checked sub-slice.
    #[inline(always)]
    pub fn slice(self, offset: usize, len: usize) -> Result<Ref<'a, [u8]>, ProgramError> {
        // SAFETY: see `slice_from`.
        let bytes = unsafe { &*self.ptr };
        let end = offset
            .checked_add(len)
            .ok_or(ProgramError::ArithmeticOverflow)?;
        if end > bytes.len() {
            return Err(ProgramError::AccountDataTooSmall);
        }
        let new_ptr = &bytes[offset..end] as *const [u8];
        // SAFETY: `new_ptr` points into the bytes this guard already covers
        // (the range was checked above), and `project` moves the guard to it.
        Ok(unsafe { self.project(new_ptr) })
    }

    #[inline(always)]
    pub fn as_bytes_ptr(&self) -> *const u8 {
        let bytes: &[u8] = self;
        bytes.as_ptr()
    }
}

impl<T: ?Sized> Ref<'_, T> {
    #[inline(always)]
    pub fn as_ptr(&self) -> *const T {
        self.ptr
    }

    /// Keep this borrow for the rest of the instruction: dropping the
    /// guard no longer counts it down. See [`RefMut::scope`].
    #[inline(always)]
    pub(crate) fn scope(&mut self) {
        #[cfg(target_os = "solana")]
        {
            self.state = core::ptr::null_mut();
        }
    }
}

impl<'a, T> Ref<'a, T> {
    /// Construct a lean Ref from a direct segment pointer plus the
    /// shared-borrow state pointer that manages the RAII release.
    ///
    /// This is the Solana-native segment path: skips every intermediate
    /// wrapper and materializes the final `{ptr, state}` shape directly.
    #[cfg(target_os = "solana")]
    #[inline(always)]
    pub(crate) fn from_segment(ptr: *const T, state: *mut u8) -> Self {
        Self {
            ptr,
            state,
            _marker: PhantomData,
        }
    }
}

impl<T: ?Sized> core::ops::Deref for Ref<'_, T> {
    type Target = T;

    #[inline(always)]
    fn deref(&self) -> &T {
        // SAFETY: `self.ptr` was projected from a live shared borrow. On
        // Solana the borrow is kept alive by the `state` field's Drop
        // impl; on host targets by the `guard` + `token` fields. Field
        // drop order guarantees the pointee outlives the `&self` borrow.
        // SAFETY: `ptr` was projected from a live borrow that this guard
        // keeps alive until it is dropped.
        unsafe { &*self.ptr }
    }
}

#[cfg(target_os = "solana")]
impl<T: ?Sized> Drop for Ref<'_, T> {
    #[inline(always)]
    fn drop(&mut self) {
        if self.state.is_null() {
            return;
        }
        // Mirror `hopper_native::borrow::Ref::drop`: decrement the
        // shared count, restoring NOT_BORROWED on the last release.
        // SAFETY: `state` is non-null (checked above) and points at the
        // borrow-state byte of the account this guard borrowed; the account
        // header outlives every guard of the invocation.
        unsafe {
            let current = *self.state;
            if current == 1 {
                *self.state = hopper_native::NOT_BORROWED;
            } else {
                *self.state = current - 1;
            }
        }
    }
}

// ══════════════════════════════════════════════════════════════════════
//  RefMut (exclusive borrow)
// ══════════════════════════════════════════════════════════════════════

/// Exclusive (mutable) borrow guard for account data.
///
/// See the [module docs](self) for the representation split. On Solana
/// the guard is `{ptr, state}`; on host targets the full backend-guard
/// stack is kept so test harnesses behave identically to real runtime.
#[cfg(target_os = "solana")]
pub struct RefMut<'a, T: ?Sized> {
    ptr: *mut T,
    state: *mut u8,
    _marker: PhantomData<&'a mut T>,
}

#[cfg(not(target_os = "solana"))]
pub struct RefMut<'a, T: ?Sized> {
    ptr: *mut T,
    guard: ExclusiveLease,
    token: BorrowToken,
    _marker: PhantomData<&'a mut T>,
}

/// Owns the native release obligation without storing a parent `&mut [u8]`.
#[cfg(not(target_os = "solana"))]
struct ExclusiveLease(*mut u8);

#[cfg(not(target_os = "solana"))]
impl Drop for ExclusiveLease {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: from_backend transfers the native guard's live lease here.
            // Projections move this owner; exactly one final drop releases it.
            unsafe {
                *self.0 = hopper_native::NOT_BORROWED;
            }
        }
    }
}

impl<'a> RefMut<'a, [u8]> {
    /// Wrap an active-backend mutable byte borrow into a Hopper RefMut.
    #[inline(always)]
    pub(crate) fn from_backend(inner: BackendRefMut<'a, [u8]>, token: BorrowToken) -> Self {
        #[cfg(target_os = "solana")]
        {
            let _ = token;
            let (bytes, state) = inner.into_raw_parts();
            Self {
                ptr: bytes as *mut [u8],
                state,
                _marker: PhantomData,
            }
        }
        #[cfg(not(target_os = "solana"))]
        {
            // Consume the parent before deriving our raw pointer. Retaining and
            // moving the parent's &mut after a reborrow invalidates that pointer
            // under Stacked Borrows, even if the lease flag is still correct.
            let (bytes, state) = inner.into_raw_parts();
            Self {
                ptr: bytes as *mut [u8],
                guard: ExclusiveLease(state),
                token,
                _marker: PhantomData,
            }
        }
    }

    /// Project a mutable byte borrow into another mutable view over the
    /// same underlying bytes. The new guard owns the same release
    /// mechanics. the exclusive borrow stays held until the returned
    /// `RefMut<U>` drops.
    ///
    /// # Safety
    ///
    /// Same contract as [`Ref::project`]: `ptr` must point inside the
    /// byte slice this guard owns, the pointee must be valid `U`
    /// for any bit pattern (`U: Pod`-style), and `ptr` must satisfy
    /// `U` alignment. The returned `RefMut<U>`
    /// inherits the source guard's lifetime so the account stays
    /// exclusively borrowed for as long as the typed view lives.
    #[inline(always)]
    pub unsafe fn project<U: ?Sized>(self, ptr: *mut U) -> RefMut<'a, U> {
        #[cfg(target_os = "solana")]
        {
            let state = self.state;
            core::mem::forget(self);
            RefMut {
                ptr,
                state,
                _marker: PhantomData,
            }
        }
        #[cfg(not(target_os = "solana"))]
        {
            let Self { guard, token, .. } = self;
            RefMut {
                ptr,
                guard,
                token,
                _marker: PhantomData,
            }
        }
    }

    /// Narrow an exclusive byte-slice borrow to a tail starting at `offset`.
    #[inline(always)]
    pub fn slice_from(self, offset: usize) -> RefMut<'a, [u8]> {
        // SAFETY: `new_ptr` points into the bytes this guard already covers,
        // and `project` moves the guard to it, so the borrow that protects
        // the sub-slice is the one that was taken.
        let bytes = unsafe { &mut *self.ptr };
        let new_ptr = &mut bytes[offset..] as *mut [u8];
        // SAFETY: `new_ptr` lies inside the bytes this guard covers.
        unsafe { self.project(new_ptr) }
    }

    /// Narrow an exclusive byte-slice borrow to a checked sub-slice.
    #[inline(always)]
    pub fn slice(self, offset: usize, len: usize) -> Result<RefMut<'a, [u8]>, ProgramError> {
        // SAFETY: `new_ptr` points into the bytes this guard already covers
        // (the range was checked above), and `project` moves the guard to it.
        let bytes = unsafe { &mut *self.ptr };
        let end = offset
            .checked_add(len)
            .ok_or(ProgramError::ArithmeticOverflow)?;
        if end > bytes.len() {
            return Err(ProgramError::AccountDataTooSmall);
        }
        let new_ptr = &mut bytes[offset..end] as *mut [u8];
        // SAFETY: `new_ptr` points into the bytes this guard already covers
        // (the range was checked above), and `project` moves the guard to it.
        Ok(unsafe { self.project(new_ptr) })
    }

    #[inline(always)]
    pub fn as_bytes_mut_ptr(&mut self) -> *mut u8 {
        let bytes: &mut [u8] = self;
        bytes.as_mut_ptr()
    }
}

impl<'a, T> RefMut<'a, T> {
    /// Construct a lean RefMut from a direct segment pointer plus the
    /// exclusive-borrow state pointer.
    #[cfg(target_os = "solana")]
    #[inline(always)]
    pub(crate) fn from_segment(ptr: *mut T, state: *mut u8) -> Self {
        Self {
            ptr,
            state,
            _marker: PhantomData,
        }
    }
}

impl<T: ?Sized> RefMut<'_, T> {
    #[inline(always)]
    pub fn as_ptr(&self) -> *const T {
        self.ptr
    }

    #[inline(always)]
    pub fn as_mut_ptr(&mut self) -> *mut T {
        self.ptr
    }
}

/// The borrow byte of an exclusive borrow that is lent out for reading.
///
/// It is the largest shared count. A shared check passes on it, so a CPI may
/// name the account read-only. One more shared borrow would wrap into the
/// not-borrowed value and is refused, and a mutable borrow, a close and a
/// resize are refused as they are for any shared borrow. Nothing can release
/// it either: the lender held the account exclusively, so no shared guard
/// exists to count down from it.
pub(crate) const LENT: u8 = hopper_native::NOT_BORROWED - 1;

impl<T: ?Sized> RefMut<'_, T> {
    /// The borrow byte an operation that parks this borrow writes.
    ///
    /// On chain it is the one the caller names: the account's own, which
    /// the wrapper that holds this guard can always find, where a guard
    /// scoped to the instruction has forgotten it. Off chain the guard's
    /// own lease is the byte.
    #[inline(always)]
    fn park_byte(&self, byte: *mut u8) -> *mut u8 {
        #[cfg(target_os = "solana")]
        {
            byte
        }
        #[cfg(not(target_os = "solana"))]
        {
            let _ = byte;
            self.guard.0
        }
    }

    /// Run `f` with this exclusive borrow parked as a full shared count,
    /// then take it back. Taking it back cannot fail: see [`LENT`].
    ///
    /// # Safety
    ///
    /// `byte` is the borrow byte of the account this guard borrowed.
    #[inline(always)]
    pub(crate) unsafe fn lend_shared<R>(&mut self, byte: *mut u8, f: impl FnOnce() -> R) -> R {
        struct Restore<'g, 'a, T: ?Sized>(&'g mut RefMut<'a, T>, *mut u8);

        impl<T: ?Sized> Drop for Restore<'_, '_, T> {
            #[inline(always)]
            fn drop(&mut self) {
                // SAFETY: the pointer is the one `lend_shared` was called
                // with: the borrow byte of the account this guard borrowed,
                // which lives in the account header for the whole
                // invocation.
                unsafe {
                    *self.0.park_byte(self.1) = 0;
                }
                #[cfg(not(target_os = "solana"))]
                self.0.token.unlend();
            }
        }

        // SAFETY: by this function's contract the pointer is the borrow
        // byte of the account this guard borrowed, which lives in the
        // account header for the whole invocation. The guard holds the
        // exclusive borrow, so no shared guard exists that could count
        // this value down.
        unsafe {
            *self.park_byte(byte) = LENT;
        }
        #[cfg(not(target_os = "solana"))]
        self.token.lend();
        let _restore = Restore(self, byte);
        f()
    }

    /// Give the exclusive borrow up without dropping the guard. The guard
    /// must not be dereferenced until [`resume`](Self::resume) succeeds.
    ///
    /// # Safety
    ///
    /// `byte` is the borrow byte of the account this guard borrowed.
    #[inline(always)]
    pub(crate) unsafe fn suspend(&mut self, byte: *mut u8) {
        // SAFETY: by this function's contract the pointer is the borrow
        // byte of the account this guard borrowed, which lives in the
        // account header for the whole invocation.
        unsafe {
            *self.park_byte(byte) = hopper_native::NOT_BORROWED;
        }
        #[cfg(not(target_os = "solana"))]
        self.token.suspend();
    }

    /// Take the exclusive borrow back after [`suspend`](Self::suspend).
    /// Refused when anything else borrowed the account in between and still
    /// holds it.
    ///
    /// # Safety
    ///
    /// `byte` is the borrow byte of the account this guard borrowed.
    #[inline(always)]
    pub(crate) unsafe fn resume(&mut self, byte: *mut u8) -> Result<(), ProgramError> {
        let byte = self.park_byte(byte);
        // SAFETY: by this function's contract the pointer is the borrow
        // byte of the account this guard borrowed, which lives in the
        // account header for the whole invocation.
        if unsafe { *byte } != hopper_native::NOT_BORROWED {
            return Err(ProgramError::AccountBorrowFailed);
        }
        #[cfg(not(target_os = "solana"))]
        self.token.resume()?;
        // SAFETY: as above, and the byte was just read as not borrowed, so
        // writing the exclusive value stomps on no live borrow.
        unsafe {
            *byte = 0;
        }
        Ok(())
    }

    /// Keep this borrow for the rest of the instruction: dropping the
    /// guard no longer restores the account's borrow byte.
    ///
    /// On chain the guard forgets where the byte is, which is the state a
    /// drop already tests for, so a guard that is never scoped compiles as
    /// it did. Off chain this does nothing: a test may pass the same
    /// account to a second call, and the host registry has to be told.
    #[inline(always)]
    pub(crate) fn scope(&mut self) {
        #[cfg(target_os = "solana")]
        {
            self.state = core::ptr::null_mut();
        }
    }

    /// Make dropping this guard a no-op. For a guard that was suspended and
    /// could not be resumed: the borrow byte now belongs to whoever took the
    /// account in between.
    #[inline(always)]
    pub(crate) fn detach(&mut self) {
        #[cfg(target_os = "solana")]
        {
            self.state = core::ptr::null_mut();
        }
        #[cfg(not(target_os = "solana"))]
        {
            self.guard.0 = core::ptr::null_mut();
            self.token.detach();
        }
    }
}

impl<T: ?Sized> core::ops::Deref for RefMut<'_, T> {
    type Target = T;

    #[inline(always)]
    fn deref(&self) -> &T {
        // SAFETY: see `Ref::deref`.
        unsafe { &*self.ptr }
    }
}

impl<T: ?Sized> core::ops::DerefMut for RefMut<'_, T> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: exclusive borrow guaranteed by the guard's lifetime.
        unsafe { &mut *self.ptr }
    }
}

#[cfg(target_os = "solana")]
impl<T: ?Sized> Drop for RefMut<'_, T> {
    #[inline(always)]
    fn drop(&mut self) {
        if self.state.is_null() {
            return;
        }
        // Exclusive borrow. restore NOT_BORROWED.
        // SAFETY: `state` is non-null (checked above) and points at the
        // borrow-state byte of the account this guard borrowed; the account
        // header outlives every guard of the invocation.
        unsafe {
            *self.state = hopper_native::NOT_BORROWED;
        }
    }
}

impl<T: ?Sized> core::fmt::Debug for Ref<'_, T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Ref")
            .field("ptr", &self.ptr)
            .finish_non_exhaustive()
    }
}

impl<T: ?Sized> core::fmt::Debug for RefMut<'_, T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("RefMut")
            .field("ptr", &self.ptr)
            .finish_non_exhaustive()
    }
}

// ══════════════════════════════════════════════════════════════════════
//  Size invariants
// ══════════════════════════════════════════════════════════════════════
//
// These `const _: ()` blocks bake the flat-wrapper promise into the
// build. If a future refactor adds another pointer or RAII field the
// build fails here, loudly, rather than silently re-inflating the hot
// path. On Solana a `Ref<u64>` must be exactly two pointer-words
// (ptr + state); a `Ref<[u8]>` takes one extra word for the slice-ptr
// length component.

#[cfg(target_os = "solana")]
const _: () = {
    assert!(
        core::mem::size_of::<Ref<'static, u64>>() == core::mem::size_of::<usize>() * 2,
        "Ref<T: Sized> on Solana must be exactly (ptr, state) = 2 words",
    );
    assert!(
        core::mem::size_of::<RefMut<'static, u64>>() == core::mem::size_of::<usize>() * 2,
        "RefMut<T: Sized> on Solana must be exactly (ptr, state) = 2 words",
    );
};
