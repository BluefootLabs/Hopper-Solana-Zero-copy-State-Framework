# Headerless account verification, December 16, 2026

[Compiler scorecard](scorecard.md) · [Deployment scorecard](packed.md) · [Verification data](verification.json) · [Replay checker](check.py)

The clean checkout at `039d5e5ec0c332e415447e05a3d932db524f7f11` reproduced
the [December 16 baseline](../header-forms-2026-12-16/README.md). Rebuilding
after the changes below gave identical ELF hashes, CU, account sizes and
rent for the 28 grid programs and the ten local rows. Neither comparison
used a regression override. Stipend is a separate signing fixture.

| Measure | Leading or tied | Qualification |
|---|---:|---|
| Instruction CU | 16/17 | Checked hello uses 112 CU. Log-only r2 uses 105 and checked r2 uses 120. |
| Compiler ELF bytes | 3/4 | Checked hello uses 736 bytes. Log-only r2 uses 592 and checked r2 uses 1,008. |
| Account data bytes | 5/5 | Each selected layout uses one byte less than the smallest measured peer. The proposal row uses the short pair. |

The results apply to these fixtures. The counter binds the full fingerprint
to a new PDA seed. The other four accounts check exact length, stored seeds
and a tag containing six fingerprint bits. They have no stored version or
full fingerprint. Their default form omits the bump. Use `keep_bump` for
later signing. Keep existing account declarations when upgrading. These
size wins do not establish equivalence to a stored 64-bit fingerprint at
the same address.

## Stipend and layout checks

The old stipend reached signed CPI with an intact tag and a zero bump.
Changing just byte 48 of its 50-byte account reproduced
`ProgramFailedToComplete`. A handler check would cover only that program.
Checking only while constructing signer seeds would still admit the
malformed account. The shared reader now validates length, then tag,
then any retained bump before handing out a view. A zero bump returns
`InvalidSeeds`. A damaged tag still returns `InvalidAccountData`.
The direct seed reader also rejects zero. Tests cover both widths of a pair.

| Stipend | ELF bytes | Open CU | Draw CU | Account bytes / rent in lamports |
|---|---:|---:|---:|---:|
| [Earlier header](../header-forms-2026-12-16/README.md) | 5,304 | 1,365 | 1,295 | 58 / 478,950 |
| [Original devnet build](../header-forms-2026-12-16/devnet.json) | 5,272 | 1,362 | 1,290 | 50 / 458,350 |
| Rebuilt with bump check, Mollusk | 5,264 | 1,362 | 1,293 | 50 / 458,350 |

The corrected draw costs three extra CU. The SPL transfer alone still
takes 105 CU. No updated image was deployed.

