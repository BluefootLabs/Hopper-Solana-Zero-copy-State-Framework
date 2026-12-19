#![cfg(feature = "proc-macros")]

use hopper::hopper_runtime::{layout::seeded_tag, pda, write_policy::*};
use hopper::migration::SignerTail;
use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm, ProcessResult};
use std::vec::Vec;

const PID: Address = Address::new_from_array([9; 32]);
const KEY: Address = Address::new_from_array([7; 32]);
const SEED: &[u8] = b"vault";
const OTHER: &[u8] = b"other";

#[account(tag0, seeds = [SEED, authority: Address], any_bump)]
pub struct Vault {
    pub balance: u64,
    pub deposits: u64,
}

#[account(tag0, seeds = [SEED, authority: Address], any_bump)]
pub struct Extended {
    pub balance: u64,
    pub deposits: u64,
    #[check(value <= 10)]
    pub tier: u8,
}

#[account(tag0, seeds = [SEED, authority: Address], any_bump)]
pub struct Oversize {
    pub filled: [u8; 40],
}

#[account(tag0, seeds = [OTHER, authority: Address], any_bump)]
pub struct Another {
    pub balance: u64,
}

#[account(tag0, seeds = [SEED, authority: Address], keep_bump)]
pub struct Canonical {
    pub balance: u64,
}

type First = SignerTail<Vault, 49, 1>;
type Second = SignerTail<Extended, 49, 2>;

fn process<'a>(pid: &'a Address, accounts: &'a [AccountView<'a>], ix: &'a [u8]) -> ProgramResult {
    let a = &accounts[1];
    let s = &accounts[0];
    match ix[0] {
        0 => First::adopt(a, s, pid, ix[1]),
        1 => Second::migrate_from::<Vault, 1>(a, s, pid, |v| {
            Ok(Extended {
                balance: v.balance,
                deposits: v.deposits,
                tier: ix[1],
            })
        }),
        2 => Second::update(a, s, pid, |v| {
            v.tier = ix[1];
            v.deposits.checked_add_assign(1)
        }),
        3 => Second::read(a, s, pid, |v| {
            assert_eq!(v.tier, ix[1]);
            Ok(())
        }),
        4 => {
            let _lease = a.try_borrow()?;
            First::adopt(a, s, pid, ix[1])
        }
        5 => {
            static POLICY: WritePolicy = WritePolicy::new(&[WriteRange::new(1, 0, 16)]);
            let _gate = try_install_ambient_gate_with_args(accounts, &POLICY, &[])?;
            First::adopt(a, s, pid, ix[1])
        }
        6 => SignerTail::<Extended, 49, 3>::migrate_from::<Vault, 1>(a, s, pid, |_| panic!()),
        7 => SignerTail::<Another, 49, 2>::migrate_from::<Vault, 1>(a, s, pid, |_| panic!()),
        8 => SignerTail::<Oversize, 49, 2>::migrate_from::<Vault, 1>(a, s, pid, |_| panic!()),
        9 => {
            let before = a.try_borrow()?.to_vec();
            let failed =
                Second::migrate_from::<Vault, 1>(a, s, pid, |_| Err(ProgramError::Custom(71)));
            assert_eq!(failed, Err(ProgramError::Custom(71)));
            assert_eq!(&*a.try_borrow()?, before);
            Ok(())
        }
        10 => SignerTail::<Canonical, 42, 1>::adopt(a, s, pid, ix[1]),
        11 => First::read(a, s, pid, |_| Ok(())),
        12 => {
            let before = a.try_borrow()?.to_vec();
            let failed = Second::update(a, s, pid, |v| {
                v.tier = ix[1];
                Ok(())
            });
            assert_eq!(failed, Err(ProgramError::InvalidAccountData));
            assert_eq!(&*a.try_borrow()?, before);
            Ok(())
        }
        _ => unreachable!(),
    }
}

fn initial() -> (Vec<AccountFixture>, u8) {
    let (addr, bump) = pda::find_program_address(&[SEED, KEY.as_array()], &PID);
    let mut data = vec![0; 49];
    data[..8].copy_from_slice(&u64::MAX.to_le_bytes());
    data[8..16].copy_from_slice(&9u64.to_le_bytes());
    data[16..48].copy_from_slice(KEY.as_array());
    data[48] = seeded_tag(Vault::LAYOUT_ID);
    (
        vec![
            AccountFixture::new(KEY, Address::new_from_array([0; 32]), 1_000_000, 0).signer(),
            AccountFixture::with_data(addr, PID, 1_000_000, data).writable(),
        ],
        bump,
    )
}
fn call(accounts: &[AccountFixture], op: u8, arg: u8) -> ProcessResult {
    HopperSvm::new().process_instruction(PID, &[op, arg], accounts, process)
}
fn success(accounts: &[AccountFixture], op: u8, arg: u8) -> Vec<AccountFixture> {
    let result = call(accounts, op, arg);
    result.program_result.unwrap();
    let got = &result.resulting_accounts;
    assert_eq!(got[1].address, accounts[1].address);
    assert_eq!(got[1].lamports, accounts[1].lamports);
    assert_eq!(got[1].data.len(), accounts[1].data.len());
    result.resulting_accounts
}
fn refused(accounts: &[AccountFixture], op: u8, arg: u8) -> ProgramError {
    let result = call(accounts, op, arg);
    assert_eq!(result.resulting_accounts[1].data, accounts[1].data);
    result.program_result.unwrap_err()
}

