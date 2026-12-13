# Checked creation frames and stored-bump verification

December 12 to 13, 2026, Chicago time. [Compiler scores](scorecard.md) · [Folded scores](folded.md) · [Prior art](design.md) · [Receipt checks](check.py)

Hopper now creates the default counter in **1,455 CU** and the vault in **1,363 CU**. This puts creation 4 CU and 1 CU ahead of Pinocchio r2, respectively. Counter updates cost 329 CU. Hopper leads or ties on 14 of 17 compiler rows and 15 of 17 with the same return folding applied to every program.

| Compiler metric | [Previous control](../framework-creation-2026-12-12/init/flows.json) | [Retained](select/flows.json) | Change |
| --- | ---: | ---: | ---: |
| Counter initialization | 1,459 CU | 1,455 CU | −4 CU |
| Counter increment | 334 CU | 329 CU | −5 CU |
| Vault initialization | 1,365 CU | 1,363 CU | −2 CU |
| Counter program | 3,944 B | 3,920 B | −24 B |
| Vault program | 6,992 B | 6,976 B | −16 B |

The other 14 instructions tied their controls. The other two comparison programs matched their original SHA-256 digests. All 24 non-Hopper programs in the rebuilt grid matched their earlier results. [Frame changes](view/deltas.json) · [Owner changes](select/deltas.json) · [47 deployment pairs](select/deployments.json) · [Eight additional pairs](select/variants.json)

## How the call changed

Hopper already checked payload width and account count before reading the table. The old dispatcher passed a program ID reference and two slices to the creation call. For a simple automatic initialization with a fixed scalar payload and an exact account count, the entrypoint can pass one reference to the already checked input. The compiler knows the sizes of all three fields. The handler still receives the same ID, account slice and instruction data. Account records remain separate from the shared reference.

The generated C layout places the ID directly after the instruction and aligns the account pointers to eight bytes. Compile-time assertions check the offsets and alignment. This relies on the same aligned SIMD-0449 loader contract as the existing fixed-width path. Count and length refusals precede the cast. The table-free build retains its walk. For a seedless, argument-free creation whose entire body is a literal unit success, the macro may inline the bind and handler together. The code invokes the original function in either case. Explicit inlining boundaries and richer lifecycle policies keep their existing dispatch.

The [first retained traces](view/traces.json) and [control traces](../framework-creation-2026-12-12/init-traces.json) used the same observer. At counter creation the application executed 150 instructions instead of 153. At vault creation it executed 157 instead of 159. All four other creation traces matched exactly. The meter also charges for syscalls and CPI.

## Four creation trials

Each trial starts from the [same Hopper control](../framework-creation-2026-12-12/README.md). Each folder contains source hashes, builds, flows, the 14 additional measurements, both deployment modes and the inventory. The [design notes](design.md) record the alternatives and pinned peer sources.

1. **Rejected [borrowing the trailing bump](borrow.patch).** We tried reusing the instruction byte when it matched the validated bump, retaining a fallback for other callers. [Counter creation saved 1 CU](borrow/deltas.json), but [five programs grew](borrow/program-sizes.json) by 136 B combined. We next investigated the dispatch boundary.
2. **Rejected [sharing the entry frame](entry.patch).** We tried inlining a simple bind with a handler that only returns success. [Opening under the normal write gate](gate-entry.json) saved 6 CU and 64 B. [Vault creation and withdrawal](entry/deltas.json) each cost 1 CU more and the vault grew 16 B. The next trial isolated the system call in its own frame.
3. **Rejected [a raw instruction pointer](frame.patch).** Reconstructing the slices in an out-of-line adapter [saved 1 CU on updates](frame/deltas.json). Creation rose by 1 CU on the counter and 4 CU on the vault. The vault also grew by 8 B. We then tested a type that expresses the checked offsets and lengths together.
4. **Kept [the typed input view](view.patch).** The [inventory](view/program-sizes.json) has six smaller binaries and 81 unchanged hashes. The 200 B total includes the two release wins. [Gate opening](gate-view.json) fell from 1,372 to 1,366 CU. Opening under a sealed gate stayed at 529 CU. All three post cases tied their controls.

## Owner loads

After the typed frame passed, its [compiler results](view/scorecard.md) and [folded results](view/folded.md) became the control for the next five trials. Each candidate ran through the 28-program grid, 14 additional measurements, the compiled checks and the 87-program inventory. The archived inventories compare the same output hashes to this immediate control. The earlier 200-byte saving remained intact.

The [update traces](owner-loads.json) show how the four words of the program ID were loaded once to compare the owner and then again to copy the ID into a hash input. The three alternatives were to change the hash descriptors, keep the original suffix but express the copy as words, or change where the generated code maps errors to return values. We started with the copy because the [earlier descriptor experiments](../framework-cycle-2026-12-11/README.md) had increased CU.

