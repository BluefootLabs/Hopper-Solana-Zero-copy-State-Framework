# Inspect prior calls on chain

A settlement or treasury program may need to inspect the call that preceded it:
which program ran, which accounts it received, and what instruction data it used.
Hopper exposes processed siblings through caller-owned scratch buffers. No indexer,
service, or heap allocation is required for the read.

## Read the instruction and its account privileges

Native programs use `hopper_native::introspect`; runtime programs use
`hopper_runtime::crypto`. The caller-buffer API is available in native 0.4.3 and
runtime 0.4.4.

```rust
use hopper_native::{Address, ProgramError};
use hopper_native::introspect::{
    get_processed_instruction_into, ProcessedInstructionAccount,
};

fn require_previous_program(expected: &Address) -> Result<(), ProgramError> {
    let mut data = [0u8; 128];
    let mut accounts: [ProcessedInstructionAccount; 4] =
        core::array::from_fn(|_| ProcessedInstructionAccount::default());
    let previous = get_processed_instruction_into(0, &mut data, &mut accounts)?
        .ok_or(ProgramError::InvalidArgument)?;
    if previous.program_id != *expected {
        return Err(ProgramError::IncorrectProgramId);
    }
    // Also validate the instruction discriminator, data, account identities,
    // signer/writable flags, and the operation your application expects.
    Ok(())
}
```

The helper queries exact data and account counts before copying. It returns only
the used prefixes and leaves unused buffer capacity untouched. `Ok(None)` means
no such sibling; `AccountDataTooSmall` means either buffer is too small. It never
returns truncated instruction data. Choose capacities that fit your program's
SBF stack budget; the helper does not allocate a larger buffer for you.

Each account record holds a native `Address`, `is_signer`, and `is_writable`.
These are the privileges of that sibling instruction, which can be narrower
than the transaction's privileges. Runtime callers can convert a record's native
address with `hopper_runtime::Address::from(record.address.clone())`.

## Understand the scope of the read

Index zero is the most recent processed sibling at the same depth and caller;
index one is the preceding sibling. Parents and children are excluded. This
is not a transaction-wide index or a complete nested execution trace.

The older `get_processed_instruction` convenience API reads up to 1,232 data
bytes and 64 account records. Its `None` result combines absence and capacity
failure. Runtime's `get_processed_instruction_data::<N>` chooses the data budget
but still needs internal space for up to 64 account records. The caller-buffer
API is preferable when you need account metadata or distinct capacity errors.

Host stubs return absence. Use a compiled SVM test or a cluster transaction to
test execution history.

## Keep authorization and outcomes explicit

Inspecting an instruction does not prove a token receipt or grant authority to
spend funds. Validate the expected action and account relationships. Use
[token receipts](TOKEN_RECEIPTS.md) when your contract requires a specific debit
or minimum amount received after CPI, and propagate errors to the instruction
boundary for rollback.

The `require_ed25519_instruction`, `require_secp256k1_instruction`, and
`require_secp256r1_instruction` helpers check only the sibling's program ID.
Applications must validate signature counts, offsets, referenced instruction
bytes, and the expected public key and message. WebAuthn additionally requires
the application's challenge and relying-party policy. Use the Instructions
sysvar for the transaction-level list and absolute cross-instruction references.

For framework applications, start with the stricter Instructions-sysvar helpers
in the [crypto guide](CRYPTO_CAPABILITIES.md), such as
`hopper::crypto::check_ed25519_signature_at`. Those validate the selected payload
and expected signer/message within their documented offset policy. They are
different APIs from the low-level `require_*_instruction` ID checks above.

## Use a verified value across programs

In the 0.6 development workspace, `hopper::sysvar::AccountFact<T, N>` lets a program borrow a value that another program verified earlier in the same transaction. The producer publishes the value as an instruction argument and returns success only after checking it against its accounts. Consumers receive the Instructions sysvar and their own application accounts. The transaction carries the producer's argument once.

```rust
const BALANCE: AccountFact<Balance, 4> = AccountFact::new(ISSUER, &[0]);

BALANCE.with(ctx.accounts.instructions.as_account(), at, |balance, _issuer| {
    let mut record = ctx.accounts.snapshot.get_mut()?;
    if record.wallet != balance.wallet || record.mint != balance.mint {
        return Err(ProgramError::InvalidArgument);
    }
    record.amount.set(balance.amount.get());
    Ok(())
})
```

