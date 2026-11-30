# Program examples

These examples exercise complete on-chain instructions: account validation,
authorization, asset movement, and controlled state updates.

The shared boundary is simple: Solana schedules whole accounts; Hopper governs
byte ranges inside program access. These examples do not claim sub-account
parallelism.

## Share a checked value across programs

Eight consumer programs read four classic SPL Token holdings. On local Agave 4.4.2, sharing one verified total used 3,653 CU and 984 signed bytes. Reading the holdings directly in each program used 7,696 CU and 848 signed bytes. A single consumer was cheaper on the direct path. A separate observer can follow a policy decision back to its original SPL approval and reject it after revocation. [Write a consumer](INSTRUCTION_INTROSPECTION.md#carry-a-policy-decision-across-programs) · [Signed comparisons](../audit/release-registry-2026-11-29/README.md#earlier-workloads-on-this-build)

## When fewer conflicts take more rounds

Five ledger credits use three fee payers. Alternating pages give them five conflicting pairs and a four-step chain. Linear pages give them six conflicting pairs and a three-step chain. In this workload the placement that minimizes depth lets the client send the credits in three rounds. An independent replay of 25 public Bubblegum messages found that existing account grants already serialized each sampled group. [Inputs, signed transactions and reproduction](../audit/bubblegum-workload-2026-11-29/README.md)

## Compile record groups into two pages

A settlement debits a source and credits a recipient and a fee balance. For records 0, 1 and 2 versus 3, 4 and 7, every slot-bit mask missed either the page budget or the conflict target. Hopper compiled a two-byte routing table from that workload. Each settlement then wrote one page, and the pair shared zero writable keys. A second pair using different IDs also met both budgets. All three local-validator deployments funded two pages. The grouped training pair consumed 3,717 CU in total, versus 2,628 for linear pages. [Reproduce the comparison](../examples/hopper-record-ledger/README.md#compile-record-groups-into-two-pages) · [Signed local-validator receipts](../audit/grouped-placement-2026-11-29/settlements-localnet.json)

## Fit a ledger layout to its transactions

The placement stays fixed after deployment. A validation window lets developers test another mix of records before committing to it. In the ledger example, a third pair grouped even IDs in one transaction and odd IDs in another. Alternating pages suited that pair. The placement chosen from the original training window would make both transactions write both pages.

Write the handler against a source, recipient and fee balance. The 0.6 source workspace can use a sample of signed messages to choose which balances share physical accounts before deployment. The generated SDK and on-chain loader use the same pinned placement.

On an Agave 4.4.2 local validator, two independent three-balance settlements each used one page and shared zero writable keys with the fitted layout. The linear layout shared one key. Alternating the balances across two pages made both transactions write both pages. A second pair of settlements reproduced the result. Sharing a fee balance or fee payer still produced a conflict. The fitted layout used twice the linear layout’s page rent. [Workload, costs and reproduction](../examples/hopper-record-ledger/README.md#fit-a-ledger-layout-to-its-transactions) · [Signed transactions](../audit/settlement-placement-2026-11-29/settlements-localnet.json)

## Funded asset programs

- [Token escrow](../examples/hopper-escrow): classic SPL Token funding, atomic
  exchange, maker cancellation, surplus refunds, and account closure.
- [Bounded multisig](../examples/hopper-bounded-multisig): configured member
  signatures authorize state changes and real SOL withdrawals.
- [Treasury](../examples/hopper-treasury): wallet deposits, delegated SOL
  spending, budgets, freeze controls, and live-Clock cooldowns.

Read each program's supported ABI and validation evidence before extending it.

## Capped ticket issuance

Eight venues can issue numbered tickets for one event without writing a common counter. The experimental `hopper-ticket-ranges` program divides the event's unused serials among separate zero-copy accounts. A venue can issue from its range or delegate part of the unused suffix. Each successful issue advances one cursor and returns the event key and the exact serial interval.

In the local compiled-program test, eight issuers allocated all 64 serials exactly once. With distinct fee payers, zero of the 28 pairs of compiled messages shared an account that either message marked writable. Using a single fee sponsor restored all 28 conflicts. A purchase with a SOL transfer showed the same tradeoff. Paying a common treasury produced 28 conflicting pairs. Paying separate venue tills produced zero. Extra ranges require rent, and a venue can run out while another still has tickets. Cluster throughput remains unmeasured.

The source workspace can generate the allocator from `hopper::serial_namespace!(tickets, state = TicketRange, disc = 93)`. On public devnet, two operators issued all 12 serials exactly once. When one range ran dry, both operators signed a refill that moved three unused serials into its existing account. The refill cost 1,146 CU and each issuance cost 700 CU. The two subsequent issue transactions had separate payers and shared no writable keys. [Devnet refill](https://explorer.solana.com/tx/tFt1pWFRB6PcCGfPB8k6q1uyzufGLbynbCvPD4nH8VaEnY1KNNvY47vqMZS5UFWXEqpXzRDDnJNrJqbcabmKhNT?cluster=devnet) · [Example and finalized evidence](../examples/hopper-ticket-ranges/README.md)

Hopper Loom's `overlap` command identifies shared writers from two saved `getTransaction` responses for an application built with any Solana framework.

## Out-of-order replay protection

An order processor can accept nonce 19 before nonce 18 while preventing either from succeeding twice. The experimental `once_namespace!` declaration generates a book and canonical zero-copy bitmap pages. The `once-plan` tool selects a layout from a sample of operations and a page budget. The calling application authenticates the order and consumes the nonce in the same transaction.

In a public devnet comparison, two groups of four operations favored different layouts. The selected two-lane book used three pages and had four conflicting transaction pairs. The one- and four-lane alternatives each used four pages and had six conflicting pairs. Each successful consume used 536 CU. These counts come from finalized messages with separate fee sponsors. [Example and reproduction](../examples/hopper-once/README.md) · [Devnet transaction](https://explorer.solana.com/tx/2GTzU4zMEdMnHsh2ksaVd264QacNs15zUkXmpVspa35JRecVmzPAwyPoAodK5f5Sk4ni2tEbfSB2hiqM6V9kBCWk?cluster=devnet)

## Read one collection and write another

A buyer can quote an order using the shop's catalog and the buyer's previous total. The handler declares both collections with `#[records]` and marks the new total `mut`. The generated TypeScript client includes the shared catalog as read-only and requests one write lock for the output page. The prior total remains read-only in Rust even when it shares that writable page. [Run the quote from empty pages](../examples/hopper-record-quote/README.md)

The `external-catalogs` build takes the unit price and shipping charge from two independent programs. Both publish the same layout under the same shop and item ID. Each declaration pins its producer, and the generated client supplies two read-only pages. The buyer signs for one writable order page. On an Agave 4.4.2 local validator, a price update and a quote in a single transaction succeeded together. A quote over the buyer’s limit rolled both instructions back. [Build the cross-program example](../examples/hopper-record-quote/README.md#read-records-published-by-other-programs)

### Pass a catalog address as data

When a buyer only needs the shop address to select a catalog, the `address-catalogs` build passes it in the instruction. The buyer still signs and both publishers’ pages still have to match. In two matched local deployments, a quote and a shop payment went from two ordered rounds to one eligible round. Updating the price still locks the catalog page. [See the handler, costs, and signed messages](../examples/hopper-record-quote/README.md#pass-a-catalog-address-as-data)

The `packed-addresses` build lets a quote refer to the shop key already supplied by a price publication. The client measures the whole draft before signing. On local Agave v1, one publication and 47 distinct orders fit when a single quote used the alternate encoding. A refusal at the last order rolled back all three pages and the price. [Program and signed transaction evidence](../examples/hopper-record-quote/README.md#pack-addresses-across-a-transaction)

The `page-runs` build accepts the buyer’s orders in their original sequence. Orders on the same page share one page check and one read of each publisher’s price. On local Agave, six runs updated 96 orders in one v1 transaction for 14,202 CU. The scalar form would need 97 top-level instructions including publication, above v1’s limit of 64. [Author and test the handler](../examples/hopper-record-quote/README.md#process-orders-by-page)

With `account-streams`, a buyer can interleave updates across unrelated pages. Eight one-row destinations in the same local validator transaction took 9,316 CU as a stream and 17,194 CU as individual packed quotes on the same binary. A second handler uses the visitor on SPL Token accounts to check the total of nonadjacent debits against each holding's balance. [Program and signed controls](../examples/hopper-record-quote/README.md#visit-accounts-in-first-use-order)

## Capture a live SPL balance

A wallet can record its balance after a transfer in the same Solana transaction. Give the generated TypeScript builder the wallet, mint, record ID and minimum balance. Hopper derives the associated token account and the checkpoint page. On an Agave 4.4.2 local validator, a transfer raised the recipient’s balance from 10 to 25 and the handler recorded 25. A later transfer that fell short of the signed minimum rolled back together with the checkpoint. [Program, receipts and reproduction](../examples/hopper-balance-checkpoint/README.md)


## Address a record by its logical ID

Write the settlement against three balances by name with `#[records_mut]`. The client derives the writable pages from the IDs. On public devnet, the same Rust handler processed settlements spanning one, two and three pages, and all 48 balances matched the expected result after the failure checks. [Build and reproduce the ledger](../examples/hopper-record-ledger/README.md) · [Three-page settlement](https://explorer.solana.com/tx/2tMUMXknYqTrSf3CPzzNQWSftseJDMpMRWKSvjgzcYwJ5AoqxJ3nt26s42Z1t4QmrstnPPPHTNjdoidVYgZRSieu?cluster=devnet)

In the source workspace, a merchant can restock an item by catalog ID. Declare `#[transition(credit(page.stock[merchant, id]) = quantity)]` on a typed handler. Hopper generates the in-place credit, verifies the page and checks for overflow. The generated TypeScript call is `createRestockTransition({ id, quantity }, { merchant }, programId)`.

Two devnet builds used this handler to add 7 and 11 units to adjacent items. The one-lane build put both writes on one page. The four-lane build opened an extra page for 1,381,760 lamports and removed the shared writable key when the transactions used different fee payers. The one-lane updates used 563 CU each, and the four-lane updates used 566 and 912 CU. A shared fee payer still introduces a conflict. [Inventory example and signed messages](../examples/hopper-indexed-inventory/README.md) · [Finalized four-lane restock](https://explorer.solana.com/tx/67UcXmpPAqG8Ek8KhwWfRGBxnyCz9MCd9tMLjQvQJJ16TaXq1t9P5s7xgMjN8ihY2XGHYyTktWuqhhkZYa6VfmB1?cluster=devnet)

For the separate nonce workload, a newer devnet run compared the best striped layout with four folded lanes. Folding removed all four remaining conflicting pairs across the two windows. It used an extra page and five additional CU per consume. The transactions used distinct fee payers within each window. [Finalized folded consume](https://explorer.solana.com/tx/5saAq4E9RmNnhN2zt2KLKdio6QJWPDUML4WKLZp49MkMncojMe3wKFmUWPBnDSQ5WfAcKTqVDqHmMqRLyUKXWkRh?cluster=devnet)

## Receipt indexing

On chain, emit the fixed receipt bytes. Off chain, parse with `hopper-sdk` and
store the stable index projection.

```rust
use hopper_sdk::receipt::DecodedReceipt;

let receipt = DecodedReceipt::parse(&receipt_bytes)?;
let row = receipt.index_record();

// Suggested primary key: transaction signature + log index + row.index_key.
assert_eq!(&row.index_key[..8], &row.layout_id);
```

The row carries layout ID, phase, compatibility impact, changed field count,
segment mask, policy flags, validation bundle ID, size delta, and failure
metadata. The wire format remains 72 bytes.

## Schema compatibility report

```powershell
hopper schema diff '@manifests/vault-v1.json' '@manifests/vault-v2.json'
hopper compat '@manifests/vault-v1.json' '@manifests/vault-v2.json'
hopper compat --why '@manifests/vault-v1.json' '@manifests/vault-v2.json'
```

Use this in reviews before deploying a layout change. `schema diff` gives field
movement and type changes. `compat --why` adds the operator-facing reason for the
compatibility verdict.

## Risk guard subsystem

[examples/hopper-argus-guard](../examples/hopper-argus-guard) is the real-world
subsystem proof pattern: an authority-owned risk book with checked reserve and
release flows. It demonstrates how Hopper keeps protocol accounting inside a
versioned layout contract while using `with_mut` for concise safe mutation.

## Styx ferry and forward-secret messaging

[examples/hopper-styx-ferry](../examples/hopper-styx-ferry) is the
protocol-shaped sample: a Hopper program that ports the Styx ferry/messaging
control plane while keeping Signal-style X3DH, Double Ratchet state, and payload
encryption in the client protocol. On chain, Hopper verifies the signed-prekey
boundary with the Ed25519 precompile, derives the VSL domain separator with
Keccak, enforces bounded ratchet message envelopes and monotonic counters, checks
the 513-byte Styx proof envelope, and CPIs into a pinned verifier program.

This is the crypto/syscall parity example: Hopper exposes the Solana hashing,
precompile-inspection, stack-height, and processed-instruction surfaces needed by
Solana programs without dropping the typed account model.

## Cicada protected execution

[examples/hopper-cicada](../examples/hopper-cicada) is the flagship
production-shaped vertical slice. It combines immutable user intent columns,
exact-cell executor writes, owner-bound custody capability, route-envelope
commitments, canonical SPL Token/Token-2022 settlement, rollback checks, and
touch evidence. The current suite runs 25 host tests and 23 compiled lifecycle
tests against Cicada, hostile/canonical route fixtures, and canonical token
processors.

It is not an audited Mainnet release. The 2026-09-06 165,944-byte build and
1.053057573-SOL loader-v3 principal are dirty-tree diagnostic evidence; see
[RELEASE_EVIDENCE.md](RELEASE_EVIDENCE.md) and the
[program measurements](../BENCHMARKS.md) for exact hashes,
rent slot, instance accounts, and limitations.

## Grillo effect verification

[`grillo-verifier`](../crates/grillo-verifier) is an offline host library/CLI,
not a Solana program. Its on-chain deployment cost is 0 SOL / not applicable.
The current workspace CLI uses the v0.1 evidence format to recompute:

```text
changed ⊆ acquired ⊆ authorized
```

from caller-supplied snapshots, touch evidence, and a mutation manifest. The
experimental Effect ABI v0.2 library surface adds full state-transition/CPI
grammar and checks that a supplied invocation frame's artifact/deployment
identity fields equal the supplied contract.
It rejects inconsistent transaction account mappings, future deployment slots,
impossible resource shapes, child context drift, invented accounts, writable
privilege escalation, and incomplete/changed unsuccessful child frames.

Neither version authenticates the evidence producer, fetches or verifies a
signature, queries RPC, or replays the ledger. A v0.2 PASS requires
invocation-entry/exit observations; transaction-wide snapshots are
inconclusive. Ledger-bound production is roadmap work, not implied by the
current commitments. Both Grillo workspace packages are versioned 0.1.1 and
were not observed on crates.io on 2026-09-06; v0.2 is an evidence/schema
version, not a published crate release.

## Migration planner

```powershell
hopper plan '@manifests/vault-v1.json' '@manifests/vault-v2.json'
```

The migration planner is the bridge from schema change to implementation work:
it reports append-safe growth, copy spans, zero-fill spans, backward readability,
and whether a migration instruction is required. The canonical working example
is [examples/hopper-migration](../examples/hopper-migration).

## Cross-program typed reads

```rust
#[derive(Accounts)]
pub struct ReadRemote<'info> {
    pub remote: hopper::prelude::InterfaceAccount<'info, RemoteVault>,
}

pub fn read(ctx: Ctx<ReadRemote>) -> ProgramResult {
    ctx.accounts.remote.with(|remote| {
        let _balance = remote.balance.get();
        Ok(())
    })
}
```

The wrapper validates owner-set membership and Hopper layout identity, then reads
through `load_cross_program`. See [examples/cross-program-read](../examples/cross-program-read).

## Segment leases

```rust
let mut leases = hopper::prelude::SegmentBorrowRegistry::new();

{
    let mut balance = account.segment_mut::<WireU64>(&mut leases, BALANCE_OFFSET, 8)?;
    balance.checked_add_assign(amount)?;
}

{
    let authority = account.segment_ref::<Address>(&mut leases, AUTHORITY_OFFSET, 32)?;
    assert_eq!(authority.as_array(), expected.as_array());
}
```

Segment leases are guard-scoped. Dropping the first guard releases its lease, so
sequential disjoint field access stays ergonomic while overlapping mutable access
still fails. Use segment leases when an audit needs to know exactly which region
an instruction mutates.
