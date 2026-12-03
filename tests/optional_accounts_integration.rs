//! Optional accounts (Anchor ≥ 0.26 `Option<...>` parity), end to end.
//!
//! Anchor's optional-account calling convention, matched exactly so
//! ported clients work unchanged: an ABSENT optional account is passed
//! as THE PROGRAM'S OWN ID in that account slot. At bind time, a slot
//! whose address equals the executing program id binds `None` and skips
//! every check attached to that field; any other address takes the full
//! inner-wrapper path (all checks) and binds `Some(inner)`.
//!
//! These tests drive both arms through the hopper-svm harness:
//!
//! 1. absent  → handler sees `None`, succeeds, and the absent slot needs
//!    to satisfy ZERO constraints (not writable, not a signer, wrong
//!    owner; nothing is checked);
//! 2. present + valid → handler sees `Some`, with every declared check
//!    enforced and the wrapper fully usable (typed mutation);
//! 3. present + invalid (wrong owner / not writable / unsigned) → bind
//!    fails with byte-identical errors to a control context whose same
//!    fields are required.

#![cfg(feature = "proc-macros")]

use hopper::layout::{write_header, HEADER_LEN};
use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm};

// ── Program under test ─────────────────────────────────────────────

#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 61, version = 1)]
pub struct TipJar {
    pub total: WireU64,
}

/// Optional-account context. `referral` (a mutable layout account) and
/// `bonus_authority` (a signer) are conditionally present, the way an
/// optional referral / fee account is in real programs.
#[derive(hopper::Accounts)]
pub struct Tip<'info> {
    pub authority: Signer<'info>,

    #[account(mut)]
    pub jar: Account<'info, TipJar>,

    #[account(mut)]
    pub referral: Option<Account<'info, TipJar>>,

    pub bonus_authority: Option<Signer<'info>>,
}

/// Control: the same shape with both fields REQUIRED, so the
/// present-but-invalid arms can assert the optional path produces
/// byte-identical errors to the non-optional path.
#[derive(hopper::Accounts)]
pub struct TipRequired<'info> {
    pub authority: Signer<'info>,

    #[account(mut)]
    pub jar: Account<'info, TipJar>,

    #[account(mut)]
    pub referral: Account<'info, TipJar>,

    pub bonus_authority: Signer<'info>,
}

// ── Handlers ───────────────────────────────────────────────────────

/// data[0] / data[1] carry the caller's expectation for referral /
/// bonus_authority presence so the handler can assert the bound
/// `Option` mirrors the slot address exactly.
fn tip_handler<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    let mut ctx = Context::new(program_id, accounts, instruction_data);
    let bound = Tip::bind(&mut ctx)?;

    let expect_referral = instruction_data[0] == 1;
    let expect_bonus = instruction_data[1] == 1;
    assert_eq!(
        bound.accounts.referral.is_some(),
        expect_referral,
        "referral presence must mirror the slot address"
    );
    assert_eq!(
        bound.accounts.bonus_authority.is_some(),
        expect_bonus,
        "bonus_authority presence must mirror the slot address"
    );
    // The presence-aware accessor (the facade-less spelling) agrees
    // with the typed facade.
    assert_eq!(bound.referral_account_opt()?.is_some(), expect_referral);
    assert_eq!(bound.bonus_authority_account_opt()?.is_some(), expect_bonus);

    // Required account: always usable.
    bound
        .accounts
        .jar
        .with_mut(|jar| jar.total.checked_add_assign(10))?;

    // Present optional: a fully-validated typed wrapper.
    if let Some(referral) = &bound.accounts.referral {
        referral.with_mut(|r| r.total.checked_add_assign(1))?;
    }
    if let Some(bonus) = &bound.accounts.bonus_authority {
        assert_ne!(
            bonus.key(),
            program_id,
            "a present optional can never carry the program id"
        );
    }
    Ok(())
}

fn tip_required_handler<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    let mut ctx = Context::new(program_id, accounts, instruction_data);
    let _bound = TipRequired::bind(&mut ctx)?;
    Ok(())
}

