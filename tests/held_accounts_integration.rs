//! Held accounts through a real dispatcher: a `StateMut` field that signs a
//! CPI, receives lamports from one, and is closed after the handler.
//!
//! The unit tests in `hopper-runtime` cover the borrow byte. This file
//! drives a `#[program]` module end to end, so it also proves the generated
//! code borrow-checks: `lend` and `lend_mut` take `&mut` on one field of
//! `ctx.accounts` while their closures use the others, and the dispatcher
//! reaches `close_held(ctx)` after the bound context moved into the handler.
//!
//! Handlers reach their context's checks two ways here. Most have a copy of
//! their own. `sign_writable`, `tip_without_lending` and `shut_and_fail`
//! are marked `shared_bind` and call the one copy the context keeps for
//! everyone else. A held account has to behave the same under both.

#![cfg(feature = "proc-macros")]

use hopper::layout::write_header;
use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm, ProcessResult};

#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 3, version = 1)]
pub struct Till {
    pub taken: WireU64,
    pub tips: WireU64,
}

#[derive(Accounts)]
pub struct Work<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    pub till: StateMut<'info, Till>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Shut<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    #[account(close = payer)]
    pub till: StateMut<'info, Till>,
}

/// A held PDA and a plain PDA, each with its seeds written once.
#[derive(Accounts)]
#[instruction(lane: u16, till_bump: u8, drawer_bump: u8)]
pub struct Sign<'info> {
    pub payer: Signer<'info>,
    #[account(
        seeds = [b"till", payer.address().as_array(), &lane.to_le_bytes()],
        bump = till_bump,
    )]
    pub till: StateMut<'info, Till>,
    #[account(seeds = [b"drawer", till.address().as_array()], bump = drawer_bump)]
    pub drawer: UncheckedAccount<'info>,
}

const LEDGER_PROGRAM: Address = Address::new_from_array([0x77; 32]);

/// The same CPI, signed with whatever signer array the context hands over.
fn note_signed(
    account: &AccountView<'_>,
    signers: &[hopper::cpi::Signer<'_, '_>; 1],
) -> ProgramResult {
    let metas = [hopper::cpi::InstructionAccount::new(
        account.address(),
        false,
        true,
    )];
    let instruction = hopper::cpi::InstructionView {
        program_id: &LEDGER_PROGRAM,
        data: &[1],
        accounts: &metas,
    };
    hopper::cpi::invoke_signed(&instruction, &[account], signers)
}

/// Every seed a signer carries, joined, so a test can compare bytes.
fn seed_bytes(signers: &[hopper::cpi::Signer<'_, '_>; 1]) -> std::vec::Vec<std::vec::Vec<u8>> {
    signers[0]
        .seeds()
        .iter()
        .map(|seed| seed.to_vec())
        .collect()
}

std::thread_local! {
    static SEEN_SEEDS: std::cell::RefCell<std::vec::Vec<std::vec::Vec<std::vec::Vec<u8>>>> =
        const { std::cell::RefCell::new(std::vec::Vec::new()) };
}

/// A CPI to another program that names the till once, as a signer.
fn note_in_ledger(till: &AccountView<'_>, writable: bool, bump: u8) -> ProgramResult {
    let metas = [hopper::cpi::InstructionAccount::new(
        till.address(),
        writable,
        true,
    )];
    let instruction = hopper::cpi::InstructionView {
        program_id: &LEDGER_PROGRAM,
        data: &[1],
        accounts: &metas,
    };
    let bump = [bump];
    let seeds = hopper::seeds!(b"till", &bump);
    hopper::cpi::invoke_signed(&instruction, &[till], &[hopper::cpi::Signer::from(&seeds)])
}

#[program(entrypoint = false)]
mod till_program {
    use super::*;

    /// The till signs a CPI that names it read-only, between two writes.
    #[instruction(0)]
    pub fn sign(ctx: Ctx<Work>) -> ProgramResult {
        ctx.accounts.till.taken.checked_add_assign(1)?;
        let seen = ctx.accounts.till.lend(|till, state| {
            note_in_ledger(till, false, 254)?;
            Ok::<u64, ProgramError>(state.taken.get())
        })?;
        ctx.accounts.till.taken.checked_add_assign(seen)
    }

    /// Read-only is all `lend` grants: the same CPI with a writable meta.
    #[instruction(1, shared_bind)]
    pub fn sign_writable(ctx: Ctx<Work>) -> ProgramResult {
        ctx.accounts
            .till
            .lend(|till, _| note_in_ledger(till, true, 254))
    }

