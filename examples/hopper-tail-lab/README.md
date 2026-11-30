# Hopper Tail Lab

Build a note with a short label, up to four reviewers, and a variable-length body. The example shows how to change one field or replace both ends of the record while preserving the reviewers. The current source includes the unreleased 0.6 setters.

## What It Exercises

- `#[hopper::account]` with bounded dynamic fields: `String<'a, 32>` and `Vec<'a, Address, 4>`.
- Bare final tails: `TailStr<'a>` for UTF-8 note bodies and `TailBytes<'a>` for binary payloads.
- `#[derive(Accounts)]`, `Ctx<T>`, `Account<'info, T>`, `InitAccount<'info, T>`, `Signer<'info>`, and `Program<'info, System>`.
- Generated init helpers, `has_one` validation, dynamic-tail editors, raw-tail commits, layout fingerprints, and role metadata.
- SBF build target declared as `crate-type = ["cdylib"]`.

## Instructions

| Tag | Handler | Purpose |
|---|---|---|
| `0` | `init_note` | Create a note with bounded label/reviewers and final UTF-8 body. |
| `1` | `rewrite_note` | Replace the label and body together with `TailNoteTail::set_label_and_body`, preserving reviewers. |
| `2` | `add_reviewer` | Append a new reviewer in place. The encoded body shifts by 32 bytes. |
| `3` | `init_blob` | Create a binary blob backed by `TailBytes<'a>`. |
| `4` | `write_blob` | Replace binary bytes while incrementing revision. |

`TailBlob.tag` carries a value rule, `#[check(value <= BLOB_TAG_MAX, error =
TagOutOfRange)]`. `write_blob` sets it through `try_set_tag`, `init_blob`
calls `check_rules()` after filling the body, and binding an existing blob
checks the stored tag before the handler runs.

## Devnet runner

`scripts/test-tail-lab-devnet.py` takes a deployed program id and the ELF
it must match, keeps a model of each account's tail, and compares the
account with the model byte for byte after every instruction: the reviewer
list filled in place to its bound, a fifth reviewer refused, the label and
body rewritten shorter, to their longest, and with multi-byte text, an
empty body refused, a rewrite signed by someone else refused, a blob
written to its longest payload, and a tag outside the rule refused on a
write and at creation. Every refusal is asserted with the account
unchanged.

```text
py -3.12 scripts/test-tail-lab-devnet.py \
  --program <deployed id> --payer <keypair> --hopper target/release/hopper.exe \
  --elf target/deploy/hopper_tail_lab.so --out target/hopper/tail-lab-devnet
```

## Devnet, 2026-09-28

Deployed fresh as `2dihUAuNMBu23gnsRAx7qtwRgXtKSptEDWGotc3NjFoD` from a clean
worktree at `2ec0930`: 15 finalized transactions, every account equal to the
runner's model byte for byte
(`audit/devnet-evidence-2026-09-28/tail-lab-round10/`). The three in-place
`add_reviewer` calls cost 628, 645, and 662 CU, `rewrite_note` 1,016 CU when
it shrinks and 1,331 at its longest. A tag outside the rule was refused with
`Custom(6702)` on a write (374 CU, account unchanged) and at creation (no
account left behind).

## Compute units

`tests/cu.rs` runs `add_reviewer` and `rewrite_note` under Mollusk against
`target/deploy/hopper_tail_lab.so` (or the stem `HOPPER_TAIL_LAB_ELF` names)
and prints both costs. With the in-place setters (2026-09-28) against the
editor path they replaced:

| Instruction | Editor (decode, edit, re-encode) | In place |
|---|---:|---:|
| `add_reviewer` (one address, 160-byte body behind it) | 1,504 CU | 628 CU |
| `rewrite_note` (label and body) | 1,147 CU | 1,016 CU |

The ELF went from 24,328 to 23,784 bytes.


## Paired label and body update, November 27, 2026

In the local sBPF v3 build, the sequential control was 24,080 bytes and the paired program was 23,864 bytes. Both builds used cargo-build-sbf 4.4.0, platform-tools v1.57 and the workspace release profile. The reviewer list occupies 66 encoded bytes. Changing the label width in the sequential control moves that list plus the old 160-byte body. The paired setter moves just the list.

