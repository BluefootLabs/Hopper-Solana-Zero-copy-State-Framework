#![cfg(all(feature = "proc-macros", not(feature = "legacy-disc-5d")))]

use hopper::hopper_runtime::{pda, write_policy::*};
use hopper::managed::account;
use hopper::migration::SharedRevision;
use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm, ProcessResult};
use std::vec::Vec;

const PROGRAM: Address = Address::new_from_array([9; 32]);
const KEY: Address = Address::new_from_array([1; 32]);
const WORD: &[u8] = b"meter";
const ZERO: Address = Address::new_from_array([0; 32]);

#[account(discriminator = 1)]
pub struct Meter {
    #[bump]
    pub bump: u8,
    pub used: u64,
}
#[account(version = 2)]
pub struct Limit {
    pub remaining: u64,
}
#[account(version = 2)]
pub struct Other {
    pub amount: u64,
}
#[account(version = 3)]
pub struct Closed {
    #[check(value > 0)]
    pub code: u32,
}

const PREFIX: [u8; 13] = hopper::hopper_runtime::layout::bound_seed::<Meter, 5, 13>(*b"meter");
const SECOND: SharedRevision<Meter, Limit> = SharedRevision::new(PROGRAM, WORD);
const ALTERNATE: SharedRevision<Meter, Other> = SharedRevision::new(PROGRAM, WORD);
const THIRD: SharedRevision<Meter, Closed> = SharedRevision::new(PROGRAM, WORD);

fn process<'a>(id: &'a Address, accounts: &'a [AccountView<'a>], ix: &'a [u8]) -> ProgramResult {
    let (s, a, r) = (&accounts[0], &accounts[1], &accounts[2]);
    if ix[0] == 4 {
        return ALTERNATE.open(id, r)?.read(a, s, |_| panic!());
    }
    if ix[0] == 5 {
        return THIRD.open(id, &accounts[3])?.read(a, s, |b| {
            assert_eq!(b.code.get(), 1);
            Ok(())
        });
    }
    if ix[0] == 6 {
        let _held = r.try_borrow_mut()?;
        return SECOND.open(id, r)?.read(a, s, |_| panic!());
    }
    let rev = SECOND.open(id, r)?;
    match ix[0] {
        0 => rev.migrate_from_origin(a, s, |old| {
            Ok(Limit {
                remaining: (!old.used.get()).into(),
            })
        }),
        1 => rev.update(a, s, |body| body.remaining.checked_sub_assign(1)),
        2 => rev.read(a, s, |_| {
            assert!(a.try_borrow_mut().is_err());
            assert!(r.try_borrow_mut().is_err());
            Ok(())
        }),
        3 => THIRD
            .open(id, &accounts[3])?
            .migrate_from(&rev, a, s, |_| Ok(Closed { code: 1.into() })),
        7 => {
            let _held = a.try_borrow()?;
            rev.migrate_from_origin(a, s, |_| panic!())
        }
        8 => {
            static POLICY: WritePolicy = WritePolicy::new(&[WriteRange::new(1, 1, 8)]);
            let _gate = try_install_ambient_gate_with_args(accounts, &POLICY, &[])?;
            rev.update(a, s, |_| panic!())
        }
        9 => {
            let before = a.try_borrow()?.to_vec();
            let err = rev.update(a, s, |body| {
                body.remaining.set(0);
                Err(ProgramError::Custom(71))
            });
            assert_eq!(err, Err(ProgramError::Custom(71)));
            let rejected = THIRD
                .open(id, &accounts[3])?
                .migrate_from(&rev, a, s, |_| Ok(Closed { code: 0.into() }));
            assert!(rejected.is_err());
            assert_eq!(&*a.try_borrow()?, before);
            Ok(())
        }
        10 => THIRD
            .open(id, &accounts[3])?
            .migrate_from_origin(a, s, |_| panic!()),
        11 => rev.migrate_from_origin(a, s, |_| Err(ProgramError::Custom(11))),
        _ => unreachable!(),
    }
}

