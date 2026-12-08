# Canonical counter and Go client, December 7, 2026

Hopper's canonical stored-seed counter shrank from 5,144 to 4,944 bytes. At bump 250, initialization fell from 3,158 to 3,140 compute units (CU). Every increment in the sweep used 181 CU. The code change lets the compiler see the seed descriptor bounds when validating higher bumps. The program still enforces the canonical bump, checks the account header, tracks borrows and applies the write gate. [Runtime source](../../crates/hopper-native/src/pda.rs) · [Counter program](../../bench/framework-comparison/programs/counter/hopper-seeded/src/lib.rs)

## Paired measurements

Each row runs the archived December 4 ELF and the new ELF with the same program ID, signer, instruction bytes and starting state in the framework comparison VM. The counter holds 57 bytes. Changing the program ID between rows selects a different canonical bump. A higher canonical bump needs fewer curve checks during creation. [Program IDs and raw readings](bump-sweep.json)

| Canonical bump | Previous create CU | New create CU | CU saved | Increment CU, both builds |
| ---: | ---: | ---: | ---: | ---: |
| 255 | 1,493 | 1,491 | 2 | 181 |
| 254 | 1,850 | 1,832 | 18 | 181 |
| 253 | 2,177 | 2,159 | 18 | 181 |
| 252 | 2,504 | 2,486 | 18 | 181 |
| 250 | 3,158 | 3,140 | 18 | 181 |
| 248 | 3,812 | 3,794 | 18 | 181 |

The checked macro hello and default counter rebuilt byte-for-byte to the December 4 artifacts. Macro hello used 113 CU and occupied 824 bytes. Default counter used 1,477 CU to create and 350 CU to increment, in 4,760 bytes. [Hopper control measurements and ELF hashes](hopper-controls.json)

## When storing the seeds saves compute

We ran the hashed, stored any-bump and stored canonical layouts under each of the six program IDs. All paths received the same canonical address for that row. The hashed counter occupied 25 account bytes and used 350 CU per increment. The two stored layouts occupied 57 account bytes and used 181 CU per increment. The extra 32 bytes store the authority. Each update saved 169 CU. At the measured bump of 250, creating and incrementing ten times cost 4,950 CU with canonical stored seeds and 4,977 CU with the hashed layout. These totals count program execution only. [All 24 runs and artifact hashes](layouts.json) · [Replay script](measure_layouts.py)

| Bump | Updates until canonical storage uses less total CU | Updates until any-bump storage uses less total CU |
| ---: | ---: | ---: |
| 255 | 1 | 1 |
| 254 | 3 | 1 |
| 253 | 5 | 1 |
| 252 | 6 | 1 |
| 250 | 10 | 1 |
| 248 | 14 | 1 |

The any-bump form costs 1,486 CU to create and allows multiple valid addresses for one set of seeds. The canonical form enforces one address per seed set. Applications that depend on uniqueness need to account for the canonical creation cost and the additional balance required for the larger account.

## Reproduction

The working tree started at `cf7b1baf7737e3581e26f5e817e629a190cc5925`. The benchmark used `cargo-build-sbf 4.4.0`, platform-tools v1.57, sBPFv3, fat LTO, one codegen unit, optimization level 3 and release overflow checks disabled. The counter handler uses checked arithmetic. Build the new ELF from the tree containing the runtime change. The previous [canonical ELF](../../bench/framework-comparison/results/sbf/v3/counter_hopper_seeded.so) has SHA-256 `df57272418d8d84419a805c5ade544d239a1ab88b328efbab5d38d0fe985ded0`. The new ELF has SHA-256 `3c76ff03c9af6d3145e36bce2fc4f9e903f1625d883c2ee5946314ec002bc92b`.

```sh
CARGO_PROFILE_RELEASE_LTO=fat CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 \
  CARGO_PROFILE_RELEASE_OPT_LEVEL=3 CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS=false \
  cargo build-sbf --manifest-path bench/framework-comparison/programs/counter/hopper-seeded/Cargo.toml \
  --arch v3 --tools-version v1.57 --sbf-out-dir target/canonical-check -- --locked
cargo run --release --locked -p hopper-framework-verifier -- \
  --so target/canonical-check/counter_hopper_seeded.so --case counter \
  --program-id HgoYVddFXYMVMNoZNrQTRK8Dgzw97eHovC3GaSN9fE5u \
  --initialize-data 00 --increment-data 01 --initialize-takes-bump \
  --account-size 57 --account-discriminator 5d --bump-offset 56 --count-offset 16
```

