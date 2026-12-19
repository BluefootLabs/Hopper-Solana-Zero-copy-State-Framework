# A nine-byte counter through a layout change

December 17, 2026 · [Compiled example](counter.rs) · [Mollusk test](lifecycle.rs) · [Receipts](shared.json) · [Source and tool pins](verification.json) · [Migration guide](../../docs/WRITING_HOPPER_PROGRAMS.md#when-every-value-bit-is-in-use)

The original counter uses a leading bump and a full-width unsigned count.
The new body stores the remaining allowance, equal to `u64::MAX - count`.
That conversion preserves all values, including zero and the maximum.
The program keeps the address, signer, owner, nine bytes and 352,775
lamports. The full new fingerprint is stored once per origin and version
in a shared eight-byte PDA. **The account alone cannot identify its new
layout.** Clients must supply the record and use the new decoder.

## Measured costs

| Program at the same ID | ELF bytes | Initialize CU | Register CU | Upgrade CU | Read CU | Increment CU |
|---|---:|---:|---:|---:|---:|---:|
| Original comparison counter | 3,128 | 1,444 | — | — | — | 320 |
| First four-instruction upgrade program | 8,536 | — | 1,419 | 452 | 448 | 556 |
| Kept four-instruction upgrade program | 8,256 | — | 1,408 | 452 | 448 | 556 |

Registration happens once per revision. The register instruction used
1,411 CU on both partially and fully prefunded records. The upgrade
runs once per instance. An increment logs the same line and rejects
overflow with the same error. It uses 236 CU more than the original
instruction. The original program initializes counters. The upgrade
program contains register, upgrade, check and increment. It does not
contain an initializer. These costs do not establish a peer win.

| Allocation | Account bytes | Rent-exempt lamports |
|---|---:|---:|
| Original or migrated instance | 9 | 352,775 |
| One shared revision record | 8 | 350,200 |
| Smallest measured peer instance | 10 | 355,350 |
| 137 migrated instances and one record | 1,241 | 48,680,375 |
| 137 ten-byte instances | 1,370 | 48,682,950 |

The VM created, migrated and incremented 137 distinct counters, using
one record read-only. The test summed actual account balances and
compared them to the same VM's ten-byte rent minimum after every step.
Total rent is higher through 135 instances, equal at 136, lower from
137. Each additional revision that remains live adds another record.
The totals cover account rent only. They exclude transaction fees and
program deployment rent. No transaction was sent to a public cluster.

## What the program authenticates

The [runtime](../../crates/hopper-runtime/src/migrate/shared.rs) derives
the canonical record address from the program ID, a domain, the original
seed word, original eight-byte ID and desired version. The new ID is
deliberately absent from this key. Two different layouts at version two
must contend for the same record. Only the authorized registration
instruction creates it. The application must never expose a way to edit,
drain or close a live record.

The first byte is the original bump XOR a revision mask. For version
`v`, the low bits hold `v - 1` and bit seven gives the parity of that
index. The mask for version one is zero. Different supported versions
differ by at least two bits. The mask selects a revision. It does not checksum
the user's data. For each access the program checks the record key,
owner, exact length and full new layout ID, holds its borrow, verifies
the signer and instance owner and reconstructs the original PDA with
the recovered nonce. It checks the complete digest and rejects points
on the curve. The original counter accepts an explicit creation bump.
Forcing a fresh canonical search would reject some of its valid accounts.

Only the body is exposed to the update callback. The runtime validates
a staged value before writing. The [host tests](../../tests/shared_revisions.rs)
also cover a third revision, reserve bytes, snapshot decoding, held
borrows, the write gate and failed callbacks. This mechanism assumes a
trusted owner program. A malicious upgrade with unrestricted write access
to its own accounts can violate the protocol.

## What was tested

The first ELF initialized and incremented an account. A second program
image at the same ID consumed those exact bytes, migrated them, checked
the count, incremented and checked it again. The original image refused
the migrated bytes. A third image changed a field name while keeping
its width and version. It derived the same record address and failed
all three operations with `InvalidAccountData`.

The replay counted 1,225 other refusals. It changed each of the 64
fingerprint bits and tried every other bump byte on migration, increment
and read. It also tried bad owners, signers, keys, lengths, privileges,
registration replay and overflow. The SDK classified all 256 candidate
bumps. The program accepted 141 valid off-curve derivations and rejected
115 on-curve candidates at both migration and read.

## Code size experiments

| Build | ELF bytes | Register CU | Upgrade CU | Read CU | Increment CU |
|---|---:|---:|---:|---:|---:|
| One live rent lookup and joined seed | 8,336 | 1,408 | 452 | 448 | 556 |
| Share the record check | 7,856 | 1,408 | 475 | 471 | 580 |
| Share the address proof | 8,296 | 1,408 | 482 | 485 | 590 |
| Share the program and record key checks | 7,904 | 1,415 | 464 | 463 | 568 |
| Inline both checks and use the PDA funding path | 8,512 | 1,408 | 450 | 447 | 554 |
| Use the PDA funding path with default inlining | 8,264 | 1,408 | 452 | 448 | 556 |

The small builds with shared checks increased the cost of individual
accesses. The retained version uses the existing contiguous seed, reads
live rent once, accounts for prefunding and uses the same address proof
for the Rust snapshot reader. The experimental builds used unoptimized
host build dependencies with the same target profile. The first and last
four-instruction measurements in the top table use the regular profile.

## Comparison and verification

The [ordinary](../header-review-2026-12-16/scorecard.md) and
[managed](../managed-origin-2026-12-16/scorecard.md) per-peer tables
still show **16/17** compute rows, **3/4** binary sizes and **5/5**
account sizes leading or tied. These tables describe the ordinary
instructions and account forms. The additional upgrade workload is
reported separately. The 28 grid programs and ten local rows were
rebuilt. The other 21 peer entries use earlier measurements.
The [grant](../managed-revision-2026-12-17/README.md) and
[signed vault](../origin-cost-2026-12-16/README.md) matched their
previous measurements.

The workspace passed 3,698 tests with 156 ignored, including trybuild.
The separate documentation suite passed 17 with 304 ignored. Strict
Clippy, formatting, 28 API locks and the 1,096-site unsafe map passed.
Miri passed 30 tests and Tree Borrows passed 20. Kani verified all 22
runtime harnesses, including the mask round trip and distance proof.
The five existing fuzz targets completed 13 seconds each. The separate
native Kani suite was not rerun. Builds used the working tree on
`039d5e5ec0c332e415447e05a3d932db524f7f11`. The copied migration
module differs from the final file by a two-line comment naming this
API. Both hashes are recorded.

## Replay

Use Agave 4.5.0, Mollusk 0.18.1, cargo-build-sbf 4.6.0, platform-tools
v1.57 and the recorded sBPF v3 release profile. The pinned Pina checkout
is `565bfc4e43bc8714601a31ea748a5f4c18e58ca9`. Use fresh absolute paths.

```sh
python scripts/bench-framework-comparison.py --peer-checkout "$PINA" --out "$GRID"
CARGO_TARGET_DIR="$HOST" python audit/shared-revision-2026-12-17/check.py --source --grid "$GRID" --peer-checkout "$PINA" --out "$OUT"
cargo test --locked -p hopper-lang --features proc-macros --test shared_revisions
```

Run `python audit/shared-revision-2026-12-17/check.py` to check saved
records. Pass `--grid "$GRID" --out "$OUT"` to compare existing output.
