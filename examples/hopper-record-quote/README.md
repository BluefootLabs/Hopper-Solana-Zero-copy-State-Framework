# Quote an order from a shared catalog

Two buyers can use the same catalog at the same time. Each buyer signs for their own order. The handler reads the price, shipping charge and prior total, then writes one new total.

```rust
#[records(Catalog.prices, unit = shop[item], shipping = shop[zone])]
#[records(Orders.totals, previous = buyer[prior_id], mut total = buyer[order_id])]
```

Each group names an indexed field. A plain binding gives the handler `&T` and `mut` gives it `&mut T`. The element types can differ across layouts. Here a catalog cell holds a 32-bit price and an order cell holds a 64-bit total. `shop` selects the catalog the buyer wants to use. Only the shop signer can publish prices in that namespace. [Complete program](src/lib.rs)

The TypeScript builder derives the account list in group order, then in first-use order within each group. A page becomes writable if any selected record on it is mutable. The program checks its address, owner and layout, then borrows that page once. Two names can read the same cell. A mutable binding needs exclusive access to its cell, including when another name would only read it. The check uses resolved IDs, so it also covers two distinct arguments with equal values.

```ts
const quote = createQuoteWithRecords(
  { item: 35n, zone: 35n, priorId: 36n, orderId: 40n, quantity: 3 },
  { shop, buyer },
  programId,
);
const records = describeInstructionCalls(quote, programId).recordBorrows;
```

Here the unit price and shipping charge use the same catalog cell. The prior and new order totals occupy different cells on the same writable page. The inspector reports `writable: false` and `pageWritable: true` for the prior total. That distinction also matters when another instruction in the transaction promotes a page to writable.

## Start with empty pages

Solana locks whole accounts. If two buyers' transactions write different cells of a common page, they still contend for that page. In this example each buyer's namespace produces a different order page, and the common catalog stays read-only.

1. The shop derives a catalog page using `resolveIndexedRecord("Catalog", programId, shop, item).page` and signs `open_catalog` to create it.
2. The buyer derives their order pages with `resolveIndexedRecord("Orders", programId, buyer, id)` and signs `open_orders` once per distinct page.
3. The shop calls `createPublishPriceWithRecords` with a price and item ID. The buyer calls `createQuoteWithRecords` with the desired quantity. The handler checks arithmetic overflow.

## Read records published by other programs

Build with `external-catalogs` to quote against two catalog programs. Both publish the same `Catalog` layout and use the same shop namespace. A literal program address after `@` identifies whose record the consumer expects. The two IDs below are local test deployments.

```rust
#[records(Catalog.prices @ "CQ5hfvqgz8zq5uQB76h51atbVpMSS7qsYezFhp3VYywq", unit = shop[item])]
#[records(Catalog.prices @ "5EUs3Q13owixUbjaMpE37DkB9sNqEdGr97DezYthGAkC", shipping = shop[zone])]
#[records(Orders.totals, mut total = buyer[order_id])]
```

The buyer supplies logical IDs, quantity and a price limit. The SDK derives each catalog page under its producer and the order page under the consumer. The on-chain program checks the canonical address, account owner and layout before the Rust body can read a value. Each imported value is a shared reference. The consumer needs neither a CPI nor the publisher’s executable account to read it. A publisher changes its own price by executing its own instruction.

On Agave 4.4.2 localnet, two buyers each read unit price 7 and shipping 2. Each signed for quantity 3 and stored 23. Their complete messages shared four read-only keys and had zero shared keys writable by either transaction. The first buyer then signed a transaction with the shop that set the unit price to 11 and recorded 35. A subsequent attempt to raise the price to 13 crossed the buyer’s limit. Both the price and order retained their previous values. The validator also rejected swapped producer pages, a correct PDA owned by the other producer, and a correctly owned page with a different layout header. [Finalized transactions and page bytes](../../audit/record-producers-2026-11-29/specialized-localnet.json)

The compiler can directly borrow the cell when a group names one record. On this fixture that reduced each standalone quote from 3,000 to 2,774 CU and the successful price-update-plus-quote from 4,318 to 4,005 CU. Both builds used the same instruction bytes, account keys, privileges and manifest. PDA bumps and surrounding instructions affect the totals. [Generic compiler run](../../audit/record-producers-2026-11-29/generic-localnet.json) · [Verify message signatures and compare both runs](../../scripts/compare-record-producer-runs.cjs)

### Reproduce the cross-program run

Run these commands from the framework checkout with the workspace CLI, Agave 4.4.2, `cargo build-sbf`, Node.js and npm on your path. Both ELF files have the same name, so each build gets its own directory. The client build directories must be new or empty.

