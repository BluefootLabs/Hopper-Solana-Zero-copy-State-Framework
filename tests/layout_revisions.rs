#![cfg(all(feature = "proc-macros", not(feature = "legacy-disc-5d")))]
//! A layout that grows by revisions.
//!
//! A field marked `#[since(N)]` arrived in revision `N`. It is stored
//! after everything the first revision wrote and before the final tag,
//! so the account's length says which revision wrote it and the tag is
//! its last byte at every length. These tests hold the lengths the macro
//! declares, the lengths the layout check takes, the length creation
//! makes, and the generated accessors on accounts of each revision.

use hopper::hopper_runtime::layout::{
    check_tag0, write_created_header, FixedSpace, LayoutContract,
};
use hopper::hopper_runtime::rent::minimum_balance;
use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm, ProcessResult};

pub const SEED: &[u8] = b"berth";
pub const DOCK_SEED: &[u8] = b"dock";
pub const PIER_WORD: &[u8] = b"pier";

#[account(tag0, seeds = [SEED, keeper: Address], any_bump)]
pub struct Berth {
    pub calls: u64,
    /// The class of ship the berth takes.
    #[since(2)]
    pub class: u8,
    /// Whether the berth is closed to new calls.
    #[since(2)]
    pub sealed: bool,
    /// The deepest draft it takes.
    #[since(3)]
    pub draft: u64,
}

/// Keeps the bump it was created with before the tag, so it can sign.
#[account(tag0, keep_bump, seeds = [DOCK_SEED, keeper: Address], any_bump)]
pub struct Dock {
    pub calls: u64,
    #[since(2)]
    pub cranes: u16,
}

/// A managed layout: the macro picks the form, and every access proves
/// the address the account was created at.
#[hopper::managed::account(seeds = [PIER_WORD, keeper: Address], any_bump)]
pub struct Pier {
    pub ships: u64,
    #[since(2)]
    pub cranes: u16,
}

#[derive(Accounts)]
pub struct Look<'info> {
    pub keeper: Signer<'info>,
    #[account(seeds = [SEED, keeper])]
    pub berth: StateMut<'info, Berth>,
}

#[derive(Accounts)]
pub struct Peek<'info> {
    pub keeper: Signer<'info>,
    #[account(seeds = [SEED, keeper])]
    pub berth: State<'info, Berth>,
}

#[derive(Accounts)]
pub struct Fit<'info> {
    #[account(mut)]
    pub keeper: Signer<'info>,
    #[account(seeds = [SEED, keeper])]
    pub berth: StateMut<'info, Berth>,
    pub system_program: Program<'info, System>,
}

#[program(entrypoint = false)]
mod berth_program {
    use super::*;

    /// Refuse unless the three late fields read as given.
    #[instruction(0)]
    pub fn expect(ctx: Ctx<Look>, class: u8, sealed: u8, draft: u64) -> ProgramResult {
        let berth = &ctx.accounts.berth;
        require!(berth.class() == class, ProgramError::Custom(1));
        require!(berth.sealed() == (sealed != 0), ProgramError::Custom(2));
        require!(berth.draft() == draft, ProgramError::Custom(3));
        Ok(())
    }

    /// Write the second revision's fields on an account that has them.
    #[instruction(1)]
    pub fn class(ctx: Ctx<Look>, class: u8) -> ProgramResult {
        ctx.accounts.berth.set_class(class)?;
        ctx.accounts.berth.set_sealed(true)
    }

    /// Write the third revision's field on an account that has it.
    #[instruction(2)]
    pub fn draft(ctx: Ctx<Look>, draft: u64) -> ProgramResult {
        ctx.accounts.berth.set_draft(draft)
    }

    /// Write it on any account: an older one grows first.
    #[instruction(3)]
    pub fn draft_paid(ctx: Ctx<Fit>, draft: u64) -> ProgramResult {
        let payer = ctx.accounts.keeper.as_account();
        ctx.accounts.berth.set_draft_paid_by(draft, payer)?;
        ctx.accounts.berth.calls.checked_add_assign(1)
    }

    /// Receive lamports, growing to the newest revision on the way.
    #[instruction(4)]
    pub fn moor(ctx: Ctx<Fit>, lamports: u64) -> ProgramResult {
        let from = ctx.accounts.keeper.as_account();
        ctx.accounts
            .berth
            .receive_system_transfer_growing(from, lamports, Berth::NEWEST_LEN)
    }

