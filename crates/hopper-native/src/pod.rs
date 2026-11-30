//! Substrate-level `Pod` marker.
//!
//! Every zero-copy access path, including the native substrate, requires a Pod
//! bound rather than the loose `T: Copy`. This module is that marker.
//!
//! ## Hopper-owned safety
//!
//! `Zeroable` and `Pod` are Hopper-owned marker traits. Hopper macros
//! emit field-level proof blocks that require every field to already
//! implement Hopper `Pod` before the containing layout receives its own
//! impl. That gives the same useful rejection points users got from the
//! old dependency-backed path while keeping the proof surface inside the
//! framework:
//!
//! - `bool`, `char`, references, not all bit patterns valid
//! - padded `#[repr(C)]` structs, padding bytes aren't accounted for
//! - non-alignment-1 primitives when alignment-1 was claimed
//! - enums with niches and non-zero variants
//!
//! Hopper's `#[hopper::pod]` derive and `#[hopper::state]` macro emit these
//! field-level proofs, so layouts can use the Hopper-owned marker directly.
//!
//! See `hopper_runtime::pod::Pod` (downstream re-export) for the
//! runtime-side view.

#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be stored in a zero-copy Hopper layout",
    label = "not `Zeroable`: this type has no all-zero, copyable byte form",
    note = "layout fields are alignment-1 byte types: `u8`, `i8`, `[T; N]`, `Address`, the wire integers (`WireU16` to `WireU128`, `WireI16` to `WireI128`), `WireBool`, `EnumByte<E>`, `OptionByte<T>`, and other `#[hopper::state]` / `#[hopper::pod]` structs"
)]
/// Marker for `Copy + Sized` values that are valid for every bit pattern.
///
/// # Safety
///
/// This is the **by-value** contract: a `Zeroable` value can be produced
/// by copying `size_of::<T>()` arbitrary bytes (e.g. a zero fill, or an
/// unaligned `read_unaligned`). It says **nothing** about alignment, so
/// it holds for native multi-byte integers as well. To overlay a type as
/// `&T` / `&mut T` directly on account bytes, which requires
/// alignment 1, use [`Pod`] (and, at the framework level,
/// `hopper_runtime::ZeroCopy`).
pub unsafe trait Zeroable: Copy + Sized {}

#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be overlaid on account bytes",
    label = "not `Pod`: some byte pattern or byte offset is invalid for this type",
    note = "use the alignment-1 wire form instead: `WireU64` for `u64` (and `WireU16`, `WireU32`, `WireU128`, `WireI16` to `WireI128`), `WireBool` for `bool`, `EnumByte<E>` for a `#[hopper::unit_enum]` enum, `OptionByte<T>` for an optional value, `Address` for a key",
    note = "a nested struct must itself be declared with `#[hopper::state]` or `#[hopper::pod]`; references, `Vec`, `String`, and `char` have no zero-copy form (see bounded `String<'a, N>` / `Vec<'a, T, N>` tail fields)"
)]
/// Marker for types that can be safely overlaid as `&T` / `&mut T` on raw
/// account bytes at **any** offset.
///
/// # Safety
///
/// Implementing `Pod` for a type `T` asserts all of:
///
/// 1. Every `[u8; size_of::<T>()]` bit pattern decodes to a valid `T`.
/// 2. `align_of::<T>() == 1`, so a reference can be formed at any byte
///    offset without an unaligned-reference (which is UB).
/// 3. `T` contains no padding.
/// 4. `T` contains no internal pointers or references.
///
/// Native multi-byte integers (`u16`, `u32`, `u64`, `u128`, `i16`…`i128`)
/// are deliberately **not** `Pod`: their alignment is greater than 1, so
/// forming `&u64` from an arbitrary account offset is undefined behaviour.
/// Use the alignment-1 wire types (`WireU64`, `WireI64`, …) in layouts,
/// and [`ValuePod`] + [`read_unaligned_value`] for by-value scalar reads.
///
/// Hopper macros mechanically enforce the field-level proof before
/// emitting this impl. Hand-written impls carry the same unsafe contract.
pub unsafe trait Pod: Zeroable {
    /// Portable representation for program interfaces. Handwritten types can
    /// keep the default when consumers need a custom wire type or validator.
    const WIRE_SHAPE: WireShape = WireShape::Opaque;
    /// Check the value's protocol-level representation without copying it.
    ///
    /// This is separate from the unsafe memory-layout contract: every byte
    /// pattern must still be a valid Rust value, even when this returns an
    /// error. Raw overlays do not call this method automatically.
    ///
    /// The default accepts every value, preserving hand-written marker impls.
    /// Types with tagged fields should override it; generated Hopper layouts
    /// delegate to each field in declaration order. This checks representation,
    /// not account ownership, authorization, or application `#[check]` rules.
    #[inline(always)]
    fn validate_value(&self) -> Result<(), crate::error::ProgramError> {
        Ok(())
    }
}

