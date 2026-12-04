//! Isolated typed-account bind comparison for static address disjointness.

use super::{Config, ID};
use hopper::prelude::*;

#[cfg(not(feature = "fixed-alias-checks"))]
const FIRST: Address = ::hopper::address!("8hkhKL6AQzrpuKWrj4BkAnyxq6ywnFGUhWyoeL7JAymb");
#[cfg(not(feature = "fixed-alias-checks"))]
const SECOND: Address = ::hopper::address!("8mfzTdZB1JA43QmNAMWfTfkj5GC9TJxJFveThi9tvK6J");

#[cfg(not(feature = "fixed-alias-checks"))]
#[derive(Accounts)]
pub struct General<'info> {
    #[account(mut, address = FIRST)]
    pub first: Account<'info, Config>,
    #[account(mut, address = SECOND)]
    pub second: Option<Account<'info, Config>>,
}

#[cfg(feature = "fixed-alias-checks")]
#[derive(Accounts)]
pub struct Specialized<'info> {
    #[account(mut, address = ::hopper::address!("8hkhKL6AQzrpuKWrj4BkAnyxq6ywnFGUhWyoeL7JAymb"))]
    pub first: Account<'info, Config>,
    #[account(mut, address = ::hopper::address!("8mfzTdZB1JA43QmNAMWfTfkj5GC9TJxJFveThi9tvK6J"))]
    pub second: Option<Account<'info, Config>>,
}

pub fn process_instruction<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    data: &'info [u8],
) -> ProgramResult {
    if *program_id != ID {
        return Err(ProgramError::IncorrectProgramId);
    }
    let &[present @ (0 | 1)] = data else {
        return Err(ProgramError::InvalidInstructionData);
    };
    let mut context = Context::new(program_id, accounts, data);
    #[cfg(not(feature = "fixed-alias-checks"))]
    let bound = General::bind(&mut context)?;
    #[cfg(feature = "fixed-alias-checks")]
    let bound = Specialized::bind(&mut context)?;

    if bound.accounts.second.is_some() != (present == 1) {
        return Err(ProgramError::InvalidAccountData);
    }
    Ok(())
}
