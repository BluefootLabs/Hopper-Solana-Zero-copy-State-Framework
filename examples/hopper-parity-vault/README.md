# Minimal SOL vault fixture

A small systems-level program for measuring validated SOL custody operations.
The instruction set includes deposit, withdrawal, authorization, and counter
access. Deposits invoke the System Program; withdrawals debit a validated
program-owned vault after authority and PDA checks.

This fixture is for execution and measurement work. For normal application
onboarding, start with [the typed SOL vault](../hopper-vault) or
[funded token escrow](../hopper-escrow). See [program measurements](../../BENCHMARKS.md)
for dated results and reproducibility requirements.

### Four handlers versus two

The default fixture still implements all four instructions. `transfers-only` is a measurement control: it removes authorization and counter dispatch so that binary size can be compared with the two-handler Quasar and Anchor v2 fixtures. Do not substitute that ELF for the full vault.

On November 30 the four-handler development build was 5,280 bytes, versus 4,256 with only transfers. All five rows in the [local comparison](../../audit/vault-elf-2026-11-30/vault-framework-comparison.json) used sBPF v3, cargo-build-sbf 4.4.0, platform-tools v1.57, one program ID, eight deterministic input cases per success row and six refusal checks. These are locked **fixture** revisions, not a ranking of the latest releases. Successful CU differs partly because PDA verification strategies differ. This was a working-tree measurement, not a release or cluster deployment.

To reproduce with the sibling `hopper-bench` checkout, set `CARGO_PROFILE_RELEASE_LTO=false`, `CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1` and `CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS=true` (workspace package overrides still apply). Use `cargo build-sbf --arch v3 --manifest-path <fixture>/Cargo.toml --sbf-out-dir <row>/target/deploy -- --locked` for each fixture. For the second Hopper ELF append `--features transfers-only` after `--locked`. Run `framework-vault-bench` with `--hopper-root`, `--hopper-transfers-root`, `--pinocchio-root`, `--quasar-root`, `--anchor-v2-root` pointing to those five row directories and a fresh `--out-dir`. The JSON records each executed ELF hash. Transaction wire format (legacy/v0/v1) is independent of this ELF comparison.
