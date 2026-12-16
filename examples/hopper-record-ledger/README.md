# Write a settlement over named records

The issuer keeps an internal ledger addressed by balance ID. A settlement debits a source, pays a recipient and credits a fee balance. All three balances can live on one Solana account, on separate accounts, or on two accounts in any combination. The handler uses the same Rust body in each case. This example uses the unreleased Hopper workspace.

```rust
#[instruction(2)]
#[records_mut(Book.balances, source = issuer[from_id], recipient = issuer[to_id], fees = issuer[fee_id])]
pub fn settle(ctx: Ctx<Ledger>, from_id: u64, to_id: u64, fee_id: u64, amount: u64, fee: u64) -> ProgramResult {
    let net = amount.checked_sub(fee).ok_or(ProgramError::InvalidInstructionData)?;
    source.checked_sub_assign(amount)?;
    recipient.checked_add_assign(net)?;
    fees.checked_add_assign(fee)
}
```

Each name binds a mutable reference to one element of the indexed field. The account context requires the issuer to sign. Before entering the body, Hopper verifies the canonical pages, owner, layout, write privileges and distinct record locations. It borrows each page once and splits the borrowed slice to expose the named cells. If the last credit overflows, Solana rolls back the earlier writes in the failed instruction. [Program](src/lib.rs)

## Build the instruction

```sh
hopper compile --emit manifest --package hopper-record-ledger --out book.json
hopper compile --emit ts book.json --out-dir generated/book
```

```typescript
import { createSettleInstruction, describeInstructionCalls } from "./generated/book";

const ix = createSettleInstruction(
  { fromId: 8n, toId: 1n, feeId: 4n, amount: 17n, fee: 3n },
  { issuer },
  programId,
);
const records = describeInstructionCalls(ix, programId).recordBorrows;
```

The builder includes each writable page at its first occurrence. With the four-lane layout, the source and fee for this call share page zero. The recipient is on page one. The inspector resolves the names, namespaces, IDs, pages and slots from the instruction and the matching manifest. An ID whose wire offset the inspector cannot resolve causes inspection to fail. The `open` instruction initializes a page before its first use.

`#[records_mut]` takes named records of one indexed field. Namespaces can come from different context roles. An exclusive borrow requires distinct records, including when the amount is zero. For example, two players can rotate four card records using the same two slot IDs in their separate namespaces. [Four-record Rust test](../../tests/record_borrows_integration.rs)

The application selects its layout before deployment. This crate defaults to four lanes. The `linear` Cargo feature selects one. Pass the same feature set to the sBPF build and manifest export. Changing an existing deployment's placement requires moving its data.

## Smaller pages

The default build keeps the 16-byte header. Enable `packed-pages` to
combine `fixed_header` and `indexed` on the same Rust declaration.
Each page still holds 16 full-width balances. The header occupies 10 bytes,
so a page needs 138 bytes and 684,950 lamports at the measured rate.

```sh
cargo build-sbf --arch v3 --manifest-path examples/hopper-record-ledger/Cargo.toml -- --locked --features packed-pages
hopper compile --emit manifest --package hopper-record-ledger --features packed-pages --out book.json
hopper compile --emit ts book.json --out-dir generated/book
```

Add `linear` to both feature lists to use a single lane. The page PDAs
and bumps match the ordinary build with the same placement. The packed
fingerprint starts at byte 2 and the first balance at byte 10. Existing
accounts require an explicit migration at those addresses. Regenerate the
SDK with the matching manifest. The devnet replay in this example uses
the original 144-byte pages.
[Page and rent measurements](../../audit/account-domain-2026-12-15/README.md)

## Fit a ledger layout to its transactions

Suppose two settlements can run at the same time. One uses balances 0, 1 and 2. The other uses 4, 5 and 6. We can afford two pages. Keeping all six balances on one page forces both transactions to write the same account. Alternating even and odd IDs across two pages makes both transactions write *both* accounts.

Give Hopper a window containing the two transactions and their fee payers. The planner tests every slot-bit mask for this page size, including one that keeps each set of three together. From the workspace root:

