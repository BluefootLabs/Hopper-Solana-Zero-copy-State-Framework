# Argument forms

What a string argument and an optional argument cost, against the code a
program would write by hand for the same bytes.

The fixture is a beacon: one account per keeper, with a name of up to 30
bytes and an interval that may be absent. Every typed instruction has a twin
that takes the raw bytes and decodes them in the handler. Both write the
same bytes to the same account, so the difference in compute units is the
difference in decoding.

- `name` takes `&str`.
- `name_bounded` takes `BoundedStr<'_, 30>`.
- `name_by_hand` takes the rest of the data as `&[u8]`. It reads the
  two-byte length, compares it with what is left and checks the UTF-8.
- `interval` takes `Option<u64>`.
- `interval_by_hand` takes a `u8` tag and a `u64` and applies the same rule:
  the tag is 0 or 1, and an absent value's bytes are zero.

On the wire a string is a little-endian `u16` byte count and then the text.
An optional value is one tag byte and then the value's bytes, present or
not. `Some(40)` is `01 28 00 00 00 00 00 00 00` and `None` is nine zeros.

## Results

sBPF v3, cargo-build-sbf 4.4.0 with platform-tools v1.57, Mollusk 0.15, measured 2026-12-13.
Compute units for the whole instruction. The binary is 8,256 bytes.

| Name | `&str` | `BoundedStr<'_, 30>` | By hand |
|---|---:|---:|---:|
| empty | 125 | 124 | 121 |
| 11 bytes | 263 | 262 | 259 |
| 9 bytes, two of the characters multi-byte | 271 | 270 | 267 |
| 30 bytes | 298 | 297 | 294 |

| Interval | `Option<u64>` | By hand |
|---|---:|---:|
| set | 67 | 66 |
| cleared | 72 | 69 |

The typed forms are a few units over the hand-written decoder: 4 for
`&str`, 3 for `BoundedStr`, 1 for a set interval and 3 for a cleared one.
A typed argument is decoded before the accounts are bound. The hand-written
handler decodes after, and the order costs a few register moves. A cleared
interval is 3 over because the hand-written handler stores the zero it has
just tested, and the typed one stores `unwrap_or(0)`.

Both interval handlers are small enough to be folded into the entrypoint,
so neither pays for a call. That was not always so. Until 2026-12-13 a
handler that took `Option<u64>` kept a frame of its own while the one that
took a tag byte and a number was folded, and the typed row read 75 against
66. The nine units were the call, not the decoding.

These rows compare two ways to write one Hopper program. No other framework
was built for them.

What keeps the typed forms that close:

- The last argument of a handler has to use every byte that is left, and
  its decoder is told so. A string there compares its count with the
  remaining length once. Decoding it and then testing for leftovers were
  two tests.
- One range test covers both a missing length prefix and a count over the
  bound.
- `BoundedStr::as_str` tells the compiler its length is at most `N`. The
  handler's own `len <= 30` and the bounds check of the copy fold away.
- An absent value is tested a word at a time. Eight bytes are one load and
  one compare.

## One context, five handlers

Every handler but `raise` takes the same context, `Tune`. Each gets its own
copy of the context's checks, and the compiler folds that copy into the
handler. With `#[instruction(N, shared_bind)]` on all five they call one
copy between them:

| | Own copy | `shared_bind` on all five |
|---|---:|---:|
| Program size | 8,256 B | 8,272 B |
| `name`, 11 bytes, `&str` | 263 CU | 306 CU |
| `name`, 11 bytes, by hand | 259 CU | 305 CU |
| `interval`, set | 67 CU | 116 CU |
| `interval`, set, by hand | 66 CU | 116 CU |

A shared copy is a function. The handler writes its context to the stack,
calls the checks and copies the bound accounts back out, and that is 43 to
50 units. In this program it no longer buys bytes either: the shared build
is 16 bytes larger, where on 2026-12-05 it was 1,216 smaller. The checks
have shrunk since, and five copies of them now weigh less than the code
that calls one. With only `name_by_hand` and `interval_by_hand` marked the
program was 8,840 bytes, 584 more than with nothing marked. Measure before
reaching for `shared_bind`.

## What the suite checks

