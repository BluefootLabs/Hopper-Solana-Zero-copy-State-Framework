# December 12 framework comparison

**Follow-up.** The [expanded baseline](../framework-baseline-2026-12-12/README.md) includes Pinocchio's r2 entrypoint, the narrower dispatch change, new application replays and [all peer rows](../framework-baseline-2026-12-12/scorecard.md). The earlier measurements below document the individual experiments. The [native proof record](verification.json) covers 27 original obligations across runs. The [scanner rerun](../framework-baseline-2026-12-12/scanner.json) verified all 91 partitions.

The December 12 upstream check reproduced every measured release tag, default branch and active comparison branch in the eight-repository inventory. Anchor's highest 1.x and v2 tags remained `v1.2.2` and `v2.0.0-rc.4`. GitHub designates `v1.2.2` as its latest release. Its release list also includes subsequently published 0.x maintenance releases. [Git references and release timestamps](refs.json) · [Upstream check](check-refs.py) · [Anchor 1.2.2](https://github.com/otter-sec/anchor/releases/tag/v1.2.2)

## Two-account instructions

Solana's loader puts the first canonical account immediately after the account count. We tested deriving that pointer directly and taking the second pointer from the loader's deduplicated table. This could save a load for any instruction with exactly two accounts and a variable-length payload. The alternatives were to carry a validated account through the write guard or change the address calculation for the table. We chose the direct pointer because it required no change to the account format or the handlers. [Runtime patch](two-views.patch)

| Executable or operation | Control | Trial |
| --- | ---: | ---: |
| Counter bytes | 4,000 | 3,992 |
| Counter initialize CU | 1,463 | 1,464 |
| Counter increment CU | 335 | 334 |
| Vault bytes | 7,200 | 7,216 |
| Vault initialize CU | 1,369 | 1,372 |
| Vault deposit CU | 1,245 | 1,248 |
| Vault withdraw CU | 91 | 92 |
| Vault close CU | 126 | 127 |

The vault regressions and extra CU on counter initialization disqualified the change. We restored the original runtime. The other 26 release rows matched their controls, including executable hashes. The counter kept its 25-byte account and 1,064,880-lamport rent minimum, and all five benchmark account layouts matched. The run used the December 11 toolchain, source revision and peer pins. [Full comparison](two-views/comparison.json) · [All 28 measurements](two-views/flows.json) · [Additional sBPF v0 and v3 variants](two-views/results.json) · [Release build hashes](two-views/builds.json) · [Per-peer scorecard](../framework-cycle-2026-12-11/scorecard.md)

All 11 tested counter input lengths, from 1 to 9 bytes plus 16 and 17 bytes, took 334 CU and produced the expected state. Three invalid selectors or empty inputs returned the same error as the control. Passing one account in both roles preserved each account and reproduced the control errors for a system wallet, a counter and an unsigned counter. All 14 compiled hello, vault and treasury regression tests passed. [Input lengths](two-views/padding.json) · [Instruction refusals](two-views/counter-refusals.json) · [Duplicate accounts](two-views/duplicate-replay.json) · [Duplicate observer patch](two-views/duplicate-observer.patch) · [Compiled tests](two-views/suites.json)

## Fixed-width entrypoint trial

We tested the first-account pointer change separately on instructions with a fixed payload width. The alternatives were to change how the entrypoint locates the loader table or to pass a validated account through the write guard. The direct pointer kept both the declared width check and the loader's resolution of duplicate roles. [Runtime patch](fixed-pair.patch)

Guardian pause stayed at **66 CU**. Treasury shrank from 21,160 to 21,136 bytes, but deposit rose from 1,227 to 1,230 CU. Vault grew from 7,200 to 7,216 bytes and its four operations cost 3, 3, 1 and 1 CU more. The other 26 release binaries and all 14 additional variant measurements matched the control. All account layouts matched. A separate build reproduced all four candidate Hopper binaries and all 28 VM results. We reverted the change. [Full comparison](fixed-pair/comparison.json) · [Executable hashes](fixed-pair/builds.json) · [CU and rent](fixed-pair/flows.json) · [Additional variants](fixed-pair/results.json)