// ── Fixtures ───────────────────────────────────────────────────────

const PROGRAM_ID: Address = Address::new_from_array([9u8; 32]);
const FOREIGN_OWNER: Address = Address::new_from_array([7u8; 32]);

#[derive(hopper::Accounts)]
pub struct Observe<'info> {
    #[account(owner = FOREIGN_OWNER)]
    pub jar: Account<'info, TipJar>,
}

fn jar_fixture(addr_byte: u8) -> AccountFixture {
    jar_fixture_owned_by(addr_byte, PROGRAM_ID)
}

fn jar_fixture_owned_by(addr_byte: u8, owner: Address) -> AccountFixture {
    let mut data = vec![0u8; TipJar::LEN];
    write_header(&mut data, TipJar::DISC, TipJar::VERSION, &TipJar::LAYOUT_ID).unwrap();
    AccountFixture::with_data(
        Address::new_from_array([addr_byte; 32]),
        owner,
        1_000_000,
        data,
    )
    .writable()
}

/// The Anchor absence convention: the slot carries the executing
/// program's own id. Deliberately NOT writable, NOT a signer, empty,
/// and owned by nobody in particular, an absent optional must satisfy
/// ZERO constraints because none of its checks run.
fn absent_fixture() -> AccountFixture {
    AccountFixture::new(PROGRAM_ID, Address::new_from_array([0u8; 32]), 1, 0)
}

fn signer_fixture(addr_byte: u8) -> AccountFixture {
    AccountFixture::new(
        Address::new_from_array([addr_byte; 32]),
        Address::new_from_array([0u8; 32]),
        1_000_000,
        0,
    )
    .signer()
}

fn jar_total(fixture: &AccountFixture) -> u64 {
    u64::from_le_bytes(fixture.data[HEADER_LEN..HEADER_LEN + 8].try_into().unwrap())
}

#[hopper::program(entrypoint = false)]
mod approvals {
    use super::*;

    #[instruction(0)]
    pub fn credit(ctx: Ctx<Tip>, amount: u64) -> ProgramResult {
        let approver = hopper::guards::account_when(ctx.accounts.bonus_authority, amount > 10)?;
        if let Some(signer) = approver {
            if signer.key() != &Address::new_from_array([0x54; 32]) {
                return Err(ProgramError::IncorrectAuthority);
            }
        }
        ctx.accounts
            .jar
            .with_mut(|jar| jar.total.checked_add_assign(amount))
    }

    // An endorsement also awards a bonus below the required-signature threshold.
    #[instruction(1)]
    pub fn credit_with_endorsement(ctx: Ctx<Tip>, amount: u64) -> ProgramResult {
        let signer = &ctx.accounts.bonus_authority;
        hopper::guards::account_when(signer.as_ref(), amount > 10)?;
        let bonus = u64::from(signer.is_some());
        ctx.accounts.jar.with_mut(|jar| {
            jar.total.checked_add_assign(amount)?;
            jar.total.checked_add_assign(bonus)
        })
    }

    #[instruction(2)]
    #[outcome(credit(jar.total) = expected)]
    pub fn checked_endorsement(ctx: Ctx<Tip>, amount: u64, expected: u64) -> ProgramResult {
        credit_with_endorsement(ctx, amount)
    }

    #[instruction(3)]
    #[outcome(credit(jar.total) = amount, equals(jar.total) = final_total)]
    pub fn checked_bump(ctx: Ctx<Tip>, amount: u64, final_total: WireU64) -> ProgramResult {
        ctx.accounts.jar.with_mut(|jar| {
            if amount == 0 {
                return Ok(());
            }
            jar.total.checked_add_assign(1)
        })
    }

    #[instruction(4)]
    #[outcome(debit(jar.total) = debit, credit(referral.total) = credit)]
    pub fn transfer(ctx: Ctx<TipRequired>, debit: u64, credit: u64) -> ProgramResult {
        ctx.accounts
            .jar
            .with_mut(|jar| jar.total.checked_sub_assign(3))?;
        ctx.accounts
            .referral
            .with_mut(|jar| jar.total.checked_add_assign(3))
    }

