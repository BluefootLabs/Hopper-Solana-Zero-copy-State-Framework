#![cfg(feature = "proc-macros")]

use hopper::hopper_runtime::layout::{read_layout_epoch, LayoutContract, LayoutInfo};
use hopper::hopper_schema::{decode_layout_header, identify_account, SchemaExport};
use hopper::manifest::LayoutDescriptor;
use hopper::prelude::*;

#[account(header12, discriminator = 41)]
pub struct Ledger {
    #[bump]
    pub bump: u8,
    pub total: u64,
}

mod original {
    use super::*;

    #[account(discriminator = 41)]
    pub struct Ledger {
        #[bump]
        pub bump: u8,
        pub total: u64,
    }
}

#[account(header12, discriminator = 42)]
pub struct Flag {
    pub value: u8,
}

#[account(header12, seeds = [b"ledger", authority: Address], any_bump)]
pub struct Bound {
    pub total: u64,
}

#[test]
fn account_offsets_agree_across_the_generated_interfaces() {
    use hopper::hopper_runtime::layout::StoredBump;
    assert_eq!(Ledger::LEN, 21);
    assert_eq!(Ledger::INIT_SPACE, 21);
    assert_eq!(<Ledger as StoredBump>::BUMP_ABS_OFFSET, 12);
    assert_eq!(Ledger::TOTAL_ABS_OFFSET, 13);
    assert_eq!(Ledger::LAYOUT_MANIFEST.fields[1].offset, 13);
    assert_eq!(Ledger::DESCRIPTOR.body_offset, 12);
    assert_eq!(Ledger::DESCRIPTOR.min_size, 21);
    assert_eq!(Ledger::DESCRIPTOR.body_size, 9);
    assert_eq!(<Ledger as SchemaExport>::descriptor().min_size, 21);
    assert_eq!(original::Ledger::LEN, 25);
    assert_eq!(original::Ledger::TOTAL_ABS_OFFSET, 17);
    assert_eq!(Bound::SEEDS_OFFSET, 20);
    assert_eq!(Bound::LEN, 53);
    assert_eq!(Bound::DISC, hopper::hopper_runtime::layout::SEEDED_DISC);
    assert_eq!(Bound::LAYOUT_MANIFEST.header_prefix()[2..4], [1, 0]);
    assert!(Bound::LAYOUT_MANIFEST.named_by_fingerprint());
}

#[test]
fn every_identity_byte_and_every_truncation_is_checked() {
    let mut data = [0xab; Ledger::LEN];
    Ledger::write_init_header(&mut data).unwrap();
    assert_eq!(&data[12..], &[0xab; 9]);
    assert_eq!(&data[..12], &Ledger::LAYOUT_MANIFEST.header_prefix());
    assert_eq!(read_layout_epoch::<Ledger>(&data), Some(1));
    assert!(LayoutInfo::from_data(&data).unwrap().matches::<Ledger>());
    for end in 0..data.len() {
        assert_eq!(
            Ledger::validate_header(&data[..end]),
            Err(ProgramError::AccountDataTooSmall)
        );
    }
    for offset in 0..12 {
        let mut changed = data;
        changed[offset] ^= 2;
        assert_eq!(
            Ledger::validate_header(&changed),
            Err(ProgramError::InvalidAccountData)
        );
        assert!(!LayoutInfo::from_data(&changed).unwrap().matches::<Ledger>());
    }
    for epoch in 0..=u16::MAX {
        data[2..4].copy_from_slice(&epoch.to_le_bytes());
        assert_eq!(Ledger::validate_header(&data).is_ok(), epoch <= 1);
    }
    let mut short = [42; 11];
    assert_eq!(
        Ledger::write_init_header(&mut short),
        Err(ProgramError::AccountDataTooSmall)
    );
    assert_eq!(short, [42; 11]);
}

#[test]
fn same_named_layouts_cannot_read_across_header_formats() {
    let mut data = [0; original::Ledger::LEN];
    assert_ne!(Ledger::LAYOUT_ID, original::Ledger::LAYOUT_ID);
    original::Ledger::write_init_header(&mut data).unwrap();
    original::Ledger::validate_header(&data).unwrap();
    assert_eq!(
        Ledger::validate_header(&data),
        Err(ProgramError::InvalidAccountData)
    );
    Ledger::write_init_header(&mut data).unwrap();
    Ledger::validate_header(&data).unwrap();
    assert_eq!(
        original::Ledger::validate_header(&data),
        Err(ProgramError::InvalidAccountData)
    );
    assert!(decode_layout_header(&data, &original::Ledger::LAYOUT_MANIFEST).is_none());
    assert!(!hopper::hopper_schema::is_backward_readable(
        &original::Ledger::LAYOUT_MANIFEST,
        &Ledger::LAYOUT_MANIFEST
    ));
}