```sh
ledger=examples/hopper-record-ledger
cargo run -q -p hopper-topology -- index-fit Book balances 16 "$ledger/settlements.workload.json"
cargo run -q -p hopper-topology -- index-fit Book balances 16 "$ledger/settlements.workload.json" --placement > "$ledger/settlements.placement.json"
cargo build-sbf --arch v3 --manifest-path "$ledger/Cargo.toml" -- --locked --features profiled
hopper compile --emit manifest --package hopper-record-ledger --features profiled --out book-profiled.json
hopper compile --emit ts book-profiled.json --out-dir generated/profiled-book
```

The `profiled` build declares `indexed(field = balances, placement = "settlements.placement.json")`. The checked-in result selects bit 2 of the slot (`pageMask: 4`). The program, manifest and SDK agree on where every ID lives. Changing the file changes the typed layout and its page addresses when the selected mapping changes. Plan a migration for existing accounts. The handler and the arguments to `createSettleInstruction` stay the same. [Workload](settlements.workload.json) · [Placement](settlements.placement.json) · [Rust declaration](src/lib.rs)

| Deployment | Pages opened | Pages per training settlement | Shared writable keys, training | Held-out pair | Shift to even/odd groups |
| --- | ---: | ---: | ---: | ---: | ---: |
| Linear | 1 | 1 each | 1 | 1 | 1 |
| Two alternating lanes | 2 | 2 each | 2 | 2 | 0 |
| Fitted | 2 | 1 each | 0 | 0 | 2 |

Agave 4.4.2 finalized 14 signed transactions per deployment on a local validator, including one v1 settlement on each. The held-out settlements used IDs 1, 2, 3 and 5, 6, 7. The workload's separate `validationWindows` contain a deliberately different pair, one using even IDs and the other odd IDs. The planner scores the frozen choice on those windows without allowing them to influence selection. In this case it predicts one conflicting pair and four page references. The validator receipts let you check the prediction against the two shared keys. A shared fee balance or a shared payer also preserved a conflict across all layouts.

A failed second instruction rolled back the first in all three builds. Each open page held 1,893,120 lamports. CU for the two training settlements totaled 2,628 (linear), 3,014 (alternating) and 2,657 (fitted). These three programs had distinct addresses and PDA bumps. The comparison measures account overlap and eligibility for separate Agave workers. Estimating throughput requires a concurrent load test. [Signed transactions and manifests](../../audit/settlement-placement-2026-11-29)

The input above is a small designed workload. To fit actual traffic, use the SDK generated from the deployment that processed it. Group successful messages into windows that represent opportunities to run concurrently. The fee payer, access to other layouts, and fixed accounts come from the compiled message. Supply the RPC's resolved lookup addresses for transactions using address tables. [SDK example and supported inputs](../../docs/CLIENT_GENERATION.md#capture-record-access-from-signed-messages)

To replay the archived signatures and predict the observed page counts and conflicts across all three deployments:

```sh
cargo build --locked -p hopper-cli -p hopper-topology
npm install --prefix target/placement-replay @solana/web3.js@1.98.4 @solana/kit@8.6.0 @solana/compat@8.6.0 typescript@5.7.2
node scripts/replay-settlement-placement.cjs target/debug/hopper target/debug/hopper-topology target/placement-replay
```

The replay also checks three historical public devnet settlements from the four-lane deployment. With a common payer and source balance, all three pairs conflict under all 16 masks. For that window the planner selects a single page. To test separate-worker eligibility directly, run the signed local transactions through the lock implementation in the Agave 4.4.2 release:

```sh
python scripts/replay-record-scheduler.py /path/to/agave-v4.4.2 audit/settlement-placement-2026-11-29/settlements-localnet.json
```

To repeat the validator run, build all three programs and their matching TypeScript clients. Run from the workspace root with Node 20.18 or newer, npm, the Hopper binaries, `cargo-build-sbf` and `solana-test-validator` on `PATH`. Use a fresh SDK directory for each export.

