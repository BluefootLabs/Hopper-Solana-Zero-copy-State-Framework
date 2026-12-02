//! A `StateMut<'info, T>` field keeps its data borrow until the context is
//! dropped, and resizing an account needs that borrow released. The derive
//! refuses the pair and names the wrapper that borrows per access.

use hopper::prelude::*;

#[derive(Clone, Copy)]
#[repr(C)]
#[account(discriminator = 1, version = 1)]
pub struct Counter {
    pub count: WireU64,
}

#[derive(Accounts)]
pub struct Grow<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,

    #[account(realloc = 64, realloc_payer = payer)]
    pub counter: StateMut<'info, Counter>,

    pub system_program: Program<'info, System>,
}

fn main() {}
