# Moving to Hopper 0.6

0.6.0 follows 0.5.0. Upgrade the framework, runtime, schema and proc macros
together.

## Instruction contracts

`#[hopper::args]` declares checked borrowed fixed layouts. `BoundedSlice<'_, T, N>`
borrows a bounded sequence of alignment-1 `Pod` elements directly from instruction
data. Both check nested representations before admitting a handler. Account
authorization and application rules remain the program's responsibility.

Type aliases now preserve scalar widths, fixed-array widths, bounded capacities
and string encodings in generated manifests. An alias of an integer, a
boolean, an address, an `Option` of one or a vector of them is that type in
every client. An alias of anything else is exact-width bytes.

Owned instruction vectors require fixed-width element codecs. Custom `TailCodec`
implementations must set `FIXED_ENCODED_LEN = Some(width)` only when every value
encodes to that exact width, equal to `MAX_ENCODED_LEN`. Variable-length account
tails retain their existing codecs. Nested variable-stride instruction vectors
are rejected because the current manifest cannot describe them faithfully.

## Regenerate clients

| Client | Bounded instruction arguments in 0.6 |
| --- | --- |
| Rust | Checked encoding and decoding; builders return `Result`; a vector of bytes is `Vec<u8>`, an element the handler spells is its type (`Vec<u64>`, `Vec<Pubkey>`), any other element is `Vec<[u8; WIDTH]>` |
| TypeScript | Checked capacities and element byte widths; named byte elements use `Uint8Array`; an element the handler spells is its type (`readonly bigint[]`, `readonly PublicKey[]`) |
| Python | Checked encoding; a vector of bytes is `bytes`, spelled numbers and booleans are `list[int]` and `list[bool]`, any other element is `list[bytes]`; string capacities count UTF-8 bytes |
| Kotlin | Checked encoding; a string is `String`, a vector of bytes `ByteArray`, an element the handler spells its type (`List<ULong>`, `List<PublicKey>`), any other element `List<ByteArray>`; a bound that is passed throws `IllegalArgumentException` |
| Go | Checked encoding; a string is `string` and must be UTF-8, a vector of bytes `[]byte`, an element the handler spells its type (`[]uint64`, `[]Pubkey`), any other element `[][WIDTH]byte`; errors wrap `ErrArgumentTooLong` and `ErrInvalidString` |
| C | Checked encoding; a string is `const char *` with `<name>_len` and must be UTF-8, a vector is a pointer with `<name>_count`, to the element's type when the handler spells it (`const uint64_t *`, `const HopperPubkey *`) and to bytes otherwise; the builder returns `HOPPER_CLIENT_ARGUMENT_TOO_LONG` or `HOPPER_CLIENT_INVALID_UTF8` |

Rust builders for fixed-only instructions keep their signatures. For dynamic
instructions, `*_DATA_LEN` is the maximum footprint, not the length of every
encoded payload. Handle encoding errors before signing or submitting a transaction.
Python builders also reject fixed byte arguments of the wrong length instead
of silently truncating or padding them.

Clients generated earlier in this cycle took every vector element wider than
a byte as its encoded bytes. An element the handler spells as an integer, a
boolean or an address is now that type, so a call that built
`Vec<[u8; 8]>`, `List<ByteArray>`, `[][8]byte` or a byte pointer for a
`HopperVec<u64, N>` passes the values instead. The bytes sent are the same.
Python takes either form. A vector whose element is a type of the program's
own did not change.

An argument behind a type alias is typed by what the alias is. With
`type Nonce = u16` and `nonce: Nonce` in the handler, every client took two
bytes. They take the integer now. The same holds for an alias of
`Option<u64>` and for an alias of a vector, whose elements are typed.
`UntypedAddress` was 32 bytes in every client, and `TypedAddress<T>` in every
client but Rust's. Both are an address now. A call that passed bytes passes
the value. The bytes sent are the same. Python still takes a vector's
elements as bytes of the right width.

The manifest says it with one new key on the argument's row,
`"resolved": "u16"` beside `"type": "Nonce"`. A row whose spelling already
says it has no key, so a manifest with no alias in it does not change. A
reader that does not know the key sees what it saw before.

`hopper_schema::ArgDescriptor` has a public field for it, `kind: ArgKind`.
Code that builds a descriptor by hand adds
`kind: hopper_schema::ArgKind::Undeclared`. Code that reads an argument's
type reads `value_type()` in place of `canonical_type` to see through an
alias. `DecodeInstructionArg` gains `KIND` and `TailCodec` gains
`ENCODED_SHAPE`. Both have defaults, so a decoder of your own compiles as it
is and its argument stays bytes until it sets them. The release binding
hashes the spelling, so no program's binding moves.

Fields and arguments declared with Hopper's wire types change type in four
clients. A `WireU64` field was raw bytes in Kotlin and Python and is now
`ULong` and `int`. An `Address` was a byte array in Kotlin, Go and C and is
now `PublicKey`, `Pubkey` and `HopperPubkey`. `WireU16` and `WireU32` were
byte arrays in Go and C and are now `uint16` and `uint32`, `uint16_t` and
`uint32_t`. Python decodes a 128-bit field to `int`; it returned 16 bytes
under an `int` annotation. An optional argument is typed in every client:
`Option<T>` in Rust, `T?` in Kotlin and a pointer that may be nil in Go and
C, where it was the raw tag and value bytes.

