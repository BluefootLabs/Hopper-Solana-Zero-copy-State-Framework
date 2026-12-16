# Fixed account headers · December 15, 2026

[All peers and instructions](scorecard.md) · [28 builds](builds.json) · [CU and accounts](flows.json) · [Counter variants](results.json) · [Checks](verification.json)

Four of the five accounts save 1 byte and 2,575 lamports each compared with
[December 14](../header11-2026-12-14/dispatch/README.md). Eleven instructions
cost less. The other six cost the same. The vault lost 24 bytes of code
and treasury lost 104. Hello and the default counter kept their binaries.

| Account | Previous bytes | Current bytes | Minimum lamports | Smallest peer bytes | Peer minimum lamports |
|---|---:|---:|---:|---:|---:|
| Counter | 20 | 20 | 381,100 | 10 | 355,350 |
| Vault | 60 | 59 | 481,525 | 50 | 458,350 |
| Treasury | 95 | 94 | 571,650 | 85 | 548,475 |
| Member | 94 | 93 | 569,075 | 84 | 545,900 |
| Proposal | 158 | 157 | 733,875 | 148 | 710,700 |

The default counter costs 328 CU to update. Recording the authority on
the account brings updates to 166 CU for 51 bytes and 460,925 lamports.
The authority occupies 32 bytes and the header saves one. All three
stored-seed counter variants lost eight ELF bytes and one update CU.

| Program | Previous ELF | Current ELF | CU before → after |
|---|---:|---:|---|
| Hello | 736 | 736 | Checked 112 |
| Counter | 3,344 | 3,344 | Initialize 1,447, increment 328 |
| Vault | 6,336 | 6,312 | Initialize 1,355, deposit 1,235 → 1,234, withdraw 87 → 86, close 120 → 119 |
| Treasury | 18,360 | 18,256 | Initialize 1,389, guardian 75 → 74, pause 64 → 63, deposit 1,217 |
| Treasury members | | | Add 1,455 → 1,454, update 126 → 124, remove 189 → 187 |
| Treasury proposals | | | Create 1,537 → 1,535, approve 173 → 170, execute 219 → 216 |

Hopper wins or ties 16 of 17 CU rows, one of four ELF sizes and zero
of five account sizes. Pause now leads Quasar master by 1 CU. Deposit
ties Quasar 0.2. Pinocchio r2 uses 120 CU with the same hello checks
as Hopper's 112. The log-only implementations both use 105 CU.

## Encoding and compatibility

For a new nonempty fixed layout at schema epoch one, `#[account(fixed_header)]`
puts the discriminator in byte 0 and the version in the low six bits of
byte 1. The upper two bits hold the epoch. The program writes one,
accepts zero as the initial epoch and refuses two or three. A checked
unaligned 16-bit read masks only bit 6 of byte 1. Bytes 2 through 9
must match all eight bytes of the fingerprint, which has its own hash
domain. The body starts at byte 10. Versions 64 through 255 automatically
use the 11-byte encoding. The explicit `header11`, `header12` and standard
16-byte formats keep their offsets. Changing an existing wire layout
requires a migration.

The [macro](../../crates/hopper-macros-proc/src/state.rs) rejects dynamic,
indexed, compact and later-epoch combinations. The [runtime](../../crates/hopper-runtime/src/layout.rs)
keeps the alias check for potentially overlapping identities when fingerprint
offsets differ. All seeded records use tag 0x5d. A discriminator alone cannot
identify the seed block. Keeping the full fingerprint and the stored authority
protects the address check when a seed comparison replaces a hash. The 9-byte
gap on the four seeded records consists of the control byte and fingerprint.
The counter keeps a separate epoch byte as well.

## Trials

We compared assembling the prefix from two bytes with a single checked
word read, then tested different placements for failure handling. The
[unseeded counter patch](counter10.patch) reproduces the 19-byte counter
and its verifier offsets. Apply it to a separate checkout for these trials.
The other patches below apply alongside it. Use `--allow-regression` only
to record a diagnostic run with changed offsets. Each linked directory
also contains `builds.json` and `results.json`.

