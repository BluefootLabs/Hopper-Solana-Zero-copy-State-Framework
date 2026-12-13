use super::next_record_offset;

/// Covers every alignment residue and one full alignment step.
pub(super) const MAX_DL: usize = 8;

/// Bound on the symbolic instruction-data length.
pub(super) const MAX_IX: usize = 8;

/// Recognizable instruction-data filler.
const IX_SENTINEL: [u8; MAX_IX] = [0xA5; MAX_IX];
/// Recognizable program-id trailer.
pub(super) const PID_SENTINEL: [u8; 32] = [0xC4; 32];
/// The general encoder writes the ID in four steps to bound loop unwinding.
const PID_WORD: [u8; 8] = [0xC4; 8];

/// Write the loader records, instruction data and program ID into a zeroed
/// buffer. Return the first offset after the ID. The differential proofs
/// check this encoding with an independent bounds-checked reader.
pub(super) fn write_frame<const N: usize>(
    buf: &mut [u8],
    markers: &[u8; N],
    data_lens: &[usize; N],
    ix_len: usize,
) -> usize {
    buf[0..8].copy_from_slice(&(N as u64).to_le_bytes());
    let mut pos = 8usize;
    let mut i = 0;
    while i < N {
        buf[pos] = markers[i];
        if markers[i] == u8::MAX {
            // Canonical record: `data_len` lives at header offset 80.
            // Body bytes (data, realloc reserve, padding, rent epoch)
            // stay concrete zero to keep CBMC tractable.
            buf[pos + 80..pos + 88].copy_from_slice(&(data_lens[i] as u64).to_le_bytes());
            pos = next_record_offset(pos, data_lens[i]);
        } else {
            // Duplicate slot: marker byte + 7 zero padding bytes.
            pos += 8;
        }
        i += 1;
    }
    buf[pos..pos + 8].copy_from_slice(&(ix_len as u64).to_le_bytes());
    pos += 8;
    buf[pos..pos + ix_len].copy_from_slice(&IX_SENTINEL[..ix_len]);
    pos += ix_len;
    // Program id written as 4x 8-byte words (never one 32-byte copy):
    // keeps the harness free of any 32-iteration memcpy loop.
    let mut w = 0;
    while w < 4 {
        buf[pos + w * 8..pos + w * 8 + 8].copy_from_slice(&PID_WORD);
        w += 1;
    }
    pos + 32
}

/// Encode the two-slot proof input in a zeroed, exactly sized buffer.
pub(super) fn write_two_slot_frame(
    buf: &mut [u8],
    class_minimum: usize,
    data_len: usize,
    marker: u8,
) -> usize {
    // The two-slot proofs check that slot 1 has the same offset for this
    // whole length class. A fixed offset lets CBMC keep the count and
    // first marker concrete.
    let second = next_record_offset(8, class_minimum);
    buf[..8].copy_from_slice(&2u64.to_le_bytes());
    buf[8] = u8::MAX;
    buf[8 + 80..8 + 88].copy_from_slice(&(data_len as u64).to_le_bytes());
    buf[second] = marker;
    let program_id = second + 8 + 8;
    let end = program_id + PID_SENTINEL.len();
    buf[program_id..end].copy_from_slice(&PID_SENTINEL);
    end
}

pub(super) const fn bounded_frame_len(slots: usize) -> usize {
    8 + slots * next_record_offset(0, MAX_DL) + 8 + MAX_IX + 32
}

/// Build an entire frame at compile time, leaving the loader reserve concrete.
pub(super) const fn bounded_frame<const N: usize, const LEN: usize>(
    markers: [u8; N],
    data_lens: [usize; N],
    ix_len: usize,
) -> [u8; LEN] {
    assert!(N <= u8::MAX as usize && LEN == bounded_frame_len(N));
    assert!(MAX_DL <= u8::MAX as usize && MAX_IX <= u8::MAX as usize && ix_len <= MAX_IX);
    let mut bytes = [0; LEN];
    bytes[0] = N as u8;
    let mut pos = 8;
    let mut slot = 0;
    while slot < N {
        bytes[pos] = markers[slot];
        if markers[slot] == u8::MAX {
            assert!(data_lens[slot] <= MAX_DL);
            bytes[pos + 80] = data_lens[slot] as u8;
            pos = next_record_offset(pos, data_lens[slot]);
        } else {
            pos += 8;
        }
        slot += 1;
    }
    bytes[pos] = ix_len as u8;
    pos += 8;
    let mut i = 0;
    while i < ix_len {
        bytes[pos + i] = IX_SENTINEL[i];
        i += 1;
    }
    pos += ix_len;
    i = 0;
    while i < PID_SENTINEL.len() {
        bytes[pos + i] = PID_SENTINEL[i];
        i += 1;
    }
    bytes
}

pub(super) const ONE_FRAME_LEN: usize = bounded_frame_len(1);

