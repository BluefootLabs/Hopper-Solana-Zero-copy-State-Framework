//! A `Rest` takes every account after the context's own. A handler whose
//! context has one has no remaining accounts left to declare.

use hopper::prelude::*;

#[derive(AccountGroup)]
pub struct Title<'info> {
    #[account(mut)]
    pub author: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct Run<'info> {
    pub publisher: Signer<'info>,
    pub titles: Rest<Title<'info>, 6>,
}

#[program(entrypoint = false)]
mod press {
    use super::*;

    #[instruction(0)]
    #[remaining_accounts(max = 2)]
    pub fn pay(ctx: Ctx<Run>) -> ProgramResult {
        let _ = ctx.accounts.titles.len();
        Ok(())
    }
}

fn main() {}