The admin set the treasury itself as guardian. With both roles resolving to the same account, an authorized pause changed only its pause byte. Four refusals preserved the complete account and returned the same errors as the control. The unsigned case cost 1 CU more and both wrong-width cases cost 2 CU more. All 14 compiled regression tests passed. [Duplicate-role probe and results](fixed-pair/guardian-duplicates.json) · [Probe source](fixed-pair/treasury-alias-probe.rs) · [Compiled tests](fixed-pair/suites.json) · [Padded counter calls](fixed-pair/padding.json) · [Counter refusals](fixed-pair/counter-refusals.json)

## Two-account fast reader

Kani verified all 90 distinct frames in the original two-account fast-walk obligation. Each account length ranged from zero through eight. The second slot was either another canonical account or a duplicate of the first. A duplicate serializes no length, so the 162 possible inputs produce 90 byte-distinct frames. A host test compared every input against the original writer. Both readers agreed on account offsets in every case, and the fast reader returned the expected empty instruction and all 32 bytes of the supplied program ID. The initial 32-byte comparison reached the harness's ten-iteration limit. Four eight-byte comparisons kept the same assertion and passed with unwinding checks enabled. [All 90 Kani verdicts and encoded-input bounds](fast-walk-proof.json)

The fast-reader proof brought native coverage to 22 of the original 27 obligations. [Prior native, Miri, fuzz and workspace results](../framework-cycle-2026-12-11/safety.json)

After generalizing the frame writer, the one-account proof passed again on all 81 inputs. The retained CLI and proof changes passed 3,542 workspace tests across 304 suites, including trybuild. The workspace reported 139 ignored tests. All four packer unit tests also passed separately. [Workspace and proof results](verification.json)

The first 90 two-account frames established that the materializing reader borrows the exact 32-byte program ID selected by the checked parser. The host test compared all 1,458 input encodings with the original writer. The separate scanner copies the ID. Its largest concrete frame exhausted a 4.8 GB process limit during CBMC formula conversion. The later partitioned proofs cover all 810 distinct materializing frames and all 90 scanner record layouts. [Initial experiments](parser-proof-experiments.json) · [Materializing reader](fused-two-account-proof.json) · [Scanner](scanner-proof.json)

## Two-account marker errors

Kani verified all 100 partitions of the checked parser's two-slot marker model. The original domain contains 47,775,744 parameter combinations. Exactly 1,458 are valid. On every invalid combination the parser returned `MalformedDuplicateMarker` with the first offending slot and its exact marker. The proof covers every byte value in both marker positions, both account lengths from zero through eight, and all nine instruction lengths. It also allows arbitrary bytes in the instruction and program-ID trailer.

The retained proof uses one partition per pair of record shapes. A canonical record has nine possible lengths. A duplicate has one shape and a symbolic marker. This avoided materializing a symbolic 20 KB account when the parser only needed its marker. This proof brought native coverage to **23 of 27**. [All 100 verdicts, source hashes and command](marker-proof.json) · [Proof source](../../crates/hopper-native/src/raw_input/kani_proofs/oracle_rejects_exactly_the_malformed_markers.rs)

## Where the four CU gaps occur

Each trace reports the instructions executed by the compiled application in the successful comparison call. The meter also charges for syscalls and CPIs. The traced verifier reproduced every operation's scorecard CU in the seven executables it loaded. Two builds of the observer reproduced the same eight sequences of program counters and instructions. [Full traces, instruction bytes and executable hashes](instruction-traces.json) · [Observer build](trace-observer.py) · [Dependency lock](trace-observer.lock) · [Replay driver](trace-gaps.py)

