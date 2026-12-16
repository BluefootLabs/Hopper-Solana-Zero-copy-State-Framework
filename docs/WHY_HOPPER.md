# Why Hopper

Hopper lets you write Rust programs that update Solana account data in place. In a vault, declare the authority as a signer and use `has_one = authority` on the vault. Hopper checks those constraints before the withdrawal handler runs. The handler decides how much can be withdrawn.

Declare an account `StateMut<'info, T>` and the handler writes its fields directly: `ctx.accounts.vault.balance.checked_sub_assign(amount)?`. The derive validates the account once and holds it until the handler returns, and nothing else can borrow, close, or resize it in that time. `State<'info, T>` is the read-only form. A held account still signs a CPI (`ctx.sign_as_vault(..)`, with the seeds written once on the field), receives one (`lend_mut`), and is closed after the handler returns (`close = authority`). An account the instruction resizes or migrates is an `Account<'info, T>`: use `get_mut()?` to borrow it, keep the guard while updating related fields, and drop it before a CPI. Each fresh borrow validates the current layout. [Vault program](../examples/hopper-vault/src/lib.rs) · [Borrowing account data](MEMORY_ACCESS.md)

## Keep a reviewer list on chain

A note can store its label, reviewers, and body in one account. In 0.6, the generated `push_unique_reviewer` checks the address list in place. A duplicate leaves the list and body untouched. The example handler also increments a revision on each successful call. Adding a new reviewer shifts the existing body once. [Build the tail lab](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/examples/hopper-tail-lab)

## Control which bytes an instruction can change

A pause handler can declare writes to just the pause flag and revision. With `strict_writes`, the bound Hopper context checks the requested byte range when it grants a mutable borrow. The Sentinel example exercises both an allowed update and a refused request for the admin field. Direct native or unsafe code and the effects of downstream CPIs require their own review. [Compiled Sentinel example](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/examples/hopper-sentinel)

For variable-length state, the note example updates its label and body together in the existing allocation. The generated setter preserves the reviewer list and checks the final size before changing bytes. [Dynamic tail guide](DYNAMIC_TAILS.md)

## Declare what programs usually write by hand

These three are new in 0.6.

