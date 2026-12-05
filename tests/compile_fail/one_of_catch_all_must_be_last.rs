//! The variants of a `OneOf` enum are tried in the order written.
//! `UncheckedAccount` admits every account, so a variant after it could
//! never bind. The build refuses the order where the enum is written, with
//! or without a context that uses it, and names the variant to move.

use hopper::prelude::*;

#[derive(Clone, Copy)]
#[repr(C)]
#[account(discriminator = 1, version = 1)]
pub struct Mooring {
    pub nights: WireU64,
}

#[derive(OneOf)]
pub enum Sighting<'info> {
    Other(UncheckedAccount<'info>),
    Moored(State<'info, Mooring>),
}

fn main() {}
