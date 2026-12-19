# Managed compiler output on Agave 4.5.0

Hopper leads or ties on **16/17** instructions, **3/4** ELF sizes and **5/5** account sizes.

[Verification and build pins](README.md) · [Managed measurements](report.json) · [Ordinary compiler output](../header-review-2026-12-16/scorecard.md)

Each instruction column gives CU. Account columns show bytes / rent-exempt lamports on the measured path. The short proposal stores both values in six bytes. The wider form uses ten more bytes.

The first seven rows per program use the December 17 rerun of the pinned grid with the managed Hopper builds for counter, vault and treasury. Hello is unchanged. The remaining rows use the earlier peer measurements. The permissions and paired rows are local r2 controls. Only available workloads are shown.

Hopper hello checks the selector, account count and signer. The plain Pinocchio and r2 hello programs only log. The checked r2 control uses the same validations as Hopper.

## Hello

| Framework | ELF bytes | hello |
|---|---:|---:|
| Hopper | 736 | 112 |
| Pinocchio | 2,520 | 111 |
| Pina | 912 | 130 |
| Pina option | 704 | 112 |
| Quasar 0.2 release | 1,248 | 119 |
| Anchor 1.2.2 | 63,536 | 362 |
| Anchor 2 RC4 | 2,416 | 158 |
| Pinocchio r2 with checks | 1,008 | 120 |
| Pinocchio r2 | 592 | 105 |
| Typhoon 0.3.0 | 3,064 | 138 |
| Typhoon main | 2,864 | 131 |
| Anchor next | 2,936 | 158 |
| Quasar master | 1,864 | 115 |
| Anchor master | 63,728 | 362 |


## Counter

| Framework | ELF bytes | initialize | increment |
|---|---:|---:|---:|
| Hopper | 3,128 | 1,444 | 320 |
| Pinocchio | 5,336 | 1,489 | 1,719 |
| Pina | 4,256 | 1,484 | 342 |
| Pina option | 3,896 | 1,494 | 342 |
| Quasar 0.2 release | 10,568 | 3,447 | 338 |
| Anchor 1.2.2 | 139,192 | 12,609 | 2,814 |
| Anchor 2 RC4 | 8,216 | 3,556 | 640 |
| Pinocchio r2 | 3,200 | 1,459 | 1,703 |
| Anchor next | 8,720 | 3,554 | 640 |
| Quasar master | 7,216 | 3,515 | 330 |
| Anchor master | 131,248 | 12,609 | 2,278 |


| Framework | Counter |
|---|---:|
| Hopper | 9 / 352,775 |
| Pinocchio | 10 / 355,350 |
| Pina | 10 / 355,350 |
| Pina option | 10 / 355,350 |
| Quasar 0.2 release | 10 / 355,350 |
| Anchor 1.2.2 | 17 / 373,375 |
| Anchor 2 RC4 | 24 / 391,400 |
| Pinocchio r2 | 10 / 355,350 |
| Anchor next | 24 / 391,400 |
| Quasar master | 10 / 355,350 |
| Anchor master | 17 / 373,375 |


## Vault

| Framework | ELF bytes | initialize | deposit | withdraw | close |
|---|---:|---:|---:|---:|---:|
| Hopper | 5,936 | 1,352 | 1,230 | 81 | 104 |
| Pinocchio | 8,096 | 1,393 | 2,837 | 1,656 | 1,675 |
| Pina | 7,424 | 1,399 | 1,474 | 284 | 300 |
| Pina option | 7,504 | 1,408 | 1,467 | 284 | 300 |
| Quasar 0.2 release | 14,240 | 2,104 | 1,443 | 285 | 254 |
| Anchor 1.2.2 | 155,984 | 6,690 | 4,569 | 2,989 | 2,797 |
| Anchor 2 RC4 | 36,744 | 2,179 | 2,342 | 588 | 577 |
| Pinocchio r2 | 5,992 | 1,364 | 2,808 | 1,641 | 1,660 |
| Anchor next | 50,080 | 2,177 | 3,085 | 588 | 577 |
| Quasar master | 10,768 | 2,110 | 1,450 | 272 | 273 |
| Anchor master | 147,392 | 6,690 | 4,000 | 2,420 | 2,229 |


| Framework | Vault |
|---|---:|
| Hopper | 49 / 455,775 |
| Pinocchio | 50 / 458,350 |
| Pina | 50 / 458,350 |
| Pina option | 50 / 458,350 |
| Quasar 0.2 release | 50 / 458,350 |
| Anchor 1.2.2 | 57 / 476,375 |
| Anchor 2 RC4 | 64 / 494,400 |
| Pinocchio r2 | 50 / 458,350 |
| Anchor next | 64 / 494,400 |
| Quasar master | 50 / 458,350 |
| Anchor master | 57 / 476,375 |


