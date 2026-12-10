use core::convert::TryInto;
use core::mem::size_of;

#[path = "record_borrows.rs"]
mod record_borrows;
pub use record_borrows::with_records_mut;
#[path = "record_access.rs"]
mod record_access;
pub use record_access::{lend_in_frame, prepare_records, RecordCell, RecordPages};

use hopper_core::abi::{
    TypedAddress, UntypedAddress, WireBool, WireI128, WireI16, WireI32, WireI64, WireU128, WireU16,
    WireU32, WireU64,
};
use hopper_runtime::ix::{Built, IxKeys};
use hopper_runtime::{
    Address, BoundedSlice, BoundedStr, BoundedString, BoundedVec, ProgramError, MAX_STR_ARG_LEN,
};

/// A field's bytes, for the encoder `#[hopper::args]` writes.
pub use hopper_runtime::bytes_of;

mod transition_integer {
    pub trait Sealed {}
}

/// Exact nonnegative credits and debits used by generated transition handlers.
pub trait TransitionInteger: transition_integer::Sealed {
    type Amount;
    fn credit(&mut self, amount: Self::Amount) -> hopper_runtime::ProgramResult;
    fn debit(&mut self, amount: Self::Amount) -> hopper_runtime::ProgramResult;
}

macro_rules! transition_integers {
    ($($wire:ty => $native:ty),* $(,)?) => {$(
        impl transition_integer::Sealed for $wire {}
        impl TransitionInteger for $wire {
            type Amount = $native;
            #[inline(always)]
            fn credit(&mut self, amount: $native) -> hopper_runtime::ProgramResult {
                if amount < <$native>::default() { return Err(ProgramError::InvalidInstructionData); }
                self.checked_add_assign(amount)
            }
            #[inline(always)]
            fn debit(&mut self, amount: $native) -> hopper_runtime::ProgramResult {
                if amount < <$native>::default() { return Err(ProgramError::InvalidInstructionData); }
                self.checked_sub_assign(amount)
            }
        }
    )*};
}
transition_integers!(WireU16 => u16, WireU32 => u32, WireU64 => u64, WireU128 => u128,
                     WireI16 => i16, WireI32 => i32, WireI64 => i64, WireI128 => i128);

/// Preserve the handler closure's return boundary and infer its original state type.
#[inline(always)]
pub fn apply_outcome_edit<T>(
    state: &mut T,
    action: impl FnOnce(&mut T) -> hopper_runtime::ProgramResult,
) -> hopper_runtime::ProgramResult {
    action(state)
}

/// Bounded decoder over the instruction payload after the discriminator byte.
pub struct Decoder<'a> {
    rest: &'a [u8],
    input_len: usize,
}

impl<'a> Decoder<'a> {
    #[inline(always)]
    pub const fn new(data: &'a [u8]) -> Self {
        Self {
            rest: data,
            input_len: data.len(),
        }
    }

    #[inline(always)]
    pub const fn offset(&self) -> usize {
        self.input_len - self.rest.len()
    }

    #[inline(always)]
    pub fn remaining(&self) -> &'a [u8] {
        self.rest
    }

    #[inline]
    pub fn finish(&self) -> Result<(), ProgramError> {
        if self.rest.is_empty() {
            Ok(())
        } else {
            Err(ProgramError::InvalidInstructionData)
        }
    }

    #[inline]
    pub fn take_remaining(&mut self) -> &'a [u8] {
        core::mem::take(&mut self.rest)
    }

    #[inline]
    pub fn read_array<const N: usize>(&mut self) -> Result<[u8; N], ProgramError> {
        self.take(N)?
            .try_into()
            .map_err(|_| ProgramError::InvalidInstructionData)
    }

    #[inline]
    pub fn read_array_ref<const N: usize>(&mut self) -> Result<&'a [u8; N], ProgramError> {
        self.take(N)?
            .try_into()
            .map_err(|_| ProgramError::InvalidInstructionData)
    }

    #[inline]
    fn take(&mut self, len: usize) -> Result<&'a [u8], ProgramError> {
        let (slice, rest) = self
            .rest
            .split_at_checked(len)
            .ok_or(ProgramError::InvalidInstructionData)?;
        self.rest = rest;
        Ok(slice)
    }

    #[inline]
    fn read_copy<T: hopper_runtime::ValuePod>(&mut self) -> Result<T, ProgramError> {
        let bytes = self.take(size_of::<T>())?;
        // SAFETY: `take` returned exactly `size_of::<T>()` initialized bytes,
        // and `ValuePod` guarantees every such bit pattern is a valid `T`.
        // `read_unaligned` imposes no alignment requirement on the byte slice.
        Ok(unsafe { core::ptr::read_unaligned(bytes.as_ptr() as *const T) })
    }
}

/// A handler's `Ok` value on its way to return data.
///
/// The generated dispatcher wraps the value and calls `publish` on a
/// reference to the wrapper. Method lookup tries [`PublishWire`] first,
/// which covers every padding-free wire type (`WireU64`, `Address`, byte
/// arrays, `#[hopper::pod]` structs), and falls back to [`PublishNative`]
/// for the native integers and `bool`, which go out little-endian. A type
/// that is neither does not compile as a handler return value.
pub struct Returned<'a, T>(pub &'a T);

/// Return-data publication for wire types. See [`Returned`].
pub trait PublishWire {
    fn publish(&self) -> Result<(), ProgramError>;
}

impl<T: hopper_runtime::Pod> PublishWire for Returned<'_, T> {
    #[inline(always)]
    fn publish(&self) -> Result<(), ProgramError> {
        hopper_runtime::return_data::try_set_return_pod(self.0)
    }
}

/// Return-data publication for native integers and `bool`. See [`Returned`].
pub trait PublishNative {
    fn publish(&self) -> Result<(), ProgramError>;
}

macro_rules! publish_native {
    ($($ty:ty),* $(,)?) => {$(
        impl PublishNative for &Returned<'_, $ty> {
            #[inline(always)]
            fn publish(&self) -> Result<(), ProgramError> {
                hopper_runtime::return_data::set_return_data(&self.0.to_le_bytes());
                Ok(())
            }
        }
    )*};
}
publish_native!(u16, u32, u64, u128, i16, i32, i64, i128);

impl PublishNative for &Returned<'_, bool> {
    #[inline(always)]
    fn publish(&self) -> Result<(), ProgramError> {
        hopper_runtime::return_data::set_return_data(&[*self.0 as u8]);
        Ok(())
    }
}

/// What a handler's returned value is, for a generated client.
///
/// The manifest row of a return value has the handler's spelling of its
/// type, and a type alias hides what is behind it: `type Price = u64` is
/// spelled `Price`. `#[program]` reads `ReturnKind::<T>::KIND` for the row,
/// which is the kind `T` declares as an instruction argument, the same
/// through an alias, a wire integer or an address. A type that declares
/// none, a `#[hopper::pod]` struct or a byte array, falls back to
/// [`UndeclaredReturn`], and a client reads its bytes.
pub struct ReturnKind<T>(core::marker::PhantomData<T>);

impl<T: DecodeInstructionArg<'static>> ReturnKind<T> {
    // A returned value is one fixed value, so only a scalar says more than
    // its bytes do.
    pub const KIND: hopper_schema::ArgKind = match (T::ENCODING, T::KIND) {
        (hopper_schema::ArgEncoding::Fixed, hopper_schema::ArgKind::Scalar(scalar)) => {
            hopper_schema::ArgKind::Scalar(scalar)
        }
        _ => hopper_schema::ArgKind::Undeclared,
    };
}

/// The kind of a returned value whose type declares none. See
/// [`ReturnKind`].
pub trait UndeclaredReturn {
    const KIND: hopper_schema::ArgKind = hopper_schema::ArgKind::Undeclared;
}

impl<T> UndeclaredReturn for ReturnKind<T> {}

/// Compile-time proof that the type a caller reads a returned value into is
/// as large as the manifest says the value is. `declare_program!` names
/// `MATCHES` for a return type it cannot spell itself, so a caller that
/// binds the result to a type of another size does not compile.
pub struct ReturnSize<T, const N: usize>(core::marker::PhantomData<T>);

