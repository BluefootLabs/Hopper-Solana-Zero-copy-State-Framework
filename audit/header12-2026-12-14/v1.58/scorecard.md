# Agave 4.5.0 framework comparison, platform-tools v1.58

Hopper leads or ties on **15 of 17 instructions** and **1 of 4 program sizes**. Hello used 112 CU against 105 for Pinocchio r2. Treasury deposit used 1,218 CU against 1,217 for Quasar 0.2 release. Hello used 736 bytes against 592 for Pinocchio r2. Counter used 3,352 bytes against 3,200 for Pinocchio r2. Vault used 6,336 bytes against 5,992 for Pinocchio r2.

Instruction columns show CU for one accepted execution. Account cells show data bytes / rent-exempt lamports per account. The rent sysvar uses 2,575 lamports per byte with 128 bytes of overhead.

Hopper hello checks its selector, exact account count and signer. Pinocchio’s default and r2 hello only log. The checked r2 row uses the same refusal contract as Hopper. Pina option uses benchmark-unchecked for hello and SIMD-0312 elsewhere. Typhoon has a hello example only. Blank workloads have no comparable fixture.

[Measurement conditions](README.md) · [Grid](flows.json) · [Additional builds](../../agave-4.5-2026-12-14/v1.58/extensions.json) · [Executable and lock hashes](builds.json) · [Upstream references](../../agave-4.5-2026-12-14/refs.json)

## Hello

| Framework | ELF bytes | hello |
|---|---:|---:|
| Hopper | 736 | 112 |
| Pinocchio | 2,520 | 111 |
| Pinocchio r2 | 592 | 105 |
| Pinocchio r2 with checks | 1,008 | 120 |
| Pina | 912 | 130 |
| Pina option | 704 | 112 |
| Quasar 0.2 release | 1,248 | 119 |
| Quasar master | 1,864 | 115 |
| Anchor 1.2.2 | 63,528 | 362 |
| Anchor 2 RC4 | 2,416 | 158 |
| Anchor master | 63,720 | 362 |
| Anchor next | 2,936 | 158 |
| Typhoon main | 2,864 | 131 |
| Typhoon 0.3.0 | 3,064 | 138 |


## Counter

| Framework | ELF bytes | initialize | increment |
|---|---:|---:|---:|
| Hopper | 3,352 | 1,447 | 328 |
| Pinocchio | 5,336 | 1,489 | 1,719 |
| Pinocchio r2 | 3,200 | 1,459 | 1,703 |
| Pina | 4,256 | 1,484 | 342 |
| Pina option | 3,896 | 1,494 | 342 |
| Quasar 0.2 release | 10,544 | 3,447 | 338 |
| Quasar master | 7,216 | 3,515 | 330 |
| Anchor 1.2.2 | 139,072 | 12,601 | 2,814 |
| Anchor 2 RC4 | 8,216 | 3,556 | 640 |
| Anchor master | 131,120 | 12,601 | 2,278 |
| Anchor next | 8,720 | 3,554 | 640 |

| Account | counter |
|---|---:|
| Hopper | 21 / 383,675 |
| Pinocchio | 10 / 355,350 |
| Pinocchio r2 | 10 / 355,350 |
| Pina | 10 / 355,350 |
| Pina option | 10 / 355,350 |
| Quasar 0.2 release | 10 / 355,350 |
| Quasar master | 10 / 355,350 |
| Anchor 1.2.2 | 17 / 373,375 |
| Anchor 2 RC4 | 24 / 391,400 |
| Anchor master | 17 / 373,375 |
| Anchor next | 24 / 391,400 |

## Vault

| Framework | ELF bytes | initialize | deposit | withdraw | close |
|---|---:|---:|---:|---:|---:|
| Hopper | 6,336 | 1,355 | 1,236 | 87 | 121 |
| Pinocchio | 8,096 | 1,393 | 2,837 | 1,656 | 1,675 |
| Pinocchio r2 | 5,992 | 1,364 | 2,808 | 1,641 | 1,660 |
| Pina | 7,424 | 1,399 | 1,474 | 284 | 300 |
| Pina option | 7,496 | 1,408 | 1,467 | 284 | 300 |
| Quasar 0.2 release | 14,216 | 2,104 | 1,443 | 285 | 254 |
| Quasar master | 10,768 | 2,110 | 1,450 | 272 | 273 |
| Anchor 1.2.2 | 155,960 | 6,682 | 4,569 | 2,989 | 2,796 |
| Anchor 2 RC4 | 36,736 | 2,179 | 2,341 | 588 | 577 |
| Anchor master | 147,360 | 6,682 | 4,000 | 2,420 | 2,228 |
| Anchor next | 50,072 | 2,177 | 3,084 | 588 | 577 |

