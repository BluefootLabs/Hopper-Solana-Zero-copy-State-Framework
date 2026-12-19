//! Stack-allocated variable-length CPI builder.
//!
//! The `hopper_runtime::cpi::invoke_signed::<N>` family is const-generic over
//! the account count and serves CPI shapes known at compile time. [`DynCpi`]
//! covers shapes whose account count or data length is determined while the
//! instruction is being built, including:
//!
//! - Aggregators that invoke the same program with a runtime-
//!   decided account count (fanout fee routers, batch settlement
//!   cranks).
//! - Forwarders that pass through the caller's remaining accounts
//!   after splicing in a known prefix. A relay that passes a run of
//!   accounts through unchanged is cheaper with
//!   [`cpi::forward`](crate::cpi::forward), which does one pass and keeps
//!   no deduplicated set.
//! - Generic instruction builders that construct the data buffer
//!   byte-by-byte from user input (priority-fee overrides, optional
//!   bump seeds) and do not know the final length until build time.
//!
//! The builder has compile-time capacities, `MAX_ACCTS` and `MAX_DATA`, and
//! stores both buffers inline. [`DynCpi::push_account`] and
//! [`DynCpi::push_data`] return `ProgramError::InvalidArgument` before a write
//! that would exceed those capacities. Account insertion preserves the ordered
//! meta list while maintaining a pubkey-deduplicated account-info projection.
//! [`DynCpi::invoke_signed`] accepts Hopper's typed [`Signer`] values for PDA
//! signer seeds.

use core::mem::MaybeUninit;

use crate::instruction::{CpiAccount, InstructionAccount, InstructionView, Signer};
use crate::{
    account::AccountView, address::Address, context::same_record, error::ProgramError,
    result::ProgramResult,
};

/// The largest capacity whose loops carry the capacity as a second bound.
///
/// A builder this small is usually a plan with constant roles. A loop with
/// an exit at a fixed count is one the compiler unrolls, and then it folds
/// every lookup whose position it knows. Binding an 8-role plan costs 40
/// compute units more without that exit. A larger builder is filled at run
/// time and is not unrolled. The second test would run on every entry there
/// and fold nothing, so it is compiled out.
const UNROLLED_CAPACITY: usize = 8;

/// Variable-length CPI builder with compile-time stack capacity.
///
/// `MAX_ACCTS` is the upper bound on the number of `AccountMeta`
/// entries. `MAX_DATA` is the upper bound on the instruction data
/// byte count. Exceeding either returns an error; nothing panics.
///
/// Use when the CPI shape is not known at compile time. For
/// statically-shaped CPIs, prefer `cpi::invoke_signed::<N>` which
/// avoids the two bounds entirely.
pub struct DynCpi<'a, const MAX_ACCTS: usize, const MAX_DATA: usize> {
    program_id: &'a Address,
    // Per-push (meta) storage: one slot per `push_account`, order and
    // duplicates preserved; this is the ordered meta list the callee sees.
    accounts: [MaybeUninit<&'a AccountView<'a>>; MAX_ACCTS],
    // Two privilege bits and the first info's push index in one word.
    // Only the initialized prefix is read; there is no flag-array clear.
    meta_plan: [MaybeUninit<u16>; MAX_ACCTS],
    account_count: usize,
    // One word per unique info: the first push index in bits 2..16,
    // with the OR of its writable and signer flags in the low two bits.
    // Only the prefix ending at info_count contains live entries.
    info_plan: [u16; MAX_ACCTS],
    info_count: usize,
    duplicate_writable: bool,
    data: [MaybeUninit<u8>; MAX_DATA],
    data_len: usize,
}

impl<'a, const MAX_ACCTS: usize, const MAX_DATA: usize> DynCpi<'a, MAX_ACCTS, MAX_DATA> {
    /// The second loop bound of a small builder, see [`UNROLLED_CAPACITY`].
    /// Always true for a larger one, where it compiles to nothing.
    #[inline(always)]
    const fn in_small_capacity(position: usize) -> bool {
        MAX_ACCTS > UNROLLED_CAPACITY || position < MAX_ACCTS
    }

    /// Start a new dynamic CPI against the given program.
    #[inline]
    pub fn new(program_id: &'a Address) -> Self {
        Self {
            program_id,
            accounts: [const { MaybeUninit::uninit() }; MAX_ACCTS],
            meta_plan: [const { MaybeUninit::uninit() }; MAX_ACCTS],
            account_count: 0,
            info_plan: [0u16; MAX_ACCTS],
            info_count: 0,
            duplicate_writable: false,
            data: [const { MaybeUninit::uninit() }; MAX_DATA],
            data_len: 0,
        }
    }

    /// Append one account meta. The `writable` and `signer` flags
    /// are carried through to the emitted CPI instruction.
    ///
    /// Each call appends one *meta*. Order and duplicates are preserved because
    /// the callee reads accounts positionally. In parallel, the builder folds
    /// the account into a deduplicated *info* set keyed by pubkey: pushing
    /// an address already present does **not** allocate a second info slot,
    /// it reuses the existing one and OR-merges the writable/signer flags.
    /// Repeated metas for the same address therefore share one account-info at
    /// submit time. See [`Self::info_count`].
    ///
    /// Returns `Err(ProgramError::InvalidArgument)` when the builder
    /// is already at `MAX_ACCTS` capacity (or the packed index limit of
    /// 16,384 metas, well above the runtime's account ceiling).
    #[inline]
    pub fn push_account(
        &mut self,
        account: &'a AccountView<'a>,
        writable: bool,
        signer: bool,
    ) -> ProgramResult {
        // Fourteen index bits suffice well beyond the runtime's CPI
        // account ceiling. Reject before narrowing or writing a slot.
        if self.account_count >= MAX_ACCTS || self.account_count > (u16::MAX >> 2) as usize {
            return Err(ProgramError::InvalidArgument);
        }
        let idx = self.account_count;
        self.accounts[idx] = MaybeUninit::new(account);
        let flags = (writable as u16) | ((signer as u16) << 1);

        // Loader aliases share a record. Compare record identity on-chain;
        // the host path compares public keys, including separate fixtures.
        //
        // The lookups below are unchecked. A checked index compiles a panic
        // that prints the index, and that one message links about 5 KB of
        // number formatting into every program that builds a call this way.
        // Only this function moves the two counts, and it keeps
        // `info_count <= account_count`.
        debug_assert!(self.info_count <= idx);
        let mut k = 0;
        let mut merged = false;
        while k < self.info_count {
            // No push passes the capacity, so this never returns. It is the
            // exit with a fixed count that `UNROLLED_CAPACITY` describes,
            // and it has to leave by its own way: joined to the loop test,
            // the two are merged into one test against a minimum.
            if !Self::in_small_capacity(k) {
                return Err(ProgramError::InvalidArgument);
            }
            // SAFETY: `k < info_count <= account_count`, and the capacity
            // check above holds `account_count` below `MAX_ACCTS`.
            let word = unsafe { *self.info_plan.get_unchecked(k) };
            // SAFETY: the representative index in each live info entry
            // names an account initialized by an earlier push.
            let existing = unsafe {
                self.accounts
                    .get_unchecked((word >> 2) as usize)
                    .assume_init()
            };
            if same_record(existing, account) {
                self.meta_plan[idx] = MaybeUninit::new((word & !3) | flags);
                self.duplicate_writable |= word & flags & 1 != 0;
                // SAFETY: the entry read at the top of this iteration.
                unsafe { *self.info_plan.get_unchecked_mut(k) = word | flags };
                merged = true;
                break;
            }
            k += 1;
        }
        if !merged {
            let word = ((idx as u16) << 2) | flags;
            // SAFETY: `info_count <= account_count`, which is `idx`, and
            // the capacity check above holds `idx` below `MAX_ACCTS`.
            unsafe { *self.info_plan.get_unchecked_mut(self.info_count) = word };
            self.meta_plan[idx] = MaybeUninit::new(word);
            self.info_count = self.info_count.wrapping_add(1);
        }

        self.account_count = self.account_count.wrapping_add(1);
        Ok(())
    }

