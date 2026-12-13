//! Isolated proof of the Solana-only suffix copy in verify_program_address.
//! The receipt check compares this block to the measured patch.
#[cfg(kani)]
#[kani::proof]
#[kani::unwind(35)]
fn suffix_has_the_same_bytes() {
    let program_id = &hopper_native::Address::new_from_array(kani::any());
    let bump: &u8 = &kani::any();
    let mut reference = [0u8; 33];
    reference[0] = *bump;
    reference[1..].copy_from_slice(program_id.as_ref());

    let mut suffix = [0u8; 33];
    suffix[0] = *bump;
    // Match the four word reads used by address_eq so an inlined
    // owner guard can supply these values without another ID load.
    let (words, _) = program_id.as_array().as_chunks::<8>();
    let (slots, _) = suffix[1..].as_chunks_mut::<8>();
    for (slot, word) in slots.iter_mut().zip(words) {
        *slot = *word;
    }

    assert!(suffix == reference);
}
