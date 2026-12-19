# Writing Hopper Programs

Hopper's first-contact path is framework mode:

```rust
use hopper::prelude::*;
```

Start with accounts, contexts, and instructions. Layout fingerprints, schema
metadata, receipt hooks, and migration data are generated underneath the app
surface and become explicit only when the program opts into systems mode.

## Store a permission set in one byte

Use a `u8` field when a role has up to seven permission bits and must
survive being disabled. `PermissionByte::encode` requires a nonzero mask
between 1 and 127. Bit 7 enables the set. Check your program's allowed
roles before encoding. Require a nonempty set of permissions when
authorizing a specific action.

```rust
use hopper::prelude::*;

fn may_sign(role: u8, active: u8) -> ProgramResult {
    require!((1..=3).contains(&role), ProgramError::InvalidArgument);
    let permissions = PermissionByte::encode(role, active != 0)?;
    require!(PermissionByte::allows(permissions, 1), ProgramError::IncorrectAuthority);
    Ok(())
}
```

`flags` retrieves the stored mask even while disabled. `allows` requires
an enabled set and all requested bits. Neither zero nor `0x80` grants a
permission. For a client reading the byte, the mask is `value & 0x7f`
and the set is enabled when `value > 0x80`.

Changing two existing fields to this representation changes the layout
fingerprint and following offsets. Validate the old owner, header and
field values before migrating. Repack the two bytes, move all following
fields including stored seeds and bump, and write the new header under
the program's migration authority. Clients must decode the matching
layout. The [treasury test](../audit/member-storage-2026-12-15/README.md)
checks that each binary refuses the other layout at the same address.

## Fixed account headers

For small fixed layouts without a stored seed block, `tag9` stores a
discriminator, version, epoch and eight-byte layout fingerprint in nine bytes.

```rust
#[account(tag9, discriminator = 1)]
pub struct Counter {
    #[bump]
    pub bump: u8,
    pub count: u64,
}
```

Byte zero stores the discriminator in bits 0 to 2, the version in bits 3 to 5
and the epoch in bits 6 and 7. The example writes `0x49` and also reads
`0x09` for legacy epoch zero. The fingerprint occupies bytes 1 to 8. The bump
is byte 9 and the count starts at byte 10. Use `Counter::INIT_SPACE`
and the generated offsets. `Counter::DISC` is the logical discriminator.
Use `Counter::LAYOUT_MANIFEST.initial_tag()` for the first byte at creation.

Renaming a stored field can change the fingerprint even if the length,
PDA and control byte stay fixed. The [compiled replay](../audit/layout-identity-2026-12-15/README.md)
shows how `count` and `ticks` behave on the same PDA. Check layout IDs
during upgrades and migrate existing data before binding the new type.

Choose an explicit discriminator from 1 through 7 and a version from
0 through 7. Discriminator 5 with version 3 would emit the reserved
stored-seed tag `0x5d` and is rejected. The account must be nonempty,
fixed, non-indexed and at schema epoch one. A bump field is allowed.
The format has a separate fingerprint domain. Keep existing layouts
until a migration has rewritten and verified their data.

For a new fixed account with stored seeds, omit the discriminator.
The reserved tag identifies exactly version one at schema epoch one.

```rust
#[account(tag9, seeds = [b"vault", authority: Address], any_bump)]
pub struct Vault {
    pub balance: u64,
}
```

This layout uses 50 bytes. Byte zero must equal `0x5d`. Masking the epoch
bit would also admit `0x1d`, which a compact account can carry. The layout
ID at bytes 1 to 8 incorporates the version, epoch and seed recipe. The
balance starts at 9, authority at 17 and bump at 49. Creation still
signs for the same PDA. Existing `fixed_header` accounts use a different
fingerprint and body offset. Keep that declaration until migration.
Use `Vault::INIT_SPACE` and the generated offsets. The `any_bump` option
allows any valid bump supplied at creation. Omit it for canonical creation.

For other seeded versions use `fixed_header`. Through version 63 it stores
the version and epoch in byte 1. Above 63, `fixed_header` selects `header11`, which stores the
version and epoch in separate bytes. Declare `header11` or `header12` to pin
the body offset to 11 or 12 across all versions. Decode the matching layout
with `hopper_schema::decode_layout_header(data, &Vault::LAYOUT_MANIFEST)`.

