#![allow(clippy::assertions_on_constants)]

//! Composite (nested) account contexts, end to end.
//!
//! Anchor's composite-accounts feature: a context struct embeds another
//! context struct as a `#[composite]` field, and the inner context's
//! account slots flatten into the outer one in declaration order. Hopper
//! reuses the inner context's GENERATED validators/accessors at a
//! flattened base offset (a `const` generic that is `0` at the top level,
//! so the lowering is byte-identical to a non-composite context, and a
//! concrete offset when embedded).
//!
//! These tests drive the real codegen through the hopper-svm host harness,
//! proving:
//!
//! 1. slots flatten, `ACCOUNT_COUNT` sums (outer = leaves + inner count),
//!    and a field declared AFTER the composite resolves to its flattened
//!    slot (a write through it lands in the right account);
//! 2. BOTH validators enforce, a failure in the OUTER's own field
//!    (payer not a signer) AND a failure in an INNER field at its
//!    flattened offset (inner authority not a signer, inner vault wrong
//!    owner) each fail the bind;
//! 3. state writes through the inner bound context persist, writing via
//!    `ctx.check()?.vault_load_mut()` mutates the inner's flattened slot;
//! 4. nested bumps compose, `ctx.bumps().check` is the inner's `Bumps`.

#![cfg(feature = "proc-macros")]

use hopper::layout::{write_header, HEADER_LEN};
use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm};

// ── Program under test ─────────────────────────────────────────────

#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 71, version = 1)]
pub struct Vault {
    pub balance: WireU64,
}

/// The INNER (nested) context. A plain validation context, no lifecycle,
/// args, or advanced options; so it is embeddable. Its two slots are a
/// signer authority and a mutable program-owned vault account.
#[derive(hopper::Accounts)]
pub struct VaultCheck<'info> {
    pub authority: Signer<'info>,

    #[account(mut)]
    pub vault: Account<'info, Vault>,
}

/// The OUTER context. It embeds `VaultCheck` between its own `payer` and a
/// trailing `tail` account, so the flattened slot order is:
///
/// `[0] payer  ·  [1] check.authority  ·  [2] check.vault  ·  [3] tail`
#[derive(hopper::Accounts)]
pub struct Operate<'info> {
    pub payer: Signer<'info>,

    #[composite]
    pub check: VaultCheck<'info>,

    #[account(mut)]
    pub tail: Account<'info, Vault>,
}

// ── Handlers ───────────────────────────────────────────────────────

/// Binds the outer context, writes DISTINCT values into the inner vault
/// (flattened slot 2) and the trailing tail (flattened slot 3) so the test
/// can prove each landed in the correct account.
fn operate_handler<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    let mut ctx = Context::new(program_id, accounts, instruction_data);
    let mut bound = Operate::bind(&mut ctx)?;

    // Compile-time proof that the outer Bumps carries the inner's Bumps as
    // a nested field (`OperateBumps { check: VaultCheckBumps, .. }`).
    let _nested_bumps: &VaultCheckBumps = &bound.bumps().check;

    // Write through the INNER bound context (rebased to the flattened
    // offset): the inner vault is at slot 2.
    bound
        .check()?
        .vault_load_mut()?
        .balance
        .checked_add_assign(111)?;

    // Write the trailing outer field (slot 3, AFTER the composite): if the
    // flattening were wrong this would clobber the inner vault instead.
    bound.tail_load_mut()?.balance.checked_add_assign(222)?;

    Ok(())
}

fn operate_handler_entry<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    operate_handler(program_id, accounts, instruction_data)
}

// ── Fixtures ───────────────────────────────────────────────────────

const PROGRAM_ID: Address = Address::new_from_array([9u8; 32]);
const FOREIGN_OWNER: Address = Address::new_from_array([7u8; 32]);

fn vault_fixture(addr_byte: u8) -> AccountFixture {
    vault_fixture_owned_by(addr_byte, PROGRAM_ID)
}

