//! Compare identical typed bind contracts with and without a static alias proof.

#[path = "../../../canonical-pda/program/src/config.rs"]
mod config;
use config::Config;
use mollusk_svm::{program::loader_keys::LOADER_V3, Mollusk};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_instruction_error::InstructionError;
use solana_pubkey::Pubkey;
use std::str::FromStr;

#[test]
#[ignore = "requires HOPPER_ALIAS_GENERAL_SBF and HOPPER_ALIAS_FIXED_SBF"]
fn fixed_address_proof_reduces_typed_bind_compute_and_size() {
    let general = std::fs::read(std::env::var("HOPPER_ALIAS_GENERAL_SBF").unwrap()).unwrap();
    let fixed = std::fs::read(std::env::var("HOPPER_ALIAS_FIXED_SBF").unwrap()).unwrap();
    let program = Pubkey::from_str("EmBeyHT9d63GbViY9LrrzxNgm4B5zUQhncmcxkQLJUbE").unwrap();
    let first = Pubkey::new_from_array([0x72; 32]);
    let second = Pubkey::new_from_array([0x73; 32]);
    let mut data = vec![0; Config::LEN];
    Config::write_init_header(&mut data).unwrap();
    let state = Account {
        lamports: 1_000_000,
        data,
        owner: program,
        ..Account::default()
    };

    let measure = |elf: &[u8], alias_error| {
        let mut svm = Mollusk::default();
        svm.add_program_with_loader_and_elf(&program, &LOADER_V3, elf);
        let invoke = |present: u8, metas: Vec<AccountMeta>, snapshot: &[(Pubkey, Account)]| {
            let ix = Instruction::new_with_bytes(program, &[present], metas);
            let result = svm.process_instruction(&ix, snapshot);
            assert_eq!(result.resulting_accounts.as_slice(), snapshot);
            result
        };
        let both = [(first, state.clone()), (second, state.clone())];
        let both_metas = || {
            vec![
                AccountMeta::new(first, false),
                AccountMeta::new(second, false),
            ]
        };
        let valid = invoke(1, both_metas(), &both);
        assert_eq!(valid.raw_result, Ok(()));
        let one = [(first, state.clone())];
        assert_eq!(
            invoke(0, vec![AccountMeta::new(first, false)], &one).raw_result,
            Ok(())
        );
        assert_eq!(
            invoke(
                1,
                vec![
                    AccountMeta::new(first, false),
                    AccountMeta::new(first, false)
                ],
                &one,
            )
            .raw_result,
            Err(alias_error),
        );
        let mut wrong_owner = both.clone();
        wrong_owner[1].1.owner = Pubkey::default();
        assert!(invoke(1, both_metas(), &wrong_owner).raw_result.is_err());
        let mut wrong_layout = both.clone();
        wrong_layout[1].1.data[4] ^= 1;
        assert!(invoke(1, both_metas(), &wrong_layout).raw_result.is_err());
        let wrong_key = Pubkey::new_from_array([0x74; 32]);
        let wrong = [(first, state.clone()), (wrong_key, state.clone())];
        assert!(invoke(
            1,
            vec![
                AccountMeta::new(first, false),
                AccountMeta::new(wrong_key, false)
            ],
            &wrong,
        )
        .raw_result
        .is_err());
        valid.compute_units_consumed
    };
    let general_cu = measure(&general, InstructionError::Custom(0xB002));
    let fixed_cu = measure(&fixed, InstructionError::InvalidAccountData);
    println!(
        "general: {} bytes, {general_cu} CU; fixed: {} bytes, {fixed_cu} CU",
        general.len(),
        fixed.len()
    );
    assert!(
        fixed_cu < general_cu,
        "static disjointness must reduce compute"
    );
    assert!(
        fixed.len() < general.len(),
        "static disjointness must reduce ELF size"
    );
}