## Treasury

| Framework | ELF bytes | init treasury | set guardian | set paused | deposit | add member |
|---|---:|---:|---:|---:|---:|---:|
| Hopper | 17,440 | 1,385 | 69 | 58 | 1,214 | 1,446 |
| Pinocchio | 21,632 | 1,437 | 1,677 | 87 | 1,259 | 3,090 |
| Pina | 22,424 | 1,419 | 269 | 82 | 1,273 | 1,665 |
| Pina option | 21,824 | 1,428 | 270 | 83 | 1,267 | 1,674 |
| Quasar 0.2 release | 33,536 | 1,835 | 263 | 65 | 1,217 | 2,826 |
| Anchor 1.2.2 | 229,448 | 5,525 | 3,169 | 1,567 | 3,177 | 11,556 |
| Anchor 2 RC4 | 65,704 | 1,935 | 612 | 147 | 1,912 | 3,201 |
| Pinocchio r2 | 20,008 | 1,405 | 1,661 | 71 | 1,229 | 3,045 |
| Anchor next | 79,016 | 1,933 | 612 | 147 | 2,655 | 3,201 |
| Quasar master | 32,400 | 1,818 | 255 | 64 | 1,238 | 2,849 |
| Anchor master | 219,616 | 5,525 | 2,601 | 994 | 2,604 | 10,960 |
| Pinocchio r2 permissions | 19,728 | 1,405 | 1,661 | 71 | 1,229 | 3,043 |
| Pinocchio r2 paired | 20,336 | 1,405 | 1,661 | 71 | 1,229 | 3,043 |


| Framework | ELF bytes | update member | create proposal | approve proposal | execute proposal | remove member |
|---|---:|---:|---:|---:|---:|---:|
| Hopper | 17,440 | 113 | 1,542 | 167 | 230 | 167 |
| Pinocchio | 21,632 | 3,349 | 3,150 | 3,378 | 3,440 | 3,353 |
| Pina | 22,424 | 526 | 1,760 | 595 | 653 | 605 |
| Pina option | 21,824 | 527 | 1,772 | 596 | 654 | 605 |
| Quasar 0.2 release | 33,536 | 537 | 2,579 | 621 | 683 | 584 |
| Anchor 1.2.2 | 229,448 | 5,095 | 10,597 | 5,586 | 7,414 | 5,808 |
| Anchor 2 RC4 | 65,704 | 1,188 | 3,004 | 1,306 | 1,374 | 1,224 |
| Pinocchio r2 | 20,008 | 3,310 | 3,108 | 3,359 | 3,408 | 3,333 |
| Anchor next | 79,016 | 1,188 | 3,002 | 1,306 | 1,374 | 1,224 |
| Quasar master | 32,400 | 505 | 2,647 | 569 | 687 | 552 |
| Anchor master | 219,616 | 4,533 | 10,001 | 5,018 | 5,952 | 4,790 |
| Pinocchio r2 permissions | 19,728 | 3,299 | 3,108 | 3,357 | 3,406 | 3,333 |
| Pinocchio r2 paired | 20,336 | 3,299 | 3,126 | 3,360 | 3,411 | 3,333 |


| Framework | Treasury | Member | Proposal |
|---|---:|---:|---:|
| Hopper | 84 / 545,900 | 82 / 540,750 | 137 / 682,375 |
| Pinocchio | 85 / 548,475 | 84 / 545,900 | 148 / 710,700 |
| Pina | 85 / 548,475 | 84 / 545,900 | 148 / 710,700 |
| Pina option | 85 / 548,475 | 84 / 545,900 | 148 / 710,700 |
| Quasar 0.2 release | 85 / 548,475 | 84 / 545,900 | 148 / 710,700 |
| Anchor 1.2.2 | 92 / 566,500 | 91 / 563,925 | 155 / 728,725 |
| Anchor 2 RC4 | 96 / 576,800 | 96 / 576,800 | 160 / 741,600 |
| Pinocchio r2 | 85 / 548,475 | 84 / 545,900 | 148 / 710,700 |
| Anchor next | 96 / 576,800 | 96 / 576,800 | 160 / 741,600 |
| Quasar master | 85 / 548,475 | 84 / 545,900 | 148 / 710,700 |
| Anchor master | 92 / 566,500 | 91 / 563,925 | 155 / 728,725 |
| Pinocchio r2 permissions | 85 / 548,475 | 83 / 543,325 | 148 / 710,700 |
| Pinocchio r2 paired | 85 / 548,475 | 83 / 543,325 | 138 / 684,950 |