    #[instruction(5)]
    #[outcome(equals(jar.total) = final_total)]
    pub fn observe(_ctx: Ctx<Observe>, final_total: WireU64) -> ProgramResult {
        Ok(())
    }

    #[instruction(6)]
    #[transition(debit(jar.total) = amount)]
    pub fn withdraw(ctx: Ctx<Tip>, amount: u64) -> ProgramResult {}

    #[instruction(7)]
    #[transition(equals(jar.total) = final_total)]
    pub fn set_total(ctx: Ctx<Tip>, final_total: WireU64) -> ProgramResult {}
}

#[test]
fn compiled_transitions_set_and_debit_the_declared_field() {
    let run = |tag, amount: u64| {
        let mut jar = jar_fixture(0x52);
        jar.data[HEADER_LEN..HEADER_LEN + 8].copy_from_slice(&11u64.to_le_bytes());
        let bytes = [&[tag][..], &amount.to_le_bytes()].concat();
        HopperSvm::new().process_instruction(
            PROGRAM_ID,
            &bytes,
            &[signer_fixture(0x51), jar],
            |id, views, bytes| approvals::process_instruction(&mut Context::new(id, views, bytes)),
        )
    };
    let debit = run(6, 10);
    assert_eq!(debit.program_result, Ok(()));
    assert_eq!(jar_total(&debit.resulting_accounts[1]), 1);
    assert_eq!(
        run(6, 12).program_result,
        Err(ProgramError::ArithmeticOverflow)
    );
    let set = run(7, 41);
    assert_eq!(set.program_result, Ok(()));
    assert_eq!(jar_total(&set.resulting_accounts[1]), 41);
    use hopper::__macro_support::TransitionInteger;
    let mut signed = WireI64::new(-3);
    assert_eq!(signed.credit(5), Ok(()));
    assert_eq!(signed.get(), 2);
    assert_eq!(signed.debit(-1), Err(ProgramError::InvalidInstructionData));
    assert_eq!(signed.get(), 2);
}

#[test]
fn field_outcomes_follow_actual_optional_paths_and_original_errors() {
    let run = |tag: u8, first: u64, second: u64, accounts: &[AccountFixture]| {
        let data = [&[tag][..], &first.to_le_bytes(), &second.to_le_bytes()].concat();
        HopperSvm::new()
            .process_instruction(PROGRAM_ID, &data, accounts, |id, views, bytes| {
                approvals::process_instruction(&mut Context::new(id, views, bytes))
            })
            .program_result
    };
    let mut jar = jar_fixture(0x52);
    jar.data[HEADER_LEN..HEADER_LEN + 8].copy_from_slice(&5u64.to_le_bytes());
    let absent = [signer_fixture(0x51), jar.clone()];
    let present = [
        signer_fixture(0x51),
        jar.clone(),
        absent_fixture(),
        signer_fixture(0x54),
    ];
    let mismatch = Err(ProgramError::InvalidAccountData);
    assert_eq!(run(2, 10, 10, &absent), Ok(()));
    assert_eq!(run(2, 10, 11, &absent), mismatch);
    assert_eq!(run(2, 10, 11, &present), Ok(()));
    assert_eq!(run(2, 10, 10, &present), mismatch);
    assert_eq!(
        run(2, 12, 12, &absent),
        Err(ProgramError::NotEnoughAccountKeys)
    );
    assert_eq!(run(3, 1, 6, &absent), Ok(()));
    assert_eq!(run(3, 2, 6, &absent), mismatch);
    assert_eq!(run(3, 0, 5, &absent), Ok(()));
    assert_eq!(run(3, 0, 0, &absent), mismatch);
    let mut full = jar.clone();
    full.data[HEADER_LEN..HEADER_LEN + 8].copy_from_slice(&u64::MAX.to_le_bytes());
    assert_eq!(
        run(3, 1, 0, &[signer_fixture(0x51), full]),
        Err(ProgramError::ArithmeticOverflow)
    );
    let pair = [
        signer_fixture(0x51),
        jar,
        jar_fixture(0x53),
        signer_fixture(0x54),
    ];
    assert_eq!(run(4, 3, 3, &pair), Ok(()));
    assert_eq!(run(4, 2, 3, &pair), mismatch);
    assert_eq!(run(4, 3, 4, &pair), mismatch);
}

