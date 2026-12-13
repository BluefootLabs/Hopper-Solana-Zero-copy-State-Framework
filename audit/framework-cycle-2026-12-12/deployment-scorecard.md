# December 12 deployment scorecard

These are measured sBPF v3 deployment copies after all peers received the same section stripping and return folding. Hopper leads or ties on **13 of 17** shared instruction paths. The option reduced CU on 135 of 172 measured executions across 42 workload and framework combinations. All resulting account sizes and rent matched the controls. [Inputs, hashes and per-operation CU in both deployment modes](deployment-flows.json) · [Unmodified compiler outputs](../framework-cycle-2026-12-11/scorecard.md)

Each compute cell gives CU for the program's published ABI. Pinocchio main produced the same four release inputs. Typhoon runs its own upstream hello. n/a means there is no measured equivalent. Pina option uses the unchecked hello or the SIMD-0312 configuration.

## Compute units

| Instruction | Hopper | Pinocchio | Pina | Pina option | Quasar release | Quasar master | Anchor 1.2.2 | Anchor 1 master | Anchor 2 RC | Anchor next | Typhoon main | Typhoon v0.3.0 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| hello / hello | 112 | 111 | 130 | 112 | 119 | 114 | 360 | 360 | 157 | 157 | 131 | 137 |
| counter / initialize | 1,461 | 1,489 | 1,483 | 1,493 | 3,446 | 3,514 | 12,600 | 12,600 | 3,553 | 3,551 | n/a | n/a |
| counter / increment | 334 | 1,719 | 341 | 341 | 337 | 329 | 2,809 | 2,273 | 637 | 637 | n/a | n/a |
| vault / initialize | 1,367 | 1,392 | 1,398 | 1,407 | 2,103 | 2,109 | 6,681 | 6,681 | 2,176 | 2,174 | n/a | n/a |
| vault / deposit | 1,243 | 2,835 | 1,474 | 1,467 | 1,442 | 1,449 | 4,563 | 3,994 | 2,338 | 3,081 | n/a | n/a |
| vault / withdraw | 90 | 1,654 | 297 | 297 | 284 | 271 | 2,984 | 2,415 | 584 | 584 | n/a | n/a |
| vault / close | 124 | 1,673 | 323 | 323 | 253 | 272 | 2,793 | 2,225 | 574 | 574 | n/a | n/a |
| treasury / init_treasury | 1,399 | 1,437 | 1,418 | 1,428 | 1,835 | 1,818 | 5,516 | 5,516 | 1,931 | 1,929 | n/a | n/a |
| treasury / set_guardian | 74 | 1,676 | 268 | 270 | 262 | 255 | 3,164 | 2,596 | 609 | 609 | n/a | n/a |
| treasury / set_paused | 65 | 87 | 81 | 83 | 64 | 64 | 1,562 | 989 | 145 | 145 | n/a | n/a |
| treasury / deposit | 1,225 | 1,259 | 1,273 | 1,267 | 1,216 | 1,238 | 3,171 | 2,598 | 1,909 | 2,652 | n/a | n/a |
| treasury / add_member | 1,468 | 3,089 | 1,664 | 1,674 | 2,825 | 2,849 | 11,543 | 10,947 | 3,197 | 3,197 | n/a | n/a |
| treasury / update_member | 130 | 3,347 | 525 | 527 | 536 | 505 | 5,088 | 4,526 | 1,185 | 1,185 | n/a | n/a |
| treasury / create_proposal | 1,564 | 3,149 | 1,760 | 1,772 | 2,578 | 2,646 | 10,582 | 9,986 | 3,000 | 2,998 | n/a | n/a |
| treasury / approve_proposal | 184 | 3,376 | 594 | 596 | 620 | 569 | 5,577 | 5,009 | 1,303 | 1,303 | n/a | n/a |
| treasury / execute_proposal | 223 | 3,438 | 652 | 654 | 683 | 687 | 7,402 | 5,940 | 1,371 | 1,371 | n/a | n/a |
| treasury / remove_member | 196 | 3,351 | 605 | 606 | 584 | 552 | 5,801 | 4,783 | 1,222 | 1,222 | n/a | n/a |

## Executable bytes