| Account | vault |
|---|---:|
| Hopper | 61 / 486,675 |
| Pinocchio | 50 / 458,350 |
| Pinocchio r2 | 50 / 458,350 |
| Pina | 50 / 458,350 |
| Pina option | 50 / 458,350 |
| Quasar 0.2 release | 50 / 458,350 |
| Quasar master | 50 / 458,350 |
| Anchor 1.2.2 | 57 / 476,375 |
| Anchor 2 RC4 | 64 / 494,400 |
| Anchor master | 57 / 476,375 |
| Anchor next | 64 / 494,400 |

## Treasury

| Framework | ELF bytes | init_treasury | set_guardian | set_paused | deposit | add_member |
|---|---:|---:|---:|---:|---:|---:|
| Hopper | 18,232 | 1,389 | 75 | 64 | 1,218 | 1,455 |
| Pinocchio | 21,632 | 1,437 | 1,677 | 87 | 1,259 | 3,090 |
| Pinocchio r2 | 20,008 | 1,405 | 1,661 | 71 | 1,229 | 3,045 |
| Pina | 22,416 | 1,419 | 269 | 82 | 1,273 | 1,665 |
| Pina option | 22,416 | 1,427 | 269 | 82 | 1,266 | 1,675 |
| Quasar 0.2 release | 33,456 | 1,835 | 263 | 65 | 1,217 | 2,826 |
| Quasar master | 32,408 | 1,818 | 255 | 64 | 1,238 | 2,849 |
| Anchor 1.2.2 | 228,728 | 5,517 | 3,169 | 1,567 | 3,177 | 11,549 |
| Anchor 2 RC4 | 65,696 | 1,935 | 612 | 147 | 1,911 | 3,201 |
| Anchor master | 218,944 | 5,517 | 2,601 | 994 | 2,604 | 10,953 |
| Anchor next | 79,000 | 1,933 | 612 | 147 | 2,655 | 3,201 |

| Framework | ELF bytes | update_member | create_proposal | approve_proposal | execute_proposal | remove_member |
|---|---:|---:|---:|---:|---:|---:|
| Hopper | 18,232 | 126 | 1,536 | 173 | 218 | 193 |
| Pinocchio | 21,632 | 3,349 | 3,150 | 3,378 | 3,440 | 3,353 |
| Pinocchio r2 | 20,008 | 3,310 | 3,108 | 3,359 | 3,408 | 3,333 |
| Pina | 22,416 | 526 | 1,760 | 595 | 653 | 605 |
| Pina option | 22,416 | 526 | 1,771 | 595 | 653 | 605 |
| Quasar 0.2 release | 33,456 | 537 | 2,579 | 621 | 683 | 584 |
| Quasar master | 32,408 | 505 | 2,646 | 569 | 687 | 552 |
| Anchor 1.2.2 | 228,728 | 5,095 | 10,590 | 5,586 | 7,414 | 5,808 |
| Anchor 2 RC4 | 65,696 | 1,188 | 3,004 | 1,306 | 1,374 | 1,224 |
| Anchor master | 218,944 | 4,533 | 9,993 | 5,018 | 5,952 | 4,790 |
| Anchor next | 79,000 | 1,188 | 3,002 | 1,306 | 1,374 | 1,224 |

| Account | treasury | member | proposal |
|---|---:|---:|---:|
| Hopper | 96 / 576,800 | 95 / 574,225 | 159 / 739,025 |
| Pinocchio | 85 / 548,475 | 84 / 545,900 | 148 / 710,700 |
| Pinocchio r2 | 85 / 548,475 | 84 / 545,900 | 148 / 710,700 |
| Pina | 85 / 548,475 | 84 / 545,900 | 148 / 710,700 |
| Pina option | 85 / 548,475 | 84 / 545,900 | 148 / 710,700 |
| Quasar 0.2 release | 85 / 548,475 | 84 / 545,900 | 148 / 710,700 |
| Quasar master | 85 / 548,475 | 84 / 545,900 | 148 / 710,700 |
| Anchor 1.2.2 | 92 / 566,500 | 91 / 563,925 | 155 / 728,725 |
| Anchor 2 RC4 | 96 / 576,800 | 96 / 576,800 | 160 / 741,600 |
| Anchor master | 92 / 566,500 | 91 / 563,925 | 155 / 728,725 |
| Anchor next | 96 / 576,800 | 96 / 576,800 | 160 / 741,600 |
