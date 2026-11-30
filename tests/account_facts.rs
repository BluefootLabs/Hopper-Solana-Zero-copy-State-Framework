use hopper::prelude::*;
use hopper::sysvar::{AccountFact, AccountFactWithRoles, FactRole};
use hopper_svm::{AccountFixture, HopperSvm};
use std::vec::Vec;

const ISSUER: Address = Address::new([3; 32]);
const SUBJECT: Address = Address::new([4; 32]);
const SYSVAR: Address = hopper::address!("Sysvar1nstructions1111111111111111111111111");
const TAG: &[u8] = b"quantity";
const FACT: AccountFact<WireU64, 1> = AccountFact::new(ISSUER, TAG);

fn read(
    body: &[u8],
    source: Address,
    middle: Option<(u8, Address)>,
    current: u16,
) -> ProgramResult {
    // Encode the public Instructions sysvar ABI independently of Hopper's reader.
    let mut data = vec![3, 0, 0, 0, 0, 0, 0, 0];
    let mut append =
        |index: usize, program: Address, account: Option<(u8, Address)>, args: &[u8]| {
            let offset = data.len() as u16;
            data[2 + index * 2..4 + index * 2].copy_from_slice(&offset.to_le_bytes());
            data.extend_from_slice(&(account.is_some() as u16).to_le_bytes());
            if let Some((flags, key)) = account {
                data.push(flags);
                data.extend_from_slice(key.as_array());
            }
            data.extend_from_slice(program.as_array());
            data.extend_from_slice(&(args.len() as u16).to_le_bytes());
            data.extend_from_slice(args);
        };
    append(0, ISSUER, Some((3, source)), body);
    append(1, Address::new([5; 32]), middle, &[]);
    append(2, Address::new([6; 32]), None, &[]);
    data.extend_from_slice(&current.to_le_bytes());
    let account = AccountFixture::with_data(SYSVAR, Address::default(), 1, data);
    HopperSvm::new()
        .process_instruction(Address::new([6; 32]), &[], &[account], |_, views, _| {
            FACT.with(&views[0], 0, |value, ix| {
                let meta = ix.account(0)?.ok_or(ProgramError::NotEnoughAccountKeys)?;
                assert_eq!(meta.address(), SUBJECT);
                assert!(meta.is_signer());
                assert_eq!(value.get(), 67);
                Ok(())
            })
        })
        .program_result
}

#[test]
fn multi_byte_contract_requires_exact_wire_and_protected_sources() {
    let mut body = TAG.to_vec();
    body.extend_from_slice(&67u64.to_le_bytes());
    assert_eq!(read(&body, SUBJECT, Some((2, ISSUER)), 2), Ok(()));
    assert_eq!(
        read(&body, SUBJECT, Some((2, SUBJECT)), 2),
        Err(ProgramError::InvalidAccountData)
    );
    assert_eq!(
        read(&body, SUBJECT, Some((2, SUBJECT)), 1),
        Err(ProgramError::InvalidAccountData)
    );
    assert_eq!(
        read(&body, SYSVAR, None, 2),
        Err(ProgramError::InvalidArgument)
    );
    assert_eq!(
        read(&body, SUBJECT, None, 0),
        Err(ProgramError::InvalidArgument)
    );
    assert_eq!(
        read(&body[..body.len() - 1], SUBJECT, None, 2),
        Err(ProgramError::InvalidInstructionData)
    );
    body.push(0);
    assert_eq!(
        read(&body, SUBJECT, None, 2),
        Err(ProgramError::InvalidInstructionData)
    );
    body.pop();
    body[0] ^= 1;
    assert_eq!(
        read(&body, SUBJECT, None, 2),
        Err(ProgramError::InvalidInstructionData)
    );
}

type Step = (Address, Vec<(Address, u8)>, Vec<u8>);

fn history(steps: &[Step]) -> AccountFixture {
    let mut data = vec![0u8; 2 + steps.len() * 2];
    data[..2].copy_from_slice(&(steps.len() as u16).to_le_bytes());
    for (index, (program, accounts, args)) in steps.iter().enumerate() {
        let offset = (data.len() as u16).to_le_bytes();
        data[2 + index * 2..4 + index * 2].copy_from_slice(&offset);
        data.extend_from_slice(&(accounts.len() as u16).to_le_bytes());
        for (key, flags) in accounts {
            data.push(*flags);
            data.extend_from_slice(key.as_array());
        }
        data.extend_from_slice(program.as_array());
        data.extend_from_slice(&(args.len() as u16).to_le_bytes());
        data.extend_from_slice(args);
    }
    data.extend_from_slice(&((steps.len() - 1) as u16).to_le_bytes());
    AccountFixture::with_data(SYSVAR, Address::default(), 1, data)
}

