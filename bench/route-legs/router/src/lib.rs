//! A router: one instruction, several legs, each relayed to a called program.
//!
//! Accounts: the called program first, then every leg's accounts in route
//! order. Data: the leg count, then for each leg its account count, its
//! byte count and that many bytes for the called program.
//!
//! ```text
//! legs | width len bytes.. | width len bytes.. | ..
//! ```
//!
//! Each leg hands its run of accounts and its bytes to the called program
//! with the privileges the accounts hold in the transaction. The default
//! build relays with `cpi::forward`. The `builder-relay` feature relays with
//! `DynCpi` so the two can be measured against each other.
//!
//! The `flagged-relay` feature relays with `cpi::forward_with_flags`. Its
//! data names a bump after the leg count and one flag byte per account
//! before each leg's bytes, and the router signs every leg as the address
//! derived from `"route"` and that bump:
//!
//! ```text
//! legs bump | width len flags.. bytes.. | ..
//! ```
#![cfg_attr(target_os = "solana", no_std)]

// The repeated and context variants live in their own modules.
#[cfg(not(feature = "repeat-relay"))]
use hopper::prelude::*;

#[cfg(feature = "wide-scratch")]
extern crate alloc;

/// Heap scratch of `len` slots, each holding `fill`. The reservation can
/// fail, and then the route is refused: a wide route asks for more heap
/// than a transaction may have, and nothing here takes an allocation path
/// that aborts.
#[cfg(feature = "wide-scratch")]
fn heap_scratch<T: Clone>(
    len: usize,
    fill: T,
) -> Result<alloc::vec::Vec<T>, hopper::prelude::ProgramError> {
    let mut scratch = alloc::vec::Vec::new();
    scratch
        .try_reserve_exact(len)
        .map_err(|_| hopper::prelude::ProgramError::InvalidArgument)?;
    scratch.resize(len, fill);
    Ok(scratch)
}

/// The widest leg the router relays.
pub const MAX_LEG_ACCOUNTS: usize = 32;
/// The most accounts one route may list, the called program included.
#[cfg(not(feature = "wide-scratch"))]
pub const MAX_ROUTE_ACCOUNTS: usize = 64;
#[cfg(feature = "wide-scratch")]
pub const MAX_ROUTE_ACCOUNTS: usize = 128;

#[cfg(target_os = "solana")]
mod sbf {
    #[cfg(not(feature = "wide-scratch"))]
    hopper::no_allocator!();
    #[cfg(feature = "wide-scratch")]
    hopper::default_allocator!();
    hopper::nostd_panic_handler!();
    hopper::program_entrypoint!(super::process_instruction, { super::MAX_ROUTE_ACCOUNTS });
}

#[cfg(all(feature = "repeat-relay", not(feature = "context-plan")))]
mod repeated;
#[cfg(all(feature = "repeat-relay", not(feature = "context-plan")))]
pub use repeated::process_instruction;

#[cfg(feature = "context-plan")]
mod context_plan;
#[cfg(feature = "context-plan")]
pub use context_plan::process_instruction;

