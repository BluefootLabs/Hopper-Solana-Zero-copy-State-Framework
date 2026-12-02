//! The seeds an account was created at are not fields of its layout, so a
//! mutable hold of the layout has nothing of theirs to assign. The layout's
//! own fields are all that `&mut` reaches.

use hopper::prelude::*;

pub const SEED: &[u8] = b"counter";

#[derive(Clone, Copy)]
#[repr(C)]
#[account(version = 1, seeds = [SEED, authority: Address])]
pub struct Counter {
    pub count: WireU64,
}

#[derive(Accounts)]
pub struct Reassign<'info> {
    pub authority: Signer<'info>,
    pub next: UncheckedAccount<'info>,
    #[account(seeds = [SEED, authority.address().as_array()], seeds::stored)]
    pub counter: StateMut<'info, Counter>,
}

#[program(entrypoint = false)]
mod reassign {
    use super::*;

    #[instruction(0)]
    pub fn reassign(ctx: Ctx<Reassign>) -> ProgramResult {
        // The layout has no such field to assign.
        ctx.accounts.counter.authority = *ctx.accounts.next.address();
        Ok(())
    }
}

fn main() {}
