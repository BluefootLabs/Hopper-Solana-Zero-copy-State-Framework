# Reusing an account check across Solana programs

This archive records the first account-fact implementation. Its signed messages and account snapshots can still be replayed offline. Building the current workspace runs the same workload with the newer verifier. At eight consumers that build measured 3,949 CU. [Current regression measurements](../derived-facts-2026-11-29/README.md#measured-results)

Eight separately deployed consumers each recorded the sum of four classic SPL Token holdings. Reading and validating the holdings in each program used 7,696 CU. Verifying the sum once and consuming it eight times used 3,893 CU. The shared form took 136 more signed bytes. Each consumer received the Instructions sysvar and its own output account. A second consumer imported a successful `ApproveChecked` from the standard SPL Token program. [Programs](../../examples/hopper-account-facts/src/lib.rs) · [Signed transactions and finalized accounts](localnet.json)

## Where sharing pays

| Consumer programs | Direct CU | Shared CU | Direct signed bytes | Shared signed bytes |
|---:|---:|---:|---:|---:|
| 1 | 962 | 1,163 | 337 | 480 |
| 2 | 1,924 | 1,553 | 410 | 552 |
| 4 | 3,848 | 2,333 | 556 | 696 |
| 8 | 7,696 | 3,893 | 848 | 984 |

The local Agave 4.4.2 validator loaded a verifier and a separate consumer executable. The eight consumer deployments used the same executable and each owned its own output. The direct and shared paths both checked the record's wallet and mint and produced the same full buffers. Before each measurement, real SPL transfers and direct captures set every measured output to 99 and restored the four holdings' sum to 100. Each measured transaction then updated all measured outputs to 100. Costs include complete signed v0 transactions. The shared form adds a verifier program, the Instructions sysvar and a 72-byte statement. It retains the source accounts and their transaction-wide locks. [Local fixture](../../scripts/test-account-facts.cjs)

For v1, the same eight consumer deployments wrote **24 distinct outputs**. The direct path used **23,088 CU and 1,538 signed bytes**. The shared path used **10,133 CU and 1,659 signed bytes**. Both forms moved all 24 records from 94 to 95. Solana Kit measured the equivalent v0 drafts at 1,504 and 1,624 bytes respectively before signing, including signature space. These drafts used inline account keys. Neither fit v0's 1,232-byte packet without changing its representation. An intervening SPL transfer invalidated the v1 assertion and rolled back.

## What an independently deployed consumer checks

Two isolated ledgers with different genesis hashes each finalized 41 signed transactions, including 14 expected refusals. The rebuilt CLI generated the clients for the primary archive. In the cross-check, an earlier CLI generated the instruction builders and the current transaction-planning module supplied the lookup. The two builds emitted identical manifests and instruction builders. Both ledgers reproduced all transaction sizes, CU counts, outcomes and final account buffers. An additional build reproduced both sBPF executables. [Second ledger receipts](crosscheck-localnet.json)

The consumer pins the issuer, exact discriminator, typed argument size and source count. The assertion must precede the consumer's top-level instruction. For every source granted write access, the consumer checks the interval after the assertion through its own outer instruction. A possible write in that interval requires another verification. The issuer establishes the meaning of success. Consumers bind the signed information to the record they intend to update. [Framework implementation](../../crates/hopper-core/src/check/account_fact.rs)

The validator accepted a transfer before verification, a transfer after consumption, and an unrelated transfer between the two. A transfer against a source between verification and consumption caused the transaction to roll back. After a fresh assertion, a top-level consumer and a second consumer reached by CPI could both record 95. An outer instruction that received a writable source was rejected even when it passed only the sysvar and the output record to the inner consumer. In another control, a later transfer promoted an outer account requested as read-only to writable and the consumer correctly refused it. [Host contract test](../../tests/account_facts.rs) · [Independent replay](../../scripts/replay-account-facts.cjs)

## Existing SPL Token issuer

The Token Program's single-signer `ApproveChecked` succeeds after checking the holding, mint precision and authority, then setting the delegate and allowance. Hopper's consumer checks all four account identities and the owner's signer grant. Observing an approval of seven before revocation preserved the observation while the live delegation was cleared. An intervening revoke, a different delegate and a different SPL operation each caused the transaction to fail. The last successful approval set a 17-unit allowance on a holding with five tokens. The finalized SPL bytes and Hopper's separate record both contained 17. [SPL instruction semantics](https://github.com/solana-program/token/blob/38de8d10be18f0d58d764aba768258c697a9984b/program/src/processor.rs#L344)

## Reproduce

Use Rust, Node, Solana build tools and an Agave 4.4.2 test validator. The fixture initializes accounts in an isolated local ledger and checks the loaded binaries against the build. Set `HOPPER_QUOTE_VALIDATOR` to the validator executable when it is outside PATH.

```sh
cargo build --locked -p hopper-cli
build=target/reproduce-account-facts
sdk=$build/sdk
example=examples/hopper-account-facts/Cargo.toml
npm install --prefix "$sdk" @solana/web3.js@1.98.4 @solana/spl-token@0.4.14 @solana/kit@8.6.0 @solana/compat@8.6.0 typescript@7.0.2
cargo build-sbf --arch v3 --manifest-path "$example" --sbf-out-dir "$build/issuer" -- --locked
cargo build-sbf --arch v3 --manifest-path "$example" --sbf-out-dir "$build/consumer" -- --locked --features consumer
target/debug/hopper compile --emit manifest --package hopper-account-facts --out "$build/issuer/manifest.json"
target/debug/hopper compile --emit manifest --package hopper-account-facts --features consumer --out "$build/consumer/manifest.json"
for role in issuer consumer; do
  target/debug/hopper compile --emit ts "$build/$role/manifest.json" --out-dir "$sdk/$role"
  node "$sdk/node_modules/typescript/bin/tsc" --strict --skipLibCheck --target ES2020 --module Node16 --outDir "$sdk/$role/js" "$sdk/$role/index.ts"
done
node scripts/test-account-facts.cjs "$build" "$sdk"
node scripts/replay-account-facts.cjs "$sdk"
```

The live runner writes `localnet.json` into the build directory. The replay reads the checked-in archive by default and verifies the Ed25519 signatures, operations, CPI accounts, refusal positions, final holdings and observations. The dedicated public devnet payer had zero lamports at finalized commitment on November 29. The Hopper program execution measurements here came from the local validator. [Issuer manifest](issuer-manifest.json) · [Consumer manifest](consumer-manifest.json)
