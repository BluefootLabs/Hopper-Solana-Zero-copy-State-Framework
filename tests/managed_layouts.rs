#![cfg(all(feature = "proc-macros", not(feature = "legacy-disc-5d")))]
//! Layouts that name no storage form.
//!
//! With managed layouts the declarations below are what 0.6 took: a
//! struct, its seeds, nothing about headers or tags. These tests hold the
//! form each one gets, the address a client derives for the one that
//! stores nothing, and that the program takes that address and no other.

use hopper::managed::{account, Accounts};
use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm, ProcessResult};

pub const SEED: &[u8] = b"tally";
pub const WORD: &[u8] = b"hold";

/// A bump and a count. No seed is stored, so every load hashes the
/// address.
#[account(discriminator = 1)]
pub struct Tally {
    #[bump]
    pub bump: u8,
    pub count: u64,
}

/// The keeper is stored outside the mutable body.
#[account(seeds = [WORD, keeper: Address], any_bump)]
pub struct Hold {
    pub lamports: u64,
}

/// An existing declaration outside managed storage.
#[hopper::account(seeds = [WORD, keeper: Address], any_bump)]
pub struct Kept {
    pub lamports: u64,
}

#[derive(Accounts)]
pub struct Count<'info> {
    pub keeper: Signer<'info>,
    #[account(seeds = [SEED, keeper], bump = stored)]
    pub tally: StateMut<'info, Tally>,
}

#[derive(Accounts)]
pub struct Fill<'info> {
    pub keeper: Signer<'info>,
    #[account(seeds = [WORD, keeper])]
    pub hold: StateMut<'info, Hold>,
}

#[derive(Accounts)]
pub struct Inspect<'info> {
    pub hold: State<'info, Hold>,
}

#[program(entrypoint = false)]
mod tally_program {
    use super::*;

    #[instruction(0)]
    pub fn count(ctx: Ctx<Count>) -> ProgramResult {
        ctx.accounts.tally.count.checked_add_assign(1)
    }

    #[instruction(2)]
    pub fn inspect(_ctx: Ctx<Inspect>) -> ProgramResult {
        Ok(())
    }

    #[instruction(1)]
    pub fn fill(ctx: Ctx<Fill>) -> ProgramResult {
        ctx.accounts.hold.lamports.checked_add_assign(1)
    }
}

const PROGRAM_ID: Address = Address::new_from_array([9u8; 32]);
const KEEPER: Address = Address::new_from_array([1u8; 32]);
const SYSTEM: Address = Address::new_from_array([0u8; 32]);

fn drive<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    let mut ctx = Context::new(program_id, accounts, instruction_data);
    tally_program::process_instruction(&mut ctx)
}

/// The first seed a client is told to use: the word and the fingerprint.
fn bound_word() -> std::vec::Vec<u8> {
    [SEED, &Tally::LAYOUT_ID[..]].concat()
}

fn count_at(first_seed: &[u8]) -> ProcessResult {
    let (address, bump) =
        hopper::pda::find_program_address(&[first_seed, KEEPER.as_array()], &PROGRAM_ID);
    let mut data = vec![0u8; Tally::LEN];
    data[0] = bump;
    let accounts = [
        AccountFixture::new(KEEPER, SYSTEM, 1_000_000, 0).signer(),
        AccountFixture::with_data(address, PROGRAM_ID, 1_000_000, data).writable(),
    ];
    HopperSvm::new().process_instruction(PROGRAM_ID, &[0], &accounts, drive)
}

#[test]
fn each_declaration_gets_the_smallest_form_that_keeps_what_it_declares() {
    // A bump and a count, and nothing that names the layout.
    let tally = Tally::LAYOUT_MANIFEST;
    assert_eq!(
        (Tally::LEN, tally.header_len(), tally.final_tag()),
        (9, 0, None)
    );

    // A count, the stored keeper and the final tag.
    let hold = Hold::LAYOUT_MANIFEST;
    assert_eq!((Hold::LEN, hold.header_len()), (41, 0));
    assert!(hold.final_tag().is_some());

    // Sixteen header bytes, the count, the keeper and the bump.
    let kept = Kept::LAYOUT_MANIFEST;
    assert_eq!(
        (Kept::LEN, kept.header_len(), kept.final_tag()),
        (57, 16, None)
    );
}

