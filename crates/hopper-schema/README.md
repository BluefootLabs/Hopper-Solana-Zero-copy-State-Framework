# hopper-schema

Schema export, ABI fingerprinting, and migration tooling for Hopper.

The host manifest exporter resolves constant seeds and argument types
once per program. Subsequent visits borrow the same address recipes.
Keep the full exported manifest for [upgrade checks](../../docs/WRITING_HOPPER_PROGRAMS.md#checking-an-upgrade),
including both widths of a seed pair.

For a shared revision, list the account role and its constant in the
program manifest, for example `revisions = [record = CURRENT]`. Builders
use the exported fixed address with the privileges from each instruction.
The role must be a required, non-signing `UncheckedAccount`. Use distinct
roles for two versions in one instruction. See the
[client test](../../tests/revision_clients.rs).

The host exporter writes a `sharedRevisions` row even when the new body
is absent from `layouts`. It includes the bound seed, full ID, version,
mask, original size, field widths and value rules. With `fact-json`,
`revisions::Contracts::validate` checks each record PDA against the
program and its fixed instruction roles before client generation. The
[parity tests](../../audit/revision-snapshots-2026-12-17/README.md)
exercise both client commands and the seven emitted readers.

Part of the **[Hopper](https://hopperzero.dev)** framework.

This crate is how Hopper programs talk to the outside world. It turns layout
definitions into manifests, IDLs, and a Codama IDL that clients,
CLIs, and explorers can consume. It also handles version diffing and migration
planning between layout versions.

`no_std`. Manifest types do not require `std`; client generators use `alloc`
for their output buffers and strings.

## Recent additions

`LayoutManifest::kept_bump_offset()` reads the reserved `bump` field
immediately before a final tag. The SDK and generated client readers
reject zero at this offset. Both widths of a paired layout get the
check at their own offset.

Use `LayoutManifest::header_len()` for the start of an account's body.
It is zero for a `tag0` layout, which stores no header. `has_tag0()`
reads the form from the first field's offset, and `final_tag()` gives
the byte that closes a layout which stores its seeds.
`matches_tag0(data)` holds an account to the exact length and that byte,
and `identify_account` falls back to it after every fingerprint. Client
generators, the Codama IDL and the manifest JSON (`headerLen`,
`finalTag`) follow the same reading. `MigrationPlan::generate` answers
`Incompatible` because these bytes carry no independent revision. A
[signed PDA upgrade](../../docs/WRITING_HOPPER_PROGRAMS.md#upgrading-a-headerless-account)
is a separate on-chain operation that requires the original signing key.
A [managed revision](../../docs/WRITING_HOPPER_PROGRAMS.md#keeping-every-stored-key)
can instead use eight bytes freed by the new body. Read its snapshot with
`Revision::decode`. The original manifest describes the creation form only.

For an address-bound counter upgraded with
[`SharedRevision`](../../docs/WRITING_HOPPER_PROGRAMS.md#when-every-value-bit-is-in-use),
fetch the revision record with the instance. The leading byte is no longer
a plain bump. Use the generated revision reader or `SharedRevision::decode`
in a Rust client that links the program.
For `tag9`, `initial_tag()` combines the discriminator, version and epoch.
`has_seeded_tag9()` selects the exact reserved tag `0x5d`. The generated
decoders reject `0x1d`, which can identify a compact account.
The full layout ID starts at byte 1 and the body starts at byte 9.
In a 10-byte `fixed_header`, `initial_version_byte()` includes the epoch
in its top two bits. The epoch occupies its own byte for `header11` and
two for `header12`. Versions above 63 use the 11-byte encoding.
`decode_layout_header(data, manifest)` checks the discriminator, version and
full layout ID. For an RPC filter, take the first `header_prefix_len()` bytes
of `header_prefix()`. This excludes the unused bytes of the prefix buffer. The creation prefix matches epoch one. To include
legacy epoch zero, filter on the layout ID at `layout_id_offset()` and
validate the full header locally. Generated TypeScript account assertions
accept both encodings of the initial epoch and reject the two reserved values.
The untyped `decode_header` reader assumes the original 16-byte format.

In 0.6, the optional `fact-json` feature validates an exported account fact's provenance tree and portable wire layouts. Both the TypeScript client generator and the Rust program importer use this validator. [Contract format in use](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/INSTRUCTION_INTROSPECTION.md#import-a-verified-result-from-another-program)

The manifest exporter includes an `indexes` array when a state layout declares an indexed field. It records the field, addressing scheme, slots per page and lane count. `hopper-topology index-route` combines these with the exported layout ID to derive a canonical page for a logical ID. [Exported inventory manifest](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/audit/indexed-state-2026-11-28/inventory-manifest.json)

TypeScript instruction builders encode into a fresh byte array and give the Solana web3.js constructor a `Buffer` view of that allocation. This also applies to generated compute-budget instructions.

Hopper 0.6 exports optional `accountFacts` metadata from the program's declared contracts. Each step identifies its issuer, wire discriminator, body size, account roles and any parent index in the signed bytes. The generated TypeScript SDK uses these declarations when binding concrete transactions. [Policy and observer example](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-derived-facts/README.md)

With a contract rooted at the consumer, `linkAccountFacts` uses the final unsigned instruction order to fill each parent index and checks the chain through that consumer. Call it again after a wallet edits the draft. [Release publication example](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-release-registry/README.md)

For a decision with two inputs, the SDK accepts a tree such as `[publish, [reviewA, memo], [reviewB, memo]]`. Both references can point to the same memo instruction in the draft. The contract specifies the expected input count and signed index fields at each step. [Wallet example](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/INSTRUCTION_INTROSPECTION.md#require-two-independent-reviews)

In 0.6, instruction builders use the complete one- to eight-byte discriminator from the manifest. This lets two handlers share a first byte and still produce distinct messages. Rust checks the full prefix when decoding. Every generated client writes strings, vectors, optional values and a trailing byte slice after that prefix: TypeScript, Python, Rust, Kotlin, Go and C. [Generator and wire checks](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/scripts/test-borrowed-slice-clients.py)

In 0.6, borrowed `#[hopper::args]` handler parameters carry
their fixed byte width into the manifest. Client generators represent the
layout as opaque bytes; they do not infer a nested client-side struct from its
Rust name. TypeScript instruction builders check fixed byte argument lengths
before encoding, preventing short inputs from being padded or long inputs
from overlapping another argument. Rust's generated argument is `[u8; N]`.

TypeScript, Rust, Python, Kotlin, Go and C builders check bounded arguments
before emitting the instruction. Rust also generates checked decoders and
returns `Result` from bounded builders. Python represents vector elements as
exact-width `bytes` and counts string capacity in UTF-8 bytes. Scalar and
container aliases retain their manifest widths and encodings.
[Migration guide](https://hopperzero.dev/docs/migration-0-6)

## What's in here

- **Layout manifests** - Account and field wire schema for each layout.
- **Program manifests** - Program-level layouts plus instructions, events, policies, segment-role metadata, and compatibility pairs.
- **Release-interface commitments** - A canonical, const-evaluable SHA-256 commitment used by `hopper::program_manifest!` and `hopper verify --release` to bind manifest-projected interface/effect declarations to compiled ELFs.
- **Manager metadata** - `SchemaExport` and `ManagerMetadata` bridge runtime layout identity into tooling metadata.
- **Solana IDL projection** - Current specification v0.1.0 with an explicit expected program address, exact Hopper wire discriminators, current account flags, PDA seed hints, and custom zero-copy account serialization. Export fails closed when Hopper's wire or account contract cannot be represented losslessly.
- **Codama IDL** - `codama_idl::CodamaIdl` writes a Codama root node, the document the Codama library reads and its renderers generate clients from. `CodamaProjection` is the older interop subset under Hopper's own key names, and the Codama library does not read that one.
- **Address recipes** - `placement::AddressRecipe` on `ProgramManifest::address_recipes` says where an account under another program is, an associated token account for one. The Rust, Kotlin, Python, C and Go generators, the Codama IDL, `account_placement` and `derive_account` follow them. `AddressRecipe::read` reads one from its text, and `program_manifest()` carries the program's own.
- **Schema diff** - Field-level diffing between layout versions.
- **Compatibility classification** - Identical, WireCompatible, AppendSafe, MigrationRequired, or Incompatible.
- **Migration planner** - Segment-role-aware migration steps between layout versions.
- **Client generation** - TypeScript, Kotlin (`org.sol4k`), Python, Rust, Go, and C generators from program manifests. The Go generator reads repeated account groups, variant signer flags, trailing account limits and fixed-size returns from the program's declarations. Its `Resolve<Instruction>AccountsWithBumps` helper returns the required derived addresses and their canonical bumps in one pass.
- **Field intents** - Semantic annotations such as Balance, Authority, Timestamp, and Counter.
- **Field rules** (new in 0.5) - `FieldRule` carries a `#[check]` rule as written, the inclusive integer bounds it decides, and whether those bounds are the whole rule. `FieldRule::change_to` classifies a change between two releases as unchanged, tightened, widened, or rewritten, and `ManifestJsonWithRules` exports the rules under `fieldRules`.
- **Account decoding** - Header and field-level decode from raw bytes using manifest metadata.

## Schema layering

```
ProgramManifest      Rich Hopper tooling declaration
   |-- ProgramIdl           Hopper public subset
   |-- CodamaIdl            Codama root node, read by the Codama library
   |-- CodamaProjection     Interop subset under Hopper's own key names
   `-- Solana IDL v0.1.0    Lossless-only external projection
```

Code is the release source of truth: release manifests should be generated from
declarations. The library and CLI still accept supplied JSON, which must be
parsed and validated rather than assumed to be generated or authentic.

The versioned release commitment covers the declared executable interface. It
does not prove handler behavior, deployment address, artifact freshness, or
ledger deployment identity. Release evidence binds those properties
separately.

The Solana projection describes Hopper instructions in the current ecosystem
IDL shape. It does not replace Hopper's account decoder: headered layouts carry
Hopper's offset-aware header, compact layouts use `[disc][body]`, and both are
marked with custom `hopper-zero-copy-v1` serialization instead of being
mislabeled as Anchor Borsh accounts. The
projection refuses unsupported bounded wire encodings, remaining-account
contracts, unresolved or unsafe PDA seeds, unresolved fixed addresses, and
ambiguous discriminator prefixes.

Docs: <https://docs.rs/crate/hopper-schema>

## Indexed layout contracts (0.6)

For indexed pages with the ten-byte header, the index entry includes
`addressId`, the original eight PDA seed bytes in hexadecimal. The
layout's `layoutId` identifies the bytes the decoder expects at offset 2.
Other indexes derive their address from `layoutId` as before. A page's
address alone cannot distinguish the two encodings.

The manifest's `indexes` array describes the page calculation for each indexed field. A contiguous lane count uses `hopper-index-v1`. A sparse slot-bit mask uses `hopper-index-mask-v1` and includes `pageMask`; its layout ID commits to that mask. A compiled two-bank table uses `hopper-index-banks-v1`, `lanes: 2` and little-endian packed `bankBits`. Its layout ID includes the table bytes. Use the manifest from the deployed build when deriving addresses or decoding a workload. [Program and manifests for three layouts](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-record-ledger/README.md#fit-a-ledger-layout-to-its-transactions)

## Support

Public-goods support and donations can be sent to `solanadevdao.sol` /
`F42ZovBoRJZU4av5MiESVwJWnEx8ZQVFkc1RM29zMxNT`.

In 0.6, generated TypeScript clients can compare complete transactions against the same on-chain outcome checks. Instructions with optional account roles have a typed companion builder for the omissions the caller allows. The comparison returns the exact unsigned messages and the successful alternatives that require the fewest privileges by address. [Escrow client example](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-escrow/README.md#compare-settlements-that-pay-the-agreed-amount)

## License

Apache-2.0

The TypeScript generator also emits `transactions.ts`. Its `scheduleTransactions` helper groups compiled legacy, v0 and Kit v1 messages by their account grants. It preserves the order of every pair sharing a write and returns one longest chain with the blocking addresses. [Client usage](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/CLIENT_GENERATION.md#schedule-compiled-transactions)

## Bounded instruction clients (0.6)

For instructions with a matching typed context, generated TypeScript builders accept an omitted optional account. They put the executing program ID in its slot as an unsigned, read-only account. An optional automatically derived PDA is derived by default and can be omitted with explicit `null`.

Borrowed batches retain a u16 count, capacity, and fixed element width in the
manifest. TypeScript clients check element lengths; generated Rust clients
use explicit `Vec<[u8; WIDTH]>` wire elements and fallible builders. Rust
dynamic decoders check offsets, capacity, UTF-8, and complete consumption.
Regenerate affected clients and handle `Result` when upgrading. Nested
application encoders are not inferred. See [the wire contract](https://hopperzero.dev/docs/borrowed-slices).
