//! Compare the skip-only reader and the checked parser against the same
//! physical record boundaries. The nine possible data lengths occupy two
//! aligned record sizes. A duplicate occupies eight bytes.
use super::*;
use core::mem::size_of;
use core::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

const LEN: usize = frame_len(3);
const TRAILER: usize = MAX_IX + 32;
const SHORT: usize = next_record_offset(0, 0) - RuntimeAccount::SIZE;
const LONG: usize = next_record_offset(0, 1) - RuntimeAccount::SIZE;
const _: () = assert!(MAX_DL == 8 && MAX_IX == 8 && RuntimeAccount::SIZE == 88);

// Each Kani harness runs on one thread. Only this harness's checked frame
// has registered offsets. Check the parser's own result before using the
// equivalent concrete offset to bound the next symbolic memory read.
static FRAME: AtomicPtr<u8> = AtomicPtr::new(core::ptr::null_mut());
static BOUNDARIES: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];

pub(in crate::raw_input) fn checked_position(buf: &[u8], slot: usize, actual: usize) -> usize {
    if !core::ptr::eq(buf.as_ptr(), FRAME.load(Ordering::Relaxed)) {
        return actual;
    }
    let expected = BOUNDARIES[slot].load(Ordering::Relaxed);
    assert_eq!(actual, expected);
    expected
}

trait Record: Sized {
    fn build() -> Self;
}

#[repr(C)]
struct Canonical<const BODY: usize> {
    header: [u8; 80],
    data_len: u64,
    body: [u8; BODY],
}

impl<const BODY: usize> Record for Canonical<BODY> {
    fn build() -> Self {
        let len = if BODY == SHORT {
            0
        } else {
            assert_eq!(BODY, LONG);
            let bytes: u8 = kani::any();
            kani::assume(bytes > 0 && usize::from(bytes) <= MAX_DL);
            usize::from(bytes)
        };
        assert_eq!(size_of::<Self>(), next_record_offset(0, len));
        let mut header = [0; 80];
        header[0] = u8::MAX;
        Self {
            header,
            data_len: (len as u64).to_le(),
            body: [0; BODY],
        }
    }
}

#[repr(transparent)]
struct Duplicate<const SLOT: u8>([u8; 8]);

impl<const SLOT: u8> Record for Duplicate<SLOT> {
    fn build() -> Self {
        Self([SLOT, 0, 0, 0, 0, 0, 0, 0])
    }
}

#[repr(C, align(8))]
struct Input<A, B, C, const PAD: usize> {
    count: u64,
    first: A,
    second: B,
    third: C,
    instruction_len: u64,
    tail: [u8; TRAILER],
    padding: [u8; PAD],
}

