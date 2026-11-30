//! Compare the actual VM call sequences for two balances under identical take instructions.
use super::{amount, Account, AccountMeta, Harness, Instruction, Pubkey};
use serde_json::{json, Value};

fn quantity_data(quantity: u64) -> Vec<u8> {
    [&[12u8][..], &quantity.to_le_bytes(), &[6u8]].concat()
}

#[test]
#[ignore = "requires HOPPER_ESCROW_SBF"]
fn observed_take_cpis_follow_funded_vault_balance() {
    let addresses: Value = serde_json::from_str(include_str!(
        "../../../../../audit/devnet-evidence-2026-09-30/escrow-round12/accounts.json"
    ))
    .unwrap();
    let deployment: Value = serde_json::from_str(include_str!(
        "../../../../../audit/devnet-evidence-2026-09-30/escrow-round12/deploy.json"
    ))
    .unwrap();
    let program = deployment["programId"].as_str().unwrap().parse().unwrap();
    let names = [
        "maker",
        "escrow_take",
        "authority_take",
        "vault_take",
        "mint_a",
        "mint_b",
        "maker_a",
        "maker_b",
        "taker",
        "taker_a",
        "taker_b",
        "token",
        "system",
        "outsider",
    ];
    let keys: Vec<Pubkey> = names
        .iter()
        .map(|name| addresses[name].as_str().unwrap().parse().unwrap())
        .collect();
    let h = Harness::with_keys(program, keys.clone());
    assert_eq!(h.accounts[2].0, keys[2], "expected canonical escrow PDA");
    let funded = h.make();
    let take = h.ix(1);
    // A trace with no refund cannot authorize dropping the refund write lock.
    // Change this one flag in the exactly funded instruction and run its binder.
    let mut readonly_refund = take.clone();
    let refund = readonly_refund
        .accounts
        .iter_mut()
        .find(|m| m.pubkey == keys[6])
        .unwrap();
    assert!(refund.is_writable && !refund.is_signer);
    refund.is_writable = false;
    let rejected = h.svm.process_instruction(&readonly_refund, &funded);
    assert_eq!(
        rejected.raw_result,
        Err(solana_instruction_error::InstructionError::Immutable)
    );
    assert!(rejected.inner_instructions.is_empty());
    assert_eq!(rejected.resulting_accounts, funded);
    let mut narrow = take.clone();
    assert_eq!(narrow.accounts[10].pubkey, keys[6]);
    narrow.accounts[10] = AccountMeta::new_readonly(program, false);
    let mut traces = Vec::new();
    for donation in [0u64, 37] {
        let before: Vec<(Pubkey, Account)> = if donation == 0 {
            funded.clone()
        } else {
            let ix = Instruction::new_with_bytes(
                keys[11],
                &quantity_data(donation),
                vec![
                    AccountMeta::new(keys[6], false),
                    AccountMeta::new_readonly(keys[4], false),
                    AccountMeta::new(keys[3], false),
                    AccountMeta::new_readonly(keys[0], true),
                ],
            );
            let funding = h.svm.process_instruction(&ix, &funded);
            assert_eq!(funding.raw_result, Ok(()));
            funding.resulting_accounts
        };
        assert_eq!(amount(&before[3].1), 1000 + donation);
        assert_eq!(amount(&before[6].1), 4000 - donation);

        let run = h.svm.process_instruction(&take, &before);
        assert_eq!(run.raw_result, Ok(()));
        let checked = h.svm.process_instruction(&narrow, &before);
        let narrow_keys = checked.message.as_ref().unwrap().account_keys();
        assert!(!narrow_keys.iter().any(|key| key == &keys[6]));
        let message_keys = run.message.as_ref().unwrap().account_keys();
        assert_eq!(message_keys.len(), narrow_keys.len() + 1);
        if donation == 0 {
            assert_eq!(checked.raw_result, Ok(()));
            assert_eq!(checked.resulting_accounts, run.resulting_accounts);
            assert_eq!(checked.inner_instructions.len(), 3);
        } else {
            // This is the specific on-chain ABI error emitted by the guard.
            #[allow(deprecated)]
            let missing = solana_instruction_error::InstructionError::NotEnoughAccountKeys;
            assert_eq!(checked.raw_result, Err(missing));
            assert!(checked.inner_instructions.is_empty());
            assert_eq!(checked.resulting_accounts, before);
        }
        let mut expected = vec![
            (vec![10, 5, 7, 8], quantity_data(2000)),
            (vec![3, 4, 9, 2], quantity_data(1000)),
        ];
        if donation != 0 {
            expected.push((vec![3, 4, 6, 2], quantity_data(donation)));
        }
        expected.push((vec![3, 0, 2], vec![9]));
        assert_eq!(run.inner_instructions.len(), expected.len());
        let mut calls = Vec::new();
        for (inner, (slots, expected_data)) in run.inner_instructions.iter().zip(expected) {
            let ix = &inner.instruction;
            let callee = message_keys[ix.program_id_index as usize];
            let accounts: Vec<_> = ix
                .accounts
                .iter()
                .map(|&slot| message_keys[slot as usize])
                .collect();
            assert_eq!(inner.stack_height, Some(2));
            assert_eq!(callee, keys[11]);
            assert_eq!(ix.data, expected_data);
            assert_eq!(accounts, slots.iter().map(|&i| keys[i]).collect::<Vec<_>>());
            calls.push(json!({"program":callee.to_string(), "stackHeight":inner.stack_height,
                "accounts":accounts.iter().map(ToString::to_string).collect::<Vec<_>>(), "data":ix.data}));
        }
        let post = &run.resulting_accounts;
        assert_eq!(amount(&post[6].1), 4000); // maker recovers the donation only
        assert_eq!(amount(&post[7].1), 2000);
        assert_eq!(amount(&post[9].1), 1000);
        assert_eq!(amount(&post[10].1), 3000);
        assert_eq!(post[3].1, Account::default());
        assert_eq!(post[1].1.lamports, 0);
        traces.push(
            json!({"donation":donation,"vaultBalanceBefore":amount(&before[3].1),
            "computeUnits":run.compute_units_consumed,"innerInstructions":calls}),
        );
    }
    let evidence = json!({"program":program.to_string(),"takeData":take.data,
        "outerAccounts":take.accounts.iter().map(|m|json!({"key":m.pubkey.to_string(),
            "signer":m.is_signer,"writable":m.is_writable})).collect::<Vec<_>>(),"executions":traces});
    println!("HOPPER_ESCROW_CPI_TRACE {evidence}");
}
