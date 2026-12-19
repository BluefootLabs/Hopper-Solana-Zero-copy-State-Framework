# hopper-sdk

Off-chain companion crate for [Hopper](https://hopperzero.dev). Indexers,
explorers, wallets, and backends use this to consume Hopper programs without
running on-chain.

## What's here

- **Receipt decoder** - parse Hopper's 72-byte `StateReceipt` wire format,
  with 64-byte legacy receipt support, into a structured value
  (`DecodedReceipt`) plus a human-readable narrative (`Narrator`, behind the
  default `narrate` feature).
- **Reader** - segment-aware partial account readers that fetch only the
  fields you need from an account snapshot, with `LAYOUT_ID` fingerprint
  verification. The manifest locates the full fingerprint at byte 1
  for `tag9`, byte 2 for the 10-byte `fixed_header`, byte 3 for `header11` (also used for
  versions above 63) and byte 4 for the 12- and 16-byte formats.
  Seeded `tag9` accounts require the exact byte `0x5d` before the layout ID.
  A `tag0` account stores no fingerprint: the reader holds it to its exact
  length and, when the layout stores its seeds, to its final tag.
  For `keep_bump`, `SegmentReader::new` also requires a nonzero bump
  immediately before the tag. A PDA bound to its address still needs a
  separate address check.
- **Fingerprint** - runtime layout-id verification helpers symmetric with
  Hopper's compile-time pinning.
- **Diff** - snapshot-to-snapshot field-level diff matching the on-chain
  diff engine.
- **Builder** (the `builder` feature, on by default) - builds any instruction
  from a `ProgramManifest` at run time. It writes an account at a fixed
  address, derives one from its seeds, takes account groups by name and
  remaining accounts after them, and refuses a count the program would
  refuse.

```rust
use hopper_sdk::builder::InstructionBuilder;

let deposit = InstructionBuilder::new(vault::program_manifest(), PROGRAM_ID, "deposit")?
    .arg(&amount.to_le_bytes())
    .named("depositor", depositor)
    .build()?;
```

Default features are `std`, `narrate`, and `builder`. Build with
`default-features = false` to drop the narrative and builder modules.

Docs: <https://docs.rs/crate/hopper-sdk>

Support: `solanadevdao.sol` / `F42ZovBoRJZU4av5MiESVwJWnEx8ZQVFkc1RM29zMxNT`.

License: Apache-2.0.
