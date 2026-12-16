# Nine-byte headers for stored seeds · December 15, 2026

[All peers and instructions](scorecard.md) · [Build hashes](builds.json) · [Account sizes and CU](flows.json) · [Counter variants](results.json) · [Verification](verification.json)

Compared with the [previous build](../tag9-2026-12-15/README.md), four
accounts each saved one byte and 2,575 lamports. Twelve of 17 instructions
cost less. The other five kept their CU. The vault lost 24 ELF bytes
and treasury lost 248. Treasury deposit moved from a tie with Quasar 0.2
to a two-CU lead, 1,215 against 1,217.

| Account | Previous bytes | Current bytes | Minimum lamports | Smallest peer bytes | Peer lamports |
|---|---:|---:|---:|---:|---:|
| Counter | 18 | 18 | 375,950 | 10 | 355,350 |
| Vault | 59 | 58 | 478,950 | 50 | 458,350 |
| Treasury | 94 | 93 | 569,075 | 85 | 548,475 |
| Member | 93 | 92 | 566,500 | 84 | 545,900 |
| Proposal | 157 | 156 | 731,300 | 148 | 710,700 |

| Program | ELF before → after | Measured CU before → after |
|---|---:|---|
| Hello, checked | 736 → 736 | 112 → 112 |
| Counter, hashed | 3,208 → 3,208 | Create 1,447 → 1,447, update 325 → 325 |
| Counter, stored authority and any valid nonzero bump | 3,024 → 3,016 | Create 1,457 → 1,457, update 166 → 165 |
| Vault | 6,112 → 6,088 | Create 1,355 → 1,355, deposit 1,234 → 1,233, withdraw 86 → 85, close 119 → 118 |
| Treasury | 18,096 → 17,848 | Create 1,389 → 1,389, guardian 74 → 73, pause 63 → 62, deposit 1,217 → 1,215 |
| Members | Same treasury ELF | Add 1,454 → 1,453, update 124 → 122, remove 187 → 185 |
| Proposals | Same treasury ELF | Create 1,535 → 1,531, approve 170 → 167, execute 216 → 213 |

Storing the authority in the counter adds 32 bytes. The resulting
50-byte account requires 458,350 lamports. Canonical, any-bump and
quoted-rent variants all update in 165 CU. The [scorecard](scorecard.md)
uses the 18-byte counter. Hopper leads or ties on 16 of 17 instructions,
one of four ELF sizes and zero of five account sizes.

## Layout and checks

The [derive](../../crates/hopper-macros-proc/src/state.rs) supports
`#[account(tag9, seeds = [SEED, authority: Address])]` for a nonempty
fixed layout at version one and epoch one. The byte already reserved
for stored seeds, `0x5d`, identifies that one supported combination.
The derive rejects a supplied discriminator, other versions or epochs,
a second format, dynamic state and indexed state. The layout ID includes
a domain for this format, the version, epoch, field layout and seed
recipe. All eight bytes are stored at offsets 1–8. The fields begin at
9 and the entire seed block and bump remain after the fields.

The [runtime](../../crates/hopper-runtime/src/layout.rs) checks the full
tag and all eight fingerprint bytes. Applying the unseeded mask to the
reserved tag would also accept `0x1d`. A compact account can have that
discriminator and a body containing an arbitrary prefix. The seeded
reader therefore accepts only `0x5d`. Existing formats, including the
unseeded epoch-zero alias, keep their own decoders. Typed discriminator
and version helpers now read the packed positions. Client generation
uses an exact mask for stored seeds. A manifest with a single seeded
type can no longer identify it by discriminator alone after a failed
nine-byte fingerprint check.

