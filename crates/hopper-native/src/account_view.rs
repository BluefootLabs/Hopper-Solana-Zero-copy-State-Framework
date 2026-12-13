//! RuntimeAccount memory layout and AccountView zero-copy wrapper.
//!
//! `RuntimeAccount` maps 1:1 onto the BPF input buffer layout that the
//! Solana runtime writes for each account. `AccountView` is a thin
//! pointer to a `RuntimeAccount` in that buffer, providing safe accessors
//! for address, owner, flags, lamports, and data.

use core::marker::PhantomData;

use crate::address::{address_eq, Address};
use crate::borrow::{Ref, RefMut};
use crate::error::ProgramError;
use crate::raw_account::RuntimeAccount;
use crate::{ProgramResult, MAX_PERMITTED_DATA_INCREASE, NOT_BORROWED};

// ── AccountView ──────────────────────────────────────────────────────

/// Zero-copy view over a Solana account in the BPF input buffer.
///
/// `AccountView` stores a raw pointer to the `RuntimeAccount` header.
/// All accessor methods read directly from the input buffer with no copies.
#[repr(C)]
#[cfg_attr(feature = "copy", derive(Copy))]
#[derive(Clone, PartialEq, Eq)]
pub struct AccountView<'info> {
    raw: *mut RuntimeAccount,
    _marker: PhantomData<&'info RuntimeAccount>,
}

// SAFETY: On Solana execution is single-threaded. Host tools and fuzzers
// should not rely on cross-thread sharing of raw account pointers.
#[cfg(target_os = "solana")]
unsafe impl<'info> Send for AccountView<'info> {}
#[cfg(target_os = "solana")]
unsafe impl<'info> Sync for AccountView<'info> {}

impl<'info> AccountView<'info> {
    /// Construct an AccountView from a raw pointer.
    ///
    /// # Safety
    ///
    /// `raw` must point to a valid `RuntimeAccount` in the BPF input buffer
    /// (or a test allocation with the same layout), followed by at least
    /// `(*raw).data_len` bytes of account data. The four-byte `resize_delta`
    /// ABI slot must be zero, as the loader writes it, unless the length has
    /// already changed since instruction entry, in which case it must hold
    /// the entry-time length plus one. A test or harness allocation that
    /// builds a record at its entry-time length sets the slot to zero.
    #[inline(always)]
    pub const unsafe fn new_unchecked(raw: *mut RuntimeAccount) -> Self {
        Self {
            raw,
            _marker: PhantomData,
        }
    }

    #[inline(always)]
    pub(crate) const fn raw_ptr(&self) -> *mut RuntimeAccount {
        self.raw
    }

    // ── Getters ──────────────────────────────────────────────────────

    /// The account's public key.
    #[inline(always)]
    pub fn address(&self) -> &Address {
        // SAFETY: raw always points to a valid RuntimeAccount.
        unsafe { &(*self.raw).address }
    }

    /// The owning program's address.
    ///
    /// # Safety
    ///
    /// The returned reference is invalidated if the account is assigned
    /// to a new owner or closed. The caller must ensure no concurrent
    /// mutation occurs.
    #[inline(always)]
    pub unsafe fn owner(&self) -> &Address {
        // SAFETY: raw is valid; caller promises no concurrent mutation.
        unsafe { &(*self.raw).owner }
    }

    /// Whether this account signed the transaction.
    #[inline(always)]
    pub fn is_signer(&self) -> bool {
        // SAFETY: raw is valid.
        unsafe { (*self.raw).is_signer != 0 }
    }

    /// Whether this account is writable in the transaction.
    #[inline(always)]
    pub fn is_writable(&self) -> bool {
        // SAFETY: `raw` points at a live `RuntimeAccount` for `'info`: the
        // contract of `new_unchecked`, which the entrypoint parsers
        // establish. The field is copied out; no reference to the header is
        // formed.
        unsafe { (*self.raw).is_writable != 0 }
    }

    /// Whether this account contains an executable program.
    #[inline(always)]
    pub fn executable(&self) -> bool {
        // SAFETY: `raw` points at a live `RuntimeAccount` for `'info`: the
        // contract of `new_unchecked`, which the entrypoint parsers
        // establish. The field is copied out; no reference to the header is
        // formed.
        unsafe { (*self.raw).executable != 0 }
    }

    /// Current data length in bytes.
    #[inline(always)]
    pub fn data_len(&self) -> usize {
        // SAFETY: `raw` points at a live `RuntimeAccount` for `'info`: the
        // contract of `new_unchecked`, which the entrypoint parsers
        // establish. The field is copied out; no reference to the header is
        // formed.
        unsafe { (*self.raw).data_len as usize }
    }

    /// Data length the account had when this invocation started.
    ///
    /// It is recorded the first time the length can change: before this
    /// program resizes or closes the account, and before the account is
    /// handed to a CPI. Until then the current length is the original one,
    /// so an instruction that never does either pays nothing for it. The
    /// record lives in the four padding bytes at header offset 4, as the
    /// length plus one, so the zero the loader writes there reads as "not
    /// recorded".
    #[inline(always)]
    pub fn original_data_len(&self) -> usize {
        // SAFETY: `raw` points at a live `RuntimeAccount` for `'info`, the
        // contract of `new_unchecked`. The field is copied out.
        let recorded = u32::from_le(unsafe { (*self.raw).resize_delta });
        if recorded == 0 {
            self.data_len()
        } else {
            (recorded - 1) as usize
        }
    }

    /// Record the current length as the invocation's original length,
    /// unless one is recorded already. Called before anything that can
    /// change the length, so the record is always the entry-time length:
    /// this crate's resize and close paths, and every conversion of a view
    /// into a CPI account record, here and in `hopper-runtime`.
    #[doc(hidden)]
    #[inline(always)]
    pub fn record_original_data_len(&self) {
        // SAFETY: `raw` points at a live `RuntimeAccount`; the padding slot
        // is this crate's own and nothing else reads or writes it. An
        // account's data is at most 10 MiB, so the length plus one fits.
        unsafe {
            if (*self.raw).resize_delta == 0 {
                (*self.raw).resize_delta = ((*self.raw).data_len as u32 + 1).to_le();
            }
        }
    }