#[cfg(not(any(feature = "repeat-relay", feature = "indexed-forward")))]
pub fn process_instruction<'info>(
    _program: &Address,
    accounts: &'info [AccountView<'info>],
    data: &[u8],
) -> ProgramResult {
    let (called, mut accounts) = accounts
        .split_first()
        .ok_or(ProgramError::NotEnoughAccountKeys)?;
    let (&legs, mut data) = data
        .split_first()
        .ok_or(ProgramError::InvalidInstructionData)?;
    #[cfg(feature = "flagged-relay")]
    let bump = {
        let (bump, rest) = data
            .split_first()
            .ok_or(ProgramError::InvalidInstructionData)?;
        data = rest;
        core::slice::from_ref(bump)
    };
    #[cfg(feature = "wide-forward")]
    let (mut meta_scratch, mut record_scratch) = {
        use core::mem::MaybeUninit;
        use hopper::cpi::{CpiAccount, InstructionAccount};
        let capacity = accounts.len();
        (
            heap_scratch(capacity, MaybeUninit::<InstructionAccount<'info>>::uninit())?,
            heap_scratch(capacity, MaybeUninit::<CpiAccount<'info>>::uninit())?,
        )
    };
    let mut leg = 0;
    while leg < legs {
        let [width, len, rest @ ..] = data else {
            return Err(ProgramError::InvalidInstructionData);
        };
        #[cfg(feature = "flagged-relay")]
        let (flags, rest) = rest
            .split_at_checked(*width as usize)
            .ok_or(ProgramError::InvalidInstructionData)?;
        let (bytes, rest) = rest
            .split_at_checked(*len as usize)
            .ok_or(ProgramError::InvalidInstructionData)?;
        let (run, after) = accounts
            .split_at_checked(*width as usize)
            .ok_or(ProgramError::NotEnoughAccountKeys)?;
        #[cfg(not(any(feature = "flagged-relay", feature = "wide-forward")))]
        relay(called.address(), run, bytes)?;
        #[cfg(all(feature = "wide-forward", not(feature = "flagged-relay")))]
        hopper::cpi::forward_in(
            called.address(),
            run,
            bytes,
            &mut meta_scratch,
            &mut record_scratch,
        )?;
        #[cfg(feature = "flagged-relay")]
        {
            let seeds = [
                hopper::cpi::Seed::from(b"route".as_slice()),
                hopper::cpi::Seed::from(bump),
            ];
            #[cfg(not(feature = "wide-forward"))]
            hopper::cpi::forward_with_flags::<MAX_LEG_ACCOUNTS>(
                called.address(),
                run,
                flags,
                bytes,
                &[hopper::cpi::Signer::from(&seeds)],
            )?;
            #[cfg(feature = "wide-forward")]
            hopper::cpi::forward_with_flags_in(
                called.address(),
                run,
                flags,
                bytes,
                &[hopper::cpi::Signer::from(&seeds)],
                &mut meta_scratch,
                &mut record_scratch,
            )?;
        }
        data = rest;
        accounts = after;
        leg += 1;
    }
    Ok(())
}

#[cfg(not(any(
    feature = "builder-relay",
    feature = "flagged-relay",
    feature = "repeat-relay",
    feature = "wide-scratch"
)))]
#[inline(always)]
fn relay(called: &Address, run: &[AccountView<'_>], bytes: &[u8]) -> ProgramResult {
    hopper::cpi::forward::<MAX_LEG_ACCOUNTS>(called, run, bytes)
}

// A frame of its own: the builder holds its account and byte storage inline.
#[cfg(all(
    feature = "builder-relay",
    not(feature = "repeat-relay"),
    not(feature = "wide-scratch")
))]
#[inline(never)]
fn relay<'a>(called: &'a Address, run: &'a [AccountView<'a>], bytes: &[u8]) -> ProgramResult {
    let mut call = hopper::cpi::DynCpi::<MAX_LEG_ACCOUNTS, 255>::new(called);
    for account in run {
        call.push_account(account, account.is_writable(), account.is_signer())?;
    }
    call.push_data(bytes)?;
    call.invoke()
}

