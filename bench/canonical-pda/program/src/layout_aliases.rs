//! Measure the alias comparison two typed roles keep or drop by layout.
//!
//! Both builds bind two writable typed accounts and run the same owner and
//! header checks on each. They differ in one type. With two `Config` roles
//! the header check cannot tell the accounts apart, so the binder compares
//! them. With a `Config` and a `Ledger` no account passes both header
//! checks, and the comparison is not emitted.

use super::ledger::Ledger;
use super::{Config, ID};
use hopper::prelude::*;

// The derive sees the name `Second` in both builds. The decision is made
// from the layout identities the compiler evaluates behind it.
#[cfg(not(feature = "proved-layout-alias-checks"))]
type Second = Config;
#[cfg(feature = "proved-layout-alias-checks")]
type Second = Ledger;

#[cfg(not(feature = "composite-layout-alias-checks"))]
#[derive(Accounts)]
pub struct Pair<'info> {
    #[account(mut)]
    pub first: Account<'info, Config>,
    #[account(mut)]
    pub second: Account<'info, Second>,
}

#[cfg(feature = "composite-layout-alias-checks")]
#[derive(Accounts)]
pub struct Left<'info> {
    #[account(mut)]
    pub state: Account<'info, Config>,
}

#[cfg(feature = "composite-layout-alias-checks")]
#[derive(Accounts)]
pub struct Right<'info> {
    #[account(mut)]
    pub state: Account<'info, Second>,
}

#[cfg(feature = "composite-layout-alias-checks")]
#[derive(Accounts)]
pub struct Pair<'info> {
    #[composite]
    pub left: Left<'info>,
    #[composite]
    pub right: Right<'info>,
}

pub fn process_instruction<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    data: &'info [u8],
) -> ProgramResult {
    if *program_id != ID {
        return Err(ProgramError::IncorrectProgramId);
    }
    if data != [1] {
        return Err(ProgramError::InvalidInstructionData);
    }
    let mut context = Context::new(program_id, accounts, data);
    let _bound = Pair::bind(&mut context)?;
    Ok(())
}
