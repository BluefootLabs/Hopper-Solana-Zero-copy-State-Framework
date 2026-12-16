# Counter size and account identity · December 15, 2026

[All peers, instructions and rents](scorecard.md) · [Builds](builds.json) · [VM results](flows.json) · [Variants](results.json) · [Verification](verification.json)

The default counter ties Pinocchio r2 at **3,200 ELF bytes**. Its update
takes 325 CU against 1,703. The fastest peer update in this grid belongs
to Quasar master at 330 CU. Against the [previous run](../seeded-tag-2026-12-15/README.md),
all 17 Hopper instruction costs and all five account sizes held steady.

| Program | Previous ELF | Retained ELF | Smallest peer ELF | Retained CU in call order |
|---|---:|---:|---:|---|
| Checked hello | 736 | 736 | 592 | 112 |
| Default counter | 3,208 | 3,200 | 3,200 | 1,447 / 325 |
| Vault | 6,088 | 6,080 | 5,992 | 1,355 / 1,233 / 85 / 118 |
| Treasury | 17,848 | 17,840 | 20,008 | 1,389 / 73 / 62 / 1,215 / 1,453 / 122 / 1,531 / 167 / 213 / 185 |

Hello's 592-byte peer only logs. With the same selector, signer and
account count checks, Pinocchio r2 used 1,008 bytes and 120 CU.
The stored-authority counter with any valid nonzero bump and live rent
used 3,008 ELF bytes, 1,457 CU to initialize and 165 CU to update. It
stores 50 bytes and requires 458,350 lamports.

## Which bytes distinguish two layouts?

| Account | Hopper data bytes | Minimum lamports | Smallest peer bytes | Peer lamports |
|---|---:|---:|---:|---:|
| Counter | 18 | 375,950 | 10 | 355,350 |
| Vault | 58 | 478,950 | 50 | 458,350 |
| Treasury | 93 | 569,075 | 85 | 548,475 |
| Member | 92 | 566,500 | 84 | 545,900 |
| Proposal | 156 | 731,300 | 148 | 710,700 |

The [same-address test](../../bench/framework-comparison/verifier/tests/layout_identity.rs)
initializes two counters in separate Mollusk instances under the same
program ID, signer, seeds and bump. The [alternate declaration](alternate.patch)
renames the field from `count` to `ticks` and updates its use. Its
layout fingerprint is `d52fe021522287f0`. The default is
`619ff83c01c982ab`. Both accounts have tag `0x49`, length 18 and bump
250. Removing bytes 1 through 8 makes the complete account records equal.
A lookup by owner, address, length and tag would give the same answer
for both. A current program's schema alone cannot tell which wrote the data.

The [24 calls](same-pda.json) include six values per layout in both
directions. All 12 cross-layout calls returned `InvalidAccountData` and
left both accounts unchanged, even at `u64::MAX`. Each matching layout
incremented valid values and reported `ArithmeticOverflow` at the limit.
These are local compiled-image replays. They do not perform a live upgrade.

One proposed encoding XORs the count with the fingerprint. For these
actual IDs, a count of zero in the alternate layout and
6,558,907,174,537,965,748 in the default layout give the same eight
bytes. Both are legal counts. More generally, an invertible encoding of
all 64 count bits into 64 bits already uses every pattern for a fixed
layout. It leaves no patterns to reject another layout at the same fixed
metadata. This argument applies to that overlay and those fixed inputs.
It does not rule out other account models.

## Three shorter headers

The alternative to relying on the address was to hash discriminator,
version and epoch with the layout identity. Two accepted encodings
represent the current epoch and the legacy zero alias. The patches below
are isolated experiments for the unseeded path. They also adapt the
observer's tag and body offsets. Peer sources were unchanged.

| Experiment | Account bytes / lamports | ELF | Create CU | Update CU | Wrong version CU | Bad final ID byte CU | Legacy update CU |
|---|---:|---:|---:|---:|---:|---:|---:|
| [Retained](replays.json) | 18 / 375,950 | 3,200 | 1,447 | 325 | 38 | 41 | 325 |
| [Two digests](two-digests/variant.patch) · [results](two-digests/results.json) · [replay](two-digests/replays.json) | 17 / 373,375 | 3,224 | 1,446 | 325 | 43 | 43 | 327 |
| [Constant reserved-byte checks](static-pair/variant.patch) · [results](static-pair/results.json) · [replay](static-pair/replays.json) | 17 / 373,375 | 3,208 | 1,446 | 321 | 41 | 41 | 323 |
| [Shared first word](split-pair/variant.patch) · [results](split-pair/results.json) · [replay](split-pair/replays.json) | 17 / 373,375 | 3,232 | 1,446 | 325 | 38 | 43 | 327 |

The control for these experiments had the same times as the retained
row and a 3,208-byte ELF. Each variant increased at least one refusal
cost on both the pointer table and account walk. The constant check saved
four CU on updates, but three invalid control cases rose from 38 to 41.
The split comparison made four fingerprint refusals and the legacy
update dearer. Each experiment also changes the wire contract. Accepting
two tokens does not preserve a separate 64-bit ID and control byte.
No alternate decoder, field offset, alias or seed recipe shipped.

