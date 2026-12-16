# Paired proposal storage · December 15–16, 2026

[Compiler scorecard](scorecard.md) · [Deployment scorecard](packed.md) · [Verification](verification.json) · [Source changes](retained.patch)

A proposal for 250,000 lamports at number zero used **146 bytes and
705,550 lamports**. The previous layout used 156 bytes and 731,300
lamports. The saving is **10 bytes and 25,750 lamports per short proposal**.
The PDA, bump, payer, voter, recipient, instruction bytes and transfer
amount stayed the same.

| Comparison | Hopper | Pinocchio r2 | Difference |
|---|---:|---:|---:|
| Published r2 proposal | 146 B | 148 B | −2 B |
| Same pair widths in both programs | 146 B | 138 B | +8 B |
| Both words stored at full width | 156 B | 148 B | +8 B |

The second line is a separate [local r2 control](pinocchio-pair.patch).
The full-width Hopper row comes from [boundary replays](amounts.json).
The published r2 fixture has fixed space. Its standard and permission-packed
versions both allocate 148 bytes. The matched r2 control was measured on
the standard flow. The boundary sweep covers Hopper.

Hopper leads or ties on **16 of 17 instructions and 3 of 4 ELF sizes**.
The standard flow beats one of the five published peer account sizes.
When both programs use the same word widths and permission packing,
Hopper leads on **0 of 5**. The remaining difference in each case is
the eight-byte fingerprint. The [same-address experiment](../layout-identity-2026-12-15/README.md)
shows why owner, address and bump alone cannot tell two layouts apart.

## What changed

The new declaration is [in the treasury program](../../bench/framework-comparison/programs/treasury/hopper/src/lib.rs).
The layout declares a final `u64` seed and an immutable companion value.
The init context names the corresponding instruction argument. A typed
sibling field such as `treasury.proposal_nonce` supplies the seed. The
generated reader takes a checked borrow of an existing typed account,
copies one fixed-width field, and drops the borrow before the System CPI.
The expansion checks owner and layout before creation. It retains the
normal entry proof, duplicate checks, held borrows and write policy.

| Bytes | Contents |
|---|---|
| 0 | Exact seeded tag 0x5d |
| 1–8 | All eight fingerprint bytes for the selected form |
| 9–10 | Executed and approval count |
| 11–106 | Proposer, recipient and last approver |
| 107–112 or 107–122 | Number followed by amount, both little-endian |
| 113–144 or 123–154 | Treasury address |
| 145 or 155 | Stored nonzero bump |

The six-byte form stores a u16 and a u32. If either value does not fit,
the program stores two u64 words. Allocation happens before the rent
read. The full number remains an eight-byte signer seed in either form.
The amount is never part of the address. A later generated CPI signer
reads the saved number even if the counter that supplied it has advanced.

The width selects one of two complete fingerprints. Cutting ten bytes
off a wide proposal or appending ten zero bytes to a short one fails
validation. The last byte is the bump at either width. A raw cut and
zero-filled regrowth clears it. The [before and after replay](../seed-boundary-2026-12-16/README.md)
tests each cut from the first protected byte to the last. The fixed
block and pair lie beyond the mutable fields.
Typed tail access returns an empty slice, typed resize is refused and a
fixed-block migration cannot silently discard the pair. A concrete
seed check compares all eight decoded bytes. A wildcard retains its
previous behavior and accepts any stored number.

