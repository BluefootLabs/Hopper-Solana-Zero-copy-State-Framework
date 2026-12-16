# Solana network compatibility

## December 14 feature check

Read from finalized public RPC on December 14, 2026. All three clusters reported Agave 4.5.0. Each cell is the activation slot stored in the feature account. [Raw responses](../audit/network-2026-12-14/README.md)

| Feature | Mainnet-beta | Devnet | Testnet |
|---|---|---|---|
| SIMD-0500 restriction on new sBPF v0 to v2 deployments | 479,952,000 | 528,768,000 | 468,380,256 |
| SHA-512 syscall | 476,496,000 | 471,744,000 | 416,540,256 |
| SIMD-0437 rent of 2,575 lamports per byte | 479,520,000 | 527,904,000 | 466,652,256 |
| SIMD-0437 rent of 1,322 lamports per byte | Unowned | Absent | Absent |
| SIMD-0433 program data sized to the ELF | 480,384,000 | 528,336,000 | 467,084,260 |
| SIMD-0049 remaining compute units | Unowned | Absent | Absent |

Four things changed since the December 1 table below.

- **No public cluster takes a new sBPF v0, v1 or v2 program.** The loader refuses one at deployment and at upgrade, and it refuses to make one that is already deployed immutable. Programs deployed in those formats keep running. cargo-build-sbf 4.4.0 builds v3 by default; with an older toolchain, pass `--arch v3`. `hopper deploy` and `hopper upgrade` read the format from the binary and the feature account from the cluster, and stop before the upload when the cluster would refuse it. Solana CLI releases before 4.5.0 upload the whole buffer and fail at the last instruction.
- **The SHA-512 syscall is active on mainnet-beta**, so a `sha512-syscall` build can target all three clusters.
- **Rent is 2,575 lamports per byte**, down from 5,080. An empty account needs 329,600 lamports. Hopper reads the Rent sysvar, so a deployed program needs no change. The next step, 1,322 lamports per byte, is not active on any cluster.
- **An upgrade resizes the program data account to the new ELF** (SIMD-0433). Before, a binary larger than the account needed `solana program extend` first. The account's balance and the buffer's must together cover rent at the new length.

The comparison tables in [BENCHMARKS.md](../BENCHMARKS.md) that are marked sBPF v0 keep that format so they can be read next to earlier runs. The sBPF v3 rows in the [full table](../bench/framework-comparison/results/RESULTS.txt) are the binaries a new deployment uses.

### Agave 4.5.0 tools

