use super::three_account_frames::*;
use core::mem::size_of;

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
                verify::<$a, $b, $c, PAD, 1, true>();
            }
            #[kani::proof]
            #[kani::solver(kissat)]
            #[kani::unwind(10)]
            fn raw() {
                verify::<$a, $b, $c, PAD, 1, false>();
            }
        }
    };
}

layouts!(layout);