| Workload | Hopper | Pinocchio | Pina | Pina option | Quasar release | Quasar master | Anchor 1.2.2 | Anchor 1 master | Anchor 2 RC | Anchor next | Typhoon main | Typhoon v0.3.0 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| hello | 488 | 2,232 | 624 | 416 | 960 | 1,576 | 63,248 | 63,440 | 2,128 | 2,648 | 2,576 | 2,776 |
| counter | 3,712 | 5,048 | 3,968 | 3,608 | 10,280 | 6,928 | 138,904 | 130,960 | 7,928 | 8,432 | n/a | n/a |
| vault | 6,912 | 7,808 | 7,448 | 7,528 | 13,952 | 10,480 | 155,696 | 147,104 | 36,456 | 49,792 | n/a | n/a |
| treasury | 20,872 | 21,344 | 22,136 | 21,504 | 33,248 | 32,112 | 229,160 | 219,328 | 65,416 | 78,728 | n/a | n/a |

## Executable bytes with compact program headers

Adding `--compact-headers` saved 56 bytes in every executable in this table. All CU and account-rent readings above and below also apply to these deployments. [Measured segment bytes and VM receipts](compact-headers.json) · [Devnet rent quotes for exact-sized deployment accounts](compact-header-rent.json)

| Workload | Hopper | Pinocchio | Pina | Pina option | Quasar release | Quasar master | Anchor 1.2.2 | Anchor 1 master | Anchor 2 RC | Anchor next | Typhoon main | Typhoon v0.3.0 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| hello | 432 | 2,176 | 568 | 360 | 904 | 1,520 | 63,192 | 63,384 | 2,072 | 2,592 | 2,520 | 2,720 |
| counter | 3,656 | 4,992 | 3,912 | 3,552 | 10,224 | 6,872 | 138,848 | 130,904 | 7,872 | 8,376 | n/a | n/a |
| vault | 6,856 | 7,752 | 7,392 | 7,472 | 13,896 | 10,424 | 155,640 | 147,048 | 36,400 | 49,736 | n/a | n/a |
| treasury | 20,816 | 21,288 | 22,080 | 21,448 | 33,192 | 32,056 | 229,104 | 219,272 | 65,360 | 78,672 | n/a | n/a |

## Account bytes and rent-exempt lamports

| Account | Hopper | Pinocchio | Pina | Pina option | Quasar release | Quasar master | Anchor 1.2.2 | Anchor 1 master | Anchor 2 RC | Anchor next | Typhoon main | Typhoon v0.3.0 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| counter | 25 / 1,064,880 | 10 / 960,480 | 10 / 960,480 | 10 / 960,480 | 10 / 960,480 | 10 / 960,480 | 17 / 1,009,200 | 17 / 1,009,200 | 24 / 1,057,920 | 24 / 1,057,920 | n/a | n/a |
| vault | 65 / 1,343,280 | 50 / 1,238,880 | 50 / 1,238,880 | 50 / 1,238,880 | 50 / 1,238,880 | 50 / 1,238,880 | 57 / 1,287,600 | 57 / 1,287,600 | 64 / 1,336,320 | 64 / 1,336,320 | n/a | n/a |
| treasury | 100 / 1,586,880 | 85 / 1,482,480 | 85 / 1,482,480 | 85 / 1,482,480 | 85 / 1,482,480 | 85 / 1,482,480 | 92 / 1,531,200 | 92 / 1,531,200 | 96 / 1,559,040 | 96 / 1,559,040 | n/a | n/a |
| member | 99 / 1,579,920 | 84 / 1,475,520 | 84 / 1,475,520 | 84 / 1,475,520 | 84 / 1,475,520 | 84 / 1,475,520 | 91 / 1,524,240 | 91 / 1,524,240 | 96 / 1,559,040 | 96 / 1,559,040 | n/a | n/a |
| proposal | 163 / 2,025,360 | 148 / 1,920,960 | 148 / 1,920,960 | 148 / 1,920,960 | 148 / 1,920,960 | 148 / 1,920,960 | 155 / 1,969,680 | 155 / 1,969,680 | 160 / 2,004,480 | 160 / 2,004,480 | n/a | n/a |
