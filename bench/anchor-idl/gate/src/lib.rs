//! Compiled fixture: a toll gate that speaks the wire format of a program
//! written with Anchor.
//!
//! Each instruction starts with the eight bytes Anchor gives an instruction
//! of that name, the first eight of `sha256("global:<name>")`, and its
//! arguments follow as Borsh writes them: integers little-endian, a string
//! as a `u32` length and that many bytes. `idl/gate.json` in the caller
//! fixture next to this one is the Anchor IDL for this interface, and the
//! caller reaches these instructions through it.
#![cfg_attr(target_os = "solana", no_std)]
#![cfg_attr(not(target_os = "solana"), allow(dead_code))]

use hopper::prelude::*;

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

#[derive(Accounts)]
pub struct Read<'info> {
    pub lane: UncheckedAccount<'info>,
}

#[program]
mod gate {
    use super::*;

    /// Three for one, refused below the floor the caller names.
    ///
    /// `sha256("global:quote_price")[..8]`.
    #[instruction(discriminator = [105, 5, 163, 213, 9, 51, 124, 90])]
    pub fn quote_price(ctx: Ctx<Read>, amount: u64, floor: u64) -> Result<u64, ProgramError> {
        let _ = ctx;
        let price = amount
            .checked_mul(3)
            .ok_or(ProgramError::ArithmeticOverflow)?;
        if price < floor {
            return Err(ProgramError::InvalidArgument);
        }
        Ok(price)
    }

    /// The length of a label, which arrives as a Borsh string: four bytes
    /// of length, then the text.
    ///
    /// `sha256("global:label_len")[..8]`.
    #[instruction(discriminator = [94, 205, 127, 76, 201, 53, 1, 142])]
    pub fn label_len(ctx: Ctx<Read>, label: &[u8]) -> Result<u64, ProgramError> {
        let _ = ctx;
        let (len, text) = label
            .split_first_chunk::<4>()
            .ok_or(ProgramError::InvalidInstructionData)?;
        if text.len() != u32::from_le_bytes(*len) as usize || core::str::from_utf8(text).is_err() {
            return Err(ProgramError::InvalidInstructionData);
        }
        Ok(text.len() as u64)
    }
}
