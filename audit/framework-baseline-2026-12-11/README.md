# Four Solana workloads, December 11, 2026

The subsequent cycle refreshed the peer heads, reproduced all 28 release-grid results and verified the full-range integer rent proof. The consolidated scorecard adds individual columns for Anchor master, Anchor next and Typhoon. [Latest cycle](../framework-cycle-2026-12-11/README.md) · [Consolidated scorecard](../framework-cycle-2026-12-11/scorecard.md)

Hopper leads 13 of 17 instructions across the measured releases and development branches, and 14 of 17 against the releases alone. It has the smallest default executable for each of the four workloads. Pinocchio leads macro hello by 1 CU. Quasar master leads the default counter update by 5 CU and guardian pause by 2 CU. Quasar's release branch leads deposit by 10 CU. After inlining the account-count refusal, Hopper's four programs each shrank by 40 bytes. Pina's reduced-check hello is 72 bytes smaller than Hopper's checked macro hello. Pina's optional SIMD-0312 counter is 104 bytes smaller than Hopper's default counter.

These are fresh local builds and successful instruction executions. The baseline uses Hopper at `c7652c806eeec86eba9024c9d904301e38a4b3a6`, platform-tools v1.57, sBPF v3, fat LTO, one codegen unit, opt-level 3 and release overflow checks disabled. Pina’s verifier uses its own lockfile (Mollusk 0.14.0). An observer records the size and rent-exempt minimum of each newly created program-owned account. The CU meter measures the program before the host reads its resulting accounts. [Build hashes and lockfiles](builds.json) · [Verifier arguments, counts, account bytes and rent](flows.json)

## Per-instruction compute

Quasar release and Quasar master run the same business operations using their respective APIs. Pina option means unchecked hello or SIMD-0312 account creation. The table uses each program’s own ABI. The hello programs differ in the validation they perform. The pause row uses the guardian as signer.

| Instruction | Hopper | Pinocchio | Pina | Pina option | Quasar release | Anchor 1 | Anchor 2 RC | Quasar master |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| hello / hello | 112 | 111 | 130 | 112 | 119 | 362 | 158 | 115 |
| counter / initialize | 1,463 | 1,489 | 1,484 | 1,494 | 3,447 | 12,609 | 3,556 | 3,515 |
| counter / increment | 335 | 1,719 | 342 | 342 | 338 | 2,814 | 640 | 330 |
| vault / initialize | 1,369 | 1,393 | 1,399 | 1,408 | 2,104 | 6,690 | 2,179 | 2,110 |
| vault / deposit | 1,245 | 2,837 | 1,474 | 1,467 | 1,443 | 4,569 | 2,342 | 1,450 |
| vault / withdraw | 91 | 1,656 | 298 | 298 | 285 | 2,989 | 588 | 272 |
| vault / close | 126 | 1,675 | 324 | 324 | 254 | 2,797 | 577 | 273 |
| treasury / init_treasury | 1,401 | 1,437 | 1,419 | 1,428 | 1,835 | 5,525 | 1,935 | 1,818 |
| treasury / set_guardian | 76 | 1,677 | 269 | 270 | 263 | 3,169 | 612 | 255 |
| treasury / set_paused | 66 | 87 | 82 | 83 | 65 | 1,567 | 147 | 64 |
| treasury / deposit | 1,227 | 1,259 | 1,273 | 1,267 | 1,217 | 3,177 | 1,912 | 1,238 |
| treasury / add_member | 1,470 | 3,090 | 1,665 | 1,674 | 2,826 | 11,556 | 3,201 | 2,849 |
| treasury / update_member | 132 | 3,349 | 526 | 527 | 537 | 5,095 | 1,188 | 505 |
| treasury / create_proposal | 1,566 | 3,150 | 1,760 | 1,772 | 2,579 | 10,597 | 3,004 | 2,647 |
| treasury / approve_proposal | 186 | 3,378 | 595 | 596 | 621 | 5,586 | 1,306 | 569 |
| treasury / execute_proposal | 224 | 3,440 | 653 | 654 | 683 | 7,414 | 1,374 | 687 |
| treasury / remove_member | 198 | 3,353 | 606 | 606 | 584 | 5,808 | 1,224 | 552 |

## Program size