A handler's trailing `&[u8]` is `"encoding": "rest"` in the manifest. It was
`"encoding": "fixed"` with a size of 0, and no generated client could send
bytes in it. Each client takes bytes now: `Uint8Array`, `bytes`, `Vec<u8>`,
`ByteArray`, `[]byte`, and a pointer with `<name>_len` in C. `hopper compile`
reads an older manifest's zero-size `&[u8]` as `rest`. Code that matches on
`hopper_schema::ArgEncoding` needs an arm for `Rest`, and a reader of the
JSON needs the new value. The release binding and the mutation-contract
commitment of a program with such an argument change with that row. A
`&[u8]` that is not the handler's last argument is a compile error: the
slice takes every byte, so an argument after it never decoded.

A seed that is a constant of the program is derived by the generated
clients. An account with `seeds = [SEED, owner]` was one the caller passed.
After regenerating, the Kotlin and Rust builders derive it and their
`<Instruction>Accounts` no longer has that field. The TypeScript builder
exported from the SDK's index takes the account as optional, and the one in
`instructions.ts` still takes every account. The same holds for an account
whose seeds take an integer argument, under `seeds = [..]` with no `bump` or
under `bump = <expr>`: TypeScript and Kit derive it now, where they did only
under a bare `bump`. The address derived is the canonical one.

The Kotlin and Rust builders derive that account too. With
`seeds = [b"leaf", &shelf.to_le_bytes()]` and `shelf: u16` in the handler,
`<Instruction>Accounts` loses `leaf` after regenerating, and a call that
passed it drops the field. The integer can sit behind a type alias:
`type Shelf = u16` derives the same account. Go keeps the address field and supplies a generated finder for it.

