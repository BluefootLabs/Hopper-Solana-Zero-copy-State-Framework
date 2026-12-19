//! Tier 2 of the three-tier metadata model: the on-chain program
//! registry.
//!
//! See the repository's
//! [three-tier metadata design](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/THREE_TIER_METADATA.md)
//! for the full picture. In short:
//!
//! - **Tier 1** is the hot path: compact accounts `[disc:u8][body]`
//!   (see [`hopper_runtime::compact`]).
//! - **Tier 2** (this module) is one optional PDA per program holding a
//!   compact, zero-copy, `no_std`-readable registry of every account
//!   layout: discriminator → (version, sizes, layout_id, flags, name
//!   hash) plus deterministic schema/registry hashes.
//! - **Tier 3** is off-chain generated metadata (JSON manifest, IDL,
//!   SDKs) in `hopper-schema`.
//!
//! The registry data model uses a seed distinct from the legacy JSON-manifest
//! account shape that `hopper-schema` can decode at `b"hopper:manifest"`.
//! Applications must provision either account themselves.
//!
//! Every multi-byte field uses an alignment-1 wire integer, so both
//! [`ProgramManifestHeader`] and [`AccountLayoutEntry`] are `Pod` and
//! overlay directly on raw account bytes at any offset.

use crate::abi::{WireU16, WireU32, WireU64};
use crate::account::{FixedLayout, Pod, Zeroable};
use hopper_runtime::error::ProgramError;

/// PDA seed for the on-chain binary registry account.
///
/// Distinct from `hopper_schema::MANIFEST_SEED` (`b"hopper:manifest"`,
/// the legacy JSON-manifest account shape) to avoid colliding with that
/// account. Applications provision the registry themselves; its PDA is derived as
/// `find_program_address(&[REGISTRY_SEED, program_id], program_id)`.
pub const REGISTRY_SEED: &[u8] = b"hopper:registry";

/// 8-byte magic at the start of a binary registry account.
pub const REGISTRY_MAGIC: [u8; 8] = *b"HOPRREG1";

/// Current binary registry wire-format version.
pub const REGISTRY_VERSION: u16 = 1;

// ── Header flags ─────────────────────────────────────────────────────

/// Header flag: the application intends to gate upgrades or migrations on this
/// registry (the `governed` manifest profile). Callers must enforce the gate.
pub const HEADER_FLAG_GOVERNED: u32 = 1 << 0;
/// Header flag: `schema_hash` is populated and pins an off-chain schema.
pub const HEADER_FLAG_HAS_SCHEMA_HASH: u32 = 1 << 1;

// ── Entry flags ──────────────────────────────────────────────────────

/// Entry flag: this account uses the Tier-1 compact layout (`[disc][body]`).
pub const ENTRY_FLAG_COMPACT: u32 = 1 << 0;
/// Entry flag: this account uses the 16-byte `HopperHeader`.
pub const ENTRY_FLAG_HEADERED: u32 = 1 << 1;
/// Entry flag: this account carries a variable-length tail.
pub const ENTRY_FLAG_DYNAMIC_TAIL: u32 = 1 << 2;
/// Entry flag: this layout is deprecated (readable, not writable).
pub const ENTRY_FLAG_DEPRECATED: u32 = 1 << 3;
/// Fixed header with a 16-bit schema epoch at bytes 2..4.
pub const ENTRY_FLAG_EPOCH16: u32 = 1 << 4;
/// Fixed header with a one-byte schema epoch at byte two.
pub const ENTRY_FLAG_EPOCH8: u32 = 1 << 5;
/// Fixed header with the epoch in the high bits of byte one.
pub const ENTRY_FLAG_PACKED_EPOCH: u32 = 1 << 6;
/// A nine-byte header with all control fields in byte zero.
pub const ENTRY_FLAG_TAG9: u32 = 1 << 7;
/// No header: the body starts at byte zero and the length is exact.
pub const ENTRY_FLAG_TAG0: u32 = 1 << 8;
/// A layout with no header that stores its seeds: one tag byte, made
/// from the fingerprint, is the last byte of the account.
pub const ENTRY_FLAG_FINAL_TAG: u32 = 1 << 9;

// Only a decoder needs this bit. The layout ID already includes keep_bump,
// so registry entries and advertised fingerprints stay byte-for-byte stable.
const CHECK_KEPT_BUMP: u32 = 1 << 10;

// ══════════════════════════════════════════════════════════════════════
//  Deterministic FNV-1a-64 hashing (feature-independent)
// ══════════════════════════════════════════════════════════════════════
//
// This FNV hash is the registry's compact name/key hash; it is not an account
// layout ID. `hopper_layout!` layout IDs use Hopper's feature-independent const
// SHA-256 implementation. The registry keeps this owned FNV implementation so
// its name hashes are likewise identical across feature sets.

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// FNV-1a-64 of `bytes` mixed with a per-block differentiating seed.
#[inline]
const fn fnv1a64(seed: u64, bytes: &[u8]) -> u64 {
    let mut h = FNV_OFFSET ^ seed;
    let mut i = 0;
    while i < bytes.len() {
        h ^= bytes[i] as u64;
        h = h.wrapping_mul(FNV_PRIME);
        i += 1;
    }
    h
}

/// Expand `bytes` into a 32-byte deterministic digest (4 FNV-1a-64
/// blocks, each with a differentiating seed). Matches the scheme used by
/// the crate-level layout-id fallback so on-chain and off-chain agree.
#[inline]
pub const fn expand_hash(bytes: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    let mut block: u8 = 0;
    while block < 4 {
        let seed = (block as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let le = fnv1a64(seed, bytes).to_le_bytes();
        let base = (block as usize) * 8;
        let mut j = 0;
        while j < 8 {
            out[base + j] = le[j];
            j += 1;
        }
        block += 1;
    }
    out
}

/// Deterministic 8-byte name hash for an account type name.
#[inline]
pub const fn name_hash(name: &str) -> [u8; 8] {
    fnv1a64(0, name.as_bytes()).to_le_bytes()
}

// ══════════════════════════════════════════════════════════════════════
//  AccountLayoutEntry -- one row per account type
// ══════════════════════════════════════════════════════════════════════

/// A single account-layout row in the registry.
///
/// All multi-byte fields are alignment-1 wire integers, so the whole
/// struct is `Pod` (size 31, alignment 1, no padding) and overlays
/// directly on account bytes.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct AccountLayoutEntry {
    /// Account discriminator (byte 0 of a compact account, or the
    /// `disc` of a headered account).
    pub disc: u8,
    /// Layout/schema version for this account type.
    pub version: WireU16,
    /// Minimum account data length required to load this type.
    pub min_size: WireU32,
    /// Fixed body size (excluding any dynamic tail).
    pub fixed_size: WireU32,
    /// First 8 bytes of the layout fingerprint.
    pub layout_id: WireU64,
    /// Entry flags (`ENTRY_FLAG_*`).
    pub flags: WireU32,
    /// Deterministic 8-byte hash of the account type name.
    pub name_hash: [u8; 8],
}

const _: () = assert!(core::mem::size_of::<AccountLayoutEntry>() == 31);
const _: () = assert!(core::mem::align_of::<AccountLayoutEntry>() == 1);

impl AccountLayoutEntry {
    /// Byte size of one entry on the wire.
    pub const SIZE: usize = 31;

    /// Construct an entry from native values.
    #[inline]
    pub fn new(
        disc: u8,
        version: u16,
        min_size: u32,
        fixed_size: u32,
        layout_id: u64,
        flags: u32,
        name_hash: [u8; 8],
    ) -> Self {
        Self {
            disc,
            version: WireU16::new(version),
            min_size: WireU32::new(min_size),
            fixed_size: WireU32::new(fixed_size),
            layout_id: WireU64::new(layout_id),
            flags: WireU32::new(flags),
            name_hash,
        }
    }

    /// View this entry as raw bytes.
    #[inline]
    pub fn as_bytes(&self) -> &[u8; Self::SIZE] {
        // SAFETY: `AccountLayoutEntry` is `Pod`, size `SIZE`, alignment 1.
        unsafe { &*(self as *const Self as *const [u8; Self::SIZE]) }
    }

    /// Whether the entry carries a given flag.
    #[inline]
    pub fn has_flag(&self, flag: u32) -> bool {
        self.flags.get() & flag != 0
    }
}

// SAFETY: all fields are alignment-1, every bit pattern valid, no padding.
unsafe impl Zeroable for AccountLayoutEntry {}
unsafe impl Pod for AccountLayoutEntry {}
// FixedLayout::SIZE defaults to size_of::<Self>(); the const asserts above pin
// the wire size to 31.
impl FixedLayout for AccountLayoutEntry {}

// ══════════════════════════════════════════════════════════════════════
//  ProgramManifestHeader -- the registry header
// ══════════════════════════════════════════════════════════════════════

/// The 80-byte header at the start of a binary registry account.
///
/// Followed by `account_count` contiguous [`AccountLayoutEntry`] records.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ProgramManifestHeader {
    /// `REGISTRY_MAGIC`.
    pub magic: [u8; 8],
    /// Registry wire-format version.
    pub version: WireU16,
    /// Number of `AccountLayoutEntry` records that follow.
    pub account_count: WireU16,
    /// Header flags (`HEADER_FLAG_*`).
    pub flags: WireU32,
    /// Deterministic hash linking this registry to the off-chain schema.
    pub schema_hash: [u8; 32],
    /// Deterministic hash of the entry table (drift/tamper detection).
    pub registry_hash: [u8; 32],
}

const _: () = assert!(core::mem::size_of::<ProgramManifestHeader>() == 80);
const _: () = assert!(core::mem::align_of::<ProgramManifestHeader>() == 1);

impl ProgramManifestHeader {
    /// Byte size of the header.
    pub const SIZE: usize = 80;

    /// View this header as raw bytes.
    #[inline]
    pub fn as_bytes(&self) -> &[u8; Self::SIZE] {
        // SAFETY: `ProgramManifestHeader` is `Pod`, size `SIZE`, alignment 1.
        unsafe { &*(self as *const Self as *const [u8; Self::SIZE]) }
    }

    /// Whether the magic matches `REGISTRY_MAGIC`.
    #[inline]
    pub fn magic_ok(&self) -> bool {
        self.magic == REGISTRY_MAGIC
    }

    /// Whether the header carries a given flag.
    #[inline]
    pub fn has_flag(&self, flag: u32) -> bool {
        self.flags.get() & flag != 0
    }
}

// SAFETY: all fields are alignment-1, every bit pattern valid, no padding.
unsafe impl Zeroable for ProgramManifestHeader {}
unsafe impl Pod for ProgramManifestHeader {}
// FixedLayout::SIZE defaults to size_of::<Self>(); the const asserts above pin
// the wire size to 80.
impl FixedLayout for ProgramManifestHeader {}

/// Required byte length for a registry with `count` entries.
#[inline]
pub const fn registry_len(count: usize) -> usize {
    ProgramManifestHeader::SIZE + count * AccountLayoutEntry::SIZE
}

// ══════════════════════════════════════════════════════════════════════
//  ProgramManifestView -- bounds-checked zero-copy reader
// ══════════════════════════════════════════════════════════════════════

/// A bounds-checked zero-copy reader over registry account bytes.
pub struct ProgramManifestView<'a> {
    header: &'a ProgramManifestHeader,
    entries: &'a [u8],
    count: usize,
}

impl<'a> ProgramManifestView<'a> {
    /// Parse and validate a registry from raw account bytes.
    ///
    /// Checks the magic, that the buffer holds the declared number of
    /// entries, and returns a view with bounds-checked entry access.
    pub fn parse(data: &'a [u8]) -> Result<Self, ProgramError> {
        if data.len() < ProgramManifestHeader::SIZE {
            return Err(ProgramError::AccountDataTooSmall);
        }
        // SAFETY: length checked; header is Pod, alignment 1.
        let header = unsafe { &*(data.as_ptr() as *const ProgramManifestHeader) };
        if !header.magic_ok() {
            return Err(ProgramError::InvalidAccountData);
        }
        if header.version.get() != REGISTRY_VERSION {
            return Err(ProgramError::InvalidAccountData);
        }
        let count = header.account_count.get() as usize;
        let need = registry_len(count);
        if data.len() < need {
            return Err(ProgramError::AccountDataTooSmall);
        }
        let entries = &data[ProgramManifestHeader::SIZE..need];
        Ok(Self {
            header,
            entries,
            count,
        })
    }

    /// The parsed header.
    #[inline]
    pub fn header(&self) -> &ProgramManifestHeader {
        self.header
    }

    /// Number of account-layout entries.
    #[inline]
    pub fn account_count(&self) -> usize {
        self.count
    }