    /// Grow to a length that is no revision of the layout.
    #[instruction(5)]
    pub fn stretch(ctx: Ctx<Fit>) -> ProgramResult {
        let payer = ctx.accounts.keeper.as_account();
        ctx.accounts
            .berth
            .grow_paid_by(Berth::NEWEST_LEN + 1, payer)
    }

    /// The same check as `expect`, on an account held for reading.
    #[instruction(6)]
    pub fn read(ctx: Ctx<Peek>, class: u8, sealed: u8, draft: u64) -> ProgramResult {
        let berth = &ctx.accounts.berth;
        require!(berth.class() == class, ProgramError::Custom(1));
        require!(berth.sealed() == (sealed != 0), ProgramError::Custom(2));
        require!(berth.draft() == draft, ProgramError::Custom(3));
        Ok(())
    }
}

const PROGRAM_ID: Address = Address::new_from_array([9u8; 32]);
const KEEPER: Address = Address::new_from_array([1u8; 32]);
const BERTH: Address = Address::new_from_array([2u8; 32]);
const SYSTEM: Address = Address::new_from_array([0u8; 32]);
const KEEPER_LAMPORTS: u64 = 5_000_000;
const DRAFT: u64 = 0x0102_0304_0506_0708;

fn drive<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    let mut ctx = Context::new(program_id, accounts, instruction_data);
    berth_program::process_instruction(&mut ctx)
}

/// An account `len` bytes long: what creation stamped, zeros for the
/// fields of the later revisions, and the tag last.
fn berth(len: usize) -> std::vec::Vec<u8> {
    let mut data = vec![0u8; Berth::LEN];
    write_created_header::<Berth>(&mut data).unwrap();
    data[8..40].copy_from_slice(KEEPER.as_array());
    let tag = data.pop().unwrap();
    data.resize(len - 1, 0);
    data.push(tag);
    data
}

/// A second-revision account with both of its fields set.
fn second() -> std::vec::Vec<u8> {
    let mut data = berth(43);
    data[40] = 4;
    data[41] = 1;
    data
}

fn run(data: &[u8], berth: std::vec::Vec<u8>, with_system_program: bool) -> ProcessResult {
    let lamports = minimum_balance(berth.len());
    let mut accounts = vec![
        AccountFixture::new(KEEPER, SYSTEM, KEEPER_LAMPORTS, 0)
            .signer()
            .writable(),
        AccountFixture::with_data(BERTH, PROGRAM_ID, lamports, berth).writable(),
    ];
    if with_system_program {
        accounts.push(AccountFixture::new(SYSTEM, SYSTEM, 1, 0).executable());
    }
    HopperSvm::new().process_instruction(PROGRAM_ID, data, &accounts, drive)
}

fn expect(disc: u8, class: u8, sealed: bool, draft: u64) -> std::vec::Vec<u8> {
    let mut data = vec![disc, class, sealed as u8];
    data.extend_from_slice(&draft.to_le_bytes());
    data
}

fn with_u64(disc: u8, value: u64) -> std::vec::Vec<u8> {
    let mut data = vec![disc];
    data.extend_from_slice(&value.to_le_bytes());
    data
}

#[test]
fn the_macro_declares_the_length_of_each_revision() {
    assert_eq!(Berth::LEN, 41);
    assert_eq!(Berth::NEWEST_LEN, 51);
    assert_eq!(<Berth as LayoutContract>::LATER_LENGTHS, [43, 51]);
    // Both spellings of what `init` creates name the newest revision.
    assert_eq!(Berth::INIT_SPACE, Berth::NEWEST_LEN);
    assert_eq!(<Berth as FixedSpace>::SPACE, Berth::NEWEST_LEN);

    for len in 41..=56 {
        let taken = check_tag0::<Berth>(&berth(len)).is_ok();
        assert_eq!(taken, [41, 43, 51].contains(&len), "length {len}");
    }
    assert!(check_tag0::<Berth>(&berth(41)[..40]).is_err());

    // The tag is the last byte. Left where the first revision put it, with
    // a longer account around it, it is a field byte.
    let mut stale = berth(41);
    stale.extend_from_slice(&[0, 0]);
    assert!(check_tag0::<Berth>(&stale).is_err());
    let tag = berth(41)[40];
    assert_eq!(berth(43)[40..], [0, 0, tag]);
}