#[test]
fn two_changes_in_place_preserve_the_address_and_full_width_values() {
    let (original, bump) = initial();
    let first = success(&original, 0, bump);
    let bytes = &first[1].data;
    assert_eq!(&bytes[..16], &original[1].data[..16]);
    assert_eq!(&bytes[39..47], Vault::LAYOUT_ID);
    assert_eq!(&bytes[47..], [bump, First::TAG]);
    refused(&first, 0, bump);
    let second = success(&first, 1, 7);
    assert_eq!(&second[1].data[39..47], Extended::LAYOUT_ID);
    refused(&second, 1, 7);
    refused(&second, 11, 0);
    let updated = success(&second, 2, 8);
    success(&updated, 3, 8);
    let (value, saved) = Second::decode(&updated[1].data).unwrap();
    assert_eq!(
        (value.balance.get(), value.deposits.get(), value.tier, saved),
        (u64::MAX, 10, 8, bump)
    );
}

#[test]
fn every_bit_of_the_old_and_new_id_is_checked() {
    let (original, bump) = initial();
    let first = success(&original, 0, bump);
    let second = success(&first, 1, 7);
    for (accounts, op) in [(first, 1), (second, 2)] {
        for bit in 0..64 {
            let mut changed = accounts.clone();
            changed[1].data[39 + bit / 8] ^= 1 << (bit % 8);
            assert_eq!(refused(&changed, op, 1), ProgramError::InvalidAccountData);
        }
        for i in [20, 47, 48] {
            let mut changed = accounts.clone();
            changed[1].data[i] ^= 1;
            refused(&changed, op, 1);
        }
        for len in [0, 16, 48, 50] {
            let mut changed = accounts.clone();
            changed[1].data.resize(len, 0);
            refused(&changed, op, 1);
        }
        let mut cut = accounts.clone();
        cut[1].data[48] = 0;
        refused(&cut, op, 1);
    }
}

#[test]
fn authority_ownership_borrows_and_policy_are_still_required() {
    let (original, bump) = initial();
    let first = success(&original, 0, bump);
    for (rows, op, arg) in [
        (original.clone(), 0, bump),
        (first.clone(), 1, 7),
        (success(&first, 1, 7), 2, 4),
    ] {
        let mut bad = rows.clone();
        bad[0].is_signer = false;
        assert_eq!(
            refused(&bad, op, arg),
            ProgramError::MissingRequiredSignature
        );
        let mut bad = rows.clone();
        bad[0].address = PID;
        refused(&bad, op, arg);
        let mut bad = rows.clone();
        bad[1].owner = KEY;
        assert_eq!(refused(&bad, op, arg), ProgramError::IncorrectProgramId);
        let mut bad = rows.clone();
        bad[1].is_writable = false;
        refused(&bad, op, arg);
        let mut bad = rows.clone();
        bad[1].address = Address::new_from_array([2; 32]);
        refused(&bad, op, arg);
    }
    refused(&original, 0, 0);
    refused(&original, 0, bump - 1);
    let mut bad = original.clone();
    bad[1].data[16] ^= 1;
    refused(&bad, 0, bump);
    assert_eq!(
        refused(&original, 4, bump),
        ProgramError::AccountBorrowFailed
    );
    assert_eq!(refused(&original, 5, bump), write_policy_violation(1));
}

#[test]
fn transforms_and_rule_failures_leave_no_partial_state() {
    let (original, bump) = initial();
    let first = success(&original, 0, bump);
    for op in [6, 7, 8] {
        refused(&first, op, 0);
    }
    assert_eq!(refused(&first, 1, 11), ProgramError::InvalidAccountData);
    success(&first, 9, 0);
    let mut second = success(&first, 1, 1);
    success(&second, 12, 11);
    second[1].data[16] = 11;
    assert_eq!(refused(&second, 2, 7), ProgramError::InvalidAccountData);
}

#[test]
fn a_retained_bump_must_still_be_canonical() {
    let (mut original, bump) = initial();
    let data = &mut original[1].data;
    data.resize(42, 0);
    data[8..40].copy_from_slice(KEY.as_array());
    data[40] = bump;
    data[41] = seeded_tag(Canonical::LAYOUT_ID);
    success(&original, 10, bump);
    refused(&original, 10, bump - 1);
    for b in (1..bump).rev() {
        if let Ok(addr) = pda::create_program_address(&[SEED, KEY.as_array(), &[b]], &PID) {
            original[1].address = addr;
            original[1].data[40] = b;
            refused(&original, 10, b);
            return;
        }
    }
    panic!("missing noncanonical fixture")
}
