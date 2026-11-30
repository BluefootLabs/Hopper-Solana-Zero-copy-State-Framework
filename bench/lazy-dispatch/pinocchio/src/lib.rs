#![no_std]

use pinocchio::{
    entrypoint::{InstructionContext, MaybeAccount},
    error::ProgramError,
    ProgramResult,
};

pinocchio::no_allocator!();
pinocchio::nostd_panic_handler!();
pinocchio::lazy_program_entrypoint!(process);

fn process(mut ctx: InstructionContext) -> ProgramResult {
    if ctx.instruction_data() != [7] {
        return Err(ProgramError::InvalidInstructionData);
    }
    match ctx.next_account()? {
        MaybeAccount::Account(account) if account.is_signer() => {}
        _ => return Err(ProgramError::MissingRequiredSignature),
    }
    let message = b"lazy dispatch";
    // SAFETY: the static message contains exactly this many UTF-8 bytes.
    unsafe { pinocchio::syscalls::sol_log_(message.as_ptr(), message.len() as u64) };
    Ok(())
}
