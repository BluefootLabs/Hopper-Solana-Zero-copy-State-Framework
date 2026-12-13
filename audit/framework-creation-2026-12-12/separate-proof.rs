//! Compile in a standalone crate depending on the runtime and native crates under test.
#[cfg(kani)]
#[kani::proof]
#[kani::solver(kissat)]
fn permission_lowering_matches_individual_requirements() {
    use hopper_native::{AccountView, Address, RuntimeAccount};
    use hopper_runtime::{native_boundary::wrap_account_slice, ProgramError};

    let flags: [u8; 4] = kani::any();
    let need_signer: bool = kani::any();
    let need_writable: bool = kani::any();
    let mut header = RuntimeAccount {
        borrow_state: flags[0],
        is_signer: flags[1],
        is_writable: flags[2],
        executable: flags[3],
        resize_delta: 0,
        address: Address::new_from_array([1; 32]),
        owner: Address::new_from_array([2; 32]),
        lamports: 0,
        data_len: 0,
    };
    // SAFETY: One initialized and aligned zero-data record remains alive for this check.
    let raw = unsafe { [AccountView::new_unchecked(&mut header)] };
    // SAFETY: A native view has the same transparent representation as the runtime view.
    let views = unsafe { wrap_account_slice(&raw) };
    let expected = if need_signer && flags[1] == 0 {
        Err(ProgramError::MissingRequiredSignature)
    } else if need_writable && flags[2] == 0 {
        Err(ProgramError::Immutable)
    } else {
        Ok(())
    };
    // The paired path crosses an error-enum conversion. Verify the native
    // comparison directly. The exhaustive runtime test covers the conversion.
    if need_signer && need_writable {
        let native = if flags[1] == 0 {
            Err(hopper_native::ProgramError::MissingRequiredSignature)
        } else if flags[2] == 0 {
            Err(hopper_native::ProgramError::Immutable)
        } else {
            Ok(())
        };
        assert_eq!(raw[0].require_signer_and_writable(), native);
    } else {
        assert_eq!(
            views[0].expect_signer_writable(need_signer, need_writable),
            expected
        );
    }
}
