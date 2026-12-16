//! Replay equal-length layouts at the same address across two compiled images.
use mollusk_svm::program::{keyed_account_for_system_program, loader_keys::LOADER_V3};
use mollusk_svm::Mollusk;
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_instruction_error::InstructionError;
use solana_pubkey::Pubkey;

const PROGRAM: Pubkey = Pubkey::from_str_const("GJQcuWrT2f3f4KNuJcXhhwUa1ZQTYbxzzJ1hotzKu8hS");
const PAYER: Pubkey = Pubkey::new_from_array([1; 32]);
const SYSTEM: Pubkey = Pubkey::new_from_array([0; 32]);

fn load(variable: &str) -> Mollusk {
    let elf = std::fs::read(std::env::var(variable).unwrap_or_else(|_| panic!("set {variable}")))
        .unwrap();
    let mut vm = Mollusk::default();
    vm.add_program_with_loader_and_elf(&PROGRAM, &LOADER_V3, &elf);
    vm
}

fn create(vm: &Mollusk, key: Pubkey, bump: u8) -> Account {
    let ix = Instruction::new_with_bytes(
        PROGRAM,
        &[0, bump],
        vec![
            AccountMeta::new(PAYER, true),
            AccountMeta::new(key, false),
            AccountMeta::new_readonly(SYSTEM, false),
        ],
    );
    let result = vm.process_instruction(
        &ix,
        &[
            (PAYER, Account::empty(1_000_000_000, &SYSTEM)),
            (key, Account::default()),
            keyed_account_for_system_program(),
        ],
    );
    assert_eq!(result.raw_result, Ok(()));
    result.get_account(&key).unwrap().clone()
}

#[test]
#[ignore = "needs two counter ELFs with distinct same-size layouts"]
fn same_pda_and_tag_do_not_authorize_a_different_layout() {
    let old = load("HOPPER_LAYOUT_OLD_SBF");
    let new = load("HOPPER_LAYOUT_NEW_SBF");
    let (key, bump) = Pubkey::find_program_address(&[b"counter", PAYER.as_ref()], &PROGRAM);
    let ix = Instruction::new_with_bytes(
        PROGRAM,
        &[1],
        vec![
            AccountMeta::new_readonly(PAYER, true),
            AccountMeta::new(key, false),
        ],
    );
    let before = create(&old, key, bump);
    let after = create(&new, key, bump);
    assert_eq!(before.data.len(), 18);
    assert_eq!(before.data[0], 0x49);
    assert_eq!(before.data[9], bump);
    assert_ne!(before.data[1..9], after.data[1..9]);
    let erased = |a: &Account| {
        let mut a = a.clone();
        a.data.drain(1..9);
        a
    };
    assert_eq!(erased(&before), erased(&after));
    let id = |a: &Account| u64::from_le_bytes(a.data[1..9].try_into().unwrap());
    // An XOR overlay would give these two different counts the same wire value.
    let alias = id(&before) ^ id(&after);
    assert_eq!(id(&before), id(&after) ^ alias);
    for (vm, own, foreign) in [(&old, &before, &after), (&new, &after, &before)] {
        for value in [0u64, 1, 1 << 63, u64::MAX - 1, u64::MAX, alias] {
            for (original, valid) in [(own, true), (foreign, false)] {
                let mut record = original.clone();
                record.data[10..18].copy_from_slice(&value.to_le_bytes());
                let accounts = [
                    (PAYER, Account::empty(1_000_000_000, &SYSTEM)),
                    (key, record.clone()),
                ];
                let result = vm.process_instruction(&ix, &accounts);
                let expected = if !valid {
                    Err(InstructionError::InvalidAccountData)
                } else if value == u64::MAX {
                    Err(InstructionError::ArithmeticOverflow)
                } else {
                    Ok(())
                };
                assert_eq!(result.raw_result, expected);
                if valid && value != u64::MAX {
                    record.data[10..18].copy_from_slice(&(value + 1).to_le_bytes());
                }
                assert_eq!(result.get_account(&key), Some(&record));
                assert_eq!(result.get_account(&PAYER), Some(&accounts[0].1));
                println!(
                    "layout-case {}",
                    serde_json::json!({
                        "own":valid, "value":value.to_string(), "programId":PROGRAM.to_string(),
                        "key":key.to_string(), "bump":bump, "tag":record.data[0],
                        "expectedId":own.data[1..9], "actualId":original.data[1..9],
                        "cu":result.compute_units_consumed, "result":format!("{:?}",result.raw_result),
                    })
                );
            }
        }
    }
}
