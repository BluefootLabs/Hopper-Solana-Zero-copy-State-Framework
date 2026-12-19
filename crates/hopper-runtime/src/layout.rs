//! Layout contracts as runtime truth.
//!
//! `LayoutContract` is the central trait for Hopper's state-first architecture.
//! It ties together discriminator, version, and layout fingerprint into a single
//! compile-time contract that the runtime can validate before granting typed access.
//!
//! Layouts are not just metadata or serialization hints. They are runtime
//! contracts that gate account access, enforce compatibility, and enable schema
//! evolution.

use crate::error::ProgramError;
use crate::field_map::{FieldInfo, FieldMap};
use crate::ProgramResult;

mod origin;
pub(crate) use origin::verify_origin_seeds;
#[doc(hidden)]
pub use origin::{managed_first, origin_word, verify_origin};

/// Values that can populate a layout through an existing mutable borrow.
///
/// Generated `<State>Fields` types implement this trait. Application crates may
/// also implement it for their own inputs, including fallible validation before
/// writing. This trait grants no account access: ownership, layout, write policy,
/// and borrow checks belong to the caller acquiring the mutable layout.
///
/// An error does not undo writes already made by an implementation. Propagate
/// errors to the instruction boundary to obtain transaction rollback on Solana.
pub trait AccountFields {
    type Layout;

    fn write(self, layout: &mut Self::Layout) -> ProgramResult;
}

/// A layout whose `#[bump]`-marked field stores its PDA bump.
///
/// Implemented by `#[hopper::state]` for every layout that marks a field
/// with `#[bump]`. `#[derive(Accounts)]`'s `init` helper writes the bump it
/// just signed the creation with into this byte, and `bump = stored` then
/// verifies the PDA with one hash. The byte is the canonical bump when the
/// `init` field says bare `bump`, which searches for it. With
/// `bump = <expr>` it is whatever off-curve bump the caller supplied, so
/// one set of seeds can have accounts at more than one address; a record
/// that must exist once per set of seeds creates with bare `bump`.
pub trait StoredBump {
    /// Account-absolute offset of the bump byte.
    const BUMP_ABS_OFFSET: usize;
}

/// Selector for [`StoredBump`] in generated code: `(&BumpProbe::<T>(..))
/// .write_stored_bump_into(..)` resolves to the writing impl when `T:
/// StoredBump` and to the no-op otherwise, with no trait bound on `T`.
#[doc(hidden)]
pub struct BumpProbe<T>(pub core::marker::PhantomData<T>);

#[doc(hidden)]
pub trait WriteStoredBump {
    /// Write `bump` into the layout's bump byte of `data`.
    fn write_stored_bump_into(&self, data: &mut [u8], bump: u8) -> ProgramResult;
}

impl<T: StoredBump> WriteStoredBump for BumpProbe<T> {
    #[inline(always)]
    fn write_stored_bump_into(&self, data: &mut [u8], bump: u8) -> ProgramResult {
        match data.get_mut(T::BUMP_ABS_OFFSET) {
            Some(slot) => {
                *slot = bump;
                Ok(())
            }
            None => Err(ProgramError::AccountDataTooSmall),
        }
    }
}

#[doc(hidden)]
pub trait NoStoredBump {
    #[inline(always)]
    fn write_stored_bump_into(&self, _data: &mut [u8], _bump: u8) -> ProgramResult {
        Ok(())
    }
}

impl<T> NoStoredBump for &BumpProbe<T> {}

// Whether the layout keeps a `#[bump]` byte, and where, as constants: these
// inherent ones when `T: StoredBump`, and the trait's otherwise, whose
// offset is past any account.
impl<T: StoredBump> BumpProbe<T> {
    pub const STORES_BUMP: bool = true;
    pub const BUMP_OFFSET: usize = T::BUMP_ABS_OFFSET;
}

#[doc(hidden)]
pub trait StoresNoBump {
    const STORES_BUMP: bool = false;
    const BUMP_OFFSET: usize = usize::MAX;
}

impl<T> StoresNoBump for BumpProbe<T> {}

/// The discriminator of every layout that declares its seeds.
///
/// A seeded account is trusted for what it stores, so nothing else this
/// program owns may be able to pass for one. Headered layouts cannot: the
/// 8-byte fingerprint after the discriminator differs. A compact account is
/// one discriminator byte followed by whatever its handlers wrote, and could
/// spell out a header. So seeded layouts all take this one discriminator,
/// told apart by their fingerprints, and no compact layout may use it: the
/// state macro refuses it at compile time, and the compact initializers and
/// loaders refuse it at run time.
///
/// Tooling that pairs account types by discriminator pairs the ones that
/// carry this byte by name and fingerprint.
pub const SEEDED_DISC: u8 = 0x5D;

/// Whether [`SEEDED_DISC`] is reserved in this build. True unless the
/// `legacy-disc-5d` feature is on.
///
/// A program that deployed a compact or `hopper_layout!` account with
/// discriminator `0x5D` before the byte was reserved cannot give those
/// accounts another one. The feature lets it keep building: the compact
/// paths accept the byte again, and layouts that declare seeds, which rest
/// on the reservation, are refused at compile time.
pub const SEEDED_DISC_RESERVED: bool = cfg!(not(feature = "legacy-disc-5d"));

/// One seed of a layout that declares the seeds its address derives from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeedPart {
    /// The same bytes for every account of the layout.
    Fixed(&'static [u8]),
    /// A value each account stores in its seed block, at this
    /// account-absolute offset and length.
    Stored { offset: usize, len: usize },
    /// The final u64, encoded with a creation-time u64 before the fixed seed block.
    Paired,
}

/// Two immutable words before a seeded layout's fixed block. The first
/// always signs the PDA as eight little-endian bytes. The second is data,
/// never a signer seed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeedPair {
    /// Final PDA seed.
    pub seed: u64,
    /// Immutable value supplied at creation.
    pub value: u64,
}

impl SeedPair {
    /// Size of the short encoding.
    pub const SHORT: usize = 6;
    /// Size of the full encoding.
    pub const WIDE: usize = 16;

    /// Bytes to reserve at creation.
    #[inline(always)]
    pub const fn len_bytes(self) -> usize {
        if self.seed <= u16::MAX as u64 && self.value <= u32::MAX as u64 {
            Self::SHORT
        } else {
            Self::WIDE
        }
    }

    /// Decode the suffix of an already authenticated account.
    #[inline(always)]
    pub fn decode(bytes: &[u8]) -> Result<Self, ProgramError> {
        match *bytes {
            [a, b, c, d, e, f] => Ok(Self {
                seed: u16::from_le_bytes([a, b]) as u64,
                value: u32::from_le_bytes([c, d, e, f]) as u64,
            }),
            [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p] => Ok(Self {
                seed: u64::from_le_bytes([a, b, c, d, e, f, g, h]),
                value: u64::from_le_bytes([i, j, k, l, m, n, o, p]),
            }),
            _ => Err(ProgramError::AccountDataTooSmall),
        }
    }

    /// Write the unique smallest representation. Neither word can truncate.
    #[inline(always)]
    pub fn encode(self, bytes: &mut [u8]) -> ProgramResult {
        if bytes.len() != self.len_bytes() {
            return ProgramError::err_data_too_small();
        }
        if bytes.len() == Self::SHORT {
            bytes[..2].copy_from_slice(&self.seed.to_le_bytes()[..2]);
            bytes[2..].copy_from_slice(&self.value.to_le_bytes()[..4]);
        } else {
            bytes[..8].copy_from_slice(&self.seed.to_le_bytes());
            bytes[8..].copy_from_slice(&self.value.to_le_bytes());
        }
        Ok(())
    }
}

/// Verify the header before decoding the immutable pair from account data.
/// As with a layout header, ownership must be checked by the caller.
#[inline(always)]
pub fn read_seed_pair<T: LayoutContract>(data: &[u8]) -> Result<SeedPair, ProgramError> {
    T::validate_header(data)?;
    decode_seed_pair::<T>(data)
}

// The caller has checked either the creation tag or the revision header.
#[inline(always)]
pub(crate) fn decode_seed_pair<T: LayoutContract>(data: &[u8]) -> Result<SeedPair, ProgramError> {
    if !T::PAIRED {
        return Err(ProgramError::InvalidSeeds);
    }
    if !matches!(data.last(), Some(1..=255)) {
        return Err(ProgramError::InvalidSeeds);
    }
    let start = T::SEED_BLOCK.0.saturating_sub(SeedPair::SHORT);
    let end = data.len().saturating_sub(T::SEED_BLOCK.1);
    SeedPair::decode(
        data.get(start..end)
            .ok_or(ProgramError::AccountDataTooSmall)?,
    )
}

#[inline(always)]
fn compare_pair<T: LayoutContract>(
    account: &crate::account::AccountView<'_>,
    given: &[u8],
) -> ProgramResult {
    let data = account.try_borrow()?;
    if read_seed_pair::<T>(&data)?.seed.to_le_bytes() == given {
        Ok(())
    } else {
        Err(ProgramError::InvalidSeeds)
    }
}

// Bind the length to the entire fingerprint. A zero extension, a cut or
// a different layout must never change the interpretation of a live pair.
#[inline(always)]
fn tag9_identity<T: LayoutContract>(len: usize) -> Result<[u8; 8], ProgramError> {
    if !T::PAIRED || len == T::SIZE {
        return Ok(T::LAYOUT_ID);
    }
    if len.wrapping_sub(T::SIZE) != SeedPair::WIDE - SeedPair::SHORT {
        return Err(ProgramError::AccountDataTooSmall);
    }
    Ok(T::WIDE_PAIR_ID)
}

/// Domain separation for the full-width form. A leading header stores
/// the full ID. A headerless layout stores its six-bit tag.
pub const fn wide_pair_id(short: [u8; 8]) -> [u8; 8] {
    layout_id_with_seeds(short, &[SeedPart::Fixed(b"hopper:seed-pair:64x64")])
}

#[cfg(kani)]
#[kani::proof]
fn seed_pair_preserves_both_words() {
    let pair = SeedPair {
        seed: kani::any(),
        value: kani::any(),
    };
    let mut buf = [0; SeedPair::WIDE];
    let encoded = &mut buf[..pair.len_bytes()];
    assert!(pair.encode(encoded).is_ok());
    assert!(SeedPair::decode(encoded) == Ok(pair));
}

/// A layout that declares the seeds its address derives from and stores the
/// variable ones.
///
/// Implemented by `#[hopper::state(seeds = [..])]`. `init` signs the
/// creation with the seeds and writes the variable ones and the bump into
/// the account, so an account that passes this program's owner and layout
/// checks was created at the address its stored seeds derive. `seeds::stored`
/// on a later instruction compares the seeds it is given with the stored
/// ones and runs no hash.
///
/// The stored seeds are not fields of the layout. They sit in a block after
/// it, [`Seeds`](Self::Seeds), which the typed loads and the held account
/// types never hand out mutably: `&mut T` covers the layout's own fields and
/// stops where the block starts. Assigning, copying or swapping a `T` cannot
/// reach them. A handler reads them through `seeds()` on the account.
///
/// What the comparison rests on:
///
/// - Only `#[derive(Accounts)]`'s `init` with `seeds::stored` gives an
///   account this layout's header. The framework's other ways to stamp a
///   header refuse the layout ([`init_header`], `zero`, a migration from a
///   layout with other seeds, the append migration), and the layout has no
///   public `write_init_header`. The `stored_seeds` form of `hopper_init!`
///   and the hidden header writer it calls are that `init`'s internals:
///   called by hand they check neither the seeds nor the bump.
/// - The bump `init` stores is the canonical one, so one set of seeds has
///   one address, unless the layout says `any_bump`
///   ([`CANONICAL_BUMP`](Self::CANONICAL_BUMP)).
/// - No compact account can carry this layout's header, because none can
///   carry [`SEEDED_DISC`].
/// - The stored bump is never zero, and every read of the seeds refuses a
///   zero. The bump is the last byte of the fixed part of the account, so
///   anything that cuts the account short and lets it grow back, or zeroes
///   it from some offset to the end, takes the bump before it takes a seed.
///   A block that has been wiped fails closed; it cannot be read as seeds
///   of zeros. `init` refuses to create at bump 0, which costs nothing: a
///   canonical bump of 0 needs the 255 bumps above it to fail first.
/// - A handler that writes account bytes itself can write anything, here
///   as in any account: through a raw mutable borrow of the data, or
///   through a `hopper_layout!` type, whose typed view starts at byte 0
///   and includes its own header.
/// - What a shrink cuts off is zeroed when it is cut (`resize` and
///   `resize_raw` both), so the bump cannot be cut away and brought back
///   around seeds that were cleared in between.
///
/// # Safety
///
/// The framework reads the seed block of a validated account without a
/// second bounds check. An implementation promises that:
///
/// - [`Seeds`](Self::Seeds) has alignment 1 and at least one byte, and its
///   last byte is the bump.
/// - `SEEDS_OFFSET + size_of::<Seeds>()` is at most the layout's
///   [`LayoutContract::SIZE`], and the block does not overlap the bytes the
///   layout's typed projection covers.
/// - A [`SeedPart::Paired`] is the final derivation seed. Both words sit
///   before the fixed seed block, whose bump is the last account byte.
///   Offsets describe the short form. The wide block starts ten bytes later.
/// - Every [`SeedPart::Stored`] in [`PARTS`](Self::PARTS) lies inside the
///   block and before its last byte.
/// - The layout's [`LayoutContract::DISC`] is [`SEEDED_DISC`]. The
///   `seeds::stored` comparison and the creation that stores the seeds
///   check this, and [`SEEDED_DISC_RESERVED`], at compile time.
///
/// `#[hopper::state(seeds = [..])]` is the implementation to use.
pub unsafe trait StoredSeeds {
    /// The fixed seed block and bump. A paired final seed precedes it and
    /// is read separately with `seed_pair()`.
    type Seeds: crate::Pod;

    /// The seeds, in derivation order, without the bump.
    const PARTS: &'static [SeedPart];

    /// Account-absolute offset of the seed block.
    const SEEDS_OFFSET: usize;

    /// Whether every account of the layout stores the canonical bump, so
    /// that one set of seeds has exactly one account. True unless the layout
    /// says `any_bump`, which lets creation take whichever valid bump it is
    /// given.
    const CANONICAL_BUMP: bool;
}

/// Whether `T`'s stored seeds can be trusted in this build: `T` declares
/// none, or it carries [`SEEDED_DISC`] and the build reserves that byte.
/// Checked at compile time wherever stored seeds are trusted: by the
/// creation that writes them and by the comparison that reads them.
#[doc(hidden)]
pub const fn carries_seeded_disc<T: LayoutContract>() -> bool {
    T::SEED_PARTS.is_empty() || (SEEDED_DISC_RESERVED && T::DISC == SEEDED_DISC)
}

/// Account-absolute offset of the last byte of `T`'s seed block: the bump,
/// or the final tag of a layout that no header leads. Past any account for
/// a layout that declares no seeds.
#[doc(hidden)]
#[inline(always)]
pub const fn seed_block_end<T: LayoutContract>() -> usize {
    (T::SEED_BLOCK.0 + T::SEED_BLOCK.1).wrapping_sub(1)
}

/// Account-absolute offset of the bump `T` stores. It closes the seed
/// block, or sits before the final tag when [`LayoutContract::KEEPS_BUMP`]
/// says so. A final-tag layout that keeps no bump has no such byte: the
/// offset is then the tag's, and creation writes no bump.
#[doc(hidden)]
#[inline(always)]
pub const fn seed_bump_offset<T: LayoutContract>() -> usize {
    if T::TAG0 && T::KEEPS_BUMP {
        seed_block_end::<T>().wrapping_sub(1)
    } else {
        seed_block_end::<T>()
    }
}

/// Extra bytes before the fixed block in a validated account. A cut
/// followed by zero growth erases the closing bump or tag.
#[doc(hidden)]
#[inline(always)]
pub fn seed_shift<T: LayoutContract>(len: usize) -> usize {
    if T::PAIRED {
        len.saturating_sub(T::SIZE)
    } else {
        0
    }
}

/// Write the header of an account `T` that this instruction has just
/// created: `T`'s discriminator, version and fingerprint, no flags, and
/// the first schema epoch. The same bytes as `write_init_header` on a
/// generated layout, which a layout that declares seeds does not have.
#[doc(hidden)]
#[inline(always)]
pub fn write_created_header<T: LayoutContract>(data: &mut [u8]) -> ProgramResult {
    if T::TAG9 {
        write_tag9::<T>(data)
    } else if T::PACKED_EPOCH {
        write_packed::<T>(data)
    } else if T::EPOCH8 {
        write_epoch8::<T>(data)
    } else if T::EPOCH16 {
        write_epoch16::<T>(data)
    } else {
        write_header(data, T::DISC, T::VERSION, &T::LAYOUT_ID)
    }
}

