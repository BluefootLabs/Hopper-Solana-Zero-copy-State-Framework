# Why Hopper

Hopper lets you write Rust programs that update Solana account data in place. In a vault, declare the authority as a signer and use `has_one = authority` on the vault. Hopper checks those constraints before the withdrawal handler runs. The handler decides how much can be withdrawn.

Use `get_mut()?` to borrow the typed account. Each fresh headered borrow validates the current layout. Keep the guard while updating related fields and drop it before a CPI that needs a conflicting borrow. [Vault program](../examples/hopper-vault/src/lib.rs) · [Borrowing account data](MEMORY_ACCESS.md)

## Keep a reviewer list on chain

A note can store its label, reviewers, and body in one account. In the 0.6 source checkout, the generated `push_unique_reviewer` checks the address list in place. A duplicate leaves the list and body untouched. The example handler also increments a revision on each successful call. Adding a new reviewer shifts the existing body once. [Build the tail lab](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/examples/hopper-tail-lab)

## Control which bytes an instruction can change

A pause handler can declare writes to just the pause flag and revision. With `strict_writes`, the bound Hopper context checks the requested byte range when it grants a mutable borrow. The Sentinel example exercises both an allowed update and a refused request for the admin field. Direct native or unsafe code and the effects of downstream CPIs require their own review. [Compiled Sentinel example](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/examples/hopper-sentinel)

For variable-length state, the unreleased 0.6 note example updates its label and body together in the existing allocation. The generated setter preserves the reviewer list and checks the final size before changing bytes. [Dynamic tail guide](DYNAMIC_TAILS.md)

## Declare what programs usually write by hand

These three are in the 0.6 source on `main` and are not yet on crates.io.

- **Records.** Name the records a handler needs. Hopper finds and checks the page accounts that hold them and hands the handler mutable references. The layout that decides which transactions share a write lock is declared once and can be fitted to your own traffic before deployment. [Ledger example](../examples/hopper-record-ledger/README.md)
- **The interface.** The manifest describes the calls a handler makes, the condition under which an optional account is needed, and the change a caller was promised. Generated clients build transactions from it. [Escrow walkthrough](../examples/hopper-escrow/README.md#inspect-a-settlement-before-signing)
- **Results from other programs.** A handler can use what another program checked earlier in the same transaction, without calling it and without an extra account to carry the value. [Guide](INSTRUCTION_INTROSPECTION.md#use-a-verified-value-across-programs)

## What it costs

| Local Mollusk run, 2026-11-27 (sBPF v0) | Hand-written Pinocchio | Hopper raw | Hopper framework |
|---|---:|---:|---:|
| Hello world | 111 CU, 3,160 B | 111 CU, 1,456 B | 127 CU, 1,824 B |
| PDA counter, create | 1,490 CU | 1,517 CU | 1,469 CU |
| PDA counter, update | 1,720 CU | 1,722 CU | 324 CU |
| PDA counter, program size | 6,520 B | 6,632 B | 8,608 B |

The raw counter is the same program as Pinocchio's. The framework counter
checks the signer, the owner, the layout, and the PDA before its handler runs,
and checks the PDA with one hash from the bump stored in the account. One
Mollusk run per instruction on pina's fixtures, built with pina's release
recipe as sBPF v0 (cargo-build-sbf 4.4.0 platform-tools v1.57); the Pinocchio column is pina's hand-written
fixture rebuilt by the same script. The [full table](../bench/framework-comparison/results/RESULTS.txt) carries the
sBPF v3 rows and pina's published Pina, Quasar, and Anchor v2 rows;
`scripts/bench-framework-comparison.py` reproduces it. The September release has a separate set of on-chain measurements. [September devnet transactions](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/84fc445dbe20feb00554cb5a85881ed0cdf35402/audit/devnet-evidence-2026-09-30/framework-fixtures-round12).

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
