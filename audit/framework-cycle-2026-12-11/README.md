# December 11 framework comparison and proof results

Hopper leads **13 of 17** shared instruction paths across the measured releases and development branches. It has the smallest default executable on all four workloads. Four instructions trail a peer. Five default account layouts require 15 extra bytes and 104,400 extra rent-exempt lamports apiece. [Every peer and row](scorecard.md)

| Instruction | Hopper CU | Best peer CU | Difference |
| --- | ---: | ---: | ---: |
| Checked macro hello | 112 | 111, Pinocchio | +1 |
| Default counter update | 335 | 330, Quasar master | +5 |
| Treasury guardian pause | 66 | 64, Quasar master | +2 |
| Treasury deposit | 1,227 | 1,217, Quasar release | +10 |

## What was rebuilt

The 28 release-grid results, including ELF hashes, instructions, account bytes and rent, exactly reproduced the prior controls. The run used Hopper `d1427ee7455790174ae8b06ed40d995e9fe59614` with existing proof work in the working tree. The control and experiment both report a dirty tree. The Pina fixture checkout was clean at `7e49c7dde4b2b0d937c02507296e8bee00a1e954`. The grid used cargo-build-sbf 4.4.0, platform-tools v1.57, sBPF v3, fat LTO, one codegen unit, opt-level 3 and release overflow checks disabled. The Pina observer uses Mollusk 0.14.0 and the additional Hopper hello and counter variants use 0.15.1. [Control flows](flows.json) · [Build and lock hashes](control-builds.json) · [Toolchain and additional variants](control-results.json)

The reference inventory records GitHub releases, tags and default heads for all eight peer projects. Pinocchio main moved to `d14e7f6c4983550c00c8e89845a79de63b585cc4`. Its four freshly built ELFs match the prior hashes and the pinned crate release. Anchor master, Anchor next and Quasar master each ran four workloads. Typhoon's own hello ran at 131 CU. Pina v0.26.0 separately reproduced all eight default and optional ELFs and their instruction results. [Upstream refs](refs.json) · [Pinocchio main](pin-flows.json) · [Other branches](branch-flows.json) · [Pina tag](pina-tag.json) · [Fixture adaptations and lockfiles](../framework-baseline-2026-12-11/README.md)

### Typhoon release

Typhoon v0.3.0's own `examples/hello-world` used **138 CU and 3,064 bytes**. Its default branch used **131 CU and 2,864 bytes**. The verifier supplied selector `00` to Typhoon's declared program address and required its original log message on both builds. The release checkout was clean at `f9bb2524a59717871ec3025afd9ebfc23a73b396`. To rebuild, place the example in a standalone Cargo workspace, point its two relative Typhoon dependencies at the tagged crates, copy the recorded lockfile to that example and use the same v1.57 release profile as the grid. The verifier arguments and source and binary hashes are in the receipt. [Release receipt](typhoon-v0.3.0.json) · [Release lockfile](typhoon-v0.3.0.lock) · [Default branch](branch-flows.json)

## Rejected PDA lowering

We considered packing the full PDA hash input into one stack buffer, changing the alignment of the existing bump and program-ID suffix, and moving fixed seed lengths into the macro-generated verification call. The first option tests whether one SHA descriptor saves more than the extra copies cost. Its fast path accepts any validated short prefix followed by a 32-byte seed and one-byte bump. The existing general path handles other seed shapes. [Exact patch](flat-pda.patch) · [Earlier two-slice trials](../framework-baseline-2026-12-11/pda-input-trials.json)

The default counter update took **340 CU** and its ELF grew to **4,072 bytes**, up from 335 CU and 4,000 bytes. Initialization stayed at 1,463 CU and its 25-byte account required 1,064,880 lamports. The other 27 release-grid entries matched the controls, including hashes. The additional v3 raw counter rose from 336 to 341 CU, and the v3 account-walk counter rose from 341 to 347 CU. We reverted the patch. The original PDA implementation is the retained source. [Trial flows](flat-pda/flows.json) · [All trial variants](flat-pda/results.json)

A second cycle kept the same descriptors and placed the 32-byte program ID at an eight-byte aligned offset immediately after the bump. This isolated the cost of the copy. The counter update took **337 CU** and its ELF grew to **4,016 bytes**. The raw and account-walk counters also grew by 16 bytes and added 2 CU per update. The other 27 release-grid entries matched their controls exactly. We reverted this change as well. [Alignment patch](aligned-suffix.patch) · [All 28 replays](aligned-suffix/flows.json) · [Additional variants](aligned-suffix/results.json)