For a fixed indexed page at epoch one, use
`#[hopper::state(disc = 98, fixed_header, indexed(field = balances, lanes = 4))]`.
Indexed pages support this header through version 63 without declared
stored seeds. Use `Book::index_address` to derive a page and
`Book::LAYOUT_ID` to check its data. The page address uses
`Book::INDEX_ADDRESS_ID`, which survives the change of header.
[Build a ledger with this encoding](../examples/hopper-record-ledger/README.md#smaller-pages)

Short headers require a nonempty fixed layout at schema epoch one with no
independent flags. For dynamic state, epoch migrations or accounts
that use flags, keep the standard 16-byte header. Hopper 0.6.0 and existing
declarations use that format. Adding the attribute to an existing type changes
its fingerprint and field offsets. Existing accounts require an explicit
migration. [Sizes, rent and refusal checks](../audit/seeded-tag-2026-12-15/README.md)

### Leave the header out

A fixed account whose address already says what it is needs no header.
`tag0` stores none. The first field is byte zero and the account is
exactly as long as its fields.

```rust
#[account(tag0, discriminator = 1, bind = b"counter")]
pub struct Counter {
    #[bump]
    pub bump: u8,
    pub count: u64,
}
```

This counter is 9 bytes: the bump, then the count. Under `tag9` it is 18.
Nothing stored names the layout. The address does. `bind` gives the type
one seed, `Counter::BOUND_SEED`: the word, then the eight fingerprint
bytes of the layout. The word is 1 to 24 bytes. Every context field of
the type derives its address from that seed.

```rust
#[account(init, payer = authority, seeds = [Counter::BOUND_SEED, authority], bump = bump)]
pub counter: InitAccount<'info, Counter>,
```

```rust
#[account(seeds = [Counter::BOUND_SEED, authority], bump = stored)]
pub counter: StateMut<'info, Counter>,
```

A field of the type that spells other seeds does not build. Loading
checks the length. The address hash, made with the bump the account
keeps, proves the rest. Change a field and the fingerprint changes, so
the program derives other addresses and never opens an account it wrote
under the old layout. A layout with no seeds still takes an explicit
`discriminator`, as `tag9` does. It is not stored.

A layout that declares its seeds needs no bound seed. It closes with one
tag byte.

```rust
#[account(tag0, seeds = [b"vault", authority: Address], any_bump)]
pub struct Vault {
    pub balance: u64,
}
```

This vault is 41 bytes: the balance, the stored authority, the tag.
Under `tag9` it is 50. The tag is `0x80 | (layout_id[0] & 0x3f)`. It is
never zero, so a wiped account does not load. Loading takes the exact
length and that byte. Contexts spell the seeds as they do for any layout
that declares them. Do not name a field `tag`: clients read the last
byte under that name.

This form keeps no bump, so the account cannot sign for its own address
later. Add `keep_bump` when it has to.

```rust
#[account(tag0, keep_bump, seeds = [b"stipend", payee: Address], any_bump)]
pub struct Stipend {
    pub limit: u64,
    pub drawn: u64,
}
```

The account is 50 bytes: limit, drawn, payee, bump, tag. `seeds()?.bump`
reads the bump the creation was signed with, and a handler signs a CPI
with it.

```rust
let bump = [stipend.seeds()?.bump];
let seeds = hopper::seeds!(b"stipend", ctx.accounts.payee.key().as_array(), &bump);
let signers = [hopper::cpi::Signer::from(&seeds)];
```

Without `keep_bump`, `seeds()?.bump` does not compile, and `ctx.bumps`
holds no bump for the field. A signature made from it is refused.
[The stipend program](../bench/framework-comparison/programs/stipend/hopper/src/lib.rs)
signs a token transfer this way. On load, `keep_bump` checks the length
and final tag first. With those intact, a zero bump returns `InvalidSeeds`
before the handler can sign. The SDK and regenerated clients reject the
same data. Both widths of a stored pair get the check. The extra check
changes neither the account bytes nor the registry fingerprint.

`#[program]` compares every layout its contexts name when the program
builds. Two layouts that one account's bytes could satisfy stop the
build. Two tagged layouts of one length collide once in 64. Give one of
them `salt = 1` and its tag moves. A layout with no header and a layout
with a leading header share a program only when their lengths cannot
meet. Raw handlers and manual loads are outside this comparison.

`tag0` is for a fixed layout at schema epoch one. It has no dynamic
tail, no index and no flags. Ordinary `tag0` stores no version. For
a fixed seed and a signing authority, see the in-place conversion below.
For other shapes, create the new account and close the old one after
moving the state. Accounts that exist under any header keep
their declaration. Hopper 0.6.0 does not have `tag0`. Until the next
release, build against the source workspace.

#### Managed layouts for new PDAs

Import the two macros together in a new program module. This is a local
choice. Other modules and downstream dependencies keep their existing
layouts.

```rust
use hopper::prelude::*;
use hopper::managed::{account, Accounts};

pub const SEED: &[u8] = b"vault";

#[account(seeds = [SEED, authority: Address], any_bump)]
pub struct Vault {
    pub balance: u64,
    pub deposits: u64,
}

#[derive(Accounts)]
pub struct Deposit<'info> {
    pub authority: Signer<'info>,
    #[account(seeds = [SEED, authority])]
    pub vault: StateMut<'info, Vault>,
}
```

The first seed becomes `Vault::BOUND_SEED`, the word followed by the
eight-byte layout ID. Use that word when deriving the address in a client.
Keep the original word in the declarations. This **changes the address**
from the ordinary stored-key form. Never switch imports on a deployed
declaration without checking its saved manifest and planning the move.
An explicit storage choice takes precedence. In the same module, use
`#[hopper::account(...)]` for an existing layout.

For version one at the initial epoch, a fixed stored-seed declaration
with a constant first word and no explicit discriminator keeps the seed
values and a final tag. A fixed account with a bump field and no declared
seeds can bind its identity to its address alone. Give every such role
a constant first word. Use a byte string or an uppercase constant of 1
to 24 bytes. Other eligible fixed declarations with a small explicit
discriminator can keep the full ID in a nine-byte header. A fixed
declaration with a discriminator above 7, a version above 7 or no
discriminator at all gets eleven bytes: the discriminator, the version,
the epoch and the full ID. That form has no flag bytes. A layout that
reads or writes header flags keeps `#[hopper::account]`. Dynamic and
indexed layouts keep their existing rules.

A managed declaration can compile to a shorter header than the ordinary
one. Tests that build account bytes by hand should ask the layout, not
assume sixteen bytes:

```rust
let mut data = vec![0; Vault::LEN];
hopper::layout::init_header::<Vault>(&mut data)?;
let body = <Vault as hopper::layout::LayoutContract>::TYPE_OFFSET;
```

`init_header` writes whichever header the layout has, and `TYPE_OFFSET`
is where the fields start. A fixture written this way passes unchanged
when the import changes.

Creation proves the PDA through the System Program. Ordinary stored-key
loads still use the owner, exact length, short tag and any declared seed
comparisons. To check the **full origin** on chain, call
`Vault::verify_origin(account, ctx.program_id(), bump)?` with the creation
bump and a shared-borrowable account. The runtime reconstructs the seed
list from account data. No authority account is needed for this proof.
The runtime compares all 32 address bytes and rejects points on the
Edwards curve. For a canonical layout, it also refuses a valid lower
bump if a higher one works. The account data alone cannot tell a reader
which word to use. Keep signer, field and business checks in place.

#### Upgrade the managed vault in place

Keep the original declaration. Use its bound seed and size for the new
revision. This preserves the address and allocation. The signer supplies
the key whose old slot will hold the new layout ID, revision, bump and
extra fields.

```rust
#[hopper::account(tag0, seeds = [Vault::BOUND_SEED, authority: Address], any_bump)]
pub struct Extended {
    pub balance: u64,
    pub deposits: u64,
    #[check(value <= 10)]
    pub tier: u8,
}

type Second = hopper::migration::SignerTail<Extended, { Vault::LEN }, 2>;

#[derive(Accounts)]
pub struct Upgrade<'info> {
    pub authority: Signer<'info>,
    #[account(mut)]
    pub vault: UncheckedAccount<'info>,
}

#[program(profile = "tiny")]
mod upgrades {
    use super::*;

    #[instruction(4)]
    pub fn upgrade(ctx: Ctx<Upgrade>, bump: u8) -> ProgramResult {
        Second::migrate_from_origin::<Vault>(
            ctx.accounts.vault.as_account(),
            ctx.accounts.authority.as_account(),
            ctx.program_id(),
            bump,
            |old| Ok(Extended { balance: old.balance, deposits: old.deposits, tier: 1 }),
        )
    }
}
```

Pass the creation bump. The upgrade already checks the full origin before
changing bytes. Later loads require the signer and the signed decoder.
A caller cannot use this conversion on an ordinary unbound vault. The
[compiled example](../audit/origin-cost-2026-12-16/README.md) includes
costs for both a new vault and one funded before the upgrade.

#### Upgrading a headerless account

Use `hopper::migration::SignerTail` for a PDA with one fixed seed and
one stored `Address` when the authority already signs each access. The
authority supplies its key again. The program checks the signature and
derives the PDA from that key, the fixed seed and the bump. Reusing the
32 bytes that held the key lets the account keep its address, length and
lamports while storing an eight-byte layout ID and a revision.

This is an explicit wire change. Keep the old declaration to read the old
account. Do not use this conversion when a caller needs to recover the
authority from the data alone, or when the key is sometimes absent. An
address-bound counter has no stored authority to reclaim. Accounts with
multiple stored seeds and paired proposals also fall outside this API.

```rust
use hopper::{migration::SignerTail, prelude::*};

const SEED: &[u8] = b"vault";

#[account(tag0, seeds = [SEED, authority: Address], any_bump)]
pub struct Vault {
    pub balance: u64,
    pub deposits: u64,
}

#[account(tag0, seeds = [SEED, authority: Address], any_bump)]
pub struct Extended {
    pub balance: u64,
    pub deposits: u64,
    #[check(value <= 10)]
    pub tier: u8,
}

type First = SignerTail<Vault, { Vault::LEN }, 1>;
type Second = SignerTail<Extended, { Vault::LEN }, 2>;

#[derive(Accounts)]
pub struct Upgrade<'info> {
    pub authority: Signer<'info>,
    #[account(mut)]
    pub vault: UncheckedAccount<'info>,
}

#[program(profile = "tiny")]
mod upgrades {
    use super::*;

    #[instruction(4)]
    pub fn upgrade(ctx: Ctx<Upgrade>) -> ProgramResult {
        let account = ctx.accounts.vault.as_account();
        let signer = ctx.accounts.authority.as_account();
        Second::migrate_from::<Vault, 1>(account, signer, ctx.program_id(), |old| {
            Ok(Extended { balance: old.balance, deposits: old.deposits, tier: 1 })
        })
    }
}
```

1. For a new account, use the normal seeded initializer and call
   `First::adopt(account, signer, pid, bump)?` in the same instruction
   after releasing the initialization borrow. Use the executing program
   ID. For an existing account, first confirm the writer from the deployed
   program history. The original six-bit tag cannot reconstruct a missing
   fingerprint. If two writers could own these bytes, stop and resolve
   their provenance before exposing adoption.
2. Adoption checks the old layout and stored key, ownership, signature,
   writable access, the write policy, the PDA including curve rejection
   and any retained or canonical bump requirement. Later revisions require
   the full prior ID and the next revision, the same fixed seed and the
   same canonicality policy. A failed transform or field rule leaves the
   old account intact. Keep transforms free of other writes and CPI.
3. Use `Second::read` and `Second::update` after migration. Reads borrow
   the body in place. Writes stage one body on the stack and check field
   rules before committing. Allow a whole-account write in strict contexts.
   Both paths require the signer and repeat the PDA hash. The [compiled
   example](../audit/signer-tail-2026-12-16/generated.rs) shows the account
   bindings, deposit CPI and both changes. The [complete vault](../audit/signer-tail-2026-12-16/vault.rs) also initializes new accounts, withdraws and closes.

The allocation is fixed. The first 39 bytes in this example hold the
body and a zero-filled reserve. Bytes 39 through 46 store the body
layout ID, byte 47 stores the nonzero bump and byte 48 stores
`0xc0 | revision`. Revisions run from 1 through 62. The 16-byte body
can grow by 23 bytes. A source with `keep_bump` frees 24 bytes.
The regular header and epoch migration APIs continue to refuse `tag0`.

For off-chain Rust readers use `Second::decode(&data)` and check the
owner and PDA separately. The type parameter describes the body.
`Extended::LEN` and its generated clients describe the ordinary stored-key
account. They do not describe `Second`. The CLI, automatic layout lock
and generated client decoders do not infer this wrapper from an
`UncheckedAccount` binding. Keep the revision and the actual allocation
with the client schema. [Measurements and compatibility checks](../audit/signer-tail-2026-12-16/README.md)

#### Adding fields to a headerless account

Mark a field once with `#[since(N)]` when revision `N` adds it. Repeating
the attribute is an error, even when the numbers agree. Choose a field name
that is unique and does not hide a method on the held account.
The fields and seeds the first revision wrote stay where they are. Later
fields go between the stored seeds and the final tag, so the tag is the
last byte at every length. The length of an account says which revision
wrote it. Nothing else is stored and no instruction migrates anything.

```rust
#[account(tag0, seeds = [SEED, authority: Address], any_bump)]
pub struct Vault {
    pub balance: u64,
    pub deposits: u64,
    /// The tier the vault has reached.
    #[since(2)]
    pub tier: u8,
    /// The most one withdrawal may take. Zero is no limit.
    #[since(3)]
    pub limit: u64,
}
```

This vault is 49 bytes at revision 1, 50 at revision 2 and 58 at
revision 3. The program takes those three lengths and no other. `init`
creates the newest one. `Vault::LEN` stays 49 and `Vault::NEWEST_LEN`
is 58.

A marked field is not a member of the struct, because a 49-byte account
has no byte for it. It is a method on the held account:

```rust
vault.tier()                          // 0 on an account an older revision wrote
vault.set_tier(3)?                    // AccountDataTooSmall on such an account
vault.set_tier_paid_by(3, authority)? // grows it to the newest revision first
```

The getters come from `VaultLater`, which `State` and `StateMut` both
implement. The setters come from `VaultLaterMut`, on `StateMut` only.
The macro declares both next to the layout.

A paid setter grows an older account to the newest revision first. The
payer must be a writable signer owned by the System Program with no
account data. It pays the rent of the added bytes, and the tag moves
to the new last byte. To pay from an account the program owns, call
`vault.grow_paid_by(Vault::NEWEST_LEN, treasury)?` and then the plain
setter. A program that moves lamports into the account anyway can grow
it on that same transfer:

```rust
vault.receive_system_transfer_growing(authority, amount, Vault::NEWEST_LEN)?;
vault.set_tier(1)?;
```

The macro holds four rules. Marked fields come after every field of the
first revision. Revisions count up from 2 in declaration order with no
gap. The layout is `tag0` with `seeds = [..]` and no `seed_pair`, or a
managed layout that gets that form. A marked field is a native integer
or a `bool`, with doc comments and no other attribute. A `keep_bump`
layout keeps its bump where the first revision put it.

A revision only adds fields. A widened, renamed or removed field is a
different layout, and the upgrades below cover it. Adding a field does
not change the layout ID, so `layout_lock` still passes. The lock
compares the first revision only: it does not catch a later field that
changed or went away, so keep each one as it was deployed.

`#[account(realloc = ..)]` on such a layout fails to build, because a
resize leaves the tag where it was. Grow with a paid setter or
`grow_paid_by`. `receive_system_transfer_growing` takes a System account
that signs, as `receive_system_transfer` does.

`State`, `StateMut`, `HopperAccount`, the layout's descriptor and
`seeds()` take every revision. Generated clients, Codama, the manager
and the CLI do not know later revisions yet. They decode an account of
the first revision and refuse a longer one, which includes every account
`init` creates.

#### Keeping every stored key

Use `hopper::migration::Revision<Grant, Terms>` when the program still
needs the original keys. Keep the managed version-one declaration and
declare the new fixed body with `#[account(version = 2)]`. Leave the
seeds on the original declaration. The new body must be at least eight
bytes smaller than the original body.

The [grant program](../audit/managed-revision-2026-12-17/grant.rs) stores
issued, paid and remaining amounts. Its upgrade checks that subtracting
paid from issued gives exactly the stored remainder. Only then can the
program replace that field with the full new layout ID. The grant stays
at its original address and both keys remain readable.

1. Call `migrate_from_origin` with the account, program ID, creation bump
   and a conversion that returns the new body. Check who can authorize
   the change in your instruction.
2. Use `read` or `update` with the same bump. Hopper checks ownership,
   the full creation address, current ID, version and field rules.
   The grant requires an admin signature for writes. Reads need only
   the grant account and the bump.
3. For version three, keep the same origin type and call
   `Revision::<Grant, Settled>::migrate_from::<Terms>`. Versions advance
   one at a time through 63. Every body must fit before the ID.

Switch snapshot readers to `Revision::decode` for the new format.
It checks the bytes. The on-chain methods also check the owner and PDA.
The original client decoder remains specific to version one.

A replacement body has no header inside its original account. The
managed import can choose an 11-byte header for a standalone copy
without changing the fingerprint already stored in a revision. Generated
readers handle this distinction. For manual inspection, use
`Revision::<Grant, Terms>::LAYOUT_ID` (`WIDE_LAYOUT_ID` for a wide seed pair)
or `CURRENT.layout_id()` for a shared record. `Terms::LAYOUT_ID` describes
the standalone account.

Before upgrading, compare the projected ID with a saved account. If you
wrote revisions using the interim build that included the 11-byte header
in the fingerprint, pin `header11` explicitly on the replacement declaration
and confirm the saved ID. A reader accepts exactly one ID for that revision.

#### When every value bit is in use

A counter can need all 64 bits of its value. If its original address
depends on the layout ID, a fixed word, a signer and a leading stored
bump, it can use [a shared revision](../audit/shared-revision-2026-12-17/counter.rs).
This works for the address-bound counter and the corresponding managed
declaration. An unbound legacy PDA is ineligible.

Keep the version-one declaration. Declare the replacement body with
`#[account(version = 2)]` and give it up to eight bytes for a nine-byte
account. The runtime manages the leading byte. The example changes a
count into a remaining allowance while preserving every possible value.

```rust
use hopper::migration::SharedRevision;

const CURRENT: SharedRevision<Counter, Limit> =
    SharedRevision::new(PROGRAM, b"counter");
```

1. Use the deployed program ID and the original seed word. Authorize a
   registration instruction and call `CURRENT.register` with the program
   ID, the writable account at `CURRENT.address()` and the paying signer.
   Include the System Program. This creates one eight-byte PDA shared by
   all instances of this origin and revision. Keep it for the lifetime
   of those accounts. Never allow it to be rewritten or closed.
2. Pass that record read-only on each access. Call `CURRENT.open` once
   per instruction. The returned value can serve several counters.
   Its `migrate_from_origin` method takes the original account, its signer
   and a conversion. Call `read` and `update` on the same view afterwards.
   Each operation verifies the original PDA and signer.
3. To advance again, register the next ID and call `migrate_from` with
   the previous open revision. Advance one version at a time through 63.
   Each additional revision has its own record.

Declare the record role once for generated instructions. If your program
already exports a manifest, add the `revisions` line to that declaration.

```rust
hopper::program_manifest! {
    program = counter_program,
    revisions = [record = CURRENT],
}
```

Use a required `UncheckedAccount` named `record` wherever this version is
needed. Mark it `#[account(mut)]` only on registration. The manifest binds
that name across the program. For a transition between two registered
versions, give each its own name, for example
`revisions = [previous = PREVIOUS, record = CURRENT]`. The
[two-version example](../tests/revision_clients.rs) builds an upgrade from
the authority and counter alone.

Regenerate from the exported manifest after changing a binding.

```sh
hopper client gen --rust @hopper.manifest.json > client.rs
hopper client gen --kit @hopper.manifest.json > client.ts
```

The SDK and generated builders fill the keys in instruction order. In Go, leave
the record fields at their zero values. In Python, omit them from
`account_metas`. Export refuses unknown roles, signers, optional slots
and conflicting addresses. The fixed addresses are client metadata
outside the release commitment. Always call `register` or `open` to check
the supplied record on chain.

The first byte now encodes the original bump and revision together.
The instance alone cannot identify its layout. Regenerate the client from
the trusted release manifest. For the role named `record`, fetch the
instance and the generated record address in one `getMultipleAccounts`
request. Give both snapshots the response context slot. Each snapshot
contains `address`, `owner`, raw `data` and `slot`. The second argument is
the original authority's public key.

| Client | Record address | Read the new body |
|---|---|---|
| Rust | `RECORD_REVISION_ADDRESS` | `decode_record_revision(instance, &authority, record)` |
| Python | `RECORD_REVISION_ADDRESS` | `decode_record_revision(instance, authority, record)` |
| Go | `RecordRevisionAddress()` | `DecodeRecordRevision(instance, authority, record)` |
| C | `hopper_record_revision_address()` | `hopper_decode_record_revision(instance, authority, record, &out)` |
| Kotlin | `recordRevisionAddress()` | `decodeRecordRevision(instance, authority, record)` |
| TypeScript with web3.js | `recordRevisionAddress()` | `decodeRecordRevision(instance, authority, record)` |
| TypeScript with Kit | `recordRevisionAddress()` | `await decodeRecordRevision(instance, authority, record)` |

With Kit, keep the slot returned by the RPC call. Both TypeScript clients
require a nonnegative `bigint` that fits in 64 bits. For web3.js, check
`Number.isSafeInteger(context.slot)` before using `BigInt(context.slot)`.
Python takes an integer. Matching missing or negative slots are invalid.

```ts
import { getBase64Encoder, type Address, type Rpc, type SolanaRpcApi } from "@solana/kit";
import { decodeRecordRevision, recordRevisionAddress } from "./client";

export async function readLimit(rpc: Rpc<SolanaRpcApi>, counter: Address, authority: Address) {
  const keys = [counter, recordRevisionAddress()] as const;
  const { context, value } = await rpc.getMultipleAccounts(keys, { encoding: "base64" }).send();
  function snapshot(i: 0 | 1) {
    const account = value[i];
    if (!account) throw new Error("missing revision account");
    return {
      address: keys[i], owner: account.owner, slot: context.slot,
      data: Uint8Array.from(getBase64Encoder().encode(account.data[0])),
    };
  }
  return decodeRecordRevision(snapshot(0), authority, snapshot(1));
}
```

The readers compare the slots and both owners, check the fixed record
address and its entire eight-byte ID, recover the actual creation bump
and verify the instance PDA. They check the length and unused bytes
before returning fields. They accept bump zero and other noncanonical
creation bumps. The caller still needs a trusted RPC source. A matching
slot cannot prove freshness or a signature.

Use the generated readers for fixed scalar fields and byte arrays with
exact integer bounds. They refuse opaque fields and rules the manifest
cannot express exactly. For a custom predicate, use the program's Rust
`CURRENT.decode` with two `RevisionSnapshot` values from the same
response. That API takes address, owner and data. The caller checks
the slot. Keep using the original decoder for unmigrated instances.

See [costs and failure cases](../audit/revision-snapshots-2026-12-17/README.md)
before choosing this path for a small group of accounts.

#### Checking an upgrade

A replacement can reuse the exact length and six tag bits of a layout
that disappeared from the source. In the [vault replay](../audit/layout-lock-2026-12-16/README.md)
a field rename preserved the final byte, the address and the length.
Both compiled readers accepted the account.

Export the manifest from the deployed source with
`hopper compile --emit manifest --package my-program --out deploy/live.json`.
Use a reviewed copy of the manifest that covers every live account type.
Include both rows for each seed pair, for example `Bid` and `BidWide`.
Keep the file in the program crate and point the new build at it.

```rust
#[program(layout_lock = "deploy/live.json")]
mod vault_program {
    // Keep the handlers for live account types here.
}
```

The path starts at the program crate's Cargo.toml. Cargo rebuilds when
the file changes. The compiler looks for each saved layout in the typed
contexts, including nested contexts and choices. It compares all eight
ID bytes, size, discriminator, version, header form and final tag. For a
bound layout it also checks the entire first seed from the local PDA
recipes. Adding a distinct type is allowed. Keep each older type in use
until its accounts have been migrated.

Export the candidate to a separate file and run
[`hopper schema validate candidate.json --against deploy/live.json`](CLI_REFERENCE.md#checking-live-layouts)
to compare the program name, field descriptions and resolved types too.
Review later seeds and manual loads separately. Neither check can
recover a declaration left out of the saved file. The lock runs at
compile time. Use `tag9` when each account must carry its full ID.

Tools read the form from the manifest, which marks such a layout with
`"headerLen": 0` and its `finalTag`. Generated clients hold an account
to its exact length and its final tag. `hopper manager accounts list`
filters on the size and the tag, and `hopper manager decode` reads the
fields from byte zero. The Codama IDL tells these accounts by size and
by the constant in the last byte. The Anchor IDL lists them as types,
since Anchor names an account by its first bytes and these have none.

### Pair a number with an immutable value

Use `seed_pair` when a final `u64` PDA seed and a second `u64` are known
at creation and stay fixed. The account declaration names the second
value. Leave both words out of the mutable struct.

```rust
#[account(tag9, seeds = [b"bid", market: Address, number: u64], seed_pair = price)]
pub struct Bid {
    pub filled: u8,
}
```

In an accounts context with `#[instruction(price: u64, bump: u8)]`,
a signer called `payer`, a typed `market` holding a `u64` field called
`next_bid` and the System Program, declare the new account as follows.

```rust
#[account(
    init, payer = payer,
    seeds = [b"bid", market, market.next_bid],
    seed_pair = price, bump = bump
)]
pub bid: StateMut<'info, Bid>,
```

The field expression copies the existing account's wire bytes through
a checked borrow before creation. The source must be a required typed
account available at bind. A field seed occupies 1 to 32 bytes. The paired
seed must occupy eight. The signer takes all eight little-endian number
bytes even if the number fits in two. `price` never signs. Later generated
CPI signers use the saved number, so advancing `market.next_bid` is safe.

| Stored words | Pair before the fixed seeds | Rust wire description |
|---|---:|---|
| Number ≤ 65,535 and price ≤ 4,294,967,295 | 6 bytes, u16 then u32 | `Bid::LAYOUT_MANIFEST` |
| Either larger | 16 bytes, u64 then u64 | `BidWide::LAYOUT_MANIFEST` |

The number and price use little-endian order. The fixed seed block
follows the pair. Its offset advances by ten bytes in the wide form.
The nonzero bump always occupies the last byte. Truncating and growing
the account with zeros erases the bump and fails validation. Read the
fixed block with `bid.seeds()?` and the two words with
`let pair = bid.seed_pair()?;`. Both `pair.seed` and `pair.value` are
`u64`. Both words stay outside the mutable overlay and tail. A paired
account has no spare tail and cannot be resized through the typed API.

Let `init` infer space. `Bid::LEN` is the short size and `BidWide::LEN`
is the wide size. Export both manifests to clients, check owner and
exact length, and match the complete fingerprint before decoding. A
Rust reader can use `hopper::hopper_runtime::layout::read_seed_pair::<Bid>(&data)`
after checking the owner. Derive the PDA using the number widened to
eight bytes for either format.

This is an opt-in wire change. Keep the old declaration for live accounts
until an explicit migration verifies their original identity and seeds.
A migration that copies only the fixed seed block cannot carry a pair.
[Example and boundary tests](../audit/account-tail-2026-12-15/README.md)

## Framework Shape

```rust
use hopper::prelude::*;

#[account(discriminator = 1)]
pub struct Counter {
    pub authority: Address,
    pub value: u64,
}

#[derive(Accounts)]
pub struct Increment<'info> {
    #[account(has_one = authority)]
    pub counter: StateMut<'info, Counter>,
    pub authority: Signer<'info>,
}

#[program(profile = "tiny")]
mod counter_program {
    use super::*;

    #[instruction(0)]
    pub fn increment(ctx: Ctx<Increment>) -> ProgramResult {
        ctx.accounts.counter.value.checked_add_assign(1)
    }
}
```

That is the canonical Hopper application model:

- `#[account]` declares account state.
- `#[derive(Accounts)]` declares account roles and constraints.
- `#[program]` declares instruction handlers.
- `Ctx<T>` gives wrapper-backed `ctx.accounts.*` access in handlers.
- `require!`, `require_keys_eq!`, and `ProgramError` keep handler checks clear.

The compiled code still uses Hopper's zero-copy runtime. The author does not
need to name headers, fingerprints, segment maps, or manifests to write a normal
program.

`Counter` is a plain struct. The state macro gives it what an account read in
place needs: `#[repr(C)]`, `Clone` and `Copy`, and an alignment-1 wire type
for each native integer and `bool`. `value: u64` is stored as `WireU64`,
which you read with `get()`, write with `set()` and change with
`checked_add_assign`, `checked_sub_assign` and `checked_mul_assign`. A struct
that writes its own `#[repr(C)]` is taken as written, and both spellings have
the same fingerprint.

A `no_std` program crate starts with two lines:

```rust
#![cfg_attr(target_os = "solana", no_std)]
hopper::nostd_runtime!();
```

The second is the allocator that refuses allocations and the panic handler,
compiled for the chain target only. A program that allocates writes
`hopper::default_allocator!()` and `hopper::nostd_panic_handler!()` instead.

## Account Access

Prefer wrapper-backed `ctx.accounts.*` access. A field declared
`State<'info, T>` or `StateMut<'info, T>` is validated once and held until the
instruction ends, so its fields are read and written in place:

```rust
ctx.accounts.counter.value.checked_add_assign(1)?;
```

While an account is held nothing else can borrow, close, or resize it. The
hold itself can do all three: name the account in a CPI, change its length
and close it.

In a `profile = "tiny"` program, do not count on dropping the field to give
the account back. On chain nothing reads an account's borrow state after the
program returns, so a hold the entrypoint took is left in place, and the
program spends nothing on it at the end of a handler or on the way to a
refusal. To use the account another way before then, call `release()`.
A handler that calls `release`, `resize` or `resize_paid_by`, or never
names its context, keeps holds that a drop gives back, and so does a field
with `realloc` or `close`: there the compiler already removed the cost.
[What that saves](../audit/scoped-holds-2026-12-13/README.md)

The usual CPI names it read-only: a PDA that signs. Write the seeds once,
on the field, and `sign_as_<field>` builds the signer from them:

```rust
#[account(seeds = [b"vault", owner.address().as_array()], bump = stored)]
pub vault: StateMut<'info, Vault>,
```

```rust
ctx.sign_as_vault(|vault, state, signers| {
    TransferChecked { from, mint, to, authority: vault, amount: state.owed.get(), decimals }
        .invoke_signed(signers)
})?;
```

The closure gets the account to put in the CPI, the state to read from, and
the signer array. The account stays held: for the length of the closure a CPI
may name it read-only and nothing else can borrow it.
`ctx.accounts.vault.lend(|vault, state| ..)` is the same loan without the
signer. A PDA field that is not held gets `ctx.sign_as_<field>(|signers| ..)`.

A CPI that names it writable, such as the System Program crediting it:

```rust
ctx.accounts.vault.lend_mut(|vault| {
    hopper::system::Transfer { from: payer, to: vault, lamports }.invoke()
})?;
```

`lend_mut` releases the account for the call, then holds it again and checks
that it is still the same layout under the same owner. If it is not, or if a
borrow of it outlived the closure, the transaction is aborted on the spot.

Closing: `#[account(close = recipient)]` on a `StateMut` field closes the
account and pays its lamports to the recipient after the handler returns
`Ok`. There is nothing to call from the handler.

Creating: `init` on a `StateMut` field creates the account when the context
binds and then holds it. The handler writes the first values straight into
it:

```rust
#[account(init, payer = admin, seeds = [TREASURY, admin], bump = bump)]
pub treasury: StateMut<'info, Treasury>,
```

```rust
let treasury = &mut ctx.accounts.treasury;
treasury.threshold = threshold;
treasury.guardian = guardian;
```

The account is created before anything is held. So a seed of it can read
another account of the context, even one that is a `StateMut` field itself.
`init_if_needed` works the same way: an account that already holds data is
checked as the layout and held, and an empty one is created first.

Declare the field `InitAccount<'info, T>` when the handler writes nothing to
the new account. The System Program zero-fills it, and an account nobody
writes needs no hold.

Growing: a held account changes length through its hold. `resize_paid_by`
settles the rent with a payer and the account stays held, so the handler
keeps writing where it was:

```rust
let keeper = ctx.accounts.keeper.as_account();
let tally = &mut ctx.accounts.tally;
let at = tally.marks.get() as usize;
if at == tally.tail_as::<WireU64>().len() {
    tally.resize_paid_by(Tally::space_for(at + 1), keeper)?;
}
let Some(slot) = tally.tail_as_mut::<WireU64>().get_mut(at) else {
    return Err(ProgramError::AccountDataTooSmall);
};
*slot = WireU64::new(value);
tally.marks.checked_add_assign(1)?;
```

`resize_paid_by` asks the payer only for what the account is short of
at its new length. That is right for an account that holds its rent and
nothing else. An account whose lamports the program counts as a balance
grows with `grow_paid_by(new_len, payer)`: the payer sends the rent of
the bytes added, whatever the account holds, so the balance is never
spent on rent.

An account with no header is loaded at the lengths of its revisions and
no other. `resize` and `resize_paid_by` return `InvalidRealloc` for it,
because at any other length no instruction would take the account
again. `grow_paid_by` takes it to the length of a later revision and
refuses every other length. See
[adding fields to a headerless account](#adding-fields-to-a-headerless-account).

The mark goes in through `get_mut` and not `[at]`, because
[an index costs more than it looks](#what-an-index-costs).

`Tally::space_for(n)` is the program's own function: the layout's length plus
`n` marks of eight bytes. Account data does not move when it grows, so the fields you read before the
resize are the fields you write after it. Growing takes the missing rent
from the payer: a System transfer when the payer is a wallet, which needs
the System program among the accounts, and a direct debit when the program
owns the payer. Shrinking sends back the rent of the bytes dropped and
leaves any other lamports the account holds alone. New bytes are zero.
`resize` changes the length and moves no lamports. A length that would cut
into the layout is `InvalidRealloc`.

`tail()` and `tail_mut()` are the bytes after the layout. `tail_as::<T>()`
and `tail_as_mut::<T>()` are the same bytes as whole values of one type,
with any odd bytes at the end left out.

When the new length follows from an argument, put it on the field. The
context sets it when it binds, before it takes the hold:

```rust
#[derive(Accounts)]
#[instruction(room: u16)]
pub struct Reserve<'info> {
    #[account(mut)]
    pub keeper: Signer<'info>,

    #[account(
        seeds = [TALLY, keeper],
        realloc = Tally::space_for(room as usize),
        realloc_payer = keeper,
        realloc_zero = true,
    )]
    pub tally: StateMut<'info, Tally>,

    pub system_program: Program<'info, System>,
}
```

Asked for less room, the same `realloc` gives it back. The rent the dropped
bytes needed goes to the `realloc_payer`, which has to be writable and does
not have to sign for it. So the refund goes to whichever account the context
accepts in that field: declare it a `Signer`, or tie it to the account with
a seed or `has_one`, when anyone can call the instruction. The refund is the
difference between the two rent
minimums and never more than the account holds above the new one, so a
deposit the account holds stays in it. Anchor's `realloc` sends the payer
everything above the new minimum
([source](https://github.com/otter-sec/anchor/blob/0856c92120da353094266f6567a18c7c433e3ae1/lang/syn/src/codegen/accounts/constraints.rs#L518-L522)).

A write that grows the account costs 1,531 compute units held and 1,599
with the account borrowed per access. With room already there it is 122
against 153. Giving back room for 24 marks at bind costs 378. The program
and the numbers are in
[`bench/held-growth`](../bench/held-growth/README.md).

An account the instruction migrates is declared `Account<'info, T>` and
borrowed per use; each borrow validates the current layout and ends when
the guard is dropped:

```rust
let mut counter = ctx.accounts.counter.get_mut()?;
counter.value.checked_add_assign(1)?;
```

For wrapper-shaped contexts, the framework surface also exposes:

```rust
State<'info, T>
StateMut<'info, T>
Account<'info, T>
InitAccount<'info, T>
Signer<'info>
Program<'info, P>
UncheckedAccount
OneOf<Choice<'info>>
```

Keep handlers boring: validate authority, load typed state, mutate, return.

Two direct mutable roles in one context (`from` and `to`, an offer and
its vault) are two different accounts by contract. The binder checks
their loader-record identity before running the field validators. An
undeclared alias is refused with `ERR_ALIASED_MUTABLE_ACCOUNTS`
(`Custom(0xB002)`). Optional mutable roles participate when present.
Omitted trailing slots and program-id fillers do not count as aliases;
the presence check for a pair runs only if the identity check fails.
When one account legitimately plays two roles, declare it with
`dup = other_field` on the second field. That pair is left out of the
distinctness check and must alias when the declared duplicate is present.

Two roles pinned to different compile-time addresses need no independent
alias comparison. This applies to absolute `::hopper::address!("..")`
literals and canonical PDAs with literal seeds and a constant seed program.
The compiler compares the derived address values, not the seed spelling.
The individual field validators still check their addresses, so a
duplicate passed to statically disjoint roles fails an address constraint
instead of the alias guard. Equal fixed addresses retain the alias guard.
Other expressions keep the runtime check.

Two roles typed with different layouts need no comparison either.
`Account<'info, Vault>` and `Account<'info, Ledger>` each run a header
check that admits one discriminator, version and layout id. No account
passes both, so the binder emits nothing for the pair. One account passed
for both fails the header check of the role it is not, with
`InvalidAccountData`. The compiler compares the layout identities, not the
type names, so a type alias of `Vault` next to `Vault` keeps the guard.
A role that is created, zeroed or migrated while the context binds keeps
it too: its bytes are not yet what its type says. So does a hand-written
`LayoutContract`, unless it keeps the default `validate_header` and says
so with `const HEADER_IDENTITY: bool = true`.

Composite contexts also check their cross-group mutable roles. Each
inner context checks its own pairs once. The outer binder rebases the
inner mutable roles and builds the remaining cross-group pairs during
const evaluation. A pair proved disjoint by fixed addresses or by
distinct layouts is not included in that table, and a declared duplicate
is still allowed.
Optional roles are checked only when present. This includes whole-account
`mut`, mutable segments, growable tails and epoch-migration roles.

A composite with no unresolved cross-group pairs emits no cross-group
alias comparisons. The existing single-level composite restriction
still applies; this does not make nested composite containers embeddable.

### What a role makes writable

A payer is debited and a recipient is credited, so both are written. The
attribute that names the role says so already, and the field does not have
to say `mut`:

```rust
#[derive(Accounts)]
pub struct TakeBack<'info> {
    pub guest: Signer<'info>,
    #[account(has_one = guest, close = guest)]
    pub ticket: StateMut<'info, Ticket>,
}
```

The ticket closes into the guest's account, so the guest signs and is
written: in the manifest, in every generated client and in `TakeBackKeys`.
The roles that do this:

- `payer = x` on an `init` or `init_if_needed` field, and `realloc_payer = x`
- `close = x` and `sweep = x`
- the payer of a `metadata::` or `master_edition::` creation, and the mint
  of a `master_edition::` one

`#[account(mut)]` on the field is still allowed, and adds what `mut` always
adds. The flag is tested when the context binds, the field joins the
duplicate guard between mutable roles, and under `strict_writes` its bytes
are granted too. Without it a recipient is still tested at bind, by the
`close` or `sweep` that names it, and a read-only payer is refused at the
call that debits it.

Before this the row said read-only unless the field also said `mut`, and
the program's own builder wrote an instruction the program then refused.
`tests/roles_decide_flags.rs` runs a creation, a growth, a close and a
sweep written with no `mut` at all, each built by the program's own
builder.

## Rules Between Accounts

`has_one = keeper` says a field of the layout holds another account's
address. Anything else is a `constraint`:

```rust
#[derive(Accounts)]
#[instruction(toll: u64)]
pub struct Pass<'info> {
    pub keeper: Signer<'info>,

    #[account(
        mut,
        constraint = purse.lamports() >= toll @ CanalError::CannotPayTheToll,
        constraint = purse.address() != &till.load::<Till>()?.keeper @ CanalError::TheKeeperPays,
    )]
    pub purse: UncheckedAccount<'info>,

    pub till: StateMut<'info, Till>,
}
```

The expression is Rust and has to come out `true`. A field name in it is
that account: the field the rule is written on or any other field of the
context, declared before it or after. It is the account as the runtime
passed it, before any wrapper, so it answers `address()`, `lamports()`,
`owned_by(..)` and `is_signer()` whatever the field's type. A layout is
read through it with `load::<T>()?`, and the borrow ends with the
expression. An instruction argument goes by its own name.

The rules run when the context binds, in the order they are written, after
the field's other checks. `@ Error` names what a broken rule returns.
Without it the error is `Custom(0xC000 | n)`, where `n` is the field's
place in the context.

A seed list reads names the same way. In both, a name after a `.` is a
member of something else and is left alone: `.keeper` above is the till's
field, not the `keeper` account.

## One Slot, Several Account Types

A context field has one type. Most of the time that is right. Sometimes the
instruction is the same whichever account shows up: a delivery into either
of two store layouts, an approval that is a wallet's signature or an account
the program owns, a position that is open or not created yet. With fixed
types you ship one instruction per pairing, or you declare the field
`UncheckedAccount` and sort it out in the handler.

`OneOf` lets the field say it. Write an enum whose variants each hold one
account wrapper, and type the field with it:

```rust
/// Where a delivery goes.
#[derive(OneOf)]
pub enum Store<'info> {
    Silo(StateMut<'info, Silo>),
    Loft(StateMut<'info, Loft>),
}

/// Who lets a delivery in.
#[derive(OneOf)]
pub enum Approval<'info> {
    /// The keeper's own wallet. It signs.
    Warden(Signer<'info>),
    /// The growers' council, an account of this program.
    Council(State<'info, Council>),
}

#[derive(Accounts)]
pub struct Deliver<'info> {
    pub approval: OneOf<Approval<'info>>,

    #[account(mut)]
    pub store: OneOf<Store<'info>>,
}

#[instruction(0)]
pub fn deliver(ctx: Ctx<Deliver>, sacks: u64) -> ProgramResult {
    let approved_by = ctx.accounts.approval.address();
    match &mut ctx.accounts.store {
        Store::Silo(silo) => {
            require_keys_eq!(silo.keeper, *approved_by, ProgramError::IncorrectAuthority);
            silo.sacks.checked_add_assign(sacks)
        }
        Store::Loft(loft) => {
            require_keys_eq!(loft.keeper, *approved_by, ProgramError::IncorrectAuthority);
            loft.deliveries.checked_add_assign(1)?;
            loft.sacks.checked_add_assign(sacks)
        }
    }
}
```

One instruction takes all four pairings. The handler gets the wrapper each
variant names: a `StateMut` it writes through, a `Signer`, a held `State`.
`address()` and `account()` work on the choice without a match.

A variant is the wrapper a field of that type would be, and it makes the
checks that field would make. The variants do not have to be layouts of one
program, or layouts at all. `Signer`, `SystemAccount`, `UncheckedAccount`,
`Account`, `State`, `StateMut`, `InterfaceAccount`, `ExternalAccount`,
`Program` and `Interface` can each be one. So the role of the slot varies,
not just the bytes behind it. An enum holds up to 16 variants.

How the account is sorted:

- The variants are tried in the order they are written. The first one that
  admits the account binds.
- What admits an account is what it is: its owner and header for a layout,
  the signer flag for a `Signer`, the System program as owner for a
  `SystemAccount`. A `StateMut` also wants the account writable and not
  borrowed.
- Once a variant admits the account, its layout's `#[check]` rules decide.
  A council with two seats is refused with the council's own error. It is
  not passed on to the next variant.
- When no variant admits the account, the error is the last variant's.
- An account that is already borrowed is refused. It is never taken for a
  miss.

The program decides the variant. The caller cannot pick one: a loft passed
where the caller says silo binds as the loft it is.

Two mistakes are compile errors. `UncheckedAccount` admits every account, so
a variant after it could never bind, and it has to be last. And a choice
with a `StateMut` variant has to sit on a field declared `#[account(mut)]`.

The caller's side knows the variants too. The derive writes a key enum
beside each choice, and the keys struct takes it:

```rust
let delivery = ix::deliver(
    &program_id,
    DeliverKeys {
        approval: ApprovalKey::Warden(wallet),
        store: StoreKey::Silo(silo),
    },
    12,
);
```

`ApprovalKey::Warden` marks the account a signer and `ApprovalKey::Council`
does not, so the flag is right without the caller thinking about it.

The field takes what holds for every variant: `mut`, `signer`, `address`,
`constraint`, and `seeds` with `bump` or `bump = <expression>`. A constraint
reads the account, not the variant: `slip.lamports() > 0`. The field can be
optional. What is written for one account type is refused on it with a
message that says why: `init`, `init_if_needed`, `zero`, `close`, `realloc`,
`sweep`, a migration, `has_one`, `owner`, `seeds::stored`, `dup`, segment
lists and the token constraints. Do those in the handler, in the variant
they belong to. A context with a choice field cannot be embedded in a
composite context yet.

Two things to know:

- A `SystemAccount` variant admits any account the System program owns. That
  is a wallet as well as an account nobody has created.
- The manifest carries one account row per field, with the flags the
  field declares and the variants beside them, each with whether it signs.
  A generated client asks which variant is passed when that decides who
  signs: `approvalAs: "Warden"` beside `approval`.
  [Every client has a form of it](CLIENT_GENERATION.md#a-choice-that-decides-who-signs).
  The Rust keys name the variant already. The Go client and the Anchor IDL
  do not carry it, and a caller there sets the signer flag itself.

The choice works by hand as well. `Store::choose(account, program_id)` binds
any account the handler has, and `Store::admit` makes the checks without
binding.

What it costs, on the granary in
[`bench/one-of`](../bench/one-of/README.md): a wallet delivering to its silo
is 102 compute units through the two choices, 82 with both types fixed and
91 sorted out by hand on `UncheckedAccount`. The council delivering to its
loft is 154, 125 and 130. That fixture builds a library next to the program,
which costs it link-time optimization. Built as a program alone
the same rows are 99, 81 and 90, and 150, 115 and 129. The hand-written form
is the cheapest way to take either account in every row. It holds nothing
and reads one discriminator byte. The choice keeps each account bound as its
wrapper, enforces the layout's rules for you and gives the caller typed
keys.

## The Same Accounts, Several Times

Some instructions take the same few accounts over and over. A payout to
each of several recipients. A route with a pool and two token accounts per
leg. A crank that settles as many positions as fit in the transaction. A
context field is one account, so the usual ways to write these are a field
per account for a fixed number, or `remaining_accounts` and a loop that
checks everything by hand.

An account group is the few accounts, written once:

```rust
/// One title of a run: the book, and the wallet its author is paid into.
#[derive(AccountGroup)]
pub struct Title<'info> {
    #[account(mut)]
    pub book: StateMut<'info, Book>,

    #[account(
        mut,
        distinct,
        constraint = book.author == *author.address() @ PressError::NotThisBooksAuthor,
    )]
    pub author: UncheckedAccount<'info>,
}
```

A context takes groups after its own accounts, in one of three forms.

A fixed number is an array: `pub titles: [Title<'info>; 3]`. All three are
bound before the handler runs. The handler loops over them or takes the
array apart: `let [first, second, third] = &mut ctx.accounts.titles;`.

However many the transaction brings, one at a time, is an `InTurn`, with the
most it takes:

```rust
#[derive(Accounts)]
pub struct RunInTurn<'info> {
    pub publisher: Signer<'info>,

    #[account(mut, has_one = publisher)]
    pub press: StateMut<'info, Press>,

    pub titles: InTurn<'info, Title<'info>, 6>,
}

#[instruction(4)]
pub fn pay_in_turn(ctx: Ctx<RunInTurn>, cap: u64) -> ProgramResult {
    let purse = ctx.accounts.press.as_account();
    let mut paid_out = 0u64;
    while let Some(mut title) = ctx.accounts.titles.next()? {
        let due = settle(&mut title.book, cap)?;
        transfer_lamports(purse, title.author.as_account(), due)?;
        paid_out += due;
    }
    close_run(&mut ctx.accounts.press, paid_out)
}
```

`next()` binds the next title and makes every check the group declares. The
title is dropped at the end of each turn of the loop, which lets go of its
book before the next one is bound. `next()` gives `None` when the
transaction has no more, and `remaining()` says how many are left.

When the handler needs every group at once, the field is a `Rest`:

```rust
#[derive(Accounts)]
pub struct Run<'info> {
    pub publisher: Signer<'info>,

    #[account(mut, has_one = publisher)]
    pub press: StateMut<'info, Press>,

    pub titles: Rest<Title<'info>, 6>,
}

#[instruction(0)]
pub fn pay(ctx: Ctx<Run>, cap: u64) -> ProgramResult {
    let purse = ctx.accounts.press.as_account();
    let mut paid_out = 0u64;
    for title in ctx.accounts.titles.iter_mut() {
        let due = settle(&mut title.book, cap)?;
        transfer_lamports(purse, title.author.as_account(), due)?;
        paid_out += due;
    }
    close_run(&mut ctx.accounts.press, paid_out)
}
```

`titles` reads as a slice of `Title`. Every title is bound before the
handler runs and held until it returns, the way a field of the context is.
The handler can read one title while it writes another, sort them, or go
over them twice. It pays for holding them, so reach for a `Rest` when the
handler needs that and for an `InTurn` when it deals with one group and
moves on.

A field of a group is the wrapper a context field of that type would be,
and it makes the checks that field would make. Any wrapper works, and so
does a `OneOf<..>`. `#[account(..)]` on a group field takes five things:

- `mut`: the account is written. A `StateMut` field has to say it, and
  leaving it off is a compile error.
- `signer`: the account signs. A `Signer` field already does.
- `address = <expr>`, with `@ error` if you want your own. A literal or a
  constant is one address for every group, and so is a `Program<'info, P>`
  field. A generated client
  [writes those](CLIENT_GENERATION.md#a-fixed-address-inside-an-account-group)
  and asks for the rest.
- `constraint = <expr>`, with `@ error`. It runs once the whole group is
  bound, and each name in it is the field as its wrapper. So
  `book.author` is the book's field, read through the hold, and
  `author.address()` is the wallet. No `load` in the rule.
- `distinct`: this account is in this field of one group only, and it is
  none of the accounts the context itself declares writable. Two titles
  cannot pay one wallet, and no title can pay the press.

What creates, closes or resizes an account, and what derives its address,
stays on a field of the context. A group field that asks for one of those
is refused with the list above.

How the accounts are taken:

- The groups come after the context's own accounts, in the order the
  fields are declared, a whole group at a time.
- An array wants every one of its groups. A transaction that is short is
  refused with `NotEnoughAccountKeys`.
- A `Rest` or an `InTurn` takes every account that is left. Accounts that
  do not make whole groups are refused with `NotEnoughAccountKeys`, and
  more groups than the bound with the too-many-accounts error. None at all
  is fine. Both are counted before the handler runs, for an `InTurn` too.
- `distinct` is compared before any group is bound, in all three forms. A
  transaction that breaks it is refused with `InvalidArgument`.
- Everything else is checked when a group binds: before the handler for an
  array or a `Rest`, at `next()` for an `InTurn`. A group the handler never
  takes is never checked.
- A held account cannot be in two groups of an array or a `Rest`, or in a
  group and in the context: the second hold is refused. In an `InTurn` the
  first hold is over by the time the second group binds, so a held account
  can come round again unless its field says `distinct`.
- An account that is not held may repeat unless its field says `distinct`.
  Route legs that share a token account depend on that.
- A group that fails lets go of every group bound before it.

So the group fields are a context's last fields, at most one of them is a
`Rest` or an `InTurn`, and that one is the last. A handler whose context
has one declares no remaining accounts, because there are none left. After
arrays alone, `remaining_accounts()` starts where the groups end. Each of
these is a compile error when you get it wrong.

The caller's side is generated too. The derive writes `TitleKeys`, an
address per field, and the context's keys take one for each group:

```rust
let run = ix::pay(
    &program_id,
    RunKeys {
        publisher,
        press,
        titles: [
            TitleKeys { book: first_book, author: first_author },
            TitleKeys { book: second_book, author: second_author },
        ]
        .into(),
    },
    cap,
);
```

An array field takes `[TitleKeys; 3]`. A `Rest` or an `InTurn` field takes
a `RestKeys`, from an array as above or from a slice with
`RestKeys::from_slice`, which fails when there are more groups than the
context takes. The signer and writable flags come from the group's fields.

The TypeScript clients take the same keys. The manifest says what each
group is, so the web3.js and Kit builders ask for it by its fields, next to
the context's own accounts:

```typescript
const run = createPayInstruction(
  { cap },
  {
    publisher,
    press,
    titles: [
      { book: firstBook, author: firstAuthor },
      { book: secondBook, author: secondAuthor },
    ],
  },
  programId,
);
```

A count the program would refuse is refused there, and each account goes
out with the flags its group declares.

The Rust, Kotlin, C and Python clients take the same groups, each in its
own terms. The Rust client has a `TitleKeys` struct and a field for it in
the instruction's accounts: `[TitleKeys; 3]` for an exact count and
`Vec<TitleKeys>` for a range.

```rust
let run = pay_ix(
    &program_id,
    &PayAccounts {
        publisher,
        press,
        titles: vec![
            TitleKeys { book: first_book, author: first_author },
            TitleKeys { book: second_book, author: second_author },
        ],
    },
    &PayArgs { cap },
)?;
```

Kotlin takes a `List<TitleKeys>`. C takes a pointer and a count, or an
array for an exact count, and its metas function says how many accounts
it wrote. Python has `account_metas(builder, accounts)`, which lays out a
call's accounts from the tables each builder carries. All four refuse a
count the program would refuse. Rust, Kotlin and Python take the remaining
accounts a handler leaves to the caller as a last argument. In C the
caller appends them, and two constants say how much room that takes.

Things to know:

- A context with groups declares every account of its own as a wrapper,
  and cannot be `strict_writes`, declare `lamports(..)` or nest a
  composite context. It cannot be nested in one either.
- An optional account in front of groups is always passed. An absent one
  is the program's own id, as it is in the middle of any context.
- A group's rules see the group. They do not see the instruction's
  arguments or the context's other accounts. Check those in the handler.
- The manifest has a row for each group field: the group's name, how many
  the context takes and the flags of each account. TypeScript, Rust,
  Kotlin, C, Python and Go use these rows to build the account list.
  With an Anchor IDL client, append the repeated accounts after the
  context's own, in order, with the flags the group declares.
- A `OneOf` field of a group is published with the flags the field
  declares and its variants. The program's own key marks a variant that
  signs, and a generated client asks for the variant in the group's keys
  when that decides who signs.

What it costs, on the press in
[`bench/account-groups`](../bench/account-groups/README.md), where a title
is a book and its author's wallet. Three titles are 408 compute units as
`[Title; 3]`, 414 with a field for each of the six accounts, 507 taken in
turn, 477 walked by hand over the remaining accounts and 644 as a `Rest`.
The array is the cheapest of the five: the count is known when the program
compiles, so there is no loop left to run. Taken in turn, a run of none to
six titles is 3 to 51 units over the hand-written loop, which makes the same
checks in one walk. A `Rest` is 47 to 266 over it. It binds every title,
hands them all to the handler and lets go of them at the end, and that is
three walks with the titles kept in memory between them. That fixture builds
a library next to the program, which costs it link-time optimization. Built
as a program alone the five are 409, 418, 507, 477 and 630.

## Seeds On The Account

A context field with `seeds = [..]` on a layout that marks a `#[bump]` field
checks a program-derived address by hashing the seeds with the stored bump.
That is one SHA-256 per instruction, 147 compute units for two seeds and a
bump before the code that sets the call up.

A layout can declare its seeds instead, and then an account of it carries
the proof with it:

```rust
pub const SEED: &[u8] = b"counter";

#[account(seeds = [SEED, authority: Address])]
pub struct Counter {
    pub count: u64,
}
```

`name: Type` in the list is a seed each account stores. Anything else is a
constant: a byte string or a `const` of type `&[u8]` or `&[u8; N]`. The list
holds up to 15 seeds and stores at least one. A stored seed is an
alignment-1 type of at most 32 bytes, such as `Address`, `[u8; N]` or a
native integer, which is stored as its wire type.

The stored seeds and the bump are not fields of the struct. The macro
generates `CounterSeeds { authority, bump }` and the account holds it right
after the layout's fields: header, `count`, `authority`, `bump`, 57 bytes.
Leave `discriminator` out. Every layout that declares seeds takes the same
reserved discriminator, `0x5D`, and they are told apart by their
fingerprints.

Create the account with `init` and the seed list:

```rust
#[derive(Accounts)]
#[instruction(bump: u8)]
pub struct Initialize<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    #[account(init, payer = authority, seeds = [SEED, authority], bump = bump)]
    pub counter: InitAccount<'info, Counter>,

    pub system_program: Program<'info, System>,
}
```

A seed that is just the name of an account in the context is that
account's address. `authority` here is short for
`authority.address().as_array()`, and it works in any seed list.

The context creates the account when it binds, so the handler has nothing
left to do for it:

```rust
#[program(profile = "tiny")]
mod counter_program {
    use super::*;

    #[instruction(0)]
    pub fn initialize(_ctx: Ctx<Initialize>, _bump: u8) -> ProgramResult {
        Ok(())
    }
}
```

The context declared `bump` with `#[instruction(bump: u8)]`, so it gets
the handler's first argument, and that is how `bump = bump` on the field
sees it. The arguments a context declares are the handler's leading ones,
with the same names. The underscore only says the handler body does not
read it: the argument is `bump` in the manifest and in your clients.
Creation checks that `bump` is the canonical bump, signs with the seeds,
and writes the authority and the bump into the account together with the
header. Your handler never sets them. An account that already holds data
is refused before the handler runs, with `AccountAlreadyInitialized`.

Every later instruction lists the same seeds and no `bump`:

```rust
#[derive(Accounts)]
pub struct Increment<'info> {
    pub authority: Signer<'info>,

    #[account(seeds = [SEED, authority])]
    pub counter: StateMut<'info, Counter>,
}
```

`seeds = [..]` with no `bump` checks the address with what the layout keeps.
This one stores its seeds, so they are compared. On a layout that marks a
`#[bump]` field instead, the seeds are hashed once with that byte.
`seeds::stored` and `bump = stored` say the same thing out loud and still
compile.

The field is checked in this order: the program owns the account, the first
16 bytes are `Counter`'s header, and the authority given equals the
authority stored. No hash runs. `ctx.sign_as_counter(..)` signs with the
stored bump.

Read the stored values with `seeds()`:

```rust
let created_for = ctx.accounts.counter.seeds()?.authority;
let bump = ctx.accounts.counter.seeds()?.bump;
```

On `State` and `StateMut` it returns a reference. On `Account` it returns a
guard, like `get()`. The error is `InvalidSeeds`, for an account whose seed
block was wiped. A later section says how that is caught.

#### A seed the context takes as it is

A member account stores the treasury it belongs to and the wallet it was
created for. An instruction that updates any member of a treasury knows the
treasury and does not care which wallet. Write `_` where that seed goes:

```rust
#[derive(Accounts)]
pub struct UpdateMember<'info> {
    pub admin: Signer<'info>,

    #[account(seeds = [TREASURY, admin])]
    pub treasury: State<'info, Treasury>,

    #[account(seeds = [MEMBER, treasury, _])]
    pub member: StateMut<'info, Member>,
}
```

The stored treasury is compared with the `treasury` account. The stored
wallet is compared with nothing. A member of another treasury is refused
with `InvalidSeeds` before the handler runs, so the handler does not write
`member.seeds()?.treasury == ..` itself.

`_` only works where the account stores its seeds. A hash needs every seed,
so a field checked with one cannot leave a seed out. Neither can `init`,
which stores them all. Both are compile errors that say so. A field with a
`_` in its list gets no `sign_as_<field>`, because a signer needs every
seed too.

#### Why a handler cannot change them

A mutable borrow of `Counter` covers `Counter`'s own fields. The seed block
starts where they end, so nothing you do with `&mut Counter` reaches it:
not a field assignment, not `*a = *b`, not a swap of two accounts' state.
`seeds()` hands out a shared reference and there is no mutable one. The
generated `new`, `set_fields` and `CounterFields` do not mention the seeds
either. A migration carries the block across itself. Your transform reads
the old fields and writes the new ones.

For the headered layout above, the bump is the
last byte of the layout, and it is never zero: `init` refuses to create an
account at bump 0. A shrink zeroes the bytes it cuts off, with `resize` and
with `resize_raw`, so an account shrunk below its layout and grown back has
a zero where the bump was, whatever happened to the seeds in between.
The address check and `seeds()` both return `InvalidSeeds` for a zero bump.
An account that lost its seeds stops working. It never gets read as an
account whose seeds are zeros.

For `tag0` with stored seeds, the final tag detects a cut followed by
zero-filled growth. With `keep_bump` the bump stays at its original
offset even when fields are appended. The tag moves to the last byte.
A missing tag fails before the bump check.

Writing raw bytes into the account through a mutable borrow of its data
can still write anything, as it can in any account. That is the only way
in.

#### One account per set of seeds

About half of the 256 bumps derive a valid address for a given set of
seeds. A creation that accepts any of them lets one authority create
several accounts that all store the same seeds.

So `init` with `bump = <expr>` on this layout checks the bump is the
canonical one: no higher bump derives an address. That costs nothing when
the bump is 255, which it is for half of all seed sets, and one hash and
one curve test for each higher bump otherwise, about 334 compute units
each. Bare `bump` searches for the canonical bump and needs no check.

If a layout does not need one account per set of seeds, say so on the
layout: `seeds = [..], any_bump`. Creation then takes whichever valid bump
it is given, which is what a hand-written Pinocchio program does. The
choice is part of the layout's fingerprint, so a layout either has one
account per set of seeds or does not, whichever context creates it. Bump 0
stays refused. You cannot migrate an `any_bump` layout into one without
it: the accounts it would carry over were never checked.

#### Nothing else passes for one

The headered `Counter` above checks ownership and an eight-byte
layout fingerprint. [Headerless layouts](#leave-the-header-out) use
different checks. A compact account is a different matter. It is one discriminator
byte and then whatever its handlers write, so with the right first byte it
could spell out a header and a set of seeds.

That first byte is why the discriminator is reserved. `0x5D` on a compact
layout or a `hopper_layout!` layout is a compile error, and the compact
initializers and loaders refuse it at run time for a hand-written layout.

If you deployed a compact account with `0x5D` before this, you cannot give
it another first byte. Build with the `legacy-disc-5d` feature. It hands
the byte back and turns off `seeds = [..]` on layouts for that program,
because the two cannot both be safe in one program.

Tools that tell account types apart by discriminator use more for these.
The upgrade gate pairs registry rows that carry `0x5D` by name and
fingerprint. The Anchor IDL names each of these layouts by its first twelve
header bytes, which end in the fingerprint, and `hopper schema validate`
and `hopper manager accounts list` match on the same bytes.

#### What is checked when the program compiles

- The field lists as many seeds as the layout declares.
- A seed that names an account or an instruction argument sits where the
  layout stores one.
- A constant written as a literal, such as `b"counter"`, has the bytes of
  the layout's constant at that position. A named constant such as `SEED`
  is checked the same way when the field writes `seeds::stored`. Without
  it the name could be any expression, so it is compared when the
  instruction runs, by a test of two constants that the compiler removes
  when they match and that refuses every call when they do not.
- `init` on a field of this layout lists the seeds. Without them the
  account would not be created at its address, and the build fails.
- A `zero` field cannot adopt the layout, and the layout has no
  `write_init_header` to call by hand. The low-level header writer that
  works for any layout refuses this one at run time.
- With `owner`, `owner_any`, `seeds::program` or on an optional account,
  `seeds = [..]` hashes with the stored bump instead of comparing. Each of
  those takes away the check that your program created the account, and
  `seeds::stored` written out there is refused, as it is on an untyped
  account.
- A `migrate(from = Old, ..)` into the layout needs `Old` to declare the
  same seeds, and to require the canonical bump if the new layout does.
- No field of the layout is named `bump`, `seeds` or `canonical_bump`. The
  seed block uses those names.

`init_if_needed` on an existing account still hashes, with the bump it is
given. Compact layouts cannot declare seeds: without the fingerprint there
is nothing to show where an account came from.

In the December 9 build, updating the canonical stored-seed
counter used 170 CU and a 57-byte account. Checking the address by hashing
used 335 CU and a 25-byte account. [Counter measurements](../audit/treasury-cu-2026-12-09/README.md)
[The compiled tests](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/bench/framework-comparison/verifier/tests/seeded_counter_sbf.rs)
run the refusals: another signer, every byte of the stored authority, another
owner, another layout's header, a key that signs in place of the derived
address, a bump below the canonical one, a second creation, creation at
bump 0, and an account cut off at each point inside its seeds.

### Creating with a quoted balance

`init` reads the Rent sysvar to know how many lamports the new account
needs. `rent = <expr>` takes the figure from your caller:

```rust
#[derive(Accounts)]
#[instruction(bump: u8, rent: u64)]
pub struct Initialize<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    #[account(init, payer = authority, seeds = [SEED, authority], bump = bump, rent = rent)]
    pub counter: InitAccount<'info, Counter>,

    pub system_program: Program<'info, System>,
}
```

The account is created holding `rent` lamports and no sysvar is read. On
the counter that saves 125 compute units.

The program does not compare the figure with the rent-exempt minimum. The
runtime does, when the transaction ends: a new account that holds some
lamports but fewer than the minimum fails the whole transaction. A figure
that is too high moves that many lamports from the payer, who signed the
instruction that says so. Zero is the one figure the runtime lets through,
because an account with no lamports is dropped instead of refused, after
your instruction has already succeeded. The generated helper returns
`AccountNotRentExempt` for zero.

A client reads the figure from `getMinimumBalanceForRentExemption` for the
account's size. The price of a byte changes with cluster governance, so
read it when you build the transaction and do not bake it in. Local test
runtimes that execute one instruction do not run the end-of-transaction
check. Assert the balance in your tests, as
[the benchmark verifier](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/bench/framework-comparison/verifier/src/main.rs)
does for every program it measures.

`rent = <expr>` goes on `init` only. `init_if_needed`, `realloc` and token
accounts read the sysvar.

## Enums And Optional Values In Layouts

A Rust enum is not a zero-copy type: a three-variant `#[repr(u8)]` enum has
253 byte values that are not a value of the type, so overlaying it on
account bytes is undefined behaviour as soon as an account holds one of
them. Declare the enum with `#[hopper::unit_enum]` and store it as
`EnumByte<E>`: one byte, alignment 1, and the enum comes back through
`get()`, which refuses a byte that names no variant.

```rust
#[hopper::unit_enum]
pub enum Status {
    Open = 1,
    Settled = 2,
    Cancelled = 3,
}

#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 5, version = 1)]
pub struct Order {
    pub maker: Address,
    pub status: EnumByte<Status>,
    pub referrer: OptionByte<[u8; 32]>,
    pub amount: WireU64,
}

if order.status.get()? == Status::Open {
    order.status.set(Status::Settled);
}
```

`#[hopper::unit_enum]` forces `#[repr(u8)]`, adds `Clone, Copy, PartialEq,
Eq, Debug` when the enum declares no derive of its own, and generates the
byte mapping from the variants, so it cannot drift from the declaration.
`OptionByte<T>` is the optional counterpart (`tag` then `T`; a tag other
than 0 or 1 is an error). Both work in `#[hopper::args]` too, where
`parse_checked` refuses an unknown variant or tag with
`InvalidInstructionData` before the handler runs. A field type that has no
zero-copy form is a compile error that names the wire type to use instead.

## Value Rules And Native Accessors

Zero-copy means the bytes in the account are the state. Nothing decodes
them, so nothing gets a chance to say "a tier of 200 is not a tier". Put
the rule on the field and Hopper checks it for you.

```rust
#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 7, version = 1, accessors)]
pub struct Pool {
    pub authority: Address,
    #[check(value >= 1 && value <= 10)]
    pub tier: u8,
    #[check(value <= 1_000, error = PoolError::FeeTooHigh)]
    pub fee_bps: WireU16,
    #[check(value <= self.cap.get())]
    pub deposited: WireU64,
    pub cap: WireU64,
}
```

`value` is the field's native value (`u16` for a `WireU16`), and the rule
may read other fields through `self`. Without `error = ..` a failed rule is
`InvalidAccountData`. What you get:

- `pool.check_rules()` runs every rule in field order and returns the first
  failure. Call it after you fill a new account.
- `pool.try_set_tier(11)` checks the new value first and leaves the field
  alone when the rule refuses it.
- `#[derive(Accounts)]` checks the stored values of every existing account
  it binds, before your handler runs. Accounts being created or migrated
  are skipped, and `#[account(skip_rules)]` lets a repair instruction bind
  state that is already broken. A layout with no rules compiles to exactly
  what it did before.
- `Pool::FIELD_RULES` publishes each rule as text plus the integer bounds
  it decides (`tier`: 1 to 10). `FieldRule::change_to` compares two
  releases and tells you whether a rule was tightened or widened. A widened
  bound means stored values your old program could never produce are now
  accepted, which is the kind of change you want to see in review.

A rule that no value can satisfy is a compile error.

`accessors` is separate and opt-in: it generates `pool.fee_bps()` and
`pool.set_cap(20_000)` for the wire scalar fields so handlers speak native
values. A field with a rule gets the getter and `try_set_<field>`, not an
unchecked setter. The fields stay public; a direct write skips the rule,
so write ruled fields through `try_set_`.

Seeds get the same treatment at compile time. `seeds = [..]` refuses a
literal seed longer than 32 bytes and a list with no room left for the
bump, because both fail every derivation at run time:

```text
error: this seed is 33 bytes and a seed takes at most 32; every derivation
       with it fails with `MaxSeedLengthExceeded`. Shorten the literal, or
       hash it and pass the 32-byte digest.
```

## Instruction Arguments

A handler's arguments come after its context. They are decoded from the
instruction data in the order they are written, and the data has to be used
up exactly. A byte left over is `InvalidInstructionData`.

| Argument | On the wire |
|---|---|
| `u8` to `u128`, `i8` to `i128`, `bool`, `Address`, `[u8; N]` | the value, integers little-endian |
| `&Layout`, for a `#[hopper::args]` struct | the struct's bytes, borrowed ([borrowed arguments](BORROWED_ARGUMENTS.md)) |
| `&str`, `BoundedStr<'_, N>` | a little-endian `u16` byte count, then UTF-8, borrowed |
| `Option<T>` | one tag byte, then `T` |
| `BoundedSlice<'_, T, N>` | a bounded run of elements, borrowed ([borrowed slices](BORROWED_SLICES.md)) |
| `&[u8]`, as the last argument | every byte that is left, with no count |

A string is borrowed from the instruction data. Nothing is copied and
nothing allocates. Text that is not UTF-8 and a count that runs past the
data are refused before the handler runs. Take `BoundedStr<'_, N>` when the
account has room for `N` bytes: a longer string never reaches your code.

`&[u8]` takes everything that is left, so it has to come last. A handler
with an argument after it does not compile. The manifest publishes it as
`rest`, and [every generated client](CLIENT_GENERATION.md#the-same-argument-in-every-client)
takes bytes for it.

```rust
#[instruction(1)]
pub fn rename(ctx: Ctx<Tune>, name: BoundedStr<'_, 30>) -> ProgramResult {
    let beacon = &mut ctx.accounts.beacon;
    beacon.name = [0u8; 30];
    beacon.name[..name.len()].copy_from_slice(name.as_bytes());
    beacon.name_len = name.len() as u8;
    Ok(())
}
```

`Option<T>` takes the same bytes present or absent: a tag that is 0 or 1,
then the value. An argument after it stays where it is, and a handler of
fixed-size arguments still tests its length once. An absent value's bytes
must be zero, so `None` has one encoding. `T` has one fixed size. An
optional string is the empty string.

```rust
#[instruction(2)]
pub fn pace(ctx: Ctx<Tune>, every: Option<u64>) -> ProgramResult {
    let beacon = &mut ctx.accounts.beacon;
    beacon.timed = every.is_some() as u8;
    beacon.every.set(every.unwrap_or(0));
    Ok(())
}
```

The typed forms cost a few units more than reading the same bytes by hand.
Compute units for the whole instruction, sBPF v3, from
[`bench/argument-forms`](../bench/argument-forms/README.md):

| Instruction | Typed | By hand |
|---|---:|---:|
| 11-byte name, `&str` | 272 | 267 |
| 11-byte name, `BoundedStr<'_, 30>` | 273 | 267 |
| 30-byte name, `BoundedStr<'_, 30>` | 308 | 302 |
| `Some(u64)` | 85 | 84 |
| `None` | 89 | 86 |

A typed argument is decoded before the accounts are bound. The hand-written
handler decodes after, and the order is the difference.

In the TypeScript clients a string argument is a `string` and an optional
one is `T | null`, so `every` is `bigint | null`. In the Python client it
is `int | None`.

## Return Values And Errors

A handler that returns `Result<T, ProgramError>` publishes its `Ok` value as
return data. `T` is a native integer, `bool`, an address, or any wire type.
`ProgramResult` publishes nothing.

```rust
#[instruction(1)]
pub fn deposit(ctx: Ctx<Deposit>, amount: u64) -> Result<u64, ProgramError> {
    ctx.accounts.vault.balance.checked_add_assign(amount)?;
    Ok(ctx.accounts.vault.balance.get())
}
```

The manifest row for `deposit` carries
`"returns": { "type": "u64", "size": 8, "encoding": "fixed" }`, the Anchor
IDL projection carries `"returns": "u64"`, and the TypeScript client gets
`decodeDepositReturn(data)`. A client reads the value from the return data of
a simulation. Another program gets it from the call itself: see
[calling another program](#calling-another-program).

Declare errors as an enum and list it in the manifest:

```rust
#[hopper::error_code]
#[repr(u32)]
pub enum VaultError {
    #[msg("Only the vault authority may do this")]
    Unauthorized = 6000,
    /// The vault holds less than the request.
    InsufficientBalance = 6001,
}

hopper::program_manifest! {
    program = vault_program,
    layouts = [Vault],
    errors = [VaultError],
}
```

Each variant reaches the manifest, the Anchor IDL projection, and the
generated `ProgramErrors` table with its name, its code, and its message. The
message is the `#[msg("..")]` text when there is one and the doc comment
otherwise. `describeError(6001)` in the TypeScript client turns a failed
transaction's custom code back into the name the program author wrote.

### Which account check refused

The checks of a context are generated, so a refusal reaches the caller as a
bare error. `InvalidAccountData` does not say which of six accounts it was,
or which rule. Build with `check-logs` and the program says it:

```toml
hopper = { version = "0.6", features = ["proc-macros", "check-logs"] }
```

```text
Program log: Tune.keeper failed: signer
Program log: Tune.beacon failed: seeds
Program log: Take.escrow failed: has_one = maker
```

The line is the context, the field and the rule the way the context spells
it: `signer`, `mut`, `owner and layout`, `seeds`, `address`,
`has_one = <field>`, `dup = <field>`, `constraint #<n>` counted from zero in
the order written, and the `token::`, `mint::` and `extensions::` rules under
their own names. The instruction still returns the error it returned before.

Each name is a constant that only the refusing branch of its check reads. An
instruction that passes runs the same checks and nothing else:

| sBPF v3 | Without names | With `check-logs` |
|---|---:|---:|
| Beacon, program size | 8,256 B | 10,952 B |
| Beacon, `interval` | 67 CU | 66 CU |
| Beacon, `name`, 11 bytes | 263 CU | 262 CU |
| Beacon, refused for a missing signature | 30 CU | 148 CU |
| Escrow, program size | 41,384 B | 45,408 B |
| Escrow, `make` | 6,972 CU | 6,925 CU |
| Escrow, refused for a missing signature | 200 CU | 310 CU |

You pay bytes, and about 110 compute units on an instruction that is being
refused anyway, which is the log call. A program built without the feature
is the same file it was before the feature existed, byte for byte. So leave
it on for devnet and decide for mainnet by the size. To turn it on for one
build without touching `Cargo.toml`:

```sh
cargo build-sbf --features hopper/check-logs
```

### Where a handler refused

The same feature names what refuses after the account checks.

```text
Program log: src/lib.rs:68 failed: text.len() <= NAME_MAX
Program log: interval failed: argument every
Program log: interval failed: data length
Program log: dispatch failed: unknown instruction
```

- **`require!` and its siblings** log the file, the line and the test as you
  wrote it. `require_eq!(a, b)` reads `a == b`, `require_gte!(a, b)` reads
  `a >= b`, and `err!(VaultError::Paused)` reads `VaultError::Paused`. The
  path is the one the compiler was given, so a program built on Windows has
  backslashes in it.
- **Arguments.** The dispatcher names the one it could not decode: an option
  tag that is neither 0 nor 1, a string that is not UTF-8, a vector past its
  bound. A handler whose arguments all have a fixed size tests the length
  once, and that refusal is `data length`.
- **Dispatch.** Data no handler takes is `dispatch failed: unknown
  instruction`. On the count-exact entry (`profile = "tiny"`) the wrong
  number of accounts is `dispatch failed: not enough accounts` or
  `dispatch failed: too many accounts`.
- **Handler gates** are named by position, counted from zero:
  `settle failed: access_control #0`, `settle failed: invariant #1`.
- **What bind does after the checks** runs under the attribute's name:
  `Raise.beacon failed: init`, `realloc`, `close`. That is for a refusal the
  context makes itself. A creation the System or Token program refuses is
  logged by that program, and a failed call ends the transaction where it
  stands, so the caller gets no line in.

None of it costs a passing instruction. Each line is put together when the
program compiles and read on the refusing branch only. One name was left out
for that reason: naming the account-count test of a context cost 4 compute
units on every instruction, so outside the count-exact entry a short account
list is still the bare `NotEnoughAccountKeys`.

The beacon's numbers in the table include these names. They are 1,168 of its
1,928 extra bytes, most of that the text of the lines. The escrow pays 264
bytes for them.

### What an index costs

A Hopper program's panic handler ends the transaction and prints nothing. A
panic still pays for its message. `core` builds the text before it calls the
handler, so the linker keeps everything the text needs. A message with a
number in it needs the integer formatter, its padding and the character
count behind the padding. That is about 5 KB, paid once, by any program with
one such panic the compiler could not prove away.

What panics with a number:

- an index, `slot[at]`
- a range, `data[start..end]`
- `copy_from_slice` on two lengths the compiler cannot see are equal
- `unwrap` and `expect` on a `Result`, which print the error

What does not: checked arithmetic, division, `unwrap` on an `Option`. Their
message is fixed text and each costs a few dozen bytes.

The held growth tally wrote its mark as `tail[at] = value`, and its unheld
handler cut the slot with a range. Taking the two out made the program 5,072
bytes smaller, and a mark with room went from 195 compute units to 185:

```rust
let Some(slot) = tally.tail_as_mut::<WireU64>().get_mut(at) else {
    return Err(ProgramError::AccountDataTooSmall);
};
*slot = WireU64::new(value);
```

`get`, `get_mut`, `first_chunk`, `split_at_checked` and `chunks_exact` hand
back an `Option` or cut to a length the compiler can see. Use them in a
handler and return an error. The framework's own paths are written that way.

How the miss is written decides what it costs. A miss that returns is one
compare and a branch the hot path never takes, which is what the index
cost. A miss that falls back to a default, `unwrap_or(&[])` or a clamped
length, is merged into the hot path as a select: an instruction or two on
every call. The mint instruction buffer handed back an empty slice for a
length past its end, and every instruction it built cost 2 compute units
more than it had with the range. A function with no error to return keeps
the price of the range with a panic of fixed text, in a function of its own:

```rust
pub fn as_bytes(&self) -> &[u8] {
    match self.bytes.get(..self.len) {
        Some(bytes) => bytes,
        None => mint_data_does_not_fit(),
    }
}

#[cold]
#[inline(never)]
fn mint_data_does_not_fit() -> ! {
    panic!("mint instruction data is longer than its buffer")
}
```

A checked index does one more thing: it ends a loop at a fixed count. A
loop over an array of eight with `slot[k]` inside runs eight times at most,
and a loop with a known limit is one the compiler unrolls. Read with
`get_unchecked` and the limit is gone. Binding an eight-role `CpiPlan` cost
40 compute units more that way. `DynCpi` reads unchecked and keeps the limit
as a test with its own `return` inside the loop, for capacities up to eight.
Joined to the loop's own test with `&&`, the two were merged into one and
the loop was not unrolled then either. Measure a loop before and after.

To see whether a program pays:

```text
$ python scripts/check-panic-formatting.py target/deploy
clean         17632 B  hopper_held_growth_fixture.so  fixed-message panics: checked `-`
FORMATTER     24184 B  target/deploy/tally_with_an_index.so
           from an index, `x[i]`
           from a range, `x[a..b]`
```

It looks for the table the formatter reads its digits from and for the text
of each panic message. It exits 1 when a program links the formatter, so it
works as a build step. `--allow <name>` lets one through.

`scripts/find-panic-sites.py` names the line. It reads a program built with
debug info, not the stripped copy in `target/deploy`:

```text
$ CARGO_PROFILE_RELEASE_DEBUG=2 cargo build-sbf --arch v3
$ python scripts/find-panic-sites.py target/sbpfv3-solana-solana/release/hopper_runtime_lab.so
hopper_runtime_lab.so: 1 call(s) that format a number
   1x panic_bounds_check     examples/hopper-runtime-lab/src/lib.rs:78:18 (runtime_lab::allocate) <- examples/hopper-runtime-lab/src/lib.rs:58:1
```

A site is the chain of inlined calls that reaches the panic, your line
first, with the standard library's frames left out. `llvm-objdump` comes
with the Solana platform tools. `llvm-symbolizer` does not, and the script
looks for one in `LLVM_SYMBOLIZER`, on `PATH` and in an Android NDK. Without
it a site is listed by the function it was compiled into.

A site does not always cost 5 KB. In a few small programs here the whole
message was optimized away, and the scan calls them clean with the site
still in them. The scan says whether a program pays. The finder says where.
The runtime lab formats a panic message on purpose, so it is the one
program in this repository that still links the formatter.

### One context, several handlers

Two handlers can take the same context. `rename` and `pace` in
[Instruction Arguments](#instruction-arguments) both take `Tune`.

Each handler gets its own compiled copy of the context's checks, and the
compiler folds the copy into the handler. Nothing is called and the context
never reaches the stack. That is the default, and it is the fast form.

The copies cost bytes. The beacon in
[`bench/argument-forms`](../bench/argument-forms/README.md) has five
handlers on one context and is 10,328 bytes. With one copy of the checks
between the five it is 9,112, and each instruction costs about 40 compute
units more: the handler writes its context to the stack, calls the checks
and copies the bound accounts back out.

`shared_bind` asks for that trade one instruction at a time:

```rust
#[instruction(7, shared_bind)]
pub fn retire(ctx: Ctx<Tune>) -> ProgramResult {
    ctx.accounts.beacon.timed = 0;
    Ok(())
}
```

Handlers that say it and take the same context call one copy between them.
The others keep their own. It suits instructions that run rarely, on a
context several of them take. With too few it saves nothing: two of the
beacon's five sharing made the program 56 bytes larger, and on the tally in
[`bench/held-growth`](../bench/held-growth/README.md), where two handlers
take one context, it saved 8 bytes for 50 units a call. Build both ways and
compare before you keep it. A handler that takes `&mut Context<'_>` has no
generated checks, and `shared_bind` on one is a compile error.

A helper of your own can bring the same cost back. A function the compiler
does not inline, handed a wrapper by reference (`&mut ctx.accounts.tally`
as a `&mut StateMut<'_, Tally>`), gets a pointer into the handler's
accounts. The accounts and the context behind them then live on the stack
for the whole handler, on the paths that never make the call too.
`resize_paid_by` did exactly that until it was always inlined, and it cost
every path of its handler about 22 units. Hand a helper the layout,
`&mut Tally`, or the account, `tally.as_account()`. Both point at the
account's own memory and nothing has to be kept for them.

## Building Instructions In Rust

`#[program]` writes a builder for each handler into a module named `ix`.
`#[derive(Accounts)]` writes the struct of addresses the builder takes,
`<Context>Keys`. A test names addresses and passes the handler's own
arguments:

```rust
use my_program::{beacon_program::ix, RaiseKeys, TuneKeys};

let (beacon, _bump) = RaiseKeys::find_beacon(&program_id, &keeper);
let raise = ix::raise(&program_id, RaiseKeys { keeper, beacon });
let pace = ix::interval(&program_id, TuneKeys { keeper, beacon }, Some(40));
```

The account order, the signer and writable flags, the discriminator and
the argument bytes all come from what the program declares. There is no
second copy of the encoding to keep in step.

- **Keys.** One field per account the caller names. A `Program<'info, P>`
  account is left out, because its address is the program's. An optional
  account is an `Option<Address>`, and `None` sends the program's own id in
  its place, which is how an absent account is passed. A `#[composite]`
  field takes the inner context's keys.
- **Flags.** An account signs and is writable as the context declares it.
  An account the context creates at an address with a keypair behind it
  signs, because the System program requires it.
- **Finders.** A field with `seeds` gets `find_<field>`. It evaluates the
  context's own seed list with the addresses and the instruction arguments
  the list names, and returns the address and the bump. A seed list that
  reads account data or calls a function gets no finder. You pass that
  address yourself.
- **Arguments.** The builder takes the handler's arguments, same types,
  same order.

The result is a `hopper::ix::Built<A, D>`: the program id, the accounts and
the data, in arrays sized by the handler's signature. Nothing allocates, so
the builders work in a `no_std` crate. `accounts()` and `data()` read it.
`accounts_mut()` and `data_mut()` change it, for a test that has to send
what the builder would not, such as a missing signature. `with_remaining`
adds accounts after the context's own, up to the room the handler declares.

A handler that takes `&[u8]` or `&str` has no largest size. Its builder has
the caller name the room and returns a `Result`:

```rust
let name = ix::name::<64>(&program_id, keys, "north light")?;
```

To reach the builders from the crate's own tests, make the program module
`pub mod` and build a library next to the program:

```toml
[lib]
crate-type = ["cdylib", "lib"]
```

Cargo applies no link-time optimization to a crate built both ways.
`#[program]` marks each handler `#[inline]` unless you wrote an inline
attribute yourself, so the handlers are folded into the dispatcher all the
same. What is left is small: the fixtures in `bench` cost 1 to 21 compute
units more an instruction built this way than built as a program alone.

Then run what you built against the compiled program:

```rust
use hopper_test::{address, LiteSvmHarness};

let result = svm.process_built(&pace, &accounts);
assert!(result.succeeded());
```

`hopper_test::address` and `hopper_test::pubkey` convert between a Hopper
`Address` and a Solana `Pubkey`. `ToInstruction::to_instruction` gives the
Solana `Instruction` for anything else that takes one.
`HopperSvm::process_built` runs a built instruction against a host handler,
with the accounts picked from a pool by address.

The builders are never called on chain and add nothing to the program.
`#[program(builders = false)]` leaves the module out.

## Token And CPI Work

Everyday program modules are available without entering systems mode:

```rust
use hopper::{associated_token, cpi, system, token, token_2022};
```

Token-2022 programs use the extension readers and CPI builders in
`hopper::token_2022` and the shared token helpers in `hopper::token`.

### Token accounts, mints and associated token accounts

A token constraint describes an account. Without `init` it checks an account
that exists. With `init` it is what the context creates the account with,
when it binds:

```rust
#[derive(Accounts)]
pub struct OpenVault<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    pub mint: UncheckedAccount<'info>,
    pub holder: UncheckedAccount<'info>,
    #[account(init, payer = payer, token::mint = mint, token::authority = holder)]
    pub vault: Signer<'info>,
    pub token_program: Program<'info, TokenId>,
    pub system_program: Program<'info, System>,
}
```

| The field declares | `init` creates |
|---|---|
| `token::mint = <field>`, `token::authority = <address>` | a token account |
| `mint::decimals = <u8>`, `mint::authority = <address>`, optionally `mint::freeze_authority` | a mint |
| `associated_token::mint = <field>`, `associated_token::authority = <field>` | a wallet's associated token account |

The right-hand side of a token constraint is a sibling field's name or an
address expression. When the account is created, `token::mint` and both
associated-token constraints have to name a field, because creation hands
that account to the token program.

The rules:

- The new address signs. Declare it `Signer<'info>`, or give it
  `seeds = [..], bump` and the program signs for it. An associated token
  account needs neither. With `init_if_needed` at an address a key signs
  for, declare the field `UncheckedAccount<'info>`. The key has to sign only
  the transaction that creates the account.
- The token program is SPL Token unless the constraint names one.
  `token::token_program = token_program` follows the field, and the field's
  address has to be SPL Token or Token-2022 or the instruction fails before
  anything is called. The field types are `Program<'info, TokenId>`,
  `Program<'info, Token2022Id>` and `Interface<'info, TokenPrograms>`. The
  mint has to belong to the same program.
- A token account is 165 bytes and a mint is 82 under SPL Token. Under
  Token-2022 the token program is asked, so an account for a non-transferable
  mint or a mint with a transfer fee is allocated with the extensions that
  mint requires. `extensions::immutable_owner` adds the ImmutableOwner
  extension under Token-2022. Under SPL Token the instruction is accepted
  and stores nothing, so the holder can still be changed.
- A Token-2022 mint is created with `extensions::non_transferable`,
  `extensions::mint_close_authority::authority`,
  `extensions::permanent_delegate::delegate`, `extensions::transfer_hook::*`,
  `extensions::metadata_pointer::*` and
  `extensions::default_account_state::state` when the field declares them and
  `mint::token_program` names Token-2022. An extension whose constraint does
  not state its whole configuration is a compile error that points you at
  `MintPlan`.
- The programs are accounts of the instruction: a `system_program` field, a
  `token_program` field (or the field the constraint names), and for an
  associated token account an `associated_token_program` field. Leave one
  out and it does not compile.

`init_if_needed` creates the account when it holds no data. Otherwise it
compares the account with what creation would have left, and how much has to
match depends on who could have written the account before:

| The address is | An existing account must have |
|---|---|
| an associated token address | this address, the declared mint, the declared holder |
| any other token account address, derived from this program's `seeds` or signed for by a key | the declared mint and holder, no delegate, no close authority, and under Token-2022 none of the MemoTransfer, CpiGuard or ConfidentialTransferAccount extensions |
| a mint, derived from `seeds` | the declared decimals and authorities, no freeze authority unless one is declared, and the declared extensions |

`init_if_needed` on a mint at an address a key signs for does not compile.
Someone else could have created that mint, minted to themselves and handed
over the mint authority. The generated check compares decimals and
authorities and does not read the supply, so it would accept that mint.

### Calling another program

Vendor the other program's manifest and declare it:

```rust
hopper::declare_program!(
    desk,
    "interfaces/desk.json",
    id = "AiBfWkJ5frntMhX8GqH8Ca1WdvtzobbfNBvuDtDac5Z3"
);
```

`desk::cpi` has one struct per instruction. Its fields are the instruction's
accounts, then its arguments, and `invoke` makes the call:

```rust
#[instruction(0)]
pub fn price(ctx: Ctx<Ask>, amount: u64) -> Result<u64, ProgramError> {
    desk::cpi::Quote {
        book: ctx.accounts.book.as_account(),
        amount,
    }
    .invoke()
}
```

- `invoke()` and `invoke_signed(signers)` call the address given as `id`.
  `invoke_on(address, signers)` calls the address you pass. Without `id` and
  without a `program_id` in the manifest, it is the only method generated.
- The call returns what the manifest says the instruction returns: a native
  integer, a `bool`, an address, a byte array, or `()`. For a struct the
  manifest only names, the call reads into the type you bind the result to,
  and a type of another size does not compile:
  `let terms: Terms = desk::cpi::Terms { book, lot }.invoke()?;`
- The value is accepted when the called program set the return data and the
  length is exact. Nothing returned is `InvalidAccountData`, a value set by a
  program the callee called is `IncorrectProgramId`, a short value is
  `AccountDataTooSmall`, and a long one is `InvalidAccountData`.
- `desk::Id` is the program as an account type:
  `pub desk_program: Program<'info, desk::Id>`.
- To leave an optional role out, pass the called program's own account in
  its place.
- An account this program holds goes through `lend` or `lend_mut`:
  `ctx.accounts.ledger.lend(|ledger, _| desk::cpi::Quote { book: ledger, amount }.invoke())?`

#### Strings, vectors, optional values and trailing bytes

Every argument a handler can take has a type in the call:

| The handler takes | The call takes |
| --- | --- |
| `&str`, `BoundedStr<'_, N>`, `BoundedString<N>` | `&str` |
| a vector of bytes | `&[u8]` |
| a vector of wider elements | `&[T]`, where `T` is any `Pod` type of the element's size |
| `Option<T>` | `Option<T>` |
| `&[u8]`, as the last argument | `&[u8]` |

```rust
#[instruction(0)]
pub fn title(ctx: Ctx<Write>, name: &str) -> Result<u64, ProgramError> {
    journal::cpi::Title {
        book: ctx.accounts.book.as_account(),
        name,
    }
    .invoke()
}
```

The data of an instruction with a string, a vector or trailing bytes has
no one length. The call writes it into a buffer and sends what it wrote.
Where the buffer lives depends on what the manifest says:

- Bounded at 1,024 bytes or fewer: `invoke()`, `invoke_signed(signers)` and
  `invoke_on(address, signers)` keep a buffer of the bound on their own
  stack. `journal::TITLE_DATA_LEN` is that bound.
- Longer, or not bounded: a `&str` argument can be 65,533 bytes, and a
  trailing `&[u8]` has no bound at all. You hand the call a buffer with
  `invoke_in(&mut scratch)`, `invoke_signed_in(&mut scratch, signers)` or
  `invoke_on_in(address, &mut scratch, signers)`. The bounded calls have
  these too.

```rust
#[instruction(6)]
pub fn append(ctx: Ctx<Write>, page: u16, body: &[u8]) -> Result<u64, ProgramError> {
    let mut scratch = [0u8; journal::APPEND_DATA_LEN + 64];
    journal::cpi::Append {
        book: ctx.accounts.book.as_account(),
        page,
        body,
    }
    .invoke_in(&mut scratch)
}
```

- `<NAME>_DATA_LEN` is the longest the data can be. With a trailing `&[u8]`
  it is the length before the slice, which adds the bytes it carries.
- A string or a vector past the manifest's bound is
  `InvalidInstructionData` before any call is made. So is a buffer too
  short for the data.
- `encode(&mut out)` writes the data, makes no call and returns the bytes
  it wrote.
- The elements of a wider vector are a type of yours. A slice of
  `WireU64`, of `[u8; 8]` or of an eight-byte `#[hopper::pod]` struct all
  fit an eight-byte element, and a type of another size does not compile.
  The call copies the elements once, into the data. An empty slice still
  has to say what its elements are: `&[[0u8; 8]; 0]`.
- These instructions have no fixed-size builder (`journal::title(..)` with
  its `Args` struct), because their data has no fixed size.

The fixtures in `bench/typed-calls` send each form from one compiled
program to another and check what arrived. The generated `Title` call
costs 1,561 CU for the whole instruction with an empty name, and 1,576
with the same bytes written by hand. `Append` with 64 bytes costs 1,907
and 1,917.

### Calling a program written with Anchor

The file can be the program's Anchor IDL. Nothing else changes:

```rust
hopper::declare_program!(gate, "idl/gate.json");
```

```rust
#[instruction(0)]
pub fn price(ctx: Ctx<Through>, amount: u64, floor: u64) -> Result<u64, ProgramError> {
    gate::cpi::QuotePrice {
        lane: ctx.accounts.lane.as_account(),
        amount,
        floor,
    }
    .invoke()
}
```

The IDL's `address` is the `id`, so `invoke()` and `gate::Id` are there
without one. Both IDL generations are read: the one Anchor 0.30 introduced,
and the older one with `isMut` and `isSigner`, whose discriminators are
derived from the instruction names.

Anchor encodes arguments with Borsh, and the call writes what Borsh
writes. Every argument of every instruction gets a field:

| The IDL says | The call takes | What is written |
| --- | --- | --- |
| an integer, `bool`, `pubkey` | that type | its little-endian bytes |
| an array, `f32`, `f64`, `u256` | `[u8; N]` | the bytes |
| an enum whose variants carry nothing | `u8` | the variant's index |
| `string` | `&str` | a four-byte count, then the text |
| `bytes`, a `vec` of one-byte values | `&[u8]` | a four-byte count, then the bytes |
| a `vec` of wider values of fixed size | `&[T]` | a four-byte count, then the elements |
| an `option` of any of those | `Option<..>` | one byte, then the value when there is one |
| a struct | a field for each of its fields | the fields in order |
| anything else | `hopper::cpi::Encoded` | your bytes, as they are |

```rust
hopper::declare_program!(bridge, "idl/weighbridge.json");

// The Anchor program declares:
// pub fn weigh(ctx, plate: String, loads: Vec<u32>, limit: Option<u32>) -> Result<u64>
#[instruction(3)]
pub fn weigh(
    ctx: Ctx<Across>,
    limit: Option<u32>,
    plate: BoundedStr<'_, PLATE_MAX>,
    loads: BoundedSlice<'_, WireU32, LOADS_MAX>,
) -> Result<u64, ProgramError> {
    let mut scratch = [0u8; bridge::WEIGH_DATA_LEN + PLATE_MAX + 4 * LOADS_MAX];
    bridge::cpi::Weigh {
        lane: ctx.accounts.lane.as_account(),
        plate: plate.as_str(),
        loads: loads.as_slice(),
        limit,
    }
    .invoke_in(&mut scratch)
}
```

- Borsh sets no bound on a string or a vector. A call with one has
  `invoke_in`, `invoke_signed_in`, `invoke_on_in` and `encode`, and you
  size the buffer. `<NAME>_DATA_LEN` is what the data takes before the
  text and the elements: the discriminator, the arguments of fixed size,
  each count and each option tag. That constant plus the most you send is
  always enough.
- A call whose arguments are of fixed size, or options of fixed size, has
  a longest length. `invoke()` keeps the buffer, as it does for a Hopper
  program.
- A Borsh option is one byte when the value is absent. A Hopper handler's
  `Option<T>` keeps the value's width either way. You pass an `Option` to
  both, and the call writes the one the called program reads.
- The elements of a vector are any `Pod` type of the element's size:
  `WireU32` for a `Vec<u32>`. For a vector of structs the macro generates
  the IDL's own struct in `types` when it is of fixed size, so the call
  takes `&[bridge::types::Seal]`. Borsh writes a struct's fields in order
  with nothing between them, which is what a pod struct of wire integers
  is in memory. A struct of your own with the same fields in the IDL's
  order goes in as well.
- A struct argument is one argument for each field, named
  `<argument>_<field>`: `stop: Stop { town, km, toll }` is `stop_town`,
  `stop_km` and `stop_toll`. An enum whose variants carry nothing is its
  variant index, a `u8`. A struct of fixed size behind an option is not
  taken apart. It is `Option<[u8; N]>`, the bytes of its fields.
- A group of accounts is passed in place, each named `<group>_<account>`.
- `Encoded` is for a type the call does not write: an enum whose variants
  carry values, a vector of strings, an option of a struct that holds a
  string, a generic type. You encode that one argument. The call writes
  the discriminator and everything around it:

```rust
use hopper::cpi::Encoded;

// enum Class { Car, Truck { axles: u8 }, Convoy(u16, String) }
// A truck with five axles: the variant's index, then its field.
bridge::cpi::Admit {
    lane,
    stop_town: "Northgate",
    stop_km: 140,
    stop_toll: None,
    class: Encoded(&[1, 5]),
    fee: 90,
}
.invoke_in(&mut scratch)?;
```

The wrapper keeps the two kinds of byte slice apart where you write the
call. A `&[u8]` field is a `Vec<u8>`, and the call writes its count. An
`Encoded` is sent with nothing added.

`bench/anchor-idl` has both sides compiled. The weighbridge there is
written with Anchor 1.2.0, and its IDL is the one Anchor builds for it. It
answers each call with a number folded from what Anchor decoded, and
`anchor_idl_sbf` checks that answer for strings, byte vectors, vectors of
integers and of structs, options of each, a struct that holds a string and
an encoded enum. `weigh` costs 2,884 CU for the whole instruction with a
7-byte plate and three loads, and 2,901 with the same bytes written by
hand. With a 12-byte plate and six loads it is 3,119 against 3,161. With
nothing in either it is 2,300 against 2,279. The call copies the loads in
one piece, and a copy of nothing still costs a call into the runtime, where
the loop written by hand does not run.

`<NAME>_DISCRIMINATOR` is generated for every instruction, of a Hopper
manifest too.

### Reading an account an Anchor program owns

The same `declare_program!` line generates a type for every account the
IDL declares. Bind it as an `ExternalAccount` and read its fields:

```rust
hopper::declare_program!(bridge, "idl/weighbridge.json");

#[derive(Accounts)]
pub struct Books<'info> {
    pub ledger: ExternalAccount<'info, bridge::accounts::Ledger>,
}

#[instruction(9)]
pub fn peek(ctx: Ctx<Books>) -> Result<u64, ProgramError> {
    let ledger = ctx.accounts.ledger.view()?;
    let fee = ledger.fee.get(); // a u32 at a fixed place
    let hours = ledger.window.hours.get(); // a field of a struct field
    let plate = ledger.plate()?; // a String, read as &str
    let total = ledger.total()?; // a u64 after every string and vector
    Ok(total + u64::from(fee) + u64::from(hours) + plate.len() as u64)
}
```

Binding checks that the weighbridge owns the account, that the data starts
with the account's discriminator, and that it is long enough for the fixed
part. Nothing is decoded and nothing is copied. The view is the account's
own bytes, held under a borrow.

Borsh writes fields one after the other. So every field before the first
string, vector or option is at a fixed place, and those are fields of a
generated `LedgerFixed` struct that the account type dereferences to. They
are Hopper's wire types, read with `.get()`. A field after that point
starts where the ones before it end, and is a method that walks there:

| The IDL says | At a fixed place | After a string or a vector |
| --- | --- | --- |
| `u8`, `i8` | `u8`, `i8` | `u8`, `i8` |
| a wider integer | `WireU64` and the like | the integer |
| `bool` | `WireBool` | `bool` |
| `pubkey` | `Address` | `&Address` |
| an enum whose variants carry nothing | `u8`, the variant's index | `u8` |
| an array | an array of the element's type | a reference to one |
| a struct of fixed size | `types::<Name>` | `&types::<Name>` |
| `f32`, `f64`, `u256` | `[u8; N]` | `&[u8; N]` |
| `string` | | `&str` |
| `bytes`, `Vec<u8>` | | `&[u8]` |
| a `vec` of fixed-size values | | a slice of them |
| an `option` of any of these | | `Option<..>` |
| a struct that holds a string or a vector | | a method for each of its fields, `<field>_<its field>` |
| anything else | | `hopper::cpi::Encoded`, the value's bytes |

- A walk passes a string or a vector by its count. It reads only the field
  you asked for and checks only that field. Text is checked as UTF-8 when
  it is returned, not when it is passed.
- Each method starts at the end of the fixed part. For most of the fields
  at once, `ledger.rest()?` walks one time and returns them all in a
  `LedgerRest` struct.
- A read that would run past the data is `AccountDataTooSmall`. An option
  tag or a `bool` that is not 0 or 1, and text that is not UTF-8, are
  `InvalidAccountData`.
- `bridge::types` has every struct of fixed size the IDL declares, as a
  `#[hopper::pod]` struct. A field of that type is read as one, a vector
  of them is a slice of them, and a call that takes a vector of them
  accepts the same slice: `seals: &[bridge::types::Seal]`.
- A zero-copy account (`#[account(zero_copy)]`) is the struct as the
  program keeps it in memory. The IDL records how it is laid out, and the
  generated struct follows it: fields at their C alignment with the gaps
  as private padding fields, or one after the other when it is packed. A
  128-bit integer aligns to eight bytes, as it does in a program built for
  Solana.
- An enum whose variants carry values, a vector of strings, a vector of
  structs that hold strings: the field is `Encoded`, the bytes of that one
  value. `hopper::interface::BorshReader` reads them in place: `u32()`,
  `str()`, `option()`, `pods::<T>()` and the rest, each moving past what
  it read. `view::<T>()` reads a whole value of any `BorshView` type and
  `seq::<T>()` a vector of them as a `BorshSeq`, checked once and walked
  with no copy. The types in `bridge::views`, generated for decoded
  arguments, are `BorshView` types.
- A type whose end the macro cannot find stops the list: a generic type, a
  map. The fields before it are generated, the ones after it are not, and
  `as_bytes()` always has the whole account.
- Off chain, or over bytes from anywhere, `Ledger::from_bytes(&data)?`
  checks the discriminator and the length and gives the same type.
  `Ledger::DISCRIMINATOR` and `Ledger::FIXED_LEN` are constants.
- With no address in the IDL and no `id = ".."`, the types are still
  generated. They cannot be bound as an `ExternalAccount`, because binding
  checks the owner. Check the owner yourself and use `from_bytes`.
- A tuple struct's fields are `_0`, `_1` and so on. A field named `rest`,
  `as_bytes` or `from_bytes` gets a trailing underscore as a method.

`bench/anchor-idl` measures this against the weighbridge reading its own
accounts. Four fixed fields of a 301-byte ledger cost 355 CU for the whole
instruction. The Anchor program's own handler takes 3,395, because
`Account<'info, Ledger>` decodes the whole account first. The same four
fields with the offsets written by hand cost 325. The 30 between them is
the account being checked when it is bound and again at `view()`, so a
view taken after a CPI is still a checked one. The last field, past every
string and vector, costs 474 against 3,301. All nineteen fields cost 3,134
through `rest()`, 4,088 through a method per field, and 5,455 in Anchor.
An 80-byte zero-copy account costs 739 against 1,299 through
`AccountLoader`.

### Calling one program several times

A `CpiPlan` is the account list of a call, declared once as a `const`:
which accounts go to the called program, in what order, with what
privileges. Every `#[derive(Accounts)]` context has a `CPI_SLOTS` constant
that names its accounts for this.

```rust
use hopper::cpi::CpiPlan;

const SETTLE: CpiPlan<2> = CpiPlan::new([
    Settle::CPI_SLOTS.vault.writable(),
    Settle::CPI_SLOTS.authority.signer(),
]);

// Inside a handler with Ctx<Settle>:
ctx.with_cpi_plan(target_program, &SETTLE, |call| {
    call.invoke(first_payload)?;
    call.invoke(second_payload)
})?;
```

- The roles are in the order the called program expects, which need not
  be the order of the context. A selector says how the account goes out:
  `readonly()`, `writable()`, `signer()` or `writable_signer()`. An account
  inside a composite is named through it,
  `Outer::CPI_SLOTS.inner.vault`.
- `with_cpi_plan` resolves the accounts once and hands the closure a
  prepared call. Each `invoke` sends different bytes over the same
  accounts. Measured on a router that prepares by hand, six calls over
  eight accounts cost 10,113 compute units prepared and 10,327 when the
  metas are rebuilt for each call. One call costs 2,663 against 2,492, so
  prepare when there are four or more.
  [The measurement](../bench/route-legs/README.md#one-account-list-several-calls)
- Every `invoke` checks the accounts again: signer and writable
  privileges, the borrows this program holds, and the write policy. The
  account records are built fresh each time, so a length the first call
  changed is the length the second call passes.
- A plan reaches only the accounts its context declares. Remaining
  accounts are out of its range. Use the selectors of the context you
  call it on: an inner context's own `CPI_SLOTS` on the inner bound
  context, the outer type's on the outer one.
- An optional account named in a plan has to be present. A missing one
  and the program-id placeholder are both `NotEnoughAccountKeys`.
- Two writable roles that turn out to be one account are refused with
  `AccountBorrowFailed` before the closure runs.
  `with_cpi_plan_allow_aliases` is for a called program whose contract
  takes one writable account in two positions.
- A plan grants nothing. It does not release a held account, which still
  goes through `lend` or `lend_mut`, and it does not pass the write
  policy for you.
- The names cost nothing. A plan written with `CPI_SLOTS` and the same
  plan written with slot numbers compile to the same size and the same
  compute.
- For accounts chosen at run time, push them into a `DynCpi` and call
  `with_prepared` on it. `invoke_with_data` sends borrowed bytes over the
  pushed accounts without preparing, which is the cheaper choice for one
  or two calls.

### Receiving SOL into a held account

A System transfer moves lamports. It cannot touch the destination's
bytes, its owner or its length. So a held `StateMut` does not have to be
lent out and checked again to receive one:

```rust
let payer = ctx.accounts.payer.as_account();
ctx.accounts.vault.receive_system_transfer(payer, amount)?;
ctx.accounts.vault.received.checked_add_assign(amount)?;
```

- A deposit into the benchmark SOL vault costs 1,267 compute units this
  way and 1,317 through `lend_mut`, and the binary is 368 bytes smaller.
  [The measurement](../BENCHMARKS.md#receiving-sol-into-a-held-account)
- The source and the held account have to be two accounts. One account
  in both places is `AccountBorrowFailed`.
- The source has to be free of borrows. Under `strict_writes` with
  `lamports(...)` both accounts need lamport permission, and neither
  needs a whole-account data grant, because the System program cannot
  write their data.
- `receive_system_transfer_signed` takes signer seeds, for a source that
  is a program-derived address.
- The call does not decide who may pay. The runtime checks that the
  source signed. Whether this payer should fund this account is still
  the handler's question.
- `hopper::system::Transfer` builds the same fixed instruction for two
  accounts that are not held, under the same lamport rule.
- After the final typed write, `let to = ctx.accounts.vault.release();`
  consumes the hold and returns the account view. Pass `to` to `Transfer`
  or another checked CPI builder. The vault and treasury deposits in the
  framework comparison both use this form.
- Any other CPI that names a held account writable still goes through
  `lend_mut`, which checks the owner and the layout again when the call
  returns.

### Relaying an instruction

A router leg, a multisig execute and a smart wallet all make the same call:
the accounts and the bytes come from the transaction, and the program hands
them to another program. `cpi::forward` is that call:

```rust
#[instruction(3)]
#[remaining_accounts(max = 32)]
pub fn relay(ctx: Ctx<Relay>, bytes: BoundedSlice<'_, u8, 255>) -> ProgramResult {
    hopper::cpi::forward::<32>(
        ctx.accounts.target.key(),
        ctx.remaining_accounts_raw(),
        bytes.as_slice(),
    )
}
```

- The called program sees the accounts as it would from a direct call. The
  order is kept, an account listed twice is passed twice, a signer stays a
  signer and a writable account stays writable.
- The cost is one pass over the accounts and the bytes are not copied. An
  eight-account leg costs 1,576 CU end to end, of which the called program
  is 130 and the runtime's call is most of the rest. The tightest Pinocchio
  relay of the same leg costs 1,676, and a `DynCpi` leg costs 2,538.
  [The measurement](../bench/route-legs/README.md)
- An account this program holds a borrow on is refused with
  `AccountBorrowFailed`: any borrow for a writable account, an exclusive one
  for a read-only account.
- The number in `forward::<32>` is the widest call it accepts. It sizes two
  stack arrays, 72 bytes an account, in a frame of the call's own.
- `cpi::forward_with_flags` takes one flag byte per account,
  `FORWARD_WRITABLE` and `FORWARD_SIGNER`, and signer seeds. Use it to sign
  a leg as a program-derived address, or to pass an account with less than
  it holds. A writable flag on a read-only account is `Immutable`.
- `DynCpi` is for an instruction this program builds: it keeps one account
  record per address and refuses two writable metas for one account. A
  relay needs neither, which is where the difference in cost comes from.

### Compute limits and version 1 transactions

Say what an instruction was measured to cost:

```rust
#[instruction(0, cu = 400)]
pub fn quote(ctx: Ctx<Read>, amount: u64) -> Result<u64, ProgramError> {
```

The manifest carries the number, and the generated TypeScript and Rust
clients export `QUOTE_CU_LIMIT`, the measured cost plus a tenth. A legacy or
version 0 transaction sends that limit as a `ComputeBudget` instruction,
which `createQuoteInstructionWithBudget` prepends. A version 1 transaction
ignores that instruction and reads its limits from the message header, where
a limit you leave out is zero. `v1Limits(cuLimits, accountDataLengths)`
returns the two header values: the sum of the compute limits, and the
loaded-data limit, which is the data length of every account the transaction
loads plus 64 bytes each. The lengths come from the RPC node. The program
itself runs the same under either transaction version.
[Network compatibility](SOLANA_NETWORK.md#version-1-transactions)

## Bounded Dynamic Fields

When a fixed account needs a small bounded label or signer list, use
`#[hopper::account]` with bounded dynamic fields. The macro keeps fixed fields
in the zero-copy body and lowers dynamic fields into Hopper's compact
`[u32 len][payload]` tail.

```rust
use hopper::prelude::*;

#[hopper::account(discriminator = 7, version = 1)]
pub struct Multisig<'a> {
    pub threshold: u64,
    pub label: String<'a, 32>,
    pub signers: Vec<'a, Address, 10>,
    pub weights: Vec<'a, u16, 10>,
}
```

For `#[hopper::account]`, this source-level `u64` field is lowered to a
wire-safe fixed-body field (`WireU64`) in the emitted layout. Use wire wrappers
directly in explicit overlay code paths.

`Multisig::new(threshold)` constructs the fixed body, `Multisig::ALLOC_SPACE`
is the maximum body-plus-tail allocation, `Multisig::label(data)` and
`Multisig::signers(data)` borrow compact-tail fields. Generic vectors such as
`weights(data)` return `HopperVec<T, N>`. Setters such as `set_label` /
`push_unique_signer` edit that one field in place and move only the bytes
behind it. Use explicit
`#[hopper::dynamic_account]` plus `#[tail(...)]` when a review should see the
tail split directly. Use `hopper_dynamic_fields!` plus
`#[hopper::state(dynamic_tail = T)]` when you want to name a custom `TailCodec`
payload directly. The generated `MultisigAccountTailExt` trait adds safe owned
getters and mutating helpers on `Account<'info, Multisig>` and
`InitAccount<'info, Multisig>` when the trait is in scope.

## Systems Mode

When the protocol needs layout evolution, field leases, receipts, policy graphs,
foreign account interfaces, or schema-driven clients, opt in explicitly:

```rust
use hopper::systems::*;
```

Systems mode contains:

- `hopper::layout` for headers, layout contracts, fingerprints, and wire maps.
- `hopper::segment` for segment registries and field-level borrow leases.
- `hopper::receipt` for state mutation receipts.
- `hopper::migration` for append-only schema evolution.
- `hopper::interface` for cross-program layout pinning.
- `hopper::schema` for manifests, IDL projection, and generated clients.
- `hopper::policy` for capability policies and protocol-grade guard rails.

The old `hopper_layout!` path remains useful for no-proc-macro builds and
systems examples, but it is no longer the first thing new users need to learn.

## Substrate Mode

When a program needs raw control, opt into the substrate layer explicitly:

```rust
use hopper::substrate::*;
```

This exposes Hopper Runtime types plus Hopper Native account views, raw input
parsing, syscalls, hash helpers, PDA helpers, memory helpers, compute-budget
probes, and verification primitives. It is the right layer for audited hot
paths and benchmark targets. Framework code should stay in the prelude until a
specific instruction needs substrate control.

## Example Order

Read examples in this order:

1. `examples/hopper-counter`
2. `examples/hopper-vault`
3. `examples/hopper-escrow`
4. `examples/hopper-token-2022-vault`
5. `examples/hopper-proc-vault`
6. `examples/hopper-showcase`
7. `examples/hopper-devnet-audit`

The first examples teach success first. The later examples expose why Hopper can
scale into protocol-grade state systems without changing frameworks.
