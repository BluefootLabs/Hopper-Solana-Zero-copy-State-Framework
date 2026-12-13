//! Pinocchio hello with the same public instruction contract as Hopper's
//! tiny-profile hello. The original upstream fixture is measured separately.
#![no_std]

use pinocchio::account::AccountView;
use pinocchio::address::Address;
use pinocchio::error::{ProgramError, ProgramResult};

// The second slot distinguishes an exact match from every overlong list,
// including lists longer than the number of views the entrypoint materializes.
pinocchio::program_entrypoint!(process_instruction, 2);
pinocchio::no_allocator!();
pinocchio::nostd_panic_handler!();

fn process_instruction(
    _program_id: &Address,
    accounts: &mut [AccountView],
    data: &[u8],
) -> ProgramResult {
    if data.first() != Some(&0) {
        return Err(ProgramError::InvalidInstructionData);
    }
    let authority = match accounts {
        [authority] => authority,
        [] => return Err(ProgramError::NotEnoughAccountKeys),
        _ => return Err(ProgramError::Custom(0xB001)),
    };
    if !authority.is_signer() {
        return Err(ProgramError::MissingRequiredSignature);
    }
    solana_program_log::log("Hello, Solana!");
    Ok(())
}
