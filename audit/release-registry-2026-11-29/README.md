# Publish a signed release through an independent policy

SPL Memo receives a 105-byte UTF-8 statement and two signing accounts. A Hopper reviewer binds the package, maintainer and builder to its policy and checks the sequence and digest syntax. A separately deployed Hopper registry binds that policy to its entry, requires a strictly increasing sequence and persists the endorsed digest. The validator starts with configured policies and entries. [Programs](../../examples/hopper-release-registry/src/lib.rs) · [Runner and offline replay](../../scripts/test-release-registry.cjs)

The inline control puts the same eight sequence characters and 64 digest characters into the reviewer's arguments and checks them against the memo. The reread control uses the original two-byte reference, verifies the chain with `with`, then opens the memo again with `MEMO.with`. The typed borrow uses `with_chain` to deliver the already validated memo body to the registry. These comparisons use the same statement format, signer requirements, writable entry format and policy checks. Compact binary digests or other application protocols can have different wire costs.

## Measured results

Two independent Agave 4.4.2 local ledgers each finalized 16 signed transactions, including nine expected refusals. The signed sizes, compute units and all 29 fixture accounts matched across runs. The dedicated public devnet payer had a finalized balance of zero SOL on November 29. The release runs reported here took place on local validators.

The three single-publication transactions used v0, inline account keys and two signatures. Each started with the same policy and entry contents and published the same sequence and digest to an equivalent entry.

| How the registry obtains the sequence and digest | Compute units | Signed bytes |
|---|---:|---:|
| Reviewer repeats both fields and checks equality | 2,345 | 622 |
| Registry verifies the review and then rereads its memo | 2,434 | 550 |
| Registry borrows the memo during chain verification | **2,304** | **550** |

Four independent packages shared the two signers, with a separate policy and entry per package. Their signed v0 transaction fit in **1,120 bytes** and consumed **9,183 CU**. The matching inline-key v0 draft with repeated fields measured **1,408 bytes** against the 1,232-byte limit. That version executed using v1, at 1,430 signed bytes and 9,347 CU. The runner checks the two batches' final entries byte for byte. Five packages with borrowed statements measured 1,310 bytes in the same v0 format. These are signed message sizes and single-transaction compute measurements. Network throughput and address lookup table packing were outside this comparison.

The negative cases cover missing or incorrect signers, duplicate signer identities, a different package or registry policy, invalid digest characters, inconsistent repeated data, a stale sequence and an intervening policy change. A transfer to an identity-only signer remains valid. Offline replay checks message signatures, resolved account grants, instruction bodies, signed parent indices and the complete expected fixture state after each transaction. Program hashes, execution status, compute use and account snapshots come from validator RPC. [First ledger](localnet.json) · [Second ledger](crosscheck-localnet.json) · [Reviewer manifest](reviewer/manifest.json) · [Registry manifest](registry/manifest.json)

## Earlier workloads on this build

The rebuilt consumer also ran the previous four-holding balance workload. Direct reads and shared assertions again wrote identical records. With one consumer, direct reads used 962 CU and sharing used 1,133 CU. At eight consumers, direct reads used 7,696 CU and 848 signed bytes, while sharing used 3,653 CU and 984 signed bytes. Across 24 outputs on v1, direct reads used 23,088 CU and sharing used 9,413 CU. The three-program SPL allowance, policy cap and observation used 1,657 CU and 465 signed bytes. [41-transaction balance regression](balance-regression.json) · [15-transaction allowance regression](allowance-regression.json) · [Previous build and measurements](../derived-facts-2026-11-29/README.md)

## Reproduce

Use the workspace Rust toolchain, Node, Solana build tools and Agave 4.4.2. From the framework root, run the following commands. Set `HOPPER_QUOTE_VALIDATOR` to the local validator executable if it is outside PATH. Choose a new SDK output directory.

```sh
cargo build --locked -p hopper-cli
build=target/reproduce-release-registry
sdk=$build/sdk
manifest=examples/hopper-release-registry/Cargo.toml
npm install --prefix "$sdk" @solana/web3.js@1.98.4 @solana/kit@8.6.0 @solana/compat@8.6.0 typescript@7.0.2
cargo build-sbf --arch v3 --manifest-path "$manifest" --sbf-out-dir "$build/reviewer" -- --locked
cargo build-sbf --arch v3 --manifest-path "$manifest" --sbf-out-dir "$build/registry" -- --locked --features registry
target/debug/hopper compile --emit manifest --package hopper-release-registry --out "$build/reviewer/manifest.json"
target/debug/hopper compile --emit manifest --package hopper-release-registry --features registry --out "$build/registry/manifest.json"
for role in reviewer registry; do
  target/debug/hopper compile --emit ts "$build/$role/manifest.json" --out-dir "$sdk/$role"
  node "$sdk/node_modules/typescript/bin/tsc" --strict --skipLibCheck --target ES2020 --module Node16 --outDir "$sdk/$role/js" "$sdk/$role/index.ts"
done
node scripts/test-release-registry.cjs "$build" "$sdk" "$sdk"
archive=audit/release-registry-2026-11-29
node scripts/test-release-registry.cjs "$archive" "$sdk" "$sdk" --replay "$archive/localnet.json" "$archive/crosscheck-localnet.json"
```