impl<T, const N: usize> ReturnSize<T, N> {
    pub const MATCHES: () = assert!(
        core::mem::size_of::<T>() == N,
        "the type this returned value is read into is not the size the manifest gives"
    );
}

/// Compile-time proof that the element type a caller passes for a vector
/// argument is as large as the manifest says one element is.
/// `declare_program!` names `MATCHES` where it writes the elements, so a
/// call with elements of another size does not compile.
///
/// ```
/// let () = hopper::__macro_support::ElementSize::<[u8; 8], 8>::MATCHES;
/// ```
///
/// ```compile_fail
/// let () = hopper::__macro_support::ElementSize::<[u8; 4], 8>::MATCHES;
/// ```
pub struct ElementSize<T, const N: usize>(core::marker::PhantomData<T>);

impl<T, const N: usize> ElementSize<T, N> {
    pub const MATCHES: () = assert!(
        core::mem::size_of::<T>() == N,
        "the elements passed for this vector argument are not the size the manifest gives"
    );
}

/// The leading values of a handler's arguments, copied out for the context
/// that declared them with `#[instruction(..)]`.
///
/// `Self` is a tuple of references to every value the handler takes and `P`
/// the tuple of the values the context declared. `#[program]` passes the
/// first; the context's generated binder names the second, so a handler
/// does not state how many of its arguments the context takes.
#[diagnostic::on_unimplemented(
    message = "the handler's leading arguments are not the instruction arguments its context declares",
    note = "the context's `#[instruction(name: Type, ..)]` list has to be the first arguments of the handler, in the same order and of the same types",
    note = "a handler with more than twelve arguments states the count: `#[instruction(N, ctx_args = K)]`"
)]
pub trait ArgPrefix<P> {
    fn prefix(self) -> P;
}

macro_rules! arg_prefix {
    ([$($head:ident)*] [$($tail:ident)*]) => {
        impl<$($head: Copy,)* $($tail,)*> ArgPrefix<($($head,)*)> for ($(&$head,)* $(&$tail,)*) {
            #[inline(always)]
            #[allow(non_snake_case, unused_variables, clippy::unused_unit)]
            fn prefix(self) -> ($($head,)*) {
                let ($($head,)* $($tail,)*) = self;
                ($(*$head,)*)
            }
        }
    };
}

// Every split of every argument list of up to twelve values.
macro_rules! arg_prefixes {
    (@splits [$($head:ident)*] []) => {
        arg_prefix!([$($head)*] []);
    };
    (@splits [$($head:ident)*] [$next:ident $($tail:ident)*]) => {
        arg_prefix!([$($head)*] [$next $($tail)*]);
        arg_prefixes!(@splits [$($head)* $next] [$($tail)*]);
    };
    () => {
        arg_prefixes!(@splits [] []);
    };
    ($first:ident $($rest:ident)*) => {
        arg_prefixes!(@splits [] [$first $($rest)*]);
        arg_prefixes!($($rest)*);
    };
}
arg_prefixes!(A B C D E F G H I J K L);

/// Select a wire-backed or owned argument while binding a typed context.
/// Inherent methods select types with an identical wire representation.
/// The trait fallback calls the author's decoder for every other type.
pub struct BindArg<T>(pub core::marker::PhantomData<T>);

pub struct OwnedArg<T>(T);

impl<T> OwnedArg<T> {
    #[inline(always)]
    pub fn as_arg(&self) -> &T {
        &self.0
    }

    #[inline(always)]
    pub fn into_arg(self) -> T {
        self.0
    }
}

pub struct BorrowedArg<'a, T>(&'a T);

impl<T: Copy> BorrowedArg<'_, T> {
    #[inline(always)]
    pub fn as_arg(&self) -> &T {
        self.0
    }

    #[inline(always)]
    pub fn into_arg(self) -> T {
        *self.0
    }
}

pub trait DecodeOwnedArg<'a, T: DecodeInstructionArg<'a>> {
    #[inline(always)]
    fn read_for_bind<const LAST: bool>(
        &self,
        decoder: &mut Decoder<'a>,
    ) -> Result<OwnedArg<T>, ProgramError> {
        if LAST {
            T::decode_last(decoder).map(OwnedArg)
        } else {
            T::decode(decoder).map(OwnedArg)
        }
    }
}

impl<'a, T: DecodeInstructionArg<'a>> DecodeOwnedArg<'a, T> for BindArg<T> {}

impl BindArg<Address> {
    #[inline(always)]
    pub fn read_for_bind<'a, const LAST: bool>(
        &self,
        decoder: &mut Decoder<'a>,
    ) -> Result<BorrowedArg<'a, Address>, ProgramError> {
        let bytes = decoder.read_array_ref::<32>()?;
        if LAST {
            decoder.finish()?;
        }
        // SAFETY: Address is transparent over [u8; 32], has alignment one,
        // and accepts every bit pattern. The reference borrows the wire bytes.
        Ok(BorrowedArg(unsafe {
            &*(bytes as *const [u8; 32]).cast::<Address>()
        }))
    }
}

impl<const N: usize> BindArg<[u8; N]> {
    #[inline(always)]
    pub fn read_for_bind<'a, const LAST: bool>(
        &self,
        decoder: &mut Decoder<'a>,
    ) -> Result<BorrowedArg<'a, [u8; N]>, ProgramError> {
        let bytes = decoder.read_array_ref::<N>()?;
        if LAST {
            decoder.finish()?;
        }
        Ok(BorrowedArg(bytes))
    }
}

/// Decode a single authored handler argument from instruction bytes.
pub trait DecodeInstructionArg<'a>: Sized {
    /// Maximum wire footprint when supplied by a decoder.
    /// Zero means the decoder has not declared a fixed size.
    const WIRE_SIZE: usize = 0;

    /// Wire encoding, independent of the handler's type spelling or aliases.
    const ENCODING: hopper_schema::ArgEncoding = hopper_schema::ArgEncoding::Fixed;

    /// What the value is, for a generated client: an integer, a boolean, an
    /// address, one of those that may be absent, or a vector of them. The
    /// manifest publishes it beside the handler's spelling, so a type alias
    /// hides nothing. A decoder that says nothing leaves the client with the
    /// spelling and, failing that, the bytes.
    const KIND: hopper_schema::ArgKind = hopper_schema::ArgKind::Undeclared;

    fn decode(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError>;

    /// Decode a handler's last argument, which has to use every byte left.
    ///
    /// The same as [`decode`](Self::decode) and a test that nothing follows.
    /// A type that reads a length of its own can make one test of the two.
    #[inline]
    fn decode_last(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
        let value = Self::decode(decoder)?;
        decoder.finish()?;
        Ok(value)
    }
}

/// The number of bytes an argument of type `T` takes, when that is the same
/// number for every value: a fixed encoding with a declared size.
#[inline(always)]
pub const fn fixed_arg_len<'a, T: DecodeInstructionArg<'a>>() -> Option<usize> {
    match T::ENCODING {
        hopper_schema::ArgEncoding::Fixed if T::WIRE_SIZE != 0 => Some(T::WIRE_SIZE),
        _ => None,
    }
}

/// The length of an argument list when every argument has a fixed one.
///
/// The generated dispatcher compares the instruction data with it once,
/// before it decodes anything. The decoder still tests every read, and with
/// the whole length known those tests are constants the compiler removes,
/// so a handler with four fixed arguments makes one length test and not
/// five. Every decoding failure is `InvalidInstructionData`, short data and
/// trailing bytes alike, so the one test refuses the same inputs with the
/// same error.
#[inline(always)]
pub const fn exact_args_len(lens: &[Option<usize>]) -> Option<usize> {
    let mut total = 0usize;
    let mut i = 0;
    while i < lens.len() {
        match lens[i] {
            Some(len) => total += len,
            None => return None,
        }
        i += 1;
    }
    Some(total)
}

impl<'a> DecodeInstructionArg<'a> for u8 {
    const WIRE_SIZE: usize = 1;
    const KIND: hopper_schema::ArgKind = hopper_schema::ArgKind::Scalar(hopper_schema::Scalar::U8);
    #[inline(always)]
    fn decode(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
        decoder.read_copy::<Self>()
    }
}