#[test]
fn a_small_body_is_never_read_as_part_of_the_epoch() {
    let mut data = [0; Flag::LEN];
    Flag::write_init_header(&mut data).unwrap();
    data[12] = 219;
    Flag::validate_header(&data).unwrap();
    let layouts = [Ledger::LAYOUT_MANIFEST, Flag::LAYOUT_MANIFEST];
    let (index, layout) = identify_account(&data, &layouts).unwrap();
    assert_eq!(index, 1);
    let header = decode_layout_header(&data, layout).unwrap();
    assert_eq!(header.flags, 0);
    assert_eq!(header.schema_epoch, 1);
    assert_eq!(header.layout_id, Flag::LAYOUT_ID);
    assert_eq!(layout.total_size, 13);
}

#[test]
fn typed_access_preserves_the_header_and_rejects_bad_identity() {
    use hopper::hopper_core::{
        accounts::{HopperAccount, SegmentedAccount},
        check::modifier::{self, FromAccount},
    };
    use hopper_svm::{AccountFixture, HopperSvm};

    fn access(pid: &Address, accounts: &[AccountView], _: &[u8]) -> ProgramResult {
        let view = &accounts[0];
        let account = HopperAccount::<Flag>::from_account_mut(view, pid)?;
        let read = account.read()?;
        assert_eq!(read.get().value, 42);
        assert!(account.write().is_err());
        drop(read);
        account.write()?.get_mut().value = 43;
        let read = modifier::Account::<Flag>::from_account(view, pid)?;
        assert_eq!(read.get().value, 43);
        drop(read);
        modifier::AccountMut::<Flag>::from_account(view, pid)?
            .get_mut()
            .value = 44;
        assert!(matches!(
            SegmentedAccount::<Flag>::from_account(view, pid),
            Err(ProgramError::InvalidAccountData)
        ));
        #[cfg(feature = "migrate")]
        {
            use hopper::hopper_core::{accounts::MigratingAccount, migrate::MigrationKind};
            let migration = MigratingAccount::<Flag, Flag>::from_account(view, pid)?;
            assert_eq!(migration.old()?.get().value, 44);
            assert!(matches!(migration.migration_kind(), MigrationKind::Full));
            assert_eq!(
                migration.migrate_append(view),
                Err(ProgramError::InvalidAccountData)
            );
            assert_eq!(migration.into_latest()?.get().value, 44);
        }
        Ok(())
    }

    fn reject(pid: &Address, accounts: &[AccountView], _: &[u8]) -> ProgramResult {
        let view = &accounts[0];
        assert!(matches!(
            HopperAccount::<Flag>::from_account(view, pid),
            Err(ProgramError::InvalidAccountData)
        ));
        assert!(matches!(
            modifier::Account::<Flag>::from_account(view, pid),
            Err(ProgramError::InvalidAccountData)
        ));
        assert!(matches!(
            modifier::AccountMut::<Flag>::from_account(view, pid),
            Err(ProgramError::InvalidAccountData)
        ));
        #[cfg(feature = "migrate")]
        assert!(matches!(
            hopper::hopper_core::accounts::MigratingAccount::<Flag, Flag>::from_account(view, pid),
            Err(ProgramError::InvalidAccountData)
        ));
        Err(ProgramError::InvalidAccountData)
    }

    let pid = Address::new_from_array([99; 32]);
    let mut data = vec![0; Flag::LEN];
    Flag::write_init_header(&mut data).unwrap();
    data[12] = 42;
    let mut account = AccountFixture::with_data(
        Address::new_from_array([98; 32]),
        pid,
        1_000_000,
        data.clone(),
    )
    .writable();
    let svm = HopperSvm::new();
    let result = svm.process_instruction(pid, &[], core::slice::from_ref(&account), access);
    assert_eq!(result.program_result, Ok(()));
    data[12] = 44;
    assert_eq!(result.resulting_accounts[0].data, data);
    for offset in 0..12 {
        account.data[offset] ^= 2;
        let result = svm.process_instruction(pid, &[], core::slice::from_ref(&account), reject);
        assert_eq!(result.program_result, Err(ProgramError::InvalidAccountData));
        assert_eq!(result.resulting_accounts[0].data, account.data);
        account.data[offset] ^= 2;
    }
}
