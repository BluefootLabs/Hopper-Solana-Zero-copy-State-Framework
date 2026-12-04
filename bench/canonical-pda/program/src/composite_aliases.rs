//! Measure cross-group alias elimination with identical leaf validators.

use super::{Config, ID};
use hopper::prelude::*;

#[cfg(not(feature = "fixed-alias-checks"))]
const FIRST: Address = ::hopper::address!("8hkhKL6AQzrpuKWrj4BkAnyxq6ywnFGUhWyoeL7JAymb");
#[cfg(not(feature = "fixed-alias-checks"))]
const SECOND: Address = ::hopper::address!("8mfzTdZB1JA43QmNAMWfTfkj5GC9TJxJFveThi9tvK6J");

#[cfg(not(feature = "fixed-alias-checks"))]
#[derive(Accounts)]
pub struct Left<'info> {
    #[account(mut, address = FIRST)]
    pub state: Account<'info, Config>,
}

#[cfg(feature = "fixed-alias-checks")]
#[derive(Accounts)]
pub struct Left<'info> {
    #[account(mut, address = ::hopper::address!("8hkhKL6AQzrpuKWrj4BkAnyxq6ywnFGUhWyoeL7JAymb"))]
    pub state: Account<'info, Config>,
}

#[cfg(not(feature = "fixed-alias-checks"))]
#[derive(Accounts)]
pub struct Right<'info> {
    #[account(mut, address = SECOND)]
    pub state: Account<'info, Config>,
}

#[cfg(feature = "fixed-alias-checks")]
#[derive(Accounts)]
pub struct Right<'info> {
    #[account(mut, address = ::hopper::address!("8mfzTdZB1JA43QmNAMWfTfkj5GC9TJxJFveThi9tvK6J"))]
    pub state: Account<'info, Config>,
}

#[derive(Accounts)]
pub struct CrossGroups<'info> {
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
    let _bound = CrossGroups::bind(&mut context)?;
    Ok(())
}
