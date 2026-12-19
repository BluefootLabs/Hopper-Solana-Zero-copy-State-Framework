//! # Hopper Schema
//!
//! Schema export, ABI fingerprinting, decode tooling, and program management
//! primitives for the Hopper framework.
//!
//! Provides:
//! - Layout manifest generation (JSON-compatible metadata)
//! - Layout fingerprint computation and comparison
//! - Schema diff detection for migration safety
//! - Field-level compatibility checking
//! - Account header decoding and inspection
//! - Segment registry inspection
//! - Manifest registries for multi-layout programs
//! - Program manifests for Hopper Manager (full program schema)
//! - Field-level account decoding for account inspection
//! - Segment migration analysis and migration planning

#![no_std]

extern crate alloc;

pub mod accounts;
pub mod anchor_idl;
pub mod c_client;
pub mod clientgen;
pub mod codama;
pub mod codama_idl;
#[cfg(feature = "fact-json")]
pub mod fact_json;
pub mod go_client;
pub mod placement;
pub mod python_client;
pub mod release_binding;
mod reserved;
#[cfg(all(feature = "fact-json", not(target_os = "solana")))]
pub mod revisions;
mod roll;
pub mod rust_client;

use core::fmt;
use hopper_core::account::HEADER_LEN;
use hopper_core::field_map::FieldInfo;
use hopper_runtime::layout::LayoutInfo;
use hopper_runtime::{AccountView, LayoutContract};

// Re-export receipt types for CLI consumers
#[cfg(feature = "receipt")]
pub use hopper_core::receipt::{
    CompatImpact, DecodedReceipt, NarrativeRisk, Phase, ReceiptExplain, ReceiptNarrative,
};
// Re-export policy types for CLI consumers
#[cfg(feature = "policy")]
pub use hopper_core::policy::PolicyClass;

// Re-export the runtime's declared-write-set primitive so the manifest can
// carry the *same* `WriteRange` values the `strict_writes` context macro
// compiles into its enforced `WritePolicy`. Using the runtime type verbatim
// keeps the schema-layer projection byte-identical to the enforced source of
// truth rather than a re-encoded copy.
pub use hopper_runtime::write_policy::{ParametricWriteRange, WriteRange};

pub use hopper_runtime::choice::ChoiceVariant;
pub use placement::{AccountPlacement, DeriveError};

// ---------------------------------------------------------------------------
// On-chain manifest storage constants
// ---------------------------------------------------------------------------

/// PDA seed for an application-provisioned legacy Hopper manifest account.
///
/// Applications may store their manifest JSON at:
///   `find_program_address(&[MANIFEST_SEED], &program_id)`
///
/// Hopper ships decoding and fetch support but no generic publisher. The
/// address is discoverable only when the application provisions this account.
pub const MANIFEST_SEED: &[u8] = b"hopper:manifest";

/// 8-byte magic discriminator at the start of a manifest account.
pub const MANIFEST_MAGIC: [u8; 8] = *b"HOPRMNFT";

/// On-chain manifest account header size (bytes).
///
/// Layout:
///   [0..8]   magic      : `MANIFEST_MAGIC` discriminator
///   [8..12]  version    : u32 LE wire format version (currently 1)
///   [12..16] data_len   : u32 LE byte count of the JSON payload
///   [16..17] compression: u8 (0 = raw JSON, 1 = zlib-deflate)
///   [17..20] reserved   : 3 padding bytes
///   [20..]   payload    : JSON data (raw or compressed)
pub const MANIFEST_HEADER_LEN: usize = 20;

/// Current manifest wire format version.
pub const MANIFEST_VERSION: u32 = 1;

/// Compression tag: no compression (raw JSON).
pub const MANIFEST_COMPRESS_NONE: u8 = 0;
/// Compression tag: zlib-deflate compressed JSON.
pub const MANIFEST_COMPRESS_ZLIB: u8 = 1;

/// Semantic intent of a layout field.
///
/// Enables auto-generated UI, receipt explanations, invariant validation,
/// and client SDKs to understand *what* each field means -- not just its type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum FieldIntent {
    /// Token/SOL balance (lamports or token amount).
    Balance = 0,
    /// Public key that controls this account.
    Authority = 1,
    /// Unix timestamp (seconds since epoch).
    Timestamp = 2,
    /// Monotonic counter (nonce, sequence number).
    Counter = 3,
    /// Array/collection index or offset.
    Index = 4,
    /// Basis-point value (e.g. fee rate, slippage tolerance).
    BasisPoints = 5,
    /// Boolean flag stored as a byte.
    Flag = 6,
    /// Public key reference to another account.
    Address = 7,
    /// Hash or fingerprint (layout_id, merkle root, etc.).
    Hash = 8,
    /// PDA seed component stored on-chain.
    PDASeed = 9,
    /// Layout or schema version number.
    Version = 10,
    /// PDA bump seed.
    Bump = 11,
    /// Cryptographic nonce (distinct from monotonic counter).
    Nonce = 12,
    /// Token supply or mint total.
    Supply = 13,
    /// Rate limit, cap, or ceiling value.
    Limit = 14,
    /// Multisig or governance threshold.
    Threshold = 15,
    /// Owner identity (distinct from authority -- may be non-signer).
    Owner = 16,
    /// Delegated authority (can act on behalf of owner).
    Delegate = 17,
    /// State machine status / lifecycle stage.
    Status = 18,
    /// Application-specific field with no standard semantic.
    Custom = 255,
}

impl FieldIntent {
    /// Human-readable name for display.
    pub fn name(self) -> &'static str {
        match self {
            Self::Balance => "balance",
            Self::Authority => "authority",
            Self::Timestamp => "timestamp",
            Self::Counter => "counter",
            Self::Index => "index",
            Self::BasisPoints => "basis_points",
            Self::Flag => "flag",
            Self::Address => "address",
            Self::Hash => "hash",
            Self::PDASeed => "pda_seed",
            Self::Version => "version",
            Self::Bump => "bump",
            Self::Nonce => "nonce",
            Self::Supply => "supply",
            Self::Limit => "limit",
            Self::Threshold => "threshold",
            Self::Owner => "owner",
            Self::Delegate => "delegate",
            Self::Status => "status",
            Self::Custom => "custom",
        }
    }

    /// Whether this field represents a monetary amount that should be
    /// tracked for conservation invariants.
    pub fn is_monetary(self) -> bool {
        matches!(self, Self::Balance | Self::BasisPoints | Self::Supply)
    }

    /// Whether this field is an identity reference (authority, owner, delegate, or address).
    pub fn is_identity(self) -> bool {
        matches!(
            self,
            Self::Authority | Self::Address | Self::Owner | Self::Delegate
        )
    }

    /// Whether this field is authority-sensitive (mutations require signer verification).
    pub fn is_authority_sensitive(self) -> bool {
        matches!(self, Self::Authority | Self::Owner | Self::Delegate)
    }

    /// Whether this field is immutable after initialization (bump, PDA seed, version seeds).
    pub fn is_init_only(self) -> bool {
        matches!(self, Self::PDASeed | Self::Bump)
    }

    /// Whether this field represents a governance or access-control parameter.
    pub fn is_governance(self) -> bool {
        matches!(self, Self::Threshold | Self::Limit | Self::Status)
    }
}

impl fmt::Display for FieldIntent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

// ---------------------------------------------------------------------------
// Mutation Class -- how a layout behaves under mutation
// ---------------------------------------------------------------------------

/// Classification of how a layout or segment behaves when mutated.
///
/// Enables Hopper to reason about mutation risk, receipt expectations,
/// and policy requirements at the type level rather than guessing from bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum MutationClass {
    /// No writes allowed. Read-only overlay.
    ReadOnly = 0,
    /// New entries appended; existing data never modified.
    AppendOnly = 1,
    /// Existing fields modified in-place; no size change.
    InPlace = 2,
    /// Account may be resized (realloc) during mutation.
    Resizing = 3,
    /// Mutation touches authority, owner, or delegate fields.
    AuthoritySensitive = 4,
    /// Mutation affects balances, supply, or other financial fields.
    Financial = 5,
    /// Mutation changes state machine status or lifecycle stage.
    StateTransition = 6,
}

impl MutationClass {
    /// Human-readable name.
    pub const fn name(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::AppendOnly => "append-only",
            Self::InPlace => "in-place",
            Self::Resizing => "resizing",
            Self::AuthoritySensitive => "authority-sensitive",
            Self::Financial => "financial",
            Self::StateTransition => "state-transition",
        }
    }

    /// Whether this class involves any writes.
    pub const fn is_mutating(self) -> bool {
        !matches!(self, Self::ReadOnly)
    }

    /// Whether this class requires a state snapshot for receipt generation.
    pub const fn requires_snapshot(self) -> bool {
        !matches!(self, Self::ReadOnly)
    }

    /// Whether this class typically needs authority verification.
    pub const fn requires_authority(self) -> bool {
        matches!(
            self,
            Self::AuthoritySensitive | Self::Financial | Self::Resizing | Self::StateTransition
        )
    }
}

impl fmt::Display for MutationClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

// ---------------------------------------------------------------------------
// Layout Behavior -- operational metadata for a layout
// ---------------------------------------------------------------------------

/// Describes how a layout behaves under mutation, what policy it expects,
/// and what receipt profile it should produce.
///
/// Attach this to a layout manifest to give Hopper's lint engine, Manager,
/// and receipt system enough context to validate mutations semantically.
#[derive(Clone, Copy, Debug)]
pub struct LayoutBehavior {
    /// Whether any instruction mutating this layout requires a signer.
    pub requires_signer: bool,
    /// Whether mutations affect balance/financial fields.
    pub affects_balance: bool,
    /// Whether mutations affect authority/owner/delegate fields.
    pub affects_authority: bool,
    /// Primary mutation class for this layout.
    pub mutation_class: MutationClass,
}

impl LayoutBehavior {
    /// A read-only layout that should never be mutated.
    pub const READ_ONLY: Self = Self {
        requires_signer: false,
        affects_balance: false,
        affects_authority: false,
        mutation_class: MutationClass::ReadOnly,
    };

    /// Default behavior for a standard mutable account.
    pub const STANDARD: Self = Self {
        requires_signer: true,
        affects_balance: false,
        affects_authority: false,
        mutation_class: MutationClass::InPlace,
    };

    /// Behavior for a treasury/vault layout that manages balances.
    pub const FINANCIAL: Self = Self {
        requires_signer: true,
        affects_balance: true,
        affects_authority: false,
        mutation_class: MutationClass::Financial,
    };

    /// Behavior for an append-only journal or audit log.
    pub const APPEND_ONLY: Self = Self {
        requires_signer: true,
        affects_balance: false,
        affects_authority: false,
        mutation_class: MutationClass::AppendOnly,
    };
}

impl fmt::Display for LayoutBehavior {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "mutation={}", self.mutation_class)?;
        if self.requires_signer {
            write!(f, " signer")?;
        }
        if self.affects_balance {
            write!(f, " balance")?;
        }
        if self.affects_authority {
            write!(f, " authority")?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Layout Stability Grade -- evolution safety scoring
// ---------------------------------------------------------------------------

/// How safe it is to evolve a layout over time.
///
/// Computed from field intents, segment roles, and mutation classes to help
/// builders understand whether their layout design invites future migration
/// pain or stays safely extensible.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum LayoutStabilityGrade {
    /// Layout is safe to extend indefinitely (append-only fields, stable core).
    Stable = 0,
    /// Layout is actively evolving but changes are managed.
    Evolving = 1,
    /// Layout has fields or segments that make migration risky.
    MigrationSensitive = 2,
    /// Layout design makes future evolution dangerous. Refactor recommended.
    UnsafeToEvolve = 3,
}

impl LayoutStabilityGrade {
    /// Human-readable name.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Evolving => "evolving",
            Self::MigrationSensitive => "migration-sensitive",
            Self::UnsafeToEvolve => "unsafe-to-evolve",
        }
    }

    /// Compute the stability grade for a layout manifest.
    ///
    /// Heuristic: counts authority-sensitive fields, financial fields,
    /// and checks whether field ordering invites migration pain.
    pub fn compute(manifest: &LayoutManifest) -> Self {
        let mut authority_count = 0u16;
        let mut financial_count = 0u16;
        let mut init_only_count = 0u16;
        let mut has_custom = false;

        let mut i = 0;
        while i < manifest.field_count {
            let intent = manifest.fields[i].intent;
            if intent.is_authority_sensitive() {
                authority_count += 1;
            }
            if intent.is_monetary() {
                financial_count += 1;
            }
            if intent.is_init_only() {
                init_only_count += 1;
            }
            if matches!(intent, FieldIntent::Custom) {
                has_custom = true;
            }
            i += 1;
        }

        // If the layout has many authority-sensitive or financial fields
        // interleaved with generic fields, it's harder to evolve safely.
        if authority_count > 2 && financial_count > 2 {
            return Self::UnsafeToEvolve;
        }
        if authority_count > 1 || financial_count > 2 {
            return Self::MigrationSensitive;
        }
        if has_custom && manifest.field_count > 8 {
            return Self::Evolving;
        }
        // Init-only fields (PDA seeds, bumps) anchor the layout and
        // make append-only extension safer.
        if init_only_count > 0 {
            return Self::Stable;
        }
        Self::Evolving
    }
}

impl fmt::Display for LayoutStabilityGrade {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A field descriptor in a layout manifest.
#[derive(Clone, Copy, Debug)]
pub struct FieldDescriptor {
    /// Field name (static str).
    pub name: &'static str,
    /// Canonical type name.
    pub canonical_type: &'static str,
    /// Byte size.
    pub size: u16,
    /// Byte offset from start of struct.
    pub offset: u16,
    /// Semantic intent (what the field *means*, not just its type).
    pub intent: FieldIntent,
    /// What the field's type declares its value to be.
    ///
    /// `canonical_type` is the layout's spelling, and a type alias hides
    /// what is behind it: `type Lamports = WireU64` is spelled `Lamports`.
    /// The kind comes from the type, so it is the same behind an alias. A
    /// field whose type declares nothing, a byte array or a struct, has
    /// [`ArgKind::Undeclared`], and so does every field of a manifest
    /// written before the kind existed. Neither the layout id nor the
    /// release binding reads it.
    pub kind: ArgKind,
}

impl FieldDescriptor {
    /// The type of the field, as a client should read it.
    ///
    /// The scalar the type declares, by its [name](Scalar::name), when it
    /// declares one of the field's size. Otherwise the layout's spelling.
    /// `type Lamports = WireU64` is spelled `Lamports` and reads `u64`
    /// here.
    pub fn value_type(&self) -> &'static str {
        match self.kind {
            ArgKind::Scalar(scalar) if scalar.size() == self.size => scalar.name(),
            _ => self.canonical_type,
        }
    }

    /// Whether the type declares a scalar of the field's size.
    pub fn is_resolved(&self) -> bool {
        matches!(self.kind, ArgKind::Scalar(scalar) if scalar.size() == self.size)
    }

    /// Whether the spelling alone gives what the type declares: `u8`,
    /// `WireU64`, `Address`. Such a row needs no `resolved` key, so a
    /// layout that spells every field out writes the manifest it wrote
    /// before the key existed, byte for byte.
    pub fn spelling_resolves(&self) -> bool {
        match self.kind {
            ArgKind::Scalar(scalar) => Scalar::spelled(self.canonical_type) == Some(scalar),
            _ => false,
        }
    }

    /// The `resolved` key of the field's manifest row: the scalar the type
    /// declares, where the spelling does not already say it.
    pub fn resolved(&self) -> Option<&'static str> {
        (self.is_resolved() && !self.spelling_resolves()).then(|| self.value_type())
    }
}

/// What the type of a layout field declares, for the macros that write a
/// [`FieldDescriptor`]: the scalar behind the wire shape of a `Pod` type.
/// A type that is not `Pod` falls back to [`UndeclaredFieldKind`].
#[doc(hidden)]
pub struct FieldKindOf<T>(core::marker::PhantomData<T>);

impl<T: hopper_runtime::Pod> FieldKindOf<T> {
    pub const KIND: ArgKind = ArgKind::of_shape(&T::WIRE_SHAPE);
}

/// The kind of a field whose type declares none. See [`FieldKindOf`].
#[doc(hidden)]
pub trait UndeclaredFieldKind {
    const KIND: ArgKind = ArgKind::Undeclared;
}

impl<T> UndeclaredFieldKind for FieldKindOf<T> {}

/// A value rule declared with `#[check(..)]` on a layout field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldRule {
    /// The field the rule guards.
    pub field: &'static str,
    /// The rule as written; `value` names the field's value.
    pub rule: &'static str,
    /// The smallest value the rule admits, when its comparisons with
    /// integer literals decide one.
    pub min: Option<i128>,
    /// The largest value the rule admits, when its comparisons with
    /// integer literals decide one.
    pub max: Option<i128>,
    /// Whether `min` and `max` are the whole rule: every condition in it
    /// compares `value` with an integer literal. A rule that also reads
    /// another field, a constant, or calls a function is not exact, and
    /// its bounds are only the part of it that can be ordered.
    pub exact: bool,
}

/// The `#[check]` rules of one layout, as `hopper::program_manifest!`
/// collects them for the exported manifest.
#[derive(Clone, Copy, Debug)]
pub struct LayoutRules {
    /// Layout name (matches `LayoutManifest::name`).
    pub layout: &'static str,
    /// The layout's `FIELD_RULES`.
    pub rules: &'static [FieldRule],
}

/// Address contract for an array indexed across canonical page accounts.
#[derive(Clone, Copy, Debug)]
pub struct LayoutIndex {
    /// Name of the layout whose ID participates in page address derivation.
    pub layout: &'static str,
    /// Array holding the records.
    pub field: &'static str,
    /// Number of records in each physical page.
    pub slots: u16,
    /// Number of lanes used when distributing IDs across pages.
    pub lanes: u16,
}

/// An index whose selected address bits cannot be represented by a lane count alone.
#[derive(Clone, Copy, Debug)]
pub struct MaskedLayoutIndex {
    pub index: LayoutIndex,
    pub page_mask: u8,
}

/// Program-compiled routing bits for adjacent pairs of physical pages.
#[derive(Clone, Copy, Debug)]
pub struct BankedLayoutIndex {
    pub index: LayoutIndex,
    pub bank_bits: &'static [u8],
}

/// Handwritten and legacy layouts can participate without an index.
#[doc(hidden)]
pub trait DefaultLayoutIndex {
    const HOPPER_INDEX: Option<LayoutIndex> = None;
    const HOPPER_MASKED_INDEX: Option<MaskedLayoutIndex> = None;
    const HOPPER_BANKED_INDEX: Option<BankedLayoutIndex> = None;
}
impl<T> DefaultLayoutIndex for T {}

/// What a context hands each of its address recipes to: the recipe, the
/// accounts it names, and the bytes of the constant seeds it names by their
/// place.
#[doc(hidden)]
pub type AddressRecipeSink<'a> = dyn FnMut(&'static str, &[&str], &[&[u8]]) + 'a;

/// Name the integer of every argument seed a recipe left open.
///
/// A context writes `{"argument":0,"endian":"le","type":"u64"}` for a seed
/// that is the bytes of an argument it spells as a primitive integer. For
/// any other spelling it writes `"type":"?"`: a type alias is an integer
/// only the program crate can see. `kinds` is what each of the handler's
/// arguments declares, in order, and the integer goes in from there. A
/// recipe with an argument that declares no integer is `None`: no client
/// can write that seed.
#[doc(hidden)]
pub fn recipe_with_argument_types(recipe: &'static str, kinds: &[ArgKind]) -> Option<&'static str> {
    use alloc::borrow::Cow;
    // Older generated visitors require a static reference.
    Some(match address_recipe_text(recipe, &[], kinds)? {
        Cow::Borrowed(original) => original,
        Cow::Owned(text) => alloc::boxed::Box::leak(text.into_boxed_str()),
    })
}

/// Fill constant seeds and argument types for the host manifest visitor.
#[doc(hidden)]
pub fn address_recipe_text(
    recipe: &'static str,
    constants: &[&[u8]],
    kinds: &[ArgKind],
) -> Option<alloc::borrow::Cow<'static, str>> {
    use alloc::borrow::Cow;
    let mut text = Cow::Borrowed(recipe);
    for (place, bytes) in constants.iter().enumerate() {
        if bytes.len() > 32 {
            return None;
        }
        let list = bytes
            .iter()
            .map(|byte| alloc::format!("{byte}"))
            .collect::<alloc::vec::Vec<_>>()
            .join(",");
        text = Cow::Owned(text.replace(
            &alloc::format!("{{\"constant\":{place}}}"),
            &alloc::format!("{{\"bytes\":[{list}]}}"),
        ));
    }
    const OPEN: &str = "\"type\":\"?\"";
    if !text.contains(OPEN) {
        return Some(text);
    }
    for (index, kind) in kinds.iter().enumerate() {
        let ArgKind::Scalar(scalar) = kind else {
            continue;
        };
        if !scalar.is_integer() {
            continue;
        }
        for endian in ["le", "be"] {
            text = Cow::Owned(text.replace(
                &alloc::format!("{{\"argument\":{index},\"endian\":\"{endian}\",{OPEN}}}"),
                &alloc::format!(
                    "{{\"argument\":{index},\"endian\":\"{endian}\",\"type\":\"{}\"}}",
                    scalar.name()
                ),
            ));
        }
    }
    if text.contains(OPEN) {
        return None;
    }
    Some(text)
}

/// Fallback for manually implemented context specifications without client PDA recipes.
#[doc(hidden)]
pub trait DefaultAddressRecipes {
    fn __hopper_visit_address_recipes(_: &mut AddressRecipeSink<'_>) {}
}
impl<T> DefaultAddressRecipes for T {}

/// What a context hands each account with a fixed address to: the account
/// and the bytes of the address.
#[doc(hidden)]
pub type FixedAddressSink<'a> = dyn FnMut(&'static str, &[u8]) + 'a;

/// What a program hands each fixed address to: the instruction, the account
/// and the address.
#[doc(hidden)]
pub type ProgramFixedAddressSink<'a> = dyn FnMut(&'static str, &'static str, [u8; 32]) + 'a;

/// Fallback for manually implemented context specifications, which name no
/// fixed address.
#[doc(hidden)]
pub trait DefaultFixedAddresses {
    fn __hopper_visit_fixed_addresses(_: &mut FixedAddressSink<'_>) {}
}
impl<T> DefaultFixedAddresses for T {}

/// What a context hands each account of its account groups with a fixed
/// address to: the group field, the account and the bytes of the address.
#[doc(hidden)]
pub type GroupAddressSink<'a> = dyn FnMut(&'static str, &'static str, &[u8]) + 'a;

/// What a program hands each of those to: the instruction, the group
/// field, the account and the address.
#[doc(hidden)]
pub type ProgramGroupAddressSink<'a> =
    dyn FnMut(&'static str, &'static str, &'static str, [u8; 32]) + 'a;

/// Fallback for manually implemented context specifications, which take no
/// account groups.
#[doc(hidden)]
pub trait DefaultGroupAddresses {
    fn __hopper_visit_group_addresses(_: &mut GroupAddressSink<'_>) {}
}
impl<T> DefaultGroupAddresses for T {}

/// What a context hands each derived account with a seed whose text does
/// not say its bytes to: the account and then the accounts its seeds name,
/// and each such seed as its place among the account's seeds and its bytes.
#[doc(hidden)]
pub type SeedBytesSink<'a> = dyn FnMut(&[&'static str], &[(usize, &[u8])]) + 'a;

/// What a program hands each of those seeds to: the instruction, the
/// account, the seed's place among the account's seeds and its bytes.
#[doc(hidden)]
pub type ProgramSeedBytesSink<'a> = dyn FnMut(&'static str, &'static str, usize, &[u8]) + 'a;

/// Fallback for manually implemented context specifications, whose seed
/// text is all a client has.
#[doc(hidden)]
pub trait DefaultSeedBytes {
    fn __hopper_visit_seed_bytes(_: &mut SeedBytesSink<'_>) {}
}
impl<T> DefaultSeedBytes for T {}

/// A 32-byte address in base58, the way every Solana tool prints it.
///
/// ```
/// use hopper_schema::Base58Address;
///
/// assert_eq!(
///     Base58Address([0; 32]).to_string(),
///     "11111111111111111111111111111111"
/// );
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Base58Address(pub [u8; 32]);

impl Base58Address {
    /// Accept exactly one canonical, 32-byte Solana address.
    pub fn parse(text: &str) -> Option<Self> {
        if !(32..=44).contains(&text.len()) {
            return None;
        }
        crate::anchor_idl::base58_pubkey(text).map(Self)
    }
}

impl fmt::Display for Base58Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use fmt::Write as _;
        const ALPHABET: &[u8; 58] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
        // 32 bytes are at most 44 digits. The digits are kept least
        // significant first while the bytes go in.
        let mut digits = [0u8; 44];
        let mut len = 0usize;
        for byte in self.0 {
            let mut carry = u32::from(byte);
            for digit in digits[..len].iter_mut() {
                carry += u32::from(*digit) << 8;
                *digit = (carry % 58) as u8;
                carry /= 58;
            }
            while carry > 0 {
                digits[len] = (carry % 58) as u8;
                len += 1;
                carry /= 58;
            }
        }
        // A leading zero byte is a `1`, and the number itself has none.
        for _ in self.0.iter().take_while(|byte| **byte == 0) {
            f.write_char('1')?;
        }
        for digit in digits[..len].iter().rev() {
            f.write_char(char::from(ALPHABET[usize::from(*digit)]))?;
        }
        Ok(())
    }
}

/// How a field's rule differs between two releases of a layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleChange {
    /// The same rule text, or two exact rules with the same bounds.
    Unchanged,
    /// Every value the new rule admits the old rule admitted: both rules
    /// are exact and the new bounds lie inside the old ones.
    Tightened,
    /// The new rule admits a value the old bounds refused: stored state
    /// the old program could not produce becomes acceptable.
    Widened,
    /// The text differs and the two rules cannot be ordered: at least one
    /// of them has a condition beyond its literal bounds.
    Rewritten,
}

impl FieldRule {
    /// Compare this rule (the old release) with `new` (the new release).
    pub const fn change_to(&self, new: &FieldRule) -> RuleChange {
        if const_str_eq(self.rule, new.rule) {
            return RuleChange::Unchanged;
        }
        // A missing bound is unbounded on that side.
        let lower_widened = match (self.min, new.min) {
            (Some(old), Some(new)) => new < old,
            (Some(_), None) => true,
            _ => false,
        };
        let upper_widened = match (self.max, new.max) {
            (Some(old), Some(new)) => new > old,
            (Some(_), None) => true,
            _ => false,
        };
        if lower_widened || upper_widened {
            return RuleChange::Widened;
        }
        // Bounds that did not widen order the rules only when the bounds
        // are all there is to both of them.
        if !(self.exact && new.exact) {
            return RuleChange::Rewritten;
        }
        let lower_tightened = match (self.min, new.min) {
            (Some(old), Some(new)) => new > old,
            (None, Some(_)) => true,
            _ => false,
        };
        let upper_tightened = match (self.max, new.max) {
            (Some(old), Some(new)) => new < old,
            (None, Some(_)) => true,
            _ => false,
        };
        if lower_tightened || upper_tightened {
            RuleChange::Tightened
        } else {
            // Two exact rules with the same bounds admit the same values.
            RuleChange::Unchanged
        }
    }
}

/// A layout manifest describing an account type.
#[derive(Clone, Copy, Debug)]
pub struct LayoutManifest {
    /// Layout name.
    pub name: &'static str,
    /// Discriminator byte.
    pub disc: u8,
    /// Version byte.
    pub version: u8,
    /// Layout ID (8-byte fingerprint).
    pub layout_id: [u8; 8],
    /// Total byte size including header.
    ///
    /// For a dynamic-tail layout this is the minimum fixed-prefix size; valid
    /// account data may be longer.
    pub total_size: usize,
    /// Whether bytes after [`Self::total_size`] form a variable-length tail.
    ///
    /// Fixed compact layouts require an exact account length. Dynamic compact
    /// layouts require only this minimum, so generated decoders must carry this
    /// bit rather than infer size policy from field offsets.
    pub has_dynamic_tail: bool,
    /// Number of fields (not counting header).
    pub field_count: usize,
    /// Field descriptors (static slice). Empty for legacy manifests.
    pub fields: &'static [FieldDescriptor],
}

/// The discriminator every layout that declares seeds carries. The same
/// byte as `hopper_runtime::layout::SEEDED_DISC`, which this crate does not
/// depend on. The byte does not name such a layout: the fingerprint at
/// the offset returned by LayoutManifest::layout_id_offset does.
pub const SEEDED_DISC: u8 = 0x5D;

impl LayoutManifest {
    /// Fixed layout with all three control fields in byte zero.
    pub const fn has_tag9(&self) -> bool {
        !self.has_dynamic_tail
            && self.total_size >= 9
            && !self.fields.is_empty()
            && self.fields[0].offset == 9
    }

    /// No header: the first field is the first byte of the account, and
    /// an account is exactly [`Self::total_size`] bytes long.
    pub const fn has_tag0(&self) -> bool {
        !self.has_dynamic_tail && !self.fields.is_empty() && self.fields[0].offset == 0
    }

    /// The byte that closes an account of a layout with no header which
    /// stores its seeds: the high bit and six bits of the fingerprint.
    /// The last row, named `tag`, is that byte. A layout with no header
    /// and no seeds stores nothing that names it: its address does.
    pub const fn final_tag(&self) -> Option<u8> {
        if !self.has_tag0() || self.disc != SEEDED_DISC {
            return None;
        }
        let last = &self.fields[self.fields.len() - 1];
        if const_str_eq(last.name, "tag")
            && last.size == 1
            && last.offset as usize + 1 == self.total_size
        {
            Some(0x80 | (self.layout_id[0] & 0x3f))
        } else {
            None
        }
    }

    /// Offset of the signing bump in a tagged account. The derive reserves
    /// the field name "bump" in seeded layouts. An ordinary last seed can
    /// end in zero and an address-bound account can have a user bump field.
    pub const fn kept_bump_offset(&self) -> Option<usize> {
        if self.final_tag().is_none() || self.fields.len() < 2 {
            return None;
        }
        let bump = &self.fields[self.fields.len() - 2];
        if const_str_eq(bump.name, "bump")
            && bump.size == 1
            && bump.offset as usize + 2 == self.total_size
        {
            Some(bump.offset as usize)
        } else {
            None
        }
    }

    /// Check exact length, the final tag and any retained signing bump.
    pub fn matches_tag0(&self, data: &[u8]) -> bool {
        if !self.has_tag0() || data.len() != self.total_size {
            return false;
        }
        let Some(tag) = self.final_tag() else {
            return self.disc != SEEDED_DISC;
        };
        data.last() == Some(&tag)
            && self
                .kept_bump_offset()
                .is_none_or(|offset| data[offset] != 0)
    }

    /// The reserved tag names version one at epoch one. Unlike unseeded
    /// layouts it cannot also accept 0x1d, a possible compact discriminator.
    pub const fn has_seeded_tag9(&self) -> bool {
        self.has_tag9() && self.disc == SEEDED_DISC
    }

    pub(crate) const fn tag9_mask(&self) -> u8 {
        if self.has_seeded_tag9() {
            0xff
        } else {
            0xbf
        }
    }

    /// The first wire byte at schema epoch one.
    pub const fn initial_tag(&self) -> u8 {
        if self.has_tag9() && !self.has_seeded_tag9() {
            self.disc | self.version << 3 | 0x40
        } else {
            self.disc
        }
    }

    /// A fixed layout with version and epoch encoded in byte one.
    pub const fn has_packed_epoch(&self) -> bool {
        !self.has_dynamic_tail
            && self.total_size >= 10
            && !self.fields.is_empty()
            && self.fields[0].offset == 10
    }

    /// Fixed header without independent flags.
    pub const fn has_short_header(&self) -> bool {
        self.has_tag9() || self.has_packed_epoch() || self.has_epoch8() || self.has_epoch16()
    }

    /// Version byte for layouts with a separate version. For tag9 use initial_tag.
    pub const fn initial_version_byte(&self) -> u8 {
        if self.has_tag9() {
            self.layout_id[0]
        } else if self.has_packed_epoch() {
            self.version | 0x40
        } else {
            self.version
        }
    }

    /// Fixed one-byte epoch followed by the layout ID at byte three.
    pub const fn has_epoch8(&self) -> bool {
        !self.has_dynamic_tail
            && self.total_size >= 11
            && !self.fields.is_empty()
            && self.fields[0].offset == 11
    }

    /// First byte of the layout ID in a headered account.
    pub const fn layout_id_offset(&self) -> usize {
        if self.has_tag9() {
            1
        } else if self.has_packed_epoch() {
            2
        } else if self.has_epoch8() {
            3
        } else {
            4
        }
    }

    /// Number of bytes through the end of the layout ID.
    pub const fn header_prefix_len(&self) -> usize {
        self.layout_id_offset() + 8
    }

    /// A fixed header12 layout places its first field at byte 12.
    pub const fn has_epoch16(&self) -> bool {
        !self.has_dynamic_tail
            && self.total_size >= 12
            && !self.fields.is_empty()
            && self.fields[0].offset == 12
    }

    /// Header length including the discriminator.
    pub fn header_len(&self) -> usize {
        if self.has_tag0() {
            0
        } else if self.has_tag9() {
            9
        } else if self.has_packed_epoch() {
            10
        } else if self.has_epoch8() {
            11
        } else if self.has_epoch16() {
            12
        } else if self.is_headered() {
            HEADER_LEN
        } else {
            1
        }
    }

    /// Whether accounts of this layout store a layout fingerprint.
    ///
    /// A macro-generated compact layout starts its first field at offset 1,
    /// and an empty compact layout is shorter than the header.
    pub fn is_headered(&self) -> bool {
        let mut first: Option<u16> = None;
        let mut i = 0;
        while i < self.fields.len() {
            let offset = self.fields[i].offset;
            first = match first {
                Some(lowest) if lowest <= offset => Some(lowest),
                _ => Some(offset),
            };
            i += 1;
        }
        self.has_short_header()
            || (!self.has_tag0() && first != Some(1) && self.total_size >= HEADER_LEN)
    }

    /// Whether the discriminator alone does not name this layout: it has
    /// the header and carries [`SEEDED_DISC`]. Tools match its accounts on
    /// [`header_prefix`](Self::header_prefix).
    pub fn named_by_fingerprint(&self) -> bool {
        self.disc == SEEDED_DISC && self.is_headered()
    }

    /// Creation prefix, zero-padded to the widest fingerprint end.
    /// Use only the first [`Self::header_prefix_len`] bytes as a filter.
    pub fn header_prefix(&self) -> [u8; 12] {
        let mut prefix = [0u8; 12];
        prefix[0] = self.initial_tag();
        prefix[1] = self.initial_version_byte();
        if self.has_epoch8() || self.has_epoch16() {
            prefix[2] = 1;
        }
        let mut i = 0;
        while i < 8 {
            prefix[self.layout_id_offset() + i] = self.layout_id[i];
            i += 1;
        }
        prefix
    }
}

// -- Layout Fingerprint v2 --

/// Extended layout fingerprint combining wire-level and semantic identity.
///
/// The **wire hash** matches the 8-byte `layout_id` stored in the account header
/// and captures the raw byte layout (field sizes, offsets, types).
///
/// The **semantic hash** additionally folds in field intents, enabling detection
/// of semantic changes that don't alter the wire format (e.g. reinterpreting a
/// `u64` from `Balance` to `Timestamp`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayoutFingerprint {
    /// Wire-layout hash (matches the header layout_id).
    pub wire_hash: [u8; 8],
    /// Semantic hash incorporating field intents, names, and roles.
    pub semantic_hash: [u8; 8],
}

impl LayoutFingerprint {
    /// Compute a fingerprint from a layout manifest.
    ///
    /// `wire_hash` is taken directly from `manifest.layout_id`.
    /// `semantic_hash` is a deterministic FNV-1a-64 over field names, types,
    /// sizes, offsets, and intents.
    pub const fn from_manifest(manifest: &LayoutManifest) -> Self {
        Self {
            wire_hash: manifest.layout_id,
            semantic_hash: Self::compute_semantic(manifest.fields),
        }
    }

    /// Whether both wire and semantic fingerprints match.
    pub const fn is_identical(&self, other: &Self) -> bool {
        let mut i = 0;
        while i < 8 {
            if self.wire_hash[i] != other.wire_hash[i] {
                return false;
            }
            if self.semantic_hash[i] != other.semantic_hash[i] {
                return false;
            }
            i += 1;
        }
        true
    }

    /// Whether wire layout matches but semantics differ.
    ///
    /// This detects reinterpretation: same bytes on the wire, different meaning.
    pub const fn wire_matches_but_semantics_differ(&self, other: &Self) -> bool {
        let mut wire_eq = true;
        let mut sem_eq = true;
        let mut i = 0;
        while i < 8 {
            if self.wire_hash[i] != other.wire_hash[i] {
                wire_eq = false;
            }
            if self.semantic_hash[i] != other.semantic_hash[i] {
                sem_eq = false;
            }
            i += 1;
        }
        wire_eq && !sem_eq
    }

    /// FNV-1a-64 over field descriptors including intents.
    const fn compute_semantic(fields: &[FieldDescriptor]) -> [u8; 8] {
        const FNV_OFFSET: u64 = 0xcbf29ce484222325;
        const FNV_PRIME: u64 = 0x00000100000001B3;

        let mut hash = FNV_OFFSET;
        let mut i = 0;
        while i < fields.len() {
            // Mix in name bytes
            let name = fields[i].name.as_bytes();
            let mut j = 0;
            while j < name.len() {
                hash ^= name[j] as u64;
                hash = hash.wrapping_mul(FNV_PRIME);
                j += 1;
            }
            // Mix in type bytes
            let ty = fields[i].canonical_type.as_bytes();
            j = 0;
            while j < ty.len() {
                hash ^= ty[j] as u64;
                hash = hash.wrapping_mul(FNV_PRIME);
                j += 1;
            }
            // Mix in size, offset
            hash ^= fields[i].size as u64;
            hash = hash.wrapping_mul(FNV_PRIME);
            hash ^= fields[i].offset as u64;
            hash = hash.wrapping_mul(FNV_PRIME);
            // Mix in intent discriminant (the semantic component)
            hash ^= fields[i].intent as u8 as u64;
            hash = hash.wrapping_mul(FNV_PRIME);
            i += 1;
        }
        hash.to_le_bytes()
    }
}