fn original(value: u64) -> Vec<AccountFixture> {
    let (address, bump) = pda::find_program_address(&[&PREFIX, KEY.as_array()], &PROGRAM);
    let mut bytes = vec![bump];
    bytes.extend_from_slice(&value.to_le_bytes());
    vec![
        AccountFixture::new(KEY, ZERO, 1_000_000, 0).signer(),
        AccountFixture::with_data(address, PROGRAM, 1_000_000, bytes).writable(),
        AccountFixture::with_data(
            SECOND.address(),
            PROGRAM,
            1_000_000,
            SECOND.layout_id().to_vec(),
        ),
        AccountFixture::with_data(
            THIRD.address(),
            PROGRAM,
            1_000_000,
            THIRD.layout_id().to_vec(),
        ),
    ]
}
fn call(rows: &[AccountFixture], op: u8) -> ProcessResult {
    HopperSvm::new().process_instruction(PROGRAM, &[op], rows, process)
}
fn apply(rows: &[AccountFixture], op: u8) -> Vec<AccountFixture> {
    let result = call(rows, op);
    result.program_result.unwrap();
    for (i, (old, new)) in rows.iter().zip(&result.resulting_accounts).enumerate() {
        assert_eq!(
            (old.address, old.owner, old.lamports, old.data.len()),
            (new.address, new.owner, new.lamports, new.data.len())
        );
        if i != 1 {
            assert_eq!(new.data, old.data);
        }
    }
    result.resulting_accounts
}
fn reject(rows: &[AccountFixture], op: u8) -> ProgramError {
    let result = call(rows, op);
    for (old, new) in rows.iter().zip(&result.resulting_accounts) {
        assert_eq!(old.data, new.data);
    }
    result.program_result.unwrap_err()
}

#[test]
fn all_value_bits_survive_and_old_and_new_formats_are_disjoint() {
    for value in [0, 1, u64::from(u32::MAX) + 1, u64::MAX - 1, u64::MAX] {
        let one = original(value);
        let two = apply(&one, 0);
        assert_eq!(two[1].data.len(), 9);
        assert_eq!(&two[1].data[1..], &(!value).to_le_bytes());
        assert_eq!(SECOND.creation_bump(two[1].data[0]), one[1].data[0]);
        apply(&two, 2);
        reject(&one, 2);
        reject(&two, 0);
        reject(&two, 5);
        reject(&one, 10);
        if value == u64::MAX {
            reject(&two, 1);
        } else {
            assert_eq!(&apply(&two, 1)[1].data[1..], &(!(value + 1)).to_le_bytes());
        }
        let three = apply(&two, 3);
        assert_eq!(THIRD.creation_bump(three[1].data[0]), one[1].data[0]);
        assert_eq!(&three[1].data[5..], &[0; 4]);
        apply(&three, 5);
        reject(&three, 2);
        reject(&three, 3);
        let mut bad = three;
        bad[1].data[7] = 1;
        reject(&bad, 5);
    }
}

#[test]
fn shared_key_is_unique_and_every_id_and_nonce_bit_is_checked() {
    let expected = pda::find_program_address(
        &[b"hopper:revision:1", WORD, &Meter::LAYOUT_ID, &[2]],
        &PROGRAM,
    )
    .0;
    assert_eq!(SECOND.address(), expected);
    assert_eq!(ALTERNATE.address(), expected);
    assert_ne!(ALTERNATE.layout_id(), SECOND.layout_id());
    let one = original(44);
    let two = apply(&one, 0);
    assert_eq!(reject(&two, 4), ProgramError::InvalidAccountData);
    for bit in 0..64 {
        for (op, rows) in [(0, &one), (1, &two), (2, &two), (3, &two)] {
            let mut bad = rows.clone();
            bad[2].data[bit / 8] ^= 1 << (bit % 8);
            assert_eq!(reject(&bad, op), ProgramError::InvalidAccountData);
        }
    }
    for stamp in 0..=255 {
        if stamp != two[1].data[0] {
            let mut bad = two.clone();
            bad[1].data[0] = stamp;
            assert_eq!(reject(&bad, 2), ProgramError::InvalidSeeds);
        }
    }
}