    /// Record zero as the invocation's original length, for an account a
    /// System create is about to make: the create succeeds only for an
    /// account that holds no data, so when it returns the length before it
    /// was zero, and nothing has to be read to write that down.
    ///
    /// Overwrites a length recorded earlier. That can only be a longer
    /// one, from an account this instruction emptied before creating it
    /// again, and the smaller baseline makes `resize` permit less growth,
    /// never more.
    #[doc(hidden)]
    #[inline(always)]
    pub fn record_created(&self) {
        // SAFETY: `raw` points at a live `RuntimeAccount`; the padding slot
        // is this crate's own and nothing else reads or writes it.
        unsafe {
            (*self.raw).resize_delta = 1u32.to_le();
        }
    }

    /// Difference between the current and original data length.
    #[inline(always)]
    pub fn resize_delta(&self) -> i32 {
        (self.data_len() as i64 - self.original_data_len() as i64) as i32
    }

    /// Current lamport balance.
    #[inline(always)]
    pub fn lamports(&self) -> u64 {
        // SAFETY: `raw` points at a live `RuntimeAccount` for `'info`: the
        // contract of `new_unchecked`, which the entrypoint parsers
        // establish. The field is copied out; no reference to the header is
        // formed.
        unsafe { (*self.raw).lamports }
    }

    /// Whether the account data is empty (data_len == 0).
    #[inline(always)]
    pub fn is_data_empty(&self) -> bool {
        self.data_len() == 0
    }

    /// Set the lamport balance.
    #[inline(always)]
    pub fn set_lamports(&self, lamports: u64) {
        // SAFETY: `raw` points at a live `RuntimeAccount` for `'info`. One
        // header field is stored through the raw pointer; no reference to the
        // header exists to be invalidated, and a program runs on one thread.
        unsafe {
            (*self.raw).lamports = lamports;
        }
    }

    // ── Ownership ────────────────────────────────────────────────────

    /// Check whether this account is owned by the given program.
    #[inline(always)]
    pub fn owned_by(&self, program: &Address) -> bool {
        // SAFETY: owner field is valid for the lifetime of the input buffer.
        unsafe { address_eq(&(*self.raw).owner, program) }
    }

    /// Assign a new owner.
    ///
    /// # Safety
    ///
    /// The caller must ensure the account is writable and that ownership
    /// transfer is authorized by the current owner program.
    #[inline(always)]
    pub unsafe fn assign(&self, new_owner: &Address) {
        // SAFETY: `raw` points at a live `RuntimeAccount` for `'info`. One
        // header field is stored through the raw pointer; no reference to the
        // header exists to be invalidated, and a program runs on one thread.
        // Whether the transfer is permitted is the caller's contract.
        unsafe {
            (*self.raw).owner = new_owner.clone();
        }
    }

    // ── Borrow tracking ─────────────────────────────────────────────

    /// Whether the account data is currently borrowed (shared or exclusive).
    #[inline(always)]
    pub fn is_borrowed(&self) -> bool {
        // SAFETY: `raw` points at a live `RuntimeAccount` for `'info`: the
        // contract of `new_unchecked`, which the entrypoint parsers
        // establish. The field is copied out; no reference to the header is
        // formed.
        unsafe { (*self.raw).borrow_state != NOT_BORROWED }
    }

    /// Whether the account data is exclusively (mutably) borrowed.
    #[inline(always)]
    pub fn is_borrowed_mut(&self) -> bool {
        // SAFETY: `raw` points at a live `RuntimeAccount` for `'info`: the
        // contract of `new_unchecked`, which the entrypoint parsers
        // establish. The field is copied out; no reference to the header is
        // formed.
        unsafe { (*self.raw).borrow_state == 0 }
    }

    /// Check that the account can be shared-borrowed.
    #[inline(always)]
    pub fn check_borrow(&self) -> Result<(), ProgramError> {
        // SAFETY: `raw` points at a live `RuntimeAccount` for `'info`: the
        // contract of `new_unchecked`, which the entrypoint parsers
        // establish. The field is copied out; no reference to the header is
        // formed.
        let state = unsafe { (*self.raw).borrow_state };
        if state == 0 {
            // Exclusively borrowed -- cannot share.
            Err(ProgramError::AccountBorrowFailed)
        } else {
            Ok(())
        }
    }

    /// Check that the account can be exclusively borrowed.
    #[inline(always)]
    pub fn check_borrow_mut(&self) -> Result<(), ProgramError> {
        // SAFETY: `raw` points at a live `RuntimeAccount` for `'info`: the
        // contract of `new_unchecked`, which the entrypoint parsers
        // establish. The field is copied out; no reference to the header is
        // formed.
        let state = unsafe { (*self.raw).borrow_state };
        if state != NOT_BORROWED {
            // Already borrowed (shared or exclusive).
            Err(ProgramError::AccountBorrowFailed)
        } else {
            Ok(())
        }
    }

    /// Acquire a shared data borrow, returning the borrow-state pointer for a
    /// [`Ref`] guard to release on drop.
    ///
    /// Mirrors the `try_borrow` state transition (increment with the 254 cap
    /// so the count can never wrap into a sentinel) without materializing the
    /// data slice; used by projection/lens paths that form their own typed
    /// reference into the data region.
    #[inline(always)]
    pub(crate) fn acquire_shared(&self) -> Result<*mut u8, ProgramError> {
        self.check_borrow()?;
        // SAFETY: `self.raw` is a valid `RuntimeAccount`; `borrow_state` is its
        // first byte. Taking a `*mut u8` to it creates no aliasing reference.
        let state_ptr = unsafe { &mut (*self.raw).borrow_state as *mut u8 };
        // SAFETY: read/write of the borrow byte on the single-threaded SVM,
        // after `check_borrow` confirmed a shared borrow is compatible.
        let state = unsafe { *state_ptr };
        let new_state = if state == NOT_BORROWED { 1 } else { state + 1 };
        if new_state == 0 || new_state == NOT_BORROWED {
            // See `try_borrow`: cap the shared count at 254.
            return Err(ProgramError::AccountBorrowFailed);
        }
        // SAFETY: as above; the new count was just validated.
        unsafe {
            *state_ptr = new_state;
        }
        Ok(state_ptr)
    }

    // ── Unchecked data access ────────────────────────────────────────

