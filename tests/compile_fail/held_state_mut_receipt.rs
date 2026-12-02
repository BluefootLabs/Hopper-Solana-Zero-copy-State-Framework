//! `#[receipt]` snapshots each mutable account while the bound context is
//! alive, and a `StateMut<'info, T>` field keeps its account exclusively
//! borrowed for that whole time. The pair is refused at compile time
//! instead of failing every call with `AccountBorrowFailed`.

use hopper::prelude::*;

#[derive(Clone, Copy)]
#[repr(C)]
#[account(discriminator = 1, version = 1)]
pub struct Counter {
    pub count: WireU64,
}

#[derive(Accounts)]
pub struct Increment<'info> {
    pub counter: StateMut<'info, Counter>,
}

#[program(entrypoint = false)]
mod receipted {
    use super::*;

    #[instruction(0)]
    #[receipt]
    pub fn increment(ctx: Ctx<Increment>) -> ProgramResult {
        ctx.accounts.counter.count.checked_add_assign(1)
    }
}

fn main() {}
