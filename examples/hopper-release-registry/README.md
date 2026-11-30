# Publish a release endorsed by two signers

A maintainer and a builder sign an SPL Memo naming a package, its next sequence number and a SHA-256 digest. An independent review program checks their identities and its package policy. A registry program borrows the endorsed bytes from the memo, checks that the review came from the policy bound to its entry, and records the release.

The statement appears once in the transaction. The review and publish instructions each carry a discriminator and a two-byte parent index. The registry receives its own writable entry and the read-only Instructions sysvar. The transaction still includes both signers and the policy account. The single-policy fixture preloads its registry entry. A maintainer can create a fresh signing policy with `initialize_policy`. [Reviewer and registry source](src/lib.rs)

The local validator loads the programs at fixture addresses. Set `HOPPER_RELEASE_REVIEWER_ID` when building a consumer for a deployed reviewer. For the single-policy registry also set its `REGISTRY_ID` constant to the deployment address. Generate the manifest with the same settings and pass the matching program addresses to the client builders. The registry's trust in the review extends to whoever can upgrade the selected reviewer.

```ts
const instructions = linkAccountFacts(
  [computeBudget, memo, review, publish],
  [{ contract: accountFacts.PUBLISH, chain: [publish, review, memo] }],
  maintainer,
);
```

Give the linker the final unsigned instruction order. Sign the returned instructions. When a wallet edits the draft, link again before signing. If the policy can be written between review and publication, the linker refuses the chain and the on-chain consumer independently rejects it.

Three publication handlers use the same policy, signer rules and entry format. One repeats the sequence and digest in its review. One uses the previous Hopper API to read the memo a second time. The third takes a typed reference to the already checked memo with `with_chain`. Compare the signed sizes and compute costs for all three. [Measurements and reproduction](../../audit/release-registry-2026-11-29/README.md) · [Framework guide](../../docs/INSTRUCTION_INTROSPECTION.md#borrow-the-original-signed-statement)

The digest is the signers' claim about a release. Verifying reproducibility requires building the named source and comparing the executable with the deployed bytes. [Solana verified builds](https://solana.com/developers/docs/programs/verified-builds)

## Require two builders

The `quorum` and `publication` builds add a second review policy. The registry entry pins an ordered pair of policies. A direct publication compares their signed package, sequence and digest and requires distinct builder addresses. A separate certification program can establish the same agreement for a later publisher. Each policy remains protected through publication. [Two-input handlers](src/quorum.rs)

When both builders can sign the same transaction, the `publish_joint` path puts the release in one SPL Memo with the maintainer and both builders. The two review instructions each select the signer their policy authorizes. The publisher requires both reviews to identify the exact same memo. Every recipient still writes its own entry. An organization using detached signatures across transactions needs a different protocol. [Generate the clients, compare four publication paths and replay the evidence](../../audit/quorum-facts-2026-11-29/README.md)

The joint publisher declares `reviewed_together`. The handler compares the policy and builder identities and reads the approved digest from `verified.origin.body`. Its client uses `tree: [publish, [reviewA, memo], [reviewB, memo]]`. The `publish_joint_manual` control validates the same memo down both branches and compares their signed indices in the handler.

To run the joint publisher against freshly deployed programs, set both `HOPPER_RELEASE_REVIEWER_ID` and `HOPPER_RELEASE_PUBLISHER_ID` when building the publication executable and generating its manifest. The maintainer and a new policy key sign `initialize_policy` for each builder. A payer and a new entry key sign `initialize_entry` to bind the two policy addresses. Consumers choose the entry address they trust. [Public-cluster exercise](../../scripts/test-release-publication.cjs)
