# A seed block that detects zero-filled regrowth · December 16, 2026

[Before and after](regrowth.json) · [Test](regrowth.rs) · [Retained layout](../account-tail-2026-12-15/README.md) · [All compiler rows](../account-tail-2026-12-15/scorecard.md)

A paired proposal holds two immutable words and a fixed seed block.
In the first layout, a cut at byte 140 followed by zero-filled growth
left the header, treasury key and nonzero bump intact. Approval succeeded
even though the amount had become zero. The test supplies the resulting
bytes directly to the program on Mollusk. It does not exercise a public
resize instruction. The typed account API already refuses that resize.

We compared keeping the original order, adding a separate end marker,
and moving the existing bump to the end. The last option preserves the
account size and uses the same nonzero bump check at both widths.

| Short proposal, number 0, amount 250,000 | Bump offset | Cuts accepted | InvalidSeeds | Bytes | Rent in lamports |
|---|---:|---:|---:|---:|---:|
| [Pair after bump, rejected](prior/flows.json) | 139 | 6 | 33 | 146 | 705,550 |
| [Bump last, retained](../account-tail-2026-12-15/flows.json) | 145 | 0 | 39 | 146 | 705,550 |

The test zeroed every suffix starting at an offset from 107 through 145.
The earlier version accepted cuts 140–145. The last of those cuts only
overwrites a byte that was already zero. In the retained version, each
cut erases the bump. Approval fails and leaves the supplied proposal
unchanged. The [permanent VM tests](../../bench/framework-comparison/verifier/tests/treasury_fixture_sbf.rs)
also cover the 156-byte form, whose bump is at offset 155. Both forms
use their own full layout ID. This test covers zero-filled regrowth.
The bump does not authenticate arbitrary changes made by a raw writer.

| Compiler comparison | ELF bytes | Create CU | Approve CU | Execute CU |
|---|---:|---:|---:|---:|
| Previous fixed layout | 17,688 | 1,531 | 166 | 212 |
| Rejected pair | 17,928 | 1,550 | 169 | 234 |
| Retained pair | 18,128 | 1,552 | 174 | 252 |
| Smallest or fastest measured peer per column | 19,728 | 1,760 | 569 | 653 |

The checked pair trades 440 program bytes and 21, 8 and 40 CU for a
10-byte saving on short accounts. In the [packed comparison](../account-tail-2026-12-15/packed.md)
the treasury used 17,432 bytes and 1,548, 172 and 251 CU respectively.
The full-width account remains 156 bytes. The other seven treasury calls
and all other programs retained their previous measurements.

## Reproduction

Use the [pinned compiler, runtime and fixture](../account-tail-2026-12-15/verification.json)
and the [comparison command](../account-tail-2026-12-15/README.md#reproduction).
The test and benchmark use Agave 4.5.0, Mollusk 0.18.1, sBPF v3,
cargo-build-sbf 4.6.0 and platform-tools v1.57. Start from the retained
checkout in two scratch copies. In the first, reverse
[the final change](../account-tail-2026-12-15/retained.patch) and apply
[the earlier patch](prior/retained.patch). Leave the second unchanged.
Build the treasury separately in each. Append [regrowth.rs](regrowth.rs)
to that copy's `bench/framework-comparison/verifier/tests/treasury_fixture_sbf.rs`,
set `HOPPER_TREASURY_FIXTURE_SBF` to its matching ELF and run

```sh
cargo test --locked -p hopper-framework-verifier --test treasury_fixture_sbf zero_filled_regrowth -- --ignored --nocapture
python audit/account-tail-2026-12-15/check.py
```

Run the Python check on the unchanged retained checkout. It verifies both
captures and scorecards. The [prior verification record](prior/verification.json)
describes the rejected source at the time it was tested. Its native proof
run was still underway. Use the [final record](../account-tail-2026-12-15/verification.json)
for the completion result.

## Checks on the retained source

- The first parallel workspace run stopped in the Windows derive test
  process with `STATUS_ACCESS_VIOLATION`. The cause is unresolved. All
  354 derive tests passed with one thread and on three subsequent
  runs of the original binary with default parallelism. Full workspace
  reruns with four threads and with default parallelism each passed
  3,628 tests including trybuild, with 153 ignored. Doctests passed 17
  with 304 ignored. Clippy passed with warnings denied.
- The compiler and deployment VM suites each passed 32 tests. The
  [separate receiver](../account-tail-2026-12-15/observer.json) passed
  three additional tests in each configuration, including refusal of an
  unsigned proposal.
- Miri passed 116 targeted tests. Kani verified 1,266 native, 17 runtime,
  74 SPL and two system harnesses. Five bounded fuzz runs completed
  58,030,497 executions. The unsafe map verified 1,095 sites.
