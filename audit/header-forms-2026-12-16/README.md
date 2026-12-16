# Accounts with no header, December 16, 2026

[Results](results.json) · [Grid flows](flows.json) · [Builds](builds.json) · [Deployment copies](packed.md) · [Devnet run](devnet.json)

The five fixture accounts stopped storing a header. Each is now one byte
smaller than the smallest account any measured peer uses for the same
state. Every program that took the change got smaller and none of its
instructions got slower.

| Account | Nine-byte header | No header | Smallest peer |
|---|---:|---:|---:|
| Counter | 18 | 9 | 10 |
| Vault | 58 | 49 | 50 |
| Treasury | 93 | 84 | 85 |
| Member | 91 | 82 | 83 |
| Proposal, short | 146 | 137 | 138 |

The member and proposal peer cells are the local r2 controls with
matching packing from the [earlier record](../account-tail-2026-12-15/README.md).
The pinned r2 fixtures use 84 and 148 bytes. At 2,575 lamports a byte
the nine bytes are 23,175 lamports an account.

## What names an account

An account with a header carries the layout's fingerprint in its first
nine bytes. Without one, something else has to say which layout the
bytes are. There are three forms.

| Declaration | What is stored | What names the layout |
|---|---|---|
| `tag0, bind = b"word"` | Fields only | The address. Its first seed is the word and the eight fingerprint bytes. |
| `tag0, seeds = [..]` | Fields, seeds, one tag byte | Exact length, the seeds and the last byte: the high bit and six fingerprint bits. |
| `tag0, keep_bump, seeds = [..]` | Fields, seeds, bump, one tag byte | The same, and the account can sign with the bump it keeps. |

All three load on the exact length. `#[program]` compares every layout
its contexts name while the program builds. Two layouts that one
account's bytes could satisfy stop the build, and `salt = 1` on either
moves its tag. The comparison costs no bytes in the program.

What is given up is the stored fingerprint. A bound account carries all
64 bits in its address. A tagged account carries six in its last byte
and relies on its length, its seeds and the comparison for the rest.
Neither form migrates in place, because nothing in the account holds a
version. `migrate_layout` and the epoch migrations refuse such a layout.
The canonical and quoted counters keep the nine-byte header.

## Before and now

Same programs, same inputs, same compiler. Before is the nine-byte
header in the [previous record](../account-tail-2026-12-15/README.md).

| Program | ELF bytes before | ELF bytes now | CU before | CU now |
|---|---:|---:|---|---|
| Counter | 3,200 | 3,128 | 1,447 / 325 | 1,444 / 320 |
| Stored-authority counter, any bump | 3,008 | 2,952 | 1,457 / 165 | 1,454 / 161 |
| Vault | 5,960 | 5,928 | 1,355 / 1,233 / 85 / 107 | 1,352 / 1,230 / 81 / 104 |
| Treasury | 18,128 | 17,416 | 1,389 / 73 / 62 / 1,215 / 1,453 / 121 / 1,552 / 174 / 252 / 175 | 1,385 / 69 / 58 / 1,214 / 1,446 / 113 / 1,542 / 167 / 230 / 167 |

The treasury columns run in the order of the grid below. Hello stores
no account and is unchanged at 736 bytes and 112 CU.

When these builds were first measured, the driver's regression check
still read the run of [December 15](../member-storage-2026-12-15/README.md),
where a proposal was 156 bytes. Against that run three proposal steps
are higher: create 1,531 to 1,542, approve 166 to 167 and execute 212
to 230. They rose when the proposal took its packed pair, which the
previous record measured at 1,552, 174 and 252. These builds lower all
three from there, and their first run was recorded with
`--allow-regression` for that reason. The run in this record was made
from the commit that holds the source, with `--require-clean` and
without that flag. Every figure is the one the first run gave.

## The grid

Seven builds of each program on one compiler and one test VM. The peer
fixtures come from the pinned checkout. Only Hopper's rows changed in
this run.

### Hello

| Framework | ELF bytes | hello |
|---|---:|---:|
| Hopper | 736 | 112 |
| Pinocchio | 2,520 | 111 |
| Pina | 912 | 130 |
| Pina option | 704 | 112 |
| Quasar 0.2 release | 1,248 | 119 |
| Anchor 1.2.2 | 63,536 | 362 |
| Anchor 2 RC4 | 2,416 | 158 |

### Counter

