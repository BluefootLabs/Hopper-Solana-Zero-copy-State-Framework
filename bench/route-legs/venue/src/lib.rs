//! The program every route leg calls: a tally.
//!
//! The first account holds one `u64`. The instruction data is an amount,
//! eight little-endian bytes, and the program adds it to the tally. Every
//! other account in the list is ignored, so a leg can be made as wide as the
//! measurement needs without changing what the called program does.
//!
//! A ninth byte, when present, names an account that must have signed. It is
//! how a test sees that a signature reached this program through a relay.
#![cfg_attr(target_os = "solana", no_std)]

use hopper::prelude::*;

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
    #[cfg(not(feature = "wide-scratch"))]
    hopper::program_entrypoint!(super::process_instruction, 32);
    #[cfg(feature = "wide-scratch")]
    hopper::program_entrypoint!(super::process_instruction, 128);
}

pub fn process_instruction(
    _program: &Address,
    accounts: &[AccountView<'_>],
    data: &[u8],
) -> ProgramResult {
    let tally = accounts.first().ok_or(ProgramError::NotEnoughAccountKeys)?;
    #[cfg(feature = "check-alias")]
    let tally = {
        let alias = accounts.get(2).ok_or(ProgramError::NotEnoughAccountKeys)?;
        if alias.address() != tally.address() || !alias.is_writable() {
            return Err(ProgramError::InvalidAccountData);
        }
        let held = tally.try_borrow()?;
        if alias.check_borrow_mut().is_ok() {
            return Err(ProgramError::InvalidAccountData);
        }
        drop(held);
        alias
    };
    let (amount, signer) = match data {
        [amount @ .., signer] if data.len() == 9 => (amount, Some(*signer)),
        amount => (amount, None),
    };
    let amount: [u8; 8] = amount
        .try_into()
        .map_err(|_| ProgramError::InvalidInstructionData)?;
    if let Some(signer) = signer {
        let signer = accounts
            .get(signer as usize)
            .ok_or(ProgramError::NotEnoughAccountKeys)?;
        if !signer.is_signer() {
            return Err(ProgramError::MissingRequiredSignature);
        }
    }
    let mut bytes = tally.try_borrow_mut()?;
    let total = bytes
        .first_chunk_mut::<8>()
        .ok_or(ProgramError::AccountDataTooSmall)?;
    *total = u64::from_le_bytes(*total)
        .checked_add(u64::from_le_bytes(amount))
        .ok_or(ProgramError::ArithmeticOverflow)?
        .to_le_bytes();
    #[cfg(feature = "grow-on-call")]
    {
        // Grow after releasing the guard. The next CPI must describe
        // the new account length, rather than the first call's length.
        drop(bytes);
        tally.append_data(&amount)?;
    }
    Ok(())
}
