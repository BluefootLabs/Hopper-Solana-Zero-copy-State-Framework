#![cfg_attr(target_os = "solana", no_std)]
use hopper_native::instruction::{InstructionAccount, InstructionView};
use hopper_native::{AccountView, Address, ProgramError, ProgramResult};
#[cfg(target_os = "solana")]
hopper_native::program_entrypoint!(process_instruction, 2);
#[cfg(target_os = "solana")]
hopper_native::no_allocator!();
#[cfg(target_os = "solana")]
hopper_native::nostd_panic_handler!();

pub fn process_instruction(_: &Address, accounts: &[AccountView], data: &[u8]) -> ProgramResult {
    match (data, accounts) {
        ([0], []) => {
            hopper_native::cpi::set_return_data(&42u64.to_le_bytes());
            Ok(())
        }
        ([1], []) => {
            hopper_native::cpi::set_return_data(&[42]);
            Ok(())
        }
        ([2], []) => Ok(()),
        ([3], [target]) => hopper_native::cpi::invoke::<1>(
            &InstructionView {
                program_id: target.address(),
                accounts: &[],
                data: &[0],
            },
            &[target],
        ),
        ([tag @ 4..=6], [target]) => {
            let callee_tag = [tag - 4];
            hopper_native::return_data::invoke_and_read::<u64, 1>(
                &InstructionView {
                    program_id: target.address(),
                    accounts: &[],
                    data: &callee_tag,
                },
                &[target],
                &[],
            )
            .map(|_| ())
        }
        ([7], [target, nested]) => {
            let metas = [InstructionAccount::readonly(nested.address())];
            hopper_native::return_data::invoke_and_read::<u64, 1>(
                &InstructionView {
                    program_id: target.address(),
                    accounts: &metas,
                    data: &[3],
                },
                &[nested],
                &[],
            )
            .map(|_| ())
        }
        ([8], []) => Ok(hopper_runtime::return_data::try_set_return_pod(
            &42u64.to_le_bytes(),
        )?),
        ([9], []) => {
            hopper_native::cpi::set_return_data(&[42, 0, 0, 0, 0, 0, 0, 0, 1]);
            Ok(())
        }
        ([10], []) => {
            hopper_native::cpi::set_return_data(&[2, 42]);
            Ok(())
        }
        // Same external outcomes as the prefix reader, plus trailing-byte
        // and malformed tagged-value cases. Consume the returned value.
        ([tag @ 11..=15], [target]) => {
            let callee_tag = match tag {
                11 => 8,
                12 => 1,
                13 => 2,
                14 => 9,
                _ => 10,
            };
            hopper_native::cpi::invoke::<1>(
                &InstructionView {
                    program_id: target.address(),
                    accounts: &[],
                    data: &[callee_tag],
                },
                &[target],
            )?;
            let expected = hopper_runtime::Address::new_from_array(target.address().to_bytes());
            if *tag == 15 {
                hopper_runtime::return_data::read_return_exact::<
                    hopper_runtime::option_byte::OptionByte<u8>,
                >(&expected)?;
            } else {
                let amount = hopper_runtime::return_data::read_return_exact::<[u8; 8]>(&expected)?;
                if u64::from_le_bytes(amount) != 42 {
                    return Err(ProgramError::InvalidAccountData);
                }
            }
            Ok(())
        }
        ([16], [target, nested]) => {
            let metas = [InstructionAccount::readonly(nested.address())];
            hopper_native::cpi::invoke::<1>(
                &InstructionView {
                    program_id: target.address(),
                    accounts: &metas,
                    data: &[3],
                },
                &[nested],
            )?;
            let expected = hopper_runtime::Address::new_from_array(target.address().to_bytes());
            hopper_runtime::return_data::read_return_exact::<[u8; 8]>(&expected)?;
            Ok(())
        }
        _ => Err(ProgramError::InvalidInstructionData),
    }
}
