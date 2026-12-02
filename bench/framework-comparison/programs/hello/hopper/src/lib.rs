//! Hello with the Hopper framework: a context, a signer, one log line.
//!
//! This is the smallest program a Hopper author writes day to day. The
//! context declares one `Signer`, so the signature is checked before the
//! handler runs, and `#[program]` generates the entrypoint and dispatch.
//! Instruction data is the one discriminator byte `00`.
#![cfg_attr(target_os = "solana", no_std)]

use hopper::prelude::*;

hopper::nostd_runtime!();

#[derive(Accounts)]
pub struct Hello<'info> {
    pub authority: Signer<'info>,
}

// The count-exact profile reads the discriminator first and walks exactly
// the accounts the matched instruction declares.
#[program(profile = "tiny")]
mod hello_program {
    use super::*;

    #[instruction(0)]
    pub fn hello(_ctx: Ctx<Hello>) -> ProgramResult {
        hopper::substrate::log::log("Hello, Solana!");
        Ok(())
    }
}
