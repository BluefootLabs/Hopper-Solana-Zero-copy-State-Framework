# Use one verified balance in several Solana programs

The wallet holds classic SPL tokens in four accounts. A verifier checks their program owner, initialization, mint, wallet, distinct addresses and total amount. A consumer borrows the verified amount from Solana's Instructions sysvar and stores it in its own wallet-and-mint record. Multiple independently deployed consumers can use the same assertion. They each receive two accounts, the Instructions sysvar and their own writable record. [Rust program](src/lib.rs)

```ts
const assertion = issuer.createVerifyInstruction(
  { wallet: wallet.toBytes(), mint: mint.toBytes(), amount: 100n }, { a, b, c, d }, verifierProgram,
);
const first = consumer.createApplyInstruction(
  { at: 0 }, { instructions: SYSVAR_INSTRUCTIONS_PUBKEY, snapshot: firstRecord }, firstProgram,
);
const second = consumer.createApplyInstruction(
  { at: 0 }, { instructions: SYSVAR_INSTRUCTIONS_PUBKEY, snapshot: secondRecord }, secondProgram,
);
const draft = [assertion, first, second];
const at = consumer.findAccountFact(draft, 2, assertion, feePayer);
if (at !== 0) throw new Error("Balance assertion is unavailable");
```

The `at` argument identifies the earlier top-level instruction. When a transaction builder inserts instructions, use the final draft to resolve the index and update the consumer arguments before signing. For a CPI, supply the position of the instruction that invokes the consumer. Hopper checks the resolved accounts and write grants again on chain. The verifier must run at the top level. The consumer may run at any depth.

The `record_approval` consumer also reads a successful single-signer `ApproveChecked` from the unmodified classic SPL Token program. It binds the source holding, mint, delegate and owner to its record and checks the owner's signer grant. An intervening revocation makes the assertion unusable. The recorded amount describes the delegation at the time of observation. SPL Token still determines what the delegate can spend. [SPL approval implementation](https://github.com/solana-program/token/blob/38de8d10be18f0d58d764aba768258c697a9984b/program/src/processor.rs#L344)

The development workspace builds two artifacts. The default configuration produces the verifier. The `consumer` feature builds both consumer handlers, a direct-balance comparison, and a CPI forwarding handler. The sample consumer pins the verifier's local fixture program ID. Select your trusted deployment and its actual success contract before using this pattern in another application. [Framework API and validity rules](../../docs/INSTRUCTION_INTROSPECTION.md#use-a-verified-value-across-programs)

On local Agave 4.4.2 the current direct read cost 962 CU for one consumer. Sharing the assertion cost 1,133 CU for one consumer and 3,653 CU for eight. Direct reads by eight consumers cost 7,696 CU. Both paths wrote identical records. [Current signed measurements](../../audit/release-registry-2026-11-29/README.md#earlier-workloads-on-this-build) · [Original experiment and reproduction](../../audit/account-facts-2026-11-29/README.md)
