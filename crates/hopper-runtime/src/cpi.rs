//! Cross-program invocation for Hopper programs.
//!
//! Provides both checked (borrow-validating) and unchecked invoke paths.
//! Hopper uses direct runtime syscalls after Hopper-level validation.

use crate::account::AccountView;
use crate::address::{address_eq, Address};
use crate::error::ProgramError;
use crate::instruction::{CpiAccount, InstructionView};
use crate::ProgramResult;
use core::mem::MaybeUninit;

use crate::instruction::InstructionAccount;

// Re-export Signer and Seed so callers can use `cpi::Signer` / `cpi::Seed`.
pub use crate::instruction::{Seed, Signer};

/// Default stack-sized ceiling for a *static* CPI call.
///
/// This is deliberately the low pre-SIMD-0339 value. It is used to size
/// fixed `MaybeUninit` scratch arrays (e.g. `token.rs`) that live on the
/// SBF stack, whose per-frame budget is only 4 KiB. Raising this constant
/// would grow those arrays for every program regardless of need. Wide-CPI
/// callers instead pick a larger per-call const-generic `MAX_ACCOUNTS`
/// (bounded by [`MAX_CPI_ACCOUNTS`]), which is zero-cost when unused.
pub const MAX_STATIC_CPI_ACCOUNTS: usize = 64;

/// Hard ceiling on the number of account-infos in any single CPI.
///
/// Raised from 128 to 255 for **SIMD-0339** (`increase_cpi_account_info_limit`,
/// agave gate `H6iVbVaDZgDphcPbcZwc5LoznMPWQfnJ1AM7L1xzqvt5`, active on
/// mainnet-beta since slot 403,056,000 and on devnet and testnet), which
/// lifts the runtime CPI account-info limit from 64 to 255.
/// This is a *ceiling* constant only; it does not size any stack array, so
/// widening it costs nothing for programs that stay small. The actual scratch
/// allocation is governed by a per-call const-generic `MAX_ACCOUNTS`.
///
/// Under 0339 every distinct account-info also carries a per-info CU cost, so
/// passing the *fewest* infos per CPI becomes a cost axis. [`DynCpi`] exploits
/// this by deduplicating account-infos by pubkey; see
/// [`invoke_signed_deduped`].
///
/// [`DynCpi`]: crate::dyn_cpi::DynCpi
pub const MAX_CPI_ACCOUNTS: usize = 255;

/// Maximum return data size (1 KiB).
pub const MAX_RETURN_DATA: usize = 1024;

// -- Hopper CPI -------------------------------------------------------

#[cfg(target_os = "solana")]
#[repr(C)]
struct CInstruction<'a> {
    program_id: *const Address,
    accounts: *const InstructionAccount<'a>,
    accounts_len: u64,
    data: *const u8,
    data_len: u64,
}

// -- Unchecked invoke -------------------------------------------------

