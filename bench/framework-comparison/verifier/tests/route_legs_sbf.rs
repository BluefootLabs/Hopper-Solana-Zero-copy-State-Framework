//! What a router pays to relay a leg, by relay and by leg shape.
//!
//! Every router runs the same routes against the same called program, so
//! the called program's own cost and the runtime's cost of the call are the
//! same in every row. The difference between rows is the router's work.
use mollusk_svm::{program::loader_keys::LOADER_V3, Mollusk};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;

const ROUTER: Pubkey = Pubkey::new_from_array([0xA1; 32]);
const CALLED: Pubkey = Pubkey::new_from_array([0xA2; 32]);
const AUTHORITY: Pubkey = Pubkey::new_from_array([0xA3; 32]);

fn read(var: &str) -> Vec<u8> {
    std::fs::read(std::env::var(var).unwrap_or_else(|_| panic!("set {var}"))).unwrap()
}

/// A route of `legs` legs, each `width` accounts wide: the leg's tally, the
/// route authority as a signer, then accounts that alternate writable and
/// read-only. Leg `n` adds `n + 1` to its tally.
fn route(legs: u8, width: u8) -> (Instruction, Vec<(Pubkey, Account)>) {
    assert!(width >= 2);
    let program = Account {
        lamports: 1_000_000,
        owner: LOADER_V3,
        executable: true,
        ..Account::default()
    };
    let mut metas = vec![AccountMeta::new_readonly(CALLED, false)];
    let mut accounts = vec![
        (CALLED, program),
        (AUTHORITY, Account::empty(1_000_000, &Pubkey::default())),
    ];
    let mut data = vec![legs];
    for leg in 0..legs {
        let tally = Pubkey::new_from_array([0x10 + leg; 32]);
        metas.push(AccountMeta::new(tally, false));
        accounts.push((
            tally,
            Account::new_with_data(1_000_000, vec![0; 8], &CALLED),
        ));
        metas.push(AccountMeta::new_readonly(AUTHORITY, true));
        for slot in 2..width {
            let mut key = [0x40 + leg; 32];
            key[0] = slot;
            let key = Pubkey::new_from_array(key);
            metas.push(if slot % 2 == 0 {
                AccountMeta::new(key, false)
            } else {
                AccountMeta::new_readonly(key, false)
            });
            accounts.push((
                key,
                Account::new_with_data(1_000_000, vec![0; 16], &Pubkey::default()),
            ));
        }
        data.extend_from_slice(&[width, 8]);
        data.extend_from_slice(&u64::from(leg + 1).to_le_bytes());
    }
    (Instruction::new_with_bytes(ROUTER, &data, metas), accounts)
}

/// Run one route through a router and return its compute, after checking
/// that every leg reached the called program with its own amount.
fn run(svm: &Mollusk, legs: u8, width: u8) -> u64 {
    let (instruction, accounts) = route(legs, width);
    let result = svm.process_instruction(&instruction, &accounts);
    assert_eq!(result.raw_result, Ok(()), "{legs} legs of {width}");
    for leg in 0..legs {
        let tally = Pubkey::new_from_array([0x10 + leg; 32]);
        let account = result
            .resulting_accounts
            .iter()
            .find(|(key, _)| *key == tally)
            .unwrap();
        assert_eq!(account.1.data, u64::from(leg + 1).to_le_bytes());
    }
    result.compute_units_consumed
}

struct Costs {
    /// One leg of eight accounts, start to finish.
    one_leg: u64,
    /// Six legs of eight accounts.
    six_legs: u64,
    /// What one more leg of eight accounts adds, averaged over five.
    per_leg: u64,
    /// What eight more accounts in a leg add.
    eight_more_accounts: u64,
    /// Three legs of sixteen accounts.
    three_wide_legs: u64,
}

