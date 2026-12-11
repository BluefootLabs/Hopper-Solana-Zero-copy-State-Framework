# Calling and replacing programs written with Anchor

A Hopper caller uses two Anchor IDLs to invoke programs and read their
accounts. A fourth program takes over all thirteen instructions at the reference
program's address. Each fixture runs as a compiled SBF program.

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
- `replacement` implements all thirteen instructions in Hopper. It imports
  the selectors, the scale layout and the checked argument decoders from
  the original IDL, and reads the Borsh ledger through the view generated
  for it. It has no parser written by hand.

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

## Replaying an existing Anchor client

The reference crate's `scale_client` example uses Anchor's generated
`InstructionData` and `ToAccountMetas` implementations. It emits the program
ID, account address, signer and writable flags, and instruction bytes. The
verifier sends those instructions unchanged to each SBF program in Mollusk at
the weighbridge's address. The `scale_client.cjs` example builds the same
39 calls independently with Anchor's TypeScript 1.2.0 client. Its bytes,
program ID and account metas match the Rust client's.

The remaining six handlers read and write two forms of account. Ledger uses
variable-width Borsh fields, including a vector of stops containing strings.
Dial uses a padded C layout. The compiled differential test initializes each
account with both binaries, compares the complete accounts including spare
capacity, reads them in both directions and checks repeated initialization
and foreign ownership.

On December 10, the original Anchor client ran every instruction on both
sides of a public devnet upgrade. It then read the surviving accounts and
compared their data and return values. See the [deployment and transaction
receipts](../../audit/weighbridge-devnet-2026-12-10/README.md).

To start a port of your own, use the source checkout of the CLI:

```sh
hopper port --idl bench/anchor-idl/caller/idl/weighbridge.json --crate bench/anchor-idl/reference --out /tmp/bridge-port --local-hopper .
```

The generated crate imports the original IDL, keeps the account order and
signer/writable flags, and names the original custom error numbers. Each
handler takes the original arguments, decoded and checked. Integers, booleans,
public keys and fixed byte arrays get typed returns. Other return shapes
are named in a handler comment. Docs in the IDL become doc comments. An address the
IDL fixes for an account becomes an `address` constraint, so the stub
refuses any other account there. Seeds and relations are notes on the
field.
The handlers refuse every call until you implement the original program's
rules, account checks, output and errors. The command leaves an existing
output directory alone. Run on this IDL it writes thirteen stubs that build
for SBF as they are, 8,600 bytes.

The December 9 upgrade below measured the first seven handlers. The current fixture requires all thirteen selectors at compile time.
`declare_program!(bridge, "../caller/idl/weighbridge.json", decode { adjust, inspect, weigh, declare, calibrate, admit, record })`
generates inputs that the handlers can borrow directly. In `weigh`, for example,
the plate borrows the client's UTF-8 bytes and the loads borrow its little-endian
integers, even when the first integer is unaligned. `admit` takes its struct
with a string and its enum with payloads as generated views. `record` takes a
whole ledger the same way, and `peek`, `total` and `audit` read the stored
ledger through that view. The dial and the scale are fixed layouts.

### Generated views against parsers written by hand

The port first read the ledger and `admit` with parsers written by hand.
The generated views replaced them and lowered every row. The ELF grew from
29,640 to 32,128 bytes, so this is a trade: 2,488 bytes for the compute
below. Mollusk 0.15, sBPF v3, platform-tools v1.57, measured 2026-12-10.
The ledger rows are for ledgers of 157, 293 and 532 argument bytes, the
`admit` rows for a car, a truck and a convoy.

