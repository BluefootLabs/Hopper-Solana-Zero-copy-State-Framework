//! `#[account(init)]` without `space = ...` allocates the layout's one fixed
//! size. A layout that ends in a tail has no such size, so leaving `space`
//! off must be rejected.

use hopper::prelude::*;
use hopper::{context, state};

#[state(disc = 1, version = 1, raw_tail = true)]
#[derive(Copy, Clone)]
#[repr(C)]
pub struct Notes {
    pub count: WireU64,
}

#[context]
pub struct InitNotes<'info> {
    #[signer]
    pub payer: AccountView<'info>,

    #[account(init, payer = payer)]
    pub notes: Notes,

    pub system_program: AccountView<'info>,
}

fn main() {}