fn measure(name: &str, elf: &[u8], called: &[u8]) -> Costs {
    let mut svm = Mollusk::default();
    svm.add_program_with_loader_and_elf(&ROUTER, &LOADER_V3, elf);
    svm.add_program_with_loader_and_elf(&CALLED, &LOADER_V3, called);

    let one_leg = run(&svm, 1, 8);
    let six_legs = run(&svm, 6, 8);
    let one_wide_leg = run(&svm, 1, 16);
    let three_wide_legs = run(&svm, 3, 16);
    let costs = Costs {
        one_leg,
        six_legs,
        per_leg: (six_legs - one_leg) / 5,
        eight_more_accounts: one_wide_leg - one_leg,
        three_wide_legs,
    };
    println!(
        "{name}: {} bytes, 1x8 {} CU, 6x8 {} CU, 3x16 {} CU, one more leg {} CU, eight more accounts {} CU",
        elf.len(),
        costs.one_leg,
        costs.six_legs,
        costs.three_wide_legs,
        costs.per_leg,
        costs.eight_more_accounts,
    );

    // A route that names more accounts than it supplies is refused, and one
    // with no legs does nothing.
    let (mut short, accounts) = route(2, 8);
    short.accounts.pop();
    assert!(svm
        .process_instruction(&short, &accounts)
        .raw_result
        .is_err());
    let empty =
        Instruction::new_with_bytes(ROUTER, &[0], vec![AccountMeta::new_readonly(CALLED, false)]);
    let (_, accounts) = route(1, 2);
    assert_eq!(
        svm.process_instruction(&empty, &accounts[..1]).raw_result,
        Ok(())
    );
    costs
}

#[test]
#[ignore = "requires compiled route-leg fixtures"]
fn a_forwarded_leg_costs_less_than_every_other_relay() {
    let called = read("HOPPER_ROUTE_CALLED_SBF");

    // The called program on its own, with a leg's eight accounts: the part
    // of every leg no router can change.
    let mut svm = Mollusk::default();
    svm.add_program_with_loader_and_elf(&CALLED, &LOADER_V3, &called);
    let (routed, accounts) = route(1, 8);
    let direct =
        Instruction::new_with_bytes(CALLED, &1u64.to_le_bytes(), routed.accounts[1..].to_vec());
    let result = svm.process_instruction(&direct, &accounts[1..]);
    assert_eq!(result.raw_result, Ok(()));
    println!(
        "called program alone, eight accounts: {} CU",
        result.compute_units_consumed
    );

    let forward = measure("hopper forward", &read("HOPPER_ROUTE_FORWARD_SBF"), &called);
    let builder = measure("hopper builder", &read("HOPPER_ROUTE_BUILDER_SBF"), &called);
    let pinocchio = measure("pinocchio", &read("HOPPER_ROUTE_PINOCCHIO_SBF"), &called);
    let fixed = measure(
        "pinocchio fixed arrays",
        &read("HOPPER_ROUTE_PINOCCHIO_FIXED_SBF"),
        &called,
    );

    for other in [&builder, &pinocchio, &fixed] {
        assert!(forward.per_leg < other.per_leg);
        assert!(forward.eight_more_accounts < other.eight_more_accounts);
        assert!(forward.six_legs < other.six_legs);
        assert!(forward.three_wide_legs < other.three_wide_legs);
    }
}

/// One flagged leg: the tally, the router's own address, a writable account
/// and a read-only one. The called program adds 5 and requires account
/// `must_sign` to have signed.
fn flagged(flags: [u8; 4], bump: u8, must_sign: u8) -> (Instruction, Vec<(Pubkey, Account)>) {
    let (address, _) = Pubkey::find_program_address(&[b"route"], &ROUTER);
    let tally = Pubkey::new_from_array([0x10; 32]);
    let writable = Pubkey::new_from_array([0x51; 32]);
    let fixed = Pubkey::new_from_array([0x52; 32]);
    let program = Account {
        lamports: 1_000_000,
        owner: LOADER_V3,
        executable: true,
        ..Account::default()
    };
    let plain = || Account::new_with_data(1_000_000, vec![0; 16], &Pubkey::default());
    let metas = vec![
        AccountMeta::new_readonly(CALLED, false),
        AccountMeta::new(tally, false),
        AccountMeta::new_readonly(address, false),
        AccountMeta::new(writable, false),
        AccountMeta::new_readonly(fixed, false),
    ];
    let accounts = vec![
        (CALLED, program),
        (
            tally,
            Account::new_with_data(1_000_000, vec![0; 8], &CALLED),
        ),
        (address, plain()),
        (writable, plain()),
        (fixed, plain()),
    ];
    let mut data = vec![1, bump, 4, 9];
    data.extend_from_slice(&flags);
    data.extend_from_slice(&5u64.to_le_bytes());
    data.push(must_sign);
    (Instruction::new_with_bytes(ROUTER, &data, metas), accounts)
}

