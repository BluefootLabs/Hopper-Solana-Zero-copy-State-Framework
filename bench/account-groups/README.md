# The same accounts, several times

What it costs to take a run of account groups, three typed ways, against a
field for every account and against walking the remaining accounts by hand.

The fixture is a press paying its authors. A title is two accounts. The
book is an account of the program: it names its author and counts what the
author is owed. The author's wallet is where the money goes. A run pays each
title out of the press's own account, up to a cap, and writes down what it
paid.

`Title` is an account group: the book, held for writing, and the wallet,
which has to be the one the book names. The wallet is `distinct`, so no two
titles of a run pay one wallet and no title pays the press.

- `pay` takes its titles as `Rest<Title, 6>`: however many the transaction
  brings, none to six, all bound before the handler runs and held until it
  returns.
- `pay_in_turn` takes the same accounts as `InTurn<Title, 6>`. Each title
  is bound when the handler asks for it and let go of before the next.
- `pay_three` takes exactly three, as `[Title; 3]`.
- `pay_three_flat` is the three titles spelled out, a field for each of the
  six accounts. A program without groups writes this, and writes it again
  for every number of titles it wants to pay at once.
- `pay_by_hand` declares the press and nothing else. The handler walks the
  remaining accounts two at a time and makes every test the group makes.

## Results

sBPF v3, cargo-build-sbf 4.4.0 with platform-tools v1.57, Mollusk 0.15, measured 2026-12-05.
Compute units for the whole instruction. The binary is 22,312 bytes.

| Titles | `[Title; 3]` | Six fields | `InTurn` | `Rest` | By hand |
|---:|---:|---:|---:|---:|---:|
| none | | | 126 | 170 | 123 |
| 1 | | | 243 | 327 | 235 |
| 3 | 408 | 414 | 507 | 644 | 477 |
| 6 | | | 936 | 1,151 | 885 |

The array and the six fields take three titles and no other number, so they
have one row.

The array is the cheapest way to pay three: 6 units under a field for each
account and 69 under the hand-written loop. The count is known when the
program compiles, so the compiler unrolls the loop and the titles never
leave the registers.

Taken in turn, a run is 3 units over the hand-written loop with no titles
and 8 to 51 over it with one to six. The work on a title is the same in
both. The typed form walks the wallets once before any title is bound, to
compare the ones marked `distinct`, and then binds each title. The
hand-written loop does both in one walk.

`Rest` is behind every other column. It is 47 units over the hand-written
loop with no titles and 266 over it with six. It binds every title before
the handler runs, the handler goes over them, and they are let go of when it
returns. That is three walks where the other forms make one, with the titles
kept in memory between them. What it buys is every title at once: a handler
can read the third while it writes the first, or go over them twice. A
handler that deals with one title and moves on should take them in turn.

The fixture builds a library next to the program so its tests can reach the
instruction builders, and cargo leaves out link-time optimization for such a
crate. The same source built as a program alone
(`crate-type = ["cdylib"]`) is 21,872 bytes:

| Titles | `[Title; 3]` | Six fields | `InTurn` | `Rest` | By hand |
|---:|---:|---:|---:|---:|---:|
| none | | | 126 | 170 | 123 |
| 1 | | | 243 | 317 | 235 |
| 3 | 409 | 418 | 507 | 630 | 477 |
| 6 | | | 936 | 1,131 | 885 |

There a `Rest` is 10 to 20 units cheaper with one to six titles and the same
with none. The six fields cost 4 more and the array 1 more. Taken in turn
and by hand, every row is where it was. The order of the five does not
change.

What the typed forms buy over the loop:

- The rules are written once, on the group. Every context that takes a
  `Title` makes them. The hand-written handler makes the same tests in its
  loop and has to remember each one.
- The keys know the accounts. `RunKeys` takes a `TitleKeys` for each title
  and marks the book and the wallet writable. The builder for `pay_by_hand`
  takes the press's two accounts, and the caller adds the titles and sets
  their flags.
- One instruction pays none to six. Fields take a context and an
  instruction for each count.
- No remaining accounts and no `UncheckedAccount` walk in the handler.

These rows compare five ways to write one Hopper program. No other
framework was built for them, and the press is why. The nearest type
elsewhere is Quasar's
[`AccountsArray<T, N>`](https://github.com/blueshift-gg/quasar/blob/b0de7db4cd271654a2dcf78807dd865e98e0b339/lang/src/accounts/array.rs),
on its master branch at `b0de7db4`. It takes a fixed count, and the handler
reaches its groups by shared reference: there is no `DerefMut` and no
`iter_mut`, so a book in one cannot be written through its typed fields.
Quasar's 0.2 release does not have the type.

## What the suite checks

Every instruction is built with the program's own `ix` builders and run
against the compiled program. Each form starts from the same accounts, so
what they leave behind is compared byte for byte.

A run of none, one, three and six titles is paid through `Rest`, in turn
and by hand, with the same bytes after. Three titles are paid all five ways
with the same bytes after. A cap holds a payment back and leaves the rest
owed.

The keys carry one set for each title and mark every title account
writable. `InTurn` asks for the same keys as `Rest` and builds the same
accounts. A seventh title is not something the keys hold.

Refused, with nothing changed:

- A book with no wallet after it, through `Rest`, in turn and by hand.
- A seventh title, through `Rest` and in turn, before the handler runs.
- Two titles where the array wants three.
- A book another program owns, a wallet passed as the book, a book or a
  wallet that is not writable.
- A wallet the book does not name, with the program's own error, 6500. In
  turn, the first title has been paid by then, and the refusal undoes it
  with the rest of the instruction.
- A signer the press does not name. The press's own rule still runs first.
- One wallet in two titles, in every form. The six fields refuse it with
  the error a context gives an account it would write under two names.
- A title that pays the press.
- One book in two titles of a `Rest`, which would be held twice.
- One title twice in turn. One title is held at a time there, so the
  refusal is the wallet's, which is the `distinct` one.

The binary links no number formatting.

## Reproduce

```powershell
$out = 'target/hopper/account-groups'
cargo build-sbf --manifest-path bench/account-groups/program/Cargo.toml --arch v3 --sbf-out-dir $out -- --locked
$env:HOPPER_ACCOUNT_GROUPS_ELF = "$out/hopper_account_groups_fixture.so"
cargo test -p hopper-account-groups-fixture --test cu --locked -- --nocapture
```

Without `HOPPER_ACCOUNT_GROUPS_ELF` the suite looks for the program where
`cargo build-sbf` puts it by default and skips when it is not there.
