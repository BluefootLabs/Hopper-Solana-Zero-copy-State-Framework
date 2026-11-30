#![no_std]

use hopper_native::{LazyContext, ProgramError, ProgramResult};

hopper_native::no_allocator!();
hopper_native::nostd_panic_handler!();
hopper_native::lazy_entrypoint!(process);

fn process(ctx: &mut LazyContext) -> ProgramResult {
    if ctx.instruction_data() != [7] {
        return Err(ProgramError::InvalidInstructionData);
    }
    ctx.next_signer()?;
    hopper_native::log::log("lazy dispatch");
    Ok(())
}