## Peer controls

Pina's comparison fixtures at `e54da905c161e366f4c0a4d164457aff6a6a4320` use Pinocchio 0.12.0. Rebuilding them with Hopper's v1.57 comparison toolchain produced hello at 111 CU and 2,520 bytes, and counter at 1,489 CU to create, 1,719 CU to increment and 5,336 bytes. The reference hello logs a message without reading accounts or instruction data. The checked Hopper hello also validates its instruction and signer. Other framework timings in the December 4 table are attributed to their original publishers. [Pinocchio measurements and ELF hashes](pinocchio.json) · [Pina source and published comparison](https://github.com/pina-rs/pina/blob/e54da905c161e366f4c0a4d164457aff6a6a4320/docs/src/framework-comparison.md)

Adding the first-byte discriminator, exact one-account count and signer checks to the stock Pinocchio fixture measured **127 CU and 3,024 bytes** on success. Hopper's checked macro used **113 CU and 824 bytes** for the same call. This local control preserves the upstream Pinocchio entrypoint and logging call. Implementations with other entrypoints may produce different results. [Exact source change](pinocchio-checked.patch) · [Control measurement](checked-hello.json)

SIMD-0449 gives programs a table of account pointers. SIMD-0683 proposes exposing lengths and a pointer through VM registers. Those changes reduce entrypoint work across frameworks. The 169-CU update saving above is a different operation: the counter can validate an address from the account's stored seeds and owner instead of hashing the seeds again. Both layout measurements used the same loader. [SIMD-0449](https://github.com/solana-foundation/solana-improvement-documents/blob/main/proposals/0449-direct-account-pointers-in-program-input.md) · [SIMD-0683](https://github.com/solana-foundation/solana-improvement-documents/blob/main/proposals/0683-input-metadata-vm-registers-r3-r5.md)

Anchor's December 7 `AccountLoader` change checks the discriminator length plus the typed body size before projecting account data. Hopper's `check_loadable` checks the borrow state, typed projection, header and required length. Those checks are part of the cost of a usable typed account and belong in comparisons of equivalent operations. [Anchor source at the change](https://github.com/solana-foundation/anchor/blob/f600d8a0291de215c08ab7b10a866e3c013940a6/lang/src/accounts/account_loader.rs#L162-L172) · [Hopper runtime](../../crates/hopper-runtime/src/account.rs)

Jiminy packs multiple variable-length arrays behind one account header. Quasar's `InterfaceAccount<T>` lets a program accept a typed account owned by any program in its declared owner set. Both solve problems inside an account a caller has already selected. For a rule such as “consume this claim once,” the framework also has to determine which claims must share a writable account. Claims in different segments of the same account still share its write lock. Hopper's earlier placement experiments examine this question. The counter measurements here quantify the compute cost of address validation on a single account. [Jiminy segment layout](https://github.com/QuarksBlueFoot/jiminy/blob/fbf8567d457c09f73ea65427f34c4e776ada1cd7/crates/jiminy-core/src/account/segment.rs) · [Quasar interface account](https://github.com/blueshift-gg/quasar/blob/b0de7db4cd271654a2dcf78807dd865e98e0b339/lang/src/accounts/interface_account.rs) · [Claim placement and prior art](../../research/framework-sources-2026-11-27.md)

## Public devnet and generated Go client

The generated Go package derived the counter from the program and authority, found canonical bump 250, and built both instructions with their account order, privileges and instruction bytes. Hopper CLI signed and submitted those bytes. A separate reader verified the finalized account owner, discriminator, 57-byte length, authority, stored bump and count after each call. The program dumps taken before and after the two calls both matched the local ELF by SHA-256. [Deployment](https://explorer.solana.com/tx/3VsY9y4XqN3ioHjUifSCEjxCrDfURLTELECLtr9ts1hw6qhUtPjDmAH9T2QncBDMoph8eo6FYChzoG2f5jyqH1v6?cluster=devnet) · [Receipt with exact account bytes](devnet.json)

| Instruction | Finalized slot | CU | Count after the call |
| --- | ---: | ---: | ---: |
| [Initialize](https://explorer.solana.com/tx/3CAa8EvtqMNtB1T6MphFXDStSYBkp97ersYvkoN7wyAbQ7RtMBA1Sgm8fKkqDWV8JMwgS4u5LWCHLVWPug2P8bVG?cluster=devnet) | 530711576 | 3,140 | 0 |
| [Increment](https://explorer.solana.com/tx/2LLW4v4toyMiVz6D6iqVL3qLBGKKnJK9umEUBSJ9yKJ96ciwbnZipA1iobmBcdkXsqayATKT6FefmJTk6Ho2nDzP?cluster=devnet) | 530711587 | 181 | 1 |

To replay the client side offline, generate the Go package and run it against the two finalized account snapshots. The test derives the PDA, builds the instructions, and reads the authority, bump and count through the generated decoder. [Replay test](devnet_test.go)

```sh
mkdir -p target/counter-go
hopper compile --emit manifest --package counter-hopper-seeded --out target/counter-go/hopper.manifest.json --force
hopper compile --emit go @target/counter-go/hopper.manifest.json --out target/counter-go/client.go --force
cp audit/canonical-counter-go-2026-12-07/devnet.json audit/canonical-counter-go-2026-12-07/devnet_test.go target/counter-go/
(cd target/counter-go && go test -v client.go devnet_test.go)
```

## Framework checks

We recovered the 85 ELFs from the immediately preceding local verification round and compared every SHA-256 digest with the new matrix. **84 files are identical.** Only `counter_hopper_seeded.so` changed, from 5,144 to 4,944 bytes. [Differences against the previous build](binary-differences.json)

All 85 deployable workspace packages built from a fresh Cargo target with platform-tools v1.57 and sBPFv3. The matrix counter ELF also matched the deployed bytes. The 366 schema tests, nine borrowed-slice integration tests and twelve compiled stored-seed counter tests passed. The Go 1.27.4 wire suite passed all seven tests, including 152 SDK-derived addresses and 500 curve inputs. The generated C fixture compiled with GCC's strict conversion warnings and passed its wire assertions. [Workspace artifact sizes and SHA-256 hashes](program-builds.json) · [Go wire tests](../../scripts/fixtures/client_wire_test.go) · [Go address tests](../../scripts/fixtures/program_address_test.go)

We also ran the Go implementation against the prior C-client research corpus. Its independent Python reference uses integer arithmetic and SHA-256, including field boundaries and message lengths around SHA-256 block boundaries. All 481 addresses and 24,032 curve classifications matched. The extended input file has SHA-256 `19c4be8df1de2853f737b4eac07671d31755f2795f92276d285f768abb2f3449`. The CI workflow includes the smaller SDK-derived corpus. [SDK fixture](../../crates/hopper-runtime/tests/fixtures/program_address_vectors.txt)

All 112 Go packages emitted from distinct repository and research manifests compiled with the Go module proxy disabled. Fifty-seven packages exposed at least one resolved instruction builder, with 117 builders in total. The new client reproduced the devnet instruction bytes through both the program's Rust manifest and the JSON manifest reader. Compilation covered the full corpus. The wire, address-vector and devnet checks exercised specific fixtures. [Corpus, manifest hashes and normalized Go source hashes](go-corpus.json)

The freshly built four-instruction vault occupied 8,968 bytes. Its create, deposit, withdraw and close paths used 1,385, 1,259, 105 and 161 CU respectively. The treasury occupied 25,384 bytes. Its `init_treasury`, `set_paused` and `deposit` paths used 1,454, 83 and 1,241 CU. The published peer leaders for those three cases remain 1,423, 65 and 1,217 CU. Pina's published treasury is 23,400 bytes. The default counter still uses 350 CU per update against Quasar's published 338 CU. [Treasury flow](../../bench/framework-comparison/verifier/tests/treasury_fixture_sbf.rs) · [Vault flow](../../bench/framework-comparison/verifier/tests/vault_fixture_sbf.rs) · [Peer comparison](https://github.com/pina-rs/pina/blob/e54da905c161e366f4c0a4d164457aff6a6a4320/docs/src/framework-comparison.md)

All six vault and four treasury SBF tests passed with their baseline binaries supplied. Enabling the vault's optional `canonical-bump` feature produced a 9,312-byte ELF and a 1,731-CU create. Its other three instruction costs matched the default vault. The separate historical vault artifact in the comparison has its own hash and may include changes from earlier rounds. [Canonical vault measurements](canonical-vault.json)
