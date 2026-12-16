#![cfg(feature = "proc-macros")]

use hopper::hopper_runtime::layout::{
    check_packed_header, layouts_never_alias, read_layout_epoch, write_created_seeded_header,
    LayoutContract, LayoutInfo, StoredBump,
};
use hopper::hopper_schema::{
    decode_layout_header, identify_account, is_backward_readable, SchemaExport,
};
use hopper::manifest::LayoutDescriptor;
use hopper::prelude::*;

#[account(fixed_header, discriminator = 41)]
pub struct Ledger {
    #[bump]
    pub bump: u8,
    pub total: u64,
}

mod old {
    use super::*;
    #[account(header11, discriminator = 41)]
    pub struct Ledger {
        #[bump]
        pub bump: u8,
        pub total: u64,
    }
}

#[account(fixed_header, version = 63, discriminator = 41)]
pub struct Last {
    pub flag: u8,
}

#[account(fixed_header, version = 64, discriminator = 41)]
pub struct FirstWide {
    pub flag: u8,
}

#[account(fixed_header, version = 255, discriminator = 41)]
pub struct LastWide {
    pub flag: u8,
}

#[account(header12, version = 65, discriminator = 41)]
pub struct SamePrefix {
    pub flag: u8,
}

#[account(fixed_header, seeds = [b"vault", owner: Address], any_bump)]
pub struct Vault {
    pub balance: u64,
}

mod packed {
    use super::*;

    #[account(tag9, seeds = [b"vault", owner: Address], any_bump)]
    pub struct Vault {
        pub balance: u64,
    }
}

#[account(tag9, discriminator = 1)]
pub struct Tagged {
    #[bump]
    pub bump: u8,
    pub total: u64,
}

#[account(tag9, discriminator = 7, version = 7)]
pub struct HighTag {
    pub value: u8,
}

#[account(fixed_header, discriminator = 73)]
pub struct Literal {
    pub value: u8,
}

#[test]
fn only_the_reserved_tag_can_name_a_seed_block() {
    use packed::Vault as V;
    let m = V::LAYOUT_MANIFEST;
    let owner = [3; 32];
    let expected = V::DESCRIPTOR.expect_owned_by(owner);
    assert_eq!((V::LEN, V::INIT_SPACE, V::SEEDS_OFFSET), (50, 50, 17));
    assert_eq!(V::DESCRIPTOR.body_offset, 9);
    assert_eq!(m.initial_tag(), 0x5d);
    assert_ne!(V::LAYOUT_ID, Vault::LAYOUT_ID);
    assert!(!is_backward_readable(&m, &Vault::LAYOUT_MANIFEST));
    assert!(!layouts_never_alias::<V, Vault>());
    assert!(layouts_never_alias::<V, Tagged>());
    let mut data = [0xab; V::LEN];
    write_created_seeded_header::<V>(&mut data).unwrap();
    assert_eq!(&data[..9], &m.header_prefix()[..9]);
    assert_eq!(&data[1..9], &V::LAYOUT_ID);
    assert_eq!(&data[9..], &[0xab; 41]);
    assert_eq!(read_layout_epoch::<V>(&data), Some(1));
    assert!(!expected
        .check_decodable(&[0; 32], &data, expected.fingerprint)
        .is_ok());
    for len in 0..V::LEN {
        assert_eq!(
            V::validate_header(&data[..len]),
            Err(ProgramError::AccountDataTooSmall)
        );
    }
    for tag in 0..=u8::MAX {
        data[0] = tag;
        let valid = tag == 0x5d;
        assert_eq!(V::validate_header(&data).is_ok(), valid);
        assert_eq!(V::check_disc(&data).is_ok(), valid);
        assert_eq!(V::check_version(&data).is_ok(), valid);
        assert_eq!(LayoutInfo::from_data(&data).unwrap().matches::<V>(), valid);
        assert_eq!(
            expected
                .check_decodable(&owner, &data, expected.fingerprint)
                .is_ok(),
            valid
        );
        assert_eq!(decode_layout_header(&data, &m).is_some(), valid);
        assert_eq!(identify_account(&data, &[m]).is_some(), valid);
    }
    data[0] = 0x5d;
    for i in 1..9 {
        for bit in 0..8 {
            data[i] ^= 1 << bit;
            assert_eq!(
                V::validate_header(&data),
                Err(ProgramError::InvalidAccountData)
            );
            assert!(!expected
                .check_decodable(&owner, &data, expected.fingerprint)
                .is_ok());
            assert!(identify_account(&data, &[m]).is_none());
            data[i] ^= 1 << bit;
        }
    }
    let mut previous = [0; Vault::LEN];
    write_created_seeded_header::<Vault>(&mut previous).unwrap();
    assert!(Vault::validate_header(&previous).is_ok());
    assert!(V::validate_header(&previous).is_err());
    assert!(Vault::validate_header(&data).is_err());
}

