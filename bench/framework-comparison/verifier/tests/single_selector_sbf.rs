use mollusk_svm::{program::loader_keys::LOADER_V3, Mollusk};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_instruction_error::InstructionError;
use solana_pubkey::Pubkey;

#[test]
#[ignore = "set HOPPER_HELLO_SBF to the compiled macro hello"]
fn the_single_selector_accepts_trailing_data_and_preserves_refusal_order() {
    let elf = std::fs::read(std::env::var("HOPPER_HELLO_SBF").unwrap()).unwrap();
    let key = Pubkey::new_unique();
    let signer = AccountMeta::new_readonly(key, true);
    let account = Account::new(1_000_000, 0, &Pubkey::default());
    // On an empty instruction the overlapping load reaches the program ID.
    for first in [0, 1, 255] {
        let mut address = [first; 32];
        address[31] = 71;
        let id = Pubkey::new_from_array(address);
        let mut vm = Mollusk::default();
        vm.add_program_with_loader_and_elf(&id, &LOADER_V3, &elf);
        let run = |data: &[u8], metas: Vec<AccountMeta>| {
            vm.process_instruction(
                &Instruction::new_with_bytes(id, data, metas),
                &[(key, account.clone())],
            )
            .raw_result
        };
        assert_eq!(
            run(&[], vec![]),
            Err(InstructionError::InvalidInstructionData)
        );
        for len in [1, 255, 256, 257, 1024, 10_240] {
            let mut data = vec![255; len];
            for tag in [0, 1, 128, 255] {
                data[0] = tag;
                let expected = if tag == 0 {
                    Ok(())
                } else {
                    Err(InstructionError::InvalidInstructionData)
                };
                assert_eq!(
                    run(&data, vec![signer.clone()]),
                    expected,
                    "len {len}, tag {tag}"
                );
            }
        }
        // The entrypoint returns Solana's original ABI code for a short list.
        #[allow(deprecated)]
        let missing_keys = InstructionError::NotEnoughAccountKeys;
        assert_eq!(run(&[0], vec![]), Err(missing_keys));
        // A duplicate still counts toward the instruction's account bound.
        let unsigned = AccountMeta::new_readonly(key, false);
        for invalid in [&[][..], &[1][..]] {
            assert_eq!(
                run(invalid, vec![unsigned.clone(), unsigned.clone()]),
                Err(InstructionError::InvalidInstructionData)
            );
        }
        assert_eq!(
            run(&[0], vec![unsigned.clone(), unsigned.clone()]),
            Err(InstructionError::Custom(0xB001))
        );
        assert_eq!(
            run(&[0], vec![unsigned]),
            Err(InstructionError::MissingRequiredSignature)
        );
    }
}
