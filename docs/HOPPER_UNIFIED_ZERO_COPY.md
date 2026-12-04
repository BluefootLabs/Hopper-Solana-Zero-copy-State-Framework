# Hopper: One Unified Zero-Copy System

Hopper's three internal tiers (hot-path account bytes, an optional on-chain
registry, and off-chain artifacts; see
[`THREE_TIER_METADATA.md`](THREE_TIER_METADATA.md)) start from one macro
declaration. The macro generates loader traits/helpers, field offsets,
`LayoutManifest`, and a parallel `LayoutDescriptor`; the registry row delegates
to that descriptor. Existing typed loaders and the primary client generators do
not consume the descriptor directly. The application owns registry provisioning
and must explicitly invoke any upgrade gate.

This note describes the unification, the `AccountDescriptor` /
`LayoutDescriptor` one-source-of-truth model, and grounds it against the
Solana account execution model.

## The single developer-facing model

A program author writes two macros and nothing else:

```rust
// One layout declaration. Compact (1-byte disc) hot path selected here.
#[hopper::state(compact, disc = 1)]
#[repr(C)]
pub struct Vault {
    #[role = "authority"] pub authority: Address,
    #[role = "balance"]   pub balance: WireU64,
}

// One program-level profile. `governed` selects the strictest compatibility policy;
// application upgrade code must still evaluate and enforce it.
#[hopper::program(manifest = "governed")]
mod vault_program { /* ... */ }
```

From that declaration, the macro emits the zero-copy load helpers, per-field
absolute offsets (folding in the single discriminator byte), `LayoutManifest`,
and a `LayoutDescriptor` whose `registry_entry()` supplies the Tier-2 row.
Those are parallel generated surfaces, not a runtime chain in which the loader
reads the descriptor. Headered layouts
(`#[hopper::state(disc = N, version = V)]`) emit the *same*
`LayoutDescriptor` surface; the only difference is the body offset
(`HEADER_LEN` vs `COMPACT_BODY_OFFSET`). The developer chooses compact vs
headered per struct and otherwise writes identical code.

## One source of truth: `AccountDescriptor`

`hopper_core::manifest::AccountDescriptor` is a pure `const` value for registry
and optional tooling projections:

```rust
pub struct AccountDescriptor {
    pub name:        &'static str,
    pub name_hash:   [u8; 8],
    pub disc:        u8,
    pub version:     u16,
    pub body_size:   u32,
    pub min_size:    u32,
    pub body_offset: u8,    // COMPACT_BODY_OFFSET (1) or HEADER_LEN (16)
    pub layout_id:   [u8; 8],
    pub flags:       u32,   // ENTRY_FLAG_COMPACT | ENTRY_FLAG_HEADERED | ...
}
```

Two `const fn` constructors cover both shapes:

- `AccountDescriptor::compact(name, disc, version, body_size, layout_id)`,
  `body_offset = COMPACT_BODY_OFFSET = 1`, `flags = ENTRY_FLAG_COMPACT`,
  `min_size = 1 + body_size`.
- `AccountDescriptor::headered(name, disc, version, body_size, layout_id)`,
  `body_offset = HEADER_LEN = 16`, `flags = ENTRY_FLAG_HEADERED`,
  `min_size = 16 + body_size`.

`.with_dynamic_tail()` and `.deprecated()` are `const` builders that flip the
corresponding entry flag for variable-length and retired layouts.

The descriptor directly supplies these optional surfaces:

| Consumer            | Derivation                                        |
|---------------------|---------------------------------------------------|
| Tier-2 registry row | `descriptor.registry_entry() -> AccountLayoutEntry` |
| Shape helper        | `descriptor.validate(data)` (minimum len + disc only) |
| Tooling projection  | `descriptor.idl_node()` / `descriptor.fingerprint()` |
| Upgrade-gate input  | `diff_descriptors_vs_registry(&descriptors, &onchain)` |

Typed loader impls and field offsets are parallel macro outputs from the same
source declaration, not descriptor consumers. `validate_hot` is not a substitute
for the full fixed-compact or headered loader. Once a registry row is persisted,
callers must authenticate its account, verify its hashes, and compare it with
the current descriptors.

## The `LayoutDescriptor` trait

Both compact and headered layouts implement one trait:

```rust
pub trait LayoutDescriptor {
    const DESCRIPTOR: AccountDescriptor;

    fn registry_entry() -> AccountLayoutEntry {
        Self::DESCRIPTOR.registry_entry()
    }

    #[inline(always)]
    fn validate_hot(data: &[u8]) -> Result<(), ProgramError> {
        Self::DESCRIPTOR.validate(data)
    }
}
```

