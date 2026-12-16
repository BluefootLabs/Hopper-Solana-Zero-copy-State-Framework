# Address inventory by catalog number

Merchants identify stock by a 64-bit catalog number. Declare how a restock changes that item and Hopper generates the checked on-chain update and a TypeScript builder that locates the item. The application chooses how to distribute its stock across Solana accounts before deployment. This API is in the unreleased source workspace.

```rust
#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 96, indexed(field = stock, lanes = 4))]
pub struct Inventory {
    pub stock: [WireU64; 16],
}
```

The restock handler declares one exact change. Its typed account context requires the merchant's signature and a writable inventory page. Hopper checks the page PDA against the program, merchant and catalog ID, checks ownership and layout, then adds the quantity in place with overflow checking.

```rust
#[instruction(1)]
#[transition(credit(page.stock[merchant, id]) = quantity)]
pub fn restock(ctx: Ctx<Adjust>, id: u64, quantity: u64) -> ProgramResult {}
```

A new page needs one initialization. The separate `open` instruction's context creates it at `indexed_page(merchant, id)` when it binds. For handwritten logic, the same layout exposes `read_indexed` and `update_indexed`. [Complete program](src/lib.rs)

## Build and route a transaction

```sh
hopper compile --emit manifest --package hopper-indexed-inventory --out inventory.json
cargo run -p hopper-topology -- index-plan inventory.json Inventory examples/hopper-indexed-inventory/workload.json
cargo run -p hopper-topology -- index-route inventory.json Inventory Ert1AS51rCmuXNsCSdTDnWCwSTrW7JP36deNmCHUiWHB 4sbBUbY71JFeA4kJckBmNnTADiFu4jtu84Gzev52ZEhn 18446744073709551615
```

