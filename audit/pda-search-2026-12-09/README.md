# Hopper counter measurements, December 9, 2026

The default Hopper counter incremented at **336 CU**, four below PR 6. Its executable grew by 48 bytes. A counter that stores its authority and canonical bump incremented at **171 CU**. At bump 250 its creation fell from 3,131 to **3,061 CU**, with a 24-byte increase in the executable. Both builds ran on public Solana devnet and the account owner, bump and count matched the expected values after both transactions. The program dumps before and after execution matched the locally measured executables. [Default receipt](devnet-default.json) · [Stored-seed receipt](devnet-stored.json)

## Counter built from each framework

Every row used the same Windows x86-64 builder, platform-tools v1.57, sBPF v3, fat LTO, one codegen unit, optimization level 3 and disabled release overflow checks. Mollusk 0.15.1 ran the same program ID and authority, with each program's discriminator, account layout and instruction ABI. The canonical bump was 250. The verifier checked the created account and the incremented count. Executable bytes measure the whole stripped ELF. [Inputs, hashes and results](counters.json) · [Comparison fixtures](https://github.com/pina-rs/pina/tree/c6976b68a322557bbb21a587ec390d85fc976b37/benchmarks/framework-comparison/programs/counter)

| Implementation | Executable bytes | Account bytes | Create CU | Increment CU |
| --- | ---: | ---: | ---: | ---: |
| Hopper default | 4,024 | 25 | 1,469 | 336 |
| Hopper canonical stored seeds | 4,232 | 57 | 3,061 | 171 |
| Quasar 0.2.0 release branch | 10,568 | 10 | 3,447 | 338 |
| Pina 0.26.0 default | 4,256 | 10 | 1,484 | 342 |
| Pinocchio 0.12.0, handwritten | 5,336 | 10 | 1,489 | 1,719 |
| Anchor v2 2.0.0-rc.4 | 8,216 | 24 | 3,556 | 640 |

Hopper's default fixture and the Pina and Pinocchio fixtures accept a supplied bump at creation. Quasar and Anchor derive theirs, and Hopper's canonical fixture checks that every higher bump would fail. Hopper stores a 16-byte layout header in both variants. Storing the authority adds 32 account bytes and lets subsequent instructions authenticate the signer against the stored key without hashing. At bump 250, one creation plus ten updates costs **4,829 CU** with the default Hopper layout and **4,771 CU** with canonical stored seeds. The latter also enforces a unique address per authority. This comparison covers execution costs. Account funding depends on the chosen layout.

