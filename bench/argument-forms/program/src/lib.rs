//! A beacon: one account per keeper, with a name and an optional interval.
//!
//! The fixture measures two argument forms against the code a program
//! would otherwise write by hand for the same bytes.
//!
//! - `name` takes `&str` and `name_bounded` takes `BoundedStr<'_, 30>`.
//!   Both borrow the text from the instruction data. `name_by_hand` takes
//!   the rest of the data as `&[u8]`, reads the two-byte length itself and
//!   checks the text.
//! - `interval` takes `Option<u64>`. `interval_by_hand` takes the tag byte
//!   and the number as two arguments and applies the same rule: the tag is
//!   0 or 1, and an absent value's bytes are zero.
//!
//! Each pair writes the same bytes to the same account, so the difference
//! in compute units is the difference in decoding.
//!
//! Instruction data: `[0]` raises the beacon. `[1, len, len, text..]`,
//! `[2, ..]` and `[3, ..]` name it. `[4, tag, number]` and `[5, tag,
//! number]` set or clear the interval. Lengths are two little-endian bytes
//! and numbers eight.
#![cfg_attr(target_os = "solana", no_std)]

use hopper::prelude::*;

hopper::nostd_runtime!();

pub const BEACON: &[u8] = b"beacon";

/// The longest name a beacon keeps, in bytes.
pub const NAME_MAX: usize = 30;

#[account(seeds = [BEACON, keeper: Address])]
pub struct Beacon {
    pub every: u64,
    pub timed: u8,
    pub name_len: u8,
    pub name: [u8; NAME_MAX],
}

#[derive(Accounts)]
pub struct Raise<'info> {
    #[account(mut)]
    pub keeper: Signer<'info>,

    #[account(init, payer = keeper, seeds = [BEACON, keeper], bump)]
    pub beacon: StateMut<'info, Beacon>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Tune<'info> {
    pub keeper: Signer<'info>,

    #[account(seeds = [BEACON, keeper])]
    pub beacon: StateMut<'info, Beacon>,
}

// What the client generators read: `name` is a `string` and `interval` a
// `bigint | null` in the TypeScript this produces.
hopper::program_manifest! {
    program = beacon_program,
    layouts = [Beacon],
}

fn engrave(beacon: &mut Beacon, name: &str) -> ProgramResult {
    let text = name.as_bytes();
    require!(text.len() <= NAME_MAX, ProgramError::InvalidInstructionData);
    beacon.name = [0u8; NAME_MAX];
    beacon.name[..text.len()].copy_from_slice(text);
    beacon.name_len = text.len() as u8;
    Ok(())
}

fn pace(beacon: &mut Beacon, every: Option<u64>) {
    beacon.timed = every.is_some() as u8;
    beacon.every.set(every.unwrap_or(0));
}

#[program(profile = "tiny")]
pub mod beacon_program {
    use super::*;

    #[instruction(0)]
    pub fn raise(_ctx: Ctx<Raise>) -> ProgramResult {
        Ok(())
    }

    #[instruction(1)]
    pub fn name(ctx: Ctx<Tune>, name: &str) -> ProgramResult {
        engrave(&mut ctx.accounts.beacon, name)
    }

    #[instruction(2)]
    pub fn name_bounded(ctx: Ctx<Tune>, name: BoundedStr<'_, NAME_MAX>) -> ProgramResult {
        engrave(&mut ctx.accounts.beacon, name.as_str())
    }

    #[instruction(3)]
    pub fn name_by_hand(ctx: Ctx<Tune>, rest: &[u8]) -> ProgramResult {
        let (len, text) = rest
            .split_first_chunk::<2>()
            .ok_or(ProgramError::InvalidInstructionData)?;
        require!(
            u16::from_le_bytes(*len) as usize == text.len(),
            ProgramError::InvalidInstructionData
        );
        let name = core::str::from_utf8(text).map_err(|_| ProgramError::InvalidInstructionData)?;
        engrave(&mut ctx.accounts.beacon, name)
    }

    #[instruction(4)]
    pub fn interval(ctx: Ctx<Tune>, every: Option<u64>) -> ProgramResult {
        pace(&mut ctx.accounts.beacon, every);
        Ok(())
    }

    #[instruction(5)]
    pub fn interval_by_hand(ctx: Ctx<Tune>, tag: u8, every: u64) -> ProgramResult {
        let every = match tag {
            0 if every == 0 => None,
            1 => Some(every),
            _ => return Err(ProgramError::InvalidInstructionData),
        };
        pace(&mut ctx.accounts.beacon, every);
        Ok(())
    }
}
