//! One account slot that binds as one of several account types.
//!
//! A marina settles a night's stay. Two of its accounts are choices. Who
//! approves is the harbormaster's wallet, which signs, or the marina's
//! board, which is an account of the program and cannot sign. The slip is a
//! mooring the program holds for writing, or an account nobody has created,
//! when the slip is vacant.
//!
//! Every test builds its instruction from the context's keys and runs it
//! through the program's dispatcher. The keys name the variant passed, so
//! the signer flag on the approver comes from the variant and not from the
//! test.

#![cfg(feature = "proc-macros")]

use hopper::ix::{Built, IxKeys, Meta};
use hopper::layout::{write_header, HEADER_LEN};
use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm, ProcessResult};

#[hopper::error_code]
pub enum MarinaError {
    BoardTooSmall = 6_300,
    NotTheOfficeSlip = 6_301,
    NothingPaidIn = 6_302,
}

/// A boat in a slip.
#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 51, version = 1)]
pub struct Mooring {
    pub nights: WireU64,
}

/// The marina's board. One seat decides nothing.
#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 52, version = 1)]
pub struct Board {
    #[check(value >= 2, error = MarinaError::BoardTooSmall)]
    pub seats: u8,
}

/// What the marina has settled so far.
#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 53, version = 1)]
pub struct Ledger {
    pub settled: WireU64,
    pub by_board: WireU64,
    pub vacant: WireU64,
    pub witnessed: WireU64,
}

/// Who approves a settlement.
#[derive(OneOf)]
pub enum Approver<'info> {
    /// The harbormaster's wallet. It signs.
    Harbormaster(Signer<'info>),
    /// The marina's board, an account of this program.
    Board(State<'info, Board>),
}

/// A slip: a mooring, held for writing, or nothing yet.
#[derive(OneOf)]
pub enum Slip<'info> {
    Moored(StateMut<'info, Mooring>),
    Vacant(SystemAccount<'info>),
}

/// The same slip, read.
#[derive(OneOf)]
pub enum SlipView<'info> {
    Moored(State<'info, Mooring>),
    Vacant(SystemAccount<'info>),
}

/// The board behind a name of the marina's own.
pub type Seated<'info> = State<'info, Board>;

/// Anything at all, sorted by what it turns out to be. The first variant
/// spells its wrapper through an alias, and it is the same wrapper: the
/// board's rule still decides.
#[derive(OneOf)]
pub enum Sighting<'info> {
    Board(Seated<'info>),
    Mooring(State<'info, Mooring>),
    Other(UncheckedAccount<'info>),
}

#[derive(Accounts)]
pub struct Settle<'info> {
    pub approver: OneOf<Approver<'info>>,
    #[account(mut)]
    pub slip: OneOf<Slip<'info>>,
    pub ledger: StateMut<'info, Ledger>,
}

/// The slip at its derived address, and an approver that may be left out.
#[derive(Accounts)]
#[instruction(berth: u16, bump: u8)]
pub struct Inspect<'info> {
    #[account(seeds = [b"slip", &berth.to_le_bytes()], bump = bump)]
    pub slip: OneOf<SlipView<'info>>,
    pub witness: Option<OneOf<Approver<'info>>>,
    pub ledger: StateMut<'info, Ledger>,
}

/// The slip by the harbor office. A choice takes the rules that hold for
/// every variant: here one fixed address, and a balance, moored or vacant.
#[derive(Accounts)]
pub struct Office<'info> {
    #[account(
        address = OFFICE_SLIP @ MarinaError::NotTheOfficeSlip,
        constraint = slip.lamports() > 0 @ MarinaError::NothingPaidIn,
    )]
    pub slip: OneOf<SlipView<'info>>,
    pub ledger: StateMut<'info, Ledger>,
}

#[derive(Accounts)]
pub struct Sight<'info> {
    pub seen: UncheckedAccount<'info>,
    pub ledger: StateMut<'info, Ledger>,
}

/// Two slots that a caller may fill with one account.
#[derive(Accounts)]
pub struct Twice<'info> {
    pub ledger: StateMut<'info, Ledger>,
    pub seen: OneOf<Sighting<'info>>,
}

#[program(entrypoint = false)]
mod marina {
    use super::*;

