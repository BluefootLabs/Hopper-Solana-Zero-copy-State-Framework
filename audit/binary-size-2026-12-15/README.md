# Binary sizes and Pinocchio r2 · December 15, 2026

[Full scorecard](scorecard.md) · [Size history](sizes.md) · [Builds](builds.json) · [Flows](flows.json) · [Local variants](results.json) · [Extra peers](extensions.json) · [Checks](verification.json)

The default counter, vault and treasury lost **88, 176 and 152 bytes**.
The 17 instruction costs and all five account layouts match the
[fixed-header build](../fixed-header-2026-12-15/README.md). Hopper leads
or ties on **16/17 instructions, 1/4 binaries and 0/5 account sizes**
across the complete peer set. All four Hopper binaries are smaller than
on December 11. The earlier four wins used the five default peer builds.
The [December 12 survey](../framework-baseline-2026-12-12/README.md)
included the optional r2 entrypoint. [Changing only the peer set](sizes.md)
reproduces the difference in the ranking.

| Program | Previous bytes | Current bytes | Pinocchio default | Pinocchio r2 | Hopper minus r2 |
|---|---:|---:|---:|---:|---:|
| Hello | 736 | 736 | 2,520 | 592 | +144 |
| Counter | 3,344 | 3,256 | 5,336 | 3,200 | +56 |
| Vault | 6,312 | 6,136 | 8,096 | 5,992 | +144 |
| Treasury | 18,256 | 18,104 | 21,632 | 20,008 | −1,904 |

The hello row compares the checked Hopper macro with log-only Pinocchio.
With the same selector, count and signer checks, Hopper took 112 CU and
736 bytes, Pinocchio r2 took 120 CU and 1,008 bytes. Both log-only
versions took 105 CU and 592 bytes.

| Counter | Program bytes | Create CU | Update CU | Account bytes | Minimum lamports |
|---|---:|---:|---:|---:|---:|
| Hopper default | 3,256 | 1,447 | 328 | 20 | 381,100 |
| Hopper stored authority, any bump | 3,048 | 1,457 | 166 | 51 | 460,925 |
| Hopper stored authority, any bump, quoted rent | 2,800 | 1,335 | 166 | 51 | 460,925 |
| Pinocchio r2 | 3,200 | 1,459 | 1,703 | 10 | 355,350 |

The smaller stored-authority programs cost an additional 31 account bytes
and 79,825 lamports over Hopper's default. A rent quote takes eight more
instruction bytes. Neither variant replaces the default in the ranking.
The [complete table](scorecard.md) gives the five layouts and rent for
every peer that implements the workload.

## What changed

