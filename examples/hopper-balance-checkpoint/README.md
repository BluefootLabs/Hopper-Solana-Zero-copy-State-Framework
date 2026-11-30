# Checkpoint a wallet’s SPL token balance

Give the TypeScript client a wallet, mint and logical record ID. Hopper derives the wallet’s associated token account and the page that stores the checkpoint. The Rust handler reads the live balance in place, checks the mint and wallet authority, and records the amount if it meets the caller’s minimum. This example uses classic SPL Token and the unreleased Hopper 0.6 workspace. [Program](src/lib.rs)

```ts
const instruction = createCaptureInstruction(
  { id: 5n, minimum: 25n }, { wallet, mint }, programId,
);
```

Open the wallet’s checkpoint page once with `open`. The generated capture instruction uses four accounts in order. The wallet signs, the mint and holding are read-only, and the checkpoint page is writable. A transaction’s fee payer also takes a write lock. Two different wallets paying for their own captures shared only the program and mint in this run.

The default Rust context uses `associated_token::mint` and `associated_token::authority`. The `generic-seeds` build spells out the same three seeds and the Associated Token Program ID. Both export the same manifest. The Associated Token Program determines the holding’s address. The Token Program owns its data. The wallet named in those data must still match the signer, since an SPL token account can change authority. The handler accepts initialized or frozen holdings and records the balance visible during that instruction. [SPL Token layout](https://github.com/solana-program/token/blob/38de8d10be18f0d58d764aba768258c697a9984b/interface/src/state.rs) · [Associated address derivation](https://github.com/solana-program/associated-token-account/blob/34509e4c09a17fd873d3303455a3938dd46bdc73/interface/src/address.rs)

## Validator results

Three fresh Agave 4.4.2 local ledgers finalized ten signed transactions each. Alice and Bob began with 50 and 10 tokens. One transaction transferred 15 and captured Bob’s new balance of 25. A second transaction transferred four then required a minimum of 30. It failed and restored both token accounts and both checkpoint pages. A separate valid SPL account for Bob and the same mint failed the address check. Changing the canonical account's token authority and then capturing in the same transaction also failed, restoring the original authority. The harness decoded the mint supply of 60 and compared every checkpoint byte. [Signed transactions and final account data](../../audit/balance-checkpoint-2026-11-29)

| Capture | Generic seeds before literal folding | Generic seeds after | Associated-token constraint |
| --- | ---: | ---: | ---: |
| Alice | 23,472 CU | 2,460 CU | 2,442 CU |
| Bob | 22,781 CU | 1,769 CU | 1,751 CU |
| Transfer 15 and capture | 22,886 CU | 1,874 CU | 1,856 CU |

The old `address!` expansion allowed two constant base58 strings to be decoded at execution time. Compiling those literals into address bytes saved 21,012 CU on these instructions. PDA bumps affect the individual costs. [Baseline](../../audit/balance-checkpoint-2026-11-29/generic-baseline-localnet.json) · [Optimized generic build](../../audit/balance-checkpoint-2026-11-29/generic-localnet.json) · [Associated-token build](../../audit/balance-checkpoint-2026-11-29/associated-localnet.json)

## Reproduce

Use the workspace Hopper CLI, cargo-build-sbf, Node and a local Agave 4.4.2 validator. Run from the workspace root with fresh SDK output directories. Set `HOPPER_QUOTE_VALIDATOR` if the validator executable is outside your path.

```sh
build=target/checkpoint-repro
sdk="$build/sdk"
example=examples/hopper-balance-checkpoint/Cargo.toml
npm install --prefix "$sdk" @solana/web3.js@1.98.4 @solana/spl-token@0.4.14 typescript@7.0.2
for mode in associated generic; do
  set --
  if [ "$mode" = generic ]; then set -- --features generic-seeds; fi
  cargo build-sbf --arch v3 --manifest-path "$example" --sbf-out-dir "$build/$mode" -- "$@" --locked
  hopper compile --emit manifest --package hopper-balance-checkpoint "$@" --out "$build/$mode/manifest.json"
  hopper compile --emit ts "$build/$mode/manifest.json" --out-dir "$sdk/$mode"
  node "$sdk/node_modules/typescript/bin/tsc" --strict --skipLibCheck --target ES2020 --module Node16 \
    --outDir "$sdk/$mode/js" "$sdk/$mode/index.ts"
  node scripts/test-balance-checkpoint.cjs "$sdk/$mode/js/index.js" "$build/$mode"
done
node scripts/compare-record-producer-runs.cjs "$sdk" \
  "$build/associated/balance-checkpoint-localnet.json" "$build/generic/balance-checkpoint-localnet.json"
```

The comparison verifies Ed25519 signatures, instruction data, message account privileges, final account bytes, SPL program hashes and program errors. To reproduce the older generic measurement, apply the [literal-expansion patch](../../audit/balance-checkpoint-2026-11-29/restore-baseline.patch) in a separate checkout and rerun the generic build.

## Check an address rule outside SPL

The host fixture derives an entry under a caller-supplied program ID and a checkpoint under the executing program. The local address depends on the external entry. The external seeds use a signed ID in big-endian order, while the local seeds and the instruction wire use little-endian order. The SDK test checks partially supplied accounts, both signed 64-bit limits and cyclic dependencies. [Rust declarations](../../tests/external_addresses.rs) · [Independent SDK checks](../../scripts/test-address-recipes.cjs)

```sh
cargo test -p hopper-lang --features proc-macros --test external_addresses --locked
cargo test -q -p hopper-lang --features proc-macros --test external_addresses --locked -- \
  __hopper_print_manifest --nocapture |
  sed -n '/^<<<hopper-manifest-json-begin>>>$/,/^<<<hopper-manifest-json-end>>>$/p' |
  sed '1d;$d' > "$build/routes.json"
hopper compile --emit ts "$build/routes.json" --out-dir "$sdk/routes"
node "$sdk/node_modules/typescript/bin/tsc" --strict --skipLibCheck --target ES2020 --module Node16 \
  --outDir "$sdk/routes/js" "$sdk/routes/index.ts"
node scripts/test-address-recipes.cjs "$(command -v hopper)" "$build/routes.json" "$sdk/routes/js/index.js"
```
