# Fixed accounts with an 11-byte header · December 14, 2026

[Full peer scorecard](scorecard.md) · [Program hashes](builds.json) · [All calls](flows.json) · [Counter variants](results.json) · [Verification](verification.json)

The [next comparison](dispatch/README.md) keeps these account layouts and
reduces the size of each stateful program by another eight bytes.

Every fixed account saved one byte and 2,575 rent-exempt lamports against
the [12-byte build](../header12-2026-12-14/README.md). All 17 instruction
costs, four program sizes and the costs and sizes of the other counter
variants held steady. The five accounts still trail the smallest peer by
**10 bytes and 25,750 lamports apiece**.

| Account | Previous bytes | Current bytes | Minimum lamports | Smallest peer bytes | Peer minimum lamports |
|---|---:|---:|---:|---:|---:|
| Counter | 21 | 20 | 381,100 | 10 | 355,350 |
| Vault | 61 | 60 | 484,100 | 50 | 458,350 |
| Treasury | 96 | 95 | 574,225 | 85 | 548,475 |
| Member | 95 | 94 | 571,650 | 84 | 545,900 |
| Proposal | 159 | 158 | 736,450 | 148 | 710,700 |

The regular counter updates in 328 CU. Storing the authority costs 32 extra
bytes, bringing the account to 52 bytes and 463,500 lamports, and lowers
the update to 167 CU. Compared with the [16-byte control](../agave-4.5-2026-12-14/scorecard.md),
each fixed account saved five bytes and 12,875 lamports. Five creation
instructions saved one CU each.

## What fits in 11 bytes

New fixed layouts can select `#[account(header11)]` in this checkout.
The discriminator, version and epoch each take one byte. The independent
eight-byte fingerprint begins at offset 3. Stored epochs 0 and 1 both
denote the initial schema. The other 254 byte values fail validation.
The layout requires a nonempty fixed body at epoch one, without flags,
an index or a dynamic tail. The attribute changes both the fingerprint
and field offsets. Existing 12- and 16-byte declarations keep their
formats. Moving live state between formats needs an explicit migration.

The one-byte discriminator used in the smallest peer accounts cannot by
itself distinguish two different layouts with the same tag. Seeded Hopper
accounts all use 0x5d. Their full fingerprint protects the stored seed
block before it can stand in for another address derivation. Dropping or
shortening it would weaken that check. These measurements keep the same
addresses, bumps, account roles, values, error codes and permissions.

## What changed in the compiler and runtime

The [first one-byte epoch trial](../header12-2026-12-14/epoch8/README.md)
made seven calls more expensive. The alias analysis now tracks the offset
where each validator reads the fingerprint. Different fingerprints rule
out aliasing when the offsets agree. If the offsets differ, the generated
code keeps the runtime alias check unless the tag or version excludes
a match. This recovered the execute and remove costs in the treasury.

For general header writes, two stores overlap at byte 3. Both write the
first fingerprint byte. A compiler fence keeps the prefix together and
the writes stop at the end of the header. During seeded initialization,
the system program has already zeroed the field bytes. When the seed
block starts at 12 or later, the final store can include that first zero
field byte. The [creation path](../../crates/hopper-runtime/src/layout.rs)
uses this fact only for that fresh allocation. Subsequent header writes
leave the body untouched.

| Full comparison | Counter ELF | Vault ELF | Treasury ELF | Change from 12-byte control |
|---|---:|---:|---:|---|
| [Prefix first](overlap11/flows.json) | 3,360 | 6,352 | 18,392 | Five creations +1 CU each |
| [Fingerprint first](flip11/flows.json) | 3,360 | 6,352 | 18,392 | Five creations +1 CU each |
| [Fence after prefix](fence11/flows.json) | 3,352 | 6,344 | 18,400 | Treasury init +4 CU |
| [Fence after fingerprint](revfence11/flows.json) | 3,352 | 6,344 | 18,400 | Treasury init +4 CU |
| [Fresh allocation prototype](fresh11/flows.json) | 3,352 | 6,344 | 18,368 | All CU unchanged |
| [Public attribute](flows.json) | 3,352 | 6,344 | 18,368 | All CU unchanged |

Each row includes all 28 builds. Hello stayed at 736 bytes and 112 CU.
The first four variants were discarded. The prototype and final layout
have different program hashes. The two builds of the public attribute
matched byte for byte.

## Reproduction and checks

Follow the [comparison commands](../../bench/framework-comparison/README.md).
These working-tree measurements use base `cac37fd5be4912f64d697c6f44364d57da0ff5e9`,
Rust 1.99.1, cargo-build-sbf 4.6.0, platform-tools v1.57, sBPF v3,
Mollusk 0.18.1 and Agave 4.5.0. Both rebuilds ran on December 14 in
Chicago, December 15 UTC. The [pinned peer revisions](../agave-4.5-2026-12-14/refs.json)
and [19 additional peer measurements](../agave-4.5-2026-12-14/extensions.json)
come from the same toolchain. The 24 non-Hopper rows in the rebuilt grid
matched the 12-byte comparison. The two final runs used the normal
regression checks. No measurement required a cluster deployment.

The [layout tests](../../tests/header11.rs) cover the entire epoch byte,
header corruption, short slices, adjacent bytes, mixed layouts and stored
seeds. All 24 compiled checks passed on each of the three header formats.
The [counter and vault replays](refusals.json) compare return values,
resulting account state and CU between builds of the same format. The
11-byte counter ran 24 cases, the 12-byte counter 25 and the wide counter
29. Each vault ran 32 permission combinations. The wide replay supplies
the same archived ELF to both sides to check the expected outcomes.

The locked workspace passed 3,589 tests including trybuild, with 144
ignored. The doc suite passed 16 with 304 ignored. Clippy passed with
warnings denied and rustfmt checked 123 packages. Miri passed 70 Tree
Borrows tests. Kani verified 10 runtime and 74 SPL harnesses. The
[1,264 native proofs](../header12-2026-12-14/verification.json) are
reused after rechecking all 45 native source hashes. Five fuzz targets
completed 92,029,466 executions. [Versions and counts](verification.json)
