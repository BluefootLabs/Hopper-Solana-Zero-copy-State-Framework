//! Compare the same dynamic router before and after retained meta indexing.
//! Build both router ELFs from the same toolchain/profile and builder-relay
//! feature. The indexing baseline is ec9d5210ee659a8bed57de2c8a8acfd6627ed79d.
//! The packing baseline is 5c617851620df2035b6812be541e56c3dd9745ff.
//! The borrowed-projection baseline is 74b77ec7def0e81aabeabcbcdba11fb49bd4fde0.
//!
//! Measured on sBPF v3 with platform-tools v1.57. Indexing: an eight-account
//! leg from 3,494 to 2,609 compute units and the router from 5,672 to 4,936
//! bytes. Packing: 2,884 to 2,609 and 5,008 to 4,936. Borrowing the account
//! list when no account repeats: 2,732 to 2,609, and the router 256 bytes
//! larger, because the path that copies a deduplicated list stays for the
//! routes that need it.

use mollusk_svm::{program::loader_keys::LOADER_V3, Mollusk};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;

const ROUTER: Pubkey = Pubkey::new_from_array([0xA1; 32]);
const CALLED: Pubkey = Pubkey::new_from_array([0xA2; 32]);
const AUTHORITY: Pubkey = Pubkey::new_from_array([0xA3; 32]);

fn read(name: &str) -> Vec<u8> {
    std::fs::read(std::env::var(name).unwrap_or_else(|_| panic!("set {name}"))).unwrap()
}

fn route(legs: u8, width: u8) -> (Instruction, Vec<(Pubkey, Account)>) {
    let mut metas = vec![AccountMeta::new_readonly(CALLED, false)];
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

#[test]
#[ignore = "requires HOPPER_DYN_CPI_BASELINE_SBF, HOPPER_ROUTE_BUILDER_SBF and HOPPER_ROUTE_CALLED_SBF"]
fn indexed_builder_reduces_compute_without_changing_callee_state() {
    compare_builder("HOPPER_DYN_CPI_BASELINE_SBF", true, 0);
}

#[test]
#[ignore = "requires HOPPER_CPI_PACKED_BASELINE_SBF, HOPPER_ROUTE_BUILDER_SBF and HOPPER_ROUTE_CALLED_SBF"]
fn packed_info_projection_preserves_effects_and_cost() {
    compare_builder("HOPPER_CPI_PACKED_BASELINE_SBF", false, 0);
}

#[test]
#[ignore = "requires HOPPER_CPI_INFO_REUSE_BASELINE_SBF, HOPPER_ROUTE_BUILDER_SBF and HOPPER_ROUTE_CALLED_SBF"]
fn borrowed_info_projection_trades_bytes_for_compute() {
    // Every shape costs less compute. The router may be larger by the
    // second path, which measured 256 bytes.
    compare_builder("HOPPER_CPI_INFO_REUSE_BASELINE_SBF", true, 320);
}

/// Run the same routes through the baseline router and the current one.
/// `strict_improvement` requires lower compute for every shape, and a
/// smaller router unless `size_allowance` says how many bytes it may grow.
fn compare_builder(baseline_env: &str, strict_improvement: bool, size_allowance: usize) {
    let old = read(baseline_env);
    let new = read("HOPPER_ROUTE_BUILDER_SBF");
    let called = read("HOPPER_ROUTE_CALLED_SBF");
    let load = |elf: &[u8]| {
        let mut svm = Mollusk::default();
        svm.add_program_with_loader_and_elf(&ROUTER, &LOADER_V3, elf);
        svm.add_program_with_loader_and_elf(&CALLED, &LOADER_V3, &called);
        svm
    };
    let baseline = load(&old);
    let indexed = load(&new);

    for (legs, width) in [(1, 8), (6, 8), (1, 16), (3, 16), (1, 32)] {
        let (ix, accounts) = route(legs, width);
        let before = baseline.process_instruction(&ix, &accounts);
        let after = indexed.process_instruction(&ix, &accounts);
        assert_eq!(before.raw_result, Ok(()), "{legs}x{width}");
        assert_eq!(after.raw_result, before.raw_result);
        assert_eq!(after.resulting_accounts, before.resulting_accounts);
        for leg in 0..legs {
            let tally = Pubkey::new_from_array([0x10 + leg; 32]);
            let state = after
                .resulting_accounts
                .iter()
                .find(|(key, _)| *key == tally)
                .unwrap();
            assert_eq!(state.1.data, u64::from(leg + 1).to_le_bytes());
        }
        println!(
            "{legs}x{width}: {} -> {} CU",
            before.compute_units_consumed, after.compute_units_consumed
        );
        if strict_improvement {
            assert!(after.compute_units_consumed < before.compute_units_consumed);
        } else {
            assert!(after.compute_units_consumed <= before.compute_units_consumed);
        }
    }

    // Reuse the route authority in a second read-only slot. The ordered
    // metas retain both occurrences, but only one info reaches the callee.
    let (mut repeated, accounts) = route(1, 8);
    repeated.accounts[4] = AccountMeta::new_readonly(AUTHORITY, true);
    let before = baseline.process_instruction(&repeated, &accounts);
    let after = indexed.process_instruction(&repeated, &accounts);
    assert_eq!(before.raw_result, Ok(()));
    assert_eq!(after.raw_result, before.raw_result);
    assert_eq!(after.resulting_accounts, before.resulting_accounts);

    // Replace a writable extra with the writable tally. The strict
    // builder must still refuse two writable metas before the call.
    let (mut duplicate, accounts) = route(1, 8);
    duplicate.accounts[3] = duplicate.accounts[1].clone();
    let before = baseline.process_instruction(&duplicate, &accounts);
    let after = indexed.process_instruction(&duplicate, &accounts);
    assert!(before.raw_result.is_err());
    assert_eq!(after.raw_result, before.raw_result);
    assert_eq!(after.resulting_accounts, before.resulting_accounts);

    println!("dynamic router ELF: {} -> {} bytes", old.len(), new.len());
    if strict_improvement && size_allowance == 0 {
        assert!(
            new.len() < old.len(),
            "the indexed builder must reduce ELF size"
        );
    } else {
        assert!(
            new.len() <= old.len() + size_allowance,
            "the builder may grow the router by at most {size_allowance} bytes"
        );
    }
}
