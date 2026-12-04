//! Compiled fixture: a program that calls the gate fixture through the
//! interface `declare_program!` reads from an Anchor IDL. Every handler
//! hands the call's result on as its own return value, so a test reads what
//! the call produced.
#![cfg_attr(target_os = "solana", no_std)]
#![cfg_attr(not(target_os = "solana"), allow(dead_code))]

use hopper::prelude::*;

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

// The gate's Anchor IDL. It names the address the gate is deployed at.
hopper::declare_program!(gate, "idl/gate.json");

/// The longest label this program forwards.
pub const MAX_LABEL: usize = 32;

#[derive(Accounts)]
pub struct Through<'info> {
    pub lane: UncheckedAccount<'info>,
    pub gate_program: Program<'info, gate::Id>,
}

#[program]
mod caller {
    use super::*;

    /// Arguments of fixed size: the generated call writes them after the
    /// discriminator and reads back the `u64` the IDL says is returned.
    #[instruction(0)]
    pub fn price(ctx: Ctx<Through>, amount: u64, floor: u64) -> Result<u64, ProgramError> {
        gate::cpi::QuotePrice {
            lane: ctx.accounts.lane.as_account(),
            amount,
            floor,
        }
        .invoke()
    }

    /// A string has no fixed size, so this program encodes the data: the
    /// discriminator, then the length and the bytes, as Borsh writes a
    /// string. The call takes the accounts and that data.
    #[instruction(1)]
    pub fn label(ctx: Ctx<Through>, text: &[u8]) -> Result<u64, ProgramError> {
        if text.len() > MAX_LABEL {
            return Err(ProgramError::InvalidInstructionData);
        }
        let mut data = [0u8; 8 + 4 + MAX_LABEL];
        let end = 12 + text.len();
        data[..8].copy_from_slice(&gate::LABEL_LEN_DISCRIMINATOR);
        data[8..12].copy_from_slice(&(text.len() as u32).to_le_bytes());
        data[12..end].copy_from_slice(text);
        gate::cpi::LabelLen {
            lane: ctx.accounts.lane.as_account(),
        }
        .invoke_with_data(&data[..end])
    }

    /// Data that starts with another instruction's discriminator is refused
    /// before any call is made.
    #[instruction(2)]
    pub fn mislabel(ctx: Ctx<Through>) -> Result<u64, ProgramError> {
        let mut data = [0u8; 12];
        data[..8].copy_from_slice(&gate::QUOTE_PRICE_DISCRIMINATOR);
        gate::cpi::LabelLen {
            lane: ctx.accounts.lane.as_account(),
        }
        .invoke_with_data(&data)
    }
}
