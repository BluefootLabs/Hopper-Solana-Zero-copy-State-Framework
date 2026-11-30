# Build your application

Start with what your users need: settle a trade, claim an allocation, or buy an
asset. Hopper supplies account declarations, zero-copy state access, validation,
and cross-program calls. Your program supplies the product rules.

This guide describes available building blocks, not turnkey audited products.
Evidence is specific to the linked example and version.

## Trading and settlement

**User outcome:** agree trade terms and release tokens when those terms are met.

[Cicada](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/examples/hopper-cicada)
demonstrates token custody and intent settlement with explicit on-chain limits.
Its production route integration and independent audit remain unfinished.
[Segmented order storage](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/examples/hopper-orderbook)
shows how to update orders and events in account-backed collections. It has no
collateral, matching engine, price sorting, or token settlement.

Use these to study state and settlement separately. You still design market
rules, supported assets, pricing, custody, cancellation, and recovery for your
application. The smaller
[funded escrow example](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/examples/hopper-escrow)
creates a classic SPL Token vault, deposits the offer, exchanges both tokens
atomically, and refunds the maker on cancellation. Surplus deposits return to
the maker. Layout v2 replaces the old state-only example; read its token policy
and current validation evidence before deploying. Its September 26 run finalized
33 devnet transactions with full expected account-state checks, including setup,
funding, settlement, cancellation, donations, and ten expected refusals.

## Token claims and airdrops

**User outcome:** claim a reward, an allocation, or tokens as they vest.

Use typed accounts for campaign terms and claim records, token CPI helpers for
transfers, and
[vesting math](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/crates/hopper-vesting)
for time-based entitlement.
[Distribution math](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/crates/hopper-distribute)
calculates proportional shares and fees; it does not distribute tokens itself.