#[test]
fn creation_makes_the_newest_revision() {
    assert_eq!(<Berth as FixedSpace>::SPACE, Berth::NEWEST_LEN);
    let mut data = vec![0u8; Berth::NEWEST_LEN];
    write_created_header::<Berth>(&mut data).unwrap();
    assert_eq!(data[Berth::NEWEST_LEN - 1], berth(41)[40]);
    assert!(data[..Berth::NEWEST_LEN - 1].iter().all(|byte| *byte == 0));
    data[8..40].copy_from_slice(KEEPER.as_array());
    check_tag0::<Berth>(&data).unwrap();

    // A length the caller gives that is no revision gets the tag where the
    // first revision has it, and the check refuses the account.
    let mut odd = vec![0u8; Berth::LEN + 1];
    write_created_header::<Berth>(&mut odd).unwrap();
    assert_eq!(odd[Berth::LEN - 1], berth(41)[40]);
    assert!(check_tag0::<Berth>(&odd).is_err());
}

#[test]
fn a_kept_bump_stays_where_the_first_revision_put_it() {
    assert_eq!(Dock::LEN, 42);
    assert_eq!(Dock::NEWEST_LEN, 44);
    let dock = |len: usize, bump: u8| {
        let mut data = vec![0u8; Dock::LEN];
        write_created_header::<Dock>(&mut data).unwrap();
        data[40] = bump;
        let tag = data.pop().unwrap();
        data.resize(len - 1, 0);
        data.push(tag);
        data
    };
    for len in [42, 44] {
        check_tag0::<Dock>(&dock(len, 254)).unwrap();
        assert_eq!(
            check_tag0::<Dock>(&dock(len, 0)),
            Err(ProgramError::InvalidSeeds),
            "length {len}"
        );
    }
    // At the newest length the byte before the tag is a field, and zero
    // there is a field's value, not a wiped bump.
    let grown = dock(44, 254);
    assert_eq!(grown[42], 0);
    check_tag0::<Dock>(&grown).unwrap();
}

#[test]
fn an_account_of_the_first_revision_reads_the_defaults() {
    let result = run(&expect(0, 0, false, 0), berth(41), false);
    assert_eq!(result.program_result, Ok(()));
    let result = run(&expect(6, 0, false, 0), berth(41), false);
    assert_eq!(result.program_result, Ok(()));

    // It has none of the later fields to write.
    for data in [vec![1, 4], with_u64(2, 9)] {
        let result = run(&data, berth(41), false);
        assert_eq!(
            result.program_result,
            Err(ProgramError::AccountDataTooSmall)
        );
        assert_eq!(result.resulting_accounts[1].data, berth(41));
    }
}

#[test]
fn an_account_of_the_second_revision_has_its_fields_and_not_the_third() {
    let result = run(&expect(0, 4, true, 0), second(), false);
    assert_eq!(result.program_result, Ok(()));
    let result = run(&expect(6, 4, true, 0), second(), false);
    assert_eq!(result.program_result, Ok(()));
    let result = run(&expect(6, 4, false, 0), second(), false);
    assert_eq!(result.program_result, Err(ProgramError::Custom(2)));

    let result = run(&[1, 6], berth(43), false);
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(result.resulting_accounts[1].data[40..42], [6, 1]);

    let result = run(&with_u64(2, 9), second(), false);
    assert_eq!(
        result.program_result,
        Err(ProgramError::AccountDataTooSmall)
    );
}

#[test]
fn a_paid_write_grows_an_older_account_to_the_newest_revision() {
    for before in [berth(41), second()] {
        let len = before.len();
        let result = run(&with_u64(3, DRAFT), before.clone(), true);
        assert_eq!(result.program_result, Ok(()), "from {len} bytes");

        let after = &result.resulting_accounts[1];
        assert_eq!(after.data.len(), Berth::NEWEST_LEN);
        // The fields and the seed the earlier revisions wrote did not
        // move, and the tag is last again.
        assert_eq!(after.data[..8], 1u64.to_le_bytes());
        assert_eq!(after.data[8..len - 1], before[8..len - 1]);
        assert!(after.data[len - 1..42].iter().all(|byte| *byte == 0));
        assert_eq!(after.data[42..50], DRAFT.to_le_bytes());
        assert_eq!(after.data[50], before[len - 1]);

        // The payer sent the rent of the bytes added and nothing else.
        let rent = minimum_balance(Berth::NEWEST_LEN) - minimum_balance(len);
        assert_eq!(after.lamports, minimum_balance(Berth::NEWEST_LEN));
        assert_eq!(
            result.resulting_accounts[0].lamports,
            KEEPER_LAMPORTS - rent
        );

        let grown = after.data.clone();
        let class = if len == 43 { 4 } else { 0 };
        let result = run(&expect(0, class, len == 43, DRAFT), grown, false);
        assert_eq!(result.program_result, Ok(()));
    }
}