/// Stamp a freshly allocated account after storing its declared seeds.
/// System allocation zeroed the body. When the seed block starts after
/// the first field byte, that byte can join the last fingerprint store.
#[doc(hidden)]
#[inline(always)]
pub fn write_created_seeded_header<T: LayoutContract>(data: &mut [u8]) -> ProgramResult {
    if T::EPOCH8 && !T::SEED_PARTS.is_empty() && T::SEED_BLOCK.0 >= 12 && T::SCHEMA_EPOCH == 1 {
        let Some(h) = data.first_chunk_mut::<12>() else {
            return ProgramError::err_data_too_small();
        };
        let [a, b, c, d, e, f, g, last] = T::LAYOUT_ID;
        h[..4].copy_from_slice(&[T::DISC, T::VERSION, 1, a]);
        h[4..12].copy_from_slice(&[b, c, d, e, f, g, last, 0]);
        return Ok(());
    }
    write_created_header::<T>(data)
}

/// The bump `account` stores with its seeds, refusing a wiped block.
///
/// The caller has already checked that this program owns the account and
/// that it carries `T`'s header.
#[doc(hidden)]
#[inline(always)]
pub fn stored_seed_bump<T: LayoutContract>(
    account: &crate::account::AccountView<'_>,
) -> Result<u8, ProgramError> {
    if T::TAG0 && !T::KEEPS_BUMP {
        // A final tag stands where the bump would, and the header check
        // has read it. No bump is stored to return.
        return Ok(seeded_tag(T::LAYOUT_ID));
    }
    // Creation forbids zero, even when the tag behind the bump is intact.
    match account.data_byte(seed_bump_offset::<T>() + seed_shift::<T>(account.data_len()))? {
        0 => Err(ProgramError::InvalidSeeds),
        bump => Ok(bump),
    }
}

/// Write the bump the creation was just signed with into `T`'s seed block.
/// A seeded account is never created at bump 0, which is what a wiped block
/// reads as.
#[doc(hidden)]
#[inline(always)]
pub fn write_seed_bump<T: LayoutContract>(data: &mut [u8], bump: Option<u8>) -> ProgramResult {
    // A final tag that keeps no bump has no byte for one: the tag is
    // written where it would go. The creation rule holds all the same.
    if T::TAG0 && !T::KEEPS_BUMP {
        return match bump {
            Some(0) | None => Err(ProgramError::InvalidSeeds),
            Some(_) => Ok(()),
        };
    }
    let offset = seed_bump_offset::<T>() + seed_shift::<T>(data.len());
    match (bump, data.get_mut(offset)) {
        (Some(0) | None, _) => Err(ProgramError::InvalidSeeds),
        (Some(bump), Some(slot)) => {
            *slot = bump;
            Ok(())
        }
        (Some(_), None) => Err(ProgramError::AccountDataTooSmall),
    }
}

/// Whether `given`, the positions a creation writes seeds at, is exactly the
/// positions `parts` stores, in order.
#[doc(hidden)]
pub const fn writes_every_stored_seed(parts: &[SeedPart], given: &[usize]) -> bool {
    let mut next = 0;
    let mut i = 0;
    while i < parts.len() {
        if seed_part_is_stored(parts, i) {
            if next >= given.len() || given[next] != i {
                return false;
            }
            next += 1;
        }
        i += 1;
    }
    next == given.len()
}

/// Whether two layouts declare the same seeds: the same constants, and the
/// same stored values in the same places within their seed blocks. The
/// blocks themselves may sit at different offsets, which is what a layout
/// whose fields grew or shrank between versions has.
pub const fn same_seeds(
    a: &[SeedPart],
    a_block: (usize, usize),
    b: &[SeedPart],
    b_block: (usize, usize),
) -> bool {
    if a.len() != b.len() || a_block.1 != b_block.1 {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        let same = match (a[i], b[i]) {
            (SeedPart::Fixed(bytes), _) => seed_part_is_fixed(b, i, bytes),
            (
                SeedPart::Stored { offset, len },
                SeedPart::Stored {
                    offset: other_offset,
                    len: other_len,
                },
            ) => {
                len == other_len
                    && offset >= a_block.0
                    && other_offset >= b_block.0
                    && offset - a_block.0 == other_offset - b_block.0
            }
            // A migration that copies just the fixed seed block would
            // leave the pair behind.
            _ => false,
        };
        if !same {
            return false;
        }
        i += 1;
    }
    true
}

/// Whether a layout may take over the accounts of an older one in a
/// migration and keep their seed blocks: the two declare the same seeds
/// ([`same_seeds`]), and the new one does not promise one account per set
/// of seeds where the old one let creation take any bump.
pub const fn seeds_carry_over(
    new: &[SeedPart],
    new_block: (usize, usize),
    new_any_bump: bool,
    old: &[SeedPart],
    old_block: (usize, usize),
    old_any_bump: bool,
) -> bool {
    same_seeds(new, new_block, old, old_block) && (new_any_bump || !old_any_bump)
}

/// Whether accounts of `Old` keep their seeds when they become accounts
/// of `New` in a migration: `New` declares none, or the two pass
/// [`seeds_carry_over`].
#[doc(hidden)]
pub const fn migration_keeps_seeds<Old: LayoutContract, New: LayoutContract>() -> bool {
    New::SEED_PARTS.is_empty()
        || seeds_carry_over(
            New::SEED_PARTS,
            New::SEED_BLOCK,
            New::SEEDS_ANY_BUMP,
            Old::SEED_PARTS,
            Old::SEED_BLOCK,
            Old::SEEDS_ANY_BUMP,
        )
}

/// Position marker of a tag that is the final byte.
const ALIAS_TAIL_TAG: usize = 10;

/// Header fields used to rule out an alias between two typed roles.
/// The fourth element is the byte offset of the fingerprint.
#[doc(hidden)]
pub type AliasIdentity = (u8, u8, [u8; 8], usize);

/// What a writable typed role contributes to an alias plan: the
/// discriminator, version and layout id its header check pins, or `None`
/// for a layout whose check is not the default one.
#[doc(hidden)]
pub const fn alias_identity<T: LayoutContract>() -> Option<AliasIdentity> {
    if T::HEADER_IDENTITY && !T::PAIRED && T::TAG0 {
        if T::SEED_PARTS.is_empty() {
            // Nothing stored tells two such layouts apart.
            None
        } else {
            // The exact length and the final byte. The second element
            // says the layout has later revisions, and so more lengths
            // than the one written here.
            Some((
                seeded_tag(T::LAYOUT_ID),
                if T::LATER_LENGTHS.is_empty() { 0 } else { 1 },
                (T::SIZE as u64).to_le_bytes(),
                ALIAS_TAIL_TAG,
            ))
        }
    } else if T::HEADER_IDENTITY && !T::PAIRED {
        Some((
            T::DISC,
            T::VERSION,
            T::LAYOUT_ID,
            if T::TAG9 {
                1
            } else if T::PACKED_EPOCH {
                2
            } else if T::EPOCH8 {
                3
            } else {
                4
            },
        ))
    } else {
        None
    }
}

/// Whether two header identities differ, so no account passes both checks.
#[doc(hidden)]
pub const fn identities_differ(left: &AliasIdentity, right: &AliasIdentity) -> bool {
    // A final tag pins the exact length and the last byte. It says
    // nothing about an account another form admits.
    if left.3 == ALIAS_TAIL_TAG || right.3 == ALIAS_TAIL_TAG {
        if left.3 != right.3 {
            return false;
        }
        // No account closes with two different bytes.
        if left.0 != right.0 {
            return true;
        }
        // One tag, so only the lengths can differ, and a layout with later
        // revisions has more of them than its identity holds.
        if left.1 != 0 || right.1 != 0 {
            return false;
        }
        let mut i = 0;
        while i < 8 {
            if left.2[i] != right.2[i] {
                return true;
            }
            i += 1;
        }
        return false;
    }
    // A packed tag can equal the literal discriminator of another format.
    if (left.3 == 1) != (right.3 == 1) {
        return false;
    }
    if left.0 != right.0 {
        return true;
    }
    // Different byte ranges can carry different IDs in the same account.
    // Keep the dynamic alias check unless both validators read the same range.
    if left.3 != right.3 {
        // Packed and unpacked versions can encode the same byte.
        return left.3 != 2 && right.3 != 2 && left.1 != right.1;
    }
    if left.1 != right.1 {
        return true;
    }
    let mut i = 0;
    while i < 8 {
        if left.2[i] != right.2[i] {
            return true;
        }
        i += 1;
    }
    false
}

/// Whether no account can be both an `A` and a `B`: each layout is admitted
/// by the default header check, and the two identities differ.
///
/// `#[derive(Accounts)]` evaluates this at compile time for two writable
/// typed roles. When it holds, one account in both roles fails the header
/// check of one of them, and the alias comparison is not emitted.
#[doc(hidden)]
pub const fn layouts_never_alias<A: LayoutContract, B: LayoutContract>() -> bool {
    match (alias_identity::<A>(), alias_identity::<B>()) {
        (Some(left), Some(right)) => identities_differ(&left, &right),
        _ => false,
    }
}

/// How the stored check of a layout tells its accounts from others.
#[doc(hidden)]
pub mod told_by {
    /// Eight fingerprint bytes behind byte zero.
    pub const FINGERPRINT: u8 = 0;
    /// Nothing stored: the address tells.
    pub const ADDRESS: u8 = 1;
    /// The exact length and the final byte.
    pub const TAIL: u8 = 2;
    /// A check the layout wrote for itself.
    pub const OWN: u8 = 3;
}

/// What the program-wide comparison needs from one layout.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayoutFacts {
    /// The type as the program spells it. Empty where no macro saw it.
    pub name: &'static str,
    /// The fingerprint, which says whether two entries are one layout.
    pub id: [u8; 8],
    /// The second manifest row of a pair has its own full identity.
    pub wide_id: [u8; 8],
    /// Complete first seed supplied by the context for an address-bound type.
    pub bound_seed: &'static [u8],
    pub disc: u8,
    pub version: u8,
    /// One of [`told_by`].
    pub told_by: u8,
    /// Whether the check admits the lengths in `sizes` and no other.
    pub exact: bool,
    /// The shortest account the check admits.
    pub min: usize,
    /// The short length and the wide one. One length twice without a pair.
    pub sizes: [usize; 2],
    /// The final byte at each length.
    pub tail: [u8; 2],
    /// The lengths of the later revisions. Each closes with the final
    /// byte of the first.
    pub later: &'static [usize],
}

impl LayoutFacts {
    const NONE: Self = Self {
        name: "",
        id: [0; 8],
        wide_id: [0; 8],
        bound_seed: &[],
        disc: 0,
        version: 0,
        told_by: told_by::OWN,
        exact: false,
        min: 0,
        sizes: [0; 2],
        tail: [0; 2],
        later: &[],
    };

    /// How many lengths the check names: the short one, the wide one and
    /// one for each later revision.
    const fn lengths(&self) -> usize {
        2 + self.later.len()
    }

    const fn length(&self, i: usize) -> usize {
        if i < 2 {
            self.sizes[i]
        } else {
            self.later[i - 2]
        }
    }

    /// The final byte at that length.
    const fn closes_with(&self, i: usize) -> u8 {
        if i < 2 {
            self.tail[i]
        } else {
            self.tail[0]
        }
    }
}

// PDA derivation hashes the seed bytes consecutively. If one first
// seed is a prefix of the other, later seeds can supply the difference.
const fn common_prefix(a: &[u8], b: &[u8]) -> bool {
    let mut i = 0;
    while i < a.len() && i < b.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// The facts of `T`, read from the constants its header check reads.
#[doc(hidden)]
pub const fn layout_facts<T: LayoutContract>(name: &'static str) -> LayoutFacts {
    let projected = T::TYPE_OFFSET + core::mem::size_of::<T>();
    let min = if T::SIZE > projected {
        T::SIZE
    } else {
        projected
    };
    let seeded = !T::SEED_PARTS.is_empty();
    let (sizes, ids) = if T::PAIRED {
        (
            [T::SIZE, T::SIZE + SeedPair::WIDE - SeedPair::SHORT],
            [T::LAYOUT_ID, T::WIDE_PAIR_ID],
        )
    } else {
        ([T::SIZE; 2], [T::LAYOUT_ID; 2])
    };
    let (told_by, exact, tail) = if !T::HEADER_IDENTITY {
        (told_by::OWN, false, [0; 2])
    } else if T::TAG0 && seeded {
        (
            told_by::TAIL,
            true,
            [seeded_tag(ids[0]), seeded_tag(ids[1])],
        )
    } else if T::TAG0 {
        (told_by::ADDRESS, true, [0; 2])
    } else if T::TAG9 {
        (told_by::FINGERPRINT, T::PAIRED, [0; 2])
    } else {
        (told_by::FINGERPRINT, false, [0; 2])
    };
    let later: &'static [usize] = if told_by == told_by::TAIL && !T::PAIRED {
        T::LATER_LENGTHS
    } else {
        &[]
    };
    LayoutFacts {
        name,
        id: T::LAYOUT_ID,
        wide_id: ids[1],
        bound_seed: &[],
        disc: T::DISC,
        version: T::VERSION,
        told_by,
        exact,
        min,
        sizes,
        tail,
        later,
    }
}

/// Whether an account of `m` at its length `j` can have a length the check
/// of `x` admits as its length `i`. A layout whose check pins no length is
/// taken to have accounts of every length from its shortest up, since a
/// program can grow one.
const fn lengths_meet(x: &LayoutFacts, i: usize, m: &LayoutFacts, j: usize) -> bool {
    match (x.exact, m.exact) {
        (true, true) => x.length(i) == m.length(j),
        (true, false) => x.length(i) >= m.min,
        (false, true) => m.length(j) >= x.min,
        (false, false) => true,
    }
}

/// Whether the bytes the check of `x` reads can hold, in an account of `m`,
/// what the check expects. A byte of `m` that is a field or a bump is taken
/// to hold anything, since a caller may have chosen it.
const fn bytes_meet(x: &LayoutFacts, i: usize, m: &LayoutFacts, j: usize) -> bool {
    match x.told_by {
        told_by::ADDRESS => {
            m.told_by != told_by::ADDRESS || common_prefix(x.bound_seed, m.bound_seed)
        }
        // Nine fixed bytes, or bytes this comparison never judged, against
        // an account that is fields from byte zero on. Two layouts that
        // lead with a header are left as they were.
        told_by::FINGERPRINT | told_by::OWN => {
            matches!(m.told_by, told_by::ADDRESS | told_by::TAIL)
        }
        // The final byte of any other form is a field or a bump.
        _ => match m.told_by {
            told_by::TAIL => x.closes_with(i) == m.closes_with(j),
            _ => true,
        },
    }
}

/// Whether the stored check of `x` can pass on an account the program
/// wrote as `m`. Errs toward yes: a yes refuses the program at compile
/// time, a wrong no would let one layout be read as another.
#[doc(hidden)]
pub const fn admits(x: &LayoutFacts, m: &LayoutFacts) -> bool {
    let mut i = 0;
    while i < x.lengths() {
        let mut j = 0;
        while j < m.lengths() {
            if lengths_meet(x, i, m, j) && bytes_meet(x, i, m, j) {
                return true;
            }
            j += 1;
        }
        i += 1;
    }
    false
}

/// Every layout one context names, and the contexts it nests.
#[doc(hidden)]
pub struct LayoutTable {
    /// The typed fields.
    pub own: &'static [LayoutFacts],
    /// The arms of each choice.
    pub arms: &'static [&'static [Option<LayoutFacts>]],
    /// The fields of each account group, each a list of arms.
    pub groups: &'static [&'static [&'static [Option<LayoutFacts>]]],
    /// The nested contexts.
    pub nested: &'static [&'static LayoutTable],
}

const fn count_arms(arms: &[Option<LayoutFacts>]) -> usize {
    let mut count = 0;
    let mut i = 0;
    while i < arms.len() {
        if arms[i].is_some() {
            count += 1;
        }
        i += 1;
    }
    count
}

