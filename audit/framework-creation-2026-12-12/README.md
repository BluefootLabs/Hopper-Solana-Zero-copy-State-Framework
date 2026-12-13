# Account creation on December 12, 2026

[Compiler scorecard](scorecard.md) · [Packed and folded scorecard](folded.md) · [Previous control](../framework-baseline-2026-12-12/paired-guard/README.md) · [Peer pins](../framework-baseline-2026-12-12/refs.json)

## Why this change

The Pinocchio r2 rerun exposed gaps of 2 CU for counter creation and 3 CU for vault creation. We compared three approaches. Changing the system CPI would require another review of prefunded-account behavior. Combining the permission test with the data-length test could change which error wins. Selecting the writable check at macro expansion keeps the validation order and lets the compiler load the single byte it needs. No fixture, instruction, account layout or runtime API changed.

The [original traces](control-traces.json) show the creation target's permission word being copied and masked before testing the length. The account may still need its signer byte on the PDA path. The [new traces](init-traces.json) show separate byte loads with two fewer executed instructions on each of the three initializers. The harness verifies the full instruction flow before extracting the first instruction. The total CU include the CPI and syscall costs.

Individual flag tests and combined permission masks have prior art. See [Anchor's generated mutable check](https://github.com/otter-sec/anchor/blob/bcc23b3d53cddae86db1a5aebe1d4ff758199cfc/lang/syn/src/codegen/accounts/constraints.rs#L330), [Quasar's account planning](https://github.com/blueshift-gg/quasar/blob/b0de7db4cd271654a2dcf78807dd865e98e0b339/derive/src/accounts/plan.rs#L75), [Pina's entry checks](https://github.com/pina-rs/pina/blob/7e49c7dde4b2b0d937c02507296e8bee00a1e954/crates/pina/src/entry.rs#L644) and [Typhoon's mutable account](https://github.com/aursen-labs/typhoon/blob/9491aa7ae1b0bc67806769649f190616c6b561ea/crates/accounts/src/accounts/mutable.rs#L53). The measured gain here comes from how Hopper selects a check for a particular account role.

## Rejected runtime change

- Tried a [runtime fast path](byte/change.patch) for every writable-only request on little-endian targets.
- [Five operations saved 2 CU each](byte/deltas.json). The [87-program inventory](byte/program-sizes.json) caught growth of 24 bytes in `hopper-once`, 8 in `hopper-one-of-fixture` and 120 in `hopper-ticket-ranges`.
- Reverted the broad change in its isolated checkout. Limited the next trial to plain initialization targets.

[Rebuilt compiler variants](byte/results.json) · [Build hashes](byte/builds.json) · [Full flows](byte/flows.json) · [Compiled tests](byte/suites.json) · [Source pins](byte/source.json)

## Retained macro change

- Generate [one writable check](init/change.patch) only for an `init` target that needs write permission and no signer requirement. The existing specialized wrappers still take precedence.
- The [full grid](init/flows.json) shows five faster instructions and twelve ties. The [inventory](init/program-sizes.json) shows seven smaller programs, saving 144 bytes in total. The other 80 have the same SHA-256. The four comparison programs overlap the inventory.
- Vault creation still needs one fewer CU to tie the fastest compiler output. Investigate the generic CPI argument construction while retaining the payer, borrow and prefunding paths.

| Measured instruction | Previous CU | Current CU | Previous program B | Current program B |
| --- | ---: | ---: | ---: | ---: |
| Checked hello | 112 | 112 | 736 | 736 |
| Counter initialize | 1,461 | 1,459 | 3,960 | 3,944 |
| Vault initialize | 1,367 | 1,365 | 7,008 | 6,992 |
| Treasury initialize | 1,399 | 1,397 | 20,880 | 20,832 |
| Treasury add member | 1,469 | 1,467 | same treasury | same treasury |
| Treasury create proposal | 1,564 | 1,562 | same treasury | same treasury |

[All differences](init/deltas.json) · [Build hashes](init/builds.json) · [Compiler variants](init/results.json) · [Both deployment modes](init/deployments.json) · [Alternate contracts](init/variants.json)

## Account costs

The default counter still uses 25 bytes and 1,064,880 rent-exempt lamports in the comparison VM. Its update costs 334 CU. The stored-seed option takes 169 CU, 57 bytes and 1,287,600 lamports. All five default layouts and their minimum balances matched the control. The [per-peer table](scorecard.md#account-bytes--rent-exempt-lamports) also lists the vault, treasury, member and proposal. These balances use the local VM's rent schedule.

## Score and safety

The compiler output leads or ties on 12 of 17 instructions, up from 11. Return folding with compact headers gives 14 of 17, up from 13. Both modes ran on 47 images with 190 successful calls per mode. Each of 24 release peer rows reproduced its previous hash, sizes, layouts and CU. All 14 extra compiler measurements and the eight packed and folded alternatives passed the same comparison. The branch, release-tag and Pinocchio r2 extensions reuse the [same pinned builds](../framework-baseline-2026-12-12/README.md). The [scorecard generator](scorecard.py) verifies the input hashes against their measured rows.

| Compiler output | Hopper bytes | Pinocchio r2 bytes | Excess bytes |
| --- | ---: | ---: | ---: |
| Checked macro hello vs log only | 736 | 592 | 144 |
| Counter | 3,944 | 3,200 | 744 |
| Vault | 6,992 | 5,992 | 1,000 |
| Treasury | 20,832 | 20,008 | 824 |

With selector, signer and account-count checks on both sides, Hopper's hello used 112 CU and 736 bytes versus Pinocchio r2's 120 CU and 1,008 bytes. The [log-only programs](scorecard.md#alternate-contracts-and-layouts) produced identical 592-byte executables and used 105 CU. We kept the published log-only entry in the main score. The other compiler gaps are vault initialization, counter increment, guardian pause and treasury deposit. No release was made. The [independent trial](../../bench/anchor-idl/observer/README.md) awaits participants.

- The generated code test checks writable permission, empty data and then the signer path in order. The payer's paired check, specialized state and choice wrappers, owner, header, fingerprint, borrow tracking and write policies are unchanged. A missing writable bit still produces `Immutable`. The [compiled vault test](../../bench/framework-comparison/verifier/tests/vault_init_permissions.rs) compares full results for both binaries and requires complete rollback on failure.
- [All 32 combinations](init/vault-init.json) of the two signer bits, two writable bits and existing data gave 16 missing-signature errors, 12 immutable errors, two already-initialized errors and two successes. [Compact and folded copies](init/vault-deployments.json) also matched all 32. Each mode had eight cheaper calls and 24 ties.
- The [final workspace run](init/workspace.json) passed 3,545 tests in 306 suites with 140 ignored and 152 successful trybuild lines. The new vault comparison is one of the ignored tests. We ran it explicitly on all three pairs of compiled images. The other [14 compiled tests](init/suites.json), [11 padded counter calls](init/padding.json) and [three malformed inputs](init/counter-refusals.json) passed. The latter two scripts compare against the earlier December 12 control.
- The [safety record](init/safety.json) covers 565 diagnostic tests, eight runtime and 74 SPL Kani harnesses, 70 Miri tests plus the alias regression and 89,475,434 executions in five time-bounded fuzz runs. The native parser was unchanged. Its [scanner proof](../framework-baseline-2026-12-12/scanner.json) and [earlier harnesses](../framework-cycle-2026-12-12/verification.json) are carried forward.
- Kani 0.67.0 verified the [old and new writable-only paths](init-proof.rs) on all four header bytes, including noncanonical values. The [broad candidate](writable-proof.rs) passed its fixed-requirement proof. The [general probe](permission-proof.rs) and [aligned retry](aligned-proof.rs) were inconclusive because Kani reported unsupported sub-array binding. A [split proof](separate-proof.rs) passed with two symbolic requirements. It checks the paired path at the native boundary. The [runtime test](permissions.rs) covers the conversion and all four requirement pairs for all 65,536 signer/writable byte pairs on each build.
- The [private Marinade replay](init/marinade.json) reproduced the [original upgrade](../framework-cycle-2026-12-12/marinade/README.md). The program and immutable CPI caller hashes, ten transaction outcomes and CU matched. Both event subscriptions stayed connected for all four successful callbacks. This ran on a loopback validator.

## Where the binary bytes went

The [byte accounting](init/footprint.json) separates the read-only load segment, the executable segment and the rest of each ELF. The [analyzer](footprint.py) matches every traced instruction against its binary at the recorded program counter. It counts each executed slot once across the whole workload, including the second slot of each 64-bit immediate. The treasury trace includes two pause settings and two member additions. Code outside these successful calls includes valid alternate and refusal paths. It cannot be treated as dead code.

| Image | Observed code B | Code outside flow B | Read-only B | Other ELF B | Total B |
| --- | ---: | ---: | ---: | ---: | ---: |
| Hopper counter | 2,032 | 1,232 | 160 | 520 | 3,944 |
| Pinocchio r2 counter | 1,960 | 440 | 280 | 520 | 3,200 |
| Hopper vault | 3,984 | 2,400 | 88 | 520 | 6,992 |
| Pinocchio r2 vault | 3,600 | 1,544 | 328 | 520 | 5,992 |
| Hopper treasury | 13,152 | 7,040 | 120 | 520 | 20,832 |
| Pinocchio r2 treasury | 16,272 | 2,248 | 968 | 520 | 20,008 |

Hopper's treasury has 4,792 more executable bytes outside the successful flow. Of those 7,040 Hopper bytes, moves and unconditional branches (`0xb7`, `0xbf`, `0x05`) occupy 3,840 bytes, compared with 880 on Pinocchio r2. These counts give us a place to start looking for repeated argument preparation. They do not predict savings. The next size experiment should trace the refusal cases and identify blocks with equal inputs, error codes and destinations before trying to share their code. Broad changes to [error conversion](../framework-baseline-2026-12-12/README.md#first-cycle) already regressed a different counter.

## Reproduction

The control was the [paired guard checkout](../framework-baseline-2026-12-12/paired-guard/source.json) with local edits on `d1427ee7455790174ae8b06ed40d995e9fe59614`. Use the [prior cumulative diff](../framework-baseline-2026-12-12/paired-guard/lowering.patch) and verify the hashes before applying one trial patch per copy. The [broad copy](byte/source.json) also has a different line wrap in a macro test assertion. Each trial ran in an isolated copy. After the [retained build](init/source.json), a [comment change](init/comment.patch) clarified the validation order. The [working-tree rebuild](init/working-tree.json) reproduced all four release hashes. Times in the raw results use UTC. The study date uses America/Chicago.

Use the [pinned build and comparison instructions](../framework-baseline-2026-12-12/README.md#reproduction) with Pina at `7e49c7dde4b2b0d937c02507296e8bee00a1e954`, cargo-build-sbf 4.4.0, platform tools v1.57, Rust 1.96.0 and the recorded locks. The peer grid uses sBPF v3, fat LTO, one codegen unit, opt-level 3 and overflow checks off. The extra comparison also has explicitly labeled v0 rows. The Hopper verifier uses Mollusk 0.15.1. The peer observer and [trace build](../framework-cycle-2026-12-12/trace-observer.py) use 0.14.0. For the 87-program inventory use the ordinary locked v3 builds without the extra release profile environment. The example inventory and the comparison grid can produce different binaries.

Run the following from the repository root. Use unique output directories for each trial. The comparison's reporting override lets us capture rejected runs. The [receipt check](check.py) compares both against the immediate control, checks the three expected rejections and rejects any increase for the retained trial. Use Python 3.10 or later with assertions enabled.

```sh
A=audit/framework-creation-2026-12-12
python scripts/bench-framework-comparison.py --peer-checkout "$PINA" --out "$RUN" --allow-regression
python "$A/inventory.py" . "$INVENTORY"
python "$A/trace.py" --observer "$TRACE_OBSERVER" --release "$RUN" --r2 "$R2" --out "$TRACE"
python "$A/footprint.py" --release "$RUN" --r2 "$R2" --traces "$TRACE" --out "$TRACE/footprint.json"
HOPPER_VAULT_CONTROL_SBF="$CONTROL/grid/vault/hopper/vault_hopper.so" \
HOPPER_VAULT_FIXTURE_SBF="$RUN/grid/vault/hopper/vault_hopper.so" \
cargo test --locked --offline -p hopper-framework-verifier --test vault_init_permissions -- --ignored --nocapture
python "$A/check.py"
python "$A/scorecard.py"
```

For the permission probes, create an isolated crate beside a directory named `checkout` containing the tree under test. Copy [the manifest](Cargo.toml.example) to `Cargo.toml` and [the lock](proof.lock) to `Cargo.lock`. Copy each chosen harness to `proof.rs` and run `cargo kani --harness permission_lowering_matches_individual_requirements --output-format terse`. For `permissions.rs`, use `cargo test --locked --offline --lib` instead.
