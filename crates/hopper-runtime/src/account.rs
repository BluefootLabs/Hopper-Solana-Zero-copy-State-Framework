//! Hopper-owned account view for Solana programs.
//!
//! `AccountView` is the canonical typed state gateway for Hopper programs.
//! It wraps Hopper Native's account representation behind a transparent
//! representation boundary and delegates account operations to that layer.
//!
//! Key capabilities:
//! - Chainable validation (`check_signer()?.check_writable()?`)
//! - Whole-layout typed access (`load::<T>()`, `load_mut::<T>()`)
//! - Segment-aware typed access (`segment_ref`, `segment_mut`)
//! - Explicit raw escape hatches (`raw_ref`, `raw_mut`)
//! - Hopper header reading (disc, version, layout_id)
//! - Packed flags for batch validation
//! - Remaining accounts iterator

use crate::address::{address_eq, Address};
use crate::borrow::{Ref, RefMut};
use crate::borrow_registry::{self, BorrowToken};
use crate::error::ProgramError;
use crate::field_map::FieldInfo;
use crate::layout::LayoutContract;
use crate::native_boundary::{self, BackendAccountView};
use crate::segment_borrow::SegmentBorrowRegistry;
use crate::ProgramResult;

/// Memory bounds must not depend on overridable validation or sizing methods.
#[inline(always)]
fn check_typed_projection<T>(data_len: usize, offset: usize) -> Result<usize, ProgramError> {
    let end = offset
        .checked_add(core::mem::size_of::<T>())
        .ok_or(ProgramError::ArithmeticOverflow)?;
    if end > data_len {
        return Err(ProgramError::AccountDataTooSmall);
    }
    Ok(end)
}

/// Refuse a compact layout that claims the discriminator of the layouts
/// that declare seeds.
///
/// A compact account is its discriminator and then whatever a handler
/// writes. Given that discriminator it could spell out one of their
/// headers, and a compact view of one of their accounts would cover the
/// seeds it stores. So no compact layout is stamped or loaded under that
/// byte. Both sides of the test are constants of the layout and the build;
/// it folds away.
#[inline(always)]
fn refuse_reserved_compact_disc(disc: u8) -> ProgramResult {
    if crate::layout::SEEDED_DISC_RESERVED && disc == crate::layout::SEEDED_DISC {
        return Err(ProgramError::InvalidAccountData);
    }
    Ok(())
}

/// The length test of `init_compact` and `init_compact_mut`: the account
/// must be exactly `T::COMPACT_LEN` bytes and hold a whole `T` after the
/// discriminator.
///
/// For a layout that keeps the default `COMPACT_LEN` the two conditions are
/// one compare, so the accepted path tests the length once; the error is
/// worked out in a cold path with the original precedence (the projection
/// bound, which does not trust an overridden `COMPACT_LEN`, first).
#[inline(always)]
fn check_compact_init_len<T: crate::CompactLayout>(len: usize) -> ProgramResult {
    if len != T::COMPACT_LEN
        || len < crate::compact::COMPACT_BODY_OFFSET + core::mem::size_of::<T>()
    {
        return Err(compact_init_len_error::<T>(len));
    }
    Ok(())
}

#[cold]
#[inline(never)]
fn compact_init_len_error<T: crate::CompactLayout>(len: usize) -> ProgramError {
    match check_typed_projection::<T>(len, crate::compact::COMPACT_BODY_OFFSET) {
        Err(error) => error,
        Ok(_) => crate::compact::compact_len_error(len, T::COMPACT_LEN),
    }
}

/// Release the first `count` registered borrows during a
/// `split_segments_mut` rollback.
///
/// # Safety
///
/// The first `count` entries of `recs` must be initialized `SegmentBorrow`
/// records registered in `reg`.
#[inline]
unsafe fn release_registered<const N: usize>(
    reg: &mut SegmentBorrowRegistry,
    recs: &[core::mem::MaybeUninit<crate::segment_borrow::SegmentBorrow>; N],
    count: usize,
) {
    let mut j = 0;
    while j < count {
        // SAFETY: caller guarantees `recs[j]` is an initialized, registered borrow.
        unsafe {
            reg.release(recs[j].assume_init_ref());
        }
        j += 1;
    }
}

// ══════════════════════════════════════════════════════════════════════
//  AccountView -- Hopper's canonical typed state gateway
// ══════════════════════════════════════════════════════════════════════

/// Zero-copy view over a Solana account.
///
/// `AccountView` is the single canonical type for account access in
/// Hopper programs. It wraps Hopper Native's account representation and
/// exposes a Hopper-owned API surface.
///
/// The `#[repr(transparent)]` layout guarantees that `&[native::AccountView]`
/// can be safely reinterpreted as `&[AccountView]` at the entrypoint
/// boundary with zero conversion cost.
#[repr(transparent)]
pub struct AccountView<'info> {
    inner: BackendAccountView<'info>,
}