| Operation | Hopper CU | Peer CU | Hopper instructions executed | Peer instructions executed |
| --- | ---: | ---: | ---: | ---: |
| Checked macro hello | 112 | 111, Pinocchio | 12 | 11 |
| Default counter increment | 335 | 330, Quasar master | 98 | 83 |
| Guardian pause | 66 | 64, Quasar master | 66 | 64 |
| Treasury deposit | 1,227 | 1,217, Quasar release | 131 | 121 |

The two deposits made the same System CPI. Each used 1,096 CU beyond its own instruction count. Hopper reached an exit through an unconditional jump twice. Quasar release did so once. The counters differed by 15 executed instructions and 5 metered CU. Hello's final five instructions were identical, starting with the log address, and the difference occurred before the log.

## Fold unconditional branches to returns

The traces suggested three ways to reduce work on successful calls. The compiler could keep separate function epilogues, the runtime could change how it converts errors at the entrypoint, or the packer could replace an unconditional branch to an exit with an exit in the same instruction slot. We tested the packer because it can preserve all conditional checks, data offsets, instruction addresses and file lengths. The option follows unconditional chains backwards from ordinary exits. The default pack command still performs section stripping alone.

```sh
hopper pack --fold-returns built.so deploy.so
```

We passed the same flag to every peer. Across 42 workload and framework combinations, **135 of 172** successful instruction measurements fell and the remaining 37 tied. Hopper saved 1 or 2 CU on **16 of its 17** measured instructions. Treasury deposit fell from 1,227 to 1,225 CU and guardian pause from 66 to 65. The folded Quasar release used 1,216 and 64 respectively. The default counter fell from 335 to 334 CU, and Quasar master from 330 to 329. Checked macro hello stayed at 112 CU against Pinocchio's 111. Hopper still leads 13 of the 17 shared rows. [Per-peer CU, deployment sizes and rent](deployment-scorecard.md) · [Paired executable hashes, inputs and VM results](deployment-flows.json) · [Reproduction driver](fold-returns.py)

The packed and folded executables had equal lengths on every row. Hopper's hello, counter, vault and treasury deploy in 488, 3,712, 6,912 and 20,872 bytes. Pina's reduced-check hello is 416 bytes and its optional counter is 3,608. Folding kept the 25-byte counter at 1,064,880 rent-exempt lamports. The stored-seed update fell from 170 to 169 CU and still requires 57 bytes and 1,287,600 lamports. [Additional executable variants and account costs](deployment-variants.json)

A fresh run of the full comparison from source reproduced all 28 release ELF hashes, CU readings, account sizes and rent values. All 14 locally measured variants and cross-checks also matched. The runner passed its ordinary regression checks. [Rebuild receipt, compiler profile and lockfile hashes](retained-rebuild.json)

Of 87 Hopper programs, 84 contained eligible branches. An independent checker followed every original branch chain to a return and checked all other bytes against the plain deployment copy. All **2,549 replacements** passed. Repacking each folded program produced identical bytes. The 14 compiled hello, vault and treasury tests passed on folded copies. Padded counter calls, three invalid instruction inputs and three duplicate-account cases also preserved their outcomes, including account state on the duplicate refusals. [87-program matrix](deployment-matrix.json) · [Independent checker](check-return-folds.py) · [Compiled regressions](deployment-suites.json) · [Counter checks](deployment-counter-checks.json)

### Application upgrades on Agave 4.4.2

The Drift faucet contained 41 eligible branches. We deployed the plain and folded 15,120-byte versions on two private ledgers. Both used the historical faucet as the starting program, the same immutable CPI caller, the same mint and the same payer. The published Drift SDK minted 513 tokens before and after each upgrade. The recipient and log subscriptions stayed live. The five account snapshots matched across runs, including owners, lamports and data hashes. [Both transaction and subscriber receipts](deployment-faucet.json) · [Paired replay](paired-faucet.py)

| Transaction | Plain deployment CU | Folded deployment CU |
| --- | ---: | ---: |
| Historical faucet initialize | 13,348 | 13,348 |
| Historical faucet mint through caller | 7,710 | 7,710 |
| Hopper faucet mint through caller | 3,083 | 3,080 |
| Hopper transfer mint authority | 1,887 | 1,884 |

