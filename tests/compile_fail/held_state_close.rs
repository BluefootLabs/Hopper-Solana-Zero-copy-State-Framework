//! `close` empties an account, and a `State<'info, T>` field is held for
//! reading. The derive refuses the pair and names `StateMut`, the held type
//! that is closed after the handler returns.

use hopper::prelude::*;

#[derive(Clone, Copy)]
#[repr(C)]
#[account(discriminator = 1, version = 1)]
pub struct Counter {
    pub count: WireU64,
}

#[derive(Accounts)]
pub struct Retire<'info> {
    #[account(mut)]
    pub receiver: Signer<'info>,

    #[account(mut, close = receiver)]
    pub counter: State<'info, Counter>,
}

fn main() {}