#[test]
fn field_outcome_preserves_the_contexts_declared_foreign_owner() {
    let run = |owner: Address, total: u64| {
        let mut jar = jar_fixture_owned_by(0x52, owner);
        jar.is_writable = false;
        let data = [&[5][..], &total.to_le_bytes()].concat();
        HopperSvm::new()
            .process_instruction(PROGRAM_ID, &data, &[jar], |id, views, bytes| {
                approvals::process_instruction(&mut Context::new(id, views, bytes))
            })
            .program_result
    };
    assert_eq!(run(FOREIGN_OWNER, 0), Ok(()));
    assert_eq!(run(FOREIGN_OWNER, 1), Err(ProgramError::InvalidAccountData));
    assert!(run(PROGRAM_ID, 0).is_err());
}

#[test]
fn a_conditional_signer_enforces_a_threshold_before_mutation() {
    fn dispatch<'a>(
        program: &'a Address,
        accounts: &'a [AccountView<'a>],
        data: &'a [u8],
    ) -> ProgramResult {
        approvals::process_instruction(&mut Context::new(program, accounts, data))
    }
    let execute = |tag: u8, amount: u64, signer: Option<AccountFixture>| {
        let mut accounts = vec![signer_fixture(0x51), jar_fixture(0x52)];
        if let Some(signer) = signer {
            accounts.extend([absent_fixture(), signer]);
        }
        let data = [&[tag][..], &amount.to_le_bytes()].concat();
        HopperSvm::new().process_instruction(PROGRAM_ID, &data, &accounts, dispatch)
    };
    let run = |amount, signer| execute(0, amount, signer);
    let small = run(10, None);
    assert_eq!(small.program_result, Ok(()));
    assert_eq!(jar_total(&small.resulting_accounts[1]), 10);
    let missing = run(11, None);
    assert_eq!(
        missing.program_result,
        Err(ProgramError::NotEnoughAccountKeys)
    );
    assert_eq!(jar_total(&missing.resulting_accounts[1]), 0);
    assert_eq!(
        run(11, Some(signer_fixture(0x55))).program_result,
        Err(ProgramError::IncorrectAuthority)
    );
    let mut unsigned = signer_fixture(0x54);
    unsigned.is_signer = false;
    assert_eq!(
        run(11, Some(unsigned)).program_result,
        Err(ProgramError::MissingRequiredSignature)
    );
    let approved = run(11, Some(signer_fixture(0x54)));
    assert_eq!(approved.program_result, Ok(()));
    assert_eq!(jar_total(&approved.resulting_accounts[1]), 11);
    let report: serde_json::Value =
        serde_json::from_str(approvals::__HOPPER_SOURCE_CALLS_JSON).unwrap();
    let rules = report["handlers"][0]["accountConditions"]
        .as_array()
        .unwrap();
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0]["role"], "bonus_authority");
    assert_eq!(
        rules[0]["condition"].as_str().unwrap().replace(' ', ""),
        "amount>10"
    );
    assert_eq!(
        report["handlers"][1]["accountConditions"],
        report["handlers"][0]["accountConditions"]
    );
    let unendorsed = execute(1, 10, None);
    let endorsed = execute(1, 10, Some(signer_fixture(0x54)));
    assert_eq!(unendorsed.program_result, Ok(()));
    assert_eq!(endorsed.program_result, Ok(()));
    assert_eq!(jar_total(&unendorsed.resulting_accounts[1]), 10);
    assert_eq!(jar_total(&endorsed.resulting_accounts[1]), 11);
}

