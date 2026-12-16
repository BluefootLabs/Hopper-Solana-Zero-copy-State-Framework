# Deployment copies of this run

[The run](README.md) and [each pair of copies](deployments.json).

Every image was packed with `hopper pack --compact-headers --fold-returns`.
A copy marked `short` also took `--short-loads --share-tails`. One marked
`folded` has an indirect call the shorter form cannot move, and kept the
first copy. One marked `checker` was packed from a link that keeps its
relocation records, so the calls into the write checker moved too.
Instruction columns are compute units. Account cells are data bytes and
minimum lamports. The r2 hello without checks only logs. The r2 treasury
with packed permissions stores a member as Hopper does.

## Hello

| Framework | Copy | ELF bytes | hello |
|---|---|---:|---:|
| Hopper | short | 384 | 112 |
| Pinocchio | short | 2,168 | 111 |
| Pina | short | 560 | 130 |
| Pina option | short | 352 | 112 |
| Quasar 0.2 release | short | 896 | 119 |
| Anchor 1.2.2 | folded | 63,192 | 360 |
| Anchor 2 RC4 | short | 2,056 | 157 |
| Pinocchio r2 with checks | short | 648 | 119 |
| Pinocchio r2 | short | 240 | 105 |
| Typhoon 0.3.0 | short | 2,704 | 137 |
| Typhoon main | short | 2,504 | 131 |
| Anchor next | short | 2,576 | 157 |
| Quasar master | short | 1,504 | 114 |
| Anchor master | folded | 63,384 | 360 |

## Counter

| Framework | Copy | ELF bytes | initialize | increment |
|---|---|---:|---:|---:|
| Hopper | short | 2,680 | 1,441 | 317 |
| Pinocchio | short | 4,896 | 1,488 | 1,719 |
| Pina | short | 3,800 | 1,481 | 340 |
| Pina option | short | 3,448 | 1,491 | 340 |
| Quasar 0.2 release | short | 10,008 | 3,443 | 336 |
| Anchor 1.2.2 | folded | 138,848 | 12,600 | 2,809 |
| Anchor 2 RC4 | short | 7,728 | 3,550 | 637 |
| Pinocchio r2 | short | 2,760 | 1,458 | 1,703 |
| Anchor next | short | 8,232 | 3,548 | 637 |
| Quasar master | short | 6,728 | 3,512 | 328 |
| Anchor master | folded | 130,904 | 12,600 | 2,273 |

| Account | counter |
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

| Framework | Copy | ELF bytes | initialize | deposit | withdraw | close |
|---|---|---:|---:|---:|---:|---:|
| Hopper | checker | 5,400 | 1,348 | 1,227 | 80 | 102 |
| Pinocchio | short | 7,624 | 1,391 | 2,834 | 1,654 | 1,673 |
| Pina | short | 6,984 | 1,396 | 1,472 | 282 | 298 |
| Pina option | short | 7,056 | 1,405 | 1,465 | 282 | 298 |
| Quasar 0.2 release | short | 13,608 | 2,099 | 1,440 | 283 | 252 |
| Anchor 1.2.2 | folded | 155,640 | 6,681 | 4,563 | 2,984 | 2,793 |
| Anchor 2 RC4 | folded | 36,400 | 2,176 | 2,338 | 584 | 574 |
| Pinocchio r2 | short | 5,520 | 1,362 | 2,805 | 1,639 | 1,658 |
| Anchor next | folded | 49,736 | 2,174 | 3,081 | 584 | 574 |
| Quasar master | short | 10,224 | 2,107 | 1,447 | 269 | 270 |
| Anchor master | folded | 147,048 | 6,681 | 3,994 | 2,415 | 2,225 |

| Account | vault |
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

| Framework | Copy | ELF bytes | init_treasury | set_guardian | set_paused | deposit | add_member |
|---|---|---:|---:|---:|---:|---:|---:|
| Hopper | checker | 16,904 | 1,381 | 67 | 57 | 1,211 | 1,442 |
| Pinocchio | short | 20,800 | 1,435 | 1,676 | 87 | 1,258 | 3,088 |
| Pina | short | 21,904 | 1,416 | 267 | 81 | 1,272 | 1,661 |
| Pina option | short | 21,312 | 1,426 | 269 | 83 | 1,266 | 1,671 |
| Quasar 0.2 release | folded | 33,192 | 1,835 | 262 | 64 | 1,216 | 2,825 |
| Anchor 1.2.2 | folded | 229,104 | 5,516 | 3,164 | 1,562 | 3,171 | 11,543 |
| Anchor 2 RC4 | folded | 65,360 | 1,931 | 609 | 145 | 1,909 | 3,197 |
| Pinocchio r2 | short | 19,184 | 1,404 | 1,660 | 71 | 1,228 | 3,043 |
| Anchor next | folded | 78,672 | 1,929 | 609 | 145 | 2,652 | 3,197 |
| Quasar master | short | 31,496 | 1,816 | 253 | 64 | 1,238 | 2,846 |
| Anchor master | folded | 219,272 | 5,516 | 2,596 | 989 | 2,598 | 10,947 |
| Pinocchio r2, packed permissions | short | 18,920 | 1,404 | 1,660 | 71 | 1,228 | 3,041 |

| Framework | Copy | ELF bytes | update_member | create_proposal | approve_proposal | execute_proposal | remove_member |
|---|---|---:|---:|---:|---:|---:|---:|
| Hopper | checker | 16,904 | 111 | 1,538 | 165 | 229 | 165 |
| Pinocchio | short | 20,800 | 3,347 | 3,148 | 3,376 | 3,438 | 3,351 |
| Pina | short | 21,904 | 523 | 1,757 | 592 | 650 | 602 |
| Pina option | short | 21,312 | 525 | 1,769 | 594 | 652 | 603 |
| Quasar 0.2 release | folded | 33,192 | 536 | 2,578 | 620 | 683 | 584 |
| Anchor 1.2.2 | folded | 229,104 | 5,088 | 10,582 | 5,577 | 7,402 | 5,801 |
| Anchor 2 RC4 | folded | 65,360 | 1,185 | 3,000 | 1,303 | 1,371 | 1,222 |
| Pinocchio r2 | short | 19,184 | 3,308 | 3,106 | 3,357 | 3,406 | 3,331 |
| Anchor next | folded | 78,672 | 1,185 | 2,998 | 1,303 | 1,371 | 1,222 |
| Quasar master | short | 31,496 | 502 | 2,644 | 566 | 684 | 549 |
| Anchor master | folded | 219,272 | 4,526 | 9,986 | 5,009 | 5,940 | 4,783 |
| Pinocchio r2, packed permissions | short | 18,920 | 3,297 | 3,106 | 3,355 | 3,404 | 3,331 |

| Account | treasury | member | proposal |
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
| Pinocchio r2, packed permissions | 85 / 548,475 | 83 / 543,325 | 148 / 710,700 |
