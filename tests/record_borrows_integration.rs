#![cfg(feature = "proc-macros")]
use hopper::layout::{write_header, HEADER_LEN};
use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm};

type CardId = u64;

mod tiny_account_key {
    use super::*;

    #[program(profile = "tiny", max_accounts = 3, sealed)]
    pub mod guard {
        use super::*;

        #[instruction(0)]
        #[account_key_arg(expected, tag = 1)]
        pub fn check(ctx: Ctx<Players>, expected: Address) -> ProgramResult {
            if ctx.accounts.alice.key() != &expected {
                return Err(ProgramError::InvalidArgument);
            }
            Ok(())
        }
    }

    #[test]
    fn a_transport_slot_does_not_expand_the_handlers_account_limit() {
        let program = Address::new([9; 32]);
        let alice = AccountFixture::new(Address::new([1; 32]), program, 1, 0).signer();
        let bob = AccountFixture::new(Address::new([2; 32]), program, 1, 0).signer();
        let run = |selector: u8, accounts: &[AccountFixture]| {
            HopperSvm::new()
                .process_instruction(program, &[1, selector], accounts, |id, views, data| {
                    guard::process_instruction(&mut Context::new(id, views, data))
                })
                .program_result
        };
        assert_eq!(run(1, &[alice.clone(), bob.clone()]), Ok(()));
        let with_key = [alice.clone(), bob, alice];
        assert_eq!(run(0, &with_key), Ok(()));
        assert_eq!(
            run(1, &with_key),
            Err(hopper::__runtime::ERR_TOO_MANY_ACCOUNTS)
        );
    }
}

#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 38, indexed(field = cards))]
pub struct Deck {
    pub cards: [[u8; 4]; 16],
}

#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(compact, disc = 39, indexed(field = claimed, page_mask = 4))]
pub struct Tickets {
    pub claimed: [u8; 8],
}

#[test]
fn shared_stream_reads_compact_pages_and_restores_full_ids_in_wire_order() {
    let program = Address::new([51; 32]);
    let namespace = Address::new([52; 32]);
    let page = |id, data| {
        let key = Tickets::index_address(&program, &namespace, id).unwrap().0;
        AccountFixture::with_data(key, program, 1, data)
    };
    let accounts = [
        page(16, vec![39, 2, 0, 0, 0, 4, 0, 0, 0]),
        page(0, vec![39, 8, 0, 0, 0, 0, 0, 0, 0]),
    ];
    let result =
        HopperSvm::new().process_instruction(program, &[], &accounts, |program, views, _| {
            let numbers = [WireU64::new(2), WireU64::new(0)];
            let rows = [(0, 0, 16, 2), (1, 0, 0, 8), (0, 4, 52, 4)];
            Tickets::visit_indexed_pages::<2, _>(
                &hopper::hopper_runtime::remaining::RemainingAccounts::strict(&[], views),
                program,
                &Address::new([52; 32]),
                &numbers,
                &rows,
                |r| (r.0, r.1),
                |id, row, cell| {
                    if id != row.2 || *cell != row.3 {
                        return Err(ProgramError::InvalidAccountData);
                    }
                    Ok(())
                },
            )
        });
    assert_eq!(result.program_result, Ok(()));
}

#[test]
fn compact_tickets_check_the_logical_entitlement_even_on_the_same_page() {
    let program = Address::new([51; 32]);
    let namespace = Address::new([52; 32]);
    let page = Tickets::index_address(&program, &namespace, 16).unwrap().0;
    assert_eq!(
        Tickets::index_address(&program, &namespace, 52).unwrap().0,
        page
    );
    assert_eq!(Tickets::index_location(16), (2, 0));
    assert_eq!(Tickets::index_location(52), (2, 4));
    let mut data = vec![0; 9];
    data[0] = Tickets::DISC;
    let account = AccountFixture::with_data(page, program, 1, data).writable();
    let claim = |slots: &[u8]| {
        HopperSvm::new().process_instruction(
            program,
            slots,
            core::slice::from_ref(&account),
            |p, views, slots| {
                Tickets::visit_indexed_page_mut(
                    &views[0],
                    p,
                    &Address::new([52; 32]),
                    2,
                    slots,
                    |slot| *slot,
                    |id, _, claimed| {
                        if !(16..24).contains(&id) || *claimed != 0 {
                            return Err(ProgramError::InvalidArgument);
                        }
                        *claimed = 1;
                        Ok(())
                    },
                )
            },
        )
    };
    let valid = claim(&[1, 0]);
    assert_eq!(valid.program_result, Ok(()));
    assert_eq!(
        valid.resulting_accounts[0].data,
        [39, 1, 1, 0, 0, 0, 0, 0, 0]
    );
    assert_eq!(
        claim(&[4]).program_result,
        Err(ProgramError::InvalidArgument)
    );
    assert_eq!(
        claim(&[0, 0]).program_result,
        Err(ProgramError::InvalidArgument)
    );
}

