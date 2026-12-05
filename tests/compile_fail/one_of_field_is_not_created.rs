//! Which variant a `OneOf` field binds as is decided when the context
//! binds. An account that is still to be created is none of them, so `init`
//! cannot be declared on the field: the handler creates the account in the
//! variant that finds the slot empty.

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
pub struct Open<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,

    #[account(init, payer = payer, space = 24)]
    pub slip: OneOf<Slip<'info>>,

    pub system_program: Program<'info, System>,
}

fn main() {}