This changes the wire layout. Keep `fixed_header` on existing accounts
until they have been migrated. There is no automatic reinterpretation.
The new declaration leaves the PDA recipe, instruction data, account
list, signer, owner, borrow and write checks in place.
[Layout guide](../../docs/WRITING_HOPPER_PROGRAMS.md#fixed-account-headers)

## Why eight bytes remain

The counter stores the eight-byte count, a bump, a control byte and
eight independent layout bytes. The vault stores two eight-byte
integers, a 32-byte authority, a bump, a control byte and the fingerprint.
The corresponding Pina, Pinocchio and Quasar fixtures in the
[pinned source](https://github.com/pina-rs/pina/tree/565bfc4e43bc8714601a31ea748a5f4c18e58ca9/benchmarks/framework-comparison/programs)
have ten- and fifty-byte layouts respectively. The four seeded accounts
and the hashed counter now each spend 20,600 lamports on the difference.

Three options were considered. Combining the fixed identity with the
reserved tag produced the measurements above. Including the layout ID
in address derivation would change the addresses clients use. Keeping
the fingerprint only in generated code would remove the account bytes
that a read checks against it. Neither alternative was benchmarked.
These results apply to these wire contracts. They establish no general
lower bound for another storage or address model.

## Reproduction

The [retained changes](retained.patch) are relative to the previous
working tree based on `cac37fd5be4912f64d697c6f44364d57da0ff5e9`.
[Verification](verification.json) includes normalized hashes of the
changed sources. Both the [first build](first/results.json) and the
[repeat build](results.json) rebuilt 28 workloads and ten local variants.
Their grid hashes, instructions, account observations and local
measurements agree. The scorecard includes [19 optional builds](extensions.json)
from the [earlier same-toolchain run](../binary-size-2026-12-15/extensions.json),
including Pinocchio r2. [Peer pins](../agave-4.5-2026-12-14/refs.json)
and the [per-build lock hashes](builds.json) identify the comparison.

The runs used Rust 1.99.1, cargo-build-sbf 4.6.0, platform-tools v1.57,
sBPF v3, fat LTO, one codegen unit, optimization level 3 and overflow
checks off. Mollusk 0.18.1 used Agave 4.5.0 with 2,575 lamports per byte
and 128 bytes of account overhead. Use the pinned Pina revision above
in a clean local checkout for the first command. The remaining commands
check the receipts, client output and documentation.

```sh
python scripts/bench-framework-comparison.py --peer-checkout "$PINA" --out target/seeded-tag
python audit/seeded-tag-2026-12-15/check.py
python audit/seeded-tag-2026-12-15/client/verify.py
python scripts/test-framework-comparison.py
python scripts/bench-framework-comparison.py --check-docs
```

The [counter replays](replays.json) include 60 cases for each loader.
The [other calls](other-calls.json) cover 32 vault permission combinations
and 32 stored-authority cases. Within each format the replay harness
compares account state and errors between two builds. Across formats,
`check.py` compares the results and CU with the previous receipts.
Three prefunding inputs per bump and rent rate track the new minimum
minus one, the minimum and the minimum plus one. All 184 results matched
and none cost more. Both independent gate binaries and all 37 [gate
calls](gates.json) matched. The compiled seeded-counter test also
rejects all 255 alternative tag bytes, including `0x1d`.

The devnet scripts had fixed 16-byte header offsets. They now resolve the
measured account lengths and check the actual owner, size, tag, stored
authority and bump. The offset tests ran offline. No live transaction
or deployment was made for this comparison.

## Test coverage

The [test record](verification.json) includes 3,608 passing workspace
tests including trybuild, 145 ignored, and 16 passing documentation tests
with 304 ignored. Clippy with warnings denied and formatting checks on
the changed files passed. Miri passed 71 core tests, five native tests
and seven fixed-header tests. Kani verified 16 runtime, 74 SPL and 18
targeted native harnesses. The full native suite was not rerun. The five
fuzz targets completed 73,813,324 executions.

The unsafe contract check covered 402 Rust files across 29 packages.
All 1,095 unsafe site hashes were unchanged. The six client generators
passed the mixed-format test. The generated TypeScript decoders also ran
against all 256 tag bytes, all 64 single-bit fingerprint changes and ten
short lengths per format.