#[cfg(all(
    feature = "wide-scratch",
    not(any(
        feature = "repeat-relay",
        feature = "wide-forward",
        feature = "flagged-relay",
        feature = "indexed-forward"
    ))
))]
#[inline(never)]
fn relay<'a>(called: &Address, run: &'a [AccountView<'a>], bytes: &[u8]) -> ProgramResult {
    use core::mem::MaybeUninit;
    use hopper::cpi::{invoke_signed_deduped_in, CpiAccount, InstructionAccount, InstructionView};

    // This fixture routes distinct accounts. The strict checked API
    // refuses repeated writable metas before handing them off.
    let Some(first) = run.first() else {
        let empty = InstructionView {
            program_id: called,
            data: bytes,
            accounts: &[],
        };
        return invoke_signed_deduped_in(&empty, &[], &[], &mut []);
    };
    let mut infos = heap_scratch(run.len(), first)?;
    let mut metas = heap_scratch(run.len(), InstructionAccount::from(first))?;
    for ((info, meta), account) in infos.iter_mut().zip(metas.iter_mut()).zip(run) {
        *info = account;
        *meta = InstructionAccount::from(account);
    }
    let mut scratch = heap_scratch(run.len(), MaybeUninit::<CpiAccount<'a>>::uninit())?;
    invoke_signed_deduped_in(
        &InstructionView {
            program_id: called,
            data: bytes,
            accounts: &metas,
        },
        &infos,
        &[],
        &mut scratch,
    )
}

// Indexed routes keep one table for the whole instruction. A leg carries
// ordered (table slot, flags) bytes instead of repeating account views.
// The capacity byte sizes the two caller-owned buffers once for all legs.
#[cfg(all(
    feature = "indexed-forward",
    not(any(feature = "repeat-relay", feature = "indexed-repeat"))
))]
pub fn process_instruction<'info>(
    _program: &Address,
    accounts: &'info [AccountView<'info>],
    data: &[u8],
) -> ProgramResult {
    use core::mem::MaybeUninit;
    #[cfg(feature = "indexed-compact")]
    use hopper::cpi::forward_indexed_compact_in as forward_indexed_in;
    #[cfg(not(feature = "indexed-compact"))]
    use hopper::cpi::forward_indexed_in;
    use hopper::cpi::{CpiAccount, InstructionAccount};

    let (called, table) = accounts
        .split_first()
        .ok_or(ProgramError::NotEnoughAccountKeys)?;
    let [legs, capacity, rest @ ..] = data else {
        return Err(ProgramError::InvalidInstructionData);
    };
    let capacity = usize::from(*capacity);
    let mut metas = heap_scratch(capacity, MaybeUninit::<InstructionAccount<'info>>::uninit())?;
    #[cfg(feature = "indexed-compact")]
    let record_capacity = core::cmp::min(capacity, table.len());
    #[cfg(not(feature = "indexed-compact"))]
    let record_capacity = capacity;
    let mut records = heap_scratch(record_capacity, MaybeUninit::<CpiAccount<'info>>::uninit())?;
    let mut data = rest;
    for _ in 0..*legs {
        let [width, len, rest @ ..] = data else {
            return Err(ProgramError::InvalidInstructionData);
        };
        let (roles, rest) = rest
            .split_at_checked(usize::from(*width) * 2)
            .ok_or(ProgramError::InvalidInstructionData)?;
        let (bytes, rest) = rest
            .split_at_checked(usize::from(*len))
            .ok_or(ProgramError::InvalidInstructionData)?;
        forward_indexed_in(
            called.address(),
            table,
            roles,
            bytes,
            &[],
            &mut metas,
            &mut records,
        )?;
        data = rest;
    }
    if !data.is_empty() {
        return Err(ProgramError::InvalidInstructionData);
    }
    Ok(())
}

// The repeated-route format carries one role tape and a list of length-
// prefixed payloads. Both variants read the exact same instruction bytes;
// only the prepared variant retains the topology between invocations.
#[cfg(all(feature = "indexed-repeat", not(feature = "repeat-relay")))]
pub fn process_instruction<'info>(
    _program: &Address,
    accounts: &'info [AccountView<'info>],
    data: &[u8],
) -> ProgramResult {
    use core::mem::MaybeUninit;
    #[cfg(not(feature = "indexed-prepared"))]
    use hopper::cpi::forward_indexed_compact_in;
    #[cfg(feature = "indexed-prepared")]
    use hopper::cpi::PreparedIndexedCpi;
    use hopper::cpi::{CpiAccount, InstructionAccount};

    let (called, table) = accounts
        .split_first()
        .ok_or(ProgramError::NotEnoughAccountKeys)?;
    let [calls, width, rest @ ..] = data else {
        return Err(ProgramError::InvalidInstructionData);
    };
    let width = usize::from(*width);
    let (roles, mut payloads) = rest
        .split_at_checked(width * 2)
        .ok_or(ProgramError::InvalidInstructionData)?;
    let capacity = core::cmp::min(width, table.len());
    let mut metas = heap_scratch(width, MaybeUninit::<InstructionAccount<'info>>::uninit())?;
    let mut records = heap_scratch(capacity, MaybeUninit::<CpiAccount<'info>>::uninit())?;
    #[cfg(feature = "indexed-prepared")]
    let mut unique = heap_scratch(capacity, [0u8; 2])?;
    #[cfg(feature = "indexed-prepared")]
    let plan = PreparedIndexedCpi::new(called.address(), table, roles, &mut metas, &mut unique)?;

    for _ in 0..*calls {
        let (&length, rest) = payloads
            .split_first()
            .ok_or(ProgramError::InvalidInstructionData)?;
        let (bytes, rest) = rest
            .split_at_checked(usize::from(length))
            .ok_or(ProgramError::InvalidInstructionData)?;
        #[cfg(feature = "indexed-prepared")]
        plan.invoke_signed_in(bytes, &[], &mut records)?;
        #[cfg(not(feature = "indexed-prepared"))]
        forward_indexed_compact_in(
            called.address(),
            table,
            roles,
            bytes,
            &[],
            &mut metas,
            &mut records,
        )?;
        payloads = rest;
    }
    if !payloads.is_empty() {
        return Err(ProgramError::InvalidInstructionData);
    }
    Ok(())
}