fn verify<A: Record, B: Record, C: Record, const PAD: usize, const CHECKED: bool>() {
    let bytes: u8 = kani::any();
    kani::assume(usize::from(bytes) <= MAX_IX);
    let len = usize::from(bytes);
    let mut frame = Input::<A, B, C, PAD> {
        count: 3u64.to_le(),
        first: A::build(),
        second: B::build(),
        third: C::build(),
        instruction_len: u64::from(bytes).to_le(),
        tail: kani::any(),
        padding: [0; PAD],
    };
    let second = 8 + size_of::<A>();
    let third = second + size_of::<B>();
    let boundaries = [8, second, third, third + size_of::<C>()];
    let ix_start = boundaries[3] + 8;
    assert_eq!(ix_start + TRAILER + PAD, LEN);
    assert_eq!(core::mem::size_of_val(&frame), LEN);
    let base = core::ptr::addr_of_mut!(frame).cast::<u8>();

    if CHECKED {
        for (index, value) in boundaries.iter().enumerate() {
            BOUNDARIES[index].store(*value, Ordering::Relaxed);
        }
        FRAME.store(base, Ordering::Relaxed);
        // SAFETY: all fields are initialized. Their sizes sum to the size of
        // the object, excluding padding between fields.
        let input = unsafe { core::slice::from_raw_parts(base, LEN) };
        let oracle = parse_instruction_frame_checked(input).expect("a legal three-account frame");
        FRAME.store(core::ptr::null_mut(), Ordering::Relaxed);
        assert_eq!(oracle.account_count, 3);
        for (index, position) in boundaries[..3].iter().enumerate() {
            assert_eq!(oracle.slot_offsets[index], *position);
        }
        assert_eq!(oracle.instruction_data_range.start, ix_start);
        assert_eq!(oracle.instruction_data_range.end, ix_start + len);
        assert_eq!(oracle.program_id_offset, ix_start + len);
    } else {
        let mut views = [MaybeUninit::uninit()];
        // SAFETY: the shape builders produce a complete aligned loader frame.
        let (id, count, ix) = unsafe { deserialize_accounts::<1>(base, &mut views) };
        assert_eq!(count, 1);
        // SAFETY: the reader initialized the first view it returned.
        let first = unsafe { views[0].assume_init_ref() }.raw_ptr().cast::<u8>();
        assert!(core::ptr::eq(first, base.wrapping_add(boundaries[0])));
        assert_eq!(ix.len(), len);
        assert!(core::ptr::eq(ix.as_ptr(), base.wrapping_add(ix_start)));
        assert!(core::ptr::eq(
            id.as_array().as_ptr(),
            base.wrapping_add(ix_start + len)
        ));
    }
}

type Empty = Canonical<SHORT>;
type Nonempty = Canonical<LONG>;
type First = Duplicate<0>;
type Second = Duplicate<1>;

macro_rules! layout {
    ($name:ident, $a:ty, $b:ty, $c:ty) => {
        mod $name {
            use super::*;
            const PAD: usize =
                LEN - 16 - TRAILER - size_of::<$a>() - size_of::<$b>() - size_of::<$c>();
            #[kani::proof]
            #[kani::solver(kissat)]
            #[kani::unwind(10)]
            fn checked() {
                verify::<$a, $b, $c, PAD, true>();
            }
            #[kani::proof]
            #[kani::solver(kissat)]
            #[kani::unwind(10)]
            fn raw() {
                verify::<$a, $b, $c, PAD, false>();
            }
        }
    };
}

layout!(empty_empty_empty, Empty, Empty, Empty);
layout!(empty_empty_nonempty, Empty, Empty, Nonempty);
layout!(empty_empty_first, Empty, Empty, First);
layout!(empty_empty_second, Empty, Empty, Second);
layout!(empty_nonempty_empty, Empty, Nonempty, Empty);
layout!(empty_nonempty_nonempty, Empty, Nonempty, Nonempty);
layout!(empty_nonempty_first, Empty, Nonempty, First);
layout!(empty_nonempty_second, Empty, Nonempty, Second);
layout!(empty_first_empty, Empty, First, Empty);
layout!(empty_first_nonempty, Empty, First, Nonempty);
layout!(empty_first_first, Empty, First, First);
layout!(empty_first_second, Empty, First, Second);
layout!(nonempty_empty_empty, Nonempty, Empty, Empty);
layout!(nonempty_empty_nonempty, Nonempty, Empty, Nonempty);
layout!(nonempty_empty_first, Nonempty, Empty, First);
layout!(nonempty_empty_second, Nonempty, Empty, Second);
layout!(nonempty_nonempty_empty, Nonempty, Nonempty, Empty);
layout!(nonempty_nonempty_nonempty, Nonempty, Nonempty, Nonempty);
layout!(nonempty_nonempty_first, Nonempty, Nonempty, First);
layout!(nonempty_nonempty_second, Nonempty, Nonempty, Second);
layout!(nonempty_first_empty, Nonempty, First, Empty);
layout!(nonempty_first_nonempty, Nonempty, First, Nonempty);
layout!(nonempty_first_first, Nonempty, First, First);
layout!(nonempty_first_second, Nonempty, First, Second);
