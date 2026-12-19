#![cfg(feature = "proc-macros")]

use hopper::hopper_runtime::transient::Lane;
use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm};
use std::vec::Vec;

const PROGRAM: Address = Address::new_from_array([9; 32]);
const OTHER_PROGRAM: Address = Address::new_from_array([2; 32]);
const USER: Address = Address::new_from_array([4; 32]);
const LANE_KEY: Address = Address::new_from_array([3; 32]);
const ZERO: Address = Address::new_from_array([0; 32]);
const SYSVAR: Address = Address::new_from_array(
    *hopper::hopper_runtime::__hopper_native::sysvar::INSTRUCTIONS_ID.as_array(),
);

#[hopper::pod]
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Deltas {
    pub owner: [u8; 32],
    pub base: WireI64,
}

const LANE: Lane<Deltas> = Lane::new(b"deltas", &[2], 1);
const LEN: usize = Lane::<Deltas>::LEN;

fn process(id: &Address, accounts: &[AccountView], data: &[u8]) -> ProgramResult {
    let (signer, lane) = (&accounts[0], &accounts[1]);
    match data[0] {
        0 => LANE.open(
            id,
            lane,
            &accounts[2],
            u16::from_le_bytes([data[1], data[2]]),
            |d| {
                d.owner = *signer.address().as_array();
                Ok(())
            },
        ),
        1 => LANE.with(id, lane, |d| {
            d.base = (d.base.get() + data[1] as i8 as i64).into();
            Ok(())
        }),
        2 => LANE.close(id, lane, |d| {
            if d.base.get() == 0 {
                Ok(())
            } else {
                Err(ProgramError::Custom(1))
            }
        }),
        3 => LANE.read(&OTHER_PROGRAM, lane, |d| {
            assert_eq!(d.owner, *USER.as_array());
            Ok(())
        }),
        6 => LANE.format(id, lane),
        _ => Err(ProgramError::InvalidInstructionData),
    }
}

/// One top-level instruction as the sysvar records it.
struct Ix {
    program: Address,
    metas: Vec<(Address, bool, bool)>,
    data: Vec<u8>,
}

fn open(close_at: u16) -> Ix {
    let [lo, hi] = close_at.to_le_bytes();
    Ix {
        program: PROGRAM,
        metas: vec![
            (USER, true, false),
            (LANE_KEY, false, true),
            (SYSVAR, false, false),
        ],
        data: vec![0, lo, hi],
    }
}
fn add(by: i8) -> Ix {
    Ix {
        program: PROGRAM,
        metas: vec![(USER, true, false), (LANE_KEY, false, true)],
        data: vec![1, by as u8],
    }
}
fn close_on(program: Address, lane: Address, writable: bool) -> Ix {
    Ix {
        program,
        metas: vec![(USER, true, false), (lane, false, writable)],
        data: vec![2],
    }
}
fn close() -> Ix {
    close_on(PROGRAM, LANE_KEY, true)
}

fn sysvar(ixs: &[Ix], current: u16) -> Vec<u8> {
    let mut out = (ixs.len() as u16).to_le_bytes().to_vec();
    let table = out.len();
    out.resize(table + 2 * ixs.len(), 0);
    for (i, ix) in ixs.iter().enumerate() {
        let at = out.len() as u16;
        out[table + 2 * i..table + 2 * i + 2].copy_from_slice(&at.to_le_bytes());
        out.extend_from_slice(&(ix.metas.len() as u16).to_le_bytes());
        for (key, signer, writable) in &ix.metas {
            out.push(*signer as u8 | (*writable as u8) << 1);
            out.extend_from_slice(key.as_array());
        }
        out.extend_from_slice(ix.program.as_array());
        out.extend_from_slice(&(ix.data.len() as u16).to_le_bytes());
        out.extend_from_slice(&ix.data);
    }
    out.extend_from_slice(&current.to_le_bytes());
    out
}

fn closed_lane() -> Vec<u8> {
    let mut data = vec![0; LEN];
    data[LEN - 8..].copy_from_slice(&LANE.id());
    data
}

