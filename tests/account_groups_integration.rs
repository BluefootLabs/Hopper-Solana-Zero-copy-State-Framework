//! Account groups: a context that takes the same few accounts several
//! times over.
//!
//! A paymaster closes the week for a crew. A hand is two accounts: the
//! timesheet, which the program holds for writing, and the wallet the sheet
//! says to pay. How many hands one transaction pays is the caller's choice,
//! so `PayCrew` takes them as a `Rest`. Swapping a shift is always two
//! sheets, so `SwapShift` takes an array. `Muster` takes both, and its
//! watches carry a choice: the foreman's wallet signs a watch off, or the
//! crew's roster does. `PayInTurn` pays the crew a hand at a time, and
//! `Tally` reads sheets in turn after an array.
//!
//! Every instruction is built from the context's keys, which hold one set
//! of group keys per group, and run through the program's dispatcher. The
//! tests that pass what a builder would refuse to build assemble their
//! accounts by hand.

#![cfg(feature = "proc-macros")]

use hopper::ix::{Built, IxKeys, Meta};
use hopper::layout::{write_header, HEADER_LEN};
use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm, ProcessResult};

#[hopper::error_code]
pub enum PayrollError {
    NotThisHandsWallet = 6_400,
    NothingOwed = 6_401,
    NotTheDock = 6_402,
    NotEnoughHours = 6_403,
}

/// What one hand is owed and has been paid.
#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 71, version = 1)]
pub struct Timesheet {
    pub wallet: Address,
    pub owed: WireU64,
    pub paid: WireU64,
}

/// The paymaster's book.
#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 72, version = 1)]
pub struct Payroll {
    pub paymaster: Address,
    pub paid_out: WireU64,
    pub hands_paid: WireU64,
    pub noted: WireU64,
}

/// The crew's roster. It can sign a watch off in the foreman's place.
#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 73, version = 1)]
pub struct Roster {
    pub hands: u8,
}

/// One hand to pay: the sheet, and the wallet the sheet names.
#[derive(AccountGroup)]
pub struct Hand<'info> {
    /// The hand's timesheet.
    #[account(mut, constraint = sheet.owed.get() > 0 @ PayrollError::NothingOwed)]
    pub sheet: StateMut<'info, Timesheet>,
    /// Where the hand is paid. No two hands of one payment share it.
    #[account(
        mut,
        distinct,
        constraint = sheet.wallet == *wallet.address() @ PayrollError::NotThisHandsWallet,
    )]
    pub wallet: UncheckedAccount<'info>,
}

/// A timesheet on its own.
#[derive(AccountGroup)]
pub struct Sheet<'info> {
    #[account(mut)]
    pub sheet: StateMut<'info, Timesheet>,
}

/// Who signs a watch off.
#[derive(OneOf)]
pub enum Signoff<'info> {
    /// The foreman's wallet. It signs.
    Foreman(Signer<'info>),
    /// The crew's roster, an account of this program.
    Roster(State<'info, Roster>),
}

/// One watch: the sheet it is read from, who signed it off, and the dock
/// it was stood at. Every watch names the same dock.
#[derive(AccountGroup)]
pub struct Watch<'info> {
    pub sheet: State<'info, Timesheet>,
    pub signoff: OneOf<Signoff<'info>>,
    #[account(address = DOCK @ PayrollError::NotTheDock)]
    pub dock: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct PayCrew<'info> {
    pub paymaster: Signer<'info>,
    #[account(mut, has_one = paymaster)]
    pub payroll: StateMut<'info, Payroll>,
    pub crew: Rest<Hand<'info>, 4>,
}

#[derive(Accounts)]
pub struct SwapShift<'info> {
    pub foreman: Signer<'info>,
    pub pair: [Sheet<'info>; 2],
}

#[derive(Accounts)]
pub struct Muster<'info> {
    #[account(mut)]
    pub payroll: StateMut<'info, Payroll>,
    pub watches: [Watch<'info>; 2],
    pub crew: Rest<Hand<'info>, 2>,
}

/// Nothing but groups.
#[derive(Accounts)]
pub struct Count<'info> {
    pub sheets: Rest<Sheet<'info>, 3>,
}

/// `PayCrew`, with each hand bound when the handler takes it.
#[derive(Accounts)]
pub struct PayInTurn<'info> {
    pub paymaster: Signer<'info>,
    #[account(mut, has_one = paymaster)]
    pub payroll: StateMut<'info, Payroll>,
    pub crew: InTurn<'info, Hand<'info>, 4>,
}

/// A pair held for the whole instruction, then sheets taken in turn.
#[derive(Accounts)]
pub struct Tally<'info> {
    pub foreman: Signer<'info>,
    pub pair: [Sheet<'info>; 2],
    pub sheets: InTurn<'info, Sheet<'info>, 3>,
}

#[program(entrypoint = false)]
mod payroll {
    use super::*;

    /// Pay every hand the transaction brings what its sheet says it is
    /// owed, at `rate` a unit, out of the payroll account.
    #[instruction(0)]
    pub fn pay_crew(ctx: Ctx<PayCrew>, rate: u64) -> ProgramResult {
        let purse = ctx.accounts.payroll.as_account();
        let mut paid_out = 0u64;
        for hand in ctx.accounts.crew.iter_mut() {
            let due = hand
                .sheet
                .owed
                .get()
                .checked_mul(rate)
                .ok_or(ProgramError::ArithmeticOverflow)?;
            transfer_lamports(purse, hand.wallet.as_account(), due)?;
            hand.sheet.owed.set(0);
            hand.sheet.paid.checked_add_assign(due)?;
            paid_out = paid_out
                .checked_add(due)
                .ok_or(ProgramError::ArithmeticOverflow)?;
        }
        let hands = ctx.accounts.crew.len() as u64;
        ctx.accounts.payroll.paid_out.checked_add_assign(paid_out)?;
        ctx.accounts.payroll.hands_paid.checked_add_assign(hands)
    }

    /// Move `hours` owed from the first sheet to the second.
    #[instruction(1)]
    pub fn swap_shift(ctx: Ctx<SwapShift>, hours: u64) -> ProgramResult {
        let [from, to] = &mut ctx.accounts.pair;
        let left = from
            .sheet
            .owed
            .get()
            .checked_sub(hours)
            .ok_or(PayrollError::NotEnoughHours)?;
        from.sheet.owed.set(left);
        to.sheet.owed.checked_add_assign(hours)
    }