const fn count_table(table: &LayoutTable) -> usize {
    let mut count = table.own.len();
    let mut i = 0;
    while i < table.arms.len() {
        count += count_arms(table.arms[i]);
        i += 1;
    }
    i = 0;
    while i < table.groups.len() {
        let group = table.groups[i];
        let mut j = 0;
        while j < group.len() {
            count += count_arms(group[j]);
            j += 1;
        }
        i += 1;
    }
    i = 0;
    while i < table.nested.len() {
        count += count_table(table.nested[i]);
        i += 1;
    }
    count
}

/// How many entries `tables` hold, a layout counted each time it is named.
#[doc(hidden)]
pub const fn table_count(tables: &[&LayoutTable]) -> usize {
    let mut count = 0;
    let mut i = 0;
    while i < tables.len() {
        count += count_table(tables[i]);
        i += 1;
    }
    count
}

const fn fill_arms<const N: usize>(
    arms: &[Option<LayoutFacts>],
    all: &mut [LayoutFacts; N],
    mut at: usize,
) -> usize {
    let mut i = 0;
    while i < arms.len() {
        if let Some(facts) = arms[i] {
            assert!(
                facts.told_by != told_by::ADDRESS,
                "an account type that stores no tag is told apart by its address, and a choice \
                 or an account group derives none. Name the type in a field of its own with \
                 `seeds = [Type::BOUND_SEED, ..]`, or give it a tag"
            );
            if at < N {
                all[at] = facts;
            }
            at += 1;
        }
        i += 1;
    }
    at
}

const fn fill_table<const N: usize>(
    table: &LayoutTable,
    all: &mut [LayoutFacts; N],
    mut at: usize,
) -> usize {
    let mut i = 0;
    while i < table.own.len() {
        if at < N {
            all[at] = table.own[i];
        }
        at += 1;
        i += 1;
    }
    i = 0;
    while i < table.arms.len() {
        at = fill_arms(table.arms[i], all, at);
        i += 1;
    }
    i = 0;
    while i < table.groups.len() {
        let group = table.groups[i];
        let mut j = 0;
        while j < group.len() {
            at = fill_arms(group[j], all, at);
            j += 1;
        }
        i += 1;
    }
    i = 0;
    while i < table.nested.len() {
        at = fill_table(table.nested[i], all, at);
        i += 1;
    }
    at
}

const fn same_layout(left: &LayoutFacts, right: &LayoutFacts) -> bool {
    // One body can be used under different PDA prefixes. Compare every
    // distinct binding against the other types in the program.
    u64::from_le_bytes(left.id) == u64::from_le_bytes(right.id)
        && left.bound_seed.len() == right.bound_seed.len()
        && common_prefix(left.bound_seed, right.bound_seed)
}

/// Whether an entry before `at` is the layout at `at`.
const fn named_before(all: &[LayoutFacts], at: usize) -> bool {
    let mut i = 0;
    while i < at {
        if same_layout(&all[i], &all[at]) {
            return true;
        }
        i += 1;
    }
    false
}

/// The first two layouts among the first `count` of `all` such that the
/// stored check of one admits an account of the other.
#[doc(hidden)]
pub const fn first_admitted(
    all: &[LayoutFacts],
    count: usize,
) -> Option<(LayoutFacts, LayoutFacts)> {
    let count = if count < all.len() { count } else { all.len() };
    let mut i = 0;
    while i < count {
        // The first entry of a layout speaks for the rest of them.
        if !named_before(all, i) {
            let mut j = 0;
            while j < count {
                if !same_layout(&all[i], &all[j])
                    && !named_before(all, j)
                    && admits(&all[i], &all[j])
                {
                    return Some((all[i], all[j]));
                }
                j += 1;
            }
        }
        i += 1;
    }
    None
}

const REFUSAL_LEN: usize = 512;

const fn refusal_part(
    mut text: [u8; REFUSAL_LEN],
    mut at: usize,
    part: &str,
) -> ([u8; REFUSAL_LEN], usize) {
    let bytes = part.as_bytes();
    let mut i = 0;
    while i < bytes.len() && at < REFUSAL_LEN {
        text[at] = bytes[i];
        at += 1;
        i += 1;
    }
    (text, at)
}

const fn refusal_name(
    text: [u8; REFUSAL_LEN],
    at: usize,
    facts: &LayoutFacts,
) -> ([u8; REFUSAL_LEN], usize) {
    if facts.name.is_empty() {
        refusal_part(text, at, "an account type of a choice or an account group")
    } else {
        let (text, at) = refusal_part(text, at, "`");
        let (text, at) = refusal_part(text, at, facts.name);
        refusal_part(text, at, "`")
    }
}

#[track_caller]
const fn refuse_pair(x: &LayoutFacts, m: &LayoutFacts) -> ! {
    let (text, at) = refusal_part([0; REFUSAL_LEN], 0, "the stored check of ");
    let (text, at) = refusal_name(text, at, x);
    let (text, at) = refusal_part(text, at, " can pass on an account of ");
    let (text, at) = refusal_name(text, at, m);
    let (text, at) = refusal_part(
        text,
        at,
        ": the two can have one length, and the bytes the check reads are not fixed to another \
         value there. Give one of them another length, another `discriminator` or `salt`, or a \
         header that stores its fingerprint (`tag9`)",
    );
    match core::str::from_utf8(text.split_at(at).0) {
        Ok(message) => panic!("{}", message),
        Err(_) => panic!("the stored check of one account type can pass on an account of another"),
    }
}

const fn collect_layouts<const N: usize>(tables: &[&LayoutTable]) -> [LayoutFacts; N] {
    let mut all = [LayoutFacts::NONE; N];
    let mut count = 0;
    let mut i = 0;
    while i < tables.len() {
        count = fill_table(tables[i], &mut all, count);
        i += 1;
    }
    assert!(count == N, "incorrect context layout count");
    all
}

/// Identity supplied by a previously exported program manifest.
#[doc(hidden)]
pub struct LockedLayout {
    pub name: &'static str,
    pub id: [u8; 8],
    pub size: usize,
    pub disc: u8,
    pub version: u8,
    pub headerless: bool,
    pub final_tag: Option<u8>,
    pub bound_seed: &'static [u8],
}

impl LockedLayout {
    const fn matches(&self, layout: &LayoutFacts, width: usize) -> bool {
        let bare = matches!(layout.told_by, told_by::ADDRESS | told_by::TAIL);
        if self.headerless != bare
            || self.size != layout.sizes[width]
            || self.disc != layout.disc
            || self.version != layout.version
        {
            return false;
        }
        if layout.told_by == told_by::ADDRESS
            && (layout.bound_seed.len() != self.bound_seed.len()
                || !common_prefix(layout.bound_seed, self.bound_seed))
        {
            return false;
        }
        match self.final_tag {
            Some(tag) if layout.told_by != told_by::TAIL || layout.tail[width] != tag => {
                return false
            }
            None if layout.told_by == told_by::TAIL => return false,
            _ => {}
        }
        let id = if width == 0 {
            layout.id
        } else {
            layout.wide_id
        };
        u64::from_le_bytes(self.id) == u64::from_le_bytes(id)
    }
}

#[track_caller]
const fn refuse_locked(row: &LockedLayout, reason: &str) -> ! {
    let (text, at) = refusal_part([0; REFUSAL_LEN], 0, "layout_lock: `");
    let (text, at) = refusal_part(text, at, row.name);
    let (text, at) = refusal_part(text, at, "` ");
    let (text, at) = refusal_part(text, at, reason);
    match core::str::from_utf8(text.split_at(at).0) {
        Ok(message) => panic!("{}", message),
        Err(_) => panic!("layout_lock: live layout changed"),
    }
}

/// Check a saved manifest against the types reached by the new handlers.
/// A paired type is one entry in the contexts and two rows in the manifest.
#[doc(hidden)]
#[track_caller]
pub const fn assert_locked_layouts<const N: usize>(tables: &[&LayoutTable], live: &[LockedLayout]) {
    let all = collect_layouts::<N>(tables);
    let mut i = 0;
    while i < live.len() {
        let row = &live[i];
        let mut j = 0;
        while j < N {
            let layout = &all[j];
            let paired = layout.sizes[0] != layout.sizes[1];
            let short = row.matches(layout, 0);
            if short || (paired && row.matches(layout, 1)) {
                if paired {
                    let other = if short { 1 } else { 0 };
                    let mut k = 0;
                    while k < live.len() && !live[k].matches(layout, other) {
                        k += 1;
                    }
                    if k == live.len() {
                        refuse_locked(row, "needs both widths in the saved manifest");
                    }
                }
                break;
            }
            j += 1;
        }
        if j == N {
            refuse_locked(row, "changed or is absent from the program contexts. Keep the deployed layout until migration");
        }
        i += 1;
    }
}

/// Refuse a program in which the stored check of one layout can pass on an
/// account of another. `N` is [`table_count`] of the same tables.
///
/// `#[program]` evaluates this over every layout its contexts name. It is
/// what lets a layout keep one byte of identity, or none: no check runs for
/// it, and the binary holds nothing of it.
#[doc(hidden)]
#[track_caller]
pub const fn assert_told_apart<const N: usize>(tables: &[&LayoutTable]) {
    let all = collect_layouts::<N>(tables);
    if let Some((x, m)) = first_admitted(&all, N) {
        refuse_pair(&x, &m);
    }
}

/// Hold a field to the bound seed of its own layout. `seed` is the field's
/// first seed when it is spelled as one, `Type::BOUND_SEED`.
///
/// A field of a layout that stores no tag has to spell it: the address is
/// what tells such an account from the program's others. And the bound seed
/// of one layout derives no account of another, whatever that one stores.
#[doc(hidden)]
#[track_caller]
pub const fn require_bound_seed<T: LayoutContract>(seed: Option<&[u8]>) {
    let Some(seed) = seed else {
        assert!(
            !(T::HEADER_IDENTITY && T::TAG0 && T::SEED_PARTS.is_empty()),
            "this account type stores no tag: its address is what tells it from the program's \
             other accounts. Give the field `seeds = [Type::BOUND_SEED, ..]`, with the type's \
             own `BOUND_SEED` first"
        );
        return;
    };
    let id = T::LAYOUT_ID;
    assert!(
        seed.len() >= id.len(),
        "a `BOUND_SEED` ends with the fingerprint of its account type, and this seed is shorter"
    );
    let mut i = 0;
    while i < id.len() {
        assert!(
            seed[seed.len() - id.len() + i] == id[i],
            "a `BOUND_SEED` derives accounts of its own type and no other: this field is of \
             another account type"
        );
        i += 1;
    }
}

#[cfg(test)]
mod told_apart_tests {
    use super::*;

    fn facts(
        name: &'static str,
        id: u8,
        told_by: u8,
        exact: bool,
        sizes: [usize; 2],
        byte: u8,
    ) -> LayoutFacts {
        LayoutFacts {
            name,
            id: [id; 8],
            told_by,
            exact,
            min: sizes[0],
            sizes,
            tail: [byte; 2],
            ..LayoutFacts::NONE
        }
    }

    #[test]
    fn final_tags_of_one_length_need_different_tags() {
        let a = facts("A", 1, told_by::TAIL, true, [84, 84], 0x91);
        let b = facts("B", 2, told_by::TAIL, true, [84, 84], 0x91);
        let c = facts("C", 3, told_by::TAIL, true, [84, 84], 0x92);
        let d = facts("D", 4, told_by::TAIL, true, [82, 82], 0x91);
        assert!(admits(&a, &b) && admits(&b, &a));
        assert!(!admits(&a, &c) && !admits(&c, &a));
        assert!(!admits(&a, &d) && !admits(&d, &a));
    }

    #[test]
    fn a_layout_is_compared_at_the_length_of_each_revision() {
        // 49 bytes, and 57 since a later revision.
        let mut grown = facts("Grown", 1, told_by::TAIL, true, [49, 49], 0x91);
        grown.later = &[57];
        let same_tag = facts("SameTag", 2, told_by::TAIL, true, [57, 57], 0x91);
        let other_tag = facts("OtherTag", 3, told_by::TAIL, true, [57, 57], 0x92);
        let shorter = facts("Shorter", 4, told_by::TAIL, true, [50, 50], 0x91);
        assert!(admits(&grown, &same_tag) && admits(&same_tag, &grown));
        assert!(!admits(&grown, &other_tag) && !admits(&other_tag, &grown));
        assert!(!admits(&grown, &shorter) && !admits(&shorter, &grown));

        // Two layouts that grow meet where any two of their lengths do.
        let mut other = facts("Other", 5, told_by::TAIL, true, [41, 41], 0x91);
        other.later = &[45, 57];
        assert!(admits(&grown, &other) && admits(&other, &grown));
        other.later = &[45, 58];
        assert!(!admits(&grown, &other) && !admits(&other, &grown));

        // A layout with a header can be grown to any length from its
        // shortest, so a later revision that reaches it meets it.
        let mut header = facts("Header", 6, told_by::FINGERPRINT, false, [50, 50], 0);
        assert!(admits(&grown, &header));
        header.min = 58;
        assert!(!admits(&grown, &header));
    }

    #[test]
    fn two_final_tags_rule_out_an_alias_by_tag_or_by_one_fixed_length() {
        let tail = |tag: u8, grows: u8, size: u64| -> AliasIdentity {
            (tag, grows, size.to_le_bytes(), ALIAS_TAIL_TAG)
        };
        // Different tags: no account closes with both.
        assert!(identities_differ(&tail(0x91, 0, 49), &tail(0x92, 0, 49)));
        assert!(identities_differ(&tail(0x91, 1, 49), &tail(0x92, 1, 57)));
        // One tag: only two fixed lengths that differ rule it out.
        assert!(identities_differ(&tail(0x91, 0, 49), &tail(0x91, 0, 57)));
        assert!(!identities_differ(&tail(0x91, 0, 49), &tail(0x91, 0, 49)));
        assert!(!identities_differ(&tail(0x91, 1, 49), &tail(0x91, 0, 57)));
        assert!(!identities_differ(&tail(0x91, 0, 57), &tail(0x91, 1, 49)));
    }

    #[test]
    fn a_pair_is_compared_at_both_of_its_lengths() {
        let mut pair = facts("Pair", 1, told_by::TAIL, true, [137, 147], 0x91);
        pair.tail = [0x91, 0xA3];
        let short = facts("Short", 2, told_by::TAIL, true, [137, 137], 0x91);
        let wide = facts("Wide", 3, told_by::TAIL, true, [147, 147], 0xA3);
        let other = facts("Other", 4, told_by::TAIL, true, [147, 147], 0x91);
        assert!(admits(&pair, &short) && admits(&short, &pair));
        assert!(admits(&pair, &wide) && admits(&wide, &pair));
        assert!(!admits(&pair, &other) && !admits(&other, &pair));
    }

    #[test]
    fn a_final_tag_meets_a_growable_layout_that_can_reach_its_length() {
        let tail = facts("Tail", 1, told_by::TAIL, true, [49, 49], 0x91);
        let short = facts("Short", 2, told_by::FINGERPRINT, false, [18, 18], 0x49);
        let long = facts("Long", 3, told_by::FINGERPRINT, false, [58, 58], 0x49);
        // Grown to 49 bytes, the short one ends in a byte of its own.
        assert!(admits(&tail, &short));
        // Nine bytes of fields can spell the short one's whole header.
        assert!(admits(&short, &tail));
        // Neither can happen with a layout that is longer at its shortest.
        assert!(!admits(&tail, &long) && !admits(&long, &tail));
    }

    #[test]
    fn two_fingerprints_are_left_as_they_were() {
        let a = facts("A", 1, told_by::FINGERPRINT, false, [18, 18], 0x49);
        let b = facts("B", 2, told_by::FINGERPRINT, false, [18, 18], 0x49);
        let own = facts("Own", 3, told_by::OWN, false, [8, 8], 0);
        assert!(!admits(&a, &b) && !admits(&b, &a));
        assert!(!admits(&a, &own) && !admits(&own, &a));
    }