| Trial | Counter / vault / treasury ELF bytes | Decision |
|---|---|---|
| [Assemble two bytes](byte-loads/flows.json) · [patch](byte-loads/variant.patch) | 3,360 / 6,384 / 18,568 | Increment rose to 330 CU. All three programs grew. |
| [Checked word](word-load/flows.json) · [replays](word-load/replays.json) | 3,336 / 6,312 / 18,256 | Increment fell to 327 CU. Bad discriminator and version rose from 38 to 39 CU. Bad fingerprint bytes rose from 41 to 42 CU. |
| [Cold header error](cold-header/flows.json) · [patch](cold-header/variant.patch) | 3,336 / 6,312 / 18,256 | Same measurements as the checked word. The earlier projection check handles short bodies. |
| [Separate projection error](projection/flows.json) · [patch](projection/variant.patch) | 3,344 / 6,336 / 18,472 | Increment fell to 326 CU. Treasury grew by 112 bytes. |
| [Separate plain layout error](plain-guard/flows.json) · [patch](plain-guard/variant.patch) · [replays](plain-guard/replays.json) | 3,344 / 6,312 / 18,232 | The new truncated-account case cost 36 CU against 35. Rejected. |

The retained fixtures use the word reader on layouts with declared seeds.
The default counter retains `header11`. No new fence or error-path hint
is required. The new truncation check remains in [counter_frame.rs](../../bench/framework-comparison/verifier/tests/counter_frame.rs).

## Reproduction

Follow the [benchmark commands](../../bench/framework-comparison/README.md).
Hopper working tree based on `cac37fd5be4912f64d697c6f44364d57da0ff5e9`,
Pina fixtures `565bfc4e43bc8714601a31ea748a5f4c18e58ca9`, Rust 1.99.1,
cargo-build-sbf 4.6.0, platform-tools v1.57, sBPF v3, fat LTO, one codegen
unit, optimization level 3, overflow checks off. Both verifiers used
Mollusk 0.18.1 with Agave 4.5.0 and the [observed rent schedule](../network-2026-12-14/README.md).
The scorecard combines 28 rebuilt fixtures with the unchanged
[19 additional measurements](../agave-4.5-2026-12-14/extensions.json)
on the same toolchain. [Peer commits and releases](../agave-4.5-2026-12-14/refs.json)
come from the December 14 survey.

[Previous binaries](control-replays.json) and [retained binaries](refusals.json)
ran the same 25 counter and 32 vault permission cases. All returned the
same results at the same CU. Each run checked state against a second
binary of its own format and required unchanged accounts after refusals.
The vault's successful creation has a different allocation and fingerprint
between formats. The comparison across formats matches status and CU.
The [counter diagnostic](plain-guard/replays.json) uses its own offsets
and reports the packed epoch separately.

## Generated client

The initial TypeScript decoder read the version from the whole control
byte when asserting an account layout. For version 1 it rejected the
newly initialized byte 65. The generated assertion now masks only the
legacy epoch bit. Run `python audit/fixed-header-2026-12-15/client/verify.py`
with Rust 1.99.1 and Node 22.16.0. It generates the decoder, removes an
unused web3 import and exercises all 256 control bytes, each fingerprint
byte, the discriminator and every short length. The output passes for
control bytes 1 and 65 and refuses the other 254.

## Verification

All 28 builds and the local hello and counter variants matched across
three runs, including the rebuild after correcting the TypeScript generator.
The [verification record](verification.json) includes lock and source hashes,
3,595 workspace tests passed and 144 ignored, 16 documentation tests
passed and 304 ignored. Trybuild, five compiler cases, formatting across
123 packages and Clippy with warnings denied passed. The 24 compiled
checks also passed against each archived header format.

Miri passed 70 Tree Borrows checks, two error ABI tests and the four new
fixed-layout tests. Kani verified 12 runtime and 74 SPL harnesses. The
[1,264 native proofs](../header12-2026-12-14/verification.json) were reused
after checking all 45 source file hashes. Five fuzz targets completed
93,687,195 executions. The new header's symbolic proof checks each
field and short input independently of the implementation's mask.
