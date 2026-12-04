//! Checked, borrowed views of length-prefixed instruction strings.

use crate::ProgramError;

/// The longest string a plain `&str` instruction argument accepts.
///
/// A string argument is a little-endian `u16` byte count followed by that
/// many bytes, and a manifest gives the size of an argument as a `u16`, so
/// the count and the two bytes before it have to fit one.
pub const MAX_STR_ARG_LEN: usize = u16::MAX as usize - 2;

/// Split one length-prefixed UTF-8 string of at most `max` bytes off the
/// front of `input`, and return it with what follows it.
///
/// The string is not copied. A missing or short prefix, a count above `max`,
/// fewer bytes than the count, and bytes that are not UTF-8 are all
/// `InvalidInstructionData`.
#[inline]
pub fn parse_str_prefix(input: &[u8], max: usize) -> Result<(&str, &[u8]), ProgramError> {
    let (prefix, body) = input
        .split_first_chunk::<2>()
        .ok_or(ProgramError::InvalidInstructionData)?;
    let len = u16::from_le_bytes(*prefix) as usize;
    if len > max {
        return Err(ProgramError::InvalidInstructionData);
    }
    let (bytes, rest) = body
        .split_at_checked(len)
        .ok_or(ProgramError::InvalidInstructionData)?;
    let value = core::str::from_utf8(bytes).map_err(|_| ProgramError::InvalidInstructionData)?;
    Ok((value, rest))
}

/// One length-prefixed UTF-8 string of at most `max` bytes that is the whole
/// of `input`.
///
/// This is what a handler's last argument is read with. It makes the two
/// tests hand-written code makes, that the prefix is there and that the
/// count is the number of bytes after it, and the bound comes with the
/// first of them.
#[inline]
pub fn parse_str_exact(input: &[u8], max: usize) -> Result<&str, ProgramError> {
    // One test for both ends. An input shorter than its prefix wraps to a
    // length no bound allows, and a body longer than `max` is not a string
    // of at most `max` bytes whatever its count says.
    let body_len = input.len().wrapping_sub(2);
    if body_len > max || max > usize::MAX - 2 {
        return Err(ProgramError::InvalidInstructionData);
    }
    let count = u16::from_le_bytes([input[0], input[1]]) as usize;
    if count != body_len {
        return Err(ProgramError::InvalidInstructionData);
    }
    core::str::from_utf8(&input[2..]).map_err(|_| ProgramError::InvalidInstructionData)
}

/// A borrowed UTF-8 string of at most `N` bytes.
///
/// The wire format is the one [`BoundedString`](crate::BoundedString) uses:
/// a little-endian `u16` byte count, then the bytes. `BoundedString<N>`
/// copies them into an `N`-byte buffer of its own. This type points at them
/// where they are, in the instruction data, so a 200-byte memo costs the
/// length test and the UTF-8 check and no copy.
///
/// As a handler argument it reads like a `&str`:
///
/// ```ignore
/// #[instruction(3)]
/// pub fn rename(ctx: Ctx<Rename>, name: BoundedStr<'_, 32>) -> ProgramResult {
///     ctx.accounts.profile.name.set_str(&name)
/// }
/// ```
///
/// A plain `&str` argument is the same view with no bound of its own.
///
/// The view cannot outlive its input:
/// ```compile_fail
/// use hopper_runtime::BoundedStr;
/// let name = {
///     let bytes = [2, 0, b'h', b'i'];
///     BoundedStr::<8>::parse_exact(&bytes).unwrap()
/// };
/// assert_eq!(name.as_str(), "hi");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoundedStr<'a, const N: usize> {
    value: &'a str,
}

impl<'a, const N: usize> BoundedStr<'a, N> {
    /// A view of `value`, refused when it is longer than `N` bytes.
    ///
    /// This is how a caller makes one to pass to an instruction builder.
    #[inline]
    pub const fn new(value: &'a str) -> Result<Self, ProgramError> {
        if value.len() > N {
            return Err(ProgramError::InvalidInstructionData);
        }
        Ok(Self { value })
    }

