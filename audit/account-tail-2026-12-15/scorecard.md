# Compiler output on Agave 4.5.0, platform-tools v1.57

Hopper leads or ties on **16 of 17 instructions** and **3 of 4 program sizes**. The measured proposal leads standard r2 by two bytes and trails r2 with the same pair encoding by eight bytes. The other four accounts are eight bytes larger than the smallest matched peer. Hello used 112 CU against 105 for Pinocchio r2. Hello used 736 bytes against 592 for Pinocchio r2. Counter tied Pinocchio r2 at 3,200 bytes. Vault used 5,960 bytes against 5,992 for Pinocchio r2.

[Deployment scorecard](packed.md) · [Builds, variants and replay checks](README.md)

Instruction columns show CU for one accepted execution. Account cells show data bytes / rent-exempt lamports per account. The rent sysvar uses 2,575 lamports per byte with 128 bytes of overhead.

Hopper hello checks its selector, exact account count and signer. Pinocchio’s default and r2 hello only log. The checked r2 row uses the same refusal contract as Hopper. Pina option uses benchmark-unchecked for hello and SIMD-0312 elsewhere. Typhoon has a hello example only. Blank workloads have no comparable fixture.

[Measurement conditions](README.md) · [Grid](flows.json) · [Additional builds](extensions.json) · [Executable and lock hashes](builds.json) · [Upstream references](../agave-4.5-2026-12-14/refs.json)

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
| Anchor 1.2.2 | 63,536 | 362 |
| Anchor 2 RC4 | 2,416 | 158 |
| Anchor master | 63,728 | 362 |
| Anchor next | 2,936 | 158 |
| Typhoon main | 2,864 | 131 |
| Typhoon 0.3.0 | 3,064 | 138 |


## Counter

| Framework | ELF bytes | initialize | increment |
|---|---:|---:|---:|
| Hopper | 3,200 | 1,447 | 325 |
| Pinocchio | 5,336 | 1,489 | 1,719 |
| Pinocchio r2 | 3,200 | 1,459 | 1,703 |
| Pina | 4,256 | 1,484 | 342 |
| Pina option | 3,896 | 1,494 | 342 |
| Quasar 0.2 release | 10,568 | 3,447 | 338 |
| Quasar master | 7,216 | 3,515 | 330 |
| Anchor 1.2.2 | 139,192 | 12,609 | 2,814 |
| Anchor 2 RC4 | 8,216 | 3,556 | 640 |
| Anchor master | 131,248 | 12,609 | 2,278 |
| Anchor next | 8,720 | 3,554 | 640 |

| Account | counter |
|---|---:|
| Hopper | 18 / 375,950 |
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
| Hopper | 5,960 | 1,355 | 1,233 | 85 | 107 |
| Pinocchio | 8,096 | 1,393 | 2,837 | 1,656 | 1,675 |
| Pinocchio r2 | 5,992 | 1,364 | 2,808 | 1,641 | 1,660 |
| Pina | 7,424 | 1,399 | 1,474 | 284 | 300 |
| Pina option | 7,504 | 1,408 | 1,467 | 284 | 300 |
| Quasar 0.2 release | 14,240 | 2,104 | 1,443 | 285 | 254 |
| Quasar master | 10,768 | 2,110 | 1,450 | 272 | 273 |
| Anchor 1.2.2 | 155,984 | 6,690 | 4,569 | 2,989 | 2,797 |
| Anchor 2 RC4 | 36,744 | 2,179 | 2,342 | 588 | 577 |
| Anchor master | 147,392 | 6,690 | 4,000 | 2,420 | 2,229 |
| Anchor next | 50,080 | 2,177 | 3,085 | 588 | 577 |

| Account | vault |
|---|---:|
| Hopper | 58 / 478,950 |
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

The paired r2 row is a [separate local control](pinocchio-pair.patch)
with the same permission and word packing as Hopper. The standard r2
implementation uses two member bytes and two full proposal words.
The measured flow creates number 0 for 250,000 lamports. Both Hopper
and the paired control use the short form. Hopper uses 156 bytes for
a number over 65,535 or an amount over 4,294,967,295.
[Width replays](amounts.json) · [Paired r2 measurements](pinocchio-pair.json)

Pinocchio r2 permissions is a [local variant](../member-storage-2026-12-15/pinocchio-permissions.patch) with the same one-byte permissions as Hopper. The r2 row above it uses the original two fields. [Measured flow](pinocchio-permissions.json)


