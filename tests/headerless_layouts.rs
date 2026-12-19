#![cfg(feature = "proc-macros")]
//! What the macro says about a layout with no header is what the tools
//! read.
//!
//! The schema crate has no field for the form. It reads it from the rows:
//! the first field at byte zero, and for a layout that stores its seeds a
//! last row named `tag`. These tests hold the macro's rows, its descriptor
//! and the bytes it writes at creation to that reading.

use hopper::hopper_runtime::layout::{check_tag0, seeded_tag, write_created_header};
use hopper::hopper_schema::{identify_account, LayoutManifest, SchemaExport};
use hopper::manifest::{AccountCheck, LayoutDescriptor, LayoutKind};
use hopper::prelude::*;

pub const SEED: &[u8] = b"lock";

/// Bound to its address. Nothing it stores names it.
#[account(tag0, discriminator = 1, bind = b"sluice")]
pub struct Sluice {
    #[bump]
    pub bump: u8,
    pub level: u64,
}

/// Declares its seeds and closes with the tag.
#[account(tag0, seeds = [SEED, keeper: Address], any_bump)]
pub struct Lock {
    pub lifts: u64,
}

/// Keeps the bump before the tag, so the account can sign.
#[account(tag0, keep_bump, seeds = [SEED, keeper: Address], any_bump)]
pub struct Gate {
    pub opened: u64,
}

#[account(tag0, keep_bump, seeds = [SEED, keeper: Address, number: u64], any_bump, seed_pair = price)]
pub struct Offer {
    pub filled: u8,
}

#[test]
fn the_kept_bump_moves_with_the_pair_and_cannot_be_zero() {
    use hopper::hopper_runtime::layout::{read_seed_pair, write_seed_bump, SeedPair};
    for number in [u16::MAX as u64, 1 << 16] {
        let pair = SeedPair {
            seed: number,
            value: 1,
        };
        let start = Offer::SEEDS_OFFSET - SeedPair::SHORT;
        let end = start + pair.len_bytes();
        let mut data = vec![0; end + Offer::SEEDS_LEN];
        pair.encode(&mut data[start..end]).unwrap();
        write_seed_bump::<Offer>(&mut data, Some(254)).unwrap();
        write_created_header::<Offer>(&mut data).unwrap();
        let bump = data.len() - 2;
        assert_eq!(data[bump], 254);
        assert_eq!(read_seed_pair::<Offer>(&data), Ok(pair));
        let (manifest, descriptor) = if data.len() == Offer::LEN {
            (Offer::LAYOUT_MANIFEST, Offer::DESCRIPTOR)
        } else {
            (OfferWide::LAYOUT_MANIFEST, OfferWide::DESCRIPTOR)
        };
        assert_eq!(manifest.kept_bump_offset(), Some(bump));
        assert!(hopper_sdk::SegmentReader::new(&data, &manifest).is_ok());
        assert_eq!(descriptor.validate(&data), Ok(()));
        data[bump] = 0;
        assert!(hopper_sdk::SegmentReader::new(&data, &manifest).is_err());
        assert_eq!(descriptor.validate(&data), Err(ProgramError::InvalidSeeds));
        assert_eq!(
            read_seed_pair::<Offer>(&data),
            Err(ProgramError::InvalidSeeds)
        );
        data[bump + 1] = 0;
        assert_eq!(
            descriptor.validate(&data),
            Err(ProgramError::InvalidAccountData)
        );
        assert_eq!(
            check_tag0::<Offer>(&data),
            Err(ProgramError::InvalidAccountData)
        );
    }
}

fn names(layout: &LayoutManifest) -> std::vec::Vec<&'static str> {
    layout.fields.iter().map(|field| field.name).collect()
}