The macro emits `impl LayoutDescriptor for #name` in user code, referencing
`::hopper::manifest::AccountDescriptor::{compact, headered}`. No blanket impl,
no crate cycle: `hopper-core` owns the type, the macro emits the impl. This is
purely additive, the existing `CompactLayout`, `LayoutContract`, and
`SchemaExport` surfaces are untouched.

## Hot path: no manifest reads and an unchanged compact validation path

`validate_hot` (and the `AccountDescriptor::validate` it delegates to) is
`#[inline(always)]` and does exactly two checks:

1. `data.len() < min_size` → `AccountDataTooSmall`
2. `data[0] != disc` → `InvalidAccountData`

No registry fetch, no layout_id comparison, no epoch read. The descriptor is a
`const`, so the discriminator and minimum size are immediates at the call site.
The compact hot path is unchanged from the pre-unification cost: `check_owner`
+ `check_len` + `check_disc` + cast-at-offset-1.

## Off the hot path: governed upgrade compatibility

A `governed` application can classify an upgrade by comparing its *generated*
descriptors against an authenticated *on-chain* registry without leaving the
no-alloc model:

```rust
let descriptors = [<Vault as LayoutDescriptor>::DESCRIPTOR];
let onchain     = read_registry(account_data)?;       // ProgramManifestView
let compat      = diff_descriptors_vs_registry(&descriptors, &onchain);
assert!(ManifestProfile::Governed.permits_upgrade(compat));
```

`diff_descriptors_vs_registry` walks both the descriptor slice and the
zero-copy view in place (no allocation) and classifies the change:

- on-chain disc with **no** matching descriptor → `Breaking` (a layout was removed)
- descriptor with **no** on-chain row → `Additive` (a new layout)
- matched disc → `diff_entry(onchain_row, &descriptor.registry_entry())`
- result is the `worst()` (severity-max) across all rows

`ManifestProfile::Governed` admits only `Unchanged` / `Additive`;
`onchain` / `offchain` admit everything short of `Breaking`. These are
compatibility primitives, not a hook into Solana's loader-v3 upgrade path.
Hopper does not provision the registry or intercept a native loader upgrade;
the application's governed upgrade instruction or release workflow must call
the comparison and abort on a rejected result.

## What the runtime does with this

The runtime changes below are why one descriptor per layout pays off
([`ARCHITECTURE.md`](ARCHITECTURE.md) has the longer version):

- Descriptor coherence means one declaration supplies loader checks, optional
  registry data, client metadata, and upgrade-analysis inputs. Registry
  authentication and upgrade enforcement remain application work.

- Direct account mapping is active on mainnet-beta (slot 473,904,000), devnet
  and testnet, read on 2026-12-01. A program's borrow of account data is the
  validator's own buffer, with no copy into the program's input first. A
  read past the account's current length faults, and a write past it grows
  the account. That favors compact hot layouts. For a dynamic account it is
  the current length that matters, and descriptor `min_size` is only the
  floor. The loaded-data limit is still something the transaction builder
  sets. [Network compatibility](SOLANA_NETWORK.md)

- SIMD-0219, 0268 and 0339 price loaded data and account access more
  precisely. A descriptor that knows each layout's exact `min_size` and shape
  flags lets those limits be computed once, for the on-chain validator and
  the off-chain client both.

- A provisioned and verified registry's `schema_hash` / `registry_hash` can
  pin off-chain artifacts. Current generated
  clients are transport-neutral: headered readers compare the stored
  `layout_id`; compact readers check the discriminator plus exact size for a
  fixed layout or minimum prefix size for a compact-dynamic layout. Both expose
  descriptor-derived identity metadata for a caller that has a trusted registry
  or release artifact.

## What this change lands

Additive and covered by focused tests, with `no_std` / zero-copy paths kept clean:

1. `AccountDescriptor` + `LayoutDescriptor` in `hopper_core::manifest`, the
   one-source-of-truth type and trait, with `const` constructors for compact
   and headered shapes and `#[inline(always)]` len+disc validation.
2. `diff_descriptors_vs_registry`: no-alloc generated-vs-on-chain comparison
   for the governed upgrade gate.
3. Macro emission (`hopper-macros-proc`): both `#[hopper::state(compact, ...)]`
   and `#[hopper::state(...)]` (headered) emit `impl LayoutDescriptor`, and the
   compact `registry_entry()` now delegates to the descriptor so there is a
   single row builder.
