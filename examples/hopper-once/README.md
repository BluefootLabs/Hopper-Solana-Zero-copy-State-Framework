# Consume a numbered operation once, in any order

An order processor may need to accept order 19 before order 18 and reject a second attempt at either. This source-workspace feature generates a Solana program for that rule. Each book names one authority. An operation succeeds at most once for its `(book, nonce)` pair. A book supports the full `u64` nonce space.

```rust
hopper::once_namespace!(redemption, book = NonceBook(94), page = NoncePage(95));
```

The 49-byte book fixes its authority and page placement when opened. Each 121-byte page stores 256 replay bits plus the Hopper header, book address, authority, page number and lane count exponent. Anyone can pay to initialize a canonical page. Its identity and authority then suffice to consume a nonce. The hot instruction takes only the signer and the writable page. The book key travels in the payload. [Example crate](src/lib.rs) · [Generated instructions](../../src/once.rs)

## Pick a placement before opening the book

Run the planner on windows of operations your application expects to submit together. Each inner array contains the nonces of separate transactions for one book. `maxPages` is a budget for the distinct pages touched across the whole trace. It does not limit future page creation.

```json
{"maxPages":4,"windows":[[3,0,2,1],[772,4,516,260]]}
```

```sh
cargo run -p hopper-topology -- once-plan examples/hopper-once/workload.json
```

For this trace the planner chooses **two lanes**. It enumerates all nine supported powers of two, counts same-page pairs within each window, and minimizes the total under the budget. Ties favor fewer pages and then fewer lanes. It assumes one successful consume per fresh nonce. To assess fee sponsorship, settlement accounts and other instructions, compare complete messages with `hopper-topology overlap`. [Trace](workload.json) · [Planner](../../crates/hopper-topology/src/once_plan.rs)

Set `"allowFolded": true` to also evaluate eight reversible XOR placements. Use the returned `selectedPlacement` and `selectedLanes` together. For this trace a four-page budget selects four folded lanes. A three-page budget selects two striped lanes. For the individual IDs 0, 257, 514 and 771, four folded lanes send every write to page zero. Placement depends on the workload.

## Public devnet result

The November 28 comparison ran two layouts on the same updated binary. With two striped lanes the two windows had two conflicting pairs each, at 537 CU per consume. With four folded lanes both windows had zero conflicting pairs, at 542 CU per consume. The folded book used one additional 121-byte page. All pair counts include fee payers. The verifier also checked the final bytes and the three expected refusals. [Finalized transactions and planner results](../../audit/indexed-state-2026-11-28/folded-devnet.json)

The November 28 CU measurements belong to the 19,304-byte ELF identified in the folded receipt. The subsequent workspace build shares its XOR arithmetic with ordinary indexed arrays. Its compiled-program tests exercise both placements locally.

### Original striped deployment

One deployed binary ran three books with the same signing authority and the same eight operations. Each group of four had four distinct fee sponsors. The verifier compared all six pairs of finalized messages within each group, including the fee payer and all other account keys.

| Lanes | Pages allocated | Conflicts for neighboring IDs | Conflicts for IDs 256 apart | Total out of 12 pairs |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 4 | 6 | 0 | 6 |
| **2, selected by Loom** | **3** | **2** | **2** | **4** |
| 4 | 4 | 0 | 6 | 6 |

