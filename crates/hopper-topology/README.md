# Hopper Loom (`hopper-topology`)

Hopper Loom is a host-side, profile-guided account-topology analyzer for
Solana programs. It consumes explicit correlated transaction classes and
compares current, vertical, horizontal, and hybrid placements using Solana's
account-level lock semantics.

The v0.1 library and JSON CLI are deliberately isolated from Hopper's on-chain
runtime. The JSON boundary can be produced by Hopper, another framework, an SVM
replay harness, or a carefully authored synthetic workload.

## What is exact

- Each transaction class retains its correlated logical reads and writes.
- For a candidate placement, Loom resolves those accesses to physical account
  identities.
- Two modeled transactions conflict exactly when one writes an account the
  other reads or writes.
- Weighted conflict probability is emitted as an integer rational, never a
  floating-point estimate.
- Candidate ordering, virtual-bucket routing, commitments, and Pareto
  dominance are deterministic.
- Cluster facts and project budgets are explicit input, not compiled-in
  assumptions.

`fixedAccountLocks` and `fixedMessageBytes` keep foreign/CPI overhead in
feasibility calculations. Because those fixed accounts do not carry identities
in v0.1, their conflicts are not included in the topology-controlled conflict
probability.

## Candidate model

- `current` preserves `currentAccount` groupings.
- `vertical` places each logical atom in its own account.
- `horizontal-N` preserves current groupings and routes explicitly shardable
  groups across `N` physical accounts.
- `hybrid-N` first separates atoms, then routes shardable atoms.

For a shardable atom, `sizeBytes` is bytes per fixed virtual bucket. For a
singleton atom it is the atom's total bytes. Horizontal duplication of a group
that mixes shardable and singleton atoms is rejected rather than guessed.

Fixed virtual buckets use rendezvous hashing. Adding the last physical shard
does not change any old shard's score, so a bucket stays on its old shard or
moves to the new one; it cannot jump between two existing shards. The profile's
bucket weights do not affect identity. They produce the reported single-bucket
collision floor, while actual candidate conflicts come from transaction-class
weights.

Loom emits every feasible candidate, every rejected candidate and reason, the
Pareto candidate IDs, and one named-policy choice. Policies are lexicographic:
`throughputFirst`, `capitalFirst`, or `minimalMigration`. There is no blended
score mixing probability, lamports, bytes, and account counts.

## Certificates and honest nonclaims

`Certified` means only that a complete confirmed-cluster profile produced the
committed, reproducible analysis. A complete deterministic replay receives
`ReplayValidated`; host-simulation sources are downgraded to `Observed` and
synthetic sources to `Exploratory`. Any missing read, write, CPI,
remaining-account, or transaction-account coverage (or any reported partial
record) yields `Incomplete`, and no feasible candidate yields `Infeasible`.

Loom does not claim:

- that byte-disjoint writes inside one account run concurrently (they do not);
- validator throughput, latency, scheduler ordering, priority fees, or future
  cluster limits;
- semantic correctness of a vertical split, sharded router, or migration;
- conflicts for foreign/fixed accounts whose identities are not modeled;
- that the routing-bucket floor applies to correlated multi-key transactions;
- formal verification or Solana Foundation endorsement.

Account data sizes are deterministic capacity calculations, not observed live
allocation. `migrationBytesUpperBound` conservatively treats every logical
byte as moved for every non-current plan.

## CLI

```text
hopper-topology validate profile.json
hopper-topology solve profile.json --out topology.plan.json
cat profile.json | hopper-topology solve - --compact
```

All workload-profile input structs use Serde's `deny_unknown_fields`; misspelled or future fields
fail instead of silently changing the analysis.

## Choose a layout for once-only operations

For an indexed page with a ten-byte header, use the manifest exported
by the matching Hopper build. The router checks the index's `addressId`
against the layout fingerprint before deriving page addresses. Missing
or inconsistent IDs fail routing. Ordinary page manifests are unchanged.

For an ordinary indexed array, run `hopper-topology index-route manifest.json Inventory <program> <namespace> <id>`. The command reads the layout ID, slot count and lane count from the manifest and returns the canonical page PDA, bump, page number and record slot. [Inventory program and CLI example](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-indexed-inventory/README.md)

When an instruction can choose between known IDs during execution, resolve all its possible pages before signing. Pass the maximum page count followed by one or more decimal `u64` IDs.

```text
hopper-topology index-candidates manifest.json Inventory <program> <namespace> 3 0 1 4 17 18446744073709551615
```

The output contains a `pages` array of unique public keys in page-number order. Each entry in `records` carries the decimal ID as a string, its zero-based `pageIndex`, and its `slot`. The example's five IDs occupy three pages under the four-lane inventory layout. Repeated IDs and reordered inputs produce the same plan. If the distinct pages exceed the budget, the command reports the required count and exits with an error. To obtain typed public keys and record IDs in a Rust client, use the same host library directly.

