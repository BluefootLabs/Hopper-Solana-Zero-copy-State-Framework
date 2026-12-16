use mollusk_svm::{program::loader_keys::LOADER_V3, Mollusk};
use mollusk_svm_programs_token::token;
use serde_json::Value;
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_instruction_error::InstructionError;
use solana_pubkey::Pubkey;
use std::{collections::BTreeMap, fs, str::FromStr};

fn instruction(client: &Value, name: &str) -> Instruction {
    let call = &client["calls"][name];
    let data = call["data"].as_str().unwrap();
    let bytes: Vec<_> = (0..data.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&data[i..i + 2], 16).unwrap())
        .collect();
    let accounts = call["keys"]
        .as_array()
        .unwrap()
        .iter()
        .zip(call["roles"].as_array().unwrap())
        .map(|(key, flags)| AccountMeta {
            pubkey: Pubkey::from_str(key.as_str().unwrap()).unwrap(),
            is_signer: flags[0].as_bool().unwrap(),
            is_writable: flags[1].as_bool().unwrap(),
        })
        .collect();
    Instruction::new_with_bytes(
        client["program"].as_str().unwrap().parse().unwrap(),
        &bytes,
        accounts,
    )
}

fn replay(sdk: &Value, elf: &[u8]) -> Vec<Vec<(Pubkey, Account)>> {
    let init = instruction(sdk, "initialize");
    let mint = instruction(sdk, "mintToUser");
    let transfer = instruction(sdk, "transferMintAuthority");
    let id = init.program_id;
    let config = init.accounts[0].pubkey;
    let admin = init.accounts[1].pubkey;
    let mint_key = init.accounts[2].pubkey;
    let recipient = mint.accounts[2].pubkey;
    let authority = mint.accounts[3].pubkey;
    let (derived, bump) =
        Pubkey::find_program_address(&[b"mint_authority", mint_key.as_ref()], &id);
    assert_eq!(authority, derived);

    let mut svm = Mollusk::default();
    svm.add_program_with_loader_and_elf(&id, &LOADER_V3, elf);
    token::add_program(&mut svm);
    let mut mint_state =
        Account::new_with_data(svm.rent().minimum_balance(82), vec![0; 82], &token::ID);
    mint_state.data[..4].copy_from_slice(&1u32.to_le_bytes());
    mint_state.data[4..36].copy_from_slice(admin.as_ref());
    mint_state.data[44] = 6;
    mint_state.data[45] = 1;
    let mut destination =
        Account::new_with_data(svm.rent().minimum_balance(165), vec![0; 165], &token::ID);
    destination.data[..32].copy_from_slice(mint_key.as_ref());
    destination.data[32..64].copy_from_slice(admin.as_ref());
    destination.data[108] = 1;
    let mut state = BTreeMap::from([
        (config, Account::default()),
        (authority, Account::default()),
        (admin, Account::empty(1_000_000_000, &Pubkey::default())),
        (mint_key, mint_state),
        (recipient, destination),
        (token::ID, token::account()),
        svm.sysvars().keyed_account_for_rent_sysvar(),
        mollusk_svm::program::keyed_account_for_system_program(),
    ]);
    let expected_data = [
        [0xd8, 0x1f, 0x31, 0x9a, 0x6a, 0x7d, 0x8f, 0x8e].as_slice(),
        admin.as_ref(),
        mint_key.as_ref(),
        authority.as_ref(),
        &[bump],
    ]
    .concat();
    let mut snapshots = Vec::new();
    for (name, ix) in [
        ("initialize", &init),
        ("mintToUser", &mint),
        ("transferMintAuthority", &transfer),
    ] {
        let accounts: Vec<_> = ix
            .accounts
            .iter()
            .map(|m| (m.pubkey, state[&m.pubkey].clone()))
            .collect();
        let result = svm.process_instruction(ix, &accounts);
        assert_eq!(result.raw_result, Ok(()), "{name}");
        state.extend(result.resulting_accounts);
        assert_eq!(state[&config].owner, id);
        assert_eq!(state[&config].lamports, svm.rent().minimum_balance(105));
        assert_eq!(state[&config].data, expected_data);
        let tokens: u64 = if name == "initialize" { 0 } else { 513 };
        assert_eq!(&state[&mint_key].data[36..44], &tokens.to_le_bytes());
        assert_eq!(&state[&recipient].data[64..72], &tokens.to_le_bytes());
        let mint_authority = if name == "transferMintAuthority" {
            admin
        } else {
            authority
        };
        assert_eq!(&state[&mint_key].data[4..36], mint_authority.as_ref());
        println!("{name}: {} CU", result.compute_units_consumed);
        snapshots.push(
            state
                .iter()
                .map(|(key, value)| (*key, value.clone()))
                .collect(),
        );
        if name == "initialize" {
            let mut other_admin = transfer.clone();
            other_admin.accounts[1].pubkey = Pubkey::new_from_array([21; 32]);
            state.insert(
                other_admin.accounts[1].pubkey,
                Account::empty(1_000_000_000, &Pubkey::default()),
            );
            for (label, rejected, expected) in [
                ("repeatInitialize", &init, 0),
                ("differentAdmin", &other_admin, 2001),
            ] {
                let supplied: Vec<_> = rejected
                    .accounts
                    .iter()
                    .map(|m| (m.pubkey, state[&m.pubkey].clone()))
                    .collect();
                let result = svm.process_instruction(rejected, &supplied);
                assert_eq!(
                    result.raw_result,
                    Err(InstructionError::Custom(expected)),
                    "{label}"
                );
                assert_eq!(result.resulting_accounts, supplied, "{label}");
                println!("{label}: {} CU", result.compute_units_consumed);
            }
        }
    }
    snapshots
}

#[test]
#[ignore = "requires the Drift reference and Hopper port executables, see bench/anchor-idl/README.md"]
fn original_sdk_calls_leave_the_same_accounts_after_every_operation() {
    let sdk = serde_json::from_str(include_str!(
        "../../../../audit/port-verification-2026-12-11/drift-sdk.json"
    ))
    .unwrap();
    let elf = |variable| fs::read(std::env::var(variable).unwrap()).unwrap();
    let original = replay(&sdk, &elf("HOPPER_DRIFT_REFERENCE_SBF"));
    let hopper = replay(&sdk, &elf("HOPPER_DRIFT_PORT_SBF"));
    assert_eq!(original, hopper);
}
