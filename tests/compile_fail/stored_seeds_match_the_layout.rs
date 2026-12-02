//! The seeds a field lists under `seeds::stored` are the layout's seeds: the
//! same count, the same constants, a variable seed where the layout stores
//! one. A context that disagrees does not compile.

use hopper::prelude::*;

pub const SEED: &[u8] = b"counter";

#[derive(Clone, Copy)]
#[repr(C)]
#[account(version = 1, seeds = [SEED, authority: Address])]
pub struct Counter {
    pub count: WireU64,
}

#[derive(Accounts)]
pub struct OtherConstant<'info> {
    pub authority: Signer<'info>,
    #[account(seeds = [b"tally", authority.address().as_array()], seeds::stored)]
    pub counter: Account<'info, Counter>,
}

#[derive(Accounts)]
pub struct OneSeedShort<'info> {
    #[account(seeds = [SEED], seeds::stored)]
    pub counter: Account<'info, Counter>,
}

#[derive(Accounts)]
pub struct ConstantWhereOneIsStored<'info> {
    #[account(seeds = [SEED, SEED], seeds::stored)]
    pub counter: Account<'info, Counter>,
}

fn main() {}