    /// Borrow the `i`-th entry, or `None` if out of range.
    #[inline]
    pub fn entry(&self, i: usize) -> Option<&'a AccountLayoutEntry> {
        if i >= self.count {
            return None;
        }
        let start = i * AccountLayoutEntry::SIZE;
        let bytes = self.entries.get(start..start + AccountLayoutEntry::SIZE)?;
        // SAFETY: slice is exactly one entry; entry is Pod, alignment 1.
        Some(unsafe { &*(bytes.as_ptr() as *const AccountLayoutEntry) })
    }

    /// Iterate over all entries.
    #[inline]
    pub fn entries(&self) -> impl Iterator<Item = &'a AccountLayoutEntry> + '_ {
        (0..self.count).filter_map(move |i| self.entry(i))
    }

    /// Find the first entry with a given discriminator.
    ///
    /// Layouts that declare seeds all carry
    /// [`SEEDED_DISC`](hopper_runtime::layout::SEEDED_DISC); for those use
    /// [`find_account_type`](Self::find_account_type).
    #[inline]
    pub fn find_by_disc(&self, disc: u8) -> Option<&'a AccountLayoutEntry> {
        self.entries().find(|e| e.disc == disc)
    }

    /// Find the entry of one account type across versions of a program.
    ///
    /// An account type is its discriminator. Layouts that declare seeds
    /// share one discriminator, so a row that carries it is the same type
    /// as another only when the name hashes match too. Two such layouts
    /// with one name are told apart by fingerprint only; this returns the
    /// first, and the registry comparisons refuse to guess between them.
    #[inline]
    pub fn find_account_type(
        &self,
        disc: u8,
        name_hash: &[u8; 8],
    ) -> Option<&'a AccountLayoutEntry> {
        self.entries()
            .find(|e| same_account_type(e.disc, &e.name_hash, disc, name_hash))
    }

    /// Recompute the registry hash over the entry table.
    #[inline]
    pub fn compute_registry_hash(&self) -> [u8; 32] {
        expand_hash(self.entries)
    }

    /// Whether the stored `registry_hash` matches the entry table.
    #[inline]
    pub fn verify_registry_hash(&self) -> bool {
        self.header.registry_hash == self.compute_registry_hash()
    }
}

// ══════════════════════════════════════════════════════════════════════
//  Writer -- serialize a registry into a buffer
// ══════════════════════════════════════════════════════════════════════

/// Write a complete registry (header + entries) into `buf`.
///
/// Computes `registry_hash` over the serialized entries. Returns the
/// number of bytes written, or `AccountDataTooSmall` if `buf` is too
/// short.
pub fn write_registry(
    buf: &mut [u8],
    version: u16,
    flags: u32,
    schema_hash: &[u8; 32],
    entries: &[AccountLayoutEntry],
) -> Result<usize, ProgramError> {
    if version != REGISTRY_VERSION || entries.len() > u16::MAX as usize {
        return Err(ProgramError::InvalidArgument);
    }
    let total = registry_len(entries.len());
    if buf.len() < total {
        return Err(ProgramError::AccountDataTooSmall);
    }
    // Entries first, so we can hash them before stamping the header.
    let mut off = ProgramManifestHeader::SIZE;
    for e in entries {
        buf[off..off + AccountLayoutEntry::SIZE].copy_from_slice(e.as_bytes());
        off += AccountLayoutEntry::SIZE;
    }
    let registry_hash = expand_hash(&buf[ProgramManifestHeader::SIZE..total]);

    let header = ProgramManifestHeader {
        magic: REGISTRY_MAGIC,
        version: WireU16::new(version),
        account_count: WireU16::new(entries.len() as u16),
        flags: WireU32::new(flags),
        schema_hash: *schema_hash,
        registry_hash,
    };
    buf[..ProgramManifestHeader::SIZE].copy_from_slice(header.as_bytes());
    Ok(total)
}

// ══════════════════════════════════════════════════════════════════════
//  ManifestProfile -- how much registry machinery a program wants
// ══════════════════════════════════════════════════════════════════════

/// How a program opts into the metadata tiers.
///
/// Maps to `#[hopper::program(manifest = "...")]`. The macro emits the profile
/// intent as a constant; it does not install a registry lifecycle or upgrade
/// interceptor. Applications must provision, authenticate, call, and enforce
/// the relevant registry operations themselves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManifestProfile {
    /// Off-chain artifacts only (JSON / IDL / SDKs). No on-chain registry.
    Offchain,
    /// Intends application-managed publication and reads of a registry PDA.
    Onchain,
    /// Intends application-managed publication plus upgrade/migration policy
    /// based on an authenticated registry. This variant does not install the
    /// gate itself.
    Governed,
}

impl ManifestProfile {
    /// Whether this profile expresses intent to publish/read an
    /// application-managed on-chain registry PDA.
    #[inline]
    pub const fn publishes_onchain(self) -> bool {
        matches!(self, Self::Onchain | Self::Governed)
    }

    /// Whether this profile expresses intent to gate upgrades/migrations on
    /// an authenticated registry. The application must invoke and enforce it.
    #[inline]
    pub const fn gates_upgrades(self) -> bool {
        matches!(self, Self::Governed)
    }

    /// Canonical lowercase name (matches the macro attribute value).
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Offchain => "offchain",
            Self::Onchain => "onchain",
            Self::Governed => "governed",
        }
    }

    /// Parse from the macro attribute string.
    #[inline]
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "offchain" => Some(Self::Offchain),
            "onchain" => Some(Self::Onchain),
            "governed" => Some(Self::Governed),
            _ => None,
        }
    }

    /// The header flags this profile declares. An application that provisions
    /// a registry is responsible for writing and enforcing them.
    #[inline]
    pub const fn header_flags(self) -> u32 {
        match self {
            Self::Governed => HEADER_FLAG_GOVERNED,
            _ => 0,
        }
    }
}

impl ManifestProfile {
    /// Parse from the macro attribute string, failing closed on unknown
    /// values. Unlike [`from_str`](Self::from_str) this distinguishes an
    /// unknown profile (returned in the `Err`) so callers can surface a
    /// precise diagnostic.
    #[inline]
    pub fn try_parse(s: &str) -> Result<Self, ProgramError> {
        Self::from_str(s).ok_or(ProgramError::InvalidArgument)
    }

    /// Whether an application enforcing this profile should permit an upgrade
    /// producing `compat`. Calling this function does not intercept an upgrade.
    ///
    /// - `Offchain` / `Onchain` allow anything except a `Breaking` change.
    /// - `Governed` additionally blocks `MigrationRequired` unless an
    ///   explicit migration has been registered (the caller is responsible
    ///   for re-classifying a registered migration as `Additive`).
    #[inline]
    pub const fn permits_upgrade(self, compat: RegistryCompat) -> bool {
        match self {
            Self::Offchain | Self::Onchain => !matches!(compat, RegistryCompat::Breaking),
            Self::Governed => {
                matches!(compat, RegistryCompat::Unchanged | RegistryCompat::Additive)
            }
        }
    }
}

impl Default for ManifestProfile {
    #[inline]
    fn default() -> Self {
        Self::Offchain
    }
}

// ══════════════════════════════════════════════════════════════════════
//  Registry compatibility -- diff two registry snapshots
// ══════════════════════════════════════════════════════════════════════

/// Compatibility verdict between two registry snapshots (or two entries).
///
/// Variants are ordered by increasing severity, so combining several
/// per-entry verdicts is a `max`. A governed upgrade gate consults
/// [`ManifestProfile::permits_upgrade`] with the combined verdict.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RegistryCompat {
    /// Entry tables are byte-identical.
    Unchanged,
    /// Only new account types were added; every existing row is unchanged.
    Additive,
    /// An existing account type changed in a forward-compatible way that
    /// still needs a migration (version bump with the same `layout_id`, or
    /// a grown `fixed_size`).
    MigrationRequired,
    /// An existing account type changed incompatibly: a discriminator now
    /// maps to a different `layout_id`, a body shrank, the compact/headered
    /// flag flipped, or a previously-present type was removed.
    Breaking,
}

impl RegistryCompat {
    /// The more severe of two verdicts.
    #[inline]
    pub fn worst(self, other: Self) -> Self {
        if self >= other {
            self
        } else {
            other
        }
    }
}

/// The compact/headered shape bits that may never change in place.
const ENTRY_SHAPE_FLAGS: u32 = ENTRY_FLAG_COMPACT
    | ENTRY_FLAG_HEADERED
    | ENTRY_FLAG_DYNAMIC_TAIL
    | ENTRY_FLAG_EPOCH16
    | ENTRY_FLAG_EPOCH8
    | ENTRY_FLAG_PACKED_EPOCH
    | ENTRY_FLAG_TAG9
    | ENTRY_FLAG_TAG0
    | ENTRY_FLAG_FINAL_TAG;

/// Classify the change from `old` to `new` for one account type.
///
/// Both entries are assumed to share a discriminator (the caller matches
/// them up). The verdict captures whether redeploying `new` over `old`
/// is safe, needs a migration, or breaks existing accounts.
pub fn diff_entry(old: &AccountLayoutEntry, new: &AccountLayoutEntry) -> RegistryCompat {
    if old == new {
        return RegistryCompat::Unchanged;
    }
    // A discriminator that now maps to a different wire layout, or whose
    // structural shape flipped, breaks every account already on chain.
    if old.layout_id != new.layout_id
        || (old.flags.get() & ENTRY_SHAPE_FLAGS) != (new.flags.get() & ENTRY_SHAPE_FLAGS)
    {
        return RegistryCompat::Breaking;
    }
    // A body that shrank invalidates existing accounts; a body that grew is
    // a migration (the loader's min_size check rejects stale-short accounts).
    if new.fixed_size.get() < old.fixed_size.get() || new.min_size.get() < old.min_size.get() {
        return RegistryCompat::Breaking;
    }
    if new.fixed_size.get() > old.fixed_size.get() || new.version.get() > old.version.get() {
        return RegistryCompat::MigrationRequired;
    }
    // Same shape and sizes, only non-structural metadata differs (e.g. a
    // deprecated flag or name hash). Treat as a migration to be safe.
    RegistryCompat::MigrationRequired
}

/// Whether two rows describe the same account type: the same
/// discriminator, and for the discriminator that layouts which declare
/// seeds share, the same name hash.
#[inline]
fn same_account_type(disc: u8, name_hash: &[u8; 8], other: u8, other_name_hash: &[u8; 8]) -> bool {
    disc == other && (disc != hopper_runtime::layout::SEEDED_DISC || name_hash == other_name_hash)
}

/// How an account type on one side of a comparison pairs with a registry.
enum Pairing<'a> {
    /// The registry has no row of the type.
    Missing,
    /// This row is the type.
    With(&'a AccountLayoutEntry),
    /// Layouts that declare seeds share a discriminator and are paired by
    /// name. More than one row here, or more than one layout on the other
    /// side, has the name, and none has the same fingerprint, so which row
    /// is the type cannot be told.
    Ambiguous,
}

/// How many rows of `view` are the account type `(disc, name_hash)`.
fn rows_of_type(view: &ProgramManifestView<'_>, disc: u8, name_hash: &[u8; 8]) -> usize {
    view.entries()
        .filter(|e| same_account_type(e.disc, &e.name_hash, disc, name_hash))
        .count()
}

/// Pair an account type with a row of `view`.
///
/// `layout_id` is the type's fingerprint as the registry stores it, and
/// `siblings` is how many layouts on the type's own side carry its
/// discriminator and name. For every discriminator but the one layouts that
/// declare seeds share, the first row with the discriminator is the type.
/// Under that one, a row with the same name and fingerprint is, and
/// otherwise the row with the name when the name is unique on both sides.
fn pair_with_row<'a>(
    view: &ProgramManifestView<'a>,
    disc: u8,
    name_hash: &[u8; 8],
    layout_id: u64,
    siblings: usize,
) -> Pairing<'a> {
    if disc != hopper_runtime::layout::SEEDED_DISC {
        return match view.find_by_disc(disc) {
            Some(entry) => Pairing::With(entry),
            None => Pairing::Missing,
        };
    }
    let mut named: Option<&'a AccountLayoutEntry> = None;
    let mut count = 0usize;
    for entry in view.entries() {
        if entry.disc == disc && entry.name_hash == *name_hash {
            if entry.layout_id.get() == layout_id {
                return Pairing::With(entry);
            }
            count += 1;
            named = Some(entry);
        }
    }
    match named {
        None => Pairing::Missing,
        Some(entry) if count == 1 && siblings == 1 => Pairing::With(entry),
        Some(_) => Pairing::Ambiguous,
    }
}

/// Classify the change from registry `old` to registry `new`.
///
/// Walks both entry tables (no allocation): every old account type must
/// still be present and compatible, and any brand-new one is additive. An
/// account type is its discriminator, or its discriminator and name for
/// layouts that declare seeds, which share one. A pairing that cannot be
/// told is `Breaking`. The returned verdict is the worst across all rows.
pub fn diff_registries(
    old: &ProgramManifestView<'_>,
    new: &ProgramManifestView<'_>,
) -> RegistryCompat {
    let mut verdict = RegistryCompat::Unchanged;

    for old_entry in old.entries() {
        let siblings = rows_of_type(old, old_entry.disc, &old_entry.name_hash);
        match pair_with_row(
            new,
            old_entry.disc,
            &old_entry.name_hash,
            old_entry.layout_id.get(),
            siblings,
        ) {
            Pairing::With(new_entry) => verdict = verdict.worst(diff_entry(old_entry, new_entry)),
            // A type that used to exist is gone: existing accounts orphaned.
            Pairing::Missing | Pairing::Ambiguous => {
                verdict = verdict.worst(RegistryCompat::Breaking)
            }
        }
    }

    for new_entry in new.entries() {
        let siblings = rows_of_type(new, new_entry.disc, &new_entry.name_hash);
        match pair_with_row(
            old,
            new_entry.disc,
            &new_entry.name_hash,
            new_entry.layout_id.get(),
            siblings,
        ) {
            Pairing::With(_) => {}
            Pairing::Missing => verdict = verdict.worst(RegistryCompat::Additive),
            Pairing::Ambiguous => verdict = verdict.worst(RegistryCompat::Breaking),
        }
    }

    verdict
}