The Hopper column includes the account-count change. We reran all 28 programs. Each peer retained its original executable hash. Every instruction returned the same CU and every account kept the same allocation and rent. [After-change verifier runs](verified-flows.json)

| ELF bytes | Hopper | Pinocchio | Pina | Pina option | Quasar release | Anchor 1 | Anchor 2 RC | Quasar master |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| hello | 776 | 2,520 | 912 | 704 | 1,248 | 63,536 | 2,416 | 1,864 |
| counter | 4,000 | 5,336 | 4,256 | 3,896 | 10,568 | 139,192 | 8,216 | 7,216 |
| vault | 7,200 | 8,096 | 7,736 | 7,816 | 14,240 | 155,984 | 36,744 | 10,768 |
| treasury | 21,160 | 21,632 | 22,424 | 21,792 | 33,536 | 229,448 | 65,704 | 32,400 |

## Account bytes and rent-exempt lamports

Each cell shows bytes / lamports. Hello creates no persistent account. The member figure is per member, and the proposal figure is per proposal. These are deposits required by the pinned VM’s Rent sysvar. Subsequent token or SOL transfers are separate.

| Persistent account | Hopper | Pinocchio | Pina | Pina option | Quasar release | Anchor 1 | Anchor 2 RC | Quasar master |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| counter | 25 / 1,064,880 | 10 / 960,480 | 10 / 960,480 | 10 / 960,480 | 10 / 960,480 | 17 / 1,009,200 | 24 / 1,057,920 | 10 / 960,480 |
| vault | 65 / 1,343,280 | 50 / 1,238,880 | 50 / 1,238,880 | 50 / 1,238,880 | 50 / 1,238,880 | 57 / 1,287,600 | 64 / 1,336,320 | 50 / 1,238,880 |
| treasury | 100 / 1,586,880 | 85 / 1,482,480 | 85 / 1,482,480 | 85 / 1,482,480 | 85 / 1,482,480 | 92 / 1,531,200 | 96 / 1,559,040 | 85 / 1,482,480 |
| member | 99 / 1,579,920 | 84 / 1,475,520 | 84 / 1,475,520 | 84 / 1,475,520 | 84 / 1,475,520 | 91 / 1,524,240 | 96 / 1,559,040 | 84 / 1,475,520 |
| proposal | 163 / 2,025,360 | 148 / 1,920,960 | 148 / 1,920,960 | 148 / 1,920,960 | 148 / 1,920,960 | 155 / 1,969,680 | 160 / 2,004,480 | 148 / 1,920,960 |

Hopper’s default counter, vault, treasury, member and proposal each cost 104,400 more lamports than the smallest peer layout. The default counter updates in 335 CU. The stored-seed form updates in 170 CU at 57 account bytes. The raw counter has a 10-byte layout. These are distinct program contracts.

On public devnet the same 25-byte counter required 393,975 lamports. The 57-byte stored-seed form was quoted at 476,375. The live difference was 82,400 lamports. [Devnet account rent by size](../sbpf-pack-2026-12-11/account-rent.json)

## Framework revisions