| Framework | ELF bytes | initialize | increment | counter bytes |
|---|---:|---:|---:|---:|
| Hopper | 3,128 | 1,444 | 320 | 9 |
| Pinocchio | 5,336 | 1,489 | 1,719 | 10 |
| Pina | 4,256 | 1,484 | 342 | 10 |
| Pina option | 3,896 | 1,494 | 342 | 10 |
| Quasar 0.2 release | 10,568 | 3,447 | 338 | 10 |
| Anchor 1.2.2 | 139,192 | 12,609 | 2,814 | 17 |
| Anchor 2 RC4 | 8,216 | 3,556 | 640 | 24 |

### Vault

| Framework | ELF bytes | initialize | deposit | withdraw | close | vault bytes |
|---|---:|---:|---:|---:|---:|---:|
| Hopper | 5,928 | 1,352 | 1,230 | 81 | 104 | 49 |
| Pinocchio | 8,096 | 1,393 | 2,837 | 1,656 | 1,675 | 50 |
| Pina | 7,424 | 1,399 | 1,474 | 284 | 300 | 50 |
| Pina option | 7,504 | 1,408 | 1,467 | 284 | 300 | 50 |
| Quasar 0.2 release | 14,240 | 2,104 | 1,443 | 285 | 254 | 50 |
| Anchor 1.2.2 | 155,984 | 6,690 | 4,569 | 2,989 | 2,797 | 57 |
| Anchor 2 RC4 | 36,744 | 2,179 | 2,342 | 588 | 577 | 64 |

### Treasury

| Framework | ELF bytes | init_treasury | set_guardian | set_paused | deposit | add_member | update_member | create_proposal | approve_proposal | execute_proposal | remove_member | treasury bytes | member bytes | proposal bytes |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Hopper | 17,416 | 1,385 | 69 | 58 | 1,214 | 1,446 | 113 | 1,542 | 167 | 230 | 167 | 84 | 82 | 137 |
| Pinocchio | 21,632 | 1,437 | 1,677 | 87 | 1,259 | 3,090 | 3,349 | 3,150 | 3,378 | 3,440 | 3,353 | 85 | 84 | 148 |
| Pina | 22,424 | 1,419 | 269 | 82 | 1,273 | 1,665 | 526 | 1,760 | 595 | 653 | 605 | 85 | 84 | 148 |
| Pina option | 21,824 | 1,428 | 270 | 83 | 1,267 | 1,674 | 527 | 1,772 | 596 | 654 | 605 | 85 | 84 | 148 |
| Quasar 0.2 release | 33,536 | 1,835 | 263 | 65 | 1,217 | 2,826 | 537 | 2,579 | 621 | 683 | 584 | 85 | 84 | 148 |
| Anchor 1.2.2 | 229,448 | 5,525 | 3,169 | 1,567 | 3,177 | 11,556 | 5,095 | 10,597 | 5,586 | 7,414 | 5,808 | 92 | 91 | 155 |
| Anchor 2 RC4 | 65,704 | 1,935 | 612 | 147 | 1,912 | 3,201 | 1,188 | 3,004 | 1,306 | 1,374 | 1,224 | 96 | 96 | 160 |

Hopper has the smallest account in every column and the lowest figure
for every instruction except hello. Pinocchio's hello takes 111 CU and
logs without checks. Hopper's takes 112 and checks the instruction tag,
the account count and the signature first. The Pina option's hello is
also 112 CU, in 704 bytes against Hopper's 736. Every other ELF column
is Hopper's.

## Deployment copies

Every image of the run was packed again with `hopper pack` from this
checkout: the seven grid builds of each program, the optional peer
builds the earlier records name by hash, and the local rows. Of 58
images, 51 are images the
[earlier record](../account-tail-2026-12-15/packed.md) packed, and each
packs to the same copy now. The seven that changed are Hopper's.

| Program | Packed, nine-byte header | Packed, no header | Lowest packed peer | CU, no header |
|---|---:|---:|---:|---|
| Hello | 384 | 384 | 240 (log only) | 112 |
| Counter | 2,752 | 2,680 | 2,760 | 1,441 / 317 |
| Vault | 5,400 | 5,400 | 5,520 | 1,348 / 1,227 / 80 / 102 |
| Treasury | 17,432 | 16,904 | 18,920 | 1,381 / 67 / 57 / 1,211 / 1,442 / 111 / 1,538 / 165 / 229 / 165 |

The lowest packed peer is Pinocchio r2 in every row. For the treasury
it is the r2 control with packed permissions. Packed, Hopper has the
smallest counter, vault and treasury and the lowest figure for all 16
of their instructions. The any-bump counter packs to 2,552 bytes and
updates in 160 CU. [Every row](packed.md)

[deploy.py](deploy.py) measured the copies, and `deploy.py check` holds
[the file](deployments.json) and the table to this run's results and to
the earlier record.

