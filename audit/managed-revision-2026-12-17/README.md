# Keep both keys through two in-place upgrades

December 17, 2026 · [Program](grant.rs) · [Mollusk test](lifecycle.rs) · [Measurements](grant.json) · [Build and test pins](verification.json)

The grant starts with two stored keys and a 24-byte body. The first
upgrade checks that issued minus paid agrees with the stored remainder.
It replaces the remainder with the full eight-byte layout ID. Settlement
requires payment in full. Both upgrades keep the original address, all
64 key bytes, the 89-byte allocation and its 558,775-lamport minimum.

| Six-instruction grant | ELF bytes | Init CU | Upgrade CU | Read CU | Update CU | Settle CU | Final read CU |
|---|---:|---:|---:|---:|---:|---:|---:|
| Separate seed slices | 10,544 | 1,415 | 464 | 443 | 479 | 478 | 417 |
| Adjacent stored keys hashed together | 10,320 | 1,415 | 463 | 442 | 478 | 477 | 417 |

The grant has no comparable peer row. Rebuilding the ordinary and
managed programs preserved **16/17 CU, 3/4 ELF and 5/5 account sizes**
on the [ordinary](../header-review-2026-12-16/scorecard.md) and
[managed](../managed-origin-2026-12-16/scorecard.md) scorecards. Each
card includes the full instruction rows, ELF bytes and rent. The grid
rebuilt 28 programs and measured ten local variants. The additional 21
peer programs use their earlier measurements. The [signed vault](../origin-cost-2026-12-16/README.md)
remains 9,536 bytes with a 460 CU upgrade. Its standalone proof is 389 CU.

## Wire format and authority

| Version | Bytes 0–7 | Bytes 8–15 | Bytes 16–23 | Bytes 24–87 | Byte 88 |
|---|---|---|---|---|---|
| 1 | Issued | Paid | Remaining | Fund and payee | Creation tag |
| 2 | Issued | Paid | Terms ID | Fund and payee | `0x42` |
| 3 | Paid | Zero reserve | Settled ID | Fund and payee | `0x43` |

[Revision](../../crates/hopper-runtime/src/migrate/revision.rs) checks the
owner, current layout and creation PDA on every on-chain access. The PDA
commits to the full creation layout ID. The address proof checks the entire
digest, rejects on-curve addresses and enforces the declared bump policy.
The grant uses the canonical bump. Only the administrator can write. A
read takes the account and the bump. Neither original seed account needs
to return after initialization. The program stages and validates the new
body before replacing any bytes.

The [origin verifier](../../crates/hopper-runtime/src/layout/origin.rs)
checks at compile time whether the fixed prefix is followed by adjacent
stored fields. Each length must meet the Solana limit independently.
It can then submit the contiguous bytes as one input to SHA-256. The
original seed boundaries remain available to check higher bumps.
Noncontiguous fields, paired numbers and single stored keys use the
existing derivation path.

Use this conversion only for an address-bound managed origin whose new
body frees at least eight bytes. The nine-byte counter has no redundant
amount to reclaim. A legacy short tag alone cannot authenticate its
origin. Snapshot readers must switch to `Revision::decode`. That method
checks structure, while on-chain methods also verify the owner and PDA.
The original generated decoder describes version one.

## Rejected variants

| Change | ELF bytes | Init CU | Upgrade CU | Read CU | Update CU | Settle CU | Final read CU |
|---|---:|---:|---:|---:|---:|---:|---:|
| Share the PDA verifier | 8,840 | 1,413 | 474 | 431 | 466 | 464 | 429 |
| Share decoding and PDA verification | 10,688 | 1,415 | 466 | 442 | 480 | 480 | 441 |
| Inline decoding and PDA verification | 11,880 | 1,415 | 464 | 418 | 456 | 452 | 417 |
| Borrow both keys as separate hash inputs | 10,376 | 1,415 | 468 | 446 | 482 | 481 | 421 |
| Share verification with adjacent inputs joined | 8,792 | 1,413 | 477 | 434 | 469 | 467 | 432 |

Each build ran the same lifecycle and refused 934 bad calls. The smallest
one made the upgrade and final read more expensive. There is no peer
ceiling for these operations. The retained build reduced ELF and four
instruction costs with no increase on either remaining instruction.
The hash-input experiments used unoptimized host build dependencies.
The target profile was unchanged. The control matched all CU and size
readings. Both retained builds were measured under the normal profile.

## Verification

Mollusk rejected every flipped bit of both current layout IDs, malformed
lengths, altered keys, wrong signers, unauthorized writes, invalid
transitions and nonzero reserve bytes. The bump sweep exercised 130
on-curve and 124 lower off-curve candidates on the initial upgrade and
both reads. The [host tests](../../tests/managed_revisions.rs) also cover
both paired widths, retained bumps, held borrows and unchanged bytes
after failed transformations and field checks.

The workspace passed 3,694 tests including trybuild, with 156 ignored.
Documentation passed 17 tests with 304 ignored. Strict Clippy,
formatting, API locks for 28 packages, unsafe comments and the map of
1,096 unsafe sites passed. Miri passed 26 tests and Tree Borrows passed
16. Kani verified 21 runtime harnesses, including the bounds and
adjacency proof for two stored fields. Five fuzz targets completed
13-second runs each. These checks cover the runtime changes. The
separate native Kani suite and devnet were outside this replay.

## Replay

Agave 4.5.0, Mollusk 0.18.1, cargo-build-sbf 4.6.0, platform-tools v1.57,
sBPF v3, fat LTO and one codegen unit. The fixture checkout is
`565bfc4e43bc8714601a31ea748a5f4c18e58ca9`. The base commit and
working file hashes are recorded in [verification.json](verification.json).
Use absolute paths and fresh output directories.

```sh
python scripts/bench-framework-comparison.py --peer-checkout "$PINA" --out "$GRID"
CARGO_TARGET_DIR="$HOST" python audit/managed-revision-2026-12-17/check.py --source --grid "$GRID" --peer-checkout "$PINA" --out "$OUT"
cargo test --locked -p hopper-lang --features proc-macros --test managed_revisions --test managed_layouts --test signer_tail --test layout_lock
```

Run `python audit/managed-revision-2026-12-17/check.py` to check saved
records. Pass `--grid "$GRID" --out "$OUT"` to compare an existing replay.
