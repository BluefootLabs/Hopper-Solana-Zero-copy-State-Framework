#![cfg(all(feature = "proc-macros", not(feature = "legacy-disc-5d")))]

use hopper::hopper_runtime::layout::{write_created_header, write_seed_bump, SeedPair};
use hopper::managed::account;
use hopper::migration::Revision;
use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm, ProcessResult};

const PROGRAM: Address = Address::new_from_array([9; 32]);
const FUND: Address = Address::new_from_array([1; 32]);
const PAYEE: Address = Address::new_from_array([2; 32]);

#[account(seeds = [b"grant", fund: Address, payee: Address])]
pub struct Grant {
    #[check(value > 0)]
    pub issued: u64,
    pub paid: u64,
    pub remaining: u64,
}

#[account(version = 2)]
pub struct Terms {
    #[check(value > 0)]
    pub issued: u64,
    pub paid: u64,
}

#[account(version = 3)]
pub struct Settled {
    pub paid: u64,
}

#[account(version = 2)]
pub struct TooLarge {
    pub bytes: [u8; 17],
}

#[account(seeds = [b"order", fund: Address, id: u64], seed_pair = amount, keep_bump, any_bump)]
pub struct Order {
    pub issued: u64,
    pub paid: u64,
    pub remaining: u64,
}

type Active = Revision<Grant, Terms>;
type Closed = Revision<Grant, Settled>;
type Purchase = Revision<Order, Terms>;

fn process<'a>(id: &'a Address, accounts: &'a [AccountView<'a>], ix: &'a [u8]) -> ProgramResult {
    let a = &accounts[0];
    let bump = ix[1];
    match ix[0] {
        0 => Active::migrate_from_origin(a, id, bump, |old, seeds| {
            assert_eq!(seeds.stored.fund, FUND);
            assert_eq!(seeds.stored.payee, PAYEE);
            assert!(seeds.pair.is_none());
            if old.issued.get().checked_sub(old.paid.get()) != Some(old.remaining.get()) {
                return Err(ProgramError::Custom(31));
            }
            Ok(Terms {
                issued: old.issued,
                paid: old.paid,
            })
        }),
        1 => Active::read(a, id, bump, |value, seeds| {
            assert_eq!(value.issued.get(), u64::MAX);
            assert_eq!(seeds.stored.payee, PAYEE);
            assert_eq!(seeds.stored.fund, FUND);
            assert!(a.try_borrow_mut().is_err());
            Ok(())
        }),
        2 => Active::update(a, id, bump, |value, _| value.paid.checked_add_assign(1)),
        3 => Closed::migrate_from::<Terms>(a, id, bump, |old, _| {
            if old.paid != old.issued {
                return Err(ProgramError::Custom(32));
            }
            Ok(Settled { paid: old.paid })
        }),
        4 => Closed::read(a, id, bump, |old, _| {
            assert_eq!(old.paid.get(), u64::MAX);
            Ok(())
        }),
        5 => Grant::verify_origin(a, id, bump),
        6 => Revision::<Grant, TooLarge>::migrate_from_origin(a, id, bump, |_, _| panic!()),
        7 => Closed::migrate_from_origin(a, id, bump, |_, _| panic!()),
        8 => {
            let held = a.try_borrow()?;
            let result = Active::migrate_from_origin(a, id, bump, |_, _| panic!());
            drop(held);
            result
        }
        9 => {
            let before = a.try_borrow()?.to_vec();
            let failed = Active::migrate_from_origin(a, id, bump, |_, _| {
                Ok(Terms {
                    issued: 0.into(),
                    paid: 1.into(),
                })
            });
            assert!(failed.is_err());
            assert_eq!(&*a.try_borrow()?, before);
            Ok(())
        }
        10 => {
            let before = a.try_borrow()?.to_vec();
            for abort in [false, true] {
                let failed = Active::update(a, id, bump, |body, _| {
                    body.issued = 0.into();
                    if abort {
                        return Err(ProgramError::Custom(42));
                    }
                    Ok(())
                });
                assert!(failed.is_err());
                assert_eq!(&*a.try_borrow()?, before);
            }
            Ok(())
        }
        11 => Purchase::migrate_from_origin(a, id, bump, |old, keys| {
            assert_eq!(keys.stored.bump, bump);
            assert_eq!(keys.stored.fund, FUND);
            Ok(Terms {
                issued: old.issued,
                paid: old.paid,
            })
        }),
        12 => Purchase::read(a, id, bump, |_, keys| {
            assert_eq!(keys.stored.bump, bump);
            let pair = keys.pair.unwrap();
            assert_eq!(pair.seed, pair.value);
            Ok(())
        }),
        _ => unreachable!(),
    }
}

