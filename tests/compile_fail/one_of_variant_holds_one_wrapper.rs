//! A `OneOf` variant is one account wrapper, the type a field of that kind
//! would have. Anything else is refused with the shape to write.

use hopper::prelude::*;

#[derive(OneOf)]
pub enum Approver<'info> {
    Wallet(Signer<'info>),
    Nobody,
}

fn main() {}
