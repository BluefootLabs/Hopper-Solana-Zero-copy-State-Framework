//! Compare typed binds that keep or drop the alias comparison by layout.

#[path = "../../../canonical-pda/program/src/config.rs"]
mod config;
#[path = "../../../canonical-pda/program/src/ledger.rs"]
mod ledger;
use config::Config;
use ledger::Ledger;
use mollusk_svm::{program::loader_keys::LOADER_V3, Mollusk};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_instruction_error::InstructionError;
use solana_pubkey::Pubkey;
use std::str::FromStr;

const PROGRAM: &str = "EmBeyHT9d63GbViY9LrrzxNgm4B5zUQhncmcxkQLJUbE";

fn owned(data: Vec<u8>, owner: Pubkey) -> Account {
    Account {
        lamports: 1_000_000,
        data,
        owner,
        ..Account::default()
    }
}

/// Run every case against one binary and return the compute of the
/// accepted bind. `second_state` is the account the second role accepts, and
/// `alias_error` is what a repeated first account must fail with.
fn measure(elf: &[u8], second_state: &Account, alias_error: InstructionError) -> u64 {
    let program = Pubkey::from_str(PROGRAM).unwrap();
    let first = Pubkey::new_from_array([0x72; 32]);
    let second = Pubkey::new_from_array([0x73; 32]);
    let mut config = vec![0; Config::LEN];
    Config::write_init_header(&mut config).unwrap();
    let first_state = owned(config, program);

    let mut svm = Mollusk::default();
    svm.add_program_with_loader_and_elf(&program, &LOADER_V3, elf);
    let invoke = |metas: Vec<AccountMeta>, snapshot: &[(Pubkey, Account)]| {
        let ix = Instruction::new_with_bytes(program, &[1], metas);
        let result = svm.process_instruction(&ix, snapshot);
        assert_eq!(result.resulting_accounts.as_slice(), snapshot);
        result
    };
    let both = [(first, first_state.clone()), (second, second_state.clone())];
    let metas = || {
        vec![
            AccountMeta::new(first, false),
            AccountMeta::new(second, false),
        ]
    };

    let valid = invoke(metas(), &both);
    assert_eq!(valid.raw_result, Ok(()));

    // One account in both roles. The general build refuses it at the alias
    // comparison. The proved build has none, and the second role's header
    // check refuses the first role's layout.
    let one = [(first, first_state.clone())];
    assert_eq!(
        invoke(
            vec![
                AccountMeta::new(first, false),
                AccountMeta::new(first, false)
            ],
            &one,
        )
        .raw_result,
        Err(alias_error)
    );
    assert!(invoke(vec![AccountMeta::new(first, false)], &one)
        .raw_result
        .is_err());

    let mut wrong_owner = both.clone();
    wrong_owner[1].1.owner = Pubkey::default();
    assert!(invoke(metas(), &wrong_owner).raw_result.is_err());
    let mut wrong_layout = both.clone();
    wrong_layout[1].1.data[4] ^= 1;
    assert!(invoke(metas(), &wrong_layout).raw_result.is_err());
    let mut wrong_disc = both.clone();
    wrong_disc[1].1.data[0] ^= 0x40;
    assert!(invoke(metas(), &wrong_disc).raw_result.is_err());
    assert!(invoke(
        vec![
            AccountMeta::new(first, false),
            AccountMeta::new_readonly(second, false)
        ],
        &both,
    )
    .raw_result
    .is_err());
    valid.compute_units_consumed
}

fn compare(general_var: &str, proved_var: &str, label: &str) {
    let general = std::fs::read(std::env::var(general_var).unwrap()).unwrap();
    let proved = std::fs::read(std::env::var(proved_var).unwrap()).unwrap();
    let program = Pubkey::from_str(PROGRAM).unwrap();

    let mut config = vec![0; Config::LEN];
    Config::write_init_header(&mut config).unwrap();
    let mut ledger = vec![0; Ledger::LEN];
    Ledger::write_init_header(&mut ledger).unwrap();
    assert_eq!(
        config.len(),
        ledger.len(),
        "the two layouts are the same size"
    );

    let general_cu = measure(
        &general,
        &owned(config, program),
        InstructionError::Custom(0xB002),
    );
    let proved_cu = measure(
        &proved,
        &owned(ledger, program),
        InstructionError::InvalidAccountData,
    );
    println!(
        "{label} same layout: {} bytes, {general_cu} CU; distinct layouts: {} bytes, {proved_cu} CU",
        general.len(),
        proved.len()
    );
    assert!(
        proved_cu < general_cu,
        "{label}: distinct layouts must reduce compute"
    );
    assert!(
        proved.len() < general.len(),
        "{label}: distinct layouts must reduce ELF size"
    );
}

#[test]
#[ignore = "requires HOPPER_LAYOUT_ALIAS_GENERAL_SBF and HOPPER_LAYOUT_ALIAS_PROVED_SBF"]
fn distinct_layouts_reduce_typed_bind_compute_and_size() {
    compare(
        "HOPPER_LAYOUT_ALIAS_GENERAL_SBF",
        "HOPPER_LAYOUT_ALIAS_PROVED_SBF",
        "direct",
    );
}

#[test]
#[ignore = "requires HOPPER_COMPOSITE_LAYOUT_ALIAS_GENERAL_SBF and HOPPER_COMPOSITE_LAYOUT_ALIAS_PROVED_SBF"]
fn distinct_layouts_reduce_cross_group_compute_and_size() {
    compare(
        "HOPPER_COMPOSITE_LAYOUT_ALIAS_GENERAL_SBF",
        "HOPPER_COMPOSITE_LAYOUT_ALIAS_PROVED_SBF",
        "cross-group",
    );
}