#[test]
fn owner_signer_length_lease_and_write_checks_survive() {
    let one = original(99);
    let two = apply(&one, 0);
    for (op, rows) in [(0, &one), (1, &two), (2, &two), (3, &two)] {
        for index in [1, 2] {
            let mut bad = rows.clone();
            bad[index].owner = KEY;
            assert_eq!(reject(&bad, op), ProgramError::IncorrectProgramId);
            let mut bad = rows.clone();
            bad[index].address = ZERO;
            assert_eq!(reject(&bad, op), ProgramError::InvalidSeeds);
            for longer in [false, true] {
                let mut bad = rows.clone();
                if longer {
                    bad[index].data.push(1);
                } else {
                    bad[index].data.pop();
                }
                reject(&bad, op);
            }
        }
        let mut bad = rows.clone();
        bad[0].is_signer = false;
        assert_eq!(reject(&bad, op), ProgramError::MissingRequiredSignature);
        let mut bad = rows.clone();
        bad[0].address = ZERO;
        assert_eq!(reject(&bad, op), ProgramError::InvalidSeeds);
        let mut ro = rows.clone();
        ro[1].is_writable = false;
        if op == 2 {
            apply(&ro, op);
        } else {
            reject(&ro, op);
        }
    }
    assert_eq!(reject(&two, 8), write_policy_violation(1));
    reject(&one, 7);
    let mut writable = two.clone();
    writable[2].is_writable = true;
    reject(&writable, 6);
    apply(&writable, 2);
    assert_eq!(reject(&one, 11), ProgramError::Custom(11));
    apply(&two, 9);
}

#[test]
fn clients_can_check_both_snapshots_without_a_signer_account() {
    use hopper::migration::RevisionSnapshot;
    fn snapshot(row: &AccountFixture) -> RevisionSnapshot<'_> {
        RevisionSnapshot {
            address: &row.address,
            owner: &row.owner,
            data: &row.data,
        }
    }
    let first = original(82);
    let active = apply(&first, 0);
    let (a, r) = (snapshot(&active[1]), snapshot(&active[2]));
    assert_eq!(
        SECOND.decode(a, &KEY, r).unwrap().remaining.get(),
        u64::MAX - 82
    );
    assert!(SECOND.decode(a, &ZERO, r).is_err());
    assert!(ALTERNATE.decode(a, &KEY, r).is_err());
    assert!(SECOND.decode(snapshot(&first[1]), &KEY, r).is_err());
    assert!(SECOND.decode(a, &KEY, snapshot(&active[3])).is_err());
    assert!(SECOND
        .decode(a, &KEY, RevisionSnapshot { owner: &ZERO, ..r })
        .is_err());
    assert!(SECOND
        .decode(RevisionSnapshot { owner: &ZERO, ..a }, &KEY, r)
        .is_err());
    for len in 0..9 {
        assert!(SECOND
            .decode(
                RevisionSnapshot {
                    data: &a.data[..len],
                    ..a
                },
                &KEY,
                r
            )
            .is_err());
    }
    let third = apply(&active, 3);
    assert_eq!(
        THIRD
            .decode(snapshot(&third[1]), &KEY, snapshot(&third[3]))
            .unwrap()
            .code
            .get(),
        1
    );
}

