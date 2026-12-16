# hopper-macros

Seeded initialization can pair a final `u64` with an immutable `u64`
argument. `seed_pair` selects the allocation before rent is calculated.
The PDA always signs with the original eight bytes. The companion value
stays outside the signing seeds. The bump ends both account forms.
[Example](../../docs/WRITING_HOPPER_PROGRAMS.md#pair-a-number-with-an-immutable-value)

The `tag9` account option keeps all eight fingerprint bytes. The
first field starts at byte 9. With stored seeds, omit the discriminator.
The derive requires version one and schema epoch one.
Use the generated field offsets when reading a bump or writing state.
[Tag limits and migration](../../docs/WRITING_HOPPER_PROGRAMS.md)

The `tag0` option stores no header at all. The first field starts at
byte zero and the account has exactly the layout's length.
[No header](../../docs/WRITING_HOPPER_PROGRAMS.md#leave-the-header-out)

For a derived PDA with a dedicated creation call, `hopper_init!` computes the rent
shortfall beside the signed creation call. Contexts that share the creation code also
share the out-of-line calculation. Both accept a prefunded account and transfer
only what it lacks. [Measured programs and tests](../../audit/binary-size-2026-12-15/README.md)

[![Crates.io](https://img.shields.io/crates/v/hopper-macros.svg)](https://crates.io/crates/hopper-macros)
[![Docs.rs](https://img.shields.io/docsrs/hopper-macros)](https://docs.rs/hopper-macros)

Declarative macros for the Hopper zero-copy state framework. All macro_rules!, no proc macros. You can build a full Hopper program without ever touching a derive or attribute macro.

## Value validation (0.6)

`hopper_layout!` and `hopper_interface!` implement `Pod::validate_value` by
checking each declared field. Nested arrays, enums, options, and layouts compose
through the same representation checks as the proc-macro authoring path. This
does not change account loading, layout fingerprints, header checks, or
application authorization.

## Core macros

hopper_layout!: Define a zero-copy account layout with auto-generated header, SHA-256 fingerprint, and tiered load methods.

hopper_register_discs!: Assert discriminator uniqueness across a program.

hopper_check!: Composable constraint checks with clear error messages.

hopper_validate!: Validation combinator blocks.

hopper_error!: Define program error codes.

hopper_require!: Assert-or-error shorthand.

hopper_init!: Account initialization with header write.

hopper_close!: Account closure with lamport drain.

hopper_verify_pda!: PDA verification using a layout's cached bump offset.

hopper_invariant!: Inline invariant check runner.

hopper_segment!: Define typed segment regions within an account.

hopper_virtual!: Map state across multiple accounts.

hopper_interface!: Cross-program account reading by fingerprint. The layout's
name is part of the fingerprint: `pub struct VaultView as Vault` names the local
type `VaultView` and fingerprints it as the `Vault` layout it reads.

hopper_accounts!: Declare typed account context structs.

hopper_manifest!: Generate a `LayoutManifest` constant for schema tooling.

hopper_assert_compatible!: Compile-time layout compatibility assertion.

hopper_assert_fingerprint!: Compile-time fingerprint equality assertion.

const_assert_pod!: Compile-time checks for manual Pod implementations.

Instruction-routing macros such as hopper_dispatch!, hopper_dispatch_lazy!, and hopper_dispatch_8! live in hopper-systems (lib name `hopper_core`). The `hopper-lang` facade re-exports hopper_dispatch! at its root; the other two are reachable as `hopper::hopper_core::hopper_dispatch_lazy!` and `hopper::hopper_core::hopper_dispatch_8!`.

## License

Apache-2.0. See [LICENSE](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/LICENSE).