```sh
build=target/settlement-local
sdk="$build/sdk"
npm install --prefix "$sdk" @solana/web3.js@1.98.4 @solana/kit@8.6.0 @solana/compat@8.6.0 typescript@5.7.2
for mode in linear two-lane profiled; do
  cargo build-sbf --arch v3 --manifest-path examples/hopper-record-ledger/Cargo.toml --sbf-out-dir "$build/$mode" -- --locked --features "$mode"
  hopper compile --emit manifest --package hopper-record-ledger --features "$mode" --out "$build/$mode/manifest.json"
  hopper compile --emit ts "$build/$mode/manifest.json" --out-dir "$sdk/$mode"
  node "$sdk/node_modules/typescript/bin/tsc" --strict --skipLibCheck --target ES2020 --module Node16 --outDir "$sdk/$mode/js" "$sdk/$mode/index.ts"
done
node scripts/test-settlement-placement.cjs "$build" "$sdk"
```

## Compile record groups into two pages

Suppose one settlement needs balances 0, 1 and 2, and another needs 3, 4 and 7. They have different payers. With a budget of two ledger pages and one page per settlement, all 16 slot-bit masks miss at least one requirement. Ask the compiler for zero additional conflicting transaction pairs with `maxAdditionalConflicts: 0`. It derives a two-byte table from the training pair. The program and generated client use those bytes to address every logical ID. [Training and held-out workload](grouped.workload.json) · [Compiled placement](grouped.placement.json)

| Layout | Training pages per settlement | Training shared writable keys | Held-out pages per settlement | Held-out shared writable keys | Training CU, both settlements |
| --- | --- | ---: | --- | ---: | ---: |
| Linear | 1, 1 | 1 | 2, 2 | 2 | 2,628 |
| Alternating | 2, 2 | 2 | 2, 2 | 2 | 3,014 |
| Compiled groups | 1, 1 | 0 | 1, 1 | 0 | 3,717 |

The held-out pair uses 0, 19 and 20 versus 16, 3 and 4. All three builds opened two 144-byte pages at 1,893,120 lamports each. Sharing a fee balance or payer restored a conflict. Agave 4.4.2 finalized 37 local transactions across the three builds, including a signed v1 settlement per build. Both studied scheduler revisions admitted the independent grouped pairs on separate workers in either order. This measures lock eligibility. The ledger tests do not measure sustained throughput. [Full fit report, manifests and signed receipts](../../audit/grouped-placement-2026-11-29)

For each ID, divide by 16 to get its base page and take the remainder to get its slot. Slots 3, 4 and 7 flip the low bit of the base page. Every other slot keeps the base page. Flipping the same bit a second time recovers the original ID's base page. Two bytes cover the entire ID space with no on-chain directory. For smaller pages the compiled program can select the bit from one constant word. At identical program and page addresses the word implementation used 2,031 and 1,686 CU on the training settlements, down from 2,094 and 1,747 for byte lookup. The linear and alternating deployments use different addresses and PDA bumps. [Replay the matched messages and compare final state](../../scripts/replay-settlement-placement.cjs)

To reproduce, run the three-build validator procedure above with `build=target/grouped-local`, use `linear two-lane grouped` as the build modes and add `--grouped` to the validator command. The ledger handler and instruction arguments are the same for all three builds. Regenerate the placement and replay Agave's worker eligibility with:

```sh
cargo run -q -p hopper-topology -- index-fit Book balances 16 examples/hopper-record-ledger/grouped.workload.json --placement
node scripts/test-settlement-placement.cjs "$build" "$sdk" --grouped
python scripts/replay-record-scheduler.py /path/to/agave-v4.4.2 audit/grouped-placement-2026-11-29/settlements-localnet.json
```

## Choose a layout for ordered work

Give five credits the logical IDs `17, 5, 16, 1, 21` and fee payers `C, B, B, A, A`. There are two pages in either layout. `index-fit` selects alternating pages when minimizing conflicting pairs. The `dependencyDepth` objective selects linear pages. The generated SDK's `scheduleTransactions` groups the linear messages into `[0, 1]`, `[2, 3]`, `[4]`. The alternating layout takes four rounds. Each conflicting pair retains its input order. [Receipts and reproduction](../../audit/bubblegum-workload-2026-11-29/README.md)

## Reproduce the placement comparison

Run these commands from the workspace root with the source-workspace CLI and Solana build tools installed.

