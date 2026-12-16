//! A signed intent under an Ed25519 key, with the proof borrowed from the
//! transaction's Ed25519 instruction.
//!
//! This verifier's Mollusk is built without precompiles, so the signature
//! is made and checked here with OpenSSL, and the program is held to
//! everything else: which bytes the precompile carried, what they
//! authorize, and the replay counter. The Instructions sysvar is the one
//! a transaction of the Ed25519 instruction and the program's call would
//! have. A System transfer of nothing stands where the precompile would
//! run, so the runtime marks the program's call as the second instruction.

use mollusk_svm::{
    program::{keyed_account_for_system_program, loader_keys::LOADER_V3},
    Mollusk,
};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;
use std::{path::PathBuf, process::Command};

const PROGRAM: Pubkey = Pubkey::new_from_array([0x61; 32]);
const SYSTEM: Pubkey = Pubkey::new_from_array([0; 32]);
const AUTHORITY: Pubkey = Pubkey::new_from_array([0x62; 32]);
const RECIPIENT: Pubkey = Pubkey::new_from_array([0x63; 32]);
const PAYER: Pubkey = Pubkey::new_from_array([0x67; 32]);
const AMOUNT: u64 = 100_000;
const FUNDS: u64 = 10_000_000;

fn instructions_sysvar() -> Pubkey {
    "Sysvar1nstructions1111111111111111111111111"
        .parse()
        .unwrap()
}

fn sysvar_owner() -> Pubkey {
    "Sysvar1111111111111111111111111111111111111"
        .parse()
        .unwrap()
}

