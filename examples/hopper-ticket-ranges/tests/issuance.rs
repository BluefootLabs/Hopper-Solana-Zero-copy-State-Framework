use hopper_topology::locks::{conflicting_accounts, ParsedAccount};
use mollusk_svm::{program::loader_keys::LOADER_V3, Mollusk};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_message::Message;
use solana_pubkey::Pubkey;
use std::collections::{BTreeMap, BTreeSet};

type Bank = BTreeMap<Pubkey, Account>;

fn open(program: Pubkey, payer: Pubkey, root: Pubkey, cap: u64) -> Instruction {
    let mut data = vec![0];
    data.extend(cap.to_le_bytes());
    Instruction::new_with_bytes(
        program,
        &data,
        vec![
            AccountMeta::new(payer, true),
            AccountMeta::new(root, true),
            AccountMeta::new_readonly(solana_system_interface::program::ID, false),
        ],
    )
}

fn split(
    program: Pubkey,
    payer: Pubkey,
    parent: Pubkey,
    child: Pubkey,
    end: u64,
    count: u64,
    delegate: Pubkey,
) -> Instruction {
    let mut data = vec![1];
    data.extend(end.to_le_bytes());
    data.extend(count.to_le_bytes());
    data.extend(delegate.to_bytes());
    Instruction::new_with_bytes(
        program,
        &data,
        vec![
            AccountMeta::new(payer, true),
            AccountMeta::new(parent, false),
            AccountMeta::new(child, true),
            AccountMeta::new_readonly(solana_system_interface::program::ID, false),
        ],
    )
}

fn issue(
    program: Pubkey,
    signer: Pubkey,
    range: Pubkey,
    namespace: Pubkey,
    next: u64,
    count: u64,
) -> Instruction {
    let mut data = vec![2];
    data.extend(namespace.to_bytes());
    data.extend(next.to_le_bytes());
    data.extend(count.to_le_bytes());
    Instruction::new_with_bytes(
        program,
        &data,
        vec![
            AccountMeta::new_readonly(signer, true),
            AccountMeta::new(range, false),
        ],
    )
}

fn refill(
    program: Pubkey,
    authorities: [Pubkey; 2],
    accounts: [Pubkey; 2],
    end: u64,
    empty: u64,
    count: u64,
) -> Instruction {
    let mut data = vec![3];
    data.extend(end.to_le_bytes());
    data.extend(empty.to_le_bytes());
    data.extend(count.to_le_bytes());
    Instruction::new_with_bytes(
        program,
        &data,
        vec![
            AccountMeta::new_readonly(authorities[0], true),
            AccountMeta::new_readonly(authorities[1], true),
            AccountMeta::new(accounts[0], false),
            AccountMeta::new(accounts[1], false),
        ],
    )
}

fn run(svm: &Mollusk, bank: &mut Bank, ix: &Instruction, success: bool) -> (Vec<u8>, u64) {
    // Supply exactly the declared accounts, even though the test bank also holds the root.
    let mut supplied = BTreeSet::new();
    let accounts: Vec<_> = ix
        .accounts
        .iter()
        .filter(|meta| supplied.insert(meta.pubkey))
        .map(|meta| {
            (
                meta.pubkey,
                bank.get(&meta.pubkey).cloned().unwrap_or_default(),
            )
        })
        .collect();
    let result = svm.process_instruction(ix, &accounts);
    assert_eq!(
        result.raw_result.is_ok(),
        success,
        "tag {}: {:?}",
        ix.data[0],
        result.raw_result
    );
    if success {
        bank.extend(result.resulting_accounts);
    } else {
        assert_eq!(result.resulting_accounts, accounts);
    }
    (result.return_data, result.compute_units_consumed)
}

fn resolved(message: &Message) -> Vec<ParsedAccount> {
    // All keys in these issue messages are fresh test keys.
    let reserved = None::<&std::collections::HashSet<Pubkey>>;
    message
        .account_keys
        .iter()
        .enumerate()
        .map(|(index, key)| ParsedAccount {
            pubkey: *key,
            signer: message.is_signer(index),
            writable: message.is_maybe_writable_with_reserved_addresses(index, reserved),
        })
        .collect()
}

