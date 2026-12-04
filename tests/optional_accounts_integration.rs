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

const OPTIONAL_INFERRED_SEED: &[u8] = b"optional-inferred";
const OPTIONAL_STORED_SEED: &[u8] = b"optional-stored";
const OPTIONAL_EXPLICIT_SEED: &[u8] = b"optional-explicit";
const OPTIONAL_TYPED_SEED: &[u8] = b"optional-typed";

#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 62, version = 1)]
pub struct OptionalBumped {
    #[bump]
    pub bump: u8,
}

fn optional_explicit_bump() -> u8 {
    hopper::pda::find_program_address(&[OPTIONAL_EXPLICIT_SEED], &PROGRAM_ID).1
}

fn optional_typed_seeds() -> [&'static [u8]; 1] {
    [OPTIONAL_TYPED_SEED]
}

#[derive(hopper::Accounts)]
pub struct OptionalPdas<'info> {
    pub authority: Signer<'info>,

    #[account(seeds = [OPTIONAL_INFERRED_SEED], bump)]
    pub inferred: Option<UncheckedAccount<'info>>,

    #[account(seeds = [OPTIONAL_STORED_SEED], bump = stored)]
    pub stored: Option<Account<'info, OptionalBumped>>,

    #[account(seeds = [OPTIONAL_EXPLICIT_SEED], bump = optional_explicit_bump())]
    pub explicit: Option<UncheckedAccount<'info>>,

    #[account(seeds_fn = optional_typed_seeds())]
    pub typed: Option<UncheckedAccount<'info>>,
}

fn optional_pdas_handler<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    let mut ctx = Context::new(program_id, accounts, instruction_data);
    OptionalPdas::validate(&ctx)?;
    let gathered = OptionalPdas::__hopper_gather_bumps_at::<0>(&ctx)?;
    let bound = OptionalPdas::bind(&mut ctx)?;
    let bumps = bound.bumps();
    let expected = |index| instruction_data.get(index).copied();

    assert_eq!(bumps.inferred, expected(0));
    assert_eq!(bumps.stored, expected(1));
    assert_eq!(bumps.explicit, expected(2));
    assert_eq!(bumps.typed, expected(3));
    assert_eq!(gathered.inferred, bumps.inferred);
    assert_eq!(gathered.stored, bumps.stored);
    assert_eq!(gathered.explicit, bumps.explicit);
    assert_eq!(gathered.typed, bumps.typed);
    assert_eq!(bound.accounts.inferred.is_some(), bumps.inferred.is_some());
    assert_eq!(bound.accounts.stored.is_some(), bumps.stored.is_some());
    assert_eq!(bound.accounts.explicit.is_some(), bumps.explicit.is_some());
    assert_eq!(bound.accounts.typed.is_some(), bumps.typed.is_some());
    Ok(())
}

