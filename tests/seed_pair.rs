#![cfg(all(feature = "proc-macros", not(feature = "legacy-disc-5d")))]

use hopper::hopper_runtime::layout::{
    check_stored_seed, check_stored_seed_reread, read_seed_pair, write_created_seeded_header,
    LayoutContract, LayoutInfo, SeedPair,
};
use hopper::hopper_schema::identify_account;
use hopper::manifest::LayoutDescriptor;
use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm};

#[account(tag9, seeds = [b"bid", market: Address, sequence: u64], seed_pair = price)]
pub struct Bid {
    pub filled: u8,
}

#[account(tag9, seeds = [b"bid", market: Address, sequence: u64], seed_pair = reserve)]
pub struct Other {
    pub filled: u8,
}

const START: usize = Bid::SEEDS_OFFSET - SeedPair::SHORT;

fn bid(pair: SeedPair) -> std::vec::Vec<u8> {
    let block = START + pair.len_bytes();
    let mut data = vec![0; block + Bid::SEEDS_LEN];
    write_created_seeded_header::<Bid>(&mut data).unwrap();
    data[block..block + 32].fill(7);
    data[block + 32] = 254;
    pair.encode(&mut data[START..block]).unwrap();
    data
}

#[test]
fn pairs_round_trip_without_loss_or_padding() {
    for seed in [0, 1, 65_535, 65_536, 1 << 63, u64::MAX] {
        for value in [0, 1, 1 << 31, u32::MAX as u64, 1 << 32, u64::MAX] {
            let pair = SeedPair { seed, value };
            let data = bid(pair);
            assert_eq!(read_seed_pair::<Bid>(&data), Ok(pair));
            let width = if seed < 1 << 16 && value < 1 << 32 {
                6
            } else {
                16
            };
            assert_eq!(data.len(), START + width + Bid::SEEDS_LEN);
            for len in 0..=17 {
                if len == width {
                    continue;
                }
                let mut bytes = vec![0x55; len];
                assert_eq!(
                    pair.encode(&mut bytes),
                    Err(ProgramError::AccountDataTooSmall)
                );
                assert!(bytes.iter().all(|&b| b == 0x55));
            }
        }
    }
}

#[test]
fn wire_descriptions_match_every_byte_in_both_forms() {
    let manifests = [Bid::LAYOUT_MANIFEST, BidWide::LAYOUT_MANIFEST];
    assert_ne!(Bid::LAYOUT_ID, BidWide::LAYOUT_ID);
    for (n, seed) in [65535, 65536].into_iter().enumerate() {
        let mut data = bid(SeedPair { seed, value: 123 });
        let m = manifests[n];
        assert_eq!(m.total_size, data.len());
        assert_eq!(m.fields[1].name, "sequence");
        assert_eq!(m.fields[1].offset as usize, START);
        assert_eq!(m.fields[1].size, [2, 8][n]);
        assert_eq!(m.fields[2].name, "price");
        assert_eq!(m.fields[2].size, [4, 8][n]);
        assert_eq!(
            m.fields[2].offset as usize + m.fields[2].size as usize + Bid::SEEDS_LEN,
            data.len()
        );
        assert_eq!(identify_account(&data, &manifests).unwrap().1.name, m.name);
        assert_eq!(m.layout_id, data[1..9]);
        assert!(LayoutInfo::from_data(&data).unwrap().matches::<Bid>());
        assert!(!Other::validate(&data));
        let descriptor = [Bid::DESCRIPTOR, BidWide::DESCRIPTOR][n].expect_owned_by([1; 32]);
        assert!(descriptor
            .check_decodable(&[1; 32], &data, descriptor.fingerprint)
            .is_ok());
        for i in 0..9 {
            for bit in 0..8 {
                data[i] ^= 1 << bit;
                assert_eq!(
                    Bid::validate_header(&data),
                    Err(ProgramError::InvalidAccountData)
                );
                assert!(!LayoutInfo::from_data(&data).unwrap().matches::<Bid>());
                assert!(identify_account(&data, &manifests).is_none());
                data[i] ^= 1 << bit;
            }
        }
        for len in 0..=BidWide::LEN + 1 {
            if len == data.len() {
                continue;
            }
            let mut wrong = data.clone();
            wrong.resize(len, 0);
            assert!(!Bid::validate(&wrong));
            assert!(!LayoutInfo::from_data(&wrong).is_some_and(|info| info.matches::<Bid>()));
        }
        assert_eq!(m.fields[3].offset as usize, data.len() - Bid::SEEDS_LEN);
        assert_eq!(m.fields[4].offset as usize, data.len() - 1);
        for cut in START..data.len() {
            let mut regrown = data.clone();
            regrown[cut..].fill(0);
            assert_eq!(
                read_seed_pair::<Bid>(&regrown),
                Err(ProgramError::InvalidSeeds)
            );
        }
        *data.last_mut().unwrap() = 0;
        assert_eq!(
            read_seed_pair::<Bid>(&data),
            Err(ProgramError::InvalidSeeds)
        );
    }
}

