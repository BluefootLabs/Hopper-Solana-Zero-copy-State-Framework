# Smaller dispatch errors · December 14, 2026

[Full peer scorecard](scorecard.md) · [Grid](flows.json) · [Program hashes](builds.json) · [All counter variants](results.json) · [Checks](verification.json)

Counter, vault and treasury each shrank by eight bytes. All 17 accepted
instructions held their costs. The [account layout](../README.md) still
saves five bytes per account against the 16-byte control. The ten-byte
gap to the smallest peer remains on all five accounts.

| Fixture | Previous ELF bytes | Current ELF bytes | Smallest peer bytes |
|---|---:|---:|---:|
| Hello | 736 | 736 | 592 |
| Counter | 3,352 | 3,344 | 3,200 |
| Vault | 6,344 | 6,336 | 5,992 |
| Treasury | 18,368 | 18,360 | 20,008 |

The checked hello takes 112 CU against 120 for Pinocchio r2 with
the same checks. The two log-only programs take 105 CU each. The
[scorecard](scorecard.md) includes the log-only peer in the rankings.

## Return code and refusal costs

The shared dispatcher receives a 32-bit custom error code. It takes
its additive inverse in 32 bits and subtracts that value from 2^32
in 64 bits. For any nonzero code the result is the original code.
Zero maps to 2^32 as required by the loader. Built-in errors and inline
callers keep the original converter. The [runtime tests and proof](../../../crates/hopper-runtime/src/error.rs)
compare return codes for all variants, including every possible custom value.

Three earlier forms failed the regression checks.

| Trial | Measurement that ruled it out |
|---|---|
| [Share the built-in shift](../shared-tag/README.md) | Empty counter instruction +4 CU and a vault refusal +3 CU |
| [Wrap an increment](../wrap-increment/README.md) | Both refusals +1 CU |
| [Subtract the inverse inline](../inline-negation/README.md) | Raw counter +88 bytes and initialization +3 CU |

The [compiled replays](refusals.json) cover 24 counter cases and 32 vault
permission combinations. All 56 kept the same return values, account
state and CU as the [11-byte control](../flows.json). They include corrupted
header bytes, invalid bumps, owner and signer failures, read-only accounts,
overflow and attempts to initialize occupied accounts. Another 24 compiled
checks exercised hello, seeded counters, vault and treasury.

## Reproduction

Follow the [comparison commands](../../../bench/framework-comparison/README.md).
Both full builds used the same working tree based on
`cac37fd5be4912f64d697c6f44364d57da0ff5e9`, Rust 1.99.1,
cargo-build-sbf 4.6.0, platform-tools v1.57, sBPF v3, Agave 4.5.0 and
Mollusk 0.18.1. All 28 build hashes, flow measurements and local counter
variants matched between runs. The [19 additional peer measurements](../../agave-4.5-2026-12-14/extensions.json)
and [peer pins](../../agave-4.5-2026-12-14/refs.json) use the same toolchain.
The local date was December 14 in Chicago, December 15 UTC.

## Safety checks

The [locked workspace and proof results](verification.json) include
3,591 workspace tests passed and 144 ignored. The doc suite passed
16 with 304 ignored. Trybuild, five fixed-layout compiler cases, Clippy
with warnings denied and formatting on 123 packages passed.

Miri passed 70 Tree Borrows tests and two error ABI tests. Kani verified
11 runtime and 74 SPL harnesses. The 1,264 native proofs use the
[earlier record](../../header12-2026-12-14/verification.json) after matching
the source digest for all 45 files. Five fuzz targets completed
94,718,879 executions. The verification record includes LF-normalized
source hashes for the files changed in the two cycles.
