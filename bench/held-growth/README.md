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
- `trim` drops the room nobody used and the keeper gets its rent back.

## Results

sBPF v3, cargo-build-sbf 4.4.0 with platform-tools v1.57, Mollusk 0.15, measured 2026-12-04.
Compute units for the whole instruction. The binary is 23,208 bytes.

| Instruction | Held | Between borrows |
|---|---:|---:|
| a mark that grows the tally | 1,629 | 1,655 |
| a mark with room | 195 | 202 |
| reserve room for 16 marks, at bind | 1,571 | |
| trim 29 marks of room | 453 | |

Most of a growing mark is the System transfer that moves the rent, which
both columns pay. The 26 units between them are the second load, the second
borrow and the release. A mark with room is seven apart for the same reason
on a smaller scale.

These rows compare two ways to write one Hopper program. No other framework
was built for them.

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

Refused: a keeper that did not sign, a tally that is not writable, a wallet
that cannot cover the rent or is not writable, and a signer that does not
keep the tally.

## Reproduce

```powershell
$out = 'target/hopper/held-growth'
cargo build-sbf --manifest-path bench/held-growth/program/Cargo.toml --arch v3 --sbf-out-dir $out -- --locked
$env:HOPPER_HELD_GROWTH_ELF = "$out/hopper_held_growth_fixture.so"
cargo test -p hopper-held-growth-fixture --test cu --locked -- --nocapture
```

Without `HOPPER_HELD_GROWTH_ELF` the suite looks for the program where
`cargo build-sbf` puts it by default and skips when it is not there.