    /// Append the given bytes to the instruction data buffer.
    ///
    /// Returns `Err(ProgramError::InvalidArgument)` when the buffer
    /// does not have room for the full slice. The append is
    /// all-or-nothing; a partial write does not happen.
    #[inline]
    pub fn push_data(&mut self, bytes: &[u8]) -> ProgramResult {
        if self.data_len.saturating_add(bytes.len()) > MAX_DATA {
            return Err(ProgramError::InvalidArgument);
        }
        let Some(dst) = self
            .data
            .get_mut(self.data_len..)
            .and_then(|rest| rest.get_mut(..bytes.len()))
        else {
            return Err(ProgramError::InvalidArgument);
        };
        for (slot, b) in dst.iter_mut().zip(bytes) {
            *slot = MaybeUninit::new(*b);
        }
        self.data_len = self.data_len.wrapping_add(bytes.len());
        Ok(())
    }

    /// Append one byte. Sugar for programs that build instruction
    /// data one discriminator + one argument at a time.
    #[inline]
    pub fn push_byte(&mut self, byte: u8) -> ProgramResult {
        self.push_data(core::slice::from_ref(&byte))
    }

    /// Append the little-endian encoding of a `u64`. Covers the
    /// most common arg shape (lamports, timestamps, flags).
    #[inline]
    pub fn push_u64_le(&mut self, value: u64) -> ProgramResult {
        self.push_data(&value.to_le_bytes())
    }

    /// Append a 32-byte pubkey.
    #[inline]
    pub fn push_pubkey(&mut self, address: &Address) -> ProgramResult {
        self.push_data(address.as_array())
    }

    /// Current account (meta) count, one per `push_account`, including
    /// duplicates. This is the length of the ordered meta list the callee
    /// sees, *not* the deduped info count (see [`Self::info_count`]).
    #[inline(always)]
    pub const fn account_count(&self) -> usize {
        self.account_count
    }

    /// Number of *unique* account-infos after SIMD-0339 pubkey dedup.
    ///
    /// This is `<= account_count()`, and is exactly the count of
    /// account-infos handed to the syscall at submit time. Pushing the same
    /// address twice leaves this unchanged.
    #[inline(always)]
    pub const fn info_count(&self) -> usize {
        self.info_count
    }

    /// The `k`-th deduplicated account-info: its view plus the OR-merged
    /// `(writable, signer)` privilege across every occurrence. Returns
    /// `None` for `k >= info_count()`.
    ///
    /// Infos are in first-occurrence (push) order, so `dedup_info(0)` is the
    /// account whose first push came first.
    #[inline]
    pub fn dedup_info(&self, k: usize) -> Option<(&'a AccountView<'a>, bool, bool)> {
        if k >= self.info_count {
            return None;
        }
        let word = self.info_plan[k];
        // SAFETY: the live info entry names an initialized account.
        let view = unsafe { self.accounts[(word >> 2) as usize].assume_init() };
        Some((view, word & 1 != 0, word & 2 != 0))
    }

    /// Program id this dynamic CPI targets.
    #[inline(always)]
    pub const fn program_id(&self) -> &Address {
        self.program_id
    }

    /// Current data length.
    #[inline(always)]
    pub const fn data_len(&self) -> usize {
        self.data_len
    }

    /// Borrow the finalized data buffer. Useful for tests that
    /// want to inspect the wire bytes without actually submitting
    /// the CPI.
    #[inline]
    pub fn data(&self) -> &[u8] {
        // SAFETY: Every mutator writes a byte before it advances `data_len`,
        // so the first `data_len` bytes of the buffer are initialized.
        unsafe { core::slice::from_raw_parts(self.data.as_ptr() as *const u8, self.data_len) }
    }

    /// The pushed account views, in push order.
    #[inline]
    pub fn account_views(&self) -> &[&'a AccountView<'a>] {
        // SAFETY: slots `0..account_count` were initialized by
        // `push_account`, and we expose exactly that prefix.
        unsafe {
            core::slice::from_raw_parts(
                self.accounts.as_ptr() as *const &'a AccountView<'a>,
                self.account_count,
            )
        }
    }

    /// Borrow the original projection when every meta has a distinct info.
    /// Only the alias case needs a separate list of account references.
    #[inline(always)]
    fn with_info_projection<R>(&self, f: impl FnOnce(&[&'a AccountView<'a>]) -> R) -> R {
        let views = self.account_views();
        if self.info_count == views.len() {
            f(views)
        } else {
            self.with_dedup_infos(views, f)
        }
    }

    #[inline(never)]
    fn with_dedup_infos<R>(
        &self,
        views: &[&'a AccountView<'a>],
        f: impl FnOnce(&[&'a AccountView<'a>]) -> R,
    ) -> R {
        let mut infos = [const { MaybeUninit::<&'a AccountView<'a>>::uninit() }; MAX_ACCTS];
        debug_assert!(views.len() == self.account_count);
        for (slot, word) in infos
            .iter_mut()
            .zip(self.info_plan.iter())
            .take(self.info_count)
        {
            // SAFETY: a live info entry names the push that first brought
            // its account, and `views` holds every push in order.
            slot.write(unsafe { *views.get_unchecked((*word >> 2) as usize) });
        }
        // SAFETY: `info_count` is at most `MAX_ACCTS`, so the loop
        // initialized exactly the exposed prefix. The projection remains
        // in this frame until the closure returns.
        let infos = unsafe {
            core::slice::from_raw_parts(
                infos.as_ptr().cast::<&'a AccountView<'a>>(),
                self.info_count,
            )
        };
        f(infos)
    }

