# Shared revision costs and generated clients

December 17, 2026 · [Per-peer scorecard](scorecard.md) · [Lifecycle](shared.json) · [Pins](verification.json) · [Client test](../../tests/revision_clients.rs)

## One record per revision

The [same counter](../shared-revision-2026-12-17/counter.rs) preserves the
full range of a u64 by changing the meaning of its eight value bytes. Its
first byte carries the original bump combined with the revision mask.
One immutable eight-byte PDA stores the full layout ID for each new
revision of that origin. The upgrade program has four instructions and
no initializer. Its cost is separate from the ordinary comparison.

| Measured operation | [Before](../shared-revision-2026-12-17/shared.json) | First release build | Final release build |
|---|---:|---:|---:|
| Program bytes | 8,256 | 8,152 | 8,096 |
| Register CU | 1,408 | 1,402 | 1,402 |
| Register with either prefunded balance CU | 1,411 | 1,405 | 1,405 |
| Upgrade from version one CU | 452 | 451 | 451 |
| Read CU | 448 | 446 | 446 |
| Increment and log CU | 556 | 555 | 555 |

The ordinary counter costs 1,444 CU to create and 320 CU to increment.
A migrated increment still costs 235 CU more. There is no equivalent
migrated peer workload in the scorecard.

| Storage | Bytes | Rent-exempt lamports |
|---|---:|---:|
| Counter before and after | 9 | 352,775 |
| One shared record | 8 | 350,200 |
| Smallest peer counter | 10 | 355,350 |
| 137 migrated counters plus one record | 1,241 | 48,680,375 |
| 137 ten-byte counters | 1,370 | 48,682,950 |

With one record, rent ties at 136 instances. Each additional record
costs another 350,200 lamports. The [Mollusk test](../shared-revision-2026-12-17/lifecycle.rs)
created and updated 137 distinct instances. It exercised 141 valid bumps,
115 on-curve refusals, 1,225 refusal cases including curve cases, and
three conflicts with a separately compiled writer. The two writers have
different full IDs at the same record address.

## What changed

* Inlining the entire open path cut access costs but grew the program
  to 8,528 bytes. Outlining the borrowed record check shrank it to
  7,600 bytes but raised read and increment to 466 and 573 CU. Both
  trials were discarded.
* The accepted layout places the fixed program ID and PDA marker
  together at the start of a program constant. A hash uses four slices
  in the original byte order. Registration joins the version and bump
  for the CPI and checks an exact eight-byte writable slot afterwards.
  The final build uses one byte for the bounded seed length and inlines
  body verification. These changes affect no stored offsets or keys.
* Program ID, owners, record address, signer, lease, write permission,
  length, digest, curve, reserve, field rules and fingerprint still apply.
  Body writes remain staged. The [grant](../managed-revision-2026-12-17/grant.json)
  and [signed vault](report.json) matched the previous lifecycle results.

## Client behavior

A single `revisions = [previous = PREVIOUS, record = CURRENT]` line in
`hopper::program_manifest!` supplies both keys. Registration takes a
writable record. An upgrade takes both records read-only. A builder
needs the authority and instance. Host-only resolution leaves the
on-chain authorization and release binding unchanged.

The release comparison used the original fixture without a manifest.
Adding the standard manifest produces an 8,152-byte program. The
manual and automatic versions of that program have identical SHA-256
hashes. The only differences in the exported JSON are the four record
addresses. Both `hopper client gen` and `hopper compile --emit` place
all four keys in each of seven outputs. The [CLI test](../../tools/hopper-cli/tests/revision_clients.rs)
compares both commands.

The Rust SDK test builds the instruction, executes it, decodes the
result and refuses either corrupted ID without changing the counter.
Registration and upgrade were also run through emitted Rust, Web3.js,
Kit, Kotlin, C, Python and Go builders. Go accepts a zero placeholder
for a required fixed key. Go and Python reject conflicting explicit
keys. See the [usage guide](../../docs/WRITING_HOPPER_PROGRAMS.md#when-every-value-bit-is-in-use)
for the snapshot requirements. Automatic instruction construction does
not identify an arbitrary nine-byte snapshot by itself.

## Build and comparison

The production dependency graph of `hopper-derive` dropped from 29 to
17 distinct packages including the crate itself. Hashing, canonical
PDA search and Base58 validation use Hopper libraries. A development-only
SDK check covers 256 keys at four seed lengths. The host compiler still
uses Rust parsing, token and JSON libraries.

The [28 builds](builds.json), [instruction flows](flows.json) and
[ten local rows](results.json) have the same compute, program sizes and
account costs as before. The 21 additional peer entries in the scorecard
come from earlier measurements. The default and stored-seed counter ELF
hashes changed. The checker reverses the permutation of three read-only
constants and their three load offsets, then requires the exact previous
ELF hash for each. The default counter also ran against the previous
version-one binary. Historic receipts retain their original hashes.

## Verification

Workspace tests passed 3,706 with 156 ignored, including the trybuild
suite. Documentation tests passed 17 with 304 ignored. Formatting,
strict Clippy, 28 API locks and the 1,096-site unsafe map passed.
Miri passed 31 tests and Tree Borrows passed 21. Kani verified 22
runtime harnesses and the three native rent harnesses. The remaining
native harnesses were outside this run. Five fuzz targets ran for
13 seconds each. See [verification.json](verification.json) for tool,
source, run and client pins. No network deployment was used.

## Replay

Use Agave 4.5.0, Mollusk 0.18.1, cargo-build-sbf 4.6.0, platform-tools
v1.57 and the pinned sBPF v3 profile. Use Pina at
`565bfc4e43bc8714601a31ea748a5f4c18e58ca9`, with fresh absolute output
paths and a separate host target for the managed replay.

```sh
cargo test --locked -p hopper-lang --features proc-macros --test revision_clients --test shared_revisions
cargo test --locked -p hopper-cli --test revision_clients
cargo tree --locked -p hopper-derive --edges normal --prefix none --format '{p}' | sed 's/ (.*//' | sort -u
python scripts/bench-framework-comparison.py --peer-checkout "$PINA" --out "$GRID"
CARGO_TARGET_DIR="$HOST" python audit/revision-clients-2026-12-17/check.py --source --grid "$GRID" --peer-checkout "$PINA" --out "$OUT"
```

Run `python audit/revision-clients-2026-12-17/check.py` for the saved
receipts. Use `--grid "$GRID" --out "$OUT"` to check a completed replay,
including the original ELF comparison. Pass `--cli /path/to/hopper` as
well to compare all generated clients against the exported manifest.
