#![cfg(feature = "proc-macros")]

use hopper::hopper_runtime::layout::{
    layouts_never_alias, read_layout_epoch, LayoutContract, LayoutInfo, StoredBump,
};
use hopper::hopper_schema::{
    decode_layout_header, identify_account, is_backward_readable, SchemaExport,
};
use hopper::manifest::LayoutDescriptor;
use hopper::prelude::*;

#[account(header11, discriminator = 41)]
pub struct Ledger {
    #[bump]
    pub bump: u8,
    pub total: u64,
}

mod previous {
    use super::*;

    #[account(header12, discriminator = 41)]
    pub struct Ledger {
        #[bump]
        pub bump: u8,
        pub total: u64,
    }
}

#[account(header11, discriminator = 41)]
pub struct Flag {
    pub value: u8,
}

#[account(header11, seeds = [b"vault", owner: Address], any_bump)]
pub struct Vault {
    pub balance: u64,
}

#[test]
fn fixed_offsets_match_the_manifest_and_overlay() {
    assert_eq!(Ledger::LEN, 20);
    assert_eq!(Ledger::INIT_SPACE, 20);
    assert_eq!(<Ledger as StoredBump>::BUMP_ABS_OFFSET, 11);
    assert_eq!(Ledger::TOTAL_ABS_OFFSET, 12);
    assert_eq!(Ledger::DESCRIPTOR.body_offset, 11);
    assert_eq!(Ledger::DESCRIPTOR.body_size, 9);
    assert_eq!(Ledger::DESCRIPTOR.min_size, 20);
    assert_eq!(<Ledger as SchemaExport>::descriptor().body_offset, 11);
    assert_eq!(Vault::SEEDS_OFFSET, 19);
    assert_eq!(Vault::LEN, 52);
    assert!(Vault::LAYOUT_MANIFEST.named_by_fingerprint());
    assert_eq!(Vault::LAYOUT_MANIFEST.header_prefix_len(), 11);
    assert_eq!(
        &Vault::LAYOUT_MANIFEST.header_prefix()[3..11],
        &Vault::LAYOUT_ID
    );
    assert_eq!(previous::Ledger::LEN, 21);
    assert_ne!(Ledger::LAYOUT_ID, previous::Ledger::LAYOUT_ID);
    assert!(!is_backward_readable(
        &Ledger::LAYOUT_MANIFEST,
        &previous::Ledger::LAYOUT_MANIFEST
    ));
    assert!(!layouts_never_alias::<Ledger, previous::Ledger>());
    assert!(layouts_never_alias::<Ledger, Flag>());
    assert!(!layouts_never_alias::<Ledger, Ledger>());
}

#[test]
fn writes_and_reads_stop_at_the_fingerprint_end() {
    let mut raw = [0xd3; Ledger::LEN + 2];
    let data = &mut raw[1..=Ledger::LEN];
    Ledger::write_init_header(data).unwrap();
    assert_eq!(&data[..3], &[41, 1, 1]);
    assert_eq!(&data[3..11], &Ledger::LAYOUT_ID);
    assert_eq!(&data[11..], &[0xd3; 9]);
    assert!(LayoutInfo::from_data(data).unwrap().matches::<Ledger>());
    for i in 0..Ledger::LEN {
        assert_eq!(
            Ledger::validate_header(&data[..i]),
            Err(ProgramError::AccountDataTooSmall)
        );
    }
    for i in 0..11 {
        data[i] ^= 2;
        assert_eq!(
            Ledger::validate_header(data),
            Err(ProgramError::InvalidAccountData)
        );
        data[i] ^= 2;
        let mut short = [0xcc; 11];
        assert_eq!(
            Ledger::write_init_header(&mut short[..i]),
            Err(ProgramError::AccountDataTooSmall)
        );
        assert_eq!(short, [0xcc; 11]);
    }
    for epoch in 0..=u8::MAX {
        data[2] = epoch;
        assert_eq!(read_layout_epoch::<Ledger>(data), Some(epoch as u32));
        assert_eq!(Ledger::validate_header(data).is_ok(), epoch <= 1);
    }
    assert_eq!(raw[0], 0xd3);
    assert_eq!(raw[Ledger::LEN + 1], 0xd3);
}

#[test]
fn small_accounts_and_mixed_formats_decode_by_fingerprint() {
    let layouts = [
        previous::Ledger::LAYOUT_MANIFEST,
        Ledger::LAYOUT_MANIFEST,
        Flag::LAYOUT_MANIFEST,
    ];
    let mut flag = [0xfa; Flag::LEN];
    Flag::write_init_header(&mut flag).unwrap();
    assert_eq!(flag.len(), 12);
    assert_eq!(flag[11], 0xfa);
    let (i, m) = identify_account(&flag, &layouts).unwrap();
    assert_eq!(i, 2);
    let h = decode_layout_header(&flag, m).unwrap();
    assert_eq!(h.schema_epoch, 1);
    assert_eq!(h.layout_id, Flag::LAYOUT_ID);
    let mut data = [0; previous::Ledger::LEN];
    previous::Ledger::write_init_header(&mut data).unwrap();
    assert_eq!(
        Ledger::validate_header(&data),
        Err(ProgramError::InvalidAccountData)
    );
    Ledger::write_init_header(&mut data).unwrap();
    assert_eq!(
        previous::Ledger::validate_header(&data),
        Err(ProgramError::InvalidAccountData)
    );
}

#[test]
fn creation_keeps_the_seed_block_and_updates_leave_the_body_alone() {
    use hopper::hopper_runtime::layout::{write_created_header, write_created_seeded_header};
    let mut fresh = [0; Vault::LEN];
    fresh[Vault::SEEDS_OFFSET..].fill(0x35);
    write_created_seeded_header::<Vault>(&mut fresh).unwrap();
    Vault::validate_header(&fresh).unwrap();
    assert_eq!(&fresh[11..Vault::SEEDS_OFFSET], &[0; 8]);
    assert_eq!(&fresh[Vault::SEEDS_OFFSET..], &[0x35; 33]);
    fresh[11..Vault::SEEDS_OFFSET].fill(0xca);
    let before = fresh;
    write_created_header::<Vault>(&mut fresh).unwrap();
    assert_eq!(fresh, before);
    let mut truncated = [0xa1; 11];
    assert_eq!(
        write_created_seeded_header::<Vault>(&mut truncated),
        Err(ProgramError::AccountDataTooSmall)
    );
    assert_eq!(truncated, [0xa1; 11]);
}
