# Checks

December 13, 2026, on the tree this record was committed with. [Back to the record](README.md)

Host toolchain rustc 1.96.0. Programs built with cargo-build-sbf 4.4.0, platform-tools v1.57, sBPF v3. Pina at `7e49c7dde4b2b0d937c02507296e8bee00a1e954`.

| Check | Result |
| --- | --- |
| Comparison driver, 28 fixtures | exit 0. 7 of 17 Hopper rows cheaper, none dearer. All 24 peer rows identical to the [record of earlier the same day](../scoped-holds-2026-12-13/flows.json) |
| The four Hopper comparison programs, built apart from the driver | byte for byte the programs of that run. Hashes in [trials/unset-seed-pointer.json](trials/unset-seed-pointer.json) |
| Sweep of all 88 workspace programs | 88 built, 0 problems. 29 byte for byte what they were, 58 smaller by 10,368 bytes between them, 1 larger by 1,584. Built twice, before and after the last formatting pass, with the same 88 hashes. [Before](sweep-before.txt) · [now](sweep.txt) |
| Panic formatting gate over the sweep | exit 0. One program links number formatting, the one allowed to |
| `cargo fmt --all --check` | clean |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | clean |
| `cargo test --workspace --locked --no-fail-fast` | 358 suites, 3,578 passed, 0 failed, 445 ignored |
| Public guide wording test, `dx_parity_docs` | 2 passed |
| Unsafe map | 1,087 sites, each justified, each host site reached by a test |
| Public API lock | current, 28 packages |
| Doc links, citations, evidence bundles | 948 link destinations. 225 citations, 0 unresolved. 66 bundles, 0 problems |
| Guide tables against `results.json` | all 4 guides match |
| Generated clients: Python derivation, `manager invoke`, coast clients, C, Kotlin, TypeScript, Codama | every step exit 0 |

## Compiled programs

Each suite ran on the final images, with the test binaries the round above linked. Every one of them that makes a call into another program makes it with a five-field record, on Agave's loader code.

| Suite | Passed | Failed |
| --- | ---: | ---: |
| `counter_frame` | 1 | 0 |
| `single_selector_sbf` | 1 | 0 |
| `treasury_fixture_sbf` | 7 | 0 |
| `vault_fixture_sbf` | 6 | 0 |
| `vault_init_permissions` | 1 | 0 |
| `typed_calls_sbf` | 6 | 0 |
| `holds`, the [scoped holds fixture](../../bench/scoped-holds/README.md) | 6 | 0 |
| `cu`, the [argument forms fixture](../../bench/argument-forms/README.md) | 4 | 0 |

## The other fixtures

Compute units from each fixture's own suite, on the program as committed before this work and on the program now.

| Fixture | Bytes | Rows |
| --- | --- | --- |
| Account groups | 19,344, the same program | Every line the same |
| Argument forms | 8,384 to 8,256 | Set `Option<u64>` interval 75 to 67, cleared 80 to 72. The hand-written twin 66 and 69, the same. All four name rows the same |
| One of | 6,496, the same program | Every line the same |
| Held growth | 14,872 to 14,752 | A growing mark 1,515 to 1,505, between borrows 1,597 to 1,590, a reserve at bind 1,511 to 1,504. Every other line the same |
| Scoped holds | 11,936 to 11,872 | Every line the same |
| Typed calls client | 19,888 to 19,720 | Held path 3,015 to 3,008. A generated call 1,582 to 1,578 |

The assertion in the argument forms suite that failed before this work passes: a set `Option<u64>` interval may cost 1 more than the hand-written twin, and costs 1 more. The suite's allowances for the two string forms were tightened to what it measures, 4 and 3.

## Not run

The Kani proofs and Miri were not rerun, and nothing was sent to devnet. The five-field record and the unset seed pointer ran on Agave's loader through Mollusk and LiteSVM only. `hopper_nft_mint`, the one program that grew, has no compiled suite, so its compute units were not measured. [A later round](../checked-calls-2026-12-13/README.md) added the suite and removed the growth, and [ran both changes on devnet](../checked-calls-2026-12-13/README.md#on-devnet).