/// Invoke a CPI without borrow validation (lowest CU cost).
///
/// # Safety
///
/// The caller must ensure no account data borrows conflict with the CPI.
#[inline]
pub unsafe fn invoke_unchecked(
    instruction: &InstructionView<'_, '_, '_, '_>,
    accounts: &[CpiAccount<'_>],
) -> ProgramResult {
    // SAFETY: the caller upholds the unchecked CPI contract; forwarded as is.
    unsafe { invoke_unsigned_unchecked(instruction, accounts) }
}

/// Invoke a signed CPI without borrow validation.
///
/// # Safety
///
/// The caller must ensure no account data borrows conflict with the CPI.
#[inline(always)]
pub unsafe fn invoke_signed_unchecked(
    instruction: &InstructionView<'_, '_, '_, '_>,
    accounts: &[CpiAccount<'_>],
    signers_seeds: &[Signer<'_, '_>],
) -> ProgramResult {
    #[cfg(target_os = "solana")]
    {
        let c_instruction = CInstruction {
            program_id: instruction.program_id as *const Address,
            accounts: instruction.accounts.as_ptr(),
            accounts_len: instruction.accounts.len() as u64,
            data: instruction.data.as_ptr(),
            data_len: instruction.data.len() as u64,
        };

        // The syscall returns only when the callee succeeded, and then it
        // returns zero: a failed callee ends the whole transaction inside
        // the loader, so there is no error code to read here.
        // SAFETY: `c_instruction` and the three slices are live for the
        // synchronous call and have the C layouts the syscall reads; aliasing
        // and privilege are this function's contract.
        unsafe {
            hopper_native::syscalls::sol_invoke_signed_c(
                &c_instruction as *const _ as *const u8,
                accounts.as_ptr() as *const u8,
                accounts.len() as u64,
                MaybeUninit::new(signers_seeds.as_ptr() as *const u8),
                signers_seeds.len() as u64,
            );
        }
        Ok(())
    }
    #[cfg(not(target_os = "solana"))]
    {
        let _ = (instruction, accounts, signers_seeds);
        Ok(())
    }
}

/// Invoke a CPI that signs for nothing, without borrow validation.
///
/// The loader reads the seed pointer only when the seed count is not zero,
/// so this call does not load one: one instruction less than the signed
/// call handed an empty list. The choice has to be made where the caller is
/// written. Left to a test of the list's length, the compiler keeps the
/// pointer.
///
/// # Safety
///
/// The caller must ensure no account data borrows conflict with the CPI.
#[inline(always)]
pub(crate) unsafe fn invoke_unsigned_unchecked(
    instruction: &InstructionView<'_, '_, '_, '_>,
    accounts: &[CpiAccount<'_>],
) -> ProgramResult {
    #[cfg(target_os = "solana")]
    {
        let c_instruction = CInstruction {
            program_id: instruction.program_id as *const Address,
            accounts: instruction.accounts.as_ptr(),
            accounts_len: instruction.accounts.len() as u64,
            data: instruction.data.as_ptr(),
            data_len: instruction.data.len() as u64,
        };

        // As in `invoke_signed_unchecked`, a return from the syscall is
        // success.
        // SAFETY: `c_instruction` and the account slice are live for the
        // synchronous call and have the C layouts the syscall reads. With a
        // seed count of zero the loader does not read the seed pointer.
        // Aliasing and privilege are this function's contract.
        unsafe {
            hopper_native::syscalls::sol_invoke_signed_c(
                &c_instruction as *const _ as *const u8,
                accounts.as_ptr() as *const u8,
                accounts.len() as u64,
                MaybeUninit::uninit(),
                0,
            );
        }
        Ok(())
    }
    #[cfg(not(target_os = "solana"))]
    {
        let _ = (instruction, accounts);
        Ok(())
    }
}

// ---------------------------------------------------------------------

/// Whether a meta's address is the view's account.
///
/// A meta written from its view carries the view's own address pointer,
/// and one pointer test settles it. Only a meta whose address came from
/// somewhere else, a stored key or a constant, is compared byte for byte.
#[inline(always)]
fn names_the_account(view: &AccountView<'_>, address: &Address) -> bool {
    core::ptr::eq(view.address(), address) || address_eq(view.address(), address)
}

/// The body of [`invoke_signed`]: every check, then every record.
///
/// A caller that writes its metas from the views it passes cannot fail the
/// address test, and its role flags are constants. The compiler drops both
/// for as long as nothing has been stored through a pointer it cannot
/// follow. Writing a record stores into the account, so the records wait
/// until every check has passed. [`invoke_signed_in_one_pass`] is the other
/// order.
///
/// For each meta, in this order: the view names the meta's account, a
/// required signer signed or a program address signs for it, a writable
/// meta has a writable account, and the account's borrow state allows the
/// access. Then the delegation sweep and the repeated-writable scan. A
/// record notes its account's length at entry, which is the same value
/// whenever it is noted, so a call refused before the records leaves
/// nothing behind that one refused halfway through the other order did not.
#[inline(always)]
fn invoke_signed_checks_first<const ACCOUNTS: usize>(
    instruction: &InstructionView<'_, '_, '_, '_>,
    account_views: &[&AccountView<'_>; ACCOUNTS],
    signers_seeds: &[Signer<'_, '_>],
) -> ProgramResult {
    let metas = instruction.accounts;
    if ACCOUNTS < metas.len() {
        return Err(ProgramError::NotEnoughAccountKeys);
    }
    let pda_signs = signer_authority_supplied(signers_seeds);

    // A plain loop and no closures: this is inlined into the builder that
    // makes the call, and a per-account closure there can be compiled as a
    // function of its own, with what it captured passed through the stack.
    let mut i = 0;
    while i < metas.len() {
        let actual = account_views[i];
        let expected = &metas[i];

        if !names_the_account(actual, expected.address) {
            return Err(ProgramError::InvalidAccountData);
        }

        if expected.is_signer && !actual.is_signer() && !pda_signs {
            return Err(ProgramError::MissingRequiredSignature);
        }

        if expected.is_writable && !actual.is_writable() {
            return Err(ProgramError::Immutable);
        }

        if expected.is_writable {
            actual.check_borrow_mut()?;
        } else {
            actual.check_borrow()?;
        }
        i += 1;
    }

    // Once per call and outside the per-account loop, as in the other
    // order.
    if crate::write_policy::lamport_gate_active() {
        for (meta, view) in metas.iter().zip(account_views.iter()) {
            if meta.is_writable {
                crate::write_policy::check_lamport_delegation(view.address())?;
            }
        }
    }
    duplicate_writable_scan(metas, &account_views[..])?;

    let mut cpi_accounts: [MaybeUninit<CpiAccount<'_>>; ACCOUNTS] =
        // SAFETY: an array of `MaybeUninit<T>` is valid in any initialization
        // state, and every element is written by the loop below before it
        // is read.
        unsafe { MaybeUninit::uninit().assume_init() };
    let mut i = 0;
    while i < ACCOUNTS {
        cpi_accounts[i] = MaybeUninit::new(CpiAccount::from(account_views[i]));
        i += 1;
    }
    // SAFETY: the loop above initialized all `ACCOUNTS` elements, and
    // `MaybeUninit<T>` has the same layout as `T`.
    let accounts: &[CpiAccount<'_>; ACCOUNTS] =
        unsafe { &*(cpi_accounts.as_ptr() as *const [CpiAccount<'_>; ACCOUNTS]) };

    // SAFETY: every meta's account passed its address, privilege and
    // borrow checks above, which is the contract of the unchecked call.
    unsafe { invoke_signed_unchecked(instruction, accounts.as_slice(), signers_seeds) }
}

/// Reject duplicate writable accounts before invoking CPI.
#[inline]
pub(crate) fn validate_no_duplicate_writable(
    instruction: &InstructionView<'_, '_, '_, '_>,
    account_views: &[&AccountView<'_>],
) -> ProgramResult {
    duplicate_writable_scan(instruction.accounts, account_views)
}

/// The scan of [`validate_no_duplicate_writable`], always compiled into
/// its caller. Where the caller wrote the metas, their flags are constants
/// and the pairs that cannot both be writable are gone. Left to the
/// compiler it became a function of its own under the checks-first body,
/// 368 bytes that every pair then went through.
#[inline(always)]
fn duplicate_writable_scan(
    metas: &[InstructionAccount<'_>],
    account_views: &[&AccountView<'_>],
) -> ProgramResult {
    // One view per meta. Cutting the views to the metas' length gives both
    // lists one length, so the loop tests below cover every index. A list
    // of views that is too short is refused here, where it used to be
    // indexed: an index that can miss keeps a panic that prints the index
    // and the length, and that message links about 5 KB of number
    // formatting into any program where this is compiled as a function of
    // its own, with no caller's lengths in view.
    let Some(views) = account_views.get(..metas.len()) else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    let mut i = 0;
    while i < metas.len() {
        if metas[i].is_writable {
            let mut j = i + 1;
            while j < metas.len() {
                // One account named twice arrives as one record, so on
                // chain this is a pointer test.
                if metas[j].is_writable && crate::context::same_record(views[i], views[j]) {
                    return Err(ProgramError::AccountBorrowFailed);
                }
                j += 1;
            }
        }
        i += 1;
    }
    Ok(())
}

#[inline]
fn signer_authority_supplied(signers_seeds: &[Signer<'_, '_>]) -> bool {
    // PDA signer addresses are derived with the *calling* program id. A CPI
    // instruction only carries the callee id, so this layer cannot reproduce
    // that derivation without accidentally checking against the wrong
    // program. The SVM's `sol_invoke_signed` syscall performs the
    // authoritative seed validation and required-signer match. Preflight can
    // safely reject the unambiguous no-authority case and otherwise defer the
    // cryptographic check to the runtime.
    //
    // Host System-program emulation follows the same rule. It cannot know the
    // caller id either, so signed host tests should validate their PDA inputs
    // separately when caller-id correctness is the subject of the test.
    !signers_seeds.is_empty()
}

/// Per-account meta↔view correspondence + borrow-state validation, the
/// borrow-checked tier.
///
/// For each account: the view at index `i` must name the same address as
/// meta `i` (so the borrow check applies to the correct account), then
/// writable metas must be exclusively borrowable
/// ([`AccountView::check_borrow_mut`]) and read-only metas must be
/// shared-borrowable ([`AccountView::check_borrow`]). This is exactly the
/// per-account check Pinocchio's safe `invoke` performs before a CPI. No
/// signer, writability, or duplicate-writable validation happens here,
/// those belong to the default [`invoke_signed`] tier.
#[inline]
#[cfg_attr(target_os = "solana", allow(dead_code))]
fn validate_cpi_borrows(
    instruction: &InstructionView<'_, '_, '_, '_>,
    account_views: &[&AccountView<'_>],
) -> ProgramResult {
    if account_views.len() < instruction.accounts.len() {
        return Err(ProgramError::NotEnoughAccountKeys);
    }

    let mut i = 0;
    while i < instruction.accounts.len() {
        // The borrow state must be validated against the account the meta
        // actually names, not whatever view happens to sit at index `i`.
        // Without this, a caller passing views in a different order than
        // the metas would borrow-check the wrong (account, mutability)
        // pair and then reach `invoke_unchecked` with its aliasing
        // contract undischarged, UB from safe code. Pinocchio's safe
        // `invoke` keeps exactly this check for exactly this reason
        // (solana-instruction-view `cpi.rs`).
        if !address_eq(account_views[i].address(), instruction.accounts[i].address) {
            return Err(ProgramError::InvalidArgument);
        }
        if instruction.accounts[i].is_writable {
            account_views[i].check_borrow_mut()?;
        } else {
            account_views[i].check_borrow()?;
        }
        i += 1;
    }

    // Sweep the mutation-completeness hand-off gate once per CPI behind the
    // liveness branch, never reachable from the per-meta loop (the
    // 2026-07-09 bisect measured closure-reachable gate machinery at
    // ~+52 CU per router hop for ungated programs; see invoke_signed).
    if crate::write_policy::lamport_gate_active() {
        let mut m = 0;
        while m < instruction.accounts.len() {
            if instruction.accounts[m].is_writable {
                crate::write_policy::check_lamport_delegation(account_views[m].address())?;
            }
            m += 1;
        }
    }

    Ok(())
}

#[cfg(not(target_os = "solana"))]
fn is_host_system_transfer(instruction: &InstructionView<'_, '_, '_, '_>) -> bool {
    // `SYSTEM_PROGRAM_ID` is the all-zero address, so an OR-fold
    // is-zero check is equivalent to (and cheaper than) comparing
    // against the constant.
    crate::address::address_is_zero(instruction.program_id)
        && instruction.data.len() == 12
        && instruction.data[0..4] == [2, 0, 0, 0]
}

// This validator only walks `instruction.accounts` (address/signer/
// writable/borrow checks); it never inspects `instruction.data`; so it
// is not actually Transfer-specific. `emulate_host_system_create_account`,
// `emulate_host_system_allocate`, and `emulate_host_system_assign` below
// reuse it verbatim for their host emulations instead of duplicating the
// same four checks under a second name. `min_views` is each instruction's
// account arity (2 for Transfer/CreateAccount, 1 for Allocate/Assign): the
// emulations index `account_views[..min_views]` directly, so the guard
// must refuse a shorter hand-built view list before they do.
#[cfg(not(target_os = "solana"))]
fn validate_host_system_accounts(
    instruction: &InstructionView<'_, '_, '_, '_>,
    account_views: &[&AccountView<'_>],
    signers_seeds: &[Signer<'_, '_>],
    min_views: usize,
) -> ProgramResult {
    if account_views.len() < instruction.accounts.len() || account_views.len() < min_views {
        return Err(ProgramError::NotEnoughAccountKeys);
    }

    let mut i = 0;
    while i < instruction.accounts.len() {
        let expected = &instruction.accounts[i];
        let actual = account_views[i];

        if !address_eq(actual.address(), expected.address) {
            return Err(ProgramError::InvalidAccountData);
        }
        if expected.is_signer && !actual.is_signer() && !signer_authority_supplied(signers_seeds) {
            return Err(ProgramError::MissingRequiredSignature);
        }
        if expected.is_writable && !actual.is_writable() {
            return Err(ProgramError::Immutable);
        }
        // Mirror the on-chain default tier's borrow-state checks so the
        // host emulation is not *weaker* than the borrow-checked tier it
        // sits above (tier ordering: checked ≥ default > borrow_checked).
        if expected.is_writable {
            actual.check_borrow_mut()?;
        } else {
            actual.check_borrow()?;
        }

        i += 1;
    }

    Ok(())
}

#[cfg(not(target_os = "solana"))]
fn validate_host_system_transfer(
    instruction: &InstructionView<'_, '_, '_, '_>,
    account_views: &[&AccountView<'_>],
    signers_seeds: &[Signer<'_, '_>],
    min_views: usize,
) -> ProgramResult {
    validate_host_system_accounts(instruction, account_views, signers_seeds, min_views)?;
    // Sweep the mutation-completeness hand-off gate after the loop, matching the
    // on-chain tiers' once-per-CPI placement so the host emulation's
    // error surface (including the borrow-before-delegation precedence)
    // stays identical to on-chain.
    if crate::write_policy::lamport_gate_active() {
        let mut m = 0;
        while m < instruction.accounts.len() {
            if instruction.accounts[m].is_writable {
                crate::write_policy::check_lamport_delegation(account_views[m].address())?;
            }
            m += 1;
        }
    }

    validate_no_duplicate_writable(instruction, account_views)
}

#[cfg(not(target_os = "solana"))]
fn emulate_host_system_transfer(
    instruction: &InstructionView<'_, '_, '_, '_>,
    account_views: &[&AccountView<'_>],
) -> ProgramResult {
    let amount = u64::from_le_bytes([
        instruction.data[4],
        instruction.data[5],
        instruction.data[6],
        instruction.data[7],
        instruction.data[8],
        instruction.data[9],
        instruction.data[10],
        instruction.data[11],
    ]);
    let from = account_views[0];
    let to = account_views[1];

    // Pre-validate both sides against the lamport gate before
    // any balance mutation. Relying on the per-account `set_lamports`
    // funnel alone would debit `from` and then have `to` refused at the
    // funnel, destroying lamports in host state on the error path, a
    // transfer must be all-or-nothing.
    crate::write_policy::check_lamport_mutation(from.address())?;
    crate::write_policy::check_lamport_mutation(to.address())?;

    // The System Program checks the source before moving lamports. A
    // nonzero debit also requires the System Program to own the source.
    if from.data_len() != 0 {
        return Err(ProgramError::InvalidArgument);
    }
    if amount != 0 {
        from.check_owned_by(&crate::system::SYSTEM_PROGRAM_ID)?;
    }

    // Self-transfer (same address = same underlying account): net zero.
    // Handled explicitly because the compute-both-then-apply sequence
    // below would otherwise credit from the pre-debit balance and mint
    // `amount` out of thin air.
    if address_eq(from.address(), to.address()) {
        if from.lamports() < amount {
            return Err(ProgramError::InsufficientFunds);
        }
        return Ok(());
    }

    // Compute both post-balances before applying either, so an
    // arithmetic refusal (insufficient funds, overflow) also cannot
    // half-apply the transfer.
    let debited = from
        .lamports()
        .checked_sub(amount)
        .ok_or(ProgramError::InsufficientFunds)?;
    let credited = to
        .lamports()
        .checked_add(amount)
        .ok_or(ProgramError::ArithmeticOverflow)?;
    from.set_lamports(debited)?;
    to.set_lamports(credited)?;
    Ok(())
}

#[cfg(not(target_os = "solana"))]
fn is_host_system_create_account(instruction: &InstructionView<'_, '_, '_, '_>) -> bool {
    // `CreateAccount { lamports, space, owner }`,
    // `[0u32 LE][lamports: u64 LE][space: u64 LE][owner: 32 bytes]`
    // (52 bytes). See `hopper_system::encoders::encode_create_account`.
    crate::address::address_is_zero(instruction.program_id)
        && instruction.data.len() == 52
        && instruction.data[0..4] == [0, 0, 0, 0]
}

/// Host-only emulation of the System Program's `CreateAccount`.
///
/// Programs that build this CPI directly, via
/// [`crate::system::CreateAccount`], fund + allocate + assign a brand-new
/// account with it. (`hopper_init!` now issues `CreateAccountAllowPrefund`
/// instead; see [`emulate_host_system_create_account_allow_prefund`].)
/// Off-chain, the raw syscall wrappers ([`invoke_unchecked`] /
/// [`invoke_signed_unchecked`]) are no-ops by design (there is no runtime
/// to service the syscall), without this emulation the account is left
/// at its pre-CPI zero-length state and the header write that immediately
/// follows fails with `AccountDataTooSmall`, making every `init` /
/// `init_if_needed` context untestable end-to-end through a host harness.
/// This reproduces the System Program's own observable effect: debit
/// `from`, credit `to`, resize `to` to `space` (zero-filling the new
/// region, mirroring [`AccountView::resize`]'s on-chain growth
/// semantics), and assign `to`'s owner.
#[cfg(not(target_os = "solana"))]
fn emulate_host_system_create_account(
    instruction: &InstructionView<'_, '_, '_, '_>,
    account_views: &[&AccountView<'_>],
) -> ProgramResult {
    let lamports = u64::from_le_bytes(instruction.data[4..12].try_into().unwrap());
    let space = u64::from_le_bytes(instruction.data[12..20].try_into().unwrap()) as usize;
    let mut owner_bytes = [0u8; 32];
    owner_bytes.copy_from_slice(&instruction.data[20..52]);
    let owner = Address::new_from_array(owner_bytes);

    let from = account_views[0];
    let to = account_views[1];

    // The System Program refuses to create over an account that already
    // carries lamports or data, and callers leave that test to it, so the
    // emulation makes it: a creation gets the same refusal off chain that
    // it would get on chain.
    if to.lamports() != 0 || to.data_len() != 0 {
        return Err(ProgramError::AccountAlreadyInitialized);
    }

    // Pre-validate both sides against the lamport gate before any
    // balance mutation; see the identical note on
    // `emulate_host_system_transfer`.
    crate::write_policy::check_lamport_mutation(from.address())?;
    crate::write_policy::check_lamport_mutation(to.address())?;

    let debited = from
        .lamports()
        .checked_sub(lamports)
        .ok_or(ProgramError::InsufficientFunds)?;
    let credited = to
        .lamports()
        .checked_add(lamports)
        .ok_or(ProgramError::ArithmeticOverflow)?;
    from.set_lamports(debited)?;
    to.set_lamports(credited)?;

    to.resize(space)?;
    // SAFETY: `to` was validated writable by `validate_host_system_transfer`
    // (the generic meta-check reused above) before this point, and this
    // function stands in for the System Program's own CreateAccount
    // handler, the one caller the real runtime authorizes to assign a
    // fresh (System-owned, empty) account's owner.
    unsafe {
        to.assign(&owner);
    }

    Ok(())
}

#[cfg(not(target_os = "solana"))]
fn is_host_system_create_account_allow_prefund(
    instruction: &InstructionView<'_, '_, '_, '_>,
) -> bool {
    // `CreateAccountAllowPrefund { lamports, space, owner }`,
    // `[13u32 LE][lamports: u64 LE][space: u64 LE][owner: 32 bytes]`
    // (52 bytes). See
    // `hopper_system::encoders::encode_create_account_allow_prefund`.
    crate::address::address_is_zero(instruction.program_id)
        && instruction.data.len() == 52
        && instruction.data[0..4] == [13, 0, 0, 0]
}

/// Host-only emulation of the System Program's `CreateAccountAllowPrefund`.
///
/// `init` / `init_if_needed` (`hopper_init!` in `hopper-macros`) reaches
/// this CPI, via [`crate::system::CreateAccountAllowPrefund`], for every
/// account it creates, pre-funded or not. Off-chain the raw syscall
/// wrappers are no-ops, so without this emulation the account is left at
/// zero length and the header write that follows fails with
/// `AccountDataTooSmall`.
///
/// This reproduces the System Program handler's observable effect and
/// order (agave `system_processor.rs`, `create_account_allow_prefund`):
/// refuse an account that already carries data or a foreign owner, then
/// allocate `space` (zero-filled), assign `owner`, and finally transfer
/// the `lamports` delta from the funding account at index 1 when it is
/// nonzero. An existing balance on `to` is allowed; that is the
/// instruction's purpose. The lamport arithmetic is checked before any
/// mutation so a refused transfer leaves the account untouched, matching
/// the on-chain transaction rollback.
#[cfg(not(target_os = "solana"))]
fn emulate_host_system_create_account_allow_prefund(
    instruction: &InstructionView<'_, '_, '_, '_>,
    account_views: &[&AccountView<'_>],
) -> ProgramResult {
    let lamports = u64::from_le_bytes(instruction.data[4..12].try_into().unwrap());
    let space = u64::from_le_bytes(instruction.data[12..20].try_into().unwrap()) as usize;
    let mut owner_bytes = [0u8; 32];
    owner_bytes.copy_from_slice(&instruction.data[20..52]);
    let owner = Address::new_from_array(owner_bytes);

    let to = account_views[0];
    // SAFETY: the host emulator runs on one thread with no live CPI, so the
    // owner field cannot change while this reference is held; it is read
    // once and dropped before any mutation below.
    let system_owned = crate::address::address_is_zero(unsafe { to.owner() });
    if to.data_len() != 0 || !system_owned {
        return Err(ProgramError::AccountAlreadyInitialized);
    }

    let funding = if lamports > 0 {
        let from = *account_views
            .get(1)
            .ok_or(ProgramError::NotEnoughAccountKeys)?;
        // Pre-validate both sides against the lamport gate before any
        // mutation; see the identical note on `emulate_host_system_transfer`.
        crate::write_policy::check_lamport_mutation(from.address())?;
        crate::write_policy::check_lamport_mutation(to.address())?;
        let debited = from
            .lamports()
            .checked_sub(lamports)
            .ok_or(ProgramError::InsufficientFunds)?;
        let credited = to
            .lamports()
            .checked_add(lamports)
            .ok_or(ProgramError::ArithmeticOverflow)?;
        Some((from, debited, credited))
    } else {
        None
    };

    to.resize(space)?;
    // SAFETY: `to` was validated writable by `validate_host_system_transfer`
    // (the generic meta-check reused at the dispatch site) before this
    // point, and this function stands in for the System Program's own
    // handler, the one caller the real runtime authorizes to assign a
    // fresh (System-owned, empty) account's owner.
    unsafe {
        to.assign(&owner);
    }
    if let Some((from, debited, credited)) = funding {
        from.set_lamports(debited)?;
        to.set_lamports(credited)?;
    }
    Ok(())
}

#[cfg(not(target_os = "solana"))]
fn is_host_system_allocate(instruction: &InstructionView<'_, '_, '_, '_>) -> bool {
    // `Allocate { space }`, `[8u32 LE][space: u64 LE]` (12 bytes).
    // See `hopper_system::encoders::encode_allocate`.
    crate::address::address_is_zero(instruction.program_id)
        && instruction.data.len() == 12
        && instruction.data[0..4] == [8, 0, 0, 0]
}

/// Host-only emulation of the System Program's `Allocate`.
///
/// Programs that build this CPI directly, via [`crate::system::Allocate`],
/// reach it when they allocate a pre-funded System account by hand.
/// (`hopper_init!` used to issue Transfer, Allocate, and Assign for that
/// case and now issues one `CreateAccountAllowPrefund`.) Off-chain the raw
/// syscall wrappers are no-ops, so without this emulation the account is
/// left at zero length and any header write that follows fails with
/// `AccountDataTooSmall`. This reproduces the System Program's own
/// observable effect: resize the account to `space`, zero-filling the
/// new region (mirroring [`AccountView::resize`]'s on-chain growth
/// semantics). No lamports move in an `Allocate`, so unlike the
/// Transfer/CreateAccount emulations there is deliberately no mutation-completeness
/// lamport-mutation precheck here; the shared validator's
/// writable/borrow/delegation sweep is the whole gate, exactly as for
/// the real instruction.
#[cfg(not(target_os = "solana"))]
fn emulate_host_system_allocate(
    instruction: &InstructionView<'_, '_, '_, '_>,
    account_views: &[&AccountView<'_>],
) -> ProgramResult {
    let space = u64::from_le_bytes(instruction.data[4..12].try_into().unwrap()) as usize;
    let target = account_views[0];

    // The System Program refuses to allocate an account that already
    // carries data (the "account already in use" class of refusal).
    // `hopper_init!` only issues this CPI once it has already checked
    // `data_len() == 0` itself, but the guard is repeated here so an
    // `Allocate` CPI built directly (bypassing `hopper_init!`) gets the
    // same off-chain refusal it would get on-chain.
    if target.data_len() != 0 {
        return Err(ProgramError::AccountAlreadyInitialized);
    }

    target.resize(space)
}

#[cfg(not(target_os = "solana"))]
fn is_host_system_assign(instruction: &InstructionView<'_, '_, '_, '_>) -> bool {
    // `Assign { owner }`, `[1u32 LE][owner: 32 bytes]` (36 bytes).
    // See `hopper_system::encoders::encode_assign`.
    crate::address::address_is_zero(instruction.program_id)
        && instruction.data.len() == 36
        && instruction.data[0..4] == [1, 0, 0, 0]
}

/// Host-only emulation of the System Program's `Assign`.
///
/// The companion of [`emulate_host_system_allocate`] for programs that
/// allocate and assign a pre-funded System account by hand, via
/// [`crate::system::Assign`]. This reproduces the System Program's own observable
/// effect: set the account's owner. Like the real `Assign`, it moves no
/// lamports, so there is deliberately no mutation-completeness lamport-mutation
/// precheck; the shared validator's writable/borrow/delegation sweep is
/// the whole gate.
#[cfg(not(target_os = "solana"))]
fn emulate_host_system_assign(
    instruction: &InstructionView<'_, '_, '_, '_>,
    account_views: &[&AccountView<'_>],
) -> ProgramResult {
    let mut owner_bytes = [0u8; 32];
    owner_bytes.copy_from_slice(&instruction.data[4..36]);
    let owner = Address::new_from_array(owner_bytes);

    let target = account_views[0];

    // SAFETY: `target` was validated writable by
    // `validate_host_system_transfer` (the generic meta-check reused at
    // the dispatch site) before this point, and this function stands in
    // for the System Program's own Assign handler, the one caller the
    // real runtime authorizes to reassign a System-owned account's owner
    // (with the assignee's signature, which the same validator checked
    // against the builder's writable_signer meta).
    unsafe {
        target.assign(&owner);
    }

    Ok(())
}

// ---------------------------------------------------------------------

/// Invoke a CPI with full validation.
#[inline]
pub fn invoke<const ACCOUNTS: usize>(
    instruction: &InstructionView<'_, '_, '_, '_>,
    account_views: &[&AccountView<'_>; ACCOUNTS],
) -> ProgramResult {
    invoke_signed::<ACCOUNTS>(instruction, account_views, &[])
}

/// Host-only System Program emulation shared by the checked invoke tiers:
/// `Some` when the instruction is one of the emulated System instructions
/// (and carries its result), `None` when the caller should proceed to its
/// validation pass and the (no-op off-chain) syscall.
#[cfg(not(target_os = "solana"))]
#[inline]
fn emulate_host_system(
    instruction: &InstructionView<'_, '_, '_, '_>,
    account_views: &[&AccountView<'_>],
    signers_seeds: &[Signer<'_, '_>],
) -> Option<ProgramResult> {
    if is_host_system_transfer(instruction) {
        return Some(
            validate_host_system_transfer(instruction, account_views, signers_seeds, 2)
                .and_then(|()| emulate_host_system_transfer(instruction, account_views)),
        );
    }
    if is_host_system_create_account(instruction) {
        return Some(
            validate_host_system_transfer(instruction, account_views, signers_seeds, 2)
                .and_then(|()| emulate_host_system_create_account(instruction, account_views)),
        );
    }
    if is_host_system_create_account_allow_prefund(instruction) {
        return Some(
            validate_host_system_transfer(instruction, account_views, signers_seeds, 1).and_then(
                |()| emulate_host_system_create_account_allow_prefund(instruction, account_views),
            ),
        );
    }
    if is_host_system_allocate(instruction) {
        return Some(
            validate_host_system_transfer(instruction, account_views, signers_seeds, 1)
                .and_then(|()| emulate_host_system_allocate(instruction, account_views)),
        );
    }
    if is_host_system_assign(instruction) {
        return Some(
            validate_host_system_transfer(instruction, account_views, signers_seeds, 1)
                .and_then(|()| emulate_host_system_assign(instruction, account_views)),
        );
    }
    None
}

/// Invoke a signed CPI with full validation.
///
/// Every check runs before the first account record is written. Where the
/// metas are written from the views next to the call, the checks they
/// cannot fail are not compiled.
#[inline]
pub fn invoke_signed<const ACCOUNTS: usize>(
    instruction: &InstructionView<'_, '_, '_, '_>,
    account_views: &[&AccountView<'_>; ACCOUNTS],
    signers_seeds: &[Signer<'_, '_>],
) -> ProgramResult {
    #[cfg(not(target_os = "solana"))]
    if let Some(result) = emulate_host_system(instruction, &account_views[..], signers_seeds) {
        return result;
    }

    invoke_signed_checks_first::<ACCOUNTS>(instruction, account_views, signers_seeds)
}

/// [`invoke_signed`] with each account's record written as soon as its
/// checks pass.
///
/// The checks, their order and every refusal are the same. The two differ
/// only in what the compiler makes of them, and [`invoke_signed`] is the
/// cheaper in most callers. The token interface's `TransferChecked` is the
/// measured exception: 48 compute units and 680 bytes less in this order.
/// Measure a call before moving it here.
#[inline]
pub fn invoke_signed_in_one_pass<const ACCOUNTS: usize>(
    instruction: &InstructionView<'_, '_, '_, '_>,
    account_views: &[&AccountView<'_>; ACCOUNTS],
    signers_seeds: &[Signer<'_, '_>],
) -> ProgramResult {
    #[cfg(not(target_os = "solana"))]
    if let Some(result) = emulate_host_system(instruction, &account_views[..], signers_seeds) {
        return result;
    }

    let metas_len = instruction.accounts.len();

    // Fused validate+build. `check_meta` runs the default tier's
    // per-account contract, address identity, required-signer
    // presence (or supplied PDA authority), writability coverage,
    // and borrow state, in the *same* pass that materializes each
    // `CpiAccount` scratch slot. `post_check` then runs the mutation-completeness
    // lamport-delegation sweep (once per CPI, gate-liveness-guarded; see
    // the note at the sweep) and the duplicate-writable footgun scan,
    // then the syscall.
    dispatch_cpi_fixed::<ACCOUNTS>(
        instruction,
        account_views,
        signers_seeds,
        metas_len,
        |i| {
            // `dispatch_cpi_fixed` calls this for an index below both
            // lengths. Asked as a test, so no panic is compiled here.
            let (Some(expected), Some(actual)) =
                (instruction.accounts.get(i), account_views.get(i))
            else {
                return Err(ProgramError::NotEnoughAccountKeys);
            };

            if !address_eq(actual.address(), expected.address) {
                return Err(ProgramError::InvalidAccountData);
            }

            if expected.is_signer
                && !actual.is_signer()
                && !signer_authority_supplied(signers_seeds)
            {
                return Err(ProgramError::MissingRequiredSignature);
            }

            if expected.is_writable && !actual.is_writable() {
                return Err(ProgramError::Immutable);
            }

            if expected.is_writable {
                actual.check_borrow_mut()?;
            } else {
                actual.check_borrow()?;
            }

            Ok(())
        },
        || {
            // A writable CPI meta delegates unbounded data and
            // lamport mutation to the callee. The delegation sweep runs
            // ONCE per CPI here (not per meta) behind a liveness branch:
            // keeping gate machinery reachable from the per-meta closure
            // was measured to force spill-heavy codegen costing ~+52 CU
            // per router hop for ungated programs (2026-07-09 bisect).
            // Gated programs are still refused before the syscall.
            if crate::write_policy::lamport_gate_active() {
                for (meta, view) in instruction.accounts.iter().zip(account_views.iter()) {
                    if meta.is_writable {
                        crate::write_policy::check_lamport_delegation(view.address())?;
                    }
                }
            }
            validate_no_duplicate_writable(instruction, &account_views[..])
        },
    )
}

/// Fused validate-and-build for the fixed-array CPI tiers, plus the syscall
/// (a no-op off-chain). Shared tail of the fixed-array invoke tiers.
///
/// Performs ONE pass over the account array: for each meta index `i` in
/// `0..metas_len` it runs the tier-specific per-account check (`check_meta`)
/// AND writes the `CpiAccount` scratch slot in the same iteration, replacing
/// the previous validate-walk-then-build-walk pair. Slots `metas_len..
/// ACCOUNTS` (account infos with no corresponding meta) are build-only, as
/// before. `post_check` runs once after the pass; e.g. the default tier's
/// duplicate-writable scan, which needs the full meta list, and before the
/// syscall.
///
/// Fusing preserves observable behavior exactly: `check_meta` is invoked in
/// ascending meta order, so the first failing meta returns the same error at
/// the same point as the prior split; building a `CpiAccount` only records
/// the account's entry-time length, which is the same value whenever it is
/// recorded, and `CpiAccount` is `Copy`, so a `?` early-return from
/// `check_meta` or `post_check` discards the never-read `MaybeUninit` scratch
/// with no drop and no observable difference.
///
/// Validation is the **caller's** responsibility via the two closures: every
/// caller must run at least the borrow-state checks over `account_views` (see
/// [`invoke_signed`] and [`invoke_signed_borrow_checked`]), which discharges
/// the `invoke_unchecked` safety contract.
#[inline]
fn dispatch_cpi_fixed<const ACCOUNTS: usize>(
    instruction: &InstructionView<'_, '_, '_, '_>,
    account_views: &[&AccountView<'_>; ACCOUNTS],
    signers_seeds: &[Signer<'_, '_>],
    metas_len: usize,
    check_meta: impl Fn(usize) -> ProgramResult,
    post_check: impl FnOnce() -> ProgramResult,
) -> ProgramResult {
    if ACCOUNTS < metas_len {
        return Err(ProgramError::NotEnoughAccountKeys);
    }

    let mut cpi_accounts: [MaybeUninit<CpiAccount<'_>>; ACCOUNTS] =
        // SAFETY: an array of `MaybeUninit<T>` is valid in any initialization
        // state, so materializing it uninitialized is sound; every element is
        // written by the loop below before it is read, and on an early
        // `?`-return the array is discarded unread (`CpiAccount` is `Copy`, so
        // no drop runs on the partially-filled scratch).
        unsafe { MaybeUninit::uninit().assume_init() };

    let mut i = 0;
    while i < ACCOUNTS {
        if i < metas_len {
            check_meta(i)?;
        }
        cpi_accounts[i] = MaybeUninit::new(CpiAccount::from(account_views[i]));
        i += 1;
    }

    post_check()?;

    // SAFETY: the loop above initialized all `ACCOUNTS` elements, and
    // `MaybeUninit<T>` has the same layout as `T`, so reinterpreting the
    // array as `[CpiAccount; ACCOUNTS]` reads only initialized memory.
    let accounts: &[CpiAccount<'_>; ACCOUNTS] =
        unsafe { &*(cpi_accounts.as_ptr() as *const [CpiAccount<'_>; ACCOUNTS]) };

    // SAFETY: `check_meta`/`post_check` validated the borrow state of each
    // account view (writable metas exclusively borrowable, read-only metas
    // shared-borrowable), so no live borrow conflicts with the runtime's
    // access during the CPI, exactly the invariant
    // `invoke_unchecked`/`invoke_signed_unchecked` require.
    unsafe { invoke_signed_unchecked(instruction, accounts.as_slice(), signers_seeds) }
}

/// The tier Hopper's own instruction builders invoke through.
///
/// A builder derives every meta from the view it passes at the same index,
/// so meta and view name the same account by construction and the address
/// check of [`invoke_signed`] has nothing to find. What stays is what
/// soundness needs: writable metas must be exclusively borrowable and
/// read-only metas shared-borrowable, so no live Rust borrow sees the
/// callee's writes, and, when a lamport write policy is installed, every
/// writable meta must be one the policy lets the instruction hand off.
///
/// Signer and writable privileges are left to the runtime, which refuses
/// an escalation before the callee runs; the early refusals
/// [`invoke_signed`] adds are diagnostics, not protection. So is its
/// repeated-writable scan: the System, Token, and Token-2022 programs these
/// builders target handle one account named twice (a self-transfer moves
/// nothing; `CreateAccount` onto its own payer fails in the System
/// Program). This is the shape of Pinocchio's builders, with the lamport
/// gate on top.
///
/// Off chain the supported System instructions are emulated exactly as in
/// [`invoke_signed`].
#[inline(always)]
pub(crate) fn invoke_signed_builder<const ACCOUNTS: usize>(
    instruction: &InstructionView<'_, '_, '_, '_>,
    account_views: &[&AccountView<'_>; ACCOUNTS],
    signers_seeds: &[Signer<'_, '_>],
) -> ProgramResult {
    #[cfg(not(target_os = "solana"))]
    if let Some(result) = emulate_host_system(instruction, &account_views[..], signers_seeds) {
        return result;
    }

    // A plain loop and no closures: builders are inlined into the handler,
    // and a closure-shaped body there gets outlined with its captures
    // passed through the stack.
    let metas = instruction.accounts;
    let mut i = 0;
    while i < ACCOUNTS {
        if i < metas.len() {
            if metas[i].is_writable {
                account_views[i].check_borrow_mut()?;
            } else {
                account_views[i].check_borrow()?;
            }
        }
        i += 1;
    }
    if crate::write_policy::lamport_gate_active() {
        check_builder_delegation(metas, &account_views[..])?;
    }

    let mut cpi_accounts: [MaybeUninit<CpiAccount<'_>>; ACCOUNTS] =
        // SAFETY: an array of `MaybeUninit<T>` is valid in any initialization
        // state; every element is written below before it is read.
        unsafe { MaybeUninit::uninit().assume_init() };
    let mut j = 0;
    while j < ACCOUNTS {
        cpi_accounts[j] = MaybeUninit::new(CpiAccount::from(account_views[j]));
        j += 1;
    }
    // SAFETY: the loop above initialized all `ACCOUNTS` elements, and
    // `MaybeUninit<T>` has the layout of `T`.
    let accounts: &[CpiAccount<'_>; ACCOUNTS] =
        unsafe { &*(cpi_accounts.as_ptr() as *const [CpiAccount<'_>; ACCOUNTS]) };

    // SAFETY: every meta's account passed its borrow check above (writable
    // metas exclusively borrowable, read-only metas shared-borrowable), the
    // invariant `invoke_signed_unchecked` requires.
    unsafe { invoke_signed_unchecked(instruction, accounts.as_slice(), signers_seeds) }
}

/// [`invoke_signed_builder`] with the repeated-writable refusal of
/// [`invoke_signed`] kept.
///
/// For callees that accept one account named twice where a caller almost
/// never means it: an SPL Token transfer from an account to itself
/// succeeds and moves nothing, so a program that credits a deposit after
/// such a transfer would credit tokens it never received. The Token and
/// Token-2022 builders invoke through this tier.
#[inline(always)]
pub(crate) fn invoke_signed_builder_distinct<const ACCOUNTS: usize>(
    instruction: &InstructionView<'_, '_, '_, '_>,
    account_views: &[&AccountView<'_>; ACCOUNTS],
    signers_seeds: &[Signer<'_, '_>],
) -> ProgramResult {
    validate_no_duplicate_writable(instruction, &account_views[..])?;
    invoke_signed_builder(instruction, account_views, signers_seeds)
}

/// Invoke the System Program's fixed Transfer instruction.
///
/// This is a closed effect boundary: the program, discriminator, accounts
/// and privileges are constructed here. The builtin only moves lamports,
/// so neither account can be resized by this call. In particular, do not
/// use the lamports-only record constructor for a caller-selected opcode
/// or program. Both accounts need lamport permission, not the whole-data
/// delegation required by an arbitrary writable CPI.
///
/// `SIGNED` says whether `signers` is passed on. A transfer that signs for
/// nothing says `false` and hands in an empty list.
#[inline(always)]
pub(crate) fn invoke_system_transfer<const SIGNED: bool>(
    from: &AccountView<'_>,
    to: &AccountView<'_>,
    lamports: u64,
    signers: &[Signer<'_, '_>],
) -> ProgramResult {
    let data = crate::system::encoders::encode_transfer(lamports);
    let metas = [
        InstructionAccount::writable_signer(from.address()),
        InstructionAccount::writable(to.address()),
    ];
    let instruction = InstructionView {
        program_id: &crate::system::SYSTEM_PROGRAM_ID,
        data: &data,
        accounts: &metas,
    };

    #[cfg(not(target_os = "solana"))]
    {
        validate_host_system_accounts(&instruction, &[from, to], signers, 2)?;
        crate::write_policy::check_lamport_pair(from.address(), to.address())?;
        validate_no_duplicate_writable(&instruction, &[from, to])?;
        emulate_host_system_transfer(&instruction, &[from, to])
    }

    #[cfg(target_os = "solana")]
    {
        from.check_borrow_mut()?;
        to.check_borrow_mut()?;
        crate::write_policy::check_lamport_pair(from.address(), to.address())?;
        let records = [
            // SAFETY: this function constructs only the builtin System
            // Transfer, which cannot change either account's data length.
            unsafe { CpiAccount::lamports_only(from) },
            // SAFETY: the recipient of System Transfer is only credited.
            unsafe { CpiAccount::lamports_only(to) },
        ];
        // Each meta is constructed from the corresponding view above. Both
        // accounts passed exclusive-borrow and lamport checks. This fixed
        // builtin cannot exercise data-write authority. The runtime
        // verifies signer and writable privileges.
        if SIGNED {
            // SAFETY: the metas, checks and builtin described above.
            unsafe { invoke_signed_unchecked(&instruction, &records, signers) }
        } else {
            // SAFETY: the metas, checks and builtin described above.
            unsafe { invoke_unsigned_unchecked(&instruction, &records) }
        }
    }
}

/// [`invoke_signed_builder`] for a System create of `to` funded by `from`.
///
/// The System program only debits the funding account, so its record goes
/// out without the entry-time length being written down first, and it
/// creates only an account that holds no data, so the created account's
/// entry-time length is written down as zero without a read. The two
/// accounts arrive as two references, not as an array built to be read
/// back. Every other check of the builder tier runs unchanged, eliding only
/// the ambient gate probe when `entry_ungated` proves an ungated VM entry.
///
/// # Safety
///
/// On Solana targets, the caller must have already verified any active
/// ambient lamport gate for `[to, from]` or established an ungated top-level
/// VM entrypoint where no `WriteGate` is installed.
#[inline(always)]
pub(crate) unsafe fn invoke_signed_funded_create_at(
    instruction: &InstructionView<'_, '_, '_, '_>,
    to: &AccountView<'_>,
    from: &AccountView<'_>,
    signers_seeds: &[Signer<'_, '_>],
) -> ProgramResult {
    #[cfg(not(target_os = "solana"))]
    if let Some(result) = emulate_host_system(instruction, &[to, from], signers_seeds) {
        return result;
    }

    to.check_borrow_mut()?;
    from.check_borrow_mut()?;
    #[cfg(not(target_os = "solana"))]
    if crate::write_policy::lamport_gate_active() {
        check_builder_delegation(instruction.accounts, &[to, from])?;
    }
    let accounts = [
        // SAFETY: the instruction is a System create of `to`.
        unsafe { CpiAccount::created(to) },
        // SAFETY: the instruction is a System create, which transfers
        // lamports out of its funding account and does nothing else to it.
        unsafe { CpiAccount::lamports_only(from) },
    ];
    // SAFETY: both accounts passed the exclusive-borrow test above, the
    // invariant `invoke_signed_unchecked` requires.
    unsafe { invoke_signed_unchecked(instruction, accounts.as_slice(), signers_seeds) }
}

/// The lamport-delegation sweep of [`invoke_signed_builder`], run only when
/// a write policy is installed. Out of line so the builders' inlined body
/// stays the ungated path.
#[cold]
#[inline(never)]
fn check_builder_delegation(
    metas: &[crate::instruction::InstructionAccount<'_>],
    account_views: &[&AccountView<'_>],
) -> ProgramResult {
    let mut i = 0;
    while i < metas.len() && i < account_views.len() {
        if metas[i].is_writable {
            crate::write_policy::check_lamport_delegation(account_views[i].address())?;
        }
        i += 1;
    }
    Ok(())
}

/// Invoke with a dynamic number of accounts (bounded by const generic).
#[inline]
pub fn invoke_with_bounds<const MAX_ACCOUNTS: usize>(
    instruction: &InstructionView<'_, '_, '_, '_>,
    account_views: &[&AccountView<'_>],
) -> ProgramResult {
    invoke_signed_with_bounds::<MAX_ACCOUNTS>(instruction, account_views, &[])
}

/// Signed invoke with a dynamic number of accounts (bounded by const generic).
#[inline]
pub fn invoke_signed_with_bounds<const MAX_ACCOUNTS: usize>(
    instruction: &InstructionView<'_, '_, '_, '_>,
    account_views: &[&AccountView<'_>],
    signers_seeds: &[Signer<'_, '_>],
) -> ProgramResult {
    invoke_signed_bounded::<MAX_ACCOUNTS>(instruction, account_views, signers_seeds, false)
}

/// [`invoke_signed_with_bounds`] for an instruction that carries several
/// inner instructions and therefore names one account through several
/// writable metas on purpose: the SPL Token `Batch` (255), whose account
/// list is the concatenation of every inner instruction's accounts.
///
/// Every other check of the default tier runs unchanged (address match per
/// meta, signer and writability coverage, borrow state per meta, the
/// lamport hand-off gate). Only the duplicate-writable refusal is skipped,
/// because for a batch the repeat is the contract, not the footgun. The
/// runtime serializes a repeated account once and marks the later metas as
/// duplicates, so the callee sees one account through every one of them.
/// This low-level function does not parse inner instructions. `TokenBatch`
/// separately refuses repeated writable accounts within each appended
/// instruction; custom callers must establish their own alias policy.
#[inline]
pub fn invoke_signed_batch_with_bounds<const MAX_ACCOUNTS: usize>(
    instruction: &InstructionView<'_, '_, '_, '_>,
    account_views: &[&AccountView<'_>],
    signers_seeds: &[Signer<'_, '_>],
) -> ProgramResult {
    invoke_signed_bounded::<MAX_ACCOUNTS>(instruction, account_views, signers_seeds, true)
}

// Not inlined: the scratch array is MAX_ACCOUNTS CpiAccounts, and a
// token builder that inlines this on top of its own meta and view arrays
// overflows the 4 KiB frame.
#[inline(never)]
fn invoke_signed_bounded<const MAX_ACCOUNTS: usize>(
    instruction: &InstructionView<'_, '_, '_, '_>,
    account_views: &[&AccountView<'_>],
    signers_seeds: &[Signer<'_, '_>],
    repeated_writable_allowed: bool,
) -> ProgramResult {
    if account_views.len() > MAX_ACCOUNTS {
        return Err(ProgramError::InvalidArgument);
    }

    #[cfg(not(target_os = "solana"))]
    if let Some(result) = emulate_host_system(instruction, account_views, signers_seeds) {
        return result;
    }

    let metas_len = instruction.accounts.len();
    let count = account_views.len();
    if count < metas_len {
        return Err(ProgramError::NotEnoughAccountKeys);
    }

    let mut cpi_accounts: [MaybeUninit<CpiAccount<'_>>; MAX_ACCOUNTS] =
        // SAFETY: an array of `MaybeUninit<T>` is valid in any initialization
        // state; the first `count` slots are written before being read below,
        // and on an early `?`-return the array is discarded unread
        // (`CpiAccount` is `Copy`, so no drop runs on the partial scratch).
        unsafe { MaybeUninit::uninit().assume_init() };

    // Fused validate+build (default tier, dynamic): one pass runs the default
    // per-account contract for each meta AND writes its scratch slot; slots
    // `metas_len..count` are build-only. The duplicate-writable scan runs
    // afterward, exactly as `validate_cpi_accounts` ordered it.
    let mut i = 0;
    while i < count {
        let actual = account_views[i];
        if i < metas_len {
            let expected = &instruction.accounts[i];

            if !address_eq(actual.address(), expected.address) {
                return Err(ProgramError::InvalidAccountData);
            }

            if expected.is_signer
                && !actual.is_signer()
                && !signer_authority_supplied(signers_seeds)
            {
                return Err(ProgramError::MissingRequiredSignature);
            }

            if expected.is_writable && !actual.is_writable() {
                return Err(ProgramError::Immutable);
            }

            if expected.is_writable {
                actual.check_borrow_mut()?;
            } else {
                actual.check_borrow()?;
            }
        }
        cpi_accounts[i] = MaybeUninit::new(CpiAccount::from(actual));
        i += 1;
    }

    // Sweep the mutation-completeness hand-off gate once per CPI behind the
    // liveness branch (never reachable from the hot per-meta loop; see
    // the 2026-07-09 bisect note in `invoke_signed`'s sweep).
    if crate::write_policy::lamport_gate_active() {
        let mut m = 0;
        while m < instruction.accounts.len() {
            if instruction.accounts[m].is_writable {
                crate::write_policy::check_lamport_delegation(account_views[m].address())?;
            }
            m += 1;
        }
    }

    if !repeated_writable_allowed {
        validate_no_duplicate_writable(instruction, account_views)?;
    }

    // SAFETY: the loop above initialized the first `count` slots, and
    // `MaybeUninit<T>` shares `T`'s layout, so reading exactly that prefix
    // reads only initialized memory.
    let accounts = unsafe {
        core::slice::from_raw_parts(cpi_accounts.as_ptr() as *const CpiAccount<'_>, count)
    };

    // SAFETY: Every account was checked above against the instruction's metas
    // (address, privilege, borrow state), which is the contract of the
    // unchecked call.
    unsafe { invoke_signed_unchecked(instruction, accounts, signers_seeds) }
}

// -- SIMD-0339 dedup-aware path ---------------------------------------

/// Locate the deduplicated info that carries `address` (linear scan).
#[inline]
fn find_info(infos: &[&AccountView<'_>], address: &Address) -> Option<usize> {
    let mut i = 0;
    while i < infos.len() {
        if address_eq(infos[i].address(), address) {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Validate metas against a **deduplicated** info set (matched by pubkey).
///
/// Unlike the default tier's positional validation, `infos` is *not*
/// positionally aligned
/// with `instruction.accounts`: it holds exactly one [`AccountView`] per
/// unique address. Each meta is resolved to its info by address. Signer
/// presence (or supplied PDA authority), writability coverage,
/// per-account borrow state, and the duplicate-writable footgun are all
/// enforced over the full (un-deduplicated) meta list, so collapsing the
/// info list never weakens what the default tier checks.
#[inline]
fn validate_cpi_accounts_deduped(
    instruction: &InstructionView<'_, '_, '_, '_>,
    infos: &[&AccountView<'_>],
    signers_seeds: &[Signer<'_, '_>],
) -> ProgramResult {
    // Duplicate-writable footgun: two writable metas naming one account.
    // The infos are deduped, so `validate_no_duplicate_writable`'s
    // view-pair scan cannot observe it, check meta addresses directly.
    let mut i = 0;
    while i < instruction.accounts.len() {
        if instruction.accounts[i].is_writable {
            let mut j = i + 1;
            while j < instruction.accounts.len() {
                if instruction.accounts[j].is_writable
                    && address_eq(
                        instruction.accounts[i].address,
                        instruction.accounts[j].address,
                    )
                {
                    return Err(ProgramError::AccountBorrowFailed);
                }
                j += 1;
            }
        }
        i += 1;
    }

    let mut i = 0;
    while i < instruction.accounts.len() {
        let expected = &instruction.accounts[i];
        // Resolve this meta to its unique account-info by pubkey. A meta
        // whose account was never supplied as an info is a malformed CPI.
        let info = match find_info(infos, expected.address) {
            Some(idx) => infos[idx],
            None => return Err(ProgramError::NotEnoughAccountKeys),
        };

        if expected.is_signer && !info.is_signer() && !signer_authority_supplied(signers_seeds) {
            return Err(ProgramError::MissingRequiredSignature);
        }
        if expected.is_writable && !info.is_writable() {
            return Err(ProgramError::Immutable);
        }
        // Borrow state is checked per meta; `check_borrow`/`check_borrow_mut`
        // only *inspect* the borrow flag (they do not acquire), so resolving
        // several metas to the same info and checking each is sound. A
        // writable meta demands exclusive borrowability of that one info,
        // which is exactly the OR-merged requirement dedup must preserve.
        if expected.is_writable {
            info.check_borrow_mut()?;
        } else {
            info.check_borrow()?;
        }
        i += 1;
    }

    // Sweep the mutation-completeness hand-off gate over the full, non-deduplicated meta
    // list (dedup collapses infos, never the delegation requirement),
    // swept once per CPI behind the liveness branch, never reachable
    // from the per-meta loop (2026-07-09 bisect; see invoke_signed).
    if crate::write_policy::lamport_gate_active() {
        let mut m = 0;
        while m < instruction.accounts.len() {
            let expected = &instruction.accounts[m];
            if expected.is_writable {
                if let Some(idx) = find_info(infos, expected.address) {
                    crate::write_policy::check_lamport_delegation(infos[idx].address())?;
                }
            }
            m += 1;
        }
    }

    Ok(())
}

/// Invoke a CPI whose account-info list has been **deduplicated by pubkey**,
/// the SIMD-0339 fewest-infos-per-CPI optimization.
///
/// `instruction.accounts` (the metas) may reference the same account in
/// several positions and the callee still sees that full ordered list.
/// `infos`, by contrast, holds exactly one [`AccountView`] per unique
/// address. Because the SVM resolves account-infos to metas by pubkey, N
/// metas of one account need only ONE info; under SIMD-0339 every distinct
/// info also costs CU, so collapsing them is a measurable saving that a
/// naive one-info-per-meta builder cannot claim.
///
/// `infos.len()` must be `<= MAX_INFOS` (the deduped list is what is handed
/// to the syscall). Validation runs over the full, un-deduplicated meta
/// list via the private `validate_cpi_accounts_deduped` helper, so this path is
/// strict as the default [`invoke_signed`] tier.
#[inline]
pub fn invoke_signed_deduped<const MAX_INFOS: usize>(
    instruction: &InstructionView<'_, '_, '_, '_>,
    infos: &[&AccountView<'_>],
    signers_seeds: &[Signer<'_, '_>],
) -> ProgramResult {
    if infos.len() > MAX_INFOS {
        return Err(ProgramError::InvalidArgument);
    }

    validate_cpi_accounts_deduped(instruction, infos, signers_seeds)?;
    // SAFETY: the full deduplicated validator above establishes address
    // correspondence, privileges, borrow state and delegation permission.
    unsafe { submit_deduped::<MAX_INFOS>(instruction, infos, signers_seeds) }
}

/// Invoke with deduplicated infos and caller-provided ABI record storage.
///
/// Unlike the const-capacity stack entry point, the scratch can reside in
/// explicitly allocated heap memory. Its length must cover every unique
/// info, up to the runtime's CPI info ceiling. This does not relax the
/// cluster's limits or the ordinary privilege, borrow and delegation checks.
/// Scratch contents are not part of the API and must not be reused as records
/// for a subsequent CPI.
#[inline]
pub fn invoke_signed_deduped_in<'a>(
    instruction: &InstructionView<'_, '_, '_, '_>,
    infos: &[&'a AccountView<'a>],
    signers_seeds: &[Signer<'_, '_>],
    scratch: &mut [MaybeUninit<CpiAccount<'a>>],
) -> ProgramResult {
    if infos.len() > scratch.len() || infos.len() > MAX_CPI_ACCOUNTS {
        return Err(ProgramError::InvalidArgument);
    }
    validate_cpi_accounts_deduped(instruction, infos, signers_seeds)?;
    // SAFETY: the full validator established correspondence, privileges,
    // borrows and delegation for this invocation.
    unsafe { submit_deduped_in(instruction, infos, signers_seeds, scratch) }
}

/// Submit a deduplicated instruction after its caller has validated every
/// ordered meta against the info it names. Keep record storage in a
/// separate frame from the builder's ordered metas.
///
/// # Safety
///
/// Each meta must resolve to its corresponding info, whose signer and
/// writable privileges, live borrows and delegation policy have been
/// checked for this call. No account may change between those checks and
/// submission. Duplicate writable metas must have been refused unless
/// the caller explicitly permits aliases under the callee's contract.
/// Every occurrence must be checked against its deduplicated info.
#[inline(never)]
pub(crate) unsafe fn submit_deduped<const MAX_INFOS: usize>(
    instruction: &InstructionView<'_, '_, '_, '_>,
    infos: &[&AccountView<'_>],
    signers_seeds: &[Signer<'_, '_>],
) -> ProgramResult {
    if infos.len() > MAX_INFOS {
        return Err(ProgramError::InvalidArgument);
    }

    #[cfg(not(target_os = "solana"))]
    if is_host_system_transfer(instruction) {
        // The caller accepts any info order. Resolve the System transfer's
        // positional metas by address just as the SVM does; an extra info must
        // never be mistaken for the debited account.
        if instruction.accounts.len() < 2 {
            return Err(ProgramError::NotEnoughAccountKeys);
        }
        let source = find_info(infos, instruction.accounts[0].address)
            .ok_or(ProgramError::NotEnoughAccountKeys)?;
        let destination = find_info(infos, instruction.accounts[1].address)
            .ok_or(ProgramError::NotEnoughAccountKeys)?;
        return emulate_host_system_transfer(instruction, &[infos[source], infos[destination]]);
    }

    let mut cpi_accounts: [MaybeUninit<CpiAccount<'_>>; MAX_INFOS] =
        // SAFETY: an array of `MaybeUninit<T>` is valid in any initialization
        // state, so materializing it uninitialized is sound; the first
        // `count` elements are written below before they are read.
        unsafe { MaybeUninit::uninit().assume_init() };

    let count = infos.len();
    let mut i = 0;
    while i < count {
        cpi_accounts[i] = MaybeUninit::new(CpiAccount::from(infos[i]));
        i += 1;
    }

    // SAFETY: the loop initialized the first `count` elements, and
    // `MaybeUninit<T>` shares `T`'s layout, so reading exactly that prefix
    // reads only initialized memory.
    let accounts = unsafe {
        core::slice::from_raw_parts(cpi_accounts.as_ptr() as *const CpiAccount<'_>, count)
    };

    // SAFETY: the caller's contract establishes the required correspondence,
    // privileges and borrow state for the initialized account records.
    unsafe { invoke_signed_unchecked(instruction, accounts, signers_seeds) }
}

/// Submit using the caller's record buffer, rebuilding its live prefix on
/// every call.
///
/// # Safety
///
/// Same contract as submit_deduped: all metas have been validated against
/// their infos, including current borrows and delegation. Any repeated
/// writable roles must be explicitly permitted by the caller.
#[inline(always)]
pub(crate) unsafe fn submit_deduped_in<'a>(
    instruction: &InstructionView<'_, '_, '_, '_>,
    infos: &[&'a AccountView<'a>],
    signers_seeds: &[Signer<'_, '_>],
    scratch: &mut [MaybeUninit<CpiAccount<'a>>],
) -> ProgramResult {
    if infos.len() > scratch.len() {
        return Err(ProgramError::InvalidArgument);
    }
    #[cfg(not(target_os = "solana"))]
    if is_host_system_transfer(instruction) {
        // The caller accepts any info order. Resolve the System transfer's
        // positional metas by address just as the SVM does; an extra info must
        // never be mistaken for the debited account.
        if instruction.accounts.len() < 2 {
            return Err(ProgramError::NotEnoughAccountKeys);
        }
        let source = find_info(infos, instruction.accounts[0].address)
            .ok_or(ProgramError::NotEnoughAccountKeys)?;
        let destination = find_info(infos, instruction.accounts[1].address)
            .ok_or(ProgramError::NotEnoughAccountKeys)?;
        return emulate_host_system_transfer(instruction, &[infos[source], infos[destination]]);
    }

    let count = infos.len();
    for (slot, info) in scratch.iter_mut().zip(infos.iter().copied()) {
        slot.write(CpiAccount::from(info));
    }
    // SAFETY: the loop initialized exactly count slots, and MaybeUninit
    // has the same layout as its contained record.
    let accounts =
        unsafe { core::slice::from_raw_parts(scratch.as_ptr().cast::<CpiAccount<'a>>(), count) };

    // SAFETY: the caller's contract establishes the required correspondence,
    // privileges and borrow state for the initialized account records.
    unsafe { invoke_signed_unchecked(instruction, accounts, signers_seeds) }
}

// -- Forwarding -------------------------------------------------------

/// [`forward_with_flags`] flag bit: the called program may write the account.
pub const FORWARD_WRITABLE: u8 = 1 << 0;
/// [`forward_with_flags`] flag bit: the called program sees the account as a
/// signer.
pub const FORWARD_SIGNER: u8 = 1 << 1;

const HEADER_SIGNER: u32 = 0x0000_FF00;
const HEADER_WRITABLE: u32 = 0x00FF_0000;

/// The widest forwarded call whose metas and account records share one
/// stack frame: 16 and 56 bytes an account, inside the 4 KiB SBF frame.
const FORWARD_ONE_FRAME: usize = 48;

/// The borrow test for an account that holds a borrow: a writable hand-off
/// needs none, a read-only one tolerates shared borrows.
#[cfg(target_os = "solana")]
#[cold]
#[inline(never)]
fn forward_borrowed(state: u8, writable: bool) -> ProgramResult {
    if writable || state == 0 {
        Err(ProgramError::AccountBorrowFailed)
    } else {
        Ok(())
    }
}

/// The borrow test a relayed account must pass: free of every borrow when
/// the called program may write it, free of an exclusive borrow otherwise.
#[inline(always)]
fn forward_check_borrow(account: &AccountView<'_>, header: u32, writable: bool) -> ProgramResult {
    #[cfg(target_os = "solana")]
    {
        let _ = account;
        let state = header as u8;
        if state != hopper_native::NOT_BORROWED {
            return forward_borrowed(state, writable);
        }
        Ok(())
    }
    #[cfg(not(target_os = "solana"))]
    {
        let _ = header;
        if writable {
            account.check_borrow_mut()
        } else {
            account.check_borrow()
        }
    }
}

/// Test one account and write its meta.
///
/// Without a `request` the meta mirrors the privileges the account holds in
/// the transaction. With one, the request is checked against the account
/// first.
#[inline(always)]
fn forward_meta<'a>(
    account: &'a AccountView<'a>,
    request: Option<u8>,
    pda_signs: bool,
    slot: &mut MaybeUninit<InstructionAccount<'a>>,
) -> ProgramResult {
    let header = account.header_word();
    // Two bytes that are each 0 or 1. The loader writes the header flags
    // that way, and a request is masked to one bit.
    let (writable, signer) = match request {
        None => ((header >> 16) as u8, (header >> 8) as u8),
        Some(flag) => {
            if flag & !(FORWARD_WRITABLE | FORWARD_SIGNER) != 0 {
                return Err(ProgramError::InvalidArgument);
            }
            let writable = flag & FORWARD_WRITABLE;
            let signer = (flag & FORWARD_SIGNER) >> 1;
            if writable != 0 && header & HEADER_WRITABLE == 0 {
                return Err(ProgramError::Immutable);
            }
            if signer != 0 && header & HEADER_SIGNER == 0 && !pda_signs {
                return Err(ProgramError::MissingRequiredSignature);
            }
            (writable, signer)
        }
    };
    forward_check_borrow(account, header, writable != 0)?;
    let meta = slot.as_mut_ptr();
    // SAFETY: `meta` is the slot's own storage. All three fields are written,
    // through field addresses, so no reference to uninitialized memory is
    // formed. The two flag bytes are 0 or 1 as established above, which are
    // the byte values of `bool`; writing them as bytes avoids the branch SBF
    // needs to turn a test into a `bool`.
    unsafe {
        core::ptr::addr_of_mut!((*meta).address).write(account.address());
        (core::ptr::addr_of_mut!((*meta).is_writable) as *mut u8).write(writable);
        (core::ptr::addr_of_mut!((*meta).is_signer) as *mut u8).write(signer);
    }
    Ok(())
}

/// The hand-off gate over a forwarded call's writable accounts. Reached
/// only when a gate is installed.
#[cold]
#[inline(never)]
fn forward_gate(metas: &[InstructionAccount<'_>]) -> ProgramResult {
    let mut m = 0;
    while m < metas.len() {
        if metas[m].is_writable {
            crate::write_policy::check_lamport_delegation(metas[m].address)?;
        }
        m += 1;
    }
    Ok(())
}

/// The emulated System instructions, for a forwarded call made off chain.
#[cfg(not(target_os = "solana"))]
fn forward_emulate<const MAX_ACCOUNTS: usize>(
    instruction: &InstructionView<'_, '_, '_, '_>,
    accounts: &[AccountView<'_>],
    signers_seeds: &[Signer<'_, '_>],
) -> Option<ProgramResult> {
    let count = accounts.len();
    if count > MAX_ACCOUNTS {
        return Some(Err(ProgramError::InvalidArgument));
    }
    let mut refs: [MaybeUninit<&AccountView<'_>>; MAX_ACCOUNTS] =
        [const { MaybeUninit::uninit() }; MAX_ACCOUNTS];
    let mut r = 0;
    while r < count {
        refs[r] = MaybeUninit::new(&accounts[r]);
        r += 1;
    }
    // SAFETY: the loop wrote the first `count` slots, `count` is at most the
    // array length, and `MaybeUninit<T>` has `T`'s layout.
    let refs =
        unsafe { core::slice::from_raw_parts(refs.as_ptr() as *const &AccountView<'_>, count) };
    emulate_host_system(instruction, refs, signers_seeds)
}

/// Build one account record per account and make the call. A frame of its
/// own for the calls too wide to keep metas and records together.
#[inline(never)]
fn forward_submit<const MAX_ACCOUNTS: usize>(
    instruction: &InstructionView<'_, '_, '_, '_>,
    accounts: &[AccountView<'_>],
    signers_seeds: &[Signer<'_, '_>],
) -> ProgramResult {
    let count = accounts.len();
    if count > MAX_ACCOUNTS {
        return Err(ProgramError::InvalidArgument);
    }
    let mut records: [MaybeUninit<CpiAccount<'_>>; MAX_ACCOUNTS] =
        [const { MaybeUninit::uninit() }; MAX_ACCOUNTS];
    let mut i = 0;
    while i < count {
        records[i] = MaybeUninit::new(CpiAccount::from(&accounts[i]));
        i += 1;
    }
    // SAFETY: the loop wrote the first `count` slots, `count` is at most the
    // array length, and `MaybeUninit<T>` has `T`'s layout.
    let records =
        unsafe { core::slice::from_raw_parts(records.as_ptr() as *const CpiAccount<'_>, count) };
    // SAFETY: the caller built every meta from the account at the same index
    // and ran the borrow test on it, which is the contract of the unchecked
    // call.
    unsafe { invoke_signed_unchecked(instruction, records, signers_seeds) }
}

/// The body of both forwarded calls. `flags` is `None` for the mirrored
/// call, so its tests fold away where this is inlined.
#[inline(always)]
fn forward_call<const MAX_ACCOUNTS: usize>(
    program_id: &Address,
    accounts: &[AccountView<'_>],
    flags: Option<&[u8]>,
    data: &[u8],
    signers_seeds: &[Signer<'_, '_>],
) -> ProgramResult {
    let count = accounts.len();
    if count > MAX_ACCOUNTS {
        return Err(ProgramError::InvalidArgument);
    }
    if let Some(flags) = flags {
        if flags.len() != count {
            return Err(ProgramError::InvalidArgument);
        }
    }
    let pda_signs = signer_authority_supplied(signers_seeds);
    let request = |index: usize| flags.map(|flags| flags[index]);
    let mut metas: [MaybeUninit<InstructionAccount<'_>>; MAX_ACCOUNTS] =
        [const { MaybeUninit::uninit() }; MAX_ACCOUNTS];

    if MAX_ACCOUNTS > FORWARD_ONE_FRAME {
        let mut i = 0;
        while i < count {
            forward_meta(&accounts[i], request(i), pda_signs, &mut metas[i])?;
            i += 1;
        }
        // SAFETY: the loop wrote the first `count` metas, `count` is at most
        // the array length, and `MaybeUninit<T>` has `T`'s layout.
        let metas = unsafe {
            core::slice::from_raw_parts(metas.as_ptr().cast::<InstructionAccount<'_>>(), count)
        };
        if crate::write_policy::lamport_gate_active() {
            forward_gate(metas)?;
        }
        let instruction = InstructionView {
            program_id,
            data,
            accounts: metas,
        };
        #[cfg(not(target_os = "solana"))]
        if let Some(result) = forward_emulate::<MAX_ACCOUNTS>(&instruction, accounts, signers_seeds)
        {
            return result;
        }
        return forward_submit::<MAX_ACCOUNTS>(&instruction, accounts, signers_seeds);
    }

    // One pass: each account is tested, then its meta and its record are
    // written from the same header.
    let mut records: [MaybeUninit<CpiAccount<'_>>; MAX_ACCOUNTS] =
        [const { MaybeUninit::uninit() }; MAX_ACCOUNTS];
    let mut i = 0;
    while i < count {
        forward_meta(&accounts[i], request(i), pda_signs, &mut metas[i])?;
        records[i] = MaybeUninit::new(CpiAccount::from(&accounts[i]));
        i += 1;
    }
    // SAFETY: the loop wrote the first `count` metas and records, `count` is
    // at most the array length, and `MaybeUninit<T>` has `T`'s layout.
    let (metas, records) = unsafe {
        (
            core::slice::from_raw_parts(metas.as_ptr().cast::<InstructionAccount<'_>>(), count),
            core::slice::from_raw_parts(records.as_ptr() as *const CpiAccount<'_>, count),
        )
    };
    if crate::write_policy::lamport_gate_active() {
        forward_gate(metas)?;
    }
    let instruction = InstructionView {
        program_id,
        data,
        accounts: metas,
    };
    #[cfg(not(target_os = "solana"))]
    if let Some(result) = forward_emulate::<MAX_ACCOUNTS>(&instruction, accounts, signers_seeds) {
        return result;
    }
    // SAFETY: every meta was built from the account at the same index, and
    // that account passed the borrow test, which is the contract of the
    // unchecked call.
    unsafe { invoke_signed_unchecked(&instruction, records, signers_seeds) }
}

/// Relay a run of this instruction's accounts to another program, each with
/// the privileges it holds in the transaction.
///
/// This is the call a router leg, a multisig execute or a smart wallet
/// makes: the accounts and the bytes come from the transaction, and the
/// called program sees them as it would if the transaction had called it
/// directly. The account order is kept, an account listed twice is passed
/// twice, a signer stays a signer and a writable account stays writable.
///
/// The cost is one pass over the accounts. Each meta is built from the
/// account beside it, so the address, signer and writable checks the
/// positional calls run have nothing to compare, and the instruction bytes
/// are borrowed, not copied. The borrow test still runs for every account:
/// a writable account must be free of every borrow this program holds, a
/// read-only one free of an exclusive borrow.
///
/// The repeated-writable refusal of [`invoke_signed`] does not run. The
/// list is the transaction's own, and a repeat in it is what the called
/// program would get from a direct call.
///
/// `accounts.len()` must be at most `MAX_ACCOUNTS`, which sizes the stack
/// arrays: 72 bytes an account, in a frame of the call's own. To make a
/// program-derived address sign, or to pass an account with fewer
/// privileges than it holds, use [`forward_with_flags`].
#[inline(never)]
pub fn forward<const MAX_ACCOUNTS: usize>(
    program_id: &Address,
    accounts: &[AccountView<'_>],
    data: &[u8],
) -> ProgramResult {
    forward_call::<MAX_ACCOUNTS>(program_id, accounts, None, data, &[])
}

/// [`forward`] with the privileges chosen per account and optional
/// program-derived signers.
///
/// `flags` holds one byte per account, a combination of
/// [`FORWARD_WRITABLE`] and [`FORWARD_SIGNER`]. A request the account cannot
/// back is refused before the call: [`ProgramError::Immutable`] for a
/// writable request on a read-only account, and
/// [`ProgramError::MissingRequiredSignature`] for a signer request on an
/// account that did not sign when `signers_seeds` is empty. With seeds
/// supplied the runtime decides which addresses they sign for. Any other
/// bit, or a `flags` length that differs from `accounts.len()`, is
/// [`ProgramError::InvalidArgument`].
#[inline(never)]
pub fn forward_with_flags<const MAX_ACCOUNTS: usize>(
    program_id: &Address,
    accounts: &[AccountView<'_>],
    flags: &[u8],
    data: &[u8],
    signers_seeds: &[Signer<'_, '_>],
) -> ProgramResult {
    forward_call::<MAX_ACCOUNTS>(program_id, accounts, Some(flags), data, signers_seeds)
}

/// Forward a run of accounts using caller-owned meta and ABI scratch.
///
/// Like [`forward`], this mirrors the account privileges and retains the
/// ordered roles, including intentional repeats. Unlike the stack-sized
/// path, neither array is allocated by the framework. Scratch may be
/// reused for a shorter or wider call, or provided from heap memory.
/// Both slices must cover the current account count; only that prefix is
/// written. The cluster's CPI account-info ceiling still applies.
///
/// This is a linear pass, not the address-matching deduplicated path.
/// Choose the latter when collapsing repeated infos is more valuable.
#[inline]
pub fn forward_in<'a>(
    program_id: &Address,
    accounts: &'a [AccountView<'a>],
    data: &[u8],
    metas: &mut [MaybeUninit<InstructionAccount<'a>>],
    records: &mut [MaybeUninit<CpiAccount<'a>>],
) -> ProgramResult {
    forward_call_in(program_id, accounts, None, data, &[], metas, records)
}

/// Caller-owned scratch variant of [`forward_with_flags`].
///
/// Each requested privilege and live borrow is checked, followed by the
/// ambient delegation gate. The runtime resolves PDA signer authority.
/// Neither scratch slice is a proof of authorization for a later call.
#[inline]
pub fn forward_with_flags_in<'a>(
    program_id: &Address,
    accounts: &'a [AccountView<'a>],
    flags: &[u8],
    data: &[u8],
    signers_seeds: &[Signer<'_, '_>],
    metas: &mut [MaybeUninit<InstructionAccount<'a>>],
    records: &mut [MaybeUninit<CpiAccount<'a>>],
) -> ProgramResult {
    forward_call_in(
        program_id,
        accounts,
        Some(flags),
        data,
        signers_seeds,
        metas,
        records,
    )
}

#[inline(always)]
fn forward_call_in<'a>(
    program_id: &Address,
    accounts: &'a [AccountView<'a>],
    flags: Option<&[u8]>,
    data: &[u8],
    signers_seeds: &[Signer<'_, '_>],
    metas: &mut [MaybeUninit<InstructionAccount<'a>>],
    records: &mut [MaybeUninit<CpiAccount<'a>>],
) -> ProgramResult {
    let count = accounts.len();
    if count > MAX_CPI_ACCOUNTS || flags.is_some_and(|flags| flags.len() != count) {
        return Err(ProgramError::InvalidArgument);
    }
    let metas = metas
        .get_mut(..count)
        .ok_or(ProgramError::InvalidArgument)?;
    let records = records
        .get_mut(..count)
        .ok_or(ProgramError::InvalidArgument)?;
    let pda_signs = signer_authority_supplied(signers_seeds);
    let mut requests = flags.unwrap_or(&[]).iter().copied();
    for ((account, meta), record) in accounts
        .iter()
        .zip(metas.iter_mut())
        .zip(records.iter_mut())
    {
        forward_meta(account, requests.next(), pda_signs, meta)?;
        record.write(CpiAccount::from(account));
    }
    // SAFETY: the loop wrote every slot in both exact-length prefixes.
    // MaybeUninit has the same layout as the corresponding ABI type.
    let (metas, records) = unsafe {
        (
            core::slice::from_raw_parts(metas.as_ptr().cast::<InstructionAccount<'a>>(), count),
            core::slice::from_raw_parts(records.as_ptr().cast::<CpiAccount<'a>>(), count),
        )
    };
    if crate::write_policy::lamport_gate_active() {
        forward_gate(metas)?;
    }
    let instruction = InstructionView {
        program_id,
        data,
        accounts: metas,
    };
    #[cfg(not(target_os = "solana"))]
    if let Some(result) = forward_emulate::<MAX_CPI_ACCOUNTS>(&instruction, accounts, signers_seeds)
    {
        return result;
    }
    // SAFETY: each meta and ABI record comes from the same account, all
    // live borrows and requested privileges were checked, and the gate
    // has authorized every writable hand-off.
    unsafe { invoke_signed_unchecked(&instruction, records, signers_seeds) }
}

/// Forward explicitly ordered roles from an existing account table.
///
/// `roles` is a borrowed sequence of two-byte records: the account's
/// zero-based index followed by its requested `FORWARD_*` flags. The
/// source table is not reordered or projected into a separate reference
/// array on chain. Repeating an index intentionally repeats that role,
/// including writable roles. Use checked deduplicated CPI instead when
/// duplicate writable roles must be rejected.
///
/// Both scratch slices must hold one entry per role, at most
/// [`MAX_CPI_ACCOUNTS`]. Only those prefixes are written; scratch may be
/// partially written on error. No scratch contents authorize a later call.
/// Every index, privilege, live borrow and delegation is checked before
/// invocation. The SVM still resolves supplied PDA signer authority.
/// The cluster's CPI limits apply independently of the scratch capacity.
#[inline]
pub fn forward_indexed_in<'a>(
    program_id: &Address,
    accounts: &'a [AccountView<'a>],
    roles: &[u8],
    data: &[u8],
    signers_seeds: &[Signer<'_, '_>],
    metas: &mut [MaybeUninit<InstructionAccount<'a>>],
    records: &mut [MaybeUninit<CpiAccount<'a>>],
) -> ProgramResult {
    let count = roles.len() / 2;
    if roles.len() & 1 != 0 || count > MAX_CPI_ACCOUNTS {
        return Err(ProgramError::InvalidArgument);
    }
    let metas = metas
        .get_mut(..count)
        .ok_or(ProgramError::InvalidArgument)?;
    let records = records
        .get_mut(..count)
        .ok_or(ProgramError::InvalidArgument)?;
    let pda_signs = signer_authority_supplied(signers_seeds);

    for ((role, meta), record) in roles
        .as_chunks::<2>()
        .0
        .iter()
        .zip(metas.iter_mut())
        .zip(records.iter_mut())
    {
        let [index, flags] = role;
        let account = accounts
            .get(usize::from(*index))
            .ok_or(ProgramError::NotEnoughAccountKeys)?;
        forward_meta(account, Some(*flags), pda_signs, meta)?;
        record.write(CpiAccount::from(account));
    }
    // SAFETY: roles has exactly count complete pairs and both buffers were
    // sliced to count, so successful completion initialized every slot.
    // MaybeUninit has the same layout as its contained ABI record.
    let (metas, records) = unsafe {
        (
            core::slice::from_raw_parts(metas.as_ptr().cast::<InstructionAccount<'a>>(), count),
            core::slice::from_raw_parts(records.as_ptr().cast::<CpiAccount<'a>>(), count),
        )
    };
    if crate::write_policy::lamport_gate_active() {
        forward_gate(metas)?;
    }
    let instruction = InstructionView {
        program_id,
        data,
        accounts: metas,
    };
    #[cfg(not(target_os = "solana"))]
    if let Some(result) = forward_indexed_emulate(&instruction, accounts, roles, signers_seeds) {
        return result;
    }
    // SAFETY: each meta and record was built from the same indexed view.
    // All ordered roles passed live privilege, borrow and delegation checks
    // for this invocation, and intentional aliases are part of the API.
    unsafe { invoke_signed_unchecked(&instruction, records, signers_seeds) }
}

/// Forward ordered account roles, emitting one ABI info per selected table slot.
///
/// Every role retains its own position and requested privileges. Repeated
/// indices share a single record, constructed from the live account view;
/// distinct indices are not merged by address. This avoids an address search
/// and uses a 256-bit first-use map. The callee still receives every role,
/// including intentional writable aliases.
///
/// The meta buffer must cover the role count. The record buffer need only
/// cover the number of distinct selected slots. Both prefixes are rebuilt
/// on every call; a failed call can partially write scratch. All live checks
/// and the ambient delegation gate run before submission. This path is useful
/// when many roles refer to a small table; for mostly distinct roles,
/// [`forward_indexed_in`] avoids first-use bookkeeping.
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn forward_indexed_compact_in<'a>(
    program_id: &Address,
    accounts: &'a [AccountView<'a>],
    roles: &[u8],
    data: &[u8],
    signers_seeds: &[Signer<'_, '_>],
    metas: &mut [MaybeUninit<InstructionAccount<'a>>],
    records: &mut [MaybeUninit<CpiAccount<'a>>],
) -> ProgramResult {
    let count = roles.len() / 2;
    if roles.len() & 1 != 0 || count > MAX_CPI_ACCOUNTS {
        return Err(ProgramError::InvalidArgument);
    }
    let metas = metas
        .get_mut(..count)
        .ok_or(ProgramError::InvalidArgument)?;
    let pda_signs = signer_authority_supplied(signers_seeds);
    let mut seen = [0u64; 4];
    let mut info_count = 0;
    for (role, meta) in roles.as_chunks::<2>().0.iter().zip(metas.iter_mut()) {
        let [index, flags] = role;
        let index = usize::from(*index);
        let account = accounts
            .get(index)
            .ok_or(ProgramError::NotEnoughAccountKeys)?;
        forward_meta(account, Some(*flags), pda_signs, meta)?;
        let word = &mut seen[index >> 6];
        let bit = 1u64 << (index & 63);
        if *word & bit == 0 {
            records
                .get_mut(info_count)
                .ok_or(ProgramError::InvalidArgument)?
                .write(CpiAccount::from(account));
            *word |= bit;
            info_count += 1;
        }
    }

    // SAFETY: each role initialized its own meta and each first-use bit
    // was set only after writing the next record. Both exposed prefixes
    // are in bounds and fully initialized; their order is stable.
    let (metas, records) = unsafe {
        (
            core::slice::from_raw_parts(metas.as_ptr().cast::<InstructionAccount<'a>>(), count),
            core::slice::from_raw_parts(records.as_ptr().cast::<CpiAccount<'a>>(), info_count),
        )
    };
    if crate::write_policy::lamport_gate_active() {
        forward_gate(metas)?;
    }
    let instruction = InstructionView {
        program_id,
        data,
        accounts: metas,
    };
    #[cfg(not(target_os = "solana"))]
    if let Some(result) = forward_indexed_emulate(&instruction, accounts, roles, signers_seeds) {
        return result;
    }
    // SAFETY: every meta was checked against its selected account. Each
    // selected slot has a corresponding live ABI record; repeating a
    // role does not require repeating that record. Delegation was checked.
    unsafe { invoke_signed_unchecked(&instruction, records, signers_seeds) }
}

#[cfg(not(target_os = "solana"))]
fn forward_indexed_emulate(
    instruction: &InstructionView<'_, '_, '_, '_>,
    accounts: &[AccountView<'_>],
    roles: &[u8],
    signers_seeds: &[Signer<'_, '_>],
) -> Option<ProgramResult> {
    // The host System emulator needs ordered references, not ABI infos.
    // This projection is absent from SBF builds.
    let count = roles.len() / 2;
    if count > MAX_CPI_ACCOUNTS || roles.len() & 1 != 0 {
        return Some(Err(ProgramError::InvalidArgument));
    }
    let mut refs = [const { MaybeUninit::<&AccountView<'_>>::uninit() }; MAX_CPI_ACCOUNTS];
    for (role, slot) in roles.as_chunks::<2>().0.iter().zip(refs.iter_mut()) {
        let Some(account) = accounts.get(usize::from(role[0])) else {
            return Some(Err(ProgramError::NotEnoughAccountKeys));
        };
        slot.write(account);
    }
    // SAFETY: all count complete role pairs initialized a reference.
    let refs =
        unsafe { core::slice::from_raw_parts(refs.as_ptr().cast::<&AccountView<'_>>(), count) };
    emulate_host_system(instruction, refs, signers_seeds)
}

/// A reusable ordered CPI topology with per-slot privilege requirements.
///
/// Binding checks only the static topology. It retains the caller's meta
/// storage and two bytes per selected table slot (index, union of requested
/// flags). Invoking checks each selected slot against its current privileges,
/// borrow state and delegation policy, then rebuilds the native ABI records.
/// Repeating an index preserves each ordered meta, including intentional
/// writable aliases. Different indices are not merged by address.
///
/// This is not an authorization token. No previous invocation's live checks,
/// account lengths, data pointers or signer authority are cached.
pub struct PreparedIndexedCpi<'p, 'a> {
    program_id: &'a Address,
    accounts: &'a [AccountView<'a>],
    metas: &'p [InstructionAccount<'a>],
    unique: &'p [[u8; 2]],
    #[cfg(not(target_os = "solana"))]
    roles: &'p [u8],
}

impl<'p, 'a> PreparedIndexedCpi<'p, 'a> {
    /// Bind borrowed (table index, privilege flags) pairs to caller storage.
    ///
    /// Scratch holds one meta per role and one two-byte entry per distinct
    /// selected slot. The unique entries are ordered by first occurrence.
    /// A failed bind may write scratch, but cannot produce a prepared plan.
    /// Live admission happens only on invocation, not during binding.
    #[inline]
    pub fn new(
        program_id: &'a Address,
        accounts: &'a [AccountView<'a>],
        roles: &'p [u8],
        metas: &'p mut [MaybeUninit<InstructionAccount<'a>>],
        unique: &'p mut [[u8; 2]],
    ) -> Result<Self, ProgramError> {
        let count = roles.len() / 2;
        if roles.len() & 1 != 0 || count > MAX_CPI_ACCOUNTS {
            return Err(ProgramError::InvalidArgument);
        }
        let metas = metas
            .get_mut(..count)
            .ok_or(ProgramError::InvalidArgument)?;
        // Every slot index is a byte. At most 255 roles means a valid
        // projection position is 0..254; 255 denotes an unseen slot.
        let mut positions = [u8::MAX; 256];
        let mut info_count = 0usize;
        for (role, meta) in roles.as_chunks::<2>().0.iter().zip(metas.iter_mut()) {
            let [index, flags] = role;
            if *flags & !(FORWARD_WRITABLE | FORWARD_SIGNER) != 0 {
                return Err(ProgramError::InvalidArgument);
            }
            let account = accounts
                .get(usize::from(*index))
                .ok_or(ProgramError::NotEnoughAccountKeys)?;
            let position = &mut positions[usize::from(*index)];
            if *position == u8::MAX {
                let entry = unique
                    .get_mut(info_count)
                    .ok_or(ProgramError::InvalidArgument)?;
                *entry = [*index, *flags];
                *position = u8::try_from(info_count).map_err(|_| ProgramError::InvalidArgument)?;
                info_count += 1;
            } else {
                let entry = unique
                    .get_mut(usize::from(*position))
                    .ok_or(ProgramError::InvalidArgument)?;
                entry[1] |= *flags;
            }
            meta.write(InstructionAccount::new(
                account.address(),
                *flags & FORWARD_WRITABLE != 0,
                *flags & FORWARD_SIGNER != 0,
            ));
        }
        // SAFETY: every complete pair initialized its matching meta in
        // the exact-length prefix. The shared borrow of scratch prevents
        // edits to the projection throughout the lifetime of this plan.
        let metas = unsafe {
            core::slice::from_raw_parts(metas.as_ptr().cast::<InstructionAccount<'a>>(), count)
        };
        let unique = unique
            .get(..info_count)
            .ok_or(ProgramError::InvalidArgument)?;
        Ok(Self {
            program_id,
            accounts,
            metas,
            unique,
            #[cfg(not(target_os = "solana"))]
            roles,
        })
    }

    /// Number of ordered roles, including repeats.
    #[inline(always)]
    pub fn account_count(&self) -> usize {
        self.metas.len()
    }

    /// Number of selected table slots.
    #[inline(always)]
    pub fn info_count(&self) -> usize {
        self.unique.len()
    }

    /// The exact ordered instruction, for inspection or signing.
    /// Constructing this view does not perform live validation.
    #[inline(always)]
    pub fn instruction<'data>(&self, data: &'data [u8]) -> InstructionView<'a, '_, 'a, 'data> {
        InstructionView {
            program_id: self.program_id,
            accounts: self.metas,
            data,
        }
    }

    /// Invoke the same topology with new bytes and signer seeds.
    ///
    /// A union of requested privileges is sufficient for admission of each
    /// selected slot: a writable role requires an exclusive borrow check,
    /// which also satisfies a readonly role; a signer role requires signer
    /// authority even if another occurrence does not. All original metas
    /// retain their individual flags. When several checks would fail, the
    /// first error can differ from an unprepared per-role check.
    #[inline]
    pub fn invoke_signed_in(
        &self,
        data: &[u8],
        signers_seeds: &[Signer<'_, '_>],
        records: &mut [MaybeUninit<CpiAccount<'a>>],
    ) -> ProgramResult {
        let records = records
            .get_mut(..self.unique.len())
            .ok_or(ProgramError::InvalidArgument)?;
        let pda_signs = signer_authority_supplied(signers_seeds);
        for ([index, flags], record) in self.unique.iter().copied().zip(records.iter_mut()) {
            let account = self
                .accounts
                .get(usize::from(index))
                .ok_or(ProgramError::NotEnoughAccountKeys)?;
            let header = account.header_word();
            let writable = flags & FORWARD_WRITABLE != 0;
            if writable && header & HEADER_WRITABLE == 0 {
                return Err(ProgramError::Immutable);
            }
            if flags & FORWARD_SIGNER != 0 && header & HEADER_SIGNER == 0 && !pda_signs {
                return Err(ProgramError::MissingRequiredSignature);
            }
            forward_check_borrow(account, header, writable)?;
            record.write(CpiAccount::from(account));
        }
        if crate::write_policy::lamport_gate_active() {
            for &[index, flags] in self.unique {
                if flags & FORWARD_WRITABLE != 0 {
                    let account = self
                        .accounts
                        .get(usize::from(index))
                        .ok_or(ProgramError::NotEnoughAccountKeys)?;
                    crate::write_policy::check_lamport_delegation(account.address())?;
                }
            }
        }
        let instruction = self.instruction(data);
        #[cfg(not(target_os = "solana"))]
        if let Some(result) =
            forward_indexed_emulate(&instruction, self.accounts, self.roles, signers_seeds)
        {
            return result;
        }
        // SAFETY: private construction bound every meta to its selected
        // table slot, and the complete union of each slot's requested
        // privileges, current borrows and delegation has been checked.
        // The record loop initialized the entire exact-length slice.
        let records = unsafe {
            core::slice::from_raw_parts(records.as_ptr().cast::<CpiAccount<'a>>(), records.len())
        };
        // SAFETY: all records and metas refer to the same live account
        // table, and there is no intervening user code before submission.
        unsafe { invoke_signed_unchecked(&instruction, records, signers_seeds) }
    }
}

/// Explicit alias for Hopper's validated CPI path.
#[inline]
pub fn invoke_checked<const ACCOUNTS: usize>(
    instruction: &InstructionView<'_, '_, '_, '_>,
    account_views: &[&AccountView<'_>; ACCOUNTS],
) -> ProgramResult {
    invoke::<ACCOUNTS>(instruction, account_views)
}

/// Explicit alias for Hopper's validated signed CPI path.
#[inline]
pub fn invoke_signed_checked<const ACCOUNTS: usize>(
    instruction: &InstructionView<'_, '_, '_, '_>,
    account_views: &[&AccountView<'_>; ACCOUNTS],
    signers_seeds: &[Signer<'_, '_>],
) -> ProgramResult {
    invoke_signed::<ACCOUNTS>(instruction, account_views, signers_seeds)
}

// -- Borrow-checked (Pinocchio-equivalent) tier -------------------------

/// Invoke after checking account-address correspondence and live data borrows.
///
/// Writable metas require an exclusive borrow; readonly metas require a shared
/// borrow. When a lamport write policy is active, writable CPI delegation also
/// requires whole-account data and lamport permission.
///
/// Unlike the default [`invoke`] path, this tier omits local signer and writable
/// privilege checks and allows duplicate writable metas. The SVM still enforces
/// privileges and PDA signer derivation. Choose this tier only when the application
/// intends that account aliasing and has validated its account relationships.
///
/// [`invoke_checked`] is an explicit alias for the default tier. Unsafe
/// [`invoke_unchecked`] skips Hopper's checks and requires the caller to uphold
/// its documented borrow and descriptor contracts.
///
/// On host targets, supported System transfers are emulated. Other CPIs are
/// validation-only no-ops; exercise real callee behavior in an SVM or on devnet.
#[inline]
pub fn invoke_borrow_checked<const ACCOUNTS: usize>(
    instruction: &InstructionView<'_, '_, '_, '_>,
    account_views: &[&AccountView<'_>; ACCOUNTS],
) -> ProgramResult {
    invoke_signed_borrow_checked::<ACCOUNTS>(instruction, account_views, &[])
}

/// Signed variant of [`invoke_borrow_checked`]. Signer seeds are forwarded to
/// the SVM, which derives and validates the caller's PDA authorities.
#[inline]
pub fn invoke_signed_borrow_checked<const ACCOUNTS: usize>(
    instruction: &InstructionView<'_, '_, '_, '_>,
    account_views: &[&AccountView<'_>; ACCOUNTS],
    signers_seeds: &[Signer<'_, '_>],
) -> ProgramResult {
    #[cfg(not(target_os = "solana"))]
    if is_host_system_transfer(instruction) {
        // The emulation reads views[0] and views[1] directly; guard the
        // fixed-array length before indexing (ACCOUNTS may be < 2).
        if account_views.len() < 2 {
            return Err(ProgramError::NotEnoughAccountKeys);
        }
        validate_cpi_borrows(instruction, &account_views[..])?;
        return emulate_host_system_transfer(instruction, &account_views[..]);
    }

    let metas_len = instruction.accounts.len();

    // Fused validate+build (borrow_checked tier). `check_meta` runs the
    // per-account checks `validate_cpi_borrows` did, meta↔view address
    // correspondence and borrow state, while the scratch slot is
    // materialized in the same pass. The mutation-completeness lamport-delegation scan
    // runs ONCE per CPI in `post_check`, NOT per meta: the 2026-07-09
    // router bisect measured that any *reachable* gate-machinery call
    // inside this per-meta closure forces it into an outlined,
    // spill-heavy shape costing ~+52 CU per hop for programs that never
    // installed a gate (branch-inside variants only recovered to ~+21;
    // machinery-unreachable-from-the-closure recovered fully:
    // 1,564/3,044/4,525 → 1,559/3,035/4,512 measured). Gated programs
    // keep full enforcement, the sweep still refuses before the syscall
    // hand-off in `dispatch_cpi_fixed`, with one documented precedence
    // shift: in a multi-fault instruction, borrow errors now surface
    // before delegation errors (both are pre-syscall refusals).
    dispatch_cpi_fixed::<ACCOUNTS>(
        instruction,
        account_views,
        signers_seeds,
        metas_len,
        |i| {
            // The borrow state must be validated against the account the meta
            // actually names, not whatever view happens to sit at index `i`
            // (see `validate_cpi_borrows` for why: a mismatched order would
            // borrow-check the wrong (account, mutability) pair and reach
            // `invoke_unchecked` with its aliasing contract undischarged).
            if !address_eq(account_views[i].address(), instruction.accounts[i].address) {
                return Err(ProgramError::InvalidArgument);
            }
            if instruction.accounts[i].is_writable {
                account_views[i].check_borrow_mut()?;
            } else {
                account_views[i].check_borrow()?;
            }
            Ok(())
        },
        || {
            if crate::write_policy::lamport_gate_active() {
                let mut i = 0;
                while i < metas_len {
                    if instruction.accounts[i].is_writable {
                        crate::write_policy::check_lamport_delegation(account_views[i].address())?;
                    }
                    i += 1;
                }
            }
            Ok(())
        },
    )
}

// ---------------------------------------------------------------------

/// Set return data for the current instruction.
#[inline(always)]
pub fn set_return_data(data: &[u8]) {
    crate::return_data::set_return_data(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::InstructionAccount;
    use hopper_native::{
        AccountView as NativeAccountView, Address as NativeAddress, RuntimeAccount, NOT_BORROWED,
    };

    fn make_account(address: [u8; 32]) -> (std::vec::Vec<u64>, AccountView<'static>) {
        make_fixture(address, false)
    }

    fn make_fixture(
        address: [u8; 32],
        system_signer: bool,
    ) -> (std::vec::Vec<u64>, AccountView<'static>) {
        let mut backing = std::vec![0u64; (RuntimeAccount::SIZE + 16).div_ceil(8)];
        let raw = backing.as_mut_ptr() as *mut RuntimeAccount;
        // SAFETY: This block is part of Hopper's reviewed zero-copy/backend boundary; surrounding checks and caller contracts uphold the required raw-pointer, layout, and aliasing invariants.
        unsafe {
            raw.write(RuntimeAccount {
                borrow_state: NOT_BORROWED,
                is_signer: u8::from(system_signer),
                is_writable: 1,
                executable: 0,
                resize_delta: 0,
                address: NativeAddress::new_from_array(address),
                owner: NativeAddress::new_from_array(if system_signer { [0; 32] } else { [9; 32] }),
                lamports: 1,
                data_len: if system_signer { 0 } else { 16 },
            });
        }
        // SAFETY: This block is part of Hopper's reviewed zero-copy/backend boundary; surrounding checks and caller contracts uphold the required raw-pointer, layout, and aliasing invariants.
        let backend = unsafe { NativeAccountView::new_unchecked(raw) };
        (backing, AccountView::from_backend(backend))
    }

    #[test]
    fn duplicate_writable_accounts_are_rejected_before_cpi() {
        let (_first_backing, first) = make_account([3; 32]);
        let (_second_backing, second) = make_account([3; 32]);

        let instruction_accounts = [
            InstructionAccount::writable(first.address()),
            InstructionAccount::writable(second.address()),
        ];
        let program_id = Address::new_from_array([7; 32]);
        let instruction = InstructionView {
            program_id: &program_id,
            data: &[0u8],
            accounts: &instruction_accounts,
        };

        let err = validate_no_duplicate_writable(&instruction, &[&first, &second]).unwrap_err();
        assert_eq!(err, ProgramError::AccountBorrowFailed);
    }

    // -- borrow_checked tier ------------------------------------------

    #[test]
    fn borrow_checked_rejects_live_mutable_data_borrow() {
        let (_backing, account) = make_account([21; 32]);
        let metas = [InstructionAccount::writable(account.address())];
        let program_id = Address::new_from_array([7; 32]);
        let instruction = InstructionView {
            program_id: &program_id,
            data: &[0u8],
            accounts: &metas,
        };

        let guard = account.try_borrow_mut().unwrap();
        let err = invoke_borrow_checked::<1>(&instruction, &[&account]).unwrap_err();
        assert_eq!(err, ProgramError::AccountBorrowFailed);
        drop(guard);
    }

    #[test]
    fn borrow_checked_succeeds_after_borrow_release() {
        let (_backing, account) = make_account([22; 32]);
        let metas = [InstructionAccount::writable(account.address())];
        let program_id = Address::new_from_array([7; 32]);
        let instruction = InstructionView {
            program_id: &program_id,
            data: &[0u8],
            accounts: &metas,
        };

        let guard = account.try_borrow_mut().unwrap();
        assert!(invoke_borrow_checked::<1>(&instruction, &[&account]).is_err());
        drop(guard);

        // Off-chain the syscall is a no-op, so Ok(()) here proves the
        // borrow validation passed once the guard was released.
        invoke_borrow_checked::<1>(&instruction, &[&account]).unwrap();
    }

    #[test]
    fn borrow_checked_permits_duplicate_writable_metas_unlike_default_tier() {
        let (_first_backing, first) = make_account([23; 32]);
        let (_second_backing, second) = make_account([23; 32]);

        let metas = [
            InstructionAccount::writable(first.address()),
            InstructionAccount::writable(second.address()),
        ];
        let program_id = Address::new_from_array([7; 32]);
        let instruction = InstructionView {
            program_id: &program_id,
            data: &[0u8],
            accounts: &metas,
        };

        // Default tier: duplicate writable metas are rejected, the
        // Sealevel double-mutation footgun `validate_no_duplicate_writable`
        // exists to guard.
        let err = invoke::<2>(&instruction, &[&first, &second]).unwrap_err();
        assert_eq!(err, ProgramError::AccountBorrowFailed);

        // borrow_checked tier: per-account borrow state ONLY, matching
        // what Pinocchio's `invoke` checks. Not rejecting duplicates is
        // the documented contract of this tier, callers opt down only
        // after `require_unique_writable_accounts` (or a statically
        // duplicate-free account shape) has ruled the footgun out.
        invoke_borrow_checked::<2>(&instruction, &[&first, &second]).unwrap();
    }

    #[test]
    fn borrow_checked_offchain_noop_path_returns_ok() {
        let (_backing, account) = make_account([24; 32]);
        let metas = [InstructionAccount::readonly(account.address())];
        let program_id = Address::new_from_array([7; 32]);
        let instruction = InstructionView {
            program_id: &program_id,
            data: &[0u8],
            accounts: &metas,
        };

        assert_eq!(
            invoke_borrow_checked::<1>(&instruction, &[&account]),
            Ok(())
        );
        assert_eq!(
            invoke_signed_borrow_checked::<1>(&instruction, &[&account], &[]),
            Ok(())
        );
    }

    // Lamport gate on writable metas.

    // Guarded-tier semantics: installs a data-declaring policy, which the
    // `unguarded-raw-surfaces` fence refuses at install (covered by its
    // own explicit test in that shape).
    #[test]
    #[cfg(not(feature = "unguarded-raw-surfaces"))]
    fn writable_meta_is_refused_unless_both_dimensions_are_declared() {
        use crate::write_policy::{
            install_lamport_gate, write_policy_violation, WritePolicy, WriteRange,
        };

        let (_b0, delegable) = make_account([31; 32]);
        let (_b1, lamports_only) = make_account([32; 32]);
        let (_b2, undeclared) = make_account([33; 32]);
        let accounts = [delegable, lamports_only, undeclared];

        // Account 0 carries whole-account data + lamports (delegable);
        // account 1 lamports only; account 2 nothing.
        static P: WritePolicy =
            WritePolicy::with_lamports(&[WriteRange::whole_account(0)], &[0, 1]);
        let _gate = install_lamport_gate(&accounts, &P);

        let program_id = Address::new_from_array([7; 32]);

        // Writable meta on the fully declared account: allowed on the
        // default AND borrow_checked tiers (off-chain no-op syscall).
        let metas0 = [InstructionAccount::writable(accounts[0].address())];
        let ix0 = InstructionView {
            program_id: &program_id,
            data: &[0u8],
            accounts: &metas0,
        };
        invoke::<1>(&ix0, &[&accounts[0]]).unwrap();
        invoke_borrow_checked::<1>(&ix0, &[&accounts[0]]).unwrap();

        // Lamports-only account: a writable hand-off is unbounded DATA
        // delegation too, so it is refused with the indexed policy error.
        let metas1 = [InstructionAccount::writable(accounts[1].address())];
        let ix1 = InstructionView {
            program_id: &program_id,
            data: &[0u8],
            accounts: &metas1,
        };
        assert_eq!(
            invoke::<1>(&ix1, &[&accounts[1]]).unwrap_err(),
            write_policy_violation(1)
        );
        assert_eq!(
            invoke_borrow_checked::<1>(&ix1, &[&accounts[1]]).unwrap_err(),
            write_policy_violation(1)
        );

        // Entirely undeclared account: refused on every safe tier,
        // including the deduped path.
        let metas2 = [InstructionAccount::writable(accounts[2].address())];
        let ix2 = InstructionView {
            program_id: &program_id,
            data: &[0u8],
            accounts: &metas2,
        };
        assert_eq!(
            invoke_signed_deduped::<1>(&ix2, &[&accounts[2]], &[]).unwrap_err(),
            write_policy_violation(2)
        );

        // Read-only metas are never lamport-gated.
        let metas_ro = [InstructionAccount::readonly(accounts[2].address())];
        let ix_ro = InstructionView {
            program_id: &program_id,
            data: &[0u8],
            accounts: &metas_ro,
        };
        invoke::<1>(&ix_ro, &[&accounts[2]]).unwrap();
    }

    // Guarded-tier semantics: installs a data-declaring policy, which the
    // `unguarded-raw-surfaces` fence refuses at install (covered by its
    // own explicit test in that shape).
    #[test]
    #[cfg(not(feature = "unguarded-raw-surfaces"))]
    fn host_system_transfer_is_gated_through_the_lamport_funnel() {
        use crate::write_policy::{
            install_lamport_gate, write_policy_violation, WritePolicy, WriteRange,
        };

        let (_b0, from) = make_fixture([41; 32], true);
        let (_b1, to) = make_account([42; 32]);
        let accounts = [from, to];

        // Both sides declared: the emulated transfer succeeds and the
        // balances actually move.
        static OPEN: WritePolicy = WritePolicy::with_lamports(
            &[WriteRange::whole_account(0), WriteRange::whole_account(1)],
            &[0, 1],
        );
        // Only `from` declared: the transfer must be refused before any
        // balance changes.
        static HALF: WritePolicy =
            WritePolicy::with_lamports(&[WriteRange::whole_account(0)], &[0]);

        let system_id = Address::new_from_array([0; 32]);
        let mut data = [0u8; 12];
        data[0] = 2; // System Transfer tag
        data[4..12].copy_from_slice(&1u64.to_le_bytes());
        let metas = [
            InstructionAccount::writable_signer(accounts[0].address()),
            InstructionAccount::writable(accounts[1].address()),
        ];
        let ix = InstructionView {
            program_id: &system_id,
            data: &data,
            accounts: &metas,
        };

        {
            let _gate = install_lamport_gate(&accounts, &OPEN);
            invoke::<2>(&ix, &[&accounts[0], &accounts[1]]).unwrap();
            assert_eq!(accounts[0].lamports(), 0);
            assert_eq!(accounts[1].lamports(), 2);
        }
        {
            let _gate = install_lamport_gate(&accounts, &HALF);
            assert_eq!(
                invoke::<2>(&ix, &[&accounts[0], &accounts[1]]).unwrap_err(),
                write_policy_violation(1)
            );
            // Refused before mutation: balances unchanged.
            assert_eq!(accounts[0].lamports(), 0);
            assert_eq!(accounts[1].lamports(), 2);
        }
    }

    // Guarded-tier semantics: installs a data-declaring policy, which the
    // `unguarded-raw-surfaces` fence refuses at install (covered by its
    // own explicit test in that shape).
    #[test]
    #[cfg(not(feature = "unguarded-raw-surfaces"))]
    fn host_system_transfer_refusal_leaves_both_balances_untouched() {
        use crate::write_policy::{
            install_lamport_gate, write_policy_violation, WritePolicy, WriteRange,
        };

        let (_b0, from) = make_fixture([43; 32], true);
        let (_b1, to) = make_account([44; 32]);
        let accounts = [from, to];

        // Only `from` is declared for lamport mutation.
        static HALF: WritePolicy =
            WritePolicy::with_lamports(&[WriteRange::whole_account(0)], &[0]);
        let _gate = install_lamport_gate(&accounts, &HALF);

        let system_id = Address::new_from_array([0; 32]);
        let mut data = [0u8; 12];
        data[0] = 2; // System Transfer tag
        data[4..12].copy_from_slice(&1u64.to_le_bytes());
        // `to` is deliberately a READ-ONLY meta: the writable-meta
        // delegation gate then never fires for it, so without the
        // emulation's own both-sides pre-validation the refusal would
        // come from the `set_lamports` funnel *after* `from` was
        // already debited, destroying a lamport in host state.
        let metas = [
            InstructionAccount::writable_signer(accounts[0].address()),
            InstructionAccount::readonly(accounts[1].address()),
        ];
        let ix = InstructionView {
            program_id: &system_id,
            data: &data,
            accounts: &metas,
        };

        assert_eq!(
            invoke_borrow_checked::<2>(&ix, &[&accounts[0], &accounts[1]]).unwrap_err(),
            write_policy_violation(1)
        );
        // Refused BEFORE any mutation: neither side moved (make_account
        // seeds each balance with 1 lamport).
        assert_eq!(accounts[0].lamports(), 1);
        assert_eq!(accounts[1].lamports(), 1);
    }

    #[test]
    fn borrow_checked_requires_enough_account_views() {
        let (_first_backing, first) = make_account([25; 32]);
        let (_second_backing, second) = make_account([26; 32]);

        let metas = [
            InstructionAccount::writable(first.address()),
            InstructionAccount::writable(second.address()),
        ];
        let program_id = Address::new_from_array([7; 32]);
        let instruction = InstructionView {
            program_id: &program_id,
            data: &[0u8],
            accounts: &metas,
        };

        let err = invoke_borrow_checked::<1>(&instruction, &[&first]).unwrap_err();
        assert_eq!(err, ProgramError::NotEnoughAccountKeys);
    }

    // -- FUSED-CPI: fused validate+build == prior validate-then-build ------

    /// Serialize the built `CpiAccount` scratch to a stable string. The
    /// production fused path writes `CpiAccount::from(view)` into each slot;
    /// its `Debug` (pointers + flags + lengths) is a faithful fingerprint of
    /// the scratch handed to the syscall.
    fn scratch_fingerprint(account_views: &[&AccountView<'_>]) -> std::string::String {
        let mut s = std::string::String::new();
        let mut i = 0;
        while i < account_views.len() {
            s.push_str(&std::format!(
                "[{}]={:?};",
                i,
                CpiAccount::from(account_views[i])
            ));
            i += 1;
        }
        s
    }

    /// Two-pass default tier: validate the *whole* meta list, THEN build
    /// the scratch in a second walk. Kept in the test as the byte-for-byte
    /// oracle the production fused path must match.
    fn reference_split_default(
        instruction: &InstructionView<'_, '_, '_, '_>,
        account_views: &[&AccountView<'_>],
        signers_seeds: &[Signer<'_, '_>],
    ) -> Result<std::string::String, ProgramError> {
        if account_views.len() < instruction.accounts.len() {
            return Err(ProgramError::NotEnoughAccountKeys);
        }
        let mut i = 0;
        while i < instruction.accounts.len() {
            let expected = &instruction.accounts[i];
            let actual = account_views[i];
            if !address_eq(actual.address(), expected.address) {
                return Err(ProgramError::InvalidAccountData);
            }
            if expected.is_signer
                && !actual.is_signer()
                && !signer_authority_supplied(signers_seeds)
            {
                return Err(ProgramError::MissingRequiredSignature);
            }
            if expected.is_writable && !actual.is_writable() {
                return Err(ProgramError::Immutable);
            }
            if expected.is_writable {
                actual.check_borrow_mut()?;
            } else {
                actual.check_borrow()?;
            }
            i += 1;
        }
        // Mirrors production: the delegation sweep runs once per CPI
        // after the per-meta pass (borrow-before-delegation precedence).
        if crate::write_policy::lamport_gate_active() {
            let mut m = 0;
            while m < instruction.accounts.len() {
                if instruction.accounts[m].is_writable {
                    crate::write_policy::check_lamport_delegation(account_views[m].address())?;
                }
                m += 1;
            }
        }
        validate_no_duplicate_writable(instruction, account_views)?;
        // Second (build) walk over the FULL view list.
        Ok(scratch_fingerprint(account_views))
    }

    /// The fused default tier reproduced exactly as production `invoke_signed`
    /// runs it: interleave per-meta validation with the scratch build, then
    /// run the duplicate-writable scan.
    fn reference_fused_default(
        instruction: &InstructionView<'_, '_, '_, '_>,
        account_views: &[&AccountView<'_>],
        signers_seeds: &[Signer<'_, '_>],
    ) -> Result<std::string::String, ProgramError> {
        let metas_len = instruction.accounts.len();
        if account_views.len() < metas_len {
            return Err(ProgramError::NotEnoughAccountKeys);
        }
        let mut s = std::string::String::new();
        let mut i = 0;
        while i < account_views.len() {
            let actual = account_views[i];
            if i < metas_len {
                let expected = &instruction.accounts[i];
                if !address_eq(actual.address(), expected.address) {
                    return Err(ProgramError::InvalidAccountData);
                }
                if expected.is_signer
                    && !actual.is_signer()
                    && !signer_authority_supplied(signers_seeds)
                {
                    return Err(ProgramError::MissingRequiredSignature);
                }
                if expected.is_writable && !actual.is_writable() {
                    return Err(ProgramError::Immutable);
                }
                if expected.is_writable {
                    actual.check_borrow_mut()?;
                } else {
                    actual.check_borrow()?;
                }
            }
            s.push_str(&std::format!("[{}]={:?};", i, CpiAccount::from(actual)));
            i += 1;
        }
        // Mirrors production's once-per-CPI delegation sweep placement.
        if crate::write_policy::lamport_gate_active() {
            let mut m = 0;
            while m < metas_len {
                if instruction.accounts[m].is_writable {
                    crate::write_policy::check_lamport_delegation(account_views[m].address())?;
                }
                m += 1;
            }
        }
        validate_no_duplicate_writable(instruction, account_views)?;
        Ok(s)
    }

    #[test]
    fn signed_preflight_defers_pda_derivation_to_the_svm() {
        let (_backing, account) = make_account([50; 32]);
        let callee = Address::new_from_array([7; 32]);
        let metas = [InstructionAccount::readonly_signer(account.address())];
        let instruction = InstructionView {
            program_id: &callee,
            data: &[0u8],
            accounts: &metas,
        };
        let views = [&account];
        let seed_bytes = [9u8];
        let seeds = [Seed::from(&seed_bytes)];
        let signers = [Signer::from(&seeds)];

        // The callee id is not the caller id and therefore cannot be used to
        // derive the PDA here. Host invocation is a no-op after preflight;
        // on SVM the invoke_signed syscall validates the same seed group
        // against the actual caller before granting signer privilege.
        assert_eq!(invoke_signed(&instruction, &views, &signers), Ok(()));
        assert_eq!(
            invoke_signed(&instruction, &views, &[]),
            Err(ProgramError::MissingRequiredSignature)
        );
    }

    #[test]
    fn fused_build_matches_split_build_and_per_tier_errors() {
        use crate::write_policy::{install_lamport_gate, write_policy_violation, WritePolicy};

        let program_id = Address::new_from_array([7; 32]);

        // (1) Valid multi-account CPI (two distinct writable accounts, no
        //     gate installed). Fused and split builds must produce the SAME
        //     scratch, and production `invoke` must accept it.
        {
            let (_a, first) = make_account([51; 32]);
            let (_b, second) = make_account([52; 32]);
            let metas = [
                InstructionAccount::writable(first.address()),
                InstructionAccount::writable(second.address()),
            ];
            let ix = InstructionView {
                program_id: &program_id,
                data: &[0u8],
                accounts: &metas,
            };
            let views: [&AccountView<'_>; 2] = [&first, &second];

            let split = reference_split_default(&ix, &views[..], &[]);
            let fused = reference_fused_default(&ix, &views[..], &[]);
            assert!(split.is_ok());
            // Same scratch bytes, and same Result overall.
            assert_eq!(split, fused);
            // Production fused path accepts the valid CPI (off-chain no-op).
            assert_eq!(invoke::<2>(&ix, &views), Ok(()));
        }

        // (2) Signer-missing meta: a required-signer meta over a non-signer
        //     account. Both builds refuse identically, and production too.
        {
            let (_a, acct) = make_account([53; 32]);
            let metas = [InstructionAccount::readonly_signer(acct.address())];
            let ix = InstructionView {
                program_id: &program_id,
                data: &[0u8],
                accounts: &metas,
            };
            let views: [&AccountView<'_>; 1] = [&acct];

            let split = reference_split_default(&ix, &views[..], &[]);
            let fused = reference_fused_default(&ix, &views[..], &[]);
            assert_eq!(split, Err(ProgramError::MissingRequiredSignature));
            assert_eq!(split, fused);
            assert_eq!(
                invoke::<1>(&ix, &views).unwrap_err(),
                ProgramError::MissingRequiredSignature
            );
        }

        // (3) Writable-meta lamport-delegation refusal: an installed gate
        //     that declares nothing for the account. The refusal must fire on
        //     the fused build exactly as on the split build (indexed policy
        //     error), and production must surface the same error.
        {
            let (_a, acct) = make_account([54; 32]);
            let accounts = [acct];
            static P: WritePolicy = WritePolicy::with_lamports(&[], &[]);
            let _gate = install_lamport_gate(&accounts, &P);

            let metas = [InstructionAccount::writable(accounts[0].address())];
            let ix = InstructionView {
                program_id: &program_id,
                data: &[0u8],
                accounts: &metas,
            };
            let views: [&AccountView<'_>; 1] = [&accounts[0]];

            let split = reference_split_default(&ix, &views[..], &[]);
            let fused = reference_fused_default(&ix, &views[..], &[]);
            assert_eq!(split, Err(write_policy_violation(0)));
            assert_eq!(split, fused);
            assert_eq!(
                invoke::<1>(&ix, &views).unwrap_err(),
                write_policy_violation(0)
            );
        }

        // (4) Deduped (duplicate account) case: two writable metas naming the
        //     SAME account. The deduped tier (unchanged by fusion) must still
        //     reject the double-mutation footgun.
        {
            let (_a, acct) = make_account([55; 32]);
            let metas = [
                InstructionAccount::writable(acct.address()),
                InstructionAccount::writable(acct.address()),
            ];
            let ix = InstructionView {
                program_id: &program_id,
                data: &[0u8],
                accounts: &metas,
            };
            // A single deduped info backs both metas.
            assert_eq!(
                invoke_signed_deduped::<1>(&ix, &[&acct], &[]).unwrap_err(),
                ProgramError::AccountBorrowFailed
            );
        }
    }

    // -- A wide call checks first: same refusals, same order ---------------

    /// One fault to plant in a call of `N` accounts.
    #[derive(Clone, Copy, Debug)]
    enum Fault {
        None,
        /// The meta at this index names an address no view has.
        OtherAddress(usize),
        /// The meta at this index asks for a signature its account lacks.
        Unsigned(usize),
        /// The meta at this index is writable and its account is not.
        ReadOnly(usize),
        /// The account at this index is borrowed when the call is made.
        Borrowed(usize),
        /// The last meta names the first account, both writable.
        Twice,
        /// A read-only account at 0 and the first account named twice.
        ReadOnlyAndTwice,
        /// One account both unsigned and read-only where its meta asks for
        /// both.
        UnsignedAndReadOnly(usize),
        /// The meta's address is a copy of the account's, at another place.
        CopiedAddress(usize),
    }

    /// Make one call of `N` writable accounts with `fault` planted and
    /// return what it said: through [`invoke_signed`], or through
    /// [`invoke_signed_in_one_pass`] when `one_pass` is set. `tag` keeps the
    /// addresses of two calls apart.
    fn call_with<const N: usize>(fault: Fault, tag: u8, one_pass: bool) -> ProgramResult {
        let program_id = Address::new_from_array([7; 32]);
        let mut backings = std::vec::Vec::new();
        let mut owned = std::vec::Vec::new();
        for index in 0..N {
            let mut key = [tag; 32];
            key[0] = index as u8;
            let (backing, view) = make_account(key);
            let raw = view.account_ptr() as *mut RuntimeAccount;
            let read_only = matches!(
                fault,
                Fault::ReadOnly(at) | Fault::UnsignedAndReadOnly(at) if at == index
            ) || (matches!(fault, Fault::ReadOnlyAndTwice) && index == 0);
            if read_only {
                // SAFETY: `raw` is this test's own live record.
                unsafe { (*raw).is_writable = 0 };
            }
            backings.push(backing);
            owned.push(view);
        }
        let other = Address::new_from_array([0xEE; 32]);
        let copies: std::vec::Vec<Address> = owned.iter().map(|view| *view.address()).collect();
        let mut metas: std::vec::Vec<InstructionAccount<'_>> = owned
            .iter()
            .map(|view| InstructionAccount::writable(view.address()))
            .collect();
        match fault {
            Fault::OtherAddress(at) => metas[at] = InstructionAccount::writable(&other),
            Fault::Unsigned(at) | Fault::UnsignedAndReadOnly(at) => {
                metas[at] = InstructionAccount::writable_signer(owned[at].address())
            }
            Fault::Twice | Fault::ReadOnlyAndTwice => {
                metas[N - 1] = InstructionAccount::writable(owned[0].address())
            }
            Fault::CopiedAddress(at) => metas[at] = InstructionAccount::writable(&copies[at]),
            Fault::None | Fault::ReadOnly(_) | Fault::Borrowed(_) => {}
        }
        let mut views: std::vec::Vec<&AccountView<'_>> = owned.iter().collect();
        if matches!(fault, Fault::Twice | Fault::ReadOnlyAndTwice) {
            views[N - 1] = &owned[0];
        }
        let views: [&AccountView<'_>; N] = views.try_into().ok().unwrap();
        let guard = match fault {
            Fault::Borrowed(at) => Some(owned[at].try_borrow_mut().unwrap()),
            _ => None,
        };
        let instruction = InstructionView {
            program_id: &program_id,
            data: &[0u8],
            accounts: &metas,
        };
        let result = if one_pass {
            invoke_signed_in_one_pass::<N>(&instruction, &views, &[])
        } else {
            invoke_signed::<N>(&instruction, &views, &[])
        };
        drop(guard);
        drop(backings);
        result
    }

    #[test]
    fn both_orders_refuse_the_same_calls_in_the_same_order() {
        // Two widths, each through the checks-first body and through the
        // single pass.
        const SHORT: usize = 5;
        const WIDE: usize = 6;

        let mut faults = std::vec![Fault::None, Fault::Twice, Fault::ReadOnlyAndTwice];
        for at in [0, 2, SHORT - 1] {
            faults.extend([
                Fault::OtherAddress(at),
                Fault::Unsigned(at),
                Fault::ReadOnly(at),
                Fault::Borrowed(at),
                Fault::UnsignedAndReadOnly(at),
                Fault::CopiedAddress(at),
            ]);
        }
        for (number, fault) in faults.into_iter().enumerate() {
            let short = call_with::<SHORT>(fault, 0x60 + number as u8, false);
            let wide = call_with::<WIDE>(fault, 0xA0 + number as u8, false);
            assert_eq!(short, wide, "{fault:?}");
            assert_eq!(
                call_with::<SHORT>(fault, 0x60 + number as u8, true),
                short,
                "{fault:?}"
            );
            assert_eq!(
                call_with::<WIDE>(fault, 0xA0 + number as u8, true),
                wide,
                "{fault:?}"
            );
            let expected = match fault {
                Fault::None | Fault::CopiedAddress(_) => Ok(()),
                Fault::OtherAddress(_) => Err(ProgramError::InvalidAccountData),
                // The signature is asked for before the writable flag.
                Fault::Unsigned(_) | Fault::UnsignedAndReadOnly(_) => {
                    Err(ProgramError::MissingRequiredSignature)
                }
                // A read-only account is refused where it stands, before
                // the scan for an account named twice.
                Fault::ReadOnly(_) | Fault::ReadOnlyAndTwice => Err(ProgramError::Immutable),
                Fault::Borrowed(_) | Fault::Twice => Err(ProgramError::AccountBorrowFailed),
            };
            assert_eq!(wide, expected, "{fault:?}");
        }

        // The checks-first body by name, with a fault in its last account.
        let (_backings, owned): (std::vec::Vec<_>, std::vec::Vec<_>) = (0..WIDE)
            .map(|index| make_account([0xD0 + index as u8; 32]))
            .unzip();
        let other = Address::new_from_array([0xEF; 32]);
        let mut metas: std::vec::Vec<InstructionAccount<'_>> = owned
            .iter()
            .map(|view| InstructionAccount::writable(view.address()))
            .collect();
        let views: std::vec::Vec<&AccountView<'_>> = owned.iter().collect();
        let views: [&AccountView<'_>; WIDE] = views.try_into().ok().unwrap();
        let program_id = Address::new_from_array([7; 32]);
        let accepted = InstructionView {
            program_id: &program_id,
            data: &[0u8],
            accounts: &metas,
        };
        assert_eq!(
            invoke_signed_checks_first::<WIDE>(&accepted, &views, &[]),
            Ok(())
        );
        metas[WIDE - 1] = InstructionAccount::writable(&other);
        let refused = InstructionView {
            program_id: &program_id,
            data: &[0u8],
            accounts: &metas,
        };
        assert_eq!(
            invoke_signed_checks_first::<WIDE>(&refused, &views, &[]),
            Err(ProgramError::InvalidAccountData)
        );
    }
}

#[cfg(test)]
#[path = "cpi_dedup_tests.rs"]
mod dedup_tests;

#[cfg(test)]
#[path = "cpi_forward_tests.rs"]
mod forward_tests;