    #[test]
    fn a_layout_with_nothing_stored_is_kept_apart_by_its_length() {
        let bound = LayoutFacts {
            bound_seed: b"left12345678",
            ..facts("Bound", 1, told_by::ADDRESS, true, [9, 9], 0)
        };
        let other = LayoutFacts {
            bound_seed: b"rightabcdefgh",
            ..facts("Other", 2, told_by::ADDRESS, true, [9, 9], 0)
        };
        let overlap = LayoutFacts {
            bound_seed: b"left12345678abcdefgh",
            ..other
        };
        assert!(admits(&bound, &overlap) && admits(&overlap, &bound));
        // The first binding of Other was disjoint. Its second one isn't.
        assert!(first_admitted(&[bound, other, overlap], 3).is_some());
        let tail = facts("Tail", 3, told_by::TAIL, true, [9, 9], 0x91);
        let longer = facts("Longer", 4, told_by::TAIL, true, [41, 41], 0x91);
        let header = facts("Header", 5, told_by::FINGERPRINT, false, [18, 18], 0x49);
        let bare = facts("Bare", 6, told_by::FINGERPRINT, false, [9, 9], 0x49);
        let own = facts("Own", 7, told_by::OWN, false, [8, 8], 0);
        // Each hashes its address under its own fingerprint.
        assert!(!admits(&bound, &other) && !admits(&other, &bound));
        // One length, and nothing stored tells the two apart, either way.
        assert!(admits(&bound, &tail) && admits(&tail, &bound));
        // Another exact length, or a header that needs more bytes.
        assert!(!admits(&bound, &longer) && !admits(&longer, &bound));
        assert!(!admits(&bound, &header) && !admits(&header, &bound));
        // A header with no field behind it is as long as the whole account.
        assert!(admits(&bound, &bare) && admits(&bare, &bound));
        // A check that was never judged is not trusted with it.
        assert!(admits(&own, &bound) && admits(&bound, &own));
        assert!(admits(&own, &tail) && admits(&tail, &own));
    }

    #[test]
    fn a_layout_named_twice_is_one_layout() {
        let a = facts("A", 1, told_by::TAIL, true, [84, 84], 0x91);
        let b = facts("B", 2, told_by::TAIL, true, [82, 82], 0x91);
        assert_eq!(first_admitted(&[a, b, a, b, a], 5), None);
        let c = facts("C", 3, told_by::TAIL, true, [82, 82], 0x91);
        assert_eq!(first_admitted(&[a, b, a, c], 4), Some((b, c)));
        // Entries past the count are not read.
        assert_eq!(first_admitted(&[a, b, a, c], 3), None);
    }

    #[test]
    fn tables_are_read_through_their_choices_groups_and_nested_contexts() {
        static A: LayoutFacts = LayoutFacts {
            name: "A",
            id: [1; 8],
            told_by: told_by::TAIL,
            exact: true,
            min: 84,
            sizes: [84; 2],
            tail: [0x91; 2],
            ..LayoutFacts::NONE
        };
        static B: LayoutFacts = LayoutFacts {
            name: "",
            id: [2; 8],
            told_by: told_by::TAIL,
            exact: true,
            min: 84,
            sizes: [84; 2],
            tail: [0x91; 2],
            ..LayoutFacts::NONE
        };
        static INNER: LayoutTable = LayoutTable {
            own: &[],
            arms: &[],
            groups: &[&[&[None, Some(B)]]],
            nested: &[],
        };
        static OUTER: LayoutTable = LayoutTable {
            own: &[A],
            arms: &[&[None]],
            groups: &[],
            nested: &[&INNER],
        };
        static ALONE: LayoutTable = LayoutTable {
            own: &[A, A],
            arms: &[&[Some(A)]],
            groups: &[],
            nested: &[],
        };
        assert_eq!(table_count(&[&OUTER]), 2);
        assert_eq!(table_count(&[&ALONE, &ALONE]), 6);
        assert_told_apart::<6>(&[&ALONE, &ALONE]);
        let refused = std::panic::catch_unwind(|| assert_told_apart::<2>(&[&OUTER]));
        let message = refused.expect_err("one length and one tag");
        let message = message
            .downcast_ref::<std::string::String>()
            .expect("a formatted message");
        assert!(
            message.starts_with(
                "the stored check of `A` can pass on an account of an account type of a choice \
                 or an account group: "
            ),
            "{message}"
        );
    }
}

/// Fold a layout's declared seeds into its fingerprint: the bytes of each
/// constant, and the place and size of each stored one.
///
/// The state macro sees how a constant seed is spelled, not what it
/// evaluates to, so the part of the fingerprint that depends on the seeds
/// is computed here, at compile time, from the evaluated bytes. Two layouts
/// that differ only in the value of a constant seed get different
/// fingerprints, and neither loads as the other.
#[doc(hidden)]
pub const fn layout_id_with_seeds(base: [u8; 8], parts: &[SeedPart]) -> [u8; 8] {
    const PRIME: u64 = 0x0000_0100_0000_01B3;
    const fn step(hash: u64, byte: u8) -> u64 {
        (hash ^ byte as u64).wrapping_mul(PRIME)
    }
    const fn word(mut hash: u64, value: u64) -> u64 {
        let bytes = value.to_le_bytes();
        let mut i = 0;
        while i < 8 {
            hash = step(hash, bytes[i]);
            i += 1;
        }
        hash
    }
    let mut hash = 0xCBF2_9CE4_8422_2325u64;
    let mut i = 0;
    while i < 8 {
        hash = step(hash, base[i]);
        i += 1;
    }
    hash = word(hash, parts.len() as u64);
    let mut p = 0;
    while p < parts.len() {
        match parts[p] {
            SeedPart::Fixed(bytes) => {
                hash = step(hash, 1);
                hash = word(hash, bytes.len() as u64);
                let mut b = 0;
                while b < bytes.len() {
                    hash = step(hash, bytes[b]);
                    b += 1;
                }
            }
            SeedPart::Stored { offset, len } => {
                hash = step(hash, 2);
                hash = word(hash, offset as u64);
                hash = word(hash, len as u64);
            }
            SeedPart::Paired => hash = step(hash, 3),
        }
        p += 1;
    }
    hash.to_le_bytes()
}

/// Whether seed `index` of `parts` is the fixed bytes `bytes`.
#[doc(hidden)]
pub const fn seed_part_is_fixed(parts: &[SeedPart], index: usize, bytes: &[u8]) -> bool {
    if index >= parts.len() {
        return false;
    }
    match parts[index] {
        SeedPart::Fixed(expected) => {
            if expected.len() != bytes.len() {
                return false;
            }
            let mut i = 0;
            while i < bytes.len() {
                if expected[i] != bytes[i] {
                    return false;
                }
                i += 1;
            }
            true
        }
        SeedPart::Stored { .. } | SeedPart::Paired => false,
    }
}

/// Whether seed `index` of `parts` is one the account stores.
#[doc(hidden)]
pub const fn seed_part_is_stored(parts: &[SeedPart], index: usize) -> bool {
    index < parts.len() && matches!(parts[index], SeedPart::Stored { .. } | SeedPart::Paired)
}

/// Refuse a seed list whose constant at `index` is not `T`'s.
///
/// For a seed a context does not write as a literal. Both sides are
/// constants where the seed is one, so the compiler folds the comparison
/// away; a list that names another constant than the layout declares is
/// refused before anything is compared or created.
#[doc(hidden)]
#[inline(always)]
pub fn check_constant_seed<T: LayoutContract>(index: usize, given: &[u8]) -> ProgramResult {
    if seed_part_is_fixed(T::SEED_PARTS, index, given) {
        Ok(())
    } else {
        Err(ProgramError::InvalidSeeds)
    }
}

/// Compare the seed an instruction was given with the one `account` stores
/// at position `index` of `T`'s seeds.
///
/// The caller has already checked that this program owns the account and
/// that it carries `T`'s header, which is what makes the stored bytes the
/// seeds of the account's address.
#[doc(hidden)]
#[inline(always)]
pub fn check_stored_seed<T: LayoutContract>(
    account: &crate::account::AccountView<'_>,
    index: usize,
    given: &[u8],
) -> ProgramResult {
    match T::SEED_PARTS.get(index) {
        Some(SeedPart::Paired) => compare_pair::<T>(account, given),
        Some(SeedPart::Stored { offset, len }) if given.len() == *len => {
            if account.data_matches(*offset + seed_shift::<T>(account.data_len()), given)? {
                Ok(())
            } else {
                Err(ProgramError::InvalidSeeds)
            }
        }
        _ => Err(ProgramError::InvalidSeeds),
    }
}

/// [`check_stored_seed`] for a seed that a second field of the same context
/// also compares: the given key is read fresh for each comparison. See
/// [`AccountView::data_matches_reread`](crate::account::AccountView::data_matches_reread).
#[doc(hidden)]
#[inline(always)]
pub fn check_stored_seed_reread<T: LayoutContract>(
    account: &crate::account::AccountView<'_>,
    index: usize,
    given: &[u8],
) -> ProgramResult {
    match T::SEED_PARTS.get(index) {
        Some(SeedPart::Paired) => compare_pair::<T>(account, given),
        Some(SeedPart::Stored { offset, len }) if given.len() == *len => {
            if account.data_matches_reread(*offset + seed_shift::<T>(account.data_len()), given)? {
                Ok(())
            } else {
                Err(ProgramError::InvalidSeeds)
            }
        }
        _ => Err(ProgramError::InvalidSeeds),
    }
}

/// Write the seed the creation was just signed with into position `index`
/// of `T`'s stored seeds.
#[doc(hidden)]
#[inline(always)]
pub fn write_stored_seed<T: LayoutContract>(
    data: &mut [u8],
    index: usize,
    seed: &[u8],
) -> ProgramResult {
    match T::SEED_PARTS.get(index) {
        Some(SeedPart::Stored { offset, len }) if seed.len() == *len => {
            let at = *offset + seed_shift::<T>(data.len());
            match data.get_mut(at..at + *len) {
                Some(slot) => {
                    slot.copy_from_slice(seed);
                    Ok(())
                }
                None => Err(ProgramError::AccountDataTooSmall),
            }
        }
        _ => Err(ProgramError::InvalidSeeds),
    }
}

/// Selector for [`StoredSeeds`] in `hopper_init!`: a creation that does not
/// write the stored seeds resolves to a refusal when the layout declares
/// them and to nothing otherwise, with no trait bound on `T`.
#[doc(hidden)]
pub struct SeedsProbe<T>(pub core::marker::PhantomData<T>);

#[doc(hidden)]
pub trait RefuseUnseeded {
    /// Evaluated when a creation path that writes no seeds is compiled for
    /// a layout that stores them.
    const REFUSED: ();

    fn creation_writes_no_seeds(&self) -> ProgramResult;
}

impl<T: StoredSeeds> RefuseUnseeded for SeedsProbe<T> {
    const REFUSED: () = panic!(
        "this layout declares the seeds its address derives from, so it can only be created \
         by `init` on a field with `seeds = [..]` and `seeds::stored`, which stores them"
    );

    #[inline(always)]
    fn creation_writes_no_seeds(&self) -> ProgramResult {
        #[allow(clippy::let_unit_value)]
        let _ = Self::REFUSED;
        Err(ProgramError::InvalidSeeds)
    }
}

#[doc(hidden)]
pub trait AllowUnseeded {
    #[inline(always)]
    fn creation_writes_no_seeds(&self) -> ProgramResult {
        Ok(())
    }
}

impl<T> AllowUnseeded for &SeedsProbe<T> {}

// The same question as a constant, for code that names a concrete layout
// and can ask it where the type is checked instead of where it is
// instantiated: `SeedsProbe::<L>::DECLARES_SEEDS` is this inherent `true`
// when `L: StoredSeeds`, and the trait's `false` otherwise.
impl<T: StoredSeeds> SeedsProbe<T> {
    pub const DECLARES_SEEDS: bool = true;
}

#[doc(hidden)]
pub trait DeclaresNoSeeds {
    const DECLARES_SEEDS: bool = false;
}

impl<T> DeclaresNoSeeds for SeedsProbe<T> {}

/// A layout with value rules: `#[check(..)]` on a field of a
/// `#[hopper::state]` struct implements this.
pub trait FieldRules {
    /// Check every rule against this value and return the first failure.
    fn check_rules(&self) -> ProgramResult;

    /// Load the layout from `account` and check its rules.
    fn check_account(account: &crate::account::AccountView<'_>) -> ProgramResult;
}

/// Selector for [`FieldRules`] in generated code:
/// `(&RulesProbe::<T>(..)).check_account_rules(view)` resolves to the
/// checking impl when `T: FieldRules` and to the no-op otherwise, with no
/// trait bound on `T`, so a layout without rules pays nothing.
#[doc(hidden)]
pub struct RulesProbe<T>(pub core::marker::PhantomData<T>);

#[doc(hidden)]
pub trait CheckFieldRules {
    /// Load the layout from `account` and check its rules.
    fn check_account_rules(&self, account: &crate::account::AccountView<'_>) -> ProgramResult;
}

impl<T: FieldRules> CheckFieldRules for RulesProbe<T> {
    #[inline(always)]
    fn check_account_rules(&self, account: &crate::account::AccountView<'_>) -> ProgramResult {
        T::check_account(account)
    }
}

#[doc(hidden)]
pub trait NoFieldRules {
    #[inline(always)]
    fn check_account_rules(&self, _account: &crate::account::AccountView<'_>) -> ProgramResult {
        Ok(())
    }
}

impl<T> NoFieldRules for &RulesProbe<T> {}

// ══════════════════════════════════════════════════════════════════════
//  HopperHeader -- the 16-byte on-chain header used by headered Hopper
//  accounts. Compact accounts use `[disc][body]` without this header.
// ══════════════════════════════════════════════════════════════════════

/// The canonical 16-byte header at the start of a headered Hopper account.
///
/// The reserved header tail carries a `schema_epoch: u32` so the runtime
/// can distinguish schema-compatible minor versions from wire-
/// incompatible revisions without bumping the single `version` byte.
///
/// ```text
/// byte 0     : disc (u8)
/// byte 1     : version (u8)
/// bytes 2-3  : flags (u16 LE)
/// bytes 4-11 : layout_id (first 8 bytes of canonical wire fingerprint)
/// bytes 12-15: schema_epoch (u32 LE), audit-added
/// ```
///
/// `schema_epoch` defaults to `1` at account initialisation via
/// [`init_header`]. Programs that publish a migration bump this
/// field to advertise the new shape while retaining the same
/// `disc`/`version`. Runtime header validation checks these values. Current
/// generated headered clients compare the stored `layout_id` before decoding;
/// compact clients use their separate size/discriminator path.
#[repr(C, packed)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct HopperHeader {
    pub disc: u8,
    pub version: u8,
    pub flags: u16,
    pub layout_id: [u8; 8],
    /// Schema-evolution epoch. Little-endian u32. `1` for freshly
    /// initialised headers; bumped by migration helpers.
    pub schema_epoch: u32,
}

impl HopperHeader {
    /// The header is always 16 bytes.
    pub const SIZE: usize = 16;

    /// Read a header from the start of a raw data slice.
    #[inline(always)]
    pub fn from_bytes(data: &[u8]) -> Option<&Self> {
        if data.len() < Self::SIZE {
            return None;
        }
        // SAFETY: HopperHeader is packed to alignment 1.
        Some(unsafe { &*(data.as_ptr() as *const Self) })
    }

    /// Read a mutable header from the start of a raw data slice.
    #[inline(always)]
    pub fn from_bytes_mut(data: &mut [u8]) -> Option<&mut Self> {
        if data.len() < Self::SIZE {
            return None;
        }
        // SAFETY: `data.len() >= Self::SIZE` was checked above;
        // `HopperHeader` is `repr(C, packed)`, so it has alignment 1 and no
        // padding, and every bit pattern is valid.
        Some(unsafe { &mut *(data.as_mut_ptr() as *mut Self) })
    }
}

// ══════════════════════════════════════════════════════════════════════
//  LayoutInfo -- runtime-inspectable metadata snapshot
// ══════════════════════════════════════════════════════════════════════

/// Runtime metadata snapshot of an account's layout identity.
///
/// Returned by `AccountView::layout_info()`. Enables manager inspection,
/// schema comparison, and version-aware loading without knowing the
/// concrete layout type at compile time.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct LayoutInfo {
    pub disc: u8,
    pub version: u8,
    pub flags: u16,
    pub layout_id: [u8; 8],
    /// Schema-evolution epoch read from the header's bytes 12..16.
    /// A value of `0` means "legacy" (accounts created before epochs) and is
    /// treated as equivalent to `DEFAULT_SCHEMA_EPOCH` when comparing
    /// against `AccountLayout::SCHEMA_EPOCH`.
    pub schema_epoch: u32,
    pub data_len: usize,
}

impl LayoutInfo {
    /// Read a wide header. For shorter headers use the typed validator
    /// and read_layout_epoch, since bytes 12..16 belong to the body.
    #[inline(always)]
    pub fn from_data(data: &[u8]) -> Option<Self> {
        let hdr = HopperHeader::from_bytes(data)?;
        // Packed-struct field reads must go through a copy, reading
        // an unaligned `u32` reference directly is undefined behaviour.
        let schema_epoch = hdr.schema_epoch;
        let layout_id = hdr.layout_id;
        Some(Self {
            disc: hdr.disc,
            version: hdr.version,
            flags: hdr.flags,
            layout_id,
            schema_epoch,
            data_len: data.len(),
        })
    }