fn vault_fixture_owned_by(addr_byte: u8, owner: Address) -> AccountFixture {
    let mut data = vec![0u8; Vault::LEN];
    write_header(&mut data, Vault::DISC, Vault::VERSION, &Vault::LAYOUT_ID).unwrap();
    AccountFixture::with_data(
        Address::new_from_array([addr_byte; 32]),
        owner,
        1_000_000,
        data,
    )
    .writable()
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

/// A non-signer account at the same address, to flip a slot's signer bit.
fn non_signer_fixture(addr_byte: u8) -> AccountFixture {
    AccountFixture::new(
        Address::new_from_array([addr_byte; 32]),
        Address::new_from_array([0u8; 32]),
        1_000_000,
        0,
    )
}

fn vault_balance(fixture: &AccountFixture) -> u64 {
    u64::from_le_bytes(fixture.data[HEADER_LEN..HEADER_LEN + 8].try_into().unwrap())
}

/// The canonical valid account list, in flattened order.
fn valid_accounts() -> [AccountFixture; 4] {
    [
        signer_fixture(0x41), // [0] payer
        signer_fixture(0x42), // [1] check.authority
        vault_fixture(0x43),  // [2] check.vault
        vault_fixture(0x44),  // [3] tail
    ]
}

// ── Compile-time flattening ────────────────────────────────────────

/// The published schema must describe every FLATTENED slot: leaves as
/// literals, the composite spliced (verbatim) from the inner context's
/// own descriptors, never one opaque row for N slots. The length is
/// additionally const-asserted against `ACCOUNT_COUNT` inside the
/// generated composed array, so a mismatch cannot even compile.
#[test]
fn schema_metadata_splices_the_inner_context_per_slot() {
    let accounts = Operate::SCHEMA_METADATA.accounts;
    assert_eq!(
        accounts.len(),
        Operate::ACCOUNT_COUNT,
        "one descriptor per flattened slot"
    );
    let names: std::vec::Vec<&str> = accounts.iter().map(|a| a.name).collect();
    assert_eq!(
        names,
        ["payer", "authority", "vault", "tail"],
        "leaves in order with the inner context's slots spliced in place"
    );
    // Spliced descriptors carry the INNER context's real constraints,
    // published exactly as leaf contexts publish them: wrapper-derived
    // roles ride `kind` (a `Signer<'info>` field is kind "Signer");
    // the boolean flags reflect explicit `#[account(...)]` attrs.
    assert_eq!(accounts[1].kind, "Signer", "check.authority role via kind");
    assert!(accounts[2].writable, "check.vault is writable");
    assert_eq!(accounts[2].layout_ref, "Vault");
    assert_eq!(accounts[0].kind, "Signer", "payer role via kind");
    assert!(accounts[3].writable, "tail is writable");
    // And the spliced slice is literally the inner context's published
    // descriptor data, not a re-derivation.
    let inner = VaultCheck::SCHEMA_METADATA.accounts;
    assert_eq!(inner.len(), 2);
    assert_eq!(inner[0].name, accounts[1].name);
    assert_eq!(inner[1].layout_ref, accounts[2].layout_ref);
}

#[test]
fn account_count_sums_across_the_composite() {
    assert_eq!(VaultCheck::ACCOUNT_COUNT, 2);
    assert_eq!(
        Operate::ACCOUNT_COUNT,
        4,
        "outer count = 1 payer + VaultCheck::ACCOUNT_COUNT (2) + 1 tail"
    );
    // The inner context is embeddable; the outer container is not.
    assert!(VaultCheck::__HOPPER_EMBEDDABLE);
    assert!(!Operate::__HOPPER_EMBEDDABLE);
}

// ── Arm 1: correct set binds; writes land in the flattened slots ───

#[test]
fn valid_set_binds_and_writes_land_in_the_correct_flattened_slots() {
    let accounts = valid_accounts();
    let result =
        HopperSvm::new().process_instruction(PROGRAM_ID, &[], &accounts, operate_handler_entry);
    assert!(
        result.program_result.is_ok(),
        "a valid composite set must bind: {:?}",
        result.program_result
    );
    // The inner vault (flattened slot 2) received the inner write.
    assert_eq!(
        vault_balance(&result.resulting_accounts[2]),
        111,
        "the write through the inner bound context must persist to slot 2"
    );
    // The trailing field (flattened slot 3) received the outer write, the
    // field AFTER the composite resolved to the correct flattened slot.
    assert_eq!(
        vault_balance(&result.resulting_accounts[3]),
        222,
        "the field after the composite must resolve to flattened slot 3"
    );
    // Neither write bled into the other slot.
    assert_ne!(
        vault_balance(&result.resulting_accounts[2]),
        vault_balance(&result.resulting_accounts[3])
    );
}

// ── Arm 2: the INNER validator enforces at the flattened offset ────

#[test]
fn inner_wrong_owner_vault_fails_bind() {
    let mut accounts = valid_accounts();
    // The inner vault (flattened slot 2) is owned by a foreign program.
    accounts[2] = vault_fixture_owned_by(0x43, FOREIGN_OWNER);
    let result =
        HopperSvm::new().process_instruction(PROGRAM_ID, &[], &accounts, operate_handler_entry);
    assert!(
        result.program_result.is_err(),
        "a wrong-owner inner slot must fail the inner context's owner check"
    );
}

#[test]
fn inner_unsigned_authority_fails_bind() {
    let mut accounts = valid_accounts();
    // The inner authority (flattened slot 1) is not a signer.
    accounts[1] = non_signer_fixture(0x42);
    let result =
        HopperSvm::new().process_instruction(PROGRAM_ID, &[], &accounts, operate_handler_entry);
    assert!(
        result.program_result.is_err(),
        "an unsigned inner authority must fail the inner context's signer check"
    );
}

// ── Arm 3: the OUTER validator enforces its own fields ─────────────

#[test]
fn outer_unsigned_payer_fails_bind() {
    let mut accounts = valid_accounts();
    // The outer payer (slot 0) is not a signer.
    accounts[0] = non_signer_fixture(0x41);
    let result =
        HopperSvm::new().process_instruction(PROGRAM_ID, &[], &accounts, operate_handler_entry);
    assert!(
        result.program_result.is_err(),
        "an unsigned outer payer must fail the outer context's signer check"
    );
}

// ── Arm 4: not enough accounts (flattened require_accounts) ─────────

#[test]
fn too_few_accounts_for_the_flattened_count_fails() {
    let accounts = valid_accounts();
    let result = HopperSvm::new().process_instruction(
        PROGRAM_ID,
        &[],
        &accounts[..3], // one short of the flattened ACCOUNT_COUNT (4)
        operate_handler_entry,
    );
    assert!(
        result.program_result.is_err(),
        "fewer than ACCOUNT_COUNT accounts must fail require_accounts"
    );
}

std::thread_local! {
    static SEED_EVALUATIONS: core::cell::Cell<u32> = const { core::cell::Cell::new(0) };
    static BUMP_EVALUATIONS: core::cell::Cell<u32> = const { core::cell::Cell::new(0) };
}

fn counted_seeds() -> [&'static [u8]; 1] {
    SEED_EVALUATIONS.with(|calls| calls.set(calls.get() + 1));
    [b"composite-inferred"]
}

fn counted_explicit_bump() -> u8 {
    let (_, bump) = hopper::pda::find_program_address(&[b"composite-explicit"], &PROGRAM_ID);
    BUMP_EVALUATIONS.with(|calls| {
        let previous = calls.get();
        calls.set(previous + 1);
        // A second evaluation would no longer be the value that was checked.
        if previous == 0 {
            bump
        } else {
            bump ^ 1
        }
    })
}

#[derive(hopper::Accounts)]
pub struct PdaCheck<'info> {
    pub authority: Signer<'info>,

    #[account(seeds_fn = counted_seeds())]
    pub inferred: UncheckedAccount<'info>,

    #[account(seeds = [b"composite-explicit"], bump = counted_explicit_bump())]
    pub explicit: Option<UncheckedAccount<'info>>,
}

