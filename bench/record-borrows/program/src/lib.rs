#![cfg_attr(target_os = "solana", no_std)]
use hopper::prelude::*;

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 99, indexed(field = marks))]
pub struct Page {
    pub marks: [u8; 64],
}

#[derive(Accounts)]
pub struct Authorization<'info> {
    pub issuer: Signer<'info>,
}

// Exercise the largest accepted declaration through the normal program macro.
#[cfg(not(feature = "many-layouts"))]
macro_rules! mark_program {
    ($first_record:ident = $first_id:ident, $($record:ident = $id:ident),+ $(,)?) => {
        #[program(max_accounts = 3, sealed)]
        pub mod program {
            use super::*;

            #[instruction(1)]
            #[allow(clippy::too_many_arguments, reason = "fixture exercises the maximum record count")]
            #[records_mut(Page.marks, $first_record = issuer[$first_id], $($record = issuer[$id]),+)]
            pub fn mark(ctx: Ctx<Authorization>, $first_id: u64, $($id: u64),+) -> ProgramResult {
                let mut value: u8 = 1;
                *$first_record = value;
                $(
                    value += 1;
                    *$record = value;
                )+
                Ok(())
            }

            #[instruction(2)]
            #[allow(clippy::too_many_arguments, reason = "fixture exercises the maximum record count")]
            #[records(Page.marks, $first_record = issuer[$first_id], $(mut $record = issuer[$id]),+)]
            pub fn mark_from(ctx: Ctx<Authorization>, $first_id: u64, $($id: u64),+) -> ProgramResult {
                let mut value = *$first_record;
                $(
                    value += 1;
                    *$record = value;
                )+
                Ok(())
            }
        }
    }
}

#[cfg(not(feature = "many-layouts"))]
mark_program!(
    r0 = id0,
    r1 = id1,
    r2 = id2,
    r3 = id3,
    r4 = id4,
    r5 = id5,
    r6 = id6,
    r7 = id7,
    r8 = id8,
    r9 = id9,
    r10 = id10,
    r11 = id11,
    r12 = id12,
    r13 = id13,
    r14 = id14,
    r15 = id15,
    r16 = id16,
    r17 = id17,
    r18 = id18,
    r19 = id19,
    r20 = id20,
    r21 = id21,
    r22 = id22,
    r23 = id23,
    r24 = id24,
    r25 = id25,
    r26 = id26,
    r27 = id27,
    r28 = id28,
    r29 = id29,
    r30 = id30,
    r31 = id31,
    r32 = id32,
    r33 = id33,
    r34 = id34,
    r35 = id35,
    r36 = id36,
    r37 = id37,
    r38 = id38,
    r39 = id39,
    r40 = id40,
    r41 = id41,
    r42 = id42,
    r43 = id43,
    r44 = id44,
    r45 = id45,
    r46 = id46,
    r47 = id47,
    r48 = id48,
    r49 = id49,
    r50 = id50,
    r51 = id51,
    r52 = id52,
    r53 = id53,
    r54 = id54,
    r55 = id55,
    r56 = id56,
    r57 = id57,
    r58 = id58,
    r59 = id59,
    r60 = id60,
    r61 = id61,
    r62 = id62,
    r63 = id63,
);

#[cfg(feature = "many-layouts")]
pub mod many_layouts;

#[cfg(all(test, not(feature = "many-layouts")))]
mod tests {
    use super::*;
    use mollusk_svm::{program::loader_keys::LOADER_V3, Mollusk};
    use solana_account::Account;
    use solana_instruction::{AccountMeta, Instruction};
    use solana_instruction_error::InstructionError;
    use solana_pubkey::Pubkey;
    use std::vec::Vec;

    #[test]
    #[ignore = "requires the sBPF fixture in HOPPER_RECORD_LIMIT_ELF"]
    fn full_group_marks_disjoint_slots_in_source_order() {
        let program = Pubkey::new_from_array([9; 32]);
        let issuer = Pubkey::new_from_array([8; 32]);
        let elf = std::fs::read(std::env::var_os("HOPPER_RECORD_LIMIT_ELF").unwrap()).unwrap();
        let mut svm = Mollusk::default();
        svm.add_program_with_loader_and_elf(&program, &LOADER_V3, &elf);

        for page_count in [1usize, 2] {
            let mut accounts = vec![(issuer, Account::empty(1_000_000, &Pubkey::default()))];
            let mut metas = vec![AccountMeta::new_readonly(issuer, true)];
            let mut expected = Vec::new();
            for i in 0..page_count {
                let (key, _) = Pubkey::find_program_address(
                    &[
                        b"hopper-index-v1",
                        &Page::LAYOUT_ID,
                        issuer.as_ref(),
                        &(i as u64).to_le_bytes(),
                    ],
                    &program,
                );
                let mut state = Account::new_with_data(1_500_000, vec![0; Page::LEN], &program);
                hopper::layout::write_header(
                    &mut state.data,
                    Page::DISC,
                    Page::VERSION,
                    &Page::LAYOUT_ID,
                )
                .unwrap();
                expected.push(state.data.clone());
                accounts.push((key, state));
                metas.push(AccountMeta::new(key, false));
            }
            let mut wire = vec![1];
            for i in 0..64 {
                let page = i % page_count;
                let slot = 63 - i;
                let id = (page * 64 + slot) as u64;
                wire.extend_from_slice(&id.to_le_bytes());
                expected[page][hopper::layout::HEADER_LEN + slot] = (i + 1) as u8;
            }
            let run = |bytes: &[u8]| {
                svm.process_instruction(
                    &Instruction::new_with_bytes(program, bytes, metas.clone()),
                    &accounts,
                )
            };
            let result = run(&wire);
            assert_eq!(result.raw_result, Ok(()));
            assert_eq!(result.resulting_accounts.len(), accounts.len());
            for (i, wanted) in expected.into_iter().enumerate() {
                let (key, account) = &result.resulting_accounts[i + 1];
                assert_eq!(key, &accounts[i + 1].0);
                assert_eq!(account.data, wanted);
            }
            println!(
                "64 records, {page_count} pages, {} CU",
                result.compute_units_consumed
            );
            // Rebind the last record to the first. Both physical pages are still present when page_count = 2.
            wire.copy_within(1..9, 1 + 63 * 8);
            let refused = run(&wire);
            assert_eq!(refused.raw_result, Err(InstructionError::InvalidArgument));
            assert_eq!(refused.resulting_accounts, accounts);

            wire[0] = 2;
            let refused = run(&wire);
            assert_eq!(refused.raw_result, Err(InstructionError::InvalidArgument));
            assert_eq!(refused.resulting_accounts, accounts);
            let last = ((63 % page_count) * 64) as u64;
            wire[1 + 63 * 8..].copy_from_slice(&last.to_le_bytes());
            let mixed = run(&wire);
            assert_eq!(mixed.raw_result, Ok(()));
            assert_eq!(mixed.resulting_accounts.len(), accounts.len());
            for (page, (key, original)) in accounts[1..].iter().enumerate() {
                let mut bytes = original.data.clone();
                for i in (page..64).step_by(page_count) {
                    bytes[hopper::layout::HEADER_LEN + 63 - i] = i as u8;
                }
                assert_eq!(
                    (
                        &mixed.resulting_accounts[page + 1].0,
                        &mixed.resulting_accounts[page + 1].1.data
                    ),
                    (key, &bytes)
                );
            }
            println!(
                "64 mixed records, {page_count} pages, {} CU",
                mixed.compute_units_consumed
            );
        }
    }
}
