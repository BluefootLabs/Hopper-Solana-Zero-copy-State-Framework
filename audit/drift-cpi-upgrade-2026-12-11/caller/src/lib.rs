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

const FAUCET: Address = Address::from_str_const("V4v1mQiAdLz4qwckEb45WqHYceYizoib39cDBHSWfaB");
const MINT_TO_USER: [u8; 8] = [0x4b, 0xc2, 0x2c, 0x4d, 0x0a, 0x41, 0xe8, 0x55];

fn process(_: &Address, accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    let [config, mint, recipient, authority, token, faucet] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if faucet.address() != &FAUCET {
        return Err(ProgramError::IncorrectProgramId);
    }
    if data.len() != 16 || !data.starts_with(&MINT_TO_USER) {
        return Err(ProgramError::InvalidInstructionData);
    }
    let metas = [
        InstructionAccount::readonly(config.address()),
        InstructionAccount::writable(mint.address()),
        InstructionAccount::writable(recipient.address()),
        InstructionAccount::readonly(authority.address()),
        InstructionAccount::readonly(token.address()),
    ];
    let ix = InstructionView {
        program_id: &FAUCET,
        accounts: &metas,
        data,
    };
    invoke(&ix, &[&*config, &*mint, &*recipient, &*authority, &*token])
}
