//! An application can name the unit, the beneficiary and the quantity it expects.
//! Run two successful alternatives on identical input and compare that promise.
use mollusk_svm::{program::loader_keys::LOADER_V3, Mollusk};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use std::collections::BTreeMap;

#[path = "support/quantity_outcomes.rs"]
mod quantity_outcomes;
use quantity_outcomes::changes;

#[test]
#[ignore = "requires HOPPER_INVENTORY_SBF for the four-lane inventory example"]
fn stock_depends_on_the_catalog_id_even_when_page_and_total_match() {
    let proof: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../audit/indexed-state-2026-11-28/inventory-devnet.json"
    ))
    .unwrap();
    let program = proof["program"].as_str().unwrap().parse().unwrap();
    let merchant = proof["merchant"].as_str().unwrap().parse().unwrap();
    let address = proof["routes"]["0"]["page"].as_str().unwrap();
    assert_eq!(proof["routes"]["4"]["page"].as_str(), Some(address));
    let page = address.parse().unwrap();
    let mut svm = Mollusk::default();
    let elf = std::fs::read(std::env::var_os("HOPPER_INVENTORY_SBF").unwrap()).unwrap();
    svm.add_program_with_loader_and_elf(&program, &LOADER_V3, &elf);
    let (system, system_account) = mollusk_svm::program::keyed_account_for_system_program();
    let payer = Account::empty(50_000_000, &system);
    let open = Instruction::new_with_bytes(
        program,
        &[0; 9],
        vec![
            AccountMeta::new(merchant, true),
            AccountMeta::new(page, false),
            AccountMeta::new_readonly(system, false),
        ],
    );
    let opened = svm.process_instruction(
        &open,
        &[
            (merchant, payer),
            (page, Account::default()),
            (system, system_account),
        ],
    );
    assert_eq!(opened.raw_result, Ok(()));
    let before = &opened.resulting_accounts;
    let stock = |account: &Account| -> BTreeMap<_, _> {
        assert_eq!(account.owner, program);
        assert_eq!(account.data.len(), 144);
        assert_eq!(account.data[..16], before[1].1.data[..16]);
        account.data[16..]
            .as_chunks::<8>()
            .0
            .iter()
            .enumerate()
            .map(|(slot, cell)| {
                // Inverse mapping for physical page zero. Observe every catalog ID
                // in the page, including neighbors that received no write.
                let id = (16 * (slot % 4) + slot) as u64;
                ((merchant, id), u64::from_le_bytes(*cell))
            })
            .collect()
    };
    let requested = BTreeMap::from([((merchant, 0u64), 13i128)]);
    for id in [0u64, 4] {
        let bytes = [&[1u8][..], &id.to_le_bytes(), &13u64.to_le_bytes()].concat();
        let restock = Instruction::new_with_bytes(
            program,
            &bytes,
            vec![
                AccountMeta::new_readonly(merchant, true),
                AccountMeta::new(page, false),
            ],
        );
        let result = svm.process_instruction(&restock, before);
        assert_eq!(result.raw_result, Ok(()));
        let observed = changes(stock(&before[1].1), stock(&result.resulting_accounts[1].1));
        assert_eq!(observed.values().sum::<i128>(), 13);
        assert_eq!(observed, BTreeMap::from([((merchant, id), 13)]));
        assert_eq!(observed == requested, id == 0);
    }
}
