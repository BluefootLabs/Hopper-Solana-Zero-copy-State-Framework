# Ordered updates across distinct accounts

Eight orders that each write a different account cost **9,316 CU** as an ordered stream and **17,194 CU** as individual packed quotes. Each transaction included the same price publication. The stream authenticated all eight destination pages independently. The buyer and two catalog reads could span the instruction. On another workload the same runtime API tracked available balances in standard SPL Token accounts. Both programs ran in the unreleased Hopper source workspace. [Program](../../examples/hopper-record-quote/src/lib.rs) · [Compiler output](manifest.json)

## Local Agave 4.4.2 results

The quote transactions use the same sBPF v3 executable, public keys, transaction-wide privileges, quantities and limits. Signed sizes include both signatures. The benchmark compares complete transactions. The difference includes dispatch, argument decoding, PDA checks and borrows. No isolated cost has been assigned to any single one of those operations. [Signed transactions, program hashes and finalized accounts](localnet.json)

| Workload including price publication | Representation | Signed bytes | CU |
|---|---|---:|---:|
| 8 orders, 8 different pages | v1, 8 individual packed quotes | 1,021 | 17,194 |
| Same 8 orders | v1, 1 stream | 889 | 9,316 |
| 47 orders alternating across 3 pages | v1, 47 individual packed quotes | 2,694 | 98,394 |
| Same 47 | v1, 47 single-row page instructions | 2,835 | 102,013 |
| Same 47 | v1, 1 stream | 1,230 | 6,424 |
| Same 47 | v0, 1 stream | 1,219 | 6,424 |
| 96 orders alternating across 6 pages | v1, 1 stream | 2,039 | 10,910 |

All 79 landed transactions reached finality, including 33 expected refusals. In the eight-destination control the fixture first cleared every selected record, ran the scalar form, cleared it again and ran the stream. It compared all eight account buffers with the same expected values each time. The 47- and 96-row runs also cleared their outputs and checked complete page buffers before and after execution. A later publication raised the price from 11 to 12 and the last row refused. The six pages and both catalogs retained the prior values at finalized commitment. A separate rebuild reproduced the consumer ELF hash. The [previous single-page comparison](../indexed-page-runs-2026-11-29/README.md) used a different executable.

## What the framework guarantees

`RemainingAccounts::visit_rows` accepts a bounded account table and an ordered slice. Selectors introduce distinct accounts in first-use order. The first row that names an account invokes the application's admission callback. Every row invokes its own visit callback with the admitted value. A later row can observe prior work on that account even after intervening rows visit other accounts. The runtime rejects duplicate identities, skipped selectors, aliases to fixed accounts and unused accounts. Each admitted value lives until the call returns. Handlers that cache data across a CPI must establish that it remains valid. Return a failure from the instruction to obtain Solana transaction rollback. [Runtime implementation](../../crates/hopper-runtime/src/remaining.rs)

For an indexed layout, the admission callback verifies the program, namespace, page number, layout and required write privilege. The visitor holds a typed zero-copy guard and uses the signed slot to recover the full record ID for each callback. The generated client can plan rows from logical IDs or decode the IDs a signed table actually names. A consistently changed number and address may identify a different valid page. Wallets must compare the recovered operation with the user's intent. The quote example allows at most eight pages and 128 rows. The table uses bounded stack space. [Layout implementation](../../crates/hopper-macros-proc/src/state/index.rs) · [Client guide](../../docs/CLIENT_GENERATION.md#process-interleaved-account-updates)

The eight-page control shows that shared output-page locality is optional for this quote. Transaction-wide writable locks still cover all eight outputs. The 47-order stream uses 1,230 signed v1 bytes. Grouping the same records by page instead of interleaving them would let the single-page representation use 1,207 bytes on this binary. Each protocol chooses which orders and instruction boundaries it permits.

## Classic SPL Token holdings

The token check uses no Hopper state accounts. It validates each supplied holding's token program owner, initialized state, mint and wallet authority, then tracks its remaining budget. A signed plan with debits of 6, 20 and 4 against accounts A, B and A passed on balances of 10 and 20. Raising the last debit to 5 failed. The standalone passing and failing checks each used 623 CU. A real classic SPL transfer of 3 from B to A before the check allowed the buyer to budget 13 and 17. A subsequent transfer and an excessive plan failed together. Finalized token bytes still showed 13 and 17. The harness also tested a foreign authority and mismatched mint. This checks affordability at that instruction's execution point. [Validator harness](../../scripts/test-account-streams.cjs) · [Independent signed-message and SPL-layout replay](../../scripts/replay-account-streams.cjs)

## An independent production workload