    /// Submit the built CPI (no PDA signers).
    ///
    /// Equivalent to [`invoke_signed`](Self::invoke_signed) with an
    /// empty signer set.
    #[inline]
    pub fn invoke(&self) -> ProgramResult {
        self.invoke_signed(&[])
    }

    /// Invoke using borrowed instruction bytes instead of the internal buffer.
    /// The account topology is reused and no instruction-data copy is needed.
    /// The SVM enforces its instruction-data limit independently of MAX_DATA.
    #[inline]
    pub fn invoke_with_data(&self, data: &[u8]) -> ProgramResult {
        self.invoke_signed_with_data(data, &[])
    }

    /// Submit the built CPI with the given PDA signer seeds.
    ///
    /// Preserves the full ordered meta list and deduplicated account-info
    /// list. The builder retains their correspondence and duplicate-writable
    /// result at insertion. Submission checks current privileges, live
    /// borrows and delegation permission without another address search.
    /// The SVM still resolves any supplied PDA signer authority.
    #[inline]
    pub fn invoke_signed(&self, signers: &[Signer<'_, '_>]) -> ProgramResult {
        self.invoke_signed_with_data(self.data(), signers)
    }

    /// Invoke the same account topology with borrowed bytes and PDA signers.
    #[inline]
    pub fn invoke_signed_with_data(
        &self,
        data: &[u8],
        signers: &[Signer<'_, '_>],
    ) -> ProgramResult {
        self.invoke_data_inner::<false>(data, signers)
    }

    /// Invoke with intentional repeated writable roles, preserving meta order.
    ///
    /// The caller must establish that the callee's account contract permits
    /// aliases. All live privilege, borrow and delegation checks still run.
    #[inline]
    pub fn invoke_signed_with_data_allow_aliases(
        &self,
        data: &[u8],
        signers: &[Signer<'_, '_>],
    ) -> ProgramResult {
        self.invoke_data_inner::<true>(data, signers)
    }