/// How many of `descriptors` are the account type `(disc, name_hash)`.
fn descriptors_of_type(descriptors: &[AccountDescriptor], disc: u8, name_hash: &[u8; 8]) -> usize {
    descriptors
        .iter()
        .filter(|d| same_account_type(d.disc, &d.name_hash, disc, name_hash))
        .count()
}

/// Whether an on-chain row is still described by `descriptors`: for the
/// discriminator layouts that declare seeds share, by one with its name and
/// fingerprint, or by the only one with its name when the row is the only
/// row with it.
fn row_is_described(
    descriptors: &[AccountDescriptor],
    onchain: &ProgramManifestView<'_>,
    entry: &AccountLayoutEntry,
) -> bool {
    if entry.disc != hopper_runtime::layout::SEEDED_DISC {
        return descriptors.iter().any(|d| d.disc == entry.disc);
    }
    let same_fingerprint = descriptors.iter().any(|d| {
        d.disc == entry.disc
            && d.name_hash == entry.name_hash
            && u64::from_le_bytes(d.layout_id) == entry.layout_id.get()
    });
    same_fingerprint
        || (descriptors_of_type(descriptors, entry.disc, &entry.name_hash) == 1
            && rows_of_type(onchain, entry.disc, &entry.name_hash) == 1)
}

/// Hash-consistency helper for an application-defined governed-upgrade gate.
///
/// Returns `true` only if the stored `registry_hash` matches the entry table
/// and both stored hashes equal caller-supplied expected values. The caller
/// must authenticate the registry, source those values from a trusted release
/// artifact, and enforce the result. This function neither binds nor verifies
/// the deployed binary and does not intercept a loader upgrade.
pub fn registry_matches(
    view: &ProgramManifestView<'_>,
    expected_schema_hash: &[u8; 32],
    expected_registry_hash: &[u8; 32],
) -> bool {
    view.verify_registry_hash()
        && &view.header().schema_hash == expected_schema_hash
        && &view.header().registry_hash == expected_registry_hash
}

// ══════════════════════════════════════════════════════════════════════
//  AccountDescriptor / LayoutDescriptor -- the one-source-of-truth view
// ══════════════════════════════════════════════════════════════════════

/// A compile-time metadata description of one account layout.
///
/// Hopper's macros derive this descriptor, the actual loader traits/helpers,
/// field offsets, and schema metadata in parallel from the same declaration.
/// The registry row delegates to this descriptor. Existing typed loaders do
/// not consume it directly, and its [`Self::validate`] method is only a
/// minimum-length-plus-discriminator helper, not full headered or fixed-compact
/// validation. The value is fully `const` and reads no on-chain registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccountDescriptor {
    /// Account type name (matches the Rust struct identifier).
    pub name: &'static str,
    /// Deterministic 8-byte hash of `name` (Tier-2 row key).
    pub name_hash: [u8; 8],
    /// Discriminator stored at byte 0.
    pub disc: u8,
    /// Layout/schema version.
    pub version: u16,
    /// Fixed body size in bytes (the zero-copy struct, no header/disc).
    pub body_size: u32,
    /// Minimum account data length to load this type (header/disc + body).
    pub min_size: u32,
    /// Byte offset at which the typed body begins (`1` compact, `16`
    /// headered). The discriminator is always at byte 0.
    pub body_offset: u8,
    /// First 8 bytes of the layout fingerprint.
    pub layout_id: [u8; 8],
    /// Entry flags (`ENTRY_FLAG_*`): the structural shape of the layout.
    pub flags: u32,
    /// The lengths of the later revisions of a layout with no header,
    /// shortest first: an account of the layout is `min_size` long or one
    /// of these, and its tag is its last byte. Empty for every other
    /// layout. Neither the fingerprint nor the registry row includes it.
    pub later: &'static [usize],
}

impl AccountDescriptor {
    /// Build a descriptor for a compact `[disc:u8][body]` layout.
    #[inline]
    pub const fn compact(
        name: &'static str,
        disc: u8,
        version: u16,
        body_size: u32,
        layout_id: [u8; 8],
    ) -> Self {
        Self {
            name,
            name_hash: name_hash(name),
            disc,
            version,
            body_size,
            min_size: hopper_runtime::COMPACT_BODY_OFFSET as u32 + body_size,
            body_offset: hopper_runtime::COMPACT_BODY_OFFSET as u8,
            layout_id,
            flags: ENTRY_FLAG_COMPACT,
            later: &[],
        }
    }

    /// Build a descriptor for a headered layout (16-byte `HopperHeader`).
    #[inline]
    pub const fn headered(
        name: &'static str,
        disc: u8,
        version: u16,
        body_size: u32,
        layout_id: [u8; 8],
    ) -> Self {
        let header_len = crate::account::HEADER_LEN as u32;
        Self {
            name,
            name_hash: name_hash(name),
            disc,
            version,
            body_size,
            min_size: header_len + body_size,
            body_offset: crate::account::HEADER_LEN as u8,
            layout_id,
            flags: ENTRY_FLAG_HEADERED,
            later: &[],
        }
    }

    /// Store the discriminator, version and epoch in byte zero.
    pub const fn with_tag9(mut self) -> Self {
        self.flags |= ENTRY_FLAG_TAG9;
        self.body_offset = hopper_runtime::layout::TAG9_HEADER_LEN as u8;
        self.min_size = self.body_offset as u32 + self.body_size;
        self
    }

    /// No leading header: the body starts at byte zero, nothing stored
    /// names the layout, and the account is exactly `min_size` long.
    pub const fn with_tag0(mut self) -> Self {
        self.flags = (self.flags & !ENTRY_FLAG_HEADERED) | ENTRY_FLAG_TAG0;
        self.body_offset = hopper_runtime::layout::TAG0_HEADER_LEN as u8;
        self.min_size = self.body_offset as u32 + self.body_size;
        self
    }

    /// The last byte of a layout with no header is its final tag.
    pub const fn with_final_tag(mut self) -> Self {
        self.flags |= ENTRY_FLAG_FINAL_TAG;
        self
    }

    /// Require the signing bump immediately before the final tag.
    pub const fn with_kept_bump(mut self) -> Self {
        self.flags |= CHECK_KEPT_BUMP;
        self
    }

    /// The lengths of the later revisions of a layout with no header. A
    /// kept bump stays where the first revision put it.
    pub const fn with_later(mut self, later: &'static [usize]) -> Self {
        self.later = later;
        self
    }

    /// The tag that closes an account of this layout, when it has one.
    pub const fn final_tag(&self) -> Option<u8> {
        if self.flags & ENTRY_FLAG_FINAL_TAG != 0 {
            Some(hopper_runtime::layout::seeded_tag(self.layout_id))
        } else {
            None
        }
    }

    /// Store version and epoch in one byte.
    pub const fn with_packed_epoch(mut self) -> Self {
        self.flags |= ENTRY_FLAG_PACKED_EPOCH;
        self.body_offset = hopper_runtime::layout::PACKED_HEADER_LEN as u8;
        self.min_size = self.body_offset as u32 + self.body_size;
        self
    }

    /// Store a one-byte epoch before the eight-byte layout ID.
    pub const fn with_epoch8(mut self) -> Self {
        self.flags |= ENTRY_FLAG_EPOCH8;
        self.body_offset = hopper_runtime::layout::EPOCH8_HEADER_LEN as u8;
        self.min_size = self.body_offset as u32 + self.body_size;
        self
    }

    /// Store the schema epoch in the fixed header's flag word.
    pub const fn with_epoch16(mut self) -> Self {
        self.flags |= ENTRY_FLAG_EPOCH16;
        self.body_offset = hopper_runtime::layout::EPOCH16_HEADER_LEN as u8;
        self.min_size = self.body_offset as u32 + self.body_size;
        self
    }

    /// Mark this layout as carrying a variable-length tail. `min_size`
    /// stays the fixed prefix length (the loader rejects anything shorter);
    /// the tail lives beyond it.
    #[inline]
    pub const fn with_dynamic_tail(mut self) -> Self {
        self.flags |= ENTRY_FLAG_DYNAMIC_TAIL;
        self
    }

    /// Mark this layout as deprecated (readable, not writable).
    #[inline]
    pub const fn deprecated(mut self) -> Self {
        self.flags |= ENTRY_FLAG_DEPRECATED;
        self
    }

    /// Whether this descriptor is a compact `[disc][body]` layout.
    #[inline]
    pub const fn is_compact(self) -> bool {
        self.flags & ENTRY_FLAG_COMPACT != 0
    }

    /// Whether this descriptor is a 16-byte-headered layout.
    #[inline]
    pub const fn is_headered(self) -> bool {
        self.flags & ENTRY_FLAG_HEADERED != 0
    }

    /// Whether this descriptor carries a dynamic tail.
    #[inline]
    pub const fn has_dynamic_tail(self) -> bool {
        self.flags & ENTRY_FLAG_DYNAMIC_TAIL != 0
    }

    /// The Tier-2 registry row for this layout. Single source of truth:
    /// the macro-generated `registry_entry()` delegates here.
    #[inline]
    pub fn registry_entry(self) -> AccountLayoutEntry {
        AccountLayoutEntry::new(
            self.disc,
            self.version,
            self.min_size,
            self.body_size,
            u64::from_le_bytes(self.layout_id),
            self.flags & !CHECK_KEPT_BUMP,
            self.name_hash,
        )
    }

    /// Check the minimum length and discriminator without a registry read.
    /// Headerless accounts require exact length and any trailing identity bytes.
    /// Headered accounts still need a full version and fingerprint check.
    #[inline(always)]
    pub fn validate(self, data: &[u8]) -> Result<(), ProgramError> {
        check_layout_bytes(
            self.flags,
            self.disc,
            self.min_size,
            self.later,
            self.layout_id,
            data,
        )
    }

    /// A deterministic [`LayoutFingerprint`] available to off-chain tooling.
    /// `const`: a caller can embed it and, after separately obtaining trusted
    /// advertised metadata, compare the two without recomputing the descriptor.
    /// The current main client-generator pipeline consumes `hopper_schema::LayoutManifest`
    /// rather than this value. This method does not fetch or authenticate a
    /// registry. It folds in wire-identity fields but never the `deprecated`
    /// lifecycle bit, so deprecating a layout does not change its identity.
    pub const fn fingerprint(self) -> LayoutFingerprint {
        // Canonical 32-byte wire-identity encoding (shape flags only).
        let mut buf = [0u8; 32];
        let mut i = 0;
        while i < 8 {
            buf[i] = self.name_hash[i];
            i += 1;
        }
        buf[8] = self.disc;
        let v = self.version.to_le_bytes();
        buf[9] = v[0];
        buf[10] = v[1];
        let bs = self.body_size.to_le_bytes();
        buf[11] = bs[0];
        buf[12] = bs[1];
        buf[13] = bs[2];
        buf[14] = bs[3];
        let ms = self.min_size.to_le_bytes();
        buf[15] = ms[0];
        buf[16] = ms[1];
        buf[17] = ms[2];
        buf[18] = ms[3];
        buf[19] = self.body_offset;
        let sf = (self.flags & ENTRY_SHAPE_FLAGS).to_le_bytes();
        buf[20] = sf[0];
        buf[21] = sf[1];
        buf[22] = sf[2];
        buf[23] = sf[3];
        let mut j = 0;
        while j < 8 {
            buf[24 + j] = self.layout_id[j];
            j += 1;
        }
        let digest = expand_hash(&buf);
        let mut fp = [0u8; 16];
        let mut k = 0;
        while k < 16 {
            fp[k] = digest[k];
            k += 1;
        }
        LayoutFingerprint(fp)
    }

    /// Project this descriptor into a [`DescriptorIdlNode`] for optional
    /// IDL/Codama-style tooling. The macro generates this descriptor and the
    /// typed loader from the same declaration; the loader does not consume the
    /// node directly.
    #[inline]
    pub const fn idl_node(self) -> DescriptorIdlNode {
        DescriptorIdlNode {
            name: self.name,
            disc: self.disc,
            version: self.version,
            body_offset: self.body_offset,
            body_size: self.body_size,
            min_size: self.min_size,
            kind: if self.is_compact() {
                LayoutKind::Compact
            } else if self.flags & ENTRY_FLAG_TAG0 != 0 {
                LayoutKind::Bare
            } else {
                LayoutKind::Headered
            },
            final_tag: self.final_tag(),
            has_dynamic_tail: self.has_dynamic_tail(),
            deprecated: self.flags & ENTRY_FLAG_DEPRECATED != 0,
            layout_id: self.layout_id,
            fingerprint: self.fingerprint(),
        }
    }