```sh
cargo build-sbf --arch v3 --manifest-path examples/hopper-record-ledger/Cargo.toml --sbf-out-dir target/record-borrows/four -- --locked
cargo build-sbf --arch v3 --manifest-path examples/hopper-record-ledger/Cargo.toml --sbf-out-dir target/record-borrows/one --features linear -- --locked
hopper compile --emit manifest --package hopper-record-ledger --out target/record-borrows/four/manifest.json
hopper compile --emit manifest --package hopper-record-ledger --features linear --out target/record-borrows/one/manifest.json
HOPPER_RECORD_BUILDS="$PWD/target/record-borrows" cargo test --locked -p hopper-framework-verifier --test record_ledger_sbf -- --ignored --nocapture
```

On PowerShell, set `$env:HOPPER_RECORD_BUILDS=(Resolve-Path target/record-borrows).Path` before running the Cargo test. [sBPF test and independent account decoder](../../bench/framework-comparison/verifier/tests/record_ledger_sbf.rs)

The largest supported declaration names 64 records in one indexed field. A regression program assigns each record its position in the declaration. The test gives it descending slots on one page, then interleaves descending slots across two pages. It compares all resulting bytes with an independent expectation and checks that a repeated ID leaves the initial pages intact. [64-record program and test](../../bench/record-borrows/program/src/lib.rs)

```sh
cargo build-sbf --arch v3 --manifest-path bench/record-borrows/program/Cargo.toml --sbf-out-dir target/record-borrows/limit -- --locked
HOPPER_RECORD_LIMIT_ELF="$PWD/target/record-borrows/limit/hopper_record_limit_fixture.so" cargo test --locked -p hopper-record-limit-fixture --lib -- --ignored --nocapture
```

## What ran on public devnet

The same four-lane executable processed all three settlements. Each transaction used the generated client, the same issuer, and the same settlement instruction. The IDs determined which pages had to be writable.

| Source, recipient, fee IDs | Writable ledger pages | Compute units | Finalized transaction |
| --- | ---: | ---: | --- |
| 8, 0, 4 | 1 | 1,686 | [View settlement](https://explorer.solana.com/tx/6Y24q89WNxJgvTkkWDsKqQwhwDB4hKY7T4fdLJqhkvgENKfnA4uDLTrSrqXG5ZLnPLAYrKKYZECsSmgyMn1UUSu?cluster=devnet) |
| 8, 1, 4 | 2 | 2,199 | [View settlement](https://explorer.solana.com/tx/iaURNwfL1eiom1RdgAK1doDSKkyfnFPdsHbnbSEsNvt9Nm2qB2BfJJHHyjaztUShELFJpHCU3dinzMPrg2rV7gF?cluster=devnet) |
| 8, 1, 2 | 3 | 3,074 | [View settlement](https://explorer.solana.com/tx/2tMUMXknYqTrSf3CPzzNQWSftseJDMpMRWKSvjgzcYwJ5AoqxJ3nt26s42Z1t4QmrstnPPPHTNjdoidVYgZRSieu?cluster=devnet) |

Three more finalized transactions exercised a last-credit overflow, a repeated mutable record and a reordered page list. All three returned their expected errors. At slot 527685667, an independent decoder read all 48 balances from the three 144-byte pages. The source held 51 of its original 100 units, and every balance matched the three successful settlements. Each initialized page held 1,381,760 lamports. The runner also compared the deployed program bytes with the local executable before and after the run. [Receipts, signed transactions and final balances](../../audit/named-records-2026-11-29/ledger-devnet.json) · [Verification script](../../scripts/test-record-ledger-devnet.cjs)

The devnet run used a common fee payer and measured compute per instruction. A separate offline check built complete transaction messages for two settlements, one touching IDs `8, 0, 4` and the other touching `1, 5, 9`. With independent fee payers, the one-lane layout gave the transactions one conflicting page. Four lanes gave them zero conflicting keys. Giving both transactions the same fee record or the same fee payer introduced a conflict again. These counts describe the writable account sets. Network throughput still needs a sustained workload. [Rebuild the signed messages and compare the locks](../../scripts/test-record-transition-client.cjs)