    /// Note what was mustered: the hours on the two watches, 1,000 for
    /// each watch the roster signed off, and 100,000 for each hand present.
    #[instruction(2)]
    pub fn muster(ctx: Ctx<Muster>) -> ProgramResult {
        let mut noted = 0u64;
        for watch in &ctx.accounts.watches {
            noted += watch.sheet.owed.get();
            if let Signoff::Roster(roster) = &watch.signoff {
                noted += 1_000 * u64::from(roster.hands);
            }
        }
        noted += 100_000 * ctx.accounts.crew.len() as u64;
        ctx.accounts.payroll.noted.set(noted);
        Ok(())
    }

    /// An array of groups, then remaining accounts: they start where the
    /// groups end.
    #[instruction(3)]
    #[remaining_accounts(max = 2)]
    pub fn swap_and_count(ctx: Ctx<SwapShift>) -> ProgramResult {
        let after = ctx.remaining_accounts_raw().len() as u64;
        let [first, _] = &mut ctx.accounts.pair;
        first.sheet.paid.set(after);
        Ok(())
    }

    /// A context that is only groups.
    #[instruction(4)]
    pub fn count(ctx: Ctx<Count>) -> ProgramResult {
        let sheets = ctx.accounts.sheets.len() as u64;
        for sheet in &mut ctx.accounts.sheets {
            sheet.sheet.paid.set(sheets);
        }
        Ok(())
    }

    /// `pay_crew`, a hand at a time: each sheet is held while its hand is
    /// paid and let go of before the next is taken.
    #[instruction(5)]
    pub fn pay_in_turn(ctx: Ctx<PayInTurn>, rate: u64) -> ProgramResult {
        let purse = ctx.accounts.payroll.as_account();
        let mut paid_out = 0u64;
        let mut hands = 0u64;
        while let Some(mut hand) = ctx.accounts.crew.next()? {
            let due = hand
                .sheet
                .owed
                .get()
                .checked_mul(rate)
                .ok_or(ProgramError::ArithmeticOverflow)?;
            transfer_lamports(purse, hand.wallet.as_account(), due)?;
            hand.sheet.owed.set(0);
            hand.sheet.paid.checked_add_assign(due)?;
            paid_out = paid_out
                .checked_add(due)
                .ok_or(ProgramError::ArithmeticOverflow)?;
            hands += 1;
        }
        ctx.accounts.payroll.paid_out.checked_add_assign(paid_out)?;
        ctx.accounts.payroll.hands_paid.checked_add_assign(hands)
    }

    /// Note on the first sheet of the pair how many sheets came after it,
    /// and on the second what those are owed together.
    #[instruction(6)]
    pub fn tally(ctx: Ctx<Tally>) -> ProgramResult {
        let brought = ctx.accounts.sheets.remaining() as u64;
        let mut owed = 0u64;
        while let Some(sheet) = ctx.accounts.sheets.next()? {
            owed += sheet.sheet.owed.get();
        }
        // Taken to the end, none is left.
        let left = ctx.accounts.sheets.remaining() as u64;
        let [first, second] = &mut ctx.accounts.pair;
        first.sheet.paid.set(brought);
        second.sheet.paid.set(owed + left);
        Ok(())
    }
}

hopper::program_manifest! {
    program = payroll,
    name = "payroll",
    version = "0.1.0",
    layouts = [Timesheet, Payroll, Roster],
    errors = [PayrollError],
}

const PROGRAM_ID: Address = Address::new([9; 32]);
const SYSTEM: Address = Address::new([0; 32]);
const PAYMASTER: Address = Address::new([1; 32]);
const PAYROLL: Address = Address::new([2; 32]);
const FOREMAN: Address = Address::new([3; 32]);
const ROSTER: Address = Address::new([4; 32]);
const DOCK: Address = Address::new([5; 32]);
const OTHER_DOCK: Address = Address::new([6; 32]);
const BODY: usize = HEADER_LEN;

/// The sheet and the wallet of hand `n`.
const fn sheet(n: u8) -> Address {
    Address::new([0x10 + n; 32])
}
const fn wallet(n: u8) -> Address {
    Address::new([0x40 + n; 32])
}
const fn hand(n: u8) -> HandKeys {
    HandKeys {
        sheet: sheet(n),
        wallet: wallet(n),
    }
}

fn drive<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    payroll::process_instruction(&mut Context::new(program_id, accounts, instruction_data))
}

fn sheet_at(address: Address, pays: Address, owed: u64) -> AccountFixture {
    let mut data = vec![0u8; Timesheet::LEN];
    write_header(
        &mut data,
        Timesheet::DISC,
        Timesheet::VERSION,
        &Timesheet::LAYOUT_ID,
    )
    .unwrap();
    data[BODY..BODY + 32].copy_from_slice(pays.as_array());
    data[BODY + 32..BODY + 40].copy_from_slice(&owed.to_le_bytes());
    AccountFixture::with_data(address, PROGRAM_ID, 1_000_000, data)
}

fn payroll_account() -> AccountFixture {
    let mut data = vec![0u8; Payroll::LEN];
    write_header(
        &mut data,
        Payroll::DISC,
        Payroll::VERSION,
        &Payroll::LAYOUT_ID,
    )
    .unwrap();
    data[BODY..BODY + 32].copy_from_slice(PAYMASTER.as_array());
    AccountFixture::with_data(PAYROLL, PROGRAM_ID, 50_000_000, data)
}

fn roster() -> AccountFixture {
    let mut data = vec![0u8; Roster::LEN];
    write_header(&mut data, Roster::DISC, Roster::VERSION, &Roster::LAYOUT_ID).unwrap();
    data[BODY] = 7;
    AccountFixture::with_data(ROSTER, PROGRAM_ID, 1_000_000, data)
}

/// Every account a test may name, with no privileges set: the built
/// instruction decides who signs and what is written. Hand `n` is owed
/// `10 * n` and is paid into its own wallet.
fn pool(extra: &[AccountFixture]) -> std::vec::Vec<AccountFixture> {
    let mut accounts = vec![
        AccountFixture::new(PAYMASTER, SYSTEM, 1_000_000, 0),
        payroll_account(),
        AccountFixture::new(FOREMAN, SYSTEM, 1_000_000, 0),
        roster(),
        AccountFixture::new(DOCK, SYSTEM, 0, 0),
        AccountFixture::new(OTHER_DOCK, SYSTEM, 0, 0),
    ];
    for n in 1..=5u8 {
        accounts.push(sheet_at(sheet(n), wallet(n), 10 * u64::from(n)));
        accounts.push(AccountFixture::new(wallet(n), SYSTEM, 500, 0));
    }
    // Extras come first, so a test can replace an account of the pool.
    let mut all = extra.to_vec();
    all.extend(accounts);
    all
}

fn run<const A: usize, const D: usize>(
    instruction: &Built<A, D>,
    extra: &[AccountFixture],
) -> ProcessResult {
    HopperSvm::new().process_built(instruction, &pool(extra), drive)
}