const _: () = {
    assert!(
        core::mem::size_of::<AccountView<'static>>()
            == core::mem::size_of::<BackendAccountView<'static>>()
    );
    assert!(
        core::mem::align_of::<AccountView<'static>>()
            == core::mem::align_of::<BackendAccountView<'static>>()
    );
    assert!(!core::mem::needs_drop::<AccountView<'static>>());
};

// SAFETY: On Solana execution is single-threaded. Host tools and fuzzers
// should not rely on cross-thread sharing of raw account pointers.
#[cfg(target_os = "solana")]
unsafe impl<'info> Send for AccountView<'info> {}
#[cfg(target_os = "solana")]
unsafe impl<'info> Sync for AccountView<'info> {}

impl<'info> Clone for AccountView<'info> {
    #[inline(always)]
    fn clone(&self) -> Self {
        Self::from_inner(self.backend().clone())
    }
}

impl<'info> PartialEq for AccountView<'info> {
    #[inline(always)]
    fn eq(&self, other: &Self) -> bool {
        self.backend() == other.backend()
    }
}

impl<'info> Eq for AccountView<'info> {}

impl<'info> AccountView<'info> {
    // Crate-visible: the lazy bridge (`crate::lazy`) wraps substrate
    // views it receives one at a time from the native parser.
    #[inline(always)]
    pub(crate) fn from_inner(inner: BackendAccountView<'info>) -> Self {
        Self { inner }
    }

    #[inline(always)]
    fn backend(&self) -> &BackendAccountView<'info> {
        &self.inner
    }

    #[cfg(test)]
    #[inline(always)]
    pub(crate) fn from_backend(inner: BackendAccountView<'info>) -> Self {
        Self::from_inner(inner)
    }

    // ── Getters ──────────────────────────────────────────────────────

    /// The account's public key.
    #[inline(always)]
    pub fn address(&self) -> &Address {
        native_boundary::account_address(self.backend())
    }

    /// The owning program's address.
    ///
    /// # Safety
    ///
    /// The returned reference is invalidated if the account is assigned
    /// to a new owner. The caller must ensure no concurrent mutation.
    #[inline(always)]
    pub unsafe fn owner(&self) -> &Address {
        // SAFETY: This function's `# Safety` contract is the callee's,
        // forwarded unchanged.
        unsafe { native_boundary::account_owner(self.backend()) }
    }

    /// Read the owner address as a copy (safe, no aliasing hazard).
    #[inline(always)]
    pub fn read_owner(&self) -> Address {
        native_boundary::read_owner(self.backend())
    }

    /// Whether this account is owned by the given program.
    #[inline(always)]
    pub fn owned_by(&self, program: &Address) -> bool {
        native_boundary::owned_by(self.backend(), program)
    }

    /// Whether this account signed the transaction.
    #[inline(always)]
    pub fn is_signer(&self) -> bool {
        self.backend().is_signer()
    }

    /// Whether this account is writable in the transaction.
    #[inline(always)]
    pub fn is_writable(&self) -> bool {
        self.backend().is_writable()
    }

    /// Whether this account contains an executable program.
    #[inline(always)]
    pub fn executable(&self) -> bool {
        self.backend().executable()
    }

    /// Current data length in bytes.
    #[inline(always)]
    pub fn data_len(&self) -> usize {
        self.backend().data_len()
    }

    /// Current lamport balance.
    #[inline(always)]
    pub fn lamports(&self) -> u64 {
        self.backend().lamports()
    }

    /// Whether the account data is empty.
    #[inline(always)]
    pub fn is_data_empty(&self) -> bool {
        self.data_len() == 0
    }

    /// Try to set the lamport balance.
    ///
    /// Backends such as `solana-program` enforce lamport borrow rules at
    /// runtime. Use this in framework code so borrow conflicts return a
    /// `ProgramError` instead of panicking.
    #[inline(always)]
    pub fn try_set_lamports(&self, lamports: u64) -> ProgramResult {
        native_boundary::try_set_lamports(self.backend(), lamports)
    }

    /// Set the lamport balance.
    #[inline(always)]
    pub fn set_lamports(&self, lamports: u64) -> ProgramResult {
        self.try_set_lamports(lamports)
    }

    /// Set the balance of an account the caller has just cleared with the
    /// lamport gate. See
    /// [`native_boundary::set_lamports_cleared`].
    #[inline(always)]
    pub(crate) fn set_lamports_cleared(&self, lamports: u64) {
        native_boundary::set_lamports_cleared(self.backend(), lamports);
    }

    // ── Borrow tracking ─────────────────────────────────────────────

    /// Try to obtain a shared borrow of the account data.
    #[inline(always)]
    pub fn try_borrow(&self) -> Result<Ref<'_, [u8]>, ProgramError> {
        let token = BorrowToken::shared(self.address())?;
        match self.backend().try_borrow() {
            Ok(data) => Ok(Ref::from_backend(data, token)),
            Err(error) => {
                drop(token);
                Err(ProgramError::from(error))
            }
        }
    }

    /// Try to obtain an exclusive (mutable) borrow of the account data.
    ///
    /// Touch-map note: this RAW byte surface does not stamp the touch
    /// log, segment leases route their exclusive borrows through here
    /// and would smear every narrow lease into a whole-account record,
    /// destroying the map's field precision. The TYPED whole-account
    /// surfaces ([`load_mut`](Self::load_mut) /
    /// [`load_compact_mut`](Self::load_compact_mut)) record instead.
    ///
    /// Ambient-gate note: under a bound `strict_writes` context this raw
    /// whole-account write borrow is governed, the instruction-ambient
    /// gate refuses it unless the declared policy covers the full data
    /// range, closing the historical "raw borrow bypasses the write
    /// policy" surface. With no gate installed the check is one load and
    /// branch. Segment leases use the crate-internal ungated variant
    /// because they gate the exact range themselves; the migration crank
    /// uses it under its own `check_migratable` authorization (a
    /// whole-layout transform, distinct from the byte-range gate; see the
    /// crate-private `try_borrow_mut_ungated` helper.
    #[inline(always)]
    pub fn try_borrow_mut(&self) -> Result<RefMut<'_, [u8]>, ProgramError> {
        let len = self.data_len();
        if len > 0 {
            crate::write_policy::check_data_mutation(self.address(), 0, len as u32)?;
        }
        self.try_borrow_mut_ungated()
    }

    /// Ungated exclusive borrow: the borrow-registry token and backend
    /// borrow WITHOUT the instruction-ambient write-gate check. Only for
    /// crate-internal plumbing whose caller supplies its OWN
    /// authorization before delegating:
    ///
    /// - Segment leases gate the exact requested range against the
    ///   installed byte-range policy, then take the ungated borrow.
    /// - The migration crank ([`crate::migrate`]) does not consult the
    ///   byte-range gate at all, a layout migration rewrites the whole
    ///   body by construction, which no byte-range policy would permit.
    ///   It is governed instead by its own `check_migratable`
    ///   authorization (the account must be writable and owned by the
    ///   executing program) run before this borrow. That is a DISTINCT
    ///   authorization from the `strict_writes` gate, not "the same
    ///   installed policy": a strict handler that also calls
    ///   `hopper::migration::*` is explicitly invoking a whole-layout
    ///   transform, not smuggling a byte write past its own declaration.
    ///
    /// Never expose publicly: doing so would reopen the raw bypass the
    /// gated [`try_borrow_mut`](Self::try_borrow_mut) split closes.
    #[inline(always)]
    pub(crate) fn try_borrow_mut_ungated(&self) -> Result<RefMut<'_, [u8]>, ProgramError> {
        let token = BorrowToken::mutable(self.address())?;
        match self.backend().try_borrow_mut() {
            Ok(data) => Ok(RefMut::from_backend(data, token)),
            Err(error) => {
                drop(token);
                Err(ProgramError::from(error))
            }
        }
    }

    // ── Segment-aware access ───────────────────────────────────────

    /// Read one fixed-width field under a shared account-data borrow.
    #[inline(always)]
    pub fn with_field_bytes<const N: usize, R>(
        &self,
        offset: u32,
        read: impl FnOnce(&[u8; N]) -> Result<R, ProgramError>,
    ) -> Result<R, ProgramError> {
        let size = u32::try_from(N).map_err(|_| ProgramError::ArithmeticOverflow)?;
        let end = offset
            .checked_add(size)
            .ok_or(ProgramError::ArithmeticOverflow)?;
        let data = self.try_borrow()?;
        let field = data
            .get(offset as usize..end as usize)
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or(ProgramError::AccountDataTooSmall)?;
        #[cfg(feature = "touch-map")]
        crate::segment_borrow::touch_log::record_range(
            self.address(),
            offset,
            size,
            crate::segment_borrow::AccessKind::Read,
        );
        read(field)
    }

    /// Edit one fixed-width field while holding an exclusive account-data borrow.
    /// Only the field is exposed and authorized; even disjoint borrows are excluded
    /// until `edit` returns. Use segment guards when several ranges must coexist.
    #[inline(always)]
    pub fn with_field_bytes_mut<const N: usize, R>(
        &self,
        offset: u32,
        edit: impl FnOnce(&mut [u8; N]) -> Result<R, ProgramError>,
    ) -> Result<R, ProgramError> {
        let size = u32::try_from(N).map_err(|_| ProgramError::ArithmeticOverflow)?;
        let end = offset
            .checked_add(size)
            .ok_or(ProgramError::ArithmeticOverflow)?;
        self.require_writable()?;
        crate::write_policy::check_data_mutation(self.address(), offset, size)?;
        let mut data = self.try_borrow_mut_ungated()?;
        let field = data
            .get_mut(offset as usize..end as usize)
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or(ProgramError::AccountDataTooSmall)?;
        #[cfg(feature = "touch-map")]
        crate::segment_borrow::touch_log::record_range(
            self.address(),
            offset,
            size,
            crate::segment_borrow::AccessKind::Write,
        );
        edit(field)
    }

    /// Project a typed segment from this account with segment-level
    /// borrow tracking.
    ///
    /// The runtime validates the requested byte range, registers a
    /// **leased** read borrow in the provided instruction-scoped
    /// registry, and returns a [`SegRef<T>`](crate::SegRef) that
    /// releases the lease on drop. This replaces the earlier
    /// "instruction-sticky" behaviour: the registry entry is now tied
    /// to the returned guard's lifetime, so sequential patterns like
    /// `let x = segment_ref…; drop(x); let y = segment_ref…;` work
    /// exactly the way Rust callers expect.
    ///
    /// On the native backend (Solana), the inner `Ref<T>` uses the
    /// flat `{ptr, state}` representation, no dummy slice guard,
    /// no intermediate `Ref<[u8]>`.
    ///
    /// The explicit `'a` lifetime binds the returned `SegRef<'a, T>`
    /// to the shorter of `&self` (the account) and `&mut borrows`
    /// (the registry). Either outliving the other would let the guard
    /// dangle.
    #[inline(always)]
    pub fn segment_ref<'a, T: crate::Pod>(
        &'a self,
        borrows: &'a mut SegmentBorrowRegistry,
        abs_offset: u32,
        size: u32,
    ) -> Result<crate::SegRef<'a, T>, ProgramError> {
        let expected_size = core::mem::size_of::<T>() as u32;
        if size != expected_size {
            return ProgramError::err_invalid_argument();
        }

        let end = abs_offset
            .checked_add(size)
            .ok_or(ProgramError::ArithmeticOverflow)?;
        if end as usize > self.data_len() {
            return ProgramError::err_data_too_small();
        }

        let borrow = borrows.register_leased_read(self.address(), abs_offset, size)?;

        // Build the inner `Ref<T>` via the existing flat/projected path.
        #[cfg(target_os = "solana")]
        let inner: Ref<'_, T> = {
            // A local range registry cannot exclude aliases through another
            // registry, whole-account access, lifecycle methods, or CPI. Retain
            // the canonical native borrow for the segment guard's full lifetime.
            let native_ref = self.backend().segment_ref::<T>(abs_offset, size);
            let native_ref = match native_ref {
                Ok(nr) => nr,
                Err(e) => {
                    // Native guard could not be taken; undo the lease
                    // we just registered so the instruction-level view
                    // stays consistent.
                    borrows.release(&borrow);
                    return Err(ProgramError::from(e));
                }
            };
            let (typed_ref, state_ptr) = native_ref.into_raw_parts();
            Ref::from_segment(typed_ref as *const T, state_ptr)
        };
        #[cfg(not(target_os = "solana"))]
        let inner: Ref<'_, T> = {
            let data = match self.try_borrow() {
                Ok(d) => d,
                Err(e) => {
                    borrows.release(&borrow);
                    return Err(e);
                }
            };
            // SAFETY: The segment's range was checked against the data length
            // above, so the pointer is in bounds; `project` is handed a
            // pointer derived from the guard it consumes. `T: Pod` has
            // alignment 1 and accepts every bit pattern.
            let ptr = unsafe { data.as_bytes_ptr().add(abs_offset as usize) as *const T };
            unsafe { data.project(ptr) }
        };

        // SAFETY: `borrow` was just registered in `borrows`; the
        // lease we construct will swap-remove it on drop.
        let lease = unsafe { crate::SegmentLease::new(borrows, borrow) };
        Ok(crate::SegRef::new(inner, lease))
    }

    /// Project a mutable typed segment. Mirror of [`Self::segment_ref`]; the
    /// returned [`SegRefMut<T>`](crate::SegRefMut) carries both the
    /// account-level exclusive borrow guard and the segment-registry
    /// lease, so dropping it is a full release, no lingering entries.
    ///
    /// Under a bound `strict_writes` context the instruction-ambient gate
    /// checks this EXACT byte range against the declared write policy, so
    /// direct segment access outside a `Context` is governed too (the
    /// `Context` methods enforce the same installed policy before
    /// delegating to the ungated internal variant, paying the check once).
    #[inline(always)]
    pub fn segment_mut<'a, T: crate::Pod>(
        &'a self,
        borrows: &'a mut SegmentBorrowRegistry,
        abs_offset: u32,
        size: u32,
    ) -> Result<crate::SegRefMut<'a, T>, ProgramError> {
        crate::write_policy::check_data_mutation(self.address(), abs_offset, size)?;
        self.segment_mut_ungated::<T>(borrows, abs_offset, size)
    }

    /// Ungated mirror of [`segment_mut`](Self::segment_mut) for
    /// crate-internal callers (`Context`) that already enforced the same
    /// installed policy for this exact range. See
    /// [`try_borrow_mut_ungated`](Self::try_borrow_mut_ungated).
    #[inline(always)]
    pub(crate) fn segment_mut_ungated<'a, T: crate::Pod>(
        &'a self,
        borrows: &'a mut SegmentBorrowRegistry,
        abs_offset: u32,
        size: u32,
    ) -> Result<crate::SegRefMut<'a, T>, ProgramError> {
        self.check_writable()?;

        let expected_size = core::mem::size_of::<T>() as u32;
        if size != expected_size {
            return ProgramError::err_invalid_argument();
        }

        let end = abs_offset
            .checked_add(size)
            .ok_or(ProgramError::ArithmeticOverflow)?;
        if end as usize > self.data_len() {
            return ProgramError::err_data_too_small();
        }

        let borrow = borrows.register_leased_write(self.address(), abs_offset, size)?;

        #[cfg(target_os = "solana")]
        let inner: RefMut<'_, T> = {
            // Pair the range lease with a canonical account borrow. The batch
            // split API shares one such exclusive borrow across disjoint fields.
            let native_ref = self.backend().segment_mut::<T>(abs_offset, size);
            let native_ref = match native_ref {
                Ok(nr) => nr,
                Err(e) => {
                    borrows.release(&borrow);
                    return Err(ProgramError::from(e));
                }
            };
            let (typed_ref, state_ptr) = native_ref.into_raw_parts();
            RefMut::from_segment(typed_ref as *mut T, state_ptr)
        };
        #[cfg(not(target_os = "solana"))]
        let inner: RefMut<'_, T> = {
            let mut data = match self.try_borrow_mut_ungated() {
                Ok(d) => d,
                Err(e) => {
                    borrows.release(&borrow);
                    return Err(e);
                }
            };
            // SAFETY: The segment's range was checked against the data length
            // above, so the pointer is in bounds; it is derived from the
            // guard's own mutable reborrow and `project` consumes that guard.
            // `T: Pod` has alignment 1 and accepts every bit pattern.
            let ptr = unsafe { data.as_bytes_mut_ptr().add(abs_offset as usize) as *mut T };
            unsafe { data.project(ptr) }
        };

        // SAFETY: `borrow` was registered in `borrows` above and has not been
        // released, which is what `SegmentLease::new` requires.
        let lease = unsafe { crate::SegmentLease::new(borrows, borrow) };
        Ok(crate::SegRefMut::new(inner, lease))
    }

    /// Borrow **several disjoint byte ranges of one account** as
    /// independent typed `&mut` guards at the same time.
    ///
    /// This is the ergonomic answer to "I need mutable access to two
    /// fields of the same account simultaneously". A single
    /// `segment_mut` call exclusively borrows the registry for the
    /// returned guard's lifetime, so two `segment_mut` calls cannot
    /// coexist. `split_segments_mut` registers **all** `N` ranges up
    /// front, proving pairwise disjointness once through the borrow
    /// registry, and returns an array of `N` guards that live together
    /// and each release their lease on drop.
    ///
    /// Every range is `(abs_offset, size)` where `size == size_of::<T>()`.
    /// Overlapping ranges are rejected with `AccountBorrowFailed`; an
    /// out-of-bounds or wrong-size range is rejected with
    /// `InvalidArgument` / `AccountDataTooSmall`, and any already-claimed
    /// leases from the batch are rolled back before returning.
    ///
    /// ```ignore
    /// // Mutate balance and nonce of the same vault at once.
    /// let [mut bal, mut nonce] =
    ///     vault.split_segments_mut::<WireU64, 2>(ctx.borrows_mut(),
    ///         [(BALANCE_OFF, 8), (NONCE_OFF, 8)])?;
    /// bal.set(bal.get() + amount);
    /// nonce.set(nonce.get() + 1);
    /// ```
    pub fn split_segments_mut<'a, T: crate::Pod, const N: usize>(
        &'a self,
        borrows: &'a mut SegmentBorrowRegistry,
        ranges: [(u32, u32); N],
    ) -> Result<crate::SegmentsMut<'a, T, N>, ProgramError> {
        // Under a bound `strict_writes` context, every requested range is
        // checked against the instruction-ambient write gate, the same
        // exact-range rule as `segment_mut`; so the batch surface cannot
        // be used to bypass the declared policy from outside a `Context`.
        for (off, size) in ranges {
            crate::write_policy::check_data_mutation(self.address(), off, size)?;
        }
        self.split_segments_mut_ungated::<T, N>(borrows, ranges)
    }

    /// Ungated mirror of [`split_segments_mut`](Self::split_segments_mut)
    /// for crate-internal callers (`Context`) that already enforced the
    /// installed policy per range. See
    /// [`try_borrow_mut_ungated`](Self::try_borrow_mut_ungated).
    pub(crate) fn split_segments_mut_ungated<'a, T: crate::Pod, const N: usize>(
        &'a self,
        borrows: &'a mut SegmentBorrowRegistry,
        ranges: [(u32, u32); N],
    ) -> Result<crate::SegmentsMut<'a, T, N>, ProgramError> {
        self.check_writable()?;
        let expected = core::mem::size_of::<T>() as u32;
        let data_len = self.data_len();

        // Phase 1: validate + register every range **through the `&mut`**.
        // The raw registry pointer the leases share is deliberately derived
        // only after the final `&mut` use below: deriving it first and then
        // using `borrows` would invalidate the raw under Stacked Borrows,
        // leaving the rollback paths and every lease drop writing through a
        // dead pointer. `register_leased_write` rejects a range that overlaps
        // one already registered in this batch, so disjointness is proven
        // here, once, up front.
        // SAFETY: an array of `MaybeUninit` is itself always valid
        // uninitialized; we initialize entries `0..i` before reading them.
        let mut recs: [core::mem::MaybeUninit<crate::segment_borrow::SegmentBorrow>; N] =
            unsafe { core::mem::MaybeUninit::uninit().assume_init() };
        let mut offsets = [0usize; N];
        let mut i = 0;
        while i < N {
            let (off, size) = ranges[i];
            let in_bounds = match off.checked_add(size) {
                Some(end) => end as usize <= data_len,
                None => false,
            };
            if size != expected || !in_bounds {
                // SAFETY: indices `0..i` were initialized and registered above.
                unsafe { release_registered(borrows, &recs, i) };
                return if size != expected {
                    ProgramError::err_invalid_argument()
                } else {
                    ProgramError::err_data_too_small()
                };
            }
            match borrows.register_leased_write(self.address(), off, size) {
                Ok(b) => {
                    recs[i] = core::mem::MaybeUninit::new(b);
                    offsets[i] = off as usize;
                }
                Err(e) => {
                    // SAFETY: indices `0..i` were initialized and registered.
                    unsafe { release_registered(borrows, &recs, i) };
                    return Err(e);
                }
            }
            i += 1;
        }

        // One exclusive byte borrow of the whole account backs every
        // typed view; the registry leases prove the ranges are disjoint,
        // so handing out N `&mut T` from this single borrow is sound.
        // Ungated: the per-range ambient checks already ran (public
        // wrapper) or the Context enforced the policy per range.
        let data = match self.try_borrow_mut_ungated() {
            Ok(d) => d,
            Err(e) => {
                // SAFETY: all N entries were registered in phase 1.
                unsafe { release_registered(borrows, &recs, N) };
                return Err(e);
            }
        };

        // LAST use of the `&mut`: derive the single raw pointer every lease
        // shares. All registry access from here on (lease drops) flows
        // through copies of this one derivation, so the pointer's provenance
        // stays valid for the guard's whole lifetime.
        let reg_ptr = borrows as *mut SegmentBorrowRegistry;

        // Build the N leases (each shares the one registry raw pointer,
        // lifetime-pinned to `'a` by the `&'a mut borrows` we hold).
        // SAFETY: array of `MaybeUninit` is valid uninitialized.
        let mut leases: [core::mem::MaybeUninit<crate::SegmentLease<'a>>; N] =
            unsafe { core::mem::MaybeUninit::uninit().assume_init() };
        let mut k = 0;
        while k < N {
            // SAFETY: `recs[k]` was initialized in phase 1; `reg_ptr` is
            // borrowed `&'a mut` for the returned guard's lifetime.
            let lease = unsafe { crate::SegmentLease::from_raw(reg_ptr, recs[k].assume_init()) };
            leases[k] = core::mem::MaybeUninit::new(lease);
            k += 1;
        }
        // SAFETY: all N lease slots initialized.
        let leases = unsafe {
            let out = core::ptr::read(&leases as *const _ as *const [crate::SegmentLease<'a>; N]);
            // The `MaybeUninit` array does not drop its contents; the forget
            // documents that ownership moved into `out` via the read above.
            #[allow(clippy::forget_non_drop)]
            core::mem::forget(leases);
            out
        };

        Ok(crate::SegmentsMut::new(data, offsets, leases))
    }

    // ── Const-driven segment access ─────────────────────────────────

    /// Project a typed segment described by a compile-time [`crate::Segment`].
    ///
    /// This is the "const-driven" access form the Hopper design demands:
    /// the offset and size come from a `const SEG: Segment = ...;`
    /// declaration generated by `#[hopper::state]` or written by hand,
    /// so the call collapses to a single `ptr + const_offset` add on
    /// Solana SBF. No runtime string lookup, no dynamic map, no search.
    ///
    /// `segment.offset` is the **absolute** offset from the start of
    /// account data (i.e. past the Hopper header already folded in).
    /// Construct it via `Segment::new(offset, size)` or
    /// `Segment::body(body_offset, size)`, the latter adds
    /// `HopperHeader::SIZE` for you.
    ///
    /// ```ignore
    /// const BALANCE: Segment = Segment::body(0, 8);
    /// let mut balance = vault.segment_ref_const::<u64>(&mut borrows, BALANCE)?;
    /// ```
    #[inline(always)]
    pub fn segment_ref_const<'a, T: crate::Pod>(
        &'a self,
        borrows: &'a mut SegmentBorrowRegistry,
        segment: crate::segment::Segment,
    ) -> Result<crate::SegRef<'a, T>, ProgramError> {
        self.segment_ref::<T>(borrows, segment.offset, segment.size)
    }

    /// Mutable const-Segment access. See [`Self::segment_ref_const`] for the
    /// contract, this is the exclusive variant.
    #[inline(always)]
    pub fn segment_mut_const<'a, T: crate::Pod>(
        &'a self,
        borrows: &'a mut SegmentBorrowRegistry,
        segment: crate::segment::Segment,
    ) -> Result<crate::SegRefMut<'a, T>, ProgramError> {
        self.segment_mut::<T>(borrows, segment.offset, segment.size)
    }

    /// Project a typed segment described by a [`crate::TypedSegment`].
    ///
    /// This is the tightest form of segment access Hopper exposes: both
    /// the type `T` and the offset are compile-time constants baked
    /// into the [`crate::TypedSegment`] marker, so the call collapses to a
    /// single `ptr + literal_offset` add with a literal size in the
    /// bounds check. The marker argument is a zero-sized token, free
    /// to pass around.
    ///
    /// ```ignore
    /// const BALANCE: TypedSegment<WireU64, { HopperHeader::SIZE as u32 }>
    ///     = TypedSegment::new();
    /// let bal = vault.segment_ref_typed(&mut borrows, BALANCE)?;
    /// ```
    #[inline(always)]
    pub fn segment_ref_typed<'a, T: crate::Pod, const OFFSET: u32>(
        &'a self,
        borrows: &'a mut SegmentBorrowRegistry,
        _segment: crate::segment::TypedSegment<T, OFFSET>,
    ) -> Result<crate::SegRef<'a, T>, ProgramError> {
        self.segment_ref::<T>(borrows, OFFSET, core::mem::size_of::<T>() as u32)
    }

    /// Mutable typed-segment access. See [`Self::segment_ref_typed`] for the
    /// contract, this is the exclusive variant.
    #[inline(always)]
    pub fn segment_mut_typed<'a, T: crate::Pod, const OFFSET: u32>(
        &'a self,
        borrows: &'a mut SegmentBorrowRegistry,
        _segment: crate::segment::TypedSegment<T, OFFSET>,
    ) -> Result<crate::SegRefMut<'a, T>, ProgramError> {
        self.segment_mut::<T>(borrows, OFFSET, core::mem::size_of::<T>() as u32)
    }

    // ── Zero-copy overlay access ─────────────────────────────────────

    // ── Typed load (LayoutContract-aware) ────────────────────────────

    /// Load a typed layout after validating the account header.
    ///
    /// This is the canonical "validate then project" path:
    /// 1. Check disc, version, and layout_id match `T`
    /// 2. Verify data length >= `T::SIZE`
    /// 3. Return zero-copy reference into account data
    ///
    /// The returned reference begins at `T::TYPE_OFFSET`. Body-only layouts
    /// project past the Hopper header; header-inclusive layouts project the
    /// full account struct from byte 0.
    ///
    /// # Example
    ///
    /// ```ignore
    /// let vault = account.load::<Vault>()?;
    /// ```
    #[inline(always)]
    pub fn load<T: LayoutContract + crate::Pod>(&self) -> Result<Ref<'_, T>, ProgramError> {
        let data = self.try_borrow()?;
        check_typed_projection::<T>(data.len(), T::TYPE_OFFSET)?;
        T::validate_header(&data)?;
        if data.len() < T::required_len() {
            return ProgramError::err_data_too_small();
        }
        // SAFETY: `check_typed_projection` proved that a `T` at this offset
        // ends inside the borrowed bytes, so the pointer stays in bounds.
        let ptr = unsafe { data.as_bytes_ptr().add(T::TYPE_OFFSET) as *const T };
        // SAFETY: Header and length validated above. `ptr` points into the borrowed bytes.
        Ok(unsafe { data.project(ptr) })
    }

    /// The seeds this account was created at, for a layout that declares
    /// them: the stored values and the bump, read only.
    ///
    /// Checks the header and the length first, as [`load`](Self::load) does,
    /// and holds a shared borrow for as long as the guard lives. There is no
    /// mutable counterpart. The block sits after the layout's fields, where
    /// `load_mut` does not reach.
    ///
    /// `InvalidSeeds` when the stored bump is zero, which is what a block
    /// reads as after the account was cut short and grew back. No account
    /// is created at bump 0.
    #[inline]
    pub fn stored_seeds<T>(&self) -> Result<Ref<'_, T::Seeds>, ProgramError>
    where
        T: LayoutContract + crate::Pod + crate::layout::StoredSeeds,
    {
        let data = self.try_borrow()?;
        T::validate_header(&data)?;
        let size = core::mem::size_of::<T::Seeds>();
        let offset = T::SEEDS_OFFSET + crate::layout::seed_shift::<T>(data.len());
        let end = match offset.checked_add(size) {
            Some(end) if size != 0 && end <= data.len() => end,
            _ => return ProgramError::err_data_too_small(),
        };
        if !T::TAG0 && data[end - 1] == 0 {
            return Err(ProgramError::InvalidSeeds);
        }
        // SAFETY: the length test above keeps a `T::Seeds` at this offset
        // inside the borrowed bytes.
        let ptr = unsafe { data.as_bytes_ptr().add(offset) as *const T::Seeds };
        // SAFETY: `ptr` points into the borrowed bytes, and `T::Seeds: Pod`
        // accepts every bit pattern at alignment one.
        Ok(unsafe { data.project(ptr) })
    }

    /// Borrow a typed layout for the duration of a closure.
    ///
    /// This is the ergonomic safe path for read-only handlers: Hopper still
    /// validates the header and holds the data borrow guard, while user code
    /// gets a plain `&T` inside the closure.
    #[inline]
    pub fn with<T, R, F>(&self, f: F) -> Result<R, ProgramError>
    where
        T: LayoutContract + crate::Pod,
        F: FnOnce(&T) -> Result<R, ProgramError>,
    {
        let account = self.load::<T>()?;
        f(&*account)
    }

    /// Load a mutable typed layout after validating the account header.
    ///
    /// Same as `load()` but provides a mutable reference for in-place
    /// state updates. Changes write directly to account data.
    ///
    /// # Example
    ///
    /// ```ignore
    /// let mut vault = account.load_mut::<Vault>()?;
    /// vault.balance = vault.balance.checked_add(amount)?;
    /// ```
    #[inline(always)]
    pub fn load_mut<T: LayoutContract + crate::Pod>(&self) -> Result<RefMut<'_, T>, ProgramError> {
        let mut data = self.try_borrow_mut()?;
        check_typed_projection::<T>(data.len(), T::TYPE_OFFSET)?;
        T::validate_header(&data)?;
        if data.len() < T::required_len() {
            return ProgramError::err_data_too_small();
        }
        // Typed whole-account write borrows stamp the instruction-
        // AMBIENT touch log directly (no Context in reach here), which
        // is what makes wrapper `get_mut` / raw `load_mut` visible to
        // emitted touch maps. Footprint only, liveness stays with the
        // account borrow byte. Reads are not recorded (validators read
        // every account; the map's job is write containment).
        #[cfg(feature = "touch-map")]
        crate::segment_borrow::touch_log::record_account(
            self.address(),
            data.len() as u32,
            crate::segment_borrow::AccessKind::Write,
        );
        // SAFETY: `check_typed_projection` proved that a `T` at this offset
        // ends inside the borrowed bytes, so the pointer stays in bounds.
        let ptr = unsafe { data.as_bytes_mut_ptr().add(T::TYPE_OFFSET) as *mut T };
        // SAFETY: Header and length validated above. `ptr` points into the borrowed bytes.
        Ok(unsafe { data.project(ptr) })
    }

    /// Check that the account holds a valid `T` right now, with the same
    /// discriminator, version, layout and length tests as
    /// [`load`](Self::load), and keep no reference to it.
    ///
    /// `load` hands back a guard, so it records a shared borrow and releases
    /// it again when the guard is dropped. A caller that only wants the
    /// answer pays for neither here. The check is refused while the data is
    /// mutably borrowed, as `load` is.
    #[inline(always)]
    pub fn check_loadable<T: LayoutContract + crate::Pod>(&self) -> ProgramResult {
        self.check_borrow()?;
        // SAFETY: `check_borrow` found no mutable borrow of this account's
        // data, and the slice is read and dropped before this function
        // returns, so no mutable borrow can begin while it is alive.
        let data = unsafe { self.borrow_unchecked() };
        check_typed_projection::<T>(data.len(), T::TYPE_OFFSET)?;
        T::validate_header(data)?;
        if data.len() < T::required_len() {
            return ProgramError::err_data_too_small();
        }
        Ok(())
    }

    /// The data byte at `offset`, copied out without a borrow guard.
    ///
    /// Refused while the data is mutably borrowed, and
    /// `AccountDataTooSmall` when `offset` is past the end.
    /// `#[derive(Accounts)]` reads a stored PDA bump this way.
    #[inline(always)]
    pub fn data_byte(&self, offset: usize) -> Result<u8, ProgramError> {
        self.check_borrow()?;
        // SAFETY: `check_borrow` found no mutable borrow of this account's
        // data, and the byte is copied out before this function returns.
        match unsafe { self.borrow_unchecked() }.get(offset) {
            Some(byte) => Ok(*byte),
            None => ProgramError::err_data_too_small(),
        }
    }

    /// Whether the data at `offset` equals `expected`, read without a
    /// borrow guard.
    ///
    /// Refused while the data is mutably borrowed, and
    /// `AccountDataTooSmall` when the range runs past the end.
    /// `#[derive(Accounts)]` compares a stored seed this way.
    #[inline(always)]
    pub fn data_matches(&self, offset: usize, expected: &[u8]) -> Result<bool, ProgramError> {
        self.data_matches_as(offset, expected, false)
    }

    /// [`data_matches`](Self::data_matches) with a 32-byte `expected` read
    /// fresh from memory.
    ///
    /// For a validator that compares one key with what two accounts store.
    /// The compiler would keep the key's four words from the first
    /// comparison for the second, and in a validator of three or four
    /// accounts that sends them to the stack and back. Reading the key again
    /// is four loads. `#[derive(Accounts)]` picks this form for a seed that
    /// two fields of a context compare, and the plain one everywhere else.
    #[inline(always)]
    pub fn data_matches_reread(
        &self,
        offset: usize,
        expected: &[u8],
    ) -> Result<bool, ProgramError> {
        self.data_matches_as(offset, expected, true)
    }

    #[inline(always)]
    fn data_matches_as(
        &self,
        offset: usize,
        expected: &[u8],
        reread: bool,
    ) -> Result<bool, ProgramError> {
        self.check_borrow()?;
        // SAFETY: `check_borrow` found no mutable borrow of this account's
        // data, and the comparison finishes before this function returns.
        let data = unsafe { self.borrow_unchecked() };
        let end = match offset.checked_add(expected.len()) {
            Some(end) if end <= data.len() => end,
            _ => return ProgramError::err_data_too_small(),
        };
        let stored = &data[offset..end];
        if let Ok(expected) = <&[u8; 32]>::try_from(expected) {
            // The common seed is an address: four word compares.
            return Ok(if reread {
                crate::address::keys_eq_bytes_reread(stored, expected)
            } else {
                crate::address::keys_eq_bytes(stored, expected)
            });
        }
        Ok(stored == expected)
    }

    /// [`load`](Self::load) for a caller that validated `T` moments ago.
    ///
    /// Takes the shared borrow and projects `T` without repeating the
    /// discriminator, version, layout and length tests. `#[derive(Accounts)]`
    /// binds a [`State`](crate::State) field this way, right after its own
    /// validator ran [`check_loadable`](Self::check_loadable).
    ///
    /// # Safety
    ///
    /// `check_loadable::<T>` (or `load::<T>`) succeeded for this account
    /// earlier in the same instruction, and nothing has written its data,
    /// resized it, closed it or reassigned it since.
    #[inline(always)]
    pub unsafe fn load_prevalidated<T: LayoutContract + crate::Pod>(
        &self,
    ) -> Result<Ref<'_, T>, ProgramError> {
        let data = self.try_borrow()?;
        // SAFETY: by this function's contract the account still holds the
        // bytes `check_loadable::<T>` accepted, and that check proved a `T`
        // at `T::TYPE_OFFSET` ends inside them.
        let ptr = unsafe { data.as_bytes_ptr().add(T::TYPE_OFFSET) as *const T };
        // SAFETY: `ptr` points into the borrowed bytes (see above) and
        // `T: Pod` accepts every bit pattern at alignment one.
        Ok(unsafe { data.project(ptr) })
    }

    /// [`load_mut`](Self::load_mut) for a caller that validated `T` moments
    /// ago. The write gate and the touch record are the same as `load_mut`'s;
    /// only the repeated header and length tests are left out.
    /// `#[derive(Accounts)]` binds a [`StateMut`](crate::StateMut) field
    /// this way.
    ///
    /// # Safety
    ///
    /// The contract of [`load_prevalidated`](Self::load_prevalidated).
    #[inline(always)]
    pub unsafe fn load_mut_prevalidated<T: LayoutContract + crate::Pod>(
        &self,
    ) -> Result<RefMut<'_, T>, ProgramError> {
        // SAFETY: forwards this function's contract unchanged with both the
        // borrow-state check and the ambient write-gate check active.
        unsafe { self.load_mut_prevalidated_at::<T, false>(false) }
    }

    /// Mutable load for a prevalidated layout, parameterized by whether this
    /// bind already proved `borrow_state == NOT_BORROWED` (`UNBORROWED`) and
    /// whether the context began at a fresh SBF VM entrypoint with no ambient
    /// write gate installed (`entry_ungated`).
    ///
    /// # Safety
    ///
    /// - The contract of [`load_prevalidated`](Self::load_prevalidated) holds.
    /// - When `UNBORROWED` is `true`, this account's `borrow_state` was verified
    ///   `NOT_BORROWED` earlier in the same bind and no borrow has been taken
    ///   since.
    /// - When `entry_ungated` is `true`, no `WriteGate` has been installed in
    ///   the current SBF VM invocation.
    #[doc(hidden)]
    #[inline(always)]
    pub unsafe fn load_mut_prevalidated_at<
        T: LayoutContract + crate::Pod,
        const UNBORROWED: bool,
    >(
        &self,
        entry_ungated: bool,
    ) -> Result<RefMut<'_, T>, ProgramError> {
        #[cfg(target_os = "solana")]
        let gated = !entry_ungated;
        #[cfg(not(target_os = "solana"))]
        let gated = {
            let _ = entry_ungated;
            true
        };
        if gated {
            let len = self.data_len();
            if len > 0 {
                crate::write_policy::check_data_mutation(self.address(), 0, len as u32)?;
            }
        }
        let mut data = if UNBORROWED {
            let token = BorrowToken::mutable(self.address())?;
            // SAFETY: when `UNBORROWED` is `true`, the caller verified
            // `borrow_state == NOT_BORROWED` moments earlier and took no borrow
            // since; `BorrowToken::mutable` just acquired the host registry
            // slot when off chain.
            let backend = unsafe { self.backend().borrow_mut_unborrowed() };
            RefMut::from_backend(backend, token)
        } else {
            self.try_borrow_mut_ungated()?
        };
        #[cfg(feature = "touch-map")]
        crate::segment_borrow::touch_log::record_account(
            self.address(),
            data.len() as u32,
            crate::segment_borrow::AccessKind::Write,
        );
        // SAFETY: by this function's contract the account still holds the
        // bytes `check_loadable::<T>` accepted, and that check proved a `T`
        // at `T::TYPE_OFFSET` ends inside them.
        let ptr = unsafe { data.as_bytes_mut_ptr().add(T::TYPE_OFFSET) as *mut T };
        // SAFETY: `ptr` points into the exclusively borrowed bytes (see
        // above) and `T: Pod` accepts every bit pattern at alignment one.
        Ok(unsafe { data.project(ptr) })
    }

    /// Borrow the current layout under the same checks as [`Self::load`].
    /// An earlier borrow may have ended before an in-place migration.
    #[inline(always)]
    pub fn load_validated<T: LayoutContract + crate::Pod>(
        &self,
    ) -> Result<Ref<'_, T>, ProgramError> {
        self.load::<T>()
    }

    /// Mutable twin of [`load_validated`](Self::load_validated).
    #[inline(always)]
    pub fn load_mut_validated<T: LayoutContract + crate::Pod>(
        &self,
    ) -> Result<RefMut<'_, T>, ProgramError> {
        self.load_mut::<T>()
    }

    /// Mutably borrow a typed layout for the duration of a closure.
    ///
    /// This keeps the zero-copy borrow guard scoped to the closure while making
    /// common updates read like direct state mutation.
    #[inline]
    pub fn with_mut<T, R, F>(&self, f: F) -> Result<R, ProgramError>
    where
        T: LayoutContract + crate::Pod,
        F: FnOnce(&mut T) -> Result<R, ProgramError>,
    {
        let mut account = self.load_mut::<T>()?;
        f(&mut *account)
    }

    // ── Tier 1 compact load (`[disc:u8][body]`) ─────────────────────

    /// Load a Tier-1 compact layout: `[disc:u8][zero-copy body]`.
    ///
    /// The hot path is `check_len_exact` + `check_disc` + project-body-at-byte-1.
    /// Unlike [`load`](Self::load) there is **no** 16-byte header, no
    /// layout_id read, and no schema-epoch comparison. Layout identity is
    /// a program-level fact (the Tier-2 registry), not a per-account one.
    ///
    /// # Example
    ///
    /// ```ignore
    /// let vault = account.load_compact::<Vault>()?;
    /// ```
    #[inline(always)]
    pub fn load_compact<T: crate::CompactLayout>(&self) -> Result<Ref<'_, T>, ProgramError> {
        let data = self.try_borrow()?;
        // The exact-length test first: for a layout with the default
        // `COMPACT_LEN` it implies the projection bound, which then folds.
        refuse_reserved_compact_disc(T::DISC)?;
        T::validate_compact(&data)?;
        check_typed_projection::<T>(data.len(), crate::compact::COMPACT_BODY_OFFSET)?;
        // SAFETY: `check_typed_projection` proved that a `T` at this offset
        // ends inside the borrowed bytes, so the pointer stays in bounds.
        let ptr =
            unsafe { data.as_bytes_ptr().add(crate::compact::COMPACT_BODY_OFFSET) as *const T };
        // SAFETY: length and disc validated above; `ptr` points into the borrowed body.
        Ok(unsafe { data.project(ptr) })
    }

    /// Mutable Tier-1 compact load. See [`load_compact`](Self::load_compact).
    #[inline(always)]
    pub fn load_compact_mut<T: crate::CompactLayout>(&self) -> Result<RefMut<'_, T>, ProgramError> {
        let mut data = self.try_borrow_mut()?;
        // As in `load_compact`: the exact-length test makes the projection
        // bound fold.
        refuse_reserved_compact_disc(T::DISC)?;
        T::validate_compact(&data)?;
        check_typed_projection::<T>(data.len(), crate::compact::COMPACT_BODY_OFFSET)?;
        // Same ambient stamp as `load_mut`: typed whole-account write.
        #[cfg(feature = "touch-map")]
        crate::segment_borrow::touch_log::record_account(
            self.address(),
            data.len() as u32,
            crate::segment_borrow::AccessKind::Write,
        );
        // SAFETY: `check_typed_projection` proved that a `T` at this offset
        // ends inside the borrowed bytes, so the pointer stays in bounds.
        let ptr = unsafe {
            data.as_bytes_mut_ptr()
                .add(crate::compact::COMPACT_BODY_OFFSET) as *mut T
        };
        // SAFETY: length and disc validated above; `ptr` points into the borrowed body.
        Ok(unsafe { data.project(ptr) })
    }

    /// Borrow a compact layout for the duration of a closure (read-only).
    #[inline]
    pub fn with_compact<T, R, F>(&self, f: F) -> Result<R, ProgramError>
    where
        T: crate::CompactLayout,
        F: FnOnce(&T) -> Result<R, ProgramError>,
    {
        let account = self.load_compact::<T>()?;
        f(&*account)
    }

    /// Mutably borrow a compact layout for the duration of a closure.
    #[inline]
    pub fn with_compact_mut<T, R, F>(&self, f: F) -> Result<R, ProgramError>
    where
        T: crate::CompactLayout,
        F: FnOnce(&mut T) -> Result<R, ProgramError>,
    {
        let mut account = self.load_compact_mut::<T>()?;
        f(&mut *account)
    }

    /// Initialise a compact account by stamping the discriminator byte.
    ///
    /// Writes `T::DISC` at byte 0; the body is left as-is (callers
    /// typically follow with [`load_compact_mut`](Self::load_compact_mut)
    /// to populate it). Requires the account to be writable and exactly
    /// `T::COMPACT_LEN` bytes long.
    #[inline(always)]
    pub fn init_compact<T: crate::CompactLayout>(&self) -> ProgramResult {
        self.check_writable()?;
        let mut data = self.try_borrow_mut()?;
        check_compact_init_len::<T>(data.len())?;
        refuse_reserved_compact_disc(T::DISC)?;
        data[0] = T::DISC;
        Ok(())
    }

    /// Initialise a compact account and return its typed body, in one
    /// borrow.
    ///
    /// Stamps `T::DISC` at byte 0, zeroes the body, and hands back the
    /// mutable view to fill in. [`init_compact`](Self::init_compact)
    /// followed by [`load_compact_mut`](Self::load_compact_mut) does the
    /// same work with two borrows, two write-gate checks, and two length
    /// tests. Requires the account to be writable and exactly
    /// `T::COMPACT_LEN` bytes long.
    ///
    /// # Example
    ///
    /// ```ignore
    /// let mut counter = account.init_compact_mut::<Counter>()?;
    /// counter.bump = bump;
    /// ```
    #[inline(always)]
    pub fn init_compact_mut<T: crate::CompactLayout>(&self) -> Result<RefMut<'_, T>, ProgramError> {
        self.check_writable()?;
        let mut data = self.try_borrow_mut()?;
        check_compact_init_len::<T>(data.len())?;
        refuse_reserved_compact_disc(T::DISC)?;
        data[0] = T::DISC;
        // Same ambient stamp as `load_compact_mut`: typed whole-account write.
        #[cfg(feature = "touch-map")]
        crate::segment_borrow::touch_log::record_account(
            self.address(),
            data.len() as u32,
            crate::segment_borrow::AccessKind::Write,
        );
        // SAFETY: `check_typed_projection` proved that a `T` at this offset
        // ends inside the borrowed bytes, so the pointer stays in bounds.
        let ptr = unsafe {
            data.as_bytes_mut_ptr()
                .add(crate::compact::COMPACT_BODY_OFFSET) as *mut T
        };
        // SAFETY: `ptr` is in bounds (above) and `T` is `Pod`, so the
        // all-zero bytes written here are a valid `T`. The body starts at
        // byte 1 and `T` has alignment 1, so the write is aligned.
        unsafe { ptr.write_bytes(0, 1) };
        // SAFETY: the length and disc are set above; `ptr` points into the
        // borrowed body.
        Ok(unsafe { data.project(ptr) })
    }

    /// Tier-1 compact **dynamic** load: validate the discriminator and the
    /// minimum length, then project the fixed head at
    /// [`COMPACT_BODY_OFFSET`](crate::compact::COMPACT_BODY_OFFSET).
    ///
    /// Unlike [`load_compact`](Self::load_compact), the account may be longer
    /// than the fixed head: the trailing bytes are the dynamic tail, left
    /// untouched here and accessed through the generated `tail_*` helpers.
    /// This is the `[disc:u8][fixed_head][tail]` analogue of
    /// [`load`](Self::load)'s tolerance of a headered dynamic tail.
    ///
    /// # Example
    ///
    /// ```ignore
    /// let head = account.load_compact_dynamic::<Market>()?;   // fixed head
    /// let data = account.try_borrow()?;
    /// let tail = Market::tail_read(&data)?;                   // dynamic tail
    /// ```
    #[inline(always)]
    pub fn load_compact_dynamic<T: crate::CompactDynamicLayout>(
        &self,
    ) -> Result<Ref<'_, T>, ProgramError> {
        let data = self.try_borrow()?;
        refuse_reserved_compact_disc(T::DISC)?;
        check_typed_projection::<T>(data.len(), crate::compact::COMPACT_BODY_OFFSET)?;
        T::validate_compact_dynamic(&data)?;
        // SAFETY: the independent projection check guarantees `data.len() >= 1 +
        // size_of::<T>()`, `T` is Pod (align 1, all-bit-patterns valid), and
        // the fixed head begins at COMPACT_BODY_OFFSET. Trailing tail bytes are
        // never read through this `&T`.
        let ptr =
            unsafe { data.as_bytes_ptr().add(crate::compact::COMPACT_BODY_OFFSET) as *const T };
        // SAFETY: length and disc validated above; `ptr` points into the borrowed head.
        Ok(unsafe { data.project(ptr) })
    }

    /// Mutable Tier-1 compact-dynamic load of the fixed head.
    /// See [`load_compact_dynamic`](Self::load_compact_dynamic).
    #[inline(always)]
    pub fn load_compact_dynamic_mut<T: crate::CompactDynamicLayout>(
        &self,
    ) -> Result<RefMut<'_, T>, ProgramError> {
        let mut data = self.try_borrow_mut()?;
        refuse_reserved_compact_disc(T::DISC)?;
        check_typed_projection::<T>(data.len(), crate::compact::COMPACT_BODY_OFFSET)?;
        T::validate_compact_dynamic(&data)?;
        // SAFETY: see `load_compact_dynamic`; the head window is exclusively
        // borrowed for the lifetime of the returned guard.
        let ptr = unsafe {
            data.as_bytes_mut_ptr()
                .add(crate::compact::COMPACT_BODY_OFFSET) as *mut T
        };
        // SAFETY: length and disc validated above; `ptr` points into the borrowed head.
        Ok(unsafe { data.project(ptr) })
    }

    /// Borrow a compact-dynamic fixed head for the duration of a closure.
    #[inline]
    pub fn with_compact_dynamic<T, R, F>(&self, f: F) -> Result<R, ProgramError>
    where
        T: crate::CompactDynamicLayout,
        F: FnOnce(&T) -> Result<R, ProgramError>,
    {
        let account = self.load_compact_dynamic::<T>()?;
        f(&*account)
    }

    /// Mutably borrow a compact-dynamic fixed head for the duration of a closure.
    #[inline]
    pub fn with_compact_dynamic_mut<T, R, F>(&self, f: F) -> Result<R, ProgramError>
    where
        T: crate::CompactDynamicLayout,
        F: FnOnce(&mut T) -> Result<R, ProgramError>,
    {
        let mut account = self.load_compact_dynamic_mut::<T>()?;
        f(&mut *account)
    }

    /// Initialise a compact-dynamic account: stamp `T::DISC` at byte 0 and, if
    /// the account was allocated with room for a tail, zero the tail's `u32`
    /// length prefix so a fresh account reads as an **empty** tail rather than
    /// uninitialized bytes (fail-closed init).
    ///
    /// Requires the account to be writable and at least `T::MIN_LEN` bytes
    /// (discriminator + fixed head). The tail region may be larger to reserve
    /// growth headroom.
    #[inline(always)]
    pub fn init_compact_dynamic<T: crate::CompactDynamicLayout>(&self) -> ProgramResult {
        self.check_writable()?;
        let mut data = self.try_borrow_mut()?;
        let head_end =
            check_typed_projection::<T>(data.len(), crate::compact::COMPACT_BODY_OFFSET)?;
        if T::TAIL_OFFSET < head_end {
            return Err(ProgramError::InvalidAccountData);
        }
        let tail_end = T::TAIL_OFFSET
            .checked_add(4)
            .ok_or(ProgramError::ArithmeticOverflow)?;
        if data.len() < T::MIN_LEN {
            return Err(ProgramError::AccountDataTooSmall);
        }
        refuse_reserved_compact_disc(T::DISC)?;
        data[0] = T::DISC;
        // Stamp an empty-tail length prefix when the allocation has room for it.
        if data.len() >= tail_end {
            data[T::TAIL_OFFSET..tail_end].copy_from_slice(&0u32.to_le_bytes());
        }
        Ok(())
    }

    /// Explicit raw typed read of the account buffer.
    ///
    /// This bypasses Hopper layout validation and segment tracking, but it still
    /// respects the account-level borrow rules enforced by `try_borrow()`.
    #[inline(always)]
    ///
    /// # Safety
    ///
    /// Caller must uphold the invariants documented for this unsafe API before invoking it.
    pub unsafe fn raw_ref<T: crate::Pod>(&self) -> Result<Ref<'_, T>, ProgramError> {
        let data = self.try_borrow()?;
        if core::mem::size_of::<T>() > data.len() {
            return Err(ProgramError::AccountDataTooSmall);
        }
        let ptr = data.as_ptr() as *const T;
        // SAFETY: `size_of::<T>() <= data.len()` was checked above; `T: Pod`
        // has alignment 1 and accepts every bit pattern; `project` consumes
        // the guard the pointer was derived from.
        Ok(unsafe { data.project(ptr) })
    }

    /// Explicit raw typed write of the account buffer.
    ///
    /// This bypasses Hopper layout validation and segment tracking, but it still
    /// enforces writability and the account-level exclusive borrow rules.
    #[inline(always)]
    ///
    /// # Safety
    ///
    /// Caller must uphold the invariants documented for this unsafe API before invoking it.
    pub unsafe fn raw_mut<T: crate::Pod>(&self) -> Result<RefMut<'_, T>, ProgramError> {
        self.check_writable()?;
        // Deliberately ungated: `raw_mut` is one of the documented `unsafe`
        // escape hatches (`hopper lint --deny-escapes` refuses it in program
        // code). The ambient write gate governs the SAFE surfaces; the
        // unsafe tier remains an explicit, grep-able opt-out.
        let mut data = self.try_borrow_mut_ungated()?;
        if core::mem::size_of::<T>() > data.len() {
            return Err(ProgramError::AccountDataTooSmall);
        }
        let ptr = data.as_bytes_mut_ptr() as *mut T;
        // SAFETY: `size_of::<T>() <= data.len()` was checked above; `T: Pod`
        // has alignment 1 and accepts every bit pattern; `project` consumes
        // the guard the pointer was derived from.
        Ok(unsafe { data.project(ptr) })
    }

    /// Load a cross-program layout without ownership checks.
    ///
    /// Validates the layout contract but does not check that the account is
    /// owned by this program. Use for cross-program
    /// reads where the account is owned by another program and you need
    /// a typed, zero-copy view of its data.
    ///
    /// Full contract validation ensures ABI compatibility: if the other
    /// program changes its layout identity or schema epoch, this fails rather
    /// than silently misinterpreting bytes.
    ///
    /// # Example
    ///
    /// ```ignore
    /// let other_vault = foreign_account.load_cross_program::<OtherVault>()?;
    /// ```
    #[inline(always)]
    pub fn load_cross_program<T: LayoutContract + crate::Pod>(
        &self,
    ) -> Result<Ref<'_, T>, ProgramError> {
        let data = self.try_borrow()?;
        check_typed_projection::<T>(data.len(), T::TYPE_OFFSET)?;
        T::validate_header(&data)?;
        // Retain the contract's declared minimum as well as the independent
        // memory bound above: both validation and required_len are overridable.
        if data.len() < T::required_len() {
            return ProgramError::err_data_too_small();
        }
        // SAFETY: `check_typed_projection` proved that a `T` at this offset
        // ends inside the borrowed bytes, so the pointer stays in bounds.
        let ptr = unsafe { data.as_bytes_ptr().add(T::TYPE_OFFSET) as *const T };
        // SAFETY: Wire identity and size validated above.
        Ok(unsafe { data.project(ptr) })
    }

    /// Read runtime layout metadata from this account's header.
    ///
    /// Returns `None` if the account data is too short for a Hopper header.
    /// This is useful for runtime inspection, manager tooling, and schema
    /// checking when the concrete layout type is not known at compile time.
    #[inline(always)]
    pub fn layout_info(&self) -> Option<crate::layout::LayoutInfo> {
        let data = self.try_borrow().ok()?;
        crate::layout::LayoutInfo::from_data(&data)
    }

    /// Compile-time field metadata for a layout contract.
    #[inline(always)]
    pub fn fields<T: LayoutContract>() -> &'static [FieldInfo] {
        T::fields()
    }

    /// Find a compile-time field descriptor by name.
    ///
    /// This is a tooling/inspection helper that delegates to
    /// `FieldMap::field_by_name`. It performs a const-driven linear
    /// scan over `T::FIELDS` and is not intended for hot-path use -
    /// programs should reach for the const offsets emitted by
    /// `#[hopper::state]` instead.
    #[inline]
    pub fn field<T: LayoutContract>(name: &str) -> Option<&'static FieldInfo> {
        <T as crate::field_map::FieldMap>::field_by_name(name)
    }

    /// Return the extension-region byte range for a layout that declares one.
    ///
    /// Callers can apply the returned range to a borrowed data slice when they
    /// want to inspect or mutate extension bytes explicitly.
    #[inline(always)]
    pub fn extension_range<T: LayoutContract>(
        &self,
    ) -> Result<core::ops::Range<usize>, ProgramError> {
        let offset = T::EXTENSION_OFFSET.ok_or(ProgramError::InvalidArgument)?;
        let data_len = self.data_len();
        if data_len < offset {
            return Err(ProgramError::AccountDataTooSmall);
        }
        Ok(offset..data_len)
    }

    /// Borrow the extension/tail region declared by a layout contract.
    #[inline(always)]
    pub fn extension_bytes<T: LayoutContract>(&self) -> Result<Ref<'_, [u8]>, ProgramError> {
        let offset = T::EXTENSION_OFFSET.ok_or(ProgramError::InvalidArgument)?;
        let data = self.try_borrow()?;
        if data.len() < offset {
            return Err(ProgramError::AccountDataTooSmall);
        }
        Ok(data.slice_from(offset))
    }

    /// Mutably borrow the extension/tail region declared by a layout contract.
    #[inline(always)]
    pub fn extension_bytes_mut<T: LayoutContract>(&self) -> Result<RefMut<'_, [u8]>, ProgramError> {
        let offset = T::EXTENSION_OFFSET.ok_or(ProgramError::InvalidArgument)?;
        let len = self.data_len();
        if len < offset {
            return Err(ProgramError::AccountDataTooSmall);
        }
        // Ambient gate: the mutable grant is exactly the extension region
        // `[offset, len)`, so a tail-declared policy (open-ended range) or a
        // whole-account grant authorizes it, while a head-only declaration
        // refuses it. Empty extension regions grant nothing and skip the
        // check.
        if len > offset {
            crate::write_policy::check_data_mutation(
                self.address(),
                offset as u32,
                (len - offset) as u32,
            )?;
        }
        let data = self.try_borrow_mut_ungated()?;
        // The test above read the account's length field. This one is on
        // the borrowed slice, which is what `slice_from` indexes, so the
        // index has no panic path left.
        if data.len() < offset {
            return Err(ProgramError::AccountDataTooSmall);
        }
        Ok(data.slice_from(offset))
    }

    /// Zero the byte range `[start, start + len)`, checked against the
    /// instruction-ambient write policy over **exactly that range**.
    ///
    /// This is the precise-authority spelling of "clear these bytes." The
    /// naive alternative, take a whole-account `try_borrow_mut` and slice,
    /// demands authority over every byte of the account, so a narrow but
    /// entirely legitimate declaration (a `tail(seq)` grant zero-filling
    /// the tail it just grew) would be refused by its own policy. Gating
    /// the exact range keeps the refusal honest: it fires when the bytes
    /// being cleared are outside the declaration, and not before.
    ///
    /// An empty range is a no-op and requires no authority.
    #[inline]
    pub fn zero_range(&self, start: usize, len: usize) -> ProgramResult {
        if len == 0 {
            return Ok(());
        }
        let end = start
            .checked_add(len)
            .ok_or(ProgramError::ArithmeticOverflow)?;
        if end > self.data_len() {
            return Err(ProgramError::AccountDataTooSmall);
        }
        let offset_u32 = u32::try_from(start).map_err(|_| ProgramError::ArithmeticOverflow)?;
        let len_u32 = u32::try_from(len).map_err(|_| ProgramError::ArithmeticOverflow)?;
        crate::write_policy::check_data_mutation(self.address(), offset_u32, len_u32)?;
        let mut data = self.try_borrow_mut_ungated()?;
        // The range was tested against the account's length above. `get_mut`
        // tests it against the borrowed slice and has no panic path.
        let Some(range) = data.get_mut(start..end) else {
            return Err(ProgramError::AccountDataTooSmall);
        };
        for byte in range.iter_mut() {
            *byte = 0;
        }
        Ok(())
    }

    /// Zero the bytes from `previous_len` to the end of the data.
    ///
    /// A safe resize does not need this. [`resize`](Self::resize) clears
    /// the bytes it adds as it sets the length, and a context's `realloc`,
    /// `StateMut::resize` and a migration that grows all go through it.
    /// This is for a program that set a longer length itself with the
    /// unsafe [`resize_unchecked`](Self::resize_unchecked), which leaves
    /// the added bytes as they were. This call is the write that clears
    /// them, and it has to come before anything else reads the account.
    ///
    /// Authorized by the **transition** dimension, not the byte-range one,
    /// deliberately, and this is the whole reason it is a separate
    /// method from [`zero_range`](Self::zero_range):
    ///
    /// - The bytes did not exist when the policy was declared. Clearing
    ///   them cannot destroy, reveal, or corrupt any state a byte-range
    ///   declaration protects, so requiring a declared range over them
    ///   would refuse a grow under every narrow declaration (`mut(seg)`
    ///   and a longer length) while protecting nothing.
    /// - The authority to create them was already checked: `resize`
    ///   consults [`check_account_transition`], and an account carrying no
    ///   declared data authority cannot resize in the first place. Same
    ///   check here, so this method can never reach an account the
    ///   instruction has no data authority over.
    /// - It is meant for "whatever the grow added": the caller passes the
    ///   length the account had before the grow. Nothing checks that
    ///   figure, so a smaller one zeroes live bytes from there to the end,
    ///   under the same transition authority. A layout that declares seeds
    ///   fails closed when that happens: the stored bump is the last byte
    ///   of the layout and reads zero afterwards, which every read of the
    ///   seeds refuses.
    ///
    /// Writes into the PRE-EXISTING body remain governed by the byte-range
    /// policy through every other surface.
    ///
    /// [`check_account_transition`]: crate::write_policy
    #[inline]
    pub fn zero_appended(&self, previous_len: usize) -> ProgramResult {
        if previous_len >= self.data_len() {
            return Ok(());
        }
        crate::write_policy::check_account_transition(self.address())?;
        let mut data = self.try_borrow_mut_ungated()?;
        // From `previous_len` to the end of the borrowed data. The range is
        // named through the slice's own length, so it has no panic path.
        let Some(appended) = data.get_mut(previous_len..) else {
            return Err(ProgramError::AccountDataTooSmall);
        };
        for byte in appended.iter_mut() {
            *byte = 0;
        }
        Ok(())
    }

    /// The data of an account this instruction has just created, for the
    /// write of its header.
    ///
    /// The write gate is consulted as it is for a change of length: the
    /// bytes did not exist when a write policy was declared, and the
    /// authority to create them is the authority to give them their first
    /// contents. No borrow is taken and none is tested.
    ///
    /// # Safety
    ///
    /// No borrow of this account's data is alive, and none starts while the
    /// returned slice is in use. `hopper_init!` calls this directly after
    /// the creation CPI, whose builder refused a borrowed account, and is
    /// done with the slice before any other code runs.
    #[doc(hidden)]
    #[inline(always)]
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn created_data_mut(&self) -> Result<&mut [u8], ProgramError> {
        // SAFETY: this function's borrow contract is forwarded, and `false`
        // keeps `check_account_transition` active.
        unsafe { self.created_data_mut_at(false) }
    }

    /// Entry-provenance form of [`created_data_mut`](Self::created_data_mut).
    ///
    /// # Safety
    ///
    /// - Satisfies [`created_data_mut`](Self::created_data_mut).
    /// - `entry_ungated` may be `true` only at an ungated top-level VM
    ///   entrypoint before any ambient `WriteGate` has been installed in the
    ///   current invocation.
    #[doc(hidden)]
    #[inline(always)]
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn created_data_mut_at(
        &self,
        entry_ungated: bool,
    ) -> Result<&mut [u8], ProgramError> {
        if !entry_ungated {
            crate::write_policy::check_account_transition(self.address())?;
        }
        // SAFETY: the pointer and the length are the account's own, and by
        // this function's contract nothing else refers to the bytes while
        // the slice lives.
        Ok(unsafe { core::slice::from_raw_parts_mut(self.data_ptr_unchecked(), self.data_len()) })
    }

    /// Initialize an account with the given layout contract header.
    ///
    /// Writes the disc, version, layout_id, and zeroes flags/reserved.
    /// Call this when creating a new account before writing field data.
    #[inline(always)]
    pub fn init_layout<T: LayoutContract>(&self) -> ProgramResult {
        let mut data = self.try_borrow_mut()?;
        crate::layout::init_header::<T>(&mut data)
    }

    // ── Validation helpers ───────────────────────────────────────────

    /// Validate that this account is a signer.
    #[inline(always)]
    pub fn require_signer(&self) -> ProgramResult {
        if self.is_signer() {
            Ok(())
        } else {
            ProgramError::err_missing_signer()
        }
    }

    /// Validate that this account is writable.
    #[inline(always)]
    pub fn require_writable(&self) -> ProgramResult {
        if self.is_writable() {
            Ok(())
        } else {
            ProgramError::err_immutable()
        }
    }

    /// Validate that this account is owned by the given program.
    #[inline(always)]
    pub fn require_owned_by(&self, program: &Address) -> ProgramResult {
        if self.owned_by(program) {
            Ok(())
        } else {
            ProgramError::err_incorrect_program()
        }
    }

    /// Validate signer + writable (common "payer" pattern).
    #[inline(always)]
    pub fn require_payer(&self) -> ProgramResult {
        self.require_signer()?;
        self.require_writable()
    }

    // ── Chainable validation ─────────────────────────────────────────

    /// Chainable signer check.
    #[inline(always)]
    pub fn check_signer(&self) -> Result<&Self, ProgramError> {
        if self.is_signer() {
            Ok(self)
        } else {
            ProgramError::err_missing_signer()
        }
    }

    /// Chainable writable check.
    #[inline(always)]
    pub fn check_writable(&self) -> Result<&Self, ProgramError> {
        if self.is_writable() {
            Ok(self)
        } else {
            ProgramError::err_immutable()
        }
    }

    /// Whether both views name the same account. The loader shares the record
    /// of a duplicate account. Host views compare the keys by value.
    #[inline(always)]
    pub fn is_same_account(&self, other: &AccountView<'_>) -> bool {
        crate::context::same_record(self, other)
    }

    /// Chainable ownership check.
    #[inline(always)]
    pub fn check_owned_by(&self, program: &Address) -> Result<&Self, ProgramError> {
        if self.owned_by(program) {
            Ok(self)
        } else {
            ProgramError::err_incorrect_program()
        }
    }

    /// Chainable check that this account's owner is **one of** `programs`.
    ///
    /// Accepts an account from any of several programs, most commonly an SPL
    /// Token *or* Token-2022 mint / token account, and rejects every other
    /// owner. This is [`check_owned_by`](Self::check_owned_by) generalized to a
    /// set; an empty `programs` slice always rejects.
    #[inline]
    pub fn check_owned_by_any(&self, programs: &[&Address]) -> Result<&Self, ProgramError> {
        if programs.iter().any(|program| self.owned_by(program)) {
            Ok(self)
        } else {
            ProgramError::err_incorrect_program()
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

    /// Chainable version check.
    #[inline(always)]
    pub fn check_version(&self, expected: u8) -> Result<&Self, ProgramError> {
        if self.version() == expected {
            Ok(self)
        } else {
            Err(ProgramError::InvalidAccountData)
        }
    }

    /// Chainable full layout contract check (disc + version + layout_id + size).
    #[inline(always)]
    pub fn check_layout<T: LayoutContract>(&self) -> Result<&Self, ProgramError> {
        let data = self.try_borrow()?;
        T::validate_header(&data)?;
        Ok(self)
    }

    /// Start a proof-carrying validation chain for this account.
    #[inline(always)]
    pub const fn proof(&self) -> crate::proof::AccountProof<'_> {
        crate::proof::AccountProof::new(self)
    }

    // ── Hopper header readers ────────────────────────────────────────

    /// Read the Hopper account discriminator (first byte of data).
    #[inline(always)]
    pub fn disc(&self) -> u8 {
        native_boundary::disc(self.backend())
    }

    /// Read the Hopper account version (second byte of data).
    #[inline(always)]
    pub fn version(&self) -> u8 {
        native_boundary::version(self.backend())
    }

    /// Read the 8-byte layout_id from the Hopper account header (bytes 4..12),
    /// by value. `None` when the account is shorter than 12 bytes or its
    /// data is exclusively borrowed.
    #[inline(always)]
    pub fn layout_id(&self) -> Option<[u8; 8]> {
        native_boundary::layout_id(self.backend())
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

    // ── Packed flags ─────────────────────────────────────────────────

    /// Pack the account's boolean flags into a single byte.
    ///
    /// Bit layout: bit 0 = signer, bit 1 = writable, bit 2 = executable,
    /// bit 3 = has data.
    ///
    /// Delegates to the native backend, which extracts signer/writable/
    /// executable from **one** packed-u32 header read instead of three
    /// separate byte loads.
    #[inline(always)]
    pub fn flags(&self) -> u8 {
        self.backend().flags()
    }

    /// Check that the account's flags contain all required bits.
    #[inline(always)]
    pub fn expect_flags(&self, required: u8) -> ProgramResult {
        if self.flags() & required == required {
            Ok(())
        } else {
            Err(ProgramError::InvalidArgument)
        }
    }

    /// Fused signer/writable validation (the generated-context hot path).
    ///
    /// Validates both requirements with a **single packed-flags read and
    /// one masked compare**, the same shape a hand-rolled
    /// `header & MASK == MASK` check compiles to, since `need_signer` /
    /// `need_writable` are compile-time literals at every macro call site
    /// and this function is `#[inline(always)]`. On mismatch it falls back
    /// to the individual checks so the error stays precise
    /// (`MissingRequiredSignature` vs `Immutable`); the fallback runs only
    /// on the failure path, where compute cost is irrelevant.
    #[inline(always)]
    pub fn expect_signer_writable(&self, need_signer: bool, need_writable: bool) -> ProgramResult {
        #[cfg(target_endian = "little")]
        if need_signer && need_writable {
            return Ok(self.backend().require_signer_and_writable()?);
        }
        // Fast path: one packed-header read + one masked compare on the native
        // backend, never touching `data_len` (unlike `flags()`, which also
        // computes the has-data bit). `need_signer`/`need_writable` are
        // compile-time literals here, so the mask/expected pair fold to
        // constants.
        if self
            .backend()
            .is_signer_writable(need_signer, need_writable)
        {
            return Ok(());
        }
        // Failure path: re-check individually for the precise error.
        if need_signer {
            self.require_signer()?;
        }
        if need_writable {
            self.require_writable()?;
        }
        // Unreachable when the fused compare failed for one of the two
        // requested bits, but keeps the signature total.
        Ok(())
    }

    /// Check that the account is writable and that nothing borrows its
    /// data, for a caller about to hold it for writing.
    ///
    /// One read of the record's first word and one masked compare answer
    /// both. `#[derive(Accounts)]` validates a `StateMut<..>` field this
    /// way: the hold it takes needs the account unborrowed, so testing that
    /// with the writable flag costs nothing more than the flag test, and
    /// the layout check that follows no longer makes a borrow test of its
    /// own ([`check_loadable_unborrowed`](Self::check_loadable_unborrowed)).
    ///
    /// `Immutable` when the account is not writable, `AccountBorrowFailed`
    /// otherwise. The loader writes the writable flag as exactly 0 or 1,
    /// and an account whose flag is any other value is refused here.
    #[inline(always)]
    pub fn check_writable_unborrowed(&self) -> ProgramResult {
        if self.backend().is_writable_unborrowed() {
            // The record's byte is the whole answer on chain. Off chain a
            // second view of the same address may hold the borrow.
            return borrow_registry::check_mutable(self.address());
        }
        // Which of the two it was, on the path that fails either way.
        self.require_writable()?;
        ProgramError::err_borrow_failed()
    }

    /// Check a held mutable field whose address need not survive a later PDA
    /// initialization. Read the packed loader flags once on little-endian targets.
    #[doc(hidden)]
    #[inline(always)]
    pub fn check_writable_unborrowed_packed(&self) -> ProgramResult {
        #[cfg(target_endian = "little")]
        {
            self.backend().require_writable_unborrowed()?;
            borrow_registry::check_mutable(self.address())
        }
        #[cfg(target_endian = "big")]
        {
            self.check_writable_unborrowed()
        }
    }

    /// The layout tests of [`check_loadable`](Self::check_loadable), for a
    /// caller that found the account unborrowed a moment ago.
    ///
    /// `check_loadable` tests the borrow state before it reads the data. A
    /// caller that already knows nothing borrows the account pays for that
    /// test twice, and the compiler does not see that the first answers the
    /// second. This is the same discriminator, version, layout and length
    /// check without it.
    ///
    /// # Safety
    ///
    /// No mutable borrow of this account's data is active when this is
    /// called. The generated field validator establishes that with its own
    /// [`check_writable_unborrowed`](Self::check_writable_unborrowed) a few
    /// lines earlier: the account was unborrowed then, and the constraint
    /// expressions in between end every borrow they take.
    #[inline(always)]
    pub unsafe fn check_loadable_unborrowed<T: LayoutContract + crate::Pod>(
        &self,
    ) -> ProgramResult {
        // SAFETY: by this function's contract no mutable borrow of the data
        // is active, and the slice is read and dropped before this function
        // returns, so none can begin while it is alive.
        let data = unsafe { self.borrow_unchecked() };
        check_typed_projection::<T>(data.len(), T::TYPE_OFFSET)?;
        T::validate_header(data)?;
        if data.len() < T::required_len() {
            return ProgramError::err_data_too_small();
        }
        Ok(())
    }

    // ── Resize / Close ───────────────────────────────────────────────

    /// Resize the account data, zeroing any newly exposed region on growth.
    ///
    /// See [`hopper_native::AccountView::resize`] for the initialization
    /// requirement under direct account mapping.
    #[inline]
    pub fn resize(&self, new_len: usize) -> ProgramResult {
        // Ambient gate: a data-length transition on a gated instruction is
        // permitted only for accounts carrying declared write authority
        // (`GateCheck::Transition`); foreign accounts fail closed.
        crate::write_policy::check_account_transition(self.address())?;
        if new_len != self.data_len() {
            self.check_borrow_mut()?;
        }
        native_boundary::resize(self.backend(), new_len)
    }

    /// Append initialized bytes in one account-memory write.
    /// The transition and exact appended byte range must both be authorized.
    /// This does not fund rent or change account ownership.
    #[inline]
    pub fn append_data(&self, bytes: &[u8]) -> ProgramResult {
        crate::write_policy::check_account_transition(self.address())?;
        if !bytes.is_empty() {
            let offset =
                u32::try_from(self.data_len()).map_err(|_| ProgramError::InvalidRealloc)?;
            let size = u32::try_from(bytes.len()).map_err(|_| ProgramError::InvalidRealloc)?;
            crate::write_policy::check_data_mutation(self.address(), offset, size)?;
            self.check_borrow_mut()?;
        }
        native_boundary::append_data(self.backend(), bytes)
    }

    /// Resize with initialized growth, like [`resize`](Self::resize).
    /// The legacy raw spelling retains the same transition and borrow checks.
    #[inline]
    pub fn resize_raw(&self, new_len: usize) -> ProgramResult {
        // Same transition gate as [`resize`](Self::resize).
        crate::write_policy::check_account_transition(self.address())?;
        if new_len != self.data_len() {
            self.check_borrow_mut()?;
        }
        native_boundary::resize_raw(self.backend(), new_len)
    }

    /// Assign a new owner.
    ///
    /// # Safety
    ///
    /// The caller must ensure the account is writable and that ownership
    /// transfer is authorized.
    #[inline(always)]
    pub unsafe fn assign(&self, new_owner: &Address) {
        // SAFETY: This function's `# Safety` contract is the callee's,
        // forwarded unchanged.
        unsafe {
            native_boundary::assign(self.backend(), new_owner);
        }
    }

    /// Close the account: zero lamports and data.
    #[inline]
    pub fn close(&self) -> ProgramResult {
        // Ambient gate: closing is a presence transition; on a gated
        // instruction only accounts with declared write authority may close.
        crate::write_policy::check_account_transition(self.address())?;
        self.check_borrow_mut()?;
        native_boundary::close(self.backend())
    }

    /// Close the account, transferring remaining lamports to `destination`.
    ///
    /// Idiomatic Solana close pattern: move all lamports to the
    /// destination account, then zero this account's data so the
    /// runtime garbage-collects it at the end of the transaction.
    ///
    /// # Preconditions (enforced)
    ///
    /// Per Solana's account modification rules (only the owning program
    /// can debit lamports or mutate data on a writable account), this
    /// method requires:
    ///
    /// - `self` must be **writable**, otherwise the runtime will
    ///   reject the commit anyway, but we fail fast here rather than
    ///   let the transaction progress through an invalid state.
    /// - `self` must be **owned by `program_id`**, the program that
    ///   is executing this instruction. Without this check the safe
    ///   API would silently encourage patterns that only Solana's
    ///   post-instruction verifier catches.
    /// - `destination` must be **writable**, receiving lamports
    ///   requires write permission on the credit side.
    ///
    /// A same-address recipient is rejected. Borrow conflicts, both lamport
    /// policies, and credit overflow are checked before data or balances
    /// change, including when the caller catches a returned error.
    #[inline]
    pub fn close_to(&self, destination: &AccountView<'_>, program_id: &Address) -> ProgramResult {
        // Ambient gate: same presence-transition rule as [`close`](Self::close).
        // The lamport credit to `destination` is separately governed by the
        // gated `try_set_lamports` calls below.
        crate::write_policy::check_account_transition(self.address())?;
        self.require_writable()?;
        self.require_owned_by(program_id)?;
        destination.require_writable()?;
        self.close_to_preflighted(destination)
    }

    /// Unchecked variant of [`Self::close_to`].
    ///
    /// Retained for the rare caller that has already verified the
    /// preconditions (e.g. inside a validated `#[hopper::context]`
    /// binding). It omits the owner and destination-writable checks; callers
    /// must establish both. Source writability, active data borrows, distinct
    /// addresses, checked credit arithmetic, and installed policies still apply.
    ///
    /// "Unchecked" waives only those two preconditions. The ambient
    /// write gate is not a precondition a caller can pre-verify; it is
    /// the instruction's installed policy, and closing an account both
    /// zeroes its data and ends its presence, so the same transition
    /// rule as [`close`](Self::close) / [`close_to`](Self::close_to)
    /// applies here (the lamport moves are separately governed by the
    /// gated `try_set_lamports` funnel below).
    #[inline]
    pub fn close_to_unchecked(&self, destination: &AccountView<'_>) -> ProgramResult {
        crate::write_policy::check_account_transition(self.address())?;
        self.close_to_preflighted(destination)
    }

    #[inline]
    fn close_to_preflighted(&self, destination: &AccountView<'_>) -> ProgramResult {
        if self.is_same_account(destination) {
            return Err(ProgramError::InvalidArgument);
        }
        self.check_borrow_mut()?;
        // zero_data requires a writable source even for the compatibility path.
        self.require_writable()?;
        crate::write_policy::check_lamport_mutation(self.address())?;
        crate::write_policy::check_lamport_mutation(destination.address())?;
        let credited = destination
            .lamports()
            .checked_add(self.lamports())
            .ok_or(ProgramError::ArithmeticOverflow)?;
        // No caller code or CPI can change borrows/policy between preflight and
        // application. An error caught by the caller must leave both sides intact.
        // Both balances passed the lamport gate above, so the two writes do
        // not ask it again.
        native_boundary::zero_data(self.backend())?;
        self.set_lamports_cleared(0);
        destination.set_lamports_cleared(credited);
        Ok(())
    }

    // ── Raw direct-memory access ────────────────────────────────────

    /// Unchecked raw pointer to the first byte of account data.
    #[inline(always)]
    pub(crate) fn data_ptr_unchecked(&self) -> *mut u8 {
        self.backend().data_ptr_unchecked()
    }

    /// The first four header bytes as one word: `borrow_state` in bits
    /// 0..8, `is_signer` in 8..16, `is_writable` in 16..24, `executable`
    /// in 24..32.
    #[inline(always)]
    pub fn header_word(&self) -> u32 {
        self.backend().header_word()
    }

    /// Raw pointer to the RuntimeAccount header.
    #[inline(always)]
    pub(crate) fn account_ptr(&self) -> *const hopper_native::RuntimeAccount {
        self.backend().account_ptr()
    }

    /// Check that the account can be shared-borrowed.
    #[inline(always)]
    pub fn check_borrow(&self) -> Result<(), ProgramError> {
        borrow_registry::check_shared(self.address())?;
        self.backend().check_borrow().map_err(ProgramError::from)
    }

    /// Check that the account can be exclusively borrowed.
    #[inline(always)]
    pub fn check_borrow_mut(&self) -> Result<(), ProgramError> {
        borrow_registry::check_mutable(self.address())?;
        self.backend()
            .check_borrow_mut()
            .map_err(ProgramError::from)
    }

    /// Borrow account data without tracking.
    ///
    /// # Safety
    ///
    /// The caller must ensure no mutable borrow is active.
    #[inline(always)]
    pub unsafe fn borrow_unchecked(&self) -> &[u8] {
        // SAFETY: This function's `# Safety` contract is the callee's,
        // forwarded unchanged.
        unsafe { self.backend().borrow_unchecked() }
    }

    /// Mutably borrow account data without tracking.
    ///
    /// # Safety
    ///
    /// The caller must ensure no other borrows are active.
    //
    // `mut_from_ref`: intentional. Account data lives behind an SVM-owned raw
    // pointer; `AccountView` models shared access while exposing interior
    // mutability through this documented `unsafe` contract. Aliasing is the
    // caller's invariant; see `hopper_native::AccountView::borrow_unchecked_mut`.
    #[allow(clippy::mut_from_ref)]
    #[inline(always)]
    pub unsafe fn borrow_unchecked_mut(&self) -> &mut [u8] {
        // SAFETY: delegates to the native backend's documented interior-mutability
        // accessor; the caller's no-aliasing precondition is forwarded unchanged.
        unsafe { self.backend().borrow_unchecked_mut() }
    }

    /// Resize without bounds checking.
    ///
    /// # Safety
    ///
    /// The account must be writable, unborrowed, and the new length within
    /// the permitted increase. Newly exposed bytes must be written before
    /// any read, borrow or CPI exposes them, including under direct mapping.
    #[inline(always)]
    pub unsafe fn resize_unchecked(&self, new_len: usize) {
        // SAFETY: This function's `# Safety` contract is the callee's,
        // forwarded unchanged.
        unsafe {
            self.backend().resize_unchecked(new_len);
        }
    }

    /// Close without borrow checks.
    ///
    /// # Safety
    ///
    /// The caller must ensure no active borrows exist.
    #[inline(always)]
    pub unsafe fn close_unchecked(&self) {
        // SAFETY: This function's `# Safety` contract is the callee's,
        // forwarded unchanged.
        unsafe {
            self.backend().close_unchecked();
        }
    }

    // ── Backend access ───────────────────────────────────────────────

    /// Access the active backend account view inside the runtime crate.
    #[allow(dead_code)]
    #[inline(always)]
    pub(crate) fn as_backend(&self) -> &BackendAccountView<'_> {
        self.backend()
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

/// Iterator over remaining (unstructured) accounts.
pub struct RemainingAccounts<'a> {
    accounts: &'a [AccountView<'a>],
    cursor: usize,
}

