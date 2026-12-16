//! A PDA counter whose account declares its own seeds, created with a
//! balance the caller quotes.
//!
//! The same program as `counter/hopper-seeded-any` with one difference:
//! `initialize` takes the rent-exempt balance as an argument instead of
//! reading the Rent sysvar. Like that program it accepts any valid bump.
//!
//! - `rent = rent` on the `init` field funds the account with the caller's
//!   figure. When the transaction ends the runtime compares every new
//!   account's balance with its rent-exempt minimum and refuses the
//!   transaction if one holds lamports but too few, so a low quote fails
//!   and a high one spends the payer's own lamports, with the payer's
//!   signature on the instruction that says so. A quote of zero is refused
//!   by the program: the runtime would drop that account without an error.
//! - `seeds = [SEED, authority: Address]` on the layout declares the
//!   derivation. The authority is stored after the layout's fields, where
//!   `init` writes it and nothing else can.
//! - `init` signs the creation with the seeds and stores the authority and
//!   the bump in the same step. The System program accepting that
//!   signature is the proof that this account sits at the address those
//!   seeds derive.
//! - `seeds = [SEED, authority]` on `increment` names a layout that stores
//!   its seeds, so the context checks the owner and the layout fingerprint,
//!   which show the account is one this program created, then compares the
//!   signer with the stored authority. No hash runs on the update.
//! - The account is 50 bytes: 9-byte header, count, authority, bump. The
//!   32 stored bytes are what the update no longer hashes for.
//!
//! Instruction data: `[0, bump, rent: u64 LE]` initializes, `[1]` increments. Both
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
#[instruction(bump: u8, rent: u64)]
pub struct Initialize<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    #[account(init, payer = authority, seeds = [SEED, authority], bump = bump, rent = rent)]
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

    /// The counter exists by the time this runs. The context reads `bump`
    /// and `rent` from the first two arguments: `bump = bump` ties the first
    /// to the seeds the creation is signed with, and `rent = rent` funds the
    /// account with the second.
    #[instruction(0)]
    pub fn initialize(_ctx: Ctx<Initialize>, _bump: u8, _rent: u64) -> ProgramResult {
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
