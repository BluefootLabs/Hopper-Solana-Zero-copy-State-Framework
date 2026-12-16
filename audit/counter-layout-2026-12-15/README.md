# A 19-byte PDA counter · December 15, 2026

[All peers](scorecard.md) · [Build hashes](builds.json) · [Workloads](flows.json) · [Variants](results.json) · [Test results](verification.json)

The default counter now stores the same eight-byte layout fingerprint,
discriminator, version, epoch, bump and count in 19 bytes. At 2,575
lamports per byte with 128 bytes of overhead, this saves 2,575 lamports
per account. [The prior build](../counter-size-2026-12-15/README.md)
used an 11-byte header. The [fixed header](../fixed-header-2026-12-15/README.md)
packs the version and epoch into byte one. Existing 20-byte accounts
must keep `header11` until explicitly migrated. Nothing rewrites them.

| Counter | ELF bytes | Create CU | Update CU | Account bytes | Minimum lamports |
|---|---:|---:|---:|---:|---:|
| Previous, pointer table | 3,240 | 1,447 | 328 | 20 | 381,100 |
| Current, pointer table | 3,216 | 1,447 | 325 | 19 | 378,525 |
| Previous, account walk | 3,968 | 1,472 | 335 | 20 | 381,100 |
| Current, account walk | 3,920 | 1,472 | 333 | 19 | 378,525 |
| Stored authority, any valid nonzero bump, live rent | 3,032 | 1,457 | 166 | 51 | 460,925 |
| Pinocchio r2 | 3,200 | 1,459 | 1,703 | 10 | 355,350 |

Hopper leads or ties on 16 of 17 instructions, one of four ELF sizes
and none of five account sizes. All five accounts are nine bytes and
23,175 lamports above their smallest peer. Counter and vault are 16
and 128 ELF bytes above Pinocchio r2. The checked hello uses 112 CU
versus 120 for checked r2. The log-only entries tie at 105.

## What changed

The [derive](../../crates/hopper-macros-proc/src/program.rs) passes
the existing owner-word reuse decision to the tiny entrypoint for typed
instructions without arguments or remaining accounts in multi-instruction
programs. Only an exact count of two can take the [local pair
path](../../crates/hopper-runtime/src/lib.rs). The instruction and count
checks still precede binding. Neither the handler nor the order of signer,
writable, borrow, owner, header, PDA and write-policy checks changed.

The first record follows the count and has no earlier slot to duplicate.
The [native reader](../../crates/hopper-native/src/raw_input.rs) uses the
loader's resolved second pointer when a table is available. With
`account-walk`, the next marker names either a distinct record or slot
zero. Every other marker traps. The two views keep the actual account
pointers and share borrow state when the slots alias. The table helper
now rounds the address with `map_addr`, keeping the original pointer's
provenance. Miri initially flagged a test that wrote the pointer table
after borrowing the instruction. The test now finishes serialization
first, as the loader does, and passes under strict provenance.

## Trials

Every trial rebuilt the full comparison. To reproduce one in a separate
checkout, reverse the [retained patch](retained.patch) first and apply
the indicated patch. Diagnostic runs used `--allow-regression` for the
different verifier offsets. The final build used the strict driver.

| Trial | Measured outcome |
|---|---|
| [Packed layout only](layout/flows.json) · [patch](layout/variant.patch) | 3,232 bytes and 327 CU. Ten [table](layout/table.json) and ten [walk](layout/walk.json) refusal cases cost one extra CU. |
| [Tell LLVM where slot zero points](assume/flows.json) · [patch](assume/variant.patch) | Same 28 ELF hashes as the layout alone. Discarded the unchecked assumption. |
| [Local views for all dynamic two-slot table arms](all-pairs/flows.json) · [patch](all-pairs/variant.patch) | 3,216 bytes and 325 CU. Vault grew eight bytes and close rose one CU. All three stored-authority creations rose one CU. Rejected. |
| [Select by owner reuse and resolve both formats](scoped/flows.json) · [patch](scoped/variant.patch) | Kept. The 28 program hashes, local variants, CU and layouts matched the subsequent strict rebuild with pointer provenance preserved. |