All 24 successful consumes used **536 CU** each. The two-lane book saved one 121-byte page and its **1,264,920-lamport** rent deposit on this trace. The 49-byte book held 899,160 lamports in every placement. A new page cost 2,022 to 2,697 CU across the 11 observed initializations. A highly sparse workload can still touch one page per operation. [Deployment](https://explorer.solana.com/tx/5QMZhRpbpgERVQXA2JG32WE5LDmg9DEx68GmCusX1cjvfLydSu9hAzM9Z6yfeJsKRmoga6SZChdCFriz8pxRRuJ4?cluster=devnet) · [One selected-layout consume](https://explorer.solana.com/tx/2GTzU4zMEdMnHsh2ksaVd264QacNs15zUkXmpVspa35JRecVmzPAwyPoAodK5f5Sk4ni2tEbfSB2hiqM6V9kBCWk?cluster=devnet)

All 44 test transactions finalized, including the expected replay, wrong-page and wrong-book refusals. The verifier checked all three book accounts and eleven pages byte for byte at finalized slot 527104287, and matched the on-chain program before and after the run to the 17,848-byte local ELF. Local routing agreed with the 24 successful messages. These transactions were submitted sequentially. Pair counts describe conflicts if those messages compete for locks; throughput and inclusion latency remain unmeasured. [Signatures, slots, costs and predictions](../../audit/once-namespace-2026-11-27/devnet-receipt.json)

## Client and instruction contract

| Tag | Arguments in wire order | Accounts in order |
| --- | --- | --- |
| 0 | `open_book(authority: Address, lanes: u16)` | writable signer payer, fresh writable signer book, System Program |
| 1 | `open_page(number: u64)` | writable signer payer, read-only book, writable page PDA, System Program |
| 2 | `consume(book: Address, nonce: u64)` | signer book authority, writable page |
| 3 | `open_folded_book(authority: Address, lanes: u16)` | writable signer payer, fresh writable signer book, System Program |

Integers are little-endian. Striped books accept powers of two from 1 through 256. Folded books accept 2 through 256. A page's seeds are `b"once-page-v1"`, the book's 32 address bytes and the page number as eight little-endian bytes. For an active book, stored `lane_bits` values 0 to 8 select stripes. Values 129 to 136 select folding. The exponent is the low nibble in either encoding. Pass the corresponding lane count and, for folded books, `--folded` to the route command. Other values are invalid. Rust callers can use `hopper::once::locate_stored(nonce, lane_bits)`.

```text
hopper-topology once-route <program-address> <book-address> <lanes> <nonce> [--folded]
```

With four lanes, nonces 0 through 3 occupy bit zero of four separate pages. Nonces 0, 256, 512 and 768 occupy different bits of one page. This is an invertible permutation of the nonce bits. Each page can be initialized once at its canonical PDA, and consume only sets bits. An existing book's placement is immutable under these instructions. The program offers no reset or close path.

To protect an application action, bind its request to the book and nonce and invoke the guard from the application in the same transaction. An application-controlled signer PDA lets the application decide who may consume. If the action fails, Solana rolls back the marker. A standalone consume by a wallet records only that the wallet used a number. Asset transfer, request authentication and order execution belong to the calling application. Two distinct books may accept the same number.

## Reproduce the tests

```powershell
cargo build-sbf --arch v3 --manifest-path examples/hopper-once/Cargo.toml --sbf-out-dir target/once -- --locked
$env:HOPPER_ONCE_ELF = (Resolve-Path target/once/hopper_once.so).Path
cargo test --locked -p hopper-once --test bitmap -- --ignored
hopper compile --emit manifest --package hopper-once --out target/once/manifest.json --force
```

The Mollusk test consumes every bit of a page in shuffled order, submits each nonce a second time, checks the resulting bitmap, and exercises the authority, book, page, initialization and transaction rollback checks. The placement test round-trips IDs at both ends of the `u64` domain for every supported stripe count. [Compiled-program test](tests/bitmap.rs) · [Placement and inverse test](../../crates/hopper-core/src/once.rs)

To reproduce the folded comparison, use a funded devnet test payer, the matching deployed ELF and workspace builds of `hopper` and `hopper-topology`. The runner checks the public genesis and deployed ELF before submitting. Its output directory contains private test keys. Only `evidence.json` is intended for sharing.

```text
python scripts/test-once-devnet.py --folded --program <fresh-program-for-built-elf> --payer <devnet-keypair> --elf target/once/hopper_once.so --manifest target/once/manifest.json --hopper hopper --loom hopper-topology --out target/once/my-run
```
