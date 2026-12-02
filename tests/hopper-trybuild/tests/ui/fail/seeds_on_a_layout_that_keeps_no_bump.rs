//! `seeds = [..]` with no `bump` checks the address with what the layout
//! keeps: its stored seeds, or the byte its `#[bump]` field holds. A layout
//! that keeps neither has nothing to check with, and the error says what to
//! add instead of naming a constant the layout does not have.

use hopper::prelude::*;

#[hopper::state(disc = 1, version = 1)]
pub struct NoBump {
    pub admin: Address,
    pub count: u64,
}

#[derive(Accounts)]
pub struct UsesSeeds<'info> {
    pub admin: Signer<'info>,
    #[account(seeds = [b"cfg", admin])]
    pub config: Account<'info, NoBump>,
}

fn main() {}