fn conflict_pairs(messages: &[Message]) -> usize {
    let footprints: Vec<_> = messages.iter().map(resolved).collect();
    footprints
        .iter()
        .enumerate()
        .map(|(i, m)| {
            footprints[..i]
                .iter()
                .filter(|previous| !conflicting_accounts(previous, m).unwrap().is_empty())
                .count()
        })
        .sum()
}

fn load_program() -> (Mollusk, Pubkey) {
    let mut svm = Mollusk::default();
    let program = Pubkey::new_unique();
    let elf = std::env::var_os("HOPPER_TICKET_ELF").expect("set HOPPER_TICKET_ELF");
    svm.add_program_with_loader_and_elf(&program, &LOADER_V3, &std::fs::read(elf).unwrap());
    (svm, program)
}

#[test]
#[ignore = "requires the compiled sBPF ELF; see the example README"]
fn capped_serials_without_the_root() {
    let (svm, program) = load_program();
    let (system, system_account) = mollusk_svm::program::keyed_account_for_system_program();
    let owner = Pubkey::new_unique();
    let root = Pubkey::new_unique();
    let mut bank = Bank::from([(system, system_account)]);
    let wallet = Account::new(1_000_000_000, 0, &system);
    bank.insert(owner, wallet.clone());
    let mut lanes = Vec::new();
    for _ in 0..8 {
        let delegate = Pubkey::new_unique();
        bank.insert(delegate, wallet.clone());
        lanes.push((Pubkey::new_unique(), delegate));
    }

    let cap = 64;
    let create = open(program, owner, root, cap);
    let (_, open_cu) = run(&svm, &mut bank, &create, true);
    run(&svm, &mut bank, &create, false);
    let mut central_bank = bank.clone();
    let (first, first_delegate) = lanes[0];
    let give = split(program, owner, root, first, cap, cap, first_delegate);
    let (_, split_cu) = run(&svm, &mut bank, &give, true);
    run(
        &svm,
        &mut bank,
        &issue(program, owner, root, root, 0, 1),
        false,
    );
    for i in (1..8).rev() {
        let (child, delegate) = lanes[i];
        let end = ((i + 1) * 8) as u64;
        let ix = split(program, first_delegate, first, child, end, 8, delegate);
        run(&svm, &mut bank, &ix, true);
        run(&svm, &mut bank, &ix, false);
    }
    let instructions: Vec<_> = lanes
        .iter()
        .enumerate()
        .map(|(i, &(range, signer))| issue(program, signer, range, root, (i * 8) as u64, 8))
        .collect();
    let messages: Vec<_> = instructions
        .iter()
        .zip(&lanes)
        .map(|(ix, &(_, payer))| Message::new(std::slice::from_ref(ix), Some(&payer)))
        .collect();
    assert!(messages.iter().all(|m| !m.account_keys.contains(&root)));
    assert_eq!(conflict_pairs(&messages), 0);
    let sponsored: Vec<_> = instructions
        .iter()
        .map(|ix| Message::new(std::slice::from_ref(ix), Some(&owner)))
        .collect();
    assert_eq!(conflict_pairs(&sponsored), 28);
    // The same program issues the same serials sequentially from an unsplit root.
    let mut central_receipts = Vec::new();
    let central: Vec<_> = lanes
        .iter()
        .enumerate()
        .map(|(i, &(_, payer))| {
            let ix = issue(program, owner, root, root, (i * 8) as u64, 8);
            central_receipts.push(run(&svm, &mut central_bank, &ix, true).0);
            Message::new(&[ix], Some(&payer))
        })
        .collect();
    assert_eq!(conflict_pairs(&central), 28);

    // Compose real System Program payments with the same issue instructions.
    // Each ticket transaction has a separate buyer paying its transaction fee.
    for shared_till in [false, true] {
        let mut sales = bank.clone();
        let mut messages = Vec::new();
        for (i, ix) in instructions.iter().enumerate() {
            let buyer = Pubkey::new_unique();
            let till = if shared_till {
                owner
            } else {
                Pubkey::new_unique()
            };
            sales.insert(buyer, wallet.clone());
            let old_balance = sales.entry(till).or_insert_with(|| wallet.clone()).lamports;
            let payment = solana_system_interface::instruction::transfer(&buyer, &till, 100);
            let purchase = [payment, ix.clone()];
            let message = Message::new(&purchase, Some(&buyer));
            assert!(!message.account_keys.contains(&root));
            messages.push(message);
            let (range, delegate) = lanes[i];
            let inputs: Vec<_> = [buyer, till, range, delegate]
                .into_iter()
                .map(|k| (k, sales[&k].clone()))
                .collect();
            let result = svm.process_transaction_instructions(&purchase, &inputs, Some(&buyer));
            assert_eq!(result.raw_result, Ok(()));
            assert_eq!(result.return_data, central_receipts[i]);
            sales.extend(result.resulting_accounts);
            assert_eq!(sales[&till].lamports, old_balance + 100);
            let after: Vec<_> = inputs.iter().map(|(k, _)| (*k, sales[k].clone())).collect();
            let retry = svm.process_transaction_instructions(&purchase, &after, Some(&buyer));
            assert!(retry.raw_result.is_err());
            assert_eq!(
                retry.resulting_accounts, after,
                "payment rolled back on stale allocation"
            );
        }
        assert_eq!(conflict_pairs(&messages), if shared_till { 28 } else { 0 });
    }

    for ix in [
        issue(program, owner, first, root, 0, 1),
        issue(program, first_delegate, first, first, 0, 1),
        issue(program, first_delegate, first, root, 0, 0),
        issue(program, first_delegate, first, root, 0, 9),
        issue(program, lanes[7].1, lanes[7].0, root, 56, u64::MAX),
        split(
            program,
            first_delegate,
            first,
            Pubkey::new_unique(),
            8,
            9,
            owner,
        ),
        split(program, first_delegate, first, lanes[1].0, 8, 1, owner),
    ] {
        run(&svm, &mut bank, &ix, false);
    }

    let mut reverse_bank = bank.clone();
    let mut issued = Vec::new();
    for (i, ix) in instructions.iter().enumerate() {
        let before = bank[&lanes[i].0].data.clone();
        let (receipt, cu) = run(&svm, &mut bank, ix, true);
        assert_eq!(receipt, central_receipts[i]);
        assert_eq!(receipt.len(), 48);
        assert_eq!(&receipt[..32], root.as_ref());
        let start = u64::from_le_bytes(receipt[32..40].try_into().unwrap());
        let end = u64::from_le_bytes(receipt[40..].try_into().unwrap());
        assert_eq!((start, end), ((8 * i) as u64, (8 * i + 8) as u64));
        issued.extend(start..end);
        let mut expected = before;
        // Hopper's 16-byte header, namespace, authority, next, end.
        expected[80..88].copy_from_slice(&end.to_le_bytes());
        assert_eq!(bank[&lanes[i].0].data, expected);
        run(&svm, &mut bank, ix, false);
        if i == 0 {
            println!("open {open_cu} CU, first split {split_cu} CU, issue {cu} CU");
        }
    }
    assert_eq!(issued, (0..cap).collect::<Vec<_>>());
    for ix in instructions.iter().rev() {
        run(&svm, &mut reverse_bank, ix, true);
    }
    assert_eq!(bank, reverse_bank);
}

