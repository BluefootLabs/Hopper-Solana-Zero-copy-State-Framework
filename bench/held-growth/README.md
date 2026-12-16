# Held growth

What it costs to grow an account the handler is holding, against releasing
it, resizing it and loading it again.

The fixture is a tally: one account per keeper. It is a layout, a count and
a running total, followed by the marks themselves at eight bytes each. It
starts with room for none.

- `mark` holds the tally as `StateMut` for the whole instruction. When the
  marks fill the account it grows by one with `resize_paid_by`, which takes
  the rent from the keeper's wallet and keeps the hold. The new mark is
  written through `tail_as_mut`. Nothing is loaded twice.
- `mark_unheld` is the same instruction with the tally declared `Account`:
  load to read the count, release, resize, borrow to write the mark, load
  again to count it.
- `reserve` makes room ahead of time. The length is the context's own
  `realloc = Tally::space_for(room as usize)`, computed from an instruction
  argument and applied when the context binds, before the hold is taken.
  Asked for less room than the tally has, it gives the room back and the
  keeper gets the rent.
- `trim` drops the room nobody used and the keeper gets its rent back.

## Results

sBPF v3, cargo-build-sbf 4.4.0 with platform-tools v1.57, Mollusk 0.15, measured 2026-12-14.
Compute units for the whole instruction. The binary is 14,752 bytes.

| Instruction | Held | Between borrows |
|---|---:|---:|
| a mark that grows the tally | 1,505 | 1,590 |
| a mark with room | 106 | 155 |
| reserve room for 16 marks, at bind | 1,504 | |
| give back 24 marks of room, at bind | 375 | |
| trim 29 marks of room | 349 | |

Most of a growing mark is the System transfer that moves the rent, which
both columns pay. A mark with room has no transfer in it, and there the two
are 49 apart: the unheld form loads the tally twice and borrows it once
more. A growing mark is 85 apart. The rest of that is the resize. The
unheld form calls `safe_realloc_bounded`, which checks the tally and the
wallet for itself. The binding of a held account already has.

Giving room back needs no System transfer: the program owns the tally, so it
debits the tally and credits the wallet itself. That is why the two rows
that shrink cost a quarter of the rows that grow.

These rows compare two ways to write one Hopper program. No other framework
was built for them.

The fixture builds a library next to the program so its tests can reach the
instruction builders, and cargo leaves out link-time optimization for such a
crate. The same source built as a program alone (`crate-type = ["cdylib"]`)
is 14,360 bytes:

| Instruction | Held | Between borrows |
|---|---:|---:|
| a mark that grows the tally | 1,497 | 1,565 |
| a mark with room | 101 | 139 |
| reserve room for 16 marks, at bind | 1,494 | |
| give back 24 marks of room, at bind | 368 | |
| trim 29 marks of room | 338 | |

The columns were closer when this table was first published: 185 against
202 with room and 1,616 against 1,648 growing. The held handlers were
paying for two things that had nothing to do with holding. `mark` and
`trim` take the same context, so its checks were a function both called,
with the context written to the stack first. And `resize_paid_by` was a
function too, handed a pointer to the held account, which kept that account
in memory for the whole handler. Both are folded into the handler now.

Each of the two still has its own copy of the context's checks. Marked
`shared_bind` they call one copy between them. Measured on December 5, a
mark with room was 176 units that way against 122, a trim 408 against 360,
and the program 8 bytes smaller. Two handlers are too few for that trade.
[One context, several handlers](../../docs/WRITING_HOPPER_PROGRAMS.md#one-context-several-handlers)
has the rest.

Why the hold survives a resize: growing an account changes its length, not
where its bytes are. The loader leaves room behind every account for exactly
this, so the fields the handler read before the resize are the fields it
writes after it.

## What the suite checks

Every instruction is built with the program's own `ix` builders and run
against the compiled program.

Five marks grow the tally eight bytes at a time. Each time the wallet pays
exactly the rent of eight bytes and no lamports appear or disappear. The
held and the unheld instruction leave the same length, count and total and
charge the wallet the same.

Reserved room keeps what was there and adds zeros. Reserving the length the
tally already has changes nothing. Room for fewer marks than the tally holds
is refused, and so is room for 2,000 marks, which is more than one
instruction may add. Trimming returns the rent of the room dropped. Lamports
the tally holds beyond its rent stay with the tally.

Room given back through `reserve` returns its rent the same way: the wallet
gains exactly the rent of the bytes dropped, 5,000 lamports sent to the
tally on the side stay in it, and a tally that was nine lamports above its
new minimum gives back nine.

The refund is checked again under rent stored the way the public clusters
store it, at threshold 1.0. The test uses 5,080 lamports a byte, the rate
the clusters held when it was written; they read 2,575 on December 14,
2026. The compiled code has a path of its own for that threshold and the
harness default, 3,480 at 2.0, never takes it. Under a threshold no cluster has stored, 3.0, a `realloc` is
refused and a trim changes the length and moves no lamports.

Refused: a keeper that did not sign, a tally that is not writable, a wallet
that cannot cover the rent or is not writable, and a signer that does not
keep the tally.

The suite reads the binary too. The first `mark` wrote its slot as
`tail[at]`, and that one index linked about 5 KB of number formatting for a
panic message nobody sees. A test fails if the formatter's digit table is
in the program.
[What an index costs](../../docs/WRITING_HOPPER_PROGRAMS.md#what-an-index-costs)
has the rest.

## Reproduce

```powershell
$out = 'target/hopper/held-growth'
cargo build-sbf --manifest-path bench/held-growth/program/Cargo.toml --arch v3 --sbf-out-dir $out -- --locked
$env:HOPPER_HELD_GROWTH_ELF = "$out/hopper_held_growth_fixture.so"
cargo test -p hopper-held-growth-fixture --test cu --locked -- --nocapture
```

Without `HOPPER_HELD_GROWTH_ELF` the suite looks for the program where
`cargo build-sbf` puts it by default and skips when it is not there.