In a separate local upgrade, the 3,608-byte Whirlpool port had zero branches eligible for this pass. Its seven transactions reproduced the earlier wire data, pool hashes, errors and CU. The Anchor account subscriber saw fee rates of 123, 10,000 and 123. [Whirlpool replay and installed image hashes](deployment-whirlpool.json)

Marinade's two-instruction port also passed an independent event test on a fresh local ledger. The same immutable caller paused and resumed the historical account before and after the loader upgrade. Both Anchor event listeners survived. All four callbacks matched the transaction signature, slot and payload, and three refusal cases retained the same errors and complete account bytes. [Marinade state, events and measured CU](marinade/README.md)

## Smaller deployment headers

The linker left one 56-byte all-zero program header after the loadable segments' headers. We considered changing the linker script, rearranging read-only data, and removing that empty entry when producing a deployment copy. We chose the last approach because SIMD-0189 defines segment file offsets relative to the end of the table. It let us shrink the file while preserving every loadable byte and virtual address. [SIMD-0189 program headers](https://github.com/solana-foundation/solana-improvement-documents/blob/main/proposals/0189-sbpf-stricter-elf-headers.md#program-headers)

```sh
hopper pack --compact-headers --fold-returns built.so deploy.so
```

The option saved **56 bytes on each of 42 framework/workload combinations**. All 172 instruction measurements matched in each of the two modes, plain and return-folded. Every account size and rent value matched as well. An independent segment comparison verified the loadable bytes and virtual addresses on 87 workspace programs. Packing each result again produced identical bytes. [All sizes, hashes and VM results](compact-headers.json) · [Per-peer scorecard](deployment-scorecard.md) · [Reproduction and independent checker](check-compact-headers.py)

| Hopper program | Previous deployment bytes | Compact deployment bytes | Exact-size ProgramData rent minimum on devnet |
| --- | ---: | ---: | ---: |
| Macro hello | 488 | 432 | 1,557,875 lamports |
| Default counter | 3,712 | 3,656 | 9,859,675 lamports |
| Vault | 6,912 | 6,856 | 18,099,675 lamports |
| Treasury | 20,872 | 20,816 | 54,046,675 lamports |

Finalized devnet RPC quotes put the saving at **144,200 lamports per exact-sized ProgramData account** at slots 532,201,017 through 532,201,029. Existing upgrade allocations can be larger. Pina's reduced-check hello took 360 bytes and its optional SIMD counter took 3,552 bytes under the same packaging. [Rent quotes and account lengths](compact-header-rent.json) · [Rent query](quote-header-rent.py)

The private Agave loader installed the 3,552-byte Whirlpool port. Its seven transactions reproduced the control CU, pool hashes and errors, and the subscriber observed all three fee changes. All 14 compiled hello, vault and treasury regression tests passed with compact deployment headers. [Upgrade receipt](compact-whirlpool.json) · [Compiled tests](compact-header-suites.json)

Both flag orders applied directly to all 42 original executables produced the recorded compact and return-folded hashes. After header compaction, the full workspace passed 3,543 tests across 304 suites, including trybuild and all five packer tests. Cargo reported 139 ignored tests. [Workspace and flag-order receipts](verification.json)

## Branch redirection

We considered narrowing error conversion, changing instruction dispatch order, and redirecting direct branches through chains of unconditional jumps. We tried redirection on copies of every compact deployment because it preserves instruction positions, data and the original branch condition. The experiment rewrote 76 target offsets on plain copies and 73 on return-folded copies. Across both sets of 42 executables, all 344 CU measurements tied their controls. Program sizes, account layouts and rent also matched. The CLI retains its previous behavior. [Per-peer measurements and changed offsets](branch-threading/measurements.json) · [Reproduction](branch-threading/replay.py)

## Inlining entrypoint errors

