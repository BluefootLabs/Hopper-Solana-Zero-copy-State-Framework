//! A layout that declares its seeds is only ever created with them stored.
//! `init` with the seeds stores them. `init` without them, or adopting a
//! pre-allocated account with `zero`, would leave the seed block zeroed in
//! an account every later comparison trusts, so both are compile errors.

use hopper::prelude::*;

pub const SEED: &[u8] = b"counter";

#[account(seeds = [SEED, authority: Address])]
pub struct Counter {
    pub count: u64,
}

#[derive(Accounts)]
pub struct InitializeWithoutSeeds<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,
    #[account(init, payer = authority)]
    pub counter: InitAccount<'info, Counter>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Adopt<'info> {
    #[account(zero)]
    pub counter: Account<'info, Counter>,
}

fn main() {}
