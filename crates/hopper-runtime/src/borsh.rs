//! Read bytes written with Borsh where they lie.
//!
//! Borsh writes a value's fields one after the other: an integer as its
//! little-endian bytes, a string or a vector as a four-byte count and then
//! the contents, an option as one byte and then the value when that byte
//! is 1. Nothing is aligned and nothing is padded, so where a field starts
//! depends on what came before it.
//!
//! [`BorshReader`] walks such bytes from the front and hands back what it
//! passes: an integer by value, a string as a `&str` into the data, a
//! vector of fixed-size values as a slice of them. Nothing is copied out
//! and nothing is allocated.
//!
//! ```
//! use hopper_runtime::BorshReader;
//!
//! // A `u16`, a `String`, an `Option<u8>` and a `Vec<u8>`.
//! let data = [7, 0, 2, 0, 0, 0, b'o', b'k', 1, 9, 3, 0, 0, 0, 1, 2, 3];
//! let mut reader = BorshReader::new(&data);
//! assert_eq!(reader.u16().unwrap(), 7);
//! assert_eq!(reader.str().unwrap(), "ok");
//! assert!(reader.option().unwrap());
//! assert_eq!(reader.u8().unwrap(), 9);
//! assert_eq!(reader.byte_vec().unwrap(), &[1, 2, 3]);
//! assert!(reader.remaining().is_empty());
//! ```
//!
//! `declare_program!` uses it for the fields of an Anchor account that come
//! after a string or a vector. It is also how a caller reads a value the
//! macro hands over still encoded, an enum whose variants carry values for
//! one.
//!
//! A value that varies in length is read through [`BorshView`]: a struct
//! that holds a string as a struct with a `&str` in it, a vector of them
//! as a [`BorshSeq`]. `declare_program!` generates those views for the
//! arguments of an Anchor instruction.

use core::marker::PhantomData;

use crate::error::ProgramError;
use crate::pod::Pod;
use crate::ProgramResult;

/// A position in bytes written with Borsh.
///
/// Every method reads from the front and moves past what it read. A read
/// that would run off the end is [`ProgramError::AccountDataTooSmall`] and
/// moves nothing. A byte that Borsh never writes there, a `bool` or an
/// option tag other than 0 or 1, or text that is not UTF-8, is
/// [`ProgramError::InvalidAccountData`].
#[derive(Clone, Copy, Debug)]
pub struct BorshReader<'a> {
    rest: &'a [u8],
}

macro_rules! read_le {
    ($($name:ident: $ty:ty, $size:literal;)*) => {
        $(
            #[doc = concat!("A `", stringify!($ty), "`: ", stringify!($size), " little-endian bytes.")]
            #[inline(always)]
            pub fn $name(&mut self) -> Result<$ty, ProgramError> {
                Ok(<$ty>::from_le_bytes(*self.pod::<[u8; $size]>()?))
            }
        )*
    };
}

impl<'a> BorshReader<'a> {
    /// Start at the front of `bytes`.
    #[inline(always)]
    pub const fn new(bytes: &'a [u8]) -> Self {
        Self { rest: bytes }
    }

