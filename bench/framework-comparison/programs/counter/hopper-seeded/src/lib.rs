//! A PDA counter whose account declares its own seeds.
//!
//! One counter per authority at `["counter", authority]`, the same program
//! as `counter/hopper` with one difference: the layout says what its address
//! derives from, and keeps the authority it was created for.
//!
//! - `seeds = [SEED, authority: Address]` on the layout declares the
//!   derivation. The authority and the bump are stored after the layout's
//!   fields, in a block the handler reads through `seeds()` and no mutable
//!   borrow of `Counter` covers.
//! - `init` creates the account when the context binds, before
//!   `initialize` runs. It checks the bump the instruction carries is the
//!   canonical one, signs the creation with the seeds, and stores the
//!   authority and the bump in the same step. The System program accepting
//!   that signature is the proof that this account sits at the address
//!   those seeds derive, and its zero-filled allocation starts the count at
//!   zero. The canonical check is what makes that one address per
//!   authority: it costs nothing for a bump of 255 and one hash and one
//!   curve test for each bump below it. `counter/hopper-seeded-any` is this
//!   program without the check.
//! - `seeds = [SEED, authority]` on `increment` names a layout that stores
//!   its seeds, so the context checks the owner and the layout fingerprint,
//!   which show the account is one this program created, then compares the
//!   signer with the stored authority. No hash runs on the update.
//! - The account is 50 bytes: 9-byte header, count, authority, bump. The
//!   32 stored bytes are what the update no longer hashes for.
//!
//! Instruction data: `[0, bump]` initializes, `[1]` increments. Both
//! handlers log one line, the same observable work the reference programs
//! do. This fixture does not enable `strict_writes`.
#![cfg_attr(target_os = "solana", no_std)]

use hopper::prelude::*;
use hopper::substrate::log::log;

hopper::nostd_runtime!();

pub const SEED: &[u8] = b"counter";

#[account(tag9, seeds = [SEED, authority: Address])]
pub struct Counter {
    pub count: u64,
}

#[derive(Accounts)]
#[instruction(bump: u8)]
pub struct Initialize<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    #[account(init, payer = authority, seeds = [SEED, authority], bump = bump)]
    pub counter: InitAccount<'info, Counter>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Increment<'info> {
    pub authority: Signer<'info>,

    #[account(seeds = [SEED, authority])]
    pub counter: StateMut<'info, Counter>,
}

#[program(profile = "tiny")]
mod counter_program {
    use super::*;

    #[instruction(0)]
    pub fn initialize(_ctx: Ctx<Initialize>, _bump: u8) -> ProgramResult {
        log("Counter initialized");
        Ok(())
    }

    #[instruction(1)]
    pub fn increment(ctx: Ctx<Increment>) -> ProgramResult {
        ctx.accounts.counter.count.checked_add_assign(1)?;
        log("Counter incremented");
        Ok(())
    }
}

// Export the same checked counter interface to host-side client generators.
#[cfg(not(target_os = "solana"))]
hopper::program_manifest! {
    program = counter_program,
    name = "seeded_counter",
    version = "0.0.0",
    layouts = [Counter],
}
