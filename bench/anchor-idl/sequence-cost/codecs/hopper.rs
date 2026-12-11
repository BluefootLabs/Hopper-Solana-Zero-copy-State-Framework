#![cfg_attr(target_os = "solana", no_std)]
use hopper::prelude::*;
hopper::nostd_runtime!();
#[derive(Accounts)]
pub struct Survey<'info> {
    pub authority: Signer<'info>,
}
hopper::declare_program!(interface, "idl.json", decode { choose });
#[program(profile = "tiny")]
mod survey_program {
    use super::*;
    #[instruction(1)]
    pub fn choose(_ctx: Ctx<Survey>, bytes: &[u8]) -> ProgramResult {
        let args = interface::inputs::Choose::parse(bytes)?;
        let mut cursor = args.votes.iter();
        let mut index = usize::from(args.index);
        if args.consume_first {
            cursor.next().ok_or(ProgramError::InvalidInstructionData)?;
            index = index
                .checked_sub(1)
                .ok_or(ProgramError::InvalidInstructionData)?;
        }
        let yes = matches!(cursor.nth(index), Some(interface::views::Vote::Yes));

        if !yes {
            return Err(ProgramError::InvalidInstructionData);
        }
        hopper::substrate::log::log("survey checked");
        Ok(())
    }
}
