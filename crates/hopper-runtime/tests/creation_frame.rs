//! Exercise the fixed-width arm with the loader's actual pointer-table layout.
//! The same cases run through the account walk when that feature is selected.
#![cfg(target_pointer_width = "64")]

use hopper_runtime::{
    __hopper_native::{RuntimeAccount, MAX_PERMITTED_DATA_INCREASE, NOT_BORROWED},
    AccountView, Address, ProgramError,
};

// Include every amount of padding and the previous six-argument form.
hopper_runtime::hopper_exact_entrypoint!(
    (1, 3, 3, inspect, Some(1usize), "width", true),
    (2, 3, 3, inspect, Some(2usize), "width", true),
    (3, 3, 3, inspect, Some(3usize), "width", true),
    (4, 3, 3, inspect, Some(4usize), "width", true),
    (5, 3, 3, inspect, Some(5usize), "width", true),
    (6, 3, 3, inspect, Some(6usize), "width", true),
    (7, 3, 3, inspect, Some(7usize), "width", true),
    (8, 3, 3, inspect, Some(8usize), "width", true),
    (9, 3, 3, inspect, Some(9usize), "width"),
);

unsafe fn inspect(id: &Address, accounts: &[AccountView<'_>], data: &[u8]) -> u64 {
    assert_eq!(id.as_array(), &[0xab; 32]);
    assert_eq!(data.len(), data[0] as usize + 1);
    assert!(data[1..].iter().all(|&b| b == 0x55));
    assert_eq!(accounts.len(), 3);
    assert_eq!(accounts[1].lamports(), 22);
    assert_eq!(accounts[2].lamports(), 11);
    let guard = accounts[0].try_borrow_mut().unwrap();
    assert!(matches!(
        accounts[2].try_borrow(),
        Err(ProgramError::AccountBorrowFailed)
    ));
    drop(guard);
    assert!(accounts[2].try_borrow().is_ok());
    u64::from(data[0])
}

fn invoke(count: usize, tag: u8, len: usize) -> u64 {
    // Two empty canonical accounts, then duplicates of account zero.
    let record = RuntimeAccount::SIZE + MAX_PERMITTED_DATA_INCREASE + 8;
    let start = 8 + 2 * record + (count - 2) * 8 + 8;
    let table = (start + len + 32).next_multiple_of(8);
    let mut words = vec![0u64; table / 8 + count];
    let base = words.as_mut_ptr().cast::<u8>();
    // SAFETY: the aligned allocation ends exactly after the last table
    // pointer. Records, length word, instruction and ID are disjoint.
    // Write pointers directly to retain their provenance under Miri.
    unsafe {
        base.cast::<u64>().write(count as u64);
        let first = base.add(8).cast::<RuntimeAccount>();
        let second = base.add(8 + record).cast::<RuntimeAccount>();
        for (account, lamports) in [(first, 11), (second, 22)] {
            account.write(RuntimeAccount {
                borrow_state: NOT_BORROWED,
                is_writable: 1,
                lamports,
                ..Default::default()
            });
        }
        let data = base.add(start);
        data.sub(8).cast::<u64>().write(len as u64);
        data.write_bytes(0x55, len);
        if len != 0 {
            data.write(tag);
        }
        data.add(len).write_bytes(0xab, 32);
        let pointers = base.add(table).cast::<*mut RuntimeAccount>();
        for i in 0..count {
            pointers.add(i).write(if i == 1 { second } else { first });
        }
        entrypoint(base, data)
    }
}

#[test]
fn creation_frame_keeps_padding_and_duplicate_borrows() {
    for tag in 1..=9 {
        assert_eq!(invoke(3, tag, tag as usize + 1), u64::from(tag));
    }
}

#[test]
fn creation_frame_requires_exact_count_and_length() {
    for len in [1, 8, 9, 10] {
        assert_eq!(
            invoke(2, 8, len),
            hopper_runtime::entry_count_refusal(false)
        );
        assert_eq!(invoke(4, 8, len), hopper_runtime::entry_count_refusal(true));
    }
    for len in [0, 1, 8, 10] {
        assert_eq!(
            invoke(3, 8, len),
            u64::from(ProgramError::InvalidInstructionData)
        );
    }
}