The two r2 controls with matching packing were built again from the
pinned checkout and the patches in the earlier record. Both ELFs have
the hashes that record names, at 19,728 and 20,336 bytes, and both pack
to the copies it names, at 18,920 and 19,496 bytes.

## The stipend

The [stipend](../../bench/framework-comparison/programs/stipend/hopper/src/lib.rs)
is the fixture for `keep_bump`. An account at a program address keeps
its seeds and its bump, holds the authority over a token purse nobody
has a key for, and signs each transfer out of it. It is Hopper's own
program. No peer row exists for it.

| Form | Account bytes | ELF bytes | open | draw |
|---|---:|---:|---:|---:|
| Nine-byte header | 58 | 5,304 | 1,365 | 1,295 |
| No header, bump kept | 50 | 5,272 | 1,362 | 1,290 |

The token program's transfer is 105 CU of each draw.

## Tools and clients

Every tool that reads a manifest takes the form from the rows: a first
field at byte zero means no header, and a last row named `tag` gives
the final tag. The manifest adds `headerLen` and `finalTag` for these
layouts only, so a manifest written before this change reads the same.

| Check | Result |
|---|---|
| Schema crate, with ten new tests for these layouts | Passed |
| Macro rows, descriptor and creation bytes against the schema reader | Passed, 3 tests |
| CLI unit tests, including `manager accounts` list, read, identify and decode | Passed, 364 tests |
| Compiled vault, treasury and stipend suites with `--features header0` | Passed |
| Python client, decoding real account bytes and refusing wrong ones | Passed |
| C header under `-std=c11 -Wall -Wextra -Wshadow -Wconversion -Werror -pedantic` | Passed |
| TypeScript client for web3.js, strict, compiled and run | Passed |
| TypeScript client for Kit, strict, compiled, decoders run | Passed |
| Go client: `gofmt`, `go vet`, `go test` | Passed |
| Kotlin client with warnings as errors, run | Passed |
| Rust client under `clippy -D warnings`, run | Passed |
| Codama IDL read by the Codama library, rendered, compiled, and its decoders compared with Hopper's Kit client | Passed, 5 of 5 accounts |
| Every client of 28 manifests without the form against an earlier round's output | Same bytes, but for three comment lines reworded before this change |
| Anchor IDL read by Anchor's TypeScript library, `@coral-xyz/anchor` 0.32.1 and `@anchor-lang/core` 1.2.2 | Passed, 12 IDLs, 44 instructions built, 4 of 4 accounts with no header decoded |

The checks found two faults, both fixed. A bound layout has no tag to
compare, so its generated C assert left a parameter unused and the
strict build stopped. The generator now marks it used. The Codama IDL
listed the closing tag as a field the caller had to supply. It now
carries its value as a default, and the rendered encoder writes it.

The Anchor IDL output was read by both versions of Anchor's TypeScript
library. Of 29 manifests in the workspace, `hopper schema export
--anchor-idl` writes a complete IDL for 12. It refuses the other 17,
which use remaining-account contracts, Hopper wire encodings, or seeds
and addresses an Anchor IDL cannot state. For the 12, the library
builds all 44 instructions with the data bytes, account metas, fixed
addresses and derived addresses the manifest gives. In the test program
for these layouts it decodes the four accounts with no header from
their bytes. The fifth account there keeps a 16-byte header, which
Anchor's decoder does not read.

The test program for these checks has no instructions, so its Rust
client was linted with the two unused instruction imports allowed.

## Devnet

The ELFs of this run ran on public devnet at finalized commitment. Each
lane deploys fresh programs, compares the deployed bytes with the local
ELF before and after, and reads every account back.

| Lane | Transactions | Checks | CU compared with the test VM |
|---|---:|---:|---|
| Hello and five counters | 32 | 53 | 18 compared, 18 equal |
| Vault and treasury | 7 | 19 | 6 compared, 6 equal |
| Stipend | 12 | 15 | open, draw and the token share, all equal |

Every compared instruction costs on the cluster what it costs in the
test VM. The canonical counter searches for its bump, so the cost of
its creation depends on where the bump lands. Its program was deployed
at an address where the payer's canonical bump is 250, the bump the
test VM run searches to, and the creation is 3,040 CU in both.