#[test]
fn optional_pdas_preserve_absence_and_verified_bumps() {
    let run = |accounts: &[AccountFixture], data: &[u8]| {
        HopperSvm::new()
            .process_instruction(PROGRAM_ID, data, accounts, optional_pdas_handler)
            .program_result
    };

    // Both supported absence encodings skip all four bump paths.
    assert_eq!(run(&[signer_fixture(0x71)], &[]), Ok(()));
    assert_eq!(
        run(
            &[
                signer_fixture(0x71),
                absent_fixture(),
                absent_fixture(),
                absent_fixture(),
                absent_fixture(),
            ],
            &[],
        ),
        Ok(())
    );

    let (inferred, inferred_bump) =
        hopper::pda::find_program_address(&[OPTIONAL_INFERRED_SEED], &PROGRAM_ID);
    let (stored, stored_bump) =
        hopper::pda::find_program_address(&[OPTIONAL_STORED_SEED], &PROGRAM_ID);
    let (explicit, explicit_bump) =
        hopper::pda::find_program_address(&[OPTIONAL_EXPLICIT_SEED], &PROGRAM_ID);
    let (typed, typed_bump) =
        hopper::pda::find_program_address(&[OPTIONAL_TYPED_SEED], &PROGRAM_ID);

    let mut stored_data = vec![0u8; OptionalBumped::LEN];
    write_header(
        &mut stored_data,
        OptionalBumped::DISC,
        OptionalBumped::VERSION,
        &OptionalBumped::LAYOUT_ID,
    )
    .unwrap();
    stored_data[OptionalBumped::CANONICAL_BUMP_ABS_OFFSET as usize] = stored_bump;
    let unchecked = |address| AccountFixture::new(address, Address::new_from_array([0; 32]), 1, 0);
    let present = [
        signer_fixture(0x71),
        unchecked(inferred),
        AccountFixture::with_data(stored, PROGRAM_ID, 1_000_000, stored_data),
        unchecked(explicit),
        unchecked(typed),
    ];
    let expected = [inferred_bump, stored_bump, explicit_bump, typed_bump];
    assert_eq!(run(&present, &expected), Ok(()));
    assert_eq!(run(&present[..3], &expected[..2]), Ok(()));

    // Presence never bypasses address or layout validation.
    for slot in 1..present.len() {
        let mut wrong = present.clone();
        wrong[slot] = unchecked(Address::new_from_array([0x42; 32]));
        assert!(run(&wrong, &expected).is_err());
    }
    let mut wrong_bump = present.clone();
    wrong_bump[2].data[OptionalBumped::CANONICAL_BUMP_ABS_OFFSET as usize] ^= 1;
    assert!(run(&wrong_bump, &expected).is_err());
}

const FIXED_REGISTRY_PROGRAM: Address = Address::new_from_array([0x42; 32]);

#[derive(hopper::Accounts)]
pub struct FixedPdas<'info> {
    #[account(seeds = [b"registry", b"v1"], bump, seeds::program = const { FIXED_REGISTRY_PROGRAM })]
    pub registry: UncheckedAccount<'info>,

    #[account(
        seeds = [b"config"],
        bump,
        seeds::program = ::hopper::address!("11111111111111111111111111111111")
    )]
    pub config: Option<UncheckedAccount<'info>>,
}

fn fixed_pdas_handler<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    let mut ctx = Context::new(program_id, accounts, instruction_data);
    FixedPdas::validate(&ctx)?;
    let gathered = FixedPdas::__hopper_gather_bumps_at::<0>(&ctx)?;
    let bound = FixedPdas::bind(&mut ctx)?;
    assert_eq!(bound.bumps().registry, instruction_data[0]);
    assert_eq!(bound.bumps().config, instruction_data.get(1).copied());
    assert_eq!(bound.bumps().registry, gathered.registry);
    assert_eq!(bound.bumps().config, gathered.config);
    assert_eq!(bound.accounts.config.is_some(), gathered.config.is_some());
    Ok(())
}

#[test]
fn fixed_pdas_match_runtime_derivation_and_preserve_presence() {
    let (registry, registry_bump) =
        hopper::pda::find_program_address(&[b"registry", b"v1"], &FIXED_REGISTRY_PROGRAM);
    let system = Address::new_from_array([0; 32]);
    let (config, config_bump) = hopper::pda::find_program_address(&[b"config"], &system);
    let account = |address| AccountFixture::new(address, system, 1, 0);
    let run = |accounts: &[AccountFixture], data: &[u8]| {
        HopperSvm::new()
            .process_instruction(PROGRAM_ID, data, accounts, fixed_pdas_handler)
            .program_result
    };
    let present = [account(registry), account(config)];
    assert_eq!(run(&present, &[registry_bump, config_bump]), Ok(()));
    assert_eq!(run(&present[..1], &[registry_bump]), Ok(()));
    assert_eq!(
        run(&[account(registry), absent_fixture()], &[registry_bump]),
        Ok(())
    );

    // A PDA under the executing program is not interchangeable with one
    // under the constant registry program.
    let (wrong_program, _) = hopper::pda::find_program_address(&[b"registry", b"v1"], &PROGRAM_ID);
    assert_eq!(
        run(&[account(wrong_program)], &[registry_bump]),
        Err(ProgramError::InvalidSeeds)
    );
    assert_eq!(
        run(
            &[
                account(registry),
                account(Address::new_from_array([0x7e; 32]))
            ],
            &[registry_bump, config_bump],
        ),
        Err(ProgramError::InvalidSeeds)
    );

    // Another valid off-curve address under the same program and seeds
    // must not pass the canonical address comparison.
    let alternate = (0..registry_bump)
        .rev()
        .find_map(|bump| {
            hopper::pda::create_program_address(
                &[b"registry", b"v1", &[bump]],
                &FIXED_REGISTRY_PROGRAM,
            )
            .ok()
        })
        .expect("fixture has a noncanonical off-curve bump");
    assert_eq!(
        run(&[account(alternate)], &[registry_bump]),
        Err(ProgramError::InvalidSeeds)
    );
}

