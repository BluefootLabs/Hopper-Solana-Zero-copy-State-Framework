# Account decoder parity, December 16, 2026

Two tests failed before the fix. The descriptor rejected a valid headerless
account whose first field started with zero. The schema, SDK and manager
accepted a zero signing bump when the final tag was intact, although the
program returned `InvalidSeeds`. A sweep of the packed nine-byte header
also exposed a comparison against the entire first byte instead of its
discriminator bits.

The fix uses the layout information Hopper already emits. Adding another
wire byte would raise rent. Repeating the decision in each client would
leave seven copies to maintain. The descriptor now carries a decoder flag
for `keep_bump` and the generators use the reserved field in the manifest.
The flag stays out of registry entries and advertised fingerprints.

| What the reader sees | Required check |
|---|---|
| Address-bound `tag0` | Exact length. The application owns byte zero. Check the PDA separately. |
| Stored seeds | Exact length and the final tag. An ordinary seed may end in zero. |
| Stored seeds with `keep_bump` | Also require a nonzero signing bump before the tag, including both widths of a seed pair. |
| Packed nine-byte header | Read the low three discriminator bits, except for the reserved seeded discriminator. Full decoding still checks version and layout ID. |

The owner check still runs first. The manager uses the matched layout to
display the header. Before the fix, `manager identify` could display the
first 16 body bytes as a header and print a fictitious layout ID. The
[CLI tests](../../tools/hopper-cli/tests/schema_validate.rs) cover a packed
header, a bare body, a zero signing bump and a wrong tag. Another 18 CLI
invocations exercised `identify` and `decode` on Gate, Offer and OfferWide
with a valid bump, a wiped bump and a mismatched tag.

## What stayed compatible

The [feature checks](features.json) compare the root package with
`be9d0e79e79dda054470f360ad91a6e1df8d9761`, before the headerless change.
All 38 feature definitions and their dependencies match. Each feature
compiled separately with default features disabled. The minimal and
all-feature builds passed too. These checks do not exhaust combinations.
The 46 example libraries retain their source. Selected workspace tests
cover Anchor and Whirlpool imports, CPI events, migration, strict writes,
account groups, borrowed slices, typed choices and older fixed headers.

Four [example ELFs](examples.json) rebuilt under the workspace release
profile matched the local pre-run images byte for byte. Two migration
tests exercised a successful deposit and rollback. All 23 Cicada lifecycle
tests passed, including route CPI, token checks and a tampered bump. Both
suites required the newly built images. These are separate from the
comparison fixtures.

Regenerate clients to get the bump check. Rust clients generated for
manifests with a retained signing bump add `ClientError::InvalidBump`.
Update exhaustive matches in consuming code.

Existing accounts keep their declarations. The smaller account formats
have different guarantees. Address binding changes the PDA recipe.
A final tag carries six fingerprint bits. A retained bump supports signing
and adds a byte. Headerless layouts cannot migrate in place. Keep a
headered layout when the entire eight-byte ID must be checked on-chain.
The [upgrade lock](../layout-lock-2026-12-16/README.md) checks the full ID
against a reviewed manifest at build time.

## Reader checks

The [Rust tests](../../tests/headerless_layouts.rs) compare all 256 first
bytes and all 256 bump values independently against the runtime. They
also check registry bytes and advertised fingerprints. The [generated
client corpus](clients.json) varies length, first byte, penultimate byte
and tag independently for five layouts. Each target returned the expected
answer on 2,807 accepted and 1,037 rejected inputs, 26,908 verdicts in all.

| Target | Code run |
|---|---|
| C, Go, Python | Generated decoders |
| Rust | Generated decoders with `solana-instruction` 3.5.1 and `solana-pubkey` 4.4.0 re-exported under the expected module names |
| Kotlin | Generated size constants and layout guards compiled on the JVM |
| TypeScript Web3 and Kit | Generated size constants and layout guards transpiled and run in Node |