#[derive(hopper::Accounts)]
pub struct NestedPdas<'info> {
    pub payer: Signer<'info>,

    #[composite]
    pub check: PdaCheck<'info>,

    pub tail: Signer<'info>,
}

fn nested_pdas_handler<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    let mut ctx = Context::new(program_id, accounts, instruction_data);
    let mut bound = NestedPdas::bind(&mut ctx)?;
    let expected_inferred = instruction_data[0];
    let expected_explicit = instruction_data.get(1).copied();

    assert_eq!(bound.bumps().check.inferred, expected_inferred);
    assert_eq!(bound.bumps().check.explicit, expected_explicit);

    // Rebuilding a nested typed view consumes the retained bump, not
    // another evaluation of its seed or bump expressions.
    for _ in 0..2 {
        let check = bound.check()?;
        assert_eq!(check.bumps().inferred, expected_inferred);
        assert_eq!(check.bumps().explicit, expected_explicit);
        assert_eq!(
            check.accounts.explicit.is_some(),
            expected_explicit.is_some()
        );
    }
    Ok(())
}

#[test]
fn composite_bind_preserves_the_validated_bump_without_reevaluation() {
    let (inferred, inferred_bump) =
        hopper::pda::find_program_address(&[b"composite-inferred"], &PROGRAM_ID);
    let (explicit, explicit_bump) =
        hopper::pda::find_program_address(&[b"composite-explicit"], &PROGRAM_ID);
    let account = |address| AccountFixture::new(address, Address::new_from_array([0; 32]), 1, 0);
    let run = |accounts: &[AccountFixture], data: &[u8]| {
        SEED_EVALUATIONS.with(|calls| calls.set(0));
        BUMP_EVALUATIONS.with(|calls| calls.set(0));
        let result = HopperSvm::new()
            .process_instruction(PROGRAM_ID, data, accounts, nested_pdas_handler)
            .program_result;
        let seed_calls = SEED_EVALUATIONS.with(core::cell::Cell::get);
        let bump_calls = BUMP_EVALUATIONS.with(core::cell::Cell::get);
        (result, seed_calls, bump_calls)
    };
    let mut accounts = [
        signer_fixture(0x51),
        signer_fixture(0x52),
        account(inferred),
        account(explicit),
        signer_fixture(0x53),
    ];
    let expected = [inferred_bump, explicit_bump];
    assert_eq!(run(&accounts, &expected), (Ok(()), 1, 1));

    accounts[3] = account(PROGRAM_ID);
    assert_eq!(run(&accounts, &expected[..1]), (Ok(()), 1, 0));

    accounts[3] = account(Address::new_from_array([0x7e; 32]));
    assert_eq!(
        run(&accounts, &expected),
        (Err(ProgramError::InvalidSeeds), 1, 1)
    );

    // The inner signer check precedes both PDA expressions, even at a
    // nonzero flattened base. The trailing signer check also remains.
    accounts[1] = non_signer_fixture(0x52);
    let (result, seed_calls, bump_calls) = run(&accounts, &expected);
    assert!(result.is_err());
    assert_eq!((seed_calls, bump_calls), (0, 0));

    accounts[1] = signer_fixture(0x52);
    accounts[3] = account(explicit);
    accounts[4] = non_signer_fixture(0x53);
    let (result, seed_calls, bump_calls) = run(&accounts, &expected);
    assert!(result.is_err());
    assert_eq!((seed_calls, bump_calls), (1, 1));
}