    /// Borrow account data without borrow tracking.
    ///
    /// # Safety
    ///
    /// The caller must ensure no mutable borrow is active.
    #[inline(always)]
    pub unsafe fn borrow_unchecked(&self) -> &[u8] {
        let data_ptr = self.data_ptr_unchecked();
        let len = self.data_len();
        // SAFETY: `data_ptr` is the start of this account's data region and
        // `len` its current length, both taken from the live header. The
        // caller guarantees no exclusive borrow is live.
        unsafe { core::slice::from_raw_parts(data_ptr, len) }
    }

    /// Mutably borrow account data without borrow tracking.
    ///
    /// # Safety
    ///
    /// The caller must ensure no other borrows (shared or exclusive) are active.
    //
    // `mut_from_ref` fires because this returns `&mut [u8]` from `&self`. That
    // is intentional: account data lives behind a raw pointer the SVM owns, so
    // the `AccountView` only models shared access to that region while exposing
    // interior mutability through the documented `unsafe` contract above
    // (Pinocchio uses the same shape). Aliasing is the caller's invariant, not
    // the borrow checker's, that is exactly what the `unsafe` marker conveys.
    #[allow(clippy::mut_from_ref)]
    #[inline(always)]
    pub unsafe fn borrow_unchecked_mut(&self) -> &mut [u8] {
        let data_ptr = self.data_ptr_unchecked();
        let len = self.data_len();
        // SAFETY: `data_ptr_unchecked()` and `data_len()` describe the exact
        // SVM-owned data region for this account, and the caller guarantees no
        // overlapping borrow is live for the returned lifetime.
        unsafe { core::slice::from_raw_parts_mut(data_ptr, len) }
    }

    // ── Checked data access ──────────────────────────────────────────

