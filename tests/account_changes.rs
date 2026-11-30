use hopper::prelude::*;
use hopper::sysvar::{fold_account_writes, AccountObservation, BalanceChanges};
use hopper_svm::{AccountFixture, HopperSvm, ProcessInstruction};
use std::vec::Vec;

const SUBJECT: Address = Address::new([2; 32]);
const OTHER: Address = Address::new([3; 32]);
const APP: Address = Address::new([4; 32]);
const HISTORY: Address = hopper::address!("Sysvar1nstructions1111111111111111111111111");

#[test]
fn a_signed_observation_binds_every_projected_byte() {
    let record = AccountFixture::with_data(SUBJECT, APP, 1, vec![255]);
    let program: ProcessInstruction = |_, accounts, _| {
        let observation = AccountObservation::new(APP, &[0], |view| {
            hopper_core::account::pod_read::<WireBool>(&view.try_borrow()?)
        });
        let current = hopper_core::account::pod_read::<WireBool>(&[255])?;
        // Both wire values mean true, but only one matches the signed bytes.
        assert_eq!(current, WireBool::TRUE);
        observation.verify(&accounts[0], &current)?;
        assert_eq!(
            observation.verify(&accounts[0], &WireBool::TRUE),
            Err(ProgramError::InvalidArgument)
        );
        Ok(())
    };
    assert_eq!(
        HopperSvm::new()
            .process_instruction(APP, &[], &[record], program)
            .program_result,
        Ok(())
    );
}

struct Call {
    program: Address,
    accounts: Vec<(Address, u8)>,
    data: Vec<u8>,
}

fn run(
    sysvar: Address,
    calls: &[Call],
    current: u16,
    args: &[u8],
    process: ProcessInstruction,
) -> ProgramResult {
    let account = history_account(sysvar, calls, current);
    HopperSvm::new()
        .process_instruction(APP, args, &[account], process)
        .program_result
}

fn history_account(sysvar: Address, calls: &[Call], current: u16) -> AccountFixture {
    let mut data = vec![0; 2 + 2 * calls.len()];
    data[..2].copy_from_slice(&(calls.len() as u16).to_le_bytes());
    for (i, call) in calls.iter().enumerate() {
        let offset = data.len() as u16;
        data[2 + i * 2..4 + i * 2].copy_from_slice(&offset.to_le_bytes());
        data.extend_from_slice(&(call.accounts.len() as u16).to_le_bytes());
        for (key, flags) in &call.accounts {
            data.push(*flags);
            data.extend_from_slice(key.as_array());
        }
        data.extend_from_slice(call.program.as_array());
        data.extend_from_slice(&(call.data.len() as u16).to_le_bytes());
        data.extend_from_slice(&call.data);
    }
    data.extend_from_slice(&current.to_le_bytes());
    AccountFixture::with_data(sysvar, Address::default(), 1, data)
}

#[cfg(feature = "proc-macros")]
#[hopper::program(entrypoint = false)]
mod lifecycle {
    use super::*;

    fn read_phase(account: &AccountView<'_>) -> Result<u8, ProgramError> {
        if !account.owned_by(&APP) {
            return Err(ProgramError::IllegalOwner);
        }
        hopper_core::account::pod_read::<u8>(&account.try_borrow()?)
    }

    #[observation(read_phase, probe = 10, begin = [11, 1], end = 12)]
    fn advanced(before: &u8, after: &u8, steps: u8) -> ProgramResult {
        if before.checked_add(steps) != Some(*after) {
            return Err(ProgramError::InvalidArgument);
        }
        Ok(())
    }
}

#[cfg(feature = "proc-macros")]
hopper::program_manifest! { program = lifecycle }

