# Every checked call checks before it writes

December 14, 2026. [Three trials and the kept build](trials.json) · [Suites before and after](suites.json) · [Checks](CHECKS.md)

The [round before](../checked-calls-2026-12-13/README.md) gave calls of six accounts or more a body that runs every check before it writes a record, and left narrower calls alone, because the same body cost a token transfer 5 CU. This round gives that body to every call and keeps the one call that measured worse in the order it had. Every check a program made before, it makes now, in the same order.

| Path | Before | Now |
| --- | ---: | ---: |
| A `u64` through a generated typed call | 1,578 CU | 1,515 CU |
| Two calls over a held account | 3,008 CU | 2,889 CU |
| A transfer in the write gate suite, case 18 | 668 CU | 541 CU |
| The same, case 22 | 1,999 CU | 1,888 CU |
| Token escrow, `make` | 6,877 CU | 6,810 CU |
| The lifecycle fixture's first path, which ends in a one-account call | 376 CU | 331 CU |

Across all 88 workspace programs, 13 got smaller, by 5,232 bytes between them, and none grew. Two more have other bytes at the same size, and 73 are byte for byte what they were. In the compiled suites of the programs that changed, 84 compute unit figures fell, 169 are the same and 1 rose, by 4. The four comparison programs are among the 73, so the [scorecard](../call-records-2026-12-13/scorecard.md) stands as recorded.

| Program | Before | Now | Change |
| --- | ---: | ---: | ---: |
| `hopper_cicada_canonical_route_fixture` | 14,144 | 12,768 | -1,376 |
| `hopper_token_lab` | 74,128 | 73,304 | -824 |
| `hopper_escrow` | 40,680 | 39,960 | -720 |
| `hopper_typed_calls_client` | 19,648 | 18,944 | -704 |
| `hopper_runtime_lifecycle_fixture` | 19,504 | 19,088 | -416 |
| `hopper_anchor_idl_caller` | 45,304 | 44,976 | -328 |
| `hopper_token_2022_ata` | 8,912 | 8,640 | -272 |
| `hopper_token_2022_vault` | 20,672 | 20,416 | -256 |
| `hopper_typed_calls_scribe` | 17,176 | 17,008 | -168 |
| `hopper_runtime_choice` | 9,352 | 9,240 | -112 |
| `hopper_cicada` | 132,512 | 132,480 | -32 |
| `hopper_runtime_gate_fixture` | 36,304 | 36,288 | -16 |
| `hopper_confidential_lab` | 40,024 | 40,016 | -8 |

| Suite | Figures | Cheaper | Sum | Dearer |
| --- | ---: | ---: | ---: | ---: |
| `token_escrow_sbf` | 94 | 47 | -773 CU | 0 |
| `ambient_gate_sbf` | 37 | 14 | -349 CU | 0 |
| `typed_calls_sbf` | 2 | 2 | -182 CU | 0 |
| `lifecycle_sbf` | 7 | 4 | -93 CU | 1, by 4 |
| `runtime_choice_sbf` | 14 | 13 | -81 CU | 0 |
| `token_init_sbf` | 19 | 4 | -14 CU | 0 |
| `nft_mint_sbf`, `token_outcomes_sbf`, `mint_plan_sbf` | 81 | 0 | 0 | 0 |

Before is the tree of the round before, with the line at six.

## What changed

- **`cpi::invoke_signed` runs every check, then writes every record, at every width.** The line at six accounts is gone. Where a caller writes its metas from the accounts it passes, the address and role tests it cannot fail are not in the compiled program, and that is now true of a call of one account as of a call of nine.
- **`cpi::invoke_signed_in_one_pass` is the other order under its own name.** It writes each account's record as soon as that account's checks pass, which is what `invoke_signed` did for narrow calls until now. The checks, their order and every refusal are the same in both.
- **The token interface's `TransferChecked` calls the one-pass entry.** It is the measured exception: with every check first that call costs 48 CU more and its program is 680 bytes larger. In the one-pass order its program is byte for byte what it was.
- **The scan for one account in two writable roles is always compiled into its caller.** Under the new body the compiler had made it a function of its own, 368 bytes that every pair of accounts then went through, and cicada grew by 584 bytes. Compiled into a caller that wrote the metas, the pairs that cannot both be writable are gone, and cicada is 32 bytes smaller than it was.

`invoke_signed_in_one_pass` is the one addition to the public interface. Nothing was removed.

## What a program sees

Nothing in what it accepts or refuses, and nothing in the order it refuses in.

The runtime's unit test plants 21 faults in a call of five accounts and in one of six, sends each through both entries, and holds the four answers equal: a meta that names another account, a missing signature, a read-only account in a writable role, an account already borrowed, one account in two writable roles, two faults at once to fix the order, and a meta whose address is a copy held somewhere else. Every compiled suite of a program that changed passes on the programs before and on the programs now.

## The figure that rose

One path of the lifecycle fixture costs 476 CU where it cost 472. It makes no call into another program.

The fixture is one function with an arm for each instruction. Two of its arms make a one-account call, and both got cheaper, by 45 and 46 CU, because the call is now compiled into them. A record needs the addresses of its account's owner and lamports, both arms compute them, and the compiler moved those two computations above the branch that picks the arm. The third arm under that branch runs them and uses neither. An instruction trace of that path on the two programs differs by exactly these four instructions:

```text
mov64 r6, r7
add64 r6, 40
mov64 r0, r7
add64 r0, 72
```

This is where the compiler put code inside the fixture's one function. The runtime has no say in it, and a program whose instructions are functions of their own has no shared branch for it to happen at. It is recorded here and nothing was done about it.

## What was tried

Each trial is against the tree of the round before. [The file](trials.json) has every program and suite.

| Build | Programs built | Smaller | Larger | CU cheaper | CU dearer |
| --- | ---: | ---: | --- | ---: | ---: |
| Every width checks first | 7 | 4 | `hopper_token_outcomes_fixture` +680 B | 33 | 11 |
| The same, `TransferChecked` in one pass | 9 | 4 | `hopper_cicada` +584 B | 33 | 1 |
| The same, the scan compiled into its caller | 14 | 8 | none | 84 | 1 |
| **Kept**, the same source, every program | 88 | 13 | none | 84 | 1 |

In the first build the token transfer cost 48 CU more on ten paths. The round before measured 5 for a differently written body of the same idea and 47 with the transfer's metas written once in each branch, so the cost is the body's and not the way the transfer writes its metas. Why this one call loses was not established. It was kept out and the difference is stated where the call is made.

## The escrow's refusal paths

The round before found 16 refusal paths of the token escrow 1 CU dearer than before the call record change. On this tree none of the escrow's 94 figures is above what it was before that change: 38 are below it and 56 are the same.

## What this does not show

The gains are measured on Hopper's own fixtures and examples, against a test VM. Nothing from this round was sent to a cluster. `hopper_token_2022_ata` and `hopper_anchor_idl_caller` changed and have no compiled suite that ran here: the first has none, and the second's needs a program this round did not build. Cicada, the Token-2022 vault, the token lab and the confidential transfer lab ran [their own suites](CHECKS.md#compiled-programs) on both sets of programs.
