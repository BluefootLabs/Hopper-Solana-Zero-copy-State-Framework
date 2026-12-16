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