/// The accounts at `addresses`, each writable and unsigned but the first,
/// which signs: what a test passes when no builder would build it.
fn by_hand(addresses: &[Address]) -> std::vec::Vec<AccountFixture> {
    let pool = pool(&[]);
    addresses
        .iter()
        .enumerate()
        .map(|(at, address)| {
            let mut fixture = pool
                .iter()
                .find(|account| account.address == *address)
                .cloned()
                .expect("in the pool");
            fixture.is_signer = at == 0;
            fixture.is_writable = at != 0;
            fixture
        })
        .collect()
}

fn word(account: &AccountFixture, at: usize) -> u64 {
    u64::from_le_bytes(account.data[BODY + at..BODY + at + 8].try_into().unwrap())
}

// Where the words sit in each layout's body.
const SHEET_OWED: usize = 32;
const SHEET_PAID: usize = 40;
const PAYROLL_PAID_OUT: usize = 32;
const PAYROLL_HANDS: usize = 40;
const PAYROLL_NOTED: usize = 48;

fn pay(crew: &[HandKeys], rate: u64) -> Built<10, 9> {
    payroll::ix::pay_crew(
        &PROGRAM_ID,
        PayCrewKeys {
            paymaster: PAYMASTER,
            payroll: PAYROLL,
            crew: RestKeys::from_slice(crew).unwrap(),
        },
        rate,
    )
}

#[test]
fn a_context_counts_its_own_accounts_and_the_room_its_groups_take() {
    assert_eq!(PayCrew::ACCOUNT_COUNT, 2);
    assert_eq!(PayCrew::GROUP_ROOM, 8);
    assert_eq!(PayCrew::ACCOUNT_ROOM, 10);
    // A `Rest` can be empty. An array cannot.
    assert_eq!(PayCrew::REQUIRED_ACCOUNT_COUNT, 2);
    assert_eq!(SwapShift::ACCOUNT_COUNT, 1);
    assert_eq!(SwapShift::REQUIRED_ACCOUNT_COUNT, 3);
    assert_eq!(SwapShift::ACCOUNT_ROOM, 3);
    assert_eq!(Muster::ACCOUNT_ROOM, 1 + 2 * 3 + 2 * 2);
    assert_eq!(Count::ACCOUNT_COUNT, 0);
    assert_eq!(Count::ACCOUNT_ROOM, 3);

    assert_eq!(<Hand as AccountGroup>::COUNT, 2);
    assert_eq!(<HandKeys as GroupKeys>::COUNT, 2);
    assert_eq!(<WatchKeys as GroupKeys>::COUNT, 3);
    // The keys of an array count in full. A `Rest` counts what it holds.
    assert_eq!(<SwapShiftKeys as IxKeys>::COUNT, 3);
    assert_eq!(<PayCrewKeys as IxKeys>::COUNT, 2);
    let keys = PayCrewKeys {
        paymaster: PAYMASTER,
        payroll: PAYROLL,
        crew: [hand(1), hand(2), hand(3)].into(),
    };
    assert_eq!(keys.count(), 8);
}

#[test]
fn the_keys_write_each_group_after_the_contexts_own_accounts() {
    let two = pay(&[hand(1), hand(2)], 3);
    assert_eq!(
        two.accounts(),
        &[
            Meta::new(PAYMASTER, true, false),
            Meta::new(PAYROLL, false, true),
            Meta::new(sheet(1), false, true),
            Meta::new(wallet(1), false, true),
            Meta::new(sheet(2), false, true),
            Meta::new(wallet(2), false, true),
        ]
    );
    assert_eq!(pay(&[], 3).accounts().len(), 2);

    // More hands than the context takes is not something the keys hold.
    let five = [hand(1), hand(2), hand(3), hand(4), hand(5)];
    assert_eq!(
        RestKeys::<HandKeys, 4>::from_slice(&five).err(),
        Some(hopper::__runtime::ERR_TOO_MANY_ACCOUNTS)
    );

    // A choice in a group is keyed by its variant, and one that signs is
    // marked a signer.
    let muster = payroll::ix::muster(
        &PROGRAM_ID,
        MusterKeys {
            payroll: PAYROLL,
            watches: [
                WatchKeys {
                    sheet: sheet(1),
                    signoff: SignoffKey::Foreman(FOREMAN),
                    dock: DOCK,
                },
                WatchKeys {
                    sheet: sheet(2),
                    signoff: SignoffKey::Roster(ROSTER),
                    dock: DOCK,
                },
            ],
            crew: [hand(3)].into(),
        },
    );
    assert_eq!(
        muster.accounts(),
        &[
            Meta::new(PAYROLL, false, true),
            Meta::new(sheet(1), false, false),
            Meta::new(FOREMAN, true, false),
            Meta::new(DOCK, false, false),
            Meta::new(sheet(2), false, false),
            Meta::new(ROSTER, false, false),
            Meta::new(DOCK, false, false),
            Meta::new(sheet(3), false, true),
            Meta::new(wallet(3), false, true),
        ]
    );
}

#[test]
fn a_rest_binds_as_many_groups_as_the_transaction_brings() {
    // Nobody to pay is a payment of nothing.
    let none = run(&pay(&[], 3), &[]);
    assert!(none.program_result.is_ok(), "{:?}", none.program_result);
    assert_eq!(word(&none.resulting_accounts[1], PAYROLL_HANDS), 0);

    let one = run(&pay(&[hand(2)], 3), &[]);
    assert!(one.program_result.is_ok(), "{:?}", one.program_result);
    assert_eq!(word(&one.resulting_accounts[1], PAYROLL_PAID_OUT), 60);
    assert_eq!(word(&one.resulting_accounts[2], SHEET_OWED), 0);
    assert_eq!(word(&one.resulting_accounts[2], SHEET_PAID), 60);
    assert_eq!(one.resulting_accounts[3].lamports, 560);

    let four = run(&pay(&[hand(1), hand(2), hand(3), hand(4)], 2), &[]);
    assert!(four.program_result.is_ok(), "{:?}", four.program_result);
    let payroll = &four.resulting_accounts[1];
    assert_eq!(word(payroll, PAYROLL_HANDS), 4);
    assert_eq!(word(payroll, PAYROLL_PAID_OUT), 2 * (10 + 20 + 30 + 40));
    assert_eq!(payroll.lamports, 50_000_000 - 200);
    for n in 1..=4usize {
        let sheet = &four.resulting_accounts[2 * n];
        let wallet = &four.resulting_accounts[2 * n + 1];
        assert_eq!(word(sheet, SHEET_OWED), 0);
        assert_eq!(word(sheet, SHEET_PAID), 20 * n as u64);
        assert_eq!(wallet.lamports, 500 + 20 * n as u64);
    }
}