    /// Whether this account matches the given layout contract.
    #[inline(always)]
    pub fn matches<T: LayoutContract>(&self) -> bool {
        // No header leads such an account: what a snapshot reads as one
        // is its fields.
        if T::TAG0 {
            return false;
        }
        if T::TAG9 {
            let [a, b] = self.flags.to_le_bytes();
            let [c, d, e, f, g, ..] = self.layout_id;
            let prefix = [self.disc, self.version, a, b, c, d, e, f, g];
            let Ok(id) = tag9_identity::<T>(self.data_len) else {
                return false;
            };
            return self.data_len >= T::required_len()
                && check_tag9(&prefix, T::DISC, T::VERSION, &id, T::SCHEMA_EPOCH).is_ok();
        }
        // The untyped snapshot stores bytes 2..4 in flags.
        let (epoch, id) = if T::PACKED_EPOCH {
            let mut id = [0; 8];
            id[..2].copy_from_slice(&self.flags.to_le_bytes());
            id[2..].copy_from_slice(&self.layout_id[..6]);
            (u32::from(self.version >> 6), id)
        } else if T::EPOCH8 {
            let [epoch, first] = self.flags.to_le_bytes();
            let mut id = [first; 8];
            id[1..].copy_from_slice(&self.layout_id[..7]);
            (u32::from(epoch), id)
        } else if T::EPOCH16 {
            (u32::from(self.flags), self.layout_id)
        } else {
            (self.schema_epoch, self.layout_id)
        };
        let schema_epoch = effective_schema_epoch(epoch);
        self.disc == T::DISC
            && (if T::PACKED_EPOCH {
                self.version & 0x3f
            } else {
                self.version
            }) == T::VERSION
            && id == T::LAYOUT_ID
            && schema_epoch == T::SCHEMA_EPOCH
            && self.data_len >= T::required_len()
    }

    /// Length of the account body after the Hopper header.
    #[inline(always)]
    pub const fn body_len(&self) -> usize {
        self.data_len.saturating_sub(HopperHeader::SIZE)
    }

    /// Whether the account contains bytes beyond a given absolute offset.
    #[inline(always)]
    pub const fn has_bytes_after(&self, offset: usize) -> bool {
        self.data_len > offset
    }
}

/// A layout whose accounts are always one size.
///
/// `#[account(init, payer = ..)]` allocates [`SPACE`](Self::SPACE) bytes when
/// the field states no `space`. `#[hopper::state]` implements this for a
/// layout with no tail. A layout that ends in a tail has no single size, so
/// it does not implement the trait and its `init` fields state `space`.
#[diagnostic::on_unimplemented(
    message = "`{Self}` has no fixed account size",
    label = "`init` cannot choose how many bytes to allocate for this type",
    note = "state the size on the field: `#[account(init, payer = .., space = <bytes>)]`"
)]
pub trait FixedSpace {
    /// Bytes to allocate for a fresh account of this layout.
    const SPACE: usize;
}

// ══════════════════════════════════════════════════════════════════════
//  LayoutContract -- the central state contract trait
// ══════════════════════════════════════════════════════════════════════

/// A compile-time layout contract binding type identity to wire format.
///
/// Implementors declare their discriminator, version, layout fingerprint,
/// and wire size. The runtime uses these to validate accounts before granting
/// typed access via `overlay` or `load`.
///
/// # Wire format (Hopper account header)
///
/// ```text
/// byte 0   : discriminator (u8)
/// byte 1   : version (u8)
/// bytes 2-3: flags (u16 LE)
/// bytes 4-11: layout_id (first 8 bytes of SHA-256 fingerprint)
/// bytes 12-15: schema_epoch (u32 LE; zero is accepted as legacy epoch 1)
/// ```
///
/// # Example
///
/// ```ignore
/// impl LayoutContract for Vault {
///     const DISC: u8 = 1;
///     const VERSION: u8 = 1;
///     const LAYOUT_ID: [u8; 8] = compute_layout_id("Vault", 1, "authority:[u8;32]:32,balance:LeU64:8,");
///     const SIZE: usize = 16 + 32 + 8; // header + fields
/// }
/// ```
pub trait LayoutContract: Sized + Copy + FieldMap {
    /// Account type discriminator (byte 0 of data).
    const DISC: u8;

    /// Schema version for this layout (byte 1 of data).
    const VERSION: u8;

    /// First 8 bytes of the deterministic layout fingerprint.
    /// Computed from `SHA-256("hopper:v1:" + name + ":" + version + ":" + field_spec)`.
    const LAYOUT_ID: [u8; 8];

    /// Total wire size in bytes (including the 16-byte header).
    const SIZE: usize;

    /// Byte offset where the typed projection begins.
    ///
    /// Body-only runtime layouts keep the default `HopperHeader::SIZE`, while
    /// header-inclusive layouts set this to `0` so `AccountView::load()`
    /// projects the full account struct.
    const TYPE_OFFSET: usize = HopperHeader::SIZE;

    /// The seeds this layout declares its address derives from, or none.
    ///
    /// `#[hopper::state(seeds = [..])]` sets it to the layout's
    /// [`StoredSeeds::PARTS`]. Code that is generic over the layout reads it
    /// here to refuse a header write that would not store them.
    const SEED_PARTS: &'static [SeedPart] = &[];

    /// Whether two immutable words precede the fixed seed block.
    const PAIRED: bool = matches!(Self::SEED_PARTS.last(), Some(SeedPart::Paired));

    /// Header identity used only when the pair occupies sixteen bytes.
    const WIDE_PAIR_ID: [u8; 8] = wide_pair_id(Self::LAYOUT_ID);

    /// Where the stored seeds and the bump sit: account-absolute offset and
    /// length. `(0, 0)` for a layout that declares none.
    const SEED_BLOCK: (usize, usize) = (0, 0);

    /// Whether accounts of this layout may store a bump that is not the
    /// canonical one: a layout that declares seeds and says `any_bump`. A
    /// migration does not carry such accounts into a layout that promises
    /// one account per set of seeds.
    const SEEDS_ANY_BUMP: bool = false;

    /// Whether the seed block of a [`Self::TAG0`] layout keeps the bump
    /// creation was signed with, in the byte before the final tag. Such an
    /// account can sign for its own address. A layout with a leading
    /// header keeps its bump whatever this says.
    const KEEPS_BUMP: bool = false;

    /// Lengths an account of this layout has after a later revision
    /// added fields before its final tag, one length a revision, shortest
    /// first. The length names the revision and nothing is stored for
    /// it. The tag is the last byte at each. Empty for a layout with one
    /// revision, which takes its exact length.
    ///
    /// Only a [`Self::TAG0`] layout that declares its seeds and pairs
    /// none has later revisions. `#[since(N)]` on a field fills this in.
    const LATER_LENGTHS: &'static [usize] = &[];

    /// Schema-evolution epoch expected in the Hopper header.
    ///
    /// Fresh accounts default to epoch 1. A stored header epoch of 0
    /// is treated as legacy epoch 1 for backwards compatibility, but
    /// non-default layout epochs must match exactly before typed access
    /// is granted.
    const SCHEMA_EPOCH: u32 = DEFAULT_SCHEMA_EPOCH;

    /// Whether [`Self::validate_header`] is the default one, which admits
    /// an account only when its discriminator, version and layout id are
    /// this layout's.
    ///
    /// Two such layouts with the same ID offset and distinct identities never
    /// describe the same account, so `#[derive(Accounts)]` leaves out the
    /// alias comparison between two writable roles typed with them.
    /// `#[hopper::state]` and the layout macros set it. An implementation
    /// that overrides `validate_header` must leave it `false`.
    const HEADER_IDENTITY: bool = false;

    /// Fixed layouts with the schema epoch in bytes 2..4.
    const EPOCH16: bool = false;

    /// Fixed layouts with the epoch at byte two and the fingerprint at byte three.
    const EPOCH8: bool = false;

    /// Version in the low six bits of byte one, initial epoch in the high two.
    const PACKED_EPOCH: bool = false;

    /// Byte zero stores a three-bit discriminator, three-bit version and two-bit epoch.
    const TAG9: bool = false;

    /// No header bytes lead the account and the fingerprint is not
    /// stored. Set together with [`Self::TAG9`], whose tag rules apply.
    /// A layout with no declared seeds stores no tag at all: its `#[bump]`
    /// byte comes first and its address, derived from a [`bound_seed`], is
    /// the whole identity. A layout that declares its seeds stores no
    /// bump: its tag, six bits of the fingerprint, is the final byte, so a
    /// cut and zero growth removes it, and the exact length is required.
    const TAG0: bool = false;

    /// The first fixed PDA word includes the layout ID. Stored seeds let
    /// an independent reader replay the full derivation with just a bump.
    const BOUND_ORIGIN: bool = false;

    /// Number of reserved bytes at the end of the layout. Reserved bytes
    /// provide forward-compatible padding that future versions can claim
    /// without a realloc.
    const RESERVED_BYTES: usize = 0;

    /// Byte offset where an extension region begins, if the layout supports one.
    /// Extension regions allow appending variable-length data beyond the fixed
    /// layout without breaking existing readers.
    const EXTENSION_OFFSET: Option<usize> = None;

    /// Validate a raw data slice against this contract.
    ///
    /// Returns `Ok(())` if the discriminator, version, layout_id, schema
    /// epoch, and required length all match. This is the canonical "is this
    /// account what I think it is?" check.
    #[inline(always)]
    fn validate_header(data: &[u8]) -> ProgramResult {
        if Self::TAG0 && !Self::PAIRED {
            return check_tag0::<Self>(data);
        }
        if data.len() < Self::required_len() {
            return ProgramError::err_data_too_small();
        }
        if Self::TAG0 {
            return check_tag0::<Self>(data);
        }
        if Self::TAG9 {
            return check_tag9(
                data,
                Self::DISC,
                Self::VERSION,
                &tag9_identity::<Self>(data.len())?,
                Self::SCHEMA_EPOCH,
            );
        }
        if Self::PACKED_EPOCH {
            return check_packed_header(
                data,
                Self::DISC,
                Self::VERSION,
                &Self::LAYOUT_ID,
                Self::SCHEMA_EPOCH,
            );
        }
        if Self::EPOCH8 {
            return check_header11(
                data,
                Self::DISC,
                Self::VERSION,
                &Self::LAYOUT_ID,
                Self::SCHEMA_EPOCH,
            );
        }
        if Self::EPOCH16 {
            return check_header12(
                data,
                Self::DISC,
                Self::VERSION,
                &Self::LAYOUT_ID,
                Self::SCHEMA_EPOCH,
            );
        }
        // The discriminator and version occupy the first two consecutive bytes.
        if data.first_chunk::<2>() != Some(&[Self::DISC, Self::VERSION]) {
            return ProgramError::err_invalid_data();
        }
        if let Some(id) = read_layout_id(data) {
            if *id != Self::LAYOUT_ID {
                return ProgramError::err_invalid_data();
            }
        } else {
            return ProgramError::err_data_too_small();
        }
        match read_schema_epoch(data) {
            Some(stored) if effective_schema_epoch(stored) == Self::SCHEMA_EPOCH => {}
            Some(_) => return ProgramError::err_invalid_data(),
            None => return ProgramError::err_data_too_small(),
        }
        Ok(())
    }

    /// Byte length required to project this typed view safely.
    #[inline(always)]
    fn projected_len() -> usize {
        Self::TYPE_OFFSET + core::mem::size_of::<Self>()
    }

    /// Minimum account data length required by both the wire contract and projection shape.
    #[inline(always)]
    fn required_len() -> usize {
        if Self::SIZE > Self::projected_len() {
            Self::SIZE
        } else {
            Self::projected_len()
        }
    }

    /// Lightweight boolean validation helper for foreign readers and tools.
    #[inline(always)]
    fn validate(data: &[u8]) -> bool {
        Self::validate_header(data).is_ok()
    }

    /// Check only the discriminator (fast path for dispatch).
    #[inline(always)]
    fn check_disc(data: &[u8]) -> ProgramResult {
        if Self::TAG0 {
            return check_tag0::<Self>(data);
        }
        let disc = if Self::TAG9 && Self::DISC != SEEDED_DISC {
            data.first().map(|tag| tag & 7)
        } else {
            read_disc(data)
        };
        match disc {
            Some(d) if d == Self::DISC => Ok(()),
            _ => ProgramError::err_invalid_data(),
        }
    }

    /// Check only the version (for migration gates).
    #[inline(always)]
    fn check_version(data: &[u8]) -> ProgramResult {
        if Self::TAG0 {
            return check_tag0::<Self>(data);
        }
        let version = if Self::TAG9 && Self::DISC == SEEDED_DISC {
            (data.first() == Some(&SEEDED_DISC)).then_some(1)
        } else if Self::TAG9 {
            data.first().map(|tag| (tag >> 3) & 7)
        } else if Self::PACKED_EPOCH {
            read_version(data).map(|byte| byte & 0x3f)
        } else {
            read_version(data)
        };
        match version {
            Some(v) if v == Self::VERSION => Ok(()),
            _ => ProgramError::err_invalid_data(),
        }
    }

    /// Check whether a given version is compatible with this layout.
    ///
    /// The default implementation accepts only the exact version, but
    /// implementors can override this to accept older versions for
    /// backward-compatible migration.
    #[inline(always)]
    fn compatible(version: u8) -> bool {
        version == Self::VERSION
    }

    /// Check whether the account data contains an extension region
    /// (data beyond the fixed layout boundary).
    #[inline(always)]
    fn has_extension_region(data: &[u8]) -> bool {
        match Self::EXTENSION_OFFSET {
            Some(offset) => data.len() > offset,
            None => false,
        }
    }

    /// Build a `LayoutInfo` snapshot from this contract's compile-time constants.
    #[inline(always)]
    fn layout_info_static() -> LayoutInfo {
        LayoutInfo {
            disc: Self::DISC,
            version: Self::VERSION,
            flags: 0,
            layout_id: Self::LAYOUT_ID,
            schema_epoch: Self::SCHEMA_EPOCH,
            data_len: Self::required_len(),
        }
    }

    /// Compile-time field metadata for this layout.
    #[inline(always)]
    fn fields() -> &'static [FieldInfo] {
        Self::FIELDS
    }
}

/// Read the discriminator from account data (byte 0).
#[inline(always)]
pub fn read_disc(data: &[u8]) -> Option<u8> {
    data.first().copied()
}

/// Read the version from account data (byte 1).
#[inline(always)]
pub fn read_version(data: &[u8]) -> Option<u8> {
    if data.len() < 2 {
        None
    } else {
        Some(data[1])
    }
}

/// Read the 8-byte layout_id from account data (bytes 4..12).
#[inline(always)]
pub fn read_layout_id(data: &[u8]) -> Option<&[u8; 8]> {
    if data.len() < 12 {
        None
    } else {
        // SAFETY: bounds checked above, alignment is 1 for [u8; 8].
        Some(unsafe { &*(data.as_ptr().add(4) as *const [u8; 8]) })
    }
}

/// Read the flags from account data (bytes 2..4) as u16 LE.
#[inline(always)]
pub fn read_flags(data: &[u8]) -> Option<u16> {
    if data.len() < 4 {
        None
    } else {
        let bytes = [data[2], data[3]];
        Some(u16::from_le_bytes(bytes))
    }
}

/// Default schema-evolution epoch written by `init_header`.
///
/// Accounts initialized before schema epochs had the epoch region
/// zeroed, so `0` is treated as "legacy, equivalent to 1" by the
/// runtime checks that compare against an `AccountLayout::SCHEMA_EPOCH`.
/// Freshly-initialised accounts now carry `1` so migrations can bump
/// monotonically without any lookback.
pub const DEFAULT_SCHEMA_EPOCH: u32 = 1;

/// Convert a stored header epoch into the effective value used by
/// runtime validation. Epoch 0 is legacy pre-epoch Hopper data and is
/// treated as epoch 1 only for default-epoch layouts.
#[inline(always)]
pub const fn effective_schema_epoch(stored: u32) -> u32 {
    if stored == 0 {
        DEFAULT_SCHEMA_EPOCH
    } else {
        stored
    }
}

/// The packed tag and all eight fingerprint bytes.
pub const TAG9_HEADER_LEN: usize = 9;

/// Nothing before the first field.
pub const TAG0_HEADER_LEN: usize = 0;