During each diagnostic replay both VM instances used that variant's wire
format. The recorded `priorCu` is joined by case name to the previous
nine-byte-header receipts. The false-tag, version and epoch probes use
digests for the invalid metadata. An across-format comparison checks
the return values and CU. Raw account equality applies within a format.

## Returning errors from one shared subtraction

The [runtime](../../crates/hopper-runtime/src/lib.rs) returns a nonzero
custom code unchanged and maps custom zero to 2³². Negating the custom
code in 32 bits gives its distance below 2³². For a built-in code the
distance wraps in 64 bits. Subtracting either distance from 2³² returns
the loader code. The compiler emits the same final subtraction for both.
No error discriminant, handler, account check or instruction format changed.

| Trial | Counter / vault / treasury ELF | Decision |
|---|---|---|
| [General conversion](shared-code/variant.patch) · [measurements](shared-code/flows.json) | 3,224 / 6,104 / 17,864 | Rejected. Each grew by 16 bytes. |
| [Cold custom negation](cold-neg/variant.patch) · [measurements](cold-neg/flows.json) | 3,216 / 6,096 / 17,856 | Rejected. Each grew by eight bytes. |
| [Shared subtraction](page-offset/variant.patch) · [measurements](page-offset/flows.json) | 3,200 / 6,080 / 17,840 | Kept. The [strict repeat](builds.json) reproduced all 28 program hashes and ten local measurements. |

The previous [shared-base trial](../tag9-2026-12-15/shared-base/gates.json)
cost more under sealed write gates. This time both refusals stayed at
529 and 318 CU. All 37 [gate calls](gates.json) matched. The entry gate
shrank from 12,464 to 12,456 bytes. The other gate kept its 36,168 bytes.
The [counter replays](replays.json) cover 60 cases per loader. The
[other replays](other-calls.json) cover 32 vault permission cases and
32 stored-authority cases. All 184 kept their prior results and costs.

The compiled suites now flip every fingerprint bit separately for the
hashed and seeded counters, vault, treasury, member and proposal. The
treasury suite also transplants each type's fingerprint into each of the
other two headers. Each of these six substitutions failed before any
transfer or state change.

## Reproduction

The [retained diff](retained.patch) starts from the previous working
tree at base commit `cac37fd5be4912f64d697c6f44364d57da0ff5e9`.
[File hashes](verification.json) identify the tested edits. The release
profile uses sBPF v3, fat LTO, one codegen unit, opt-level 3 and overflow
checks off. Rust 1.99.1 ran the host tools. cargo-build-sbf 4.6.0 used
platform-tools v1.57. Mollusk 0.18.1 executed the programs on Agave 4.5.0.
Rent uses 2,575 lamports per byte including 128 bytes of overhead.

Every trial rebuilt the 28-workload grid and ten local variants.
The scorecard reuses [19 optional builds](extensions.json), including
Pinocchio r2, from the [same-toolchain comparison](../binary-size-2026-12-15/README.md).
[Peer revisions](../agave-4.5-2026-12-14/refs.json) and [lock hashes](builds.json)
pin the fixtures. The driver now checks future runs against this capture.

```sh
git clone https://github.com/pina-rs/pina.git target/pina
git -C target/pina checkout --detach 565bfc4e43bc8714601a31ea748a5f4c18e58ca9
python scripts/bench-framework-comparison.py --peer-checkout target/pina --out target/comparison
python audit/layout-identity-2026-12-15/check.py
python scripts/test-framework-comparison.py
python scripts/bench-framework-comparison.py --check-docs
```

Build the alternate in a separate copy of the preceding nine-byte
control with only `alternate.patch` applied. Keep the two outputs in
separate directories. The comparison driver supplies the pinned profile.

```sh
git apply audit/layout-identity-2026-12-15/alternate.patch
python -c "from pathlib import Path as P; import runpy; out=P('target/alternate').resolve(); out.mkdir(parents=True,exist_ok=True); runpy.run_path('scripts/bench-framework-comparison.py')['build_fixture'](P('bench/framework-comparison/programs/counter/hopper/Cargo.toml'),out)"
```

In the final checkout, point `HOPPER_LAYOUT_OLD_SBF` at that
`target/alternate/counter_hopper.so` and `HOPPER_LAYOUT_NEW_SBF` at
`target/comparison/grid/counter/hopper/counter_hopper.so`. Run
`cargo test --locked -p hopper-framework-verifier --test layout_identity -- --ignored --nocapture`.

The [test record](verification.json) includes 3,608 passing workspace
tests including trybuild, 147 ignored, and 16 passing documentation
tests, 304 ignored. Clippy passed with warnings denied. Miri passed 85
tests across borrowing, write policy, native account paths, seven fixed-header tests
and both error encoding tests. Kani verified 16 runtime, 74 SPL and 18 selected native
harnesses, including every custom error code. The full native proof suite
was outside this run. Five fuzz targets completed 55,438,769 executions.

The unsafe contract scan covered 402 Rust files in 29 public packages.
The checked map still contains 1,095 sites. No unsafe site hash changed.
