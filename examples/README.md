# Hopper Examples

These examples teach Hopper in layers. Start with the counter, then move into a
small vault or escrow flow, Token-2022, migration, cross-program interfaces, and
the full showcase once the basics are familiar.

Choose a product direction with the
[application use-case guide](../docs/APPLICATION_USE_CASES.md), which separates
working examples from helpers and integrations you still need to build.

## Learning Order

### Tier 1: Start Here

1. **[hopper-counter](hopper-counter/src/lib.rs)** - The smallest macro-first
   Hopper program: one account, one context, one instruction. Start here when
   you want the framework model before any systems concepts.

2. **[hopper-vault](hopper-vault/src/lib.rs)** - A compact SOL vault. Three
   instructions (init, deposit, withdraw). Good for seeing Hopper's account,
   dispatch, and state basics in one place. Companion guide:
   [hopper-vault/README.md](hopper-vault/README.md)

3. **[hopper-escrow](hopper-escrow/src/lib.rs)** - Funded classic SPL Token escrow:
   make, atomic take, maker cancellation, surplus refund, and rent recovery.
   Layout v2 replaces the incompatible state-only example. Companion guide: [hopper-escrow/README.md](hopper-escrow/README.md)

4. **[hopper-token-2022-vault](hopper-token-2022-vault/src/lib.rs)** - Hopper-owned
   Token-2022 vault flow with a local `hopper.manifest.json`, so the CLI can
   infer the package manifest and emit lowered accessors directly from the
   example directory.

5. **[hopper-compact-vault](hopper-compact-vault/README.md)** - Deployable
   1-byte compact account proof. Shows the exact 41-byte `[disc][body]` layout,
   manifest/IDL-backed fingerprints, generated TS/Kotlin compact clients, and
   an opt-in devnet round-trip.

6. **[hopper-bounded-multisig](hopper-bounded-multisig/src/lib.rs)** - Bounded
   dynamic-tail example for a fixed vault and multisig metadata using
   Bounded `#[hopper::account]` fields, authenticated member approvals, and real SOL deposits/withdrawals.
   Companion guide:
   [../docs/BOUNDED_MULTISIG.md](../docs/BOUNDED_MULTISIG.md)

### Tier 2: Advanced Patterns

7. **[hopper-proc-vault](hopper-proc-vault/src/lib.rs)** - Proc-macro vault that
   demonstrates the `#[hopper::account]` / `#[hopper::program]` authoring path.

8. **[hopper-treasury](hopper-treasury/src/lib.rs)** - Multi-segment treasury
   with permissions and budget controls.

9. **[hopper-registry](hopper-registry/src/lib.rs)** - Segmented account with
   journal, virtual state, and named segment lookup.

10. **[hopper-migration](hopper-migration/src/lib.rs)** - V1 to V2 layout
   evolution. Shows how append-only versioning and the migration planner work
   together. Companion guide: [hopper-migration/README.md](hopper-migration/README.md)

11. **[hopper-virtual-state](hopper-virtual-state/src/lib.rs)** - Multi-account
   entities with VirtualState and ShardedAccess. For when your state is too big
   for one account.

12. **[cross-program-read](cross-program-read/)** - Two separate programs reading
   each other's accounts via `hopper_interface!`. No shared on-chain crate
   dependency, plus a host-only devnet runner that proves Program B can validate
   Program A's live deployed owner and layout contract. Companion guide:
   [cross-program-read/README.md](cross-program-read/README.md)

13. **[hopper-policy-vault](hopper-policy-vault/src/lib.rs)** - Three sibling
    programs (`strict`, `sealed`, `raw`) demonstrating the policy-driven runtime
    plus the `#[instruction(N, unsafe_memory, skip_token_checks)]` per-handler
    overrides. Companion guide:
    [hopper-policy-vault/README.md](hopper-policy-vault/README.md)

14. **[hopper-showcase](hopper-showcase/src/lib.rs)** - Full systems-mode tour.
    Uses layout, dispatch, phased frame, policy, receipts, invariants, segment
    roles, and state diffs. Read this after the smaller examples. Companion
    guide: [hopper-showcase/README.md](hopper-showcase/README.md)

15. **[hopper-devnet-audit](hopper-devnet-audit/src/lib.rs)** - Deployable
   devnet audit program for dynamic tails, typed contexts, segment mutation,
   remaining-account parsing, and substrate CU probes. Companion guide:
   [hopper-devnet-audit/README.md](hopper-devnet-audit/README.md)

16. **[hopper-external-oracle](hopper-external-oracle/src/lib.rs)** - Known
   non-Hopper oracle bytes through `ExternalAccount<T>`, typed zero-copy views,
   checked lenses, snapshot hashes, and normal Hopper-owned state updates.

17. **[hopper-cicada](hopper-cicada/README.md)** - Transport-neutral protected
   execution intents. Demonstrates column-oriented shared state, exact-cell
   `strict_writes`, isolated owner-bound per-vault PDA capabilities, dynamic route CPI,
   immutable token-account policy, and actual-delta settlement.

18. **[Capped ticket ranges](hopper-ticket-ranges/README.md)** — Experimental
    serial issuance under one global cap. Eight delegates issue from separate
    accounts. The compiled-message test includes fee-payer conflicts.

### Tier 3: Escape Hatch

Every example uses the standard Hopper path. When you need to go lower, the
framework provides `load_unchecked`, raw `overlay_mut`, manual `write_header`,
and `segment_data_mut_unchecked`. These are documented in the API but not
demonstrated in a dedicated example because the whole point is that you
should not need them often.
