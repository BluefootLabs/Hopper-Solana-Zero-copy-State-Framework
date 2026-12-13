//! Independent exercise of the Solana-only copy using the exact measured block.
use hopper_native::Address;

fn compare(program_id: &Address, bump: &u8) {
    let mut reference = [0u8; 33];
    reference[0] = *bump;
    reference[1..].copy_from_slice(program_id.as_ref());
    let mut suffix = [0u8; 33];
    suffix[0] = *bump;
    // Keep a register free across the layout checks. Reuse three
    // owner words and fetch the last only when building the hash.
    let (words, _) = program_id.as_array().as_chunks::<8>();
    let (slots, _) = suffix[1..].as_chunks_mut::<8>();
    for (slot, word) in slots[..3].iter_mut().zip(words) {
        *slot = *word;
    }
    #[repr(C, packed)]
    struct Tail(u64);
    // SAFETY: the last chunk contains eight initialized bytes.
    // Tail has byte alignment, every bit pattern is valid and
    // the shared program ID lives through the entire read.
    let last = unsafe { core::ptr::read_volatile(words[3].as_ptr().cast::<Tail>()) };
    slots[3] = last.0.to_ne_bytes();
    assert!(suffix == reference);
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(35)]
fn suffix_has_the_same_bytes() {
    compare(&Address::new_from_array(kani::any()), &kani::any());
}

#[test]
fn byte_aligned_ids() {
    #[repr(align(8))]
    struct Buffer([u8; 40]);
    let buf = Buffer(core::array::from_fn(|n| n as u8));
    for offset in 0..8 {
        // SAFETY: Address is a transparent, byte-aligned [u8; 32].
        let id = unsafe { &*buf.0.as_ptr().add(offset).cast::<Address>() };
        for bump in [0, 1, 127, 255] {
            compare(id, &bump);
        }
    }
}
