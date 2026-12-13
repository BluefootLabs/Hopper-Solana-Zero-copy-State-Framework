# December 12-13 scorecard

## Compact headers and folded returns

The original grid includes Pinocchio's published log-only hello. The r2 column uses the same four programs with Pinocchio's alternate entrypoint. Both log-only hellos ignore the signer and selector. The checked comparison below retains both checks. Typhoon verifies its program address and logs a different message. Pina option selects reduced checks for hello or SIMD-0312 for creation. n/a means no corresponding run.

[Build and source pins](README.md) · [Release results](select/flows.json) · [Branch results](../framework-baseline-2026-12-12/branches.json) · [Pinocchio r2](../framework-baseline-2026-12-12/r2.json) · [Tag receipts](../framework-baseline-2026-12-12/extra.json) · [All deployments](select/deployments.json)

Hopper leads or ties on **15 of 17** shared instructions including optional peers. The 17 include macro hello. Raw hello is a separate contract.

With matching selector, count and signer checks, Hopper used **112 CU and 392 B**. Pinocchio r2 used **119 CU and 664 B**. Neither allocates state.

## Instruction CU

| Row | Hopper | Pinocchio | Pinocchio r2 | Pina | Pina option | Quasar release | Quasar master | Anchor 1.2.2 | Anchor 2 RC | Anchor master | Anchor next | Typhoon main | Typhoon 0.3 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| hello / hello | 112 | 111 | 105 | 130 | 112 | 119 | 114 | 360 | 157 | 360 | 157 | 131 | 137 |
| counter / initialize | 1,454 | 1,489 | 1,459 | 1,483 | 1,493 | 3,446 | 3,514 | 12,600 | 3,553 | 12,600 | 3,551 | n/a | n/a |
| counter / increment | 328 | 1,719 | 1,703 | 341 | 341 | 337 | 329 | 2,809 | 637 | 2,273 | 637 | n/a | n/a |
| vault / initialize | 1,361 | 1,392 | 1,363 | 1,398 | 1,407 | 2,103 | 2,109 | 6,681 | 2,176 | 6,681 | 2,174 | n/a | n/a |
| vault / deposit | 1,240 | 2,835 | 2,806 | 1,474 | 1,467 | 1,442 | 1,449 | 4,563 | 2,338 | 3,994 | 3,081 | n/a | n/a |
| vault / withdraw | 87 | 1,654 | 1,639 | 297 | 297 | 284 | 271 | 2,984 | 584 | 2,415 | 584 | n/a | n/a |
| vault / close | 118 | 1,673 | 1,658 | 323 | 323 | 253 | 272 | 2,793 | 574 | 2,225 | 574 | n/a | n/a |
| treasury / init_treasury | 1,395 | 1,437 | 1,405 | 1,418 | 1,428 | 1,835 | 1,818 | 5,516 | 1,931 | 5,516 | 1,929 | n/a | n/a |
| treasury / set_guardian | 73 | 1,676 | 1,660 | 268 | 270 | 262 | 255 | 3,164 | 609 | 2,596 | 609 | n/a | n/a |
| treasury / set_paused | 64 | 87 | 71 | 81 | 83 | 64 | 64 | 1,562 | 145 | 989 | 145 | n/a | n/a |
| treasury / deposit | 1,222 | 1,259 | 1,229 | 1,273 | 1,267 | 1,216 | 1,238 | 3,171 | 1,909 | 2,598 | 2,652 | n/a | n/a |
| treasury / add_member | 1,465 | 3,089 | 3,044 | 1,664 | 1,674 | 2,825 | 2,849 | 11,543 | 3,197 | 10,947 | 3,197 | n/a | n/a |
| treasury / update_member | 129 | 3,347 | 3,308 | 525 | 527 | 536 | 505 | 5,088 | 1,185 | 4,526 | 1,185 | n/a | n/a |
| treasury / create_proposal | 1,560 | 3,149 | 3,107 | 1,760 | 1,772 | 2,578 | 2,646 | 10,582 | 3,000 | 9,986 | 2,998 | n/a | n/a |
| treasury / approve_proposal | 182 | 3,376 | 3,357 | 594 | 596 | 620 | 569 | 5,577 | 1,303 | 5,009 | 1,303 | n/a | n/a |
| treasury / execute_proposal | 220 | 3,438 | 3,406 | 652 | 654 | 683 | 687 | 7,402 | 1,371 | 5,940 | 1,371 | n/a | n/a |
| treasury / remove_member | 188 | 3,351 | 3,331 | 605 | 606 | 584 | 552 | 5,801 | 1,222 | 4,783 | 1,222 | n/a | n/a |

## Program bytes