    /// A forward-looking direct-mapping account-data cost profile at an
    /// observed current account length. The length is clamped up to
    /// `min_size`, so an invalid short observation cannot understate cost.
    ///
    /// Dynamic-tail cost cannot be derived from the descriptor alone: a first
    /// write may clone the account's full current data, not just its prefix.
    #[inline]
    pub const fn cost_profile(self, current_data_len: u32) -> CostProfile {
        let data_bytes = if current_data_len < self.min_size {
            self.min_size
        } else {
            current_data_len
        };
        CostProfile {
            cow_copy_bytes: data_bytes,
            class: SizeClass::of(data_bytes),
            growable: self.has_dynamic_tail(),
        }
    }

    /// An advisory lint at an observed current account length under the
    /// direct-mapping account-data model. Large fixed layouts make first-write
    /// CoW copies expensive; growable large layouts also carry realloc risk.
    #[inline]
    pub const fn cost_lint(self, current_data_len: u32) -> CostLint {
        let class = self.cost_profile(current_data_len).class;
        if self.has_dynamic_tail() {
            match class {
                SizeClass::Large | SizeClass::VeryLarge => return CostLint::ExpensiveGrowth,
                _ => {}
            }
        }
        match class {
            SizeClass::Large | SizeClass::VeryLarge => CostLint::LargeFixedCopy,
            _ => CostLint::Ok,
        }
    }
}

/// Metadata descriptor implemented by Hopper account types, compact or
/// headered, for enumeration and registry/tooling projections.
///
/// The macros emit this impl alongside the actual typed loader impl and field
/// offsets from the same declaration. [`Self::registry_entry`] delegates to the
/// descriptor; [`Self::validate_hot`] is only the limited shape helper described
/// on [`AccountDescriptor::validate`]. Persisted registries and separately
/// supplied field maps still require validation by their consumers.
pub trait LayoutDescriptor {
    /// The compile-time descriptor for this layout.
    const DESCRIPTOR: AccountDescriptor;

    /// The Tier-2 registry row for this layout.
    #[inline]
    fn registry_entry() -> AccountLayoutEntry {
        Self::DESCRIPTOR.registry_entry()
    }

    /// Hot-path length + discriminator check, no registry read.
    #[inline(always)]
    fn validate_hot(data: &[u8]) -> Result<(), ProgramError> {
        Self::DESCRIPTOR.validate(data)
    }

    /// Descriptor fingerprint available to off-chain tooling. The current
    /// client generators use `LayoutManifest` metadata instead. Registry
    /// retrieval and authentication remain the caller's responsibility.
    #[inline]
    fn fingerprint() -> LayoutFingerprint {
        Self::DESCRIPTOR.fingerprint()
    }

    /// An IDL/Codama-style projection available to off-chain codegen.
    #[inline]
    fn idl_node() -> DescriptorIdlNode {
        Self::DESCRIPTOR.idl_node()
    }

    /// The forward-looking direct-mapping account-data cost profile at an
    /// observed current account length.
    #[inline]
    fn cost_profile(current_data_len: u32) -> CostProfile {
        Self::DESCRIPTOR.cost_profile(current_data_len)
    }
}

/// Classify deploying a set of *generated* descriptors over an *on-chain*
/// registry, for the governed-upgrade gate. No allocation: both sides are
/// walked in place.
///
/// - An on-chain discriminator with no matching descriptor means a type
///   was removed: `Breaking`.
/// - A descriptor with no on-chain row is a new type: `Additive`.
/// - A descriptor that matches an on-chain row is classified by
///   [`diff_entry`] (on-chain row is the `old` side).
///
/// The result is the worst verdict across all rows; feed it to
/// [`ManifestProfile::permits_upgrade`].
pub fn diff_descriptors_vs_registry(
    descriptors: &[AccountDescriptor],
    onchain: &ProgramManifestView<'_>,
) -> RegistryCompat {
    diff_descriptors_with(descriptors, onchain, diff_entry)
}

/// The walk both descriptor diffs make. `classify` judges a descriptor
/// against the on-chain row it is paired with, the row first.
fn diff_descriptors_with(
    descriptors: &[AccountDescriptor],
    onchain: &ProgramManifestView<'_>,
    classify: impl Fn(&AccountLayoutEntry, &AccountLayoutEntry) -> RegistryCompat,
) -> RegistryCompat {
    let mut verdict = RegistryCompat::Unchanged;

    for entry in onchain.entries() {
        if !row_is_described(descriptors, onchain, entry) {
            verdict = verdict.worst(RegistryCompat::Breaking);
        }
    }

    for d in descriptors {
        let siblings = descriptors_of_type(descriptors, d.disc, &d.name_hash);
        let row = d.registry_entry();
        verdict = verdict.worst(
            match pair_with_row(onchain, d.disc, &d.name_hash, row.layout_id.get(), siblings) {
                Pairing::With(entry) => classify(entry, &row),
                Pairing::Missing => RegistryCompat::Additive,
                Pairing::Ambiguous => RegistryCompat::Breaking,
            },
        );
    }

    verdict
}

// ══════════════════════════════════════════════════════════════════════
//  Client decode fingerprint
// ══════════════════════════════════════════════════════════════════════

/// A 16-byte deterministic identity for one wire layout. Off-chain tooling can
/// embed it as external metadata. A transport-aware caller that separately
/// obtains and authenticates an advertised layout can compare the two before
/// decoding. This type neither retrieves nor authenticates an on-chain
/// registry; byte-level generated guards remain responsible for rejecting
/// malformed account data.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LayoutFingerprint(pub [u8; 16]);

impl LayoutFingerprint {
    /// The raw 16 bytes.
    #[inline]
    pub const fn as_bytes(self) -> [u8; 16] {
        self.0
    }

    /// Lowercase-hex encoding (32 ASCII bytes), for embedding the
    /// fingerprint in generated client source as a string literal.
    pub const fn to_hex(self) -> [u8; 32] {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut out = [0u8; 32];
        let mut i = 0;
        while i < 16 {
            out[i * 2] = HEX[(self.0[i] >> 4) as usize];
            out[i * 2 + 1] = HEX[(self.0[i] & 0x0f) as usize];
            i += 1;
        }
        out
    }
}

// ══════════════════════════════════════════════════════════════════════
//  Loaded-accounts data-size budgeting (setLoadedAccountsDataSizeLimit)
// ══════════════════════════════════════════════════════════════════════

/// Sum the minimum loaded byte size of a set of account layouts.
///
/// The descriptor-sourced floor for a transaction's
/// `setLoadedAccountsDataSizeLimit`: every listed account contributes at
/// least its `min_size` (header/disc + fixed body). Saturating.
pub fn min_loaded_data_size(descriptors: &[AccountDescriptor]) -> u64 {
    let mut total: u64 = 0;
    let mut i = 0;
    while i < descriptors.len() {
        total = total.saturating_add(descriptors[i].min_size as u64);
        i += 1;
    }
    total
}

/// Recommend a `setLoadedAccountsDataSizeLimit` value from descriptors.
///
/// Starts from [`min_loaded_data_size`], adds `tail_headroom` bytes for each
/// dynamic-tail layout (whose on-wire length exceeds the fixed prefix the
/// descriptor records), and adds a flat `extra` margin for loaders,
/// programs, and sysvars the descriptor set does not model. Saturating; the
/// caller clamps to the runtime maximum.
pub fn recommend_loaded_data_limit(
    descriptors: &[AccountDescriptor],
    tail_headroom: u32,
    extra: u32,
) -> u64 {
    let mut total = min_loaded_data_size(descriptors);
    let mut i = 0;
    while i < descriptors.len() {
        if descriptors[i].has_dynamic_tail() {
            total = total.saturating_add(tail_headroom as u64);
        }
        i += 1;
    }
    total.saturating_add(extra as u64)
}

// ══════════════════════════════════════════════════════════════════════
//  Dynamic-tail-aware layout change classification
// ══════════════════════════════════════════════════════════════════════

/// A precise, conservative classification of how one layout row changed
/// between two registry generations -- finer-grained than [`RegistryCompat`].
///
/// Registry rows do not record a dynamic tail's capacity or policy, so a
/// version bump cannot safely be classified as a capacity-only change.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LayoutChange {
    /// Byte-identical.
    Unchanged,
    /// Only the name hash changed (rename); wire layout identical.
    NameOnly,
    /// Version bumped while the committed shape and sizes stayed unchanged.
    /// The reason for the bump is not represented by the registry row.
    VersionBump,
    /// The fixed prefix grew: the loader's `min_size` check rejects
    /// stale-short accounts until they are migrated / realloced.
    FixedPrefixGrew,
    /// The fixed prefix shrank: existing accounts are now invalid.
    FixedPrefixShrank,
    /// The structural shape flipped (compact <-> headered, or fixed <->
    /// dynamic-tail).
    ShapeFlipped,
    /// The layout fingerprint changed: a different wire type at this disc.
    IdentityChanged,
}

impl LayoutChange {
    /// Map the precise change to the coarse upgrade verdict. Only facts
    /// represented by the registry row influence this mapping.
    #[inline]
    pub const fn compat(self) -> RegistryCompat {
        match self {
            LayoutChange::Unchanged => RegistryCompat::Unchanged,
            LayoutChange::NameOnly => RegistryCompat::Additive,
            LayoutChange::VersionBump | LayoutChange::FixedPrefixGrew => {
                RegistryCompat::MigrationRequired
            }
            LayoutChange::FixedPrefixShrank
            | LayoutChange::ShapeFlipped
            | LayoutChange::IdentityChanged => RegistryCompat::Breaking,
        }
    }
}

/// Classify the change between two registry rows sharing a discriminator.
/// This deliberately does not infer a dynamic-tail capacity-only change:
/// capacity and policy are absent from [`AccountLayoutEntry`].
pub fn classify_entry_change(old: &AccountLayoutEntry, new: &AccountLayoutEntry) -> LayoutChange {
    if old == new {
        return LayoutChange::Unchanged;
    }
    if old.layout_id != new.layout_id {
        return LayoutChange::IdentityChanged;
    }
    if (old.flags.get() & ENTRY_SHAPE_FLAGS) != (new.flags.get() & ENTRY_SHAPE_FLAGS) {
        return LayoutChange::ShapeFlipped;
    }
    if new.fixed_size.get() < old.fixed_size.get() || new.min_size.get() < old.min_size.get() {
        return LayoutChange::FixedPrefixShrank;
    }
    if new.fixed_size.get() > old.fixed_size.get() || new.min_size.get() > old.min_size.get() {
        return LayoutChange::FixedPrefixGrew;
    }
    // Same identity, shape, and sizes: only version/name metadata differs.
    // The registry does not encode why a version changed, so both fixed and
    // dynamic layouts require migration review.
    if new.version.get() != old.version.get() {
        return LayoutChange::VersionBump;
    }
    LayoutChange::NameOnly
}

/// Detailed variant of [`diff_descriptors_vs_registry`]: classifies each
/// matched row with [`classify_entry_change`]. Removal and addition rules are
/// identical; returns the worst verdict. A version bump remains
/// `MigrationRequired`, including for dynamic-tail rows, because the registry
/// does not commit the reason for the bump.
pub fn diff_descriptors_vs_registry_detailed(
    descriptors: &[AccountDescriptor],
    onchain: &ProgramManifestView<'_>,
) -> RegistryCompat {
    diff_descriptors_with(descriptors, onchain, |row, described| {
        classify_entry_change(row, described).compat()
    })
}

// ══════════════════════════════════════════════════════════════════════
//  CoW / account-data-cost layout linting
// ══════════════════════════════════════════════════════════════════════

/// Inclusive upper byte bound for the `Small` size class.
pub const SIZE_CLASS_SMALL_MAX: u32 = 256;
/// Inclusive upper byte bound for the `Medium` size class.
pub const SIZE_CLASS_MEDIUM_MAX: u32 = 4 * 1024;
/// Inclusive upper byte bound for the `Large` size class (one CPI realloc
/// step under the current 10 KiB-per-instruction growth cap).
pub const SIZE_CLASS_LARGE_MAX: u32 = 10 * 1024;

/// Coarse size class for an account layout, aligned with the direct-mapping
/// cost gradient: reads are ~free, the first write copies the whole account
/// (copy-on-write), and growth (realloc) is the most expensive operation.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SizeClass {
    /// `<= SIZE_CLASS_SMALL_MAX`: copy-on-first-write is cheap.
    Small,
    /// `<= SIZE_CLASS_MEDIUM_MAX`.
    Medium,
    /// `<= SIZE_CLASS_LARGE_MAX`.
    Large,
    /// Above the large bound: every first-write copy is costly; keep off
    /// hot write paths.
    VeryLarge,
}

impl SizeClass {
    /// Classify a fixed byte size.
    #[inline]
    pub const fn of(bytes: u32) -> Self {
        if bytes <= SIZE_CLASS_SMALL_MAX {
            SizeClass::Small
        } else if bytes <= SIZE_CLASS_MEDIUM_MAX {
            SizeClass::Medium
        } else if bytes <= SIZE_CLASS_LARGE_MAX {
            SizeClass::Large
        } else {
            SizeClass::VeryLarge
        }
    }
}

/// A cost profile at an observed account length under the direct-mapping
/// account model. This models active test-cluster/upcoming runtime behavior;
/// it is not a Mainnet CU quote.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CostProfile {
    /// Current account-data bytes that a first-write copy-on-write operation
    /// may clone. The supplied observation is clamped to the layout's
    /// `min_size`; for a valid fixed layout the two are equal.
    pub cow_copy_bytes: u32,
    /// Size class of the current, clamped account data.
    pub class: SizeClass,
    /// Whether the layout can grow (dynamic tail), so future cost can exceed
    /// this current-length snapshot and realloc may add further work.
    pub growable: bool,
}