The last command uses the deployed example and its merchant. It resolves the maximum `u64` ID to page `8gTzfC9RD92qHeWBfTqdETtsjcBDbn8bKQ9BXGgfDcX`, slot 15. Supply that page and the signing merchant to the restock instruction. A previously unopened page needs one initialization and a rent deposit. [Exported manifest](../../audit/indexed-state-2026-11-28/inventory-manifest.json) · [Finalized restock](https://explorer.solana.com/tx/5nhPAEAKg8hSyG3eNcM82sUbNgE1DNM6SupEjAbhjYqFq1fyw2PQV3HD2yDCDagF9zsapbB8vyMhz3r9NW79xgc5?cluster=devnet)

Generate an importable TypeScript SDK with `hopper compile --emit ts inventory.json --out-dir generated/inventory`. Pass IDs and quantities as `bigint` so the upper end of the integer range stays exact.

```typescript
import { createRestockTransition } from "./generated/inventory";

const id = 18446744073709551615n;
const instruction = createRestockTransition({ id, quantity: 13n }, { merchant }, programId);
```

## Choose a layout before deployment

Each inner array in the workload is a window of potentially concurrent transactions in one namespace. Each transaction writes one ID. The planner compares supported lane counts within `maxPages`, minimizing conflicting pairs, then pages, then favoring the declared layout. On the sample, one lane has twelve conflicting pairs across four pages. Four lanes have two across four pages. Both remaining pairs write the same IDs. Other accounts in the transaction, including its fee payer, can introduce additional conflicts. [Sample workload](workload.json)

The example defaults to four lanes. For one lane, pass `--features linear` to **both** `cargo build-sbf` and `hopper compile --emit manifest --package hopper-indexed-inventory`. Generate the client from the manifest matching the deployed binary.

Include `feePayers` in the workload when the fee strategy is known. It takes the same shape as `windows`, with one base58 fee-payer address per transaction. With the two finalized restocks, separate payers favor four lanes at a two-page budget. Giving both restocks the same payer makes one lane the cheaper choice at the same conflict count. The planner counts a pair sharing both payer and page once. Other accounts still need a message-level check.

An indexed field is a fixed array with a literal power-of-two length from 1 to 256. The lane count is a power of two up to that length and defaults to one. For a logical ID `i`, `slot = i % slots` and `page = (i / slots) ^ (slot % lanes)`. The slot and page uniquely recover the ID. The PDA seeds are `b"hopper-index-v1"`, the eight `INDEX_ADDRESS_ID` bytes (the layout ID for this build), the namespace address and the eight little-endian page-number bytes. Changing the indexed field or geometry changes the layout ID and its addresses. Moving a populated collection needs an application migration.

## Public devnet verification

Two fresh deployments ran the identical restock declaration. The same merchant signed credits of 7 and 11 units to catalog IDs 0 and 1, with a different fee payer for each update. The verifier decoded all sixteen quantities in every opened page and compared them to an independent inventory model. Both programs refused a valid inventory page for the wrong ID.

| Finalized devnet observation | One lane | Four lanes |
| --- | ---: | ---: |
| Inventory pages opened | 1 | 2 |
| Lamports deposited in pages | 1,381,760 | 2,763,520 |
| Compute units for the two restocks | 563 / 563 | 566 / 912 |
| Conflicting account keys across the two complete transactions | 1 | 0 |
| Finalized slots for the restocks | 527231434 / 527231434 | 527231500 / 527231501 |

In a local replay, Agave's worker lock implementation admitted the two four-lane transactions on separate workers while the first held its locks. Reusing the same record or the same fee payer prevented that assignment. On public devnet the one-lane updates landed in the same slot, while the four-lane pair landed in successive slots. The replay demonstrates eligibility for separate workers. Measuring throughput in production requires a workload and validator telemetry. [Signed transactions and account snapshots](../../audit/indexed-state-2026-11-28/record-transitions.json) · [One-lane manifest](../../audit/indexed-state-2026-11-28/record-transitions-1.manifest.json) · [Four-lane manifest](../../audit/indexed-state-2026-11-28/record-transitions-4.manifest.json) · [Replay the signed messages against pinned Agave](../../scripts/replay-record-scheduler.py)

To reproduce the worker and planner checks locally, use the archived receipts and a checkout of Agave at `0acf5a6d727e9b6e7c1106de106437fca00d43d1`.

```sh
cargo build --locked -p hopper-topology
python scripts/replay-record-scheduler.py /path/to/agave audit/indexed-state-2026-11-28/record-transitions.json --topology target/debug/hopper-topology --manifest audit/indexed-state-2026-11-28/record-transitions-4.manifest.json
```

On Windows, use the `.exe` extension for the topology binary.

### Earlier handwritten implementation

The earlier program at `Ert1AS51rCmuXNsCSdTDnWCwSTrW7JP36deNmCHUiWHB` opened three pages, applied six restocks including a repeated ID, and refused a different page and a different signing merchant. Both refusals returned `InvalidSeeds`. The verifier compared every byte of the three pages at finalized slot 527151181 and matched the deployed program to its local ELF before and after the run. Successful restocks used 584 to 930 CU. The test submitted transactions sequentially. [Inventory receipts, routes and page contents](../../audit/indexed-state-2026-11-28/inventory-devnet.json)

```sh
cargo build-sbf --arch v3 --manifest-path examples/hopper-indexed-inventory/Cargo.toml --sbf-out-dir target/indexed -- --locked
python scripts/test-indexed-inventory-devnet.py --program <fresh-deployed-program> --payer <devnet-test-keypair> --elf target/indexed/hopper_indexed_inventory.so --manifest inventory.json --hopper hopper --loom hopper-topology --out target/indexed/my-run
```

Use a fresh program or a fresh merchant for a new run. Page initialization requires a new PDA.

## Compare what a caller observes

Run `python scripts/test-inventory-layouts.py` from the workspace root with the Solana sBPF toolchain installed. It builds the same handler with one and four lanes and runs each binary in its own Mollusk instance. Across eleven restock attempts both versions produced the expected quantities and errors, including an overflow followed by a successful smaller restock. The one-lane program opened three pages and the four-lane program opened five. The merchant deposited an extra 3,786,240 lamports in this fixture. Include the page payer's budget when comparing layouts for a real workload. [Independent stock model and assertions](../../bench/framework-comparison/verifier/tests/inventory_layouts_sbf.rs)