impl<'a> DecodeInstructionArg<'a> for i8 {
    const WIRE_SIZE: usize = 1;
    const KIND: hopper_schema::ArgKind = hopper_schema::ArgKind::Scalar(hopper_schema::Scalar::I8);
    #[inline(always)]
    fn decode(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
        decoder.read_copy::<Self>()
    }
}

macro_rules! impl_decode_le {
    ($($ty:ty => $scalar:ident),* $(,)?) => {
        $(
            impl<'a> DecodeInstructionArg<'a> for $ty {
                const WIRE_SIZE: usize = size_of::<$ty>();
                const KIND: hopper_schema::ArgKind =
                    hopper_schema::ArgKind::Scalar(hopper_schema::Scalar::$scalar);
                #[inline(always)]
                fn decode(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
                    let bytes = decoder.read_array::<{ core::mem::size_of::<$ty>() }>()?;
                    Ok(<$ty>::from_le_bytes(bytes))
                }
            }
        )*
    };
}

impl_decode_le!(
    u16 => U16,
    u32 => U32,
    u64 => U64,
    u128 => U128,
    i16 => I16,
    i32 => I32,
    i64 => I64,
    i128 => I128,
);

impl<'a> DecodeInstructionArg<'a> for bool {
    const WIRE_SIZE: usize = 1;
    const KIND: hopper_schema::ArgKind =
        hopper_schema::ArgKind::Scalar(hopper_schema::Scalar::Bool);
    #[inline]
    fn decode(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
        match u8::decode(decoder)? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(ProgramError::InvalidInstructionData),
        }
    }
}

macro_rules! impl_decode_wire_int {
    ($($wire:ty => $native:ty),* $(,)?) => {
        $(
            impl<'a> DecodeInstructionArg<'a> for $wire {
                const WIRE_SIZE: usize = size_of::<$native>();
                const KIND: hopper_schema::ArgKind =
                    <$native as DecodeInstructionArg<'a>>::KIND;
                #[inline(always)]
                fn decode(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
                    Ok(<$wire>::new(<$native as DecodeInstructionArg<'a>>::decode(decoder)?))
                }
            }
        )*
    };
}

impl_decode_wire_int!(
    WireU16 => u16,
    WireU32 => u32,
    WireU64 => u64,
    WireU128 => u128,
    WireI16 => i16,
    WireI32 => i32,
    WireI64 => i64,
    WireI128 => i128,
);

impl<'a> DecodeInstructionArg<'a> for WireBool {
    const WIRE_SIZE: usize = 1;
    const KIND: hopper_schema::ArgKind =
        hopper_schema::ArgKind::Scalar(hopper_schema::Scalar::Bool);
    #[inline(always)]
    fn decode(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
        Ok(WireBool::new(bool::decode(decoder)?))
    }
}

impl<'a, T> DecodeInstructionArg<'a> for TypedAddress<T> {
    const WIRE_SIZE: usize = 32;
    const KIND: hopper_schema::ArgKind =
        hopper_schema::ArgKind::Scalar(hopper_schema::Scalar::Address);
    #[inline(always)]
    fn decode(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
        Ok(Self::new(decoder.read_array::<32>()?))
    }
}

impl<'a> DecodeInstructionArg<'a> for UntypedAddress {
    const WIRE_SIZE: usize = 32;
    const KIND: hopper_schema::ArgKind =
        hopper_schema::ArgKind::Scalar(hopper_schema::Scalar::Address);
    #[inline(always)]
    fn decode(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
        Ok(Self(decoder.read_array::<32>()?))
    }
}

impl<'a, E: hopper_runtime::UnitEnum> DecodeInstructionArg<'a> for hopper_runtime::EnumByte<E> {
    const WIRE_SIZE: usize = 1;
    /// One byte that must name a variant of `E`.
    #[inline(always)]
    fn decode(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
        let field = hopper_runtime::EnumByte::<E>::from_raw(decoder.read_copy::<u8>()?);
        field
            .validate()
            .map_err(|_| ProgramError::InvalidInstructionData)?;
        Ok(field)
    }
}

impl<'a> DecodeInstructionArg<'a> for Address {
    const WIRE_SIZE: usize = 32;
    const KIND: hopper_schema::ArgKind =
        hopper_schema::ArgKind::Scalar(hopper_schema::Scalar::Address);
    #[inline(always)]
    fn decode(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
        Ok(Address::new(decoder.read_array::<32>()?))
    }
}

impl<'a, const N: usize> DecodeInstructionArg<'a> for [u8; N] {
    const WIRE_SIZE: usize = N;
    #[inline(always)]
    fn decode(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
        decoder.read_array::<N>()
    }
}

impl<'a, const N: usize> DecodeInstructionArg<'a> for &'a [u8; N] {
    const WIRE_SIZE: usize = N;
    #[inline(always)]
    fn decode(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
        decoder.read_array_ref::<N>()
    }
}

/// The rest of the instruction data, with no length before it. The manifest
/// says so, which is how a generated client knows to append the bytes it is
/// given and not to refuse anything longer than nothing.
impl<'a> DecodeInstructionArg<'a> for &'a [u8] {
    const ENCODING: hopper_schema::ArgEncoding = hopper_schema::ArgEncoding::Rest;
    #[inline(always)]
    fn decode(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
        Ok(decoder.take_remaining())
    }
}

impl<'a, const N: usize> DecodeInstructionArg<'a> for BoundedString<N> {
    const WIRE_SIZE: usize = {
        assert!(
            N <= u16::MAX as usize - 2,
            "bounded string wire size must fit manifest u16"
        );
        2 + N
    };
    const ENCODING: hopper_schema::ArgEncoding =
        hopper_schema::ArgEncoding::BoundedString { max_len: N as u16 };
    #[inline]
    fn decode(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
        let (value, consumed) =
            <BoundedString<N> as hopper_runtime::TailCodec>::decode(decoder.remaining())
                .map_err(|_| ProgramError::InvalidInstructionData)?;
        value
            .as_str()
            .map_err(|_| ProgramError::InvalidInstructionData)?;
        decoder.take(consumed)?;
        Ok(value)
    }
}

/// A string borrowed from the instruction data: a `u16` byte count and the
/// bytes, checked as UTF-8 and not copied. The bound is the wire format's
/// own. `BoundedStr<'_, N>` is the same view with a bound in its type.
impl<'a> DecodeInstructionArg<'a> for &'a str {
    const WIRE_SIZE: usize = 2 + MAX_STR_ARG_LEN;
    const ENCODING: hopper_schema::ArgEncoding = hopper_schema::ArgEncoding::BoundedString {
        max_len: MAX_STR_ARG_LEN as u16,
    };
    #[inline]
    fn decode(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
        let (value, rest) = hopper_runtime::parse_str_prefix(decoder.remaining(), MAX_STR_ARG_LEN)?;
        decoder.rest = rest;
        Ok(value)
    }
    #[inline]
    fn decode_last(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
        hopper_runtime::parse_str_exact(decoder.take_remaining(), MAX_STR_ARG_LEN)
    }
}

impl<'a, const N: usize> DecodeInstructionArg<'a> for BoundedStr<'a, N> {
    const WIRE_SIZE: usize = {
        assert!(
            N <= MAX_STR_ARG_LEN,
            "bounded string wire size must fit manifest u16"
        );
        2 + N
    };
    const ENCODING: hopper_schema::ArgEncoding =
        hopper_schema::ArgEncoding::BoundedString { max_len: N as u16 };
    #[inline]
    fn decode(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
        let (value, rest) = Self::parse_prefix(decoder.remaining())?;
        decoder.rest = rest;
        Ok(value)
    }
    #[inline]
    fn decode_last(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
        Self::parse_exact(decoder.take_remaining())
    }
}

/// Whether every byte is zero, read a word at a time. The length is a
/// constant where this is called, so the loops unroll: eight bytes are one
/// load and one test.
#[inline(always)]
fn all_zero(bytes: &[u8]) -> bool {
    let mut words = bytes.chunks_exact(8);
    let mut seen = 0u64;
    for word in &mut words {
        let mut value = [0u8; 8];
        value.copy_from_slice(word);
        seen |= u64::from_ne_bytes(value);
    }
    for byte in words.remainder() {
        seen |= u64::from(*byte);
    }
    seen == 0
}