| Trial | Default update CU | Counter B | Decision and next step |
| --- | ---: | ---: | --- |
| [5. Word copy on all verifications](words.patch) | 329 | 3,888 | Reject. [Canonical PDA grew 24 B](words/program-sizes.json). Restrict selection to verified owners. |
| [6. Held account only](held.patch) | 329 | 3,888 | Reject. [Twelve fingerprint and epoch failures](held/counter-checks.json) cost 1 CU more per mode. Leave a register free. |
| [7. Three words and one late load](three.patch) | 330 | 3,896 | Reject. [Fourteen invalid header cases](three/counter-checks.json) cost 1 CU more per mode. Move error conversion to the dispatch arm. |
| [8. Local conversion for held state](local.patch) | 329 | 3,920 | Reject. [Seven binaries grew](local/program-sizes.json), including 176 B in vault and 1,080 B in treasury. Select by the actual layout. |
| [9. Select by layout](select.patch) | 329 | 3,920 | Keep. [The counter](select/counter-checks.json) improved with no slower refusal. [Inventory](select/program-sizes.json) checks every binary. |

The general local conversion also failed the deployment runner's cost gate on vault withdrawal. We retained that failure. The [diagnostic deployment record](local/deployments.json) remeasured the four Hopper images in both modes and reused the 43 unchanged peer controls with their original hashes. [Trial 8 deltas](local/deltas.json) include the vault and treasury regressions. The regular runner completed all 47 pairs for the final candidate.

The accounts derive chooses the word copy only for a local held account with the normal owner checks and a bump read from the account. The layout's `SEED_PARTS` determines whether the generated path hashes or compares stored seeds. The same condition selects local error conversion. A stored-seed layout retains shared error conversion. No seed, bump, hash descriptor or account byte changed. The conditional applies to shared and exclusive holds, independent of any fixture name, discriminator or program ID.

The final update executes 92 application instructions against 96 in the frame-only build. The [compiled test](../../bench/framework-comparison/verifier/tests/counter_frame.rs) compares raw return values and all resulting accounts. The 29 cases matched in each of three modes. In the compiler build, fingerprint and epoch refusals fell by 9 CU. The regular update saved 4 CU. Empty, short and long creation inputs cost the same. The earlier counter's 3,920 bytes already included the frame change.

The [Kani harness](words/suffix-proof.rs) compares all 33 bytes of the new hash suffix with the old copy for a symbolic program ID and bump. [The proof](words/suffix-proof.json) passed with unwinding set to 35. A bound of 6 did not cover the 33-byte comparison in Kani's `memcmp`. The [late-load experiment](three/suffix-proof.json) also passed Kani and Miri. Only the safe slice copy is in the retained owner optimization. The [peer review](design.md#typed-dispatch-and-owner-loads) covers both changes. The [write-gate replay](gate-select.json) matched the first retained binary and all five measured paths.

## Program size

The [byte counts](select/footprint.json) cover the exact release images and every successful comparison call. A byte outside this flow can implement a refusal, another valid branch or shared runtime code. These counts alone cannot establish that code is removable.

| Program | Hopper B | Pinocchio r2 B | Gap B | Hopper code outside flow B | r2 code outside flow B |
| --- | ---: | ---: | ---: | ---: | ---: |
| Counter | 3,920 | 3,200 | 720 | 1,248 | 440 |
| Vault | 6,976 | 5,992 | 984 | 2,400 | 1,544 |
| Treasury | 20,832 | 20,008 | 824 | 7,040 | 2,248 |

Hopper's checked hello uses 112 CU and 736 B against 120 CU and 1,008 B with equivalent checks on Pinocchio r2. The original log-only comparison remains visible at 105 CU and 592 B. Hopper's separate raw hello matched that executable. The other compiler gaps are guardian pause (1 CU) and treasury deposit (7 CU). The next experiment should inspect the guardian and admin paths and how the compiler represents shared refusal code. The [17 prior treasury trials](../treasury-cu-2026-12-09/README.md) remain excluded.

## Account costs

| Counter layout | Creation CU | Update CU | Program B | Account B | Rent-exempt lamports |
| --- | ---: | ---: | ---: | ---: | ---: |
| Default | 1,455 | 329 | 3,920 | 25 | 1,064,880 |
| Stored seeds | 3,049 | 168 | 4,120 | 57 | 1,287,600 |

