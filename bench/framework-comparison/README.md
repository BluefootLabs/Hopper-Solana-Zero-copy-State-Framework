# Compiled program fixtures

This directory contains Hopper hello/counter workloads and the host-side
`hopper-framework-verifier` crate. The verifier also runs actual-ELF regression
suites for token escrow, treasury, multisig, mint initialization, PDA validation,
and tracked-write behavior.

The [managed-layout replay](../../audit/managed-origin-2026-12-16/README.md)
builds the same handlers with a local macro import and updates only the
new address derivations in a private copy of the observer. It also checks
a signed upgrade of a funded vault.

Run a named suite with its documented ELF environment variables. The suite
checks account state and failures as well as successful execution. The custody
examples link their instructions and test commands from their own READMEs.

For the vault exit comparison, set `HOPPER_VAULT_CONTROL_SBF` to the
previous vault ELF and `HOPPER_VAULT_FIXTURE_SBF` to the new one. Run
`cargo test --locked -p hopper-framework-verifier --test vault_fixture_sbf vault_exit_permissions -- --ignored --nocapture`.
The test compares exact errors, balances, account bytes and CU on 29 inputs.
[Control and results](../../audit/vault-dispatch-2026-12-15/README.md)

## Verify both proposal widths

The treasury fixture uses `seed_pair = amount`. The original number always
signs as eight bytes. The two stored words share six bytes when the number
fits u16 and the amount fits u32. They use sixteen bytes otherwise.
In the current fixture the pair starts at offset 98. The final 33 bytes
hold the treasury address and the tag for that width. The short account
uses 137 bytes and the wide one uses 147. The earlier nine-byte header
puts the pair at offset 107 and ends the account with the bump.

Set `HOPPER_TREASURY_FIXTURE_SBF` to the current treasury ELF and run
`cargo test --locked -p hopper-framework-verifier --features header0 --test treasury_fixture_sbf proposal_ -- --ignored --nocapture`.
The two boundary tests inspect balances, PDA derivation, raw fields, cuts and refusal
cases on Agave 4.5. [Scorecard and matched Pinocchio control](../../audit/account-tail-2026-12-15/README.md)

## Compare the two member formats

Apply [the member-only control patch](../../audit/account-tail-2026-12-15/member-control.patch)
to a separate copy of the current treasury and build it with the same flags.
Both fixtures must use the paired proposal representation.
Use `HOPPER_MEMBER_CONTROL_SBF` for the treasury with separate role and
active bytes. Set `HOPPER_TREASURY_FIXTURE_SBF` to the packed treasury.
Run `cargo test --locked -p hopper-framework-verifier --test treasury_fixture_sbf compare_member_permissions -- --ignored --nocapture`.
Both builds must use the nine-byte header, `tag9` on the three treasury
layouts. The current fixture uses `tag0`. The test checks the previous
and current layouts independently, including rejection across layouts.
[Programs and measurements](../../audit/member-storage-2026-12-15/README.md)

With the current headerless treasury ELF, run
`cargo test --locked -p hopper-framework-verifier --features header0 --test treasury_fixture_sbf approval_count_and_execution -- --ignored --nocapture`.
The fixture counts approvals and rejects only consecutive votes from
the same member. It does not enforce distinct voters. The test alternates
two members to reach all 255 positive counts, checks the exact proposal
before and after payment, and verifies that overflow leaves it unchanged.
[Account and deployment results](../../audit/account-words-2026-12-15/README.md)

Run `vault_lamports_cannot_reconstruct_either_state_word` in
`vault_fixture_sbf` with `HOPPER_VAULT_FIXTURE_SBF` set to the built vault.
It compares deposits with a direct System Program transfer to the same PDA.
[Indexed pages and proposal numbers](../../audit/account-domain-2026-12-15/README.md)
records the separate ledger comparison and both rejected proposal
experiments. The retained treasury test covers 12 nonces through the
overflow at `u64::MAX`.

[Vault histories and deployment comparisons](../../audit/gate-calls-2026-12-15/README.md)

## Check layout identity

With a leading header the counter, vault and treasury suites flip each of
the 64 fingerprint bits. With `--features header0` the vault, treasury
and stipend suites flip each bit of the final tag. To check a valid
tag with a zero retained bump, set `HOPPER_STIPEND_FIXTURE_SBF` to the
current stipend ELF and run
`cargo test --locked -p hopper-framework-verifier --features header0 --test stipend_fixture_sbf -- --ignored --nocapture`.
The verifier checks for `InvalidSeeds` before the signed transfer.
[Results and comparison](../../audit/header-review-2026-12-16/README.md)
The [vault replay](../../audit/layout-lock-2026-12-16/README.md) uses two
unlocked builds with the same tag and different full IDs. Set
`HOPPER_VAULT_FIXTURE_SBF` and `HOPPER_VAULT_RENAMED_SBF` to those
images and run
`cargo test --locked -p hopper-framework-verifier --features header0 --test vault_fixture_sbf same_tag_across_vault_builds -- --ignored --nocapture`.