#[test]
fn a_client_is_told_the_seed_that_carries_the_fingerprint() {
    let mut recipes = std::collections::BTreeMap::new();
    tally_program::__hopper_visit_address_recipes(&mut |instruction, recipe| {
        let pda: serde_json::Value = serde_json::from_str(recipe).unwrap();
        recipes.insert((instruction, pda["role"].as_str().unwrap().to_owned()), pda);
    });
    assert_eq!(
        recipes[&("count", "tally".to_owned())]["seeds"],
        serde_json::json!([{"bytes": bound_word()}, {"account": "keeper"}])
    );
    // The generated recipe and the stored-seed checks must use the same prefix.
    assert_eq!(
        recipes[&("fill", "hold".to_owned())]["seeds"],
        serde_json::json!([{"bytes": Hold::BOUND_SEED}, {"account": "keeper"}])
    );
}

#[test]
fn the_program_takes_the_bound_address_and_no_other() {
    let bound = count_at(&bound_word());
    assert_eq!(bound.program_result, Ok(()));
    assert_eq!(&bound.resulting_accounts[1].data[1..9], &1u64.to_le_bytes());

    // The address the same seeds gave before the fingerprint joined them.
    let plain = count_at(SEED);
    assert!(plain.program_result.is_err(), "{:?}", plain.program_result);
    assert_eq!(&plain.resulting_accounts[1].data[1..9], &0u64.to_le_bytes());
}

use hopper::hopper_runtime::layout::{write_created_header, write_seed_bump, SeedPair};
use hopper::migration::SignerTail;

#[account(discriminator = 2, version = 3)]
pub struct Tagged {
    pub value: u64,
}

#[account(discriminator = 5, version = 3)]
pub struct Reserved {
    pub value: u64,
}

/// A number too large to share a byte with the version.
#[account(discriminator = 80)]
pub struct Numbered {
    pub value: u64,
}

/// No number written. The first non-zero ID byte stands in for one.
#[account]
pub struct Plain {
    pub value: u64,
}

#[account(seed_pair = amount, keep_bump, seeds = [b"order", keeper: Address, id: u64], any_bump)]
pub struct Order {
    pub filled: u8,
}

#[hopper::account(tag0, seeds = [Hold::BOUND_SEED, keeper: Address], any_bump)]
pub struct Expanded {
    pub lamports: u64,
    #[check(value <= 10)]
    pub tier: u8,
}

mod different_writer {
    use super::{Address, WORD};

    #[hopper::managed::account(seeds = [WORD, keeper: Address], any_bump)]
    pub struct Hold {
        pub claimed: u64,
    }
}

type Changed = SignerTail<Expanded, { Hold::LEN }, 2>;

fn origin<'a>(
    program: &'a Address,
    accounts: &'a [AccountView<'a>],
    ix: &'a [u8],
) -> ProgramResult {
    let a = &accounts[0];
    match ix[0] {
        0 => Hold::verify_origin(a, program, ix[1]),
        1 => Order::verify_origin(a, program, ix[1]),
        2 => Changed::migrate_from_origin::<Hold>(a, &accounts[1], program, ix[1], |old| {
            Ok(Expanded {
                lamports: old.lamports,
                tier: ix[2],
            })
        }),
        3 => {
            let _held = a.try_borrow_mut()?;
            Hold::verify_origin(a, program, ix[1])
        }
        4 => Changed::read(a, &accounts[1], program, |v| {
            assert_eq!(v.lamports.get(), u64::MAX);
            assert_eq!(v.tier, ix[2]);
            Ok(())
        }),
        5 => {
            let expected = a.try_borrow()?.to_vec();
            let err = Changed::migrate_from_origin::<Hold>(a, &accounts[1], program, ix[1], |_| {
                Err(ProgramError::Custom(17))
            });
            assert_eq!(err, Err(ProgramError::Custom(17)));
            assert_eq!(&*a.try_borrow()?, expected);
            Ok(())
        }
        6 => different_writer::Hold::verify_origin(a, program, ix[1]),
        7 => Canonical::verify_origin(a, program, ix[1]),
        _ => unreachable!(),
    }
}

