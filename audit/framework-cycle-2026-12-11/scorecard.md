# December 11 framework scorecard

Each instruction cell gives compute units for one successful execution. Each size cell gives compiler-produced ELF bytes, and each account cell gives bytes / rent-exempt lamports. Pinocchio main reproduced its four release ELFs. Pina option uses the reduced-check hello or the SIMD-0312 configuration. Typhoon's independent hello checks its own program ID and logs a different message. n/a means there was no measured equivalent.

[Pinned releases and branches](refs.json) · [Release receipts](../framework-baseline-2026-12-11/verified-flows.json) · [Development branch receipts](branch-flows.json) · [Pinocchio main](pin-flows.json)

## Compute

The original Pinocchio hello below logs without checking a signer or selector. With Hopper's instruction contract, the two measured Pinocchio implementations used 127 and 128 CU, versus 112 for Hopper. [Checked hello sizes and refusal cases](../framework-cycle-2026-12-12/README.md#hello-with-the-same-signer-and-selector-checks)

| Operation | Hopper | Pinocchio | Pina | Pina option | Quasar release | Anchor 1.2.2 | Anchor 2 RC | Quasar master | Anchor 1 master | Anchor next | Typhoon |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| hello / hello | 112 | 111 | 130 | 112 | 119 | 362 | 158 | 115 | 362 | 158 | 131 |
| counter / initialize | 1,463 | 1,489 | 1,484 | 1,494 | 3,447 | 12,609 | 3,556 | 3,515 | 12,609 | 3,554 | n/a |
| counter / increment | 335 | 1,719 | 342 | 342 | 338 | 2,814 | 640 | 330 | 2,278 | 640 | n/a |
| vault / initialize | 1,369 | 1,393 | 1,399 | 1,408 | 2,104 | 6,690 | 2,179 | 2,110 | 6,690 | 2,177 | n/a |
| vault / deposit | 1,245 | 2,837 | 1,474 | 1,467 | 1,443 | 4,569 | 2,342 | 1,450 | 4,000 | 3,085 | n/a |
| vault / withdraw | 91 | 1,656 | 298 | 298 | 285 | 2,989 | 588 | 272 | 2,420 | 588 | n/a |
| vault / close | 126 | 1,675 | 324 | 324 | 254 | 2,797 | 577 | 273 | 2,229 | 577 | n/a |
| treasury / init_treasury | 1,401 | 1,437 | 1,419 | 1,428 | 1,835 | 5,525 | 1,935 | 1,818 | 5,525 | 1,933 | n/a |
| treasury / set_guardian | 76 | 1,677 | 269 | 270 | 263 | 3,169 | 612 | 255 | 2,601 | 612 | n/a |
| treasury / set_paused | 66 | 87 | 82 | 83 | 65 | 1,567 | 147 | 64 | 994 | 147 | n/a |
| treasury / deposit | 1,227 | 1,259 | 1,273 | 1,267 | 1,217 | 3,177 | 1,912 | 1,238 | 2,604 | 2,655 | n/a |
| treasury / add_member | 1,470 | 3,090 | 1,665 | 1,674 | 2,826 | 11,556 | 3,201 | 2,849 | 10,960 | 3,201 | n/a |
| treasury / update_member | 132 | 3,349 | 526 | 527 | 537 | 5,095 | 1,188 | 505 | 4,533 | 1,188 | n/a |
| treasury / create_proposal | 1,566 | 3,150 | 1,760 | 1,772 | 2,579 | 10,597 | 3,004 | 2,647 | 10,001 | 3,002 | n/a |
| treasury / approve_proposal | 186 | 3,378 | 595 | 596 | 621 | 5,586 | 1,306 | 569 | 5,018 | 1,306 | n/a |
| treasury / execute_proposal | 224 | 3,440 | 653 | 654 | 683 | 7,414 | 1,374 | 687 | 5,952 | 1,374 | n/a |
| treasury / remove_member | 198 | 3,353 | 606 | 606 | 584 | 5,808 | 1,224 | 552 | 4,790 | 1,224 | n/a |

