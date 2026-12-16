# Checker calls and shared returns · December 15, 2026

[Per-peer deployment scorecard](packed.md) · [Compiler scorecard](scorecard.md) · [Paired measurements](deployments.json) · [Tests](verification.json)

Hopper leads on **three of four packed sizes** and **16 of 17 instructions**.
The compiler results are unchanged. Deployment copies now beat Pinocchio
r2 by 8 bytes on counter and 120 bytes on vault. Every account still
carries the complete eight-byte fingerprint.

| Program | Previous packed bytes | With checker relocation | With shared returns | Smallest packed peer | Final CU in call order |
|---|---:|---:|---:|---:|---|
| Checked hello | 384 | 384 | 384 | 240 | 112 |
| Counter | 2,768 | 2,768 | 2,752 | 2,760 | 1,444 / 322 |
| Vault | 5,616 | 5,560 | 5,400 | 5,520 | 1,351 / 1,230 / 84 / 105 |
| Treasury | 17,344 | 17,240 | 17,000 | 18,920 | 1,385 / 71 / 61 / 1,212 / 1,449 / 119 / 1,527 / 164 / 211 / 173 |

The 240-byte r2 hello only logs and costs 105 CU. With selector, signer
and account count checks, it uses 648 bytes and 119 CU. The 18,920-byte
treasury uses the [one-byte permissions variant](../member-storage-2026-12-15/pinocchio-permissions.patch).
The unmodified r2 treasury packs to 19,184 bytes.

## Checker relocation

The [previous packer](../account-words-2026-12-15/README.md) refused to
shorten code containing a register call. Moving the callee can invalidate
an address stored in memory. Keeping the old addresses would preclude
most of the savings. Scanning constants for plausible addresses produced
false matches on integer data, including the value of `CUSTOM_ZERO`.
We kept the linker records and checked where each call gets its register.

The [checker analysis](../../tools/hopper-cli/src/cmd/pack/gate.rs)
starts at the entrypoint and every relocated checker. It follows both
sides of branches and passes argument facts into direct callees. Facts
must agree at joins. A call invalidates caller-saved registers. An
indirect call must use a value loaded from the reserved checker word
at heap offset eight, possibly forwarded through registers.
The packer checks direct call displacements against the Rust link,
rejects unsupported text pointers and maps each recorded checker load
and its destination through the same instruction map as branches.
The register call stays in the program.

This is an **opt-in compiler contract**. It requires a trusted Rust link,
compiler-generated function references and exclusive runtime ownership
of the reserved slot. It does not prove heap isolation for arbitrary
programs. Different symbol mangling, unsupported pointer sources, missing
records or unrecognized calls can prevent packing. Plain `--short-loads`
continues to reject indirect calls. No fixture name or ELF hash controls
the optimization.

The [first pass](gate/variant.patch) handled vault's three indirect calls,
treasury's seven and the substrate counter's three. Vault and treasury
read the slot but install no checker. Two [independent gate fixtures](gates.json)
do install one. Their folded images went from 12,112 to 12,040 bytes
and 35,824 to 35,416 bytes. All 37 allowed and denied operations passed.
Seven cost fewer CU. The [eight damaged links](refusals.json) produced
errors and no output files. The [first comparison](gate/deployments.json)
also measured a two-CU saving on vault initialization and one on deposit.

## Shared returns

A shared helper for each failure would add a call. Rewriting checks
to use fewer distinct errors would alter the API. Instead,
[`--share-tails`](../../tools/hopper-cli/src/cmd/pack.rs) finds identical
runs of one to four moves followed by an unconditional jump. Both
destinations must perform identical moves, call the same resolved
function and exit. The preceding instruction must prevent fallthrough.
Every removed instruction maps to its counterpart, including targets
in the middle of a run. Each path keeps the same steps and error values.

The same rule ran on every eligible image. The second pass saved
16 bytes on counter, 160 on vault and 240 on treasury without changing
a single instruction cost from the first pass. Across both passes, nine
of 58 measured program rows shrank and eight of 217 calls got cheaper.
These totals include local variants. Thirteen indirect-call programs
without a supported checker contract kept the previous folded copy.

## Vault storage

