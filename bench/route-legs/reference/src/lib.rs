//! The route-leg router on Pinocchio.
//!
//! Same accounts, same data and same called program as the Hopper router in
//! `../router`: the called program first, then every leg's accounts, and
//! `legs | width len bytes.. | ..` as data. Each leg is relayed with the
//! privileges its accounts hold in the transaction.
//!
//! The default build is the tightest relay Pinocchio's safe call allows:
//! one meta per account in an uninitialized array, the accounts passed as
//! the slice they arrived in, the bytes borrowed. The `fixed-arrays`
//! feature builds the leg the way many hand-written routers do: 48-entry
//! meta and account arrays filled to the end, and the bytes copied into a
//! zeroed 512-byte buffer.
#![no_std]

use pinocchio::account::AccountView;
use pinocchio::address::Address;
use pinocchio::error::ProgramError;
use pinocchio::error::ProgramResult;
use pinocchio::instruction::InstructionAccount;
use pinocchio::instruction::InstructionView;

pinocchio::program_entrypoint!(process_instruction);
pinocchio::no_allocator!();
pinocchio::nostd_panic_handler!();

fn process_instruction(
    _program_id: &Address,
    accounts: &mut [AccountView],
    data: &[u8],
) -> ProgramResult {
    let (called, mut accounts) = accounts
        .split_first()
        .ok_or(ProgramError::NotEnoughAccountKeys)?;
    let (&legs, mut data) = data
        .split_first()
        .ok_or(ProgramError::InvalidInstructionData)?;
    let mut leg = 0;
    while leg < legs {
        let [width, len, rest @ ..] = data else {
            return Err(ProgramError::InvalidInstructionData);
        };
        let (bytes, rest) = rest
            .split_at_checked(*len as usize)
            .ok_or(ProgramError::InvalidInstructionData)?;
        let (run, after) = accounts
            .split_at_checked(*width as usize)
            .ok_or(ProgramError::NotEnoughAccountKeys)?;
        relay(called, run, bytes)?;
        data = rest;
        accounts = after;
        leg += 1;
    }
    Ok(())
}

#[cfg(not(feature = "fixed-arrays"))]
#[inline(never)]
fn relay(called: &AccountView, run: &[AccountView], bytes: &[u8]) -> ProgramResult {
    use core::mem::MaybeUninit;

    const MAX_LEG_ACCOUNTS: usize = 32;
    if run.len() > MAX_LEG_ACCOUNTS {
        return Err(ProgramError::InvalidArgument);
    }
    let mut metas = [const { MaybeUninit::<InstructionAccount>::uninit() }; MAX_LEG_ACCOUNTS];
    for (slot, account) in metas.iter_mut().zip(run) {
        slot.write(InstructionAccount::new(
            account.address(),
            account.is_writable(),
            account.is_signer(),
        ));
    }
    // SAFETY: the loop wrote the first `run.len()` slots, which is at most
    // the array length.
    let metas = unsafe {
        core::slice::from_raw_parts(metas.as_ptr() as *const InstructionAccount, run.len())
    };
    let instruction = InstructionView {
        program_id: called.address(),
        accounts: metas,
        data: bytes,
    };
    pinocchio::cpi::invoke_with_bounds::<MAX_LEG_ACCOUNTS, _>(&instruction, run)
}

#[cfg(feature = "fixed-arrays")]
#[inline(never)]
fn relay(called: &AccountView, run: &[AccountView], bytes: &[u8]) -> ProgramResult {
    const SLOTS: usize = 48;
    const BYTES: usize = 512;
    let count = run.len();
    if count > SLOTS || bytes.len() > BYTES {
        return Err(ProgramError::InvalidArgument);
    }
    let mut buffer = [0u8; BYTES];
    buffer[..bytes.len()].copy_from_slice(bytes);
    let metas: [InstructionAccount; SLOTS] = core::array::from_fn(|slot| {
        if slot < count {
            let account = &run[slot];
            InstructionAccount::new(
                account.address(),
                account.is_writable(),
                account.is_signer(),
            )
        } else {
            InstructionAccount::new(called.address(), false, false)
        }
    });
    let views: [&AccountView; SLOTS] =
        core::array::from_fn(|slot| if slot < count { &run[slot] } else { called });
    let instruction = InstructionView {
        program_id: called.address(),
        accounts: &metas[..count],
        data: &buffer[..bytes.len()],
    };
    submit(&instruction, &views[..count])
}

// A frame of its own: the call's account records and the arrays above do
// not fit one 4 KiB frame together.
#[cfg(feature = "fixed-arrays")]
#[inline(never)]
fn submit(instruction: &InstructionView, views: &[&AccountView]) -> ProgramResult {
    pinocchio::cpi::invoke_with_bounds::<48, _>(instruction, views)
}