#[test]
fn single_field_checks_use_the_wire_format() {
    for tag in 0..=u8::MAX {
        assert_eq!(Tagged::check_disc(&[tag]).is_ok(), tag & 7 == 1);
        assert_eq!(Tagged::check_version(&[tag]).is_ok(), (tag >> 3) & 7 == 1);
        assert_eq!(Ledger::check_version(&[41, tag]).is_ok(), tag & 63 == 1);
        assert_eq!(old::Ledger::check_version(&[41, tag]).is_ok(), tag == 1);
    }
    assert!(Tagged::check_disc(&[]).is_err());
    assert!(Tagged::check_version(&[]).is_err());
    assert!(Ledger::check_version(&[41]).is_err());
}

#[test]
fn tagged_identity_and_body_are_independent() {
    let m = Tagged::LAYOUT_MANIFEST;
    assert_eq!((Tagged::LEN, Tagged::INIT_SPACE), (18, 18));
    assert_eq!(Tagged::DESCRIPTOR.body_offset, 9);
    assert_eq!(<Tagged as SchemaExport>::descriptor().min_size, 18);
    assert_eq!(<Tagged as StoredBump>::BUMP_ABS_OFFSET, 9);
    assert_eq!(Tagged::TOTAL_ABS_OFFSET, 10);
    assert_eq!(
        (m.header_len(), m.layout_id_offset(), m.initial_tag()),
        (9, 1, 0x49)
    );
    assert!(!layouts_never_alias::<Tagged, Literal>());
    assert!(layouts_never_alias::<Tagged, HighTag>());
    assert!(!is_backward_readable(&m, &Ledger::LAYOUT_MANIFEST));
    let mut data = [0xab; Tagged::LEN];
    let owner = [3; 32];
    let expected = Tagged::DESCRIPTOR.expect_owned_by(owner);
    for len in 0..9 {
        assert_eq!(
            Tagged::write_init_header(&mut data[..len]),
            Err(ProgramError::AccountDataTooSmall)
        );
        assert_eq!(data, [0xab; Tagged::LEN]);
    }
    Tagged::write_init_header(&mut data).unwrap();
    assert_eq!(&data[..9], &m.header_prefix()[..9]);
    assert_eq!(&data[1..9], &Tagged::LAYOUT_ID);
    assert_eq!(&data[9..], &[0xab; 9]);
    assert!(!expected
        .check_decodable(&[0; 32], &data, expected.fingerprint)
        .is_ok());
    for len in 0..Tagged::LEN {
        assert_eq!(
            Tagged::validate_header(&data[..len]),
            Err(ProgramError::AccountDataTooSmall)
        );
        if let Some(info) = LayoutInfo::from_data(&data[..len]) {
            assert!(!info.matches::<Tagged>());
        }
    }
    for tag in 0..=u8::MAX {
        data[0] = tag;
        let valid = matches!(tag, 9 | 73);
        assert_eq!(Tagged::validate_header(&data).is_ok(), valid);
        assert_eq!(
            LayoutInfo::from_data(&data).unwrap().matches::<Tagged>(),
            valid
        );
        assert_eq!(
            expected
                .check_decodable(&owner, &data, expected.fingerprint)
                .is_ok(),
            valid
        );
        assert_eq!(
            read_layout_epoch::<Tagged>(&data),
            Some(u32::from(tag >> 6))
        );
        assert_eq!(decode_layout_header(&data, &m).is_some(), tag & 63 == 9);
        if valid {
            assert_eq!(
                identify_account(&data, &[Literal::LAYOUT_MANIFEST, m])
                    .unwrap()
                    .0,
                1
            );
        }
    }
    data[0] = m.initial_tag();
    for offset in 1..9 {
        for bit in 0..8 {
            data[offset] ^= 1 << bit;
            assert_eq!(
                Tagged::validate_header(&data),
                Err(ProgramError::InvalidAccountData)
            );
            assert!(!expected
                .check_decodable(&owner, &data, expected.fingerprint)
                .is_ok());
            assert!(identify_account(&data, &[m]).is_none());
            assert!(!LayoutInfo::from_data(&data).unwrap().matches::<Tagged>());
            data[offset] ^= 1 << bit;
        }
    }
    let mut small = [0; HighTag::LEN];
    HighTag::write_init_header(&mut small).unwrap();
    assert_eq!((HighTag::LEN, small[0]), (10, 127));
    HighTag::validate_header(&small).unwrap();
}

