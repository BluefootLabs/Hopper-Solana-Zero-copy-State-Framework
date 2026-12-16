//! Repeated CPI execution with identical account topology and changing data.

use mollusk_svm::{program::loader_keys::LOADER_V3, Mollusk};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;

const ROUTER: Pubkey = Pubkey::new_from_array([0xA1; 32]);
const CALLED: Pubkey = Pubkey::new_from_array([0xA2; 32]);
const TALLY: Pubkey = Pubkey::new_from_array([0xA3; 32]);
const AUTHORITY: Pubkey = Pubkey::new_from_array([0xA4; 32]);

fn read(name: &str) -> Vec<u8> {
    std::fs::read(std::env::var(name).unwrap_or_else(|_| panic!("set {name}"))).unwrap()
}

fn fixture(count: u8, width: u8) -> (Instruction, Vec<(Pubkey, Account)>) {
    assert!(width >= 2);
    let mut metas = vec![
        AccountMeta::new_readonly(CALLED, false),
        AccountMeta::new(TALLY, false),
        AccountMeta::new_readonly(AUTHORITY, true),
    ];
    let mut accounts = vec![
        (
            CALLED,
            Account {
                lamports: 1_000_000,
                owner: LOADER_V3,
                executable: true,
                ..Account::default()
            },
        ),
        (
            TALLY,
            Account::new_with_data(1_000_000, vec![0; 8], &CALLED),
        ),
        (AUTHORITY, Account::empty(1_000_000, &Pubkey::default())),
    ];
    for slot in 2..width {
        let key = Pubkey::new_from_array([slot; 32]);
        metas.push(if slot % 2 == 0 {
            AccountMeta::new(key, false)
        } else {
            AccountMeta::new_readonly(key, false)
        });
        accounts.push((key, Account::empty(1_000_000, &Pubkey::default())));
    }
    let mut data = vec![count];
    for i in 1..=count {
        data.extend_from_slice(&u64::from(i).to_le_bytes());
    }
    (Instruction::new_with_bytes(ROUTER, &data, metas), accounts)
}

#[test]
#[ignore = "requires HOPPER_REPEAT_CPI_SBF, HOPPER_PREPARED_CPI_SBF and HOPPER_ROUTE_CALLED_SBF"]
fn prepared_topology_reduces_repeated_call_cost() {
    let ordinary = read("HOPPER_REPEAT_CPI_SBF");
    let prepared = read("HOPPER_PREPARED_CPI_SBF");
    let called = read("HOPPER_ROUTE_CALLED_SBF");
    let load = |elf: &[u8]| {
        let mut svm = Mollusk::default();
        svm.add_program_with_loader_and_elf(&ROUTER, &LOADER_V3, elf);
        svm.add_program_with_loader_and_elf(&CALLED, &LOADER_V3, &called);
        svm
    };
    let baseline = load(&ordinary);
    let reuse = load(&prepared);

    for width in [8, 16, 32] {
        for count in [1, 6, 12] {
            let (ix, accounts) = fixture(count, width);
            let before = baseline.process_instruction(&ix, &accounts);
            let after = reuse.process_instruction(&ix, &accounts);
            assert_eq!(before.raw_result, Ok(()));
            assert_eq!(after.raw_result, before.raw_result);
            assert_eq!(after.resulting_accounts, before.resulting_accounts);
            let tally = after
                .resulting_accounts
                .iter()
                .find(|(key, _)| *key == TALLY)
                .unwrap();
            let n = u64::from(count);
            assert_eq!(tally.1.data, (n * (n + 1) / 2).to_le_bytes());
            println!(
                "{count} calls x {width} accounts: {} -> {} CU",
                before.compute_units_consumed, after.compute_units_consumed
            );
            // A prepared plan has a setup cost. Gate the repeated workloads
            // rather than requiring an advantage on the single-call control.
            if count > 1 {
                assert!(after.compute_units_consumed < before.compute_units_consumed);
            }
        }
    }

    // Keep both occurrences of a repeated read-only role, deduplicating
    // only its account info. Both paths must produce the same effects.
    let (mut ix, accounts) = fixture(6, 8);
    ix.accounts[4] = AccountMeta::new_readonly(AUTHORITY, true);
    let before = baseline.process_instruction(&ix, &accounts);
    let after = reuse.process_instruction(&ix, &accounts);
    assert_eq!(before.raw_result, Ok(()));
    assert_eq!(after.raw_result, before.raw_result);
    assert_eq!(after.resulting_accounts, before.resulting_accounts);

    let (mut ix, accounts) = fixture(6, 8);
    ix.accounts[3] = ix.accounts[1].clone();
    let before = baseline.process_instruction(&ix, &accounts);
    let after = reuse.process_instruction(&ix, &accounts);
    assert!(before.raw_result.is_err());
    assert_eq!(after.raw_result, before.raw_result);
    assert_eq!(after.resulting_accounts, before.resulting_accounts);

    // The second CPI overflows the tally. Both programs must fail with
    // identical results, including rollback of the earlier successful CPI.
    let (mut ix, accounts) = fixture(2, 8);
    ix.data[9..17].copy_from_slice(&u64::MAX.to_le_bytes());
    let before = baseline.process_instruction(&ix, &accounts);
    let after = reuse.process_instruction(&ix, &accounts);
    assert!(before.raw_result.is_err());
    assert_eq!(after.raw_result, before.raw_result);
    assert_eq!(after.resulting_accounts, before.resulting_accounts);

    let (mut ix, accounts) = fixture(2, 8);
    ix.data.pop();
    let before = baseline.process_instruction(&ix, &accounts);
    let after = reuse.process_instruction(&ix, &accounts);
    assert!(before.raw_result.is_err());
    assert_eq!(after.raw_result, before.raw_result);
    assert_eq!(after.resulting_accounts, before.resulting_accounts);

    println!(
        "repeated CPI router ELF: {} -> {} bytes",
        ordinary.len(),
        prepared.len()
    );
    // Preparing is a second pass over the accounts and a call through a
    // closure. It measured 1,120 bytes over the router that rebuilds the
    // metas on every call.
    assert!(
        prepared.len() <= ordinary.len() + 1_200,
        "a prepared call may add at most 1,200 bytes to the router"
    );
}

