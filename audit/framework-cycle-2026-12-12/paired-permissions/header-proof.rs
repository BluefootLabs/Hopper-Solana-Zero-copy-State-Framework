#[cfg(kani)]
mod paired_permissions_proof {
    use super::*;
    #[repr(align(8))]
    struct Backing([u8; core::mem::size_of::<RuntimeAccount>()]);
    #[kani::proof]
    #[kani::solver(kissat)]
    fn all_header_words_keep_error_precedence() {
        let flags: [u8;4] = kani::any();
        let mut backing=Backing([0;core::mem::size_of::<RuntimeAccount>()]);
        backing.0[..4].copy_from_slice(&flags);
        // SAFETY: the complete aligned runtime header has a zero data length.
        let view=unsafe { AccountView::new_unchecked(backing.0.as_mut_ptr().cast()) };
        let expected = if view.is_signer_writable(true, true) {
            Ok(())
        } else if !view.is_signer() {
            Err(ProgramError::MissingRequiredSignature)
        } else if !view.is_writable() {
            Err(ProgramError::Immutable)
        } else {
            Ok(())
        };
        assert_eq!(view.require_signer_and_writable(), expected);
    }
}