const OPTIONAL_PROVENANCE_SEED: &[u8] = b"optional-provenance";

#[hopper::state(seeds = [OPTIONAL_PROVENANCE_SEED, authority: Address])]
pub struct OptionalSeeded {
    pub count: u64,
}

#[derive(hopper::Accounts)]
pub struct InitializeOptionalSeeded<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    #[account(init, payer = authority, seeds = [OPTIONAL_PROVENANCE_SEED, authority], bump)]
    pub record: InitAccount<'info, OptionalSeeded>,

    pub system_program: Program<'info, System>,
}

#[derive(hopper::Accounts)]
pub struct OptionalSeededExplicit<'info> {
    pub authority: Signer<'info>,

    #[account(mut, seeds = [OPTIONAL_PROVENANCE_SEED, authority], seeds::stored)]
    pub record: Option<Account<'info, OptionalSeeded>>,
}

#[derive(hopper::Accounts)]
pub struct OptionalSeededImplicit<'info> {
    pub authority: Signer<'info>,

    #[account(mut, seeds = [OPTIONAL_PROVENANCE_SEED, authority])]
    pub record: Option<Account<'info, OptionalSeeded>>,
}

#[derive(hopper::Accounts)]
pub struct RequiredSeeded<'info> {
    pub authority: Signer<'info>,

    #[account(mut, seeds = [OPTIONAL_PROVENANCE_SEED, authority], seeds::stored)]
    pub record: Account<'info, OptionalSeeded>,
}

fn initialize_optional_seeded<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    let mut ctx = Context::new(program_id, accounts, instruction_data);
    let _bound = InitializeOptionalSeeded::bind(&mut ctx)?;
    Ok(())
}

fn optional_seeded_handler<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    let mut ctx = Context::new(program_id, accounts, instruction_data);
    let expected = instruction_data.get(1).copied();
    if instruction_data[0] == 0 {
        let bound = OptionalSeededExplicit::bind(&mut ctx)?;
        assert_eq!(bound.bumps().record, expected);
        assert_eq!(bound.accounts.record.is_some(), expected.is_some());
        if let Some(record) = &bound.accounts.record {
            record.with_mut(|record| record.count.checked_add_assign(1))?;
        }
    } else {
        let bound = OptionalSeededImplicit::bind(&mut ctx)?;
        assert_eq!(bound.bumps().record, expected);
        assert_eq!(bound.accounts.record.is_some(), expected.is_some());
        if let Some(record) = &bound.accounts.record {
            record.with_mut(|record| record.count.checked_add_assign(1))?;
        }
    }
    Ok(())
}

fn required_seeded_handler<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    let mut ctx = Context::new(program_id, accounts, instruction_data);
    let bound = RequiredSeeded::bind(&mut ctx)?;
    assert_eq!(bound.bumps().record, instruction_data[1]);
    bound
        .accounts
        .record
        .with_mut(|record| record.count.checked_add_assign(1))
}