#[derive(Accounts)]
pub struct Players<'info> {
    pub alice: Signer<'info>,
    pub bob: Signer<'info>,
}

#[program(max_accounts = 6, sealed)]
pub mod game {
    use super::*;

    #[instruction(discriminator = [2, 254, 0, 127, 31, 32, 128, 255])]
    #[records_mut(Deck.cards, a = alice[first], b = bob[first], c = alice[second], d = bob[second])]
    pub fn rotate(ctx: Ctx<Players>, first: CardId, second: u64) -> ProgramResult {
        core::mem::swap(a, b);
        core::mem::swap(b, c);
        core::mem::swap(c, d);
        Ok(())
    }

    #[instruction(3)]
    #[records(Deck.cards, first = alice[left], again = alice[right], mut out = alice[dest])]
    pub fn copy_pair(ctx: Ctx<Players>, left: u64, right: u64, dest: u64) -> ProgramResult {
        if !core::ptr::eq(first, again) {
            return Err(ProgramError::InvalidArgument);
        }
        *out = *first;
        Ok(())
    }

    #[instruction(4)]
    #[account_key_arg(owner, tag = 5)]
    #[records_mut(Deck.cards, card = arg(owner)[id])]
    pub fn mark(ctx: Ctx<Players>, owner: Address, id: u64) -> ProgramResult {
        if ctx.accounts.alice.key() != &owner {
            return Err(ProgramError::InvalidArgument);
        }
        card.fill(9);
        Ok(())
    }
}

