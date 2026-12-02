//! The seeds an account was created at are not fields of its layout. They
//! sit in a block after the fields, and the only way to them is `seeds()`,
//! which hands out a shared reference. A handler that holds the account for
//! writing can read them and cannot write them.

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
        // Reading is fine.
        let _was = ctx.accounts.counter.seeds()?.authority;
        // Writing is not: the block is behind a shared reference.
        ctx.accounts.counter.seeds()?.authority = *ctx.accounts.next.address();
        ctx.accounts.counter.seeds()?.bump = 0;
        Ok(())
    }
}

fn main() {}
