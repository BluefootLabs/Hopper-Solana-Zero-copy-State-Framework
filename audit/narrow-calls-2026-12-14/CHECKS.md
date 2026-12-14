# Checks

December 14, 2026, on the tree this record was committed with. [Back to the record](README.md)

Host toolchain rustc 1.96.0. Programs built with cargo-build-sbf 4.4.0, platform-tools v1.57, sBPF v3.

| Check | Result |
| --- | --- |
| Sweep of all 88 workspace programs | 88 built, 0 problems. 73 byte for byte what they were, 13 smaller by 5,232 bytes between them, 2 the same size with other bytes, none larger. [Before](sweep-before.txt) · [now](sweep.txt) |
| The four Hopper comparison programs in that sweep | the same four hashes as before |
| Panic formatting gate over the sweep | exit 0. One program links number formatting, the one allowed to |
| `cargo fmt --all --check` | clean |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | clean |
| `cargo test --workspace --locked --no-fail-fast` | 359 suites, 3,579 passed, 0 failed, 447 ignored |
| Public guide wording test, `dx_parity_docs` | 2 passed |
| Unsafe map | 1,090 sites, each justified, each host site reached by a test |
| Public API lock | regenerated for `cpi::invoke_signed_in_one_pass`, current, 28 packages |
| Doc links, citations, evidence bundles | 969 link destinations. 225 citations, 0 unresolved. 66 bundles, 0 problems |
| Guide tables against `results.json` | all 4 guides match |
| Generated clients: Python derivation, `manager invoke`, coast clients, C, Kotlin, TypeScript, Codama | every step exit 0 |

## Compiled programs

Each suite ran on the programs of the round before and on the programs now. Figures are in [suites.json](suites.json).

| Suite | Passed | Failed | Compute unit figures |
| --- | ---: | ---: | --- |
| `token_escrow_sbf` | 4 | 0 | 94, 47 lower, by 773 CU between them |
| `ambient_gate_sbf` | 3 | 0 | 37, 14 lower, by 349 |
| `typed_calls_sbf` | 6 | 0 | 2, both lower: a generated call 1,515, the held path 2,889 |
| `lifecycle_sbf` | 1 | 0 | 7, 4 lower by 93, 1 higher by 4 |
| `runtime_choice_sbf` | 1 | 0 | 14, 13 lower, by 81 |
| `token_init_sbf` | 14 | 0 | 19, 4 lower, by 14 |
| `nft_mint_sbf` | 2 | 0 | 2, the same |
| `token_outcomes_sbf` | 1 | 0 | 14, the same |
| `mint_plan_sbf` | 5 | 0 | 65, the same |

Four programs keep a suite beside their source. Each read its programs from a folder laid out for the run, once with each set.

| Suite | Passed | Failed | On the two sets |
| --- | ---: | ---: | --- |
| `hopper-cicada`, `lifecycle_sbf_e2e` | 23 | 0 | every line the same |
| `hopper-token-2022-vault`, `sbf_e2e` | 1 | 0 | every line the same |
| `hopper-token-lab`, `lab` | 2 | 0 | one call 3,520 CU to 3,496 |
| `hopper-confidential-lab`, `flow` | 2 | 0 | one figure lower by 2 CU, the other 40 the same |

The account groups, argument forms, one of and held growth fixtures are the same programs as before, and every line their suites print is the same. The route leg suites, `route_legs_sbf`, `indexed_dyn_cpi_sbf` and `prepared_cpi_sbf`, passed 10, 3 and 4 tests on routers built from this tree, and their figures are the ones now in the [route legs README](../../bench/route-legs/README.md).

## Unit tests

`both_orders_refuse_the_same_calls_in_the_same_order` in the runtime plants 21 faults in a call of five accounts and in one of six, sends each through `invoke_signed` and through `invoke_signed_in_one_pass`, and compares the four answers.

## The trace

`lifecycle_sbf` was built with Mollusk's `register-tracing` feature and run on the two lifecycle programs. The path that rose is 422 instructions on the first and 426 on the second, and the two traces differ by the four instructions in [the record](README.md#the-figure-that-rose) and by nothing else but addresses.

## Not run

The Kani proofs and Miri were not rerun. Nothing was sent to a cluster. `anchor_idl_sbf` was not run: it needs a program this round did not build. The comparison driver was not rerun, because the four Hopper programs it measures are byte for byte the ones it measured. The Go clients were not compiled: no Go compiler ran on this machine.