The [Pinocchio vault source](https://github.com/pina-rs/pina/blob/565bfc4e43bc8714601a31ea748a5f4c18e58ca9/benchmarks/framework-comparison/programs/vault/pinocchio/src/lib.rs)
uses a tag, bump, authority, balance and deposit count. They occupy
50 bytes. The [r2 measurement](extensions.json) uses that same layout.
Hopper needs 58 bytes and 478,950 lamports against 50 and 458,350.
The other four accounts also differ by 20,600 lamports each when the
peer packs permissions. The [account tables](packed.md) list all five.

Could the lamport balance replace one stored word? The
[compiled vault test](../../bench/framework-comparison/verifier/tests/vault_fixture_sbf.rs)
started at the same PDA and finished with **1,794,560 lamports** in
all three histories. It also compared the complete authority account
and every vault byte outside the one word under test.

| History | Credited balance | Deposits | Withdraw 500,000 |
|---|---:|---:|---|
| Deposit 500,000 | 500,000 | 1 | Success |
| Deposit 250,000 twice | 500,000 | 2 | Success |
| Deposit 250,000 and transfer 250,000 via System Program | 250,000 | 1 | InsufficientFunds |

Replacing the tracked balance would authorize the last withdrawal.
Replacing the deposit count would conflate the first two histories.
The [same-address counter test](../layout-identity-2026-12-15/README.md)
also rules out recovering the stored fingerprint from the current schema
and PDA alone. These tests exclude particular encodings. They do not
establish a lower bound for every possible layout. No account format,
seed, instruction, signer requirement or rent boundary changed.

## Reproduction

The [checker run](gate/results.json) and [shared return run](results.json) used working tree
`cac37fd5be4912f64d697c6f44364d57da0ff5e9` with the
[previous changes](../account-words-2026-12-15/README.md) and this
[patch](retained.patch). [Build hashes](builds.json), [observed calls](flows.json),
[additional inputs](extensions.json), [permissions comparison](pinocchio-permissions.json)
and [source hashes](verification.json) identify the inputs. Both full
compiler comparisons matched the preceding run. The additional 20
programs were replayed from the same pinned builds. The harness matches
each input by SHA-256 and requires identical loaded segments and entrypoint
for each unstripped link. A second link step reproduced all five unstripped files byte for byte.
A repeat deployment run reproduced the JSON.

Agave 4.5.0, Mollusk 0.18.1, solana-sbpf 0.27.0, Rust 1.99.1,
cargo-build-sbf 4.6.0, platform-tools v1.57, sBPF v3, fat LTO, one
codegen unit, optimization level 3 and overflow checks off. These are
local VM measurements. The test runs did not deploy a program.

```sh
git clone https://github.com/pina-rs/pina.git target/pina
git -C target/pina checkout --detach 565bfc4e43bc8714601a31ea748a5f4c18e58ca9
python scripts/bench-framework-comparison.py --peer-checkout target/pina --out target/compare
cargo build --locked -p hopper-cli
cargo test --locked -p hopper-cli cmd::pack
a=audit/gate-calls-2026-12-15
python "$a/link.py" "$HOME/.cache/solana/v1.57/platform-tools" target/reloc-build target/links
python "$a/check.py"
```

Build the [optional images](../member-storage-2026-12-15/README.md#reproduction)
and supply their directories last. Build the two [checker fixtures](../../bench/runtime-gate) with the
same profile in `target/gates` for the refusal test.
Use new output directories for each run. Adjust `target/debug` if Cargo
writes the host binaries elsewhere.

```sh
python "$a/measure.py" target/debug/hopper target/debug/peer-observer target/debug/framework-verifier target/compare target/paired target/links target/optional target/packed-member --share
python - <<'PY'
from pathlib import Path
import runpy
build = runpy.run_path("scripts/bench-framework-comparison.py")["build_fixture"]
out = Path("target/gates")
out.mkdir(parents=True)
for fixture in ("entry", "program"):
    build(Path("bench/runtime-gate") / fixture / "Cargo.toml", out)
PY
python "$a/refusals.py" target/debug/hopper target/links target/gates target/refusals
export HOPPER_GATE_ENTRY_SBF=target/refusals/packed-hopper_entry_gate_fixture.so
export HOPPER_GATE_SBF=target/refusals/packed-hopper_runtime_gate_fixture.so
cargo test --locked -p hopper-framework-verifier --test ambient_gate_sbf -- --ignored --nocapture --test-threads=1
export HOPPER_VAULT_FIXTURE_SBF=target/compare/grid/vault/hopper/vault_hopper.so
cargo test --locked -p hopper-framework-verifier --test vault_fixture_sbf vault_lamports -- --ignored --nocapture
```

The [compiler](replays.json), [checker](gate/packed-replays.json) and
[shared return](packed-replays.json) suites each checked 213 paired cases.
The workspace passed 3,623 tests including trybuild, with 151 ignored.
Seventeen doctests passed, with 304 ignored. Compiled fixtures ran
separately. Clippy passed with warnings denied and the unsafe map
verified 1,095 sites. Miri passed 107 tests. Kani verified 16 runtime,
74 SPL, one permissions and 18 selected native harnesses. This cycle
did not run the full native set. Five framework fuzz targets completed
59,570,077 executions. The host packer has 14 unit tests in addition
to the linked program replays and refusal tests.