    /// The bytes not read yet.
    #[inline(always)]
    pub const fn remaining(&self) -> &'a [u8] {
        self.rest
    }

    /// The next `len` bytes.
    #[inline(always)]
    pub fn bytes(&mut self, len: usize) -> Result<&'a [u8], ProgramError> {
        if len > self.rest.len() {
            return Err(ProgramError::AccountDataTooSmall);
        }
        let (taken, rest) = self.rest.split_at(len);
        self.rest = rest;
        Ok(taken)
    }

    /// Move past `len` bytes.
    #[inline(always)]
    pub fn skip(&mut self, len: usize) -> ProgramResult {
        self.bytes(len).map(drop)
    }

    /// A value of fixed size, read in place.
    ///
    /// `T` is any [`Pod`] type: an address, a byte array, a wire integer, a
    /// `#[hopper::pod]` struct whose fields are in the order Borsh writes
    /// them. A `Pod` type has alignment 1 and no padding, so its bytes in
    /// memory are its bytes in the data.
    #[inline(always)]
    pub fn pod<T: Pod>(&mut self) -> Result<&'a T, ProgramError> {
        let bytes = self.bytes(core::mem::size_of::<T>())?;
        // SAFETY: `bytes` is exactly `size_of::<T>()` initialized bytes that
        // live for `'a`. `Pod` promises alignment 1 and that every bit
        // pattern is a valid `T`, so the cast reference is aligned and valid.
        Ok(unsafe { &*bytes.as_ptr().cast::<T>() })
    }

    read_le! {
        u16: u16, 2;
        u32: u32, 4;
        u64: u64, 8;
        u128: u128, 16;
        i16: i16, 2;
        i32: i32, 4;
        i64: i64, 8;
        i128: i128, 16;
    }

    /// An `f32`: four little-endian bytes. Borsh refuses a NaN, so that
    /// equal values have equal bytes on every machine, and so does this.
    /// The test is on the bits, so no float comparison is linked.
    #[inline(always)]
    pub fn f32(&mut self) -> Result<f32, ProgramError> {
        let start = self.rest;
        let bits = self.u32()?;
        if bits & 0x7fff_ffff > 0x7f80_0000 {
            self.rest = start;
            return Err(ProgramError::InvalidAccountData);
        }
        Ok(f32::from_bits(bits))
    }

    /// An `f64`: eight little-endian bytes, and not a NaN.
    #[inline(always)]
    pub fn f64(&mut self) -> Result<f64, ProgramError> {
        let start = self.rest;
        let bits = self.u64()?;
        if bits & 0x7fff_ffff_ffff_ffff > 0x7ff0_0000_0000_0000 {
            self.rest = start;
            return Err(ProgramError::InvalidAccountData);
        }
        Ok(f64::from_bits(bits))
    }

    /// One byte.
    #[inline(always)]
    pub fn u8(&mut self) -> Result<u8, ProgramError> {
        Ok(self.bytes(1)?[0])
    }

    /// One byte, signed.
    #[inline(always)]
    pub fn i8(&mut self) -> Result<i8, ProgramError> {
        Ok(self.u8()? as i8)
    }

    /// A `bool`: one byte, 0 or 1.
    #[inline(always)]
    pub fn bool(&mut self) -> Result<bool, ProgramError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(ProgramError::InvalidAccountData),
        }
    }

    /// The tag in front of an optional value: whether the value follows.
    #[inline(always)]
    pub fn option(&mut self) -> Result<bool, ProgramError> {
        self.bool()
    }

    /// The four-byte count in front of a string or a vector.
    #[inline(always)]
    pub fn count(&mut self) -> Result<usize, ProgramError> {
        Ok(self.u32()? as usize)
    }

    /// A `Vec<u8>`: a count, then that many bytes.
    #[inline(always)]
    pub fn byte_vec(&mut self) -> Result<&'a [u8], ProgramError> {
        let count = self.count()?;
        self.bytes(count)
    }

    /// A `String`: a count, then that many bytes of UTF-8.
    ///
    /// The text is checked. Use [`byte_vec`](Self::byte_vec) for the bytes
    /// without the check.
    #[inline]
    pub fn str(&mut self) -> Result<&'a str, ProgramError> {
        core::str::from_utf8(self.byte_vec()?).map_err(|_| ProgramError::InvalidAccountData)
    }

    /// A vector of fixed-size values, read in place: a count, then that
    /// many `T`. See [`pod`](Self::pod) for what `T` can be.
    #[inline(always)]
    pub fn pods<T: Pod>(&mut self) -> Result<&'a [T], ProgramError> {
        let count = self.count()?;
        let len = count
            .checked_mul(core::mem::size_of::<T>())
            .ok_or(ProgramError::AccountDataTooSmall)?;
        let bytes = self.bytes(len)?;
        // SAFETY: `bytes` is `count * size_of::<T>()` initialized bytes that
        // live for `'a`. `Pod` promises alignment 1, no padding and that
        // every bit pattern is a valid `T`, so they are `count` values of
        // `T` one after the other.
        Ok(unsafe { core::slice::from_raw_parts(bytes.as_ptr().cast::<T>(), count) })
    }

    /// Move past a string, or a vector whose elements are `width` bytes
    /// each.
    #[inline(always)]
    pub fn skip_counted(&mut self, width: usize) -> ProgramResult {
        let count = self.count()?;
        let len = count
            .checked_mul(width)
            .ok_or(ProgramError::AccountDataTooSmall)?;
        self.skip(len)
    }

    /// A value of any [`BorshView`] type.
    #[inline(always)]
    pub fn view<T: BorshView<'a>>(&mut self) -> Result<T, ProgramError> {
        T::read(self)
    }

    /// A vector whose elements vary in length: a count, then that many
    /// `T`.
    ///
    /// Validates the entire vector before advancing. Plain fixed-width
    /// elements share one extent check. Other elements are read in order.
    /// An invalid value or extent leaves the reader in place.
    #[inline]
    pub fn seq<T: BorshView<'a>>(&mut self) -> Result<BorshSeq<'a, T>, ProgramError> {
        let start = self.rest;
        let count = self.count()?;
        match self.run(count) {
            Ok(seq) => Ok(seq),
            Err(error) => {
                self.rest = start;
                Err(error)
            }
        }
    }

    /// `count` values of `T` one after the other with no count in front,
    /// as Borsh writes an array.
    #[inline]
    pub fn run<T: BorshView<'a>>(&mut self, count: usize) -> Result<BorshSeq<'a, T>, ProgramError> {
        const {
            assert!(
                T::MIN_LEN > 0,
                "an element that can take no bytes would let a count alone decide how long the walk runs"
            );
        }
        if T::IS_PLAIN {
            let len = count
                .checked_mul(T::MIN_LEN)
                .ok_or(ProgramError::AccountDataTooSmall)?;
            return Ok(BorshSeq {
                count,
                bytes: self.bytes(len)?,
                of: PhantomData,
            });
        }
        let from = self.rest;
        // The count is the sender's. One the bytes cannot hold is refused
        // before the first element is read.
        match count.checked_mul(T::MIN_LEN) {
            Some(least) if least <= from.len() => {}
            _ => return Err(ProgramError::AccountDataTooSmall),
        }
        for _ in 0..count {
            if let Err(error) = T::read(self) {
                self.rest = from;
                return Err(error);
            }
        }
        let Some(bytes) = from.get(..from.len() - self.rest.len()) else {
            return Err(ProgramError::AccountDataTooSmall);
        };
        Ok(BorshSeq {
            count,
            bytes,
            of: PhantomData,
        })
    }
}