    /// The System Program credits the till, then the till records it.
    #[instruction(2)]
    pub fn tip(ctx: Ctx<Work>, lamports: u64) -> ProgramResult {
        let payer = ctx.accounts.payer.as_account();
        ctx.accounts.till.lend_mut(|till| {
            hopper::system::Transfer {
                from: payer,
                to: till,
                lamports,
            }
            .invoke()
        })?;
        ctx.accounts.till.tips.checked_add_assign(lamports)
    }

    /// The same transfer without lending: the till is still held.
    #[instruction(3, shared_bind)]
    pub fn tip_without_lending(ctx: Ctx<Work>, lamports: u64) -> ProgramResult {
        hopper::system::Transfer {
            from: ctx.accounts.payer.as_account(),
            to: ctx.accounts.till.as_account(),
            lamports,
        }
        .invoke()
    }

    /// A borrow of the till that outlives the closure it was taken in.
    #[instruction(4)]
    pub fn keep_a_borrow(ctx: Ctx<Work>) -> ProgramResult {
        let mut kept = None;
        ctx.accounts.till.lend_mut(|till| {
            kept = Some(till.try_borrow());
        });
        drop(kept);
        Ok(())
    }

    /// Both PDAs sign with the seeds their fields declare. The held one is
    /// lent for its CPI and written again afterwards.
    #[instruction(7, ctx_args = 3)]
    pub fn sign_with_declared_seeds(
        ctx: Ctx<Sign>,
        lane: u16,
        till_bump: u8,
        drawer_bump: u8,
    ) -> ProgramResult {
        let drawer = ctx.accounts.drawer.as_account();
        ctx.sign_as_drawer(lane, till_bump, drawer_bump, |signers| {
            SEEN_SEEDS.with(|seen| seen.borrow_mut().push(seed_bytes(signers)));
            note_signed(drawer, signers)
        })?;
        let taken = ctx.sign_as_till(lane, till_bump, drawer_bump, |till, state, signers| {
            SEEN_SEEDS.with(|seen| seen.borrow_mut().push(seed_bytes(signers)));
            note_signed(till, signers)?;
            Ok(state.taken.get())
        })?;
        ctx.accounts.till.taken.set(taken + 40);
        Ok(())
    }

    /// `close = payer` runs after this returns `Ok`.
    #[instruction(5)]
    pub fn shut(ctx: Ctx<Shut>) -> ProgramResult {
        ctx.accounts.till.taken.set(9);
        Ok(())
    }

    /// A failed handler closes nothing.
    #[instruction(6, shared_bind = true)]
    pub fn shut_and_fail(ctx: Ctx<Shut>) -> ProgramResult {
        ctx.accounts.till.taken.set(9);
        Err(ProgramError::Custom(7))
    }
}

const PROGRAM_ID: Address = Address::new_from_array([9u8; 32]);
const PAYER: Address = Address::new_from_array([1u8; 32]);
const TILL: Address = Address::new_from_array([2u8; 32]);
const SYSTEM: Address = Address::new_from_array([0u8; 32]);
const PAYER_LAMPORTS: u64 = 5_000_000;
const TILL_LAMPORTS: u64 = 1_000_000;
const BODY: usize = 16;

fn drive<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    let mut ctx = Context::new(program_id, accounts, instruction_data);
    till_program::process_instruction(&mut ctx)
}

fn run(data: &[u8], with_system_program: bool) -> ProcessResult {
    let mut till = vec![0u8; Till::LEN];
    write_header(&mut till, Till::DISC, Till::VERSION, &Till::LAYOUT_ID).unwrap();
    let mut accounts = vec![
        AccountFixture::new(PAYER, SYSTEM, PAYER_LAMPORTS, 0)
            .signer()
            .writable(),
        AccountFixture::with_data(TILL, PROGRAM_ID, TILL_LAMPORTS, till).writable(),
    ];
    if with_system_program {
        accounts.push(AccountFixture::new(SYSTEM, SYSTEM, 1, 0).executable());
    }
    HopperSvm::new().process_instruction(PROGRAM_ID, data, &accounts, drive)
}

fn word(result: &ProcessResult, account: usize, offset: usize) -> u64 {
    let data = &result.resulting_accounts[account].data;
    u64::from_le_bytes(data[offset..offset + 8].try_into().unwrap())
}

fn with_amount(disc: u8, amount: u64) -> std::vec::Vec<u8> {
    let mut data = vec![disc];
    data.extend_from_slice(&amount.to_le_bytes());
    data
}

