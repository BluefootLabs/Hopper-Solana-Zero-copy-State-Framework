//! A PDA counter whose account declares its own seeds, created at any bump
//! the caller supplies.
//!
//! The same program as `counter/hopper-seeded` with one difference:
//! `any_bump` on the layout. Creation accepts whichever bump the caller
//! passes, as long as it derives a valid address, which is what the
//! hand-written Pinocchio and Pina counters this is measured next to do.
//! About half of the 256 bumps derive one, so an authority can create a
//! counter at more than one address. A layout that needs one account per
//! set of seeds leaves `any_bump` out.
//!
//! - `seeds = [SEED, authority: Address]` on the layout declares the
//!   derivation. The authority and the bump are stored after the layout's
//!   fields, in a block the handler reads through `seeds()` and no mutable
//!   borrow of `Counter` covers.
//! - `init` creates the account when the context binds, before
//!   `initialize` runs: it signs the creation with the seeds and the bump
//!   the instruction carries, and stores the authority and the bump in the
//!   same step. The System program accepting that signature is the proof
//!   that this account sits at an address those seeds derive. The System
//!   program zero-fills the allocation, so the count starts at zero.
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

#[account(tag9, seeds = [SEED, authority: Address], any_bump)]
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
