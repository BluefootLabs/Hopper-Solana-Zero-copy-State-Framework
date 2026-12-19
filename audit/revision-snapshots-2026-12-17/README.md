# Shared revision snapshot readers

December 17, 2026 · [Scorecard](scorecard.md) · [Release measurements](shared.json) · [Pins](verification.json) · [Contract](contract.json) · [Guide](../../docs/WRITING_HOPPER_PROGRAMS.md#when-every-value-bit-is-in-use)

## Same address, same account, cheaper proof

We used the [existing four-instruction upgrade](../shared-revision-2026-12-17/counter.rs)
without changing its handler. The migration converts the full u64 in a nine-byte
counter. The original program costs 1,444 CU to initialize and 320 CU to increment.
A migrated increment now costs 228 CU more. There is no matching peer upgrade
workload in the comparison.

| Operation | [Previous](../revision-clients-2026-12-17/shared.json) | New |
|---|---:|---:|
| Upgrade program, ELF bytes | 8,096 | 8,096 |
| Register, CU | 1,402 | 1,402 |
| Register with either prefunded balance, CU | 1,405 | 1,405 |
| Upgrade, CU | 451 | 444 |
| Read, CU | 446 | 439 |
| Increment with log, CU | 555 | 548 |
| Instance, bytes / rent-exempt lamports | 9 / 352,775 | 9 / 352,775 |
| Shared ID per revision, bytes / rent-exempt lamports | 8 / 350,200 | 8 / 350,200 |

Including one record, total rent equals the ten-byte comparison at 136
instances. At 137 it is 48,680,375 versus 48,682,950 lamports. A small
group pays more. The ordinary counter in the comparison needs no record.

## What changed in the executable

The PDA hash takes the same byte sequence. The original authority and
the bump recovered from byte zero now form one 33-byte slice. The seed
and program suffix stay borrowed. Outlining the invalid-seed return kept
the extra copy from growing the program. The digest comparison and
curve test both run. The record is held through the operation. Owner,
signer, writable, borrow, write-policy and body checks are unchanged.

The [49 configurations](trials.json) include the control. All used the
same original program and conflict fixture, with 141 valid bumps, 115
on-curve cases, 1,225 refusals and three conflicting writers in each replay.
The signer-only variant took 548 CU but grew to 8,128 bytes. Packing
the full transcript took 566 CU and 8,352 bytes. Checking the record
address early took 546 CU but raised registration to 1,412 CU and grew
to 9,024 bytes. Outlining both proofs cut the binary to 7,240 bytes
but raised increment to 571 CU. We retained only the signer and cold
error combination. Its release SHA-256 matches the trial.

Some exploratory builds used an optimization override of zero for host
build dependencies. A temporary change to the empty runtime build script
limited redundant rebuilds in experiment copies. The release replay
uses the unmodified build settings, including fat LTO and sBPF v3.
The two builds with a program manifest, with and without automatic
revision binding, were byte-identical at 8,152 bytes.

## What the clients verify

For [two revisions](../../tests/revision_snapshots.rs), the CLI exports
each record address and a typed reader. Both generation commands produced
the same source apart from trailing newlines. The readers require a common
RPC context slot, both owners, the record address, the entire layout ID,
the instance length and the original PDA including its off-curve test.
The body starts immediately after the encoded bump. Spare bytes must be
zero. A generated reader refuses a body whose field types or checks it
cannot validate. The host Rust API can apply custom Rust checks. Use the
manifest from a trusted release. The record key and projection are client
metadata outside the existing interface commitment.

All seven executed the same [29 cases](vectors.json) checked against
the native Rust decoder and an additional cross-slot refusal. An untyped
web3.js call originally accepted two absent slots because they compared
equal. Both TypeScript clients now check the bigint type and u64 range at
runtime. Python checks the integer type on both sides and rejects negative
or overflowing values. Kotlin rejects negative slots. The drivers include
the original missing-slot case and malformed inputs for these clients. Cases
include a noncanonical zero bump, each bit of the bump byte, a matching
on-curve hash, a high bit of the full fingerprint, exact signed bounds,
the nonzero WireBool encoding 0xff and u64::MAX. The Kit replay also
changes the caller's buffer while Web Crypto is pending. The reader
returns the checked bytes. A slot check does not establish RPC honesty
or prove a signature.

## Managed grant compatibility

The [first replay](grant-header11-before.json) after the managed import
began selecting an 11-byte standalone header reproduced every CU and
refusal count but could no longer read either of the previously measured
grant fingerprints. A replay that only creates new accounts missed this.
The two projections have no standalone header. They now keep their original
IDs even when the compiler shortens that header. An explicitly requested
header format keeps its own ID. Compare the actual ID before upgrading an
interim deployment. See the [upgrade guide](../../docs/WRITING_HOPPER_PROGRAMS.md#keeping-every-stored-key).

| Grant | [Original](../managed-revision-2026-12-17/grant.json) | Interim | [Release replay](grant.json) |
|---|---|---|---|
| Terms, wire order | `ecb20abb570418c3` | `a68c45f2d082f433` | `ecb20abb570418c3` |
| Settled, wire order | `c20a29712a4d98eb` | `1e3767b580dc07e5` | `c20a29712a4d98eb` |
| ELF bytes | 10,320 | 10,336 | 10,320 |
| Bytes / rent-exempt lamports | 89 / 558,775 | 89 / 558,775 | 89 / 558,775 |
| Upgrade / read / update, CU | 463 / 442 / 478 | 463 / 442 / 478 | 463 / 442 / 478 |
| Settle / read settled, CU | 477 / 417 | 477 / 417 | 477 / 417 |
| Refusals | 934 | 934 | 934 |

The release ELF differs from the original only in the two standalone
layout constants. The checker substitutes the old eight-byte constants
at offsets 248 and 256 and requires the original SHA-256. It also pins
the current hash before comparison. The [host tests](../../tests/managed_revisions.rs)
pin both projected IDs, reject a standalone ID in the revision slot and
verify the separate wide-pair ID. Rebuilding both replacement declarations
with explicit `header11` reproduces the entire interim ELF byte for byte,
including both interim IDs. That build passed the same lifecycle and all
934 refusals.

## Verification

The locked workspace run passed 3,713 tests, including the compile tests.
Another 156 tests were ignored. The doc run passed 17 and ignored 304.
Workspace Clippy with warnings denied, rustfmt, all 28 API locks, and
the unsafe map and safety comments passed. Two malformed managed contexts
each produced one seed diagnostic without a second `BOUND_SEED` error.

Targeted Miri passed 33 tests under Stacked Borrows and 23 under Tree
Borrows. Kani passed all 22 runtime harnesses. The native runs covered
22 direct proofs (including three rent proofs) and 91 two-account scan
proofs in isolated batches. The three rent proofs passed again on the final
tree. This is partial native coverage. All five bounded fuzz smoke runs
finished without a failure. [Verification details](verification.json)
include harness names, per-target counts, tool versions and source hashes.

## Comparison and replay

The normal grid and the managed fixture replay ran before and after
the runtime change, again after restoring the grant IDs and once more
after tightening client slot checks. All 28
rows and executable hashes in the grid match the
[previous builds](../revision-clients-2026-12-17/builds.json) and
[flows](../revision-clients-2026-12-17/flows.json). The [managed replay](report.json)
matches the previous report. The scorecard marks older controls separately.
These are local Agave 4.5.0 measurements using Mollusk 0.18.1,
cargo-build-sbf 4.6.0 and platform-tools v1.57. No cluster was used.

Use Pina at 565bfc4e43bc8714601a31ea748a5f4c18e58ca9. Set the paths
below to fresh absolute output directories. Use a separate Cargo host
target for the managed build. The saved receipts can also be checked
with just the first command.

```sh
python audit/revision-snapshots-2026-12-17/check.py
python scripts/bench-framework-comparison.py --peer-checkout "$PINA" --out "$GRID"
CARGO_TARGET_DIR="$HOST" python audit/revision-snapshots-2026-12-17/check.py --source --grid "$GRID" --peer-checkout "$PINA" --out "$OUT"
cargo build --locked -p hopper-cli
python audit/revision-snapshots-2026-12-17/check_clients.py --cli "$CLI" --out "$CLIENTS"
```

[The client driver](check_clients.py) accepts a subset through `--targets`.
For a complete replay, put GCC, Go and Node on PATH. Set NODE_PATH for
TypeScript, web3.js and Kit. Set SOLANA_PROGRAM_RLIB to the solana-program
rlib built with Rust 1.89.0. Set JAVA_HOME and KOTLIN_CP for the Kotlin
compiler, standard library and sol4k. The versions and executed source
hashes are recorded in [verification.json](verification.json).