Agave 4.5.0 was released on December 8, 2026. Five changes in it reach a Hopper project. [Agave changelog](https://github.com/anza-xyz/agave/blob/v4.5.0/CHANGELOG.md)

- **`cargo-build-sbf` is installed on its own.** The Solana installer no longer includes it or `cargo-test-sbf`. Run `cargo install cargo-build-sbf --locked`, then `cargo build-sbf --version` to see which copy is on your path. `hopper doctor` prints the version it finds.
- **There are no prebuilt Windows or Intel macOS releases.** Build the Solana CLI from source there, or deploy from Linux or WSL.
- **`solana program deploy` no longer makes up a program id.** It reads `<program>-keypair.json` next to the `.so`, which `cargo build-sbf` writes, and stops when that file is missing. Pass `--program-id`, or `--generate-ephemeral-program-id` for the earlier behavior. `hopper deploy` forwards both.
- **The `solana` CLI signs version 1 transactions.** A hardware wallet that cannot parse them cannot sign a deploy.
- **The account-scan RPC methods are deprecated**: `getProgramAccounts`, `getTokenAccountsByOwner`, `getTokenAccountsByDelegate`, `getLargestAccounts`, `getTokenLargestAccounts` and `getSupply`. They still answer. `hopper manager accounts list` finds a program's accounts with `getProgramAccounts`.

## December 1 feature check

Read from finalized public RPC on December 1, 2026. Each cell is the activation slot stored in the feature account. [Raw responses](../audit/network-2026-12-01/README.md)

| Feature | Mainnet-beta | Devnet | Testnet |
|---|---|---|---|
| SIMD-0385 transaction version 1 | 447,120,000 | 492,480,000 | 437,276,256 |
| SIMD-0449 direct account pointers | 476,064,000 | 474,768,000 | 418,268,256 |
| SIMD-0312 `CreateAccountAllowPrefund` | 422,928,004 | 454,464,000 | 406,604,256 |
| SHA-512 syscall | Pending | 471,744,000 | 416,540,256 |

Two things changed since the November 30 table below. SIMD-0449 activated on mainnet-beta at slot 476,064,000, so a `simd-0449` build can now target all three clusters, and Hopper builds that way by default. A program built with it reads the account-pointer table without checking that it is there, and a local validator or test runtime without the feature serializes none. For one of those, enable `account-walk`. On December 1 the SHA-512 key on mainnet-beta was a feature account that had not activated. The December 14 check above has the current state.

### Version 1 transactions

Version 1 transactions are active on all three clusters. A program sees no difference: the input a program is handed, the syscalls, CPI and the Instructions sysvar do not depend on the transaction version. Three things change around the program:

- **Limits live in the message header.** A version 1 message states its compute unit limit, its loaded-accounts data size limit, its heap size and its priority fee in the header. A `ComputeBudget` instruction in a version 1 transaction runs as a no-op and sets nothing. A compute unit limit or a loaded-data limit that the header leaves out is zero, not the legacy default, so the transaction fails. Heap is 32 KiB unless the header asks for more, in 1 KiB steps up to 256 KiB.
- **A transaction can be 4,096 bytes**, with up to 12 signatures and 64 instructions, and no address lookup tables.
- **One instruction can carry more than 1,232 bytes of data.** The sibling-instruction helpers that copy an instruction onto the stack (`get_processed_instruction` and the `require_ed25519_instruction` family) hold 1,232 bytes of data, and refuse a larger instruction. For a larger one, `get_processed_instruction_into` and the `_data::<N>` forms take a buffer of the size you choose, and the `InstructionsSysvar` view borrows a top-level instruction's bytes in place.

A handler states what it was measured to cost with `#[instruction(0, cu = 1600)]`. Generated TypeScript and Rust clients turn that into `*_CU_LIMIT`, the number to request, and `v1Limits` / `v1_limits`, which adds up the header values for a transaction. The loaded-data limit needs the data length of every account the transaction loads, programs and their program data accounts included, plus 64 bytes each; those lengths come from the RPC node, not from the manifest. `hopper tx send --v1` builds and sends a version 1 transaction with the header filled in. [SIMD-0385](https://github.com/solana-foundation/solana-improvement-documents/blob/main/proposals/0385-transaction-v1.md)

## November 30 feature check

Read from finalized public RPC on November 30, 2026. Mainnet-beta reported Agave 4.4.2. Devnet and testnet reported 4.5.0-beta.0. Each cell is the activation slot stored in the feature account. [Raw responses](../audit/network-2026-11-30/README.md)

| Feature | Mainnet-beta | Devnet | Testnet |
|---|---|---|---|
| SIMD-0321 instruction-data pointer in `r2` | 410,400,000 | 446,688,000 | 388,028,256 |
| Virtual address space adjustments | 473,472,000 | 463,536,000 | 407,900,256 |
| Account-data direct mapping | 473,904,000 | 463,968,000 | 408,332,256 |
| SIMD-0449 direct account pointers | Absent | 474,768,000 | 418,268,256 |
| SHA-512 syscall | Absent | 471,744,000 | 416,540,256 |
| SIMD-0500 restriction on new sBPF v0 to v2 deployments | Unowned | Absent | 468,380,256 |
| SIMD-0049 remaining compute units | Absent | Absent | Absent |

Testnet has refused new sBPF v0 to v2 deployments since slot 468,380,256. Build testnet programs with `cargo build-sbf --arch v3`, which is the default in cargo-build-sbf 4.4.0. On mainnet-beta the SIMD-0500 key holds a funded System account. `hopper feature-gate` lists that as `unowned`: the feature is neither pending nor active there.

With direct mapping, a borrow of account data addresses the validator's own account buffer. The loader no longer copies each account into the program's input. Agave 4.5.0-rc.0 implements it this way:

- Account records keep their virtual addresses, so Hopper parses the same input on every cluster.
- A read past an account's current length is an access violation. Before direct mapping it returned the zero padding the loader had copied in. Hopper's safe account views end at the current length.
- A write past the current length, inside the 10 KiB growth allowance, grows the account at that moment. The length the program stores is what the account keeps when the instruction returns, so call `resize` before writing the new bytes.
- A write to an account the transaction did not mark writable fails at the write.

`lazy_entrypoint!` reads the `r2` pointer in every build and falls back to walking the account records when a loader passes none. A `simd-0321` build, which selects the same pointer for the eager `fast_entrypoint!`, can target every public cluster. On November 30 neither `simd-0449` nor `sha512-syscall` was on mainnet-beta; the December 1 check above has the current state. [Region construction](https://github.com/anza-xyz/agave/blob/0acf5a6d727e9b6e7c1106de106437fca00d43d1/program-runtime/src/serialization.rs) · [Growth on write](https://github.com/anza-xyz/agave/blob/0acf5a6d727e9b6e7c1106de106437fca00d43d1/transaction-context/src/transaction.rs)

## November 26 deployment update

The Solana Foundation reported account direct mapping on mainnet and the restriction on new sBPF v0 to v2 deployments on testnet on November 26, 2026. Build new testnet deployments with `cargo build-sbf --arch v3`. Hopper’s v0 comparison rows preserve the historical benchmark format. Agave handles account memory mapping in its loader. Application code still needs to check ownership, layout and borrows. [Solana changelog](https://solana.com/news/solana-changelog-november-26-2026) · [Agave serialization code](https://github.com/anza-xyz/agave/blob/v4.5.0-rc.0/program-runtime/src/serialization.rs)

For the October 7 devnet/mainnet feature and rent refresh, see the
[current compatibility baseline](SOLANA_NETWORK_BASELINE.md). The broader
September 30 capture below remains dated historical evidence.

Alpenglow was rechecked **2026-10-01 01:28 UTC (September 30 locally)** through finalized public RPC,
with expected genesis, Feature ownership, and activation encoding checks.
These are observations, not authenticated ledger proofs or permanent constants.

## Alpenglow is active on devnet and testnet in this capture

The feature account `A1pengvuM6JEcyNuTnMqepBKhwHE3N6PmUrdATGawhJS` reports:

| Cluster | Finalized snapshot slot | Alpenglow gate |
|---|---:|---|
| Devnet | 506103299 | Active since 504144000 |
| Testnet | 447094610 | Active since 444620256 |
| Mainnet-beta | 452139219 | Absent |

Anza's [feature tracker](https://github.com/anza-xyz/agave/wiki/Feature-Gate-Tracker-Schedule)
records testnet epoch 1042 and devnet epoch 1167, with mainnet activation pending.
An activation slot is not a measured first Votor-finalized block or a latency
benchmark. Validator versions alone do not establish activation.

The [pinned SIMD-0326](https://github.com/solana-foundation/solana-improvement-documents/blob/4b643ca8746742183a469681765e694b385bb315/proposals/0326-alpenglow.md)
covers Votor. Rotor, smart sampling, and lazy/asynchronous execution are outside
its scope. Its `Review` label illustrates why proposal status and deployed
features must be checked separately.

## Program implications

Anza's [Alpenglow operator guide](https://docs.anza.xyz/consensus/alpenglow)
preserves Clock's layout and whole-second resolution. During execution,
`unix_timestamp` estimates when the parent block ended; `slot` still names the
current slot. Use approximate time or explicit slot deadlines. Do not convert
slots to seconds with a fixed constant or promise subsecond expiry from Clock.

Consensus finality does not remove account locks, compute charges, or application
authorization requirements. Hopper byte policies continue to govern tracked
mutation inside the program; they do not change the scheduler's account locks.

## Other runtime observations from September 30

The same finalized capture checked 22 feature accounts per cluster, with source
keys pinned to Agave `b1912476edbb6907f647ff36e6be7808c18f5c2e`.

| Feature | Devnet | Testnet | Mainnet-beta |
|---|---|---|---|
| 0321 instruction offset, 0339 CPI account limit, 0385 transaction v1 | Active | Active | Active |
| 0449 direct account pointers | Active | Active | Absent |
| 0459 syscall pointer restrictions and sBPF v3 | Active | Active | Active |
| 0460 virtual address adjustments | Active | Active | Unproven: System-owned account |
| Account-data direct mapping and 0512 SHA-512 | Active | Active | Absent |
| 0500 older-sBPF deployment restriction and 0049 remaining-compute syscall | Absent | Absent | Absent |
| 0194 rent threshold and first two 0437 price stages | Active | Active | Active |
| Remaining three 0437 rent stages | Absent | Absent | Absent |
| Slot-time stages through 250 ms | Active | Active | Active |
| 200 ms slot-time stage | Active | Active | Absent |

Keep deployable defaults compatible with the actual target cluster. Query live
rent. A devnet test of direct account pointers or SHA-512 does not demonstrate
mainnet availability. The reviewed 0558 leader-info syscall remains a proposal,
not a shipped Hopper capability. The SHA-512 syscall gate is
`s512oDwgx8hjMnaQjXfqqrZroVj4HvC6TkN3iSSWXCh`; Hopper binds `sol_sha512`
(`hopper::hash::sha512`) only under the `sha512-syscall` cargo feature, because
a program that references the symbol fails to load where the gate is inactive.

The [release record](https://hopperzero.dev/docs/release-status) separates these
network observations from Hopper's own compiled and devnet tests. Query the
actual target cluster again before enabling a gated feature.

The CPI depth-eight gate was absent in the separate September 25 capture; it
was not included in this 22-feature refresh.

## What is scheduled next (checked 2026-09-28)

Anza's feature-gate tracker lists six gates pending mainnet-beta activation
and none pending on devnet or testnet: Alpenglow
(`A1pengvuM6JEcyNuTnMqepBKhwHE3N6PmUrdATGawhJS`), the 200 ms slot stage
(`iBRLjhJnkmDZgNoZRDMW11d8ZV7HvsL3vAyRjZB5npW`), the SHA-512 syscall
(`s512oDwgx8hjMnaQjXfqqrZroVj4HvC6TkN3iSSWXCh`), virtual address space
adjustments (`7VgiehxNxu53KdxgLspGQY8myE6f7UokaWa4jsGcaSz`), account-data
direct mapping (`CR3dVN2Yoo95Y96kLSTaziWDAQT2MNEpiWh5cqVq2pNE`), and direct
account pointers in the program input
(`ptr9umikaeAS7ZBBp2fsfRhie16F1V2jCKA2y6gXNAK`). Hopper's account parser has
both input layouts, so the pointer-table activation changes nothing for a
deployed program; the SHA-512 wrapper stays behind its cargo feature until the
gate lands.

Agave's published schedule puts v4.4 on testnet from 2026-09-28, on devnet from
2026-10-05, and recommends it for mainnet on 2026-11-02. The Solana Foundation's
upgrade page for sBPFv3 programs expects SIMD-0500 to activate in November 2026,
after which a deployment, upgrade, or finalization of a program built for sBPF
v0, v1, or v2 is refused while already deployed programs keep running. Hopper's
toolchain builds v3 today (`cargo build-sbf --arch v3`, `scripts/attest-sbf-release.py
--arch v3`), and the comparison bench carries sBPFv3 rows next to the v0 rows so
the v3 numbers are measured rather than assumed; build and deploy new programs
as v3 before that date.

Proposals that were in Draft or Review on 2026-09-28 and are not shipped
Hopper capabilities: SIMD-0670 (a second `invoke_signed` syscall for ABIv1),
SIMD-0568 (deprecating precompiles in favor of syscalls), SIMD-0646
(retiring the legacy and v0 transaction formats; `hopper tx send --v1` already
builds the surviving format), SIMD-0596 (a 96-account lock limit for
transaction v1), SIMD-0582 (early instruction-trace overflow detection),
SIMD-0648 (unbounded loader-v3 instruction data), SIMD-0645 (SVM JIT
intrinsics), SIMD-0376 (relaxed signature verification), and SIMD-0558 (a
leader-info syscall). The rent repricing (SIMD-0437) has its first two stages
active on every cluster and the remaining three planned for a later Agave line;
the 250 ms stage is active on all three clusters, and the 200 ms stage is active on devnet and testnet only.
