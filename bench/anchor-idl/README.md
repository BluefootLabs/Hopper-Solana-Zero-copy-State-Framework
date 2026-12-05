# Calls into programs written with Anchor

A Hopper program calling two others through `declare_program!` over their
Anchor IDLs, with all three compiled and run.

- `caller`: the Hopper program. It imports both IDLs and passes its own
  arguments on through the generated calls. Every handler returns what the
  call returned.
- `gate`: a Hopper program that speaks Anchor's wire format. Eight-byte
  discriminators, Borsh arguments, decoded by hand.
- `reference`: the weighbridge, written with Anchor 1.2.0. The entrypoint,
  the dispatcher and the Borsh decoding are Anchor's own. It is a crate of
  its own with its own lockfile, outside the Hopper workspace.

`caller/idl/weighbridge.json` is the IDL Anchor builds for the weighbridge.
It was built with `anchor_lang_idl::build::IdlBuilder` from `anchor-lang-idl`
0.1.4, which is what `anchor idl build` runs, and is committed as it came
out.

The weighbridge answers each instruction with a number folded from the
values Anchor decoded (`reference/src/fold.rs`). The test works out the same
number from what it sent. A call that wrote one byte wrong gets a different
answer, or Anchor's `InstructionDidNotDeserialize`.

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
stack. The others take a buffer the caller sizes.

## Results

sBPF v3, cargo-build-sbf 4.4.0 with platform-tools v1.57, Mollusk 0.15,
measured 2026-12-04. Compute units for the whole instruction: the caller,
the call and the called program. The caller is 19,152 bytes, the gate 3,824
and the weighbridge 95,176.

`weigh_by_hand` in the caller writes the same bytes itself and makes the
same call.

| `weigh` | Generated call | By hand |
|---|---:|---:|
| empty plate, no loads, no limit | 2,299 | 2,284 |
| 7-byte plate, 1 load, a limit | 2,776 | 2,779 |
| 7-byte plate, 3 loads, a limit | 2,821 | 2,844 |
| 12-byte plate, 6 loads, no limit | 3,021 | 3,069 |

The generated call copies the loads in one piece. The loop written by hand
writes them one at a time, which costs more as the vector grows and nothing
when it is empty. A copy of nothing still costs a call into the runtime, so
the generated call is 15 units behind on the first row.

| Call | CU |
|---|---:|
| `price` into the gate, two `u64` | 1,554 |
| `label` into the gate, a 5-byte string | 1,730 |
| `inspect`, no seals | 2,304 |
| `inspect`, 4 seals | 2,616 |
| `adjust`, nothing present | 2,175 |
| `adjust`, all three present | 2,429 |

The weighbridge's share of these is Anchor's: 802 units of the 2,299 for an
empty `weigh`, 1,253 of the 2,821 with three loads. No other framework's
caller was built for these rows.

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
