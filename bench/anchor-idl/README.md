# Programs written with Anchor: calls into them, and their accounts read in place

A Hopper program calling two others through `declare_program!` over their
Anchor IDLs, and reading the accounts one of them keeps. All three are
compiled and run.

- `caller`: the Hopper program. It imports both IDLs, passes its own
  arguments on through the generated calls, and reads the weighbridge's
  accounts through the generated account types. Every handler returns what
  the call returned, or a number folded from the account it read.
- `gate`: a Hopper program that speaks Anchor's wire format. Eight-byte
  discriminators, Borsh arguments, decoded by hand.
- `reference`: the weighbridge, written with Anchor 1.2.0. The entrypoint,
  the dispatcher, the Borsh decoding and the account types are Anchor's
  own. It is a crate of its own with its own lockfile, outside the Hopper
  workspace.

`caller/idl/weighbridge.json` is the IDL Anchor builds for the weighbridge.
It was built with `anchor_lang_idl::build::IdlBuilder` from `anchor-lang-idl`
0.1.4, which is what `anchor idl build` runs, and is committed as it came
out.

The weighbridge answers each instruction with a number folded from the
values Anchor decoded (`reference/src/fold.rs`). The test works out the same
number from what it sent. A call that wrote one byte wrong gets a different
answer, or Anchor's `InstructionDidNotDeserialize`. The caller folds the
accounts it reads with the same file, so an account read one byte wrong
gets a different answer too.

The digest in that file is one function that is never inlined. Both
programs call it the same number of times over the same bytes, so a
difference between two columns is the reading and not the folding.

## What the calls carry

| Instruction | Arguments, as the Anchor program declares them |
|---|---|
| `weigh` | `String`, `Vec<u32>`, `Option<u32>` |
| `declare` | `Vec<u8>`, `Option<Pubkey>`, `Option<String>`, `Option<Vec<u16>>` |
| `inspect` | `Vec<Seal>`, `Pubkey`, `bool`, with `Seal { id: u64, intact: bool }` |
| `admit` | `Stop { town: String, km: u32, toll: Option<u64> }`, `Class`, `u64` |
| `adjust` | `Option<u64>`, `Option<Pubkey>`, `Option<Window>`, `bool` |

`Class` is an enum whose variants carry values, which the call does not
write. The caller passes its bytes as `hopper::cpi::Encoded`, and the call
writes the discriminator, the struct before it and the `u64` after it.
`adjust` has a longest length, so its call keeps the buffer on its own
stack. The others take a buffer the caller sizes. `inspect` takes its seals
as `&[bridge::types::Seal]`, the struct the macro generates from the IDL.

## What the accounts hold

| Account | How the Anchor program keeps it | What is in it |
|---|---|---|
| `Ledger` | `#[account]`, written with Borsh | A key, three integers, a `bool`, an enum, a struct and a `[u32; 4]` at fixed places: 88 bytes with the discriminator. Then a `String`, a struct, a `Vec<Seal>`, a `Vec<u8>`, an `Option<i64>`, an `Option<String>`, a struct that holds a string, an enum whose variants carry values, a `Vec<Stop>`, a key and a `u64`. |
| `Scale` | `#[account(zero_copy)]` | A key, a `u128`, two `u64` and a `[u8; 16]`: 80 bytes with no gaps. |
| `Dial` | `#[account(zero_copy(unsafe))]` with `#[repr(C)]` | A `u8`, a `u64`, a `bool`, a `u128`, two structs and a `u16`: 64 bytes, 26 of them padding. |

The weighbridge's `record`, `tare` and `calibrate` write them, so the bytes
in each account are the ones Anchor put there. The caller reads them
through `bridge::accounts::Ledger`, `Scale` and `Dial`. The weighbridge
reads them through its own `Account<'info, Ledger>` and `AccountLoader`.
Both fold the same fields in the same order and must give the same number.

## Results

sBPF v3, cargo-build-sbf 4.4.0 with platform-tools v1.57, Mollusk 0.15,
measured 2026-12-05. Compute units for the whole instruction. The caller is
44,880 bytes, the gate 3,824 and the weighbridge 156,432.

### Accounts

Three ledgers: one with nothing past the fixed part but counts and tags
(165 bytes), one in use (301 bytes), and one with long text and more of
everything (540 bytes).

`peek` folds four fields at fixed places.

| `peek` | Hopper, generated type | Hopper, offsets by hand | Anchor |
|---|---:|---:|---:|
| 165-byte ledger | 355 | 325 | 1,651 |
| 301-byte ledger | 355 | 325 | 3,395 |
| 540-byte ledger | 355 | 325 | 4,557 |