Quasar's release branch was still `5d6adbb` (November 24). Its repository default branch was `b0de7db` (July 13) and uses a different constraint and instruction syntax. The published fixture compiled directly against the newer release branch. Pina's published comparison uses platform-tools v1.58. The fresh builds above use v1.57 throughout. [Quasar release revision](https://github.com/blueshift-gg/quasar/commit/5d6adbbe9866f31b031300065dc4551c6f3f251c) · [Pina's build recipe](https://github.com/pina-rs/pina/blob/c6976b68a322557bbb21a587ec390d85fc976b37/scripts/benchmark-frameworks.ts)

## Native PDA hashing

Agave 4.5.0 charges each SHA input slice a minimum memory-operation cost, then hashes its bytes into the same digest. Hopper checks the original seed count and lengths before it combines a final one-byte seed with the 32-byte program ID. During a search, a single descriptor spans that pair and Hopper changes the candidate byte in place. Both the address finder and the canonicality validator use this loop. The supplied base seeds stay borrowed, the marker stays constant, and every candidate examined for canonicality still receives a curve check. The one-shot hash comparison retains its original contract. [Agave hash implementation](https://github.com/anza-xyz/agave/blob/v4.5.0/syscalls/src/lib.rs) · [Hopper implementation](../../crates/hopper-native/src/pda.rs)

| Canonical bump | PR 6 creation CU | Workspace creation CU | CU saved |
| ---: | ---: | ---: | ---: |
| 255 | 1,483 | 1,481 | 2 |
| 254 | 1,823 | 1,817 | 6 |
| 253 | 2,150 | 2,128 | 22 |
| 252 | 2,477 | 2,439 | 38 |
| 250 | 3,131 | 3,061 | 70 |
| 248 | 3,785 | 3,683 | 102 |

The default counter used 1,469 CU to create and 336 CU to update in all six samples. Every canonical stored-seed update used 171 CU. The macro hello, default vault and default treasury ELFs were byte-identical to PR 6. The canonical vault used 1,715 CU to initialize, down from 1,721, and grew from 8,088 to 8,112 bytes. The macro hello still uses 113 CU, and the default treasury uses 75 CU to set the pause flag, 1,237 CU to deposit and 1,437 CU to initialize. Results for unconstrained programs or different instruction mixes require separate measurement. [PR 6 measurements and branch verification](../pr-verification-2026-12-08/README.md)

## Go instruction construction

The program manifest now generates a Go resolver that returns required PDA keys and their canonical bumps together. For an instruction taking a bump, the caller assigns the corresponding returned byte and passes the resolved accounts to the explicit builder. The existing resolved instruction builder remains available. [Usage and example](../../docs/CLIENT_GENERATION.md#go-generation)

On the inspect fixture, finding the bump then calling the resolved builder took a median **36,899 ns** and 886 allocations per instruction. Resolving once and building explicitly took **18,440 ns** and 444 allocations. Both paths emitted identical instruction data, account order and privileges. The figures are five runs of 8,192 constructions each, one CPU, Windows amd64, i9-13900K, Go 1.27.4, with the same sequence of seed values. Both devnet creation instructions used the new API. [Executable fixture and benchmark](../../scripts/fixtures/choice_accounts_test.go)

## Reproduction

Build the Hopper counter and peer fixtures with `cargo build-sbf --lto --arch v3 --tools-version v1.57 --manifest-path <fixture>/Cargo.toml --sbf-out-dir <output> -- --locked` and the release environment specified above. Build the host runner with `cargo build --locked --release -p hopper-framework-verifier --bin framework-verifier`. Give it `--so <output>/<elf>` followed by the exact `verifierArgs` in the peer entry. For the canonical sweep, substitute each program ID in `samples`. The PR 6 comparator was rebuilt separately at `ce2092f2aeced2eb8d37f2fc285912117b5428cf`. [Machine-readable results](counters.json)

For the Go timing, export the `one_of_integration` manifest, generate `client.go` with `hopper compile --emit go @manifest.json --out client.go`, place `choice_accounts_test.go` beside it and run `go test -run '^$' -bench BenchmarkInspectAddressResolution -benchtime=8192x -count=5 -cpu=1 client.go choice_accounts_test.go`. The framework's 137 native, 523 runtime and 366 schema unit tests passed. The compiled canonical PDA, seeded counter, vault and treasury fixtures passed 4, 12, 6 and 5 Mollusk tests respectively. The source audit covered 386 Rust files across 29 public packages. The Go corpus check compiled 115 generated packages.

## Branch and upstream review

All seven remote Hopper branch heads matched the December 8 inventory. PR 5 and PR 6 remained open at `4912577` and `ce2092f`. GitHub reported billing prevented the hosted jobs from starting. The local changes and devnet deployments recorded here are unreleased. [PR 5](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/pull/5) · [PR 6](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/pull/6)

Agave 4.5.0 became the stable release December 8. The official devnet RPC identified itself as 4.5.0-rc.1 during these checks. The Pinocchio head moved by one dependency update to solana-address 2.9.1. The Pina, Quasar, Jiminy and Anchor default heads matched the previous review. Jiminy's segment table solves an intra-account layout problem. Solana's write locks are per account key, so placing independent mutations in different accounts still matters even if each mutation uses a zero-copy view. These counter tests measure one writer and do not benchmark contention. [Agave release](https://github.com/anza-xyz/agave/releases/tag/v4.5.0) · [Pinocchio change](https://github.com/anza-xyz/pinocchio/commit/3baaa92bf1252103f5a5894df0b6c8efbacade2e) · [Jiminy segment table](https://github.com/QuarksBlueFoot/jiminy/blob/fbf8567d457c09f73ea65427f34c4e776ada1cd7/crates/jiminy-core/src/account/segment.rs) · [Hopper placement example](../../examples/hopper-once/README.md)