/// A value read from Borsh bytes that borrows what it does not hold by
/// value.
///
/// An integer or a `bool` is the value. A string is a `&str` into the
/// bytes, a `Vec<u8>` a `&[u8]`, an address a `&Address`. An `Option` of
/// any of them is an `Option`, and a vector whose elements vary in length
/// is a [`BorshSeq`]. `declare_program!` implements this for the view it
/// generates for a struct or an enum of varying length in an Anchor IDL,
/// so a struct that holds a string, or an enum whose variants carry
/// values, is read the same way.
///
/// ```
/// use hopper_runtime::{BorshReader, BorshView, ProgramError};
///
/// // A stop on a route: a name, a distance and an optional toll.
/// struct Stop<'a> {
///     town: &'a str,
///     km: u32,
///     toll: Option<u64>,
/// }
///
/// impl<'a> BorshView<'a> for Stop<'a> {
///     const MIN_LEN: usize = 4 + 4 + 1;
///
///     fn read(reader: &mut BorshReader<'a>) -> Result<Self, ProgramError> {
///         Ok(Self {
///             town: reader.view()?,
///             km: reader.view()?,
///             toll: reader.view()?,
///         })
///     }
/// }
///
/// // Two stops, as `Vec<Stop>` is written.
/// let data = [
///     2, 0, 0, 0, //
///     2, 0, 0, 0, b'A', b'x', 9, 0, 0, 0, 0, //
///     1, 0, 0, 0, b'B', 4, 0, 0, 0, 1, 7, 0, 0, 0, 0, 0, 0, 0,
/// ];
/// let mut reader = BorshReader::new(&data);
/// let stops = reader.seq::<Stop<'_>>().unwrap();
/// assert_eq!(stops.len(), 2);
/// let tolls: u64 = stops.iter().filter_map(|stop| stop.toll).sum();
/// assert_eq!(tolls, 7);
/// assert_eq!(stops.iter().map(|stop| stop.km).sum::<u32>(), 13);
/// assert_eq!(stops.iter().last().unwrap().town, "B");
/// assert!(reader.remaining().is_empty());
/// ```
pub trait BorshView<'a>: Sized {
    /// The fewest bytes one value takes. A vector's count is held to it
    /// before any element is read, and a type that can take no bytes is
    /// refused as an element when the program is built.
    const MIN_LEN: usize;

    /// Set this only when every string of exactly `MIN_LEN` bytes represents
    /// one value and reading it consumes precisely that width. A sequence
    /// can then validate its extent in one bounds check. Types with value
    /// checks, including booleans and floats, use the default.
    const IS_PLAIN: bool = false;

    /// Read one value from the front of `reader` and move past it.
    fn read(reader: &mut BorshReader<'a>) -> Result<Self, ProgramError>;
}

macro_rules! view_le {
    ($plain:literal; $($name:ident: $ty:ty, $size:literal;)*) => {
        $(
            impl<'a> BorshView<'a> for $ty {
                const MIN_LEN: usize = $size;
                const IS_PLAIN: bool = $plain;

                #[inline(always)]
                fn read(reader: &mut BorshReader<'a>) -> Result<Self, ProgramError> {
                    reader.$name()
                }
            }
        )*
    };
}

view_le! { true;
    u8: u8, 1;
    i8: i8, 1;
    u16: u16, 2;
    u32: u32, 4;
    u64: u64, 8;
    u128: u128, 16;
    i16: i16, 2;
    i32: i32, 4;
    i64: i64, 8;
    i128: i128, 16;
}

view_le! { false;
    bool: bool, 1;
    f32: f32, 4;
    f64: f64, 8;
}

impl<'a> BorshView<'a> for &'a str {
    const MIN_LEN: usize = 4;

    #[inline(always)]
    fn read(reader: &mut BorshReader<'a>) -> Result<Self, ProgramError> {
        reader.str()
    }
}

impl<'a> BorshView<'a> for &'a [u8] {
    const MIN_LEN: usize = 4;

    #[inline(always)]
    fn read(reader: &mut BorshReader<'a>) -> Result<Self, ProgramError> {
        reader.byte_vec()
    }
}

impl<'a> BorshView<'a> for &'a crate::address::Address {
    const MIN_LEN: usize = 32;
    const IS_PLAIN: bool = true;

    #[inline(always)]
    fn read(reader: &mut BorshReader<'a>) -> Result<Self, ProgramError> {
        reader.pod()
    }
}

