#![cfg(feature = "proc-macros")]
//! Changing the length of a held account.
//!
//! Two rules. Growth paid with `grow_paid_by` costs the payer the rent of
//! the bytes added, whatever the account holds. And an account with no
//! header is loaded at one exact length, so no call changes that length.

use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm, ProcessResult};

/// A jar that counts the lamports it holds for its users.
#[account(discriminator = 1)]
pub struct Jar {
    pub balance: u64,
}

/// Nothing stored names this layout. Its address does.
#[account(tag0, discriminator = 1, bind = b"slot")]
pub struct Slot {
    #[bump]
    pub bump: u8,
    pub count: u64,
}

#[derive(Accounts)]
pub struct Grow<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    pub jar: StateMut<'info, Jar>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Stretch<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    #[account(seeds = [Slot::BOUND_SEED, payer], bump = stored)]
    pub slot: StateMut<'info, Slot>,
    pub system_program: Program<'info, System>,
}

const ROOM: usize = 8;

#[program(entrypoint = false)]
mod resize_program {
    use super::*;

    #[instruction(0)]
    pub fn grow(ctx: Ctx<Grow>) -> ProgramResult {
        let payer = ctx.accounts.payer.as_account();
        ctx.accounts.jar.grow_paid_by(Jar::LEN + ROOM, payer)
    }

    #[instruction(1)]
    pub fn grow_from_what_it_holds(ctx: Ctx<Grow>) -> ProgramResult {
        let payer = ctx.accounts.payer.as_account();
        ctx.accounts.jar.resize_paid_by(Jar::LEN + ROOM, payer)
    }

    #[instruction(2)]
    pub fn stretch(ctx: Ctx<Stretch>) -> ProgramResult {
        ctx.accounts.slot.resize(Slot::LEN + 1)
    }

    #[instruction(3)]
    pub fn stretch_paid(ctx: Ctx<Stretch>) -> ProgramResult {
        let payer = ctx.accounts.payer.as_account();
        ctx.accounts.slot.resize_paid_by(Slot::LEN + 1, payer)
    }

    #[instruction(4)]
    pub fn stretch_grown(ctx: Ctx<Stretch>) -> ProgramResult {
        let payer = ctx.accounts.payer.as_account();
        ctx.accounts.slot.grow_paid_by(Slot::LEN + 1, payer)
    }

    #[instruction(5)]
    pub fn same_length(ctx: Ctx<Stretch>) -> ProgramResult {
        ctx.accounts.slot.resize(Slot::LEN)?;
        ctx.accounts.slot.count.checked_add_assign(1)
    }
}

const PROGRAM_ID: Address = Address::new_from_array([9u8; 32]);
const PAYER: Address = Address::new_from_array([1u8; 32]);
const JAR: Address = Address::new_from_array([2u8; 32]);
const SYSTEM: Address = Address::new_from_array([0u8; 32]);
const WALLET: u64 = 1_000_000_000;
const HELD: u64 = 5_000_000;

fn drive<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    let mut ctx = Context::new(program_id, accounts, instruction_data);
    resize_program::process_instruction(&mut ctx)
}

fn rent(len: usize) -> u64 {
    hopper::hopper_runtime::rent::minimum_balance(len)
}

fn system() -> AccountFixture {
    AccountFixture::new(SYSTEM, SYSTEM, 1, 0).executable()
}

fn jar(instruction: u8) -> ProcessResult {
    let mut data = vec![0u8; Jar::LEN];
    hopper::layout::init_header::<Jar>(&mut data).unwrap();
    let body = <Jar as hopper::layout::LayoutContract>::TYPE_OFFSET;
    data[body..body + 8].copy_from_slice(&HELD.to_le_bytes());
    let accounts = [
        AccountFixture::new(PAYER, SYSTEM, WALLET, 0)
            .signer()
            .writable(),
        AccountFixture::with_data(JAR, PROGRAM_ID, rent(Jar::LEN) + HELD, data).writable(),
        system(),
    ];
    HopperSvm::new().process_instruction(PROGRAM_ID, &[instruction], &accounts, drive)
}

fn slot(instruction: u8) -> ProcessResult {
    let (address, bump) =
        hopper::pda::find_program_address(&[Slot::BOUND_SEED, PAYER.as_array()], &PROGRAM_ID);
    let mut data = vec![0u8; Slot::LEN];
    data[0] = bump;
    let accounts = [
        AccountFixture::new(PAYER, SYSTEM, WALLET, 0)
            .signer()
            .writable(),
        AccountFixture::with_data(address, PROGRAM_ID, rent(Slot::LEN) + HELD, data).writable(),
        system(),
    ];
    HopperSvm::new().process_instruction(PROGRAM_ID, &[instruction], &accounts, drive)
}

#[test]
fn growth_is_paid_for_by_the_payer_and_not_by_what_the_account_holds() {
    let added = rent(Jar::LEN + ROOM) - rent(Jar::LEN);
    assert!(added > 0 && added < HELD);

    let grown = jar(0);
    assert_eq!(grown.program_result, Ok(()));
    assert_eq!(grown.resulting_accounts[1].data.len(), Jar::LEN + ROOM);
    assert_eq!(grown.resulting_accounts[0].lamports, WALLET - added);
    // Rent at the new length and the whole balance, both still there.
    assert_eq!(
        grown.resulting_accounts[1].lamports,
        rent(Jar::LEN + ROOM) + HELD
    );

    // The other call asks only for what the account is short of. This
    // account holds more than the new rent, so its users would pay.
    let taken = jar(1);
    assert_eq!(taken.program_result, Ok(()));
    assert_eq!(taken.resulting_accounts[0].lamports, WALLET);
    assert_eq!(
        taken.resulting_accounts[1].lamports,
        rent(Jar::LEN + ROOM) + HELD - added
    );
}

#[test]
fn an_account_with_no_header_keeps_its_length() {
    for instruction in [2, 3, 4] {
        let refused = slot(instruction);
        assert_eq!(
            refused.program_result,
            Err(ProgramError::InvalidRealloc),
            "instruction {instruction}"
        );
        assert_eq!(refused.resulting_accounts[1].data.len(), Slot::LEN);
        assert_eq!(refused.resulting_accounts[0].lamports, WALLET);
    }
    // Asking for the length it has is no change, and the hold survives it.
    let kept = slot(5);
    assert_eq!(kept.program_result, Ok(()));
    assert_eq!(&kept.resulting_accounts[1].data[1..9], &1u64.to_le_bytes());
}
