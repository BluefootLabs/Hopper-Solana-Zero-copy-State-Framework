# Managed PDA origins and signed vault upgrades

December 16, 2026. [Managed scorecard](scorecard.md) · [Ordinary compiler scorecard](../header-review-2026-12-16/scorecard.md) · [Managed results](report.json) · [Checks](verification.json) · [Replay](replay.py)

## Selection and creation

The [managed import](../../docs/WRITING_HOPPER_PROGRAMS.md#managed-layouts-for-new-pdas)
is scoped to the declarations that use it. There is no Cargo feature to
unify across dependent programs. Existing declarations, explicit storage
forms and the ordinary fixtures are unchanged. The three measured programs
use the same handlers. Counter no longer names a storage form or writes
the ID-bearing seed itself. The other accounts retain their declared seeds.
The proposal still declares its immutable number and amount pair.

The first word of a new stored-key PDA includes the eight-byte layout ID.
The ID uses a distinct domain and the original seed recipe, including its
fixed words, offsets, sizes and bump policy. Computing the ID over the
expanded word would be circular. The System Program checks the expanded
word when creating the PDA. The counter already used an address-bound
word. **Managed stored-key addresses differ from earlier addresses.**
Use the ordinary macros to keep deployed declarations unchanged.

Replaying the original 0.7 variant with one tagged layout and a different
writer demonstrated [the ambiguity of identical bytes](../layout-lock-2026-12-16/README.md).
The [layout lock](../../crates/hopper-macros-proc/src/program/layout_lock.rs)
checks a saved manifest before deployment. A separate runtime check now
reconstructs an address from stored seeds without requiring the original
seed accounts to be passed again.

| Program | Ordinary ELF | Managed ELF | Smallest measured peer | Managed CU in instruction order |
|---|---:|---:|---:|---|
| Counter | 3,128 | 3,128 | 3,200 | 1,444 / 320 |
| Vault | 5,928 | 5,936 | 5,992 | 1,352 / 1,230 / 81 / 104 |
| Treasury | 17,416 | 17,440 | 19,728 | 1,385 / 69 / 58 / 1,214 / 1,446 / 113 / 1,542 / 167 / 230 / 167 |

| Account | Managed bytes | Rent-exempt lamports | Smallest measured peer bytes |
|---|---:|---:|---:|
| Counter | 9 | 352,775 | 10 |
| Vault | 49 | 455,775 | 50 |
| Treasury | 84 | 545,900 | 85 |
| Member | 82 | 540,750 | 83 |
| Proposal, short | 137 | 682,375 | 138 |

The 16 instruction costs, allocations and rent match the ordinary runs.
The comparison driver rebuilt 28 grid ELFs and ten local variants. The
other 21 entries in the per-peer tables are retained measurements. The
ordinary rows reproduced their saved binaries, CU and account costs.
The first capture stopped when the working tree changed. Its results
were discarded and the driver ran again.
The extra eight ELF bytes per stored-key layout were retained under the
program-size budget. There is no account for a registry. The client
needs the revised recipe. A static recipe cannot express the proposal's
seed from the treasury nonce. The replay checks its constant in the
compiled program and uses the original nonce in the observer. Wide and
short proposals sign with all eight bytes of the number. Their address
uses the same family ID, with width distinguished by the length and tag.

## What a reader can prove

Ordinary stored-key loads check the existing owner, length, tag, borrow,
write permissions and declared constraints. They have no extra hash.
They do **not** distinguish every pair of historical writers. The caller
can request the stronger check at a trust boundary using
[`verify_origin`](../../crates/hopper-runtime/src/layout/origin.rs).
It requires the expected owner program, layout and original bump. It
verifies a PDA under those inputs, including curve rejection and canonical
bump policy where required. It does not authenticate arbitrary field
values or grant the caller authority. A program capable of rewriting
its own accounts is still trusted.

The [inspection probe](inspect.rs) uses two declarations of the same
49-byte vault. Changing `deposits` to `total_deposits` changes
`2d8fa090615c3a68` to `2dd08ab1a80c4f51`. Both end in the same account
tag, `ad`. The [test](check.rs) uses the identical data at two addresses,
with a single read-only account and no signer. It tests both reader
directions, changes every ID bit in the seed separately, and checks
owner, stored-key, tag, truncation, growth and zero-bump failures.
The standalone two-reader ELF measured 2,312 bytes. The original reader
cost 1,599 CU on the successful call. All 72 invalid cases were refused
without changing the account. The second address is a test input built
with the alternate writer's PDA recipe, using the real vault's data.
This is a separate proof instruction, outside the normal deposit path.

## One transition at the same address

The [previous experiment](../signer-tail-2026-12-16/README.md) adopted a
key and then ran a second migration. The controls below both start with
a **managed** creation word and use the same destination layout. The
[direct transition](../../crates/hopper-runtime/src/migrate/signer_tail.rs)
checks the original writer, signer, key, PDA and bump under one mutable
borrow. It validates the transformation before writing the new body and
trailer. It never exposes an intermediate revision.

| Five-instruction vault | ELF bytes | Init CU | Upgrade CU | Deposit CU | Withdraw CU | Close CU |
|---|---:|---:|---:|---:|---:|---:|
| Adopt, then migrate | 11,104 | 3,247 | 1,912 | 1,420 | 272 | 314 |
| Direct | 9,864 | 3,004 | 1,667 | 1,420 | 272 | 314 |

The [lifecycle test](../signer-tail-2026-12-16/lifecycle.rs) ran fresh
initialization and an upgrade after a funded deposit. Both paths kept
the 49-byte allocation and the 455,775-lamport minimum. The upgraded
vault stores a checked tier, full destination ID, bump and revision.
Each build rejected 200 invalid calls on each path. Both paths returned
the full balance to the authority at close. These were local Mollusk
programs at the same ID, without a loader transaction.

A signed upgrade replaces a duplicate authority with the new trailer.
Every later operation needs the signer and the signed decoder. The
five-instruction ELF still exceeds the four-instruction peer, and
initialization and close still cost more. It is excluded from the
ordinary scorecard. There is no general in-place conversion for a
nine-byte counter or for multiple unavailable keys. Existing unbound
vaults still require trusted writer history for adoption.

## Alternatives and sources

The local lab's managed declaration experiment supplied the selection
rules and client tests. Its feature could change another crate's account
format through feature unification. Its append-only revision experiment
can distinguish longer layouts but increases rent, and equal-length
writers still need an identity. The original layout lock stays useful
for builds. Binding the first seed gives on-chain readers an independent
check without adding data bytes. The first integrated build caught
a missing static seed in client output. Another build treated a treasury
role that omitted seeds as a second layout. Regression tests cover both. A caller's constant named `WORD` also
shares no binding with the generated code. Two
[compile checks](diagnostics.json) exercise the missing counter seed and
the mismatch between the deployed vault manifest and the new PDA recipe.

- [FlatBuffers evolution](https://flatbuffers.dev/evolution/) and
  [Cap'n Proto encoding](https://capnproto.org/encoding.html) describe
  compatible growth. [Avro single-object encoding](https://avro.apache.org/docs/1.12.0/specification/#single-object-encoding)
  carries a schema fingerprint with each record. [rkyv validation](https://rkyv.org/validation.html)
  describes validation before archived access.
- [Solana's derivation rules](https://solana.com/docs/core/pda/pda-derivation)
  give the address and bump checks. The pinned fixtures for
  [Pinocchio](https://github.com/pina-rs/pina/blob/565bfc4e43bc8714601a31ea748a5f4c18e58ca9/benchmarks/framework-comparison/programs/vault/pinocchio/src/lib.rs),
  [Pina](https://github.com/pina-rs/pina/blob/565bfc4e43bc8714601a31ea748a5f4c18e58ca9/benchmarks/framework-comparison/programs/vault/pina/src/lib.rs),
  [Quasar](https://github.com/pina-rs/pina/blob/565bfc4e43bc8714601a31ea748a5f4c18e58ca9/benchmarks/framework-comparison/programs/vault/quasar/src/lib.rs)
  and [Anchor](https://github.com/pina-rs/pina/blob/565bfc4e43bc8714601a31ea748a5f4c18e58ca9/benchmarks/framework-comparison/programs/vault/anchor_v2/src/lib.rs)
  retain the authority. [Pinocchio borrow tracking](https://docs.rs/pinocchio/latest/pinocchio/struct.AccountView.html),
  [Quasar validation](https://quasar-lang.com/docs/core-concepts/accounts-and-validation)
  and [Anchor account types](https://www.anchor-lang.com/docs/references/account-types)
  informed the comparison. These sources do not establish a priority claim.

## Verification

The locked Windows workspace passed 3,688 tests including trybuild and 17
doctests. The two runs ignored 156 and 304 tests respectively. The
first run exposed a public-guide test failure. The upgrade example
now uses a typed context. Strict workspace Clippy and formatting passed.
The unsafe map verified 1,096 sites. The safety-comment check covered
409 files across 29 public packages. The public API check passed for
28 packages after refreshing six locks
for the additive changes in this checkout.

In Ubuntu, Miri passed 22 tests under its default model and 12 under
Tree Borrows. Kani passed all 20 runtime harnesses, including preservation
of both inputs when composing a maximum-width first seed. This does not
complete the separate native proof families. All five existing fuzz
targets passed bounded smoke runs. They do not cover every managed
transition. The [host tests](../../tests/managed_layouts.rs) cover the
mixed seed roles, held borrow, colliding IDs at the tag, both proposal
widths and transform rollback.

## Reproduce

Base `039d5e5ec0c332e415447e05a3d932db524f7f11` plus the recorded local
changes. Agave 4.5.0, Mollusk 0.18.1, cargo-build-sbf 4.6.0, platform-tools
v1.57, sBPF v3, fat LTO, one codegen unit and the pinned release profile.
Use a clean Pina checkout at `565bfc4e43bc8714601a31ea748a5f4c18e58ca9`.
Use fresh output directories and an absolute `HOST` target path for
the managed observer, separate from the ordinary one. Both use the
same profile. The proof and migration programs are separate ELF files.

```sh
python scripts/bench-framework-comparison.py --peer-checkout "$PINA" --out "$GRID"
python audit/header-review-2026-12-16/check.py --run "$GRID"
CARGO_TARGET_DIR="$HOST" python audit/managed-origin-2026-12-16/replay.py --peer-checkout "$PINA" --out "$OUT"
python audit/managed-origin-2026-12-16/check.py --source --grid "$GRID" --out "$OUT"
cargo test --locked -p hopper-lang --features proc-macros --test managed_layouts --test signer_tail --test layout_lock
```