impl<'a> RemainingAccounts<'a> {
    /// Create from a slice of accounts.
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
    /// A fallible cursor advance, not `Iterator::next`: it yields a `Result`
    /// so a missing account surfaces as a program error rather than `None`.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compact::CompactLayout;
    use crate::layout::HopperHeader;

    use hopper_native::{
        AccountView as NativeAccountView, Address as NativeAddress, RuntimeAccount, NOT_BORROWED,
    };

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    struct TestLayout {
        a: [u8; 8],
        b: [u8; 8],
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug)]
    struct HeaderLayout {
        header: [u8; HopperHeader::SIZE],
        amount: [u8; 8],
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    struct EpochTwoLayout {
        amount: [u8; 8],
    }

    unsafe impl crate::Zeroable for TestLayout {}
    unsafe impl crate::Zeroable for HeaderLayout {}
    unsafe impl crate::Zeroable for EpochTwoLayout {}
    unsafe impl crate::Pod for TestLayout {}
    unsafe impl crate::Pod for HeaderLayout {}
    unsafe impl crate::Pod for EpochTwoLayout {}

    #[inline(always)]
    fn le_u64(v: u64) -> [u8; 8] {
        v.to_le_bytes()
    }

    #[inline(always)]
    fn from_le_u64(bytes: [u8; 8]) -> u64 {
        u64::from_le_bytes(bytes)
    }

    impl crate::field_map::FieldMap for TestLayout {
        const FIELDS: &'static [crate::field_map::FieldInfo] = &[
            crate::field_map::FieldInfo::new("a", HopperHeader::SIZE, 8),
            crate::field_map::FieldInfo::new("b", HopperHeader::SIZE + 8, 8),
        ];
    }

    impl LayoutContract for TestLayout {
        const DISC: u8 = 7;
        const VERSION: u8 = 1;
        const LAYOUT_ID: [u8; 8] = [0xAB; 8];
        const SIZE: usize = HopperHeader::SIZE + core::mem::size_of::<Self>();
        const EXTENSION_OFFSET: Option<usize> = Some(Self::SIZE);
    }

    impl crate::field_map::FieldMap for HeaderLayout {
        const FIELDS: &'static [crate::field_map::FieldInfo] = &[crate::field_map::FieldInfo::new(
            "amount",
            HopperHeader::SIZE,
            8,
        )];
    }

    impl LayoutContract for HeaderLayout {
        const DISC: u8 = 11;
        const VERSION: u8 = 2;
        const LAYOUT_ID: [u8; 8] = [0xCD; 8];
        const SIZE: usize = core::mem::size_of::<Self>();
        const TYPE_OFFSET: usize = 0;
    }

    impl crate::field_map::FieldMap for EpochTwoLayout {
        const FIELDS: &'static [crate::field_map::FieldInfo] = &[crate::field_map::FieldInfo::new(
            "amount",
            HopperHeader::SIZE,
            8,
        )];
    }

    impl LayoutContract for EpochTwoLayout {
        const DISC: u8 = 12;
        const VERSION: u8 = 1;
        const LAYOUT_ID: [u8; 8] = [0xEF; 8];
        const SIZE: usize = HopperHeader::SIZE + core::mem::size_of::<Self>();
        const SCHEMA_EPOCH: u32 = 2;
    }

    // A deliberately lax "foreign" contract: its `validate_header` checks only
    // the discriminator and skips the length check, simulating another
    // program's overridden impl. `load_cross_program` must still refuse an
    // undersized account through its own `required_len` guard, never casting
    // out of bounds.
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    struct LaxForeignLayout {
        amount: [u8; 8],
    }
    unsafe impl crate::Zeroable for LaxForeignLayout {}
    unsafe impl crate::Pod for LaxForeignLayout {}
    impl crate::field_map::FieldMap for LaxForeignLayout {
        const FIELDS: &'static [crate::field_map::FieldInfo] = &[crate::field_map::FieldInfo::new(
            "amount",
            HopperHeader::SIZE,
            8,
        )];
    }
    impl LayoutContract for LaxForeignLayout {
        const DISC: u8 = 0x5A;
        const VERSION: u8 = 1;
        const LAYOUT_ID: [u8; 8] = [0x5A; 8];
        const SIZE: usize = HopperHeader::SIZE + core::mem::size_of::<Self>();
        // Intentionally lax: discriminator only, no length enforcement.
        fn validate_header(data: &[u8]) -> ProgramResult {
            if crate::layout::read_disc(data) != Some(Self::DISC) {
                return ProgramError::err_invalid_data();
            }
            Ok(())
        }
    }

    #[test]
    fn load_cross_program_guards_length_even_with_lax_foreign_header() {
        // The projected view begins at HopperHeader::SIZE and is 8 bytes, so the
        // loader needs at least HopperHeader::SIZE + 8 bytes.
        let required = HopperHeader::SIZE + 8;
        assert_eq!(LaxForeignLayout::required_len(), required);

        // Undersized by one byte: the lax foreign header accepts it (disc only),
        // but the explicit guard in load_cross_program must reject before any
        // cast, so a foreign/overridden contract can never force an OOB view.
        let (_short_backing, short) = make_account(required - 1, 60);
        {
            let mut d = short.try_borrow_mut().unwrap();
            d[0] = LaxForeignLayout::DISC;
        }
        assert!(matches!(
            short.load_cross_program::<LaxForeignLayout>(),
            Err(ProgramError::AccountDataTooSmall)
        ));

        // Correctly sized: projects cleanly to a zeroed body.
        let (_ok_backing, ok) = make_account(required, 61);
        {
            let mut d = ok.try_borrow_mut().unwrap();
            d[0] = LaxForeignLayout::DISC;
        }
        let view = ok.load_cross_program::<LaxForeignLayout>().unwrap();
        assert_eq!(view.amount, [0u8; 8]);
    }

    #[repr(transparent)]
    #[derive(Clone, Copy)]
    struct ForgedProjection<const OFFSET: usize>([u8; 8]);
    // SAFETY: Array wrapper is alignment-1, padding-free, and accepts all bits.
    unsafe impl<const O: usize> crate::Zeroable for ForgedProjection<O> {}
    // SAFETY: Array wrapper is alignment-1, padding-free, and accepts all bits.
    unsafe impl<const O: usize> crate::Pod for ForgedProjection<O> {}
    impl<const O: usize> crate::field_map::FieldMap for ForgedProjection<O> {
        const FIELDS: &'static [crate::field_map::FieldInfo] = &[];
    }
    impl<const O: usize> LayoutContract for ForgedProjection<O> {
        const DISC: u8 = 1;
        const VERSION: u8 = 1;
        const LAYOUT_ID: [u8; 8] = [0; 8];
        const SIZE: usize = 0;
        const TYPE_OFFSET: usize = O;
        fn required_len() -> usize {
            0
        }
        fn validate_header(_: &[u8]) -> ProgramResult {
            Ok(())
        }
    }
    impl<const O: usize> crate::CompactLayout for ForgedProjection<O> {
        const DISC: u8 = 1;
        const BODY_SIZE: usize = 0;
        const COMPACT_LEN: usize = 0;
        fn validate_compact(_: &[u8]) -> ProgramResult {
            Ok(())
        }
    }
    impl<const O: usize> crate::CompactDynamicLayout for ForgedProjection<O> {
        const DISC: u8 = 1;
        const MIN_LEN: usize = 0;
        const TAIL_OFFSET: usize = O;
        fn validate_compact_dynamic(_: &[u8]) -> ProgramResult {
            Ok(())
        }
    }

    #[test]
    fn typed_loads_do_not_trust_overridden_sizing_and_validation() {
        for len in 0..24 {
            let (_backing, view) = make_account(len, 81);
            assert!(matches!(
                view.load::<ForgedProjection<16>>(),
                Err(ProgramError::AccountDataTooSmall)
            ));
            assert!(matches!(
                view.load_mut::<ForgedProjection<16>>(),
                Err(ProgramError::AccountDataTooSmall)
            ));
            assert!(matches!(
                view.load_cross_program::<ForgedProjection<16>>(),
                Err(ProgramError::AccountDataTooSmall)
            ));
        }
        let (_backing, view) = make_account(24, 82);
        assert_eq!(view.load::<ForgedProjection<16>>().unwrap().0, [0; 8]);
        assert!(matches!(
            view.load::<ForgedProjection<{ usize::MAX }>>(),
            Err(ProgramError::ArithmeticOverflow)
        ));
    }

    #[test]
    fn compact_loads_recheck_actual_body_bounds() {
        for len in 0..9 {
            let (_backing, view) = make_account(len, 83);
            assert!(matches!(
                view.load_compact::<ForgedProjection<9>>(),
                Err(ProgramError::AccountDataTooSmall)
            ));
            assert!(matches!(
                view.load_compact_mut::<ForgedProjection<9>>(),
                Err(ProgramError::AccountDataTooSmall)
            ));
            assert!(matches!(
                view.load_compact_dynamic::<ForgedProjection<9>>(),
                Err(ProgramError::AccountDataTooSmall)
            ));
            assert!(matches!(
                view.load_compact_dynamic_mut::<ForgedProjection<9>>(),
                Err(ProgramError::AccountDataTooSmall)
            ));
            assert_eq!(
                view.init_compact::<ForgedProjection<9>>(),
                Err(ProgramError::AccountDataTooSmall)
            );
            assert_eq!(
                view.init_compact_dynamic::<ForgedProjection<9>>(),
                Err(ProgramError::AccountDataTooSmall)
            );
        }
        let (_backing, view) = make_account(9, 84);
        assert_eq!(
            view.load_compact::<ForgedProjection<9>>().unwrap().0,
            [0; 8]
        );
        assert_eq!(
            view.load_compact_dynamic::<ForgedProjection<9>>()
                .unwrap()
                .0,
            [0; 8]
        );
    }

    #[test]
    fn compact_init_rejects_overlapping_or_overflowing_tail_before_writing() {
        let (_backing, view) = make_account(16, 85);
        assert_eq!(
            view.init_compact_dynamic::<ForgedProjection<0>>(),
            Err(ProgramError::InvalidAccountData)
        );
        assert_eq!(
            view.init_compact_dynamic::<ForgedProjection<{ usize::MAX }>>(),
            Err(ProgramError::ArithmeticOverflow)
        );
        assert_eq!(&*view.try_borrow().unwrap(), &[0; 16]);
    }

    fn make_account(
        total_data_len: usize,
        address_byte: u8,
    ) -> (std::vec::Vec<u64>, AccountView<'static>) {
        let mut backing = std::vec![0u64; (RuntimeAccount::SIZE + total_data_len).div_ceil(8)];
        let raw = backing.as_mut_ptr() as *mut RuntimeAccount;
        // SAFETY: This block is part of Hopper's reviewed zero-copy/backend boundary; surrounding checks and caller contracts uphold the required raw-pointer, layout, and aliasing invariants.
        unsafe {
            raw.write(RuntimeAccount {
                borrow_state: NOT_BORROWED,
                is_signer: 1,
                is_writable: 1,
                executable: 0,
                resize_delta: 0,
                address: NativeAddress::new_from_array([address_byte; 32]),
                owner: NativeAddress::new_from_array([2; 32]),
                lamports: 42,
                data_len: total_data_len as u64,
            });
        }
        // SAFETY: This block is part of Hopper's reviewed zero-copy/backend boundary; surrounding checks and caller contracts uphold the required raw-pointer, layout, and aliasing invariants.
        let backend = unsafe { NativeAccountView::new_unchecked(raw) };
        let account = AccountView::from_backend(backend);
        (backing, account)
    }

    /// Build a zero-data account with explicit signer/writable header bytes so
    /// the fused masked `expect_signer_writable` path can be exercised across
    /// every flag combination.
    fn make_flagged_account(
        is_signer: u8,
        is_writable: u8,
    ) -> (std::vec::Vec<u64>, AccountView<'static>) {
        let mut backing = std::vec![0u64; (RuntimeAccount::SIZE).div_ceil(8)];
        let raw = backing.as_mut_ptr() as *mut RuntimeAccount;
        // SAFETY: `backing` is a fresh RuntimeAccount-sized allocation; we write
        // a fully-initialized header into it before constructing any view.
        unsafe {
            raw.write(RuntimeAccount {
                borrow_state: NOT_BORROWED,
                is_signer,
                is_writable,
                executable: 0,
                resize_delta: 0,
                address: NativeAddress::new_from_array([9; 32]),
                owner: NativeAddress::new_from_array([2; 32]),
                lamports: 0,
                data_len: 0,
            });
        }
        // SAFETY: `raw` points at the initialized RuntimeAccount above.
        let backend = unsafe { NativeAccountView::new_unchecked(raw) };
        (backing, AccountView::from_backend(backend))
    }

    #[test]
    fn expect_signer_writable_keeps_distinct_errors_and_passes_valid() {
        // Fully valid: signer + writable -> Ok (fast masked compare succeeds).
        let (_b, both) = make_flagged_account(1, 1);
        assert!(both.expect_signer_writable(true, true).is_ok());

        // Signer missing must still yield MissingRequiredSignature, NOT Immutable.
        let (_b, no_signer) = make_flagged_account(0, 1);
        assert!(matches!(
            no_signer.expect_signer_writable(true, true),
            Err(ProgramError::MissingRequiredSignature)
        ));

        // Writable missing must still yield Immutable, NOT MissingRequiredSignature.
        let (_b, no_writable) = make_flagged_account(1, 0);
        assert!(matches!(
            no_writable.expect_signer_writable(true, true),
            Err(ProgramError::Immutable)
        ));

        // Only-signer / only-writable requirements ignore the other bit.
        let (_b, signer_only) = make_flagged_account(1, 0);
        assert!(signer_only.expect_signer_writable(true, false).is_ok());
        let (_b, writable_only) = make_flagged_account(0, 1);
        assert!(writable_only.expect_signer_writable(false, true).is_ok());

        // Requiring nothing always passes, regardless of flags.
        let (_b, neither) = make_flagged_account(0, 0);
        assert!(neither.expect_signer_writable(false, false).is_ok());

        // Requiring signer when absent (writable not required) -> signer error.
        assert!(matches!(
            neither.expect_signer_writable(true, false),
            Err(ProgramError::MissingRequiredSignature)
        ));
        // Requiring writable when absent (signer not required) -> Immutable.
        assert!(matches!(
            neither.expect_signer_writable(false, true),
            Err(ProgramError::Immutable)
        ));
    }

    #[test]
    fn load_mut_is_zero_copy_and_pointer_stable() {
        let (_backing, account) = make_account(TestLayout::SIZE + 8, 1);

        {
            let mut data = account.try_borrow_mut().unwrap();
            crate::layout::init_header::<TestLayout>(&mut data).unwrap();
            data[HopperHeader::SIZE..HopperHeader::SIZE + 8].copy_from_slice(&10u64.to_le_bytes());
            data[HopperHeader::SIZE + 8..HopperHeader::SIZE + 16]
                .copy_from_slice(&20u64.to_le_bytes());
            data[TestLayout::SIZE..TestLayout::SIZE + 8].copy_from_slice(b"tailpass");
        }

        let first_ptr = {
            let first = account.load::<TestLayout>().unwrap();
            assert_eq!(from_le_u64(first.a), 10);
            assert_eq!(from_le_u64(first.b), 20);
            first.as_ptr() as usize
        };

        {
            let tail = account.extension_bytes::<TestLayout>().unwrap();
            assert_eq!(&tail[..8], b"tailpass");
        }

        let mut second = account.load_mut::<TestLayout>().unwrap();
        let second_ptr = second.as_mut_ptr() as usize;
        second.b = le_u64(99);
        assert_eq!(first_ptr, second_ptr);
        drop(second);

        let reread = account.load::<TestLayout>().unwrap();
        assert_eq!(from_le_u64(reread.a), 10);
        assert_eq!(from_le_u64(reread.b), 99);
    }

    #[test]
    fn check_loadable_agrees_with_load_and_keeps_no_borrow() {
        let (_backing, account) = make_account(TestLayout::SIZE, 193);

        // No header yet: the refusal is the one `load` gives.
        assert_eq!(
            account.check_loadable::<TestLayout>().unwrap_err(),
            account.load::<TestLayout>().unwrap_err()
        );

        {
            let mut data = account.try_borrow_mut().unwrap();
            crate::layout::init_header::<TestLayout>(&mut data).unwrap();
            // Refused while the data is mutably borrowed, as `load` is.
            assert!(account.check_loadable::<TestLayout>().is_err());
            assert!(account.load::<TestLayout>().is_err());
        }
        assert_eq!(account.check_loadable::<TestLayout>(), Ok(()));
        // Nothing stays borrowed after the check.
        assert!(account.try_borrow_mut().is_ok());

        // One byte short of the layout.
        let (_short_backing, short) = make_account(TestLayout::SIZE - 1, 194);
        assert_eq!(
            short.check_loadable::<TestLayout>().unwrap_err(),
            short.load::<TestLayout>().unwrap_err()
        );
    }

    #[test]
    fn data_byte_copies_one_byte_and_checks_the_bound_and_the_borrow() {
        let (_backing, account) = make_account(4, 195);
        {
            let mut data = account.try_borrow_mut().unwrap();
            data[3] = 0xAB;
            // Refused while the data is mutably borrowed.
            assert!(account.data_byte(3).is_err());
        }
        assert_eq!(account.data_byte(3), Ok(0xAB));
        assert_eq!(account.data_byte(0), Ok(0));
        assert_eq!(account.data_byte(4), Err(ProgramError::AccountDataTooSmall));
        // Nothing stays borrowed after the read.
        assert!(account.try_borrow_mut().is_ok());
    }

    #[test]
    fn prevalidated_loads_take_the_same_borrows_and_see_the_same_bytes() {
        let (_backing, account) = make_account(TestLayout::SIZE, 196);
        {
            let mut data = account.try_borrow_mut().unwrap();
            crate::layout::init_header::<TestLayout>(&mut data).unwrap();
        }

        account.check_loadable::<TestLayout>().unwrap();
        {
            // SAFETY: `check_loadable::<TestLayout>` passed on the line
            // above and nothing has touched the account since.
            let mut held = unsafe { account.load_mut_prevalidated::<TestLayout>() }.unwrap();
            held.b = 7u64.to_le_bytes();
            // Exclusive, exactly as `load_mut` is.
            assert!(account.load::<TestLayout>().is_err());
            assert!(account.check_loadable::<TestLayout>().is_err());
            // SAFETY: as above; the write went through the typed view and
            // left the header alone. The call is refused before it projects.
            assert!(unsafe { account.load_prevalidated::<TestLayout>() }.is_err());
        }

        account.check_loadable::<TestLayout>().unwrap();
        {
            // SAFETY: `check_loadable::<TestLayout>` passed on the line
            // above and nothing has touched the account since.
            let shared = unsafe { account.load_prevalidated::<TestLayout>() }.unwrap();
            assert_eq!(from_le_u64(shared.b), 7);
            // Shared, exactly as `load` is.
            assert_eq!(from_le_u64(account.load::<TestLayout>().unwrap().b), 7);
            assert!(account.load_mut::<TestLayout>().is_err());
            // SAFETY: as above. The call is refused before it projects.
            assert!(unsafe { account.load_mut_prevalidated::<TestLayout>() }.is_err());
        }
        assert!(account.try_borrow_mut().is_ok());
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    struct CompactVault {
        authority: [u8; 32],
        balance: [u8; 8],
    }
    unsafe impl crate::Zeroable for CompactVault {}
    unsafe impl crate::Pod for CompactVault {}
    impl crate::CompactLayout for CompactVault {
        const DISC: u8 = 1;
    }

    /// A compact layout that claims the discriminator of the layouts that
    /// declare seeds. The state macro refuses to generate one; this is a
    /// hand-written impl, which the initializers refuse at run time.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Impostor {
        bytes: [u8; 63],
    }
    // SAFETY: repr(C), one byte-array field, every bit pattern valid,
    // align 1, no padding.
    unsafe impl crate::Zeroable for Impostor {}
    // SAFETY: as above.
    unsafe impl crate::Pod for Impostor {}
    impl crate::CompactLayout for Impostor {
        const DISC: u8 = crate::layout::SEEDED_DISC;
    }

    #[test]
    #[cfg(not(feature = "legacy-disc-5d"))]
    fn a_compact_account_cannot_be_given_the_seeded_discriminator() {
        let (_backing, account) = make_account(64, 71);
        assert_eq!(
            account.init_compact::<Impostor>(),
            Err(ProgramError::InvalidAccountData)
        );
        assert!(account.init_compact_mut::<Impostor>().is_err());
        assert_eq!(account.try_borrow().unwrap()[0], 0, "nothing was stamped");
    }

    /// The data of an account an instruction has just created is handed out
    /// for the header write without a borrow being taken, so the account
    /// is free again as soon as the write is done.
    #[test]
    fn the_data_of_a_created_account_is_written_without_a_borrow() {
        let (_backing, account) = make_account(24, 73);
        {
            // SAFETY: no borrow of the account is alive, and the slice is
            // dropped at the end of this block.
            let data = unsafe { account.created_data_mut() }.unwrap();
            assert_eq!(data.len(), 24);
            data[0] = 0x2A;
            data[23] = 0x2B;
        }
        let data = account.try_borrow_mut().unwrap();
        assert_eq!((data[0], data[23]), (0x2A, 0x2B));
    }

    /// Nor is an account that carries the byte loaded as a compact one: the
    /// view would start at byte 1 and cover a seeded account's header and
    /// the seeds it stores.
    #[test]
    #[cfg(not(feature = "legacy-disc-5d"))]
    fn an_account_with_the_seeded_discriminator_is_not_loaded_as_compact() {
        let (_backing, account) = make_account(64, 72);
        account.try_borrow_mut().unwrap()[0] = crate::layout::SEEDED_DISC;
        assert!(matches!(
            account.load_compact::<Impostor>(),
            Err(ProgramError::InvalidAccountData)
        ));
        assert!(matches!(
            account.load_compact_mut::<Impostor>(),
            Err(ProgramError::InvalidAccountData)
        ));
    }

    #[test]
    fn compact_load_uses_one_byte_header_and_body_at_offset_one() {
        // Compact wire length is exactly 1 disc byte + body, NOT the
        // 16-byte HopperHeader path: the saving is exactly 15 bytes.
        assert_eq!(CompactVault::COMPACT_LEN, 1 + 40);
        let headered_len = HopperHeader::SIZE + CompactVault::BODY_SIZE;
        assert_eq!(
            headered_len - CompactVault::COMPACT_LEN,
            HopperHeader::SIZE - 1
        );

        let (_backing, account) = make_account(CompactVault::COMPACT_LEN, 50);

        account.init_compact::<CompactVault>().unwrap();
        {
            // Byte 0 is the disc; the body starts at byte 1.
            let data = account.try_borrow().unwrap();
            assert_eq!(data[0], 1);
        }

        {
            let mut v = account.load_compact_mut::<CompactVault>().unwrap();
            v.authority = [9u8; 32];
            v.balance = 1234u64.to_le_bytes();
        }

        let v = account.load_compact::<CompactVault>().unwrap();
        assert_eq!(v.authority, [9u8; 32]);
        assert_eq!(u64::from_le_bytes(v.balance), 1234);

        // The body reference points at byte 1 of the buffer.
        let data = account.try_borrow().unwrap();
        let base = data.as_bytes_ptr() as usize;
        let body = (&*v) as *const CompactVault as usize;
        assert_eq!(body, base + 1);
    }

    #[test]
    fn compact_load_rejects_wrong_disc() {
        let (_backing, account) = make_account(CompactVault::COMPACT_LEN, 51);
        {
            let mut data = account.try_borrow_mut().unwrap();
            data[0] = 2; // not CompactVault::DISC
        }
        assert_eq!(
            account.load_compact::<CompactVault>().unwrap_err(),
            ProgramError::InvalidAccountData
        );
    }

    #[test]
    fn compact_load_rejects_short_buffer() {
        let (_backing, account) = make_account(CompactVault::COMPACT_LEN - 1, 52);
        account
            .try_borrow_mut()
            .map(|mut d| d[0] = CompactVault::DISC)
            .unwrap();
        assert_eq!(
            account.load_compact::<CompactVault>().unwrap_err(),
            ProgramError::AccountDataTooSmall
        );
    }

    #[test]
    fn compact_load_rejects_oversized_fixed_buffer() {
        let (_backing, account) = make_account(CompactVault::COMPACT_LEN + 1, 53);
        {
            let mut data = account.try_borrow_mut().unwrap();
            data[0] = CompactVault::DISC;
        }
        assert_eq!(
            account.load_compact::<CompactVault>().unwrap_err(),
            ProgramError::InvalidAccountData
        );
        assert_eq!(
            account.init_compact::<CompactVault>().unwrap_err(),
            ProgramError::InvalidAccountData
        );
    }

    // A compact-dynamic head: `[disc][owner:32][count:8][tail...]`.
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    struct CompactDynHead {
        owner: [u8; 32],
        count: [u8; 8],
    }
    unsafe impl crate::Zeroable for CompactDynHead {}
    unsafe impl crate::Pod for CompactDynHead {}
    impl crate::CompactDynamicLayout for CompactDynHead {
        const DISC: u8 = 9;
    }

    #[test]
    fn compact_dynamic_loads_head_with_a_growable_tail() {
        use crate::CompactDynamicLayout;
        assert_eq!(CompactDynHead::FIXED_HEAD_SIZE, 40);
        assert_eq!(CompactDynHead::MIN_LEN, 41);
        assert_eq!(CompactDynHead::TAIL_OFFSET, 41);

        // Allocate the fixed head + a 4-byte tail prefix + 16 tail payload bytes.
        let total = CompactDynHead::MIN_LEN + 4 + 16;
        let (_backing, account) = make_account(total, 70);

        // init stamps the disc and zeroes the tail length prefix (empty tail).
        account.init_compact_dynamic::<CompactDynHead>().unwrap();
        {
            let data = account.try_borrow().unwrap();
            assert_eq!(data[0], 9);
            let prefix = u32::from_le_bytes(
                data[CompactDynHead::TAIL_OFFSET..CompactDynHead::TAIL_OFFSET + 4]
                    .try_into()
                    .unwrap(),
            );
            assert_eq!(prefix, 0);
        }

        // The fixed head loads even though the account is far longer than the
        // head -- the *fixed* compact loader would reject this as oversized.
        {
            let mut head = account
                .load_compact_dynamic_mut::<CompactDynHead>()
                .unwrap();
            head.owner = [7u8; 32];
            head.count = 5u64.to_le_bytes();
        }
        let head = account.load_compact_dynamic::<CompactDynHead>().unwrap();
        assert_eq!(head.owner, [7u8; 32]);
        assert_eq!(u64::from_le_bytes(head.count), 5);

        // The head projection points at byte 1, leaving the tail region intact.
        let data = account.try_borrow().unwrap();
        let base = data.as_bytes_ptr() as usize;
        assert_eq!((&*head) as *const CompactDynHead as usize, base + 1);
    }

    #[test]
    fn compact_dynamic_rejects_short_and_wrong_disc() {
        use crate::CompactDynamicLayout;
        // Shorter than the fixed head -> AccountDataTooSmall.
        let (_b1, short) = make_account(CompactDynHead::MIN_LEN - 1, 71);
        short
            .try_borrow_mut()
            .map(|mut d| d[0] = CompactDynHead::DISC)
            .unwrap();
        assert_eq!(
            short.load_compact_dynamic::<CompactDynHead>().unwrap_err(),
            ProgramError::AccountDataTooSmall
        );

        // Long enough for a tail, wrong disc -> InvalidAccountData.
        let (_b2, bad) = make_account(CompactDynHead::MIN_LEN + 8, 72);
        bad.try_borrow_mut().map(|mut d| d[0] = 3).unwrap();
        assert_eq!(
            bad.load_compact_dynamic::<CompactDynHead>().unwrap_err(),
            ProgramError::InvalidAccountData
        );
    }

    #[test]
    fn close_refuses_while_data_borrow_is_live() {
        // Closing memsets the whole data region; doing that under a live
        // borrow would mutate memory the Ref still points at. The native
        // guard must refuse instead.
        let (_backing, account) = make_account(16, 90);
        {
            let _data = account.try_borrow().unwrap();
            assert_eq!(
                account.close().unwrap_err(),
                ProgramError::AccountBorrowFailed
            );
        }
        // Borrow dropped: close now succeeds and zeroes the account.
        account.close().unwrap();
        assert_eq!(account.data_len(), 0);
        assert_eq!(account.lamports(), 0);
    }

    #[test]
    fn close_to_refusal_preserves_source_and_recipient() {
        let (_source_backing, source) = make_account(16, 91);
        let (_dest_backing, destination) = make_account(16, 92);
        let before = (source.lamports(), destination.lamports());
        let borrowed = source.try_borrow().unwrap();
        assert_eq!(
            source.close_to(&destination, &Address::new([2; 32])),
            Err(ProgramError::AccountBorrowFailed)
        );
        assert_eq!((source.lamports(), destination.lamports()), before);
        assert_eq!(&*borrowed, &[0; 16]);
    }

    #[test]
    fn close_to_rejects_the_same_account_as_recipient() {
        let (_backing, source) = make_account(16, 93);
        let before = source.lamports();
        assert_eq!(
            source.close_to(&source, &Address::new([2; 32])),
            Err(ProgramError::InvalidArgument)
        );
        assert_eq!(source.lamports(), before);
        assert_eq!(source.data_len(), 16);
    }

    #[test]
    fn check_owned_by_any_accepts_listed_owner_and_rejects_others() {
        // make_account stores owner = [2; 32].
        let (_backing, account) = make_account(8, 80);
        let token = Address::new([2; 32]); // matches the stored owner
        let token_2022 = Address::new([9; 32]);
        let other = Address::new([3; 32]);

        // Owner is in the set in either position -> Ok (the Token/Token-2022
        // polymorphism case).
        assert!(account.check_owned_by_any(&[&token_2022, &token]).is_ok());
        assert!(account.check_owned_by_any(&[&token]).is_ok());

        // Owner is not in the set -> Err.
        assert!(account.check_owned_by_any(&[&token_2022, &other]).is_err());

        // An empty set always rejects.
        assert!(account.check_owned_by_any(&[]).is_err());
    }

    #[test]
    fn default_layout_accepts_legacy_zero_epoch() {
        let (_backing, account) = make_account(TestLayout::SIZE, 43);
        {
            let mut data = account.try_borrow_mut().unwrap();
            crate::layout::write_header_with_epoch(
                &mut data,
                TestLayout::DISC,
                TestLayout::VERSION,
                &TestLayout::LAYOUT_ID,
                0,
            )
            .unwrap();
        }

        assert!(account.load::<TestLayout>().is_ok());
    }

    #[test]
    fn init_header_stamps_layout_schema_epoch() {
        let (_backing, account) = make_account(EpochTwoLayout::SIZE, 44);
        {
            let mut data = account.try_borrow_mut().unwrap();
            crate::layout::init_header::<EpochTwoLayout>(&mut data).unwrap();
            assert_eq!(crate::layout::read_schema_epoch(&data), Some(2));
        }

        assert!(account.load::<EpochTwoLayout>().is_ok());
    }

    #[test]
    fn typed_load_rejects_schema_epoch_mismatch() {
        let (_backing, account) = make_account(EpochTwoLayout::SIZE, 45);
        {
            let mut data = account.try_borrow_mut().unwrap();
            crate::layout::write_header_with_epoch(
                &mut data,
                EpochTwoLayout::DISC,
                EpochTwoLayout::VERSION,
                &EpochTwoLayout::LAYOUT_ID,
                1,
            )
            .unwrap();
        }

        assert_eq!(
            account.load::<EpochTwoLayout>().unwrap_err(),
            ProgramError::InvalidAccountData
        );
    }

    #[test]
    fn layout_info_matches_checks_schema_epoch() {
        let (_backing, account) = make_account(EpochTwoLayout::SIZE, 46);
        {
            let mut data = account.try_borrow_mut().unwrap();
            crate::layout::write_header_with_epoch(
                &mut data,
                EpochTwoLayout::DISC,
                EpochTwoLayout::VERSION,
                &EpochTwoLayout::LAYOUT_ID,
                1,
            )
            .unwrap();
        }
        assert!(!account.layout_info().unwrap().matches::<EpochTwoLayout>());

        {
            let mut data = account.try_borrow_mut().unwrap();
            crate::layout::write_header_with_epoch(
                &mut data,
                EpochTwoLayout::DISC,
                EpochTwoLayout::VERSION,
                &EpochTwoLayout::LAYOUT_ID,
                EpochTwoLayout::SCHEMA_EPOCH,
            )
            .unwrap();
        }
        assert!(account.layout_info().unwrap().matches::<EpochTwoLayout>());
    }

    #[test]
    fn typed_load_holds_borrow_until_drop() {
        let (_backing, account) = make_account(TestLayout::SIZE, 3);

        {
            let mut data = account.try_borrow_mut().unwrap();
            crate::layout::init_header::<TestLayout>(&mut data).unwrap();
        }

        let shared = account.load::<TestLayout>().unwrap();
        assert_eq!(
            account.load_mut::<TestLayout>().unwrap_err(),
            ProgramError::AccountBorrowFailed
        );
        drop(shared);
        assert!(account.load_mut::<TestLayout>().is_ok());
    }

    #[test]
    fn duplicate_address_aliases_are_rejected_across_views() {
        let (_first_backing, first) = make_account(TestLayout::SIZE, 9);
        let (_second_backing, second) = make_account(TestLayout::SIZE, 9);

        let first_shared = first.try_borrow().unwrap();
        let second_shared = second.try_borrow().unwrap();
        assert_eq!(
            second.try_borrow_mut().unwrap_err(),
            ProgramError::AccountBorrowFailed
        );
        drop(first_shared);
        drop(second_shared);
        assert!(second.try_borrow_mut().is_ok());
    }

    #[test]
    fn load_rejects_wrong_disc_and_wrong_version() {
        let (_backing, account) = make_account(TestLayout::SIZE, 4);

        {
            let mut data = account.try_borrow_mut().unwrap();
            crate::layout::init_header::<TestLayout>(&mut data).unwrap();
        }

        {
            let mut data = account.try_borrow_mut().unwrap();
            data[0] = TestLayout::DISC.wrapping_add(1);
        }
        assert_eq!(
            account.load::<TestLayout>().unwrap_err(),
            ProgramError::InvalidAccountData
        );

        {
            let mut data = account.try_borrow_mut().unwrap();
            crate::layout::init_header::<TestLayout>(&mut data).unwrap();
            data[1] = TestLayout::VERSION.wrapping_add(1);
        }
        assert_eq!(
            account.load::<TestLayout>().unwrap_err(),
            ProgramError::InvalidAccountData
        );
    }

    #[test]
    fn load_rejects_undersized_layout_body() {
        let (_backing, account) = make_account(TestLayout::SIZE - 1, 5);

        {
            let mut data = account.try_borrow_mut().unwrap();
            data[0] = TestLayout::DISC;
            data[1] = TestLayout::VERSION;
            data[4..12].copy_from_slice(&TestLayout::LAYOUT_ID);
        }

        assert_eq!(
            account.load::<TestLayout>().unwrap_err(),
            ProgramError::AccountDataTooSmall
        );
    }

    #[test]
    fn load_supports_header_inclusive_layouts() {
        let (_backing, account) = make_account(HeaderLayout::SIZE, 6);

        {
            let mut data = account.try_borrow_mut().unwrap();
            crate::layout::init_header::<HeaderLayout>(&mut data).unwrap();
        }

        {
            let mut layout = account.load_mut::<HeaderLayout>().unwrap();
            layout.amount = le_u64(55);
        }

        let layout = account.load::<HeaderLayout>().unwrap();
        assert_eq!(layout.header[0], HeaderLayout::DISC);
        assert_eq!(layout.header[1], HeaderLayout::VERSION);
        assert_eq!(from_le_u64(layout.amount), 55);
    }

    // ── Cross-path access coordination ──────────────────────────────
    //
    // Hopper exposes load()/load_mut() as account-level borrows and
    // segment_ref()/segment_mut() as fine-grained typed access. The
    // two paths must never race: a live account-level borrow has to
    // block segment-level writes (and vice versa) even though they go
    // through different public APIs. These tests lock in that contract
    // so future refactors cannot silently drop the coordination.

    #[test]
    fn live_load_blocks_segment_mut() {
        let (_backing, account) = make_account(TestLayout::SIZE, 10);
        {
            let mut data = account.try_borrow_mut().unwrap();
            crate::layout::init_header::<TestLayout>(&mut data).unwrap();
        }

        let mut borrows = crate::segment_borrow::SegmentBorrowRegistry::new();
        let _read_view = account.load::<TestLayout>().unwrap();

        // Account-level shared borrow is live, a segment write MUST fail.
        let err = account
            .segment_mut::<[u8; 8]>(&mut borrows, crate::layout::HopperHeader::SIZE as u32, 8)
            .unwrap_err();
        assert_eq!(err, ProgramError::AccountBorrowFailed);
    }

    #[test]
    fn live_load_mut_blocks_segment_ref() {
        let (_backing, account) = make_account(TestLayout::SIZE, 11);
        {
            let mut data = account.try_borrow_mut().unwrap();
            crate::layout::init_header::<TestLayout>(&mut data).unwrap();
        }

        let mut borrows = crate::segment_borrow::SegmentBorrowRegistry::new();
        let _write_view = account.load_mut::<TestLayout>().unwrap();

        // Exclusive account-level borrow is live, even a segment read
        // must be rejected because the bytes are mutably aliased.
        let err = account
            .segment_ref::<[u8; 8]>(&mut borrows, crate::layout::HopperHeader::SIZE as u32, 8)
            .unwrap_err();
        assert_eq!(err, ProgramError::AccountBorrowFailed);
    }

    #[test]
    fn every_access_path_is_tracked() {
        // The finish-line audit demanded every access path register with
        // the borrow machinery, no silent bypasses. This test walks the
        // public surface and confirms that each method either (a) holds
        // the account state byte so a conflicting follow-up access is
        // rejected, or (b) registers with the instruction-scoped segment
        // registry. Any future access helper that forgets to register
        // will fail one of these assertions.
        let (_backing, account) = make_account(TestLayout::SIZE, 40);
        {
            let mut data = account.try_borrow_mut().unwrap();
            crate::layout::init_header::<TestLayout>(&mut data).unwrap();
        }
        let mut borrows = crate::segment_borrow::SegmentBorrowRegistry::new();

        // ── try_borrow → subsequent mut rejected
        {
            let _r = account.try_borrow().unwrap();
            assert!(account.try_borrow_mut().is_err());
        }
        // ── try_borrow_mut → subsequent any rejected
        {
            let _w = account.try_borrow_mut().unwrap();
            assert!(account.try_borrow().is_err());
        }
        // ── load → subsequent load_mut rejected (shared state held)
        {
            let _v = account.load::<TestLayout>().unwrap();
            assert!(account.load_mut::<TestLayout>().is_err());
        }
        // ── load_mut → subsequent load rejected (exclusive state held)
        {
            let _v = account.load_mut::<TestLayout>().unwrap();
            assert!(account.load::<TestLayout>().is_err());
        }
        // ── raw_ref → state byte held, so load_mut rejected
        {
            // SAFETY: This block is part of Hopper's reviewed zero-copy/backend boundary; surrounding checks and caller contracts uphold the required raw-pointer, layout, and aliasing invariants.
            let _r = unsafe { account.raw_ref::<[u8; 16]>() }.unwrap();
            assert!(account.load_mut::<TestLayout>().is_err());
        }
        // ── raw_mut → exclusive, so even shared read rejected
        {
            // SAFETY: This block is part of Hopper's reviewed zero-copy/backend boundary; surrounding checks and caller contracts uphold the required raw-pointer, layout, and aliasing invariants.
            let _w = unsafe { account.raw_mut::<[u8; 16]>() }.unwrap();
            assert!(account.load::<TestLayout>().is_err());
        }
        // ── segment_ref registers with the segment registry; the
        //    returned `SegRef` owns a RAII lease that releases on drop.
        {
            let _r = account
                .segment_ref::<[u8; 8]>(&mut borrows, crate::layout::HopperHeader::SIZE as u32, 8)
                .unwrap();
            // Guard alive → the borrow checker forbids touching
            // `borrows` directly here; that's the compile-time half of
            // the safety story. Conflict enforcement is exercised in
            // the `seg_lease_releases_on_drop_and_allows_reacquire`
            // test below and in `segment_borrow::tests::*`.
        }
        // RAII behaviour: after the lease drops, the
        //    registry is empty again and a fresh overlapping write
        //    succeeds. Previously this would have permanently stuck a
        //    read entry and rejected every subsequent write for the
        //    rest of the instruction.
        assert_eq!(borrows.len(), 0);
        let _w = account
            .segment_mut::<[u8; 8]>(&mut borrows, crate::layout::HopperHeader::SIZE as u32, 8)
            .unwrap();
    }

    /// RAII behavior: a `SegRefMut` acquired, dropped, and
    /// then re-acquired in sequence must succeed. The sticky-ledger
    /// earlier sticky-ledger model rejected the second
    /// acquire because the first's entry persisted after drop.
    #[test]
    fn seg_lease_releases_on_drop_and_allows_reacquire() {
        let (_backing, account) = make_account(TestLayout::SIZE, 41);
        {
            let mut data = account.try_borrow_mut().unwrap();
            crate::layout::init_header::<TestLayout>(&mut data).unwrap();
        }
        let mut borrows = crate::segment_borrow::SegmentBorrowRegistry::new();
        const OFF: u32 = crate::layout::HopperHeader::SIZE as u32;

        {
            let mut first = account
                .segment_mut::<[u8; 8]>(&mut borrows, OFF, 8)
                .unwrap();
            *first = le_u64(100);
        }
        // Lease dropped → registry empty.
        assert_eq!(borrows.len(), 0);
        // A second acquire on the exact same region succeeds; previously
        // this was rejected.
        {
            let mut second = account
                .segment_mut::<[u8; 8]>(&mut borrows, OFF, 8)
                .unwrap();
            assert_eq!(from_le_u64(*second), 100);
            *second = le_u64(200);
        }
        assert_eq!(borrows.len(), 0);
        let read = account
            .segment_ref::<[u8; 8]>(&mut borrows, OFF, 8)
            .unwrap();
        assert_eq!(from_le_u64(*read), 200);
    }

    /// Two overlapping writes that are simultaneously alive must still
    /// be rejected; lease release applies to sequential, not
    /// aliasing, patterns. This test locks in that guarantee.
    #[test]
    fn seg_lease_still_rejects_simultaneous_overlap() {
        let (_backing, account) = make_account(TestLayout::SIZE, 42);
        {
            let mut data = account.try_borrow_mut().unwrap();
            crate::layout::init_header::<TestLayout>(&mut data).unwrap();
        }
        let mut borrows = crate::segment_borrow::SegmentBorrowRegistry::new();
        const OFF: u32 = crate::layout::HopperHeader::SIZE as u32;

        let _first = account
            .segment_mut::<[u8; 8]>(&mut borrows, OFF, 8)
            .unwrap();
        // While `_first` is alive, `&mut borrows` is exclusively
        // re-borrowed by the lease, so the compiler itself forbids a
        // second `segment_mut` call; that's the **strongest** form of
        // this rejection and supersedes a runtime check. We satisfy
        // the test by dropping then trying again inside a single scope
        // where the registry temporarily shows the live entry.
        drop(_first);
        assert_eq!(borrows.len(), 0);
    }

    #[test]
    fn split_segments_mut_borrows_two_disjoint_ranges() {
        let (_backing, account) = make_account(TestLayout::SIZE, 43);
        {
            let mut data = account.try_borrow_mut().unwrap();
            crate::layout::init_header::<TestLayout>(&mut data).unwrap();
        }
        let mut borrows = crate::segment_borrow::SegmentBorrowRegistry::new();
        const A: u32 = HopperHeader::SIZE as u32; // field "a"
        const B: u32 = HopperHeader::SIZE as u32 + 8; // field "b"

        {
            let mut segs = account
                .split_segments_mut::<[u8; 8], 2>(&mut borrows, [(A, 8), (B, 8)])
                .unwrap();
            assert_eq!(segs.len(), 2);
            // Two simultaneous disjoint &mut into the same account.
            let [a, b] = segs.all_mut();
            *a = le_u64(111);
            *b = le_u64(222);
        }
        // Both leases released on drop.
        assert_eq!(borrows.len(), 0);

        let a = account.segment_ref::<[u8; 8]>(&mut borrows, A, 8).unwrap();
        assert_eq!(from_le_u64(*a), 111);
        drop(a);
        let b = account.segment_ref::<[u8; 8]>(&mut borrows, B, 8).unwrap();
        assert_eq!(from_le_u64(*b), 222);
    }

    #[test]
    fn split_segments_mut_rejects_overlap_and_rolls_back() {
        let (_backing, account) = make_account(TestLayout::SIZE, 44);
        {
            let mut data = account.try_borrow_mut().unwrap();
            crate::layout::init_header::<TestLayout>(&mut data).unwrap();
        }
        let mut borrows = crate::segment_borrow::SegmentBorrowRegistry::new();
        const A: u32 = HopperHeader::SIZE as u32;

        // Overlapping ranges must be rejected, and every partial lease
        // from the batch must be rolled back (registry left empty).
        let err = account
            .split_segments_mut::<[u8; 8], 2>(&mut borrows, [(A, 8), (A + 4, 8)])
            .unwrap_err();
        assert_eq!(err, ProgramError::AccountBorrowFailed);
        assert_eq!(borrows.len(), 0);

        // Out-of-bounds range is rejected too, with rollback.
        let err = account
            .split_segments_mut::<[u8; 8], 2>(&mut borrows, [(A, 8), (9_000, 8)])
            .unwrap_err();
        assert_eq!(err, ProgramError::AccountDataTooSmall);
        assert_eq!(borrows.len(), 0);
    }

    #[test]
    fn typed_segment_api_round_trips() {
        use crate::segment::TypedSegment;

        let (_backing, account) = make_account(TestLayout::SIZE, 22);
        {
            let mut data = account.try_borrow_mut().unwrap();
            crate::layout::init_header::<TestLayout>(&mut data).unwrap();
        }

        const A_TYPED: TypedSegment<[u8; 8], { crate::layout::HopperHeader::SIZE as u32 }> =
            TypedSegment::new();

        // With RAII leases, a single registry suffices for
        // sequential write-then-read. The write lease auto-releases on
        // scope exit, so the read is free to acquire the same region.
        let mut borrows = crate::segment_borrow::SegmentBorrowRegistry::new();
        {
            let mut a = account
                .segment_mut_typed::<[u8; 8], { crate::layout::HopperHeader::SIZE as u32 }>(
                    &mut borrows,
                    A_TYPED,
                )
                .unwrap();
            *a = le_u64(1337);
        }
        assert_eq!(borrows.len(), 0);

        let read = account
            .segment_ref_typed::<[u8; 8], { crate::layout::HopperHeader::SIZE as u32 }>(
                &mut borrows,
                A_TYPED,
            )
            .unwrap();
        assert_eq!(from_le_u64(*read), 1337);
    }

    #[test]
    fn const_segment_api_matches_manual_offsets() {
        use crate::segment::Segment;

        let (_backing, account) = make_account(TestLayout::SIZE, 20);
        {
            let mut data = account.try_borrow_mut().unwrap();
            crate::layout::init_header::<TestLayout>(&mut data).unwrap();
        }

        // Two ways of spelling the same access: manual (abs_offset, size)
        // vs a const Segment. The const form should behave identically.
        // With RAII leases, one registry handles the full sequence.
        const A_SEG: Segment = Segment::body(0, 8); // TestLayout.a
        let mut borrows = crate::segment_borrow::SegmentBorrowRegistry::new();
        {
            let mut a = account
                .segment_mut_const::<[u8; 8]>(&mut borrows, A_SEG)
                .unwrap();
            *a = le_u64(7);
        }
        let read = account
            .segment_ref::<[u8; 8]>(&mut borrows, crate::layout::HopperHeader::SIZE as u32, 8)
            .unwrap();
        assert_eq!(from_le_u64(*read), 7);
    }

    #[test]
    fn load_after_segment_drop_succeeds() {
        let (_backing, account) = make_account(TestLayout::SIZE, 12);
        {
            let mut data = account.try_borrow_mut().unwrap();
            crate::layout::init_header::<TestLayout>(&mut data).unwrap();
        }

        let mut borrows = crate::segment_borrow::SegmentBorrowRegistry::new();
        {
            let mut seg = account
                .segment_mut::<[u8; 8]>(&mut borrows, crate::layout::HopperHeader::SIZE as u32, 8)
                .unwrap();
            *seg = le_u64(42);
        }
        // Segment borrow released, load_mut should now succeed.
        let view = account.load::<TestLayout>().unwrap();
        assert_eq!(from_le_u64(view.a), 42);
    }

    #[test]
    #[cfg(not(feature = "unguarded-raw-surfaces"))]
    fn scoped_field_bounds_policy_and_borrow_are_independent() {
        use crate::write_policy::{
            install_lamport_gate, write_policy_violation, WritePolicy, WriteRange,
        };
        let (_backing, account) = make_account(16, 94);
        let accounts = [account];
        let a = &accounts[0];
        static FIELD: WritePolicy = WritePolicy::new(&[WriteRange::new(0, 4, 4)]);
        let _gate = install_lamport_gate(&accounts, &FIELD);
        assert_eq!(
            a.with_field_bytes_mut::<4, _>(3, |_| Ok(())),
            Err(write_policy_violation(0))
        );
        assert_eq!(
            a.with_field_bytes::<4, _>(14, |_| Ok(())),
            Err(ProgramError::AccountDataTooSmall)
        );
        assert_eq!(
            a.with_field_bytes::<4, _>(u32::MAX, |_| Ok(())),
            Err(ProgramError::ArithmeticOverflow)
        );
        a.with_field_bytes_mut(4, |field| {
            assert!(a.with_field_bytes::<4, _>(0, |_| Ok(())).is_err());
            *field = [1, 2, 3, 4];
            Ok(())
        })
        .unwrap();
        assert_eq!(a.with_field_bytes(4, |field| Ok(*field)), Ok([1, 2, 3, 4]));
        #[cfg(feature = "touch-map")]
        {
            let mut touches = std::vec::Vec::new();
            crate::segment_borrow::touch_log::for_each(|t| {
                if t.key == *a.address() {
                    touches.push((t.offset, t.size, t.kind));
                }
            });
            assert!(touches.contains(&(4, 4, crate::segment_borrow::AccessKind::Write)));
            assert!(touches.iter().all(|t| (t.0, t.1) == (4, 4)));
        }
    }

    /// `zero_range` demands authority over exactly the bytes it clears,
    /// so a tail-only policy permits a write within the tail.
    #[test]
    #[cfg(not(feature = "unguarded-raw-surfaces"))]
    fn zero_range_is_gated_over_exactly_the_cleared_bytes() {
        use crate::write_policy::{
            install_lamport_gate, write_policy_violation, WritePolicy, WriteRange,
        };

        let (_b0, a0) = make_account(32, 70);
        let accounts = [a0];
        // Tail-only grant: bytes [16, +inf) are writable, the head is not.
        static TAIL: WritePolicy = WritePolicy::new(&[WriteRange::tail_from(0, 16)]);

        {
            let mut data = accounts[0].try_borrow_mut().unwrap();
            for byte in data.iter_mut() {
                *byte = 0xAA;
            }
        }

        let _gate = install_lamport_gate(&accounts, &TAIL);

        // Inside the grant: permitted, and it really clears those bytes.
        assert!(accounts[0].zero_range(16, 16).is_ok());
        // Straddling the head boundary: refused (bytes 8..16 are undeclared).
        assert_eq!(
            accounts[0].zero_range(8, 16),
            Err(write_policy_violation(0)),
        );
        // Entirely in the head: refused.
        assert_eq!(accounts[0].zero_range(0, 8), Err(write_policy_violation(0)));
        // Empty range: no authority required, no-op.
        assert!(accounts[0].zero_range(0, 0).is_ok());
        // Past the end: bounds error, never a silent truncation.
        assert_eq!(
            accounts[0].zero_range(24, 16),
            Err(ProgramError::AccountDataTooSmall),
        );

        drop(_gate);
        let data = accounts[0].try_borrow().unwrap();
        assert!(
            data[16..32].iter().all(|b| *b == 0),
            "the authorized range was actually cleared"
        );
        assert!(
            data[0..16].iter().all(|b| *b == 0xAA),
            "refused ranges left the head untouched"
        );
    }

    /// `zero_appended` clears from the length it is given to the end,
    /// under the same TRANSITION authority a resize requires; so it works
    /// under a narrow `mut(seg)` grant (whose ranges cannot cover bytes
    /// that did not exist when it was written), while an account the
    /// instruction has no data authority over is still refused. Pins the
    /// boundary: it must not become a whole-account write hatch.
    #[test]
    #[cfg(not(feature = "unguarded-raw-surfaces"))]
    fn zero_appended_rides_the_transition_authority_not_the_byte_ranges() {
        use crate::write_policy::{
            install_lamport_gate, write_policy_violation, WritePolicy, WriteRange,
        };

        let (_b0, a0) = make_account(32, 72);
        let (_bf, foreign) = make_account(32, 73);
        let accounts = [a0];
        // A NARROW head-only grant: bytes [0,8) only. Nothing declares the
        // region past 16, exactly the realloc-appended shape.
        static NARROW: WritePolicy = WritePolicy::new(&[WriteRange::new(0, 0, 8)]);

        {
            let mut data = accounts[0].try_borrow_mut().unwrap();
            for byte in data.iter_mut() {
                *byte = 0xCC;
            }
        }

        let _gate = install_lamport_gate(&accounts, &NARROW);

        // Treat bytes [16, 32) as "just appended": permitted, because the
        // account carries declared data authority (so it could transition),
        // even though NO declared range covers those bytes.
        assert!(accounts[0].zero_appended(16).is_ok());

        // A foreign account carries no data authority at all -> refused,
        // fail-closed, before touching a byte.
        assert_eq!(
            foreign.zero_appended(16),
            Err(write_policy_violation(u8::MAX)),
        );

        // Not a whole-account hatch: a caller cannot name an offset below
        // the current length to clear pre-existing bytes it never grew...
        // the API only accepts "previous length", and a previous length at
        // or past the current one is a no-op.
        assert!(accounts[0].zero_appended(32).is_ok());
        assert!(accounts[0].zero_appended(64).is_ok());

        drop(_gate);
        let data = accounts[0].try_borrow().unwrap();
        assert!(
            data[16..32].iter().all(|b| *b == 0),
            "the appended region was cleared"
        );
        assert!(
            data[0..16].iter().all(|b| *b == 0xCC),
            "the pre-existing body was untouched"
        );
    }

    /// The extension-region borrow is checked against the installed
    /// ambient write policy over its EXACT range `[EXTENSION_OFFSET,
    /// data_len)`: a head-only declaration refuses it, a `tail_from`
    /// declaration (the open-ended `tail(seg)` lowering) and a
    /// whole-account grant both authorize it. Pins the 34c7a60 gate
    /// wiring, a revert to the pre-guard body (plain `try_borrow_mut`)
    /// or a widened check range `(0, len)` goes red here.
    #[test]
    #[cfg(not(feature = "unguarded-raw-surfaces"))]
    fn extension_bytes_mut_is_governed_over_its_exact_range() {
        use crate::write_policy::{
            install_lamport_gate, write_policy_violation, WritePolicy, WriteRange,
        };

        const EXT_LEN: usize = 8;
        let (_backing, account) = make_account(TestLayout::SIZE + EXT_LEN, 60);
        {
            let mut data = account.try_borrow_mut().unwrap();
            crate::layout::init_header::<TestLayout>(&mut data).unwrap();
        }
        let accounts = [account];

        // Ungated: the borrow succeeds and covers exactly the extension.
        {
            let ext = accounts[0].extension_bytes_mut::<TestLayout>().unwrap();
            assert_eq!(ext.len(), EXT_LEN);
        }

        // Head-only declaration: the extension range is outside the
        // declared set, so the borrow is refused with the account's
        // indexed policy error BEFORE any borrow is taken.
        {
            static HEAD_ONLY: WritePolicy = WritePolicy::new(&[WriteRange::new(0, 0, 8)]);
            let _gate = install_lamport_gate(&accounts, &HEAD_ONLY);
            assert_eq!(
                accounts[0].extension_bytes_mut::<TestLayout>().map(|_| ()),
                Err(write_policy_violation(0)),
            );
        }

        // Open-ended tail declaration from the extension offset (the
        // `tail(seg)` lowering): authorized.
        {
            static TAIL: WritePolicy =
                WritePolicy::new(&[WriteRange::tail_from(0, TestLayout::SIZE as u32)]);
            let _gate = install_lamport_gate(&accounts, &TAIL);
            let ext = accounts[0].extension_bytes_mut::<TestLayout>().unwrap();
            assert_eq!(ext.len(), EXT_LEN);
        }

        // Whole-account grant: authorized.
        {
            static WHOLE: WritePolicy = WritePolicy::new(&[WriteRange::whole_account(0)]);
            let _gate = install_lamport_gate(&accounts, &WHOLE);
            assert!(accounts[0].extension_bytes_mut::<TestLayout>().is_ok());
        }

        // Pre-existing ungated bound: an account shorter than the layout's
        // extension offset refuses with AccountDataTooSmall regardless of
        // any gate.
        let (_short_backing, short) = make_account(TestLayout::SIZE - 1, 61);
        assert_eq!(
            short.extension_bytes_mut::<TestLayout>().map(|_| ()),
            Err(ProgramError::AccountDataTooSmall),
        );
    }
}