#[test]
fn composite_and_outer_mutable_roles_cannot_alias() {
    let mut accounts = valid_accounts();
    accounts[3] = accounts[2].clone();
    let result =
        HopperSvm::new().process_instruction(PROGRAM_ID, &[], &accounts, operate_handler_entry);
    assert_eq!(
        result.program_result,
        Err(hopper::hopper_runtime::ERR_ALIASED_MUTABLE_ACCOUNTS)
    );
    assert_eq!(result.resulting_accounts.as_slice(), &accounts);
}

#[derive(hopper::Accounts)]
pub struct TwoVaultChecks<'info> {
    #[composite]
    pub left: VaultCheck<'info>,

    #[composite]
    pub right: VaultCheck<'info>,
}

fn two_vault_checks_handler<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    data: &'info [u8],
) -> ProgramResult {
    let mut context = Context::new(program_id, accounts, data);
    let mut bound = TwoVaultChecks::bind(&mut context)?;
    bound
        .left()?
        .accounts
        .vault
        .with_mut(|v| v.balance.checked_add_assign(1))?;
    bound
        .right()?
        .accounts
        .vault
        .with_mut(|v| v.balance.checked_add_assign(2))?;
    Ok(())
}

#[test]
fn sibling_composite_mutable_roles_are_distinct() {
    let mut accounts = [
        signer_fixture(0x41),
        vault_fixture(0x42),
        signer_fixture(0x43),
        vault_fixture(0x44),
    ];
    let run = |accounts: &[AccountFixture]| {
        HopperSvm::new().process_instruction(PROGRAM_ID, &[], accounts, two_vault_checks_handler)
    };
    let accepted = run(&accounts);
    assert_eq!(accepted.program_result, Ok(()));
    assert_eq!(vault_balance(&accepted.resulting_accounts[1]), 1);
    assert_eq!(vault_balance(&accepted.resulting_accounts[3]), 2);

    accounts[3] = accounts[1].clone();
    let rejected = run(&accounts);
    assert_eq!(
        rejected.program_result,
        Err(hopper::hopper_runtime::ERR_ALIASED_MUTABLE_ACCOUNTS)
    );
    assert_eq!(rejected.resulting_accounts.as_slice(), &accounts);
}

#[derive(hopper::Accounts)]
pub struct MaybeVault<'info> {
    #[account(mut)]
    pub vault: Option<Account<'info, Vault>>,
}

#[derive(hopper::Accounts)]
pub struct MaybeVaults<'info> {
    #[composite]
    pub left: MaybeVault<'info>,

    #[composite]
    pub right: MaybeVault<'info>,

    #[account(mut)]
    pub tail: Option<Account<'info, Vault>>,
}

fn maybe_vaults_handler<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    data: &'info [u8],
) -> ProgramResult {
    let mut context = Context::new(program_id, accounts, data);
    let _bound = MaybeVaults::bind(&mut context)?;
    Ok(())
}