| Row | Hopper | Pinocchio | Pinocchio r2 | Pina | Pina option | Quasar release | Quasar master | Anchor 1.2.2 | Anchor 2 RC | Anchor master | Anchor next | Typhoon main | Typhoon 0.3 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| hello | 392 | 2,176 | 248 | 568 | 360 | 904 | 1,520 | 63,192 | 2,072 | 63,384 | 2,592 | 2,520 | 2,720 |
| counter | 3,576 | 4,992 | 2,856 | 3,912 | 3,552 | 10,224 | 6,872 | 138,848 | 7,872 | 130,904 | 8,376 | n/a | n/a |
| vault | 6,632 | 7,752 | 5,648 | 7,392 | 7,472 | 13,896 | 10,424 | 155,640 | 36,400 | 147,048 | 49,736 | n/a | n/a |
| treasury | 20,488 | 21,288 | 19,664 | 22,080 | 21,448 | 33,192 | 32,056 | 229,104 | 65,360 | 219,272 | 78,672 | n/a | n/a |

## Account bytes / rent-exempt lamports

| Row | Hopper | Pinocchio | Pinocchio r2 | Pina | Pina option | Quasar release | Quasar master | Anchor 1.2.2 | Anchor 2 RC | Anchor master | Anchor next | Typhoon main | Typhoon 0.3 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| counter | 25 / 1,064,880 | 10 / 960,480 | 10 / 960,480 | 10 / 960,480 | 10 / 960,480 | 10 / 960,480 | 10 / 960,480 | 17 / 1,009,200 | 24 / 1,057,920 | 17 / 1,009,200 | 24 / 1,057,920 | n/a | n/a |
| vault | 65 / 1,343,280 | 50 / 1,238,880 | 50 / 1,238,880 | 50 / 1,238,880 | 50 / 1,238,880 | 50 / 1,238,880 | 50 / 1,238,880 | 57 / 1,287,600 | 64 / 1,336,320 | 57 / 1,287,600 | 64 / 1,336,320 | n/a | n/a |
| treasury | 100 / 1,586,880 | 85 / 1,482,480 | 85 / 1,482,480 | 85 / 1,482,480 | 85 / 1,482,480 | 85 / 1,482,480 | 85 / 1,482,480 | 92 / 1,531,200 | 96 / 1,559,040 | 92 / 1,531,200 | 96 / 1,559,040 | n/a | n/a |
| member | 99 / 1,579,920 | 84 / 1,475,520 | 84 / 1,475,520 | 84 / 1,475,520 | 84 / 1,475,520 | 84 / 1,475,520 | 84 / 1,475,520 | 91 / 1,524,240 | 96 / 1,559,040 | 91 / 1,524,240 | 96 / 1,559,040 | n/a | n/a |
| proposal | 163 / 2,025,360 | 148 / 1,920,960 | 148 / 1,920,960 | 148 / 1,920,960 | 148 / 1,920,960 | 148 / 1,920,960 | 148 / 1,920,960 | 155 / 1,969,680 | 160 / 2,004,480 | 155 / 1,969,680 | 160 / 2,004,480 | n/a | n/a |

Hello allocates no persistent account. Each treasury member and proposal is priced individually. The measured rent minimum stays with the account across updates. Pinocchio main and the Pina tag reproduced the corresponding columns. Star Frame, Steel and Zeropod have no matched rows in this run. [Scope and tooling](../framework-baseline-2026-12-12/developer-experience.md) · [Layout choices](README.md#account-costs)

## Alternate contracts and layouts

Raw Hopper and Pinocchio r2 log-only hello produced the same image at 105 CU and 248 bytes. Neither creates state.

The counter alternatives below change the validation or storage contract. The main grid retains the default macro path. [Measurements](select/variants.json)

| Hopper sBPF v3 counter | Initialize CU | Update CU | Program bytes | Account bytes | Rent-exempt lamports |
| --- | ---: | ---: | ---: | ---: | ---: |
| Hopper (substrate, sBPFv3) | 1,475 | 336 | 4,384 | 10 | 960,480 |
| Hopper (macro, sBPFv3) | 1,454 | 328 | 3,576 | 25 | 1,064,880 |
| Hopper (macro, sBPFv3, account walk) | 1,478 | 335 | 4,288 | 25 | 1,064,880 |
| Hopper (macro, stored seeds, sBPFv3) | 3,047 | 167 | 3,776 | 57 | 1,287,600 |
| Hopper (macro, stored seeds, any bump, sBPFv3) | 1,463 | 167 | 3,376 | 57 | 1,287,600 |
| Hopper (macro, stored seeds, any bump, quoted rent, sBPFv3) | 1,344 | 167 | 3,184 | 57 | 1,287,600 |