#[test]
fn optional_seeded_accounts_preserve_creation_provenance_and_required_check_parity() {
    let authority_address = Address::new_from_array([0x61; 32]);
    let (record_address, bump) = hopper::pda::find_program_address(
        &[OPTIONAL_PROVENANCE_SEED, authority_address.as_array()],
        &PROGRAM_ID,
    );
    let system = Address::new_from_array([0; 32]);
    let payer = AccountFixture::new(authority_address, system, 1_000_000_000, 0)
        .signer()
        .writable();
    let init_accounts = [
        payer,
        AccountFixture::new(record_address, system, 0, 0).writable(),
        AccountFixture::new(system, system, 1, 0).executable(),
    ];
    let initialized = HopperSvm::new().process_instruction(
        PROGRAM_ID,
        &[],
        &init_accounts,
        initialize_optional_seeded,
    );
    assert_eq!(initialized.program_result, Ok(()));
    let record = initialized.resulting_accounts[1].clone();
    assert_eq!(record.owner, PROGRAM_ID);
    assert_eq!(record.data.len(), OptionalSeeded::LEN);
    let bump_at = OptionalSeeded::CANONICAL_BUMP_ABS_OFFSET as usize;
    assert_eq!(record.data[bump_at], bump);

    let authority = signer_fixture(0x61);
    for mode in [0u8, 1] {
        let run = |accounts: &[AccountFixture], data: &[u8]| {
            HopperSvm::new().process_instruction(
                PROGRAM_ID,
                data,
                accounts,
                optional_seeded_handler,
            )
        };
        assert_eq!(
            run(core::slice::from_ref(&authority), &[mode]).program_result,
            Ok(())
        );
        assert_eq!(
            run(&[authority.clone(), absent_fixture()], &[mode]).program_result,
            Ok(())
        );

        let accounts = [authority.clone(), record.clone()];
        let accepted = run(&accounts, &[mode, bump]);
        assert_eq!(accepted.program_result, Ok(()));
        let required = HopperSvm::new().process_instruction(
            PROGRAM_ID,
            &[mode, bump],
            &accounts,
            required_seeded_handler,
        );
        assert_eq!(required.program_result, Ok(()));
        assert_eq!(
            accepted.resulting_accounts[1].data,
            required.resulting_accounts[1].data
        );
        assert_eq!(
            &accepted.resulting_accounts[1].data[HEADER_LEN..HEADER_LEN + 8],
            &1u64.to_le_bytes(),
        );
        assert_eq!(
            &accepted.resulting_accounts[1].data[HEADER_LEN + 8..],
            &record.data[HEADER_LEN + 8..],
            "updating the body must not alter the seed block"
        );

        let mut wrong_owner = record.clone();
        wrong_owner.owner = FOREIGN_OWNER;
        let mut wrong_layout = record.clone();
        wrong_layout.data[4] ^= 1;
        let mut short = record.clone();
        short.data.truncate(bump_at);
        let mut wiped = record.clone();
        wiped.data[bump_at] = 0;
        let mut wrong_seed = record.clone();
        wrong_seed.data[bump_at - 1] ^= 1;
        let mut readonly = record.clone();
        readonly.is_writable = false;
        let mut unsigned = authority.clone();
        unsigned.is_signer = false;

        for bad in [
            [authority.clone(), wrong_owner],
            [authority.clone(), wrong_layout],
            [authority.clone(), short],
            [authority.clone(), wiped],
            [authority.clone(), wrong_seed],
            [authority.clone(), readonly],
            [unsigned, record.clone()],
            [signer_fixture(0x62), record.clone()],
        ] {
            let optional = run(&bad, &[mode, bump]).program_result;
            let required = HopperSvm::new()
                .process_instruction(PROGRAM_ID, &[mode, bump], &bad, required_seeded_handler)
                .program_result;
            assert!(optional.is_err());
            assert_eq!(optional, required);
        }
    }
}

