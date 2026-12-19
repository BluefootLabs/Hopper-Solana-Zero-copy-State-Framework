#![cfg(all(feature = "proc-macros", not(feature = "legacy-disc-5d")))]

use hopper::hopper_runtime::layout::{write_created_header, write_seed_bump};
use hopper::hopper_runtime::{pda, rollup};
use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm, ProcessResult};
use std::vec::Vec;

const PROGRAM: Address = Address::new_from_array([9; 32]);
const OWNER: Address = Address::new_from_array([4; 32]);
const OTHER: Address = Address::new_from_array([6; 32]);
const BUFFER: Address = Address::new_from_array([8; 32]);
const VAULT: Address = Address::new_from_array([7; 32]);
const ZERO: Address = Address::new_from_array([0; 32]);

pub const SEED: &[u8] = b"player";

#[account(tag0, keep_bump, seeds = [SEED, owner: Address])]
pub struct Player {
    pub x: i32,
    pub y: i32,
    #[check(value <= 1_000_000)]
    pub score: u64,
}

#[account(tag0, seeds = [SEED, owner: Address])]
pub struct Marker {
    pub moves: u64,
}

fn settle_player(id: &Address, accounts: &[AccountView], data: &[u8]) -> ProgramResult {
    rollup::accept_return::<Player, _>(id, accounts, data, Player::check_rules)
}

fn settle_marker(id: &Address, accounts: &[AccountView], data: &[u8]) -> ProgramResult {
    rollup::accept_return::<Marker, _>(id, accounts, data, |_| Ok(()))
}

type Handler = for<'a> fn(&'a Address, &'a [AccountView<'a>], &'a [u8]) -> ProgramResult;

fn player_bytes(score: u64, owner: &Address) -> (Address, Vec<u8>) {
    let (address, bump) = pda::find_program_address(&[SEED, OWNER.as_array()], &PROGRAM);
    let mut data = vec![0; Player::LEN];
    data[..4].copy_from_slice(&7i32.to_le_bytes());
    data[4..8].copy_from_slice(&(-3i32).to_le_bytes());
    data[8..16].copy_from_slice(&score.to_le_bytes());
    data[16..48].copy_from_slice(owner.as_array());
    write_seed_bump::<Player>(&mut data, Some(bump)).unwrap();
    write_created_header::<Player>(&mut data).unwrap();
    (address, data)
}

fn marker_bytes(owner: &Address) -> (Address, Vec<u8>) {
    let (address, _) = pda::find_program_address(&[SEED, OWNER.as_array()], &PROGRAM);
    let mut data = vec![0; Marker::LEN];
    data[..8].copy_from_slice(&41u64.to_le_bytes());
    data[8..40].copy_from_slice(owner.as_array());
    write_created_header::<Marker>(&mut data).unwrap();
    (address, data)
}

struct Return {
    data: Vec<u8>,
    rows: Vec<AccountFixture>,
}

fn returning(address: Address, settled: &[u8], buffered: bool) -> Return {
    let (state, bump) = pda::find_program_address(
        &[b"delegation-state", address.as_array()],
        &rollup::DELEGATION_PROGRAM,
    );
    let mut data = rollup::RETURN_DISCRIMINATOR.to_vec();
    data.push(bump);
    let mut rows =
        vec![
            AccountFixture::with_data(address, PROGRAM, 1_000_000, vec![0; settled.len()])
                .writable(),
        ];
    if buffered {
        let mut held = vec![0xAA; 40];
        held.extend_from_slice(settled);
        data.extend_from_slice(&40u32.to_le_bytes());
        data.extend_from_slice(&(settled.len() as u32).to_le_bytes());
        rows.push(AccountFixture::new(state, rollup::DELEGATION_PROGRAM, 1_000_000, 0).signer());
        rows.push(AccountFixture::with_data(
            BUFFER,
            rollup::DELEGATION_PROGRAM,
            1_000_000,
            held,
        ));
    } else {
        rows.push(
            AccountFixture::with_data(
                state,
                rollup::DELEGATION_PROGRAM,
                1_000_000,
                settled.to_vec(),
            )
            .signer(),
        );
    }
    rows.push(AccountFixture::new(
        VAULT,
        rollup::DELEGATION_PROGRAM,
        1_000_000,
        0,
    ));
    Return { data, rows }
}

fn run(handler: Handler, call: &Return) -> ProcessResult {
    HopperSvm::new().process_instruction(PROGRAM, &call.data, &call.rows, handler)
}

fn accepted(handler: Handler, call: &Return, settled: &[u8]) {
    let result = run(handler, call);
    result.program_result.unwrap();
    assert_eq!(result.resulting_accounts[0].data, settled);
}