fn exercise<'a>(
    program: &'a Address,
    accounts: &'a [AccountView<'a>],
    ix: &'a [u8],
) -> ProgramResult {
    let account = &accounts[0];
    let seed = u64::from_le_bytes(ix.try_into().unwrap());
    let expected = SeedPair { seed, value: 101 };
    let wrong = seed ^ (1 << 48);
    assert_eq!(account.stored_seeds::<Bid>()?.market.as_array(), &[7; 32]);
    check_stored_seed::<Bid>(account, 1, &[7; 32])?;
    assert_eq!(
        check_stored_seed::<Bid>(account, 1, &[8; 32]),
        Err(ProgramError::InvalidSeeds)
    );
    for compare in [check_stored_seed::<Bid>, check_stored_seed_reread::<Bid>] {
        compare(account, 2, &seed.to_le_bytes())?;
        assert_eq!(
            compare(account, 2, &wrong.to_le_bytes()),
            Err(ProgramError::InvalidSeeds)
        );
        assert_eq!(
            compare(account, 2, &seed.to_le_bytes()[..2]),
            Err(ProgramError::InvalidSeeds)
        );
    }
    {
        let state = State::<Bid>::try_new(account, program)?;
        assert_eq!(state.seed_pair()?, expected);
        assert!(StateMut::<Bid>::try_new(account, program).is_err());
    }
    let mut state = StateMut::<Bid>::try_new(account, program)?;
    assert_eq!(state.seeds()?.bump, 254);
    assert_eq!(state.seed_pair()?, expected);
    assert!(state.tail().is_empty());
    assert!(state.tail_mut().is_empty());
    assert_eq!(
        state.resize(BidWide::LEN + 1),
        Err(ProgramError::InvalidRealloc)
    );
    assert!(account.try_borrow().is_err());
    assert!(StateMut::<Bid>::try_new(account, program).is_err());
    *state = Bid { filled: 1 };
    assert_eq!(state.seed_pair()?, expected);
    Ok(())
}

#[test]
fn the_pair_survives_replacement_and_cannot_be_reached_through_tail_mut() {
    let program = Address::new_from_array([7; 32]);
    for seed in [17, 1 << 48] {
        let mut data = bid(SeedPair { seed, value: 101 });
        let account = AccountFixture::with_data(
            Address::new_from_array([4; 32]),
            program,
            2_000_000,
            data.clone(),
        )
        .writable();
        let result = HopperSvm::new().process_instruction(
            program,
            &seed.to_le_bytes(),
            &[account],
            exercise,
        );
        assert_eq!(result.program_result, Ok(()));
        data[9] = 1;
        assert_eq!(result.resulting_accounts[0].data, data);
    }
}