    /// Try to obtain a shared borrow of the account data.
    ///
    /// Returns `Err(AccountBorrowFailed)` if the data is exclusively borrowed.
    #[inline(always)]
    pub fn try_borrow(&self) -> Result<Ref<'_, [u8]>, ProgramError> {
        self.check_borrow()?;
        // SAFETY: `self.raw` is a valid `RuntimeAccount` for this account
        // (entrypoint invariant); `borrow_state` is its first byte. Taking a
        // `*mut u8` to it does not create an aliasing reference.
        let state_ptr = unsafe { &mut (*self.raw).borrow_state as *mut u8 };
        // SAFETY: `state_ptr` points at this account's borrow-state byte and is
        // only read after `check_borrow()` confirmed the borrow is compatible.
        let state = unsafe { *state_ptr };
        let new_state = if state == NOT_BORROWED { 1 } else { state + 1 };
        if new_state == 0 || new_state == NOT_BORROWED {
            // `0` would alias the exclusive-borrow sentinel; `NOT_BORROWED`
            // (0xFF) would silently reset tracking on the 255th concurrent
            // shared borrow, after which a mutable borrow could be granted
            // while shared refs are still live. Cap the count at 254.
            return Err(ProgramError::AccountBorrowFailed);
        }
        // SAFETY: single-threaded SVM execution; we hold the only path that
        // writes this byte and have just validated the new shared count.
        unsafe {
            *state_ptr = new_state;
        }
        // SAFETY: the shared count was incremented above, so no exclusive
        // borrow is outstanding; the returned `Ref` decrements it on drop.
        let data = unsafe { self.borrow_unchecked() };
        Ok(Ref::new(data, state_ptr))
    }

    /// Try to obtain an exclusive (mutable) borrow of the account data.
    ///
    /// Returns `Err(AccountBorrowFailed)` if the data is already borrowed.
    #[inline(always)]
    pub fn try_borrow_mut(&self) -> Result<RefMut<'_, [u8]>, ProgramError> {
        self.check_borrow_mut()?;
        // SAFETY: `self.raw` is a valid `RuntimeAccount`; `borrow_state` is its
        // first byte. The `*mut u8` does not create an aliasing reference.
        let state_ptr = unsafe { &mut (*self.raw).borrow_state as *mut u8 };
        // SAFETY: `check_borrow_mut()` confirmed the account was NOT_BORROWED,
        // so writing the exclusive sentinel (0) cannot stomp a live borrow.
        unsafe {
            *state_ptr = 0;
        } // Mark exclusive.
          // SAFETY: state is now exclusive, so no other borrow is live; the
          // returned `RefMut` restores NOT_BORROWED on drop.
        let data = unsafe { self.borrow_unchecked_mut() };
        Ok(RefMut::new(data, state_ptr))
    }

    /// Mutably borrow the account data when the caller has already verified
    /// `borrow_state == NOT_BORROWED` and taken no borrow since.
    ///
    /// Writes the exclusive sentinel (`0`) into `borrow_state` and returns a
    /// [`RefMut`] that restores `NOT_BORROWED` on drop, omitting a second
    /// read and compare of `borrow_state`.
    ///
    /// # Safety
    ///
    /// `(*self.raw).borrow_state` must currently equal `NOT_BORROWED` (`0xff`)
    /// and no live shared or mutable reference into this account's data may
    /// exist.
    #[inline(always)]
    pub unsafe fn borrow_mut_unborrowed(&self) -> RefMut<'_, [u8]> {
        // SAFETY: `self.raw` points to this view's live `RuntimeAccount`
        // header, whose leading byte is `borrow_state`; forming the raw
        // pointer creates no aliasing reference.
        let state_ptr = unsafe { &mut (*self.raw).borrow_state as *mut u8 };
        // SAFETY: By this function's contract `borrow_state` is `NOT_BORROWED`,
        // so storing the exclusive sentinel (`0`) overwrites no active borrow.
        unsafe {
            *state_ptr = 0;
        }
        // SAFETY: `borrow_state` now records an exclusive borrow and no other
        // reference into the account data is live; `RefMut` restores
        // `NOT_BORROWED` when dropped.
        let data = unsafe { self.borrow_unchecked_mut() };
        RefMut::new(data, state_ptr)
    }

    // ── Typed segment and raw access ───────────────────────────────

    /// Project a typed segment from account data with native borrow tracking.
    #[inline(always)]
    pub fn segment_ref<T: crate::pod::Pod>(
        &self,
        offset: u32,
        size: u32,
    ) -> Result<Ref<'_, T>, ProgramError> {
        let expected_size = core::mem::size_of::<T>() as u32;
        if size != expected_size {
            return Err(ProgramError::InvalidArgument);
        }

        let end = offset
            .checked_add(size)
            .ok_or(ProgramError::ArithmeticOverflow)?;
        if end as usize > self.data_len() {
            return Err(ProgramError::AccountDataTooSmall);
        }

        self.check_borrow()?;
        // SAFETY: Takes the address of the borrow-state byte inside the live
        // header and reads it. The pointer is used by this function and by
        // the guard that releases the borrow, nowhere else.
        let state_ptr = unsafe { &mut (*self.raw).borrow_state as *mut u8 };
        // SAFETY: `state_ptr` is the borrow-state byte of the live header.
        let state = unsafe { *state_ptr };
        let new_state = if state == NOT_BORROWED { 1 } else { state + 1 };
        if new_state == 0 || new_state == NOT_BORROWED {
            // See `try_borrow`: cap the shared count at 254 so it can never
            // wrap into the NOT_BORROWED sentinel.
            return Err(ProgramError::AccountBorrowFailed);
        }
        // SAFETY: Stores the shared count computed above in this account's
        // borrow-state byte; the count was checked not to wrap into a
        // sentinel.
        unsafe {
            *state_ptr = new_state;
        }

        // SAFETY: The bounds check above proved `offset + size <= data_len`,
        // so the pointer stays inside this account's data region. For the
        // reference: in bounds (checked above); `T: Pod` has alignment 1 and
        // accepts every bit pattern; the borrow recorded above keeps a
        // conflicting borrow from coexisting with the reference.
        let ptr = unsafe { self.data_ptr_unchecked().add(offset as usize) as *const T };
        // SAFETY: `ptr` is in bounds and the shared borrow was recorded above; `T: Pod`.
        Ok(Ref::new(unsafe { &*ptr }, state_ptr))
    }

    /// Acquire a shared segment borrow without size/bounds validation.
    ///
    /// # Safety
    ///
    /// The caller must have already verified:
    /// - `offset + size_of::<T>()` does not overflow
    /// - `offset + size_of::<T>() <= data_len()`
    /// - no exclusive borrow overlapping `[offset, offset + size_of::<T>())`
    ///   is live for the returned reference's lifetime (this method performs
    ///   no borrow tracking)
    #[inline(always)]
    pub unsafe fn segment_ref_unchecked<T: crate::pod::Pod>(
        &self,
        offset: u32,
    ) -> Result<Ref<'_, T>, ProgramError> {
        // SAFETY: The caller guarantees `offset + size_of::<T>() <= data_len`
        // and that no exclusive borrow of the range is live. `T: Pod` has
        // alignment 1 and accepts every bit pattern.
        let ptr = unsafe { self.data_ptr_unchecked().add(offset as usize) as *const T };
        // SAFETY: Bounds and aliasing are the caller's contract; `T: Pod`.
        Ok(Ref::new_external(unsafe { &*ptr }))
    }

    /// Project a mutable typed segment from account data with native borrow tracking.
    #[inline(always)]
    pub fn segment_mut<T: crate::pod::Pod>(
        &self,
        offset: u32,
        size: u32,
    ) -> Result<RefMut<'_, T>, ProgramError> {
        self.require_writable()?;

        let expected_size = core::mem::size_of::<T>() as u32;
        if size != expected_size {
            return Err(ProgramError::InvalidArgument);
        }

        let end = offset
            .checked_add(size)
            .ok_or(ProgramError::ArithmeticOverflow)?;
        if end as usize > self.data_len() {
            return Err(ProgramError::AccountDataTooSmall);
        }

        self.check_borrow_mut()?;
        // SAFETY: `check_borrow_mut` above proved no borrow is live. The
        // borrow-state byte of the live header is set to 0 (exclusive); the
        // pointer to it is kept only by the guard that restores it.
        let state_ptr = unsafe { &mut (*self.raw).borrow_state as *mut u8 };
        // SAFETY: `state_ptr` is the borrow-state byte of the live header.
        unsafe {
            *state_ptr = 0;
        }

        // SAFETY: The bounds check above proved `offset + size <= data_len`,
        // so the pointer stays inside this account's data region. For the
        // reference: in bounds (checked above); `T: Pod` has alignment 1 and
        // accepts every bit pattern; the borrow recorded above keeps a
        // conflicting borrow from coexisting with the reference.
        let ptr = unsafe { self.data_ptr_unchecked().add(offset as usize) as *mut T };
        // SAFETY: `ptr` is in bounds and the exclusive borrow was recorded above; `T: Pod`.
        Ok(RefMut::new(unsafe { &mut *ptr }, state_ptr))
    }

    /// Acquire an exclusive segment borrow without size/bounds/writable validation.
    ///
    /// # Safety
    ///
    /// The caller must have already verified:
    /// - The account is writable
    /// - `offset + size_of::<T>()` does not overflow
    /// - `offset + size_of::<T>() <= data_len()`
    /// - no other borrow (shared or exclusive) overlapping
    ///   `[offset, offset + size_of::<T>())` is live for the returned
    ///   reference's lifetime (this method performs no borrow tracking)
    #[inline(always)]
    pub unsafe fn segment_mut_unchecked<T: crate::pod::Pod>(
        &self,
        offset: u32,
    ) -> Result<RefMut<'_, T>, ProgramError> {
        // SAFETY: The caller guarantees the account is writable, `offset +
        // size_of::<T>() <= data_len`, and that no other borrow of the range
        // is live. `T: Pod` has alignment 1 and accepts every bit pattern.
        let ptr = unsafe { self.data_ptr_unchecked().add(offset as usize) as *mut T };
        // SAFETY: Bounds, writability, and aliasing are the caller's contract; `T: Pod`.
        Ok(RefMut::new_external(unsafe { &mut *ptr }))
    }

    /// Explicit raw typed read of the account buffer.
    #[inline(always)]
    ///
    /// # Safety
    ///
    /// Caller must uphold the invariants documented for this unsafe API before invoking it.
    pub unsafe fn raw_ref<T: crate::pod::Pod>(&self) -> Result<Ref<'_, T>, ProgramError> {
        self.segment_ref::<T>(0, core::mem::size_of::<T>() as u32)
    }

    /// Explicit raw typed write of the account buffer.
    #[inline(always)]
    ///
    /// # Safety
    ///
    /// Caller must uphold the invariants documented for this unsafe API before invoking it.
    pub unsafe fn raw_mut<T: crate::pod::Pod>(&self) -> Result<RefMut<'_, T>, ProgramError> {
        self.segment_mut::<T>(0, core::mem::size_of::<T>() as u32)
    }

    // ── Resize ───────────────────────────────────────────────────────

    /// Check every precondition of [`resize`](Self::resize) without changing
    /// the account: the account must be writable, no data borrow may be live,
    /// and `new_len` may exceed the entry-time length by at most
    /// [`MAX_PERMITTED_DATA_INCREASE`]. A no-op resize to the current length
    /// always passes.
    ///
    /// Callers that move lamports before resizing (rent top-ups) run this
    /// first so a refused resize cannot leave the transfer behind.
    #[inline(always)]
    pub fn check_resize(&self, new_len: usize) -> Result<(), ProgramError> {
        if new_len == self.data_len() {
            return Ok(());
        }
        self.require_writable()?;
        self.check_borrow_mut()?;
        // Solana caps account data at 10 MiB, independently of the
        // invocation's permitted increase over its original length.
        if new_len > 10 * 1024 * 1024
            || new_len.saturating_sub(self.original_data_len()) > MAX_PERMITTED_DATA_INCREASE
        {
            return Err(ProgramError::InvalidRealloc);
        }
        Ok(())
    }

    /// Resize the account data to `new_len` bytes, zeroing any newly
    /// exposed region.
    ///
    /// Returns `Err(InvalidRealloc)` if the new length exceeds the
    /// permitted increase from the original allocation.
    ///
    /// When the account grows, the bytes in `[old_len, new_len)` are
    /// zero-filled. When it shrinks, the bytes in `[new_len, old_len)` are
    /// zero-filled before the length drops: what a shrink cuts off is
    /// gone, as it is when the runtime applies a shrink made in a CPI, and
    /// no later growth in the same instruction can bring it back.
    /// Growth must write the new bytes before they can be read under direct
    /// account mapping. Updating the serialized length alone does not extend
    /// the runtime's readable memory region.
    #[inline(always)]
    pub fn resize(&self, new_len: usize) -> Result<(), ProgramError> {
        let old_len = self.data_len();
        if new_len == old_len {
            return Ok(());
        }

        self.check_resize(new_len)?;
        // SAFETY: `data_ptr_unchecked()` is the account data base; the loader
        // guarantees `[old_len, new_len)` is within the realloc-reserve
        // capacity once the `InvalidRealloc` bound above has passed, and
        // `[new_len, old_len)` is inside the data the account has now.
        // `check_resize` showed the account is writable and unborrowed.
        unsafe {
            if new_len > old_len {
                crate::mem::memset(self.data_ptr_unchecked().add(old_len), 0, new_len - old_len);
            } else {
                crate::mem::memset(self.data_ptr_unchecked().add(new_len), 0, old_len - new_len);
            }
            self.record_original_data_len();
            (*self.raw).data_len = new_len as u64;
        }
        Ok(())
    }

    /// Append bytes and grow the account in one initialized write.
    ///
    /// Unlike resize followed by a copy, the new region receives its final
    /// contents directly. The old region and its layout are unchanged.
    /// As with resize, the caller is responsible for funding rent and
    /// authorization to change this account.
    #[inline]
    pub fn append_data(&self, bytes: &[u8]) -> ProgramResult {
        if bytes.is_empty() {
            return Ok(());
        }
        let old_len = self.data_len();
        let new_len = old_len
            .checked_add(bytes.len())
            .ok_or(ProgramError::InvalidRealloc)?;
        self.check_resize(new_len)?;
        // SAFETY: check_resize established writable, unborrowed account
        // memory with enough loader growth reserve. The source is a live
        // slice; memmove handles overlap, and writes the whole new region
        // before any later read can observe the extended data length.
        unsafe {
            crate::mem::memmove(
                self.data_ptr_unchecked().add(old_len),
                bytes.as_ptr(),
                bytes.len(),
            );
            self.record_original_data_len();
            (*self.raw).data_len = new_len as u64;
        }
        Ok(())
    }

    /// Resize with the same checked, initialized semantics as [`resize`](Self::resize).
    ///
    /// Retained for callers using the former raw resize API. A length-only
    /// growth is not a valid safe operation on direct-mapped account memory:
    /// the first read can fault before a write extends the runtime region.
    #[inline(always)]
    pub fn resize_raw(&self, new_len: usize) -> Result<(), ProgramError> {
        self.resize(new_len)
    }

    /// Resize without bounds checking or zero-filling.
    ///
    /// # Safety
    ///
    /// The caller must guarantee that the account is writable, no data borrow
    /// is live, and
    /// `new_len.saturating_sub(original_data_len) <= MAX_PERMITTED_DATA_INCREASE`.
    /// Before any read, borrow or CPI exposes newly grown data, the caller
    /// must write the entire grown region, using accesses confined to that
    /// account. A length update alone does not materialize direct-mapped
    /// memory. Prefer [`resize`](Self::resize) unless initialization is
    /// explicitly controlled by the caller.
    #[inline(always)]
    pub unsafe fn resize_unchecked(&self, new_len: usize) {
        // SAFETY: `raw` points at a live `RuntimeAccount` for `'info`. One
        // header field is stored through the raw pointer; no reference to the
        // header exists to be invalidated, and a program runs on one thread.
        // The length's bound and the absence of live borrows are the caller's
        // contract.
        unsafe {
            self.record_original_data_len();
            (*self.raw).data_len = new_len as u64;
        }
    }

    // ── Close ────────────────────────────────────────────────────────

    /// Solana System Program address (all-zero pubkey).
    ///
    /// Closing an account transfers ownership back to the System
    /// Program, which is the canonical "no-owner" state on Solana.
    /// The byte value `[0u8; 32]` and `Address::default()` are
    /// equivalent, but using this named constant makes the intent
    /// explicit and avoids the ambiguous `Address::default()` spelling.
    pub const SYSTEM_PROGRAM_ID: Address = Address::new_from_array([0u8; 32]);

    /// Close the account: zero lamports and data, reassign owner to
    /// the System Program.
    ///
    /// Fails with `AccountBorrowFailed` if any data borrow (shared or
    /// exclusive) is outstanding: closing memsets the entire data region,
    /// which would mutate memory a live `Ref`/`RefMut` still points at.
    /// Use [`close_unchecked`](Self::close_unchecked) only when the caller
    /// can prove no borrow is live.
    ///
    /// # Caveat
    ///
    /// This low-level routine does **not** verify the caller has
    /// ownership or application authority to close the account. Writability
    /// and outstanding data borrows are checked locally. Solana's runtime
    /// also enforces account modification rules, but
    /// higher-level APIs (e.g. `hopper_runtime::AccountView::close_to`)
    /// should pre-check those rules. See `account.rs::close_to` for
    /// the safe wrapper.
    #[inline(always)]
    pub fn close(&self) -> ProgramResult {
        // Zeroing the data region below would mutate bytes a live borrow
        // still references; refuse rather than invalidate it.
        self.require_writable()?;
        self.check_borrow_mut()?;
        self.set_lamports(0);
        // SAFETY: no data borrow is outstanding (checked above); `data_ptr_unchecked`
        // and `data_len` describe this account's SVM-owned data region.
        unsafe {
            let len = self.data_len();
            if len > 0 {
                // Use the SVM's JIT-compiled memset for optimal CU cost.
                crate::mem::memset(self.data_ptr_unchecked(), 0, len);
            }
            self.record_original_data_len();
            (*self.raw).data_len = 0;
            (*self.raw).owner = Self::SYSTEM_PROGRAM_ID;
        }
        Ok(())
    }

    /// Close without borrow checks.
    ///
    /// # Safety
    ///
    /// The caller must ensure no active borrows exist.
    #[inline(always)]
    pub unsafe fn close_unchecked(&self) {
        // SAFETY: `raw` points at a live `RuntimeAccount` for `'info`. One
        // header field is stored through the raw pointer; no reference to the
        // header exists to be invalidated, and a program runs on one thread.
        // The absence of live borrows is the caller's contract.
        unsafe {
            (*self.raw).lamports = 0;
            self.record_original_data_len();
            (*self.raw).data_len = 0;
            (*self.raw).owner = Self::SYSTEM_PROGRAM_ID;
        }
    }

    // ── Raw pointers ─────────────────────────────────────────────────

    /// The first four header bytes as one word: `borrow_state` in bits
    /// 0..8, `is_signer` in 8..16, `is_writable` in 16..24, `executable`
    /// in 24..32. One load answers "not borrowed, signer, writable" in a
    /// single mask and compare.
    #[inline(always)]
    pub fn header_word(&self) -> u32 {
        // SAFETY: `raw` points at a valid `RuntimeAccount`, a `repr(C)`
        // struct whose first four fields are `u8`s at offsets 0 to 3, so
        // the four bytes read are initialized and inside the header. The
        // read is unaligned by construction and copies the bytes out; no
        // reference to them is formed.
        u32::from_le(unsafe { core::ptr::read_unaligned(self.raw as *const u32) })
    }

    /// Raw pointer to the `RuntimeAccount` header.
    #[inline(always)]
    pub const fn account_ptr(&self) -> *const RuntimeAccount {
        self.raw as *const RuntimeAccount
    }

    /// Raw pointer to the first byte of account data.
    ///
    /// The data starts immediately after the 88-byte `RuntimeAccount` header.
    /// This is an expert-only substrate escape hatch: constructing the pointer
    /// is safe, but dereferencing it is unsafe and bypasses Hopper Native's
    /// borrow-state checks, segment registry, and writable checks. Normal code
    /// should use `try_borrow`, `try_borrow_mut`, `segment_ref`, or
    /// `segment_mut`. Framework code should route user-facing raw access
    /// through the documented unsafe runtime APIs (`Context::as_mut_ptr` /
    /// `Context::as_ptr`) instead of exposing this method directly.
    #[doc(hidden)]
    #[inline(always)]
    pub fn data_ptr_unchecked(&self) -> *mut u8 {
        // SAFETY: Adding the struct size to the base pointer yields the
        // first data byte. The runtime guarantees this memory is valid.
        unsafe { (self.raw as *mut u8).add(core::mem::size_of::<RuntimeAccount>()) }
    }

    // ── Hopper Innovations ───────────────────────────────────────────

    /// Validate that this account is a signer, returning a typed error.
    #[inline(always)]
    pub fn require_signer(&self) -> ProgramResult {
        if self.is_signer() {
            Ok(())
        } else {
            Err(ProgramError::MissingRequiredSignature)
        }
    }

    /// Validate that this account is writable.
    #[inline(always)]
    pub fn require_writable(&self) -> ProgramResult {
        if self.is_writable() {
            Ok(())
        } else {
            Err(ProgramError::Immutable)
        }
    }

    /// Validate that this account is owned by the given program.
    #[inline(always)]
    pub fn require_owned_by(&self, program: &Address) -> ProgramResult {
        if self.owned_by(program) {
            Ok(())
        } else {
            Err(ProgramError::IncorrectProgramId)
        }
    }

    /// Validate signer + writable (common "payer" pattern).
    #[inline(always)]
    pub fn require_payer(&self) -> ProgramResult {
        self.require_signer()?;
        self.require_writable()
    }

    /// Read the Hopper account discriminator (first byte of data).
    ///
    /// Returns 0 if the account has no data, or while its data is
    /// exclusively borrowed: the holder of that borrow may be writing the
    /// byte, so it is not read underneath them. Zero is never a valid
    /// discriminator, so every check against an expected value fails
    /// closed.
    #[inline(always)]
    pub fn disc(&self) -> u8 {
        if self.data_len() == 0 || self.is_borrowed_mut() {
            return 0;
        }
        // SAFETY: the data region holds at least one byte and no exclusive
        // borrow is live (both checked above). The byte is copied out.
        unsafe { *self.data_ptr_unchecked() }
    }

    /// The discriminator, read without consulting the borrow state.
    ///
    /// # Safety
    ///
    /// The account must hold at least one byte of data, and the caller
    /// must be the holder of any exclusive borrow that is live.
    #[inline(always)]
    pub(crate) unsafe fn disc_unchecked(&self) -> u8 {
        // SAFETY: the caller guarantees one readable byte and that no one
        // else holds an exclusive borrow of it.
        unsafe { *self.data_ptr_unchecked() }
    }

    /// Read the Hopper account version (second byte of data).
    ///
    /// Returns 0 if the account has fewer than 2 bytes, or while its data
    /// is exclusively borrowed (see [`disc`](Self::disc)).
    #[inline(always)]
    pub fn version(&self) -> u8 {
        if self.data_len() < 2 || self.is_borrowed_mut() {
            return 0;
        }
        // SAFETY: the data region holds at least two bytes and no
        // exclusive borrow is live (both checked above). The byte is
        // copied out.
        unsafe { *self.data_ptr_unchecked().add(1) }
    }

    /// Read the 8-byte layout_id from the Hopper account header
    /// (bytes 4..12 of account data, per the canonical header format).
    ///
    /// Returns `None` if the account has fewer than 12 bytes, or while its
    /// data is exclusively borrowed.
    ///
    /// The eight bytes are returned by value. A reference into the data
    /// region would have to be tracked as a borrow to stay valid across a
    /// later `try_borrow_mut`; a copy needs no tracking.
    #[inline(always)]
    pub fn layout_id(&self) -> Option<[u8; 8]> {
        if self.data_len() < 12 || self.is_borrowed_mut() {
            return None;
        }
        // SAFETY: bytes 4..12 lie inside the data region and no exclusive
        // borrow is live (both checked above). The bytes are copied out,
        // unaligned; no reference into the account is formed.
        Some(unsafe {
            core::ptr::read_unaligned(self.data_ptr_unchecked().add(4) as *const [u8; 8])
        })
    }

    /// Verify that this account has the given discriminator.
    #[inline(always)]
    pub fn require_disc(&self, expected: u8) -> ProgramResult {
        if self.disc() == expected {
            Ok(())
        } else {
            Err(ProgramError::InvalidAccountData)
        }
    }

    // -- Chainable validation ---------------
    //
    // Return `Result<&Self>` so callers can chain:
    //
    //   account
    //       .check_signer()?
    //       .check_writable()?
    //       .check_owned_by(&MY_PROGRAM_ID)?;
    //
    // Validated once, used everywhere. This pattern exists in Steel but
    // not in pinocchio, Anchor, or Quasar.

    /// Chainable signer check.
    #[inline(always)]
    pub fn check_signer(&self) -> Result<&Self, ProgramError> {
        if self.is_signer() {
            Ok(self)
        } else {
            Err(ProgramError::MissingRequiredSignature)
        }
    }

    /// Chainable writable check.
    #[inline(always)]
    pub fn check_writable(&self) -> Result<&Self, ProgramError> {
        if self.is_writable() {
            Ok(self)
        } else {
            Err(ProgramError::Immutable)
        }
    }

    /// Chainable ownership check.
    #[inline(always)]
    pub fn check_owned_by(&self, program: &Address) -> Result<&Self, ProgramError> {
        if self.owned_by(program) {
            Ok(self)
        } else {
            Err(ProgramError::IncorrectProgramId)
        }
    }

    /// Chainable discriminator check.
    #[inline(always)]
    pub fn check_disc(&self, expected: u8) -> Result<&Self, ProgramError> {
        if self.disc() == expected {
            Ok(self)
        } else {
            Err(ProgramError::InvalidAccountData)
        }
    }

    /// Chainable non-empty data check.
    #[inline(always)]
    pub fn check_has_data(&self) -> Result<&Self, ProgramError> {
        if !self.is_data_empty() {
            Ok(self)
        } else {
            Err(ProgramError::AccountDataTooSmall)
        }
    }

    /// Chainable executable check.
    #[inline(always)]
    pub fn check_executable(&self) -> Result<&Self, ProgramError> {
        if self.executable() {
            Ok(self)
        } else {
            Err(ProgramError::InvalidArgument)
        }
    }

    /// Chainable address check.
    #[inline(always)]
    pub fn check_address(&self, expected: &Address) -> Result<&Self, ProgramError> {
        if address_eq(self.address(), expected) {
            Ok(self)
        } else {
            Err(ProgramError::InvalidArgument)
        }
    }

    /// Chainable minimum data length check.
    #[inline(always)]
    pub fn check_data_len(&self, min_len: usize) -> Result<&Self, ProgramError> {
        if self.data_len() >= min_len {
            Ok(self)
        } else {
            Err(ProgramError::AccountDataTooSmall)
        }
    }

    // -- Safe owner access ---------------------------------------------

    /// Read the owner address as a copy (32-byte value).
    ///
    /// Unlike `owner()` (which is unsafe due to reference invalidation
    /// if `assign()` is called), this returns a copy that is always safe.
    /// Costs 32 bytes of stack space but eliminates aliasing hazards.
    #[inline(always)]
    pub fn read_owner(&self) -> Address {
        // SAFETY: `raw` points at a live `RuntimeAccount` for `'info`: the
        // contract of `new_unchecked`, which the entrypoint parsers
        // establish. The field is copied out; no reference to the header is
        // formed.
        unsafe { (*self.raw).owner.clone() }
    }

    // -- Packed flags --------------------------------------------------

    /// Read the first 4 bytes of the account header as a single u32.
    ///
    /// Layout (little-endian): `[borrow_state, is_signer, is_writable, executable]`
    ///
    /// This is the fastest way to extract multiple account properties at once
    ///, a single aligned u32 read instead of 3-4 separate byte loads.
    #[inline(always)]
    fn header_u32(&self) -> u32 {
        // SAFETY: RuntimeAccount is #[repr(C)] with first 4 bytes as
        // u8 fields; read_unaligned imposes no alignment requirement.
        unsafe { core::ptr::read_unaligned(self.raw as *const u32) }
    }

    /// Pack the account's boolean flags into a single byte for fast
    /// comparison.
    ///
    /// Bit layout:
    /// - bit 0: is_signer
    /// - bit 1: is_writable
    /// - bit 2: executable
    /// - bit 3: has data (data_len > 0)
    ///
    /// Use with `expect_flags()` for single-instruction multi-check:
    ///
    /// ```ignore
    /// // Require: signer + writable + has data
    /// account.expect_flags(0b1011)?;
    /// ```
    #[inline(always)]
    pub fn flags(&self) -> u8 {
        // Single u32 read extracts [borrow_state, is_signer, is_writable, executable].
        // On little-endian: is_signer = bits 8-15, is_writable = bits 16-23, executable = bits 24-31.
        let h = self.header_u32();
        let mut f: u8 = 0;
        if h & 0x0000_FF00 != 0 {
            f |= 0b0001;
        } // is_signer
        if h & 0x00FF_0000 != 0 {
            f |= 0b0010;
        } // is_writable
        if h & 0xFF00_0000 != 0 {
            f |= 0b0100;
        } // executable
        if !self.is_data_empty() {
            f |= 0b1000;
        }
        f
    }

    /// Check that the account's flags contain all the required bits.
    ///
    /// `required` is a bitmask of flags that must be set. See `flags()`.
    #[inline(always)]
    pub fn expect_flags(&self, required: u8) -> ProgramResult {
        if self.flags() & required == required {
            Ok(())
        } else {
            Err(ProgramError::InvalidArgument)
        }
    }

    /// Fast fused signer/writable predicate over the packed header word.
    ///
    /// Answers "are the requested signer/writable bytes both set" with a
    /// single 4-byte header read and one masked compare
    /// (`(header_u32 & mask) == expected`), never touching `data_len`, unlike
    /// [`flags`](Self::flags), which also folds in the has-data bit via
    /// `is_data_empty()`. `need_signer`/`need_writable` are compile-time
    /// literals at every call site and this is `#[inline(always)]`, so `mask`
    /// and `expected` fold to constants and the whole check is one `and` plus
    /// one `cmp`.
    ///
    /// Behaviourally identical to today's `flags()`-based signer/writable
    /// gate: the loader serializes `is_signer`/`is_writable` as exactly `0` or
    /// `1`, so for those bytes "equals the expected `1` pattern" and
    /// "byte non-zero" coincide. Callers that need the precise per-condition
    /// error must fall back to `require_signer`/`require_writable` on a `false`
    /// return (see `hopper_runtime::AccountView::expect_signer_writable`).
    #[inline(always)]
    pub fn is_signer_writable(&self, need_signer: bool, need_writable: bool) -> bool {
        let h = self.header_u32();
        let mut mask: u32 = 0;
        let mut expected: u32 = 0;
        if need_signer {
            // is_signer occupies bits 8..16 (little-endian byte 1).
            mask |= 0x0000_FF00;
            expected |= 0x0000_0100;
        }
        if need_writable {
            // is_writable occupies bits 16..24 (little-endian byte 2).
            mask |= 0x00FF_0000;
            expected |= 0x0001_0000;
        }
        (h & mask) == expected
    }

    /// Require both adjacent loader permission bytes, preserving signer-first
    /// refusal and the nonzero interpretation of noncanonical permission bytes.
    #[inline(always)]
    pub fn require_signer_and_writable(&self) -> ProgramResult {
        // SAFETY: the runtime header begins with borrow, signer and writable
        // bytes. Reading the latter two needs no alignment or header reference.
        let pair = u16::from_le(unsafe {
            core::ptr::read_unaligned(self.raw.cast::<u8>().add(1).cast::<u16>())
        });
        if pair == 0x0101 {
            return Ok(());
        }
        if pair as u8 == 0 {
            return Err(ProgramError::MissingRequiredSignature);
        }
        if pair < 0x0100 {
            return Err(ProgramError::Immutable);
        }
        Ok(())
    }

    /// Whether the account is writable and nothing borrows its data, as one
    /// masked compare of the packed header word.
    ///
    /// The borrow state is the word's low byte and reads [`NOT_BORROWED`]
    /// when no borrow is active. The writable flag is its third byte, which
    /// the loader writes as exactly `0` or `1`. A caller about to take an
    /// exclusive borrow needs both, and this answers both with the one read
    /// [`is_signer_writable`](Self::is_signer_writable) makes for the flag
    /// alone. On `false` the caller tests each condition by itself to pick
    /// the error (see `hopper_runtime::AccountView::check_writable_unborrowed`).
    #[inline(always)]
    pub fn is_writable_unborrowed(&self) -> bool {
        (self.header_u32() & 0x00FF_00FF) == (0x0001_0000 | NOT_BORROWED as u32)
    }

    /// Check the exclusive-borrow prerequisites from the loader's packed word.
    /// A zero write flag takes precedence over an outstanding borrow.
    #[inline(always)]
    pub fn require_writable_unborrowed(&self) -> ProgramResult {
        let flags = u32::from_le(self.header_u32()) & 0x00FF_00FF;
        if flags == (0x0001_0000 | NOT_BORROWED as u32) {
            Ok(())
        } else if flags < 0x0001_0000 {
            Err(ProgramError::Immutable)
        } else {
            Err(ProgramError::AccountBorrowFailed)
        }
    }
}

