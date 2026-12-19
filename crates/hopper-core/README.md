# hopper-systems

`abi::PermissionByte` encodes a nonempty seven-bit permission mask and
an enabled flag in one `u8`. Check `allows` before authorizing an action.
The mask remains readable through `flags` while disabled.
[Encoding and migration](../../docs/WRITING_HOPPER_PROGRAMS.md#store-a-permission-set-in-one-byte)

The nine-byte `tag9` format has a separate descriptor flag. Use
`AccountDescriptor::body_offset` to locate the first field.
`check_decodable` checks the packed discriminator, version, epoch and
eight-byte layout ID after the owner and size checks. Seeded layouts
require the exact reserved byte `0x5d`.
[Tag limits and migration](../../docs/WRITING_HOPPER_PROGRAMS.md)

A `tag0` layout has `ENTRY_FLAG_TAG0`, a body offset of zero and
`LayoutKind::Bare`. The loader and descriptor accept `min_size` and the
exact lengths in `AccountDescriptor::later`. The derive supplies these
lengths for fields added with `#[since(N)]`. When building a descriptor
by hand, use `with_later` before `expect_owned_by`. A layout with no
appended fields accepts only its original length.

With `ENTRY_FLAG_FINAL_TAG` the last byte must equal
`AccountDescriptor::final_tag()`. With `keep_bump`, the signing bump
stays at `min_size - 2` and must be nonzero. Both `validate_hot` and
`check_decodable` use these checks. The registry entry and advertised
fingerprint still describe the original layout. `Migrating` refuses
this form on either side.
[No header](../../docs/WRITING_HOPPER_PROGRAMS.md#leave-the-header-out)

Closing a program-owned account holds the source data exclusively until
the transfer, clearing and optional sentinel write finish. A read-only
recipient, outstanding borrow, denied balance write or credit overflow
leaves both accounts unchanged. Generated closes still write `0xff` at
byte zero when the data is nonempty.
[Compiled vault tests](../../audit/vault-dispatch-2026-12-15/README.md)

The default account header is 16 bytes. Fixed layouts can select
`#[account(fixed_header)]` for a 10-byte header through version 63 and
11 bytes above it, or pin `#[account(header11)]` or `#[account(header12)]`.
All retain the
eight-byte fingerprint and place the body at the chosen header length.
For generated accounts, read `AccountDescriptor::body_offset` to locate
the first field. The compact one-byte format carries no layout fingerprint.
`HopperAccount` and the account modifiers check the selected header
before exposing the body. Segment registries and the append-only migration
helper require the 16-byte format.

[![Crates.io](https://img.shields.io/crates/v/hopper-systems.svg)](https://crates.io/crates/hopper-systems)
[![Docs.rs](https://img.shields.io/docsrs/hopper-systems)](https://docs.rs/hopper-systems)

Core types and execution primitives for the Hopper zero-copy state framework
on Solana.

The crate is `no_std` and does not require an allocator or procedural macros.
It provides account headers, ABI types, typed overlays, phased execution,
borrowed collections, policy enforcement, mutation summaries, segment-level
borrow checks, and cross-program interfaces.

Part of the **[Hopper](https://hopperzero.dev)** framework.

These are optional Rust building blocks used inside a Solana program. Segment
leases govern local borrows; Solana still locks whole writable accounts.
Installed policies cover their documented tracked access paths and CPI
delegation, not arbitrary downstream code. Receipts summarize the supplied
scope and recorded checks; they are not independent proofs of business
correctness. Plain framework handlers do not automatically run a phased frame,
install a write policy, or emit a state receipt.

## Recent additions

Hopper 0.6 can check how an account changed within a transaction. Use `check::BalanceChanges` for known transfer instructions, `fold_account_writes` for an application's own interpreter, or `AccountObservation<T>` to compare verified fields across an opaque call. [Compare an account across instructions](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/INSTRUCTION_INTROSPECTION.md#compare-an-account-across-instructions)

In 0.6, a checked account fact can publish its wire layout and the earlier instructions it depends on. A separate program can use the same definition to verify and borrow the result through the Instructions sysvar. [Import a program contract](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/INSTRUCTION_INTROSPECTION.md#import-a-verified-result-from-another-program)

For an indexed page with a ten-byte header,
`placement::packed_page_fingerprint` maps the original page seed to the
wire fingerprint. `placement::packed_page_seed` recovers the PDA seed.
Both preserve all eight bytes. Ordinary pages use the same ID for both.
Check the header before interpreting the payload at its new offset.

In 0.6, `placement::PageGeometry` maps a logical `u64` ID to a page number and record slot without allocating. `id_at(number, slot)` recovers the ID and rejects out-of-range inputs. Compiled bank placements expose the same inverse. The state macro and the manifest-based client router share the mapping. [Indexed inventory](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-indexed-inventory/README.md) · [Ordered page updates](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-record-quote/README.md#process-orders-by-page)

Hopper 0.6 includes `check::AccountFact<T, N>`. A consumer can borrow a typed assertion from an earlier top-level instruction and check that the assertion's source accounts stayed protected through its own outer instruction. This also works for a consumer invoked through CPI. [Account fact guide](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/INSTRUCTION_INTROSPECTION.md#use-a-verified-value-across-programs)

With `DerivedAccountFact::with_chain`, a consumer can also borrow the original signed arguments after checking the intermediate decisions. A release registry uses `chain.parent.body` to read the exact digest that two signers endorsed. [Typed borrow across programs](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-release-registry/README.md)

Use `derived_from_both` when an instruction requires two earlier decisions. The issuing handler passes its borrowed argument struct to `with_inputs`. A later consumer can borrow the two branches with `with_chain`. The same original statement may appear under both reviews. [Two-builder registry](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-release-registry/README.md#require-two-builders)

When the decision requires two executions of the same review contract over one particular statement, `reviewed_together` verifies their common origin once and returns it alongside both reviews. [Shared statement and manual control](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/audit/quorum-facts-2026-11-29/README.md)

Use `with_roles` when an issuer needs an account only for its signed identity. Use `derived_from` when the issuer consumes another fact. The same final write check covers every ancestor named in the signed instructions. [Follow a policy decision](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/INSTRUCTION_INTROSPECTION.md#carry-a-policy-decision-across-programs)

## What's here

Account header: optional 16-byte self-describing header for standard headered layouts (disc, version, flags, layout fingerprint, schema epoch). Compact layouts use a one-byte discriminator instead.

ABI types: Wire-safe primitives (WireU64, WireI64, WireU128, TypedAddress, WireBool) that are alignment-1 and endian-correct.

Overlay system: Map #[repr(C)] structs directly onto account bytes. No copy, no deserialization.

Headered DSL, modifier, and migration wrappers use `HopperLayout::OVERLAY_OFFSET`:
declarative layouts include the header at offset zero, while proc-macro state
structs begin after the 16-byte header. Borrow guards remain alive across the
projection. `VerifiedAccount` constructors themselves check length only;
ownership, layout, and authorization checks belong to the loader or caller.

Checked fixed-layout casts use a framework-owned compile-time size assertion;
overriding both `SIZE` and the compatibility assertion cannot bypass it. Typed
segment slices reject inconsistent count/capacity/element-size metadata and
out-of-bounds regions before constructing a view.

Loading: Validated, trusted, observational, and explicit unsafe overlay paths
make each caller's trust boundary visible.

Frame: Phased execution model (Resolve -> Validate -> Execute) enforced at compile time via typestate, with segment-level borrow tracking.

SegmentMap: A constant field-to-offset descriptor table. Generated field
accessors use fixed offsets; `SegmentMap::segment("balance")` performs a linear
name lookup when runtime selection is needed.

Segment borrows: `SegmentBorrowRegistry` rejects incompatible overlapping live
ranges while permitting disjoint fields from the same account.

Collections: `FixedVec`, `RingBuffer`, `SlotMap`, `BitSet`, `Journal`, `Slab`,
`PackedMap`, and `SortedVec` operate on caller-provided account byte slices.
`Slab` provides stable slot IDs, free-list allocation, occupancy checks, and
double-free validation. `TailSlab` adapts it to a compact account's dynamic
tail.

Policy: Declare what capabilities an instruction needs. Auto-resolve validation requirements.

Receipts: Structured mutation summaries with before/after fingerprints, changed fields, byte diffs, segment tracking, and CPI flags.

Segments: Typed segment roles (Core, Extension, Journal, Index, Cache, Audit, Shard) with behavioral semantics.

Virtual state: Map state across multiple accounts. The `hopper_virtual!` macro that declares a mapping lives in `hopper-macros`.

Cross-program reads: Read foreign accounts by layout fingerprint without depending on the owning program's crate. The `hopper_interface!` macro lives in `hopper-macros`.

## Indexed record placement

`placement::PageGeometry` maps a logical `u64` ID to a physical page and an array slot. `new(slots, lanes)` supports linear and alternating placements. `with_mask(slots, page_mask)` selects any subset of slot bits. `placement::BankMap` can instead flip the low page bit according to a compiled bit for each slot. The unchanged slot makes all three mappings reversible over the full ID space. Program and SDK address derivation include the typed layout ID. [Placement code](src/placement.rs) · [Fitting a layout](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-record-ledger/README.md#fit-a-ledger-layout-to-its-transactions)

## Quick example

```rust
use hopper::prelude::*;
use hopper::systems::*;

hopper_layout! {
    pub struct Vault, disc = 1, version = 1 {
        authority: TypedAddress<Authority>  = 32,
        balance:   WireU64                  = 8,
        bump:      u8                       = 1,
    }
}

// Full validation
let vault = Vault::load(account, program_id)?;

// Pod-level access
let vault = pod_from_bytes::<Vault>(data)?;
```

## License

Apache-2.0