    /// Parse one string and return its view and the unconsumed suffix.
    #[inline]
    pub fn parse_prefix(input: &'a [u8]) -> Result<(Self, &'a [u8]), ProgramError> {
        let (value, rest) = parse_str_prefix(input, N)?;
        Ok((Self { value }, rest))
    }

    /// Parse a string occupying the entire input; refuse trailing bytes.
    #[inline]
    pub fn parse_exact(input: &'a [u8]) -> Result<Self, ProgramError> {
        match parse_str_exact(input, N) {
            Ok(value) => Ok(Self { value }),
            Err(error) => Err(error),
        }
    }

    /// The validated string, still backed by the original input.
    ///
    /// The compiler is told the string is at most `N` bytes, so copying it
    /// into an `N`-byte field needs no length test of the handler's own.
    #[inline(always)]
    pub const fn as_str(&self) -> &'a str {
        // SAFETY: the field is private and every constructor refuses a
        // string longer than `N` bytes, so the length is at most `N`.
        unsafe { core::hint::assert_unchecked(self.value.len() <= N) };
        self.value
    }

    /// The string's bytes.
    #[inline(always)]
    pub const fn as_bytes(&self) -> &'a [u8] {
        self.as_str().as_bytes()
    }

    /// Number of bytes present, independent of the declared bound.
    #[inline(always)]
    pub const fn len(&self) -> usize {
        self.as_str().len()
    }

    /// Whether the string is empty.
    #[inline(always)]
    pub const fn is_empty(&self) -> bool {
        self.value.is_empty()
    }
}

impl<const N: usize> core::ops::Deref for BoundedStr<'_, N> {
    type Target = str;

    #[inline(always)]
    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl<const N: usize> AsRef<str> for BoundedStr<'_, N> {
    #[inline(always)]
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl<const N: usize> PartialEq<str> for BoundedStr<'_, N> {
    #[inline(always)]
    fn eq(&self, other: &str) -> bool {
        self.value == other
    }
}