```sh
example=examples/hopper-record-quote/Cargo.toml
build=target/producer-quote
sdk=target/producer-sdk
cargo build-sbf --arch v3 --manifest-path "$example" --sbf-out-dir "$build/publisher" -- --locked
cargo build-sbf --arch v3 --manifest-path "$example" --features external-catalogs --sbf-out-dir "$build/consumer" -- --locked
hopper compile --emit manifest --package hopper-record-quote --out "$build/publisher/manifest.json"
hopper compile --emit manifest --package hopper-record-quote --features external-catalogs --out "$build/consumer/manifest.json"
npm install --prefix "$sdk" @solana/web3.js@1.98.4 typescript@7.0.2
for program in publisher consumer; do
  hopper compile --emit ts "$build/$program/manifest.json" --out-dir "$sdk/$program"
  node "$sdk/node_modules/typescript/bin/tsc" --strict --skipLibCheck --target ES2020 --module Node16 \
    --outDir "$sdk/$program/js" "$sdk/$program/index.ts"
done
HOPPER_PRODUCER_FIXTURE_SEED=record-access-v1 node scripts/test-record-producers.cjs \
  "$sdk/publisher/js/index.js" "$sdk/consumer/js/index.js" "$build"
```

The harness starts a private validator, checks both publisher deployments and the consumer against the built executables, and writes `producer-quote-localnet.json`. The seed selects repeatable local accounts for compute comparisons. To reproduce the generic compiler in a separate copy of this source tree, apply the [baseline patch](../../audit/record-producers-2026-11-29/generic-lowering.patch) there and run the same commands. The [comparison script](../../scripts/compare-record-producer-runs.cjs) takes the SDK dependency directory and the two receipt paths.

## Visit accounts in first-use order

Build the consumer with `--features account-streams`. The buyer signs for an ordered list of updates. The two publishers supply the unit price and shipping charge. Each distinct orders page appears once in the remaining accounts, in the order the rows first use it. Each 14-byte row carries a one-byte page selector, a one-byte slot, a quantity and a limit. The visitor admits each page once and retains its zero-copy borrow for later rows.

```rust
Orders::visit_indexed_pages_mut::<8, _>(
    &ctx.remaining_accounts(), ctx.program_id(), accounts.buyer.key(),
    pages.as_slice(), rows.as_slice(), |row| (row.page, row.slot),
    |_, row, total| {
        total.set(quoted_total(unit, shipping, row.quantity.get(), row.limit.get())?);
        Ok(())
    },
)
```

The same runtime visitor also powers `check_debits` on classic SPL Token accounts. The buyer signs and supplies a mint and a list of proposed debits. Admission validates the account, mint, wallet authority and initialized state, then records the available amount. Each signed row subtracts from that holding's remaining budget with checked arithmetic. A later row can refuse even when each individual debit would fit. This instruction checks affordability at execution time. A transfer earlier in the transaction changes the amount it sees.

