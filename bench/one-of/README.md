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

sBPF v3, cargo-build-sbf 4.4.0 with platform-tools v1.57, Mollusk 0.15, measured 2026-12-14.
Compute units for the whole instruction. The binary is 6,496 bytes.

| What is passed | Fixed types | `OneOf` | By hand |
|---|---:|---:|---:|
| a wallet and its silo | 64 | 101 | 77 |
| the council and its loft | 100 | 153 | 117 |
| a wallet and its loft | | 116 | 82 |
| the council and its silo | | 138 | 112 |

The last two rows have no fixed column because no fixed instruction was
written for them.

The hand-written form is cheaper than the choice in every row, by 24 to 36
units. It reads one discriminator byte and jumps, and it holds nothing: the
council is loaded, tested and let go before the store is looked at. The
choice binds each account as the wrapper its variant names, so the council
stays held for the handler the way a `State` field is, and the binding
carries which variant it was.

A second variant costs what it takes to find out the account is not the
first. A wallet's loft is 15 units more than a wallet's silo through the
choice. Five of those are the loft's own extra counter, which the
hand-written form pays as well.

The fixture builds a library next to the program so its tests can reach the
instruction builders, and cargo leaves out link-time optimization for such a
crate. `#[program]` marks each handler `#[inline]`, so the handlers are
folded into the dispatcher all the same, and the build costs these rows 1 to
9 units. The same source built as a program alone
(`crate-type = ["cdylib"]`) is 6,472 bytes:

| What is passed | Fixed types | `OneOf` | By hand |
|---|---:|---:|---:|
| a wallet and its silo | 63 | 93 | 76 |
| the council and its loft | 97 | 148 | 116 |
| a wallet and its loft | | 107 | 81 |
| the council and its silo | | 135 | 111 |

There a choice costs 30 units over a fixed type when the first variant
binds, and the hand-written form is 17 to 32 units under the choice. The
fixed types and the hand-written form have each lost 13 to 18 units
since this table was first published on December 5, and the choice 1 to 6,
so the choice costs more against them than it did.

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