impl fmt::Display for LayoutFingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "wire=")?;
        let mut i = 0;
        while i < 8 {
            let _ = write!(f, "{:02x}", self.wire_hash[i]);
            i += 1;
        }
        write!(f, " sem=")?;
        i = 0;
        while i < 8 {
            let _ = write!(f, "{:02x}", self.semantic_hash[i]);
            i += 1;
        }
        Ok(())
    }
}

// -- Compatibility Checking --

/// Check if two layout manifests are append-compatible.
///
/// Returns `true` if `newer` is a strict superset of `older`:
/// - Same discriminator
/// - `newer.version > older.version`
/// - `newer.total_size >= older.total_size`
/// - Different layout IDs (proving the change)
#[inline]
pub fn is_append_compatible(older: &LayoutManifest, newer: &LayoutManifest) -> bool {
    older.disc == newer.disc
        && newer.version > older.version
        && newer.total_size >= older.total_size
        && older.layout_id != newer.layout_id
}

/// Check if migration is required between two manifests.
///
/// Migration is required when:
/// - Same discriminator but different layout IDs
/// - The newer layout is NOT append-compatible (fields changed, not just appended)
#[inline]
pub fn requires_migration(older: &LayoutManifest, newer: &LayoutManifest) -> bool {
    older.disc == newer.disc && older.layout_id != newer.layout_id
}

/// Check if accounts written by `newer` can still be parsed by code expecting `older`.
///
/// Backward-readable means:
/// - Same discriminator
/// - All fields in `older` exist in `newer` with the same name, type, and size
/// - No fields were reordered (shared prefix is intact)
///
/// This is useful for progressive rollouts: if backward-readable, both V(N) and
/// V(N+1) code can coexist, reading each other's accounts (V(N) ignores extra
/// fields at the end).
///
/// Note: This does NOT mean no migration is needed -- the layout_id will still
/// differ, so strict loaders will reject the data. This checks the *wire-level*
/// compatibility of the prefix.
#[inline]
pub const fn is_backward_readable(older: &LayoutManifest, newer: &LayoutManifest) -> bool {
    // A layout with no header is read at its exact length, so no reader
    // of an older one accepts a longer account.
    if older.disc != newer.disc
        || older.has_tag0()
        || newer.has_tag0()
        || older.has_tag9() != newer.has_tag9()
        || older.has_packed_epoch() != newer.has_packed_epoch()
        || older.has_epoch8() != newer.has_epoch8()
        || older.has_epoch16() != newer.has_epoch16()
    {
        return false;
    }
    // All older fields must exist in newer at the same positions with same types.
    if newer.field_count < older.field_count {
        return false;
    }
    let mut i = 0;
    while i < older.field_count {
        let old_f = &older.fields[i];
        // Newer must have a field at the same index with matching name, type, size.
        if i >= newer.field_count {
            return false;
        }
        let new_f = &newer.fields[i];
        if !const_str_eq(old_f.name, new_f.name)
            || !const_str_eq(old_f.canonical_type, new_f.canonical_type)
            || old_f.size != new_f.size
        {
            return false;
        }
        i += 1;
    }
    // Newer may have extra fields at the end -- that's fine for backward reading.
    true
}

// -- Compatibility Verdict --

/// Unified compatibility verdict between two layout versions.
///
/// Replaces ad-hoc boolean checks with a single, ranked classification.
/// The ordering is from least disruptive to most disruptive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompatibilityVerdict {
    /// Layouts are byte-identical (same layout_id).
    Identical,
    /// Same wire layout (field count, sizes, offsets, types all match)
    /// but `layout_id` differs. Semantic metadata changed (e.g. field
    /// intent, layout name). Safe to read, no migration needed.
    WireCompatible,
    /// Same discriminator, old field prefix intact in new layout.
    /// Old readers can still parse new accounts (they ignore the tail).
    /// Covers both strict append (new fields only at the end) and
    /// prefix-preserving changes. No forced migration required.
    AppendSafe,
    /// Breaking change: field types changed, fields removed, or prefix
    /// altered. Full migration required before deploying new code.
    MigrationRequired,
    /// Different discriminators. These are fundamentally different types.
    Incompatible,
}

impl CompatibilityVerdict {
    /// Compute the verdict for a version transition.
    #[inline]
    pub fn between(older: &LayoutManifest, newer: &LayoutManifest) -> Self {
        if older.layout_id == newer.layout_id {
            return Self::Identical;
        }
        if older.disc != newer.disc {
            return Self::Incompatible;
        }
        let backward = is_backward_readable(older, newer);
        // Wire-compatible: identical wire layout but layout_id differs
        // (only semantic metadata changed, e.g. field intent).
        if backward
            && older.field_count == newer.field_count
            && older.total_size == newer.total_size
        {
            return Self::WireCompatible;
        }
        if backward {
            Self::AppendSafe
        } else {
            Self::MigrationRequired
        }
    }

    /// Human-readable name.
    #[inline]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Identical => "identical",
            Self::WireCompatible => "wire-compatible",
            Self::AppendSafe => "append-safe",
            Self::MigrationRequired => "migration-required",
            Self::Incompatible => "incompatible",
        }
    }

    /// Whether the transition is safe without any migration.
    #[inline]
    pub const fn is_safe(self) -> bool {
        matches!(
            self,
            Self::Identical | Self::WireCompatible | Self::AppendSafe
        )
    }

    /// Whether old readers can still parse accounts written by the new layout.
    #[inline]
    pub const fn is_backward_readable(self) -> bool {
        matches!(
            self,
            Self::Identical | Self::WireCompatible | Self::AppendSafe
        )
    }

    /// Whether a migration instruction is required.
    #[inline]
    pub const fn requires_migration(self) -> bool {
        matches!(self, Self::MigrationRequired)
    }

    /// Refine a verdict using segment-role information.
    ///
    /// The base `between()` is field-level only. When a segmented account
    /// has role metadata, this method can soften or escalate:
    ///
    /// * A `MigrationRequired` verdict is softened to `AppendSafe` when
    ///   **all** changed segments are clearable or rebuildable (Cache,
    ///   Index, Journal). Core / Audit / Extension changes stay breaking.
    ///
    /// * An `AppendSafe` verdict is escalated to `MigrationRequired` when
    ///   **any** modified segment is immutable-after-init (Audit).
    pub fn refine_with_roles<const N: usize>(self, report: &SegmentMigrationReport<N>) -> Self {
        match self {
            Self::MigrationRequired => {
                // If every segment that must change is clearable or
                // rebuildable, the migration is effectively append-safe.
                let mut i = 0;
                let mut all_soft = true;
                while i < report.count {
                    let adv = &report.advice[i];
                    if adv.must_preserve && !adv.clearable && !adv.rebuildable {
                        // At least one hard segment -- stay breaking.
                        all_soft = false;
                        break;
                    }
                    i += 1;
                }
                if all_soft && report.count > 0 {
                    Self::AppendSafe
                } else {
                    self
                }
            }
            Self::AppendSafe => {
                // Escalate if any immutable (Audit) segment was touched.
                let mut i = 0;
                while i < report.count {
                    if report.advice[i].immutable {
                        return Self::MigrationRequired;
                    }
                    i += 1;
                }
                self
            }
            _ => self,
        }
    }
}

impl fmt::Display for CompatibilityVerdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

// ---------------------------------------------------------------------------
// Compatibility Explain -- human-readable verdict context
// ---------------------------------------------------------------------------

/// A structured, human-readable explanation of a compatibility verdict.
///
/// Goes beyond the raw verdict to tell operators *why* a transition is
/// safe or dangerous, what segments are involved, and what action is needed.
pub struct CompatibilityExplain {
    /// The computed verdict.
    pub verdict: CompatibilityVerdict,
    /// Fields that were added in the newer layout.
    pub added_fields: [&'static str; 16],
    /// Number of valid entries in `added_fields`.
    pub added_count: u8,
    /// Fields that were removed in the newer layout (breaking).
    pub removed_fields: [&'static str; 16],
    /// Number of valid entries in `removed_fields`.
    pub removed_count: u8,
    /// Fields that were changed (type or size mismatch).
    pub changed_fields: [&'static str; 16],
    /// Number of valid entries in `changed_fields`.
    pub changed_count: u8,
    /// Whether the semantic hash changed (meaning shifted even if wire is the same).
    pub semantic_drift: bool,
    /// One-line human-readable summary.
    pub summary: &'static str,
}

impl CompatibilityExplain {
    /// Generate a full explanation from two layout manifests.
    pub fn between(older: &LayoutManifest, newer: &LayoutManifest) -> Self {
        let verdict = CompatibilityVerdict::between(older, newer);

        let mut added = [""; 16];
        let mut added_n = 0u8;
        let mut removed = [""; 16];
        let mut removed_n = 0u8;
        let mut changed = [""; 16];
        let mut changed_n = 0u8;

        // Directly iterate manifest fields so we keep the 'static lifetime.
        let shared = if older.field_count < newer.field_count {
            older.field_count
        } else {
            newer.field_count
        };

        let mut i = 0;
        while i < shared {
            let old_f = &older.fields[i];
            let new_f = &newer.fields[i];
            let name_eq = const_str_eq(old_f.name, new_f.name);
            let type_eq = const_str_eq(old_f.canonical_type, new_f.canonical_type);
            let size_eq = old_f.size == new_f.size;
            if !(name_eq && type_eq && size_eq) && (changed_n as usize) < 16 {
                changed[changed_n as usize] = old_f.name;
                changed_n += 1;
            }
            i += 1;
        }
        // Fields only in newer (added).
        while i < newer.field_count {
            if (added_n as usize) < 16 {
                added[added_n as usize] = newer.fields[i].name;
                added_n += 1;
            }
            i += 1;
        }
        // Fields only in older (removed).
        let mut j = shared;
        while j < older.field_count {
            if (removed_n as usize) < 16 {
                removed[removed_n as usize] = older.fields[j].name;
                removed_n += 1;
            }
            j += 1;
        }

        let fp_old = LayoutFingerprint::from_manifest(older);
        let fp_new = LayoutFingerprint::from_manifest(newer);
        let semantic_drift = fp_old.wire_matches_but_semantics_differ(&fp_new);

        let summary = match verdict {
            CompatibilityVerdict::Identical => "Layouts are byte-identical. No action needed.",
            CompatibilityVerdict::WireCompatible => {
                if semantic_drift {
                    "Wire layout matches but field semantics changed. Review field intents."
                } else {
                    "Wire layout matches with metadata-only changes. Safe to deploy."
                }
            }
            CompatibilityVerdict::AppendSafe => {
                "New fields appended at the end. Old readers still work."
            }
            CompatibilityVerdict::MigrationRequired => {
                "Breaking field changes. Migration instruction required before deploy."
            }
            CompatibilityVerdict::Incompatible => {
                "Different discriminators. These are unrelated account types."
            }
        };

        Self {
            verdict,
            added_fields: added,
            added_count: added_n,
            removed_fields: removed,
            removed_count: removed_n,
            changed_fields: changed,
            changed_count: changed_n,
            semantic_drift,
            summary,
        }
    }
}

impl fmt::Display for CompatibilityExplain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "Verdict: {} ({})", self.verdict.name(), self.summary)?;
        if self.added_count > 0 {
            write!(f, "  Added:")?;
            let mut i = 0;
            while i < self.added_count as usize {
                write!(f, " {}", self.added_fields[i])?;
                i += 1;
            }
            writeln!(f)?;
        }
        if self.removed_count > 0 {
            write!(f, "  Removed:")?;
            let mut i = 0;
            while i < self.removed_count as usize {
                write!(f, " {}", self.removed_fields[i])?;
                i += 1;
            }
            writeln!(f)?;
        }
        if self.changed_count > 0 {
            write!(f, "  Changed:")?;
            let mut i = 0;
            while i < self.changed_count as usize {
                write!(f, " {}", self.changed_fields[i])?;
                i += 1;
            }
            writeln!(f)?;
        }
        if self.semantic_drift {
            writeln!(
                f,
                "  Warning: semantic drift detected (wire matches but meaning changed)"
            )?;
        }
        Ok(())
    }
}

/// Field-level compatibility result.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FieldCompat {
    /// Field exists in both versions with identical type and size.
    Identical,
    /// Field exists in both but type or size changed (breaking).
    Changed,
    /// Field was added in the newer version (append-safe).
    Added,
    /// Field was removed in the newer version (breaking).
    Removed,
}

/// Compare two manifests field-by-field.
///
/// Returns up to `N` field comparison results. Each entry is
/// (field_name, FieldCompat). Checks that shared prefix fields are
/// identical and classifies remaining fields as Added or Removed.
#[inline]
pub const fn compare_fields<'a, const N: usize>(
    older: &'a LayoutManifest,
    newer: &'a LayoutManifest,
) -> FieldCompatReport<'a, N> {
    let mut report = FieldCompatReport {
        entries: [FieldCompatEntry {
            name: "",
            status: FieldCompat::Identical,
        }; N],
        count: 0,
        is_append_safe: true,
    };

    // Check shared prefix
    let shared = if older.field_count < newer.field_count {
        older.field_count
    } else {
        newer.field_count
    };

    let mut i = 0;
    while i < shared && report.count < N {
        let old_f = &older.fields[i];
        let new_f = &newer.fields[i];

        let name_eq = const_str_eq(old_f.name, new_f.name);
        let type_eq = const_str_eq(old_f.canonical_type, new_f.canonical_type);
        let size_eq = old_f.size == new_f.size;

        let status = if name_eq && type_eq && size_eq {
            FieldCompat::Identical
        } else {
            report.is_append_safe = false;
            FieldCompat::Changed
        };

        report.entries[report.count] = FieldCompatEntry {
            name: old_f.name,
            status,
        };
        report.count += 1;
        i += 1;
    }

    // Fields only in newer (added)
    while i < newer.field_count && report.count < N {
        report.entries[report.count] = FieldCompatEntry {
            name: newer.fields[i].name,
            status: FieldCompat::Added,
        };
        report.count += 1;
        i += 1;
    }

    // Fields only in older (removed -- breaking)
    let mut j = shared;
    while j < older.field_count && report.count < N {
        report.entries[report.count] = FieldCompatEntry {
            name: older.fields[j].name,
            status: FieldCompat::Removed,
        };
        report.count += 1;
        report.is_append_safe = false;
        j += 1;
    }

    report
}

/// A single field compatibility entry.
#[derive(Clone, Copy)]
pub struct FieldCompatEntry<'a> {
    pub name: &'a str,
    pub status: FieldCompat,
}

/// Result of a field-level compatibility comparison.
pub struct FieldCompatReport<'a, const N: usize> {
    pub entries: [FieldCompatEntry<'a>; N],
    pub count: usize,
    /// True if all changes are append-only (no mutations or removals).
    pub is_append_safe: bool,
}

impl<'a, const N: usize> FieldCompatReport<'a, N> {
    /// Number of field comparison entries.
    #[inline(always)]
    pub fn len(&self) -> usize {
        self.count
    }

    /// Whether the report has no entries.
    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Get entry by index.
    #[inline(always)]
    pub fn get(&self, i: usize) -> Option<&FieldCompatEntry<'a>> {
        if i < self.count {
            Some(&self.entries[i])
        } else {
            None
        }
    }

    /// Whether the schema change is append-safe (no breaking changes).
    #[inline(always)]
    pub fn is_append_safe(&self) -> bool {
        self.is_append_safe
    }

    /// Count fields with a specific status.
    #[inline]
    pub fn count_status(&self, status: FieldCompat) -> usize {
        let mut n = 0;
        let mut i = 0;
        while i < self.count {
            if self.entries[i].status == status {
                n += 1;
            }
            i += 1;
        }
        n
    }
}

// -- Account Header Decoder --

/// Decoded account header for inspection/tooling.
#[derive(Clone, Copy)]
pub struct DecodedHeader {
    pub disc: u8,
    pub version: u8,
    pub flags: u16,
    pub layout_id: [u8; 8],
    pub schema_epoch: u32,
}

/// Decode an account header from raw bytes.
///
/// Works on any data that starts with a 16-byte Hopper header.
/// Does not validate -- just reads the bytes.
#[inline]
pub fn decode_header(data: &[u8]) -> Option<DecodedHeader> {
    if data.len() < HEADER_LEN {
        return None;
    }
    Some(DecodedHeader {
        disc: data[0],
        version: data[1],
        flags: u16::from_le_bytes([data[2], data[3]]),
        layout_id: [
            data[4], data[5], data[6], data[7], data[8], data[9], data[10], data[11],
        ],
        schema_epoch: u32::from_le_bytes([data[12], data[13], data[14], data[15]]),
    })
}

/// Read a header according to its manifest, including both fixed short formats.
pub fn decode_layout_header(data: &[u8], layout: &LayoutManifest) -> Option<DecodedHeader> {
    if !layout.is_headered()
        || data.len() < layout.header_len()
        || (if layout.has_tag9() && !layout.has_seeded_tag9() {
            data[0] & 7
        } else {
            data[0]
        }) != layout.disc
        || (if layout.has_seeded_tag9() {
            1
        } else if layout.has_tag9() {
            (data[0] >> 3) & 7
        } else if layout.has_packed_epoch() {
            data[1] & 0x3f
        } else {
            data[1]
        }) != layout.version
        || data[layout.layout_id_offset()..layout.header_prefix_len()] != layout.layout_id
    {
        return None;
    }
    if layout.has_short_header() {
        Some(DecodedHeader {
            disc: layout.disc,
            version: layout.version,
            flags: 0,
            layout_id: layout.layout_id,
            schema_epoch: if layout.has_tag9() {
                u32::from(data[0] >> 6)
            } else if layout.has_packed_epoch() {
                u32::from(data[1] >> 6)
            } else if layout.has_epoch8() {
                u32::from(data[2])
            } else {
                u16::from_le_bytes([data[2], data[3]]) as u32
            },
        })
    } else {
        decode_header(data)
    }
}

/// Try to identify which manifest matches an account's header.
///
/// Scans a list of manifests for matching disc + layout_id.
/// Returns the index and manifest if found.
#[inline]
pub fn identify_account<'a>(
    data: &[u8],
    manifests: &'a [LayoutManifest],
) -> Option<(usize, &'a LayoutManifest)> {
    let disc = *data.first()?;
    let mut i = 0;
    while i < manifests.len() {
        let m = &manifests[i];
        if m.has_tag9() {
            if decode_layout_header(data, m).is_some() {
                return Some((i, m));
            }
        } else if m.disc == disc
            && data.len() >= m.header_len()
            && data.get(m.layout_id_offset()..m.header_prefix_len()) == Some(&m.layout_id[..])
            && m.is_headered()
        {
            return Some((i, m));
        }
        i += 1;
    }
    // No fingerprint matched. A layout with no header is told by its
    // length and its final tag, which name it only when one layout here
    // fits. A final tag is six bits and a bare length is weaker still,
    // so a tagged match is preferred and two of a kind name nothing.
    let mut found: Option<(usize, &'a LayoutManifest)> = None;
    let mut tagged = false;
    let mut twice = false;
    let mut j = 0;
    while j < manifests.len() {
        let m = &manifests[j];
        if m.matches_tag0(data) {
            let has_tag = m.final_tag().is_some();
            if found.is_none() || (has_tag && !tagged) {
                found = Some((j, m));
                tagged = has_tag;
                twice = false;
            } else if has_tag == tagged {
                twice = true;
            }
        }
        j += 1;
    }
    if twice {
        None
    } else {
        found
    }
}

// -- Segment Inspector --

/// Decoded segment entry for inspection.
#[derive(Clone, Copy)]
pub struct DecodedSegment {
    pub id: [u8; 4],
    pub offset: u32,
    pub size: u32,
    pub flags: u16,
    pub version: u8,
}

/// Decode segment entries from a segmented account.
///
/// Returns up to `N` segments. Works on raw account data that
/// starts with a 16-byte header followed by the segment registry.
#[inline]
pub fn decode_segments<const N: usize>(data: &[u8]) -> Option<(usize, [DecodedSegment; N])> {
    let registry_start = HEADER_LEN;
    if data.len() < registry_start + 4 {
        return None;
    }

    let count = u16::from_le_bytes([data[registry_start], data[registry_start + 1]]) as usize;
    if count > N {
        return None;
    }

    let entries_start = registry_start + 4;
    let mut segments = [DecodedSegment {
        id: [0; 4],
        offset: 0,
        size: 0,
        flags: 0,
        version: 0,
    }; N];

    let mut i = 0;
    while i < count {
        let off = entries_start + i * 16;
        if off + 16 > data.len() {
            return None;
        }
        segments[i] = DecodedSegment {
            id: [data[off], data[off + 1], data[off + 2], data[off + 3]],
            offset: u32::from_le_bytes([
                data[off + 4],
                data[off + 5],
                data[off + 6],
                data[off + 7],
            ]),
            size: u32::from_le_bytes([
                data[off + 8],
                data[off + 9],
                data[off + 10],
                data[off + 11],
            ]),
            flags: u16::from_le_bytes([data[off + 12], data[off + 13]]),
            version: data[off + 14],
        };
        i += 1;
    }

    Some((count, segments))
}

// -- Manifest Registry --

/// A static registry of all layout manifests for a program.
///
/// Pass this to `identify_account` or CLI tooling to decode
/// arbitrary accounts from a program.
///
/// ```ignore
/// const MANIFESTS: ManifestRegistry<3> = ManifestRegistry::new(&[
///     VAULT_MANIFEST,
///     POOL_MANIFEST,
///     POSITION_MANIFEST,
/// ]);
///
/// if let Some((idx, manifest)) = MANIFESTS.identify(data) {
///     // Found matching layout
/// }
/// ```
pub struct ManifestRegistry<const N: usize> {
    manifests: [Option<LayoutManifest>; N],
    count: usize,
}

impl<const N: usize> ManifestRegistry<N> {
    /// Create an empty registry.
    #[inline(always)]
    pub const fn empty() -> Self {
        Self {
            manifests: [None; N],
            count: 0,
        }
    }

    /// Create a registry from a slice of manifests.
    #[inline]
    pub const fn from_slice(manifests: &[LayoutManifest]) -> Self {
        let mut reg = Self::empty();
        let mut i = 0;
        while i < manifests.len() && i < N {
            reg.manifests[i] = Some(manifests[i]);
            reg.count += 1;
            i += 1;
        }
        reg
    }

    /// Number of registered manifests.
    #[inline(always)]
    pub const fn len(&self) -> usize {
        self.count
    }

    /// Whether the registry has no manifests.
    #[inline(always)]
    pub const fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Try to identify an account from header data.
    #[inline]
    pub fn identify(&self, data: &[u8]) -> Option<(usize, &LayoutManifest)> {
        let header = decode_header(data)?;
        let mut i = 0;
        while i < self.count {
            if let Some(m) = &self.manifests[i] {
                if m.disc == header.disc && m.layout_id == header.layout_id {
                    return Some((i, m));
                }
            }
            i += 1;
        }
        None
    }

    /// Get a manifest by index.
    #[inline]
    pub fn get(&self, index: usize) -> Option<&LayoutManifest> {
        if index < self.count {
            self.manifests[index].as_ref()
        } else {
            None
        }
    }

    /// Find a manifest by discriminator.
    #[inline]
    pub fn find_by_disc(&self, disc: u8) -> Option<&LayoutManifest> {
        let mut i = 0;
        while i < self.count {
            if let Some(m) = &self.manifests[i] {
                if m.disc == disc {
                    return Some(m);
                }
            }
            i += 1;
        }
        None
    }

    /// Find a manifest by layout_id.
    #[inline]
    pub fn find_by_layout_id(&self, layout_id: &[u8; 8]) -> Option<&LayoutManifest> {
        let mut i = 0;
        while i < self.count {
            if let Some(m) = &self.manifests[i] {
                if &m.layout_id == layout_id {
                    return Some(m);
                }
            }
            i += 1;
        }
        None
    }
}

// -- Helpers --

/// Const string equality used by generated cross-macro contract assertions.
#[inline]
#[doc(hidden)]
pub const fn const_str_eq(a: &str, b: &str) -> bool {
    let a = a.as_bytes();
    let b = b.as_bytes();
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

/// Whether two layout ids are the same eight bytes. Written out because
/// `==` on an array is a trait call, which a `const fn` cannot make.
const fn layout_ids_match(a: &[u8; 8], b: &[u8; 8]) -> bool {
    let mut i = 0;
    while i < 8 {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

// -- Migration Planner --

/// Migration policy for a version transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MigrationPolicy {
    /// No changes -- manifests are identical.
    NoOp,
    /// Append-only: new fields added at end. Existing data valid as-is.
    /// Just update header (version + layout_id). No data movement needed.
    AppendOnly,
    /// Migration required: field types/sizes changed, or fields removed.
    /// Must allocate new account, copy compatible prefix, zero-init new region.
    RequiresMigration,
    /// Incompatible: different discriminators or fundamental layout mismatch.
    Incompatible,
}

/// A step in the migration plan.
#[derive(Clone, Copy)]
pub struct MigrationStep<'a> {
    /// Step type.
    pub action: MigrationAction,
    /// Target field name (if field-specific).
    pub field: &'a str,
    /// Byte offset for this step.
    pub offset: u16,
    /// Byte count for this step.
    pub size: u16,
}

/// Migration action type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MigrationAction {
    /// Copy bytes from old account at (offset, size) to new account.
    CopyPrefix,
    /// Zero-initialize new region at (offset, size).
    ZeroInit,
    /// Update the account header (version + layout_id).
    UpdateHeader,
    /// Realloc the account to new size (grows in place if possible).
    Realloc,
}

/// A generated migration plan between two layout versions.
///
/// Contains ordered steps to transform V(N) account data to V(N+1).
/// All steps are stack-allocated to stay `no_std`/`no_alloc`.
pub struct MigrationPlan<'a, const N: usize> {
    pub policy: MigrationPolicy,
    pub steps: [MigrationStep<'a>; N],
    pub step_count: usize,
    /// Old total size.
    pub old_size: usize,
    /// New total size.
    pub new_size: usize,
    /// How many bytes must be copied from old to new.
    pub copy_bytes: usize,
    /// How many bytes are newly zero-initialized.
    pub zero_bytes: usize,
    /// Whether V(N) code can still parse V(N+1) accounts (prefix-compatible).
    pub backward_readable: bool,
}

impl<'a, const N: usize> MigrationPlan<'a, N> {
    /// Generate a migration plan from two manifests.
    ///
    /// Analyzes the field-level diff and produces an ordered list of
    /// concrete steps (copy prefix, zero-init new fields, update header).
    ///
    /// This is a `const fn`. Two manifests that are constants give a plan
    /// that is one, worked out when the program compiles:
    ///
    /// ```ignore
    /// const V1_TO_V2: MigrationPlan<'static, 16> =
    ///     MigrationPlan::generate(&VAULT_V1_MANIFEST, &VAULT_V2_MANIFEST);
    /// const _: () = assert!(!matches!(V1_TO_V2.policy, MigrationPolicy::Incompatible));
    /// ```
    ///
    /// A program that does this carries none of the planner. One that calls
    /// it in a handler carries all of it, and the planner indexes a
    /// manifest by its field count, so it brings the code that prints an
    /// index that missed: about 5 KB.
    pub const fn generate(older: &'a LayoutManifest, newer: &'a LayoutManifest) -> Self {
        let mut plan = Self {
            policy: MigrationPolicy::NoOp,
            steps: [MigrationStep {
                action: MigrationAction::CopyPrefix,
                field: "",
                offset: 0,
                size: 0,
            }; N],
            step_count: 0,
            old_size: older.total_size,
            new_size: newer.total_size,
            copy_bytes: 0,
            zero_bytes: 0,
            backward_readable: is_backward_readable(older, newer),
        };

        // Same layout -- no-op
        if layout_ids_match(&older.layout_id, &newer.layout_id) {
            plan.policy = MigrationPolicy::NoOp;
            return plan;
        }

        // Different discriminators -- incompatible. So is any change to
        // a layout with no header: its address or its final tag names the
        // exact layout, and neither holds a version to move.
        if older.disc != newer.disc
            || older.has_tag0()
            || newer.has_tag0()
            || older.has_tag9() != newer.has_tag9()
            || older.has_packed_epoch() != newer.has_packed_epoch()
            || older.has_epoch8() != newer.has_epoch8()
            || older.has_epoch16() != newer.has_epoch16()
        {
            plan.policy = MigrationPolicy::Incompatible;
            return plan;
        }

        // Field-level analysis
        let report = compare_fields::<32>(older, newer);

        if !report.is_append_safe {
            plan.policy = MigrationPolicy::RequiresMigration;
        } else {
            plan.policy = MigrationPolicy::AppendOnly;
        }

        let header_len = if older.has_tag9() {
            9
        } else if older.has_packed_epoch() {
            10
        } else if older.has_epoch8() {
            11
        } else if older.has_epoch16() {
            12
        } else {
            HEADER_LEN as u16
        };
        // Step 1: Copy the compatible prefix (all Identical fields)
        let mut compatible_end: u16 = header_len;
        let mut i = 0;
        while i < report.count {
            if matches!(report.entries[i].status, FieldCompat::Identical) {
                // Find matching field in older to get offset+size
                let mut j = 0;
                while j < older.field_count {
                    if const_str_eq(older.fields[j].name, report.entries[i].name) {
                        let field_end = older.fields[j].offset + older.fields[j].size;
                        if field_end > compatible_end {
                            compatible_end = field_end;
                        }
                        break;
                    }
                    j += 1;
                }
            }
            i += 1;
        }

        if compatible_end > header_len && plan.step_count < N {
            let copy_size = compatible_end - header_len;
            plan.steps[plan.step_count] = MigrationStep {
                action: MigrationAction::CopyPrefix,
                field: "",
                offset: header_len,
                size: copy_size,
            };
            plan.copy_bytes = copy_size as usize;
            plan.step_count += 1;
        }

        // Step 2: Realloc if size changed
        if newer.total_size != older.total_size && plan.step_count < N {
            plan.steps[plan.step_count] = MigrationStep {
                action: MigrationAction::Realloc,
                field: "",
                offset: 0,
                size: newer.total_size as u16,
            };
            plan.step_count += 1;
        }

        // Step 3: Zero-init added fields
        i = 0;
        while i < report.count {
            if matches!(report.entries[i].status, FieldCompat::Added) && plan.step_count < N {
                // Find in newer manifest
                let mut j = 0;
                while j < newer.field_count {
                    if const_str_eq(newer.fields[j].name, report.entries[i].name) {
                        plan.steps[plan.step_count] = MigrationStep {
                            action: MigrationAction::ZeroInit,
                            field: report.entries[i].name,
                            offset: newer.fields[j].offset,
                            size: newer.fields[j].size,
                        };
                        plan.zero_bytes += newer.fields[j].size as usize;
                        plan.step_count += 1;
                        break;
                    }
                    j += 1;
                }
            }
            i += 1;
        }

        // Step 4: Update header
        if plan.step_count < N {
            plan.steps[plan.step_count] = MigrationStep {
                action: MigrationAction::UpdateHeader,
                field: "",
                offset: 0,
                size: header_len,
            };
            plan.step_count += 1;
        }

        plan
    }

    /// Number of steps in the plan.
    #[inline(always)]
    pub fn len(&self) -> usize {
        self.step_count
    }

    /// Whether the plan has no steps.
    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.step_count == 0
    }

    /// Whether this plan requires data movement (non-trivial migration).
    #[inline(always)]
    pub fn requires_data_copy(&self) -> bool {
        self.policy == MigrationPolicy::RequiresMigration
    }

    /// Get step by index.
    #[inline(always)]
    pub fn step(&self, i: usize) -> Option<&MigrationStep<'a>> {
        if i < self.step_count {
            Some(&self.steps[i])
        } else {
            None
        }
    }

    /// Iterator-style: iterate steps with index.
    #[inline]
    pub fn for_each_step<F: FnMut(usize, &MigrationStep<'a>)>(&self, mut f: F) {
        let mut i = 0;
        while i < self.step_count {
            f(i, &self.steps[i]);
            i += 1;
        }
    }
}

// -- Segment-Role-Aware Migration Advice --

/// Segment role classification for migration (mirrors hopper-core SegmentRole).
///
/// This is a schema-level copy so hopper-schema can reason about roles without
/// depending on internal details of hopper-core's segment module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum SegmentRoleHint {
    Core = 0,
    Extension = 1,
    Journal = 2,
    Index = 3,
    Cache = 4,
    Audit = 5,
    Shard = 6,
    Unclassified = 7,
}

impl SegmentRoleHint {
    /// Decode role from the upper 4 bits of a segment flags field.
    #[inline(always)]
    pub fn from_flags(flags: u16) -> Self {
        match (flags >> 12) & 0x0F {
            0 => Self::Core,
            1 => Self::Extension,
            2 => Self::Journal,
            3 => Self::Index,
            4 => Self::Cache,
            5 => Self::Audit,
            6 => Self::Shard,
            _ => Self::Unclassified,
        }
    }

    /// Human-readable name.
    #[inline(always)]
    pub fn name(self) -> &'static str {
        match self {
            Self::Core => "Core",
            Self::Extension => "Extension",
            Self::Journal => "Journal",
            Self::Index => "Index",
            Self::Cache => "Cache",
            Self::Audit => "Audit",
            Self::Shard => "Shard",
            Self::Unclassified => "Unclassified",
        }
    }

    /// Whether data in this segment must survive migration unchanged.
    #[inline(always)]
    pub fn must_preserve(self) -> bool {
        matches!(
            self,
            Self::Core | Self::Extension | Self::Audit | Self::Shard
        )
    }

    /// Whether the segment can be zeroed and rebuilt from other on-chain state.
    #[inline(always)]
    pub fn is_rebuildable(self) -> bool {
        matches!(self, Self::Index | Self::Cache)
    }

    /// Whether the segment can be cleared during migration.
    #[inline(always)]
    pub fn is_clearable(self) -> bool {
        matches!(self, Self::Journal | Self::Index | Self::Cache)
    }

    /// Whether the segment is append-only (no in-place mutations).
    #[inline(always)]
    pub fn is_append_only(self) -> bool {
        matches!(self, Self::Journal | Self::Audit)
    }

    /// Whether the segment is immutable after initialization (Audit logs).
    #[inline(always)]
    pub fn is_immutable(self) -> bool {
        matches!(self, Self::Audit)
    }

    /// Whether this segment's data must be copied during migration.
    ///
    /// Core and Audit segments contain irreplaceable state that cannot
    /// be rebuilt or cleared. Their bytes must survive migration intact.
    #[inline(always)]
    pub fn requires_migration_copy(self) -> bool {
        matches!(self, Self::Core | Self::Audit)
    }

    /// Whether this segment can be safely dropped (zeroed) without data loss.
    ///
    /// Cache segments hold derived/computed values that can be rebuilt
    /// from other on-chain state. Dropping them is always safe.
    #[inline(always)]
    pub fn is_safe_to_drop(self) -> bool {
        matches!(self, Self::Cache)
    }
}

/// Migration advice for a single segment.
#[derive(Clone, Copy)]
pub struct SegmentAdvice {
    /// Segment ID bytes.
    pub id: [u8; 4],
    /// Byte size.
    pub size: u32,
    /// Decoded role.
    pub role: SegmentRoleHint,
    /// Must be preserved across migration (data cannot be lost).
    pub must_preserve: bool,
    /// Can be cleared and rebuilt from other data.
    pub clearable: bool,
    /// Can be rebuilt from on-chain state (index, cache).
    pub rebuildable: bool,
    /// Append-only: only new entries allowed, no mutations.
    pub append_only: bool,
    /// Immutable after init (Audit segments).
    pub immutable: bool,
}

/// Segment-level migration report for a segmented account.
///
/// Analyzes each segment's role and produces per-segment migration advice.
/// This lets the migration planner tell you which segments are safe to clear,
/// which must be preserved, and which can be rebuilt from other data.
pub struct SegmentMigrationReport<const N: usize> {
    pub advice: [SegmentAdvice; N],
    pub count: usize,
    /// Total bytes in segments that must be preserved.
    pub preserve_bytes: u32,
    /// Total bytes in segments that can be cleared.
    pub clearable_bytes: u32,
    /// Total bytes in segments that can be rebuilt.
    pub rebuildable_bytes: u32,
}

impl<const N: usize> SegmentMigrationReport<N> {
    /// Analyze decoded segments and produce migration advice per segment.
    pub fn analyze(segments: &[DecodedSegment], count: usize) -> Self {
        let mut report = Self {
            advice: [SegmentAdvice {
                id: [0; 4],
                size: 0,
                role: SegmentRoleHint::Unclassified,
                must_preserve: false,
                clearable: false,
                rebuildable: false,
                append_only: false,
                immutable: false,
            }; N],
            count: 0,
            preserve_bytes: 0,
            clearable_bytes: 0,
            rebuildable_bytes: 0,
        };

        let mut i = 0;
        while i < count && i < N {
            let seg = &segments[i];
            let role = SegmentRoleHint::from_flags(seg.flags);

            report.advice[i] = SegmentAdvice {
                id: seg.id,
                size: seg.size,
                role,
                must_preserve: role.must_preserve(),
                clearable: role.is_clearable(),
                rebuildable: role.is_rebuildable(),
                append_only: role.is_append_only(),
                immutable: role.is_immutable(),
            };

            if role.must_preserve() {
                report.preserve_bytes += seg.size;
            }
            if role.is_clearable() {
                report.clearable_bytes += seg.size;
            }
            if role.is_rebuildable() {
                report.rebuildable_bytes += seg.size;
            }

            report.count += 1;
            i += 1;
        }

        report
    }

    /// Number of segments that must be preserved during migration.
    pub fn must_preserve_count(&self) -> usize {
        let mut n = 0;
        let mut i = 0;
        while i < self.count {
            if self.advice[i].must_preserve {
                n += 1;
            }
            i += 1;
        }
        n
    }

    /// Number of segments that can be safely cleared during migration.
    pub fn clearable_count(&self) -> usize {
        let mut n = 0;
        let mut i = 0;
        while i < self.count {
            if self.advice[i].clearable {
                n += 1;
            }
            i += 1;
        }
        n
    }
}

