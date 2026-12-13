//! Three-account proof inputs shared by the full and skip-only readers.
//! Compare each implementation to the same physical record boundaries.
use super::*;
use core::mem::size_of;
use core::sync::atomic::{AtomicPtr, AtomicU8, AtomicUsize, Ordering};

pub(super) const LEN: usize = frame_len(3);
pub(super) const TRAILER: usize = MAX_IX + 32;
const SHORT: usize = next_record_offset(0, 0) - RuntimeAccount::SIZE;
const LONG: usize = next_record_offset(0, 1) - RuntimeAccount::SIZE;
const _: () = assert!(MAX_DL == 8 && MAX_IX == 8 && RuntimeAccount::SIZE == 88);

// Each Kani harness runs on one thread. Only this harness's checked frame
// has registered offsets. Check the parser's own result before using the
// equivalent concrete offset to bound the next symbolic memory read.
static FRAME: AtomicPtr<u8> = AtomicPtr::new(core::ptr::null_mut());
static BOUNDARIES: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];

// The raw witness is installed only around the full reader call. Every
// replacement first proves equality with the value computed by the reader.
static RAW_FRAME: AtomicPtr<u8> = AtomicPtr::new(core::ptr::null_mut());
static MARKERS: [AtomicU8; 3] = [const { AtomicU8::new(0) }; 3];

pub(in crate::raw_input) fn materialized_count(first: *mut u8, actual: usize) -> usize {
    let base = RAW_FRAME.load(Ordering::Relaxed);
    if base.is_null() {
        return actual;
    }
    assert!(core::ptr::eq(first, base.wrapping_add(8)));
    assert_eq!(actual, 3);
    3
}

pub(in crate::raw_input) fn materialized_marker(slot: usize, actual: u8) -> u8 {
    if RAW_FRAME.load(Ordering::Relaxed).is_null() {
        return actual;
    }
    let expected = MARKERS[slot].load(Ordering::Relaxed);
    assert_eq!(actual, expected);
    expected
}

pub(in crate::raw_input) fn materialized_cursor(slot: usize, actual: *mut u8) -> *mut u8 {
    let base = RAW_FRAME.load(Ordering::Relaxed);
    if base.is_null() {
        return actual;
    }
    let expected = base.wrapping_add(BOUNDARIES[slot].load(Ordering::Relaxed));
    assert!(core::ptr::eq(actual, expected));
    expected
}

pub(in crate::raw_input) fn checked_position(buf: &[u8], slot: usize, actual: usize) -> usize {
    if !core::ptr::eq(buf.as_ptr(), FRAME.load(Ordering::Relaxed)) {
        return actual;
    }
    let expected = BOUNDARIES[slot].load(Ordering::Relaxed);
    assert_eq!(actual, expected);
    expected
}

pub(super) trait Record: Sized {
    const MARKER: u8;
    fn build() -> Self;
}

#[repr(C)]
pub(super) struct Canonical<const BODY: usize> {
    header: [u8; 80],
    data_len: u64,
    body: [u8; BODY],
}

impl<const BODY: usize> Record for Canonical<BODY> {
    const MARKER: u8 = u8::MAX;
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
pub(super) struct Duplicate<const SLOT: u8>([u8; 8]);

impl<const SLOT: u8> Record for Duplicate<SLOT> {
    const MARKER: u8 = SLOT;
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

pub(super) fn verify<
    A: Record,
    B: Record,
    C: Record,
    const PAD: usize,
    const CAP: usize,
    const CHECKED: bool,
>() {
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

    let markers = [A::MARKER, B::MARKER, C::MARKER];
    if CHECKED || CAP == 4 {
        for (index, value) in boundaries.iter().enumerate() {
            BOUNDARIES[index].store(*value, Ordering::Relaxed);
        }
    }
    if CHECKED {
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
        if CAP == 4 {
            for (slot, marker) in markers.iter().enumerate() {
                MARKERS[slot].store(*marker, Ordering::Relaxed);
            }
            RAW_FRAME.store(base, Ordering::Relaxed);
        }
        let mut views = [const { MaybeUninit::uninit() }; CAP];
        // SAFETY: the record builders initialize the entire aligned frame.
        let (id, count, ix) = unsafe { deserialize_accounts::<CAP>(base, &mut views) };
        RAW_FRAME.store(core::ptr::null_mut(), Ordering::Relaxed);
        assert_eq!(count, 3.min(CAP));
        for (slot, view) in views[..count].iter().enumerate() {
            let expected = boundaries[resolve_canonical(&markers, slot)];
            // SAFETY: the reader returned this slot as initialized.
            let actual = unsafe { view.assume_init_ref() }.raw_ptr().cast::<u8>();
            assert!(core::ptr::eq(actual, base.wrapping_add(expected)));
        }
        assert_eq!(ix.len(), len);
        assert!(core::ptr::eq(ix.as_ptr(), base.wrapping_add(ix_start)));
        assert!(core::ptr::eq(
            id.as_array().as_ptr(),
            base.wrapping_add(ix_start + len)
        ));
    }
}

pub(super) type Empty = Canonical<SHORT>;
pub(super) type Nonempty = Canonical<LONG>;
pub(super) type First = Duplicate<0>;
pub(super) type Second = Duplicate<1>;

macro_rules! layouts {
    ($case:ident) => {
        $case!(empty_empty_empty, Empty, Empty, Empty);
        $case!(empty_empty_nonempty, Empty, Empty, Nonempty);
        $case!(empty_empty_first, Empty, Empty, First);
        $case!(empty_empty_second, Empty, Empty, Second);
        $case!(empty_nonempty_empty, Empty, Nonempty, Empty);
        $case!(empty_nonempty_nonempty, Empty, Nonempty, Nonempty);
        $case!(empty_nonempty_first, Empty, Nonempty, First);
        $case!(empty_nonempty_second, Empty, Nonempty, Second);
        $case!(empty_first_empty, Empty, First, Empty);
        $case!(empty_first_nonempty, Empty, First, Nonempty);
        $case!(empty_first_first, Empty, First, First);
        $case!(empty_first_second, Empty, First, Second);
        $case!(nonempty_empty_empty, Nonempty, Empty, Empty);
        $case!(nonempty_empty_nonempty, Nonempty, Empty, Nonempty);
        $case!(nonempty_empty_first, Nonempty, Empty, First);
        $case!(nonempty_empty_second, Nonempty, Empty, Second);
        $case!(nonempty_nonempty_empty, Nonempty, Nonempty, Empty);
        $case!(nonempty_nonempty_nonempty, Nonempty, Nonempty, Nonempty);
        $case!(nonempty_nonempty_first, Nonempty, Nonempty, First);
        $case!(nonempty_nonempty_second, Nonempty, Nonempty, Second);
        $case!(nonempty_first_empty, Nonempty, First, Empty);
        $case!(nonempty_first_nonempty, Nonempty, First, Nonempty);
        $case!(nonempty_first_first, Nonempty, First, First);
        $case!(nonempty_first_second, Nonempty, First, Second);
    };
}
pub(super) use layouts;