#[test]
fn accounts_that_are_not_whole_groups_or_are_too_many_are_refused() {
    let mut data = vec![0u8];
    data.extend_from_slice(&1u64.to_le_bytes());

    // A sheet with no wallet after it.
    let half = by_hand(&[PAYMASTER, PAYROLL, sheet(1), wallet(1), sheet(2)]);
    let result = HopperSvm::new().process_instruction(PROGRAM_ID, &data, &half, drive);
    assert_eq!(
        result.program_result,
        Err(ProgramError::NotEnoughAccountKeys)
    );

    // Five hands where the context takes four.
    let mut crowd = vec![PAYMASTER, PAYROLL];
    for n in 1..=5 {
        crowd.extend([sheet(n), wallet(n)]);
    }
    let result = HopperSvm::new().process_instruction(PROGRAM_ID, &data, &by_hand(&crowd), drive);
    assert_eq!(
        result.program_result,
        Err(hopper::__runtime::ERR_TOO_MANY_ACCOUNTS)
    );

    // An array wants every one of its groups.
    let mut swap = vec![1u8];
    swap.extend_from_slice(&1u64.to_le_bytes());
    let one_sheet = by_hand(&[FOREMAN, sheet(1)]);
    let result = HopperSvm::new().process_instruction(PROGRAM_ID, &swap, &one_sheet, drive);
    assert_eq!(
        result.program_result,
        Err(ProgramError::NotEnoughAccountKeys)
    );
}

#[test]
fn a_field_of_a_group_is_checked_as_the_wrapper_it_is() {
    // A sheet has to be a sheet: a wallet in its place is refused.
    let wrong_kind = pay(
        &[HandKeys {
            sheet: wallet(1),
            wallet: wallet(1),
        }],
        1,
    );
    assert_eq!(
        run(&wrong_kind, &[]).program_result,
        Err(ProgramError::IncorrectProgramId)
    );

    // It is held for writing, so it has to be writable.
    let mut read_only = pay(&[hand(1)], 1);
    read_only.accounts_mut()[2].is_writable = false;
    assert_eq!(
        run(&read_only, &[]).program_result,
        Err(ProgramError::Immutable)
    );

    // So does a field the group declares `mut` on a wrapper that does not
    // test the flag itself.
    let mut read_only_wallet = pay(&[hand(1)], 1);
    read_only_wallet.accounts_mut()[3].is_writable = false;
    assert_eq!(
        run(&read_only_wallet, &[]).program_result,
        Err(ProgramError::Immutable)
    );

    // A group that fails lets go of the groups before it: nothing is
    // written, and the second hand's failure names itself.
    let second_fails = pay(
        &[
            hand(1),
            HandKeys {
                sheet: sheet(2),
                wallet: wallet(3),
            },
        ],
        1,
    );
    let result = run(&second_fails, &[]);
    assert_eq!(
        result.program_result,
        Err(PayrollError::NotThisHandsWallet.into())
    );
}

#[test]
fn the_rules_of_a_group_read_its_fields_as_what_they_are() {
    // The wallet is not the one the sheet names.
    let stranger = pay(
        &[HandKeys {
            sheet: sheet(1),
            wallet: wallet(2),
        }],
        1,
    );
    assert_eq!(
        run(&stranger, &[]).program_result,
        Err(PayrollError::NotThisHandsWallet.into())
    );

    // A sheet with nothing owed.
    let settled = sheet_at(sheet(1), wallet(1), 0);
    assert_eq!(
        run(&pay(&[hand(1)], 1), &[settled]).program_result,
        Err(PayrollError::NothingOwed.into())
    );

    // The context's own rule still runs: the payroll names its paymaster.
    let mut by_foreman = pay(&[hand(1)], 1);
    by_foreman.accounts_mut()[0].address = FOREMAN;
    assert_eq!(
        run(&by_foreman, &[]).program_result,
        Err(ProgramError::InvalidAccountData)
    );
}

#[test]
fn a_distinct_account_is_in_one_group_and_is_none_of_the_contexts() {
    // Two sheets that both pay the first wallet.
    let also_pays_first = sheet_at(sheet(2), wallet(1), 20);
    let shared = pay(
        &[
            hand(1),
            HandKeys {
                sheet: sheet(2),
                wallet: wallet(1),
            },
        ],
        1,
    );
    assert_eq!(
        run(&shared, &[also_pays_first]).program_result,
        Err(ProgramError::InvalidArgument)
    );

    // A sheet that pays the payroll account itself, which the context
    // writes.
    let pays_the_purse = sheet_at(sheet(1), PAYROLL, 10);
    let into_the_purse = pay(
        &[HandKeys {
            sheet: sheet(1),
            wallet: PAYROLL,
        }],
        1,
    );
    assert_eq!(
        run(&into_the_purse, &[pays_the_purse]).program_result,
        Err(ProgramError::InvalidArgument)
    );

    // One sheet in two hands: the second hold is refused. The wallets
    // differ, so it is not the `distinct` rule that stops it.
    let mut twice = pay(&[hand(1), hand(2)], 1);
    twice.accounts_mut()[4].address = sheet(1);
    assert_eq!(
        run(&twice, &[]).program_result,
        Err(ProgramError::AccountBorrowFailed)
    );
}

fn swap(first: Address, second: Address, hours: u64) -> Built<3, 9> {
    payroll::ix::swap_shift(
        &PROGRAM_ID,
        SwapShiftKeys {
            foreman: FOREMAN,
            pair: [SheetKeys { sheet: first }, SheetKeys { sheet: second }],
        },
        hours,
    )
}

#[test]
fn an_array_binds_exactly_its_count() {
    let result = run(&swap(sheet(3), sheet(1), 12), &[]);
    assert!(result.program_result.is_ok(), "{:?}", result.program_result);
    assert_eq!(word(&result.resulting_accounts[1], SHEET_OWED), 18);
    assert_eq!(word(&result.resulting_accounts[2], SHEET_OWED), 22);

    assert_eq!(
        run(&swap(sheet(1), sheet(3), 12), &[]).program_result,
        Err(PayrollError::NotEnoughHours.into())
    );

    // A sheet swapped with itself would be held twice.
    assert_eq!(
        run(&swap(sheet(1), sheet(1), 1), &[]).program_result,
        Err(ProgramError::AccountBorrowFailed)
    );

    // Nothing after the pair is taken: the handler declares no remaining
    // accounts, so the instruction has room for three.
    assert_eq!(swap(sheet(1), sheet(2), 1).accounts().len(), 3);
}

