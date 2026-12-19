# Getting Started with Hopper

Start with `examples/hopper-counter` when you want the five-minute path:
`use hopper::prelude::*`, `#[account]`, `#[derive(Accounts)]`, `#[program]`,
`Ctx<T>`, and `ctx.accounts.*`.

This guide walks through the same macro-first shape used by the compiled
`examples/hopper-vault` program. The advanced systems APIs are still available,
but they are not where a new Hopper program should begin.

## Prerequisites

- Rust stable
- `cargo-build-sbf` 4.4.0 or later for SBF builds: `cargo install cargo-build-sbf --locked`. The Solana installer has not included it since Agave 4.5.0. From 4.4.0 it builds sBPF v3 by default, the only format the public clusters deploy.
- Solana CLI for deploys
- A funded Solana keypair when deploying to a live cluster

## Install Hopper

Install the 0.6.0 CLI and use the matching framework release:

```bash
cargo install hopper-cli --version 0.6.0 --locked
hopper init my-vault --template minimal --yes
cd my-vault
```

The generated manifest uses a compatible 0.6 dependency. Pin an exact version
in your application if your release process requires it. It imports the published `hopper-lang` package as the Rust
crate `hopper`:

```toml
[dependencies]
hopper = { package = "hopper-lang", version = "0.6.0", features = ["proc-macros"] }
```

Keep the default features. They hold `simd-0449`, the entry path that reads
the account table the loader writes, and Hopper's compute figures are
measured with it. The 0.6.0 CLI writes `default-features = false` into this
line, which turns the table off; delete that part.

The package is named `hopper-lang` on crates.io because the `hopper` package
name is already occupied by an unrelated crate. The library crate is still
`hopper`, so program code starts with:

```rust
use hopper::prelude::*;
```

These examples target Hopper 0.6.0. Keep the CLI and framework on the same
release line.

When developing against a local framework checkout, use the CLI flag instead of
editing the generated file by hand:

```bash
hopper init my-vault --template minimal --local-path ../Hopper-Solana-Zero-copy-State-Framework --yes
```

## Step 1: Define State

Use `#[account]` on a `#[repr(C)]` struct. The default/headered path writes a
16-byte account header, computes a layout fingerprint, and gives you checked
zero-copy load helpers. Opt-in compact accounts instead store `[disc][body]`
bytes and obtain their layout fingerprint from generated metadata. Fixed
compact layouts require the exact declared size; compact-dynamic layouts accept
extra bytes after the declared minimum prefix, whose semantics remain the
application's responsibility. Multi-byte fields use Hopper's alignment-safe
wire types.

```rust
use hopper::prelude::*;

#[derive(Clone, Copy)]
#[repr(C)]
#[account(discriminator = 1, version = 1)]
pub struct Vault {
    pub authority: Address,
    pub balance: WireU64,
    pub bump: u8,
}
```

Wire integers expose checked helpers so business logic stays direct without
forgetting overflow checks:

```rust
vault.balance.checked_add_assign(amount)?;
vault.balance.checked_sub_assign(amount)?;
```

## Step 2: Define Errors

```rust
hopper_error! {
    base = 6000;
    Unauthorized,
    InsufficientBalance,
    ZeroAmount,
}
```

Use generated errors with `hopper_require!`:

```rust
hopper_require!(amount > 0, ZeroAmount);
```

## Step 3: Define Accounts

`#[derive(Accounts)]` is the first-touch context API. Use `Account<'info, T>`
for existing state, `InitAccount<'info, T>` for accounts being created,
`Signer<'info>` for signers, and `Program<'info, System>` for the System
Program.

```rust
#[derive(Accounts)]
pub struct Initialize<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,

    #[account(init, payer = payer)]
    pub vault: InitAccount<'info, Vault>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Deposit<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    #[account(mut, has_one = authority)]
    pub vault: Account<'info, Vault>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Withdraw<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    #[account(mut, has_one = authority)]
    pub vault: Account<'info, Vault>,
}
```

`init` allocates the layout's own length. Add `space = <bytes>` to ask for
more, and always for a layout that ends in a tail, which has no single size.

For raw accounts, use `UncheckedAccount<'info>`. For accounts owned by the
System Program, use `SystemAccount<'info>`.

## Step 4: Add Handlers

Most program authors work in the `#[program]` module. Hopper emits the tiny
runtime bridge, dispatches from the discriminator bytes, and hands each handler
a typed `Ctx<T>`.

```rust
#[program]
mod vault_program {
    use super::*;

    #[instruction(0)]
    pub fn initialize(ctx: Ctx<Initialize>) -> ProgramResult {
        ctx.init_vault_with(VaultFields { authority: *ctx.accounts.payer.key(), balance: 0, bump: 0 })
    }

    #[instruction(1)]
    pub fn deposit(ctx: Ctx<Deposit>, amount: u64) -> ProgramResult {
        ctx.accounts.deposit(amount)
    }

    #[instruction(2)]
    pub fn withdraw(ctx: Ctx<Withdraw>, amount: u64) -> ProgramResult {
        ctx.accounts.withdraw(amount)
    }
}
```