impl<'a, const N: usize> BorshView<'a> for &'a [u8; N] {
    const MIN_LEN: usize = N;
    const IS_PLAIN: bool = true;

    #[inline(always)]
    fn read(reader: &mut BorshReader<'a>) -> Result<Self, ProgramError> {
        reader
            .bytes(N)?
            .first_chunk::<N>()
            .ok_or(ProgramError::AccountDataTooSmall)
    }
}

impl<'a, T: BorshView<'a>> BorshView<'a> for Option<T> {
    const MIN_LEN: usize = 1;

    #[inline(always)]
    fn read(reader: &mut BorshReader<'a>) -> Result<Self, ProgramError> {
        if reader.option()? {
            T::read(reader).map(Some)
        } else {
            Ok(None)
        }
    }
}

impl<'a, T: BorshView<'a>> BorshView<'a> for BorshSeq<'a, T> {
    const MIN_LEN: usize = 4;

    #[inline(always)]
    fn read(reader: &mut BorshReader<'a>) -> Result<Self, ProgramError> {
        reader.seq()
    }
}

impl<'a, T: BorshView<'a>, const N: usize> BorshView<'a> for BorshArray<'a, T, N> {
    const MIN_LEN: usize = N.saturating_mul(T::MIN_LEN);
    const IS_PLAIN: bool = T::IS_PLAIN && N.checked_mul(T::MIN_LEN).is_some();

    #[inline(always)]
    fn read(reader: &mut BorshReader<'a>) -> Result<Self, ProgramError> {
        match reader.run(N) {
            Ok(seq) => Ok(Self(seq)),
            Err(error) => Err(error),
        }
    }
}

/// A Borsh array whose elements vary in length, read where it lies: `N`
/// elements with no count in front of them.
///
/// It is the element type for an array inside a vector, where
/// [`BorshReader::run`] cannot be called by hand. Everything else about it
/// is [`BorshSeq`], which it dereferences to.
pub struct BorshArray<'a, T, const N: usize>(BorshSeq<'a, T>);

impl<T, const N: usize> Clone for BorshArray<'_, T, N> {
    #[inline(always)]
    fn clone(&self) -> Self {
        *self
    }
}

impl<T, const N: usize> Copy for BorshArray<'_, T, N> {}

impl<'a, T, const N: usize> core::ops::Deref for BorshArray<'a, T, N> {
    type Target = BorshSeq<'a, T>;

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<'a, T: BorshView<'a>, const N: usize> IntoIterator for BorshArray<'a, T, N> {
    type Item = T;
    type IntoIter = BorshSeqIter<'a, T>;

    #[inline(always)]
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

/// A Borsh vector whose elements vary in length, read where it lies.
///
/// [`BorshReader::seq`] checks the extent of plain fixed-width elements
/// together and reads other elements to find where the vector ends. The
/// view holds `len` validated elements. [`iter`](Self::iter) reads them
/// one at a time, in order. Nothing is copied and nothing is allocated: a
/// `Vec<String>` is a `BorshSeq<&str>`, and each item is a `&str` into the
/// bytes the vector arrived in.
pub struct BorshSeq<'a, T> {
    count: usize,
    bytes: &'a [u8],
    of: PhantomData<fn() -> T>,
}

impl<T> Clone for BorshSeq<'_, T> {
    #[inline(always)]
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for BorshSeq<'_, T> {}

impl<'a, T: BorshView<'a>> BorshSeq<'a, T> {
    /// How many elements the vector holds.
    #[inline(always)]
    pub const fn len(&self) -> usize {
        self.count
    }

    /// Whether the vector holds no element.
    #[inline(always)]
    pub const fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// The elements as they were written, one after the other, without
    /// the count in front.
    #[inline(always)]
    pub const fn as_bytes(&self) -> &'a [u8] {
        self.bytes
    }

    /// The elements in order.
    #[inline(always)]
    pub fn iter(&self) -> BorshSeqIter<'a, T> {
        BorshSeqIter {
            left: self.count,
            reader: BorshReader::new(self.bytes),
            of: PhantomData,
        }
    }
}

impl<'a, T: BorshView<'a>> IntoIterator for BorshSeq<'a, T> {
    type Item = T;
    type IntoIter = BorshSeqIter<'a, T>;

    #[inline(always)]
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a, T: BorshView<'a>> IntoIterator for &BorshSeq<'a, T> {
    type Item = T;
    type IntoIter = BorshSeqIter<'a, T>;

    #[inline(always)]
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// The elements of a [`BorshSeq`], in order.
pub struct BorshSeqIter<'a, T> {
    left: usize,
    reader: BorshReader<'a>,
    of: PhantomData<fn() -> T>,
}

impl<'a, T: BorshView<'a>> Iterator for BorshSeqIter<'a, T> {
    type Item = T;

    #[inline]
    fn next(&mut self) -> Option<T> {
        if self.left == 0 {
            return None;
        }
        // A custom reader that fails on a previously validated element
        // ends the walk.
        match T::read(&mut self.reader) {
            Ok(value) => {
                self.left -= 1;
                Some(value)
            }
            Err(_) => {
                self.left = 0;
                None
            }
        }
    }

    #[inline(always)]
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }

    #[inline]
    fn nth(&mut self, n: usize) -> Option<T> {
        if n >= self.left {
            self.left = 0;
            return None;
        }
        // Every validated element takes at least MIN_LEN bytes. When the
        // remaining span meets that bound exactly, every remaining element
        // has that stride, even for a type with variable-length variants.
        if T::IS_PLAIN || self.reader.remaining().len() == self.left * T::MIN_LEN {
            self.reader.skip(n * T::MIN_LEN).ok()?;
            self.left -= n;
        } else {
            for _ in 0..n {
                self.next()?;
            }
        }
        self.next()
    }
}