impl<const N: usize> fmt::Display for SegmentMigrationReport<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "Segment Migration Advice ({} segments):", self.count)?;
        let mut i = 0;
        while i < self.count {
            let a = &self.advice[i];
            write!(f, "  [{}] {} ({} bytes):", i, a.role.name(), a.size)?;
            if a.must_preserve {
                write!(f, " MUST-PRESERVE")?;
            }
            if a.clearable {
                write!(f, " clearable")?;
            }
            if a.rebuildable {
                write!(f, " rebuildable")?;
            }
            if a.append_only {
                write!(f, " append-only")?;
            }
            if a.immutable {
                write!(f, " immutable")?;
            }
            writeln!(f)?;
            i += 1;
        }
        writeln!(
            f,
            "  preserve={} bytes, clearable={} bytes, rebuildable={} bytes",
            self.preserve_bytes, self.clearable_bytes, self.rebuildable_bytes
        )?;
        Ok(())
    }
}

// -- Inspection Surfaces --
//
// `core::fmt::Display` implementations for decoded types.
// These provide human-readable output for CLI tooling, indexers,
// and debugging without requiring `std`.

impl fmt::Display for DecodedHeader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Header {{ disc: {}, ver: {}, flags: 0x{:04x}, layout_id: ",
            self.disc, self.version, self.flags,
        )?;
        write_hex(f, &self.layout_id)?;
        write!(f, ", schema_epoch: {} }}", self.schema_epoch)
    }
}

impl fmt::Debug for DecodedHeader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "DecodedHeader {{ disc: {}, version: {}, flags: 0x{:04x}, layout_id: ",
            self.disc, self.version, self.flags,
        )?;
        write_hex(f, &self.layout_id)?;
        write!(f, ", schema_epoch: {} }}", self.schema_epoch)
    }
}

impl fmt::Display for DecodedSegment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Segment {{ id: ")?;
        write_hex(f, &self.id)?;
        write!(
            f,
            ", offset: {}, size: {}, flags: 0x{:04x}, ver: {} }}",
            self.offset, self.size, self.flags, self.version,
        )
    }
}

impl fmt::Debug for DecodedSegment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DecodedSegment {{ id: ")?;
        write_hex(f, &self.id)?;
        write!(
            f,
            ", offset: {}, size: {}, flags: 0x{:04x}, version: {} }}",
            self.offset, self.size, self.flags, self.version,
        )
    }
}

impl fmt::Display for FieldCompat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FieldCompat::Identical => write!(f, "identical"),
            FieldCompat::Changed => write!(f, "changed"),
            FieldCompat::Added => write!(f, "added"),
            FieldCompat::Removed => write!(f, "removed"),
        }
    }
}

impl fmt::Display for MigrationPolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MigrationPolicy::NoOp => write!(f, "no-op"),
            MigrationPolicy::AppendOnly => write!(f, "append-only"),
            MigrationPolicy::RequiresMigration => write!(f, "requires-migration"),
            MigrationPolicy::Incompatible => write!(f, "incompatible"),
        }
    }
}

impl fmt::Display for MigrationAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MigrationAction::CopyPrefix => write!(f, "copy-prefix"),
            MigrationAction::ZeroInit => write!(f, "zero-init"),
            MigrationAction::UpdateHeader => write!(f, "update-header"),
            MigrationAction::Realloc => write!(f, "realloc"),
        }
    }
}

impl<'a> fmt::Display for MigrationStep<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} @ offset={}, size={}",
            self.action, self.offset, self.size
        )?;
        if !self.field.is_empty() {
            write!(f, " (field: {})", self.field)?;
        }
        Ok(())
    }
}

impl<'a, const N: usize> fmt::Display for MigrationPlan<'a, N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "MigrationPlan ({}):", self.policy)?;
        writeln!(
            f,
            "  old_size={}, new_size={}",
            self.old_size, self.new_size
        )?;
        writeln!(
            f,
            "  copy={} bytes, zero={} bytes",
            self.copy_bytes, self.zero_bytes
        )?;
        let mut i = 0;
        while i < self.step_count {
            writeln!(f, "  step {}: {}", i, self.steps[i])?;
            i += 1;
        }
        Ok(())
    }
}

impl fmt::Display for LayoutManifest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "{} v{} (disc={}, size={})",
            self.name, self.version, self.disc, self.total_size
        )?;
        write!(f, "  layout_id: ")?;
        write_hex(f, &self.layout_id)?;
        writeln!(f)?;
        let mut i = 0;
        while i < self.field_count {
            let field = &self.fields[i];
            writeln!(
                f,
                "  [{:>3}..{:>3}] {} : {} ({} bytes)",
                field.offset,
                field.offset + field.size,
                field.name,
                field.canonical_type,
                field.size,
            )?;
            i += 1;
        }
        Ok(())
    }
}

/// Decode an account header and format it for display.
///
/// Returns `None` if data is too short.
pub fn format_header(data: &[u8]) -> Option<DecodedHeader> {
    decode_header(data)
}

/// Decode segments and return a displayable segment map string.
///
/// Returns `None` if data doesn't contain a valid segment registry.
pub fn format_segment_map<const N: usize>(data: &[u8]) -> Option<SegmentMap<N>> {
    let (count, segments) = decode_segments::<N>(data)?;
    Some(SegmentMap { count, segments })
}

/// A decoded segment map for display.
pub struct SegmentMap<const N: usize> {
    pub count: usize,
    pub segments: [DecodedSegment; N],
}

impl<const N: usize> fmt::Display for SegmentMap<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "Segment Map ({} segments):", self.count)?;
        let reg_end = HEADER_LEN + 4 + self.count * 16;
        writeln!(f, "  [  0..{:>3}] Header", HEADER_LEN)?;
        writeln!(f, "  [{:>3}..{:>3}] Registry", HEADER_LEN, reg_end)?;
        let mut i = 0;
        while i < self.count {
            let seg = &self.segments[i];
            let end = seg.offset + seg.size;
            write!(f, "  [{:>3}..{:>3}] Segment {} (id=", seg.offset, end, i)?;
            write_hex(f, &seg.id)?;
            writeln!(f, ", {} bytes, v{})", seg.size, seg.version)?;
            i += 1;
        }
        Ok(())
    }
}

/// Write bytes as hex to a formatter (no_std compatible).
fn write_hex(f: &mut fmt::Formatter<'_>, bytes: &[u8]) -> fmt::Result {
    for b in bytes {
        write!(f, "{:02x}", b)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Program Manifest -- full program schema for Manager / tooling
// ---------------------------------------------------------------------------

/// An account entry in an instruction's account list.
#[derive(Clone, Copy, Debug)]
pub struct AccountEntry {
    /// Account name.
    pub name: &'static str,
    /// Whether the account is writable.
    pub writable: bool,
    /// Whether the account is a signer.
    pub signer: bool,
    /// Optional layout reference name (for typed accounts).
    pub layout_ref: &'static str,
    /// PDA seed source expressions, in order. Empty for caller-provided
    /// accounts; non-empty marks a program-derived address that generated
    /// clients can resolve automatically via [`classify_seed`] rather than
    /// requiring the caller to pass it. See [`AccountEntry::PROVIDED`] for a
    /// zero-seed constructor.
    pub seeds: &'static [&'static str],
    /// The one address this account can have, when the program fixes it: a
    /// `Program<'info, P>` field is `P`'s address, and so is an account the
    /// context checks with `address = <a constant>`. A client fills it in
    /// and does not ask the caller for it. `None` for an account the caller
    /// names or the seeds give.
    ///
    /// The rows a program compiles carry `None`. The address goes in where
    /// the manifest is exported, the one place a constant of the program has
    /// a value, and the release binding does not commit to it.
    pub address: Option<[u8; 32]>,
    /// The variants of a `OneOf` field: the account types the slot may
    /// bind as, in the order the program tries them, each with whether an
    /// account passed as it signs. Empty for any other account.
    ///
    /// `signer` above is what the field declares on its own. A client asks
    /// its caller which variant it passes when that changes the
    /// instruction ([`AccountEntry::asked_variants`]). The release binding
    /// does not commit to the variants.
    pub variants: &'static [ChoiceVariant],
}

impl AccountEntry {
    /// The variants a caller has to choose between: [`Self::variants`]
    /// when the account does not sign on its own, one variant signs and
    /// another does not. Empty when the address alone says everything.
    pub const fn asked_variants(&self) -> &'static [ChoiceVariant] {
        ChoiceVariant::asked(self.signer, self.variants)
    }

    /// A caller-provided account (no PDA seeds). Spread it to keep existing
    /// literals concise: `AccountEntry { name, writable, signer, layout_ref,
    /// ..AccountEntry::PROVIDED }` is not possible for `&'static` consts, so
    /// this is mainly a documentation anchor and a default for builders.
    pub const PROVIDED: AccountEntry = AccountEntry {
        name: "",
        writable: false,
        signer: false,
        layout_ref: "",
        seeds: &[],
        address: None,
        variants: &[],
    };

    /// `true` when this account is a program-derived address (has seeds) and a
    /// generated client can resolve it instead of requiring the caller to pass
    /// it.
    #[inline]
    pub const fn is_pda(&self) -> bool {
        !self.seeds.is_empty()
    }
}

/// An argument descriptor for an instruction.
#[derive(Clone, Copy, Debug)]
pub struct ArgDescriptor {
    /// Argument name.
    pub name: &'static str,
    /// Canonical type name.
    pub canonical_type: &'static str,
    /// Maximum encoded byte size.
    ///
    /// Fixed-width arguments always consume exactly this many bytes. Bounded
    /// arguments publish their maximum so clients can validate input without
    /// having to resolve the Rust const expression in `canonical_type`. An
    /// [`ArgEncoding::Rest`] argument has no maximum and publishes 0.
    pub size: u16,
    /// Wire encoding shape. This disambiguates a zero-sized fixed value from a
    /// bounded/variable value and gives generators the resolved const-generic
    /// limits they need.
    pub encoding: ArgEncoding,
    /// What the argument's type says the value is. The spelling in
    /// `canonical_type` stops at a type alias, and this does not. Read it
    /// through [`value_type`](Self::value_type),
    /// [`optional_value_type`](Self::optional_value_type) and
    /// [`element_type`](Self::element_type).
    pub kind: ArgKind,
}

/// Instruction-argument wire encoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgEncoding {
    /// A value that consumes exactly [`ArgDescriptor::size`] bytes.
    Fixed,
    /// A `u16` element count followed by `len` encoded elements.
    BoundedVec {
        /// Maximum number of elements accepted on chain.
        max_len: u16,
        /// Maximum encoded size of one element.
        element_size: u16,
    },
    /// A `u16` byte count followed by bounded UTF-8 bytes.
    BoundedString {
        /// Maximum UTF-8 byte length accepted on chain.
        max_len: u16,
    },
    /// Every byte left in the instruction data, with no count before it: a
    /// handler's `&[u8]` argument. It is always the last argument, and
    /// [`ArgDescriptor::size`] is 0 because the transaction is its only
    /// bound.
    Rest,
}

impl ArgDescriptor {
    /// Exact size for fixed values, or `None` for a value whose length the
    /// caller chooses.
    #[inline]
    pub const fn fixed_size(&self) -> Option<u16> {
        match self.encoding {
            ArgEncoding::Fixed => Some(self.size),
            ArgEncoding::BoundedVec { .. }
            | ArgEncoding::BoundedString { .. }
            | ArgEncoding::Rest => None,
        }
    }

    /// The type of a fixed argument, as a client should read it.
    ///
    /// The scalar the type declares, by its [name](Scalar::name), when it
    /// declares one of the argument's size. Otherwise the handler's
    /// spelling. `type Nonce = u16` is spelled `Nonce` and reads `u16` here,
    /// and so does a `WireU16`.
    pub fn value_type(&self) -> &'static str {
        match (self.encoding, self.kind) {
            (ArgEncoding::Fixed, ArgKind::Scalar(scalar)) if scalar.size() == self.size => {
                scalar.name()
            }
            _ => self.canonical_type,
        }
    }

    /// The scalar a fixed argument is: the one its type declares, or the
    /// one the handler spells, when it has the argument's size.
    pub fn scalar(&self) -> Option<Scalar> {
        if self.encoding != ArgEncoding::Fixed {
            return None;
        }
        let scalar = match self.kind {
            ArgKind::Scalar(scalar) if scalar.size() == self.size => scalar,
            _ => Scalar::spelled(self.canonical_type)?,
        };
        (scalar.size() == self.size).then_some(scalar)
    }

    /// Write the type the argument resolves to, when its type declares
    /// one that agrees with its size: `u16`, `Option<u64>`,
    /// `BoundedVec<u16,4>`. This is the `resolved` key of a manifest row,
    /// in the words of its `type` key, and [`ArgKind::from_resolved`]
    /// reads it back. Returns whether anything was written.
    pub fn write_resolved(&self, f: &mut fmt::Formatter<'_>) -> Result<bool, fmt::Error> {
        match (self.encoding, self.kind) {
            (ArgEncoding::Fixed, ArgKind::Scalar(scalar)) if scalar.size() == self.size => {
                f.write_str(scalar.name())?;
            }
            (ArgEncoding::Fixed, ArgKind::Optional(scalar)) if scalar.size() + 1 == self.size => {
                write!(f, "Option<{}>", scalar.name())?;
            }
            (
                ArgEncoding::BoundedVec {
                    max_len,
                    element_size,
                },
                ArgKind::Scalar(scalar),
            ) if scalar.size() == element_size => {
                write!(f, "BoundedVec<{},{max_len}>", scalar.name())?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Whether the type declares what the argument resolves to
    /// ([`write_resolved`](Self::write_resolved) writes something).
    pub fn is_resolved(&self) -> bool {
        match (self.encoding, self.kind) {
            (ArgEncoding::Fixed, ArgKind::Scalar(scalar)) => scalar.size() == self.size,
            (ArgEncoding::Fixed, ArgKind::Optional(scalar)) => scalar.size() + 1 == self.size,
            (ArgEncoding::BoundedVec { element_size, .. }, ArgKind::Scalar(scalar)) => {
                scalar.size() == element_size
            }
            _ => false,
        }
    }

    /// Whether the spelling alone gives what the type declares: `u16` for
    /// a `u16`, `WireU64` for a `u64`, `Option<bool>`,
    /// `BoundedVec<Address,2>`. Such a row needs no `resolved` key, so a
    /// program that spells every argument out writes the manifest it wrote
    /// before the key existed, byte for byte.
    pub fn spelling_resolves(&self) -> bool {
        let spelled = ArgDescriptor {
            kind: ArgKind::Undeclared,
            ..*self
        };
        match (self.encoding, self.kind) {
            (ArgEncoding::Fixed, ArgKind::Scalar(scalar)) => {
                Scalar::spelled(self.canonical_type) == Some(scalar)
            }
            (ArgEncoding::Fixed, ArgKind::Optional(scalar)) => {
                spelled.optional_value_type().and_then(Scalar::spelled) == Some(scalar)
            }
            (ArgEncoding::BoundedVec { .. }, ArgKind::Scalar(scalar)) => {
                spelled.element_type().and_then(Scalar::spelled) == Some(scalar)
            }
            _ => false,
        }
    }

    /// The value type of an optional argument, when this is one: one byte
    /// that is 0 or 1, then the value's bytes.
    ///
    /// The scalar when the type declares it. A spelled `Option<T>` whose
    /// `T` declares nothing gives the spelling of `T`.
    pub fn optional_value_type(&self) -> Option<&'static str> {
        if self.encoding != ArgEncoding::Fixed {
            return None;
        }
        if let ArgKind::Optional(scalar) = self.kind {
            if scalar.size() + 1 == self.size {
                return Some(scalar.name());
            }
        }
        let canonical = self.canonical_type;
        let value = canonical
            .strip_prefix("Option<")
            .or_else(|| canonical.strip_prefix("core::option::Option<"))
            .or_else(|| canonical.strip_prefix("::core::option::Option<"))?
            .strip_suffix('>')?;
        // The tag byte and a value of at least one byte.
        (self.size >= 2).then_some(value)
    }

    /// The element type of a vector argument.
    ///
    /// The scalar when the element's type declares one of the element size.
    /// Otherwise the first type parameter the handler spelled, and `None`
    /// when the spelling has none, which is a vector behind an alias whose
    /// elements declare nothing.
    pub fn element_type(&self) -> Option<&'static str> {
        let ArgEncoding::BoundedVec { element_size, .. } = self.encoding else {
            return None;
        };
        if let ArgKind::Scalar(scalar) = self.kind {
            if scalar.size() == element_size {
                return Some(scalar.name());
            }
        }
        let canonical = self.canonical_type;
        let start = canonical.find('<')? + 1;
        // A borrowed slice has a lifetime before its element.
        let rest = canonical[start..].trim_start();
        let rest = if rest.starts_with('\'') {
            rest.split_once(',')?.1.trim_start()
        } else {
            rest
        };
        let mut depth = 0usize;
        for (index, byte) in rest.bytes().enumerate() {
            match byte {
                b'<' | b'[' | b'(' => depth += 1,
                b'>' | b']' | b')' => depth = depth.saturating_sub(1),
                b',' if depth == 0 => return Some(rest[..index].trim()),
                _ => {}
            }
        }
        None
    }
}

/// A value of one fixed size that every generated client has a type for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scalar {
    /// One byte.
    U8,
    /// One byte, two's complement.
    I8,
    /// Two bytes, little-endian.
    U16,
    /// Two bytes, little-endian, two's complement.
    I16,
    /// Four bytes, little-endian.
    U32,
    /// Four bytes, little-endian, two's complement.
    I32,
    /// Eight bytes, little-endian.
    U64,
    /// Eight bytes, little-endian, two's complement.
    I64,
    /// Sixteen bytes, little-endian.
    U128,
    /// Sixteen bytes, little-endian, two's complement.
    I128,
    /// One byte that is 0 or 1.
    Bool,
    /// The 32 bytes of an address.
    Address,
}

impl Scalar {
    /// Every scalar.
    pub const ALL: [Scalar; 12] = [
        Scalar::U8,
        Scalar::I8,
        Scalar::U16,
        Scalar::I16,
        Scalar::U32,
        Scalar::I32,
        Scalar::U64,
        Scalar::I64,
        Scalar::U128,
        Scalar::I128,
        Scalar::Bool,
        Scalar::Address,
    ];

    /// The name a manifest gives it, which is how a handler spells it: the
    /// Rust integer, `bool` or `Address`.
    pub const fn name(self) -> &'static str {
        match self {
            Scalar::U8 => "u8",
            Scalar::I8 => "i8",
            Scalar::U16 => "u16",
            Scalar::I16 => "i16",
            Scalar::U32 => "u32",
            Scalar::I32 => "i32",
            Scalar::U64 => "u64",
            Scalar::I64 => "i64",
            Scalar::U128 => "u128",
            Scalar::I128 => "i128",
            Scalar::Bool => "bool",
            Scalar::Address => "Address",
        }
    }

    /// Its bytes on the wire.
    pub const fn size(self) -> u16 {
        match self {
            Scalar::U8 | Scalar::I8 | Scalar::Bool => 1,
            Scalar::U16 | Scalar::I16 => 2,
            Scalar::U32 | Scalar::I32 => 4,
            Scalar::U64 | Scalar::I64 => 8,
            Scalar::U128 | Scalar::I128 => 16,
            Scalar::Address => 32,
        }
    }

    /// The scalar a manifest names.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|scalar| scalar.name() == name)
    }

    /// The scalar a handler's spelling names: a [name](Self::name), the
    /// wire form of one (`WireU64`, `WireBool`), or `Pubkey`.
    pub fn spelled(spelling: &str) -> Option<Self> {
        Some(match spelling {
            "WireU16" => Scalar::U16,
            "WireI16" => Scalar::I16,
            "WireU32" => Scalar::U32,
            "WireI32" => Scalar::I32,
            "WireU64" => Scalar::U64,
            "WireI64" => Scalar::I64,
            "WireU128" => Scalar::U128,
            "WireI128" => Scalar::I128,
            "WireBool" => Scalar::Bool,
            "Pubkey" => Scalar::Address,
            name => return Self::from_name(name),
        })
    }

    /// Whether this is an integer, and not a boolean or an address.
    pub const fn is_integer(self) -> bool {
        !matches!(self, Scalar::Bool | Scalar::Address)
    }

    /// Whether this is an integer with a sign.
    pub const fn is_signed(self) -> bool {
        matches!(
            self,
            Scalar::I8 | Scalar::I16 | Scalar::I32 | Scalar::I64 | Scalar::I128
        )
    }

    /// The scalar behind the wire shape of a `Pod` type or of a type with a
    /// tail encoding. A shape that is not one of these scalars, an array or
    /// a struct say, is `None`.
    pub const fn of_shape(shape: &hopper_runtime::__hopper_native::pod::WireShape) -> Option<Self> {
        let hopper_runtime::__hopper_native::pod::WireShape::Atom(atom) = *shape else {
            return None;
        };
        let mut index = 0;
        while index < Self::ALL.len() {
            let scalar = Self::ALL[index];
            // The shape's names are the scalar's, but for these two.
            let named = match scalar {
                Scalar::Bool => "wireBool",
                Scalar::Address => "address",
                other => other.name(),
            };
            if const_str_eq(atom, named) {
                return Some(scalar);
            }
            index += 1;
        }
        None
    }
}

/// What the type of an instruction argument declares its value to be.
///
/// [`ArgDescriptor::canonical_type`] is the handler's spelling, and a type
/// alias hides what is behind it: `type Nonce = u16` is spelled `Nonce`.
/// The kind comes from the type, through the decoder that reads it, so it
/// is the same behind an alias, a wire integer or a typed address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgKind {
    /// The type declares its encoding and nothing more. A client reads the
    /// spelling. A manifest written before the kind existed reads as this.
    Undeclared,
    /// A fixed argument that is this scalar, or a vector whose elements are.
    Scalar(Scalar),
    /// One byte that is 0 or 1, then the scalar's bytes.
    Optional(Scalar),
}

impl ArgKind {
    /// Read the `resolved` key of a manifest's argument row: a scalar's
    /// name, `Option<scalar>`, or `BoundedVec<scalar,N>` for a vector of
    /// them. `None` is a text that is none of these.
    pub fn from_resolved(resolved: &str) -> Option<ArgKind> {
        let resolved = resolved.trim();
        if let Some(value) = resolved
            .strip_prefix("Option<")
            .and_then(|rest| rest.strip_suffix('>'))
        {
            return Scalar::from_name(value.trim()).map(ArgKind::Optional);
        }
        if let Some(rest) = resolved.strip_prefix("BoundedVec<") {
            let element = rest.split_once(',')?.0;
            return Scalar::from_name(element.trim()).map(ArgKind::Scalar);
        }
        Scalar::from_name(resolved).map(ArgKind::Scalar)
    }

    /// The kind of an optional value whose own kind is `value`.
    pub const fn optional(value: ArgKind) -> ArgKind {
        match value {
            ArgKind::Scalar(scalar) => ArgKind::Optional(scalar),
            ArgKind::Undeclared | ArgKind::Optional(_) => ArgKind::Undeclared,
        }
    }

    /// The kind a wire shape declares: for a vector, the shape of one
    /// element.
    pub const fn of_shape(shape: &hopper_runtime::__hopper_native::pod::WireShape) -> ArgKind {
        match Scalar::of_shape(shape) {
            Some(scalar) => ArgKind::Scalar(scalar),
            None => ArgKind::Undeclared,
        }
    }
}

/// One account of an account group, as a caller passes it.
pub use hopper_runtime::group::GroupAccount as GroupAccountDescriptor;

/// A run of account groups an instruction takes after its declared
/// accounts: the context field typed `[G; N]`, `Rest<G, MAX>` or
/// `InTurn<'info, G, MAX>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccountGroupDescriptor {
    /// The context field that takes the groups.
    pub name: &'static str,
    /// The group's type name. Empty when its keys do not say.
    pub group: &'static str,
    /// The accounts of one group, in the order they are passed. Empty when
    /// the group's keys do not say, and a client then passes them one by
    /// one as remaining accounts.
    pub accounts: &'static [GroupAccountDescriptor],
    /// The fewest groups an instruction passes.
    pub min: u16,
    /// The most. Equal to `min` for an array.
    pub max: u16,
}

impl AccountGroupDescriptor {
    /// The address a client writes for `account`, one of this group's
    /// accounts, without asking for it: the one its row fixes. It is the
    /// same account in every group passed, so the group's keys leave it
    /// out.
    ///
    /// Two kinds of account are asked for all the same. A choice the
    /// caller names a variant for, since the variant is the caller's to
    /// say. And every account of a group whose rows all carry an address:
    /// its keys would hold nothing, and a caller hands over something for
    /// each group it passes.
    pub fn fixed_address(&self, account: &GroupAccountDescriptor) -> Option<[u8; 32]> {
        let fixed = |account: &GroupAccountDescriptor| {
            account.address.is_some() && clientgen::group_asked_variants(self, account).is_empty()
        };
        if !fixed(account) || self.accounts.iter().all(fixed) {
            return None;
        }
        account.address
    }

    /// How many accounts of one group a caller passes: the ones the group
    /// does not fix the address of.
    pub fn asked_len(&self) -> usize {
        self.accounts
            .iter()
            .filter(|account| self.fixed_address(account).is_none())
            .count()
    }
}

/// Contract for the variadic account suffix consumed by an instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemainingAccountsDescriptor {
    /// Maximum number of suffix accounts accepted by the handler, the
    /// accounts of its groups at their fullest included.
    pub max: u16,
    /// The account groups at the front of the suffix, in the order they
    /// are passed. Empty when every suffix account is the caller's to
    /// describe.
    pub groups: &'static [AccountGroupDescriptor],
}

impl RemainingAccountsDescriptor {
    /// The most suffix accounts the groups take between them.
    pub const fn group_room(&self) -> u16 {
        let mut room = 0u16;
        let mut i = 0;
        while i < self.groups.len() {
            let group = &self.groups[i];
            // A manifest read from a file can say anything, so the sum
            // stops at the top and does not wrap.
            let width = if group.accounts.len() > u16::MAX as usize {
                u16::MAX
            } else {
                group.accounts.len() as u16
            };
            room = room.saturating_add(group.max.saturating_mul(width));
            i += 1;
        }
        room
    }

    /// Whether every group says what its accounts are, so a client can ask
    /// for them by name.
    pub const fn groups_are_typed(&self) -> bool {
        let mut i = 0;
        while i < self.groups.len() {
            if self.groups[i].accounts.is_empty() {
                return false;
            }
            i += 1;
        }
        !self.groups.is_empty()
    }
}

/// How an instruction account is resolved before invocation.
///
/// The descriptor is intentionally small and string-backed so manifests can
/// carry resolver plans without depending on a proc-macro registry or an
/// allocator. Tooling can project this into richer client builders, while
/// no-std programs can keep it as static metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountResolverKind {
    /// Caller must provide the account address directly.
    Provided,
    /// Account is derived from PDA seeds.
    Pda,
    /// Account is pinned to a known constant address.
    Constant,
    /// Account may be omitted by callers that do not need the path.
    Optional,
    /// Account is a program id entry.
    Program,
    /// Account is a sysvar entry.
    Sysvar,
}

impl AccountResolverKind {
    /// Stable manifest spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Provided => "provided",
            Self::Pda => "pda",
            Self::Constant => "constant",
            Self::Optional => "optional",
            Self::Program => "program",
            Self::Sysvar => "sysvar",
        }
    }
}

impl fmt::Display for AccountResolverKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Static resolver metadata for one instruction account.
#[derive(Clone, Copy, Debug)]
pub struct AccountResolverDescriptor {
    /// Account field name.
    pub account: &'static str,
    /// Resolver strategy.
    pub kind: AccountResolverKind,
    /// PDA seed expressions or stable seed labels.
    pub seeds: &'static [&'static str],
    /// Expected address, when known.
    pub expected_address: &'static str,
    /// Expected owner, when known.
    pub expected_owner: &'static str,
    /// Payer account used by init/realloc flows, when applicable.
    pub payer: &'static str,
    /// Layout reference for typed account resolvers.
    pub layout_ref: &'static str,
    /// Whether the account is optional.
    pub optional: bool,
}

/// A single PDA seed, classified from its stringified source expression so a
/// client generator can resolve it without a proc-macro registry.
///
/// Seeds are stored in the manifest as the source spelling the program author
/// wrote (`b"vault"`, `authority.as_ref()`, `nonce.to_le_bytes()`), because the
/// concrete bytes are not known until runtime. [`classify_seed`] projects each
/// into one of these structured parts, which generators turn into the host
/// language's PDA-derivation call.
///
/// All variants borrow from the source string, so this stays `no_std` and
/// allocation-free.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeedPart<'a> {
    /// A byte-string literal (`b"vault"` / `"vault"`). Carries the inner text;
    /// generators encode it as UTF-8 bytes.
    Literal(&'a str),
    /// Bytes written in hexadecimal (`0x626561636f6e`). No program source
    /// spells a seed this way. A tool that has read a constant's value
    /// writes it so, and a generator derives from it. Carries the digits,
    /// two for each byte; [`seed_hex_bytes`] reads them.
    Bytes(&'a str),
    /// A reference to one of the instruction's accounts
    /// (`authority`, `authority.key()`, `authority.as_ref()`). Carries the
    /// account name; generators use that account's address bytes.
    Account(&'a str),
    /// A reference to one of the instruction's arguments encoded as bytes
    /// (`nonce.to_le_bytes()`, `&nonce.to_be_bytes()`). Carries the argument
    /// name. The seed text says which end comes first, and
    /// [`seed_is_big_endian`] reads it.
    Arg(&'a str),
    /// An expression the classifier could not resolve. Carried verbatim so a
    /// generator can surface it (e.g. emit a `TODO`) rather than silently
    /// dropping a seed and deriving the wrong address.
    Unknown(&'a str),
}

/// Whether `s` is a plain Rust identifier (`[A-Za-z_][A-Za-z0-9_]*`).
fn is_seed_ident(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Rust constants conventionally use `SCREAMING_SNAKE_CASE`. A bare constant
/// cannot be resolved from manifest text alone and must never be mistaken for
/// an instruction account with the same spelling.
fn is_seed_const_ident(s: &str) -> bool {
    let mut has_upper = false;
    for c in s.chars() {
        if c.is_ascii_lowercase() {
            return false;
        }
        has_upper |= c.is_ascii_uppercase();
    }
    has_upper
}

/// The seed of the event authority as text. It is ASCII.
const EVENT_AUTHORITY_SEED_TEXT: &str =
    match core::str::from_utf8(hopper_runtime::cpi_event::EVENT_AUTHORITY_SEED) {
        Ok(text) => text,
        Err(_) => panic!("the event authority seed is text"),
    };

/// Whether `seed` is the path an `event_cpi` context writes for its event
/// authority: `::hopper::__runtime::cpi_event::EVENT_AUTHORITY_SEED`, with
/// whatever spaces the row was printed with.
fn is_event_authority_seed(seed: &str) -> bool {
    seed.bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .eq("::hopper::__runtime::cpi_event::EVENT_AUTHORITY_SEED".bytes())
}

/// Whether an `address = ..` expression, as a context row holds it, is the
/// program the instruction is for: `*ctx.program_id()`. An `event_cpi`
/// context pins its `event_program` account that way. The account is then
/// at the program id a caller already has, so no client asks for it.
pub fn is_executing_program(expected_address: &str) -> bool {
    let spelled = |text: &str| {
        expected_address
            .bytes()
            .filter(|byte| !byte.is_ascii_whitespace())
            .eq(text.bytes())
    };
    spelled("*ctx.program_id()") || spelled("ctx.program_id()")
}

/// Classify a single stringified seed expression into a [`SeedPart`].
///
/// Recognizes the seed spellings Hopper and Anchor programs use in practice:
///
/// - `b"vault"` / `"vault"` -> [`SeedPart::Literal`]
/// - `0x7661756c74`, one to thirty-two bytes -> [`SeedPart::Bytes`]
/// - `authority`, `authority.key()`, `authority.as_ref()`,
///   `authority.key().as_ref()` -> [`SeedPart::Account`]
/// - `nonce.to_le_bytes()`, `nonce.to_be_bytes()` (optionally `.as_ref()`,
///   optionally borrowed: `&nonce.to_le_bytes()`) -> [`SeedPart::Arg`]
///
/// Anything else becomes [`SeedPart::Unknown`] so generators fail loud. That
/// includes the bytes of a constant integer (`SERIES.to_be_bytes()`): its
/// value is not in the text, and no argument is spelled like a constant.
pub fn classify_seed(seed: &str) -> SeedPart<'_> {
    let s = seed.trim();

    // The seed of the event authority, which every `event_cpi` context
    // adds. The row spells it as the runtime's constant, and that
    // constant is the same for every program, so its bytes are known.
    if is_event_authority_seed(s) {
        return SeedPart::Literal(EVENT_AUTHORITY_SEED_TEXT);
    }

    // Byte-string / string literal: take the inner text.
    if let Some(inner) = s.strip_prefix("b\"").and_then(|r| r.strip_suffix('"')) {
        return SeedPart::Literal(inner);
    }
    if let Some(inner) = s.strip_prefix('"').and_then(|r| r.strip_suffix('"')) {
        return SeedPart::Literal(inner);
    }

    // Bytes already read out of the program. A seed is at most 32 bytes.
    if let Some(digits) = s.strip_prefix("0x") {
        let whole = !digits.is_empty()
            && digits.len() % 2 == 0
            && digits.len() <= 64
            && digits.bytes().all(|b| b.is_ascii_hexdigit());
        return if whole {
            SeedPart::Bytes(digits)
        } else {
            SeedPart::Unknown(s)
        };
    }

    // Strip a trailing byte-view wrapper.
    let mut base = s;
    if let Some(stripped) = base.strip_suffix(".as_ref()") {
        base = stripped.trim();
    } else if let Some(stripped) = base.strip_suffix(".as_bytes()") {
        base = stripped.trim();
    } else if let Some(stripped) = base.strip_suffix(".address().as_array()") {
        base = stripped.trim();
    }

    // An argument encoded as little/big-endian bytes. A context usually
    // borrows the array the call makes: `&round.to_le_bytes()`.
    if let Some(arg) = base
        .strip_suffix(".to_le_bytes()")
        .or_else(|| base.strip_suffix(".to_be_bytes()"))
    {
        let arg = arg.trim();
        let arg = arg.strip_prefix('&').map_or(arg, str::trim);
        return if is_seed_ident(arg) && !is_seed_const_ident(arg) {
            SeedPart::Arg(arg)
        } else {
            SeedPart::Unknown(s)
        };
    }

    // An account address accessor (`.key()` / `.pubkey()`).
    if let Some(stripped) = base.strip_suffix(".key()") {
        base = stripped.trim();
    } else if let Some(stripped) = base.strip_suffix(".pubkey()") {
        base = stripped.trim();
    } else if let Some(stripped) = base.strip_suffix(".address()") {
        base = stripped.trim();
    }

    if is_seed_ident(base) && !is_seed_const_ident(base) {
        SeedPart::Account(base)
    } else {
        SeedPart::Unknown(s)
    }
}

/// Whether a seed [`classify_seed`] reads as [`SeedPart::Arg`] is the
/// argument's big-endian bytes. Little-endian otherwise.
pub fn seed_is_big_endian(seed: &str) -> bool {
    let s = seed.trim();
    s.strip_suffix(".as_ref()")
        .map_or(s, str::trim)
        .ends_with(".to_be_bytes()")
}

/// The bytes a [`SeedPart::Bytes`] carries.
///
/// [`classify_seed`] only returns digits that are hexadecimal and even in
/// number. Any other character reads as zero and a last odd digit is left
/// out.
pub fn seed_hex_bytes(digits: &str) -> impl Iterator<Item = u8> + '_ {
    fn nibble(digit: u8) -> u8 {
        match digit {
            b'0'..=b'9' => digit - b'0',
            b'a'..=b'f' => digit - b'a' + 10,
            b'A'..=b'F' => digit - b'A' + 10,
            _ => 0,
        }
    }
    digits
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| (nibble(pair[0]) << 4) | nibble(pair[1]))
}

/// Semantic effect an instruction has on accounts or emitted artifacts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstructionEffectKind {
    /// Reads an account without mutation.
    Reads,
    /// Mutates account data or lamports in place.
    Writes,
    /// Creates a fresh account.
    CreatesAccount,
    /// Reallocates account data.
    ReallocatesAccount,
    /// Closes an account.
    ClosesAccount,
    /// Requires a signer for authorization.
    RequiresSigner,
    /// Emits a receipt or event that clients should expect.
    EmitsReceipt,
    /// Performs a cross-program invocation.
    InvokesCpi,
}

impl InstructionEffectKind {
    /// Stable manifest spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Reads => "reads",
            Self::Writes => "writes",
            Self::CreatesAccount => "creates_account",
            Self::ReallocatesAccount => "reallocates_account",
            Self::ClosesAccount => "closes_account",
            Self::RequiresSigner => "requires_signer",
            Self::EmitsReceipt => "emits_receipt",
            Self::InvokesCpi => "invokes_cpi",
        }
    }
}

impl fmt::Display for InstructionEffectKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Static effect metadata for one instruction target.
#[derive(Clone, Copy, Debug)]
pub struct InstructionEffectDescriptor {
    /// Effect kind.
    pub kind: InstructionEffectKind,
    /// Account, receipt, or CPI target this effect describes.
    pub target: &'static str,
    /// Layout reference for typed effects, if any.
    pub layout_ref: &'static str,
    /// Policy pack or lifecycle reason that explains the effect.
    pub reason: &'static str,
}

impl crate::accounts::ContextAccountDescriptor {
    /// Derive the default resolver kind from context account metadata.
    pub const fn resolver_kind(&self) -> AccountResolverKind {
        if !self.expected_address.is_empty() {
            AccountResolverKind::Constant
        } else if !self.seeds.is_empty() {
            AccountResolverKind::Pda
        } else if self.optional {
            AccountResolverKind::Optional
        } else if self.kind.len() >= 6
            && self.kind.as_bytes()[0] == b'S'
            && self.kind.as_bytes()[1] == b'y'
            && self.kind.as_bytes()[2] == b's'
            && self.kind.as_bytes()[3] == b'v'
            && self.kind.as_bytes()[4] == b'a'
            && self.kind.as_bytes()[5] == b'r'
        {
            AccountResolverKind::Sysvar
        } else if self.kind.len() >= 7
            && self.kind.as_bytes()[0] == b'P'
            && self.kind.as_bytes()[1] == b'r'
            && self.kind.as_bytes()[2] == b'o'
            && self.kind.as_bytes()[3] == b'g'
            && self.kind.as_bytes()[4] == b'r'
            && self.kind.as_bytes()[5] == b'a'
            && self.kind.as_bytes()[6] == b'm'
        {
            AccountResolverKind::Program
        } else {
            AccountResolverKind::Provided
        }
    }