#[test]
fn the_rows_say_there_is_no_header() {
    let sluice = Sluice::LAYOUT_MANIFEST;
    assert_eq!((Sluice::LEN, sluice.total_size), (9, 9));
    assert!(sluice.has_tag0());
    assert_eq!(sluice.header_len(), 0);
    assert_eq!(sluice.final_tag(), None);
    assert_eq!(names(&sluice), ["bump", "level"]);

    let lock = Lock::LAYOUT_MANIFEST;
    assert_eq!((Lock::LEN, lock.total_size), (41, 41));
    assert!(lock.has_tag0());
    assert_eq!(lock.final_tag(), Some(seeded_tag(Lock::LAYOUT_ID)));
    assert_eq!(names(&lock), ["lifts", "keeper", "tag"]);

    let gate = Gate::LAYOUT_MANIFEST;
    assert_eq!((Gate::LEN, gate.total_size), (42, 42));
    assert!(gate.has_tag0());
    assert_eq!(gate.final_tag(), Some(seeded_tag(Gate::LAYOUT_ID)));
    assert_eq!(names(&gate), ["opened", "keeper", "bump", "tag"]);
}

#[test]
fn the_descriptor_the_macro_writes_is_the_one_the_rows_give() {
    macro_rules! same {
        ($layout:ty, $tag:expr) => {{
            let written = <$layout>::DESCRIPTOR;
            let read = <$layout as SchemaExport>::descriptor();
            assert_eq!(written.body_offset, 0);
            assert_eq!(written.min_size as usize, <$layout>::LEN);
            assert_eq!(written.final_tag(), $tag);
            assert_eq!(written.idl_node().kind, LayoutKind::Bare);
            assert_eq!(
                (
                    read.body_offset,
                    read.min_size,
                    read.flags,
                    read.final_tag()
                ),
                (
                    written.body_offset,
                    written.min_size,
                    written.flags,
                    written.final_tag()
                )
            );
        }};
    }
    same!(Sluice, None);
    same!(Lock, Some(seeded_tag(Lock::LAYOUT_ID)));
    same!(Gate, Some(seeded_tag(Gate::LAYOUT_ID)));
}

#[test]
fn a_created_account_is_what_the_tools_expect() {
    let layouts = [
        Sluice::LAYOUT_MANIFEST,
        Lock::LAYOUT_MANIFEST,
        Gate::LAYOUT_MANIFEST,
    ];
    let owner = [9u8; 32];

    let mut lock = [0u8; Lock::LEN];
    write_created_header::<Lock>(&mut lock).unwrap();
    assert_eq!(lock[40], seeded_tag(Lock::LAYOUT_ID));
    assert!(lock[..40].iter().all(|byte| *byte == 0));
    check_tag0::<Lock>(&lock).unwrap();
    assert!(Lock::LAYOUT_MANIFEST.matches_tag0(&lock));
    assert_eq!(
        identify_account(&lock, &layouts).map(|(_, layout)| layout.name),
        Some("Lock")
    );
    let expected = Lock::DESCRIPTOR.expect_owned_by(owner);
    assert_eq!(expected.check(&owner, &lock), AccountCheck::Ok);
    assert_eq!(
        expected.check_decodable(&owner, &lock, Lock::DESCRIPTOR.fingerprint()),
        AccountCheck::Ok
    );

    // Another tag is another layout, to the program and to the tools.
    lock[40] ^= 1;
    assert!(check_tag0::<Lock>(&lock).is_err());
    assert!(!Lock::LAYOUT_MANIFEST.matches_tag0(&lock));
    assert!(identify_account(&lock, &layouts).is_none());
    assert_eq!(
        expected.check(&owner, &lock),
        AccountCheck::WrongDiscriminator
    );
    lock[40] ^= 1;
    // So is another length.
    assert!(check_tag0::<Lock>(&lock[..40]).is_err());
    assert_eq!(expected.check(&owner, &lock[..40]), AccountCheck::TooSmall);
    let mut long = [0u8; Lock::LEN + 1];
    long[..Lock::LEN].copy_from_slice(&lock);
    assert!(check_tag0::<Lock>(&long).is_err());
    assert_eq!(
        expected.check_decodable(&owner, &long, Lock::DESCRIPTOR.fingerprint()),
        AccountCheck::FingerprintMismatch
    );

    // The gate's tag follows its bump.
    let mut gate = [0u8; Gate::LEN];
    hopper::hopper_runtime::layout::write_seed_bump::<Gate>(&mut gate, Some(254)).unwrap();
    write_created_header::<Gate>(&mut gate).unwrap();
    assert_eq!(gate[41], seeded_tag(Gate::LAYOUT_ID));
    assert_eq!(Gate::CANONICAL_BUMP_ABS_OFFSET, 40);
    assert_eq!(
        identify_account(&gate, &layouts).map(|(_, layout)| layout.name),
        Some("Gate")
    );

    // A sluice is nine bytes and stores nothing that names it.
    let sluice = [0u8; Sluice::LEN];
    check_tag0::<Sluice>(&sluice).unwrap();
    assert_eq!(
        identify_account(&sluice, &layouts).map(|(_, layout)| layout.name),
        Some("Sluice")
    );
    let expected = Sluice::DESCRIPTOR.expect_owned_by(owner);
    assert_eq!(
        expected.check_decodable(&owner, &sluice, Sluice::DESCRIPTOR.fingerprint()),
        AccountCheck::Ok
    );
    assert_eq!(
        expected.check_decodable(&owner, &[0u8; 10], Sluice::DESCRIPTOR.fingerprint()),
        AccountCheck::FingerprintMismatch
    );
}