/// The final tag of a layout that declares its seeds: the high bit, which
/// no packed tag and no reserved byte sets, and six bits of the
/// fingerprint the account does not store.
#[inline(always)]
pub const fn seeded_tag(id: [u8; 8]) -> u8 {
    0x80 | (id[0] & 0x3f)
}

/// A constant seed followed by `T`'s fingerprint. An address derived
/// from it exists only for this exact layout, so a program whose layout
/// changed derives other addresses and refuses the accounts it left.
pub const fn bound_seed<T: LayoutContract, const N: usize, const M: usize>(
    word: [u8; N],
) -> [u8; M] {
    assert!(
        M == N + 8,
        "a bound seed is the word and eight fingerprint bytes"
    );
    assert!(M <= 32, "a seed is at most 32 bytes");
    let mut out = [0u8; M];
    let mut i = 0;
    while i < N {
        out[i] = word[i];
        i += 1;
    }
    let mut j = 0;
    while j < 8 {
        out[N + j] = T::LAYOUT_ID[j];
        j += 1;
    }
    out
}

/// The final tag of `T` at this account length. Only a layout that
/// declares its seeds stores one.
#[inline(always)]
fn final_tag<T: LayoutContract>(len: usize) -> Result<u8, ProgramError> {
    if T::VERSION != 1 || T::SCHEMA_EPOCH != 1 {
        return Err(ProgramError::InvalidAccountData);
    }
    Ok(seeded_tag(tag9_identity::<T>(len)?))
}

/// Whether `len` is the length of a later revision of `T`.
#[inline(always)]
pub fn later_length<T: LayoutContract>(len: usize) -> bool {
    let mut i = 0;
    while i < T::LATER_LENGTHS.len() {
        if len == T::LATER_LENGTHS[i] {
            return true;
        }
        i += 1;
    }
    false
}

/// Where a final-tag layout that keeps its bump stores it, in an account
/// `len` bytes long: the byte before the tag of the first revision. Later
/// revisions add their fields behind it, so it stays there.
#[inline(always)]
pub(crate) fn kept_bump_at<T: LayoutContract>(len: usize) -> usize {
    if T::PAIRED || T::LATER_LENGTHS.is_empty() {
        len.wrapping_sub(2)
    } else {
        T::SIZE.wrapping_sub(2)
    }
}

/// Validate the stored bytes of a headerless account. A bound layout
/// also needs the address check performed by the context.
#[inline(always)]
pub fn check_tag0<T: LayoutContract>(data: &[u8]) -> ProgramResult {
    if T::SEED_PARTS.is_empty() {
        // Nothing stored is read but the length, which is the layout's
        // own. The address proves the rest: every field of such a type
        // hashes it under a seed that holds the fingerprint, with the
        // bump the account keeps.
        return if data.len() == T::SIZE {
            Ok(())
        } else if data.len() < T::SIZE {
            ProgramError::err_data_too_small()
        } else {
            ProgramError::err_invalid_data()
        };
    }
    // The tag closes the account, so the length is part of the check.
    let len = data.len();
    if !T::PAIRED && T::LATER_LENGTHS.is_empty() {
        // One length test on the path that passes puts the tag at a
        // constant offset.
        if len != T::SIZE {
            return if len < T::SIZE {
                ProgramError::err_data_too_small()
            } else {
                ProgramError::err_invalid_data()
            };
        }
        if data.get(T::SIZE.wrapping_sub(1)) != Some(&seeded_tag(T::LAYOUT_ID)) {
            return ProgramError::err_invalid_data();
        }
    } else if !T::PAIRED {
        // The length of any revision. The tag is the last byte at each,
        // so a byte added or cut by anything but growth takes it away.
        if len != T::SIZE && !later_length::<T>(len) {
            return if len < T::SIZE {
                ProgramError::err_data_too_small()
            } else {
                ProgramError::err_invalid_data()
            };
        }
        if data.get(len.wrapping_sub(1)) != Some(&seeded_tag(T::LAYOUT_ID)) {
            return ProgramError::err_invalid_data();
        }
    } else {
        let tag = final_tag::<T>(len)?;
        if data.last() != Some(&tag) {
            return ProgramError::err_invalid_data();
        }
    }
    if T::KEEPS_BUMP && !matches!(data.get(kept_bump_at::<T>(len)), Some(1..=255)) {
        return Err(ProgramError::InvalidSeeds);
    }
    Ok(())
}

#[cfg(kani)]
#[kani::proof]
fn kept_bump_requires_both_the_tag_and_a_nonzero_bump() {
    #[derive(Clone, Copy)]
    struct Ticket;
    impl crate::field_map::FieldMap for Ticket {
        const FIELDS: &'static [crate::field_map::FieldInfo] = &[];
    }
    impl LayoutContract for Ticket {
        const DISC: u8 = SEEDED_DISC;
        const VERSION: u8 = 1;
        const LAYOUT_ID: [u8; 8] = [0x6b; 8];
        const SIZE: usize = 3;
        const TAG9: bool = true;
        const TAG0: bool = true;
        const KEEPS_BUMP: bool = true;
        const SEED_PARTS: &'static [SeedPart] = &[SeedPart::Stored { offset: 0, len: 1 }];
        const SEED_BLOCK: (usize, usize) = (0, 3);
    }
    let data: [u8; 4] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= data.len());
    let expected = if len < 3 {
        Err(ProgramError::AccountDataTooSmall)
    } else if len != 3 || data[2] != 0xab {
        Err(ProgramError::InvalidAccountData)
    } else if data[1] == 0 {
        Err(ProgramError::InvalidSeeds)
    } else {
        Ok(())
    };
    assert_eq!(check_tag0::<Ticket>(&data[..len]), expected);
}

#[cfg(kani)]
#[kani::proof]
fn a_later_revision_is_taken_at_its_length_with_the_tag_last() {
    #[derive(Clone, Copy)]
    struct Ticket;
    impl crate::field_map::FieldMap for Ticket {
        const FIELDS: &'static [crate::field_map::FieldInfo] = &[];
    }
    impl LayoutContract for Ticket {
        const DISC: u8 = SEEDED_DISC;
        const VERSION: u8 = 1;
        const LAYOUT_ID: [u8; 8] = [0x6b; 8];
        const SIZE: usize = 3;
        const TAG9: bool = true;
        const TAG0: bool = true;
        const KEEPS_BUMP: bool = true;
        const SEED_PARTS: &'static [SeedPart] = &[SeedPart::Stored { offset: 0, len: 1 }];
        const SEED_BLOCK: (usize, usize) = (0, 3);
        const LATER_LENGTHS: &'static [usize] = &[5, 6];
    }
    // The bump stays at byte one, where the first revision put it, and
    // the tag is the last byte at each of the three lengths.
    let data: [u8; 7] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= data.len());
    let expected = if len < 3 {
        Err(ProgramError::AccountDataTooSmall)
    } else if !(len == 3 || len == 5 || len == 6) || data[len - 1] != 0xab {
        Err(ProgramError::InvalidAccountData)
    } else if data[1] == 0 {
        Err(ProgramError::InvalidSeeds)
    } else {
        Ok(())
    };
    assert_eq!(check_tag0::<Ticket>(&data[..len]), expected);

    // Creation at the length of any revision closes the account with
    // the tag.
    let mut fresh = [0u8; 7];
    let at: usize = kani::any();
    kani::assume(at == 3 || at == 5 || at == 6);
    assert!(write_tag9::<Ticket>(&mut fresh[..at]).is_ok());
    fresh[1] = 7;
    assert!(check_tag0::<Ticket>(&fresh[..at]).is_ok());
}

#[inline(always)]
const fn valid_tag9(disc: u8, version: u8, epoch: u32) -> bool {
    disc != 0
        && disc < 8
        && version < 8
        && epoch == 1
        && (disc | version << 3 | 0x40) != SEEDED_DISC
}

#[inline(always)]
pub(crate) fn write_tag9<T: LayoutContract>(data: &mut [u8]) -> ProgramResult {
    if T::TAG0 {
        if T::SEED_PARTS.is_empty() {
            // Nothing to stamp: the bump write that follows leads.
            return if valid_tag9(T::DISC, T::VERSION, T::SCHEMA_EPOCH) {
                Ok(())
            } else {
                ProgramError::err_invalid_data()
            };
        }
        if !SEEDED_DISC_RESERVED || T::DISC != SEEDED_DISC {
            return ProgramError::err_invalid_data();
        }
        let tag = final_tag::<T>(data.len())?;
        // Created at the length of a later revision, the account closes
        // with the tag behind the fields that revision adds, which the
        // allocation left zero.
        let at = if !T::PAIRED && later_length::<T>(data.len()) {
            data.len() - 1
        } else {
            seed_block_end::<T>() + seed_shift::<T>(data.len())
        };
        let Some(last) = data.get_mut(at) else {
            return ProgramError::err_data_too_small();
        };
        *last = tag;
        return Ok(());
    }
    let id = tag9_identity::<T>(data.len())?;
    let Some(h) = data.first_chunk_mut::<TAG9_HEADER_LEN>() else {
        return ProgramError::err_data_too_small();
    };
    h[0] = if T::SEED_PARTS.is_empty() {
        if !valid_tag9(T::DISC, T::VERSION, T::SCHEMA_EPOCH) {
            return ProgramError::err_invalid_data();
        }
        T::DISC | T::VERSION << 3 | 0x40
    } else {
        if !SEEDED_DISC_RESERVED
            || T::DISC != SEEDED_DISC
            || T::VERSION != 1
            || T::SCHEMA_EPOCH != 1
        {
            return ProgramError::err_invalid_data();
        }
        SEEDED_DISC
    };
    h[1..].copy_from_slice(&id);
    Ok(())
}

/// Validate the packed tag. Only unseeded accounts admit the epoch-zero alias.
/// The reserved seed tag identifies exactly version one at epoch one.
#[inline(always)]
pub fn check_tag9(
    data: &[u8],
    disc: u8,
    version: u8,
    layout_id: &[u8; 8],
    epoch: u32,
) -> ProgramResult {
    let Some(h) = data.first_chunk::<TAG9_HEADER_LEN>() else {
        return ProgramError::err_data_too_small();
    };
    // Only the exact reserved byte proves this came from a seeded layout.
    // Masking off the epoch here would admit compact accounts with tag 0x1d.
    let matches = if disc == SEEDED_DISC {
        SEEDED_DISC_RESERVED && version == 1 && epoch == 1 && h[0] == SEEDED_DISC
    } else {
        valid_tag9(disc, version, epoch) && h[0] & !0x40 == (disc | version << 3)
    };
    if !matches || h[1..] != *layout_id {
        return ProgramError::err_invalid_data();
    }
    Ok(())
}

#[cfg(kani)]
#[kani::proof]
fn tag9_checks_each_component() {
    let data: [u8; 10] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= data.len());
    let disc: u8 = kani::any();
    let version: u8 = kani::any();
    let epoch: u32 = kani::any();
    let id: [u8; 8] = kani::any();
    let result = check_tag9(&data[..len], disc, version, &id, epoch);
    if len < 9 {
        assert_eq!(result, Err(ProgramError::AccountDataTooSmall));
    } else if disc == SEEDED_DISC {
        let valid = SEEDED_DISC_RESERVED
            && data[0] == 0x5d
            && version == 1
            && epoch == 1
            && data[1..9] == id;
        assert_eq!(
            result,
            if valid {
                Ok(())
            } else {
                Err(ProgramError::InvalidAccountData)
            }
        );
    } else if disc == 0
        || disc != data[0] & 7
        || version != (data[0] >> 3) & 7
        || (disc == 5 && version == 3)
        || data[0] >> 6 > 1
        || epoch != 1
        || data[1..9] != id
    {
        assert_eq!(result, Err(ProgramError::InvalidAccountData));
    } else {
        assert_eq!(result, Ok(()));
    }
}

/// Discriminator, version and epoch, then the complete layout ID.
pub const PACKED_HEADER_LEN: usize = 10;

#[inline(always)]
pub(crate) fn write_packed<T: LayoutContract>(data: &mut [u8]) -> ProgramResult {
    let Some(h) = data.first_chunk_mut::<PACKED_HEADER_LEN>() else {
        return ProgramError::err_data_too_small();
    };
    if T::VERSION >= 64 || T::SCHEMA_EPOCH != 1 {
        return ProgramError::err_invalid_data();
    }
    h[..2].copy_from_slice(&[T::DISC, T::VERSION | 0x40]);
    h[2..].copy_from_slice(&T::LAYOUT_ID);
    Ok(())
}

/// Check the tag and version while accepting the two encodings of epoch one.
#[inline(always)]
pub fn check_packed_header(
    data: &[u8],
    disc: u8,
    version: u8,
    layout_id: &[u8; 8],
    schema_epoch: u32,
) -> ProgramResult {
    let Some(h) = data.first_chunk::<PACKED_HEADER_LEN>() else {
        return ProgramError::err_data_too_small();
    };
    // Ignore only the difference between the legacy epoch zero and one.
    let prefix = u16::from_le(crate::read_unaligned_value::<u16>(h, 0)?);
    if version >= 64
        || schema_epoch != 1
        || prefix & !0x4000 != u16::from_le_bytes([disc, version])
        || h[2..] != *layout_id
    {
        return ProgramError::err_invalid_data();
    }
    Ok(())
}

#[cfg(kani)]
#[kani::proof]
fn packed_header_checks_each_component() {
    let data: [u8; 11] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= data.len());
    let disc: u8 = kani::any();
    let version: u8 = kani::any();
    let schema_epoch: u32 = kani::any();
    let id: [u8; 8] = kani::any();
    let result = check_packed_header(&data[..len], disc, version, &id, schema_epoch);
    let fingerprint = [
        data[2], data[3], data[4], data[5], data[6], data[7], data[8], data[9],
    ];
    if len < 10 {
        assert_eq!(result, Err(ProgramError::AccountDataTooSmall));
    } else if data[0] != disc
        || data[1] & 63 != version
        || data[1] >> 6 > 1
        || schema_epoch != 1
        || fingerprint != id
    {
        assert_eq!(result, Err(ProgramError::InvalidAccountData));
    } else {
        assert!(result.is_ok());
    }
}

/// Length of the fixed header with one byte for the initial schema epoch.
pub const EPOCH8_HEADER_LEN: usize = 11;

#[inline(always)]
pub(crate) fn write_epoch8<T: LayoutContract>(data: &mut [u8]) -> ProgramResult {
    let Some(h) = data.first_chunk_mut::<EPOCH8_HEADER_LEN>() else {
        return ProgramError::err_data_too_small();
    };
    if T::SCHEMA_EPOCH == 0 {
        return ProgramError::err_invalid_data();
    }
    let epoch = u8::try_from(T::SCHEMA_EPOCH).map_err(|_| ProgramError::InvalidAccountData)?;
    // Byte three is the same in both stores. Neither touches the body.
    h[..4].copy_from_slice(&[T::DISC, T::VERSION, epoch, T::LAYOUT_ID[0]]);
    // Keep LLVM from splitting the prefix into a byte and a halfword.
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::Release);
    h[3..11].copy_from_slice(&T::LAYOUT_ID);
    Ok(())
}

/// Validate the identity encoded by a fixed 11-byte header.
#[inline(always)]
pub fn check_header11(
    data: &[u8],
    disc: u8,
    version: u8,
    layout_id: &[u8; 8],
    schema_epoch: u32,
) -> ProgramResult {
    let Some(h) = data.first_chunk::<EPOCH8_HEADER_LEN>() else {
        return ProgramError::err_data_too_small();
    };
    if h[..2] != [disc, version]
        || h[3..11] != *layout_id
        || effective_schema_epoch(h[2] as u32) != schema_epoch
    {
        return ProgramError::err_invalid_data();
    }
    Ok(())
}

#[cfg(kani)]
#[kani::proof]
fn header11_checks_all_identity_bytes() {
    let data: [u8; 12] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= data.len());
    let disc: u8 = kani::any();
    let version: u8 = kani::any();
    let id: [u8; 8] = kani::any();
    let result = check_header11(&data[..len], disc, version, &id, 1);
    let fingerprint = [
        data[3], data[4], data[5], data[6], data[7], data[8], data[9], data[10],
    ];
    if len < 11 {
        assert_eq!(result, Err(ProgramError::AccountDataTooSmall));
    } else if data[0] != disc || data[1] != version || data[2] > 1 || fingerprint != id {
        assert_eq!(result, Err(ProgramError::InvalidAccountData));
    } else {
        assert!(result.is_ok());
    }
}

/// A fixed account can store a 16-bit schema epoch in the old flag word.
pub const EPOCH16_HEADER_LEN: usize = 12;