#[test]
fn remaining_accounts_start_where_the_groups_end() {
    let keys = SwapShiftKeys {
        foreman: FOREMAN,
        pair: [SheetKeys { sheet: sheet(1) }, SheetKeys { sheet: sheet(2) }],
    };
    let bare: Built<5, 1> = payroll::ix::swap_and_count(&PROGRAM_ID, keys);
    let result = run(&bare, &[]);
    assert!(result.program_result.is_ok(), "{:?}", result.program_result);
    assert_eq!(word(&result.resulting_accounts[1], SHEET_PAID), 0);

    let with_two = bare
        .with_remaining(&[Meta::readonly(DOCK), Meta::readonly(ROSTER)])
        .unwrap();
    let result = run(&with_two, &[]);
    assert!(result.program_result.is_ok(), "{:?}", result.program_result);
    assert_eq!(word(&result.resulting_accounts[1], SHEET_PAID), 2);
}

fn muster(first: SignoffKey, second: SignoffKey, dock: Address, crew: &[HandKeys]) -> Built<11, 1> {
    payroll::ix::muster(
        &PROGRAM_ID,
        MusterKeys {
            payroll: PAYROLL,
            watches: [
                WatchKeys {
                    sheet: sheet(1),
                    signoff: first,
                    dock: DOCK,
                },
                WatchKeys {
                    sheet: sheet(2),
                    signoff: second,
                    dock,
                },
            ],
            crew: RestKeys::from_slice(crew).unwrap(),
        },
    )
}

#[test]
fn an_array_and_a_rest_share_a_context_and_a_group_holds_a_choice() {
    let foreman = SignoffKey::Foreman(FOREMAN);
    let roster = SignoffKey::Roster(ROSTER);

    // Both watches by the foreman, nobody mustered.
    let result = run(&muster(foreman, foreman, DOCK, &[]), &[]);
    assert!(result.program_result.is_ok(), "{:?}", result.program_result);
    assert_eq!(word(&result.resulting_accounts[0], PAYROLL_NOTED), 10 + 20);

    // The second by the roster, which has seven hands, and two mustered.
    let result = run(&muster(foreman, roster, DOCK, &[hand(3), hand(4)]), &[]);
    assert!(result.program_result.is_ok(), "{:?}", result.program_result);
    assert_eq!(
        word(&result.resulting_accounts[0], PAYROLL_NOTED),
        10 + 20 + 7_000 + 200_000
    );

    // A foreman who did not sign is not a foreman, and is not a roster.
    // The error is the last variant's: a roster is this program's.
    let mut unsigned = muster(foreman, roster, DOCK, &[]);
    unsigned.accounts_mut()[2].is_signer = false;
    assert_eq!(
        run(&unsigned, &[]).program_result,
        Err(ProgramError::IncorrectProgramId)
    );

    // The address rule of a group field, on the second watch.
    assert_eq!(
        run(&muster(foreman, roster, OTHER_DOCK, &[]), &[]).program_result,
        Err(PayrollError::NotTheDock.into())
    );

    // A watch reads its sheet, and a hand holds the same sheet for
    // writing: the second borrow is refused.
    assert_eq!(
        run(&muster(foreman, roster, DOCK, &[hand(1)]), &[]).program_result,
        Err(ProgramError::AccountBorrowFailed)
    );
}

#[test]
fn a_context_can_be_nothing_but_groups() {
    let count = |sheets: &[SheetKeys]| -> Built<3, 1> {
        payroll::ix::count(
            &PROGRAM_ID,
            CountKeys {
                sheets: RestKeys::from_slice(sheets).unwrap(),
            },
        )
    };
    let none = run(&count(&[]), &[]);
    assert!(none.program_result.is_ok(), "{:?}", none.program_result);

    let three = run(
        &count(&[
            SheetKeys { sheet: sheet(1) },
            SheetKeys { sheet: sheet(2) },
            SheetKeys { sheet: sheet(3) },
        ]),
        &[],
    );
    assert!(three.program_result.is_ok(), "{:?}", three.program_result);
    for account in &three.resulting_accounts {
        assert_eq!(word(account, SHEET_PAID), 3);
    }
}

/// `validate()` alone, then proof that it kept nothing: every sheet can be
/// borrowed for writing afterwards.
fn validate_only<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    let ctx = Context::new(program_id, accounts, instruction_data);
    PayCrew::validate(&ctx)?;
    for account in accounts.iter().skip(2).step_by(2) {
        drop(account.try_borrow_mut()?);
    }
    Ok(())
}

#[test]
fn validate_checks_the_groups_and_holds_nothing_afterwards() {
    let good = pay(&[hand(1), hand(2)], 1);
    let result = HopperSvm::new().process_built(&good, &pool(&[]), validate_only);
    assert!(result.program_result.is_ok(), "{:?}", result.program_result);
    // Nothing was paid: the handler never ran.
    assert_eq!(word(&result.resulting_accounts[2], SHEET_OWED), 10);

    let stranger = pay(
        &[
            hand(1),
            HandKeys {
                sheet: sheet(2),
                wallet: wallet(3),
            },
        ],
        1,
    );
    let result = HopperSvm::new().process_built(&stranger, &pool(&[]), validate_only);
    assert_eq!(
        result.program_result,
        Err(PayrollError::NotThisHandsWallet.into())
    );
}

fn pay_in_turn(crew: &[HandKeys], rate: u64) -> Built<10, 9> {
    payroll::ix::pay_in_turn(
        &PROGRAM_ID,
        PayInTurnKeys {
            paymaster: PAYMASTER,
            payroll: PAYROLL,
            crew: RestKeys::from_slice(crew).unwrap(),
        },
        rate,
    )
}

#[test]
fn in_turn_takes_the_accounts_a_rest_takes() {
    assert_eq!(PayInTurn::ACCOUNT_COUNT, 2);
    assert_eq!(PayInTurn::GROUP_ROOM, 8);
    assert_eq!(PayInTurn::ACCOUNT_ROOM, 10);
    assert_eq!(PayInTurn::REQUIRED_ACCOUNT_COUNT, 2);
    assert_eq!(Tally::ACCOUNT_ROOM, 1 + 2 + 3);
    assert_eq!(Tally::REQUIRED_ACCOUNT_COUNT, 3);

    // The caller passes the keys a `Rest` asks for, so the accounts are
    // the same and only the tag differs.
    let crew = [hand(1), hand(2)];
    assert_eq!(pay_in_turn(&crew, 3).accounts(), pay(&crew, 3).accounts());

    // Which place of a group is `distinct` is the group's to say.
    assert_eq!(<Hand as AccountGroup>::DISTINCT, &[1]);
    assert!(<Sheet as AccountGroup>::DISTINCT.is_empty());
}

