# Hopper

[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-MIT)
![no_std](https://img.shields.io/badge/no__std-yes-green.svg)

**Build Solana programs in Rust with typed, zero-copy accounts.** Declare which accounts must sign and which accounts a handler can update. Hopper checks those constraints and lets your handler borrow its state directly from account data.

[Build your first program](docs/FIRST_FIVE_MINUTES.md) or follow the [SOL vault](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-vault/README.md) through deposits and withdrawals.

| Local Mollusk run, 2026-11-27 (sBPF v0) | Hand-written Pinocchio | Hopper raw | Hopper framework |
|---|---:|---:|---:|
| Hello world | 111 CU, 3,160 B | 111 CU, 1,456 B | 127 CU, 1,824 B |
| PDA counter, create | 1,490 CU | 1,517 CU | 1,469 CU |
| PDA counter, update | 1,720 CU | 1,722 CU | 324 CU |
| PDA counter, program size | 6,520 B | 6,632 B | 8,608 B |

The raw implementations match on hello-world CU and differ on counter creation and updates. The
framework generates the signer, owner, layout, and PDA checks and still comes
in under the hand-written program on the update, because it checks the bump
stored in the account with one hash instead of re-deriving the address.
Every row is one Mollusk run per instruction on pina's fixtures, built with
pina's release recipe as sBPF v0 (cargo-build-sbf 4.4.0 platform-tools v1.57); the Pinocchio column is pina's own
hand-written fixture rebuilt by the same script, and pina's published table
adds Pina, Quasar, and Anchor v2 rows ([the full table](bench/framework-comparison/results/RESULTS.txt),
[why Hopper](docs/WHY_HOPPER.md), [coming from Pinocchio](docs/FROM_PINOCCHIO.md)).
The September release has a separate set of on-chain measurements. [September devnet transactions](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/84fc445dbe20feb00554cb5a85881ed0cdf35402/audit/devnet-evidence-2026-09-30/framework-fixtures-round12).

**Hopper 0.5.0 is published.** Upgrade the framework, runtime, and native
crates together; [the migration guide](docs/MIGRATION_0_5.md) lists the API
changes and [0.5 validation](docs/RELEASE_0_5_VALIDATION.md) the tests and
registry checks behind it. The workspace targets **0.6.0**, which adds
[checked borrowed arguments](docs/BORROWED_ARGUMENTS.md) (declare a wire
layout once, accept `&MyArgs` in a handler or parse it at a raw entrypoint,
nested option and enum values checked without a copy),
[checked borrowed batches](docs/BORROWED_SLICES.md) (`BoundedSlice<'_, T, N>`
straight from the instruction buffer), checked client encoders in Rust,
TypeScript, and Python, and the [function lab](bench/function-lab/README.md),
a deployable program that checks the runtime's own functions against
independent expected values. [Moving to 0.6](docs/MIGRATION_0_6.md) covers the
client changes; these APIs are on `main` and not yet on crates.io.

## Start with ordinary Rust

The next release adds recursively checked borrowed arguments and execution
receipts that invalidate stale self-audit results when source inputs change.
See [release readiness](docs/RELEASE_READINESS.md) for verified gates and open
requirements, and [framework boundaries](docs/FRAMEWORK_BOUNDARIES.md) for
source-pinned comparisons with Pinocchio, Pina, Quasar, and Anchor v2.

```toml
[dependencies]
hopper = { package = "hopper-lang", version = "0.5.0", features = ["proc-macros"] }
```

```rust
use hopper::prelude::*;

#[derive(Clone, Copy)]
#[repr(C)]
#[account(discriminator = 1, version = 1)]
pub struct Counter {
    pub authority: Address,
    pub value: WireU64,
}

#[derive(Accounts)]
pub struct Increment<'info> {
    #[account(mut, has_one = authority)]
    pub counter: Account<'info, Counter>,
    pub authority: Signer<'info>,
}

#[program(profile = "tiny")]
mod counter_program {
    use super::*;

    #[instruction(0)]
    pub fn increment(ctx: Ctx<Increment>) -> ProgramResult {
        let mut counter = ctx.accounts.counter.get_mut()?;
        counter.value.checked_add_assign(1)?;
        Ok(())
    }
}
```

This excerpt from [the counter](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-counter/src/lib.rs) expects
initialized state. Read [your first program](https://hopperzero.dev/docs/first-five), then follow a
funded example through its account creation, authorization, transfers, and tests.

## Declare more than accounts

The three declarations below are in the 0.6 source on `main` and are not yet on crates.io.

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
Scalar handler arguments are decoded values; the unreleased `&MyArgs` integration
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

In the unreleased [tail lab](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-tail-lab/README.md), a note stores a label, reviewers, and a body in one account. A generated setter appends a unique reviewer using a borrowed address list. Another updates the label and body together while preserving the reviewers.

The unreleased source also provides [composable borrowed argument validation](docs/BORROWED_ARGUMENTS.md):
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

The funded escrow completed **33 finalized devnet transactions** on September 26,
2026, with full expected account-state checks and matching deployed ELF bytes
before and after the run. Its local compiled tests also exercise token CPI
rollback. The named SOL vault completed 19 finalized devnet transactions. The latest
governance/treasury/native run finalized 44 transactions, and four further
transactions verified direct and nested CPI return data.
[Inspect the patch and program validation](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/native-multisig-2026-09-26).
See [program measurements](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/BENCHMARKS.md) and
[release status](https://hopperzero.dev/docs/release-status) for scope and artifacts.

Hopper 0.5 includes the native and runtime borrow fixes, token builders and
extension initialization, bounded token batches, and on-chain inspection APIs.
Upgrade all crates exposing native or runtime types together. The macro crates
also use the 0.5 line because their expansions target those APIs. `grillo-*` and
`hopper-topology` use 0.1.1; unchanged `hopper-builtins` remains 0.4.0.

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

Framework code is licensed under MIT OR Apache-2.0 unless a component states
otherwise. See [security reporting](SECURITY.md) before disclosing a vulnerability.
