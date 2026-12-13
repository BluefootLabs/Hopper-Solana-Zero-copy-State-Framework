# Holds that last the instruction, and a smaller creation

December 13, 2026. [Per-peer scorecard](scorecard.md) · [This run](flows.json) · [Trials](#what-was-tried-and-dropped) · [What the peers do](#what-the-peers-do) · [Checks](CHECKS.md)

Three changes. Every check a program made before, it makes now.

1. **A hold lasts the instruction.** A `State` or `StateMut` field marks its account borrowed when the context binds. It also used to unmark the account when the field was dropped: at the end of the handler, and on every path that refused after a hold was taken. Nothing reads that mark again. The loader writes each account's borrow byte fresh for every invocation and copies back only lamports, data and owner, so the byte's last value is discarded whether the program succeeded or failed. A hold the entrypoint of a `profile = "tiny"` program takes for a handler now stays where it is, unless giving it back was already free.
2. **A derived address is compared where it was written.** The check that derives an address through the syscall copied all 32 bytes to a second place before comparing them.
3. **An account that already signs cannot be created at a derived address.** The creation CPI proves the address of every other account. For one that already signs it proves nothing, and each creating context carried a second copy of its seeds and a derivation to cover that case. Such an account is now refused.

Twelve of the 17 comparison rows got cheaper and none got dearer. Guardian pause is 64 CU and ties Quasar's development branch. The treasury is 18,496 bytes, 2,336 fewer, and smaller than every measured peer build of it.

| Row | Before | Now | Best peer |
| --- | ---: | ---: | --- |
| counter / initialize | 1,455 | 1,454 | 1,459, Pinocchio r2 |
| counter / increment | 329 | 328 | 330, Quasar master |
| vault / initialize | 1,363 | 1,362 | 1,364, Pinocchio r2 |
| vault / withdraw | 88 | 87 | 272, Quasar master |
| treasury / init_treasury | 1,397 | 1,396 | 1,405, Pinocchio r2 |
| treasury / set_paused | 65 | 64 | 64, Quasar master |
| treasury / add_member | 1,467 | 1,462 | 1,665, Pina |
| treasury / update_member | 131 | 126 | 505, Quasar master |
| treasury / create_proposal | 1,562 | 1,544 | 1,760, Pina |
| treasury / approve_proposal | 184 | 173 | 569, Quasar master |
| treasury / execute_proposal | 221 | 219 | 653, Pina |
| treasury / remove_member | 190 | 189 | 552, Quasar master |

The other five rows kept their compute units. Hopper leads or ties 15 of 17. Two trail: the checked macro hello at 112 against a hello that only logs (105, Pinocchio r2), and treasury deposit at 1,224 against Quasar's release branch at 1,217.

| Program | Before | Now | Smallest peer |
| --- | ---: | ---: | --- |
| hello | 736 B | 736 B | 592 B, Pinocchio r2, log only |
| counter | 3,920 B | 3,408 B | 3,200 B, Pinocchio r2 |
| vault | 6,976 B | 6,456 B | 5,992 B, Pinocchio r2 |
| treasury | 20,832 B | 18,496 B | 20,008 B, Pinocchio r2 |

Account layouts and rent did not change. Before is the [December 12 retained run](../framework-bump-2026-12-12/select/flows.json). All 24 peer programs were rebuilt for this run and each matched its recorded hash, compute units and layouts.

Each change on its own, from the [trial builds](#what-was-tried-and-dropped):

| Change | Rows cheaper | Sum CU | Counter B | Vault B | Treasury B |
| --- | ---: | ---: | ---: | ---: | ---: |
| Holds that last the instruction | 9 | -29 | -16 | -24 | -968 |
| Address compared in place | 0 | 0 | -88 | -88 | -72 |
| A signing target refused | 5 | -19 | -408 | -408 | -1,296 |

## What changed

**Holds.**

- A hold's guard can be scoped: it forgets where the account's borrow byte is, which is the state its drop already tests for, and the drop then does nothing. `release()` gives the account back whatever the scope. Lending, a held transfer and a resize park the hold through its borrow byte, and the wrapper finds that byte from the pointer the guard reads fields through: it is a fixed distance back, at the start of the account's record.
- `#[program]` gives the entrypoint of a `profile = "tiny"` program its own copy of each dispatch helper, with a bind site that says so. That entrypoint dispatches one handler and returns. `#[derive(Accounts)]` scopes each held field in that bind and in no other: `process_instruction` of the same program can be called more than once, so its sites keep holds a drop gives back, and so does a bind anyone else calls. Nothing is read when the program runs to decide it. A field declared `close`, and a held account its lamports go to, are never scoped, because the close runs after the handler and needs them free.
- `#[program]` asks for holds a drop gives back when the handler's body calls `release`, `resize` or `resize_paid_by`, or never names its context. Every path out of such a handler then restores the account, and the compiler removes the mark and the release together where nothing looks in between. Both deposit rows depend on that and kept their numbers. `#[derive(Accounts)]` does the same for a field the bind resizes (`realloc`). [Why](#what-was-tried-and-dropped).
- Only a program on chain scopes a hold. Off chain the scope is ignored, because a test may pass the same account to a second call.

**Creation.**

- `verify_program_address_checked` in the native layer derives through the syscall and compares the result in its buffer. The runtime's checked verify calls it.
- For a plain `init` with a supplied bump, `#[derive(Accounts)]` refuses a target that already signs with `InvalidSeeds`. `init_if_needed` is unchanged: it also takes an account that already holds data, so it still derives.

## What a program sees

Two things, both on chain.

A handler in a `profile = "tiny"` program that dropped a held field to free its account, and then borrowed the account another way, is refused with `AccountBorrowFailed`. It has to call `release()`. The [fixture](../../bench/scoped-holds/program/src/lib.rs) has both forms, and [its test](../../bench/scoped-holds/program/tests/holds.rs) runs them on the compiled program next to a refusal after the hold, a refused second account, a shared hold beside an exclusive one, and a close. Off chain the drop still frees the account, so a test on the compiled program is where the difference shows.

An `init` at a derived address whose target already signs is refused. Before, the address was derived and the creation went ahead when it matched. Three kinds of account can arrive signed. A keypair is not the derived address and was refused before, with the same error. An address another program signs for is not this program's either. The third is this program's own address, signed for in a call it makes to itself, and that caller does not need to sign: the instruction it calls signs the creation with the same seeds. [The permission test](../../bench/framework-comparison/verifier/tests/vault_init_permissions.rs) pins the refusal next to the 31 other combinations of payer and target flags, which match the previous build.

## Where the bytes went

Traces of the ten accepted treasury calls leave 7,040 bytes of the old program never executed. Scoped holds took out the code that gave accounts back on the way to a refusal: a store for each exclusive hold, a load, compare and store for each shared one, and the flags that said which holds existed at that point. The accepted paths lost the same stores at the end of each handler, which is the compute saving. A handler with three held accounts, `approve_proposal`, lost eleven instructions. The signing-target case took out a second staging of the seeds in each of the three creating contexts and the derivation they shared.

## What was tried and dropped

Each trial is the four Hopper comparison programs, built with the comparison profile and replayed by the pinned observer. [The table script](trials.py) prints this from the files.

| Trial | Against | Faster rows | Slower rows | Sum CU | Best row | Worst row | Counter B | Vault B | Treasury B | Decision |
| --- | --- | ---: | ---: | ---: | --- | --- | ---: | ---: | ---: | --- |
| [flag-bool](trials/flag-bool.json) | control | 6 | 9 | +321 | treasury approve_proposal -11 | vault close +81 | +528 | +2032 | +16 | reject |
| [scoped-all](trials/scoped-all.json) | control | 8 | 2 | -26 | treasury approve_proposal -11 | vault deposit +1 | -16 | -24 | -936 | reject |
| [scoped-context-close](trials/scoped-context-close.json) | control | 8 | 0 | -28 | treasury approve_proposal -11 | none | -16 | -24 | -944 | narrow |
| [scoped](trials/scoped.json) | control | 9 | 0 | -29 | treasury approve_proposal -11 | none | -16 | -24 | -968 | keep |
| [compare-in-place](trials/compare-in-place.json) | scoped | 0 | 0 | +0 | none | none | -88 | -88 | -72 | keep |
| [signer-refused](trials/signer-refused.json) | compare-in-place | 5 | 0 | -19 | treasury create_proposal -13 | none | -408 | -408 | -1296 | keep |
| [created-droppable](trials/created-droppable.json) | signer-refused | 0 | 2 | +2 | none | treasury add_member +1 | +0 | +0 | +40 | reject |
| [codes-volatile](trials/codes-volatile.json) | control | 3 | 11 | +59 | vault withdraw -2 | treasury create_proposal +14 | +368 | +728 | +1856 | reject |
| [codes-store](trials/codes-store.json) | control | 3 | 11 | +24 | counter increment -2 | treasury approve_proposal +6 | +56 | +408 | +1176 | reject |
| [codes-call](trials/codes-call.json) | control | 6 | 6 | +41 | counter increment -3 | treasury create_proposal +22 | +96 | +424 | +1496 | reject |
| [codes-call-scoped](trials/codes-call-scoped.json) | scoped | 5 | 7 | +41 | counter increment -3 | treasury create_proposal +20 | +96 | +400 | +1624 | reject |
| [frame-own](trials/frame-own.json) | scoped | 8 | 4 | -22 | treasury update_member -6 | treasury set_paused +1 | +0 | -80 | -216 | reject |
| [inline-all](trials/inline-all.json) | scoped | 4 | 1 | +7 | treasury update_member -11 | treasury add_member +30 | +0 | -24 | +88 | reject |
| [inline-and-frame](trials/inline-and-frame.json) | scoped | 7 | 6 | +3 | treasury update_member -10 | vault close +16 | +0 | +64 | -448 | reject |
| [frame-registers](trials/frame-registers.json) | scoped | 2 | 9 | +5 | treasury update_member -10 | vault initialize +5 | +32 | +144 | -400 | reject |
| [inline-wider](trials/inline-wider.json) | scoped | 2 | 5 | -10 | treasury update_member -10 | treasury init_treasury +2 | +0 | +0 | -464 | reject |
| [refusal-one-register](trials/refusal-one-register.json) | scoped | 7 | 5 | -4 | treasury add_member -4 | treasury execute_proposal +5 | +8 | +152 | -216 | reject |

**The scope as a `bool` in the wrapper.** A `bool` has spare values, and the compiler used one to tell `Ok` from `Err` in the result a bind returns. That result then stayed in memory with the context behind it. The counter update went from 329 to 378 CU.

**The scope as a word in the wrapper.** The four comparison programs came out as they do now, byte for byte. The [sweep of every program](sweep-scope-field.txt) did not: 13 of 88 grew, `hopper_account_groups_fixture` by 872 bytes. Two things were in that. A hold that is never scoped still carried the word and tested it, so the scope moved into the guard's existing state pointer. And a scoped guard was given its release back around every lend and resize and scoped again after it, a test and a store that unscoped holds paid too (`hopper_vault` 72 bytes), so the wrapper passes the byte instead. An interim build also asked the context at run time whether the entrypoint had made the bind. The entrypoint's own dispatch copy now carries the answer in its site. [Sweep before](sweep-before.txt) · [With the run-time read](sweep-entry-bit.txt) · [Sweep now](sweep.txt)

**Scoping a hold that was already free.** After those fixes one program was still larger, `hopper_held_growth_fixture` by 56 bytes, and four of its measured paths cost 1 or 2 CU more. A growing mark went from 1,515 to 1,517. Moving the run-time read into the site did not change that, and neither did finding the borrow byte from the guard's own pointer. A build with the scope switched off returned the committed program byte for byte, so the cost was the scope itself, and the disassembly shows it. A hold that is given back costs two stores, the mark and the release. Where the compiler can see the borrow check and nothing is called in between, it removes both. A hold kept to the end costs one store, the mark, and that one has to stay. Three shapes in the fixture were of the first kind:

- A field the bind resizes is held through a check in plain sight. Scoped, both bind-time rows paid one store: 375 to 376 and 1,511 to 1,512.
- A handler that grows the account only when it has to gives the hold up on one path. The mark is overwritten there and needed on the other, so the growing path paid a store, and one more instruction where an error code is loaded: 1,515 to 1,517, and 349 to 351 on a trim.
- A handler that never names its context, here an `open` whose `init` does all the work, paid one store and 40 bytes.

Each of the three now keeps holds a drop gives back. The fixture is byte for byte the program it was before this work, and the four comparison programs are byte for byte the ones in the run above. Keeping every created hold droppable was built too ([created-droppable](trials/created-droppable.json)). It fixed `open`, cost `add_member` and `create_proposal` one unit each and the treasury 40 bytes, so the rule went to the handler instead.

**One program grew.** `hopper_typed_calls_client` is 19,888 bytes against 19,848, and its held path, a read-only call and a writable call over one held account, costs 3,015 CU against 3,014. It is not a `profile = "tiny"` program and scopes nothing. What changed for it is where a parked hold finds its borrow byte: the wrapper now hands the guard the address, because a scoped guard has forgotten it. Five forms of that were built. Reading the address back out of the account view left a mark in the handler that a lend overwrites, because the compiler could not prove the two pointers equal. Working it out from the guard's own pointer gave the stores the handler made before, with two of its exits laid out differently, and that is the form kept. Letting a guard that still has its byte use its own gave the same client, whether the address was handed in or worked out only for a scoped guard, and the second of those grew `hopper_vault` by 72 bytes. Telling the compiler at the guard's creation that the byte's address is not null changed nothing. All five clients are 19,888 bytes. Taking the scoped case out of those operations gave the old client back byte for byte, and that form cannot park a scoped hold. So this one stands: 40 bytes and 1 CU on one path of one of 88 programs. The other 11 programs that changed size lost 5,696 bytes between them. [The sweep](sweep.txt)

**Scoping every hold.** Both deposits call `release()` before their transfer. With an ordinary hold every path restored the account, so the compiler dropped the mark and the release as a pair. With a scoped hold the refusing paths restore nothing, the mark stays, and each deposit cost one more unit. Hence the rule for handlers that call `release`.

**Scoping by context around a close.** Turning the scope off for a whole context that closes a held account kept `remove_member` at 190. Deciding it per field gave 189 and 24 more bytes back.

**Refusal codes off the accepted path.** The accepted path of a pause runs three instructions that only load an error code, such as `mov r1, 6` ahead of the four owner comparisons. Several checks with different codes share one exit, and the compiler loads each code before the branches that might need it. Giving each refusing branch something it cannot fold away keeps the load on that branch. Three forms were built: the code read from memory, a store to a local, and a call to an empty cold function ([patch](patches/codes-call.patch)). Each removed the loads from single-account handlers. The counter update reached 325 CU. Each also cost handlers with several accounts 6 to 22 CU and grew the treasury by more than a kilobyte, with and without scoped holds. Dropped.

**One reference for every handler with its own frame.** Creation already receives the checked input as one reference. Giving the same call to every handler that keeps its own frame ([patch](patches/frame-own.patch)) took 2 to 6 CU off eight rows, and added one to every handler the entrypoint inlines: the compiler moved the instruction pointer to another register at the top of the entrypoint. Guardian pause went back to 65. Passing the four values in the registers the entrypoint already has them in ([patch](patches/frame-registers.patch)) made the framed calls dearer instead.

**Inlining more handlers.** `set_guardian` and `update_member` keep their own frame only because of the shape of their arguments. Inlined ([patch](patches/inline-wider.patch)), they cost 7 and 10 CU less and the treasury lost 464 bytes, and pause, deposit, creation and two more rows each cost 1 or 2 more for the same reason as above. Inlining every handler that takes arguments added 30 CU to `add_member`.

**The refusal in one register.** An error reaches the cold converter in two registers, a tag and a payload. Packing it into one ([patch](patches/refusal-one-register.patch)) took 2 to 4 CU off the creating rows and added 1 to 5 to five others.

## What the peers do

The comparison is against the sources the [December 10 survey](../framework-baseline-2026-12-12/refs.json) pinned. It says what those versions do and nothing about code elsewhere.

- Pinocchio's account view restores the borrow byte in [`Drop for RefMut`](https://github.com/anza-xyz/solana-sdk/blob/8f35636d7459dc5f221a03963c21fdbe33138c4e/account-view/src/lib.rs#L594) and counts a shared borrow down in `Drop for Ref`, on every drop. Pina borrows through the same guards.
- Anchor 2 restores it in [`Drop for Slab`](https://github.com/otter-sec/anchor/blob/2cdb58ba8fd9139942ffe235ed5c5c01072138b8/lang-v2/src/accounts/slab.rs#L172).
- Quasar [reads the byte as the loader's duplicate marker](https://github.com/blueshift-gg/quasar/blob/b0de7db4cd271654a2dcf78807dd865e98e0b339/lang/src/lib.rs#L154) while it walks the accounts. We found no guard in `lang/src` that marks an account for a typed borrow.

So a peer either gives the account back on every drop or takes no mark. Hopper keeps the mark, which is what refuses a second borrow, a close or a writable CPI on a held account, and skips the release where the instruction's end makes it unreadable.

## Reproduce

From the repository root, with a clean checkout of Pina at `7e49c7dde4b2b0d937c02507296e8bee00a1e954`:

```sh
python scripts/bench-framework-comparison.py --peer-checkout "$PINA"
cp bench/framework-comparison/results/flows.json audit/scoped-holds-2026-12-13/
python audit/scoped-holds-2026-12-13/scorecard.py
python audit/scoped-holds-2026-12-13/trials.py
cargo-build-sbf --manifest-path bench/scoped-holds/program/Cargo.toml --arch v3
cargo test -p hopper-scoped-holds-fixture --test holds
```

The run used cargo-build-sbf 4.4.0 with platform-tools v1.57, sBPF v3, fat LTO, one codegen unit, optimization level 3 and overflow checks off. The Hopper verifier uses Mollusk 0.15.1 and the peer observer 0.14.0. To rebuild a trial, apply its patch to this tree and run the first command with `--out` set to a scratch directory and `--allow-regression`.