/// An argument that may be absent.
///
/// It takes the same number of bytes either way: one byte that is 0 or 1,
/// then the value's bytes. So every argument after it sits at a fixed
/// offset, and a handler whose arguments are all fixed size still makes one
/// length test. An absent value's bytes have to be zero, which leaves each
/// value exactly one encoding: `None` cannot be written 2^64 ways.
///
/// The value has to be of one fixed size. An optional string is the empty
/// string.
impl<'a, T: DecodeInstructionArg<'a>> DecodeInstructionArg<'a> for Option<T> {
    const WIRE_SIZE: usize = {
        assert!(
            matches!(T::ENCODING, hopper_schema::ArgEncoding::Fixed) && T::WIRE_SIZE != 0,
            "an optional instruction argument needs a value of one fixed size"
        );
        1 + T::WIRE_SIZE
    };
    const KIND: hopper_schema::ArgKind = match T::ENCODING {
        hopper_schema::ArgEncoding::Fixed => hopper_schema::ArgKind::optional(T::KIND),
        _ => hopper_schema::ArgKind::Undeclared,
    };
    #[inline]
    fn decode(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
        // Naming the constant is what runs its assertion for this `T`.
        let width = Self::WIRE_SIZE - 1;
        let tag = decoder.read_copy::<u8>()?;
        // The value's bytes are taken either way, so what follows the
        // argument starts at the same offset whether it is present or not.
        let mut value = Decoder::new(decoder.take(width)?);
        match tag {
            1 => {
                let present = T::decode(&mut value)?;
                // A decoder that declares one size reads exactly that many
                // bytes. One that does not would move every later argument.
                value.finish()?;
                Ok(Some(present))
            }
            0 if all_zero(value.rest) => Ok(None),
            _ => Err(ProgramError::InvalidInstructionData),
        }
    }
}

impl<'a, T: hopper_runtime::Pod, const N: usize> DecodeInstructionArg<'a>
    for BoundedSlice<'a, T, N>
{
    const WIRE_SIZE: usize = {
        assert!(
            size_of::<T>() > 0,
            "borrowed elements must have a nonzero wire size"
        );
        assert!(N <= u16::MAX as usize, "bounded slice count must fit u16");
        let size = 2 + N * size_of::<T>();
        assert!(
            size <= u16::MAX as usize,
            "bounded slice wire size must fit manifest u16"
        );
        size
    };
    const ENCODING: hopper_schema::ArgEncoding = hopper_schema::ArgEncoding::BoundedVec {
        max_len: N as u16,
        element_size: size_of::<T>() as u16,
    };
    // What one element is, from the shape its `Pod` impl declares.
    const KIND: hopper_schema::ArgKind = hopper_schema::ArgKind::of_shape(&T::WIRE_SHAPE);

    #[inline]
    fn decode(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
        let (value, rest) = Self::parse_prefix(decoder.remaining())?;
        decoder.rest = rest;
        Ok(value)
    }
}

impl<'a, T, const N: usize> DecodeInstructionArg<'a> for BoundedVec<T, N>
where
    T: hopper_runtime::TailCodec + Copy + Default,
{
    const WIRE_SIZE: usize = {
        let width = match T::FIXED_ENCODED_LEN {
            Some(width) => width,
            None => panic!("instruction vectors require a fixed-width element codec"),
        };
        assert!(
            width == T::MAX_ENCODED_LEN,
            "fixed element width must match its codec bound"
        );
        assert!(N <= u16::MAX as usize, "bounded vector count must fit u16");
        assert!(
            width <= u16::MAX as usize,
            "bounded vector element size must fit u16"
        );
        let size = 2 + N * width;
        assert!(
            size <= u16::MAX as usize,
            "bounded vector wire size must fit manifest u16"
        );
        size
    };
    const ENCODING: hopper_schema::ArgEncoding = hopper_schema::ArgEncoding::BoundedVec {
        max_len: N as u16,
        element_size: T::MAX_ENCODED_LEN as u16,
    };
    // What one element is, from the shape its codec declares.
    const KIND: hopper_schema::ArgKind = hopper_schema::ArgKind::of_shape(&T::ENCODED_SHAPE);
    #[inline]
    fn decode(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
        let (value, consumed) =
            <BoundedVec<T, N> as hopper_runtime::TailCodec>::decode(decoder.remaining())
                .map_err(|_| ProgramError::InvalidInstructionData)?;
        decoder.take(consumed)?;
        Ok(value)
    }
}

/// Writes handler arguments the way [`Decoder`] reads them, into a buffer
/// the caller owns. Nothing is allocated.
pub struct Encoder<'a> {
    out: &'a mut [u8],
    len: usize,
}

impl<'a> Encoder<'a> {
    #[inline(always)]
    pub fn new(out: &'a mut [u8]) -> Self {
        Self { out, len: 0 }
    }

    /// Bytes written so far.
    #[inline(always)]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Whether nothing has been written.
    #[inline(always)]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The bytes written, for as long as the buffer is borrowed.
    #[inline(always)]
    pub fn into_written(self) -> &'a [u8] {
        let Self { out, len } = self;
        // `len` never passes the buffer, so this is always the first arm.
        match out.get(..len) {
            Some(written) => written,
            None => &[],
        }
    }

    /// Append `bytes`. `InvalidInstructionData` when they do not fit.
    #[inline]
    pub fn write(&mut self, bytes: &[u8]) -> Result<(), ProgramError> {
        let end = self
            .len
            .checked_add(bytes.len())
            .ok_or(ProgramError::InvalidInstructionData)?;
        self.out
            .get_mut(self.len..end)
            .ok_or(ProgramError::InvalidInstructionData)?
            .copy_from_slice(bytes);
        self.len = end;
        Ok(())
    }

    /// Append `count` zero bytes.
    #[inline]
    pub fn write_zeros(&mut self, count: usize) -> Result<(), ProgramError> {
        let end = self
            .len
            .checked_add(count)
            .ok_or(ProgramError::InvalidInstructionData)?;
        self.out
            .get_mut(self.len..end)
            .ok_or(ProgramError::InvalidInstructionData)?
            .fill(0);
        self.len = end;
        Ok(())
    }

    /// Append what `fill` writes into the free space and says it wrote.
    #[inline]
    fn write_with(
        &mut self,
        fill: impl FnOnce(&mut [u8]) -> Result<usize, ProgramError>,
    ) -> Result<(), ProgramError> {
        let free = &mut self.out[self.len..];
        let room = free.len();
        let written = fill(free).map_err(|_| ProgramError::InvalidInstructionData)?;
        if written > room {
            return Err(ProgramError::InvalidInstructionData);
        }
        self.len += written;
        Ok(())
    }
}

/// Write one handler argument as [`DecodeInstructionArg`] reads it.
///
/// Every type a handler can take as an argument has both, so an instruction
/// builder takes the handler's own argument types and what it writes is what
/// the dispatcher decodes.
pub trait EncodeInstructionArg {
    /// The number of bytes every value of the type takes, or zero when
    /// values differ in length.
    const FIXED_SIZE: usize = 0;

    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), ProgramError>;
}

impl EncodeInstructionArg for u8 {
    const FIXED_SIZE: usize = 1;
    #[inline(always)]
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), ProgramError> {
        encoder.write(&[*self])
    }
}

impl EncodeInstructionArg for i8 {
    const FIXED_SIZE: usize = 1;
    #[inline(always)]
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), ProgramError> {
        encoder.write(&self.to_le_bytes())
    }
}

macro_rules! impl_encode_le {
    ($($ty:ty),* $(,)?) => {
        $(
            impl EncodeInstructionArg for $ty {
                const FIXED_SIZE: usize = size_of::<$ty>();
                #[inline(always)]
                fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), ProgramError> {
                    encoder.write(&self.to_le_bytes())
                }
            }
        )*
    };
}

impl_encode_le!(u16, u32, u64, u128, i16, i32, i64, i128);

impl EncodeInstructionArg for bool {
    const FIXED_SIZE: usize = 1;
    #[inline(always)]
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), ProgramError> {
        encoder.write(&[*self as u8])
    }
}

