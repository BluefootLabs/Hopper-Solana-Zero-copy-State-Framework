# Devnet evidence, 2026-12-03: the 0.6 round

Public devnet (`https://api.devnet.solana.com`, genesis
`EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG`, `solana-core` 4.5.0-rc.1,
feature set 1591744305). Every program was built from commit `553305d` with
a clean tree, deployed fresh by the devnet-only signer
`4sbBUbY71JFeA4kJckBmNnTADiFu4jtu84Gzev52ZEhn`, and dumped from the cluster
before its first transaction and after its last one. Each dump equalled the
local ELF.

220 transactions were fetched again at `finalized`, 109 of them refusals the
runs expected. Nothing failed that should have passed and nothing passed that
should have failed.

| Bundle | What ran | Programs | Transactions | Refusals |
|---|---|---:|---:|---:|
| [`framework-fixtures`](framework-fixtures/README.md) | The seven benchmark fixtures, the exact ELFs `results.json` measured | 7 | 32 | 12 |
| [`token-init`](token-init/README.md) | Mints, token accounts and associated token accounts created by `init`, under SPL Token and Token-2022 | 1 | 63 | 24 |
| [`typed-calls`](typed-calls/README.md) | Calls generated from another program's manifest, typed return values, a held account lent to two calls | 3 | 17 | 6 |
| [`vault`](vault/README.md) | The SOL vault from the README | 1 | 19 | 12 |
| [`tail-lab`](tail-lab/README.md) | In-place tail setters and `#[check]` | 1 | 15 | 6 |
| [`byte-allowance`](byte-allowance/README.md) | Per-delegate allowances with revision checks | 1 | 40 | 24 |
| [`pda-initialization`](pda-initialization/README.md) | Seeded creation that stores the validated bump, and typed reads of it | 1 | 9 | 5 |
| [`canonical-pda`](canonical-pda/README.md) | The five read-only PDA validation modes, same deployment as the row above | 0 | 25 | 20 |

The benchmark numbers hold on a cluster. Hello, every counter increment and
every creation that takes its bump from the client cost exactly what Mollusk
measured for the same ELF: 105 and 113 CU for hello, 185 for the increment
with seeds on the account, 1,488 for its creation and 1,363 with the balance
quoted. The framework-fixtures bundle has the table.

Three things in this round only a cluster can show. The runtime refuses a
quoted balance one lamport short of rent exemption after the program has
accepted it. An address that was sent lamports first is still created, and
the payer adds only the difference. A version 1 transaction runs the
increment for the same 185 CU.

## What was not rerun

The once, ticket-range, indexed-inventory, record-ledger and runtime-choice
runners were not part of this round. Those programs pass their compiled
suites, and their devnet runs are the dated ones already under `audit/`.

## Checking a bundle

Each bundle lists its files in `SHA256SUMS` and the hash of that list in
`BUNDLE.SHA256`. `python scripts/verify-evidence.py` checks all of them. The
programs are still deployed, so `solana program dump <id>` against devnet
gives bytes to compare with the `after-*.so` files here, and every signature
in the tables can be fetched from any devnet RPC.

Signing keys are not in the bundles.
