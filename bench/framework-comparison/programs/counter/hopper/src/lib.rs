//! A PDA counter with the Hopper framework.
//!
//! One counter per authority at `[Counter::BOUND_SEED, authority]`. The two
//! contexts declare everything that has to hold, and the handlers contain
//! only the work: `increment` adds one, and `initialize` only logs, because
//! `init` creates the account when the context binds.
//!
//! What the declarations buy:
//!
//! - `init` creates the account in one System Program call that also works
//!   when the address already holds lamports, signs it with the seeds, and
//!   stores the bump in the `#[bump]` field. The seeds are proven by that
//!   signature, so `initialize` pays for no separate derivation.
//! - `bump = stored` on `increment` checks the address with one SHA-256
//!   under the stored bump, over a seed that carries the layout
//!   fingerprint, after the owner and length checks.
//! - `StateMut` holds the counter from bind until the handler returns, so
//!   `increment` adds to the field in place and the layout is checked once.
//! - The account stores no header and no tag. Its address carries the
//!   layout fingerprint, so it is 9 bytes: bump, count.
//!
//! Instruction data: `[0, bump]` initializes, `[1]` increments. Both
//! handlers log one line, the same observable work the reference programs
//! do. This fixture does not enable `strict_writes`.
#![cfg_attr(target_os = "solana", no_std)]

use hopper::prelude::*;
use hopper::substrate::log::log;

hopper::nostd_runtime!();

// `bind` names the seed word. `Counter::BOUND_SEED` is that word and the
// eight fingerprint bytes of the layout. The account stores neither: its
// address holds them, and each field below has to derive it from them.
#[account(tag0, discriminator = 1, bind = b"counter")]
pub struct Counter {
    #[bump]
    pub bump: u8,
    pub count: u64,
}

#[derive(Accounts)]
#[instruction(bump: u8)]
pub struct Initialize<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    #[account(init, payer = authority, seeds = [Counter::BOUND_SEED, authority], bump = bump)]
    pub counter: InitAccount<'info, Counter>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Increment<'info> {
    pub authority: Signer<'info>,

    #[account(seeds = [Counter::BOUND_SEED, authority], bump = stored)]
    pub counter: StateMut<'info, Counter>,
}

#[program(profile = "tiny")]
mod counter_program {
    use super::*;

    /// The counter exists by the time this runs. The context reads `bump`
    /// from the first argument, and the System Program zero-fills the
    /// allocation, so the count starts at zero without a write.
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
