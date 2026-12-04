# Canonical PDA regression

One fixture compares runtime canonical search, a `canonical_pda!` constant,
generated context binding, explicit repeated validation, public per-field
validation, typed binding and typed seed helpers. Every mode must accept the
SDK-derived canonical address and bump. Every other bump, every valid
noncanonical off-curve address, and an unrelated address must be rejected.
The canonical comparison checks complete account snapshots after every
invocation. Modes 9 and 10 compare constant-address validation with the
runtime search; modes 11 and 12 compare repeated derivation with fused
composite binding.

Modes 13 through 15 create a layout that declares an authority seed, then
compare optional typed binding through stored provenance and the hash-based
stored-bump path. Both read paths check the same initialized layout and
program owner. The verifier checks CU ordering, valid and omitted optionals,
wrong authorities, owners, layouts and bumps, plus wiped or mismatched
stored seeds on the provenance path. The provenance check relies on the
program preserving the seed block established at creation.

Mode 3 deliberately calls validation before binding. It is a synthetic
repeated-work comparison, not a measurement of a historical Hopper binary.
The fixture has no application mutations and does not measure a complete
protocol or rank frameworks. Literal address checks do not replace ownership,
layout, signer or writable validation in application code.

```powershell
cargo build-sbf --manifest-path bench/canonical-pda/program/Cargo.toml --tools-version v1.54 --arch v0 --sbf-out-dir target/hopper/canonical-pda/v0 -- --locked
$env:HOPPER_CANONICAL_PDA_SBF = 'target/hopper/canonical-pda/v0/hopper_canonical_pda_fixture.so'
cargo test -p hopper-framework-verifier --test canonical_pda_sbf --locked -- --ignored --nocapture
```

The test is ignored by the generic host suite because it requires a compiled
SBF ELF. Build and invoke it explicitly for binary-backed validation.

## Static address disjointness

The two isolated alias builds bind the same required and optional typed
accounts. Both pin their keys and check privileges, owner and layout.
The general build uses named constants, which retain a runtime alias
comparison. The fixed build uses the absolute address literals recognized
by the derive. The compiler proves the addresses unequal and removes
the independent alias comparison.

Build both with the same toolchain, architecture and features:

```powershell
cargo build-sbf --manifest-path bench/canonical-pda/program/Cargo.toml --tools-version v1.54 --arch v3 --sbf-out-dir target/hopper/alias/general -- --locked --features alias-checks
cargo build-sbf --manifest-path bench/canonical-pda/program/Cargo.toml --tools-version v1.54 --arch v3 --sbf-out-dir target/hopper/alias/fixed -- --locked --features fixed-alias-checks
$env:HOPPER_ALIAS_GENERAL_SBF = 'target/hopper/alias/general/hopper_canonical_pda_fixture.so'
$env:HOPPER_ALIAS_FIXED_SBF = 'target/hopper/alias/fixed/hopper_canonical_pda_fixture.so'
cargo test -p hopper-framework-verifier --test optional_alias_size_sbf --locked -- --ignored --nocapture
```

Both binaries must accept distinct and omitted optional accounts, refuse
duplicates, wrong keys, foreign owners and invalid layout fingerprints,
and leave account snapshots unchanged. The fixed binary must use fewer
compute units and be smaller. A duplicate of statically distinct roles
fails its address constraint instead of the independent alias guard.

## Cross-composite disjointness

The composite variants bind two independently declared typed contexts.
The general variant retains a cross-group alias pair. The fixed variant
proves their addresses unequal while evaluating the group plan, so its
residual pair table is empty. The same field-level checks remain.

```powershell
cargo build-sbf --manifest-path bench/canonical-pda/program/Cargo.toml --tools-version v1.54 --arch v3 --sbf-out-dir target/hopper/composite-alias/general -- --locked --features composite-alias-checks
cargo build-sbf --manifest-path bench/canonical-pda/program/Cargo.toml --tools-version v1.54 --arch v3 --sbf-out-dir target/hopper/composite-alias/fixed -- --locked --features fixed-composite-alias-checks
$env:HOPPER_COMPOSITE_ALIAS_GENERAL_SBF = 'target/hopper/composite-alias/general/hopper_canonical_pda_fixture.so'
$env:HOPPER_COMPOSITE_ALIAS_FIXED_SBF = 'target/hopper/composite-alias/fixed/hopper_canonical_pda_fixture.so'
cargo test -p hopper-framework-verifier --test composite_alias_size_sbf --locked -- --ignored --nocapture
```

The compiled test requires the fixed variant to use fewer compute units
and fewer ELF bytes. Both variants refuse duplicate, missing, read-only,
wrong-key, wrong-owner and wrong-layout accounts without changing their
snapshots.

## Layout disjointness

The layout variants bind two writable typed accounts with the same owner
and header checks. The general variant types both roles `Config`, so the
header checks cannot tell the accounts apart and the binder compares them.
The proved variant types the second role `Ledger`, a layout with the same
fields and another identity. No account passes both header checks, and
the comparison is not emitted. Both variants spell the second type
`Second`; the decision comes from the layout identities the compiler
evaluates, not from the name.

```powershell
cargo build-sbf --manifest-path bench/canonical-pda/program/Cargo.toml --tools-version v1.54 --arch v3 --sbf-out-dir target/hopper/layout-alias/general -- --locked --features layout-alias-checks
cargo build-sbf --manifest-path bench/canonical-pda/program/Cargo.toml --tools-version v1.54 --arch v3 --sbf-out-dir target/hopper/layout-alias/proved -- --locked --features proved-layout-alias-checks
$env:HOPPER_LAYOUT_ALIAS_GENERAL_SBF = 'target/hopper/layout-alias/general/hopper_canonical_pda_fixture.so'
$env:HOPPER_LAYOUT_ALIAS_PROVED_SBF = 'target/hopper/layout-alias/proved/hopper_canonical_pda_fixture.so'
cargo test -p hopper-framework-verifier --test layout_alias_size_sbf --locked -- --ignored --nocapture distinct_layouts_reduce_typed_bind
```

Add `composite-layout-alias-checks` to both feature lists for the same
two roles in two `#[composite]` groups, point
`HOPPER_COMPOSITE_LAYOUT_ALIAS_GENERAL_SBF` and
`HOPPER_COMPOSITE_LAYOUT_ALIAS_PROVED_SBF` at the results, and run
`distinct_layouts_reduce_cross_group`.

The test requires the proved variant to use fewer compute units and
fewer ELF bytes. Both variants refuse a repeated, missing, read-only,
foreign-owned or wrongly stamped account without changing a snapshot.
The general variant refuses the repeated account at the alias guard, the
proved one at the second role's header check.
