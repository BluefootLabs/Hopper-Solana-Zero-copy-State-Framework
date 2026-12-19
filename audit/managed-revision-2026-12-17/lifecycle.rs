use mollusk_svm::{
    program::{keyed_account_for_system_program, loader_keys::LOADER_V3},
    result::InstructionResult,
    Mollusk,
};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_instruction_error::InstructionError;
use solana_pubkey::Pubkey;

const PROGRAM: Pubkey = Pubkey::from_str_const("9TRo8vkiNyEFLdtMo8QfCAExaXbBkw7nWssUPFFhKT1G");
const FUND: Pubkey = Pubkey::new_from_array([1; 32]);
const PAYEE: Pubkey = Pubkey::new_from_array([2; 32]);
const ADMIN: Pubkey = Pubkey::new_from_array([3; 32]);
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

#[test]
fn grant_lifecycle() {
    let mut svm = Mollusk::default();
    svm.sysvars_mut().rent.lamports_per_byte = 2575;
    let elf = std::fs::read(std::env::var("HOPPER_GRANT_SBF").unwrap()).unwrap();
    svm.add_program_with_loader_and_elf(&PROGRAM, &LOADER_V3, &elf);
    let word: &[u8] = &WORD_BYTES;
    let seeds = &[word, FUND.as_ref(), PAYEE.as_ref()];
    let (key, bump) = Pubkey::find_program_address(seeds, &PROGRAM);
    let wallet = || Account::empty(1_000_000_000, &SYSTEM);
    let mut init = vec![0, bump];
    init.extend_from_slice(&u64::MAX.to_le_bytes());
    init.extend_from_slice(&(u64::MAX - 2).to_le_bytes());
    let created = svm.process_instruction(
        &Instruction::new_with_bytes(
            PROGRAM,
            &init,
            vec![
                AccountMeta::new(ADMIN, true),
                AccountMeta::new_readonly(FUND, false),
                AccountMeta::new_readonly(PAYEE, false),
                AccountMeta::new(key, false),
                AccountMeta::new_readonly(SYSTEM, false),
            ],
        ),
        &[
            (ADMIN, wallet()),
            (FUND, wallet()),
            (PAYEE, wallet()),
            (key, Account::default()),
            keyed_account_for_system_program(),
        ],
    );
    assert_eq!(created.raw_result, Ok(()));
    let old = account(&created, key);
    let admin = account(&created, ADMIN);
    let rent = svm.rent().minimum_balance(89);
    assert_eq!(
        (old.owner, old.data.len(), old.lamports),
        (PROGRAM, 89, rent)
    );
    assert_eq!(&old.data[16..24], &2u64.to_le_bytes());
    assert_eq!(&old.data[24..56], FUND.as_ref());
    assert_eq!(&old.data[56..88], PAYEE.as_ref());
    let call = |row: &Account,
                address: Pubkey,
                data: &[u8],
                signer: Pubkey,
                signed: bool,
                writable: bool| {
        let mut metas = vec![];
        let mut accounts = vec![];
        if !matches!(data[0], 2 | 5) {
            metas.push(AccountMeta::new_readonly(signer, signed));
            accounts.push((signer, admin.clone()));
        }
        metas.push(AccountMeta {
            pubkey: address,
            is_signer: false,
            is_writable: writable,
        });
        accounts.push((address, row.clone()));
        let result = svm.process_instruction(
            &Instruction::new_with_bytes(PROGRAM, data, metas),
            &accounts,
        );
        if accounts.len() > 1 {
            assert_eq!(account(&result, signer), admin);
        }
        if !writable || result.raw_result.is_err() {
            assert_eq!(account(&result, address), *row);
        }
        result
    };
    let pass = |row: &Account, data: &[u8]| {
        let r = call(row, key, data, ADMIN, true, !matches!(data[0], 2 | 5));
        assert_eq!(r.raw_result, Ok(()), "step {}", data[0]);
        let after = account(&r, key);
        assert_eq!(
            (after.owner, after.data.len(), after.lamports),
            (PROGRAM, 89, rent)
        );
        assert_eq!(&after.data[24..88], &old.data[24..88]);
        (after, r.compute_units_consumed)
    };
    let (active, upgrade) = pass(&old, &[1, bump]);
    assert_eq!(&active.data[..16], &old.data[..16]);
    assert_eq!(&active.data[16..24], &ACTIVE_ID);
    assert_eq!(active.data[88], 0x42);
    let (_, read) = pass(&active, &[2, bump]);
    let mut update = vec![3, bump];
    update.extend_from_slice(&2u64.to_le_bytes());
    let (paid, record) = pass(&active, &update);
    assert_eq!(&paid.data[8..16], &u64::MAX.to_le_bytes());
    assert_eq!(&paid.data[16..], &active.data[16..]);
    let (settled, settle) = pass(&paid, &[4, bump]);
    assert_eq!(&settled.data[..8], &u64::MAX.to_le_bytes());
    assert_eq!(&settled.data[8..16], &[0; 8]);
    assert_eq!(&settled.data[16..24], &CLOSED_ID);
    assert_eq!(settled.data[88], 0x43);
    let (_, read_closed) = pass(&settled, &[5, bump]);
    let mut refused = 0;
    let mut reject = |row: &Account, address, ix: &[u8], signer, signed, writable| {
        let result = call(row, address, ix, signer, signed, writable);
        assert!(
            result.raw_result.is_err(),
            "unexpected success at step {}",
            ix[0]
        );
        refused += 1;
        result.raw_result.unwrap_err()
    };
    for (row, ix) in [
        (&old, &[1, bump][..]),
        (&active, &update[..]),
        (&paid, &[4, bump][..]),
    ] {
        reject(row, key, ix, ADMIN, false, true);
        reject(row, key, ix, PAYEE, true, true);
        reject(row, key, ix, ADMIN, true, false);
        let mut wrong = row.clone();
        wrong.owner = SYSTEM;
        assert_eq!(
            reject(&wrong, key, ix, ADMIN, true, true),
            InstructionError::IncorrectProgramId
        );
    }
    for (row, step) in [(&old, 1), (&active, 2), (&settled, 5)] {
        for offset in [24, 56, 88] {
            let mut bad = row.clone();
            bad.data[offset] ^= 1;
            reject(&bad, key, &[step, bump], ADMIN, true, step == 1);
        }
        reject(row, key, &[step, 0], ADMIN, true, step == 1);
        for len in [88, 90] {
            let mut bad = row.clone();
            bad.data.resize(len, 1);
            reject(&bad, key, &[step, bump], ADMIN, true, step == 1);
        }
    }
    for (row, step) in [(&active, 2), (&settled, 5)] {
        for bit in 0..64 {
            let mut bad = row.clone();
            bad.data[16 + bit / 8] ^= 1 << (bit % 8);
            reject(&bad, key, &[step, bump], ADMIN, false, false);
        }
    }
    for i in 8..16 {
        let mut bad = settled.clone();
        bad.data[i] = 1;
        reject(&bad, key, &[5, bump], ADMIN, false, false);
    }
    let mut inconsistent = old.clone();
    inconsistent.data[16] = 1;
    reject(&inconsistent, key, &[1, bump], ADMIN, true, true);
    reject(&active, key, &[1, bump], ADMIN, true, true);
    reject(&active, key, &[4, bump], ADMIN, true, true);
    reject(&settled, key, &[2, bump], ADMIN, false, false);
    reject(&settled, key, &[4, bump], ADMIN, true, true);
    reject(&paid, key, &update, ADMIN, true, true);
    let mut lower = 0;
    let mut on_curve = 0;
    for n in 1..=255 {
        if n == bump {
            continue;
        }
        let address = Pubkey::derive_address(seeds, Some(n), &PROGRAM);
        if Pubkey::create_program_address(&[word, FUND.as_ref(), PAYEE.as_ref(), &[n]], &PROGRAM)
            .is_ok()
        {
            assert!(n < bump);
            lower += 1;
        } else {
            on_curve += 1;
        }
        for (row, step) in [(&old, 1), (&active, 2), (&settled, 5)] {
            assert_eq!(
                reject(row, address, &[step, n], ADMIN, true, step == 1),
                InstructionError::InvalidSeeds
            );
        }
    }
    assert!(lower > 0 && on_curve > 0);
    println!(
        "grant result {}",
        serde_json::json!({
            "address":key.to_string(),"bump":bump,"accountBytes":old.data.len(),"minimumLamports":rent,
            "initCu":created.compute_units_consumed,"upgradeCu":upgrade,"readCu":read,"updateCu":record,
            "settleCu":settle,"readSettledCu":read_closed,"refusals":refused,
            "validLowerBumps":lower,"onCurve":on_curve
        })
    );
}
