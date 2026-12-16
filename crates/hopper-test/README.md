# hopper-test

The workspace locks Mollusk 0.18.1 and Agave 4.5.0. The harness uses 2,575
lamports per byte, the rate observed on December 14, 2026. Read
`harness.mollusk_mut().rent().minimum_balance(len)` for a fixture's minimum.
To test a different rate, set `harness.mollusk_mut().sysvars_mut().rent.lamports_per_byte`.
Mollusk checks rent transitions after successful instructions.

The workspace patch in `tools/mollusk-message-compat` re-exports Agave's
message types for the two Mollusk crates that require message v5. The
adapter is private and absent from program builds.

Reusable in-process SVM harness for testing Hopper programs without a
validator. Workspace-internal (`publish = false`).

Wraps [`mollusk_svm`](https://crates.io/crates/mollusk-svm) so example and
integration tests can load a compiled Hopper `.so`, seed program-owned
accounts with a valid Hopper header (discriminator, version, layout id,
schema epoch), fire instructions, and read back lamports, account data, and
measured compute-unit cost.

This is the harness behind the compiled-SBF end-to-end suites (e.g.
[`examples/hopper-sentinel`](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/examples/hopper-sentinel)'s refusal
proofs and [`examples/hopper-smoke`](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/examples/hopper-smoke)'s
feature matrix) where the CU figures it reports have matched the deployed
devnet transactions exactly. For host-level tests that drive generated
dispatchers against live `AccountView` memory without an SBF VM, see
`hopper-svm` instead; the two harnesses are complementary tiers of the
same fidelity ladder (host bridge → compiled SBF → devnet).

## Instructions from the program's own builders

`#[hopper::program]` writes a builder for each handler into the program's
`ix` module. `process_built` runs what one returns, so a test names
addresses and passes the handler's arguments and assembles no bytes by hand:

```rust,ignore
use hopper_test::{address, LiteSvmHarness};
use my_program::{vault_program::ix, DepositKeys};

let id = address(&program_id);
let (vault, _bump) = DepositKeys::find_vault(&id, &address(&owner));
let deposit = ix::deposit(&id, DepositKeys { owner: address(&owner), vault }, 500);
let result = svm.process_built(&deposit, &accounts);
assert!(result.succeeded());
```

`address` and `pubkey` convert between a Hopper `Address` and a Solana
`Pubkey`. `ToInstruction::to_instruction` gives the Solana `Instruction`
for anything else that takes one. The account order, the flags and the data
are the ones the builder wrote.

## Frames and fixtures

Call `capture_logs()` before `process`, then `frames()` for the CPI frame
tree the runtime logged: each `Frame` carries the program, its depth, the
compute units it consumed and the units it spent itself (consumed minus its
callees), success or the failure text, its own `Program log:` lines, and its
children. `Frame::invocations_of(program)` counts how often a program ran
in the subtree, which is how the token lab asserts that a `Batch` of two
transfers is one token-program invocation. `hopper_test::fixtures` builds
base mints, token accounts, funded wallets, and associated token addresses
for SPL Token or Token-2022 without depending on the token crates; add the
program itself through `mollusk_svm_programs_token` when it must execute.


## Measured budgets

Use the compiled harness to enforce CU and ELF-size ceilings:

```rust,ignore
use hopper_test::budget::ExecutionBudget;
let (result, report) = svm.process_with_budget(
    &ix,
    &accounts,
    &ExecutionBudget {
        max_compute_units: Some(850),
        max_elf_bytes: Some(16 * 1024),
        ..ExecutionBudget::default()
    },
);
assert!(result.succeeded());
assert!(report.passed(), "{report:#?}");
```

The ELF measurement is the length of the bytes loaded by the harness.
CU is the compiled backend's measured consumption. Stack-frame and
loaded-account-data limits are supported by the independent budget
checker when the selected tool provides those measurements. Missing
requested measurements fail rather than falling back to fixture sizes
or static CU estimates.