#[test]
#[ignore = "requires HOPPER_PREPARED_CPI_SBF, HOPPER_REPEAT_CPI_SBF and HOPPER_GROWING_CALLED_SBF"]
fn prepared_invocations_refresh_account_lengths_after_cpi_growth() {
    let called = read("HOPPER_GROWING_CALLED_SBF");
    let (ix, mut accounts) = fixture(6, 8);
    accounts
        .iter_mut()
        .find(|(key, _)| *key == TALLY)
        .unwrap()
        .1
        .lamports = 10_000_000;
    let mut expected = 21u64.to_le_bytes().to_vec();
    for i in 1..=6u64 {
        expected.extend_from_slice(&i.to_le_bytes());
    }
    let mut snapshots = Vec::new();
    for name in ["HOPPER_REPEAT_CPI_SBF", "HOPPER_PREPARED_CPI_SBF"] {
        let mut svm = Mollusk::default();
        svm.add_program_with_loader_and_elf(&ROUTER, &LOADER_V3, &read(name));
        svm.add_program_with_loader_and_elf(&CALLED, &LOADER_V3, &called);
        let result = svm.process_instruction(&ix, &accounts);
        assert_eq!(result.raw_result, Ok(()));
        let tally = result
            .resulting_accounts
            .iter()
            .find(|(key, _)| *key == TALLY)
            .unwrap();
        assert_eq!(tally.1.data, expected);
        snapshots.push(result.resulting_accounts);
    }
    assert_eq!(snapshots[0], snapshots[1]);
}