The [Pinocchio 0.12.0 entrypoint](https://docs.rs/crate/pinocchio/0.12.0/source/src/entrypoint/mod.rs)
passes the loader's instruction pointer into its common input processor.
[The r2 adapter](../framework-baseline-2026-12-12/pinocchio-r2.py) selects
that entrypoint. Hopper already uses the pointer in its generated dispatch.
The Pinocchio counter uses ordinary account creation. Hopper retains
prefunding, the state fingerprint and its write policy. This comparison
does not assign the entire size difference to any single check.

**Dispatch.** We tried sharing all adjacent limits, sharing only when
the other instruction is present, and requiring two limits that can
both have a short list. The [entrypoint](../../crates/hopper-runtime/src/lib.rs)
still checks each original range first. After that check fails the count
cannot equal its upper bound. For example, a rejected count for a
three-account instruction exceeds three exactly when it exceeds two.
This lets counts two and three share the last comparison. Zero cannot
have a short list. Including it grew the independent entry program by
16 bytes. The final split is a compile-time constant.

**Transfers.** The [sBPF gate](../../crates/hopper-runtime/src/write_policy.rs)
reads the checker once while borrowing the same immutable policy store.
It checks debit first, then credit if debit succeeded. No instruction
can move funds between those checks. Nested policies and out-of-order
removal are covered in the runtime test. The host store keeps its original
dispatch. The [independent program](gates.json) fell from 36,288 to
36,168 bytes. Eleven of 37 executions cost less, including transfer case
26 at 5,329 CU versus 5,338. The set includes the repeated case zero.
The other entry program reproduced its original 12,472-byte hash.

**Creation.** We tried replacing the arithmetic, inlining it everywhere
and choosing the call boundary alongside the existing CPI encoder.
[Derived PDA creation](../../crates/hopper-macros/src/lib.rs) with a dedicated
encoder now uses [a local shortfall calculation](../../crates/hopper-runtime/src/rent.rs).
The compiler fence on the fully funded branch keeps the comparison
separate from the subtraction on sBPF. Public manual initialization,
transaction signers and shared creation code keep the old calculation.
The rent source and System instruction are unchanged. Kani checks the
two calculations for arbitrary target and balance and proves that the
payer funds exactly the shortfall.

## Measurements by trial

Each linked folder contains all 28 builds, the flow measurements, local
variants and a patch against the fixed-header source. For a separate
checkout of this tree, reverse [the retained patch](runtime.patch) first,
then apply one trial patch. Diagnostic builds used `--allow-regression`
where needed. The second run of the retained build used the strict checks.

| Trial | Counter / vault / treasury bytes | Measured outcome |
|---|---|---|
| [Maximum before subtraction](max/flows.json) | 3,344 / 6,312 / 18,256 | No improvement. |
| [Inline difference](inline/flows.json) | 3,336 / 6,304 / 18,240 | Counter, vault and treasury initialization each cost 9 CU more. |
| [Cold comparison](cold/flows.json) | 3,288 / 6,256 / 18,176 | Initialization cost 1 CU more on each. |
| [Nonzero balance](nonzero/flows.json) | 3,344 / 6,312 / 18,256 | No improvement. |
| [Share count errors and outline rent](shared/flows.json) | 3,288 / 6,256 / 18,168 | [Quoted initialization](shared/results.json) rose from 1,335 to 1,336 CU. |
| [Add paired checks](pair/flows.json) | 3,288 / 6,168 / 18,080 | Same quote increase. Two independent gate calls cost 1 and 2 CU more. |
| [Inline the funded branch everywhere](branch/flows.json) | 3,256 / 6,136 / 18,032 | Treasury initialization rose from 1,389 to 1,393 CU. |
| [Include a zero limit](zero-limit/flows.json) | 3,312 / 6,192 / 18,104 | Entry gate grew from 12,472 to 12,488 bytes. |
| [Positive adjacent limits and paired checks](adjacent/flows.json) | 3,312 / 6,192 / 18,104 | Kept. Both gate programs met the size and CU budgets. |
| [Use the held-account flag alone](held/flows.json) | 3,312 / 6,192 / 18,104 | No gain. The flag is absent on `InitAccount`. |
| [Dedicated signed creation](flows.json) | 3,256 / 6,136 / 18,104 | Kept. Another 56 bytes saved on counter and vault. |

The [gate replays](gates.json) isolate the [paired checks](pair-only.patch),
[paired checks with the rent trial](pair-rent.patch), and [paired checks
with unconditional count sharing](pair-count.patch). The rent change
caused the extra CU. Unconditional sharing added the two instructions.
The 28 outputs for the zero-limit, positive-limit and held-only runs
matched, including ELF hashes. The [intermediate replays](adjacent/replays.json)
used those same images.

## Reproduction

Run the [framework comparison](../../bench/framework-comparison/README.md)
with Pina `565bfc4e43bc8714601a31ea748a5f4c18e58ca9` and the Hopper
working tree based on `cac37fd5be4912f64d697c6f44364d57da0ff5e9`.
The [verification record](verification.json) pins the changed files and
lockfile. Rust 1.99.1, cargo-build-sbf 4.6.0, platform-tools v1.57,
sBPF v3, fat LTO, one codegen unit, optimization level 3 and disabled
overflow checks apply to all programs. The verifier used Mollusk 0.18.1,
Agave 4.5.0 and the [observed rent schedule](../network-2026-12-14/README.md).
All 19 extra builds reproduced their [previous measurements](../agave-4.5-2026-12-14/extensions.json)
using the [surveyed revisions](../agave-4.5-2026-12-14/refs.json).

Run `python audit/binary-size-2026-12-15/history.py` to regenerate the history,
`python audit/agave-4.5-2026-12-14/scorecard.py` for the peer tables and
`python audit/binary-size-2026-12-15/check.py` to check the saved measurements.
The [control](controls.json) and [candidate](replays.json) cover 38 counter
and 32 vault executions. The verifier compares the exact status, resulting
accounts and CU, including unchanged state on refusal. The five prefunded
cases fell from 1,457 or 1,459 to 1,450 CU. A short update list fell from
13 to 12 CU. The other 64 executions retained their costs.

## Verification results

The full grid and local variants matched across the two builds, and
all 24 compiled checks passed on both. The final locked workspace run
passed 3,598 tests with 144 ignored, including trybuild and both orderbook
tests. A prior run had a Windows file lock on the orderbook executable.
The documentation run passed 16 with 304 ignored. Clippy with warnings
denied, rustfmt on 123 packages, the guide table check and five comparison
driver tests passed.

Miri passed 71 core tests and five supplemental executions, including
a repeat of the nested balance-policy test. Kani passed 14 runtime and
74 SPL harnesses. The [1,264 native proofs](../header12-2026-12-14/verification.json)
are carried forward after verifying the digest of all 45 native Rust
files. All five fuzz targets completed a 15-second budget each, totaling
95,565,259 executions.