macro_rules! impl_encode_wire_int {
    ($($wire:ty => $native:ty),* $(,)?) => {
        $(
            impl EncodeInstructionArg for $wire {
                const FIXED_SIZE: usize = size_of::<$native>();
                #[inline(always)]
                fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), ProgramError> {
                    encoder.write(&self.get().to_le_bytes())
                }
            }
        )*
    };
}

impl_encode_wire_int!(
    WireU16 => u16,
    WireU32 => u32,
    WireU64 => u64,
    WireU128 => u128,
    WireI16 => i16,
    WireI32 => i32,
    WireI64 => i64,
    WireI128 => i128,
);

impl EncodeInstructionArg for WireBool {
    const FIXED_SIZE: usize = 1;
    #[inline(always)]
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), ProgramError> {
        encoder.write(&[self.get() as u8])
    }
}

impl<T> EncodeInstructionArg for TypedAddress<T> {
    const FIXED_SIZE: usize = 32;
    #[inline(always)]
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), ProgramError> {
        encoder.write(self.as_bytes())
    }
}

impl EncodeInstructionArg for UntypedAddress {
    const FIXED_SIZE: usize = 32;
    #[inline(always)]
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), ProgramError> {
        encoder.write(&self.0)
    }
}

impl<E: hopper_runtime::UnitEnum> EncodeInstructionArg for hopper_runtime::EnumByte<E> {
    const FIXED_SIZE: usize = 1;
    #[inline(always)]
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), ProgramError> {
        encoder.write(&[self.raw()])
    }
}

impl EncodeInstructionArg for Address {
    const FIXED_SIZE: usize = 32;
    #[inline(always)]
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), ProgramError> {
        encoder.write(self.as_array())
    }
}

impl<const N: usize> EncodeInstructionArg for [u8; N] {
    const FIXED_SIZE: usize = N;
    #[inline(always)]
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), ProgramError> {
        encoder.write(self)
    }
}

impl<const N: usize> EncodeInstructionArg for &[u8; N] {
    const FIXED_SIZE: usize = N;
    #[inline(always)]
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), ProgramError> {
        encoder.write(*self)
    }
}

/// The rest of the instruction data, with no length before it.
impl EncodeInstructionArg for &[u8] {
    #[inline(always)]
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), ProgramError> {
        encoder.write(self)
    }
}

/// A string as the dispatcher reads it: a two-byte count, then the text.
/// `max` is the bound of the argument it is written for, in bytes. A call
/// `declare_program!` generates passes the bound the called program's
/// manifest gives.
#[inline]
pub fn encode_str(value: &str, max: usize, encoder: &mut Encoder<'_>) -> Result<(), ProgramError> {
    if value.len() > max || value.len() > MAX_STR_ARG_LEN {
        return Err(ProgramError::InvalidInstructionData);
    }
    encoder.write(&(value.len() as u16).to_le_bytes())?;
    encoder.write(value.as_bytes())
}

/// A vector of bytes as the dispatcher reads it: a two-byte count, then the
/// bytes. `max` is the most elements the argument takes.
#[inline]
pub fn encode_bytes(
    elements: &[u8],
    max: usize,
    encoder: &mut Encoder<'_>,
) -> Result<(), ProgramError> {
    if elements.len() > max || elements.len() > u16::MAX as usize {
        return Err(ProgramError::InvalidInstructionData);
    }
    encoder.write(&(elements.len() as u16).to_le_bytes())?;
    encoder.write(elements)
}

/// A vector of wider elements as the dispatcher reads it: a two-byte
/// count, then the elements with nothing between them. `max` is the most
/// elements the argument takes. The elements are any `Pod` type, so a
/// caller passes the slice it already holds.
#[inline]
pub fn encode_elements<T: hopper_runtime::Pod>(
    elements: &[T],
    max: usize,
    encoder: &mut Encoder<'_>,
) -> Result<(), ProgramError> {
    if elements.len() > max || elements.len() > u16::MAX as usize {
        return Err(ProgramError::InvalidInstructionData);
    }
    encoder.write(&(elements.len() as u16).to_le_bytes())?;
    encoder.write(hopper_runtime::bytes_of_slice(elements))
}

/// A count as Borsh writes one: four bytes, little-endian.
#[inline]
fn encode_borsh_count(count: usize, encoder: &mut Encoder<'_>) -> Result<(), ProgramError> {
    let count = u32::try_from(count).map_err(|_| ProgramError::InvalidInstructionData)?;
    encoder.write(&count.to_le_bytes())
}

/// A string as Borsh writes one, which is how a program written with
/// Anchor reads a `String` argument: a four-byte count, then the text.
/// Borsh sets no bound, so the buffer is the only limit.
#[inline]
pub fn encode_borsh_str(value: &str, encoder: &mut Encoder<'_>) -> Result<(), ProgramError> {
    encode_borsh_count(value.len(), encoder)?;
    encoder.write(value.as_bytes())
}

/// A `Vec<u8>` as Borsh writes one: a four-byte count, then the bytes.
#[inline]
pub fn encode_borsh_bytes(bytes: &[u8], encoder: &mut Encoder<'_>) -> Result<(), ProgramError> {
    encode_borsh_count(bytes.len(), encoder)?;
    encoder.write(bytes)
}

/// A vector of fixed-size values as Borsh writes one: a four-byte count,
/// then the elements with nothing between them. A `Pod` type has alignment
/// 1 and no padding, and the wire integers it is built from are stored
/// little-endian. So the bytes of one are the bytes Borsh writes for a
/// struct with the same fields in the same order.
#[inline]
pub fn encode_borsh_elements<T: hopper_runtime::Pod>(
    elements: &[T],
    encoder: &mut Encoder<'_>,
) -> Result<(), ProgramError> {
    encode_borsh_count(elements.len(), encoder)?;
    encoder.write(hopper_runtime::bytes_of_slice(elements))
}

/// An optional fixed-size value as Borsh writes one: a byte that is 0, or
/// a byte that is 1 and then the value. An absent value takes one byte,
/// where a Hopper handler's `Option<T>` keeps the value's width in zeros.
#[inline]
pub fn encode_borsh_option<T: EncodeInstructionArg>(
    value: &Option<T>,
    encoder: &mut Encoder<'_>,
) -> Result<(), ProgramError> {
    match value {
        None => encoder.write(&[0]),
        Some(value) => {
            encoder.write(&[1])?;
            value.encode(encoder)
        }
    }
}

impl EncodeInstructionArg for &str {
    #[inline]
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), ProgramError> {
        encode_str(self, MAX_STR_ARG_LEN, encoder)
    }
}

impl<const N: usize> EncodeInstructionArg for BoundedStr<'_, N> {
    #[inline]
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), ProgramError> {
        encode_str(self.as_str(), N.min(MAX_STR_ARG_LEN), encoder)
    }
}

impl<const N: usize> EncodeInstructionArg for BoundedString<N> {
    #[inline]
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), ProgramError> {
        encoder.write_with(|out| hopper_runtime::TailCodec::encode(self, out))
    }
}

impl<T, const N: usize> EncodeInstructionArg for BoundedVec<T, N>
where
    T: hopper_runtime::TailCodec + Copy + Default,
{
    #[inline]
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), ProgramError> {
        encoder.write_with(|out| hopper_runtime::TailCodec::encode(self, out))
    }
}

impl<T: hopper_runtime::Pod, const N: usize> EncodeInstructionArg for BoundedSlice<'_, T, N> {
    #[inline]
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), ProgramError> {
        if self.len() > N || self.len() > u16::MAX as usize {
            return Err(ProgramError::InvalidInstructionData);
        }
        encoder.write(&(self.len() as u16).to_le_bytes())?;
        encoder.write(hopper_runtime::bytes_of_slice(self.as_slice()))
    }
}