/// An advisory lint verdict for a layout under the account-data cost model.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CostLint {
    /// No concern: small/medium fixed layout.
    Ok,
    /// Large fixed layout: first-write CoW copies are non-trivial. Keep it
    /// off the hottest write paths, or split hot fields into a small account.
    LargeFixedCopy,
    /// Growable and already large: realloc growth is expensive and may
    /// exceed per-instruction growth limits. Consider a paged design.
    ExpensiveGrowth,
}

// ══════════════════════════════════════════════════════════════════════
//  IDL / Codama export hook
// ══════════════════════════════════════════════════════════════════════

/// The structural kind of a layout, for IDL / codegen consumers.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LayoutKind {
    /// Tier-1 compact `[disc:u8][body]`.
    Compact,
    /// 16-byte-headered.
    Headered,
    /// No header: the body is the whole account, or the body and one
    /// final tag byte.
    Bare,
}

/// A minimal, stable, `no_std` projection of an [`AccountDescriptor`] for
/// IDL/Codama-style tooling. It is an available emitter building block; the
/// current primary CLI and six-language client pipeline use `LayoutManifest`
/// instead. The macro derives both forms from one declaration, but callers must
/// still keep separately supplied field maps and persisted metadata coherent.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DescriptorIdlNode {
    /// Account type name.
    pub name: &'static str,
    /// Discriminator byte.
    pub disc: u8,
    /// Layout version.
    pub version: u16,
    /// Byte offset of the typed body (after disc / header).
    pub body_offset: u8,
    /// Fixed body size.
    pub body_size: u32,
    /// Minimum total account size.
    pub min_size: u32,
    /// Structural kind.
    pub kind: LayoutKind,
    /// The byte that closes an account of a [`LayoutKind::Bare`] layout
    /// which stores its seeds.
    pub final_tag: Option<u8>,
    /// Whether a variable-length tail follows the fixed body.
    pub has_dynamic_tail: bool,
    /// Whether the layout is deprecated.
    pub deprecated: bool,
    /// 8-byte layout id.
    pub layout_id: [u8; 8],
    /// 16-byte client decode fingerprint.
    pub fingerprint: LayoutFingerprint,
}

// ══════════════════════════════════════════════════════════════════════
//  Account groups: several descriptors validated as one unit
// ══════════════════════════════════════════════════════════════════════

/// A named, ordered set of [`AccountDescriptor`]s validated as one unit.
///
/// A group is a `const` value that composes several descriptors and
/// exposes the surfaces a single one does: a fingerprint, validation, a
/// loaded-data-size budget and an IDL projection. An instruction that
/// touches several accounts can pin and size all of them from one constant.
///
/// The group is **positional**: member `i` describes the account at index
/// `i` in the instruction's account list. The composite fingerprint folds
/// each member's fingerprint *in order* with a length prefix, so reordering
/// or adding members changes the group identity (a client embeds the group
/// fingerprint and fails closed if the program advertises a different
/// composition).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DescriptorGroup<'a> {
    /// Group name (e.g. the instruction or composite-account name).
    pub name: &'a str,
    /// Ordered member descriptors; member `i` is account `i`.
    pub members: &'a [AccountDescriptor],
}

impl<'a> DescriptorGroup<'a> {
    /// Build a composite group from an ordered descriptor slice.
    #[inline]
    pub const fn new(name: &'a str, members: &'a [AccountDescriptor]) -> Self {
        Self { name, members }
    }

    /// Number of member layouts in this group.
    #[inline]
    pub const fn len(&self) -> usize {
        self.members.len()
    }

    /// Whether the group has no members.
    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.members.is_empty()
    }

    /// The composite client decode fingerprint over all members, in order.
    ///
    /// Folds the group name hash and member count, then chains each member's
    /// [`AccountDescriptor::fingerprint`] through [`expand_hash`]. `const`,
    /// so a generated client embeds it and refuses to decode a composite
    /// account set whose advertised composition differs.
    pub const fn fingerprint(&self) -> LayoutFingerprint {
        let nh = name_hash(self.name);
        let mut acc = [0u8; 16];
        let mut i = 0;
        while i < 8 {
            acc[i] = nh[i];
            i += 1;
        }
        // Length prefix so [A] and [A, A] never collide.
        acc[8] = self.members.len() as u8;
        let mut m = 0;
        while m < self.members.len() {
            let fp = self.members[m].fingerprint().0;
            let mut buf = [0u8; 32];
            let mut j = 0;
            while j < 16 {
                buf[j] = acc[j];
                j += 1;
            }
            let mut k = 0;
            while k < 16 {
                buf[16 + k] = fp[k];
                k += 1;
            }
            let digest = expand_hash(&buf);
            let mut x = 0;
            while x < 16 {
                acc[x] = digest[x];
                x += 1;
            }
            m += 1;
        }
        LayoutFingerprint(acc)
    }

    /// Hot-path validation of a positional account-data set: each member's
    /// length + discriminator check against the data at the same index. No
    /// registry read. Returns the index that failed so the caller can report
    /// which account in the group is wrong.
    #[inline]
    pub fn validate_all(&self, datas: &[&[u8]]) -> Result<(), GroupValidationError> {
        if datas.len() < self.members.len() {
            return Err(GroupValidationError {
                index: datas.len(),
                error: ProgramError::NotEnoughAccountKeys,
            });
        }
        let mut i = 0;
        while i < self.members.len() {
            if let Err(error) = self.members[i].validate(datas[i]) {
                return Err(GroupValidationError { index: i, error });
            }
            i += 1;
        }
        Ok(())
    }

    /// The minimum loaded data size for the whole group (sum of member
    /// `min_size`s), the floor for `setLoadedAccountsDataSizeLimit`.
    #[inline]
    pub fn min_loaded_data_size(&self) -> u64 {
        min_loaded_data_size(self.members)
    }

    /// A recommended `setLoadedAccountsDataSizeLimit` for the group: member
    /// minimums plus `tail_headroom` per dynamic-tail member plus a flat
    /// `extra` margin. Saturating; the caller clamps to the runtime maximum.
    #[inline]
    pub fn recommend_loaded_data_limit(&self, tail_headroom: u32, extra: u32) -> u64 {
        recommend_loaded_data_limit(self.members, tail_headroom, extra)
    }
}

/// A group-validation failure that names the offending member index.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct GroupValidationError {
    /// Position of the member that failed (or `members.len()` when the
    /// account list was too short).
    pub index: usize,
    /// The underlying per-account error.
    pub error: ProgramError,
}

// ══════════════════════════════════════════════════════════════════════
//  Typed account expectation (off-hot-path / manager / client validation)
// ══════════════════════════════════════════════════════════════════════

/// The full set of identity checks a manager or off-chain client runs over a
/// fetched account, derived from one [`AccountDescriptor`]: expected owning
/// program, discriminator, minimum size, and decode fingerprint.
///
/// Distinct from [`AccountDescriptor::validate`] (the inlined hot-path
/// length + disc check): an expectation also pins the owning program and the
/// wire fingerprint, which a manager or SDK can afford to check off the hot
/// path before zero-copy-decoding bytes it did not load itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct AccountExpectation {
    /// Expected owning program id (32-byte address).
    pub owner: [u8; 32],
    /// Expected discriminator at byte 0.
    pub disc: u8,
    /// Minimum account data length.
    pub min_size: u32,
    /// Expected wire decode fingerprint.
    pub fingerprint: LayoutFingerprint,
    /// Expected version in a headered account.
    pub version: u16,
    /// Expected stored layout ID in a headered account.
    pub layout_id: [u8; 8],
    /// Descriptor shape flags (`ENTRY_FLAG_*`).
    pub flags: u32,
    /// The lengths of the later revisions of a layout with no header, as
    /// in [`AccountDescriptor::later`].
    pub later: &'static [usize],
}

/// The verdict of checking a fetched account against an [`AccountExpectation`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AccountCheck {
    /// All checks passed.
    Ok,
    /// The account is owned by a different program.
    WrongOwner,
    /// The account data is shorter than `min_size`.
    TooSmall,
    /// Byte 0 is not the expected discriminator.
    WrongDiscriminator,
    /// Advertised metadata or the actual account's wire identity does not
    /// match the expected layout.
    FingerprintMismatch,
}

impl AccountCheck {
    /// Whether the account passed every check.
    #[inline]
    pub const fn is_ok(self) -> bool {
        matches!(self, AccountCheck::Ok)
    }
}

impl AccountDescriptor {
    /// Build an [`AccountExpectation`] for an account expected to be owned by
    /// `owner`. The disc, size, and fingerprint come from this descriptor, so
    /// a manager/client checks against the same identity the loader enforces.
    #[inline]
    pub const fn expect_owned_by(self, owner: [u8; 32]) -> AccountExpectation {
        AccountExpectation {
            owner,
            disc: self.disc,
            min_size: self.min_size,
            fingerprint: self.fingerprint(),
            version: self.version,
            layout_id: self.layout_id,
            flags: self.flags & (ENTRY_SHAPE_FLAGS | CHECK_KEPT_BUMP),
            later: self.later,
        }
    }
}

/// Mirrors LayoutContract::check_disc for a descriptor without a Rust type.
#[inline(always)]
fn check_layout_bytes(
    flags: u32,
    disc: u8,
    min_size: u32,
    later: &[usize],
    layout_id: [u8; 8],
    data: &[u8],
) -> Result<(), ProgramError> {
    if data.len() < min_size as usize {
        return Err(ProgramError::AccountDataTooSmall);
    }
    if flags & ENTRY_FLAG_TAG0 != 0 {
        if data.len() != min_size as usize && !later.contains(&data.len()) {
            return Err(ProgramError::InvalidAccountData);
        }
        if flags & ENTRY_FLAG_FINAL_TAG != 0
            && data.last() != Some(&hopper_runtime::layout::seeded_tag(layout_id))
        {
            return Err(ProgramError::InvalidAccountData);
        }
        // A kept bump is the byte before the tag of the first revision,
        // and stays there in a longer account.
        let bump_at = if later.is_empty() {
            data.len()
        } else {
            min_size as usize
        };
        if flags & CHECK_KEPT_BUMP != 0
            && !matches!(data.get(bump_at.wrapping_sub(2)), Some(1..=255))
        {
            return Err(ProgramError::InvalidSeeds);
        }
        return Ok(());
    }
    let byte = *data.first().ok_or(ProgramError::AccountDataTooSmall)?;
    let stored = if flags & ENTRY_FLAG_TAG9 != 0 && disc != hopper_runtime::layout::SEEDED_DISC {
        byte & 7
    } else {
        byte
    };
    if stored != disc {
        return Err(ProgramError::InvalidAccountData);
    }
    Ok(())
}

impl AccountExpectation {
    /// Check the owner first, then the same bytes as AccountDescriptor::validate.
    #[inline]
    pub fn check(&self, owner: &[u8; 32], data: &[u8]) -> AccountCheck {
        if owner != &self.owner {
            return AccountCheck::WrongOwner;
        }
        match check_layout_bytes(
            self.flags,
            self.disc,
            self.min_size,
            self.later,
            self.layout_id,
            data,
        ) {
            Ok(()) => AccountCheck::Ok,
            Err(ProgramError::AccountDataTooSmall) => AccountCheck::TooSmall,
            Err(ProgramError::InvalidSeeds) => AccountCheck::FingerprintMismatch,
            Err(_) if self.flags & ENTRY_FLAG_TAG0 != 0 && data.len() > self.min_size as usize => {
                AccountCheck::FingerprintMismatch
            }
            Err(_) => AccountCheck::WrongDiscriminator,
        }
    }