fn run(ix: u8, bump: u8, account: &AccountFixture) -> ProcessResult {
    HopperSvm::new().process_instruction(
        PROGRAM,
        &[ix, bump],
        std::slice::from_ref(account),
        process,
    )
}

fn apply(ix: u8, bump: u8, a: &AccountFixture) -> AccountFixture {
    let r = run(ix, bump, a);
    r.program_result.unwrap();
    let out = r.resulting_accounts.into_iter().next().unwrap();
    assert_eq!(
        (out.address, out.lamports, out.data.len()),
        (a.address, a.lamports, a.data.len())
    );
    out
}

fn reject(ix: u8, bump: u8, a: &AccountFixture) -> ProgramError {
    let r = run(ix, bump, a);
    assert_eq!(r.resulting_accounts[0].data, a.data);
    r.program_result.unwrap_err()
}

fn grant() -> (AccountFixture, u8) {
    let (key, bump) = hopper::pda::find_program_address(
        &[Grant::BOUND_SEED, FUND.as_array(), PAYEE.as_array()],
        &PROGRAM,
    );
    let mut data = vec![0; Grant::LEN];
    write_created_header::<Grant>(&mut data).unwrap();
    data[..8].copy_from_slice(&u64::MAX.to_le_bytes());
    data[8..16].copy_from_slice(&(u64::MAX - 1).to_le_bytes());
    data[16] = 1;
    data[24..56].copy_from_slice(FUND.as_array());
    data[56..88].copy_from_slice(PAYEE.as_array());
    (
        AccountFixture::with_data(key, PROGRAM, 1_000_000, data).writable(),
        bump,
    )
}

#[test]
fn both_keys_survive_two_revisions_without_a_seed_account() {
    let (source, bump) = grant();
    assert_eq!(source.data.len(), 89);
    let active = apply(0, bump, &source);
    let (value, keys) = Active::decode(&active.data).unwrap();
    assert_eq!(keys.stored.payee, PAYEE);
    assert_eq!(value.issued.get() - value.paid.get(), 1);
    assert_eq!(&active.data[16..24], Active::LAYOUT_ID);
    assert_eq!(
        Active::LAYOUT_ID,
        [0xec, 0xb2, 0x0a, 0xbb, 0x57, 0x04, 0x18, 0xc3]
    );
    assert_eq!(
        Closed::LAYOUT_ID,
        [0xc2, 0x0a, 0x29, 0x71, 0x2a, 0x4d, 0x98, 0xeb]
    );
    assert_eq!(Terms::LEN, 11 + 16);
    assert_eq!(Settled::LEN, 11 + 8);
    assert_ne!(Terms::LAYOUT_ID, Active::LAYOUT_ID);
    let mut wrong_domain = active.clone();
    wrong_domain.data[16..24].copy_from_slice(&Terms::LAYOUT_ID);
    assert!(Active::decode(&wrong_domain.data).is_err());
    assert_eq!(&active.data[24..88], &source.data[24..88]);
    assert_eq!(active.data[88], Active::TAG);
    reject(0, bump, &active);
    reject(5, bump, &active);
    apply(1, bump, &active);
    apply(10, bump, &active);
    assert_eq!(reject(3, bump, &active), ProgramError::Custom(32));
    let updated = apply(2, bump, &active);
    assert_eq!(&updated.data[16..], &active.data[16..]);
    let settled = apply(3, bump, &updated);
    apply(4, bump, &settled);
    reject(1, bump, &settled);
    reject(3, bump, &settled);
    assert_eq!(&settled.data[8..16], &[0; 8]);
    assert_eq!(&settled.data[24..88], &source.data[24..88]);
    for i in 8..16 {
        let mut bad = settled.clone();
        bad.data[i] = 1;
        reject(4, bump, &bad);
    }
}

