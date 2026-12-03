# Hopper program measurements

Measure the complete program you intend to deploy: compute units, executable
size, account space, successful balance changes, refusals, and rollback.
Numbers below are dated fixtures, not guarantees for other applications.

Run `python scripts/bench-framework-comparison.py --check-docs` to compare the four developer guide tables with the latest local results JSON. This check also prints the expected table if a guide drifts.

## Hello world and PDA counter, December 1, 2026

Hopper's own hello and counter programs, each written once on the raw tier
and once with the framework, built as sBPF v0 with one release recipe
(cargo-build-sbf 4.4.0 platform-tools v1.57) and run once per instruction in
Mollusk. The Pinocchio column is pina's hand-written program, vendored
unmodified and rebuilt and measured by the same script,
`scripts/bench-framework-comparison.py`. Every program logs one line per
instruction.

| Local Mollusk run, 2026-12-02 (sBPF v0) | Hand-written Pinocchio | Hopper raw | Hopper framework |
|---|---:|---:|---:|
| Hello world | 111 CU, 3,160 B | 105 CU, 1,232 B | 113 CU, 1,464 B |
| PDA counter, create | 1,490 CU | 1,480 CU | 1,479 CU |
| PDA counter, update | 1,720 CU | 338 CU | 353 CU |
| PDA counter, program size | 6,520 B | 5,936 B | 5,848 B |

Five things changed since the November table, and the numbers are not
comparable with it row for row.

- The Hopper programs do the same observable work as the others. Every
  program in pina's table logs one line per counter instruction, about 100
  compute units each. The framework counter logged nothing until this run, so
  its earlier rows were lower than a like-for-like program's. It now logs, and
  its create and update rows rose by that amount.
- The raw counter is no longer a port. It was a line-for-line port of the
  Pinocchio program and cost the same. It is now written the way the raw tier
  allows: it creates the account with `CreateAccountAllowPrefund`, which
  lamports sent to the address beforehand cannot block, and checks the PDA on
  every update with one SHA-256 under the stored bump, after the owner and
  layout checks. The Pinocchio program re-derives the address through the
  syscall on every update, which is most of its 1,720.
- The entry path is shorter. The count-exact entrypoint tests the account
  count once, each instruction builds only the context it uses, and CPI
  wrappers no longer test a syscall result that is always zero. Before the
  logging change this took the framework counter from 8,608 to 7,288 bytes
  and its update from 324 to 279 compute units.
- The framework counter holds its account. The update declares the
  counter `StateMut<'info, Counter>`, so the derive validates it once, keeps
  the exclusive borrow, and the handler adds to the field in place. With
  `Account<'info, Counter>` and `get_mut()` the same program measured 382
  compute units and 7,496 bytes; held, it measured 373 and 7,392.
- Less happens around the handler. The entrypoint takes its accounts from
  the table the loader writes and walks no record, which is now the default
  build, and no longer writes a word into every account record: the length
  an account started with is recorded when a resize, a close or a CPI can
  change it. A context that creates one account reads the Rent sysvar once
  and skips the cache, and the funding account of a create goes into the
  CPI without that record. The framework counter is 353 compute units to
  update, 1,479 to create and 5,848 bytes. With `account-walk`, which
  turns the table off for a runtime that does not write it, the sBPF v3
  build is 359 to update and 5,536 bytes against 353 and 4,776. A
  program whose instructions take at most one account walks in every
  build, because its one record sits at a fixed offset.

The framework counter carries a 16-byte header, so its account is 25 bytes.
Checking that header (discriminator, version, and layout fingerprint), the
write gate, and the borrow byte that keeps a second slot from aliasing the
account are the 15 compute units between the two Hopper update rows.

### sBPF v3, next to the published frameworks

The same script builds every Hopper program as sBPF v3 as well, and the
[full table](bench/framework-comparison/results/RESULTS.txt) prints those
rows next to pina's published table at pina commit `d09c6f379fbf`.