#[test]
#[ignore = "requires compiled route-leg fixtures"]
fn a_flagged_leg_signs_as_the_router_address_and_nothing_more() {
    use solana_instruction_error::InstructionError;

    const WRITABLE: u8 = 1;
    const SIGNER: u8 = 2;
    let (_, bump) = Pubkey::find_program_address(&[b"route"], &ROUTER);
    let mut svm = Mollusk::default();
    svm.add_program_with_loader_and_elf(&ROUTER, &LOADER_V3, &read("HOPPER_ROUTE_FLAGGED_SBF"));
    svm.add_program_with_loader_and_elf(&CALLED, &LOADER_V3, &read("HOPPER_ROUTE_CALLED_SBF"));
    let run = |flags: [u8; 4], bump: u8, must_sign: u8| {
        let (instruction, accounts) = flagged(flags, bump, must_sign);
        svm.process_instruction(&instruction, &accounts)
    };

    // The router's address did not sign the transaction. The router signs
    // for it, and the called program sees the signature.
    let signed = run([WRITABLE, SIGNER, WRITABLE, 0], bump, 1);
    assert_eq!(signed.raw_result, Ok(()));
    let tally = &signed.resulting_accounts[1].1;
    assert_eq!(tally.data, 5u64.to_le_bytes());
    println!(
        "hopper flagged, one signed leg of four: {} CU",
        signed.compute_units_consumed
    );

    // Without the flag the address is passed along unsigned.
    let unsigned = run([WRITABLE, 0, WRITABLE, 0], bump, 1);
    assert_eq!(
        unsigned.raw_result,
        Err(InstructionError::MissingRequiredSignature)
    );

    // An account may be passed with less than it holds: the writable
    // account goes out read-only and the call still runs.
    assert_eq!(run([WRITABLE, SIGNER, 0, 0], bump, 1).raw_result, Ok(()));

    // A read-only account cannot be passed as writable.
    assert_eq!(
        run([WRITABLE, SIGNER, WRITABLE, WRITABLE], bump, 1).raw_result,
        Err(InstructionError::Immutable)
    );

    // The seeds sign for one address. A signer flag on any other account is
    // refused by the runtime, and so is a bump that derives another address.
    assert!(run([WRITABLE, SIGNER, WRITABLE | SIGNER, 0], bump, 2)
        .raw_result
        .is_err());
    assert!(
        run([WRITABLE, SIGNER, WRITABLE, 0], bump.wrapping_sub(1), 1)
            .raw_result
            .is_err()
    );

    // A flag byte with any other bit is refused before the call.
    assert_eq!(
        run([WRITABLE, SIGNER, 4, 0], bump, 1).raw_result,
        Err(InstructionError::InvalidArgument)
    );
}

