# Hopper token escrow

An all-or-nothing exchange of two classic SPL tokens, implemented with Hopper
accounts, canonical PDA validation, and checked token CPIs.

- **Make:** create the 192-byte escrow state and a 165-byte token vault, then
  transfer the maker's offered tokens into custody.
- **Take:** verify the expected quote, pay the maker, release the offered tokens
  to the taker, refund any excess vault tokens to the maker, and close both
  vault and escrow. Any failure rolls back the entire instruction.
- **Cancel:** only the maker can refund all vault tokens and close the offer.

Both accounts' rent returns to the maker. Anyone may take an offer with the
correct payment; the maker cannot change its quote after creation. No client,
indexer, receipt service, or off-chain authorization is needed to enforce it.

## Token policy

This example deliberately accepts classic SPL Token only. Mints must be
initialized and have no freeze authority. Token accounts must have the expected
mint and owner, be initialized and unfrozen, and not represent wrapped SOL.
The custody vault must have neither a delegate nor a separate close authority.
Token-2022, transfer fees/hooks, native SOL, partial fills, expiration, and
multisig token owners are not implemented here. Other Hopper token APIs are
separate from this example's policy.

User token accounts must already exist. Make creates a fresh token vault from a
new keypair; its **token authority** is the canonical PDA derived from
`[b"escrow-vault", escrow_address]`. The vault keypair cannot authorize spending
its tokens after initialization. The vault is not an ATA. A prefunded vault
address is rejected by System CreateAccount; choose a fresh vault keypair.

Take requires the stored maker payment account. Refunds may go to any validated
maker-owned account for the offered mint, allowing a replacement refund account
if the original source was closed. Keep the maker payment account available
until settlement or cancel the offer. Unsolicited vault deposits return to the
maker; they do not change the taker's quote.

## Account and instruction ABI

Data starts with a one-byte discriminator. Make and Take then contain
`amount_offered: u64 LE` and `amount_wanted: u64 LE` (17 bytes total). Cancel is
exactly one byte. Take's amounts are an expected quote, not a partial-fill amount.

| Tag | Accounts in order (`w` writable, `s` signer) |
|---|---|
| 0 Make | maker(ws), escrow(ws), vault_authority, vault(ws), mint_a, mint_b, maker_source(w), maker_receive, token_program, system_program |
| 1 Take | taker(s), escrow(w), maker(w), vault_authority, vault(w), mint_a, mint_b, taker_receive(w), taker_source(w), maker_receive(w), maker_refund(optional, w when supplied), token_program |
| 2 Cancel | maker(ws), escrow(w), vault_authority, vault(w), mint_a, maker_refund(w), token_program |

With the source-workspace program and generated TypeScript SDK, leave `makerRefund` out of `createTakeInstruction` to settle an exactly funded offer. The builder puts the escrow program ID in that slot. The transaction can then settle without locking the maker's refund account. If someone deposits extra tokens before execution, the handler rejects the take before paying the maker. Rebuild and sign with a writable maker-owned refund account to settle and return the surplus. Callers that supply the account from the start can settle either balance. Older escrow deployments require it on every take.