fn run(ix: &[u8], accounts: &[AccountFixture]) -> ProcessResult {
    HopperSvm::new().process_instruction(PROGRAM_ID, ix, accounts, origin)
}

fn hold() -> (AccountFixture, u8) {
    let (address, bump) =
        hopper::pda::find_program_address(&[Hold::BOUND_SEED, KEEPER.as_array()], &PROGRAM_ID);
    let mut data = vec![0; Hold::LEN];
    write_created_header::<Hold>(&mut data).unwrap();
    data[..8].copy_from_slice(&u64::MAX.to_le_bytes());
    data[Hold::SEEDS_OFFSET..Hold::SEEDS_OFFSET + 32].copy_from_slice(KEEPER.as_array());
    (
        AccountFixture::with_data(address, PROGRAM_ID, 1_000_000, data).writable(),
        bump,
    )
}

#[account(seeds = [WORD, keeper: Address])]
pub struct Canonical {
    pub value: u64,
}

#[test]
fn an_off_curve_match_still_needs_the_canonical_bump() {
    let seeds: &[&[u8]] = &[Canonical::BOUND_SEED, KEEPER.as_array()];
    let (address, bump) = hopper::pda::find_program_address(seeds, &PROGRAM_ID);
    let check = |key, nonce| {
        let mut data = vec![0; Canonical::LEN];
        write_created_header::<Canonical>(&mut data).unwrap();
        write_seed_bump::<Canonical>(&mut data, Some(nonce)).unwrap();
        data[Canonical::SEEDS_OFFSET..Canonical::SEEDS_OFFSET + 32]
            .copy_from_slice(KEEPER.as_array());
        let account = AccountFixture::with_data(key, PROGRAM_ID, 1_000_000, data);
        run(&[7, nonce], &[account]).program_result
    };
    assert_eq!(check(address, bump), Ok(()));
    let (other, lower) = (1..bump)
        .rev()
        .find_map(|candidate| {
            let recipe: &[&[u8]] = &[seeds[0], seeds[1], &[candidate]];
            hopper::pda::create_program_address(recipe, &PROGRAM_ID)
                .ok()
                .map(|key| (key, candidate))
        })
        .unwrap();
    assert_eq!(check(other, lower), Err(ProgramError::InvalidSeeds));
}

#[test]
fn full_id_is_checked_without_the_original_signer_account() {
    assert_eq!(Tagged::LEN, 17);
    // The reserved pair cannot use the packed byte. It keeps a byte for
    // each number in eleven, like a number above seven and none at all.
    assert_eq!(Reserved::LEN, 19);
    assert_eq!(Numbered::LEN, 19);
    assert_eq!(Plain::LEN, 19);
    for (manifest, disc) in [
        (Numbered::LAYOUT_MANIFEST, Numbered::DISC),
        (Plain::LAYOUT_MANIFEST, Plain::DISC),
    ] {
        assert_eq!(manifest.header_len(), 11);
        let mut data = vec![0u8; 19];
        hopper::layout::init_header::<Numbered>(&mut data).unwrap();
        assert_eq!(data[0], 80);
        assert_ne!(disc, 0);
    }
    let mut data = vec![0u8; Numbered::LEN];
    hopper::layout::init_header::<Numbered>(&mut data).unwrap();
    assert_eq!(&data[..3], &[80, 1, 1]);
    assert_eq!(&data[3..11], &Numbered::LAYOUT_ID);
    let check = |data: &[u8]| {
        hopper::hopper_runtime::layout::check_header11(
            data,
            Numbered::DISC,
            Numbered::VERSION,
            &Numbered::LAYOUT_ID,
            1,
        )
    };
    assert_eq!(check(&data), Ok(()));
    data[10] ^= 1;
    assert!(check(&data).is_err());
    let (a, bump) = hold();
    let proof = |account: AccountFixture| run(&[0, bump], &[account]).program_result;
    proof(a.clone()).unwrap();
    for bit in 0..64 {
        let mut seed = Hold::BOUND_SEED.to_vec();
        seed[WORD.len() + bit / 8] ^= 1 << (bit % 8);
        let mut other = a.clone();
        other.address =
            hopper::pda::find_program_address(&[&seed, KEEPER.as_array()], &PROGRAM_ID).0;
        assert!(proof(other).is_err());
    }
    let mut other = a.clone();
    other.owner = SYSTEM;
    assert!(proof(other).is_err());
    for pos in [Hold::SEEDS_OFFSET, Hold::LEN - 1] {
        let mut other = a.clone();
        other.data[pos] ^= 1;
        assert!(proof(other).is_err());
    }
    for ix in [[3, bump], [0, 0], [0, bump.wrapping_sub(1)]] {
        assert!(run(&ix, std::slice::from_ref(&a)).program_result.is_err());
    }
}

