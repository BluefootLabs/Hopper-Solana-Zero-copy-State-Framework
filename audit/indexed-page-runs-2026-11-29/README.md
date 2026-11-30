# Quote an ordered list with one borrow per page

A price publication and 47 distinct orders fit in a signed 1,196-byte v0 transaction on local Agave 4.4.2. The buyer supplied the physical page number once per run and a one-byte slot for each order. The visitor makes the full ID available to the callback. The quote uses the cell, quantity and limit, so its measured CU permits the compiler to eliminate unused ID arithmetic. This measurement uses the unreleased Hopper source workspace. [Example Rust program](../../examples/hopper-record-quote/src/lib.rs) · [Generated manifest](manifest.json)

## What finalized

All rows include the price publication. The 47-order controls use the same consumer executable, signers, publishers, order IDs, quantities, limits and transaction account privileges. Signed bytes include the signatures. CU covers the complete successful transaction. [Receipts, rejected wire and final account bytes](localnet.json)

| Orders | Encoding | Instructions | Signed bytes | CU |
|---:|---|---:|---:|---:|
| 47 | v1, ordinary quotes | 48 | 4,104 | RPC rejected size |
| 47 | v1, pack one address to fit | 48 | 4,074 | 94,910 |
| 47 | v1, pack every eligible address | 48 | 2,694 | 96,796 |
| 47 | v1, three page runs | 4 | 1,207 | 7,531 |
| 47 | v0, three page runs | 4 | 1,196 | 7,531 |
| 47 | v1, alternating pages, individual packed quotes | 48 | 2,694 | 96,796 |
| 47 | v1, alternating pages, one row per page instruction | 48 | 2,835 | 100,415 |
| 96 | v1, six page runs | 7 | 2,051 | 14,202 |