The treasury suite also swaps intact fingerprints between the three types.
For the [same-PDA test](../../audit/layout-identity-2026-12-15/README.md),
set `HOPPER_LAYOUT_OLD_SBF` and `HOPPER_LAYOUT_NEW_SBF` to two compiled
counter layouts with the same address recipe, tag and length. The test
requires a successful creation by each image and checks both directions.

```sh
cargo test --locked -p hopper-framework-verifier --test layout_identity -- --ignored --nocapture
```

## Run the comparison

Use the pinned Rust toolchain from `rust-toolchain.toml`, Python 3.11 or
later, and a clean checkout of Pina. From the Hopper root run

```sh
cargo install --locked cargo-build-sbf --version 4.6.0
git clone https://github.com/pina-rs/pina.git target/pina
git -C target/pina checkout --detach 565bfc4e43bc8714601a31ea748a5f4c18e58ca9
python scripts/bench-framework-comparison.py --peer-checkout target/pina --out target/comparison
python scripts/bench-framework-comparison.py --check-docs
```

The Pinocchio cross-check uses the same pinned source as the four-workload
grid. A local pair of detached reference crates can also be supplied with
`--reference-dir`. The upstream verifier is instrumented in a temporary
directory using the locked host dependencies in `observer/`. Both verifiers
run Mollusk 0.18.1 with Agave 4.5.0 and check the rent schedule. They must
agree on the compiler outputs, CU and counter allocation.

The builder uses sBPF v3, platform-tools v1.57, fat LTO, one codegen unit,
optimization level 3 and disabled overflow checks for every framework.
The driver checks the 28 grid builds against [the retained measurements](../../audit/header-forms-2026-12-16/README.md).
Local variants, including the stored-authority counter, must also match
or improve on both the retained results and the results at Git HEAD.
Run `python scripts/test-framework-comparison.py` for the offline checks.
Use `--require-clean` for a committed-source capture. `--skip-build` reuses
artifacts for diagnosis and cannot establish source identity.

The [size history](../../audit/binary-size-2026-12-15/sizes.md) reports defaults and optional entrypoints separately. The [scorecard](../../audit/header-review-2026-12-16/scorecard.md) includes both, and [the run with no header](../../audit/header-forms-2026-12-16/README.md#the-grid) lists the pinned grid. Compare checked hello with checked r2 when matching the refusal contract.

The address-hashed counter uses `tag0` with `bind` and stores no header:
byte zero holds the bump and byte 1 starts the count. Its address
derives from a first seed that ends in the layout's fingerprint, which
the driver reads from the ELF. The any-bump counter, the vault and the
three treasury accounts use `tag0` with stored seeds: the fields start
at byte zero and one tag byte closes the account. The stipend adds
`keep_bump`, which keeps the bump before the tag so the account signs.
The canonical and quoted counters keep `tag9`: byte zero is exactly
`0x5d`, the count is at byte 9, the authority at 17 and the bump at 49.
The compiled tests of the verifier take `--features header0` for the
forms with no header. For the previous seeded layouts or the 19-byte
hashed counter, use `--features header10`. For earlier builds select
`--features header11`, `--features header12` or `--features wide-header`
to replay the 11-, 12- or 16-byte formats respectively.

To compare two builds of the same format, set `HOPPER_COUNTER_CONTROL_SBF`
and `HOPPER_COUNTER_FIXTURE_SBF` to the two counter binaries. For the
nine-byte counter, use the following command. It compares the full seed
in the two images, tries a valid PDA for each one-bit change to the
fingerprint and checks the old unbound address.

```sh
cargo test -p hopper-framework-verifier --locked --features header0 --test counter_frame -- --ignored --nocapture
```

For the older builds with a leading header, set the corresponding
`HOPPER_VAULT_CONTROL_SBF` and `HOPPER_VAULT_FIXTURE_SBF` for the vault.
For the earlier 20-byte counter, run only
`counter_frame` with `--features header11` and two matching binaries.
The [comparison](../../audit/seeded-tag-2026-12-15/README.md)
checks the packed layout against the previous run by field and rent boundary. Both suites compare return values and account state, and
fail if any case costs more CU.

```sh
cargo test -p hopper-framework-verifier --locked --test counter_frame --test vault_init_permissions -- --ignored --nocapture
```

For the [stored-authority counter](../../audit/counter-size-2026-12-15/history.md)
with a caller-supplied bump and live rent, compare two builds of the same
layout. The test checks a canonical address and a second valid address,
six starting balances, two rent rates and an incorrect signer. With
`--features header0` it also checks each bit of the final tag on the
41-byte counter. Omit the feature for the 50-byte version.

```sh
HOPPER_ANY_CONTROL_SBF=target/control/sbf/v3/counter_hopper_seeded_any.so \
HOPPER_ANY_COUNTER_SBF=target/comparison/sbf/v3/counter_hopper_seeded_any.so \
cargo test -p hopper-framework-verifier --locked --features header0 --test seeded_counter_sbf -- --ignored --nocapture stored_authority_with_live_rent
```