#[test]
#[ignore = "requires HOPPER_WIDE_SCRATCH_ROUTER_SBF and HOPPER_WIDE_SCRATCH_CALLED_SBF"]
fn wide_caller_scratch_routes_more_accounts_than_one_stack_frame() {
    let mut svm = Mollusk::default();
    svm.add_program_with_loader_and_elf(
        &ROUTER,
        &LOADER_V3,
        &read("HOPPER_WIDE_SCRATCH_ROUTER_SBF"),
    );
    svm.add_program_with_loader_and_elf(
        &CALLED,
        &LOADER_V3,
        &read("HOPPER_WIDE_SCRATCH_CALLED_SBF"),
    );
    // The account-info records alone are 56 * 80 = 4,480 bytes,
    // larger than one sBPF stack frame.
    for width in [8, 64, 80, 96] {
        let (instruction, accounts) = route(1, width);
        let result = svm.process_instruction(&instruction, &accounts);
        assert_eq!(result.raw_result, Ok(()), "width {width}");
        let tally = Pubkey::new_from_array([0x10; 32]);
        let mut expected = accounts.clone();
        expected
            .iter_mut()
            .find(|(key, _)| *key == tally)
            .unwrap()
            .1
            .data = 1u64.to_le_bytes().to_vec();
        assert_eq!(result.resulting_accounts, expected);
        println!(
            "caller scratch, {width} accounts: {} CU",
            result.compute_units_consumed
        );
    }
}

#[test]
#[ignore = "requires HOPPER_WIDE_SCRATCH_ROUTER_SBF, HOPPER_WIDE_FORWARD_ROUTER_SBF and HOPPER_WIDE_SCRATCH_CALLED_SBF"]
fn direct_wide_forwarding_matches_checked_routes() {
    let called = read("HOPPER_WIDE_SCRATCH_CALLED_SBF");
    let load = |name| {
        let mut svm = Mollusk::default();
        let mut budget = *svm.compute_budget();
        budget.compute_unit_limit = 1_400_000;
        svm.set_compute_budget(budget);
        let elf = read(name);
        svm.add_program_with_loader_and_elf(&ROUTER, &LOADER_V3, &elf);
        svm.add_program_with_loader_and_elf(&CALLED, &LOADER_V3, &called);
        println!("{name}: {} ELF bytes", elf.len());
        svm
    };
    let checked = load("HOPPER_WIDE_SCRATCH_ROUTER_SBF");
    let direct = load("HOPPER_WIDE_FORWARD_ROUTER_SBF");

    for (legs, width) in [(1, 8), (1, 64), (1, 80), (1, 96), (2, 48), (3, 32), (6, 8)] {
        let (instruction, accounts) = route(legs, width);
        let before = checked.process_instruction(&instruction, &accounts);
        let after = direct.process_instruction(&instruction, &accounts);
        assert_eq!(before.raw_result, Ok(()), "{legs} x {width}");
        assert_eq!(after.raw_result, before.raw_result);
        assert_eq!(after.resulting_accounts, before.resulting_accounts);
        for leg in 0..legs {
            let tally = Pubkey::new_from_array([0x10 + leg; 32]);
            let result = after
                .resulting_accounts
                .iter()
                .find(|(key, _)| *key == tally)
                .unwrap();
            assert_eq!(result.1.data, u64::from(leg + 1).to_le_bytes());
        }
        println!(
            "{legs} x {width}: checked {} CU, direct {} CU",
            before.compute_units_consumed, after.compute_units_consumed,
        );
        if width >= 64 {
            assert!(
                after.compute_units_consumed < before.compute_units_consumed,
                "the linear forwarding path must remove the wide address-search overhead"
            );
        }
    }

    // A later malformed leg must not leave the preceding tally updated.
    let (mut instruction, accounts) = route(2, 32);
    instruction.accounts.pop();
    let before = checked.process_instruction(&instruction, &accounts);
    let after = direct.process_instruction(&instruction, &accounts);
    assert!(before.raw_result.is_err());
    assert_eq!(after.raw_result, before.raw_result);
    assert_eq!(after.resulting_accounts, before.resulting_accounts);
    assert_eq!(after.resulting_accounts, accounts);
}