/// A stored bump belongs to a present account. An absent optional reads no
/// placeholder, reports no bump and leaves every account as it was.
#[derive(hopper::Accounts)]
pub struct OptionalPda<'info> {
    pub authority: Signer<'info>,
    #[account(seeds = [b"optional"], bump = stored)]
    pub referral: Option<Account<'info, OptionalBumped>>,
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
            assert_eq!(bound.bumps().referral, None);
        }
        [1, bump] => {
            assert!(bound.accounts.referral.is_some());
            assert_eq!(bound.bumps().referral, Some(*bump));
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
    let mut bytes = vec![0; OptionalBumped::LEN];
    write_header(
        &mut bytes,
        OptionalBumped::DISC,
        OptionalBumped::VERSION,
        &OptionalBumped::LAYOUT_ID,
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

#[derive(hopper::Accounts)]
pub struct OptionalMutablePair<'info> {
    pub authority: Signer<'info>,

    #[account(mut)]
    pub first: Option<Account<'info, TipJar>>,

    #[account(mut)]
    pub second: Option<Account<'info, TipJar>>,
}

#[derive(hopper::Accounts)]
pub struct DeclaredOptionalAlias<'info> {
    pub authority: Signer<'info>,

    #[account(mut)]
    pub first: Account<'info, TipJar>,

    #[account(mut, dup = first)]
    pub second: Option<Account<'info, TipJar>>,
}

fn optional_mutable_pair_handler<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    data: &'info [u8],
) -> ProgramResult {
    let mut ctx = Context::new(program_id, accounts, data);
    let bound = OptionalMutablePair::bind(&mut ctx)?;
    if let Some(first) = &bound.accounts.first {
        first.with_mut(|jar| jar.total.checked_add_assign(1))?;
    }
    if let Some(second) = &bound.accounts.second {
        second.with_mut(|jar| jar.total.checked_add_assign(2))?;
    }
    Ok(())
}

fn declared_optional_alias_handler<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    data: &'info [u8],
) -> ProgramResult {
    let mut ctx = Context::new(program_id, accounts, data);
    let bound = DeclaredOptionalAlias::bind(&mut ctx)?;
    bound
        .accounts
        .first
        .with_mut(|jar| jar.total.checked_add_assign(1))?;
    if let Some(second) = &bound.accounts.second {
        second.with_mut(|jar| jar.total.checked_add_assign(2))?;
    }
    Ok(())
}

#[test]
fn present_optional_cannot_alias_required_mutable_role() {
    let jar = jar_fixture(0x72);
    let accounts = [signer_fixture(0x71), jar.clone(), jar];
    let result = HopperSvm::new().process_instruction(PROGRAM_ID, &[1, 0], &accounts, tip_handler);
    assert_eq!(
        result.program_result,
        Err(hopper::hopper_runtime::ERR_ALIASED_MUTABLE_ACCOUNTS)
    );
    assert_eq!(result.resulting_accounts.as_slice(), &accounts);
}

#[test]
fn optional_mutable_aliases_are_refused_but_absence_is_not_an_alias() {
    let authority = signer_fixture(0x71);
    let first = jar_fixture(0x72);
    let second = jar_fixture(0x73);
    let absent = absent_fixture();
    let run = |accounts: &[AccountFixture]| {
        HopperSvm::new().process_instruction(
            PROGRAM_ID,
            &[],
            accounts,
            optional_mutable_pair_handler,
        )
    };

    assert_eq!(run(std::slice::from_ref(&authority)).program_result, Ok(()));
    assert_eq!(
        run(&[authority.clone(), absent.clone(), absent.clone()]).program_result,
        Ok(())
    );
    let first_only = run(&[authority.clone(), first.clone()]);
    assert_eq!(first_only.program_result, Ok(()));
    assert_eq!(jar_total(&first_only.resulting_accounts[1]), 1);
    let second_only = run(&[authority.clone(), absent, second.clone()]);
    assert_eq!(second_only.program_result, Ok(()));
    assert_eq!(jar_total(&second_only.resulting_accounts[2]), 2);

    let distinct = run(&[authority.clone(), first.clone(), second]);
    assert_eq!(distinct.program_result, Ok(()));
    assert_eq!(jar_total(&distinct.resulting_accounts[1]), 1);
    assert_eq!(jar_total(&distinct.resulting_accounts[2]), 2);

    let aliased = [authority, first.clone(), first];
    let rejected = run(&aliased);
    assert_eq!(
        rejected.program_result,
        Err(hopper::hopper_runtime::ERR_ALIASED_MUTABLE_ACCOUNTS)
    );
    assert_eq!(rejected.resulting_accounts.as_slice(), &aliased);
}