    /// Run [`check`](Self::check), then check the advertised fingerprint and
    /// the fetched account's own wire identity. A registry can advertise a
    /// new layout while older accounts still await migration.
    ///
    /// Headered accounts must carry the expected version and layout ID;
    /// fixed compact accounts must have exactly the expected size. A
    /// descriptor does not carry a schema epoch or tail invariants, so
    /// callers must still enforce those separately where applicable.
    #[inline]
    pub fn check_decodable(
        &self,
        owner: &[u8; 32],
        data: &[u8],
        advertised: LayoutFingerprint,
    ) -> AccountCheck {
        match self.check(owner, data) {
            AccountCheck::Ok => {
                if advertised != self.fingerprint {
                    return AccountCheck::FingerprintMismatch;
                }
                if self.flags & ENTRY_FLAG_TAG0 != 0 {
                    // The stored checks ran in check() before the advertised ID.
                    return AccountCheck::Ok;
                }
                if self.flags & ENTRY_FLAG_HEADERED != 0 {
                    if self.flags & ENTRY_FLAG_TAG9 != 0 {
                        if data.len() < hopper_runtime::layout::TAG9_HEADER_LEN {
                            return AccountCheck::TooSmall;
                        }
                        return if self.version < 8
                            && hopper_runtime::layout::check_tag9(
                                data,
                                self.disc,
                                self.version as u8,
                                &self.layout_id,
                                1,
                            )
                            .is_ok()
                        {
                            AccountCheck::Ok
                        } else {
                            AccountCheck::FingerprintMismatch
                        };
                    }
                    let short = self.flags & ENTRY_FLAG_EPOCH8 != 0;
                    let packed = self.flags & ENTRY_FLAG_PACKED_EPOCH != 0;
                    let header_len = if packed {
                        hopper_runtime::layout::PACKED_HEADER_LEN
                    } else if short {
                        hopper_runtime::layout::EPOCH8_HEADER_LEN
                    } else if self.flags & ENTRY_FLAG_EPOCH16 != 0 {
                        hopper_runtime::layout::EPOCH16_HEADER_LEN
                    } else {
                        crate::account::HEADER_LEN
                    };
                    if data.len() < header_len {
                        return AccountCheck::TooSmall;
                    }
                    let offset = if packed {
                        2
                    } else if short {
                        3
                    } else {
                        4
                    };
                    let version = if packed { data[1] & 0x3f } else { data[1] };
                    if u16::from(version) != self.version
                        || data[offset..offset + 8] != self.layout_id
                    {
                        return AccountCheck::FingerprintMismatch;
                    }
                } else if self.flags & ENTRY_FLAG_COMPACT != 0
                    && self.flags & ENTRY_FLAG_DYNAMIC_TAIL == 0
                    && data.len() as u64 != u64::from(self.min_size)
                {
                    return AccountCheck::FingerprintMismatch;
                }
                AccountCheck::Ok
            }
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec;

    fn sample_entries() -> [AccountLayoutEntry; 2] {
        [
            AccountLayoutEntry::new(
                1,
                1,
                33,
                32,
                0xDEAD_BEEF,
                ENTRY_FLAG_COMPACT,
                name_hash("Vault"),
            ),
            AccountLayoutEntry::new(
                2,
                3,
                64,
                48,
                0xCAFE_BABE,
                ENTRY_FLAG_HEADERED | ENTRY_FLAG_DYNAMIC_TAIL,
                name_hash("Order"),
            ),
        ]
    }

    #[test]
    fn struct_sizes_are_alignment_one_and_fixed() {
        assert_eq!(core::mem::size_of::<ProgramManifestHeader>(), 80);
        assert_eq!(core::mem::align_of::<ProgramManifestHeader>(), 1);
        assert_eq!(core::mem::size_of::<AccountLayoutEntry>(), 31);
        assert_eq!(core::mem::align_of::<AccountLayoutEntry>(), 1);
    }

    #[test]
    fn write_then_parse_roundtrip() {
        let entries = sample_entries();
        let schema_hash = expand_hash(b"schema:v1");
        let mut buf = [0u8; registry_len(2)];
        let n = write_registry(&mut buf, REGISTRY_VERSION, 0, &schema_hash, &entries).unwrap();
        assert_eq!(n, registry_len(2));

        let view = ProgramManifestView::parse(&buf).unwrap();
        assert!(view.header().magic_ok());
        assert_eq!(view.header().version.get(), REGISTRY_VERSION);
        assert_eq!(view.account_count(), 2);
        assert_eq!(view.header().schema_hash, schema_hash);

        let e0 = view.entry(0).unwrap();
        assert_eq!(e0.disc, 1);
        assert_eq!(e0.fixed_size.get(), 32);
        assert_eq!(e0.layout_id.get(), 0xDEAD_BEEF);
        assert!(e0.has_flag(ENTRY_FLAG_COMPACT));
        assert_eq!(e0.name_hash, name_hash("Vault"));

        let e1 = view.find_by_disc(2).unwrap();
        assert_eq!(e1.version.get(), 3);
        assert!(e1.has_flag(ENTRY_FLAG_DYNAMIC_TAIL));

        assert!(view.entry(2).is_none());
        assert!(view.find_by_disc(99).is_none());
    }

    #[test]
    fn registry_hash_detects_tampering() {
        let entries = sample_entries();
        let schema_hash = [0u8; 32];
        let mut buf = [0u8; registry_len(2)];
        write_registry(&mut buf, REGISTRY_VERSION, 0, &schema_hash, &entries).unwrap();

        let view = ProgramManifestView::parse(&buf).unwrap();
        assert!(view.verify_registry_hash());

        // Flip a byte inside the entry table.
        let mut tampered = buf;
        tampered[ProgramManifestHeader::SIZE + 4] ^= 0xFF;
        let tview = ProgramManifestView::parse(&tampered).unwrap();
        assert!(!tview.verify_registry_hash());
    }

    #[test]
    fn parse_rejects_bad_magic_version_and_short_buffers() {
        let mut buf = [0u8; registry_len(1)];
        let entries = [AccountLayoutEntry::new(1, 1, 1, 0, 0, 0, [0; 8])];
        write_registry(&mut buf, 1, 0, &[0; 32], &entries).unwrap();

        // Truncated below header.
        assert!(matches!(
            ProgramManifestView::parse(&buf[..10]),
            Err(ProgramError::AccountDataTooSmall)
        ));

        // Bad magic.
        let mut bad = buf;
        bad[0] ^= 0xFF;
        assert!(matches!(
            ProgramManifestView::parse(&bad),
            Err(ProgramError::InvalidAccountData)
        ));

        // Unsupported wire-format version.
        let mut bad_version = buf;
        bad_version[8..10].copy_from_slice(&(REGISTRY_VERSION + 1).to_le_bytes());
        assert!(matches!(
            ProgramManifestView::parse(&bad_version),
            Err(ProgramError::InvalidAccountData)
        ));

        // Declares one entry but the entry bytes are missing.
        assert!(matches!(
            ProgramManifestView::parse(&buf[..ProgramManifestHeader::SIZE + 4]),
            Err(ProgramError::AccountDataTooSmall)
        ));
    }

    #[test]
    fn write_registry_rejects_short_buffer() {
        let entries = sample_entries();
        let mut buf = [0u8; 8];
        assert!(matches!(
            write_registry(&mut buf, 1, 0, &[0; 32], &entries),
            Err(ProgramError::AccountDataTooSmall)
        ));
    }

    #[test]
    fn write_registry_rejects_bad_version_and_entry_count_overflow() {
        let entries = sample_entries();
        let mut buf = [0u8; registry_len(2)];
        assert!(matches!(
            write_registry(&mut buf, REGISTRY_VERSION + 1, 0, &[0; 32], &entries),
            Err(ProgramError::InvalidArgument)
        ));

        let too_many = vec![AccountLayoutEntry::default(); u16::MAX as usize + 1];
        assert!(matches!(
            write_registry(&mut buf, REGISTRY_VERSION, 0, &[0; 32], &too_many),
            Err(ProgramError::InvalidArgument)
        ));
    }

    #[test]
    fn profiles_behave() {
        assert!(!ManifestProfile::Offchain.publishes_onchain());
        assert!(ManifestProfile::Onchain.publishes_onchain());
        assert!(ManifestProfile::Governed.publishes_onchain());
        assert!(!ManifestProfile::Onchain.gates_upgrades());
        assert!(ManifestProfile::Governed.gates_upgrades());
        assert_eq!(
            ManifestProfile::Governed.header_flags(),
            HEADER_FLAG_GOVERNED
        );

        for p in [
            ManifestProfile::Offchain,
            ManifestProfile::Onchain,
            ManifestProfile::Governed,
        ] {
            assert_eq!(ManifestProfile::from_str(p.as_str()), Some(p));
        }
        assert_eq!(ManifestProfile::from_str("nope"), None);
        assert_eq!(ManifestProfile::default(), ManifestProfile::Offchain);
    }

    #[test]
    fn name_hash_is_deterministic_and_distinct() {
        assert_eq!(name_hash("Vault"), name_hash("Vault"));
        assert_ne!(name_hash("Vault"), name_hash("Order"));
    }

    #[test]
    fn profile_try_parse_fails_closed() {
        assert_eq!(
            ManifestProfile::try_parse("governed"),
            Ok(ManifestProfile::Governed)
        );
        assert!(matches!(
            ManifestProfile::try_parse("bogus"),
            Err(ProgramError::InvalidArgument)
        ));
    }

    /// Build a one-entry registry view backed by `buf` for diff testing.
    fn write_one(buf: &mut [u8], entry: AccountLayoutEntry) -> usize {
        write_registry(buf, REGISTRY_VERSION, 0, &[0; 32], &[entry]).unwrap()
    }

    #[test]
    fn diff_entry_classifies_each_kind() {
        let base = AccountLayoutEntry::new(1, 1, 41, 40, 0xABCD, ENTRY_FLAG_COMPACT, [1; 8]);

        // Identical -> Unchanged.
        assert_eq!(diff_entry(&base, &base), RegistryCompat::Unchanged);

        // Grown body, same layout_id -> MigrationRequired.
        let grown = AccountLayoutEntry::new(1, 1, 49, 48, 0xABCD, ENTRY_FLAG_COMPACT, [1; 8]);
        assert_eq!(diff_entry(&base, &grown), RegistryCompat::MigrationRequired);

        // Version bump only -> MigrationRequired.
        let bumped = AccountLayoutEntry::new(1, 2, 41, 40, 0xABCD, ENTRY_FLAG_COMPACT, [1; 8]);
        assert_eq!(
            diff_entry(&base, &bumped),
            RegistryCompat::MigrationRequired
        );

        // Different layout_id -> Breaking.
        let relaid = AccountLayoutEntry::new(1, 1, 41, 40, 0x9999, ENTRY_FLAG_COMPACT, [1; 8]);
        assert_eq!(diff_entry(&base, &relaid), RegistryCompat::Breaking);

        // Shrunk body -> Breaking.
        let shrunk = AccountLayoutEntry::new(1, 1, 33, 32, 0xABCD, ENTRY_FLAG_COMPACT, [1; 8]);
        assert_eq!(diff_entry(&base, &shrunk), RegistryCompat::Breaking);

        // Compact -> headered shape flip -> Breaking.
        let reshaped = AccountLayoutEntry::new(1, 1, 41, 40, 0xABCD, ENTRY_FLAG_HEADERED, [1; 8]);
        assert_eq!(diff_entry(&base, &reshaped), RegistryCompat::Breaking);
    }

    #[test]
    fn diff_registries_combines_rows() {
        let v = AccountLayoutEntry::new(1, 1, 41, 40, 0xABCD, ENTRY_FLAG_COMPACT, name_hash("V"));

        let mut old_buf = [0u8; registry_len(1)];
        let n0 = write_one(&mut old_buf, v);
        let old = ProgramManifestView::parse(&old_buf[..n0]).unwrap();

        // Same registry -> Unchanged.
        assert_eq!(diff_registries(&old, &old), RegistryCompat::Unchanged);

        // Add a brand-new account type -> Additive.
        let w = AccountLayoutEntry::new(2, 1, 25, 24, 0x1234, ENTRY_FLAG_COMPACT, name_hash("W"));
        let mut add_buf = [0u8; registry_len(2)];
        write_registry(&mut add_buf, REGISTRY_VERSION, 0, &[0; 32], &[v, w]).unwrap();
        let added = ProgramManifestView::parse(&add_buf).unwrap();
        assert_eq!(diff_registries(&old, &added), RegistryCompat::Additive);

        // Dropping an existing type -> Breaking.
        assert_eq!(diff_registries(&added, &old), RegistryCompat::Breaking);
    }

    #[test]
    fn permits_upgrade_gates_by_profile() {
        // Offchain/Onchain allow migrations; only Breaking is blocked.
        assert!(ManifestProfile::Onchain.permits_upgrade(RegistryCompat::MigrationRequired));
        assert!(!ManifestProfile::Onchain.permits_upgrade(RegistryCompat::Breaking));
        // Governed blocks anything beyond Additive.
        assert!(ManifestProfile::Governed.permits_upgrade(RegistryCompat::Additive));
        assert!(!ManifestProfile::Governed.permits_upgrade(RegistryCompat::MigrationRequired));
    }

    #[test]
    fn registry_matches_checks_hashes() {
        let entries = sample_entries();
        let schema_hash = expand_hash(b"schema:v7");
        let mut buf = [0u8; registry_len(2)];
        write_registry(&mut buf, REGISTRY_VERSION, 0, &schema_hash, &entries).unwrap();
        let view = ProgramManifestView::parse(&buf).unwrap();

        let registry_hash = view.compute_registry_hash();
        assert!(registry_matches(&view, &schema_hash, &registry_hash));
        // Wrong expected schema hash -> rejected.
        assert!(!registry_matches(&view, &[9; 32], &registry_hash));
    }

    #[test]
    fn descriptor_compact_and_headered_shapes() {
        let c = AccountDescriptor::compact("Vault", 1, 1, 40, [1; 8]);
        assert!(c.is_compact());
        assert!(!c.is_headered());
        // Compact folds in the single discriminator byte.
        assert_eq!(c.body_offset, 1);
        assert_eq!(c.min_size, 41);
        assert_eq!(c.body_size, 40);

        let h = AccountDescriptor::headered("Config", 2, 1, 40, [2; 8]);
        assert!(h.is_headered());
        assert!(!h.is_compact());
        // Headered folds in the 16-byte universal header.
        assert_eq!(h.body_offset, 16);
        assert_eq!(h.min_size, 56);

        let t = h.with_dynamic_tail();
        assert!(t.has_dynamic_tail());
        // min_size stays the fixed prefix; the tail lives beyond it.
        assert_eq!(t.min_size, 56);
    }

    #[test]
    fn descriptor_is_single_source_for_registry_entry() {
        let d = AccountDescriptor::compact("Vault", 1, 2, 40, [7; 8]);
        let e = d.registry_entry();
        assert_eq!(e.disc, 1);
        assert_eq!(e.version.get(), 2);
        assert_eq!(e.min_size.get(), 41);
        assert_eq!(e.fixed_size.get(), 40);
        assert_eq!(e.layout_id.get(), u64::from_le_bytes([7; 8]));
        assert!(e.has_flag(ENTRY_FLAG_COMPACT));
        assert_eq!(e.name_hash, name_hash("Vault"));
    }

    #[test]
    fn descriptor_validate_is_len_and_disc_only() {
        let d = AccountDescriptor::compact("Vault", 7, 1, 40, [1; 8]);
        let mut buf = [0u8; 41];
        buf[0] = 7;
        assert!(d.validate(&buf).is_ok());
        buf[0] = 8;
        assert!(matches!(
            d.validate(&buf),
            Err(ProgramError::InvalidAccountData)
        ));
        buf[0] = 7;
        assert!(matches!(
            d.validate(&buf[..40]),
            Err(ProgramError::AccountDataTooSmall)
        ));
    }

    #[test]
    fn diff_descriptors_vs_registry_classifies() {
        let v = AccountDescriptor::compact("V", 1, 1, 40, [0xAB; 8]);
        let entry = v.registry_entry();
        let mut buf = [0u8; registry_len(1)];
        let n = write_one(&mut buf, entry);
        let onchain = ProgramManifestView::parse(&buf[..n]).unwrap();

        // Identical descriptor set -> Unchanged.
        assert_eq!(
            diff_descriptors_vs_registry(&[v], &onchain),
            RegistryCompat::Unchanged
        );

        // Add a new descriptor not yet on chain -> Additive.
        let w = AccountDescriptor::compact("W", 2, 1, 24, [0x12; 8]);
        assert_eq!(
            diff_descriptors_vs_registry(&[v, w], &onchain),
            RegistryCompat::Additive
        );

        // Drop the on-chain type from the descriptor set -> Breaking.
        assert_eq!(
            diff_descriptors_vs_registry(&[w], &onchain),
            RegistryCompat::Breaking
        );

        // Grow the body of an existing type -> MigrationRequired.
        let v_grown = AccountDescriptor::compact("V", 1, 2, 48, [0xAB; 8]);
        assert_eq!(
            diff_descriptors_vs_registry(&[v_grown], &onchain),
            RegistryCompat::MigrationRequired
        );
    }

    /// Layouts that declare seeds share one discriminator, so the gate tells
    /// them apart by name: removing one is seen, and redeploying the same
    /// two is not a change.
    #[test]
    fn layouts_that_declare_seeds_are_paired_by_name() {
        let disc = hopper_runtime::layout::SEEDED_DISC;
        let vault = AccountDescriptor::headered("Vault", disc, 1, 41, [0xA1; 8]);
        let order = AccountDescriptor::headered("Order", disc, 1, 49, [0xB2; 8]);
        let mut buf = [0u8; registry_len(2)];
        let n = write_registry(
            &mut buf,
            REGISTRY_VERSION,
            0,
            &[0; 32],
            &[vault.registry_entry(), order.registry_entry()],
        )
        .unwrap();
        let onchain = ProgramManifestView::parse(&buf[..n]).unwrap();

        // The same two layouts, in either order.
        for set in [[vault, order], [order, vault]] {
            assert_eq!(
                diff_descriptors_vs_registry(&set, &onchain),
                RegistryCompat::Unchanged
            );
            assert_eq!(
                diff_descriptors_vs_registry_detailed(&set, &onchain),
                RegistryCompat::Unchanged
            );
        }
        assert_eq!(
            diff_registries(&onchain, &onchain),
            RegistryCompat::Unchanged
        );

        // One of them removed: its accounts are orphaned.
        assert_eq!(
            diff_descriptors_vs_registry(&[vault], &onchain),
            RegistryCompat::Breaking
        );
        assert_eq!(
            diff_descriptors_vs_registry_detailed(&[order], &onchain),
            RegistryCompat::Breaking
        );

        // A third one is an addition, not a change to either.
        let ticket = AccountDescriptor::headered("Ticket", disc, 1, 41, [0xC3; 8]);
        assert_eq!(
            diff_descriptors_vs_registry(&[vault, order, ticket], &onchain),
            RegistryCompat::Additive
        );

        // One of them changed shape: paired with its own row, not the other.
        let order_v2 = AccountDescriptor::headered("Order", disc, 2, 57, [0xB3; 8]);
        assert_eq!(
            diff_descriptors_vs_registry(&[vault, order_v2], &onchain),
            RegistryCompat::Breaking
        );

        let mut one = [0u8; registry_len(1)];
        let n = write_one(&mut one, vault.registry_entry());
        let only_vault = ProgramManifestView::parse(&one[..n]).unwrap();
        assert_eq!(
            diff_registries(&onchain, &only_vault),
            RegistryCompat::Breaking
        );
        assert_eq!(
            diff_registries(&only_vault, &onchain),
            RegistryCompat::Additive
        );
        assert!(onchain
            .find_account_type(disc, &name_hash("Order"))
            .is_some_and(|row| row.layout_id.get() == u64::from_le_bytes([0xB2; 8])));
        assert!(onchain
            .find_account_type(disc, &name_hash("Ticket"))
            .is_none());
    }

    /// Two layouts that declare seeds can share a name, in two modules.
    /// Their rows then differ by fingerprint alone. The same two are not a
    /// change in either order, a removed one is seen, and a pairing that
    /// cannot be told is refused instead of guessed.
    #[test]
    fn two_seeded_layouts_of_one_name_are_paired_by_fingerprint() {
        let disc = hopper_runtime::layout::SEEDED_DISC;
        let first = AccountDescriptor::headered("Position", disc, 1, 41, [0xA1; 8]);
        let second = AccountDescriptor::headered("Position", disc, 1, 49, [0xB2; 8]);
        let write = |buf: &mut [u8], rows: &[AccountLayoutEntry]| {
            write_registry(buf, REGISTRY_VERSION, 0, &[0; 32], rows).unwrap()
        };
        let mut buf = [0u8; registry_len(2)];
        let n = write(&mut buf, &[first.registry_entry(), second.registry_entry()]);
        let onchain = ProgramManifestView::parse(&buf[..n]).unwrap();
        let mut swapped_buf = [0u8; registry_len(2)];
        let n = write(
            &mut swapped_buf,
            &[second.registry_entry(), first.registry_entry()],
        );
        let swapped = ProgramManifestView::parse(&swapped_buf[..n]).unwrap();

        assert_eq!(
            diff_registries(&onchain, &onchain),
            RegistryCompat::Unchanged
        );
        assert_eq!(
            diff_registries(&onchain, &swapped),
            RegistryCompat::Unchanged
        );
        for set in [[first, second], [second, first]] {
            for view in [&onchain, &swapped] {
                assert_eq!(
                    diff_descriptors_vs_registry(&set, view),
                    RegistryCompat::Unchanged
                );
                assert_eq!(
                    diff_descriptors_vs_registry_detailed(&set, view),
                    RegistryCompat::Unchanged
                );
            }
        }

        // One of the two removed, whichever row comes first.
        for kept in [first, second] {
            for view in [&onchain, &swapped] {
                assert_eq!(
                    diff_descriptors_vs_registry(&[kept], view),
                    RegistryCompat::Breaking
                );
                assert_eq!(
                    diff_descriptors_vs_registry_detailed(&[kept], view),
                    RegistryCompat::Breaking
                );
            }
        }
        let mut one = [0u8; registry_len(1)];
        let n = write(&mut one, &[first.registry_entry()]);
        let only_first = ProgramManifestView::parse(&one[..n]).unwrap();
        assert_eq!(
            diff_registries(&onchain, &only_first),
            RegistryCompat::Breaking
        );

        // One of the two changed shape: it has the name of both rows and
        // the fingerprint of neither, so which it replaces cannot be told.
        let changed = AccountDescriptor::headered("Position", disc, 2, 57, [0xC3; 8]);
        assert_eq!(
            diff_descriptors_vs_registry(&[first, changed], &onchain),
            RegistryCompat::Breaking
        );
    }

    #[test]
    fn descriptor_governed_gate_end_to_end() {
        // Generated descriptors for the redeploy.
        let descriptors = [
            AccountDescriptor::compact("V", 1, 1, 40, [0xAB; 8]),
            AccountDescriptor::compact("W", 2, 1, 24, [0x12; 8]),
        ];
        // On-chain registry only knows V.
        let mut buf = [0u8; registry_len(1)];
        let n = write_one(&mut buf, descriptors[0].registry_entry());
        let onchain = ProgramManifestView::parse(&buf[..n]).unwrap();

        let compat = diff_descriptors_vs_registry(&descriptors, &onchain);
        assert_eq!(compat, RegistryCompat::Additive);
        // Additive is allowed even under the strict governed profile.
        assert!(ManifestProfile::Governed.permits_upgrade(compat));
    }

    #[test]
    fn fingerprint_is_deterministic_and_identity_sensitive() {
        let d = AccountDescriptor::compact("Vault", 1, 1, 40, [0xAB; 8]);
        // Deterministic: same descriptor -> same fingerprint.
        assert_eq!(d.fingerprint(), d.fingerprint());
        // Independent rebuild of the same identity matches.
        let same = AccountDescriptor::compact("Vault", 1, 1, 40, [0xAB; 8]);
        assert_eq!(d.fingerprint(), same.fingerprint());

        // Each wire-identity field shifts the fingerprint.
        let diff_id = AccountDescriptor::compact("Vault", 1, 1, 40, [0xCD; 8]);
        assert_ne!(d.fingerprint(), diff_id.fingerprint());
        let diff_disc = AccountDescriptor::compact("Vault", 2, 1, 40, [0xAB; 8]);
        assert_ne!(d.fingerprint(), diff_disc.fingerprint());
        let diff_ver = AccountDescriptor::compact("Vault", 1, 2, 40, [0xAB; 8]);
        assert_ne!(d.fingerprint(), diff_ver.fingerprint());
        let diff_size = AccountDescriptor::compact("Vault", 1, 1, 48, [0xAB; 8]);
        assert_ne!(d.fingerprint(), diff_size.fingerprint());
        // Same identity but headered shape -> different fingerprint.
        let headered = AccountDescriptor::headered("Vault", 1, 1, 40, [0xAB; 8]);
        assert_ne!(d.fingerprint(), headered.fingerprint());
    }

    #[test]
    fn fingerprint_ignores_deprecated_bit() {
        // Marking a layout deprecated must not change how a client decodes it.
        let d = AccountDescriptor::compact("Vault", 1, 1, 40, [0xAB; 8]);
        assert_eq!(d.fingerprint(), d.deprecated().fingerprint());
    }

    #[test]
    fn fingerprint_hex_roundtrips_bytes() {
        let d = AccountDescriptor::headered("Config", 3, 1, 40, [0x10; 8]);
        let fp = d.fingerprint();
        let hex = fp.to_hex();
        assert_eq!(hex.len(), 32);
        // Recompose bytes from the hex and compare.
        let decode = |c: u8| -> u8 {
            match c {
                b'0'..=b'9' => c - b'0',
                b'a'..=b'f' => c - b'a' + 10,
                _ => unreachable!(),
            }
        };
        let mut bytes = [0u8; 16];
        for i in 0..16 {
            bytes[i] = (decode(hex[i * 2]) << 4) | decode(hex[i * 2 + 1]);
        }
        assert_eq!(bytes, fp.as_bytes());
    }

    #[test]
    fn loaded_data_size_sums_min_size() {
        let v = AccountDescriptor::compact("V", 1, 1, 40, [1; 8]); // min_size 41
        let c = AccountDescriptor::headered("C", 2, 1, 40, [2; 8]); // min_size 56
        assert_eq!(min_loaded_data_size(&[v, c]), 41 + 56);
        assert_eq!(min_loaded_data_size(&[]), 0);
    }

    #[test]
    fn recommend_limit_adds_tail_headroom_and_margin() {
        let fixed = AccountDescriptor::compact("V", 1, 1, 40, [1; 8]); // 41
        let tail = AccountDescriptor::headered("Log", 2, 1, 40, [2; 8]).with_dynamic_tail(); // 56
                                                                                             // 41 + 56 + (1 tail * 1024 headroom) + 128 margin.
        assert_eq!(
            recommend_loaded_data_limit(&[fixed, tail], 1024, 128),
            41 + 56 + 1024 + 128
        );
        // No dynamic tails -> headroom not applied.
        assert_eq!(recommend_loaded_data_limit(&[fixed], 1024, 0), 41);
    }

    #[test]
    fn classify_entry_change_is_conservative_about_version_bumps() {
        let fixed = AccountLayoutEntry::new(1, 1, 41, 40, 0xAB, ENTRY_FLAG_COMPACT, [1; 8]);
        let fixed_v2 = AccountLayoutEntry::new(1, 2, 41, 40, 0xAB, ENTRY_FLAG_COMPACT, [1; 8]);
        // Version bump on a fixed layout -> migration.
        assert_eq!(
            classify_entry_change(&fixed, &fixed_v2),
            LayoutChange::VersionBump
        );
        assert_eq!(
            classify_entry_change(&fixed, &fixed_v2).compat(),
            RegistryCompat::MigrationRequired
        );

        let tail_flags = ENTRY_FLAG_HEADERED | ENTRY_FLAG_DYNAMIC_TAIL;
        let tail = AccountLayoutEntry::new(2, 1, 56, 40, 0xCD, tail_flags, [2; 8]);
        let tail_v2 = AccountLayoutEntry::new(2, 2, 56, 40, 0xCD, tail_flags, [2; 8]);
        // A dynamic-tail row does not commit capacity or policy. An unchanged
        // prefix therefore cannot prove that a version bump is capacity-only.
        assert_eq!(
            classify_entry_change(&tail, &tail_v2),
            LayoutChange::VersionBump
        );
        assert_eq!(
            classify_entry_change(&tail, &tail_v2).compat(),
            RegistryCompat::MigrationRequired
        );

        // Grown prefix even on a tail layout -> migration.
        let tail_grown = AccountLayoutEntry::new(2, 2, 64, 48, 0xCD, tail_flags, [2; 8]);
        assert_eq!(
            classify_entry_change(&tail, &tail_grown),
            LayoutChange::FixedPrefixGrew
        );

        // Toggling the tail flag is a shape flip -> breaking.
        let detailed = AccountLayoutEntry::new(2, 1, 56, 40, 0xCD, ENTRY_FLAG_HEADERED, [2; 8]);
        assert_eq!(
            classify_entry_change(&detailed, &tail),
            LayoutChange::ShapeFlipped
        );
        // Identity change dominates.
        let reid = AccountLayoutEntry::new(1, 1, 41, 40, 0x99, ENTRY_FLAG_COMPACT, [1; 8]);
        assert_eq!(
            classify_entry_change(&fixed, &reid),
            LayoutChange::IdentityChanged
        );
    }

    #[test]
    fn detailed_diff_keeps_dynamic_version_bumps_migration_required() {
        let tail = AccountDescriptor::headered("Log", 1, 1, 40, [0xCD; 8]).with_dynamic_tail();
        let mut buf = [0u8; registry_len(1)];
        let n = write_one(&mut buf, tail.registry_entry());
        let onchain = ProgramManifestView::parse(&buf[..n]).unwrap();

        // Same prefix/identity, bumped version. The reason is not represented.
        let tail_v2 = AccountDescriptor::headered("Log", 1, 2, 40, [0xCD; 8]).with_dynamic_tail();
        assert_eq!(
            diff_descriptors_vs_registry(&[tail_v2], &onchain),
            RegistryCompat::MigrationRequired
        );
        assert_eq!(
            diff_descriptors_vs_registry_detailed(&[tail_v2], &onchain),
            RegistryCompat::MigrationRequired
        );
        assert!(!ManifestProfile::Governed
            .permits_upgrade(diff_descriptors_vs_registry_detailed(&[tail_v2], &onchain)));
    }

    #[test]
    fn cost_profile_and_lint_track_size_and_growth() {
        // Small fixed layout: cheap CoW, Ok.
        let small = AccountDescriptor::compact("V", 1, 1, 40, [1; 8]);
        let p = small.cost_profile(41);
        assert_eq!(p.cow_copy_bytes, 41);
        assert_eq!(p.class, SizeClass::Small);
        assert!(!p.growable);
        assert_eq!(small.cost_lint(41), CostLint::Ok);

        // Large fixed layout: non-trivial first-write copy.
        let large = AccountDescriptor::headered("Book", 2, 1, 9000, [2; 8]);
        assert_eq!(large.cost_profile(large.min_size).class, SizeClass::Large);
        assert_eq!(large.cost_lint(large.min_size), CostLint::LargeFixedCopy);

        // Large + growable: expensive realloc growth.
        let growable = AccountDescriptor::headered("Log", 3, 1, 9000, [3; 8]).with_dynamic_tail();
        assert!(growable.cost_profile(growable.min_size).growable);
        assert_eq!(
            growable.cost_lint(growable.min_size),
            CostLint::ExpensiveGrowth
        );

        // A tiny dynamic prefix can back a very large live account. The
        // observed full length, not `min_size`, controls the CoW class/lint.
        let tiny_growable =
            AccountDescriptor::headered("TinyLog", 4, 1, 40, [4; 8]).with_dynamic_tail();
        let grown_len = SIZE_CLASS_LARGE_MAX + 1;
        let grown = tiny_growable.cost_profile(grown_len);
        assert_eq!(grown.cow_copy_bytes, grown_len);
        assert_eq!(grown.class, SizeClass::VeryLarge);
        assert_eq!(
            tiny_growable.cost_lint(grown_len),
            CostLint::ExpensiveGrowth
        );

        // Invalid short observations cannot make the advisory understate the
        // descriptor's minimum valid bytes.
        assert_eq!(small.cost_profile(0).cow_copy_bytes, small.min_size);

        // Very large boundary.
        assert_eq!(
            SizeClass::of(SIZE_CLASS_LARGE_MAX + 1),
            SizeClass::VeryLarge
        );
    }

    #[test]
    fn idl_node_projects_descriptor_fields() {
        let d = AccountDescriptor::headered("Config", 5, 2, 40, [0x42; 8]).with_dynamic_tail();
        let node = d.idl_node();
        assert_eq!(node.name, "Config");
        assert_eq!(node.disc, 5);
        assert_eq!(node.version, 2);
        assert_eq!(node.body_offset, 16);
        assert_eq!(node.body_size, 40);
        assert_eq!(node.kind, LayoutKind::Headered);
        assert!(node.has_dynamic_tail);
        assert!(!node.deprecated);
        assert_eq!(node.layout_id, [0x42; 8]);
        // The node carries the same fingerprint a client checks.
        assert_eq!(node.fingerprint, d.fingerprint());

        let dep = AccountDescriptor::compact("Old", 6, 1, 8, [0; 8]).deprecated();
        assert!(dep.idl_node().deprecated);
        assert_eq!(dep.idl_node().kind, LayoutKind::Compact);
    }

    #[test]
    fn group_fingerprint_is_order_and_membership_sensitive() {
        let v = AccountDescriptor::compact("Vault", 1, 1, 40, [1; 8]);
        let o = AccountDescriptor::headered("Order", 2, 1, 48, [2; 8]);

        let members = [v, o];
        let g = DescriptorGroup::new("Swap", &members);
        assert_eq!(g.len(), 2);
        assert!(!g.is_empty());
        // Deterministic.
        assert_eq!(
            g.fingerprint(),
            DescriptorGroup::new("Swap", &members).fingerprint()
        );
        // Reordering members changes the composite identity.
        let reordered = [o, v];
        assert_ne!(
            g.fingerprint(),
            DescriptorGroup::new("Swap", &reordered).fingerprint()
        );
        // Group name participates.
        assert_ne!(
            g.fingerprint(),
            DescriptorGroup::new("Trade", &members).fingerprint()
        );
        // Membership changes the identity (and [v] != [v, v] via the length prefix).
        let single = [v];
        let doubled = [v, v];
        assert_ne!(
            g.fingerprint(),
            DescriptorGroup::new("Swap", &single).fingerprint()
        );
        assert_ne!(
            DescriptorGroup::new("X", &single).fingerprint(),
            DescriptorGroup::new("X", &doubled).fingerprint()
        );
    }

    #[test]
    fn group_validate_all_checks_each_member_positionally() {
        let v = AccountDescriptor::compact("Vault", 1, 1, 40, [1; 8]); // min 41
        let o = AccountDescriptor::compact("Order", 2, 1, 24, [2; 8]); // min 25
        let members = [v, o];
        let g = DescriptorGroup::new("Swap", &members);

        let mut a = [0u8; 41];
        a[0] = 1;
        let mut b = [0u8; 25];
        b[0] = 2;
        assert!(g.validate_all(&[&a, &b]).is_ok());

        // Too few accounts -> reports the short index.
        let err = g.validate_all(&[&a]).unwrap_err();
        assert_eq!(err.index, 1);
        assert_eq!(err.error, ProgramError::NotEnoughAccountKeys);

        // Wrong disc on the second account -> reports index 1.
        b[0] = 9;
        let err = g.validate_all(&[&a, &b]).unwrap_err();
        assert_eq!(err.index, 1);
        assert_eq!(err.error, ProgramError::InvalidAccountData);

        // Too-small first account -> reports index 0.
        let short = [1u8; 10];
        let err = g.validate_all(&[&short, &b]).unwrap_err();
        assert_eq!(err.index, 0);
        assert_eq!(err.error, ProgramError::AccountDataTooSmall);
    }

    #[test]
    fn group_budgets_sum_members() {
        let v = AccountDescriptor::compact("V", 1, 1, 40, [1; 8]); // 41
        let tail = AccountDescriptor::headered("Log", 2, 1, 40, [2; 8]).with_dynamic_tail(); // 56
        let members = [v, tail];
        let g = DescriptorGroup::new("G", &members);
        assert_eq!(g.min_loaded_data_size(), 41 + 56);
        assert_eq!(
            g.recommend_loaded_data_limit(1024, 128),
            41 + 56 + 1024 + 128
        );
    }

    #[test]
    fn account_expectation_checks_owner_size_disc_and_fingerprint() {
        let d = AccountDescriptor::compact("Vault", 7, 1, 40, [0xAB; 8]);
        let owner = [9u8; 32];
        let exp = d.expect_owned_by(owner);
        assert_eq!(exp.disc, 7);
        assert_eq!(exp.min_size, 41);
        assert_eq!(exp.fingerprint, d.fingerprint());

        let mut data = [0u8; 41];
        data[0] = 7;
        assert_eq!(exp.check(&owner, &data), AccountCheck::Ok);
        assert!(exp.check(&owner, &data).is_ok());

        // Wrong owner is caught before size/disc.
        assert_eq!(exp.check(&[1u8; 32], &data), AccountCheck::WrongOwner);
        // Too small.
        assert_eq!(exp.check(&owner, &data[..40]), AccountCheck::TooSmall);
        // Wrong disc.
        data[0] = 8;
        assert_eq!(exp.check(&owner, &data), AccountCheck::WrongDiscriminator);
        data[0] = 7;

        // Fingerprint guard: matching advertised fingerprint decodes.
        assert_eq!(
            exp.check_decodable(&owner, &data, d.fingerprint()),
            AccountCheck::Ok
        );
        // A redeploy with a different layout at this disc fails closed.
        let other = AccountDescriptor::compact("Vault", 7, 2, 40, [0xAB; 8]);
        assert_eq!(
            exp.check_decodable(&owner, &data, other.fingerprint()),
            AccountCheck::FingerprintMismatch
        );
        // A prior structural failure dominates the fingerprint check.
        assert_eq!(
            exp.check_decodable(&[1u8; 32], &data, d.fingerprint()),
            AccountCheck::WrongOwner
        );
    }

    #[test]
    fn account_expectation_checks_the_fetched_header() {
        let d = AccountDescriptor::headered("Vault", 7, 2, 40, [0xAB; 8]);
        let owner = [9u8; 32];
        let expected = d.expect_owned_by(owner);
        let mut data = [0u8; 56];
        data[0] = 7;
        data[1] = 2;
        data[4..12].copy_from_slice(&d.layout_id);
        assert_eq!(
            expected.check_decodable(&owner, &data, d.fingerprint()),
            AccountCheck::Ok
        );

        data[1] = 1;
        assert_eq!(expected.check(&owner, &data), AccountCheck::Ok);
        assert_eq!(
            expected.check_decodable(&owner, &data, d.fingerprint()),
            AccountCheck::FingerprintMismatch
        );
        data[1] = 2;

        for i in 4..12 {
            data[i] ^= 1;
            assert_eq!(
                expected.check_decodable(&owner, &data, d.fingerprint()),
                AccountCheck::FingerprintMismatch
            );
            data[i] ^= 1;
        }
        assert_eq!(
            expected.check_decodable(&owner, &data[..55], d.fingerprint()),
            AccountCheck::TooSmall
        );

        let mut extended = [0u8; 64];
        extended[..56].copy_from_slice(&data);
        assert_eq!(
            expected.check_decodable(&owner, &extended, d.fingerprint()),
            AccountCheck::Ok
        );
    }

    #[test]
    fn account_expectation_distinguishes_fixed_and_dynamic_compact_sizes() {
        let d = AccountDescriptor::compact("Vault", 7, 1, 40, [0xAB; 8]);
        let tail = d.with_dynamic_tail();
        let owner = [9u8; 32];
        let mut data = [0u8; 42];
        data[0] = 7;

        assert_eq!(
            d.expect_owned_by(owner)
                .check_decodable(&owner, &data[..41], d.fingerprint()),
            AccountCheck::Ok
        );
        assert_eq!(
            d.expect_owned_by(owner)
                .check_decodable(&owner, &data, d.fingerprint()),
            AccountCheck::FingerprintMismatch
        );
        assert_eq!(
            tail.expect_owned_by(owner)
                .check_decodable(&owner, &data, tail.fingerprint()),
            AccountCheck::Ok
        );
        assert_eq!(
            tail.expect_owned_by(owner)
                .check_decodable(&owner, &data[..40], tail.fingerprint()),
            AccountCheck::TooSmall
        );
    }
}