    /// Project account metadata into a resolver descriptor.
    pub const fn resolver_descriptor(&self) -> AccountResolverDescriptor {
        AccountResolverDescriptor {
            account: self.name,
            kind: self.resolver_kind(),
            seeds: self.seeds,
            expected_address: self.expected_address,
            expected_owner: self.expected_owner,
            payer: self.payer,
            layout_ref: self.layout_ref,
            optional: self.optional,
        }
    }

    /// Derive the primary semantic effect this account contributes.
    pub const fn primary_effect_kind(&self) -> InstructionEffectKind {
        match self.lifecycle {
            crate::accounts::AccountLifecycle::Init
            | crate::accounts::AccountLifecycle::InitIfNeeded => {
                InstructionEffectKind::CreatesAccount
            }
            crate::accounts::AccountLifecycle::Realloc => InstructionEffectKind::ReallocatesAccount,
            crate::accounts::AccountLifecycle::Close => InstructionEffectKind::ClosesAccount,
            crate::accounts::AccountLifecycle::Existing => {
                if self.writable {
                    InstructionEffectKind::Writes
                } else if self.signer {
                    InstructionEffectKind::RequiresSigner
                } else {
                    InstructionEffectKind::Reads
                }
            }
        }
    }

    /// Project account metadata into an effect descriptor.
    pub const fn effect_descriptor(&self) -> InstructionEffectDescriptor {
        InstructionEffectDescriptor {
            kind: self.primary_effect_kind(),
            target: self.name,
            layout_ref: self.layout_ref,
            reason: self.policy_ref,
        }
    }
}

impl crate::accounts::ContextDescriptor {
    /// Number of account resolver descriptors this context can expose.
    pub const fn resolver_count(&self) -> usize {
        self.accounts.len()
    }

    /// Number of derived instruction effects, including receipt emission.
    pub const fn effect_count(&self) -> usize {
        self.accounts.len() + if self.receipts_expected { 1 } else { 0 }
    }

    /// Find the resolver descriptor for a named account.
    pub fn find_resolver(&self, account: &str) -> Option<AccountResolverDescriptor> {
        let mut i = 0;
        while i < self.accounts.len() {
            if const_str_eq(self.accounts[i].name, account) {
                return Some(self.accounts[i].resolver_descriptor());
            }
            i += 1;
        }
        None
    }

    /// Find the primary effect descriptor for a named account.
    pub fn find_effect(&self, target: &str) -> Option<InstructionEffectDescriptor> {
        let mut i = 0;
        while i < self.accounts.len() {
            if const_str_eq(self.accounts[i].name, target) {
                return Some(self.accounts[i].effect_descriptor());
            }
            i += 1;
        }
        None
    }
}

/// Failure reason for `#[hopper::args] T::parse`.
///
/// Exposed here (rather than in `hopper-core`) because programs that use
/// the args derive will already depend on `hopper-schema` for `SchemaExport`.
/// Keeping the error type in schema avoids an extra dependency edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgParseError {
    /// Not enough bytes to cover the packed struct size.
    TooShort {
        /// Bytes required.
        required: u16,
        /// Bytes available.
        got: u16,
    },
}

impl fmt::Display for ArgParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ArgParseError::TooShort { required, got } => {
                write!(f, "args: too short (required {}, got {})", required, got)
            }
        }
    }
}

/// Descriptor for one variant of a `#[hopper::error_code]` enum.
///
/// Carried in the program manifest so off-chain SDKs can map numeric error
/// codes back to names and. via `invariant`. to the safety check that
/// produced them.
///
/// ## Design notes
///
/// Hopper errors can carry the **invariant name** a variant corresponds
/// to, so a client that sees error `0x1001` can surface "Invariant
/// `balance_nonzero` failed" without needing to keep a separate lookup
/// table in sync with the on-chain code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ErrorDescriptor {
    /// Variant name (exactly as declared).
    pub name: &'static str,
    /// Stable numeric code emitted on failure.
    pub code: u32,
    /// Invariant this error corresponds to, or empty string if none.
    pub invariant: &'static str,
    /// Short documentation string (often copied from variant doc comments).
    pub doc: &'static str,
}

impl ErrorDescriptor {
    /// A row with no name and code zero, for filling a table before the
    /// real rows are copied in.
    pub const EMPTY: Self = Self {
        name: "",
        code: 0,
        invariant: "",
        doc: "",
    };
}

/// Public-facing program constant.
///
/// Mirrors Anchor's `#[constant]` IDL surface. Carries the source-level
/// name, the stringified Rust type, and the stringified initializer
/// expression, so off-chain consumers can reconstruct the value
/// without the program crate as a build-time dependency.
///
/// Emitted by `#[hopper::constant]` as a sibling `pub const` next to
/// the original declaration; collected into a `&'static [ConstantDescriptor]`
/// slice by the program author (or by the `hopper::program!` macro) and
/// passed to an IDL emitter via
/// [`anchor_idl::AnchorIdlWithConstants`].
#[derive(Clone, Copy, Debug)]
pub struct ConstantDescriptor {
    /// Constant name, e.g. `"MAX_DEPOSIT"`.
    pub name: &'static str,
    /// Stringified Rust type, e.g. `"u64"` or `"[u8; 32]"`.
    pub ty: &'static str,
    /// Stringified initializer expression, e.g. `"1_000_000"`.
    pub value: &'static str,
    /// Optional doc-comment text.
    pub docs: &'static str,
}

/// A convenience wrapper holding an enum's full error table.
///
/// [`ProgramManifest::errors`] carries the same rows for every error type
/// the program lists.
#[derive(Clone, Copy, Debug)]
pub struct ErrorRegistry {
    /// Enum ident, e.g. `"VaultError"`.
    pub enum_name: &'static str,
    /// Ordered error descriptors.
    pub errors: &'static [ErrorDescriptor],
}

impl ErrorRegistry {
    /// Look up an error descriptor by numeric code.
    pub fn find_by_code(&self, code: u32) -> Option<&ErrorDescriptor> {
        let mut i = 0;
        while i < self.errors.len() {
            if self.errors[i].code == code {
                return Some(&self.errors[i]);
            }
            i += 1;
        }
        None
    }

    /// Look up the invariant name associated with a code, if any.
    pub fn invariant_for(&self, code: u32) -> Option<&'static str> {
        self.find_by_code(code).and_then(|d| {
            if d.invariant.is_empty() {
                None
            } else {
                Some(d.invariant)
            }
        })
    }
}

/// An instruction descriptor in a program manifest.
#[derive(Clone, Copy, Debug)]
pub struct InstructionDescriptor {
    /// Instruction name.
    pub name: &'static str,
    /// Legacy one-byte discriminator tag.
    ///
    /// This remains for compact lookup/display compatibility. Consumers that
    /// construct or bind an instruction must use [`discriminator`](Self::discriminator),
    /// which preserves the complete 1..=8-byte prefix accepted by Hopper's
    /// dispatcher.
    pub tag: u8,
    /// Exact instruction discriminator prefix in dispatch order.
    ///
    /// Hopper supports one through eight bytes. Publishing only `tag` made two
    /// multi-byte handlers with the same first byte indistinguishable to
    /// clients, effect contracts, workload profiles, and invocation proofs.
    /// The program macro now emits the original prefix verbatim; hand-built
    /// descriptors should normally use `&[tag]` for legacy one-byte handlers.
    pub discriminator: &'static [u8],
    /// Arguments.
    pub args: &'static [ArgDescriptor],
    /// Accounts.
    pub accounts: &'static [AccountEntry],
    /// Optional ordered variadic account suffix.
    ///
    /// Generated clients append these metas after every declared account,
    /// preserve caller-supplied signer/writable flags, and enforce `max`
    /// before constructing an instruction.
    pub remaining_accounts: Option<RemainingAccountsDescriptor>,
    /// Capability names.
    pub capabilities: &'static [&'static str],
    /// Policy pack name (empty if custom).
    pub policy_pack: &'static str,
    /// Whether this instruction emits a receipt.
    pub receipt_expected: bool,
    /// Whether the instruction's context was compiled with `strict_writes`.
    ///
    /// Under `strict_writes` the declared byte ranges in [`write_ranges`] are
    /// the complete, enforced **data** write surface: any account with no
    /// declared range is refused every Context-mediated data write. Data
    /// completeness alone does NOT license read-only demotion, Sealevel
    /// writability also covers lamport mutation, which this flag says
    /// nothing about; see
    /// [`mutation_complete`](InstructionDescriptor::mutation_complete) for
    /// the both-dimensions claim demotion requires. When `false`,
    /// [`write_ranges`] carries no authority and clients keep the account
    /// flags exactly as declared when write-range metadata is absent.
    ///
    /// [`write_ranges`]: InstructionDescriptor::write_ranges
    pub strict_writes: bool,
    /// Declared byte-range write-set for this instruction.
    ///
    /// Each [`WriteRange::account_index`] is the position of the account in
    /// [`accounts`](InstructionDescriptor::accounts) (the same index the
    /// runtime `Context` uses). These are the identical `WriteRange` values
    /// the `#[hopper::context(strict_writes)]` macro compiles into the
    /// enforced `WritePolicy`, published here so tooling and generated clients
    /// can see the byte-granular write surface instead of only the coarse
    /// Sealevel `writable` bit. Empty under a non-`strict_writes` instruction.
    ///
    /// Populate with zero manual authoring by referencing the macro's
    /// generated consts: `strict_writes: MyCtx::STRICT_WRITES,
    /// write_ranges: MyCtx::WRITE_RANGES`, the same shared const also
    /// backs `MyCtx::SCHEMA_METADATA.write_ranges`
    /// ([`accounts::ContextDescriptor::write_ranges`]) and the runtime
    /// `WritePolicy`, so the published and enforced sets cannot drift.
    pub write_ranges: &'static [WriteRange],
    /// Invocation-parametric rules that narrow static array-column ranges to
    /// exact cells selected by decoded instruction arguments.
    pub parametric_write_ranges: &'static [ParametricWriteRange],
    /// Whether the declared write set covers **both** mutation
    /// dimensions: data byte ranges and lamport balances.
    ///
    /// `true` only when the instruction's context was compiled with
    /// `#[hopper::context(strict_writes, lamports(...))]`: the macro
    /// then installs a `WritePolicy` whose lamport dimension is
    /// declared, and the runtime refuses any lamport mutation
    /// (`try_set_lamports`, close, realloc top-up, host transfer
    /// emulation) and any writable CPI hand-off on an account outside
    /// the declared set. A bare `strict_writes` context is **not**
    /// mutation-complete: its lamport behavior is undeclared and stays a
    /// passthrough (the behavior without a mutation-completeness contract), so this field is `false`
    /// there. Retroactively refusing lamport writes on existing
    /// `strict_writes` programs would silently change deployed behavior,
    /// which is why the dimension is opt-in.
    ///
    /// When `true`, [`effective_writable`] may soundly demote a
    /// declared-writable account that has neither a data range nor
    /// lamport permission. Populate from the macro:
    /// `mutation_complete: MyCtx::MUTATION_COMPLETE, lamport_accounts:
    /// MyCtx::LAMPORT_ACCOUNTS`.
    ///
    /// [`effective_writable`]: InstructionDescriptor::effective_writable
    pub mutation_complete: bool,
    /// Account indices (positions in [`accounts`]) permitted to have
    /// their lamports mutated, when the lamport dimension was declared.
    ///
    /// This is the same generated const the runtime `WritePolicy`
    /// enforces (explicit `lamports(...)` names plus the macro's implied
    /// lifecycle set: whole-`mut` accounts, init account + payer, close
    /// account + destination, realloc account + payer, sweep account +
    /// target). Empty, and carrying no authority, unless
    /// [`mutation_complete`](InstructionDescriptor::mutation_complete)
    /// is `true`.
    ///
    /// [`accounts`]: InstructionDescriptor::accounts
    pub lamport_accounts: &'static [u8],
    /// Author-supplied compute-unit upper bound for this instruction, in CU.
    /// `0` means unknown (no estimate published).
    ///
    /// This is a **measured, conservative** number: the author (or a future
    /// macro pass that sums validated per-primitive costs from
    /// `docs/CU_COSTS.md`) asserts the instruction completes within this many
    /// compute units on its worst-case path. It must NEVER under-estimate,
    /// a client that sets `SetComputeUnitLimit` below actual consumption
    /// fails the transaction on chain. Hopper does not fabricate this value:
    /// nothing in the framework computes it from an unmeasured cost model,
    /// and every emitter treats `0` as "absent" (the field is omitted from
    /// the manifest JSON and no compute-budget helper is generated).
    ///
    /// The payoff is SIMD-553-era economics: unused *requested* CU still
    /// bills, so clients that budget tightly from an honest measured bound
    /// pay the cheapest possible fee. See
    /// [`cu_budget_with_margin`](InstructionDescriptor::cu_budget_with_margin)
    /// for the padded value generated clients request.
    pub cu_estimate: u32,
    /// The value a successful call publishes as return data, or `None` for
    /// a handler that returns `()`.
    ///
    /// The program macro fills this from the handler's signature: a handler
    /// declared `-> Result<u64, ProgramError>` publishes its `Ok` value
    /// through `sol_set_return_data`, little-endian, and this descriptor
    /// names the type, its byte size and its encoding the way an argument
    /// descriptor does. `name` is empty. A caller reads the value from the
    /// return data of the CPI or the simulation, after checking that this
    /// program is the one that set it.
    pub returns: Option<ArgDescriptor>,
}

/// Maximum compute-unit limit a transaction may request (Solana runtime cap).
pub const MAX_COMPUTE_UNIT_LIMIT: u32 = 1_400_000;

/// Compute units the runtime charges for one ComputeBudget instruction, out
/// of the transaction's own limit.
pub const COMPUTE_BUDGET_INSTRUCTION_UNITS: u32 = 150;

/// Agave cost-model constants, the prices a leader charges a transaction
/// against the block and per-account limits.
///
/// # What the full cost actually is
///
/// `calculate_transaction_cost` sums **five** terms into the number
/// charged against [`cost_model::MAX_BLOCK_UNITS`] and
/// [`cost_model::MAX_WRITABLE_ACCOUNT_UNITS`]:
///
/// ```text
/// signature_cost + write_lock_cost + data_bytes_cost
///   + programs_execution_cost + loaded_accounts_data_size_cost
/// ```
///
/// `programs_execution_cost` is the transaction's **requested** compute
/// limit (`compute_unit_limit`), not what it burns; so the CU dimension
/// is very much part of the leader's price, and it is usually the largest
/// term by an order of magnitude. A one-instruction transaction that sets
/// no `ComputeBudget` instruction is charged
/// [`cost_model::DEFAULT_INSTRUCTION_COMPUTE_UNIT_LIMIT`] for it, dwarfing its locks
/// and signatures.
///
/// Hopper computes only the two terms a **declaration** fixes, write
/// locks and signatures (see [`ContentionProfile`]). The other three are
/// caller choices (requested CU limit, requested loaded-data limit,
/// instruction-data length), not properties of the program, so no static
/// analysis of a manifest can supply them. Read any figure from this
/// module as "the part of the leader's price your declaration determines",
/// never as the transaction's block cost.
///
/// Values verified against `anza-xyz/agave` master (Agave 4.x, mid-2026).
/// Each carries its upstream source so a repricing SIMD is a one-line
/// audit here rather than an archaeology exercise.
pub mod cost_model {
    /// CU charged per **writable account lock**, per transaction.
    /// `block_cost_limits.rs:18` (`WRITE_LOCK_UNITS = 30 * 10`).
    ///
    /// Charged for every writable account, including ones the runtime
    /// demotes internally; so removing a writable account from a
    /// transaction removes exactly this much block cost.
    pub const WRITE_LOCK_UNITS: u64 = 300;

    /// CU charged per transaction signature. `block_cost_limits.rs:10`
    /// (`SIGNATURE_COST = 30 * 24`).
    pub const SIGNATURE_COST: u64 = 720;

    /// Loaded-accounts-data cost is charged per 32 KiB page.
    /// `cost_model.rs:24` (`ACCOUNT_DATA_COST_PAGE_SIZE = 32 * 1024`).
    pub const ACCOUNT_DATA_COST_PAGE_SIZE: u64 = 32 * 1024;

    /// CU per loaded-accounts-data page. `execution_budget.rs:30`
    /// (`DEFAULT_HEAP_COST = 8`). SIMD-0186 (Accepted) fixed how the size
    /// is *measured*, `data_len + 64` of metadata per loaded account,
    /// not this rate.
    pub const HEAP_COST_PER_PAGE: u64 = 8;

    /// Per-account metadata counted toward loaded data size (SIMD-0186).
    pub const LOADED_ACCOUNT_METADATA_BYTES: u64 = 64;

    /// Instruction-data cost divisor: `len / 4`. `cost_model.rs:183`
    /// (`INSTRUCTION_DATA_BYTES_COST = 140 / 30`).
    pub const INSTRUCTION_DATA_COST_DIVISOR: u64 = 4;

    /// CU charged for execution when a transaction requests no explicit
    /// compute limit: the per-instruction default.
    /// `program-runtime/src/execution_budget.rs`
    /// (`DEFAULT_INSTRUCTION_COMPUTE_UNIT_LIMIT`).
    ///
    /// This is charged as `programs_execution_cost`, the *requested*
    /// limit, not the burn, and is typically the dominant term of a
    /// transaction's block cost. A client lowers it with
    /// `SetComputeUnitLimit`; nothing in a program's declaration can.
    pub const DEFAULT_INSTRUCTION_COMPUTE_UNIT_LIMIT: u64 = 200_000;

    /// Hard per-transaction compute ceiling
    /// (`MAX_COMPUTE_UNIT_LIMIT`), for reference alongside the default.
    pub const MAX_REQUESTABLE_COMPUTE_UNITS: u64 = 1_400_000;

    /// Loaded-accounts-data cost charged when a transaction requests no
    /// explicit limit: the 64 MiB default ceiling, i.e. 2048 pages * 8 CU.
    /// Lowered with `SetLoadedAccountsDataSizeLimit`.
    pub const DEFAULT_LOADED_ACCOUNTS_DATA_COST: u64 = 16_384;

    /// Slot-time regimes, and why the block/account ceilings are NOT
    /// constants.
    ///
    /// SIMD-0525 reduces mainnet slot time in steps, and Agave rescales the
    /// cost ceilings with it so CU-per-second stays fixed
    /// (`runtime/src/slot_params.rs`, `SLOT_PARAMS_*`). A framework that
    /// hardcodes one pair of numbers is wrong the moment the next step
    /// activates, and was wrong before, if it copied the wrong regime.
    ///
    /// The static `block_cost_limits.rs` figures (24M account / 60M block)
    /// are the **400 ms baseline**, not the live ceiling. On top of the
    /// regime, the SIMD-0286 gate scales BOTH by 100/60
    /// (`SlotParams::cost_limits(raise_block_limits_to_100m)`).
    ///
    /// | Regime | base account / block | with the 100M gate |
    /// |---|---|---|
    /// | 400 ms | 24M / 60M | 40M / 100M |
    /// | 350 ms | 21M / 52.5M | 35M / 87.5M |
    /// | 300 ms | 18M / 45M | **30M / 75M** |
    /// | 250 ms | 15M / 37.5M | 25M / 62.5M |
    /// | 200 ms | 12M / 30M | 20M / 50M |
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum SlotTimeRegime {
        /// Genesis baseline, 400 ms slots.
        Ms400,
        /// SIMD-0525 step 1.
        Ms350,
        /// SIMD-0525 step 2.
        Ms300,
        /// SIMD-0525 step 3.
        Ms250,
        /// SIMD-0525 step 4.
        Ms200,
    }

    impl SlotTimeRegime {
        /// Base `(account_cost, block_cost)` before the SIMD-0286 scaling,
        /// mirroring Agave's `SLOT_PARAMS_*` tables exactly.
        pub const fn base_cost_limits(self) -> (u64, u64) {
            match self {
                Self::Ms400 => (24_000_000, 60_000_000),
                Self::Ms350 => (21_000_000, 52_500_000),
                Self::Ms300 => (18_000_000, 45_000_000),
                Self::Ms250 => (15_000_000, 37_500_000),
                Self::Ms200 => (12_000_000, 30_000_000),
            }
        }

        /// Live `(per_writable_account_cu, block_cu)` for this regime.
        ///
        /// `raise_block_limits_to_100m` is the SIMD-0286 gate; when active
        /// both figures scale by 100/60, exactly as
        /// `SlotParams::cost_limits` does.
        pub const fn cost_limits(self, raise_block_limits_to_100m: bool) -> (u64, u64) {
            let (account, block) = self.base_cost_limits();
            if raise_block_limits_to_100m {
                (account * 100 / 60, block * 100 / 60)
            } else {
                (account, block)
            }
        }
    }

    /// The mainnet-beta slot-time regime this crate was last checked
    /// against, and the date of that check.
    ///
    /// Dated on purpose: this is an OBSERVATION, not a protocol constant.
    /// `reduce_slot_time_to_300ms` activated in epoch 1023 and took effect
    /// at the first slot of epoch 1024 (2026-08-28); the next step
    /// (`reduce_slot_time_to_250ms`) is live on testnet/devnet and not
    /// staged on mainnet. Re-check with `hopper feature-gate` before
    /// relying on the derived ceilings.
    pub const MAINNET_OBSERVED_REGIME: SlotTimeRegime = SlotTimeRegime::Ms300;
    /// ISO date of the [`MAINNET_OBSERVED_REGIME`] observation.
    pub const MAINNET_OBSERVED_ON: &str = "2026-09-03";
    /// Whether the SIMD-0286 100M gate was active at that observation.
    pub const MAINNET_OBSERVED_100M_GATE: bool = true;

    /// Block CU ceiling observed on mainnet-beta at
    /// [`MAINNET_OBSERVED_ON`], 75,000,000 under the 300 ms regime.
    ///
    /// NOT the 100,000,000 headline figure: that is the 400 ms regime's
    /// scaled value, and mainnet left 400 ms on 2026-08-21.
    pub const MAX_BLOCK_UNITS: u64 = MAINNET_OBSERVED_REGIME
        .cost_limits(MAINNET_OBSERVED_100M_GATE)
        .1;

    /// Per-writable-account CU ceiling observed on mainnet-beta at
    /// [`MAINNET_OBSERVED_ON`], 30,000,000 under the 300 ms regime.
    ///
    /// This is the real "local fee market": there is no per-account base
    /// fee (SIMD-0110 was closed unmerged), only this cap plus priority
    /// fees. Note it moves with the slot regime like everything else.
    pub const MAX_WRITABLE_ACCOUNT_UNITS: u64 = MAINNET_OBSERVED_REGIME
        .cost_limits(MAINNET_OBSERVED_100M_GATE)
        .0;

    /// Loaded-accounts-data cost for `bytes` of account data, rounded up
    /// to whole pages exactly as the cost model does.
    pub const fn loaded_data_cost(bytes: u64) -> u64 {
        let pages = bytes.div_ceil(ACCOUNT_DATA_COST_PAGE_SIZE);
        pages * HEAP_COST_PER_PAGE
    }
}

/// The block-cost contribution an instruction makes purely by virtue of
/// **what it declares**, computed from the same `WriteRange` consts the
/// runtime enforces and the manifest publishes.
///
/// Every count here is an exact, static count of manifest **role slots**:
/// no measurement or execution model is involved. The corresponding CU
/// products are upper bounds for one invocation because Agave charges unique
/// present Pubkeys, while optional roles may be absent and `dup` roles may
/// resolve to the same key. The manifest account surface does not retain
/// enough runtime identity to deduplicate those cases offline.
///
/// What it deliberately does **not** include is the program's
/// own compute consumption, which cannot be derived from a declaration and
/// which Hopper never fabricates (see
/// [`cu_estimate`](InstructionDescriptor::cu_estimate)).
///
/// # Why this is Hopper-specific
///
/// [`effective_writable`](InstructionDescriptor::effective_writable) can
/// demote a declared-writable account to read-only when the instruction's
/// write set proves it is never mutated. Each demotion removes a real
/// write lock: [`cost_model::WRITE_LOCK_UNITS`] of block cost, and one
/// account the transaction no longer serializes against. A framework
/// without a proven, enforced write set cannot demote soundly, so it must
/// charge every declared-writable account in full.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContentionProfile {
    /// Accounts the instruction declares writable.
    pub declared_writable: u32,
    /// Accounts still writable after sound demotion.
    pub effective_writable: u32,
    /// Signers the instruction requires.
    pub signers: u32,
    /// Non-signer accounts the write set proves are **never mutated**, in
    /// either dimension, for the whole instruction, whatever flag a caller
    /// happens to send.
    ///
    /// This is the number a client author acts on. A correct Hopper
    /// manifest already marks these read-only, so they cost nothing; the
    /// figure matters because a hand-rolled client (or a naive port from
    /// another framework, where "when in doubt, mark it writable" is the
    /// safe default) that marks one writable pays a full write lock and
    /// serializes every transaction touching that account, for a byte it
    /// provably cannot write. Non-zero only under a mutation-complete
    /// write set, because only then is "never mutated" provable.
    ///
    /// **Signers are deliberately excluded even when the write set clears
    /// them.** Writability is a transaction-level flag and the fee payer,
    /// a signer, must be writable to be debited, whatever any single
    /// instruction declares. Counting signers here would turn a costing
    /// hint into advice that breaks transactions.
    pub provably_read_only: u32,
    /// Whether demotion was even permitted (requires `mutation_complete`).
    pub demotion_available: bool,
    /// Declared ceiling on caller-supplied suffix accounts
    /// (`remaining_accounts`), or 0 when the instruction accepts none.
    ///
    /// Every one of these may arrive writable, clients preserve
    /// caller-supplied flags, and the write set says nothing about them,
    /// so they are an unbounded-by-declaration addition to the lock
    /// footprint up to this ceiling. Reported separately rather than
    /// folded into the cost figures: the fixed-role bound is deterministic, and
    /// pretending the worst case is the expected case would be its own
    /// dishonesty.
    pub remaining_accounts_max: u16,
}

impl ContentionProfile {
    /// Writable accounts demotion removes (`declared - effective`).
    pub const fn demoted(&self) -> u32 {
        self.declared_writable - self.effective_writable
    }

    /// What ONE needlessly-writable account costs: a flat write lock.
    ///
    /// Not scaled by [`provably_read_only`](Self::provably_read_only),
    /// the leader charges [`cost_model::WRITE_LOCK_UNITS`] per *unique
    /// writable key in a transaction*, so multiplying by a count of
    /// declaration slots would answer a question nobody asked (an account
    /// named by ten instructions is still one lock in a transaction that
    /// touches it once).
    pub const fn cost_per_over_marked_account() -> u64 {
        cost_model::WRITE_LOCK_UNITS
    }

    /// Fixed-role write-lock upper bound before demotion.
    pub const fn declared_write_lock_cost(&self) -> u64 {
        self.declared_writable as u64 * cost_model::WRITE_LOCK_UNITS
    }

    /// Fixed-role write-lock upper bound after demotion.
    pub const fn effective_write_lock_cost(&self) -> u64 {
        self.effective_writable as u64 * cost_model::WRITE_LOCK_UNITS
    }

    /// Write-lock cost removed by demotion, the payoff of a proven set.
    pub const fn write_lock_cost_saved(&self) -> u64 {
        self.declared_write_lock_cost() - self.effective_write_lock_cost()
    }

    /// Fixed-role signature upper bound this declaration implies.
    pub const fn signature_cost(&self) -> u64 {
        self.signers as u64 * cost_model::SIGNATURE_COST
    }

    /// Fixed-role upper bound on the part of the leader's price this
    /// declaration determines: write locks (after demotion) plus signatures.
    ///
    /// This is deliberately NOT "the transaction's block cost", and the
    /// difference is large. Agave charges three further terms (see
    /// [`cost_model`]): the requested compute limit, usually dominant,
    /// [`cost_model::DEFAULT_INSTRUCTION_COMPUTE_UNIT_LIMIT`] when a
    /// client sets none, the requested loaded-data limit, and instruction
    /// data length. All three are caller choices, not declaration
    /// properties. Two further caveats keep this an instruction-scoped
    /// figure rather than a transaction one:
    ///
    /// - The **fee payer** is always a writable signing account of the
    ///   message. When it is not already among this instruction's declared
    ///   writable accounts, a real transaction pays one more write lock
    ///   (and, if the instruction declares no signer, one more signature)
    ///   than this reports.
    /// - Locks and signatures are charged **once per transaction** over
    ///   deduplicated keys. Optional roles may be absent and `dup` roles may
    ///   alias even within this instruction, so this role-slot product is an
    ///   upper bound; summing across instructions can double-count further.
    ///
    /// Use it to compare declarations and to gate declaration drift, not
    /// to predict a fee or a block share.
    pub const fn declared_lock_and_signature_cost(&self) -> u64 {
        self.effective_write_lock_cost() + self.signature_cost()
    }

    /// Additional write-lock cost if every accepted `remaining_accounts`
    /// slot arrives writable, the declared worst case, `0` when the
    /// instruction accepts none.
    ///
    /// Kept out of [`Self::declared_lock_and_signature_cost`] on purpose: that
    /// figure is the fixed-role bound, while this is what a caller
    /// may add on top of it and the write set cannot constrain.
    pub const fn remaining_accounts_worst_case_lock_cost(&self) -> u64 {
        self.remaining_accounts_max as u64 * cost_model::WRITE_LOCK_UNITS
    }
}

impl InstructionDescriptor {
    /// The account groups a client asks for by name: every group of the
    /// instruction says what its accounts are. Empty when the instruction
    /// has no groups, and when one of them does not say. A caller then
    /// passes them all as remaining accounts.
    pub const fn typed_groups(&self) -> &'static [AccountGroupDescriptor] {
        match self.remaining_accounts {
            Some(remaining) if remaining.groups_are_typed() => remaining.groups,
            _ => &[],
        }
    }

    /// The most remaining accounts a caller passes one by one in a client
    /// that asks for groups by name: all of them without
    /// [`typed_groups`](Self::typed_groups), what the groups leave with
    /// them. `None` when there are none to pass.
    pub const fn free_remaining(&self) -> Option<u16> {
        let Some(remaining) = self.remaining_accounts else {
            return None;
        };
        if !remaining.groups_are_typed() {
            return Some(remaining.max);
        }
        match remaining.max.saturating_sub(remaining.group_room()) {
            0 => None,
            free => Some(free),
        }
    }

    /// Exact discriminator bytes clients must prepend and verifiers must bind.
    #[inline(always)]
    pub const fn discriminator_bytes(&self) -> &'static [u8] {
        self.discriminator
    }

    /// Whether the account at `account_index` has any declared write range.
    ///
    /// For a **non-`strict_writes`** instruction this is always `true`: the
    /// write set carries no authority, so no account may be demoted and the
    /// caller must trust the declared `writable` flag. For a `strict_writes`
    /// instruction it is `true` iff at least one [`WriteRange`] targets that
    /// account index; a `false` result means the runtime `WritePolicy` will
    /// reject every Context-mediated write to the account, so it is provably
    /// read-only for the duration of the instruction.
    pub fn account_has_declared_write(&self, account_index: usize) -> bool {
        if !self.strict_writes {
            return true;
        }
        self.write_ranges
            .iter()
            .any(|r| r.account_index as usize == account_index)
    }

    /// Effective `writable` flag a client should emit for the account at
    /// `account_index`, given its declared flag.
    ///
    /// **Demotes only under a mutation-complete write set.** Read-only
    /// demotion based on `write_ranges` alone is *unsound*, because a
    /// `WriteRange` describes a **data** byte range while Sealevel
    /// writability also covers **lamport** mutation. An account can be
    /// legitimately writable with zero data ranges, a `close`/`sweep`
    /// recipient, a transfer target, any lamport-only credit. The
    /// precise mutation-completeness contract:
    ///
    /// - `declared_writable == false` → `false`, always (never promotes).
    /// - [`mutation_complete`] `== false` → the declared flag unchanged
    ///   (sound passthrough): the instruction declared at most the data
    ///   dimension, so nothing proves the account's lamports are
    ///   untouched.
    /// - [`mutation_complete`] `== true` → `false` iff the account has
    ///   **no** declared data range *and* **no** lamport permission
    ///   ([`lamport_accounts`]). Such an account is refused by the
    ///   runtime on every governed mutation path, Context data writes,
    ///   the `try_set_lamports`/close funnel, and writable CPI
    ///   hand-offs; so demoting it cannot break a program that honors
    ///   its own declaration. (A program reaching around the governed
    ///   surface via `unsafe`/substrate escape hatches fails its
    ///   transaction on chain; demotion never puts funds at risk.)
    ///
    /// Account indices above `u8::MAX` cannot appear in either declared
    /// set and are conservatively passed through.
    ///
    /// See [`Self::account_has_declared_write`] for the raw range query.
    ///
    /// [`mutation_complete`]: InstructionDescriptor::mutation_complete
    /// [`lamport_accounts`]: InstructionDescriptor::lamport_accounts
    pub fn effective_writable(&self, account_index: usize, declared_writable: bool) -> bool {
        if !declared_writable {
            return false;
        }
        // `mutation_complete` without `strict_writes` carries no authority:
        // the byte ranges were never enforced, so "no declared range" proves
        // nothing. The macro can only produce `mutation_complete =
        // strict_writes && lamports_declared`, but a manifest is just JSON,
        // a hand-written or third-party one can set `mutationComplete` with
        // `strictWrites` absent (both default permissively), and demoting on
        // that would tell a client to send genuinely-written accounts
        // read-only. Same refusal-to-claim as `account_has_declared_write`.
        if !self.strict_writes || !self.mutation_complete || account_index > u8::MAX as usize {
            return declared_writable;
        }
        let idx = account_index as u8;
        let has_data_range = self.write_ranges.iter().any(|r| r.account_index == idx);
        let has_lamport_permission = self.lamport_accounts.contains(&idx);
        if has_data_range || has_lamport_permission {
            declared_writable
        } else {
            false
        }
    }

    /// The instruction's declared contention footprint: how many write
    /// locks it takes, how many of those a proven write set lets a client
    /// drop, and what that is worth in block cost.
    ///
    /// Derived entirely from the declaration, the account list plus the
    /// same [`write_ranges`]/[`lamport_accounts`] consts the runtime
    /// enforces; so its role counts are exact at compile time and need no
    /// measurement. CU products are fixed-role upper bounds; see
    /// [`ContentionProfile`] for optional and duplicate-key caveats.
    /// See [`ContentionProfile`] for what it deliberately excludes.
    ///
    /// [`write_ranges`]: InstructionDescriptor::write_ranges
    /// [`lamport_accounts`]: InstructionDescriptor::lamport_accounts
    pub fn contention_profile(&self) -> ContentionProfile {
        let mut declared_writable = 0u32;
        let mut effective_writable = 0u32;
        let mut signers = 0u32;
        let mut provably_read_only = 0u32;
        for (index, entry) in self.accounts.iter().enumerate() {
            if entry.signer {
                signers += 1;
            }
            // `effective_writable(index, true)` asks the demotion rule the
            // hypothetical question "if a caller marked THIS account
            // writable, would it stay writable?"; so a `false` answer is
            // exactly "the write set proves this account is never
            // mutated," independent of the flag the manifest declares.
            let stays_writable_if_marked = self.effective_writable(index, true);
            // Signers excluded: the fee payer must be writable at the
            // transaction level regardless of this instruction's ranges
            // (see the field docs).
            if !stays_writable_if_marked && !entry.signer {
                provably_read_only += 1;
            }
            if entry.writable {
                declared_writable += 1;
                if stays_writable_if_marked {
                    effective_writable += 1;
                }
            }
        }
        ContentionProfile {
            declared_writable,
            effective_writable,
            signers,
            provably_read_only,
            // Demotion needs BOTH dimensions declared AND the byte ranges
            // actually enforced; `effective_writable` applies the same
            // pair, so the advertised availability cannot outrun it.
            demotion_available: self.mutation_complete && self.strict_writes,
            remaining_accounts_max: match self.remaining_accounts {
                Some(descriptor) => descriptor.max,
                None => 0,
            },
        }
    }

    /// The compute-unit limit a generated client should request for this
    /// instruction: the published [`cu_estimate`] plus a 10% safety margin,
    /// clamped to [`MAX_COMPUTE_UNIT_LIMIT`]. Returns `None` when no
    /// estimate is published (`cu_estimate == 0`), in which case generated
    /// clients emit no compute-budget instruction at all (current behavior).
    ///
    /// The margin only ever *raises* the requested limit above the measured
    /// bound, so an honest estimate stays safe; it never shrinks one.
    ///
    /// [`cu_estimate`]: InstructionDescriptor::cu_estimate
    pub const fn cu_budget_with_margin(&self) -> Option<u32> {
        if self.cu_estimate == 0 {
            return None;
        }
        let padded = self.cu_estimate.saturating_add(self.cu_estimate / 10);
        Some(if padded > MAX_COMPUTE_UNIT_LIMIT {
            MAX_COMPUTE_UNIT_LIMIT
        } else {
            padded
        })
    }

    /// The limit a legacy or version 0 transaction requests when it carries
    /// this instruction behind one `SetComputeUnitLimit` instruction:
    /// [`cu_budget_with_margin`](Self::cu_budget_with_margin) plus the
    /// [`COMPUTE_BUDGET_INSTRUCTION_UNITS`] that instruction itself is
    /// charged out of the same limit. Without them a small instruction
    /// would be left with less than it was measured to need.
    pub const fn cu_budget_with_request(&self) -> Option<u32> {
        match self.cu_budget_with_margin() {
            Some(budget) => {
                let total = budget.saturating_add(COMPUTE_BUDGET_INSTRUCTION_UNITS);
                Some(if total > MAX_COMPUTE_UNIT_LIMIT {
                    MAX_COMPUTE_UNIT_LIMIT
                } else {
                    total
                })
            }
            None => None,
        }
    }
}

/// An event descriptor in a program manifest.
#[derive(Clone, Copy)]
pub struct EventDescriptor {
    /// Event name.
    pub name: &'static str,
    /// Event discriminator tag.
    pub tag: u8,
    /// Event fields.
    pub fields: &'static [FieldDescriptor],
}

/// A policy descriptor in a program manifest.
#[derive(Clone, Copy)]
pub struct PolicyDescriptor {
    /// Policy pack name.
    pub name: &'static str,
    /// Capability names this policy covers.
    pub capabilities: &'static [&'static str],
    /// Requirement names this policy triggers.
    pub requirements: &'static [&'static str],
    /// Invariant names this policy checks.
    pub invariants: &'static [&'static str],
    /// Receipt profile expected when this policy is active.
    pub receipt_profile: &'static str,
}