    /// The handler matches on each choice. A mooring is written in place.
    #[instruction(0)]
    pub fn settle(ctx: Ctx<Settle>, nights: u64) -> ProgramResult {
        let seats = match &ctx.accounts.approver {
            Approver::Harbormaster(_) => 0,
            Approver::Board(board) => u64::from(board.seats),
        };
        match &mut ctx.accounts.slip {
            Slip::Moored(mooring) => mooring.nights.checked_add_assign(nights)?,
            Slip::Vacant(_) => ctx.accounts.ledger.vacant.checked_add_assign(1)?,
        }
        ctx.accounts.ledger.by_board.checked_add_assign(seats)?;
        ctx.accounts.ledger.settled.checked_add_assign(1)
    }

    /// A choice at a derived address, and one that may be absent.
    #[instruction(1, ctx_args = 2)]
    pub fn inspect(ctx: Ctx<Inspect>, berth: u16, bump: u8) -> ProgramResult {
        let _ = (berth, bump);
        let nights = match &ctx.accounts.slip {
            SlipView::Moored(mooring) => mooring.nights.get(),
            SlipView::Vacant(_) => 0,
        };
        let witnessed = match &ctx.accounts.witness {
            None => 0,
            Some(Approver::Harbormaster(_)) => 1,
            Some(Approver::Board(board)) => u64::from(board.seats),
        };
        ctx.accounts.ledger.settled.set(nights);
        ctx.accounts.ledger.witnessed.set(witnessed);
        Ok(())
    }

    /// A choice made by hand, on an account the context promised nothing
    /// about. The address comes back whichever variant bound.
    #[instruction(2)]
    pub fn sight(ctx: Ctx<Sight>) -> ProgramResult {
        let seen = ctx.accounts.seen.as_account();
        let sighting = Sighting::choose(seen, ctx.program_id())?;
        if sighting.address() != seen.address() {
            return Err(ProgramError::InvalidArgument);
        }
        let code = match &sighting {
            Sighting::Board(board) => 100 + u64::from(board.seats),
            Sighting::Mooring(mooring) => 200 + mooring.nights.get(),
            Sighting::Other(_) => 300,
        };
        ctx.accounts.ledger.witnessed.set(code);
        Ok(())
    }

    #[instruction(3)]
    pub fn twice(ctx: Ctx<Twice>) -> ProgramResult {
        let code = match &ctx.accounts.seen {
            Sighting::Board(_) => 1,
            Sighting::Mooring(_) => 2,
            Sighting::Other(_) => 3,
        };
        ctx.accounts.ledger.witnessed.set(code);
        Ok(())
    }

    /// A choice under an address and a rule of the field's own.
    #[instruction(4)]
    pub fn office(ctx: Ctx<Office>) -> ProgramResult {
        let nights = match &ctx.accounts.slip {
            SlipView::Moored(mooring) => mooring.nights.get(),
            SlipView::Vacant(_) => 0,
        };
        ctx.accounts.ledger.settled.set(nights);
        Ok(())
    }
}

const PROGRAM_ID: Address = Address::new([9; 32]);
const SYSTEM: Address = Address::new([0; 32]);
const HARBORMASTER: Address = Address::new([1; 32]);
const BOARD: Address = Address::new([2; 32]);
const SMALL_BOARD: Address = Address::new([3; 32]);
const MOORING: Address = Address::new([4; 32]);
const LEDGER: Address = Address::new([5; 32]);
const EMPTY_SLIP: Address = Address::new([6; 32]);
const STRANGER: Address = Address::new([7; 32]);
const OTHER_PROGRAM: Address = Address::new([8; 32]);
const OFFICE_SLIP: Address = Address::new([10; 32]);
const BODY: usize = HEADER_LEN;

fn drive<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    marina::process_instruction(&mut Context::new(program_id, accounts, instruction_data))
}

fn mooring_at(address: Address, nights: u64) -> AccountFixture {
    let mut data = vec![0u8; Mooring::LEN];
    write_header(
        &mut data,
        Mooring::DISC,
        Mooring::VERSION,
        &Mooring::LAYOUT_ID,
    )
    .unwrap();
    data[BODY..BODY + 8].copy_from_slice(&nights.to_le_bytes());
    AccountFixture::with_data(address, PROGRAM_ID, 1_000_000, data)
}

fn board_at(address: Address, seats: u8) -> AccountFixture {
    let mut data = vec![0u8; Board::LEN];
    write_header(&mut data, Board::DISC, Board::VERSION, &Board::LAYOUT_ID).unwrap();
    data[BODY] = seats;
    AccountFixture::with_data(address, PROGRAM_ID, 1_000_000, data)
}

fn ledger() -> AccountFixture {
    let mut data = vec![0u8; Ledger::LEN];
    write_header(&mut data, Ledger::DISC, Ledger::VERSION, &Ledger::LAYOUT_ID).unwrap();
    AccountFixture::with_data(LEDGER, PROGRAM_ID, 1_000_000, data)
}

