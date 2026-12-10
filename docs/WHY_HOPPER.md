# Why Hopper

Hopper lets you write Rust programs that update Solana account data in place. In a vault, declare the authority as a signer and use `has_one = authority` on the vault. Hopper checks those constraints before the withdrawal handler runs. The handler decides how much can be withdrawn.

Declare an account `StateMut<'info, T>` and the handler writes its fields directly: `ctx.accounts.vault.balance.checked_sub_assign(amount)?`. The derive validates the account once and holds it until the handler returns, and nothing else can borrow, close, or resize it in that time. `State<'info, T>` is the read-only form. A held account still signs a CPI (`ctx.sign_as_vault(..)`, with the seeds written once on the field), receives one (`lend_mut`), and is closed after the handler returns (`close = authority`). An account the instruction resizes or migrates is an `Account<'info, T>`: use `get_mut()?` to borrow it, keep the guard while updating related fields, and drop it before a CPI. Each fresh borrow validates the current layout. [Vault program](../examples/hopper-vault/src/lib.rs) · [Borrowing account data](MEMORY_ACCESS.md)

## Keep a reviewer list on chain

A note can store its label, reviewers, and body in one account. In the 0.6 source checkout, the generated `push_unique_reviewer` checks the address list in place. A duplicate leaves the list and body untouched. The example handler also increments a revision on each successful call. Adding a new reviewer shifts the existing body once. [Build the tail lab](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/examples/hopper-tail-lab)

## Control which bytes an instruction can change

A pause handler can declare writes to just the pause flag and revision. With `strict_writes`, the bound Hopper context checks the requested byte range when it grants a mutable borrow. The Sentinel example exercises both an allowed update and a refused request for the admin field. Direct native or unsafe code and the effects of downstream CPIs require their own review. [Compiled Sentinel example](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/examples/hopper-sentinel)

For variable-length state, the unreleased 0.6 note example updates its label and body together in the existing allocation. The generated setter preserves the reviewer list and checks the final size before changing bytes. [Dynamic tail guide](DYNAMIC_TAILS.md)

## Declare what programs usually write by hand

These three are in the 0.6 source on `main` and are not yet on crates.io.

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

On December 9 the development treasury used the fewest CU on eight of ten
instructions, and the vault did so on all four. Both produced the smallest
executables in the five-framework comparison. The default counter updated in
335 CU and the canonical stored-seed counter in 170 CU. The tables below
were measured again on December 10. [December 9 benchmarks](../audit/treasury-cu-2026-12-09/README.md)

| Local Mollusk run, 2026-12-10 (sBPF v0) | Hand-written Pinocchio | Hopper raw | Hopper framework |
|---|---:|---:|---:|
| Hello world | 111 CU, 3,160 B | 105 CU, 1,232 B | 113 CU, 1,464 B |
| PDA counter, create | 1,490 CU | 1,477 CU | 1,463 CU |
| PDA counter, update | 1,720 CU | 336 CU | 335 CU |
| PDA counter, program size | 6,520 B | 5,808 B | 5,112 B |

Both Hopper counters check the PDA with one hash from the bump stored in the
account, which is why their update costs about a fifth of the hand-written
program's. The framework counter also checks the signer, the owner, and the
layout before its handler runs. One Mollusk run per instruction, built as sBPF
v0 with one release recipe (cargo-build-sbf 4.4.0 platform-tools v1.57). The
Hopper programs are Hopper's own, every program logs one line per instruction,
and the Pinocchio column is pina's hand-written program, vendored unmodified
and rebuilt by the same script. The [full table](../bench/framework-comparison/results/RESULTS.txt) carries the
sBPF v3 rows and pina's published Pina, Quasar, and Anchor rows;
`scripts/bench-framework-comparison.py` reproduces it. The September release has a separate set of on-chain measurements. [September devnet transactions](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/84fc445dbe20feb00554cb5a85881ed0cdf35402/audit/devnet-evidence-2026-09-30/framework-fixtures-round12).

| PDA counter, sBPF v3 | Program size | Create | Update |
|---|---:|---:|---:|
| Hopper, seeds on the account, any bump, balance quoted | 3,664 B | 1,351 CU | 170 CU |
| Hopper, seeds on the account, any bump | 3,840 B | 1,472 CU | 170 CU |
| Hopper, seeds on the account, canonical bump | 4,248 B | 3,055 CU | 170 CU |
| Hopper, address hashed | 4,040 B | 1,463 CU | 335 CU |
| Hopper raw | 4,752 B | 1,477 CU | 336 CU |
| Pina 0.25.1, published | 5,384 B | 1,496 CU | 346 CU |
| Pina 0.25.1 with SIMD-0312, published | 5,056 B | 1,505 CU | 346 CU |
| Quasar, published | 12,040 B | 3,471 CU | 338 CU |
| Anchor v2 rc.4, published | 9,408 B | 3,557 CU | 640 CU |
| Pinocchio 0.12.0 by hand, published | 6,504 B | 1,489 CU | 1,719 CU |

The Hopper framework rows are one counter. Every Hopper row takes its
accounts from the table the loader writes, which is the default build. The
published rows are pina's own measurements of each framework at the
versions named, built as sBPF v3 with its toolchain.

The update is the instruction a counter runs for the rest of its life, and
it is the column [seeds stored on the account](WRITING_HOPPER_PROGRAMS.md#seeds-on-the-account)
change: 170 compute units, where the next lowest row is 335. Every check
is still made. The owner, the 16-byte header with its layout fingerprint,
the borrow and the write gate are tested on that path, and the address is
proven by comparing the signer with the authority the account has stored
since creation, where the other rows hash. That account is 57 bytes where
Hopper's hashed one is 25.

Creation is where the rows promise different things. Quasar and Anchor find
the canonical bump on chain, and a Hopper layout that declares seeds
requires it unless it says otherwise: 3,055 compute units here, against
3,471 and 3,557. This benchmark's authority has a canonical bump of 250, so
the five bumps above it are each hashed and tested against the curve. An
authority whose canonical bump is 255, which is half of them, skips all of
that: [on devnet](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/devnet-evidence-2026-12-03/framework-fixtures) one created this counter for 1,508.

Pina and the hand-written Pinocchio program take whichever bump they are
given, and create for 1,496 and 1,489. The three Hopper rows that
do the same, with the same instruction data, create for less: 1,477 raw,
1,463 with the framework and a hashed address, and 1,472 with the seeds
stored. The framework rows also write the 16-byte header and pass the
write gate, and the last one writes the 32-byte seed the update then never
hashes. All three use the System instruction that lamports sent to the
address beforehand cannot block, and all three are smaller than every
published program. Told the balance by the caller, creation costs 1,351
and the program is 3,664 bytes. That row takes eight more bytes of
instruction data than the others, so read its create next to the row below
it.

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
- Hopper 0.5.0 is published; [moving to 0.5](MIGRATION_0_5.md) lists the API
  changes and [moving to 0.6](MIGRATION_0_6.md) what the next release adds.
