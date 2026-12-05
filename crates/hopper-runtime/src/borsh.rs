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
}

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
}