/// Every account a test may name, with no privileges set: the built
/// instruction decides who signs and what is written.
fn pool(extra: &[AccountFixture]) -> std::vec::Vec<AccountFixture> {
    let mut accounts = vec![
        AccountFixture::new(HARBORMASTER, SYSTEM, 1_000_000, 0),
        board_at(BOARD, 3),
        board_at(SMALL_BOARD, 1),
        mooring_at(MOORING, 10),
        ledger(),
        AccountFixture::new(EMPTY_SLIP, SYSTEM, 0, 0),
        // A board-shaped account another program owns.
        {
            let mut stranger = board_at(STRANGER, 5);
            stranger.owner = OTHER_PROGRAM;
            stranger
        },
    ];
    accounts.extend_from_slice(extra);
    accounts
}

fn run<const A: usize, const D: usize>(
    instruction: &Built<A, D>,
    extra: &[AccountFixture],
) -> ProcessResult {
    HopperSvm::new().process_built(instruction, &pool(extra), drive)
}

fn word(result: &ProcessResult, account: usize, index: usize) -> u64 {
    let data = &result.resulting_accounts[account].data;
    let at = BODY + index * 8;
    u64::from_le_bytes(data[at..at + 8].try_into().unwrap())
}

fn settle(approver: ApproverKey, slip: SlipKey, nights: u64) -> Built<3, 9> {
    marina::ix::settle(
        &PROGRAM_ID,
        SettleKeys {
            approver,
            slip,
            ledger: LEDGER,
        },
        nights,
    )
}

// Ledger words.
const SETTLED: usize = 0;
const BY_BOARD: usize = 1;
const VACANT: usize = 2;
const WITNESSED: usize = 3;

#[test]
fn the_keys_name_the_variant_and_a_variant_that_signs_is_marked_a_signer() {
    let by_wallet = settle(
        ApproverKey::Harbormaster(HARBORMASTER),
        SlipKey::Moored(MOORING),
        1,
    );
    assert_eq!(
        by_wallet.accounts(),
        &[
            // The wallet variant signs. The field declares no signer.
            Meta::new(HARBORMASTER, true, false),
            // `mut` on the field, whichever variant is passed.
            Meta::new(MOORING, false, true),
            Meta::new(LEDGER, false, true),
        ]
    );

    let by_board = settle(ApproverKey::Board(BOARD), SlipKey::Vacant(EMPTY_SLIP), 1);
    assert_eq!(
        by_board.accounts(),
        &[
            Meta::new(BOARD, false, false),
            Meta::new(EMPTY_SLIP, false, true),
            Meta::new(LEDGER, false, true),
        ]
    );

    // The keys are plain values: one per account the caller names.
    let mut metas = [Meta::readonly(SYSTEM); 3];
    SettleKeys {
        approver: ApproverKey::Board(BOARD),
        slip: SlipKey::Moored(MOORING),
        ledger: LEDGER,
    }
    .metas(&PROGRAM_ID, &mut metas);
    assert_eq!(metas[0], Meta::new(BOARD, false, false));
    assert_eq!(<SettleKeys as IxKeys>::COUNT, 3);
}

#[test]
fn a_wallet_approves_and_the_mooring_is_written_in_place() {
    let result = run(
        &settle(
            ApproverKey::Harbormaster(HARBORMASTER),
            SlipKey::Moored(MOORING),
            4,
        ),
        &[],
    );
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(word(&result, 1, 0), 14);
    assert_eq!(word(&result, 2, SETTLED), 1);
    assert_eq!(word(&result, 2, BY_BOARD), 0);
    assert_eq!(word(&result, 2, VACANT), 0);
}

#[test]
fn the_board_approves_without_signing() {
    let result = run(
        &settle(ApproverKey::Board(BOARD), SlipKey::Moored(MOORING), 2),
        &[],
    );
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(word(&result, 1, 0), 12);
    assert_eq!(word(&result, 2, BY_BOARD), 3);
}

#[test]
fn a_slip_nobody_created_binds_as_vacant() {
    let result = run(
        &settle(ApproverKey::Board(BOARD), SlipKey::Vacant(EMPTY_SLIP), 2),
        &[],
    );
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(word(&result, 2, VACANT), 1);
    assert_eq!(word(&result, 2, SETTLED), 1);
    // Nothing was written to an account that holds no data.
    assert!(result.resulting_accounts[1].data.is_empty());
}

