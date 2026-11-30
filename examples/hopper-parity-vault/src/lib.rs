//! # Hopper Parity Vault
//!
//! Minimal vault used for fair cross-framework comparison against Quasar's
//! `vault` example and Quasar's `pinocchio-vault` example.

#![cfg_attr(target_os = "solana", no_std)]
#![allow(dead_code)]

use hopper::prelude::*;
use hopper::systems::*;

#[cfg(target_os = "solana")]
mod __hopper_sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

#[cfg(target_os = "solana")]
fast_entrypoint!(process_instruction, 3);

fn process_instruction(
    program_id: &Address,
    accounts: &[AccountView],
    instruction_data: &[u8],
) -> ProgramResult {
    let (tag, data) = instruction_data
        .split_first()
        .ok_or(ProgramError::InvalidInstructionData)?;

    match tag {
        0 => {
            let [user, vault, system, ..] = accounts else {
                return Err(ProgramError::NotEnoughAccountKeys);
            };
            validate_authority(user)?;
            let amount = parse_amount(data)?;
            validate_writable(vault)?;
            if !hopper::hopper_runtime::address::address_eq(system.address(), &SYSTEM_PROGRAM_ID) {
                return Err(ProgramError::IncorrectProgramId);
            }
            verify_vault_pda(user, vault, program_id)?;
            hopper::system::Transfer {
                from: user,
                to: vault,
                lamports: amount,
            }
            .invoke()
        }
        1 => {
            let [user, vault, ..] = accounts else {
                return Err(ProgramError::NotEnoughAccountKeys);
            };
            validate_authority(user)?;
            let amount = parse_amount(data)?;
            vault.check_owned_by(program_id)?;
            validate_writable(vault)?;
            verify_vault_pda(user, vault, program_id)?;
            let debited = vault
                .lamports()
                .checked_sub(amount)
                .ok_or(ProgramError::InsufficientFunds)?;
            vault.set_lamports(debited)?;
            user.set_lamports(
                user.lamports()
                    .checked_add(amount)
                    .ok_or(ProgramError::ArithmeticOverflow)?,
            )
        }
        #[cfg(not(feature = "transfers-only"))]
        2 => {
            let [user, vault, ..] = accounts else {
                return Err(ProgramError::NotEnoughAccountKeys);
            };
            validate_authority(user)?;
            validate_writable(vault)?;
            verify_vault_pda(user, vault, program_id)
        }
        #[cfg(not(feature = "transfers-only"))]
        3 => {
            let [user, vault, ..] = accounts else {
                return Err(ProgramError::NotEnoughAccountKeys);
            };
            validate_authority(user)?;
            verify_vault_pda(user, vault, program_id)?;
            increment(user, vault)
        }
        _ => Err(ProgramError::InvalidInstructionData),
    }
}

// All vault instructions share the same seed recipe; emit the verifier once.
#[inline(never)]
fn verify_vault_pda(
    user: &AccountView,
    vault: &AccountView,
    program_id: &Address,
) -> ProgramResult {
    find_and_verify_pda(vault, &[b"vault", user.address().as_ref()], program_id)?;
    Ok(())
}

#[inline(always)]
fn parse_amount(data: &[u8]) -> Result<u64, ProgramError> {
    data.first_chunk::<8>()
        .copied()
        .map(u64::from_le_bytes)
        .ok_or(ProgramError::InvalidInstructionData)
}

#[inline(always)]
fn validate_authority(user: &AccountView) -> ProgramResult {
    if !user.is_signer() {
        return Err(ProgramError::MissingRequiredSignature);
    }
    if !user.is_writable() {
        return Err(ProgramError::Immutable);
    }
    Ok(())
}

#[inline(always)]
fn validate_writable(account: &AccountView) -> ProgramResult {
    if !account.is_writable() {
        return Err(ProgramError::Immutable);
    }
    Ok(())
}

fn increment(user: &AccountView, vault: &AccountView) -> ProgramResult {
    vault.with_field_bytes(0, |authority| {
        if !hopper::hopper_runtime::address::address_eq(&Address::new(*authority), user.address()) {
            return Err(ProgramError::InvalidAccountData);
        }
        Ok(())
    })?;

    vault.with_field_bytes_mut(32, |counter| {
        let next = u64::from_le_bytes(*counter)
            .checked_add(1)
            .ok_or(ProgramError::ArithmeticOverflow)?;
        *counter = next.to_le_bytes();
        Ok(())
    })
}