#[test]
fn the_body_moves_without_changing_the_fingerprint_width() {
    assert_eq!(Ledger::LEN, 19);
    assert_eq!(Ledger::INIT_SPACE, 19);
    assert_eq!(Ledger::DESCRIPTOR.body_offset, 10);
    assert_eq!(Ledger::DESCRIPTOR.min_size, 19);
    assert_eq!(<Ledger as SchemaExport>::descriptor().body_offset, 10);
    assert_eq!(<Ledger as StoredBump>::BUMP_ABS_OFFSET, 10);
    assert_eq!(Ledger::TOTAL_ABS_OFFSET, 11);
    assert_ne!(Ledger::LAYOUT_ID, old::Ledger::LAYOUT_ID);
    assert!(!is_backward_readable(
        &old::Ledger::LAYOUT_MANIFEST,
        &Ledger::LAYOUT_MANIFEST
    ));
    let mut storage = [0xeb; Ledger::LEN + 2];
    let data = &mut storage[1..=Ledger::LEN];
    Ledger::write_init_header(data).unwrap();
    assert_eq!(&data[..2], &[41, 65]);
    assert_eq!(&data[2..10], &Ledger::LAYOUT_ID);
    assert_eq!(&data[10..], &[0xeb; 9]);
    let manifest = Ledger::LAYOUT_MANIFEST;
    assert_eq!(
        &manifest.header_prefix()[..manifest.header_prefix_len()],
        &data[..10]
    );
    assert!(LayoutInfo::from_data(data).unwrap().matches::<Ledger>());
    for len in 0..Ledger::LEN {
        assert_eq!(
            Ledger::validate_header(&data[..len]),
            Err(ProgramError::AccountDataTooSmall)
        );
    }
    for byte in 0..10 {
        let mut short = [0xfa; 10];
        assert_eq!(
            Ledger::write_init_header(&mut short[..byte]),
            Err(ProgramError::AccountDataTooSmall)
        );
        assert_eq!(short, [0xfa; 10]);
        for bit in 0..8 {
            data[byte] ^= 1 << bit;
            let legacy = byte == 1 && bit == 6;
            assert_eq!(
                Ledger::validate_header(data),
                if legacy {
                    Ok(())
                } else {
                    Err(ProgramError::InvalidAccountData)
                }
            );
            assert_eq!(
                LayoutInfo::from_data(data).unwrap().matches::<Ledger>(),
                legacy
            );
            data[byte] ^= 1 << bit;
        }
    }
    assert_eq!((storage[0], storage[Ledger::LEN + 1]), (0xeb, 0xeb));
}

#[test]
fn every_version_and_epoch_pair_is_checked() {
    let mut data = [0; Ledger::LEN];
    Ledger::write_init_header(&mut data).unwrap();
    for control in 0..=u8::MAX {
        data[1] = control;
        let epoch = u32::from(control >> 6);
        assert_eq!(read_layout_epoch::<Ledger>(&data), Some(epoch));
        let decoded = decode_layout_header(&data, &Ledger::LAYOUT_MANIFEST);
        assert_eq!(decoded.is_some(), control & 63 == 1);
        if let Some(header) = decoded {
            assert_eq!((header.version, header.schema_epoch), (1, epoch));
        }
        for version in 0..=u8::MAX {
            let valid = version == control & 63 && epoch <= 1;
            assert_eq!(
                check_packed_header(&data, 41, version, &Ledger::LAYOUT_ID, 1).is_ok(),
                valid
            );
        }
        assert_eq!(
            Ledger::validate_header(&data).is_ok(),
            control == 1 || control == 65
        );
        assert_eq!(
            check_packed_header(&data, 41, 1, &Ledger::LAYOUT_ID, 2),
            Err(ProgramError::InvalidAccountData)
        );
    }
}

#[test]
fn the_version_boundary_never_truncates() {
    let mut short = [0xee; Last::LEN];
    Last::write_init_header(&mut short).unwrap();
    assert_eq!(short.len(), 11);
    assert_eq!(&short[..2], &[41, 127]);
    assert_eq!(short[10], 0xee);
    Last::validate_header(&short).unwrap();
    let mut expanded = [0xee; FirstWide::LEN];
    FirstWide::write_init_header(&mut expanded).unwrap();
    assert_eq!(expanded.len(), 12);
    assert_eq!(&expanded[..3], &[41, 64, 1]);
    FirstWide::validate_header(&expanded).unwrap();
    LastWide::write_init_header(&mut expanded).unwrap();
    assert_eq!(&expanded[..3], &[41, 255, 1]);
    LastWide::validate_header(&expanded).unwrap();
    let layouts = [
        Last::LAYOUT_MANIFEST,
        FirstWide::LAYOUT_MANIFEST,
        LastWide::LAYOUT_MANIFEST,
    ];
    assert_eq!(identify_account(&short, &layouts).unwrap().0, 0);
    assert_eq!(identify_account(&expanded, &layouts).unwrap().0, 2);
    assert!(!layouts_never_alias::<Ledger, SamePrefix>());
    assert!(layouts_never_alias::<Ledger, Last>());
    assert!(!layouts_never_alias::<Ledger, old::Ledger>());
}

