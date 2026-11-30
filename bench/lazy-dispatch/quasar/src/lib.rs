#![no_std]

use quasar_lang::prelude::*;

declare_id!("DCF5KBmtQ9ryDC7mQezKLwuJHem6coVUCmKkw37M9J4A");

#[derive(Accounts)]
pub struct Dispatch {
    pub authority: Signer,
}

#[program]
mod quasar_dispatch_bench {
    use super::*;

    #[instruction(discriminator = 7)]
    pub fn dispatch(ctx: Ctx<Dispatch>) -> Result<(), ProgramError> {
        if !ctx.data.is_empty() {
            return Err(ProgramError::InvalidInstructionData);
        }
        log!("lazy dispatch");
        Ok(())
    }
}