| Instruction | Anchor 1.2.0 | Hopper, parsers by hand | Hopper, generated views |
|---|---:|---:|---:|
| `record` | 4,528 / 6,975 / 9,063 | 1,089 / 1,912 / 2,621 | 659 / 1,415 / 2,012 |
| `peek` | 1,503 / 3,190 / 4,307 | 588 / 1,411 / 2,120 | 552 / 1,312 / 1,911 |
| `total` | 1,409 / 3,096 / 4,213 | 649 / 1,472 / 2,181 | 451 / 1,211 / 1,810 |
| `audit` | 2,593 / 5,221 / 7,907 | 1,857 / 4,001 / 6,678 | 1,626 / 3,668 / 6,204 |
| `admit`, absent toll | 1,065 / 1,092 / 1,401 | 456 / 485 / 711 | 455 / 483 / 686 |
| `admit`, zero toll | 1,133 / 1,160 / 1,469 | 522 / 551 / 777 | 521 / 549 / 752 |

`peek` and `total` grow with the ledger here, unlike the caller's rows
above, because the port keeps Anchor's behavior: the original deserializes
the whole account before any handler runs, so a ledger with one bad byte
past the field must be refused by the port too.

The view is lent to a closure and not returned. A ledger view is thirty
words, and returning it copied them: `peek` on the smallest ledger cost 671
CU returned and 552 lent.

The verifier also holds the generated decoder to Anchor's Borsh one byte
at a time. For each `record` and `calibrate` call it cuts the arguments at
every length and sets every byte to 2, 0x80 and 0xff, then runs both
programs. Of 3,991 changed inputs, 1,566 are refused by both with error 102
and the account untouched, and 2,227 are accepted by both with the same
account written. In the other 198 the original allocates for a count the
input cannot hold and runs out of memory. The port reads in place, sees the
bytes are not there, and refuses with 102.

The December 9 seven-handler Hopper ELF occupied **12,608 bytes**. The earlier five-handler
ELF was 9,800 bytes. Every successful operation in the table that the earlier
port supported now uses fewer CU. A refused second initialization rose from
206 to 209 CU. Both builds check the full discriminator, the accounts, and the wire
arguments. The seven-handler build opts into `split_account_scan = true` and
returns the original dispatcher's error 101 for an unrecognized selector.

| Original client instruction | Anchor 1.2.0 | Hopper 0.6.0 | Execution |
|---|---:|---:|---|
| Initialize the scale (`tare`) | 1,224 | 232 | Mollusk, same initial account |
| Read its totals (`tally`) | 1,159 | 710 | Local Agave ledger, before and after upgrade |
| Adjust, all options present | 1,005 | 549 | Same ledger, same eight returned bytes |
| Repeat initialization, error 2013 | 1,911 | 209 | Same ledger, same account after failure |
| Unregistered selector, error 101 | 1,386 | 23 | Same ledger, same account after failure |
| Inspect 0 / 3 / 16 seals | 896 / 1,256 / 2,647 | 436 / 707 / 1,865 | Same ledger, matching return data |
| Admit car / truck / convoy, absent toll | 1,065 / 1,092 / 1,401 | 448 / 477 / 703 | Same ledger, matching return data |
| Admit car / truck / convoy, zero toll | 1,133 / 1,160 / 1,469 | 514 / 543 / 769 | Same ledger, matching return data |
| Weigh, three client payloads | 700 / 1,054 / 1,899 | 262 / 438 / 1,021 | Same ledger, matching return data |
| Declare, all optional fields absent / all populated | 784 / 1,501 | 204 / 647 | Same ledger, matching return data |

The original Anchor program initializes the account on the ledger. Mollusk
also runs the Hopper initialization from the same starting bytes. The current
read checks the IDL's account adapter and keeps the validated borrow.
[Seven-instruction upgrade and transaction logs](../../audit/anchor-idl-inputs-upgrade-2026-12-09.json) · [Five-instruction baseline](../../audit/anchor-parsed-tail-upgrade-2026-12-09.json)

The reference fixture also builds a Rust library for its original client.
For the deploy-only comparison, build the same reference source and lockfile
in a separate directory with `crate-type = ["cdylib"]` and pass `--lto`
to both builds. The verifier runs the same client instructions with either ELF.