#[test]
fn explicit_optional_dup_preserves_intended_aliasing() {
    let authority = signer_fixture(0x71);
    let first = jar_fixture(0x72);
    let run = |accounts: &[AccountFixture]| {
        HopperSvm::new().process_instruction(
            PROGRAM_ID,
            &[],
            accounts,
            declared_optional_alias_handler,
        )
    };
    let aliased = run(&[authority.clone(), first.clone(), first.clone()]);
    assert_eq!(aliased.program_result, Ok(()));
    assert_eq!(jar_total(&aliased.resulting_accounts[1]), 3);
    assert_eq!(jar_total(&aliased.resulting_accounts[2]), 3);

    let missing = run(&[authority.clone(), first.clone()]);
    assert_eq!(missing.program_result, Ok(()));
    assert_eq!(jar_total(&missing.resulting_accounts[1]), 1);

    assert!(run(&[authority, first, jar_fixture(0x73)])
        .program_result
        .is_err());
}

#[derive(hopper::Accounts)]
pub struct FixedMutableRoles<'info> {
    #[account(mut, address = ::hopper::address!("8hkhKL6AQzrpuKWrj4BkAnyxq6ywnFGUhWyoeL7JAymb"))]
    pub first: Account<'info, TipJar>,

    #[account(mut, address = ::hopper::address!("8mfzTdZB1JA43QmNAMWfTfkj5GC9TJxJFveThi9tvK6J"))]
    pub second: Option<Account<'info, TipJar>>,
}

#[derive(hopper::Accounts)]
pub struct CollidingFixedPdas<'info> {
    #[account(mut, seeds = [b"ab", b"c"], bump, seeds::program = const { PROGRAM_ID })]
    pub first: UncheckedAccount<'info>,

    #[account(mut, seeds = [b"a", b"bc"], bump, seeds::program = const { PROGRAM_ID })]
    pub second: UncheckedAccount<'info>,
}

fn fixed_mutable_roles_handler<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    data: &'info [u8],
) -> ProgramResult {
    let mut ctx = Context::new(program_id, accounts, data);
    let bound = FixedMutableRoles::bind(&mut ctx)?;
    bound
        .accounts
        .first
        .with_mut(|jar| jar.total.checked_add_assign(1))?;
    if let Some(second) = &bound.accounts.second {
        second.with_mut(|jar| jar.total.checked_add_assign(2))?;
    }
    Ok(())
}

fn colliding_fixed_pdas_handler<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    data: &'info [u8],
) -> ProgramResult {
    let mut ctx = Context::new(program_id, accounts, data);
    let _bound = CollidingFixedPdas::bind(&mut ctx)?;
    Ok(())
}

#[test]
fn unequal_fixed_addresses_prove_distinctness_without_losing_address_checks() {
    let first = jar_fixture(0x72);
    let second = jar_fixture(0x73);
    let run = |accounts: &[AccountFixture]| {
        HopperSvm::new().process_instruction(PROGRAM_ID, &[], accounts, fixed_mutable_roles_handler)
    };
    let distinct = run(&[first.clone(), second.clone()]);
    assert_eq!(distinct.program_result, Ok(()));
    assert_eq!(jar_total(&distinct.resulting_accounts[0]), 1);
    assert_eq!(jar_total(&distinct.resulting_accounts[1]), 2);

    let omitted = run(std::slice::from_ref(&first));
    assert_eq!(omitted.program_result, Ok(()));
    let filler = run(&[first.clone(), absent_fixture()]);
    assert_eq!(filler.program_result, Ok(()));

    // A fixed address check rejects the duplicate even when the
    // independent alias comparison has been eliminated.
    let repeated = [first.clone(), first];
    let rejected = run(&repeated);
    assert_eq!(
        rejected.program_result,
        Err(ProgramError::InvalidAccountData)
    );
    assert_eq!(rejected.resulting_accounts.as_slice(), &repeated);
    assert!(run(&[second]).program_result.is_err());
}

