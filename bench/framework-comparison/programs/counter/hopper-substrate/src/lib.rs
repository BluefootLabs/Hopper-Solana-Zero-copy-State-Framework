//! A PDA counter on Hopper's raw tier.
//!
//! One counter per authority at `["counter", authority]`. `open` creates it
//! and `count` adds one. There is no context derive and no dispatch macro:
//! the handlers take the loader's accounts as they arrive and use four
//! pieces of the raw tier directly.
//!
//! - **Typed compact state.** `#[hopper::state(compact, disc = 1)]` is a
//!   one-byte discriminator followed by the body, ten bytes in all.
//!   `init_compact_mut` and `load_compact_mut` check the length and the
//!   discriminator and hand back the typed view.
//! - **One flag test.** `expect_signer_writable` reads the signer and
//!   writable bits in one masked compare.
//! - **A create that cannot be blocked.** `CreateAccountAllowPrefund` tops
//!   the balance up to the rent minimum, so lamports someone sent to the
//!   address beforehand do not stop the account from being created. The
//!   System Program accepts the signature only for the address the seeds
//!   derive, which is the address check.
//! - **One hash to bind the account.** An account this program owns that
//!   holds a `Counter` can only have been created by `open`, signed with
//!   its seeds. `count` therefore verifies the address with a single
//!   SHA-256 under the stored bump and skips the curve check a full
//!   derivation pays for.
//!
//! Instruction data: `[0, bump]` opens, `[1]` counts. Both handlers log one
//! line, the same observable work the reference programs do.
#![cfg_attr(target_os = "solana", no_std)]

use hopper::pda::verify_pda_address;
use hopper::prelude::{AccountView, Address, ProgramError, ProgramResult, WireU64};
use hopper::substrate::log::log;
use hopper::substrate::sysvar::Rent;
use hopper::substrate::{Seed, Signer};
use hopper::system::CreateAccountAllowPrefund;

#[cfg(target_os = "solana")]
mod __hopper_sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

// `open` takes three accounts, the most either instruction is given. The
// fast entrypoint takes them from the table the loader writes after the
// program id, so no account record is walked; a runtime that passes no
// instruction-data pointer gets the walk.
#[cfg(target_os = "solana")]
hopper::fast_entrypoint!(process, 3);

pub const SEED: &[u8] = b"counter";

/// `[disc = 1][bump][count u64 LE]`.
#[derive(Clone, Copy, Debug, Default)]
#[hopper::state(compact, disc = 1)]
#[repr(C)]
pub struct Counter {
    #[bump]
    pub bump: u8,
    pub count: WireU64,
}

pub fn process(program_id: &Address, accounts: &[AccountView], data: &[u8]) -> ProgramResult {
    match data {
        [0, bump] => open(program_id, accounts, *bump),
        [1] => count(program_id, accounts),
        _ => Err(ProgramError::InvalidInstructionData),
    }
}

fn open(program_id: &Address, accounts: &[AccountView], bump: u8) -> ProgramResult {
    let [authority, counter, _system_program] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    // The authority pays for the account.
    authority.expect_signer_writable(true, true)?;

    let bump_seed = [bump];
    let seeds = [
        Seed::from(SEED),
        Seed::from(authority.address().as_array()),
        Seed::from(&bump_seed[..]),
    ];
    let rent = Rent::get()?.minimum_balance(Counter::INIT_SPACE);
    CreateAccountAllowPrefund {
        to: counter,
        funding: Some((authority, rent.saturating_sub(counter.lamports()))),
        space: Counter::INIT_SPACE as u64,
        owner: program_id,
    }
    .invoke_signed(&[Signer::from(&seeds)])?;

    // The System Program zero-filled the allocation, so the count starts at
    // zero. This stamps the discriminator and stores the bump that just
    // signed.
    counter.init_compact_mut::<Counter>()?.bump = bump;

    log("Counter initialized");
    Ok(())
}

fn count(program_id: &Address, accounts: &[AccountView]) -> ProgramResult {
    let [authority, counter] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    authority.check_signer()?;
    counter.check_owned_by(program_id)?;

    let mut state = counter.load_compact_mut::<Counter>()?;
    verify_pda_address(
        &[
            SEED,
            authority.address().as_array(),
            core::slice::from_ref(&state.bump),
        ],
        program_id,
        counter.address(),
    )?;
    state.count.checked_add_assign(1)?;

    log("Counter incremented");
    Ok(())
}
