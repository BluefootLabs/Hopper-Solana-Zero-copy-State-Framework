# Replay ordered account locks

The public sample contains the 100 most recent signatures returned for Bubblegum at capture time. Eight slots in that snapshot contained at least three successful transactions. We retained every successful Bubblegum invocation in those eight finalized blocks, in the order returned by `getBlock`. The sample covers 25 transactions. The first four slots train the planner and the last four validate its frozen choice. This selection favors bursts of activity. The other transactions in the same blocks are outside these windows.

[Mainnet transaction bytes, execution metadata and sampling snapshot](mainnet.json) · [Decoded dependency paths and costs](replay.json)

The replay checks every Ed25519 signature, resolves the v0 account keys from the historical lookup addresses, and matches one Bubblegum call to its direct compression update and emitted leaf event. It recomputes the V2 leaf hash and derives the asset address from the Merkle tree and nonce. A signed top-level transfer carries the nonce in its instruction. A CPI transfer exposes it in the finalized inner instruction. For a mint it comes from the execution event. The validator supplies the inner instructions and historical lookup addresses through RPC. [Pinned Bubblegum leaf implementation](https://github.com/metaplex-foundation/mpl-bubblegum/blob/97c7b2722a65c14933a27a0f2fdb4153d3828e00/programs/bubblegum/program/src/state/leaf_schema.rs) · [Mint processor](https://github.com/metaplex-foundation/mpl-bubblegum/blob/97c7b2722a65c14933a27a0f2fdb4153d3828e00/programs/bubblegum/program/src/processor/mint.rs)

The SDK schedules the original messages. A separate, counterfactual planner input adds one indexed write per observed asset and retains every original account grant. This models the lock cost of a possible secondary index. An application that needs an execution-assigned ID would also need a way to identify the required pages before signing. A pairwise oracle checks the Rust paths and batches. A full block replay or a validator timing benchmark would answer different questions.

## Run the public replay

From the framework repository, build the current Hopper binaries and generate a TypeScript client. The scheduler consumes compiled Solana messages and works with programs outside Hopper. The commands use a POSIX shell.

```sh
cargo build --locked -p hopper-cli -p hopper-topology
sdk=target/ordered-replay
npm install --prefix "$sdk" @solana/web3.js@1.98.4 @solana/kit@8.6.0 @solana/compat@8.6.0 typescript@5.7.2
target/debug/hopper compile --emit ts audit/grouped-placement-2026-11-29/linear.manifest.json --out-dir "$sdk/book"
node "$sdk/node_modules/typescript/bin/tsc" --strict --skipLibCheck --target ES2020 --module Node16 --outDir "$sdk/book/js" "$sdk/book/index.ts"
node scripts/replay-bubblegum-workload.cjs "$sdk" target/debug/hopper-topology "$sdk/book/js/index.js"
```

Append `--refetch` to compare the archived bytes, instruction positions and execution metadata with all eight finalized blocks using the public mainnet RPC. Historical availability and request quotas depend on the endpoint. [Block at slot 475534453](https://explorer.solana.com/block/475534453)

## Repeat the controlled ledger experiment

Five independently signed credits access records 17, 5, 16, 1 and 21 in that order. Their fee payers are C, B, B, A and A. Both layouts require two funded pages. The pair-count objective selects two alternating lanes. The dependency-depth objective selects linear pages. The validator driver submits the messages in the SDK's batches, awaits confirmation of each batch and checks the finalized page bytes. The messages in one batch have no overlapping writes. Transactions have unit duration in the depth calculation.

| Deployed layout | Conflicting pairs | SDK batches, by input position | Slots containing the five credits | CU per credit |
| --- | ---: | --- | --- | ---: |
| Linear | 6 | [0, 1], [2, 3], [4] | 47, 48, 49 | 899 |
| Alternating | 5 | [0, 1], [2], [3], [4] | 95, 96, 97, 98 | 556 |

Agave 4.4.2 finalized all ten scheduled credits. Both deployments used different program addresses and page PDAs. The harness waited for confirmation between batches. The slots show where these particular submissions landed. [Signed local-validator transactions and final page bytes](ordered-localnet.json)

```sh
build=target/ordered-ledger
for mode in linear two-lane; do
  cargo build-sbf --arch v3 --manifest-path examples/hopper-record-ledger/Cargo.toml --sbf-out-dir "$build/$mode" -- --locked --features "$mode"
  target/debug/hopper compile --emit manifest --package hopper-record-ledger --features "$mode" --out "$build/$mode/manifest.json"
  target/debug/hopper compile --emit ts "$build/$mode/manifest.json" --out-dir "$sdk/$mode"
  node "$sdk/node_modules/typescript/bin/tsc" --strict --skipLibCheck --target ES2020 --module Node16 --outDir "$sdk/$mode/js" "$sdk/$mode/index.ts"
done
# Set HOPPER_QUOTE_VALIDATOR to an absolute path to solana-test-validator 4.4.2 if needed.
node scripts/test-settlement-placement.cjs "$build" "$sdk" --ordered
node scripts/replay-settlement-placement.cjs target/debug/hopper target/debug/hopper-topology "$sdk"
python scripts/replay-record-scheduler.py /path/to/agave-v4.4.2 audit/bubblegum-workload-2026-11-29/ordered-localnet.json
```