| Program | Devnet address | ELF bytes |
|---|---|---:|
| Hello, raw | `5DfbWfD2LJEVpnr6ZsvLw97NbHzcqyPR564tSriAFdXE` | 592 |
| Hello | `HGK4kecHEW9FpTEWPkNTLaywmeWm5461rFLkLnYBDVHv` | 736 |
| Counter, raw | `9sAHrgQt6gxPZJQxDU79Xggi8Xok72c8LoKMgMgJTRmC` | 4,680 |
| Counter | `2y1NRfBnqzmWt7ZChx5FwBMpqdfENw3oPhgh4MRefiJf` | 3,128 |
| Counter, canonical bump | `FXV42FXYkLXy2ygYAJWzni3grGxCYuZevwa1yQg8AswJ` | 3,424 |
| Counter, any bump | `EAkj8H4G8uQ9nabeJiEVUiYrQ4xHkCW9DtiNttagf2bq` | 2,952 |
| Counter, quoted rent | `62rZz8ZbAWnFDLoMmvj2a1qQgkueasGV7v2JBexUHM3Q` | 2,776 |
| Vault | `B4rYeBkdJFSWN3ynzDatEBiczGmLkM4Y6fV5We2K2vGy` | 5,928 |
| Treasury | `BLdbngqE7dCsT8uKEJ7WyyNNESWZCY5tC7gJzikm4Hwp` | 17,416 |
| Stipend | `DvWeh9KBktXRgSzhDSoLbUvUqnP5VhnEdAEE7iobN9ku` | 5,272 |

The counter account is 9 bytes and holds 352,775 lamports. The any-bump
counter is 41 bytes with final tag `0x9e`. A second one was created at
a lower bump, at an address that had been sent 329,600 lamports first,
and the first was incremented by a version 1 transaction. The vault is
49 bytes and 455,775 lamports, the treasury 84 bytes and 545,900.

The stipend lane used the cluster's own SPL Token program. It opened a
stipend at bump 253 and one at bump 251 and drew from both. Seven
refusals left the stipend, the purse and the wallet unchanged: a zero
draw, a draw over the limit, a draw when spent, another signer, a
missing signature, a purse under another authority, and a creation at
an address the seeds do not give.

## What this run is not

The builds, the grid and the compiled suites ran with a clean tree from
commit `e71f34313c736b044d446ca5796fa08d1cafd537`. The devnet lanes ran from
`295b22e5207d18363d81b0491bfa91e84f289225`, which changed only the fixtures
runner. `results.json` and `devnet.json` name both.

The optional peer builds were not built again. They are the images the
earlier records name by hash, packed again here.

Anchor's Rust `declare_program!` was not run on the exported IDL.

The comparison covers the layouts a program's typed contexts name. A
handler that loads an account by hand is outside it. Nothing yet stops
an upgrade from changing a tagged layout under live accounts, other
than the length and the six tag bits.

## Reproduce

Use the locked workspace and the Pina checkout at
`565bfc4e43bc8714601a31ea748a5f4c18e58ca9`. The compiler was
`cargo-build-sbf` 4.6.0 with platform-tools v1.57, Rust 1.99.1, sBPF
v3, fat LTO, one codegen unit, opt-level 3 and release overflow checks
off. Mollusk 0.18.1 used Agave 4.5.0. Rent is 2,575 lamports a byte
with the runtime's 128-byte overhead.

```sh
out=target/header-forms
python scripts/bench-framework-comparison.py --peer-checkout "$PINA" --out "$out"
python scripts/bench-framework-comparison.py --check-docs
python scripts/test-framework-comparison.py
cargo test --locked -p hopper-schema --test headerless_layouts
cargo test --locked -p hopper-lang --features proc-macros --test headerless_layouts

cargo-build-sbf --tools-version v1.57 --lto --arch v3 \
    --manifest-path bench/framework-comparison/programs/stipend/hopper/Cargo.toml
export HOPPER_VAULT_FIXTURE_SBF="$PWD/$out/grid/vault/hopper/vault_hopper.so"
export HOPPER_TREASURY_FIXTURE_SBF="$PWD/$out/grid/treasury/hopper/treasury_hopper.so"
export HOPPER_STIPEND_FIXTURE_SBF="$STIPEND_ELF"
cargo test --locked -p hopper-framework-verifier --features header0 \
    --test stipend_fixture_sbf -- --ignored
```

`STIPEND_ELF` is the `stipend_hopper.so` the build writes. The vault
and treasury suites take the same feature and their own variable. Some
of their tests compare against an older build and need its ELF as well.

```sh
python audit/header-forms-2026-12-16/deploy.py check
```

`deploy.py measure` packs and measures the copies again. It takes the
CLI, the observer and verifier binaries, the run folder, the links
`../gate-calls-2026-12-15/link.py` builds and the folders of optional
images, and prints the order with no arguments.

The three devnet runners are `scripts/test-framework-fixtures-devnet.py`,
`scripts/test-vault-treasury-devnet.py` and
`scripts/test-stipend-devnet.py`. Each asks for a committed tree and a
funded devnet payer, and prints its arguments with `--help`.
