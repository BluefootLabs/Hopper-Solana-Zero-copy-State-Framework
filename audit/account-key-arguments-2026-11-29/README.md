# Fit address arguments to a signed transaction

A buyer quotes an order against two independent price publishers. The shop address selects both catalogs. When the shop signs a price publication in the same transaction, that key is already in the message. The Hopper consumer accepts it from the original 32-byte argument or from an instruction account index. Both paths run the same Rust handler with the same buyer signature and publisher-page checks. A second handler verifies a signer and a bounded UTF-8 memo without using indexed state. [Consumer source](../../examples/hopper-record-quote/src/lib.rs) · [Deployed consumer manifest](manifest.json)

## Agave 4.4.2 local validator

Bytes below include signatures. All landed forms ran on the same consumer binary, with the same accounts, quantities, limits and fee payer for each comparison. A fitted draft changes eligible calls in order until it fits the requested budget. A fully packed draft changes every eligible call.

| Transaction | Ordinary | Fit to the protocol limit | Fully packed |
| --- | --- | --- | --- |
| v0, quote alone for buyer A | 340 B · 2,695 CU | Keeps ordinary form | Keeps ordinary form |
| v0, publish and quote | 486 B · 3,235 CU | Keeps ordinary form | 456 B · 3,274 CU |
| v0, non-record signer check | 219 B · 480 CU | Keeps ordinary form | 188 B · 544 CU |
| v0, publish and update 11 orders | 1,246 B · RPC refused | 1,216 B · 18,828 CU | 916 B · 19,218 CU |
| v1, publish and update 11 orders | 1,268 B · 18,789 CU | Keeps ordinary form | 938 B · 19,218 CU |
| v1, publish and update 47 orders | 4,104 B · RPC refused | 4,074 B · 94,814 CU | 2,694 B · 96,608 CU |

Adding the alternate tags and signer-check handler also changes the compiled program. The two standalone buyers spent 2,695 and 2,005 CU on their ordinary quotes in this binary. With the same addresses and ordinary instruction bytes, the preceding address-only build used 2,694 and 2,004 CU. The table compares encodings within the new binary. [Earlier matched fixtures](../address-namespace-2026-11-29/README.md)

The v0 and v1 ingress limits were 1,232 and 4,096 bytes respectively. Both oversized controls were signed and submitted. Each rejected request and its original bytes are in the archive. The 47 orders occupied three pages. The fully packed transaction filled fresh pages. A signed reset set all 47 amounts to the shipping charge, then the fitted transaction restored every total. The harness checked the three page buffers after each step. In a second transaction the publication changed the price from 11 to 12 and the final order refused it. The validator returned an instruction error at index 47. The harness reread every byte of the catalogs and order pages at finalized commitment and checked the previous successful values. All 34 landed transactions reached finality, including the expected failures. [Receipts and account bytes](localnet.json) · [Agave release](https://github.com/anza-xyz/agave/releases/tag/v4.4.2) · [SIMD-0385 size limits](https://github.com/solana-foundation/solana-improvement-documents/blob/7a56bc9241056930caa2312bf0c8790a6799bccf/proposals/0385-transaction-v1.md#L205)

The signer check rejected a missing signature and a mismatched signer. The quote rejected swapped producer pages, a different namespace with authentic pages, a mismatched owner and an incorrect layout header. The signed-message replay verifies Ed25519 signatures, regenerates SDKs from the archived manifests, reconstructs the ordinary and alternate encodings, and compares whole-transaction grants. It checks the orders against independent ID-to-slot arithmetic and recomputes their final totals. Legacy messages and v0 address lookup tables are additional offline controls. [Validator harness](../../scripts/test-record-producers.cjs) · [Offline replay](../../scripts/replay-settlement-placement.cjs)

## Evidence from another program

We revisited all 1,930 successful transactions in eight finalized mainnet blocks previously selected for Bubblegum activity. They comprised 586 legacy, 530 v0 and 814 v1 transactions. Fifteen top-level System Program `CreateAccountWithSeed` instructions carried both a base and owner in data. In all 15 the same base was an account of the instruction, and the owner key occurred elsewhere in the message. The replay validates the first signature and all other required signatures for every matching message, derives the new address from the base, seed and owner, and checks the supplied target. It verifies the full scan against the pinned blocks when run with `--refetch`. This is evidence of reusable address values in an independent deployed protocol. Hopper’s new forms ran on localnet. The sample selection does not support a network-wide prevalence estimate. [Signed mainnet matches](seeded-mainnet.json) · [Block selection](../bubblegum-workload-2026-11-29/README.md) · [Agave System Program](https://github.com/anza-xyz/agave/blob/1def29ed73e3b6ab84dae0a0df02658b412ae67a/programs/system/src/system_processor.rs#L354)

## Reproduce

On November 29 the dedicated public devnet payer returned 0 SOL at finalized commitment and the devnet faucet declined the 1 SOL airdrop request. The Hopper execution receipts above come from the local validator. The public mainnet data comes from the existing System Program.

Use a POSIX shell with Agave 4.4.2, Solana build tools, Rust and Node. The SDK output directories must be new or empty. The validator starts its own ledger with test balances and never requires a funded wallet. The measurements above use the fixture seed below.

```sh
cargo build --locked -p hopper-cli -p hopper-topology
build=target/account-key-run
sdk=$build/sdk
example=examples/hopper-record-quote/Cargo.toml
npm install --prefix "$sdk" @solana/web3.js@1.98.4 @solana/kit@8.6.0 @solana/compat@8.6.0 typescript@5.7.2
cargo build-sbf --arch v3 --manifest-path "$example" --sbf-out-dir "$build/publisher" -- --locked
cargo build-sbf --arch v3 --manifest-path "$example" --sbf-out-dir "$build/consumer" -- --locked --features packed-addresses
target/debug/hopper compile --emit manifest --package hopper-record-quote --out "$build/publisher/manifest.json"
target/debug/hopper compile --emit manifest --package hopper-record-quote --features packed-addresses --out "$build/consumer/manifest.json"
for role in publisher consumer; do
  target/debug/hopper compile --emit ts "$build/$role/manifest.json" --out-dir "$sdk/$role"
  node "$sdk/node_modules/typescript/bin/tsc" --strict --skipLibCheck --target ES2020 --module Node16 --outDir "$sdk/$role/js" "$sdk/$role/index.ts"
done
HOPPER_PRODUCER_FIXTURE_SEED=namespace-ab-1 node scripts/test-record-producers.cjs "$sdk/publisher/js/index.js" "$sdk/consumer/js/index.js" "$build" --identity-check "$sdk"
node scripts/replay-settlement-placement.cjs target/debug/hopper target/debug/hopper-topology "$sdk"
node scripts/replay-seeded-addresses.cjs "$sdk" "$sdk"
node scripts/replay-seeded-addresses.cjs "$sdk" "$sdk" --refetch
```

The live run writes `producer-quote-localnet.json` under the build directory. Offline replay reads the checked-in evidence. The optional refetch reads the same eight public blocks from `SOLANA_MAINNET_RPC` or the public Solana endpoint.