| PDA counter, sBPF v3 | Program size | Create | Update |
|---|---:|---:|---:|
| Hopper, seeds on the account, any bump, balance quoted | 4,432 B | 1,363 CU | 185 CU |
| Hopper, seeds on the account, any bump | 4,648 B | 1,488 CU | 185 CU |
| Hopper, seeds on the account, canonical bump | 5,168 B | 3,160 CU | 185 CU |
| Hopper, address hashed | 4,776 B | 1,479 CU | 353 CU |
| Hopper raw | 4,880 B | 1,480 CU | 338 CU |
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
it is the column [seeds stored on the account](docs/WRITING_HOPPER_PROGRAMS.md#seeds-on-the-account)
change: 185 compute units, where the next lowest row is 338. Every check
is still made. The owner, the 16-byte header with its layout fingerprint,
the borrow and the write gate are tested on that path, and the address is
proven by comparing the signer with the authority the account has stored
since creation, where the other rows hash. That account is 57 bytes where
Hopper's hashed one is 25.

Creation is where the rows promise different things. Quasar and Anchor find
the canonical bump on chain, and a Hopper layout that declares seeds
requires it unless it says otherwise: 3,160 compute units here, against
3,471 and 3,557. This benchmark's authority has a canonical bump of 250, so
the five bumps above it are each hashed and tested against the curve. An
authority whose canonical bump is 255, which is half of them, skips all of
that: [on devnet](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/devnet-evidence-2026-12-03/framework-fixtures) one created this counter for 1,508.

Pina and the hand-written Pinocchio program take whichever bump they are
given, and create for 1,496 and 1,489. The three Hopper rows that
do the same, with the same instruction data, create for less: 1,480 raw,
1,479 with the framework and a hashed address, and 1,488 with the seeds
stored. The framework rows also write the 16-byte header and pass the
write gate, and the last one writes the 32-byte seed the update then never
hashes. All three use the System instruction that lamports sent to the
address beforehand cannot block, and all three are smaller than every
published program. Told the balance by the caller, creation costs 1,363
and the program is 4,432 bytes. That row takes eight more bytes of
instruction data than the others, so read its create next to the row below
it.

The verifier checks the same post-state for every row, at the offsets each
layout puts its bump and count, and that the account `initialize` leaves
holds at least its rent-exempt minimum. Twelve compiled
[tests](bench/framework-comparison/verifier/tests/seeded_counter_sbf.rs) run
the stored-seed refusals.

### The same binaries on devnet, December 3, 2026

The seven Hopper programs in the sBPF v3 table were deployed to devnet and
run there. The runner refuses to deploy an ELF whose SHA-256 is not the one
`results.json` recorded, and dumps each program from the cluster before the
first transaction and after the last.

| PDA counter on devnet | Create | Update |
|---|---:|---:|
| Hopper, seeds on the account, any bump, balance quoted | 1,363 CU | 185 CU |
| Hopper, seeds on the account, any bump | 1,488 CU | 185 CU |
| Hopper, seeds on the account, canonical bump | 1,508 CU | 185 CU |
| Hopper, address hashed | 1,479 CU | 353 CU |
| Hopper raw | 1,480 CU | 338 CU |

Hello world cost 105 compute units from the raw layer and 113 through
`#[program]`. Every figure is the one Mollusk measured, except the canonical
row's creation, which follows the authority: the devnet payer's canonical
bump under that program is 255, so there was nothing to search. A version 1
transaction ran the increment for the same 185.

The run also lands the refusals with real signatures. A stranger's
increment, a second creation and a bump below the canonical one are refused
by the program. A quoted balance of zero is refused by the program, and one
that is a single lamport short is accepted by the program and then refused
by the runtime, which is the guarantee the quoted row leans on. 32
transactions, 12 of them refusals
([evidence](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/devnet-evidence-2026-12-03/framework-fixtures)).
The rest of that day's round, 220 transactions across 15 programs, is in
the [round's index](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/devnet-evidence-2026-12-03).

## Hello world and PDA counter, November 27, 2026

The framework counter in this run and in the September run below logged
nothing, while the Pinocchio program logged one line per instruction. Read
the December table for a like-for-like comparison.

pina's framework-comparison fixtures, rebuilt with the current toolchain
(cargo-build-sbf 4.4.0 platform-tools v1.57, every row as sBPF v0, pina's format) and run once per instruction in
Mollusk. The Pinocchio column is pina's own hand-written fixture, rebuilt and
measured by the same script, `scripts/bench-framework-comparison.py`. A bound account validates the current layout each time it takes a new typed borrow. On this counter, rechecking the header cost 6 CU per update and 64 executable bytes on sBPF v0 relative to the October admission-only experiment.

| Local Mollusk run, 2026-11-27 (sBPF v0) | Hand-written Pinocchio | Hopper raw | Hopper framework |
|---|---:|---:|---:|
| Hello world | 111 CU, 3,160 B | 111 CU, 1,456 B | 127 CU, 1,824 B |
| PDA counter, create | 1,490 CU | 1,517 CU | 1,469 CU |
| PDA counter, update | 1,720 CU | 1,722 CU | 324 CU |
| PDA counter, program size | 6,520 B | 6,632 B | 8,608 B |

The raw counter is the same program as Pinocchio's: a 10-byte account, one
account-creation CPI, and a full PDA derivation on every update. The framework
counter checks the signer, the owner, the layout, and the PDA before its
handler runs, checks the PDA with one hash from the bump stored in the
account, and keeps a 16-byte header, so its account is 25 bytes.
[Coming from Pinocchio](docs/FROM_PINOCCHIO.md) lists the checks the raw
layer makes that Pinocchio leaves out. The [full table](bench/framework-comparison/results/RESULTS.txt) adds the
sBPF v3 rows and pina's published Pina, Quasar, and Anchor v2 rows.

## Hello world and PDA counter: September 30, 2026

pina's framework-comparison fixtures, built with its release recipe and run
once per instruction in Mollusk. The Pinocchio column is pina's own
hand-written fixture, rebuilt and measured by the same script,
`scripts/bench-framework-comparison.py`.

| Program | Hand-written Pinocchio | Hopper raw | Hopper framework |
|---|---:|---:|---:|
| Hello world | 111 CU, 3,160 B | 111 CU, 1,456 B | 127 CU, 1,824 B |
| PDA counter, create | 1,490 CU | 1,514 CU | 1,471 CU |
| PDA counter, update | 1,721 CU | 1,722 CU | 325 CU |
| PDA counter, program size | 6,512 B | 6,608 B | 8,744 B |

The raw counter is the same program as Pinocchio's: a 10-byte account, one
account-creation CPI, and a full PDA derivation on every update. The framework
counter checks the signer, the owner, the layout, and the PDA before its
handler runs, checks the PDA with one hash from the bump stored in the
account, and keeps a 16-byte header, so its account is 25 bytes.
[Coming from Pinocchio](docs/FROM_PINOCCHIO.md) lists the checks the raw
layer makes that Pinocchio leaves out. Deployed to devnet on the same day,
the four Hopper programs were charged exactly these compute units in all
eight transactions ([evidence](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/devnet-evidence-2026-09-30/framework-fixtures-round12)).

## Funded token escrow: September 30, 2026

The escrow example at commit `847a0b0`, deployed fresh to devnet and driven by
the same runner as the September 28 round: 33 finalized transactions, every
touched account compared with its exact expected state, every refusal the
same as before.

| Operation | Compute units | September 28 |
|---|---:|---:|
| Create and fund an offer (two offers) | 6,868 / 6,213 | 7,455 / 7,127 |
| Take, refund the surplus, and close the accounts | 7,836 | 8,707 |
| Cancel, refund the vault, and close the accounts | 3,586 | 4,122 |

The drop comes from the account walk and the builder CPI tier the System and
token builders use now ([evidence](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/devnet-evidence-2026-09-30/escrow-round12)).

## Funded token escrow: September 26, 2026

The classic SPL Token escrow finalized 33 devnet transactions: setup, funding,
settlement, cancellation, surplus donations, and ten expected refusals. Every
transaction matched its complete expected account state. The deployed ELF
matched the locally tested artifact before and after execution.

| Operation | Compute units |
|---|---:|
| Create and fund first offer | 7,222 |
| Create and fund second offer | 7,222 |
| Take offer, refund surplus, and close accounts | 8,403 |
| Cancel, refund vault, and close accounts | 4,118 |

The v0 executable is 41,704 bytes. These fixture measurements include actual
classic-token CPIs and the example's account/mint restrictions. They do not
cover every token extension or every market design.

[Signatures, snapshots, hashes, and compiled tests](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/native-multisig-2026-09-26)
provide the evidence behind the numbers.

## SOL governance and treasury: September 26, 2026

The shared governance/treasury/native run finalized 44 transactions, including
17 expected refusals. Multisig deposit measured 1,537 CU, direct withdrawal
1,301 CU, approved payout execution 679 CU, and treasury withdrawal 551 CU.
Payout execution needs no member signature after approval; its recipient,
amount, time window, revision, and unused state are checked on chain.
These costs apply to the recorded fixture's account and approval counts.

## Named SOL vault: September 25, 2026

The 0.4.0 named-initialization vault finalized 19 devnet transactions with exact
account-state checks. Deposit measured 1,602 CU and withdrawal 240 CU. Read the
[release validation](docs/RELEASE_0_4_VALIDATION.md) for source and artifact scope.

## Reproduce and evaluate

1. Pin program source, dependencies, compiler, SBF target, and cluster features.
2. Build the actual ELF and execute it with realistic account state.
3. Check resulting balances, ownership, data, account closure, and failure rollback.
4. Record successful and rejected instruction costs separately.
5. Hash the deployed artifact and retain finalized transaction receipts.

Optional features and validation choices change cost. Lower compute alone does
not establish correct authorization, token handling, or a safe lifecycle.
Instruction fees, priority fees, and account rent are distinct costs.