#[test]
fn a_page_run_recovers_full_ids_and_applies_repeated_slots_in_order() {
    let program = Address::new([11; 32]);
    let namespace = Address::new([15; 32]);
    let (number, last_slot) = Deck::index_location(u64::MAX);
    let key = Deck::index_address(&program, &namespace, u64::MAX)
        .unwrap()
        .0;
    let mut bytes = vec![0; Deck::LEN];
    write_header(&mut bytes, Deck::DISC, Deck::VERSION, &Deck::LAYOUT_ID).unwrap();
    let page = AccountFixture::with_data(key, program, 1, bytes).writable();
    let rows = [
        (last_slot, u64::MAX, 1u8),
        (0, u64::MAX - 15, 4),
        (last_slot, u64::MAX, 3),
    ];
    let run = |rows: &[(u8, u64, u8)], number: u64, namespace: &Address, page: &AccountFixture| {
        let mut input = namespace.as_array().to_vec();
        input.extend(number.to_le_bytes());
        for (slot, id, digit) in rows {
            input.push(*slot);
            input.extend(id.to_le_bytes());
            input.push(*digit);
        }
        HopperSvm::new().process_instruction(
            program,
            &input,
            core::slice::from_ref(page),
            |p, views, bytes| {
                let namespace = Address::new(bytes[..32].try_into().unwrap());
                let number = u64::from_le_bytes(bytes[32..40].try_into().unwrap());
                let rows: std::vec::Vec<_> = bytes[40..]
                    .as_chunks::<10>()
                    .0
                    .iter()
                    .map(|r| (r[0], u64::from_le_bytes(r[1..9].try_into().unwrap()), r[9]))
                    .collect();
                Deck::visit_indexed_page_mut(
                    &views[0],
                    p,
                    &namespace,
                    number,
                    &rows,
                    |r| r.0,
                    |id, r, cell| {
                        if id != r.1 {
                            return Err(ProgramError::InvalidArgument);
                        }
                        cell[0] = cell[0] * 10 + r.2;
                        Ok(())
                    },
                )
            },
        )
    };
    let applied = run(&rows, number, &namespace, &page);
    assert_eq!(applied.program_result, Ok(()));
    let mut expected = page.data.clone();
    expected[HEADER_LEN] = 4;
    expected[HEADER_LEN + 4 * usize::from(last_slot)] = 13;
    assert_eq!(applied.resulting_accounts[0].data, expected);
    let read_page = AccountFixture::with_data(key, program, 1, expected);
    let read = HopperSvm::new().process_instruction(program, &[], &[read_page], |p, views, _| {
        let (number, last_slot) = Deck::index_location(u64::MAX);
        let namespace = Address::new([15; 32]);
        Deck::visit_indexed_page(
            &views[0],
            p,
            &namespace,
            number,
            &[(last_slot, 13), (0, 4)],
            |r| r.0,
            |id, r, cell| {
                if (id & 15) as u8 != r.0 || cell[0] != r.1 {
                    return Err(ProgramError::InvalidArgument);
                }
                Ok(())
            },
        )
    });
    assert_eq!(read.program_result, Ok(()));
    let mut invalid = rows;
    invalid[2].0 = 16;
    let refused = run(&invalid, number, &namespace, &page);
    assert_eq!(
        refused.program_result,
        Err(ProgramError::InvalidInstructionData)
    );
    // The direct host harness exposes writes before refusal. The validator test covers rollback.
    assert_eq!(refused.resulting_accounts[0].data[HEADER_LEN], 4);
    assert_eq!(
        refused.resulting_accounts[0].data[HEADER_LEN + 4 * usize::from(last_slot)],
        1
    );
    assert_eq!(
        run(&rows, number, &program, &page).program_result,
        Err(ProgramError::InvalidSeeds)
    );
    assert_eq!(
        run(&rows, number + 1, &namespace, &page).program_result,
        Err(ProgramError::InvalidInstructionData)
    );
    assert_eq!(
        run(&[], number, &namespace, &page).program_result,
        Err(ProgramError::InvalidInstructionData)
    );
    let readonly = AccountFixture::with_data(key, program, 1, page.data.clone());
    assert!(run(&rows, number, &namespace, &readonly)
        .program_result
        .is_err());
    let foreign = AccountFixture::with_data(key, namespace, 1, page.data.clone()).writable();
    assert_eq!(
        run(&rows, number, &namespace, &foreign).program_result,
        Err(ProgramError::IncorrectProgramId)
    );
    let mut bad_header = page.clone();
    bad_header.data[4] ^= 1;
    assert_eq!(
        run(&rows, number, &namespace, &bad_header).program_result,
        Err(ProgramError::InvalidAccountData)
    );
}