#[test]
#[ignore = "requires HOPPER_CONTEXT_NAMED_SBF, HOPPER_CONTEXT_INDEXED_SBF and HOPPER_ROUTE_CALLED_SBF"]
fn named_context_plans_match_explicit_indices() {
    let named = read("HOPPER_CONTEXT_NAMED_SBF");
    let indexed = read("HOPPER_CONTEXT_INDEXED_SBF");
    let called = read("HOPPER_ROUTE_CALLED_SBF");
    let load = |elf: &[u8]| {
        let mut svm = Mollusk::default();
        svm.add_program_with_loader_and_elf(&ROUTER, &LOADER_V3, elf);
        svm.add_program_with_loader_and_elf(&CALLED, &LOADER_V3, &called);
        svm
    };
    let named_vm = load(&named);
    let indexed_vm = load(&indexed);
    for count in [1, 6, 12] {
        let (ix, accounts) = fixture(count, 8);
        let before = indexed_vm.process_instruction(&ix, &accounts);
        let after = named_vm.process_instruction(&ix, &accounts);
        assert_eq!(before.raw_result, Ok(()));
        assert_eq!(after.raw_result, before.raw_result);
        assert_eq!(after.resulting_accounts, before.resulting_accounts);
        let tally = after
            .resulting_accounts
            .iter()
            .find(|(key, _)| *key == TALLY)
            .unwrap();
        let n = u64::from(count);
        assert_eq!(tally.1.data, (n * (n + 1) / 2).to_le_bytes());
        assert_eq!(after.compute_units_consumed, before.compute_units_consumed);
        println!(
            "named and indexed context, {count} calls: {} CU",
            after.compute_units_consumed
        );
    }

    let (ix, accounts) = fixture(6, 8);
    let mut absent = ix.clone();
    absent.accounts.pop();
    let mut alias = ix.clone();
    alias.accounts[3] = alias.accounts[1].clone();
    let mut unsigned = ix;
    unsigned.accounts[2].is_signer = false;
    for invalid in [absent, alias, unsigned] {
        let before = indexed_vm.process_instruction(&invalid, &accounts);
        let after = named_vm.process_instruction(&invalid, &accounts);
        assert!(before.raw_result.is_err());
        assert_eq!(after.raw_result, before.raw_result);
        assert_eq!(after.resulting_accounts, before.resulting_accounts);
    }

    println!(
        "named / indexed ELF: {} / {} bytes",
        named.len(),
        indexed.len()
    );
    assert_eq!(
        named.len(),
        indexed.len(),
        "named selectors must not grow the binary"
    );
}

#[test]
#[ignore = "requires HOPPER_ALIAS_CPI_SBF, HOPPER_PREPARED_CPI_SBF and HOPPER_ALIAS_CALLED_SBF"]
fn intentional_writable_aliases_reach_the_callee_in_order() {
    let called = read("HOPPER_ALIAS_CALLED_SBF");
    let load = |name| {
        let mut svm = Mollusk::default();
        svm.add_program_with_loader_and_elf(&ROUTER, &LOADER_V3, &read(name));
        svm.add_program_with_loader_and_elf(&CALLED, &LOADER_V3, &called);
        svm
    };
    let strict = load("HOPPER_PREPARED_CPI_SBF");
    let aliases = load("HOPPER_ALIAS_CPI_SBF");
    let (mut ix, accounts) = fixture(6, 8);
    ix.accounts[3] = ix.accounts[1].clone();

    let refused = strict.process_instruction(&ix, &accounts);
    assert!(refused.raw_result.is_err());
    assert_eq!(refused.resulting_accounts, accounts);

    let accepted = aliases.process_instruction(&ix, &accounts);
    assert_eq!(accepted.raw_result, Ok(()));
    let mut expected = accounts.clone();
    expected
        .iter_mut()
        .find(|(key, _)| *key == TALLY)
        .unwrap()
        .1
        .data = 21u64.to_le_bytes().to_vec();
    assert_eq!(accepted.resulting_accounts, expected);
    println!(
        "intentional writable alias: {} CU",
        accepted.compute_units_consumed
    );

    let (wrong_alias, accounts) = fixture(6, 8);
    let refused = aliases.process_instruction(&wrong_alias, &accounts);
    assert!(refused.raw_result.is_err());
    assert_eq!(refused.resulting_accounts, accounts);

    let (mut overflow, accounts) = fixture(2, 8);
    overflow.accounts[3] = overflow.accounts[1].clone();
    overflow.data[9..17].copy_from_slice(&u64::MAX.to_le_bytes());
    let refused = aliases.process_instruction(&overflow, &accounts);
    assert!(refused.raw_result.is_err());
    assert_eq!(refused.resulting_accounts, accounts);
}