- Records. Name the records a handler needs. Hopper finds and checks the page accounts that hold them and hands the handler mutable references. The layout that decides which transactions share a write lock is declared once and can be fitted to your own traffic before deployment. [Ledger example](../examples/hopper-record-ledger/README.md)
- The interface. The manifest describes the calls a handler makes, the condition under which an optional account is needed, and the change a caller was promised. Generated clients build transactions from it. [Escrow walkthrough](../examples/hopper-escrow/README.md#inspect-a-settlement-before-signing)
- Results from other programs. A handler can use what another program checked earlier in the same transaction, without calling it and without an extra account to carry the value. [Guide](INSTRUCTION_INTROSPECTION.md#use-a-verified-value-across-programs)

## Token accounts and calls into other programs

Also on `main` for 0.6.

`token::mint` and `token::authority` on a field check a token account. Add `init` and the same line creates it, under SPL Token or Token-2022 and nothing else. `mint::` and `associated_token::` constraints do the same for a mint and for a wallet's associated token account. A derived token account costs about 3,250 compute units to create against the SPL Token program mainnet runs. At an associated token address, `init_if_needed` accepts an existing account on its mint and holder. At every other address, including one derived from your program's seeds, the account must also have no delegate and no close authority, and under Token-2022 none of the MemoTransfer, CpiGuard or ConfidentialTransferAccount extensions. [Fixture](../bench/token-init/program/src/lib.rs) · [Guide](WRITING_HOPPER_PROGRAMS.md#token-accounts-mints-and-associated-token-accounts)

`declare_program!` turns another program's manifest into calls. `desk::cpi::Quote { book, amount }.invoke()?` makes the CPI and returns the `u64` the instruction returns, after checking that the program you called is the one that set the return data and that the length is exact. One round trip costs 1,580 compute units. [Fixture](../bench/typed-calls/client/src/lib.rs) · [Guide](WRITING_HOPPER_PROGRAMS.md#calling-another-program)

The file can be an Anchor IDL, so a program written with Anchor is called the same way: `gate::cpi::QuotePrice { lane, amount, floor }.invoke()?`. Every argument is typed and written as Borsh writes it: a `string` is a `&str`, a `vec` is a slice, an `option` is an `Option`. One round trip through a call read from an IDL costs 1,554 compute units. Into a program written with Anchor, a string, three integers and an option cost 2,908 through the generated call and 2,925 with the same bytes written by hand. [Fixture](../bench/anchor-idl/caller/src/lib.rs) · [Guide](WRITING_HOPPER_PROGRAMS.md#calling-a-program-written-with-anchor)

The IDL's accounts are types too. `ExternalAccount<'info, bridge::accounts::Ledger>` binds an account an Anchor program owns, and its fields are read where they lie: `ledger.fee.get()`, `ledger.plate()?`. Nothing is decoded. Four fields of a 301-byte account cost 355 compute units for the whole instruction, where the Anchor program's own handler takes 3,395 because it decodes the account first. Every field costs 3,134 against 5,455. Offsets written by hand cost 325 for the four fields, 30 fewer than the generated type, which checks the account when it is bound and again when it is viewed. [Fixture](../bench/anchor-idl/caller/src/lib.rs) · [Guide](WRITING_HOPPER_PROGRAMS.md#reading-an-account-an-anchor-program-owns)

## What it costs

Measured on December 15, 2026 with Agave 4.5.0, Mollusk 0.18.1 and
`cargo-build-sbf` 4.6.0. All programs use sBPF v3 and platform-tools v1.57.
Each CU figure is one accepted call. Rent is the balance required at creation
under the [observed network rate](../audit/network-2026-12-14/README.md) of
2,575 lamports per byte, including 128 bytes of overhead.

| Hello, sBPF v3 | Program bytes | CU |
|---|---:|---:|
| Hopper (substrate) | 592 | 105 |
| Hopper (macro) | 736 | 112 |
| Pinocchio (pina reference, rebuilt here) | 2,520 | 111 |

| PDA counter, sBPF v3 | Program bytes | Create CU | Update CU | Account bytes | Rent (lamports) |
|---|---:|---:|---:|---:|---:|
| Hopper (substrate) | 4,680 | 1,469 | 336 | 10 | 355,350 |
| Hopper (macro) | 3,128 | 1,444 | 320 | 9 | 352,775 |
| Hopper (macro, account walk) | 3,832 | 1,469 | 328 | 9 | 352,775 |
| Hopper (macro, stored seeds) | 3,424 | 3,040 | 165 | 50 | 458,350 |
| Hopper (macro, stored seeds, any bump) | 2,952 | 1,454 | 161 | 41 | 435,175 |
| Hopper (macro, stored seeds, any bump, quoted rent) | 2,776 | 1,335 | 165 | 50 | 458,350 |
| Pinocchio (pina reference, rebuilt here) | 5,336 | 1,489 | 1,719 | 10 | 355,350 |

The hashed counter and the any-bump stored-authority counter use `tag0`
and store no header. The canonical and quoted rows keep `tag9`, whose
stored-authority layout requires the exact seed tag `0x5d`. The released 0.6.0 layout keeps its 16-byte header. Changing
the layout of an existing account requires a migration.
The macro hello checks the instruction tag, account count and signature.
The raw hello and Pinocchio reference log without those checks.
The default macro counter checks the owner, the length, the address
derived from its layout's fingerprint, signer, borrow and write permissions. The 32-byte authority saves one hash
per update. A quoted balance takes eight extra instruction bytes.
The runtime rejects an underfunded new account.

[All 17 instructions and account sizes](../audit/header-forms-2026-12-16/README.md#the-grid) · [Reproduce the comparison](../audit/header-forms-2026-12-16/README.md#reproduce)

The escrow example, a real program against the real SPL Token program, took
an offer for 7,836 CU and cancelled one for 3,586 in 33 finalized devnet
transactions on 2026-09-30, every account state and refusal exact
([evidence](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/devnet-evidence-2026-09-30/escrow-round12)). These are measurements of those programs, not a cost
guarantee for yours: measure the complete instruction you ship.

## Start

- [Your first program](FIRST_FIVE_MINUTES.md), then a funded example:
  [token escrow](../examples/hopper-escrow/README.md),
  [SOL vault](../examples/hopper-vault/README.md), or
  [governance and treasury programs](GOVERNANCE_PROGRAMS.md).
- [Coming from Pinocchio](FROM_PINOCCHIO.md): the port, name by name.
- [Moving a program to Hopper](PROGRAM_MIGRATION.md): from an Anchor-style
  program.
- Hopper 0.6.0 is the current release; [moving to 0.6](MIGRATION_0_6.md) lists
  what changes for a program and its clients, and [moving to 0.5](MIGRATION_0_5.md)
  the release before it.
