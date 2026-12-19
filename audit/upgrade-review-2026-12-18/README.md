# Program ports and account growth

December 18, 2026 in Chicago · [Per-program scorecard](scorecard.md) · [Pins and tests](verification.json)

## Measured programs

The five full comparisons used the same Pina checkout, Agave 4.5.0,
Mollusk 0.18.1, `cargo-build-sbf` 4.6.0, platform-tools v1.57 and sBPF v3.
All 28 ELF hashes, CU, account sizes and observed rent balances match the
[December 17 flows](../revision-clients-2026-12-17/flows.json). The workspace
lockfile changed for the CLI. The comparison checks that change on Hopper's
four build rows and checks the peer lock hashes against the previous run.
All five timestamps are December 19 in UTC. The measured tree included
uncommitted changes, so the [source hashes](verification.json) supplement
the base commit. Peer versions were held fixed for this regression test.

The managed programs lead or tie on **16 of 17 CU rows**, **three of four
ELF sizes** and **all five account sizes** against the recorded peers.
The [managed replay](../revision-snapshots-2026-12-17/report.json)
uses the same handlers. The extra peer controls, including r2, come from
the [earlier comparison](../header-review-2026-12-16/scorecard.md).
Hopper hello costs 112 CU and 736 bytes. The checked r2 control costs
120 CU and 1,008 bytes. Its log-only counterpart costs 105 CU and 592 bytes.

## Direct translation

The [four generated programs](ports.json) use the original Pinocchio ABI
and the original verifier arguments. All 17 accepted calls succeeded.
The counter port saves 64 program bytes and 2 CU on increment. It adds
7 CU on creation. Vault and treasury grow by 656 and 4,448 bytes.
The 13 [counter refusals](refusals.json) matched errors and left both
programs' accounts unchanged. The other three programs have accepted
flow coverage here. Matching errors on arbitrary ports remains unverified.

The [compile sweep](compilation.json) records the original and generated
file hashes, including local-only test cases. No external source is vendored.

| Source | Compiled | Stopped for review |
|---|---:|---:|
| Pina comparison programs across four frameworks | 13 | 0 |
| Anchor examples | 4 | 0 |
| Quasar examples | 5 | 0 |
| Local scratch cases | 20 | 1 |
| New project templates | 5 | 0 |

1. The first sweep built 42 of 48. Five starters were in a directory
   beneath an unrelated Cargo workspace. Asking Cargo to resolve membership
   preserved declared members and isolated rejected starters. That brought
   the total to 47.
2. The remaining failure passed a flattened group to a helper. The
   translator can now narrow a private reader to its one borrowed layout
   when all references agree. The enclosing signer and relationship
   checks still run. All 48 built at this stage.
3. The unsafe map identified three places where the port inserted
   unchecked operations. The port now copies the owner for a borrowed
   read and requires an explicit review before assigning the account.
   The local relay case now stops in `grow` with the diagnostic and
   Rust's unsafe-call error. The other 47 build. Treasury reports an unused
   bump and a scratch case reports an unnecessary `mut`.

The [entry point test](guard_check.py) ports an interface-token reader
with an empty handler. [Host execution](guards.rs) accepts initialized
legacy and frozen extended accounts. It rejects a missing signer, foreign
owner, truncated data, malformed option tags, invalid state, extension
padding and wrong account type. An unsupported mint extension rule
stops compilation and names `Read.mint` in the source and `PORTING.md`.
The runtime's differential test also compares base acceptance to
`StateWithExtensions::unpack` over lengths 0 through 356 and mutated bytes.
Extension policies still belong to the application.

## Account growth and snapshots

The [growth tests](../../tests/layout_revisions.rs) cover 41, 43 and 51
bytes. A paid write moves the tag and charges only the added rent.
Corrupt tags and seeds, missing signatures, wrong owners, read-only
accounts and underfunded growth leave the payer and state unchanged.
The account length selects an append-only revision. The original
fingerprint and layout lock cover the first revision. They cannot
distinguish two equal-width interpretations of later fields. The
[compile-fail case](../../tests/compile_fail/tag0_realloc.rs) checks that
a direct reallocation cannot leave the old tag in the middle of an account.

The [shared counter replay](../revision-snapshots-2026-12-17/shared.json)
kept the 9-byte account and its 352,775 lamports. A single 8-byte record
costs 350,200 lamports for the revision. Against the 10-byte peer, total
rent breaks even at 136 instances. The upgrade used 444 CU, the read
439 CU and the subsequent increment 548 CU. The original increment used
320 CU. The upgrade program was 8,096 bytes, compared with the original
3,128 bytes.

The seven [shared-revision readers](../revision-snapshots-2026-12-17/README.md)
replayed 29 oracle vectors each and rejected a cross-slot read. They
decode the shared revision protocol. They do not decode appended fields.

### Transfer sources

