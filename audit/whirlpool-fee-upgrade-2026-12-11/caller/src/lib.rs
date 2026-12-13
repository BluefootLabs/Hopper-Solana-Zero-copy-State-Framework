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

const WHIRLPOOL: Address = Address::from_str_const("whirLbMiicVdio4qvUfM5KAg6Ct8VwpYzGff3uctyCc");

fn process(_: &Address, accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    let [config, pool, authority, program] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if program.address() != &WHIRLPOOL {
        return Err(ProgramError::IncorrectProgramId);
    }
    if data.len() != 10 || !data.starts_with(&[53, 243, 137, 65, 8, 140, 158, 6]) {
        return Err(ProgramError::InvalidInstructionData);
    }
    let metas = [
        InstructionAccount::readonly(config.address()),
        InstructionAccount::writable(pool.address()),
        InstructionAccount::readonly_signer(authority.address()),
    ];
    invoke(
        &InstructionView {
            program_id: &WHIRLPOOL,
            accounts: &metas,
            data,
        },
        &[&*config, &*pool, &*authority],
    )
}