The public Pyth SDK constructs a verified Wormhole VAA account and iterates over the accumulator's updates. Pyth's push oracle uses a shard and feed ID to derive each output PDA. When an incoming price is newer, it signs a receiver CPI for that particular feed. The receiver checks the VAA context and verifies each feed's Merkle proof. Config and VAA data are shared candidates. Feed-specific proofs, write authority, output checks and treasury effects remain part of the application semantics. [Pyth client](https://github.com/pyth-network/pyth-crosschain/blob/de5612d4a7a9f86de1a84308578c204184e8b767/target_chains/solana/sdk/js/pyth_solana_receiver/src/PythSolanaReceiver.ts) · [Push oracle](https://github.com/pyth-network/pyth-crosschain/blob/de5612d4a7a9f86de1a84308578c204184e8b767/target_chains/solana/programs/pyth-push-oracle/src/lib.rs#L43) · [Receiver verification](https://github.com/pyth-network/pyth-crosschain/blob/de5612d4a7a9f86de1a84308578c204184e8b767/target_chains/solana/programs/pyth-solana-receiver/src/lib.rs#L208)

We recorded 64 recent finalized signatures mentioning the receiver and took the first 16 successful transactions in that order. Fourteen contained 60 signed top-level push-oracle updates. All 60 had a corresponding receiver CPI in finalized RPC execution metadata. Thirteen transactions reused the same payer, VAA, config and treasury for distinct output feeds. Replay verifies every transaction signature, derives each feed PDA independently and checks the inner CPI accounts against the signed outer instruction. A fresh RPC fetch reproduced the saved transaction bytes and metadata. This sample establishes the repeated structure. It supplies no measurement of a modified Pyth program or a network-wide frequency. [Public mainnet evidence](pyth-mainnet.json) · [Decoder and sampling rule](../../scripts/replay-pyth-contexts.cjs)

The sample spans slots 475576320 through 475576703. The 60 updates named 14 distinct VAAs. In all 13 repeated-context transactions, the signed message granted the relevant VAA account write access. Wormhole's `verify_encoded_vaa_v1` preceded the updates, and `close_encoded_vaa` followed them for that same account. Finalized execution metadata showed zero lamports at both endpoints. The concrete opportunity is to represent a verified fact for the interval in which it is consumed. The observations also show why moving a verification to the start of a transaction would be incorrect. The data is still a draft when the verifier starts. Removing the temporary account from an existing multi-program protocol would require a replacement for its cross-program trust contract. [Verifier writes the verified status](https://github.com/pyth-network/pyth-crosschain/blob/de5612d4a7a9f86de1a84308578c204184e8b767/target_chains/solana/programs/core-bridge/src/processor/parse_and_verify_vaa/verify_encoded_vaa_v1.rs#L106) · [Zero-copy VAA loader checks the status](https://github.com/pyth-network/pyth-crosschain/blob/de5612d4a7a9f86de1a84308578c204184e8b767/target_chains/solana/programs/core-bridge/src/utils/vaa/zero_copy/encoded_vaa.rs#L63)

## Reproduce

Use a new build directory, Rust, Node, Solana build tools and an Agave 4.4.2 test validator. The cluster is initialized with local fixture balances. Set `HOPPER_QUOTE_VALIDATOR` to the validator's absolute path when it is outside PATH.

```sh
cargo build --locked -p hopper-cli -p hopper-topology
build=target/reproduce-account-streams
sdk=$build/sdk
example=examples/hopper-record-quote/Cargo.toml
npm install --prefix "$sdk" @solana/web3.js@1.98.4 @solana/kit@8.6.0 @solana/compat@8.6.0 @solana/spl-token@0.4.14 typescript@5.7.2
cargo build-sbf --arch v3 --manifest-path "$example" --sbf-out-dir "$build/publisher" -- --locked
cargo build-sbf --arch v3 --manifest-path "$example" --sbf-out-dir "$build/consumer" -- --locked --features account-streams
target/debug/hopper compile --emit manifest --package hopper-record-quote --out "$build/publisher/manifest.json"
target/debug/hopper compile --emit manifest --package hopper-record-quote --features account-streams --out "$build/consumer/manifest.json"
for role in publisher consumer; do
  target/debug/hopper compile --emit ts "$build/$role/manifest.json" --out-dir "$sdk/$role"
  node "$sdk/node_modules/typescript/bin/tsc" --strict --skipLibCheck --target ES2020 --module Node16 --outDir "$sdk/$role/js" "$sdk/$role/index.ts"
done
HOPPER_PRODUCER_FIXTURE_SEED=namespace-ab-1 node scripts/test-record-producers.cjs "$sdk/publisher/js/index.js" "$sdk/consumer/js/index.js" "$build" --identity-check "$sdk"
node scripts/replay-settlement-placement.cjs target/debug/hopper target/debug/hopper-topology "$sdk"
node scripts/replay-pyth-contexts.cjs "$sdk" "$sdk"
node scripts/replay-pyth-contexts.cjs "$sdk" "$sdk" --refetch
```

The validator writes `producer-quote-localnet.json` under the build directory. The offline replays use the checked-in receipts. The optional refetch compares the same 16 mainnet transactions. Public devnet execution of these two new instructions remains unverified. [Devnet payer and faucet status](../account-key-arguments-2026-11-29/README.md#reproduce)