#[test]
fn seeded_writes_preserve_the_first_field_and_every_seed_byte() {
    assert_eq!(Vault::SEEDS_OFFSET, 18);
    assert_eq!(Vault::LEN, 51);
    let mut data = [0xcd; Vault::LEN];
    write_created_seeded_header::<Vault>(&mut data).unwrap();
    assert_eq!(&data[..2], &[0x5d, 65]);
    assert_eq!(&data[2..10], &Vault::LAYOUT_ID);
    assert_eq!(&data[10..], &[0xcd; 41]);
    Vault::validate_header(&data).unwrap();
    assert_eq!(Vault::LAYOUT_MANIFEST.header_prefix_len(), 10);
    for i in 2..10 {
        data[i] ^= 1;
        assert_eq!(
            Vault::validate_header(&data),
            Err(ProgramError::InvalidAccountData)
        );
        data[i] ^= 1;
    }
}

mod wide_index {
    use super::*;

    #[derive(Clone, Copy)]
    #[repr(C)]
    #[hopper::state(disc = 98, indexed(field = balances, lanes = 4))]
    pub struct Book {
        pub balances: [WireU64; 16],
    }
}

mod short_index {
    use super::*;

    #[derive(Clone, Copy)]
    #[repr(C)]
    #[hopper::state(disc = 98, fixed_header, indexed(field = balances, lanes = 4))]
    pub struct Book {
        pub balances: [WireU64; 16],
    }
}

mod other_index {
    use super::*;

    #[derive(Clone, Copy)]
    #[repr(C)]
    #[hopper::state(disc = 98, fixed_header, indexed(field = balances, lanes = 2))]
    pub struct Book {
        pub balances: [WireU64; 16],
    }
}

#[test]
fn page_routes_survive_header_packing_but_the_wire_formats_stay_distinct() {
    use short_index::Book as Short;
    use wide_index::Book as Wide;

    assert_eq!((Wide::LEN, Short::LEN), (144, 138));
    assert_eq!(Wide::INDEX_ADDRESS_ID, Wide::LAYOUT_ID);
    assert_eq!(Short::INDEX_ADDRESS_ID, Wide::INDEX_ADDRESS_ID);
    assert_ne!(Short::INDEX_ADDRESS_ID, other_index::Book::INDEX_ADDRESS_ID);
    assert_ne!(Short::LAYOUT_ID, Wide::LAYOUT_ID);
    assert!(!is_backward_readable(
        &Wide::LAYOUT_MANIFEST,
        &Short::LAYOUT_MANIFEST
    ));
    let program = Address::new([81; 32]);
    let issuer = Address::new([82; 32]);
    for id in [0, 1, 3, 4, 15, 16, 17, u64::MAX] {
        let route = Wide::index_address(&program, &issuer, id).unwrap();
        assert_eq!(Short::index_address(&program, &issuer, id).unwrap(), route);
    }

    let mut wide = [0; Wide::LEN];
    Wide::write_init_header(&mut wide).unwrap();
    let mut short = [0; Wide::LEN];
    Short::write_init_header(&mut short).unwrap();
    assert_eq!(&short[2..10], &Short::LAYOUT_ID);
    assert_eq!(&wide[4..12], &Wide::LAYOUT_ID);
    // Make the version and epoch bytes plausible for the other reader too.
    short[1] = 1;
    short[10..12].copy_from_slice(&Wide::LAYOUT_ID[6..]);
    short[12..16].copy_from_slice(&1u32.to_le_bytes());
    Short::validate_header(&short).unwrap();
    Wide::validate_header(&wide).unwrap();
    assert_eq!(
        Short::validate_header(&wide),
        Err(ProgramError::InvalidAccountData)
    );
    assert_eq!(
        Wide::validate_header(&short),
        Err(ProgramError::InvalidAccountData)
    );
    for bit in 0..64 {
        let mut corrupt = short;
        corrupt[2 + bit / 8] ^= 1 << (bit % 8);
        assert_eq!(
            Short::validate_header(&corrupt),
            Err(ProgramError::InvalidAccountData)
        );
    }
}
