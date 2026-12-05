//! A group's keys mark an account writable from what its field declares.
//! A field that holds its account for writing therefore has to be declared
//! `mut`, and the build says so with the group's and the field's name.

use hopper::prelude::*;

#[derive(Clone, Copy)]
#[repr(C)]
#[account(discriminator = 1, version = 1)]
pub struct Book {
    pub owed: WireU64,
}

#[derive(AccountGroup)]
pub struct Title<'info> {
    pub book: StateMut<'info, Book>,
    #[account(mut)]
    pub author: UncheckedAccount<'info>,
}

fn main() {}