    #[inline(always)]
    fn invoke_data_inner<const ALLOW_ALIASES: bool>(
        &self,
        data: &[u8],
        signers: &[Signer<'_, '_>],
    ) -> ProgramResult {
        // Preserve the general deduplicated path's error precedence.
        if !ALLOW_ALIASES && self.duplicate_writable {
            return Err(ProgramError::AccountBorrowFailed);
        }
        let views = self.account_views();
        let count = views.len();

        // Check each ordered meta against its first info. Borrow state and
        // privileges are current, not cached from insertion. The lookups
        // are unchecked for the reason given in `push_account`.
        let mut metas: [MaybeUninit<InstructionAccount<'a>>; MAX_ACCTS] =
            [const { MaybeUninit::uninit() }; MAX_ACCTS];
        let mut i = 0;
        while i < count {
            // The fixed-count exit of a small builder, as in `push_account`.
            if !Self::in_small_capacity(i) {
                return Err(ProgramError::InvalidArgument);
            }
            // SAFETY: `count` is `account_count`, at most `MAX_ACCTS`, and
            // every push initializes its mapping before advancing it.
            let plan = unsafe { self.meta_plan.get_unchecked(i).assume_init() };
            // SAFETY: a mapping names its own push or an earlier one, so
            // the index is at most `i`, a position in `views`.
            let info = unsafe { *views.get_unchecked((plan >> 2) as usize) };
            let writable = plan & 1 != 0;
            let signer = plan & 2 != 0;
            check_live_meta(info, writable, signer, !signers.is_empty())?;
            let meta = InstructionAccount::new(views[i].address(), writable, signer);
            // SAFETY: `i < count`, and `count` is at most `MAX_ACCTS`.
            unsafe { *metas.get_unchecked_mut(i) = MaybeUninit::new(meta) };
            i += 1;
        }
        // SAFETY: slots `0..count` were initialized by the loop above.
        let metas_slice = unsafe {
            core::slice::from_raw_parts(metas.as_ptr() as *const InstructionAccount<'a>, count)
        };
        let instruction = InstructionView {
            program_id: self.program_id,
            data,
            accounts: metas_slice,
        };

        // Run the gate after the complete privilege and borrow pass.
        check_delegation(metas_slice)?;

        self.with_info_projection(|infos| {
            // SAFETY: insertion establishes address correspondence and the
            // deduplicated info set; this call checked each meta against its
            // representative and checked delegation. Repeated writable roles
            // are either refused or explicitly permitted by the caller.
            // No user code runs between validation and the synchronous syscall.
            unsafe { crate::cpi::submit_deduped::<MAX_ACCTS>(&instruction, infos, signers) }
        })
    }

    /// Materialize immutable CPI metadata once and reuse it inside a closure.
    ///
    /// Only live privilege, borrow and delegation checks and the fresh ABI
    /// account records are needed on each invocation. Keeping the metadata
    /// in this frame avoids returning or copying a large stack object.
    #[inline(never)]
    pub fn with_prepared<R>(
        &self,
        f: impl FnOnce(&PreparedCpi<'_, 'a, MAX_ACCTS>) -> Result<R, ProgramError>,
    ) -> Result<R, ProgramError> {
        self.prepare_inner::<false, R>(f)
    }

    /// Prepare a callee contract that intentionally repeats writable roles.
    ///
    /// Repeated metas remain positional; account infos are deduplicated.
    /// The caller is responsible for the callee's alias semantics. Each
    /// invocation still validates current privileges, borrows and delegation.
    #[inline(never)]
    pub fn with_prepared_allow_aliases<R>(
        &self,
        f: impl FnOnce(&PreparedCpi<'_, 'a, MAX_ACCTS>) -> Result<R, ProgramError>,
    ) -> Result<R, ProgramError> {
        self.prepare_inner::<true, R>(f)
    }

    #[inline(always)]
    fn prepare_inner<const ALLOW_ALIASES: bool, R>(
        &self,
        f: impl FnOnce(&PreparedCpi<'_, 'a, MAX_ACCTS>) -> Result<R, ProgramError>,
    ) -> Result<R, ProgramError> {
        if !ALLOW_ALIASES && self.duplicate_writable {
            return Err(ProgramError::AccountBorrowFailed);
        }
        let views = self.account_views();
        let count = views.len();
        let mut metas = [const { MaybeUninit::<InstructionAccount<'a>>::uninit() }; MAX_ACCTS];
        for (i, view) in views.iter().enumerate() {
            // SAFETY: push_account initializes the corresponding plan entry
            // before extending the exposed view prefix.
            let plan = unsafe { self.meta_plan[i].assume_init() };
            metas[i].write(InstructionAccount::new(
                view.address(),
                plan & 1 != 0,
                plan & 2 != 0,
            ));
        }
        // SAFETY: both the meta buffer and the retained plan have the
        // initialized prefix described by the view count.
        let (metas, plan) = unsafe {
            (
                core::slice::from_raw_parts(metas.as_ptr().cast::<InstructionAccount<'a>>(), count),
                core::slice::from_raw_parts(self.meta_plan.as_ptr().cast::<u16>(), count),
            )
        };
        self.with_info_projection(|infos| {
            f(&PreparedCpi {
                program_id: self.program_id,
                views,
                metas,
                infos,
                plan,
            })
        })
    }
}

/// Check current privileges and borrows in the original meta order.
#[inline(always)]
fn check_live_meta(
    info: &AccountView<'_>,
    writable: bool,
    signer: bool,
    pda_signs: bool,
) -> ProgramResult {
    if signer && !info.is_signer() && !pda_signs {
        return Err(ProgramError::MissingRequiredSignature);
    }
    if writable {
        if !info.is_writable() {
            return Err(ProgramError::Immutable);
        }
        info.check_borrow_mut()
    } else {
        info.check_borrow()
    }
}

#[inline(always)]
fn check_delegation(metas: &[InstructionAccount<'_>]) -> ProgramResult {
    if crate::write_policy::lamport_gate_active() {
        for meta in metas {
            if meta.is_writable {
                crate::write_policy::check_lamport_delegation(meta.address)?;
            }
        }
    }
    Ok(())
}

/// One ordered CPI role selected by a slot in the caller's account slice.
///
/// The source slot and requested privileges fit in two bytes. This is a
/// selector, not proof that two different slots refer to different accounts.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CpiRole(u16);

impl CpiRole {
    /// Select a source slot and the exact privileges to request.
    #[inline(always)]
    pub const fn new(slot: u8, writable: bool, signer: bool) -> Self {
        Self(((slot as u16) << 2) | (writable as u16) | ((signer as u16) << 1))
    }

    /// Source account index.
    #[inline(always)]
    pub const fn slot(self) -> usize {
        ((self.0 >> 2) & 0xff) as usize
    }

    /// An optional caller role must be present, rather than contain the
    /// executing program's absent-account sentinel.
    #[inline(always)]
    pub const fn requires_presence(self) -> bool {
        self.0 & (1 << 10) != 0
    }

    /// Whether this role requests write access.
    #[inline(always)]
    pub const fn is_writable(self) -> bool {
        self.0 & 1 != 0
    }

    /// Whether this role requests a signature.
    #[inline(always)]
    pub const fn is_signer(self) -> bool {
        self.0 & 2 != 0
    }
}

/// A named source slot generated from an account context.
///
/// The slot is relative to the context whose selector set contains it.
/// Constructing a role does not grant privileges: the live CPI checks
/// and the instruction's write policy still apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CpiSlot {
    slot: usize,
    optional: bool,
}

impl CpiSlot {
    /// Construct a source selector. Generated contexts supply these from
    /// their flattened account offsets.
    #[doc(hidden)]
    #[inline(always)]
    pub const fn new(slot: usize, optional: bool) -> Self {
        Self { slot, optional }
    }

    /// Select exact callee privileges. The source slot must fit the
    /// transaction's eight-bit account-index space.
    #[inline(always)]
    pub const fn role(self, writable: bool, signer: bool) -> CpiRole {
        assert!(self.slot <= u8::MAX as usize, "CPI role slot exceeds u8");
        let role = CpiRole::new(self.slot as u8, writable, signer);
        CpiRole(role.0 | ((self.optional as u16) << 10))
    }

    /// Pass this role read-only and unsigned.
    #[inline(always)]
    pub const fn readonly(self) -> CpiRole {
        self.role(false, false)
    }

    /// Pass this role writable and unsigned.
    #[inline(always)]
    pub const fn writable(self) -> CpiRole {
        self.role(true, false)
    }

    /// Pass this role read-only with a signature.
    #[inline(always)]
    pub const fn signer(self) -> CpiRole {
        self.role(false, true)
    }

    /// Pass this role writable with a signature.
    #[inline(always)]
    pub const fn writable_signer(self) -> CpiRole {
        self.role(true, true)
    }
}

/// A fixed selection and privilege plan for a CPI.
///
/// Can be declared as a Rust constant. Binding resolves the selected slots
/// against actual account identities, so even aliases across distinct
/// source slots are caught. The bound topology may then be invoked with
/// different payloads and signer seeds without rebuilding its metadata.
pub struct CpiPlan<const N: usize> {
    roles: [CpiRole; N],
}

impl<const N: usize> CpiPlan<N> {
    /// Declare the ordered roles without allocation or runtime setup.
    #[inline(always)]
    pub const fn new(roles: [CpiRole; N]) -> Self {
        Self { roles }
    }

    /// The declared ordered roles.
    #[inline(always)]
    pub const fn roles(&self) -> &[CpiRole; N] {
        &self.roles
    }

    /// Bind a plan to the caller's accounts and use it within a closure.
    /// Missing source slots and duplicate writable accounts are refused
    /// before the closure runs. Invocation checks live privileges and
    /// borrow state each time. Roles requiring optional-source presence
    /// must instead use `with_bound_for_caller` or a generated context.
    #[inline(never)]
    pub fn with_bound<'a, R>(
        &self,
        program_id: &'a Address,
        accounts: &'a [AccountView<'a>],
        f: impl FnOnce(&PreparedCpi<'_, 'a, N>) -> Result<R, ProgramError>,
    ) -> Result<R, ProgramError> {
        self.bind_inner::<false, R>(None, program_id, accounts, f)
    }

    /// Bind a callee contract that intentionally repeats writable roles.
    /// Optional selectors still require the caller-aware variant.
    #[inline(never)]
    pub fn with_bound_allow_aliases<'a, R>(
        &self,
        program_id: &'a Address,
        accounts: &'a [AccountView<'a>],
        f: impl FnOnce(&PreparedCpi<'_, 'a, N>) -> Result<R, ProgramError>,
    ) -> Result<R, ProgramError> {
        self.bind_inner::<true, R>(None, program_id, accounts, f)
    }

    /// Bind context-generated selectors using the executing program's ID
    /// to recognize absent optional source accounts. The called program
    /// has its own account roles; absence in the caller is not implicitly
    /// converted into an absent account of the callee.
    #[inline(never)]
    pub fn with_bound_for_caller<'a, R>(
        &self,
        caller_id: &Address,
        program_id: &'a Address,
        accounts: &'a [AccountView<'a>],
        f: impl FnOnce(&PreparedCpi<'_, 'a, N>) -> Result<R, ProgramError>,
    ) -> Result<R, ProgramError> {
        self.bind_inner::<false, R>(Some(caller_id), program_id, accounts, f)
    }

    /// Bind intentional aliases while retaining optional-source presence checks.
    #[inline(never)]
    pub fn with_bound_allow_aliases_for_caller<'a, R>(
        &self,
        caller_id: &Address,
        program_id: &'a Address,
        accounts: &'a [AccountView<'a>],
        f: impl FnOnce(&PreparedCpi<'_, 'a, N>) -> Result<R, ProgramError>,
    ) -> Result<R, ProgramError> {
        self.bind_inner::<true, R>(Some(caller_id), program_id, accounts, f)
    }

    #[inline(always)]
    fn bind_inner<'a, const ALLOW_ALIASES: bool, R>(
        &self,
        caller_id: Option<&Address>,
        program_id: &'a Address,
        accounts: &'a [AccountView<'a>],
        f: impl FnOnce(&PreparedCpi<'_, 'a, N>) -> Result<R, ProgramError>,
    ) -> Result<R, ProgramError> {
        let mut builder = DynCpi::<N, 0>::new(program_id);
        for role in self.roles.iter().copied() {
            let account = accounts
                .get(role.slot())
                .ok_or(ProgramError::NotEnoughAccountKeys)?;
            if role.requires_presence() {
                let caller = caller_id.ok_or(ProgramError::InvalidArgument)?;
                if account.address() == caller {
                    return Err(ProgramError::NotEnoughAccountKeys);
                }
            }
            builder.push_account(account, role.is_writable(), role.is_signer())?;
        }
        if ALLOW_ALIASES {
            builder.with_prepared_allow_aliases(f)
        } else {
            builder.with_prepared(f)
        }
    }
}

