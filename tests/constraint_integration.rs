//! `constraint = <expression>` names the context's accounts.
//!
//! A canal lock charges a toll. The purse that pays has to hold the toll,
//! and it may not be the keeper's own wallet. The till has to be the one the
//! signing keeper keeps. Each of those is one `constraint`, written with the
//! field names of the context, the way a seed list writes them: a field is
//! that account, as a `&AccountView`.
//!
//! The expressions cover the forms that have to resolve. A field names
//! itself. It names a field declared after it. It reads an instruction
//! argument. It loads a layout through the account and reads a field of it.
//! And a member of that layout is called `keeper`, like a field of the
//! context, without being taken for the account.

#![cfg(feature = "proc-macros")]

use hopper::ix::Built;
use hopper::layout::{write_header, HEADER_LEN};
use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm, ProcessResult};

#[hopper::error_code]
pub enum CanalError {
    CannotPayTheToll = 6_500,
    TheKeeperPays = 6_501,
    NotThisKeepersTill = 6_502,
}

/// What a lock has taken.
#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 61, version = 1)]
pub struct Till {
    pub keeper: Address,
    pub passages: WireU64,
}

#[derive(Accounts)]
#[instruction(toll: u64)]
pub struct Pass<'info> {
    pub keeper: Signer<'info>,

    // The second rule mentions `keeper` only as a member of the till. The
    // keeper's account is not what it compares.
    #[account(
        mut,
        constraint = purse.lamports() >= toll @ CanalError::CannotPayTheToll,
        constraint = purse.address() != &till.load::<Till>()?.keeper @ CanalError::TheKeeperPays,
    )]
    pub purse: UncheckedAccount<'info>,

    // Here it is both: the till's member, and the account that signed.
    #[account(
        constraint = till.load::<Till>()?.keeper == *keeper.address()
            @ CanalError::NotThisKeepersTill,
    )]
    pub till: StateMut<'info, Till>,
}

#[program(entrypoint = false)]
mod canal {
    use super::*;

    #[instruction(0, ctx_args = 1)]
    pub fn pass(ctx: Ctx<Pass>, toll: u64) -> ProgramResult {
        let _ = toll;
        ctx.accounts.till.passages.checked_add_assign(1)
    }
}

const PROGRAM_ID: Address = Address::new([9; 32]);
const SYSTEM: Address = Address::new([0; 32]);
const KEEPER: Address = Address::new([1; 32]);
const PURSE: Address = Address::new([2; 32]);
const TILL: Address = Address::new([3; 32]);
const OTHER_TILL: Address = Address::new([4; 32]);
const PURSES_TILL: Address = Address::new([5; 32]);
const BODY: usize = HEADER_LEN;

fn drive<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    canal::process_instruction(&mut Context::new(program_id, accounts, instruction_data))
}

fn till_at(address: Address, keeper: Address) -> AccountFixture {
    let mut data = vec![0u8; Till::LEN];
    write_header(&mut data, Till::DISC, Till::VERSION, &Till::LAYOUT_ID).unwrap();
    data[BODY..BODY + 32].copy_from_slice(keeper.as_array());
    AccountFixture::with_data(address, PROGRAM_ID, 1_000_000, data)
}

fn pass(till: Address, toll: u64) -> ProcessResult {
    let instruction: Built<3, 9> = canal::ix::pass(
        &PROGRAM_ID,
        PassKeys {
            keeper: KEEPER,
            purse: PURSE,
            till,
        },
        toll,
    );
    let accounts = [
        AccountFixture::new(KEEPER, SYSTEM, 1_000_000, 0),
        AccountFixture::new(PURSE, SYSTEM, 500, 0),
        till_at(TILL, KEEPER),
        // A till somebody else keeps.
        till_at(OTHER_TILL, Address::new([7; 32])),
        // A till kept by the purse that is paying.
        till_at(PURSES_TILL, PURSE),
    ];
    HopperSvm::new().process_built(&instruction, &accounts, drive)
}

fn passages(result: &ProcessResult) -> u64 {
    let data = &result.resulting_accounts[2].data;
    u64::from_le_bytes(data[BODY + 32..BODY + 40].try_into().unwrap())
}

#[test]
fn every_rule_holds_and_the_handler_runs() {
    let result = pass(TILL, 500);
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(passages(&result), 1);
}

#[test]
fn a_rule_reads_its_own_account_and_an_instruction_argument() {
    // The purse holds 500.
    let result = pass(TILL, 501);
    assert_eq!(
        result.program_result,
        Err(CanalError::CannotPayTheToll.into())
    );
    assert_eq!(passages(&result), 0);
}

#[test]
fn a_rule_reads_an_account_declared_after_its_own() {
    // The purse's rule loads the till, which comes later in the context.
    let result = pass(PURSES_TILL, 100);
    assert_eq!(result.program_result, Err(CanalError::TheKeeperPays.into()));
}

#[test]
fn a_rule_compares_a_stored_address_with_the_account_of_the_same_name() {
    let result = pass(OTHER_TILL, 100);
    assert_eq!(
        result.program_result,
        Err(CanalError::NotThisKeepersTill.into())
    );
}

#[test]
fn the_context_lists_each_rule() {
    let described = Pass::VALIDATION_CHECKS.join("\n");
    assert!(
        described.contains("(purse) custom constraint #1 must hold"),
        "{described}"
    );
    assert!(
        described.contains("(till) custom constraint #0 must hold"),
        "{described}"
    );
}
