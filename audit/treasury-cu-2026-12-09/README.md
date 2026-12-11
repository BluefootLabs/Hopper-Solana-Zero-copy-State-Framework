# Treasury compute and zero-copy instruction binding, December 9, 2026

## December 11 treasury replay

We replayed hello, vault and treasury in all five frameworks after adding
fixed-layout writers. All twelve pinned peer binaries matched their recorded
hashes and CU. Hopper's macro hello measured 112 CU, its guardian/admin pause
66/63 CU and its deposit 1,227 CU. The best peers used 111, 65/62 and 1,217.
Six alternatives tried different deposit capacity checks, pause normalization
and authority selection. The best alternative tied the control. The treasury
remains 21,200 bytes and leads on eight of ten instructions.
[All seven builds, both signers and fifteen fixture replays](fixed-write-replay-2026-12-11.json)

The control rebuilt to 21,208 bytes. We tried four variations of the pause and deposit conditions. Combining the two deposit checks removed eight bytes and kept the control's CU on all ten instructions. The workspace executable measured 21,200 bytes. Six local treasury tests passed, including both pause authorities, maximum deposits, error ordering and balance rollback. [Expressions, executable hashes and all ten rows](deposit-conditions-2026-12-11.json)

The same executable ran all ten instructions on public devnet. Dumps before and after the run matched the workspace build. All ten CU readings matched the local verifier. The second member approved the proposal, execution transferred 250,000 lamports and removal closed the voting member account. [Finalized transactions and account bytes](devnet-2026-12-11.json)

## December 9 local treasury replay

The December 9 treasury was **21,208 bytes**, 424 below handwritten Pinocchio.
Deposit uses **1,227 CU**. Adding a positive unsigned amount without overflow
must strictly increase the stored total. The handler checks that condition on
the success path and preserves the three existing errors in their original
order on refusal. Both signer flows reproduced the other nine readings.
Quasar leads by 1 CU on pause for either signer and 10 CU on deposit.
[Compiled trials and full signer flows](deposit.json)

A fresh local Agave ledger ran the same 21,208-byte ELF. Its deposit used
1,227 CU, transferred 1,000,000 lamports and increased the stored total by
exactly that amount. Zero and overflowing deposits left the balance and
account bytes intact. The installed ELF matched the measured SHA-256.
[Validator transactions](local-deposit.json) · [Local client](local-deposit.cjs)

To reproduce locally, create a disposable keypair with `solana-keygen`.
Start `solana-test-validator --rpc-port 21367 --ledger <fresh-directory> --mint <keypair-pubkey> --bpf-program 8VWGXJZJJy9gRVtkNc8AfbwHwXkoAUbuaGeohRZC9SjC <treasury_hopper.so>`.
With `@solana/web3.js` available to Node, run `node audit/treasury-cu-2026-12-09/local-deposit.cjs <keypair.json>`.

The previous treasury was 21,232 bytes.
Guardian pause uses **66 CU** and admin pause uses **63 CU**. Quasar takes
65 and 62 respectively. Both Hopper paths saved one CU by normalizing the
instruction's pause byte using the carry into bit eight. The same flow
reproduced the other nine counts below, including initialization at 1,401 CU
and deposit at 1,229 CU. The verifier also exercised all 256 pause bytes.
[Current ELF hash, signer results and verifier arguments](pause.json)

Checking the guardian first gave 63 CU for the guardian and 66 for the admin.
The selected implementation improves both. Copying the first two account
pointers into a local array yielded a smaller treasury but raised deposit to
1,231 CU. The measurements below and the public devnet receipt describe the
preceding build.

Seven more variants ran through both signer flows. Moving signer/writable
failure handling to a cold function reduced deposit by 1 CU, but raised pause
by 1 CU for each signer and grew the ELF by 888 bytes. Moving the held-account
failure path instead saved 312 bytes and added 1 CU to proposal execution.
Inlining the deposit dispatcher cost 1 CU on both deposit and pause. Both
control builds reproduced the current ELF hash and all ten CU readings.
The current build keeps its eight instruction leads. [All trial hashes, sizes and CU](dispatch-trials.json)