/// Extended per-layout metadata for the manifest.
///
/// Carries richer operational metadata that Hopper Manager, CLI, and
/// migration tooling use beyond what `LayoutManifest` provides.
#[derive(Clone, Copy)]
pub struct LayoutMetadata {
    /// Layout name (must match corresponding `LayoutManifest.name`).
    pub name: &'static str,
    /// Segment role descriptors (for segmented accounts).
    pub segment_roles: &'static [&'static str],
    /// Whether append-only changes to this layout are always safe.
    pub append_safe: bool,
    /// Whether changes require an explicit migration instruction.
    pub migration_required: bool,
    /// Whether derived data (index/cache segments) can be rebuilt from core.
    pub rebuildable: bool,
    /// Policy pack name that governs writes to this layout.
    pub policy_pack: &'static str,
    /// Invariant pack names that must hold for this layout.
    pub invariant_pack: &'static [&'static str],
    /// Receipt profile name for mutations on this layout.
    pub receipt_profile: &'static str,
    /// Execution phases this layout participates in.
    pub phase_requirements: &'static [&'static str],
    /// Trust profile label (e.g. "verified", "trusted", "unchecked").
    pub trust_profile: &'static str,
    /// Hints for Hopper Manager rendering.
    pub manager_hints: &'static [&'static str],
}

/// A compatibility pair describing a known upgrade path.
#[derive(Clone, Copy)]
pub struct CompatibilityPair {
    /// Old layout name.
    pub from_layout: &'static str,
    /// Old version.
    pub from_version: u8,
    /// New layout name.
    pub to_layout: &'static str,
    /// New version.
    pub to_version: u8,
    /// Migration policy.
    pub policy: MigrationPolicy,
    /// Whether backward reading is supported.
    pub backward_readable: bool,
}

/// A full program manifest for Hopper Manager and tooling.
///
/// This is the **rich internal schema** that powers `hopper manager`,
/// compatibility checking, migration planning, receipt rendering, and
/// CLI inspection. It is intentionally richer than the public IDL --
/// the manifest carries operational metadata that tools need but
/// external consumers do not.
///
/// ## Derived projections
///
/// ```text
///                  +-- ProgramIdl (Hopper public subset)
/// ProgramManifest -+-- CodamaProjection (ecosystem interop)
///                  `-- Solana IDL v0.1.0 (lossless-only projection)
/// ```
#[derive(Clone, Copy)]
pub struct ProgramManifest {
    /// Program name.
    pub name: &'static str,
    /// Program version string.
    pub version: &'static str,
    /// Program description.
    pub description: &'static str,
    /// Layout manifests for all account types.
    pub layouts: &'static [LayoutManifest],
    /// Extended per-layout operational metadata.
    pub layout_metadata: &'static [LayoutMetadata],
    /// Instruction descriptors.
    pub instructions: &'static [InstructionDescriptor],
    /// Event descriptors.
    pub events: &'static [EventDescriptor],
    /// Policy descriptors.
    pub policies: &'static [PolicyDescriptor],
    /// Known upgrade paths between layout versions.
    pub compatibility_pairs: &'static [CompatibilityPair],
    /// Tooling / rendering hints for Manager.
    pub tooling_hints: &'static [&'static str],
    /// Context (instruction account struct) descriptors.
    pub contexts: &'static [crate::accounts::ContextDescriptor],
    /// Every error the program declares, across all listed error types:
    /// name, numeric code, the invariant it reports and its doc line.
    ///
    /// `hopper::program_manifest!` fills this from `errors = [..]`. A client
    /// that sees `Custom(6001)` looks the name up here, and the Anchor IDL
    /// projection publishes the same rows under `errors`.
    pub errors: &'static [ErrorDescriptor],
    /// Where the accounts are that no row places: an associated token
    /// account, an address derived under another program, one with an
    /// address among its seeds. Each entry finds one account of one
    /// instruction ([`placement::AddressRecipe`]), and
    /// [`ProgramManifest::account_placement`] has the rule for which of
    /// them are read.
    ///
    /// A manifest read from a manifest document carries what the
    /// document's `addressRecipes` say, each entry read by
    /// [`placement::AddressRecipe::read`]. So does the `program_manifest()`
    /// that `hopper::program_manifest!` writes, which reads the program's
    /// own recipes the first time it is called. The static
    /// `PROGRAM_MANIFEST` carries none: a recipe holds the value of a
    /// constant, and a row is compiled before a constant has one.
    pub address_recipes: &'static [placement::AddressRecipe<'static>],
}

// ---------------------------------------------------------------------------
// Program IDL -- public schema subset
// ---------------------------------------------------------------------------

/// PDA seed hint for an instruction account.
#[derive(Clone, Copy)]
pub struct PdaSeedHint {
    /// Seed kind: "literal", "account", "arg".
    pub kind: &'static str,
    /// Seed value or reference name.
    pub value: &'static str,
}

/// IDL account entry with optional PDA metadata.
#[derive(Clone, Copy)]
pub struct IdlAccountEntry {
    /// Account name.
    pub name: &'static str,
    /// Whether the account is writable.
    pub writable: bool,
    /// Whether the account is a signer.
    pub signer: bool,
    /// Optional layout reference name.
    pub layout_ref: &'static str,
    /// PDA seed hints (empty if not a PDA).
    pub pda_seeds: &'static [PdaSeedHint],
}

/// IDL instruction descriptor.
#[derive(Clone, Copy)]
pub struct IdlInstructionDescriptor {
    /// Instruction name.
    pub name: &'static str,
    /// Discriminator tag.
    pub tag: u8,
    /// Arguments.
    pub args: &'static [ArgDescriptor],
    /// Accounts with PDA metadata.
    pub accounts: &'static [IdlAccountEntry],
}

/// A public-facing IDL for a Hopper program.
///
/// Contains only what external consumers (clients, explorers, SDKs) need.
/// Does NOT contain internal policy logic, migration planner hints,
/// trust internals, or unsafe metadata.
///
/// Generated from (and strictly a subset of) `ProgramManifest`.
#[derive(Clone, Copy)]
pub struct ProgramIdl {
    /// Program name.
    pub name: &'static str,
    /// Program version string.
    pub version: &'static str,
    /// Program description.
    pub description: &'static str,
    /// Instructions with args, accounts, PDA hints.
    pub instructions: &'static [IdlInstructionDescriptor],
    /// Account layout summaries (name, disc, version, layout_id, size, fields).
    pub accounts: &'static [LayoutManifest],
    /// Event descriptors.
    pub events: &'static [EventDescriptor],
    /// Optional layout_id fingerprints per account.
    pub fingerprints: &'static [([u8; 8], &'static str)],
}

impl ProgramIdl {
    /// Create an empty IDL.
    pub const fn empty() -> Self {
        Self {
            name: "",
            version: "",
            description: "",
            instructions: &[],
            accounts: &[],
            events: &[],
            fingerprints: &[],
        }
    }

    /// Number of instructions.
    pub const fn instruction_count(&self) -> usize {
        self.instructions.len()
    }

    /// Number of account types.
    pub const fn account_count(&self) -> usize {
        self.accounts.len()
    }

    /// Find an instruction by name.
    pub fn find_instruction(&self, name: &str) -> Option<&IdlInstructionDescriptor> {
        let mut i = 0;
        while i < self.instructions.len() {
            if const_str_eq(self.instructions[i].name, name) {
                return Some(&self.instructions[i]);
            }
            i += 1;
        }
        None
    }

    /// Find an account layout by name.
    pub fn find_account(&self, name: &str) -> Option<&LayoutManifest> {
        let mut i = 0;
        while i < self.accounts.len() {
            if const_str_eq(self.accounts[i].name, name) {
                return Some(&self.accounts[i]);
            }
            i += 1;
        }
        None
    }
}

impl fmt::Display for ProgramIdl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "IDL: {} {}", self.name, self.version)?;
        if !self.description.is_empty() {
            writeln!(f, "  {}", self.description)?;
        }
        writeln!(f)?;
        writeln!(f, "Instructions ({}):", self.instructions.len())?;
        for ix in self.instructions.iter() {
            write!(
                f,
                "  {:>2}  {:16} args={} accounts={}",
                ix.tag,
                ix.name,
                ix.args.len(),
                ix.accounts.len()
            )?;
            writeln!(f)?;
        }
        writeln!(f)?;
        writeln!(f, "Accounts ({}):", self.accounts.len())?;
        for a in self.accounts.iter() {
            write!(
                f,
                "  {:16} disc={} v{} {} bytes  id=",
                a.name, a.disc, a.version, a.total_size
            )?;
            write_hex(f, &a.layout_id)?;
            writeln!(f)?;
        }
        if !self.events.is_empty() {
            writeln!(f)?;
            writeln!(f, "Events ({}):", self.events.len())?;
            for e in self.events.iter() {
                writeln!(f, "  {:>2}  {:16} fields={}", e.tag, e.name, e.fields.len())?;
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Interop projection -- the public subset, under Hopper's own key names
// ---------------------------------------------------------------------------

/// An instruction of the interop subset: its name, tag, arguments and
/// accounts.
#[derive(Clone, Copy)]
pub struct CodamaInstruction {
    pub name: &'static str,
    pub discriminator: u8,
    pub args: &'static [ArgDescriptor],
    pub accounts: &'static [IdlAccountEntry],
}

/// An account type of the interop subset.
#[derive(Clone, Copy)]
pub struct CodamaAccount {
    pub name: &'static str,
    pub discriminator: u8,
    pub size: usize,
    pub fields: &'static [FieldDescriptor],
}

/// An event of the interop subset.
#[derive(Clone, Copy)]
pub struct CodamaEvent {
    pub name: &'static str,
    pub discriminator: u8,
    pub fields: &'static [FieldDescriptor],
}

/// The interop subset of a Hopper program: its instructions, account
/// types and events.
///
/// Does NOT include: internal policy logic, migration planner hints,
/// trust internals, unsafe metadata, segment roles, or manager hints.
///
/// The name is older than the format. This is not a Codama IDL, and the
/// Codama library does not read it: [`codama_idl::CodamaIdl`] writes one
/// from a manifest.
///
/// ## Layering
///
/// ```text
/// ProgramManifest = rich truth
/// ProgramIdl      = public schema
/// CodamaProjection = compatibility projection
/// ```
#[derive(Clone, Copy)]
pub struct CodamaProjection {
    /// Program name.
    pub name: &'static str,
    /// Program version.
    pub version: &'static str,
    /// Instructions (public subset).
    pub instructions: &'static [CodamaInstruction],
    /// Account types (public subset).
    pub accounts: &'static [CodamaAccount],
    /// Events (public subset).
    pub events: &'static [CodamaEvent],
}

impl CodamaProjection {
    /// Create an empty projection.
    pub const fn empty() -> Self {
        Self {
            name: "",
            version: "",
            instructions: &[],
            accounts: &[],
            events: &[],
        }
    }
}

impl fmt::Display for CodamaProjection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "Codama: {} {}", self.name, self.version)?;
        writeln!(f)?;
        writeln!(f, "Instructions ({}):", self.instructions.len())?;
        for ix in self.instructions.iter() {
            writeln!(
                f,
                "  {:>2}  {:16} args={} accounts={}",
                ix.discriminator,
                ix.name,
                ix.args.len(),
                ix.accounts.len()
            )?;
        }
        writeln!(f)?;
        writeln!(f, "Accounts ({}):", self.accounts.len())?;
        for a in self.accounts.iter() {
            writeln!(
                f,
                "  {:16} disc={} {} bytes fields={}",
                a.name,
                a.discriminator,
                a.size,
                a.fields.len()
            )?;
        }
        if !self.events.is_empty() {
            writeln!(f)?;
            writeln!(f, "Events ({}):", self.events.len())?;
            for e in self.events.iter() {
                writeln!(
                    f,
                    "  {:>2}  {:16} fields={}",
                    e.discriminator,
                    e.name,
                    e.fields.len()
                )?;
            }
        }
        Ok(())
    }
}

impl ProgramManifest {
    /// Unique context whose instruction name and ordered account roles match
    /// this instruction. Used by clients that implement optional account slots.
    pub fn instruction_context(
        &self,
        ix: &InstructionDescriptor,
    ) -> Option<&accounts::ContextDescriptor> {
        let mut matches = self
            .contexts
            .iter()
            .filter(|ctx| ctx.instructions.contains(&ix.name));
        let ctx = matches.next()?;
        (matches.next().is_none()
            && ctx
                .accounts
                .iter()
                .map(|a| a.name)
                .eq(ix.accounts.iter().map(|a| a.name)))
        .then_some(ctx)
    }

    /// This manifest with each fixed address written into its account's row.
    ///
    /// `fixed` is the instruction, the account and the address. A row that
    /// already has seeds keeps them and gets no address: an account is
    /// derived or fixed, not both. A name that matches no row is left out.
    ///
    /// The manifest export calls this with what the program's contexts
    /// report, since a compiled row cannot hold the value of a constant.
    #[doc(hidden)]
    pub fn with_account_addresses(mut self, fixed: &[(&str, &str, [u8; 32])]) -> Self {
        extern crate alloc;
        use alloc::{boxed::Box, vec::Vec};
        if fixed.is_empty() {
            return self;
        }
        let instructions: Vec<InstructionDescriptor> = self
            .instructions
            .iter()
            .map(|ix| {
                if !fixed.iter().any(|(name, ..)| *name == ix.name) {
                    return *ix;
                }
                let accounts: Vec<AccountEntry> = ix
                    .accounts
                    .iter()
                    .map(|account| {
                        let address = fixed
                            .iter()
                            .find(|(name, role, _)| *name == ix.name && *role == account.name)
                            .map(|(_, _, address)| *address);
                        match address {
                            Some(address) if account.seeds.is_empty() => AccountEntry {
                                address: Some(address),
                                ..*account
                            },
                            _ => *account,
                        }
                    })
                    .collect();
                InstructionDescriptor {
                    accounts: Box::leak(accounts.into_boxed_slice()),
                    ..*ix
                }
            })
            .collect();
        self.instructions = Box::leak(instructions.into_boxed_slice());
        self
    }

    /// This manifest with each fixed address written into its row of an
    /// account group.
    ///
    /// `fixed` is the instruction, the group field, the account of the
    /// group and the address. A name that matches no row is left out, and
    /// so is an instruction whose groups do not say what their accounts
    /// are.
    ///
    /// The manifest export calls this with what the program's groups
    /// report, for the reason [`Self::with_account_addresses`] gives. The
    /// release binding reads a group account's name and flags and not its
    /// address, so the binding is the same before and after.
    #[doc(hidden)]
    pub fn with_group_addresses(mut self, fixed: &[(&str, &str, &str, [u8; 32])]) -> Self {
        extern crate alloc;
        use alloc::{boxed::Box, vec::Vec};
        if fixed.is_empty() {
            return self;
        }
        let instructions: Vec<InstructionDescriptor> = self
            .instructions
            .iter()
            .map(|ix| {
                let Some(remaining) = ix.remaining_accounts else {
                    return *ix;
                };
                if !fixed.iter().any(|(name, ..)| *name == ix.name) {
                    return *ix;
                }
                let groups: Vec<AccountGroupDescriptor> = remaining
                    .groups
                    .iter()
                    .map(|group| {
                        let address_of = |account: &GroupAccountDescriptor| {
                            fixed
                                .iter()
                                .find(|(name, field, role, _)| {
                                    *name == ix.name
                                        && *field == group.name
                                        && *role == account.name
                                })
                                .map(|(.., address)| *address)
                        };
                        if !group
                            .accounts
                            .iter()
                            .any(|account| address_of(account).is_some())
                        {
                            return *group;
                        }
                        let accounts: Vec<GroupAccountDescriptor> = group
                            .accounts
                            .iter()
                            .map(|account| match address_of(account) {
                                Some(address) => GroupAccountDescriptor {
                                    address: Some(address),
                                    ..*account
                                },
                                None => *account,
                            })
                            .collect();
                        AccountGroupDescriptor {
                            accounts: Box::leak(accounts.into_boxed_slice()),
                            ..*group
                        }
                    })
                    .collect();
                InstructionDescriptor {
                    remaining_accounts: Some(RemainingAccountsDescriptor {
                        groups: Box::leak(groups.into_boxed_slice()),
                        ..remaining
                    }),
                    ..*ix
                }
            })
            .collect();
        self.instructions = Box::leak(instructions.into_boxed_slice());
        self
    }

    /// This manifest with the bytes of each seed written into its account's
    /// row, wherever the text there does not say what the bytes are: a
    /// constant of the program by its name, or a literal with an escape in
    /// it. The row's seeds are then all a client reads to derive the
    /// account.
    ///
    /// `seeds` is the instruction, the account, the seed's place among the
    /// account's seeds and the bytes. They are written as a byte-string
    /// literal when every language spells it the same way, and in
    /// hexadecimal otherwise, which [`classify_seed`] reads as
    /// [`SeedPart::Bytes`]. A seed whose text already says what it is keeps
    /// its text. So does one given no bytes, or more than the 32 a seed can
    /// have. A name or a place that matches nothing is left out.
    ///
    /// The release binding commits to the text the program was compiled
    /// with. A manifest this has changed is one to build instructions from,
    /// not one to compare a deployed program against.
    #[doc(hidden)]
    pub fn with_seed_bytes(mut self, seeds: &[(&str, &str, usize, &[u8])]) -> Self {
        extern crate alloc;
        use alloc::{boxed::Box, string::String, vec::Vec};
        use core::fmt::Write as _;

        fn written(bytes: &[u8]) -> &'static str {
            let plain = bytes
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || b"_-.:/ ".contains(b));
            let mut text = String::new();
            if plain {
                text.push_str("b\"");
                text.extend(bytes.iter().map(|b| char::from(*b)));
                text.push('"');
            } else {
                text.push_str("0x");
                for byte in bytes {
                    // Writing to a `String` does not fail.
                    let _ = write!(text, "{byte:02x}");
                }
            }
            Box::leak(text.into_boxed_str())
        }

        let mut changed = false;
        let instructions: Vec<InstructionDescriptor> = self
            .instructions
            .iter()
            .map(|ix| {
                if !seeds.iter().any(|(name, ..)| *name == ix.name) {
                    return *ix;
                }
                let mut moved = false;
                let accounts: Vec<AccountEntry> = ix
                    .accounts
                    .iter()
                    .map(|account| {
                        let mut rewritten = false;
                        let texts: Vec<&'static str> = account
                            .seeds
                            .iter()
                            .enumerate()
                            .map(|(place, text)| {
                                let opaque = match classify_seed(text) {
                                    SeedPart::Unknown(_) => true,
                                    SeedPart::Literal(inner) => inner.contains('\\'),
                                    _ => false,
                                };
                                let given = seeds.iter().find(|(name, role, at, bytes)| {
                                    *name == ix.name
                                        && *role == account.name
                                        && *at == place
                                        && !bytes.is_empty()
                                        && bytes.len() <= 32
                                });
                                match given {
                                    Some((.., bytes)) if opaque => {
                                        rewritten = true;
                                        written(bytes)
                                    }
                                    _ => *text,
                                }
                            })
                            .collect();
                        if !rewritten {
                            return *account;
                        }
                        moved = true;
                        AccountEntry {
                            seeds: Box::leak(texts.into_boxed_slice()),
                            ..*account
                        }
                    })
                    .collect();
                if !moved {
                    return *ix;
                }
                changed = true;
                InstructionDescriptor {
                    accounts: Box::leak(accounts.into_boxed_slice()),
                    ..*ix
                }
            })
            .collect();
        if changed {
            self.instructions = Box::leak(instructions.into_boxed_slice());
        }
        self
    }

    /// This manifest with `recipes` as its address recipes, in place of
    /// any it had. Each is copied, so the manifest holds them for good.
    ///
    /// A tool that reads a manifest document calls this with the
    /// document's `addressRecipes`. Nothing is checked here. A recipe is
    /// read where an account is placed, and one that does not hold is
    /// passed over there ([`ProgramManifest::account_placement`]).
    #[doc(hidden)]
    pub fn with_address_recipes(mut self, recipes: &[placement::AddressRecipe<'_>]) -> Self {
        extern crate alloc;
        use alloc::{boxed::Box, string::String, vec::Vec};
        use placement::{AddressRecipe, RecipeProgram, RecipeSeed};

        fn kept(text: &str) -> &'static str {
            Box::leak(String::from(text).into_boxed_str())
        }

        if recipes.is_empty() {
            self.address_recipes = &[];
            return self;
        }
        let copied: Vec<AddressRecipe<'static>> = recipes
            .iter()
            .map(|recipe| {
                let seeds: Vec<RecipeSeed<'static>> = recipe
                    .seeds
                    .iter()
                    .map(|seed| match *seed {
                        RecipeSeed::Bytes(bytes) => {
                            RecipeSeed::Bytes(Box::leak(Vec::from(bytes).into_boxed_slice()))
                        }
                        RecipeSeed::Address(address) => RecipeSeed::Address(address),
                        RecipeSeed::Account(name) => RecipeSeed::Account(kept(name)),
                        RecipeSeed::Integer {
                            argument,
                            bits,
                            signed,
                            big_endian,
                        } => RecipeSeed::Integer {
                            argument,
                            bits,
                            signed,
                            big_endian,
                        },
                    })
                    .collect();
                AddressRecipe {
                    instruction: kept(recipe.instruction),
                    account: kept(recipe.account),
                    program: match recipe.program {
                        RecipeProgram::Executing => RecipeProgram::Executing,
                        RecipeProgram::Address(address) => RecipeProgram::Address(address),
                        RecipeProgram::Account(name) => RecipeProgram::Account(kept(name)),
                    },
                    seeds: Box::leak(seeds.into_boxed_slice()),
                }
            })
            .collect();
        self.address_recipes = Box::leak(copied.into_boxed_slice());
        self
    }

    /// Create an empty program manifest.
    pub const fn empty() -> Self {
        Self {
            name: "",
            version: "",
            description: "",
            layouts: &[],
            layout_metadata: &[],
            instructions: &[],
            events: &[],
            policies: &[],
            compatibility_pairs: &[],
            tooling_hints: &[],
            contexts: &[],
            errors: &[],
            address_recipes: &[],
        }
    }

    /// Number of layouts.
    pub const fn layout_count(&self) -> usize {
        self.layouts.len()
    }

    /// Number of instructions.
    pub const fn instruction_count(&self) -> usize {
        self.instructions.len()
    }

    /// Find a layout by discriminator.
    pub fn find_layout_by_disc(&self, disc: u8) -> Option<&LayoutManifest> {
        let mut i = 0;
        while i < self.layouts.len() {
            if self.layouts[i].disc == disc {
                return Some(&self.layouts[i]);
            }
            i += 1;
        }
        None
    }

    /// Find a layout by layout_id fingerprint.
    pub fn find_layout_by_id(&self, layout_id: &[u8; 8]) -> Option<&LayoutManifest> {
        let mut i = 0;
        while i < self.layouts.len() {
            if self.layouts[i].layout_id == *layout_id {
                return Some(&self.layouts[i]);
            }
            i += 1;
        }
        None
    }

    /// Find a layout that matches the given account data header.
    pub fn identify_from_data(&self, data: &[u8]) -> Option<&LayoutManifest> {
        if let Some((_, m)) = identify_account(data, self.layouts) {
            return Some(m);
        }
        let header = decode_header(data)?;
        // Try layout_id match first (strongest)
        if let Some(m) = self.find_layout_by_id(&header.layout_id) {
            return (!m.has_tag9() && !m.has_tag0()).then_some(m);
        }
        // Layouts that declare seeds all carry one discriminator, so the
        // byte names one only when a single layout here has it. Their
        // fingerprints named them in the match above.
        if header.disc == SEEDED_DISC {
            let mut only: Option<&LayoutManifest> = None;
            let mut i = 0;
            while i < self.layouts.len() {
                if self.layouts[i].disc == SEEDED_DISC {
                    if only.is_some() {
                        return None;
                    }
                    only = Some(&self.layouts[i]);
                }
                i += 1;
            }
            return only.filter(|m| !m.has_tag9() && !m.has_tag0());
        }
        // Fall back to disc match
        self.find_layout_by_disc(header.disc)
            .filter(|m| !m.has_tag9() && !m.has_tag0())
    }

    /// Find an instruction by tag.
    pub fn find_instruction(&self, tag: u8) -> Option<&InstructionDescriptor> {
        let mut i = 0;
        while i < self.instructions.len() {
            if self.instructions[i].tag == tag {
                return Some(&self.instructions[i]);
            }
            i += 1;
        }
        None
    }

    /// Find a policy by name.
    pub fn find_policy(&self, name: &str) -> Option<&PolicyDescriptor> {
        let mut i = 0;
        while i < self.policies.len() {
            if self.policies[i].name == name {
                return Some(&self.policies[i]);
            }
            i += 1;
        }
        None
    }

    /// Find extended layout metadata by layout name.
    pub fn find_layout_metadata(&self, name: &str) -> Option<&LayoutMetadata> {
        let mut i = 0;
        while i < self.layout_metadata.len() {
            if const_str_eq(self.layout_metadata[i].name, name) {
                return Some(&self.layout_metadata[i]);
            }
            i += 1;
        }
        None
    }

    /// Find context metadata by instruction/context name.
    pub fn find_context(&self, name: &str) -> Option<&crate::accounts::ContextDescriptor> {
        let mut i = 0;
        while i < self.contexts.len() {
            if const_str_eq(self.contexts[i].name, name) {
                return Some(&self.contexts[i]);
            }
            i += 1;
        }
        None
    }

    /// Find a compatibility pair for an upgrade path.
    pub fn find_compat_pair(
        &self,
        from_name: &str,
        from_ver: u8,
        to_name: &str,
        to_ver: u8,
    ) -> Option<&CompatibilityPair> {
        let mut i = 0;
        while i < self.compatibility_pairs.len() {
            let cp = &self.compatibility_pairs[i];
            if const_str_eq(cp.from_layout, from_name)
                && cp.from_version == from_ver
                && const_str_eq(cp.to_layout, to_name)
                && cp.to_version == to_ver
            {
                return Some(cp);
            }
            i += 1;
        }
        None
    }
}

impl fmt::Display for ProgramManifest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "Program: {} {}", self.name, self.version)?;
        if !self.description.is_empty() {
            writeln!(f, "  {}", self.description)?;
        }
        writeln!(f)?;

        writeln!(f, "Layouts ({}):", self.layouts.len())?;
        for m in self.layouts.iter() {
            write!(
                f,
                "  {:16} v{}  disc={}  {} bytes  fingerprint=",
                m.name, m.version, m.disc, m.total_size
            )?;
            write_hex(f, &m.layout_id)?;
            // Show extended metadata if available
            if let Some(meta) = self.find_layout_metadata(m.name) {
                if !meta.trust_profile.is_empty() {
                    write!(f, "  trust={}", meta.trust_profile)?;
                }
                if meta.append_safe {
                    write!(f, "  append-safe")?;
                }
                if meta.migration_required {
                    write!(f, "  migration-required")?;
                }
            }
            writeln!(f)?;
        }
        writeln!(f)?;

        writeln!(f, "Instructions ({}):", self.instructions.len())?;
        for ix in self.instructions.iter() {
            write!(
                f,
                "  {:>2}  {:16} accounts={}",
                ix.tag,
                ix.name,
                ix.accounts.len()
            )?;
            if !ix.capabilities.is_empty() {
                write!(f, "  caps=")?;
                for (j, c) in ix.capabilities.iter().enumerate() {
                    if j > 0 {
                        write!(f, ",")?;
                    }
                    write!(f, "{}", c)?;
                }
            }
            if ix.receipt_expected {
                write!(f, "  receipt=yes")?;
            }
            if let Some(ctx) = self.find_context(ix.name) {
                write!(
                    f,
                    "  resolvers={} effects={}",
                    ctx.resolver_count(),
                    ctx.effect_count()
                )?;
            }
            writeln!(f)?;
        }
        writeln!(f)?;

        if !self.policies.is_empty() {
            writeln!(f, "Policies ({}):", self.policies.len())?;
            for p in self.policies.iter() {
                write!(f, "  {:24}", p.name)?;
                for (j, r) in p.requirements.iter().enumerate() {
                    if j > 0 {
                        write!(f, " + ")?;
                    }
                    write!(f, "{}", r)?;
                }
                if !p.receipt_profile.is_empty() {
                    write!(f, "  receipt={}", p.receipt_profile)?;
                }
                writeln!(f)?;
            }
            writeln!(f)?;
        }

        if !self.events.is_empty() {
            writeln!(f, "Events ({}):", self.events.len())?;
            for e in self.events.iter() {
                writeln!(f, "  {:>2}  {:16} fields={}", e.tag, e.name, e.fields.len())?;
            }
            writeln!(f)?;
        }

        if !self.compatibility_pairs.is_empty() {
            writeln!(f, "Compatibility ({}):", self.compatibility_pairs.len())?;
            for cp in self.compatibility_pairs.iter() {
                writeln!(
                    f,
                    "  {} v{} -> {} v{}  {}{}",
                    cp.from_layout,
                    cp.from_version,
                    cp.to_layout,
                    cp.to_version,
                    cp.policy,
                    if cp.backward_readable {
                        "  backward-readable"
                    } else {
                        ""
                    },
                )?;
            }
        }

        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Field-Level Account Decoder
// ---------------------------------------------------------------------------

/// A decoded field value from account data.
pub struct DecodedField<'a> {
    /// Field name.
    pub name: &'a str,
    /// Canonical type.
    pub canonical_type: &'a str,
    /// Raw bytes of this field.
    pub raw: &'a [u8],
    /// Offset in account data.
    pub offset: u16,
    /// Size in bytes.
    pub size: u16,
}

impl<'a> DecodedField<'a> {
    /// Format the field value as a human-readable string.
    ///
    /// Recognizes common Hopper wire types and formats them appropriately.
    pub fn format_value(&self, buf: &mut [u8]) -> usize {
        match self.canonical_type {
            "WireU64" | "LeU64" if self.raw.len() >= 8 => {
                let v = u64::from_le_bytes([
                    self.raw[0],
                    self.raw[1],
                    self.raw[2],
                    self.raw[3],
                    self.raw[4],
                    self.raw[5],
                    self.raw[6],
                    self.raw[7],
                ]);
                format_u64(v, buf)
            }
            "WireU32" | "LeU32" if self.raw.len() >= 4 => {
                let v =
                    u32::from_le_bytes([self.raw[0], self.raw[1], self.raw[2], self.raw[3]]) as u64;
                format_u64(v, buf)
            }
            "WireU16" | "LeU16" if self.raw.len() >= 2 => {
                let v = u16::from_le_bytes([self.raw[0], self.raw[1]]) as u64;
                format_u64(v, buf)
            }
            "WireBool" | "LeBool" if !self.raw.is_empty() => {
                if self.raw[0] != 0 {
                    let len = 4usize.min(buf.len());
                    buf[..len].copy_from_slice(&b"true"[..len]);
                    len
                } else {
                    let len = 5usize.min(buf.len());
                    buf[..len].copy_from_slice(&b"false"[..len]);
                    len
                }
            }
            "u8" if self.raw.len() == 1 => format_u64(self.raw[0] as u64, buf),
            _ if self.size == 32 => {
                // Likely an address/pubkey -- show as hex
                format_hex_truncated(self.raw, buf)
            }
            _ => format_hex_truncated(self.raw, buf),
        }
    }
}

