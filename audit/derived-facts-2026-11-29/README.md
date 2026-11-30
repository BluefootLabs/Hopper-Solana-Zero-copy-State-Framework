# A decision across three Solana programs

Classic SPL Token establishes a delegated allowance. A Hopper policy caps the allowance. A separately deployed observer records the cap after checking the full chain. Its only instruction accounts are the Instructions sysvar and its receipt. The local validator loads two independent sBPF executables alongside the standard Token Program. The runner checks the bytes of each loaded Hopper program against its build. [Programs](../../examples/hopper-derived-facts/src/lib.rs) · [Runner and replay](../../scripts/test-derived-facts.cjs)

| Transaction order | Expected observation |
|---|---|
| Approve 17, certify a cap of 10, observe | Receipt records 10. The holding contains five tokens and an allowance of 17. |
| Approve, pay one lamport to the delegate, certify, observe | Receipt updates. The default all-state control refuses the same intervening payment. |
| Approve, certify, pay the delegate, observe | Receipt updates. The signed delegate identity still matches. |
| Approve, certify, revoke, observe | Observer refuses the stale approval. Earlier instructions roll back. |
| Approve, certify, change policy limit, observe | Observer refuses the stale policy. The previous limit is restored. |
| Approve, certify, revoke, approve the same amount, observe the first decision | Observer refuses. The parent's index in the first decision still points to the first approval. |
| Approve again, certify the new approval, observe the new decision | Receipt updates from the fresh chain. |
| Approve, certify, observe, revoke | Receipt preserves the observation. The live delegation is cleared. |

The live test checks the mint, owner, token balance, delegate and allowance on the SPL holding, both complete Hopper state buffers, and the delegate's lamport balance after every submission. Separate controls exercise the wrong policy, wrong delegate and a cap the issuer cannot establish. Offline replay verifies the signed message, concrete instructions, account grants and the recorded state for each case. The account snapshots and compute measurements come from the local validator's RPC.

## Measured results

Two independent Agave 4.4.2 ledgers each finalized 15 signed transactions, including eight expected refusals. The three-program approval, certification and observation used **1,790 CU and 465 signed bytes**. The original approval granted 17 units, the policy limit was 10 and the observer recorded 10. A later one-lamport payment to the delegate still allowed observation. A later revoke invalidated the decision in both v0 and v1. [First ledger](localnet.json) · [Second ledger](crosscheck-localnet.json) · [Policy manifest](policy/manifest.json) · [Observer manifest](consumer/manifest.json)

The earlier four-holding workload also ran against the updated framework. All 41 transactions reproduced their expected outcomes, including 14 refusals. At eight consumers, sharing used 56 more CU than the previously archived build. Both paths produced the same account contents and retained their previous signed sizes. [Current regression run](balance-regression.json) · [Earlier build and test setup](../account-facts-2026-11-29/README.md)

| Consumers or outputs | Direct reads | Earlier shared CU | Current shared CU | Direct / shared signed bytes |
|---|---:|---:|---:|---:|
| 1 consumer, v0 | 962 CU | 1,163 | 1,170 | 337 / 480 |
| 2 consumers, v0 | 1,924 CU | 1,553 | 1,567 | 410 / 552 |
| 4 consumers, v0 | 3,848 CU | 2,333 | 2,361 | 556 / 696 |
| 8 consumers, v0 | 7,696 CU | 3,893 | 3,949 | 848 / 984 |
| 24 outputs across 8 programs, v1 | 23,088 CU | 10,133 | 10,301 | 1,538 / 1,659 |

The dedicated public devnet payer held zero SOL at finalized commitment on November 29. These Hopper executions took place on isolated local validators.

## Reproduce

Use the workspace Rust toolchain, Node, Solana build tools and Agave 4.4.2. Run these commands from the framework root. Set `HOPPER_QUOTE_VALIDATOR` to the validator executable if it is outside PATH.

```sh
cargo build --locked -p hopper-cli
build=target/reproduce-derived-facts
sdk=$build/sdk
example=examples/hopper-derived-facts/Cargo.toml
npm install --prefix "$sdk" @solana/web3.js@1.98.4 @solana/spl-token@0.4.14 @solana/kit@8.6.0 @solana/compat@8.6.0 typescript@7.0.2
cargo build-sbf --arch v3 --manifest-path "$example" --sbf-out-dir "$build/policy" -- --locked
cargo build-sbf --arch v3 --manifest-path "$example" --sbf-out-dir "$build/consumer" -- --locked --features consumer
target/debug/hopper compile --emit manifest --package hopper-derived-facts --out "$build/policy/manifest.json"
target/debug/hopper compile --emit manifest --package hopper-derived-facts --features consumer --out "$build/consumer/manifest.json"
for role in policy consumer; do
  target/debug/hopper compile --emit ts "$build/$role/manifest.json" --out-dir "$sdk/$role"
  node "$sdk/node_modules/typescript/bin/tsc" --strict --skipLibCheck --target ES2020 --module Node16 --outDir "$sdk/$role/js" "$sdk/$role/index.ts"
done
node scripts/test-derived-facts.cjs "$build" "$sdk"
archive=audit/derived-facts-2026-11-29
node scripts/test-derived-facts.cjs "$archive" "$sdk" "$sdk" --replay "$archive/localnet.json" "$archive/crosscheck-localnet.json"
node scripts/replay-account-facts.cjs "$sdk" audit/account-facts-2026-11-29 "$sdk" --report "$archive/balance-regression.json"
```
