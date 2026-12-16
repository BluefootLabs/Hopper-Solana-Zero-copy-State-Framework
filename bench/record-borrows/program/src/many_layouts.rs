use super::*;

// Enough heterogeneous groups to exceed sBPF call depth if their closures
// are nested. Every shared reference is used after the last group is bound.
macro_rules! many_layouts {
    ($(($layout:ident, $record:ident, $disc:literal)),+) => {
        $(
            #[derive(Clone, Copy)]
            #[repr(C)]
            #[hopper::state(disc = $disc, indexed(field = cells))]
            pub struct $layout { pub cells: [u8; 1] }
        )+

        #[program(max_accounts = 41, sealed)]
        pub mod many {
            use super::*;
            #[instruction(0)]
            $(#[records($layout.cells, $record = issuer[id])])+
            pub fn sum(ctx: Ctx<Authorization>, id: u64, expected: u16) -> ProgramResult {
                let sum = 0u16 $(+ u16::from(*$record))+;
                if sum != expected { return Err(ProgramError::InvalidArgument); }
                Ok(())
            }
        }

        #[cfg(test)]
        #[test]
        #[ignore = "requires the many-layouts sBPF build in HOPPER_RECORD_LIMIT_ELF"]
        fn all_layouts_lend_at_constant_call_depth() {
            use mollusk_svm::{program::loader_keys::LOADER_V3, Mollusk};
            use solana_account::Account;
            use solana_instruction::{AccountMeta, Instruction};
            use solana_instruction_error::InstructionError;
            use solana_pubkey::Pubkey;

            let program = Pubkey::new_from_array([4; 32]);
            let issuer = Pubkey::new_from_array([8; 32]);
            let mut svm = Mollusk::default();
            svm.add_program_with_loader_and_elf(&program, &LOADER_V3,
                &std::fs::read(std::env::var_os("HOPPER_RECORD_LIMIT_ELF").unwrap()).unwrap());
            let mut accounts = vec![(issuer, Account::empty(2_000_000, &Pubkey::default()))];
            let mut keys = vec![AccountMeta::new_readonly(issuer, true)];
            $(
                let key = Pubkey::find_program_address(&[b"hopper-index-v1", &$layout::LAYOUT_ID,
                    issuer.as_ref(), &0u64.to_le_bytes()], &program).0;
                let mut state = Account::new_with_data(2_000_000, vec![0; $layout::LEN], &program);
                hopper::layout::write_header(&mut state.data, $layout::DISC, $layout::VERSION, &$layout::LAYOUT_ID).unwrap();
                state.data[hopper::layout::HEADER_LEN] = $disc;
                accounts.push((key,state));
                keys.push(AccountMeta::new_readonly(key,false));
            )+
            let expected: u16 = 0 $(+ $disc)+;
            for sum in [expected,expected - 1] {
                let mut data = [0u8; 11];
                data[9..].copy_from_slice(&sum.to_le_bytes());
                let result = svm.process_instruction(&Instruction::new_with_bytes(program,&data,keys.clone()), &accounts);
                assert_eq!(result.raw_result, if sum == expected { Ok(()) } else { Err(InstructionError::InvalidArgument) });
                assert_eq!(result.resulting_accounts,accounts);
                println!("{} layouts, {} CU", keys.len()-1, result.compute_units_consumed);
            }
        }
    }
}

many_layouts!(
    (L0, r0, 1),
    (L1, r1, 2),
    (L2, r2, 3),
    (L3, r3, 4),
    (L4, r4, 5),
    (L5, r5, 6),
    (L6, r6, 7),
    (L7, r7, 8),
    (L8, r8, 9),
    (L9, r9, 10),
    (L10, r10, 11),
    (L11, r11, 12),
    (L12, r12, 13),
    (L13, r13, 14),
    (L14, r14, 15),
    (L15, r15, 16),
    (L16, r16, 17),
    (L17, r17, 18),
    (L18, r18, 19),
    (L19, r19, 20),
    (L20, r20, 21),
    (L21, r21, 22),
    (L22, r22, 23),
    (L23, r23, 24),
    (L24, r24, 25),
    (L25, r25, 26),
    (L26, r26, 27),
    (L27, r27, 28),
    (L28, r28, 29),
    (L29, r29, 30),
    (L30, r30, 31),
    (L31, r31, 32),
    (L32, r32, 33),
    (L33, r33, 34),
    (L34, r34, 35),
    (L35, r35, 36),
    (L36, r36, 37),
    (L37, r37, 38),
    (L38, r38, 39),
    (L39, r39, 40)
);
