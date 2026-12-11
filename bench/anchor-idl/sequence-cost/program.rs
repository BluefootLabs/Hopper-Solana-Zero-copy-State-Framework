#![cfg_attr(target_os = "solana", no_std)]

use hopper::prelude::*;

hopper::nostd_runtime!();
hopper::declare_program!(interface, "idl.json", decode { survey, choose });

#[derive(Accounts)]
pub struct Survey<'info> {
    pub authority: Signer<'info>,
}

#[program(profile = "tiny")]
mod survey_program {
    use super::*;

    #[instruction(0, parse_tail = interface::inputs::Survey::parse)]
    pub fn survey(_ctx: Ctx<Survey>, args: interface::inputs::Survey) -> ProgramResult {
        if args.rows.len() != 1 || !args.approved {
            return Err(ProgramError::InvalidInstructionData);
        }
        if args.index != u16::MAX {
            let row = args
                .rows
                .iter()
                .next()
                .ok_or(ProgramError::InvalidInstructionData)?;
            if row.iter().nth(usize::from(args.index)) != Some(u64::from(args.index)) {
                return Err(ProgramError::InvalidInstructionData);
            }
        }
        hopper::substrate::log::log("survey checked");
        Ok(())
    }

    #[instruction(1, parse_tail = interface::inputs::Choose::parse)]
    pub fn choose(_ctx: Ctx<Survey>, args: interface::inputs::Choose) -> ProgramResult {
        let mut votes = args.votes.iter();
        let mut index = usize::from(args.index);
        if args.consume_first {
            votes.next().ok_or(ProgramError::InvalidInstructionData)?;
            index = index
                .checked_sub(1)
                .ok_or(ProgramError::InvalidInstructionData)?;
        }
        if !matches!(votes.nth(index), Some(interface::views::Vote::Yes)) {
            return Err(ProgramError::InvalidInstructionData);
        }
        hopper::substrate::log::log("survey checked");
        Ok(())
    }
}
