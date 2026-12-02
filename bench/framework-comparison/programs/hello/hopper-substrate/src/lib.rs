//! Hello on Hopper's raw tier: an entrypoint and one log line.
//!
//! This is the floor measurement. The handler reads no account and no
//! instruction data, so what is measured is the entrypoint's walk over the
//! one account it is given and the log syscall. Nothing is validated here;
//! the framework fixture beside this one checks its signer.
#![cfg_attr(target_os = "solana", no_std)]

use hopper::prelude::{AccountView, Address, ProgramResult};

#[cfg(target_os = "solana")]
mod __hopper_sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

// One account is the most this program is given, so the entrypoint's
// account scratch is one slot instead of the transaction maximum.
#[cfg(target_os = "solana")]
hopper::program_entrypoint!(process, 1);

pub fn process(_program_id: &Address, _accounts: &[AccountView], _data: &[u8]) -> ProgramResult {
    hopper::substrate::log::log("Hello, Solana!");
    Ok(())
}