#[test]
fn two_namespaces_can_use_the_same_ids_and_rotate_opaque_records() {
    assert_eq!(
        game::__HOPPER_INSTRUCTION_DESCRIPTORS[0].args[0].canonical_type,
        "u64"
    );
    let program = Address::new([9; 32]);
    let players = [Address::new([1; 32]), Address::new([2; 32])];
    let signer = |address| AccountFixture::new(address, Address::new([0; 32]), 1, 0).signer();
    let page = |ns: &Address, first: u64, second: u64, mark: u8| {
        let key = Deck::index_address(&program, ns, first).unwrap().0;
        let mut bytes = vec![0; Deck::LEN];
        write_header(&mut bytes, Deck::DISC, Deck::VERSION, &Deck::LAYOUT_ID).unwrap();
        let offset = |id| HEADER_LEN + 4 * Deck::index_location(id).1 as usize;
        bytes[offset(first)..offset(first) + 4].fill(mark);
        bytes[offset(second)..offset(second) + 4].fill(mark + 2);
        AccountFixture::with_data(key, program, 1, bytes).writable()
    };
    let accounts = [
        signer(players[0]),
        signer(players[1]),
        page(&players[0], 12, 1, 3),
        page(&players[1], 12, 1, 4),
    ];
    let run = |second: u64| {
        let data = [
            &[2, 254, 0, 127, 31, 32, 128, 255][..],
            &12u64.to_le_bytes(),
            &second.to_le_bytes(),
        ]
        .concat();
        HopperSvm::new().process_instruction(program, &data, &accounts, |id, views, bytes| {
            game::process_instruction(&mut Context::new(id, views, bytes))
        })
    };
    let result = run(1);
    assert_eq!(result.program_result, Ok(()));
    for (i, (first, second)) in [(4, 6), (5, 3)].into_iter().enumerate() {
        let mut expected = accounts[i + 2].data.clone();
        expected[HEADER_LEN + 48..HEADER_LEN + 52].fill(first);
        expected[HEADER_LEN + 4..HEADER_LEN + 8].fill(second);
        assert_eq!(result.resulting_accounts[i + 2].data, expected);
    }
    let rejected = run(12);
    assert_eq!(rejected.program_result, Err(ProgramError::InvalidArgument));
    assert_eq!(rejected.resulting_accounts, accounts);

    // Two shared names refer to the very same bytes on a page also borrowed
    // for a distinct mutable record. The output and input pages are identical.
    let copy = |dest: u64| {
        let bytes = [
            &[3][..],
            &12u64.to_le_bytes(),
            &12u64.to_le_bytes(),
            &dest.to_le_bytes(),
        ]
        .concat();
        HopperSvm::new().process_instruction(program, &bytes, &accounts[..3], |id, views, data| {
            game::process_instruction(&mut Context::new(id, views, data))
        })
    };
    let copied = copy(1);
    assert_eq!(copied.program_result, Ok(()));
    let mut wanted = accounts[2].data.clone();
    wanted[HEADER_LEN + 4..HEADER_LEN + 8].fill(3);
    assert_eq!(copied.resulting_accounts[2].data, wanted);
    let overlapping = copy(12);
    assert_eq!(
        overlapping.program_result,
        Err(ProgramError::InvalidArgument)
    );
    assert_eq!(overlapping.resulting_accounts, accounts[..3]);

    let mark = |owner: &Address, page: usize| {
        let data = [&[4u8][..], owner.as_ref(), &12u64.to_le_bytes()].concat();
        let inputs = [
            accounts[0].clone(),
            accounts[1].clone(),
            accounts[page].clone(),
        ];
        HopperSvm::new().process_instruction(program, &data, &inputs, |id, views, bytes| {
            game::process_instruction(&mut Context::new(id, views, bytes))
        })
    };
    let own = mark(&players[0], 2);
    assert_eq!(own.program_result, Ok(()));
    assert_eq!(
        &own.resulting_accounts[2].data[HEADER_LEN + 48..HEADER_LEN + 52],
        &[9; 4]
    );
    assert_eq!(
        mark(&players[1], 2).program_result,
        Err(ProgramError::InvalidSeeds)
    );
    let other = mark(&players[1], 3);
    assert_eq!(other.program_result, Err(ProgramError::InvalidArgument));
    assert_eq!(other.resulting_accounts[2].data, accounts[3].data);

    let packed = |selector: u8, page: usize, trailing: bool| {
        let data = [&[5, selector][..], &12u64.to_le_bytes()].concat();
        let mut inputs = vec![
            accounts[0].clone(),
            accounts[1].clone(),
            accounts[page].clone(),
        ];
        if trailing {
            inputs.push(accounts[0].clone());
        }
        HopperSvm::new().process_instruction(program, &data, &inputs, |id, views, wire| {
            let mut ctx = Context::new(id, views, wire);
            let result = game::process_instruction(&mut ctx);
            assert_eq!(ctx.num_accounts(), views.len());
            result
        })
    };
    assert_eq!(
        packed(1, 2, false).resulting_accounts[2].data,
        own.resulting_accounts[2].data
    );
    assert_eq!(packed(0, 2, true).program_result, Ok(()));
    assert_eq!(
        packed(0, 3, true).program_result,
        Err(ProgramError::InvalidSeeds)
    );
    assert_eq!(
        packed(2, 3, false).program_result,
        Err(ProgramError::InvalidArgument)
    );
    assert_eq!(
        packed(9, 2, false).program_result,
        Err(ProgramError::NotEnoughAccountKeys)
    );
}
