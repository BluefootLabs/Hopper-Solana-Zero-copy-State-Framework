//! An `InTurn` takes every group the transaction still has, the way a
//! `Rest` does. Nothing can be bound after it, so it is the context's last
//! field, and the build says which field to move.

use hopper::prelude::*;

#[derive(AccountGroup)]
pub struct Title<'info> {
    #[account(mut)]
    pub author: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct Run<'info> {
    pub publisher: Signer<'info>,
    pub titles: InTurn<'info, Title<'info>, 6>,
    pub reprints: [Title<'info>; 2],
}

fn main() {}