An additional packer experiment used a taken unsigned immediate comparison to determine the outcome of a second comparison on the same register. The packer redirected two forward edges in each of the packed and folded sets of 42 executables. Anchor v2's vault and treasury deposits each saved 2 CU in both modes. Every Hopper instruction tied. The candidate stayed out of the CLI. [All programs, offsets and VM results](known-branch/measurements.json) · [Reproduction](known-branch/replay.py)

We considered sharing the conversion to a Solana error code, inlining it at each typed entrypoint, or changing how individual account guards return an error. We tested inlining in an isolated copy. Each of the four control builds reproduced its original ELF hash before the change. The 28-row release comparison reproduced the 24 peer results and all account layouts. Fourteen compiled tests passed. The counter also kept its CU on all 11 tested instruction lengths and its errors on three invalid inputs. [Candidate patch](inline-refusal.patch) · [Release comparison](inline-refusal/flows.json) · [Compiled tests](inline-refusal/suites.json) · [Counter refusals](inline-refusal/counter-refusals.json)

| Hopper fixture | Original bytes | Candidate bytes | Measured change |
| --- | ---: | ---: | --- |
| Macro hello | 776 | 736 | Hello stayed at 112 CU |
| Default counter | 4,000 | 4,008 | Initialize rose from 1,463 to 1,466 CU |
| Vault | 7,200 | 7,360 | All four operations rose by 2 to 7 CU |
| Treasury | 21,160 | 22,272 | Pause rose from 66 to 68 CU and deposit from 1,227 to 1,228 CU |

The independent source rebuild finished all 28 release fixtures and the 14 additional compiler variants. The candidate failed the size and compute gates. The shared error conversion remains in the runtime. [Source rebuild](inline-refusal/results.json) · [Changed rows and additional profiles](inline-refusal/comparison.json) · [Accepted counter instruction lengths](inline-refusal/padding.json)

## Three-account reader tests

The original three-account proof generator has 39,366 combinations of legal marker values, account lengths and instruction lengths. Duplicate records omit their data length, leaving 8,910 distinct encodings. A native test compared the two encoders on all 39,366 combinations and ran each distinct frame through both the four-view and one-view readers. All 17,820 comparisons matched the checked parser on account count, resolved account addresses, instruction range and the 32-byte program ID. The native suite passed 142 tests. [Inputs, cases and test receipt](verification.json)

For the one-view reader, Kani verified all 24 combinations of physical record shapes, including duplicates that refer to duplicates. Each of 24 independent checked-parser runs proved the exact cursor before the next record read. For every shape both readers agreed on the instruction range and the address of the trailing 32-byte program ID. Instruction lengths ranged from 0 to 8 and all 40 tail bytes could vary. [First 48 verdicts](skip-only-proof.json)

The full reader initially exhausted a 7.5 GB solver address space converting its formula. Proving the count, marker and next pointer at the slot that uses each value made the full comparison tractable. The maintained proof ran all three implementations against the same physical layout. Its 24 checked-parser, 24 one-view and 24 full-reader cases all passed. Every returned account pointer and trailer pointer matched, including the duplicate-of-duplicate case. [All 72 verdicts and source hashes](three-account-proof.json) · [Solver experiments](parser-proof-experiments.json)

The two-account materializing reader passed Kani on all 810 distinct frames produced by the original 1,458 input tuples. Each case checked the resolved account pointers, instruction slice and exact borrowed program ID against the checked parser. [Partition list, log hashes and proof scope](fused-two-account-proof.json)

## Two-account scanner

We tested a direct comparison of the scanner's owned program ID, a comparison of one arbitrary byte, and a split at the point where the scanner copies the ID. The first two exceeded the solver's resource limit. In the split version, 90 Kani cases checked the account span, instruction range and exact trailer pointer against the checked parser. Each case covered all instruction lengths from 0 to 8 with arbitrary tail bytes. A separate case checked the copy of every possible 32-byte ID. It also passed a stronger replay with arbitrary instruction contents and lengths. [Harnesses, input bounds and verified source hashes](scanner-proof.json)