#[test]
fn in_turn_pays_what_a_rest_pays() {
    let crews: [&[HandKeys]; 3] = [&[], &[hand(2)], &[hand(1), hand(2), hand(3), hand(4)]];
    for crew in crews {
        let rest = run(&pay(crew, 2), &[]);
        let turn = run(&pay_in_turn(crew, 2), &[]);
        assert!(turn.program_result.is_ok(), "{:?}", turn.program_result);
        assert_eq!(rest.resulting_accounts.len(), turn.resulting_accounts.len());
        for (held, taken) in rest.resulting_accounts.iter().zip(&turn.resulting_accounts) {
            assert_eq!(held.data, taken.data);
            assert_eq!(held.lamports, taken.lamports);
        }
    }

    let four = run(&pay_in_turn(&[hand(1), hand(2), hand(3), hand(4)], 2), &[]);
    let payroll = &four.resulting_accounts[1];
    assert_eq!(word(payroll, PAYROLL_HANDS), 4);
    assert_eq!(word(payroll, PAYROLL_PAID_OUT), 2 * (10 + 20 + 30 + 40));
    assert_eq!(four.resulting_accounts[9].lamports, 500 + 80);
}

#[test]
fn in_turn_counts_its_accounts_before_the_handler_runs() {
    let mut data = vec![5u8];
    data.extend_from_slice(&1u64.to_le_bytes());

    // A sheet with no wallet after it.
    let half = by_hand(&[PAYMASTER, PAYROLL, sheet(1), wallet(1), sheet(2)]);
    let result = HopperSvm::new().process_instruction(PROGRAM_ID, &data, &half, drive);
    assert_eq!(
        result.program_result,
        Err(ProgramError::NotEnoughAccountKeys)
    );

    // Five hands where the context takes four.
    let mut crowd = vec![PAYMASTER, PAYROLL];
    for n in 1..=5 {
        crowd.extend([sheet(n), wallet(n)]);
    }
    let result = HopperSvm::new().process_instruction(PROGRAM_ID, &data, &by_hand(&crowd), drive);
    assert_eq!(
        result.program_result,
        Err(hopper::__runtime::ERR_TOO_MANY_ACCOUNTS)
    );
}

#[test]
fn a_group_taken_in_turn_is_checked_when_it_is_taken() {
    let wrong_kind = pay_in_turn(
        &[HandKeys {
            sheet: wallet(1),
            wallet: wallet(1),
        }],
        1,
    );
    assert_eq!(
        run(&wrong_kind, &[]).program_result,
        Err(ProgramError::IncorrectProgramId)
    );

    for position in [2, 3] {
        let mut read_only = pay_in_turn(&[hand(1)], 1);
        read_only.accounts_mut()[position].is_writable = false;
        assert_eq!(
            run(&read_only, &[]).program_result,
            Err(ProgramError::Immutable)
        );
    }

    // The second hand's wallet is not the one its sheet names.
    let second_fails = pay_in_turn(
        &[
            hand(1),
            HandKeys {
                sheet: sheet(2),
                wallet: wallet(3),
            },
        ],
        1,
    );
    assert_eq!(
        run(&second_fails, &[]).program_result,
        Err(PayrollError::NotThisHandsWallet.into())
    );

    // A sheet with nothing owed, found when its turn comes.
    let settled = sheet_at(sheet(2), wallet(2), 0);
    assert_eq!(
        run(&pay_in_turn(&[hand(1), hand(2)], 1), &[settled]).program_result,
        Err(PayrollError::NothingOwed.into())
    );

    // The context's own rule runs before any hand is taken.
    let mut by_foreman = pay_in_turn(&[hand(1)], 1);
    by_foreman.accounts_mut()[0].address = FOREMAN;
    assert_eq!(
        run(&by_foreman, &[]).program_result,
        Err(ProgramError::InvalidAccountData)
    );
}

#[test]
fn a_distinct_account_is_refused_in_turn_too() {
    // Two sheets that both pay the first wallet.
    let also_pays_first = sheet_at(sheet(2), wallet(1), 20);
    let shared = pay_in_turn(
        &[
            hand(1),
            HandKeys {
                sheet: sheet(2),
                wallet: wallet(1),
            },
        ],
        1,
    );
    assert_eq!(
        run(&shared, &[also_pays_first]).program_result,
        Err(ProgramError::InvalidArgument)
    );

    // The last of three hands pays the payroll account itself, which the
    // context writes. That is refused before the first hand is taken.
    let pays_the_purse = sheet_at(sheet(3), PAYROLL, 10);
    let into_the_purse = pay_in_turn(
        &[
            hand(1),
            hand(2),
            HandKeys {
                sheet: sheet(3),
                wallet: PAYROLL,
            },
        ],
        1,
    );
    assert_eq!(
        run(&into_the_purse, &[pays_the_purse]).program_result,
        Err(ProgramError::InvalidArgument)
    );
}

fn tally(sheets: &[SheetKeys]) -> Built<6, 1> {
    payroll::ix::tally(
        &PROGRAM_ID,
        TallyKeys {
            foreman: FOREMAN,
            pair: [SheetKeys { sheet: sheet(1) }, SheetKeys { sheet: sheet(2) }],
            sheets: RestKeys::from_slice(sheets).unwrap(),
        },
    )
}

#[test]
fn an_array_can_be_followed_by_groups_in_turn() {
    let none = run(&tally(&[]), &[]);
    assert!(none.program_result.is_ok(), "{:?}", none.program_result);
    assert_eq!(word(&none.resulting_accounts[1], SHEET_PAID), 0);
    assert_eq!(word(&none.resulting_accounts[2], SHEET_PAID), 0);

    let two = run(
        &tally(&[SheetKeys { sheet: sheet(3) }, SheetKeys { sheet: sheet(4) }]),
        &[],
    );
    assert!(two.program_result.is_ok(), "{:?}", two.program_result);
    assert_eq!(word(&two.resulting_accounts[1], SHEET_PAID), 2);
    assert_eq!(word(&two.resulting_accounts[2], SHEET_PAID), 30 + 40);

    // A sheet that is not `distinct` can come round twice: the first hold
    // is over before the second begins.
    let twice = run(
        &tally(&[SheetKeys { sheet: sheet(3) }, SheetKeys { sheet: sheet(3) }]),
        &[],
    );
    assert!(twice.program_result.is_ok(), "{:?}", twice.program_result);
    assert_eq!(word(&twice.resulting_accounts[2], SHEET_PAID), 30 + 30);

    // The pair is held for the whole instruction, so a sheet of the pair
    // cannot also be taken in turn.
    assert_eq!(
        run(&tally(&[SheetKeys { sheet: sheet(1) }]), &[]).program_result,
        Err(ProgramError::AccountBorrowFailed)
    );
}

