# Agave 4.5.0 comparison, December 14, 2026

The [subsequent header12 run](../header12-2026-12-14/README.md) reduced all five
account allocations. This page records the Agave migration with the original
16-byte layouts.

[Every peer, instruction and allocation](scorecard.md) · [Alternate compiler](v1.58/scorecard.md) · [Counter variants](results.json) · [Network readings](../network-2026-12-14/README.md)

Hopper led or tied on 16 of 17 instructions. All four default programs kept
their [December 13](../call-records-2026-12-13/flows.json) executable hashes,
byte lengths and CU. Switching the host VM and builder preserved performance.
The treasury had the smallest binary. Pinocchio r2 beat the other three by
144, 160 and 360 bytes respectively.

| Workload | Hopper CU in call order | ELF bytes | Smallest peer ELF | State bytes / minimum lamports |
|---|---|---:|---:|---|
| Checked hello | 112 | 736 | 592 | none |
| Counter | 1,448 / 328 | 3,360 | 3,200 | 25 / 393,975 |
| Vault | 1,356 / 1,235 / 87 / 120 | 6,352 | 5,992 | 65 / 496,975 |
| Treasury | [Ten instructions](scorecard.md#treasury) | 18,392 | 20,008 | treasury 100 / 587,100, member 99 / 584,525, proposal 163 / 749,325 |

The hello row counts the fastest log-only entrypoint. Pinocchio r2 and
Hopper substrate each took 105 CU and 592 bytes. With selector, exact count
and signer checks, Pinocchio r2 took 120 CU and 1,008 bytes. Hopper's
macro kept all three checks. Guardian pause tied Quasar master at 64 CU
and treasury deposit tied Quasar's release branch at 1,217 CU.

Each of the five default allocations cost 15 bytes and 38,625 lamports more
than the smallest peer allocation. Hopper keeps the 16-byte checked header.
The stored-seed counter takes 167 CU to update, at 57 bytes and 476,375
lamports. Quoting the minimum and allowing any valid bump brought its create
to 1,336 CU. The quoted instruction carries eight more bytes. A quote one
lamport short triggered Mollusk's rent check. Rent figures are refundable
balances required at creation.

## What ran

The host ran Rust 1.99.1 (58cf8f9c3), Mollusk 0.18.1, Agave 4.5.0 and
solana-account 5.4.0. Both verifiers set the rent sysvar to the observed
2,575 lamports per byte. Each row ran locally on a compiled program.
The network observations supply rent and deployment policy only.

Mollusk's two crates require solana-message v5. Agave 4.5 implements its
message traits on v6. A [private type adapter](../../tools/mollusk-message-compat/lib.rs)
re-exports the four imports from v6.0.0. It contains no message processing
or VM logic. The [observer lock](../../bench/framework-comparison/observer/Cargo.lock)
and [workspace lock](../../Cargo.lock) resolve the same runtime, feature set
and loader. The driver checks these pins and the v3 ELF header.

The same cargo-build-sbf 4.6.0 built every row as sBPF v3 with fat LTO,
optimization level 3, one codegen unit and overflow checks disabled. We
compared two compiler backends on the same source before choosing the pin.

| Platform tools | Bundled Rust | CU leads or ties | Smallest binaries |
|---|---|---:|---:|
| v1.57, retained | 1.95.0-dev (ae660768a) | 16 / 17 | 1 / 4 |
| v1.58, builder default | 1.95.0-dev (1e20dd0d5) | 15 / 17 | 1 / 4 |

The [second build](v1.58/README.md) saved bytes but raised four CU figures.
The retained build uses an explicit compiler version for all frameworks.

## Reproduction

The base revision was `cac37fd5be4912f64d697c6f44364d57da0ff5e9` with
the working changes in this checkout. The capture marks the source dirty.
[Build records](builds.json) identify each lock and ELF by SHA-256.
The timestamps in JSON use UTC. The local date was December 14 in Chicago.

For the subsequent account format, follow the [fixture commands](../../bench/framework-comparison/README.md).
The pinned Pina checkout at `565bfc4e43bc8714601a31ea748a5f4c18e58ca9`
supplies the upstream verifier and fixtures. [The grid](flows.json) covers
28 builds and records instruction arguments, results and each allocation.
The upstream verifier runs from a temporary directory. Its account observations
read successful post-state, check the owner and ask the VM for minimum rent.
The local verifier independently checks hello and counter against the same binaries.
The migration captured both candidates with `--allow-regression` for comparison.
The default gate now checks the entire grid against the retained capture.

[19 additional builds](extensions.json) cover Quasar master, Anchor master
and anchor-next, Typhoon main and v0.3.0 hello, and Pinocchio's r2 entrypoint
including the [checked control](../framework-cycle-2026-12-12/README.md#hello-with-the-same-signer-and-selector-checks).
Each records its source revision, source and lock hashes, invocation and ELF
digest. The [extra fixture recipes](../framework-baseline-2026-12-12/README.md)
supply the branch adapters. We isolated Cargo targets by branch and separated
the two r2 hello builds after finding a shared-target cache collision. Only
fresh builds with the expected source and lock hashes count. Typhoon main
used a standalone Cargo workspace to avoid an enclosing manifest.

[Peer heads and tags](refs.json) also cover Star Frame, Steel and Zeropod.
We have no equivalent measured rows for those three. Typhoon checks an
address and logs its own message. The [developer survey](../framework-baseline-2026-12-12/developer-experience.md)
and [independent trial](../../bench/anchor-idl/developer-trial.md) are separate
from these execution measurements. No participant timings were collected.

Run `python audit/agave-4.5-2026-12-14/scorecard.py` to regenerate the
scorecards for both header formats on each compiler.

## Verification

The locked workspace run passed 3,578 tests, including trybuild, and
ignored 144. The separate documentation run passed 16. Workspace Clippy
passed with warnings denied. Rustfmt passed in batches of eight packages.
Each backend also passed 25 compiled-program checks covering the selector,
seeded counter, vault, treasury and checked r2 hello. These are selected
compiled suites. The workspace run alone skips cases that require external
programs. Tree Borrows Miri passed 70 tests. Kani 0.67.0 verified all eight
runtime tail harnesses and 74 SPL harnesses (45 Token, 15 Token-2022,
three associated token and 11 Metaplex). All five cargo-fuzz 0.13.2 smoke
targets passed on nightly-2026-08-01 with `-max_total_time=15 -timeout=5`.
The [native raw-input proofs](../header12-2026-12-14/verification.json) cover 1,264 harnesses.