#[test]
fn absent_composite_roles_and_omitted_outer_slots_do_not_alias() {
    let filler = AccountFixture::new(PROGRAM_ID, Address::new_from_array([0; 32]), 1, 0);
    let vault = vault_fixture(0x42);
    let run = |accounts: &[AccountFixture]| {
        HopperSvm::new()
            .process_instruction(PROGRAM_ID, &[], accounts, maybe_vaults_handler)
            .program_result
    };
    assert_eq!(run(&[filler.clone(), filler.clone()]), Ok(()));
    assert_eq!(
        run(&[filler.clone(), filler.clone(), filler.clone()]),
        Ok(())
    );
    assert_eq!(run(&[vault.clone(), filler.clone()]), Ok(()));
    assert_eq!(run(&[filler.clone(), vault.clone()]), Ok(()));
    assert_eq!(
        run(&[vault.clone(), vault.clone()]),
        Err(hopper::hopper_runtime::ERR_ALIASED_MUTABLE_ACCOUNTS)
    );
    assert_eq!(
        run(&[filler, vault.clone(), vault]),
        Err(hopper::hopper_runtime::ERR_ALIASED_MUTABLE_ACCOUNTS)
    );
}

#[derive(hopper::Accounts)]
pub struct DeclaredVaultAlias<'info> {
    #[account(mut)]
    pub first: Account<'info, Vault>,

    #[account(mut, dup = first)]
    pub second: Account<'info, Vault>,
}

#[derive(hopper::Accounts)]
pub struct AliasInsideComposite<'info> {
    #[composite]
    pub pair: DeclaredVaultAlias<'info>,

    #[account(mut)]
    pub other: Account<'info, Vault>,
}

fn alias_inside_composite_handler<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    data: &'info [u8],
) -> ProgramResult {
    let mut context = Context::new(program_id, accounts, data);
    let _bound = AliasInsideComposite::bind(&mut context)?;
    Ok(())
}

#[test]
fn cross_group_planner_does_not_recheck_declared_inner_aliases() {
    let vault = vault_fixture(0x42);
    let other = vault_fixture(0x43);
    let run = |accounts: &[AccountFixture]| {
        HopperSvm::new()
            .process_instruction(PROGRAM_ID, &[], accounts, alias_inside_composite_handler)
            .program_result
    };
    assert_eq!(run(&[vault.clone(), vault.clone(), other]), Ok(()));
    assert_eq!(
        run(&[vault.clone(), vault.clone(), vault]),
        Err(hopper::hopper_runtime::ERR_ALIASED_MUTABLE_ACCOUNTS)
    );
}

#[derive(hopper::Accounts)]
pub struct FixedLeft<'info> {
    #[account(mut, address = ::hopper::address!("8hkhKL6AQzrpuKWrj4BkAnyxq6ywnFGUhWyoeL7JAymb"))]
    pub vault: Account<'info, Vault>,
}

#[derive(hopper::Accounts)]
pub struct FixedRight<'info> {
    #[account(mut, address = ::hopper::address!("8mfzTdZB1JA43QmNAMWfTfkj5GC9TJxJFveThi9tvK6J"))]
    pub vault: Account<'info, Vault>,
}

#[derive(hopper::Accounts)]
pub struct FixedAcrossGroups<'info> {
    #[composite]
    pub left: FixedLeft<'info>,

    #[composite]
    pub right: FixedRight<'info>,
}

fn fixed_across_groups_handler<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    data: &'info [u8],
) -> ProgramResult {
    let mut context = Context::new(program_id, accounts, data);
    let _bound = FixedAcrossGroups::bind(&mut context)?;
    Ok(())
}

#[test]
fn constant_address_proofs_compose_across_group_boundaries() {
    let first = vault_fixture(0x72);
    let second = vault_fixture(0x73);
    let run = |accounts: &[AccountFixture]| {
        HopperSvm::new().process_instruction(PROGRAM_ID, &[], accounts, fixed_across_groups_handler)
    };
    assert_eq!(run(&[first.clone(), second]).program_result, Ok(()));
    let repeated = [first.clone(), first];
    let rejected = run(&repeated);
    assert_eq!(
        rejected.program_result,
        Err(ProgramError::InvalidAccountData)
    );
    assert_eq!(rejected.resulting_accounts.as_slice(), &repeated);
}

#[derive(hopper::Accounts)]
pub struct CollisionLeft<'info> {
    #[account(mut, seeds = [b"ab", b"c"], bump, seeds::program = const { PROGRAM_ID })]
    pub vault: UncheckedAccount<'info>,
}

#[derive(hopper::Accounts)]
pub struct CollisionRight<'info> {
    #[account(mut, seeds = [b"a", b"bc"], bump, seeds::program = const { PROGRAM_ID })]
    pub vault: UncheckedAccount<'info>,
}

