# An 18-byte counter with a full layout fingerprint · December 15, 2026

[Per-peer scorecard](scorecard.md) · [Builds](builds.json) · [Instructions and layouts](flows.json) · [Local variants](results.json) · [Verification](verification.json)

The default counter saves one account byte and 2,575 lamports. The shared
entrypoint saves eight ELF bytes each on counter, vault and treasury.
All 17 headline instruction costs matched the [previous run](../counter-layout-2026-12-15/README.md).
Hopper leads or ties on 16 instructions, one of four binaries and none of
the five default account sizes.

| Counter | ELF bytes | Create CU | Update CU | Account bytes | Minimum lamports |
|---|---:|---:|---:|---:|---:|
| Previous, fixed header | 3,216 | 1,447 | 325 | 19 | 378,525 |
| Packed tag, pointer table | 3,208 | 1,447 | 325 | 18 | 375,950 |
| Packed tag, account walk | 3,912 | 1,472 | 333 | 18 | 375,950 |
| Stored authority, any valid nonzero bump, live rent | 3,024 | 1,457 | 166 | 51 | 460,925 |
| Pinocchio r2 | 3,200 | 1,459 | 1,703 | 10 | 355,350 |

## Account layout

In the pinned Pina checkout, the 10-byte counter fixtures in
`benchmarks/framework-comparison/programs/counter` for Pinocchio, Quasar
and Pina store a tag, a bump and a 64-bit count. Hopper now spends the
same ten bytes on those fields. The eight extra bytes store the full
fingerprint. Fixing the expected fingerprint in the program alone would
remove the value the runtime checks against it. Using address derivation
to hold layout identity would change the PDA contract and would no longer
check those eight bytes in the account.

[`tag9`](../../docs/WRITING_HOPPER_PROGRAMS.md#fixed-account-headers)
packs the discriminator, version and epoch into one byte. The low three
bits select discriminator 1–7. The next three select version 0–7.
The top two carry the epoch. The counter writes `0x49`, accepts the
legacy epoch encoding `0x09` and rejects epochs two and three. Bytes
1–8 hold the layout fingerprint in the `hopper:tag9:` domain. The bump
and count start at offsets 9 and 10. The macro rejects the combination
of discriminator 5 and version 3, which would write the reserved
stored-seed tag `0x5d`. Cross-format aliases still require a dynamic check.

Only nonempty fixed, non-indexed accounts without a stored seed block
can opt in. Keep the previous layout for deployed accounts until an
explicit migration. Nothing rewrites existing data. The vault, treasury,
member and proposal still use their stored-seed layout. Their gap is
nine bytes and 23,175 lamports each. The counter gap is eight bytes and
20,600 lamports.

## Build trials

| Change | Counter bytes | Vault bytes | Treasury bytes | Decision |
|---|---:|---:|---:|---|
| [Rent overflow sign mask](sign-mask/results.json) on the 19-byte control | 3,224 | 6,128 | 18,104 | Rejected. Both initializations cost one more CU and both programs grew. |
| [Packed account tag](layout/results.json) | 3,216 | 6,120 | 18,104 | Kept. The account shrank a byte with no CU or ELF increase. |
| [Rent overflow bit in threshold](sign-bit/results.json) | 3,216 | 6,120 | 18,104 | Rejected. Initializations rose to 1,448 and 1,356 CU. |
| [Cold custom error conversion](custom/results.json) | 3,208 | 6,112 | 18,096 | Kept. The strict rebuild reproduced the grid and all 28 ELF hashes. |
| [Shared base for error codes](shared-base/results.json) | 3,192 | 6,096 | 18,080 | Rejected. [Two sealed-gate refusals](shared-base/gates.json) rose from 529 to 531 and 318 to 320 CU. |

The retained [entrypoint conversion](custom/variant.patch) leaves built-in
errors on the fall-through path. For custom codes it subtracts one in
wrapping 32-bit arithmetic, widens to 64 bits and adds one. Only zero
wraps, producing the loader's custom-zero value of 2³². The general
`From<ProgramError>` implementation stays unchanged. [A previous global
change](../header11-2026-12-14/wrap-increment/README.md) raised failure costs.

Pinocchio r2 remains eight ELF bytes smaller on counter and 120 smaller
on vault. Checked hello is 112 CU against 120 for checked r2. Log-only
hello is 105 CU for both substrates. The headline score counts the
checked Hopper macro against all peers, including log-only entries.

## Reproduction

The source was a working tree based on
`cac37fd5be4912f64d697c6f44364d57da0ff5e9`. The [retained diff](retained.patch)
starts at the previous 19-byte working tree. The [layout diff](layout/variant.patch)
and sign-mask trial start at that same control. The other trial patches
start at the packed layout. [Source hashes](verification.json) cover the
changed files with LF line endings.

Each grid run rebuilt 28 workloads and ten local variants with
cargo-build-sbf 4.6.0, platform-tools v1.57, rustc 1.99.1, sBPF v3,
fat LTO, one codegen unit, optimization level 3 and overflow checks off.
Mollusk 0.18.1 ran the programs on Agave 4.5.0. Rent uses 2,575 lamports
per byte including 128 bytes of overhead. The Pina fixture revision is
`565bfc4e43bc8714601a31ea748a5f4c18e58ca9`. The scorecard reuses
[19 optional builds](extensions.json), including Pinocchio r2, from the
[same-toolchain run](../binary-size-2026-12-15/extensions.json).
[Upstream pins](../agave-4.5-2026-12-14/refs.json) and per-build lockfile
hashes identify the comparisons.

From the repository root, use a local Pina checkout at that revision.

```sh
python scripts/bench-framework-comparison.py --peer-checkout "$PINA" --out target/tag9
python audit/tag9-2026-12-15/check.py
python audit/tag9-2026-12-15/client/verify.py
python scripts/test-framework-comparison.py
python scripts/bench-framework-comparison.py --check-docs
```

The first command rebuilds. The second verifies the archived results.
The client test generates a TypeScript decoder and exercises every tag
value, each fingerprint byte and all ten short lengths.

## Safety and errors

The [counter replays](replays.json) cover 60 cases on each loader path.
The version mutation follows the version bits into the tag. The [other
replays](other-calls.json) cover 32 vault cases and 32 stored-authority
cases. All 184 retained their results and CU costs. All 37 [independent
gate calls](gates.json) held steady. The entry gate ELF fell from 12,472
to 12,464 bytes. The runtime gate stayed at 36,168.

The locked workspace passed 3,605 tests including trybuild, with 145
ignored. Documentation passed 16 with 304 ignored. Clippy with warnings
denied and formatting passed. The compiled suite passed 25 tests in
addition to the replay tests. Miri passed 71 core, five native, five
layout and two error tests. Kani verified 16 runtime and 74 SPL proofs.
The native Kani suite was not rerun. The unsafe contract check passed
across 402 Rust files in 29 public packages. Five fuzz targets completed
72,901,555 executions. [Counts and harnesses](verification.json)