These are local VM minima. The [full layout table](scorecard.md#account-bytes--rent-exempt-lamports) includes the other four layouts. None changed. The default retains its full header and stored bump. Storing additional seeds changes the on-account contract.

## Verification

The final [workspace run](select/workspace.json) passed 3,550 tests across 308 suites, with 0 failures, 141 ignored and 153 successful trybuild output lines. The [proof and fuzz runs](select/safety.json) passed 82 runtime and SPL Kani harnesses, 75 Miri tests and 89,848,191 bounded fuzz executions across five targets. The suffix proof is separate. [Final release hashes](select/working-tree.json) matched all four measured images. The [upgrade replay](select/marinade.json) matched the previous 10 transactions and four events. The vault and treasury kept the same hashes through the final optimization.

Across both retained changes, six of 87 programs shrank by 200 B combined. The other 81 retained their hashes. The default counter changed code in the last trial but stayed at 3,920 B. Compare the [starting inventory](../framework-creation-2026-12-12/init/program-sizes.json), [frame inventory](view/program-sizes.json) and [final inventory](select/program-sizes.json).

### Earlier frame verification

- The [compiled counter test](../../bench/framework-comparison/verifier/tests/counter_frame.rs) compared [29 cases following the frame change](view/counter-checks.json) and [29 following the owner change](select/counter-checks.json), in three modes each. It checked exact results and full account state against the previous release. An initial expectation that every header byte must reject was wrong. Both programs allow changes to the flags at offsets 2 and 3, and both read legacy epoch zero as epoch one. The test requires this behavior, rejects a different epoch and checks the discriminator, version, all eight fingerprint bytes, owner, signer, writability, stored bump and overflow.
- All 32 payer and target permission combinations with and without existing data matched on the [compiler output](view/vault-init.json) and [both deployment modes](view/vault-deployments.json). Vault refusals saved 4 CU. No failure in either differential suite cost more. [Compiled checks](view/suites.json) · [Padding](view/padding.json) · [Unknown counter selectors](view/counter-refusals.json)
- [Workspace](view/workspace.json) recorded 3,549 passes, zero failures and 141 ignored across 308 suites, with 153 successful trybuild output lines. The compiled integration tests above run separately with supplied images. [Safety receipts](view/safety.json) cover 82 runtime and SPL Kani harnesses, 75 Miri passes and five bounded fuzz runs with 91,692,371 executions. The new [entrypoint tests](../../crates/hopper-runtime/tests/creation_frame.rs) ran under Miri for both the table and the walk. The native proof records are linked from the earlier run. The native implementation did not change during this study.
- The [loopback replay](view/marinade.json) repeated the [Marinade upgrade](../framework-cycle-2026-12-12/marinade/README.md) with an immutable external caller. The subscriber was connected before the first call and received four events. All ten transactions matched the previous record on instruction bytes, event bytes, errors and CU.
- The [independent trial](../../bench/anchor-idl/observer/README.md) awaits participants. There are no participant outcomes or friction rankings. Version 0.6.0 remains unpublished.

## Reproduction

The [run record](select/results.json) pins Hopper base `d1427ee7455790174ae8b06ed40d995e9fe59614` with local edits, the lock hash, Pina fixtures `7e49c7dde4b2b0d937c02507296e8bee00a1e954`, cargo-build-sbf 4.4.0, platform-tools v1.57 and Rust 1.96.0. [Source hashes](view/source.json) identify the measurement tree. The [test additions](view/tests.patch) and [final working-tree release hashes](view/working-tree.json) account for the final test changes. All four rebuilt release images matched. The [layout change](select.patch) applies on top of that tested tree. Its [source hashes](select/source.json) identify the final build. The [peer survey](../framework-baseline-2026-12-12/README.md) pins the additional branches and r2 images reused here. The grid uses sBPF v3, fat LTO, one codegen unit, optimization level 3 and overflow checks off. Additional rows label v0 explicitly. The separate inventory uses the normal locked v3 profile. The Hopper verifier uses Mollusk 0.15.1 and the peer observer uses 0.14.0.

Use the [previous reproduction steps](../framework-creation-2026-12-12/README.md) with the trial patch applied to the immediate control and fresh output paths. Use this study's inventory script. The comparison records regressions so that the independent check can reject them.

```sh
A=audit/framework-bump-2026-12-12
T=audit/framework-creation-2026-12-12
python scripts/bench-framework-comparison.py --peer-checkout "$PINA" --out "$RUN" --allow-regression
python "$A/inventory.py" . "$INVENTORY"
python "$A/inventory.py" . --release "$FINAL"
python "$T/trace.py" --observer "$TRACE_OBSERVER" --release "$RUN" --r2 "$R2" --out "$TRACE"
python "$T/footprint.py" --release "$RUN" --r2 "$R2" --traces "$TRACE" --out "$TRACE/footprint.json"
HOPPER_COUNTER_CONTROL_SBF="$CONTROL/grid/counter/hopper/counter_hopper.so" \
HOPPER_COUNTER_FIXTURE_SBF="$RUN/grid/counter/hopper/counter_hopper.so" \
cargo test --locked --offline -p hopper-framework-verifier --test counter_frame -- --ignored --nocapture
cargo test --locked --offline --workspace --all-targets -j 3
python "$A/check.py"
python "$A/scorecard.py"
```

For each suffix proof use the [isolated manifest](../framework-creation-2026-12-12/Cargo.toml.example) and [lock](../framework-creation-2026-12-12/proof.lock) from the creation study, with the candidate tree under `../checkout`. Copy the corresponding `suffix-proof.rs` to `proof.rs` and run `cargo kani --harness suffix_has_the_same_bytes --output-format terse`.

The last two commands verify the archived receipts and regenerate both scorecards. They need only Python 3.10 or later with assertions enabled.
