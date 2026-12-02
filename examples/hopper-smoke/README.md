# hopper-smoke

A single macro-first program that exercises a broad slice of the Hopper
framework end to end. It includes compiled-SBF coverage and retains a
historical devnet run from an earlier build.

## What it exercises

| Feature | Where |
|---|---|
| `#[account]` versioned zero-copy layout + 16-byte header | `Vault` |
| `#[derive(Accounts)]` constraints: `init`, `payer`, `space`, `mut`, `signer`, `has_one`, `close` | contexts |
| `#[program]` dispatch with typed handler args | `smoke_program` |
| System `CreateAccount` CPI (account init) | `initialize` |
| System `Transfer` CPI | `deposit` |
| Clock sysvar via the native syscall path | `get_clock()` |
| Typed, zero-alloc event through `sol_log_data` | `DepositEvent` |
| Checked arithmetic (no silent overflow) | all handlers |
| Program-owned lamport debit | `withdraw` |
| `close` constraint (zero data, refund lamports) | `close` |
| `strict_writes` static write policy from `mut(balance)` | `Withdraw` |
| Self-describing tx: Ok-only `emit_touch_map` opt-in | `Withdraw` |

Tags 0 to 3 initialize, deposit, withdraw, and close. Tag 4 emits a receipt, tag 5 increments the counter, and tags 6 to 7 create and migrate a note. Tags 8 to 9 check a caller-specified counter increment or deposit credit.

## Caller-specified field outcomes

The unreleased framework can make a named state change part of the instruction a caller signs. Both deposit handlers call the same Rust method, which transfers lamports through the System Program and updates the vault.

```rust
#[instruction(9)]
#[outcome(credit(vault.balance) = expected_credit)]
pub fn deposit_checked(ctx: Ctx<Deposit>, amount: u64, expected_credit: u64) -> ProgramResult {
    ctx.accounts.deposit(amount)
}
```

With `amount = 11` and `expected_credit = 10`, the deposit body can succeed and the instruction still returns `InvalidAccountData`. Solana rolls back the transaction when that error reaches the top level. The field being checked here is the program's recorded balance. A contract about an external token account would also need to observe that account.

- `credit(role.field) = arg` and `debit(role.field) = arg` require an exact, nonnegative change in a wire-integer field. Supply the corresponding native integer argument.
- `equals(role.field) = arg` compares the final field to an instruction argument of a compatible type. Separate clauses with commas to require them together.
- For a handler consisting of one `ctx.accounts.role.with_mut(...)` call, the generated check can use the existing typed borrow. Across helpers and CPIs, Hopper retains each observed scalar, releases its borrow, and checks the original account binding, owner and layout on return. Handler errors propagate before outcome checks.

The interval starts after typed account binding and ends on successful return from the handler. A later instruction can change the same field again. Use a trusted source manifest matching the deployed program when interpreting `describeInstructionCalls(ix, programId).outcomes`. It returns the account key and a copy of the expected operand bytes when the argument has a statically known position. For fields described by the manifest it also returns the layout fingerprint, field type, byte offset and size. The [Lighthouse comparison](../../scripts/compare-field-outcomes-devnet.cjs) uses those locations to check the ordinary handlers independently.

On public devnet, checking the counter added 32 CU (725 to 757). Checking the deposit added 76 CU (1,946 to 2,022). An eleven-lamport deposit with a requested ten-unit credit reached the System Program, returned `InvalidAccountData`, and preserved the depositor's lamports, the vault's lamports, and all vault bytes. The separate fee payer paid the transaction fee. Another transaction successfully incremented the counter again after a checked bump. [Nine finalized transactions](../../audit/field-outcomes-2026-11-28/evidence.json) · [Rejected deposit on Explorer](https://explorer.solana.com/tx/3nzqxUR8tyD6MweHkysiv8fgdk7Ac5UrtvQ6AGJeNerMtJUNiN4PJuQpaJq7SKQ2qkYuyM3H39RrwJBwSdYoKmQP?cluster=devnet)

The November 28 sBPF v3 build was 45,560 bytes. Its SHA-256 was `48d7d73b601dc1e268ef38faf377ae92b30c0c4d4c7ddc575d44926f53626b2d`. The runner compared the deployed bytes with the local ELF before and after the finalized transactions. The read-only comparison can run against the same deployment with a newly generated TypeScript SDK and the public evidence file. [Devnet deployment](https://explorer.solana.com/tx/5b9QtrAMzDdvi9eiiwMARJSqz2EHMdexFkFbgJ6FRcJR1ZmW7XsTUSxTNXNr35ph51C52DFaQuuyRYEeSfCQ1XBw?cluster=devnet) · [On-chain test runner](../../scripts/test-field-outcomes-devnet.cjs)

## Build

```sh
cargo build-sbf            # emits target/deploy/hopper_smoke.so
```

This example enables the `touch-map` feature. Each context opts into emission independently.

## Self-describing withdraw (touch map)

`Withdraw` opts in via `#[accounts(strict_writes, emit_touch_map)]`. On
every **successful** withdraw the generated dispatcher emits the
instruction's touch map as one `sol_log_data` record (`Program data:`
log line, magic `0x7A`, version `0x01`): `W slot 1 [48..56)`, a Write
of the vault's `balance` field bytes, which is exactly what the handler
does through the `mut(balance)` segment lease. A **failed** withdraw
emits nothing (the emit is routed on the handler's Ok path only), so a
rolled-back instruction never advertises effects it did not keep.
`hopper tx explain <signature>` decodes the record from the transaction
log stream with field-level joins.

The loop is proven end-to-end by `tests/touch_map_e2e.rs`, which runs
the compiled `.so` in an in-process SVM (Mollusk via `hopper-test`),
captures the log stream, and decodes it the way `hopper tx explain`
does:

```sh
cargo build-sbf                 # build the artifact first
cargo test -p hopper-smoke      # e2e: one record on Ok, zero on Err
```

## Historical devnet evidence

The deployment below used an earlier 20,280-byte build.
It was deployed from authority
`HoppRy1HbNcHus9rmubDdXejDqAmhi55AURiCrq6tvxT`:

- **Program id:** `2YPBvKJ8h37bUEFBrmytzNuKfUJ5Q2o2tkTiqRCZdjme`
- **SBF size:** 20 280 bytes

A full `initialize → deposit → withdraw` run confirmed on devnet
(vault `5wa4qMWu1TTtbnxQdnwNRpEaAyuK6PvWQzUCKGSD2DBQ`):

| Instruction | Result | Signature |
|---|---|---|
| initialize | header `disc=7 ver=1`, layout_id `60 62 67 a6 bb e3 18 f7`, `created_at=1781532581` | `4Q16FuwMASHsZazmubGUcLX8M8b53vbV4f7Kq3sxbo8YNP9XjmLa8wAZ9tpkoW7gpsEhkwReXeGP7XueVQ8GnMYU` |
| deposit 0.01 SOL | `balance=10000000 deposits=1` | `517g1QF95FaZuQZCejc9d5yhc5FYWAL6PczQD5HxbLd2f9Q3GJZKM9rbc1nZhJFhowWZMsdsWJeBZcAQXzdHNHk3` |
| withdraw 0.004 SOL | `balance=6000000` | `5EF3pcbBZNpoSxE5hSRch9zaMd4iYRW2xgM8DZhcahpLPtAYTqEF3Eqpmjt1jnExfqCjoHoNLw1v7egAwhCPcZHq` |

This headered account's `layout_id` is its SHA-256 layout fingerprint, so a
client can verify the expected struct shape before reading fields. Compact and
external accounts use their separate identity contracts.
