//! `Pod`, the canonical runtime-layer "safe to interpret from raw bytes" marker.
//!
//! Hopper's typed access primitives (`segment_ref`, `segment_mut`,
//! `raw_ref`, `raw_mut`, `read_data`) all overlay a `T` on a slice of
//! account bytes. That overlay is only sound if **every bit pattern of
//! the right size** decodes to a valid `T` and the type has alignment 1
//! (so the offset within the BPF input buffer is always valid for `T`).
//!
//! Requiring only `T: Copy` is too loose: `bool`, `char`, references,
//! and structs with padding are all
//! `Copy + Sized` but **not** safe to overlay on raw bytes. This module
//! carries the tightened marker.
//!
//! ## Contract
//!
//! Implementing `Pod` for a type `T` asserts all of:
//!
//! 1. Every `[u8; size_of::<T>()]` byte pattern represents a valid `T`.
//!    No "niches", no enum-discriminant invariants, no `bool`-style
//!    forbidden bit patterns.
//! 2. `align_of::<T>() == 1`, the type can be read from any byte
//!    offset of an account buffer without alignment fault.
//! 3. `T` contains no padding (`#[repr(C)]` with alignment-1 fields, or
//!    `#[repr(transparent)]` over a `Pod` type).
//! 4. `T` contains no internal pointers / references, overlay always
//!    yields data that's safe to `Copy`.
//!
//! Hopper's higher-layer macros (`#[hopper::state]`, `#[hopper::pod]`,
//! `hopper_layout!`) enforce these conditions at compile time and emit
//! the derived `unsafe impl Pod`. Hand-authored layouts opt in via
//! `unsafe impl Pod for MyLayout {}`.
//!
//! ## Compile-fail demonstration
//!
//! The following misuse patterns are rejected at compile time. Hopper's
//! `Pod + Zeroable` proof layer enforces field-level validity during macro
//! expansion, so every zero-copy access path rejects them automatically.
//!
//! `bool` is not Pod (the bit patterns `0x02..=0xFF` don't decode to
//! a valid `bool`):
//!
//! ```compile_fail
//! # use hopper_runtime::{AccountView, segment_borrow::SegmentBorrowRegistry};
//! # fn example(account: &AccountView, borrows: &mut SegmentBorrowRegistry) {
//! let _ = account.segment_ref::<bool>(borrows, 16, 1);
//! # }
//! ```
//!
//! `char` is not Pod (valid Unicode scalar values form a sparse set):
//!
//! ```compile_fail
//! # use hopper_runtime::{AccountView, segment_borrow::SegmentBorrowRegistry};
//! # fn example(account: &AccountView, borrows: &mut SegmentBorrowRegistry) {
//! let _ = account.segment_ref::<char>(borrows, 16, 4);
//! # }
//! ```
//!
//! A `#[repr(C)]` struct with implicit padding is not Pod because the
//! padding bytes would be part of the raw overlay contract:
//!
//! ```compile_fail
//! # use hopper_runtime::{AccountView, segment_borrow::SegmentBorrowRegistry};
//! # fn example(account: &AccountView, borrows: &mut SegmentBorrowRegistry) {
//! #[derive(Copy, Clone)]
//! #[repr(C)]
//! struct Padded {
//!     a: u8,
//!     // implicit 7 bytes of padding to align b
//!     b: u64,
//! }
//! let _ = account.segment_ref::<Padded>(borrows, 16, 16);
//! # }
//! ```
//!
//! A type-level user mis-spelling `unsafe impl Pod for Padded {}` can
//! still opt into an unsafe contract manually, but Hopper's macro entry
//! points reject that layout before emitting the impl.
//!
//! A well-formed primitive or wire type is accepted:
//!
//! ```ignore
//! # use hopper_runtime::{AccountView, segment_borrow::SegmentBorrowRegistry};
//! # fn example(account: &AccountView, borrows: &mut SegmentBorrowRegistry) {
//! let _: Result<hopper_runtime::SegRef<'_, [u8; 8]>, _> =
//!     account.segment_ref::<[u8; 8]>(borrows, 16, 8);
//! # }
//! ```
//!
//! ## Trait identity across layers
//!
//! Hopper re-exports [`hopper_native::Pod`] as the single Pod trait for the
//! stack. One `unsafe impl Pod for MyStruct {}` unlocks every Hopper access API
//! from the lowest-level `AccountView::raw_mut` up to `#[hopper::state]`-
//! generated accessors, across all crates, with no orphan-rule gymnastics.

// Re-export `hopper_native::Pod` directly so the "one canonical Pod"
// invariant holds end-to-end.
pub use hopper_native::{read_unaligned_value, Pod, ValuePod, Zeroable};

/// The bytes of a `Pod` value, as they are stored and as they go on the wire.
#[inline(always)]
pub fn bytes_of<T: Pod>(value: &T) -> &[u8] {
    // SAFETY: `Pod` excludes padding and pointers, so all `size_of::<T>()`
    // bytes of `value` are initialized. The slice borrows `value` for its own
    // lifetime, is not written through, and `u8` has no alignment to meet.
    unsafe {
        core::slice::from_raw_parts(
            core::ptr::from_ref(value).cast::<u8>(),
            core::mem::size_of::<T>(),
        )
    }
}

/// The bytes of a slice of `Pod` values, one value after another.
#[inline(always)]
pub fn bytes_of_slice<T: Pod>(values: &[T]) -> &[u8] {
    // SAFETY: as in `bytes_of`. A slice of `T` is `values.len()` values with
    // no bytes between them, because `Pod` has alignment 1 and no padding,
    // and `size_of_val` is their total length.
    unsafe {
        core::slice::from_raw_parts(values.as_ptr().cast::<u8>(), core::mem::size_of_val(values))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_pod<T: Pod>() {}

    #[test]
    fn a_pod_value_and_a_slice_of_them_read_as_their_bytes() {
        let key = crate::address::Address::new([7u8; 32]);
        assert_eq!(bytes_of(&key), &[7u8; 32]);
        let pair = [[1u8, 2], [3, 4]];
        assert_eq!(bytes_of_slice(&pair), &[1, 2, 3, 4]);
        assert!(bytes_of_slice::<[u8; 2]>(&[]).is_empty());
        // The view is the value's own memory.
        assert_eq!(bytes_of(&key).as_ptr(), key.as_array().as_ptr());
    }

    #[test]
    fn primitives_are_pod() {
        assert_pod::<u8>();
        assert_pod::<i8>();
        assert_pod::<[u8; 32]>();
    }

    #[test]
    fn address_satisfies_pod() {
        // `Address` is declared `#[repr(transparent)] [u8; 32]` with a
        // hand-rolled `unsafe impl Pod`. Under the native backend that
        // impl is on `hopper_native::Pod`; here we're just checking the
        // re-export plumbing lands.
        assert_pod::<crate::address::Address>();
    }
}