pub(super) const fn one_frame(data_len: usize, ix_len: usize) -> [u8; ONE_FRAME_LEN] {
    bounded_frame([u8::MAX], [data_len], ix_len)
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;

    #[test]
    fn one_slot_frames_equal_the_general_encoding() {
        for data_len in 0..=MAX_DL {
            for ix_len in 0..=MAX_IX {
                let mut reference = [0; ONE_FRAME_LEN];
                let end = write_frame(&mut reference, &[u8::MAX], &[data_len], ix_len);
                assert_eq!(end, next_record_offset(8, data_len) + 8 + ix_len + 32);
                assert_eq!(one_frame(data_len, ix_len), reference);
            }
        }
    }

    #[test]
    fn two_account_fast_walk_inputs_equal_the_general_encoding() {
        const LEN: usize = bounded_frame_len(2);
        for second in [0, u8::MAX] {
            for first_len in 0..=MAX_DL {
                for second_len in 0..=MAX_DL {
                    let markers = [u8::MAX, second];
                    let lens = [first_len, second_len];
                    for ix_len in 0..=MAX_IX {
                        let mut reference = [0; LEN];
                        write_frame(&mut reference, &markers, &lens, ix_len);
                        assert_eq!(bounded_frame(markers, lens, ix_len), reference);
                    }
                }
            }
        }
    }

    #[test]
    fn two_slot_frames_equal_the_general_encoding() {
        for data_len in 0..=MAX_DL {
            let len = next_record_offset(8, data_len) + 8 + 8 + PID_SENTINEL.len();
            let class_minimum = usize::from(data_len != 0);
            let mut reference = std::vec![0; len];
            let mut fixed = std::vec![0; len];
            for marker in 1..u8::MAX {
                reference.fill(0);
                fixed.fill(0);
                let reference_end =
                    write_frame(&mut reference, &[u8::MAX, marker], &[data_len, 0], 0);
                let end = write_two_slot_frame(&mut fixed, class_minimum, data_len, marker);
                assert_eq!((reference_end, end), (len, len));
                assert_eq!(fixed, reference, "data length {data_len}, marker {marker}");
            }
        }
    }

    #[test]
    fn bounded_three_account_readers_agree_with_the_checked_parser() {
        use super::super::{deserialize_accounts, parse_instruction_frame_checked, FrameInfo};
        use core::mem::MaybeUninit;

        const LEN: usize = bounded_frame_len(3);
        #[repr(align(8))]
        struct Aligned([u8; LEN]);

        fn compare<const MAX: usize>(input: &mut Aligned, markers: [u8; 3], checked: &FrameInfo) {
            let base = input.0.as_mut_ptr();
            let mut slots = [const { MaybeUninit::uninit() }; MAX];
            // SAFETY: the encoder builds a complete, aligned loader frame with valid markers.
            let (id, count, ix) = unsafe { deserialize_accounts::<MAX>(base, &mut slots) };
            assert_eq!(count, MAX.min(checked.account_count));
            for (index, slot) in slots[..count].iter().enumerate() {
                let mut canonical = index;
                while markers[canonical] != u8::MAX {
                    canonical = usize::from(markers[canonical]);
                }
                // SAFETY: the reader initialized the first `count` slots.
                let pointer = unsafe { slot.assume_init_ref() }.raw_ptr().cast::<u8>();
                assert_eq!(pointer, base.wrapping_add(checked.slot_offsets[canonical]));
            }
            let expected_ix = &input.0[checked.instruction_data_range.clone()];
            assert!(core::ptr::eq(ix, expected_ix));
            assert_eq!(
                id.as_array().as_ptr(),
                base.wrapping_add(checked.program_id_offset)
            );
            assert_eq!(id.as_array(), &PID_SENTINEL);
        }

        let mut distinct = 0;
        for second in [0, u8::MAX] {
            for third in [0, 1, u8::MAX] {
                let markers = [u8::MAX, second, third];
                for a in 0..=MAX_DL {
                    for b in 0..=MAX_DL {
                        for c in 0..=MAX_DL {
                            let lens = [a, b, c];
                            for ix_len in 0..=MAX_IX {
                                let mut input = Aligned([0; LEN]);
                                write_frame(&mut input.0, &markers, &lens, ix_len);
                                assert_eq!(input.0, bounded_frame(markers, lens, ix_len));
                                // Duplicate slots encode no data length. Compare each encoding once.
                                if (second != u8::MAX && b != 0) || (third != u8::MAX && c != 0) {
                                    continue;
                                }
                                let checked = parse_instruction_frame_checked(&input.0).unwrap();
                                assert_eq!(checked.account_count, 3);
                                assert_eq!(checked.instruction_data_range.len(), ix_len);
                                compare::<4>(&mut input, markers, &checked);
                                compare::<1>(&mut input, markers, &checked);
                                distinct += 1;
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(
            distinct,
            (MAX_DL + 1) * (MAX_DL + 2) * (MAX_DL + 3) * (MAX_IX + 1)
        );
    }
}
