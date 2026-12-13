# Hopper comparison and release checks · December 12, 2026

[Compiler output, every peer and row](scorecard.md) · [Packed with return folding, every peer and row](folded.md) · [Peer tools and developer experience](developer-experience.md) · [Independent trial kit](../../bench/anchor-idl/observer/README.md)

**Final cycle.** [Both guards and the narrowed dispatcher](paired-guard/README.md) improved 16 of the original 17 instruction measurements and reduced total program size by 552 bytes. Including the optional Pinocchio entrypoint, Hopper leads or ties on 11 of 17 compiler rows and 13 of 17 folded rows. The latter include counter creation at 1,459 CU and guardian pause at 64 CU. Program size and rent still trail the cheapest peer. The [first compiler scorecard](first-scorecard.md) and [first folded scorecard](first-folded.md) preserve the intermediate comparison.

## What changed in the baseline

The [upstream check](refs.json) ran on December 12 in Chicago, December 13 UTC. Release and development refs for the eight projects still matched the preceding local pins. The rebuild reused the matching lockfiles. The [control](control-results.json) reproduced the 28 release images and 14 additional compiler measurements. [Build hashes](control-builds.json) · [Operation CU and account costs](control-flows.json) · [Development branches](branches.json) · [Pinocchio main](pinocchio-main.json) · [Tag and option checks](extra.json)

We also built Pinocchio's optional `program_entrypoint_with_r2!` on the same fixtures. That matters for ranking even with the same dependency version. The raw hello matched Hopper at 105 CU and 592 bytes. With the same selector, account count and signer checks, Pinocchio used 120 CU and 1,008 bytes. We keep the upstream log-only row in the headline count, report the checked contract separately and count the two additional creation gaps. [Five builds and VM results](r2.json) · [Build driver](pinocchio-r2.py) · [Checked contract](../framework-cycle-2026-12-12/README.md#hello-with-the-same-signer-and-selector-checks)

The [scorecard](scorecard.md) distinguishes the Pina options and Quasar branches. Typhoon's hello checks an address and logs a different message. We have no measured equivalent for Star Frame, Steel or Zeropod on this grid. Unmeasured rows contribute no wins. CLI availability or an example in a repository gives no evidence of a developer's elapsed time.

## Account costs

