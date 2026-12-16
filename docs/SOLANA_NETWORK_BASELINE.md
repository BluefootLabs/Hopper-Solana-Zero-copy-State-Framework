# Solana compatibility baseline

## December 14, 2026

The local baseline is Agave 4.5.0 with Mollusk 0.18.1. The [network
readings](../audit/network-2026-12-14/README.md) cover finalized feature
accounts and rent on all three clusters. The [comparison](../audit/agave-4.5-2026-12-14/README.md)
runs the same sBPF v3 binaries in-process. Its CU figures are local measurements.

## December 14 network update

On December 14, 2026 mainnet-beta, devnet and testnet all ran Agave 4.5.0. All three refuse a new sBPF v0, v1 or v2 program, at deployment and at upgrade. Rent is 2,575 lamports per byte on each, so an empty account needs 329,600 lamports. The SHA-512 syscall is active on all three. [Network compatibility](SOLANA_NETWORK.md) has the activation slots and what changed in the Agave 4.5.0 tools. The sections below are dated and keep the figures they were written with.

## November 29 devnet execution

The public devnet RPC reported Agave `4.5.0-beta.0` and feature set `1591744305` during the two-builder release test. A wallet linked two policy reviews to one signed memo. The sBPF v3 publisher recorded the digest at slot 527829988 using 3,981 CU. Two byte-identical memos at different indices were rejected. [Finalized publication](https://explorer.solana.com/tx/JKQYqFyoJJo9dQEzRxfPYAAkNcNxvaVTBdB5Eu5mFDeb3pBXJAYfrBLRQotMkW7pYihnXL3t7eLV3DCorGnqK3X?cluster=devnet) · [Signatures, compute and initializer](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/quorum-facts-2026-11-29)

## November 26 network update

Solana reports account direct mapping active on mainnet and the restriction on new sBPF v0 to v2 deployments active on testnet. Direct mapping removes validator-side account-data copies. A handler still pays to locate, validate, and move fields inside an account. Hopper’s local tail-lab verifier exercises its edits with both direct mapping and virtual address space adjustments enabled. Build the example for sBPF v3 with `hopper build -p hopper-tail-lab --arch v3` from the framework checkout. [Solana changelog](https://solana.com/news/solana-changelog-november-26-2026) · [Direct mapping](https://solana.com/upgrades/direct-mapping)

The November 28 escrow deployment exposed a local toolchain difference. Solana CLI 2.3.13 rejected the sBPF v3 ELF during feature verification. Devnet's v3 feature account recorded activation at slot 461,808,000. Agave CLI 4.2.1 deployed that same ELF with feature verification enabled. Check the client on your path when reproducing a v3 deployment. [Devnet deployment](https://explorer.solana.com/tx/5mr2xpgMqutQdZXiEWprALAXEmoLTtCurBQMfyBHmMU7cNw28QpmHeA1KfauNw3DKM7dAXrtaaqULSuXbtHbR2hz?cluster=devnet)

## October 7 RPC observations

Observed October 7, 2026 through finalized RPC reads. This is a dated network
snapshot, not a guarantee that feature or rent state stays unchanged.
[Raw observations](../audit/borrowed-dispatch-2026-10-07/network.json) retain the RPC
endpoints, genesis hashes, slots, feature accounts, and validator versions.

| Feature | Devnet | Mainnet-beta | Hopper consequence |
| --- | --- | --- | --- |
| Transaction v1 (`enable_tx_v1`) | Active at slot 492,480,000 | Active at slot 447,120,000 | Hopper’s legacy transaction builder emits legacy messages. The placement SDK analyzes v1 messages decoded by Solana Kit. |
| Direct account pointers in program input | Active at slot 474,768,000 | Feature account absent in this observation | Do not describe devnet's input path as the current mainnet path. |
| SBPF v3 deployment and execution | Active at slot 461,808,000 | Active at slot 428,976,000 | The borrowed-argument fixture is built for v3 and exercised on devnet; v0 is separately executed in the compiled VM. |
| Alpenglow | Active at slot 504,144,000 | Feature account absent in this observation | Keep consensus activation separate from program ABI and transaction support. Account locks, authorization, and compute limits still apply. |

The queried endpoints reported Agave `4.4.0-beta.0` on devnet and `4.3.0` on
mainnet-beta. These identify the RPC nodes contacted, not every validator on
the cluster. Feature keys were checked against Agave revision
[`fbcd44cc`](https://github.com/anza-xyz/agave/blob/fbcd44cc9e76144ec6285b79d7a480184d5ea84d/feature-set/src/lib.rs).

Both observed clusters returned rent-exempt minimums of 650,240 lamports for
zero data bytes, 731,520 for 16 bytes, and 1,300,480 for 128 bytes. Read the live
Rent sysvar or RPC when creating or resizing accounts. These figures are not
constants for application code.

The feature observation checks account ownership by the Feature Program and
the serialized activation slot. A validator version alone does not establish
activation. The RPC methods are documented by Solana:
[getMultipleAccounts](https://solana.com/docs/rpc/http/getmultipleaccounts),
[getGenesisHash](https://solana.com/docs/rpc/http/getgenesishash), and
[getMinimumBalanceForRentExemption](https://solana.com/docs/rpc/http/getminimumbalanceforrentexemption).

## Transaction and deployment boundaries

The [October 1 changelog](https://solana.com/news/solana-changelog-october-1-2026) reported
Agave 4.4 beta and work on ABI register arguments, CPI representation, and Rust
PDA seed validation. ABI/CPI proposals are future work, not permission to change
Hopper's deployed calling convention. Hopper already bounds PDA seed count and
length before its derivation paths. Any new ABI path needs its own feature
activation checks, compiled-VM tests, and comparison against existing behavior.

Hopper’s legacy transaction builder uses the legacy size limit. In 0.6, the placement SDK also reads v1 messages decoded by Solana Kit. A local Agave 4.4.2 validator finalized a Kit-encoded v1 settlement for each of three Hopper program builds. The replay verifies the signatures and compares their logical account access to the corresponding v0 instructions. A separate 1,621-byte mainnet Whirlpool swap exercises v1 account privileges outside the legacy size limit. [Validator receipts and replay](../examples/hopper-record-ledger/README.md#fit-a-ledger-layout-to-its-transactions) · [Mainnet swap](https://explorer.solana.com/tx/4RABLqwLR9t5P2WLUFiM717YdhP8pmf6Td7gz87fC8tpkJQpVsNcXU94KfPTw4ruby1Uvt1fR47vBb5dHeyh9v7x)

Local VM results, devnet execution, compile compatibility, and hosted CI are
separate evidence lanes. The [release status](RELEASE_READINESS.md) records
which lanes passed and which still need exact clean-source attestations.
No mainnet deployment is part of this validation.

## Runtime findings from the function lab

The October 7 function probes found two differences that a successful ELF
build or deployment would not reveal:

- BLAKE3 calls through both native and runtime wrappers finalized with
  `ProgramFailedToComplete` and an unsupported-instruction log. The CLI's
  initial feature check had rejected the symbol; overriding only that local
  check allowed deployment but did not make the syscall execute. SHA-256 and
  Keccak calls have separate successful execution evidence.
- EpochSchedule's account bytes, generic getter and dedicated getter all
  reported 8,192 slots per epoch. `getEpochSchedule` returned 432,000; at slot
  508,530,057, Clock reported epoch 1,177, agreeing with RPC rather than the
  account's schedule. Hopper correctly decoded the runtime bytes. The test
  records this inconsistency instead of treating the runtime and RPC as
  interchangeable or substituting a constant in the framework.

Use Clock when the application needs the current epoch. Schedule-dependent
logic needs a consistent cluster schedule; this observation is not evidence
that a particular schedule is safe to hardcode. The function-lab runner
continues its state checks and then returns a failing overall status when
these schedule comparisons disagree.

The modular-exponentiation feature account was absent in the same observation.
Its ABI wrapper and local input validation do not establish live support.
See the [function lab](../bench/function-lab/README.md) for default and optional
test variants, and [crypto capabilities](CRYPTO_CAPABILITIES.md) for API scope.
