# Hopper branch and PR verification, December 8, 2026

PR 6 reduces the cost of a checked account write. The generated context hands the runtime evidence of checks already performed, so a handler can hold the account for mutation without repeating those checks. The counter and treasury improvements below use that implementation. The Go generator and source-scanner changes in this review are additional local work.

## Source under review

| GitHub head | Commit | Scope |
| --- | --- | --- |
| `main` | `cf7b1ba` | Baseline for the measurement report |
| `research/measurement-audit-2026-12-08` | `4912577` | PR 5, measurement report |
| `feat/held-init-and-perf` and `feat/prevalidated-state-mut-and-leaf-bind` | `ce2092f` | PR 6, identical heads |
| `perf/caller-cpi-scratch` | `86f4723` | Caller-owned scratch for forwarded cross-program calls |
| `perf/indexed-cpi-forwarding` | `e7ef184` | Builds on the caller-scratch branch |
| `feat/signed-intent-authorization` | `72f4fdc` | Signed-intent authorization |

Both open PRs showed 15 failed hosted checks. GitHub's job annotations for both said the account was locked for billing and the job never started. The local checks below cover named cases. [PR 5](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/pull/5) · [PR 6](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/pull/6)

Separate source snapshots passed 503 runtime unit tests on the caller-scratch branch and 513 on the indexed-forwarding branch. The signed-intent branch passed 13 runtime tests covering the signed message, verification and nonce behavior. These are host tests on their respective commits. The devnet deployment below covers the PR 6 counter.

The [corrected measurement note](../../research/measurement-audit-2026-12-08.md) distinguishes the two commits. Disassembly of the baseline hello binaries shows five decoded sBPF instructions on the successful raw path and thirteen on the macro path. The latter requires exactly one account.

## Independent sBPF measurements

The reviewed source was a separate checkout of `ce2092f2aeced2eb8d37f2fc285912117b5428cf`. Its checked-in benchmark records runtime commit `c1605e1`. The Windows builds used platform-tools v1.57, sBPF v3 and the release comparison profile with fat LTO. The host replays used Mollusk 0.15.1. [Pinned benchmark recipe and original results](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/ce2092f2aeced2eb8d37f2fc285912117b5428cf/bench/framework-comparison)

| Program | Executable bytes | Compute units |
| --- | ---: | --- |
| Macro hello | 824 | 113 |
| Default counter | 3,976 | Create 1,469, increment 340 |
| Canonical stored-seed counter | 4,208 | Create 3,131 at bump 250, increment 171 |
| Vault | 7,696 | Create 1,376, deposit 1,253, withdraw 96, close 136 |
| Treasury | 22,856 | Init 1,437, set guardian 86, set paused 75, deposit 1,237, add member 1,495, update member 132, create proposal 1,588, approve 188, execute 228, remove member 209 |

Five treasury tests and six vault tests passed, including state transitions and refusals. The treasury fits in 544 fewer bytes than Pina's published 23,400-byte fixture. Quasar's published default counter update is 338 CU. Its treasury pause and deposit are 65 and 1,217 CU. Pina's treasury initialization is 1,423 CU. Macro hello trails the rebuilt Pinocchio reference by 2 CU. The peer figures are dated reference measurements. [Comparison sources](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/ce2092f2aeced2eb8d37f2fc285912117b5428cf/BENCHMARKS.md)

On Linux, cargo-build-sbf 4.5.0 reproduced the published hello and both counter digests exactly. On Windows, cargo-build-sbf 4.4.0 produced the same five executable sizes and the same hello, vault and treasury bytes as Linux. The two Windows counters differed in bytes while reproducing the published CU counts. The Windows stored-seed counter is the artifact deployed below. [Digests and replay measurements](measurements.json)

## Public devnet

