use mollusk_svm::{program::loader_keys::LOADER_V3, Mollusk};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;
use std::collections::BTreeMap;

#[test]
#[ignore = "set HOPPER_ONCE_ELF to the built sBPF program"]
fn out_of_order_replay_and_page_identity() {
    verify_page(false);
    verify_page(true);
}

fn verify_page(folded: bool) {
    let program = Pubkey::new_unique();
    let mut svm = Mollusk::default();
    let elf = std::fs::read(std::env::var_os("HOPPER_ONCE_ELF").unwrap()).unwrap();
    svm.add_program_with_loader_and_elf(&program, &LOADER_V3, &elf);
    let (system, sys) = mollusk_svm::program::keyed_account_for_system_program();
    let payer = Pubkey::new_unique();
    let book = Pubkey::new_unique();
    let signer = Pubkey::new_unique();
    let mut bank = BTreeMap::from([(system, sys), (payer, Account::new(50_000_000, 0, &system))]);
    let mut run = |data: Vec<u8>, metas: Vec<AccountMeta>, success: bool| {
        let inputs: Vec<_> = metas
            .iter()
            .map(|m| (m.pubkey, bank.get(&m.pubkey).cloned().unwrap_or_default()))
            .collect();
        let ix = Instruction::new_with_bytes(program, &data, metas);
        let result = svm.process_instruction(&ix, &inputs);
        assert_eq!(
            result.raw_result.is_ok(),
            success,
            "{:?}",
            result.raw_result
        );
        if success {
            bank.extend(result.resulting_accounts);
        } else {
            assert_eq!(inputs, result.resulting_accounts);
        }
    };
    let open = |lanes: u16| {
        [
            vec![if folded { 3 } else { 0 }],
            signer.to_bytes().to_vec(),
            lanes.to_le_bytes().to_vec(),
        ]
        .concat()
    };
    let book_metas = vec![
        AccountMeta::new(payer, true),
        AccountMeta::new(book, true),
        AccountMeta::new_readonly(system, false),
    ];
    run(open(3), book_metas.clone(), false);
    if folded {
        run(open(1), book_metas.clone(), false);
    }
    run(open(4), book_metas.clone(), true);
    run(open(1), book_metas, false);
    let page = Pubkey::find_program_address(
        &[b"once-page-v1", book.as_ref(), &0u64.to_le_bytes()],
        &program,
    )
    .0;
    let prepare = |key| {
        vec![
            AccountMeta::new(payer, true),
            AccountMeta::new_readonly(book, false),
            AccountMeta::new(key, false),
            AccountMeta::new_readonly(system, false),
        ]
    };
    let data = vec![1, 0, 0, 0, 0, 0, 0, 0, 0];
    run(data.clone(), prepare(Pubkey::new_unique()), false);
    run(data.clone(), prepare(page), true);
    let consume = |domain: Pubkey, nonce: u64| {
        [
            vec![2],
            domain.to_bytes().to_vec(),
            nonce.to_le_bytes().to_vec(),
        ]
        .concat()
    };
    let metas = |operator| {
        vec![
            AccountMeta::new_readonly(operator, true),
            AccountMeta::new(page, false),
        ]
    };
    run(consume(book, 1), metas(signer), false);
    run(consume(book, 0), metas(payer), false);
    run(consume(payer, 0), metas(signer), false);
    for i in 0..256u64 {
        let bit = i * 179 % 256;
        let nonce = if folded {
            (bit % 4) * 256 + bit
        } else {
            bit * 4
        };
        run(consume(book, nonce), metas(signer), true);
        run(consume(book, nonce), metas(signer), false);
    }
    run(data, prepare(page), false);
    let second = Pubkey::find_program_address(
        &[b"once-page-v1", book.as_ref(), &1u64.to_le_bytes()],
        &program,
    )
    .0;
    let open_second = [vec![1], 1u64.to_le_bytes().to_vec()].concat();
    run(open_second, prepare(second), true);
    assert_eq!(&bank[&page].data[89..], &[0xff; 32]);

    // If a later instruction fails, the earlier marker must roll back. The
    // same logical operation can then succeed in a new transaction.
    let fresh = Instruction::new_with_bytes(
        program,
        &consume(book, 1),
        vec![
            AccountMeta::new_readonly(signer, true),
            AccountMeta::new(second, false),
        ],
    );
    let inputs = vec![
        (payer, bank[&payer].clone()),
        (signer, Account::default()),
        (second, bank[&second].clone()),
    ];
    let failed = svm.process_transaction_instructions(
        &[fresh.clone(), fresh.clone()],
        &inputs,
        Some(&payer),
    );
    assert!(failed.raw_result.is_err());
    assert_eq!(failed.resulting_accounts, inputs);
    let retry = svm.process_transaction_instructions(&[fresh], &inputs, Some(&payer));
    assert_eq!(retry.raw_result, Ok(()));
    assert_eq!(
        retry.resulting_accounts[2].1.data[89],
        if folded { 2 } else { 1 }
    );
}
