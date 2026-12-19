# Checking deployed layouts at compile time, December 16, 2026

[Compiler and account scorecard](../header-review-2026-12-16/scorecard.md) · [Packed scorecard](../header-review-2026-12-16/packed.md) · [Build and test pins](verification.json) · [Replay](replay.json) · [Reproduce](replay.py)

Two versions of a vault accepted each other's accounts. The only field
change was a rename from `deposits` to `rewards`. Both versions wrote the
same data and both required the same authority. The full layout ID
changed while the final byte and the address stayed the same.

| Unlocked control | Layout ID | Last byte | Account bytes | Rent in lamports | ELF bytes | Deposit CU |
|---|---|---|---:|---:|---:|---:|
| Vault with deposits | `40bddebdd2342f6e` | `0x80` | 49 | 455,775 | 5,928 | 1,230 |
| Vault with rewards | `c09e550c732ae0f0` | `0x80` | 49 | 455,775 | 5,928 | 1,230 |

The two sBPF v3 images differ only at offsets 240 through 247. The
account never stores those eight bytes. The verifier initialized both
versions under the same program ID, compared the complete accounts and
carried the resulting accounts through three deposits in the order
original, renamed, original. The balance rose from zero to 1,500,000
lamports and the second word went from zero to three. The test uses
two Mollusk instances. It does not perform a loader upgrade.

## What changed

A stored fingerprint takes space in every account. An on-chain registry
would require another account and another read. The selected check uses
the complete manifest saved with the deployment. Adding
`layout_lock = "deploy/live.json"` to `#[program(...)]` compares its
rows with the layouts the new build actually reaches through typed
contexts. The comparison runs during compilation, including the sBPF
build. The saved file is a Cargo input.

| Experiment | sBPF build |
|---|---|
| Original counter, vault and treasury with saved manifests | Accepted, identical to the unlocked compiler ELFs |
| Same-tag vault rename | Refused, full ID changed |
| Counter binding word changed from `counter` to `tally` | Refused, first PDA seed changed |
| Only the short proposal in the saved file | Refused, missing wide row |
| Only the wide proposal in the saved file | Refused, missing short row |
| Change just the vault manifest, then restore it | Refused, then accepted with the original ELF hash |

A seed pair has two manifest IDs. The exported wide type now exposes
the same checked fields as the short one. For address-bound types, the
compiler compares the whole first seed, including its word. A separate
test derives the same PDA from two seed lists by joining the first two
seeds. When two address-bound types have the same length and one first
seed is a prefix of the other, the compiler can no longer establish
separation and refuses the combination. The test includes a second
binding of a type that appeared earlier with a distinct prefix.

The lock trusts the saved file. It cannot recover a completely omitted
layout or force an upgrade authority to keep the attribute. It checks
the ID, discriminator, version, size, header form, final tag and first
bound seed. It does not verify later seeds, manual loads, handler
semantics or provenance of account data. Run
[`hopper schema validate candidate.json --against live.json`](../../docs/CLI_REFERENCE.md#checking-live-layouts)
for the field and program comparisons. A tagged account still checks
six ID bits on chain. Use `tag9` if account data must carry all 64 bits.

## Export and measurement

Miri reported an unreachable 117-byte allocation while the manifest
printer expanded a constant PDA seed. The host visitor now retains
resolved recipes in a per-program `OnceLock`. Repeated visits borrow
the same bytes. All three full program exports matched their controls
field for field. The manifest tests passed with leak detection enabled.

Both comparisons used the workspace changes over
`039d5e5ec0c332e415447e05a3d932db524f7f11`, first with the compiler
check and then with the host exporter fix. Both matched the
[baseline data](../header-forms-2026-12-16/results.json) for all 28
grid programs and ten local results. Each comparison used the pinned
Pina checkout, cargo-build-sbf 4.6.0, platform-tools v1.57, sBPF v3,
fat LTO, Mollusk 0.18.1 and Agave 4.5.0. All figures are from local runs.
The scorecards also include 21 earlier peer measurements. Those images
were not rebuilt in this cycle.

| Program | ELF bytes with and without the lock | Instruction CU in fixture order | Account bytes / rent in lamports |
|---|---:|---|---|
| Counter | 3,128 | 1,444 / 320 | 9 / 352,775 |
| Vault | 5,928 | 1,352 / 1,230 / 81 / 104 | 49 / 455,775 |
| Treasury | 17,416 | 1,385 / 69 / 58 / 1,214 / 1,446 / 113 / 1,542 / 167 / 230 / 167 | Treasury 84 / 545,900, member 82 / 540,750, short proposal 137 / 682,375 |

The score remains **16/17 CU, 3/4 ELF and 5/5 account sizes** against
the smallest measured peer on each row. The counter uses a new PDA
prefix. The short proposal is the measured path. Its wider encoding
takes 147 bytes. Checked hello uses 112 CU and 736 bytes. The log-only
r2 control uses 105 CU and 592 bytes. The checked r2 control uses 120
CU and 1,008 bytes.

## Verification

The locked workspace passed 3,668 tests including trybuild and 17
doctests. The workspace and the headerless verifier passed Clippy with
warnings denied. The unsafe map accounted for 1,096 sites and the
contract check covered 406 Rust files in 29 public packages.

The [compiled test selection](../header-review-2026-12-16/README.md#reproduce)
passed again with the new outputs. Including the same-tag replay gives
35 tests. Two additional tests checked the canonical bump variant and
[29 withdrawal and close cases](vault-exits.json) against the previous
vault. All 29 matched on state, results and CU. The canonical variant
refused a lower valid bump. Three comparisons requiring different
historical transfer and member fixtures were excluded. The 15 legacy
counter tests passed on the [nine-byte-header images](../account-tail-2026-12-15/results.json).

Miri passed 155 selected tests with the default borrow model and 76
with Tree Borrows. Five fuzz targets completed 58,790,477 executions
with a 12-second time limit per target. Kani passed 18 runtime,
2 systems and 74 SPL proofs. Two account-pair proofs and three rent
proofs passed in an isolated copy with unrelated native proof entry
points excluded. The [full native suite](../header-review-2026-12-16/README.md#verification-limits)
remains open after the earlier WSL linker memory failure.

## Reproduce

Use an unused output directory outside the repository. The replay
copies the workspace sources, exports the three manifests, builds both
vault controls, checks the expected compiler failures and replays the
deposits. The last command compares the full grid and the local rows
against the retained results.

```sh
cargo test --locked -p hopper-lang --features proc-macros --test layout_lock
cargo test --locked -p hopper-derive --lib -- program::layout_lock
cargo test --locked -p hopper-runtime --lib -- told_apart
python audit/layout-lock-2026-12-16/replay.py --out "$REPLAY"
python scripts/bench-framework-comparison.py --peer-checkout "$PINA" --out "$OUT"
python audit/header-review-2026-12-16/check.py --run "$OUT"
```
