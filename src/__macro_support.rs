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
use hopper_runtime::{Address, BoundedSlice, BoundedString, BoundedVec, ProgramError};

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

/// Decode a single authored handler argument from instruction bytes.
pub trait DecodeInstructionArg<'a>: Sized {
    /// Maximum wire footprint when supplied by a decoder.
    /// Zero means the decoder has not declared a fixed size.
    const WIRE_SIZE: usize = 0;

    /// Wire encoding, independent of the handler's type spelling or aliases.
    const ENCODING: hopper_schema::ArgEncoding = hopper_schema::ArgEncoding::Fixed;

    fn decode(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError>;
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
    #[inline(always)]
    fn decode(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
        decoder.read_copy::<Self>()
    }
}

impl<'a> DecodeInstructionArg<'a> for i8 {
    const WIRE_SIZE: usize = 1;
    #[inline(always)]
    fn decode(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
        decoder.read_copy::<Self>()
    }
}

macro_rules! impl_decode_le {
    ($($ty:ty),* $(,)?) => {
        $(
            impl<'a> DecodeInstructionArg<'a> for $ty {
                const WIRE_SIZE: usize = size_of::<$ty>();
                #[inline(always)]
                fn decode(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
                    let bytes = decoder.read_array::<{ core::mem::size_of::<$ty>() }>()?;
                    Ok(<$ty>::from_le_bytes(bytes))
                }
            }
        )*
    };
}

impl_decode_le!(u16, u32, u64, u128, i16, i32, i64, i128);

impl<'a> DecodeInstructionArg<'a> for bool {
    const WIRE_SIZE: usize = 1;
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
    #[inline(always)]
    fn decode(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
        Ok(WireBool::new(bool::decode(decoder)?))
    }
}

impl<'a, T> DecodeInstructionArg<'a> for TypedAddress<T> {
    const WIRE_SIZE: usize = 32;
    #[inline(always)]
    fn decode(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
        Ok(Self::new(decoder.read_array::<32>()?))
    }
}

impl<'a> DecodeInstructionArg<'a> for UntypedAddress {
    const WIRE_SIZE: usize = 32;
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

impl<'a> DecodeInstructionArg<'a> for &'a [u8] {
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
    #[inline]
    fn decode(decoder: &mut Decoder<'a>) -> Result<Self, ProgramError> {
        let (value, consumed) =
            <BoundedVec<T, N> as hopper_runtime::TailCodec>::decode(decoder.remaining())
                .map_err(|_| ProgramError::InvalidInstructionData)?;
        decoder.take(consumed)?;
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
