# When a record namespace only needs an address

Two isolated Agave 4.4.2 validators ran the same two price publishers, shop, buyers, consumer program address and page addresses. In the control ABI the quote takes a read-only shop account. In the second ABI it takes `shop: Address` in instruction data and binds each price with `arg(shop)[id]`. The signer requirement on the buyer and the publisher, PDA and layout checks on each page apply in both builds.

| Observed result | Shop account | Shop address |
|---|---:|---:|
| Accounts passed to the quote instruction | 5 | 4 |
| Signed v0 quote size, no address lookup table | 341 bytes | 340 bytes |
| Signed v0 publication and quote in one transaction | 455 bytes | 486 bytes |
| Quote for buyer A | 2,773 CU | 2,694 CU |
| Quote for buyer B | 2,083 CU | 2,004 CU |
| Conflicting keys with a separate payment by the shop | Shop | None |
| Conflicting keys with a separate price update by the shop | Shop and price page | Price page |

All 13 control transactions and 14 address-argument transactions finalized, including the expected refusals. Changing the supplied address while keeping the original publisher pages returned `InvalidSeeds`. Both builds refused a mismatched owner, layout, or producer page. In both, publishing a price of 11 and quoting in the same transaction stored 35. A subsequent transaction attempting to publish 13 and quote above the limit rolled back. The four final pages had identical addresses, owners and bytes across deployments. Agave's lock replay checks eligibility for two workers in both input orders. The transactions in this experiment were submitted separately. [Control receipts](control-localnet.json) · [Address-argument receipts](wire-localnet.json) · [Consumer manifest](wire-manifest.json) · [Control manifest](../record-producers-2026-11-29/consumer-manifest.json)

The 32-byte address moves into the instruction payload. A standalone quote with static keys saves one account index byte. When the shop signed a price publication in the same transaction, the buyer paid the fee. The shop was a read-only signer in both builds, and the new format cost 31 additional bytes. Address lookup tables also change the size trade-off.

## Reproduce

These receipts are from local Agave ledgers. On November 29 the disposable public devnet payer had zero SOL, and the devnet faucet declined its 1 SOL request. This ABI therefore has local validator evidence only.

From the framework root, use the following POSIX shell commands with compatible Solana platform tools, Node and Agave 4.4.2. The harness runs a local validator and seeds it with local test funds. The repeated seed keeps all account addresses and PDA bumps the same between runs.

```sh
cargo build --locked -p hopper-cli -p hopper-topology
build=target/namespace-comparison
sdk=$build/sdk
npm install --prefix "$sdk" @solana/web3.js@1.98.4 @solana/kit@8.6.0 @solana/compat@8.6.0 typescript@5.7.2
manifest=examples/hopper-record-quote/Cargo.toml
cargo build-sbf --arch v3 --manifest-path "$manifest" --sbf-out-dir "$build/publisher" -- --locked
target/debug/hopper compile --emit manifest --package hopper-record-quote --out "$build/publisher/manifest.json"
target/debug/hopper compile --emit ts "$build/publisher/manifest.json" --out-dir "$sdk/publisher"
node "$sdk/node_modules/typescript/bin/tsc" --strict --skipLibCheck --target ES2020 --module Node16 --outDir "$sdk/publisher/js" "$sdk/publisher/index.ts"
for mode in control wire; do
  feature=external-catalogs
  if [ "$mode" = wire ]; then feature=address-catalogs; fi
  mkdir -p "$build/$mode/publisher"
  cp "$build/publisher/hopper_record_quote.so" "$build/$mode/publisher/"
  cargo build-sbf --arch v3 --manifest-path "$manifest" --sbf-out-dir "$build/$mode/consumer" -- --locked --features "$feature"
  target/debug/hopper compile --emit manifest --package hopper-record-quote --features "$feature" --out "$build/$mode/consumer/manifest.json"
  target/debug/hopper compile --emit ts "$build/$mode/consumer/manifest.json" --out-dir "$sdk/$mode"
  node "$sdk/node_modules/typescript/bin/tsc" --strict --skipLibCheck --target ES2020 --module Node16 --outDir "$sdk/$mode/js" "$sdk/$mode/index.ts"
  HOPPER_PRODUCER_FIXTURE_SEED=namespace-ab-1 node scripts/test-record-producers.cjs "$sdk/publisher/js/index.js" "$sdk/$mode/js/index.js" "$build/$mode" --identity-check
done
node scripts/replay-settlement-placement.cjs target/debug/hopper target/debug/hopper-topology "$sdk"
for mode in control wire; do
  python scripts/replay-record-scheduler.py /path/to/agave audit/address-namespace-2026-11-29/$mode-localnet.json
done
```

The archive uses the existing control and publisher binaries from the independent-producer experiment. Each validator checked its deployed executable against its input file. Each receipt set records the executable hashes for comparison across toolchains. [Original publisher and consumer experiment](../../examples/hopper-record-quote/README.md#read-records-published-by-other-programs)
