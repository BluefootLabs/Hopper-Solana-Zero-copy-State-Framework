//! Run the three Drift token-faucet selectors against a freshly generated port.
use mollusk_svm::{program::loader_keys::LOADER_V3, Mollusk};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_instruction_error::InstructionError;
use solana_pubkey::Pubkey;

#[test]
#[ignore = "requires the generated Drift scaffold ELF, see bench/anchor-idl/README.md"]
fn drift_selectors_reach_their_stubs_and_truncated_mint_data_is_refused() {
    let client: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../audit/drift-faucet-client-2026-12-11.json"
    ))
    .unwrap();
    let id: Pubkey = client["program"].as_str().unwrap().parse().unwrap();
    let elf = std::fs::read(std::env::var("HOPPER_DRIFT_PORT_SBF").unwrap()).unwrap();
    let mut vm = Mollusk::default();
    vm.add_program_with_loader_and_elf(&id, &LOADER_V3, &elf);
    let run = |data: &[u8], roles: &[(bool, bool)], expected: InstructionError| {
        let accounts: Vec<_> = (0..roles.len())
            .map(|i| {
                (
                    Pubkey::new_from_array([i as u8 + 1; 32]),
                    Account::new(1_000_000, 0, &Pubkey::default()),
                )
            })
            .collect();
        let metas = roles
            .iter()
            .zip(&accounts)
            .map(|(&(is_signer, is_writable), (key, _))| AccountMeta {
                pubkey: *key,
                is_signer,
                is_writable,
            })
            .collect();
        let ix = Instruction::new_with_bytes(id, data, metas);
        let result = vm.process_instruction(&ix, &accounts);
        assert_eq!(result.raw_result, Err(expected));
        assert_eq!(result.resulting_accounts, accounts);
    };
    for name in ["initialize", "transferMintAuthority", "mintToUser"] {
        let call = &client["instructions"][name];
        let mut data: Vec<u8> = serde_json::from_value(call["data"].clone()).unwrap();
        let roles: Vec<(bool, bool)> = serde_json::from_value(call["roles"].clone()).unwrap();
        run(&data, &roles, InstructionError::InvalidInstructionData);
        if name == "mintToUser" {
            run(&data[..8], &roles, InstructionError::Custom(102));
            data[0] ^= 1;
            run(&data, &roles, InstructionError::Custom(101));
        }
    }
}