/// `validate()` alone on the context that takes its hands in turn.
fn validate_in_turn_only<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    let ctx = Context::new(program_id, accounts, instruction_data);
    PayInTurn::validate(&ctx)?;
    for account in accounts.iter().skip(2).step_by(2) {
        drop(account.try_borrow_mut()?);
    }
    Ok(())
}

/// The manifest says what each group is, so a client built from it asks
/// for the keys the Rust side asks for.
#[test]
fn the_manifest_says_what_each_group_is() {
    use hopper::hopper_schema::c_client::CClientGen;
    use hopper::hopper_schema::clientgen::{KtInstructions, TsInstructions, TsKitClient};
    use hopper::hopper_schema::codama::ManifestJson;
    use hopper::hopper_schema::go_client::GoClientGen;
    use hopper::hopper_schema::python_client::PyInstructions;
    use hopper::hopper_schema::rust_client::RsClientGen;
    use hopper::hopper_schema::{ChoiceVariant, GroupAccountDescriptor};

    let go = GoClientGen(program_manifest()).to_string();
    assert!(go.contains("Watches []WatchKeys"));
    assert!(go.contains("SignoffAs string"));
    assert!(go.contains("RemainingAccounts []AccountMeta"));
    if let Some(path) = std::env::var_os("HOPPER_GO_GROUPS_CLIENT") {
        std::fs::write(path, go).unwrap();
    }
    let remaining = |name: &str| {
        PROGRAM_MANIFEST
            .instructions
            .iter()
            .find(|instruction| instruction.name == name)
            .and_then(|instruction| instruction.remaining_accounts)
            .unwrap()
    };
    let account = |name, writable, signer| GroupAccountDescriptor {
        name,
        writable,
        signer,
        variants: &[],
        address: None,
    };
    let hand = [
        account("sheet", true, false),
        account("wallet", true, false),
    ];

    // A `Rest`: none to four hands, and nothing after them.
    let pay = remaining("pay_crew");
    assert_eq!(pay.max, 8);
    assert_eq!(pay.groups.len(), 1);
    assert_eq!(pay.groups[0].name, "crew");
    assert_eq!(pay.groups[0].group, "Hand");
    assert_eq!(pay.groups[0].accounts, &hand);
    assert_eq!((pay.groups[0].min, pay.groups[0].max), (0, 4));
    assert_eq!(pay.group_room(), 8);
    // An `InTurn` is the same accounts to a caller.
    assert_eq!(remaining("pay_in_turn").groups, pay.groups);

    // An array is exactly its count, and the handler's remaining accounts
    // come after it.
    let swap = remaining("swap_and_count");
    assert_eq!(swap.max, 4);
    assert_eq!(swap.groups[0].name, "pair");
    assert_eq!((swap.groups[0].min, swap.groups[0].max), (2, 2));
    assert_eq!(swap.group_room(), 2);

    // An array and a `Rest`, in the order the context declares them. A
    // choice is published with the flags its field declares and with its
    // variants: which one signs is the caller's to say, and a client asks.
    let muster = remaining("muster");
    assert_eq!(muster.max, 10);
    assert_eq!(muster.groups[0].name, "watches");
    assert_eq!(muster.groups[0].group, "Watch");
    assert_eq!(
        muster.groups[0].accounts,
        &[
            account("sheet", false, false),
            GroupAccountDescriptor {
                variants: &[
                    ChoiceVariant {
                        name: "Foreman",
                        signer: true,
                    },
                    ChoiceVariant {
                        name: "Roster",
                        signer: false,
                    },
                ],
                ..account("signoff", false, false)
            },
            account("dock", false, false),
        ]
    );
    assert_eq!((muster.groups[1].name, muster.groups[1].max), ("crew", 2));
    assert_eq!(muster.groups[1].accounts, &hand);
    assert!(muster.groups_are_typed());

    let json = ManifestJson(&PROGRAM_MANIFEST).to_string();
    assert!(
        json.contains(
            "{ \"name\": \"crew\", \"group\": \"Hand\", \"min\": 0, \"max\": 4, \
             \"accounts\": [{ \"name\": \"sheet\", \"writable\": true, \"signer\": false }, \
             { \"name\": \"wallet\", \"writable\": true, \"signer\": false }] }"
        ),
        "{json}"
    );

    // Both TypeScript clients ask for a group by its fields, once for a
    // group several instructions take.
    let web3 = TsInstructions(&PROGRAM_MANIFEST).to_string();
    assert_eq!(web3.matches("export interface HandKeys {").count(), 1);
    assert!(
        web3.contains(
            "export interface HandKeys {\n  sheet: PublicKey;\n  wallet: PublicKey;\n}\n"
        ),
        "{web3}"
    );
    assert!(
        web3.contains(
            "export interface MusterAccounts {\n  payroll: PublicKey;\n  \
             watches: readonly WatchKeys[];\n  crew: readonly HandKeys[];\n}\n"
        ),
        "{web3}"
    );
    assert!(web3.contains("accounts.pair.length !== 2"), "{web3}");
    assert!(web3.contains("accounts.crew.length > 4"), "{web3}");
    // `swap_and_count` takes two more accounts after its pair.
    assert!(web3.contains("remainingAccounts.length > 2"), "{web3}");

    let kit = TsKitClient(&PROGRAM_MANIFEST).to_string();
    assert_eq!(kit.matches("export interface HandKeys {").count(), 1);
    assert!(
        kit.contains("export interface CountAccounts {\n  sheets: readonly SheetKeys[];\n}\n"),
        "{kit}"
    );
    // A context that is nothing but groups still has accounts to pass.
    assert!(kit.contains("  accounts: CountAccounts,\n"), "{kit}");

    // A group's choice is asked the way a context's is: each watch says
    // how its signoff is passed, in every client that has the group's keys.
    assert!(
        json.contains(
            "{ \"name\": \"signoff\", \"writable\": false, \"signer\": false, \"oneOf\": \
             [{ \"name\": \"Foreman\", \"signer\": true }, { \"name\": \"Roster\", \"signer\": false }] }"
        ),
        "{json}"
    );
    assert!(
        web3.contains(
            "export interface WatchKeys {\n  sheet: PublicKey;\n  signoff: PublicKey;\n  \
             /** Which variant `signoff` is passed as. One that signs makes it a signer. */\n  \
             signoffAs: \"Foreman\" | \"Roster\";\n  dock: PublicKey;\n}\n"
        ),
        "{web3}"
    );
    assert!(
        web3.contains(
            "      { pubkey: group.signoff, isSigner: group.signoffAs === \"Foreman\", isWritable: false },\n"
        ),
        "{web3}"
    );
    assert!(
        kit.contains("  signoff: Address | TransactionSigner;\n"),
        "{kit}"
    );
    assert!(
        kit.contains(
            "      kitAccountMeta(group.signoff, programId, group.signoffAs === \"Foreman\", false, false),\n"
        ),
        "{kit}"
    );
    let kotlin = KtInstructions(&PROGRAM_MANIFEST).to_string();
    assert!(
        kotlin.contains("enum class WatchSignoffVariant { Foreman, Roster }\n"),
        "{kotlin}"
    );
    assert!(
        kotlin.contains(
            "        keys.add(AccountMeta(group.signoff, signer = group.signoffAs == WatchSignoffVariant.Foreman, writable = false))\n"
        ),
        "{kotlin}"
    );
    let rust = RsClientGen(&PROGRAM_MANIFEST).to_string();
    assert!(
        rust.contains("    pub signoff_as: WatchSignoffVariant,\n"),
        "{rust}"
    );
    assert!(
        rust.contains(
            "        account_metas.push(AccountMeta::new_readonly(group.signoff, matches!(group.signoff_as, WatchSignoffVariant::Foreman)));\n"
        ),
        "{rust}"
    );
    let c = CClientGen(&PROGRAM_MANIFEST).to_string();
    assert!(
        c.contains("    HopperPubkey signoff;\n    HopperWatchSignoffVariant signoff_as;\n"),
        "{c}"
    );
    assert!(
        c.contains(
            "        out[at].is_signer = accounts->watches[i].signoff_as == HOPPER_WATCH_SIGNOFF_FOREMAN;\n"
        ),
        "{c}"
    );
    let python = PyInstructions(&PROGRAM_MANIFEST).to_string();
    assert!(
        python.contains(
            "        (\"signoff\", {\"writable\": False, \"signer\": False, \"variants\": {\"Foreman\": True, \"Roster\": False}}),\n"
        ),
        "{python}"
    );
}

