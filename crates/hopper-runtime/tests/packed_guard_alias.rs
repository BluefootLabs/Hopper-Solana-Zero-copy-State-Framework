use hopper_native::{AccountView as NativeView, Address, RuntimeAccount, NOT_BORROWED};
use hopper_runtime::{native_boundary::wrap_account_slice, ProgramError};

fn record(writable: u8, borrow: u8) -> RuntimeAccount {
    RuntimeAccount {
        borrow_state: borrow,
        is_signer: 1,
        is_writable: writable,
        executable: 0,
        resize_delta: 0,
        address: Address::new_from_array([9; 32]),
        owner: Address::new_from_array([2; 32]),
        lamports: 0,
        data_len: 0,
    }
}

#[test]
fn packed_guard_preserves_local_and_same_address_borrow_errors() {
    for writable in [0, 1, 2, 255] {
        for borrow in [NOT_BORROWED, 0, 1, 127] {
            let mut local = record(writable, borrow);
            let mut alias = record(1, NOT_BORROWED);
            // SAFETY: Both zero-data records are fully initialized, aligned and live
            // throughout the test. Their equal addresses exercise the host registry.
            let raw = unsafe {
                [
                    NativeView::new_unchecked(&mut local),
                    NativeView::new_unchecked(&mut alias),
                ]
            };
            // SAFETY: The native views have the same representation as the entrypoint slice.
            let views = unsafe { wrap_account_slice(&raw) };
            let check = |alias_in_use| {
                let expected = if writable == 0 {
                    Err(ProgramError::Immutable)
                } else if writable != 1 || borrow != NOT_BORROWED || alias_in_use {
                    Err(ProgramError::AccountBorrowFailed)
                } else {
                    Ok(())
                };
                assert_eq!(views[0].check_writable_unborrowed(), expected);
                assert_eq!(views[0].check_writable_unborrowed_packed(), expected);
            };
            check(false);
            {
                let _shared = views[1].try_borrow().unwrap();
                check(true);
            }
            {
                let _exclusive = views[1].try_borrow_mut().unwrap();
                check(true);
            }
            check(false);
        }
    }
}