// ── Arm 1: absent → None, zero checks ──────────────────────────────

#[test]
fn absent_optionals_bind_none_and_perform_zero_checks() {
    // The absent slots violate every constraint their fields declare
    // when present (`mut` referral is not writable; `bonus_authority`
    // is not a signer), binding succeeds anyway because absence skips
    // the checks entirely.
    let accounts = [
        signer_fixture(0x21),
        jar_fixture(0x22),
        absent_fixture(),
        absent_fixture(),
    ];
    let result = HopperSvm::new().process_instruction(
        PROGRAM_ID,
        &[0, 0], // handler must see None / None
        &accounts,
        tip_handler,
    );
    assert!(
        result.program_result.is_ok(),
        "absent optionals must bind None and succeed: {:?}",
        result.program_result
    );
    // The required jar was mutated; the absent slots were not touched.
    assert_eq!(jar_total(&result.resulting_accounts[1]), 10);
    assert_eq!(result.resulting_accounts[2], accounts[2]);
    assert_eq!(result.resulting_accounts[3], accounts[3]);
}

/// A trailing optional may be left out of the transaction entirely: an
/// older client that predates an appended optional binds `None`, the same
/// as the program-id filler. Required slots are still demanded.
#[test]
fn trailing_optionals_may_be_omitted_entirely() {
    assert_eq!(Tip::ACCOUNT_COUNT, 4);
    assert_eq!(Tip::REQUIRED_ACCOUNT_COUNT, 2);
    assert_eq!(TipRequired::REQUIRED_ACCOUNT_COUNT, 4);

    // Both trailing optionals omitted.
    let accounts = [signer_fixture(0x51), jar_fixture(0x52)];
    let result = HopperSvm::new().process_instruction(PROGRAM_ID, &[0, 0], &accounts, tip_handler);
    assert!(
        result.program_result.is_ok(),
        "omitted trailing optionals must bind None: {:?}",
        result.program_result
    );
    assert_eq!(jar_total(&result.resulting_accounts[1]), 10);

    // The first optional as the filler, the last one omitted.
    let accounts = [signer_fixture(0x53), jar_fixture(0x54), absent_fixture()];
    let result = HopperSvm::new().process_instruction(PROGRAM_ID, &[0, 0], &accounts, tip_handler);
    assert!(result.program_result.is_ok(), "{:?}", result.program_result);

    // The first optional present and checked, the last one omitted.
    let accounts = [signer_fixture(0x55), jar_fixture(0x56), jar_fixture(0x57)];
    let result = HopperSvm::new().process_instruction(PROGRAM_ID, &[1, 0], &accounts, tip_handler);
    assert!(result.program_result.is_ok(), "{:?}", result.program_result);
    assert_eq!(jar_total(&result.resulting_accounts[2]), 1);

    // A required slot can never be omitted.
    let accounts = [signer_fixture(0x58), jar_fixture(0x59), jar_fixture(0x5a)];
    let result =
        HopperSvm::new().process_instruction(PROGRAM_ID, &[], &accounts, tip_required_handler);
    assert_eq!(
        result.program_result,
        Err(ProgramError::NotEnoughAccountKeys),
        "a missing required slot is still NotEnoughAccountKeys"
    );
}

/// The same program-id-in-slot accounts fed to the REQUIRED control
/// context fail its checks, absence semantics apply only to fields
/// declared `Option<..>`.
#[test]
fn program_id_slot_in_a_required_context_is_not_special() {
    let accounts = [
        signer_fixture(0x31),
        jar_fixture(0x32),
        absent_fixture(),
        absent_fixture(),
    ];
    let result =
        HopperSvm::new().process_instruction(PROGRAM_ID, &[], &accounts, tip_required_handler);
    assert!(
        result.program_result.is_err(),
        "a required field must still run its checks against a program-id slot"
    );
}

// ── Arm 2: present + valid → Some, all checks, fully usable ────────