Both writes produce identical account data and preserve the eight spare bytes
after the scale. Each implementation reads the other's output and returns the
same eight bytes. Both refuse repeated initialization, a read-only write, a
truncated instruction, a foreign owner, insufficient rent and a read of a
blank account. The verifier checks the exact custom error and rollback for
each failure. A truncated argument takes precedence over a read-only account.
For `adjust`, the original client sends every combination of the three optional
fields with both boolean values, and the verifier compares the returned bytes.
For `inspect`, the clients send zero, three and sixteen seals. For `admit`,
they send all three enum variants with an absent toll and with a zero toll.
The `weigh` and `declare` cases exercise unaligned integers, multibyte strings,
and the difference between absent and present-but-empty optional fields.
Mollusk checks all 922 truncated argument prefixes of the 21 `inspect`, `admit`,
`weigh` and `declare` calls, invalid tags, invalid booleans, invalid UTF-8,
trailing bytes, missing accounts and extra accounts. For each of the seven
selectors it tests every partial length and a change to each of its eight bytes.
The original and ported programs must return the same code and preserve the
same account bytes on failure.

A separate replay runs a local Agave 4.4.2 validator. Anchor initializes the
scale, the upgradeable loader installs the Hopper ELF at the same address,
and the original client reads the existing scale again. The test checks the
deployed ELF, stored account, return data and transaction slots. It submits a
second initialization before and after the upgrade. Anchor's TypeScript SDK
parses both transaction logs as `ConstraintZero` (2013), with the same message
and the same account name, `scale`. The original two-instruction build used
731 CU for the read. [Original Rust client replay](../../audit/anchor-scale-upgrade-2026-12-09.json) · [Original TypeScript LTO replay](../../audit/anchor-scale-ts-lto-upgrade-2026-12-09.json) · [Three-instruction upgrade](../../audit/anchor-error-parity-upgrade-2026-12-09.json)

The other six instructions have a client pair of their own. `ledger_client`
records three ledgers, of 165, 267 and 622 bytes of call data, and reads
each back through `peek`, `total` and `audit`. It calibrates two dials and
reads each through `gauge`. Anchor's Rust and TypeScript clients print the
same sixteen rows. From each row both programs write the same account or
return the same eight bytes. Both refuse a second write with 2013 and answer
a cut or changed selector with 101. With the 39 rows above, the original
clients cover all thirteen instructions.

To reproduce with the compiled reference from the next section, use an absolute
output directory and run these additional commands at the workspace root.

```sh
out=/tmp/anchor-idl
cargo build-sbf --manifest-path bench/anchor-idl/replacement/Cargo.toml --tools-version v1.57 --lto --arch v3 --sbf-out-dir "$out" -- --locked
cargo run --quiet --locked --manifest-path bench/anchor-idl/reference/Cargo.toml --example scale_client > "$out/scale-client.txt"
cargo run --quiet --locked --manifest-path bench/anchor-idl/reference/Cargo.toml --example ledger_client > "$out/ledger-client.txt"
HOPPER_SCALE_CLIENT="$out/scale-client.txt" \
HOPPER_LEDGER_CLIENT="$out/ledger-client.txt" \
HOPPER_ANCHOR_IDL_WEIGHBRIDGE_SBF="$out/weighbridge.so" \
HOPPER_ANCHOR_IDL_REPLACEMENT_SBF="$out/hopper_anchor_idl_replacement.so" \
  cargo test --locked -p hopper-framework-verifier --test anchor_replacement_sbf -- --ignored --nocapture
```

With the Agave CLI, `solana-test-validator`, and Python's `cryptography`
package installed, this command runs the loader upgrade on a temporary ledger.