impl<'info> core::fmt::Debug for AccountView<'info> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("AccountView")
            .field("address", self.address())
            .field("lamports", &self.lamports())
            .field("data_len", &self.data_len())
            .field("is_signer", &self.is_signer())
            .field("is_writable", &self.is_writable())
            .finish()
    }
}

// ── RemainingAccounts ────────────────────────────────────────────────

/// Iterator over remaining (unstructured) accounts after the known ones.
pub struct RemainingAccounts<'a> {
    accounts: &'a [AccountView<'a>],
    cursor: usize,
}

impl<'a> RemainingAccounts<'a> {
    /// Create from a slice of the remaining accounts.
    #[inline(always)]
    pub fn new(accounts: &'a [AccountView<'a>]) -> Self {
        Self {
            accounts,
            cursor: 0,
        }
    }

    /// Number of accounts remaining.
    #[inline(always)]
    pub fn remaining(&self) -> usize {
        self.accounts.len() - self.cursor
    }

    /// Take the next account, or return `NotEnoughAccountKeys`.
    ///
    /// This is a fallible cursor advance, not an `Iterator::next`: it yields a
    /// `Result` so a missing account is a program error rather than a silent
    /// `None`, which is the wrong shape for the `Iterator` trait.
    #[allow(clippy::should_implement_trait)]
    #[inline(always)]
    pub fn next(&mut self) -> Result<&'a AccountView<'a>, ProgramError> {
        if self.cursor >= self.accounts.len() {
            return Err(ProgramError::NotEnoughAccountKeys);
        }
        let account = &self.accounts[self.cursor];
        self.cursor += 1;
        Ok(account)
    }

    /// Take the next account that is a signer.
    #[inline(always)]
    pub fn next_signer(&mut self) -> Result<&'a AccountView<'a>, ProgramError> {
        let account = self.next()?;
        account.require_signer()?;
        Ok(account)
    }

    /// Take the next account that is writable.
    #[inline(always)]
    pub fn next_writable(&mut self) -> Result<&'a AccountView<'a>, ProgramError> {
        let account = self.next()?;
        account.require_writable()?;
        Ok(account)
    }

    /// Take the next account owned by the given program.
    #[inline(always)]
    pub fn next_owned_by(
        &mut self,
        program: &Address,
    ) -> Result<&'a AccountView<'a>, ProgramError> {
        let account = self.next()?;
        account.require_owned_by(program)?;
        Ok(account)
    }
}
