# One slot, several account types

What it costs to let one account slot be more than one thing, against fixing
its type and against sorting the account out by hand.

The fixture is a granary. Grain goes into a silo or a loft, which are two
layouts: a silo counts sacks and a loft counts the deliveries as well. Each
store names its keeper. A keeper is a wallet, which approves by signing, or
the growers' council, which is an account of the program and cannot sign. It
approves by being a council with at least three seats.

- `deliver` declares both accounts as choices. `store` is `OneOf<Store>`, a
  silo or a loft held for writing. `approval` is `OneOf<Approval>`, a signer
  or a council. The context decides which variant each account is when it
  binds, and the handler matches. One instruction takes all four pairings.
- `deliver_to_silo` and `deliver_to_loft` fix the types: a wallet into a
  silo, the council into a loft. A program without a choice ships one
  instruction per pairing, so four to do what `deliver` does.
- `deliver_by_hand` declares both accounts `UncheckedAccount` and tests them
  in the handler: the signer flag, then the owner once and the discriminator
  byte to pick the layout.

## Results

sBPF v3, cargo-build-sbf 4.4.0 with platform-tools v1.57, Mollusk 0.15, measured 2026-12-05.
Compute units for the whole instruction. The binary is 7,896 bytes.

| What is passed | Fixed types | `OneOf` | By hand |
|---|---:|---:|---:|
| a wallet and its silo | 82 | 138 | 123 |
| the council and its loft | 125 | 191 | 165 |
| a wallet and its loft | | 154 | 128 |
| the council and its silo | | 175 | 160 |

The last two rows have no fixed column because no fixed instruction was
written for them.

The hand-written form is cheaper than the choice in every row, by 15 to 26
units. It reads one discriminator byte and jumps, and it holds nothing: the
council is loaded, tested and let go before the store is looked at. The
choice binds each account as the wrapper its variant names, so the council
stays held for the handler the way a `State` field is, and the binding
carries which variant it was.

A second variant costs what it takes to find out the account is not the
first. A wallet's loft is 16 units more than a wallet's silo through the
choice. Five of those are the loft's own extra counter, which the
hand-written form pays as well.

The fixed types are far ahead in this table, and most of that is the build.
The fixture builds a library next to the program so its tests can reach the
instruction builders, and cargo leaves out link-time optimization for such a
crate. Without it the two larger handlers, the one that matches on the
choices and the one that sorts the accounts by hand, are not folded into the
dispatcher. Each is called as a function, with its context written to the
stack first. The same source built as a program alone
(`crate-type = ["cdylib"]`) is 7,312 bytes:

| What is passed | Fixed types | `OneOf` | By hand |
|---|---:|---:|---:|
| a wallet and its silo | 81 | 99 | 90 |
| the council and its loft | 115 | 150 | 129 |
| a wallet and its loft | | 113 | 95 |
| the council and its silo | | 136 | 124 |

There a choice costs 18 units over a fixed type when the first variant
binds, and the hand-written form is 9 to 21 units under the choice.

What those units buy:

- One instruction where fixed types need four.
- The council's `#[check]` rule is enforced when the account binds. The
  hand-written handler has to remember it.
- The keys know a wallet signs. `DeliverKeys` takes
  `ApprovalKey::Warden(wallet)` and marks the account a signer. The builder
  for `deliver_by_hand` takes two addresses, cannot know, and leaves the
  flag off for the caller to set.
- No `UncheckedAccount` in the context.

These rows compare three ways to write one Hopper program. No other
framework was built for them.

## What the suite checks

Every instruction is built with the program's own `ix` builders and run
against the compiled program. Each form starts from the same accounts, so
what the three leave behind is compared byte for byte.

A wallet delivers to its silo and the council to its loft, three ways each,
with the same bytes after. The other two pairings go through `deliver` and
`deliver_by_hand` and match.

The keys carry the flags: a wallet variant signs, a council variant does
not, the store is writable either way.

The program decides the variant, not the caller. A loft passed under the
silo's key binds as the loft it is.

Refused, with nothing changed: a wallet that did not sign, a store another
program owns, a council passed where a store goes, a store that is not
writable, a council with two seats (with the council's own error, 6400),
and an approval that is not the keeper the store names.

The binary links no number formatting.

## Reproduce

```powershell
$out = 'target/hopper/one-of'
cargo build-sbf --manifest-path bench/one-of/program/Cargo.toml --arch v3 --sbf-out-dir $out -- --locked
$env:HOPPER_ONE_OF_ELF = "$out/hopper_one_of_fixture.so"
cargo test -p hopper-one-of-fixture --test cu --locked -- --nocapture
```

Without `HOPPER_ONE_OF_ELF` the suite looks for the program where
`cargo build-sbf` puts it by default and skips when it is not there.