#[derive(hopper::Accounts)]
pub struct CollisionAcrossGroups<'info> {
    #[composite]
    pub left: CollisionLeft<'info>,

    #[composite]
    pub right: CollisionRight<'info>,
}

#[test]
fn equal_derived_addresses_retain_the_cross_group_alias_guard() {
    let (address, bump) = hopper::pda::find_program_address(&[b"ab", b"c"], &PROGRAM_ID);
    assert_eq!(
        (address, bump),
        hopper::pda::find_program_address(&[b"a", b"bc"], &PROGRAM_ID)
    );
    let vault = AccountFixture::new(address, PROGRAM_ID, 1_000_000, 0).writable();
    let accounts = [vault.clone(), vault];
    let result =
        HopperSvm::new().process_instruction(PROGRAM_ID, &[], &accounts, |id, views, data| {
            let mut context = Context::new(id, views, data);
            let _bound = CollisionAcrossGroups::bind(&mut context)?;
            Ok(())
        });
    assert_eq!(
        result.program_result,
        Err(hopper::hopper_runtime::ERR_ALIASED_MUTABLE_ACCOUNTS)
    );
    assert_eq!(result.resulting_accounts.as_slice(), &accounts);
}

// ── Distinct layouts ───────────────────────────────────────────────
//
// Two writable roles typed with different layouts cannot be one account:
// each role's header check admits only its own layout. The binder proves
// that at compile time and emits no alias comparison for the pair. One
// account passed for both is still refused, by the header check.

#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 72, version = 1)]
pub struct Ledger {
    pub total: WireU64,
}

fn ledger_fixture(addr_byte: u8) -> AccountFixture {
    let mut data = vec![0u8; Ledger::LEN];
    write_header(&mut data, Ledger::DISC, Ledger::VERSION, &Ledger::LAYOUT_ID).unwrap();
    AccountFixture::with_data(
        Address::new_from_array([addr_byte; 32]),
        PROGRAM_ID,
        1_000_000,
        data,
    )
    .writable()
}

const _: () = {
    use hopper::__runtime::layout::layouts_never_alias;
    assert!(layouts_never_alias::<Vault, Ledger>());
    assert!(layouts_never_alias::<Ledger, Vault>());
    assert!(!layouts_never_alias::<Vault, Vault>());
    assert!(!layouts_never_alias::<Vault, SameVault>());
};

#[derive(hopper::Accounts)]
pub struct VaultAndLedger<'info> {
    #[account(mut)]
    pub vault: Account<'info, Vault>,

    #[account(mut)]
    pub ledger: Account<'info, Ledger>,
}

fn vault_and_ledger_handler<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    data: &'info [u8],
) -> ProgramResult {
    let mut context = Context::new(program_id, accounts, data);
    let bound = VaultAndLedger::bind(&mut context)?;
    bound
        .accounts
        .vault
        .with_mut(|vault| vault.balance.checked_add_assign(5))?;
    bound
        .accounts
        .ledger
        .with_mut(|ledger| ledger.total.checked_add_assign(7))?;
    Ok(())
}

#[test]
fn distinct_layouts_are_told_apart_by_their_header_checks() {
    let vault = vault_fixture(0x51);
    let ledger = ledger_fixture(0x52);
    let run = |accounts: &[AccountFixture]| {
        HopperSvm::new().process_instruction(PROGRAM_ID, &[], accounts, vault_and_ledger_handler)
    };

    let accepted = run(&[vault.clone(), ledger.clone()]);
    assert_eq!(accepted.program_result, Ok(()));
    assert_eq!(vault_balance(&accepted.resulting_accounts[0]), 5);
    assert_eq!(vault_balance(&accepted.resulting_accounts[1]), 7);

    // One account in both roles fails the header check of the role it is
    // not, whichever layout it holds. Nothing is written.
    for repeated in [
        [vault.clone(), vault.clone()],
        [ledger.clone(), ledger.clone()],
    ] {
        let rejected = run(&repeated);
        assert_eq!(
            rejected.program_result,
            Err(ProgramError::InvalidAccountData)
        );
        assert_eq!(rejected.resulting_accounts.as_slice(), &repeated);
    }

    // The roles are not interchangeable either.
    let swapped = [ledger, vault];
    let rejected = run(&swapped);
    assert_eq!(
        rejected.program_result,
        Err(ProgramError::InvalidAccountData)
    );
    assert_eq!(rejected.resulting_accounts.as_slice(), &swapped);
}

/// Another name for `Vault`. The derive sees two spellings and cannot tell
/// they are one type; the compiler can, and the comparison stays.
type SameVault = Vault;