#[test]
fn readers_refuse_a_wiped_signing_bump_with_an_intact_tag() {
    let owner = [3; 32];
    let layout = Gate::LAYOUT_MANIFEST;
    let descriptor = Gate::DESCRIPTOR;
    let mut bytes = [0; Gate::LEN];
    write_created_header::<Gate>(&mut bytes).unwrap();
    let runtime = check_tag0::<Gate>(&bytes);
    let identified = identify_account(&bytes, &[layout]).is_some();
    let sdk = hopper_sdk::SegmentReader::new(&bytes, &layout).is_ok();
    let decoded =
        descriptor
            .expect_owned_by(owner)
            .check_decodable(&owner, &bytes, descriptor.fingerprint());
    assert_eq!(runtime, Err(ProgramError::InvalidSeeds));
    assert_eq!(
        (identified, sdk, decoded),
        (false, false, AccountCheck::FingerprintMismatch)
    );
}

#[test]
fn a_headerless_body_is_free_to_start_with_any_byte() {
    let mut bytes = [0u8; Gate::LEN];
    write_created_header::<Gate>(&mut bytes).unwrap();
    bytes[Gate::CANONICAL_BUMP_ABS_OFFSET as usize] = 254;
    for first in 0..=255 {
        bytes[0] = first;
        check_tag0::<Gate>(&bytes).unwrap();
        assert_eq!(
            Gate::DESCRIPTOR.validate(&bytes),
            Ok(()),
            "body starts at {first}"
        );
    }
}

#[test]
fn signing_checks_do_not_change_published_metadata() {
    let expected = hopper::manifest::AccountDescriptor::headered(
        "Gate",
        Gate::DISC,
        Gate::VERSION as u16,
        Gate::LEN as u32,
        Gate::LAYOUT_ID,
    )
    .with_tag0()
    .with_final_tag();
    for descriptor in [Gate::DESCRIPTOR, Gate::descriptor()] {
        assert_eq!(descriptor.registry_entry(), expected.registry_entry());
        assert_eq!(descriptor.fingerprint(), expected.fingerprint());
        let owner = [7; 32];
        let check = descriptor.expect_owned_by(owner);
        let mut bytes = [0; Gate::LEN];
        write_created_header::<Gate>(&mut bytes).unwrap();
        let index = Gate::LEN - 2;
        for bump in 0..=255 {
            bytes[index] = bump;
            let runtime = check_tag0::<Gate>(&bytes);
            assert_eq!(descriptor.validate(&bytes), runtime);
            assert_eq!(Gate::LAYOUT_MANIFEST.matches_tag0(&bytes), runtime.is_ok());
            assert_eq!(check.check(&owner, &bytes).is_ok(), runtime.is_ok());
        }
        assert_eq!(check.check(&[8; 32], &[]), AccountCheck::WrongOwner);
        assert_eq!(check.check(&owner, &bytes[..index]), AccountCheck::TooSmall);
    }
}

