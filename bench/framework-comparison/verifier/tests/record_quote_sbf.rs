use mollusk_svm::{program::loader_keys::LOADER_V3, Mollusk};
use serde_json::Value;
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;
use std::{collections::BTreeMap, path::PathBuf, str::FromStr};

fn key(value: &Value) -> Pubkey {
    Pubkey::from_str(value.as_str().unwrap()).unwrap()
}

fn bytes(value: &Value) -> Vec<u8> {
    let hex = value.as_str().unwrap();
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
#[ignore = "requires the compiled program and generated-client fixture in HOPPER_QUOTE_BUILD"]
fn generated_quotes_run_with_the_declared_privileges() {
    let dir = PathBuf::from(std::env::var_os("HOPPER_QUOTE_BUILD").unwrap());
    let fixture: Value =
        serde_json::from_slice(&std::fs::read(dir.join("quote-fixture.json")).unwrap()).unwrap();
    let program = key(&fixture["program"]);
    let mut svm = Mollusk::default();
    svm.add_program_with_loader_and_elf(
        &program,
        &LOADER_V3,
        &std::fs::read(dir.join("hopper_record_quote.so")).unwrap(),
    );
    let mut bank = BTreeMap::new();
    for record in fixture["accounts"].as_array().unwrap() {
        let info = &record["account"];
        let account = Account {
            lamports: info["lamports"].as_u64().unwrap(),
            owner: key(&info["owner"]),
            data: bytes(&record["dataHex"]),
            ..Account::default()
        };
        bank.insert(key(&record["pubkey"]), account);
    }
    for case in fixture["cases"].as_array().unwrap() {
        let metas: Vec<_> = case["keys"]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| AccountMeta {
                pubkey: key(&k["key"]),
                is_signer: k["signer"].as_bool().unwrap(),
                is_writable: k["writable"].as_bool().unwrap(),
            })
            .collect();
        let input: Vec<_> = metas
            .iter()
            .map(|m| (m.pubkey, bank[&m.pubkey].clone()))
            .collect();
        let ix = Instruction::new_with_bytes(program, &bytes(&case["data"]), metas);
        let result = svm.process_instruction(&ix, &input);
        assert_eq!(
            result
                .raw_result
                .as_ref()
                .err()
                .map(|e| format!("{e:?}"))
                .as_deref(),
            case["error"].as_str(),
            "{}",
            case["label"]
        );
        if result.raw_result.is_err() {
            assert_eq!(input, result.resulting_accounts);
        }
        bank.extend(result.resulting_accounts);
        for (address, data) in case["pages"].as_object().unwrap() {
            assert_eq!(
                bank[&address.parse::<Pubkey>().unwrap()].data,
                bytes(data),
                "{}",
                case["label"]
            );
        }
        println!("{}: {} CU", case["label"], result.compute_units_consumed);
    }
}