Pina’s default branch was nine commits past v0.26.0. All eight release-tag executables matched their default-branch counterparts byte for byte. Quasar’s fixtures pin its active 0.2.0 release branch at `5d6adbbe`. The shared driver also builds Pinocchio 0.12.0, Anchor 1.2.2 and Anchor 2.0.0-rc.4. [Pina release builds](pina-release.json) · [Pinned upstream fixture sources](https://github.com/pina-rs/pina/tree/7e49c7dde4b2b0d937c02507296e8bee00a1e954/benchmarks/framework-comparison) · [Upstream releases, default heads and recent issues](upstream.json)

Pinocchio main reproduced all four release hashes. Anchor 1.x master used 2,278 CU on counter increment and 2,604 on treasury deposit. Its improvements preserve the rankings above. [Default branch scorecard and exact lockfiles](default-branches/README.md)

The separate Anchor v2 development branch also completed all four flows.
Its counter and hello compiled with the same program source. Its vault and
treasury use the current `CpiContext::new` spelling in place of the RC's
`CpiContext::<_, 2>::new`. Both call the same System transfer with the same
accounts and amount. [Branch runs, lock hashes, CU and layouts](branches.json)

| Workload | Anchor v2 development ELF | CU in the instruction order above |
| --- | ---: | --- |
| Hello | 2,936 B | 158 |
| Counter | 8,720 B | 3,554 / 640 |
| Vault | 50,080 B | 2,177 / 3,085 / 588 / 577 |
| Treasury | 79,016 B | 1,933 / 612 / 147 / 2,655 / 3,201 / 1,188 / 3,002 / 1,306 / 1,374 / 1,224 |

Quasar master completed all four workloads after updating the release fixtures to its current account, PDA and instruction APIs. On guardian pause, master used 64 CU and the release branch used 65. On admin pause, both used 62 CU and Hopper used 63. Master's 330-CU counter increment changes the ranking for that instruction. [Quasar master patches, lockfiles and receipt](quasar-default-branch/README.md) · [Diagnostics on the original release source](quasar-release-source-on-master.json)

Typhoon's own hello checked its declared address and logged
`Hello World` for 131 CU in 2,864 bytes. Typhoon uses its own program ID and
message for this extra observation. [Branch results](branches.json) · [Developer experience and fixture coverage](developer-experience.md)

On Hopper the 57-byte stored-seed account required 1,287,600 rent-exempt
lamports. That is 222,720 more than the 25-byte account. Initializing the
canonical variant cost 3,055 CU at bump 250. Initializing the any-bump variant
cost 1,472 CU. Both updated in 170 CU. Quoting rent also changes the
instruction contract and took 1,351 CU to initialize.

## Public devnet

A clean rebuild of commit `ce2625549176dd037077ba6095b346e19f2d5a21` reproduced the four optimized ELF hashes. Fresh deployments of macro hello and the default counter matched their local binaries before and after six finalized transactions. Hello used 112 CU. Counter creation used 1,463 CU and both increments used 335 CU. A different signer received `InvalidSeeds`. Repeating initialization returned `AccountAlreadyInitialized`. Both refusals preserved the counter. The earlier treasury receipt covers its 21,200-byte build. [Signatures and state checks](devnet.json) · [Clean hello and counter comparison](../../bench/framework-comparison/results/results.json) · [Earlier treasury run](../treasury-cu-2026-12-09/devnet-2026-12-11.json)

The remaining five hello and counter variants finalized 26 transactions with 42 checks. Together with the initial two, all seven builds completed on devnet. Creating the canonical stored-seed counter took 1,487 CU at bump 255 on devnet and 3,055 at bump 250 in the pinned benchmark. Its updates took 170 CU on both. The packed vault also matched all four instruction CU readings, preserved its full state on a funded-close refusal, and closed once empty. [Five-variant receipt](devnet-remaining.json) · [Vault transactions](../sbpf-pack-2026-12-11/vault-devnet.json)

The packed 20,872-byte treasury has also completed all ten instructions on devnet. The two signer paths on pause used 66 and 63 CU. Deposit used 1,227 CU, and the recipient received 250,000 lamports at execution. [Current treasury transactions and state snapshots](../sbpf-pack-2026-12-11/treasury-devnet.json)

## Dispatch experiments

We tried returning the unknown-selector error directly, inlining all entry errors, and inlining only the account-count error. Returning the selector error directly shrank hello to 768 bytes but raised it to 113 CU and raised guardian pause to 108 CU. Inlining all errors grew treasury to 22,312 bytes. Specializing the handler error for single-handler programs gave 776 bytes at 112 CU. Combining it with the direct selector again cost one CU.

We kept the account-count change. Fourteen of the 87 sBPF v3 programs each lost 40 bytes. The other 73 retained their SHA-256 hashes. The runtime still returns the existing too-few and too-many account errors and retains its diagnostic logging. The compiled refusal suite passed all 14 tests. [Dispatch trials](dispatch-trials.json) · [Single-handler trials](single-handler-trials.json) · [All 87 program hashes](program-matrix.json)

The 776-byte macro hello spends seven instructions checking its input before preparing its log arguments. Two overlapping loads and one comparison check for nonempty data with selector zero. One load and one branch check the account count, then one load and one branch check the signer. The pinned Pinocchio hello builds its account list and logs without checking the selector or signer. These are the binaries that used 112 and 111 CU respectively. To inspect them, run platform-tools v1.57's `llvm-objdump -d --no-show-raw-insn` on each hello ELF from the clean grid. [ELF hashes and instruction receipts](verified-flows.json)

Checking the first 64-bit word and combining differences across the final three words reduced treasury approval by 1 CU, but raised the default counter update from 335 to 342 CU and added 328 bytes to its executable. Comparing two unaligned 128-bit halves raised the counter to 343 CU and the treasury to 21,904 bytes. We discarded both. [Address-equality trials](address-trials.json)

Joining the stored bump, program ID and marker in one hash input raised the default counter update from 335 to 339 CU and added 16 executable bytes. Joining a short prefix with its 32-byte account key instead took 337 CU and added 64 bytes. Both full 28-program replays retained the original account allocations and peer results. We discarded both changes. [PDA input trials](pda-input-trials.json)

## Safety and adoption

The workspace passed 3,538 tests, with 139 ignored. The separate compiled refusal suites passed 14 tests. The Tree Borrows Miri suite passed 70 and all five CI fuzz targets completed. Kani verified the eight runtime and 74 SPL harnesses. **Nineteen of 27 native harnesses have passed.** Six differential checks and the integer rent check reached their time limits. The marker oracle stopped after 1,989,511 symbolic steps without a verdict. [Commands, scopes and outcomes](verification.json)

Originally eight two-account proofs exhausted memory. All eight passed after the test encoder used the fixed offset of the second account in each alignment class. We checked every byte and the end offset against the original encoder for all 2,286 permitted lengths and marker combinations. Both exact-size proofs also passed. The proofs exercise the same parser, retain the full input ranges and keep Kani's loop unwinding assertions. The six expected-panic harnesses check that the refusal is reachable and that no path violates the memory checks. The two skip-only harnesses check the count and instruction-data position on every path. [Proof fixtures and byte comparison](../../crates/hopper-native/src/raw_input/proof_fixture.rs)

An independent Pinocchio program and two live subscriptions survived the Drift upgrade. The three-framework developer trial still needs participants and has no measured completion rate or time to first deployment. [Upgrade receipt](../drift-cpi-upgrade-2026-12-11/README.md) · [Trial protocol](../../bench/anchor-idl/developer-trial.md)

## What still blocks 0.6.0

| Gate | Evidence today | Next check |
| --- | --- | --- |
| Compute | Hopper leads 13 of 17 across releases and development branches. | Close macro hello, counter increment, guardian pause and deposit with the full grid as the regression test. |
| Size and rent | Hopper has the smallest four default builds. Two optional Pina builds are smaller. Five default account layouts require 15 more bytes than their smallest peers. | Compare any new representation on actual account bytes, rent, CU and refusal behavior. Keep existing accounts readable. |
| Safety | Workspace tests, compiled refusal tests, the scoped Miri suite and the five fuzz targets passed. Nineteen of 27 native Kani proofs completed. | Complete the six differential checks, the marker oracle and the rent proof over their full input ranges. [Proof outcomes](verification.json) |
| Upgrade compatibility | A separate Pinocchio CPI caller and live account and log subscribers survived an in-place Drift upgrade. | Keep that fixture running. Historical state with an application-specific event remains a further migration case. [Upgrade receipt](../drift-cpi-upgrade-2026-12-11/README.md) |
| Developer experience | The independent trial has no participant observations yet. | Collect completion and time to first deploy for the same task in Anchor, Pinocchio and Hopper, then fix the three most frequent friction points. [Trial protocol](../../bench/anchor-idl/developer-trial.md) |
| Distribution | The 0.6.0 changes are on main. | Finish the gates and obtain release approval before publishing. |

## Reproduce

The clean combined command reproduced all 28 release fixtures by ELF hash, instruction results and account costs. The additional hello and counter configurations matched their committed rows. [Clean-run record](integration.json)

From Hopper’s checkout, set PINA to an independent checkout of Pina at `7e49c7dde4b2b0d937c02507296e8bee00a1e954` and OUT to a fresh output directory. Set CARGO_TARGET_DIR to an absolute cache path. On Windows use the verifier’s .exe filename.

```sh
python scripts/bench-framework-comparison.py --require-clean --peer-checkout "$PINA" --out "$OUT"
```
