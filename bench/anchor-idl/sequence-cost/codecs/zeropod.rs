#![cfg_attr(target_os = "solana", no_std)]
use hopper::prelude::*;
hopper::nostd_runtime!();
#[derive(Accounts)]
pub struct Survey<'info> {
    pub authority: Signer<'info>,
}

extern crate alloc;
use alloc::vec::Vec;
use zeropod::{Layout, ZeroPod};
#[derive(ZeroPod)]
pub enum Vote {
    No,
    Yes,
    Weighted(u64),
}
#[derive(ZeroPod)]
pub struct Choices {
    pub index: u16,
    pub consume_first: bool,
    pub votes: Vec<Vote>,
}

#[program(profile = "tiny")]
mod survey_program {
    use super::*;
    #[instruction(1)]
    pub fn choose(_ctx: Ctx<Survey>, bytes: &[u8]) -> ProgramResult {
        let args = Choices::view(bytes).map_err(|_| ProgramError::InvalidAccountData)?;
        let index = usize::from(args.index());
        let vote = if args.consume_first() {
            let mut cursor = args.votes().iter();
            cursor.next().ok_or(ProgramError::InvalidInstructionData)?;
            cursor.nth(
                index
                    .checked_sub(1)
                    .ok_or(ProgramError::InvalidInstructionData)?,
            )
        } else {
            args.votes().get(index)
        };
        let yes = matches!(vote, Some(VoteRef::Yes));

        if !yes {
            return Err(ProgramError::InvalidInstructionData);
        }
        hopper::substrate::log::log("survey checked");
        Ok(())
    }
}