`ctx.bumps.field_name` is available for seed-derived accounts. Older Hopper
code that calls `ctx.bumps().field_name` still works.

## Step 5: Write Account Logic

Keep handlers thin and put behavior on the accounts struct. `get_mut()` borrows
the zero-copy state, while `as_account()` gives access to lamports and address
metadata.

```rust
impl<'info> Initialize<'info> {
    pub fn initialize(&self) -> ProgramResult {
        let mut vault = self.vault.get_mut_after_init()?;
        vault.set_fields(VaultFields {
            authority: *self.payer.key(),
            balance: 0,
            bump: 0,
        })
    }
}

impl<'info> Deposit<'info> {
    pub fn deposit(&self, amount: u64) -> ProgramResult {
        hopper::hopper_require!(amount > 0, ZeroAmount);

        let authority = self.authority.as_account();
        let vault_account = self.vault.as_account();
        hopper::system::Transfer {
            from: authority,
            to: vault_account,
            lamports: amount,
        }
        .invoke()?;

        self.vault
            .with_mut(|vault| vault.balance.checked_add_assign(amount))
    }
}

impl<'info> Withdraw<'info> {
    pub fn withdraw(&self, amount: u64) -> ProgramResult {
        hopper::hopper_require!(amount > 0, ZeroAmount);

        let mut vault = self.vault.get_mut()?;
        if vault.balance.get() < amount {
            return Err(InsufficientBalance.into());
        }
        vault.balance.checked_sub_assign(amount)?;
        drop(vault);

        let authority = self.authority.as_account();
        let vault_account = self.vault.as_account();

        // The vault is program-owned, so withdraw debits lamports directly
        // after Hopper has validated authority and account layout.
        transfer_lamports(vault_account, authority, amount)
    }
}
```

## Build, Test, and Deploy

Inside a scaffolded Hopper program:

```bash
hopper build --host
hopper test
hopper build
```

`hopper build` defaults to SBF and delegates to `cargo build-sbf`. To deploy a
built program with the Solana CLI:

```bash
solana program deploy target/deploy/my_vault.so
```

The program id comes from `target/deploy/my_vault-keypair.json`, which the build writes. Solana CLI 4.5.0 stops when that file is missing; pass `--program-id` to name another.

Inside this framework repository, the corresponding host checks are:

```bash
cargo check -p hopper-counter --locked
cargo check -p hopper-vault --locked
cargo check -p hopper-escrow --locked
cargo run -p hopper-cli -- publish-check --source-only --full
```

## Inspect with the CLI

The published CLI binary is `hopper`:

```bash
hopper inspect <hex-data>
hopper explain <hex-data>
hopper compat @path/to/layout-v1.json @path/to/layout-v2.json
hopper compat --why @path/to/layout-v1.json @path/to/layout-v2.json
hopper plan @path/to/layout-v1.json @path/to/layout-v2.json
```

The short compatibility/diff/plan commands treat unprefixed arguments as
inline layout JSON. Prefix file paths with `@`.

For manifest-backed workflows, use the manager commands:

```bash
hopper manager summary hopper.manifest.json
hopper manager layouts hopper.manifest.json
hopper manager decode hopper.manifest.json <hex-data>
```

See [CLI_REFERENCE.md](CLI_REFERENCE.md) for the complete command surface.

## The Pipeline

```text
1. Define     #[account] declares layout and schema metadata
2. Bind       #[derive(Accounts)] validates account order and constraints
3. Dispatch   #[program] routes instruction bytes to typed handlers
4. Execute    ctx.accounts.* methods mutate validated zero-copy state
5. Inspect    CLI decodes, explains, diffs, and plans migrations
```

## Next Steps

| Where to go | What you learn |
|---|---|
| [examples/hopper-counter](../examples/hopper-counter/src/lib.rs) | The smallest macro-first program |
| [examples/hopper-vault](../examples/hopper-vault/src/lib.rs) | Full SOL vault matching this guide |
| [examples/hopper-escrow](../examples/hopper-escrow/src/lib.rs) | Multi-instruction escrow shape |
| [examples/hopper-policy-vault](../examples/hopper-policy-vault/src/lib.rs) | Strict, sealed, and raw policy modes |
| [examples/hopper-token-2022-vault](../examples/hopper-token-2022-vault/src/lib.rs) | Token-2022 extension checks |
| [WRITING_HOPPER_PROGRAMS.md](WRITING_HOPPER_PROGRAMS.md) | Authoring patterns and program structure |
| [POLICY_GUARANTEES.md](POLICY_GUARANTEES.md) | Policy modes and safety guarantees |
| [UNSAFE_INVARIANTS.md](UNSAFE_INVARIANTS.md) | Audit ledger for unsafe boundaries |
