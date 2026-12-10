# Default treasury and vault builds, December 9, 2026

The treasury has ten instructions, three account layouts, a two-member approval flow and a balance transfer. The vault creates a PDA, accepts a deposit, withdraws SOL and closes. All five implementations of each workload ran on the same Windows x86-64 builder with platform-tools v1.57, sBPF v3, fat LTO, one codegen unit, optimization level 3 and disabled release overflow checks. Size is the entire stripped program ELF. [Peer fixtures](https://github.com/pina-rs/pina/tree/c6976b68a322557bbb21a587ec390d85fc976b37/benchmarks/framework-comparison/programs)

Pina's framework-comparison verifier ran each larger program in Mollusk 0.15.1. The same program ID, wallets, initial balances and instruction sequence were used within each workload. Each implementation used its own ABI, account layout and bump convention. The JSON records the verifier arguments, executable hashes and per-instruction results. [Measured files and results](flows.json) · [Upstream verifier](https://github.com/pina-rs/pina/tree/c6976b68a322557bbb21a587ec390d85fc976b37/benchmarks/framework-comparison/verifier)

## Results

The default treasury occupies **21,608 bytes**, down from 22,856. Handwritten Pinocchio occupied 21,632 bytes and Pina occupied 22,424. All ten Hopper instructions matched their Mollusk CU on public devnet. The program dumps taken before and after the flow matched the measured ELF. The approved proposal transferred 250,000 lamports and the member removal closed the member account. [Finalized transactions, account bytes and executable hash](devnet.json) · [Proposal execution](https://explorer.solana.com/tx/5jt5NNQeQq94DFgyo8uzhejmeMfiDPfgcj9M8CzxvPC2Dir13acyyevwUdX3WRvQZcQscBXEmv3CqCt8WQvauSuo?cluster=devnet)

| Treasury instruction | Previous Hopper CU | Current Hopper CU | Lowest peer CU |
|---|---:|---:|---:|
| Initialize | 1,437 | 1,429 | 1,419 (Pina) |
| Set guardian | 86 | 86 | 263 (Quasar) |
| Set paused | 75 | 75 | 65 (Quasar) |
| Deposit | 1,237 | 1,236 | 1,217 (Quasar) |
| Add member | 1,495 | 1,490 | 1,665 (Pina) |
| Update member | 132 | 132 | 526 (Pina) |
| Create proposal | 1,588 | 1,579 | 1,760 (Pina) |
| Approve proposal | 188 | 188 | 595 (Pina) |
| Execute proposal | 228 | 226 | 653 (Pina) |
| Remove member | 209 | 200 | 584 (Quasar) |

The vault fell from 7,696 to **7,408 bytes**. Pina was the nearest peer at 7,736. Initialize, deposit, withdraw and close fell from 1,376 / 1,253 / 96 / 136 CU to **1,373 / 1,252 / 95 / 127 CU** in the local verifier. The default counter grew by 24 bytes to 4,048 and used 1,466 / 336 CU. The macro hello remained at 824 bytes and 113 CU.

The framework makes the code-size decision at compile time. A tiny-profile program with multiple held-account creation sites can share the funded System CPI encoder across contexts. A single creation site can specialize it inline. The runtime also shares the uncommon rent calculation, checks both balance permissions before changing either balance, and passes each data-write range to the installed policy in one 64-bit argument. The fixtures keep their existing handlers, account layouts and dispatch order.

## Other programs and regression checks

All **85 deployable workspace packages** built from fresh Cargo targets. Under each manifest's release settings, 55 executables shrank, 17 kept their size and 13 grew. The largest increase was 264 bytes for `hopper-virtual-state` (14,328 to 14,592). The largest reduction was 1,656 bytes for `hopper-token-2022-vault`. A second full build used the uniform peer settings above. The five benchmark executables from that build matched the individually measured files byte for byte. The standard release treasury also measured 21,608 bytes and the same CU on every instruction. Its executable hash differs from the devnet deployment built under the peer settings. [Per-program sizes, hashes and compiler profiles](programs.json)

The default library suite passed 1,548 tests across six packages. The runtime also passed all 506 tests with its optional `unguarded-raw-surfaces` feature. The fixture suites passed all five treasury and six vault cases, including balance changes and rollback against the earlier implementation at `5d317ad`. Another 19 tests exercised the ambient gate and the seeded and canonical PDA fixtures.

## Reproduce the comparison

Build each program with the release settings above and `cargo build-sbf --lto --arch v3 --tools-version v1.57 --manifest-path <fixture>/Cargo.toml --sbf-out-dir <output> -- --locked`. Build the upstream verifier at the linked revision against Mollusk 0.15.1. For an individual run, pass `--so <elf>` and the framework's `verifierArgs` from the JSON. The counter and hello runs use Hopper's `framework-verifier`. [Counter build and ABI details](../pda-search-2026-12-09/README.md)

To compare a new Hopper build with these peer measurements, run the following command with the paths for your toolchain. It replays every vault and treasury instruction and checks that the executable size and each previously leading instruction still beat the recorded peers. [Comparison script](replay.py)

```sh
python audit/treasury-size-2026-12-09/replay.py \
  --verifier /path/to/pina-framework-verifier \
  --treasury /path/to/treasury_hopper.so \
  --vault /path/to/vault_hopper.so
```
