# Coming from Pinocchio

Hopper's raw layer works the way Pinocchio does. Account views borrow the loader's input buffer. The counter port below changes imports, account checks, and CPI calls while retaining its wire format. From there you can take as
much of the framework as you want, in the same crate: typed accounts,
generated account checks, `#[program]` dispatch.

## Port it with one command

```sh
hopper port --source programs/counter --out programs/counter-hopper
```

The command reads a crate written for Pinocchio 0.8 to 0.12 and writes the
same program on Hopper's raw layer. The instruction data, the account bytes
and the program's own error codes stay the original's. Deployed as an upgrade
of the original, at its address, the port keeps its clients and the accounts
it created. At a new address it has neither: those accounts belong to the old
program, and their addresses derive from its id. Where a Hopper call refuses
with another code than Pinocchio's, `PORTING.md` says so. Each Pinocchio name
becomes its Hopper name, as
[the table below](#name-by-name) lists, and pinocchio-system and
pinocchio-token builders become Hopper's.

The release comes from the crate's `Cargo.lock`, or from its `Cargo.toml`
when there is no lock file. `PORTING.md` in the new crate lists what the
port left for you and each place where a Hopper call behaves differently,
for the calls the program makes and no others. Build the port and run the
original's tests against it before you deploy it.

On Pinocchio 0.9 and 0.11 the port borrows an owner snapshot from
`read_owner()`. Read it again after a change of owner. The port never wraps
a safe call to `assign` in an unsafe block. It stops the build for you to
check write access, the current owner and the program's authority to make
the change.

The port's entrypoint is `hopper::fast_entrypoint!`, the one a Hopper
program gets. It takes the accounts from the table the loader writes after
the program id, where Pinocchio's walks every account record, so its cost
does not grow with the number of accounts. The [December 18 replay](../audit/upgrade-review-2026-12-18/scorecard.md#direct-pinocchio-ports)
used Agave 4.5.0, Mollusk 0.18.1, `cargo-build-sbf` 4.6.0 and sBPF v3.
This port keeps the original ten-byte counter and its 355,350 lamports of
rent. The managed counter uses a different layout.

| Pina counter | Program bytes | Create CU | Increment CU |
|---|---:|---:|---:|
| Pinocchio 0.12.0 | 5,336 | 1,489 | 1,719 |
| Its port | 5,272 | 1,496 | 1,717 |

The direct vault and treasury ports are larger than the originals.
Compare your own workload before choosing a storage layout.

In the [same 4.6.0 comparison](../audit/upgrade-review-2026-12-18/scorecard.md#counter-refusal-costs)
the port kept the original error and all account data and balances across
13 refusals, including a missing signature, invalid PDA and overflow.

| Refused counter call | 8 accounts | 32 accounts | 64 accounts |
|---|---:|---:|---:|
| Pinocchio 0.12.0 | 85 | 268 | 511 |
| Its port | 18 | 18 | 18 |

A refused call carries no instruction data, so the program stops right after
its entrypoint and those columns measure the entry alone. Pinocchio's walk
takes about 7.6 compute units an account. Mainnet-beta, devnet, testnet and
current test validators write the table. For a runtime that passes the
instruction pointer and writes no table, build with the `account-walk`
feature of `hopper`; its walk takes about 13 compute units an account.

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

The table uses Pinocchio's default entrypoint. Its [r2 build](../audit/member-storage-2026-12-15/scorecard.md)
uses 3,200 bytes, 1,459 CU to create and 1,703 to update. Hopper's default
macro is 72 bytes smaller and its account is one byte shorter.
It accepts prefunded addresses and checks the layout through the address on every update.
The [SOL vault](../audit/header-forms-2026-12-16/README.md) uses 5,928 ELF bytes
against 5,992 for r2. Its 49-byte account requires 455,775 lamports
against 458,350 for the 50-byte r2 account.
The [stored-authority variant](../audit/header-forms-2026-12-16/README.md)
takes 161 CU per update in 2,952 program bytes with a 41-byte account.
Choose a canonical bump when the program must allow only one address per authority.

The raw counter keeps the 10-byte account and is otherwise written the way
the raw tier allows: it creates the account with `CreateAccountAllowPrefund`
and checks the PDA on every increment with one SHA-256 under the stored bump,
where the Pinocchio program re-derives the address through the syscall. That
difference is the update column. Its entrypoint is `fast_entrypoint!`, which
takes the accounts from the table the loader writes after the program id
where `program_entrypoint!` walks the account records, and that is most of
the create column. A line-for-line port, shown below, costs
what the original costs: it measured 1,722 compute units against 1,720 on
2026-11-27. The new macro fixture makes the same one-hash check and stores
no header, for 9 bytes in total. The 0.6.0 layout takes 25 bytes.

## The port, side by side

The increment handler of the Pinocchio counter, condensed:

```rust
use pinocchio::account::AccountView;
use pinocchio::address::Address;
use pinocchio::error::{ProgramError, ProgramResult};

pinocchio::program_entrypoint!(process_instruction);
pinocchio::no_allocator!();
pinocchio::nostd_panic_handler!();

fn increment(program_id: &Address, accounts: &mut [AccountView]) -> ProgramResult {
    let [authority, counter] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if !authority.is_signer() {
        return Err(ProgramError::MissingRequiredSignature);
    }
    if !counter.owned_by(program_id) {
        return Err(ProgramError::IncorrectProgramId);
    }
    let (bump, count) = {
        let data = counter.try_borrow()?;
        if data.len() != 10 || data[0] != 1 {
            return Err(ProgramError::InvalidAccountData);
        }
        (data[1], u64::from_le_bytes(data[2..10].try_into().unwrap()))
    };
    let derived = Address::create_program_address(
        &[b"counter", authority.address().as_ref(), &[bump]],
        program_id,
    )?;
    if counter.address() != &derived {
        return Err(ProgramError::InvalidSeeds);
    }
    let next = count.checked_add(1).ok_or(ProgramError::ArithmeticOverflow)?;
    counter.try_borrow_mut()?[2..10].copy_from_slice(&next.to_le_bytes());
    Ok(())
}
```

The same handler on Hopper's raw layer, with the account described as a
compact state so the length and discriminator checks come from the type:

```rust
use hopper::prelude::{AccountView, Address, ProgramError, ProgramResult, WireU64};

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

#[cfg(target_os = "solana")]
hopper::program_entrypoint!(process_instruction, 3);

/// `[disc = 1][bump][count]`, 10 bytes.
#[derive(Clone, Copy, Debug, Default)]
#[hopper::state(compact, disc = 1)]
#[repr(C)]
pub struct Counter {
    #[bump]
    pub bump: u8,
    pub count: WireU64,
}

fn increment(program_id: &Address, accounts: &[AccountView]) -> ProgramResult {
    let [authority, counter] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if !authority.is_signer() {
        return Err(ProgramError::MissingRequiredSignature);
    }
    if !counter.owned_by(program_id) {
        return Err(ProgramError::IncorrectProgramId);
    }
    let mut state = counter.load_compact_mut::<Counter>()?;
    let derived = hopper::pda::create_program_address(
        &[b"counter", authority.address().as_array(), &[state.bump]],
        program_id,
    )?;
    if counter.address() != &derived {
        return Err(ProgramError::InvalidSeeds);
    }
    state.count.checked_add_assign(1)?;
    Ok(())
}
```

That is the port: the same checks in the same order, with the byte offsets
replaced by a type. It costs what the original costs, because the derivation
syscall is most of both.

## One step past the port

The raw tier has two things the port does not use yet. Both are ordinary
function calls.

```rust
fn count(program_id: &Address, accounts: &[AccountView]) -> ProgramResult {
    let [authority, counter] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    authority.check_signer()?;
    counter.check_owned_by(program_id)?;

    let mut state = counter.load_compact_mut::<Counter>()?;
    hopper::pda::verify_pda_address(
        &[b"counter", authority.address().as_array(), core::slice::from_ref(&state.bump)],
        program_id,
        counter.address(),
    )?;
    state.count.checked_add_assign(1)?;
    Ok(())
}
```

`verify_pda_address` is one SHA-256 and no curve check. It is sound here
because the account is owned by the program and holds a `Counter`, so it can
only have been created by the program's own create instruction, signed with
these seeds. The create instruction uses `CreateAccountAllowPrefund` instead
of `CreateAccount`, so lamports sent to the address beforehand do not stop
the account from being created.

This is the program the table measures:
[`bench/framework-comparison/programs/counter/hopper-substrate`](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/bench/framework-comparison/programs/counter/hopper-substrate/src/lib.rs).
The Pinocchio program it sits next to is pina's hand-written counter,
[as pina had it at the measured commit](https://github.com/pina-rs/pina/blob/aa81c8d1d5816bb932832adce1c5550cd74b6782/benchmarks/framework-comparison/programs/counter/pinocchio/src/lib.rs).

## Name by name

| Pinocchio | Hopper |
|---|---|
| `pinocchio::program_entrypoint!(process)` | `hopper::fast_entrypoint!(process)`, which `hopper port` writes. It reads the loader's account table, so it walks no record and costs the same with any number of accounts. `hopper::program_entrypoint!(process)` has the same handler signature and walks the records, at about 13 CU an account. Either takes `(process, N)` to size the account scratch for at most `N` accounts |
| `pinocchio::lazy_program_entrypoint!` | `hopper::lazy_entrypoint!` |
| `pinocchio::no_allocator!()` and `nostd_panic_handler!()` together | `hopper::nostd_runtime!()`, one line, compiled for the chain target only |
| `pinocchio::no_allocator!()`, `default_allocator!()` | `hopper::no_allocator!()`, `hopper::default_allocator!()` |
| `pinocchio::nostd_panic_handler!()` | `hopper::nostd_panic_handler!()`; the `panic-location` feature reports the file and line |
| `account::AccountView` | `hopper::prelude::AccountView` |
| `address::Address`, `address!` | `hopper::prelude::Address`, `hopper::address!` |
| `error::{ProgramError, ProgramResult}` | `hopper::prelude::{ProgramError, ProgramResult}` |
| `account.try_borrow()`, `try_borrow_mut()` | the same names |
| `Address::create_program_address(seeds, id)` | `hopper::pda::create_program_address(seeds, id)` |
| `Address::find_program_address(seeds, id)` | `hopper::pda::find_program_address(seeds, id)` |
| `instruction::cpi::{Seed, Signer}` | `hopper::cpi::{Seed, Signer}` |
| `cpi::invoke_signed(&ix, &accounts, &signers)` | `hopper::cpi::invoke_signed_borrow_checked(&ix, &accounts, &signers)`, which checks what Pinocchio's does: each account's address, and that no account the instruction writes is borrowed. Ported from 0.11 or 0.12, it also refuses, with `AccountBorrowFailed`, an account the instruction only reads while the program holds it mutably borrowed. `hopper::cpi::invoke_signed` checks more before the call: a read-only account the instruction writes (`Immutable`), one account in two writable places (`AccountBorrowFailed`) and, when no signer seeds are passed, a missing signer. It reports a wrong address as `InvalidAccountData`, where Pinocchio's gives `InvalidArgument` |
| `sysvars::rent::Rent::get()?.try_minimum_balance(n)?` | `hopper::sysvar::Rent::get()?.minimum_balance(n)` |
| `sysvars::clock::Clock::get()?` | `hopper::sysvar::Clock::get()?` |
| `pinocchio_system::instructions::CreateAccount` | `hopper::system::CreateAccount` |
| `pinocchio_token::instructions::TransferChecked` | `hopper::token::TransferChecked` |
| `solana_program_log::log("...")`, `pinocchio_log::log!` | `hopper::msg!("...")` |

A handler receives `&[AccountView]` rather than `&mut [AccountView]`: a view
is a pointer into the input buffer, and every mutation goes through a method
that checks it, so there is nothing to gain from a unique slice.

## What behaves differently

Each of these is a check Pinocchio leaves out, and each costs a few compute
units. They are the difference in the table above.

- **Every resize is checked.** The entrypoint records each account's length
  on entry (one store per account), so `resize` can refuse growth past the
  10 KiB the runtime allows for the instruction. Pinocchio records it only
  with its `account-resize` feature.
- **Rent reads the exemption threshold.** Pinocchio 0.11 reads the rate and
  assumes a threshold of 1.0, which is what every public cluster stores.
  Hopper reads both and is exact under 1.0 and under 2.0, the value Mollusk
  and older test validators still use: there, Hopper funds the rent-exempt
  minimum and the one-field formula funds half of it.
- **Malformed input traps.** A duplicate-account marker that does not name
  an earlier account stops the program instead of producing an aliased view.
  The loader never writes one; the check costs two instructions on entry.
- **A token transfer from an account to itself is refused.** SPL Token
  accepts one and moves nothing, so a program that credits a deposit after it
  would credit tokens it never received. Hopper's token builders refuse one
  account in two writable roles; Pinocchio's pass it through.
- **Mutable borrows consult the write policy.** Hopper can pin an
  instruction to the fields it declares (`#[hopper::context(strict_writes)]`).
  With no policy installed that is one load and a branch per mutable borrow.
  A program that never declares a policy can compile the check out with the
  `unguarded-raw-surfaces` feature.

What stays the same: CPI builders check that no account in the instruction is
borrowed (the same check Pinocchio's builders make) and leave signer and
writable privileges to the runtime, which refuses an escalation before the
callee runs. The checked calls, `hopper::cpi::invoke_signed` and the
`_with_bounds` forms, refuse a read-only account the instruction writes before
the call, and a missing signer when the call passes no signer seeds.

## Where to go next

- **Typed state on the raw path.** `#[hopper::state(compact)]` gives an
  account a one-byte discriminator and a zero-copy body;
  `load_compact_mut::<T>()` checks the length and discriminator and hands
  back the body, and `init_compact_mut::<T>()` stamps a new account and
  returns its zeroed body in one borrow.
- **A cheaper PDA check.** Once an account is known to be owned by your
  program and its layout has validated, `hopper::pda::verify_pda_address(
  &[seed, key, &[bump]], program_id, account.address())` checks its address
  with one SHA-256, about 150 CU, where the derivation syscall costs 1,500.
  It is the check both counters' updates make. For an address with
  no such binding, `verify_pda_address_checked` keeps the curve check.
- **Instruction bytes without a copy.** In 0.6,
  `#[hopper::args]` declares a fixed wire layout once; a raw entrypoint parses
  it with `MyArgs::parse_exact_checked(payload)` and a `#[program]` handler
  accepts `args: &MyArgs`, the same checked borrowed bytes either way. See
  [borrowed arguments](BORROWED_ARGUMENTS.md).
- **The framework path.** `#[derive(Accounts)]` generates the signer,
  owner, seed, and layout checks from the struct, and `#[program]` generates
  the dispatch. The counter written that way has no check in its handlers at
  all. See [the Hopper model](THE_HOPPER_MODEL.md) and
  [writing a program](WRITING_HOPPER_PROGRAMS.md).
- **Tokens.** [The Token-2022 guide](TOKEN_2022_GUIDE.md) covers transfers,
  mints, extensions, and confidential transfers.

## Boundaries to preserve

For instruction bytes, the `#[hopper::args]` path lets you reuse one
fixed wire type across a manual entrypoint and a generated handler. Start with
`MyArgs::parse_exact_checked(payload)`; a `#[hopper::program]` handler can instead
accept `args: &MyArgs` and receive the same checked borrowed representation.
This does not select an account layout or grant access to account state. See
[borrowed arguments](BORROWED_ARGUMENTS.md).

- Checked borrows track live references. Release incompatible data borrows
  before CPI; unsafe access requires satisfying its safety contract.
- Safe resize checks the runtime growth limit relative to entry length.
- Token builders refuse one account in two writable roles. `TokenBatch`
  permits reuse across different instructions and rejects it within one.
- A stored bump and a matching hash do not prove canonicality. Use the
  canonical derivation APIs when account uniqueness requires it.
- Optional write policies constrain tracked writes and CPI delegation within
  their documented coverage. Raw and unchecked operations need separate review.

For the published 0.5 API, see [migration](MIGRATION_0_5.md).
The [readiness guide](RELEASE_READINESS.md) records what was checked for each release.
Run your program's successful and rejected transactions in an SVM and on
devnet, then measure the complete workload.