Run the comparison from the repository root against a clean checkout of the pinned Pina commit. To reproduce the rejected candidate, apply the patch to a disposable checkout and repeat the command with a separate output directory and `--allow-regression`.

```sh
python scripts/bench-framework-comparison.py --peer-checkout "$PINA_CHECKOUT" --out target/framework-control
```

## Rejected selector-only dispatch

We tested a generated fast path for handlers with no arguments. It used fixed program-ID and account-table offsets when the instruction contained only its selector. The existing path handled trailing bytes. Two other approaches would carry the validated account view into the write guard or change how the account header reports a refusal. We chose the offset change because it could eliminate dynamic address calculations without changing how a program accepts instructions. [Candidate patch](selector-only.patch)

The ordinary counter increment went from **335 to 334 CU**. Ten successful calls with trailing bytes went from **335 to 340 CU** each. Counter and vault each grew by **64 bytes** and treasury grew by **248 bytes**. Vault close saved 2 CU, withdrawal cost 1 CU more, and five treasury operations cost 2 CU more each. All five account layouts and their rent were unchanged. The other 25 release-grid rows matched their controls exactly. We reverted the change. [All changes](selector-only/comparison.json) · [All 28 rows](selector-only/flows.json) · [Additional executable variants](selector-only/results.json)

Both counter executables incremented the 25-byte account at instruction lengths 1 through 9, 16 and 17. An empty instruction and two unknown-selector inputs returned `InvalidInstructionData` in each executable. All 14 compiled hello, vault and treasury regression tests passed on both sets of executables. A second copy of the pinned observer reproduced all 28 trial rows byte for byte. [Control padding](control-padding.json) · [Candidate padding](selector-only/padding.json) · [Refusals](selector-only/counter-refusals.json) · [Compiled regressions](selector-only/suites.json) · [Build and lockfile hashes](selector-only/builds.json)

## Safety, compatibility and adoption

Kani 0.67.0 verified all 35 properties of the full-range integer rent harness with Kissat. The only harness edit selects the solver. The data-length bound of 10 MiB, the rate bound of 2⁴⁰, overflow checks and equality assertions are the same. The ordinary per-harness command passed again after the annotation. This brings cumulative native coverage to 20 of 27. Each of the seven remaining native harnesses reached its 100-second limit in the fresh run. The Tree Borrows Miri suite passed all 70 tests, and all five CI fuzz targets completed. [Proof commands, bounds and test counts](safety.json) · [Earlier runtime, SPL and native proofs](../framework-baseline-2026-12-11/verification.json)

The full workspace run passed 3,538 tests across 304 suites, including trybuild, with 139 ignored. All 14 compiled hello, vault and treasury replay tests passed when invoked explicitly, including the two historical before/after transfer comparisons. [Commands and executable hashes](safety.json)

Kani subsequently verified the full one-canonical-account obligation. Both length fields range from zero through eight, giving 81 possible frames. A host test checked every byte of each frame against the original writer. Kani then ran the same bounds-checked reader, raw parser, account-offset, instruction-range and program-ID assertions in each case. All 81 passed with unwinding checks enabled, and both endpoint cases passed again with the solver specified in the harness. This covers **21 of the original 27 native proof obligations**. Five multi-account differential obligations and the marker oracle still need verdicts. With the proof change applied and the dispatch experiment reverted, the workspace passed **3,539 tests** across 304 suites, including trybuild, with 139 ignored. [All 81 verdicts, bounds and source hashes](one-account-proof.json) · [Workspace results](safety.json)

The Whirlpool replay covers a historical account, an immutable CPI caller and one typed account subscription across a real state-changing local upgrade. Across Hopper, Anchor and Pinocchio, nine scripted Drift runs timed the prebuilt upload and nine measured the interval from a program rebuild through verified deployment. Independent developer observations and the release gate remain open. [Whirlpool fee upgrade](../whirlpool-fee-upgrade-2026-12-11/README.md) · [Faucet rehearsal](../faucet-rehearsal-2026-12-11/README.md)

After restoring dispatch and applying the proof change, we rebuilt all four Hopper release programs. Each ELF matched its control hash. Replaying them alongside the 24 peer images reproduced every instruction outcome, CU count, layout and rent value across the 28 rows. [Retained executables and replay](retained-replay.json)