#[test]
fn present_optionals_bind_some_with_checks_enforced_and_typed_access() {
    let accounts = [
        signer_fixture(0x41),
        jar_fixture(0x42),
        jar_fixture(0x43),    // present, valid, writable
        signer_fixture(0x44), // present, signed
    ];
    let result = HopperSvm::new().process_instruction(
        PROGRAM_ID,
        &[1, 1], // handler must see Some / Some
        &accounts,
        tip_handler,
    );
    assert!(
        result.program_result.is_ok(),
        "valid present optionals must bind Some: {:?}",
        result.program_result
    );
    // Both the required jar and the present optional referral were
    // mutated through their typed wrappers.
    assert_eq!(jar_total(&result.resulting_accounts[1]), 10);
    assert_eq!(jar_total(&result.resulting_accounts[2]), 1);
}

// ── Arm 3: present + invalid → same error as the required form ─────

fn run_both(
    accounts: &[AccountFixture; 4],
) -> (
    Result<(), hopper::__runtime::ProgramError>,
    Result<(), hopper::__runtime::ProgramError>,
) {
    let optional = HopperSvm::new()
        .process_instruction(PROGRAM_ID, &[1, 1], accounts, tip_handler)
        .program_result;
    let required = HopperSvm::new()
        .process_instruction(PROGRAM_ID, &[1, 1], accounts, tip_required_handler)
        .program_result;
    (optional, required)
}

#[test]
fn present_optional_with_wrong_owner_fails_exactly_like_required() {
    let accounts = [
        signer_fixture(0x51),
        jar_fixture(0x52),
        // Present (address != program id) but owned by a foreign
        // program: the gated owner check must fire.
        jar_fixture_owned_by(0x53, Address::new_from_array([7u8; 32])),
        signer_fixture(0x54),
    ];
    let (optional, required) = run_both(&accounts);
    assert!(optional.is_err(), "wrong owner must fail the optional path");
    assert_eq!(
        optional, required,
        "a present optional must fail with the exact error the required form produces"
    );
}

#[test]
fn present_optional_not_writable_fails_exactly_like_required() {
    let mut referral = jar_fixture(0x63);
    referral.is_writable = false; // valid account, missing the `mut` grant
    let accounts = [
        signer_fixture(0x61),
        jar_fixture(0x62),
        referral,
        signer_fixture(0x64),
    ];
    let (optional, required) = run_both(&accounts);
    assert!(
        optional.is_err(),
        "a present optional `mut` account must be writable"
    );
    assert_eq!(optional, required);
}

#[test]
fn present_optional_signer_unsigned_fails_exactly_like_required() {
    let mut bonus = signer_fixture(0x74);
    bonus.is_signer = false; // present but did not sign
    let accounts = [
        signer_fixture(0x71),
        jar_fixture(0x72),
        jar_fixture(0x73),
        bonus,
    ];
    let (optional, required) = run_both(&accounts);
    assert!(
        optional.is_err(),
        "a present optional Signer must have signed"
    );
    assert_eq!(optional, required);
}

// ── Published surface: slots, schema, docs ─────────────────────────

#[test]
fn optional_slots_still_count_and_schema_publishes_optionality() {
    // An absent optional still occupies its account slot (Anchor
    // convention without `allow-missing-optionals`).
    assert_eq!(Tip::ACCOUNT_COUNT, 4);
    assert_eq!(TipRequired::ACCOUNT_COUNT, 4);

    let meta = Tip::SCHEMA_METADATA;
    assert!(!meta.accounts[0].optional);
    assert!(!meta.accounts[1].optional);
    assert!(meta.accounts[2].optional);
    assert!(meta.accounts[3].optional);
    // Optionality publishes the INNER role, not the literal `Option`.
    assert_eq!(meta.accounts[2].kind, "TipJar");
    assert_eq!(meta.accounts[2].layout_ref, "TipJar");
    assert_eq!(meta.accounts[3].kind, "Signer");
    assert!(TipRequired::SCHEMA_METADATA
        .accounts
        .iter()
        .all(|a| !a.optional));

    // The published check docs name the skip contract for optional
    // fields so auditors see the conditionality without reading source.
    assert!(Tip::VALIDATION_CHECKS
        .iter()
        .any(|c| c.contains("(referral) is optional")));
    assert!(Tip::VALIDATION_CHECKS
        .iter()
        .any(|c| c.contains("(bonus_authority) is optional")));
    assert!(TipRequired::VALIDATION_CHECKS
        .iter()
        .all(|c| !c.contains("is optional")));
}