[Token receipt policies](https://hopperzero.dev/docs/token-receipts) verify the actual source debit and
recipient credit around a transfer. Require an exact payout or explicitly allow
a fee while enforcing a minimum receipt. These checks run on chain; they do not
provide campaign eligibility or claim replay protection.

A complete claim program must authenticate the recipient, establish eligibility,
prevent repeated claims, validate the mint and token accounts, and release tokens
from funded custody. It also needs campaign administration and recovery rules.
Those checks belong on chain; a client or indexer is not a substitute.

Hopper does not currently present these helpers as a complete, devnet-validated
airdrop template. The byte-allowance example tracks application credits, not
token entitlements or custody.

## NFT and cNFT markets

**User outcome:** list an asset, make an offer, and exchange payment for ownership.

Use Hopper state for listings, offers, and purchase rules. The
[NFT mint reference](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/examples/hopper-nft-mint)
demonstrates Token Metadata calls for a pre-created SPL mint. It is not a
marketplace. The shipped
[Metaplex helpers](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/crates/hopper-spl/hopper-metaplex)
cover metadata creation, metadata updates, and master-edition creation;
they do not cover Bubblegum or the programmable-NFT lifecycle.

For compressed NFTs, integrate the
[Metaplex Bubblegum v2 program](https://www.metaplex.com/docs/smart-contracts/bubblegum-v2).
cNFT operations use Merkle proofs; clients typically obtain asset data and
proofs through DAS infrastructure. Asset authorization and the transaction's
ownership/payment rules must still be enforced on chain.

A cNFT marketplace therefore requires additional Bubblegum CPI integration,
proof handling, asset validation, and atomic payment/transfer logic. Hopper
does not yet ship a Bubblegum adapter or a validated cNFT-marketplace example.
Do not assume all Token Metadata assets use the same transfer lifecycle.

## Governance and DAO treasuries

**User outcome:** approve treasury actions together and give delegates bounded
spending authority.

The [governance guide](https://hopperzero.dev/docs/governance) introduces a
bounded multisig that authenticates configured member signatures and moves SOL,
and a treasury with real deposits, delegated withdrawals, budgets, and cooldowns.
Persistent proposals, weighted voting, and token-specific treasury policies are
additional application features.

## Records, transactions, and shared results

These programs are in the 0.6 source on `main` and are not yet on crates.io.
Each row links its program, its generated client, or its recorded transactions.

| What the application needs | Worked example |
|---|---|
| Leave an account out when the handler will not use it | In the unreleased source workspace, a handler can say when a transaction needs an account. In the funded escrow, the maker needs a refund only when the vault holds more tokens than the quote. The generated TypeScript client can omit the refund account and its write lock. The handler checks the live vault balance before paying, and the client exposes the condition alongside the calls that use the account. [Walk through the escrow](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-escrow/README.md#inspect-a-settlement-before-signing) |
| Choose between transactions that deliver the agreed result | Wallets can also ask which complete transactions deliver the result the user agreed to. Give the generated client the permitted account choices and the on-chain instructions that check the result. It compares the actual accounts each successful transaction would lock and returns the simulated message with those checks intact for signing. [Compare two settlements](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-escrow/README.md#compare-settlements-that-pay-the-agreed-amount) |
| Update a record by catalog number, seat number, or another stable ID | Declare the change to the record. Hopper generates the zero-copy update and a TypeScript builder that derives its writable page. The same inventory handler ran on devnet with two placements, one of which removed a shared write between adjacent items. [Source workspace example and measured costs](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-indexed-inventory/README.md) |
| Borrow several records in one instruction | Name the source, recipient and fee balances. Hopper gives the handler a mutable reference to each and derives the pages that the client must include. [Ledger settlement](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-record-ledger/README.md) |
| Compile an account layout from signed transactions | Give Hopper the records used together and a page budget. It can derive a layout that keeps independent settlements on separate pages. On a local validator, each settlement wrote one page and shared no writable key, including a second pair held out of training. [Compare layouts, compute and signed receipts](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-record-ledger/README.md#compile-record-groups-into-two-pages) |
| Fit several calls into one atomic transaction | A Rust handler can accept the same address from instruction data or a key already in the transaction. The generated client measures the draft before signing. On a local Agave validator, changing one of 47 quotes took a v1 transaction from 4,104 bytes to 4,074. [Use the generated client](CLIENT_GENERATION.md#pack-address-arguments) |
| Send an ordered batch of Solana transactions | Pass compiled messages to `scheduleTransactions`. It returns compatible rounds and the account behind each step in the longest dependency chain. Five ledger credits took three rounds on linear pages and four on alternating pages. [Run the experiment](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/audit/bubblegum-workload-2026-11-29/README.md) |
| Quote an order using prices from two programs | Pass the shop address as data, pin each catalog’s publisher, and mark the buyer’s total `mut`. The generated client supplies the catalog and order pages. In the worked example the buyer’s quote and the shop’s separate payment share no conflicting account. [Build the quote](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-record-quote/README.md#pass-a-catalog-address-as-data) |
| Update an ordered list of records in one transaction | Sign the page number once and send one slot per row. Hopper recovers each full record ID and checks the page once per run. A local Agave v0 transaction published a price and quoted 47 orders for 7,531 CU. A v1 transaction quoted 96. [Program, measurements and workload limits](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/audit/indexed-page-runs-2026-11-29/README.md) |
| Share account checks across interleaved updates | Admit an account on first use and carry its checked state as later rows revisit it. Eight orders touching eight distinct output pages took 9,316 CU on local Agave, including a price publication. The same visitor checks a signed debit plan against ordinary SPL holdings. [Implementation and receipts](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/audit/account-streams-2026-11-29/README.md) |
| Use another program's decision | A policy caps an SPL allowance and an independent observer records it. The observer receives two accounts. Hopper follows the signed approval and rejects a decision that has since been revoked. The same Rust declaration tells wallets how to build the chain. [Policy and observer](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-derived-facts/README.md) · [Sharing a balance across eight programs](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-account-facts/README.md) |
| Check what changed during a transaction | Reconstruct the effects of known instructions or compare two checked readings of the same account across a router call. Both can remove a writable scratch account. [Rust guide](INSTRUCTION_INTROSPECTION.md#compare-an-account-across-instructions) · [Signed comparisons](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/audit/account-changes-2026-11-30/README.md) |
| Use a verified result from another program | Import a named contract from its manifest. Your handler can borrow a permitted SPL allowance or a jointly endorsed digest, bind it to the expected account, and pass the verified result on. [Rust example](INSTRUCTION_INTROSPECTION.md#import-a-verified-result-from-another-program) · [Signed controls](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/audit/imported-contracts-2026-11-29/README.md) |
| Record a wallet’s SPL balance after a transfer | Give the client a wallet and mint. Hopper derives the read-only token account and the writable checkpoint page. A signed minimum can roll back the whole transaction. [Build the balance checkpoint](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-balance-checkpoint/README.md) |
| Let a CPI choose between records the user authorized | The [assignment example](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-runtime-choice/README.md) uses the generated client to include the possible pages before signing. On chain, the returned ID must be one of the signed choices, even when two IDs share a page. Available in the source workspace. |
| Let a caller specify the change a handler must deliver | In the unreleased workspace, a deposit can accept an expected credit. Hopper checks the change to the named vault field before the handler returns. The TypeScript client can show the vault address and the expected credit from the built instruction. [Field outcomes](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-smoke/README.md#caller-specified-field-outcomes) |
| Accept an order number or redemption once | The experimental [unordered nonce book](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-once/README.md) packs replay markers into zero-copy pages. Pick the lane count from your workload and page budget. |
| Capped numbered inventory | The experimental [ticket-range program](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-ticket-ranges/README.md) lets venues issue distinct serials independently and refill an exhausted venue without allocating another account. Includes finalized devnet transactions. |

## Start with a working program

The [SOL vault](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/examples/hopper-vault)
teaches account initialization, authority checks, and real deposits and
withdrawals. The
[byte-allowance program](https://hopperzero.dev/docs/byte-allowance)
teaches delegated limits and writes restricted to selected usage fields.

The published 0.4.0 vault has a captured 19-transaction devnet run. A fresh
0.4.0 allowance run captured 40 finalized transactions with full expected
account-state checks. These runs do not validate an airdrop or NFT marketplace.
See the [release evidence](https://hopperzero.dev/docs/release-status) before
using a result as a deployment claim.
