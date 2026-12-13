#![no_std]
use pinocchio::{
    cpi::invoke,
    error::ProgramError,
    instruction::{InstructionAccount, InstructionView},
    AccountView, Address, ProgramResult,
};

pinocchio::program_entrypoint!(process);
pinocchio::no_allocator!();
pinocchio::nostd_panic_handler!();

const MARINADE: Address = Address::from_str_const("MarBmsSgKXdrN1egZf5sqe1TMai9K1rChYNDJgjq7aD");
const PAUSE: [u8; 8] = [211, 22, 221, 251, 74, 121, 193, 47];
const RESUME: [u8; 8] = [1, 166, 51, 170, 127, 32, 141, 206];

fn process(_: &Address, accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    let [state, authority, program] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if program.address() != &MARINADE {
        return Err(ProgramError::IncorrectProgramId);
    }
    if data != PAUSE && data != RESUME {
        return Err(ProgramError::InvalidInstructionData);
    }
    invoke(
        &InstructionView {
            program_id: &MARINADE,
            accounts: &[
                InstructionAccount::writable(state.address()),
                InstructionAccount::readonly_signer(authority.address()),
            ],
            data,
        },
        &[&*state, &*authority],
    )
}