#[cfg(feature = "proc-macros")]
#[test]
fn declared_phase_rule_checks_both_endpoints_across_an_opaque_writer() {
    let account = |key, phase| AccountFixture::with_data(key, APP, 1, vec![phase]);
    let execute = |args: &[u8], accounts: &[AccountFixture]| {
        HopperSvm::new()
            .process_instruction(APP, args, accounts, |id, views, bytes| {
                lifecycle::process_instruction(&mut Context::new(id, views, bytes))
            })
            .program_result
    };
    let begin = [11, 1, 4];
    let proposal = PROGRAM_MANIFEST
        .instructions
        .iter()
        .find(|ix| ix.name == "begin_advanced")
        .unwrap();
    assert_eq!(proposal.discriminator, &begin[..2]);
    assert_eq!(proposal.args[0].fixed_size(), Some(1));
    assert_eq!(proposal.accounts[0].name, "subject");
    assert_eq!(execute(&[10], &[account(SUBJECT, 4)]), Ok(()));
    assert_eq!(execute(&begin, &[account(SUBJECT, 4)]), Ok(()));
    assert_eq!(
        execute(&begin, &[account(SUBJECT, 3)]),
        Err(ProgramError::InvalidArgument)
    );
    let calls = [
        Call {
            program: APP,
            accounts: vec![(SUBJECT, 2)],
            data: begin.to_vec(),
        },
        Call {
            program: OTHER,
            accounts: vec![(SUBJECT, 2)],
            data: vec![99],
        },
        Call {
            program: APP,
            accounts: vec![(HISTORY, 0), (SUBJECT, 2)],
            data: vec![12, 0, 0, 2],
        },
    ];
    let finish = |key, phase| {
        execute(
            &calls[2].data,
            &[history_account(HISTORY, &calls, 2), account(key, phase)],
        )
    };
    assert_eq!(finish(SUBJECT, 6), Ok(()));
    assert_eq!(finish(SUBJECT, 5), Err(ProgramError::InvalidArgument));
    assert_eq!(finish(OTHER, 6), Err(ProgramError::InvalidArgument));
}

fn transfer(source: Address, destination: Address, amount: u64) -> Call {
    let mut data = 2u32.to_le_bytes().to_vec();
    data.extend_from_slice(&amount.to_le_bytes());
    Call {
        program: hopper::system::SYSTEM_PROGRAM_ID,
        accounts: vec![(source, 3), (destination, 2)],
        data,
    }
}

#[test]
fn prefix_preserves_signed_width_and_refuses_an_unrecognized_writer() {
    let mut calls = vec![
        transfer(OTHER, SUBJECT, u64::MAX),
        transfer(SUBJECT, SUBJECT, 3),
        transfer(SUBJECT, OTHER, u64::MAX),
        transfer(OTHER, SUBJECT, 0),
    ];
    let observe = |n, expected: i128, calls: &[Call]| {
        run(
            HISTORY,
            calls,
            n,
            &expected.to_le_bytes(),
            |_, views, args| {
                let h = &views[0];
                let expected = i128::from_le_bytes(args.try_into().unwrap());
                assert_eq!(
                    BalanceChanges::SystemTransfers.net_before(h, &SUBJECT)?,
                    expected
                );
                Ok(())
            },
        )
    };
    assert_eq!(observe(1, i128::from(u64::MAX), &calls), Ok(()));
    assert_eq!(observe(2, i128::from(u64::MAX), &calls), Ok(()));
    assert_eq!(observe(3, 0, &calls), Ok(()));
    calls[1].program = APP;
    assert_eq!(
        observe(2, 0, &calls),
        Err(ProgramError::InvalidInstructionData)
    );
    assert_eq!(observe(1, i128::from(u64::MAX), &calls), Ok(()));
    assert_eq!(observe(4, 0, &calls), Err(ProgramError::InvalidAccountData));
    assert_eq!(
        run(OTHER, &calls, 1, &[], |_, v, _| {
            BalanceChanges::SystemTransfers
                .net_before(&v[0], &SUBJECT)
                .map(|_| ())
        }),
        Err(ProgramError::UnsupportedSysvar)
    );
    assert_eq!(
        run(HISTORY, &calls, 1, &[], |_, v, _| {
            BalanceChanges::SystemTransfers
                .net_before(&v[0], &HISTORY)
                .map(|_| ())
        }),
        Err(ProgramError::InvalidArgument)
    );
}

#[test]
fn an_application_can_fold_ordered_nonmonetary_effects() {
    // A state machine that advances through four phases and can be reset.
    let call = |tag, key, flags| Call {
        program: APP,
        accounts: vec![(key, flags), (key, flags)],
        data: vec![tag],
    };
    let calls = [
        call(1, SUBJECT, 2),
        call(99, OTHER, 0),
        call(0, SUBJECT, 2),
        call(1, SUBJECT, 2),
        call(99, SUBJECT, 2),
    ];
    assert_eq!(
        run(HISTORY, &calls, 4, &[], |_, v, _| {
            let h = &v[0];
            let phase = fold_account_writes(
                h,
                &SUBJECT,
                0u8,
                |ix, _| {
                    if ix.program_id() != APP || ix.account_count() != 2 {
                        return None;
                    }
                    match ix.instruction_data() {
                        [0] => Some(false),
                        [1] => Some(true),
                        _ => None,
                    }
                },
                |phase, advance| Ok(if advance { (phase + 1) % 4 } else { 0 }),
            )?;
            assert_eq!(phase, 1);
            Ok(())
        }),
        Ok(())
    );
}