#[test]
fn the_origin_proof_uses_the_full_width_number_at_both_pair_widths() {
    for id in [1, u64::MAX] {
        let pair = SeedPair { seed: id, value: 1 };
        let (address, bump) = hopper::pda::find_program_address(
            &[Order::BOUND_SEED, KEEPER.as_array(), &id.to_le_bytes()],
            &PROGRAM_ID,
        );
        let start = Order::SEEDS_OFFSET - SeedPair::SHORT;
        let end = start + pair.len_bytes();
        let mut data = vec![0; Order::LEN + pair.len_bytes() - SeedPair::SHORT];
        pair.encode(&mut data[start..end]).unwrap();
        data[end..end + 32].copy_from_slice(KEEPER.as_array());
        write_created_header::<Order>(&mut data).unwrap();
        write_seed_bump::<Order>(&mut data, Some(bump)).unwrap();
        let account = AccountFixture::with_data(address, PROGRAM_ID, 1_000_000, data);
        run(&[1, bump], std::slice::from_ref(&account))
            .program_result
            .unwrap();
        for index in [start, end, account.data.len() - 2, account.data.len() - 1] {
            let mut changed = account.clone();
            changed.data[index] ^= 1;
            assert!(run(&[1, bump], &[changed]).program_result.is_err());
        }
    }
}

#[test]
fn migration_checks_the_source_address_before_writing_the_next_id() {
    let (a, bump) = hold();
    let signer = AccountFixture::new(KEEPER, SYSTEM, 1_000_000, 0);
    let mut pair = [a.clone(), signer.clone()];
    assert!(run(&[2, bump, 3], &pair).program_result.is_err());
    pair[1] = signer.signer();
    run(&[5, bump], &pair).program_result.unwrap();
    for ix in [[2, 0, 3], [2, bump, 11]] {
        let err = run(&ix, &pair);
        assert!(err.program_result.is_err());
        assert_eq!(err.resulting_accounts[0].data, a.data);
    }
    pair[0].address = hopper::pda::find_program_address(&[WORD, KEEPER.as_array()], &PROGRAM_ID).0;
    assert!(run(&[2, bump, 3], &pair).program_result.is_err());
    pair[0] = a.clone();
    let migrated = run(&[2, bump, 3], &pair);
    migrated.program_result.unwrap();
    let after = migrated.resulting_accounts;
    assert_eq!(after[0].address, a.address);
    assert_eq!(after[0].lamports, a.lamports);
    assert_eq!(after[0].data.len(), a.data.len());
    assert_eq!(&after[0].data[31..39], Expanded::LAYOUT_ID);
    run(&[4, bump, 3], &after).program_result.unwrap();
    assert!(run(&[2, bump, 3], &after).program_result.is_err());
}

#[test]
fn two_real_writers_with_the_same_tag_cannot_exchange_origin_proofs() {
    type Other = different_writer::Hold;
    assert_ne!(Hold::LAYOUT_ID, Other::LAYOUT_ID);
    assert_eq!(
        Hold::LAYOUT_MANIFEST.final_tag(),
        Other::LAYOUT_MANIFEST.final_tag()
    );
    let (a, bump) = hold();
    let mut other = a.clone();
    let (key, nonce) =
        hopper::pda::find_program_address(&[Other::BOUND_SEED, KEEPER.as_array()], &PROGRAM_ID);
    other.address = key;
    write_created_header::<Other>(&mut other.data).unwrap();
    assert_eq!(a.data, other.data);
    for (account, correct, wrong, bump) in [(a, 0, 6, bump), (other, 6, 0, nonce)] {
        let accounts = [account];
        run(&[correct, bump], &accounts).program_result.unwrap();
        assert!(run(&[wrong, bump], &accounts).program_result.is_err());
    }
}
