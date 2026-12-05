//! A `OneOf` field's write set, its keys and its alias checks are written
//! from what the field declares. A variant that holds its account for
//! writing therefore needs the field declared `mut`, and the build says so
//! with the field's name.

use hopper::prelude::*;

#[derive(Clone, Copy)]
#[repr(C)]
#[account(discriminator = 1, version = 1)]
pub struct Mooring {
    pub nights: WireU64,
}

#[derive(OneOf)]
pub enum Slip<'info> {
    Moored(StateMut<'info, Mooring>),
    Vacant(SystemAccount<'info>),
}

#[derive(Accounts)]
pub struct Settle<'info> {
    pub clerk: Signer<'info>,
    pub slip: OneOf<Slip<'info>>,
}

fn main() {}