#[test]
fn a_paid_write_on_the_newest_revision_moves_no_lamports() {
    let result = run(&with_u64(3, 7), berth(51), true);
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(
        result.resulting_accounts[1].data[42..50],
        7u64.to_le_bytes()
    );
    assert_eq!(result.resulting_accounts[1].lamports, minimum_balance(51));
    assert_eq!(result.resulting_accounts[0].lamports, KEEPER_LAMPORTS);

    let result = run(&with_u64(2, 8), berth(51), false);
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(
        result.resulting_accounts[1].data[42..50],
        8u64.to_le_bytes()
    );
}

#[test]
fn a_transfer_in_brings_the_newest_revision_with_it() {
    const SENT: u64 = 12_345;
    for before in [berth(41), second(), berth(51)] {
        let len = before.len();
        let result = run(&with_u64(4, SENT), before.clone(), true);
        assert_eq!(result.program_result, Ok(()), "from {len} bytes");
        let after = &result.resulting_accounts[1];
        assert_eq!(after.data.len(), Berth::NEWEST_LEN);
        assert_eq!(after.data[50], before[len - 1]);
        assert_eq!(after.data[8..len - 1], before[8..len - 1]);
        // One transfer: what was sent, and the rent of the bytes added.
        let rent = minimum_balance(Berth::NEWEST_LEN) - minimum_balance(len);
        assert_eq!(after.lamports, minimum_balance(len) + rent + SENT);
        assert_eq!(
            result.resulting_accounts[0].lamports,
            KEEPER_LAMPORTS - rent - SENT
        );
    }
}

#[test]
fn growth_reaches_only_the_length_of_a_revision() {
    for before in [berth(41), second(), berth(51)] {
        let result = run(&[5], before.clone(), true);
        assert_eq!(result.program_result, Err(ProgramError::InvalidRealloc));
        assert_eq!(result.resulting_accounts[1].data, before);
        assert_eq!(result.resulting_accounts[0].lamports, KEEPER_LAMPORTS);
    }
}

#[test]
fn a_length_between_revisions_is_not_this_layout() {
    for len in [42, 44, 50, 52] {
        let result = run(&expect(0, 0, false, 0), berth(len), false);
        assert!(result.program_result.is_err(), "length {len}");
        let result = run(&expect(6, 0, false, 0), berth(len), false);
        assert!(result.program_result.is_err(), "length {len}");
    }
}

fn prove<'a>(program: &'a Address, accounts: &'a [AccountView<'a>], ix: &'a [u8]) -> ProgramResult {
    Pier::verify_origin(&accounts[0], program, ix[0])
}

/// Load through hopper-core's typed account and read the stored seeds.
fn core_load<'a>(
    program: &'a Address,
    accounts: &'a [AccountView<'a>],
    _ix: &'a [u8],
) -> ProgramResult {
    hopper::account::HopperAccount::<Berth>::from_account(&accounts[0], program)?;
    let held = State::<Berth>::try_new(&accounts[0], program)?;
    require!(held.seeds()?.keeper == KEEPER, ProgramError::Custom(7));
    Ok(())
}

#[test]
fn every_loader_takes_each_revision_and_no_length_between() {
    use hopper::manifest::LayoutDescriptor;
    let core = |len: usize| {
        let account =
            AccountFixture::with_data(BERTH, PROGRAM_ID, minimum_balance(len), berth(len));
        HopperSvm::new()
            .process_instruction(PROGRAM_ID, &[], &[account], core_load)
            .program_result
    };
    let descriptor = <Berth as LayoutDescriptor>::DESCRIPTOR;
    let expectation = descriptor.expect_owned_by(*PROGRAM_ID.as_array());
    assert_eq!(descriptor.later, Berth::LATER_LENGTHS);
    for len in [Berth::LEN, 43, Berth::NEWEST_LEN] {
        assert_eq!(core(len), Ok(()), "length {len}");
        assert_eq!(descriptor.validate(&berth(len)), Ok(()), "length {len}");
        assert_eq!(
            expectation.check(PROGRAM_ID.as_array(), &berth(len)),
            hopper::manifest::AccountCheck::Ok,
            "length {len}"
        );
    }
    for len in [42, 44, 50, 52] {
        assert!(core(len).is_err(), "length {len}");
        assert!(descriptor.validate(&berth(len)).is_err(), "length {len}");
    }

    // A kept bump is read where the first revision put it.
    let dock = <Dock as LayoutDescriptor>::DESCRIPTOR;
    for (len, bump, kept) in [
        (42, 254u8, true),
        (44, 254, true),
        (42, 0, false),
        (44, 0, false),
    ] {
        let mut data = vec![0u8; Dock::LEN];
        write_created_header::<Dock>(&mut data).unwrap();
        data[40] = bump;
        let tag = data.pop().unwrap();
        data.resize(len - 1, 0);
        data.push(tag);
        assert_eq!(
            dock.validate(&data).is_ok(),
            kept,
            "length {len}, bump {bump}"
        );
    }
}