#[inline(always)]
pub(crate) fn write_epoch16<T: LayoutContract>(data: &mut [u8]) -> ProgramResult {
    let Some(h) = data.first_chunk_mut::<EPOCH16_HEADER_LEN>() else {
        return ProgramError::err_data_too_small();
    };
    if T::SCHEMA_EPOCH == 0 {
        return ProgramError::err_invalid_data();
    }
    let epoch = u16::try_from(T::SCHEMA_EPOCH).map_err(|_| ProgramError::InvalidAccountData)?;
    h[0] = T::DISC;
    h[1] = T::VERSION;
    h[2..4].copy_from_slice(&epoch.to_le_bytes());
    h[4..12].copy_from_slice(&T::LAYOUT_ID);
    Ok(())
}

/// Check the complete identity of a fixed header. Callers check the body size.
#[inline(always)]
pub fn check_header12(
    data: &[u8],
    disc: u8,
    version: u8,
    layout_id: &[u8; 8],
    schema_epoch: u32,
) -> ProgramResult {
    let Some(h) = data.first_chunk::<EPOCH16_HEADER_LEN>() else {
        return ProgramError::err_data_too_small();
    };
    let epoch = u16::from_le_bytes([h[2], h[3]]) as u32;
    if h[..2] != [disc, version]
        || h[4..12] != *layout_id
        || effective_schema_epoch(epoch) != schema_epoch
    {
        return ProgramError::err_invalid_data();
    }
    Ok(())
}

#[cfg(kani)]
#[kani::proof]
fn header12_checks_all_identity_bytes() {
    let data: [u8; 13] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= data.len());
    let disc: u8 = kani::any();
    let version: u8 = kani::any();
    let id: [u8; 8] = kani::any();
    let result = check_header12(&data[..len], disc, version, &id, 1);
    let fingerprint = [
        data[4], data[5], data[6], data[7], data[8], data[9], data[10], data[11],
    ];
    if len < 12 {
        assert_eq!(result, Err(ProgramError::AccountDataTooSmall));
    } else if data[0] != disc
        || data[1] != version
        || data[2] > 1
        || data[3] != 0
        || fingerprint != id
    {
        assert_eq!(result, Err(ProgramError::InvalidAccountData));
    } else {
        assert!(result.is_ok());
    }
}

/// Read the stored epoch of a typed account before applying migration rules.
#[inline(always)]
pub fn read_layout_epoch<T: LayoutContract>(data: &[u8]) -> Option<u32> {
    if T::TAG0 {
        return data.first().map(|_| DEFAULT_SCHEMA_EPOCH);
    }
    if T::TAG9 {
        Some(u32::from(data.first_chunk::<TAG9_HEADER_LEN>()?[0] >> 6))
    } else if T::PACKED_EPOCH {
        let h = data.first_chunk::<PACKED_HEADER_LEN>()?;
        Some(u32::from(h[1] >> 6))
    } else if T::EPOCH8 {
        let h = data.first_chunk::<EPOCH8_HEADER_LEN>()?;
        Some(u32::from(h[2]))
    } else if T::EPOCH16 {
        let h = data.first_chunk::<EPOCH16_HEADER_LEN>()?;
        Some(u16::from_le_bytes([h[2], h[3]]) as u32)
    } else {
        read_schema_epoch(data)
    }
}

/// Write a complete Hopper header to the beginning of `data`.
///
/// Writes disc, version, flags (zeroed), layout_id, and the
/// audit-added `schema_epoch = 1` (bytes 12..16).
/// Returns `Err` if `data` is shorter than 16 bytes.
#[inline(always)]
pub fn write_header(data: &mut [u8], disc: u8, version: u8, layout_id: &[u8; 8]) -> ProgramResult {
    write_header_with_epoch(data, disc, version, layout_id, DEFAULT_SCHEMA_EPOCH)
}

/// Write a Hopper header with a caller-specified schema epoch.
///
/// Used by migration helpers that need to stamp a new epoch while
/// preserving `disc`/`version`/`layout_id`. Regular account creation
/// should go through [`write_header`] (which defaults the epoch to
/// `1`) or [`init_header`].
#[inline(always)]
pub fn write_header_with_epoch(
    data: &mut [u8],
    disc: u8,
    version: u8,
    layout_id: &[u8; 8],
    schema_epoch: u32,
) -> ProgramResult {
    if data.len() < 16 {
        return Err(ProgramError::AccountDataTooSmall);
    }
    data[0] = disc;
    data[1] = version;
    data[2] = 0;
    data[3] = 0;
    data[4..12].copy_from_slice(layout_id);
    data[12..16].copy_from_slice(&schema_epoch.to_le_bytes());
    Ok(())
}

/// Read the `schema_epoch` field from an already-written header.
///
/// Returns `None` if `data` is too short. Returns the stored value
/// verbatim, callers that want the "0 means legacy" compatibility
/// rule should apply it themselves:
///
/// ```ignore
/// let stored = read_schema_epoch(data)?;
/// let effective = if stored == 0 { DEFAULT_SCHEMA_EPOCH } else { stored };
/// ```
#[inline(always)]
pub fn read_schema_epoch(data: &[u8]) -> Option<u32> {
    if data.len() < 16 {
        return None;
    }
    Some(u32::from_le_bytes([data[12], data[13], data[14], data[15]]))
}

/// Initialize an account's header from a layout contract type.
///
/// Convenience wrapper that pulls disc, version, layout_id, and
/// schema_epoch from the type.
#[inline(always)]
pub fn init_header<T: LayoutContract>(data: &mut [u8]) -> ProgramResult {
    // A layout that declares its seeds gets its header from `init`, which
    // stores them. Stamping one here would make an account at any address
    // look like one created at them.
    if !T::SEED_PARTS.is_empty() {
        return Err(ProgramError::InvalidSeeds);
    }
    if T::TAG9 {
        return write_tag9::<T>(data);
    }
    if T::PACKED_EPOCH {
        return write_packed::<T>(data);
    }
    if T::EPOCH8 {
        return write_epoch8::<T>(data);
    }
    if T::EPOCH16 {
        return write_epoch16::<T>(data);
    }
    write_header_with_epoch(data, T::DISC, T::VERSION, &T::LAYOUT_ID, T::SCHEMA_EPOCH)
}

#[cfg(test)]
mod stored_seeds_tests {
    use super::*;
    use crate::account::AccountView;
    use hopper_native::{
        AccountView as NativeAccountView, Address as NativeAddress, RuntimeAccount, NOT_BORROWED,
    };

    /// `["tally", owner: 32 bytes at 16, id: 8 bytes at 48]`, bump at 56.
    #[derive(Clone, Copy)]
    struct Tally;

    impl crate::field_map::FieldMap for Tally {
        const FIELDS: &'static [crate::field_map::FieldInfo] = &[];
    }

    impl LayoutContract for Tally {
        const DISC: u8 = SEEDED_DISC;
        const VERSION: u8 = 1;
        const LAYOUT_ID: [u8; 8] = [0x7a; 8];
        const SIZE: usize = 57;
        const SEED_PARTS: &'static [SeedPart] = <Tally as StoredSeeds>::PARTS;
        const SEED_BLOCK: (usize, usize) = (16, 41);
    }

