//! Prove the scan against the checked loader parser, then prove the owned
//! frame copies each byte of any program ID from the returned trailer.
use super::super::proof_fixture::bounded_frame;
use super::*;
const LEN: usize = frame_len(2);
const fn tail(a: usize, b: usize, m: u8) -> usize {
    let second = next_record_offset(8, a);
    if m == 255 {
        next_record_offset(second, b)
    } else {
        second + 8
    }
}
const fn prefix<const P: usize>(a: usize, b: usize, m: u8) -> [u8; P] {
    let all = bounded_frame::<2, LEN>([255, m], [a, b], 0);
    let mut result = [0; P];
    let mut i = 0;
    while i < P {
        result[i] = all[i];
        i += 1;
    }
    result
}
#[repr(C, align(8))]
struct Input<const P: usize, const R: usize> {
    prefix: [u8; P],
    len: u64,
    tail: [u8; 40],
    remaining: [u8; R],
}
fn check<const A: usize, const B: usize, const M: u8, const P: usize, const R: usize>() {
    let n: u8 = kani::any();
    kani::assume(n <= 8);
    assert_eq!(P, tail(A, B, M));
    assert_eq!(P + 8 + 40 + R, LEN);
    assert_eq!(core::mem::size_of::<Input<P, R>>(), LEN);
    let mut input = Input::<P, R> {
        prefix: const { prefix::<P>(A, B, M) },
        len: u64::from(n).to_le(),
        tail: kani::any(),
        remaining: [0; R],
    };
    let ptr = core::ptr::addr_of_mut!(input).cast::<u8>();
    // SAFETY: all fields are initialized, and their sizes sum to the entire object size.
    let bytes = unsafe { core::slice::from_raw_parts(ptr, LEN) };
    let oracle = parse_instruction_frame_checked(bytes)
        .expect("oracle must accept a well-formed loader frame");

    let base = bytes.as_ptr() as usize;
    // SAFETY: this aligned frame agrees with the checked loader encoding.
    let (start, count, ix, id) = unsafe { scan_frame_parts(ptr) };

    assert_eq!(count, 2);
    assert_eq!(start as usize - base, 8);
    assert_eq!(ix.len(), oracle.instruction_data_range.len());
    assert_eq!(
        ix.as_ptr() as usize - base,
        oracle.instruction_data_range.start
    );

    let expected_id: &[u8; 32] = bytes[oracle.program_id_offset..oracle.program_id_offset + 32]
        .try_into()
        .unwrap();
    assert!(core::ptr::eq(id, expected_id));

    assert_eq!(ix.len(), usize::from(n));
}

macro_rules! layout {
    ($name:ident, $second:literal, $marker:expr) => {
        #[kani::proof]
        #[kani::solver(kissat)]
        #[kani::unwind(10)]
        fn $name() {
            const P: usize = tail(FIRST, $second, $marker);
            check::<FIRST, $second, { $marker }, P, { LEN - P - 48 }>();
        }
    };
}
macro_rules! first {
    ($name:ident, $first:literal) => {
        mod $name {
            use super::*;
            const FIRST: usize = $first;
            layout!(duplicate, 0, 0);
            layout!(canonical_0, 0, u8::MAX);
            layout!(canonical_1, 1, u8::MAX);
            layout!(canonical_2, 2, u8::MAX);
            layout!(canonical_3, 3, u8::MAX);
            layout!(canonical_4, 4, u8::MAX);
            layout!(canonical_5, 5, u8::MAX);
            layout!(canonical_6, 6, u8::MAX);
            layout!(canonical_7, 7, u8::MAX);
            layout!(canonical_8, 8, u8::MAX);
        }
    };
}
first!(first_0, 0);
first!(first_1, 1);
first!(first_2, 2);
first!(first_3, 3);
first!(first_4, 4);
first!(first_5, 5);
first!(first_6, 6);
first!(first_7, 7);
first!(first_8, 8);

#[kani::proof]
#[kani::solver(kissat)]
#[kani::unwind(10)]
fn materialization_copies_any_id() {
    let id: [u8; 32] = kani::any();
    let byte: u8 = kani::any();
    kani::assume(byte < 32);
    let mut start = 0u8;
    let count: usize = kani::any();
    let len: u8 = kani::any();
    kani::assume(usize::from(len) <= MAX_IX);
    static mut PAYLOAD: [u8; MAX_IX] = [0; MAX_IX];
    // SAFETY: this single-threaded harness initializes the static allocation
    // before forming the only reference to it, and never writes to it again.
    let ix: &'static [u8] = unsafe {
        let storage = core::ptr::addr_of_mut!(PAYLOAD);
        storage.write(kani::any());
        core::slice::from_raw_parts(storage.cast::<u8>(), usize::from(len))
    };
    let parts = (&mut start as *mut u8, count, ix, &id as *const [u8; 32]);
    // SAFETY: the ID is a complete initialized 32-byte array.
    let frame = unsafe { materialize_scanned_frame(parts) };
    assert_eq!(frame.accounts_start, parts.0);
    assert_eq!(frame.account_count, count);
    assert!(core::ptr::eq(frame.instruction_data, ix));
    assert_eq!(
        frame.program_id.as_array()[usize::from(byte)],
        id[usize::from(byte)]
    );
}
