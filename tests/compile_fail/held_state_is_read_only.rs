//! A `State<'info, T>` field is held for reading. Writing through it is a
//! compile error; the field has to be declared `StateMut<'info, T>`, which
//! also makes the derive require the writable flag.

use hopper::prelude::*;

#[derive(Clone, Copy)]
#[repr(C)]
#[account(discriminator = 1, version = 1)]
pub struct Counter {
    pub count: WireU64,
}

#[derive(Accounts)]
pub struct Peek<'info> {
    pub counter: State<'info, Counter>,
}

#[program(entrypoint = false)]
mod read_only {
    use super::*;

    #[instruction(0)]
    pub fn peek(ctx: Ctx<Peek>) -> ProgramResult {
        ctx.accounts.counter.count.checked_add_assign(1)
    }
}

fn main() {}