| Framework | ELF bytes | init_treasury | set_guardian | set_paused | deposit | add_member |
|---|---:|---:|---:|---:|---:|---:|
| Hopper | 18,128 | 1,389 | 73 | 62 | 1,215 | 1,453 |
| Pinocchio | 21,632 | 1,437 | 1,677 | 87 | 1,259 | 3,090 |
| Pinocchio r2 | 20,008 | 1,405 | 1,661 | 71 | 1,229 | 3,045 |
| Pinocchio r2 permissions | 19,728 | 1,405 | 1,661 | 71 | 1,229 | 3,043 |
| Pinocchio r2 paired | 20,336 | 1,405 | 1,661 | 71 | 1,229 | 3,043 |
| Pina | 22,424 | 1,419 | 269 | 82 | 1,273 | 1,665 |
| Pina option | 21,824 | 1,428 | 270 | 83 | 1,267 | 1,674 |
| Quasar 0.2 release | 33,536 | 1,835 | 263 | 65 | 1,217 | 2,826 |
| Quasar master | 32,400 | 1,818 | 255 | 64 | 1,238 | 2,849 |
| Anchor 1.2.2 | 229,448 | 5,525 | 3,169 | 1,567 | 3,177 | 11,556 |
| Anchor 2 RC4 | 65,704 | 1,935 | 612 | 147 | 1,912 | 3,201 |
| Anchor master | 219,616 | 5,525 | 2,601 | 994 | 2,604 | 10,960 |
| Anchor next | 79,016 | 1,933 | 612 | 147 | 2,655 | 3,201 |

| Framework | ELF bytes | update_member | create_proposal | approve_proposal | execute_proposal | remove_member |
|---|---:|---:|---:|---:|---:|---:|
| Hopper | 18,128 | 121 | 1,552 | 174 | 252 | 175 |
| Pinocchio | 21,632 | 3,349 | 3,150 | 3,378 | 3,440 | 3,353 |
| Pinocchio r2 | 20,008 | 3,310 | 3,108 | 3,359 | 3,408 | 3,333 |
| Pinocchio r2 permissions | 19,728 | 3,299 | 3,108 | 3,357 | 3,406 | 3,333 |
| Pinocchio r2 paired | 20,336 | 3,299 | 3,126 | 3,360 | 3,411 | 3,333 |
| Pina | 22,424 | 526 | 1,760 | 595 | 653 | 605 |
| Pina option | 21,824 | 527 | 1,772 | 596 | 654 | 605 |
| Quasar 0.2 release | 33,536 | 537 | 2,579 | 621 | 683 | 584 |
| Quasar master | 32,400 | 505 | 2,647 | 569 | 687 | 552 |
| Anchor 1.2.2 | 229,448 | 5,095 | 10,597 | 5,586 | 7,414 | 5,808 |
| Anchor 2 RC4 | 65,704 | 1,188 | 3,004 | 1,306 | 1,374 | 1,224 |
| Anchor master | 219,616 | 4,533 | 10,001 | 5,018 | 5,952 | 4,790 |
| Anchor next | 79,016 | 1,188 | 3,002 | 1,306 | 1,374 | 1,224 |

| Account | treasury | member | proposal |
|---|---:|---:|---:|
| Hopper | 93 / 569,075 | 91 / 563,925 | 146 / 705,550 |
| Pinocchio | 85 / 548,475 | 84 / 545,900 | 148 / 710,700 |
| Pinocchio r2 | 85 / 548,475 | 84 / 545,900 | 148 / 710,700 |
| Pinocchio r2 permissions | 85 / 548,475 | 83 / 543,325 | 148 / 710,700 |
| Pinocchio r2 paired | 85 / 548,475 | 83 / 543,325 | 138 / 684,950 |
| Pina | 85 / 548,475 | 84 / 545,900 | 148 / 710,700 |
| Pina option | 85 / 548,475 | 84 / 545,900 | 148 / 710,700 |
| Quasar 0.2 release | 85 / 548,475 | 84 / 545,900 | 148 / 710,700 |
| Quasar master | 85 / 548,475 | 84 / 545,900 | 148 / 710,700 |
| Anchor 1.2.2 | 92 / 566,500 | 91 / 563,925 | 155 / 728,725 |
| Anchor 2 RC4 | 96 / 576,800 | 96 / 576,800 | 160 / 741,600 |
| Anchor master | 92 / 566,500 | 91 / 563,925 | 155 / 728,725 |
| Anchor next | 96 / 576,800 | 96 / 576,800 | 160 / 741,600 |