On this source the Tree Borrows Miri lane passed 70 tests. All five fuzz targets completed successfully, with 72,920,305 executions in total. The workspace passed 3,544 tests across 304 suites, including trybuild, with 139 ignored. The full compiler and VM comparison is the remaining check on deployment behavior for this refactoring. [Workspace, Miri and individual fuzz receipts](verification.json)

## Packed writable and borrow check

The existing guard checks writability and borrow state together, then reads the write flag on failure to choose the error. We compared retaining that check, classifying the error from the word already loaded, and varying the lowering when another account needs a PDA signing seed. The first experiment reused the loaded word throughout. Kani checked it against the original error precedence for all 32-bit header values on the little-endian target. All 14 compiled fixture tests passed. [Candidate patch](writable-guard/candidate.patch) · [Header proof and toolchain](writable-guard/receipt.json) · [Compiled tests](writable-guard/suites.json)

| Release fixture | Original bytes | Candidate bytes | Selected operation | Original CU | Candidate CU |
| --- | ---: | ---: | --- | ---: | ---: |
| Hello | 776 | 776 | Hello | 112 | 112 |
| Counter | 4,000 | 3,984 | Increment | 335 | 334 |
| Vault | 7,200 | 7,136 | Deposit | 1,245 | 1,244 |
| Treasury | 21,160 | 21,016 | Guardian pause | 66 | 65 |
| Treasury | 21,160 | 21,016 | Deposit | 1,227 | 1,226 |
| Treasury | 21,160 | 21,016 | Create proposal | 1,566 | 1,568 |

Twelve of the 17 Hopper instructions improved. The proposal trace executed 362 program instructions against the original 360. Two additional register moves accounted for the full increase. The 24 peer release results, account sizes and rent matched their controls. This candidate stayed out of the runtime. [All 28 release rows](writable-guard/flows.json) · [Build hashes](writable-guard/builds.json) · [Both proposal traces](writable-guard/proposal-traces.json)

## Writable state referenced by initialization seeds

We considered moving error classification into a cold function and changing the guard emitted for accounts needed again as PDA initialization seeds. We tested the latter because the proposal trace showed two additional register moves and the macro already identifies the accounts named by each seed expression. The compiler selected the original check on those fields and the single-read guard on other held mutable fields. [Candidate patch](initialization-seed-guard/candidate.patch)

In the 28-row release comparison, proposal creation matched its 1,566 CU control. Eleven Hopper operations improved and six tied. Counter increment used 334 CU, guardian pause 65 and treasury deposit 1,226. The four executables measured 776, 3,984, 7,136 and 21,024 bytes, respectively. Account layouts and rent matched on every release row. All 14 compiled fixture tests passed. Increment cost 334 CU on all 11 tested instruction lengths, and the three invalid inputs preserved their errors. The additional compiler profiles and 87-program size comparison determine whether this change can ship. [Release results](initialization-seed-guard/flows.json) · [Compiled tests](initialization-seed-guard/suites.json) · [Padding](initialization-seed-guard/padding.json) · [Refusals](initialization-seed-guard/counter-refusals.json)

Applying the same compact-header and return-folding options to all 42 deployments put Hopper level with Quasar master on guardian pause at 64 CU. This candidate led or tied 14 of the 17 operations. The outstanding folded results were hello at 112 versus 111 CU, counter increment at 333 versus 329, and treasury deposit at 1,224 versus 1,216. Every peer deployment reproduced its pinned bytes and CU. [All 42 deployments in both modes](initialization-seed-guard/deployment.json)

All 14 additional compiler variants tied or improved on their control sizes and CU. A host test exercised 16 flag and borrow combinations with a second account view at the same address. Both guards produced the same result before, during and after shared and exclusive borrows. The runtime passed 565 tests with check logging enabled. [Additional profiles](initialization-seed-guard/compiler-variants.json) · [Host alias test](initialization-seed-guard/host-borrows.rs) · [Verification](initialization-seed-guard/verification.json)

## Single-instruction error conversion