/// A reusable account topology bound to this instruction's account views.
///
/// Created by [`DynCpi::with_prepared`]. It retains ordered CPI metas and
/// deduplicated account identities, never a prior invocation's privileges,
/// borrow state, data lengths or ABI account records.
pub struct PreparedCpi<'p, 'a, const MAX_ACCTS: usize> {
    program_id: &'a Address,
    views: &'p [&'a AccountView<'a>],
    metas: &'p [InstructionAccount<'a>],
    infos: &'p [&'a AccountView<'a>],
    plan: &'p [u16],
}

impl<'a, const MAX_ACCTS: usize> PreparedCpi<'_, 'a, MAX_ACCTS> {
    /// Number of ordered metas.
    #[inline(always)]
    pub fn account_count(&self) -> usize {
        self.metas.len()
    }

    /// Number of unique account infos.
    #[inline(always)]
    pub fn info_count(&self) -> usize {
        self.infos.len()
    }

    /// Invoke with borrowed bytes and no PDA signers.
    #[inline]
    pub fn invoke(&self, data: &[u8]) -> ProgramResult {
        self.invoke_signed(data, &[])
    }

    #[inline(always)]
    fn check_live(&self, signers: &[Signer<'_, '_>]) -> ProgramResult {
        for &plan in self.plan {
            let info = self.views[(plan >> 2) as usize];
            check_live_meta(info, plan & 1 != 0, plan & 2 != 0, !signers.is_empty())?;
        }
        check_delegation(self.metas)
    }

    /// Invoke with borrowed bytes and PDA signers. Live state is checked
    /// anew, even if this plan was used earlier in the same instruction.
    #[inline]
    pub fn invoke_signed(&self, data: &[u8], signers: &[Signer<'_, '_>]) -> ProgramResult {
        self.check_live(signers)?;
        let instruction = InstructionView {
            program_id: self.program_id,
            data,
            accounts: self.metas,
        };
        // SAFETY: the private constructor retains the insertion-time
        // correspondence and either refuses writable duplicates or requires
        // explicit caller opt-in. Current privileges, borrows and delegation
        // were checked just above.
        // Submission builds new ABI account records, including lengths.
        unsafe { crate::cpi::submit_deduped::<MAX_ACCTS>(&instruction, self.infos, signers) }
    }

    /// Invoke the prepared topology using caller-owned ABI scratch.
    ///
    /// Scratch must hold at least info_count() records. The records are
    /// rebuilt from current account lengths and flags on each invocation,
    /// not retained as a proof across calls.
    #[inline]
    pub fn invoke_signed_in(
        &self,
        data: &[u8],
        signers: &[Signer<'_, '_>],
        scratch: &mut [MaybeUninit<CpiAccount<'a>>],
    ) -> ProgramResult {
        if self.infos.len() > scratch.len() || self.infos.len() > crate::cpi::MAX_CPI_ACCOUNTS {
            return Err(ProgramError::InvalidArgument);
        }
        self.check_live(signers)?;
        let instruction = InstructionView {
            program_id: self.program_id,
            data,
            accounts: self.metas,
        };
        // SAFETY: the prepared topology establishes correspondence and the
        // live checks establish the privileges, borrows and delegation.
        unsafe { crate::cpi::submit_deduped_in(&instruction, self.infos, signers, scratch) }
    }

    /// Verify a signed intent against this prepared topology and invoke it.
    ///
    /// The target program and ordered metas come from this plan, never from
    /// a separate instruction supplied to the verifier. The payload is the
    /// same borrowed slice passed to the CPI. After verification, invocation
    /// still checks live privileges, borrows and delegation. Signer seeds
    /// remain subject to the runtime's normal signer derivation checks.
    ///
    /// The caller must use a trusted verifier and a validated authority
    /// policy, with an exclusive borrow of its persistent nonce. The nonce
    /// account cannot be handed off while that exclusive borrow is live.
    /// Keep the proof bytes immutable, and do not let the verifier perform
    /// unrelated state changes. The nonce is advanced before dispatch;
    /// a returned CPI error restores it. A runtime abort rolls back the
    /// transaction. Propagate errors to preserve the application's atomic
    /// state transition.
    #[inline]
    pub fn invoke_authorized(
        &self,
        data: &[u8],
        signers: &[Signer<'_, '_>],
        mut authorization: crate::crypto::intent::IntentAuthorization<'_, '_>,
        verify: impl FnMut(u16, &[u8], &[u8], &[u8]) -> ProgramResult,
    ) -> ProgramResult {
        let instruction = InstructionView {
            program_id: self.program_id,
            data,
            accounts: self.metas,
        };
        let previous = *authorization.next_nonce;
        authorization.verify_and_consume(&instruction, verify)?;
        let result = self.invoke_signed(data, signers);
        if result.is_err() {
            *authorization.next_nonce = previous;
        }
        result
    }

    /// Invoke this exact plan under an exclusively held persistent authority.
    ///
    /// The account's suite, keys, key epoch and replay counter come from
    /// its validated state; the slot comes from the runtime Clock. The
    /// deployment must be selected by the application, not the submitter.
    /// The verifier must be trusted. The authority account and borrowed
    /// proof storage cannot be handed off writable during this call.
    /// Ordinary live privilege, borrow and delegation checks remain in
    /// force. A locally returned CPI refusal restores the nonce; a failed
    /// on-chain callee aborts and rolls back the transaction.
    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub fn invoke_authorized_account(
        &self,
        data: &[u8],
        signers: &[Signer<'_, '_>],
        authority: &mut crate::crypto::intent::authority::AuthorityAccount<'_>,
        deployment: &[u8; 32],
        window: crate::crypto::intent::IntentWindow,
        proof: &crate::crypto::intent::IntentProof<'_, '_>,
        backend: impl FnMut(u16, &[u8], &[u8], &[u8]) -> ProgramResult,
    ) -> ProgramResult {
        let instruction = InstructionView {
            program_id: self.program_id,
            data,
            accounts: self.metas,
        };
        authority.execute(deployment, window, &instruction, proof, backend, || {
            self.invoke_signed(data, signers)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_push_walks_the_buffer() {
        let program = Address::from([0u8; 32]);
        let mut cpi: DynCpi<4, 32> = DynCpi::new(&program);
        cpi.push_byte(0xA1).unwrap();
        cpi.push_u64_le(0xCAFEBABE_u64).unwrap();
        assert_eq!(cpi.data_len(), 1 + 8);
        assert_eq!(cpi.data()[0], 0xA1);
        assert_eq!(&cpi.data()[1..9], &0xCAFEBABE_u64.to_le_bytes());
    }

    #[test]
    fn packed_info_projection_bounds_builder_storage() {
        use core::mem::size_of;

        let base = size_of::<DynCpi<'static, 0, 0>>();
        let wide = size_of::<DynCpi<'static, 64, 0>>();
        let per_account = size_of::<&AccountView<'static>>() + 2 * size_of::<u16>();
        assert!(wide <= base + 64 * per_account);
    }

    #[test]
    fn data_overflow_rejects() {
        let program = Address::from([0u8; 32]);
        let mut cpi: DynCpi<0, 4> = DynCpi::new(&program);
        cpi.push_u64_le(1).expect_err("u64 is 8 bytes, buffer is 4");
    }

    #[test]
    fn push_pubkey_fills_32_bytes() {
        let program = Address::from([0u8; 32]);
        let mut cpi: DynCpi<0, 64> = DynCpi::new(&program);
        let pk = Address::from([0x7Au8; 32]);
        cpi.push_pubkey(&pk).unwrap();
        assert_eq!(cpi.data_len(), 32);
        assert!(cpi.data().iter().all(|b| *b == 0x7A));
    }

    mod invoke {
        use super::*;
        use hopper_native::{
            AccountView as NativeAccountView, Address as NativeAddress, RuntimeAccount,
            NOT_BORROWED,
        };

        fn make_account(
            address_byte: u8,
            is_signer: bool,
            is_writable: bool,
        ) -> (std::vec::Vec<u64>, AccountView<'static>) {
            let mut backing = std::vec![0u64; (RuntimeAccount::SIZE + 8).div_ceil(8)];
            let raw = backing.as_mut_ptr() as *mut RuntimeAccount;
            // SAFETY: backing is sized for the header plus data and
            // outlives the returned view.
            unsafe {
                raw.write(RuntimeAccount {
                    borrow_state: NOT_BORROWED,
                    is_signer: is_signer as u8,
                    is_writable: is_writable as u8,
                    executable: 0,
                    resize_delta: 0,
                    address: NativeAddress::new_from_array([address_byte; 32]),
                    owner: NativeAddress::new_from_array([0; 32]),
                    lamports: 1,
                    data_len: if is_signer { 0 } else { 8 },
                });
            }
            // SAFETY: raw points at a fully initialized RuntimeAccount.
            let backend = unsafe { NativeAccountView::new_unchecked(raw) };
            (backing, AccountView::from_backend(backend))
        }

        #[test]
        fn invoke_validates_and_submits_built_metas() {
            let program = Address::from([9u8; 32]);
            let (_b1, signer_acct) = make_account(1, true, false);
            let (_b2, writable_acct) = make_account(2, false, true);

            let mut cpi: DynCpi<4, 16> = DynCpi::new(&program);
            cpi.push_account(&signer_acct, false, true).unwrap();
            cpi.push_account(&writable_acct, true, false).unwrap();
            cpi.push_byte(3).unwrap();
            cpi.push_u64_le(42).unwrap();

            // Off-chain the syscall is a no-op, but the full validation
            // pipeline (address/flag agreement, borrow checks,
            // duplicate-writable) runs against the metas this builder
            // assembled, proving the build→submit chain is wired.
            assert_eq!(cpi.invoke(), Ok(()));
        }

        #[test]
        fn invoke_surfaces_flag_mismatch_from_built_metas() {
            let program = Address::from([9u8; 32]);
            // The view is NOT a transaction signer, but the builder
            // declares it must sign (and no PDA seeds are provided):
            // the validated path must refuse.
            let (_b1, not_signer) = make_account(3, false, false);

            let mut cpi: DynCpi<2, 4> = DynCpi::new(&program);
            cpi.push_account(&not_signer, false, true).unwrap();
            assert_eq!(cpi.invoke(), Err(ProgramError::MissingRequiredSignature));
        }

        #[test]
        fn invoke_rejects_duplicate_writable_accounts() {
            let program = Address::from([9u8; 32]);
            let (_b1, first) = make_account(4, false, true);
            let (_b2, second) = make_account(4, false, true);

            let mut cpi: DynCpi<2, 4> = DynCpi::new(&program);
            cpi.push_account(&first, true, false).unwrap();
            cpi.push_account(&second, true, false).unwrap();
            assert_eq!(cpi.invoke(), Err(ProgramError::AccountBorrowFailed));
        }

        #[test]
        fn account_views_exposes_push_order_prefix() {
            let program = Address::from([9u8; 32]);
            let (_b1, a) = make_account(5, false, false);
            let (_b2, b) = make_account(6, false, false);

            let mut cpi: DynCpi<4, 4> = DynCpi::new(&program);
            cpi.push_account(&a, false, false).unwrap();
            cpi.push_account(&b, false, false).unwrap();
            let views = cpi.account_views();
            assert_eq!(views.len(), 2);
            assert_eq!(views[0].address(), &Address::from([5u8; 32]));
            assert_eq!(views[1].address(), &Address::from([6u8; 32]));
        }

        // -- SIMD-0339 account-info dedup --------------------------------

        #[test]
        fn repeated_address_collapses_to_one_info_with_or_merged_flags() {
            let program = Address::from([9u8; 32]);
            // One underlying account, pushed twice with complementary flags.
            let (_b, acct) = make_account(7, true, true);

            let mut cpi: DynCpi<4, 4> = DynCpi::new(&program);
            cpi.push_account(&acct, true, false).unwrap(); // writable, not signer
            cpi.push_account(&acct, false, true).unwrap(); // not writable, signer

            // Both pushes are kept as metas...
            assert_eq!(cpi.account_count(), 2);
            // ...but collapse to a single deduplicated account-info.
            assert_eq!(cpi.info_count(), 1);

            let (view, writable, signer) = cpi.dedup_info(0).unwrap();
            assert_eq!(view.address(), &Address::from([7u8; 32]));
            // Flags are the OR across occurrences: writable in push #1,
            // signer in push #2 => the single info is both.
            assert!(writable, "writable in any meta => info writable");
            assert!(signer, "signer in any meta => info signer");
            assert!(cpi.dedup_info(1).is_none());
        }

        #[test]
        fn distinct_addresses_stay_distinct_infos() {
            let program = Address::from([9u8; 32]);
            let (_b1, a) = make_account(5, false, false);
            let (_b2, b) = make_account(6, false, false);

            let mut cpi: DynCpi<4, 4> = DynCpi::new(&program);
            cpi.push_account(&a, false, false).unwrap();
            cpi.push_account(&b, false, false).unwrap();

            assert_eq!(cpi.account_count(), 2);
            assert_eq!(cpi.info_count(), 2);
            assert_eq!(
                cpi.dedup_info(0).unwrap().0.address(),
                &Address::from([5u8; 32])
            );
            assert_eq!(
                cpi.dedup_info(1).unwrap().0.address(),
                &Address::from([6u8; 32])
            );
        }

        #[test]
        fn metas_preserve_order_and_duplicates_while_infos_dedup() {
            let program = Address::from([9u8; 32]);
            let (_b1, a) = make_account(5, false, false);
            let (_b2, b) = make_account(6, false, false);

            // Push order a, b, a: the middle account is distinct, the third
            // repeats the first.
            let mut cpi: DynCpi<4, 4> = DynCpi::new(&program);
            cpi.push_account(&a, false, false).unwrap();
            cpi.push_account(&b, false, false).unwrap();
            cpi.push_account(&a, false, false).unwrap();

            // Metas: all three, in push order, duplicate preserved.
            let metas = cpi.account_views();
            assert_eq!(metas.len(), 3);
            assert_eq!(metas[0].address(), &Address::from([5u8; 32]));
            assert_eq!(metas[1].address(), &Address::from([6u8; 32]));
            assert_eq!(metas[2].address(), &Address::from([5u8; 32]));

            // Infos: two unique, in first-occurrence order.
            assert_eq!(cpi.info_count(), 2);
            assert_eq!(
                cpi.dedup_info(0).unwrap().0.address(),
                &Address::from([5u8; 32])
            );
            assert_eq!(
                cpi.dedup_info(1).unwrap().0.address(),
                &Address::from([6u8; 32])
            );
        }

        #[test]
        fn invoke_submits_deduped_repeated_readonly_account() {
            let program = Address::from([9u8; 32]);
            let (_b, acct) = make_account(8, false, false);

            let mut cpi: DynCpi<4, 4> = DynCpi::new(&program);
            cpi.push_account(&acct, false, false).unwrap();
            cpi.push_account(&acct, false, false).unwrap();
            cpi.push_account(&acct, false, false).unwrap();

            // Three read-only metas of one account collapse to one info.
            assert_eq!(cpi.account_count(), 3);
            assert_eq!(cpi.info_count(), 1);
            // Off-chain the syscall is a no-op; Ok proves the dedup-aware
            // validation pipeline accepted the built instruction.
            assert_eq!(cpi.invoke(), Ok(()));
        }

        #[test]
        fn retained_mapping_matches_general_validation_in_meta_order() {
            let program = Address::from([9u8; 32]);
            let (_b1, first) = make_account(5, true, true);
            let (_b2, second) = make_account(6, false, true);
            let (_b3, alias) = make_account(5, false, false);
            let views = [&first, &second, &alias];

            // The public deduped API still resolves metas by address.
            // Compare every three-meta ordering and privilege combination
            // against it, including host fixtures with different records
            // for the same key. The first occurrence supplies the info.
            for a in 0..3 {
                for b in 0..3 {
                    for c in 0..3 {
                        for bits in 0..64u8 {
                            let mut call: DynCpi<3, 4> = DynCpi::new(&program);
                            let mut metas = std::vec::Vec::new();
                            let mut infos: std::vec::Vec<&AccountView<'_>> = std::vec::Vec::new();
                            for (position, index) in [a, b, c].into_iter().enumerate() {
                                let view = views[index];
                                let writable = bits & (1 << (position * 2)) != 0;
                                let signer = bits & (2 << (position * 2)) != 0;
                                call.push_account(view, writable, signer).unwrap();
                                metas.push(InstructionAccount::new(
                                    view.address(),
                                    writable,
                                    signer,
                                ));
                                if !infos.iter().any(|prior| prior.address() == view.address()) {
                                    infos.push(view);
                                }
                            }
                            let instruction = InstructionView {
                                program_id: &program,
                                accounts: &metas,
                                data: &[],
                            };
                            let reference =
                                crate::cpi::invoke_signed_deduped::<3>(&instruction, &infos, &[]);
                            assert_eq!(
                                call.invoke(),
                                reference,
                                "meta order {a}/{b}/{c}, flags {bits:06b}",
                            );
                        }
                    }
                }
            }
        }

        #[test]
        fn packed_info_flags_preserve_representative_and_meta_order() {
            let program = Address::from([9u8; 32]);
            let (_b1, first) = make_account(5, true, true);
            let (_b2, second) = make_account(6, true, true);
            let (_b3, alias) = make_account(5, true, true);
            let views = [&first, &second, &alias];

            for a in 0..3 {
                for b in 0..3 {
                    for c in 0..3 {
                        for bits in 0..64u8 {
                            let mut call = DynCpi::<3, 0>::new(&program);
                            let mut expected: std::vec::Vec<(&AccountView<'_>, bool, bool)> =
                                std::vec::Vec::new();
                            let mut duplicate_writable = false;
                            for (position, index) in [a, b, c].into_iter().enumerate() {
                                let view = views[index];
                                let writable = bits & (1 << (position * 2)) != 0;
                                let signer = bits & (2 << (position * 2)) != 0;
                                call.push_account(view, writable, signer).unwrap();
                                if let Some(entry) = expected
                                    .iter_mut()
                                    .find(|entry| entry.0.address() == view.address())
                                {
                                    duplicate_writable |= entry.1 && writable;
                                    entry.1 |= writable;
                                    entry.2 |= signer;
                                } else {
                                    expected.push((view, writable, signer));
                                }
                            }
                            assert_eq!(call.account_count(), 3);
                            assert_eq!(call.info_count(), expected.len());
                            for (k, (view, writable, signer)) in expected.iter().enumerate() {
                                let actual = call.dedup_info(k).unwrap();
                                assert!(core::ptr::eq(actual.0, *view));
                                assert_eq!((actual.1, actual.2), (*writable, *signer));
                            }
                            assert!(call.dedup_info(expected.len()).is_none());
                            let result = if duplicate_writable {
                                Err(ProgramError::AccountBorrowFailed)
                            } else {
                                Ok(())
                            };
                            assert_eq!(call.invoke(), result);
                            assert_eq!(call.with_prepared(|plan| plan.invoke(&[])), result);
                        }
                    }
                }
            }
        }

        #[test]
        fn distinct_infos_borrow_the_existing_account_list() {
            let program = Address::from([9u8; 32]);
            let (_b1, first) = make_account(5, true, true);
            let (_b2, second) = make_account(6, true, true);
            let (_b3, alias) = make_account(5, true, true);
            let mut call = DynCpi::<4, 0>::new(&program);

            call.with_info_projection(|infos| assert!(infos.is_empty()));
            call.push_account(&first, true, false).unwrap();
            call.push_account(&second, false, true).unwrap();
            call.with_info_projection(|infos| {
                assert_eq!(infos.len(), 2);
                assert_eq!(infos.as_ptr(), call.account_views().as_ptr());
            });
            call.with_prepared(|prepared| {
                assert_eq!(prepared.infos.as_ptr(), call.account_views().as_ptr());
                prepared.invoke(&[])
            })
            .unwrap();

            call.push_account(&alias, false, true).unwrap();
            call.with_info_projection(|infos| {
                assert_eq!(infos.len(), 2);
                assert!(core::ptr::eq(infos[0], &first));
                assert!(core::ptr::eq(infos[1], &second));
            });
            call.with_prepared(|prepared| {
                assert_eq!(prepared.account_count(), 3);
                assert_eq!(prepared.info_count(), 2);
                assert!(core::ptr::eq(prepared.infos[0], &first));
                assert!(core::ptr::eq(prepared.infos[1], &second));
                prepared.invoke(&[])
            })
            .unwrap();
            assert_eq!(call.invoke(), Ok(()));
        }

        #[test]
        fn capacity_refusal_preserves_packed_info_projection() {
            let program = Address::from([9u8; 32]);
            let (_b1, first) = make_account(5, true, true);
            let (_b2, second) = make_account(6, true, true);
            let mut empty = DynCpi::<0, 0>::new(&program);
            assert_eq!(
                empty.push_account(&first, true, true),
                Err(ProgramError::InvalidArgument)
            );
            assert!(empty.dedup_info(0).is_none());

            let mut call = DynCpi::<2, 0>::new(&program);
            call.push_account(&first, false, true).unwrap();
            call.push_account(&second, true, false).unwrap();
            assert_eq!(
                call.push_account(&first, true, true),
                Err(ProgramError::InvalidArgument)
            );
            assert_eq!(call.account_count(), 2);
            assert_eq!(call.info_count(), 2);
            let actual = call.dedup_info(0).unwrap();
            assert!(core::ptr::eq(actual.0, &first));
            assert_eq!((actual.1, actual.2), (false, true));
            assert_eq!(call.invoke(), Ok(()));
        }

        #[test]
        fn indexed_validation_rechecks_borrows_at_each_invocation() {
            let program = Address::from([9u8; 32]);
            let (_b1, account) = make_account(5, false, true);
            let mut call: DynCpi<2, 4> = DynCpi::new(&program);
            call.push_account(&account, false, false).unwrap();
            call.push_account(&account, true, false).unwrap();
            assert_eq!(call.invoke(), Ok(()));

            // A borrow acquired after insertion must be refused.
            let held = account.try_borrow().unwrap();
            assert_eq!(call.invoke(), Err(ProgramError::AccountBorrowFailed));
            drop(held);
            assert_eq!(call.invoke(), Ok(()));
        }

        #[test]
        fn duplicate_writable_still_precedes_missing_signature() {
            let program = Address::from([9u8; 32]);
            let (_b1, unsigned) = make_account(5, false, false);
            let (_b2, writable) = make_account(6, false, true);
            let mut call: DynCpi<3, 0> = DynCpi::new(&program);
            call.push_account(&unsigned, false, true).unwrap();
            call.push_account(&writable, true, false).unwrap();
            call.push_account(&writable, true, false).unwrap();
            assert_eq!(call.invoke(), Err(ProgramError::AccountBorrowFailed));
        }

        #[test]
        fn indexed_system_transfer_keeps_order_and_readonly_duplicates() {
            let system = Address::from([0u8; 32]);
            let (_b1, source) = make_account(5, true, true);
            let (_b2, destination) = make_account(6, false, true);
            let mut call: DynCpi<3, 12> = DynCpi::new(&system);
            call.push_account(&source, true, true).unwrap();
            call.push_account(&destination, true, false).unwrap();
            call.push_account(&source, false, false).unwrap();
            call.push_data(&2u32.to_le_bytes()).unwrap();
            call.push_u64_le(1).unwrap();
            assert_eq!(call.invoke(), Ok(()));
            assert_eq!((source.lamports(), destination.lamports()), (0, 2));
        }

        #[test]
        fn wide_dyn_cpi_exceeds_legacy_64_account_ceiling() {
            let program = Address::from([9u8; 32]);
            // 65 distinct accounts, one past the pre-SIMD-0339 static
            // ceiling of 64. Keep backings and views alive for the builder.
            let mut backings: std::vec::Vec<std::vec::Vec<u64>> = std::vec::Vec::new();
            let mut views: std::vec::Vec<AccountView<'static>> = std::vec::Vec::new();
            for i in 1..=65u8 {
                let (b, v) = make_account(i, false, false);
                backings.push(b);
                views.push(v);
            }

            let mut cpi: DynCpi<70, 4> = DynCpi::new(&program);
            for v in &views {
                cpi.push_account(v, false, false).unwrap();
            }

            assert_eq!(cpi.account_count(), 65);
            // All distinct, so no dedup shrinkage here; but the shape is
            // accepted, proving >64 account CPIs build and submit.
            assert_eq!(cpi.info_count(), 65);
            assert_eq!(cpi.invoke(), Ok(()));
        }
    }
}