fn refused(handler: Handler, call: &Return) -> ProgramError {
    let result = run(handler, call);
    assert!(result.resulting_accounts[0].data.iter().all(|b| *b == 0));
    result.program_result.unwrap_err()
}

#[test]
fn settled_bytes_are_copied_from_the_state_or_a_buffer_range() {
    let (address, settled) = player_bytes(500, &OWNER);
    accepted(
        settle_player,
        &returning(address, &settled, false),
        &settled,
    );
    accepted(settle_player, &returning(address, &settled, true), &settled);
    let (address, settled) = marker_bytes(&OWNER);
    accepted(
        settle_marker,
        &returning(address, &settled, false),
        &settled,
    );
    accepted(settle_marker, &returning(address, &settled, true), &settled);
}

#[test]
fn bytes_that_derive_the_address_cannot_change_away() {
    let (address, settled) = player_bytes(500, &OTHER);
    assert_eq!(
        refused(settle_player, &returning(address, &settled, false)),
        ProgramError::InvalidSeeds
    );
    let (address, settled) = marker_bytes(&OTHER);
    assert_eq!(
        refused(settle_marker, &returning(address, &settled, true)),
        ProgramError::InvalidSeeds
    );
    let (address, mut settled) = player_bytes(500, &OWNER);
    settled[Player::LEN - 2] ^= 1;
    refused(settle_player, &returning(address, &settled, false));
    settled[Player::LEN - 2] = 0;
    assert_eq!(
        refused(settle_player, &returning(address, &settled, false)),
        ProgramError::InvalidSeeds
    );
}

#[test]
fn layout_identity_and_rules_gate_the_copy() {
    let (address, settled) = player_bytes(1_000_001, &OWNER);
    refused(settle_player, &returning(address, &settled, false));
    let (address, mut settled) = player_bytes(500, &OWNER);
    *settled.last_mut().unwrap() = 0;
    refused(settle_player, &returning(address, &settled, false));
    let (address, settled) = marker_bytes(&OWNER);
    let mut wrong = settled.clone();
    *wrong.last_mut().unwrap() ^= 0x40;
    refused(settle_marker, &returning(address, &wrong, false));
    let mut longer = settled;
    longer.push(0);
    refused(settle_marker, &returning(address, &longer, false));
}

#[test]
fn only_the_delegation_program_can_return_an_account() {
    let (address, settled) = player_bytes(500, &OWNER);
    let mut call = returning(address, &settled, false);
    call.rows[1].is_signer = false;
    refused(settle_player, &call);

    let mut call = returning(address, &settled, false);
    call.rows[1].owner = PROGRAM;
    refused(settle_player, &call);

    let (state, bump) = pda::find_program_address(
        &[b"delegation-state", OTHER.as_array()],
        &rollup::DELEGATION_PROGRAM,
    );
    let mut call = returning(address, &settled, false);
    call.rows[1].address = state;
    call.data[8] = bump;
    refused(settle_player, &call);

    let mut call = returning(address, &settled, false);
    call.data[8] = call.data[8].wrapping_sub(1);
    refused(settle_player, &call);
}

#[test]
fn malformed_calls_and_targets_are_refused() {
    let (address, settled) = player_bytes(500, &OWNER);
    let mut call = returning(address, &settled, false);
    call.data[0] ^= 1;
    assert_eq!(
        refused(settle_player, &call),
        ProgramError::InvalidInstructionData
    );
    let mut call = returning(address, &settled, false);
    call.data.push(0);
    refused(settle_player, &call);

    let mut call = returning(address, &settled, true);
    call.data[9..13].copy_from_slice(&u32::MAX.to_le_bytes());
    refused(settle_player, &call);
    let mut call = returning(address, &settled, true);
    call.rows.truncate(2);
    refused(settle_player, &call);

    let mut call = returning(address, &settled, false);
    call.rows[0].owner = ZERO;
    refused(settle_player, &call);
    let mut call = returning(address, &settled, false);
    call.rows[0].is_writable = false;
    refused(settle_player, &call);
    let mut call = returning(address, &settled, false);
    call.rows[0].data.push(0);
    let result = run(settle_player, &call);
    assert!(result.program_result.is_err());
}

#[test]
fn settled_value_replays_off_chain() {
    let (address, settled) = player_bytes(500, &OWNER);
    let player = rollup::settled_value::<Player>(&settled, &address, &PROGRAM).unwrap();
    assert_eq!(player.score.get(), 500);
    assert!(rollup::settled_value::<Player>(&settled, &OTHER, &PROGRAM).is_err());
    assert!(rollup::is_return(&rollup::RETURN_DISCRIMINATOR));
    assert!(!rollup::is_return(&rollup::RETURN_DISCRIMINATOR[..7]));
}