The Hopper rows do not move with the account, because nothing past the
four fields is touched. Anchor decodes the whole account into a struct
before the handler runs, strings and vectors included, so its row grows
with the account.

The generated type is 30 units behind the offsets written by hand. Binding
the account checks its owner, its discriminator and its length. Taking the
view checks them again, so a view taken after a CPI is still a checked one.
The row written by hand checks once.

`total` reads the last field, a `u64` that lies after every string and
vector.

| `total` | Hopper | Anchor |
|---|---:|---:|
| 165-byte ledger | 358 | 1,557 |
| 301-byte ledger | 474 | 3,301 |
| 540-byte ledger | 614 | 4,463 |

The method walks past each string and vector by its count and reads none
of them.

`audit` reads all nineteen fields.

| `audit` | Hopper, `rest()` | Hopper, a method per field | Anchor |
|---|---:|---:|---:|
| 165-byte ledger | 1,596 | 2,253 | 2,766 |
| 301-byte ledger | 3,134 | 4,088 | 5,455 |
| 540-byte ledger | 5,139 | 6,366 | 8,185 |

A method starts its walk at the end of the fixed part every time, so
reading every field that way walks the early ones many times. `rest()`
walks once and returns them all.

| Zero-copy account | Hopper | Anchor |
|---|---:|---:|
| `tally` over a `Scale` | 739 | 1,299 |
| `gauge` over a `Dial` | 559 | 1,121 |

The weighbridge takes a 72-byte account for a `Dial` and refuses one of 71
bytes. That pins the struct at the 64 bytes the generated type lays out,
padding included.

The caller refuses an account another program owns with
`IncorrectProgramId`, an account of another type with `InvalidAccountData`,
and one shorter than the fixed part with `AccountDataTooSmall`. A ledger cut
off inside its later fields still gives its fixed fields, and a method whose
walk runs out fails with `AccountDataTooSmall`.

The Anchor column is the weighbridge reading its own accounts. No second
Anchor program was built to read them from outside, and no other
framework's reader was built for these rows.

### Calls

`weigh_by_hand` in the caller writes the same bytes itself and makes the
same call.

| `weigh` | Generated call | By hand |
|---|---:|---:|
| empty plate, no loads, no limit | 2,300 | 2,279 |
| 7-byte plate, 1 load, a limit | 2,805 | 2,802 |
| 7-byte plate, 3 loads, a limit | 2,884 | 2,901 |
| 12-byte plate, 6 loads, no limit | 3,119 | 3,161 |

The generated call copies the loads in one piece. The loop written by hand
writes them one at a time, which costs more as the vector grows and nothing
when it is empty. A copy of nothing still costs a call into the runtime, so
the generated call is 21 units behind on the first row and 3 behind on the
second.

| Call | CU |
|---|---:|
| `price` into the gate, two `u64` | 1,529 |
| `label` into the gate, a 5-byte string | 1,704 |
| `inspect`, no seals | 2,451 |
| `inspect`, 4 seals | 2,921 |
| `adjust`, nothing present | 2,169 |
| `adjust`, all three present | 2,590 |

The weighbridge's share of these is Anchor's: 823 units of the 2,300 for an
empty `weigh`, 1,336 of the 2,884 with three loads. No other framework's
caller was built for these rows.

The rows into the weighbridge were lower when this table was first
published, by 1 unit for an empty `weigh` and by 305 for `inspect` with
four seals. The compiler had unrolled the digest into every handler of the
weighbridge. It is one function now, and that is the weighbridge's cost.
The caller's own share of an empty `weigh` went the other way, from 1,497
units to 1,477.

The suite also passes with all three programs built for sBPF v0.

## Run it

```sh
out=/tmp/anchor-idl
cargo build-sbf --manifest-path bench/anchor-idl/gate/Cargo.toml --arch v3 --sbf-out-dir $out -- --locked
cargo build-sbf --manifest-path bench/anchor-idl/caller/Cargo.toml --arch v3 --sbf-out-dir $out -- --locked
cargo build-sbf --manifest-path bench/anchor-idl/reference/Cargo.toml --arch v3 --sbf-out-dir $out -- --locked

HOPPER_ANCHOR_IDL_CALLER_SBF=$out/hopper_anchor_idl_caller.so \
HOPPER_ANCHOR_IDL_GATE_SBF=$out/hopper_anchor_idl_gate.so \
HOPPER_ANCHOR_IDL_WEIGHBRIDGE_SBF=$out/weighbridge.so \
  cargo test -p hopper-framework-verifier --locked --test anchor_idl_sbf -- --ignored --nocapture
```

The two gate tests need only the first two programs. Nothing here is
deployed. The weighbridge's address is a key generated for the fixture.