#[test]
fn a_managed_layout_proves_its_address_at_every_revision() {
    assert_eq!((Pier::LEN, Pier::NEWEST_LEN), (41, 43));
    let (address, bump) =
        hopper::pda::find_program_address(&[Pier::BOUND_SEED, KEEPER.as_array()], &PROGRAM_ID);
    let pier = |len: usize| {
        let mut data = vec![0u8; len];
        write_created_header::<Pier>(&mut data).unwrap();
        data[Pier::SEEDS_OFFSET..Pier::SEEDS_OFFSET + 32].copy_from_slice(KEEPER.as_array());
        AccountFixture::with_data(address, PROGRAM_ID, minimum_balance(len), data).writable()
    };
    for len in [Pier::LEN, Pier::NEWEST_LEN] {
        let result = HopperSvm::new().process_instruction(PROGRAM_ID, &[bump], &[pier(len)], prove);
        assert_eq!(result.program_result, Ok(()), "length {len}");
    }
    let wrong_bump = bump.wrapping_sub(1);
    let result =
        HopperSvm::new().process_instruction(PROGRAM_ID, &[wrong_bump], &[pier(43)], prove);
    assert!(result.program_result.is_err());
    let result = HopperSvm::new().process_instruction(PROGRAM_ID, &[bump], &[pier(42)], prove);
    assert!(result.program_result.is_err());
}

#[test]
fn a_refused_paid_write_preserves_the_account_and_the_payer_at_every_length() {
    for len in [Berth::LEN, 43, Berth::NEWEST_LEN] {
        for fault in ["tag", "seed", "signer", "owner", "writable", "payer"] {
            if fault == "payer" && len == Berth::NEWEST_LEN {
                continue;
            }
            let mut data = berth(len);
            if fault == "tag" {
                data[len - 1] ^= 1;
            }
            if fault == "seed" {
                data[8] ^= 1;
            }
            let owner = if fault == "owner" { SYSTEM } else { PROGRAM_ID };
            let funds = if fault == "payer" { 1 } else { KEEPER_LAMPORTS };
            let keeper = AccountFixture::new(KEEPER, SYSTEM, funds, 0).writable();
            let balance = minimum_balance(len);
            let account = AccountFixture::with_data(BERTH, owner, balance, data.clone());
            let accounts = [
                if fault == "signer" {
                    keeper
                } else {
                    keeper.signer()
                },
                if fault == "writable" {
                    account
                } else {
                    account.writable()
                },
                AccountFixture::new(SYSTEM, SYSTEM, 1, 0).executable(),
            ];
            let result = HopperSvm::new().process_instruction(
                PROGRAM_ID,
                &with_u64(3, DRAFT),
                &accounts,
                drive,
            );
            assert!(result.program_result.is_err(), "length {len}, {fault}");
            assert_eq!(result.resulting_accounts[1].data, data);
            assert_eq!(result.resulting_accounts[1].lamports, balance);
            assert_eq!(result.resulting_accounts[0].lamports, funds);
        }
    }
}

#[test]
fn system_transfer_rejects_invalid_sources_before_growth_or_payment() {
    for len in [Berth::LEN, 43, Berth::NEWEST_LEN] {
        for (owner, bytes, error) in [
            (SYSTEM, 1, ProgramError::InvalidArgument),
            (PROGRAM_ID, 0, ProgramError::IncorrectProgramId),
        ] {
            let original = berth(len);
            let rent = minimum_balance(len);
            let accounts = [
                AccountFixture::new(KEEPER, owner, KEEPER_LAMPORTS, bytes)
                    .signer()
                    .writable(),
                AccountFixture::with_data(BERTH, PROGRAM_ID, rent, original.clone()).writable(),
                AccountFixture::new(SYSTEM, SYSTEM, 1, 0).executable(),
            ];
            let result =
                HopperSvm::new().process_instruction(PROGRAM_ID, &with_u64(4, 1), &accounts, drive);
            assert_eq!(
                result.program_result,
                Err(error),
                "length {len}, source bytes {bytes}"
            );
            assert_eq!(result.resulting_accounts[0].lamports, KEEPER_LAMPORTS);
            assert_eq!(result.resulting_accounts[1].lamports, rent);
            assert_eq!(result.resulting_accounts[1].data, original);
        }
    }
}