#[test]
fn failure_never_publishes_a_partial_revision() {
    let (source, bump) = grant();
    apply(9, bump, &source);
    assert_eq!(reject(6, bump, &source), ProgramError::AccountDataTooSmall);
    assert_eq!(reject(7, bump, &source), ProgramError::InvalidAccountData);
    assert_eq!(reject(8, bump, &source), ProgramError::AccountBorrowFailed);
    let mut inconsistent = source.clone();
    inconsistent.data[16] = 2;
    assert_eq!(reject(0, bump, &inconsistent), ProgramError::Custom(31));
    let mut bad_rule = source.clone();
    bad_rule.data[..24].fill(0);
    reject(0, bump, &bad_rule);
    let active = apply(0, bump, &source);
    let mut bad = active.clone();
    bad.data[..8].fill(0);
    assert!(Active::decode(&bad.data).is_err());
    for bit in 0..64 {
        let mut bad = active.clone();
        bad.data[16 + bit / 8] ^= 1 << (bit % 8);
        assert_eq!(reject(1, bump, &bad), ProgramError::InvalidAccountData);
    }
    for (step, good) in [(0, &source), (1, &active), (2, &active)] {
        let mut readonly = good.clone();
        readonly.is_writable = false;
        if step == 1 {
            apply(step, bump, &readonly);
        } else {
            assert_eq!(
                reject(step, bump, &readonly),
                ProgramError::InvalidAccountData
            );
        }
        let mut wrong = good.clone();
        wrong.owner = PAYEE;
        assert_eq!(reject(step, bump, &wrong), ProgramError::IncorrectProgramId);
        let mut wrong = good.clone();
        wrong.address = PAYEE;
        assert_eq!(reject(step, bump, &wrong), ProgramError::InvalidSeeds);
        assert_eq!(reject(step, 0, good), ProgramError::InvalidSeeds);
        for byte in [24, 56, 88] {
            let mut bad = good.clone();
            bad.data[byte] ^= 1;
            reject(step, bump, &bad);
        }
        let mut long = good.clone();
        long.data.push(1);
        reject(step, bump, &long);
        let mut short = good.clone();
        short.data.pop();
        reject(step, bump, &short);
    }
}

#[test]
fn paired_numbers_keep_their_width_and_their_creation_bump() {
    for id in [1_u64, u64::MAX] {
        let pair = SeedPair {
            seed: id,
            value: id,
        };
        let (key, bump) = hopper::pda::find_program_address(
            &[Order::BOUND_SEED, FUND.as_array(), &id.to_le_bytes()],
            &PROGRAM,
        );
        let end = 24 + pair.len_bytes();
        let mut data = vec![0; end + 34];
        write_created_header::<Order>(&mut data).unwrap();
        data[0] = 1;
        pair.encode(&mut data[24..end]).unwrap();
        data[end..end + 32].copy_from_slice(FUND.as_array());
        write_seed_bump::<Order>(&mut data, Some(bump)).unwrap();
        let old = AccountFixture::with_data(key, PROGRAM, 1_000_000, data).writable();
        let new = apply(11, bump, &old);
        let id_on_wire = if id == 1 {
            Active::LAYOUT_ID
        } else {
            Purchase::WIDE_LAYOUT_ID
        };
        assert_eq!(&new.data[16..24], &id_on_wire);
        assert_eq!(&new.data[24..end + 33], &old.data[24..end + 33]);
        apply(12, bump, &new);
        for byte in [24, end, end + 32, end + 33] {
            let mut bad = new.clone();
            bad.data[byte] ^= 1;
            reject(12, bump, &bad);
        }
        let mut changed_width = new.clone();
        if id == 1 {
            changed_width.data.splice(24..24, [0; 10]);
        } else {
            changed_width.data.drain(24..34);
        }
        assert!(Purchase::decode(&changed_width.data).is_err());
    }
}