The guard runs exclude the transport packages and TypeScript type checking.
Tools were GCC 13.2.0, Go 1.27.4, Python 3.12.14, Rust 1.99.1, Kotlin
2.1.21, JDK 21.0.8, Node 22.16.0 and TypeScript 5.7.2.

## Cost and verification

Both [comparison runs](verification.json) reproduced the [baseline](../header-forms-2026-12-16/results.json)
on Agave 4.5.0, Mollusk 0.18.1, sBPF v3, cargo-build-sbf 4.6.0 and
platform-tools v1.57. All ELF hashes, CU, account sizes and rents matched
for the 28 rebuilt grid entries and 10 local rows. The wider
[per-peer scorecard](../header-review-2026-12-16/scorecard.md) includes 21
retained peer measurements. The [packed scorecard](../header-review-2026-12-16/packed.md)
also uses retained results by source hash. Neither set of retained rows
was rebuilt in this cycle.

| Program | ELF bytes | Selected instruction | CU | Account bytes / rent-exempt lamports |
|---|---:|---|---:|---|
| Hello | 736 | Hello | 112 | — |
| Counter | 3,128 | Increment | 320 | 9 / 352,775 |
| Vault | 5,928 | Deposit | 1,230 | 49 / 455,775 |
| Treasury | 17,416 | Deposit | 1,214 | 84 / 545,900 |
| Treasury | 17,416 | Update member | 113 | 82 / 540,750 |
| Treasury | 17,416 | Create short proposal | 1,542 | 137 / 682,375 |

Hopper leads or ties on 16 of 17 CU rows, three of four ELF sizes and all
five account sizes. The checked r2 hello took 120 CU and 1,008 bytes.
Log-only r2 took 105 CU and 592 bytes. Hopper kept the selector, account
count and signer checks.

- Locked workspace including trybuild passed 3,675 tests with 156 ignored.
  Doctests passed 17 with 304 ignored. Both strict Clippy runs passed.
- The [compiled selection](../header-review-2026-12-16/README.md#reproduce)
  with the same-tag replay, canonical vault and permission comparisons
  passed 37 tests. The [29 vault exit cases](../layout-lock-2026-12-16/vault-exits.json)
  matched. Three other fixture comparisons remained filtered. The
  [legacy counter images](../account-tail-2026-12-15/results.json) passed 15 tests.
- Selected Miri tests passed 161 under the default model and 76 under
  Tree Borrows. Five bounded fuzz targets completed 61,636,197 executions.
  The unsafe map covered 1,096 sites and the contract check covered 406
  files in 29 public packages.
- Kani passed 18 runtime, two systems and 74 SPL harnesses, plus five
  isolated native account-pair and rent harnesses. The [full native
  run](../header-review-2026-12-16/README.md#verification-limits) remains
  open after the WSL linker exceeded available memory.

## Reproduce

Use a fresh scratch directory for the generated sources and test drivers.
The feature replay needs the prior commit in Git history. Cache the Cargo
dependencies first, including the [Rust client lock](rust-client.lock).
Set `TYPESCRIPT` to the installed TypeScript package directory, `PINA` to
the [pinned checkout](verification.json) and `RESULTS` to a fresh benchmark
output directory. Put GCC, Go, Node, Kotlin and Java on PATH.

```sh
python audit/decoder-parity-2026-12-16/check_features.py
OUT="$(mktemp -d)"
HOPPER_DECODER_TEST_DIR="$OUT" cargo test --locked -p hopper-lang --features proc-macros --test headerless_layouts
cargo build --locked -p hopper-cli --bin hopper
python audit/decoder-parity-2026-12-16/check_clients.py "$OUT" --typescript "$TYPESCRIPT" --hopper target/debug/hopper
cargo test --locked -p hopper-schema --test headerless_layouts
cargo test --locked --workspace --test schema_validate
python scripts/bench-framework-comparison.py --peer-checkout "$PINA" --out "$RESULTS"
python audit/header-review-2026-12-16/check.py --run "$RESULTS"
```
