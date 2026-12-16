# One-byte member permissions · December 15, 2026

[Per-peer scorecard](scorecard.md) · [Builds](builds.json) · [Grid](flows.json) · [Local variants](results.json) · [Checks](verification.json)

A member now needs **91 bytes and 563,925 lamports**, saving one byte
and 2,575 lamports per account. The treasury lost 32 ELF bytes. Updating
a member, approving a proposal and executing it each saved one CU.
The other 14 instructions and four other account sizes held steady.

| Treasury | ELF bytes | Member bytes / lamports | Add CU | Update CU | Create proposal CU | Approve CU | Execute CU |
|---|---:|---:|---:|---:|---:|---:|---:|
| [Hopper control](../vault-dispatch-2026-12-15/flows.json) | 17,720 | 92 / 566,500 | 1,453 | 122 | 1,531 | 167 | 213 |
| [High bit alone](high-bit/flows.json) | 17,704 | 91 / 563,925 | 1,453 | 123 | 1,533 | 165 | 211 |
| [Nonempty flags](nonempty/flows.json) | 17,688 | 91 / 563,925 | 1,453 | 121 | 1,531 | 166 | 212 |
| [Strict repeat](flows.json) | 17,688 | 91 / 563,925 | 1,453 | 121 | 1,531 | 166 | 212 |
| [Pinocchio r2](extensions.json) | 20,008 | 84 / 545,900 | 3,045 | 3,310 | 3,108 | 3,359 | 3,408 |
| [Pinocchio r2 with the same packing](pinocchio-permissions.json) | 19,728 | 83 / 543,325 | 3,043 | 3,299 | 3,108 | 3,357 | 3,406 |

## Storage and checks

The [treasury](../../bench/framework-comparison/programs/treasury/hopper/src/lib.rs)
accepts roles 1, 2 and 3. Any nonzero activation input enables the
role. Disabling a member keeps the assigned role. The new
[`PermissionByte`](../../crates/hopper-core/src/abi/permissions.rs)
helper stores a nonempty mask of up to seven flags and the enabled
state in a `u8`. A disabled set retains its low bits. A byte above 128
is enabled. Both empty encodings deny access. Authorization requires all
requested bits. Empty masks and masks containing bit seven fail.

The [first trial](high-bit/variant.patch) tested bit seven separately.
The compiled create path sign-extended the byte with two shifts.
Updating an enabled member also got more expensive. [Inactive execution](high-bit/permissions.json)
went from 163 to 164 CU. We dropped it. The [second trial](nonempty/variant.patch)
uses the nonempty mask requirement to test the range directly.
The compiled execute path loads the byte and branches below 129 before
testing the execute bit. Inactive execution stays at 163 CU. A member
without the execute bit is refused in 165 CU against 166 before.

| Member field | Previous byte offset | Current byte offset |
|---|---:|---:|
| Control and fingerprint | 0–8 | 0–8 |
| Role and enabled flag | 9–10 | 9 |
| Spent | 11 | 10 |
| Limit | 19 | 18 |
| Treasury address | 27 | 26 |
| Member address | 59 | 58 |
| Bump | 91 | 90 |

The instruction bytes, PDA derivations, stored addresses and bump are
unchanged. The new body has a different fingerprint. The compiled
programs reject one another's members at the same address. They also
reject the opposite header when the body has the expected length.
Existing accounts require an [explicit migration](../../docs/WRITING_HOPPER_PROGRAMS.md#store-a-permission-set-in-one-byte).
This change does not migrate deployed state or change other account types.

## Fair comparison

The [pinned peer fixtures](https://github.com/pina-rs/pina/tree/565bfc4e43bc8714601a31ea748a5f4c18e58ca9/benchmarks/framework-comparison/programs/treasury)
use separate role and activity bytes. Bit packing is a general technique.
A [local patch](pinocchio-permissions.patch) applies the same encoding
to Pinocchio r2 and adjusts member offsets. Its original source and lock
remain available in the [optional builds](extensions.json).
The patched fixture completed all ten instructions on the same verifier.
It is a local comparison, separate from the upstream r2 row.

Hopper matches Anchor 1.2.2 on member data size. Applying the packing
to both sides leaves the same eight-byte difference against Pinocchio
r2. All five Hopper accounts retain the full 64-bit fingerprint.
The [same-PDA comparison](../layout-identity-2026-12-15/README.md)
shows why the address alone cannot replace it. The checked hello is
unchanged at 112 CU and 736 bytes against 120 CU and 1,008 bytes for
checked r2. Log-only r2 uses 105 CU and 592 bytes.

## Verification

The [compiled test](../../bench/framework-comparison/verifier/tests/treasury_fixture_sbf.rs)
tries all 256 input role bytes and all 256 activation bytes for each
valid role. It compares results and costs with the prior program.
[Selected calls](permissions.json) include inactive, active and 255,
with proposal creation, approval and execution for all three roles.
The [other comparisons](replays.json) include 120 counter frames,
32 stored-authority calls, 32 vault initialization cases and 29 exits.
Both [gate ELFs and all 37 gate costs](gates.json) matched the control.

The [verification record](verification.json) covers 3,614 passing workspace
tests including trybuild (149 ignored), 17 doctests (304 ignored), Clippy
with warnings denied, 107 Miri tests and 52,512,547 runs across five fuzz
targets. Kani proved the permission rule for symbolic flags, activation
and request masks, along with 16 runtime, 74 SPL and 18 selected native
harnesses. The full native suite was outside this run. The unsafe map
moved one trait declaration by two lines. All 1,095 site hashes matched.

## Reproduction

The [retained patch](retained.patch) and trial patches start at the
[previous measured working tree](../vault-dispatch-2026-12-15/README.md)
based on `cac37fd5be4912f64d697c6f44364d57da0ff5e9`.
The verification record includes normalized source hashes. All three
runs built the 28-program grid and ten local variants. The strict repeat
matched the second trial's ELF hashes and measurements. The 19 optional
builds were also rebuilt in fresh target directories. [Peer revisions](../agave-4.5-2026-12-14/refs.json)
and lock hashes identify the sources.

The profile used sBPF v3, fat LTO, one codegen unit, optimization level
3 and overflow checks disabled, with cargo-build-sbf 4.6.0, platform-tools
v1.57 and host Rust 1.99.1. Mollusk 0.18.1 ran Agave 4.5.0. Rent used
2,575 lamports per byte with 128 bytes of overhead.

```sh
git clone https://github.com/pina-rs/pina.git target/pina
git -C target/pina checkout --detach 565bfc4e43bc8714601a31ea748a5f4c18e58ca9
python scripts/bench-framework-comparison.py --peer-checkout target/pina --out target/comparison
python audit/member-storage-2026-12-15/check.py
python scripts/test-framework-comparison.py
python scripts/bench-framework-comparison.py --check-docs
cargo kani -p hopper-systems --harness permissions_match_independent_fields
```

Build the control in a separate copy with `retained.patch` reversed
and use a different output directory with `--allow-regression` to
record historical costs. Set `HOPPER_MEMBER_CONTROL_SBF` to the control's
`grid/treasury/hopper/treasury_hopper.so` and `HOPPER_TREASURY_FIXTURE_SBF`
to the retained ELF. Run
`cargo test --locked -p hopper-framework-verifier --test treasury_fixture_sbf compare_member_permissions -- --ignored --nocapture`.
For the separate r2 comparison, apply `pinocchio-permissions.patch`
to a copy of the [r2 fixture](../framework-baseline-2026-12-12/pinocchio-r2.py),
build with the same profile and pass the arguments in
`pinocchio-permissions.json` to the peer observer.
