//! The NFT mint example on a compiled program: the two calls it makes into
//! the Metaplex Token Metadata program, what each costs on the caller's
//! side, and what it refuses before it calls.
//!
//! The metadata program here is a stand-in: any program that accepts every
//! call. The raw hello fixture is one. It sits at the metadata program's
//! address, so the example's own check of that address passes and the call
//! goes out exactly as it would on a cluster. What the stand-in does with
//! the call is not under test. The account list, the roles and the bytes
//! the example hands it are.
//!
//! Set `HOPPER_NFT_MINT_SBF` to the example's ELF and
//! `HOPPER_NFT_MINT_CALLEE_SBF` to the stand-in's.
use mollusk_svm::{program::loader_keys::LOADER_V3, result::InstructionResult, Mollusk};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_instruction_error::InstructionError;
use solana_pubkey::Pubkey;

const METADATA_PROGRAM: Pubkey =
    Pubkey::from_str_const("metaqbxxUerdq28cj1RbAWkYQm3ybzjb6a8bt518x1s");
const TOKEN_PROGRAM: Pubkey = Pubkey::from_str_const("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");

/// `CreateMetadataAccountV3` and `CreateMasterEditionV3` in the metadata
/// program's own numbering.
const CREATE_METADATA: u8 = 33;
const CREATE_MASTER_EDITION: u8 = 17;

struct Harness {
    svm: Mollusk,
    program: Pubkey,
    authority: Pubkey,
    mint: Pubkey,
    metadata: Pubkey,
    edition: Pubkey,
}

impl Harness {
    fn new() -> Self {
        let read = |var: &str| {
            std::fs::read(std::env::var(var).unwrap_or_else(|_| panic!("set {var}"))).unwrap()
        };
        let program = Pubkey::new_unique();
        let mut svm = Mollusk::default();
        svm.add_program_with_loader_and_elf(&program, &LOADER_V3, &read("HOPPER_NFT_MINT_SBF"));
        svm.add_program_with_loader_and_elf(
            &METADATA_PROGRAM,
            &LOADER_V3,
            &read("HOPPER_NFT_MINT_CALLEE_SBF"),
        );
        Self {
            svm,
            program,
            authority: Pubkey::new_from_array([0xa1; 32]),
            mint: Pubkey::new_from_array([0xa2; 32]),
            metadata: Pubkey::new_from_array([0xa3; 32]),
            edition: Pubkey::new_from_array([0xa4; 32]),
        }
    }

    fn account(&self, key: Pubkey) -> (Pubkey, Account) {
        let system = Pubkey::new_from_array([0; 32]);
        if key == system {
            return mollusk_svm::program::keyed_account_for_system_program();
        }
        let executable = key == METADATA_PROGRAM || key == TOKEN_PROGRAM;
        let account = Account {
            lamports: 10_000_000,
            owner: if executable { LOADER_V3 } else { system },
            executable,
            ..Account::default()
        };
        (key, account)
    }

    fn run(&self, data: &[u8], metas: Vec<AccountMeta>) -> InstructionResult {
        let mut accounts: Vec<(Pubkey, Account)> = Vec::new();
        for meta in &metas {
            if !accounts.iter().any(|(key, _)| *key == meta.pubkey) {
                accounts.push(self.account(meta.pubkey));
            }
        }
        self.svm.process_instruction(
            &Instruction::new_with_bytes(self.program, data, metas),
            &accounts,
        )
    }

    /// The accounts `create_metadata` takes, in its order.
    fn metadata_metas(&self) -> Vec<AccountMeta> {
        vec![
            AccountMeta::new(self.authority, true),
            AccountMeta::new_readonly(self.mint, false),
            AccountMeta::new(self.metadata, false),
            AccountMeta::new_readonly(Pubkey::new_from_array([0; 32]), false),
            AccountMeta::new_readonly(METADATA_PROGRAM, false),
        ]
    }

    /// The accounts `create_master_edition` takes, in its order.
    fn edition_metas(&self) -> Vec<AccountMeta> {
        vec![
            AccountMeta::new(self.authority, true),
            AccountMeta::new(self.mint, false),
            AccountMeta::new_readonly(self.metadata, false),
            AccountMeta::new(self.edition, false),
            AccountMeta::new_readonly(TOKEN_PROGRAM, false),
            AccountMeta::new_readonly(Pubkey::new_from_array([0; 32]), false),
            AccountMeta::new_readonly(METADATA_PROGRAM, false),
        ]
    }
}

/// `create_metadata`'s data: three strings behind one-byte lengths, the
/// seller fee and the mutable flag.
fn metadata_data(name: &str, symbol: &str, uri: &str) -> Vec<u8> {
    let mut data = vec![1u8];
    for text in [name, symbol, uri] {
        data.push(text.len() as u8);
        data.extend_from_slice(text.as_bytes());
    }
    data.extend_from_slice(&250u16.to_le_bytes());
    data.push(1);
    data
}