A host test sent one lamport to a 41-byte account and grew it to 51
bytes. The host accepted a signer with one byte of data. Agave 4.5.0
rejects that input in `transfer_verified`. The shared host emulator now
rejects a data-bearing source with `InvalidArgument` and a nonzero
debit from a foreign owner with `IncorrectProgramId`. The second error
is Hopper's local representation of a refused debit. See Solana's
[account modification rules](https://solana.com/developers/docs/core/accounts/modification-rules).

The [regression test](../../tests/layout_revisions.rs) checks both errors
at all three lengths. Neither balance changes and the account retains its
original bytes. Twenty runtime tests initially used synthetic transfer
sources with data. The fixtures now give the payer an empty System
account and keep recipient and authority data. The write-policy, borrow,
nonce, alias and account order assertions still run. This change applies
to host emulation. The program on chain uses the System Program.

## Checks on the working tree

| Check | Result |
|---|---|
| Workspace targets including the 66 compile cases | 3,809 passed, 156 ignored |
| Doc tests | 17 passed, 305 ignored |
| CLI | 448 passed |
| Runtime with legacy token instructions | 590 passed |
| Miri | 47 facade tests and 5 runtime tests passed |
| Miri with Tree Borrows | 37 passed |
| Runtime Kani | 23 of 23 passed |
| Native Kani | 3 rent proofs and 23 distinct single-account proofs passed. Partial coverage |
| Bounded fuzz smoke tests | 5 targets, 62,338,692 total executions |
| Format, Clippy with warnings denied, safety comments | Passed |
| Unsafe map and public API lock | 1,104 sites and 28 packages verified |

The suites overlap. A concurrent build invalidated the cached dependencies
of the signer-tail tests under Tree Borrows. The other 32 passed, then the
five signer-tail tests passed separately on the same source.

Two edits followed the last grid. One tried the newest revision length
first. The other made `INIT_SPACE` include all appended fields on creation.
The length edit passed 590 runtime tests, 32 growth and revision tests
and the Kani proof for allowed lengths. With both edits, all 364 derive
tests, the 32 growth and revision tests and 14 Tree Borrows tests passed.
[Build pins](verification.json) give the measured sources under
`sourceSha256LF` and the three later files under `afterGridSha256LF`.
The earlier CU and ELF figures are not measurements of these two edits.

The final workspace, comparison, Miri and runtime
Kani runs include the host transfer correction and the specialized paid
setter. The managed upgrade replay and source ports used the preceding
build, with the same revision lengths and descriptor checks. The managed
programs do not use the appended-field setter. The fuzz runs also predate
the correction. [Source hashes](verification.json) distinguish the runs.

The 32 focused growth and revision tests check which lengths the core loader
and manifest descriptor accept and where the original bump is read after
growth. A direct `realloc` on a headerless layout produced the expected
compile error in the workspace run.

Miri's leak check found that the multisig test kept eight account headers
and their views for the process lifetime. The shared fixture now owns the
headers in the test scope. Both token tests, both transfer tests and the
resolver test passed with leak detection enabled. The guide replay compiled the
upgrade snippets after the growth examples moved to their own section. Concurrent Rust builds ran out of memory during the first pass.
A descriptor test then changed during compilation. Both the descriptor suite
and the full workspace passed on a fresh run. The comparison also refused one
capture while the checkout changed. Those numbers are excluded.

The single-account batch finished 14 proofs in 360 seconds. Nine separate
runs passed, including the interrupted case and all cases at instruction
length eight. A symbolic frame ended with CBMC status 6. A selector over
81 constant frames exhausted the 3,400,000 KiB memory limit. Neither
experiment changed the proof sources. The [previous native report](../revision-snapshots-2026-12-17/README.md)
covers other groups separately. The full native suite, unbounded fuzzing
and a new network deployment are outside these results. The
[independent developer trial](../../bench/anchor-idl/observer/README.md)
remains open. Compile success supplies no participant timing or completion
rate.

### December 19 source check

The runtime again checks the original length first. Its `layout.rs` matches
the measured grid. `INIT_SPACE` still includes appended fields. The derive
now rejects appended names that collide with a stored seed, bump, final
tag or generated constant. All 365 derive tests, 590 runtime tests with
legacy token instructions and 43 layout and client tests passed. The
source check uses `checkoutSha256LF` for files that changed since those
earlier runs. The performance figures still refer to the measured builds.

## Reproduction

Use a CLI built with `cargo build --locked -p hopper-cli`. Set `CLI` to its
absolute path, `PEER` to the pinned Pina checkout and `OUT` to a scratch
directory outside the repository. The port replay needs the pinned Cargo
dependencies cached for its offline checks. The checkout path is embedded
in generated local dependency manifests. Source, lock and ELF checks are
independent of that path. Use a fresh output directory for each run.

```sh
A=audit/upgrade-review-2026-12-18
python scripts/bench-framework-comparison.py --peer-checkout "$PEER" --out "$OUT/grid"
python "$A/check.py" --sources --grid "$OUT/grid" --managed "$OUT/managed" --peer-checkout "$PEER"
python "$A/guard_check.py" "$CLI" "$OUT/guards"
python "$A/replay_ports.py" --cli "$CLI" --peer-checkout "$PEER" --out "$OUT/ports" --grid "$OUT/grid"
```

The scratch programs are private. The public replay rebuilds the four
Pinocchio ports and all five templates, runs the original peer observer
and compares counter refusals. It does not need the scratch cases.