impl<const N: usize> PartialEq<&str> for BoundedStr<'_, N> {
    #[inline(always)]
    fn eq(&self, other: &&str) -> bool {
        self.value == *other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_string_is_borrowed_where_it_lies_and_the_rest_is_returned() {
        let input = [9, 3, 0, b'a', b'b', b'c', 7, 7];
        let (name, rest) = BoundedStr::<8>::parse_prefix(&input[1..]).unwrap();
        assert_eq!(name, "abc");
        assert_eq!(name.len(), 3);
        assert!(!name.is_empty());
        assert_eq!(rest, &[7, 7]);
        // The view is the input's own bytes, not a copy.
        assert_eq!(name.as_bytes().as_ptr(), input[3..].as_ptr());
        // It reads as a `str` wherever one is taken.
        assert!(name.starts_with("ab"));
        let plain: &str = &name;
        assert_eq!(plain, "abc");
    }

    #[test]
    fn a_whole_input_is_one_string_or_refused() {
        let refused = Some(ProgramError::InvalidInstructionData);
        assert_eq!(parse_str_exact(&[3, 0, b'a', b'b', b'c'], 8), Ok("abc"));
        assert_eq!(parse_str_exact(&[0, 0], 0), Ok(""));
        assert_eq!(parse_str_exact(&[3, 0, b'a', b'b', b'c'], 3), Ok("abc"));
        // No prefix, half of one, and a count on either side of the bytes.
        assert_eq!(parse_str_exact(&[], 8).err(), refused);
        assert_eq!(parse_str_exact(&[0], 8).err(), refused);
        assert_eq!(parse_str_exact(&[2, 0, b'a', b'b', b'c'], 8).err(), refused);
        assert_eq!(parse_str_exact(&[4, 0, b'a', b'b', b'c'], 8).err(), refused);
        // Above the bound, with the count right and with it wrong.
        assert_eq!(parse_str_exact(&[3, 0, b'a', b'b', b'c'], 2).err(), refused);
        assert_eq!(parse_str_exact(&[2, 0, b'a', b'b', b'c'], 2).err(), refused);
        // Not UTF-8.
        assert_eq!(parse_str_exact(&[1, 0, 0x80], 8).err(), refused);
        // A bound no prefix could be subtracted from refuses, not wraps.
        assert_eq!(parse_str_exact(&[], usize::MAX).err(), refused);
        assert_eq!(parse_str_exact(&[0], usize::MAX - 1).err(), refused);

        // The exact parser and the prefix parser agree on every short input.
        for len in 0..6usize {
            for count in 0..6u8 {
                let mut input = [0u8; 8];
                input[0] = count;
                let input = &input[..(len + 2).min(8)];
                let exact = BoundedStr::<4>::parse_exact(input).ok();
                let prefix = BoundedStr::<4>::parse_prefix(input)
                    .ok()
                    .filter(|(_, rest)| rest.is_empty())
                    .map(|(value, _)| value);
                assert_eq!(exact, prefix, "len {len} count {count}");
            }
        }
    }

    #[test]
    fn the_empty_string_is_two_zero_bytes() {
        let (name, rest) = BoundedStr::<0>::parse_prefix(&[0, 0]).unwrap();
        assert!(name.is_empty());
        assert!(rest.is_empty());
        assert_eq!(BoundedStr::<4>::parse_exact(&[0, 0]).unwrap(), "");
    }

    #[test]
    fn every_malformed_string_is_refused() {
        let refused = Some(ProgramError::InvalidInstructionData);
        // No prefix, and half of one.
        assert_eq!(BoundedStr::<8>::parse_prefix(&[]).err(), refused);
        assert_eq!(BoundedStr::<8>::parse_prefix(&[1]).err(), refused);
        // A count above the bound, with the bytes present.
        assert_eq!(
            BoundedStr::<2>::parse_prefix(&[3, 0, b'a', b'b', b'c']).err(),
            refused
        );
        // A count the input does not hold.
        assert_eq!(
            BoundedStr::<8>::parse_prefix(&[3, 0, b'a', b'b']).err(),
            refused
        );
        // Bytes that are not UTF-8: a lone continuation byte, a cut sequence.
        assert_eq!(BoundedStr::<8>::parse_prefix(&[1, 0, 0x80]).err(), refused);
        assert_eq!(
            BoundedStr::<8>::parse_prefix(&[2, 0, 0xE2, 0x82]).err(),
            refused
        );
        // Trailing bytes, where the whole input has to be the string.
        assert_eq!(
            BoundedStr::<8>::parse_exact(&[1, 0, b'a', 0]).err(),
            refused
        );
        // The bound counts bytes, not characters.
        assert!(BoundedStr::<3>::parse_exact(&[3, 0, 0xE2, 0x82, 0xAC]).is_ok());
        assert_eq!(
            BoundedStr::<2>::parse_exact(&[3, 0, 0xE2, 0x82, 0xAC]).err(),
            refused
        );
    }

    #[test]
    fn a_view_made_by_a_caller_holds_the_same_bound() {
        assert_eq!(BoundedStr::<3>::new("abc").unwrap().as_str(), "abc");
        assert_eq!(
            BoundedStr::<2>::new("abc").err(),
            Some(ProgramError::InvalidInstructionData)
        );
    }

    #[test]
    fn the_plain_form_takes_any_length_up_to_the_wire_limit() {
        let mut input = [b'x'; 302];
        input[..2].copy_from_slice(&300u16.to_le_bytes());
        let (value, rest) = parse_str_prefix(&input, MAX_STR_ARG_LEN).unwrap();
        assert_eq!(value.len(), 300);
        assert!(rest.is_empty());
        assert_eq!(MAX_STR_ARG_LEN + 2, u16::MAX as usize);
    }
}
