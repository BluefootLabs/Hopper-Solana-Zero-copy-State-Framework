# What a borrowed sequence can tell its reader

Hopper can use information it already learned while checking account or instruction bytes to make the next read cheaper. Consider a vote with three variants. Two take one byte and a weighted vote takes nine. If a validated vector of 128 votes occupies 128 bytes, the last vote starts at byte 127. This also works after a handler consumes a larger prefix. The program keeps the original Borsh representation and clients can send the same instructions.

## Where the work goes

The reader checks a plain integer run by multiplying the count by the wire width and checking the result against the remaining bytes. For booleans, floats, enum tags and strings it still checks the values. The iterator knows the remaining count and exact byte extent. When that extent equals the count times the minimum encoded width, it can jump to the requested element. Otherwise it walks the intervening values. No offset table is stored. Validation of a vector of enums still scales with its length.

The table reports whole instructions against the previous Hopper revision `8f30e69`. Both programs used the same source, dependency lock, platform-tools v1.57, sBPF v3, LTO and local Mollusk runner. Both checked the expected return path. “Last” means the handler checked the value at index 127. All 21 measured cases used fewer CU. The program shrank from 2,528 to 2,184 bytes. [Machine-readable results](../audit/borrowed-sequence-2026-12-11.json)

| 128-element input | Before | After |
| --- | ---: | ---: |
| Check the extent of a nested integer vector | 173 CU | 160 CU |
| Read its last integer | 204 CU | 172 CU |
| Read the last vote, all one-byte variants | 2,189 CU | 1,047 CU |
| Read the last vote, first vote weighted | 2,193 CU | 2,068 CU |
| Consume that weighted vote, then read the last vote | 2,196 CU | 1,063 CU |
| Read the last vote, every preceding vote weighted | 2,697 CU | 2,572 CU |

On public Solana devnet the deployed bytes matched the measured executable.
Three signed transactions finalized at exactly the local CU counts for the
one-byte votes, mixed prefix and consumed prefix. A fourth put an invalid tag
at the final index and returned `InvalidAccountData` before the handler logged
success. Devnet ran Agave 4.5.0. [Transaction signatures and executable hash](../audit/borrowed-sequence-devnet-2026-12-11.json)

Rebuilding and replaying the three existing comparison programs gave 112 CU
for macro hello, 66 for guardian pause and 1,227 for deposit. Vault still used
1,369 / 1,245 / 91 / 126 CU. Treasury remained 21,208 bytes. None of those
three outstanding competitor gaps closed in this experiment. All 87 workspace
programs built from a fresh target and 1,997 workspace library tests passed.
[Build results and executable hashes](../audit/sequence-builds-2026-12-11.json)

The difference between the two rows with the same weighted prefix matters. After the handler consumes that prefix, the remaining bytes prove the stride. A handler seeking directly from the start still has to walk the mixed sequence. The public operation is ordinary Rust `iter().nth(index)`. The same runtime backs generated account and instruction views. These measurements cover the instruction fixture. [Fixture program](../bench/anchor-idl/sequence-cost/program.rs) · [Runtime](../crates/hopper-runtime/src/borsh.rs)

To reproduce, check out the baseline and this revision in separate directories. Build `hopper-framework-verifier` in release mode and run the command below from the newer checkout. Use a fresh output directory and make the platform tools and the locked Cargo dependencies available locally. The script rejects differing dependency locks and records the SHA-256 of the verifier and both executables. [Measurement script](../bench/anchor-idl/sequence-cost/measure.py)

```text
python bench/anchor-idl/sequence-cost/measure.py --before PATH_TO_BASELINE --after . --out NEW_OUTPUT_DIRECTORY --verifier PATH_TO_FRAMEWORK_VERIFIER
```

## The same lookup with ZeroPod

ZeroPod's derive requires fixed-width struct fields to precede variable ones.
For this comparison both programs take the index and boolean first, then the
votes. Both use Hopper's same single-instruction entrypoint and signer check.
The adapters validate the payload, check the selected vote and log the same
message. The ZeroPod adapter uses its public `get(index)` for a direct lookup
and its iterator after consuming the prefix. The Hopper adapter uses the
generated IDL view. This isolates the codec choice within these programs.
[Hopper adapter](../bench/anchor-idl/sequence-cost/codecs/hopper.rs) · [ZeroPod adapter](../bench/anchor-idl/sequence-cost/codecs/zeropod.rs)

| Last vote of 128 | Hopper | ZeroPod 0.4.0 |
| --- | ---: | ---: |
| One-byte votes | 1,045 CU | 3,970 CU |
| Weighted first vote | 2,066 CU | 3,974 CU |
| Consume the weighted first vote, then seek | 1,060 CU | 4,094 CU |
| Every preceding vote weighted | 2,570 CU | 4,478 CU |
| Single-instruction executable | 1,576 bytes | 1,784 bytes |