On the same local Agave 4.4.2 binary, eight orders with eight distinct writable pages used 9,316 CU through the stream and 17,194 CU as individual packed quotes. A 47-row workload alternating across three pages used 6,424 CU. [Signed controls and reproduction](../../audit/account-streams-2026-11-29/README.md) · [Generated client guide](../../docs/CLIENT_GENERATION.md#process-interleaved-account-updates)

## Process orders by page

Build the consumer with `--features page-runs`. The buyer signs for each page. A `quote_page` instruction borrows the two publishers' prices, then visits an ordered slice of orders on the buyer's writable page. Each 13-byte row carries a slot, quantity and limit. The client supplies the page number once. The compiler-generated layout method checks that page and recovers the original order ID for each row. The scalar and page handlers use the same `quoted_total` function.

```rust
Orders::visit_indexed_page_mut(
    ctx.accounts.orders.as_account(), ctx.program_id(), ctx.accounts.buyer.key(),
    number, rows.as_slice(), |row| row.slot,
    |_id, row, total| {
        total.set(quoted_total(unit, shipping, row.quantity.get(), row.limit.get())?);
        Ok(())
    },
)
```

The input `BoundedSlice<'_, QuoteRow, 64>` borrows the instruction bytes. The SDK accepts each custom POD row as an exact-width byte array. `planIndexedRuns` takes the logical order IDs and returns runs in input order. A revisit to an earlier page starts a new run. Different instructions or protocols can choose their own row types and apply their own policy to the full record ID. [Client API](../../docs/CLIENT_GENERATION.md#process-ordered-records-on-a-page)

On a local Agave 4.4.2 validator, publishing a price and quoting 47 orders took 96,796 CU with individually packed quotes. Three ordered page instructions did the same work for 7,531 CU with the same account grants and final page bytes. Six page instructions quoted 96 distinct orders for 14,202 CU. A refusal on the last order rolled back all six pages and the price. [Signed transactions and production workload comparison](../../audit/indexed-page-runs-2026-11-29/README.md)

## Pack addresses across a transaction

Build the consumer with `--features packed-addresses`. The shop is a Rust `Address` used to select both publishers’ catalogs. Publishing a price also brings the shop's public key into the transaction. Opt into reusing that key with `#[account_key_arg(shop, tag = 4)]` on the existing `#[instruction(0)]` handler. Reserve an unused discriminator and one extra account slot for the trailing-key form.

The original builder still takes `{ shop, item, zone, orderId, quantity, limit }`. Before signing, the generated SDK can try a different encoding for each quote in a batch. `fitAddressArguments` measures the complete transaction and stops when it fits. `packAddressArguments` packs every eligible call. The payer and account metas determine which keys are available. A standalone quote whose shop key is otherwise absent keeps its ordinary encoding. For a separate example without record access, the same fixture applies this declaration to `verify_buyer`, whose context requires a signer.

On Agave 4.4.2 localnet, a price publication plus 47 order updates occupied 4,104 bytes in Solana v1. Fitting changed the first quote, finalized at 4,074 bytes and used 94,814 CU. Packing every quote used 2,694 bytes and 96,608 CU. Refusing the last packed quote rolled back the earlier writes across all three order pages and the publication. [TypeScript example](../../docs/CLIENT_GENERATION.md#pack-address-arguments) · [Signed transactions, controls and reproduction](../../audit/account-key-arguments-2026-11-29/README.md)

## Pass a catalog address as data

The shop signs when publishing prices. A buyer quoting those prices needs the shop address to select the catalog, and the buyer's own signature to update the order. Build the consumer with `--features address-catalogs` to express those two requirements independently.

```rust
#[records(Catalog.prices @ "CQ5hfvqgz8zq5uQB76h51atbVpMSS7qsYezFhp3VYywq", unit = arg(shop)[item])]
```

Declare `shop: Address` as a handler argument. The generated `createQuoteInstruction` accepts `shop` in the argument object and `buyer` in the accounts object. It adds the catalog and order pages. The program uses the supplied address in the publisher's PDA derivation and verifies the page owner and layout before borrowing its bytes. The address conveys no authority. Keep a signer or a typed account whenever the rule depends on a signature or account contents.

This choice changes the consumer instruction ABI. Regenerate the consumer client and coordinate deployment with callers. The two catalog publishers and the stored order layout can be reused. [Signed comparison and replay](../../audit/address-namespace-2026-11-29/README.md)

## Reproduce the transaction and account checks

Use the Hopper CLI built from this workspace, a Node project containing TypeScript and `@solana/web3.js` 1.x, and an Agave validator with `CreateAccountAllowPrefund` enabled. The run below used Agave 4.0.0 on Linux. Set `HOPPER_QUOTE_VALIDATOR` to the validator executable if it is outside your path. An Agave 2.3.13 validator can execute quotes against existing pages with an sBPF v0 build, but rejects the System Program instruction that opens a fresh page. The script generates and strictly compiles the TypeScript SDK before building the instructions.

```sh
cargo build-sbf --arch v3 --manifest-path examples/hopper-record-quote/Cargo.toml --sbf-out-dir target/record-quote/build -- --locked
hopper compile --emit manifest --package hopper-record-quote --out target/record-quote/build/manifest.json
node scripts/test-record-quote.cjs /path/to/hopper /path/to/node-project target/record-quote/build --validator
```

The validator run uses a fresh local ledger and signs with ephemeral test accounts. It checks complete page contents for successful and refused quotes, then creates a fresh catalog and order page through the program. Two buyer messages with independent payers share zero conflicting keys. A control that marks the shared catalog writable introduces one conflict. This comparison measures account locks. The host's fee payer, other instructions, or a buyer reusing the same output can change the result.

All 14 signed transactions finalized on the local validator. With price 7, quantity 3, shipping 7 and an initially empty prior total, the buyer's fresh quote stored 28. The harness compared every byte in both freshly created pages against independent buffers. The ten existing-page cases also ran through Mollusk with the same sBPF executable and account contents. Their compute unit counts matched the validator in every case. PDA bumps and the input accounts affect these costs. [Finalized local receipts and account bytes](../../audit/record-quote-2026-11-29/quote-localnet.json) · [Exact account inputs](../../audit/record-quote-2026-11-29/quote-fixture.json)

For a Mollusk replay, run the Node command without `--validator`, set `HOPPER_QUOTE_BUILD` to the build directory, and run `cargo test --locked -p hopper-framework-verifier --test record_quote_sbf -- --ignored --nocapture`. To replay the archived run exactly, copy its `quote-fixture.json` into the directory with the matching executable. [Generated-client and validator checks](../../scripts/test-record-quote.cjs) · [Compiled-program replay](../../bench/framework-comparison/verifier/tests/record_quote_sbf.rs)

Two additional sBPF fixtures exercise the boundaries of the declaration. One binds 64 records on one and two pages. The other keeps shared references from 40 separately typed accounts alive in a single handler and checks a sum that depends on every record. It loads the accounts directly into Mollusk. A transaction with that many separate account addresses may need an address lookup table to fit its message size limit. [64-record fixture](../../bench/record-borrows/program/src/lib.rs) · [40-layout fixture](../../bench/record-borrows/program/src/many_layouts.rs)

The scheduler replay verifies signatures, instruction arguments, account roles and the three success receipts before using the compiled Agave lock implementation. The buyer quotes are eligible for separate workers in either order. Granting the catalog a write lock in one buyer's signed transaction prevents that assignment in both orders.

```sh
python scripts/replay-record-scheduler.py /path/to/agave audit/record-quote-2026-11-29/quote-localnet.json
```

Use revision `0690accd0cc17cda77bdac9b38b85e425d4428ec` of Agave or a checkout with the same verified lock source. This test checks worker eligibility. It does not observe the local validator's worker assignments.