#[derive(hopper::Accounts)]
pub struct VaultUnderTwoNames<'info> {
    #[account(mut)]
    pub first: Account<'info, Vault>,

    #[account(mut)]
    pub second: Account<'info, SameVault>,
}

#[test]
fn one_layout_under_two_names_keeps_the_alias_guard() {
    let first = vault_fixture(0x51);
    let run = |accounts: &[AccountFixture]| {
        HopperSvm::new().process_instruction(PROGRAM_ID, &[], accounts, |id, views, data| {
            let mut context = Context::new(id, views, data);
            let _bound = VaultUnderTwoNames::bind(&mut context)?;
            Ok(())
        })
    };
    assert_eq!(
        run(&[first.clone(), vault_fixture(0x52)]).program_result,
        Ok(())
    );
    let repeated = [first.clone(), first];
    let rejected = run(&repeated);
    assert_eq!(
        rejected.program_result,
        Err(hopper::hopper_runtime::ERR_ALIASED_MUTABLE_ACCOUNTS)
    );
    assert_eq!(rejected.resulting_accounts.as_slice(), &repeated);
}

/// A `zero` role holds an account that carries no header yet, so its type
/// says nothing about the bytes the other role checked.
#[derive(hopper::Accounts)]
pub struct VaultAndFreshLedger<'info> {
    #[account(mut)]
    pub vault: Account<'info, Vault>,

    #[account(mut, zero)]
    pub fresh: Account<'info, Ledger>,
}

#[test]
fn a_role_without_the_exact_header_check_keeps_the_alias_guard() {
    let vault = vault_fixture(0x51);
    let repeated = [vault.clone(), vault];
    let rejected =
        HopperSvm::new().process_instruction(PROGRAM_ID, &[], &repeated, |id, views, data| {
            let mut context = Context::new(id, views, data);
            let _bound = VaultAndFreshLedger::bind(&mut context)?;
            Ok(())
        });
    assert_eq!(
        rejected.program_result,
        Err(hopper::hopper_runtime::ERR_ALIASED_MUTABLE_ACCOUNTS)
    );
    assert_eq!(rejected.resulting_accounts.as_slice(), &repeated);
}

#[derive(hopper::Accounts)]
pub struct VaultAndMaybeLedger<'info> {
    #[account(mut)]
    pub vault: Account<'info, Vault>,

    #[account(mut)]
    pub ledger: Option<Account<'info, Ledger>>,
}

#[test]
fn an_optional_role_of_another_layout_is_absent_or_distinct() {
    let vault = vault_fixture(0x51);
    let filler = AccountFixture::new(PROGRAM_ID, Address::new_from_array([0; 32]), 1, 0);
    // The instruction byte says whether the handler must see the ledger.
    let run_with = |present: u8, accounts: &[AccountFixture]| {
        HopperSvm::new().process_instruction(PROGRAM_ID, &[present], accounts, |id, views, data| {
            let mut context = Context::new(id, views, data);
            let bound = VaultAndMaybeLedger::bind(&mut context)?;
            if data != [bound.accounts.ledger.is_some() as u8] {
                return Err(ProgramError::InvalidInstructionData);
            }
            Ok(())
        })
    };
    assert_eq!(
        run_with(1, &[vault.clone(), ledger_fixture(0x52)]).program_result,
        Ok(())
    );
    assert_eq!(
        run_with(0, std::slice::from_ref(&vault)).program_result,
        Ok(())
    );
    assert_eq!(run_with(0, &[vault.clone(), filler]).program_result, Ok(()));
    let repeated = [vault.clone(), vault];
    let rejected = run_with(1, &repeated);
    assert_eq!(
        rejected.program_result,
        Err(ProgramError::InvalidAccountData)
    );
    assert_eq!(rejected.resulting_accounts.as_slice(), &repeated);
}

#[derive(hopper::Accounts)]
pub struct LedgerCheck<'info> {
    #[account(mut)]
    pub ledger: Account<'info, Ledger>,
}

#[derive(hopper::Accounts)]
pub struct LayoutsAcrossGroups<'info> {
    #[composite]
    pub left: VaultCheck<'info>,

    #[composite]
    pub right: LedgerCheck<'info>,

    #[account(mut)]
    pub tail: Account<'info, Vault>,
}

