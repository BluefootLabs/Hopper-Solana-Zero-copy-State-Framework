# Checks

December 13, 2026, on the tree this record was committed with. [Back to the record](README.md)

Host toolchain rustc 1.96.0. Programs built with cargo-build-sbf 4.4.0, platform-tools v1.57, sBPF v3.

| Check | Result |
| --- | --- |
| Sweep of all 88 workspace programs | 88 built, 0 problems. 74 byte for byte what they were, 14 smaller by 15,016 bytes between them, none larger. Built twice, before and after the last test and comment edits, with the same 88 hashes. [Before](sweep-before.txt) · [now](sweep.txt) |
| The four Hopper comparison programs, built with the comparison recipe | byte for byte the programs of the [recorded run](../call-records-2026-12-13/flows.json), with its compute units on every row |
| Panic formatting gate over the sweep | exit 0. One program links number formatting, the one allowed to |
| `cargo fmt --all --check` | clean |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | clean |
| `cargo test --workspace --locked --no-fail-fast` | 359 suites, 3,579 passed, 0 failed, 447 ignored |
| Public guide wording test, `dx_parity_docs` | 2 passed |
| Unsafe map | 1,090 sites, each justified, each host site reached by a test |
| Public API lock | current, 28 packages |
| Doc links, citations, evidence bundles | 952 link destinations. 225 citations, 0 unresolved. 66 bundles, 0 problems |
| Guide tables against `results.json` | all 4 guides match |
| Generated clients: Python derivation, `manager invoke`, coast clients, C, Kotlin, TypeScript, Codama | every step exit 0 |

## Compiled programs

Each suite ran on the committed programs and on the programs now. The first nine are the suites of the programs that changed, and their figures are in [suites.json](suites.json).

| Suite | Passed | Failed | Compute unit figures |
| --- | ---: | ---: | --- |
| `nft_mint_sbf` | 2 | 0 | 2, both lower, by 435 CU between them |
| `token_init_sbf` | 14 | 0 | 19, 11 lower, by 354 |
| `token_escrow_sbf` | 4 | 0 | 94, 11 lower, by 128 |
| `token_outcomes_sbf` | 1 | 0 | 14, 10 lower, by 1 each |
| `mint_plan_sbf` | 5 | 0 | 65, the same |
| `ambient_gate_sbf` | 3 | 0 | 37, the same |
| `runtime_choice_sbf` | 1 | 0 | 14, the same |
| `lifecycle_sbf` | 1 | 0 | 7, the same |
| `typed_calls_sbf` | 6 | 0 | 2, the same: a generated call 1,578, the held path 3,008 |

`nft_mint_sbf` also passed on the program from before the record change, with the same six refusals.

Four programs keep a suite beside their source. Each read its programs from a folder laid out for the run, once with the committed programs and once with these, and the repository's own `target/deploy` was left alone.

| Suite | Passed | Failed | On the two sets |
| --- | ---: | ---: | --- |
| `hopper-cicada`, `lifecycle_sbf_e2e` | 23 | 0 | every line the same |
| `hopper-token-2022-vault`, `sbf_e2e` | 1 | 0 | every line the same |
| `hopper-token-lab`, `lab` | 2 | 0 | one call 3,550 CU to 3,520 |
| `hopper-confidential-lab`, `flow` | 2 | 0 | 10 figures lower by 9 to 30 CU, the other 31 the same |

The suites of the comparison programs and of the fixtures ran on the final programs with the test binaries the round above linked.

| Suite | Passed | Failed |
| --- | ---: | ---: |
| `counter_frame` | 1 | 0 |
| `single_selector_sbf` | 1 | 0 |
| `treasury_fixture_sbf` | 7 | 0 |
| `vault_fixture_sbf` | 6 | 0 |
| `vault_init_permissions` | 1 | 0 |
| `holds`, the [scoped holds fixture](../../bench/scoped-holds/README.md) | 6 | 0 |
| Account groups, argument forms, one of, held growth | 29 | 0 |

Each of the last four fixtures is the same program as before, and every line its suite prints is the same.

## Devnet

Public devnet, genesis `EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG`, Solana CLI 4.3.0, on source `56c8821`. Two programs deployed, 7 transactions sent and finalized, 19 checks, 0 failed. Six compute unit figures compared with the test VM, 0 differ. [The table](README.md#on-devnet) · [the receipt](devnet.json)

An earlier run the same evening deployed two other copies of the programs and stopped after its first transaction, a vault creation that finalized at 1,356 CU. The stop was the runner's mistake: it expected System instruction 0 with the payer first, and the programs create with instruction 13, the new account first. The runner was corrected and the run above started again from fresh deployments.

## Unit tests

`a_wide_call_refuses_what_a_short_one_refuses_in_the_same_order` in the runtime plants 21 faults in a call of five accounts and in one of six and compares the answers. It names the checks-first body, which is how the unsafe map counts that body's three unsafe blocks as reached by a test.

## Not run

The Kani proofs and Miri were not rerun. Nothing was sent to mainnet. `anchor_idl_sbf` was not run: its three programs did not change, and it needs a fourth program this round did not build. The comparison driver was not rerun, because the four Hopper programs it measures are byte for byte the ones it measured.