#[test]
fn every_ancestor_is_protected_through_the_outer_consumer() {
    const ROOT: AccountFactWithRoles<WireU16, 2> =
        AccountFact::new(ISSUER, &[0]).with_roles([FactRole::State, FactRole::Identity]);
    const POLICY: Address = Address::new([7; 32]);
    const RULE: AccountFact<WireU16, 2> = AccountFact::new(POLICY, &[1]);
    const ENDORSE: AccountFact<WireU32, 1> = AccountFact::new(ISSUER, b"ok");
    let identity = Address::new([8; 32]);
    let steps: Vec<Step> = vec![
        (ISSUER, vec![(SUBJECT, 2), (identity, 2)], vec![0, 25, 0]),
        (POLICY, vec![(SYSVAR, 0), (POLICY, 2)], vec![1, 0, 0]),
        (
            ISSUER,
            vec![(SYSVAR, 0)],
            vec![b'o', b'k', 0x12, 0x34, 1, 0],
        ),
        (ISSUER, vec![(identity, 2)], vec![]),
    ];
    let read = |steps: &[Step]| {
        HopperSvm::new()
            .process_instruction(ISSUER, &[], &[history(steps)], |_, views, _| {
                let rule = RULE.derived_from(0, &ROOT, 0);
                let endorsement = ENDORSE.derived_from(0, &rule, 2);
                let simple = endorsement.with(&views[0], 2, |body, _| {
                    assert_eq!(body.get(), 0x0001_3412);
                    Ok(())
                });
                let projected = endorsement.with_chain(&views[0], 2, |step| {
                    assert_eq!(step.body.get(), 0x0001_3412);
                    assert_eq!(step.parent.body.get(), 0);
                    assert_eq!(step.parent.issuer.program_id(), POLICY);
                    let origin = step.parent.parent;
                    assert_eq!(origin.body.get(), 25);
                    assert_eq!(origin.issuer.program_id(), ISSUER);
                    assert_eq!(
                        std::ptr::from_ref(origin.body).cast::<u8>(),
                        origin.issuer.instruction_data()[1..].as_ptr()
                    );
                    Ok(())
                });
                assert_eq!(projected, simple);
                projected
            })
            .program_result
    };
    assert_eq!(read(&steps), Ok(()));
    for source in [SUBJECT, POLICY] {
        let mut dirty = steps.clone();
        dirty[3].1.push((source, 2));
        assert_eq!(read(&dirty), Err(ProgramError::InvalidAccountData));
    }
    let mut alias = steps.clone();
    alias[0].1[0].0 = identity;
    assert_eq!(read(&alias), Err(ProgramError::InvalidAccountData));
    let mut sysvar_identity = steps.clone();
    sysvar_identity[0].1[1].0 = SYSVAR;
    assert_eq!(read(&sysvar_identity), Err(ProgramError::InvalidArgument));
    let mut similar = *SYSVAR.as_array();
    similar[31] ^= 1;
    sysvar_identity[0].1[1].0 = Address::new(similar);
    assert_eq!(read(&sysvar_identity), Ok(()));
    let mut spoof = steps.clone();
    spoof[1].1[0].0 = identity;
    assert_eq!(read(&spoof), Err(ProgramError::UnsupportedSysvar));
    let mut future = steps.clone();
    future[1].2[1] = 2;
    assert_eq!(read(&future), Err(ProgramError::InvalidArgument));
    let leaf =
        HopperSvm::new().process_instruction(ISSUER, &[], &[history(&steps)], |_, views, _| {
            RULE.with(&views[0], 1, |_, _| Ok(()))
        });
    assert_eq!(leaf.program_result, Err(ProgramError::InvalidArgument));
}