Here `Balance` is a fixed-layout Hopper POD containing a wallet, mint and amount. The issuer checks the sum in four distinct classic SPL Token holdings. Each consumer binds the asserted wallet and mint to its own record. A consumer that requires a particular source address or signer can inspect `issuer.account(i)?`. The producer's success condition, code upgrade policy and complete set of dependencies are part of the trust agreement. The issuer may use a multi-byte discriminator.

Hopper checks the real Instructions sysvar, the earlier instruction's position, issuer, discriminator, exact body, value representation and account count. By default it treats every account on that instruction as a state dependency. For sources granted write access in the transaction, it checks every instruction from the next one through the consumer's **outer** instruction. If any of these can write a source, consumption fails. This covers nested calls even when an outer program keeps a writable source away from the inner consumer. Reverify after a source write to open a new interval. Once the last consumer finishes, a later instruction can write the source.

The rule protects facts about ordinary on-chain account contents at the issuer's successful exit. Transaction-wide write grants can make a later read count as a possible write. The Instructions sysvar changes as the runtime advances and cannot itself serve as a source. A predicate depending on hidden inputs, a consumable permission or an external event needs its own validity rules. Reusing an account fact grants no signer or spending authority.

An existing program can also serve as the issuer. The example's second consumer recognizes classic SPL Token's single-signer `ApproveChecked`. It checks the source holding, mint, delegate and signing owner, then records the approved amount without receiving those accounts itself. The Token Program establishes the allowance when the approval succeeds. A subsequent revocation ends its validity. The approved amount may exceed the holding's balance. [SPL Token approval processor](https://github.com/solana-program/token/blob/38de8d10be18f0d58d764aba768258c697a9984b/program/src/processor.rs#L344)

Generated TypeScript clients expose `findAccountFact(instructions, current, expected, feePayer)`. Give it the complete instruction list, the consumer's outer position and the expected producer instruction. It returns the latest matching usable index or `undefined`. Recalculate after editing a transaction, including when a wallet prepends a compute-budget instruction. [Issuer and consumer example](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/examples/hopper-account-facts)

## Carry a policy decision across programs

A spending policy can certify the smaller of an SPL delegation and an application limit. An observer can record that decision with just the Instructions sysvar and its own receipt. Hopper follows the original SPL approval and the policy account through the observer's outer instruction. A later revocation or policy edit makes the decision stale.

Declare what can change the assertion. All roles default to `FactRole::State`. For the single-signer classic SPL `ApproveChecked`, the holding stores the delegate and delegated amount. The mint, delegate and owner have identity roles for this specific assertion. The policy still checks all four addresses and the owner's signer flag. A payment to the delegate can therefore happen between verification and observation. The same address appearing in a state role and an identity role receives state protection.

```rust
const APPROVAL: AccountFactWithRoles<CheckedAllowance, 4> = STRICT_APPROVAL.with_roles([
    FactRole::State, FactRole::Identity, FactRole::Identity, FactRole::Identity,
]);
const CAPPED_ALLOWANCE: DerivedAccountFact<'static, Decision, 2, AccountFactWithRoles<CheckedAllowance, 4>> =
    DECISION.derived_from(0, &APPROVAL, core::mem::offset_of!(Decision, approval_at));
```

The first argument to `derived_from` selects the policy instruction's Instructions sysvar account. The offset selects a little-endian `u16` in its signed body. Every parent must precede its child. The observer calls `CAPPED_ALLOWANCE.with(...)` and binds the policy account in the signed instruction to the policy named in its own receipt. A fact with one declared parent can itself serve as a parent. Use this model when each issuer's dependencies are completely described by the chain.

Export the same constant with `program_manifest! { program = observer, layouts = [Receipt], events = [], facts = [CAPPED_ALLOWANCE] }`. The generated TypeScript client then knows the issuer IDs, discriminators, body sizes, roles and parent index locations. Give it the exact policy and approval instructions whose arguments and accounts you expect. This metadata comes from the program source. Verify the deployed build separately when selecting a trusted issuer.

```ts
const expected = bindAccountFact(accountFacts.CAPPED_ALLOWANCE, certify, approve);
const at = findAccountFact(draft, observerPosition, expected, payer);
```

If a wallet inserts an instruction before the approval, both signed indices can move. A client with the complete consumer contract can resolve them together with `linkAccountFacts`. With only the policy contract, rebuild the policy with the new approval index and resolve the observer's index against the edited draft.

