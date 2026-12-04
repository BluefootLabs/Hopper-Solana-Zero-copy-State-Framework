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

/// The widest leg the router relays.
pub const MAX_LEG_ACCOUNTS: usize = 32;
/// The most accounts one route may list, the called program included.
pub const MAX_ROUTE_ACCOUNTS: usize = 64;

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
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

#[cfg(not(feature = "repeat-relay"))]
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
        #[cfg(not(feature = "flagged-relay"))]
        relay(called.address(), run, bytes)?;
        #[cfg(feature = "flagged-relay")]
        {
            let seeds = [
                hopper::cpi::Seed::from(b"route".as_slice()),
                hopper::cpi::Seed::from(bump),
            ];
            hopper::cpi::forward_with_flags::<MAX_LEG_ACCOUNTS>(
                called.address(),
                run,
                flags,
                bytes,
                &[hopper::cpi::Signer::from(&seeds)],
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
    feature = "repeat-relay"
)))]
#[inline(always)]
fn relay(called: &Address, run: &[AccountView<'_>], bytes: &[u8]) -> ProgramResult {
    hopper::cpi::forward::<MAX_LEG_ACCOUNTS>(called, run, bytes)
}

// A frame of its own: the builder holds its account and byte storage inline.
#[cfg(all(feature = "builder-relay", not(feature = "repeat-relay")))]
#[inline(never)]
fn relay<'a>(called: &'a Address, run: &'a [AccountView<'a>], bytes: &[u8]) -> ProgramResult {
    let mut call = hopper::cpi::DynCpi::<MAX_LEG_ACCOUNTS, 255>::new(called);
    for account in run {
        call.push_account(account, account.is_writable(), account.is_signer())?;
    }
    call.push_data(bytes)?;
    call.invoke()
}