/// Decode all fields of an account against a layout manifest.
///
/// Returns the number of fields decoded (up to N).
pub fn decode_account_fields<'a, const N: usize>(
    data: &'a [u8],
    manifest: &'a LayoutManifest,
) -> (usize, [Option<DecodedField<'a>>; N]) {
    let mut fields: [Option<DecodedField<'a>>; N] = [const { None }; N];
    let count = manifest.field_count.min(N);
    let mut i = 0;
    while i < count {
        let fd = &manifest.fields[i];
        let start = fd.offset as usize;
        let end = start + fd.size as usize;
        if end <= data.len() {
            fields[i] = Some(DecodedField {
                name: fd.name,
                // What the value is read as, so a field behind an alias
                // is formatted as the number or address it holds.
                canonical_type: fd.value_type(),
                raw: &data[start..end],
                offset: fd.offset,
                size: fd.size,
            });
        }
        i += 1;
    }
    (count, fields)
}

/// Format a u64 as decimal into a byte buffer. Returns bytes written.
fn format_u64(mut v: u64, buf: &mut [u8]) -> usize {
    if v == 0 {
        if !buf.is_empty() {
            buf[0] = b'0';
            return 1;
        }
        return 0;
    }
    // Write digits in reverse
    let mut tmp = [0u8; 20];
    let mut pos = 0;
    while v > 0 && pos < 20 {
        tmp[pos] = b'0' + (v % 10) as u8;
        v /= 10;
        pos += 1;
    }
    let len = pos.min(buf.len());
    let mut i = 0;
    while i < len {
        buf[i] = tmp[pos - 1 - i];
        i += 1;
    }
    len
}

/// Format bytes as hex, truncated to fit buffer. Shows first 8 + "..." if long.
fn format_hex_truncated(bytes: &[u8], buf: &mut [u8]) -> usize {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let max_bytes = if bytes.len() > 8 { 8 } else { bytes.len() };
    let mut pos = 0;
    // "0x" prefix
    if buf.len() >= 2 {
        buf[0] = b'0';
        buf[1] = b'x';
        pos = 2;
    }
    let mut i = 0;
    while i < max_bytes && pos + 1 < buf.len() {
        buf[pos] = HEX[(bytes[i] >> 4) as usize];
        buf[pos + 1] = HEX[(bytes[i] & 0xf) as usize];
        pos += 2;
        i += 1;
    }
    if bytes.len() > 8 && pos + 3 <= buf.len() {
        buf[pos] = b'.';
        buf[pos + 1] = b'.';
        buf[pos + 2] = b'.';
        pos += 3;
    }
    pos
}

// ---------------------------------------------------------------------------
// On-Chain Schema Pointer
// ---------------------------------------------------------------------------

/// On-chain account that points to a Hopper program's schema.
///
/// Stored at PDA `["hopper-schema", program_id]`. Contains hashes of
/// the manifest, IDL, and Codama projection, plus a URI to fetch the
/// full manifest. See `docs/ONCHAIN_SCHEMA_PUBLICATION.md`.
///
/// ## Wire layout (294 bytes payload + 16 bytes header = 310 bytes)
///
/// ```text
/// [0..16]    Hopper header (disc=255, ver=1)
/// [16..18]   schema_version   u16 LE
/// [18..20]   pointer_flags    u16 LE
/// [20..52]   manifest_hash    [u8; 32]
/// [52..84]   idl_hash         [u8; 32]
/// [84..116]  codama_hash      [u8; 32]
/// [116..118] uri_len          u16 LE
/// [118..310] uri              [u8; 192]
/// ```
#[repr(C)]
#[derive(Clone, Copy)]
pub struct HopperSchemaPointer {
    /// Schema format version (currently 1).
    pub schema_version: u16,
    /// Feature flags (HAS_MANIFEST, HAS_IDL, HAS_CODAMA, HAS_URI, ...).
    pub pointer_flags: u16,
    /// SHA-256 of the manifest JSON.
    pub manifest_hash: [u8; 32],
    /// SHA-256 of the IDL JSON.
    pub idl_hash: [u8; 32],
    /// SHA-256 of the Codama projection JSON.
    pub codama_hash: [u8; 32],
    /// Length of the URI string (0..192).
    pub uri_len: u16,
    /// UTF-8 URI pointing to the manifest (padded with zeros).
    pub uri: [u8; 192],
}

impl HopperSchemaPointer {
    /// Reserved discriminator for schema pointer accounts.
    pub const DISC: u8 = 255;

    /// Total payload size (excluding Hopper header).
    pub const PAYLOAD_LEN: usize = 2 + 2 + 32 + 32 + 32 + 2 + 192; // 294

    /// Total account size including Hopper header.
    pub const ACCOUNT_LEN: usize = HEADER_LEN + Self::PAYLOAD_LEN; // 310

    /// PDA seed prefix.
    pub const PDA_SEED: &'static [u8] = b"hopper-schema";

    // Flag bits
    pub const FLAG_HAS_MANIFEST: u16 = 0x0001;
    pub const FLAG_HAS_IDL: u16 = 0x0002;
    pub const FLAG_HAS_CODAMA: u16 = 0x0004;
    pub const FLAG_HAS_URI: u16 = 0x0008;
    pub const FLAG_URI_IS_IPFS: u16 = 0x0010;
    pub const FLAG_URI_IS_ARWEAVE: u16 = 0x0020;

    /// Get the URI as a string slice.
    pub fn uri_str(&self) -> &str {
        let len = (self.uri_len as usize).min(192);
        // SAFETY: We validate UTF-8 at read time.
        core::str::from_utf8(&self.uri[..len]).unwrap_or("")
    }

    /// Check if a specific flag is set.
    #[inline(always)]
    pub fn has_flag(&self, flag: u16) -> bool {
        self.pointer_flags & flag != 0
    }
}

// ---------------------------------------------------------------------------
// Semantic Lint Engine -- catch suspicious state patterns at build time
// ---------------------------------------------------------------------------

/// A semantic lint warning produced by analyzing field intents, mutation
/// classes, and policy against a layout manifest.
#[derive(Clone, Copy, Debug)]
pub struct SemanticLint {
    /// Lint severity.
    pub severity: LintSeverity,
    /// Short machine-readable code.
    pub code: &'static str,
    /// Human-readable warning message.
    pub message: &'static str,
    /// Field name involved (empty if layout-wide).
    pub field: &'static str,
}

/// Lint severity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum LintSeverity {
    /// Informational note.
    Info = 0,
    /// Potential issue worth reviewing.
    Warning = 1,
    /// Likely correctness or security issue.
    Error = 2,
}

impl LintSeverity {
    /// Human-readable label.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

/// Run semantic lints against a layout manifest and its behavior.
///
/// Returns the number of lint warnings produced (up to N).
pub fn lint_layout<const N: usize>(
    manifest: &LayoutManifest,
    behavior: &LayoutBehavior,
) -> (usize, [SemanticLint; N]) {
    let mut lints = [SemanticLint {
        severity: LintSeverity::Info,
        code: "",
        message: "",
        field: "",
    }; N];
    let mut count = 0usize;

    let mut i = 0;
    while i < manifest.field_count {
        let field = &manifest.fields[i];

        // Authority field mutated without signer requirement
        if field.intent.is_authority_sensitive()
            && behavior.mutation_class.is_mutating()
            && !behavior.requires_signer
            && count < N
        {
            lints[count] = SemanticLint {
                severity: LintSeverity::Error,
                code: "E001",
                message: "Authority-sensitive field in mutable layout without signer requirement",
                field: field.name,
            };
            count += 1;
        }

        // Financial field mutated without financial mutation class
        if field.intent.is_monetary()
            && behavior.mutation_class.is_mutating()
            && !matches!(behavior.mutation_class, MutationClass::Financial)
            && count < N
        {
            lints[count] = SemanticLint {
                severity: LintSeverity::Warning,
                code: "W001",
                message: "Monetary field in layout without financial mutation class",
                field: field.name,
            };
            count += 1;
        }

        // Init-only field (PDA seed, bump) in a layout that isn't read-only
        if field.intent.is_init_only()
            && behavior.mutation_class.is_mutating()
            && !matches!(behavior.mutation_class, MutationClass::AppendOnly)
            && count < N
        {
            lints[count] = SemanticLint {
                    severity: LintSeverity::Warning,
                    code: "W002",
                    message: "Init-only field (PDA seed or bump) in mutable layout. Consider making read-only or append-only.",
                    field: field.name,
                };
            count += 1;
        }

        i += 1;
    }

    // Layout-wide lints

    // Mutable layout with no signer
    if behavior.mutation_class.is_mutating() && !behavior.requires_signer && count < N {
        lints[count] = SemanticLint {
            severity: LintSeverity::Warning,
            code: "W003",
            message: "Mutable layout does not require signer. Verify this is intentional.",
            field: "",
        };
        count += 1;
    }

    // Financial impact without balance tracking
    if behavior.affects_balance {
        let mut has_balance = false;
        let mut j = 0;
        while j < manifest.field_count {
            if manifest.fields[j].intent.is_monetary() {
                has_balance = true;
            }
            j += 1;
        }
        if !has_balance && count < N {
            lints[count] = SemanticLint {
                severity: LintSeverity::Warning,
                code: "W004",
                message: "Layout behavior declares affects_balance but no monetary fields found",
                field: "",
            };
            count += 1;
        }
    }

    (count, lints)
}

/// Run policy-aware semantic lints.
///
/// Complements `lint_layout` with cross-cutting checks between layout
/// behavior and policy classification. Call after `lint_layout` and merge
/// the results.
#[cfg(feature = "policy")]
pub fn lint_policy<const N: usize>(
    behavior: &LayoutBehavior,
    policy: hopper_core::policy::PolicyClass,
) -> (usize, [SemanticLint; N]) {
    let mut lints = [SemanticLint {
        severity: LintSeverity::Info,
        code: "",
        message: "",
        field: "",
    }; N];
    let mut count = 0usize;

    // Financial mutation class without financial policy class
    if matches!(behavior.mutation_class, MutationClass::Financial)
        && !matches!(policy, hopper_core::policy::PolicyClass::Financial)
        && count < N
    {
        lints[count] = SemanticLint {
            severity: LintSeverity::Warning,
            code: "W005",
            message: "Financial mutation class but policy class is not Financial",
            field: "",
        };
        count += 1;
    }

    // Financial policy class without financial mutation class
    if matches!(policy, hopper_core::policy::PolicyClass::Financial)
        && !matches!(behavior.mutation_class, MutationClass::Financial)
        && count < N
    {
        lints[count] = SemanticLint {
            severity: LintSeverity::Warning,
            code: "W006",
            message: "Financial policy class but mutation class is not Financial",
            field: "",
        };
        count += 1;
    }

    (count, lints)
}

impl fmt::Display for SemanticLint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "[{}] {}: {}",
            self.severity.name(),
            self.code,
            self.message
        )?;
        if !self.field.is_empty() {
            write!(f, " (field: {})", self.field)?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Protocol Operating Profile -- machine-readable program behavior map
// ---------------------------------------------------------------------------

/// A machine-readable summary of a program's operational characteristics.
///
/// Generated from a `ProgramManifest` to give auditors, dashboards, explorers,
/// and operator tools a meaningful map of how the program behaves.
pub struct OperatingProfile {
    /// Fields classified as financial (balance, supply, basis_points).
    pub financial_fields: [&'static str; 16],
    /// Number of valid financial field entries.
    pub financial_count: u8,
    /// Fields classified as authority surfaces (authority, owner, delegate).
    pub authority_surfaces: [&'static str; 16],
    /// Number of valid authority surface entries.
    pub authority_count: u8,
    /// Segments that are append-only.
    pub append_only_segments: [&'static str; 8],
    /// Number of valid append-only segment entries.
    pub append_only_count: u8,
    /// Segments sensitive to migration.
    pub migration_sensitive: [&'static str; 8],
    /// Number of valid migration-sensitive entries.
    pub migration_sensitive_count: u8,
    /// Layout stability grades per layout.
    pub stability_grades: [(&'static str, LayoutStabilityGrade); 8],
    /// Number of valid stability grade entries.
    pub stability_count: u8,
    /// Whether the program has any financial operations.
    pub has_financial_ops: bool,
    /// Whether the program has any CPI-invoking instructions.
    pub has_cpi_ops: bool,
    /// Whether the program has migration paths defined.
    pub has_migration_paths: bool,
    /// Whether the program emits receipts.
    pub has_receipts: bool,
}

impl OperatingProfile {
    /// Generate an operating profile from a program manifest.
    pub fn from_manifest(manifest: &ProgramManifest) -> Self {
        let mut profile = Self {
            financial_fields: [""; 16],
            financial_count: 0,
            authority_surfaces: [""; 16],
            authority_count: 0,
            append_only_segments: [""; 8],
            append_only_count: 0,
            migration_sensitive: [""; 8],
            migration_sensitive_count: 0,
            stability_grades: [("", LayoutStabilityGrade::Stable); 8],
            stability_count: 0,
            has_financial_ops: false,
            has_cpi_ops: false,
            has_migration_paths: !manifest.compatibility_pairs.is_empty(),
            has_receipts: false,
        };

        // Scan layouts for field intents
        let mut li = 0;
        while li < manifest.layouts.len() {
            let layout = &manifest.layouts[li];

            // Stability grade
            if (profile.stability_count as usize) < 8 {
                profile.stability_grades[profile.stability_count as usize] =
                    (layout.name, LayoutStabilityGrade::compute(layout));
                profile.stability_count += 1;
            }

            let mut fi = 0;
            while fi < layout.field_count {
                let field = &layout.fields[fi];
                if field.intent.is_monetary() && (profile.financial_count as usize) < 16 {
                    profile.financial_fields[profile.financial_count as usize] = field.name;
                    profile.financial_count += 1;
                }
                if field.intent.is_authority_sensitive() && (profile.authority_count as usize) < 16
                {
                    profile.authority_surfaces[profile.authority_count as usize] = field.name;
                    profile.authority_count += 1;
                }
                fi += 1;
            }
            li += 1;
        }

        // Scan layout metadata for segment info
        let mut mi = 0;
        while mi < manifest.layout_metadata.len() {
            let meta = &manifest.layout_metadata[mi];
            let mut si = 0;
            while si < meta.segment_roles.len() {
                let role_name = meta.segment_roles[si];
                if (const_str_eq(role_name, "Journal") || const_str_eq(role_name, "Audit"))
                    && (profile.append_only_count as usize) < 8
                {
                    profile.append_only_segments[profile.append_only_count as usize] = role_name;
                    profile.append_only_count += 1;
                }
                if const_str_eq(role_name, "Core")
                    && (profile.migration_sensitive_count as usize) < 8
                {
                    profile.migration_sensitive[profile.migration_sensitive_count as usize] =
                        meta.name;
                    profile.migration_sensitive_count += 1;
                }
                si += 1;
            }
            mi += 1;
        }

        // Scan instructions for capabilities
        let mut ii = 0;
        while ii < manifest.instructions.len() {
            let ix = &manifest.instructions[ii];
            if ix.receipt_expected {
                profile.has_receipts = true;
            }
            let mut ci = 0;
            while ci < ix.capabilities.len() {
                if const_str_eq(ix.capabilities[ci], "MutatesTreasury") {
                    profile.has_financial_ops = true;
                }
                if const_str_eq(ix.capabilities[ci], "ExternalCall") {
                    profile.has_cpi_ops = true;
                }
                ci += 1;
            }
            ii += 1;
        }

        profile
    }
}

impl fmt::Display for OperatingProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "Operating Profile:")?;

        if self.financial_count > 0 {
            write!(f, "  Financial fields:")?;
            let mut i = 0;
            while i < self.financial_count as usize {
                write!(f, " {}", self.financial_fields[i])?;
                i += 1;
            }
            writeln!(f)?;
        }

        if self.authority_count > 0 {
            write!(f, "  Authority surfaces:")?;
            let mut i = 0;
            while i < self.authority_count as usize {
                write!(f, " {}", self.authority_surfaces[i])?;
                i += 1;
            }
            writeln!(f)?;
        }

        if self.append_only_count > 0 {
            write!(f, "  Append-only segments:")?;
            let mut i = 0;
            while i < self.append_only_count as usize {
                write!(f, " {}", self.append_only_segments[i])?;
                i += 1;
            }
            writeln!(f)?;
        }

        if self.stability_count > 0 {
            writeln!(f, "  Stability grades:")?;
            let mut i = 0;
            while i < self.stability_count as usize {
                let (name, grade) = self.stability_grades[i];
                writeln!(f, "    {}: {}", name, grade.name())?;
                i += 1;
            }
        }

        write!(f, "  Features:")?;
        if self.has_financial_ops {
            write!(f, " financial")?;
        }
        if self.has_cpi_ops {
            write!(f, " cpi")?;
        }
        if self.has_migration_paths {
            write!(f, " migration")?;
        }
        if self.has_receipts {
            write!(f, " receipts")?;
        }
        writeln!(f)?;

        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Expanded IDL -- policies, compat, receipts, segments, field intents
// ---------------------------------------------------------------------------

/// Extended IDL with full Hopper-native sections.
///
/// This is the **complete** program schema for Hopper-aware tools. It extends
/// `ProgramIdl` with policies, compatibility, receipts, segments, field intents,
/// and an operating profile.
pub struct HopperIdl {
    /// Base IDL (instructions, accounts, events).
    pub base: ProgramIdl,
    /// Policy descriptors.
    pub policies: &'static [PolicyDescriptor],
    /// Known upgrade paths.
    pub compatibility: &'static [CompatibilityPair],
    /// Receipt profiles keyed by name.
    pub receipt_profiles: &'static [ReceiptProfile],
    /// Segment metadata.
    pub segment_metadata: &'static [IdlSegmentDescriptor],
    /// Context (instruction account struct) descriptors.
    pub contexts: &'static [crate::accounts::ContextDescriptor],
}

/// A receipt profile describing what a receipt for a given mutation type looks like.
#[derive(Clone, Copy)]
pub struct ReceiptProfile {
    /// Profile name (e.g. "default-mutation", "treasury-write").
    pub name: &'static str,
    /// Expected phase.
    pub expected_phase: &'static str,
    /// Whether balance changes are expected.
    pub expects_balance_change: bool,
    /// Whether authority changes are expected.
    pub expects_authority_change: bool,
    /// Whether journal appends are expected.
    pub expects_journal_append: bool,
    /// Minimum expected changed fields.
    pub min_changed_fields: u8,
}

impl fmt::Display for ReceiptProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}(phase={}", self.name, self.expected_phase)?;
        if self.expects_balance_change {
            write!(f, " balance")?;
        }
        if self.expects_authority_change {
            write!(f, " authority")?;
        }
        if self.expects_journal_append {
            write!(f, " journal")?;
        }
        if self.min_changed_fields > 0 {
            write!(f, " min_fields={}", self.min_changed_fields)?;
        }
        write!(f, ")")
    }
}

/// Segment metadata for inclusion in the IDL.
#[derive(Clone, Copy)]
pub struct IdlSegmentDescriptor {
    /// Segment name.
    pub name: &'static str,
    /// Role name (Core, Extension, Journal, etc.).
    pub role: &'static str,
    /// Whether the segment is append-only.
    pub append_only: bool,
    /// Whether the segment is rebuildable from other data.
    pub rebuildable: bool,
    /// Whether the segment must survive migration.
    pub must_preserve: bool,
}

impl fmt::Display for IdlSegmentDescriptor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}(role={}", self.name, self.role)?;
        if self.append_only {
            write!(f, " append-only")?;
        }
        if self.rebuildable {
            write!(f, " rebuildable")?;
        }
        if self.must_preserve {
            write!(f, " must-preserve")?;
        }
        write!(f, ")")
    }
}

impl HopperIdl {
    /// Create an empty extended IDL.
    pub const fn empty() -> Self {
        Self {
            base: ProgramIdl::empty(),
            policies: &[],
            compatibility: &[],
            receipt_profiles: &[],
            segment_metadata: &[],
            contexts: &[],
        }
    }
}

impl fmt::Display for HopperIdl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.base)?;

        if !self.policies.is_empty() {
            writeln!(f)?;
            writeln!(f, "Policies ({}):", self.policies.len())?;
            for p in self.policies.iter() {
                write!(f, "  {:24}", p.name)?;
                for (j, r) in p.requirements.iter().enumerate() {
                    if j > 0 {
                        write!(f, " + ")?;
                    }
                    write!(f, "{}", r)?;
                }
                writeln!(f)?;
            }
        }

        if !self.compatibility.is_empty() {
            writeln!(f)?;
            writeln!(f, "Compatibility ({}):", self.compatibility.len())?;
            for cp in self.compatibility.iter() {
                writeln!(
                    f,
                    "  {} v{} -> {} v{}  {}",
                    cp.from_layout, cp.from_version, cp.to_layout, cp.to_version, cp.policy,
                )?;
            }
        }

        if !self.receipt_profiles.is_empty() {
            writeln!(f)?;
            writeln!(f, "Receipt Profiles ({}):", self.receipt_profiles.len())?;
            for rp in self.receipt_profiles.iter() {
                writeln!(
                    f,
                    "  {:24} phase={} balance={} authority={} journal={}",
                    rp.name,
                    rp.expected_phase,
                    rp.expects_balance_change,
                    rp.expects_authority_change,
                    rp.expects_journal_append,
                )?;
            }
        }

        if !self.segment_metadata.is_empty() {
            writeln!(f)?;
            writeln!(f, "Segments ({}):", self.segment_metadata.len())?;
            for s in self.segment_metadata.iter() {
                write!(f, "  {:16} role={}", s.name, s.role)?;
                if s.append_only {
                    write!(f, " append-only")?;
                }
                if s.rebuildable {
                    write!(f, " rebuildable")?;
                }
                if s.must_preserve {
                    write!(f, " must-preserve")?;
                }
                writeln!(f)?;
            }
        }

        if !self.contexts.is_empty() {
            writeln!(f)?;
            writeln!(f, "Contexts ({}):", self.contexts.len())?;
            for ctx in self.contexts.iter() {
                write!(f, "  {}", ctx)?;
            }
        }

        Ok(())
    }
}

// ═══════════════════════════════════════════════════════════════════════
//  SchemaExport -- bridge from LayoutContract + FieldMap to schema
// ═══════════════════════════════════════════════════════════════════════

/// Minimal manager-readable metadata for a Hopper layout.
#[derive(Clone, Copy, Debug)]
pub struct ManagerMetadata {
    /// Runtime header/layout identity.
    pub layout: LayoutInfo,
    /// Field-level wire map.
    pub fields: &'static [FieldInfo],
}

/// Unified schema payload tying runtime identity to rich manifest metadata.
#[derive(Clone, Copy, Debug)]
pub struct SchemaBundle {
    pub manager: ManagerMetadata,
    pub manifest: LayoutManifest,
}

/// Trait for layout types that can export their full schema information.
///
/// This creates a single source of truth linking runtime layout contracts
/// (discriminator, version, layout_id, size) with field-level metadata
/// (names, offsets, sizes). The exported information powers:
///
/// - Manager metadata (on-chain or off-chain program inspection)
/// - IDL generation (Codama, Hopper IDL, client SDKs)
/// - Schema diff and migration safety checking
/// - Client code generation with typed field access
///
/// Implementors provide both a runtime-facing view (`layout_info`, `field_map`)
/// and a higher-level schema manifest for richer tooling.
pub trait SchemaExport: LayoutContract {
    /// Runtime header/layout identity.
    #[inline(always)]
    fn layout_info() -> LayoutInfo {
        <Self as LayoutContract>::layout_info_static()
    }

    /// Field-level wire map used by manager and client tooling.
    #[inline(always)]
    fn field_map() -> &'static [FieldInfo] {
        <Self as LayoutContract>::fields()
    }

    /// Combined runtime metadata payload for manager-facing inspection.
    #[inline(always)]
    fn manager_metadata() -> ManagerMetadata {
        ManagerMetadata {
            layout: Self::layout_info(),
            fields: Self::field_map(),
        }
    }

    /// Combined runtime and manifest metadata payload.
    #[inline(always)]
    fn schema_bundle() -> SchemaBundle {
        SchemaBundle {
            manager: Self::manager_metadata(),
            manifest: Self::layout_manifest(),
        }
    }

    /// Rich schema manifest for diffing, linting, and client generation.
    fn layout_manifest() -> LayoutManifest;

    /// An [`AccountDescriptor`] projection for this headered layout, derived
    /// from its manifest. The actual typed loader validates the independently
    /// macro-generated `LayoutContract`; it does not consume this descriptor.
    #[inline]
    fn descriptor() -> AccountDescriptor {
        let m = Self::layout_manifest();
        let body_size = (m.total_size as u32).saturating_sub(m.header_len() as u32);
        let descriptor =
            AccountDescriptor::headered(m.name, m.disc, m.version as u16, body_size, m.layout_id);
        // A dynamic tail changes the cost profile (realloc growth risk) and
        // the loaded-data-size recommendation (tail headroom); the manifest
        // carries the flag, so the projection must too.
        if m.has_tag0() {
            if m.kept_bump_offset().is_some() {
                descriptor.with_tag0().with_final_tag().with_kept_bump()
            } else if m.final_tag().is_some() {
                descriptor.with_tag0().with_final_tag()
            } else {
                descriptor.with_tag0()
            }
        } else if m.has_tag9() {
            descriptor.with_tag9()
        } else if m.has_packed_epoch() {
            descriptor.with_packed_epoch()
        } else if m.has_epoch8() {
            descriptor.with_epoch8()
        } else if m.has_epoch16() {
            descriptor.with_epoch16()
        } else if m.has_dynamic_tail {
            descriptor.with_dynamic_tail()
        } else {
            descriptor
        }
    }

    /// Optional off-chain metadata for this layout: the descriptor projection,
    /// the separately supplied field wire map, and a loaded-data-size
    /// recommendation. This is an emitter building block, not currently the
    /// primary CLI/client-generator path. Serialize with
    /// [`codama::DescriptorMetadataJson`].
    #[inline]
    fn descriptor_metadata() -> DescriptorMetadata {
        DescriptorMetadata::from_descriptor(&Self::descriptor(), Self::layout_manifest().fields)
    }
}

/// Bridge from a live `AccountView` to the schema bundle of a concrete layout type.
pub trait AccountSchemaExt {
    /// Return manager metadata if the account header matches `T`.
    fn manager_metadata_for<T: SchemaExport>(&self) -> Option<ManagerMetadata>;

    /// Return the full schema bundle if the account header matches `T`.
    fn schema_bundle_for<T: SchemaExport>(&self) -> Option<SchemaBundle>;
}

impl<'info> AccountSchemaExt for AccountView<'info> {
    #[inline]
    fn manager_metadata_for<T: SchemaExport>(&self) -> Option<ManagerMetadata> {
        let info = self.layout_info()?;
        if info.matches::<T>() {
            Some(T::manager_metadata())
        } else {
            None
        }
    }