4. Tests: descriptor shape/consistency, single-source registry-entry equality,
   len+disc-only validation, governed diff classification, and end-to-end
   "one descriptor feeds loader + registry + offsets" in both the compact and
   headered examples, plus a trybuild pass exercising the trait const.

## Descriptor tooling

about *coherence*, typed account validation,
fail-closed client decode, and tooling that cannot describe a different layout
than the program runs. Hopper adapts each in its own descriptor-native way
through one descriptor contract. Every API below derives from the
one `AccountDescriptor` and is `const` / `no_std` / no-alloc.

### Client decode fingerprint (`LayoutFingerprint`)

`AccountDescriptor::fingerprint() -> LayoutFingerprint` is a deterministic
16-byte identity over the *wire-identity* fields (name, disc, version, sizes,
body offset, shape flags, `layout_id`), never the `deprecated` lifecycle bit,
so deprecating a layout never changes how it decodes. Generated SDKs expose
that identity as external metadata. Their byte guards are shape-specific:
headered accounts compare the stored eight-byte `LAYOUT_ID`; compact accounts,
which store no fingerprint, require the discriminator plus either fixed exact
size or a dynamic-tail minimum prefix.

```rust
let fp = <Vault as LayoutDescriptor>::fingerprint();   // const, embeddable
// A transport-aware caller may compare `fp` with a trusted registry or release
// artifact through `decode_allowed` before invoking the generated byte decoder.
// Neither the generated SDK nor `decode_allowed` fetches or authenticates that
// external metadata.
```

This is the per-type complement to the registry's `schema_hash` / `registry_hash`
(which pin the whole artifact set): the fingerprint pins one account type.

### Loaded-accounts data-size budgeting

`min_loaded_data_size(&descriptors)` sums each layout's `min_size`;
`recommend_loaded_data_limit(&descriptors, tail_headroom, extra)` adds headroom
per dynamic-tail layout plus a flat margin. These are advisory building blocks:
current transaction builders do not emit `setLoadedAccountsDataSizeLimit`
automatically. A caller must inventory the accounts an instruction can load,
add application-specific tail headroom and margin, and clamp the saturating
result to the runtime maximum. Descriptor `min_size` should match the loader's
minimum, but this helper does not establish or enforce that equality.

### Conservative registry diff

`classify_entry_change(old, new) -> LayoutChange` is finer-grained than
`RegistryCompat`: it separates `FixedPrefixGrew` / `FixedPrefixShrank`,
`VersionBump`, `ShapeFlipped`, and `IdentityChanged`. A version bump remains
`MigrationRequired` even when the row is dynamic-tail: the registry commits no
tail capacity, policy, or reason for the bump, so classifying it as additive
would infer facts that are absent from the artifact.
`diff_descriptors_vs_registry_detailed` is a diagnostic companion to
`diff_descriptors_vs_registry`; an application that provisions a registry must
authenticate it and explicitly enforce the resulting policy decision.

### CoW / account-data-cost layout lint

Direct mapping is active on mainnet-beta, devnet and testnet (read
2026-12-01), so this applies everywhere. `AccountDescriptor::cost_profile(current_len)`
uses the observed full account-data length, clamped to `min_size`, and reports
that potential first-write `cow_copy_bytes`, a `SizeClass`
(Small/Medium/Large/VeryLarge), and whether the layout is `growable`.
`cost_lint(current_len)` returns `LargeFixedCopy` for a large fixed account and
`ExpensiveGrowth` for a currently large growable account. Pass the live
length: a small dynamic prefix can back a very large account.
Neither helper is a Mainnet CU quote.

### IDL / Codama projection building block

`AccountDescriptor::idl_node() -> DescriptorIdlNode` is a minimal, stable,
`no_std` projection (name, disc, version, body offset/size, `LayoutKind`,
dynamic-tail/deprecated flags, `layout_id`, and the `LayoutFingerprint`) available
to an IDL or Codama-style generator. The current primary CLI, IDL, and SDK
generators consume `LayoutManifest` instead; `idl_node()` is not yet their input.

### Optional off-chain metadata export (`hopper-schema`)

`hopper_schema::DescriptorMetadata` projects an `AccountDescriptor` plus a
separately supplied field wire map into an optional tooling record, and
`hopper_schema::codama::DescriptorMetadataJson` can serialize it with a
hand-written (`no_std`, no-serde) JSON emitter. This building block is tested but
is not wired into the main CLI or client-generation pipeline:

