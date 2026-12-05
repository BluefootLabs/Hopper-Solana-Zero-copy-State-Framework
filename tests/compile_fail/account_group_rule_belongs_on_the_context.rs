//! A field of an account group says what an account that already exists
//! has to be. Creating one belongs on a field of the context, and the
//! build names the rules a group field does take.

use hopper::prelude::*;

#[derive(Clone, Copy)]
#[repr(C)]
#[account(discriminator = 1, version = 1)]
pub struct Book {
    pub owed: WireU64,
}

#[derive(AccountGroup)]
pub struct Title<'info> {
    #[account(init, payer = author)]
    pub book: StateMut<'info, Book>,
    #[account(mut)]
    pub author: Signer<'info>,
}

fn main() {}