/// Run the top-level instructions of one transaction that address this
/// program, in order. Returns the lane bytes after the last one or the
/// first failure.
fn transaction(ixs: &[Ix], lane: Vec<u8>) -> Result<Vec<u8>, ProgramError> {
    let mut lane = lane;
    for (i, ix) in ixs.iter().enumerate() {
        if ix.program != PROGRAM {
            continue;
        }
        let rows = vec![
            AccountFixture::new(USER, ZERO, 1_000_000, 0).signer(),
            AccountFixture::with_data(LANE_KEY, PROGRAM, 1_000_000, lane.clone()).writable(),
            AccountFixture::with_data(SYSVAR, ZERO, 1, sysvar(ixs, i as u16)),
        ];
        let result = HopperSvm::new().process_instruction(PROGRAM, &ix.data, &rows, process);
        result.program_result?;
        lane = result.resulting_accounts[1].data.clone();
    }
    Ok(lane)
}

#[test]
fn a_lane_is_closed_again_when_its_transaction_succeeds() {
    let lane = transaction(
        &[Ix {
            program: PROGRAM,
            metas: vec![],
            data: vec![6],
        }],
        vec![0; LEN],
    )
    .unwrap();
    assert_eq!(lane, closed_lane());
    let after = transaction(&[open(3), add(5), add(-5), close()], lane.clone()).unwrap();
    assert_eq!(after, lane);
    let after = transaction(&[add(0), open(2), close()], lane.clone());
    assert_eq!(after, Err(ProgramError::UninitializedAccount));
}

#[test]
fn opening_needs_a_later_close_of_the_same_lane_by_this_program() {
    let lane = closed_lane();
    let refused = |ixs: &[Ix]| assert!(transaction(ixs, lane.clone()).is_err());
    refused(&[open(1), add(1)]);
    refused(&[open(0), close()]);
    refused(&[open(5), close()]);
    refused(&[
        open(1),
        close_on(PROGRAM, Address::new_from_array([5; 32]), true),
    ]);
    refused(&[open(1), close_on(PROGRAM, LANE_KEY, false)]);
    refused(&[open(1), close_on(OTHER_PROGRAM, LANE_KEY, true)]);
    refused(&[
        open(1),
        Ix {
            program: PROGRAM,
            metas: vec![(USER, true, false), (LANE_KEY, false, true)],
            data: vec![1, 0],
        },
    ]);
    refused(&[
        open(1),
        Ix {
            program: PROGRAM,
            metas: vec![(USER, true, false)],
            data: vec![2],
        },
    ]);
}

#[test]
fn settlement_and_identity_gate_every_use() {
    let lane = closed_lane();
    assert_eq!(
        transaction(&[open(2), add(1), close()], lane.clone()),
        Err(ProgramError::Custom(1))
    );
    assert_eq!(
        transaction(&[open(2), open(2), close()], lane.clone()),
        Err(ProgramError::AccountAlreadyInitialized)
    );
    let mut foreign = lane.clone();
    foreign[LEN - 1] ^= 1;
    assert!(transaction(&[open(1), close()], foreign).is_err());
    let mut longer = lane.clone();
    longer.push(0);
    assert!(transaction(&[open(1), close()], longer).is_err());
    let rows = vec![
        AccountFixture::new(USER, ZERO, 1_000_000, 0).signer(),
        AccountFixture::with_data(LANE_KEY, PROGRAM, 1_000_000, lane.clone()).writable(),
        AccountFixture::with_data(
            Address::new_from_array([8; 32]),
            ZERO,
            1,
            sysvar(&[open(1), close()], 0),
        ),
    ];
    let result = HopperSvm::new().process_instruction(PROGRAM, &[0, 1, 0], &rows, process);
    assert_eq!(result.program_result, Err(ProgramError::UnsupportedSysvar));
    assert_eq!(
        transaction(
            &[Ix {
                program: PROGRAM,
                metas: vec![],
                data: vec![6],
            }],
            lane
        ),
        Err(ProgramError::AccountAlreadyInitialized)
    );
}

#[test]
fn another_program_reads_only_a_lane_opened_in_this_transaction() {
    let read = |data: Vec<u8>| {
        let rows = vec![
            AccountFixture::new(USER, ZERO, 1_000_000, 0).signer(),
            AccountFixture::with_data(LANE_KEY, OTHER_PROGRAM, 1_000_000, data),
        ];
        HopperSvm::new()
            .process_instruction(PROGRAM, &[3], &rows, process)
            .program_result
    };
    assert_eq!(read(closed_lane()), Err(ProgramError::UninitializedAccount));
    let mut open = closed_lane();
    open[..32].copy_from_slice(USER.as_array());
    open[LEN - 10] = 2;
    assert_eq!(read(open), Ok(()));
}
