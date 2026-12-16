//! Compare two compiled vaults on the payer and target permissions, with and without data.
use mollusk_svm::{
    program::{keyed_account_for_system_program, loader_keys::LOADER_V3},
    Mollusk,
};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_instruction_error::InstructionError;
use solana_pubkey::Pubkey;

const PROGRAM: Pubkey = Pubkey::from_str_const("9TRo8vkiNyEFLdtMo8QfCAExaXbBkw7nWssUPFFhKT1G");
const AUTHORITY: Pubkey = Pubkey::new_from_array([1; 32]);
const SYSTEM: Pubkey = Pubkey::new_from_array([0; 32]);

fn load(var: &str) -> Mollusk {
    let elf = std::fs::read(std::env::var(var).unwrap_or_else(|_| panic!("set {var}"))).unwrap();
    let mut svm = Mollusk::default();
    svm.add_program_with_loader_and_elf(&PROGRAM, &LOADER_V3, &elf);
    svm
}

#[test]
#[ignore = "requires the control and candidate vault ELFs"]
fn vault_creation_keeps_permission_precedence_and_state() {
    let control = load("HOPPER_VAULT_CONTROL_SBF");
    let candidate = load("HOPPER_VAULT_FIXTURE_SBF");
    let (address, bump) = Pubkey::find_program_address(&[b"vault", AUTHORITY.as_ref()], &PROGRAM);
    for bits in 0..32u8 {
        let flag = |bit: u8| bits & (1u8 << bit) != 0;
        let target = if flag(4) {
            Account::new_with_data(1_000_000, vec![0; 1], &SYSTEM)
        } else {
            Account::default()
        };
        let accounts = [
            (AUTHORITY, Account::empty(1_000_000_000, &SYSTEM)),
            (address, target),
            keyed_account_for_system_program(),
        ];
        let metas = vec![
            AccountMeta {
                pubkey: AUTHORITY,
                is_signer: flag(0),
                is_writable: flag(1),
            },
            AccountMeta {
                pubkey: address,
                is_signer: flag(2),
                is_writable: flag(3),
            },
            AccountMeta::new_readonly(SYSTEM, false),
        ];
        let ix = Instruction::new_with_bytes(PROGRAM, &[0, bump], metas);
        let before = control.process_instruction(&ix, &accounts);
        let after = candidate.process_instruction(&ix, &accounts);
        // A vault that already signs is refused. A build from before
        // December 13 derived its address and went on to create it.
        let presigned = flag(0) && flag(1) && flag(2) && flag(3) && !flag(4);
        if presigned {
            assert!(
                before.raw_result == Ok(()) || before.raw_result == after.raw_result,
                "flags {bits:05b}"
            );
        } else {
            assert_eq!(before.raw_result, after.raw_result, "flags {bits:05b}");
            assert_eq!(
                before.resulting_accounts, after.resulting_accounts,
                "flags {bits:05b}"
            );
        }
        if after.raw_result.is_err() {
            assert_eq!(after.resulting_accounts, accounts, "flags {bits:05b}");
        }
        let expected = if !flag(0) {
            Err(InstructionError::MissingRequiredSignature)
        } else if !flag(1) || !flag(3) {
            Err(InstructionError::Immutable)
        } else if flag(4) {
            Err(InstructionError::AccountAlreadyInitialized)
        } else if flag(2) {
            Err(InstructionError::InvalidSeeds)
        } else {
            Ok(())
        };
        assert_eq!(after.raw_result, expected, "flags {bits:05b}");
        assert!(
            after.compute_units_consumed <= before.compute_units_consumed,
            "flags {bits:05b}, CU increased from {} to {}",
            before.compute_units_consumed,
            after.compute_units_consumed,
        );
        println!(
            "vault-init {}",
            serde_json::json!({
                "payerSigner": flag(0), "payerWritable": flag(1), "vaultSigner": flag(2),
                "vaultWritable": flag(3), "occupied": flag(4), "result": format!("{:?}", after.raw_result),
                "controlCu": before.compute_units_consumed, "candidateCu": after.compute_units_consumed,
            })
        );
    }
}