#[test]
#[ignore = "requires the compiled sBPF ELF; see the example README"]
fn all_small_partitions_conserve_every_serial() {
    const CAP: u64 = 3;
    let (svm, program) = load_program();
    let (system, system_account) = mollusk_svm::program::keyed_account_for_system_program();
    let owner = Pubkey::new_unique();
    let keys = [
        Pubkey::new_unique(),
        Pubkey::new_unique(),
        Pubkey::new_unique(),
    ];
    let root = keys[0];
    let mut bank = Bank::from([
        (system, system_account),
        (owner, Account::new(1_000_000_000, 0, &system)),
    ]);
    run(&svm, &mut bank, &open(program, owner, root, CAP), true);
    let mut pending = vec![(bank, 1usize, 0u8)];
    let mut visited = BTreeSet::new();
    let mut transitions = 0;
    while let Some((bank, live, issued)) = pending.pop() {
        let mut covered = issued;
        let mut spans = Vec::new();
        for key in &keys[..live] {
            let data = &bank[key].data;
            assert_eq!(&data[16..48], root.as_ref());
            assert_eq!(&data[48..80], owner.as_ref());
            let next = u64::from_le_bytes(data[80..88].try_into().unwrap());
            let end = u64::from_le_bytes(data[88..96].try_into().unwrap());
            assert!(next <= end && end <= CAP);
            for serial in next..end {
                let bit = 1 << serial;
                assert_eq!(covered & bit, 0, "duplicate live or issued serial");
                covered |= bit;
            }
            spans.push((next, end));
        }
        assert_eq!(covered, (1 << CAP) - 1, "a serial disappeared");
        if !visited.insert((spans.clone(), issued)) {
            continue;
        }
        for (i, &(next, end)) in spans.iter().enumerate() {
            for count in 1..=end - next {
                let mut successor = bank.clone();
                let ix = issue(program, owner, keys[i], root, next, count);
                let (receipt, _) = run(&svm, &mut successor, &ix, true);
                assert_eq!(&receipt[..32], root.as_ref());
                assert_eq!(&receipt[32..40], &next.to_le_bytes());
                assert_eq!(&receipt[40..], &(next + count).to_le_bytes());
                let mask = (((1u8 << count) - 1) << next) | issued;
                pending.push((successor, live, mask));
                transitions += 1;
                for (j, &(receiver_next, receiver_end)) in spans.iter().enumerate() {
                    if receiver_next == receiver_end {
                        let mut successor = bank.clone();
                        let ix = refill(
                            program,
                            [owner, owner],
                            [keys[i], keys[j]],
                            end,
                            receiver_end,
                            count,
                        );
                        run(&svm, &mut successor, &ix, true);
                        pending.push((successor, live, issued));
                        transitions += 1;
                    }
                }
                if live < keys.len() {
                    let mut successor = bank.clone();
                    let ix = split(program, owner, keys[i], keys[live], end, count, owner);
                    run(&svm, &mut successor, &ix, true);
                    pending.push((successor, live + 1, issued));
                    transitions += 1;
                }
            }
        }
    }
    println!(
        "{} reachable interval states, {transitions} successful sBPF transitions",
        visited.len()
    );
}

