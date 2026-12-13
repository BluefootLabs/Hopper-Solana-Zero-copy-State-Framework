//! Check all marker pairs, account data lengths and instruction lengths of
//! the original two-slot oracle model. Each slot has nine canonical encodings
//! and one duplicate encoding with a symbolic marker in 0..255.
use super::super::proof_fixture::bounded_frame;
use super::*;

const LEN: usize = frame_len(2);
const TRAILER_CAPACITY: usize = MAX_IX + 32;

#[repr(C, align(8))]
struct Input<const A: usize, const B: usize, const R: usize> {
    count: u64,
    first: [u8; A],
    second: [u8; B],
    instruction_len: u64,
    trailer: [u8; TRAILER_CAPACITY],
    remaining: [u8; R],
}

const fn canonical<const DATA: usize, const SIZE: usize>() -> [u8; SIZE] {
    assert!(SIZE == next_record_offset(0, DATA));
    let frame = bounded_frame::<1, { frame_len(1) }>([u8::MAX], [DATA], 0);
    let mut record = [0; SIZE];
    let mut i = 0;
    while i < SIZE {
        record[i] = frame[8 + i];
        i += 1;
    }
    record
}

fn duplicate() -> [u8; 8] {
    let marker: u8 = kani::any();
    kani::assume(marker != u8::MAX);
    let mut record = [0; 8];
    record[0] = marker;
    record
}

fn check<const A: usize, const B: usize, const R: usize>(first: [u8; A], second: [u8; B]) {
    let m0 = first[0];
    let m1 = second[0];
    let instruction_len: u8 = kani::any();
    kani::assume(usize::from(instruction_len) <= MAX_IX);
    let data = Input::<A, B, R> {
        count: 2u64.to_le(),
        first,
        second,
        instruction_len: u64::from(instruction_len).to_le(),
        trailer: kani::any(),
        remaining: [0; R],
    };
    assert_eq!(8 + A + B + 8 + TRAILER_CAPACITY + R, LEN);
    assert_eq!(core::mem::size_of_val(&data), LEN);
    // SAFETY: all fields are initialized. Their sizes sum to the size of the
    // complete object, excluding any interior or trailing padding.
    let bytes = unsafe { core::slice::from_raw_parts(core::ptr::addr_of!(data).cast::<u8>(), LEN) };
    let result = parse_instruction_frame_checked(bytes);
    if m0 != u8::MAX {
        assert!(
            matches!(result, Err(FrameError::MalformedDuplicateMarker { slot: 0, marker }) if marker == m0)
        );
    } else if m1 != u8::MAX && m1 != 0 {
        assert!(
            matches!(result, Err(FrameError::MalformedDuplicateMarker { slot: 1, marker }) if marker == m1)
        );
    } else {
        assert!(result.is_ok());
    }
}

const fn remaining(a: usize, b: usize) -> usize {
    LEN - 8 - a - b - 8 - TRAILER_CAPACITY
}

macro_rules! second {
    ($name:ident, $size:expr, $record:expr) => {
        #[kani::proof]
        #[kani::solver(kissat)]
        #[kani::unwind(10)]
        fn $name() {
            const B: usize = $size;
            check::<A, B, { remaining(A, B) }>(first(), $record);
        }
    };
}

macro_rules! second_canonical {
    ($name:ident, $length:literal) => {
        second!($name, next_record_offset(0, $length), {
            const RECORD: [u8; B] = canonical::<$length, B>();
            RECORD
        });
    };
}

macro_rules! first {
    ($name:ident, $size:expr, $record:expr) => {
        mod $name {
            use super::*;
            const A: usize = $size;
            fn first() -> [u8; A] {
                $record
            }
            second!(duplicate_second, 8, duplicate());
            second_canonical!(canonical_0, 0);
            second_canonical!(canonical_1, 1);
            second_canonical!(canonical_2, 2);
            second_canonical!(canonical_3, 3);
            second_canonical!(canonical_4, 4);
            second_canonical!(canonical_5, 5);
            second_canonical!(canonical_6, 6);
            second_canonical!(canonical_7, 7);
            second_canonical!(canonical_8, 8);
        }
    };
}

macro_rules! first_canonical {
    ($name:ident, $length:literal) => {
        first!($name, next_record_offset(0, $length), {
            const RECORD: [u8; A] = canonical::<$length, A>();
            RECORD
        });
    };
}

first!(duplicate_first, 8, duplicate());
first_canonical!(first_0, 0);
first_canonical!(first_1, 1);
first_canonical!(first_2, 2);
first_canonical!(first_3, 3);
first_canonical!(first_4, 4);
first_canonical!(first_5, 5);
first_canonical!(first_6, 6);
first_canonical!(first_7, 7);
first_canonical!(first_8, 8);