On the November 28 v3 devnet deployment, two exactly funded takes settled the same quote. Including the refund account used eight writable keys and 5,460 CU. Omitting it used seven and 5,376 CU. A third signed take passed simulation before a donation of 37, then failed before its first token CPI. The taker signed again with the refund account and settled at the original price. [Include the refund account](https://explorer.solana.com/tx/dw5egHKakrCDRmqymQMuYf24q4Tw21kiFqQrSdZRG3UHzhB1pQkBnCPoxjHRDu9EMcxw5FHjkUt88pZ9E5947Lc?cluster=devnet) · [Omit it](https://explorer.solana.com/tx/2Ei5JqkNsv4R3BV9oAQna96r15gbncXL6bzb6CGtjdsQQquYfokEdzrVAHpXxRxYaFWpLyU91mkRjd4qJR56DYF?cluster=devnet) · [Stale take](https://explorer.solana.com/tx/3ANMsoLWyKfXZkN1kkWCtK6SMp78ZpQWjohQ9yzcVCXTcPSiiuMkXnAYkUdtVtZHrsHoeSMPDTFHX1e2T6a8fM59?cluster=devnet) · [Retry with refund](https://explorer.solana.com/tx/4Yu2Pw2GXsM65kqBqBAfSP6rX3axx7xvofYGLYua8XcDydbojjAEPCrutGmAUBDCvKRzwya2CKnkc9DdhH99C3RM?cluster=devnet)

All application account roles must be distinct. The bounded generated
entrypoint can ignore surplus account metas; the payload lengths above are
exact. The source-generated `hopper.manifest.json` describes this ABI.

State discriminator remains 2, but **layout version is now 2**. The old
161-byte state-only example is incompatible. Deploy this version to a fresh
program ID; historical deployments and state-only test receipts do not validate
the funded implementation. The obsolete state-only devnet test was replaced by
the token custody runner below.

## Verify

Build the actual program and execute it against the canonical SPL Token ELF:

```bash
cargo build-sbf --manifest-path examples/hopper-escrow/Cargo.toml -- --locked
HOPPER_ESCROW_SBF=target/deploy/hopper_escrow.so \
  cargo test --manifest-path bench/framework-comparison/verifier/Cargo.toml \
  --test token_escrow_sbf --locked -- --ignored --nocapture
```

The compiled suites check exact complete account states for make, take, cancel,
and excess deposits. Refusals cover signer/writable privileges, account links,
mint/owner/state, custody delegation, wrong programs, stale quotes, malformed
payloads, insufficient funds, reinitialization, and repeated settlement.
A synthetic rent-return overflow proves full rollback after successful token
transfers and token-vault closure. This fault injection is a local VM test, not
a claim of a naturally occurring devnet condition.

After deploying the exact ELF to devnet, with a clean committed checkout:

```bash
python scripts/test-token-escrow-devnet.py \
  --program PROGRAM_ID --payer /path/to/devnet-payer.json \
  --hopper /path/to/hopper --elf target/deploy/hopper_escrow.so \
  --header-hex HEADER_PRINTED_BY_COMPILED_TEST \
  --out target/hopper/token-escrow-devnet
```

The runner verifies devnet genesis, compares deployed ELF bytes before and after,
creates real mints and token accounts, and checks finalized full account
snapshots after each transaction, including expected failures. Private keypairs
remain under its ignored output directory. This example has not received an
independent security audit.

## Compare settlements that pay the agreed amount

The source-workspace TypeScript SDK can compare two ways to settle an offer against the same on-chain checks. Supply a fully populated `TakeAccounts`, including the maker's refund address, and name the account the taker is willing to omit. The generated builder preserves all other addresses, signer flags and instruction data.

```ts
import { compareTransactionPlans, createTakeAccountPlans } from "./generated/escrow";
import { VersionedTransaction } from "@solana/web3.js";

const alternatives = createTakeAccountPlans([["makerRefund"]], quote, accounts, escrowProgramId);
const preview = await compareTransactionPlans(connection, {
  payer: feePayer,
  additionalSigners: [accounts.taker],
  alternatives,
  before: [checkStartingMakerBalance, checkStartingTakerBalance],
  after: [checkFinalMakerBalance, checkFinalTakerBalance],
});

if (preview.minimalGrants.length === 1) {
  const choice = preview.minimalGrants[0];
  const transactionForWallet = VersionedTransaction.deserialize(choice.unsignedTransaction);
  // Present this exact transaction and the expected balances for signing.
}
```

The four checks in this example are trusted assertion instructions supplied by the caller. The devnet runner uses Lighthouse to compare each named token account's amount against an exact value. All passing candidates contain the same checks. If a signed check fails at execution, Solana rolls back the transaction's state changes and charges the fee.

`minimalGrants` contains passing candidates for which no other passing message uses a strict subset of the account privileges. Separate addresses, equal grants, or a trade between a read and a write can leave multiple choices. Inspect `results` for the simulation slot, CU and refusals. Improving other costs or securing effects outside the supplied checks requires a separate decision. [Executable comparison](../../scripts/test-transaction-plans-devnet.cjs)

## Inspect a settlement before signing

From the source workspace, export the program manifest and write the TypeScript modules into a new directory in a project with `@solana/web3.js` installed.

```sh
hopper compile --emit manifest --package hopper-escrow --out escrow.manifest.json
hopper compile --emit ts escrow.manifest.json --out-dir generated/escrow
```

```ts
import { describeInstructionCalls } from "./generated/escrow";

// take is a TransactionInstruction built for this escrow deployment.
const { sites, accountConditions, unknowns } = describeInstructionCalls(take, escrowProgramId);
for (const rule of accountConditions) {
  console.log(rule.role, rule.condition, rule.pubkey?.toBase58() ?? "omitted");
}
for (const site of sites) {
  console.log(site.builder, site.guards, site.roles.map(r => [r.name, r.pubkey?.toBase58()]));
}
```

The first transfer pays the maker. The second delivers the offered tokens. A third sends the remainder to the maker's refund account when `balance > amount_offered`. The final token call closes the vault. The SDK binds account positions from the supplied instruction and reports the Rust condition and signer expressions. `unknowns` includes external validation helpers. A wallet still needs the intended deployment, a matching manifest and its usual transaction checks.

The public devnet comparison settled the same offer twice with the same instruction data and ordered accounts. With 1,000 tokens in the vault it made three CPIs. With 1,037 it made four, refunding 37. Both transactions included the writable refund account. [Exact balance](https://explorer.solana.com/tx/4yx6T1f6d7JjUoWbZxM46jXqKY3QkHxZiDNZNVHRoVv2BAJT7BBBdnDxZujnGbJ2Mn61HCvjXqKmw1iKvKvFuwUr?cluster=devnet) · [Donated balance](https://explorer.solana.com/tx/kbJtVoX9mjVxHbX2AsvfMffNhF2h9y984P3ELEexfFonStYnALsGKM7xkSnYsiozNCrc9iMNwob6YbjhPpLhuid?cluster=devnet)

## Finalized devnet validation

The September 26, 2026 native/runtime patch run finalized **33 transactions**:
17 setup transactions and 16 escrow/donation transactions, including ten
expected refusals. Complete expected account snapshots matched after every
transaction. The deployed 41,704-byte v0 ELF matched before and after the run.

Program: `GsZCxAwhE3vYHQVVihjQyhFqXjx1Tcopdm3NCfjms6qR`.
Source: `0ef6f2a694a2dfe51cc13c1425e606d1a8b6746f`.
ELF SHA-256: `fddf4287d30f2faca4d54b3a2f5fa04b296ec4dc7e52e92199db59b0f8bf8b4d`.

Both funded offers measured 7,222 CU; taking an offer with a surplus refund
measured 8,403 CU; cancellation measured 4,118 CU. These are measurements for
this exact program and workload, not guarantees for another application.

[Public signatures, snapshots, and compiled tests](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/native-multisig-2026-09-26) identify the
source and artifact. Rebuilding after the return-data correction produced the
same escrow ELF. The earlier September 26 run remains in its dated archive.
