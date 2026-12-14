# Call records that hold what the loader reads

December 13, 2026. [Per-peer scorecard](scorecard.md) · [This run](flows.json) · [Trials](#what-was-tried-and-dropped) · [What the peers do](#what-the-peers-do) · [Checks](CHECKS.md)

Three changes. Every check a program made before, it makes now.

1. **An account record for a call holds five fields.** The loader's record has nine: the address, the lamports, the data length, the data, the owner, a rent epoch and three flags. A call reads the first five. Signer and writable come from the instruction's account metas, which the loader checks against what the caller itself was given. Hopper wrote all nine for every account of every call. It now writes five.
2. **A call that signs for nothing leaves the seed pointer alone.** The loader reads that pointer only when the seed count is not zero. A System transfer without signers, and `cpi::invoke_unchecked`, no longer load it.
3. **An optional scalar folds like a scalar.** A small handler with one or two scalar arguments is folded into the entrypoint. `Option<u64>` was not on the list, so such a handler kept a frame of its own and paid for the call.

Seven of the 17 comparison rows got cheaper and none got dearer. Treasury deposit is 1,217 CU and ties Quasar's release branch. Hopper leads or ties 16 of 17.

| Row | Before | Now | Best peer |
| --- | ---: | ---: | --- |
| counter / initialize | 1,454 | 1,448 | 1,459, Pinocchio r2 |
| vault / initialize | 1,362 | 1,356 | 1,364, Pinocchio r2 |
| vault / deposit | 1,242 | 1,235 | 1,443, Quasar |
| treasury / init_treasury | 1,396 | 1,390 | 1,405, Pinocchio r2 |
| treasury / deposit | 1,224 | 1,217 | 1,217, Quasar release |
| treasury / add_member | 1,462 | 1,456 | 1,665, Pina |
| treasury / create_proposal | 1,544 | 1,538 | 1,760, Pina |

The other ten rows kept their compute units. One trails: the checked macro hello at 112 against a hello that only logs (105, Pinocchio r2).

| Program | Before | Now | Smallest peer |
| --- | ---: | ---: | --- |
| hello | 736 B | 736 B | 592 B, Pinocchio r2, log only |
| counter | 3,408 B | 3,360 B | 3,200 B, Pinocchio r2 |
| vault | 6,456 B | 6,352 B | 5,992 B, Pinocchio r2 |
| treasury | 18,496 B | 18,392 B | 20,008 B, Pinocchio r2 |

Account layouts and rent did not change. Before is the [run earlier the same day](../scoped-holds-2026-12-13/flows.json). All 24 peer programs were rebuilt for this run and each matched its recorded hash, compute units and layouts.

Each change on its own, from the [trial builds](#what-was-tried-and-dropped):

| Change | Rows cheaper | Sum CU | Counter B | Vault B | Treasury B |
| --- | ---: | ---: | ---: | ---: | ---: |
| Five-field records | 7 | -42 | -48 | -96 | -96 |
| Seed pointer left alone | 2 | -2 | 0 | -8 | -8 |
| Optional scalars fold | 0 | 0 | 0 | 0 | 0 |

No comparison program takes an optional argument. That change shows in the [argument forms fixture](../../bench/argument-forms/README.md): a set `Option<u64>` interval went from 75 CU to 67, against 66 for the same handler written with a tag byte and a number, and the program lost 128 bytes.

## What changed

**Records.**

- `CpiAccount` in the runtime keeps its 56 bytes and the offsets of its first five fields, asserted where it is declared. The last 16 bytes, where the loader's record has `rent_epoch`, `is_signer`, `is_writable` and `executable`, are a `MaybeUninit` that nothing writes. That is three instructions an account: a store of zero, and a load and a store that copied the flag word.
- In [Agave 4.5.0-rc.0](https://github.com/anza-xyz/agave/blob/0acf5a6d727e9b6e7c1106de106437fca00d43d1/program-runtime/src/cpi.rs), `from_sol_account_info` reads `key_addr`, `lamports_addr`, `data_addr`, `data_len` and `owner_addr` of a C record and nothing else. The loader's own mirror of the Rust record names the three flag bytes `_is_signer`, `_is_writable` and `_executable`, and the epoch `_unused`.
- The native layer's `CpiAccount` is unchanged. Its checked invoke compares a meta's flags with the record's before the call, so it reads them.

**Seeds.**

- `translate_signers` in the same file starts `if signers_seeds_len > 0`. The address is not read otherwise.
- `sol_invoke_signed_c` in the native layer takes the seed pointer as `MaybeUninit<*const u8>`. A caller with seeds wraps its pointer. A caller without passes `MaybeUninit::uninit()`, and the compiler loads nothing into that register.
- The choice is made where the caller is written. `cpi::invoke_unsigned_unchecked` is the path without seeds. `system::Transfer::invoke` reaches it through a constant, and `invoke_signed` keeps the other. Testing the length of the signer list does not work: [the compiler keeps the pointer](#what-was-tried-and-dropped).

**Arguments.**

- `#[program]` counts `Option<T>` as a scalar when `T` is one, where it decides whether a handler's arguments are small enough to fold into the entrypoint.

## What a program sees

Nothing in what it accepts or refuses.

A program that called `hopper_native::syscalls::sol_invoke_signed_c` directly passes `MaybeUninit::new(pointer)` where it passed the pointer.

Bytes 40 to 55 of each account record handed to a call hold whatever the stack held. The loader does not read them. Every compiled suite of this round that makes a call ran on Agave's own loader code, through Mollusk and LiteSVM, and [passed](CHECKS.md).

## One program grew

Of the 88 workspace programs, 58 got smaller, by 10,368 bytes between them, and 29 are byte for byte what they were. `hopper_nft_mint` grew by 1,584 bytes, from 24,304 to 25,888. It makes two Metaplex calls of seven and nine accounts through the checked invoke, which builds the records in a loop. In the new program a function of 128 instructions is gone and another is 304 longer, which is what a loop laid out once for each account looks like. The same source built without the five-field record is 24,304 bytes again. Its compute units were not measured: no suite runs it against a Metaplex program. Nothing in the source asks for the longer layout and nothing was done to stop it.

A round later the same day gave the program a compiled suite, found the cause and removed the growth: the program is 17,304 bytes. The cause was not the loop. Checks that a builder cannot fail were kept alive by the record stores between them. [Wide calls that check before they write](../checked-calls-2026-12-13/README.md)

## What was tried and dropped

Each trial is the Hopper comparison programs, built with the comparison profile and replayed by the pinned observer. [The table script](trials.py) prints this from the files. Three trials were built for the treasury alone.

| Trial | Against | Faster rows | Slower rows | Sum CU | Best row | Worst row | Counter B | Vault B | Treasury B | Decision |
| --- | --- | ---: | ---: | ---: | --- | --- | ---: | ---: | ---: | --- |
| [fold-always](trials/fold-always.json) | control | 4 | 8 | +131 | treasury update_member -10 | treasury create_proposal +88 | +0 | -88 | +1040 | reject |
| [fold-inliner](trials/fold-inliner.json) | control | 10 | 4 | -30 | treasury update_member -11 | treasury create_proposal +26 | +0 | -320 | +24 | reject |
| [fold-inliner-but-one](trials/fold-inliner-but-one.json) | control | 10 | 4 | -54 | treasury update_member -11 | treasury create_proposal +2 | +0 | -320 | -232 | reject |
| [fold-inliner-seed-local](trials/fold-inliner-seed-local.json) | control | 7 | 1 | -44 | treasury update_member -12 | treasury execute_proposal +4 | not built | not built | -88 | reject |
| [fold-inliner-seed-record](trials/fold-inliner-seed-record.json) | control | 10 | 2 | -56 | treasury update_member -12 | treasury execute_proposal +4 | +0 | -328 | -80 | reject |
| [fold-small](trials/fold-small.json) | control | 7 | 6 | -28 | treasury update_member -11 | vault initialize +1 | +0 | -144 | -304 | reject |
| [error-is-code](trials/error-is-code.json) | control | 0 | 15 | +296 | none | treasury create_proposal +59 | +624 | +752 | +1440 | reject |
| [frame-arms](trials/frame-arms.json) | control | 8 | 5 | -40 | treasury create_proposal -15 | vault initialize +5 | +56 | +144 | +152 | reject |
| [lean-records](trials/lean-records.json) | control | 7 | 0 | -42 | counter initialize -6 | none | -48 | -96 | -96 | keep |
| [cold-three](trials/cold-three.json) | lean-records | 4 | 2 | -2 | treasury init_treasury -2 | treasury approve_proposal +2 | +0 | +40 | -104 | reject |
| [cold-owner](trials/cold-owner.json) | lean-records | 2 | 1 | -3 | treasury execute_proposal -3 | treasury remove_member +1 | +0 | +0 | -336 | reject |
| [cold-short](trials/cold-short.json) | lean-records | 1 | 4 | +16 | treasury deposit -1 | treasury approve_proposal +7 | not built | not built | +16 | reject |
| [cold-readonly](trials/cold-readonly.json) | lean-records | 1 | 0 | -2 | treasury init_treasury -2 | none | not built | not built | -16 | leave |
| [cold-short-readonly](trials/cold-short-readonly.json) | lean-records | 2 | 4 | +14 | treasury init_treasury -2 | treasury create_proposal +7 | not built | not built | +24 | reject |
| [unset-seed-pointer](trials/unset-seed-pointer.json) | lean-records | 2 | 0 | -2 | vault deposit -1 | none | +0 | -8 | -8 | keep |

The target was treasury deposit, 1,224 CU against 1,217. Its accepted path runs 128 instructions of the program's own. Seven of them are the call from the entrypoint into the handler's frame and the way back.

**Folding the handler into the entrypoint.** Marked `inline(always)`, every handler in the entrypoint ([fold-always](trials/fold-always.json)) cost `create_proposal` 88 CU and deposit 1. In that build each account's pointer is read again from the loader's table after a store into an account, where the handler in its own frame reads it once. Left to the ordinary inliner ([fold-inliner](trials/fold-inliner.json)) the second reads are gone, deposit reached 1,218 and ten rows got cheaper, by up to 11. Four got dearer. With `create_proposal` kept in its own frame ([fold-inliner-but-one](trials/fold-inliner-but-one.json)) three rows were still 1 dearer and one 2.

**Why they were dearer.** The success code of the entrypoint is zero, and so is the seed count a call passes. In one block the compiler makes one zero for both, before the call, and has to keep it in a register the call preserves. Every other path through the entrypoint then moves its own result to that register and back. Reading the seed count from memory, so the two zeros are not one ([fold-inliner-seed-local](trials/fold-inliner-seed-local.json), [fold-inliner-seed-record](trials/fold-inliner-seed-record.json)), put the result back and moved a spill into deposit or into `execute_proposal`, whose refusal codes went to the stack. Folding only the small handlers ([fold-small](trials/fold-small.json)) moved the instruction pointer to another register at the top of the entrypoint, one more instruction on six rows. No form of the fold left every row where it was. The same was found for other forms [earlier the same day](../scoped-holds-2026-12-13/README.md#what-was-tried-and-dropped).

**Calling each frame with the loader's own two registers.** A handler's frame takes three values the entrypoint computes for it. Handing it the two registers the loader filled, and letting it make the count and length tests itself ([frame-arms](trials/frame-arms.json)), took 3 to 15 CU off eight rows. The two programs that already passed one reference got 3 and 5 dearer, the handlers without arguments 1, and all three programs grew.

**The error as the code the loader is handed.** If `ProgramError` were a non-zero `u64` holding the wire code, `Result<(), ProgramError>` would be one register with success as zero, and a handler that ends in a call could return the call's own result. Built ([error-is-code](trials/error-is-code.json)), fifteen rows were dearer, by up to 59 CU, none was cheaper, and the three programs grew by 624 to 1,440 bytes. A builtin error's code is `(k + 2) << 32`, too wide for the short form of a load, where the enum's tag is a small number. The disassembly was not read further. The enum stays.

**Telling the compiler which branch is rare.** Three error constructors are inlined at every use and carry no `#[cold]`. With all three marked ([cold-three](trials/cold-three.json)) deposit lost the jump at the end of its frame and two rows got dearer. Marked one at a time, the owner mismatch took 336 bytes off the treasury and cost `remove_member` 1 ([cold-owner](trials/cold-owner.json)), the short account took 1 off deposit and added 7 to `approve_proposal` ([cold-short](trials/cold-short.json)), and the read-only account took 2 off `init_treasury` and moved nothing else in the treasury ([cold-readonly](trials/cold-readonly.json)). That last one was not built for the other programs and is left for a cycle of its own.

**The seed pointer chosen by a test.** Written as "unset when the list is empty, the list's pointer otherwise", the four programs came out byte for byte the same as without it. The compiler simplifies a choice between an unset value and a pointer to the pointer, before it knows the list is empty.

## What the peers do

The comparison is against the sources the [December 10 survey](../framework-baseline-2026-12-12/refs.json) pinned. It says what those versions do and nothing about code elsewhere.

- **Pinocchio.** `solana-instruction-view` 3.0.0 builds its `CpiAccount` by writing `rent_epoch = 0` and copying the three flags as one word, with a comment that says so. Its unsigned invoke passes the pointer of an empty signer list.
- **Quasar.** The pinned checkouts write `rent_epoch: 0` in the record their call builder fills. The measured deposit stores two zeros and two flag words for its two accounts and loads the seed pointer with 8.
- **Pina** builds on Pinocchio's record. **Anchor** passes the Rust record, `AccountInfo`, through `invoke_signed`.

## Reproduce

```sh
python scripts/bench-framework-comparison.py --peer-checkout "$PINA"
python audit/call-records-2026-12-13/scorecard.py
python audit/call-records-2026-12-13/trials.py
```

`$PINA` is a checkout of pina at `7e49c7dde4b2b0d937c02507296e8bee00a1e954`.