#[test]
fn a_join_checks_two_typed_branches_through_the_final_consumer() {
    const OTHER: Address = Address::new([31; 32]);
    const LEFT: AccountFact<WireU16, 1> = AccountFact::new(ISSUER, b"L");
    const RIGHT: AccountFact<WireU32, 1> = AccountFact::new(OTHER, b"R");
    const BOTH: AccountFact<WireU32, 1> = AccountFact::new(OTHER, b"ok");
    let second_key = Address::new([32; 32]);
    let steps = vec![
        (OTHER, vec![(second_key, 2)], vec![b'R', 1, 0, 0, 0]),
        (ISSUER, vec![(SUBJECT, 2)], vec![b'L', 2, 0]),
        (OTHER, vec![(SYSVAR, 0)], vec![b'o', b'k', 1, 0, 0, 0]),
        (ISSUER, vec![], vec![]),
    ];
    let read = |rows: &[Step]| {
        HopperSvm::new()
            .process_instruction(ISSUER, &[], &[history(rows)], |_, views, _| {
                let rule = BOTH.derived_from_both(0, (&LEFT, 0), (&RIGHT, 2));
                rule.with_chain(&views[0], 2, |decision| {
                    let (left, right) = decision.parent;
                    assert_eq!((left.body.get(), right.body.get()), (2, 1));
                    assert_eq!(
                        std::ptr::from_ref(right.body).cast::<u8>(),
                        right.issuer.instruction_data()[1..].as_ptr()
                    );
                    Ok(())
                })
            })
            .program_result
    };
    assert_eq!(read(&steps), Ok(()));
    for key in [SUBJECT, second_key] {
        let mut stale = steps.clone();
        stale[3].1.push((key, 2));
        assert_eq!(read(&stale), Err(ProgramError::InvalidAccountData));
    }
    for invalid_right in [1, 2, 3] {
        let mut invalid = steps.clone();
        invalid[2].2[4] = invalid_right;
        assert_eq!(read(&invalid), Err(ProgramError::InvalidArgument));
    }
}

#[test]
fn shared_origin_must_precede_both_reviews_and_stay_live_through_the_observer() {
    const ORIGIN: AccountFact<WireU16, 1> = AccountFact::new(ISSUER, b"s");
    const REVIEW: AccountFact<WireU16, 2> = AccountFact::new(ISSUER, b"r");
    const DECISION: AccountFact<WireU32, 1> = AccountFact::new(ISSUER, b"ok");
    let first_policy = Address::new([73; 32]);
    let second_policy = Address::new([74; 32]);
    let steps = vec![
        (ISSUER, vec![(SUBJECT, 2)], vec![b's', 42, 0]),
        (
            ISSUER,
            vec![(SYSVAR, 0), (first_policy, 2)],
            vec![b'r', 0, 0],
        ),
        (
            ISSUER,
            vec![(SYSVAR, 0), (second_policy, 2)],
            vec![b'r', 0, 0],
        ),
        (ISSUER, vec![(SYSVAR, 0)], vec![b'o', b'k', 2, 0, 1, 0]),
        (ISSUER, vec![], vec![]),
    ];
    let read = |rows: &[Step]| {
        HopperSvm::new()
            .process_instruction(ISSUER, &[], &[history(rows)], |_, views, _| {
                let review = REVIEW.derived_from(0, &ORIGIN, 0);
                let joint = DECISION.reviewed_together(0, &review, [0, 2]);
                joint.with_chain(&views[0], 3, |step| {
                    assert_eq!(step.parent.origin.body.get(), 42);
                    assert_eq!(
                        step.parent.left.issuer.account(1)?.unwrap().address(),
                        Address::new([74; 32])
                    );
                    assert_eq!(
                        step.parent.right.issuer.account(1)?.unwrap().address(),
                        Address::new([73; 32])
                    );
                    Ok(())
                })
            })
            .program_result
    };
    assert_eq!(read(&steps), Ok(()));
    for account in [SUBJECT, first_policy, second_policy] {
        let mut stale = steps.clone();
        stale[4].1.push((account, 2));
        assert_eq!(read(&stale), Err(ProgramError::InvalidAccountData));
    }
    let mut future = steps.clone();
    future[1].2[1] = 2;
    future[2].2[1] = 2;
    assert_eq!(read(&future), Err(ProgramError::InvalidArgument));
    let mut different = steps;
    different[2].2[1] = 1;
    assert_eq!(read(&different), Err(ProgramError::InvalidArgument));
}