#[test]
fn only_the_reserved_signing_bump_has_to_be_nonzero() {
    let mut bytes = [0; Lock::LEN];
    write_created_header::<Lock>(&mut bytes).unwrap();
    assert_eq!(Lock::LAYOUT_MANIFEST.kept_bump_offset(), None);
    assert_eq!(Lock::DESCRIPTOR.validate(&bytes), Ok(()));
    assert_eq!(Sluice::LAYOUT_MANIFEST.kept_bump_offset(), None);
    assert_eq!(Sluice::DESCRIPTOR.validate(&[0; Sluice::LEN]), Ok(()));
    let mut longer = [0; Lock::LEN + 1];
    longer[Lock::LEN] = bytes[Lock::LEN - 1];
    assert_eq!(
        Lock::DESCRIPTOR.validate(&longer),
        Err(ProgramError::InvalidAccountData)
    );
}

#[account(tag9, discriminator = 2)]
pub struct Pilot {
    pub trips: u64,
}

#[test]
fn the_nine_byte_header_still_uses_the_low_discriminator_bits() {
    use hopper::hopper_runtime::layout::LayoutContract;
    let mut bytes = [0; Pilot::LEN];
    write_created_header::<Pilot>(&mut bytes).unwrap();
    assert_eq!(Pilot::DESCRIPTOR.validate(&bytes), Ok(()));
    for byte in 0..=255 {
        bytes[0] = byte;
        assert_eq!(
            Pilot::DESCRIPTOR.validate(&bytes),
            Pilot::check_disc(&bytes)
        );
    }
}

#[test]
fn both_pair_widths_reach_the_client_generators() {
    use hopper::hopper_schema::{
        c_client::CClientGen,
        clientgen::{KtClientGen, TsClientGen, TsKitClient},
        codama::ManifestJson,
        go_client::GoClientGen,
        python_client::PyClientGen,
        rust_client::RsClientGen,
        ProgramManifest,
    };
    static PROGRAM: ProgramManifest = ProgramManifest {
        name: "locks",
        version: "0.1.0",
        description: "",
        layouts: &[
            Sluice::LAYOUT_MANIFEST,
            Lock::LAYOUT_MANIFEST,
            Gate::LAYOUT_MANIFEST,
            Offer::LAYOUT_MANIFEST,
            OfferWide::LAYOUT_MANIFEST,
        ],
        errors: &[],
        layout_metadata: &[],
        instructions: &[],
        events: &[],
        policies: &[],
        compatibility_pairs: &[],
        tooling_hints: &[],
        contexts: &[],
        address_recipes: &[],
    };
    for layout in &PROGRAM.layouts[2..] {
        assert_eq!(layout.kept_bump_offset(), Some(layout.total_size - 2));
    }
    if let Some(dir) = std::env::var_os("HOPPER_DECODER_TEST_DIR") {
        let dir = std::path::Path::new(&dir);
        for (name, contents) in [
            ("client.rs", RsClientGen(&PROGRAM).to_string()),
            ("client.go", GoClientGen(&PROGRAM).to_string()),
            ("client.h", CClientGen(&PROGRAM).to_string()),
            ("client.py", PyClientGen(&PROGRAM).to_string()),
            ("client.ts", TsClientGen(&PROGRAM).to_string()),
            ("kit.ts", TsKitClient(&PROGRAM).to_string()),
            ("Client.kt", KtClientGen(&PROGRAM).to_string()),
            ("manifest.json", ManifestJson(&PROGRAM).to_string()),
        ] {
            std::fs::write(dir.join(name), contents).unwrap();
        }
    }
}
