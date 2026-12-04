//! A forwarded call carries the transaction's own accounts and privileges.
use crate::{
    cpi::{forward, forward_with_flags, FORWARD_SIGNER, FORWARD_WRITABLE},
    instruction::InstructionAccount,
    AccountView, Address, ProgramError,
};
use core::mem::MaybeUninit;
use hopper_native::{RuntimeAccount, NOT_BORROWED};
use std::vec::Vec;

/// Backing storage for a run of accounts laid out as a slice of views.
struct Accounts {
    _backing: Vec<Vec<u64>>,
    views: Vec<AccountView<'static>>,
}

fn accounts(spec: &[(u8, u64, bool, bool)]) -> Accounts {
    let mut backing = Vec::new();
    let mut views = Vec::new();
    for &(key, lamports, signer, writable) in spec {
        // Room for the header and eight data bytes.
        let mut words = std::vec![0u64; (RuntimeAccount::SIZE + 8).div_ceil(8)];
        let raw = words.as_mut_ptr().cast::<RuntimeAccount>();
        // SAFETY: the word allocation fits the header and stays alive in
        // `backing` for as long as the views do.
        unsafe {
            raw.write(RuntimeAccount {
                borrow_state: NOT_BORROWED,
                is_signer: signer as u8,
                is_writable: writable as u8,
                executable: 0,
                resize_delta: 0,
                address: Address::new_from_array([key; 32]).into(),
                owner: Address::new_from_array([0; 32]).into(),
                lamports,
                data_len: 8,
            });
        }
        // SAFETY: an initialized, aligned header followed by its data bytes.
        let native = unsafe { hopper_native::AccountView::new_unchecked(raw) };
        views.push(AccountView::from_backend(native));
        backing.push(words);
    }
    Accounts {
        _backing: backing,
        views,
    }
}

fn transfer(lamports: u64) -> [u8; 12] {
    let mut data = [0; 12];
    data[0] = 2;
    data[4..].copy_from_slice(&lamports.to_le_bytes());
    data
}

