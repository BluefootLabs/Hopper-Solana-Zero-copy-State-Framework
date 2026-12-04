//! A `State<'info, T>` field is held for reading, and `realloc` changes the
//! account's length. The derive refuses the pair and names `StateMut`, which
//! the context sizes and then holds for writing.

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
    pub counter: State<'info, Counter>,

    pub system_program: Program<'info, System>,
}

fn main() {}