fn edition_data(max_supply: u64) -> Vec<u8> {
    let mut data = vec![2u8];
    data.extend_from_slice(&max_supply.to_le_bytes());
    data
}

/// The one call an accepted instruction made: the program it reached, the
/// accounts it named and the bytes it carried.
fn the_call(result: &InstructionResult) -> (Pubkey, Vec<Pubkey>, Vec<u8>) {
    let keys = result.message.as_ref().unwrap().account_keys();
    let [inner] = result.inner_instructions.as_slice() else {
        panic!("{} calls", result.inner_instructions.len());
    };
    let ix = &inner.instruction;
    (
        keys[ix.program_id_index as usize],
        ix.accounts
            .iter()
            .map(|&slot| keys[slot as usize])
            .collect(),
        ix.data.clone(),
    )
}

#[test]
#[ignore = "requires compiled NFT mint example and a stand-in callee"]
fn both_calls_reach_the_metadata_program_as_written() {
    let h = Harness::new();
    let system = Pubkey::new_from_array([0; 32]);

    let result = h.run(
        &metadata_data("Hopper One", "HOP", "https://example.invalid/1.json"),
        h.metadata_metas(),
    );
    assert_eq!(result.raw_result, Ok(()));
    let (callee, accounts, data) = the_call(&result);
    assert_eq!(callee, METADATA_PROGRAM);
    // Metadata, mint, then the authority in its three roles, then the
    // System program. No rent account: the example passes none.
    assert_eq!(
        accounts,
        [
            h.metadata,
            h.mint,
            h.authority,
            h.authority,
            h.authority,
            system
        ]
    );
    assert_eq!(data[0], CREATE_METADATA);
    // Borsh strings: a four-byte length and the text.
    assert_eq!(&data[1..5], &10u32.to_le_bytes());
    assert_eq!(&data[5..15], b"Hopper One");
    println!("create_metadata: {} CU", result.compute_units_consumed);

    let result = h.run(&edition_data(0), h.edition_metas());
    assert_eq!(result.raw_result, Ok(()));
    let (callee, accounts, data) = the_call(&result);
    assert_eq!(callee, METADATA_PROGRAM);
    assert_eq!(
        accounts,
        [
            h.edition,
            h.mint,
            h.authority,
            h.authority,
            h.authority,
            h.metadata,
            TOKEN_PROGRAM,
            system
        ]
    );
    // The tag, then `Some(0)`: one byte and eight.
    assert_eq!(
        data,
        [&[CREATE_MASTER_EDITION, 1][..], &0u64.to_le_bytes()].concat()
    );
    println!(
        "create_master_edition: {} CU",
        result.compute_units_consumed
    );
}

#[test]
#[ignore = "requires compiled NFT mint example and a stand-in callee"]
fn a_call_that_cannot_be_made_is_refused_before_it_goes_out() {
    let h = Harness::new();
    let data = metadata_data("Hopper One", "HOP", "https://example.invalid/1.json");
    let refused = |result: InstructionResult, error: InstructionError, why: &str| {
        assert_eq!(result.raw_result, Err(error), "{why}");
        assert!(result.inner_instructions.is_empty(), "{why}");
    };

    let mut metas = h.metadata_metas();
    metas[0].is_signer = false;
    refused(
        h.run(&data, metas),
        InstructionError::MissingRequiredSignature,
        "the authority did not sign",
    );

    let mut metas = h.metadata_metas();
    metas[2].is_writable = false;
    refused(
        h.run(&data, metas),
        InstructionError::Immutable,
        "the metadata account is read-only",
    );

    // The authority pays in the call, so it has to be writable there. The
    // example does not test that itself. The call's own check does.
    let mut metas = h.metadata_metas();
    metas[0].is_writable = false;
    refused(
        h.run(&data, metas),
        InstructionError::Immutable,
        "the payer is read-only",
    );

    let mut metas = h.metadata_metas();
    metas[4].pubkey = TOKEN_PROGRAM;
    refused(
        h.run(&data, metas),
        InstructionError::IncorrectProgramId,
        "another program where the metadata program goes",
    );

    // One account as both the edition and the mint: two writable roles for
    // one account in the same call.
    let mut metas = h.edition_metas();
    metas[3].pubkey = h.mint;
    let twice = h.run(&edition_data(0), metas);
    assert!(twice.raw_result.is_err(), "one account written twice");
    assert!(twice.inner_instructions.is_empty());
    println!("one account in two writable roles: {:?}", twice.raw_result);

    // A name longer than the metadata program takes.
    let long = "n".repeat(33);
    let result = h.run(
        &metadata_data(&long, "HOP", "https://example.invalid/1.json"),
        h.metadata_metas(),
    );
    assert!(result.raw_result.is_err(), "a 33-byte name");
    assert!(result.inner_instructions.is_empty());
    println!("a 33-byte name: {:?}", result.raw_result);
}