/// The metas a forwarded call would carry, or the error it would stop on.
fn metas_of(
    views: &[AccountView<'static>],
    flags: Option<&[u8]>,
    pda_signs: bool,
) -> Result<Vec<(u8, bool, bool)>, ProgramError> {
    let mut out = Vec::new();
    for (index, view) in views.iter().enumerate() {
        let mut slot = MaybeUninit::<InstructionAccount<'_>>::uninit();
        super::forward_meta(view, flags.map(|flags| flags[index]), pda_signs, &mut slot)?;
        // SAFETY: `forward_meta` returned `Ok`, so it wrote the slot.
        let meta = unsafe { slot.assume_init() };
        out.push((meta.address.as_array()[0], meta.is_signer, meta.is_writable));
    }
    Ok(out)
}

const SYSTEM: Address = Address::new_from_array([0; 32]);

#[test]
fn a_forwarded_transfer_moves_lamports_between_the_listed_accounts() {
    let set = accounts(&[(1, 100, true, true), (2, 20, false, true)]);
    forward::<2>(&SYSTEM, &set.views, &transfer(10)).unwrap();
    assert_eq!((set.views[0].lamports(), set.views[1].lamports()), (90, 30));
}

#[test]
fn metas_mirror_the_privileges_each_account_holds() {
    let set = accounts(&[
        (1, 0, true, true),
        (2, 0, false, true),
        (3, 0, true, false),
        (4, 0, false, false),
    ]);
    let seen = metas_of(&set.views, None, false).unwrap();
    assert_eq!(
        seen,
        [
            (1, true, true),
            (2, false, true),
            (3, true, false),
            (4, false, false)
        ]
    );
}

#[test]
fn more_accounts_than_the_bound_are_refused() {
    let set = accounts(&[(1, 100, true, true), (2, 20, false, true)]);
    assert_eq!(
        forward::<1>(&SYSTEM, &set.views, &transfer(10)),
        Err(ProgramError::InvalidArgument)
    );
    assert_eq!(
        forward_with_flags::<1>(&SYSTEM, &set.views, &[3, 1], &transfer(10), &[]),
        Err(ProgramError::InvalidArgument)
    );
    assert_eq!(
        (set.views[0].lamports(), set.views[1].lamports()),
        (100, 20)
    );
}

#[test]
fn a_borrowed_account_is_not_handed_to_the_called_program() {
    let set = accounts(&[
        (1, 100, true, true),
        (2, 20, false, true),
        (3, 0, false, false),
    ]);
    {
        // A shared borrow blocks a writable hand-off.
        let _held = set.views[1].try_borrow().unwrap();
        assert_eq!(
            forward::<3>(&SYSTEM, &set.views, &transfer(10)),
            Err(ProgramError::AccountBorrowFailed)
        );
    }
    {
        // A shared borrow of a read-only account does not.
        let _held = set.views[2].try_borrow().unwrap();
        forward::<3>(&SYSTEM, &set.views, &transfer(10)).unwrap();
    }
    assert_eq!((set.views[0].lamports(), set.views[1].lamports()), (90, 30));
    {
        // A writable account passed read-only needs only to be free of an
        // exclusive borrow.
        let _held = set.views[1].try_borrow().unwrap();
        assert!(metas_of(&set.views, Some(&[3, 0, 0]), false).is_ok());
        assert_eq!(
            metas_of(&set.views, Some(&[3, 1, 0]), false).err(),
            Some(ProgramError::AccountBorrowFailed)
        );
    }
}

#[test]
fn chosen_flags_cannot_exceed_what_the_account_holds() {
    let set = accounts(&[(1, 100, true, true), (2, 20, false, false)]);
    let data = transfer(10);
    assert_eq!(
        forward_with_flags::<2>(&SYSTEM, &set.views, &[3, FORWARD_WRITABLE], &data, &[]),
        Err(ProgramError::Immutable)
    );
    assert_eq!(
        forward_with_flags::<2>(&SYSTEM, &set.views, &[3, FORWARD_SIGNER], &data, &[]),
        Err(ProgramError::MissingRequiredSignature)
    );
    assert_eq!(
        forward_with_flags::<2>(&SYSTEM, &set.views, &[3, 4], &data, &[]),
        Err(ProgramError::InvalidArgument)
    );
    assert_eq!(
        forward_with_flags::<2>(&SYSTEM, &set.views, &[3], &data, &[]),
        Err(ProgramError::InvalidArgument)
    );
    assert_eq!(
        (set.views[0].lamports(), set.views[1].lamports()),
        (100, 20)
    );
}

#[test]
fn chosen_flags_reach_the_metas_as_given() {
    let set = accounts(&[(1, 0, true, true), (2, 0, true, true), (3, 0, false, false)]);
    let flags = [FORWARD_WRITABLE | FORWARD_SIGNER, FORWARD_WRITABLE, 0];
    let seen = metas_of(&set.views, Some(&flags), false).unwrap();
    assert_eq!(seen, [(1, true, true), (2, false, true), (3, false, false)]);

    // With seeds supplied the runtime decides who signs.
    let seen = metas_of(&set.views, Some(&[0, 0, FORWARD_SIGNER]), true).unwrap();
    assert_eq!(seen[2], (3, true, false));
}

#[test]
fn a_call_wider_than_one_frame_takes_the_two_frame_path() {
    let set = accounts(&[(1, 100, true, true), (2, 20, false, true)]);
    forward::<64>(&SYSTEM, &set.views, &transfer(10)).unwrap();
    forward_with_flags::<64>(&SYSTEM, &set.views, &[3, 1], &transfer(5), &[]).unwrap();
    assert_eq!((set.views[0].lamports(), set.views[1].lamports()), (85, 35));
}