The six runs touched 96 distinct IDs in descending slot order on fresh pages 30 through 35. The individual form for those inputs requires 97 instructions. Kit rejected that draft at the v1 limit of 64, before serialization. The replay independently rebuilds its intended account grants from the instruction builders. All 50 landed transactions in this run finalized, including 19 expected instruction failures. [Agave release](https://github.com/anza-xyz/agave/releases/tag/v4.4.2) · [SIMD-0385 instruction limit](https://github.com/solana-foundation/solana-improvement-documents/blob/7a56bc9241056930caa2312bf0c8790a6799bccf/proposals/0385-transaction-v1.md#L101)

The alternating-page control changes only the order of the workload, keeping each quantity and limit paired with its original ID. Each transaction visited pages 20, 21 and 22 in rotation. Every record still finalized to the same value. Without consecutive rows on the same page, individual packed quotes saved 141 signed bytes and 3,619 CU over singleton page runs. The SDK preserves the supplied order so the application can choose the individual entrypoint for these rows.

## Which checks were shared

The program opens each publisher's catalog record once per instruction. It derives the buyer's canonical orders page, checks its owner, write privilege and layout, and borrows it once. Each row is a slot, a four-byte quantity and an eight-byte limit. The callback sees the full record ID and a reference to its cell. A caller that submitted slots 0, 1 and 0 in that order left the third row's value in slot 0. The host tests also check opaque four-byte cells and recovery of ID `u64::MAX`. [Layout code](../../crates/hopper-macros-proc/src/state/index.rs) · [Host tests](../../tests/record_borrows_integration.rs)

The validator refused a missing buyer signature, a read-only orders account, a different canonical page, an invalid slot after a valid row, an empty run and a number outside the representable page range. In a separate transaction the price rose from 11 to 12 and the last of 96 signed limits refused. The validator reported an error at instruction 6. The harness reread the six complete page buffers and both catalogs at finalized commitment. The buyer retained every previous total and the unit price remained 11. A 47-order control checked the corresponding rollback at instruction 3. [Validator harness](../../scripts/test-indexed-page-runs.cjs) · [Signed-message replay](../../scripts/replay-indexed-page-runs.cjs)

One run is one application instruction. Its author decides which checks can span rows, how repeated IDs behave and how errors propagate. An instruction that performs a CPI, emits an event per call, or inspects its position in the transaction can have different observable behavior when grouped. The quote example reads two prices and writes one checked total per row. Its custom POD rows are encoded explicitly in TypeScript. Its two publisher inputs appear in the named-record inspector. The output page is an explicit account and its row IDs are available through the layout inverse.

The host suite also exercises an eight-slot compact ticket layout with a sparse routing mask. Ticket IDs 16 and 52 share a canonical page. A rule permitting IDs 16 through 23 accepts ticket 16 and rejects ticket 52. The next row sees an earlier claim and can refuse a duplicate. [Ticket application rule](../../tests/record_borrows_integration.rs)

## Where page grouping failed

We took a snapshot of 100 recent signatures mentioning Phoenix, selected the three slots with the most successful signatures in that snapshot (latest slot breaks a tie), and scanned every successful transaction in those finalized blocks for top-level Phoenix multiple-order packets. We found 11 packets with 43 orders across seven markets. Every matching signature and packet was decoded from signed transaction bytes. Refetching all three blocks reproduced the archive, including the resolved lookup addresses. The slots were selected for activity, so the results describe this sample. [Archived signed mainnet transactions and selection input](phoenix-mainnet.json) · [Phoenix packet processor](https://github.com/Ellipsis-Labs/phoenix-v1/blob/6ae54af5f07f4d0ae8430b08cbe81d10432cd34c/src/program/processor/new_order.rs#L68)

We treated the price tick as a candidate record ID and kept each bid and ask side in its original order. On the quote example's 16-slot, four-lane geometry, the 43 orders required **43 runs**. We also tried all 511 supported combinations of page size and XOR mask. The best across the entire sample joined just one adjacent pair. Selecting on the earliest block chose 256 slots and mask 48, which joined zero pairs on the two held-out blocks. The closest adjacent prices on the same side differed by 1,827 ticks. A one-bit compiled bank placement can only exchange two adjacent physical pages of at most 256 slots, ruling out a join for that family. Phoenix operates on a shared market with a different data model. These are placement calculations over its inputs. The Hopper CU figures above come from the quote program. [Offline search and RPC verification](../../scripts/replay-phoenix-orders.cjs)

We tested a further placement hypothesis offline. Use XOR differences between adjacent price IDs to define which IDs can share a page. Five independent differences in the earliest block span 32 slots and cover all seven training pairs. They cover zero of the 14 pairs in the other blocks. This experimental calculation lives in the research replay.

There is still common work in those signed orders. Each Phoenix packet supplies a single market and trader context for all of its bids and asks. The 43 rows occupy 11 such instruction contexts. Its processor checks cross-side prices and applies the signed failure policy, so simply grouping or reordering generic scalar calls would change semantics. This suggests testing whether a Hopper program can declare which reads and authorization checks span an ordered stream even when successive outputs live on different pages. [Phoenix multiple-order processing](https://github.com/Ellipsis-Labs/phoenix-v1/blob/6ae54af5f07f4d0ae8430b08cbe81d10432cd34c/src/program/processor/new_order.rs#L504)

## Reproduce

From the repository root, use a POSIX shell, Rust, Solana build tools, Node, and an Agave 4.4.2 test validator on PATH. The SDK directories must be new or empty. Set `HOPPER_QUOTE_VALIDATOR` to an absolute validator path when using a separate installation. The local validator funds isolated fixture accounts at genesis.

```sh
cargo build --locked -p hopper-cli -p hopper-topology
build=target/indexed-page-run
sdk=$build/sdk
example=examples/hopper-record-quote/Cargo.toml
npm install --prefix "$sdk" @solana/web3.js@1.98.4 @solana/kit@8.6.0 @solana/compat@8.6.0 typescript@5.7.2
cargo build-sbf --arch v3 --manifest-path "$example" --sbf-out-dir "$build/publisher" -- --locked
cargo build-sbf --arch v3 --manifest-path "$example" --sbf-out-dir "$build/consumer" -- --locked --features page-runs
target/debug/hopper compile --emit manifest --package hopper-record-quote --out "$build/publisher/manifest.json"
target/debug/hopper compile --emit manifest --package hopper-record-quote --features page-runs --out "$build/consumer/manifest.json"
for role in publisher consumer; do
  target/debug/hopper compile --emit ts "$build/$role/manifest.json" --out-dir "$sdk/$role"
  node "$sdk/node_modules/typescript/bin/tsc" --strict --skipLibCheck --target ES2020 --module Node16 --outDir "$sdk/$role/js" "$sdk/$role/index.ts"
done
HOPPER_PRODUCER_FIXTURE_SEED=namespace-ab-1 node scripts/test-record-producers.cjs "$sdk/publisher/js/index.js" "$sdk/consumer/js/index.js" "$build" --identity-check "$sdk"
node scripts/replay-settlement-placement.cjs target/debug/hopper target/debug/hopper-topology "$sdk"
node scripts/replay-phoenix-orders.cjs "$sdk" "$sdk"
node scripts/replay-phoenix-orders.cjs "$sdk" "$sdk" --refetch
```

The validator writes a fresh `producer-quote-localnet.json` under the build directory. The replays read the archived evidence. The optional refetch reads three public mainnet blocks from `SOLANA_MAINNET_RPC` or the public endpoint. The dedicated public devnet payer had zero SOL and its faucet request was declined on November 29. [Devnet status](../account-key-arguments-2026-11-29/README.md#reproduce)
