# The 0.6.0 counter and signed rent calculation · December 15, 2026

[Release history](history.md) · [All peers](scorecard.md) · [Build hashes](builds.json) · [Instruction measurements](flows.json) · [Counter variants](results.json) · [Tests](verification.json)

The [release README](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/v0.6.0/README.md)
featured the variant that **stores the authority, accepts a caller-supplied
nonzero bump and reads live rent**. It took 167 CU to update. The default
counter hashes the address during the update and uses a smaller account.

| Hopper sBPF v3 | ELF bytes | Create CU | Update CU | Account bytes | Minimum lamports |
|---|---:|---:|---:|---:|---:|
| 0.6.0 stored authority | 3,160 | 1,458 | 167 | 57 | 476,375 |
| Current stored authority | 3,032 | 1,457 | 166 | 51 | 460,925 |
| 0.6.0 address hashed | 3,360 | 1,448 | 328 | 25 | 393,975 |
| Current address hashed | 3,240 | 1,447 | 328 | 20 | 381,100 |
| Pinocchio default | 5,336 | 1,489 | 1,719 | 10 | 355,350 |
| Pinocchio r2 | 3,200 | 1,459 | 1,703 | 10 | 355,350 |
| Anchor 2 RC4 | 8,216 | 3,556 | 640 | 24 | 391,400 |

Both 0.6.0 rows use the [Agave 4.5 remeasurement](../agave-4.5-2026-12-14/results.json).
The [release capture](release.json) matches both ELF hashes, both CU
columns and both account lengths. Its older VM used a different rent rate.
This table uses 2,575 lamports per byte and 128 bytes of overhead throughout.
The stored-authority program beats r2 by 168 ELF bytes and costs 41 more
bytes per account. The default counter remains 40 ELF bytes larger than r2.
The 51-byte format requires migration for existing 57-byte state.

## What changed this cycle

Against the [previous build](../binary-size-2026-12-15/README.md), both
counters above and the vault lost 16 ELF bytes apiece. The account-walk
counter lost eight. All 17 instruction costs, all five account lengths
and the two independent gate programs held steady. The full peer score is
16 of 17 instructions, one of four program sizes and zero of five account
lengths. The checked hello remains 112 CU in 736 bytes versus 120 CU
in 1,008 bytes for checked r2. Both log-only programs use 105 CU and 592 bytes.

The [derive](../../crates/hopper-macros-proc/src/context.rs) chooses a
local calculation for a PDA `InitAccount` in a context with one live rent
read and no nested contexts. Quoted balances, ordinary signer creation
and the cache for multiple reads retain their existing paths.
The [runtime](../../crates/hopper-runtime/src/rent.rs) still reads Rent
and propagates a failed read before creation. The product and the 1.0
threshold follow the native calculation. On other thresholds, rotating
the product left one bit puts the overflow bit in the low position.
An exact double is even. An odd result or a threshold pattern above 2.0
returns the maximum balance. This keeps the overflow test with the
fallback value. The System Program still requires the PDA signature and the
payer still covers only the shortfall.

The Kani harness `local_rent_scale_matches_native` checks all 64-bit
products and all 64-bit threshold patterns against the [native
calculation](../../crates/hopper-native/src/sysvar.rs). The existing
fingerprint, owner, signer, borrow and write-policy checks are unchanged.

## Trials

Each trial includes the complete 28-program run, local variants, build hashes
and a source patch. In a separate checkout reverse [the retained patch](retained.patch)
before applying one variant. Use `--allow-regression` to collect a rejected
run. The final repeat enforced the new baseline.

| Change | Counter / vault / treasury ELF bytes | Decision |
|---|---|---|
| [Inline the native fallback](inline/flows.json) · [patch](inline/variant.patch) | 3,224 / 6,104 / 18,072 | Rejected. Creation rose 2 CU on all three programs. |
| [Test overflow before doubling](early-overflow/flows.json) · [patch](early-overflow/variant.patch) | 3,224 / 6,104 / 18,104 | Rejected. The compiler kept the rate for another multiplication. Counter and vault initialization each rose 2 CU. |
| [Keep the product opaque](barrier/flows.json) · [patch](barrier/variant.patch) | 3,280 / 6,160 / 18,104 | Rejected. Both programs grew by 24 bytes and creation rose 1 CU. |
| [Test the rotated low bit](flows.json) · [patch](retained.patch) | 3,240 / 6,120 / 18,104 | Kept. All 17 instructions held their costs. |
| [Return known selector errors directly](direct-errors/flows.json) · [patch](direct-errors/variant.patch) | 3,232 / 6,112 / 18,104 | Rejected. Counter creation rose 2 CU. All four vault and ten treasury calls rose 1 CU. The independent entry program grew eight bytes. |

## Reproduction

Follow the [build and replay commands](../../bench/framework-comparison/README.md).
The Hopper working tree is based on `cac37fd5be4912f64d697c6f44364d57da0ff5e9`.
Pina fixtures are pinned to `565bfc4e43bc8714601a31ea748a5f4c18e58ca9`.
Rust 1.99.1, cargo-build-sbf 4.6.0, platform-tools v1.57, sBPF v3,
fat LTO, one codegen unit, optimization level 3 and disabled overflow
checks apply to the comparison. The VM uses Mollusk 0.18.1 and Agave
4.5.0. The [19 additional builds](extensions.json) come from the
[earlier same-day rebuild](../binary-size-2026-12-15/README.md) under
the same [peer revisions](../agave-4.5-2026-12-14/refs.json).

The [control](controls.json) and [candidate](replays.json) matched on
38 default counter, 32 vault and 32 stored-authority cases. The new test
compares both binaries on canonical and lower valid bumps at two rates
with six starting balances each. It checks the payment and stored bytes,
then verifies that an authorized update changes only the count and an
incorrect signer leaves state intact. Both [gate programs](gates.json)
reproduced their previous ELF hashes and all 37 CU observations.

Run `python audit/counter-size-2026-12-15/check.py` to verify the saved
measurements and regenerate the history. The release rows come from
`git show v0.6.0:bench/framework-comparison/results/results.json`.

## Verification results

The full grid and local variants matched across the two builds, and
all 25 compiled checks passed on both. The final locked workspace run
passed 3,600 tests including trybuild, with 145 ignored. The documentation
run passed 16 with 304 ignored. Clippy with warnings
denied, rustfmt on 123 packages, the guide table check and six comparison
driver tests passed.

Miri passed 71 core tests and six supplemental executions, including
a repeat of the nested balance-policy test. Kani passed 15 runtime and
74 SPL harnesses. The [1,264 native proofs](../header12-2026-12-14/verification.json)
are carried forward after verifying the digest of all 45 native Rust
files. All five fuzz targets completed a 15-second budget each, totaling
93,840,814 executions.

## Guarding gains between commits

The [driver](../../scripts/bench-framework-comparison.py) previously checked
local variants only against the results at Git HEAD. The default programs
already had a separate check against the retained grid. The two checks now
use the same audit directory. The driver also keeps the comparison against
Git HEAD so a newer improvement remains protected.

We replayed the [previous capture](../binary-size-2026-12-15/results.json)
through both checks. It passed against the commit, which recorded 3,160
bytes for the stored-authority counter. The combined check correctly
rejected 3,048 bytes against the retained 3,032. The [verification
record](verification.json) lists every difference. A third complete
rebuild reproduced all ELF hashes, CU and layouts. The [offline
test](../../scripts/test-framework-comparison.py) also raises each cost
by one in isolation and checks both directions of baseline selection.
