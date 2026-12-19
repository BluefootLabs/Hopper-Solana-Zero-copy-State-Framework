# Hopper program measurements

## Agave 4.5 baseline for sBPF v3

The [December 18 replay](audit/upgrade-review-2026-12-18/README.md)
matched all 28 pinned programs and their accepted calls. The
[direct source ports](audit/upgrade-review-2026-12-18/scorecard.md#direct-pinocchio-ports)
use the original Pinocchio layouts. They matched or beat their own originals
on 9 of 17 CU rows and two of four ELF sizes. The tables below measure
Hopper programs written with the framework.

Measured on December 15 and 16, 2026 with Agave 4.5.0, Mollusk 0.18.1 and
`cargo-build-sbf` 4.6.0. All programs use sBPF v3 and platform-tools v1.57.
Each CU figure is one accepted call. Rent is the balance required at creation
under the [observed network rate](audit/network-2026-12-14/README.md) of
2,575 lamports per byte, including 128 bytes of overhead.

Hopper led or tied on **16 of 17 instructions** and **three of four ELF sizes**.
Counter, vault and treasury were the smallest. Pinocchio r2
had the smallest hello binary. All five accounts are the smallest
measured. They [store no header](#accounts-with-no-header-on-agave-45): the
counter is bound to its address and the other four close with one tag byte.
Member uses 82 bytes against 84 for the standard r2 fixture and
83 when both programs pack permissions. The proposal uses 137 bytes
against 148, and 138 when both programs pack the two words.

The separate [managed-layout run](audit/revision-snapshots-2026-12-17/scorecard.md)
uses a first seed that includes the layout ID. Its counter, vault and
treasury compiled to 3,128, 5,936 and 17,440 bytes. All five account sizes,
rent balances and 16 measured instruction costs matched the ordinary
programs. The [signed migration build](audit/origin-cost-2026-12-16/README.md)
adds a fifth instruction. Its 9,536-byte ELF upgraded a funded 49-byte
vault for 460 CU at the same 455,775-lamport minimum. The separate
single-account proof took 389 CU. Neither operation has a scored peer row.

The [grant](audit/managed-revision-2026-12-17/README.md) keeps both
original keys through two revisions. The six-instruction ELF was 10,320
bytes. Initialization, upgrade, read, update, settlement and final read
cost 1,415 / 463 / 442 / 478 / 477 / 417 CU. All three forms occupied
89 bytes at 558,775 lamports. This lifecycle has no peer comparison.

The [shared counter replay](audit/revision-snapshots-2026-12-17/README.md)
converted the original nine-byte counter in place. The four-instruction
upgrade program stayed at 8,096 bytes. Register, upgrade, read and
increment cost 1,402 / 444 / 439 / 548 CU. The last three each saved
7 CU over the [previous build](audit/revision-clients-2026-12-17/README.md).
The instance kept its 352,775 lamports.
Each revision adds one eight-byte record at 350,200 lamports, shared
read-only across counters. With one record, total rent ties the ten-byte
layout at 136 counters and is lower from 137. The comparison below
uses the original two-instruction program.

| Workload | Hopper bytes | Smallest peer bytes | Hopper CU | Lowest peer CU |
|---|---:|---:|---:|---:|
| Hello | 736 | 592 | 112 | 105 (log only) |
| Counter update | 3,128 | 3,200 | 320 | 330 |
| Vault deposit | 5,928 | 5,992 | 1,230 | 1,443 |
| Vault close | 5,928 | 5,992 | 104 | 254 |
| Treasury deposit | 17,416 | 19,728 | 1,214 | 1,217 |
| Member update | 17,416 | 19,728 | 113 | 505 |
| Proposal creation | 17,416 | 19,728 | 1,542 | 1,760 |
| Proposal approval | 17,416 | 19,728 | 167 | 569 |
| Proposal execution | 17,416 | 19,728 | 230 | 653 |

The smallest peer treasury uses a [local Pinocchio r2 variant](audit/member-storage-2026-12-15/README.md)
with the same one-byte permission format. Unmodified r2 uses 20,008 bytes.
With the same tag, account count and signer checks, Pinocchio r2 took
120 CU and 1,008 bytes. Both log-only entrypoints used 105 CU and 592 bytes.
[Scorecard with every r2 control](audit/header-review-2026-12-16/scorecard.md) · [This run's grid](audit/header-forms-2026-12-16/README.md#the-grid)

### Accounts with no header on Agave 4.5

The five fixture accounts no longer store a header. The counter uses
`tag0` with `bind`: its address derives from a first seed that ends in
the layout's eight fingerprint bytes, so the address proves the layout
and the account stores only the bump and the count. The vault and the
three treasury accounts declare their seeds and close with one tag byte,
the high bit and six bits of the fingerprint. Both forms load on the
exact length. `#[program]` compares every layout its contexts name when
the program builds and stops on two that one account's bytes could
satisfy.

The [decoder comparison](audit/decoder-parity-2026-12-16/README.md)
reproduced all 28 grid ELFs, ten local results and the stipend ELF.
The SDK and generated clients check retained signing bumps. Neither
the account allocation nor the instruction cost changed.

The [upgrade check](audit/layout-lock-2026-12-16/README.md) pins the
full IDs from the deployed manifest during compilation. With the lock
enabled the counter, vault and treasury emitted identical ELF bytes.
A vault rename with the same final tag still passed the on-chain checks
in Mollusk and failed the build with the lock enabled.

| Account | Nine-byte header | No header | Smallest peer |
|---|---:|---:|---:|
| Counter | 18 | 9 | 10 |
| Vault | 58 | 49 | 50 |
| Treasury | 93 | 84 | 85 |
| Member | 91 | 82 | 83 |
| Proposal, short | 146 | 137 | 138 |

The member and proposal peer cells are local r2 controls with matching
packing. The pinned r2 fixtures use 84 and 148 bytes.

| Program | ELF bytes before | ELF bytes now | CU before | CU now |
|---|---:|---:|---|---|
| Counter | 3,200 | 3,128 | 1,447 / 325 | 1,444 / 320 |
| Stored-authority counter, any bump | 3,008 | 2,952 | 1,457 / 165 | 1,454 / 161 |
| Vault | 5,960 | 5,928 | 1,355 / 1,233 / 85 / 107 | 1,352 / 1,230 / 81 / 104 |
| Treasury | 18,128 | 17,416 | 1,389 / 73 / 62 / 1,215 / 1,453 / 121 / 1,552 / 174 / 252 / 175 | 1,385 / 69 / 58 / 1,214 / 1,446 / 113 / 1,542 / 167 / 230 / 167 |

Every size and every instruction fell. The treasury columns run in the
order creation, guardian, pause, deposit, add member, update member,
create proposal, approve, execute, remove member. Hello is unchanged at
736 bytes and 112 CU.

What is given up is the stored fingerprint. A bound account carries all
64 fingerprint bits in its address. A tagged account carries six in its
last byte and relies on its exact length, its seeds and the build-time
comparison for the rest. Two tagged layouts of one length collide once
in 64, and the build stops until one takes `salt = 1`. These comparison
layouts store no revision. The canonical and quoted counter rows keep
the nine-byte header.

A separate [in-place migration probe](audit/signer-tail-2026-12-16/README.md)
kept the vault at 49 bytes and 455,775 lamports after adding a full
fingerprint and a field. The program macro probe took 1,607 CU to adopt,
273 to migrate and 1,420 for a subsequent deposit. Each access uses the
signer's key to verify the PDA. The comparison vault keeps that key
on the account and deposits in 1,230 CU. The probe measures a different
instruction set and does not replace the grid row.

The [full signed vault](audit/signer-tail-2026-12-16/README.md#full-vault-lifecycle)
keeps the four original instructions and adds an upgrade. Its ELF is
11,096 bytes. Initialize takes 3,248 CU and upgrade takes 1,913 CU.
Both fresh and migrated accounts deposited in 1,420 CU, withdrew in
272 CU and closed in 314 CU at the same 49 bytes and 455,775 lamports.
Use this option when keeping the full ID and upgrading in place justify
the additional cost.

The [stipend](bench/framework-comparison/programs/stipend/hopper/src/lib.rs)
uses `keep_bump` to sign a token transfer. The current reader checks for
a nonzero bump even if the tag is intact. This adds three CU to a draw,
including the same 105 CU for the token transfer. The earlier devnet
receipts belong to the previous binary.

| Stipend | ELF bytes | Open CU | Draw CU | Account bytes | Rent (lamports) |
|---|---:|---:|---:|---:|---:|
| Nine-byte header | 5,304 | 1,365 | 1,295 | 58 | 478,950 |
| Original headerless build on devnet | 5,272 | 1,362 | 1,290 | 50 | 458,350 |
| Headerless with bump check in Mollusk | 5,264 | 1,362 | 1,293 | 50 | 458,350 |

[Builds, grid and devnet run](audit/header-forms-2026-12-16/README.md) · [Reproduction and validation](audit/header-review-2026-12-16/README.md)

### Indexed account size on Agave 4.5

The [record ledger](audit/account-domain-2026-12-15/README.md) stores 16 full-width balances
per page. Its opt-in `fixed_header` changes the page encoding. Both
placements use the same handlers and all eight fingerprint bytes.

| Ledger page | Data bytes | Minimum lamports | One-lane ELF | Four-lane ELF |
|---|---:|---:|---:|---:|
| Standard | 144 | 700,400 | 10,952 | 11,064 |
| Fixed header | 138 | 684,950 | 10,904 | 11,016 |

Each successful call saved 1 to 3 CU. All 176 calls matched on result and
none cost more. This ledger has no matching peer fixture.

### Proposal storage on Agave 4.5

The number and amount never change after creation. A single choice of
width covers both. Creation still signs with all eight little-endian
number bytes. Approval and execution authenticate the selected form.
Both forms end with the nonzero bump. [Cut and regrowth tests](audit/seed-boundary-2026-12-16/README.md)
The [boundary replays](audit/account-tail-2026-12-15/amounts.json) include
both sides of each cutoff, failed transfers and the exact payer debit.

| Proposal | Bytes | Minimum lamports | Create CU | Approve CU | Execute CU | ELF bytes |
|---|---:|---:|---:|---:|---:|---:|
| Previous Hopper | 156 | 731,300 | 1,531 | 166 | 212 | 17,688 |
| Hopper, nine-byte header, number 0 and amount 250,000 | 146 | 705,550 | 1,552 | 174 | 252 | 18,128 |
| Hopper, nine-byte header, number 65,536 and amount 250,000 | 156 | 731,300 | 1,560 | 173 | 250 | 18,128 |
| Hopper, no header, number 0 and amount 250,000 | 137 | 682,375 | 1,542 | 167 | 230 | 17,416 |
| Pinocchio r2, standard | 148 | 710,700 | 3,108 | 3,359 | 3,408 | 20,008 |
| Pinocchio r2, paired with packed permissions | 138 | 684,950 | 3,126 | 3,360 | 3,411 | 20,336 |

The short rows apply through number 65,535 and amount 4,294,967,295.
The wide row keeps the full range, and with no header it takes 147 bytes.
With no header the proposal beats the published fixed-size fixture by
11 bytes on the measured flow, and r2 with [equivalent
packing](audit/account-tail-2026-12-15/pinocchio-pair.patch) by one.
Under the nine-byte header each of the five Hopper accounts spent eight
bytes on its fingerprint.
[Prior single-word trials](audit/account-domain-2026-12-15/README.md)

### Deployment copies on Agave 4.5

Each deployment uses compact headers and folded returns. Direct-call
programs also take short loads and shared return paths, and Hopper write
checkers are relocated on links with verified relocation records.
Thirteen images still use the folded copy.
The [method and limits](audit/gate-calls-2026-12-15/README.md) explain which
links qualify. The packing comparison uses the same source on both sides. The
table compares the nine-byte-header builds with the builds that store no
header, both packed. The three proposal operations now take 1,538, 165
and 229 CU.

| Program | Nine-byte header bytes | No header bytes | Lowest peer bytes | Nine-byte header CU | No header CU |
|---|---:|---:|---:|---|---|
| Checked hello | 384 | 384 | 240 (log only) | 112 | 112 |
| Counter | 2,752 | 2,680 | 2,760 | 1,444 / 322 | 1,441 / 317 |
| Vault | 5,400 | 5,400 | 5,520 | 1,351 / 1,230 / 84 / 105 | 1,348 / 1,227 / 80 / 102 |
| Treasury deposit | 17,432 | 16,904 | 18,920 | 1,212 | 1,211 |

Hopper leads on three deployment sizes, 16 instructions and all five
accounts. The checked r2 hello takes 119 CU in 648 bytes. The packed
counter stores 9 data bytes and 352,775 lamports. Storing the authority
with any valid nonzero bump and live rent gives a 2,552-byte program and
160 CU updates at 41 data bytes and 435,175 lamports.
[All deployment rows](audit/header-forms-2026-12-16/packed.md)

### Why the binary ranking changed

Against the five default builds Hopper has the smallest ELF on all four
workloads. Adding Pina options leaves three wins. Including Pinocchio r2
leaves two wins and one tie. The [size history](audit/binary-size-2026-12-15/sizes.md) holds the
Hopper builds fixed for that comparison. The full peer set determines
the headline result.

After the [previous binary reductions](audit/binary-size-2026-12-15/README.md),
the signed rent calculation removed another 16 bytes from counter and
vault. All 17 CU readings and five account sizes held steady. The [two-account reader](audit/counter-layout-2026-12-15/README.md)
then removed another 24 bytes and three update CU from the counter while
allowing its header to shrink by one byte. The [shared error conversion](audit/tag9-2026-12-15/README.md) saved
eight bytes on counter, vault and treasury. The [dispatcher](audit/layout-identity-2026-12-15/README.md)
saved another eight bytes on each. The [close and transfer changes](audit/vault-dispatch-2026-12-15/README.md)
then saved 120 bytes each on vault and treasury. Vault now beats
Pinocchio r2 by 32 bytes. Treasury member removal fell from 185 to 175 CU.
[Replays and rejected changes](audit/counter-size-2026-12-15/README.md)

### The 167 CU counter from 0.6.0

The [release build and its Agave 4.5 replay](audit/counter-size-2026-12-15/history.md)
have the same ELF hash. Both store the authority, accept any valid
nonzero bump and read live rent. The 0.6.0 program measured 3,160 bytes,
1,458 CU to create and 167 CU to update. The current program measures
2,952 bytes, 1,454 CU to create and 161 CU to update. At the same rent
rate the account fell from 57 bytes and 476,375 lamports to 41 bytes
and 435,175 lamports. The default hashed counter has a smaller account.

### Hello and counter variants

| Hello, sBPF v3 | Program bytes | CU |
|---|---:|---:|
| Hopper (substrate) | 592 | 105 |
| Hopper (macro) | 736 | 112 |
| Pinocchio (pina reference, rebuilt here) | 2,520 | 111 |

| PDA counter, sBPF v3 | Program bytes | Create CU | Update CU | Account bytes | Rent (lamports) |
|---|---:|---:|---:|---:|---:|
| Hopper (substrate) | 4,680 | 1,469 | 336 | 10 | 355,350 |
| Hopper (macro) | 3,128 | 1,444 | 320 | 9 | 352,775 |
| Hopper (macro, account walk) | 3,832 | 1,469 | 328 | 9 | 352,775 |
| Hopper (macro, stored seeds) | 3,424 | 3,040 | 165 | 50 | 458,350 |
| Hopper (macro, stored seeds, any bump) | 2,952 | 1,454 | 161 | 41 | 435,175 |
| Hopper (macro, stored seeds, any bump, quoted rent) | 2,776 | 1,335 | 165 | 50 | 458,350 |
| Pinocchio (pina reference, rebuilt here) | 5,336 | 1,489 | 1,719 | 10 | 355,350 |

The hashed counter and the any-bump stored-authority counter use `tag0`
and store no header. The canonical and quoted rows keep `tag9`, whose
stored-authority layout requires the exact seed tag `0x5d`. The released 0.6.0 layout keeps its 16-byte header. Changing
the layout of an existing account requires a migration.
The macro hello checks the instruction tag, account count and signature.
The raw hello and Pinocchio reference log without those checks.
The default macro counter checks the owner, the length, the address
derived from its layout's fingerprint, signer, borrow and write permissions. The 32-byte authority saves one hash
per update. A quoted balance takes eight extra instruction bytes.
The runtime rejects an underfunded new account.

[All 17 instructions and account sizes](audit/header-forms-2026-12-16/README.md#the-grid) · [Reproduce the comparison](audit/header-forms-2026-12-16/README.md#reproduce)

### Fixed account header

The [10-byte header](audit/fixed-header-2026-12-15/README.md) keeps the
eight-byte fingerprint and packs the version and epoch into a single byte.
The [nine-byte header](audit/tag9-2026-12-15/README.md) packs the counter's
discriminator into that control byte. The full eight-byte fingerprint
follows. Refusing a malformed tag costs 38 CU and a malformed fingerprint
costs 41 CU. The [seeded format](audit/seeded-tag-2026-12-15/README.md) uses exactly
`0x5d` for version one at epoch one and checks the full fingerprint at byte 1.
Existing accounts keep their selected format until migrated.

In a [same-address replay](audit/layout-identity-2026-12-15/README.md),
two programs created accounts that differed only in their fingerprints.
Each rejected the other's layout. Three 17-byte counter experiments cost
more to reject some bad inputs. The table uses the layouts with no
header, which followed the nine-byte one.

| Layout | Hopper bytes | Minimum lamports | Smallest peer bytes | Peer minimum lamports |
|---|---:|---:|---:|---:|
| Counter | 9 | 352,775 | 10 | 355,350 |
| Vault | 49 | 455,775 | 50 | 458,350 |
| Treasury | 84 | 545,900 | 85 | 548,475 |
| Member | 82 | 540,750 | 83 | 543,325 |
| Proposal, short | 137 | 682,375 | 138 | 684,950 |

The last two peer cells include local r2 controls with matching packing.
The unmodified r2 member and proposal use 84 and 148 bytes respectively.
The [full-width form](audit/account-tail-2026-12-15/nonces.json) of the
Hopper proposal used 156 bytes and 731,300 lamports under the nine-byte
header. With no header it takes 147 bytes.

[Packing the role and enabled flag](audit/member-storage-2026-12-15/README.md)
saved one byte and 2,575 lamports per member. Treasury shrank by 32 bytes.
Update, approve and execute each saved one CU. Migrating an existing
member requires rewriting the body and changing its fingerprint.

In the earlier seeded-header comparison, twelve instructions cost less than in the [prior run](audit/tag9-2026-12-15/README.md).
Treasury deposit fell from 1,217 to 1,215 CU. The vault ELF shrank by
24 bytes and treasury by 248. The later dispatcher change reduced the counter ELF by eight bytes.
Hello kept its size and instruction cost. [Replays and checks](audit/seeded-tag-2026-12-15/README.md)

## Historical results

Earlier runs below keep their original compilers, runtimes and rent schedules.

## December 14: every checked call checks before it writes

The body the round below gave to calls of six accounts or more now runs for every call, and the one call that measured worse in it, the token interface's `TransferChecked`, keeps the order it had under `cpi::invoke_signed_in_one_pass`. A `u64` through a generated typed call went from 1,578 CU to 1,515, two calls over a held account from 3,008 to 2,889, a transfer in the write gate suite from 668 to 541 and a token escrow `make` from 6,877 to 6,810. Across all 88 workspace programs 13 shrank, by 5,232 bytes between them, and none grew. In the compiled suites of the programs that changed, 84 compute unit figures fell, 169 are the same and 1 rose by 4, on a path that makes no call. The four comparison programs are byte for byte what they were, so every row below stands. [Every program and suite, the trials and the trace of the one dearer path](audit/narrow-calls-2026-12-14/README.md)

## December 13: wide calls that check before they write

A call of six accounts or more now runs every check before it writes its first record, and the two Metaplex builders make each length of their call in its own function. `hopper_nft_mint`, the one program the round below grew, went from 25,888 bytes to 17,304, and its two calls from 2,182 and 1,821 CU to 2,066 and 1,502 against a stand-in at the Metaplex address. Across all 88 workspace programs 14 shrank, by 15,016 bytes between them, and none grew. In the compiled suites of the programs that changed, 34 compute unit figures fell and none rose. The four comparison programs are byte for byte what they were, so every row below stands. On public devnet the vault and treasury gave the test VM's figure on all six rows that were sent: 1,356, 1,235, 87 and 120 CU for the vault, 1,390 and 1,217 for the treasury. [What was wrong, every build measured and the refusal tests](audit/checked-calls-2026-12-13/README.md)

## December 13: call records that hold what the loader reads

A call's account record now writes the five fields the loader reads and leaves the rent epoch and the three flags alone, and a call that signs for nothing no longer loads a seed pointer. 7 of 17 comparison rows got cheaper and none dearer, and Hopper leads or ties [16 of 17](audit/call-records-2026-12-13/scorecard.md). Treasury deposit is 1,217 CU, level with Quasar's release branch. The four checked programs are 736, 3,360, 6,352 and 18,392 bytes. The treasury is 1,616 bytes under Pinocchio r2. Counter and vault are 160 and 360 bytes over it. The one row behind is the checked hello against a hello that only logs. Across all 88 workspace programs 58 shrank, by 10,368 bytes between them, and one grew by 1,584. [What changed, every row and the trials that were dropped](audit/call-records-2026-12-13/README.md)

## December 13: holds that last the instruction, and a smaller creation

A hold the entrypoint takes is no longer given back when the handler returns or refuses, and a creation no longer carries a derivation for a target that already signs. 12 of 17 comparison rows got cheaper and none dearer, and Hopper led or tied [15 of 17](audit/scoped-holds-2026-12-13/scorecard.md). Guardian pause reached 64 CU, level with Quasar's development branch. The four checked programs were 736, 3,408, 6,456 and 18,496 bytes. The treasury became the smallest measured build of that program, 1,512 bytes under Pinocchio r2. Counter and vault were 208 and 464 bytes over Pinocchio r2. Treasury deposit trailed Quasar's release branch by 7 CU, and the checked hello trailed a hello that only logs. Across all 88 workspace programs 11 shrank, by 5,696 bytes between them, and one grew by 40 bytes and 1 CU on one path. [What changed, every row and the trials that were dropped](audit/scoped-holds-2026-12-13/README.md)

The default counter updates in 328 CU with a 25-byte account. With its seeds stored it updates in 167 CU with 57 bytes.

## December 12-13 refresh

The [per-peer compiler scorecard](audit/framework-bump-2026-12-12/scorecard.md) covers CU, program bytes, state bytes and local rent minima. Including Pinocchio r2, Hopper led or tied on 14 of 17 instructions. The four checked programs used 736, 3,920, 6,976 and 20,832 bytes. Counter and vault creation led at 1,455 and 1,363 CU. The default counter update took 329 CU against Quasar master's 330 CU. With the same packing options applied to every image, Hopper led or tied on [15 of 17](audit/framework-bump-2026-12-12/folded.md), including a tie at 64 CU on guardian pause.

The 329 CU default update used a 25-byte account with a 1,064,880 lamport minimum. Storing the seeds brought it to 168 CU and 57 bytes at 1,287,600 lamports. Those minima come from the test VM. Devnet quotes below belong to the runs that requested them. [Reproduction and acceptance checks](audit/framework-bump-2026-12-12/README.md) · [Peer refresh](audit/framework-baseline-2026-12-12/README.md)

## Earlier measurements

With `hopper pack --fold-returns`, 16 of Hopper's 17 shared instructions used 1 or 2 fewer CU at the same deployment size. All measured peers received the same optimization. The folded macro hello, default counter update, guardian pause and treasury deposit used 112, 334, 65 and 1,225 CU. The best peers used 111, 329, 64 and 1,216. The counter held 25 bytes at 1,064,880 rent-exempt lamports. The stored-seed variant updated in 169 CU with 57 bytes at 1,287,600 lamports. [December 12 deployment scorecard](audit/framework-cycle-2026-12-12/deployment-scorecard.md)

Adding `--compact-headers` saved 56 bytes on each of the 42 deployments. Hopper's hello, counter, vault and treasury measured 432, 3,656, 6,856 and 20,816 bytes. All 172 CU measurements matched the corresponding deployment with the original header table. The four exact-size ProgramData rent minima on devnet each fell by 144,200 lamports. [Paired segment and VM results](audit/framework-cycle-2026-12-12/compact-headers.json) · [Rent quotes](audit/framework-cycle-2026-12-12/compact-header-rent.json)

The [December 11 same-toolchain scorecard](audit/framework-baseline-2026-12-11/README.md)
gives CU per instruction, executable bytes, persistent account bytes and
rent-exempt lamports for hello, counter, vault and treasury. It includes
Pina 0.26.0, both measured Anchor releases, Quasar's release branch and
handwritten Pinocchio. Across releases and development branches, Hopper leads 13 of 17 instructions. Quasar master updates the counter in 330 CU and pauses the treasury as guardian in 64 CU. The refreshed scorecard includes each measured branch, the Pina options and the comparable Typhoon example. [Per-peer CU, executable size and rent](audit/framework-cycle-2026-12-11/scorecard.md)

An optional sBPF v3 deployment copy saves 288 bytes on each of the 28 peer-grid binaries. The packed Hopper hello and counter each required 741,600 fewer rent-exempt lamports on public devnet. The application counter still occupies 25 bytes. [Packaging comparison and devnet account costs](audit/sbpf-pack-2026-12-11/README.md)

Measure the complete program you intend to deploy: compute units, executable
size, account space, successful balance changes, refusals, and rollback.
Numbers below are dated fixtures, not guarantees for other applications.

Run `python scripts/bench-framework-comparison.py --check-docs` to compare the four developer guide tables with the latest local results JSON. This check also prints the expected table if a guide drifts.

## Public devnet check, December 10, 2026

The macro hello now checks its single zero selector and nonempty data with
one comparison. The program fell from 824 to 816 bytes and from 113 to
112 CU. The pinned Pinocchio program took 111 CU. The 21,208-byte treasury
completed all ten instructions on devnet, including guardian pause at 66 CU
and deposit at 1,227 CU. [ELF hashes and finalized transactions](audit/weighbridge-devnet-2026-12-10/README.md)

## Default treasury and vault, December 9, 2026

| Program ELF | Hopper before | Hopper after | Pinocchio | Pina | Quasar | Anchor v2 |
|---|---:|---:|---:|---:|---:|---:|
| Multisig treasury | 21,608 B | **21,208 B** | 21,632 B | 22,424 B | 33,536 B | 65,704 B |
| SOL vault | 7,408 B | **7,240 B** | 8,096 B | 7,736 B | 14,240 B | 36,744 B |

The Hopper rebuild and the four pinned peers use the same compiler and release flags. Treasury initialization fell from 1,429 to **1,401 CU**, below Pina's 1,419. Nine treasury instructions used fewer CU and update-member held at 132. Hopper leads eight of ten. Quasar leads on pause (65 versus Hopper's 66) and deposit (1,217 versus 1,227). The vault leads all four instructions at **1,369 / 1,245 / 91 / 126 CU** for initialize, deposit, withdraw and close. [Per-instruction results and reproduction](audit/treasury-cu-2026-12-09/README.md) · [Previous build and pinned peers](audit/treasury-size-2026-12-09/README.md)

## PDA hashing, December 9, 2026

The default counter used **1,469 CU to create and 336 CU to increment** on devnet, with a 4,024-byte executable and a 25-byte account. The canonical stored-seed counter used **3,061 CU to create at bump 250 and 171 CU to increment**, with a 4,232-byte executable and a 57-byte account. Compared with the December 8 builds below, the executables grew by 48 and 24 bytes. Canonical creation saved between 2 and 102 CU across six measured bumps. The two default vault and treasury binaries matched the December 8 builds byte for byte. [Bump sweep, peer rebuilds and finalized receipts](audit/pda-search-2026-12-09/README.md)

## Checked account writes, December 8, 2026

At commit `c1605e1` the default counter used 1,469 CU to create and 340 CU to increment in Mollusk. Its executable was 3,976 bytes. The canonical stored-seed counter used 3,131 CU to create at bump 250 and 171 CU per increment. On public devnet the same Windows-built stored-seed program used 1,483 CU to create at bump 255 and 171 CU to increment. The treasury built to 22,856 bytes. [Independent builds, peer comparisons and finalized transactions](audit/pr-verification-2026-12-08/README.md)

## Hello world and PDA counter, December 1, 2026

Hopper's own hello and counter programs, each written once on the raw tier
and once with the framework, built as sBPF v0 with one release recipe
(cargo-build-sbf 4.4.0 platform-tools v1.57) and run once per instruction in
Mollusk. The Pinocchio column is pina's hand-written program, vendored
unmodified and rebuilt and measured by the same script,
`scripts/bench-framework-comparison.py`. Every program logs one line per
instruction.

| Archived local run, 2026-12-13 (sBPF v0) | Hand-written Pinocchio | Hopper raw | Hopper framework |
|---|---:|---:|---:|
| Hello world | 111 CU, 3,160 B | 105 CU, 1,232 B | 112 CU, 1,376 B |
| PDA counter, create | 1,490 CU | 1,469 CU | 1,448 CU |
| PDA counter, update | 1,720 CU | 336 CU | 328 CU |
| PDA counter, program size | 6,520 B | 5,736 B | 4,344 B |

Five things changed since the November table, and the numbers are not
comparable with it row for row.

- The Hopper programs do the same observable work as the others. Every
  program in pina's table logs one line per counter instruction, about 100
  compute units each. The framework counter logged nothing until this run, so
  its earlier rows were lower than a like-for-like program's. It now logs, and
  its create and update rows rose by that amount.
- The raw counter is no longer a port. It was a line-for-line port of the
  Pinocchio program and cost the same. It is now written the way the raw tier
  allows: it creates the account with `CreateAccountAllowPrefund`, which
  lamports sent to the address beforehand cannot block, and checks the PDA on
  every update with one SHA-256 under the stored bump, after the owner and
  layout checks. The Pinocchio program re-derives the address through the
  syscall on every update, which is most of its 1,720.
- The entry path is shorter. The count-exact entrypoint tests the account
  count once, each instruction builds only the context it uses, and CPI
  wrappers no longer test a syscall result that is always zero. Before the
  logging change this took the framework counter from 8,608 to 7,288 bytes
  and its update from 324 to 279 compute units.
- The framework counter holds its account. The update declares the
  counter `StateMut<'info, Counter>`, so the derive validates it once, keeps
  the exclusive borrow, and the handler adds to the field in place. With
  `Account<'info, Counter>` and `get_mut()` the same program measured 382
  compute units and 7,496 bytes; held, it measured 373 and 7,392.
- Less happens around the handler. The entrypoint takes its accounts from
  the table the loader writes and walks no record, which is now the default
  build, and no longer writes a word into every account record: the length
  an account started with is recorded when a resize, a close or a CPI can
  change it. A context that creates one account reads the Rent sysvar once
  and skips the cache, and the funding account of a create goes into the
  CPI without that record. The framework counter is 328 compute units to
  update, 1,448 to create and 4,344 bytes. With `account-walk`, which
  turns the table off for a runtime that does not write it, the sBPF v3
  build is 335 to update and 4,072 bytes against 328 and 3,360. A
  program whose instructions take at most one account walks in every
  build, because its one record sits at a fixed offset.

The framework counter carries a 16-byte header, so its account is 25 bytes.
Checking that header (discriminator, version, and layout fingerprint), the
write gate, and the borrow byte that keeps a second slot from aliasing the
account are the two compute units between the two Hopper update rows.

### sBPF v3, next to the published frameworks

The [0.6.0 capture](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/v0.6.0/bench/framework-comparison/results/results.json) compared Hopper with Pina's published table at commit `d09c6f379fbf`. The current builds appear [above](#hello-and-counter-variants).

| PDA counter, sBPF v3 | Program size | Create | Update |
|---|---:|---:|---:|
| Hopper, seeds on the account, any bump, balance quoted | 2,928 B | 1,336 CU | 167 CU |
| Hopper, seeds on the account, any bump | 3,160 B | 1,458 CU | 167 CU |
| Hopper, seeds on the account, canonical bump | 3,560 B | 3,041 CU | 167 CU |
| Hopper, address hashed | 3,360 B | 1,448 CU | 328 CU |
| Hopper raw | 4,680 B | 1,469 CU | 336 CU |
| Pina 0.25.1, published | 5,384 B | 1,496 CU | 346 CU |
| Pina 0.25.1 with SIMD-0312, published | 5,056 B | 1,505 CU | 346 CU |
| Quasar, published | 12,040 B | 3,471 CU | 338 CU |
| Anchor v2 rc.4, published | 9,408 B | 3,557 CU | 640 CU |
| Pinocchio 0.12.0 by hand, published | 6,504 B | 1,489 CU | 1,719 CU |

The Hopper framework rows are one counter. Every Hopper row takes its
accounts from the table the loader writes, which is the default build. The
published rows are pina's own measurements of each framework at the
versions named, built as sBPF v3 with its toolchain.

The update is the instruction a counter runs for the rest of its life, and
it is the column [seeds stored on the account](docs/WRITING_HOPPER_PROGRAMS.md#seeds-on-the-account)
change: 167 compute units, where the next lowest row is 328. Every check
is still made. The owner, the 16-byte header with its layout fingerprint,
the borrow and the write gate are tested on that path, and the address is
proven by comparing the signer with the authority the account has stored
since creation, where the other rows hash. That account is 57 bytes where
Hopper's hashed one is 25.

Creation is where the rows promise different things. Quasar and Anchor find
the canonical bump on chain, and a Hopper layout that declares seeds
requires it unless it says otherwise: 3,041 compute units here, against
3,471 and 3,557. This benchmark's authority has a canonical bump of 250, so
the five bumps above it are each hashed and tested against the curve. An
authority whose canonical bump is 255, which is half of them, skips all of
that: [on devnet](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/devnet-evidence-2026-12-03/framework-fixtures) one created this counter for 1,508.

Pina and the hand-written Pinocchio program take whichever bump they are
given, and create for 1,496 and 1,489. The three Hopper rows that
do the same, with the same instruction data, create for less: 1,469 raw,
1,448 with the framework and a hashed address, and 1,458 with the seeds
stored. The framework rows also write the 16-byte header and pass the
write gate, and the last one writes the 32-byte seed the update then never
hashes. All three use the System instruction that lamports sent to the
address beforehand cannot block, and all three are smaller than every
published program. Told the balance by the caller, creation costs 1,336
and the program is 2,928 bytes. That row takes eight more bytes of
instruction data than the others, so read its create next to the row below
it.

The verifier checks the same post-state for every row, at the offsets each
layout puts its bump and count, and that the account `initialize` leaves
holds at least its rent-exempt minimum. Twelve compiled
[tests](bench/framework-comparison/verifier/tests/seeded_counter_sbf.rs) run
the stored-seed refusals.

### The same binaries on devnet, December 3, 2026

The seven Hopper programs in the sBPF v3 table were deployed to devnet as
they were built that day and run there. The runner refuses to deploy an ELF whose SHA-256 is not the one
`results.json` recorded, and dumps each program from the cluster before the
first transaction and after the last.

| PDA counter on devnet | Create | Update |
|---|---:|---:|
| Hopper, seeds on the account, any bump, balance quoted | 1,363 CU | 185 CU |
| Hopper, seeds on the account, any bump | 1,488 CU | 185 CU |
| Hopper, seeds on the account, canonical bump | 1,508 CU | 185 CU |
| Hopper, address hashed | 1,479 CU | 353 CU |
| Hopper raw | 1,480 CU | 338 CU |

Hello world cost 105 compute units from the raw layer and 113 through
`#[program]`. Every figure is the one Mollusk measured for that build,
except the canonical row's creation, which follows the authority: the
devnet payer's canonical bump under that program is 255, so there was
nothing to search. A version 1 transaction ran the increment for the same
185. The table above this section is from the build of December 8, whose
framework rows are lower by 13 to 14 compute units on update and nine to ten on
create.

The run also lands the refusals with real signatures. A stranger's
increment, a second creation and a bump below the canonical one are refused
by the program. A quoted balance of zero is refused by the program, and one
that is a single lamport short is accepted by the program and then refused
by the runtime, which is the guarantee the quoted row leans on. 32
transactions, 12 of them refusals
([evidence](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/devnet-evidence-2026-12-03/framework-fixtures)).
The rest of that day's round, 220 transactions across 15 programs, is in
the [round's index](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/devnet-evidence-2026-12-03).

## Canonical counter, December 7, 2026

Specializing the canonical bump check reduced the checked counter from
5,144 to 4,944 bytes. Creation at bump 250 fell from 3,158 to 3,140 CU.
The same before-and-after comparison at bumps 255, 254, 253, 252 and
248 saved 2 CU at 255 and 18 CU at each lower tested bump. Every
increment cost 181 CU. The runtime still tests every candidate above
the supplied bump. [Reproduction and devnet evidence](audit/canonical-counter-go-2026-12-07/README.md)

On Hopper's v1.57 compiler, a fresh build of Pina's Pinocchio 0.12.0
reference used 111 CU and 2,520 bytes for hello, and 1,489 / 1,719 CU
and 5,336 bytes for the counter. Its hello handler ignores the accounts
and data. Hopper's macro hello checks a discriminator, account count and
signer for 113 CU and 824 bytes. The upstream runner selects platform-tools
v1.58 and sBPF v3. [Pinned benchmark source](https://github.com/pina-rs/pina/blob/e54da905c161e366f4c0a4d164457aff6a6a4320/scripts/benchmark-frameworks.ts)

## SOL vault and multisig treasury, December 4, 2026

pina's comparison has two larger cases: a four-instruction SOL vault and a
ten-instruction multisig treasury with three kinds of derived account.
Hopper's programs for both are in
[`programs/vault/hopper`](bench/framework-comparison/programs/vault/hopper/src/lib.rs)
and
[`programs/treasury/hopper`](bench/framework-comparison/programs/treasury/hopper/src/lib.rs).
They run the same flow pina's verifier runs: the same program ids, the same
accounts in the same order with the same privileges, the same amounts and
the same instruction data, one Mollusk run per instruction. The Hopper rows
were built here on December 8 at commit `c1605e1c`, as sBPF v3 with
platform-tools v1.57. The other rows are pina's
published table at pina commit `d09c6f379fbf`, built as sBPF v3 with its
toolchain.

| SOL vault, sBPF v3 | Program size | Initialize | Deposit | Withdraw | Close |
|---|---:|---:|---:|---:|---:|
| Hopper, any bump | 7,696 B | 1,376 CU | 1,253 CU | 96 CU | 136 CU |
| Hopper, canonical bump | 8,088 B | 1,721 CU | 1,253 CU | 96 CU | 136 CU |
| Pina 0.25.1, published | 9,360 B | 1,411 CU | 1,482 CU | 304 CU | 329 CU |
| Pinocchio 0.12.0 by hand, published | 9,408 B | 1,393 CU | 2,837 CU | 1,656 CU | 1,675 CU |
| Quasar, published | 15,368 B | 2,101 CU | 1,443 CU | 285 CU | 254 CU |
| Anchor v2 rc.4, published | 39,296 B | 2,176 CU | 2,342 CU | 588 CU | 577 CU |

The vault stores the authority it was created for, so a deposit, a
withdrawal and a close compare the signer with it and hash nothing. Pina
and the Pinocchio program take whichever bump they are given at creation,
and the first Hopper row does the same. Quasar and Anchor find the
canonical bump on chain, and the second Hopper row proves it. Both Hopper
rows are smaller than every published binary in the table, 1,664 and 1,272
bytes under Pina's, and every instruction in them still checks a 16-byte
header with a layout fingerprint and passes the write gate.

| Multisig treasury, sBPF v3 | Hopper | Pina 0.25.1 | Pinocchio 0.12.0 | Quasar | Anchor v2 rc.4 |
|---|---:|---:|---:|---:|---:|
| Program size | 22,856 B | 23,400 B | 24,096 B | 35,024 B | 69,232 B |
| `init_treasury` | 1,437 CU | 1,423 | 1,437 | 1,838 | 1,937 |
| `set_guardian` | 86 CU | 275 | 1,677 | 263 | 612 |
| `set_paused` | 75 CU | 89 | 87 | 65 | 147 |
| `deposit` | 1,237 CU | 1,282 | 1,259 | 1,217 | 1,912 |
| `add_member` | 1,495 CU | 1,752 | 3,090 | 2,820 | 3,200 |
| `update_member` | 132 CU | 538 | 3,349 | 537 | 1,188 |
| `remove_member` | 209 CU | 620 | 3,353 | 584 | 1,224 |
| `create_proposal` | 1,588 CU | 1,864 | 3,150 | 2,575 | 3,002 |
| `approve_proposal` | 188 CU | 614 | 3,378 | 621 | 1,306 |
| `execute_proposal` | 228 CU | 739 | 3,440 | 683 | 1,374 |

Seven of the ten instructions check one or two derived addresses, and
those are the rows that move: an approval is 188 compute units where the
next row is 614, because a member and a proposal each store their treasury
and the context compares it. The binary is 22,856 bytes, the smallest in
the table, 544 bytes under Pina's and 1,240 under the Pinocchio program.
Hopper ties the Pinocchio program on `init_treasury` at 1,437 and is behind
in three cells:

- `set_paused` is 75 against Quasar's 65, ahead of the Pinocchio program's
  87 and Pina's 89. That row is the guardian call. Rebuilt under this
  toolchain and run in the same Mollusk harness, admin success is 72 on
  Hopper against 62 on Quasar and 84 on Pinocchio, guardian success is 75
  against 65 and 87, a signed stranger is refused at 70 against 68 and 79,
  an unsigned caller at 32 against 44 and 42, and a read-only treasury at
  38 against 62 (Pinocchio does not test writability before writing and
  fails in the runtime after 81). The ten compute units on the two passing
  paths are Hopper's 16-byte header with its layout fingerprint, the
  exclusive borrow byte and its release, and the exact account-count test,
  where Quasar checks a one-byte discriminator and casts without a borrow
  byte.
- `deposit` is 1,237 against Quasar's 1,217, ahead of the Pinocchio
  program's 1,259 and Pina's 1,282. Most of it is the System transfer,
  which every row pays.
- `init_treasury` is 1,437 against Pina's 1,423, tied with the Pinocchio
  program. The account is 100 bytes, and creation writes the 16-byte header
  and the stored admin before the handler writes the threshold and the
  guardian.

The three created accounts are `StateMut` fields: the context creates each
one and holds it, and the handler writes its first values in place. The
contexts that take a member or a proposal declare which treasury it
belongs to, `seeds = [MEMBER, treasury, _]`, and no handler compares a
stored seed by hand.

The Hopper treasury is 366 lines with its comments. pina's Quasar and
Anchor v2 programs for the same case are 413 and 410, its Pina program 577
and its Pinocchio program 704.

Two compiled suites run the published flows and check the stored state
after every step:
[`vault_fixture_sbf`](bench/framework-comparison/verifier/tests/vault_fixture_sbf.rs)
and
[`treasury_fixture_sbf`](bench/framework-comparison/verifier/tests/treasury_fixture_sbf.rs).
They also run what the programs refuse: another signer, a wrong owner, a
paused treasury, a second approval by the same voter, a member without the
role, a recipient the proposal does not name, a proposal over its
proposer's limit, a second execution, and creation at a bump that is not
canonical where the layout requires it. Neither program hashes for an
address after creation, so both suites also flip one bit at a time
through every stored seed byte of a vault and of a member, zero the
bump, change the owner and change the header, and require each to be
refused with every account left as it was.

```powershell
$out = 'target/hopper/cases'
cargo build-sbf --manifest-path bench/framework-comparison/programs/vault/hopper/Cargo.toml --arch v3 --sbf-out-dir $out/vault -- --locked
cargo build-sbf --manifest-path bench/framework-comparison/programs/vault/hopper/Cargo.toml --arch v3 --sbf-out-dir $out/vault-canonical --features canonical-bump -- --locked
cargo build-sbf --manifest-path bench/framework-comparison/programs/treasury/hopper/Cargo.toml --arch v3 --sbf-out-dir $out/treasury -- --locked
$env:HOPPER_VAULT_FIXTURE_SBF = "$out/vault/vault_hopper.so"
$env:HOPPER_VAULT_FIXTURE_CANONICAL_SBF = "$out/vault-canonical/vault_hopper.so"
$env:HOPPER_TREASURY_FIXTURE_SBF = "$out/treasury/treasury_hopper.so"
cargo test -p hopper-framework-verifier --test vault_fixture_sbf --test treasury_fixture_sbf --locked -- --ignored --nocapture
```

### Without the write gate

The write gate is what holds an instruction to the `strict_writes` byte
ranges its context declares. It is tested at every mutable borrow and every
change of an account's length. Neither of these two programs declares a
byte policy, so in them the gate never has one to apply, and a program like
that can be built without it:

```toml
hopper = { version = "0.6", features = ["proc-macros", "unguarded-raw-surfaces"] }
```

A context that declares `strict_writes` does not compile with the feature
on, so it cannot switch a declared policy off. A `lamports(..)` list keeps
working. The header, the layout fingerprint, the borrow hold and every
other check are the same as in the tables above.

| sBPF v3, no write gate | Program size | Initialize | Deposit | Withdraw | Close |
|---|---:|---:|---:|---:|---:|
| Hopper SOL vault, any bump | 7,368 B | 1,376 CU | 1,253 CU | 96 CU | 126 CU |

| Multisig treasury, sBPF v3 | Hopper, no write gate | Hopper |
|---|---:|---:|
| Program size | 22,200 B | 22,856 B |
| `init_treasury` | 1,437 CU | 1,437 |
| `set_guardian` | 86 CU | 86 |
| `set_paused` | 75 CU | 75 |
| `deposit` | 1,237 CU | 1,237 |
| `add_member` | 1,495 CU | 1,495 |
| `update_member` | 132 CU | 132 |
| `remove_member` | 199 CU | 209 |
| `create_proposal` | 1,576 CU | 1,588 |
| `approve_proposal` | 188 CU | 188 |
| `execute_proposal` | 228 CU | 228 |

The gate is 656 bytes of the default build, down from 3,216 when every
`StateMut` hold and bind-time creation tested it twice. Eight of the ten
instructions cost the same with the gate on, and `remove_member` and
`create_proposal` pay ten and twelve compute units for their close and
proposal checks. `set_paused` is 75 against Quasar's 65, `deposit` 1,237
against 1,217 and `init_treasury` 1,437 against Pina's 1,423.

```powershell
cargo build-sbf --manifest-path bench/framework-comparison/programs/vault/hopper/Cargo.toml --arch v3 --sbf-out-dir $out/vault-no-gate --features hopper/unguarded-raw-surfaces -- --locked
cargo build-sbf --manifest-path bench/framework-comparison/programs/treasury/hopper/Cargo.toml --arch v3 --sbf-out-dir $out/treasury-no-gate --features hopper/unguarded-raw-surfaces -- --locked
$env:HOPPER_VAULT_FIXTURE_SBF = "$out/vault-no-gate/vault_hopper.so"
$env:HOPPER_TREASURY_FIXTURE_SBF = "$out/treasury-no-gate/treasury_hopper.so"
cargo test -p hopper-framework-verifier --test vault_fixture_sbf --test treasury_fixture_sbf --locked runs_the_published_flow -- --ignored --nocapture
```

### Receiving SOL into a held account

Both programs take a deposit into an account the handler holds. On
December 3 the handler lent the account to the System program for the
transfer, and the hold was checked again when the call returned: same
owner, still the same layout. A System transfer can only move lamports, so
[`receive_system_transfer`](docs/WRITING_HOPPER_PROGRAMS.md#receiving-sol-into-a-held-account)
keeps the proof the context already made, and builds the two account
records without the bookkeeping a resize would need.

| Deposit, sBPF v3 | `lend_mut` and `Transfer` | `receive_system_transfer` |
|---|---:|---:|
| SOL vault | 1,317 CU, 9,656 B | 1,267 CU, 9,288 B |
| Multisig treasury | 1,301 CU, 26,912 B | 1,249 CU, 26,512 B |

The left column is the same two programs at commit `90b4b59a8e4e`, before
the method existed, and it is what this section's tables held on December
3. The right column is what the method alone bought, measured when it
landed. Every other instruction cost the same in both columns. The tables
above are a later build and carry more savings.

```powershell
git worktree add --detach ../hopper-baseline 90b4b59a8e4e4e6533070badfc4718051b921c8c
$baseline = "$PWD/target/hopper/cases/baseline"
cargo build-sbf --manifest-path ../hopper-baseline/bench/framework-comparison/programs/vault/hopper/Cargo.toml --arch v3 --sbf-out-dir $baseline/vault -- --locked
cargo build-sbf --manifest-path ../hopper-baseline/bench/framework-comparison/programs/treasury/hopper/Cargo.toml --arch v3 --sbf-out-dir $baseline/treasury -- --locked
$env:HOPPER_VAULT_BASELINE_SBF = "$baseline/vault/vault_hopper.so"
$env:HOPPER_TREASURY_BASELINE_SBF = "$baseline/treasury/treasury_hopper.so"
cargo test -p hopper-framework-verifier --test vault_fixture_sbf --test treasury_fixture_sbf --locked held_transfer_reduces -- --ignored --nocapture
```

Set the two fixture variables as in the block above. The two tests build
nothing themselves. They run both binaries and require the same resulting
accounts, a lower deposit, a binary that is no larger, and the same
refusal for a source that is short of funds, a source that holds data, a
vault another program owns and a vault with the wrong layout. The treasury
test runs the whole published flow through both.

## Hello world and PDA counter, November 27, 2026

The framework counter in this run and in the September run below logged
nothing, while the Pinocchio program logged one line per instruction. Read
the December table for a like-for-like comparison.

pina's framework-comparison fixtures, rebuilt with the current toolchain
(cargo-build-sbf 4.4.0 platform-tools v1.57, every row as sBPF v0, pina's format) and run once per instruction in
Mollusk. The Pinocchio column is pina's own hand-written fixture, rebuilt and
measured by the same script, `scripts/bench-framework-comparison.py`. A bound account validates the current layout each time it takes a new typed borrow. On this counter, rechecking the header cost 6 CU per update and 64 executable bytes on sBPF v0 relative to the October admission-only experiment.

| Archived local run, 2026-12-13 (sBPF v0) | Hand-written Pinocchio | Hopper raw | Hopper framework |
|---|---:|---:|---:|
| Hello world | 111 CU, 3,160 B | 105 CU, 1,232 B | 112 CU, 1,376 B |
| PDA counter, create | 1,490 CU | 1,469 CU | 1,448 CU |
| PDA counter, update | 1,720 CU | 336 CU | 328 CU |
| PDA counter, program size | 6,520 B | 5,736 B | 4,344 B |

The raw counter is the same program as Pinocchio's: a 10-byte account, one
account-creation CPI, and a full PDA derivation on every update. The framework
counter checks the signer, the owner, the layout, and the PDA before its
handler runs, checks the PDA with one hash from the bump stored in the
account, and keeps a 16-byte header, so its account is 25 bytes.
[Coming from Pinocchio](docs/FROM_PINOCCHIO.md) lists the checks the raw
layer makes that Pinocchio leaves out. The [full table](bench/framework-comparison/results/RESULTS.txt) adds the
sBPF v3 rows and pina's published Pina, Quasar, and Anchor v2 rows.

## Hello world and PDA counter: September 30, 2026

pina's framework-comparison fixtures, built with its release recipe and run
once per instruction in Mollusk. The Pinocchio column is pina's own
hand-written fixture, rebuilt and measured by the same script,
`scripts/bench-framework-comparison.py`.

| Program | Hand-written Pinocchio | Hopper raw | Hopper framework |
|---|---:|---:|---:|
| Hello world | 111 CU, 3,160 B | 111 CU, 1,456 B | 127 CU, 1,824 B |
| PDA counter, create | 1,490 CU | 1,514 CU | 1,471 CU |
| PDA counter, update | 1,721 CU | 1,722 CU | 325 CU |
| PDA counter, program size | 6,512 B | 6,608 B | 8,744 B |

The raw counter is the same program as Pinocchio's: a 10-byte account, one
account-creation CPI, and a full PDA derivation on every update. The framework
counter checks the signer, the owner, the layout, and the PDA before its
handler runs, checks the PDA with one hash from the bump stored in the
account, and keeps a 16-byte header, so its account is 25 bytes.
[Coming from Pinocchio](docs/FROM_PINOCCHIO.md) lists the checks the raw
layer makes that Pinocchio leaves out. Deployed to devnet on the same day,
the four Hopper programs were charged exactly these compute units in all
eight transactions ([evidence](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/devnet-evidence-2026-09-30/framework-fixtures-round12)).

## Funded token escrow: September 30, 2026

The escrow example at commit `847a0b0`, deployed fresh to devnet and driven by
the same runner as the September 28 round: 33 finalized transactions, every
touched account compared with its exact expected state, every refusal the
same as before.

| Operation | Compute units | September 28 |
|---|---:|---:|
| Create and fund an offer (two offers) | 6,868 / 6,213 | 7,455 / 7,127 |
| Take, refund the surplus, and close the accounts | 7,836 | 8,707 |
| Cancel, refund the vault, and close the accounts | 3,586 | 4,122 |

The drop comes from the account walk and the builder CPI tier the System and
token builders use now ([evidence](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/devnet-evidence-2026-09-30/escrow-round12)).

## Funded token escrow: September 26, 2026

The classic SPL Token escrow finalized 33 devnet transactions: setup, funding,
settlement, cancellation, surplus donations, and ten expected refusals. Every
transaction matched its complete expected account state. The deployed ELF
matched the locally tested artifact before and after execution.

| Operation | Compute units |
|---|---:|
| Create and fund first offer | 7,222 |
| Create and fund second offer | 7,222 |
| Take offer, refund surplus, and close accounts | 8,403 |
| Cancel, refund vault, and close accounts | 4,118 |

The v0 executable is 41,704 bytes. These fixture measurements include actual
classic-token CPIs and the example's account/mint restrictions. They do not
cover every token extension or every market design.

[Signatures, snapshots, hashes, and compiled tests](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/native-multisig-2026-09-26)
provide the evidence behind the numbers.

## SOL governance and treasury: September 26, 2026

The shared governance/treasury/native run finalized 44 transactions, including
17 expected refusals. Multisig deposit measured 1,537 CU, direct withdrawal
1,301 CU, approved payout execution 679 CU, and treasury withdrawal 551 CU.
Payout execution needs no member signature after approval; its recipient,
amount, time window, revision, and unused state are checked on chain.
These costs apply to the recorded fixture's account and approval counts.

## Named SOL vault: September 25, 2026

The 0.4.0 named-initialization vault finalized 19 devnet transactions with exact
account-state checks. Deposit measured 1,602 CU and withdrawal 240 CU. Read the
[release validation](docs/RELEASE_0_4_VALIDATION.md) for source and artifact scope.

## Reproduce and evaluate

1. Pin program source, dependencies, compiler, SBF target, and cluster features.
2. Build the actual ELF and execute it with realistic account state.
3. Check resulting balances, ownership, data, account closure, and failure rollback.
4. Record successful and rejected instruction costs separately.
5. Hash the deployed artifact and retain finalized transaction receipts.

Optional features and validation choices change cost. Lower compute alone does
not establish correct authorization, token handling, or a safe lifecycle.
Instruction fees, priority fees, and account rent are distinct costs.
