//! Account groups are bound from the accounts after the context's own, so
//! they are a context's last fields. A field declared after them would have
//! no fixed place.

use hopper::prelude::*;

#[derive(AccountGroup)]
pub struct Title<'info> {
    #[account(mut)]
    pub author: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct Run<'info> {
    pub titles: [Title<'info>; 3],
    pub publisher: Signer<'info>,
}

fn main() {}
