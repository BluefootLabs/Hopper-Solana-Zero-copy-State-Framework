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
/// - Every [`SeedPart::Stored`] in [`PARTS`](Self::PARTS) lies inside the
///   block and before its last byte.
/// - The layout's [`LayoutContract::DISC`] is [`SEEDED_DISC`]. The
///   `seeds::stored` comparison and the creation that stores the seeds
///   check this, and [`SEEDED_DISC_RESERVED`], at compile time.
///
/// `#[hopper::state(seeds = [..])]` is the implementation to use.
pub unsafe trait StoredSeeds {
    /// The stored seeds and the bump, as they sit in the account.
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

/// Account-absolute offset of the bump `T` stores: the last byte of its
/// seed block. Past any account for a layout that declares no seeds.
#[doc(hidden)]
#[inline(always)]
pub const fn seed_bump_offset<T: LayoutContract>() -> usize {
    (T::SEED_BLOCK.0 + T::SEED_BLOCK.1).wrapping_sub(1)
}

/// Write the header of an account `T` that this instruction has just
/// created: `T`'s discriminator, version and fingerprint, no flags, and
/// the first schema epoch. The same bytes as `write_init_header` on a
/// generated layout, which a layout that declares seeds does not have.
#[doc(hidden)]
#[inline(always)]
pub fn write_created_header<T: LayoutContract>(data: &mut [u8]) -> ProgramResult {
    write_header(data, T::DISC, T::VERSION, &T::LAYOUT_ID)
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
    // A seed block whose bump reads zero was cut off or zeroed after
    // creation.
    match account.data_byte(seed_bump_offset::<T>())? {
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
    match (bump, data.get_mut(seed_bump_offset::<T>())) {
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
        if matches!(parts[i], SeedPart::Stored { .. }) {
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
            (SeedPart::Stored { .. }, SeedPart::Fixed(_)) => false,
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

/// What a writable typed role contributes to an alias plan: the
/// discriminator, version and layout id its header check pins, or `None`
/// for a layout whose check is not the default one.
#[doc(hidden)]
pub const fn alias_identity<T: LayoutContract>() -> Option<(u8, u8, [u8; 8])> {
    if T::HEADER_IDENTITY {
        Some((T::DISC, T::VERSION, T::LAYOUT_ID))
    } else {
        None
    }
}

/// Whether two header identities differ, so no account passes both checks.
#[doc(hidden)]
pub const fn identities_differ(left: &(u8, u8, [u8; 8]), right: &(u8, u8, [u8; 8])) -> bool {
    if left.0 != right.0 || left.1 != right.1 {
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
        SeedPart::Stored { .. } => false,
    }
}

/// Whether seed `index` of `parts` is one the account stores.
#[doc(hidden)]
pub const fn seed_part_is_stored(parts: &[SeedPart], index: usize) -> bool {
    index < parts.len() && matches!(parts[index], SeedPart::Stored { .. })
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
        Some(SeedPart::Stored { offset, len }) if given.len() == *len => {
            if account.data_matches(*offset, given)? {
                Ok(())
            } else {
                Err(ProgramError::InvalidSeeds)
            }
        }
        _ => Err(ProgramError::InvalidSeeds),
    }
}

/// Resolve a stored seed whose expected value is an account address.
#[inline(always)]
fn stored_address_offset<T: LayoutContract>(index: usize) -> Result<usize, ProgramError> {
    match T::SEED_PARTS.get(index) {
        Some(SeedPart::Stored { offset, len: 32 }) => Ok(*offset),
        _ => Err(ProgramError::InvalidSeeds),
    }
}

#[inline(always)]
fn check_stored_address_at(data: &[u8], offset: usize, expected: &[u8; 32]) -> ProgramResult {
    let end = offset
        .checked_add(32)
        .ok_or(ProgramError::AccountDataTooSmall)?;
    let actual = data
        .get(offset..end)
        .ok_or(ProgramError::AccountDataTooSmall)?;
    if crate::address::keys_eq_bytes(actual, expected) {
        Ok(())
    } else {
        Err(ProgramError::InvalidSeeds)
    }
}

/// Compare two stored address seeds and read the nonzero bump in one
/// account-data read window. The indices are compile-time constants, so
/// the layout's seed offsets can fold into the field validator.
///
/// This is a byte comparison, not an independent proof of PDA provenance.
/// The caller must establish the account's owner and layout first, just
/// as for [`check_stored_seed`]. No seed expression or caller callback runs
/// while the data slice is live.
#[doc(hidden)]
#[inline(always)]
pub fn check_stored_address_pair<T: LayoutContract, const FIRST: usize, const SECOND: usize>(
    account: &crate::account::AccountView<'_>,
    first: &[u8; 32],
    second: &[u8; 32],
) -> Result<u8, ProgramError> {
    check_stored_address_set::<T, 2>(account, [FIRST, SECOND], [first, second])
}

/// Compare an ordered set of stored address seeds and its bump in one read.
///
/// The derive supplies constant indices and immutable sibling addresses.
/// Unlike the sequential fallback for application expressions, no caller
/// code executes between comparisons. Ownership and layout must already
/// have been established by the caller.
#[doc(hidden)]
#[inline(always)]
pub fn check_stored_address_set<T: LayoutContract, const N: usize>(
    account: &crate::account::AccountView<'_>,
    indices: [usize; N],
    expected: [&[u8; 32]; N],
) -> Result<u8, ProgramError> {
    let first = indices.first().ok_or(ProgramError::InvalidSeeds)?;
    let first_offset = stored_address_offset::<T>(*first)?;
    account.check_borrow()?;
    // SAFETY: no exclusive data borrow exists. Only immutable bytes and
    // constant layout metadata are read; no callback, mutation or borrow
    // acquisition runs before the slice's last use.
    let data = unsafe { account.borrow_unchecked() };
    check_stored_address_at(data, first_offset, expected[0])?;
    let mut i = 1;
    while i < N {
        let offset = stored_address_offset::<T>(indices[i])?;
        check_stored_address_at(data, offset, expected[i])?;
        i += 1;
    }
    match data.get(seed_bump_offset::<T>()) {
        Some(0) => Err(ProgramError::InvalidSeeds),
        Some(bump) => Ok(*bump),
        None => Err(ProgramError::AccountDataTooSmall),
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
            match data.get_mut(*offset..*offset + *len) {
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
    /// Read layout info from an account's raw data.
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
        let schema_epoch = effective_schema_epoch(self.schema_epoch);
        self.disc == T::DISC
            && self.version == T::VERSION
            && self.layout_id == T::LAYOUT_ID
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

    /// Where the stored seeds and the bump sit: account-absolute offset and
    /// length. `(0, 0)` for a layout that declares none.
    const SEED_BLOCK: (usize, usize) = (0, 0);

    /// Whether accounts of this layout may store a bump that is not the
    /// canonical one: a layout that declares seeds and says `any_bump`. A
    /// migration does not carry such accounts into a layout that promises
    /// one account per set of seeds.
    const SEEDS_ANY_BUMP: bool = false;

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
    /// Two layouts that both say so and differ in any of the three never
    /// describe the same account, so `#[derive(Accounts)]` leaves out the
    /// alias comparison between two writable roles typed with them.
    /// `#[hopper::state]` and the layout macros set it. An implementation
    /// that overrides `validate_header` must leave it `false`.
    const HEADER_IDENTITY: bool = false;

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
        if data.len() < Self::required_len() {
            return ProgramError::err_data_too_small();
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
        match read_disc(data) {
            Some(d) if d == Self::DISC => Ok(()),
            _ => ProgramError::err_invalid_data(),
        }
    }

    /// Check only the version (for migration gates).
    #[inline(always)]
    fn check_version(data: &[u8]) -> ProgramResult {
        match read_version(data) {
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

    fn separate_pair(
        view: &AccountView<'_>,
        first: &[u8; 32],
        second: &[u8; 32],
    ) -> Result<u8, ProgramError> {
        check_stored_seed::<AddressPair>(view, 1, first)?;
        check_stored_seed::<AddressPair>(view, 2, second)?;
        stored_seed_bump::<AddressPair>(view)
    }

    #[test]
    fn fused_address_pair_matches_separate_checks_on_every_truncation() {
        let first = [7u8; 32];
        let second = [9u8; 32];
        let mut data = [0u8; 81];
        data[16..48].copy_from_slice(&first);
        data[48..80].copy_from_slice(&second);
        data[80] = 254;

        for len in 0..=data.len() {
            let mut host = Host::new(&data[..len]);
            let view = host.view();
            let fused = check_stored_address_pair::<AddressPair, 1, 2>(&view, &first, &second);
            assert_eq!(fused, separate_pair(&view, &first, &second), "len={len}");
            assert_eq!(
                fused,
                if len == 81 {
                    Ok(254)
                } else {
                    Err(ProgramError::AccountDataTooSmall)
                }
            );
        }

        // Corrupt any stored address byte, or wipe the bump.
        for offset in 16..81 {
            let mut corrupt = data;
            corrupt[offset] = 0;
            let mut host = Host::new(&corrupt);
            let view = host.view();
            assert_eq!(
                check_stored_address_pair::<AddressPair, 1, 2>(&view, &first, &second),
                Err(ProgramError::InvalidSeeds),
                "offset={offset}"
            );
            assert_eq!(
                separate_pair(&view, &first, &second),
                Err(ProgramError::InvalidSeeds)
            );
        }
    }

    #[test]
    fn fused_single_address_matches_sequential_validation() {
        let first = [7u8; 32];
        let mut data = [0u8; 57];
        data[16..48].copy_from_slice(&first);
        data[56] = 254;

        for len in 0..=data.len() {
            let mut host = Host::new(&data[..len]);
            let view = host.view();
            let reference = check_stored_seed::<Tally>(&view, 1, &first)
                .and_then(|_| stored_seed_bump::<Tally>(&view));
            assert_eq!(
                check_stored_address_set::<Tally, 1>(&view, [1], [&first]),
                reference,
                "len={len}"
            );
        }

        let mut host = Host::new(&data);
        let view = host.view();
        assert_eq!(
            check_stored_address_set::<Tally, 1>(&view, [2], [&first]),
            Err(ProgramError::InvalidSeeds)
        );
        assert_eq!(
            check_stored_address_set::<Tally, 0>(&view, [], []),
            Err(ProgramError::InvalidSeeds)
        );
        let held = view.try_borrow_mut().unwrap();
        assert_eq!(
            check_stored_address_set::<Tally, 1>(&view, [1], [&first]),
            Err(ProgramError::AccountBorrowFailed)
        );
        drop(held);
        assert_eq!(
            check_stored_address_set::<Tally, 1>(&view, [1], [&first]),
            Ok(254)
        );
    }

    #[derive(Clone, Copy)]
    struct AddressTriple;

    impl crate::field_map::FieldMap for AddressTriple {
        const FIELDS: &'static [crate::field_map::FieldInfo] = &[];
    }

    impl LayoutContract for AddressTriple {
        const DISC: u8 = SEEDED_DISC;
        const VERSION: u8 = 1;
        const LAYOUT_ID: [u8; 8] = [0x7c; 8];
        const SIZE: usize = 113;
        const SEED_PARTS: &'static [SeedPart] = &[
            SeedPart::Fixed(b"triple"),
            SeedPart::Stored {
                offset: 16,
                len: 32,
            },
            SeedPart::Stored {
                offset: 48,
                len: 32,
            },
            SeedPart::Stored {
                offset: 80,
                len: 32,
            },
        ];
        const SEED_BLOCK: (usize, usize) = (16, 97);
    }

    #[test]
    fn fused_wide_addresses_preserve_sequential_error_order() {
        let keys = [[7u8; 32], [9u8; 32], [11u8; 32]];
        let mut data = [0u8; 113];
        for (i, key) in keys.iter().enumerate() {
            data[16 + i * 32..48 + i * 32].copy_from_slice(key);
        }
        data[112] = 255;
        let compare = |bytes: &[u8]| {
            let mut host = Host::new(bytes);
            let view = host.view();
            let reference = (|| {
                for (i, key) in keys.iter().enumerate() {
                    check_stored_seed::<AddressTriple>(&view, i + 1, key)?;
                }
                stored_seed_bump::<AddressTriple>(&view)
            })();
            assert_eq!(
                check_stored_address_set::<AddressTriple, 3>(
                    &view,
                    [1, 2, 3],
                    [&keys[0], &keys[1], &keys[2]],
                ),
                reference
            );
        };

        for len in 0..=data.len() {
            compare(&data[..len]);
        }
        for offset in 16..data.len() {
            let mut corrupt = data;
            corrupt[offset] = 0;
            compare(&corrupt);
            compare(&corrupt[..offset + 1]);
        }
    }

    #[test]
    fn fused_address_pair_preserves_borrow_and_metadata_refusals() {
        let first = [7u8; 32];
        let second = [9u8; 32];
        let mut data = [0u8; 81];
        data[16..48].copy_from_slice(&first);
        data[48..80].copy_from_slice(&second);
        data[80] = 255;
        let mut host = Host::new(&data);
        let view = host.view();

        {
            let shared = view.try_borrow().unwrap();
            assert_eq!(
                check_stored_address_pair::<AddressPair, 1, 2>(&view, &first, &second),
                Ok(255)
            );
            drop(shared);
        }

        let exclusive = view.try_borrow_mut().unwrap();
        assert_eq!(
            check_stored_address_pair::<AddressPair, 1, 2>(&view, &first, &second),
            Err(ProgramError::AccountBorrowFailed)
        );
        // As with the individual helper, invalid first-seed metadata
        // is refused before reading the account, even under a borrow.
        assert_eq!(
            check_stored_address_pair::<AddressPair, 0, 2>(&view, &first, &second),
            Err(ProgramError::InvalidSeeds)
        );
        drop(exclusive);
        assert_eq!(
            check_stored_address_pair::<AddressPair, 1, 3>(&view, &first, &second),
            Err(ProgramError::InvalidSeeds)
        );
        assert_eq!(
            check_stored_address_pair::<Tally, 1, 2>(&view, &first, &second),
            Err(ProgramError::InvalidSeeds)
        );
        assert_eq!(
            check_stored_address_pair::<AddressPair, 1, 2>(&view, &first, &second),
            Ok(255)
        );
        assert!(view.check_borrow_mut().is_ok());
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