/// One byte that says whether the value is there, then the value's bytes or
/// as many zeros. See the decoder for why the length does not depend on it.
impl<T: EncodeInstructionArg> EncodeInstructionArg for Option<T> {
    const FIXED_SIZE: usize = {
        assert!(
            T::FIXED_SIZE != 0,
            "an optional instruction argument needs a value of one fixed size"
        );
        1 + T::FIXED_SIZE
    };
    #[inline]
    fn encode(&self, encoder: &mut Encoder<'_>) -> Result<(), ProgramError> {
        // Naming the constant is what runs its assertion for this `T`.
        let width = Self::FIXED_SIZE - 1;
        match self {
            None => {
                encoder.write(&[0])?;
                encoder.write_zeros(width)
            }
            Some(value) => {
                encoder.write(&[1])?;
                let before = encoder.len();
                value.encode(encoder)?;
                if encoder.len() - before != width {
                    return Err(ProgramError::InvalidInstructionData);
                }
                Ok(())
            }
        }
    }
}

/// Build one instruction: the context's accounts from its keys, then the
/// discriminator, then whatever `arguments` writes. The functions
/// `#[program]` puts in a program's `ix` module call this.
///
/// `A` and `D` are the room the handler's signature declares. Keys that
/// need more accounts are `NotEnoughAccountKeys`, and arguments that take
/// more bytes are `InvalidInstructionData`.
#[inline]
pub fn build_ix<K: IxKeys, const A: usize, const D: usize>(
    program_id: &Address,
    keys: &K,
    discriminator: &[u8],
    arguments: impl FnOnce(&mut Encoder<'_>) -> Result<(), ProgramError>,
) -> Result<Built<A, D>, ProgramError> {
    let mut built = Built::<A, D>::new(*program_id);
    built.set_keys(keys)?;
    built.set_data_with(|out| {
        let mut encoder = Encoder::new(out);
        encoder.write(discriminator)?;
        arguments(&mut encoder)?;
        Ok(encoder.len())
    })?;
    Ok(built)
}

/// The room for an instruction whose data can be as long as an instruction's
/// data gets: what a builder keeps for an argument type that declares no
/// size and is not one the builder asks the caller about.
pub const MAX_IX_DATA_ROOM: usize = 1232;

/// The most bytes a handler's instruction data takes: its discriminator and
/// each argument's largest encoding. An argument that declares no size makes
/// it [`MAX_IX_DATA_ROOM`].
pub const fn ix_data_room(discriminator: usize, sizes: &[usize]) -> usize {
    let mut total = discriminator;
    let mut i = 0;
    while i < sizes.len() {
        if sizes[i] == 0 {
            return MAX_IX_DATA_ROOM;
        }
        total += sizes[i];
        i += 1;
    }
    total
}

/// [`build_ix`] for a handler whose arguments all have a bound, where the
/// declared room always holds them.
#[inline]
pub fn build_ix_bounded<K: IxKeys, const A: usize, const D: usize>(
    program_id: &Address,
    keys: &K,
    discriminator: &[u8],
    arguments: impl FnOnce(&mut Encoder<'_>) -> Result<(), ProgramError>,
) -> Built<A, D> {
    match build_ix(program_id, keys, discriminator, arguments) {
        Ok(built) => built,
        Err(_) => hopper_runtime::ix::arguments_do_not_fit(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What an encoder writes is what the decoder of the same type reads,
    /// and the decoder leaves nothing behind.
    fn round_trip<'a, T>(value: &T, buffer: &'a mut [u8]) -> (T, usize)
    where
        T: EncodeInstructionArg + DecodeInstructionArg<'a>,
    {
        let mut encoder = Encoder::new(buffer);
        value.encode(&mut encoder).unwrap();
        let written = encoder.len();
        let buffer: &'a [u8] = buffer;
        let mut decoder = Decoder::new(&buffer[..written]);
        let decoded = T::decode(&mut decoder).unwrap();
        decoder.finish().unwrap();
        (decoded, written)
    }

    #[test]
    fn binding_borrows_fixed_wire_arguments_and_observes_decoder_boundaries() {
        type Key = Address;
        let wire = [7; 35];
        let mut decoder = Decoder::new(&wire[1..]);
        let key = BindArg::<Key>(core::marker::PhantomData)
            .read_for_bind::<false>(&mut decoder)
            .unwrap();
        assert_eq!(key.as_arg().as_bytes().as_ptr(), wire[1..].as_ptr());
        let tail = BindArg::<[u8; 2]>(core::marker::PhantomData)
            .read_for_bind::<true>(&mut decoder)
            .unwrap();
        assert_eq!(tail.as_arg().as_ptr(), wire[33..].as_ptr());
        assert_eq!(key.into_arg(), Address::new([7; 32]));
        assert_eq!(tail.into_arg(), [7; 2]);
        for len in [31, 33] {
            assert!(BindArg::<Address>(core::marker::PhantomData)
                .read_for_bind::<true>(&mut Decoder::new(&wire[..len]))
                .is_err());
        }
        // A type with value restrictions still uses its own decoder.
        assert!(BindArg::<bool>(core::marker::PhantomData)
            .read_for_bind::<true>(&mut Decoder::new(&[2]))
            .is_err());
    }

    /// A call `declare_program!` generates writes a string and a vector
    /// from a plain `&str` and a slice. The handler's own argument types
    /// read them back.
    #[test]
    fn what_a_call_writes_is_what_the_handlers_types_read() {
        let mut buffer = [0xff_u8; 64];
        let mut encoder = Encoder::new(&mut buffer);
        encode_str("north", 12, &mut encoder).unwrap();
        encode_bytes(&[1, 2, 3], 4, &mut encoder).unwrap();
        encode_elements(&[WireU64::new(7), WireU64::new(9)], 3, &mut encoder).unwrap();
        // Byte arrays of the element's size are the same bytes.
        encode_elements(&[7u64.to_le_bytes()], 3, &mut encoder).unwrap();
        let written = encoder.into_written();
        assert_eq!(written.len(), 7 + 5 + 18 + 10);

        let mut decoder = Decoder::new(written);
        let name = <BoundedStr<'_, 12> as DecodeInstructionArg>::decode(&mut decoder).unwrap();
        assert_eq!(name.as_str(), "north");
        let bytes =
            <BoundedSlice<'_, u8, 4> as DecodeInstructionArg>::decode(&mut decoder).unwrap();
        assert_eq!(bytes.as_slice(), [1, 2, 3]);
        let marks =
            <BoundedSlice<'_, WireU64, 3> as DecodeInstructionArg>::decode(&mut decoder).unwrap();
        assert_eq!(marks.as_slice().len(), 2);
        assert_eq!(marks.as_slice()[0].get(), 7);
        assert_eq!(marks.as_slice()[1].get(), 9);
        let again =
            <BoundedSlice<'_, WireU64, 3> as DecodeInstructionArg>::decode(&mut decoder).unwrap();
        assert_eq!(again.as_slice()[0].get(), 7);
        decoder.finish().unwrap();

        // Past its bound, each is refused and writes nothing.
        let mut buffer = [0u8; 64];
        let mut encoder = Encoder::new(&mut buffer);
        let refused = Err(ProgramError::InvalidInstructionData);
        assert_eq!(encode_str("thirteen byte", 12, &mut encoder), refused);
        assert_eq!(encode_bytes(&[0; 5], 4, &mut encoder), refused);
        assert_eq!(
            encode_elements(&[WireU64::new(0); 4], 3, &mut encoder),
            refused
        );
        assert!(encoder.is_empty());
        assert!(encoder.into_written().is_empty());

        // At the bound, each fits. A buffer too short for the bytes is
        // refused too.
        let mut buffer = [0u8; 14];
        let mut encoder = Encoder::new(&mut buffer);
        encode_str("twelve bytes", 12, &mut encoder).unwrap();
        assert_eq!(encode_bytes(&[], 4, &mut encoder), refused);
        assert_eq!(encoder.into_written().len(), 14);
    }

    #[test]
    fn every_argument_type_reads_back_what_its_encoder_wrote() {
        let mut b = [0u8; 96];
        assert_eq!(round_trip(&7u8, &mut b), (7, 1));
        assert_eq!(round_trip(&-7i8, &mut b), (-7, 1));
        assert_eq!(round_trip(&0xBEEFu16, &mut b), (0xBEEF, 2));
        assert_eq!(round_trip(&-5i32, &mut b), (-5, 4));
        assert_eq!(round_trip(&u64::MAX, &mut b), (u64::MAX, 8));
        assert_eq!(round_trip(&(u128::MAX - 1), &mut b), (u128::MAX - 1, 16));
        assert_eq!(round_trip(&true, &mut b), (true, 1));
        assert_eq!(round_trip(&WireU64::new(9), &mut b).0.get(), 9);
        assert!(round_trip(&WireBool::new(true), &mut b).0.get());
        assert_eq!(
            round_trip(&Address::new([3; 32]), &mut b),
            (Address::new([3; 32]), 32)
        );
        assert_eq!(round_trip(&[1u8, 2, 3], &mut b), ([1, 2, 3], 3));
        assert_eq!(round_trip(&&[4u8, 5], &mut b), (&[4, 5], 2));
        assert_eq!(round_trip(&"gm", &mut b), ("gm", 4));
        assert_eq!(round_trip(&&[9u8, 8, 7][..], &mut b), (&[9, 8, 7][..], 3));

        let name = BoundedStr::<8>::new("hopper").unwrap();
        let (back, written) = round_trip(&name, &mut b);
        assert_eq!((back.as_str(), written), ("hopper", 8));

        let owned = BoundedString::<8>::from_str("ops").unwrap();
        let (back, written) = round_trip(&owned, &mut b);
        assert_eq!((back.as_str().unwrap(), written), ("ops", 5));

        let list = BoundedVec::<u16, 4>::from_slice(&[7, 11]).unwrap();
        let (back, written) = round_trip(&list, &mut b);
        assert_eq!((back.as_slice(), written), (&[7u16, 11][..], 6));
    }

    /// An optional argument takes the same bytes present or absent, so the
    /// arguments after it never move.
    #[test]
    fn an_optional_argument_is_one_size_either_way() {
        assert_eq!(<Option<u64> as DecodeInstructionArg>::WIRE_SIZE, 9);
        assert_eq!(<Option<u64> as EncodeInstructionArg>::FIXED_SIZE, 9);
        assert_eq!(fixed_arg_len::<Option<u64>>(), Some(9));
        assert_eq!(fixed_arg_len::<Option<Address>>(), Some(33));
        assert_eq!(fixed_arg_len::<Option<&[u8; 4]>>(), Some(5));
        assert_eq!(
            exact_args_len(&[fixed_arg_len::<Option<u16>>(), fixed_arg_len::<u8>()]),
            Some(4)
        );

        let mut b = [0xFFu8; 16];
        assert_eq!(round_trip(&Some(5u64), &mut b), (Some(5), 9));
        assert_eq!(b[..9], [1, 5, 0, 0, 0, 0, 0, 0, 0]);
        let mut b = [0xFFu8; 16];
        assert_eq!(round_trip(&None::<u64>, &mut b), (None, 9));
        assert_eq!(b[..9], [0; 9]);

        // Whatever follows it is read from the same place.
        let mut data = [0u8; 10];
        data[9] = 77;
        let mut decoder = Decoder::new(&data);
        assert_eq!(Option::<u64>::decode(&mut decoder).unwrap(), None);
        assert_eq!(u8::decode(&mut decoder).unwrap(), 77);
        data[0] = 1;
        data[1] = 4;
        let mut decoder = Decoder::new(&data);
        assert_eq!(Option::<u64>::decode(&mut decoder).unwrap(), Some(4));
        assert_eq!(u8::decode(&mut decoder).unwrap(), 77);
    }

    /// Absent has one spelling. A tag other than 0 or 1, bytes left set
    /// under an absent value and a short buffer are all refused.
    #[test]
    fn an_optional_argument_has_one_encoding_per_value() {
        let refused = Some(ProgramError::InvalidInstructionData);
        let decode = |data: &[u8]| {
            let mut decoder = Decoder::new(data);
            Option::<u16>::decode(&mut decoder)
        };
        assert_eq!(decode(&[0, 0, 0]), Ok(None));
        assert_eq!(decode(&[1, 2, 0]), Ok(Some(2)));
        assert_eq!(decode(&[2, 0, 0]).err(), refused);
        assert_eq!(decode(&[0xFF, 0, 0]).err(), refused);
        assert_eq!(decode(&[0, 1, 0]).err(), refused);
        assert_eq!(decode(&[0, 0, 1]).err(), refused);
        assert_eq!(decode(&[0, 0]).err(), refused);
        assert_eq!(decode(&[1, 0]).err(), refused);
        assert_eq!(decode(&[]).err(), refused);

        // A present value is still checked as its own type.
        let mut decoder = Decoder::new(&[1, 2]);
        assert_eq!(Option::<bool>::decode(&mut decoder).err(), refused);
    }

    /// A string argument is a view of the instruction data: no copy, and
    /// the next argument starts where the string ends.
    #[test]
    fn a_string_argument_borrows_from_the_instruction_data() {
        let mut data = [0u8; 12];
        data[..2].copy_from_slice(&5u16.to_le_bytes());
        data[2..7].copy_from_slice(b"hello");
        data[7..11].copy_from_slice(&9u32.to_le_bytes());
        data[11] = 1;

        let mut decoder = Decoder::new(&data);
        let text = <&str>::decode(&mut decoder).unwrap();
        assert_eq!(text, "hello");
        assert_eq!(text.as_ptr(), data[2..].as_ptr());
        assert_eq!(u32::decode(&mut decoder).unwrap(), 9);
        assert!(bool::decode(&mut decoder).unwrap());
        decoder.finish().unwrap();

        let mut decoder = Decoder::new(&data);
        let bounded = BoundedStr::<5>::decode(&mut decoder).unwrap();
        assert_eq!(bounded.as_str(), "hello");
        assert_eq!(decoder.offset(), 7);

        let refused = Some(ProgramError::InvalidInstructionData);
        let mut decoder = Decoder::new(&data);
        assert_eq!(BoundedStr::<4>::decode(&mut decoder).err(), refused);
        let mut decoder = Decoder::new(&data[..6]);
        assert_eq!(<&str>::decode(&mut decoder).err(), refused);
        let bad = [2u8, 0, 0xC3, 0x28];
        let mut decoder = Decoder::new(&bad);
        assert_eq!(<&str>::decode(&mut decoder).err(), refused);

        // The manifest publishes it as a string with the format's own bound.
        assert_eq!(
            <&str as DecodeInstructionArg>::ENCODING,
            hopper_schema::ArgEncoding::BoundedString {
                max_len: MAX_STR_ARG_LEN as u16
            }
        );
        assert_eq!(
            <BoundedStr<'_, 12> as DecodeInstructionArg>::ENCODING,
            hopper_schema::ArgEncoding::BoundedString { max_len: 12 }
        );
        assert_eq!(<BoundedStr<'_, 12> as DecodeInstructionArg>::WIRE_SIZE, 14);
    }

    struct Two {
        payer: Address,
        vault: Address,
    }

    impl IxKeys for Two {
        const COUNT: usize = 2;
        fn metas(&self, _program_id: &Address, out: &mut [hopper_runtime::ix::Meta]) {
            out[0] = hopper_runtime::ix::Meta::new(self.payer, true, true);
            out[1] = hopper_runtime::ix::Meta::writable(self.vault);
        }
    }

    /// The bytes a builder writes are the bytes the dispatcher decodes:
    /// the discriminator, then each argument in the handler's order.
    #[test]
    fn a_built_instruction_decodes_as_the_arguments_it_was_built_from() {
        let program = Address::new([9; 32]);
        let keys = Two {
            payer: Address::new([1; 32]),
            vault: Address::new([2; 32]),
        };
        let built: Built<3, 32> = build_ix_bounded(&program, &keys, &[4, 2], |encoder| {
            500u64.encode(encoder)?;
            Some(7u16).encode(encoder)?;
            "gm".encode(encoder)
        });

        assert_eq!(built.program_id(), &program);
        assert_eq!(built.accounts().len(), 2);
        assert!(built.accounts()[0].is_signer && built.accounts()[0].is_writable);
        assert!(!built.accounts()[1].is_signer && built.accounts()[1].is_writable);
        assert_eq!(&built.data()[..2], &[4, 2]);

        let mut decoder = Decoder::new(&built.data()[2..]);
        assert_eq!(u64::decode(&mut decoder).unwrap(), 500);
        assert_eq!(Option::<u16>::decode(&mut decoder).unwrap(), Some(7));
        assert_eq!(<&str>::decode(&mut decoder).unwrap(), "gm");
        decoder.finish().unwrap();
    }

    /// Arguments with no bound are built into the room the caller names,
    /// and refused when they do not fit it.
    #[test]
    fn arguments_that_do_not_fit_are_refused() {
        let program = Address::new([9; 32]);
        let keys = Two {
            payer: Address::new([1; 32]),
            vault: Address::new([2; 32]),
        };
        let fits: Result<Built<2, 6>, _> = build_ix(&program, &keys, &[1], |encoder| {
            (&b"hello"[..]).encode(encoder)
        });
        assert_eq!(fits.unwrap().data(), &[1, b'h', b'e', b'l', b'l', b'o']);

        let short: Result<Built<2, 5>, _> = build_ix(&program, &keys, &[1], |encoder| {
            (&b"hello"[..]).encode(encoder)
        });
        assert_eq!(short.err(), Some(ProgramError::InvalidInstructionData));

        let no_room: Result<Built<1, 8>, _> = build_ix(&program, &keys, &[1], |_| Ok(()));
        assert_eq!(no_room.err(), Some(ProgramError::NotEnoughAccountKeys));
    }

    /// A context is handed references to every value its handler takes and
    /// copies out the leading ones it declared. The rest need not be `Copy`.
    #[test]
    fn a_context_takes_the_leading_arguments_it_declared() {
        struct NotCopy(u8);
        let (bump, rent, extra) = (254u8, 1_000u64, NotCopy(7));

        let (): () = ArgPrefix::prefix((&bump, &rent, &extra));
        let (first,): (u8,) = ArgPrefix::prefix((&bump, &rent, &extra));
        let (b, r): (u8, u64) = ArgPrefix::prefix((&bump, &rent, &extra));
        assert_eq!((first, b, r), (254, 254, 1_000));
        let (only,): (u8,) = ArgPrefix::prefix((&bump,));
        assert_eq!(only, 254);
        let (): () = ArgPrefix::prefix(());
        assert_eq!(extra.0, 7);

        // Twelve values is the longest list, with any prefix of it.
        let v = 3u8;
        let (a, b): (u8, u8) = ArgPrefix::prefix((&v, &v, &v, &v, &v, &v, &v, &v, &v, &v, &v, &v));
        assert_eq!((a, b), (3, 3));
    }

    #[test]
    fn decodes_scalars_in_order() {
        let mut data = [0u8; 10];
        data[..2].copy_from_slice(&7u16.to_le_bytes());
        data[2..10].copy_from_slice(&42u64.to_le_bytes());

        let mut decoder = Decoder::new(&data);
        assert_eq!(u16::decode(&mut decoder).unwrap(), 7);
        assert_eq!(u64::decode(&mut decoder).unwrap(), 42);
        assert!(decoder.finish().is_ok());
    }

    #[test]
    fn remainder_slice_consumes_tail() {
        let data = [1u8, 2, 3, 4];
        let mut decoder = Decoder::new(&data);
        let head = u8::decode(&mut decoder).unwrap();
        let tail = <&[u8]>::decode(&mut decoder).unwrap();

        assert_eq!(head, 1);
        assert_eq!(tail, &[2, 3, 4]);
        assert!(decoder.finish().is_ok());
    }

    #[test]
    fn typed_address_decodes() {
        let data = [9u8; 32];
        let mut decoder = Decoder::new(&data);
        let address = TypedAddress::<()>::decode(&mut decoder).unwrap();

        assert_eq!(address.as_bytes(), &[9u8; 32]);
        assert!(decoder.finish().is_ok());
    }

    /// A list of fixed-size arguments has one exact length, which the
    /// dispatcher tests once. One argument without a fixed size and the
    /// list has none.
    #[test]
    fn a_fixed_argument_list_has_one_exact_length() {
        assert_eq!(exact_args_len(&[]), Some(0));
        assert_eq!(fixed_arg_len::<u8>(), Some(1));
        assert_eq!(fixed_arg_len::<bool>(), Some(1));
        assert_eq!(fixed_arg_len::<u64>(), Some(8));
        assert_eq!(fixed_arg_len::<WireU64>(), Some(8));
        assert_eq!(fixed_arg_len::<Address>(), Some(32));
        assert_eq!(fixed_arg_len::<[u8; 12]>(), Some(12));
        assert_eq!(fixed_arg_len::<&[u8; 12]>(), Some(12));
        assert_eq!(
            exact_args_len(&[
                fixed_arg_len::<u8>(),
                fixed_arg_len::<Address>(),
                fixed_arg_len::<u64>(),
            ]),
            Some(41)
        );

        // A trailing byte slice, a bounded string and an empty array say
        // nothing about the length, so the decoder's own tests decide.
        assert_eq!(fixed_arg_len::<&[u8]>(), None);
        assert_eq!(fixed_arg_len::<BoundedString<8>>(), None);
        assert_eq!(fixed_arg_len::<[u8; 0]>(), None);
        assert_eq!(
            exact_args_len(&[fixed_arg_len::<u64>(), fixed_arg_len::<&[u8]>()]),
            None
        );
        // The byte slice publishes what it is: everything that is left.
        assert_eq!(
            <&[u8] as DecodeInstructionArg>::ENCODING,
            hopper_schema::ArgEncoding::Rest
        );
        assert_eq!(<&[u8] as DecodeInstructionArg>::WIRE_SIZE, 0);
        assert_eq!(
            <&[u8; 12] as DecodeInstructionArg>::ENCODING,
            hopper_schema::ArgEncoding::Fixed
        );

        // What the one test compares with is what the decoder consumes.
        let data = [7u8; 41];
        let mut decoder = Decoder::new(&data);
        let _ = u8::decode(&mut decoder).unwrap();
        let _ = Address::decode(&mut decoder).unwrap();
        let _ = u64::decode(&mut decoder).unwrap();
        assert!(decoder.finish().is_ok());
    }

    #[test]
    fn finish_rejects_trailing_bytes() {
        let data = [1u8, 2, 3];
        let mut decoder = Decoder::new(&data);
        assert_eq!(u8::decode(&mut decoder).unwrap(), 1);
        assert_eq!(decoder.finish(), Err(ProgramError::InvalidInstructionData));
    }

    #[test]
    fn decodes_bounded_string_arg_then_scalar() {
        let label = BoundedString::<16>::from_str("ops").unwrap();
        let mut data = [0u8; <BoundedString<16> as hopper_runtime::TailCodec>::MAX_ENCODED_LEN + 8];
        let written =
            <BoundedString<16> as hopper_runtime::TailCodec>::encode(&label, &mut data).unwrap();
        data[written..written + 8].copy_from_slice(&9u64.to_le_bytes());

        let mut decoder = Decoder::new(&data[..written + 8]);
        let decoded = <BoundedString<16> as DecodeInstructionArg>::decode(&mut decoder).unwrap();
        let count = <u64 as DecodeInstructionArg>::decode(&mut decoder).unwrap();

        assert_eq!(decoded.as_str().unwrap(), "ops");
        assert_eq!(count, 9);
        assert!(decoder.finish().is_ok());
    }

    #[test]
    fn decodes_bounded_vec_arg_then_tail_slice() {
        let vec = BoundedVec::<u16, 4>::from_slice(&[7, 11]).unwrap();
        let mut data =
            [0u8; <BoundedVec<u16, 4> as hopper_runtime::TailCodec>::MAX_ENCODED_LEN + 2];
        let written =
            <BoundedVec<u16, 4> as hopper_runtime::TailCodec>::encode(&vec, &mut data).unwrap();
        data[written..written + 2].copy_from_slice(&[1, 2]);

        let mut decoder = Decoder::new(&data[..written + 2]);
        let decoded = <BoundedVec<u16, 4> as DecodeInstructionArg>::decode(&mut decoder).unwrap();
        let tail = <&[u8]>::decode(&mut decoder).unwrap();

        assert_eq!(decoded.as_slice(), &[7, 11]);
        assert_eq!(tail, &[1, 2]);
        assert!(decoder.finish().is_ok());
    }
}