Ten further variants tested the pause authority check and the System transfer
path against the same control. Outlining all `require!` failures matched Quasar's
65 CU for the guardian, kept the admin at 63, added 46 CU to proposal approval
and grew the binary by 408 bytes. Changing only the pause refusal preserved both
original signer costs. Changing the order or grouping of the transfer borrow
checks left deposit at 1,229 CU. None improved the full flow without a
regression. The checked-in treasury still leads eight of ten rows. The vault
replay retained all four CU leads and its 496-byte size lead.
[ELF hashes and both signer flows](transfer-guard-trials.json)

Pina's current comparison directory at `c88bc380` has the same Git tree
(`daf9d6b0`) as the measured revision `c6976b68`. That covers the benchmark
programs, their lockfiles and the verifier. In that Quasar source, pause checks
both authority keys, and deposit checks the amount and pause flag, adds with
overflow checking, and invokes a System Program transfer.
[Pinned Quasar treasury source](https://github.com/pina-rs/pina/blob/c6976b68a322557bbb21a587ec390d85fc976b37/benchmarks/framework-comparison/programs/treasury/quasar/src/lib.rs) · [Comparison at the checked head](https://github.com/pina-rs/pina/tree/c88bc3801df2cdf87c449607855ca885502a4d55/benchmarks/framework-comparison)

SIMD-0670 would let a CPI name accounts by instruction index, directly
addressing work that the treasury deposit does today. On December 9, finalized
`getMultipleAccounts` reads found its gate and Agave's input-metadata register
gate system-owned with zero data on mainnet-beta (slot 479395784), devnet
(531182775) and testnet (474187869). The existing direct-account-pointer gate
was active on all three in the same reads. The comparison uses the shipping
CPI ABI. [SIMD-0670](https://github.com/solana-foundation/solana-improvement-documents/blob/main/proposals/0670-abiv1-invoke-signed-v2.md) · [Agave feature IDs](https://github.com/anza-xyz/agave/blob/master/feature-set/src/lib.rs)

## Existing Anchor clients

The latest weighbridge replacement implements seven of thirteen instructions.
The original Anchor 1.2.0 Rust and TypeScript clients produce identical metas
and instruction bytes for 39 calls. Four Hopper handlers import checked input
types from the original IDL. Strings, integer vectors and struct vectors borrow
the instruction buffer. The compiled differential compares valid payloads,
922 truncated prefixes of variable arguments, error precedence and rollback.
The compiler still names six missing handlers when complete coverage is required.

On a local Agave 4.4.2 ledger both programs returned the same results across the
upgrade and preserved the scale's bytes. Reading the scale fell from 1,159 CU
to 710, a fully populated adjustment from 1,005 to 549, and inspecting sixteen
seals from 2,647 to 1,865. A second initialization returned Anchor error 2013
and used 209 CU in Hopper, up from 206. An unknown selector returned custom
error 101 and preserved the account on each side of the upgrade. That refusal
used 1,386 CU in Anchor and 23 in Hopper. The Hopper ELF grew from 9,800 bytes with five
handlers to 12,608 with seven. The original Anchor ELF was identical in both
replays. These measurements cover one program and two original clients.
[Seven-handler upgrade](../anchor-idl-inputs-upgrade-2026-12-09.json) · [Full measurements and reproduction](../../bench/anchor-idl/README.md#replaying-an-existing-anchor-client)

All 86 deployable programs built for sBPF v3. The treasury and the
weighbridge replacement changed. The other 84 matched the previous receipt
byte for byte. The workspace passed 1,951 library tests with the record-limit
SBF fixture enabled. Seven treasury tests exercised authority, transfer
rollback, overflow, refusal precedence and boundary amounts. Six vault tests,
ten Anchor interoperability tests and the original-client upgrade differential
also passed against the selected binaries.
[Program sizes and SHA-256 hashes](../idl-inputs-builds-2026-12-09.json)

The first scale upgrade used a local Agave 4.4.2 ledger. The original
Anchor 1.2.0 Rust and TypeScript clients emitted identical account metas and
instruction bytes. The deploy-only LTO replay read the same account for 1,159 CU
before the upgrade and 731 CU afterward. Initialization in Mollusk used 1,224 CU
for Anchor and 256 CU for Hopper with those builds. [Scale fixture](../../bench/anchor-idl/README.md#replaying-an-existing-anchor-client) · [Rust client upgrade](../anchor-scale-upgrade-2026-12-09.json) · [TypeScript client LTO upgrade](../anchor-scale-ts-lto-upgrade-2026-12-09.json)

The three-instruction port returned Anchor's numeric error in all six of
the original rollback cases. The suite also checks which error the client sees
when several checks fail, including a truncated write to a read-only account.
An actual repeated initialization before and after the upgrade produced
`ConstraintZero` (2013) with the same message and account name in Anchor's
TypeScript SDK. The stored data stayed byte-identical. The third instruction,
`adjust`, accepts three Borsh options and a boolean. The clients produced
identical bytes for all sixteen combinations. These checks cover one program
and one Anchor version, with three of the thirteen IDL instructions ported.
On that local validator build, reading the existing scale used 1,159 CU
with Anchor and 736 with Hopper. An adjustment with all options present used
1,005 and 555 CU. Repeated initialization used 1,911 and 351 CU. A fresh
initialization measured 1,224 and 247 CU in Mollusk.
[Upgrade transactions and logs](../anchor-error-parity-upgrade-2026-12-09.json) · [Differential tests](../../bench/framework-comparison/verifier/tests/anchor_replacement_sbf.rs)

The five-handler port implemented five of thirteen instructions at the same address.
The original Rust and TypeScript clients produced identical account metas and
bytes for 27 calls. `inspect` borrows a vector of zero, three or sixteen
seals. `admit` reads each of the three enum variants with an absent or zero
toll. All nine returned the same eight bytes before and after the upgrade.
Mollusk also checked all 484 truncated payload prefixes of those nine calls,
malformed values, error precedence, and account rollback. The replacement
is 9,800 bytes, up from 7,128 with three handlers. Initialization used 233 CU, reading 712, the fully populated
adjustment 552, and repeated initialization 206. Anchor's TypeScript SDK
decoded the same structured error for repeated initialization.
[Five-instruction upgrade](../anchor-parsed-tail-upgrade-2026-12-09.json) · [Port, measurements and reproduction](../../bench/anchor-idl/README.md#replaying-an-existing-anchor-client)

Enabling `require_all_instructions` on a copy of that five-handler port produced a compiler
error naming the eight handlers still missing: `audit`, `calibrate`, `declare`,
`gauge`, `peek`, `record`, `total` and `weigh`. Coverage here is for this
Anchor 1.2.0 program. A comparative developer-experience study is still open.

A fresh build with platform-tools v1.57 and sBPF v3 passed for all 86
deployable programs. All 85 programs outside the replacement fixture
matched the prior build byte for byte. The replacement matched the ELF
dumped from the upgraded validator. Six treasury tests, six vault tests,
ten Anchor interoperability tests and the replacement differential passed.
[Workspace artifact sizes and hashes](../anchor-port-builds-2026-12-09.json)

That workspace passed 1,948 library tests. Its one normally skipped
record-limit test also passed with the fresh SBF artifact. Generated clients
in Rust, TypeScript, Python, Kotlin, C and Go passed their wire checks.

## Fresh-project checks

The 0.6 CLI generated `minimal` and `quasar-port` projects against the local
checkout. Both passed `hopper build --host`, `hopper test` and `hopper build`.
All 337 CLI unit tests passed. The multisig starter also passed
`hopper lint --fail-on-warn`.

The updated starter counts distinct signing members against the stored
threshold before renaming the multisig or adding a member. Earlier generated
programs need the change in their own source. In Mollusk, both instructions
accepted two member approvals on a 2-of-2 multisig. Each refused four
insufficient approval sets and preserved every account on refusal. The
generated SBF artifact measured 12,248 bytes and its SHA-256 was
`14d089dd0d15d6b85337a7866b3c727a3acce6c65ca0f1f9db4b039a3567c053`.
All eleven tests in the governance suite passed together with the fresh
starter, treasury and bounded multisig executables. The SBF workflow now
generates the starter for this test. [Starter source](../../tools/hopper-cli/templates/quasar-port.rs) · [Compiled program test](../../bench/framework-comparison/verifier/tests/governance_sbf.rs) · [SBF workflow](../../.github/workflows/solana-sbf.yml)

To reproduce the instruction test, set `HOPPER_QUASAR_PORT_STARTER_SBF` to
the absolute path of the freshly generated project's SBF executable. Run
the following command from the workspace root.

```sh
cargo test --locked -p hopper-framework-verifier --test governance_sbf -- \
  --ignored --exact generated_port_requires_distinct_member_approvals_for_management
```

## Earlier workspace verification

In the earlier workspace verification, all 86 deployable programs reproduced byte for byte in a second build. The
workspace passed 1,946 library tests and 23 treasury, vault and Anchor SBF
tests. Generated TypeScript, Rust, Python, Kotlin, C and Go clients passed
their wire checks.

## Public devnet treasury build

Hopper's ten-instruction treasury used **1,401 CU to initialize**, 28 below the preceding Hopper build and 18 below Pina. The deployed program is **21,248 bytes**, 384 below handwritten Pinocchio. Quasar retains a 2 CU lead on pause and a 12 CU lead on deposit. The four comparison implementations and their successful flows are pinned to the preceding same-day measurement. [Raw measurements and verifier arguments](flows.json) · [Previous build and peer provenance](../treasury-size-2026-12-09/README.md)

| Treasury instruction | Before CU | Current CU | Lowest peer CU |
|---|---:|---:|---:|
| Initialize | 1,429 | **1,401** | 1,419, Pina |
| Set guardian | 86 | **76** | 263, Quasar |
| Set paused | 75 | 67 | **65**, Quasar |
| Deposit | 1,236 | 1,229 | **1,217**, Quasar |
| Add member | 1,490 | **1,470** | 1,665, Pina |
| Update member | 132 | **132** | 526, Pina |
| Create proposal | 1,579 | **1,566** | 1,760, Pina |
| Approve proposal | 188 | **186** | 595, Pina |
| Execute proposal | 226 | **224** | 653, Pina |
| Remove member | 200 | **198** | 584, Quasar |

The full flow finalized on public devnet. Dumps taken before and after matched the locally measured ELF. All ten CU readings matched Pina's Mollusk verifier, including the guardian-signed pause. The second member approved the proposal, execution transferred 250,000 lamports, and removal closed the member account. [Receipts and checked account bytes](devnet.json) · [Proposal execution](https://explorer.solana.com/tx/2bf8D4VyFMctimAFyCoLiwn8kMUJk7RD62DECWaYb52eVxMK1rDiDHRrMTT5xbgJ7DRLpW8XZek77erWvdTN2n7V?cluster=devnet)

## What changed in the framework

* A typed handler that uses inferred context arguments can take an address or fixed byte array by value. Hopper validates the wire extent and borrows those bytes while binding the context. The treasury guardian key can stay in the instruction buffer across account creation. The author writes the same handler signature, and the generated clients send the same bytes. [Wire arguments](../../docs/BORROWED_ARGUMENTS.md)
* A tiny-profile handler with a fixed wire width and an exact account count can locate its program ID and account-pointer table at compile-time offsets from the instruction. The loader writes the 32-byte ID after the instruction and aligns the pointer table to eight bytes. Hopper checks the frame dimensions before passing the account views to the existing binder. Variable-size inputs, account ranges and alternate account-key encodings retain their own parsing rules. [Loader specification](https://github.com/solana-foundation/solana-improvement-documents/blob/main/proposals/0449-direct-account-pointers-in-program-input.md)
* Funded creation passes its encoded System instruction and the two account views directly to the shared CPI helper. After a handler's last typed write, `StateMut::release()` consumes the hold and lets a checked CPI builder use the account. Both fixture deposits use this final-write form. The source signer, mutable-role alias checks, account headers, borrow tracking and write policy remain part of the program. [Treasury source](../../bench/framework-comparison/programs/treasury/hopper/src/lib.rs) · [Vault source](../../bench/framework-comparison/programs/vault/hopper/src/lib.rs)

## Other workloads under the same compiler settings

| Workload | Previous size | Current size | Previous CU | Current CU |
|---|---:|---:|---|---|
| Vault | 7,408 B | 7,240 B | 1,373 / 1,252 / 95 / 127 | **1,369 / 1,245 / 91 / 126** |
| Default counter | 4,048 B | 4,040 B | 1,466 / 336 | **1,463 / 335** |
| Canonical stored-seed counter, bump 250 | 4,256 B | 4,248 B | 3,058 / 171 | **3,055 / 170** |
| Macro hello | 824 B | 824 B | 113 | 113 |

The vault led all four peers on size and all four instructions. Macro hello matched the preceding executable byte for byte and took 2 CU more than handwritten Pinocchio. Performance evidence covers these workloads. Developers migrating an existing Anchor program also need to check persisted account layouts, instruction compatibility and clients. The comparison includes no controlled study of developer experience. [Migration guide](../../docs/PROGRAM_MIGRATION.md)

## Workspace verification

All 85 deployable packages built from a fresh Cargo target with their manifest release settings. Compared with the preceding build under the same settings, 25 executables shrank, 56 kept their size and four grew. The largest reduction was 864 bytes in `hopper-confidential-lab`. The largest increase was 504 bytes in `hopper-typed-calls-scribe`. The manifest-profile treasury and the deployed treasury had different hashes, and both measured 21,248 bytes and the same CU on all ten instructions. [Profile comparisons and per-program hashes](programs.json)

The seven-package library run passed 1,568 tests. The runtime also passed all 526 tests with `check-logs` enabled. All six treasury and six vault SBF tests passed, including refusal paths, rollback and empty instruction data under a program ID whose first byte is a valid instruction tag. The public API lock check passed for the three affected packages. The unsafe-contract check covered 386 files in 29 public crates.

All ten Anchor IDL interoperability tests passed in the SVM. The suite used the rebuilt Hopper caller, a wire-compatible test program and a separately compiled Anchor 1.2.0 program. It exercised calls with nested Borsh arguments and return values, reads of accounts created by Anchor, and refusal of an account with the wrong owner or discriminator. [Programs and test cases](../../bench/anchor-idl/README.md)

Freshly generated Rust, TypeScript (web3.js), Python, C, Kotlin (sol4k) and Go clients passed their wire fixtures. The Go tests also matched 152 SDK-derived addresses and 500 curve classifications. The Kotlin fixture ran through the installed Android Studio JVM. These checks cover the exercised instructions, encodings and address recipes. [Generated-client checks](../../scripts/test-borrowed-slice-clients.py) · [Go address checks](../../scripts/fixtures/program_address_test.go)

## Reproduction

Build the matching 0.6.0 workspace with platform-tools v1.57, sBPF v3, fat LTO, one codegen unit, optimization level 3 and release overflow checks disabled. Run Pina's standalone verifier at revision `c6976b68a322557bbb21a587ec390d85fc976b37` with Mollusk 0.15.1. Each row in the results includes its program ID, SHA-256 and exact verifier arguments. [Peer programs and verifier](https://github.com/pina-rs/pina/tree/c6976b68a322557bbb21a587ec390d85fc976b37/benchmarks/framework-comparison)

```sh
python audit/treasury-size-2026-12-09/replay.py \
  --evidence audit/treasury-cu-2026-12-09/flows.json \
  --verifier /path/to/pina-framework-verifier \
  --treasury /path/to/treasury_hopper.so --vault /path/to/vault_hopper.so
```

The default replay requires both size leads, preserves each recorded CU lead and flags growth in either outstanding gap. To rerun the four peers, pass `--peer-dir DIR` with their executables under `DIR/treasury/<framework>/` and `DIR/vault/<framework>/`. The verifier checks each peer's SHA-256, program ID, ELF size, instruction results and CU. All eight peer executables reproduced the earlier rows. Add `--require-all` to require a strict lead on every instruction. This build fails that stronger check on pause and deposit.