```sh
npm install --prefix /tmp/hopper-anchor-client --ignore-scripts @anchor-lang/core@1.2.0
export NODE_PATH=/tmp/hopper-anchor-client/node_modules
node bench/anchor-idl/reference/examples/scale_client.cjs > "$out/scale-ts.txt"
diff -u "$out/scale-client.txt" "$out/scale-ts.txt"
node bench/anchor-idl/reference/examples/ledger_client.cjs > "$out/ledger-ts.txt"
diff -u "$out/ledger-client.txt" "$out/ledger-ts.txt"
python3 bench/anchor-idl/replay_upgrade.py "$out/weighbridge.so" "$out/hopper_anchor_idl_replacement.so" "$out/scale-ts.txt" --check-unknown-discriminator > "$out/upgrade.json"
```

Pass the receipt to the original TypeScript client to compare the structured
error on either side of the upgrade.

```sh
node bench/anchor-idl/reference/examples/scale_client.cjs --check-upgrade "$out/upgrade.json"
```

## Run it

```sh
out=/tmp/anchor-idl
cargo build-sbf --manifest-path bench/anchor-idl/gate/Cargo.toml --arch v3 --sbf-out-dir $out -- --locked
cargo build-sbf --manifest-path bench/anchor-idl/caller/Cargo.toml --arch v3 --sbf-out-dir $out -- --locked
cargo build-sbf --manifest-path bench/anchor-idl/reference/Cargo.toml --arch v3 --sbf-out-dir $out -- --locked
cargo build-sbf --manifest-path bench/anchor-idl/replacement/Cargo.toml --arch v3 --sbf-out-dir $out -- --locked

HOPPER_ANCHOR_IDL_CALLER_SBF=$out/hopper_anchor_idl_caller.so \
HOPPER_ANCHOR_IDL_GATE_SBF=$out/hopper_anchor_idl_gate.so \
HOPPER_ANCHOR_IDL_WEIGHBRIDGE_SBF=$out/weighbridge.so \
HOPPER_ANCHOR_IDL_REPLACEMENT_SBF=$out/hopper_anchor_idl_replacement.so \
  cargo test -p hopper-framework-verifier --locked --test anchor_idl_sbf -- --ignored --nocapture
```

The two gate tests need only the first two programs. The weighbridge's
address is a key generated for the fixture.

### Exercise the PDA check generated by `hopper port`

From the repository root, generate a port of the route fixture. Its PDA
uses a literal prefix, an instruction argument and an account key.

```sh
out="$PWD/target/port-pda-example"
cargo run --locked -p hopper-cli --bin hopper -- port \
  --idl tests/fixtures/anchor_idl_port_pda.json --local-hopper "$PWD" \
  --pda-bumps canonical --out "$out"
cargo build-sbf --manifest-path "$out/Cargo.toml" --arch v3 --sbf-out-dir "$out/bin"
HOPPER_PORT_PDA_SBF="$out/bin/hopper_replacement.so" \
  cargo test --locked -p hopper-framework-verifier --test anchor_replacement_sbf \
    scaffold_checks -- --ignored
```

The verifier derives the canonical PDA independently. That address reaches
the unfinished handler, which returns `InvalidInstructionData`. Changing
the address or the seed argument returns Anchor's constraint error 2006.

## Replay a scaffold from an independent legacy IDL

