# Wide calls that check before they write

December 13, 2026. [One program, ten builds](single-program.json) · [Every program, seven builds](trials.json) · [Suites before and after](suites.json) · [Devnet](#on-devnet) · [Checks](CHECKS.md)

The [call record change](../call-records-2026-12-13/README.md) of earlier the same day left one program larger than it found it. `hopper_nft_mint` grew by 1,584 bytes, and nothing measured its compute units. This round gives it a compiled suite, finds the cause and removes it. Every check a program made before, it makes now, in the same order.

| `hopper_nft_mint` | Before the record change | With it | Now |
| --- | ---: | ---: | ---: |
| Program | 24,304 B | 25,888 B | 17,304 B |
| Create metadata | 2,209 CU | 2,182 CU | 2,066 CU |
| Create master edition | 1,803 CU | 1,821 CU | 1,502 CU |

The suite puts a program that logs and returns at the Metaplex address, so each figure is the caller's work plus the same constant.

Across all 88 workspace programs, 74 are byte for byte what they were and 14 are smaller, by 15,016 bytes between them. None grew. In the compiled suites of the programs that changed, 34 compute unit figures fell, 222 are the same and none rose. The four comparison programs are among the 74, so the [scorecard](../call-records-2026-12-13/scorecard.md) stands as recorded.

| Program | Before | Now | Change |
| --- | ---: | ---: | ---: |
| `hopper_nft_mint` | 25,888 | 17,304 | -8,584 |
| `hopper_token_2022_vault` | 23,216 | 20,672 | -2,544 |
| `hopper_token_init_fixture` | 42,496 | 41,440 | -1,056 |
| `hopper_token_2022_ata` | 9,792 | 8,912 | -880 |
| `hopper_token_lab` | 74,736 | 74,128 | -608 |
| `hopper_escrow` | 41,000 | 40,680 | -320 |
| `hopper_cicada_canonical_route_fixture` | 14,376 | 14,144 | -232 |
| `hopper_stablecoin_memo_pay` | 15,216 | 15,000 | -216 |
| `hopper_token_outcomes_fixture` | 9,664 | 9,528 | -136 |
| `hopper_confidential_lab` | 40,136 | 40,024 | -112 |
| `hopper_account_changes` | 10,440 | 10,336 | -104 |
| `hopper_cicada` | 132,592 | 132,512 | -80 |
| `hopper_runtime_gate_fixture` | 36,376 | 36,304 | -72 |
| `hopper_typed_calls_client` | 19,720 | 19,648 | -72 |

| Suite | Figures | Cheaper | Sum |
| --- | ---: | ---: | ---: |
| `nft_mint_sbf` | 2 | 2 | -435 CU |
| `token_init_sbf` | 19 | 11 | -354 CU |
| `token_escrow_sbf` | 94 | 11 | -128 CU |
| `token_outcomes_sbf` | 14 | 10 | -10 CU |
| `mint_plan_sbf`, `ambient_gate_sbf`, `runtime_choice_sbf`, `lifecycle_sbf`, `typed_calls_sbf` | 125 | 0 | 0 |

## What was wrong

All of the growth was one function, `CreateMetadataAccountV3::invoke_signed`: 11,248 bytes before the record change and 12,888 after.

A checked call holds each account meta to the account passed for it. The meta has to name that account. A signer the meta asks for has to have signed, or a program address has to sign for it. A writable meta needs a writable account, and the account's borrow state has to allow the access. Then the record for the loader is written.

A builder writes its metas from the same accounts it passes. So the address test compares an account with itself, and the role flags are constants the builder just wrote. The compiler can see that and drop both, for as long as nothing has been stored through a pointer it cannot follow.

Writing a record is such a store. In the single pass it sits between one account's checks and the next account's. In the compiled program every account after the first read its meta and its account back from the stack and compared the two addresses, 14 instructions each, and tested flags whose values were fixed three lines earlier.

The builders made it worse. Rent is an optional account for both Metaplex instructions, so each builder made its call in two lengths, in two branches of one function. The compiler merged the two and read the metas back from the stack in the part they shared.

Neither is new with the five-field record. The shorter record moved the compiler's layout of that one function and the cost that was already there got bigger.

## What changed

- **A call of six accounts or more runs every check, then writes every record.** `cpi::invoke_signed` hands such a call to a second body, `invoke_signed_checks_first`. The checks and their order are the single pass's. With no store between them, the tests a builder cannot fail are gone from the compiled program. A call of five accounts or fewer compiles as it did.
- **The address test tries the pointers first** in that body. A meta written from its account carries the account's own address pointer. Only a meta whose address came from somewhere else, a stored key or a constant, is compared byte for byte.
- **The scan for one account in two writable roles compares records, not addresses.** The loader serializes a repeated account once, so on chain two slots are the same account exactly when they are the same record. This is the comparison the context checks already used. Off chain, where a test builds one record for each slot, the addresses are compared as before.
- **Each Metaplex builder makes its call in a function for each length.** `CreateMetadataAccountV3` and `CreateMasterEditionV3` encode their data once and call `call_with_rent` or `call_without_rent`. Each writes its own metas at a length the compiler knows.

Nothing in the public interface changed.

## What a program sees

Nothing in what it accepts or refuses, and nothing in the order it refuses in.

A unit test plants 21 faults in a call of five accounts and in the same call with six, one below the line and one on it, and holds the two answers equal: a meta that names another account, a missing signature, a read-only account in a writable role, an account already borrowed, one account in two writable roles, two faults at once to fix the order, and a meta whose address is a copy held somewhere else. The [compiled suite](../../bench/framework-comparison/verifier/tests/nft_mint_sbf.rs) reads the call the Metaplex stand-in receives, its program, accounts and data, and takes six refusals. It passes on the program from before the record change, on the committed one and on this one, with the same refusals on all three.

A record holds its account's address, lamports, data length, data and owner, all read from the loader's input. Writing the records after the checks leaves the same bytes in them.

## Why six

Each of these was built and measured. [The first table](single-program.json) is `hopper_nft_mint` alone.

| Build | Program | Create metadata | Create master edition |
| --- | ---: | ---: | ---: |
| Before the record change | 24,304 B | 2,209 | 1,803 |
| Committed | 25,888 B | 2,182 | 1,821 |
| One meta list with a run-time count, bounded call | 9,048 B | 2,431 | 2,023 |
| One fixed call with a run-time meta count | 12,328 B | 2,392 | 2,071 |
| Single pass as a loop without closures | 25,792 B | 2,180 | 1,820 |
| Checks first | 24,168 B | 2,189 | 1,498 |
| Checks first, one meta list for both lengths | 25,888 B | 2,201 | 1,652 |
| Checks first, builders split by length | 18,328 B | 2,069 | 1,653 |
| Checks first, pointer test | 19,624 B | 2,133 | 1,498 |
| Checks first, pointer test, builders split | 16,648 B | 2,066 | 1,502 |

The bounded call is the smallest by far and costs 249 and 202 CU more, because a count known only at run time keeps every check. That is the wrong trade for a framework default.

[The second table](trials.json) is all 88 programs against the committed ones, with the compiled suites of those that changed.

| Build | Smaller | Bytes removed | Larger | CU cheaper | CU dearer |
| --- | ---: | ---: | --- | ---: | ---: |
| Checks first for every call, byte compare out of line | 16 | 18,280 | 3, by 40 to 232 B | 30 | 10 |
| Checks first for every call | 18 | 17,480 | none | 47 | 10 |
| The same, scan by address | 11 | 14,744 | 5, by 24 to 216 B | 27 | 10 |
| The same, token transfer split by length | 15 | 15,704 | 3, by 88 to 1,512 B | 47 | 10 |
| Single pass for every call, pointer test | 11 | 8,248 | 6, by 16 to 168 B | 40 | 0 |
| The kept source with the line at zero, transfer metas written in each branch | 16 | 17,416 | 2, by 400 and 544 B | 61 | 11 |
| **Checks first from six accounts** | 14 | 15,016 | none | 34 | 0 |

Checking first for every call removed the most bytes and lowered the most figures, and cost a token transfer of four or five accounts 5 CU on ten paths: with few accounts the single pass already folds, and checking first keeps every account's pointers alive for the second pass. Keeping the single pass for every call cost nothing in compute units and grew six programs. Splitting at six does neither. The workspace's narrow calls keep the body they had and its wide calls take the new one.

The first build's compute units are from six of the nine suites. The others ran all nine.

The token transfer was also split by length, as the Metaplex builders were. It grew three programs and cost 19 to 22 CU, and was taken out. Writing its metas once in each branch grew two programs and cost 47.

## On devnet

The comparison vault and treasury of this tree were deployed to public devnet and every instruction of theirs that calls the System program was run, with [`scripts/test-vault-treasury-devnet.py`](../../scripts/test-vault-treasury-devnet.py). The two programs are the ones the [recorded run](../call-records-2026-12-13/flows.json) measured, byte for byte, read back from the cluster before and after. This is the first time the five-field record and the unset seed pointer ran on a cluster and not in a test VM.

| Transaction | Result | Devnet CU | Test VM CU |
| --- | --- | ---: | ---: |
| [Vault, initialize](https://explorer.solana.com/tx/3TT3u1DkG8uKbgcbPkjJaxCu87veJt71FKWL5qpc7gKH6Zk1RwiiMVLQdaHN6UfdXPEaUokWfRxEnAasqty8tzuG?cluster=devnet) | finalized | 1,356 | 1,356 |
| [Vault, deposit](https://explorer.solana.com/tx/2TASMfc9NCYGaZpESmtf7xETjYFvNNmDcgFPRD7REKhCtyhEX4Er1Rr6EFqdWyWKjF9aHQrfRvaxpdx2Auiyh917?cluster=devnet) | finalized | 1,235 | 1,235 |
| [Vault, deposit of nothing](https://explorer.solana.com/tx/38a9WeJ2qunncTz446ofJ4ofD5Ki9wjjBkxJoN6s9Fxqim5avojhViRgFc5bLgJtTt8WALrxc6eZemRcjMaKgPTp?cluster=devnet) | refused, `InvalidArgument` | 84 | not a comparison row |
| [Vault, withdraw](https://explorer.solana.com/tx/3RGt3TWnRemTNbCuRD9ep9PuWChPwNuREd6XAjC7vtxRHSvzh2FBMXZjumyWgt6hVaMNrCfehyvQvjj3aKX6MdyU?cluster=devnet) | finalized | 87 | 87 |
| [Vault, close](https://explorer.solana.com/tx/4sG56t4o39DrG8duC6e8Q5m9zvhCiTpdMKPfPD3Ktj4GogTFb6Hh5UWAhFvyuQxTx8inBwiFpDGQ7jvk9Y84btYr?cluster=devnet) | finalized | 120 | 120 |
| [Treasury, init_treasury](https://explorer.solana.com/tx/TREqxHP3q4cHTdKXwSqA57dfA4AAE4rqGTfrCS4e1tV6BuMeqffAc15zNNpVFJWh1ZRU9B2CbLsPL2yufCSEzmR?cluster=devnet) | finalized | 1,390 | 1,390 |
| [Treasury, deposit](https://explorer.solana.com/tx/gGskQny2WNFZJM6e5jYiMGsuze2GCJb7dvCyLbiG5jp8eZVzokJ5M7zHm49r96Pmvy7yFUP5p9Su3h9sxJJfZAR?cluster=devnet) | finalized | 1,217 | 1,217 |

Every figure the test VM gave is the cluster's figure. Each creation made one call into the System program, signed with the account's seeds, and the account came back with the space, owner and lamports the call asked for: 65 bytes and 496,975 lamports for the vault, 100 bytes and 587,100 for the treasury, the cluster's own minimum for each. Each deposit made one transfer that signs for nothing, and the lamports and the recorded total moved by the amount. The refused deposit made no call and left the vault as it was. [The receipt](devnet.json) has the program addresses, the 19 checks and the slots.

Vault `4NoiLcC681WszVKUHcHhDVZwAGcVb1NkPrWyhXNqnwsx`, treasury `BqpyQgTP6kBxXFo6ZLJAYK4w5m97xrFQrfShrQhrF69V`, source `56c8821`.

## What is left

The line at six leaves compute units on the table for narrower calls. With every width checking first, a generated typed call fell from 1,578 CU to 1,535, a transfer in the gate suite from 668 to 586, and a selected page write by 6. The same builds made the token transfer dearer on ten paths, by 5 CU in one form and 47 in another, and one lifecycle path by 4. A narrow call is not moved until a form is found that lowers those without raising any other. [The round after this one](../narrow-calls-2026-12-14/README.md) found it for the token transfer and moved every width. The builds and their figures are in [trials.json](trials.json).

## What this does not show

Running the suites on the programs from before the call record change showed a cost that round missed. 16 refusal paths of the token escrow example, all the same policy check that refuses before any call is made, cost 1 CU more since that change: 2,128 to 2,129, 1,916 to 1,917 and the like. The escrow's paths that make a call fell, a `make` from 6,923 CU to 6,877 across the two rounds. The round that changed the record ran the comparison programs and five other suites and not this one. Nothing was done about the 16.

The Metaplex compute units are against a stand-in, not Metaplex. They measure the caller. The devnet run covers System calls of two accounts. No call of six accounts or more was sent to a cluster. Three of the 14 programs that changed have no compiled suite: `hopper_token_2022_ata`, `hopper_stablecoin_memo_pay` and `hopper_account_changes`. Their sizes are measured and their compute units are not. Four more have a suite of their own beside the program, and each [ran on both sets of programs](CHECKS.md#compiled-programs): cicada with its canonical route fixture, the Token-2022 vault, the token lab and the confidential transfer lab. Every figure the last two print fell or stayed.