The builder checks the instruction shapes and looks for an eligible position. The on-chain programs establish the business rule and check freshness when the transaction runs. An old decision continues to name its original approval even if an identical approval appears later. Issue a new decision against the fresh approval to use it. The receipt records a historical observation and grants no permission to transfer tokens. [Policy, observer and signed fixture](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/examples/hopper-derived-facts)

## Borrow the original signed statement

In the 0.6 development workspace, a registry can require two people to endorse a release and a policy program to approve it. The maintainer and builder sign one transaction containing an SPL Memo with the package, sequence and digest. The reviewer checks the statement against a live policy. The registry then borrows the approved sequence and digest from that same memo and writes them to its own entry. The reviewer and registry each receive just the Instructions sysvar and their own account.

```rust
REVIEW.with_chain(ctx.accounts.instructions.as_account(), review_at, |chain| {
    let release = chain.parent.body;
    let mut entry = ctx.accounts.entry.get_mut()?;
    record(&mut entry, &chain.issuer, &release.sequence, &release.digest)
})
```

Each step exposes its borrowed body, issuer instruction and parent. Hopper follows the signed indices and checks state dependencies through the consumer before entering the callback. A reference lasts for the callback. Here, the registry binds the reviewer's policy address to its entry and checks that the sequence increases. The signed digest records what both parties endorsed. Comparing a build to deployed program bytes takes a separate verification step. [Release program and controls](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/examples/hopper-release-registry) · [Solana verified builds](https://solana.com/developers/docs/programs/verified-builds)

Export a contract rooted at the consumer instruction, including the field where it names its parent. Build the unsigned instructions with placeholder indices. After any wallet edits, link the final draft before signing it.

```ts
const instructions = linkAccountFacts(
  [computeBudget, memo, review, publish],
  [{ contract: accountFacts.PUBLISH, chain: [publish, review, memo] }],
  payer,
);
```

The linker returns a new instruction list. It patches the review to name the memo at index 1 and the publication to name the review at index 2. A later edit requires linking the edited draft again. Multiple bindings can share an instruction if they agree on its parent. If the same instruction object appears twice, give its exact numeric position. An intervening write to the review policy makes the chain ineligible.

In the single-policy build archived on November 29, four releases fit in a single 1,120-byte signed v0 transaction on two Agave 4.4.2 ledgers. Repeating the approved fields in each review would have taken 1,408 bytes with the same inline account keys. For a single release, borrowing used 2,304 CU. Reopening the original memo with two separate checked reads used 2,434 CU at the same signed size. [Single-policy build and signed transactions](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/release-registry-2026-11-29)

## Require two independent reviews

In the 0.6 development workspace, an instruction can require two earlier decisions. Each input can itself have earlier inputs. For example, a package registry requires two policies to approve a release, checks that the builders are distinct and records the digest on which they agree.

Use `derived_from_both` on the instruction that consumes the reviews. Give it the Instructions sysvar role and the offset of each review index in the borrowed argument layout. In this example `ReviewPair` contains two `WireU16` fields. `REVIEW` describes a policy decision that already depends on a signed memo.

```rust
let agreement = decision.derived_from_both(
    0,
    (&REVIEW, core::mem::offset_of!(ReviewPair, first)),
    (&REVIEW, core::mem::offset_of!(ReviewPair, second)),
);
agreement.with_inputs(instructions, reviews, |left, right| {
    check_agreement(&left, &right)
})
```

The handler passes the `&ReviewPair` borrowed by the dispatcher. The contract reads both indices from those bytes, verifies both reviews and protects both policies through this instruction. A later program can call `with_chain` on the same agreement and use `decision.parent.0` and `decision.parent.1`. The two reviews must be different instructions. Checking distinct builders, selecting trusted policies and comparing endorsed data are application rules.

Export the declaration rooted at the publication instruction. A wallet can express the relationships by nesting each instruction with its inputs. The transaction itself can put the right-hand review first. The linker resolves each index in the final unsigned order.

```ts
const left = [reviewA, memoA] as const;
const right = [reviewB, memoB] as const;
const approved = [certify, left, right] as const;
const instructions = linkAccountFacts(draft, [
  { contract: accountFacts.PUBLISH, tree: [publish, approved] },
], payer);
```

When both reviews must refer to one earlier instruction, declare `reviewed_together`. Give it the review contract and the two index offsets. Its callback receives `verified.left`, `verified.right` and `verified.origin`. Hopper checks both reviews, requires their signed origin indices to match, and verifies the common origin once. If that origin depends on mutable state, the state stays protected through the final consumer. The generated client enforces the same requirement before signing.