    // SAFETY: a 41-byte block of alignment 1 whose stored parts are its
    // first 40 bytes and whose last byte is the bump. The tests give every
    // account they read through it at least 57 bytes, or expect a refusal.
    unsafe impl StoredSeeds for Tally {
        type Seeds = [u8; 41];
        const SEEDS_OFFSET: usize = 16;
        const CANONICAL_BUMP: bool = true;
        const PARTS: &'static [SeedPart] = &[
            SeedPart::Fixed(b"tally"),
            SeedPart::Stored {
                offset: 16,
                len: 32,
            },
            SeedPart::Stored { offset: 48, len: 8 },
        ];
    }

    /// `Tally`'s seeds in an account that no header leads: the bump at 56
    /// and the final tag at 57.
    #[derive(Clone, Copy)]
    struct Keeper;

    impl crate::field_map::FieldMap for Keeper {
        const FIELDS: &'static [crate::field_map::FieldInfo] = &[];
    }

    impl LayoutContract for Keeper {
        const DISC: u8 = SEEDED_DISC;
        const VERSION: u8 = 1;
        const LAYOUT_ID: [u8; 8] = [0x6b; 8];
        const SIZE: usize = 58;
        const TAG9: bool = true;
        const TAG0: bool = true;
        const KEEPS_BUMP: bool = true;
        const SEED_PARTS: &'static [SeedPart] = <Tally as StoredSeeds>::PARTS;
        const SEED_BLOCK: (usize, usize) = (16, 42);
    }

    /// The same block with no bump kept: the final tag at 56.
    #[derive(Clone, Copy)]
    struct Closer;

    impl crate::field_map::FieldMap for Closer {
        const FIELDS: &'static [crate::field_map::FieldInfo] = &[];
    }

    impl LayoutContract for Closer {
        const DISC: u8 = SEEDED_DISC;
        const VERSION: u8 = 1;
        const LAYOUT_ID: [u8; 8] = [0x6b; 8];
        const SIZE: usize = 57;
        const TAG9: bool = true;
        const TAG0: bool = true;
        const SEED_PARTS: &'static [SeedPart] = <Tally as StoredSeeds>::PARTS;
        const SEED_BLOCK: (usize, usize) = (16, 41);
    }

    struct Plain;

    struct Host {
        // Words, so the record at the front is aligned.
        backing: std::vec::Vec<u64>,
    }

    impl Host {
        fn new(data: &[u8]) -> Self {
            let mut backing = std::vec![0u64; (RuntimeAccount::SIZE + data.len()).div_ceil(8)];
            let raw = backing.as_mut_ptr() as *mut RuntimeAccount;
            // SAFETY: the backing vector is aligned for the record and large
            // enough for it and the data that follows, and nothing else
            // points into it yet.
            unsafe {
                raw.write(RuntimeAccount {
                    borrow_state: NOT_BORROWED,
                    is_signer: 0,
                    is_writable: 1,
                    executable: 0,
                    resize_delta: 0,
                    address: NativeAddress::new_from_array([3; 32]),
                    owner: NativeAddress::new_from_array([4; 32]),
                    lamports: 1,
                    data_len: data.len() as u64,
                });
                core::ptr::copy_nonoverlapping(
                    data.as_ptr(),
                    (raw as *mut u8).add(RuntimeAccount::SIZE),
                    data.len(),
                );
            }
            Self { backing }
        }

        fn view(&mut self) -> AccountView<'_> {
            let raw = self.backing.as_mut_ptr() as *mut RuntimeAccount;
            // SAFETY: `raw` points at the record written in `new`, which
            // lives as long as `self`.
            AccountView::from_backend(unsafe { NativeAccountView::new_unchecked(raw) })
        }
    }

    #[test]
    fn the_compile_time_questions_have_the_obvious_answers() {
        const PARTS: &[SeedPart] = Tally::PARTS;
        // Both are usable where a constant is required.
        const _: () = assert!(seed_part_is_fixed(PARTS, 0, b"tally"));
        const _: () = assert!(seed_part_is_stored(PARTS, 1));
        assert!(!seed_part_is_fixed(PARTS, 0, b"tallx"));
        assert!(!seed_part_is_fixed(PARTS, 0, b"tall"));
        assert!(!seed_part_is_fixed(PARTS, 0, b"tally!"));
        assert!(!seed_part_is_fixed(PARTS, 1, b"tally"));
        assert!(!seed_part_is_fixed(PARTS, 3, b"tally"));
        assert!(!seed_part_is_stored(PARTS, 0));
        assert!(seed_part_is_stored(PARTS, 2));
        assert!(!seed_part_is_stored(PARTS, 3));
    }

    #[test]
    fn a_seed_is_written_where_the_layout_stores_it_and_nowhere_else() {
        let mut data = [0u8; 56];
        let owner = [7u8; 32];
        assert_eq!(write_stored_seed::<Tally>(&mut data, 1, &owner), Ok(()));
        assert_eq!(
            write_stored_seed::<Tally>(&mut data, 2, &9u64.to_le_bytes()),
            Ok(())
        );
        assert_eq!(&data[..16], &[0u8; 16]);
        assert_eq!(&data[16..48], &owner);
        assert_eq!(&data[48..56], &9u64.to_le_bytes());

        // A constant position, a position past the end, a seed of another
        // length, and an account too short for the field.
        assert_eq!(
            write_stored_seed::<Tally>(&mut data, 0, b"tally"),
            Err(ProgramError::InvalidSeeds)
        );
        assert_eq!(
            write_stored_seed::<Tally>(&mut data, 3, &owner),
            Err(ProgramError::InvalidSeeds)
        );
        assert_eq!(
            write_stored_seed::<Tally>(&mut data, 1, &owner[..31]),
            Err(ProgramError::InvalidSeeds)
        );
        assert_eq!(
            write_stored_seed::<Tally>(&mut data[..55], 2, &9u64.to_le_bytes()),
            Err(ProgramError::AccountDataTooSmall)
        );
    }

    #[test]
    fn a_given_seed_passes_only_when_it_is_the_stored_one() {
        let mut data = [0u8; 56];
        let owner = [7u8; 32];
        data[16..48].copy_from_slice(&owner);
        data[48..56].copy_from_slice(&9u64.to_le_bytes());
        let mut host = Host::new(&data);
        let view = host.view();

        assert_eq!(check_stored_seed::<Tally>(&view, 1, &owner), Ok(()));
        assert_eq!(
            check_stored_seed::<Tally>(&view, 2, &9u64.to_le_bytes()),
            Ok(())
        );
        for byte in [0, 7, 8, 15, 16, 23, 24, 31] {
            let mut other = owner;
            other[byte] ^= 1;
            assert_eq!(
                check_stored_seed::<Tally>(&view, 1, &other),
                Err(ProgramError::InvalidSeeds),
                "byte {byte}"
            );
        }
        assert_eq!(
            check_stored_seed::<Tally>(&view, 2, &10u64.to_le_bytes()),
            Err(ProgramError::InvalidSeeds)
        );
        // A prefix of the stored seed is not the stored seed.
        assert_eq!(
            check_stored_seed::<Tally>(&view, 1, &owner[..8]),
            Err(ProgramError::InvalidSeeds)
        );
        assert_eq!(
            check_stored_seed::<Tally>(&view, 0, b"tally"),
            Err(ProgramError::InvalidSeeds)
        );
        assert_eq!(
            check_stored_seed::<Tally>(&view, 3, &owner),
            Err(ProgramError::InvalidSeeds)
        );
    }

    /// `["pair", first: 32 bytes at 16, second: 32 bytes at 48]`, bump at 80.
    #[derive(Clone, Copy)]
    struct AddressPair;

    impl crate::field_map::FieldMap for AddressPair {
        const FIELDS: &'static [crate::field_map::FieldInfo] = &[];
    }

    impl LayoutContract for AddressPair {
        const DISC: u8 = SEEDED_DISC;
        const VERSION: u8 = 1;
        const LAYOUT_ID: [u8; 8] = [0x7b; 8];
        const SIZE: usize = 81;
        const SEED_PARTS: &'static [SeedPart] = &[
            SeedPart::Fixed(b"pair"),
            SeedPart::Stored {
                offset: 16,
                len: 32,
            },
            SeedPart::Stored {
                offset: 48,
                len: 32,
            },
        ];
        const SEED_BLOCK: (usize, usize) = (16, 65);
    }

    /// The checks a field with two stored address seeds runs, in order.
    fn check_pair(bytes: &[u8], first: &[u8; 32], second: &[u8; 32]) -> Result<u8, ProgramError> {
        let mut host = Host::new(bytes);
        let view = host.view();
        check_stored_seed::<AddressPair>(&view, 1, first)?;
        check_stored_seed::<AddressPair>(&view, 2, second)?;
        stored_seed_bump::<AddressPair>(&view)
    }

    #[test]
    fn two_stored_addresses_are_refused_at_every_truncation_and_changed_byte() {
        let first = [7u8; 32];
        let second = [9u8; 32];
        let mut data = [0u8; 81];
        data[16..48].copy_from_slice(&first);
        data[48..80].copy_from_slice(&second);
        data[80] = 254;
        assert_eq!(check_pair(&data, &first, &second), Ok(254));

        // The seeds given in the other order are not these seeds.
        assert_eq!(
            check_pair(&data, &second, &first),
            Err(ProgramError::InvalidSeeds)
        );

        // An account cut anywhere short of its bump.
        for len in 0..data.len() {
            assert_eq!(
                check_pair(&data[..len], &first, &second),
                Err(ProgramError::AccountDataTooSmall),
                "len={len}"
            );
        }

        // A changed byte in either stored address, or a bump that reads zero.
        for offset in 16..data.len() {
            let mut changed = data;
            changed[offset] = 0;
            assert_eq!(
                check_pair(&changed, &first, &second),
                Err(ProgramError::InvalidSeeds),
                "offset={offset}"
            );
        }
    }

    #[test]
    fn an_account_too_short_for_the_field_is_refused() {
        let mut host = Host::new(&[7u8; 47]);
        let view = host.view();
        assert_eq!(
            check_stored_seed::<Tally>(&view, 1, &[7u8; 32]),
            Err(ProgramError::AccountDataTooSmall)
        );
    }

    #[test]
    fn stored_bytes_are_not_read_under_a_mutable_borrow() {
        let mut data = [0u8; 56];
        data[16..48].copy_from_slice(&[7u8; 32]);
        let mut host = Host::new(&data);
        let view = host.view();
        let held = view.try_borrow_mut().unwrap();
        assert!(check_stored_seed::<Tally>(&view, 1, &[7u8; 32]).is_err());
        drop(held);
        assert_eq!(check_stored_seed::<Tally>(&view, 1, &[7u8; 32]), Ok(()));
    }

    #[test]
    fn data_matches_compares_the_whole_range() {
        let mut data = [0u8; 64];
        for (index, byte) in data.iter_mut().enumerate() {
            *byte = index as u8;
        }
        let mut host = Host::new(&data);
        let view = host.view();
        assert_eq!(view.data_matches(0, &data), Ok(true));
        assert_eq!(view.data_matches(5, &data[5..37]), Ok(true));
        assert_eq!(view.data_matches(5, &data[6..38]), Ok(false));
        assert_eq!(view.data_matches(60, &data[60..]), Ok(true));
        assert_eq!(view.data_matches(64, &[]), Ok(true));
        assert!(view.data_matches(60, &data[..5]).is_err());
        assert!(view.data_matches(usize::MAX, &data[..2]).is_err());
    }

    #[test]
    fn two_seed_lists_are_the_same_when_bytes_and_places_are() {
        const BLOCK: (usize, usize) = (16, 41);
        const OTHER_CONSTANT: &[SeedPart] = &[
            SeedPart::Fixed(b"tallx"),
            SeedPart::Stored {
                offset: 16,
                len: 32,
            },
            SeedPart::Stored { offset: 48, len: 8 },
        ];
        // The same block, eight bytes further into the account.
        const MOVED: &[SeedPart] = &[
            SeedPart::Fixed(b"tally"),
            SeedPart::Stored {
                offset: 24,
                len: 32,
            },
            SeedPart::Stored { offset: 56, len: 8 },
        ];
        // The two stored seeds in the other order within the block.
        const REORDERED: &[SeedPart] = &[
            SeedPart::Fixed(b"tally"),
            SeedPart::Stored {
                offset: 24,
                len: 32,
            },
            SeedPart::Stored { offset: 16, len: 8 },
        ];
        // The same bytes, reached through a constant instead of a literal.
        const WORD: [u8; 5] = *b"tally";
        const SAME: &[SeedPart] = &[
            SeedPart::Fixed(&WORD),
            SeedPart::Stored {
                offset: 16,
                len: 32,
            },
            SeedPart::Stored { offset: 48, len: 8 },
        ];
        assert!(same_seeds(Tally::PARTS, BLOCK, SAME, BLOCK));
        assert!(same_seeds(Tally::PARTS, BLOCK, MOVED, (24, 41)));
        assert!(!same_seeds(Tally::PARTS, BLOCK, MOVED, BLOCK));
        assert!(!same_seeds(Tally::PARTS, BLOCK, REORDERED, BLOCK));
        assert!(!same_seeds(Tally::PARTS, BLOCK, OTHER_CONSTANT, BLOCK));
        assert!(!same_seeds(Tally::PARTS, BLOCK, SAME, (16, 42)));
        assert!(!same_seeds(Tally::PARTS, BLOCK, &Tally::PARTS[..2], BLOCK));
        assert!(!same_seeds(Tally::PARTS, BLOCK, &[], (0, 0)));
        assert!(same_seeds(&[], (0, 0), &[], (0, 0)));

        // A migration keeps the seed block when the seeds are the same and
        // the new layout promises no more than the old one did: a layout
        // with one account per set of seeds does not take over accounts
        // that were created at any bump.
        assert!(seeds_carry_over(
            Tally::PARTS,
            BLOCK,
            false,
            SAME,
            BLOCK,
            false
        ));
        assert!(seeds_carry_over(
            Tally::PARTS,
            BLOCK,
            true,
            SAME,
            BLOCK,
            true
        ));
        assert!(seeds_carry_over(
            Tally::PARTS,
            BLOCK,
            true,
            SAME,
            BLOCK,
            false
        ));
        assert!(!seeds_carry_over(
            Tally::PARTS,
            BLOCK,
            false,
            SAME,
            BLOCK,
            true
        ));
        assert!(!seeds_carry_over(
            Tally::PARTS,
            BLOCK,
            true,
            OTHER_CONSTANT,
            BLOCK,
            true
        ));

        // A creation writes every seed the layout stores, once, in order.
        assert!(writes_every_stored_seed(Tally::PARTS, &[1, 2]));
        assert!(!writes_every_stored_seed(Tally::PARTS, &[1]));
        assert!(!writes_every_stored_seed(Tally::PARTS, &[2, 1]));
        assert!(!writes_every_stored_seed(Tally::PARTS, &[1, 1]));
        assert!(!writes_every_stored_seed(Tally::PARTS, &[0, 1, 2]));
        assert!(!writes_every_stored_seed(Tally::PARTS, &[1, 2, 2]));
        assert!(writes_every_stored_seed(&[], &[]));
        const _: () = assert!(writes_every_stored_seed(Tally::PARTS, &[1, 2]));

        // The fingerprint is about bytes and places too, not about how
        // either is written down.
        let base = [9u8; 8];
        let id = layout_id_with_seeds(base, Tally::PARTS);
        assert_eq!(id, layout_id_with_seeds(base, SAME));
        assert_ne!(id, layout_id_with_seeds(base, OTHER_CONSTANT));
        assert_ne!(id, layout_id_with_seeds(base, MOVED));
        assert_ne!(id, layout_id_with_seeds(base, &Tally::PARTS[..2]));
        assert_ne!(id, layout_id_with_seeds([8u8; 8], Tally::PARTS));
        assert_ne!(id, base);
        const _: [u8; 8] = layout_id_with_seeds([0; 8], Tally::PARTS);
    }

    /// The bump is the last byte of the block and is never zero, so a block
    /// that was cut off and grew back, or was zeroed from some offset to the
    /// end, is refused instead of read as seeds of zeros.
    #[test]
    fn a_wiped_seed_block_is_refused() {
        assert_eq!(seed_bump_offset::<Tally>(), 56);

        let mut data = [0u8; 57];
        assert_eq!(
            write_seed_bump::<Tally>(&mut data, Some(0)),
            Err(ProgramError::InvalidSeeds),
            "an account is not created at bump 0"
        );
        assert_eq!(
            write_seed_bump::<Tally>(&mut data, None),
            Err(ProgramError::InvalidSeeds)
        );
        assert_eq!(data, [0u8; 57], "nothing was written");
        assert_eq!(
            write_seed_bump::<Tally>(&mut data[..56], Some(254)),
            Err(ProgramError::AccountDataTooSmall)
        );
        assert_eq!(write_seed_bump::<Tally>(&mut data, Some(254)), Ok(()));
        assert_eq!(data[56], 254);
        assert_eq!(data.iter().filter(|byte| **byte != 0).count(), 1);

        data[16..48].copy_from_slice(&[7u8; 32]);
        let mut host = Host::new(&data);
        assert_eq!(stored_seed_bump::<Tally>(&host.view()), Ok(254));

        // Cut to any length inside the block and grown back with zeros, the
        // bump is among the bytes that went.
        for cut in [16usize, 17, 47, 48, 55, 56] {
            let mut wiped = data;
            wiped[cut..].fill(0);
            let mut host = Host::new(&wiped);
            assert_eq!(
                stored_seed_bump::<Tally>(&host.view()),
                Err(ProgramError::InvalidSeeds),
                "cut at {cut}"
            );
        }
        let mut short = Host::new(&data[..56]);
        assert_eq!(
            stored_seed_bump::<Tally>(&short.view()),
            Err(ProgramError::AccountDataTooSmall)
        );
    }

    /// A final-tag layout that keeps its bump has it in the byte before
    /// the tag. Creation writes both, the stored check reads the tag, and
    /// a block that was cut into loses the tag with whatever else went.
    #[test]
    fn a_kept_bump_sits_before_the_final_tag() {
        assert_eq!(seed_block_end::<Keeper>(), 57);
        assert_eq!(seed_bump_offset::<Keeper>(), 56);
        let tag = seeded_tag(Keeper::LAYOUT_ID);

        let mut data = [0u8; 58];
        data[16..48].copy_from_slice(&[7u8; 32]);
        assert_eq!(
            write_seed_bump::<Keeper>(&mut data, Some(0)),
            Err(ProgramError::InvalidSeeds)
        );
        assert_eq!(write_seed_bump::<Keeper>(&mut data, Some(254)), Ok(()));
        assert_eq!(write_created_seeded_header::<Keeper>(&mut data), Ok(()));
        assert_eq!((data[56], data[57]), (254, tag));
        assert_eq!(&data[..16], &[0u8; 16], "no header leads the account");
        assert_eq!(Keeper::validate_header(&data), Ok(()));

        let mut host = Host::new(&data);
        assert_eq!(stored_seed_bump::<Keeper>(&host.view()), Ok(254));

        let mut zero = data;
        zero[56] = 0;
        assert_eq!(
            Keeper::validate_header(&zero),
            Err(ProgramError::InvalidSeeds)
        );
        let mut host = Host::new(&zero);
        assert_eq!(
            stored_seed_bump::<Keeper>(&host.view()),
            Err(ProgramError::InvalidSeeds)
        );

        // Any cut that reaches the bump has gone through the tag first.
        for cut in [16usize, 48, 56, 57] {
            let mut wiped = data;
            wiped[cut..].fill(0);
            assert_eq!(
                Keeper::validate_header(&wiped),
                Err(ProgramError::InvalidAccountData),
                "cut at {cut}"
            );
        }
        // The length is part of the check, either way.
        assert_eq!(
            Keeper::validate_header(&data[..57]),
            Err(ProgramError::AccountDataTooSmall)
        );
        let mut longer = [0u8; 59];
        longer[..58].copy_from_slice(&data);
        longer[58] = tag;
        assert_eq!(
            Keeper::validate_header(&longer),
            Err(ProgramError::InvalidAccountData)
        );
    }

    /// Without a kept bump the tag closes the block alone: creation writes
    /// no bump, only holds it to the rule, and what the layout reports as
    /// its bump is the tag.
    #[test]
    fn a_final_tag_alone_takes_the_place_of_the_bump() {
        assert_eq!(seed_block_end::<Closer>(), 56);
        assert_eq!(seed_bump_offset::<Closer>(), 56);
        let tag = seeded_tag(Closer::LAYOUT_ID);

        let mut data = [0u8; 57];
        for missing in [Some(0), None] {
            assert_eq!(
                write_seed_bump::<Closer>(&mut data, missing),
                Err(ProgramError::InvalidSeeds)
            );
        }
        assert_eq!(write_seed_bump::<Closer>(&mut data, Some(254)), Ok(()));
        assert_eq!(data, [0u8; 57], "no bump is stored");
        assert_eq!(
            write_created_seeded_header::<Closer>(&mut data[..56]),
            Err(ProgramError::AccountDataTooSmall)
        );
        assert_eq!(write_created_seeded_header::<Closer>(&mut data), Ok(()));
        assert_eq!(data[56], tag);
        assert_eq!(Closer::validate_header(&data), Ok(()));
        let mut host = Host::new(&data);
        assert_eq!(stored_seed_bump::<Closer>(&host.view()), Ok(tag));
    }

    /// The header writer that is generic over the layout refuses one that
    /// declares seeds: it has no seeds to store, and an account stamped
    /// that way would pass for one created at them.
    #[test]
    fn the_generic_header_writer_refuses_a_layout_that_declares_seeds() {
        #[derive(Clone, Copy)]
        #[repr(C)]
        struct Body([u8; 40]);
        impl crate::field_map::FieldMap for Body {
            const FIELDS: &'static [crate::field_map::FieldInfo] = &[];
        }
        impl LayoutContract for Body {
            const DISC: u8 = 4;
            const VERSION: u8 = 1;
            const LAYOUT_ID: [u8; 8] = [4; 8];
            const SIZE: usize = HopperHeader::SIZE + 41;
            const SEED_PARTS: &'static [SeedPart] = Tally::PARTS;
            const SEED_BLOCK: (usize, usize) = (16, 41);
        }
        #[derive(Clone, Copy)]
        #[repr(C)]
        struct Unseeded([u8; 40]);
        impl crate::field_map::FieldMap for Unseeded {
            const FIELDS: &'static [crate::field_map::FieldInfo] = &[];
        }
        impl LayoutContract for Unseeded {
            const DISC: u8 = 5;
            const VERSION: u8 = 1;
            const LAYOUT_ID: [u8; 8] = [5; 8];
            const SIZE: usize = HopperHeader::SIZE + 40;
        }

        let mut data = [0u8; 56];
        assert_eq!(
            init_header::<Body>(&mut data),
            Err(ProgramError::InvalidSeeds)
        );
        assert_eq!(data, [0u8; 56], "nothing was written");
        assert_eq!(init_header::<Unseeded>(&mut data), Ok(()));
        assert_eq!(data[0], 5);
    }

    /// A creation that stores no seeds is allowed for a layout that declares
    /// none. For one that declares them the same call does not compile, so
    /// only this half can be run.
    #[test]
    fn a_layout_without_seeds_is_created_as_before() {
        #[allow(unused_imports)]
        use super::{AllowUnseeded as _, DeclaresNoSeeds as _, RefuseUnseeded as _};
        assert_eq!(
            (&SeedsProbe::<Plain>(core::marker::PhantomData)).creation_writes_no_seeds(),
            Ok(())
        );
        const _: () = assert!(!SeedsProbe::<Plain>::DECLARES_SEEDS);
        const _: () = assert!(SeedsProbe::<Tally>::DECLARES_SEEDS);
    }

    /// A layout admitted by the default header check, with the three
    /// values that check pins as parameters.
    #[derive(Clone, Copy)]
    struct Stamped<const D: u8, const V: u8, const ID: u8>;

    impl<const D: u8, const V: u8, const ID: u8> crate::field_map::FieldMap for Stamped<D, V, ID> {
        const FIELDS: &'static [crate::field_map::FieldInfo] = &[];
    }

    impl<const D: u8, const V: u8, const ID: u8> LayoutContract for Stamped<D, V, ID> {
        const DISC: u8 = D;
        const VERSION: u8 = V;
        const LAYOUT_ID: [u8; 8] = [ID; 8];
        const SIZE: usize = HopperHeader::SIZE;
        const HEADER_IDENTITY: bool = true;
    }

    #[test]
    fn layouts_never_alias_exactly_when_their_header_checks_exclude_each_other() {
        type Base = Stamped<1, 1, 1>;
        const _: () = assert!(layouts_never_alias::<Base, Stamped<2, 1, 1>>());
        const _: () = assert!(layouts_never_alias::<Base, Stamped<1, 2, 1>>());
        const _: () = assert!(layouts_never_alias::<Base, Stamped<1, 1, 2>>());
        const _: () = assert!(!layouts_never_alias::<Base, Base>());
        // `Tally` does not say its header check is the default one, so it
        // proves nothing in either position, whatever its identity.
        const _: () = assert!(alias_identity::<Tally>().is_none());
        const _: () = assert!(!layouts_never_alias::<Tally, Base>());
        const _: () = assert!(!layouts_never_alias::<Base, Tally>());

        // The claim the constant stands for: bytes one layout admits are
        // refused by every layout it never aliases.
        let mut data = [0u8; HopperHeader::SIZE];
        data[0] = 1;
        data[1] = 1;
        data[4..12].copy_from_slice(&[1; 8]);
        assert_eq!(Base::validate_header(&data), Ok(()));
        assert!(Stamped::<2, 1, 1>::validate_header(&data).is_err());
        assert!(Stamped::<1, 2, 1>::validate_header(&data).is_err());
        assert!(Stamped::<1, 1, 2>::validate_header(&data).is_err());
    }
}
