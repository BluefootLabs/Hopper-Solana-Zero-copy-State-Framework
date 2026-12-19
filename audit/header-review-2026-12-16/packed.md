# Deployment copies on Agave 4.5.0

Hopper leads or ties on **16/17** instructions, **3/4** ELF sizes and **5/5** account sizes.

[Verification and build pins](README.md) · [Compiler output](scorecard.md) · [Deployment copies](packed.md)

Each instruction column gives CU. Account columns show bytes / rent-exempt lamports on the measured path. The short proposal stores both values in six bytes. The wider form uses ten more bytes.

The first seven rows per program are the pinned grid. The remaining rows use the earlier peer measurements. Deployment results are retained by source ELF hash. The permissions and paired rows are local r2 controls. Only available workloads are shown.

Hopper hello checks the selector, account count and signer. The plain Pinocchio and r2 hello programs only log. The checked r2 control uses the same validations as Hopper.

## Hello

| Framework | ELF bytes | hello |
|---|---:|---:|
| Hopper | 384 | 112 |
| Pinocchio | 2,168 | 111 |
| Pina | 560 | 130 |
| Pina option | 352 | 112 |
| Quasar 0.2 release | 896 | 119 |
| Anchor 1.2.2 | 63,192 | 360 |
| Anchor 2 RC4 | 2,056 | 157 |
| Pinocchio r2 with checks | 648 | 119 |
| Pinocchio r2 | 240 | 105 |
| Typhoon 0.3.0 | 2,704 | 137 |
| Typhoon main | 2,504 | 131 |
| Anchor next | 2,576 | 157 |
| Quasar master | 1,504 | 114 |
| Anchor master | 63,384 | 360 |


## Counter

| Framework | ELF bytes | initialize | increment |
|---|---:|---:|---:|
| Hopper | 2,680 | 1,441 | 317 |
| Pinocchio | 4,896 | 1,488 | 1,719 |
| Pina | 3,800 | 1,481 | 340 |
| Pina option | 3,448 | 1,491 | 340 |
| Quasar 0.2 release | 10,008 | 3,443 | 336 |
| Anchor 1.2.2 | 138,848 | 12,600 | 2,809 |
| Anchor 2 RC4 | 7,728 | 3,550 | 637 |
| Pinocchio r2 | 2,760 | 1,458 | 1,703 |
| Anchor next | 8,232 | 3,548 | 637 |
| Quasar master | 6,728 | 3,512 | 328 |
| Anchor master | 130,904 | 12,600 | 2,273 |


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
| Hopper | 5,400 | 1,348 | 1,227 | 80 | 102 |
| Pinocchio | 7,624 | 1,391 | 2,834 | 1,654 | 1,673 |
| Pina | 6,984 | 1,396 | 1,472 | 282 | 298 |
| Pina option | 7,056 | 1,405 | 1,465 | 282 | 298 |
| Quasar 0.2 release | 13,608 | 2,099 | 1,440 | 283 | 252 |
| Anchor 1.2.2 | 155,640 | 6,681 | 4,563 | 2,984 | 2,793 |
| Anchor 2 RC4 | 36,400 | 2,176 | 2,338 | 584 | 574 |
| Pinocchio r2 | 5,520 | 1,362 | 2,805 | 1,639 | 1,658 |
| Anchor next | 49,736 | 2,174 | 3,081 | 584 | 574 |
| Quasar master | 10,224 | 2,107 | 1,447 | 269 | 270 |
| Anchor master | 147,048 | 6,681 | 3,994 | 2,415 | 2,225 |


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
| Hopper | 16,904 | 1,381 | 67 | 57 | 1,211 | 1,442 |
| Pinocchio | 20,800 | 1,435 | 1,676 | 87 | 1,258 | 3,088 |
| Pina | 21,904 | 1,416 | 267 | 81 | 1,272 | 1,661 |
| Pina option | 21,312 | 1,426 | 269 | 83 | 1,266 | 1,671 |
| Quasar 0.2 release | 33,192 | 1,835 | 262 | 64 | 1,216 | 2,825 |
| Anchor 1.2.2 | 229,104 | 5,516 | 3,164 | 1,562 | 3,171 | 11,543 |
| Anchor 2 RC4 | 65,360 | 1,931 | 609 | 145 | 1,909 | 3,197 |
| Pinocchio r2 | 19,184 | 1,404 | 1,660 | 71 | 1,228 | 3,043 |
| Anchor next | 78,672 | 1,929 | 609 | 145 | 2,652 | 3,197 |
| Quasar master | 31,496 | 1,816 | 253 | 64 | 1,238 | 2,846 |
| Anchor master | 219,272 | 5,516 | 2,596 | 989 | 2,598 | 10,947 |
| Pinocchio r2 permissions | 18,920 | 1,404 | 1,660 | 71 | 1,228 | 3,041 |
| Pinocchio r2 paired | 19,496 | 1,404 | 1,660 | 71 | 1,228 | 3,041 |


| Framework | ELF bytes | update member | create proposal | approve proposal | execute proposal | remove member |
|---|---:|---:|---:|---:|---:|---:|
| Hopper | 16,904 | 111 | 1,538 | 165 | 229 | 165 |
| Pinocchio | 20,800 | 3,347 | 3,148 | 3,376 | 3,438 | 3,351 |
| Pina | 21,904 | 523 | 1,757 | 592 | 650 | 602 |
| Pina option | 21,312 | 525 | 1,769 | 594 | 652 | 603 |
| Quasar 0.2 release | 33,192 | 536 | 2,578 | 620 | 683 | 584 |
| Anchor 1.2.2 | 229,104 | 5,088 | 10,582 | 5,577 | 7,402 | 5,801 |
| Anchor 2 RC4 | 65,360 | 1,185 | 3,000 | 1,303 | 1,371 | 1,222 |
| Pinocchio r2 | 19,184 | 3,308 | 3,106 | 3,357 | 3,406 | 3,331 |
| Anchor next | 78,672 | 1,185 | 2,998 | 1,303 | 1,371 | 1,222 |
| Quasar master | 31,496 | 502 | 2,644 | 566 | 684 | 549 |
| Anchor master | 219,272 | 4,526 | 9,986 | 5,009 | 5,940 | 4,783 |
| Pinocchio r2 permissions | 18,920 | 3,297 | 3,106 | 3,355 | 3,404 | 3,331 |
| Pinocchio r2 paired | 19,496 | 3,297 | 3,124 | 3,358 | 3,409 | 3,331 |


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