The Drift token faucet's IDL omits PDA seeds and the source-level
`has_one = admin` on the authority transfer. Supply both the crate and the
IDL to `hopper port`. Review the source constraints in the generated account
structs. Drift's pinned Anchor 0.29.0 client builds the three instructions
with distinct synthetic account keys. The VM runs those instruction bytes
with the same signer and writable flags. It also checks a truncated mint
amount, an unknown selector and unchanged accounts on every refusal. Implementing the token CPIs
and replaying the original client across a loader upgrade are separate steps.
[Original Rust program](https://github.com/drift-labs/protocol-v2/blob/13e8e9b8d614f3b62e3a65a8c372c819e6529aeb/programs/token_faucet/src/lib.rs)

To regenerate the client inputs, install `@coral-xyz/anchor@0.29.0` and
`@solana/web3.js@1.98.0` in a temporary directory. Set `NODE_PATH` to its
`node_modules` and run the command below from Hopper. It also checks the four
config fields using Anchor's account decoder. [Recorded inputs](../../audit/drift-faucet-client-2026-12-11.json)

```sh
node bench/anchor-idl/drift-client.cjs "$drift/sdk/src/idl/token_faucet.json" \
  audit/drift-faucet-config-2026-12-11.json
```

```sh
# Run from Hopper with the Drift checkout at the revision linked above.
port="$PWD/target/drift-faucet-port"
cargo run --locked -p hopper-cli --bin hopper -- port \
  --idl "$drift/sdk/src/idl/token_faucet.json" --crate "$drift/programs/token_faucet" \
  --local-hopper "$PWD" --out "$port"
cargo build-sbf --manifest-path "$port/Cargo.toml" --tools-version v1.57 \
  --arch v3 --lto --sbf-out-dir "$port/bin"
HOPPER_DRIFT_PORT_SBF="$port/bin/hopper_replacement.so" \
  cargo test --locked -p hopper-framework-verifier --test port_faucet_sbf -- --ignored
```

There is also a real account to read. Drift's devnet USDC faucet config
occupied 105 bytes at finalized slot 531836673. The RPC owner matched the
faucet program. The config and mint authority matched the two PDAs derived
from the mint in Drift's SDK. The test below reads the original bytes through
Hopper's generated `FaucetConfig` and checks its admin, mint, authority and
bump. [Public account snapshot](../../audit/drift-faucet-config-2026-12-11.json) · [SDK address derivation](https://github.com/drift-labs/protocol-v2/blob/13e8e9b8d614f3b62e3a65a8c372c819e6529aeb/sdk/src/tokenFaucet.ts)

```sh
# Continue with the generated port above.
python -c 'import base64,json,sys; from pathlib import Path; r=json.loads(Path("audit/drift-faucet-config-2026-12-11.json").read_bytes()); Path(sys.argv[1]).write_bytes(base64.b64decode(r["accountBase64"]))' "$port/faucet-config.bin"
cp bench/anchor-idl/drift_config.rs "$port/src/drift_config.rs"
printf '\n#[cfg(test)] mod drift_config;\n' >> "$port/src/lib.rs"
cargo test --manifest-path "$port/Cargo.toml" --lib reads_the_existing_drift_devnet_config_in_place
```

The [completed faucet port](drift_faucet.rs) uses the same legacy IDL and
implements the original three operations. Drift’s published SDK runs across
a loader upgrade on Agave 4.4.2 and exercises a separate Hopper deployment
on public devnet. The reproduction includes the exact SDK version, both
executables’ hashes, all three account comparisons and both refusal cases.
[Reproduce the port and compare both programs](../../audit/port-verification-2026-12-11/README.md)

### Write an imported account by name

After the System Program creates the faucet config, its initializer borrows
the account for writing. The IDL supplies the discriminator, offsets and size.

```rust
let mut data = a.config.as_account().try_borrow_mut()?;
original::writes::FaucetConfig {
    admin: a.admin.key(),
    mint: a.mint.key(),
    mint_authority: &authority,
    mint_authority_nonce: nonce,
}
.encode_into(&mut data)?;
```

Use `initialize` when the destination must have a zero discriminator. Use
`update` to require the declared discriminator. `encode_into` formats a new
allocation or an off-chain buffer. Authorize the caller and check the account's
owner before granting access to existing state. Each operation checks capacity
and field values before writing. C-layout padding and bytes after the last
declared field retain their values.

Writers cover complete fixed Borsh and supported C or packed layouts. A
variable-length or opaque field prevents generation of the whole writer.
A zero-length discriminator has no `update` method. A discriminator made
entirely of zero bytes has no `initialize` method, since an initialized
account could look unused. For fixed events, `events::<Name>::emit` takes
caller-owned scratch and emits one Anchor-compatible log segment.
[Historical Whirlpool accounts and an Anchor subscriber](../../audit/whirlpool-wire-2026-12-11/README.md)