#[test]
fn distinct_seed_lists_are_not_a_proof_of_distinct_addresses() {
    // Solana hashes concatenated seed bytes. These two declarations have
    // different boundaries but the same address and canonical bump.
    let (first, bump) = hopper::pda::find_program_address(&[b"ab", b"c"], &PROGRAM_ID);
    assert_eq!(
        hopper::pda::find_program_address(&[b"a", b"bc"], &PROGRAM_ID),
        (first, bump)
    );
    let record = AccountFixture::new(first, PROGRAM_ID, 1_000_000, 0).writable();
    let accounts = [record.clone(), record];
    let rejected = HopperSvm::new().process_instruction(
        PROGRAM_ID,
        &[],
        &accounts,
        colliding_fixed_pdas_handler,
    );
    assert_eq!(
        rejected.program_result,
        Err(hopper::hopper_runtime::ERR_ALIASED_MUTABLE_ACCOUNTS)
    );
    assert_eq!(rejected.resulting_accounts.as_slice(), &accounts);
}

#[test]
fn generated_cpi_selectors_require_optional_source_presence() {
    use hopper::cpi::CpiPlan;

    const PLAN: CpiPlan<2> = CpiPlan::new([
        Tip::CPI_SLOTS.authority.writable_signer(),
        Tip::CPI_SLOTS.referral.writable(),
    ]);
    assert!(!PLAN.roles()[0].requires_presence());
    assert!(PLAN.roles()[1].requires_presence());
    assert_eq!(PLAN.roles()[1].slot(), 2);

    let base = [signer_fixture(0x51).writable(), jar_fixture(0x52)];
    let run = |accounts: &[AccountFixture]| {
        HopperSvm::new().process_instruction(
            PROGRAM_ID,
            &[],
            accounts,
            |program_id, views, data| {
                let mut context = Context::new(program_id, views, data);
                let bound = Tip::bind(&mut context)?;
                let system = Address::new_from_array([0; 32]);
                let mut payload = [0; 12];
                payload[..4].copy_from_slice(&2u32.to_le_bytes());
                payload[4..].copy_from_slice(&7u64.to_le_bytes());

                if bound.accounts.referral.is_none() {
                    assert_eq!(
                        bound.with_cpi_plan(&system, &PLAN, |_| -> ProgramResult {
                            panic!("an absent optional source reached the prepared call")
                        }),
                        Err(ProgramError::NotEnoughAccountKeys)
                    );
                    return Err(ProgramError::NotEnoughAccountKeys);
                }

                // The raw binder has no caller ID and must not guess the
                // optional sentinel from the callee's ID.
                assert_eq!(
                    PLAN.with_bound(&system, views, |_| -> ProgramResult {
                        panic!("presence-aware plan ran without a caller ID")
                    }),
                    Err(ProgramError::InvalidArgument)
                );
                bound.with_cpi_plan(&system, &PLAN, |call| call.invoke(&payload))
            },
        )
    };

    let omitted = run(&base);
    assert_eq!(
        omitted.program_result,
        Err(ProgramError::NotEnoughAccountKeys)
    );
    assert_eq!(omitted.resulting_accounts, base);

    let filler = [base[0].clone(), base[1].clone(), absent_fixture()];
    let missing = run(&filler);
    assert_eq!(
        missing.program_result,
        Err(ProgramError::NotEnoughAccountKeys)
    );
    assert_eq!(missing.resulting_accounts, filler);

    let present = [base[0].clone(), base[1].clone(), jar_fixture(0x53)];
    let accepted = run(&present);
    assert_eq!(accepted.program_result, Ok(()));
    assert_eq!(
        accepted.resulting_accounts[0].lamports,
        present[0].lamports - 7
    );
    assert_eq!(accepted.resulting_accounts[1].lamports, present[1].lamports);
    assert_eq!(
        accepted.resulting_accounts[2].lamports,
        present[2].lamports + 7
    );
}
