use mollusk_svm::{program::loader_keys::LOADER_V3, Mollusk};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_instruction_error::InstructionError;
use solana_pubkey::Pubkey;
use std::collections::BTreeMap;

type Bank = BTreeMap<Pubkey, Account>;

fn invoke(
    svm: &Mollusk,
    program: Pubkey,
    bank: &mut Bank,
    keys: Vec<AccountMeta>,
    tag: u8,
    args: &[u64],
) -> Result<u64, InstructionError> {
    let mut data = vec![tag];
    for arg in args {
        data.extend_from_slice(&arg.to_le_bytes());
    }
    let mut input = Bank::new();
    for meta in &keys {
        input.insert(
            meta.pubkey,
            bank.get(&meta.pubkey).cloned().unwrap_or_default(),
        );
    }
    let input: Vec<_> = input.into_iter().collect();
    let result =
        svm.process_instruction(&Instruction::new_with_bytes(program, &data, keys), &input);
    if result.raw_result.is_ok() {
        bank.extend(result.resulting_accounts);
    } else {
        assert_eq!(
            result.resulting_accounts, input,
            "failed instruction changed account bytes"
        );
    }
    result.raw_result.map(|()| result.compute_units_consumed)
}

#[test]
#[ignore = "requires sBPF builds and matching manifests for both ledger placements"]
fn same_rust_body_moves_value_across_record_placements() {
    let builds = std::path::PathBuf::from(std::env::var_os("HOPPER_RECORD_BUILDS").unwrap());
    let program = Pubkey::new_unique();
    let issuer = Pubkey::new_unique();
    for (name, lanes) in [("one", 1u64), ("four", 4)] {
        let dir = builds.join(name);
        let manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest["indexes"][0]["lanes"], lanes);
        let hex = manifest["layouts"][0]["layoutId"].as_str().unwrap();
        let layout: [u8; 8] =
            core::array::from_fn(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap());
        let route = |id: u64| {
            let page = (id / 16) ^ (id % lanes);
            Pubkey::find_program_address(
                &[
                    b"hopper-index-v1",
                    &layout,
                    issuer.as_ref(),
                    &page.to_le_bytes(),
                ],
                &program,
            )
            .0
        };
        let mut svm = Mollusk::default();
        svm.add_program_with_loader_and_elf(
            &program,
            &LOADER_V3,
            &std::fs::read(dir.join("hopper_record_ledger.so")).unwrap(),
        );
        let (system, system_account) = mollusk_svm::program::keyed_account_for_system_program();
        let mut bank = Bank::from([
            (system, system_account),
            (issuer, Account::new(50_000_000, 0, &system)),
        ]);
        let mut expected = BTreeMap::new();
        let metas = |ids: &[u64]| {
            let mut keys = vec![AccountMeta::new_readonly(issuer, true)];
            for &id in ids {
                let page = route(id);
                if !keys.iter().any(|m| m.pubkey == page) {
                    keys.push(AccountMeta::new(page, false));
                }
            }
            keys
        };
        for id in [0, 1, 2, 3, 4, 8, 16] {
            let page = route(id);
            expected.entry(page).or_insert_with(|| {
                invoke(
                    &svm,
                    program,
                    &mut bank,
                    vec![
                        AccountMeta::new(issuer, true),
                        AccountMeta::new(page, false),
                        AccountMeta::new_readonly(system, false),
                    ],
                    0,
                    &[id],
                )
                .unwrap();
                [0u64; 16]
            });
        }
        for (id, value) in [(8, 100), (2, u64::MAX)] {
            invoke(&svm, program, &mut bank, metas(&[id]), 1, &[id, value]).unwrap();
            expected.get_mut(&route(id)).unwrap()[(id % 16) as usize] = value;
        }
        for (ids, amount, fee, verdict) in [
            ([8, 0, 4], 19, 2, Ok(())), // same page, reverse physical slot order
            ([8, 1, 4], 17, 3, Ok(())), // two pages interleaved in source order
            ([8, 1, 3], 13, 1, Ok(())), // three separate pages with four lanes
            ([0, 1, 16], 7, 1, Ok(())),
            ([8, 1, 2], 8, 1, Err(InstructionError::ArithmeticOverflow)), // last credit fails
            ([8, 8, 4], 1, 0, Err(InstructionError::InvalidArgument)),
            (
                [8, 1, 4],
                1000,
                0,
                Err(InstructionError::ArithmeticOverflow),
            ),
            (
                [8, 1, 4],
                1,
                2,
                Err(InstructionError::InvalidInstructionData),
            ),
        ] {
            let keys = metas(&ids);
            let result = invoke(
                &svm,
                program,
                &mut bank,
                keys.clone(),
                2,
                &[ids[0], ids[1], ids[2], amount, fee],
            );
            assert_eq!(result.as_ref().map(|_| ()).map_err(Clone::clone), verdict);
            if let Ok(cu) = result {
                println!("{lanes} lanes, {ids:?}, {} pages, {cu} CU", keys.len() - 1);
                expected.get_mut(&route(ids[0])).unwrap()[(ids[0] % 16) as usize] -= amount;
                expected.get_mut(&route(ids[1])).unwrap()[(ids[1] % 16) as usize] += amount - fee;
                expected.get_mut(&route(ids[2])).unwrap()[(ids[2] % 16) as usize] += fee;
            }
            for (page, values) in &expected {
                let a = &bank[page];
                assert_eq!(a.owner, program);
                assert_eq!(a.data.len(), 144);
                assert_eq!(&a.data[4..12], &layout);
                for (cell, bytes) in values.iter().zip(a.data[16..].chunks_exact(8)) {
                    assert_eq!(cell.to_le_bytes(), bytes);
                }
            }
        }
        let args = [8, 1, 16, 1, 0];
        let canonical = metas(&args[..3]);
        let mut swapped = canonical.clone();
        swapped.swap(1, 2);
        assert_eq!(
            invoke(&svm, program, &mut bank, swapped, 2, &args),
            Err(InstructionError::InvalidSeeds)
        );
        let mut missing = canonical.clone();
        missing.pop();
        assert!(invoke(&svm, program, &mut bank, missing, 2, &args).is_err());
        let mut readonly = canonical.clone();
        readonly[1].is_writable = false;
        assert!(invoke(&svm, program, &mut bank, readonly, 2, &args).is_err());
        let mut unsigned = canonical;
        unsigned[0].is_signer = false;
        assert!(invoke(&svm, program, &mut bank, unsigned, 2, &args).is_err());
        let mut redundant = metas(&[8, 0, 4]);
        redundant.push(redundant[1].clone());
        assert!(invoke(&svm, program, &mut bank, redundant, 2, &[8, 0, 4, 1, 0]).is_err());
    }
}
