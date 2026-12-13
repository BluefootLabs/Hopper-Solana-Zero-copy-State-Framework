use super::super::proof_fixture::bounded_frame;
use super::*;
const LEN: usize = frame_len(2);
fn fixed<const A: usize, const B: usize, const M: u8, const IX: usize>() {
    let mut frame = AlignedBuf::<LEN>(const { bounded_frame([255, M], [A, B], IX) });
    assert_frame_agreement::<2, 4, LEN>(&mut frame, [255, M], IX);
}

macro_rules! instruction {
    ($name:ident,$ix:literal) => {
        #[kani::proof]
        #[kani::solver(kissat)]
        #[kani::unwind(10)]
        fn $name() {
            fixed::<FIRST, SECOND, MARKER, $ix>();
        }
    };
}
macro_rules! account {
    ($name:ident,$second:literal,$marker:expr) => {
        mod $name {
            use super::*;
            const SECOND: usize = $second;
            const MARKER: u8 = $marker;
            instruction!(ix_0, 0);
            instruction!(ix_1, 1);
            instruction!(ix_2, 2);
            instruction!(ix_3, 3);
            instruction!(ix_4, 4);
            instruction!(ix_5, 5);
            instruction!(ix_6, 6);
            instruction!(ix_7, 7);
            instruction!(ix_8, 8);
        }
    };
}
macro_rules! first {
    ($name:ident,$first:literal) => {
        mod $name {
            use super::*;
            const FIRST: usize = $first;
            account!(duplicate, 0, 0);
            account!(canonical_0, 0, u8::MAX);
            account!(canonical_1, 1, u8::MAX);
            account!(canonical_2, 2, u8::MAX);
            account!(canonical_3, 3, u8::MAX);
            account!(canonical_4, 4, u8::MAX);
            account!(canonical_5, 5, u8::MAX);
            account!(canonical_6, 6, u8::MAX);
            account!(canonical_7, 7, u8::MAX);
            account!(canonical_8, 8, u8::MAX);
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
