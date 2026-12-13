#[test]
fn permission_lowering_keeps_each_byte_and_error_precedence() {
    use hopper_native::{AccountView, Address, RuntimeAccount, NOT_BORROWED};
    use hopper_runtime::{native_boundary::wrap_account_slice, ProgramError};

    // The public API treats any nonzero permission byte as set. A signer
    // refusal takes precedence even when the write flag is also absent.
    for bits in 0..=u16::MAX {
        let [is_signer, is_writable] = bits.to_le_bytes();
        let mut record = RuntimeAccount {
            borrow_state: NOT_BORROWED,
            is_signer,
            is_writable,
            executable: 0,
            resize_delta: 0,
            address: Address::new_from_array([1; 32]),
            owner: Address::new_from_array([2; 32]),
            lamports: 0,
            data_len: 0,
        };
        // SAFETY: The initialized zero-data record outlives both views.
        let raw = unsafe { [AccountView::new_unchecked(&mut record)] };
        // SAFETY: The native entrypoint slice and runtime views are layout twins.
        let views = unsafe { wrap_account_slice(&raw) };
        for (signer, writable) in [(false, false), (true, false), (false, true), (true, true)] {
            let expected = if signer && is_signer == 0 {
                Err(ProgramError::MissingRequiredSignature)
            } else if writable && is_writable == 0 {
                Err(ProgramError::Immutable)
            } else {
                Ok(())
            };
            assert_eq!(
                views[0].expect_signer_writable(signer, writable),
                expected,
                "signer={is_signer}, writable={is_writable}, required=({signer}, {writable})"
            );
        }
    }
}
