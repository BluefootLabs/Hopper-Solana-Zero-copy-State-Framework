//! Compare independent, equivalent typed PDA bind binaries.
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
#[ignore = "requires HOPPER_PDA_RUNTIME_SIZE_SBF and HOPPER_PDA_FIXED_SIZE_SBF"]
fn fixed_pda_reduces_compute_and_isolated_elf_size() {
    let runtime_elf = std::fs::read(std::env::var("HOPPER_PDA_RUNTIME_SIZE_SBF").unwrap()).unwrap();
    let fixed_elf = std::fs::read(std::env::var("HOPPER_PDA_FIXED_SIZE_SBF").unwrap()).unwrap();
    let program_id = Pubkey::from_str("EmBeyHT9d63GbViY9LrrzxNgm4B5zUQhncmcxkQLJUbE").unwrap();
    let (canonical, bump) = Pubkey::find_program_address(&[b"config", b"v1"], &program_id);
    let mut data = vec![0; Config::LEN];
    Config::write_init_header(&mut data).unwrap();
    let account = Account {
        lamports: 1_000_000,
        data,
        owner: program_id,
        executable: false,
        rent_epoch: 0,
    };
    let measure = |elf: &[u8]| {
        let mut svm = Mollusk::default();
        svm.add_program_with_loader_and_elf(&program_id, &LOADER_V3, elf);
        let exercise = |address, supplied_bump, state: Account| {
            let accounts = vec![(address, state)];
            let ix = Instruction::new_with_bytes(
                program_id,
                &[5, supplied_bump],
                vec![AccountMeta::new_readonly(address, false)],
            );
            let result = svm.process_instruction(&ix, &accounts);
            assert_eq!(result.resulting_accounts, accounts);
            result
        };
        let valid = exercise(canonical, bump, account.clone());
        assert_eq!(valid.raw_result, Ok(()));
        let wrong_bump = exercise(canonical, bump ^ 1, account.clone());
        assert_eq!(wrong_bump.raw_result, Err(InstructionError::InvalidSeeds));
        let wrong_address = exercise(Pubkey::new_from_array([91; 32]), bump, account.clone());
        assert_eq!(
            wrong_address.raw_result,
            Err(InstructionError::InvalidSeeds)
        );
        let mut wrong_owner = account.clone();
        wrong_owner.owner = Pubkey::default();
        assert!(exercise(canonical, bump, wrong_owner).raw_result.is_err());
        let mut wrong_layout = account.clone();
        wrong_layout.data[0] ^= 1;
        assert!(exercise(canonical, bump, wrong_layout).raw_result.is_err());
        valid.compute_units_consumed
    };
    let runtime_cu = measure(&runtime_elf);
    let fixed_cu = measure(&fixed_elf);
    println!(
        "runtime: {} bytes, {runtime_cu} CU; fixed: {} bytes, {fixed_cu} CU",
        runtime_elf.len(),
        fixed_elf.len()
    );
    assert!(fixed_cu < runtime_cu, "fixed binder must reduce compute");
    assert!(
        fixed_elf.len() < runtime_elf.len(),
        "fixed binder must reduce deployed ELF size"
    );
}