fn ed25519_program() -> Pubkey {
    "Ed25519SigVerify111111111111111111111111111"
        .parse()
        .unwrap()
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("hopper-intent-ed-{}-{id}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn openssl(&self, args: &[&str]) {
        let binary = std::env::var("HOPPER_OPENSSL").unwrap_or_else(|_| "openssl".into());
        let output = Command::new(binary)
            .args(args)
            .current_dir(&self.0)
            .output()
            .expect("OpenSSL 3");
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

/// The message the key signs: nonce 0 of key epoch 1, any slot.
fn transcript(authority: &Pubkey, funds: &Pubkey, recipient: &Pubkey, amount: u64) -> Vec<u8> {
    let mut data = Vec::new();
    data.extend_from_slice(b"HOPPER-INTENT-V1");
    data.extend_from_slice(&[0x5a; 32]);
    data.extend_from_slice(PROGRAM.as_ref());
    data.extend_from_slice(authority.as_ref());
    data.extend_from_slice(SYSTEM.as_ref());
    data.extend_from_slice(&2u16.to_le_bytes()); // suite
    data.extend_from_slice(&1u64.to_le_bytes()); // key epoch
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
    data.extend_from_slice(&amount.to_le_bytes());
    data
}

fn authority_state(key: &[u8]) -> Vec<u8> {
    let mut policy = b"HOPPOL01".to_vec();
    policy.extend_from_slice(&2u16.to_le_bytes()); // suite
    policy.extend_from_slice(&1u16.to_le_bytes()); // one signature
    policy.extend_from_slice(&2u16.to_le_bytes()); // scheme
    policy.extend_from_slice(&0u16.to_le_bytes());
    policy.extend_from_slice(&64u32.to_le_bytes());
    policy.extend_from_slice(&64u32.to_le_bytes());
    policy.extend_from_slice(&32u32.to_le_bytes());
    policy.extend_from_slice(key);

    let mut state = b"HOPAUT01".to_vec();
    state.extend_from_slice(&1u64.to_le_bytes()); // key epoch
    state.extend_from_slice(&0u64.to_le_bytes()); // next nonce
    state.extend_from_slice(&(policy.len() as u32).to_le_bytes());
    state.extend_from_slice(&0u32.to_le_bytes());
    state.extend_from_slice(&policy);
    state
}

/// One signature, with everything stored in the instruction itself.
fn ed25519_data(key: &[u8], message: &[u8], signature: &[u8]) -> Vec<u8> {
    let mut data = vec![1u8, 0];
    for word in [
        16u16,
        u16::MAX,
        80,
        u16::MAX,
        112,
        message.len() as u16,
        u16::MAX,
    ] {
        data.extend_from_slice(&word.to_le_bytes());
    }
    data.extend_from_slice(signature);
    data.extend_from_slice(key);
    data.extend_from_slice(message);
    data
}

/// The Instructions sysvar of a transaction of two instructions: the
/// Ed25519 one, then the program's.
fn sysvar_data(ed25519: &[u8], ix: &Instruction) -> Vec<u8> {
    let first = Instruction::new_with_bytes(ed25519_program(), ed25519, vec![]);
    let message = solana_message::Message::new(&[first, ix.clone()], None);
    let sanitized = solana_message::SanitizedMessage::Legacy(solana_message::LegacyMessage::new(
        message,
        &std::collections::HashSet::new(),
    ));
    mollusk_svm::instructions_sysvar::keyed_account(&sanitized)
        .1
        .data
}

/// What runs where the precompile would: the payer sends itself nothing.
fn placeholder() -> Instruction {
    let mut data = 2u32.to_le_bytes().to_vec();
    data.extend_from_slice(&0u64.to_le_bytes());
    Instruction::new_with_bytes(
        SYSTEM,
        &data,
        vec![
            AccountMeta::new(PAYER, true),
            AccountMeta::new(PAYER, false),
        ],
    )
}

fn call(funds: &Pubkey, recipient: &Pubkey, amount: u64, bump: u8, sysvar: &Pubkey) -> Instruction {
    let mut data = Vec::new();
    for word in [0, u64::MAX, amount] {
        data.extend_from_slice(&word.to_le_bytes());
    }
    data.push(bump);
    data.push(0); // the Ed25519 instruction is the transaction's first
    Instruction::new_with_bytes(
        PROGRAM,
        &data,
        vec![
            AccountMeta::new(AUTHORITY, false),
            AccountMeta::new(*funds, false),
            AccountMeta::new(*recipient, false),
            AccountMeta::new_readonly(SYSTEM, false),
            AccountMeta::new_readonly(*sysvar, false),
        ],
    )
}

#[test]
#[ignore = "requires HOPPER_INTENT_ED25519_SBF and OpenSSL 3"]
fn ed25519_intent_moves_funds_once_and_only_as_signed() {
    let path = std::env::var("HOPPER_INTENT_ED25519_SBF").unwrap();
    let elf = std::fs::read(path).unwrap();
    let mut svm = Mollusk::default();
    svm.add_program_with_loader_and_elf(&PROGRAM, &LOADER_V3, &elf);

    let (funds, bump) = Pubkey::find_program_address(&[b"funds", AUTHORITY.as_ref()], &PROGRAM);
    let message = transcript(&AUTHORITY, &funds, &RECIPIENT, AMOUNT);

    let scratch = Scratch::new();
    scratch.openssl(&["genpkey", "-algorithm", "ED25519", "-out", "key.pem"]);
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
    // SubjectPublicKeyInfo, id-Ed25519.
    let prefix = [
        0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
    ];
    let key = der.strip_prefix(&prefix).unwrap();
    assert_eq!(key.len(), 32);
    let signature = std::fs::read(scratch.0.join("sig")).unwrap();
    assert_eq!(signature.len(), 64);

    let sysvar = instructions_sysvar();
    let ix = call(&funds, &RECIPIENT, AMOUNT, bump, &sysvar);
    let ed25519 = ed25519_data(key, &message, &signature);
    let initial = vec![
        (AUTHORITY, account(&PROGRAM, authority_state(key))),
        (funds, Account::empty(FUNDS, &SYSTEM)),
        (RECIPIENT, Account::empty(FUNDS, &SYSTEM)),
        keyed_account_for_system_program(),
        (sysvar, account(&sysvar_owner(), sysvar_data(&ed25519, &ix))),
        (PAYER, Account::empty(FUNDS, &SYSTEM)),
    ];

    // The placeholder's own cost comes off every figure below.
    let alone = svm.process_transaction_instructions(&[placeholder()], &initial, Some(&PAYER));
    assert!(alone.program_result.is_ok());
    let placeholder_units = alone.compute_units_consumed;

    // The runtime writes the running instruction's index into the sysvar,
    // so the accounts are compared without it.
    let settled = |accounts: &[(Pubkey, Account)]| -> Vec<(Pubkey, Account)> {
        accounts
            .iter()
            .filter(|(key, _)| key != &sysvar)
            .cloned()
            .collect()
    };

    let result =
        svm.process_transaction_instructions(&[placeholder(), ix.clone()], &initial, Some(&PAYER));
    assert!(result.program_result.is_ok(), "{:?}", result.program_result);
    let mut expected = initial.clone();
    expected[0].1.data[16..24].copy_from_slice(&1u64.to_le_bytes());
    expected[1].1.lamports -= AMOUNT;
    expected[2].1.lamports += AMOUNT;
    assert_eq!(settled(&result.resulting_accounts), settled(&expected));
    println!(
        "Ed25519 signed transfer: {} CU, {} ELF bytes",
        result.compute_units_consumed - placeholder_units,
        elf.len()
    );

    // Every refusal leaves the accounts as they were.
    let refused = |label: &str, ix: &Instruction, accounts: &[(Pubkey, Account)]| {
        let result = svm.process_transaction_instructions(
            &[placeholder(), ix.clone()],
            accounts,
            Some(&PAYER),
        );
        assert!(!result.program_result.is_ok(), "{label}");
        assert_eq!(
            settled(&result.resulting_accounts),
            settled(accounts),
            "{label}"
        );
        println!(
            "refused, {label}: {} CU",
            result.compute_units_consumed - placeholder_units
        );
    };

    refused("the same intent again", &ix, &expected);

    // The transaction carries the signed message and asks for more.
    let more = call(&funds, &RECIPIENT, AMOUNT + 1, bump, &sysvar);
    let mut accounts = initial.clone();
    accounts[4].1.data = sysvar_data(&ed25519, &more);
    refused("a larger amount", &more, &accounts);

    let other = Pubkey::new_from_array([0x64; 32]);
    let redirected = call(&funds, &other, AMOUNT, bump, &sysvar);
    let mut accounts = initial.clone();
    accounts[2].0 = other;
    accounts[4].1.data = sysvar_data(&ed25519, &redirected);
    refused("another recipient", &redirected, &accounts);

    // A key the policy does not hold signed a well-formed intent.
    let mut accounts = initial.clone();
    let mut stranger = key.to_vec();
    stranger[0] ^= 1;
    accounts[4].1.data = sysvar_data(&ed25519_data(&stranger, &message, &signature), &ix);
    refused("a key outside the policy", &ix, &accounts);

    // The Ed25519 instruction has to come before the one running. Here
    // the call names itself.
    let mut itself = ix.clone();
    itself.data[25] = 1;
    let mut accounts = initial.clone();
    accounts[4].1.data = sysvar_data(&ed25519, &itself);
    refused("an instruction that is not behind it", &itself, &accounts);

    // The same bytes in an account that is not the sysvar.
    let imitation = Pubkey::new_from_array([0x65; 32]);
    let forged = call(&funds, &RECIPIENT, AMOUNT, bump, &imitation);
    let mut accounts = initial.clone();
    accounts[4].0 = imitation;
    accounts[4].1.data = sysvar_data(&ed25519, &forged);
    refused("an imitation sysvar", &forged, &accounts);

    // A second authority of the same program, with a key of its own
    // choosing, cannot sign for the first one's funds: the funds are
    // derived from the authority's address.
    let rival = Pubkey::new_from_array([0x66; 32]);
    let mut theirs = call(&funds, &RECIPIENT, AMOUNT, bump, &sysvar);
    theirs.accounts[0] = AccountMeta::new(rival, false);
    let rival_message = transcript(&rival, &funds, &RECIPIENT, AMOUNT);
    let mut accounts = initial.clone();
    accounts[0].0 = rival;
    accounts[4].1.data = sysvar_data(&ed25519_data(key, &rival_message, &signature), &theirs);
    refused("another authority's funds", &theirs, &accounts);
}
