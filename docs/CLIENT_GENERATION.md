# Client Generation

In 0.6, the same manifest can generate a wallet instruction builder and an on-chain Rust verifier for the result of a prior call. [Import a verified result](INSTRUCTION_INTROSPECTION.md#import-a-verified-result-from-another-program)

In 0.6, `createQuoteWithRecords` derives the account list for a handler that reads and writes indexed collections. `describeInstructionCalls` reports the expected owner (`ownerProgram`), record access (`writable`) and supplied page privilege (`pageWritable`). A read-only record can live on a writable page. The CLI reads source-call schemas v1 through v5. An optional account-key encoding selects v5. Local record groups with account-backed namespaces use v2. A pinned publisher upgrades the program contract to v3 and identifies every group’s owner. An address argument used as a namespace selects v4 and records which instruction argument supplies the address. [Order quote and client example](../examples/hopper-record-quote/README.md)

In 0.6, the generated TypeScript client can derive a wallet's classic SPL token account and its writable checkpoint page in one call. `createCaptureInstruction({ id, minimum }, { wallet, mint }, programId)` follows the Rust context’s associated-token constraint and the handler’s `#[records]` declaration. The on-chain handler checks both addresses and the current token data. [Checkpoint example](../examples/hopper-balance-checkpoint/README.md)

The optional `hopper.address-recipes.v1` manifest section describes canonical PDAs using constant bytes, public keys, account roles and primitive integer arguments with explicit width and byte order. A PDA can belong to the executing program’s address space, a constant program ID, or a program ID supplied by an account role. The helper resolves dependencies before building the instruction. A recipe is written whatever the bump form: `bump`, `seeds = [..]` with no bump on a typed account, or `bump = <expr>`. It gives the canonical address, which is where `init` puts an account. A program that keeps an account at another bump takes it as an account the caller passes. Seed expressions the compiler cannot read use the base builder's account contract. Cycles or dependencies on optional roles retain the explicit builder. Supplying every named PDA preserves the original explicit builder. If an address is omitted, Hopper derives it from the available keys. An explicit remaining-account list, including an empty list, takes precedence over automatic record pages. The manifest extension guides clients outside the program’s interface commitment.

A seed that is a constant of the program reaches every client as its bytes. Take `pub const BEACON: &[u8] = b"beacon";` and `seeds = [BEACON, keeper]`. A manifest carries a seed as it is written, and `BEACON` says nothing about its value, so every client left that account for the caller to pass. The recipe now names the constant by its place, and the manifest export, which runs the program's own code on the build host, writes the bytes in. The TypeScript and Kit builders derive the address from the recipe. For Kotlin, Rust, Python, the seed plans of Go and C, and the Solana IDL projection, the CLI writes the bytes into the seed text those generators read: a literal when the bytes are plain text, `0x` and hexadecimal otherwise.

```rust
pub const BEACON: &[u8] = b"beacon";

#[derive(Accounts)]
pub struct Tune<'info> {
    pub keeper: Signer<'info>,
    #[account(seeds = [BEACON, keeper])]
    pub beacon: StateMut<'info, Beacon>,
}
```

```ts
// beacon is derived. Pass it yourself and it is kept as passed.
createTuneInstruction({ keeper }, programId);
```

```kotlin
val beacon = PublicKey.findProgramAddress(
    listOf(PublicKey("beacon".toByteArray(Charsets.UTF_8)), accounts.keeper),
    programId,
).publicKey
```

A constant counts when its name is spelled like one: `BEACON`, `crate::seeds::REALM`, alone or through `as_ref()`, `as_bytes()`, `to_le_bytes()` or `to_be_bytes()`. An associated constant (`Self::SEED`), a function call and a seed longer than 32 bytes get no recipe, and the account stays one the caller passes. An associated token address written with bare account names, `associated_token::authority = wallet`, gets a recipe as well. It took `*wallet.address()` before.

The manifest keeps the source spelling, `BEACON`, so the program's interface commitment does not move. `hopper schema export --anchor-idl` refused a program with a constant seed. It now writes the seed as `{"kind": "const", "value": [..]}`.

An address seeded by an integer argument is derived as well. Take a context with `#[instruction(shelf: u16, serial: u64)]` and

```rust
#[account(seeds = [b"leaf", authority.address().as_array(), &shelf.to_le_bytes(), &serial.to_be_bytes()], bump)]
pub leaf: UncheckedAccount<'info>,
```

The Rust and Kotlin builders asked the caller for `leaf`. They now write each integer in the byte order the context wrote it, and `leaf` is gone from `ShelveAccounts`:

```rust
let (leaf, _) = Pubkey::find_program_address(
    &[&b"leaf"[..], accounts.authority.as_ref(), &args.shelf.to_le_bytes()[..], &args.serial.to_be_bytes()[..]],
    program_id,
);
```

```kotlin
val leaf = PublicKey.findProgramAddress(
    listOf(
        PublicKey("leaf".toByteArray(Charsets.UTF_8)),
        accounts.authority,
        PublicKey(ByteBuffer.allocate(2).order(ByteOrder.LITTLE_ENDIAN).putShort(args.shelf.toShort()).array()),
        PublicKey(ByteBuffer.allocate(8).order(ByteOrder.BIG_ENDIAN).putLong(args.serial.toLong()).array())
    ),
    programId,
).publicKey
```

Python derives it in `account_metas`, from the same seeds in the account's row. [Python Generation](#python-generation) has the call. The C header has `hopper_shelve_find_leaf` and fills the account in with `hopper_shelve_find_accounts`. [Finding an address in C](#finding-an-address-in-c) has the call. In Go, `ResolveShelveAccounts` derives both addresses from the authority and the typed arguments. The generated finders also return the bump. The TypeScript SDK and the Kit client derived these from the address recipe already. The builder in `instructions.ts` still takes the address.

What a client needs to do this:

- The argument is an integer: `u8` to `u128` or `i8` to `i128`, spelled out or behind a type alias. With `type Page = u32`, `seeds = [b"folder", &page.to_be_bytes()]` derives the folder the way a `u32` does. A type that is no integer leaves the account with the caller.
- The seed is the argument's bytes and nothing more: `shelf.to_le_bytes()` or `shelf.to_be_bytes()`, borrowed or not. A seed computed from an argument, or read out of an account, stays with the caller.
- A seed that names an account names one of this instruction's. A handler can take `owner: Address` as an argument and write `seeds = [b"stub", owner]`. The manifest has the text `owner`, which reads as an account, and the Rust, Kotlin and TypeScript builders wrote `accounts.owner`, which did not compile. That account is now one the caller passes.

The address is the canonical one, as for every derived account. A context that checks `bump = <an argument>` still needs that argument from the caller.

`hopper schema export --anchor-idl` writes a little-endian argument seed as `{"kind": "arg", "path": "shelf"}`, which is the argument's own encoding. It did not read the borrowed spelling `&shelf.to_le_bytes()` and refused the program. A big-endian argument seed has no form in that IDL and is still refused.

> - `hopper client gen --ts <manifest.json>` -> TypeScript SDK
> - `hopper client gen --kt <manifest.json>` -> Kotlin SDK (`org.sol4k`)
> - `hopper client gen --py <manifest.json>` -> Python SDK (stdlib-only)
> - `hopper client gen --go <manifest.json>` -> Go SDK (stdlib-only)
> - `hopper client gen --c <manifest.json>` -> C header-only client
> - `hopper compile --emit rust-client <manifest.json>` -> Rust off-chain SDK

In 0.6, instruction builders use the complete one- to eight-byte discriminator from the manifest. This lets two handlers share a first byte and still produce distinct messages. Rust checks the full prefix when decoding. Every generated client writes strings, vectors, optional values and a trailing byte slice after that prefix: TypeScript, Python, Rust, Kotlin, Go and C.

Hopper `0.3.1` generates TypeScript, Kotlin, Python,
Go, C header-only, and off-chain Rust clients, plus Hopper public IDL,
Codama-shaped JSON, and a lossless-only Solana IDL v0.1.0 projection. In
0.6 `--emit codama` writes a Codama IDL in its place:
[Codama IDL](#codama-idl). `compile --emit idl`
emits Hopper's public subset; Solana IDL is the separate `schema export
--anchor-idl <manifest> --program-id <pubkey>` path. That projection preserves
Hopper's wire discriminators and declares custom `hopper-zero-copy-v1` account
serialization, so account decoding remains Hopper-aware. It refuses bounded
encodings, remaining-account contracts, unresolved or unsafe PDA seeds,
unresolved fixed addresses, and ambiguous discriminator prefixes that cannot
be represented faithfully. Headered account readers in every generated
language assert the 8-byte Hopper `LAYOUT_ID` before decoding fields. Fixed
compact readers require exact manifest size plus discriminator;
compact-dynamic readers require the manifest's minimum prefix size plus
discriminator. A layout with no header (`tag0`) is held to its exact size
and, when it closes with a tag, to that final byte. With `keep_bump`,
the byte immediately before the tag must also be nonzero. Regenerate the
client to pick up this check. In Rust, handle `ClientError::InvalidBump`
in exhaustive matches when the manifest includes a layout with `keep_bump`.
Accounts without a retained signing bump can have a zero seed byte in
the same position. Compact bytes do not contain a fingerprint, so the generated
`LAYOUT_ID` remains manifest/IDL identity metadata. Generated readers decode
declared fixed fields; application-specific dynamic-tail semantics remain a
separate validation step.

A [`SignerTail` upgrade](WRITING_HOPPER_PROGRAMS.md#upgrading-a-headerless-account)
changes the wire layout. The generated decoder for the old seeded type
must reject its new trailer. Use `SignerTail::<Body, SPACE, REV>::decode`
in Rust. Other clients must check the exact allocation, full ID, revision,
nonzero bump and zero reserve, then read the fields at their body offsets.
The signing key now comes from the caller. Check the account owner and
PDA separately before trusting it.

## Capture record access from signed messages

Use the TypeScript SDK generated from the program manifest that processed the transactions. Pass successful RPC messages grouped by when their transactions could compete for accounts. For each transaction, the SDK resolves named record IDs, namespaces and declared access, then preserves the privileges of every fixed account in the message, including its fee payer. Decimal strings preserve the full width of `u64` IDs.

```typescript
import { captureRecordWorkload } from "./generated/book";
import { writeFileSync } from "node:fs";

const windows = captureRecordWorkload("Book", programId, [[left, right]]);
writeFileSync("traffic.json", JSON.stringify({maxPages: 2, windows}));
```

Here `left` and `right` are the `transaction` objects from two successful web3.js `getTransaction` results. For a v0 message using lookup tables, pass `{message: result.transaction.message, lookup: {accountKeysFromLookups: result.meta.loadedAddresses}}` with the addresses returned for that transaction. A window defines an opportunity for contention. Two signatures alone cannot establish that the validator scheduled them concurrently.

Capture supports handlers with named record declarations. To fit a foreign collection read by a consumer, pass `{ownerProgram: producer}` as the fourth argument. Other layouts and producers keep their physical keys. For composition with an external program whose addresses will stay fixed, pass `{fixedPrograms: [tokenProgram]}`. Capture rejects an unresolved table, an unsupported instruction, an unexplained writable page, or a page also used in a fixed role. Keep the original role bindings and use the manifest for each deployed binary when collecting data.

For v1, request `getTransaction` with `encoding: "base64"` and `maxSupportedTransactionVersion: 1`. Decode the signed bytes with Solana Kit. Hopper accepts the decoded v1 message directly. Kit handles the transaction wire format and its resource configuration. [Solana transaction formats](https://solana.com/docs/core/transactions/versioned-transactions)

```typescript
import { getCompiledTransactionMessageDecoder, getTransactionDecoder } from "@solana/kit";

const signed = getTransactionDecoder().decode(Buffer.from(result.transaction[0], "base64"));
const message = getCompiledTransactionMessageDecoder().decode(signed.messageBytes);
if (message.version === 1) {
  const windows = captureRecordWorkload("Book", programId, [[{message}]]);
}
```

To author a v1 settlement, pass the result of `createSettleInstruction` through `fromLegacyTransactionInstruction` from `@solana/compat`, then put that instruction in a Solana Kit v1 message with a fee payer, lifetime and resource limits. The worked ledger replay rebuilds the exact message bytes accepted by the validator in all three layouts. [Runnable v1 settlement](../scripts/test-settlement-placement.cjs)

Feed the resulting file to `hopper-topology index-fit Book balances 16 traffic.json`. A selected `bankBits` table is part of the typed layout. Regenerate the program manifest and client together when adopting it. The replay reconstructs settlement traces across three deployments, a classic SPL transfer plus checkpoint, and read-only quotes from independent publishers. [Signed-message replay](../scripts/replay-settlement-placement.cjs)

## Schedule compiled transactions

Use `scheduleTransactions` when sending several transactions whose conflicting operations must keep their input order. It accepts compiled messages from any Solana program and returns zero-based indices grouped into rounds. Read-only accounts can be shared within a round. The fee payer and lookup-resolved keys participate in the calculation.

```typescript
const { batches, criticalPath } = scheduleTransactions([
  { message: first.message },
  { message: second.message, lookup: { accountKeysFromLookups: resolvedAddresses } },
]);
```

Submit a round together and await the confirmation your application needs before submitting the next. The last entry in `criticalPath` ends a longest chain. Each later entry gives the account that links it to its predecessor. The calculation assumes equal transaction duration, sufficient workers, and no application dependencies outside account access. It describes the privileges requested by the messages. Bank-specific privilege demotion can permit additional overlap. Cache or fetch address tables at the appropriate bank and recheck the schedule if a message changes. [Replay five ledger credits and 25 public Bubblegum messages](../audit/bubblegum-workload-2026-11-29/README.md)

For indexed records, the Rust binding `unit = arg(shop)[item]` puts `shop` in the generated instruction argument object. The builder derives the page using that address, and `describeInstructionCalls` recovers the namespace from the signed instruction bytes. `captureRecordWorkload` retains a separate grant for the shop if another instruction actually uses its account. [Quote builder and validator comparison](../examples/hopper-record-quote/README.md#pass-a-catalog-address-as-data)

## Process ordered records on a page

Use a page run when a handler applies the same operation to several logical records and the caller knows their IDs before signing. The generated TypeScript SDK splits an ordered list at physical page boundaries and at the row limit you supply. Each run has a canonical page address, a page number, the original start position, and one slot per row. Repeated IDs are retained. Returning to an earlier page starts another run.

```typescript
const runs = planIndexedRuns("Orders", programId, buyer, orderIds, 64);
for (const run of runs) {
  const logicalIds = run.slots.map(slot => indexedRecordId("Orders", run.number, slot));
  // Pair each decoded ID with the input at run.start + its position here.
}
```

On chain, `Orders::visit_indexed_page_mut` checks the namespace's canonical page address, owner, write privilege and layout before opening one zero-copy borrow. It passes the recovered full `u64` ID, the borrowed input row and that slot's mutable record to each callback in order. `visit_indexed_page` offers shared access. The handler supplies its signer or other application authority. Returning the first callback error from the instruction lets Solana roll back its writes. A page run is one instruction with one account context. Use it when that execution boundary is part of the protocol. [Cross-program quote example](../examples/hopper-record-quote/README.md#process-orders-by-page)

In the quote example, a price publication and 47 orders occupied 1,196 signed bytes on v0. Six page runs quoted 96 orders on v1 in 2,051 bytes. Both measurements came from a local Agave 4.4.2 validator. Page locality matters. Across 43 orders from live Phoenix packets, using price ticks as IDs in this layout would have produced 43 runs. [Receipts, selection method and comparison](../audit/indexed-page-runs-2026-11-29/README.md)

A wallet can call `decodeIndexedRun("Orders", programId, buyer, suppliedPage, number, rows, row => row[0])` on decoded quote rows. Pass the actual account key from the instruction. The helper derives the expected address, rejects a mismatched page or invalid slot, and returns the logical IDs in wire order. The wallet must also inspect transaction signatures and account privileges.

In the original `page-runs` build, interleaving the same 47 orders across three pages left one row in every run. Individual packed quotes used 96,796 CU and 2,694 bytes. Singleton page instructions used 100,415 CU and 2,835 bytes. The `account-streams` build below accepts the interleaved order directly.

## Process interleaved account updates

A user can sign one ordered batch whose rows visit A, B, then A again. Give each distinct account a position in a table in order of first use. The program admits the account on its first row and retains the resulting borrow or application state for later rows. Every row still runs in caller order. A new account consumes one table entry regardless of how many times it appears.

For an indexed layout, the generated TypeScript SDK derives the page table and both selectors from the logical IDs.

```typescript
const { pages, rows } = planIndexedRows("Orders", programId, buyer, orderIds, 8);
const remainingAccounts = pages.map(({ page }) => ({
  pubkey: page, isSigner: false, isWritable: true,
}));
// Each row contains pageIndex and slot. Encode them with that order's quantity and limit.
const ids = decodeIndexedRows("Orders", programId, buyer, pages, rows, 8);
```

When inspecting a signed transaction, populate `pages` from its actual account keys and page-number operands. Compare the recovered IDs and quantities with what the user intends to authorize. A different, internally consistent binding can legitimately name another record. The inspector also needs the transaction's signer and writable grants.

The program uses `visit_indexed_pages_mut` for writable records or `visit_indexed_pages` for shared reads. The example checks the buyer and two catalog prices once and applies the signed limit to each individual order. The same account-table interface also works with standard SPL accounts. Use `planAccountTable` on their base58 addresses and `RemainingAccounts::visit_rows` in Rust. A wallet can track the amount still available in each holding as it visits nonadjacent debits. The program chooses which values remain valid throughout the instruction. A handler performing a CPI that can change a cached value must read it again before relying on it. [Rust and client examples](../examples/hopper-record-quote/README.md#visit-accounts-in-first-use-order) · [Signed results](../audit/account-streams-2026-11-29/README.md)

## Pack address arguments

A shop address identifies the catalog in a quote. On its own, the quote carries those 32 bytes as instruction data. When the shop also publishes a price in the transaction, the message already contains the same public key. A handler with `#[account_key_arg(shop, tag = 4)]` accepts either encoding. Its Rust body receives the same `Address`, and its account context still enforces its signer, PDA, owner and layout checks.

Use the generated TypeScript helper on the complete unsigned draft. With Solana Kit, measure the actual message version, fee payer, signatures, lookup tables and resource configuration you intend to send. Here `baseMessage` already has its payer, lifetime and resource configuration. The input instructions come from the web3.js-compatible program builders.

```typescript
import { getTransactionMessageSize, getTransactionMessageSizeLimit } from "@solana/kit";
import { fromLegacyTransactionInstruction } from "@solana/compat";
import { fitAddressArguments } from "./generated";

const plan = fitAddressArguments(
  programId, buyer, [publishPrice, ...quotes],
  getTransactionMessageSizeLimit(baseMessage),
  ixs => getTransactionMessageSize({
    ...baseMessage, instructions: ixs.map(ix => fromLegacyTransactionInstruction(ix)),
  }),
);
if (!plan.fits) throw new Error(`Draft still needs ${plan.bytes} bytes`);
const messageToSign = {
  ...baseMessage, instructions: plan.instructions.map(ix => fromLegacyTransactionInstruction(ix)),
};
```

A draft that fits keeps its original instructions. For an oversized draft the helper tries eligible calls in order, keeping size reductions until it fits. `packedIndices` reports the zero-based positions changed. For the smallest of the two encodings at each eligible call, use `packAddressArguments(programId, buyer, instructions)`. A wallet can call `unpackAddressArgument(ix, programId)` to recover the ordinary instruction for display. Sign and submit the selected encoding. A contract that inspects literal instruction bytes or discriminators must recognize each form it accepts.

On an Agave 4.4.2 local validator, eleven orders already fit an ordinary v1 transaction. Forty-seven orders and a price publication needed 4,104 bytes. Reusing the shop key in one quote brought the transaction within the 4,096-byte limit. All forty-seven totals finalized together. [Signed controls and reproduction](../audit/account-key-arguments-2026-11-29/README.md)

## Copyable generated-client flows

Write all generated artifacts to files during release verification:

```powershell
hopper compile --emit ts --package hopper-token-2022-vault --out target/clients/vault.ts --force
hopper compile --emit kt --package hopper-token-2022-vault --out target/clients/Vault.kt --force
hopper compile --emit py --package hopper-token-2022-vault --out target/clients/vault_client.py --force
hopper compile --emit go --package hopper-token-2022-vault --out target/clients/vault_client.go --force
hopper compile --emit c --package hopper-token-2022-vault --out target/clients/vault_client.h --force
hopper compile --emit rust-client --package hopper-token-2022-vault --out target/clients/vault_client.rs --force
```

Generate user-facing surfaces from the same manifest:

```powershell
hopper actions gen --program examples/hopper-token-2022-vault/hopper.manifest.json --out target/actions
hopper mobile gen --program examples/hopper-token-2022-vault/hopper.manifest.json --target kotlin --out target/mobile-kotlin
hopper mobile gen --program examples/hopper-token-2022-vault/hopper.manifest.json --target react-native --out target/mobile-rn
hopper test-gen security --program examples/hopper-token-2022-vault/hopper.manifest.json --out target/security_matrix.rs
```

Every command above consumes the manifest. That keeps account layout identity,
instruction tags, client decoders, Actions route scaffolds, mobile binding
stubs, and generated security test matrices on the same source of truth.

## Motivation

A program needs clients that agree with its instruction and account contracts.

The client generator reads a Hopper `ProgramManifest` and emits typed SDKs that
frontends, bots, scripts, and tests can drop into their project. All generated
account decoders fail closed before reading fields: headered layouts compare
the 8-byte `LAYOUT_ID` in account bytes, while compact layouts compare the
discriminator and either exact fixed size or a compact-dynamic minimum prefix.
Layouts with no header compare the exact size and the final tag when the
layout has one. An account bound to its address stores nothing that names
it, so derive the address before reading.
They retain the manifest fingerprint as external identity metadata.

## TypeScript Generation

### What it generates

```text
=== types.ts ===
=== accounts.ts ===
=== instructions.ts ===
=== events.ts ===
=== index.ts ===
```

The CLI prints a file-marked bundle to stdout. Each section can be split into
its own file, or consumed by a generation pipeline.

### Type mapping

| Hopper canonical type | TypeScript type | Encoding          |
|-----------------------|-----------------|-------------------|
| `u8`                  | `number`        | 1 byte LE         |
| `u16`                 | `number`        | 2 bytes LE        |
| `u32`                 | `number`        | 4 bytes LE        |
| `u64`                 | `bigint`        | 8 bytes LE        |
| `u128`                | `bigint`        | 16 bytes LE       |
| `i8`                  | `number`        | 1 byte LE signed  |
| `i16`                 | `number`        | 2 bytes LE signed |
| `i32`                 | `number`        | 4 bytes LE signed |
| `i64`                 | `bigint`        | 8 bytes LE signed |
| `bool`                | `boolean`       | 1 byte (0/1)      |
| `Pubkey`              | `PublicKey`     | 32 bytes          |
| `[u8; N]`             | `Uint8Array`    | N bytes            |
| `Option<T>` argument  | `T \| null`     | 1 tag byte, then `T`; zeros when `null` |

An optional instruction argument takes the same bytes whether it is given
or not, so the arguments after it keep their offsets. Every generated client
writes it that way and types it the way its language spells a value that may
be missing.

### The same argument in every client

| Hopper argument | TypeScript | Python | Rust | Kotlin | Go | C |
|---|---|---|---|---|---|---|
| `Option<T>` | `T \| null` | `T \| None` | `Option<T>` | `T?` | `*T` | `const T *` |
| `&str`, `BoundedStr<'_, N>` | `string` | `str` | `String` | `String` | `string` | `const char *` and `<name>_len` |
| vector of bytes | `Uint8Array` | `bytes` | `Vec<u8>` | `ByteArray` | `[]byte` | `const uint8_t *` and `<name>_count` |
| `HopperVec<u64, N>` | `readonly bigint[]` | `list[int]` | `Vec<u64>` | `List<ULong>` | `[]uint64` | `const uint64_t *` and `<name>_count` |
| `HopperVec<bool, N>` | `readonly boolean[]` | `list[bool]` | `Vec<bool>` | `List<Boolean>` | `[]bool` | `const bool *` and `<name>_count` |
| `HopperVec<Address, N>` | `readonly PublicKey[]` | `list[bytes]` | `Vec<Pubkey>` | `List<PublicKey>` | `[]Pubkey` | `const HopperPubkey *` and `<name>_count` |
| `HopperVec<u128, N>` | `readonly bigint[]` | `list[int]` | `Vec<u128>` | `List<ByteArray>` | `[][16]byte` | `const uint8_t *` and `<name>_count` |
| vector of any other element | `readonly Uint8Array[]` | `list[bytes]` | `Vec<[u8; N]>` | `List<ByteArray>` | `[][N]byte` | `const uint8_t *` and `<name>_count` |
| `&[u8]`, the last argument | `Uint8Array` | `bytes` | `Vec<u8>` | `ByteArray` | `[]byte` | `const uint8_t *` and `<name>_len` |
| `Address` | `PublicKey` | `bytes` | `Pubkey` | `PublicKey` | `Pubkey` | `HopperPubkey` |
| `WireU64` | `bigint` | `int` | `u64` | `ULong` | `uint64` | `uint64_t` |

The Kit client types an address `Address`. The rest of it matches the
TypeScript column. The other wire integers follow `WireU64`: each is the
integer it holds.

A vector's element is typed when the handler spells it: `HopperVec<u64, 8>`,
`BoundedVec<Address, 4>`, `BoundedSlice<'_, WireU16, 16>`. Each client takes
the type it gives a fixed argument of that kind and writes one value at a
time, little-endian. The other integers follow `u64`. Where a language has
no type for the element it stays bytes of the element's width: a 16-byte
integer in Kotlin, Go and C, an address in Python. Kotlin takes `i8`
elements as a `ByteArray`, whose bytes are signed. Python still takes an
element you already hold as bytes of the right width.

One thing hides the element, and then every client takes bytes: an element
that is a `Pod` type of your own. A type alias does not.
`type Quantities = BoundedVec<u16, 4>` is a vector of `u16` in every client.

### An argument behind a type alias

A client types an argument by what it is, not by how the handler spells it.

```rust
type Page = u32;
type Keeper = Address;
type Cap = Option<u64>;
type Marks<'a> = BoundedSlice<'a, WireU16, 3>;

#[derive(Accounts)]
#[instruction(page: Page)]
pub struct Filed<'info> {
    pub authority: Signer<'info>,
    #[account(seeds = [b"folder", &page.to_be_bytes()], bump)]
    pub folder: UncheckedAccount<'info>,
}

#[instruction(7, ctx_args = 1)]
pub fn file(ctx: Ctx<Filed>, page: Page, keeper: Keeper, cap: Cap, marks: Marks<'_>) -> ProgramResult {
    Ok(())
}
```

The Rust client takes `page: u32`, `keeper: Pubkey`, `cap: Option<u64>` and
`marks: Vec<u16>`. The other clients take what the table above gives each of
those. Before, all four were bytes: 4, 32, 9 and a list of 2-byte arrays. And
the folder was an account the caller passed. Now the Rust and Kotlin builders
and the TypeScript SDK derive it.

A macro sees the token `Page` and nothing behind it. So the manifest does not
ask the macro. It asks the type. Every argument type already has a decoder,
and the decoder carries a constant that says which scalar it reads. The
compiler resolves the alias, the constant lands in the manifest beside the
spelling, and every generator reads it first.

In the manifest JSON it is one more key on the argument's row:

```json
{ "name": "page", "type": "Page", "size": 4, "encoding": "fixed", "resolved": "u32" }
{ "name": "cap", "type": "Cap", "size": 9, "encoding": "fixed", "resolved": "Option<u64>" }
{ "name": "marks", "type": "Marks<'_>", "size": 8, "encoding": "boundedVec", "maxLen": 3, "elementSize": 2, "resolved": "BoundedVec<u16,3>" }
```

`type` is still the handler's spelling. `resolved` is written in the same
words: a scalar (`u8` to `u128`, `i8` to `i128`, `bool`, `Address`), an
`Option<..>` of one, or a `BoundedVec<..,N>` of them. A wire integer resolves
to the integer it holds. `TypedAddress<T>` and `UntypedAddress` resolve to
`Address`. `UntypedAddress` was 32 bytes in every client, and
`TypedAddress<T>` in every client but Rust's.

The key is there only where the spelling does not already say it. A row
spelled `u16`, `WireU64`, `Option<bool>` or `HopperVec<Address, 4>` has none.
So a program with no alias writes the manifest it wrote before, byte for
byte. A type that says nothing about itself has none either: a `Pod` struct
of your own, a byte array, a string. Those are what they were. A manifest
written before the key reads the way it did. `hopper compile` and
`declare_program!` refuse a file whose `resolved` is no known type, or one
the row's size cannot hold, such as `"size": 4` beside `"resolved": "i64"`.

The release binding hashes the spelling, as it did before. Adding the key
moves no program's binding.

A handler's return value behind an alias is typed the same way. See
[What a handler returns](#what-a-handler-returns). So is a field of an
account or an event. See
[A field behind a type alias](#a-field-behind-a-type-alias).

A string is checked against its bound in bytes before anything is built, and
a vector against its element count. Go and C also check that the string is
UTF-8, because their string types do not promise it. A refusal is a
`ClientError` in Rust, a thrown error in TypeScript, a `ValueError` in
Python, an `IllegalArgumentException` in Kotlin, `ErrArgumentTooLong` or
`ErrInvalidString` in Go, and `HOPPER_CLIENT_ARGUMENT_TOO_LONG` or
`HOPPER_CLIENT_INVALID_UTF8` in C.

The length of an instruction with a string or a vector depends on its
arguments. In C the builder stores the length it used in `written`, and
`HOPPER_<NAME>_DATA_LEN` is the longest the data can be, so a buffer of that
size always fits.

A handler's last argument can be `&[u8]`: every byte that is left, with no
count before it. The manifest calls that encoding `rest`, and each client
appends the bytes it is given. The transaction is the only bound, so no
client checks the length. The data-length constant of such an instruction is
the length before those bytes: `HOPPER_<NAME>_DATA_LEN` in C,
`<Name>DataLen` in Go and `<NAME>_DATA_LEN` in Rust. Add the number of bytes
you send. The C builder tests that number against the buffer on its own
first, so a length that would wrap the sum is a buffer that is too small.

[`scripts/test-borrowed-slice-clients.py`](../scripts/test-borrowed-slice-clients.py)
builds one fixture's instructions with each client and compares them with
bytes written by hand: Rust against the Solana SDK crates, TypeScript against
web3.js, and Python. Give it `--cc` and it compiles the C header with warnings
as errors and runs it. Give it `--kotlinc` and a sol4k classpath and it does
the same for Kotlin on a JVM, down to the derived address. `--go` runs the Go
client through `go test`.

[`scripts/test-typescript-sdk-types.cjs`](../scripts/test-typescript-sdk-types.cjs)
type-checks every file of a generated TypeScript SDK under `strict` and
profiles one message of each kind through `transactions.ts`: legacy, version
0, the version 1 message web3.js has from 1.99.0, and Kit's compiled version
1 message. `profileMessage` and the scheduling built on it take any of them.

### A field behind a type alias

A layout field and an event field follow the same rule as an argument.

```rust
pub type Bushels = WireU64;
pub type Warden = Address;

#[hopper::state(disc = 12, version = 1)]
pub struct Granary {
    pub stored: Bushels,
    pub warden: Warden,
    pub capacity: WireU64,
}
```

The manifest keeps the spelling and says what it resolves to:

```json
{ "name": "stored", "type": "Bushels", "size": 8, "offset": 16, "intent": "custom", "resolved": "u64" }
{ "name": "warden", "type": "Warden", "size": 32, "offset": 24, "intent": "custom", "resolved": "Address" }
{ "name": "capacity", "type": "WireU64", "size": 8, "offset": 56, "intent": "custom" }
```

Every client decodes `stored` as its 64-bit integer and `warden` as its
address type. Before, both were bytes. Python has no address type, so
`warden` stays `bytes` there.

| Client | `stored` | `warden` |
|---|---|---|
| web3.js | `bigint` | `PublicKey` |
| Kit | `bigint` | `Address` |
| Rust | `u64` | `Pubkey` |
| Kotlin | `ULong` | `PublicKey` |
| Python | `int` | `bytes` |
| Go | `uint64` | `Pubkey` |
| C | `uint64_t` | `HopperPubkey` |

The macro does not read the alias. It asks the type: every `Pod` type
declares its wire shape, and a wire integer, `WireBool` and `Address`
declare a scalar. `resolved` is always a scalar's name here, and it is
written only where the spelling does not say it, so `capacity` above has
none and a layout that spells its fields out writes the manifest it wrote
before.

`type` has to stay the spelling. The layout id hashes it, and so does the
release binding. Neither reads `resolved`, so no id and no binding moves.

A type that declares nothing stays bytes: a byte array, a `Pod` struct of
your own, a `TypedAddress<T>` field. A row whose `resolved` is not of the
row's size is refused by `hopper compile`, and a client never reads a field
past its bytes.

### What a handler returns

A handler declared `-> Result<T, ProgramError>` publishes its `Ok` value as
return data, and its manifest row says what the value is:

```json
"returns": { "type": "u64", "size": 8, "encoding": "fixed" }
"returns": { "type": "Level", "size": 8, "encoding": "fixed", "resolved": "u64" }
```

The second row is `type Level = u64`. `resolved` follows the rule it follows
on [an argument](#an-argument-behind-a-type-alias): the type says what it
is, and the key is written only where the spelling does not. A returned
value is one scalar or it is bytes, so `resolved` here is always a scalar's
name.

Every client in 0.6 has a decoder for each instruction that returns a value. Hand it the return data of a simulation, after checking that this
program is the one that set it.

| Client | Decoder | `u64` | `Address` | bytes |
|---|---|---|---|---|
| web3.js | `decodeLevelReturn(data)` | `bigint` | `PublicKey` | `Uint8Array` |
| Kit | `decodeLevelReturn(data)` | `bigint` | `Address` | `Uint8Array` |
| Rust | `decode_level_return(&data)` | `u64` | `Pubkey` | `[u8; N]` |
| Kotlin | `decodeLevelReturn(data)` | `ULong` | `PublicKey` | `ByteArray` |
| Python | `decode_level_return(data)` | `int` | `bytes` | `bytes` |
| Go | `DecodeLevelReturn(data)` | `uint64` | `Pubkey` | `[N]byte` |
| C | `hopper_decode_level_return(data, data_len, &out)` | `uint64_t` | `HopperPubkey` | `uint8_t[N]` |

Each one takes the exact length and nothing else. A wrong length is a thrown
error in TypeScript, `ClientError::ReturnDataLength` in Rust, an
`IllegalArgumentException` in Kotlin, a `ValueError` in Python, an error in Go, and
`HOPPER_CLIENT_RETURN_LENGTH` in C. Rust has `<NAME>_RETURN_LEN` and C has
`HOPPER_<NAME>_RETURN_LEN`, the size to give a buffer. The Rust variant and
the C code exist only in the client of a program that returns something. A
program that returns nothing gets the file it got before.

Three limits. Kotlin and C have no 128-bit integer, so a `u128` is its 16
bytes there, little-endian. Python's module picks no Solana library, so an
address is its 32 bytes. And a type that says nothing about itself, a `Pod`
struct of your own or a byte array, is bytes in every client.

A row whose type and size disagree, `"type": "u64"` beside `"size": 4`, is
never read past its bytes. The Rust, Kotlin, Python and C decoders read it
as four bytes. `hopper compile` and `declare_program!` refuse a row whose
`resolved` is not of the row's size.

`declare_program!` reads the key too. A call of `level` hands back a `u64`.
Without the key the macro cannot know what `Level` is, and the caller names
a type of eight bytes.

### Signed intents

The SDK's `hopperIntents` namespace encodes the canonical signed-intent
message, authority policies, and proof envelopes, and reads persistent
authority state. It accepts the generated web3.js instruction directly.
For Kit or other clients, pass the same ordered account roles with raw
32-byte addresses. It adds no signing or cryptography dependency.

```ts
import { hopperIntents } from "./sdk";

const state = hopperIntents.decodeIntentAuthority(authorityData);
const message = hopperIntents.encodeAuthorityIntent(
  deploymentId, authorizingProgram, authorityAddress,
  state, firstSlot, lastSlot, instruction,
);
// Sign message with every key required by the authenticated state policy.
const proof = hopperIntents.encodeIntentProof(message, signatures);
```

Verify the authority account address, owner and deployment before using
its state. All nonce, epoch and slot arguments are `bigint`. The codec
preserves account ordering, duplicates and exact signer/writable flags.
Proof and policy decoders borrow byte regions through `subarray`; they
check framing, not signature validity. `intentRotation` constructs the
self-targeted action that binds the full replacement policy.

Run `node scripts/test-intent-client.cjs` for wire-format regression
tests, or append `--crypto` with OpenSSL 3.5+ to exercise real hybrid
Ed25519 and ML-DSA-44 signatures. The test accepts a generated
`intents.ts` path as well as the default source module.

### Account decoders

Each account type gets:

- A TypeScript interface with typed fields
- A `decode<Name>(data: Buffer): <Name>` function
- A discriminator constant for account identification

### Instruction builders

Each instruction gets:

- An `<InstructionName>Args` interface for typed arguments
- An `<InstructionName>Accounts` interface for required accounts
- A `create<InstructionName>Instruction(args, accounts, programId)` function
  that returns a `TransactionInstruction`

An instruction whose context takes [account groups](WRITING_HOPPER_PROGRAMS.md#the-same-accounts-several-times) gets one more interface for each group, `<Group>Keys`, and a field for it in `<InstructionName>Accounts`:

```typescript
const run = createPayInstruction(
  { cap },
  { publisher, press, titles: [{ book: firstBook, author: firstAuthor }] },
  programId,
);
```

The builder refuses a count the program would refuse, writes each group after the context's own accounts in the order the program takes them, and sets the signer and writable flags the group declares. A `[Title<'info>; 3]` field takes exactly three. A `Rest` or an `InTurn` field takes none to its bound. Remaining accounts that a handler declares after an array are still the `remainingAccounts` argument. The Kit builder does the same with addresses and signers, and the builders that derive addresses pass the groups through. The Rust, Kotlin, C, Python and Go generators expose the same group order and bounds.

### Accounts at a fixed address

Some accounts can only be one address. `pub system_program: Program<'info, System>` is the System program or the instruction fails. So is an account the context checks against a literal or a constant:

```rust
#[derive(Accounts)]
pub struct Open<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    #[account(address = hopper::address!("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"))]
    pub token_program: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}
```

The manifest carries that address on the account's row, in base58:

```json
{ "name": "system_program", "writable": false, "signer": false, "address": "11111111111111111111111111111111" }
```

A client does not ask for an account the manifest can place, by its seeds or by a fixed address. The builder writes it:

```typescript
// tokenProgram and systemProgram are not in OpenAccounts.
const open = createOpenInstruction({ amount }, { payer }, programId);
```

The manifest export fills the address in, for three kinds of field:

- a required `Program<'info, P>`, at `P`'s address
- an account checked with `address = hopper::address!("..")`, at the literal
- an account checked with `address = A_CONSTANT`, at the constant's value. The export runs the program's own code on the build host, so it reads the value there.

An account that can be at more than one address gets none, and the caller still passes it. That is an optional field, which is at the program's own address when it is left out. It is a derived account, whose seeds already say where it is. It is an `Interface` field, a program type the context is generic over, and an `address` that reads an account or an argument.

A fixed account can be a seed. Give that context a `ledger` under `seeds = [b"ledger", token_program]` and the builder derives it from the token program's address. The caller passes neither. A recipe that names a fixed account reads the address the same way, so an associated token account under a fixed token program derives from the wallet and the mint.

The Kit builder writes the same accounts with `address("..")`, and its resolved builder reads the address where a recipe names the account. The Kotlin, Python, C and Rust sections below say what each of those does. The explicit Go builder accepts each top-level key. Its resolved builder also fills fixed addresses when the instruction has a derivable account.

On the token fixture in [`bench/token-init`](../bench/token-init/program/src/lib.rs), 19 accounts over 11 instructions are no longer asked for.

### A fixed address inside an account group

An [account group](WRITING_HOPPER_PROGRAMS.md#the-same-accounts-several-times) fixes an address in the same three ways, and the account is then the same one in every group a call passes:

```rust
#[derive(AccountGroup)]
pub struct Hive<'info> {
    #[account(mut)]
    pub comb: StateMut<'info, Comb>,
    #[account(address = comb.keeper @ ApiaryError::NotTheKeeper)]
    pub keeper: UncheckedAccount<'info>,
    #[account(mut, address = HONEY_HOUSE @ ApiaryError::NotTheHoneyHouse)]
    pub honey_house: UncheckedAccount<'info>,
    #[account(address = hopper::address!("SysvarC1ock11111111111111111111111111111111"))]
    pub clock: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}
```

The export writes the address on the account's row of the group:

```json
{ "name": "hives", "group": "Hive", "min": 0, "max": 3, "accounts": [
  { "name": "comb", "writable": true, "signer": false },
  { "name": "keeper", "writable": false, "signer": false },
  { "name": "honey_house", "writable": true, "signer": false, "address": "8EKdKDq6GunEvgmJfxuK8fad7zWY4oTjnfKDEfo6weWe" },
  { "name": "clock", "writable": false, "signer": false, "address": "SysvarC1ock11111111111111111111111111111111" },
  { "name": "system_program", "writable": false, "signer": false, "address": "11111111111111111111111111111111" } ] }
```

The group's keys leave those three out, and the builder writes them for every group, each in its place among the others:

```typescript
// HiveKeys is { comb, keeper }. Three hives are six addresses, where they were fifteen.
const harvest = createHarvestInstruction(
  { frames },
  { beekeeper, hives: [first, second, third] },
  programId,
);
```

`keeper` is still asked for. Its address is read from the comb, so no manifest can say it. Two more kinds of group account are asked for whatever their row says:

- A [choice that decides who signs](#a-choice-that-decides-who-signs). The variant is the caller's to name.
- Every account of a group whose accounts are all fixed. Keys with nothing in them are not a struct C can write, and a caller hands over something for each group it passes.

What each client does with an account the group fixes:

| Client | The account |
| --- | --- |
| web3.js | `new PublicKey("..")` in the group's metas |
| Kit | `address("..")` |
| Kotlin | `PublicKey("..")` |
| Rust | `let fixed_<field>_<account> = Pubkey::new_from_array([..])`, once, before the groups |
| C | `HOPPER_<GROUP>_KEYS_<ACCOUNT>_ADDRESS`, a `static const HopperPubkey` beside the keys struct |
| Python | `"address"` on the account's row of `ACCOUNT_GROUPS`, written when a group's mapping leaves the account out |
| `hopper_sdk` builder | `group("hives", &[comb, keeper])`. All five work too, and a fixed one the program would refuse is `BuildError::GroupFixedAccountMismatch` |
| `hopper manager invoke` | `--group hives=comb:<address>,keeper:<address>`. The printout marks the rest `(fixed)` |
| Go | writes a literal `Pubkey` for each fixed member omitted from the generated group keys |

The program's own `ix` builders still take every account of a group. [`tests/group_fixed_addresses.rs`](../tests/group_fixed_addresses.rs) runs that group through the program and checks each client's text.

### The program's own account

A program that calls itself needs its own account in the instruction. The context checks it with `address = *ctx.program_id()`, and no export can print that address, because one manifest serves the program wherever it is deployed. A client already has it. It is the program id the builder is given, so the builder writes it:

```rust
#[derive(Accounts)]
pub struct Careen<'info> {
    pub captain: Signer<'info>,
    #[account(address = *ctx.program_id())]
    pub yard: UncheckedAccount<'info>,
}
```

```typescript
// yard is not in CareenAccounts.
const careen = createCareenInstruction({ captain }, programId);
```

The row has no `address`. A client reads the context's check, so a manifest exported before this rule builds the smaller call too. [`tests/fixed_account_addresses.rs`](../tests/fixed_account_addresses.rs) runs the program on what a builder made from the captain alone, and the program refuses any other address there.

`#[accounts(event_cpi)]` is where most programs meet this. It appends two accounts to a context: `event_authority`, a PDA of the program under one seed every Hopper program shares, and `event_program`, the program. Neither varies from one call to the next, and a client that derives addresses asks for neither:

```typescript
// eventAuthority and eventProgram are not in EmitReceiptAccounts.
const emit = createEmitReceiptInstruction({ authority, vault }, programId);
```

| Client | `event_authority` | `event_program` |
| --- | --- | --- |
| web3.js | derived by the builder | written |
| Kit | asked for by the plain builder, derived by the resolved one | written |
| Kotlin | derived by the builder | written |
| Rust | derived by the builder | written |
| `hopper_sdk` builder | derived | written |
| `hopper manager invoke` | derived | written |
| Python | derived by `account_metas`, given `program_id` | written by `account_metas`, given `program_id` |
| C | asked for | written by the metas function, given `program_id` |
| Go | asked for | asked for |

An optional program account is not this. Left out it is at the program's address and passed it is at another, so the caller still says which.

### A choice that decides who signs

A [`OneOf` field](WRITING_HOPPER_PROGRAMS.md#one-slot-several-account-types) binds as one of several account types. When one variant is a `Signer` and another is not, the same slot signs in one call and not in the next:

```rust
#[derive(OneOf)]
pub enum Approval<'info> {
    Warden(Signer<'info>),
    Council(State<'info, Council>),
}

#[derive(Accounts)]
pub struct Deliver<'info> {
    pub approval: OneOf<Approval<'info>>,
    #[account(mut)]
    pub store: OneOf<Store<'info>>,
}
```

The manifest publishes the variants on the account's row, in the order the program tries them, each with whether an account passed as it signs:

```json
{ "name": "approval", "writable": false, "signer": false, "oneOf": [{ "name": "Warden", "signer": true }, { "name": "Council", "signer": false }] }
```

`signer` is what the field declares on its own. A client asks which variant is passed only when the answer changes the instruction: the field does not sign by itself, one variant signs and another does not. Then the caller names the variant beside the account:

```typescript
const deliver = createDeliverInstruction(
  { sacks: 40n },
  { approval: warden, approvalAs: "Warden", store: silo },
  programId,
);
```

`store` is a choice too, a silo or a loft. Neither signs, so it stays an address and nothing is asked. A choice whose every variant signs is asked nothing either. Its row says `signer: true`.

| Client | How the caller names the variant |
| --- | --- |
| web3.js | `approvalAs: "Warden" \| "Council"` in `DeliverAccounts` |
| Kit | the same field, and `approval` takes `Address \| TransactionSigner` |
| Kotlin | `approvalAs: DeliverApprovalVariant`, an `enum class` |
| Rust | `approval_as: DeliverApprovalVariant`, an enum |
| C | `approval_as`, a `HopperDeliverApprovalVariant` |
| Python | the account as `("Warden", address)` |
| `hopper_sdk` builder | `passed_as("approval", "Warden")` |
| `hopper manager invoke` | `--account approval=@warden.json` signs, an address does not |
| Go | not asked. The meta carries the field's own flag |

An account of an [account group](WRITING_HOPPER_PROGRAMS.md#the-same-accounts-several-times) is asked the same way, in the group's keys: `{ sheet, signoff: foreman, signoffAs: "Foreman" }`. The enum is named after the group there, `WatchSignoffVariant`. That group also has a dock at a fixed address, which its keys leave out.

An optional choice is left out like any other optional account, and the variant named for it is not read then. In web3.js and Kit the field is optional with the account. Rust takes `None`, Kotlin `null`, C `NULL`, and Python the name left out. See [An account a call may leave out](#an-account-a-call-may-leave-out).

Nothing is asked for a choice the builder places itself, at its seeds or at a fixed address. An instruction that already has an account named `approval_as` keeps that name for it, and `approval` is then built with the field's own flag.

The Kit builder refuses a `TransactionSigner` passed as a variant that does not sign. The builders that derive addresses carry the field through. The release binding does not commit to the variants, so adding them moved no program's binding. The Hopper IDL and the Codama projection carry `oneOf` on the same rows. The Anchor IDL has no place for it.

### An account a call may leave out

A program takes an account that may not be there as an `Option`. A tombola draws a ticket. A steward may stand by and sign, the prize table is written when the ticket wins, and the buyer may have kept the counterfoil:

```rust
#[derive(Accounts)]
#[instruction(ticket: u32)]
pub struct Draw<'info> {
    pub keeper: Signer<'info>,
    #[account(mut, has_one = keeper)]
    pub drum: StateMut<'info, Drum>,
    pub steward: Option<Signer<'info>>,
    #[account(mut)]
    pub table: Option<UncheckedAccount<'info>>,
    #[account(seeds = [b"foil", drum, &ticket.to_le_bytes()], bump)]
    pub foil: Option<UncheckedAccount<'info>>,
    #[account(seeds = [b"tally", steward], bump)]
    pub tally: UncheckedAccount<'info>,
}
```

On the wire an account that is left out is the program's own address, read-only and unsigned. A caller does not write that. It says the account is not there, and the client writes the rest.

| Client | The steward | Left out |
| --- | --- | --- |
| web3.js | `steward?: PublicKey \| null` | leave it out, or `null` |
| Kit | `steward?: Address \| TransactionSigner \| null` | leave it out, or `null` |
| Rust | `pub steward: Option<Pubkey>` | `None` |
| Kotlin | `val steward: PublicKey? = null` | `null`, which is the default |
| C | `const HopperPubkey *steward;` | `NULL` |
| Python | a row with `"optional": True` | leave the name out of the mapping, or map it to `None` |
| `hopper_sdk` builder | `named("steward", key)` | `absent("steward")` |
| `hopper manager invoke` | `--account steward=<address>` | `--account steward=none`, or no flag for it |
| Go | `Pubkey` | pass the executing program ID for an omitted slot. The builder clears its signer and writable flags. |

The Rust builder writes one arm for each:

```rust
        match accounts.steward {
            Some(key) => AccountMeta::new_readonly(key, true),
            None => AccountMeta::new_readonly(*program_id, false),
        },
        match accounts.table {
            Some(key) => AccountMeta::new(key, false),
            None => AccountMeta::new_readonly(*program_id, false),
        },
```

The C metas function of such an instruction takes the program id after the accounts, since it has to write it: `hopper_draw_account_metas(&accounts, &program_id, out)`. Python's `account_metas` takes it as `program_id=`, and refuses to leave an account out without one.

The Rust and Kotlin builders derive the counterfoil, so there is no address to pass. The field is a flag, and the builder still finds the address:

```rust
pub struct DrawAccounts {
    pub keeper: Pubkey,
    pub drum: Pubkey,
    pub steward: Option<Pubkey>,
    pub table: Option<Pubkey>,
    /// Whether `foil` is passed.
    pub foil: bool,
}
```

Kotlin has `val foil: Boolean = true`, so a call that says nothing passes it. Python derives the counterfoil when the mapping says `"foil": True`, and leaves it out when the name is missing or `None`. In C the counterfoil is a pointer like the other two, and `hopper_draw_find_foil` finds the address to point it at. `hopper manager invoke` finds the counterfoil when the command line says nothing of it, and `--account foil=none` leaves it out.

The tally's seed is the steward. With no steward the program reads its own address in that slot, and so does the builder: `accounts.steward.as_ref().unwrap_or(program_id)` in Rust, `accounts.steward ?: programId` in Kotlin. Python's `account_metas` seeds the tally with the `program_id` it was given.

The same holds when the seed is an account the builder places. The tombola's `claim` has a stub at an address the drum gives it, which may be lost, and a page seeded by the stub:

```rust
    #[account(seeds = [b"stub", drum], bump)]
    pub stub: Option<UncheckedAccount<'info>>,
    #[account(seeds = [b"page", stub], bump)]
    pub page: UncheckedAccount<'info>,
```

The builder knows the stub's address whether the stub is passed or not. The program does not read it from there. With the stub left out, the stub's slot holds the program's address, and that is the seed of the page. So the builder seeds the page by the flag:

```rust
    let (page, _) = Pubkey::find_program_address(
        &[&b"page"[..], (if accounts.stub { &stub } else { program_id }).as_ref()],
        program_id,
    );
```

Kotlin writes `if (accounts.stub) stub else programId`. C writes `accounts->stub != NULL ? accounts->stub->bytes : program_id->bytes`. Python reads its mapping: `"stub": True` seeds the page with the stub, and a stub left out seeds it with `program_id`. The builder working from the manifest does the same after `absent("stub")`. An optional account at a fixed address that seeds another account follows the same rule.

Before this the Rust and Kotlin builders seeded the page with the stub's address either way. A claim built with `stub: false` named a page the program refused. [`tests/optional_account_clients.rs`](../tests/optional_account_clients.rs) runs the claim both ways and shows the program refusing the stub's page when the stub is left out.

Before this, the Rust, Kotlin, C and Python clients took an address for the steward and wrote it as a signer whatever it was. Passing the program id by hand gave a transaction the program would have to sign. The table went out writable the same way, and the Rust and Kotlin builders always passed the counterfoil.

`tests/optional_account_clients.rs` runs the tombola through all eight ways the three can be there or not, builds each from the manifest, and pins the lines above. The four clients were each compiled and run through the eight, and wrote what the program's own builder writes.

### A seed that names an account declared later

A program reads every account before it checks a seed, so a context can declare an account above the one that seeds it. A chain of beacons along a coast: the watch lights a flare, the flare is at an address its beacon gives it, and the night log has a page for the flare. The context names the log first:

```rust
#[derive(Accounts)]
#[instruction(number: u16)]
pub struct Light<'info> {
    pub watch: Signer<'info>,
    #[account(mut, has_one = watch)]
    pub station: StateMut<'info, Station>,
    #[account(seeds = [b"log", flare], bump)]
    pub log: UncheckedAccount<'info>,
    #[account(seeds = [b"flare", beacon], bump)]
    pub flare: UncheckedAccount<'info>,
    #[account(seeds = [b"beacon", station, &number.to_be_bytes()], bump)]
    pub beacon: UncheckedAccount<'info>,
}
```

A builder writes one address after another. It has to find the beacon first, then the flare, then the log, and it does, whatever order the fields are in:

```rust
    let (beacon, _) = Pubkey::find_program_address(
        &[&b"beacon"[..], accounts.station.as_ref(), &args.number.to_be_bytes()[..]],
        program_id,
    );
    let (flare, _) = Pubkey::find_program_address(
        &[&b"flare"[..], beacon.as_ref()],
        program_id,
    );
    let (log, _) = Pubkey::find_program_address(
        &[&b"log"[..], flare.as_ref()],
        program_id,
    );
```

The accounts still go on the wire in the order the context declares them: the log, the flare, the beacon.

| Client | How it gets the order |
| --- | --- |
| Rust, Kotlin, web3.js | the builder writes each address after the ones that seed it |
| Kit | `resolveKitAccounts` resolves an account a seed names before the account it seeds |
| Python | `find_account` finds the account a seed names first |
| C | `hopper_<instruction>_find_accounts` finds each address after the ones that seed it |
| `hopper_sdk` builder | goes round the accounts until nothing more is found |
| `hopper manager invoke` | the same |

Where the seeds leave a choice the context's order is kept. A context that declares each account below the ones that seed it generates what it did.

Two accounts that seed each other have no address anyone can find: `seeds = [b"left", right]` beside `seeds = [b"right", left]`. Nor has an account seeded by itself. A builder asks the caller for those, and an account they seed is found from the address the caller passes. `account_placement` says `Asked` for them.

Before this the Rust, Kotlin and web3.js builders wrote the addresses in the context's order. For the context above the Rust client stopped with ``cannot find value `flare` in this scope``, the Kotlin one with an unresolved reference, and the web3.js one used `flare` before its declaration. `hopper_sdk`'s builder, given one of two accounts that seed each other, found the other from it. It asks for both now, like the rest.

[`tests/seed_order_clients.rs`](../tests/seed_order_clients.rs) runs the program with the three declared log first, builds the call from the manifest, and pins the order in the three builders. The Rust, Kotlin, web3.js, Python and C clients of that program were each compiled and run, and each wrote the five accounts the program takes.

### An address under another program

A row's seeds are seeds under the program itself. An associated token account is under the token account program, so its row has no seeds. This context is from the token fixture in [`bench/token-init`](../bench/token-init/program/src/lib.rs):

```rust
#[derive(Accounts)]
pub struct OpenAssociated<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    pub wallet: UncheckedAccount<'info>,
    pub mint: UncheckedAccount<'info>,
    #[account(
        init,
        payer = payer,
        associated_token::mint = mint,
        associated_token::authority = wallet,
        associated_token::token_program = token_program,
    )]
    pub tokens: UncheckedAccount<'info>,
    pub token_program: Interface<'info, TokenPrograms>,
    pub associated_token_program: Program<'info, AssociatedTokenId>,
    pub system_program: Program<'info, System>,
}
```

Where `tokens` is stands in the manifest's address recipes: the program it is under, and each seed as bytes, an address, an account of the instruction or an integer argument.

```json
{
  "instruction": "open_associated",
  "pda": {
    "role": "tokens",
    "program": { "address": "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL" },
    "seeds": [{ "account": "wallet" }, { "account": "token_program" }, { "account": "mint" }]
  }
}
```

Every builder that derives an address reads it. The caller passes the payer, the wallet, the mint and the token program. The Rust builder writes the plan in a comment and finds the account:

```rust
// tokens: account wallet, account token_program, account mint, under ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL
let (tokens, _) = Pubkey::find_program_address(
    &[accounts.wallet.as_ref(), accounts.token_program.as_ref(), accounts.mint.as_ref()],
    &Pubkey::new_from_array([140, 151, /* 30 more */]),
);
```

Kotlin writes the program in base58:

```kotlin
val tokens = PublicKey.findProgramAddress(
    listOf(
        accounts.wallet,
        accounts.tokenProgram,
        accounts.mint
    ),
    PublicKey("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL"),
).publicKey
```

The Python row carries the seeds and the program they are under:

```python
("tokens", {"writable": True, "signer": False, "layout": "", "seeds": (("account", "wallet"), ("account", "token_program"), ("account", "mint"),), "under": "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL"}),
```

`account_metas` derives it when the mapping leaves it out. `find_account` takes `None` for the program id here, because nothing in this address is under the calling program. A program the caller passes is `"under": ("account", "cellar")`, and a seed that is an address is `("address", "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA")`.

The C header finds it with `hopper_<instruction>_find_<account>`, under the program the recipe names, and prints the same plan above the function. The Go package generates a finder for the same recipe and a resolver that places the required accounts in dependency order. The web3.js `addresses.ts` and the Kit resolver found these accounts already, and the [Codama IDL](#codama-idl) writes them as a `pdaNode`.

A builder follows a recipe only where it can read all of it:

- The account's row does not place it. A row with seeds or a fixed address is followed, and the recipe is not.
- The account is required, and is no [choice](#a-choice-that-decides-who-signs) the caller is asked about.
- The manifest has one recipe for that account of that instruction.
- There are at most 15 seeds, and none of the byte seeds is longer than 32 bytes.
- Every account it names, as a seed or as the program, is one required account of the instruction.
- An integer argument has the width and the sign the recipe gives it.
- Following it does not lead back to the account. Two accounts whose recipes seed each other are both the caller's.

Otherwise the account stays in `<Instruction>Accounts` and the caller passes it, as every account under another program was passed before.

Checked on a cider press. Its basket and its vat are token accounts, its cask is under a program passed as an account with a big-endian `u16` argument among the seeds, its ledger has an address among its seeds, and its stave is under a program at a fixed address, with bytes that are no text and a signed `i64` among the seeds. The Rust client under clippy, the Kotlin client under `kotlinc -Werror`, the Python module and the web3.js client each built both instructions from the three accounts a caller has, and all four wrote the same twelve accounts. The Rust side was held to `Pubkey::find_program_address`.

In Rust the recipes are `ProgramManifest::address_recipes`. The command line fills them in from the document's `addressRecipes` when it reads a manifest, and `program_manifest()` reads the program's own the first time it is called. Both use one reader, `placement::AddressRecipe::read`, which takes a recipe's text and refuses what it does not know. So [`hopper_sdk`'s builder](#building-from-the-manifest-in-rust) finds these accounts for a caller that links the program, and `hopper manager invoke` finds them from the manifest it reads and prints them `(derived)`. The static `PROGRAM_MANIFEST` carries none. It is compiled before an address has a value, and the release binding is of the static, so the recipes change nothing on chain.

### An account the write set clears

A context can say everything it changes: `strict_writes` for the bytes, `lamports(..)` for the balances. An account in neither list is one the program cannot change, so there is no reason to lock it for writing. A write lock is a flat 300 CU, and it makes every transaction that touches the account wait for yours.

The sentinel's fee collection is that kind of context:

```rust
#[derive(Accounts)]
#[accounts(strict_writes, lamports(fee_sink))]
pub struct CollectFees<'info> {
    #[account(mut(revision))]
    pub config: Account<'info, Config>,
    pub fee_sink: UncheckedAccount<'info>,
    pub treasury: UncheckedAccount<'info>,
    pub admin: Signer<'info>,
}
```

The treasury is in neither list. The manifest Hopper exports already has it read-only, because the field is not `mut`. A manifest written by hand, or one brought over from a framework where "writable when in doubt" is the habit, can say `"writable": true` for it. Every client sends it read-only anyway:

| Client | The treasury |
| --- | --- |
| web3.js | `{ pubkey: accounts.treasury, isSigner: false, isWritable: false }` |
| Kit | `kitAccountMeta(accounts.treasury, programId, false, false, false)` |
| Rust | `AccountMeta::new_readonly(accounts.treasury, false)` |
| Kotlin | `AccountMeta(accounts.treasury, signer = false, writable = false)` |
| C | `out[2].is_writable = false;` |
| Python | `("treasury", {"writable": False, "signer": False, "layout": ""})` |
| Go | `{Pubkey: accounts.Treasury, IsSigner: false, IsWritable: false, Layout: ""}` |
| `hopper manager invoke` | `[2] treasury                 writable=false signer=false` |

The rule is the manifest's, and it is narrow:

- Both halves have to be there, `strictWrites` and `mutationComplete`. With the bytes alone nothing is cleared. An account can be paid without a byte of it being written, so a missing byte range proves nothing about its balance.
- An account with a byte range or a lamport permission stays as declared.
- It only ever takes the flag away. An account declared read-only is never sent writable.
- An account of a group keeps its declared flag, and a remaining account the flag its caller gives it. A write set names fixed positions.

Before this the Kotlin, C, Python and Go clients wrote the declared flag, and the other three wrote the cleared one. A manifest a Hopper program exports never has such a row, so nothing regenerates differently there.

`tests/strict_writes_manifest_integration.rs` pins the row in all seven, builds the same call from the manifest in Rust, and runs the program with the account read-only. `hopper contention` prints what a write set saves. See [CONTENTION.md](CONTENTION.md).

### A name the client's language keeps

A program is written with the words its subject uses. A lost property office has a find that comes `from` someone, is an `object` of some `class`, and goes in the `register`:

```rust
#[hopper::state(disc = 47, version = 1)]
pub struct Find {
    pub from: Address,
    pub long: WireU64,
    pub when: WireI64,
    pub register: WireU32,
    pub object: WireU16,
    pub offset: WireU16,
    pub len: u8,
    pub class: u8,
    pub signed: WireBool,
    pub data: [u8; 8],
}

#[derive(Accounts)]
#[instruction(long: u64)]
pub struct Enter<'info> {
    pub from: Signer<'info>,
    #[account(mut)]
    pub object: StateMut<'info, Find>,
    #[account(address = RECORDS)]
    pub data: UncheckedAccount<'info>,
    #[account(seeds = [b"shelf", &long.to_le_bytes()], bump)]
    pub default: UncheckedAccount<'info>,
    #[account(seeds = [b"slip", from], bump)]
    pub new: UncheckedAccount<'info>,
    pub package: Option<UncheckedAccount<'info>>,
}
```

Rust takes every one of those words. Python keeps `from`. Kotlin keeps `object`, `when` and `package`. C keeps `long`, `register`, `signed` and `default`. C++ and JavaScript keep `class` and `new`. Generated as it used to be, only the Kit client of this program compiled. The web3.js client had 12 errors, the C header 29, the Kotlin files 74, the Rust client 1, and the Python module did not parse.

A client now spells such a name so its language takes it. Every other name is spelled as it always was.

A member is a struct field, a property or a named parameter. It is escaped only where the word is a keyword of the language:

| Client | A keyword as a member | In this program |
| --- | --- | --- |
| Rust | raw, `r#type`. `self`, `super` and `crate` have no raw form and take an underscore | none: each of these words is a plain name in Rust |
| C | an underscore after it. C and C++ keywords both, so the header can be included from C++ | `uint64_t long_;`, `HopperPubkey new_;` |
| Python | an underscore after it, and after a field called `decode`, which is the dataclass's own method | `from_: bytes`, `build_enter(long, when, pass_, class_, signed, short)` |
| Kotlin | backticks | ``val `object`: PublicKey``, ``args.`when` `` |
| web3.js, Kit | nothing. A property may be any word | `accounts.default`, `args.class` |
| Go | nothing. A field is exported, so it starts with a capital | `From`, `Object` |

A variable is a name a generated function binds for itself. A decoder reads each field into one before it builds the struct, and a builder holds each account it places. A variable is kept clear of the keywords and of the function's own names too. The Rust builder has the instruction data in `data`, so the account `data` that it writes is `data_`:

```rust
    let data = encode_enter_data(args)?;
    // 7DYCAhqwQSKqqL1h8V1XmY1BTcMWxrASQYKNMy87jeg3
    let data_ = Pubkey::new_from_array([92, 92, /* 30 more */]);
```

The Python decoder calls `len`, so the field `len` is read into `len_`. The dataclass still says `len`:

```python
        len_ = struct.unpack_from("<B", buf, 72)[0]
        return cls(from_=from_, long=long, when=when, register=register, object=object, offset=offset, len=len_, class_=class_, signed=signed, data=data)
```

The web3.js builder writes `const data_ = new PublicKey("..")` and `const [new_] = PublicKey.findProgramAddressSync(..)`, and `EnterAccounts` still has `default` and `package`. The Kotlin builder writes `val data_ = PublicKey("..")`.

| Client | The names a generated function has for itself |
| --- | --- |
| Rust | `account_metas`, `accounts`, `args`, `data`, `group`, `offset`, `program_id`, `remaining_accounts` |
| Python | `actual_id`, `bool`, `buf`, `bytes`, `cls`, `int`, `len`, `struct` |
| Kotlin | `accounts`, `args`, `data`, `element`, `group`, `index`, `keys`, `offset`, `present`, `programId`, `remainingAccounts` |
| TypeScript | `accounts`, `args`, `data`, `group`, `groups`, `inputAccounts`, `keys`, `offset`, `optionalMeta`, `own`, `programId`, `remainingAccounts`, `remainingSnapshot`, `resolved`, `snapshot`, `value`, `view` |

A variable takes underscores until it is no other variable of its function. A layout with a `data` and a `data_` reads them into `data__` and `data_` in Rust. Two variables of one name would compile and hand back the wrong bytes, so this one is not left to the compiler.

Three things do not change.

- A name made from another is made from the name the program wrote: `short_len` beside `short_`, `approval_as`, `shortBytes`, `FIND_DATA_OFFSET`, `build_enter`.
- Text is the program's name. The Python account rows say `("from", {..})`. `asked_accounts()` lists `from`, and a caller writes `named("from", key)` and `hopper manager invoke --account from=..`. An escape is a spelling inside one generated file and no part of the interface.
- A program with none of these names gets the same clients, byte for byte. 28 manifests in the tree were generated before and after, and no file differs.

`declare_program!` reads an interface that may come from another language, and writes a word Rust keeps the same way:

```rust
hopper::declare_program!(chess_club, "idl/chess_club.json");

let accounts = chess_club::MoveAccounts { r#match: board, self_: player, r#ref: referee };
let args = chess_club::MoveArgs { r#type: 2, r#move: 0x0c1c, r#final: true, r#match: 41 };
let call = chess_club::r#move(&program_id, &accounts, args);
```

A Hopper program can use a word Rust keeps too. It writes the word raw, and the prefix stays in the Rust source:

```rust
#[hopper::state(disc = 58, version = 1)]
pub struct Game {
    pub r#where: Address,
    pub r#break: WireU16,
    pub r#type: u8,
    pub r#for: u8,
    pub against: u8,
    pub r#final: WireBool,
}

#[derive(Accounts)]
#[instruction(r#break: u16)]
pub struct Report<'info> {
    pub r#ref: Signer<'info>,
    #[account(mut, has_one = r#where)]
    pub r#match: StateMut<'info, Game>,
    pub r#where: UncheckedAccount<'info>,
    #[account(seeds = [b"box", r#where, &r#break.to_le_bytes()], bump)]
    pub r#box: UncheckedAccount<'info>,
}
```

The manifest says `where`, `break`, `type`, `ref`, `match` and `box`. So do the layout fingerprint, the seed and `has_one` rows, and the name a check logs. A constant made from a field is `Game::TYPE_OFFSET`. A handler can be `pub fn r#move(..)`: the instruction is `move`, and the program's own builder is `rugby_club::ix::r#move`.

From there each client follows the table above. The Rust client has `pub r#where: Pubkey`, C and Python have `break_` and `for_`, Kotlin has `` `break` ``, TypeScript has `accounts.match`. A caller working from the manifest writes `named("ref", key)`.

A word that is no keyword needs no prefix. If it gets one, write it the same way each time: the macros pair names as they are written.

Two limits.

- Members are not told apart. A struct with a `class` and a `class_` gets two members named `class_` in Python and in C, and the client's compiler refuses it.
- The declarative `hopper_layout!` macro writes a raw field name down with its prefix. `#[hopper::state]` does not.

A type name is kept clear of the client's own in every client: see [Two names of one spelling](#two-names-of-one-spelling).

`tests/reserved_names.rs` runs the office, builds its instructions from the manifest by the program's names, and pins each spelling above. Beyond it, every reserved word of the five languages, 246 of them, was put in every place a name goes: a field, an argument, an account in each role, a group and a group's account, 248 instructions in all. web3.js and Kit compile under `tsc --strict`, the header under `gcc -std=c11 -pedantic -Wall -Wextra -Wshadow -Wconversion -Werror` and under `g++`, Kotlin under `-Werror`, Rust under clippy with `-D warnings`, and the Python module imports, builds and decodes. The Go client was read and not compiled then. The Go clients of the name-collision manifests were built and vetted on December 14, 2026, as the list further down says.

`tests/raw_identifiers.rs` runs a rugby club written with raw names and pins the spellings above. Its clients go through the same compilers, and the Python and Rust clients build the bytes the program took. One place was left out of the 246 words: the name of an instruction. 128 words are each the name of one now, half of them with an account group, and every client compiles. An instruction's name is only ever part of another name: `createClassInstruction`, `build_class`, `class_ix`.

### Two names of one spelling

A fundraiser keeps a pledge for each backer. The instruction that adds to one is called what the account is, the pledge holds its `total`, and the receipt the program logs is a `Pledge` too, in a module of its own:

```rust
#[hopper::state(disc = 61, version = 1)]
pub struct Pledge {
    pub backer: Address,
    pub total: WireU64,
}

pub mod receipts {
    #[hopper::pod]
    #[hopper::event(tag = 1)]
    #[derive(Clone, Copy)]
    #[repr(C)]
    pub struct Pledge {
        pub amount: WireU64,
        pub total: WireU64,
    }
}

#[derive(Accounts)]
pub struct Give<'info> {
    pub backer: Signer<'info>,
    #[account(mut, has_one = backer)]
    pub pledge: StateMut<'info, Pledge>,
}

#[instruction(0)]
pub fn pledge(ctx: Ctx<Give>, amount: u64) -> ProgramResult {
    let pledge = &mut ctx.accounts.pledge;
    let total = pledge.total.get() + amount;
    pledge.total.set(total);
    hopper::systems::emit_event_tagged(
        1,
        &receipts::Pledge {
            amount: WireU64::new(amount),
            total: WireU64::new(total),
        },
    )
}
```

None of that troubles the program. One pledge is a type, one is a function, and the third is a type in another module. A generated client is one flat list of names, though, and there they meet. `PLEDGE_DISC` is the account's discriminator and the instruction's tag. `PLEDGE_TOTAL_SIZE` is the size of the account and the size of its field. In Python `Pledge` is the account's class and the receipt's.

| Client | Generated as it used to be |
| --- | --- |
| Rust | `PLEDGE_DISC` and `PLEDGE_TOTAL_SIZE` are each defined twice, and the client does not compile |
| C | `HOPPER_PLEDGE_DISC` is defined twice. gcc warns and goes on with the second, so the macro a caller checks an account against is 0, the instruction's tag, where the account holds 61 |
| Go | `PledgeDisc` is declared twice, which Go does not allow |
| Python | `class Pledge` is written twice. Python takes the second binding of a name without a word, so `Pledge` is the receipt and the account's decoder is gone: `Pledge.decode` of an account raises `event tag mismatch` |
| web3.js, Kit, Kotlin | compile |

Every client now keeps a roll of the names at the top of the file. Kotlin's four files are one package, so one roll holds the names of all four. The four web3.js modules share one too, since `index.ts` exports them all from one place. Each name is asked for by what it belongs to: a layout, a field of a layout, an instruction, an account or a group of an instruction, an event.

- A name only one of them asks for is written as asked.
- When two ask for one name, the first has it. The later one takes an underscore, and another until the name is nobody's. Layouts ask first, then instructions, then events, each in the manifest's order.
- A name the client has for itself is never given. Whoever asks for it takes the underscore.

The fundraiser's Rust client now reads:

```rust
pub const PLEDGE_DISC: u8 = 61;
pub const PLEDGE_TOTAL_SIZE: usize = 56;
pub const PLEDGE_TOTAL_OFFSET: usize = 48;
pub const PLEDGE_TOTAL_SIZE_: usize = 8;

pub const PLEDGE_DISC_: u8 = 0;
pub const PLEDGE_DISCRIMINATOR: &[u8] = &[0];
```

The header has `#define HOPPER_PLEDGE_DISC 61u` and `#define HOPPER_PLEDGE_DISC_ 0u`. The Go file has `const PledgeDisc byte = 61` and `const PledgeDisc_ byte = 0`. The Python module has `class Pledge` for the account and `class Pledge_` for the receipt, and `EVENT_DECODERS` has `Pledge_` under tag 1. The names are settled before a line is written, so a use is spelled as its definition is: `decode_pledge` checks the length against `PLEDGE_TOTAL_SIZE`, and the decoder of a layout called `Instruction` returns `Instruction_`.

| Client | The names it has for itself |
| --- | --- |
| Rust | The imports `AccountMeta`, `Instruction` and `Pubkey`. Its own `ClientError`, `HOPPER_HEADER_SIZE`, `LAYOUT_ID_OFFSET`, `LAYOUT_ID_LENGTH`, `V1Limits`, `v1_limits`, `read_layout_id`, `set_compute_unit_limit_ix` and `COMPUTE_BUDGET_PROGRAM_ID`. The types and traits of the standard prelude: `Option`, `Result`, `Vec`, `String`, `Box` and the rest |
| C | `HopperPubkey`, `HopperAccountMeta`, `HopperClientError`, the nine `HOPPER_CLIENT_` results, `HOPPER_HEADER_SIZE`, `HOPPER_LAYOUT_ID_OFFSET`, `HOPPER_LAYOUT_ID_LENGTH` and the header's `hopper_` helpers |
| Go | `Pubkey`, `AccountMeta`, `Instruction`, `HeaderSize`, `LayoutIDOffset`, `LayoutIDLength`, `LayoutMismatchError`, the six `Err` values and the four packages it imports |
| Python | The imports `dataclass`, `ClassVar` and `struct`. Its own `HopperHeader`, `assert_layout_id`, `find_program_address`, `find_account`, `account_metas`, `DISCRIMINATORS`, `EVENT_DECODERS`, `HEADER_LEN`, `LAYOUT_ID_OFFSET` and `LAYOUT_ID_LENGTH`. Python's `True`, `False` and `None`, and the exceptions the module raises, `ValueError` and `KeyError` |
| Kotlin | The imports `PublicKey`, `AccountMeta`, `Instruction`, `BaseInstruction`, `ByteBuffer` and `ByteOrder`. Its own `HopperHeader`, `decodeHeader`, `Discriminators`, `LayoutIdentity`, `AccountEncoding`, `LayoutMismatchException`, `assertLayoutId`, `assertCompactLayout`, `layoutFingerprint`, `HEADER_SIZE`, `COMPACT_BODY_OFFSET`, `LAYOUT_ID_OFFSET` and `LAYOUT_ID_LENGTH`. The types of Kotlin the files write: `String`, `Boolean`, `ByteArray`, `List`, `StringBuilder`, `Charsets`, `RuntimeException` and the eight integers from `Byte` to `ULong` |
| web3.js | The imports `PublicKey`, `TransactionInstruction`, `AccountMeta` and `Buffer`. Its own `HopperHeader`, `decodeHeader`, `Discriminators`, `LayoutIdentity`, `AccountEncoding`, `assertLayoutId`, `assertCompactLayout`, `layoutFingerprint`, `HEADER_SIZE`, `COMPACT_BODY_OFFSET`, `LAYOUT_ID_OFFSET`, `LAYOUT_ID_LENGTH`, `ProgramErrors`, `describeError`, `V1Limits`, `v1Limits`, `buildAccountPlans` and the five names of the touch map. The fourteen names `index.ts` exports beside the four modules, `scheduleTransactions` and `planAccountTable` among them. The 21 globals the files write: `Array`, `BigInt`, `DataView`, `Error`, `Map`, `Math`, `Number`, `Object`, `Omit`, `Parameters`, `Partial`, `Pick`, `Promise`, `RangeError`, `Readonly`, `Record`, `ReturnType`, `Set`, `String`, `TextEncoder` and `Uint8Array` |
| Kit | The 29 names it imports from `@solana/kit`, `Address`, `Instruction`, `AccountMeta`, `Rpc` and `TransactionSigner` among them. Its own 34, among them `LayoutIdentity`, `AccountEncoding`, `Grant`, `HEADER_SIZE`, `assertLayoutId`, `fetchKitAccount`, `resolveKitAccounts` and `prepareV1Transaction`. The same 21 globals |

The lists in full are the `_KEPT` tables in `crates/hopper-schema/src/reserved.rs`.

So a layout called `Instruction` is `pub struct Instruction_` in Rust and `type Instruction_ struct` in Go, and every builder still returns the `Instruction` it returned. C puts `Hopper` before each name, so there that layout is `HopperInstruction` and nothing is in its way. The one that meets the header is a layout called `AccountMeta`, which is `HopperAccountMeta_`. A layout called `StakeArgs` beside an instruction `stake` keeps its name, and the instruction's arguments are `StakeArgs_`.

In Python a layout called `HopperHeader` replaced the module's own class, and one called `ClassVar` the name every dataclass is written with. One called `True` did not parse. One called `ValueError` turned every refusal of the module into a `TypeError`, since `raise ValueError(..)` then built a dataclass. They are `HopperHeader_`, `ClassVar_`, `True_` and `ValueError_` now. The library can also write one section of the module on its own (`PyAccounts`, `PyInstructions`, `PyEvents`), and a class has the name there that it has in the whole module.

The Kotlin client is four files in one package, and a package declares a name once. A layout called `HopperHeader`, `LayoutIdentity` or `Discriminators` was declared twice. One called `Header` wanted `HEADER_SIZE` and `decodeHeader`, which are the header's. One called `PublicKey` met the sol4k type of every address, and its decoder did not type-check. One called `String` became the type of every `String` the files write, since a class of the package comes before Kotlin's own of its name. A layout called `DrawArgs` or `DrawAccounts` beside an instruction `draw` was declared twice, and so was one called `VaultEvent` beside an event `Vault`. None of those compiled. The layout keeps what it asked for unless the client has it, and the later one takes the underscore: `HopperHeader_`, `HEADER_SIZE_` and `decodeHeader_`, `PublicKey_`, `String_`, `DrawArgs_` for the instruction's arguments, `VaultEvent_` for the event's class. A Kotlin constant is the name in capitals with nothing between its words, so the layout `VaultEvent` has `VAULTEVENT_DISC` and the event has `VAULT_EVENT_DISC`, and those two never met. The library can write one file on its own (`KtAccounts`, `KtInstructions`, `KtEvents`), and a name there is what it is in the package.

The web3.js client is four modules, and `index.ts` exports all four. A name two modules export is an error where the index meets it. A layout called `HopperHeader` or `Discriminators` was exported by `types.ts` and by `accounts.ts`. One called `DrawArgs` or `DrawAccounts` beside an instruction `draw` was exported by `accounts.ts` and by `instructions.ts`, and one called `VaultEvent` beside an event `Vault` by `accounts.ts` and by `events.ts`. A layout called `PublicKey` met the import every address is typed with, one called `Header` wanted `HEADER_SIZE`, and one called `Uint8Array` became the type of the bytes every decoder reads. None of those compiled. The Kit client is one file. There a layout called `Address`, `Instruction`, `AccountMeta` or `Rpc` met an import, one called `Grant` or `KitAccount` met the file's own names, and one called `Promise`, `Omit` or `Record` became what the file means by that word. The names are settled as they are in Kotlin: `HopperHeader_`, `HEADER_SIZE_` and `decodeHeader_`, `PublicKey_`, `DrawArgs_` for the instruction's arguments, `VaultEvent_` and `decodeVaultEvent_` for the event, `Address_`, `fetchKitAccount_`. The library can write one module on its own (`TsAccounts`, `TsInstructions`, `TsEvents`), and a name there is what it is in the client.

The command line writes more TypeScript beside a client. For web3.js it is `addresses.ts`, whose builders find the derived addresses before they call the client's. For Kit it is a `resolve<Name>Accounts` and a `create<Name>InstructionResolved` for each instruction with a derived address, at the end of the file. Both are spelled from the client's roll. A wrapper names the builder and its types as the client does, and the three names a Kit wrapper adds are asked for with the rest: beside a layout called `MakeResolvableAccounts` the wrapper's type is `MakeResolvableAccounts_`. A tool that writes TypeScript of its own beside a client gets the names from `clientgen::TsNames`. `TsNames::web3(&manifest)?.builder(ix)` is `createMakeInstruction`, or what the roll settled on in its place.

The Rust prelude is kept whole. A layout called `String` compiled as long as no instruction took a string. It is `String_` now whatever else the program declares, so adding a string argument later does not rename a struct a caller already uses.

Kotlin has three names like that. A layout called `AccountMeta` or `Instruction` compiled, since the file it is in does not import sol4k's, and a caller with both in reach had to say which one it meant. They are `AccountMeta_` and `Instruction_` now. A layout called `Compact` got an `assertCompactLayout` of its own beside the client's, and Kotlin told the two apart by their parameters. The layout's is `assertCompactLayout_` now.

TypeScript has more, since a module may declare a name the language has. In web3.js a layout called `AccountMeta` or `Buffer` compiled, since `accounts.ts` imports neither. So did one called `Error`, `Map`, `Omit`, `Promise`, `Record` or `String`, since that module does not write those words. In Kit `Error`, `Map` and `String` compiled, and `Omit`, `Promise` and `Record` did not. Whether such a name compiled turned on what else the file wrote, as with Rust's `String`. Each client keeps the list above whole, so they are `AccountMeta_`, `Buffer_`, `Error_`, `Map_` and so on now. One Kit client compiled and was wrong. TypeScript joins two interfaces of one name into one and says nothing. A layout called `MakeArgs` beside an instruction `make` gave one `MakeArgs` with the account's seven fields, and the builder asked for all seven where the instruction takes two. The layout keeps `MakeArgs` and the instruction's arguments are `MakeArgs_`.

Three things do not change.

- A program with no two such names gets the clients it got. 28 manifests in the tree were generated before and after, and no file of any client differs.
- The manifest says `pledge` for the account and for the instruction. A caller working from it writes `named("pledge", key)`. An underscore is a spelling inside one generated file and no part of the interface. The Python module's `DISCRIMINATORS` is keyed by text, so its key is `"Pledge"` whatever the class is called.
- A member is not on the roll. A field, a property or a parameter is spelled by the rules of the section above.

Where this is behind.

- Members are still not told apart. A struct with a `class` and a `class_` is refused by the client's compiler, as the section above says. Kotlin's `Discriminators` object has a member for each layout, in capitals, so two layouts whose names differ only in case are one member there and it does not compile.
- The Go files compile. On December 14, 2026, the 45 Go clients of the name-collision manifests were each built as a package of their own under Go 1.27.5, with `GOPROXY=off` and nothing but the standard library. `go build` and `go vet` reported nothing for any of them. `gofmt -l` listed all 45, so the generator gained a last pass that lays a file out the way gofmt does: sorted imports, struct field types in one column, the body of an `if`, a `for` or a `case` on its own line, an empty literal closed where it opens, and an empty line between declarations of different kinds. After it `gofmt -l` lists none of 56 generated files, the 45 and eleven more, eight of them from the example programs' manifests, and none of the four clients the tests write. Those four pass their 12 `go test` cases, which is the Go step of the hosted workflow run locally. Until then the Go text had only been read: 28 manifests, each with one name chosen to collide in some client, were written to Go before and after. Seven of the files declared a name twice before. None does now, and the 16 lines that changed are the ones with the underscore.

`tests/crowded_names.rs` runs the fundraiser and pins these names in the Rust client, the header, the Go file and the Python module. It also pins the Kotlin package and the two TypeScript clients, where the three pledges are three names and none takes an underscore. Each of the seven writers also has a test that reads its own output, lists every name at the top of the file, and fails if one is neither on the roll nor the client's own, or is there twice. A name added to a writer later cannot go round the roll. The Python writer's test also holds every exception the module raises to the list of names it keeps.

Beyond the tree, ten manifests with one collision each were generated as Rust: a field called `total`, a layout named as an instruction and one named as its arguments, and layouts called `Instruction`, `Pubkey`, `AccountMeta`, `ClientError`, `Option`, `Result` and `Vec`. All ten failed to compile before, and all ten pass clippy with `-D warnings` now. The header of four of them compiles under `gcc -std=c11 -pedantic -Wall -Wextra -Wshadow -Wconversion -Werror` and under `g++`. The fundraiser's Rust client was run: it decodes a pledge under `PLEDGE_DISC` and builds the call with tag 0 and the two accounts the program takes. A C program built on its header reads 61 where the old header gave it 0. The Python module was run before and after. Before, `Pledge` was the receipt's class, with the fields `amount` and `total`. Now it is the account's, an account decodes through it, and a receipt decodes through `Pledge_` and through `EVENT_DECODERS`. Six more modules have a class named `HopperHeader`, `ClassVar`, `True` or `ValueError`, or an event named as an account. Three of them bound a name twice before and one did not parse. All six import now, and no module binds a name of the program's twice.

Fifteen manifests were written as Kotlin and compiled against sol4k with warnings as errors. Nine did not compile before: layouts called `PublicKey`, `Header`, `HopperHeader`, `LayoutIdentity`, `Discriminators` and `String`, one named as an instruction's arguments, one as its accounts and one as an event's class. All fifteen compile now. Three more are the ones above whose name changed. The last three, the fundraiser among them, are the text they were.

34 manifests were written as web3.js and as Kit and checked under `tsc --strict`. Before, 11 failed as web3.js and 16 as Kit, and 21 failed in one client or the other. All 34 pass in both now. Three of them are the escrow of the examples with a layout named as the arguments of `make`, as its accounts, and as the type its address wrapper takes, so the modules the command line writes were compiled with the names moved under them. Thirteen compiled in both before. Nine of those are the text they were, the fundraiser among them, and the other four are ones above whose name changed.

### Events

Each event gets:

- A TypeScript interface with typed fields
- A `decode<Name>Event(data: Buffer): <Name>Event` function

## Solana Kit 8 and transaction v1

Use the independent Kit target to generate a single importable TypeScript module:

```sh
hopper compile --emit kit hopper.manifest.json --out client/kit.ts
npm install @solana/kit@^8.3
```

It shares the legacy generator's instruction encoding, argument bounds, account
order and effective writable roles. It accepts Kit addresses and signer objects
directly, handles optional accounts using the executing program's address, and
supports explicitly supplied remaining accounts. Both generators also decode
accounts using shared layout checks and wire-field mappings. Headered accounts
must match the discriminator, version and layout fingerprint; compact accounts
follow their size and discriminator rules. The Kit module uses Kit address
decoders and does not import web3.js or Buffer.

The synchronous `create<Name>Instruction` accepts explicit account addresses.
Where the manifest publishes resolvable PDA seeds, the CLI also generates
`resolve<Name>Accounts` and `create<Name>InstructionResolved`. These async
functions use Kit's PDA derivation, including account dependencies, byte
literals, foreign program addresses and validated integer seed recipes.
Omitted resolvable accounts use the canonical address; pass an explicit
address to select a noncanonical account, or null to omit an optional account.
Unclassified seed expressions remain caller-supplied. Cyclic dependencies
require an explicit address to break the cycle. Record and observation
builders remain available in the legacy SDK.

```ts
import { address, createSolanaRpc, signTransactionMessageWithSigners } from "@solana/kit";
import { createDepositInstruction, createV1Message } from "./kit";

// payer is a Kit TransactionSigner and vaultAddress is the program's PDA.
const rpc = createSolanaRpc("https://api.devnet.solana.com");
const { value: lifetime } = await rpc.getLatestBlockhash().send();
const ix = createDepositInstruction(
  { amount: 1n }, { authority: payer, vault: vaultAddress }, address(programAddress),
);
const message = createV1Message(payer, lifetime, [ix], {
  computeUnitLimit: 50_000,
  loadedAccountsDataSizeLimit: 1_000_000,
});
const signed = await signTransactionMessageWithSigners(message);
```

The example assumes a deposit instruction with those roles. Use your program's
generated names and budgets. The limits are explicit; a version 1 message with
zero limits fails. Priority fees are total lamports and address lookup tables
are not available. `prepareV1Transaction` measures the complete unsigned wire
transaction, including signature slots. `compareV1TransactionPlans` compiles
each alternative with the same blockhash and resource configuration, simulates
the exact unsigned bytes, and returns the passing plans with minimal account
grants. It requires caller-supplied on-chain outcome checks and does not sign or
send. Simulated outcomes are slot-specific.

Use `prepareEstimatedV1Transaction(rpc, payer, lifetime, instructions)` to
measure compute and loaded account data with the maximum resource limits,
apply configurable margins, then simulate the exact resource-limited message.
The compute margin defaults to 10 percent. Loaded data rounds up to 32 KiB
pages, the block cost model's unit of accounting, with an optional additional
margin. The builder enforces the current 64-address and 64-instruction v1
limits; SIMD-0596's proposed 96-address limit is not active.
The returned `wire` is unsigned, and the returned `config`, measured usage
and verification slot describe that message. It does not send or sign. A
rejection or missing resource measurement stops preparation. Priority fees
and heap size remain caller choices.

For each layout, `fetch<Name>` requires an existing account,
`fetchMaybe<Name>` returns null for a missing account, and `fetchAll<Name>`
fetches up to 100 addresses in one request, preserving order and missing
entries. All reject the wrong program owner, executable accounts and invalid
layouts. Supply the expected owner program and optional RPC fetch config.

## Kotlin Generation

Kotlin generation is implemented today. The generator emits a file-marked
bundle targeting `org.sol4k` primitives:

- `Types.kt` with header and discriminator helpers
- `Accounts.kt` with data classes and decoders
- `Instructions.kt` with typed argument/account classes and builders, and
  a `decode<Instruction>Return` for each instruction that
  [returns a value](#what-a-handler-returns)
- `Events.kt` with event data classes and decoders

Encoding and decoding use explicit little-endian `ByteBuffer` operations, so
the generated Kotlin stays close to Hopper's wire model. A field declared
`WireU64` is a `ULong` and an `Address` is a sol4k `PublicKey`. An account
whose seeds are literals, accounts and integer arguments is derived in the
builder with `PublicKey.findProgramAddress`, so the caller does not pass it.
So is one [under another program](#an-address-under-another-program), from
its address recipe.
An account [at a fixed address](#accounts-at-a-fixed-address) is a `val` in
the builder, `PublicKey("..")`, and the accounts class does not have it.
[The program's own account](#the-programs-own-account) is
`val <name> = programId`. A
[choice that decides who signs](#a-choice-that-decides-who-signs) is an
`enum class <Instruction><Account>Variant` and a property `<account>As`
after the account's.

An instruction with account groups gets a `<Group>Keys` data class for each
group and a `List` of them in its accounts class. The builder refuses a
wrong count with `require` and sets each account's flags. Remaining accounts
that a handler leaves to the caller are a last parameter,
`remainingAccounts: List<AccountMeta> = emptyList()`, checked against the
handler's bound. An account the group
[fixes the address of](#a-fixed-address-inside-an-account-group) is not in
the data class. The builder adds it with `PublicKey("..")`.

## Python Generation

Python generation emits a single stdlib-only module:

- dataclasses for account layouts and events
- `decode` classmethods that verify layout identity first
- segment-aware field readers for partial account inspection
- `build_<instruction>` helpers that return raw instruction-data bytes
- `decode_<instruction>_return` for each instruction that
  [returns a value](#what-a-handler-returns)

The generated module intentionally does not pick a Solana transport library.
Callers can pass the emitted bytes to `solders`, `solana-py`, or their own RPC
stack.

The order of an instruction's accounts is the `ACCOUNT_ORDER` table on its
builder. A builder whose instruction takes account groups also has
`ACCOUNT_GROUPS`, and one with remaining accounts has
`REMAINING_ACCOUNTS_MAX`. An account
[at a fixed address](#accounts-at-a-fixed-address) has an `"address"` in its
row, in base58, and [the program's own account](#the-programs-own-account)
has `"program": True`. A
[choice that decides who signs](#a-choice-that-decides-who-signs) has
`"variants"`, each variant's name with whether it signs. An account the
program derives has `"seeds"`. A module with any of the six has
`account_metas(builder, accounts, remaining_accounts=(), program_id=None, args=None)`.
It returns
`(address, signer, writable)` for every account of a call in the order the
program takes them, and raises `ValueError` for a count the program would
refuse:

```python
metas = account_metas(
    build_pay,
    {"publisher": publisher, "press": press, "titles": [{"book": book, "author": author}]},
)
```

Leave an account with an `"address"` out of `accounts` and its row's address
goes in. It goes in as the base58 text, because the module picks no key
type: hand it to your library's parser, `Pubkey.from_string` in `solders`.
Pass the account and yours is used. The same holds for an account a group
[fixes the address of](#a-fixed-address-inside-an-account-group): its row of
`ACCOUNT_GROUPS` has the `"address"`, and each group's mapping leaves the
account out.

Give `program_id` and a row marked `"program"` gets it when the account is
left out. Without `program_id` that account is asked for like any other, so
a call written before the parameter existed builds what it built.

A row marked `"optional"` is an account the call may leave out. Leave the
name out of the mapping, or map it to `None`, and `program_id` goes in its
place, read-only and unsigned. Leaving one out without a `program_id`
raises `ValueError`. An optional account the module places, at an
`"address"` or from `"seeds"`, is passed by mapping it to `True`.

Pass an account whose row has `"variants"` as `(variant, address)`:
`{"approval": ("Warden", warden)}`. The variant decides its signer flag. A
bare address, or a name the row does not have, raises `ValueError`.

A row with `"seeds"` is an account at an address the program derives.
The seeds are the ones the Rust and Kotlin builders derive from: literal
bytes, accounts of the instruction and integer arguments. A row with
`"under"` beside them is an account
[under another program](#an-address-under-another-program), which may
also have an `("address", "..")` seed.

```python
build_draw.ACCOUNT_ORDER = (
    ("keeper", {"writable": False, "signer": True, "layout": ""}),
    ("drum", {"writable": True, "signer": False, "layout": "Drum"}),
    ..
    ("foil", {.., "optional": True, "seeds": (("bytes", b"foil"), ("account", "drum"), ("arg", "ticket", 4, "little", False),)}),
    ("tally", {.., "seeds": (("bytes", b"tally"), ("account", "steward"),)}),
)
```

Leave such an account out of `accounts` and `account_metas` derives it.
That takes `program_id`, and `args` when a seed is an argument. `args`
maps each argument to its value by the name the builder takes it by, so
one mapping serves both calls:

```python
args = {"ticket": 317}
data = build_draw(**args)
metas = account_metas(
    build_draw,
    {"keeper": keeper, "drum": drum, "foil": True},
    program_id=program_id,
    args=args,
)
```

The tally is left out, so it is derived. The counterfoil may also be left
out of the call, and a missing name already means that, so it is derived
when the mapping says `True`. An address you pass is used as it is. A
derived address comes back as 32 bytes. A seed that names an account left
out of the call is the program's own address, which is what the program
reads in that slot.

The module does the search with `hashlib` and integers and nothing else:
SHA-256 over the seeds, a bump, the program and a marker, from bump 255
down, until the hash is not a point of the ed25519 curve. Two functions
give it to a caller directly. `find_program_address(seeds, program_id)`
is the search for any seeds. `find_account(builder, name, accounts,
program_id, args)` is one account's address and bump without the rest of
the call, for a program that takes the bump as an argument. `program_id`
is 32 bytes or base58 text in both.

[`scripts/check-python-derivation.py`](../scripts/check-python-derivation.py)
holds a generated module to a table the Solana SDK wrote with
`Pubkey::find_program_address` and `Pubkey::is_on_curve`: 152 addresses
with none to fifteen seeds and bumps down to 246, and 500 byte strings
with whether each is a point of the curve, the ends of the field among
them. `cargo test -p hopper-runtime` holds the SDK and Hopper's Rust search
to the same table. The tombola's accounts came out the same as the Rust
client's for each of the eight ways its three optional accounts are passed
or left out.

```text
python scripts/check-python-derivation.py client.py
client.py: 152 addresses and 500 curve tests match the table; 2 derived accounts in 1 instruction
```

## Go Generation

Go generation emits a single stdlib-only package with:

- `Pubkey`, `AccountMeta`, and `Instruction` transport-neutral structs
- typed account structs and `Decode<Name>` helpers that verify headered
  `LAYOUT_ID`, fixed compact exact size plus discriminator, or compact-dynamic
  minimum prefix size plus discriminator
- typed `<Instruction>Args` / `<Instruction>Accounts` structs
- `Build<Instruction>Instruction` helpers with discriminator-prefixed data
- event structs and decoders keyed by event tag

In 0.6, a Go accounts struct has a slice of keys for each typed account group. For example, `SwapAndCountAccounts.Pair` takes two `SheetKeys`, followed on the wire by the optional `RemainingAccounts []AccountMeta` field. The builder checks each count and preserves the order and privileges of trailing accounts. For a grouped `OneOf` whose variants differ in signer status, set the companion field such as `SignoffAs` to the manifest variant name. Both the explicit and resolved builders use these rules.

When a named `OneOf` account has variants with different signer requirements, set its `<Field>As` string to the manifest variant name. For example, `ApproverAs: "Harbormaster"` requests a signature while `ApproverAs: "Board"` passes the same slot without one. An empty selector on a named account preserves the manifest row's default signer flag. The program ID used to omit an optional account stays read-only and unsigned.

A fixed-size return produces `Decode<Instruction>Return` and `<Instruction>ReturnLen`. Check the return's program ID before decoding. The decoder requires the exact wire length, reads supported scalars and addresses through their resolved types, and returns fixed byte arrays for opaque values and 128-bit integers.

For instructions with a derivable account, the Go builder
`BuildResolved<Instruction>Instruction`
uses the same typed arguments to derive required accounts and encode the
instruction. The shelf program derives the leaf from the authority, shelf
number and serial, then uses the leaf to derive the tray.

```go
ix, err := BuildResolvedShelveInstruction(programID, ShelveAccounts{Authority: authority}, args)
```

Use `Find<Instruction><Account>Address` for one address and its bump.
`Resolve<Instruction>Accounts` returns a copy with required derived and fixed
slots filled in. For an optional slot, pass its key or the executing program
ID to omit it. An omitted slot carries no signer or writable privilege.
`Build<Instruction>Instruction` accepts a fully specified account list.

The Go client can return all required PDA bumps while resolving the accounts. When an instruction takes a bump argument, use the returned field and pass the resolved accounts to the explicit builder. Each required address is derived once.

```go
accounts, bumps, err := ResolveInitializeAccountsWithBumps(programID, InitializeAccounts{Authority: authority}, InitializeArgs{})
if err != nil {
    return Instruction{}, err
}
return BuildInitializeInstruction(programID, accounts, InitializeArgs{Bump: bumps.Counter})
```

The generated package deliberately avoids choosing a Go Solana SDK. Callers can
adapt the emitted `Instruction` into their RPC or transaction-building library.

## C Generation

C generation emits a single header-style client with:

- fixed-width integer and `HopperPubkey` types
- `hopper_decode_<layout>` account decoders that verify headered `LAYOUT_ID`,
  fixed compact exact size plus discriminator, or compact-dynamic minimum
  prefix size plus discriminator
- `hopper_build_<instruction>_data` payload builders
- `hopper_<instruction>_account_metas` account metadata helpers
- `hopper_<instruction>_find_<account>` for each address the program
  derives, and `hopper_<instruction>_find_accounts` to fill them all in
- `hopper_decode_<instruction>_return` for each instruction that
  [returns a value](#what-a-handler-returns)
- event decoders and explicit `HopperClientError` return codes

The header is dependency-light (`stdint.h`, `stdbool.h`, `stddef.h`, `string.h`)
and leaves transaction transport to the embedding application.

An instruction with account groups gets a `Hopper<Group>Keys` struct for each
group. Its accounts struct holds an array for an exact count, and a pointer
with a `<field>_count` for a range. Its metas function takes a
`size_t *written`, returns `HOPPER_CLIENT_ACCOUNT_COUNT` for a count the
program would refuse and needs room for `HOPPER_<INSTRUCTION>_ACCOUNT_ROOM`
entries. `HOPPER_<INSTRUCTION>_REMAINING_MAX` is how many accounts the caller
may append after the ones it wrote. An account the group
[fixes the address of](#a-fixed-address-inside-an-account-group) is not a
member of `Hopper<Group>Keys`. The header has
`HOPPER_<GROUP>_KEYS_<ACCOUNT>_ADDRESS` beside the struct, and the metas
function writes it for each group.

An account [at a fixed address](#accounts-at-a-fixed-address) is not a member
of the accounts struct. The header has
`HOPPER_<INSTRUCTION>_<ACCOUNT>_ADDRESS`, a `static const HopperPubkey`, and
the metas function writes it. An instruction whose accounts are all fixed
keeps a struct with one member nobody reads, because C has no empty struct.
[The program's own account](#the-programs-own-account) is not a member
either. The metas function of an instruction that has one takes the program
id after the accounts,
`hopper_<instruction>_account_metas(accounts, program_id, out)`, and writes
it.

A [choice that decides who signs](#a-choice-that-decides-who-signs) is a
`typedef enum`, `Hopper<Instruction><Account>Variant`, with a constant for
each variant, numbered in the order the program tries them. The accounts
struct has a member `<account>_as` after the account's. An instruction where
such a choice is optional takes the program id too, to see an account that
was left out.

### Finding an address in C

The header finds the addresses the program derives. It has no Solana
library to call, so a header with an address to find carries the search:
SHA-256, the test for a point of the ed25519 curve and the walk down from
bump 255, in about 210 lines of C11 that need `<string.h>` and nothing
else. A header with nothing to find is the header it was, byte for byte.

A derived account stays a member of the accounts struct. C cannot leave a
member out of a call, and a caller may want another address there. Set the
accounts you have, let the header fill in the rest, then build:

```c
HopperShelveAccounts accounts;
HopperShelveArgs args = {.shelf = 7, .serial = 42};
HopperAccountMeta metas[HOPPER_SHELVE_ACCOUNT_COUNT];

memset(&accounts, 0, sizeof accounts);
accounts.authority = authority;
if (hopper_shelve_find_accounts(&accounts, &args, &program_id) != HOPPER_CLIENT_OK) {
    return 1;
}
hopper_shelve_account_metas(&accounts, metas);
```

`hopper_shelve_find_accounts` writes `accounts.leaf` and then
`accounts.tray`, which is seeded by the leaf. It finds each address after
the ones it is found from, whatever order the context declares them in.
An address written after the call is sent as it is.

Each address has a function of its own, for a caller who wants one address
or its bump:

```c
/* PDA leaf: literal "leaf", account authority, arg shelf as u16 little-endian, arg serial as u64 big-endian */
static inline HopperClientError hopper_shelve_find_leaf(
    const HopperShelveAccounts *accounts,
    const HopperShelveArgs *args,
    const HopperPubkey *program_id,
    HopperPubkey *out,
    uint8_t *bump);
```

`bump` may be `NULL`. `args` is there when the instruction has arguments.
The comment above each function is the plan in words: which account, which
argument, what integer and which end comes first. An address the manifest
has a [recipe](#an-address-under-another-program) for is found under the
program the recipe names, so a wallet's token account comes out the same
whoever calls.

An account that [may be left out](#an-account-a-call-may-leave-out) is a
pointer the caller owns. It has a find function and no line in
`find_accounts`: find the address into a `HopperPubkey` of your own and
point the member at it, or leave the member `NULL`. Left out, it is the
program's address as a seed, which is what the program reads in that slot.

```c
HopperPubkey stub;
hopper_claim_find_stub(&accounts, &program_id, &stub, NULL);
accounts.stub = &stub;          /* or NULL to leave it out */
hopper_claim_find_accounts(&accounts, &program_id);   /* the page */
```

A find function returns `HOPPER_CLIENT_NO_ADDRESS` when no bump gives an
address. No seeds are known to do that. `hopper_find_program_address` is
the search for any seeds, at most fifteen of at most 32 bytes each.

The C client tests each candidate with binary Jacobi on eight 32-bit
limbs. The inputs are public PDA seeds and program IDs. This is a
variable-time point test, not a primitive for private keys. It changes no
instruction bytes and saves no on-chain compute.

To time a header, build [the host benchmark](../scripts/bench-client-pda.c)
against it. It searches 8,192 vault addresses and checks the addresses and
bumps against a Solana SDK checksum before printing CPU time per search.

```sh
cc -O2 -std=c11 -I. '-DHOPPER_CLIENT="client.h"' scripts/bench-client-pda.c -o bench-client-pda
./bench-client-pda
```

[`scripts/check-c-derivation.c`](../scripts/check-c-derivation.c) holds a
generated header to the table the Solana SDK wrote, the one the Python
check reads: 152 addresses and 500 curve tests. It also runs the header's
SHA-256 over every message length from 0 to 200.

```text
cc -std=c11 -I . -DHOPPER_CLIENT='"client.h"' -o check scripts/check-c-derivation.c
./check crates/hopper-runtime/tests/fixtures/program_address_vectors.txt
152 addresses and 500 curve tests held to the table, 0 differ
```

The header compiles with `-std=c11 -Wall -Wextra -Wshadow -Wconversion
-Werror -pedantic` and reads as C++17. Four programs were run through
theirs. The cider press wrote the twelve accounts the Rust client wrote,
two token accounts and an address under a program passed as an account
among them. The coast wrote its five with the log declared above the flare
that seeds it. The tombola matched the Python client for the eight ways a
draw's three optional accounts are passed or left out, and the Rust client
for a claim with the stub and without. A shelf with an integer seed of
every width, signed and unsigned, either end first, an empty seed and an
address of fifteen seeds matched both the Python client and seeds written
out by hand.

## Rust Client Generation

`hopper compile --emit rust-client` emits an off-chain Rust client using
Solana SDK types. It is separate from `hopper compile --emit rust`, which emits
the lowered Hopper runtime preview for auditing macro expansion, accessors, and
offset paths.

An instruction that [returns a value](#what-a-handler-returns) gets
`decode_<instruction>_return` and `<INSTRUCTION>_RETURN_LEN`.

An instruction with account groups gets a `<Group>Keys` struct for each group
and a field for it in `<Instruction>Accounts`: `[TitleKeys; 3]` for an exact
count, `Vec<TitleKeys>` for a range. Remaining accounts that a handler leaves
to the caller are a last parameter, `remaining_accounts: &[AccountMeta]`. A
builder that can be handed a wrong count returns
`Result<Instruction, ClientError>` and refuses it with
`ClientError::AccountCount`, which names the instruction, what was counted,
the bounds and the count it got. A count that is in the type, an array and
nothing after it, leaves the builder returning the `Instruction` itself. An
account the group
[fixes the address of](#a-fixed-address-inside-an-account-group) is not a
field of `<Group>Keys`. The builder binds it once and writes it for each
group.

An account [at a fixed address](#accounts-at-a-fixed-address) is not a field
of `<Instruction>Accounts`. The builder writes it with
`Pubkey::new_from_array`, so nothing is decoded from base58 at run time, and
a derived account that it seeds is derived from it. An account
[under another program](#an-address-under-another-program) is derived from
its address recipe, with the plan in a comment above the call.
[The program's own account](#the-programs-own-account) is `*program_id`.

A [choice that decides who signs](#a-choice-that-decides-who-signs) is an
enum, `<Instruction><Account>Variant`, and a field `<account>_as` after the
account's. Each variant's doc line says whether it signs.

## Building from the manifest in Rust

A Rust caller that links the program does not need a generated file.
`hopper_sdk::builder::InstructionBuilder` reads the manifest at run time and
asks for what a generated client asks for:

```rust
use hopper_sdk::builder::InstructionBuilder;

let pay = InstructionBuilder::new(payroll::program_manifest(), PROGRAM_ID, "pay_crew")?
    .arg(&rate.to_le_bytes())
    .named("paymaster", paymaster)
    .named("payroll", payroll_account)
    .group("crew", &[first_sheet, first_wallet])
    .group("crew", &[second_sheet, second_wallet])
    .build()?;
```

`program_manifest!` writes `program_manifest()` next to `PROGRAM_MANIFEST`. It
is the static with what only a build off chain can read written into its rows:
each [fixed address](#accounts-at-a-fixed-address), and the bytes of each seed
that is a constant by name. Both are read the first time it is called and
kept. It is not in the on-chain build. The builder works from the plain static
too, and then asks for the accounts the static cannot place.

What the caller passes:

- Nothing for an account at a fixed address. The builder writes it.
- Nothing for [the program's own account](#the-programs-own-account). The
  builder writes the program id it was given.
- Nothing for an account whose seeds are bytes, constants of the program,
  other accounts of the instruction or integer arguments. The builder derives
  it at the canonical bump, a fixed or derived account included among the
  seeds.
- Nothing for an account
  [under another program](#an-address-under-another-program), when the
  manifest it was handed has the address recipe. `program_manifest()` has
  the program's own, and so does a manifest the command line read. The
  static `PROGRAM_MANIFEST` has none, so from there the account is asked
  for.
- `account(key)` for the next account that is left, in the manifest's order.
  `named("payroll", key)` gives one by name, in any order, and
  `asked_accounts()` lists what is left to give.
- `named` on a derived account, when the program stores a bump of its own and
  the canonical address is not the one it wants.
- `absent("tug")` for an optional account the call leaves out.
- `group("crew", &[sheet, wallet])` once for each group, and `remaining(meta)`
  for each account after the groups. A group is the accounts it is asked
  for, in order, without the ones the group
  [fixes the address of](#a-fixed-address-inside-an-account-group). Every
  account of the group works as well.
- `passed_as("approval", "Warden")` for an account that is
  [a choice](#a-choice-that-decides-who-signs). It signs when the variant
  named does. An account the instruction does not have, or a variant the
  choice does not have, is `BuildError::UnknownVariant`.
- `signer(key)` for an address that signs in this call and not in every call.
  That is how a group's choice is marked. A group is given as addresses, and
  the one that signs is named by its address.

`build()` refuses what the program would refuse, before anything is sent: a
count of groups outside the bounds, part of a group, more remaining accounts
than the handler takes, another address where the program takes one. Each is a
`BuildError` that names the account or the call. An account the instruction
declares it cannot touch goes read-only, as in the generated clients.

An account seeded by a constant is derived like any other. The compiled row
holds the name and not the value: with `seeds = [LANTERN, keeper]` the static
says `LANTERN`, and a builder working from it asks for the account.
`program_manifest()` reads the constant and writes its bytes into the row,
`b"lantern"` when they are plain text and `0xff007f` when they are not. A
literal with an escape in it, `b"a\x01"`, is written the same way. The
manifest export keeps the name in the row and puts the bytes in the address
recipe beside it, so a client generated from the export derives the account
too.

Two limits. A constant of more than 32 bytes is no seed, and its account stays
the caller's. And the release binding commits to the names, the text the
program was compiled with. Check a deployed program against `PROGRAM_MANIFEST`
or the exported manifest, not against `program_manifest()`. For a program with
a constant seed the two hash differently.

The rule is in `hopper_schema::placement`, where a tool of your own can read
it: `ProgramManifest::account_placement(instruction, index)` says whether an
account is asked for, fixed, derived or the program itself, and
`ProgramManifest::derive_account` finds a derived one, from its row or from
the address recipe that
[places it under another program](#an-address-under-another-program).
`InstructionDescriptor::account_placement(index)` answers from the row alone.
It cannot name the program's own account, which only the context says, and
it says `Asked` for an account only a recipe finds.

## Codama IDL

`hopper compile --emit codama` writes a Codama IDL: a `rootNode` at Codama
spec 1.9.2, the document the Codama library reads and its renderers
generate clients from.

```bash
hopper compile --emit codama hopper.manifest.json --address <program-id> --out idl.json
```

A Codama program names its address and a manifest holds none, so
`--address` is required beside a manifest. A manifest fetched with
`--program-id` has it already. `hopper schema export --codama <manifest>
--program-id <pubkey>` prints the same document.

Codama takes it as it is:

```js
import { readFileSync } from "node:fs";
import { createFromJson } from "codama";
import { renderVisitor } from "@codama/renderers-js";

const codama = createFromJson(readFileSync("idl.json", "utf8"));
await codama.accept(renderVisitor("clients/js/src/generated"));
```

What a manifest holds and the node it becomes:

| In the manifest | In the IDL |
|---|---|
| A layout | An `accountNode` with its size. Its struct starts with the bytes every account of the layout starts with: the 16-byte header, or the one discriminator byte of a compact layout. The header's discriminator, version and layout id are the account's discriminators, so two layouts that share a byte are still told apart. |
| An instruction | An `instructionNode`. Its tag is the first argument, with the bytes as its default. |
| A bounded string or vector | A `u16` count, then the text or the elements. |
| An optional value | One byte, then the value's bytes whether or not it is there. |
| A trailing `&[u8]` | The bytes that are left. |
| An account at one address | A `publicKeyValueNode` default. |
| The program's own account | A `programIdValueNode` default. |
| A seeded account | A `pdaNode` in the program's `pdas`, and a `pdaValueNode` default that says which account or argument each seed is. An integer argument keeps its width and its byte order. |
| An address found under another program, an associated token account for one | A `pdaNode` with that program's address as its `programId`, and the same default. A seed that is an address, the token program for one, is a constant of the node. A program passed as an account is named in the default. |
| A `OneOf` account that signs as one variant and not as another | `isSigner: "either"`. |
| An account group, and free remaining accounts | One `instructionRemainingAccountsNode` each. |
| An event, an error | An `eventNode`, an `errorNode`. |

Names are in Codama's camel case. Four rules are worth knowing before you
render:

- An optional account has no default, and neither has an account seeded by
  one. A Codama client fills a default in whenever the account is not
  passed, so a default would make the account impossible to leave out. The
  seeds are still in `pdas`, and the rendered client has a `find<Name>Pda`
  function for them. An optional account at a fixed address says the
  address in its docs.
- Two recipes that seed each other are no default either. Neither address
  is first, and Codama refuses to render a program whose defaults go
  round. Both are in `pdas`, so `findTicketPda({ stub })` finds one from
  the other, and the caller passes both, as in every other client. An
  account the manifest has two recipes for gets neither.
- An account with the name of an instruction is `<name>Account`. Codama's
  JavaScript renderer exports one discriminator name for both.
- A group is one flat list with one writable flag and one signer flag. The
  writable flag is set when any account of the group is writable. The
  node's docs say what is true of each account, which addresses are fixed
  and how many groups the program takes. The rendered JavaScript client
  takes an account meta with its own role, so a caller who wants the
  read-only accounts read-only passes them that way.

What is not in it, because Codama has no node for it: the value an
instruction returns, write ranges, compute estimates, policies and the
variant a `OneOf` account is passed as. They are in `--emit idl` and in
the manifest.

An address under another program is not in an account's row. It is in the
manifest document's `addressRecipes`, which `hopper compile --emit manifest`
writes and the command line reads. In Rust they are
`ProgramManifest::address_recipes`, a list of
`hopper_schema::placement::AddressRecipe`. A manifest with no recipes asks
the caller for those accounts.

What is left to the caller:

- The bound of a bounded string or vector. The IDL has the `u16` count and
  not the most it may hold, and the program refuses a longer one.
- A version that is not three numbers. Codama's is `1.2.3`, so `1` or
  `0.6.0-rc.1` is refused with the reason. So is a layout with two fields
  that share a byte, which a Codama struct cannot say.

Codama's JavaScript renderer keeps a few names for itself. A layout called
`Address`, `Instruction`, `Promise` or `Bytes` renders a client that does
not compile, and so does a layout `VaultEvent` beside an event `Vault`. The
IDL is valid either way. Rename the account with Codama's own visitor
before you render:

```js
import { updateAccountsVisitor } from "codama";

codama.update(updateAccountsVisitor({ address: { name: "addressBook" } }));
```

How it is checked. `tests/codama_idl.rs` writes instruction bytes and finds
addresses from the IDL's JSON alone, and holds them against the program's
own builders. Then 75 manifests went through Codama 1.11.0,
`@codama/renderers-js` 2.9.1 and `tsc --strict`: the examples, the fixture
programs and 45 programs with crowded names. The library read all but
one, which has the version `1` and is refused before Codama sees it,
and had nothing to report but that the program has no origin. Five have
one of the names above and compile once renamed. For the other 69 the
rendered client was run beside Hopper's Kit client. It wrote the same
program, data, addresses and roles in all 522 instruction cases, with
every optional value and account passed and again with none. It derived
the same 47 addresses, six of them under another program and five of
those associated token accounts. The 97 it leaves to the caller came
out of its `find<Name>Pda` functions the same. 97 accounts and
15 events decoded to the same values. The one difference is the
group flag:
48 group accounts were passed writable where Hopper passes them
read-only.

## Usage

```bash
# Generate from manifest JSON
hopper client gen --ts @my-program.manifest.json

# Generate Kotlin client bundle
hopper client gen --kt @my-program.manifest.json

# Generate Python client module
hopper client gen --py @my-program.manifest.json

# Generate Go client package
hopper client gen --go @my-program.manifest.json

# Generate C client header
hopper client gen --c @my-program.manifest.json

# Generate off-chain Rust client
hopper compile --emit rust-client @my-program.manifest.json

# Normalize a manifest, then generate from the resulting file
hopper schema export --manifest @my-program.manifest.json > normalized.manifest.json
hopper client gen --ts @normalized.manifest.json
```

## Architecture

```text
ProgramManifest
  ├─ hopper-schema::clientgen::TsClientGen
  │    ├─ types.ts
  │    ├─ accounts.ts
  │    ├─ instructions.ts
  │    ├─ events.ts
  │    └─ index.ts
  ├─ hopper-schema::clientgen::KtClientGen
  │    ├─ Types.kt
  │    ├─ Accounts.kt
  │    ├─ Instructions.kt
  │    └─ Events.kt
  ├─ hopper-schema::python_client::PyClientGen
  │    └─ <program>_client.py
  ├─ hopper-schema::go_client::GoClientGen
  │    └─ client.go
  ├─ hopper-schema::c_client::CClientGen
  │    └─ client.h
  └─ hopper-schema::rust_client::RsClientGen
       └─ client.rs
```

The generator operates on `ProgramManifest` directly. It does NOT
parse JSON. The CLI is responsible for loading the manifest; the
generator formats TypeScript, Kotlin, Python, Go, C, and Rust output bundles.
