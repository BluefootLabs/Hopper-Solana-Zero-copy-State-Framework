# What a smaller sBPF v3 deployment actually saves

The standard compiler leaves an ELF section directory after a program's executable segments. SIMD-0189 lets a v3 loader read its program headers alone. Hopper’s offline `pack` command writes a separate deployment file with the segment bytes at their original offsets. Keep the compiler output to disassemble and profile the program. LLVM’s `--strip-sections` produces the same deployment files. [Solana specification](https://github.com/solana-foundation/solana-improvement-documents/blob/main/proposals/0189-sbpf-stricter-elf-headers.md)

| Hopper fixture | Compiler output | Deployment copy | CU on a representative instruction |
| --- | ---: | ---: | ---: |
| Macro hello | 776 B | 488 B | Hello 112 |
| Default counter | 4,000 B | 3,712 B | Increment 335 |
| Vault | 7,200 B | 6,912 B | Withdraw 91 |
| Treasury | 21,160 B | 20,872 B | Deposit 1,227 |

We tried ordinary LLVM symbol stripping and section stripping on all 28 release fixtures. Symbol stripping saved zero bytes. Section stripping saved 288 bytes on every program, including Pinocchio, Quasar, Pina and Anchor. The verifier returned the same instruction results, CU, account lengths and rent for all 28. Packaging therefore preserves their relative size ranking. The comparison uses platform-tools v1.57, sBPF v3, fat LTO and the binaries from the December 11 baseline. [Results by fixture and peer](flows.json) · [Source pins and toolchain](../framework-baseline-2026-12-11/README.md) · [All 87 Hopper program hashes](programs.json)

All 87 workspace programs produced the same packed bytes as LLVM. Twenty-nine carried Hopper release records and retained those records byte for byte. Packing an already compact image was idempotent. The command also preserved existing output files on a repeated invocation.

All 29 bound programs also passed the release verifier against their generated source manifests before and after packing. The 16 additional Pinocchio, Quasar and Anchor development builds matched LLVM and retained their CU and account observations. [Paired release checks](release-checks.json) · [Development branch sizes and hashes](branch-packing.json)

The workspace test command passed 3,537 tests with 139 ignored. Workspace Clippy passed with warnings denied.

## Program rent on public devnet

We compared fresh deployments of the original and packed programs with the loader's maximum length set to the file length. The four finalized ProgramData accounts contained the measured ELF hashes at slot 532057743. Each packed program required **741,600 fewer lamports**. An upgrade that retains its allocation keeps its existing rent requirement.

| Devnet deployment | Original ProgramData bytes / lamports | Packed ProgramData bytes / lamports |
| --- | ---: | ---: |
| Hello | 821 / 2,443,675 | 533 / 1,702,075 |
| Counter | 4,045 / 10,745,475 | 3,757 / 10,003,875 |

Six transactions finalized against the packed binaries. Both counter increments used 335 CU. A different signer received `InvalidSeeds` and repeated initialization returned `AccountAlreadyInitialized`. The account bytes matched after both refusals and the program dumps matched before and after the run. [Signed transactions and state checks](devnet.json) · [ProgramData addresses, balances and hashes](programdata.json)

The 6,912-byte packed vault finalized all four operations at the CU shown in the baseline. Attempting to close it with a balance returned the original error and preserved all 65 account bytes and its lamports. A successful withdrawal then allowed it to close. [Vault receipts](vault-devnet.json)

The packed treasury finalized all ten instructions on public devnet. The 20,872-byte executable matched the local hash before and after execution. Its 20,917-byte ProgramData account held 54,190,875 lamports. Guardian pause took 66 CU, admin unpause 63 and deposit 1,227. A second signer approved the proposal and execution credited the recipient 250,000 lamports. We checked every byte and balance of the treasury, two members and proposal after each transaction, including a refused paused deposit and duplicate approval. [Sixteen transactions and account snapshots](treasury-devnet.json)

Application accounts have their own rent. Devnet quoted 393,975 lamports for the default 25-byte counter and 476,375 for the 57-byte stored-seed counter. The extra 32 bytes cost **82,400 lamports** at that snapshot. Each 15-byte difference between Hopper's five default layouts and the smallest peer layouts cost **38,625 lamports**. The pinned benchmark VM has a different Rent sysvar and quotes 222,720 and 104,400 for the same differences. [All devnet size quotes and slot range](account-rent.json) · [Pinned VM measurements](../framework-baseline-2026-12-11/README.md#account-bytes-and-rent-exempt-lamports)

## Reproduce

Build the pinned peer grid with the [benchmark command](../framework-baseline-2026-12-11/README.md#reproduce), then run the replay with a fresh output directory. Use the observer from that build.

```sh
cargo build --locked -p hopper-cli
python audit/sbpf-pack-2026-12-11/replay.py target/debug/hopper "$LLVM_OBJCOPY" "$OBSERVER" "$OUT/grid" "$PACKED_OUT"
```

To verify the treasury receipt against public devnet, run the following from the repository root. It reads the deployment and finalized transactions, checks their signers, instruction selectors, errors, CU and balances, and compares the deployed executable and final account bytes. The intermediate account bytes in the receipt were captured during the run. No wallet is required.

```sh
python audit/sbpf-pack-2026-12-11/verify-treasury.py
```