The earlier global inlining trial grew three executables. Here only the sole active instruction uses an inlined cold error conversion for its selector and handler. Hello stayed at 112 CU and shrank from 776 to 736 bytes. The other three release executables matched their control hashes. All 17 instruction scores and all 24 peer rows matched. A later [example replay](../framework-baseline-2026-12-12/parity.json) found an increase from 73 to 76 CU despite unchanged program length. That disqualified this version. [Patch](single-instruction-errors/candidate.patch) · [Release measurements](single-instruction-errors/flows.json) · [Build hashes](single-instruction-errors/builds.json) · [Compiled tests](single-instruction-errors/suites.json)

## Adjacent signer and writable flags

The [wider size check](paired-permissions/program-sizes.json) on this isolated variant found 35 smaller programs and no growth in 87. The control for this experiment predates the gated writable check.

The loader stores signer and writable flags in adjacent bytes. We compared the existing masked word read, a single unaligned two-byte read, and changing which mutable-state guard the macro emits. We tested the two-byte read in the shared runtime when an instruction needs both permissions. The lowering still checks the signer first on failure and preserves the treatment of noncanonical flag bytes. [Candidate patch](paired-permissions/candidate.patch)

Across 28 release fixtures, ten Hopper operations improved and seven tied. Counter initialization fell from 1,463 to 1,461 CU. Vault close fell from 126 to 121 and treasury deposit from 1,227 to 1,225. The counter shrank from 4,000 to 3,976 bytes, the vault from 7,200 to 7,072 and the treasury from 21,160 to 21,016. The hello binary remained 776 bytes. The 24 peer results, account layouts and rent matched their controls. All 14 compiled regression tests passed. Counter increment used 335 CU at all 11 tested instruction lengths, and the three invalid inputs preserved their errors. [Release measurements](paired-permissions/flows.json) · [Builds](paired-permissions/builds.json) · [Compiled tests](paired-permissions/suites.json) · [Input lengths](paired-permissions/padding.json) · [Refusals](paired-permissions/counter-refusals.json)

Kani checked the result and error order over all 32 header bits. The 42-deployment replay in both packing modes recorded no CU regressions. The folded program led or tied on 13 of 17 operations, with treasury deposit at 1,223 CU against Quasar's 1,216. [Header proof](paired-permissions/header-proof.rs) · [Proof receipt](paired-permissions/verification.json) · [Deployment replay](paired-permissions/deployment.json)

## Hello with the same signer and selector checks


The published upstream Pinocchio hello ignores the account list and instruction data. Hopper requires exactly one signer and selector zero, accepts trailing bytes, and rejects a bad selector before checking account count. We preserved the upstream row and built two Pinocchio versions implementing Hopper's contract on the same toolchain and lockfile. Pinocchio's default entrypoint was faster. Bounding its materialized account views at two kept enough information to detect every overlong list and reduced its program size. [Upstream fixture](https://github.com/pina-rs/pina/blob/7e49c7dde4b2b0d937c02507296e8bee00a1e954/benchmarks/framework-comparison/programs/hello/pinocchio/src/lib.rs) · [Checked Pinocchio source](hello-contract/checked.rs)

| Implementation | CU | ELF bytes | New state bytes |
| --- | ---: | ---: | ---: |
| Hopper tiny, checked | 112 | 776 | 0 |
| Pinocchio upstream, log only | 111 | 2,520 | 0 |
| Pinocchio checked, default account bound | 127 | 3,024 | 0 |
| Pinocchio checked, two-account bound | 128 | 1,312 | 0 |

All three checked images passed the existing compiled signer and selector suite, including accepted trailing data up to 10,240 bytes. An independent build reproduced both Pinocchio ELF hashes. A second verifier compared 16 input combinations on each checked image. With two, three or eight accounts, selector zero returned custom error 45,057, while empty data and an unknown selector returned invalid instruction data. All three implementations logged the same message on success. [CU, compiler profile and hashes](hello-contract/results.json) · [Refusal results](hello-contract/refusals.json) · [Portable replay](hello-contract/replay.py)