#[test]
#[ignore = "requires HOPPER_WIDE_FORWARD_ROUTER_SBF and HOPPER_ALIAS_CALLED_SBF"]
fn wide_forward_preserves_intentional_writable_roles() {
    let mut svm = Mollusk::default();
    svm.add_program_with_loader_and_elf(
        &ROUTER,
        &LOADER_V3,
        &read("HOPPER_WIDE_FORWARD_ROUTER_SBF"),
    );
    svm.add_program_with_loader_and_elf(&CALLED, &LOADER_V3, &read("HOPPER_ALIAS_CALLED_SBF"));
    let (mut instruction, accounts) = route(1, 8);
    // The called program requires its third role to alias its first and
    // tests that their borrow state is shared.
    instruction.accounts[3] = instruction.accounts[1].clone();
    let accepted = svm.process_instruction(&instruction, &accounts);
    assert_eq!(accepted.raw_result, Ok(()));
    let mut expected = accounts.clone();
    expected
        .iter_mut()
        .find(|(key, _)| *key == Pubkey::new_from_array([0x10; 32]))
        .unwrap()
        .1
        .data = 1u64.to_le_bytes().to_vec();
    assert_eq!(accepted.resulting_accounts, expected);

    let (instruction, accounts) = route(1, 8);
    let refused = svm.process_instruction(&instruction, &accounts);
    assert!(refused.raw_result.is_err());
    assert_eq!(refused.resulting_accounts, accounts);
}

/// Same callee roles and data as route(), with a single reversed source
/// table. The authority appears once in that table and is selected by
/// index independently in every leg.
fn indexed_route(legs: u8, width: u8) -> (Instruction, Vec<(Pubkey, Account)>) {
    let (mut instruction, accounts) = route(legs, width);
    let ordered = instruction.accounts.split_off(1);
    let mut table: Vec<AccountMeta> = Vec::new();
    for meta in &ordered {
        if let Some(previous) = table.iter().find(|other| other.pubkey == meta.pubkey) {
            assert_eq!(previous, meta);
        } else {
            table.push(meta.clone());
        }
    }
    table.reverse();
    let mut data = vec![legs, width];
    for (leg, roles) in ordered.chunks_exact(usize::from(width)).enumerate() {
        data.extend_from_slice(&[width, 8]);
        for meta in roles {
            let index = table
                .iter()
                .position(|entry| entry.pubkey == meta.pubkey)
                .unwrap();
            let flags = u8::from(meta.is_writable) | (u8::from(meta.is_signer) << 1);
            data.extend_from_slice(&[u8::try_from(index).unwrap(), flags]);
        }
        data.extend_from_slice(&(leg as u64 + 1).to_le_bytes());
    }
    instruction.accounts.extend(table);
    instruction.data = data;
    (instruction, accounts)
}