A generated Go client derived the canonical PDA and built both instructions. The Hopper CLI signed the transactions. At bump 255, initialization finalized at **1,483 CU** and increment finalized at **171 CU**. The returned 57-byte account decoded to the expected authority, bump and counts zero and one. The executable dumped before and after the run matched the local 4,208-byte build. The receipt records the ELF digest, deployment signature, slots and both finalized account snapshots. [Receipt](devnet.json) · [Initialize](https://explorer.solana.com/tx/5XdgttQwCqh4aNruFoECGzGnz5bxBziyGajmrbuTedWHkEUfcn6SpCG4Ux29Vnt3f3bBy9U1a1dFxQG2ubm8BzTU?cluster=devnet) · [Increment](https://explorer.solana.com/tx/4ZNhMKPe1oWzVyqW8hFwAN8yYgRx4FrwMRHP7CHznPyXDAFqc7Su921tcCGDKiymgN7Xg6YqwSFgCsLivvygw6pM?cluster=devnet)

## Local changes and checks

Go builders now take typed repeated account groups, derive constant group keys, apply each selected variant's signer requirement, enforce group bounds and append caller-supplied remaining accounts in manifest order. Generated return decoders enforce exact lengths and resolve scalar aliases. The CI fixtures generate Go from actual Rust programs and exercise both APIs. [Go client guide](../../docs/CLIENT_GENERATION.md) · [Account group tests](../../scripts/fixtures/group_accounts_test.go) · [Return value tests](../../scripts/fixtures/return_values_test.go)

Named choice accounts also accept a variant selector. For existing callers, an empty selector preserves the signer flag on the account row. An omitted optional account keeps the program-ID sentinel unsigned. Both the explicit and the resolved Go builders use this logic. [Choice account tests](../../scripts/fixtures/choice_accounts_test.go)

The rebuilt CLI generated 115 Go packages from 112 historical manifest inputs and three freshly exported Rust fixtures. Go 1.27.4 compiled all 115 packages and ran the five behavior tests in the three fixtures. Separately, 989 runtime, native and derive unit tests, 366 schema unit tests and 43 integration tests passed. Schema Clippy passed with warnings denied. The four developer benchmark tables matched the results JSON, and the website production build generated 65 pages.

PR 6 also changes the C client's PDA search. Both the previous generated header and the current header matched 152 SDK addresses and 500 curve cases. On this Windows host, GCC 13.2.0 with `-O2 -std=c11` ran three timed batches per header in alternating order. Median time fell from **43.579 to 5.981 microseconds per search**. Each batch ran 8,192 searches, made 16,393 attempts and returned digest `cef0c9dfa81f7ee0`. This measures off-chain client work. [Timing fixture](../../scripts/bench-client-pda.c) · [SDK vector check](../../scripts/check-c-derivation.c)

The unsafe-source inventory previously excluded almost the whole checkout when an ancestor directory was named `target`. Filtering paths relative to each crate restored coverage. Running the corrected scanner with `--require-clean` on the PR examined 385 Rust files in 29 public packages. The seven release-provenance tests passed. [Scanner and regression test](../../scripts/tests/test_release_provenance.py)

From the local workspace, run the integration fixtures with the feature used by CI. The CI step sets the output paths and then runs the corresponding Go tests.

```sh
cargo test --locked -p hopper-lang --features proc-macros --test account_groups_integration --test aliased_returns --test one_of_integration
cargo test --locked -p hopper-schema -p hopper-runtime -p hopper-native -p hopper-derive --lib
python scripts/tests/test_release_provenance.py
```

To repeat the pinned hello and counter comparison, use a checkout of PR 6 and run `python scripts/bench-framework-comparison.py --out <output-dir>` with its documented Solana build tools. To check the checkout's unsafe-source inventory using the corrected scanner, run `python scripts/check-unsafe-safety-comments.py --root <checkout> --require-clean` from the local workspace.

## What still distinguishes the framework

Agave still checks write conflicts by account public key. Jiminy's segment table addresses regions within a single account. These are different costs. Changing where a Rust view points can save copies, while allowing two transactions to proceed independently requires removing their shared writable account. Hopper's existing placement examples exercise the latter for rules that can be decided independently. A protocol that still writes a shared vault on every operation retains that conflict. [Agave account locks](https://github.com/anza-xyz/agave/blob/a949e797668070e5493bca693c5f1e9fced8b161/accounts-db/src/account_locks.rs) · [Jiminy segment table](https://github.com/QuarksBlueFoot/jiminy/blob/fbf8567d457c09f73ea65427f34c4e776ada1cd7/crates/jiminy-core/src/account/segment.rs) · [Hopper placement example](../../examples/hopper-once/README.md)

Anchor's account constraints, Quasar's accessors for remaining accounts and Pinocchio's native transfer builder are established patterns. Hopper's concrete DX improvement here is to carry the program's account order, variant signer flags and return wire types through the same manifest into compiled client code. Pina's comparison at its December 8 head still uses its named fixture revisions, including Quasar `5d6adbb`. A change to a repository head alone gives no new CU measurement. [Anchor](https://github.com/solana-foundation/anchor/blob/c0feeeef951119a027d8368a92ba041196a0a001/lang/derive/accounts/src/lib.rs) · [Quasar](https://github.com/blueshift-gg/quasar/blob/b0de7db4cd271654a2dcf78807dd865e98e0b339/lang/src/remaining.rs) · [Pinocchio](https://github.com/anza-xyz/pinocchio/blob/b45dd2a98e3437a42140bafd98b49b78c9e76305/programs/token/src/instructions/transfer.rs) · [Pina's comparison](https://github.com/pina-rs/pina/blob/c6976b68a322557bbb21a587ec390d85fc976b37/docs/src/framework-comparison.md)
