//! A group field can be a `OneOf`. The group's keys mark the account
//! writable from what the field declares, before any variant is known, so
//! a choice with a variant that writes needs the field declared `mut`.

use hopper::prelude::*;

#[derive(Clone, Copy)]
#[repr(C)]
#[account(discriminator = 1, version = 1)]
pub struct Book {
    pub owed: WireU64,
}

#[derive(OneOf)]
pub enum Payee<'info> {
    Listed(StateMut<'info, Book>),
    Wallet(SystemAccount<'info>),
}

#[derive(AccountGroup)]
pub struct Title<'info> {
    pub payee: OneOf<Payee<'info>>,
    #[account(mut)]
    pub author: UncheckedAccount<'info>,
}

fn main() {}