#[test]
fn distinct_layouts_compose_across_group_boundaries() {
    // [0] left.authority, [1] left.vault, [2] right.ledger, [3] tail
    let accounts = [
        signer_fixture(0x41),
        vault_fixture(0x51),
        ledger_fixture(0x52),
        vault_fixture(0x53),
    ];
    let run = |accounts: &[AccountFixture]| {
        HopperSvm::new().process_instruction(PROGRAM_ID, &[], accounts, |id, views, data| {
            let mut context = Context::new(id, views, data);
            let _bound = LayoutsAcrossGroups::bind(&mut context)?;
            Ok(())
        })
    };
    assert_eq!(run(&accounts).program_result, Ok(()));

    // A vault where the ledger group expects its ledger: no comparison is
    // planned for the pair, and the ledger's header check refuses it.
    let mut vault_twice = accounts.clone();
    vault_twice[2] = vault_twice[1].clone();
    let rejected = run(&vault_twice);
    assert_eq!(
        rejected.program_result,
        Err(ProgramError::InvalidAccountData)
    );
    assert_eq!(rejected.resulting_accounts.as_slice(), &vault_twice);

    // Two roles of one layout in different groups are still compared.
    let mut same_layout = accounts.clone();
    same_layout[3] = same_layout[1].clone();
    let rejected = run(&same_layout);
    assert_eq!(
        rejected.program_result,
        Err(hopper::hopper_runtime::ERR_ALIASED_MUTABLE_ACCOUNTS)
    );
    assert_eq!(rejected.resulting_accounts.as_slice(), &same_layout);
}

#[test]
fn named_cpi_selectors_rebase_composite_slots_and_preserve_privileges() {
    use hopper::cpi::{CpiPlan, CpiRole};

    const OUTER: CpiPlan<2> = CpiPlan::new([
        Operate::CPI_SLOTS.payer.writable_signer(),
        Operate::CPI_SLOTS.check.vault.writable(),
    ]);
    const INNER: CpiPlan<2> = CpiPlan::new([
        VaultCheck::CPI_SLOTS.authority.writable_signer(),
        VaultCheck::CPI_SLOTS.vault.writable(),
    ]);
    assert_eq!(OUTER.roles()[0].slot(), 0);
    assert_eq!(OUTER.roles()[1].slot(), 2);
    assert_eq!(Operate::CPI_SLOTS.check.authority.signer().slot(), 1);
    assert_eq!(Operate::CPI_SLOTS.tail.writable().slot(), 3);
    assert_eq!(INNER.roles()[0].slot(), 0);
    assert_eq!(INNER.roles()[1].slot(), 1);

    let accounts = [
        signer_fixture(0x41).writable(),
        signer_fixture(0x42).writable(),
        vault_fixture(0x43),
        vault_fixture(0x44),
        vault_fixture(0x45),
    ];
    let result = HopperSvm::new().process_instruction(
        PROGRAM_ID,
        &[],
        &accounts,
        |program_id, views, data| {
            let mut context = Context::new(program_id, views, data);
            let mut bound = Operate::bind(&mut context)?;
            let system = Address::new_from_array([0; 32]);
            let transfer = |amount: u64| {
                let mut bytes = [0; 12];
                bytes[..4].copy_from_slice(&2u32.to_le_bytes());
                bytes[4..].copy_from_slice(&amount.to_le_bytes());
                bytes
            };

            bound.with_cpi_plan(&system, &OUTER, |call| call.invoke(&transfer(10)))?;

            // A raw selector cannot reach the remaining account through
            // the context-scoped helper.
            let remaining = CpiPlan::new([CpiRole::new(4, false, false)]);
            assert_eq!(
                bound.with_cpi_plan(&system, &remaining, |_| -> ProgramResult {
                    panic!("remaining account escaped the context range")
                }),
                Err(ProgramError::NotEnoughAccountKeys),
            );

            let inner = bound.check()?;
            inner.with_cpi_plan(&system, &INNER, |call| {
                call.invoke(&transfer(20))?;
                call.invoke(&transfer(30))
            })?;

            // The next outer slot is not part of the inner context.
            let outside = CpiPlan::new([CpiRole::new(2, false, false)]);
            assert_eq!(
                inner.with_cpi_plan(&system, &outside, |_| -> ProgramResult {
                    panic!("outer account escaped the inner context range")
                }),
                Err(ProgramError::NotEnoughAccountKeys),
            );
            Ok(())
        },
    );
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(
        result.resulting_accounts[0].lamports,
        accounts[0].lamports - 10
    );
    assert_eq!(
        result.resulting_accounts[1].lamports,
        accounts[1].lamports - 50
    );
    assert_eq!(
        result.resulting_accounts[2].lamports,
        accounts[2].lamports + 60
    );
    assert_eq!(result.resulting_accounts[3].lamports, accounts[3].lamports);
    assert_eq!(result.resulting_accounts[4].lamports, accounts[4].lamports);
}
