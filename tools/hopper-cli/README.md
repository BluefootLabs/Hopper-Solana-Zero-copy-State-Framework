# hopper-cli

Create, build, test, and inspect Hopper programs from the command line.

Start a project with `init` and build its on-chain artifact with `build`.
Generate clients for application integration, inspect account data, and review
declared permissions before upgrades. Inspection over supplied files works
offline; deployment and live account or transaction queries use RPC.

For a shared revision, regenerate the client using `hopper client gen`
or `hopper compile --emit`. Both use the manifest's `sharedRevisions`
rows. Fetch the instance and the generated record address together.
The [seven readers](../../docs/WRITING_HOPPER_PROGRAMS.md#when-every-value-bit-is-in-use)
take the instance, the original authority and the record from one slot.
A manifest without these rows continues to generate the original client.

For fixed accounts, `hopper manager accounts read` uses the manifest to
locate the fingerprint at byte 1 for `tag9`, byte 2 for a 10-byte
`fixed_header`, byte 3 for `header11` and byte 4 for `header12` or the
default 16-byte header. A `tag0` account stores no fingerprint: `read`,
`identify` and `decode` take its exact length and, when the layout
stores its seeds, its final tag. `hopper manager accounts list` filters
each layout by the same bytes.
Use `hopper schema export` to see the offsets. Versions above 63 use
`header11` when the declaration selects `fixed_header`.

Before upgrading, run `hopper schema validate candidate.json --against live.json`
with the complete program manifest saved at deployment. It compares the
full layout IDs and field definitions, even if two versions have the
same short tag. It accepts additional distinct layouts and rejects
removed or changed live layouts. This comparison runs offline.

For `tag0` signing accounts, the manager lists the required nonzero
bump alongside the final tag. Regenerate clients with `hopper compile`
to [check both bytes](../../audit/decoder-parity-2026-12-16/README.md)
before decoding.

## Recent additions

In 0.6, a program with an account-key address argument exports its alternate instruction tag in the manifest. `hopper explain instruction <manifest> <tag>` identifies the handler and argument. Its generated TypeScript client can fit a multi-instruction draft to the selected Solana message limit before signing. [Fit a draft and inspect its instructions](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/CLIENT_GENERATION.md#pack-address-arguments)

In 0.6, `hopper pack target/deploy/my_program.so my_program.deploy.so` writes a smaller sBPF v3 file for deployment. Give it a new output path and keep the compiler output for symbols and profiling. Run release verification on the exact file you intend to deploy. [Measurements and devnet receipts](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/sbpf-pack-2026-12-11)

Use `hopper pack --compact-headers --fold-returns target/deploy/my_program.so my_program.deploy.so` to remove trailing empty ELF program headers and replace unconditional branches that lead to a return. Each option also works independently. Both preserve virtual instruction addresses. [Deployment size and compute measurements](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/audit/framework-cycle-2026-12-12/deployment-scorecard.md)

This checkout adds `hopper pack --short-loads`. It shortens constants that fit
a signed 32-bit immediate and can store one directly on the stack when the
temporary register is overwritten before reuse. It relocates the entrypoint,
branches and direct calls. Add `--share-tails` to merge identical
return paths. With indirect calls, omit both options unless every call
uses Hopper's write checker. For that case, add `--gate-calls` and use
the unstripped link built with `-C link-arg=--emit-relocs`. This requires
trusted Rust code, compiler-generated function pointers and exclusive
runtime access to the reserved checker slot.
Keep the original ELF for symbol addresses. Test the resulting file before
deployment. [Measurements and limits](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/audit/gate-calls-2026-12-15/README.md)

When a new starter sits under an unrelated Cargo workspace, `hopper init`
gives it a local `[workspace]` if Cargo rejects membership. A path covered
by the parent's member list stays a member. The parent manifest is unchanged.

In 0.6, `hopper init --template quasar-port` generates a multisig with a bounded member list. To rename it or add a member, pass the writable multisig, a signing authority and enough additional signing members to meet its threshold. The generated README gives a 2-of-3 example.

Export a consumer's dependency declaration with `hopper compile --emit manifest` and generate its TypeScript SDK with `hopper compile --emit ts`. A wallet can then resolve an entire chain of signed parent indices in its final draft. [Build the release registry and generate its clients](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/audit/release-registry-2026-11-29/README.md#reproduce)

The CLI also validates two-input contracts and the requirement that both reviews identify one common origin. Its generated client links the branches against the final unsigned draft. [Build and test the two-builder registry](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/audit/quorum-facts-2026-11-29/README.md#reproduce)

Hopper 0.6 carries indexed state contracts and field rules through schema normalization and manifest publication. For a program with an indexed array, `hopper compile --emit ts <manifest>` generates `resolveIndexedRecord`. An indexed restock transition also generates `createRestockTransition`, which takes the merchant, catalog ID and quantity and derives the page. When Cargo features select a layout, pass the same features to the program build and to `hopper compile --emit manifest --package <name> --features <features>`. [Build a restock instruction](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-indexed-inventory/README.md)

When the ID is selected during execution, the generated `planIndexedWrites` builds writable account metas for the union of the possible pages and checks a page budget. Pass the same logical alternatives to the instruction so the program can enforce them. [Build a transaction for a provider-selected record](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-runtime-choice/README.md)

For a handler with `#[records_mut]`, the generated `createSettleWithRecords` builder resolves the instruction's namespace accounts and includes each required writable page once. The exported bindings identify each ID argument and the layout field. [Build a ledger settlement](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-record-ledger/README.md)

In 0.6, `hopper compile --emit ts` also derives supported local and external PDAs from account roles and instruction arguments. When a handler uses indexed records, one builder supplies both the PDAs and the pages. [Build a classic SPL balance checkpoint](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-balance-checkpoint/README.md)

For handlers using `#[records]`, the generated TypeScript builder derives each page under its declared producer and requests a write only when a selected record needs one. The inspector reports the expected program owner, the record's declared mode and the supplied account privilege. [Quote client and validation examples](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-record-quote/README.md)

For ordered batches, `planIndexedRuns` takes a list of logical IDs and a row limit. It returns the account, number and slots for each run in input order. `indexedRecordId` recovers the signed logical ID from the number and slot. [Build an ordered quote](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/CLIENT_GENERATION.md#process-ordered-records-on-a-page)

For interleaved records, `planIndexedRows` produces one first-use table of page accounts plus a page index and slot per row. `decodeIndexedRows` checks the supplied table and recovers the signed logical IDs. `planAccountTable` numbers ordinary account identities for programs using the same pattern on third-party state. [Ordered instruction guide](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/CLIENT_GENERATION.md#process-interleaved-account-updates)

When a consumer uses a verified value from an earlier instruction, the generated SDK can resolve its position with `findAccountFact(draft, currentIndex, expectedIssuerInstruction, feePayer)`. The calculation covers the whole draft's account grants and the consumer's outer instruction. [Cross-program example](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-account-facts/README.md)

For a declared chain, include its Rust constant in the manifest's `facts` list. The TypeScript SDK exports `accountFacts` and `bindAccountFact` so wallets can bind their expected instructions using the program's roles and signed index offsets. [Generate and use a policy contract](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-derived-facts/README.md)

In 0.6, `hopper compile --emit ts <manifest> --out-dir generated/shop` writes importable TypeScript modules into a new directory. A source-generated manifest includes `describeInstructionCalls(ix, programId)` in the client. Use it to inspect the keys passed into recognized cross-program calls and the conditions under which they appear. [Funded escrow walkthrough](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-escrow/README.md#inspect-a-settlement-before-signing)

The generated SDK also exposes `describeInstructionCalls(ix, programId).outcomes`. A declared field outcome names the role, field, relation and argument. For a fixed-position operand the SDK returns a copy of its encoded bytes. [Read a deposit's contract](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-smoke/README.md#caller-specified-field-outcomes)

## Start an Anchor port

`hopper port --idl <anchor.json> --crate <anchor-crate> --out <new-directory> --local-hopper <hopper-checkout>`
creates a standalone crate with the original selectors, account roles and
custom error numbers. Each stub takes the original arguments, decoded and
checked. Integer, boolean, public key and fixed byte-array returns have typed
signatures. Byte arrays can contain 1 to 1,024 signed or unsigned bytes.
Other return shapes are identified on the handler for the author to implement.
Ports with arguments use
`decode_checked { * }`. If an IDL type has no checked decoder, the build
names the instruction and field that need a custom parser. Docs in the IDL become doc
comments. An address the IDL fixes for an account becomes an `address`
constraint. An invalid fixed address stops generation and names the field.
Seeds and relations are notes on the field. With `--crate`, the CLI checks
handler names in the original inline program module. It points out source
handlers that take a context and are absent from the IDL. For a matching
crate-root context in `src/lib.rs`, the generated fields show the original
field types and account attributes as review comments. This can recover
details that a legacy IDL omitted, including a PDA's seeds or a `has_one`
relationship. Follow imports, nested groups and configuration in the original
crate when reviewing those comments.
Implement the handler bodies and account checks, and verify original
client requests before upgrading.

If the original program uses canonical bumps throughout, add
`--pda-bumps canonical`. The generated handlers derive each address before
running your code and return Anchor error 2006 on a mismatch. This mode
supports literal bytes, public-key arguments, required account keys, integer arguments in
little-endian order, strings and bytes. The derivation program can be the
current program, a constant address or a required account. Generation
stops and names the recipe if it cannot translate one. Check bump policy
and seed encoding against the original source. An IDL alone omits the
program's bump expression.

Use `--local-hopper <directory>` to build against a framework checkout.

## Port a program from its source

`hopper port --source <program-crate> --out <new-directory>` rewrites an
Anchor, Quasar or Pinocchio program as a Hopper crate. `PORTING.md`, in the
new crate, lists what the port left for you and each place where Hopper
behaves differently, by file and item.

Start with entries marked **Build blocked**. Each names a check to restore
and has a matching `compile_error!`. Test that the port refuses the
original bad input before removing the diagnostic. A call to `assign`
needs an authorization review. The translator leaves it in place without
adding an unsafe block. For existing token accounts the generated checks
cover the owner, initialized base and Token-2022 account type. Review
extension-specific policies separately.

- A Pinocchio program, 0.8 to 0.12, stays on Hopper's raw layer. Its
  instruction data, account bytes and own error codes are the original's,
  so it can upgrade the deployed program and keep its accounts. A Hopper
  call that refuses with another code than Pinocchio's is named in
  `PORTING.md`. pinocchio-system and pinocchio-token calls become Hopper's
  builders. The entrypoint becomes `hopper::fast_entrypoint!`, which reads
  the account table the loader writes instead of walking every account
  record.
- An Anchor or Quasar program becomes a `#[program]` crate. Its state,
  account contexts, constraints, handlers, events, errors and its calls to
  the System and Token programs are carried over. A call into another
  Anchor program is left as written, and `PORTING.md` names it. Bounded
  `String` and `Vec` fields move to the account's tail. Anchor's zero-copy
  accounts become layouts held in place, their integers wire values read
  with `.get()`, and an account that arrives zeroed gets its header first.
  An `AccountInfo` becomes Hopper's `AccountView`, whose fields are
  methods, and the accounts after the context stay a slice that refuses
  none. A Borsh struct whose fields all have a fixed size becomes a pod
  struct, read in place, and a `Vec` argument of fixed-size elements a
  bounded slice. It is a new program: its accounts start with Hopper's
  header and Anchor's 8-byte instruction selectors become 1-byte tags, so
  rebuild clients from its manifest. Custom error numbers are kept.

The new crate's `Cargo.toml` keeps the original's name, version, edition,
authors, description, license, dependencies and features.

Add `--local-hopper <hopper-checkout>` to build against a framework
checkout. Build the port and run the original's tests against it before
you deploy it.

## Install

Install the 0.6.0 release:

```bash
cargo install hopper-cli --version 0.6.0 --locked
```

Registry availability is tracked on the [release status page](https://hopperzero.dev/docs/release-status).
To build from a source checkout:

```bash
cargo install --path tools/hopper-cli --locked
# or: cargo run --locked -p hopper-cli -- help
```

In the framework checkout, `hopper build -p hopper-tail-lab --arch v3` builds the bounded-tail example for sBPF v3. `hopper build --host` uses the host Rust toolchain.

## Commands

Audit schema 2, new in 0.6, binds required quality gates to execution
receipts. `audit-check` verifies the recorded command, date, exit code, output
log, and current source inventory (including Markdown used by documentation
tests), so editing, adding, or removing these inputs invalidates the
old result. Record a run with `scripts/record-quality-gate.py` from the
repository. Receipts are local evidence, not independent review or signed CI
attestations. See the [self-audit guide](https://hopperzero.dev/docs/self-audit).

Since 0.6, `audit-check` refuses empty required-evidence or
required-gate sets, ambiguous identifiers, empty commands, and malformed dates.
Its current-gate count includes only fresh successful attestations. Run
`hopper audit-check --strict --json` to use the readiness report as a CI gate;
this verifies the supplied evidence and does not run its listed commands.

```
Compile
  hopper compile --emit <rust|ts|kit|kt|py|go|c|rust-client|idl|codama|schema|manifest> [<manifest>|--package <name>|--program-id ...]
                                      Emit lowered Rust, client SDKs, Hopper public IDL, a Codama IDL, or manifest
  hopper compile --emit codama <manifest> --address <pubkey>
                                      Codama IDL: a root node the Codama library and its renderers read
  hopper compile --emit manifest --package <name>  Generate hopper.manifest.json (the Effect ABI carrier) from package source

Verify
  hopper verify [<manifest>] [<.so>]        Check manifest integrity and report layout-anchor diagnostics
  hopper verify --release <manifest> <.so>  Require the exact versioned interface commitment in the ELF
  hopper verify --package <name>            Infer manifest and SBF binary from a workspace package
  hopper verify --effects <bundle|dir>      Effect gate: verify evidence bundles against the manifest's
                                            published write contract (changed ⊆ acquired ⊆ authorized,
                                            via the separately runnable Grillo verifier); any violation fails
  hopper verify --authority-baseline <old-manifest> [--baseline-so <old.so> | --baseline-program <id>]
                [--candidate-buffer <addr> | --candidate-program <id>] [--cluster <name|url>]
                                            Authority gate: exit 2 when an instruction gains authority
                                            (dropped signer, new writable, wider field ranges, removed PDA,
                                            has_one, owner, or address binding, new CPI program), exit 3
                                            for review; --authority-report / --authority-approval record
                                            and approve a reviewed widening for that exact manifest pair
  hopper publish-check --package <name>     Run interface binding, docs, feature, client, and fuzz gates
  hopper publish-idl --manifest <path> --program-id <pubkey> [--cluster <name>|--url <rpc>] [--yes] [--dry-run]
                                            Publish a lossless Solana IDL v0.1.0 projection through Program Metadata
  hopper publish-security --file security.json --program-id <pubkey> [--init] [--read] [--dry-run]
                                            Publish, scaffold, or read back the security.txt record (seed "security")
  hopper publish-manifest --manifest <path> --program-id <pubkey> [--read] [--dry-run]
                                            Publish or read back the full Hopper manifest (seed "hopper-manifest")

Schema
  hopper schema export                         Static account-schema format reference
  hopper schema export --manifest <manifest>   Normalize Hopper manifest JSON
  hopper schema export --idl <manifest>        Hopper public IDL JSON
  hopper schema export --codama <manifest> --program-id <pubkey>  Codama IDL
  hopper schema export --anchor-idl <manifest> --program-id <pubkey>  Conditional current Solana IDL v0.1.0 projection
  hopper schema validate <manifest> [--against <live>]  Check current and live layouts
  hopper schema diff @old-layout.json @new-layout.json  Field-level diff between versions

Inspect
  hopper inspect <hex>               Raw header decode
  hopper inspect layout <manifest> <hex>  Decode fields using a program manifest
  hopper inspect segments <hex>      Segment registry map
  hopper inspect receipt <hex>       Decode a state receipt

Explain
  hopper explain <hex>               Human-readable headered-account explanation
  hopper explain account <hex>       Explicit headered-account explanation
  hopper explain receipt <hex>       Explain a receipt in plain English
  hopper explain compat @old-layout.json @new-layout.json  Explain compatibility report
  hopper explain policy <pack>       Explain a named policy pack
  hopper explain layout <manifest>   Explain layout fields, intents, fingerprint
  hopper explain program <manifest>  Explain entire program pipeline
  hopper explain context <manifest> [--type <ContextName>]  Explain instruction contexts and generated accessors
  hopper explain instruction <manifest> <tag|name>  Explain one instruction's accounts and policy
  hopper explain <tx-signature>      Decode a confirmed transaction against local or application-provisioned legacy manifests
  hopper explain <program-id>        Fetch an application-provisioned legacy manifest PDA and explain the program

Compatibility
  hopper compat @old-layout.json @new-layout.json       Compatibility report
  hopper compat --why @old-layout.json @new-layout.json Compatibility report with explanation
  hopper plan @old-layout.json @new-layout.json         Migration plan with steps

Lifecycle
  hopper init [path]                 Create a Hopper-native project scaffold with minimal, NFT, Token-2022, or DeFi templates
  hopper add [-i|-s|-e <name>]       Scaffold instruction, state, or error files
  hopper build [--host|--sbf]        Build the current project (default: SBF)
  hopper test                        Run host-side tests for the current project
  hopper deploy [--dry-run] [--no-build]  Quote live loader-v3 rent or build and deploy with Cargo.lock pinned
  hopper upgrade --program-id <id> [--cluster <c>]  Rebuild and upgrade a deployed program in place
  hopper close --program-id <id> [--cluster <c>]    Close a program or buffer and reclaim rent
  hopper migrate --program-id <id> [--cluster <c>]  Upgrade a program carrying a layout migration
  hopper buffers <list|close>        List or close stranded loader buffers
  hopper dump [--no-build]           Disassemble the built SBF binary
  hopper clean [-a|--all]            Remove generated build artifacts while preserving keypairs

Keys
  hopper keys new <path>             Generate a program/keypair json file
  hopper keys list [<path>...]       List pubkey and path for each keypair
  hopper keys print <path>           Print the base58 pubkey of a keypair
  hopper keys sync <path> [--src <file.rs>]  Sync declare_id! from a keypair pubkey
  hopper keys pda <seed>... [--program <id>]  Derive a PDA and canonical bump

Config
  hopper config get <key>            Read a saved Hopper CLI config value
  hopper config set <key> <value>    Write a saved Hopper CLI config value
  hopper config list                 Show saved Hopper CLI config values

Transactions
  hopper tx explain <signature>      Fetch and explain an on-chain transaction
  hopper tx send --program <id> ...  Send one instruction with explicit metas and hex data, signed locally
  hopper tx send --v1 ...            Same, as a SIMD-0385 transaction v1 envelope (4,096 bytes, config mask)
  hopper tx simulate <tx-base64>     Simulate a pre-built transaction
  hopper tx submit <tx-base64>       Submit a pre-built transaction

Shell
  hopper completions <shell>         Emit bash, zsh, fish, or PowerShell completions
  hopper version                     Print CLI version and linked schema version

Profiling
  hopper profile bench               Run the primitive benchmark lab and emit JSON/CSV artifacts
  hopper profile elf <program.so>    Static SBF symbols, CU-ish estimates, sections, flamegraph export
  hopper profile elf <program.so> --baseline <folded.txt> --fail-on-growth <bytes> --fail-on-growth-pct <pct>
                                     Size gate: exit 2 when .text grew past both thresholds

Contention
  hopper contention <manifest>       Per-instruction write-lock and signature footprint the
                                     declaration fixes (no measurement), plus the accounts a
                                     proven write set shows are read-only
  hopper contention <manifest> --max-block-cost <CU>   Fail (exit 1) over a ceiling: a CI gate
                                     on declared lock footprint. Not a transaction's block
                                     cost (the requested CU limit dominates that) and not
                                     the compute a handler burns

Audit evidence
  hopper audit-check [--strict]      Verify content-addressed audit evidence, freshness, and blockers

Project Health
  hopper lint                        Run Hopper project diagnostics
  hopper lint zc                     Scan typed-context sources for zero-copy footguns
  hopper lint --deny-escapes         Policy-escape audit as CI errors (flags ledger-bypassing accessors)
  hopper solana-check [--all]        Check SBF crate shape and Hopper entrypoint invariants
  hopper expand                      Show lowered macro output for the current project
  hopper doctor                      Check toolchain and workspace health
  hopper feature-gate [--cluster <c>] [--json] [--require <name-or-pubkey>]...  Check finalized runtime prerequisites

Adversarial Testing
  hopper fuzz generate --program <manifest> [--out <plan>] [--corpus <dir>]
                                     Generate deterministic seeded cases and invariant hooks
  hopper fuzz check --program <manifest> [--plan <plan>]
                                     Fail when a committed case plan is stale
  hopper fuzz run --program <manifest> --adapter <executable> [--plan <plan>]
                                     Execute cases through an application adapter; fail closed on
                                     missing results, skips, failures, or unchecked invariants

Direct aliases
  hopper decode <hex>                Alias for inspect
  hopper segments <hex>              Alias for inspect segments
  hopper receipt <hex>               Alias for inspect receipt / receipt
  hopper diff @old-layout.json @new-layout.json  Alias for schema diff
  hopper schema-export               Static account-schema format reference

Client SDK
  hopper client gen --ts <manifest>  Generate TypeScript client SDK
  hopper client gen --kit <manifest> Generate Solana Kit client
  hopper client gen --rust <manifest> Generate Rust client SDK
  hopper client gen --kt <manifest>  Generate Kotlin client SDK (org.sol4k)
  hopper client gen --py <manifest>  Generate Python client SDK
  hopper client gen --go <manifest>  Generate Go client SDK
  hopper client gen --c <manifest>   Generate C client header
  hopper actions gen --program <manifest> --out api/actions  Generate Solana Actions route scaffolds
  hopper mobile gen --program <manifest> --target kotlin|react-native  Generate mobile binding stubs
  hopper test-gen security --program <manifest>  Generate a security test matrix scaffold

Fetch
  hopper fetch <program-id> [--rpc <url>] [--json]  Read an application-provisioned legacy MANIFEST_SEED PDA

Interactive
  hopper interactive <manifest>      Interactive terminal explorer
  hopper ui <manifest>               Alias for interactive

Manager
  hopper manager summary <manifest>  Program overview
  hopper manager identify <manifest> <hex>  Identify account type
  hopper manager decode <manifest> <hex>  Decode all fields with values
  hopper manager instruction <manifest> <tag|name>  Instruction details and policies
  hopper manager layouts <manifest>  List all layouts with fields
  hopper manager policies <manifest>  List policy packs with mappings
  hopper manager events <manifest>   List events with fields
  hopper manager fingerprints <manifest>  Show all layout fingerprints
  hopper manager compat <manifest> <hex-old> <hex-new>  Compare two account versions
  hopper manager receipt <hex>       Decode a state receipt
  hopper manager explain <manifest>  Full human-readable summary
  hopper manager diff <manifest> <hex-before> <hex-after>  Semantic field-level diff
  hopper manager simulate <manifest> <instruction>  Preview instruction requirements
  hopper manager invoke <program-id> <instruction> [options]  Build one instruction from the manifest and send it
  hopper manager crank list|run <manifest> [options]  List or run the instructions marked as cranks
  hopper manager fetch <program-id> [--rpc <url>]  Read a legacy MANIFEST_SEED PDA and show its summary
  hopper manager interactive <manifest>  Interactive terminal explorer
```

`compile --emit idl` emits Hopper's public IDL; the current Solana IDL v0.1.0
projection is the separate `schema export --anchor-idl` path. That projection
is fail-closed and succeeds only when Hopper's wire and account surface is
losslessly representable. It currently refuses Cicada because its u16-prefixed
bounded `route_data` and dynamic remaining-account contract cannot be encoded
faithfully. The supplied `--program-id` is the expected address written at the
IDL's top level; this offline export does not query RPC or prove deployment.
The projection carries Hopper's exact wire discriminators and marks account
bodies with custom `hopper-zero-copy-v1` serialization. Consumers therefore
need a Hopper-aware decoder rather than Anchor's Borsh codec.

The short compatibility, diff, and plan commands interpret unprefixed inputs as
inline layout JSON. Prefix file paths with `@`.

When run inside a Hopper package that already contains `hopper.manifest.json`,
`hopper compile --emit rust` can infer that local manifest automatically. Use
`--package <name>` to target another workspace member and `--out <path>` to
write the lowered preview instead of printing it.

Use `hopper solana-check --all --build-sbf` before publishing deployability
claims. It checks the same crate shape the Solana SBF workflow enforces:
`cdylib` output, exactly one Hopper backend feature, path-qualified SBF macros,
and a successful `cargo build-sbf` for each program crate. Actions, mobile, and
security-test commands are manifest-backed scaffolds unless a project extends
the generated files into a production workflow.

Docs: <https://docs.rs/crate/hopper-cli>

## Packed indexed pages

For indexed layouts with a ten-byte header, `hopper compile` writes
`indexes[].addressId` for PDA derivation. The generated TypeScript
decoder checks `layouts[].layoutId` against account bytes 2 through 9.
The CLI rejects a missing or inconsistent address ID on these pages.
Use a matching CLI and rebuild the client when migrating a collection.

## Record-aware TypeScript clients

The generated SDK exports `scheduleTransactions` for ordered groups of compiled Solana transactions. It accounts for fee payers and resolved lookup addresses. The companion `index-fit` command accepts `objective: "dependencyDepth"` to fit indexed state against the same conflict-order model. [Schedule compiled messages](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/CLIENT_GENERATION.md#schedule-compiled-transactions)

In 0.6, `hopper compile --emit ts <manifest> --out-dir <directory>` emits ordinary instruction builders that supply the pages for named record handlers when remaining accounts are omitted. An explicit remaining-account array still selects the raw account list. Generated clients consume the compiled placement in the manifest, including packed slot tables. Use `captureRecordWorkload` on compiled messages to recover logical reads, writes and fixed account privileges for `hopper-topology index-fit`. [Client example](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/CLIENT_GENERATION.md#capture-record-access-from-signed-messages)

## Support

Hopper is open-source Solana infrastructure. Public-goods support and donations
can be sent to `solanadevdao.sol` / `F42ZovBoRJZU4av5MiESVwJWnEx8ZQVFkc1RM29zMxNT`.

Donation URI: <solana:F42ZovBoRJZU4av5MiESVwJWnEx8ZQVFkc1RM29zMxNT?label=solanadevdao.sol>

## License

Apache-2.0
