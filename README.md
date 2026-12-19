# Hopper

[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
![no_std](https://img.shields.io/badge/no__std-yes-green.svg)

**The zero-copy framework for Solana.** Write accounts and handlers the way
you would in Anchor. Hopper checks every account before your handler runs and
hands it the state in place.

```sh
cargo add hopper-lang@0.6.0 --rename hopper --features proc-macros
```

| PDA counter, sBPF v3 | Program bytes | Create CU | Update CU | Account bytes | Rent (lamports) |
|---|---:|---:|---:|---:|---:|
| Hopper (substrate) | 4,680 | 1,469 | 336 | 10 | 355,350 |
| Hopper (macro) | 3,128 | 1,444 | 320 | 9 | 352,775 |
| Hopper (macro, account walk) | 3,832 | 1,469 | 328 | 9 | 352,775 |
| Hopper (macro, stored seeds) | 3,424 | 3,040 | 165 | 50 | 458,350 |
| Hopper (macro, stored seeds, any bump) | 2,952 | 1,454 | 161 | 41 | 435,175 |
| Hopper (macro, stored seeds, any bump, quoted rent) | 2,776 | 1,335 | 165 | 50 | 458,350 |
| Pinocchio (pina reference, rebuilt here) | 5,336 | 1,489 | 1,719 | 10 | 355,350 |

The default counter stores no header. It is 9 bytes, costs 320 CU to
update and needs 352,775 lamports. Its address derives from the layout's
fingerprint, so nothing in the account has to name it. Storing the
authority brings updates to 161 CU at 41 bytes and 435,175 lamports. The
canonical and quoted rows keep the nine-byte header. The
[0.6.0 example below](#the-whole-program) keeps the original 16-byte
header. [Accounts with no header](audit/header-forms-2026-12-16/README.md)

These figures use the unreleased 0.7 workspace. Binding the counter
changes its PDA. The vault and treasury use a different form with six
fingerprint bits in the final byte. These benchmark layouts store no
revision. For PDAs with a fixed seed and one signing authority,
[`SignerTail`](docs/WRITING_HOPPER_PROGRAMS.md#upgrading-a-headerless-account)
can replace the stored key with the full layout ID, a bump and a revision.
The [vault replay](audit/signer-tail-2026-12-16/README.md) added a field
at the same address and stayed at 49 bytes. The tradeoff is a signature
and PDA check on every access, plus a different client decoder.

For new programs, [managed layouts](docs/WRITING_HOPPER_PROGRAMS.md#managed-layouts-for-new-pdas)
select a representation from the declaration. The two macros in
`hopper::managed` bind the layout ID to a new PDA. A program can check
the full address on chain from the stored seeds and creation bump, even
when the original signing account is absent. The ordinary stored-key
load still checks a short tag. In the [49-byte vault replay](audit/origin-cost-2026-12-16/README.md),
a separate full origin check cost **389 CU**. Upgrading the funded vault
in place cost **460 CU**, including the check. Subsequent access to the
upgraded account requires the signer.

If the new body can give back eight bytes, `Revision<Grant, Terms>`
keeps every seed and stores the full new layout ID in those bytes.
The [89-byte grant](audit/managed-revision-2026-12-17/README.md) checked
that the remaining balance could be calculated from two other fields
before replacing it. The upgrade cost **463 CU**. Reading the result
took **442 CU** with just the grant and its bump. Its
[revision fingerprints](audit/revision-snapshots-2026-12-17/README.md#managed-grant-compatibility)
stay the same when the compiler shortens the standalone header.

A [nine-byte counter](audit/shared-revision-2026-12-17/README.md) has no
spare field. `SharedRevision` keeps its address and every count by storing
the full new ID once for the whole group. Add
`revisions = [record = CURRENT]` to `hopper::program_manifest!` and
[regenerate the clients](docs/WRITING_HOPPER_PROGRAMS.md#when-every-value-bit-is-in-use).
Builders supply the record automatically, writable for registration
and read-only for access. All seven clients expose its address and a
[checked reader](audit/revision-snapshots-2026-12-17/README.md) for the counter
and record fetched together. The migrated increment costs 548 CU.
Including the record, rent ties the ten-byte layout at 136 counters
and falls below it from 137. The ordinary counter needs no record.

Keep existing layouts in the program and check a candidate
against the manifest saved at deployment before upgrading.

```sh
hopper schema validate candidate.json --against live.json
```

Add `layout_lock = "deploy/live.json"` to `#[program(...)]` to check
the saved IDs against the types the handlers actually use. Two vault
builds accepted the same 49 bytes with different fingerprints. The
[compile-time check](audit/layout-lock-2026-12-16/README.md) rejected
the replacement and left the original executable byte for byte intact.

For accounts that sign later, use `keep_bump`. The SDK and regenerated
clients [check the saved bump](audit/decoder-parity-2026-12-16/README.md)
before decoding either width of a stored pair.

[What the check covers](docs/CLI_REFERENCE.md#checking-live-layouts) · [CU, program bytes and rent by peer](audit/header-review-2026-12-16/scorecard.md)

The default Hopper counter compiles to **3,128 bytes** against 3,200 for
Pinocchio r2. An update takes 320 CU in Hopper and 1,703 CU in Pinocchio r2.
A [deployment copy](audit/header-forms-2026-12-16/packed.md) of the
counter uses **2,680 bytes and 317 CU** with
`hopper pack --compact-headers --fold-returns --short-loads --share-tails` from this checkout.
Pinocchio r2 packs to 2,760 bytes.

The ordinary SOL vault uses **5,928 bytes**. The [managed vault](audit/revision-snapshots-2026-12-17/scorecard.md#vault)
uses **5,936 bytes**. Both use a 49-byte account and close in **104 CU**.
Pinocchio r2 uses 5,992 bytes and a 50-byte account. With the [write checker
relocations](audit/gate-calls-2026-12-15/README.md), the ordinary vault deploys
in **5,400 bytes** against 5,520 for packed r2 and closes in 102 CU.
[Vault measurements and safety checks](audit/vault-dispatch-2026-12-15/README.md)

The [treasury example](audit/member-storage-2026-12-15/README.md) uses
`PermissionByte` to store a role and its enabled flag in one byte.
Member accounts now use 82 bytes and 540,750 rent-exempt lamports.
Existing two-byte fields require an explicit migration.

The [proposal account](audit/account-tail-2026-12-15/README.md) now uses
**137 bytes and 682,375 lamports** when its number fits in 16 bits and its
amount in 32 bits. Larger values use 147 bytes. Both forms preserve the full
PDA seed. The last byte is the layout's tag, which is never zero, so
zero-filled regrowth fails validation. Under the nine-byte header the
[bump closed the account](audit/seed-boundary-2026-12-16/README.md) the same way.
The standard Pinocchio r2 proposal
uses 148 bytes. Giving r2 the same packing brings it to 138 bytes.
[How to use `seed_pair`](docs/WRITING_HOPPER_PROGRAMS.md#pair-a-number-with-an-immutable-value)

The [0.6.0 counter](audit/counter-size-2026-12-15/history.md) that used
167 CU in a 3,160-byte ELF stores the authority and accepts any valid
nonzero bump. The same variant in this checkout uses **161 CU in 2,952
bytes**. Its account shrank from 57 to 41 bytes. Existing accounts keep
their original layout until migrated.

The December 15 and 16 runs used Agave 4.5.0, Mollusk 0.18.1, `cargo-build-sbf` 4.6.0
and platform-tools v1.57. [Counter details](#the-counter-row-by-row) ·
[All peer measurements](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/audit/account-tail-2026-12-15/scorecard.md)

[Build your first program](docs/FIRST_FIVE_MINUTES.md) ·
[Coming from Anchor](docs/PROGRAM_MIGRATION.md) ·
[Coming from Pinocchio](docs/FROM_PINOCCHIO.md) ·
[The SOL vault](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-vault/README.md) ·
[Built to be audited](#built-to-be-audited)

## The whole program

This is the 0.6.0 version of the stored-seeds, any-bump counter
([0.6.0 source](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/v0.6.0/bench/framework-comparison/programs/counter/hopper-seeded-any/src/lib.rs)).
It builds against Hopper 0.6.0. For a new account using this checkout,
add `fixed_header,` before `seeds` on the struct to reproduce the measured row.
Deployed accounts keep their original layout.

```rust
#![cfg_attr(target_os = "solana", no_std)]

use hopper::prelude::*;
use hopper::substrate::log::log;

hopper::nostd_runtime!();

pub const SEED: &[u8] = b"counter";

#[account(seeds = [SEED, authority: Address], any_bump)]
pub struct Counter {
    pub count: u64,
}

#[derive(Accounts)]
#[instruction(bump: u8)]
pub struct Initialize<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    #[account(init, payer = authority, seeds = [SEED, authority], bump = bump)]
    pub counter: InitAccount<'info, Counter>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Increment<'info> {
    pub authority: Signer<'info>,

    #[account(seeds = [SEED, authority])]
    pub counter: StateMut<'info, Counter>,
}

#[program(profile = "tiny")]
mod counter_program {
    use super::*;

    #[instruction(0)]
    pub fn initialize(_ctx: Ctx<Initialize>, _bump: u8) -> ProgramResult {
        log("Counter initialized");
        Ok(())
    }

    #[instruction(1)]
    pub fn increment(ctx: Ctx<Increment>) -> ProgramResult {
        ctx.accounts.counter.count.checked_add_assign(1)?;
        log("Counter incremented");
        Ok(())
    }
}
```

Before `increment` runs, its context has checked:

1. The instruction carries the two accounts it declares. A shorter list is
   refused before any account is read.
2. `authority` signed.
3. `counter` is writable and this program owns it.
4. Its first 16 bytes are `Counter`'s header: discriminator, version and
   layout fingerprint.
5. Its address. The signer is compared with the authority the account has
   stored since creation, so no hash runs.
6. Nothing else holds `counter`. The handler borrows it for its whole run,
   and a second borrow, a close or a resize is refused until it returns.

`initialize` gets the creation instead. `init` refuses an account that
already holds data, signs the creation with the seeds, and stores the
authority and the bump next to the count. The System program accepting
that signature is what proves the address. `any_bump` lets creation take
the bump the caller sends, as the Pinocchio and Pina counters it is measured
against do. Leave it out and `init` also checks the bump is the canonical
one, so each authority has one counter.

## The counter, row by row

The raw counter uses ten bytes. The measured macro counter uses nine: a bump
and a count, with no header. Its update verifies the address with one hash,
and the first seed of that address ends in the layout's fingerprint.
[Storing the authority](docs/WRITING_HOPPER_PROGRAMS.md#seeds-on-the-account)
lets the program compare the signed key with the one recorded at creation.
The hashed layout checks owner, length, address, signer, borrow and write
permissions. The stored-authority layouts check the final tag or the
header's fingerprint in place of the address.

The canonical variant verifies the canonical bump during creation. The
any-bump variants accept a supplied valid nonzero bump. Quoting the rent balance
adds eight instruction bytes and avoids reading Rent. The program refuses
a zero quote and the runtime rejects a new account below rent exemption.
Account walk uses consecutive records in place of the loader's pointer table.

[Measured creation, update and rent](BENCHMARKS.md) · [Verification and build settings](audit/header-forms-2026-12-16/README.md)

**Hopper 0.6.0 is the current release.** Upgrade the framework, runtime, and
native crates together: every framework crate is 0.6.0, `grillo-manifest`,
`grillo-verifier` and `hopper-topology` are 0.2.0, and `hopper-builtins` is
0.4.1. The release adds
[checked borrowed arguments](docs/BORROWED_ARGUMENTS.md) (declare a wire
layout once, accept `&MyArgs` in a handler or parse it at a raw entrypoint,
nested option and enum values checked without a copy),
[checked borrowed batches](docs/BORROWED_SLICES.md) (`BoundedSlice<'_, T, N>`
straight from the instruction buffer), checked client encoders in Rust,
TypeScript, and Python, and the [function lab](bench/function-lab/README.md),
a deployable program that checks the runtime's own functions against
independent expected values. It also adds held accounts (`State` and
`StateMut`), creation when the context binds, token accounts and mints
created by `init`, seeds stored on the account, layouts written as plain
structs, calls into other programs that return typed values, and error
names in the manifest and the Anchor IDL projection.
[Moving to 0.6](docs/MIGRATION_0_6.md) covers the program and client
changes, and [moving to 0.5](docs/MIGRATION_0_5.md) the release before it.

This checkout is the 0.7.0 workspace. It is not on crates.io yet, so
`cargo add` gives 0.6.0. The [changelog](CHANGELOG.md) lists what main
adds since then, and a program can build against it by path or by git
revision.

## Start with ordinary Rust

Moving an existing program? In a checkout of the unreleased CLI, run
`hopper port --source programs/vault --out programs/vault-hopper`.
Start with **Build blocked** in the new crate's `PORTING.md`. Review the
[porting guide](docs/PROGRAM_MIGRATION.md) and compare
[direct ports and managed programs](audit/upgrade-review-2026-12-18/scorecard.md)
before choosing an account format.

0.6 adds recursively checked borrowed arguments and execution receipts that
invalidate stale self-audit results when source inputs change.
See [release readiness](docs/RELEASE_READINESS.md) for verified gates and open
requirements, and [framework boundaries](docs/FRAMEWORK_BOUNDARIES.md) for
source-pinned comparisons with Pinocchio, Pina, Quasar, and Anchor v2.

```toml
[dependencies]
hopper = { package = "hopper-lang", version = "0.6.0", features = ["proc-macros"] }
```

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

This excerpt is from [the counter](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-counter/src/lib.rs)
and expects an initialized account.
[Your first program](https://hopperzero.dev/docs/first-five) creates one.

`Counter` is a plain struct. The state macro adds `#[repr(C)]`, `Clone` and
`Copy`, and keeps `value` as `WireU64`, an alignment-1 integer with `get()`,
`set()` and checked arithmetic. `StateMut<'info, Counter>` has the derive
check the writable flag, the owner, the layout, and `has_one`, then hold the
account for the handler, which reads and writes its fields in place. While the account is held nothing else can
borrow, close, or resize it, so two `StateMut` fields are always two different
accounts. `State<'info, T>` is the read-only form.

A held account still does what a vault has to do. This is the deposit and the
close from [the SOL vault](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-vault/src/lib.rs):

```rust
#[derive(Accounts)]
pub struct Deposit<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    #[account(has_one = authority)]
    pub vault: StateMut<'info, Vault>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Close<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    #[account(has_one = authority, close = authority)]
    pub vault: StateMut<'info, Vault>,
}

#[instruction(1)]
pub fn deposit(ctx: Ctx<Deposit>, amount: u64) -> Result<u64, ProgramError> {
    hopper::hopper_require!(amount > 0, ZeroAmount);

    let authority = ctx.accounts.authority.as_account();
    ctx.accounts.vault.lend_mut(|vault| {
        hopper::system::Transfer {
            from: authority,
            to: vault,
            lamports: amount,
        }
        .invoke()
    })?;

    ctx.accounts.vault.balance.checked_add_assign(amount)?;
    Ok(ctx.accounts.vault.balance.get())
}

#[instruction(3)]
pub fn close(ctx: Ctx<Close>) -> Result<u64, ProgramError> {
    Ok(ctx.accounts.vault.balance.get())
}
```

- `lend_mut` releases the vault for the one call that writes it, then holds
  it again and checks it is still a `Vault` under the same owner. `lend` is
  the read-only version and releases nothing.
- A field that also declares `seeds = [..], bump` gets
  `ctx.sign_as_<field>(|account, state, signers| ..)`, which builds the
  signer from those seeds. This vault has none.
- Returning `Result<u64, ProgramError>` publishes the `Ok` value as return
  data. The manifest names the type and the TypeScript client gets
  `decodeDepositReturn`.
- `close = authority` pays the vault's lamports to the authority after the
  handler returns `Ok`. If the handler fails, nothing closes.

An account the instruction resizes or migrates stays an `Account<'info, T>`,
borrowed per use with `get()` and `get_mut()`.

### Token accounts

`token::mint` and `token::authority` check an existing token account. On a
field with `init` and `payer` they are what the context creates the account
with, when it binds. This is from
[the token creation fixture](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/bench/token-init/program/src/lib.rs):

```rust
#[derive(Accounts)]
pub struct OpenDerived<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    pub mint: UncheckedAccount<'info>,
    pub holder: UncheckedAccount<'info>,
    #[account(
        init,
        payer = payer,
        seeds = [VAULT_SEED, mint.address().as_array()],
        bump,
        token::mint = mint,
        token::authority = holder,
        token::token_program = token_program,
    )]
    pub vault: UncheckedAccount<'info>,
    pub token_program: Interface<'info, TokenPrograms>,
    pub system_program: Program<'info, System>,
}

#[instruction(2)]
pub fn open_derived(_ctx: Ctx<OpenDerived>) -> ProgramResult {
    Ok(())
}
```

That instruction checks the address, allocates the account under the token
program and initializes it, for about 3,250 compute units against the SPL
Token program mainnet runs. `init_if_needed` recognises an existing token
account at a signing address for 261 compute units. That is `EnsureVault` in
the fixture.

`mint::` constraints create a mint the same way, and `associated_token::`
constraints create a wallet's associated token account. A Token-2022 mint
picks up the `extensions::` constraints on its field.

Three things it will not do:

- Call a program that is not SPL Token or Token-2022. The program comes from
  the constraint, is checked against those two addresses, and has to own the
  mint. If the named field holds any other program, the instruction fails
  with `IncorrectProgramId` before any CPI.
- Guess the size of a Token-2022 account. It asks the token program, so a
  non-transferable mint or a mint with a transfer fee gets an account with
  the extensions it requires.
- Accept an existing account because its mint and holder match. Anyone can
  create a token account at a key they hold, make themselves its close
  authority, and hand it to your program. `init_if_needed` takes an existing
  account only when it has no delegate and no close authority, and under
  Token-2022 none of the MemoTransfer, CpiGuard or
  ConfidentialTransferAccount extensions. That covers every address that is
  not an associated token address, including one derived from your seeds,
  because an earlier holder could have set a close authority and handed the
  account on. An associated token address derives from the wallet, so only
  that holder could have changed the account, and there the mint and the
  holder are enough.

Fourteen compiled [tests](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/bench/framework-comparison/verifier/tests/token_init_sbf.rs)
create each kind of account under SPL Token and Token-2022. They check that
a program that is not a token program, a wrong mint or holder, a delegate
and a close authority are refused. The three Token-2022 extension refusals
are unit tests in `hopper-runtime`.

### Calls that return a value

`declare_program!` reads another program's manifest when yours compiles.
Every instruction in it becomes a struct you fill in and invoke. From
[the calling fixture](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/bench/typed-calls/client/src/lib.rs):

```rust
hopper::declare_program!(
    desk,
    "interfaces/desk.json",
    id = "AiBfWkJ5frntMhX8GqH8Ca1WdvtzobbfNBvuDtDac5Z3"
);

#[derive(Accounts)]
pub struct Ask<'info> {
    pub book: UncheckedAccount<'info>,
    pub desk_program: Program<'info, desk::Id>,
}

#[instruction(0)]
pub fn price(ctx: Ctx<Ask>, amount: u64) -> Result<u64, ProgramError> {
    desk::cpi::Quote {
        book: ctx.accounts.book.as_account(),
        amount,
    }
    .invoke()
}
```

`invoke` makes the CPI, then reads the return data as a `u64`. It fails with
`InvalidAccountData` if no return data was set or more than eight bytes
were, with `IncorrectProgramId` if a program the desk called set it, and
with `AccountDataTooSmall` if fewer than eight bytes were set.

A string, a vector, an optional value or a trailing `&[u8]` is a `&str`, a
slice, an `Option` or a `&[u8]` in the call:
`journal::cpi::Title { book, name: "north" }.invoke()?`. The call keeps the
data on its own stack when the manifest bounds it at 1,024 bytes or fewer,
and takes a buffer of yours through `invoke_in(&mut scratch)` when it does
not.

When porting an Anchor program, the imported IDL can supply both sides of
its fixed account layouts. Read fields through `accounts::<Name>` and write
them by name with `writes::<Name>`. The Drift faucet uses this for its config.
Fixed events in `events::<Name>` emit the original discriminator and fields
in one log segment, so an existing Anchor subscriber can keep listening.
[Faucet example](bench/anchor-idl/README.md#write-an-imported-account-by-name) · [Live subscriber replay](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/audit/whirlpool-wire-2026-12-11/README.md)

The file can also be an Anchor IDL. Then the same call reaches a program
written with Anchor, with the IDL's `address` as the `id`:
`hopper::declare_program!(gate, "idl/gate.json");` and
`gate::cpi::QuotePrice { lane, amount, floor }.invoke()?`. Strings,
vectors and options are typed too, and written as Borsh writes them:
`bridge::cpi::Weigh { lane, plate: "KX-4471", loads: &loads, limit: Some(26_000) }.invoke_in(&mut scratch)?`.
The
[calling fixture](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/bench/anchor-idl/caller/src/lib.rs)
runs against a compiled program written with Anchor, through the IDL
Anchor builds for it.

For an in-place port in 0.6, `#[program(discriminators = "idl/original.json")]`
lets each `#[instruction]` handler inherit its existing Anchor selector. Add
`require_all_instructions` to report any missing handlers at compile time.
An instruction can also translate argument-decoding and account-binding errors
that its original clients handle. In the weighbridge port, Anchor's TypeScript
client reads the same scale after the upgrade and still reports
`ConstraintZero` (2013) on a second initialization. Its original Rust and
TypeScript clients produce identical bytes for 55 calls across all thirteen
instructions. Its six ledger and dial handlers run against accounts written
by both compiled programs. The port borrows strings, vectors of integers and
vectors of structs directly from the instruction bytes.
[Weighbridge migration and measurements](bench/anchor-idl/README.md#replaying-an-existing-anchor-client)

See the [replacement readiness roadmap](docs/REPLACEMENT_READINESS.md) for the migration command, public receipts and open comparisons.

Drift's published token-faucet SDK also ran across an in-place upgrade.
Its original program minted 513 units on a local validator. With the same
config, mint and recipient accounts, the same client minted seven more under
Hopper and transferred authority back. A second run exercised all three
Hopper handlers on public devnet. [Source, costs and transactions](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/audit/port-verification-2026-12-11/README.md)

The IDL's accounts come with it.
`ExternalAccount<'info, bridge::accounts::Ledger>` in a context checks the
owner, the discriminator and the length. Then `ledger.fee.get()` and
`ledger.plate()?` read the fields out of the account's own bytes. Four
fields of a 301-byte account that Anchor wrote cost 355 compute units for
the whole instruction. The Anchor program reading its own account takes
3,395, because it decodes all of it first. The same fields with offsets
written by hand cost 325.

`id` is the address your program calls the desk at.
`Program<'info, desk::Id>` admits only that program's account, and `invoke`
calls only that address. An account your program holds goes into the call
through `lend` or `lend_mut`. The round trip above costs 1,580 compute units.
[The tests](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/bench/framework-comparison/verifier/tests/typed_calls_sbf.rs)
run it between two compiled programs.

### Seeds on the account

A program-derived address is a hash of its seeds, and most programs hash
again on every instruction to check it. An account can keep its seeds
instead. Declare them on the layout and creation stores them. From
[the seeded counter](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/bench/framework-comparison/programs/counter/hopper-seeded/src/lib.rs):

```rust
#[account(seeds = [SEED, authority: Address])]
pub struct Counter {
    pub count: u64,
}

#[derive(Accounts)]
pub struct Increment<'info> {
    pub authority: Signer<'info>,

    #[account(seeds = [SEED, authority])]
    pub counter: StateMut<'info, Counter>,
}
```

`init` on a field with those seeds signs the creation with them and writes
the authority and the bump into the account in the same step, when the
context binds. The System program accepted that signature for this address,
so the stored bytes are the seeds of the address. `Increment` checks the owner and the layout
fingerprint, which show your program created the account, then compares the
signer with the stored authority. No hash runs.

In the December 9 build, updating the counter used 170 CU with
stored seeds and 335 CU with a hash. Storing the authority increases the
account from 25 to 57 bytes. [Counter measurements](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/audit/treasury-cu-2026-12-09/README.md)

The authority and the bump are not fields of `Counter`. They sit after its
fields in the account, and `ctx.accounts.counter.seeds()?` reads them. A
mutable borrow of `Counter` ends where they start, so assigning, copying or
swapping a `Counter` cannot change them. Four more things hold the
comparison up, and each is checked for you:

- Creation requires the canonical bump, so one set of seeds has one account.
- Layouts that declare seeds carry a reserved discriminator that no compact
  account can be given or loaded under, so nothing else your program owns
  passes for one.
- The stored bump is the last byte of the layout and is never zero. An
  account that was cut short and grew back reads zero there, and its seeds
  are refused.
- The seeds a context lists are the layout's. The count, where each stored
  seed sits and every literal constant are compared when your program
  compiles. A named constant is too when the field writes `seeds::stored`,
  and otherwise by a check the compiler removes when it matches.

[The guide](docs/WRITING_HOPPER_PROGRAMS.md#seeds-on-the-account) has the
details, and
[the tests](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/bench/framework-comparison/verifier/tests/seeded_counter_sbf.rs)
run the refusals against the compiled program.

`init` reads the Rent sysvar to fund the account it creates. `rent = <expr>`
on the field funds it with a figure your caller supplies and skips the read,
about 120 compute units. The guide covers when that is safe.

## Declare more than accounts

The three declarations below are new in 0.6.

**Records, wherever they are stored.** A Solana transaction locks every account it writes, so where a program keeps a record decides which users can transact at the same time. Programs usually settle that once, by hand, in their PDA seeds. In Hopper you declare the records and name the ones a handler needs:

```rust
#[hopper::state(disc = 98, indexed(field = balances, lanes = 4))]
pub struct Book {
    pub balances: [WireU64; 16],
}

#[instruction(2)]
#[records_mut(Book.balances, source = issuer[from_id], recipient = issuer[to_id], fees = issuer[fee_id])]
pub fn settle(
    ctx: Ctx<Ledger>,
    from_id: u64,
    to_id: u64,
    fee_id: u64,
    amount: u64,
    fee: u64,
) -> ProgramResult {
    let net = amount
        .checked_sub(fee)
        .ok_or(ProgramError::InvalidInstructionData)?;
    source.checked_sub_assign(amount)?;
    recipient.checked_add_assign(net)?;
    fees.checked_add_assign(fee)
}
```

`source`, `recipient`, and `fees` are mutable references into account data. Hopper works out which page account holds each record and checks that page's address, owner, and layout. The generated TypeScript builder takes the three IDs and adds exactly those pages to the transaction. The placement is part of the layout and is chosen before deployment: `lanes = 4` here, or a table that `hopper-topology` compiles from a sample of your own transactions so that independent users stop sharing a write lock. The handler is the same under every placement. [Ledger program](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-record-ledger/README.md) · [Inventory program with devnet costs](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-indexed-inventory/README.md)

In the working tree, add `fixed_header` to the indexed `Book` declaration
to store 16 balances in **138 bytes**. Each page requires 15,450 fewer
lamports at the benchmark rent rate. The same issuer and record IDs lead
to the same page PDAs. The wire fingerprint and field offsets change, so
migrate existing pages and regenerate the client before switching.
[Page measurements and compatibility tests](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/audit/account-domain-2026-12-15/README.md)

**An interface that follows the handler.** An interface file normally lists the accounts an instruction takes. Hopper's manifest also describes what the handler's source does with them: the token and system calls it makes and the accounts each one uses, the condition under which an optional account is needed, and a change the caller was promised (`#[outcome]`). In the escrow, the maker's refund account matters only when the vault holds more than the quote:

```rust
let refund = hopper::guards::account_when(a.maker_refund, balance > amount_offered)?;
```

The program enforces that condition against the live balance. The generated client reads the same condition from the manifest and can leave the account, and its write lock, out of a transaction that will not use it. [Escrow walkthrough](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-escrow/README.md#inspect-a-settlement-before-signing)

**Results from another program, without a CPI.** When one program has already checked something in a transaction, a later program can use that result. It reads the earlier instruction from the Instructions sysvar, confirms the program and the call, and confirms that no instruction between the two was given write access to the accounts the result depends on. The contract is imported from the issuer's manifest:

```rust
hopper::declare_program!(policy, "interfaces/policy.json", facts { CAPPED_ALLOWANCE });
```

The consumer makes no call into the issuer and needs no extra account to carry the value. [Policy and observer programs](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-derived-facts/README.md) · [Guide](docs/INSTRUCTION_INTROSPECTION.md#use-a-verified-value-across-programs)

## Build the program your users need

| Application | Working starting point |
|---|---|
| Token trading and settlement | [Funded token escrow](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-escrow/README.md): deposit, atomic exchange, cancellation, surplus refunds, and rent recovery |
| SOL custody and payments | [SOL vault](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-vault/README.md): create, deposit through the System Program, and authorized withdrawal |
| Multisig administration | [Bounded multisig](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-bounded-multisig/README.md): member-approved payments, expiring single-use payouts, permissionless execution, and revocation |
| Delegated treasury spending | [Treasury](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-treasury/README.md): real SOL transfers, operator permissions, period budgets, freeze controls, and live-clock cooldowns |

The [application guide](docs/APPLICATION_USE_CASES.md#records-transactions-and-shared-results) has a worked program for each declaration above, with its generated client and recorded transactions.

The escrow example supports classic SPL Token with explicit mint/account
restrictions. The [Token-2022 guide](https://hopperzero.dev/docs/token-2022)
covers the extension-aware APIs, and the
[token lab](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-token-lab/README.md)
exercises shared token operations on both programs, plus Token-2022 extensions, on devnet. The orderbook example stores orders;
a matching engine and exchange settlement are application logic.

For claims, rewards, and asset integrations, start with the
[capability guide](docs/PROGRAM_CAPABILITIES.md). Token CPI, vesting and
distribution math, and Token Metadata helpers are building blocks. Eligibility,
replay protection, marketplace settlement, and Bubblegum integration require
application code.

## One execution stack, from handlers to syscalls

- **Framework:** typed accounts, constraints, value rules on layout fields, dispatch,
  initialization, account closure, migrations, bounded collections, and generated clients.
- **Runtime:** checked account borrows, PDA helpers that also run in plain unit
  tests, CPI validation, and optional policies restricting tracked data and
  lamport writes.
- **Native:** loader-memory parsing, duplicate-account resolution, entrypoints,
  Solana syscalls, a heap allocator that uses a requested heap frame, SlotHashes
  lookup by slot, panics that report file and line, and explicit low-level APIs.

`hopper-native` has no crate dependencies. `hopper-runtime` uses that native
layer directly. Application programs run on Solana's SVM; no off-chain service
is required to authorize their ordinary instructions or execute transfers.
Host tools generate clients, inspect accounts, and collect evidence.

[The execution model](docs/THE_HOPPER_MODEL.md) separates generated admission
checks, handler logic, optional policies, and Solana's runtime enforcement.
Hopper uses Rust and Cargo; its macros do not introduce a separate language or VM.
Scalar handler arguments are decoded values; the `&MyArgs` integration of 0.6
borrows a checked wire layout directly. Borrowed account state, borrowed
argument APIs, and dynamic-field codecs each have their own copying behavior.

Programs can [inspect prior calls on chain](docs/INSTRUCTION_INTROSPECTION.md),
including their data, account identities, and instruction privileges, using
caller-owned scratch buffers. Applications keep authorization and transfer
outcome checks explicit.

SOL wallet deposits invoke the System Program. SPL Token balances change through
the appropriate token program. A program may directly debit lamports only from
accounts it owns. Zero-copy account access does not bypass those runtime rules.

## Choose the state contract you need

Headered accounts validate owner, discriminator, version, and layout identity.
Compact accounts use an explicit discriminator and size contract. Bounded
strings and vectors keep variable data controlled; segment borrows let handlers
work with selected fields without copying an entire account.

In the [tail lab](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-tail-lab/README.md), a note stores a label, reviewers, and a body in one account. A generated setter appends a unique reviewer using a borrowed address list. Another updates the label and body together while preserving the reviewers.

Hopper 0.6 also provides [composable borrowed argument validation](docs/BORROWED_ARGUMENTS.md):
checked parsers follow aliases, arrays, nested layouts, and present optional
values. Choose exact-length payloads or an explicit borrowed tail, while keeping
instruction arguments in their original buffer.

Optional write policies constrain Hopper-tracked accesses within the program.
They do not sandbox arbitrary downstream programs, create byte-level transaction
parallelism, or guarantee a fee discount. Solana locks writable accounts.

## Built to be audited

Hopper writes down what your program declares and compares it between
releases. `grillo authority-diff old.manifest.json new.manifest.json` fails
when an upgrade drops a signer, makes an account writable, widens a write
range, or loosens a value rule on a stored field. The rules themselves are
one attribute on the field:

```rust
#[check(value >= 1 && value <= 10)]
pub tier: u8,
```

The repository retains the verification archives separately from the library
download. The framework holds itself to the same standard. `audit/UNSAFE_MAP.md`
lists every `unsafe` site in Hopper with the justification written next to
it, the tests that reach it, and a hash of its code, and CI fails when a
site has no reasoning of its own or runs on the host without a test that
reaches it. A review ledger ties each sign-off to the code that was read
and flags anything edited since. `audit/api/` locks the signature of every
public item, and `scripts/api-lock.py --against-published` names the
version the next release needs, including the breaks cargo-semver-checks
does not see. Hopper has not had an independent security audit; the
[self-audit guide](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/SELF_AUDIT.md)
covers what these checks prove and what they do not.

## Tested programs and inspectable results

The 0.6 code ran on devnet on December 3, 2026. Fifteen programs were
deployed from one clean commit and sent **220 finalized transactions**, 109
of them refusals that were supposed to happen. The seven benchmark binaries
cost on the cluster what the local run measured for that build: 185 compute
units for the increment, 1,488 for the creation, 1,363 with the balance
quoted. The tables above are from the build a day later, two to four units
lower. `init`
created mints, token accounts and associated token accounts under SPL Token
and Token-2022, and a program called another through the module generated
from its manifest and read typed values back. Every program was dumped from
the cluster before and after its run and matched the local ELF.
[Inspect the round](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/devnet-evidence-2026-12-03).

The funded escrow completed **33 finalized devnet transactions** on September 26,
2026, with full expected account-state checks and matching deployed ELF bytes
before and after the run. Its local compiled tests also exercise token CPI
rollback. The named SOL vault completed 19 finalized devnet transactions. The latest
governance/treasury/native run finalized 44 transactions, and four further
transactions verified direct and nested CPI return data.
[Inspect the patch and program validation](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/native-multisig-2026-09-26).
See [program measurements](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/BENCHMARKS.md) and
[release status](https://hopperzero.dev/docs/release-status) for scope and artifacts.

Native instruction inspection passed 11 finalized devnet transactions, and
[token receipt policies](docs/TOKEN_RECEIPTS.md) passed a separate 34-transaction
run. Those dated results and the later token-lab runs document specific fixtures;
they are not a whole-framework security audit. Repository examples are not
published crates. See the [0.4 release record](docs/RELEASE_0_4_VALIDATION.md)
for earlier package lineage.

## Documentation

- [Program architecture](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/ARCHITECTURE.md)
- [Writing handlers and accounts](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/WRITING_HOPPER_PROGRAMS.md)
- [Token escrow](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-escrow/README.md)
- [Governance and treasury programs](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/GOVERNANCE_PROGRAMS.md)
- [Bounded fields](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/BOUNDED_FIELDS.md) and [dynamic tails](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/DYNAMIC_TAILS.md)
- [On-chain write policies](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/ONCHAIN_BYTE_POLICIES.md)
- [Capabilities and integration boundaries](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/PROGRAM_CAPABILITIES.md)
- [Safety and unsafe invariants](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/UNSAFE_INVARIANTS.md)
- [Self-audit](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/SELF_AUDIT.md), the [unsafe map](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/audit/UNSAFE_MAP.md), and the [public API lock](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/api)
- [Token-2022, including confidential transfers](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/TOKEN_2022_GUIDE.md)
- [Moving to 0.5](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/MIGRATION_0_5.md)

Hopper is licensed under [Apache-2.0](LICENSE), every crate of it. Copyright
Boobies Interactive LLC, doing business as [Bluefoot Labs](https://www.bluefootlabs.xyz/).
The names are covered by the [trademark policy](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/TRADEMARKS.md).
See [security reporting](SECURITY.md) before disclosing a vulnerability.
