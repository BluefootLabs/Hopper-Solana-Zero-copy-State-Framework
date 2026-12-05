# Runtime lab

The parts of Hopper that only mean something on the VM, one instruction
each: the heap allocator against the heap the runtime really maps, the
panic handler in both builds, and the SlotHashes lookup against a sysvar
with skipped slots. Every instruction answers through return data, so a
test checks the values that came back.

| Tag | Instruction | What it shows |
|---|---|---|
| 0 | `allocate(bytes)` | One block of `bytes`, filled, with a marker on every page read back. Past 32 KiB it needs the transaction to request a heap frame. Returns the heap used and the pages touched. |
| 1 | `grow(kib)` | A vector grown one KiB at a time. It is the most recent allocation, so every growth happens in place and the heap used equals its capacity. |
| 2 | `checkpoint_loop(bytes, rounds)` | Allocate and drop `bytes`, `rounds` times, releasing the heap to a checkpoint each round. Returns the heap used after the loop and the peak. |
| 3 | `panic_now(code)` | Panics with a message carrying `code`. |
| 4 | `slot_hash_back(back)` | The hash of the slot `back` slots behind the newest SlotHashes entry, the reason when there is none, and the number of sysvar reads. |
| 5 | `slot_hash_at(slot)` | The same for an absolute slot. |

The program declares a 256 KiB heap with
`hopper::default_allocator!(heap = 256 * 1024)`. A transaction that
allocates more than 32 KiB carries `ComputeBudgetInstruction::RequestHeapFrame`;
`hopper tx send --heap-frame 262144` adds it.

## Run it

From this directory:

```text
cargo build-sbf --arch v3
cargo build-sbf --arch v3 --features report-panics --sbf-out-dir ../../target/deploy-report-panics
cargo test --test lab -- --nocapture
```

A test whose artifact is missing prints `SKIPPED` and passes.

## What the tests measure

The two sBPF v3 builds above, measured 2026-12-05.

| Case | Result |
|---|---|
| 32 KiB heap, no frame requested | 12 KiB less the cursor word usable; one byte more fails when the write leaves the mapped heap |
| 256 KiB frame requested | a 241,656-byte block (all of it above the scratch region), 2,192 CU for the instruction |
| Vector grown to 200 KiB a KiB at a time | 200 KiB of heap used, equal to its capacity; 15,467 CU |
| 100 rounds of 8 KiB through a 12 KiB heap | nothing held at the end, peak one round; 9,199 CU |
| Slot hash 3 slots back | 1 sysvar read, 522 CU for the instruction |
| Slot hash 20 to 250 slots back | 2 reads, 824 to 867 CU |
| Every slot of a 512-entry sysvar with skips | never more than 3 reads |
| Panic, default build | aborts, logs nothing from the program, 72 CU |
| Panic, `report-panics` build | `Program log: runtime lab panic, code 7` and `Panicked in <file> at <line>:<column>`, 554 CU |

The `report-panics` feature turns on Hopper's `panic-location` and
`panic-message` features; the default build is the silent handler that
production programs ship.

## On devnet

`scripts/test-runtime-lab-devnet.py` drives both builds on devnet and
checks each answer: the heap figures against the return data, every
returned slot hash against the live SlotHashes sysvar, and the panic logs.
Round eleven (2026-09-29, commit `25ed970`, programs `FzojENn2...` and
`9nDHLtQr...`, evidence in `audit/devnet-evidence-2026-09-29/runtime-lab-round11`):

| Case | Result |
|---|---|
| 12,280 bytes in the default heap | ok, 381 CU |
| 200 KiB with `--heap-frame 262144` | ok, 2,109 CU |
| 200 KiB without the frame | refused, the memset leaves the mapped heap, 960 CU |
| The whole frame, 241,656 bytes | ok, 2,400 CU; one byte more refused with `Custom(6800)` |
| A vector grown to 200 KiB | heap used equals its capacity, 21,430 CU |
| 100 rounds of 8 KiB with a checkpoint | nothing held at the end, 14,419 CU |
| Slot hash 1, 100, 300 slots back | equal to the sysvar's entries, 529, 988, 988 CU |
| A slot older than the sysvar, a future slot | `TooOld`, `Ahead` |
| Panic, silent build | nothing logged by the program, 90 CU |
| Panic, reporting build | `SBF program Panicked in examples\hopper-runtime-lab\src\lib.rs at 168:9`, 559 CU |

One byte past the default heap is a direct store into an unmapped region:
the program's log line says 195 CU, and the transaction meta charges the
whole 200,000.