In the joint publication path, a maintainer and two builders sign one SPL Memo. Each policy checks its own builder. The publisher reads the digest from `verified.origin.body` and checks that the two policies and builder addresses are distinct. It rejects two byte-identical memos at different positions. All three participants sign the final transaction. [Publication example and controls](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/examples/hopper-release-registry) · [Signed measurements](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/quorum-facts-2026-11-29)

On public devnet, the common-origin publication used 3,981 CU. Traversing the same memo twice used 4,054 CU and wrote identical state. Both transactions were 691 bytes. On two local validators, 13 entries fit in a 1,195-byte v0 transaction sharing one memo. With separate statements and the same inline account keys, 11 entries fit. [Finalized devnet publication](https://explorer.solana.com/tx/JKQYqFyoJJo9dQEzRxfPYAAkNcNxvaVTBdB5Eu5mFDeb3pBXJAYfrBLRQotMkW7pYihnXL3t7eLV3DCorGnqK3X?cluster=devnet) · [Controls and packet sizes](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/quorum-facts-2026-11-29)

## Compare an account across instructions

A settlement may need to know how much a holding gained while another program ran. Hopper 0.6 supports two ways to establish a change within the same transaction. Both can leave the starting value out of writable storage.

**When the writers have known effects**, read the completed top-level instructions through the real Instructions sysvar. For a classic SPL holding, bind its address and mint to the application's expected identities. The handler can then check a net change without receiving the holding as an account.

```rust
let net = hopper::sysvar::BalanceChanges::ClassicTokens { mint }
    .net_before(ctx.accounts.instructions.as_account(), &holding)?;
if net < minimum_credit {
    return Err(ProgramError::InvalidArgument);
}
```

The classic interpreter recognizes checked transfers, mints and burns. A self-transfer contributes zero. The System Program interpreter recognizes plain SOL transfers. Both return signed `i128` values and refuse an unrecognized writer. A zero result can mean that no instruction touched the address. The interval excludes fees and the current outer instruction, including its CPIs. For a different property, `fold_account_writes` accepts an application's own instruction interpreter and accumulation rule. The interpreter must establish each effect from the executing program, account roles and signed data.

**When a writer is opaque**, declare the relation you need at its endpoints. In the 0.6 development workspace, an observation inside a `#[hopper::program]` module takes a projection (here `read_phase`, which checks ownership and reads a phase byte), two shared references to that projection's fixed-layout result, and any signed arguments:

```rust
#[observation(read_phase, probe = 10, begin = [11, 1], end = 12)]
fn advanced(before: &u8, after: &u8, steps: u8) -> ProgramResult {
    if before.checked_add(steps) != Some(*after) {
        return Err(ProgramError::InvalidArgument);
    }
    Ok(())
}
```

The declaration generates three ordinary instructions. A client can simulate `probe_advanced(subject)` to obtain proposal bytes. In the signed transaction, `begin_advanced(subject, proposed)` checks those bytes against the live account. After the intervening calls, `end_advanced(instructions, subject, start_index, steps)` binds the earlier instruction to the same program and subject, reads the account again, and applies the rule. `start_index` is the begin instruction's zero-based position in the final transaction, not the probe's. Neither endpoint needs a writable checkpoint. A stale proposal fails at begin; an incorrect change fails at end. This only proves the endpoint relation, not which program caused the change or which intermediate phases occurred. [Executable phase example](../tests/account_changes.rs)

The generated TypeScript SDK can assemble that interval without the wallet knowing the sysvar address or counting instructions. Here `proposal` is the projected byte array, `prefix` includes any compute-budget or setup instructions, and `between` contains the calls to observe:

```typescript
const instructions = planAdvancedObservation(programId, subject, proposal, { steps: 2 }, prefix, between);
```

The result is a new list in the order `prefix, begin, between, end`. Sign that list; if a wallet prepends another instruction, rebuild with the new prefix first. The helper uses the ordinary instruction encoders, not a wrapper program or CPI. It does not fetch state, simulate, or retry stale proposals. The [client regression](../scripts/test-observation-client.cjs) compares serialized v0 messages with independently hand-encoded endpoints.

For hand-written instruction interfaces, use `AccountObservation<T>` directly. Define a projection that validates the account and reads the fields that matter. Give the starting instruction that account and the proposed value as its signed body. Have the handler call `verify` and propagate its error. A later handler reads the same account and borrows the starting value from the signed instruction.

```rust
// Use the same declaration in both handlers. read_holding checks the classic
// token owner, layout and initialized state, then projects mint and amount.
let observation = hopper::sysvar::AccountObservation::new(*ctx.program_id(), &[0], read_holding);
// The start handler executes observation.verify(holding, proposed).
observation.with_change(history, start_index, holding, |before, after| {
    let delta = i128::from(after.amount.get()) - i128::from(before.amount.get());
    if before.mint != after.mint || delta != required_change {
        return Err(ProgramError::InvalidArgument);
    }
    Ok(())
})
```

The trusted starting instruction must have one account and an exact fixed-layout body matching `T`. Hopper binds its program, discriminator and account address. The projection validates the live account at each endpoint. A stale proposal fails at the start. The predicate establishes a relation between two observations. If the application requires a specific start position, authority, continuous account lifetime, or restrictions on intermediate states, it must establish those conditions separately. The same interface can check a transfer of administrative authority by projecting a public key.

On public devnet, checking a net gain of seven across three classic SPL transfers used 1,595 CU and three writable keys. Lighthouse's stored start and end check used 5,514 CU and four writable keys. The Hopper transaction was eight bytes larger. For a transfer made inside an opaque router, the instruction interpreter refused the transaction and the stored check succeeded. [Runnable programs and signed controls](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/account-changes-2026-11-30)

For the same opaque transfer, a checked starting observation succeeded in 1,933 CU and 447 signed bytes, with three writable keys. Lighthouse used 6,457 CU and 455 bytes, with four writable keys. A stale start failed before the route ran. The same observation interface also checked an SPL account-authority handoff. [Observation program](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/bench/account-observation) · [Signed comparison](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/account-changes-2026-11-30)

## Import a verified result from another program

A program can publish the conditions under which another handler may use its decision later in the same transaction. Vendor the producer's manifest and select a named account fact. Hopper compiles its issuer, instruction prefix, borrowed wire body, account roles, input indices and freshness checks into the consuming program. The TypeScript client uses the same declaration to link the instructions before signing.

```rust
hopper::declare_program!(allowances, "interfaces/allowance.json", facts { OBSERVED });
```

For example, a separate program can require a minimum allowance for a particular receipt. Its only instruction account is the Instructions sysvar. The expected receipt and minimum are arguments of the signed instruction. The handler reads the permitted amount directly from the earlier policy decision.

```rust
allowances::facts::OBSERVED.with_chain(history, observed_at, |observed| {
    let receipt = observed.issuer.account(allowances::role::observe::receipt)?
        .ok_or(ProgramError::NotEnoughAccountKeys)?;
    if receipt.address() != expected_receipt || observed.parent.body.permitted.get() < minimum {
        return Err(ProgramError::InvalidArgument);
    }
    Ok(())
})
```

The same importer handles one source, a chain, or two inputs that must trace back to one signed instruction. A consumer can publish a new decision that uses the imported `::Contract` as its parent. Later consumers then inherit the upstream checks. Each application binds its own expected subject and decides what the verified data means. The producer must enforce the semantics it advertises. Choose a manifest from a trusted publisher and check the deployed program and its upgrade policy. The generated `FINGERPRINT` identifies the vendored file.

For portable bodies, Hopper generates the Rust fields. An application that already has matching types can bind them in first-use order with `facts { RULE: [LocalBody, _] }`. Compilation checks field names, order, scalar representation and array length when the manifest describes the layout. Older manifests and opaque bodies need explicit Rust types. For those bodies the importer can check byte width only. This interface covers earlier top-level instructions in the current transaction. Cross-transaction decisions need a durable representation.

[Independent consumer in two domains](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/bench/contract-import) · [Signed transactions and controls](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/imported-contracts-2026-11-29)

## Regression coverage


The compiled fixture checks native and runtime reads, account identities and
privileges, empty and missing instructions, reverse sibling order, exclusion of
a nested child, 1,300-byte CPI data, and both kinds of capacity refusal.
[Fixture and runner](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/bench/sibling-introspection).
Release and devnet status are recorded in [validation](RELEASE_0_4_VALIDATION.md).

The September 27, 2026 run finalized all 11 devnet transactions, including the
two expected capacity refusals. Complete payer/program snapshots matched, and
the deployed ELF matched before and after. Native 0.4.4/runtime 0.4.5 clarify
the packaged documentation; their implementation and rebuilt v0/v3 binaries
match the tested release. [Inspect the evidence](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/native-introspection-2026-09-27).