    #[inline]
    fn schema_bundle_for<T: SchemaExport>(&self) -> Option<SchemaBundle> {
        let info = self.layout_info()?;
        if info.matches::<T>() {
            Some(T::schema_bundle())
        } else {
            None
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════
//  Descriptor metadata -- off-chain decode record
// ═══════════════════════════════════════════════════════════════════════

// Descriptor types live in `hopper_core::manifest`. Re-export the pieces
// available to off-chain tooling; the primary CLI/client generators currently
// consume `LayoutManifest`, and typed loaders do not consume these projections.
pub use hopper_core::manifest::{
    min_loaded_data_size, recommend_loaded_data_limit, AccountCheck, AccountDescriptor,
    AccountExpectation, CostLint, CostProfile, DescriptorGroup, DescriptorIdlNode,
    GroupValidationError, LayoutKind, SizeClass,
};

/// An optional decode-metadata record for one account layout.
///
/// It projects an [`AccountDescriptor`] plus a separately supplied field map
/// into identity, size, shape, fingerprint, field-offset, and loaded-data-size
/// fields that an off-chain consumer can use. It is not currently wired into
/// the primary CLI or six-language SDK pipeline.
///
/// Callers must ensure the supplied field map belongs to the descriptor and
/// authenticate any persisted copy. Serialize with
/// [`codama::DescriptorMetadataJson`].
#[derive(Clone, Copy, Debug)]
pub struct DescriptorMetadata {
    /// Descriptor-derived IDL node (identity + shape + fingerprint).
    pub node: DescriptorIdlNode,
    /// Field-level wire map (offsets/sizes/intents). Empty when the layout
    /// has no field schema.
    pub fields: &'static [FieldDescriptor],
    /// Recommended loaded-account-data-size budget for a transaction that
    /// loads exactly this account: `min_size` plus a flat margin (and tail
    /// headroom when the layout is growable). Saturating; clamp to the
    /// runtime maximum at the call site.
    pub loaded_data_size: u64,
}

impl DescriptorMetadata {
    /// Flat margin (bytes) added to `min_size` for the loaded-data-size
    /// recommendation, matching the descriptor tooling's default.
    pub const DEFAULT_MARGIN: u32 = 256;
    /// Per-layout tail headroom applied to growable (dynamic-tail) layouts.
    pub const DEFAULT_TAIL_HEADROOM: u32 = 1024;

    /// Project a descriptor and its independently supplied field map into
    /// metadata using the default loaded-data-size margins.
    pub fn from_descriptor(
        descriptor: &AccountDescriptor,
        fields: &'static [FieldDescriptor],
    ) -> Self {
        Self::with_margins(
            descriptor,
            fields,
            Self::DEFAULT_TAIL_HEADROOM,
            Self::DEFAULT_MARGIN,
        )
    }

    /// Project a descriptor with explicit loaded-data-size margins.
    pub fn with_margins(
        descriptor: &AccountDescriptor,
        fields: &'static [FieldDescriptor],
        tail_headroom: u32,
        extra: u32,
    ) -> Self {
        let single = [*descriptor];
        Self {
            node: descriptor.idl_node(),
            fields,
            loaded_data_size: recommend_loaded_data_limit(&single, tail_headroom, extra),
        }
    }

    /// The 32-ASCII-byte hex of the descriptor fingerprint. An off-chain tool
    /// can expose this as external metadata and compare it with separately
    /// obtained, trusted advertised metadata. This method performs no retrieval
    /// or authentication.
    #[inline]
    pub fn fingerprint_hex(&self) -> [u8; 32] {
        self.node.fingerprint.to_hex()
    }
}

/// Fail-closed decode guard.
///
/// Returns `true` only when the expected and caller-supplied advertised
/// fingerprints match exactly. This helper does not fetch or authenticate the
/// advertised value. Callers that bind decoding to deployment metadata should
/// reject a mismatch before passing bytes to a generated decoder.
#[inline]
pub fn decode_allowed(
    expected: &hopper_core::manifest::LayoutFingerprint,
    advertised: &hopper_core::manifest::LayoutFingerprint,
) -> bool {
    expected == advertised
}

// -- Migration Plan Tests --

#[cfg(test)]
mod tests {
    use super::*;

    fn argument(
        canonical_type: &'static str,
        size: u16,
        encoding: ArgEncoding,
        kind: ArgKind,
    ) -> ArgDescriptor {
        ArgDescriptor {
            name: "value",
            canonical_type,
            size,
            encoding,
            kind,
        }
    }

    /// What a client reads for an argument is what its type declares, and
    /// then the spelling. A kind that disagrees with the size the manifest
    /// gives is not believed.
    #[test]
    fn an_argument_is_what_its_type_declares_whatever_it_is_spelled() {
        use ArgEncoding::Fixed;
        // An alias and a typed address are spelled as neither is.
        let nonce = argument("Nonce", 2, Fixed, ArgKind::Scalar(Scalar::U16));
        assert_eq!(nonce.value_type(), "u16");
        assert_eq!(nonce.scalar(), Some(Scalar::U16));
        assert_eq!(nonce.optional_value_type(), None);
        assert_eq!(nonce.element_type(), None);
        assert!(nonce.is_resolved());
        let mint = argument(
            "TypedAddress<Mint>",
            32,
            Fixed,
            ArgKind::Scalar(Scalar::Address),
        );
        assert_eq!(mint.value_type(), "Address");
        // A manifest written before the kind has the spelling alone.
        let spelled = argument("Nonce", 2, Fixed, ArgKind::Undeclared);
        assert_eq!(spelled.value_type(), "Nonce");
        assert_eq!(spelled.scalar(), None);
        assert!(!spelled.is_resolved());
        let wire = argument("WireU64", 8, Fixed, ArgKind::Undeclared);
        assert_eq!(wire.value_type(), "WireU64");
        assert_eq!(wire.scalar(), Some(Scalar::U64));
        assert_eq!(
            argument("Pubkey", 32, Fixed, ArgKind::Undeclared).scalar(),
            Some(Scalar::Address)
        );
        assert_eq!(
            argument("u64", 4, Fixed, ArgKind::Undeclared).scalar(),
            None
        );
        let wrong = argument("Nonce", 4, Fixed, ArgKind::Scalar(Scalar::U16));
        assert_eq!(wrong.value_type(), "Nonce");
        assert_eq!(wrong.scalar(), None);
        assert!(!wrong.is_resolved());

        // An optional value: the alias of one, and one whose value is an
        // alias.
        let cap = argument("Cap", 9, Fixed, ArgKind::Optional(Scalar::U64));
        assert_eq!(cap.optional_value_type(), Some("u64"));
        assert_eq!(cap.value_type(), "Cap");
        assert_eq!(cap.scalar(), None);
        let since = argument("Option<Page>", 5, Fixed, ArgKind::Optional(Scalar::U32));
        assert_eq!(since.optional_value_type(), Some("u32"));
        assert_eq!(
            argument("Option<Page>", 5, Fixed, ArgKind::Undeclared).optional_value_type(),
            Some("Page")
        );
        assert_eq!(
            argument("Option<[u8;4]>", 5, Fixed, ArgKind::Undeclared).optional_value_type(),
            Some("[u8;4]")
        );
        assert_eq!(
            argument("Cap", 5, Fixed, ArgKind::Optional(Scalar::U64)).optional_value_type(),
            None
        );

        // A vector: the kind is its element's.
        let vector = |canonical_type, element_size, kind| {
            argument(
                canonical_type,
                2 + 4 * element_size,
                ArgEncoding::BoundedVec {
                    max_len: 4,
                    element_size,
                },
                kind,
            )
        };
        let quantities = vector("Quantities", 2, ArgKind::Scalar(Scalar::U16));
        assert_eq!(quantities.element_type(), Some("u16"));
        assert_eq!(quantities.value_type(), "Quantities");
        assert_eq!(quantities.scalar(), None);
        assert_eq!(
            vector("Quantities", 2, ArgKind::Undeclared).element_type(),
            None
        );
        assert_eq!(
            vector("BoundedVec<Nonce,4>", 2, ArgKind::Scalar(Scalar::U16)).element_type(),
            Some("u16")
        );
        assert_eq!(
            vector("BoundedVec<Nonce,4>", 2, ArgKind::Undeclared).element_type(),
            Some("Nonce")
        );
        assert_eq!(
            vector("BoundedSlice<'a, WireI64, 4>", 8, ArgKind::Undeclared).element_type(),
            Some("WireI64")
        );
        assert_eq!(
            vector("Quantities", 4, ArgKind::Scalar(Scalar::U16)).element_type(),
            None
        );
    }

    /// The `resolved` key of a manifest row is written from the kind and
    /// read back as it, for every scalar in each of the three places.
    #[test]
    fn the_resolved_key_reads_back_as_the_kind() {
        extern crate alloc;
        use alloc::string::ToString;
        struct Resolved(ArgDescriptor);
        impl fmt::Display for Resolved {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.write_resolved(f).map(|_| ())
            }
        }
        for scalar in Scalar::ALL {
            assert_eq!(Scalar::from_name(scalar.name()), Some(scalar));
            assert_eq!(Scalar::spelled(scalar.name()), Some(scalar));
            let fixed = argument(
                "A",
                scalar.size(),
                ArgEncoding::Fixed,
                ArgKind::Scalar(scalar),
            );
            let optional = argument(
                "A",
                scalar.size() + 1,
                ArgEncoding::Fixed,
                ArgKind::Optional(scalar),
            );
            let vector = argument(
                "A",
                2 + 3 * scalar.size(),
                ArgEncoding::BoundedVec {
                    max_len: 3,
                    element_size: scalar.size(),
                },
                ArgKind::Scalar(scalar),
            );
            for row in [fixed, optional, vector] {
                assert!(row.is_resolved());
                // `A` says nothing, so the row has to.
                assert!(!row.spelling_resolves());
                let text = Resolved(row).to_string();
                assert_eq!(ArgKind::from_resolved(&text), Some(row.kind), "{text}");
            }
            assert_eq!(Resolved(fixed).to_string(), scalar.name());
            // Spelled out, the same three rows need no key.
            assert!(ArgDescriptor {
                canonical_type: scalar.name(),
                ..fixed
            }
            .spelling_resolves());
        }
        for (spelling, row) in [
            (
                "WireU64",
                argument("A", 8, ArgEncoding::Fixed, ArgKind::Scalar(Scalar::U64)),
            ),
            (
                "Pubkey",
                argument(
                    "A",
                    32,
                    ArgEncoding::Fixed,
                    ArgKind::Scalar(Scalar::Address),
                ),
            ),
            (
                "Option<i32>",
                argument("A", 5, ArgEncoding::Fixed, ArgKind::Optional(Scalar::I32)),
            ),
            (
                "BoundedSlice<'_,WireU16,3>",
                argument(
                    "A",
                    8,
                    ArgEncoding::BoundedVec {
                        max_len: 3,
                        element_size: 2,
                    },
                    ArgKind::Scalar(Scalar::U16),
                ),
            ),
        ] {
            assert!(!row.spelling_resolves());
            let spelled = ArgDescriptor {
                canonical_type: spelling,
                ..row
            };
            assert!(spelled.spelling_resolves(), "{spelling}");
        }
        // A spelling that says something else does not stand in: an alias
        // inside an `Option`, a typed address, a name that shadows.
        for row in [
            argument(
                "Option<Page>",
                5,
                ArgEncoding::Fixed,
                ArgKind::Optional(Scalar::U32),
            ),
            argument(
                "TypedAddress<Mint>",
                32,
                ArgEncoding::Fixed,
                ArgKind::Scalar(Scalar::Address),
            ),
            argument("u16", 4, ArgEncoding::Fixed, ArgKind::Scalar(Scalar::U32)),
        ] {
            assert!(row.is_resolved());
            assert!(!row.spelling_resolves(), "{}", row.canonical_type);
        }
        assert_eq!(
            Resolved(argument(
                "Cap",
                9,
                ArgEncoding::Fixed,
                ArgKind::Optional(Scalar::U64)
            ))
            .to_string(),
            "Option<u64>"
        );
        assert_eq!(
            Resolved(argument(
                "Marks<'_>",
                8,
                ArgEncoding::BoundedVec {
                    max_len: 3,
                    element_size: 2
                },
                ArgKind::Scalar(Scalar::U16)
            ))
            .to_string(),
            "BoundedVec<u16,3>"
        );
        // An argument that declares nothing writes nothing, and so does
        // one whose kind and size disagree.
        for row in [
            argument("Salt", 3, ArgEncoding::Fixed, ArgKind::Undeclared),
            argument("Nonce", 4, ArgEncoding::Fixed, ArgKind::Scalar(Scalar::U16)),
            argument("&[u8]", 0, ArgEncoding::Rest, ArgKind::Scalar(Scalar::U8)),
        ] {
            assert!(!row.is_resolved());
            assert_eq!(Resolved(row).to_string(), "");
        }
        for text in [
            "",
            "Nonce",
            "Option<Nonce>",
            "Option<Option<u8>>",
            "BoundedVec<Order,4>",
            "BoundedVec<u16>",
            "[u8;32]",
            "U16",
        ] {
            assert_eq!(ArgKind::from_resolved(text), None, "{text}");
        }
        assert_eq!(
            ArgKind::from_resolved(" Option< u8 > "),
            Some(ArgKind::Optional(Scalar::U8))
        );
    }

    /// The scalar of a vector's element comes from the wire shape its type
    /// declares: `Pod` for a borrowed slice, the tail codec for an owned
    /// vector.
    #[test]
    fn a_wire_shape_names_its_scalar() {
        use hopper_core::abi::{WireBool, WireI64, WireU16};
        use hopper_runtime::__hopper_native::pod::WireShape;
        use hopper_runtime::{Address, Pod, TailCodec};
        for scalar in Scalar::ALL {
            let atom = match scalar {
                Scalar::Bool => "wireBool",
                Scalar::Address => "address",
                other => other.name(),
            };
            assert_eq!(Scalar::of_shape(&WireShape::Atom(atom)), Some(scalar));
            assert_eq!(
                ArgKind::of_shape(&WireShape::Atom(atom)),
                ArgKind::Scalar(scalar)
            );
        }
        assert_eq!(Scalar::of_shape(&<u8 as Pod>::WIRE_SHAPE), Some(Scalar::U8));
        assert_eq!(Scalar::of_shape(&<i8 as Pod>::WIRE_SHAPE), Some(Scalar::I8));
        assert_eq!(
            Scalar::of_shape(&<WireU16 as Pod>::WIRE_SHAPE),
            Some(Scalar::U16)
        );
        assert_eq!(
            Scalar::of_shape(&<WireI64 as Pod>::WIRE_SHAPE),
            Some(Scalar::I64)
        );
        assert_eq!(
            Scalar::of_shape(&<WireBool as Pod>::WIRE_SHAPE),
            Some(Scalar::Bool)
        );
        assert_eq!(
            Scalar::of_shape(&<Address as Pod>::WIRE_SHAPE),
            Some(Scalar::Address)
        );
        assert_eq!(
            Scalar::of_shape(&<u32 as TailCodec>::ENCODED_SHAPE),
            Some(Scalar::U32)
        );
        assert_eq!(
            Scalar::of_shape(&<i128 as TailCodec>::ENCODED_SHAPE),
            Some(Scalar::I128)
        );
        assert_eq!(
            Scalar::of_shape(&<bool as TailCodec>::ENCODED_SHAPE),
            Some(Scalar::Bool)
        );
        assert_eq!(
            Scalar::of_shape(&<Address as TailCodec>::ENCODED_SHAPE),
            Some(Scalar::Address)
        );
        // Bytes, nothing, an optional element and a name that is no shape.
        assert_eq!(Scalar::of_shape(&<[u8; 4] as Pod>::WIRE_SHAPE), None);
        assert_eq!(
            Scalar::of_shape(&<[u8; 4] as TailCodec>::ENCODED_SHAPE),
            None
        );
        assert_eq!(Scalar::of_shape(&<() as Pod>::WIRE_SHAPE), None);
        assert_eq!(
            Scalar::of_shape(&<Option<u8> as TailCodec>::ENCODED_SHAPE),
            None
        );
        assert_eq!(Scalar::of_shape(&WireShape::Opaque), None);
        assert_eq!(Scalar::of_shape(&WireShape::Atom("bool")), None);
        assert_eq!(ArgKind::of_shape(&WireShape::Opaque), ArgKind::Undeclared);
        // An optional scalar, and nothing more nested than that.
        assert_eq!(
            ArgKind::optional(ArgKind::Scalar(Scalar::I8)),
            ArgKind::Optional(Scalar::I8)
        );
        assert_eq!(
            ArgKind::optional(ArgKind::Optional(Scalar::I8)),
            ArgKind::Undeclared
        );
        assert_eq!(ArgKind::optional(ArgKind::Undeclared), ArgKind::Undeclared);
    }

    /// A context that spells an argument seed through an alias leaves the
    /// integer open, and the export closes it from the handler's argument.
    #[test]
    fn an_open_argument_seed_gets_its_integer_from_the_argument() {
        let open = r#"{"program":{"executingProgram":true},"role":"folder","seeds":[{"bytes":[1]},{"argument":1,"endian":"be","type":"?"},{"argument":0,"endian":"le","type":"u16"},{"argument":2,"endian":"le","type":"?"}]}"#;
        let kinds = [
            ArgKind::Scalar(Scalar::U16),
            ArgKind::Scalar(Scalar::I64),
            ArgKind::Scalar(Scalar::U8),
        ];
        assert_eq!(
            recipe_with_argument_types(open, &kinds),
            Some(
                r#"{"program":{"executingProgram":true},"role":"folder","seeds":[{"bytes":[1]},{"argument":1,"endian":"be","type":"i64"},{"argument":0,"endian":"le","type":"u16"},{"argument":2,"endian":"le","type":"u8"}]}"#
            )
        );
        // A recipe with nothing open is handed back as it is.
        let closed = r#"{"seeds":[{"argument":0,"endian":"le","type":"u16"}]}"#;
        assert!(core::ptr::eq(
            recipe_with_argument_types(closed, &[]).unwrap(),
            closed
        ));
        // An argument that is no integer has no bytes a client can write.
        for third in [
            ArgKind::Scalar(Scalar::Address),
            ArgKind::Scalar(Scalar::Bool),
            ArgKind::Optional(Scalar::U8),
            ArgKind::Undeclared,
        ] {
            assert_eq!(
                recipe_with_argument_types(open, &[kinds[0], kinds[1], third]),
                None,
                "{third:?}"
            );
        }
        assert_eq!(recipe_with_argument_types(open, &kinds[..2]), None);
    }

    const V1_FIELDS: &[FieldDescriptor] = &[
        FieldDescriptor {
            name: "authority",
            canonical_type: "[u8;32]",
            size: 32,
            offset: 16,
            intent: FieldIntent::Custom,
            kind: crate::ArgKind::Undeclared,
        },
        FieldDescriptor {
            name: "balance",
            canonical_type: "WireU64",
            size: 8,
            offset: 48,
            intent: FieldIntent::Custom,
            kind: crate::ArgKind::Undeclared,
        },
    ];

    const V2_FIELDS: &[FieldDescriptor] = &[
        FieldDescriptor {
            name: "authority",
            canonical_type: "[u8;32]",
            size: 32,
            offset: 16,
            intent: FieldIntent::Custom,
            kind: crate::ArgKind::Undeclared,
        },
        FieldDescriptor {
            name: "balance",
            canonical_type: "WireU64",
            size: 8,
            offset: 48,
            intent: FieldIntent::Custom,
            kind: crate::ArgKind::Undeclared,
        },
        FieldDescriptor {
            name: "bump",
            canonical_type: "u8",
            size: 1,
            offset: 56,
            intent: FieldIntent::Custom,
            kind: crate::ArgKind::Undeclared,
        },
    ];

    const V1_MANIFEST: LayoutManifest = LayoutManifest {
        name: "Vault",
        disc: 1,
        version: 1,
        layout_id: [1, 2, 3, 4, 5, 6, 7, 8],
        total_size: 56,
        has_dynamic_tail: false,
        field_count: 2,
        fields: V1_FIELDS,
    };

    const V2_MANIFEST: LayoutManifest = LayoutManifest {
        name: "Vault",
        disc: 1,
        version: 2,
        layout_id: [10, 20, 30, 40, 50, 60, 70, 80],
        total_size: 57,
        has_dynamic_tail: false,
        field_count: 3,
        fields: V2_FIELDS,
    };

    #[test]
    fn no_op_for_identical() {
        let plan = MigrationPlan::<16>::generate(&V1_MANIFEST, &V1_MANIFEST);
        assert_eq!(plan.policy, MigrationPolicy::NoOp);
        assert_eq!(plan.step_count, 0);
    }

    #[test]
    fn append_only_migration() {
        let plan = MigrationPlan::<16>::generate(&V1_MANIFEST, &V2_MANIFEST);
        assert_eq!(plan.policy, MigrationPolicy::AppendOnly);
        assert!(plan.step_count >= 3); // copy + realloc + zero-init + header
        assert_eq!(plan.old_size, 56);
        assert_eq!(plan.new_size, 57);
        assert!(plan.copy_bytes > 0);
        assert!(plan.zero_bytes > 0);

        // First step should be CopyPrefix
        assert_eq!(plan.steps[0].action, MigrationAction::CopyPrefix);
        // Should have a ZeroInit for the "bump" field
        let mut found_zero = false;
        let mut i = 0;
        while i < plan.step_count {
            if plan.steps[i].action == MigrationAction::ZeroInit {
                assert_eq!(plan.steps[i].field, "bump");
                assert_eq!(plan.steps[i].size, 1);
                found_zero = true;
            }
            i += 1;
        }
        assert!(found_zero);
    }

    #[test]
    fn incompatible_different_disc() {
        let other = LayoutManifest {
            disc: 99,
            ..V2_MANIFEST
        };
        let plan = MigrationPlan::<16>::generate(&V1_MANIFEST, &other);
        assert_eq!(plan.policy, MigrationPolicy::Incompatible);
    }

    #[test]
    fn breaking_change_detected() {
        let changed_fields: &[FieldDescriptor] = &[
            FieldDescriptor {
                name: "authority",
                canonical_type: "WireU64",
                size: 8,
                offset: 16,
                intent: FieldIntent::Custom,
                kind: crate::ArgKind::Undeclared,
            },
            FieldDescriptor {
                name: "balance",
                canonical_type: "WireU64",
                size: 8,
                offset: 24,
                intent: FieldIntent::Custom,
                kind: crate::ArgKind::Undeclared,
            },
        ];
        let breaking = LayoutManifest {
            name: "Vault",
            disc: 1,
            version: 2,
            layout_id: [99; 8],
            total_size: 32,
            has_dynamic_tail: false,
            field_count: 2,
            fields: changed_fields,
        };
        let plan = MigrationPlan::<16>::generate(&V1_MANIFEST, &breaking);
        assert_eq!(plan.policy, MigrationPolicy::RequiresMigration);
    }

    // -----------------------------------------------------------------------
    // CompatibilityVerdict tests
    // -----------------------------------------------------------------------

    #[test]
    fn verdict_identical() {
        let v = CompatibilityVerdict::between(&V1_MANIFEST, &V1_MANIFEST);
        assert_eq!(v, CompatibilityVerdict::Identical);
        assert!(v.is_safe());
        assert!(v.is_backward_readable());
        assert!(!v.requires_migration());
    }

    #[test]
    fn verdict_append_safe() {
        let v = CompatibilityVerdict::between(&V1_MANIFEST, &V2_MANIFEST);
        assert_eq!(v, CompatibilityVerdict::AppendSafe);
        assert!(v.is_safe());
        assert!(v.is_backward_readable());
        assert!(!v.requires_migration());
    }

    #[test]
    fn verdict_migration_required() {
        let changed_fields: &[FieldDescriptor] = &[
            FieldDescriptor {
                name: "authority",
                canonical_type: "WireU64",
                size: 8,
                offset: 16,
                intent: FieldIntent::Custom,
                kind: crate::ArgKind::Undeclared,
            },
            FieldDescriptor {
                name: "balance",
                canonical_type: "WireU64",
                size: 8,
                offset: 24,
                intent: FieldIntent::Custom,
                kind: crate::ArgKind::Undeclared,
            },
        ];
        let breaking = LayoutManifest {
            name: "Vault",
            disc: 1,
            version: 2,
            layout_id: [99; 8],
            total_size: 32,
            has_dynamic_tail: false,
            field_count: 2,
            fields: changed_fields,
        };
        let v = CompatibilityVerdict::between(&V1_MANIFEST, &breaking);
        assert_eq!(v, CompatibilityVerdict::MigrationRequired);
        assert!(!v.is_safe());
        assert!(!v.is_backward_readable());
        assert!(v.requires_migration());
    }

    #[test]
    fn verdict_wire_compatible() {
        // Same disc, same fields (count + prefix), same total_size, but different layout_id.
        let semantic_variant = LayoutManifest {
            layout_id: [77; 8], // different layout_id
            ..V1_MANIFEST       // same disc, fields, total_size
        };
        let v = CompatibilityVerdict::between(&V1_MANIFEST, &semantic_variant);
        assert_eq!(v, CompatibilityVerdict::WireCompatible);
        assert!(v.is_safe());
        assert!(v.is_backward_readable());
        assert!(!v.requires_migration());
    }

    #[test]
    fn verdict_incompatible() {
        let other = LayoutManifest {
            disc: 99,
            ..V2_MANIFEST
        };
        let v = CompatibilityVerdict::between(&V1_MANIFEST, &other);
        assert_eq!(v, CompatibilityVerdict::Incompatible);
        assert!(!v.is_safe());
    }

    #[test]
    fn verdict_names() {
        assert_eq!(CompatibilityVerdict::Identical.name(), "identical");
        assert_eq!(
            CompatibilityVerdict::WireCompatible.name(),
            "wire-compatible"
        );
        assert_eq!(CompatibilityVerdict::AppendSafe.name(), "append-safe");
        assert_eq!(
            CompatibilityVerdict::MigrationRequired.name(),
            "migration-required"
        );
        assert_eq!(CompatibilityVerdict::Incompatible.name(), "incompatible");
    }

    #[test]
    fn segment_advice_core_must_preserve() {
        let segs = [DecodedSegment {
            id: [1, 0, 0, 0],
            offset: 36,
            size: 100,
            flags: 0x0000, // Core = upper 4 bits 0
            version: 1,
        }];
        let report = SegmentMigrationReport::<4>::analyze(&segs, 1);
        assert_eq!(report.count, 1);
        assert_eq!(report.advice[0].role, SegmentRoleHint::Core);
        assert!(report.advice[0].must_preserve);
        assert!(!report.advice[0].clearable);
        assert_eq!(report.preserve_bytes, 100);
    }

    #[test]
    fn segment_advice_journal_clearable() {
        let segs = [DecodedSegment {
            id: [2, 0, 0, 0],
            offset: 136,
            size: 256,
            flags: 0x2000, // Journal = upper 4 bits 2
            version: 1,
        }];
        let report = SegmentMigrationReport::<4>::analyze(&segs, 1);
        assert_eq!(report.advice[0].role, SegmentRoleHint::Journal);
        assert!(report.advice[0].clearable);
        assert!(report.advice[0].append_only);
        assert!(!report.advice[0].must_preserve);
        assert_eq!(report.clearable_bytes, 256);
    }

    #[test]
    fn segment_advice_cache_rebuildable() {
        let segs = [DecodedSegment {
            id: [3, 0, 0, 0],
            offset: 400,
            size: 64,
            flags: 0x4000, // Cache = upper 4 bits 4
            version: 1,
        }];
        let report = SegmentMigrationReport::<4>::analyze(&segs, 1);
        assert_eq!(report.advice[0].role, SegmentRoleHint::Cache);
        assert!(report.advice[0].clearable);
        assert!(report.advice[0].rebuildable);
    }

    #[test]
    fn segment_advice_audit_immutable() {
        let segs = [DecodedSegment {
            id: [4, 0, 0, 0],
            offset: 200,
            size: 32,
            flags: 0x5000, // Audit = upper 4 bits 5
            version: 1,
        }];
        let report = SegmentMigrationReport::<4>::analyze(&segs, 1);
        assert_eq!(report.advice[0].role, SegmentRoleHint::Audit);
        assert!(report.advice[0].must_preserve);
        assert!(report.advice[0].immutable);
        assert!(report.advice[0].append_only);
        assert!(!report.advice[0].clearable);
    }

    #[test]
    fn segment_advice_mixed_report() {
        let segs = [
            DecodedSegment {
                id: [1, 0, 0, 0],
                offset: 36,
                size: 100,
                flags: 0x0000,
                version: 1,
            },
            DecodedSegment {
                id: [2, 0, 0, 0],
                offset: 136,
                size: 200,
                flags: 0x2000,
                version: 1,
            },
            DecodedSegment {
                id: [3, 0, 0, 0],
                offset: 336,
                size: 64,
                flags: 0x4000,
                version: 1,
            },
        ];
        let report = SegmentMigrationReport::<8>::analyze(&segs, 3);
        assert_eq!(report.count, 3);
        assert_eq!(report.must_preserve_count(), 1);
        assert_eq!(report.clearable_count(), 2);
        assert_eq!(report.preserve_bytes, 100);
        assert_eq!(report.clearable_bytes, 264);
        assert_eq!(report.rebuildable_bytes, 64);
    }

    #[test]
    fn segment_role_hint_requires_migration_copy() {
        assert!(SegmentRoleHint::Core.requires_migration_copy());
        assert!(SegmentRoleHint::Audit.requires_migration_copy());
        assert!(!SegmentRoleHint::Extension.requires_migration_copy());
        assert!(!SegmentRoleHint::Journal.requires_migration_copy());
        assert!(!SegmentRoleHint::Index.requires_migration_copy());
        assert!(!SegmentRoleHint::Cache.requires_migration_copy());
        assert!(!SegmentRoleHint::Shard.requires_migration_copy());
    }

    #[test]
    fn segment_role_hint_is_safe_to_drop() {
        assert!(SegmentRoleHint::Cache.is_safe_to_drop());
        assert!(!SegmentRoleHint::Core.is_safe_to_drop());
        assert!(!SegmentRoleHint::Extension.is_safe_to_drop());
        assert!(!SegmentRoleHint::Journal.is_safe_to_drop());
        assert!(!SegmentRoleHint::Index.is_safe_to_drop());
        assert!(!SegmentRoleHint::Audit.is_safe_to_drop());
        assert!(!SegmentRoleHint::Shard.is_safe_to_drop());
    }

    // -----------------------------------------------------------------------
    // Program Manifest tests
    // -----------------------------------------------------------------------

    static PM_LAYOUTS: &[LayoutManifest] = &[
        LayoutManifest {
            name: "Vault",
            disc: 1,
            version: 1,
            layout_id: [1, 2, 3, 4, 5, 6, 7, 8],
            total_size: 57,
            has_dynamic_tail: false,
            field_count: 0,
            fields: &[],
        },
        LayoutManifest {
            name: "Config",
            disc: 2,
            version: 1,
            layout_id: [8, 7, 6, 5, 4, 3, 2, 1],
            total_size: 43,
            has_dynamic_tail: false,
            field_count: 0,
            fields: &[],
        },
    ];

    static PM_INSTRUCTIONS: &[InstructionDescriptor] = &[
        InstructionDescriptor {
            returns: None,
            name: "deposit",
            tag: 1,
            discriminator: &[1],
            args: &[],
            accounts: &[],
            remaining_accounts: None,
            capabilities: &["MutatesState"],
            policy_pack: "TREASURY_WRITE",
            receipt_expected: true,
            strict_writes: false,
            write_ranges: &[],
            parametric_write_ranges: &[],
            mutation_complete: false,
            lamport_accounts: &[],
            cu_estimate: 0,
        },
        InstructionDescriptor {
            returns: None,
            name: "withdraw",
            tag: 2,
            discriminator: &[2],
            args: &[],
            accounts: &[],
            remaining_accounts: None,
            capabilities: &["MutatesState", "TransfersTokens"],
            policy_pack: "TREASURY_WRITE",
            receipt_expected: true,
            strict_writes: false,
            write_ranges: &[],
            parametric_write_ranges: &[],
            mutation_complete: false,
            lamport_accounts: &[],
            cu_estimate: 0,
        },
    ];

    static PM_POLICIES: &[PolicyDescriptor] = &[PolicyDescriptor {
        name: "TREASURY_WRITE",
        capabilities: &["MutatesState"],
        requirements: &["SignerAuthority"],
        invariants: &[],
        receipt_profile: "default-mutation",
    }];

    #[test]
    fn program_manifest_find_layout_by_disc() {
        let prog = ProgramManifest {
            errors: &[],
            name: "test",
            version: "0.1.0",
            description: "",
            layouts: PM_LAYOUTS,
            layout_metadata: &[],
            instructions: &[],
            events: &[],
            policies: &[],
            compatibility_pairs: &[],
            tooling_hints: &[],
            contexts: &[],
            address_recipes: &[],
        };
        assert_eq!(prog.layout_count(), 2);
        assert!(prog.find_layout_by_disc(1).is_some());
        assert_eq!(prog.find_layout_by_disc(1).unwrap().name, "Vault");
        assert!(prog.find_layout_by_disc(2).is_some());
        assert!(prog.find_layout_by_disc(3).is_none());
    }

    #[test]
    fn program_manifest_find_layout_by_id() {
        let prog = ProgramManifest {
            errors: &[],
            name: "test",
            version: "0.1.0",
            description: "",
            layouts: PM_LAYOUTS,
            layout_metadata: &[],
            instructions: &[],
            events: &[],
            policies: &[],
            compatibility_pairs: &[],
            tooling_hints: &[],
            contexts: &[],
            address_recipes: &[],
        };
        let id = [1, 2, 3, 4, 5, 6, 7, 8];
        assert!(prog.find_layout_by_id(&id).is_some());
        let bad_id = [0, 0, 0, 0, 0, 0, 0, 0];
        assert!(prog.find_layout_by_id(&bad_id).is_none());
    }

    #[test]
    fn program_manifest_identify_from_data() {
        static ID_LAYOUTS: &[LayoutManifest] = &[LayoutManifest {
            name: "Vault",
            disc: 1,
            version: 1,
            layout_id: [0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0x80],
            total_size: 57,
            has_dynamic_tail: false,
            field_count: 0,
            fields: &[],
        }];
        let prog = ProgramManifest {
            errors: &[],
            name: "test",
            version: "0.1.0",
            description: "",
            layouts: ID_LAYOUTS,
            layout_metadata: &[],
            instructions: &[],
            events: &[],
            policies: &[],
            compatibility_pairs: &[],
            tooling_hints: &[],
            contexts: &[],
            address_recipes: &[],
        };
        // Build a 16-byte header: disc=1, version=1, flags=0, layout_id
        let mut data = [0u8; 57];
        data[0] = 1; // disc
        data[1] = 1; // version
        data[4..12].copy_from_slice(&[0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0x80]);
        let result = prog.identify_from_data(&data);
        assert!(result.is_some());
        assert_eq!(result.unwrap().name, "Vault");
    }

    #[test]
    fn program_manifest_find_instruction() {
        let prog = ProgramManifest {
            errors: &[],
            name: "test",
            version: "0.1.0",
            description: "",
            layouts: &[],
            layout_metadata: &[],
            instructions: PM_INSTRUCTIONS,
            events: &[],
            policies: &[],
            compatibility_pairs: &[],
            tooling_hints: &[],
            contexts: &[],
            address_recipes: &[],
        };
        assert_eq!(prog.instruction_count(), 2);
        assert_eq!(prog.find_instruction(1).unwrap().name, "deposit");
        assert_eq!(prog.find_instruction(2).unwrap().name, "withdraw");
        assert!(prog.find_instruction(3).is_none());
    }

    #[test]
    fn context_resolvers_and_effects_are_derived_from_manifest_metadata() {
        static CTX_ACCOUNTS: &[crate::accounts::ContextAccountDescriptor] = &[
            crate::accounts::ContextAccountDescriptor {
                name: "authority",
                kind: "Signer",
                writable: false,
                signer: true,
                layout_ref: "",
                policy_ref: "AUTHORITY",
                seeds: &[],
                optional: false,
                lifecycle: crate::accounts::AccountLifecycle::Existing,
                payer: "",
                init_space: 0,
                has_one: &[],
                expected_address: "",
                expected_owner: "",
                variants: &[],
            },
            crate::accounts::ContextAccountDescriptor {
                name: "vault",
                kind: "HopperAccount",
                writable: true,
                signer: false,
                layout_ref: "Vault",
                policy_ref: "TREASURY_WRITE",
                seeds: &["b\"vault\"", "authority"],
                optional: false,
                lifecycle: crate::accounts::AccountLifecycle::Init,
                payer: "authority",
                init_space: 128,
                has_one: &[],
                expected_address: "",
                expected_owner: "",
                variants: &[],
            },
        ];
        static CONTEXTS: &[crate::accounts::ContextDescriptor] =
            &[crate::accounts::ContextDescriptor {
                name: "deposit",
                instructions: &[],
                accounts: CTX_ACCOUNTS,
                policies: &["TREASURY_WRITE"],
                receipts_expected: true,
                mutation_classes: &["Financial"],
                strict_writes: false,
                write_ranges: &[],
                parametric_write_ranges: &[],
                mutation_complete: false,
                lamport_accounts: &[],
            }];

        let resolver = CONTEXTS[0].find_resolver("vault").unwrap();
        assert_eq!(resolver.kind, AccountResolverKind::Pda);
        assert_eq!(resolver.seeds.len(), 2);
        assert_eq!(resolver.payer, "authority");

        let effect = CONTEXTS[0].find_effect("vault").unwrap();
        assert_eq!(effect.kind, InstructionEffectKind::CreatesAccount);
        assert_eq!(effect.layout_ref, "Vault");
        assert_eq!(CONTEXTS[0].effect_count(), 3);

        let prog = ProgramManifest {
            errors: &[],
            name: "test",
            version: "0.1.0",
            description: "",
            layouts: &[],
            layout_metadata: &[],
            instructions: PM_INSTRUCTIONS,
            events: &[],
            policies: &[],
            compatibility_pairs: &[],
            tooling_hints: &[],
            contexts: CONTEXTS,
            address_recipes: &[],
        };
        assert!(prog.find_context("deposit").is_some());
        extern crate alloc;
        use alloc::format;
        let rendered = format!("{}", prog);
        assert!(rendered.contains("resolvers=2 effects=3"));
    }

    #[test]
    fn program_manifest_find_policy() {
        let prog = ProgramManifest {
            errors: &[],
            name: "test",
            version: "0.1.0",
            description: "",
            layouts: &[],
            layout_metadata: &[],
            instructions: &[],
            events: &[],
            policies: PM_POLICIES,
            compatibility_pairs: &[],
            tooling_hints: &[],
            contexts: &[],
            address_recipes: &[],
        };
        assert!(prog.find_policy("TREASURY_WRITE").is_some());
        assert!(prog.find_policy("NONEXISTENT").is_none());
    }

    #[test]
    fn decode_account_fields_basic() {
        static DECODE_FIELDS: &[FieldDescriptor] = &[
            FieldDescriptor {
                name: "balance",
                canonical_type: "WireU64",
                size: 8,
                offset: 16,
                intent: FieldIntent::Custom,
                kind: crate::ArgKind::Undeclared,
            },
            FieldDescriptor {
                name: "bump",
                canonical_type: "u8",
                size: 1,
                offset: 24,
                intent: FieldIntent::Custom,
                kind: crate::ArgKind::Undeclared,
            },
        ];
        static DECODE_MANIFEST: LayoutManifest = LayoutManifest {
            name: "Test",
            disc: 1,
            version: 1,
            layout_id: [0; 8],
            total_size: 25,
            has_dynamic_tail: false,
            field_count: 2,
            fields: DECODE_FIELDS,
        };
        let mut data = [0u8; 25];
        let balance_bytes = 1000u64.to_le_bytes();
        data[16..24].copy_from_slice(&balance_bytes);
        data[24] = 254;

        let (count, decoded) = decode_account_fields::<8>(&data, &DECODE_MANIFEST);
        assert_eq!(count, 2);
        assert!(decoded[0].is_some());
        assert_eq!(decoded[0].as_ref().unwrap().name, "balance");
        assert!(decoded[1].is_some());
        assert_eq!(decoded[1].as_ref().unwrap().name, "bump");
        assert_eq!(decoded[1].as_ref().unwrap().raw[0], 254);
    }

    #[test]
    fn decoded_field_format_wire_u64() {
        let raw = 42u64.to_le_bytes();
        let field = DecodedField {
            name: "balance",
            canonical_type: "WireU64",
            raw: &raw,
            offset: 16,
            size: 8,
        };
        let mut buf = [0u8; 32];
        let len = field.format_value(&mut buf);
        assert_eq!(&buf[..len], b"42");
    }

    #[test]
    fn decoded_field_format_wire_u32() {
        let raw = 65535u32.to_le_bytes();
        let field = DecodedField {
            name: "count",
            canonical_type: "WireU32",
            raw: &raw,
            offset: 0,
            size: 4,
        };
        let mut buf = [0u8; 32];
        let len = field.format_value(&mut buf);
        assert_eq!(&buf[..len], b"65535");
    }

    #[test]
    fn decoded_field_format_bool() {
        let raw_true = [1u8];
        let field = DecodedField {
            name: "frozen",
            canonical_type: "WireBool",
            raw: &raw_true,
            offset: 0,
            size: 1,
        };
        let mut buf = [0u8; 32];
        let len = field.format_value(&mut buf);
        assert_eq!(&buf[..len], b"true");

        let raw_false = [0u8];
        let field2 = DecodedField {
            name: "frozen",
            canonical_type: "WireBool",
            raw: &raw_false,
            offset: 0,
            size: 1,
        };
        let len = field2.format_value(&mut buf);
        assert_eq!(&buf[..len], b"false");
    }

    #[test]
    fn decoded_field_format_address() {
        let raw = [0xABu8; 32];
        let field = DecodedField {
            name: "authority",
            canonical_type: "[u8;32]",
            raw: &raw,
            offset: 0,
            size: 32,
        };
        let mut buf = [0u8; 64];
        let len = field.format_value(&mut buf);
        let s = core::str::from_utf8(&buf[..len]).unwrap();
        assert!(s.starts_with("0x"));
        assert!(s.ends_with("..."));
    }

    #[test]
    fn format_u64_basic() {
        let mut buf = [0u8; 32];
        let len = super::format_u64(12345, &mut buf);
        assert_eq!(&buf[..len], b"12345");

        let len = super::format_u64(0, &mut buf);
        assert_eq!(&buf[..len], b"0");

        let len = super::format_u64(u64::MAX, &mut buf);
        let expected = b"18446744073709551615";
        assert_eq!(&buf[..len], &expected[..]);
    }

    #[test]
    fn format_hex_truncated_short() {
        let mut buf = [0u8; 64];
        let len = super::format_hex_truncated(&[0xAB, 0xCD], &mut buf);
        assert_eq!(&buf[..len], b"0xabcd");
    }

    #[test]
    fn format_hex_truncated_long() {
        let mut buf = [0u8; 64];
        let data = [0xFFu8; 32];
        let len = super::format_hex_truncated(&data, &mut buf);
        let s = core::str::from_utf8(&buf[..len]).unwrap();
        assert!(s.starts_with("0x"));
        assert!(s.ends_with("..."));
        assert_eq!(len, 21); // 0x + 16 hex chars + ...
    }

    #[test]
    fn program_manifest_display() {
        let prog = ProgramManifest {
            errors: &[],
            name: "test_program",
            version: "0.1.0",
            description: "A test",
            layouts: PM_LAYOUTS,
            layout_metadata: &[],
            instructions: PM_INSTRUCTIONS,
            events: &[],
            policies: PM_POLICIES,
            compatibility_pairs: &[],
            tooling_hints: &[],
            contexts: &[],
            address_recipes: &[],
        };
        extern crate alloc;
        use alloc::format;
        let s = format!("{}", prog);
        assert!(s.contains("test_program"));
        assert!(s.contains("Vault"));
        assert!(s.contains("deposit"));
        assert!(s.contains("MutatesState"));
        assert!(s.contains("TREASURY_WRITE"));
        assert!(s.contains("SignerAuthority"));
    }

    #[test]
    fn program_manifest_empty() {
        let prog = ProgramManifest::empty();
        assert_eq!(prog.layout_count(), 0);
        assert_eq!(prog.instruction_count(), 0);
        assert!(prog.find_layout_by_disc(0).is_none());
        assert!(prog.find_instruction(0).is_none());
        assert!(prog.identify_from_data(&[0u8; 16]).is_none());
    }

    // -----------------------------------------------------------------------
    // Malformed input torture tests
    // -----------------------------------------------------------------------

    #[test]
    fn decode_header_empty_buffer() {
        assert!(decode_header(&[]).is_none());
    }

    #[test]
    fn decode_header_one_byte() {
        assert!(decode_header(&[0xFF]).is_none());
    }

    #[test]
    fn decode_header_fifteen_bytes() {
        assert!(decode_header(&[0u8; 15]).is_none());
    }

    #[test]
    fn decode_header_exact_sixteen() {
        let h = decode_header(&[0u8; 16]);
        assert!(h.is_some());
        let h = h.unwrap();
        assert_eq!(h.disc, 0);
        assert_eq!(h.version, 0);
    }

    #[test]
    fn decode_header_large_buffer() {
        let data = [0xABu8; 1024];
        let h = decode_header(&data).unwrap();
        assert_eq!(h.disc, 0xAB);
        assert_eq!(h.version, 0xAB);
    }

    #[test]
    fn decode_segments_too_short() {
        // Needs header (16) + registry header (4) minimum
        assert!(decode_segments::<8>(&[0u8; 19]).is_none());
    }

    #[test]
    fn decode_segments_zero_count() {
        // 16 header + 4 registry header with count=0
        let mut data = [0u8; 20];
        data[16] = 0; // count low byte
        data[17] = 0; // count high byte
        let result = decode_segments::<8>(&data);
        assert!(result.is_some());
        let (n, _) = result.unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn compare_fields_identical_empty() {
        let a = LayoutManifest {
            name: "A",
            disc: 1,
            version: 1,
            layout_id: [0; 8],
            total_size: 16,
            has_dynamic_tail: false,
            field_count: 0,
            fields: &[],
        };
        let b = LayoutManifest {
            name: "B",
            disc: 1,
            version: 1,
            layout_id: [0; 8],
            total_size: 16,
            has_dynamic_tail: false,
            field_count: 0,
            fields: &[],
        };
        let report = compare_fields::<8>(&a, &b);
        assert_eq!(report.count, 0);
        assert!(report.is_append_safe);
    }

    static SINGLE_FIELD: &[FieldDescriptor] = &[FieldDescriptor {
        name: "x",
        canonical_type: "u8",
        size: 1,
        offset: 16,
        intent: FieldIntent::Custom,
        kind: crate::ArgKind::Undeclared,
    }];

    #[test]
    fn compare_fields_all_removed() {
        let a = LayoutManifest {
            name: "A",
            disc: 1,
            version: 1,
            layout_id: [1; 8],
            total_size: 17,
            has_dynamic_tail: false,
            field_count: 1,
            fields: SINGLE_FIELD,
        };
        let b = LayoutManifest {
            name: "B",
            disc: 1,
            version: 2,
            layout_id: [2; 8],
            total_size: 16,
            has_dynamic_tail: false,
            field_count: 0,
            fields: &[],
        };
        let report = compare_fields::<8>(&a, &b);
        assert_eq!(report.count, 1);
        assert!(!report.is_append_safe);
    }

    static OLD_TYPE_FIELD: &[FieldDescriptor] = &[FieldDescriptor {
        name: "x",
        canonical_type: "u8",
        size: 1,
        offset: 16,
        intent: FieldIntent::Custom,
        kind: crate::ArgKind::Undeclared,
    }];
    static NEW_TYPE_FIELD: &[FieldDescriptor] = &[FieldDescriptor {
        name: "x",
        canonical_type: "u16",
        size: 2,
        offset: 16,
        intent: FieldIntent::Custom,
        kind: crate::ArgKind::Undeclared,
    }];

    #[test]
    fn compare_fields_type_change_detected() {
        let a = LayoutManifest {
            name: "A",
            disc: 1,
            version: 1,
            layout_id: [1; 8],
            total_size: 17,
            has_dynamic_tail: false,
            field_count: 1,
            fields: OLD_TYPE_FIELD,
        };
        let b = LayoutManifest {
            name: "B",
            disc: 1,
            version: 2,
            layout_id: [2; 8],
            total_size: 18,
            has_dynamic_tail: false,
            field_count: 1,
            fields: NEW_TYPE_FIELD,
        };
        let report = compare_fields::<8>(&a, &b);
        assert_eq!(report.entries[0].status, FieldCompat::Changed);
        assert!(!report.is_append_safe);
    }

    #[test]
    fn verdict_different_disc_is_incompatible() {
        let a = LayoutManifest {
            name: "A",
            disc: 1,
            version: 1,
            layout_id: [1; 8],
            total_size: 16,
            has_dynamic_tail: false,
            field_count: 0,
            fields: &[],
        };
        let b = LayoutManifest {
            name: "B",
            disc: 2,
            version: 1,
            layout_id: [2; 8],
            total_size: 16,
            has_dynamic_tail: false,
            field_count: 0,
            fields: &[],
        };
        assert_eq!(
            CompatibilityVerdict::between(&a, &b),
            CompatibilityVerdict::Incompatible
        );
    }

    #[test]
    fn verdict_same_id_is_identical() {
        let a = LayoutManifest {
            name: "A",
            disc: 1,
            version: 1,
            layout_id: [9; 8],
            total_size: 16,
            has_dynamic_tail: false,
            field_count: 0,
            fields: &[],
        };
        assert_eq!(
            CompatibilityVerdict::between(&a, &a),
            CompatibilityVerdict::Identical
        );
    }

    #[test]
    fn compatibility_explain_between_identical() {
        let a = LayoutManifest {
            name: "A",
            disc: 1,
            version: 1,
            layout_id: [9; 8],
            total_size: 16,
            has_dynamic_tail: false,
            field_count: 0,
            fields: &[],
        };
        let exp = CompatibilityExplain::between(&a, &a);
        assert_eq!(exp.verdict, CompatibilityVerdict::Identical);
        assert_eq!(exp.added_count, 0);
        assert_eq!(exp.removed_count, 0);
        assert!(!exp.semantic_drift);
    }

    static APPEND_OLD: &[FieldDescriptor] = &[FieldDescriptor {
        name: "a",
        canonical_type: "u8",
        size: 1,
        offset: 16,
        intent: FieldIntent::Custom,
        kind: crate::ArgKind::Undeclared,
    }];
    static APPEND_NEW: &[FieldDescriptor] = &[
        FieldDescriptor {
            name: "a",
            canonical_type: "u8",
            size: 1,
            offset: 16,
            intent: FieldIntent::Custom,
            kind: crate::ArgKind::Undeclared,
        },
        FieldDescriptor {
            name: "b",
            canonical_type: "u8",
            size: 1,
            offset: 17,
            intent: FieldIntent::Custom,
            kind: crate::ArgKind::Undeclared,
        },
    ];

    #[test]
    fn compatibility_explain_append_counts_fields() {
        let older = LayoutManifest {
            name: "T",
            disc: 1,
            version: 1,
            layout_id: [1; 8],
            total_size: 17,
            has_dynamic_tail: false,
            field_count: 1,
            fields: APPEND_OLD,
        };
        let newer = LayoutManifest {
            name: "T",
            disc: 1,
            version: 2,
            layout_id: [2; 8],
            total_size: 18,
            has_dynamic_tail: false,
            field_count: 2,
            fields: APPEND_NEW,
        };
        let exp = CompatibilityExplain::between(&older, &newer);
        assert_eq!(exp.verdict, CompatibilityVerdict::AppendSafe);
        assert_eq!(exp.added_count, 1);
        assert_eq!(exp.added_fields[0], "b");
    }

    #[test]
    fn layout_fingerprint_deterministic() {
        let m = LayoutManifest {
            name: "X",
            disc: 1,
            version: 1,
            layout_id: [5; 8],
            total_size: 16,
            has_dynamic_tail: false,
            field_count: 0,
            fields: &[],
        };
        let fp1 = LayoutFingerprint::from_manifest(&m);
        let fp2 = LayoutFingerprint::from_manifest(&m);
        assert_eq!(fp1.wire_hash, fp2.wire_hash);
        assert_eq!(fp1.semantic_hash, fp2.semantic_hash);
    }

    static FP_CUSTOM: &[FieldDescriptor] = &[FieldDescriptor {
        name: "x",
        canonical_type: "u8",
        size: 1,
        offset: 16,
        intent: FieldIntent::Custom,
        kind: crate::ArgKind::Undeclared,
    }];
    static FP_BALANCE: &[FieldDescriptor] = &[FieldDescriptor {
        name: "x",
        canonical_type: "u8",
        size: 1,
        offset: 16,
        intent: FieldIntent::Balance,
        kind: crate::ArgKind::Undeclared,
    }];

    #[test]
    fn layout_fingerprint_differs_on_intent_change() {
        let m1 = LayoutManifest {
            name: "T",
            disc: 1,
            version: 1,
            layout_id: [1; 8],
            total_size: 17,
            has_dynamic_tail: false,
            field_count: 1,
            fields: FP_CUSTOM,
        };
        let m2 = LayoutManifest {
            name: "T",
            disc: 1,
            version: 1,
            layout_id: [1; 8],
            total_size: 17,
            has_dynamic_tail: false,
            field_count: 1,
            fields: FP_BALANCE,
        };
        let fp1 = LayoutFingerprint::from_manifest(&m1);
        let fp2 = LayoutFingerprint::from_manifest(&m2);
        assert_eq!(fp1.wire_hash, fp2.wire_hash);
        assert_ne!(fp1.semantic_hash, fp2.semantic_hash);
    }

    static LINT_AUTH_FIELD: &[FieldDescriptor] = &[FieldDescriptor {
        name: "auth",
        canonical_type: "[u8;32]",
        size: 32,
        offset: 16,
        intent: FieldIntent::Authority,
        kind: crate::ArgKind::Undeclared,
    }];

    #[test]
    fn lint_layout_authority_without_signer() {
        let m = LayoutManifest {
            name: "T",
            disc: 1,
            version: 1,
            layout_id: [0; 8],
            total_size: 48,
            has_dynamic_tail: false,
            field_count: 1,
            fields: LINT_AUTH_FIELD,
        };
        // Use a mutating behavior WITHOUT signer to trigger E001
        let behavior = LayoutBehavior {
            requires_signer: false,
            affects_balance: false,
            affects_authority: true,
            mutation_class: MutationClass::InPlace,
        };
        let (n, lints) = lint_layout::<8>(&m, &behavior);
        assert!(n >= 1);
        assert_eq!(lints[0].code, "E001");
    }

    #[test]
    fn lint_layout_clean_passes() {
        let m = LayoutManifest {
            name: "T",
            disc: 1,
            version: 1,
            layout_id: [0; 8],
            total_size: 48,
            has_dynamic_tail: false,
            field_count: 1,
            fields: LINT_AUTH_FIELD,
        };
        let behavior = LayoutBehavior {
            requires_signer: true,
            affects_balance: false,
            affects_authority: true,
            mutation_class: MutationClass::AuthoritySensitive,
        };
        let (n, _) = lint_layout::<8>(&m, &behavior);
        assert_eq!(n, 0);
    }

    #[test]
    fn mutation_class_properties() {
        assert!(!MutationClass::ReadOnly.is_mutating());
        assert!(MutationClass::InPlace.is_mutating());
        assert!(MutationClass::Financial.requires_snapshot());
        assert!(MutationClass::AuthoritySensitive.requires_authority());
        assert!(!MutationClass::AppendOnly.requires_authority());
    }

    static SEED_FIELD: &[FieldDescriptor] = &[FieldDescriptor {
        name: "seed",
        canonical_type: "[u8;32]",
        size: 32,
        offset: 16,
        intent: FieldIntent::PDASeed,
        kind: crate::ArgKind::Undeclared,
    }];

    #[test]
    fn layout_stability_grade_stable_with_init_only() {
        let m = LayoutManifest {
            name: "T",
            disc: 1,
            version: 1,
            layout_id: [0; 8],
            total_size: 48,
            has_dynamic_tail: false,
            field_count: 1,
            fields: SEED_FIELD,
        };
        assert_eq!(
            LayoutStabilityGrade::compute(&m),
            LayoutStabilityGrade::Stable
        );
    }

    #[test]
    fn layout_stability_grade_evolving_with_custom() {
        let m = LayoutManifest {
            name: "T",
            disc: 1,
            version: 1,
            layout_id: [0; 8],
            total_size: 17,
            has_dynamic_tail: false,
            field_count: 1,
            fields: SINGLE_FIELD,
        };
        assert_eq!(
            LayoutStabilityGrade::compute(&m),
            LayoutStabilityGrade::Evolving
        );
    }

    static GRADE_HEAVY: &[FieldDescriptor] = &[
        FieldDescriptor {
            name: "auth1",
            canonical_type: "[u8;32]",
            size: 32,
            offset: 16,
            intent: FieldIntent::Authority,
            kind: crate::ArgKind::Undeclared,
        },
        FieldDescriptor {
            name: "auth2",
            canonical_type: "[u8;32]",
            size: 32,
            offset: 48,
            intent: FieldIntent::Owner,
            kind: crate::ArgKind::Undeclared,
        },
        FieldDescriptor {
            name: "auth3",
            canonical_type: "[u8;32]",
            size: 32,
            offset: 80,
            intent: FieldIntent::Delegate,
            kind: crate::ArgKind::Undeclared,
        },
        FieldDescriptor {
            name: "bal1",
            canonical_type: "WireU64",
            size: 8,
            offset: 112,
            intent: FieldIntent::Balance,
            kind: crate::ArgKind::Undeclared,
        },
        FieldDescriptor {
            name: "bal2",
            canonical_type: "WireU64",
            size: 8,
            offset: 120,
            intent: FieldIntent::Supply,
            kind: crate::ArgKind::Undeclared,
        },
        FieldDescriptor {
            name: "bal3",
            canonical_type: "WireU64",
            size: 8,
            offset: 128,
            intent: FieldIntent::Balance,
            kind: crate::ArgKind::Undeclared,
        },
    ];

    #[test]
    fn layout_stability_grade_unsafe_to_evolve_heavy() {
        let m = LayoutManifest {
            name: "T",
            disc: 1,
            version: 1,
            layout_id: [0; 8],
            total_size: 136,
            has_dynamic_tail: false,
            field_count: 6,
            fields: GRADE_HEAVY,
        };
        let grade = LayoutStabilityGrade::compute(&m);
        assert_eq!(grade, LayoutStabilityGrade::UnsafeToEvolve);
    }

    #[test]
    fn field_intent_new_variants_coverage() {
        assert_eq!(FieldIntent::PDASeed.name(), "pda_seed");
        assert_eq!(FieldIntent::Version.name(), "version");
        assert_eq!(FieldIntent::Bump.name(), "bump");
        assert_eq!(FieldIntent::Status.name(), "status");
        assert!(FieldIntent::Owner.is_authority_sensitive());
        assert!(FieldIntent::Delegate.is_authority_sensitive());
        assert!(FieldIntent::Threshold.is_governance());
        assert!(FieldIntent::Bump.is_init_only());
        assert!(FieldIntent::PDASeed.is_init_only());
        assert!(FieldIntent::Supply.is_monetary());
    }

    #[test]
    fn refine_verdict_softens_with_rebuildable_segments() {
        let advice = [
            SegmentAdvice {
                id: [0; 4],
                size: 100,
                role: SegmentRoleHint::Cache,
                must_preserve: false,
                clearable: true,
                rebuildable: true,
                append_only: false,
                immutable: false,
            },
            SegmentAdvice {
                id: [0; 4],
                size: 0,
                role: SegmentRoleHint::Unclassified,
                must_preserve: false,
                clearable: false,
                rebuildable: false,
                append_only: false,
                immutable: false,
            },
        ];
        let report = SegmentMigrationReport {
            advice,
            count: 1,
            preserve_bytes: 0,
            clearable_bytes: 100,
            rebuildable_bytes: 100,
        };
        let refined = CompatibilityVerdict::MigrationRequired.refine_with_roles(&report);
        assert_eq!(refined, CompatibilityVerdict::AppendSafe);
    }

    #[test]
    fn refine_verdict_escalates_with_immutable_segment() {
        let advice = [SegmentAdvice {
            id: [0; 4],
            size: 50,
            role: SegmentRoleHint::Audit,
            must_preserve: true,
            clearable: false,
            rebuildable: false,
            append_only: true,
            immutable: true,
        }];
        let report = SegmentMigrationReport {
            advice,
            count: 1,
            preserve_bytes: 50,
            clearable_bytes: 0,
            rebuildable_bytes: 0,
        };
        let refined = CompatibilityVerdict::AppendSafe.refine_with_roles(&report);
        assert_eq!(refined, CompatibilityVerdict::MigrationRequired);
    }

    #[test]
    #[cfg(feature = "policy")]
    fn lint_policy_financial_mismatch() {
        let behavior = LayoutBehavior {
            requires_signer: true,
            affects_balance: true,
            affects_authority: false,
            mutation_class: MutationClass::Financial,
        };
        let (n, lints) = lint_policy::<8>(&behavior, hopper_core::policy::PolicyClass::Write);
        assert!(n >= 1);
        assert_eq!(lints[0].code, "W005");
    }

    #[test]
    #[cfg(feature = "policy")]
    fn lint_policy_reverse_mismatch() {
        let behavior = LayoutBehavior {
            requires_signer: true,
            affects_balance: false,
            affects_authority: false,
            mutation_class: MutationClass::InPlace,
        };
        let (n, lints) = lint_policy::<8>(&behavior, hopper_core::policy::PolicyClass::Financial);
        assert!(n >= 1);
        assert_eq!(lints[0].code, "W006");
    }

    #[test]
    #[cfg(feature = "policy")]
    fn lint_policy_clean_when_aligned() {
        let behavior = LayoutBehavior {
            requires_signer: true,
            affects_balance: true,
            affects_authority: false,
            mutation_class: MutationClass::Financial,
        };
        let (n, _) = lint_policy::<8>(&behavior, hopper_core::policy::PolicyClass::Financial);
        assert_eq!(n, 0);
    }

    #[test]
    fn display_field_intent() {
        extern crate alloc;
        use alloc::format;
        assert_eq!(format!("{}", FieldIntent::Balance), "balance");
        assert_eq!(format!("{}", FieldIntent::Authority), "authority");
    }

    #[test]
    fn display_mutation_class() {
        extern crate alloc;
        use alloc::format;
        assert_eq!(format!("{}", MutationClass::Financial), "financial");
        assert_eq!(format!("{}", MutationClass::ReadOnly), "read-only");
    }

    #[test]
    fn display_layout_stability_grade() {
        extern crate alloc;
        use alloc::format;
        assert_eq!(format!("{}", LayoutStabilityGrade::Stable), "stable");
        assert_eq!(
            format!("{}", LayoutStabilityGrade::UnsafeToEvolve),
            "unsafe-to-evolve"
        );
    }

    #[test]
    fn display_compatibility_verdict() {
        extern crate alloc;
        use alloc::format;
        assert_eq!(format!("{}", CompatibilityVerdict::Identical), "identical");
        assert_eq!(
            format!("{}", CompatibilityVerdict::MigrationRequired),
            "migration-required"
        );
    }

    #[test]
    fn display_layout_fingerprint() {
        extern crate alloc;
        use alloc::format;
        let fp = LayoutFingerprint {
            wire_hash: [0xAB, 0xCD, 0, 0, 0, 0, 0, 0],
            semantic_hash: [0, 0, 0, 0, 0, 0, 0xFF, 0x01],
        };
        let s = format!("{}", fp);
        assert!(s.starts_with("wire=abcd"));
        assert!(s.contains("sem="));
        assert!(s.ends_with("ff01"));
    }

    #[test]
    fn display_receipt_profile() {
        extern crate alloc;
        use alloc::format;
        let rp = ReceiptProfile {
            name: "test",
            expected_phase: "Mutate",
            expects_balance_change: true,
            expects_authority_change: false,
            expects_journal_append: false,
            min_changed_fields: 2,
        };
        let s = format!("{}", rp);
        assert!(s.contains("test"));
        assert!(s.contains("Mutate"));
        assert!(s.contains("balance"));
        assert!(s.contains("min_fields=2"));
    }

    #[test]
    fn display_idl_segment_descriptor() {
        extern crate alloc;
        use alloc::format;
        let sd = IdlSegmentDescriptor {
            name: "core",
            role: "Core",
            append_only: false,
            rebuildable: false,
            must_preserve: true,
        };
        let s = format!("{}", sd);
        assert!(s.contains("core"));
        assert!(s.contains("Core"));
        assert!(s.contains("must-preserve"));
        assert!(!s.contains("append-only"));
    }

    #[test]
    fn classify_seed_recognizes_literals_accounts_and_args() {
        // Byte-string and string literals carry their inner text.
        assert_eq!(classify_seed("b\"vault\""), SeedPart::Literal("vault"));
        assert_eq!(classify_seed("\"registry\""), SeedPart::Literal("registry"));

        // Account references in their common spellings all resolve to the name.
        assert_eq!(classify_seed("authority"), SeedPart::Account("authority"));
        assert_eq!(
            classify_seed("authority.key()"),
            SeedPart::Account("authority")
        );
        assert_eq!(
            classify_seed("authority.as_ref()"),
            SeedPart::Account("authority")
        );
        assert_eq!(
            classify_seed("authority.key().as_ref()"),
            SeedPart::Account("authority")
        );
        assert_eq!(
            classify_seed("authority.pubkey()"),
            SeedPart::Account("authority")
        );

        // Args encoded as little/big-endian bytes resolve to the arg name.
        assert_eq!(classify_seed("nonce.to_le_bytes()"), SeedPart::Arg("nonce"));
        assert_eq!(
            classify_seed("nonce.to_le_bytes().as_ref()"),
            SeedPart::Arg("nonce")
        );
        assert_eq!(classify_seed("id.to_be_bytes()"), SeedPart::Arg("id"));
        // A context borrows the array, and the macro's text may put a space
        // after the `&`.
        assert_eq!(
            classify_seed("&nonce.to_le_bytes()"),
            SeedPart::Arg("nonce")
        );
        assert_eq!(
            classify_seed("& round.to_be_bytes()"),
            SeedPart::Arg("round")
        );
        assert!(!seed_is_big_endian("&nonce.to_le_bytes()"));
        assert!(!seed_is_big_endian("nonce.to_le_bytes().as_ref()"));
        assert!(seed_is_big_endian("& round.to_be_bytes()"));
        assert!(seed_is_big_endian("id.to_be_bytes().as_ref()"));
        // The bytes of a constant integer are not an argument's. The text
        // has the constant's name and not its value.
        assert_eq!(
            classify_seed("SERIES.to_be_bytes()"),
            SeedPart::Unknown("SERIES.to_be_bytes()")
        );
        assert_eq!(
            classify_seed("& SERIES.to_le_bytes()"),
            SeedPart::Unknown("& SERIES.to_le_bytes()")
        );
        // A borrow of anything else is still not read.
        assert_eq!(classify_seed("&authority"), SeedPart::Unknown("&authority"));

        // A manifest preserves only source spelling, not a constant's value.
        // Never misclassify a Rust constant as an account and derive a wrong PDA.
        assert_eq!(
            classify_seed("CONFIG_SEED"),
            SeedPart::Unknown("CONFIG_SEED")
        );
        assert_eq!(
            classify_seed("CONFIG_SEED.as_ref()"),
            SeedPart::Unknown("CONFIG_SEED.as_ref()")
        );

        // Surrounding whitespace is tolerated.
        assert_eq!(
            classify_seed("  authority  "),
            SeedPart::Account("authority")
        );

        // Unresolvable expressions are surfaced verbatim, never silently
        // dropped (which would derive a wrong address).
        assert!(matches!(
            classify_seed("some_fn(a, b)"),
            SeedPart::Unknown(_)
        ));
        assert!(matches!(classify_seed("1 + 2"), SeedPart::Unknown(_)));
    }

    #[test]
    fn classify_seed_reads_bytes_written_in_hexadecimal() {
        assert_eq!(
            classify_seed("0x626561636f6e"),
            SeedPart::Bytes("626561636f6e")
        );
        assert!(seed_hex_bytes("626561636f6e").eq(b"beacon".iter().copied()));
        assert!(seed_hex_bytes("00fF7f").eq([0x00, 0xff, 0x7f].iter().copied()));

        // Thirty-two bytes is the longest seed there is.
        let longest = "0x0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f20";
        assert!(matches!(classify_seed(longest), SeedPart::Bytes(_)));
        assert_eq!(seed_hex_bytes(&longest[2..]).count(), 32);

        // No digits, half a byte, a letter past f, thirty-three bytes.
        for text in [
            "0x",
            "0x6",
            "0x6g",
            "0x000000000000000000000000000000000000000000000000000000000000000000",
        ] {
            assert_eq!(classify_seed(text), SeedPart::Unknown(text));
        }
    }

    #[test]
    fn account_entry_is_pda_tracks_seeds() {
        let provided = AccountEntry {
            name: "authority",
            writable: false,
            signer: true,
            layout_ref: "",
            seeds: &[],
            address: None,
            variants: &[],
        };
        let pda = AccountEntry {
            name: "vault",
            writable: true,
            signer: false,
            layout_ref: "Vault",
            seeds: &["b\"vault\"", "authority.key().as_ref()"],
            address: None,
            variants: &[],
        };
        assert!(!provided.is_pda());
        assert!(pda.is_pda());
        assert!(!AccountEntry::PROVIDED.is_pda());
        assert!(AccountEntry::PROVIDED.address.is_none());
    }

    #[test]
    fn address_text_preserves_every_leading_zero() {
        extern crate alloc;
        use alloc::string::ToString;
        for zeros in 0..=32 {
            let mut bytes = [255; 32];
            bytes[..zeros].fill(0);
            let text = Base58Address(bytes).to_string();
            assert_eq!(Base58Address::parse(&text).unwrap().0, bytes);
        }
        for invalid in [
            "1".repeat(31),
            "1".repeat(33),
            "z".repeat(44),
            "2".repeat(45),
            "1".repeat(31) + "0",
            "1".repeat(31) + "é",
        ] {
            assert!(Base58Address::parse(&invalid).is_none());
        }
    }

    #[test]
    fn an_address_prints_as_base58() {
        extern crate alloc;
        use alloc::string::ToString;
        // Every leading zero byte is a `1`.
        assert_eq!(
            Base58Address([0; 32]).to_string(),
            "11111111111111111111111111111111"
        );
        let mut one = [0u8; 32];
        one[31] = 1;
        assert_eq!(
            Base58Address(one).to_string(),
            "11111111111111111111111111111112"
        );
        assert_eq!(
            Base58Address([
                6, 221, 246, 225, 215, 101, 161, 147, 217, 203, 225, 70, 206, 235, 121, 172, 28,
                180, 133, 237, 95, 91, 55, 145, 58, 140, 245, 133, 126, 255, 0, 169,
            ])
            .to_string(),
            "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"
        );
        assert_eq!(
            Base58Address([
                6, 167, 213, 23, 24, 123, 209, 102, 53, 218, 212, 4, 85, 253, 194, 192, 193, 36,
                198, 143, 33, 86, 117, 165, 219, 186, 203, 95, 8, 0, 0, 0,
            ])
            .to_string(),
            "Sysvar1nstructions1111111111111111111111111"
        );
        // The largest address is the longest text: 44 digits.
        assert_eq!(Base58Address([255; 32]).to_string().len(), 44);
    }

    #[test]
    fn the_export_writes_a_fixed_address_into_its_row() {
        static ACCOUNTS: &[AccountEntry] = &[
            AccountEntry {
                name: "payer",
                writable: true,
                signer: true,
                layout_ref: "",
                seeds: &[],
                address: None,
                variants: &[],
            },
            AccountEntry {
                name: "vault",
                writable: true,
                signer: false,
                layout_ref: "",
                seeds: &["b\"vault\""],
                address: None,
                variants: &[],
            },
            AccountEntry {
                name: "system_program",
                writable: false,
                signer: false,
                layout_ref: "",
                seeds: &[],
                address: None,
                variants: &[],
            },
        ];
        static INSTRUCTIONS: &[InstructionDescriptor] = &[
            InstructionDescriptor {
                returns: None,
                name: "open",
                tag: 0,
                discriminator: &[0],
                args: &[],
                accounts: ACCOUNTS,
                remaining_accounts: None,
                capabilities: &[],
                policy_pack: "",
                receipt_expected: false,
                strict_writes: false,
                write_ranges: &[],
                parametric_write_ranges: &[],
                mutation_complete: false,
                lamport_accounts: &[],
                cu_estimate: 0,
            },
            InstructionDescriptor {
                returns: None,
                name: "close",
                tag: 1,
                discriminator: &[1],
                args: &[],
                accounts: ACCOUNTS,
                remaining_accounts: None,
                capabilities: &[],
                policy_pack: "",
                receipt_expected: false,
                strict_writes: false,
                write_ranges: &[],
                parametric_write_ranges: &[],
                mutation_complete: false,
                lamport_accounts: &[],
                cu_estimate: 0,
            },
        ];
        let mut manifest = ProgramManifest::empty();
        manifest.instructions = INSTRUCTIONS;
        // Nothing to write leaves the rows the program compiled.
        let same = manifest.with_account_addresses(&[]);
        assert!(core::ptr::eq(same.instructions, INSTRUCTIONS));

        let written = manifest.with_account_addresses(&[
            ("open", "system_program", [0; 32]),
            // A derived account keeps its seeds and gets no address.
            ("open", "vault", [7; 32]),
            // No such instruction, and no such account.
            ("shut", "system_program", [1; 32]),
            ("open", "stranger", [2; 32]),
        ]);
        let open = written.instructions[0].accounts;
        assert_eq!(open[0].address, None);
        assert_eq!(open[1].address, None);
        assert_eq!(open[1].seeds, &["b\"vault\""]);
        assert_eq!(open[2].address, Some([0; 32]));
        // The other instruction has the same accounts and was not named.
        let close = written.instructions[1].accounts;
        assert_eq!(close[2].address, None);
        // And the rows the program compiled are as they were.
        assert_eq!(ACCOUNTS[2].address, None);

        extern crate alloc;
        let json = alloc::format!("{}", crate::codama::ManifestJson(&written));
        assert_eq!(
            json.matches("\"address\": \"11111111111111111111111111111111\"")
                .count(),
            1,
            "{json}"
        );
    }

    #[test]
    fn the_export_writes_a_fixed_address_into_a_group_row() {
        extern crate alloc;
        const fn account(
            name: &'static str,
            variants: &'static [ChoiceVariant],
        ) -> GroupAccountDescriptor {
            GroupAccountDescriptor {
                name,
                writable: false,
                signer: false,
                variants,
                address: None,
            }
        }
        const fn group(
            name: &'static str,
            group: &'static str,
            accounts: &'static [GroupAccountDescriptor],
        ) -> AccountGroupDescriptor {
            AccountGroupDescriptor {
                name,
                group,
                accounts,
                min: 0,
                max: 2,
            }
        }
        const fn instruction(
            name: &'static str,
            tag: u8,
            groups: &'static [AccountGroupDescriptor],
        ) -> InstructionDescriptor {
            InstructionDescriptor {
                returns: None,
                name,
                tag,
                discriminator: &[],
                args: &[],
                accounts: &[],
                remaining_accounts: Some(RemainingAccountsDescriptor { max: 16, groups }),
                capabilities: &[],
                policy_pack: "",
                receipt_expected: false,
                strict_writes: false,
                write_ranges: &[],
                parametric_write_ranges: &[],
                mutation_complete: false,
                lamport_accounts: &[],
                cu_estimate: 0,
            }
        }
        // A market stall: its till, the warden who may or may not sign,
        // and a scale and a bell that every stall shares.
        static EITHER: &[ChoiceVariant] = &[
            ChoiceVariant {
                name: "Sworn",
                signer: true,
            },
            ChoiceVariant {
                name: "Named",
                signer: false,
            },
        ];
        static STALL: &[GroupAccountDescriptor] = &[
            account("till", &[]),
            account("warden", EITHER),
            account("scale", &[]),
            account("bell", &[]),
        ];
        static GATE: &[GroupAccountDescriptor] = &[account("post", &[]), account("lamp", &[])];
        static OPEN: &[AccountGroupDescriptor] = &[
            group("stalls", "Stall", STALL),
            group("gates", "Gate", GATE),
            // Its keys do not say what its accounts are.
            group("carts", "", &[]),
        ];
        static SHUT: &[AccountGroupDescriptor] = &[group("stalls", "Stall", STALL)];
        static INSTRUCTIONS: &[InstructionDescriptor] =
            &[instruction("open", 0, OPEN), instruction("shut", 1, SHUT)];
        let mut manifest = ProgramManifest::empty();
        manifest.instructions = INSTRUCTIONS;
        // Nothing to write leaves the rows the program compiled.
        let same = manifest.with_group_addresses(&[]);
        assert!(core::ptr::eq(same.instructions, INSTRUCTIONS));

        let written = manifest.with_group_addresses(&[
            ("open", "stalls", "scale", [5; 32]),
            ("open", "stalls", "bell", [0; 32]),
            // A hand-written row may fix a choice. It is asked for anyway.
            ("open", "stalls", "warden", [9; 32]),
            ("open", "gates", "post", [6; 32]),
            ("open", "gates", "lamp", [7; 32]),
            // No such account, group or instruction.
            ("open", "stalls", "stranger", [1; 32]),
            ("open", "pens", "scale", [2; 32]),
            ("open", "carts", "scale", [3; 32]),
            ("sweep", "stalls", "scale", [4; 32]),
        ]);
        let groups = |index: usize| {
            written.instructions[index]
                .remaining_accounts
                .unwrap()
                .groups
        };
        let stalls = &groups(0)[0];
        let addresses: alloc::vec::Vec<_> = stalls.accounts.iter().map(|a| a.address).collect();
        assert_eq!(
            addresses,
            [None, Some([9; 32]), Some([5; 32]), Some([0; 32])]
        );
        // The names, flags and variants are the ones the program compiled.
        assert_eq!(stalls.accounts[1].variants, EITHER);
        assert_eq!((stalls.min, stalls.max, stalls.group), (0, 2, "Stall"));

        // A client writes the scale and the bell and asks for the rest.
        let fixed: alloc::vec::Vec<_> = stalls
            .accounts
            .iter()
            .map(|account| stalls.fixed_address(account))
            .collect();
        assert_eq!(fixed, [None, None, Some([5; 32]), Some([0; 32])]);
        assert_eq!(stalls.asked_len(), 2);

        // Every account of a gate is fixed, so every one is asked for: its
        // keys would hold nothing otherwise.
        let gates = &groups(0)[1];
        assert_eq!(gates.accounts[0].address, Some([6; 32]));
        assert_eq!(gates.accounts[1].address, Some([7; 32]));
        assert!(gates
            .accounts
            .iter()
            .all(|account| gates.fixed_address(account).is_none()));
        assert_eq!(gates.asked_len(), 2);

        // A group that does not say its accounts is as it was, and so is
        // the instruction nothing named.
        assert!(core::ptr::eq(groups(0)[2].accounts, OPEN[2].accounts));
        assert!(core::ptr::eq(groups(1), SHUT));
        assert_eq!(SHUT[0].asked_len(), 4);
        // And the rows the program compiled are as they were.
        assert!(STALL.iter().all(|account| account.address.is_none()));

        let json = alloc::format!("{}", crate::codama::ManifestJson(&written));
        assert!(
            json.contains(
                "{ \"name\": \"scale\", \"writable\": false, \"signer\": false, \
                 \"address\": \"LbUiWL3xVV8hTFYBVdbTNrpDo41NKS6o3LHHuDzjfcY\" }"
            ),
            "{json}"
        );
        assert_eq!(json.matches("\"address\": \"").count(), 5, "{json}");
    }

    #[test]
    fn seed_bytes_go_into_the_text_that_does_not_say_them() {
        const fn account(name: &'static str, seeds: &'static [&'static str]) -> AccountEntry {
            AccountEntry {
                name,
                writable: false,
                signer: false,
                layout_ref: "",
                seeds,
                address: None,
                variants: &[],
            }
        }
        const fn instruction(
            name: &'static str,
            tag: u8,
            accounts: &'static [AccountEntry],
        ) -> InstructionDescriptor {
            InstructionDescriptor {
                returns: None,
                name,
                tag,
                discriminator: &[],
                args: &[],
                accounts,
                remaining_accounts: None,
                capabilities: &[],
                policy_pack: "",
                receipt_expected: false,
                strict_writes: false,
                write_ranges: &[],
                parametric_write_ranges: &[],
                mutation_complete: false,
                lamport_accounts: &[],
                cu_estimate: 0,
            }
        }
        static ACCOUNTS: &[AccountEntry] = &[
            account("keeper", &[]),
            account(
                "lantern",
                &[
                    "LANTERN",
                    "keeper.address().as_array()",
                    "&SERIES.to_be_bytes()",
                    "b\"a\\x01\"",
                    "b\"plain\"",
                    "&round.to_le_bytes()",
                    "marks::WIDE",
                ],
            ),
        ];
        static INSTRUCTIONS: &[InstructionDescriptor] = &[
            instruction("post", 0, ACCOUNTS),
            instruction("lose", 1, ACCOUNTS),
        ];
        let mut manifest = ProgramManifest::empty();
        manifest.instructions = INSTRUCTIONS;

        // Nothing to write leaves the rows the program compiled, and so
        // does a list that lands nowhere.
        let same = manifest.with_seed_bytes(&[]);
        assert!(core::ptr::eq(same.instructions, INSTRUCTIONS));
        let missed = manifest.with_seed_bytes(&[
            // No such instruction, account or seed.
            ("shut", "lantern", 0, b"x".as_slice()),
            ("post", "stranger", 0, b"x".as_slice()),
            ("post", "lantern", 9, b"x".as_slice()),
            // No bytes, and more than a seed can have.
            ("post", "lantern", 0, &[]),
            ("post", "lantern", 0, &[7; 33]),
            // An account, a plain literal and an argument say what they are.
            ("post", "lantern", 1, b"x".as_slice()),
            ("post", "lantern", 4, b"x".as_slice()),
            ("post", "lantern", 5, b"x".as_slice()),
        ]);
        assert!(core::ptr::eq(missed.instructions, INSTRUCTIONS));

        let written = manifest.with_seed_bytes(&[
            ("post", "lantern", 0, b"lantern/east 1".as_slice()),
            ("post", "lantern", 2, &[0x01, 0x02]),
            ("post", "lantern", 3, &[b'a', 0x01]),
            ("post", "lantern", 6, &[0xff; 32]),
        ]);
        let seeds = written.instructions[0].accounts[1].seeds;
        assert_eq!(
            seeds,
            &[
                "b\"lantern/east 1\"",
                "keeper.address().as_array()",
                "0x0102",
                "0x6101",
                "b\"plain\"",
                "&round.to_le_bytes()",
                "0xffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
            ]
        );
        // Each reads back as the bytes it was given.
        assert_eq!(classify_seed(seeds[0]), SeedPart::Literal("lantern/east 1"));
        assert_eq!(classify_seed(seeds[2]), SeedPart::Bytes("0102"));
        let SeedPart::Bytes(digits) = classify_seed(seeds[3]) else {
            panic!("{}", seeds[3]);
        };
        assert!(seed_hex_bytes(digits).eq([b'a', 0x01]));
        let SeedPart::Bytes(digits) = classify_seed(seeds[6]) else {
            panic!("{}", seeds[6]);
        };
        assert!(seed_hex_bytes(digits).eq([0xff; 32]));
        // The account next to it is the row the program compiled.
        assert!(written.instructions[0].accounts[0].seeds.is_empty());
        // The instruction that was not named has the rows it had, and so
        // does the program.
        assert!(core::ptr::eq(written.instructions[1].accounts, ACCOUNTS));
        assert_eq!(ACCOUNTS[1].seeds[0], "LANTERN");
    }

    // -----------------------------------------------------------------------
    // Contention profile
    // -----------------------------------------------------------------------

    /// Superseded 2026-09-03. This test used to assert 100M/12M, which was
    /// wrong on BOTH terms: SIMD-0286's 100M is the 400 ms regime's scaled
    /// block ceiling, and 12M is the 200 ms regime's UNSCALED account
    /// ceiling, a pair that has never been live together. Mainnet moved to
    /// 350 ms (2026-08-21) then 300 ms (2026-08-28), and SIMD-0525 rescales
    /// both ceilings with slot time. The live pair is 30M/75M; the
    /// derivation is pinned by `slot_regime_cost_limits_match_agave`.
    #[test]
    fn contention_reference_limits_match_mainnet_after_simd_0525() {
        let (account, block) =
            cost_model::MAINNET_OBSERVED_REGIME.cost_limits(cost_model::MAINNET_OBSERVED_100M_GATE);
        assert_eq!(cost_model::MAX_BLOCK_UNITS, block);
        assert_eq!(cost_model::MAX_WRITABLE_ACCOUNT_UNITS, account);
        assert_eq!((account, block), (30_000_000, 75_000_000));
    }

    /// admin (signer, ro) / config (writable, has a declared byte range) /
    /// fee_sink (writable, lamport permission only) / treasury (writable,
    /// NEITHER, the demotable one) / clock (ro).
    static CONTENTION_ACCOUNTS: &[AccountEntry] = &[
        AccountEntry {
            name: "admin",
            writable: false,
            signer: true,
            layout_ref: "",
            seeds: &[],
            address: None,
            variants: &[],
        },
        AccountEntry {
            name: "config",
            writable: true,
            signer: false,
            layout_ref: "Config",
            seeds: &[],
            address: None,
            variants: &[],
        },
        AccountEntry {
            name: "fee_sink",
            writable: true,
            signer: false,
            layout_ref: "",
            seeds: &[],
            address: None,
            variants: &[],
        },
        AccountEntry {
            name: "treasury",
            writable: true,
            signer: false,
            layout_ref: "",
            seeds: &[],
            address: None,
            variants: &[],
        },
        AccountEntry {
            name: "clock",
            writable: false,
            signer: false,
            layout_ref: "",
            seeds: &[],
            address: None,
            variants: &[],
        },
    ];

    fn contention_descriptor(mutation_complete: bool) -> InstructionDescriptor {
        InstructionDescriptor {
            returns: None,
            name: "collect_fees",
            tag: 7,
            discriminator: &[7],
            args: &[],
            accounts: CONTENTION_ACCOUNTS,
            remaining_accounts: None,
            capabilities: &[],
            policy_pack: "",
            receipt_expected: false,
            strict_writes: true,
            // Only `config` (index 1) carries a declared data range.
            write_ranges: &[WriteRange {
                account_index: 1,
                offset: 16,
                size: 8,
            }],
            parametric_write_ranges: &[],
            mutation_complete,
            // Only `fee_sink` (index 2) carries lamport permission.
            lamport_accounts: &[2],
            cu_estimate: 0,
        }
    }

    #[test]
    fn contention_profile_counts_locks_and_demotions() {
        let profile = contention_descriptor(true).contention_profile();
        assert_eq!(profile.declared_writable, 3, "config, fee_sink, treasury");
        // `treasury` has no data range and no lamport permission, so a
        // mutation-complete write set proves it is never mutated.
        assert_eq!(profile.effective_writable, 2);
        assert_eq!(profile.demoted(), 1);
        assert_eq!(profile.signers, 1);
        assert!(profile.demotion_available);
        // Provably read-only spans every NON-SIGNER account the write set
        // clears, whatever flag the manifest declares: `treasury` and
        // `clock`. `config` (data range) and `fee_sink` (lamport
        // permission) are not provable; `admin` is excluded as a signer
        // even though nothing in the write set touches it, because the fee
        // payer must stay writable at the transaction level.
        assert_eq!(profile.provably_read_only, 2);
        // Over-marking costs ONE flat lock per account, never that count
        // multiplied by how many slots happen to be provable, since the
        // leader charges per unique writable key in a transaction.
        assert_eq!(
            ContentionProfile::cost_per_over_marked_account(),
            cost_model::WRITE_LOCK_UNITS
        );

        // The demotion is worth exactly one write lock.
        assert_eq!(profile.declared_write_lock_cost(), 900); // 3 * 300
        assert_eq!(profile.effective_write_lock_cost(), 600); // 2 * 300
        assert_eq!(
            profile.write_lock_cost_saved(),
            cost_model::WRITE_LOCK_UNITS
        );
        assert_eq!(profile.signature_cost(), 720);
        assert_eq!(profile.declared_lock_and_signature_cost(), 600 + 720);
        // This fixture accepts no caller-supplied suffix accounts.
        assert_eq!(profile.remaining_accounts_max, 0);
        assert_eq!(profile.remaining_accounts_worst_case_lock_cost(), 0);
    }

    /// `mutation_complete` without `strict_writes` carries no authority:
    /// the byte ranges were never enforced. A manifest is just JSON and
    /// both keys default permissively, so a hand-written one can claim the
    /// former without the latter, demoting on it would tell a client to
    /// send genuinely-written accounts read-only.
    #[test]
    fn a_complete_claim_without_enforcement_demotes_nothing() {
        let mut descriptor = contention_descriptor(true);
        descriptor.strict_writes = false;
        let profile = descriptor.contention_profile();
        assert_eq!(profile.declared_writable, 3);
        assert_eq!(
            profile.effective_writable, 3,
            "unenforced ranges prove nothing"
        );
        assert_eq!(profile.provably_read_only, 0);
        assert!(!profile.demotion_available);
        // And the per-account rule agrees.
        assert!(
            descriptor.effective_writable(3, true),
            "treasury stays writable"
        );
    }

    #[test]
    fn contention_profile_never_demotes_without_a_complete_write_set() {
        // Same accounts and ranges, but the lamport dimension was not
        // declared: demotion is unsound (an undeclared account could still
        // legitimately receive lamports), so every declared lock is charged.
        let profile = contention_descriptor(false).contention_profile();
        assert_eq!(profile.declared_writable, 3);
        assert_eq!(profile.effective_writable, 3, "no demotion without proof");
        assert_eq!(profile.demoted(), 0);
        assert_eq!(profile.write_lock_cost_saved(), 0);
        assert!(!profile.demotion_available);
        // Nothing is PROVABLY read-only either: without the lamport
        // dimension the write set cannot rule out a lamport-only mutation.
        assert_eq!(profile.provably_read_only, 0);
    }

    /// The profile's per-account demotion decisions must be exactly the
    /// ones `effective_writable` hands generated clients, the profile is
    /// a summary of that rule, never a second implementation of it. A
    /// published contention figure that disagreed with the account flags
    /// the client actually emits would be worse than no figure at all.
    #[test]
    fn profile_counts_match_the_per_account_demotion_rule() {
        for mutation_complete in [false, true] {
            let descriptor = contention_descriptor(mutation_complete);
            let profile = descriptor.contention_profile();

            let mut declared = 0u32;
            let mut effective = 0u32;
            let mut signers = 0u32;
            for (index, account) in descriptor.accounts.iter().enumerate() {
                if account.signer {
                    signers += 1;
                }
                if account.writable {
                    declared += 1;
                    if descriptor.effective_writable(index, true) {
                        effective += 1;
                    }
                }
            }
            assert_eq!(profile.declared_writable, declared);
            assert_eq!(profile.effective_writable, effective);
            assert_eq!(profile.signers, signers);
            assert_eq!(profile.demotion_available, mutation_complete);
        }
    }

    /// The slot-regime table must mirror Agave's `SLOT_PARAMS_*` exactly,
    /// including the SIMD-0286 100/60 scaling. Agave pins this itself with
    /// `test_cost_limits_scaling_matches_simd_0525`; this is our copy of
    /// that invariant, because getting it wrong publishes a false ceiling.
    #[test]
    fn slot_regime_cost_limits_match_agave() {
        use cost_model::SlotTimeRegime as R;
        // Base tables: (account, block) per regime, ungated.
        assert_eq!(R::Ms400.base_cost_limits(), (24_000_000, 60_000_000));
        assert_eq!(R::Ms350.base_cost_limits(), (21_000_000, 52_500_000));
        assert_eq!(R::Ms300.base_cost_limits(), (18_000_000, 45_000_000));
        assert_eq!(R::Ms250.base_cost_limits(), (15_000_000, 37_500_000));
        assert_eq!(R::Ms200.base_cost_limits(), (12_000_000, 30_000_000));

        // With the SIMD-0286 gate, both terms scale by 100/60.
        assert_eq!(R::Ms400.cost_limits(true), (40_000_000, 100_000_000));
        assert_eq!(R::Ms350.cost_limits(true), (35_000_000, 87_500_000));
        assert_eq!(R::Ms300.cost_limits(true), (30_000_000, 75_000_000));
        assert_eq!(R::Ms250.cost_limits(true), (25_000_000, 62_500_000));
        assert_eq!(R::Ms200.cost_limits(true), (20_000_000, 50_000_000));

        // CU/second is the invariant the rescaling preserves: every gated
        // block ceiling divided by its slot time is 250M CU/s.
        for (regime, ms) in [
            (R::Ms400, 400u64),
            (R::Ms350, 350),
            (R::Ms300, 300),
            (R::Ms250, 250),
            (R::Ms200, 200),
        ] {
            let block = regime.cost_limits(true).1;
            assert_eq!(block * 1000 / ms, 250_000_000, "regime {ms}ms");
        }
    }

    /// The published ceilings are the OBSERVED mainnet regime's, not the
    /// 400 ms headline numbers. 100,000,000 / 12,000,000 would both be
    /// wrong: the first is the 400 ms gated block ceiling (mainnet left
    /// 400 ms on 2026-08-21), the second is the 200 ms base account
    /// ceiling (never live).
    #[test]
    fn published_ceilings_track_the_observed_mainnet_regime() {
        assert_eq!(
            cost_model::MAINNET_OBSERVED_REGIME,
            cost_model::SlotTimeRegime::Ms300
        );
        const { assert!(cost_model::MAINNET_OBSERVED_100M_GATE) };
        assert_eq!(cost_model::MAX_BLOCK_UNITS, 75_000_000);
        assert_eq!(cost_model::MAX_WRITABLE_ACCOUNT_UNITS, 30_000_000);
        assert_ne!(cost_model::MAX_BLOCK_UNITS, 100_000_000);
        assert_ne!(cost_model::MAX_WRITABLE_ACCOUNT_UNITS, 12_000_000);
    }

    #[test]
    fn loaded_data_cost_rounds_up_to_whole_pages() {
        // 8 CU per 32 KiB page, ceil, matching the cost model exactly.
        assert_eq!(cost_model::loaded_data_cost(0), 0);
        assert_eq!(cost_model::loaded_data_cost(1), 8);
        assert_eq!(cost_model::loaded_data_cost(32 * 1024), 8);
        assert_eq!(cost_model::loaded_data_cost(32 * 1024 + 1), 16);
        // The 64 MiB loaded-data ceiling costs 2048 pages * 8.
        assert_eq!(cost_model::loaded_data_cost(64 * 1024 * 1024), 16_384);
    }
}