```rust
use hopper_topology::index_candidates::IndexedLayout;

let router = IndexedLayout::from_manifest(&manifest_json, "Inventory")?.router(program, merchant);
let plan = router.candidates(&[0, 1, 4, 17, u64::MAX], 3)?;
```

A caller must supply all selected pages with the privileges required by its handler. A write-capable alternative adds a writable lock even when execution ultimately chooses another page. The handler must validate the observed ID against its permitted IDs and the account it uses against the canonical PDA. An unlisted ID may share a page with a listed one. Program, signer, fee-payer and other accounts count separately toward transaction-wide limits. [Finalized routes for this example](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/audit/indexed-state-2026-11-28/inventory-devnet.json)

For once-only operations, run `hopper-topology once-plan trace.json` before creating a book. The trace supplies a page budget and windows of distinct nonces. The output selects the feasible placement with the fewest within-window conflicts. The default tests nine striped layouts. Set `"allowFolded": true` when the program also supports folded books to compare eight additional layouts. Pass `--folded` to `once-route` for a folded book. [Worked example and input format](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-once/README.md#pick-a-placement-before-opening-the-book)

## Plan a sequence of cross-program calls

`hopper-topology call-footprint plan.json <program-key>=<manifest-file> ...` reads the named roles and signer/writable flags from each callee's Hopper manifest. A plan supplies one outer caller, the fee payer, a budget for distinct public keys, and the calls in execution order. Use a deployment's actual public key when associating it with a manifest.

```json
{
  "caller": "<outer program>",
  "feePayer": "<payer>",
  "maxAccounts": 6,
  "calls": [{
    "program": "<inventory program>",
    "instruction": "restock",
    "bindings": [
      {"role": "merchant", "keys": ["<signer>"]},
      {"role": "page", "keys": ["<possible page A>", "<possible page B>"]}
    ]
  }]
}
```

The output's `accounts` list merges transaction signer and write requirements for every possible physical key, including the payer, the outer program and each invoked program. Keys are sorted by public-key bytes for comparison. The fee payer is identified separately. Each call retains its own ordered role positions, permitted keys and requested CPI privileges. The same callee can appear more than once with different bindings. Declare alternative keys for a single role only if the outer handler actually enforces that selection. Every candidate with a transaction-signer requirement contributes a required signature.

Add an `entry` object using the same structure as a call and include the caller's manifest on the command line to model a concrete top-level instruction. Bind one physical key per entry position, including its suffix. This accounts for state the outer program writes itself. The planner checks that the entry supplies every CPI program and possible CPI key, with enough signer and writable access, including fee-payer privileges where the payer is an entry account. CPI PDA signers can appear as ordinary non-signing keys in the entry. A top-level entry cannot sign with seeds. For an entry that makes no CPI, omit `calls` or supply an empty array. Omitting both `entry` and `entryInstruction` computes the requirements of the listed calls alone.

To bind a CPI signer controlled by the outer program, use `{"role":"authority","pdaSeeds":[[111,112]]}`. The seed bytes exclude the bump. The planner derives and reports the canonical address and bump for the outer program. This gives that call a signer role and contributes no transaction signature. The program must still use the corresponding seeds in `invoke_signed`. This format supports canonical PDA signers of the immediate outer caller.

For a manifest declaring `remainingAccountsMax`, explicitly provide the ordered `remaining` list, including `[]` when no suffix is intended. Each entry adds one position and requires a role label, a key binding and explicit `signer` and `writable` flags. To send both possible pages as two remaining accounts, give each page its own entry with a single key. A single role with two possible keys represents one selected position.

Top-level Solana instructions observe message-wide privileges. A narrower per-call request applies when the caller constructs the corresponding CPI. Agave combines the signer and writable flags of duplicate positions for one key in that CPI, then copies those combined flags back to every occurrence. The position list in the report retains the original requests. [Agave duplicate-account handling](https://github.com/anza-xyz/agave/blob/0acf5a6d727e9b6e7c1106de106437fca00d43d1/transaction-context/src/transaction.rs#L443-L495)

The planner rejects a fee payer used as the outer program. With an explicit entry, it also rejects a writable outer program unless the planned message contains the upgradeable loader. The runtime additionally demotes cluster-reserved addresses and checks fee-payer account ownership, balance and rent. The report describes requested privileges before those cluster-specific checks. Additional top-level instructions can change the effective privileges of the complete message. A signer, successful authorization, a matching deployed binary and an executable transaction each require separate verification. The budget counts keys independently of message bytes, rent or CU. [SDK message sanitization](https://github.com/anza-xyz/solana-sdk/blob/7b382f65da053cb91e7debc912aaf969a01a5859/message/src/sanitized.rs#L29-L39) · [Program write demotion](https://github.com/anza-xyz/solana-sdk/blob/7b382f65da053cb91e7debc912aaf969a01a5859/message/src/lib.rs#L224-L251) · [Agave fee-payer checks](https://github.com/anza-xyz/agave/blob/0acf5a6d727e9b6e7c1106de106437fca00d43d1/svm/src/account_loader.rs#L398-L445)

### Use a generated entry instruction

Pass the instruction your SDK already constructed as `entryInstruction` in place of `entry`. Convert the public keys and data to their JSON representation. For a web3.js `TransactionInstruction` named `ix`, use:

```js
const entryInstruction = {
  programId: ix.programId.toBase58(),
  keys: ix.keys.map(({ pubkey, isSigner, isWritable }) => ({
    pubkey: pubkey.toBase58(), isSigner, isWritable
  })),
  dataHex: ix.data.toString("hex")
};
```

Supply the outer program's exported Hopper manifest. The planner matches the discriminator bytes, checks fixed argument widths and bounded vector/string lengths, and rejects trailing bytes. It checks bounded strings for UTF-8. Programs validate fixed argument values and application rules during execution. The planner requires known argument widths and an unambiguous context with fixed named positions. It accepts the program ID as an unsigned, read-only placeholder for an optional role and allows omitted trailing optional slots. Supplied accounts must carry the privileges required by the manifest.

The report preserves every requested position and its flags, labels the named roles from the manifest, and assigns any permitted suffix positions `remaining[0]`, `remaining[1]` and so on. Manifest privileges are checked after combining duplicate keys and accounting for the fee payer. Supply any CPI steps separately through `calls`.

## Fit an indexed layout to whole transactions

Set `"objective": "dependencyDepth"` when the order of conflicting transactions matters. For each window, Hopper first computes the minimum number of rounds with one lock per logical record and all fixed accounts retained. It then ranks feasible placements by the largest increase in depth across windows, the sum of those increases, and the usual conflict and page costs. Each transaction takes one step in this model. Read/read overlap is compatible. Transactions sharing a write retain their relative input order.

Use `maxAdditionalDepth` to bound the increase in **each** training and validation window. It can be combined with `maxAdditionalConflicts` and the page budgets. The report includes the logical and placed critical paths with a blocking key for every edge, and `placedBatches` with the transaction indices in each round. Input order, fee sponsors and lookup-resolved grants matter. A model with unit-duration transactions and unlimited workers measures dependencies. Actual confirmation times also depend on fees, compute, network conditions and the leader.

Run `hopper-topology index-fit <layout> <field> <slots> <workload.json>` before deploying an indexed layout. Each window contains complete transactions with `reads`, `writes`, `readAccounts` and `writeAccounts`. Record IDs can be numbers, decimal strings, or `{"namespace":"shop","id":"42"}`. The generated TypeScript SDK can recover this input from compiled messages. Use `maxPages` to bound distinct pages visited across the sample and optionally `maxPagesPerTransaction` to limit the pages each transaction touches.

The compiler tries every slot-bit mask for pages of up to 256 slots. It also solves for one routing bit per slot. Within a pair of adjacent pages, records accessed by the same transaction must stay together. Independent transactions must use separate pages when either writes. `bankSynthesis` reports a candidate, an equivalent existing mask, or the constraint that produced a contradiction. The compiler scores the evaluated layouts by conflicting transaction pairs, page references, writable page references, then pages visited. Masks win ties. Pass `--placement` to emit the winning contract. [Two-byte compiled layout and replay](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-record-ledger/README.md#compile-record-groups-into-two-pages)

`unavoidablePairs` counts transaction pairs that already conflict on a logical record or fixed account. Set `maxAdditionalConflicts` to reject a layout that exceeds this floor by more than the specified number of pairs. With `validationWindows`, the limit also applies to the frozen layout on that separate sample. Validation reports whether the page budgets held. These costs describe the supplied traffic. Disconnected groups receive a deterministic orientation, so the compiler can miss other tables with lower total rent. [Training and validation input](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-record-ledger/grouped.workload.json)

## Compare two transaction messages

When selecting a layout before deployment, `index-plan <manifest> <layout> <workload>` accepts `feePayers` alongside the record-ID `windows`. Give one base58 payer per transaction in the corresponding window. The planner ranks the union of page and fee-payer conflicts within the page budget and reports the page-only count for each candidate. An omitted payer trace ranks page conflicts alone. [Inventory workload and replay](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-indexed-inventory/README.md)

Save two complete Solana JSON-RPC `getTransaction` responses with `encoding: "jsonParsed"`. Run from the source workspace:

```text
cargo run -p hopper-topology -- overlap left.json right.json
```

The command compares `result.transaction.message.accountKeys`, including resolved address-table keys, and prints every shared public key that either message marks writable. Each row identifies the writer on each side and whether the key paid either fee. An empty array means the reported key sets have no read/write or write/write overlap. A common read-only key is compatible. A shared fee sponsor is a writer even when both programs touch distinct state.

The result describes these two messages and their reported privileges. It cannot measure scheduler timing or tell whether the transactions actually competed in a slot. Use complete node responses with resolved keys. An unparsed key array, null transaction, duplicate key, or missing writable signer at index zero fails validation. [Solana RPC format](https://solana.com/developers/docs/rpc/http/gettransaction) · [Eight-issuer experiment](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-ticket-ranges/README.md)