/// A stored bump belongs to a present account. An absent optional must not
/// read its placeholder or attempt to gather a bump from a missing slot.
#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 62, version = 1)]
pub struct OptionalPdaState {
    #[bump]
    pub bump: u8,
}

#[derive(hopper::Accounts)]
pub struct OptionalPda<'info> {
    pub authority: Signer<'info>,
    #[account(seeds = [b"optional"], bump = stored)]
    pub referral: Option<Account<'info, OptionalPdaState>>,
}

fn optional_pda_handler<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    let mut ctx = Context::new(program_id, accounts, instruction_data);
    let bound = OptionalPda::bind(&mut ctx)?;
    match instruction_data {
        [0] => {
            assert!(bound.accounts.referral.is_none());
            assert_eq!(bound.bumps().referral, 0);
        }
        [1, bump] => {
            assert!(bound.accounts.referral.is_some());
            assert_eq!(bound.bumps().referral, *bump);
        }
        _ => return Err(ProgramError::InvalidInstructionData),
    }
    Ok(())
}

#[test]
fn optional_stored_bump_is_gathered_only_for_a_present_pda() {
    let svm = HopperSvm::new();
    let authority = signer_fixture(0x71);
    for fixtures in [
        vec![authority.clone()],
        vec![authority.clone(), absent_fixture()],
    ] {
        let result = svm.process_instruction(PROGRAM_ID, &[0], &fixtures, optional_pda_handler);
        assert_eq!(result.program_result, Ok(()));
        assert_eq!(result.resulting_accounts, fixtures);
    }
    let (address, bump) = hopper::pda::find_program_address(&[b"optional"], &PROGRAM_ID);
    let mut bytes = vec![0; OptionalPdaState::LEN];
    write_header(
        &mut bytes,
        OptionalPdaState::DISC,
        OptionalPdaState::VERSION,
        &OptionalPdaState::LAYOUT_ID,
    )
    .unwrap();
    bytes[HEADER_LEN] = bump;
    let mut pda = AccountFixture::with_data(address, PROGRAM_ID, 1_000_000, bytes);
    let result = svm.process_instruction(
        PROGRAM_ID,
        &[1, bump],
        &[authority.clone(), pda.clone()],
        optional_pda_handler,
    );
    assert_eq!(result.program_result, Ok(()));
    pda.address = Address::new_from_array([0x72; 32]);
    let result = svm.process_instruction(
        PROGRAM_ID,
        &[1, bump],
        &[authority, pda],
        optional_pda_handler,
    );
    assert!(result.program_result.is_err());
}


#[test]
fn host_validation_reports_the_failing_generated_role() {
    let accounts = [
        signer_fixture(0x51),
        jar_fixture(0x52),
        jar_fixture_owned_by(0x53, FOREIGN_OWNER),
    ];
    let (result, failures) = hopper::hopper_runtime::diagnostics::capture(|| {
        HopperSvm::new().process_instruction(PROGRAM_ID, &[1, 0], &accounts, tip_handler)
    });
    assert!(result.program_result.is_err());
    assert_eq!(failures.len(), 1);
    let failure = &failures[0];
    assert_eq!(failure.program_id, PROGRAM_ID);
    assert_eq!(failure.context, "Tip");
    assert_eq!(failure.role, "referral");
    assert_eq!(failure.slot, 2);
    assert_eq!(Err(failure.error.clone()), result.program_result);
}