#[test]
fn an_account_no_variant_admits_is_refused_with_the_last_variants_error() {
    // Owned by another program: not a signer here, and not this program's
    // board. The board variant is last, so the refusal is its owner check.
    let result = run(
        &settle(ApproverKey::Board(STRANGER), SlipKey::Moored(MOORING), 1),
        &[],
    );
    assert_eq!(result.program_result, Err(ProgramError::IncorrectProgramId));

    // A wallet that does not sign is no harbormaster, and it is no board.
    let result = run(
        &settle(
            ApproverKey::Board(HARBORMASTER),
            SlipKey::Moored(MOORING),
            1,
        ),
        &[],
    );
    assert_eq!(result.program_result, Err(ProgramError::IncorrectProgramId));
}

#[test]
fn a_layout_rule_refuses_the_account_and_does_not_pass_it_on() {
    // A board with one seat is a board. Its rule fails, and that is the
    // error, with or without a variant after it.
    let result = run(
        &settle(ApproverKey::Board(SMALL_BOARD), SlipKey::Moored(MOORING), 1),
        &[],
    );
    assert_eq!(
        result.program_result,
        Err(MarinaError::BoardTooSmall.into())
    );

    // `Sighting` has a variant that admits every account, after the board.
    // A board that breaks its rule still does not reach it.
    let sight = marina::ix::sight(
        &PROGRAM_ID,
        SightKeys {
            seen: SMALL_BOARD,
            ledger: LEDGER,
        },
    );
    assert_eq!(
        run(&sight, &[]).program_result,
        Err(MarinaError::BoardTooSmall.into())
    );
}

#[test]
fn a_variant_that_writes_needs_the_account_writable() {
    // The field is `mut`, so the built instruction asks for it. Take the
    // flag away and the field's own check refuses before any variant runs.
    let mut instruction = settle(ApproverKey::Board(BOARD), SlipKey::Moored(MOORING), 1);
    instruction.accounts_mut()[1].is_writable = false;
    let result = run(&instruction, &[]);
    assert_eq!(result.program_result, Err(ProgramError::Immutable));
}

#[test]
fn validate_makes_the_same_decision_without_binding() {
    let good = settle(ApproverKey::Board(BOARD), SlipKey::Moored(MOORING), 1);
    let bad = settle(ApproverKey::Board(STRANGER), SlipKey::Moored(MOORING), 1);
    let small = settle(ApproverKey::Board(SMALL_BOARD), SlipKey::Moored(MOORING), 1);

    fn only_validate<'info>(
        program_id: &'info Address,
        accounts: &'info [AccountView<'info>],
        instruction_data: &'info [u8],
    ) -> ProgramResult {
        Settle::validate(&Context::new(program_id, accounts, instruction_data))
    }

    let svm = HopperSvm::new();
    assert_eq!(
        svm.process_built(&good, &pool(&[]), only_validate)
            .program_result,
        Ok(())
    );
    assert_eq!(
        svm.process_built(&bad, &pool(&[]), only_validate)
            .program_result,
        Err(ProgramError::IncorrectProgramId)
    );
    assert_eq!(
        svm.process_built(&small, &pool(&[]), only_validate)
            .program_result,
        Err(MarinaError::BoardTooSmall.into())
    );
}

#[test]
fn a_choice_sits_at_a_derived_address_and_may_be_left_out() {
    let berth = 0x0207u16;
    let (slip, bump) = InspectKeys::find_slip(&PROGRAM_ID, berth);
    assert_eq!(
        (slip, bump),
        hopper::pda::find_program_address(&[b"slip", &berth.to_le_bytes()], &PROGRAM_ID)
    );

    // Occupied, with a wallet as witness.
    let keys = InspectKeys {
        slip: SlipViewKey::Moored(slip),
        witness: Some(ApproverKey::Harbormaster(HARBORMASTER)),
        ledger: LEDGER,
    };
    let inspect = marina::ix::inspect(&PROGRAM_ID, keys, berth, bump);
    assert_eq!(inspect.accounts()[1], Meta::new(HARBORMASTER, true, false));
    let result = run(&inspect, &[mooring_at(slip, 6)]);
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(word(&result, 2, SETTLED), 6);
    assert_eq!(word(&result, 2, WITNESSED), 1);

    // Vacant: the address is one nobody funded. No witness.
    let keys = InspectKeys {
        slip: SlipViewKey::Vacant(slip),
        witness: None,
        ledger: LEDGER,
    };
    let inspect = marina::ix::inspect(&PROGRAM_ID, keys, berth, bump);
    assert_eq!(inspect.accounts()[1], Meta::readonly(PROGRAM_ID));
    let result = run(&inspect, &[]);
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(word(&result, 2, SETTLED), 0);
    assert_eq!(word(&result, 2, WITNESSED), 0);

    // The board as witness.
    let keys = InspectKeys {
        witness: Some(ApproverKey::Board(BOARD)),
        ..keys
    };
    let result = run(&marina::ix::inspect(&PROGRAM_ID, keys, berth, bump), &[]);
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(word(&result, 2, WITNESSED), 3);

    // A present witness that no variant admits is refused, not skipped.
    let keys = InspectKeys {
        witness: Some(ApproverKey::Board(STRANGER)),
        ..keys
    };
    let result = run(&marina::ix::inspect(&PROGRAM_ID, keys, berth, bump), &[]);
    assert_eq!(result.program_result, Err(ProgramError::IncorrectProgramId));

    // A mooring that is not at the slip's address.
    let keys = InspectKeys {
        slip: SlipViewKey::Moored(MOORING),
        witness: None,
        ledger: LEDGER,
    };
    let result = run(&marina::ix::inspect(&PROGRAM_ID, keys, berth, bump), &[]);
    assert_eq!(result.program_result, Err(ProgramError::InvalidSeeds));
}