## Replay and verification

[Both readers](replays.json) ran the same 60 cases each. For each format
the verifier compares exact state and status with a second binary of the
same layout and requires unchanged state on failure. Across layouts we
compare the results and CU by field name because offsets and rent differ.
The previous column uses the 20-byte program and the control column uses
the 19-byte layout without the reader change. The table path improved
31 cases and the walk improved 30. No case became more expensive.
Malformed tags and fingerprints still cost 38 and 41 CU on the table
path. A truncated body fell from 35 to 34 CU. Cases include both
duplicate roles, all four owner words and eight instruction alignments.

[Vault and stored-authority checks](other-calls.json) reproduced all 64
prior calls. Both [gate programs](gates.json) kept their sizes and all 37
measurements. In the entry gate, the compiler interchanged an add of
48 with an eight-byte alignment mask at two sites. Swapping those two
instruction pairs back reproduced the previous ELF byte for byte.

Use the [comparison commands](../../bench/framework-comparison/README.md)
and run `python audit/counter-layout-2026-12-15/check.py` to verify the captures.
The working tree is based on `cac37fd5be4912f64d697c6f44364d57da0ff5e9`.
Pina fixtures use `565bfc4e43bc8714601a31ea748a5f4c18e58ca9`.
All runs use Rust 1.99.1, cargo-build-sbf 4.6.0, platform-tools v1.57,
sBPF v3, fat LTO, one codegen unit, optimization level 3 and disabled
overflow checks. Both verifiers use Mollusk 0.18.1 and Agave 4.5.0.
The [19 additional peer builds](extensions.json) reuse the [same-day
measurements](../binary-size-2026-12-15/README.md) at the [pinned peer
revisions](../agave-4.5-2026-12-14/refs.json).

## Borrow guards

The wider alias test found a problem in the previous native guard.
Creating the release pointer through a temporary mutable reference
gave it exclusive access to the borrow byte. A second view checked
that byte while a mutable guard was live. Under Tree Borrows this froze
the release pointer, and Miri rejected the write on guard drop. This
was a host-side Miri finding. No failing cluster transaction was observed.

The [fix](borrow-state.patch) takes the address with `&raw mut` directly
in one helper shared by six acquisition paths. The original borrow checks,
state transitions and guard releases remain. The [regression test](../../crates/hopper-native/src/raw_input.rs)
crosses nine first-account lengths, nine instruction lengths and ten
second slots (nine lengths or a duplicate). Both readers take turns
holding a guard while the other checks the same byte. Nested readers
also release in acquisition order. The [pre-fix run](before-borrow-fix/results.json)
and final comparison have identical executable hashes and measurements.

To reproduce the original Miri failure in a disposable checkout, reverse
`borrow-state.patch` and [the nested read extension](nested-test.patch)
with `git apply -R`, then run the native command below. Keep both changes
for the passing test. The [shell](../../scripts/miri-core.sh) and
[PowerShell](../../scripts/miri-core.ps1) checks include the native cases.

```sh
MIRIFLAGS="-Zmiri-tree-borrows -Zmiri-strict-provenance" cargo +nightly miri test -p hopper-native --lib -- account_pair_ project::tests
```

## Test results

The locked workspace suite passed 3,603 tests including trybuild, with
145 ignored. Documentation passed 16 with 304 ignored. Clippy with
warnings denied, rustfmt on 123 packages, all six comparison-driver
tests and the guide tables passed. The compiled run passed 25 tests plus
the counter and vault replay suites. The alternative account walk ran
separately.

Miri passed 71 core and six supplemental executions, plus five native
tests under Tree Borrows and strict provenance. Kani passed 15 runtime,
74 SPL and 18 targeted native proofs. The [list](verification.json) includes
the two new proofs, the stride lemma, malformed-marker traps and boundary
examples. The full native suite was not rerun. A proof using the full
variable-length frame encoder exhausted the trial memory budget. The
bounded proof represents both positions of the next record directly and
covers every first-account length from zero through eight, including
both distinct and repeated second records.

The five fuzz targets ran with a 15-second budget each, totaling
94,090,489 executions.