#[test]
#[ignore = "requires compiled indexed and contiguous route-leg fixtures"]
fn indexed_routes_match_contiguous_routes_and_report_wire_and_execution_cost() {
    let called = read("HOPPER_WIDE_SCRATCH_CALLED_SBF");
    let load = |name| {
        let mut svm = Mollusk::default();
        let mut budget = *svm.compute_budget();
        budget.compute_unit_limit = 1_400_000;
        svm.set_compute_budget(budget);
        let elf = read(name);
        svm.add_program_with_loader_and_elf(&ROUTER, &LOADER_V3, &elf);
        svm.add_program_with_loader_and_elf(&CALLED, &LOADER_V3, &called);
        println!("{name}: {} ELF bytes", elf.len());
        svm
    };
    let contiguous = load("HOPPER_WIDE_FORWARD_ROUTER_SBF");
    let indexed = load("HOPPER_INDEXED_FORWARD_ROUTER_SBF");
    for (legs, width) in [(1, 8), (1, 64), (1, 80), (1, 96), (2, 48), (3, 32), (6, 8)] {
        let (direct_ix, direct_accounts) = route(legs, width);
        let (indexed_ix, indexed_accounts) = indexed_route(legs, width);
        assert_eq!(indexed_accounts, direct_accounts);
        let direct = contiguous.process_instruction(&direct_ix, &direct_accounts);
        let result = indexed.process_instruction(&indexed_ix, &indexed_accounts);
        assert_eq!(direct.raw_result, Ok(()));
        assert_eq!(result.raw_result, direct.raw_result);
        assert_eq!(result.resulting_accounts, direct.resulting_accounts);
        for leg in 0..legs {
            let tally = Pubkey::new_from_array([0x10 + leg; 32]);
            let account = result
                .resulting_accounts
                .iter()
                .find(|(key, _)| *key == tally)
                .unwrap();
            assert_eq!(account.1.data, u64::from(leg + 1).to_le_bytes());
        }
        println!(
            "{legs} x {width}: contiguous {} CU, {} metas, {} data bytes; indexed {} CU, {} metas, {} data bytes",
            direct.compute_units_consumed, direct_ix.accounts.len(), direct_ix.data.len(),
            result.compute_units_consumed, indexed_ix.accounts.len(), indexed_ix.data.len(),
        );
    }
    // The second leg has an out-of-range index. The first tally must be
    // rolled back even though the first leg reached the venue.
    let (mut bad, accounts) = indexed_route(2, 32);
    let second_leg_roles = 2 + 2 + 2 * 32 + 8 + 2;
    bad.data[second_leg_roles] = u8::MAX;
    let failed = indexed.process_instruction(&bad, &accounts);
    assert!(failed.raw_result.is_err());
    assert_eq!(failed.resulting_accounts, accounts);
}

#[test]
#[ignore = "requires HOPPER_INDEXED_FORWARD_ROUTER_SBF and HOPPER_ALIAS_CALLED_SBF"]
fn indexed_routes_preserve_intentional_writable_aliases_without_duplicate_table_slots() {
    let mut svm = Mollusk::default();
    svm.add_program_with_loader_and_elf(
        &ROUTER,
        &LOADER_V3,
        &read("HOPPER_INDEXED_FORWARD_ROUTER_SBF"),
    );
    svm.add_program_with_loader_and_elf(&CALLED, &LOADER_V3, &read("HOPPER_ALIAS_CALLED_SBF"));
    let (mut ix, accounts) = indexed_route(1, 8);
    // The first role starts at byte 4; the third at byte 8. Select
    // the first role again without adding an outer account meta.
    let tally_index = ix.data[4];
    ix.data[8] = tally_index;
    ix.data[9] = 1;
    let accepted = svm.process_instruction(&ix, &accounts);
    assert_eq!(accepted.raw_result, Ok(()));
    let mut expected = accounts.clone();
    expected
        .iter_mut()
        .find(|(key, _)| *key == Pubkey::new_from_array([0x10; 32]))
        .unwrap()
        .1
        .data = 1u64.to_le_bytes().to_vec();
    assert_eq!(accepted.resulting_accounts, expected);
    let (without_alias, accounts) = indexed_route(1, 8);
    let refused = svm.process_instruction(&without_alias, &accounts);
    assert!(refused.raw_result.is_err());
    assert_eq!(refused.resulting_accounts, accounts);
}

#[test]
#[ignore = "requires HOPPER_INDEXED_FORWARD_ROUTER_SBF and HOPPER_WIDE_SCRATCH_CALLED_SBF"]
fn indexed_routes_check_signer_downgrades_and_reject_malformed_role_streams() {
    use solana_instruction_error::InstructionError;

    let mut svm = Mollusk::default();
    svm.add_program_with_loader_and_elf(
        &ROUTER,
        &LOADER_V3,
        &read("HOPPER_INDEXED_FORWARD_ROUTER_SBF"),
    );
    svm.add_program_with_loader_and_elf(
        &CALLED,
        &LOADER_V3,
        &read("HOPPER_WIDE_SCRATCH_CALLED_SBF"),
    );
    let (mut ix, accounts) = indexed_route(1, 8);
    ix.data[3] = 9;
    ix.data.push(1); // venue requires the authority at role one to sign
    let accepted = svm.process_instruction(&ix, &accounts);
    assert_eq!(accepted.raw_result, Ok(()));
    let mut denied = ix.clone();
    denied.data[7] = 0;
    let refused = svm.process_instruction(&denied, &accounts);
    assert_eq!(
        refused.raw_result,
        Err(InstructionError::MissingRequiredSignature)
    );
    assert_eq!(refused.resulting_accounts, accounts);

    // Scratch smaller than the declared width, an unknown flag bit and
    // trailing bytes after the last leg must all leave state unchanged.
    for (offset, byte) in [(1, 7), (5, 4)] {
        let mut bad = ix.clone();
        bad.data[offset] = byte;
        let result = svm.process_instruction(&bad, &accounts);
        assert!(result.raw_result.is_err());
        assert_eq!(result.resulting_accounts, accounts);
    }
    let mut bad = ix;
    bad.data.push(0);
    let result = svm.process_instruction(&bad, &accounts);
    assert!(result.raw_result.is_err());
    assert_eq!(result.resulting_accounts, accounts);
}

