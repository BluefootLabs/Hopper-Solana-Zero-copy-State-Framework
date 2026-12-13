# Paired permissions with the writable state guard

[Final compiler scorecard](../scorecard.md) · [Final folded scorecard](../folded.md) · [First cycle](../README.md#first-cycle) · [Deltas against the first cycle](deltas.json)

Counter and vault creation became priorities when the [Pinocchio r2 comparison](../r2.json) exposed two more gaps. We considered retaining the shared masked header read, changing create-account CPI construction and combining the earlier two-byte read with the first cycle's generated state guard. We tried the third approach because it had already helped both initialization paths in [isolation](../../framework-cycle-2026-12-12/README.md#adjacent-signer-and-writable-flags) and keeps the CPI data and accounts unchanged.

When a field must sign and be writable, the runtime reads the adjacent permission bytes as an unaligned little-endian pair. A missing signature still takes precedence over an immutable account. Other flag combinations use the original checks. The state guard independently checks for an active borrow. The owner, header, fingerprint and write policy paths remain in place.

## Results

CU is for the full successful instruction. Comparison binaries are compiler output.

| Measure | Control | First | Final |
| --- | ---: | ---: | ---: |
| Hello bytes | 776 | 736 | 736 |
| Counter bytes | 4,000 | 3,984 | 3,960 |
| Vault bytes | 7,200 | 7,136 | 7,008 |
| Treasury bytes | 21,160 | 21,024 | 20,880 |
| Counter initialize CU | 1,463 | 1,463 | 1,461 |
| Counter increment CU | 335 | 334 | 334 |
| Vault initialize CU | 1,369 | 1,369 | 1,367 |
| Vault close CU | 126 | 125 | 120 |
| Guardian pause CU | 66 | 65 | 65 |
| Treasury deposit CU | 1,227 | 1,226 | 1,224 |

Against the first cycle, ten operations improved and seven tied. All 24 release peer rows reproduced their hashes, sizes, CU, account layouts and rent. The 14 additional compiler variants showed no CU or size regressions. The eight Hopper counter variants each saved 24 bytes and 2 CU on creation. [Builds and lock hashes](builds.json) · [Full instruction and account data](flows.json) · [Additional compiler variants](results.json)

Against the original control, 16 of 17 instructions improved. Only checked hello tied. The four comparison programs saved 552 bytes in total. In the 87-program inventory, 35 programs shrank by 2,912 bytes in this cycle. Across both cycles 39 programs shrank by a combined 3,576 bytes and the other 48 retained their original hashes. The two inventories overlap, so we count a changed program once. A temporary build cache took over after matching the first 19 outputs.

The standard counter stores 25 bytes at a local minimum balance of 1,064,880 lamports. Storing seeds uses 57 bytes and 1,287,600 lamports. Update costs were 334 and 169 CU respectively, or 333 and 168 after return folding. Canonical stored-seed creation used 3,053 CU before folding. The supplied-bump and quoted-rent variants have separate contracts. [Both packing modes for each variant](variants.json)

All 47 images went through compact packing with and without return folding, 190 verified instructions per mode. The folded compiler copies occupy 392, 3,616, 6,664 and 20,536 bytes. The standard checked hello beats checked Pinocchio r2, while the faster log-only contract remains in the headline count. [Both modes, hashes and costs](deployments.json)

## Reproduction and checks

Use the [pinned toolchain and commands](../README.md#reproduction) against the [combined diff](lowering.patch) and [source hashes](source.json). The incremental change is [the same permission patch](../../framework-cycle-2026-12-12/paired-permissions/candidate.patch) applied on top of the first cycle. The full comparison ran in an isolated workspace copy. The macro unit test's assertion was line-wrapped in the working tree. The generated runtime code and tested dependencies match. The source tree was dirty during measurement.

- [Workspace and trybuild](workspace.json) passed 3,545 tests across 305 suites with 139 ignored. The separate [compiled tests](suites.json) passed all 14 checks. [Eleven counter lengths](padding.json) all used 334 CU. The [malformed instructions](counter-refusals.json) preserved their errors.
- [Proofs and stress checks](safety.json) include two symbolic header comparisons, eight runtime and 74 SPL harnesses, 70 Miri cases, the alias regression and five bounded fuzz targets. The parser was unchanged. See the [scanner](../scanner.json) and [cumulative native coverage](../../framework-cycle-2026-12-12/verification.json).
- The [Marinade replay](marinade.json) used the same original program, caller, state snapshot and subscriber setup as the [earlier replays](../README.md#application-upgrade). All ten transaction outcomes, CU and event bytes agreed. The immutable caller and replacement program matched their earlier executable hashes.
- The [program inventory](program-sizes.json) uses the first cycle as its control. Run the [receipt checker](../check-comparison.py) on both cycles. The [inventory builder](../program-sizes.py) checks the final cycle by default. Use `--cycle first` against the earlier source.