Existing deployments keep their previous declaration until an explicit
migration. Addresses remain stable. The wire format changes. For a new
layout, register both the short and wide wire descriptions with clients.
[Authoring and reading both forms](../../docs/WRITING_HOPPER_PROGRAMS.md#pair-a-number-with-an-immutable-value)

## Experiments

Each row comes from the full 28-fixture grid and the local hello and
counter variants. Only the Hopper treasury changed. Instruction columns
use the same create, approve and execute inputs in every row.

| Compiler run | Proposal bytes | ELF bytes | Create CU | Approve CU | Execute CU |
|---|---:|---:|---:|---:|---:|
| [Previous](../account-domain-2026-12-15/flows.json) | 156 | 17,688 | 1,531 | 166 | 212 |
| [Number in 0, 4 or 8 bytes](limbs/flows.json) | 148 | 18,232 | 1,557 | 175 | 220 |
| [Typed field seed, fixed layout](field/flows.json) | 156 | 16,904 | 1,516 | 166 | 212 |
| [First pair encoding](pair/flows.json) | 146 | 17,888 | 1,561 | 169 | 232 |
| [Two wire descriptions](paired/flows.json) | 146 | 17,872 | 1,550 | 169 | 232 |
| [Bump before the pair, rejected](../seed-boundary-2026-12-16/prior/flows.json) | 146 | 17,928 | 1,550 | 169 | 234 |
| [Retained, bump last](flows.json) | 146 | 18,128 | 1,552 | 174 | 252 |
| [Pinocchio r2, packed permissions](pinocchio-permissions.json) | 148 | 19,728 | 3,108 | 3,357 | 3,406 |
| [Pinocchio r2, paired](pinocchio-pair.json) | 138 | 20,336 | 3,126 | 3,360 | 3,411 |

1. The [single-word trial](limbs/variant.patch) tied r2 only at number
   zero. [Nonzero numbers](limbs/nonces.json) needed 152 or 156 bytes.
   The fixed seed metadata could not describe that suffix. Discarded.
2. The [field reader trial](field/variant.patch) saved 784 ELF bytes
   and 15 CU on creation. The retained lowering preserves the original
   seed expression for diagnostics and the manifest. Only a generated
   reader qualifies for the entry fast path.
3. The [first pair](pair/variant.patch) saved ten bytes but lacked
   separate client descriptions and an independent width domain.
   The [next run](paired/variant.patch) added both. The retained version
   also checks the nonzero bump when reading through a mutable hold and
   signs later CPIs with the stored number.
4. Placing the pair after the bump left it vulnerable to a cut followed
   by zero-filled regrowth. Moving it ahead of the fixed block restored
   the invariant that the bump is the last account byte.

The accepted trade is +440 ELF bytes and +21, +8 and +40 CU against
the previous compiler output. These three operations still beat the
fastest measured peers at 1,760, 569 and 653 CU. Treasury remains
1,600 bytes below the smallest measured peer. The other seven treasury
instructions and all other compiler comparison rows are unchanged.

[Deployment copies](deployments.json) took 17,432 bytes, up from 17,000.
Proposal operations took 1,548, 172 and 251 CU. The smallest packed peer
was 18,920 bytes. The [paired r2 copy](pinocchio-pair-packed.json) used
19,496 bytes. All 57 other records in the existing deployment grid
matched the previous captures.

## Cases that distinguish the formats

- [Twelve numbers](nonces.json) and [their packed runs](packed-nonces.json)
  include 65,535, 65,536, the u32 boundary, 2⁶³ and u64::MAX.
  The largest number still refuses creation with arithmetic overflow.
  Every successful number kept its previous address and bump.
- [Amount cases](amounts.json) and [packed cases](packed-amounts.json)
  cross both cutoffs independently. Zero is refused. A maximum amount
  with one lamport already spent still fails with arithmetic overflow.
  The VM tests check payer rent, payment, recipient, spent amount and
  unchanged balances after rejection.
- The [VM suite](../../bench/framework-comparison/verifier/tests/treasury_fixture_sbf.rs)
  flips every fingerprint bit, tests malformed lengths and rejects a
  corrupt source header before creation. It also covers 255 successful
  approval counts, repeat voters, member roles and denial paths.
  The [host tests](../../tests/seed_pair.rs) cover 36 input pairs, client
  offsets, exact comparisons, borrow conflicts and tail isolation.
- The [runtime proof](../../crates/hopper-runtime/src/layout.rs) checks
  that encoding and decoding recover both arbitrary u64 words. The
  [verification record](verification.json) separates completed tests,
  ignored cases and the completed proofs. The [test record](../seed-boundary-2026-12-16/README.md#checks-on-the-retained-source)
  includes the initial Windows failure and the full rerun.

## A second program checks the signature

The [CPI variant](observer.patch) increments the treasury counter, then
calls the unmodified [checked hello](../../bench/framework-comparison/programs/hello/hopper/src/lib.rs)
with the proposal as its sole signer. The outer transaction never supplies
that signature. The receiver requires it. A direct unsigned call with
the same proposal returned `MissingRequiredSignature`.

[All three tests](observer.json) passed on each of two pairs of programs,
first the compiler images, then a caller with compact headers and folded
returns against the packed receiver. Every successful case kept the
original PDA and bump. The highest successful number was u64::MAX − 1.
These programs run locally on Mollusk. The extra account and CPI are
confined to the test variant and excluded from all comparison rows.
An application upgrade with a live subscriber is a separate test.

Apply `observer.patch` to a scratch copy of the retained sources,
rebuild treasury and point `HOPPER_TREASURY_FIXTURE_SBF` at that ELF.
Set `HOPPER_HELLO_SBF` to the checked macro hello. Run
`cargo test --locked -p hopper-framework-verifier --test treasury_fixture_sbf proposal_ -- --ignored --nocapture --test-threads=1`.

## Prior art and comparison scope

The [pinned fixtures](https://github.com/pina-rs/pina/tree/565bfc4e43bc8714601a31ea748a5f4c18e58ca9/benchmarks/framework-comparison/programs/treasury)
store four addresses, two words and four control bytes. The [Pinocchio
interface](https://github.com/anza-xyz/pinocchio/blob/main/README.md)
permits program-specific byte layouts. [Pina's zero-copy design](https://github.com/pina-rs/pina/blob/565bfc4e43bc8714601a31ea748a5f4c18e58ca9/docs/src/adrs/0002-zero-copy-account-model.md)
and [Quasar's fixed account derive](https://github.com/blueshift-gg/quasar/blob/b0de7db4cd271654a2dcf78807dd865e98e0b339/derive/src/account/fixed.rs)
also make physical widths a program choice. The [r2 variant](pinocchio-pair.patch)
applies the same range checks and wide fallback to the [permission
control](../member-storage-2026-12-15/pinocchio-permissions.patch).
It preserves the full PDA input, owner checks and re-derivations.

Outside Solana, [Cap’n Proto](https://capnproto.org/encoding.html)
uses default values and packed word transport. [rkyv niches](https://docs.rs/rkyv/latest/rkyv/with/struct.Niche.html)
need a spare representation. Both u64 words here need their entire range.
[Arrow binary views](https://arrow.apache.org/docs/format/Columnar.html#variable-size-binary-view-layout)
distinguish short and long values. Hopper can choose once because neither
word changes. One account length and its authenticated fingerprint select
the two widths together. No spill account, dictionary, extra writable
key or variable-length scan is needed. These comparisons establish
precedents for parts of the design. They do not establish global novelty.

The [peer inventory](../agave-4.5-2026-12-14/README.md) records which
fixtures can run this flow. Typhoon has a hello row. Star Frame, Steel
and Zeropod lack equivalent measured fixtures in this comparison.

## Reproduction

Use the [recorded source hashes and tools](verification.json), the locked
workspace and the Pina checkout at `565bfc4e43bc8714601a31ea748a5f4c18e58ca9`.
The base commit alone omits working tree changes. The compiler was
`cargo-build-sbf` 4.6.0 with platform-tools v1.57, Rust 1.99.1, sBPF v3,
fat LTO, one codegen unit, opt-level 3 and release overflow checks off.
Mollusk 0.18.1 used Agave 4.5.0. All rent rows use 2,575 lamports per
byte and the runtime's 128-byte overhead.

```sh
a=audit/account-tail-2026-12-15
python scripts/bench-framework-comparison.py --peer-checkout "$PINA" --out target/pair
cargo test --locked -p hopper-lang --features proc-macros --test seed_pair
cargo test --locked -p hopper-derive --lib pair_needs
export HOPPER_TREASURY_FIXTURE_SBF="$PWD/target/pair/grid/treasury/hopper/treasury_hopper.so"
cargo test --locked -p hopper-framework-verifier --test treasury_fixture_sbf -- --ignored --skip held_transfer_reduces --skip compare_member_permissions
cargo kani -p hopper-runtime --harness seed_pair_preserves_both_words
python "$a/check.py"
```

To run the member differential, apply [member-control.patch](member-control.patch)
to a separate copy of this tree, build treasury again and set
`HOPPER_MEMBER_CONTROL_SBF` to that ELF. Run `compare_member_permissions`
with both ELF paths. The historical held-transfer comparison targets an
older layout. Use the [previous controls](../gate-calls-2026-12-15/README.md)
for that baseline.

For intermediate runs reverse [retained.patch](retained.patch) in a
scratch checkout and apply the selected variant patch. Use a different
output directory and `--allow-regression` to record trial data.
The [extra fixture instructions](../member-storage-2026-12-15/README.md#reproduction)
pin the additional source and lock hashes. Apply the r2 permission patch
first, then the pair patch to that program. Rebuild with the same compiler
profile and replay the arguments in [the observation](pinocchio-pair.json).
The [deployment procedure](../gate-calls-2026-12-15/README.md) checks loaded
bytes against a fresh unstripped link before using write checker relocations.
All measurements are local. The independent developer trial is still open.