```jsonc
{
  "name": "Vault",
  "disc": 1,
  "version": 1,
  "kind": "compact",
  "bodyOffset": 1,
  "bodySize": 40,
  "fixedSize": 40,
  "minSize": 41,
  "hasDynamicTail": false,
  "deprecated": false,
  "layoutId": "abababababababab",
  "fingerprint": "…32 ASCII hex chars…",
  "loadedDataSizeRecommendation": 297,
  "fields": [ { "name": "authority", "size": 32, "offset": 1, … } ]
}
```

The primary generated SDKs embed `LayoutManifest.layout_id` as identity metadata;
they do not consume this 16-byte descriptor fingerprint record. A caller with
trusted advertised metadata can call
`hopper_schema::decode_allowed(expected, advertised)` in its own integration;
Hopper's transport-neutral generators do not fetch or authenticate a registry. The
`loadedDataSizeRecommendation` value is an input for
`setLoadedAccountsDataSizeLimit`, not an automatically emitted compute-budget
instruction. `DescriptorMetadataSetJson` emits a whole program's accounts plus
summed `minLoadedDataSize` / `recommendedLoadedDataSize` budgets. Existing
headered `SchemaExport` layouts get `descriptor()` / `descriptor_metadata()`
derived from their manifest.

### Account groups (`DescriptorGroup`)

An instruction usually takes a fixed set of accounts.
`hopper_core::manifest::DescriptorGroup` is that set as one `const` value:
a name and an ordered list of `AccountDescriptor`s, checked together.

```rust
static SETTLE: &[AccountDescriptor] = &[
    <Vault as LayoutDescriptor>::DESCRIPTOR,
    <Order as LayoutDescriptor>::DESCRIPTOR,
];
let group = DescriptorGroup::new("Settle", SETTLE);

// Each data slice is checked against the descriptor at the same position.
// The error names the index that failed.
group.validate_all(&[vault_data, order_data])?;

// One fingerprint for the whole set. It folds the member fingerprints in
// order, so adding a member or swapping two changes it.
let fingerprint = group.fingerprint();

// One loaded-data budget for the whole set.
let limit = group.recommend_loaded_data_limit(1024, 256);
```

`hopper_schema::codama::DescriptorGroupJson` writes a group as JSON: its
name, `groupFingerprint`, the members in order, and the summed
`minLoadedDataSize` and `recommendedLoadedDataSize`. Like the descriptor
metadata above, it is a standalone emitter and the primary generated
clients do not read it.

### Account expectations (`AccountExpectation`)

`AccountDescriptor::validate` is the length and discriminator test a
program makes on its hot path. A manager or a client can afford the owner
and the fingerprint as well. `expect_owned_by(owner)` turns a descriptor
into an `AccountExpectation`, and `check` and `check_decodable` answer with
an `AccountCheck`:

```rust
let expected = <Vault as LayoutDescriptor>::DESCRIPTOR.expect_owned_by(program_id);
match expected.check_decodable(&account_owner, &data, advertised_fingerprint) {
    AccountCheck::Ok => { /* decode in place */ }
    AccountCheck::WrongOwner
    | AccountCheck::TooSmall
    | AccountCheck::WrongDiscriminator
    | AccountCheck::FingerprintMismatch => { /* refuse */ }
}
```

`check` tests the owner, the size and the discriminator. `check_decodable`
also compares the fingerprint the caller was told with the descriptor's
own, the same test `decode_allowed` makes, and then looks at the account
itself. A headered account has to carry the descriptor's version and
layout id in its header. A compact account without a tail has to be
exactly the descriptor's size. A registry can advertise a new layout
while an old account still waits to be migrated, and that account is
`FingerprintMismatch`. A descriptor holds no schema epoch and no tail
invariant, so a caller that depends on either checks it separately.

## Next concrete steps

- `DescriptorIdlNode` can feed the standalone `DescriptorMetadata` /
  `DescriptorMetadataJson` emitter. Next: connect it deliberately to the primary
  manifest/IDL pipeline, with coherence tests against the parallel
  `LayoutManifest` path.
- All six generated SDK targets carry manifest layout identity and fail-closed
  byte guards. Next: add an optional authenticated metadata resolver and let
  transaction builders consume `recommend_loaded_data_limit` explicitly.
- Extend `cost_lint` with per-field hot/cold classification once field-level
  role metadata is threaded through the descriptor.
