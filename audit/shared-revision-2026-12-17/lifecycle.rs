use mollusk_svm::{
    program::{keyed_account_for_system_program, loader_keys::LOADER_V3},
    result::InstructionResult,
    Mollusk,
};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_instruction_error::InstructionError;
use solana_pubkey::Pubkey;

const PROGRAM: Pubkey = Pubkey::new_from_array([9; 32]);
const ADMIN: Pubkey = Pubkey::new_from_array([3; 32]);
const KEY: Pubkey = Pubkey::new_from_array([1; 32]);
const SYSTEM: Pubkey = Pubkey::new_from_array([0; 32]);

fn account(result: &InstructionResult, key: Pubkey) -> Account {
    result
        .resulting_accounts
        .iter()
        .find(|row| row.0 == key)
        .unwrap()
        .1
        .clone()
}
fn vm(path: &str) -> Mollusk {
    let mut svm = Mollusk::default();
    svm.sysvars_mut().rent.lamports_per_byte = 2575;
    let elf = std::fs::read(std::env::var(path).unwrap()).unwrap();
    svm.add_program_with_loader_and_elf(&PROGRAM, &LOADER_V3, &elf);
    svm
}

#[test]
fn shared_counter() {
    let before = vm("HOPPER_COUNTER_V1");
    let after = vm("HOPPER_COUNTER_V2");
    let wallet = || Account::empty(1_000_000_000, &SYSTEM);
    let word: &[u8] = &WORD_BYTES;
    let record_key = Pubkey::new_from_array(RECORD_KEY);
    let record_id: &[u8] = &TARGET_ID;
    assert_eq!(word.len(), 15);
    let (expected, _) = Pubkey::find_program_address(
        &[b"hopper:revision:1", &word[..7], &word[7..], &[2]],
        &PROGRAM,
    );
    assert_eq!(record_key, expected);
    let mut refusals = 0;
    let register = |admin, key, existing: Account, signer: bool| {
        after.process_instruction(
            &Instruction::new_with_bytes(
                PROGRAM,
                &[0],
                vec![
                    AccountMeta::new(admin, signer),
                    AccountMeta::new(key, false),
                    AccountMeta::new_readonly(SYSTEM, false),
                ],
            ),
            &[
                (admin, wallet()),
                (key, existing),
                keyed_account_for_system_program(),
            ],
        )
    };
    let registered = register(ADMIN, record_key, Account::default(), true);
    assert_eq!(registered.raw_result, Ok(()));
    let record = account(&registered, record_key);
    let rent = after.rent().minimum_balance(9);
    let shared_rent = after.rent().minimum_balance(8);
    assert_eq!(
        (&record.data[..], record.owner, record.lamports),
        (record_id, PROGRAM, shared_rent)
    );
    assert_eq!(
        account(&registered, ADMIN).lamports + record.lamports,
        wallet().lamports
    );
    for (admin, key, existing, signed) in [
        (ADMIN, record_key, record.clone(), true),
        (ADMIN, record_key, Account::default(), false),
        (KEY, record_key, Account::default(), true),
        (ADMIN, KEY, Account::default(), true),
    ] {
        let bad = register(admin, key, existing.clone(), signed);
        assert!(bad.raw_result.is_err());
        assert_eq!(account(&bad, key), existing);
        refusals += 1;
    }
    let seeds = &[word, KEY.as_ref()];
    let (key, bump) = Pubkey::find_program_address(seeds, &PROGRAM);
    let created = before.process_instruction(
        &Instruction::new_with_bytes(
            PROGRAM,
            &[0, bump],
            vec![
                AccountMeta::new(KEY, true),
                AccountMeta::new(key, false),
                AccountMeta::new_readonly(SYSTEM, false),
            ],
        ),
        &[
            (KEY, wallet()),
            (key, Account::default()),
            keyed_account_for_system_program(),
        ],
    );
    assert_eq!(created.raw_result, Ok(()));
    let original = account(&created, key);
    assert_eq!(original.data[0], bump);
    let old_increment = |row: Account| {
        before.process_instruction(
            &Instruction::new_with_bytes(
                PROGRAM,
                &[1],
                vec![
                    AccountMeta::new_readonly(KEY, true),
                    AccountMeta::new(key, false),
                ],
            ),
            &[(KEY, wallet()), (key, row)],
        )
    };
    let funded = old_increment(original.clone());
    assert_eq!(funded.raw_result, Ok(()));
    let old = account(&funded, key);
    assert_eq!(&old.data[1..], &1_u64.to_le_bytes());
    let run = |counter: &Account,
               address: Pubkey,
               auth: Pubkey,
               signed: bool,
               writable: bool,
               registry: &Account,
               location: Pubkey,
               ix: &[u8]| {
        let result = after.process_instruction(
            &Instruction::new_with_bytes(
                PROGRAM,
                ix,
                vec![
                    AccountMeta::new_readonly(auth, signed),
                    if writable {
                        AccountMeta::new(address, false)
                    } else {
                        AccountMeta::new_readonly(address, false)
                    },
                    AccountMeta::new_readonly(location, false),
                ],
            ),
            &[
                (auth, wallet()),
                (address, counter.clone()),
                (location, registry.clone()),
            ],
        );
        assert_eq!(account(&result, location), *registry);
        assert_eq!(account(&result, auth), wallet());
        if result.raw_result.is_err() || !writable {
            assert_eq!(account(&result, address), *counter);
        }
        result
    };
    let pass = |row: &Account, ix: &[u8]| {
        let result = run(row, key, KEY, true, ix[0] != 3, &record, record_key, ix);
        assert_eq!(result.raw_result, Ok(()), "step {}", ix[0]);
        let next = account(&result, key);
        assert_eq!(
            (next.owner, next.lamports, next.data.len()),
            (PROGRAM, rent, 9)
        );
        (next, result.compute_units_consumed)
    };
    let check = |value: u64| {
        let mut ix = vec![3];
        ix.extend_from_slice(&value.to_le_bytes());
        ix
    };
    let (new, upgrade) = pass(&old, &[2]);
    assert_eq!(new.data[0], bump ^ 0x81);
    assert_eq!(&new.data[1..], &(u64::MAX - 1).to_le_bytes());
    let (_, read) = pass(&new, &check(1));
    let (advanced, increment) = pass(&new, &[1]);
    assert_eq!(&advanced.data[1..], &(u64::MAX - 2).to_le_bytes());
    pass(&advanced, &check(2));
    let rollback = old_increment(new.clone());
    assert!(rollback.raw_result.is_err());
    assert_eq!(account(&rollback, key), new);
    refusals += 1;
    let mut reject =
        |row: &Account, address, auth, signed, writable, reg: &Account, location, ix: &[u8]| {
            let r = run(row, address, auth, signed, writable, reg, location, ix);
            let err = r.raw_result.unwrap_err();
            refusals += 1;
            err
        };
    for (row, ix) in [(&old, vec![2]), (&new, vec![1]), (&new, check(1))] {
        let write = ix[0] != 3;
        reject(row, key, KEY, false, write, &record, record_key, &ix);
        reject(row, key, ADMIN, true, write, &record, record_key, &ix);
        reject(row, key, KEY, true, write, &record, ADMIN, &ix);
        reject(row, ADMIN, KEY, true, write, &record, record_key, &ix);
        if write {
            reject(row, key, KEY, true, false, &record, record_key, &ix);
        }
        for bad_registry in [false, true] {
            let mut bad_row = row.clone();
            let mut bad_record = record.clone();
            if bad_registry {
                bad_record.owner = SYSTEM;
            } else {
                bad_row.owner = SYSTEM;
            }
            assert_eq!(
                reject(
                    &bad_row,
                    key,
                    KEY,
                    true,
                    write,
                    &bad_record,
                    record_key,
                    &ix
                ),
                InstructionError::IncorrectProgramId
            );
            for long in [false, true] {
                let mut bad_row = row.clone();
                let mut bad_record = record.clone();
                let bad = if bad_registry {
                    &mut bad_record
                } else {
                    &mut bad_row
                };
                if long {
                    bad.data.push(0);
                } else {
                    bad.data.pop();
                }
                reject(
                    &bad_row,
                    key,
                    KEY,
                    true,
                    write,
                    &bad_record,
                    record_key,
                    &ix,
                );
            }
        }
        for bit in 0..64 {
            let mut corrupt = record.clone();
            corrupt.data[bit / 8] ^= 1 << (bit % 8);
            assert_eq!(
                reject(row, key, KEY, true, write, &corrupt, record_key, &ix),
                InstructionError::InvalidAccountData
            );
        }
        for tag in 0..=255 {
            if tag == row.data[0] {
                continue;
            }
            let mut corrupt = row.clone();
            corrupt.data[0] = tag;
            assert_eq!(
                reject(&corrupt, key, KEY, true, write, &record, record_key, &ix),
                InstructionError::InvalidSeeds
            );
        }
    }
    let mut max = original;
    max.data[1..].copy_from_slice(&u64::MAX.to_le_bytes());
    let (full, _) = pass(&max, &[2]);
    pass(&full, &check(u64::MAX));
    assert_eq!(
        reject(&full, key, KEY, true, true, &record, record_key, &[1]),
        old_increment(max).raw_result.unwrap_err()
    );

    let mut valid = 0;
    let mut on_curve = 0;
    for n in 0..=255 {
        let address = Pubkey::derive_address(seeds, Some(n), &PROGRAM);
        let mut candidate = old.clone();
        candidate.data[0] = n;
        if Pubkey::create_program_address(&[word, KEY.as_ref(), &[n]], &PROGRAM).is_ok() {
            let upgraded = run(
                &candidate,
                address,
                KEY,
                true,
                true,
                &record,
                record_key,
                &[2],
            );
            assert_eq!(upgraded.raw_result, Ok(()));
            let updated = account(&upgraded, address);
            assert_eq!(updated.data[0], n ^ 0x81);
            assert_eq!(
                run(
                    &updated,
                    address,
                    KEY,
                    true,
                    false,
                    &record,
                    record_key,
                    &check(1)
                )
                .raw_result,
                Ok(())
            );
            valid += 1;
        } else {
            assert_eq!(
                reject(
                    &candidate,
                    address,
                    KEY,
                    true,
                    true,
                    &record,
                    record_key,
                    &[2]
                ),
                InstructionError::InvalidSeeds
            );
            candidate.data[0] ^= 0x81;
            assert_eq!(
                reject(
                    &candidate,
                    address,
                    KEY,
                    true,
                    false,
                    &record,
                    record_key,
                    &check(1)
                ),
                InstructionError::InvalidSeeds
            );
            on_curve += 1;
        }
    }
    let peer_rent = after.rent().minimum_balance(10);
    let count = shared_rent.div_ceil(peer_rent - rent);
    // A new program image declares a different body at the same version.
    // It must encounter the first writer's record at the original key.
    let conflict = vm("HOPPER_COUNTER_CONFLICT");
    for (state, data) in [(&old, vec![2]), (&new, vec![1]), (&new, check(1))] {
        let bad = conflict.process_instruction(
            &Instruction::new_with_bytes(
                PROGRAM,
                &data,
                vec![
                    AccountMeta::new_readonly(KEY, true),
                    if data[0] == 3 {
                        AccountMeta::new_readonly(key, false)
                    } else {
                        AccountMeta::new(key, false)
                    },
                    AccountMeta::new_readonly(record_key, false),
                ],
            ),
            &[
                (KEY, wallet()),
                (key, state.clone()),
                (record_key, record.clone()),
            ],
        );
        assert_eq!(bad.raw_result, Err(InstructionError::InvalidAccountData));
        assert_eq!(account(&bad, key), *state);
        assert_eq!(account(&bad, record_key), record);
    }

    // Count the shared PDA once across independently created accounts.
    let mut total = record.lamports;
    let mut addresses = std::collections::BTreeSet::new();
    for i in 1..=count + 1 {
        let mut identity = [7; 32];
        identity[..8].copy_from_slice(&i.to_le_bytes());
        let owner = Pubkey::new_from_array(identity);
        let (address, nonce) = Pubkey::find_program_address(&[word, owner.as_ref()], &PROGRAM);
        assert!(addresses.insert(address));
        let first = before.process_instruction(
            &Instruction::new_with_bytes(
                PROGRAM,
                &[0, nonce],
                vec![
                    AccountMeta::new(owner, true),
                    AccountMeta::new(address, false),
                    AccountMeta::new_readonly(SYSTEM, false),
                ],
            ),
            &[
                (owner, wallet()),
                (address, Account::default()),
                keyed_account_for_system_program(),
            ],
        );
        assert_eq!(first.raw_result, Ok(()));
        let row = account(&first, address);
        let up = run(&row, address, owner, true, true, &record, record_key, &[2]);
        assert_eq!(up.raw_result, Ok(()));
        let migrated = account(&up, address);
        assert_eq!(migrated.lamports, row.lamports);
        assert_eq!(migrated.data.len(), 9);
        let updated = run(
            &migrated,
            address,
            owner,
            true,
            true,
            &record,
            record_key,
            &[1],
        );
        assert_eq!(updated.raw_result, Ok(()));
        let advanced = account(&updated, address);
        assert_eq!(&advanced.data[1..], &(u64::MAX - 1).to_le_bytes());
        assert_eq!(advanced.lamports, migrated.lamports);
        total += advanced.lamports;
        assert_eq!(total.cmp(&(i * peer_rent)), count.cmp(&i));
    }
    let mut partial = Account::empty(shared_rent / 2, &SYSTEM);
    let mut prefund_costs = vec![];
    for balance in [shared_rent / 2, shared_rent + 10] {
        partial.lamports = balance;
        let result = register(ADMIN, record_key, partial.clone(), true);
        assert_eq!(result.raw_result, Ok(()));
        let registered = account(&result, record_key);
        assert_eq!(registered.data, record.data);
        assert_eq!(registered.lamports, shared_rent.max(balance));
        assert_eq!(
            account(&result, ADMIN).lamports + registered.lamports,
            wallet().lamports + balance
        );
        prefund_costs.push(result.compute_units_consumed);
    }
    println!(
        "counter result {}",
        serde_json::json!({
            "address":key.to_string(),"bump":bump,"record":record_key.to_string(),"instanceBytes":9,"recordBytes":8,
            "minimumLamports":rent,"sharedLamports":shared_rent,"peerMinimumLamports":peer_rent,"rentParityCount":count,
            "registerCu":registered.compute_units_consumed,"upgradeCu":upgrade,"readCu":read,"incrementCu":increment,
            "initV1Cu":created.compute_units_consumed,"incrementV1Cu":funded.compute_units_consumed,
            "sharedInstances":addresses.len(),"totalRent":total,"peerTotalRent":(count+1)*peer_rent,
        "prefundedCu":prefund_costs,"writerConflicts":3,"refusals":refusals,"validBumps":valid,"onCurve":on_curve
        })
    );
}