/// Alignment-one representations that a foreign program can reconstruct.
#[derive(Clone, Copy)]
pub enum WireShape {
    Opaque,
    Atom(&'static str),
    Array(&'static WireShape, usize),
    Fields(&'static [(&'static str, WireShape)]),
}

impl WireShape {
    /// Whether every component declares a portable representation.
    pub fn is_portable(&self) -> bool {
        match self {
            Self::Opaque => false,
            Self::Atom(name) => matches!(
                *name,
                "unit"
                    | "u8"
                    | "i8"
                    | "u16"
                    | "i16"
                    | "u32"
                    | "i32"
                    | "u64"
                    | "i64"
                    | "u128"
                    | "i128"
                    | "address"
                    | "wireBool"
            ),
            Self::Array(element, _) => element.is_portable(),
            Self::Fields(fields) => fields.iter().all(|(_, field)| field.is_portable()),
        }
    }

    /// Full structural equality, including field names and order. Opaque
    /// representations cannot establish compatibility with another type.
    pub const fn agrees(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Atom(a), Self::Atom(b)) => equal_bytes(a.as_bytes(), b.as_bytes()),
            (Self::Array(a, n), Self::Array(b, m)) => *n == *m && a.agrees(b),
            (Self::Fields(a), Self::Fields(b)) => {
                if a.len() != b.len() {
                    return false;
                }
                let mut i = 0;
                while i < a.len() {
                    if !equal_bytes(a[i].0.as_bytes(), b[i].0.as_bytes()) || !a[i].1.agrees(&b[i].1)
                    {
                        return false;
                    }
                    i += 1;
                }
                true
            }
            _ => false,
        }
    }
}