## Executables

| Workload | Hopper | Pinocchio | Pina | Pina option | Quasar release | Anchor 1.2.2 | Anchor 2 RC | Quasar master | Anchor 1 master | Anchor next | Typhoon |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| hello | 776 | 2,520 | 912 | 704 | 1,248 | 63,536 | 2,416 | 1,864 | 63,728 | 2,936 | 2,864 |
| counter | 4,000 | 5,336 | 4,256 | 3,896 | 10,568 | 139,192 | 8,216 | 7,216 | 131,248 | 8,720 | n/a |
| vault | 7,200 | 8,096 | 7,736 | 7,816 | 14,240 | 155,984 | 36,744 | 10,768 | 147,392 | 50,080 | n/a |
| treasury | 21,160 | 21,632 | 22,424 | 21,792 | 33,536 | 229,448 | 65,704 | 32,400 | 219,616 | 79,016 | n/a |

### Typhoon's upstream example

Typhoon's own hello example ran on both the release and the default branch under the same sBPF v3 profile. It verifies its declared program address and logs `Hello World`. The Typhoon column above shows the default branch.

| Typhoon hello | CU | ELF bytes |
| --- | ---: | ---: |
| v0.3.0 | 138 | 3,064 |
| main | 131 | 2,864 |

The tagged example used its original source and dependencies resolved for that release. [Release receipt](typhoon-v0.3.0.json) · [Release lockfile](typhoon-v0.3.0.lock) · [Default branch receipt](branch-flows.json)

## Accounts

| Account | Hopper | Pinocchio | Pina | Pina option | Quasar release | Anchor 1.2.2 | Anchor 2 RC | Quasar master | Anchor 1 master | Anchor next | Typhoon |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| counter | 25 / 1,064,880 | 10 / 960,480 | 10 / 960,480 | 10 / 960,480 | 10 / 960,480 | 17 / 1,009,200 | 24 / 1,057,920 | 10 / 960,480 | 17 / 1,009,200 | 24 / 1,057,920 | n/a |
| vault | 65 / 1,343,280 | 50 / 1,238,880 | 50 / 1,238,880 | 50 / 1,238,880 | 50 / 1,238,880 | 57 / 1,287,600 | 64 / 1,336,320 | 50 / 1,238,880 | 57 / 1,287,600 | 64 / 1,336,320 | n/a |
| treasury | 100 / 1,586,880 | 85 / 1,482,480 | 85 / 1,482,480 | 85 / 1,482,480 | 85 / 1,482,480 | 92 / 1,531,200 | 96 / 1,559,040 | 85 / 1,482,480 | 92 / 1,531,200 | 96 / 1,559,040 | n/a |
| member | 99 / 1,579,920 | 84 / 1,475,520 | 84 / 1,475,520 | 84 / 1,475,520 | 84 / 1,475,520 | 91 / 1,524,240 | 96 / 1,559,040 | 84 / 1,475,520 | 91 / 1,524,240 | 96 / 1,559,040 | n/a |
| proposal | 163 / 2,025,360 | 148 / 1,920,960 | 148 / 1,920,960 | 148 / 1,920,960 | 148 / 1,920,960 | 155 / 1,969,680 | 160 / 2,004,480 | 148 / 1,920,960 | 155 / 1,969,680 | 160 / 2,004,480 | n/a |

Hello allocates no persistent account. The optional Hopper stored-seed counter uses 170 CU per update and requires 57 bytes / 1,287,600 lamports. Its 25-byte default uses 335 CU and requires 1,064,880 lamports. The 105-CU raw hello and the separate router benchmark have different entry contracts. [Optional variants](control-results.json) · [Router](../../bench/route-legs/README.md)

The source survey found no equivalent runnable workload in Star Frame, Steel or Zeropod. Each has a release and default-branch pin in the reference inventory. Their SDK scope, CLI, client tooling, error reporting and documentation are described with upstream links. [Fixture scope and developer experience](../framework-baseline-2026-12-11/developer-experience.md)
