//! `seeds::stored` trusts bytes only in an account this program created.
//! Naming another owner, another program's seeds or a pre-allocated account
//! takes that away, and so does giving the layout's header to an account
//! by hand: the layout has no `write_init_header`.

use hopper::prelude::*;

pub const SEED: &[u8] = b"counter";
pub const PARTNER: Address = Address::new_from_array([7; 32]);

#[derive(Clone, Copy)]
#[repr(C)]
#[account(version = 1, seeds = [SEED, authority: Address])]
pub struct Counter {
    pub count: WireU64,
}

#[derive(Accounts)]
pub struct OtherOwner<'info> {
    pub authority: Signer<'info>,
    #[account(owner = PARTNER, seeds = [SEED, authority.address().as_array()], seeds::stored)]
    pub counter: Account<'info, Counter>,
}

pub fn stamp(data: &mut [u8]) -> ProgramResult {
    Counter::write_init_header(data)
}

fn main() {}