#[test]
fn a_choice_takes_the_rules_that_hold_for_every_variant() {
    let office = |slip: SlipViewKey, at_the_office: &[AccountFixture]| {
        let keys = OfficeKeys {
            slip,
            ledger: LEDGER,
        };
        run(&marina::ix::office(&PROGRAM_ID, keys), at_the_office)
    };

    // A boat in the office slip.
    let result = office(
        SlipViewKey::Moored(OFFICE_SLIP),
        &[mooring_at(OFFICE_SLIP, 6)],
    );
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(word(&result, 1, SETTLED), 6);

    // Nobody in it, and a deposit paid in.
    let result = office(
        SlipViewKey::Vacant(OFFICE_SLIP),
        &[AccountFixture::new(OFFICE_SLIP, SYSTEM, 5, 0)],
    );
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(word(&result, 1, SETTLED), 0);

    // The field's rule refuses the account whichever variant it would be.
    let result = office(
        SlipViewKey::Vacant(OFFICE_SLIP),
        &[AccountFixture::new(OFFICE_SLIP, SYSTEM, 0, 0)],
    );
    assert_eq!(
        result.program_result,
        Err(MarinaError::NothingPaidIn.into())
    );

    // A mooring somewhere else is a mooring, and not this slip.
    let result = office(SlipViewKey::Moored(MOORING), &[]);
    assert_eq!(
        result.program_result,
        Err(MarinaError::NotTheOfficeSlip.into())
    );
}

#[test]
fn a_handler_can_make_the_choice_itself() {
    let sight = |seen: Address| {
        let result = run(
            &marina::ix::sight(
                &PROGRAM_ID,
                SightKeys {
                    seen,
                    ledger: LEDGER,
                },
            ),
            &[],
        );
        assert_eq!(result.program_result, Ok(()), "{seen:?}");
        word(&result, 1, WITNESSED)
    };
    assert_eq!(sight(BOARD), 103);
    assert_eq!(sight(MOORING), 210);
    // Neither: the last variant admits every account.
    assert_eq!(sight(HARBORMASTER), 300);
    assert_eq!(sight(STRANGER), 300);
}

#[test]
fn an_account_another_field_holds_is_refused_and_not_passed_on() {
    let twice = |seen: SightingKey| {
        run(
            &marina::ix::twice(
                &PROGRAM_ID,
                TwiceKeys {
                    ledger: LEDGER,
                    seen,
                },
            ),
            &[],
        )
    };
    let result = twice(SightingKey::Board(BOARD));
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(word(&result, 0, WITNESSED), 1);
    let result = twice(SightingKey::Other(HARBORMASTER));
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(word(&result, 0, WITNESSED), 3);

    // The ledger itself in the second slot. It is held for writing by the
    // first, so no variant can read what it is. That is an error. The
    // account does not fall through to the variant that admits everything.
    let result = twice(SightingKey::Other(LEDGER));
    assert_eq!(
        result.program_result,
        Err(ProgramError::AccountBorrowFailed)
    );
}

#[test]
fn the_context_says_what_it_checks_and_stays_out_of_nested_contexts() {
    const {
        // A choice binds where the typed accounts are built, so a context
        // with one is not embedded in another.
        assert!(!Settle::__HOPPER_EMBEDDABLE);
    }
    let described = Settle::VALIDATION_CHECKS.join("\n");
    assert!(
        described.contains("must be one of the account types `Approver<'_>` declares"),
        "{described}"
    );
}
