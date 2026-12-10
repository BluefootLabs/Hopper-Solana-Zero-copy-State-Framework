use hopper_runtime::{AccountView, Address, ProgramError};

fn process(id: &Address, accounts: &[AccountView<'_>], data: &[u8]) -> u64 {
    if id.as_array() != &[0x53; 32]
        || accounts.len() != 2
        || accounts[0] != accounts[1]
        || accounts[0].lamports() != 17
    {
        return ProgramError::InvalidAccountData.into();
    }
    match data {
        [1, 2, 0] => 0,
        [1, 2, 1] => ProgramError::Custom(2013).into(),
        _ => ProgramError::InvalidInstructionData.into(),
    }
}

hopper_runtime::__hopper_split_entrypoint!(process, 2);

extern "C" {
    #[link_name = "entrypoint"]
    #[cfg(feature = "simd-0321")]
    fn invoke(input: *mut u8, data: *const u8) -> u64;
    #[link_name = "entrypoint"]
    #[cfg(not(feature = "simd-0321"))]
    fn invoke(input: *mut u8) -> u64;
}

#[test]
fn loader_paths_preserve_duplicate_accounts_data_and_error_codes() {
    use hopper_runtime::__hopper_native::{RuntimeAccount, MAX_PERMITTED_DATA_INCREASE};

    // Count, one empty canonical account and its rent epoch, then a duplicate.
    const LENGTH: usize = 8 + RuntimeAccount::SIZE + MAX_PERMITTED_DATA_INCREASE + 8 + 8;
    const DATA: usize = LENGTH + 8;
    const TABLE: usize = (DATA + 3 + 32 + 7) & !7;
    #[repr(align(8))]
    struct Frame([u8; TABLE + 16]);

    let mut frame = Frame([0; TABLE + 16]);
    frame.0[..8].copy_from_slice(&2u64.to_le_bytes());
    frame.0[8] = 0xff;
    frame.0[80..88].copy_from_slice(&17u64.to_le_bytes());
    frame.0[LENGTH..DATA].copy_from_slice(&3u64.to_le_bytes());
    frame.0[DATA + 3..DATA + 35].fill(0x53);
    // The walking ABI need not serialize a pointer table. Give its trailing
    // padding valid pointers to a different, empty account: consulting those
    // bytes would be observable without dereferencing an invalid address.
    #[repr(align(8))]
    struct EmptyRecord([u8; RuntimeAccount::SIZE]);
    let mut empty = EmptyRecord([0; RuntimeAccount::SIZE]);
    empty.0[0] = 0xff;
    let record = if hopper_runtime::__hopper_native::raw_input::SIMD_0449_TABLE_ENABLED {
        frame.0[8..].as_ptr()
    } else {
        empty.0.as_ptr()
    };
    let record = (record as usize as u64).to_le_bytes();
    frame.0[TABLE..TABLE + 8].copy_from_slice(&record);
    frame.0[TABLE + 8..].copy_from_slice(&record);

    for (flag, expected) in [
        (0, 0),
        (1, 2013),
        (2, ProgramError::InvalidInstructionData.into()),
    ] {
        frame.0[DATA..DATA + 3].copy_from_slice(&[1, 2, flag]);
        #[cfg(feature = "simd-0321")]
        for data in [core::ptr::null(), frame.0[DATA..].as_ptr()] {
            // SAFETY: the aligned frame contains both loader records, the
            // instruction and ID, and two pointers to the live canonical record.
            assert_eq!(unsafe { invoke(frame.0.as_mut_ptr(), data) }, expected);
        }
        #[cfg(not(feature = "simd-0321"))]
        // SAFETY: the same frame contains every record required by the scanner.
        assert_eq!(unsafe { invoke(frame.0.as_mut_ptr()) }, expected);
    }
}