Python's `account_metas` derives the same accounts when they are left out
of the mapping. It has a fifth parameter, `args=None`, for the arguments a
seed names, and needs `program_id` to derive. A call that passes the
address builds what it built. A call that left a derived account out
raised `KeyError` before and gets the address now. An optional account
with seeds is derived when the mapping says `True`. See
[Python Generation](CLIENT_GENERATION.md#python-generation).

An account under another program is derived as well, where the manifest has
an address recipe for it. A wallet's associated token account is the common
one. After regenerating, the Rust and Kotlin `<Instruction>Accounts` no
longer have that field, and a call that passed it drops it. Python's
`account_metas` derives it when it is left out and still takes one that is
passed. Go can fill it with `Resolve<Instruction>Accounts`. See
[An address under another program](CLIENT_GENERATION.md#an-address-under-another-program).

The C header keeps a derived account as a member of
`Hopper<Instruction>Accounts`, so a call that sets it builds what it
built. It no longer has to: `hopper_<instruction>_find_accounts` writes
every address the program derives into the struct, and
`hopper_<instruction>_find_<account>` finds one with its bump. The plan
in a comment no longer ends `(derive host-side)`, and it sits above the
function that finds the address. A header that finds an address has one
more error code, `HOPPER_CLIENT_NO_ADDRESS = 9`, and about 210 more
lines. See
[Finding an address in C](CLIENT_GENERATION.md#finding-an-address-in-c).

A seed that names something other than an account of the instruction, such
as `seeds = [b"stub", owner]` for an `owner: Address` argument, no longer
makes the account a derived one. The Rust, Kotlin and TypeScript builders
emitted `accounts.owner` for it and did not compile. They now take the
account from the caller.

An account the program takes at one address is written by the generated
clients. `pub system_program: Program<'info, System>` was an account the
caller passed. After regenerating, the web3.js, Kit, Kotlin and Rust
builders write it and `<Instruction>Accounts` no longer has that field, so a
call that passed it drops it. The C accounts struct loses the member and the
header has `HOPPER_<INSTRUCTION>_<ACCOUNT>_ADDRESS`. Python's
`account_metas` fills it in when it is left out, as base58 text, and still
takes one that is passed. The same holds for an account checked with
`address = ..` against a `hopper::address!` literal or a constant. An
optional program account is still passed, and the Go explicit builder accepts all wire slots. Its optional address resolver fills required fixed slots alongside derived accounts. [Which accounts are fixed](CLIENT_GENERATION.md#accounts-at-a-fixed-address).

An account of an account group at one address is written the same way.
After regenerating, `<Group>Keys` no longer has that account in the
web3.js, Kit, Kotlin, Rust and C clients, so a call that named it in each
group drops it. The C header has `HOPPER_<GROUP>_KEYS_<ACCOUNT>_ADDRESS`.
Python's `account_metas` fills it in when a group's mapping leaves it out
and still takes one that is passed. A choice in a group is still asked
for, and so is every account of a group whose accounts are all fixed.
`InstructionBuilder::group` takes the accounts that are left, or the whole
group as before, and `BuildError::GroupSizeMismatch` counts the ones that
are left in `expected`.
[A fixed address inside an account group](CLIENT_GENERATION.md#a-fixed-address-inside-an-account-group).

The two accounts `#[accounts(event_cpi)]` appends are placed too. After
regenerating, the web3.js, Kotlin and Rust builders derive `event_authority`
and write the program id for `event_program`. `<Instruction>Accounts` has
neither, so a call that passed them drops both. The Kit builder writes the
program and still takes `eventAuthority`, which its resolved builder
derives. Python's `account_metas` has a fourth parameter, `program_id=None`,
and fills `event_program` in when it is given one. A call without it is
asked for the account as before. The C accounts struct loses
`event_program`, and that instruction's metas function takes the program id
as its second argument. The Go client is unchanged. A field of your own
checked with `address = *ctx.program_id()` is placed the same way.
[The program's own account](CLIENT_GENERATION.md#the-programs-own-account).

A `OneOf` field that signs as one variant and not as another is asked for
with its variant. After regenerating, `<Instruction>Accounts` has one more
field beside that account: `approvalAs` in web3.js, Kit and Kotlin,
`approval_as` in Rust and C, with an enum for it in the last three. A call
that built the accounts without it does not compile until it names the
variant, and one that set the signer flag on the instruction by hand drops
that. Python's `account_metas` takes that account as `(variant, address)`
and raises `ValueError` for a bare address. The C metas function of an
instruction where such a choice is optional takes the program id as its
second argument. A choice whose variants all sign or all do not is asked
nothing, and the Go client is unchanged.
[A choice that decides who signs](CLIENT_GENERATION.md#a-choice-that-decides-who-signs).

The row of a choice whose every variant signs says `signer: true`. It said
`false`, and a client built from it sent an account the program refused. No
program in the tree has such a choice. One that does gets a new release
binding with that row.

Code that builds a `hopper_schema::AccountEntry`, `ContextAccountDescriptor`
or `GroupAccountDescriptor` by hand adds `variants: &[]`, and a
`GroupAccountDescriptor` adds `address: None` as well. An `AccountChoice`
written by hand compiles as it is: `VARIANTS` defaults to none, and its
field is asked nothing.

Code that matches on `hopper_schema::SeedPart::Arg` sees it for
`&round.to_le_bytes()` as well as `round.to_le_bytes()`.
`hopper_schema::seed_is_big_endian` says which end the seed puts first. The
bytes of a constant integer, `SERIES.to_be_bytes()`, read as `Unknown`,
where they read as `Arg("SERIES")`.

Code that matches on `hopper_schema::SeedPart` needs an arm for `Bytes`,
seed text written as `0x` and hexadecimal. No program's source spells a
seed that way. The CLI writes it for a constant whose bytes are not plain
text. `hopper_schema::seed_hex_bytes` reads the digits.

`hopper_sdk::builder::InstructionBuilder` writes the whole discriminator. It
wrote the first byte. It takes a string or a vector shorter than its bound,
where it wanted the largest size exactly, and it reports a count that does
not match its bytes as `BuildError::ArgEncodingMismatch`.

The same builder places the accounts the manifest can place. A call that
passes every account of the instruction in order builds what it built, with
one difference: an account the instruction declares it cannot touch is sent
read-only, as the generated clients send it. A call can now pass only the
accounts that are left, and `BuildError::AccountCountMismatch` counts those
in `expected`. Code that matches on `BuildError` needs arms for the new
variants, or a wildcard: `UnknownAccount`, `AccountGivenTwice`,
`FixedAccountMismatch`, `AccountNotOptional`, `AccountNotDerived`,
`UnknownGroup`, `GroupSizeMismatch`, `GroupFixedAccountMismatch`,
`GroupCountMismatch`,
`RemainingCountMismatch`, `UnknownSigner` and `UnknownVariant`.

`program_manifest!` writes a function, `program_manifest()`, into the scope
it is invoked in. A crate with a function of that name there renames its
own.

Its rows are not the rows of `PROGRAM_MANIFEST` where a seed is a constant by
name. The static says `LANTERN` and the function says `b"lantern"`, so a
builder can derive the account. The release binding is of the static. Code
that computes it in process calls `interface_commitment(&PROGRAM_MANIFEST)`.

A field, an argument or an account named with a word the client's language
keeps is spelled so the language takes it: `from_` in Python, `long_` in C,
`` `object` `` in Kotlin, `r#type` in Rust. Those clients did not compile,
so no working caller is renamed, with one exception. The C header escapes
C++ keywords and the lowercase macros of common headers as well. A member
called `class`, `new`, `this`, `delete`, `template` or `interface` compiled
as C and has an underscore after it now: `accounts.new_`. See
[A name the client's language keeps](CLIENT_GENERATION.md#a-name-the-clients-language-keeps).

An account a call may leave out changes type in four generated clients.
The Rust field is `Option<Pubkey>`, the Kotlin property `PublicKey?`, the C
member `const HopperPubkey *`, and the Python mapping may leave the name
out. A call that passed the program id for such an account passes `None`,
`null` or `NULL`. One that passed an address wraps it: `Some(key)` in Rust,
`&key` in C. The C `hopper_<instruction>_account_metas` of such an
instruction takes the program id after the accounts, and Python's
`account_metas` needs `program_id` to leave one out. An optional account
the Rust or Kotlin builder derives is a new field, a flag that says whether
it is passed: `foil: true`. web3.js and Kit do not change. See
[An account a call may leave out](CLIENT_GENERATION.md#an-account-a-call-may-leave-out).

The Kotlin, C, Python and Go clients send an account read-only when the
instruction's write set is complete and clears it, as the Rust, web3.js
and Kit clients already did. A manifest Hopper exports never marks such an
account writable, so this only changes clients generated from a manifest
written by hand. See
[An account the write set clears](CLIENT_GENERATION.md#an-account-the-write-set-clears).

A payer or a recipient that a context names without `#[account(mut)]` on
its own field is writable in the regenerated manifest and in
`<Context>Keys`. A caller that passed it writable by hand keeps working. A
client generated from the old manifest sent it read-only and was refused.
See
[What a role makes writable](WRITING_HOPPER_PROGRAMS.md#what-a-role-makes-writable).

A name at the top of the generated Rust, C or Go client that two things
asked for, or that the client has for itself, has an underscore after it
for all but the first: `PLEDGE_DISC_`, `Instruction_`. Those clients did
not compile, or in C compiled with the wrong value, so no working caller
is renamed, with one exception. The Rust client keeps every type and
trait of the standard prelude. A layout called `String` compiled as long
as no instruction took a string, and its struct is `String_` now. See
[Two names of one spelling](CLIENT_GENERATION.md#two-names-of-one-spelling).

The Python module is on the same roll. A program with an account and an
event of one name got one class of that name, and it was the event's.
`Vault` is the account's class now and the event's is `Vault_`. A caller
that decoded events through `Vault` names `Vault_`, or goes through
`EVENT_DECODERS`, which did not change.

The Kotlin client is on it too. What it renames did not compile, with
three exceptions. A layout called `AccountMeta` or `Instruction` is
`AccountMeta_` or `Instruction_` now. A layout called `Compact` has
`assertCompactLayout_` where it had an `assertCompactLayout` of its own
beside the client's.

The web3.js and Kit clients are on it as well. What they rename did not
compile, with these exceptions. Both keep the 21 globals the files
write, so a layout called `Error`, `Map` or `String` is `Error_`, `Map_`
or `String_` now. In web3.js a layout called `AccountMeta`, `Buffer`,
`Omit`, `Promise` or `Record` takes the underscore too. In Kit a layout
named as an instruction's arguments, `MakeArgs` beside `make`, was one
interface with them. The layout keeps the name and the arguments are
`MakeArgs_`.

`hopper compile --emit codama` and `hopper schema export --codama` write a
Codama IDL now, and both need the program's address: `--address <pubkey>`
for the first, `--program-id <pubkey>` for the second. What they wrote
before was part of the Hopper IDL under other key names, and the Codama
library did not read it. A tool that read that output reads `--emit idl`
now, which has the same facts and more. In Rust,
`hopper_schema::codama_idl::CodamaIdl` writes the new document.
`CodamaJson`, `CodamaJsonFromManifest` and `CodamaProjection` are
unchanged and still write the old one.
[Codama IDL](CLIENT_GENERATION.md#codama-idl)

`hopper_schema::ProgramManifest` has one more field, `address_recipes`: the
manifest's address recipes as `hopper_schema::placement::AddressRecipe`. A
manifest written out as a struct literal adds `address_recipes: &[]`. One
that starts from `ProgramManifest::empty()` or comes from
`program_manifest!` needs nothing. `program_manifest()` has the program's
own recipes and the static `PROGRAM_MANIFEST` has none.

## Runtime behavior

Runtime hashes share the native boundary and its 20,000-slice ABI limit. This is
an interface ceiling, not a guarantee that a transaction has enough memory or
compute for that many slices. Epoch arithmetic saturates overflow and guards
zero epoch lengths. Modular exponentiation checks operand shapes before calling
the syscall. Generated raw entrypoints and receipt logging also gain SBF fixes.

`lazy_entrypoint!` now declares the two-argument entrypoint and reads the
loader's instruction-data pointer. A program that used the lazy entrypoint needs
no source change and no longer needs the `simd-0321` feature for it. A loader
that passes no pointer gets the earlier walk over the account records.
`lazy_deserialize_with_instruction_data` is available in every build for code
that constructs a `LazyContext` by hand.

`#[program(profile = "tiny")]` needs no source change. A program that invokes
`hopper_exact_entrypoint!` by hand writes each arm as
`(disc, floor, bound, helper)`, where `floor` is the fewest accounts the
instruction can run with, and declares each helper as
`unsafe fn(&Address, &[AccountView], &[u8]) -> u64`. The helper builds its own
`Context` from those three arguments. A transaction with fewer accounts than
the floor is refused with `NotEnoughAccountKeys` before the helper runs.

A typed account field can now be held for the whole handler. Nothing has to
change: `Account<'info, T>` with `get()` and `get_mut()` works as before. To
read or write fields directly, change the field type and drop the load:

```rust
#[derive(Accounts)]
pub struct Increment<'info> {
    pub authority: Signer<'info>,
    #[account(has_one = authority)]          // `StateMut` implies `mut`
    pub counter: StateMut<'info, Counter>,   // was Account<'info, Counter>
    pub limits: State<'info, Limits>,        // read-only
}

ctx.accounts.counter.count.checked_add_assign(1)?;   // was get_mut()?.count...
```

A held account is validated once, at bind, and stays borrowed until the
handler returns. Four things it can still do:

- **Sign or be read by a CPI.** `ctx.accounts.vault.lend(|vault, state| ..)`
  lends it to a CPI that names it read-only. `ctx.sign_as_vault(|vault, state,
  signers| ..)` is the same loan plus the signer built from the field's own
  `seeds` and `bump`.
- **Be written by a CPI.** `ctx.accounts.vault.lend_mut(|vault| ..)` releases
  it for a CPI that names it writable, then holds it again and checks the
  owner and the layout. A failed check aborts the transaction.
- **Be closed.** `close = recipient` on the field closes it after the handler
  returns `Ok`. A held field has no `close_<field>()` accessor.
- **Change length.** `ctx.accounts.vault.resize_paid_by(new_len, payer)`
  grows or shrinks it and settles the rent, and the account stays held.
  `realloc = <expr>` on a `StateMut` field sets the length when the context
  binds, before the hold. A held field has no `realloc_<field>()` accessor.

Outside those, a CPI that names a held account fails with
`AccountBorrowFailed`. Keep `Account<'info, T>` for an account the instruction
migrates. The derive turns `migrate` on a held field, `init`, `close` and
`realloc` on a `State` field, and `#[receipt]` on a context with a
`StateMut` field, into compile errors. The generated `<field>_load_mut()`
accessor of a `StateMut` field is refused at run time for the same reason;
use the field.

Every field that declares `seeds` and `bump` under the program gains
`ctx.sign_as_<field>(..)`. The seeds are evaluated the way the address check
evaluates them, so a hand-written `hopper::seeds!(..)` for the same PDA can be
deleted.

A handler may return a value. `-> Result<u64, ProgramError>` publishes the
`Ok` value as return data and adds `returns` to the handler's manifest row;
`ProgramResult` handlers are unchanged.

A returned value behind a type alias is typed. With `type Level = u64` the
return row keeps `"type": "Level"` and gains `"resolved": "u64"`, by the
rule an argument's row follows. For such a value `decodeLevelReturn` in the
two TypeScript clients returned a `Uint8Array` and returns a `bigint` now,
and the Solana IDL projection names `u64` where it wrote an array of eight
bytes. A `declare_program!` call of that instruction, from a manifest
exported again, returns the `u64` where the caller named a type of that
size. A return spelled `u64`, `WireU64` or `Address` changes nothing, and
neither does an interface file you already have.

The Rust, Kotlin, Python and C clients gain a decoder for each instruction
that returns a value. In the client of a program that returns something,
Rust's `ClientError` has a new variant,
`ReturnDataLength { expected, actual }`, and the C header a new code,
`HOPPER_CLIENT_RETURN_LENGTH = 8`. A `match` over `ClientError` with no
wildcard arm needs the new arm. A program that returns nothing gets the
client it got before.

`#[hopper::error_code]` enums accept `#[msg("..")]` and expose
`ERROR_DESCRIPTORS`. List the enum under `errors = [..]` in
`hopper::program_manifest!` and its names, codes, and messages reach the
manifest, the Anchor IDL projection, and the generated TypeScript client.

Four manifest structs grew a field. Code that builds them with a struct
literal adds the new one: `returns: None` on
`hopper_schema::InstructionDescriptor`, `errors: &[]` on
`hopper_schema::ProgramManifest`, `address: None` on
`hopper_schema::AccountEntry` and
`kind: hopper_schema::ArgKind::Undeclared` on
`hopper_schema::FieldDescriptor`. A manifest with no returning handler, no
listed error, no account at a fixed address and no field behind an alias
renders the same JSON as before.

A field of an account or an event behind a type alias changes type in
every client. With `type Bushels = WireU64`, a field `stored: Bushels` was
eight bytes: a `Uint8Array`, a `ByteArray`, a `[u8; 8]`. It is the integer
now, and an alias of `Address` is the client's address type where it has
one. Code that
read the bytes reads the value. The bytes on chain are the same, the
layout id is the same and the release binding is the same. The manifest
row gains `"resolved": "u64"` beside `"type": "Bushels"`. A field spelled
`WireU64`, `Address` or `[u8; 32]` changes nothing. Code that reads a
field's type reads `value_type()` in place of `canonical_type` to see
through an alias.

`hopper::sysvar::Rent::minimum_balance` and `CachedRent::exempt_min` give
the same figures as before for the two thresholds clusters have stored,
`1.0` and `2.0`. Any other threshold used to be rounded up to a whole
number of years, so `2.5` gave three times the base. Now one below `2.0` is
charged as `2.0`, and one above it asks for `u64::MAX`, which no account
meets, so a creation under it fails instead of underfunding. No cluster has
held another, and SIMD-0194 fixed the value at `1.0`. On a private cluster
with a threshold above `2.0`, quote the balance with `rent = <expr>`.
Rounding in the program cost at least 200 bytes in every program that
creates an account.

Consult the [network baseline](SOLANA_NETWORK_BASELINE.md) before enabling optional
syscalls. Recorded BLAKE3 failures, unavailable modular exponentiation and the
EpochSchedule discrepancy remain distinct from successful fixture execution.

### Token accounts created by `init`

A field with `init` or `init_if_needed` and `token::`, `mint::` or
`associated_token::` constraints now creates the account. Before 0.6 that
combination did not compile, so no existing program changes meaning.

A hand-written sequence such as

```rust
hopper::system::CreateAccount { from, to, lamports, space: 165, owner: &TOKEN_PROGRAM_ID }.invoke()?;
InitializeAccount3 { account, mint, owner }.invoke()?;
```

becomes `#[account(init, payer = .., token::mint = .., token::authority = ..)]`
on the field, and the context creates the account when it binds. The
generated form also creates an address that already holds lamports, sizes a
Token-2022 account from its mint, and refuses a program that is not a token
program.

Token, mint, associated-token and extension constraints accept a sibling
field's name where they took an address expression. `token::mint = mint`
means what `token::mint = *mint.address()` did, and the expression form
still compiles. `hopper::prelude` gains `TokenId`, `Token2022Id`,
`AssociatedTokenId` and `TokenPrograms`.

### `init` creates the account when the context binds

An `init` or `init_if_needed` field is created inside `bind`, after the
context is validated and before your handler runs. That is what Anchor
does, and it covers hand-written dispatch that calls `bind` too.

`ctx.init_<field>()` still compiles. It does nothing now and is
deprecated, so the compiler points at every call. Delete them. A handler
whose only line was that call becomes `Ok(())`:

```rust
#[instruction(0)]
pub fn open(_ctx: Ctx<Open>, _id: u64) -> ProgramResult {
    Ok(())
}
```

Two things move with it. An `init` field that already holds data is
refused with `AccountAlreadyInitialized` when the context is validated,
every `init` field, where the refusal used to come from the helper call.
And a `validate` hook on the context runs after the creation.

If a handler created the account on some paths only, or has work that must
come first, write `manual` on the field, or `manual_lifecycle` on the
context for all of them, and keep calling `ctx.init_<field>()`.
`init_<field>_with(..)` writes the first values as before; on a field
created at bind it only writes them.

A field the context creates can be declared `StateMut<'info, T>`. The
context creates the account and then holds it, so the handler writes the
first values in place:

```rust
#[account(init, payer = admin, seeds = [TREASURY, admin], bump = bump)]
pub treasury: StateMut<'info, Treasury>,
```

```rust
ctx.accounts.treasury.threshold = threshold;
```

That replaces `InitAccount` plus `get_mut_after_init()`, which loaded the
account the context had just created. Nothing has to change: `InitAccount`
still compiles and is still the type for an account the handler does not
write. A `StateMut` field has no `init_<field>()` or `init_<field>_with(..)`,
and it cannot be `manual`, because the hold needs the account to exist when
the context binds.

### Generated names: `<Context>Keys` and `ix`

`#[derive(Accounts)]` on `Deposit` now also declares `DepositKeys` beside
it, and `#[program]` declares a module named `ix` inside the program module.
A type of yours called `DepositKeys` in the same module, or an item called
`ix` in the program module, is a duplicate definition. Rename yours.
`#[program(builders = false)]` leaves `ix` out. The keys struct is always
declared.

### `realloc` paid by a wallet

`realloc_payer` may be a wallet. The rent now moves with a System transfer,
so the System program has to be one of the instruction's accounts:

```rust
pub system_program: Program<'info, System>,
```

Before, the payer's lamports were written directly. A cluster refuses that
for an account the program does not own, so the instruction could only work
with a payer the program owned. That case is unchanged.

### `realloc` returns rent when it shrinks

A `realloc` that makes an account shorter sends the rent the dropped bytes
needed to the `realloc_payer`. Before, the length changed and those lamports
stayed in the account. `safe_realloc`, `safe_realloc_bounded` and
`safe_realloc_unchecked` in `hopper_core::account` follow the same rule.

What can change for you:

- The payer has to be writable when there is something to send back. It
  does not have to sign for a refund.
- The refund goes to whichever account the context accepts as
  `realloc_payer`. When anyone can call the instruction and its length can
  go down, declare the payer a `Signer` or tie it to the account with a seed
  or `has_one`.
- A handler that moved the freed rent out by hand finds the account at its
  minimum already. Take that code out.

Lamports the account holds beyond its rent do not move. Nothing changes for
an account that grows or keeps its length.

### Shorter layouts and contexts

None of these is required. The longer forms still compile.

A layout can be a plain struct. Without a `#[repr(..)]` the state macro
adds `#[repr(C)]`, `Clone` and `Copy`, and stores `u16` to `u128`, `i16` to
`i128` and `bool` as their wire types. The fingerprint and the manifest are
the ones the written-out layout has.

```rust
#[account(seeds = [SEED, authority: Address])]
pub struct Counter {
    pub count: u64,
}
```

`seeds = [..]` on a typed account with no `bump` checks the address with
what the layout keeps: the stored seeds when it declares them, one hash
with its `#[bump]` byte otherwise. `seeds::stored` and `bump = stored` say
the same thing and still work. A layout that keeps neither is a compile
error that says what to add.

An optional `Option<Account<'info, T>>` follows the same rule when present.
For a layout that declares its seeds, owner and layout validation precede
the stored-seed comparison. When absent, the binder returns no bump and
reads no seed bytes. The `#[bump]` fallback still hashes for layouts that
do not declare their seeds. `seeds::stored` still requires this program's
own typed layout and cannot be combined with a foreign owner or seed program.

The bump of an optional PDA is an `Option<u8>` now. `ctx.bumps().referral`
is `Some(bump)` when the account was passed and `None` when it was not. It
used to be a `u8` derived from the seeds whether or not the account was
there. Code that signs with it unwraps it where it already checks that the
account is present:

```rust
if let (Some(referral), Some(bump)) = (&ctx.accounts.referral, ctx.bumps().referral) {
    // seeds for a CPI signed by `referral` end with `&[bump]`
}
```

Required PDAs are unchanged and stay a `u8`.

A present optional role marked `mut` is checked against the other mutable
roles now, and so are mutable roles in different `#[composite]` groups. A
transaction that passed one account for two of them used to bind. It fails
with `ERR_ALIASED_MUTABLE_ACCOUNTS` (`Custom(0xB002)`) now. If one account
is meant to fill two roles, say so with `dup = other_field` on the second
field. `dup` names a field of the same context, so two roles that share an
account belong in one context, not in two composite groups.

Two mutable roles that can never be one account are no longer compared:
roles pinned to different addresses, and roles typed with different
layouts. One account passed for both still fails, at the address or header
check of the role it does not fit. The error for that mistake is that
check's own, `InvalidAccountData` unless the field names another, where
it used to be `Custom(0xB002)`. A test that matched on `0xB002` for such
a pair matches on the new error.

`hopper::nostd_runtime!()` is the no-allocator and panic-handler pair in
one line, compiled for the chain target only. `#[program]` no longer leaves
dead-code warnings in a host build, so `#![allow(dead_code)]` can go.

An argument written `_id` in a handler is the argument `id` in the
manifest, in generated clients and when it is matched with the context's
`#[instruction(id: u64)]`. A program whose handlers already had arguments
with a leading underscore publishes them without it, so regenerate its
clients.

### Calls generated from a manifest

`declare_program!` keeps the instruction builders it had. It adds a `cpi`
module, an optional `id = "<address>"` argument, and, when an address is
known, `ID` and `Id`. A hand-built `InstructionView` followed by
`read_return_exact` becomes one `cpi::<Instruction> { .. }.invoke()?`.

An instruction with a string, a vector or a trailing `&[u8]` among its
arguments has a call too. The call takes `&str`, a slice and `&[u8]`,
writes the data into a buffer and sends what it wrote: `invoke()` when the
manifest bounds the data at 1,024 bytes or fewer, `invoke_in(&mut scratch)`
with a buffer of yours otherwise. Such an instruction used to get a
fixed-size builder (`<name>(..)`, `<Name>Args`, `<Name>Accounts`) that
padded the argument to its longest, which the called program refuses. The
builder is gone for these instructions. Nothing that worked used it.

An `Option<T>` argument is an `Option<T>` in the builder's `Args` struct
and in the call, where it was the raw tag and value bytes (`[u8; 9]` for an
`Option<u64>`). Every instruction gets a `<NAME>_DATA_LEN` constant next to
its discriminator.

The file it reads can now be an Anchor IDL, so a program written with
Anchor is called the same way. Every instruction gets a typed call that
writes its arguments as Borsh does: a `string` is a `&str`, `bytes` and a
`vec` are slices, an `option` is an `Option`. Borsh sets no bound on a
string or a vector, so those calls take a buffer of yours through
`invoke_in(&mut scratch)`. An argument of a type the call does not write,
an enum whose variants carry values for one, is a `hopper::cpi::Encoded`
holding the bytes you encoded for it. Every instruction also gets a
`<NAME>_DISCRIMINATOR` constant.

The accounts an Anchor IDL declares are generated with the calls.
`bridge::accounts::Ledger` is a type laid over the account's data, bound in
a context as `ExternalAccount<'info, bridge::accounts::Ledger>`. A field
before the first string or vector is a field, a field after it is a method
that walks to it, and nothing is decoded. This is new surface. An account
you read through an `ExternalZeroCopy` adapter of your own keeps working.
`ExternalAccount<'info, T>` now takes an unsized `T`, which changes nothing
for a sized one.

### Compute limits

`#[instruction(N, cu = <units>)]` publishes a measured cost. Generated
TypeScript and Rust clients for an instruction with one gain `*_CU_LIMIT`
and `v1Limits` / `v1_limits`. If your client sends version 1 transactions,
put the limits in the message header. The `ComputeBudget` instruction that
`create<Name>InstructionWithBudget` and `<name>_ix_with_budget` prepend is
ignored there.

### The memory builtins under sBPF v3

A program with the `builtins` feature did not link as sBPF v3, which
cargo-build-sbf 4.4 builds by default. It does now. Nothing changes for
sBPF v0 to v2.

### Seeds declared on a layout

Nothing changes for a layout that declares no seeds. Its fingerprint and
its discriminator are the ones it had.

`seeds = [..]` on a layout is new, and it is a different layout from the
same fields without it. The fingerprint includes which seeds are stored
and the bytes of the constant ones, the discriminator is the reserved
`0x5D`, and the account is longer by the stored seeds and one byte for the
bump. Existing accounts do not load as the seeded layout, and a
`migrate(from = Old, ..)` into it is refused unless `Old` declares the same
seeds, because an account created some other way is not at the address the
seeds derive. An `any_bump` layout does not migrate into one without
`any_bump` either. To adopt stored seeds for accounts that already exist,
keep hashing them with `bump = stored` and create new accounts under the
seeded layout.

A compact layout can no longer use discriminator `0x5D`, and neither can a
`hopper_layout!` layout. Both fail to compile, and the compact initializers
and loaders return `InvalidAccountData` for a hand-written `CompactLayout`
that claims the byte. If you already deployed accounts with it, you cannot
change their first byte. Build with `legacy-disc-5d`:

```toml
hopper = { version = "0.6", features = ["legacy-disc-5d"] }
```

That hands the byte back and turns off `seeds = [..]` on layouts for the
program. A seeded account is trusted because nothing else can carry its
first byte, so a program gets one or the other.

A layout with a header and no seeds keeps `0x5D` if it has it, chosen or
derived. Its fingerprint tells it apart. It loses one thing:
`hopper_core::migrate::migrate_append` works from raw ids and refuses the
byte. `migrate_layout` takes it.

A context can leave one stored seed out of the comparison with `_`.
`seeds = [MEMBER, treasury, _]` accepts a member of that treasury whoever
it was created for, and refuses a member of another treasury with
`InvalidSeeds`. It takes the place of a handler line such as
`require!(member.seeds()?.treasury == *treasury.key(), ..)`. A field
checked with a hash cannot use it, and neither can `init`.

Tools that pair account types by discriminator pair the `0x5D` rows by
name and fingerprint. `diff_registries` and `diff_descriptors_vs_registry`
match on the name hash for that byte, on the fingerprint when two layouts
share a name, and report `Breaking` when they cannot tell.
`ProgramManifestView::find_account_type` looks a row up by name. The
Anchor IDL names a headered layout under `0x5D` by its first twelve header
bytes, the interop projection adds them as `discriminatorPrefix`, the
Codama IDL has the header's discriminator, version and layout id as the
account's discriminators, and the CLI matches on the fingerprint.

### A shrink zeroes what it cuts off

`resize` and `resize_raw` now zero the bytes between the new length and
the old one before the length drops. Bytes cut off in an instruction used
to stay in the buffer, and a `resize_raw` back up exposed them again. If
you relied on that to get data back after a shrink, keep the length where
it is instead. Both safe resize spellings now zero newly exposed bytes on
growth. Direct account mapping can fault when newly exposed data is read
before any write extends the mapped region. `resize_raw` retains its public
signature but uses the initialized growth path. `resize_unchecked` remains
an explicit unsafe escape hatch; its caller must initialize newly exposed
memory before reading, borrowing or passing it to CPI.

`LayoutContract` gains `SEED_PARTS`, `SEED_BLOCK` and `SEEDS_ANY_BUMP`, with
defaults for a layout that declares no seeds. A hand-written implementation
does not need to set them. `StoredSeeds` is an `unsafe trait`. Use the
state macro to implement it.

### The account table is on by default

`simd-0449` is now a default feature of `hopper`, `hopper-runtime` and
`hopper-native`. The entrypoint takes its account slice from the pointer
table the loader writes after the program id and walks no account record.
The table is serialized on mainnet-beta, devnet and testnet, by Mollusk
0.15 and by current test validators.

Nothing in the input says whether the table is there, so a program built
this way cannot check, and on a runtime that passes the `r2` pointer and
writes no table it reads past its input and fails. If your local validator
or test runtime is one of those, turn the walk back on:

```toml
hopper = { version = "0.6", features = ["account-walk"] }
```

`account-walk` wins over `simd-0449` wherever it is enabled, and it is
correct on every runtime. A runtime that passes no `r2` pointer at all gets
the walk from `fast_entrypoint!` without the feature. The count-exact
entrypoint of `#[program(profile = "tiny")]` needs `r2` either way. All
three public clusters pass it (SIMD-0321), and so do Mollusk 0.15 and
current test validators. The entrypoint no longer tests for it: on an older
runtime without the pointer its first read faults, where 0.5 returned
`InvalidArgument`. The instruction fails either way.

### How `init` funds an account

A context whose only use of the rent is one `init` reads the Rent sysvar
directly and no longer fills the per-instruction cache. A context with two
creations, a `realloc`, `rent_exempt = enforce`, a `migrate` or a nested
context reads through the cache as before. The figure is the same either
way. A handler that calls `minimum_balance_live` itself after such an
`init` pays for a second read; call it before, or put both uses in the
context.

`hopper_init!` takes a new optional argument after `bump`, `rent = <fn>`,
a function from the account's size to the balance it is created with. The
function must not return zero. Called by hand, `hopper_init!` refuses an
account that already holds data with `AccountAlreadyInitialized` before it
reads the rent, as in 0.5.

`Program<'info, System>` checks the address and does not read the
executable flag. `ProgramId` gains `BUILTIN`, false by default, and a
program id you declare yourself keeps both checks.

### The entry-time length record

`AccountView::resize` allows 10,240 bytes of growth over the length the
account had when the instruction started. That length used to be written
into the account record's four padding bytes by the entrypoint, for every
account. It is now written the first time something can change the length:
a resize, a close, or the account going into a CPI. The slot holds the
length plus one, and zero means not recorded.

Programs do not see the difference. A test or harness that builds
`RuntimeAccount` records by hand sets `resize_delta: 0`. A record built with
the old encoding reads as one byte short.

### A System transfer under a lamport policy

A context with `strict_writes` and `lamports(...)` promises two things:
no balance outside the list changes, and no byte outside a declared range
changes. Handing an account to another program as writable can break the
second promise, so a hand-off needs the whole account granted as well as
its balance listed.

`system::Transfer` used to follow that rule like every other CPI. It is
now tested against the lamport list alone, on both accounts. The System
transfer instruction can only move lamports from one account to the
other, so the list is all it can affect, and both promises hold exactly
as before. The old rule had a cost: an instruction that only meant to
accept SOL into a vault had to grant every byte of the vault to be
allowed to.

Nothing that ran before is refused now. An instruction that granted a
whole account only for the sake of a transfer can drop the grant and keep
the `lamports(...)` entry. `StateMut::receive_system_transfer` follows
the same rule. Create, allocate, assign, the seeded transfer and every
other writable CPI still need both, and `ambient_gate_sbf` runs each of
them against a policy that lets the transfer through.

### A dropped hold keeps its account

This one is for `#[program(profile = "tiny")]`. A `State` or `StateMut` field
the entrypoint binds now holds its account until the instruction ends. On
chain, dropping the field no longer gives the account back, because nothing
reads an account's borrow state after the program returns and restoring it
cost every handler a store.

A handler that dropped a held field to borrow the account again has to say
so:

```rust
let account = ctx.accounts.mast.release();
let mast = account.load::<Mast>()?;
```

Those are the two lines of `look_after_release` in the
[fixture](../bench/scoped-holds/program/src/lib.rs).

Without it the later borrow is refused with `AccountBorrowFailed`. Off chain
a dropped hold still frees the account, so a host test alone will not show
the difference. Run the handler in a compiled program.

A field declared `close` is given back for the close as before. So is a
field with `realloc`, and every hold of a handler that calls `release`,
`resize` or `resize_paid_by`, or that never names its context.
[The fixture that pins each case](../bench/scoped-holds/README.md)

### `init` refuses a target that already signs

An `init` at a derived address with a supplied bump compares the address
where the creation call derives it. A target that arrives already signing is
refused with `InvalidSeeds`. In 0.5 the address was derived a second time
and the creation went ahead when it matched.

A program that signs for its own address in a call to itself and then
creates that account has to leave the signature out. `init_if_needed` is
unchanged.

### Direct calls into the loader

Two things for code below the framework.

`hopper_native::syscalls::sol_invoke_signed_c` takes its seed pointer as
`MaybeUninit<*const u8>`. Wrap the pointer you passed in `MaybeUninit::new`.
A call that signs for nothing can pass `MaybeUninit::uninit()`, since the
loader reads the pointer only when the seed count is not zero.

The runtime's `CpiAccount` keeps its 56 bytes and the offsets of its first
five fields: address, lamports, data length, data and owner. The rent epoch
and the three flags are gone, because the loader takes signer and writable
from the instruction's account metas and never reads them from the record.
Build a record with `CpiAccount::from(view)` as before. The native layer's
`CpiAccount` is unchanged.
[What the loader reads](../audit/call-records-2026-12-13/README.md)

### The license

From this release every published crate is Apache-2.0. `hopper-lang`,
`hopper-native`, `grillo-manifest`, `grillo-verifier` and `hopper-builtins`
were MIT OR Apache-2.0, and the versions already published keep the terms
they were published with. `hopper-builtins` is 0.4.1. It carries the license
and the sBPF v3 syscall keys that 0.4.0 on crates.io does not have. Each
package now carries its license text and a NOTICE file. If you redistribute Hopper, keep the NOTICE. The
names are covered by the [trademark policy](../TRADEMARKS.md).

## Verification scope

The [release dossier](RELEASE_READINESS.md) records outstanding checks and the
exact evidence selected for the working source. Building every program does not
execute every handler or feature combination. Internal checks and devnet receipts
do not constitute an independent review.
