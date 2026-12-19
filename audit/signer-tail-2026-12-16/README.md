# Headerless vault migrations, December 16, 2026

A funded vault gained an eight-byte layout ID, a revision, a signing
bump and a checked field. Its address, balance, deposit count and
49-byte allocation survived both changes. The measured rent-exempt
minimum stayed at 455,775 lamports. The key that made this possible was
already present twice, as a stored PDA seed and as a signing account.

The [runtime](../../crates/hopper-runtime/src/migrate/signer_tail.rs)
and [usage guide](../../docs/WRITING_HOPPER_PROGRAMS.md#upgrading-a-headerless-account)
cover one fixed seed followed by one signing address. The conversion is
explicit. The signer must be present on every subsequent on-chain read and
write. The ordinary stored-key vault still deposits more cheaply.

## What distinguishes the writers

| Bytes | Existing vault | Adopted revision 1 | Revision 2 |
|---|---|---|---|
| 0–15 | Balance, deposits | Unchanged | Unchanged |
| 16–38 | First 23 authority bytes | Zero reserve | Tier, 22 zero bytes |
| 39–46 | Next eight authority bytes | `40bddebdd2342f6e` | `2cd51dc3bd8864bf` |
| 47 | Last authority byte | Bump 254 | Bump 254 |
| 48 | Tag `80` | Revision `c1` | Revision `c2` |

The [same-tag control](../layout-lock-2026-12-16/README.md) renamed
`deposits` to `rewards` and kept the same final byte. Both adoption
programs accepted the original account. This is the point where the
operator needs evidence of the actual writer. The program cannot recover
that history from the legacy bytes. Adopt new accounts during creation.
Do not expose a choice of source types to the caller.

After adoption, the renamed program wrote `c09e550c732ae0f0`. Only
the eight ID bytes differed. Both programs rejected the other's account
on migration and accepted their own. We flipped each of the 64 bits in
revision one before migration and in revision two before reading. All
128 mutations were refused. Further checks included replay, wrong
authority, damaged padding, bump and revision, a failing field rule,
a failed CPI and an attempted legacy deposit. Each of the two probe
runs checked 144 refusals and compared returned accounts to their inputs.

## Design and prior work

The [Pinocchio](https://github.com/pina-rs/pina/blob/565bfc4e43bc8714601a31ea748a5f4c18e58ca9/benchmarks/framework-comparison/programs/vault/pinocchio/src/lib.rs),
[Pina](https://github.com/pina-rs/pina/blob/565bfc4e43bc8714601a31ea748a5f4c18e58ca9/benchmarks/framework-comparison/programs/vault/pina/src/lib.rs)
and [Quasar](https://github.com/pina-rs/pina/blob/565bfc4e43bc8714601a31ea748a5f4c18e58ca9/benchmarks/framework-comparison/programs/vault/quasar/src/lib.rs)
fixtures keep an authority in the account. [Quasar's account validation](https://quasar-lang.com/docs/core-concepts/accounts-and-validation)
and [Pinocchio's AccountView](https://docs.rs/pinocchio/latest/pinocchio/struct.AccountView.html)
separate checks on accounts from access to their bytes. Anchor provides
[typed migration](https://www.anchor-lang.com/docs/references/account-types)
and [zero-copy loading](https://www.anchor-lang.com/docs/features/zero-copy).
These references guided the choice to verify the old account before
running a transform and to keep the borrow live through the change.

Three ways of making room were considered.

- A tag could index a dictionary of full IDs, as in [Arrow dictionary encoding](https://arrow.apache.org/docs/format/Columnar.html#dictionary-encoded-layout).
  On Solana the dictionary would need an independent trust anchor and
  either account access or an enforceable rule against reusing entries.
- A fixed reserve would support field growth. [FlatBuffers evolution](https://flatbuffers.dev/evolution/)
  illustrates why offsets, field identities and defaults must remain
  meaningful. A reserve added at creation would raise the starting rent.
  An overlay on an unrestricted counter would have the
  [existing ambiguity](../layout-identity-2026-12-15/README.md).
- A public key already supplied as a signer can be revalidated using
  [Solana's PDA derivation](https://solana.com/docs/core/pda/pda-derivation).
  Adoption checks the stored key, ownership, signature, PDA including
  curve rejection and bump policy before reclaiming the copy. Subsequent
  loads check the stored ID, revision, reserve, bump and the PDA hash.
  The immutable trailer stays outside the value given to the transform.

The third option leaves byte zero available for the first application
field. The checks on the stored representation and the checks on the
external key are separate, much like the distinction between [rkyv
archive validation](https://docs.rs/rkyv/0.8.18/rkyv/validation/index.html)
and application rules. This review supports the design choice. It does
not establish priority over other implementations.

## Measurement cycles

| Dispatcher and reserve check | Probe ELF bytes | Adopt CU | Migrate CU | Read CU | Deposit CU |
|---|---:|---:|---:|---:|---:|
| [Raw, byte loop](initial.json) | 7,712 | 1,628 | 365 | 324 | 1,534 |
| [Raw, overlapping words](replay.json) | 7,168 | 1,628 | 325 | 260 | 1,467 |
| [Program macro, overlapping words](generated.json) | 6,264 | 1,607 | 273 | 239 | 1,420 |

The [first trial](bytewise.patch) used Mollusk's default rent setting,
which funded 1,231,920 lamports. It ran 142 refusals. The next two
runs supplied the same 2,575 lamports per byte as the comparison and
added the two renamed-writer refusals. The original deposit measured
1,230 CU in all three. The probes expose adoption, migration, a checked
read and deposit. Their ELFs are not full vault comparisons.

The word check reads every complete eight-byte range and ends with an
eight-byte load aligned to the end. Overlap avoids a byte loop on the
22- and 23-byte reserves. Kani verified equality with an independent
byte-by-byte check for every length through 24 and arbitrary contents.
Host tests also changed every byte individually for lengths through 128.

## Full vault lifecycle

The [five-instruction vault](vault.rs) keeps selectors 0–3 for
initialization, deposit, withdrawal and close. Selector 4 adopts a funded
legacy account and advances it to revision two in one instruction.
Initialization performs both steps for a new account. The
[lifecycle verifier](lifecycle.rs) ran both paths and compared balances,
account lengths, destination keys and refunds in [Mollusk](lifecycle.json).

| Build | ELF bytes | Initialize CU | Upgrade CU | Deposit CU | Withdraw CU | Close CU | Account bytes / rent |
|---|---:|---:|---:|---:|---:|---:|---|
| Ordinary stored key | 5,928 | 1,352 | — | 1,230 | 81 | 104 | 49 / 455,775 |
| Full ID and signed upgrades | 11,096 | 3,248 | 1,913 | 1,420 | 272 | 314 | 49 / 455,775 |
| Best peer per column | 5,992 | 1,364 | — | 1,443 | 272 | 254 | 50 / 458,350 |

The peer cells are individual minima from the [per-peer scorecard](../header-review-2026-12-16/scorecard.md).
The upgrade build still beats the best peer deposit and ties withdrawal.
It loses on ELF size, initialization and close. Keep it opt-in. These
figures are a cost comparison across different contracts. The peers and
the ordinary Hopper vault do not expose the extra migration instruction.

The new and migrated flows each refused 200 calls, including all 64 ID
bit changes separately on deposit, withdrawal and close. A failed call
had to return both accounts unchanged. Each successful flow returned
1,000,000,000 lamports to the authority after close. The migration used
the same public key in two local Mollusk instances. This tests a real
account state transition across compiled readers. It does not exercise a
loader upgrade, external caller or subscriber.

## Coverage and limits

- The [comparison](verification.json) matched the [original results](../header-forms-2026-12-16/results.json)
  across 28 rebuilt entries and ten local rows, including ELF hashes, CU
  and rent. The [full scorecard](../header-review-2026-12-16/scorecard.md)
  includes 21 earlier peer rows. The [packed results](../header-review-2026-12-16/packed.md)
  are retained by source hash. The grid stays at 16/17 CU, 3/4 ELF and
  5/5 account-size leads or ties. The one checked hello still costs
  112 CU against 105 for log-only r2 and 120 for checked r2.
- The locked workspace passed 3,681 tests including trybuild, with 156
  ignored. Doctests passed 17 with 304 ignored. Both strict Clippy runs
  and nine comparison-driver tests passed. The unsafe map verified 1,096
  sites. The safety-comment check covered 407 files in 29 public packages.
  Miri passed 15 selected tests
  with its default model and the five migration tests with Tree Borrows.
- The [proof list](proofs.json) covers 19 runtime harnesses, 22 direct
  native entry points and 91 scanner cases. The native batches run with unrelated proof entry
  points excluded in a scratch copy. Other native proof families remain
  open. The earlier full link exceeded WSL memory.
- The wrapper has a separate Rust decoder. Existing generated clients,
  automatic layout locks and CLI identification do not infer its trailer.
  A nine-byte bound counter has no duplicate signer key. Treasury
  operations can omit the admin, and member and proposal layouts have
  multiple variable seeds. None is silently converted.

## Reproduce

Use fresh output directories outside the repository, the
[pinned Pina checkout](verification.json) and the same build tools.
The [replay](replay.py) makes a copy, builds the unmodified control,
checks its hash, then builds the requested program in the copy.
The first two commands run the final word check with each dispatcher.
The third runs the complete vault. The [byte-loop patch](bytewise.patch)
shows the original predicate in the new helper, keeping the tests and
proof intact. The first measurement used that predicate inline.
The patch records the December 16 source. To try it on the current
tree, change the context line `fn reserved_zero` to `pub(super) fn reserved_zero` in a copy of the patch.
The replay commands use the checked-in helper directly.

```sh
python audit/signer-tail-2026-12-16/replay.py --out "$RAW"
python audit/signer-tail-2026-12-16/replay.py --generated --out "$MACRO"
python audit/signer-tail-2026-12-16/replay.py --lifecycle --out "$FULL"
cargo test --locked -p hopper-lang --features proc-macros --test signer_tail --test headerless_layouts
cargo +nightly miri test --locked -p hopper-lang --features proc-macros --test signer_tail --test headerless_layouts
MIRIFLAGS=-Zmiri-tree-borrows cargo +nightly miri test --locked -p hopper-lang --features proc-macros --test signer_tail
cargo kani -p hopper-runtime
python audit/signer-tail-2026-12-16/native.py --out "$PROOFS"
python scripts/bench-framework-comparison.py --peer-checkout "$PINA" --out "$GRID"
python audit/header-review-2026-12-16/check.py --run "$GRID"
```