// A large ordered role list selects just three account table slots. The
// venue checks that role two aliases the writable tally at role zero,
// that the alias shares borrow state, and that role one is a signer.
fn alias_dense_indexed_route(width: u8) -> (Instruction, Vec<(Pubkey, Account)>) {
    assert!(width >= 4);
    let (mut ix, accounts) = indexed_route(1, 3);
    let tally = ix.data[4];
    let authority = ix.data[6];
    let filler = ix.data[8];
    let mut data = vec![1, width, width, 9];
    data.extend_from_slice(&[tally, 1, authority, 2, tally, 1]);
    for role in 3..width {
        let pair = if role % 2 == 0 {
            [filler, 0]
        } else {
            [tally, 1]
        };
        data.extend_from_slice(&pair);
    }
    data.extend_from_slice(&1u64.to_le_bytes());
    data.push(1);
    ix.data = data;
    (ix, accounts)
}

#[test]
#[ignore = "requires HOPPER_INDEXED_FORWARD_ROUTER_SBF, HOPPER_INDEXED_COMPACT_ROUTER_SBF and HOPPER_WIDE_ALIAS_CALLED_SBF"]
fn compact_indexed_roles_match_full_records_with_intentional_aliases() {
    let called = read("HOPPER_WIDE_ALIAS_CALLED_SBF");
    let load = |name| {
        let elf = read(name);
        let mut svm = Mollusk::default();
        let mut budget = *svm.compute_budget();
        budget.compute_unit_limit = 1_400_000;
        svm.set_compute_budget(budget);
        svm.add_program_with_loader_and_elf(&ROUTER, &LOADER_V3, &elf);
        svm.add_program_with_loader_and_elf(&CALLED, &LOADER_V3, &called);
        println!("{name}: {} ELF bytes", elf.len());
        svm
    };
    let full = load("HOPPER_INDEXED_FORWARD_ROUTER_SBF");
    let compact = load("HOPPER_INDEXED_COMPACT_ROUTER_SBF");
    for width in [8, 32, 64, 96] {
        let (ix, accounts) = alias_dense_indexed_route(width);
        let a = full.process_instruction(&ix, &accounts);
        let b = compact.process_instruction(&ix, &accounts);
        assert_eq!(a.raw_result, Ok(()), "full {width}");
        assert_eq!(b.raw_result, a.raw_result, "compact {width}");
        let mut expected = accounts.clone();
        expected
            .iter_mut()
            .find(|(key, _)| *key == Pubkey::new_from_array([0x10; 32]))
            .unwrap()
            .1
            .data = 1u64.to_le_bytes().to_vec();
        assert_eq!(a.resulting_accounts, expected);
        assert_eq!(b.resulting_accounts, expected);
        println!(
            "{width} roles, three slots: full {} CU, compact {} CU, {} fewer ABI record bytes",
            a.compute_units_consumed,
            b.compute_units_consumed,
            (usize::from(width) - 3) * 56,
        );

        // Refuse late invalid roles, not just the first occurrence.
        for invalid in [4, u8::MAX] {
            let mut bad = ix.clone();
            let last_role = 4 + 2 * (usize::from(width) - 1);
            if invalid == 4 {
                bad.data[last_role + 1] = invalid;
            } else {
                bad.data[last_role] = invalid;
            }
            let a = full.process_instruction(&bad, &accounts);
            let b = compact.process_instruction(&bad, &accounts);
            assert!(a.raw_result.is_err());
            assert_eq!(b.raw_result, a.raw_result);
            assert_eq!(a.resulting_accounts, accounts);
            assert_eq!(b.resulting_accounts, accounts);
        }
    }
}

