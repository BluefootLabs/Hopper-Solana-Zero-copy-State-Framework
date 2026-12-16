//! End-to-end verification of the isolated ML-DSA-44 SBF fixture.
//! Requires OpenSSL 3.5+ to generate a fresh independent signing vector.

use mollusk_svm::{
    program::{keyed_account_for_system_program, loader_keys::LOADER_V3},
    Mollusk,
};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;
use std::{path::PathBuf, process::Command};

const PROGRAM: Pubkey = Pubkey::new_from_array([0x51; 32]);
const SYSTEM: Pubkey = Pubkey::new_from_array([0; 32]);
const RECIPIENT: Pubkey = Pubkey::new_from_array([0x52; 32]);
const PROOF: Pubkey = Pubkey::new_from_array([0x53; 32]);
const AMOUNT: u64 = 100_000;
const FUNDS: u64 = 10_000_000;

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("hopper-intent-{}-{id}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn openssl(&self, args: &[&str]) {
        // HOPPER_OPENSSL names another binary where the one on PATH is older.
        let binary = std::env::var("HOPPER_OPENSSL").unwrap_or_else(|_| "openssl".into());
        let output = Command::new(binary)
            .args(args)
            .current_dir(&self.0)
            .output()
            .expect("OpenSSL 3.5+");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn account(owner: &Pubkey, data: Vec<u8>) -> Account {
    let mut account = Account::new_with_data(FUNDS, vec![0; data.len()], owner);
    account.data = data;
    account
}

fn transcript(authority: &Pubkey, funds: &Pubkey, recipient: &Pubkey) -> Vec<u8> {
    let mut data = Vec::new();
    data.extend_from_slice(b"HOPPER-INTENT-V1");
    data.extend_from_slice(&[0x5a; 32]);
    data.extend_from_slice(PROGRAM.as_ref());
    data.extend_from_slice(authority.as_ref());
    data.extend_from_slice(SYSTEM.as_ref());
    data.extend_from_slice(&1u16.to_le_bytes()); // suite
    data.extend_from_slice(&1u64.to_le_bytes()); // epoch
    data.extend_from_slice(&0u64.to_le_bytes()); // nonce
    data.extend_from_slice(&0u64.to_le_bytes()); // first slot
    data.extend_from_slice(&u64::MAX.to_le_bytes()); // last slot
    data.extend_from_slice(&2u16.to_le_bytes());
    data.extend_from_slice(&12u32.to_le_bytes());
    data.extend_from_slice(funds.as_ref());
    data.push(3); // writable signer
    data.extend_from_slice(recipient.as_ref());
    data.push(1); // writable
    data.extend_from_slice(&2u32.to_le_bytes());
    data.extend_from_slice(&AMOUNT.to_le_bytes());
    data
}

fn policy(key: &[u8]) -> Vec<u8> {
    let mut data = b"HOPPOL01".to_vec();
    data.extend_from_slice(&1u16.to_le_bytes()); // suite
    data.extend_from_slice(&1u16.to_le_bytes()); // count
    data.extend_from_slice(&1u16.to_le_bytes()); // scheme
    data.extend_from_slice(&0u16.to_le_bytes());
    data.extend_from_slice(&2420u32.to_le_bytes());
    data.extend_from_slice(&2420u32.to_le_bytes());
    data.extend_from_slice(&1312u32.to_le_bytes());
    data.extend_from_slice(key);

    let mut state = b"HOPAUT01".to_vec();
    state.extend_from_slice(&1u64.to_le_bytes());
    state.extend_from_slice(&0u64.to_le_bytes());
    state.extend_from_slice(&(data.len() as u32).to_le_bytes());
    state.extend_from_slice(&0u32.to_le_bytes());
    state.extend_from_slice(&data);
    state
}

fn envelope(message: &[u8], signature: &[u8]) -> Vec<u8> {
    let mut data = b"HOPPRF01".to_vec();
    data.extend_from_slice(&(message.len() as u32).to_le_bytes());
    data.extend_from_slice(&1u16.to_le_bytes());
    data.extend_from_slice(&0u16.to_le_bytes());
    data.extend_from_slice(message);
    data.extend_from_slice(&(signature.len() as u32).to_le_bytes());
    data.extend_from_slice(signature);
    data
}

#[test]
#[ignore = "requires HOPPER_INTENT_MLDSA_SBF and OpenSSL 3.5+"]
fn mldsa_authorizes_exact_pda_transfer_and_rejects_replay() {
    let path = std::env::var("HOPPER_INTENT_MLDSA_SBF").unwrap();
    let elf = std::fs::read(path).unwrap();
    let mut svm = Mollusk::default();
    svm.add_program_with_loader_and_elf(&PROGRAM, &LOADER_V3, &elf);
    // Raw ML-DSA verification has its own compute cost. Qualify the
    // complete authorization path against the transaction ceiling.
    let mut budget = *svm.compute_budget();
    budget.compute_unit_limit = 1_400_000;
    svm.set_compute_budget(budget);

    let (authority, _) = Pubkey::find_program_address(&[b"authority"], &PROGRAM);
    let (funds, _) = Pubkey::find_program_address(&[b"funds"], &PROGRAM);
    let message = transcript(&authority, &funds, &RECIPIENT);

    let scratch = Scratch::new();
    scratch.openssl(&["genpkey", "-algorithm", "ML-DSA-44", "-out", "key.pem"]);
    scratch.openssl(&[
        "pkey", "-in", "key.pem", "-pubout", "-outform", "DER", "-out", "key.der",
    ]);
    std::fs::write(scratch.0.join("message"), &message).unwrap();
    scratch.openssl(&[
        "pkeyutl", "-sign", "-rawin", "-inkey", "key.pem", "-in", "message", "-out", "sig",
    ]);
    scratch.openssl(&[
        "pkeyutl", "-verify", "-rawin", "-pubin", "-keyform", "DER", "-inkey", "key.der", "-in",
        "message", "-sigfile", "sig",
    ]);
    let der = std::fs::read(scratch.0.join("key.der")).unwrap();
    // SubjectPublicKeyInfo, id-ml-dsa-44, absent parameters.
    let prefix = [
        0x30, 0x82, 0x05, 0x32, 0x30, 0x0b, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04,
        0x03, 0x11, 0x03, 0x82, 0x05, 0x21, 0x00,
    ];
    let key = der.strip_prefix(&prefix).unwrap();
    assert_eq!(key.len(), 1312);
    let signature = std::fs::read(scratch.0.join("sig")).unwrap();
    assert_eq!(signature.len(), 2420);

    let initial = vec![
        (authority, account(&PROGRAM, policy(key))),
        (PROOF, account(&PROGRAM, envelope(&message, &signature))),
        (funds, Account::empty(FUNDS, &SYSTEM)),
        (RECIPIENT, Account::empty(FUNDS, &SYSTEM)),
        keyed_account_for_system_program(),
    ];
    let mut data = Vec::new();
    for word in [0, 0, u64::MAX, AMOUNT] {
        data.extend_from_slice(&word.to_le_bytes());
    }
    let ix = Instruction::new_with_bytes(
        PROGRAM,
        &data,
        vec![
            AccountMeta::new(authority, false),
            AccountMeta::new_readonly(PROOF, false),
            AccountMeta::new(funds, false),
            AccountMeta::new(RECIPIENT, false),
            AccountMeta::new_readonly(SYSTEM, false),
        ],
    );

    let result = svm.process_instruction(&ix, &initial);
    assert_eq!(result.raw_result, Ok(()));
    let mut expected = initial.clone();
    expected[0].1.data[16..24].copy_from_slice(&1u64.to_le_bytes());
    expected[2].1.lamports -= AMOUNT;
    expected[3].1.lamports += AMOUNT;
    assert_eq!(result.resulting_accounts, expected);
    println!(
        "ML-DSA-44 authorized transfer: {} CU, {} ELF bytes",
        result.compute_units_consumed,
        elf.len()
    );

    let replay = svm.process_instruction(&ix, &expected);
    assert!(replay.raw_result.is_err());
    assert_eq!(replay.resulting_accounts, expected);

    let mut substituted = ix.clone();
    substituted.data[24] ^= 1;
    let refused = svm.process_instruction(&substituted, &initial);
    assert!(refused.raw_result.is_err());
    assert_eq!(refused.resulting_accounts, initial);

    let mut forged = initial.clone();
    *forged[1].1.data.last_mut().unwrap() ^= 1;
    let refused = svm.process_instruction(&ix, &forged);
    assert!(refused.raw_result.is_err());
    assert_eq!(refused.resulting_accounts, forged);

    let mut substituted_key = initial.clone();
    *substituted_key[0].1.data.last_mut().unwrap() ^= 1;
    let refused = svm.process_instruction(&ix, &substituted_key);
    assert!(refused.raw_result.is_err());
    assert_eq!(refused.resulting_accounts, substituted_key);

    let mut substituted_recipient = initial.clone();
    let mut redirected = ix.clone();
    let other = Pubkey::new_from_array([0x54; 32]);
    redirected.accounts[3] = AccountMeta::new(other, false);
    substituted_recipient[3].0 = other;
    let refused = svm.process_instruction(&redirected, &substituted_recipient);
    assert!(refused.raw_result.is_err());
    assert_eq!(refused.resulting_accounts, substituted_recipient);
}