#[test]
fn a_held_account_signs_a_cpi_between_two_writes() {
    let result = run(&[0], true);
    assert_eq!(result.program_result, Ok(()));
    // One before the CPI, then the value the closure read back.
    assert_eq!(word(&result, 1, BODY), 2);
}

#[test]
fn lending_grants_read_only_and_no_more() {
    let result = run(&[1], true);
    assert_eq!(
        result.program_result,
        Err(ProgramError::AccountBorrowFailed)
    );
}

#[test]
fn a_held_account_receives_lamports_from_a_cpi_and_records_them() {
    let result = run(&with_amount(2, 4_200), true);
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(
        result.resulting_accounts[0].lamports,
        PAYER_LAMPORTS - 4_200
    );
    assert_eq!(result.resulting_accounts[1].lamports, TILL_LAMPORTS + 4_200);
    assert_eq!(word(&result, 1, BODY + 8), 4_200);
}

#[test]
fn a_writable_cpi_is_refused_while_the_account_is_held() {
    let result = run(&with_amount(3, 4_200), true);
    assert_eq!(
        result.program_result,
        Err(ProgramError::AccountBorrowFailed)
    );
    assert_eq!(result.resulting_accounts[1].lamports, TILL_LAMPORTS);
}

#[test]
#[should_panic(expected = "released with lend_mut")]
fn a_borrow_that_outlives_the_closure_ends_the_instruction() {
    let _ = run(&[4], true);
}

#[test]
fn a_held_account_is_closed_after_the_handler_returns_ok() {
    const {
        assert!(Shut::CLOSES_HELD);
        assert!(!Work::CLOSES_HELD);
    }
    let result = run(&[5], false);
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(result.resulting_accounts[1].lamports, 0);
    assert_eq!(
        result.resulting_accounts[0].lamports,
        PAYER_LAMPORTS + TILL_LAMPORTS
    );
    // Nothing of the layout is left to load.
    let data = &result.resulting_accounts[1].data;
    assert!(
        data.len() < Till::LEN || data[0] != Till::DISC,
        "the closed account still reads as a Till: {data:?}"
    );
}

#[test]
fn a_failed_handler_closes_nothing() {
    let result = run(&[6], false);
    assert_eq!(result.program_result, Err(ProgramError::Custom(7)));
    assert_eq!(result.resulting_accounts[1].lamports, TILL_LAMPORTS);
    assert_eq!(result.resulting_accounts[0].lamports, PAYER_LAMPORTS);
}

#[test]
fn a_pda_signs_with_the_seeds_its_field_declares() {
    let mut till = vec![0u8; Till::LEN];
    write_header(&mut till, Till::DISC, Till::VERSION, &Till::LAYOUT_ID).unwrap();
    till[BODY..BODY + 8].copy_from_slice(&2u64.to_le_bytes());

    // The addresses and bumps the two fields' seeds derive under this
    // program.
    let lane = 0x0304u16;
    let (till_address, till_bump) = hopper::pda::find_program_address(
        &[b"till", PAYER.as_array(), &lane.to_le_bytes()],
        &PROGRAM_ID,
    );
    let (drawer_address, drawer_bump) =
        hopper::pda::find_program_address(&[b"drawer", till_address.as_array()], &PROGRAM_ID);

    let accounts = [
        AccountFixture::new(PAYER, SYSTEM, PAYER_LAMPORTS, 0).signer(),
        AccountFixture::with_data(till_address, PROGRAM_ID, TILL_LAMPORTS, till).writable(),
        AccountFixture::new(drawer_address, SYSTEM, 0, 0),
    ];
    let mut data = vec![7u8];
    data.extend_from_slice(&lane.to_le_bytes());
    data.extend_from_slice(&[till_bump, drawer_bump]);

    SEEN_SEEDS.with(|seen| seen.borrow_mut().clear());
    let result = HopperSvm::new().process_instruction(PROGRAM_ID, &data, &accounts, drive);
    assert_eq!(result.program_result, Ok(()));
    // The held account was written after it signed.
    assert_eq!(word(&result, 1, BODY), 42);

    let seen = SEEN_SEEDS.with(|seen| seen.borrow().clone());
    assert_eq!(seen.len(), 2);
    assert_eq!(
        seen[0],
        [
            b"drawer".to_vec(),
            till_address.as_array().to_vec(),
            std::vec![drawer_bump],
        ]
    );
    assert_eq!(
        seen[1],
        [
            b"till".to_vec(),
            PAYER.as_array().to_vec(),
            lane.to_le_bytes().to_vec(),
            std::vec![till_bump],
        ]
    );
}
