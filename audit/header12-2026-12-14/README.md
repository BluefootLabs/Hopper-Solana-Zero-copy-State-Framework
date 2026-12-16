# Fixed account headers, December 14, 2026

[Full scorecard](scorecard.md) · [16-byte control](../agave-4.5-2026-12-14/scorecard.md) · [Program hashes](builds.json) · [Counter variants](results.json)

The five accounts each saved four data bytes and 10,300 rent-exempt
lamports. Five creation calls each saved one CU. Other accepted calls kept
their cost. The counter, vault and treasury each shrank. All peer rows in
the 28-build comparison reproduced the control results.

| Account | Previous bytes | Current bytes | Minimum lamports | Smallest peer bytes | Peer minimum lamports |
|---|---:|---:|---:|---:|---:|
| Counter | 25 | 21 | 383,675 | 10 | 355,350 |
| Vault | 65 | 61 | 486,675 | 50 | 458,350 |
| Treasury | 100 | 96 | 576,800 | 85 | 548,475 |
| Member | 99 | 95 | 574,225 | 84 | 545,900 |
| Proposal | 163 | 159 | 739,025 | 148 | 710,700 |

The remaining difference is **11 bytes and 28,325 lamports per account**.
A one-byte discriminator alone cannot distinguish two layout fingerprints
under the same discriminator. In particular, all seeded layouts share
0x5d. Using a compact account in this comparison would remove the independent
fingerprint check that protects the stored seeds. The 12-byte format retains
the complete eight-byte fingerprint at bytes 4 through 11.

## Layout and compatibility

`#[account(header12)]` selects this format for a new fixed account. Bytes 0
and 1 hold the discriminator and version. Bytes 2 and 3 hold a little-endian
epoch in the space previously used for flags. This format has no independent
flags. A new layout gets a distinct fingerprint even for the same type name
and fields. Header validation still accepts stored epoch zero as the initial
epoch. The macro requires the initial schema, a nonempty fixed layout and
no index. Existing declarations keep the 16-byte header, flags and 32-bit
epoch. Conversion between these formats requires an explicit account
migration. Changing the attribute on a deployed type will fail validation.

The declared account seeds, bump policy, addresses, instruction arguments,
state fields, signer and owner checks, borrowing and write permissions are
unchanged. The benchmark observer reads the counter bump and count at
offsets 12 and 13. The other account assertions use header-relative offsets.
The [integration tests](../../tests/header12.rs) exercise every possible
stored epoch, all truncations, the layout fingerprint, the body offset and
cross-format refusals. A 13-byte account checks typed reads, writes,
borrow conflicts and rejection of each corrupted header byte through
the DSL, modifiers and migration wrapper. The segment registry and
append-only migration helper require a 16-byte header and reject this
format before any write.

## Comparison

The [control run](../agave-4.5-2026-12-14/README.md) records the peer
revisions, toolchain, network rate and profile. These runs use the same
base revision with the additional working changes here. Each used Agave
4.5.0, Mollusk 0.18.1, host Rust 1.99.1, cargo-build-sbf 4.6.0,
platform-tools v1.57 and sBPF v3. We rebuilt all 28 grid programs per
candidate. The scorecard reuses the 19 separately built peer controls
from the same compiler and VM. Those programs have no Hopper dependency.
The [v1.58 rebuild](v1.58/README.md) repeated the account savings but
increased four Hopper CU measurements relative to v1.57.

| Measurement | 16-byte control | Separate comparisons | Assembled word | Unaligned word |
|---|---:|---:|---:|---:|
| Counter ELF bytes | 3,360 | 3,352 | 3,432 | 3,360 |
| Counter increment CU | 328 | 328 | 338 | 328 |
| Vault ELF bytes | 6,352 | 6,344 | 6,584 | 6,368 |
| Vault deposit CU | 1,235 | 1,235 | 1,245 | 1,235 |
| Treasury ELF bytes | 18,392 | 18,368 | 19,680 | 18,488 |
| Treasury deposit CU | 1,217 | 1,217 | 1,227 | 1,217 |

The [separate comparisons](flows.json) won. Assembling four bytes for one
masked comparison produced individual byte loads and shifts. The native
unaligned reader produced one load, but the constant mask increased the
program size. Both candidates failed the no-growth gate.
[Assembled word](assembled/flows.json) · [Unaligned word](unaligned/flows.json)

An [11-byte header](epoch8/README.md) saved a further byte by moving
the fingerprint and shortening the epoch. Seven calls cost more and three
programs grew. The 12-byte header keeps the fingerprint at its original
offset so the compiler can still prove that distinct layouts cannot alias.

Follow the [reproduction commands](../../bench/framework-comparison/README.md)
to rerun the comparison. The [scorecard renderer](../agave-4.5-2026-12-14/scorecard.py)
also checks the call order, execution results and observed rent before writing
the tables.

## Verification

The default regression gate replayed all 28 grid entries and every local
counter variant with no override. The final build reproduced the first
short-header run's ELF hashes and instruction results. All 24 compiled
hello, counter, vault and treasury checks passed with each format, including
the epoch, owner, header and seed refusals. The [six additional compiled
suites](compiled-checks.json) passed 18 checks on sBPF v3. They covered
ambient write gates, PDA boundaries, canonical bumps, mint plans, account
allowances and SOL custody. The hashes identify the programs that ran.

The locked workspace suite passed 3,585 tests including trybuild, with 144
ignored. The separate rustdoc run passed 16 tests and ignored 304. Clippy
passed with warnings denied. Rustfmt checked 123 packages in batches.
The 70 Tree Borrows checks passed under Miri. Kani 0.67.0 verified nine
runtime harnesses, including the [header identity proof](../../crates/hopper-runtime/src/layout.rs).
The proof varies every header byte, the expected discriminator, version
and 64-bit fingerprint, and every length from zero to thirteen. It checks
that truncation returns `AccountDataTooSmall` and that any complete but
incorrect identity returns `InvalidAccountData`. Epoch zero and one both
identify the initial schema. Kani also verified the 74 SPL harnesses.
All five fuzz targets passed with cargo-fuzz 0.13.2 on nightly-2026-08-01
using `-max_total_time=15 -timeout=5`.

All 1,264 native raw-input harnesses passed. After an interruption, we
matched successful verdicts to 670 distinct harness names and ran the
remaining 594 with exact name filters and four workers. The union matches
the full Kani inventory. Expected-panic harnesses count only when Kani
reports a successful verification. The [verification record](verification.json)
includes the source digest, proof groups, test counts and fuzz runs.