The compile-time comparison sees currently declared types. Removing a
type can leave an older account with the length and tag of a replacement.
[`hopper schema validate candidate.json --against live.json`](../../docs/CLI_REFERENCE.md#checking-live-layouts)
checks the complete IDs and fields across supplied manifests. In the
process test, layouts `0102030405060708` and `4102030405060708` both end
in tag `0x81` at length nine. The replacement passed in isolation and
failed with exit code 1 against the saved manifest. The check is optional
and offline. It cannot recover missing history or validate a deployed PDA.

## Loader and counter verification

Miri reported a table read beyond the borrow of an instruction slice.
The table calculation now takes its address from the slice and its
access from the original loader pointer using
[`with_addr`](https://doc.rust-lang.org/std/primitive.pointer.html#method.with_addr).
The CPI forwarding paths obtain the metadata pointer after filling the
array. Native test fixtures now borrow the allocation containing the
account data and read unaligned sysvar samples without assuming alignment.

Two existing counter tests failed against the current ELFs before the
verifier update. One still used the unbound seed. The other expected
458,350 lamports for a counter that needed 435,175. The updated tests
compare the clean and rebuilt images on identical inputs.

| Compiled comparison | Cases | Evidence |
|---|---:|---|
| Bound counter | 114 | Each of the 64 one-bit changes derives a PDA with its own valid bump. All 64 and the old unbound address returned `InvalidSeeds`. An extra data byte returned `InvalidAccountData`. |
| Any-bump counter | 64 | Two rent rates, two bumps, six starting balances, updates and wrong signers. All eight tag bits were tested at each rate and bump. |

Every pair agreed on exact errors, state and CU. The [case data](counter-cases.json)
includes both CU readings. The two suites also passed with the
[nine-byte-header ELFs](../account-tail-2026-12-15/results.json) as both
inputs, a check of backward compatibility only.

## Scope and pins

The pinned peer checkout was `565bfc4e43bc8714601a31ea748a5f4c18e58ca9`.
The [build hashes](../header-forms-2026-12-16/builds.json), [flows](../header-forms-2026-12-16/flows.json)
and [driver results](../header-forms-2026-12-16/results.json) give the exact
inputs. The toolchain used cargo-build-sbf 4.6.0, platform-tools v1.57,
sBPF v3, fat LTO, one codegen unit, opt-level 3, release overflow checks
off, Mollusk 0.18.1 and Agave 4.5.0. The rent sysvar used 2,575 lamports
per byte including the 128-byte account overhead.

The scorecards add the [19 earlier peer rows](../account-tail-2026-12-15/extensions.json)
and local r2 [permission](../account-tail-2026-12-15/pinocchio-permissions.json)
and [pair](../account-tail-2026-12-15/pinocchio-pair.json) controls. These
21 rows were retained. The deployment table joins the [packed images](../header-forms-2026-12-16/deployments.json)
and [packed pair](../account-tail-2026-12-15/pinocchio-pair-packed.json)
to their input ELF hashes. The 58-image deployment record passed its
checker. Packing was not rerun. Typhoon has a hello fixture. The prior
study has no matching Star Frame, Steel or Zeropod rows. See the [peer pins](../agave-4.5-2026-12-14/refs.json).

The public devnet replay checked all 51 recorded signatures, slots,
errors and CU using finalized transaction data. The ten original local
ELFs matched the receipt hashes. The receipt describes the earlier build
at `295b22e5207d18363d81b0491bfa91e84f289225`. It does not exercise
the corrected stipend or establish live upgrade compatibility for these
new layouts.

## Verification limits

The locked workspace, trybuild, doctests, Clippy and 34 compiled
tests passed. The compiled selection leaves out five comparisons that
need separate historical or canonical vault and treasury builds.
Miri passed 150 selected default-model tests plus the 76-test Tree
Borrows lane. All five fuzz targets finished bounded runs.

Kani 0.67.0 passed 18 runtime, 2 systems and 74 SPL harnesses. The two
account-pair and three native rent proofs passed separately in a scratch
copy with unrelated proof entry points excluded. The full native suite
is **open**. WSL ran out of memory linking it and subsequent smaller
runs terminated before completion. No partial batch counts as a pass.
The independent [developer trial](../../bench/anchor-idl/developer-trial.md)
still needs participants.

## Reproduce

Use the pinned Pina checkout at `$PINA`. Run the first comparison on the
clean control with `--require-clean`, then on the candidate without that
flag when testing local edits. Save the outputs separately.

```sh
python scripts/bench-framework-comparison.py --peer-checkout "$PINA" --out "$OUT"
python audit/header-review-2026-12-16/check.py --source --run "$CONTROL" --run "$OUT"
python scripts/bench-framework-comparison.py --check-docs
python scripts/test-framework-comparison.py
python audit/header-forms-2026-12-16/deploy.py check
```

The checker reads the repository records by default. Use `--source` only
on the reviewed revision to compare source hashes with LF line endings. Pass `--devnet` to
query the public RPC while it retains the transactions. For the compiled
tests, build stipend with the same release profile, then set the paths
below. The control directory contains the clean headerless build.

```sh
export CARGO_PROFILE_RELEASE_LTO=fat CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
export CARGO_PROFILE_RELEASE_OPT_LEVEL=3 CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS=false
cargo-build-sbf --tools-version v1.57 --lto --arch v3 \
  --manifest-path bench/framework-comparison/programs/stipend/hopper/Cargo.toml \
  --sbf-out-dir "$OUT/stipend" -- --locked
export HOPPER_COUNTER_CONTROL_SBF="$CONTROL/sbf/v3/counter_hopper.so"
export HOPPER_COUNTER_FIXTURE_SBF="$OUT/sbf/v3/counter_hopper.so"
export HOPPER_ANY_CONTROL_SBF="$CONTROL/sbf/v3/counter_hopper_seeded_any.so"
export HOPPER_ANY_COUNTER_SBF="$OUT/sbf/v3/counter_hopper_seeded_any.so"
export HOPPER_SEEDED_COUNTER_SBF="$OUT/sbf/v3/counter_hopper_seeded.so"
export HOPPER_QUOTED_COUNTER_SBF="$OUT/sbf/v3/counter_hopper_quoted.so"
export HOPPER_HELLO_SBF="$OUT/sbf/v3/hello_hopper.so"
export HOPPER_VAULT_FIXTURE_SBF="$OUT/grid/vault/hopper/vault_hopper.so"
export HOPPER_TREASURY_FIXTURE_SBF="$OUT/grid/treasury/hopper/treasury_hopper.so"
export HOPPER_STIPEND_FIXTURE_SBF="$OUT/stipend/stipend_hopper.so"
cargo test --locked -p hopper-framework-verifier --features header0 \
  --test counter_frame --test seeded_counter_sbf --test single_selector_sbf \
  --test stipend_fixture_sbf --test vault_fixture_sbf --test treasury_fixture_sbf \
  -- --ignored --test-threads=1 --nocapture --skip held_transfer_reduces \
  --skip the_canonical_vault --skip vault_exit_permissions --skip compare_member_permissions --skip same_tag_across_vault_builds
```
