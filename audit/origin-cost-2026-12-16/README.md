# On-chain origin checks and in-place migration

December 16, 2026 · [Measured builds](report.json) · [Previous builds](../managed-origin-2026-12-16/report.json) · [Verification](verification.json) · [Bump sweep](curve.json)

| Compiled program | Previous ELF bytes | ELF bytes | Previous instruction CU | Instruction CU |
|---|---:|---:|---:|---:|
| Read the managed vault's full origin | 2,312 | 2,032 | 1,599 | 389 |
| Upgrade the funded vault directly | 9,864 | 9,536 | 1,667 | 460 |
| Adopt the key, then migrate | 11,104 | 10,904 | 1,912 | 745 |

The proof instruction takes a read-only vault and its original bump.
The migration programs have five instructions each, including an upgrade
that verifies the original address. **Do not add the proof cost to the
upgrade cost.** All three programs use a 49-byte account at 455,775
rent-exempt lamports. The account address, balance and deposit count
survived the upgrade. Signed access requires the signing authority and
a different client decoder. The ordinary vault has four instructions
and no upgrade entry point.

| Signed vault | Previous init CU | Init CU | Deposit CU | Withdraw CU | Close CU |
|---|---:|---:|---:|---:|---:|
| Direct | 3,004 | 1,797 | 1,420 | 272 | 314 |
| Two steps | 3,247 | 2,080 | 1,420 | 272 | 314 |

Deposit, withdrawal and close are unchanged for both a freshly
initialized vault and a funded, upgraded vault. No peer in the grid
implements this exact upgrade. Neither migration program contributes
a win to the four-program comparison.

## Checks and code size

[Origin verification](../../crates/hopper-runtime/src/layout/origin.rs)
borrows the account and reconstructs the declared seeds, including
the full layout-bound word. The [address check](../../crates/hopper-runtime/src/pda.rs)
borrows the word, key, bump, program ID and PDA marker directly for
the three-seed case. Other counts reuse the native digest verifier.
If all 32 digest bytes match, the existing key is the exact input
to Edwards point validation. An on-curve match still returns
`InvalidSeeds`. Canonical layouts still search higher bumps.
These programs require both SHA-256 and curve validation at runtime.

[SignerTail](../../crates/hopper-runtime/src/migrate/signer_tail.rs)
shares the migration digest code between adoption and an upgrade.
The source checks are inlined inside one transition used by both
initialization and upgrade. Signature, write permission, ownership,
borrow, revision, header, field rules and transformation errors still
precede the first write. Once adopted, the signed reader still checks
the full trailer, signer and address on each access. The layout lock
is independent of these on-chain checks.

Three rejected measurements informed the split. Digest and curve checks
alone brought the upgrade to 480 CU but grew the direct ELF to 9,984
bytes. Sharing the entire signed verifier reduced it to 9,632 bytes
while raising deposit, withdrawal and close to 1,453, 305 and 339 CU.
Borrowing the five hash inputs without sharing migration code produced
a 9,504-byte direct ELF but grew the two-step ELF to 11,200 bytes.
The retained build reduces all three ELFs and preserves the cost of
ordinary signed access.

## Coverage

- The [curve test](curve.rs) derives raw hashes independently with the SDK,
  including keys that could never sign a CPI. It checks the actual
  instruction result against checked PDA creation on all 256 bumps.
  Inspection and both migration programs accepted the same 132 addresses,
  rejected 123 on-curve matches and rejected zero under the layout policy.
  Refusals preserved account bytes and lamports.
- The [inspection test](../managed-origin-2026-12-16/check.rs) includes two
  conflicting full layout IDs with the same short tag, all 64 bit flips,
  bad owners, lengths, tags and seeds. It counted 72 refusals. Each
  [signed lifecycle](../signer-tail-2026-12-16/lifecycle.rs) counted 200
  refusals on the fresh path and 200 on the upgraded path.
- Host tests cover every legal seed count including the bump, overlong
  inputs with matching raw digests, [a valid lower bump](../../tests/managed_layouts.rs),
  both widths of paired numbers, held borrows and rollback.
- The [ordinary scorecard](../header-review-2026-12-16/scorecard.md) and
  [managed scorecard](../managed-origin-2026-12-16/scorecard.md) hold.
  The comparison rebuilt 28 grid ELFs and checked 10 local rows.
  The other 21 peer entries retain their earlier measurements.
  Seed recipes, the three managed ELF hashes, 16 managed CU results,
  all five sizes and rent minima match the previous run.
- The locked workspace passed 3,691 tests including trybuild with 156
  ignored. Doctests passed 17 with 304 ignored. The replay compiles both
  [upgrade examples](../../docs/WRITING_HOPPER_PROGRAMS.md#upgrade-the-managed-vault-in-place)
  in their program modules. Strict Clippy, formatting, public API and
  unsafe checks passed. Miri passed 23 default and
  13 Tree Borrows cases. Kani passed 20 runtime harnesses. The five fuzz
  runs are bounded smoke tests. The separate full native Kani run remains
  open. All measurements here are local, with no cluster deployment.

## Replay

Use the [pinned source and tools](verification.json) and a clean Pina
checkout at `565bfc4e43bc8714601a31ea748a5f4c18e58ca9`. The base is
`039d5e5ec0c332e415447e05a3d932db524f7f11` plus the listed working
changes. The runs use Agave 4.5.0, Mollusk 0.18.1, cargo-build-sbf
4.6.0, platform-tools v1.57, sBPF v3, fat LTO and one codegen unit.
Use absolute paths for the host target and fresh output directories.
The [runner](check.py) reuses the original fixtures in a disposable
copy, appends the curve test there and compares all records.

```sh
python scripts/bench-framework-comparison.py --peer-checkout "$PINA" --out "$GRID"
CARGO_TARGET_DIR="$HOST" python audit/origin-cost-2026-12-16/check.py --source --grid "$GRID" --peer-checkout "$PINA" --out "$OUT"
cargo test --locked -p hopper-runtime --lib origin_
cargo test --locked -p hopper-lang --features proc-macros --test managed_layouts --test signer_tail --test layout_lock
```

Run `python audit/origin-cost-2026-12-16/check.py` alone to verify the
checked-in records. Existing unbound short tags cannot recover a lost
writer identity. Managed creation binds the ID at a different address
from the unbound form. Migration here starts with a managed PDA.