The default counter initializes in 1,461 CU and increments in 334 CU. Its account holds 25 bytes and requires 1,064,880 lamports in the pinned VM. The stored-seed version verifies a canonical bump on creation. It initializes in 3,053 CU, holds 57 bytes, requires 1,287,600 lamports and increments in 169 CU. Other stored-seed variants accept a supplied valid bump or quoted rent. Their initialization contract differs, so we keep each on its own line. [All counter variants](scorecard.md#alternate-contracts-and-layouts)

Each of the five default account types is 15 bytes and 104,400 rent-exempt lamports above the smallest corresponding peer. The member and proposal figures are per account. Rent is the minimum balance read in the benchmark VM. Deployment bytes count the executable separately. [Account table](scorecard.md#account-bytes--rent-exempt-lamports)

## Reproduction

The base commit is `d1427ee7455790174ae8b06ed40d995e9fe59614`. The working directory already contained changes. The [final source hashes](paired-guard/source.json) and [combined lowering diff](paired-guard/lowering.patch) identify the latest changes. The [first source hashes](source.json) and [first diff](lowering.patch) identify the intermediate state. These are development measurements. The clean-checkout publication tables in `bench/framework-comparison/results` remain at their earlier revision.

Use cargo-build-sbf 4.4.0 with platform-tools v1.57, host rustc 1.96.0, sBPF v3, fat LTO, one codegen unit, opt-level 3 and release overflow checks disabled. The additional compiler results include separately labeled v0 programs. The peer grid uses the Pina verifier with Mollusk 0.14.0 and the [layout observer](../framework-baseline-2026-12-11/observe-layouts.py). The Hopper variant verifier uses Mollusk 0.15.1. [Control build metadata](control-results.json) · [Retained build metadata](results.json) · [Program and dependency lock hashes](builds.json)

Use Pina fixture checkout `7e49c7dde4b2b0d937c02507296e8bee00a1e954`. Reproduce the [default branches](../framework-baseline-2026-12-11/default-branches/README.md), [Quasar adaptations](../framework-baseline-2026-12-11/quasar-default-branch/README.md), [Anchor next locks](../framework-baseline-2026-12-11/locks/) and [Typhoon release lock](../framework-cycle-2026-12-11/typhoon-v0.3.0.lock) at the revisions in [refs.json](refs.json). The Pina release checkout is separate from its main checkout.

From the repository root with Python 3.10 or later, substitute local checkouts, output paths and the compiled test executable. Use the same observer, CLI and variant verifier for control and candidate. The deployment script checks the CLI and observer hashes against the [compact header run](../framework-cycle-2026-12-12/compact-headers.json).

```sh
A=audit/framework-baseline-2026-12-12
python scripts/bench-framework-comparison.py --peer-checkout "$PINA" --out "$RUN"
python "$A/pinocchio-r2.py" --peer "$PINA" --verifier "$OBSERVER" --selector-test "$SELECTOR" --out "$R2"
python "$A/replay-extra.py" --lab "$EXTRA" --verifier "$OBSERVER" --cli "$CLI" --pina "$PINA_TAG_BUILDS" --typhoon "$TYPHOON/hello_world.so" --r2 "$R2"
python "$A/deployments.py" --cli "$CLI" --verifier "$OBSERVER" --release "$RUN" --branches "$BRANCH_BUILDS" --typhoon "$TYPHOON" --r2 "$R2" --output "$DEPLOYMENTS"
python "$A/variants.py" --cli "$CLI" --verifier "$VARIANT_VM" --release "$RUN" --output "$VARIANTS"
```

The raw `control-` and `single-` files were prefixed after capture. Each report's relative `flows.json` means the same-prefix file. Run `python "$A/check-comparison.py"` on the archived receipts and `python "$A/scorecard.py"` to regenerate both cycles' tables. To run the example counter probe, use the [trace observer manifest generator](../framework-cycle-2026-12-12/trace-observer.py) and [lock](../framework-cycle-2026-12-12/trace-observer.lock), add [the Rust source](counter-parity.rs) as `src/bin/counter-example-parity.rs`, build with `cargo build --locked --release --bin counter-example-parity` and pass the two compiled counter paths, control first.

The unprefixed result files here describe the first retained cycle. The [second cycle](paired-guard/README.md) has its own copies. Each includes a full grid rebuild and rerun. The controls and external peers are shared.

## First cycle

**Single-instruction dispatch.** We compared shared cold error conversion, direct conversion for a single instruction and direct conversion with a one-slot account bound. In the [broad trial](single-results.json) hello fell from 776 to 736 bytes and kept 112 CU. All other headline CU and sizes held. A second program changed hash at equal size. The [counter replay](parity.json) showed a 73 to 76 CU regression on successful increment, including a padded instruction. Missing and extra accounts cost another CU each. The broad version also regressed with the packed guard. We rejected both broad versions. [Broad source](../framework-cycle-2026-12-12/single-instruction-errors/candidate.patch) · [Release calls](single-flows.json) · [Images](single-builds.json) · [Broad safety run](single-safety.json)

**Writable state.** We considered a general packed header comparison, keeping the original guard on initialization seed inputs, and reading paired permission flags. The second approach avoids the measured proposal-creation regression. It loads one header word for ordinary exclusive holds, retains the host same-address registry check and preserves the order of immutable and borrow errors. Initialization seed inputs retain their original lowering. [Earlier variants, compiler results and proof](../framework-cycle-2026-12-12/README.md)

**Combination.** Restrict inlined error conversion to a single typed handler with one account slot and no remaining accounts. On the independent two-account counter the narrowed combination preserved all 15 outcomes and final accounts. Successful increment stayed at 73 CU and read-only refusal fell from 25 to 24. This example is distinct from the PDA counter in the comparison. [Observer source](counter-parity.rs) · [Probe results](parity.json)

The four release binaries shrank by 40, 16, 64 and 136 bytes. Eleven operations used less compute and six tied. All 24 peer binaries matched control hashes. The compiler outputs and the copies packed with `--compact-headers --fold-returns` have separate tables. Packed comparisons cover 47 inputs and 190 measured instructions in each mode. For each image the observer checks account layouts and compares the packed instructions against the plain program. [All 380 calls](deployments.json) · [Counter alternatives](variants.json)

## First cycle verification

- [Workspace](workspace.json) passed 3,545 tests in 305 suites, including trybuild. The run reported 139 ignored tests. [Diagnostic logging](safety.json) passed another 565 runtime tests. We strengthened the [compiled selector test](../../bench/framework-comparison/verifier/tests/single_selector_sbf.rs) and ran it on checked Pinocchio r2 and both Hopper images.
- [Miri and fuzz](safety.json) covered 70 selected runtime tests under Tree Borrows and a separate [same-address alias test](../../crates/hopper-runtime/tests/packed_guard_alias.rs) with diagnostic logs and a thread-local registry. Five bounded fuzz targets completed 91,498,743 executions in total. The recorded run length is a sample.
- Kani verified eight runtime and 74 SPL harnesses, the [91 scanner partitions](scanner.json) and the [symbolic writable word](../framework-cycle-2026-12-12/writable-guard/header-proof.rs) against the retained native implementation. The [27 native obligations](../framework-cycle-2026-12-12/verification.json) have cumulative evidence across runs and source hashes. These counts have different scopes and overlap.
- [The inventory](program-sizes.json) covers 87 program builds. Fifteen shrank by 664 bytes in total and 72 reproduced their original hashes. Replay with `python program-sizes.py CHECKOUT EMPTY_OUTPUT --cycle first` from this audit directory. The inventory checks size and build diagnostics. Instruction coverage comes from the measured grid and the separate executable tests.
- All 14 [compiled hello, vault and treasury tests](suites.json) passed. The default PDA counter used 334 CU at each of [11 tested instruction lengths](padding.json). [Three invalid payloads](counter-refusals.json) preserved the exact errors. The [two-account example](parity.json) separately checks full output accounts and rollback.

## Application upgrade

A historical Marinade account and original application executable ran on a private validator. The same immutable Pinocchio caller drove pause and resume across a real loader upgrade. In one repeat the first event from the original executable was missed. Anchor 0.28.0 hands back a listener ID before the logs subscription has necessarily been acknowledged. The [replay](../framework-cycle-2026-12-12/marinade/client/replay.cjs) now waits for the shared subscription to reach the subscribed state before the first call. This uses a private hook in the pinned web3.js client. Recheck it on dependency changes.

[Original study and inputs](../framework-cycle-2026-12-12/marinade/README.md) · [Initial replay](marinade.json) · [First synchronized replay](marinade-ready.json) · [Second synchronized replay](marinade-repeat.json) · [Rebuilt retained port and caller](marinade-retained.json)

## Independent trial and publication

No independent participants are available yet. The [task](../../bench/anchor-idl/observer/task.md), [attempt record](../../bench/anchor-idl/observer/attempt.json) and [report generator](../../bench/anchor-idl/observer/report.py) are ready for consented sessions. The rehearsal and synthetic unit tests are excluded. Completion, time to deployment and the top three obstacles remain unmeasured. Release 0.6.0 remains open.