impl<'a, T: BorshView<'a>> ExactSizeIterator for BorshSeqIter<'a, T> {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::address::Address;

    #[test]
    fn integers_are_read_little_endian_and_in_order() {
        let mut data = std::vec::Vec::new();
        data.push(0xfe);
        data.push(0x80);
        data.extend_from_slice(&0x1234u16.to_le_bytes());
        data.extend_from_slice(&0x1234_5678u32.to_le_bytes());
        data.extend_from_slice(&0x0102_0304_0506_0708u64.to_le_bytes());
        data.extend_from_slice(&(u128::MAX - 5).to_le_bytes());
        data.extend_from_slice(&(-2i16).to_le_bytes());
        data.extend_from_slice(&(-3i32).to_le_bytes());
        data.extend_from_slice(&(-4i64).to_le_bytes());
        data.extend_from_slice(&(-5i128).to_le_bytes());

        let mut reader = BorshReader::new(&data);
        assert_eq!(reader.u8().unwrap(), 0xfe);
        assert_eq!(reader.i8().unwrap(), -128);
        assert_eq!(reader.u16().unwrap(), 0x1234);
        assert_eq!(reader.u32().unwrap(), 0x1234_5678);
        assert_eq!(reader.u64().unwrap(), 0x0102_0304_0506_0708);
        assert_eq!(reader.u128().unwrap(), u128::MAX - 5);
        assert_eq!(reader.i16().unwrap(), -2);
        assert_eq!(reader.i32().unwrap(), -3);
        assert_eq!(reader.i64().unwrap(), -4);
        assert_eq!(reader.i128().unwrap(), -5);
        assert!(reader.remaining().is_empty());
    }

    #[test]
    fn a_read_past_the_end_fails_and_moves_nothing() {
        let data = [1u8, 2, 3];
        let mut reader = BorshReader::new(&data);
        assert_eq!(reader.u32(), Err(ProgramError::AccountDataTooSmall));
        assert_eq!(reader.bytes(4), Err(ProgramError::AccountDataTooSmall));
        assert_eq!(reader.skip(4), Err(ProgramError::AccountDataTooSmall));
        assert_eq!(reader.remaining(), &[1, 2, 3]);
        assert_eq!(reader.bytes(3).unwrap(), &[1, 2, 3]);
        assert_eq!(reader.u8(), Err(ProgramError::AccountDataTooSmall));
    }

    #[test]
    fn a_bool_and_an_option_tag_are_zero_or_one() {
        let mut reader = BorshReader::new(&[0, 1, 2, 1, 0, 2]);
        assert_eq!(reader.bool(), Ok(false));
        assert_eq!(reader.bool(), Ok(true));
        assert_eq!(reader.bool(), Err(ProgramError::InvalidAccountData));
        assert_eq!(reader.option(), Ok(true));
        assert_eq!(reader.option(), Ok(false));
        assert_eq!(reader.option(), Err(ProgramError::InvalidAccountData));
    }

    #[test]
    fn a_string_is_its_count_and_checked_text() {
        let mut data = std::vec::Vec::new();
        data.extend_from_slice(&5u32.to_le_bytes());
        data.extend_from_slice("né1".as_bytes());
        data.push(b'x');
        data.extend_from_slice(&2u32.to_le_bytes());
        data.extend_from_slice(&[0xff, 0xfe]);
        data.extend_from_slice(&9u32.to_le_bytes());
        data.push(1);

        let mut reader = BorshReader::new(&data);
        assert_eq!(reader.str().unwrap(), "né1x");
        // Bytes that are not UTF-8 are refused as text and read as bytes.
        let mut again = reader;
        assert_eq!(reader.str(), Err(ProgramError::InvalidAccountData));
        assert_eq!(again.byte_vec().unwrap(), &[0xff, 0xfe]);
        // A count that promises more than is left.
        assert_eq!(again.byte_vec(), Err(ProgramError::AccountDataTooSmall));
    }

    #[test]
    fn fixed_size_values_are_references_into_the_data() {
        let mut data = std::vec::Vec::new();
        data.extend_from_slice(&[7u8; 32]);
        data.extend_from_slice(&3u32.to_le_bytes());
        for pair in [[1u8, 2], [3, 4], [5, 6]] {
            data.extend_from_slice(&pair);
        }
        data.extend_from_slice(&0u32.to_le_bytes());

        let mut reader = BorshReader::new(&data);
        let key = reader.pod::<Address>().unwrap();
        assert_eq!(key, &Address::new([7u8; 32]));
        assert!(core::ptr::eq(
            core::ptr::from_ref(key).cast::<u8>(),
            data.as_ptr()
        ));
        let pairs = reader.pods::<[u8; 2]>().unwrap();
        assert_eq!(pairs, &[[1, 2], [3, 4], [5, 6]]);
        assert!(core::ptr::eq(
            pairs.as_ptr().cast::<u8>(),
            data[36..].as_ptr()
        ));
        assert!(reader.pods::<[u8; 2]>().unwrap().is_empty());
        assert!(reader.remaining().is_empty());
        assert_eq!(
            reader.pod::<[u8; 1]>(),
            Err(ProgramError::AccountDataTooSmall)
        );
    }

    #[test]
    fn a_vector_that_promises_more_than_is_left_is_refused() {
        let mut data = std::vec::Vec::new();
        data.extend_from_slice(&3u32.to_le_bytes());
        data.extend_from_slice(&[0u8; 5]);
        let mut reader = BorshReader::new(&data);
        assert_eq!(
            reader.pods::<[u8; 2]>().map(<[_]>::len),
            Err(ProgramError::AccountDataTooSmall)
        );
        let mut reader = BorshReader::new(&data);
        assert_eq!(
            reader.skip_counted(2),
            Err(ProgramError::AccountDataTooSmall)
        );

        // A count so large the length does not fit is refused the same way.
        let mut huge = std::vec::Vec::new();
        huge.extend_from_slice(&u32::MAX.to_le_bytes());
        let mut reader = BorshReader::new(&huge);
        assert_eq!(
            reader.skip_counted(usize::MAX),
            Err(ProgramError::AccountDataTooSmall)
        );
    }

    #[test]
    fn skipping_lands_where_reading_would() {
        let mut data = std::vec::Vec::new();
        data.extend_from_slice(&3u32.to_le_bytes());
        data.extend_from_slice(b"abc");
        data.extend_from_slice(&2u32.to_le_bytes());
        data.extend_from_slice(&[0u8; 16]);
        data.push(42);

        let mut skipped = BorshReader::new(&data);
        skipped.skip_counted(1).unwrap();
        skipped.skip_counted(8).unwrap();

        let mut read = BorshReader::new(&data);
        assert_eq!(read.str().unwrap(), "abc");
        assert_eq!(read.pods::<[u8; 8]>().unwrap().len(), 2);

        assert_eq!(skipped.remaining(), read.remaining());
        assert_eq!(read.u8().unwrap(), 42);
    }

    fn text(words: &[&str]) -> std::vec::Vec<u8> {
        let mut data = std::vec::Vec::new();
        data.extend_from_slice(&(words.len() as u32).to_le_bytes());
        for word in words {
            data.extend_from_slice(&(word.len() as u32).to_le_bytes());
            data.extend_from_slice(word.as_bytes());
        }
        data
    }

    #[test]
    fn a_vector_of_strings_is_checked_once_and_read_in_order() {
        let mut data = text(&["north", "", "s\u{fc}d"]);
        data.push(0xee);
        let mut reader = BorshReader::new(&data);
        let words = reader.seq::<&str>().unwrap();
        assert_eq!(words.len(), 3);
        assert!(!words.is_empty());
        assert_eq!(
            words.iter().collect::<std::vec::Vec<_>>(),
            ["north", "", "s\u{fc}d"]
        );
        assert_eq!(words.iter().len(), 3);
        assert_eq!(words.as_bytes(), &data[4..data.len() - 1]);
        assert_eq!(reader.remaining(), &[0xee]);
        // Each item borrows the bytes the vector arrived in.
        let first = words.iter().next().unwrap();
        assert!(core::ptr::eq(first.as_ptr(), data[8..].as_ptr()));
        let mut seen = 0;
        for word in &words {
            seen += word.len();
        }
        for word in words {
            seen += word.len();
        }
        assert_eq!(seen, 18);

        let mut reader = BorshReader::new(&[0, 0, 0, 0]);
        let none = reader.seq::<&str>().unwrap();
        assert!(none.is_empty());
        assert_eq!(none.iter().next(), None);
    }

    #[test]
    fn a_vector_is_refused_whole_when_one_element_is() {
        // The second string is not UTF-8.
        let mut data = text(&["a", "b"]);
        *data.last_mut().unwrap() = 0xff;
        let mut reader = BorshReader::new(&data);
        assert_eq!(
            reader.seq::<&str>().map(|seq| seq.len()),
            Err(ProgramError::InvalidAccountData)
        );
        assert_eq!(reader.remaining(), &data[..]);

        // The count promises one more string than was sent.
        let mut short = text(&["a", "b"]);
        short[0] = 3;
        let mut reader = BorshReader::new(&short);
        assert_eq!(
            reader.seq::<&str>().map(|seq| seq.len()),
            Err(ProgramError::AccountDataTooSmall)
        );
        assert_eq!(reader.remaining(), &short[..]);

        // A count the bytes could never hold is refused before any
        // element is read: four billion strings need sixteen billion
        // bytes of counts alone.
        let mut huge = text(&["a"]);
        huge[..4].copy_from_slice(&u32::MAX.to_le_bytes());
        let mut reader = BorshReader::new(&huge);
        assert_eq!(
            reader.seq::<&str>().map(|seq| seq.len()),
            Err(ProgramError::AccountDataTooSmall)
        );
        assert_eq!(reader.remaining(), &huge[..]);
    }

    #[test]
    fn options_arrays_and_nested_vectors_are_views_too() {
        // Vec<Option<u16>>: Some(7), None, Some(513).
        let data = [3, 0, 0, 0, 1, 7, 0, 0, 1, 1, 2];
        let mut reader = BorshReader::new(&data);
        let values = reader.seq::<Option<u16>>().unwrap();
        assert_eq!(
            values.iter().collect::<std::vec::Vec<_>>(),
            [Some(7), None, Some(513)]
        );
        assert!(reader.remaining().is_empty());
        // An option tag other than 0 or 1 is refused inside a vector too.
        let bad = [1, 0, 0, 0, 2, 7, 0];
        assert_eq!(
            BorshReader::new(&bad)
                .seq::<Option<u16>>()
                .map(|seq| seq.len()),
            Err(ProgramError::InvalidAccountData)
        );

        // Vec<Vec<String>>: ["a", "bc"], [], ["d"].
        let mut nested = std::vec::Vec::new();
        nested.extend_from_slice(&3u32.to_le_bytes());
        nested.extend_from_slice(&text(&["a", "bc"]));
        nested.extend_from_slice(&text(&[]));
        nested.extend_from_slice(&text(&["d"]));
        let mut reader = BorshReader::new(&nested);
        let rows = reader.seq::<BorshSeq<'_, &str>>().unwrap();
        let lens: std::vec::Vec<usize> = rows.iter().map(|row| row.len()).collect();
        assert_eq!(lens, [2, 0, 1]);
        let joined: std::string::String = rows.iter().flatten().collect();
        assert_eq!(joined, "abcd");
        assert!(reader.remaining().is_empty());

        // Two addresses and a `[[u8; 3]; 2]`, as an array is written.
        let mut fixed = std::vec::Vec::new();
        fixed.extend_from_slice(&[5u8; 32]);
        fixed.extend_from_slice(&[6u8; 32]);
        fixed.extend_from_slice(&[1, 2, 3, 4, 5, 6]);
        let mut reader = BorshReader::new(&fixed);
        let keys = reader.run::<&Address>(2).unwrap();
        assert_eq!(
            keys.iter().collect::<std::vec::Vec<_>>(),
            [&Address::new([5u8; 32]), &Address::new([6u8; 32])]
        );
        let triples = reader.run::<&[u8; 3]>(2).unwrap();
        assert_eq!(
            triples.iter().collect::<std::vec::Vec<_>>(),
            [&[1, 2, 3], &[4, 5, 6]]
        );
        assert_eq!(
            reader.run::<&[u8; 3]>(1).map(|seq| seq.len()),
            Err(ProgramError::AccountDataTooSmall)
        );
        assert_eq!(
            reader.view::<bool>(),
            Err(ProgramError::AccountDataTooSmall)
        );
    }

    #[test]
    fn a_float_is_its_bits_unless_they_are_a_nan() {
        let mut data = std::vec::Vec::new();
        data.extend_from_slice(&1.5f32.to_le_bytes());
        data.extend_from_slice(&(-0.0f64).to_le_bytes());
        data.extend_from_slice(&f32::INFINITY.to_le_bytes());
        data.extend_from_slice(&f64::NEG_INFINITY.to_le_bytes());
        let mut reader = BorshReader::new(&data);
        assert_eq!(reader.f32(), Ok(1.5));
        assert_eq!(reader.f64().map(f64::to_bits), Ok((-0.0f64).to_bits()));
        assert_eq!(reader.view::<f32>(), Ok(f32::INFINITY));
        assert_eq!(reader.view::<f64>(), Ok(f64::NEG_INFINITY));
        assert!(reader.remaining().is_empty());

        // Every NaN is refused, quiet or signalling, of either sign, and
        // the reader stays in front of it.
        for bits in [
            0x7fc0_0000u32,
            0x7f80_0001,
            0xffc0_0000,
            0xff80_0001,
            u32::MAX,
        ] {
            assert!(f32::from_bits(bits).is_nan());
            let bytes = bits.to_le_bytes();
            let mut reader = BorshReader::new(&bytes);
            assert_eq!(reader.f32(), Err(ProgramError::InvalidAccountData));
            assert_eq!(reader.remaining(), &bytes[..]);
        }
        for bits in [
            0x7ff8_0000_0000_0000u64,
            0x7ff0_0000_0000_0001,
            0xfff8_0000_0000_0000,
            u64::MAX,
        ] {
            assert!(f64::from_bits(bits).is_nan());
            let bytes = bits.to_le_bytes();
            let mut reader = BorshReader::new(&bytes);
            assert_eq!(reader.f64(), Err(ProgramError::InvalidAccountData));
            assert_eq!(reader.remaining(), &bytes[..]);
        }
        // The largest finite values on either side of the line are kept.
        for bits in [0x7f7f_ffffu32, 0xff7f_ffff, 0x7f80_0000, 0xff80_0000] {
            assert!(!f32::from_bits(bits).is_nan());
            assert_eq!(
                BorshReader::new(&bits.to_le_bytes())
                    .f32()
                    .map(f32::to_bits),
                Ok(bits)
            );
        }
        assert_eq!(
            BorshReader::new(&1u16.to_le_bytes()).f32(),
            Err(ProgramError::AccountDataTooSmall)
        );
    }

    #[test]
    fn an_array_inside_a_vector_has_no_count_of_its_own() {
        // Vec<[String; 2]>: ["a", "bc"], ["", "d"].
        let mut data = std::vec::Vec::new();
        data.extend_from_slice(&2u32.to_le_bytes());
        for word in ["a", "bc", "", "d"] {
            data.extend_from_slice(&(word.len() as u32).to_le_bytes());
            data.extend_from_slice(word.as_bytes());
        }
        let mut reader = BorshReader::new(&data);
        let pairs = reader.seq::<BorshArray<'_, &str, 2>>().unwrap();
        assert!(reader.remaining().is_empty());
        assert_eq!(pairs.len(), 2);
        let mut seen = std::vec::Vec::new();
        for pair in pairs {
            assert_eq!(pair.len(), 2);
            seen.push(pair.iter().collect::<std::vec::Vec<_>>());
            assert_eq!(pair.into_iter().count(), 2);
        }
        assert_eq!(seen, [["a", "bc"], ["", "d"]]);
        assert_eq!(<BorshArray<'_, &str, 2> as BorshView>::MIN_LEN, 8);

        // One string short, the vector is refused whole.
        let short = &data[..data.len() - 5];
        let mut reader = BorshReader::new(short);
        assert_eq!(
            reader.seq::<BorshArray<'_, &str, 2>>().map(|seq| seq.len()),
            Err(ProgramError::AccountDataTooSmall)
        );
        assert_eq!(reader.remaining(), short);
    }

    #[test]
    fn plain_runs_keep_the_cursor_and_the_iterator_in_bounds() {
        let data = [9u8, 1, 0, 2, 0, 3, 0, 4, 0, 99];
        let mut reader = BorshReader::new(&data[1..]);
        let pairs = reader.run::<BorshArray<'_, u16, 2>>(2).unwrap();
        assert_eq!(reader.remaining(), &[99]);
        assert_eq!(pairs.as_bytes().as_ptr(), data[1..].as_ptr());
        let mut groups = pairs.iter();
        let mut last = groups.nth(1).unwrap().iter();
        assert_eq!(last.next(), Some(3));
        assert_eq!(last.next(), Some(4));
        assert_eq!(last.nth(usize::MAX), None);
        assert_eq!(groups.len(), 0);
        let rest = reader.remaining();
        assert!(reader.run::<u64>(usize::MAX).is_err());
        assert_eq!(reader.remaining(), rest);
    }

    #[test]
    fn indexed_reads_use_the_width_proved_by_the_remaining_bytes() {
        use core::cell::Cell;
        std::thread_local! { static READS: Cell<usize> = const { Cell::new(0) }; }
        struct Choice(Option<u64>);
        impl<'a> BorshView<'a> for Choice {
            const MIN_LEN: usize = 1;
            fn read(reader: &mut BorshReader<'a>) -> Result<Self, ProgramError> {
                READS.with(|n| n.set(n.get() + 1));
                reader.view().map(Self)
            }
        }
        let mut bytes = [0u8; 16];
        bytes[0] = 1;
        bytes[1] = 42;
        let mut reader = BorshReader::new(&bytes);
        let choices = reader.run::<Choice>(8).unwrap();
        let mut iter = choices.iter();
        READS.with(|n| n.set(0));
        assert_eq!(iter.nth(2).unwrap().0, None);
        assert_eq!(READS.with(Cell::get), 3);
        assert_eq!(iter.nth(4).unwrap().0, None);
        assert_eq!(READS.with(Cell::get), 4);
        assert!(iter.next().is_none());
        assert_eq!(choices.iter().next().unwrap().0, Some(42));
    }

    #[test]
    fn fixed_width_alone_does_not_validate_boolean_or_float_values() {
        let data = [0, 1, 0, 2];
        let mut reader = BorshReader::new(&data);
        assert!(reader.run::<BorshArray<'_, bool, 2>>(2).is_err());
        assert_eq!(reader.remaining(), data);
        let data = f32::NAN.to_le_bytes();
        let mut reader = BorshReader::new(&data);
        assert!(reader.run::<f32>(1).is_err());
        assert_eq!(reader.remaining(), data);
    }

    #[test]
    fn an_iterator_ends_at_bytes_it_cannot_read() {
        // Only the reader makes a `BorshSeq`, after reading every element.
        // One built by hand here with a count its bytes do not hold ends
        // early and stays ended.
        let data = text(&["a"]);
        let seq = BorshSeq::<&str> {
            count: 3,
            bytes: &data[4..],
            of: PhantomData,
        };
        let mut items = seq.iter();
        assert_eq!(items.len(), 3);
        assert_eq!(items.next(), Some("a"));
        assert_eq!(items.next(), None);
        assert_eq!(items.len(), 0);
        assert_eq!(items.next(), None);
    }
}
