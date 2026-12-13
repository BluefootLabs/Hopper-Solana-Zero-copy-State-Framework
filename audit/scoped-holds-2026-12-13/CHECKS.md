# Checks

December 13, 2026, on the tree this record was committed with. [Back to the record](README.md)

Host toolchain rustc 1.96.0. Programs built with cargo-build-sbf 4.4.0, platform-tools v1.57, sBPF v3. Pina at `7e49c7dde4b2b0d937c02507296e8bee00a1e954`.

| Check | Result |
| --- | --- |
| Comparison driver, 28 fixtures | exit 0. 12 of 17 Hopper rows cheaper, none dearer. All 24 peer rows identical to the December 12 record |
| The four Hopper comparison programs, rebuilt from the final tree | byte for byte the programs of that run. Hashes in [trials/signer-refused.json](trials/signer-refused.json) |
| Sweep of all 88 workspace programs | 88 built, 0 problems. 74 byte for byte what they were, 11 smaller by 5,696 bytes between them, 1 larger by 40, 1 the same size with other bytes, 1 new. [Before](sweep-before.txt) · [now](sweep.txt) |
| Panic formatting gate over the sweep | exit 0. One program links number formatting, the one allowed to |
| `cargo fmt --all --check` | clean |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | clean |
| `cargo test --workspace --locked --no-fail-fast` | 358 suites, 3,577 passed, 0 failed, 445 ignored |
| Public guide wording test, `dx_parity_docs` | 2 passed |
| Unsafe map | 1,084 sites, each justified, each host site reached by a test |
| Public API lock | current, 28 packages |
| Doc links, citations, evidence bundles | 939 link destinations. 225 citations, 0 unresolved. 66 bundles, 0 problems |
| Guide tables against `results.json` | all 4 guides match |
| Generated clients: Python derivation, `manager invoke`, coast clients, C, Kotlin, TypeScript, Codama | every step exit 0 |

## Compiled programs

Each suite ran on the final images, with the test binaries the round above linked.

| Suite | Passed | Failed |
| --- | ---: | ---: |
| `counter_frame` | 1 | 0 |
| `single_selector_sbf` | 1 | 0 |
| `treasury_fixture_sbf` | 7 | 0 |
| `vault_fixture_sbf` | 6 | 0 |
| `vault_init_permissions` | 1 | 0 |
| `typed_calls_sbf` | 6 | 0 |
| `holds`, the [scoped holds fixture](../../bench/scoped-holds/README.md) | 6 | 0 |

## The other fixtures

Compute units from each fixture's own suite, on the program as committed before this work and on the program now.

| Fixture | Bytes | Rows |
| --- | --- | --- |
| Account groups | 19,672 to 19,344 | Every row the same or cheaper. Three titles: in turn 492 to 482, array 395 to 392, `Rest` 653 to 647, six fields 389 to 383, by hand 454 to 448. Six titles: in turn 915 to 899, `Rest` 1,166 to 1,154 |
| Argument forms | 8,456 to 8,384 | `BoundedStr` and the hand-written twin 1 cheaper on all four name rows. `&str` and both interval rows the same |
| One of | 6,816 to 6,496 | Fixed pair 102 to 100 and 65 to 64. `OneOf` and by hand the same |
| Held growth | 14,872, the same program | Every line the same |
| Typed calls client | 19,848 to 19,888 | Held path 3,014 to 3,015. A generated call 1,582, the same. [Why](README.md#what-was-tried-and-dropped) |

One assertion in the argument forms suite fails on both programs, the committed one and this one: a set `Option<u64>` interval costs 75 CU where the hand-written twin cost 67 and costs 66 now, and the test allows 1 over. The gap is older than this work. The same test printed 85 against 84 on the December 7 build and 76 against 68 on the December 10 build. It is not fixed here.

## Not run

The Kani proofs and Miri were not rerun, and nothing was sent to devnet.