| Note instruction | Sequential setters | Paired setter | CU saved |
|---|---:|---:|---:|
| Shrink label and body | 1,288 CU | 1,185 CU | 103 (8.0%) |
| Grow label, replace body at the same length | 1,354 CU | 1,212 CU | 142 (10.5%) |
| Add reviewer, unchanged instruction | 592 CU | 592 CU | 0 |

Mollusk 0.15.1 ran each instruction once per build. ELF SHA-256 for the sequential control was `1b71ccaed6d2e28887fb9ea5105ce029b343b572bf92d30b1f76a3a22ba26575`, and for the paired build `1a527845f2e19afc873892b600438e2880b3050f23f6cc0e68c4d4e1be287f2f`.

## Reproduce the paired-edit comparison

From the framework root, build both sBPF v3 variants with the same toolchain. The control feature selects the two individual setters inside the same handler.

```powershell
cargo build-sbf --arch v3 --manifest-path examples/hopper-tail-lab/Cargo.toml --features bench-sequential-rewrite --sbf-out-dir target/tail-pair/control
cargo build-sbf --arch v3 --manifest-path examples/hopper-tail-lab/Cargo.toml --sbf-out-dir target/tail-pair/paired
foreach ($variant in "control", "paired") {
    $env:HOPPER_TAIL_LAB_ELF = "$PWD/target/tail-pair/$variant/hopper_tail_lab"
    cargo test --locked -p hopper-tail-lab --test cu -- --nocapture
}
Remove-Item Env:HOPPER_TAIL_LAB_ELF
```

The verifier starts both rewrites from a note with two reviewers and a 160-byte body. It checks authority, revision, owner, reviewer order, length prefix and final payload against an independent encoding, and requires direct account mapping and virtual address space adjustments in Mollusk.

## Unique reviewer insertion, November 27, 2026

Adding a second address to a note with a 160-byte body used **453 CU**. The `bench-separate-lookup` control built from the same checkout used **591 CU**, a saving of **138 CU (23.4%)** for the complete signed instruction. The control ELF was 24,000 bytes (SHA-256 `d19d7b2e5e62ed2bb69bd32f65b0fee94a05932337c95f6466b44273f7510d55`). The default ELF was 23,400 bytes. Submitting the second reviewer again cost 388 CU in the default build and 385 CU in the control. In both cases the list and body stayed byte-identical and the handler incremented the revision. The previously archived build above measured 592 CU. The shrink and grow rewrites still used 1,185 and 1,212 CU. Both runs used Mollusk 0.15.1, cargo-build-sbf 4.4.0, platform-tools v1.57, and sBPF v3. The new ELF SHA-256 is `a51eb4fae4088ce6282a158dc37e3d1d829a15c37d874469978f68a56b6dc0e8`.

## Reproduce the unique-reviewer comparison

Build the same example twice. The control calls the list getter and then the ordinary append. The default calls the generated unique setter. Both execute the complete signed instruction and increment the revision. The verifier checks the label, both reviewer addresses, the revision, and the original 160-byte body immediately after insertion.

```powershell
cargo build-sbf --arch v3 --manifest-path examples/hopper-tail-lab/Cargo.toml --features bench-separate-lookup --sbf-out-dir target/tail-pair/separate-lookup
cargo build-sbf --arch v3 --manifest-path examples/hopper-tail-lab/Cargo.toml --sbf-out-dir target/tail-pair/unique
foreach ($variant in "separate-lookup", "unique") {
    $env:HOPPER_TAIL_LAB_ELF = "$PWD/target/tail-pair/$variant/hopper_tail_lab"
    cargo test --locked -p hopper-tail-lab --test cu -- --nocapture
    if ($LASTEXITCODE -ne 0) { throw "VM check failed for $variant" }
}
Remove-Item Env:HOPPER_TAIL_LAB_ELF
```

## Local Checks

```powershell
cargo check -p hopper-tail-lab
cargo test -p hopper-tail-lab
cargo run -q -p hopper-cli -- solana-check --manifest-path examples/hopper-tail-lab/Cargo.toml
```

The repository SBF workflow also runs `hopper solana-check --all --build-sbf`, so this example stays deployable on devnet.