#[test]
#[ignore = "requires the compiled sBPF ELF; see the example README"]
fn refill_checks_namespace_bounds_and_witnesses() {
    let (svm, program) = load_program();
    let (system, sys) = mollusk_svm::program::keyed_account_for_system_program();
    let owner = Pubkey::new_unique();
    let receiver = Pubkey::new_unique();
    let other = Pubkey::new_unique();
    let donor = Pubkey::new_unique();
    let signers = [owner, owner];
    let mut bank = Bank::from([
        (system, sys),
        (owner, Account::new(1_000_000_000, 0, &system)),
    ]);
    for root in [donor, other] {
        run(&svm, &mut bank, &open(program, owner, root, 3), true);
    }
    run(
        &svm,
        &mut bank,
        &issue(program, owner, other, other, 0, 3),
        true,
    );
    run(
        &svm,
        &mut bank,
        &split(program, owner, donor, receiver, 3, 1, owner),
        true,
    );
    run(
        &svm,
        &mut bank,
        &issue(program, owner, receiver, donor, 2, 1),
        true,
    );
    let pair = [donor, receiver];
    for ix in [
        refill(program, signers, [donor, other], 2, 3, 1),
        refill(program, signers, pair, 3, 3, 1),
        refill(program, signers, pair, 2, 2, 1),
        refill(program, signers, pair, 2, 3, 0),
        refill(program, signers, pair, 2, 3, 3),
    ] {
        run(&svm, &mut bank, &ix, false);
    }
    run(
        &svm,
        &mut bank,
        &refill(program, signers, pair, 2, 3, 1),
        true,
    );
    let (receipt, _) = run(
        &svm,
        &mut bank,
        &issue(program, owner, receiver, donor, 1, 1),
        true,
    );
    assert_eq!(&receipt[32..40], &1u64.to_le_bytes());
}
