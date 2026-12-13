# December 12-13 scorecard

## Compiler output

The original grid includes Pinocchio's published log-only hello. The r2 column uses the same four programs with Pinocchio's alternate entrypoint. Both log-only hellos ignore the signer and selector. The checked comparison below retains both checks. Typhoon verifies its program address and logs a different message. Pina option selects reduced checks for hello or SIMD-0312 for creation. n/a means no corresponding run.

[Build and source pins](README.md) · [Release results](select/flows.json) · [Branch results](../framework-baseline-2026-12-12/branches.json) · [Pinocchio r2](../framework-baseline-2026-12-12/r2.json) · [Tag receipts](../framework-baseline-2026-12-12/extra.json) · [All deployments](select/deployments.json)

Hopper leads or ties on **14 of 17** shared instructions including optional peers. The 17 include macro hello. Raw hello is a separate contract.

With matching selector, count and signer checks, Hopper used **112 CU and 736 B**. Pinocchio r2 used **120 CU and 1,008 B**. Neither allocates state.

## Instruction CU

| Row | Hopper | Pinocchio | Pinocchio r2 | Pina | Pina option | Quasar release | Quasar master | Anchor 1.2.2 | Anchor 2 RC | Anchor master | Anchor next | Typhoon main | Typhoon 0.3 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| hello / hello | 112 | 111 | 105 | 130 | 112 | 119 | 115 | 362 | 158 | 362 | 158 | 131 | 138 |
| counter / initialize | 1,455 | 1,489 | 1,459 | 1,484 | 1,494 | 3,447 | 3,515 | 12,609 | 3,556 | 12,609 | 3,554 | n/a | n/a |
| counter / increment | 329 | 1,719 | 1,703 | 342 | 342 | 338 | 330 | 2,814 | 640 | 2,278 | 640 | n/a | n/a |
| vault / initialize | 1,363 | 1,393 | 1,364 | 1,399 | 1,408 | 2,104 | 2,110 | 6,690 | 2,179 | 6,690 | 2,177 | n/a | n/a |
| vault / deposit | 1,242 | 2,837 | 2,808 | 1,474 | 1,467 | 1,443 | 1,450 | 4,569 | 2,342 | 4,000 | 3,085 | n/a | n/a |
| vault / withdraw | 88 | 1,656 | 1,641 | 298 | 298 | 285 | 272 | 2,989 | 588 | 2,420 | 588 | n/a | n/a |
| vault / close | 120 | 1,675 | 1,660 | 324 | 324 | 254 | 273 | 2,797 | 577 | 2,229 | 577 | n/a | n/a |
| treasury / init_treasury | 1,397 | 1,437 | 1,405 | 1,419 | 1,428 | 1,835 | 1,818 | 5,525 | 1,935 | 5,525 | 1,933 | n/a | n/a |
| treasury / set_guardian | 75 | 1,677 | 1,661 | 269 | 270 | 263 | 255 | 3,169 | 612 | 2,601 | 612 | n/a | n/a |
| treasury / set_paused | 65 | 87 | 71 | 82 | 83 | 65 | 64 | 1,567 | 147 | 994 | 147 | n/a | n/a |
| treasury / deposit | 1,224 | 1,259 | 1,229 | 1,273 | 1,267 | 1,217 | 1,238 | 3,177 | 1,912 | 2,604 | 2,655 | n/a | n/a |
| treasury / add_member | 1,467 | 3,090 | 3,045 | 1,665 | 1,674 | 2,826 | 2,849 | 11,556 | 3,201 | 10,960 | 3,201 | n/a | n/a |
| treasury / update_member | 131 | 3,349 | 3,310 | 526 | 527 | 537 | 505 | 5,095 | 1,188 | 4,533 | 1,188 | n/a | n/a |
| treasury / create_proposal | 1,562 | 3,150 | 3,108 | 1,760 | 1,772 | 2,579 | 2,647 | 10,597 | 3,004 | 10,001 | 3,002 | n/a | n/a |
| treasury / approve_proposal | 184 | 3,378 | 3,359 | 595 | 596 | 621 | 569 | 5,586 | 1,306 | 5,018 | 1,306 | n/a | n/a |
| treasury / execute_proposal | 221 | 3,440 | 3,408 | 653 | 654 | 683 | 687 | 7,414 | 1,374 | 5,952 | 1,374 | n/a | n/a |
| treasury / remove_member | 190 | 3,353 | 3,333 | 606 | 606 | 584 | 552 | 5,808 | 1,224 | 4,790 | 1,224 | n/a | n/a |

## Program bytes

| Row | Hopper | Pinocchio | Pinocchio r2 | Pina | Pina option | Quasar release | Quasar master | Anchor 1.2.2 | Anchor 2 RC | Anchor master | Anchor next | Typhoon main | Typhoon 0.3 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| hello | 736 | 2,520 | 592 | 912 | 704 | 1,248 | 1,864 | 63,536 | 2,416 | 63,728 | 2,936 | 2,864 | 3,064 |
| counter | 3,920 | 5,336 | 3,200 | 4,256 | 3,896 | 10,568 | 7,216 | 139,192 | 8,216 | 131,248 | 8,720 | n/a | n/a |
| vault | 6,976 | 8,096 | 5,992 | 7,736 | 7,816 | 14,240 | 10,768 | 155,984 | 36,744 | 147,392 | 50,080 | n/a | n/a |
| treasury | 20,832 | 21,632 | 20,008 | 22,424 | 21,792 | 33,536 | 32,400 | 229,448 | 65,704 | 219,616 | 79,016 | n/a | n/a |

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

Raw Hopper and Pinocchio r2 log-only hello produced the same image at 105 CU and 592 bytes. Neither creates state.

The counter alternatives below change the validation or storage contract. The main grid retains the default macro path. [Measurements](select/variants.json)

| Hopper sBPF v3 counter | Initialize CU | Update CU | Program bytes | Account bytes | Rent-exempt lamports |
| --- | ---: | ---: | ---: | ---: | ---: |
| Hopper (substrate, sBPFv3) | 1,475 | 336 | 4,728 | 10 | 960,480 |
| Hopper (macro, sBPFv3) | 1,455 | 329 | 3,920 | 25 | 1,064,880 |
| Hopper (macro, sBPFv3, account walk) | 1,479 | 336 | 4,632 | 25 | 1,064,880 |
| Hopper (macro, stored seeds, sBPFv3) | 3,049 | 168 | 4,120 | 57 | 1,287,600 |
| Hopper (macro, stored seeds, any bump, sBPFv3) | 1,465 | 168 | 3,720 | 57 | 1,287,600 |
| Hopper (macro, stored seeds, any bump, quoted rent, sBPFv3) | 1,346 | 168 | 3,528 | 57 | 1,287,600 |