Every instruction is built with the program's own `ix` builders and run
against the compiled program. The three name builders write the same bytes
after the discriminator, and so do the two interval builders.

Refused, for each of the three name forms: a name longer than the beacon
keeps, bytes that are not UTF-8, a count that stops inside a character, a
count past the end of the data and a byte after the string. Refused, for
both interval forms: every tag from 2 to 255, and an absent value with any
one of its eight bytes set. A present zero is stored as present. A signer
that does not keep the beacon cannot tune it, and neither can the keeper
without a signature or with the beacon read-only.

## Named refusals

The same beacon built with `check-logs` logs the name of whatever refused an
instruction: an account check, a `require!` in a handler, an argument that
did not decode. `tests/check_logs.rs` loads both builds.

| | Default | `check-logs` |
|---|---:|---:|
| Program size | 8,256 B | 10,952 B |
| `interval`, set | 67 CU | 66 CU |
| `name`, 11 bytes | 263 CU | 262 CU |
| Refused, the keeper did not sign | 30 CU | 148 CU |

What the suite reads from the log, one line per refusal:

- the keeper did not sign: `Tune.keeper failed: signer`
- the beacon was passed read-only: `Tune.beacon failed: mut`
- another program owns the account: `Tune.beacon failed: owner and layout`
- a signer that does not keep this beacon: `Tune.beacon failed: seeds`
- a beacon that is already raised: `Raise.beacon failed: init, the account already holds data`
- a name longer than 30 bytes, refused by the handler's `require!`:
  `bench/argument-forms/program/src/lib.rs:68 failed: text.len() <= NAME_MAX`
  (the path has backslashes when the program was built on Windows)
- an option tag of 2: `interval failed: argument every`
- one byte too many: `interval failed: data length`
- a discriminator no handler has: `dispatch failed: unknown instruction`
- the beacon left out of the account list: `dispatch failed: not enough accounts`

A keeper who cannot pay for the beacon gets the System program's own line,
`Transfer: insufficient lamports 1, need 1510320`, and nothing from the
beacon: a call that fails ends the transaction where it stands.

An instruction that passes logs nothing and costs no more than it does in
the default build.

```powershell
$plain = 'target/hopper/argument-forms'
$named = 'target/hopper/argument-forms-named'
cargo build-sbf --manifest-path bench/argument-forms/program/Cargo.toml --arch v3 --sbf-out-dir $plain -- --locked
cargo build-sbf --manifest-path bench/argument-forms/program/Cargo.toml --features check-logs --arch v3 --sbf-out-dir $named -- --locked
$env:HOPPER_ARGUMENT_FORMS_ELF = "$plain/hopper_argument_forms_fixture.so"
$env:HOPPER_ARGUMENT_FORMS_CHECK_LOGS_ELF = "$named/hopper_argument_forms_fixture.so"
cargo test -p hopper-argument-forms-fixture --test check_logs --locked -- --nocapture
```

## Reproduce

```powershell
$out = 'target/hopper/argument-forms'
cargo build-sbf --manifest-path bench/argument-forms/program/Cargo.toml --arch v3 --sbf-out-dir $out -- --locked
$env:HOPPER_ARGUMENT_FORMS_ELF = "$out/hopper_argument_forms_fixture.so"
cargo test -p hopper-argument-forms-fixture --test cu --locked -- --nocapture
```

Without `HOPPER_ARGUMENT_FORMS_ELF` the suite looks for the program where
`cargo build-sbf` puts it by default and skips when it is not there.

Every generated client of this program takes `name` as a string and
`interval` as a value that may be missing: `bigint | null` in TypeScript,
`int | None` in Python, `Option<u64>` in Rust, `ULong?` in Kotlin, `*uint64`
in Go and `const uint64_t *` in C.

```sh
hopper compile --emit manifest --package hopper-argument-forms-fixture --out target/beacon.manifest.json
hopper compile --emit ts "@target/beacon.manifest.json"
hopper compile --emit kt "@target/beacon.manifest.json"
```

The other targets are `kit`, `py`, `rust-client`, `go` and `c`.

The beacon's address has the constant `BEACON` among its seeds. The export
reads the constant's bytes, so the TypeScript, Kit, Kotlin and Rust clients
derive the address from the keeper, and the Python, Go and C clients print
the seeds to derive it from.