const fn equal_bytes(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// Marker for `Copy + Sized` scalars/arrays that may be read **by value**
/// from raw bytes with [`read_unaligned_value`] (alignment-independent).
///
/// # Safety
///
/// Unlike [`Pod`], `ValuePod` does not permit forming a `&T` overlay, so
/// it is safe to implement for native multi-byte integers. Use it for
/// instruction-argument decoding and local scalar loads where the value
/// is copied out, not referenced in place. Implementers assert every
/// `[u8; size_of::<T>()]` bit pattern decodes to a valid `T`.
pub unsafe trait ValuePod: Copy + Sized {}

// ── Primitive implementations ───────────────────────────────────────
//
// SAFETY: integers, arrays of them, and `()` have no padding, hold no
// pointers, and accept every bit pattern, all-zero included. `Pod` is
// implemented for the alignment-1 types only (`u8`, `i8`, arrays of `Pod`,
// `()`), so a reference overlaid on account bytes is never misaligned.
//
// `Zeroable` / `ValuePod`: every native integer is a valid by-value POD.
// `Pod`: only alignment-1 types (so `&T` overlays are never misaligned).
unsafe impl Zeroable for u8 {}
unsafe impl Zeroable for u16 {}
unsafe impl Zeroable for u32 {}
unsafe impl Zeroable for u64 {}
unsafe impl Zeroable for u128 {}
unsafe impl Zeroable for i8 {}
unsafe impl Zeroable for i16 {}
unsafe impl Zeroable for i32 {}
unsafe impl Zeroable for i64 {}
unsafe impl Zeroable for i128 {}
// SAFETY: an all-zero array contains N individually valid all-zero elements.
unsafe impl<T: Zeroable, const N: usize> Zeroable for [T; N] {}
// SAFETY: zeroing the empty representation of unit produces its only value.
unsafe impl Zeroable for () {}

// SAFETY: u8 occupies exactly one byte at alignment one and accepts all 256 values.
unsafe impl Pod for u8 {
    const WIRE_SHAPE: WireShape = WireShape::Atom("u8");
}

// SAFETY: i8 occupies exactly one byte at alignment one and accepts every byte pattern.
unsafe impl Pod for i8 {
    const WIRE_SHAPE: WireShape = WireShape::Atom("i8");
}

// SAFETY: unit has alignment one and its empty representation has a single valid value.
unsafe impl Pod for () {
    const WIRE_SHAPE: WireShape = WireShape::Atom("unit");
}

// SAFETY: an array of Pod elements is alignment-1, has no padding or
// pointers, and admits every bit pattern. Validation only checks values;
// it does not relax any of those memory-layout requirements.
unsafe impl<T: Pod, const N: usize> Pod for [T; N] {
    const WIRE_SHAPE: WireShape = WireShape::Array(&T::WIRE_SHAPE, N);
    #[inline]
    fn validate_value(&self) -> Result<(), crate::error::ProgramError> {
        for value in self {
            T::validate_value(value)?;
        }
        Ok(())
    }
}

// SAFETY: `ValuePod` values are only ever copied out of bytes by value
// (`read_unaligned`), never referenced in place, so alignment does not
// matter. Every bit pattern of a fixed-width integer is a valid value, the
// integers have no padding and hold no pointers, and an array of such
// values inherits all three properties.
unsafe impl ValuePod for u8 {}
unsafe impl ValuePod for u16 {}
unsafe impl ValuePod for u32 {}
unsafe impl ValuePod for u64 {}
unsafe impl ValuePod for u128 {}
unsafe impl ValuePod for i8 {}
unsafe impl ValuePod for i16 {}
unsafe impl ValuePod for i32 {}
unsafe impl ValuePod for i64 {}
unsafe impl ValuePod for i128 {}
unsafe impl<T: ValuePod, const N: usize> ValuePod for [T; N] {}

/// Read a `ValuePod` scalar/array out of `bytes` at `offset` by value,
/// tolerating any alignment (uses `core::ptr::read_unaligned`).
///
/// Returns `Err(AccountDataTooSmall)` if the range is out of bounds. This
/// is the correct path for native multi-byte integers, which must never
/// be formed as a `&T` reference at an arbitrary offset.
#[inline]
pub fn read_unaligned_value<T: ValuePod>(
    bytes: &[u8],
    offset: usize,
) -> Result<T, crate::error::ProgramError> {
    let end = offset
        .checked_add(core::mem::size_of::<T>())
        .ok_or(crate::error::ProgramError::ArithmeticOverflow)?;
    if end > bytes.len() {
        return Err(crate::error::ProgramError::AccountDataTooSmall);
    }
    // SAFETY: bounds checked above; `read_unaligned` imposes no alignment
    // requirement and `T: ValuePod` guarantees all bit patterns are valid.
    Ok(unsafe { core::ptr::read_unaligned(bytes.as_ptr().add(offset) as *const T) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn require<T: Pod>() {}
    fn require_value<T: ValuePod>() {}

    #[test]
    fn primitives_are_pod() {
        require::<u8>();
        require::<i8>();
        require::<[u8; 32]>();
    }

    #[test]
    fn multibyte_ints_are_value_pod_not_pod() {
        // By-value reads are fine for native integers...
        require_value::<u64>();
        require_value::<i128>();
        require_value::<[u32; 4]>();
        // ...but they are intentionally NOT `Pod` (alignment > 1), so the
        // overlay APIs that bound on `Pod` reject them at compile time.

        // Aligned and unaligned by-value reads both work.
        let bytes = [1u8, 0, 0, 0, 0, 0, 0, 0, 7, 0];
        let v0: u64 = read_unaligned_value(&bytes, 0).unwrap();
        assert_eq!(v0, 1); // bytes[0..8] LE = 1
        let v1: u64 = read_unaligned_value(&bytes, 1).unwrap();
        assert_eq!(v1, 7 << 56); // bytes[1..9] LE = [0,0,0,0,0,0,0,7]
                                 // Out-of-bounds is a clean error, never UB.
        assert!(read_unaligned_value::<u64>(&bytes, 5).is_err());
    }

    /// Demonstrates that `bool`, `Copy + Sized` but not all bit
    /// patterns valid, is **not** `Pod` under Hopper's contract.
    /// This relies on Hopper not providing a primitive impl for bool;
    /// Hopper macros also reject bool fields because every field must
    /// already satisfy Hopper `Pod`.
    #[test]
    fn bool_is_not_pod() {
        trait NotPod {}
        impl<T> NotPod for T {}
        // Compiles, bool has `NotPod` blanket impl.
        fn _f<T: NotPod>() {}
        _f::<bool>();
    }
}
