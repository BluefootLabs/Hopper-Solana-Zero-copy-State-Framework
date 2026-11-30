# Carry a spending decision across three programs

The observer imports the policy's `CAPPED_ALLOWANCE` contract from its manifest. It exports `OBSERVED`, which lets a separate program verify the full chain and bind the recorded decision to a particular receipt. [Policy manifest](interfaces/policy.json) · [Independent consumer](../../bench/contract-import/src/lib.rs)

A user grants a delegate an allowance through classic SPL Token. A policy program caps it at the user's configured limit. A third program records the decision with just its own receipt and the Instructions sysvar. The transaction needs no intermediate account to carry the decision. The holding and policy still participate in the transaction and retain their normal locks.

1. SPL Token's single-signer `ApproveChecked` sets the delegate and allowance on the holding. The owner and delegate can pay each other without changing this predicate.
2. The policy checks the holding, mint, delegate, signing owner and the smaller of the allowance and policy limit. It signs nothing. Its successful execution establishes that the decision in the transaction was correct at that point.
3. The observer pins the policy program and SPL Token program. It reads the exact parent index in the policy instruction, protects the holding and policy through its own execution, and binds the policy address to its receipt. Revoking the allowance or editing the policy before observation invalidates the decision.

The handler and manifest both use the same Rust constant, `CAPPED_ALLOWANCE`. Its generated client exposes the contract to wallets. Supply the concrete instructions in child-to-parent order.

```ts
const expected = bindAccountFact(accountFacts.CAPPED_ALLOWANCE, certify, approve);
const decisionAt = findAccountFact(draft, observerPosition, expected, payer);
if (decisionAt === undefined) throw new Error("A fresh policy decision is required");
```

The planner checks signed instruction shapes, identities and possible writes. The policy enforces the amount on chain. The contract has one parent per step and lasts for one transaction. The saved receipt is an observation of a delegation, even when the holding has fewer tokens than the granted allowance. Select program IDs and upgrade policies you trust for your application. [Rust source](src/lib.rs) · [Framework guide](../../docs/INSTRUCTION_INTROSPECTION.md#carry-a-policy-decision-across-programs) · [Signed tests and reproduction](../../audit/derived-facts-2026-11-29/README.md)