#[test]
fn joined_pda_inputs_match_separate_seeds_at_both_word_limits() {
    use hopper::migration::RevisionSnapshot;

    let program = Address::new_from_array(core::array::from_fn(|i| i as u8));
    for word in [b"m".as_slice(), &[0xff; 24]] {
        let revision = SharedRevision::<Meter, Limit>::new(program, word);
        let (record, _) = pda::find_program_address(
            &[
                b"hopper:revision:1",
                word,
                &Meter::LAYOUT_ID,
                &[Limit::VERSION],
            ],
            &program,
        );
        assert_eq!(revision.address(), record);
        let (instance, bump) =
            pda::find_program_address(&[word, &Meter::LAYOUT_ID, KEY.as_array()], &program);
        let mut bytes = [0; 9];
        bytes[0] = revision.creation_bump(bump);
        bytes[1..].copy_from_slice(&u64::MAX.to_le_bytes());
        let row = RevisionSnapshot {
            address: &instance,
            owner: &program,
            data: &bytes,
        };
        let key = RevisionSnapshot {
            address: &record,
            owner: &program,
            data: &revision.layout_id(),
        };
        assert_eq!(
            revision.decode(row, &KEY, key).unwrap().remaining.get(),
            u64::MAX
        );
    }
}

#[test]
fn one_shot_methods_match_open_and_reject_borrowed_record() {
    fn one_shot<'a>(
        id: &'a Address,
        accounts: &'a [AccountView<'a>],
        ix: &'a [u8],
    ) -> ProgramResult {
        let (s, a, r) = (&accounts[0], &accounts[1], &accounts[2]);
        match ix[0] {
            0 => SECOND.migrate_from_origin(id, r, a, s, |old| {
                Ok(Limit {
                    remaining: (!old.used.get()).into(),
                })
            }),
            1 => SECOND.update(id, r, a, s, |body| body.remaining.checked_sub_assign(1)),
            2 => SECOND.read(id, r, a, s, |body| {
                assert!(a.try_borrow_mut().is_err());
                if body.remaining.get() == u64::MAX - 1 {
                    Ok(())
                } else {
                    Err(ProgramError::InvalidAccountData)
                }
            }),
            3 => {
                let _held = r.try_borrow_mut()?;
                SECOND.update(id, r, a, s, |_| panic!())
            }
            4 => {
                let _held = r.try_borrow_mut()?;
                SECOND.read(id, r, a, s, |_| panic!())
            }
            5 => {
                let _held = r.try_borrow_mut()?;
                SECOND.migrate_from_origin(id, r, a, s, |_| panic!())
            }
            6 => {
                static POLICY: WritePolicy = WritePolicy::new(&[WriteRange::new(1, 1, 8)]);
                let _gate = try_install_ambient_gate_with_args(accounts, &POLICY, &[])?;
                SECOND.update(id, r, a, s, |_| panic!())
            }
            _ => Err(ProgramError::InvalidInstructionData),
        }
    }

    let initial = original(0);
    let run_op = |state: &[AccountFixture], op: u8| -> ProcessResult {
        HopperSvm::new().process_instruction(PROGRAM, &[op], state, one_shot)
    };
    let migrated = run_op(&initial, 0);
    assert!(migrated.program_result.is_ok());
    let updated = run_op(&migrated.resulting_accounts, 1);
    assert!(updated.program_result.is_ok());
    assert!(run_op(&updated.resulting_accounts, 2)
        .program_result
        .is_ok());

    let mut rw_record = updated.resulting_accounts.clone();
    rw_record[2].is_writable = true;
    assert_eq!(
        run_op(&rw_record, 3).program_result,
        Err(ProgramError::AccountBorrowFailed)
    );
    assert_eq!(
        run_op(&rw_record, 4).program_result,
        Err(ProgramError::AccountBorrowFailed)
    );
    assert_eq!(
        run_op(&rw_record, 5).program_result,
        Err(ProgramError::AccountBorrowFailed)
    );
    assert_eq!(
        run_op(&updated.resulting_accounts, 6).program_result,
        Err(write_policy_violation(1))
    );
    let mut short = updated.resulting_accounts.clone();
    short[1].data.pop();
    assert_eq!(
        run_op(&short, 1).program_result,
        Err(ProgramError::InvalidAccountData)
    );
    let mut bad_record = updated.resulting_accounts.clone();
    bad_record[2].data[0] ^= 1;
    assert_eq!(
        run_op(&bad_record, 1).program_result,
        Err(ProgramError::InvalidAccountData)
    );
}
