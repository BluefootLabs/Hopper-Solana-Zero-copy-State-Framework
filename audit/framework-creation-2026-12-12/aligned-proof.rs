//! Compile in a standalone crate depending on the runtime and native crates under test.
#[cfg(kani)]
#[kani::proof]
#[kani::solver(kissat)]
fn permission_lowering_matches_individual_requirements() {
    use hopper_native::{AccountView, RuntimeAccount};
    use hopper_runtime::{native_boundary::wrap_account_slice, ProgramError};

    let flags: [u8; 4] = kani::any();
    let need_signer: bool = kani::any();
    let need_writable: bool = kani::any();
    // Use an aligned byte array so Kani can model an unaligned read
    // spanning the signer and writable fields of the runtime record.
    #[repr(align(8))]
    struct Record([u8; core::mem::size_of::<RuntimeAccount>()]);
    let mut record = Record([0; core::mem::size_of::<RuntimeAccount>()]);
    record.0[..4].copy_from_slice(&flags);
    // SAFETY: The backing array covers the aligned zero-length account.
    // The record outlives the native and runtime views.
    let raw = unsafe { [AccountView::new_unchecked(record.0.as_mut_ptr().cast())] };
    // SAFETY: A native view has the same transparent representation as the runtime view.
    let views = unsafe { wrap_account_slice(&raw) };
    let expected = if need_signer && flags[1] == 0 {
        Err(ProgramError::MissingRequiredSignature)
    } else if need_writable && flags[2] == 0 {
        Err(ProgramError::Immutable)
    } else {
        Ok(())
    };
    assert_eq!(
        views[0].expect_signer_writable(need_signer, need_writable),
        expected
    );
}
