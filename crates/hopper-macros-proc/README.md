# hopper-derive

Each appended field has a single `#[since(N)]` declaration. Repeating it
is a build error, even if the two numbers agree. Field names must be unique
and leave the held account's own methods accessible. See the
[account growth guide](../../docs/WRITING_HOPPER_PROGRAMS.md#adding-fields-to-a-headerless-account).

Macro expansion uses Hopper's SHA-256 and PDA search for layout IDs,
selectors and literal addresses. The same strict Base58 parser handles
program IDs in declarations and imported manifests. Tests compare the
derived keys and bumps with the Solana SDK.

Fixed revision bodies export their field rules for the host manifest.
When the managed import infers an 11-byte header, it keeps the existing
revision ID for the body stored inside another account. An explicit
`header11` keeps the fingerprint of that format.
Declare `revisions = [record = CURRENT]` once in `program_manifest!`
to generate the record address and a reader in each
[client](../../docs/WRITING_HOPPER_PROGRAMS.md#when-every-value-bit-is-in-use).

`#[program(layout_lock = "deploy/live.json")]` checks the layouts in a
saved program manifest against the accounts named by the handlers.
The path starts at the program crate's Cargo.toml. Cargo tracks changes
to the file. Each deployed layout needs its full ID, including both
rows of a seed pair. The two widths export the same field rules.
[Upgrade checks](../../docs/WRITING_HOPPER_PROGRAMS.md#checking-an-upgrade)

For a bind-time creation, `seeds = [b"bid", market, market.next_bid]`
reads a fixed-width field from an existing typed account. A `tag9` layout
can pair the last `u64` seed with an immutable `u64` argument using
`seed_pair = price` on both the layout and the `StateMut` init. Export
`Bid::LAYOUT_MANIFEST` and `BidWide::LAYOUT_MANIFEST` for clients. Each
describes the fixed seed offsets for its own width.
[Wire formats](../../docs/WRITING_HOPPER_PROGRAMS.md#pair-a-number-with-an-immutable-value)

For `#[account(tag9, discriminator = 1)]`, the derive packs the tag,
version and epoch into byte zero. Versions 0 to 7 and discriminators 1 to 7
fit. Discriminator 5 at version 3 would write the reserved seed marker.
The derive rejects that pair. With `#[account(tag9, seeds = [...])]`
it sets the exact marker `0x5d` and requires version one and epoch one.
The seed recipe contributes to the full eight-byte fingerprint.
[Tag limits and migration](../../docs/WRITING_HOPPER_PROGRAMS.md)

`#[account(tag0, ..)]` stores no header. With `bind = b"word"` and no
seeds the derive emits `BOUND_SEED`, the word and the fingerprint, and
every context field of the type has to derive from it. With
`seeds = [..]` the stored seeds close with one tag byte, and `keep_bump`
keeps the bump before it. `salt = N` moves a tag that collides.
`#[program]` compares the layouts of its contexts at compile time and
refuses two that one account's bytes could satisfy.
For a fixed seed followed by one stored `Address`, the macro implements
`SignerSeed` so [`SignerTail`](../../docs/WRITING_HOPPER_PROGRAMS.md#upgrading-a-headerless-account)
can check the same field rules during a signed in-place upgrade.
The original account layout stays unchanged until explicit adoption.
[No header](../../docs/WRITING_HOPPER_PROGRAMS.md#leave-the-header-out)

Import `hopper::managed::{account, Accounts}` for new PDAs. The derive
uses the same bound first word for creation and for static client
recipes. A managed stored-key layout also generates `verify_origin`.
[Selection and address changes](../../docs/WRITING_HOPPER_PROGRAMS.md#managed-layouts-for-new-pdas)

In multi-instruction tiny programs, a typed instruction without arguments
or remaining accounts can reuse the owner address during PDA verification.
The entrypoint uses a local pair only when the account floor and limit
are both two. [Comparison](../../audit/counter-layout-2026-12-15/README.md)

The accounts derive uses a local rent calculation for a signed
`InitAccount` when the context reads rent once and has no nested contexts.
Multiple reads still use the cache. Quoted rent and keypair creation keep
their existing checks. [Measured changes](../../audit/counter-size-2026-12-15/README.md)


[![Crates.io](https://img.shields.io/crates/v/hopper-derive.svg)](https://crates.io/crates/hopper-derive)
[![Docs.rs](https://img.shields.io/docsrs/hopper-derive)](https://docs.rs/hopper-derive)

Optional proc-macro DX layer, published as `hopper-derive`, for
[Hopper](https://hopperzero.dev). Its source lives in the
`crates/hopper-macros-proc` workspace directory. It generates parsing,
validation, and dispatch code for the `#[hopper::state]`,
`#[derive(Accounts)]`, and `#[hopper::program]` authoring path.

The proc-macro layer is optional. Programs can also use Hopper's declarative
macros and runtime APIs directly. Generated code lowers to Hopper's typed
layout, validation, and dispatch surfaces.

A new fixed account at schema epoch one can use `#[account(fixed_header)]`.
The version occupies six bits and the epoch occupies two. The body begins
at byte 10. Versions 64 through 255 use `header11` so the version fits.
Use `#[account(header11)]` or `#[account(header12)]` to pin the body offset.
All three retain the full eight-byte fingerprint and support stored seeds
and a stored bump.
The layout must have fields and cannot have a dynamic tail.
An indexed layout may use `fixed_header` through version 63 without
declared stored seeds. `INDEX_ADDRESS_ID` is the stable seed for
`indexed_page`. `LAYOUT_ID` identifies the wire format. Both the
creation context and `index_address` use the same seed.
The default header stays 16 bytes. Changing the attribute changes the
fingerprint and requires a migration for existing accounts.

## Recent additions

In 0.6, `declare_program!` generates named writers for supported
fixed-layout Anchor accounts and events. A port can write the original account
layout and emit a log that its existing Anchor subscriber understands.
[Fixed-layout writes and a working port](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/bench/anchor-idl/README.md#write-an-imported-account-by-name)

Hopper 0.6 supports `declare_program!(issuer, "interfaces/issuer.json", facts { RULE });`. It generates a verifier, named roles and borrowed wire bodies from the vendored interface. [Using an imported contract](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/INSTRUCTION_INTROSPECTION.md#import-a-verified-result-from-another-program)

In 0.6, indexed state layouts generate `visit_indexed_page` and `visit_indexed_page_mut`. Each checks the canonical account and opens one borrow. The handler receives the original logical ID and selected cell for each row in sequence. [Example handler](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-record-quote/README.md#process-orders-by-page)

The plural methods `visit_indexed_pages` and `visit_indexed_pages_mut` accept a bounded first-use page table and retain the checked borrow of each account across interleaved rows. [Interleaved handler and matched measurements](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-record-quote/README.md#visit-accounts-in-first-use-order)

In 0.6, `#[account_key_arg(shop, tag = 4)]` on a typed instruction accepts the same Rust `Address` from instruction data or a transaction account key. One address per handler can opt in. Reserve a distinct one-byte tag and room for one trailing account in the program's account limit. Both forms run the same handler and context checks. [Quote and signer examples](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-record-quote/README.md#pack-addresses-across-a-transaction)

Hopper 0.6 exports address derivations from supported `associated_token` and `seeds` constraints. A generated TypeScript helper uses the same account roles, program and seed byte order that the Rust binder checks. [SPL and generic PDA examples](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-balance-checkpoint/README.md)

In 0.6, `#[outcome(credit(vault.balance) = expected_credit)]` checks an instruction argument against the change in a typed field. The macro keeps the original handler's errors and supports checking multiple fields together. [Syntax and execution scope](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-smoke/README.md#caller-specified-field-outcomes)

The manifest printer also describes recognized CPI expressions in ordinary `#[program]` handlers. Escrow's refund keeps its branch condition and signer seed expressions in the client description. Calls through imported helpers appear as unresolved. [Source analysis and limits](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/ARCHITECTURE.md#values-known-at-signing-and-values-learned-during-execution)

In 0.6, `#[hopper::state(indexed(field = stock, lanes = 4))]` makes a fixed array addressable by logical ID. Use `indexed_page(merchant, id)` to initialize a page. An empty typed handler with `#[transition(credit(page.stock[merchant, id]) = quantity)]` compiles to an in-place checked credit on the canonical page. The context supplies the application's signer and account requirements. Use `update_indexed` for a handwritten mutation. [Inventory example](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-indexed-inventory/README.md)

Use `#[records_mut(Book.balances, source = issuer[from_id], recipient = issuer[to_id])]` on a typed handler to borrow both cells. The compiler checks the pages and distinct slots before the Rust body runs. [Multi-record guide](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-record-ledger/README.md)

Use `#[records(Orders.totals, previous = buyer[prior_id], mut total = buyer[order_id])]` to mix a shared reference with an exclusive one. A second group can read a compatible indexed layout from another program. Place `@` and its base58 program address in quotes after the field name to pin the producer. [Read two catalogs and update an order](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-record-quote/README.md#read-records-published-by-other-programs)

If a namespace only names a set of records, pass its address as a handler argument. In `unit = arg(shop)[item]`, `shop: Address` travels in instruction data. The generated accessor still checks the catalog page against the publisher, shop, and item. Keep a signer account wherever the application needs authorization. [Use an address as a namespace](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-record-quote/README.md#pass-a-catalog-address-as-data)

Hopper 0.6 generates in-place editors for bounded account tails. For example, `TailNote::push_unique_reviewer` checks a borrowed address list and appends only when the reviewer is new. [Tail lab source and measurements](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/examples/hopper-tail-lab)

State macros also generate `<State>Fields`, `from_fields`, and `set_fields`
from the fixed-field declaration, using the same native inputs as positional
constructors. Explicit `init` contexts expose `init_<account>_with(values, ...args)`
to combine creation, checked mutable loading, and value application. Existing
constructors and lifecycle helpers remain available. Named inputs do not change
wire layouts or initialize dynamic tails. See the
[named initialization guide](https://hopperzero.dev/docs/named-initialization).

In 0.3.2, `#[account(cells(slot; spent, revisions))]` generates
`book_spent_cell_mut()` and `book_spent_cell_ref()` on the bound context for an
account named `book`. The accessor captures the instruction selector, infers
the array element type, and refuses an out-of-range index. Existing byte
policy and borrow checks still apply. Explicit
`#[accounts(strict_writes, lamports())]` now works through `derive(Accounts)`
as well as the direct context attribute. See the repository's on-chain quota
example and byte-policy guide.

## What's emitted

| Macro | Purpose |
|---|---|
| `#[hopper::state]` | Zero-copy account layout with header + fingerprint + load/load_mut helpers |
| `#[hopper::account]` | Framework account layout; auto-upgrades bounded dynamic `String<'a, N>` / `Vec<'a, T, N>` fields into compact tails |
| `#[derive(Accounts)]` | Account-context binding with Hopper's documented constraints and wrappers |
| `#[hopper::context]` (aliases `#[context]`, `#[accounts]`) | Attribute-form account-context binding for lower-level migrations and segment-level borrow vocabulary |
| `#[hopper::program]` (alias `#[program]`) | Entrypoint bridge and instruction dispatcher. In 0.6, `discriminators = "idl/original.json"` takes selectors from an Anchor IDL and `require_all_instructions` checks handler coverage. `parse_tail` reads a final argument before accounts bind. Use a custom parser or one generated from the IDL by `declare_program!(bridge, "idl/original.json", decode { inspect })`. Instructions can map wire and typed-context errors with `decode_error` and `bind_error`. Supports `#[receipt]`, `#[invariant]`, `#[pipeline]` and `#[access_control]`. |
| `#[hopper::migrate]` | Schema-epoch migration edges |
| `#[hopper::event]` | Event types with discriminator + segment lineage |
| `#[hopper::error_code]` | Error enums with `code()` / `invariant_idx()` + `CODE_TABLE` / `INVARIANT_TABLE`, `From<E> for ProgramError` |
| `#[hopper::constant]` | Anchor-compatible constants surfaced for IDL generation |
| `#[hopper::args]` | Borrowing zero-copy instruction-arg parser with optional CU hint |
| `#[hopper::pod]` (alias `#[pod]`) | Pod marker derive with align-1 / no-padding compile-time assertions |
| `#[hopper::crank]` | Keeper-bot autonomous-marker descriptor |
| `#[hopper::dynamic_account]` | Explicit systems-mode bounded `#[tail(...)]` fields lowered into fixed body + compact dynamic tail |
| `#[hopper::dynamic]` | Dynamic-tail field metadata for ring-buffer bookkeeping |
| `hopper::declare_program!` | Manifest-driven CPI surface with compile-time `FINGERPRINT`, borrowed Hopper instruction parts, and resolver/effect specs |
| `hopper::canonical_pda!` | Canonical address and bump from an explicit program-ID string and literal byte-string seeds, computed on the build host |
| `#[derive(HopperInitSpace)]` | `INIT_SPACE` derive for hand-authored Pod structs |

## Borrowed argument validation (0.6)

Full-account programs can set `#[program(split_account_scan = true)]` to
keep the loader fallback's account array in a separate stack frame. This lets
the account-table path inline the program bridge. The weighbridge fixture
measures the CU and program-size tradeoff. [Weighbridge measurements](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/bench/anchor-idl/README.md#replaying-an-existing-anchor-client)

Accept a declared layout directly as `&MyArgs` in a `#[hopper::program]`
handler. The generated decoder borrows its fixed bytes, validates nested values,
and then binds the accounts. Mix borrowed layouts with scalar parameters and
an explicit final `&[u8]` tail; unconsumed bytes are rejected. Typed-handler
manifests retain the fixed wire size, including through a layout type alias.
The layout needs no `Clone` or `Copy` implementation. Avoid a separate manual
`DecodeInstructionArg` implementation for the same reference type because the
macro now supplies it.

`#[hopper::args]` checked parsers validate fields through their Rust types,
including aliases, arrays, nested layouts, and present `OptionByte` payloads.
Use `parse_exact_checked(data)` for a complete fixed payload, or
`parse_with_tail_checked(data)` with `#[hopper::args(tail)]` to borrow a checked
prefix and its byte suffix. `parse_checked` keeps accepting a fixed prefix;
`parse` remains a raw overlay. Validation uses `Pod::validate_value` without
allocating or copying the argument struct. The `pod` and `state` macros compose
that hook across their fields. See the
[argument guide](https://hopperzero.dev/docs/borrowed-arguments) for custom types,
payload boundaries, and the distinction from application rules.

## `#[hopper::state]` Copy contract

State structs are wire overlays and must be `Clone + Copy`. Write the derive
explicitly next to the layout:

```rust
#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 1, version = 1)]
pub struct Vault {
    pub balance: hopper::prelude::WireU64,
}
```

The macro verifies this contract instead of injecting its own derive, so the
README pattern above works without duplicate trait implementations.

## `#[hopper::account]` Dynamic Fields

The framework account macro accepts bounded dynamic fields and lowers
them into Hopper's fixed-body + compact-tail layout:

```rust
#[hopper::account(discriminator = 7, version = 1)]
pub struct Multisig<'a> {
    pub threshold: hopper::prelude::WireU64,
    pub label: String<'a, 32>,
    pub signers: Vec<'a, Address, 10>,
    pub weights: Vec<'a, u16, 10>,
}
```

The lifetime is authoring syntax for the macro. The emitted account type is a
concrete fixed-body layout with generated tail helpers.

## `#[hopper::dynamic_account]`

`dynamic_account` is the explicit systems-mode spelling. It accepts normal
fixed fields plus bounded tail fields:

```rust
#[hopper::dynamic_account(disc = 7, version = 1)]
pub struct Multisig {
    pub threshold: hopper::prelude::WireU64,

    #[tail(string<32>)]
    pub label: String,

    #[tail(vec<Address, 10>)]
    pub signers: Vec<Address>,

    #[tail(vec<u16, 10>)]
    pub weights: Vec<u16>,
}
```

It emits a fixed-body `Multisig`, generated `MultisigTail`, view/editor helpers,
`ALLOC_SPACE`, and compact-tail helpers. `Address` / `Pubkey` vectors use
borrowed-slice views; other `T: TailElement` vectors return `HopperVec<T, N>`.
The initial supported tail policy is `compact`; use explicit
`hopper_dynamic_fields!` with `#[hopper::state(dynamic_tail = T)]` when you want
to name a custom `TailCodec` payload directly.

For deliberate remaining-bytes semantics, use an explicit final raw tail:

```rust
#[hopper::account(discriminator = 21, version = 1)]
pub struct Note<'a> {
    pub authority: Address,
    pub label: String<'a, 32>,
    pub body: TailStr<'a>,
}
```

`TailStr<'a>` and `TailBytes<'a>` must be final fields. They consume the
remaining Hopper dynamic-tail payload without an inner field prefix and enter
the layout fingerprint as `tail_str` or `tail_bytes`.

## Canonical PDAs

```rust
const CONFIG: (hopper::prelude::Address, u8) = hopper::canonical_pda!(
    "F4Um7PWsnZfN7y8WFzu1aPYJwqGduJTa4zuCGY9EUqMy",
    [b"config", b"v1"]
);
```

The macro searches bumps from 255 down and checks the curve at build time.
It emits address bytes and a bump, with no on-chain derivation. Inputs are
explicit literals: at most 15 base seeds, each at most 32 bytes. Changing
the program ID requires rebuilding the constant. Account ownership, layout,
signer and writable requirements remain separate account constraints.

For dynamic seeds, bare `bump` and `seeds_fn` require the canonical address,
including for typed accounts. Direct required fields retain their validated bumps during binding: bare
`bump`, supplied and stored bumps, and `seeds_fn` helpers. Optional fields
and nested-context gathering still derive separately.
`bump = stored` and explicitly supplied bumps verify the selected address;
they do not prove that the bump is canonical. Establish canonicality during
initialization when the application requires a unique address per seed set.

## Enable the proc macros

```toml
[dependencies]
hopper = { package = "hopper-lang", version = "0.6.0", features = ["proc-macros"] }
```

Docs: <https://docs.rs/crate/hopper-derive>

Support: `solanadevdao.sol` / `F42ZovBoRJZU4av5MiESVwJWnEx8ZQVFkc1RM29zMxNT`.

License: Apache-2.0.

New in 0.3.1: direct required bindings also retain stored,
supplied, and seed-helper bumps, avoiding a second expression evaluation or
search. Extension constraints establish Token-2022 ownership before inspecting
TLV bytes. Optional/composite bump gathering remains a separate path. The
`#[bump]` marker names a stored byte; initialization must write the validated
bump explicitly and later handlers must preserve the intended invariant.

## Pin an indexed placement

In 0.6, `#[state(disc = 98, indexed(field = balances, placement = "settlements.placement.json"))]` reads a topology plan relative to the crate root. The macro checks the schema, layout name, field, slot count and placement. It accepts a v1 slot-bit mask or a v2 packed table choosing between adjacent pages. Cargo tracks the file as a build input. A changed mapping produces a different typed layout ID. Existing contiguous lane declarations keep their address contract. [Worked ledger example](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-record-ledger/README.md#fit-a-ledger-layout-to-its-transactions)

## Bounded borrowed handler arguments (0.6)

`#[program]` handlers accept `BoundedSlice<'_, T, N>` alongside fixed and
scalar arguments. Decoder metadata preserves element width and capacity
through type aliases. Validation finishes before typed account binding and
handler entry. See [borrowed batches](https://hopperzero.dev/docs/borrowed-slices).