fn repeated_indexed_route(calls: u8, width: u8) -> (Instruction, Vec<(Pubkey, Account)>) {
    let (mut ix, mut accounts) = alias_dense_indexed_route(width);
    let mut data = vec![calls, width];
    data.extend_from_slice(&ix.data[4..4 + usize::from(width) * 2]);
    for n in 1..=calls {
        data.push(9);
        data.extend_from_slice(&u64::from(n).to_le_bytes());
        data.push(1);
    }
    ix.data = data;
    accounts
        .iter_mut()
        .find(|(key, _)| *key == Pubkey::new_from_array([0x10; 32]))
        .unwrap()
        .1
        .lamports = 10_000_000;
    (ix, accounts)
}

#[test]
#[ignore = "requires HOPPER_INDEXED_REPEAT_SBF, HOPPER_INDEXED_PREPARED_SBF and HOPPER_WIDE_GROWING_ALIAS_CALLED_SBF"]
fn prepared_indexed_routes_refresh_lengths_and_preserve_alias_effects() {
    let called = read("HOPPER_WIDE_GROWING_ALIAS_CALLED_SBF");
    let load = |name| {
        let elf = read(name);
        let mut svm = Mollusk::default();
        let mut budget = *svm.compute_budget();
        budget.compute_unit_limit = 1_400_000;
        svm.set_compute_budget(budget);
        svm.add_program_with_loader_and_elf(&ROUTER, &LOADER_V3, &elf);
        svm.add_program_with_loader_and_elf(&CALLED, &LOADER_V3, &called);
        println!("{name}: {} ELF bytes", elf.len());
        svm
    };
    let rebuilt = load("HOPPER_INDEXED_REPEAT_SBF");
    let prepared = load("HOPPER_INDEXED_PREPARED_SBF");
    for (calls, width) in [(1, 8), (2, 32), (6, 32), (6, 96), (12, 96)] {
        let (ix, accounts) = repeated_indexed_route(calls, width);
        let a = rebuilt.process_instruction(&ix, &accounts);
        let b = prepared.process_instruction(&ix, &accounts);
        assert_eq!(a.raw_result, Ok(()), "rebuilt {calls}x{width}");
        assert_eq!(b.raw_result, a.raw_result, "prepared {calls}x{width}");
        let mut expected = accounts.clone();
        let total: u64 = (1..=u64::from(calls)).sum();
        let mut bytes = total.to_le_bytes().to_vec();
        for n in 1..=u64::from(calls) {
            bytes.extend_from_slice(&n.to_le_bytes());
        }
        expected
            .iter_mut()
            .find(|(key, _)| *key == Pubkey::new_from_array([0x10; 32]))
            .unwrap()
            .1
            .data = bytes;
        assert_eq!(a.resulting_accounts, expected);
        assert_eq!(b.resulting_accounts, expected);
        println!(
            "{calls} x {width}: rebuilt {} CU, prepared {} CU",
            a.compute_units_consumed, b.compute_units_consumed
        );

        // A truncated final payload must roll back prior calls and their reallocations.
        let mut short = ix;
        short.data.pop();
        for svm in [&rebuilt, &prepared] {
            let result = svm.process_instruction(&short, &accounts);
            assert!(result.raw_result.is_err());
            assert_eq!(result.resulting_accounts, accounts);
        }
    }
}