The full local comparison includes 8 and 64 votes as well. These figures cover
this lookup and field order. The public devnet transactions above exercised
the two-instruction Hopper program with the original field order.
[All twelve pairs and build hashes](../audit/sequence-codecs-2026-12-11.json)

```text
python bench/anchor-idl/sequence-cost/compare_codecs.py --hopper . --zeropod PATH_TO_ZEROPOD_CHECKOUT --out NEW_OUTPUT_DIRECTORY --verifier PATH_TO_FRAMEWORK_VERIFIER
```

## What the other implementations do

| Source examined on December 10 | Design relevant to Hopper |
| --- | --- |
| [Anchor AccountLoader](https://github.com/otter-sec/anchor/blob/bcc23b3d53cddae86db1a5aebe1d4ff758199cfc/lang/src/accounts/account_loader.rs) and [Anchor v2 alignment tests](https://github.com/otter-sec/anchor/blob/2cdb58ba8fd9139942ffe235ed5c5c01072138b8/lang-v2/tests/borsh_borrow_alignment.rs) | A typed native slice needs the right alignment. Hopper reads little-endian integers from their actual wire offsets. |
| [Pinocchio lazy entrypoint](https://github.com/anza-xyz/pinocchio/blob/6cc831022b2a491086544c4d4fc8c782327ad35a/sdk/src/entrypoint/lazy.rs) and [Quasar Pod](https://github.com/blueshift-gg/quasar/blob/b0de7db4cd271654a2dcf78807dd865e98e0b339/lang/src/pod.rs) | Lazy account traversal and typed byte representations reduce different costs. Preserve those distinctions when comparing an entire instruction. |
| [Quasar safety model](https://github.com/blueshift-gg/quasar-docs/blob/bfb84cfeacb2947353ce4cd9813270d1b260eb19/content/docs/zero-copy/safety-model.mdx) and [Quasar SVM](https://github.com/blueshift-gg/quasar-svm/blob/b5a9363de13e0f1e5e4559f4251c77563c3c9986/svm/src/lib.rs) | The framework documents the assumptions of its views and ships a separate execution environment. Pin the runner as well as the program in a comparison. |
| [Pina account model](https://github.com/pina-rs/pina/blob/c88bc3801df2cdf87c449607855ca885502a4d55/docs/src/adrs/0002-zero-copy-account-model.md) and [PinaPod vectors](https://github.com/pina-rs/pinapod/blob/c358ee307021e48ba2f3b6a2c8a53bb9720be4b6/pinapod/src/pod/vec.rs) | A bounded vector checks its count and validates the populated elements. Borsh imports also need to honor the foreign encoding and any unused account capacity. |
| [Jiminy account views](https://github.com/QuarksBlueFoot/jiminy/blob/fbf8567d457c09f73ea65427f34c4e776ada1cd7/crates/jiminy-core/src/account/pod.rs), [Steel account decoding](https://github.com/regolith-labs/steel/blob/318c4f53e1215429c75f3330ec29c923f4534527/lib/src/account/deserialize.rs) and [Star Frame lists](https://github.com/staratlasmeta/star_frame/blob/d13c1f13a76e7fb106ab62876989899b300e4727/star_frame/src/unsize/impls/list.rs) | These cover checked casts, discriminated fixed layouts and variable storage. A dense wire representation and an aligned Rust reference have different preconditions. |
| [ZeroPod arrays](https://github.com/blueshift-gg/zeropod/blob/8a607caf7861c932786e3f7d8759a7c066671b25/zeropod/src/array.rs) | ZeroPod already uses the type's static size for arithmetic indexing and walks preceding values for dynamically sized elements. The Hopper change also uses the observed extent of a particular validated suffix. This comparison establishes specific prior art. Worldwide novelty remains unverified. |
| [Typhoon Anchor account generator](https://github.com/aursen-labs/typhoon/blob/9491aa7ae1b0bc67806769649f190616c6b561ea/crates/cpi-generator/src/anchor/account.rs), [Codama](https://github.com/codama-idl/codama/tree/52c7875eddf6363ee9218dcee897d033a59906c4), [Kit](https://github.com/anza-xyz/kit/tree/1f03c3cbaeae0ae1a6cc0f3fc915e290a7eff6c7) and [Drift](https://github.com/drift-labs/protocol-v2/tree/13e8e9b8d614f3b62e3a65a8c372c819e6529aeb) | Generated calls and layouts are part of the migration surface. Independently maintained clients and source-level checks omitted by older IDLs belong in the acceptance test. |
| [Solana SDK](https://github.com/anza-xyz/solana-sdk/tree/8f35636d7459dc5f221a03963c21fdbe33138c4e), [SPL libraries](https://github.com/solana-program/libraries/tree/82879032311eb8d0876323d84af3b030269d3aae), [Mollusk](https://github.com/anza-xyz/mollusk/tree/533358fa2564ceb9805ea42cbe4afee2d34d3a89) and [LiteSVM](https://github.com/LiteSVM/litesvm/tree/a5b96c6d5ddee07e414b4588e5b91ed198e728a6) | SDK layout types, CPI interfaces and executable fixtures provide separate compatibility checks. Compare cluster behavior with local execution before advertising a result. |

The GitHub issue review also surfaced practical adoption work, including Quasar's installation documentation and CLI help, and Pinocchio's unified token interfaces. A developer trial should start with installing the tool and end with decoding a failed transaction from the original client. Issue activity points to tasks worth testing and does not establish a comparative DX ranking. [Quasar #498](https://github.com/blueshift-gg/quasar/issues/498) · [Quasar #501](https://github.com/blueshift-gg/quasar/issues/501) · [Pinocchio #473](https://github.com/anza-xyz/pinocchio/issues/473)

## What changed underneath Hopper

Agave published v4.5.0 on December 8. On December 10 the public mainnet RPC reported 4.5.0-rc.1 and the devnet RPC reported 4.5.0. The feature accounts for direct account-data mapping and direct instruction account pointers both showed recorded activation slots. These are observations of those endpoints. [Agave release](https://github.com/anza-xyz/agave/releases/tag/v4.5.0) · [Feature definitions](https://github.com/anza-xyz/agave/blob/905a5995e168526439e84de2a00ee3f3e404b3a1/feature-set/src/lib.rs) · [Runtime serialization](https://github.com/anza-xyz/agave/blob/905a5995e168526439e84de2a00ee3f3e404b3a1/program-runtime/src/serialization.rs) · [Solana improvement documents](https://github.com/solana-foundation/solana-improvement-documents/tree/1974773ff2279699b534e41934248c40a1413bfa)

| Cluster | Finalized observation slot | Direct account-data mapping activated | Direct instruction account pointers activated |
| --- | ---: | ---: | ---: |
| Mainnet | 480,090,103 | 473,904,000 | 476,064,000 |
| Devnet | 531,802,729 | 463,968,000 | 474,768,000 |

The runtime can make account bytes available more cheaply. It still takes program-specific knowledge to decide which byte is the last vote, whether a tag is valid or whether a foreign account satisfies the application's rules. This experiment measures one of those costs directly. Network throughput, transaction fees and developer time need separate measurements.

## What decides replacement readiness

1. Cover more historical accounts, error branches, event subscribers and CPI callers across an upgrade. The weighbridge covers 13 instructions and 55 client calls. Drift's published faucet SDK now runs all three handlers across a local upgrade, with a separate public-devnet run. [Independent port and receipts](../audit/port-verification-2026-12-11/README.md)
2. Close the three outstanding peer rows with identical signers, wire bytes and validation rules. Rebuild the other fixtures to catch a gain in one instruction that costs more elsewhere.
3. Have developers unfamiliar with Hopper install it, port a handler, diagnose a failed call and deploy from the public guide. Record time, completion and help requested.
4. Test indexed account reads and several real account histories before generalizing the sequence result to deployed workloads. More programs benefit only if their actual data and access patterns justify it.

[Current comparison and migration evidence](../docs/REPLACEMENT_READINESS.md)

## December 11 source refresh

We checked the remote heads of the 23 external checkouts. Pinocchio, Pina,
Quasar, Jiminy and the Anchor default branch still matched the revisions in
the study. Two specialized checkouts deliberately track releases, Agave
4.5.0 and Anchor v2 RC4. The v2 benchmark uses RC4. Its active development
branch is `anchor-next`. [Checkout and remote revisions](../audit/port-verification-2026-12-11/source-revisions.json)

On `anchor-next` at `f27abd70`, a CPI context accepts a vector of remaining
account handles. The return-data reader allocates a vector for the syscall
result. The serialized-account implementation also handles unchanged bytes
after ownership changes. For a current comparison, measure the entire CPI,
including the caller reading the result and checking which program returned
it. Use short and full-length returns, and count heap use and binary size
alongside CU. The existing RC4 treasury numbers do not measure that path.
[CPI context](https://github.com/otter-sec/anchor/blob/f27abd70ad664a4ec2ce555cad939c465cc165c9/lang-v2/src/context_cpi.rs) · [Return data](https://github.com/otter-sec/anchor/blob/f27abd70ad664a4ec2ce555cad939c465cc165c9/lang-v2/src/program.rs) · [Account writeback](https://github.com/otter-sec/anchor/blob/f27abd70ad664a4ec2ce555cad939c465cc165c9/lang-v2/src/accounts/serialized_account.rs)

The Agave changes since the study touched bank account hashing and consensus.
The LiteSVM change preserves newer transactions when shrinking its history.
Neither diff changed the program input layout used by Hopper’s borrowed
views. The measured programs and cluster versions above remain the basis
for the CU comparisons.
[Agave diff](https://github.com/anza-xyz/agave/compare/905a5995e168526439e84de2a00ee3f3e404b3a1...d28a8926051df8c764724a2455ec4feb97c678e2) · [LiteSVM change](https://github.com/LiteSVM/litesvm/commit/bbbe8571e4d5694fb9597b13b8da1c2ec490a27d)