#[test]
fn validate_takes_an_in_turn_field_to_its_end() {
    let good = pay_in_turn(&[hand(1), hand(2)], 1);
    let result = HopperSvm::new().process_built(&good, &pool(&[]), validate_in_turn_only);
    assert!(result.program_result.is_ok(), "{:?}", result.program_result);
    // Nothing was paid: the handler never ran.
    assert_eq!(word(&result.resulting_accounts[2], SHEET_OWED), 10);

    // Every group is checked, not only the first.
    let stranger = pay_in_turn(
        &[
            hand(1),
            HandKeys {
                sheet: sheet(2),
                wallet: wallet(3),
            },
        ],
        1,
    );
    let result = HopperSvm::new().process_built(&stranger, &pool(&[]), validate_in_turn_only);
    assert_eq!(
        result.program_result,
        Err(PayrollError::NotThisHandsWallet.into())
    );
}

/// A caller with the manifest and no keys builds the same instruction.
#[test]
fn a_builder_working_from_the_manifest_builds_what_the_keys_build() {
    use hopper_sdk::builder::{AccountMeta, BuildError, BuiltInstruction, InstructionBuilder};

    fn same<const A: usize, const D: usize>(keys: &Built<A, D>, built: &BuiltInstruction) {
        assert_eq!(built.program_id, *keys.program_id().as_array());
        assert_eq!(built.data, keys.data());
        let metas: std::vec::Vec<AccountMeta> = keys
            .accounts()
            .iter()
            .map(|meta| {
                AccountMeta::new(*meta.address.as_array(), meta.is_signer, meta.is_writable)
            })
            .collect();
        assert_eq!(built.accounts, metas);
    }
    let key = |address: Address| *address.as_array();
    let builder =
        |name: &str| InstructionBuilder::new(program_manifest(), key(PROGRAM_ID), name).unwrap();
    let hand_of = |n: u8| [key(sheet(n)), key(wallet(n))];

    // A `Rest`: a group a call.
    let rate = 3u64.to_le_bytes();
    let built = builder("pay_crew")
        .arg(&rate)
        .account(key(PAYMASTER))
        .account(key(PAYROLL))
        .group("crew", &hand_of(1))
        .group("crew", &hand_of(2))
        .build()
        .unwrap();
    same(&pay(&[hand(1), hand(2)], 3), &built);

    // An array, then the accounts the handler reads by hand.
    let keys = SwapShiftKeys {
        foreman: FOREMAN,
        pair: [SheetKeys { sheet: sheet(1) }, SheetKeys { sheet: sheet(2) }],
    };
    let with_two = payroll::ix::swap_and_count(&PROGRAM_ID, keys)
        .with_remaining(&[Meta::readonly(DOCK), Meta::readonly(ROSTER)])
        .unwrap();
    let swap_and_count = || {
        builder("swap_and_count")
            .account(key(FOREMAN))
            .group("pair", &[key(sheet(1))])
            .group("pair", &[key(sheet(2))])
            .remaining(AccountMeta::new(key(DOCK), false, false))
            .remaining(AccountMeta::new(key(ROSTER), false, false))
    };
    same(&with_two, &swap_and_count().build().unwrap());

    // An array whose group holds a choice, then a `Rest`. The first watch
    // is signed off by the foreman, who signs, and the second by the
    // roster, which does not. Which one was passed is the caller's to say.
    let built = builder("muster")
        .account(key(PAYROLL))
        .group("watches", &[key(sheet(1)), key(FOREMAN), key(DOCK)])
        .group("watches", &[key(sheet(2)), key(ROSTER), key(DOCK)])
        .group("crew", &hand_of(3))
        .signer(key(FOREMAN))
        .build()
        .unwrap();
    same(
        &muster(
            SignoffKey::Foreman(FOREMAN),
            SignoffKey::Roster(ROSTER),
            DOCK,
            &[hand(3)],
        ),
        &built,
    );

    // A count the program would refuse is refused before it is sent: one
    // sheet of a pair, a fifth hand, a third account after the pair.
    let refused = |builder: InstructionBuilder<'_>| builder.build().map(|_| ()).unwrap_err();
    assert_eq!(
        refused(
            builder("swap_and_count")
                .account(key(FOREMAN))
                .group("pair", &[key(sheet(1))])
        ),
        BuildError::GroupCountMismatch {
            group: 0,
            min: 2,
            max: 2,
            got: 1
        }
    );
    let mut crowded = builder("pay_crew")
        .arg(&rate)
        .account(key(PAYMASTER))
        .account(key(PAYROLL));
    for n in 1..=5 {
        crowded = crowded.group("crew", &hand_of(n));
    }
    assert_eq!(
        refused(crowded),
        BuildError::GroupCountMismatch {
            group: 0,
            min: 0,
            max: 4,
            got: 5
        }
    );
    assert_eq!(
        refused(swap_and_count().remaining(AccountMeta::new(key(PAYROLL), false, false))),
        BuildError::RemainingCountMismatch { max: 2, got: 3 }
    );
}
