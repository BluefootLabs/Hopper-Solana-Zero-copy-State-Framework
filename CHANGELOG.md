# Changelog

All notable changes to Hopper land here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html) once
1.0 ships; pre-1.0 minor versions may break the API.

## Unreleased

- Host System transfers now reject a source carrying account data and
  refuse to debit an account owned by another program. A refused transfer
  leaves the payer balance, account length and state unchanged.

- Add `#[since(N)]` for headerless accounts that store their seeds. A
  marked field arrived in revision `N` and is stored between the stored
  seeds and the final tag, so nothing the first revision wrote moves and
  the tag stays the last byte. The length says which revision wrote an
  account: the vault in the guide is 49, 50 or 58 bytes and the program
  takes no other length. Accounts already on chain need no migration.
  `init` creates the newest revision, as `INIT_SPACE` and `NEWEST_LEN`
  say. A generated `<Name>Later` trait reads the fields on `State` and
  `StateMut`, with the default on an older account, and `<Name>LaterMut`
  writes them. `set_<field>_paid_by` grows an older account first, paid
  by a System account that signs, and
  `StateMut::receive_system_transfer_growing` grows it on a transfer the
  program makes anyway. Core loaders and manifest descriptors take each
  revision's length, and a kept bump stays at its original offset. Code
  that builds `AccountDescriptor` or `AccountExpectation` with a struct
  literal must set `later`: use `&[]` for a fixed layout. A field takes
  one `#[since(N)]`, and its name must be new to the layout and to the
  held account's methods. Direct `realloc` on a headerless account fails
  at compile time. On the framework vault with one later field, set by
  two added instructions, the binary is 8,880 bytes against 5,928.
  Creation, deposit, withdrawal and close take 1,355, 1,233, 88 and 107
  CU against 1,352, 1,230, 81 and 104, and growing an older account
  takes 1,408. With no added instruction, where a deposit grows the
  account on its own transfer, the binary is 7,112 bytes. A layout with
  no marked field builds to the same bytes as before. Not done yet:
  generated clients, Codama, the manager and the CLI refuse an account
  longer than the first revision, which includes every account `init`
  creates, and `layout_lock` compares the first revision only.

- `hopper port --source` now reports untranslated checks in `PORTING.md`
  and stops the generated build. It checks existing mints and token
  accounts for initialization and layout. It reads the owner safely
  and leaves unproven ownership changes for review.
- A private helper reading one nested layout can take that layout directly.
  The enclosing context still validates the group's signer and constraints.
- `hopper init` keeps declared workspace members and makes a standalone
  crate when an unrelated parent workspace rejects the new package.
- The [December 18 comparison](audit/upgrade-review-2026-12-18/scorecard.md)
  reports direct Pinocchio ports separately from managed programs.

- `hopper port --source` reads Pinocchio programs written for 0.8 to 0.12,
  with pinocchio-system and pinocchio-token, and writes the same program on
  Hopper's raw layer: the same instruction data, account bytes and the
  program's own error codes, so it can upgrade the deployed program.
  `PORTING.md` names each call that behaves differently or refuses with
  another code.
- `hopper port --source` carries Anchor's zero-copy accounts over.
  `AccountLoader` becomes `State` or `StateMut`, a `#[zero_copy]` struct
  becomes a `#[hopper::pod]` struct with wire integers, an
  `#[accessor(Pubkey)]` field becomes an `Address`, and the handler writes
  the header of a `zero` account first. The `zero-copy` program of
  Anchor's zero-copy example and its chat example port and build.
- `hopper port --source` reads an Anchor `AccountInfo` as Hopper's
  `AccountView`. Its `is_signer`, `is_writable`, `executable`, `key` and
  `owner` fields become methods on the context's accounts, on the accounts
  after the context and in helpers. `ctx.remaining_accounts` becomes
  `ctx.remaining_accounts_raw()`, a slice that refuses no account, as
  Anchor's did. A helper that took an `AccountLoader` takes the layout,
  and an account checked with `AccountLoader::try_from` is checked with
  the layout's `load`.
- `hopper port --source` moves bounded `String` and `Vec` fields to the
  account's tail, and reads Quasar's `Remaining` accounts and `ArrayString`
  arguments. Quasar's multisig example ports and builds.
- `hopper port --source` turns an Anchor struct serialized with Borsh into
  a `#[hopper::pod]` struct when every field has a fixed size, so a layout
  holds it in place and a handler takes it as an argument, read where it
  sits in the instruction data. A `Vec` argument of fixed-size elements
  becomes a `BoundedSlice`, bounded by the 10 KiB of data an instruction
  can carry, so it refuses nothing a caller could send. An event that
  holds a `String` or `Vec<u8>` logs its fields as Borsh wrote them, after
  Hopper's one-byte event tag, and `emit_cpi!` sends them through Hopper's
  self-CPI, up to 512 bytes.
- `hopper port --source` flattens an Anchor context that nests another,
  writes the standard library's `String` and `Vec` through `alloc` where
  Hopper's prelude has types of those names, and maps library calls such
  as `sol_log_data`, `get_associated_token_address` and
  `Rent::from_account_info` to Hopper's.
- `hopper port --source` follows a Pinocchio 0.8 or 0.9 program's views
  and keys through `Option`s, tuples, `if` and `match`, through a lamport
  borrow guard held over several statements, and through a module that
  imports Pinocchio's names from its parent. Raw `syscalls` keep their
  names under `hopper::substrate::syscalls`.
- Fix the port's `Cargo.toml`, which wrote the scaffold's license and
  description. It now keeps the original's version, authors, description,
  license, links and `publish`, read through the workspace where the
  original inherits them.
- `hopper port --source` gives a Pinocchio program Hopper's
  `fast_entrypoint!`, which takes the accounts from the table the loader
  writes, where Pinocchio's entrypoint walks every account record. On
  pina's Pinocchio counter the port's increment costs 1,717 compute units
  against the original's 1,719, in 5,272 bytes against 5,336, and an
  instruction refused at entry costs 18 with 32 accounts where the original
  takes 268.
- Fix `hopper init` and `hopper port`, which turned off `hopper-lang`'s
  default features and with them the account table, so a new or ported
  `#[program]` crate walked every account record at entry, about 13
  compute units an account. The minimal template refused an instruction
  with 32 accounts for 447; it now takes 40. The dependency line in
  `docs/GETTING_STARTED_SERIOUS.md` had the same mistake.
- Fix the `nft-mint`, `token-2022-vault` and `defi-vault` templates of
  `hopper init`, which have not compiled since the prelude was split in May,
  so not in 0.5.0 or 0.6.0 either. They named `hopper_load!`,
  `TypedAddress`, `find_and_verify_pda` and `SegmentBorrowRegistry` without
  importing them, and now import them from `hopper`, `hopper::account` and
  `hopper::systems`.
- Fix two Anchor ports that did not build: a context whose instruction
  argument is a `String` now gets `ctx_args`, and a macro call keeps the
  original's trailing comma.
- Fix the deprecated `Transfer`, `MintTo`, `Burn` and `Approve` token
  builders (`legacy-token-instructions`) with multisig signers. They listed
  the multisig account as a signer. They now list it as a plain account,
  as the checked builders and SPL Token's own constructors do.

- Keep stored revision fingerprints stable when the managed import
  chooses an 11-byte standalone header. This [restores both grant IDs](audit/revision-snapshots-2026-12-17/README.md#managed-grant-compatibility)
  and removes 16 bytes from the affected build.
- Generate the revision record address and authenticated snapshot reader
  from the same declaration in Rust, Python, C, Go, Kotlin, web3.js and
  Kit. The readers require both accounts and a matching slot. Missing or
  out-of-range slots fail even in untyped JavaScript. The readers refuse
  fields and checks they cannot validate. [Replay the shared cases](audit/revision-snapshots-2026-12-17/README.md).
- Hash the 32-byte authority and its recovered bump as one slice and
  move the invalid-seed return out of the common path. The shared
  counter saves 7 CU on each upgrade, read and increment.

- Fix `StateMut::resize` and `resize_paid_by` on a layout with no header.
  They changed the length of an account that is loaded at one exact
  length, after which no instruction took it. Both now return
  `InvalidRealloc`.
- Add `StateMut::grow_paid_by`. The payer sends the rent of the bytes
  added, whatever the account holds. `resize_paid_by` counts lamports
  above the rent toward the new rent, which spends a balance the program
  tracks. It is unchanged. Use `grow_paid_by` for accounts that hold a
  balance.
- Managed layouts give a fixed declaration with a discriminator above 7,
  a version above 7 or no discriminator an 11-byte header in place of 16.
  A managed declaration that already has accounts on chain changes form:
  keep `#[hopper::account]` on it.
- A managed role with no constant first word is refused once, in the
  words of the declaration.
- The vault example builds its test account from the layout.

- [Generate revision record addresses](audit/revision-clients-2026-12-17/README.md)
  from `revisions = [record = CURRENT]` in `hopper::program_manifest!`.
  `hopper client gen` now accepts `--kit` and `--rust`. Go fills required
  fixed keys left at zero. Go and Python reject a
  conflicting explicit key. Refresh generated clients after a role changes.
- Reduce the shared counter upgrade ELF from 8,256 to 8,096 bytes.
  Registration, migration, read and increment now take 1,402, 444, 439
  and 548 CU, with the same nine-byte instance and eight-byte shared ID.
- Use Hopper's SHA-256, canonical PDA search and Base58 parser in
  `hopper-derive`. Remove its production dependencies on `sha2`,
  `curve25519-dalek` and `bs58`.

- Add [`SharedRevision`](audit/shared-revision-2026-12-17/README.md) for address-bound accounts with a leading bump. A nine-byte counter keeps its address and full value range. Each new revision has one shared eight-byte fingerprint record. The on-chain reader needs that record and the original signer. Rust clients can verify snapshots of both accounts together.

- Add [`Revision<Origin, Body>`](audit/managed-revision-2026-12-17/README.md) for managed PDAs whose new body frees eight bytes. Each access checks the creation address, full current layout ID and version. The grant example keeps both stored keys and supports reads without a signer through two in-place upgrades. Hashing adjacent stored keys together saved 224 program bytes and 1 CU each on upgrade, active read, update and settlement.

- Reduce the [signed vault upgrade](audit/origin-cost-2026-12-16/README.md) from 1,667 to 460 CU and its program from 9,864 to 9,536 bytes. The separate full origin check fell from 1,599 to 389 CU. Both still reject on-curve addresses and enforce the declared bump policy. Existing declarations, client recipes and account sizes are unchanged. The replay also compiles both upgrade examples in the program guide.

- Add [managed layouts](docs/WRITING_HOPPER_PROGRAMS.md#managed-layouts-for-new-pdas) as a local import for new accounts. Seeded PDAs can bind their full layout ID at creation and recheck it on chain without the original seed accounts. A signed vault can migrate directly from that address to revision two. Existing declarations keep their addresses.

- Add [`SignerTail`](docs/WRITING_HOPPER_PROGRAMS.md#upgrading-a-headerless-account) for headerless PDAs derived from a fixed seed and one signing authority. The account trades its copy of the authority for an eight-byte layout ID, a bump, a revision and space for new fields. Every access checks the signature and PDA. The [49-byte vault replay](audit/signer-tail-2026-12-16/README.md) preserves address and rent through adoption and migration.

- Fix `validate_hot` for headerless bodies and packed discriminators. The CLI reads the matched header format and reports a missing signing bump without treating body bytes as a layout ID.
- Check retained signing bumps in account identification, the SDK and all seven generated clients. Regenerated Rust clients with a `keep_bump` layout add `ClientError::InvalidBump`. [Decoder checks](audit/decoder-parity-2026-12-16/README.md)

- Add [`#[program(layout_lock = "deploy/live.json")]`](docs/WRITING_HOPPER_PROGRAMS.md#checking-an-upgrade) to check full layout IDs against the typed accounts in an upgrade. The [vault replay](audit/layout-lock-2026-12-16/README.md) reproduces a field rename with an unchanged address, length and final tag. The lock rejects it during compilation.
- Reuse resolved PDA recipes across host manifest exports. This fixes an allocation leak when resolving constant seeds.
- Reject overlapping first seeds for equal-length address-bound types. Export field checks for both widths of a stored seed pair.

- Reject a zero `keep_bump` value with `InvalidSeeds` even when the final tag is intact. The stipend ELF falls from 5,272 to 5,264 bytes. A draw costs 1,293 CU, up three. [Agave 4.5 verification](audit/header-review-2026-12-16/README.md)
- Check all 64 bits of the bound counter seed and every bit of the any-bump counter tag in the compiled verifier. Both counter suites still replay the earlier nine-byte headers.
- Add `hopper schema validate candidate.json --against live.json` to compare full layout IDs and fields across upgrades. Check mixed header forms and reject inconsistent tag and header metadata.
- Read account tables through the loader frame and take the CPI metadata slice after initializing its entries. Both paths now pass Miri with the default borrow model.

- Add `#[account(tag0, ..)]` for fixed accounts that store no header. With `bind = b"word"` the layout is bound to its address through `Type::BOUND_SEED`, the word and the eight fingerprint bytes, and stores nothing that names it. The default counter drops from 18 to 9 bytes. With declared seeds the account closes with one tag byte taken from the fingerprint. The vault drops from 58 to 49 bytes. Both forms load on the exact length. Existing accounts keep their declaration.
- Add `keep_bump` to keep the creation bump before the final tag, so an account with no header can sign for its own address. The stipend fixture signs a token transfer from a 50-byte account.
- Compare every layout a program's contexts name when the program builds. Two layouts that one account's bytes could satisfy stop the build. `salt = N` moves the tag of one of two tagged layouts that share a length.
- Refuse `migrate_layout` and the epoch migrations for a layout with no header. Nothing in such an account holds a version.
- Mark a layout with no header in the manifest with `"headerLen": 0` and its `finalTag`. Generated TypeScript, Kotlin, Rust, Python, Go and C clients hold such an account to its exact length and final tag. The Codama IDL tells these accounts by size and by the constant in the last byte, and gives that byte's field its value as a default so a rendered encoder writes it. The Anchor IDL lists them as types. Output for a program without the form is unchanged.
- Read every header form in `hopper manager identify`, `decode`, `accounts list` and `accounts read`. The four commands took the nine-byte header for a sixteen-byte one and refused accounts shorter than sixteen bytes. `accounts list` now filters on what each layout stores: the size, and the fingerprint or the final tag at its own offset.
- Check the final tag and the bound seed in the benchmark verifier and in the devnet fixture runners. Add a devnet runner for the stipend.
- Pack the builds with no header. The counter deploys in 2,680 bytes, the vault in 5,400 and the treasury in 16,904, each below the smallest packed peer. [Every packed row](audit/header-forms-2026-12-16/packed.md)
- Hold every compared devnet instruction to the test VM's compute units, the canonical counter's creation included. Its program is deployed where the payer's canonical bump is the one the test VM searches to, and every compared creation starts from an empty address.
- Move the workspace to 0.7.0. `LayoutContract` gained two required constants, `SeedPart` and `LayoutKind` each gained a variant, `DescriptorIdlNode` gained a field, and `hopper_init!` and `hopper_exact_entrypoint!` take new forms, so every framework crate moves together. `hopper-topology`, which exposes the changed types, is 0.3.0. `grillo-manifest` is 0.2.1 and `hopper-builtins` 0.4.2: neither changed its API. `grillo-verifier` did not change and stays 0.2.0. None of these is on crates.io yet, where 0.6.0 is the current release.
- Note in `hopper port --idl` output that accounts the program adds can leave the header out. The Quasar starter's vault uses `tag0, keep_bump` and is 42 bytes.

- Add `seed_pair` for a final `u64` PDA seed and an immutable `u64` instruction value. Stored pairs take six or sixteen bytes. Both encodings have a full layout ID, and generated CPI signers recover the original eight seed bytes.
- Allow bind-time PDA creation to use a typed sibling field such as `treasury.proposal_nonce`. The generated reader takes a checked borrow and copies the field's wire bytes before the CPI.
- Keep the bump at the end of both paired layouts. A cut followed by zero-filled growth now fails with `InvalidSeeds`. [Replay](audit/seed-boundary-2026-12-16/README.md)
- Reduce the benchmark proposal from 156 to 146 bytes for the measured flow. Creation, approval and execution now cost 1,552, 174 and 252 CU. The treasury ELF grew 440 bytes to 18,128. Existing proposals need an explicit migration. [Replays and peer controls](audit/account-tail-2026-12-15/README.md)

- Allow `fixed_header` on indexed pages through version 63 at schema epoch one. The ledger holds 16 balances in 138 bytes at the original page addresses. The generated manifest records the address seed separately from the wire fingerprint. Existing pages need an explicit data migration. [Measurements](audit/account-domain-2026-12-15/README.md)

- Add `hopper pack --share-tails` to share identical paths to a common return routine. The counter packs to 2,752 bytes, vault to 5,400 and treasury to 17,000. [Per-peer comparison](audit/gate-calls-2026-12-15/packed.md)
- Support Hopper write checker calls with `--short-loads --gate-calls` on trusted Rust links with retained relocation records. This step saves 56 vault bytes and 104 treasury bytes before sharing return paths. Unresolved calls still fail. [Link and refusal tests](audit/gate-calls-2026-12-15/README.md)
- Test two deposit schedules and an independent System Program transfer to the same vault. The vault must keep separate records of funds owed and deposits made.

- Add `hopper pack --short-loads` for direct-call sBPF v3 programs. On top of compact headers and folded returns, the counter loses 88 bytes and saves two CU each on creation and update. Checked hello loses eight bytes. The [deployment comparison](audit/account-words-2026-12-15/packed.md) includes the same options on peers.
- Exercise the full approval count and both execution states on the [compiled proposal account](audit/account-words-2026-12-15/README.md#proposal-storage), including overflow and unchanged state on refusal.

- Add `PermissionByte` to pack up to seven permissions and an enabled flag in a `u8`. The treasury example now needs 91 bytes per member and 17,688 program bytes. Updating a member, approving a proposal and executing it each save one CU. Existing member accounts need a layout migration. [Measurements and compatibility checks](audit/member-storage-2026-12-15/README.md)
- Drain a closing account under one data borrow, check both balance permissions before moving funds and clear the record through the runtime. The vault shrank from 6,080 to 5,960 bytes and close fell from 118 to 107 CU. Treasury shrank to 17,720 bytes and member removal fell from 185 to 175 CU. [Results and refusal tests](audit/vault-dispatch-2026-12-15/README.md)
- Share the final subtraction when returning built-in and custom errors. Counter, vault and treasury each shrink by eight ELF bytes. Counter ties Pinocchio r2 at 3,200 bytes. All 17 instruction costs and five account layouts are unchanged. [Measurements](audit/vault-dispatch-2026-12-15/scorecard.md)
- Test all 64 fingerprint bits in each compiled account type. Replay incompatible layouts at the same PDA and swap valid fingerprints across treasury accounts. [Replays](audit/layout-identity-2026-12-15/README.md)

- Support `#[account(tag9, seeds = [...])]` for new fixed accounts at version one and epoch one. The reserved byte must match exactly. The fingerprint still covers eight bytes. Vault, treasury, member and proposal each save 2,575 lamports. Twelve instructions cost less and five held steady. [Builds and replays](audit/seeded-tag-2026-12-15/README.md)
- Read the discriminator and version from their packed positions in `LayoutContract::check_disc` and `check_version`. Decode seeded tags in generated clients and reject a mismatched fingerprint even when a manifest lists only one seeded type.
- Resolve the devnet fixture offsets from the measured account lengths and check the stored authority and bump for both vault and treasury.

- Reduce the shared entrypoint error conversion by eight bytes on the counter, vault and treasury. All 17 instruction costs and 184 compiled counter, vault and stored-authority replays held steady. [Comparison and rejected trials](audit/tag9-2026-12-15/README.md)
- Add `#[account(tag9, discriminator = 1)]` for fixed accounts without stored seeds. The [default counter](audit/tag9-2026-12-15/README.md) uses 18 bytes and 375,950 lamports. All eight fingerprint bytes remain. Existing layouts require an explicit migration.
- Fix the native borrow guards so a second view can check the shared borrow byte while a guard is live. [Strict-provenance Miri tests](audit/counter-layout-2026-12-15/README.md#borrow-guards) cover nested reads, duplicate slots and guard release across 810 loader frames.

- Bind an exact pair of account views locally when the generated PDA check reuses the owner address. The [19-byte counter with `fixed_header`](audit/counter-layout-2026-12-15/README.md) measured 325 CU in a 3,216-byte ELF before the packed tag change. Existing `header11` accounts keep their format.

- Check each hello and counter variant against both the retained run and Git HEAD, including CU, program size, account length and minimum balance.

- Keep a single rent read beside signed `InitAccount` creation. [Counter and vault each lose 16 bytes](audit/counter-size-2026-12-15/README.md) with unchanged instruction costs and account sizes. Add 32 compiled checks for the stored-authority counter with live rent and a caller-supplied bump.

- Share rejected account counts between neighboring instruction limits and load the installed write policy once per balance transfer. Both debit and credit checks still run in order. Inline the balance calculation for derived PDAs with a dedicated creation call. [Counter, vault and treasury lost 88, 176 and 152 bytes](audit/binary-size-2026-12-15/README.md) with unchanged CU on all 17 instructions.

- Validate the packed epoch and version together in generated TypeScript account decoders. [Run the decoder test](audit/fixed-header-2026-12-15/client/verify.py) against all 256 control bytes.
- Add `#[account(fixed_header)]` for fixed layouts at schema epoch one. It packs versions through 63 and the epoch into one byte, keeps all eight fingerprint bytes and selects `header11` for larger versions. Existing layouts retain their wire format.
- Use the shorter header for the stored-seed fixtures. [Four accounts save 2,575 lamports each](audit/fixed-header-2026-12-15/README.md). Eleven calls cost less. Vault and treasury binaries shrink by 24 and 104 bytes. The default counter retains `header11` and gains a truncated-account regression test.

- Reduce the shared dispatcher's custom error conversion. [Counter, vault and treasury each lost eight bytes](audit/header11-2026-12-14/dispatch/README.md), with the same CU on all 17 instructions and 56 counter and vault replays.
- Read the layout fingerprint at its manifest offset in the SDK, CLI and generated clients. The compiled counter regression test checks all three header formats and rejects increases in refusal costs.
- Add `#[account(header11)]` for new, fixed layouts at schema epoch one. The epoch occupies one byte and the full fingerprint follows at offset 3. The [five comparison accounts](audit/header11-2026-12-14/README.md) each saved another byte and 2,575 rent-exempt lamports. All 17 instruction costs and all four program sizes held steady. Existing declarations keep their wire format. Switching formats requires migration.
- Add `#[account(header12)]` for new fixed accounts at schema epoch one. The layout keeps the 64-bit fingerprint and uses the flag word for the epoch. Existing declarations keep their original wire format. The five comparison accounts [saved four bytes and 10,300 lamports each](audit/header12-2026-12-14/README.md). Each creation saved 1 CU and three programs shrank. The [first 11-byte experiment](audit/header12-2026-12-14/epoch8/README.md) raised compute costs on seven calls and was dropped.

- Move the workspace and both benchmark verifiers to Mollusk 0.18.1 and Agave 4.5.0. Pin host Rust 1.99.1 and `cargo-build-sbf` 4.6.0. [The new baseline](audit/agave-4.5-2026-12-14/README.md) uses sBPF v3 and reports rent alongside account bytes.
- Resolve nested Cargo workspaces from the nearest manifest with a workspace table. Comments containing `[workspace]` no longer redirect package selection.
- Generate Rust field shorthand for unchanged state fields. Wire conversions remain explicit. The quoted-rent test now verifies the runtime rejection of a one-lamport shortfall.

- `hopper deploy` and `hopper upgrade` stop before the upload when the target cluster would refuse the binary's format. Mainnet-beta, devnet and testnet have all refused sBPF v0, v1 and v2 for a new program or an upgrade since SIMD-0500 activated, and Solana CLI releases before 4.5.0 upload the whole buffer before the loader says so. The command reads the version from the binary and, for an older one, the feature account from the cluster, then names the slot and the rebuild. A cluster without the restriction, such as a local validator started without it, still takes the older formats.
- `hopper doctor` names the current build tool when it is missing: `cargo install cargo-build-sbf --locked`. It named `solana-cargo-build-sbf`, which stopped at 4.0.0, and the Solana installer, which has not included the tool since Agave 4.5.0.
- [Solana network compatibility](docs/SOLANA_NETWORK.md) has a December 14 feature check: the deployment restriction on all three clusters, the SHA-512 syscall on mainnet-beta, rent at 2,575 lamports per byte, and upgrades that resize the program data account. It also lists what changed for a project in the Agave 4.5.0 tools, and the getting-started guides name the build tool to install.
- Record the 0.6.0 upload. All 29 archives on crates.io are the ones packaged from the release commit, byte for byte. The seeded counter built from the registry alone is the 3,160 byte program the comparison measured, with the same SHA-256, and the CLI installed from the registry writes the same clients as the one built here. `scripts/check-published-archives.py` downloads the archives and compares them again. [Hopper 0.6 validation](docs/RELEASE_0_6_VALIDATION.md)

## 0.6.0 - 2026-12-14: checked wire contracts

[Moving to 0.6](docs/MIGRATION_0_6.md) lists what changes for a program and its clients.

- Compile the generated Go clients for the first time, and write them the way gofmt does. Under Go 1.27.5, offline, with the standard library alone, 56 generated clients build and pass `go vet`, and `gofmt -l` lists none of them. Before this it listed every one: imports were not sorted, struct fields not aligned, and short `if`, `for` and `case` bodies sat on one line. The four clients the tests write pass their 12 `go test` cases, which is the Go step of the hosted workflow run locally. A struct field in a generated Go client is now padded to its column, so text that matched `Name Type` exactly has to allow for the spaces. [Reserved names in Go](docs/CLIENT_GENERATION.md)
- Commit ids cited before December 14 have new ids. [The table](audit/commit-ids-2026-12-14.tsv) gives the current id of each of the 94 commits this repository cites, and the [evidence guide](docs/DEVNET_RELEASE_EVIDENCE.md) says why.
- Take pina's two hand-written Pinocchio fixtures out of the repository. They are pina's code and the comparison only rebuilds them as its cross-check. The script reads them from a local folder, and the [comparison README](bench/framework-comparison/README.md) says which pina commit to copy them from. `--no-reference` leaves the two rows out.
- **License:** every published crate is Apache-2.0 from this release. `hopper-lang`, `hopper-native`, `grillo-manifest`, `grillo-verifier` and `hopper-builtins` were MIT OR Apache-2.0 and now match the rest. Versions already published keep their terms.
- Publish `hopper-builtins` as 0.4.1. The 0.4.0 on crates.io is older than this tree: it declares the three memory syscalls by name, which does not link under sBPF v3. 0.4.1 calls them through their dispatch keys there and carries the Apache-2.0 license. [The license note](docs/MIGRATION_0_6.md#the-license)
- Put the Apache-2.0 text itself in `LICENSE`. The file held only the short notice that points at it. Every published crate now ships its license text and a `NOTICE`, where it shipped neither.
- Add `NOTICE` and a [trademark policy](TRADEMARKS.md). The copyright holder is Boobies Interactive LLC, doing business as Bluefoot Labs. Security reports go to quark@bluefoot.tech.
- Open the README with the pitch, the install line and the counter table, and move the row by row notes below the program. The table's note said December 8. Its Hopper rows are the December 13 build.
- Rewrite the middle of the architecture guide as one short section for each declaration, with the line from a compiled program, the measured figure and the limit. [What a handler declares](docs/ARCHITECTURE.md#what-a-handler-declares-and-what-the-client-does-with-it)
- Open the `hopper-derive`, `hopper-cli`, `hopper-schema` and `hopper-systems` READMEs with what the crate is, and move the feature notes under Recent additions.
- Run every check of a checked call before its first record is written, at every width. The line at six accounts is gone. A `u64` through a generated typed call fell from 1,578 to 1,515 CU, two calls over a held account from 3,008 to 2,889, a transfer in the write gate suite from 668 to 541, and a token escrow `make` from 6,877 to 6,810. [Every program and suite, and the three trials](audit/narrow-calls-2026-12-14/README.md)
- Add `cpi::invoke_signed_in_one_pass`, the order narrow calls had: each account's record is written as soon as its checks pass. The checks, their order and every refusal are the same as `invoke_signed`. The token interface's `TransferChecked` uses it, because that call measured 48 CU and 680 bytes worse with every check first.
- Compile the scan for one account in two writable roles into its caller. Left as a function of its own it cost cicada 584 bytes under the new body. Cicada is 32 bytes smaller than before.
- Across all 88 workspace programs, 13 shrank by 5,232 bytes between them and none grew. In the compiled suites of the programs that changed, 84 compute unit figures fell, 169 are the same and 1 rose: a path of the lifecycle fixture that makes no call, by 4 CU, where the compiler moved two address computations above a branch it shares with two paths that got 45 and 46 CU cheaper. [The trace](audit/narrow-calls-2026-12-14/README.md#the-figure-that-rose)
- Refresh the measured tables of four fixture READMEs from this tree: account groups, one of, held growth and route legs. A forwarded route leg is 1,552 CU against 1,676 for the Pinocchio router, and the router is 3,104 bytes against 4,608.
- Publish `grillo-manifest`, `grillo-verifier` and `hopper-topology` as 0.2.0. `ArgEncodingContract` gained the `Rest` variant, which breaks a caller that matches the enum in full, and the other two expose types that moved with it. `scripts/api-lock.py --against-published --strict` names these versions and passes. `hopper-builtins` did not change, stays 0.4.0 and is not published again.
- Add the three changes of December 13 to the migration guide: a dropped hold keeps its account in a `profile = "tiny"` program, `init` refuses a target that already signs, and `sol_invoke_signed_c` takes its seed pointer as `MaybeUninit`. [Runtime behavior](docs/MIGRATION_0_6.md#a-dropped-hold-keeps-its-account)
- Describe 0.6 as a release in the README, the crate READMEs and the guides. Publish `hopper-svm` after `hopper-schema`, which it now depends on.
- Found late: 16 refusal paths of the token escrow example cost 1 CU more since the call record change, for example 2,128 to 2,129. All 16 are one policy check that refuses before any call is made. Eighteen other escrow figures fell, by 6 to 61 CU. The round that changed the record did not run the escrow suite. With every call checking first, none of the escrow's 94 figures is above what it was before the record change. [The rows](audit/checked-calls-2026-12-13/README.md#what-this-does-not-show)
- Run every check of a call of six accounts or more before its first record is written. A builder writes its metas from the accounts it passes, so its address and role tests cannot fail, and the compiler drops them when no store sits between them. `hopper_nft_mint`, which the call record change below had grown by 1,584 bytes, is 17,304 bytes, down from 25,888. Its two Metaplex calls cost 2,066 and 1,502 CU, down from 2,182 and 1,821. Shorter calls compile as they did. [What was wrong and every build measured](audit/checked-calls-2026-12-13/README.md)
- Scan a call for one account in two writable roles by record, not by address. On chain a repeated account is one record, which is the comparison the context checks already used.
- Make each Metaplex call in a function for its own length. `CreateMetadataAccountV3` and `CreateMasterEditionV3` take rent as an optional account and built both lengths in one function.
- Across all 88 workspace programs, 14 shrank by 15,016 bytes between them, 74 are byte for byte what they were and none grew. In the compiled suites of the programs that changed, 34 compute unit figures fell and none rose. The four comparison programs are unchanged. [Programs and suites](audit/checked-calls-2026-12-13/README.md)
- Add a compiled suite for `hopper_nft_mint`. It reads the call a stand-in at the Metaplex address receives and takes six refusals, and a unit test holds a call of six accounts to the refusals and the refusal order of a call of five. [The suite](bench/framework-comparison/verifier/tests/nft_mint_sbf.rs)
- Add `scripts/test-vault-treasury-devnet.py`, which deploys the comparison vault and treasury to public devnet and runs every instruction of theirs that calls the System program. Its run on this tree finalized 7 transactions with 19 checks, and all six compute unit figures it compares are the test VM's: 1,356 and 1,235 for the vault's creation and deposit, 1,390 and 1,217 for the treasury's. [Transactions and receipt](audit/checked-calls-2026-12-13/README.md#on-devnet)
- Write five fields into the account record of a call, not nine. The loader reads the address, the lamports, the data length, the data and the owner. It takes signer and writable from the instruction's account metas and never reads the record's rent epoch or its three flags, which cost three instructions an account in every call. Every comparison row that makes a call fell by 6 CU. [The loader's source, the measurements and what the peers write](audit/call-records-2026-12-13/README.md)
- Leave the seed pointer alone in a call that signs for nothing. The loader reads it only when the seed count is not zero. `system::Transfer::invoke` and `cpi::invoke_unchecked` no longer load it. Treasury deposit fell from 1,224 to 1,217 CU and ties Quasar's release branch.
- Fold a small handler that takes `Option<u64>`, or `Option` of any scalar, into the entrypoint, as one that takes the scalar already was. A set optional interval fell from 75 to 67 CU against 66 for the same handler written with a tag byte and a number, and the fixture's test of that gap passes again. [Argument forms](bench/argument-forms/README.md)
- Together: 7 of 17 comparison rows got cheaper and none dearer. The counter, vault and treasury are 3,360, 6,352 and 18,392 bytes, down from 3,408, 6,456 and 18,496. Hopper leads or ties 16 of 17 compiler rows. [Every row and peer](audit/call-records-2026-12-13/scorecard.md)
- Across all 88 workspace programs, 58 shrank by 10,368 bytes between them and one grew: `hopper_nft_mint`, by 1,584 bytes. It makes two Metaplex calls of seven and nine accounts, and with a shorter record the compiler lays their loop out longer. The entry at the top of this list removes it. [What was measured](audit/call-records-2026-12-13/README.md#one-program-grew)
- **Changed for direct callers:** `hopper_native::syscalls::sol_invoke_signed_c` takes its seed pointer as `MaybeUninit<*const u8>`. Wrap the pointer in `MaybeUninit::new`. The runtime's `CpiAccount` no longer has flag or rent fields. The native layer's `CpiAccount` is unchanged.
- Record the lowerings that were measured and dropped on the way: five forms of folding a handler into the entrypoint, a call that passes the loader's two registers through, the error type as the code the loader is handed, and cold marks on three error constructors. [Trials](audit/call-records-2026-12-13/README.md#what-was-tried-and-dropped)
- Keep a hold the entrypoint takes until the instruction ends. In a `profile = "tiny"` program a `State` or `StateMut` field no longer restores its account's borrow byte when it is dropped on chain, because nothing reads the byte after the program returns. Guardian pause fell from 65 to 64 CU and ties Quasar's development branch. Approving a proposal fell from 184 to 173. [Measurements, the fixture and the peers' sources](audit/scoped-holds-2026-12-13/README.md)
- Compare a derived address where the syscall wrote it, and refuse an `init` target that already signs. Each creating context carried a second copy of its seeds and a derivation for that one case. Creating a proposal fell from 1,562 to 1,544 CU. [What a signing target is and why it is refused](audit/scoped-holds-2026-12-13/README.md#what-a-program-sees)
- Together: 12 of 17 comparison rows got cheaper and none dearer. The counter, vault and treasury are 3,408, 6,456 and 18,496 bytes, down from 3,920, 6,976 and 20,832. The treasury is 1,512 bytes below the smallest peer build of it. Hopper leads or ties 15 of 17 compiler rows. [Every row and peer](audit/scoped-holds-2026-12-13/scorecard.md)
- Across all 88 workspace programs, 11 shrank by 5,696 bytes between them and one grew: `hopper_typed_calls_client`, by 40 bytes and 1 CU on its held path (3,014 to 3,015). It scopes nothing. The operations that park a hold now take the borrow byte's address from the wrapper, and the compiler lays two of that handler's exits out differently. [The five forms that were built](audit/scoped-holds-2026-12-13/README.md#what-was-tried-and-dropped)
- **Changed on chain, `profile = "tiny"`:** a handler that dropped a held field to free its account now has to call `release()`. A dropped hold keeps the account for the rest of the instruction, and a later borrow of it is refused with `AccountBorrowFailed`. Off chain a dropped hold still frees the account. A field declared `close` is given back for the close as before. So is a field with `realloc`, and every hold of a handler that calls `release`, `resize` or `resize_paid_by` or never names its context: giving those back was already free, and keeping them cost `hopper_held_growth_fixture` 1 to 2 CU on four paths. [The compiled test](bench/scoped-holds/program/tests/holds.rs)
- **Changed on chain:** an `init` at a derived address with a supplied bump refuses a target that already signs, with `InvalidSeeds`. Before, the address was derived and the creation went ahead when it matched. A program that signs for its own address in a call to itself and then creates it has to leave the signature out. `init_if_needed` is unchanged. [The permission test](bench/framework-comparison/verifier/tests/vault_init_permissions.rs)
- Record the lowerings that were measured and dropped: the scope as a field of the wrapper, three ways of keeping refusal codes off the accepted path, a one-reference call for every handler with its own frame, wider inlining, and a one-register refusal. [Trials and patches](audit/scoped-holds-2026-12-13/README.md#what-was-tried-and-dropped)
- Refresh the committed counter and hello results and the guide tables from the December 13 run. The default counter is 3,408 bytes, 1,454 CU to create and 328 to update. With seeds stored the update is 167.

- Reuse program ID loads when a held account needs a stored-bump hash. Select local error conversion only for layouts that take the hash path. Default counter updates fell from 333 to 329 CU and creation from 1,456 to 1,455 CU with the same 3,920-byte program and 25-byte account. [Owner checks and counter trials](audit/framework-bump-2026-12-12/README.md#owner-loads)

- Pass fixed-width account creation calls through a typed view of the checked loader input. Counter creation fell from 1,459 to 1,456 CU and updates from 334 to 333 CU. Vault creation fell from 1,365 to 1,363 CU. The counter and vault binaries shrank by 24 and 16 bytes. [Measurements and safety checks](audit/framework-bump-2026-12-12/README.md)

- Generate a direct writable check for plain initialization targets that require no signer. Counter and vault creation, treasury creation, adding a member and creating a proposal each saved 2 CU. Seven of 87 programs shrank by 144 bytes combined. The other 80 matched their previous hashes. [Measurements, refusal tests and rejected runtime change](audit/framework-creation-2026-12-12/README.md)

- Combine the signer and writable checks for fields requiring both. Counter and vault creation each use 2 fewer CU. Across both changes, 16 of 17 operations got cheaper and the four programs shrank by 552 bytes. [Combined measurements and proofs](audit/framework-baseline-2026-12-12/paired-guard/README.md)

- Reduce the checked hello program by 40 bytes. The first optimization lowered the default counter update, guardian pause and treasury deposit by 1 CU each. The generated code keeps the original borrow check for state used as an initialization seed. Wider dispatch still shares error conversion after a separate example caught a 3 CU regression. [December 12 measurements and rejected variants](audit/framework-baseline-2026-12-12/README.md)

- Include Pinocchio's r2 entrypoint in the [per-peer comparison](audit/framework-baseline-2026-12-12/scorecard.md). It matches raw hello and raises the bar for counter and vault initialization. The matched checked hello takes 112 CU on Hopper and 120 CU on Pinocchio r2.

- Wait for a confirmed log subscription before exercising Marinade's original program and the upgrade. Prepare a [Drift observer kit](bench/anchor-idl/observer/README.md) for independent developer sessions. The trial is open.

- Measure a shared signer/writable flag check on all 28 release fixtures. Ten Hopper operations used less compute, including treasury deposit at 1,225 CU and vault close at 121 CU. These figures are from an isolated candidate. [Measurements and generated programs](audit/framework-cycle-2026-12-12/README.md#adjacent-signer-and-writable-flags)

- Benchmark the same hello instruction contract on Hopper and Pinocchio. Hopper used 112 CU, Pinocchio's checked implementations used 127 and 128, and the original upstream log-only fixture kept its 111 CU result. [Sources, sizes and refusal replay](audit/framework-cycle-2026-12-12/README.md#hello-with-the-same-signer-and-selector-checks)

- Verify the two-account materializing reader on 810 distinct bounded inputs. The three-account full reader, skip-only reader and checked parser passed all 72 Kani cases across 24 physical layouts. The proofs cover account pointers, the instruction range and the trailing program ID. [Two-account verdicts](audit/framework-cycle-2026-12-12/fused-two-account-proof.json) · [Three-account verdicts](audit/framework-cycle-2026-12-12/three-account-proof.json)

- Reject the first packed writable/borrow guard. It saved CU on 12 operations and shrank three programs, but proposal creation rose from 1,566 to 1,568 CU. [Measurements and instruction traces](audit/framework-cycle-2026-12-12/README.md#packed-writable-and-borrow-check)

- Check both three-account reader capacities against the checked parser on all 8,910 distinct bounded frames. The native suite passed all 17,820 comparisons. [Test receipt](audit/framework-cycle-2026-12-12/README.md#three-account-reader-tests)

- Test inlining typed entrypoint errors. Hello shrank 40 bytes at the same CU, but the three other binaries grew and guardian pause cost 2 CU more. Retain the shared conversion. [Release comparison](audit/framework-cycle-2026-12-12/README.md#inlining-entrypoint-errors)

- Test branch redirection on all 42 framework and workload combinations. Every CU reading tied across both deployment modes. [Per-peer measurements](audit/framework-cycle-2026-12-12/branch-threading/measurements.json)
- Test a second branch optimization using the known result of an unsigned comparison. Two Anchor v2 deposits saved 2 CU each. Hopper's CU tied on all instructions. [Full comparison](audit/framework-cycle-2026-12-12/known-branch/measurements.json)
- Verify the checked parser's exact acceptance and refusal behavior for both account markers. Kani passed 100 partitions covering the original 47,775,744 bounded input combinations and the offending slot and marker on every refusal. [Proof results](audit/framework-cycle-2026-12-12/marker-proof.json)

- Replay Marinade's pause and resume through an immutable caller across a private loader upgrade. The original SDK's Anchor listeners received both event types before and after replacement. The three refusals preserved the original errors and historical account bytes. [Transactions, events and CU](audit/framework-cycle-2026-12-12/marinade/README.md)

- Add `hopper pack --compact-headers` for sBPF v3. All 42 comparison deployments shrank by 56 bytes with the same instruction CU and account rent. Finalized devnet quotes lowered the exact-size ProgramData minimum by 144,200 lamports per fixture. [Measurements and loader replay](audit/framework-cycle-2026-12-12/README.md#smaller-deployment-headers)

- Revert the fixed-width two-account entrypoint trial. Guardian pause stayed at 66 CU, treasury deposit rose by 3 CU and vault grew 16 bytes. The independent rebuild reproduced all 28 results. [Comparison and guardian duplicate checks](audit/framework-cycle-2026-12-12/README.md#fixed-width-entrypoint-trial)

- Add `hopper pack --fold-returns` for sBPF v3 deployment copies. An independent check covered 2,549 branch replacements across 87 programs. The option lowered CU on 16 of 17 Hopper instructions at the same deployment size. [Per-peer deployment scorecard](audit/framework-cycle-2026-12-12/deployment-scorecard.md)
- Verify a folded Drift faucet across a private loader upgrade with the published SDK, an immutable caller and two live subscriptions. Mint and transfer each saved 3 CU at the same deployment size. [Paired receipts](audit/framework-cycle-2026-12-12/deployment-faucet.json)
- Revert a two-account entrypoint change. Counter increment saved 1 CU and its executable shrank 8 bytes, but counter initialization and all four vault instructions cost more. [Full comparison and duplicate-account checks](audit/framework-cycle-2026-12-12/README.md)
- Verify all 81 bounded one-account frames and all 90 two-account fast-walk frames with Kani. The encoders match the original byte for byte. [One-account results](audit/framework-cycle-2026-12-11/one-account-proof.json) · [Two-account results](audit/framework-cycle-2026-12-12/fast-walk-proof.json)
- Revert a selector-only entrypoint that saved 1 CU on counter increment but grew three executables and added 5 CU on accepted padded instructions. Typhoon's release hello measured 138 CU and 3,064 bytes. [Full comparison](audit/framework-cycle-2026-12-11/README.md) · [Peer scorecard](audit/framework-cycle-2026-12-11/scorecard.md)

- Verify a fee change on historical Whirlpool state through an immutable CPI caller and live Anchor account subscription across a local loader upgrade. Both programs return the same two tested errors and preserve the pool on refusal. [Whirlpool upgrade](audit/whirlpool-fee-upgrade-2026-12-11/README.md)
- Measure 18 first deployments of the Drift faucet across Hopper, Anchor and Pinocchio. Nine timed the prebuilt upload and nine timed the interval from a program rebuild through verified deployment. Each program also completed a separate upgrade at the historical address. [Machine rehearsal](audit/faucet-rehearsal-2026-12-11/README.md)
- Refresh the four-workload scorecard and Pinocchio main. Revert two PDA lowerings that increased default counter cost. A single buffer added 5 CU and 72 bytes. An aligned suffix added 2 CU and 16 bytes. Kissat verified the unchanged integer rent proof across its full input bounds. [Benchmark and proof record](audit/framework-cycle-2026-12-11/README.md)

- Eight more native loader proofs pass. Their two-account inputs match the previous encoder byte for byte for all 2,286 combinations. [Proof results](audit/framework-baseline-2026-12-11/verification.json)
- Replay Pinocchio and Anchor 1.x default branches under the pinned release profile. All seven hello and counter variants, the packed vault and all ten packed treasury instructions have devnet receipts. [Comparison audit](audit/framework-baseline-2026-12-11/README.md)
- Add `hopper pack <built.so> <deployment.so>` for sBPF v3. Two public devnet deployments each required 741,600 fewer rent-exempt lamports at the same CU. [Program sizes, account rent and receipts](audit/sbpf-pack-2026-12-11/README.md)
- Add `--peer-checkout` to the comparison driver. It runs all 28 pinned release fixtures and fails on a missing instruction or higher CU, ELF size, account bytes or rent.
- Rebuild all four Quasar fixtures against its development branch. Its 330-CU counter update and 64-CU guardian pause change the comparison. [Source adaptations and receipts](audit/framework-baseline-2026-12-11/quasar-default-branch/README.md)
- Inline the account-count refusal in generated entrypoints. Fourteen of 87 programs shrank by 40 bytes each. The other 73 kept their executable hashes. [Dispatch trials](audit/framework-baseline-2026-12-11/README.md#dispatch-experiments)
- The framework comparison now pins platform-tools v1.57 and locks Cargo
  resolution. Its counter verifier reports both the account's observed
  length and its rent-exempt minimum. [Four-workload scorecard](audit/framework-baseline-2026-12-11/README.md)
- Drift's published client and an immutable Pinocchio program now exercise
  the same mint instruction through a loader upgrade, with account and log
  subscribers attached on both sides. [Transactions and subscriptions](audit/drift-cpi-upgrade-2026-12-11/README.md)

- `declare_program!` generates named writers for supported fixed-layout Anchor
  accounts and events, including imports that declare no instructions. The
  Drift faucet now writes its four config fields by name and builds to the
  same executable. A live Anchor subscriber received a Hopper-emitted Orca
  trade byte for byte on devnet. [Schemas, snapshots and transaction](audit/whirlpool-wire-2026-12-11/README.md)
- Reduce the one-account macro hello to 112 CU and 816 bytes while keeping empty data and unknown selectors on the original refusal path.
- Port all thirteen weighbridge instructions and add `hopper port` to scaffold an Anchor replacement from its IDL and check handler names against its source.
- The original Anchor clients now cover all thirteen weighbridge
  instructions. A second Rust and TypeScript pair builds the ledger and
  dial calls, sixteen rows that match byte for byte, and both compiled
  programs write the same accounts and return the same bytes for each.
- `hopper port` checks an address the IDL fixes. The account's field
  gets `#[account(address = ..)]`, so a stub refuses any other account
  there before its author writes a line.
- An Anchor port needs no argument parser written by hand.
  `declare_program!(bridge, "idl.json", decode { * })` decodes every
  instruction in the IDL. An argument of varying length becomes a borrowed
  view in `bridge::views`: a struct that holds a string, an enum whose
  variants carry values, a vector of either. Under it the runtime gains
  `BorshView`, `BorshSeq`, `BorshArray` and `BorshReader::view`, `seq`,
  `run`, `f32` and `f64`: one
  checked pass, no copy, no allocation. On the weighbridge port the views
  beat the parsers they replaced on every row, for 2,488 more bytes:
  `record` of a 532-byte ledger went from 2,621 to 2,012 CU, where Anchor
  takes 9,063. Floats are read with Borsh's refusal of a NaN, and a test
  holds the decoders to the Borsh crate over 107,776 changed inputs.
  `hopper port` now writes each stub with its typed arguments, return
  type, IDL docs and account notes.
  [Measurements](bench/anchor-idl/README.md#generated-views-against-parsers-written-by-hand)
- A key that signs no transaction can authorize one exact instruction.
  `crypto::intent` fixes the signed message (deployment, programs,
  authority, suite, key epoch, nonce, slot window, each account role in
  order, data), keeps the replay counter in an authority account and
  leaves the signature scheme to a verifier the program supplies, so a
  policy can ask for Ed25519, a post-quantum scheme, or both.
  `PreparedCpi::invoke_authorized_account` runs a prepared call only under
  a proof for exactly that call. Under an Ed25519 key the proof is
  borrowed from the transaction's own Ed25519 instruction with
  `with_ed25519_precompile_payload`, no proof account and no copy: a
  signed transfer from a program address costs 2,616 CU and a replay is
  refused in 1,029. With ML-DSA-44 verified in the program the same
  transfer costs 1,345,601 CU. The TypeScript SDK carries the codec as
  `hopperIntents`. [Guide](docs/CRYPTO_CAPABILITIES.md#signed-intents)

- A CPI can be wider than one stack frame. `cpi::forward_in` and
  `forward_with_flags_in` relay into scratch the caller owns: one call of
  96 accounts costs 7,960 CU. `invoke_signed_deduped_in` and
  `PreparedCpi::invoke_signed_in` do the same for the checked calls.
  `forward_indexed_in` picks each role from one account table by index,
  and `PreparedIndexedCpi` binds a role list once for calls that repeat:
  six calls of 96 roles cost 26,507 CU against 54,463 rebuilt each time.
  An indexed route costs more than a contiguous one on a single call.
  [Measurements](bench/route-legs/README.md#what-the-wide-and-indexed-routers-cost)

- A gate installed by hand governs a bind that follows it in a
  `profile = "tiny"` program. The dispatcher's bind skips the gate lookup
  because it runs before any handler, and a context bound from inside a
  handler was skipping it too: under a gate that lets no balance move, an
  `init` field still ran its funded System creation, and a `StateMut` field
  still opened its hold. `bind`, `bind_with_args` and `bind_at` now look
  for a gate, and so does the dispatcher after a `parse_tail` function has
  run. No benchmark program changes by a byte. A program that binds by hand
  outside the tiny profile gains one instruction a bind.
  [Fixture](bench/runtime-gate/README.md)

- The `quasar-port` starter requires the stored threshold of distinct signing
  members to rename a multisig or add a signer. It rejects duplicate member
  keys at initialization. Existing projects generated from the starter need
  to apply the change in their own program.

- Programs can inherit their instruction selectors from an Anchor IDL at compile
  time. The optional `require_all_instructions` flag names missing handlers.
  The original Anchor scale client ran across a loader upgrade to Hopper at the
  same address and read the original account in place. [Migration fixture](bench/anchor-idl/README.md#replaying-an-existing-anchor-client)

- Instructions can translate argument-decoding and typed account-binding
  failures independently with `decode_error` and `bind_error`. The scale
  client receives its original custom error 2013 on repeat initialization
  across a loader upgrade. [Migration guide](docs/PROGRAM_MIGRATION.md)

- `#[instruction(parse_tail = read_payload)]` decodes a custom wire tail once,
  before account binding. A handler can borrow its parsed fields from the
  instruction. Its builder takes the original encoded bytes.

- `declare_program!(bridge, "idl.json", decode { inspect })` generates a
  checked incoming argument type from an Anchor IDL. Use
  `bridge::inputs::Inspect::parse` with `parse_tail` to borrow strings,
  vectors and fixed-size structs in the original instruction.

- Full-account programs can opt into `split_account_scan = true` to inline the
  program bridge when the loader supplies an account pointer table. The
  scanning fallback keeps its own stack frame. [Measured migration fixture](bench/anchor-idl/README.md#replaying-an-existing-anchor-client)

- `#[program(unknown_discriminator_error = 101)]` preserves a full-account
  program's numeric refusal for an unrecognized selector. Handler argument
  and account errors keep their own mappings.

- Tiny programs with multiple held-account creations share the funded System CPI encoder. The runtime also shares rent and balance authorization code. The default treasury shrank from 22,856 to 21,608 bytes and the SOL vault from 7,696 to 7,408. All ten treasury instructions finalized on devnet. [Measurements and transactions](audit/treasury-size-2026-12-09/README.md)

- Required Go PDA resolution can now return the canonical bumps for the same pass. A caller can put a bump in an instruction argument and use the explicit builder with the resolved accounts. [Go generation](docs/CLIENT_GENERATION.md#go-generation)
- The native PDA verifier hashes a final one-byte seed together with the program ID. The on-chain finder and canonical validator reuse this hash input across candidates. On devnet the default counter update used 336 CU, and the canonical counter at bump 250 used 3,061 CU to create and 171 CU to update. [Measurements and executable sizes](audit/pda-search-2026-12-09/README.md)

- Generated Go instruction builders accept typed account groups and bounded trailing account metas. A choice account can select its signer requirement by variant, both in a group and in an instruction's named accounts. Generated return decoders check the exact byte length and resolve scalar aliases. [Go client guide](docs/CLIENT_GENERATION.md#go-generation)

- `StateMut` holds an account from the checks its context already made, and a leaf context drops its frame before the handler runs. A validated `StateMut` field tested writable, unborrowed, owner, length and the 16-byte header, and then `StateMut::hold_in` ran the write gate and tested borrow, owner, length and header a second time (`AccountView::borrow_mut_unborrowed`, `Account::load_mut_prevalidated_at`, `StateMut::hold_validated_in`). A `StateMut` field created with `init` at bind wrote the header and stored seeds and then checked owner, length and header again (`Account::created_data_mut_at`, `StateMut::hold_created_in`). Seeded `StateMut` holds copied up to six `Seed` slices into the struct even when the handler never signed with the account; they now keep a pointer to the seed array in the context's `Bumps` and read it only at `as_signer` or `invoke_signed`. `Drop` for `RefMut` is `#[inline(always)]`, so releasing a hold is one byte store. `Context::new_from_entrypoint` records an active outer ambient write gate in one bit of `flags`, so bind-time creation in a context with no `strict_writes` policy and pure seed and space expressions skips the per-CPI gate check unless that bit is set, and `CreateAccountAllowPrefund` moves its prefunded delegation check to a cold helper. A leaf context with scalar arguments and no post-handler close or sweep dispatches through a zero-sized helper with a bind-only constant, freeing its `Bumps` and `Context` before the handler when nothing holds them. On the ten-instruction multisig treasury, sBPF v3, the default binary goes from 25,384 to 22,856 bytes, the smallest in the published table (Pina 23,400, Pinocchio 24,096), and every instruction costs less: `init_treasury` 1,454 to 1,437 compute units, `set_guardian` 92 to 86, `set_paused` 83 to 75 (admin 80 to 72), `deposit` 1,241 to 1,237, `add_member` 1,518 to 1,495, `update_member` 134 to 132, `remove_member` 228 to 209, `create_proposal` 1,592 to 1,588, `approve_proposal` 192 to 188, `execute_proposal` 251 to 228. The SOL vault goes from 8,968 to 7,696 bytes (canonical 9,488 to 8,088, `initialize` 1,749 to 1,721), `withdraw` from 105 to 96 and `close` from 161 to 136. The framework PDA counter goes from 4,760 to 3,976 bytes on sBPF v3, `create` from 1,477 to 1,469 and `update` from 350 to 340 (two compute units over raw), and with stored seeds `update` goes from 181 to 171 while canonical `create` goes from 3,158 to 3,131 and 5,144 to 4,208 bytes. [Measurements](BENCHMARKS.md#sol-vault-and-multisig-treasury-december-4-2026)

- Generated Go packages can resolve the required derived addresses and return the canonical bump for an individual account. Go and C share the same manifest seed interpretation. The Go builder also clears privileges for omitted optional slots. [Go client generation](docs/CLIENT_GENERATION.md#go-generation)

- The C header finds the addresses a program derives. It carried no derivation: it printed each account's seeds in a comment, `(derive host-side)`, and a C caller had to bring a Solana library or write SHA-256 and the curve test to call a program with one derived account. A header with an address to find now carries the search, C11 over `<string.h>`: SHA-256, a binary Jacobi symbol point test on eight 32-bit limbs (`hopper_field_is_square`), and the walk down from bump 255, cutting median host search time across 8,192 vault addresses in `scripts/bench-client-pda.c` from 65.991 to 10.931 microseconds on GCC 15.2 `-O2` with identical SDK addresses and bumps. `hopper_<instruction>_find_<account>(accounts, args, program_id, out, bump)` finds one address, and `hopper_<instruction>_find_accounts(accounts, args, program_id)` writes every one into the accounts struct, each after the ones that seed it. The account stays a member, so a caller can write another address over the one found. An account that may be left out is a pointer the caller owns: it has a find function and the caller points at the result. Address recipes are followed by the rule the other builders ask, so a wallet's token account is found under the token account program. A find function returns the new `HOPPER_CLIENT_NO_ADDRESS` when no bump gives an address. A header with nothing to find is unchanged, byte for byte. `scripts/check-c-derivation.c` holds a generated header to the Solana SDK's table of 152 addresses and 500 curve tests, and its SHA-256 to every message length from 0 to 200. A longer table of 481 addresses and 24,032 curve tests, with the ends of the field and every total seed length, also matched. The headers of 77 manifests compile under `-Wall -Wextra -Wshadow -Wconversion -Werror -pedantic` as C11 and read as C++17, and 57 of them find an address. Run, the cider press wrote the twelve accounts the Rust client wrote, the coast its five, the tombola the Python client's for all eight ways its optional accounts are passed, and a shelf with an integer seed of every width and sign matched seeds written out by hand. [Finding an address in C](docs/CLIENT_GENERATION.md#finding-an-address-in-c)

- The Codama IDL gives a recipe's address as a default only where the other clients derive it. Two recipes that seed each other, a ticket found from its stub and a stub found from its ticket, were written as two defaults, and Codama's renderer then refused the whole program: `Circular dependency detected when resolving the accounts and arguments' default values`. The Rust, Kotlin and Python builders already asked for both accounts, and the Kit resolver says which address to supply. The IDL now asks the one rule the builders ask. Such an account has no default and its address is still in `pdas`, so the rendered client has `findTicketPda({ stub })` and `findStubPda({ ticket })`. An account the manifest has two recipes for gets neither. Checked on a ferry with that pair and a rope seeded by itself: the Codama library reads the IDL, the renderer writes the client, `tsc` passes under `strict`, and the three addresses the rendered client finds match seeds written out by hand. No other manifest's IDL changed. [Codama IDL](docs/CLIENT_GENERATION.md#codama-idl)

- `program_manifest()` has the address recipes, and `hopper manager invoke` follows them. The recipes were in the exported document and nowhere a linked program could read them. So a Rust caller that builds with `hopper_sdk`'s `InstructionBuilder` from `program_manifest()` was asked for a wallet's token account, and so was anyone at the command line. The function now reads the program's own recipes the first time it is called. On a router fixture the builder asks for the wallet, the mint and the router, and finds the token account, the checkpoint and the entry under the router. From the static it asks for five of the six. `hopper manager invoke` finds the same accounts from the manifest it reads and prints them `(derived)`. Pass one anyway and it is sent, with a note when the recipe finds another address. An account that waits on a recipe's program is not asked for: the error names the program. One reader takes a recipe's text, `hopper_schema::placement::AddressRecipe::read`, and the function and the command line both use it. It refuses a key it does not know, a key written twice, an address that is not 32 bytes of base58 and anything after the closing brace. The static `PROGRAM_MANIFEST` still has none, because it is compiled before an address has a value. The release binding is of the static and the recipes are read off chain only, so all 85 programs build to the same bytes. [An address under another program](docs/CLIENT_GENERATION.md#an-address-under-another-program)

- The Rust, Kotlin and Python clients find an associated token account. An address under another program has no seeds in its account's row. It is in the manifest's address recipes, and only the TypeScript clients and the Codama IDL read those. So a web3.js caller passed the wallet and the mint, and a Rust, Kotlin or Python caller of the same instruction had to find the token account first. The recipes are part of the typed manifest now, `ProgramManifest::address_recipes`, filled in from the document's `addressRecipes` when the command line reads one. One rule says when a builder follows a recipe, and the Rust builder, the Kotlin builder, the Python rows, `ProgramManifest::account_placement` and `derive_account`, and `hopper_sdk`'s `InstructionBuilder` all ask it. The Rust builder writes the plan in a comment and then `Pubkey::find_program_address` under the token account program, under a program the caller passes, or under the program itself where an address is among the seeds. Kotlin writes `PublicKey("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL")` for the program. A Python row has the seeds and `"under"`, `account_metas` derives the account when it is left out, and `find_account` needs no program id for an address that is not under the calling program. A recipe is for an account its row does not place, and a builder follows one only where it can read all of it: one recipe for the account, at most 15 seeds and 32 bytes to a byte seed, every account it names a required account of the instruction, an integer argument of the width and sign the recipe gives. An optional account, a choice the caller is asked about and a recipe that leads back to its own account stay with the caller. The C and Go clients still ask, and print the recipe's plan beside the builder as they print a row's. On the token fixture the Rust, Kotlin and Python clients no longer ask for the token account of four instructions. A cider press was built for the rest: two token accounts, an address under a program passed as an account, one under a program at a fixed address, an address, bytes that are no text and integers of both byte orders among the seeds. The Rust client under clippy, the Kotlin client under `kotlinc -Werror`, the Python module and the web3.js client wrote the same twelve accounts over its two instructions, held to `Pubkey::find_program_address`. `CodamaIdl` reads the recipes from the manifest and has no `recipes` field of its own. [An address under another program](docs/CLIENT_GENERATION.md#an-address-under-another-program)
- The Codama IDL finds an associated token account. An address derived under another program has no seeds in its account's row, so the IDL written from the rows asked the caller for it, where Hopper's TypeScript clients find it from the manifest document's `addressRecipes`. `--emit codama` and `schema export --codama` read those recipes now. The account gets a `pdaNode` with the other program's address as its `programId` and a `pdaValueNode` default. A seed that is an address, the token program for one, is a constant of the node, and a program passed as an account is named in the default. A recipe is for an account its row does not place: where the row has seeds or an address, the row is followed. One seeded by an optional account, or under an optional program, has no default, by the rule for every other address. Rendered by `@codama/renderers-js` 2.9.1 and run beside Hopper's Kit client over the same 69 manifests, the Codama client derives 47 addresses the same where it derived 41, six more: five associated token accounts and one under the System program. A test in the command line finds a real associated token address from the IDL's JSON alone. In Rust the recipes are `hopper_schema::placement::AddressRecipe`, with `RecipeProgram` and `RecipeSeed`. [Codama IDL](docs/CLIENT_GENERATION.md#codama-idl)
- `hopper compile --emit codama` writes a Codama IDL. What it wrote before was part of the Hopper IDL under other key names, with no node kinds, and the Codama library did not read it. It is now a `rootNode` at spec 1.9.2. A layout is an `accountNode` whose struct starts with the 16-byte header, and the header's discriminator, version and layout id are its discriminators. An instruction is an `instructionNode` whose tag is its first argument. A fixed address is a `publicKeyValueNode` default, seeds are a `pdaNode` and a `pdaValueNode` default with an integer argument in its width and byte order, a group is an `instructionRemainingAccountsNode`, and events and errors are nodes of their own. Codama 1.11.0 reads it with nothing to report but that the program has no origin, `@codama/renderers-js` 2.9.1 renders a Kit client from it, and `tsc --strict` compiles that client. Run beside Hopper's own Kit client over 69 manifests, the rendered client wrote the same program, data, addresses and roles in all 522 instruction cases, derived the same 41 addresses, and decoded 97 accounts and 15 events to the same values. Three things the comparison found are rules now. A Codama client fills a default in whenever an account is not passed, so an optional account has no default and neither has an account seeded by one, or it could never be left out. An account with the name of an instruction is `<name>Account`, because the JavaScript renderer exports one discriminator name for both. A group has one writable flag, set when any of its accounts is writable, and its docs say what is true of each account. The command needs the program's address now, `--address <pubkey>` beside a manifest, and `hopper schema export --codama <manifest>` needs `--program-id <pubkey>`. A version that is not three numbers is refused. Not in the IDL: returned values, write ranges, compute estimates, policies and `OneOf` variants, which Codama has no node for. Still behind: the JavaScript renderer cannot take a layout called `Address`, `Instruction`, `Promise` or `Bytes`, or `VaultEvent` beside an event `Vault`, until Codama's `updateAccountsVisitor` renames it. `hopper_schema::codama_idl::CodamaIdl` is the writer. `CodamaJson`, `CodamaJsonFromManifest` and `CodamaProjection` still write the old document, and their docs now say the Codama library does not read it. [Codama IDL](docs/CLIENT_GENERATION.md#codama-idl)
- The web3.js and Kit clients compile when a layout is named as something the client has, and every generated client is on the roll now. The four web3.js modules are exported from one `index.ts`, where a name two modules export is an error. A layout called `HopperHeader` or `Discriminators` met `types.ts`, one called `DrawArgs` or `DrawAccounts` beside an instruction `draw` met `instructions.ts`, and one called `VaultEvent` beside an event `Vault` met `events.ts`. A layout called `PublicKey` met the import, and one called `Header` wanted `HEADER_SIZE`. In the Kit file a layout called `Address`, `Instruction`, `AccountMeta` or `Rpc` met an import, and one called `Grant` or `KitAccount` the file's own names. One client compiled and was wrong. TypeScript joins two interfaces of one name into one, so a Kit layout called `MakeArgs` beside an instruction `make` gave a builder that asked for the account's seven fields where the instruction takes two. Both writers now ask the roll for every name they declare. One roll hears the four web3.js modules and one the Kit file. The layout keeps its name unless the client has it, and the later one takes the underscore: `HopperHeader_`, `HEADER_SIZE_`, `PublicKey_`, `DrawArgs_` for the instruction's arguments, `VaultEvent_` for the event. The TypeScript the command line writes beside a client, `addresses.ts` and the Kit file's `resolve..Accounts` wrappers, spells a builder and its types as the client does, through the new `clientgen::TsNames`. A program with nothing in the way gets the files it got: 28 saved manifests regenerate byte for byte. Some names that compiled change. Both clients keep the 21 globals the files write, so a layout called `Error`, `Map` or `String` is `Error_`, `Map_` or `String_`. In web3.js one called `AccountMeta`, `Buffer`, `Omit`, `Promise` or `Record` compiled as long as `accounts.ts` did not write the word, and takes the underscore too. 34 manifests were checked under `tsc --strict` in both clients: 21 failed in one or the other before and all 34 pass. `tests/crowded_names.rs` pins the fundraiser's TypeScript. [Two names of one spelling](docs/CLIENT_GENERATION.md#two-names-of-one-spelling)
- The Kotlin client compiles when a layout is named as something the client has. Its four files are one package, and a package declares a name once. A layout called `HopperHeader`, `LayoutIdentity` or `Discriminators` was declared twice. One called `Header` wanted the header's `HEADER_SIZE` and `decodeHeader`, and one called `String` became the type of every `String` the files write. A layout called `DrawArgs` or `DrawAccounts` beside an instruction `draw` was declared twice, and so was one called `VaultEvent` beside an event `Vault`. The Kotlin writer now asks the roll for every name it declares, as the Rust, C, Go and Python writers do, and one roll hears all four files. The layout keeps its name unless the client has it, and the later one takes the underscore: `HopperHeader_`, `HEADER_SIZE_`, `String_`, `DrawArgs_` for the instruction's arguments. A file the library writes on its own (`KtAccounts`, `KtInstructions`, `KtEvents`) has the names of the package. A program with nothing in the way gets the files it got: 28 saved manifests regenerate byte for byte. Three names that compiled change. A layout called `AccountMeta` or `Instruction` is `AccountMeta_` or `Instruction_`, and one called `Compact` has `assertCompactLayout_` where it had an overload of the client's `assertCompactLayout`. Fifteen manifests were compiled against sol4k with warnings as errors: nine failed before and all fifteen pass. `tests/crowded_names.rs` pins the fundraiser's Kotlin. [Two names of one spelling](docs/CLIENT_GENERATION.md#two-names-of-one-spelling)
- A Python class no longer replaces another of its name. The module has a class for each account and a class for each event, both under the program's name, and Python takes the second binding of a name without a word. A fundraiser whose receipt is a `Pledge`, in a module of its own, beside the account `Pledge` got `class Pledge` twice. `Pledge` was the receipt, the account's decoder was gone, and `Pledge.decode` of an account raised `event tag mismatch`. A layout called `HopperHeader` replaced the module's own class, one called `ClassVar` the name every dataclass is written with, and one called `True` did not parse. One called `ValueError` turned every refusal into a `TypeError`. The Python writer now asks the roll for each class, each `build_` function and each `decode_.._return`, as the Rust, C and Go writers do. The account keeps `Pledge`, the receipt is `Pledge_`, and `EVENT_DECODERS` points at it. `HopperHeader`, `ClassVar`, `True`, `False`, `None`, `ValueError` and `KeyError` are the module's own, so a layout of one of those names takes the underscore. Text does not change: the key in `DISCRIMINATORS` is `"Pledge"`. A section the library writes on its own (`PyAccounts`, `PyEvents`) has the names of the whole module. A program with nothing in the way gets the module it got: 28 saved manifests regenerate byte for byte. One caller is renamed. Where an event replaced an account of its name, the name was the event's class. It is the account's now, and the event's has the underscore. `tests/crowded_names.rs` gains the receipt and pins the module. The generated module was run before and after, and six more with a class named as something the module has were imported. [Two names of one spelling](docs/CLIENT_GENERATION.md#two-names-of-one-spelling)
- Two names of one spelling no longer meet at the top of a generated Rust, C or Go client. A fundraiser has an account `Pledge` and an instruction `pledge`, and the pledge holds its `total`. The program is fine with that. The Rust client defined `PLEDGE_DISC` twice, as the account's discriminator and as the instruction's tag, and `PLEDGE_TOTAL_SIZE` twice, as the account's size and as the field's, and did not compile. The Go file declared `PledgeDisc` twice. The C header defined `HOPPER_PLEDGE_DISC` twice, which gcc only warns of, and went on with the instruction's 0 where the account's 61 was meant. A layout called `Instruction`, `Pubkey`, `Option`, `Result` or `Vec` met the Rust client's imports and the prelude, and one called `StakeArgs` met the arguments of an instruction `stake`. Each of the three writers now asks a roll for every name it puts at the top of the file and says whose it is. A name one owner asks for is written as asked. Of two that ask for one name the first has it, layouts before instructions before events, and the later takes an underscore: `PLEDGE_DISC` is 61 and `PLEDGE_DISC_` is 0. A name the client has for itself is never given, so a layout called `Instruction` is `Instruction_` and the builders return what they returned. The names are settled before a line is written, and a use is spelled as its definition. A program with nothing in the way gets the same clients: 28 saved manifests regenerate byte for byte. One name that compiled changes. The Rust client keeps the whole standard prelude, so a layout called `String`, which compiled as long as no instruction took a string, is `String_` either way. `tests/crowded_names.rs` runs the fundraiser and pins the three clients. Ten manifests with one collision each failed as Rust before and pass clippy with `-D warnings` now, and four headers compile under gcc with `-Werror` and under g++. The Go file was read and not compiled: of 28 generated before and after, seven declared a name twice and none does. [Two names of one spelling](docs/CLIENT_GENERATION.md#two-names-of-one-spelling)
- A context can declare an account above the one that seeds it, and every generated client still compiles. A program reads every account before it checks a seed, so `#[account(seeds = [b"log", flare], bump)] pub log` can stand above the `flare` that seeds it, and the flare above its `beacon`. The program runs. The Rust, Kotlin and web3.js builders wrote the derived addresses in the context's order, and none of the three clients compiled: Rust stopped with ``cannot find value `flare` in this scope``, Kotlin with an unresolved reference, and web3.js used `flare` before its declaration. Each builder now finds an address after the ones that seed it: the beacon, the flare, the log. The accounts go on the wire in the context's order as before. Where the seeds leave a choice the context's order is kept, so a context already in order generates what it did: 28 saved manifests give every client byte for byte the same. The Kit resolver, the Python module, `hopper_sdk`'s builder and `hopper manager invoke` already found them in any order. Two accounts that seed each other, or one seeded by itself, have no address anyone can find. A builder now asks the caller for those and finds what they seed from the address passed, and `account_placement` says `Asked` for them where it said `Derived`. `hopper_sdk`'s builder took one of such a pair and found the other from it. It now takes both, as every client does.
- `hopper manager invoke` leaves an optional account out, and sends an account the write set clears read-only. It asked for every account its row lists and wrote the flags the row declares, so it was the one caller that knew nothing of either rule. For `pub steward: Option<Signer<'info>>` it stopped with `needs --account for: steward`. The way on was to pass the program id by hand, and that went out marked as a signer, which no keypair can sign for. `--account steward=none` now leaves the account out: the program's own address, read-only and unsigned, marked `(left out)` in the printout. Saying nothing does the same for an optional account the manifest gives no seeds for. One with seeds is still found and passed, and `none` leaves it out. An optional account passed as the program's address is the account left out, so it goes read-only and unsigned too. An account seeded by one that is left out is derived from the program's address, which is what the program reads in that slot: the tombola's claim built with `--account stub=none` names the four accounts the generated Rust client names with `stub: false`. An optional account with a seed the command cannot read is still asked for, and the error says `none` leaves it out. The command also reads the write set the way the generated clients do. An account the row declares writable goes out read-only when the instruction declares everything it changes and the account is in neither list. It went out writable before. `hopper manager crank run` builds its accounts through the same code, so a crank with an optional account nothing finds runs without it where it used to stop.
- A seed that names an account left out is the program's address, also when the builder places that account. An optional account left out goes on the wire as the program's own address, so that is what the program reads when another account's seeds name it. The Rust and Kotlin builders followed that for an optional account the caller passes: `accounts.steward.as_ref().unwrap_or(program_id)`. For one the builder derives, or finds at a fixed address, they used the address they had computed whether the caller's flag passed the account or not. With `seeds = [b"stub", drum]` on an optional `stub` and `seeds = [b"page", stub]` on the `page`, a claim built with `stub: false` named the stub's page, and the program, reading its own address in the stub's slot, refused it. The Rust builder now writes `(if accounts.stub { &stub } else { program_id })` for that seed and the Kotlin builder `if (accounts.stub) stub else programId`. The Python module and the builder working from the manifest already read the slot. In Python, `True` now also passes an optional account at a fixed address, where it used to go out as the address itself. `tests/optional_account_clients.rs` gains the claim: the program takes the stub's page with the stub and the fete's page without, and refuses each the other way round. The Rust client generated before the change fails the same check when run, and the Rust, Kotlin and Python clients generated now pass it. Of 28 saved manifests none has a seed of that shape: every Rust and Kotlin client regenerates byte for byte, and the 21 Python modules that lay accounts out change by that one rule.
- The Python client derives the addresses a program derives. The module is the standard library and nothing else, and it carried no curve arithmetic, so it printed each account's seeds in a comment and left the search to whatever Solana library the caller had. The Rust and Kotlin builders took the tombola's keeper and drum and found the counterfoil and the tally themselves. The Python caller had to find both. The search is small enough to carry: SHA-256 from `hashlib`, and one test of whether 32 bytes are a point of the ed25519 curve, which is two modular powers on Python's own integers. The module now has `find_program_address(seeds, program_id)`, and an account the Rust and Kotlin builders derive has its seeds in its row of `ACCOUNT_ORDER`: literal bytes, accounts of the instruction, integer arguments with their width, byte order and sign. `account_metas` derives such an account when the mapping leaves it out. It takes `program_id` for that, and a new `args=` for the arguments a seed names. `find_account(builder, name, accounts, program_id, args)` gives one account's address and bump. An optional account with seeds is derived when the mapping says `True`, since a missing name already means it is left out, and a seed that names an account left out is the program's own address. An address the caller passes is used as it is, so a call that worked builds what it built. `scripts/check-python-derivation.py` holds a generated module to a table the Solana SDK wrote: 152 addresses with none to fifteen seeds and bumps down to 246, and 500 byte strings with whether each is a point, the ends of the field among them. A test in `hopper-runtime` holds the SDK and Hopper's Rust search to the same table. A longer run of 960 addresses and 5,024 byte strings agreed as well, and the tombola's accounts match the Rust client's each of the eight ways. The event authority of an `event_cpi` instruction is derived the same way, so a Python caller no longer passes it. A module with nothing to derive or fill in is what it was, and no other client changes: of 28 saved manifests, 21 Python modules gain the functions and every other output regenerates byte for byte. All 28 modules import, and each of their 30 derived accounts is found. The C and Go clients still derive nothing.
- A payer and a recipient are writable without the field saying `mut`. `payer = guest`, `realloc_payer = guest`, `close = guest` and `sweep = house` each name an account that is debited or credited, and so do the payer of a Metaplex creation and the mint of a master edition. The manifest row and the program's own `ix` builder now ask for a writable account from the role alone. Before, both said read-only unless the field also carried `#[account(mut)]`, while `validate()` refused a read-only recipient and the System program a read-only payer. A program that left the `mut` off got an instruction from its own builder that it then refused. Nothing changes for a field that says `mut`, and no check was added or removed: 85 of 85 programs build to the same bytes. `tests/roles_decide_flags.rs` is a cloakroom with no `mut` anywhere. The guest pays for a ticket and for its growth, the ticket closes into the guest's account, and the tips jar is swept into the house's. Each call is built by the program's own builder and run.
- An account the write set clears goes read-only in every client. A context that declares both halves of what it changes, `strict_writes` for the bytes and `lamports(..)` for the balances, leaves every other account provably untouched. A manifest that still marks one of those writable asks for a write lock nobody needs. The Rust, web3.js and Kit clients and the manifest builder already sent it read-only. The Kotlin, C, Python and Go clients wrote the declared flag, so one manifest gave two answers. All seven agree now. Nothing changes for a manifest a Hopper program exports: a field that is not `mut` is not writable there to begin with, and 28 of 28 saved manifests regenerate byte for byte. It matters for a manifest written by hand or brought over from another framework. `tests/strict_writes_manifest_integration.rs` pins the row in all seven clients, builds the call from the manifest and runs the program with the account read-only. An account of a group keeps its declared flag, and a read-only account is never sent writable.
- A caller leaves an optional account out by saying so, in every client. A program writes `pub steward: Option<Signer<'info>>`, and on the wire an account that is left out is the program's own address, read-only and unsigned. The web3.js and Kit clients already took `steward?: PublicKey | null` and wrote that. The Rust, Kotlin, C and Python clients asked for an address like any other and wrote it with the flags the field declares, whatever address it was. A caller had to know to pass the program id. For an optional signer the program id then went out marked as a signer, which no transaction can satisfy, and for an optional writable account it went out writable. The Rust and Kotlin builders also derived an optional account that has seeds and always passed it, so that one could not be left out at all. Now Rust takes `Option<Pubkey>`, Kotlin `PublicKey? = null`, C a `const HopperPubkey *` that may be `NULL`, and Python a name left out of the mapping or mapped to `None`. Left out, each writes the program id with both flags off. An optional account the builder places is a flag: `pub foil: bool` in Rust, `val foil: Boolean = true` in Kotlin. The builder still finds the address and the caller only says whether it is passed. A seed that names an optional account reads the program id when the account is left out, which is the seed the program reads. `tests/optional_account_clients.rs` is a tombola with an optional signer, an optional writable account and an optional derived one. The program takes all eight combinations, a builder working from the manifest leaves each out with `absent(..)`, and the test pins what each client writes. The generated Rust, Kotlin, C and Python clients were each compiled and run through the eight, and each wrote the accounts the program's own builder writes. A second manifest with an optional choice and an optional account at a fixed address compiles in all six clients under the strict flags. Breaking, for a program with an optional account: the Rust field is `Option<Pubkey>`, the Kotlin property is nullable, the C member is a pointer and `hopper_<instruction>_account_metas` takes the program id after the accounts, and Python's `account_metas` needs `program_id` to leave one out. A derived optional account is a new field in Rust and Kotlin. A caller that passed the program id by hand passes `None`, `null` or `NULL`. Of 28 manifests generated before and after, the 5 with an optional account change in those four clients. 13 more change only in the Python module, whose `account_metas` has the new rule. No web3.js, Kit or Go file changes. Not handled: the Go client still takes every account as an address. See [An account a call may leave out](docs/CLIENT_GENERATION.md#an-account-a-call-may-leave-out).
- A program can name a thing with a word Rust keeps. A game has a `type` and a `final`, is played `where` it is played and is watched by a `ref`. Rust takes each of those written raw, `r#type`, and Hopper's macros did not. `#[hopper::state]` stopped on a field `r#type`, `#[hopper::program]` stopped on a handler `r#move`, and an account or an argument spelled `r#ref` reached the manifest with the prefix, where every client and every builder read `r#ref` as its name. The prefix is now how the Rust source spells the name and no part of the name. A layout field, an event field, an argument, a field of a `#[hopper::args]` struct, an account, an account group, a group's account and a handler can each be raw. The manifest, the layout fingerprint, the seed and `has_one` rows, the name a check logs and the source-call report say `type`. A constant made from a field is made from the plain name: `Game::TYPE_OFFSET`, `GAME_FOR_OFFSET`. The program's own Rust keeps the raw spelling where Rust needs it: `ctx.accounts.r#match`, `ReportKeys { r#ref, .. }`, `rugby_club::ix::r#move`. Each client then spells the name by its own rule, the one in the next entry: `pub r#where: Pubkey` in the Rust client, `break_` and `for_` in C and Python, `` `break` `` in Kotlin, `accounts.match` in TypeScript, and a caller working from the manifest writes `named("ref", key)`. `tests/raw_identifiers.rs` runs a rugby club written this way, builds its instructions from the manifest by the plain names and pins each spelling. Its web3.js, Kit, C, Python, Kotlin and Rust clients compile under the strict flags of the next entry, and the Python and Rust clients build the bytes the program took and read a game back. That entry put every reserved word in every place but one, the name of an instruction. 128 words are now each the name of one, half of them with an account group, and the same compilers take all six clients: an instruction's name is only ever part of another name (`createClassInstruction`, `build_class`, `class_ix`). A program without a raw name is unchanged: the 85 programs of the size sweep build to the same bytes. Not handled: the declarative `hopper_layout!` macro writes a raw field name down with its prefix, and a word that is no keyword has to be written the same way each time, since the macros pair names as they are written. See [A name the client's language keeps](docs/CLIENT_GENERATION.md#a-name-the-clients-language-keeps).
- A program names its fields, arguments and accounts with any word, and every client still compiles. A name is what the program's subject calls the thing: a find comes `from` someone, is an `object` of a `class`, goes in the `register`. Each of those is a plain name in Rust and a keyword in a language a client is generated for, and the generators wrote it down as it stood. For a program with such names only the Kit client compiled: the web3.js client of the fixture below had 12 errors, the C header 29, the Kotlin files 74, the Rust client 1, and the Python module did not parse. A member (a struct field, a property, a named parameter) is now escaped where the word is a keyword of that language: `r#type` in Rust, an underscore after it in C and Python (`long_`, `from_`), backticks in Kotlin. TypeScript properties and exported Go fields need nothing. The C header escapes C++ keywords and the lowercase macros of common headers too, so it can be included from C++ and below `errno.h` or the Windows headers. A variable of a generated function is also kept clear of the function's own names. A layout field or an argument called `data`, `offset`, `len` or `buf`, and an account called `data`, `keys` or `view` that the builder places, shadowed or redeclared a variable of the decoder or builder around it. Depending on the place the client did not compile, or the Python `decode` failed at its first `len(buf)`. Such a variable now takes underscores until it is no other variable of its function, and the struct a caller reads keeps the name. A name made from another (`short_len`, `approval_as`, `FIND_DATA_OFFSET`, `build_enter`) is made from the name the program wrote, and every string a caller passes (`named("from", key)`, the Python account rows, `--account from=..`) is the program's name. A program with none of these names gets the same clients byte for byte: 28 manifests in the tree were generated before and after and no file differs. `declare_program!` writes a Rust keyword in a called program's interface raw as well (`chess_club::r#move`, `MoveArgs { r#type, .. }`), where it wrote the bare word and the module did not parse. Breaking: in the C header a member whose name is a C++ keyword or one of those macros (`class`, `new`, `this`, `delete`, `template`, `interface`) compiled as C before and has an underscore now. New public function: `hopper_schema::clientgen::typescript_locals`. Not handled: two members `class` and `class_` of one struct meet in Python and C and the compiler says so, and a layout named like a client's own type (`Option`, `Instruction`) is not escaped. Checked with every reserved word of the five languages, 246 of them, in every place a name goes, 248 instructions: web3.js and Kit under `tsc --strict`, the header under `gcc -std=c11 -pedantic -Wall -Wextra -Wshadow -Wconversion -Werror` and `g++`, Kotlin under `-Werror`, Rust under clippy `-D warnings` with 250 tests run, the Python module imported and run. Go was read, not compiled. `tests/reserved_names.rs` runs a lost property office written with these words, builds it from the manifest by the program's names and pins each spelling. See [A name the client's language keeps](docs/CLIENT_GENERATION.md#a-name-the-clients-language-keeps).

- A client is not asked for an account that an account group fixes the address of. A group account can be at one address the way a context's account can: a `Program<'info, System>` field, `address = hopper::address!("..")`, `address = A_CONSTANT`. The manifest said where a context's own accounts are and said nothing for a group's, so a caller passing three hives named the System program three times, and the clock, and the honey house. The row of a group account now takes the same optional `"address"`, in base58. `#[derive(AccountGroup)]` reports each address its group fixes through a function that exists only off chain, the context and `#[program]` pass it up with the instruction and the field, and the manifest export writes it in. So the compiled row is unchanged: every program in the tree builds to the same bytes, and the release binding reads a group account's name and flags and not its address. In the web3.js, Kit, Kotlin, Rust and C clients `<Group>Keys` leaves those accounts out and the builder writes them in their place for every group: `new PublicKey("..")`, `address("..")`, `PublicKey("..")`, a `Pubkey::new_from_array` bound once before the groups, and `HOPPER_<GROUP>_KEYS_<ACCOUNT>_ADDRESS` beside the keys struct. Python's `account_metas` fills one in when a group's mapping leaves it out. `hopper_sdk`'s `InstructionBuilder::group` takes the accounts that are left, still takes a whole group, and refuses a whole group whose fixed account is not the program's with `BuildError::GroupFixedAccountMismatch`. `hopper manager invoke` fills the rest and marks them `(fixed)`. Three kinds of group account are asked for as before. An `address` that reads another account, `address = comb.keeper`, has no one value. A choice that decides who signs is the caller's to name. And every account of a group whose accounts are all fixed, because keys with nothing in them are not a struct C can write. On the apiary in [`tests/group_fixed_addresses.rs`](tests/group_fixed_addresses.rs) a hive is two addresses from the caller, where it was five, and the six clients were compiled under their strict flags and run. `hopper_runtime::group::GroupAccount` has a new field, `address`, and code that builds one by hand adds `address: None`. The Go client takes no groups, and the program's own `ix` builders still take every account of a group. [A fixed address inside an account group](docs/CLIENT_GENERATION.md#a-fixed-address-inside-an-account-group).

- A field of an account or an event behind a type alias is typed in every client. With `type Bushels = WireU64`, a layout field declared `pub stored: Bushels` wrote `"type": "Bushels"` on its manifest row, and every generated client decoded it as eight bytes: a `Uint8Array`, a `ByteArray`, a `[u8; 8]`. The fix for arguments could not reach it, because a field row had nowhere to say more than its spelling, and the spelling has to stay: the layout id hashes it. A field row now has a `kind` beside the spelling. `#[hopper::state]`, `#[hopper::event]` and the layout macros of `hopper-macros` read it from the field's type, through the wire shape every `Pod` type already declares, so an alias of a wire integer, of `WireBool` or of `Address` says what it is. The manifest JSON has `"resolved": "u64"` on such a row, only where the spelling does not already say it, so a layout that spells its fields out writes the manifest it wrote before. All seven clients read it: `stored` is a `bigint` in web3.js and Kit, a `u64` in Rust, a `ULong` in Kotlin, an `int` in Python, a `uint64` in Go and a `uint64_t` in C, and an aliased `Address` is that client's address type (Python has none, so it stays 32 bytes there). The Solana IDL projection names the type too. `hopper compile` reads the key back and refuses a field row that resolves to a type its size does not hold. The CLI's account decoding prints such a field as the number or address it holds. No layout id moves and no program's release binding moves: both hash the spelling. A byte array, a struct of your own and a `TypedAddress<T>` field declare nothing and stay what they were. `hopper_schema::FieldDescriptor` has a new public field, `kind: ArgKind`. [Client generation](docs/CLIENT_GENERATION.md#a-field-behind-a-type-alias)

- A value returned behind a type alias is typed in every client, and four more clients decode what a handler returns. With `type Level = u64`, a handler declared `-> Result<Level, ProgramError>` wrote `"type": "Level"` on its return row, and a reader of the manifest saw eight bytes. The web3.js and Kit decoders handed back a `Uint8Array`, the Solana IDL projection wrote an array of eight bytes, and `declare_program!` asked the caller to name a type of that size. The row now carries what the type declares, the way an argument's row does. `#[program]` asks the type and not the spelling, so an alias, a wire integer and a typed address all say what they are, and the JSON has `"resolved": "u64"` beside the spelling, only where the spelling does not already say it. `decodeLevelReturn` gives a `bigint`, the IDL says `u64`, and a `declare_program!` call gives a `u64`. The Rust, Kotlin, Python and C clients had no return decoder at all. Each has one per returning instruction now: `decode_level_return(&data)` gives `Result<u64, ClientError>`, Kotlin's `decodeLevelReturn(data)` a `ULong`, Python's `decode_level_return(data)` an `int`, and `hopper_decode_level_return(data, data_len, &out)` fills a `uint64_t`. Each takes the exact length and nothing else. Rust reports a wrong one as `ClientError::ReturnDataLength` and C as `HOPPER_CLIENT_RETURN_LENGTH`, and both exist only in the client of a program that returns something, so every other client is the file it was. A row whose type and size disagree is read as bytes by those four and never past them, and `hopper compile` refuses a return row that resolves to a type its size does not hold. The release binding does not read what a return resolves to, so no program's binding moves. Go has no return decoder yet. [Client generation](docs/CLIENT_GENERATION.md#what-a-handler-returns)

- A Rust caller that links the program derives an account seeded by a constant. With `seeds = [LANTERN, keeper]` the compiled row holds the name `LANTERN` and not its value. So `hopper_sdk`'s `InstructionBuilder`, working from `program_manifest()`, asked the caller for that account, while a client generated from the exported manifest derived it. `program_manifest()` now reads each such constant the first time it is called and writes the bytes into its row: `b"lantern"` where the bytes are plain text, `0xff007f` where they are not, and the same for a literal seed with an escape in it. The builder then derives the account at the canonical bump, an integer argument or another derived account among the seeds included. A constant of more than 32 bytes is no seed, and its account stays the caller's. The static `PROGRAM_MANIFEST` and the exported manifest keep the source spelling, which is what the release binding commits to. No binding moves, and all 85 programs build to the bytes they had. For a program with a constant seed `interface_commitment(program_manifest())` is not its binding: take the static. The CLI writes a recipe's bytes into seed text by the same rule, which now lives in one place, `ProgramManifest::with_seed_bytes`.

- A client asks which variant of a choice it passes when that decides who signs. A `OneOf<Approval<'info>>` field binds a wallet that signs or an account of the program that does not, and the manifest row carried only the flags the field declares. So every generated client built that account as one that does not sign, and the call the wallet approves could not be built from one: the caller set the flag on the instruction by hand, or used the program's own Rust keys. `#[derive(OneOf)]` now publishes its variants in the order the program tries them, each with whether an account passed as it signs (`AccountChoice::VARIANTS`), and the account's row carries them: `"oneOf": [{ "name": "Warden", "signer": true }, { "name": "Council", "signer": false }]`. A client asks only when the answer changes the instruction: the field does not sign on its own, one variant signs and another does not. The web3.js and Kit builders take `approvalAs: "Warden" | "Council"` beside the account, and Kit takes a signer there. Kotlin, Rust and C have an enum for it and a field in the accounts type (`DeliverApprovalVariant`, `HopperDeliverApprovalVariant`). Python takes the account as `("Warden", address)`. `hopper_sdk`'s `InstructionBuilder` has `passed_as("approval", "Warden")`. An account of an account group is asked the same way, in the group's keys. A choice whose variants all pass the same flag stays an address, and the row of one whose every variant signs now says `signer: true`, where it said `false`. An optional choice left out is at the program's address and signs nothing, whatever is named for it: the Kotlin, Rust and C builders test the address, as web3.js and Kit already did, and the C metas function of such an instruction takes the program id. The builders that derive addresses, the web3.js one in the SDK's index and Kit's `create<Name>InstructionResolved`, carry the field through. The release binding does not commit to the variants, so no deployed program's binding moves, and all 85 programs in the tree build to the bytes they had. The Go client does not ask, and the Anchor IDL has no place to say it. `hopper_schema::AccountEntry`, `ContextAccountDescriptor` and `GroupAccountDescriptor` gain a public field, `variants`, so code that builds one by hand adds `variants: &[]`. [How each client asks](docs/CLIENT_GENERATION.md#a-choice-that-decides-who-signs).

- A client is not asked for the program's own account, or for the two accounts a self-CPI event appends. `#[accounts(event_cpi)]` adds `event_authority` and `event_program` to a context, and every generated client asked the caller for both. Neither varies: the authority is a PDA of the program under one seed every Hopper program shares, and the event program is the program. The web3.js, Kotlin and Rust builders now derive the authority from `"__hopper_event_authority"` and the program id, and write the program id for the other, so `createEmitReceiptInstruction({ authority, vault }, programId)` is the whole call. `hopper_sdk`'s `InstructionBuilder` and `hopper manager invoke` do the same. The Kit builder writes the program, and its resolved builder derives the authority as it derives any account. The Python module marks the row `"program": True`, and `account_metas` takes `program_id=` and writes it there. The rule is not about events. An account a context checks with `address = *ctx.program_id()` is the program in every one of those clients, whatever the field is called, and `ProgramManifest::account_placement` reports it to a tool of your own as `AccountPlacement::Program`. `hopper_schema::classify_seed` reads the event-authority constant as its bytes. Nothing in the manifest changed, so a manifest exported before this builds the smaller call too, and all 85 programs build to the bytes they had. In the C header the metas function of such an instruction takes the program id after the accounts and writes it. Still behind: the Go client asks for both accounts, and the C header and the Python module ask for the authority, because neither derives an address. On the smoke program the web3.js, Kit, Kotlin, Rust, Python and C clients were generated, compiled and run, and the ones that derive agree on the authority's address. The fixture program takes what the builder built from one account and refuses another address where its own goes.

- A Rust caller builds any instruction from the manifest, with no generated file. `hopper_sdk`'s `InstructionBuilder` took every account of an instruction in order and nothing after them, so an instruction with account groups or remaining accounts could not be built with it at all, and a caller passed the System program and every derived account by hand. It now asks for what a generated client asks for. An account at a fixed address is written. An account whose seeds are bytes, other accounts of the instruction or integer arguments is derived at the canonical bump. The rest come in order from `account(key)` or by name from `named("payroll", key)`, and `asked_accounts()` lists them. `group("crew", &[sheet, wallet])` adds one account group, `remaining(meta)` one account after the groups, and `absent("tug")` leaves an optional account out. `signer(key)` makes an address sign in one call, which is how a group field that is a choice between a signer and an account that does not sign says which was passed. `build()` refuses what the program would refuse, each as a `BuildError` that names the account or the call: a count of groups outside the bounds, part of a group, more remaining accounts than the handler takes, another address where the program takes one. An account the instruction declares it cannot touch goes read-only, as in the generated clients. A call that passes every account in order builds what it built. `program_manifest!` now writes `program_manifest()` next to `PROGRAM_MANIFEST`: the static with each fixed address in its row, read once and kept. It is off chain only, and all 85 programs build to the bytes they had. The rule is in one place, `hopper_schema::placement`: `InstructionDescriptor::account_placement` says whether an account is asked for, fixed or derived, and `derive_account` finds a derived one. On the payroll fixture the builder's instruction is compared with the one the context's keys build, meta for meta, for a `Rest`, an array with remaining accounts after it and a group that holds a choice. On the quay fixture the program runs what the builder built from three of its eight accounts. A seed that is a constant by name leaves its account to the caller, because the compiled row holds the name and the value is only known where the manifest is exported.

- The manifest says where an account is when the program takes one address there. A context with `pub system_program: Program<'info, System>` refuses every other address, and the manifest never said which one it wants, so every generated client and `hopper manager invoke` asked the caller for it. Anchor's IDL carries that address. Each account row of an instruction now has an optional `"address"`, in base58. The export fills it in for three kinds of field: a required `Program<'info, P>`, at `P`'s address, an account checked with `address = hopper::address!("..")`, at the literal, and one checked with `address = A_CONSTANT`, at the constant's value, which the export reads because it runs the program's own code on the build host. An account that can be at more than one address gets none: an optional field, which is at the program's own address when the caller leaves it out, a derived account, an `Interface` field, a program type the context is generic over, and an `address` that reads an account or an argument. A client does not ask for an account the manifest can place. The web3.js, Kit, Kotlin and Rust builders write the address and `<Instruction>Accounts` loses the field. The C accounts struct loses the member and the header has `HOPPER_<INSTRUCTION>_<ACCOUNT>_ADDRESS`. Python has the address in the `ACCOUNT_ORDER` row, and `account_metas` fills it in when the caller leaves it out. A fixed account can seed a derived one: with `seeds = [b"ledger", token_program]` and the token program fixed, the builder derives the ledger and the caller passes neither, and a recipe that names a fixed account reads the address. `hopper manager invoke` and `manager crank` fill a fixed account in, `invoke` prints `(fixed)` beside it, and an `--account` that names another address is sent as given with a note that says what the program takes. The Solana IDL projection writes `address` for these accounts. It refused a context that checks an account against a literal or a constant, having only the spelling, and it projects that one now. A context whose `address` reads an argument or an account is refused as before. On the token fixture in `bench/token-init`, 19 accounts over 11 instructions are no longer asked for. The Go generator still asks for every account, and an account inside an account group is still passed in every client. What a caller sees after regenerating: a call that passed `systemProgram` drops it, an optional program account is still passed, and code that builds a `hopper_schema::AccountEntry` with a struct literal adds `address: None`. The release binding does not hash the address, so no program's binding moves, and every program in the repository builds to the bytes it had. See [CLIENT_GENERATION.md](docs/CLIENT_GENERATION.md#accounts-at-a-fixed-address).

- `hopper manager invoke` builds the instruction the manifest describes. It read the manifest with a JSON walker of its own, and the walker knew less than the manifest says. It wrote one tag byte where an instruction has a discriminator of up to eight, so a call to an instruction with a longer one went out with the wrong data. Every argument was a fixed number of bytes: a string, a vector, an option and a trailing `&[u8]` could not be passed, and an integer too large for its width was cut down to fit, so `u8:300` sent 44. An address that did not parse became the all-zero address, which is the System program, with no error. An account the instruction declares a signer, other than the fee payer, ended the command in a panic. Every account had to be passed, the ones the seeds give included, and there was no way to pass an account group or a remaining account. It looked for `policy_pack` and `receipt_expected` where the manifest writes `policyPack` and `receiptExpected`. And it printed the RPC endpoint whole, with the key a provider puts in its path or query. The command now reads the manifest the way the client generators do. The data is the whole discriminator and then each argument by its type: `42`, `-7`, `0x2a` and `1_000` for an integer, refused when the type cannot hold it, `true`, a base58 address, the text of a string, `a,b,c` for a vector, `none` for an option that is not set, and `hex:`, `base58:`, `base64:` or `utf8:` for bytes. An alias is read as the type it resolves to. An account whose seeds the manifest gives is derived when it is left out, from a literal, constant bytes, another account or an integer argument, and one derived account can seed the next. A given address goes out as given, with a note when the seeds derive a different one. `--group field=name:<address>,..` passes one group of an account-group field and `--remaining <address>[:w][:s]` one remaining account, with the counts the program would refuse refused before anything is signed. `--signer` repeats, and an address written `@keypair.json` is that keypair's address and makes it sign, which is how a `OneOf` field is passed in its signing form. `--print` stops once the instruction is built: no RPC call, and no keypair is read. `manager crank` sends the whole discriminator too, derives what the seeds give and says which account needs a second signer where it panicked. `hopper tx explain` matched an instruction by its first data byte and now takes the longest discriminator the data starts with, so two instructions that share a first byte are told apart. Neither `invoke` nor `crank` was in `hopper manager`'s help or in any document. Both are now, and [HOPPER_MANAGER.md](docs/HOPPER_MANAGER.md#call-an-instruction) has a section on calling an instruction. What a caller of the old command will see: a manifest has to be one the generators read, with a `name` and a `type` for each argument, an option or an empty trailing `&[u8]` can be left out, and the first `--signer` pays the fee where the only one did.

- A context takes the same few accounts several times. `#[derive(AccountGroup)]` goes on a struct of account wrappers, `struct Title<'info> { #[account(mut)] book: StateMut<'info, Book>, #[account(mut, distinct)] author: UncheckedAccount<'info> }`, and a context takes groups after its own accounts in three forms. `[Title<'info>; 3]` is exactly three, bound before the handler runs. `InTurn<'info, Title<'info>, 6>` is however many the transaction brings, none to six, each bound when the handler calls `next()` and let go of before the one after. `Rest<Title<'info>, 6>` takes the same accounts, binds them all before the handler runs and reads as a slice, for a handler that needs two groups at once. A group field is the wrapper a context field of that type would be, with that field's checks, and can be a `OneOf`. It takes `mut`, `signer`, `address`, `constraint` and `distinct`. A constraint runs once the group is bound and names each field as its wrapper. `distinct` keeps an account to that field of one group and off every account the context itself writes, and it is compared before any group is bound. Accounts that do not make whole groups, and more groups than the bound, are refused before the handler runs. A held account in two groups of an array or a `Rest` is refused by the second hold. The caller's side is generated: the derive writes `TitleKeys`, and the context's keys take an array of them or a `RestKeys`, with the signer and writable flags the group declares. A field after the groups, a field after a `Rest` or an `InTurn`, remaining accounts next to one, a writing field without `mut` and a rule that belongs on a context field (`init`, `close`, `realloc`, `seeds`) are compile errors. The manifest says what each group is, and the TypeScript clients, web3.js and Kit, take a context's groups by name next to its own accounts, `titles: [{ book, author }]`, refuse a count the program would refuse and set each account's flags. The builders that derive addresses carry the groups through. The Rust, Kotlin, C and Python clients take groups too: a `TitleKeys` type, a field for it in the instruction's accounts, the count checked where the call is built, and the remaining accounts a handler leaves to the caller as a last argument. In the Rust client a builder that can be handed a wrong count returns a `Result`, so a builder for an instruction with remaining accounts has a new parameter and a new return type. The Go client does not write group accounts yet. An instruction with no accounts of its own, which is what one that takes only remaining accounts is, used to make a Rust client that warned about an unread parameter and a C header that was not ISO C. The Rust builder's parameter is `_accounts` there, and the header has no empty struct and no array of no elements. On the press in [`bench/account-groups`](bench/account-groups/README.md), paying three titles is 408 compute units as an array, 414 with a field for each of the six accounts, 507 in turn, 477 walked by hand over the remaining accounts and 644 as a `Rest`. Taken in turn, none to six titles cost 3 to 51 units more than the hand-written loop. A `Rest` costs 47 to 266 more, because it holds every title for the whole instruction, and it is the form for a handler that needs that. The fixture builds a library next to the program. Built as a program alone the five are 409, 418, 507, 477 and 630. The guide has a section, "The Same Accounts, Several Times".

- Each handler has its own copy of its context's checks, and a held account stays in registers. Both came out of [`bench/held-growth`](bench/held-growth/README.md), where holding the account was barely ahead of borrowing it per access, and the compiled handlers said why. A context that two handlers take had its checks called as a function: two callers, so the compiler kept one copy, and every call wrote the whole context to the stack, made the call and copied the bound accounts back out. That was 31 compute units a call, and a context with one handler never paid them. `#[program]` now numbers its handlers and the checks `#[derive(Accounts)]` generates are generic over that number, so each handler has a copy with one caller and the compiler folds it in. The second cost was a method. `resize_paid_by` was a function the handler called with a pointer into its own accounts, which kept the accounts and the context in memory for the whole handler: about 22 units on every path, the ones that never resize included. `resize`, `resize_paid_by`, `receive_system_transfer`, `receive_system_transfer_signed` and the four `tail` accessors of `StateMut` are always inlined now, and the work behind them is in functions that take the account alone. A mark with room costs 122 compute units held and 153 borrowed per access, where it was 185 and 202. A mark that grows the tally is 1,531 and 1,599, from 1,616 and 1,648, and a trim 360, from 421. The beacon in [`bench/argument-forms`](bench/argument-forms/README.md), where five handlers take one context, lost about 40 units an instruction: an 11-byte name is 272 as `&str`, from 312, a set interval 85, from 125, and a refused signature 42, from 73. The copies cost bytes where handlers share a context. `#[instruction(N, shared_bind)]` buys them back for an instruction that runs rarely: handlers that say it and take the same context call one copy between them. All five of the beacon's sharing is 9,112 bytes against 10,328, and 40 units more a call. It takes about three handlers on a context to pay. Two of the five sharing left the beacon 56 bytes larger, and on the tally it saved 8 bytes for 50 units. With the checks folded in, a typed argument is no longer at the hand-written cost: `&str` is 5 units over the hand decoder, `BoundedStr` 6, `Some(u64)` 1 and `None` 3, because a typed argument is decoded before the accounts are bound and the hand-written handler decodes after. With the entry below, 21 of the 84 programs in the tree changed and are 6,976 bytes larger between them. The six that grew most: `examples/hopper-devnet-audit` from 20,504 to 24,744, the beacon from 9,128 to 10,328, `examples/hopper-smoke` from 35,696 to 36,832, `bench/contract-import` from 23,784 to 24,672, `examples/hopper-tail-lab` from 21,024 to 21,504 and `examples/hopper-argus-guard` from 6,648 to 7,040. Five shrank: held-growth from 17,632 to 16,536, one-of from 7,896 to 7,512, `examples/hopper-sentinel` from 59,088 to 58,728, the journal of `bench/typed-calls` from 9,248 to 8,992 and `examples/hopper-cicada` from 133,024 to 132,784. The other 63 build to the bytes they had, and no row of the vault, treasury or escrow tables moved.

- A handler is folded into its dispatcher in a program that also builds a library. A program crate with `crate-type = ["cdylib", "lib"]`, the form that lets its own tests reach the `ix` builders, gets no link-time optimization from cargo, and without it a larger handler stayed a function: the dispatcher wrote the context to the stack and called it. `#[program]` now marks every handler `#[inline]` unless its author wrote an inline attribute. On [`bench/one-of`](bench/one-of/README.md) a wallet delivering to its silo through two choices costs 102 compute units, from 138, and the hand-written form 91, from 123. The council's rows are 154, from 191, and 130, from 165. The typed calls of `bench/typed-calls` are 2 to 16 units cheaper each. A program built alone already had its handlers folded: the one-of fixture as a `cdylib` is the 7,312 bytes it was, with every row where it was. One row went the other way. `adjust` with all three values present, through a generated call into a program written with Anchor, is 2,590 units, from 2,588.

- One account slot binds as one of several account types. `#[derive(OneOf)]` goes on an enum whose variants each hold one account wrapper, `enum Approval<'info> { Warden(Signer<'info>), Council(State<'info, Council>) }`, and a context field typed `OneOf<Approval<'info>>` binds as the first variant that admits the account in its slot. The handler matches on the field and gets the wrapper the variant names. The variants do not have to be layouts of one program, or layouts at all, so the role of the slot varies and not only the bytes behind it: a wallet that signs or an account the program owns, a store held for writing or an account nobody has created. What the account is picks the variant (owner and header, the signer flag, the System program as owner). Then the layout's `#[check]` rules decide, and a broken rule refuses the account and does not pass it to the next variant. An account that is already borrowed is refused and never taken for a miss. `UncheckedAccount` anywhere but last and a `StateMut` variant on a field without `#[account(mut)]` are compile errors. The caller's side is generated too: the keys take `ApprovalKey::Warden(wallet)` or `ApprovalKey::Council(council)`, and the first marks the account a signer. The field takes what holds for every variant (`mut`, `signer`, `address`, `constraint`, `seeds` with a bump) and may be optional. `init`, `close`, `realloc`, `has_one` and the rest of what is written for one account type are refused with a message that says why. The IDL and the clients generated from it carry the field's own flags, so a variant that signs is the caller's to mark there. On the granary in [`bench/one-of`](bench/one-of/README.md), one `deliver` takes a wallet or a council as approval and a silo or a loft as store. A wallet delivering to its silo is 102 compute units, against 82 with both types fixed and 91 sorted out by hand on `UncheckedAccount`; the council delivering to its loft is 154, 125 and 130. That fixture builds a library next to the program and so runs without link-time optimization. Built as a program alone the same rows are 99, 81 and 90, and 150, 115 and 129. The hand-written form is cheaper in every row and holds nothing. The guide has a section, "One Slot, Several Account Types".

- `constraint = <expression>` names the context's accounts. The expression could not: it was written into the field's validator, where only `ctx` and the instruction arguments are in scope, so `constraint = purse.lamports() >= toll` did not compile. No program in the tree used the attribute. A field name in a constraint is now that account as a `&AccountView`, the way a seed list reads it, whether it is the field the rule is on, one declared before it or one declared after. A layout is read through the account: `constraint = till.load::<Till>()?.keeper == *keeper.address() @ CanalError::NotThisKeepersTill`. Seeds and constraints also stopped taking a member for an account: in `till.load::<Till>()?.keeper`, `keeper` is a field of the till, and it used to be bound as the context's `keeper` account in a variable nothing read. A name after `.` or beside `::` is left alone. `tests/constraint_integration.rs` runs three such rules through a dispatcher, and the guide has a section, "Rules Between Accounts". All 83 programs in the tree build to the same bytes as before.

- The number formatter is out of every program in the tree but the one that prints a number on purpose. All 83 programs were built at `92fb648` and scanned, and seven still linked it. `scripts/find-panic-sites.py <program.so>` is new: given a build with debug info, it names every call that formats a number by function and source line. Thirty-four lines in eleven framework files were rewritten, with the argument slice `#[program]` cuts after the discriminator and a line each in two examples. The framework lines were in the token, batch, mint and confidential instruction builders, `DynCpi`, the meta check before a fixed-array CPI, the remaining-account lookups, `BoundedString` and `BoundedVec`, the safe Token-2022 mint check, the transfer hook's seed list and the SlotHashes lookup. `examples/hopper-cicada` went from 139,888 to 133,024 bytes, `hopper-token-lab` from 84,400 to 78,040, `hopper-confidential-lab` from 46,896 to 42,048, `hopper-token-2022-vault` from 30,800 to 25,072, `hopper-devnet-audit` from 25,224 to 20,504 and the canonical route fixture from 20,936 to 14,808. `examples/hopper-runtime-lab` formats its panic message on purpose and still links the formatter. It went from 23,336 to 21,432. Fourteen more programs changed by less: twelve shrank by 16 to 1,368 bytes and two grew, `hopper-nft-mint` by 32 and `hopper-styx-ferry` by 16. No measured row costs more compute. A `DynCpi` leg of eight accounts went from 2,609 to 2,554 units, one of thirty-two from 12,697 to 11,706, and the router from 4,936 to 4,752 bytes. A SlotHashes lookup 20 to 250 slots back cost 895 to 938 units and costs 824 to 867. The token outcome rows are 25 units lower each, the typed sized calls 8, and the calls into an Anchor program 7 to 9. Two things cost compute on the way and are in [the guide](docs/WRITING_HOPPER_PROGRAMS.md#what-an-index-costs). A checked index inside a loop over a small constant capacity is also what lets the compiler unroll the loop: reading unchecked without it cost 40 units on an eight-role plan, so `DynCpi` keeps that bound as a test of its own for capacities up to eight. And a miss that falls back to a default is paid on every call, where a miss that returns, or panics with fixed text, costs what the range did: an empty slice in place of a range made every mint instruction 2 units dearer until it was written as a cold panic. What changed for a caller: the token, batch and `DynCpi` builders return `InvalidArgument` where an index would have panicked, `slot_hash_lookup` returns `UnsupportedSysvar` for an entry outside what it read, and a `BoundedString` or `BoundedVec` whose length is past its capacity still ends the transaction, now with fixed text.

- The migration planner runs when a program compiles. `hopper_schema::MigrationPlan::generate`, `compare_fields` and `is_backward_readable` are `const fn`, so two manifest constants give a plan that is a constant: `const V1_TO_V2: MigrationPlan<'static, 16> = MigrationPlan::generate(&V1_MANIFEST, &V2_MANIFEST);`. A `const _: () = assert!(..)` on its policy stops the build for a pair of layouts that cannot migrate. `examples/hopper-migration` planned inside its handler, which put the whole planner in the deployed program, and the planner indexes a manifest by its field count, so the number formatting came with it. It plans at compile time now and went from 23,792 to 14,064 bytes. Calling the planner at run time works as before.

- Programs stopped paying for panic messages nobody reads. A program's panic handler prints nothing, but `core` builds a panic's message before it calls the handler, and a message with a number in it links the integer formatter, its padding and a character count: about 5 KB, paid once, by any program with one index or range the compiler could not prove in bounds. Three framework paths had one and were found by building programs and reading what they linked: the duplicate-account check before a CPI built at run time (`cpi::validate_no_duplicate_writable`, which now returns `NotEnoughAccountKeys` for a short account list where it panicked), the touch map's log and encoder, and `zero_appended`, which a context's `realloc` used to call. `examples/hopper-escrow` went from 46,192 to 41,384 bytes, `examples/hopper-sentinel` from 64,808 to 59,088 and `examples/hopper-smoke` from 41,416 to 35,696. [`bench/held-growth`](bench/held-growth/README.md) went from 24,184 to 17,632: its own handlers had an index and a range, and taking those out was 5,072 bytes and 10 compute units on a mark. Four more sites were rewritten from reading and are in no measurement here: `zero_range` and `extension_bytes_mut` on an account, the sequence tail (`tail_seq_mut`, `tail_seq_ref`) and the log writer. `migrate_append` no longer zeroes what the resize already zeroed, which took `examples/hopper-migration` from 26,368 to 23,792 bytes. `scripts/check-panic-formatting.py <directory>` says which built programs link the formatter and what kind of site did it, and exits 1 when one does. The held growth suite reads its binary and fails the same way. The guide has [what an index costs](docs/WRITING_HOPPER_PROGRAMS.md#what-an-index-costs).

- `transfer_lamports` does less on the path that passes. It subtracts first, which already refuses a self-transfer that the source cannot cover, tells a self-transfer by the account record where it compared two 32-byte addresses, and adds with one test. Both balance checks of the write gate and both writable checks are where they were. A vault withdraw went from 118 to 105 compute units, a treasury `execute_proposal` from 264 to 251, and the two shrinking rows of the held growth fixture lost 17 each. The vault is 200 bytes smaller and the treasury 264.

- A context's `realloc` returns rent when it shrinks an account. Asked for a shorter length, `realloc = <expr>` sends the rent the dropped bytes needed to the `realloc_payer`, as `resize_paid_by` on a held account already did. Before, the length changed and the lamports stayed in the account. The refund is the difference between the two rent minimums and never more than the account holds above the new one, so a deposit the account holds stays in it. Anchor's `realloc` sends the payer everything above the new minimum ([source](https://github.com/otter-sec/anchor/blob/0856c92120da353094266f6567a18c7c433e3ae1/lang/syn/src/codegen/accounts/constraints.rs#L518-L522)). The payer has to be writable to take a refund and does not have to sign for it. The refund goes to whichever account the context accepts in that field, so an instruction anyone can call wants the payer declared a `Signer` or tied to the account. `safe_realloc`, `safe_realloc_bounded` and `safe_realloc_unchecked` follow the same rule, and `hopper_runtime::rent::return_freed_rent` applies it to an account a program resized itself. A context's `realloc` no longer zeroes the bytes it adds a second time: the resize already did. `realloc_zero = true` is still required and now emits nothing. On [`bench/held-growth`](bench/held-growth/README.md), sBPF v3: giving back room for 24 marks at bind costs 378 compute units, growing at bind went from 1,571 to 1,517 and `trim` from 453 to 421. A mark with room, borrowed per access, is 202 before and after. See [docs/MIGRATION_0_6.md](docs/MIGRATION_0_6.md).

- `check-logs` names what refuses after the account checks. A `require!` in a handler logs the file, the line and the test as written, `Program log: src/lib.rs:68 failed: text.len() <= NAME_MAX`, and so do `require_eq!` and the rest of the family (`a == b`, `a >= b`) and `err!` (the error as spelled). The dispatcher names the argument it could not decode, `interval failed: argument every`, a wrong length for a handler with fixed-size arguments, `interval failed: data length`, and data no handler takes, `dispatch failed: unknown instruction`. The count-exact entry names a wrong account count. `#[access_control]` and `#[invariant]` are named by position, and what bind does to an account after its checks, `init`, `realloc` and `close`, runs under the attribute's name. A creation the System or Token program refuses is still that program's line: a failed call ends the transaction and the caller gets no say. Each line is a constant read on the refusing branch only. The beacon's `interval` is 124 compute units with the names and 125 without, and the escrow's `make` 6,933 and 6,972. The beacon grows from 9,888 to 11,056 bytes with the feature on and the escrow from 50,064 to 50,328. A build without the feature is the same file: both default builds keep their SHA-256. One name was measured and dropped. Naming a context's account-count test cost 4 compute units on every instruction, so outside the count-exact entry a short account list is the bare `NotEnoughAccountKeys`. [The compiled test](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/bench/argument-forms/program/tests/check_logs.rs) reads five such lines from the beacon's log. The bind-time names are covered by the macro's tests and are not exercised on chain. See [docs/WRITING_HOPPER_PROGRAMS.md](docs/WRITING_HOPPER_PROGRAMS.md).

- An argument behind a type alias is typed in every generated client. With `type Nonce = u16` and `nonce: Nonce` in the handler, the manifest had the name `Nonce` and every client took two bytes. A macro sees the spelling and nothing behind it, so the manifest now asks the type: the argument's decoder says which scalar it reads (`DecodeInstructionArg::KIND`), the compiler resolves the alias, and the manifest records the answer beside the spelling as `ArgDescriptor::kind`, in JSON as `"resolved": "u16"`. The key is written only where the spelling does not say it, so a program with no alias writes the manifest it wrote before, byte for byte. Every generator reads that first. An alias of an integer, `bool`, `Address`, an `Option` of one, or a `HopperVec`, `BoundedVec` or `BoundedSlice` of them is what the spelled-out argument is: `u32`, `Pubkey`, `Option<u64>` and `Vec<u16>` in Rust, and the matching types in TypeScript, Kit, Python, Kotlin, Go and C. `UntypedAddress` was 32 bytes in every client, and `TypedAddress<T>` in every client but Rust's. Both are addresses now. An address seeded by an integer behind an alias (`type Page = u32`, `seeds = [b"folder", &page.to_be_bytes()]`) is derived: the context macro leaves the integer open in the address recipe and the export fills it in from the handler's argument. `declare_program!` and `hopper compile` read the key from a manifest file, refuse a `resolved` they do not know or one the row's size cannot hold, and read a file without the key as before. The release binding hashes the spelling, so no program's binding moves. A hand-built `ArgDescriptor` needs `kind: ArgKind::Undeclared`. `TailCodec` gains `ENCODED_SHAPE`, with a default. Still bytes: a `Pod` struct of the program's own, a vector of those, and a handler's return value behind an alias. `tests/borrowed_slices.rs` adds a `file` instruction with eight arguments behind aliases and a folder seeded by one. The program accepts the 76 bytes and the folder the Solana CLI derives, and refuses any other folder. The wire script requires the same bytes from the Rust, TypeScript, Python, C and Kotlin clients and the same folder from Rust, Kotlin and web3.js. The C output compiles with `-Wconversion -pedantic -Werror` and the Kotlin with `-Werror`. The Go client was read, not compiled. See [docs/CLIENT_GENERATION.md](docs/CLIENT_GENERATION.md).

- An address seeded by an integer argument is derived in the generated Rust and Kotlin builders. With `seeds = [b"leaf", authority.address().as_array(), &shelf.to_le_bytes(), &serial.to_be_bytes()]` both asked the caller for the account. They now write each integer in the byte order the context wrote it, `&args.serial.to_be_bytes()[..]` in Rust and a `ByteBuffer` in that order in Kotlin, and the account leaves `<Instruction>Accounts`. Python, Go and C print the plan with the argument, its type and its byte order. TypeScript and Kit derived these from the address recipe already. An integer behind a type alias derives the same, as the entry above describes. The seed classifier now reads the borrowed spelling a context uses, `&round.to_le_bytes()`, so `hopper schema export --anchor-idl` writes a little-endian argument seed where it refused the program. A big-endian one is still refused. A seed that names something that is not an account of the instruction (`seeds = [b"stub", owner]` for an `owner: Address` argument) no longer makes a derived account: the Rust, Kotlin and TypeScript builders emitted `accounts.owner` for it and did not compile. `tests/borrowed_slices.rs` pins two such addresses, the program accepts those and refuses any other, and the wire script requires the same two from the Rust builder, the Kotlin builder and web3.js. The Solana CLI derives the same two. The Go client was read, not compiled. See [docs/CLIENT_GENERATION.md](docs/CLIENT_GENERATION.md).

- A vector argument's elements are typed in every generated client. `weights: HopperVec<u64, 8>` was `readonly bigint[]` in TypeScript and the element's encoded bytes everywhere else: `Vec<[u8; 8]>` in Rust, `List<ByteArray>` in Kotlin, `[][8]byte` in Go, a byte pointer in C and `list[bytes]` in Python. Each client now takes the type it gives a fixed argument of that kind: `Vec<u64>`, `List<ULong>`, `[]uint64`, `const uint64_t *`, `list[int]`. The same holds for the other integers, `bool`, `Address` and the wire integers, in `HopperVec`, `BoundedVec` and `BoundedSlice`. The Rust client decodes them too. Where a language has no type for the element it stays bytes: a 16-byte integer in Kotlin, Go and C, an address in Python. The element has to match the width the manifest declares. An element of the program's own type has no client type, so it stays bytes as before. A type alias does not hide the element. The bytes on the wire did not change. `scripts/test-borrowed-slice-clients.py` builds one call with seven such vectors in Rust, TypeScript, Python, C and Kotlin and requires from each the 128 bytes a handler in `tests/borrowed_slices.rs` accepts. The Go client's output was read, not compiled.

- The generated TypeScript SDK type-checks against web3.js 1.99.0 and takes its version 1 message. That release added a `MessageV1` of its own. `transactions.ts` took any message with `version === 1` for Kit's compiled one, so under `strict` it failed with 14 errors, and `profileMessage` refused a web3.js version 1 message with `Invalid v1 account or instruction header`. It now tells Kit's message by its shape. Nothing changes against 1.98.4. `scripts/test-typescript-sdk-types.cjs` type-checks a generated SDK and profiles one message of each kind.

- A seed that is a constant reaches every generated client as its bytes. With `pub const BEACON: &[u8] = b"beacon";` and `seeds = [BEACON, keeper]`, every client left the account for the caller to pass, and `schema export --anchor-idl` refused the program. A manifest carries a seed as it is written, and the name says nothing about the value. The manifest export runs the program's code, so it now reads the constant and writes its bytes into the address recipe. The TypeScript and Kit builders derive from the recipe. The Kotlin and Rust clients, the seed plans in the Python, Go and C clients and the Solana IDL projection get the bytes written into the seed text they read. A recipe is written for `seeds = [..]` with no `bump` and for `bump = <expr>` too, where only a bare `bump` had one, and for an associated token address given by bare account names. `hopper_schema::SeedPart` gains `Bytes` for seed text in hexadecimal (`0xff007f`), read with `seed_hex_bytes`. The manifest keeps the source spelling, so no interface commitment changes. [Client generation](docs/CLIENT_GENERATION.md)

- A refused account check can say which one it was. Built with the `check-logs` feature, every check `#[derive(Accounts)]` generates runs under a name the derive writes from the context, and a refusal logs it before the error returns: `Program log: Take.escrow failed: has_one = maker`. The name is the context, the field and the rule as the context spells it (`signer`, `mut`, `owner and layout`, `seeds`, `address`, `has_one = <field>`, `constraint #<n>`, the `token::`, `mint::` and `extensions::` rules). Each one is a constant that only the refusing branch of its check reads, so an instruction that passes pays nothing: the escrow's `make` is 6,969 compute units with the names and 6,972 without, the beacon's `interval` 124 and 125. The names add 3,872 bytes to the escrow (46,192 to 50,064) and 760 to the beacon (9,128 to 9,888), and a refusal costs about 115 compute units more, the log call. A program built without the feature is byte for byte the program it was before: the default escrow and beacon builds have the SHA-256 they had. Turn it on in `Cargo.toml` or for one build with `cargo build-sbf --features hopper/check-logs`. [The compiled test](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/bench/argument-forms/program/tests/check_logs.rs) reads the lines from the program's log.

- A program builds its own instructions in Rust. `#[program]` writes one function per handler into a module named `ix`, and `#[derive(Accounts)]` writes a `<Context>Keys` struct with one field for each account the caller names: `vault_program::ix::deposit(&id, DepositKeys { owner, vault }, 500)`. The account order, the signer and writable flags, the discriminator and the argument bytes all come from what the program declares, so a test cannot drift from the dispatcher it calls. A field with a derived address gets a finder that evaluates the context's own seed list, `DepositKeys::find_vault(&id, &owner)`, when the list names nothing but addresses, instruction arguments and constants. Program accounts are filled in, an optional account is an `Option<Address>`, a nested context takes its own keys and `with_remaining` adds the accounts a handler declares room for. The result is a `hopper::ix::Built<A, D>`, a plain value whose capacity is the handler's signature, so nothing allocates and the builders work without `std`. A handler that takes `&[u8]` or `&str` has the caller name the room, `ix::write::<64>(..)`, and returns a `Result`. `hopper_test::ToInstruction` turns a built instruction into a Solana `Instruction`, and `LiteSvmHarness::process_built` and `HopperSvm::process_built` run one. The builders are never called on chain: sixteen compiled programs kept their exact size with the builders generated. `#[program(builders = false)]` leaves the module out.

- A handler takes `&str`, `BoundedStr<'_, N>` and `Option<T>`. A string is a two-byte count and then UTF-8, borrowed from the instruction data. `BoundedStr<'_, 30>` refuses a longer string before the handler runs. `Option<T>` is one tag byte and then the value's bytes, present or not, so every argument after it stays at a fixed offset and the handler still tests its length once. A tag other than 0 or 1 is refused, and so is an absent value with a byte set under it, which leaves `None` one encoding. The last argument of a handler accounts for every byte that is left, so a string there costs one comparison where decoding it and testing for leftovers were two. Measured on sBPF v3 against the same handler decoding the bytes by hand ([`bench/argument-forms`](bench/argument-forms/README.md)): an 11-byte name costs 272 compute units as `&str`, 273 as `BoundedStr` and 267 by hand. `Some(u64)` costs 85 against 84, and `None` 89 against 86. Every generated client types an optional argument: `T | null` in TypeScript, web3.js and Kit, `T | None` in Python, `Option<T>` in Rust, `T?` in Kotlin and a pointer that may be nil in Go and C.

- The Kotlin, Go and C clients build every instruction. They refused one with a string or a vector and named three other languages to use. A string is now `String`, `string` and `const char *` with a length. A vector of bytes is `ByteArray`, `[]byte` and a pointer with a count. The bound is checked before anything is written, and Go and C also check that the string is UTF-8. Fields and arguments declared with Hopper's own types are typed in those clients too: `WireU64` is `ULong`, `uint64` and `uint64_t`, and `int` in Python, where Kotlin and Python handed back raw bytes. `Address` is `PublicKey`, `Pubkey` and `HopperPubkey`. A vector of bytes is `Vec<u8>` in Rust and `bytes` in Python, which also decodes a 128-bit field to the `int` it was annotated as. The Kotlin encoder for a key argument called `toByteArray()`, which sol4k does not have, so a program with one did not compile; it calls `bytes()`. [The wire script](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/scripts/test-borrowed-slice-clients.py) builds one fixture's instructions in Rust, TypeScript, Python, C and Kotlin and compares each with bytes written by hand, with the C header under `-Wall -Wextra -Werror` and the Kotlin client compiled against sol4k 0.7.0 and run on a JVM. It has a Go step for a machine with a Go compiler. [What each client takes](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/CLIENT_GENERATION.md#the-same-argument-in-every-client) is one table.

- A program calls another program's instruction with a string, a vector, an optional value or a trailing `&[u8]` through the typed call `declare_program!` generates: `journal::cpi::Title { book, name: "north" }.invoke()?`. These instructions had no call, and the builder they did get padded the argument to its longest, which the called program refuses. The call takes `&str`, `&[u8]`, `Option<T>` and, for a vector of wider elements, a slice of any `Pod` type of the element's size, so a `&[WireU64]` the caller already holds goes in as it is. A type of another size does not compile. The data is written into a buffer and what was written is sent. `invoke()` keeps the buffer on its own stack when the manifest bounds the data at 1,024 bytes or fewer. A `&str` can be 65,533 bytes and a trailing `&[u8]` has no bound, so those calls take a buffer of the caller's: `invoke_in(&mut scratch)`. A string or a vector past the manifest's bound is `InvalidInstructionData` before the call is made. `encode(&mut out)` writes the data without calling, and `<NAME>_DATA_LEN` is the longest it gets. Measured between two compiled programs in `bench/typed-calls`, the generated call costs 15 CU less than the same bytes written by hand for a bounded string (1,561 against 1,576) and 10 less for 64 trailing bytes (1,907 against 1,917).

- A handler's trailing `&[u8]` can be sent from every generated client. The manifest described it as a fixed argument of no bytes. So the TypeScript and Python builders threw on a slice that was not empty, the Rust, Go and C clients typed it as an array of no elements, and the Kotlin client copied it into an array too small for it. The manifest now says `"encoding": "rest"`, and each client takes bytes and appends them with no count: `Uint8Array`, `bytes`, `Vec<u8>`, `ByteArray`, `[]byte`, and a pointer with a length in C. The C builder tests that length against the buffer on its own, so a huge one cannot wrap the sum. `hopper compile` reads an older manifest's zero-size `&[u8]` as the same thing. A `&[u8]` that is not the last argument is a compile error, because nothing after it could decode. The contract harness, the footprint reader, the fuzz plan and the mutation contract read the new encoding. `hopper_sdk`'s `InstructionBuilder` writes the whole discriminator where it wrote one byte, and takes a string or a vector shorter than its bound. [The wire script](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/scripts/test-borrowed-slice-clients.py) builds an instruction that ends in a byte slice in Rust, TypeScript, Python, C and Kotlin and compares each with bytes written by hand. The C header passes `-pedantic` now, which the empty array did not.

- A `StateMut` field can change length. `resize_paid_by(new_len, payer)` on the held account takes the missing rent from the payer, grows the account and keeps the hold. Shrinking sends back the rent of the bytes dropped and nothing else the account holds. `resize` moves no lamports. `tail()`, `tail_mut()`, `tail_as::<T>()` and `tail_as_mut::<T>()` are the bytes after the layout, as bytes or as whole values of one type. `realloc = <expr>` is accepted on a `StateMut` field. It runs when the context binds, before the hold, with the instruction's arguments in scope: `realloc = Tally::space_for(room as usize)`. It was a compile error that sent you to `Account` and a second load. On [`bench/held-growth`](bench/held-growth/README.md), sBPF v3, a write that grows the account costs 1,531 compute units held against 1,599 with the account borrowed per access, and 122 against 153 when there is room. `realloc` on a `State` field, and next to `init` on a `StateMut` field, are compile errors that say what to declare.

- `realloc` with a wallet as `realloc_payer` works on a cluster. The rent was taken by writing the payer's lamports, which the runtime refuses for an account the program does not own, so the instruction failed with `ExternalAccountLamportSpend`. A payer the System program owns now pays through a System transfer, which needs the System program among the instruction's accounts. A payer the program owns is debited directly, as before.

- An account a context creates at an address with a keypair behind it is published as a signer. The System program requires that account's signature. The manifest row said it did not sign, so a generated client left the signature out. The manifest, the generated clients and the Rust builders now say the same thing. The embedded ABI hash of a program with such a context changes.

- `declare_program!` reads an Anchor IDL, so a Hopper program calls a program written with Anchor the way it calls a Hopper one: `hopper::declare_program!(gate, "idl/gate.json");` then `gate::cpi::QuotePrice { lane, amount, floor }.invoke()?`. Both IDL generations are read, the one with a `discriminator` on every instruction and the older one, whose discriminators are derived from the instruction names. Every argument gets a type and is written as Borsh writes it: integers, `bool` and keys as their bytes, a `string` as a `&str`, `bytes` and a `vec` as slices, an `option` as an `Option` that takes one byte when it is absent. The elements of a vector are any `Pod` type of the element's size, so a `&[WireU32]` or a slice of `#[hopper::pod]` structs goes in as it is. A struct argument is one argument for each field, a group of accounts is passed in place. Borsh sets no bound on a string or a vector, so a call with one builds its data in a buffer of the caller's through `invoke_in(&mut scratch)`, and `<NAME>_DATA_LEN` is what the data takes before the text and the elements. A call with only fixed-size values and options of them keeps the buffer itself. A type the call does not write, an enum whose variants carry values or a vector of strings, is a `hopper::cpi::Encoded`: the caller encodes that one argument and the call writes the discriminator and the rest. A returned value is read back with the same producer and length checks as any generated call. Every instruction, of a Hopper manifest too, gets a `<NAME>_DISCRIMINATOR` constant. `anchor_idl_sbf` runs a compiled caller against a program written with Anchor 1.2.0, through the IDL Anchor builds for it. `weigh(plate: String, loads: Vec<u32>, limit: Option<u32>)` costs 2,884 CU for the whole instruction through the generated call and 2,901 with the same bytes written by hand, 3,119 against 3,161 with six loads, and 2,300 against 2,279 when the plate and the loads are empty.

- `declare_program!` generates the accounts an Anchor IDL declares, each as a type laid over the account's data. `ExternalAccount<'info, bridge::accounts::Ledger>` in a context checks the owner, the discriminator and the length, and `view()` gives the account's own bytes under a borrow. The fields before the first string, vector or option are fields of a generated `LedgerFixed` struct of wire types, which the account type dereferences to: `ledger.fee.get()`. A field after that point is a method that walks to it and returns it in place: a `string` as a `&str`, `bytes` as a `&[u8]`, a `vec` of fixed-size values as a slice, an `option` as an `Option`, a struct that holds a string as one method for each of its fields. `rest()` returns every such field from one walk. A zero-copy account is laid out the way the IDL says the program keeps it, at C alignment with the padding named or packed. The IDL's structs of fixed size are generated in `types`, and a call that takes a vector of one accepts a slice of it. A value the macro does not take apart is a `hopper::cpi::Encoded`, and the new `hopper::interface::BorshReader` reads Borsh bytes in place for those. `ExternalOverlay` is the trait behind the generated types, and `ExternalAccount` now takes an unsized adapter. Both IDL generations are read. Against a program written with Anchor 1.2.0 reading its own accounts, four fixed fields of a 301-byte account cost 355 CU for the whole instruction against 3,395, the last field past every string and vector 474 against 3,301, all nineteen fields 3,134 against 5,455, and an 80-byte zero-copy account 739 against 1,299. The same four fields with offsets written by hand cost 325, which is 30 fewer than the generated type: it checks the account when it is bound and again at `view()`.

- `init` and `init_if_needed` work on a `StateMut` field. The context creates the account and then holds it, so the handler writes the first values in place: `ctx.accounts.treasury.threshold = threshold;` where it was `InitAccount` and `get_mut_after_init()`, a second load of an account the context had just created. The creation runs before anything is held, so a seed of the new account can read another account of the context even when that one is a `StateMut` field. `InitAccount` is still the type for an account the handler does not write. `State` with `init`, `manual` on a created `StateMut` field and `manual_lifecycle` on its context are compile errors that name what to declare.

- A context can take a stored seed as it is with `_`. `seeds = [MEMBER, treasury, _]` on a layout that stores its seeds accepts a member of that treasury whoever it was created for, and refuses a member of another treasury with `InvalidSeeds`. It replaces a handler line that compared `member.seeds()?.treasury` by hand. That the layout stores a seed at that place is checked when the program compiles. A hashed address, `seeds::program` and `init` need every seed and refuse `_` with a message that says so, and such a field gets no `sign_as_<field>`.

- Fewer instructions on paths every program takes. A `StateMut` field tests "writable" and "nothing borrows it" in one masked compare of the account record's first word, and its layout check no longer tests the borrow a second time (`AccountView::check_writable_unborrowed`, `check_loadable_unborrowed`). A handler whose arguments all have a fixed size tests the length of its data once, where it tested it after every argument, and refuses a wrong length through a cold function, which keeps the handler inlined into its dispatch arm. `checked_add_assign` and `checked_sub_assign` on the unsigned wire integers branch on one compare, where the carry was built as a value first (`hopper_native::arith::LeanAddSub`). A context that compares one address with what two of its accounts store reads the address fresh for each, which keeps its words off the stack. On the ten-instruction treasury fixture, sBPF v3, every instruction costs less and the binary went from 26,512 to 25,648 bytes: `create_proposal` 1,627 to 1,592 compute units, `add_member` 1,534 to 1,518, `execute_proposal` 275 to 264, `set_paused` 89 to 83. The SOL vault went from 9,288 to 9,168 bytes, its deposit from 1,267 to 1,259 and its withdrawal from 125 to 118.

- HopperSvm runs manifest-derived rejection and review probes from a successful fixture, preserves deterministic replay inputs and audits snapshot effects against selected write ranges. Host validation diagnostics record the generated role and original error; the SBF expansion remains unchanged. Compiled tests can enforce measured CU and ELF-size ceilings. Initialized append checks its exact byte grant.

- Generated Kit account fetchers verify ownership and layout identity, preserve missing accounts in batch reads, and decode through a view of the RPC bytes. Version 1 resource estimation measures both limits and simulates the final unsigned message after applying configurable margins.

- Native host hash wrappers compute real Keccak-256 and feature-enabled SHA-512 digests using streaming, dependency-free reference code. Known-answer tests cover segmented inputs and padding boundaries. On-chain builds still call the runtime syscalls; BLAKE3 remains a host stub.

- The Kit CLI target resolves canonical PDAs from local seeds and validated address recipes. Async builders handle forward dependencies, foreign programs and integer seeds, retain explicit addresses and signer objects, and snapshot arguments before derivation.

- The Kit target includes shared account decoders and layout assertions. Both TypeScript targets recognize named Hopper wire integers, booleans and addresses as their underlying primitive types; headered account assertions verify the discriminator and version as well as the fingerprint.

- Native and runtime account views can append initialized data with one memory write, avoiding zero-fill followed by copy. Growth checks enforce the invocation reserve and the maximum account size. HopperSvm can run ordered host instructions with snapshot rollback on returned errors. Account listing reads fixed sizes from current manifests without excluding accounts with variable-length tails.

- `hopper compile --emit kit` generates standalone Solana Kit 8 instruction builders from the same argument encoder as the legacy TypeScript SDK. It accepts native addresses and signers, keeps optional roles and remaining accounts, and builds, sizes and compares version 1 transaction plans with explicit resource limits. The legacy TypeScript output remains separate.

- Safe `resize_raw` initializes growth under direct account mapping instead of updating only the serialized length. Optional PDA contexts retain the validated bump and skip bump collection for absent accounts. HopperSvm shares backing account data and borrow state across repeated addresses, combining signer and writable privileges and rejecting conflicting fixture state. The feature-gate reporter tracks upcoming deeper CPI nesting, modular exponentiation, secp256r1 and optimized associated token account gates.

- An optional PDA reports its bump as `Option<u8>`. `ctx.bumps().<field>` is `Some(bump)` when the account is passed and `None` when it is not, where it used to be a `u8` derived from the seeds either way. An absent account runs no derivation and reads no bytes. Zero is a valid bump, so it could not stand for absence.

- A PDA whose seeds are byte-string literals and whose program is a constant is derived at compile time. Write `seeds::program = const { ID }` or `seeds::program = ::hopper::address!("..")` next to `bump`, and the check is one address comparison: 66 compute units against 443 on an unchecked account, 119 against 470 on a typed one, and 552 fewer bytes in a program that does nothing else. Without `seeds::program` the address still follows the executing program and is searched for at run time.

- A `#[composite]` context keeps the bumps its inner context validated. The inner seeds and any `bump = <expr>` are evaluated once, where the outer bind used to derive them a second time: 469 compute units against 829 for one nested canonical PDA.

- `Option<Account<'info, T>>` takes `seeds::stored`, and takes the implicit `seeds = [..]` form when the layout declares its seeds. Present, it is checked like the required form, after the owner and layout checks: 101 compute units against 273 for the hashed `bump = stored` path. Absent, nothing is read.

- Mutable roles that are optional, or that sit in different `#[composite]` groups, are checked for aliasing. A present `Option<..>` role marked `mut` cannot be the account of another mutable role, and a mutable role in one composite group cannot be the account of a mutable role in another group or in the outer context. Both were left out of the check before. The refusal is `ERR_ALIASED_MUTABLE_ACCOUNTS` (`Custom(0xB002)`), and `dup = other` still declares an intended alias. Whether an optional is absent is read only after a comparison fails, so a bind whose accounts are distinct pays one record comparison per pair.

- The alias comparison is left out where the compiler proves it cannot fire. Two mutable roles pinned to different addresses, by `::hopper::address!("..")` or by a PDA with literal seeds and a constant program, cannot be one account. Neither can two roles typed with different layouts, because each header check admits one discriminator, version and layout id. The compiler compares the evaluated addresses and layout identities, not their spelling, and the proof holds across `#[composite]` groups. On isolated binds a removed pair is worth 130 to 127 compute units and 184 bytes for a required and an optional role at fixed addresses, 125 to 123 and 40 bytes for two composite groups at fixed addresses, and 107 to 105 and 40 bytes for two typed roles of different layouts. One account passed for both roles is still refused, by the address or header check of the role it does not fit. A hand-written `LayoutContract` that keeps the default `validate_header` opts in with `const HEADER_IDENTITY: bool = true`.

- `cpi::forward` relays a run of the instruction's accounts to another
  program with the privileges they hold in the transaction, in one pass and
  without copying the bytes. It is the call a router leg, a multisig execute
  or a smart wallet makes. `cpi::forward_with_flags` chooses the privileges
  per account and takes signer seeds. Measured on sBPF v3, an eight-account
  leg costs 1,576 CU against 1,676 for the tightest Pinocchio relay, 2,736
  for a Pinocchio relay with fixed 48-entry arrays and 2,538 for `DynCpi`,
  and the router binary is 3,096 bytes against 4,608. The fixtures and the
  Pinocchio router are in `bench/route-legs`.
- `transfer_lamports` and the generated `close` ask the lamport gate once
  per account, and `close` borrows the account once where it borrowed it
  three times. A close is 10 compute units and 296 bytes lighter, measured
  on the SOL vault, and a direct lamport transfer makes two fewer gate
  tests. Nothing they check or refuse changed.
- Hopper programs for pina's SOL vault and multisig treasury cases are in
  `bench/framework-comparison/programs`, with the measurements next to the
  published rows in `BENCHMARKS.md`.
- `DynCpi` resolves an account once, when it is pushed. It keeps which
  account record each meta names and whether two writable metas name one
  account, so a call no longer searches addresses. An eight-account leg
  went from 3,494 to 2,554 compute units, a thirty-two-account leg from
  21,112 to 11,706, and the router from 5,672 to 4,752 bytes.
  `invoke_with_data` and `invoke_signed_with_data` send borrowed bytes
  over the accounts already pushed.
- `CpiPlan` declares the accounts of a call as a `const`, and every
  `#[derive(Accounts)]` context has a `CPI_SLOTS` constant that names
  them. `with_cpi_plan` on the bound context and `DynCpi::with_prepared`
  resolve the accounts once and invoke any number of times with
  different bytes. Privileges, borrows and the write policy are checked
  on every call. Preparing costs 166 compute units at eight accounts and
  saves about 90 a call after the first, and adds 1,064 bytes. The names
  cost nothing: a plan written with slot numbers is the same size and
  the same compute. The `_allow_aliases` forms are for a called program
  whose contract takes one writable account in two positions.
- `StateMut::receive_system_transfer` credits a held account through the
  System program without `lend_mut`. A System transfer cannot change the
  account's bytes, owner or length, so the layout is not checked again.
  A deposit into the benchmark SOL vault went from 1,317 to 1,267 compute
  units and the binary from 9,656 to 9,288 bytes, the smallest in the
  published vault table.
- Under `strict_writes` with `lamports(...)`, `system::Transfer` is tested
  against the lamport list alone, on both accounts. It can only move two
  balances, so it no longer asks for a whole-account data grant, which an
  instruction used to need on its vault just to accept SOL. What the
  policy promises is unchanged: no balance outside the list moves and no
  byte outside a declared range changes. Create, allocate, assign, the
  seeded transfer and every other writable CPI still need both, and host
  and compiled tests hold the exemption to that one instruction.
- `hopper_core::manifest::DescriptorGroup` checks an ordered set of
  account descriptors as one unit and gives the set one fingerprint and one
  loaded-data budget. `AccountDescriptor::expect_owned_by` gives a client an
  `AccountExpectation` that tests owner, size, discriminator and
  fingerprint before it decodes, and then the fetched account's own
  header: its version and layout id, or its exact size for a compact
  layout without a tail. `hopper_schema::codama::DescriptorGroupJson`
  writes a group as JSON.
- `init` and `init_if_needed` create the account when the context binds, before the handler runs, the way Anchor does. That holds for `#[program]` dispatch and for a hand-written call to `bind`. `ctx.init_<field>()` still compiles, does nothing and is deprecated, so the compiler points at every call to delete. `manual` on a field, or `manual_lifecycle` on the context, keeps the creation in the handler behind `ctx.init_<field>()`. `init_<field>_with(..)` writes the first values as before. Every `init` field refuses an account that already holds data with `AccountAlreadyInitialized` before its address is checked, and a context's `validate` hook runs after the creation. `hopper_init!` called by hand refuses such an account itself, as in 0.5. On the benchmark counters this costs nothing: the same compute units and the same or fewer bytes.
- A layout can be a plain struct. `#[account(seeds = [SEED, authority: Address])] pub struct Counter { pub count: u64 }` compiles: without a `#[repr(..)]` the state macro adds `#[repr(C)]`, `Clone` and `Copy`, and keeps `u16` to `u128`, `i16` to `i128` and `bool`, in fields and in stored seeds, as their alignment-1 wire types. The fingerprint and the manifest are the ones the written-out layout has. A struct that writes its own `#[repr(..)]` is taken as written.
- `seeds = [..]` with no `bump` on a typed account checks the address with what the layout keeps: the stored seeds are compared when it declares them, and the `#[bump]` byte is hashed with the seeds otherwise. `seeds::stored` and `bump = stored` still compile and mean the same. A layout that keeps neither is a compile error that names the field and says what to add, where it used to name a missing constant.
- `hopper::nostd_runtime!()` is the allocator that refuses allocations and the panic handler in one line, compiled for the chain target only. `#[program]` no longer leaves dead-code warnings in a host build. `hopper init` scaffolds the short forms, and `hopper lint` and `hopper solana check` read `nostd_runtime!()` as both markers.
- A handler argument written `_id` is the argument `id` in the manifest, in generated clients, and where it is matched with the context's `#[instruction(id: u64)]`, so a handler that only creates an account is `pub fn open(_ctx: Ctx<Open>, _id: u64) -> ProgramResult { Ok(()) }`. A program whose handlers already had arguments with a leading underscore publishes them without it.
- A layout can declare the seeds its address derives from, and an account of it then carries the proof of its own address. `#[account(version = 1, seeds = [SEED, authority: Address])]` names them. `name: Type` is a seed each account stores. `init` on a field that lists the seeds signs the creation with them and writes them and the bump under the same borrow as the header. A later field with `seeds = [..]` checks the owner and the layout fingerprint and compares the seeds it was given with the stored ones. No hash runs. The framework counter's update costs 181 compute units this way and 350 by hashing (Pina 0.25.1 is 346, Quasar 338), for 32 more bytes of account. Three things keep the comparison sound, and none of them is left to the handler. The stored seeds and the bump are not fields of the layout: they sit in a generated `<Layout>Seeds` block after its fields, read through `seeds()`, where no mutable borrow of the layout reaches, so assigning, copying or swapping state cannot change them. Creation requires the canonical bump, which costs nothing for a bump of 255 and one hash and one curve test for each higher bump otherwise; `any_bump` on the layout accepts any valid bump where one account per set of seeds is not needed, and is part of the layout's fingerprint. Every layout that declares seeds takes the reserved discriminator `0x5D`, which a compact layout cannot use or be loaded under, so no compact account can spell out a seeded header; the `legacy-disc-5d` feature hands the byte back to a program that already deployed a compact account with it, and turns layout seeds off for that program. And the stored bump is the last byte of the layout and never zero, so an account that was cut short and grew back reads zero there and is refused instead of being read as seeds of zeros; `resize` and `resize_raw` now zero what a shrink cuts off, so the bump cannot be cut away and brought back. The seed count, where each stored seed sits, and every constant written as a literal are compared with the layout's at compile time, and so is every constant on a field that writes `seeds::stored`; a named constant on a field that does not is compared by a check that folds away when it matches. Creating the layout without storing its seeds, adopting it with `zero`, calling `write_init_header` on it and naming another owner are compile errors; the generic `init_layout`, a migration from a layout with other seeds and a migration from an `any_bump` layout into one without it are refused at run time, and a migration between versions with the same seeds carries the block across and puts it back if the transform fails. The registry diff pairs rows that share the reserved discriminator by name and fingerprint, the Anchor IDL names a layout under it by its first twelve header bytes, and the CLI matches on the fingerprint. [Compiled tests](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/bench/framework-comparison/verifier/tests/seeded_counter_sbf.rs) run the refusals. New public items: `layout::{StoredSeeds, SeedPart, SEEDED_DISC, SEEDED_DISC_RESERVED, same_seeds, seeds_carry_over}`, `LayoutContract::{SEED_PARTS, SEED_BLOCK, SEEDS_ANY_BUMP}`, `AccountView::{stored_seeds, data_matches}`, `seeds()` on `Account`, `State` and `StateMut`, `pda::require_canonical_bump`, `ProgramManifestView::find_account_type`, and the `legacy-disc-5d` feature.
- `init` can be told the balance. `#[account(init, payer = payer, rent = <expr>)]` funds the new account with the caller's figure and reads no sysvar: 1,359 compute units for the counter's creation where the read costs 1,486. The runtime refuses a transaction that leaves a new account holding lamports below its rent-exempt minimum, so a low figure fails and a high one spends the payer's own lamports. A figure of zero is refused by the generated helper with `AccountNotRentExempt`, because the runtime drops an account with no lamports without an error. Plain `init` still reads the live Rent sysvar.
- Creation costs less in every program. A context that creates one account reads the Rent sysvar once and skips the per-instruction cache (`rent::minimum_balance_once`), every `init` field refuses an account that holds data when the context is validated and the creation the derive generates does not test it again, the header, stored seeds and bump share one length test and are written without a second borrow cycle, the created account's entry-time length is written down as zero without a read, the shortfall for an address that was sent lamports first is out of line (`rent::funding_shortfall`), and the System program's funding account goes into the create CPI without its entry-time length being recorded, since a create only debits it. The hashed framework counter creates in 1,477 compute units where it took 1,513, and its sBPF v3 build with the account table is 4,760 bytes where it was 5,544.
- A handler no longer states how many of its arguments its context takes. A context that declares `#[instruction(bump: u8)]` is handed the handler's leading arguments, checked by name, order and type when the program compiles. `ctx_args = K` still works and is needed only for a handler with more than twelve arguments or a context argument of a reference type.
- A seed that is just the name of an account in the context is that account's address. `seeds = [SEED, authority]` is `seeds = [SEED, authority.address().as_array()]`, in any seed list.
- Programs that read the Rent sysvar are about 600 bytes smaller. A rent threshold no cluster has stored is charged as `2.0` when it is below that and asks for a balance nothing meets when it is above, so a creation under it fails instead of underfunding. 0.5 rounded such a threshold up to a whole number of years. Rounding it to a power of two took 304 bytes of code in every program that creates an account, and 208 out of line. SIMD-0194 fixed the value at `1.0`, and `rent = <expr>` quotes the balance on a private cluster that holds another. The address check an `init` field falls back to for a signer goes through `create_program_address`, since that branch nearly always ends in a refusal. The seeded counter that takes any bump is 4,624 bytes where it was 5,272.
- `Program<'info, System>` checks the address and no longer reads the executable flag, which cannot be clear for a builtin (`ProgramId::BUILTIN`). Deployed programs keep both checks.
- The 0.6 code ran on devnet on December 3, 2026: 15 programs from one clean commit, 220 finalized transactions, 109 of them refusals the runs expected, every program dumped before and after and equal to its local ELF. The seven benchmark binaries cost what Mollusk measured (185 compute units to increment, 1,488 to create, 1,363 with the balance quoted), and the canonical row created for 1,508 for an authority whose canonical bump is 255. `scripts/test-framework-fixtures-devnet.py` now deploys all seven and refuses an ELF whose hash is not the one `results.json` recorded. `scripts/test-token-init-devnet.py` and `scripts/test-typed-calls-devnet.py` are new: token accounts and mints created by `init` under both token programs, and calls generated from a manifest with typed return values. [Evidence](audit/devnet-evidence-2026-12-03/README.md).
- The count-exact entrypoint of `profile = "tiny"` calls each instruction's helper directly, one compute unit less on every instruction after the first, and no longer tests for a null instruction-data pointer: on a runtime that does not pass one, its first read faults. Mainnet-beta, devnet and testnet pass it (SIMD-0321), as do Mollusk 0.15 and current test validators.
- The length an account had when the instruction started is recorded when something can change it: a resize, a close, or the account going into a CPI, in `hopper-native` and in `hopper-runtime`. The entrypoint no longer writes one word per account. The padding slot of the account record now holds the length plus one, and zero means not recorded, so a harness that builds `RuntimeAccount` records by hand sets `resize_delta: 0`.
- The account table is the default entry path. `simd-0449` is a default feature of `hopper`, `hopper-runtime` and `hopper-native`: every entrypoint takes its account slice from the pointer table the loader writes after the program id, in place, and walks no account record. On the framework counter's update that is 355 compute units where the walk takes 371, and the program is 680 bytes smaller. The table is serialized on mainnet-beta, devnet and testnet, by Mollusk 0.15 and by current test validators. A program cannot test for it, so on a runtime that passes `r2` and writes no table it fails; `account-walk` turns the walk back on and is correct everywhere.
- The framework-comparison verifier checks one more thing for every program it measures: the account `initialize` leaves holds at least its rent-exempt minimum. Two rows are new, the counter with its seeds declared on the account and the same counter told its balance.
- `init` and `init_if_needed` create token accounts, mints and associated token accounts from the constraints that describe them. A field with `token::mint` and `token::authority` becomes a token account, one with `mint::decimals` and `mint::authority` a mint, and one with `associated_token::mint` and `associated_token::authority` a wallet's associated token account. The context creates the account when it binds. The account is created under SPL Token unless the constraint names a program. The named program has to be SPL Token or Token-2022 and has to own the mint, and both are checked before any call. A Token-2022 account is sized by asking the token program, so a mint that requires account extensions gets an account that has them. `extensions::immutable_owner` adds the ImmutableOwner extension under Token-2022. Under SPL Token the instruction is accepted and stores nothing, so the holder can still be changed. Mint extensions whose constraint states their whole configuration are created with the mint. A derived address signs with the field's own seeds. `init_if_needed` compares an existing account with what creation would have left: an associated token address has its mint and holder checked. At every other address, including one derived from this program's seeds, a token account must also carry no delegate and no close authority, and under Token-2022 none of the MemoTransfer, CpiGuard or ConfidentialTransferAccount extensions. A mint must have the declared decimals, authorities and extensions, with no freeze authority unless one is declared. `init_if_needed` on a mint without `seeds`, a missing program field, `init` on a new address that neither signs nor has `seeds`, and `space` on such a field are compile errors. Token, mint, associated-token and extension constraints now take a sibling field's name as well as an address expression. The runtime gains `TokenAccountPlan` (`create`, `check`, `check_untouched`, `space`) and `MintConfig::check`, and the prelude gains `TokenId`, `Token2022Id`, `AssociatedTokenId` and `TokenPrograms`. Fourteen compiled tests create each kind of account against the SPL Token and associated token account programs mainnet runs, and against Token-2022 v7.0.0, v11.0.0 and the v11.1.0 that mainnet ran on December 1. They check that a program that is not a token program, a wrong mint or holder, a delegate and a close authority are refused. The Token-2022 extension refusals are unit tests in `hopper-runtime`. Creating a derived token account costs about 3,250 compute units for the whole instruction, and recognising an existing account at a signing address costs 261. [Fixture](bench/token-init/program/src/lib.rs) · [Tests](bench/framework-comparison/verifier/tests/token_init_sbf.rs)
- `declare_program!` generates a call for every instruction. `<module>::cpi::<Instruction>` is a struct of the instruction's accounts and arguments. `invoke_on(address, signers)` makes the CPI and returns what the manifest says the instruction returns, and `invoke()` and `invoke_signed(signers)` call the address given by the new `id = "<address>"` argument or by the manifest's `program_id`. A returned value is read only from the program that was called and only at exactly the declared length: nothing returned is `InvalidAccountData`, a value set by a program the callee called is `IncorrectProgramId`, a short one is `AccountDataTooSmall`, and a long one is `InvalidAccountData`. Native integers, `bool`, addresses and byte arrays come back as such. A struct the manifest only names is read into the type the caller binds, and a type of another size does not compile. With an address the module also has `ID` and `Id`, so a context can declare `Program<'info, desk::Id>`. An optional role that is left out, by passing the called program's own account, goes on the wire read-only. The runtime gains `read_return_le` and `read_return_bool`. Six compiled tests run a `#[program]` caller against a `#[program]` callee, including a held account lent through `lend` and `lend_mut`. One `u64` round trip costs 1,580 compute units. [Fixtures](bench/typed-calls) · [Tests](bench/framework-comparison/verifier/tests/typed_calls_sbf.rs)
- A handler states what it was measured to cost with `#[instruction(N, cu = <units>)]`, and the manifest row carries it as `cuEstimate`. A `#[program]` could not publish one before. Generated TypeScript and Rust clients for such an instruction export `<NAME>_CU_LIMIT` next to the existing `create<Name>InstructionWithBudget` / `<name>_ix_with_budget` builder, and `v1Limits` / `v1_limits`, which return the compute unit limit and loaded-accounts data size limit a version 1 transaction states in its header. Version 1 transactions are active on mainnet-beta, devnet and testnet. They ignore `ComputeBudget` instructions and treat a header limit that is left out as zero, so a client that only prepends `SetComputeUnitLimit` sends a transaction that fails. A program sees no difference between transaction versions. [What changes around the program](docs/SOLANA_NETWORK.md#version-1-transactions)
- A program with the `builtins` feature links as sBPF v3. The memory overrides declared `sol_memcmp_`, `sol_memcpy_` and `sol_memset_` as undefined symbols, which sBPF v3 does not allow, so the build failed at link with the default architecture of cargo-build-sbf 4.4. Under static syscalls they are now called through their dispatch keys. sBPF v0 to v2 builds are unchanged.
- Cluster state was read again on December 1. SIMD-0449 direct account pointers are active on mainnet-beta since slot 476,064,000, so a `simd-0449` build can target all three clusters, which is why it is now the default. The SHA-512 syscall is pending on mainnet-beta. The comments and feature notes that said otherwise are corrected. [Recorded feature accounts](audit/network-2026-12-01/README.md)
- Every `#[derive(Accounts)]` field that declares `seeds` and `bump` under the program gains `ctx.sign_as_<field>(..)`, so a PDA's seeds are written once. The accessor evaluates the declared seeds the way the address check does, appends the bump gathered at bind, and passes a one-element signer array to a closure. For a `StateMut` field the closure also gets the lent account and its state. `seeds::program` fields and optional fields get no accessor. `Signer::seeds()` returns the seeds a signer carries. The source-call report follows `lend`, `lend_mut` and `sign_as_<field>` closures, so a CPI written inside one is a call site of the handler with the lent account under its own role.
- A handler may return a value. `-> Result<T, ProgramError>` with `T` a native integer, `bool`, an address or any wire type publishes the `Ok` value as return data after the handler and its exit steps have run; `ProgramResult` handlers compile to what they did before. `InstructionDescriptor` gains `returns: Option<ArgDescriptor>`: the manifest prints `returns` with the type and byte size, the Anchor IDL projection prints the IDL type, the CLI keeps the key when it loads a manifest, and the TypeScript client gets a `decode<Instruction>Return` function. `#[outcome]` and `#[transition]` handlers stay `ProgramResult`. Off chain, a test build keeps the last published return data so `get_return_data()` can read it back.
- Declared errors reach the manifest. `#[hopper::error_code]` accepts `#[msg("..")]`, falls back to the variant's doc comment, and exposes `ERROR_DESCRIPTORS`. `hopper::program_manifest!` takes `errors = [..]`, `ProgramManifest` gains `errors`, the manifest JSON and the Anchor IDL projection print them (the projection printed an empty list before), the CLI loader reads them back, and the TypeScript client gets a `ProgramErrors` table and `describeError(code)`. A manifest with no listed error and no returning handler renders the same JSON as before. Code that builds `InstructionDescriptor` or `ProgramManifest` with a struct literal adds `returns: None` or `errors: &[]`.
- `State<'info, T>` and `StateMut<'info, T>` are two new account field types for `#[derive(Accounts)]`. The derive validates the account once and holds its data borrow until the handler returns, so the handler reads and writes fields directly: `ctx.accounts.counter.count.checked_add_assign(1)?`. `State` holds a shared borrow. `StateMut` holds the exclusive borrow and implies `mut`. While an account is held, every conflicting borrow of it is refused with `AccountBorrowFailed`, through any slot or remaining account that names it, and so are `close`, `resize` and migration. Two `StateMut` fields are therefore always two different accounts, and a second field over a held account fails at bind. A CPI may name a `State` account read-only. A `StateMut` account is lent to a CPI: `lend(|account, state| ..)` for one that names it read-only, which keeps the hold and cannot fail, and `lend_mut(|account| ..)` for one that names it writable, which releases the account, holds it again, and aborts the transaction if it came back borrowed, under another owner, or no longer loadable as `T`. `close = recipient` on a `StateMut` field closes the account after the handler returns `Ok`, through the new `Spec::close_held` that the dispatcher calls when `Spec::CLOSES_HELD` is true. The derive refuses, at compile time, the attributes that need the borrow released during the handler (`init`, `zero`, `realloc`, `sweep`, `migrate`, `dup`, segment and tail accessors, and `close` on a `State` field), and `#[receipt]` refuses a context with a `StateMut` field. `Account<'info, T>` is unchanged and remains the type for those cases. On the framework counter the update went from 382 to 373 compute units and the program from 7,496 to 7,392 bytes. `AccountView::load_prevalidated` and `load_mut_prevalidated` are the unsafe loads the derive binds these fields with. `hopper lint` reads `StateMut` as `mut`.
- The hello and counter programs under `bench/framework-comparison` are rewritten as Hopper's own and now do the same observable work as the programs they are read next to. The raw counter had been a line-for-line port of the reference Pinocchio program; it now uses the prefund-tolerant create and a one-hash PDA check. The framework counter logged nothing while every other program logged one line per instruction, which made its earlier rows about 100 compute units too low; it logs now. Measured on December 1 as sBPF v0: raw hello 109 CU and 1,264 bytes, framework hello 116 CU and 1,504 bytes, raw counter 1,507 CU to create and 357 to update in 6,104 bytes, framework counter 1,540 and 373 in 7,392 bytes, with its counter held as `StateMut`. The reference Pinocchio counter measures 1,490 and 1,720 in 6,520 bytes, and pina publishes 360 for Pina 0.23.0's update. The peer rows now quote pina's current table. [Measurements](BENCHMARKS.md)
- `#[account(init, payer = ..)]` no longer needs `space` when the account type is one fixed size, which every `#[hopper::state]` layout without a tail is. The field allocates the layout's length, and the manifest publishes the same number. A layout that ends in a tail has no single size: leaving `space` off there is a compile error that says to state it. The size comes from the new `hopper_runtime::layout::FixedSpace` trait.
- `hopper lint` now reads `#[derive(Accounts)]` contexts and contexts declared inside a module. It read neither before, so most programs were not being checked. It reports two things about signers: an instruction that can write an account and that nobody signs, and a signer whose signature is required and then compared with nothing. A `/// PERMISSIONLESS:` line on the context or a `/// CHECK:` line on the field records that the design is intended. `hopper build` prints the lint's warnings after a successful SBF build without failing it, and `--no-lint` skips them. [Self-audit](docs/SELF_AUDIT.md#source-lints)
- The count-exact entrypoint (`#[program(profile = "tiny")]`) tests an instruction's account count once. Each arm names the fewest accounts its instruction can run with as well as the most. A shorter list is refused with `NotEnoughAccountKeys` before any account is walked, and the binder does not test the count again. Each instruction's helper builds its own `Context`, so the parts an instruction never uses cost it nothing, and a program with one instruction folds the helper into the entrypoint. A hand-written `hopper_exact_entrypoint!` now writes `(disc, floor, bound, helper)`, and the helper is an `unsafe fn(&Address, &[AccountView], &[u8]) -> u64`.
- `#[derive(Accounts)]` checks each account's role once. `bind()` builds `Signer`, `Program`, `Interface` and `SystemAccount` from what the validator has already established, and `init`, `realloc` and `close` reuse the writable test their `mut` made. The layout check and the stored-bump read take no borrow guard, through the new `AccountView::check_loadable` and `AccountView::data_byte`.
- CPI wrappers no longer test the invoke syscall's return value. `sol_invoke_signed_c` returns only after the callee succeeded, because a failed callee ends the transaction inside the loader. The test and its error decoder were unreachable in every program that makes a CPI.
- `hopper::cpi` exports `invoke_borrow_checked` and `invoke_signed_borrow_checked`, which the runtime crate already had.
- A build for the upstream `bpfel-unknown-none` target stops with a compile error. Hopper selects on-chain code with `target_os = "solana"`, and that target would have taken the host arms, where a CPI only validates.
- `hopper feature-gate` reports SIMD-0312 (`CreateAccountAllowPrefund`), the System instruction `init` uses.
- `hopper feature-gate` reports a key held by an account the Feature program does not own as `unowned` and still prints the rest of the report. On November 30 mainnet-beta held the SIMD-0500 key as a funded System account, which made the whole mainnet report fail. [Recorded feature accounts](audit/network-2026-11-30/README.md)
- `lazy_entrypoint!` reads the loader's instruction-data pointer (SIMD-0321) in every build. The pointer is active on mainnet-beta, devnet and testnet, and a loader that passes none gets the earlier walk over the account records. This changes the entrypoint to two arguments and no longer needs the `simd-0321` feature, which now only selects the eager `fast_entrypoint!` path. On the dispatch fixture the entrypoint costs 123 CU whether 1 or 64 accounts are supplied, where the November 27 default cost 136 to 703. [Fixture, toolchain and hashes](audit/lazy-dispatch-2026-11-30/README.md)

- A handler can check a change across instructions without writing a scratch account. `fold_account_writes` evaluates known writer effects. `AccountObservation<T>` checks a signed starting value and later compares a live projection of the same account, including after opaque CPIs. [Guide](docs/INSTRUCTION_INTROSPECTION.md#compare-an-account-across-instructions)

- Rust programs can import a verified transaction result with `declare_program!(issuer, "interfaces/issuer.json", facts { RULE });`. The manifest supplies the borrowed body fields, named roles and transitive checks. A consumer can use that contract in its own declaration. [Guide and example](docs/INSTRUCTION_INTROSPECTION.md#import-a-verified-result-from-another-program)

- An instruction can require two verified inputs with `derived_from_both`. When two executions of one review contract must approve the same signed instruction, `reviewed_together` authenticates their common origin once and lends it to the handler. The generated TypeScript client enforces the same index relationship before signing. The release example includes policy and entry creation and a finalized devnet comparison. [Programs and signed results](audit/quorum-facts-2026-11-29/README.md)

- A consumer can borrow the original signed statement through a chain of independent programs with `DerivedAccountFact::with_chain`. Generated TypeScript clients resolve the declared parent indices in a final unsigned draft with `linkAccountFacts`. [Release registry example](examples/hopper-release-registry/README.md)
- Generated TypeScript account and event decoders now accept field names such as `package` and `view` without conflicting with strict-mode bindings or decoder locals.

- An independently deployed consumer can borrow a fixed-layout assertion from an earlier top-level instruction with `sysvar::AccountFact`. It checks that the issuer's sources stayed protected through the current outer instruction. Generated TypeScript clients locate matching assertions with `findAccountFact`. [Developer guide](docs/INSTRUCTION_INTROSPECTION.md#use-a-verified-value-across-programs)
- Account facts can distinguish state dependencies from account identities and follow a parent index in a policy's signed instruction. Exporting the contract in `program_manifest!` gives wallet clients the same roles and parent bindings. [Compose an SPL approval and a policy decision](examples/hopper-derived-facts/README.md)

- Ordered rows can revisit any admitted account through `RemainingAccounts::visit_rows`. Indexed layouts and the generated TypeScript client share a first-use page table. A second example uses the same visitor to check cumulative debits against classic SPL accounts. [Programs and receipts](audit/account-streams-2026-11-29/README.md)

- Indexed layouts can visit an ordered slice of borrowed rows through a shared or mutable page. Each callback receives the original logical ID. The TypeScript client plans runs from logical IDs and can decode each slot back to its ID. [Worked example and validator receipts](audit/indexed-page-runs-2026-11-29/README.md)

- A typed instruction can accept an `Address` in its original encoding or through an existing transaction key. The generated TypeScript SDK fits an unsigned draft to the caller's byte budget and recovers the original instruction for inspection. [Rust and TypeScript example](examples/hopper-record-quote/README.md#pack-addresses-across-a-transaction)

- Record bindings can use a decoded `Address` as their namespace with `arg(shop)[item]`. The generated TypeScript client derives the pages and can recover the namespace from signed instructions. This changes the ABI of handlers that opt in. [Matched consumer deployments](audit/address-namespace-2026-11-29/README.md)

- The layout planner can minimize the longest ordered chain of conflicting transactions. Generated TypeScript clients expose `scheduleTransactions` for compiled messages and report the account linking each step on a longest chain. [Ledger comparison and public message replay](audit/bubblegum-workload-2026-11-29/README.md)

- Typed handlers can borrow shared and mutable records across indexed layouts using `#[records]`. The generated TypeScript client merges access modes per page. The instruction inspector exposes the individual record's mode and the supplied page privilege. [Order quote](examples/hopper-record-quote/README.md)

- In the source workspace, `#[records_mut]` binds named logical records to simultaneous mutable Rust references. The TypeScript client derives distinct writable pages in first-use order. [Ledger example](examples/hopper-record-ledger/README.md)

- A typed handler can declare one checked state change with `#[transition]`. For indexed fields the generated program verifies the page and updates the named record. The TypeScript builder takes the namespace and logical ID and derives the writable account. [Inventory program, devnet costs and lock replay](examples/hopper-indexed-inventory/README.md)
- Generated TypeScript instruction builders reject out-of-range integer inputs before encoding. Signed 128-bit scalars now round-trip in little-endian field decoders and instruction encoders.
- Instruction builders for TypeScript, Rust, Python, Kotlin, Go and C now write the complete instruction discriminator for the argument formats each supports. Rust decoders check every prefix byte. Manifest-derived IDL and Codama JSON include `discriminatorBytes` alongside the legacy numeric tag.

- Typed handlers can declare `#[outcome]` on account fields. The program checks the caller's exact credit, debit, or final value. Generated TypeScript describes the field and the instruction operand. [Smoke example](examples/hopper-smoke/README.md#caller-specified-field-outcomes)

- Generated TypeScript clients can compare caller-approved transaction alternatives against the same on-chain outcome checks and return the simulated message for signing. Optional account builders can generate the permitted omissions. [Escrow client example](examples/hopper-escrow/README.md#compare-settlements-that-pay-the-agreed-amount)

- Indexed states can resolve an ID returned by a CPI within a signed set of logical records and a bounded list of page accounts. The generated TypeScript client plans the writable pages. The runtime can read an exact typed return from the expected producer. [Assignment example and finalized transactions](examples/hopper-runtime-choice/README.md)
- `hopper-topology call-footprint` checks ordered account bindings for cross-program calls against their manifests. `hook-inputs` reports whether SPL transfer-hook key recipes read the transfer amount or account data. [Topology tools](crates/hopper-topology/README.md) · [Token-2022 transfer hooks](crates/hopper-spl/hopper-token-2022/README.md)

- Experimental `once_namespace!` generates a program for unordered, single-use nonces. Loom can choose a page placement from a workload trace and resolve a nonce to its canonical page. [Example](examples/hopper-once/README.md)

- Experimental `serial_namespace!` generates a standalone allocator that enforces one cap across independently writable ranges. A signed refill moves unused serials into a spent account. [Public devnet evidence](examples/hopper-ticket-ranges/README.md#public-devnet)

- Generated `remove_*` tail setters validate the target vector, retain the first matching encoded span, and compact the following live bytes in one move.
- Generated `push_unique_*` setters reuse the checked vector position and length for insertion. Address lists are searched in place. Skipping a preceding generic vector validates its elements without constructing the capacity-sized collection.
- One-shot `hopper build` now exits with status 1 when SBF package selection fails, so CI can detect a missing or unknown package.
- Compact accounts with a leading bounded string and a final raw field generate
  a paired setter. It uses final capacity and preserves intervening fields.
  Single-field replacement also checks the old payload extent and length arithmetic.
- Bound accounts and generated typed accessors validate the current layout on each
  fresh borrow. A handler can keep one guard across related field updates.
  A same-length layout migration invalidates the previous typed interpretation.
- `scripts/bench-framework-comparison.py` passes `--arch v0` explicitly for
  the rows pina's table measures; cargo-build-sbf 4.4.0 defaults to sBPF v3,
  so a row that left the choice to the builder would have changed meaning
  with the toolchain. The local comparison uses 4.4.0 (platform
  tools v1.57): the rebuilt Pinocchio reference moved by a few bytes and one
  compute unit with it, the raw hello world stays at 1,456 bytes
  against hand-written Pinocchio's 3,160 built the same way, and the
  sBPF v3 rows, now the builder's default, are the ones that shrank.

- Preserve scalar, array, owned-vector and string metadata through Rust aliases.
  Reject variable-stride instruction vectors and manifest-size truncation.
- Validate bounded instruction strings as UTF-8 before account binding, including
  through aliases. Keep large execution archives in the repository instead of
  distributing them with the framework crate.
- Add Python bounded instruction encoders with exact byte-width and UTF-8
  capacity checks. C, Go and Kotlin builders explicitly refuse these unsupported
  encodings before producing data.
- Add `TailCodec::FIXED_ENCODED_LEN`, defaulting to unknown, for exact-width
  element declarations. Account-tail decoding remains available for variable codecs.

- Add `BoundedSlice<'a, T, N>` with capacity and recursive representation checks,
  exact/prefix parsing, and zero-copy generated handler admission.
- Preserve bounded wire metadata through aliases; reject oversized manifest
  footprints at compile time.
- Generate variable-length Rust instruction codecs with checked decoding and
  fallible builders. Sequence elements are explicit fixed-width wire bytes.
  Regenerate bounded-argument clients and handle the new `Result` return types.
- Add a no-allocator Solana batch fixture, compiled VM checks, generated client
  execution tests, and a source-bound devnet runner.

- Epoch helpers saturate normal-epoch arithmetic and handle a zero epoch
  length without division by zero. Boundary vectors execute through the
  function lab; this does not mask an inconsistent cluster schedule.
- Generated raw-context entrypoints now resolve the default account-capacity
  constant through the framework's private runtime export. This fixes SBF
  compilation of the counter and external-oracle examples.
- Raw and tagged receipts use the shared native logging boundary, fixing SBF
  v3 linking while preserving their data segments. The function lab checks
  their binary logs, including empty payloads.
- A deployable function lab checks safe runtime boundaries against known-answer
  vectors, live sysvars and complete account state. It covers hash slice counts,
  memory operations, wire arithmetic, return data, enabled crypto syscalls and
  duplicate-account borrow tracking. Inactive cluster features are explicit gaps.
- Runtime SHA-256, Keccak-256 and BLAKE3 delegate to the native hash boundary,
  replacing the runtime-only 16-slice limit with the shared 20,000-slice limit.
  Practical memory and compute limits still apply. Host SHA-256 now computes
  the native implementation's real digest; other host hash stubs remain stubs.
- Modular exponentiation documents its little-endian operands and rejects
  oversized operands, invalid moduli and mismatched output before the syscall.
  SIMD-0529 was absent on public devnet on October 7; it is not claimed as live.

- `#[hopper::args]` generates a checked decoder for borrowed `&MyArgs` program
  parameters. Fixed layouts compose with scalars, other borrowed layouts, and
  an explicit byte tail; representation validation precedes account binding.
  Typed-handler manifests retain the layout's wire size through type aliases.
- Generated TypeScript instruction builders reject incorrect lengths for fixed
  byte-array and opaque-layout arguments instead of silently zero-padding short
  inputs or allowing a long input to overlap the next argument.
- The borrowed-argument Solana fixture exercises manual and generated dispatch
  against the same state transition. The devnet runner can select either path,
  and its source snapshot now includes Markdown and workflow/configuration
  inputs through the shared quality-gate inventory.

- Quality-gate receipts include Markdown inputs. Documentation compiled by
  `include_str!` can no longer change without invalidating the recorded gate;
  both the recorder and verifier detect edits, additions, and removals.

- Audit schema 2 binds required quality gates to execution receipts, validates
  their command/date/result/log, and detects changes to the complete recorded
  Rust, configuration, script, and workflow source inventory. Schema 1 remains
  readable. `scripts/record-quality-gate.py` records checks without a shell.
- The evidence verifier includes new untracked bundles, so a new archive
  cannot silently escape local verification before it is staged.
- API release planning distinguishes an actual registry 404 from network,
  rate-limit, server, or malformed-response failures. An unavailable registry
  now fails the plan instead of reporting published crates as unpublished.

- Checked borrowed argument parsing validates actual field types through
  aliases, arrays, nested layouts, enums, and present optional payloads.
  `Pod::validate_value` provides the shared representation hook; hand-written
  marker implementations retain their default acceptance of every value.
- `#[hopper::args]` adds `parse_exact_checked`, `parse_with_tail_checked` (with
  `tail`), and `validate_values`. Existing raw overlays and prefix parsing keep
  their length policy. Invalid nested representations now fail checked parsing.
- Unknown, malformed, and duplicate argument macro options are compile errors.
  See [borrowed arguments](docs/BORROWED_ARGUMENTS.md) for the API and boundaries.

- A compiled SBF fixture exercises checked arguments through account writes,
  including malformed input, authorization failures, and overflow. The devnet
  runner verifies deployment hashes, return-data provenance, and refused-write
  invariants against a recorded working-source snapshot.
- `hopper audit-check` rejects missing required evidence or gates, duplicate
  or blank identifiers, and empty gate commands. Only passed, fresh gates count
  as current. Dates require bounded `YYYY-MM-DD` values, avoiding overflow from
  oversized years.

## 0.5.0 - 2026-10-01

[Release validation](docs/RELEASE_0_5_VALIDATION.md) records the final token-lab
run, source lineage, and publication status.

- Token batches now reject repeated writable roles within an inner instruction,
  including self-transfers, while allowing account reuse across instructions.
  Failed custom encoders leave the existing batch unchanged.
- Transfer-hook lists select the Execute discriminator and respect TLV value
  boundaries. Reserved entry kinds and invalid seed shapes return errors;
  failed resolution leaves its output unchanged. Account-data seed resolution
  still requires application code.
- `hopper_runtime::pda::try_find_program_address` exposes allocation-free,
  fallible canonical PDA search as `Result<(Address, u8), ProgramError>`.
  Hook resolution uses it instead of a panicking search.
- The token lab includes batched self-transfer refusals and caller-supplied
  hook-list probes, with independent SDK/CLI checks for valid derived addresses.

### Breaking

hopper-native and hopper-runtime move to 0.5.0, along with
every published crate whose public signatures name their types. The macro
crates also move to 0.5 because their expansions target those runtime APIs;
a signature inventory alone cannot establish expansion compatibility.
grillo-manifest, grillo-verifier, and hopper-topology move to 0.1.1;
hopper-builtins remains 0.4.0.
`python scripts/api-lock.py --against-published` reports the signature-based
minimum versions. [docs/MIGRATION_0_5.md](docs/MIGRATION_0_5.md)
has a before and after for each change.

- `AccountView::layout_id` returns `Option<[u8; 8]>`, was
  `Option<&[u8; 8]>` (hopper-native and hopper-runtime). The old reference
  pointed into account data with no borrow tracking. Compare with
  `Some(ID)` instead of `Some(&ID)`.
- `DataFingerprint::capture` returns `Result<DataFingerprint,
  ProgramError>` and fails with `AccountBorrowFailed` while the data is
  exclusively borrowed. Add `?`.
- `hopper_native::hash::MAX_HASH_SEGMENTS` is 20,000, was 16. It is the
  runtime's real limit now. An array sized with it would be 320 KB; size
  arrays by your own count.
- `token::MintProgram` and `token_mint::MintProgram` are aliases of
  `token::TokenProgram`, which has the same two variants. Code that names
  a variant or calls a method compiles unchanged. A glob import of the
  variants (`use MintProgram::*`) or a trait implemented for both names
  does not.
- `token_mint::MintExtension` has seven variants 0.4.5 did not
  (`DefaultAccountState`, `InterestBearing`, `ScaledUiAmount`, `Pausable`,
  `GroupPointer`, `GroupMemberPointer`, `PermissionedBurn`), which breaks
  an exhaustive `match` on it. It is `#[non_exhaustive]` from 0.5, so the
  next extension is not a break: match with a wildcard arm.
- `FieldRef::as_address` returns a reference that lives as long as the
  bytes the view was made over, not as long as the view. Existing callers
  compile unchanged.
- The helpers named in `hopper_exact_entrypoint!` arms return the entry's
  `u64` code (`SUCCESS` or `ProgramError::into`), not a `ProgramResult`, so
  the dispatch is the entrypoint's last call. `#[program(profile = "tiny")]`
  generates them; only a hand-written invocation of the macro needs its
  helpers wrapped (`match handler(ctx, data) { Ok(()) => SUCCESS, Err(e) =>
  e.into() }`). An arm may also carry an `if <const>` guard now.

### Added

- **`init_compact_mut`.** `AccountView::init_compact_mut::<T>()` and the
  generated `T::init_compact_mut(account)` stamp a compact account's
  discriminator, zero its body, and hand back the typed body, in one borrow.
  `init_compact` followed by `load_compact_mut` did the same work with two
  borrows, two write-gate checks, and two length tests: 18 CU against 37 on
  the framework-comparison counter's create.
- **Lower-level programs.** [The raw API guide](docs/FROM_PINOCCHIO.md)
  explains native entrypoints, accounts, PDA checks, and validation responsibilities.
- **Every confidential-transfer instruction, run against the Token-2022
  mainnet runs.** `examples/hopper-confidential-lab` puts each of the
  fifteen builders behind an instruction, and its tests drive the whole
  flow through them under Mollusk with the ZK ElGamal proof program and
  real proofs, made off chain with `solana-zk-sdk` and
  `spl-token-confidential-transfer-proof-generation`. Token-2022 is
  `program@v11.0.0` as dumped from mainnet-beta on 2026-09-29 (a pinned
  fixture; the test checks its SHA-256): configure with the proof in a
  context-state account and by instruction offset, configure from an
  ElGamal registry with Token-2022 growing the account at the payer's
  cost, approve, deposit, apply, withdraw, transfer with three proofs
  (the recipient and the auditor decrypt the amount), transfer with a fee
  with five (the withheld fee decrypts under the withdraw authority's
  key), the four credit toggles, and empty with a zero-ciphertext proof.
  Replayed proofs and a registry for another owner are refused. Devnet's
  `program@v11.1.0` passes the same tests. The ZK ElGamal proof program
  verifies proofs on mainnet-beta, testnet, and devnet (checked by
  simulation on 2026-09-29), so the flow is not confined to a local SVM:
  `examples/hopper-confidential-lab/runner` runs it on a public cluster
  with proofs made off chain. On devnet (`2vHnFzA1...`, 2026-09-29, 60
  finalized transactions against Token-2022 `program@v11.1.0`) every step
  landed and decrypted as expected: the transfer cost 17,134 CU, the
  transfer with a fee 46,974, and the proofs 2,600 (pubkey validity) to
  368,000 (u256 range). The u128 and u256 range proofs do not fit in a
  transaction next to the compute-budget instruction a verification needs;
  the runner writes them to an SPL Record account and verifies them from
  there. Mollusk's bundled Token-2022 (v7.0.0) cannot run the flow; its
  ciphertext operations are compiled out.
- **SlotHashes by slot.** `sysvar::slot_hash(slot)` and
  `slot_hash_lookup(slot)` find a slot's hash with partial reads of the
  20 KB sysvar: one read of 16 entries for a recent slot, then a window
  placed by interpolation. The answer says why there is no hash
  (`Skipped`, `TooOld`, `Ahead`) and how many reads it took. Two reads
  cover most lookups; the worst case measured over a 512-entry sysvar with
  skipped slots is four. One read costs 535 CU for the whole instruction
  in the runtime lab. On devnet (`FzojENn2...`, 2026-09-29) every returned
  hash equalled the live sysvar's entry: 529 CU one slot back, 988 CU
  three hundred back.
- **A heap that can use a requested heap frame.** The default allocator
  allocates forward from above Hopper's scratch region, grows the last
  block in place, and takes the heap size it may use:
  `default_allocator!(heap = 256 * 1024)`. `hopper::heap::{used, mark,
  release_to}` read and rewind it. A vector grown to 200 KiB one KiB at a
  time occupies exactly 200 KiB; a loop that allocates 8 KiB a hundred
  times runs through a 12 KiB heap with a checkpoint (14,419 CU).
  `hopper tx send --heap-frame <bytes>` adds the `RequestHeapFrame`
  instruction. On devnet a 200 KiB allocation with the frame cost 2,109 CU
  and failed without it; the whole frame above the scratch region (241,656
  bytes) cost 2,400 CU, and one byte more was refused by the allocator
  (`Custom(6800)`).
- **Panics that say where.** The `panic-location` feature makes the panic
  handler report `file:line:column` through `sol_panic_`, and
  `panic-message` logs the message. Without them a panic aborts silently
  (90 CU in the runtime lab; 559 CU with both). On devnet the reporting
  build failed with `SBF program Panicked in
  examples\hopper-runtime-lab\src\lib.rs at 168:9`.
- **PDAs in plain unit tests.** `find_program_address`,
  `create_program_address`, `verify_program_address`, and the bump helpers
  run on the host with the same answers as the cluster: the curve check is
  a const Ed25519 decompression in Rust, checked against `solana-pubkey`.
  `find_program_address_const` derives an address at compile time.
- **`examples/hopper-runtime-lab`**: the allocator, the panic handler, and
  the SlotHashes lookup under Mollusk, each measured.
- **`hopper_interface!` names the layout it reads**:
  `pub struct VaultView as Vault` fingerprints the view as `Vault`, and
  `ORIGIN` holds that name. The rule every earlier release accepted is
  unchanged.
- **A public API lock.** `scripts/api-lock.py` writes the signature of
  every public item of every published crate to `audit/api/`, CI fails
  when it is stale, and `--against-published` names the version each crate
  needs, following breaks through the crates that expose them. It reports
  the `layout_id` and `capture` changes, which cargo-semver-checks 0.50
  passes.
- **The unsafe map follows calls and gates coverage.** A site no test
  calls by name records the tested function a call chain reaches it
  through, or that it only compiles for the VM; code inside an exported
  macro is attributed to the macro. `--verify` now also fails on a site
  without its own reasoning and on a host site no test reaches. All 61
  such sites got tests: `crates/hopper-native/tests/projection_and_lenses.rs`,
  `nonce_state.rs`, `crates/hopper-core/tests/checks_and_views.rs`,
  `crates/hopper-runtime/src/unsafe_site_tests.rs`,
  `crates/hopper-solana/tests/readers.rs`, `tests/unverified_loads.rs`.
- `hopper_native::project::HOPPER_HEADER_LEN`, `Debug` for `Ref` and
  `RefMut`, and `SegmentRegistryMut::data_region_offset`.

- **Value rules on layout fields.** `#[check(rule)]` on a field of a
  `#[hopper::state]` struct (or the fixed body of a `#[hopper::account]`)
  declares what the stored value must satisfy: a boolean expression over
  `value`, the field's native value, that may read other fields through
  `self` (`#[check(value >= 1 && value <= 10)]`,
  `#[check(value <= self.cap.get(), error = PoolError::OverCap)]`). The
  layout gets `check_rules()`, a `try_set_<field>` per ruled field that
  refuses a bad value and leaves the field unchanged, and an
  `impl hopper_runtime::layout::FieldRules`. `#[derive(Accounts)]` checks
  the stored values of every existing account it binds, through a probe
  that resolves to nothing for a layout without rules; fields being created
  or migrated are left out, and `#[account(skip_rules)]` opts a repair
  instruction out. Every rule is published in `FIELD_RULES` as
  `hopper_schema::FieldRule`: the rule as written and the inclusive integer
  bounds its comparisons with literals decide, so
  `FieldRule::change_to` can tell a tightened rule from a widened one
  between two releases (`RuleChange`). A rule no value satisfies
  (`value >= 10 && value < 10`) is a compile error.
- **Native accessors, opt-in.** `#[hopper::state(accessors)]` generates
  `fn total(&self) -> u64` and `fn set_total(&mut self, u64)` for every
  wire scalar field (`WireU16` to `WireI128`, `WireBool`); the getters are
  `const`. A field with a `#[check]` rule gets the getter and
  `try_set_<field>` only. Opt-in because the methods take the fields'
  names.
- **Seed lists are checked at compile time.** `seeds = [..]` in
  `#[derive(Accounts)]` refuses a seed whose length the expression decides
  and that is longer than 32 bytes (byte-string and string literals, byte
  arrays, `[0u8; N]` with a literal `N`, behind `&`, `.as_bytes()`,
  `.as_ref()`, or `[..]`), and a list that leaves no room for the bump
  (more than 15 seeds). Both fail every derivation at run time with
  `MaxSeedLengthExceeded`; the error is now at the seed.
- **Token-metadata and token-group instructions**
  (`hopper_runtime::token_metadata_ix`,
  `hopper_token_2022::metadata_instructions`): `InitializeTokenMetadata`,
  `UpdateMetadataField` (name, symbol, URI, or a key), `RemoveMetadataKey`,
  `UpdateMetadataAuthority`, `EmitTokenMetadata`, `InitializeTokenGroup`,
  `UpdateTokenGroupMaxSize`, `UpdateTokenGroupAuthority`,
  `InitializeTokenGroupMember`. They target Token-2022 from `invoke()` and
  any program that implements the interface from `invoke_on_program`. The
  Borsh payload is encoded on the stack (512 bytes at most; a longer
  instruction is refused before the CPI), and the discriminators are tested
  against the SHA-256 of the interface's hash inputs. On devnet
  (`4MWp9iQM…`, 2026-09-28, 49 transactions) the deployed Token-2022
  accepted both interfaces: the metadata entry equalled the expected bytes
  after every step, `Emit` returned the stored entry, and the group counted
  its member.
- **Confidential-transfer instructions**
  (`hopper_runtime::token_confidential_ix`,
  `hopper_token_2022::confidential_instructions`): the fifteen
  sub-instructions of Token-2022 instruction 27, from
  `InitializeConfidentialTransferMint` to `ConfidentialTransferWithFee` and
  `ConfigureConfidentialAccountWithRegistry`. Ciphertexts and ElGamal keys
  are byte arrays the caller supplies; each proof is a `ProofLocation`
  (an instruction offset or a context-state account), and the builder
  lays the accounts out as the processor reads them: the Instructions
  sysvar once if any proof is by offset, the context-state accounts in
  proof order, the authority, the multisig signers. A proof by offset
  without the sysvar account is refused before the CPI. Checked against
  the `spl-token-2022-interface` constructors for all 32 mixes of proof
  locations, with and without a multisig.
- **The upgrade gate reads value rules.** `hopper::program_manifest!`
  exports every listed layout's `#[check]` rules under the manifest's
  `fieldRules` key (`hopper_schema::LayoutRules`,
  `codama::ManifestJsonWithRules`; the key is left out when no layout has
  a rule, so other programs export the same bytes as before).
  `grillo authority-diff` compares them between two releases: a removed
  rule (`field_rule_removed`) or a looser bound (`field_rule_widened`) is a
  widening and fails the gate like a dropped signer; a tighter or added
  rule is reported as narrowed with a note that accounts whose stored
  value breaks it stop binding; a rule with a condition beyond its literal
  bounds that was rewritten needs review. `FieldRule::exact` says whether
  a rule's bounds are the whole rule, so two rules are ordered only when
  that is sound.
- **An audit map of Hopper's own `unsafe` code.** `scripts/audit-map.py`
  writes `audit/unsafe-map.json` and `audit/UNSAFE_MAP.md`: every `unsafe`
  block, function, impl, and trait outside test code (857 sites), each
  with its enclosing function, the justification written next to it and
  its class (written for the site, shared with a neighbour, or the
  boilerplate sentence), the tests that call the enclosing function by
  name, and a SHA-256 of its code, plus the sixty sites to read first.
  `--verify` fails when the committed map is stale. The review ledger
  (`--sign`, `--check`) records who read which site at which hash and
  exits 2 when a signed site has changed since. See
  [docs/SELF_AUDIT.md](docs/SELF_AUDIT.md).
- **A citation gate for the unsafe inventory.**
  `scripts/check-doc-citations.py` checks every file, test, and proof
  harness that `docs/UNSAFE_INVARIANTS.md` cites against the source tree.
- **Direct tests for the raw accessors.**
  `crates/hopper-native/tests/unsafe_accessors.rs` exercises
  `new_unchecked`, `owner`, `assign`, `borrow_unchecked(_mut)`,
  `segment_ref_unchecked`, `segment_mut_unchecked`, `raw_ref`, `raw_mut`,
  `resize_unchecked`, and `close_unchecked` under their stated contracts
  and against the checked API each one bypasses;
  `tests/mem_primitives.rs` covers `memcpy`, `memmove`, `memset`, and
  `memcmp`.
- **`pda::create_with_seed` and `pda::verify_address_with_seed`**, the
  address the System Program's `*WithSeed` instructions derive
  (`sha256(base, seed, owner)`), with the runtime's refusals: a seed over
  32 bytes, an owner that ends with the PDA marker. One `sol_sha256` on
  chain; checked against `Pubkey::create_with_seed`.
- **A devnet runner for the tail lab**
  (`scripts/test-tail-lab-devnet.py`): every account the program writes is
  compared byte for byte with a model of the tail, and every refusal is
  asserted with the account unchanged. On devnet (`2dihUAuN…`, 2026-09-28,
  15 transactions) the in-place `add_reviewer` cost 628 CU, the figure
  Mollusk measured, and a tag outside the layout's rule was refused with
  `Custom(6702)` on a write and at creation.
- **Unit enums in layouts and arguments.** `#[hopper::unit_enum]`
  implements `hopper_runtime::UnitEnum` for a fieldless enum (forcing
  `#[repr(u8)]` and generating the byte mapping from the variants), and
  `EnumByte<E>` stores it in one alignment-1 byte that is `Pod`:
  `get()` refuses a byte that names no variant, `set`, `is`, and `==`
  against a variant do what they say. It works as a `#[hopper::state]` or
  `#[hopper::pod]` field, in `#[hopper::args]` (validated by
  `parse_checked`), and as a `#[program]` handler argument (one byte on
  the wire, refused with `InvalidInstructionData` when unknown).
  `OptionByte<T>` is `Pod` whenever `T` is, so an optional value can be a
  layout field as well as an argument.
- **Diagnostics that name the fix.** `Pod` and `Zeroable` carry
  `#[diagnostic::on_unimplemented]`: a `bool`, `u64`, `char`, reference,
  or enum field in a layout now fails with "cannot be overlaid on account
  bytes" and a note listing the wire type to use (`WireBool`, `WireU64`,
  `EnumByte<E>`, `OptionByte<T>`, `Address`), in place of rustc's list of
  unrelated implementors.
- **In-place tail setters.** The account-level and wrapper setters of a
  `#[hopper::dynamic_account]` / bounded `#[hopper::account]` (`set_<field>`
  for strings and raw tails, `push_<item>`, `push_unique_<item>`,
  `remove_<item>` for vectors) edit one field where it lies: locate it by
  walking the earlier fields borrowed, move the bytes after it by the
  length difference in one `copy_within`, write the field, fix the tail's
  length prefix (`hopper_runtime::replace_tail_field`). Nothing else in the
  tail is decoded or re-encoded, and a raw final `TailStr` / `TailBytes`
  rides along with the suffix, so the setters now exist on accounts with a
  raw tail too. The `tail_editor` (decode all, edit, `commit`) is unchanged
  for callers that change several fields at once. Measured on the tail lab
  under Mollusk: `add_reviewer` (push one address behind a 160-byte body)
  1,504 to 628 CU, `rewrite_note` (label and body) 1,147 to 1,016 CU, the
  ELF 24,328 to 23,784 bytes.
- **`init` stores the bump it signed with.** A seeded `#[account(init,
  seeds = [..], bump)]` field whose layout marks a `#[bump]` field now has
  that byte written by `hopper_init!` under the same borrow that writes
  the header (`hopper_init!(.., signers = .., bump = Some(b))`), through
  `hopper_runtime::layout::StoredBump`, which `#[hopper::state]` implements
  for every marked layout; a layout without the marker resolves to a no-op
  probe with no bound on the type and no cost. A handler no longer writes
  the bump itself, a stored bump written by Hopper's `init` is the proven
  one by construction, and `bump = stored` verifies the PDA with one hash
  on every later load. The framework-comparison counter's `initialize`
  drops its own bump and count writes on the strength of that: 1,544 to
  1,517 CU, and the macro counter ELF 8,696 to 8,352 bytes (the sBPFv3 row
  7,696 to 7,352), Anchor's 8,696 now beaten by 344 bytes. On devnet
  (`Ax5Ntu8G…`, 2026-09-28) `initialize` cost 1,517 CU, the account showed
  the bump `init` wrote, and `increment` verified the PDA from it at 348.
- **`hopper-test` frames and fixtures.** `LiteSvmHarness::frames()` parses
  the captured logs into the CPI frame tree (`Frame`: program, depth,
  consumed and own compute units, success or failure text, the frame's own
  log lines, children), so a test can assert "one token-program invocation
  for the whole batch" or attribute cost per frame. `hopper_test::fixtures`
  builds base mints, token accounts, wallets, and the associated token
  address for either token program without the token crates.
- **The whole SPL Token instruction set, on both token programs.**
  `hopper_runtime::token` (and `hopper::token`) gains `InitializeMint`,
  `InitializeMultisig`, `InitializeMultisig2`, `InitializeImmutableOwner`,
  `GetAccountDataSize`, `AmountToUiAmount`, `UiAmountToAmount`,
  `WithdrawExcessLamports`, and `UnwrapLamports` next to the transfer,
  mint, burn, approve, close, freeze, authority, and account initializers
  it already had. Every builder now has `invoke_on(TokenProgram, ..)` for an
  explicit program and `invoke_for_owner(..)` for whichever of SPL Token
  and Token-2022 owns its first account (one 32-byte compare; any other
  owner is refused before the CPI), next to the `invoke`, `invoke_signed`,
  and multisig forms that keep targeting SPL Token. The query builders read
  their answer back from the return data (`GetAccountDataSize::query`,
  `UiAmountToAmount::query`, `AmountToUiAmount::query`), checking that the
  token program set it.
- **`TokenBatch`**, the p-token `Batch` instruction (255): a const-generic,
  stack-resident collector that any token builder is pushed into through
  the same `TokenInstruction::emit` its `invoke()` uses, then sent as one
  CPI. Two `TransferChecked`s in a batch are one token-program invocation
  on chain. The push refuses an overflow of either buffer and leaves the
  batch unchanged.
- **Every Token-2022-only instruction** in `hopper_runtime::token_2022_ix`
  (re-exported as `hopper::token_2022::extension_instructions`):
  `CreateNativeMint`, `InitializeNonTransferableMint`, `Reallocate`, and
  the transfer fee (initialize, transfer checked with fee, withdraw
  withheld from mint and from accounts, harvest, set fee), default account
  state (initialize, update), memo transfer and CPI guard (enable,
  disable), interest bearing (initialize, update rate), permanent
  delegate, transfer hook, metadata pointer, group pointer and group
  member pointer (initialize, update), scaled UI amount (initialize,
  update multiplier), pausable (initialize, pause, resume), permissioned
  burn (initialize, burn, burn checked), and mint close authority
  builders, thirty-five in all, each with direct, PDA-signed, and multisig
  entry points. `MintPlan` initializes seven more fixed-size extensions
  (default account state, interest bearing, scaled UI amount, pausable,
  group pointer, group member pointer, permissioned burn), thirteen in
  total, with the canonical allocation for each, and refuses at plan time
  the one combination the program refuses (interest bearing with scaled UI
  amount, `Custom(51)` on chain).
- **Differential tests against the canonical constructors.** The bytes and
  the account metas (order, writable, signer, multisig signers appended)
  of every builder above, captured through `emit`, equal what
  `spl-token-2022-interface` 3.1.1 builds for the same inputs, on top of
  the golden-byte tests each encoder keeps.
- **`examples/hopper-token-lab`** and `scripts/test-token-lab-devnet.py`:
  one instruction per builder family, driven against SPL Token and
  Token-2022 on devnet with byte-level checks of every touched account and
  a receipt that records which cases the live programs accepted. On
  2026-09-28 (`417akw6B…`, commit `244b72c`, 42 finalized transactions)
  both programs accepted `Batch` (two `TransferChecked`s as one CPI: 2,472
  and 5,575 CU for the instruction), SPL Token accepted `UnwrapLamports`,
  all eight plannable extensions were accepted alone and seven together,
  and the interest-bearing plus scaled-UI pair was the one refusal.
- **`hopper_runtime::rent::live_rent`**, the Rent sysvar read once per
  invocation. The first call reads the sysvar and stores the rate, the
  threshold bits, and the burn percent in the reserved heap scratch
  (`hopper_native::RENT_CACHE_HEAP_OFFSET`, above the gate store and the
  touch log, which now assert that they end below it); every later call in
  the same invocation is one load and a branch. `minimum_balance_live`, and
  so every `init`, `init_if_needed`, realloc top-up, rent-exemption check,
  and token mint plan, goes through it: an instruction that reads rent twice
  pays for one syscall (110 CU) instead of two.
- **`hopper_native::arith`**: `checked_mul_u64`, `saturating_mul_u64` (moved
  from `sysvar`, still re-exported there), and the `LeanMul` trait, all
  deciding 64-bit overflow with 32-bit halves so that no program links the
  344-byte `__multi3` helper for them. `WireU64::checked_mul`, the `LeU64`
  form, and `checked_mul_assign` on every ABI integer use them.
- **`hopper::hash::sha512`** behind the `sha512-syscall` cargo feature (off
  by default): the `sol_sha512` syscall (SIMD-0512, feature gate
  `s512oDwgx8hjMnaQjXfqqrZroVj4HvC6TkN3iSSWXCh`), active on devnet and
  testnet and absent on mainnet-beta on 2026-09-27. A program that
  references the symbol fails to load where the gate is inactive, which is
  why it is a feature and not a default.
- **`hopper_native::sysvar::get_sysvar_prefix_at`**, a `sol_get_sysvar` read
  that reports a read past the sysvar's end as `Ok(false)` instead of an
  error, so a length word and a first entry can be read in one call.
- **`hopper_runtime::ERR_TOO_MANY_ACCOUNTS`** (`Custom(0xB001)`), the
  count-exact entrypoint's refusal of a transaction that passes more
  accounts than the matched instruction's bound (see Fixed).
- **A compute and size ratchet on the comparison bench.**
  `scripts/bench-framework-comparison.py` now compares every Hopper row
  with the `results.json` committed at HEAD and exits non-zero when any
  CU column or the ELF size grew, printing each regression;
  `--allow-regression` publishes such a change deliberately.

### Changed

- **Lower raw-entrypoint costs in the dated fixtures.** Against the
  previous Hopper commit: the substrate hello world went from 116 to 111 CU
  and 1,656 to 1,456 bytes; the substrate counter from 1,595 to 1,514 CU on
  create and 1,742 to 1,722 on increment, and 6,792 to 6,608 bytes;
  the macro counter 1,517 to 1,471 and 348 to 325 CU; the macro hello 137 to
  127 CU. The macro counter grew from 8,352 to 8,744 bytes and the macro
  hello from 1,768 to 1,824, mostly the unrolled account walk. On devnet
  (round twelve, 2026-09-30) the four fixtures, deployed fresh from commit
  `f6333ae`, were charged exactly these compute units in eight transactions
  with every account checked byte for byte
  ([evidence](audit/devnet-evidence-2026-09-30/framework-fixtures-round12)).
  What changed:
  - **The account walk.** Every scanning entrypoint walks the records with a
    pointer instead of a base and an offset, and the first four slots are
    straight-line code behind compile-time guards: one compare per account,
    no slot counter. A duplicate marker leaves the unrolled prefix for the
    one shared loop, so that path is in the binary once.
  - **Records past the bound are crossed, not checked.** A duplicate marker
    in the skip-only tail that names a later slot no longer traps. No view is
    made from those records, so nothing can alias, and a walk with no side
    effects lets the compiler drop it from a program that never reads its
    instruction data. Markers in the materialized range trap exactly as
    before, and the Kani harnesses for the tail now prove it stays in bounds
    for every marker value.
  - **CPI accounts.** `CpiAccount::from` copies the three flag bytes as one
    word instead of turning each into a `bool`, a branch apiece on SBF. A
    failed invoke's return code is mapped in a cold function.
  - **Builders invoke through a leaner tier.** The System and token
    builders check what soundness needs, that no account in the instruction
    is borrowed, plus the lamport gate when a write policy is installed, and
    leave signer and writable privileges to the runtime, which refuses an
    escalation before the callee runs. The token builders also keep the
    refusal of one account in two writable roles: SPL Token accepts a
    transfer from an account to itself and moves nothing, so a program that
    credits a deposit after one would credit tokens it never received. The
    System Program handles one account named twice, so its builders leave
    that to it. A builder handed a read-only account now fails in the runtime
    instead of with Hopper's `Immutable`. A multisig authority's trailing
    signers still take the fully checked path, and
    `hopper::cpi::invoke_signed` keeps every check. On the escrow example
    against canonical SPL Token (Mollusk), make went from 7,266 to 6,868 CU,
    take from 7,614 to 6,926 (9,118 to 8,163 with a donation), and cancel
    from 4,986 to 4,568, with every refusal unchanged; the program grew from
    40,848 to 42,264 bytes. On devnet (round twelve, the same 33-transaction
    runner as round eight) take cost 7,836 CU where round eight's cost 8,707,
    cancel 3,586 where it cost 4,122, and the two makes 6,868 and 6,213 where
    they cost 7,455 and 7,127, every account state and refusal exact
    ([evidence](audit/devnet-evidence-2026-09-30/escrow-round12)).
  - **Rent and PDAs.** `Rent::get` and `create_program_address` write into
    uninitialized memory instead of zeroing a buffer the syscall overwrites.
    The rent threshold's two real values are tested inline; the rounding path
    for any other value is out of line.
  - **Compact accounts** test their length once on the accepted path; the
    too-small and invalid errors are worked out in a cold path, in the old
    order.
  - **The count-exact entrypoint** (`profile = "tiny"`) reads the
    discriminator once (the walk stores into the input region, so a second
    read was a second load), folds the reserved event-sink arm away when no
    context uses `event_cpi`, and calls a per-instruction helper that returns
    the entry code, so the dispatch is its last call.
- **Token builders encode once, through `TokenInstruction::emit`.** Each
  builder's bytes and metas are produced by one `emit` impl that writes
  into a `TokenSink`: the CPI (with the program chosen by the caller) or a
  `TokenBatch`. The public `invoke*` methods are unchanged and still
  target SPL Token. `token_mint::MintProgram` is now an alias of
  `token::TokenProgram` (`Legacy`, `Token2022`); existing
  `MintProgram::Token2022` code compiles as before, and
  `hopper_solana::interface::TokenProgramKind` converts both ways.
- **Trailing optional accounts may be omitted.** A context whose last
  fields are `Option<W>` no longer demands them: `bind` and `validate`
  require `REQUIRED_ACCOUNT_COUNT` (the declared count minus the trailing
  optional run), and a slot that is not passed at all binds `None` exactly
  like the program-id filler. An instruction can therefore append an
  optional account in a later release without breaking older clients; an optional followed by a
  required field stays demanded, since a missing middle slot would shift
  every later binding. `ACCOUNT_COUNT` is unchanged (it still bounds the
  count-exact entrypoint), and the check descriptions say when a slot may
  be absent.
- **Sysvar reads go through `sol_get_sysvar`.** `Clock::get`, `Rent::get`,
  and `EpochSchedule::get` read the sysvar's account image through the
  generic syscall (110 CU for any image under 2,500 bytes) instead of the
  dedicated getters (100 plus the struct size: 140, 124, and 140). Clock's
  image is its repr(C) layout and is read in place; Rent's 17-byte image is
  the struct's prefix; EpochSchedule's 33-byte image is decoded around its
  padded bool. `slot_hashes_latest` and `stake_history_latest` read the
  length word and the first entry in one call instead of two (110 CU
  instead of 220) and fall back to a count read only for an empty list.
  Measured on the framework-comparison counter against a same-day capture
  of the previous tree: substrate `initialize` 1,606 to 1,595 CU, macro
  `initialize` 1,549 to 1,542 (one Rent read; the cache costs a few
  instructions on a single read and saves 110 on each further one), macro
  `increment` 349 to 348, macro hello 138 to 137 CU and 1,792 to 1,768
  bytes. The counter ELFs grew by 80 (substrate) and 256 (macro) bytes for
  the cache, the surplus refusal, and the generic read's argument setup.
- **Hash wrappers.** `sha256`, `keccak256`, and `blake3` write into an
  uninitialized output buffer and no longer branch on a result code the
  syscalls never return nonzero (they return zero or abort the
  transaction). `MAX_HASH_SEGMENTS` is the runtime's `sha256_max_slices`
  (20,000), not 16; the old cap was documented as the runtime limit and was
  not. Off-chain, `sha256` computes the real digest with the const
  implementation; keccak and blake3 still return zeros off-chain and say so.

### Fixed

- **Evidence bundles verify from a clone.** The `SHA256SUMS` of 27 evidence
  bundles did not match what a clone received: git converted their line
  endings, and a `*.log` ignore rule had kept 203 transaction logs out of
  the repository. `.gitattributes` now stores the bundles byte for byte, the
  logs are committed, and `scripts/verify-evidence.py`, a CI step, checks all
  48 bundles (2,881 files). Fifteen early bundles listed program dumps they
  never archived; the script names those 44 files, whose hashes remain in
  the bundles and whose programs can be dumped again from devnet.
- **`project_hopper` and `project_hopper_mut` read inside the header.**
  They projected at offset 10 while the Hopper header is 16 bytes, so the
  first six bytes of `T` were the layout id and reserved bytes. They read
  at `HOPPER_HEADER_LEN` now; the docs that said "10-byte header" are
  corrected.
- **A segment registry entry could point at the header.** `segment_data`,
  `segment_data_mut`, and the overlays checked that a segment ended inside
  the account, not that it started after the entry table. An entry aimed
  at the table handed out the lock flags of every segment as writable
  data. An entry below the data region is refused with
  `InvalidAccountData`.
- **`hopper_interface!` could not do what its docs showed.** The layout
  name is part of the fingerprint, so the documented `VaultView` never
  matched `Vault`. The new `as` form fixes it without changing the old
  rule's fingerprint.
- **`mint_authority` and `mint_freeze_authority` took any nonzero option
  tag as present.** The token program writes 0 or 1 and refuses anything
  else; so do the readers.
- **`lens::read_field_pod` promised a run-time alignment check it did not
  make.** The check is a compile-time assertion now, so a hand-written
  `Pod` impl with alignment above 1 fails to build.
- **`crypto::curve_validate_point` answered `false` for every point off
  chain.** It computes the Edwards answer on the host now.
- **The unsafe map could differ between two runs** of the script on the
  same tree; the reachability walk is ordered.
- **RUSTSEC-2026-0285** in rustls 0.23.43 (through the RPC client the CLI
  uses): updated to 0.23.45.
- **The unsafe inventory cited tests that did not exist.** Seventeen
  citations in `docs/UNSAFE_INVARIANTS.md` named test files and functions
  that were never in the tree, and three rows described behaviour the code
  does not have (`close_unchecked` moves no lamports and writes no
  sentinel; `raw_ref` and `raw_mut` are bounds checked and borrow tracked;
  `memcmp` returns an `Ordering`). The rows now state what the code does
  and cite tests that exist, the missing tests are written, and the
  citation gate keeps it that way.
- **Safe readers looked at account bytes underneath an exclusive borrow.**
  `AccountView::layout_id` returned a reference into the account's data
  with no borrow tracking, so safe code could hold it across a
  `try_borrow_mut` of the same bytes. `disc`, `version`, the by-value
  lenses (`lens::read_u8`, `read_le_u16`, `read_le_u32`, `read_le_u64`),
  and `DataFingerprint::capture` read the bytes without consulting the
  borrow state. Now `layout_id` returns `Option<[u8; 8]>` by value, `disc`
  and `version` return 0 while the data is exclusively borrowed (zero is
  never a valid discriminator, so every comparison fails closed), the
  lenses return `AccountBorrowFailed`, and `DataFingerprint::capture`
  returns a `Result` and reads under a shared borrow. None of these is on
  the typed load path, which validates the header through the borrowed
  slice. Breaking for callers of `layout_id` and `capture`.
- **`check_account_fast` reached through `AccountView`'s layout.** It
  reinterpreted `&AccountView` as a pointer to a pointer to find the
  header. It now calls `AccountView::header_word`, a documented accessor,
  and `hopper-core/src/check/fast.rs` contains no `unsafe`.
- **167 safety comments said nothing.** Each `unsafe` site that carried
  the sentence "part of Hopper's reviewed zero-copy/backend boundary" now
  states the check, contract, or layout fact that makes it sound.
- **Unsafe impls with no safety argument.** Forty-four `unsafe impl` sites
  (the primitive `Pod`, `Zeroable`, `ValuePod`, and `Projectable` impls,
  the zero-copy seals, and the impls the layout macros generate) had a
  comment with no reasoning or no comment. Each now states why the
  contract holds. `Projectable`'s built-in impls say what was implicit:
  alignment is checked by `project` at run time, not promised by the
  trait.
- **Guides named functions that do not exist.** `load_versioned`,
  `tail_slab_mut`, `init_tail_slab`, `account_size_for_slab`,
  `HopperDynCpi`, `try_borrow_mut_data`, and the schema flag names are
  corrected to the real ones (`load_compatible`, `tail_slab_init`,
  `space_for_tail_slab`, `DynCpi`, `try_borrow_mut`, `FLAG_*`), and three
  dependency snippets that pinned 0.3.x now name 0.4.0.
- **`msg!` could hand the log syscall invalid UTF-8.** A formatted message
  longer than the 256-byte buffer was cut at a byte count, which can fall
  inside a multi-byte character; the macro then built the `&str` unchecked,
  and `sol_log_` refuses bytes that are not UTF-8 and fails the
  transaction. `StackWriter` now cuts at the last whole character that
  fits, accepts nothing after a cut (so a later argument cannot be appended
  behind a dropped tail), reports `truncated()`, and owns the one unchecked
  conversion in `as_str()`; the macros no longer contain `unsafe`. Both
  copies (`hopper_native`, `hopper_runtime`) are fixed.
- **`hint::likely` and `hint::unlikely` told the optimizer nothing.** They
  were identity functions. They now route the unexpected arm through a
  `#[cold]` empty function (`hint::cold_path`), the stable spelling of a
  branch weight, and are `const`.
- **`hopper-memo` compiled seventeen CPI bodies**, one per signer count.
  It now makes one bounded call (`invoke_signed_with_bounds`). The 16-signer
  bound is what fits in one 4 KiB SBF frame.
- **`#[hopper::args]` with an `OptionByte<T>` field did not compile.** The
  generated `validate_tags` referred to a binding that only exists in
  `parse`; it now validates through `self`, and an `EnumByte<E>` field is
  validated the same way.
- **One account in two mutable roles was accepted.** A context with two
  undeclared `mut` fields (`from` and `to`, an offer and its vault) bound
  when a transaction passed the same account for both; the segment borrow
  registry refuses borrows that overlap in time, not a handler's
  sequential writes through two roles, so the writes landed on one
  account. `#[derive(Accounts)]` now emits `Context::require_distinct_slots`
  for every pair of mutable slots as the first validation statement and
  refuses an alias with `ERR_ALIASED_MUTABLE_ACCOUNTS` (`Custom(0xB002)`).
  On chain the loader serializes a repeated account once and marks later
  slots as duplicates, so the check is one pointer compare per pair and
  reads no address bytes. A pair declared with `dup = other` (whose own
  check requires the alias) and optional slots are left out. Measured on the framework-comparison macro
  counter, whose `initialize` has one pair (the payer and the new
  account): 1,542 to 1,544 CU and 8,584 to 8,696 bytes; `increment`, with
  one mutable slot, is unchanged at 348.
- **The count-exact entrypoint accepted surplus accounts.** `profile =
  "tiny"` clamped the walk to the arm's bound and ran, so a handler with
  `#[remaining_accounts(max = N)]` given N + k accounts processed the first
  N as if that were the whole batch. The entrypoint now compares the
  loader's account count with the bound before the walk and refuses with
  `ERR_TOO_MANY_ACCOUNTS`. The scanning profiles ignore extra accounts.
- **`cu_trace!` and `cu_measure!` were silent in downstream programs.**
  Their bodies were wrapped in `#[cfg(feature = "cu-trace")]`, which an
  exported macro evaluates against the calling crate, so a program that
  enabled `hopper/cu-trace` got nothing (and an `unexpected_cfgs` warning).
  They now branch on `hopper_native::budget::CU_TRACE_ENABLED`, a constant
  that folds away when the feature is off. The `hopper_accounts!` DSL's
  `context_schema` had the same shape with `explain` and is now emitted by
  a helper macro in `hopper-core`, where that feature lives.
- **`#[hopper::error_code]` accepted codes inside the framework's refusal
  pages.** A user code in `0xB000..=0xEFFF` (`0xB000` entry, `0xC000 | i`
  context acquisition, `0xD000 | i` write policy, `0xE000` compute budget)
  was indistinguishable from a framework refusal; the macro now rejects it
  at expansion time with the ranges named.
- **A CPI event larger than the emit buffer failed at every emit.**
  `hopper_emit_cpi!` now proves `size_of::<E>() <= MAX_EVENT_PAYLOAD` at
  compile time through `cpi_event::assert_event_fits`.
- **`cargo build-sbf` frame overflows went unnoticed.** The builder prints
  `overflows the maximum allowed frame space`, keeps the artifact, and
  exits 0; a frame past 4,096 bytes is undefined behavior on chain.
  `hopper build` and `scripts/bench-framework-comparison.py` now fail on
  that line and print it.

## Native 0.4.4 / runtime 0.4.5 - 2026-09-27

- Correct processed-sibling syscall result handling and exact-length reads;
  missing instructions no longer fabricate a zero-filled result.
- Add caller-owned data/account buffers with explicit capacity errors, account
  identities and instruction signer/writable flags, without heap allocation.
- Verify all 11 scenarios on SBF v0/v3 and finalized devnet, including two
  expected capacity refusals. The published old readers reproduce four failures.
- Clarify sibling scope and signature-payload responsibilities in API docs,
  READMEs and the website. Native 0.4.3/runtime 0.4.4 introduced the implementation;
  the final documentation patches produce byte-identical tested SBF binaries.
- Refresh September 27 cluster observations and keep review scope and source
  pins separate from product claims. Framework/CLI remain 0.4.0.

## Runtime 0.4.3 / Solana integration 0.4.1 - 2026-09-26

- Add `TokenTransferSnapshot` for exact source debits and explicit minimum
  recipient credits, with bound account identity and post-CPI base-state checks.
- Correct reordered/deduplicated host System transfers and mutable-guard pointer
  provenance. Regressions pass Miri; 34 finalized devnet transactions exercise
  token outcomes, fees and transaction rollback.

## Native/runtime 0.4.2 - 2026-09-26

- Keep native account borrows alive through mapped and segment guards; expose
  checked multi-segment mutable access and preflight account lifecycle refusals.
- Add System-funded native account resizing with live rent and zeroed growth.
- Validate lifecycle behavior in 24 finalized devnet transactions and compiled
  v0/v3 fixtures. See the release record for exact scope and source lineage.

## Native/runtime patch 0.4.1 and repository programs - 2026-09-26

- Reject missing unsigned signer privileges in specialized System/token CPI preflight.
- Authenticate CPI return-data producers and validate the requested typed prefix;
  reject a nested callee's unforwarded result.
- Abort no-allocation and panic failures through the SVM syscall without experimental
  inline assembly or a compute-burning panic loop.
- Replace the metadata-only multisig example with actual SOL custody, authenticated
  member and threshold changes, and expiring single-use payout approvals. Policy
  revisions invalidate old payouts; execution needs no member signature once approved.
- Repair treasury wallet deposits with System CPI, validate all segment identities,
  enforce live-Clock cooldowns, and preserve rent and period spending limits.
- Lead product guides with executable applications and move dated source-comparison
  research outside the product documentation. Framework crate version remains 0.4.0.

## [0.4.0] - 2026-09-25

- Harden safe fixed-layout overlays, events, frames, registries, and collections
  against incorrect `SIZE` declarations, including an overridden assertion
  constant. The framework checks the size independently at compile time.
- Reject malformed segment counts, capacities, element sizes, and overflowing
  geometry before exposing typed elements.
- Independently bound runtime typed projections even when custom layout traits
  override validation and size methods; check compact-tail initialization bounds.

- Generate named fixed-field inputs, `from_fields`, and `set_fields` without
  changing the wire ABI or removing positional constructors.
- Compose explicit fresh initialization with checked mutable access through
  `init_<account>_with`; allow application-defined `AccountFields` inputs.
- Fix body-only proc-macro layout projection in headered DSL, modifier, and
  migration wrappers while preserving declarative header-inclusive layouts.
- Fix the SOL vault's missing System Program account and legacy DSL custody,
  authority, and borrow-scope errors. Synchronize the getting-started example.
- Correct `VerifiedAccount` authorization claims and document host-harness
  limits. Add compiled vault and finalized-devnet regression runners.

## [0.3.2] - 2026-09-25

- Generated selected-cell readers/writers capture the context-bound selector
  and infer the element type, eliminating repeated offset arithmetic.
- `derive(Accounts)` accepts explicit empty `lamports()` policies, closing a
  forwarding/parser discrepancy with the direct context attribute.
- Added the on-chain byte-allowance example, compiled lifecycle/refusal tests,
  and a finalized-devnet test runner.
- Corrected orderbook initialization, authority checks, layout/counter
  validation and event-ring behavior. Its documentation now describes its
  storage scope without unsupported exchange or performance claims.
- Refreshed source and network observations, including Alpenglow on testnet
  only in the September 25 snapshot.
- Corrected policy, PDA, CPI-delegation, and performance documentation against
  the implemented checks and dated measurement scope.

## [0.3.1] - 2026-09-24

- Added explicit Token-2022 mint creation plans for six supported fixed-size
  extensions, with exact allocation, prefunding, PDA signing, and rollback tests.
- Generated extension constraints require Token-2022 ownership before reading
  extension data. Raw readers retain caller-owned validation responsibilities.
- Retained validated bumps for more direct required binding paths, without
  treating selected or stored bumps as proof of canonicality.
- Published the 26 framework/CLI updates and verified fresh registry-only mint
  and PDA programs alongside 45 focused finalized devnet transactions.

## [0.3.0] - 2026-09-23

- **PDA search reference lifetimes.** Each native search iteration now stages
  an immutable bump seed before hashing instead of mutating a byte behind a
  reused shared reference. Documentation distinguishes canonical search,
  selected-bump verification and compile-time address constants.

### Added

- **Program discovery.** `solana-check --all` recognizes parsed Hopper macro
  paths, ignores foreign framework entrypoints and quoted examples, and
  reports malformed source instead of silently skipping it.

- **Canonical literal PDAs.** `canonical_pda!` derives address bytes and the
  highest off-curve bump on the build host from explicit literal inputs.
- **Canonical inferred-bump validation.** Bare `bump` and `seeds_fn` now
  require the canonical address even for typed/initializing accounts. A
  matching bump alone did not establish that property. Direct required
  bare-bump fields retain the validated result instead of searching twice.
- **Finalized feature prerequisites.** `hopper feature-gate --json` records
  genesis, slot and validated feature accounts. Repeated `--require` gates
  automation on activation; malformed or wrongly owned evidence fails closed.
- **CLI seed-domain parity.** Client PDA search rejects oversized base-seed
  lists and individual seeds before hashing, matching the signing domain.
- **Typed seed helper lifetime.** Generated code retains an array returned by
  a `seeds_fn` helper while borrowing its slices for derivation.
- **Grillo provenance quotas.** v0.2 binding bounds textual RPC/replay labels
  before commitment encoding and cloning, including labels in CPI children.

- **Upgrade authority gate.** `grillo_manifest::authority` diffs two program
  manifests and reports every instruction that gains authority: a dropped
  signer, a newly writable account, a new instruction or writable account,
  byte ranges that reach another layout field, a removed exact-cell rule, a new
  lamport permission, a lost `strict_writes` or lamport contract, a raised
  remaining-account ceiling, and weaker context constraints (PDA seeds,
  `has_one`, owner or address checks, optionality, new `init`, `realloc`, or
  `close` lifecycles). Byte ranges are compared per layout field, so a field
  that only moved offset is not reported as a new permission. A PDA seed swap
  or a different expected CPI program is reported for review. Exposed as
  `grillo authority-diff old new` and
  `hopper verify --authority-baseline old [--baseline-so old.so]`, which exit
  2 on an unapproved widening and 3 on an unapproved review item. A reviewed
  report approves its findings only for the exact manifest pair whose SHA-256
  digests it records; under `--release` the baseline must match the interface
  commitment in its released ELF.

### Added

- **Finalized devnet evidence for seven lanes.** Fresh deployments of the
  migration, escrow, orderbook, compact-vault, Token-2022 vault, devnet
  audit, and cross-program-read examples ran their finalized harnesses on public devnet
  (Agave 4.3.0-rc.0, SIMD-0449, direct mapping, and SIMD-0460 active) with
  before-and-after artifact captures, and the ledger-bound authority review
  ran against a deployed sentinel program and a widened Buffer. Receipts,
  provenance, and checksum lists are archived under
  `audit/devnet-evidence-2026-09-19/`; the record with program ids and slots
  is in `docs/DEVNET_RELEASE_EVIDENCE.md`.
- **Devnet lane for the framework-comparison counter.** The macro counter
  fixture built at commit `a91462c` was deployed fresh on devnet
  (`F4Um7PWsnZfN7y8WFzu1aPYJwqGduJTa4zuCGY9EUqMy`) and driven with
  `hopper tx send` through the paths that commit changed: a wrong unsigned
  PDA refused at the creation CPI (`PrivilegeEscalation`), a signing
  non-PDA refused at bind (`InvalidSeeds`), `initialize` at 1,572 CU and
  `increment` at 368 (the Mollusk numbers to the unit), a refused second
  `initialize`, and a pre-funded PDA initialized with a zero-delta payer.
  Logs, receipts, checksums, and the finalized re-fetch are under
  `audit/devnet-evidence-2026-09-21/counter/`.

### Fixed

- The CLI manifest-publication test now includes its fixture from inside
  the CLI crate, so the publication train can package it independently.
- The new devnet evidence archive preserves file bytes across Git checkouts,
  keeping its recorded SHA-256 checksums valid on Windows and Unix.

### Changed

### Fixed

- **Programs using the compute-budget helpers could not deploy on any
  public cluster.** `hopper_native::CuBudget`, `hopper_runtime::compute`,
  `hopper_solana::compute`, and `hopper::compute` read
  `sol_remaining_compute_units` (SIMD-0049). That proposal is Withdrawn and
  its feature gate (`5TuppMutoyzhUSfuYdhgzD47F92GL1g89KpCZQKqedxP`) has never
  been activated on mainnet-beta, devnet, or testnet, so the loader rejects
  any ELF that references the symbol with `Unresolved symbol` while local
  validators, which enable every feature, accept it. The devnet evidence
  lane caught this on the audit example. Those items are now compiled for
  on-chain targets only under the `remaining-compute-units-syscall` feature
  (off by default; host builds keep them for tests), so a program that
  still uses them gets a compile error instead of an undeployable artifact.
  The audit example's substrate probe no longer uses the syscall.
- `SchemaExport::descriptor()` now carries the manifest's dynamic-tail flag,
  so cost lints and loaded-data-size recommendations see growable layouts.
- **Generated clients no longer derive `seeds::program` PDAs under the
  described program.** Context descriptors now publish no seeds for an account
  whose PDA is derived under a foreign program, so TypeScript, Kotlin, Python,
  Go, C, and Rust clients and the Solana IDL projection leave it
  caller-provided instead of computing the wrong address.
- **Escaped literal seeds stay caller-provided.** A literal such as
  `b"a\x01"` is no longer copied into generated client derivations by its
  source spelling.
- **`hopper-svm` realloc baseline.** The host harness now records each
  account's entry data length in the runtime's resize baseline, so accounts
  larger than 10 KiB can grow or shrink as they can on chain.
- **`proportional_split` cost.** Largest-remainder ranking no longer performs
  u128 modulo in its inner loop and stops once every leftover unit is placed.
  Results are unchanged and pinned against a sorting reference, including
  `u64::MAX` inputs.
- **Transaction-size error text.** The CLI's oversize message no longer says
  transaction v1 is inactive; v1 activated on mainnet-beta on 2026-09-15, and
  the message now states that this CLI does not emit v1 envelopes yet.
- The Token-2022 vault's checked-in manifest now matches its source rendering
  (`hasDynamicTail`).

### Earlier development work prepared 2026-08-17

#### Added

#### Fixed

#### Changed

- Corrected pervasive documentation that referred to the error attribute as `#[hopper::error]`; the canonical public spelling is `#[hopper::error_code]` (the `error` macro namespace is occupied by the runtime `error!` guard macro). Fixed across migration guides, crate READMEs, macro docs, and compile-error messages.

#### Fixed

- **Hardened raw-input and cross-program soundness.** Replaced the remaining
  aligned scalar reads from the Solana BPF input buffer (`*(p as *const u64)`
  in `hopper-native`'s `raw_input.rs` account-count / instruction-length
  parsers and the `*(raw as *const u32)` CpiAccount header read in
  `instruction.rs`) with `core::ptr::read_unaligned`, so the parser never
  assumes pointer alignment it is not guaranteed. Added an explicit
  `required_len` guard to `AccountView::load_cross_program` (matching `load` /
  `load_mut`) so a foreign or overridden `LayoutContract` cannot force an
  out-of-bounds typed cast; covered by a lax-foreign-contract regression test.
- Tightened `hopper close` target parsing so ambiguous buffer/program cleanup
  invocations are rejected before forwarding to `solana program close`; exactly
  one of `--program-id`, `--buffer`, or `--buffers` is now required.
- Redacted query credentials when lifecycle commands and the devnet audit
  runner display custom RPC URLs.
- Made `hopper-compact-vault` emit a deployable SBF artifact, fixed the
  migration example's live rent top-up path to use System Program transfer
  before realloc, and updated the orderbook devnet test to pre-create its
  large segmented account outside CPI.
- Resolved all `clippy --workspace --all-targets --all-features -D warnings` findings (collapsible_if, if_same_then_else, doc_lazy_continuation, manual loop→`fill`/`strip_prefix`/`sort_by_key`, and narrowly-scoped `#[allow]` on macro-generated arity), and regenerated trybuild `.stderr` snapshots for rustc 1.96 diagnostic formatting drift while verifying every Hopper-authored guard message is unchanged.

## [0.2.1] - 2026-05-19

### Added

### Changed

- Hardened `hopper solana-check` so SBF macro calls must be path-qualified and stale runtime backend feature names are rejected.
- Wired `hopper publish-check --full` to run the Solana program shape gate before the full systems and trybuild suites.
- Updated public release docs, README links, and crate docs targets for the `0.2.1` release line.

### Fixed

- The native entrypoint now rejects excess accounts instead of truncating them.

## [0.2.0] - 2026-05-15

### Added

- **`hopper-svm` Tier 4 - Language bindings (TypeScript / Python).**
  Closes the SVM roadmap by exposing the harness to non-Rust
  test code. Three pieces:

  **`hopper-svm-ffi`** - new C-ABI wrapper crate. Single
  `lib.rs` (~700 lines) exposes the `HopperSvm` surface as
  `extern "C"` functions through opaque handle types
  (`HopperSvmHandle`, `ExecutionResultHandle`). Builds three
  artifacts via `cargo build -p hopper-svm-ffi`: `cdylib` for
  dynamic loading, `staticlib` for embedding in compiled
  extensions, `rlib` for Rust integration tests. Forwards the
  `bpf-execution` feature so host languages can pick the
  Phase 1 (lightweight) or Phase 2 (real `.so` execution)
  build. Surface coverage:
  - Lifecycle: `hopper_svm_new`, `hopper_svm_with_solana_runtime`,
    `hopper_svm_set_compute_budget`, `hopper_svm_free`.
  - Account state: `hopper_svm_set_account`,
    `hopper_svm_get_lamports`, `hopper_svm_get_account_data`.
    The FFI keeps an internal account cache aligned with the
    Rust crate's stateless `process_instruction(ix, accounts)`
    model - host code seeds accounts once, dispatches feed the
    cache through, post-state replaces the cache.
  - Dispatch: `hopper_svm_dispatch` returns an opaque outcome
    handle; eight accessor functions read out logs, error,
    consumed units, transaction fee, post-accounts, return
    data.
  - String marshalling: `HopperFfiString` (`{ ptr, len }`)
    instead of null-terminated C strings - log lines may
    contain interior nulls. `hopper_svm_string_free` releases
    every owned string.
  - Version probe: `hopper_svm_ffi_version` returns the crate
    semver as a static null-terminated string for host-side
    compatibility checks.

  6 unit tests pin the FFI edges: string round-trip + empty
  handling, lifecycle smoke (new → with_solana_runtime →
  set_compute_budget → free), `u64::MAX` sentinel for unknown
  lamports, set + get account round-trip, replace-existing-
  account-in-place, version-string format.

  **`bindings/typescript/`** - `@hopper/svm` npm package.
  Minimal scaffold (no compile step beyond `tsc`):
  - `package.json` declaring `koffi` as the only runtime dep.
  - `tsconfig.json` strict-mode, ES2022 target.
  - `src/index.ts` (~450 lines) - wraps the FFI through
    `koffi.func` declarations, exposes high-level `HopperSvm`
    + `ExecutionResult` classes with `dispose()` + identical
    semantics to the Rust crate. Includes a hand-written
    base58 codec (no `bs58` dep) since pubkey display is the
    only place it's needed.
  - `README.md` covering build setup
    (`HOPPER_SVM_LIB_PATH` env var) + a quick-start example.

  **`bindings/python/`** - `hopper-svm` PyPI package via
  `cffi` ABI mode (no compile step):
  - `pyproject.toml` declaring `cffi >= 1.16` as the only
    runtime dep, Python ≥ 3.10.
  - `hopper_svm/__init__.py` re-exports the public API.
  - `hopper_svm/core.py` (~400 lines) - `cffi.FFI` `cdef`
    declarations matching the C surface exactly, plus
    Pythonic `HopperSvm` + `ExecutionResult` classes that
    are context managers (`with` blocks free the handle).
    Also includes a tiny base58 codec.
  - `README.md` mirroring the TS shape with Python idioms.

  Both bindings drive the *same* shared library - one source
  of truth in Rust, two host-language ergonomic shapes. Adding
  a new FFI export means: edit `hopper-svm-ffi/src/lib.rs`,
  add the koffi `lib.func` line in TS, add the cffi `cdef`
  line in Python. The pattern is mechanical enough that future
  surface growth doesn't drift between the bindings.

- **`hopper-svm` Tier 3 - Niche syscalls (introspection,
  obsolete sysvars, curve25519, heavy-crypto clear-error shims).** New
  module `hopper-svm/src/bpf/tier3_syscalls.rs` plus the
  matching adapter shims in `bpf/adapters.rs` and the
  registrations in `bpf/engine.rs`. Closes the syscall surface
  gap - programs that link these names now load and dispatch
  cleanly under `--features bpf-execution`.

  **Introspection (fully implemented):**
  - `sol_get_stack_height` - reports `BpfContext::cpi_depth`.
    Outermost program runs at depth 1; each
    `sol_invoke_signed_*` increments. CU pinned at 100.
  - `sol_remaining_compute_units` - reads the meter post the
    syscall's own charge. CU pinned at 100.
  - `sol_get_processed_sibling_instruction` - Hopper Phase 2
    doesn't yet ledger sibling instructions, so the syscall
    returns `0` (mainnet's empty-list convention) for any
    index. CU pinned at 100.

  **Obsolete-but-referenced sysvars (compat buffers matching a
  fresh-validator state):**
  - `sol_get_slothashes_sysvar` - empty SlotHashes vec
    (`len(u64) = 0`).
  - `sol_get_slothistory_sysvar` - all-zero SlotHistory
    bitvec (16,392 bytes: 16,384 bitvec + 8 next_slot).
  - `sol_get_stakehistory_sysvar` - empty StakeHistory vec
    (`len(u64) = 0`).

  **Generic `sol_get_sysvar` (fully implemented):**
  - Mainnet wire `(sysvar_id_addr, offset, out_addr, length)`.
  - Adapter resolves the 32-byte ID, looks up bytes via the
    existing per-sysvar handlers (Clock, Rent, EpochSchedule,
    EpochRewards, LastRestartSlot, plus the new SlotHashes /
    SlotHistory / StakeHistory compat buffers), copies the requested
    `[offset, offset + length)` slice into `out`. CU pinned at
    100.

  **Curve25519 (fully implemented - uses existing
  `curve25519-dalek` dep):**
  - `sol_curve_validate_point` - Edwards (curve = 0) or
    Ristretto (curve = 1). Returns `0` for valid, `1` for
    invalid (mainnet's inverted-bool convention). Edwards
    validation includes the prime-order subgroup check
    (`is_torsion_free`); Ristretto validation is the
    decompression check. CU pinned at 159.
  - `sol_curve_group_op` - Add (op = 0), Sub (op = 1),
    Mul-by-scalar (op = 2). Edwards or Ristretto. Returns `0`
    on success (writes 32-byte result), `1` on invalid input
    (off-curve operand or non-canonical scalar). CU pinned at
    2,000.

  **Heavy crypto - clear-error shims (Tier 4 work):**
  - `sol_poseidon` - Poseidon hash. Returns a structured
    `Custom` error naming `light-poseidon` as the canonical
    backing crate.
  - `sol_big_mod_exp` - RSA-style modular exponentiation.
    Error names `num-bigint`.
  - `sol_alt_bn128_group_op` / `sol_alt_bn128_compression` -
    BN254 / alt_bn128 ops. Error names `ark-bn254`.

  Why clear-error shims instead of "unknown syscall": mainnet programs
  that link these names but don't always call them at runtime
  (feature-flagged paths, fallback branches) load cleanly
  under Hopper. Programs that DO hit the path see an
  actionable error message naming the missing dep, which
  surfaces the next step instead of a cryptic VM trap. CU
  pinned at 1 per shim call so the meter accounting stays
  honest if a future Tier 4 release wires up real impls
  behind the same names.

  **20+ unit tests** in `tier3_syscalls.rs` pin every layer:
  introspection (stack_height returns cpi_depth, remaining
  reports post-charge), sysvar buffer writes, generic accessor
  copy semantics + out-of-range error, curve validation
  (basepoint valid, junk invalid, unknown curve errors), group
  ops (add basepoint to itself round-trips, unknown op
  errors), shim messages contain actionable crate names, and
  out-of-meter short-circuiting on every syscall.

  Adapter layer in `bpf/adapters.rs` adds 13 new
  `declare_builtin_function!` shims (one per syscall),
  registered against the canonical sbpf names in
  `bpf/engine.rs::build_loader`.

  - **`hopper-svm/src/spl/config_program.rs`** -
    `ConfigProgramSimulator` for `Config1111111111111111111111111111111111111`.
    Single-instruction shape: parses
    `keys_len(u64) + n * (Pubkey + bool) + user_data`, validates
    every signer-flagged key against the instruction's account
    metas, writes user data into account 0 (padding/zeroing
    trailing bytes so a smaller Store doesn't leak the previous
    write). 3 unit tests pin: writes user data + zeroes tail,
    rejects unsigned signer-flagged key, rejects oversized
    payload. CU pinned at 450 (mainnet baseline).

  - **`hopper-svm/src/spl/stake_program.rs`** -
    `StakeProgramSimulator` for `Stake11111111111111111111111111111111111111`.
    Lifecycle slice: `Initialize` (0), `Authorize` (1),
    `DelegateStake` (2), `Withdraw` (4), `Deactivate` (5).
    Hand-coded 200-byte state layout matches upstream
    `StakeStateV2` bincode encoding so accounts round-trip
    cleanly: discriminator (u32 LE) + Meta
    (rent_exempt_reserve, authorized.staker,
    authorized.withdrawer, lockup.unix_timestamp, lockup.epoch,
    lockup.custodian) + optional Delegation (voter_pubkey,
    stake, activation_epoch, deactivation_epoch,
    warmup_cooldown_rate=0.25, credits_observed). `Withdraw`
    enforces a locked floor of `rent_exempt_reserve +
    active_stake` while delegated and not fully cooled, falling
    to just the rent-exempt floor once deactivation has cleared.
    Variants outside the slice (Split, Merge,
    AuthorizeWithSeed, InitializeChecked, AuthorizeChecked,
    AuthorizeCheckedWithSeed, SetLockup, SetLockupChecked,
    Redelegate, MoveStake, MoveLamports, DeactivateDelinquent)
    return a clear "not supported" error. 5 unit tests pin:
    Initialize writes Meta, full delegate-then-deactivate flow,
    Authorize swaps staker, Withdraw respects locked floor,
    unsupported variant errors. CU pinned at 750.

  - **`hopper-svm/src/spl/vote_program.rs`** -
    `VoteProgramSimulator` for `Vote111111111111111111111111111111111111111`.
    Administrative slice: `InitializeAccount` (0), `Authorize`
    (1), `Withdraw` (3), `UpdateValidatorIdentity` (4),
    `UpdateCommission` (5). Modeled header-slice (112 bytes):
    version (u32 LE) + node_pubkey + authorized_withdrawer +
    commission (u8) + authorized_voter at offset 80. Phase 1
    intentionally diverges from upstream's exact bincode for the
    versioned tail (lockouts, BTreeMap epoch->voter mapping)
    since application programs don't touch the TowerBFT
    machinery. Vote-emitting variants (Vote, VoteSwitch,
    UpdateVoteState{,Switch}, CompactUpdateVoteState,
    TowerSync{,Switch}, AuthorizeChecked, AuthorizeWithSeed)
    return a clear "not supported" error. 5 unit tests pin:
    InitializeAccount writes header, Authorize changes voter,
    Withdraw respects rent-exempt floor, UpdateCommission
    rejects commission > 100, unsupported variant errors. CU
    pinned at 3,000.

- **`hopper-svm` Tier 2 (d) - Address Lookup Tables.** Two new
  modules close the v0-transaction support gap:
  - **`hopper-svm/src/alt.rs`** - byte-layout helpers
    + the `LookupTableMeta` struct + `read_meta` / `write_meta` /
    `address_count` / `read_address` / `append_addresses` /
    `resolve_lookup`. Wire format matches mainnet exactly:
    56-byte fixed header (discriminator u32, deactivation_slot
    u64, last_extended_slot u64, last_extended_slot_start_index
    u8, authority COption + 32-byte slot, 2-byte pad), then
    addresses packed 32 bytes each at offsets 56, 88, 120, …
    Hand-coded layout to avoid `bincode` dep growth. Constants
    pinned: `LOOKUP_TABLE_META_SIZE = 56`,
    `LOOKUP_TABLE_MAX_ADDRESSES = 256`,
    `DEACTIVATION_COOLDOWN_SLOTS = 513`. **6 unit tests** pin
    every layout edge: meta round-trips, frozen tables zero
    the authority slot, append-and-read, append rejects
    overflow, resolve writable-then-readonly, resolve rejects
    out-of-bounds, closeable-after-cooldown.
  - **`hopper-svm/src/spl/alt_program.rs`** -
    `AltProgramSimulator`, the BuiltinProgram impl for
    `AddressLookupTab1e1111111111111111111111111111`. Five
    instruction tags:
    - **0 / Create** - derives the PDA from
      `(authority, recent_slot, bump_seed)` under the ALT
      program ID, validates the supplied target address
      matches, allocates the 56-byte meta header, sets the
      authority + active state.
    - **1 / Freeze** - clears the authority field. Frozen
      tables can't Extend / Deactivate / Close.
    - **2 / Extend** - appends a `Vec<Pubkey>` to the data
      region, updates `last_extended_slot` +
      `last_extended_slot_start_index`, charges rent to the
      payer.
    - **3 / Deactivate** - writes the current slot into the
      table's `deactivation_slot`, starting the 513-slot
      cooldown.
    - **4 / Close** - moves lamports out, zeroes the data,
      reassigns ownership to the system program. Requires
      `is_closeable`: deactivated AND
      `current_slot - deactivation_slot > 513`.

  Authority enforcement on every state-mutating instruction -
  Extend / Deactivate / Close all check that `signer ==
  stored_authority` and reject otherwise. Frozen tables are
  immutable.

  **2 end-to-end unit tests** in `alt_program.rs`:
  - `full_alt_lifecycle` - create → extend → deactivate →
    close-rejected-before-cooldown → close-succeeds-after.
    Pins every state-machine transition + the cooldown
    boundary.
  - `freeze_blocks_extend` - Freeze → Extend rejected.

  **`HopperSvm::with_alt_program()`** registers the simulator
  against the canonical ALT program ID. **`HopperSvm::with_solana_runtime()`**
  now includes ALT in the registered set.

  **`HopperSvm::resolve_address_table_lookup(accounts,
  table_address, writable_indexes, readonly_indexes)`** -
  the v0-transaction resolution path. Reads the table from
  the supplied account state, expands writable + readonly
  index lists into concrete `(Vec<Pubkey>, Vec<Pubkey>)`
  pairs. Rejects: missing table account, invalid
  discriminator, table that's been deactivated past the
  cooldown (closed-but-not-yet-Closed state), out-of-bounds
  indexes. Tests that simulate v0 transactions can use this
  to project lookup-table-shaped messages onto the standard
  flat `AccountMeta` shape `process_transaction` consumes.

- **`hopper-svm` Tier 2 (c) - fee-payer accounting +
  transaction-level CU budget.** New
  `hopper-svm/src/fees.rs` ships `FeeCalculator`
  (default 5000 lamports/signature, configurable via
  `set_fee_calculator`), `count_unique_signers` for dedupe
  across the chain, `priority_fee` and `total_fee` formulas.

  New `HopperSvm::process_transaction(ixs, accounts, fee_payer)`
  is the **fee-aware** chain dispatcher:
  1. Computes `total_fee = base_fee + priority_fee`:
      - `base_fee = 5000 * num_unique_signers`
      - `priority_fee = compute_unit_limit * micro_lamports_per_cu / 1_000_000`
  2. Deducts the fee from `fee_payer` up front. If insufficient,
     aborts before the first instruction with
     `HopperSvmError::InsufficientFunds`.
  3. Runs every instruction in the chain; **fee stays
     deducted even if a later instruction fails** (matches
     mainnet's anti-spam rule).
  4. Returns `HopperExecutionResult` with new
     `transaction_fee_paid: u64` field populated.

  Compute-budget integration: the compute-budget program's
  `SetComputeUnitPrice` handler now writes into a shared
  `priority_fee_micro_lamports_per_cu` cell on `HopperSvm` so
  programs that include
  `ComputeBudgetInstruction::set_compute_unit_price(N)` early
  in their chain see the new rate applied to subsequent
  `process_transaction` calls. Setter helpers
  `set_priority_fee_micro_lamports_per_cu` and
  `priority_fee_micro_lamports_per_cu()` exposed for tests
  that want to seed the value directly.

  4 unit tests in `fees.rs` pin: default mainnet rate (5000
  lamports/sig), priority-fee integer-division semantics
  (sub-lamport remainders truncated), unique-signer dedupe
  across instruction-list boundaries, base+priority sum.

  `process_instruction_chain` keeps the no-fee semantics for
  fast unit tests; `process_transaction` is the
  mainnet-equivalent path.

- **`hopper-svm` Tier 2 (b) - system program parity.** All 8
  remaining system-program variants implemented, closing the
  surface to mainnet:
  - **Tag 3 - `CreateAccountWithSeed`**: parses
    base/seed/lamports/space/owner from the body, validates the
    target address against `Pubkey::create_with_seed`, allocates
    + assigns + funds the new account.
  - **Tag 9 - `AssignWithSeed`**: reassigns the owner of a
    seed-derived account; same derivation check.
  - **Tag 10 - `TransferWithSeed`**: debits a seed-derived
    source; the from_base must sign.
  - **Tag 4 - `AdvanceNonceAccount`**: rotates the durable
    nonce; the new nonce is deterministically synthesised from
    the harness's current `clock.slot` (since Hopper doesn't
    track recent_blockhashes - that sysvar is deprecated).
    Same-slot calls produce the same nonce; different-slot
    calls produce different nonces.
  - **Tag 5 - `WithdrawNonceAccount`**: moves lamports out of a
    nonce account; only the stored authority can withdraw.
  - **Tag 6 - `InitializeNonceAccount`**: writes the canonical
    80-byte nonce state with the requested authority and a
    starting durable nonce.
  - **Tag 7 - `AuthorizeNonceAccount`**: changes the stored
    authority; current authority must sign.
  - **Tag 11 - `UpgradeNonceAccount`**: legacy → current
    `Versions` migration (no-op since both layouts share the
    same byte shape in our impl).

  **Nonce-state byte layout** is hand-coded directly:
  ```text
  [0..4]   Versions tag (1 = Current)
  [4..8]   State tag (0 = Uninitialized, 1 = Initialized)
  [8..40]  authority (Pubkey)
  [40..72] durable_nonce (Hash, 32 bytes)
  [72..80] fee_calculator.lamports_per_signature (u64 LE)
  ```
  No `bincode` dep growth - the format is stable on mainnet
  and the 80-byte layout matches the upstream
  `solana_sdk::nonce::state::Versions`. Helper functions
  `read_nonce_state` / `write_nonce_state` /
  `synthesise_nonce_from_slot` keep the wire shape isolated
  in one spot for future maintenance.

  **9 new unit tests** added to `system_program.rs`:
  CreateAccountWithSeed validates derivation + rejects
  address mismatch, AssignWithSeed round trip,
  TransferWithSeed round trip, InitializeNonceAccount writes
  the 80-byte state, AdvanceNonceAccount changes nonce with
  slot, AuthorizeNonceAccount rejects wrong signer,
  WithdrawNonceAccount moves lamports, nonce-state
  read/write round-trip.

  **System program coverage now matches mainnet's hot path
  exactly.** Programs that use `system_instruction::transfer_with_seed`,
  durable-nonce transactions, or any of the other previously-
  rejected variants now run unmodified.

- **`hopper-svm` Tier 1 - pre/post account validation.** New
  `hopper-svm/src/validation.rs` ships
  `validate_post_state(program_id, metas, pre, post, policy)`
  that enforces six structural invariants between an
  instruction's pre- and post-state, mirroring what
  `solana-bpf-loader-program` checks on mainnet:
  1. **Read-only accounts cannot change** - lamports, data,
     owner, executable all immutable when `meta.is_writable`
     is false.
  2. **Lamport conservation** across all metas - the runtime
     does not mint or destroy lamports.
  3. **Data writes require ownership** - `pre.owner == program_id`,
     with an exception for the system program creating an
     account (empty pre, system_program owner).
  4. **Owner reassignment requires ownership** - `pre.owner == program_id`,
     with the same creation exception. Backs
     `system_instruction::assign`.
  5. **Executable flag is immutable** - programs cannot toggle
     it; the BPF loader's `Finalize` is the only legitimate
     setter, and Phase 1 doesn't simulate that path.
  6. **Lamport debits require ownership** - `n.lamports < p.lamports`
     requires `pre.owner == program_id`. Anyone can credit any
     account; only the owner can debit. Combined with rule 2
     this makes "lamport theft" structurally impossible
     without ownership.

  Wired into `HopperSvm::dispatch_one` as a post-execution
  check on every successful instruction, both Phase 1 (built-in)
  and Phase 2 (BPF) paths. Validation failures roll back
  account mutations to the pre-state and surface a structured
  `HopperSvmError::AccountValidationFailed { account, reason }`
  so the test sees the offending account + the specific rule
  that fired. The validation step also writes a
  `Validation failed: <reason>` line into the log transcript
  so snapshot tests catch rule trips.

  **Default `Strict`, opt out via `with_lax_validation()`** for
  fast unit tests where structural invariants don't apply
  (hand-written Rust simulators don't always follow Solana's
  account-mutation rules). New `ValidationPolicy` enum exposed
  through the `hopper_svm` re-export. **9 unit tests** pin
  every rule against both passing and failing fixtures: identity,
  read-only mutation rejection, lamport-conservation rejection,
  legitimate transfer passes, non-owner data write rejection,
  data write on creation allowed, non-owner assign rejection,
  owner-self-assign passes, executable toggle rejection,
  non-owner lamport debit rejection, non-owner lamport credit
  allowed, lax policy disables all checks.

  This is the bug-revealing layer: a Hopper program that
  incorrectly mutates a non-owned account, breaks lamport
  conservation, or toggles the executable flag now FAILS the
  `hopper-svm` test with a clear pointer at the rule that
  fired, instead of silently passing locally and reverting on
  mainnet.

- **`hopper-svm` Tier 1 - Compute Budget program builtin.**
  New `hopper-svm/src/compute_budget_program.rs` ships
  `ComputeBudgetProgramSimulator` registered via
  `HopperSvm::with_compute_budget_program()`. Handles the five
  compute-budget instructions: `RequestUnits` (deprecated, tag
  0), `RequestHeapFrame` (1), `SetComputeUnitLimit` (2),
  `SetComputeUnitPrice` (3), `SetLoadedAccountsDataSizeLimit`
  (4). The signature feature: `SetComputeUnitLimit` writes to
  a shared `pending_cu_limit` cell on `HopperSvm`; the next
  `dispatch_one` reads + applies it as the budget override
  for that instruction. This makes
  `ComputeBudgetInstruction::set_compute_unit_limit(N)` take
  effect for subsequent instructions in
  `process_instruction_chain`, matching mainnet's
  transaction-level budget semantics within Hopper's
  instruction-by-instruction dispatch model. `MAX_COMPUTE_UNIT_LIMIT
  = 1_400_000` enforced (mainnet's hard cap). 4 unit tests
  pin the pending-cell write, the over-max rejection (cell
  untouched on rejection), the `RequestHeapFrame` Phase-1
  warning behavior, and the unknown-tag error message.

- **`hopper-svm` Tier 1 - `inner_instructions` field on
  ExecutionOutcome.** New `inner_instructions: Vec<InnerInstruction>`
  field on `ExecutionOutcome`. Each entry captures `program_id`,
  `accounts: Vec<AccountMeta>`, `data: Vec<u8>`, and
  `stack_height: u32` (1 = outermost; 2 = first-level CPI; …;
  capped at `MAX_CPI_DEPTH = 4`). Populated by
  `bpf::cpi::dispatch_cpi` after each successful inner call -
  the parent CPI is recorded first, then the inner call's own
  `inner_instructions` (CPIs the inner program made) are
  flattened in dispatch order. New `InnerInstruction` type
  exported from `crate::engine`. New
  `HopperExecutionResult::inner_instructions()` accessor.
  Mirrors the `inner_instructions` slice mainnet records on
  transaction metadata. **2 new unit tests** in
  `bpf/cpi.rs`: `dispatch_records_inner_instruction` pins the
  single-call recording with correct stack_height, and
  `nested_cpis_flatten_in_dispatch_order` pins that nested
  CPIs flatten parent-before-child in dispatch order with
  correct stack-height assignment.

- **`hopper-svm` Tier 1 - Token-2022 simulator.** New
  `hopper-svm/src/spl/token_2022.rs` ships
  `SplToken2022Simulator` registered via
  `HopperSvm::with_spl_token_2022_simulator()`. The legacy 9
  tags (0/1/3/4/5/7/8/9) delegate to the SPL Token
  simulator's logic - the on-disk Mint/Account layout is
  identical for non-extension accounts, and the owner check
  inside the Token handlers compares against `ctx.program_id`
  which is the Token-2022 ID at this dispatch site. Extension
  tags (22+) return a structured "Phase 1 doesn't support
  Token-2022 extensions yet" error pointing at
  `add_program(&id, "spl_token_2022")` for the real `.so`
  fallback. 3 unit tests pin transfer-via-delegation,
  extension-tag rejection, and InitializeMint preserving the
  Token-2022 owner.

- **`hopper-svm` Tier 1 - ATA simulator.** New
  `hopper-svm/src/spl/ata.rs` ships `SplAtaSimulator`
  registered via `HopperSvm::with_spl_associated_token_simulator()`.
  Handles `Create` (tag 0) and `CreateIdempotent` (tag 1).
  Validates the derived ATA address via
  `get_associated_token_address_with_program_id`, the system
  + token program addresses, and the mint's owner; allocates
  + initialises the token account inline (no CPI dispatch
  needed because the operation is deterministic and we have
  direct account-state access). Idempotent path validates
  the existing ATA matches the requested `(wallet, mint)`
  pair - wrong-mint reuse is a structured rejection. 4 unit
  tests pin: legacy-Token ATA create, Token-2022 ATA create
  (different derived address), wrong-derived-address
  rejection, idempotent-on-existing no-op + idempotent-on-
  wrong-existing rejection.

  Also adds `HopperSvm::with_spl_simulators()` - convenience
  builder that registers all three SPL simulators in one call.

- **`hopper-svm` Tier 1 - bundled SPL Token simulator.** New
  `hopper-svm/src/spl/token.rs` ships `SplTokenSimulator`,
  a pure-Rust `BuiltinProgram` impl of the 8 most-used SPL
  Token instructions: `InitializeMint` (0), `InitializeAccount`
  (1), `Transfer` (3), `Approve` (4), `Revoke` (5), `MintTo`
  (7), `Burn` (8), `CloseAccount` (9). Register against
  `SPL_TOKEN_PROGRAM_ID` via the new
  `HopperSvm::with_spl_token_simulator()` builder method.

  **Why a simulator and not a bundled `.so`?** Three reasons:
  - **Version stability.** No `.so` bytes to re-vendor on
    every Anza release; the Rust source updates with our
    semver cycle.
  - **Speed.** Phase-1 builtin dispatch is 10-100x faster than
    going through the BPF interpreter for the same
    instructions. Token transfers in tests run essentially
    free.
  - **Hopper-owned.** Every layer is hand-written Rust we can
    audit. Embedding third-party `.so` bytes would be an
    opaque trust dependency.

  Validation matches `spl_token::processor` end-to-end against
  the wire format: account-owner check (must be SPL Token
  program ID), mint-mismatch rejection on `Transfer` and
  `Burn`, signer = owner OR delegate (with delegated-amount
  decrement) on auth paths, `is_initialized` enforcement on
  `Mint` and on token-account state, supply / amount overflow
  detection via checked arithmetic, `CloseAccount` rejecting
  non-empty accounts.

  Unsupported tags (`FreezeAccount`, `*Checked` variants,
  `SetAuthority`, `InitializeMultisig`, etc. - 16 total) return
  a structured `BuiltinError` with the supported-tag list so
  test failures are actionable. Programs that need an
  unsupported instruction can fall back to BPF by registering
  the real SPL `.so` via `HopperSvm::add_program`.

  Token-2022 + ATA simulators land in subsequent passes; the
  same `BuiltinProgram` pattern applies. **3 unit tests** pin
  the happy path (initialize_mint → initialize_account →
  mint_to → transfer → burn against a single state machine
  with every numeric invariant verified), the mint-mismatch
  rejection, the close-account-rejects-non-empty rule, and
  the unsupported-tag error message.

- **Hopper segment system polish - DX cohesion pass.** Audit
  of `crates/hopper-core/src/account/`, `segment_map.rs`, and
  the macro-emitted accessors found three documentation gaps
  worth tightening:
  - Read-only segment escape (`<field>_segment_ref`) and the
    pre-declared `<field>_<seg>_ref` accessor now have the
    same RAII-contract paragraph as their mutable
    counterparts. Authors hovering over the generated
    accessor see the lease semantics inline.
  - Module-level cross-link added between `segment_map`
    (compile-time `StaticSegment`) and `account::registry`
    (runtime `SegmentDescriptor`). Resolves a recurring
    "should I use SegmentMap or SegmentRegistry?" question.
  - The "compile-time vs runtime segments" decision matrix is
    now in both module headers, so a developer landing in
    either file sees both options.

  No code changes - just documentation tightening that's
  safe to ship and immediately improves the DX of the
  segment system.

- **`hopper-svm` Phase 2.3 - `sol_invoke_signed_rust`
  fully implemented.** The Rust-ABI CPI variant - what
  `solana_program::program::invoke_signed` emits by default -
  now parses through Rust's `Rc<RefCell<&mut u64>>` and
  `Rc<RefCell<&mut [u8]>>` AccountInfo wrappers + the
  three-level-nested `&[&[&[u8]]]` signer-seeds shape, runs
  the same `cpi::verify_signer_seeds` + `cpi::dispatch_cpi`
  pipeline as the C variant, and writes mutations back
  through the resolved Rust-shape pointers. Realloc-across-
  CPI honored via the `data_len` slot inside the
  `RefCell<&mut [u8]>`.

  **Layout pinned in one file.** All version-sensitive
  offsets (`AccountInfo`'s 48-byte struct, `RcInner<T>`'s
  16-byte ref-count header, `RefCell<T>`'s 8-byte borrow
  flag, `Vec<T>`'s 24-byte ptr-cap-len header, the 34-byte
  `AccountMeta` stride, etc.) live in
  `bpf/cpi_rust::layout` as named constants. A future Anza
  toolchain bump that shifts any of these is a one-file
  fixup. Six unit tests pin every constant against its
  expected value so a silent shift produces a test failure
  rather than wrong runtime behaviour.

  **Pointer-chase helpers** in `cpi_rust`:
  - `follow_rc_refcell_u64(rc_ptr) → u64_addr` - walks
    `RcInner` (skip 16) → `RefCell` (skip 8) → `&mut u64`
    (read pointer).
  - `follow_rc_refcell_slice(rc_ptr) → (data_addr, data_len)`
    - same chain, but the value at the end is a 16-byte fat
    pointer.
  - `parse_account_infos`, `parse_instruction`,
    `parse_signer_seeds` - full structured readers for the
    three top-level wire shapes the Rust ABI passes.
  - `build_parsed_cpi` - the entry point the syscall
    adapter calls. Returns a `(ParsedCpi, Vec<RustAccountInfo>)`
    tuple where the second element captures every writeback
    address the post-call sync needs.

  With Rust-ABI in place, `hopper-svm` Phase 2 covers **both
  CPI variants** end-to-end. The BPF surface is now
  feature-complete for the typical Hopper test workload:
  programs that use the standard `invoke_signed`,
  `invoke_signed_unchecked`, all sysvars, all crypto
  syscalls, all log + memory + return-data syscalls, and PDA
  derivation should run unmodified under `hopper-svm` once
  `cargo check --features bpf-execution` clears.

  Not covered yet: integration smoke tests against a
  compiled `.so`, the obsolete sysvars (`SlotHashes`,
  `SlotHistory`, `StakeHistory`, `Fees`,
  `RecentBlockhashes`) most modern Hopper programs don't
  read, the `inner_instructions` slice on `ExecutionOutcome`,
  and JIT execution.
- **`hopper-svm` Phase 2.2 - CPI polish: log
  threading, realloc-across-CPI, EpochRewards sysvar.** Three
  follow-ups to the first CPI implementation:
  - **Inner-instruction logs land in the outer transcript.**
    The `CpiDispatcher` closure type now takes
    `&mut LogCapture` so the inner program's `Program <id>
    invoke [N+1]`, `Program log:`, and `Program <id> success`
    framing append directly to the outer call's log buffer.
    Test-side snapshot diffs over CPI now read as one
    coherent transcript across the depth boundary. The
    `LogCapture::invoke` / `success` framing already tracks
    depth; sharing the buffer is what makes the depth
    tracking observable. New unit test
    `dispatcher_logs_thread_into_outer_transcript` pins the
    cross-boundary append.
  - **Realloc tail across CPI**. Phase 2.1's writeback
    clamped at the originally-mapped data capacity, so an
    inner program that grew an account's data was silently
    truncated. Phase 2.2 honors the
    `MAX_PERMITTED_DATA_INCREASE = 10240`-byte realloc tail
    the parameter buffer already reserves: the writeback
    accepts up to `original_data_len + 10240` bytes,
    updates the `SolAccountInfo`'s `data_len` field at byte
    offset 16 of its 56-byte record, and emits a
    `Program log: warning: CPI realloc truncated …`
    diagnostic if the inner call exceeded even the tail.
    The writeback path now produces results bit-identical to
    what `solana-bpf-loader-program` does for a CPI that
    reallocs an account.
  - **`sol_get_epoch_rewards_sysvar`** - final sysvar in
    scope. 96-byte wire layout (u64 distribution_starting_block_height
    + u64 num_partitions + 32-byte parent_blockhash + u128
    total_points + u64 total_rewards + u64 distributed_rewards
    + bool active + 15-byte zero pad - `#[repr(C)]`-shaped to
    match `solana_sdk::epoch_rewards::EpochRewards`). New
    `EpochRewards` struct + `Sysvars::epoch_rewards` field
    (defaults to "no rewards distributing"). Registered as
    the 25th syscall in the engine loader. New unit test
    `epoch_rewards_layout_canonical` pins every field offset
    + the 15-byte zero pad against the canonical wire format.

  **Phase 2 cumulative coverage**: 25 syscalls - 12 Phase 2.0
  + 2 PDA + 5 sysvar + 1 heap + 3 crypto + 2 CPI. The BPF
  surface is feature-complete for the typical Hopper test
  workload. Remaining for Phase 2.3+: the Rust-ABI CPI
  variant (`sol_invoke_signed_rust`), inner-instruction
  tracking field on `ExecutionOutcome` (the upstream
  `inner_instructions` slice), and the obsolete sysvars
  (`SlotHashes`, `SlotHistory`, `StakeHistory`, `Fees`,
  `RecentBlockhashes`) most modern Hopper programs don't
  read.
- **`hopper-svm` Phase 2.1 - CPI wired in.** Adds
  `sol_invoke_signed_c` (full implementation) and
  `sol_invoke_signed_rust` (registered with structured
  "Phase 2.2" error so programs see clean failure rather than
  "missing syscall"). The C-ABI variant ships:
  - **Wire-format parsing** of `SolInstruction` (40 bytes →
    program_id / metas / data pointers + lengths),
    `SolAccountMeta` (16 bytes per entry - pubkey_addr + flags),
    `SolAccountInfo` (56 bytes per entry - key_addr +
    lamports_addr + data_len + data_addr + owner_addr +
    rent_epoch + flags), and the nested `SolSignerSeeds[m]`
    pointing at `SolSignerSeed[q]` pointing at byte slices.
    Every pointer translation goes through `MemoryMapping::map`
    so an out-of-region read fails the syscall cleanly instead
    of segfaulting the host.
  - **Signer-seed verification** - for each meta marked
    `is_signer` in the inner instruction, either the same
    pubkey was a signer in the outer instruction (forwarded-
    signature path), or one of the supplied seed sets derives
    to the signer's pubkey under the calling program's ID
    (PDA-signing path). Reuses `do_sol_create_program_address`
    from the PDA syscalls - no new crypto. Returns
    `cpi_err::SIGNER_SEEDS_INVALID = 3` on mismatch.
  - **Recursive dispatch** through a `CpiDispatcher` closure
    on `BpfContext` that the engine populates with a clone of
    the `HopperSvm`. The closure runs `HopperSvm::dispatch_one`
    one depth deeper. **Depth bounded at `MAX_CPI_DEPTH = 4`**
    matching mainnet - `cpi_err::DEPTH_EXCEEDED = 2` past the
    limit.
  - **Account-state writeback** - after the inner call returns,
    every modified writable account's lamports / owner / data
    are written back through the SolAccountInfo pointers the
    caller supplied. Outer program continues reading from
    those addresses on resume so mutations are visible.
    Phase 2.1 clamps writeback at the originally-mapped data
    capacity; Phase 2.2 will plumb the realloc tail into the
    SolAccountInfo's `data_len` so growth across CPI is
    observable.
  - **CU costs** - 1 000 CU per invoke (matches mainnet's
    `invoke_units`).
  - **`MAX_SIGNERS = 16`** enforced - a 17th signer-seed set
    is `cpi_err::TOO_MANY_SIGNERS = 4`.
  - **6 new unit tests** in `bpf/cpi.rs` pin: outer-signer
    pass-through accepted, unauthorised signer rejected,
    `MAX_SIGNERS` enforcement, PDA-derived signer accepted
    (round-trips through `do_sol_create_program_address`),
    `dispatch_cpi` rejects recursion past `MAX_CPI_DEPTH`,
    `dispatch_cpi` returns `FAILED` when no dispatcher is
    configured (Phase 1 path).

  **Left for Phase 2.2**: full `sol_invoke_signed_rust`
  parsing through the `Rc<RefCell<…>>` AccountInfo layout
  (Rust-internal layout that drifts between toolchain
  versions; deferring keeps 2.1 stable), realloc tail
  plumbing across CPI boundaries, inner-instruction tracking
  for the `inner_instructions` log field. After 2.2, the BPF
  surface is feature-complete for the typical Hopper test
  workload.

  With CPI in place, `hopper-svm` Phase 2 covers **24 syscalls**
  (12 Phase 2.0 + 2 PDA + 4 sysvar + 1 heap + 3 crypto + 2 CPI),
  matching the typical-program coverage of `mollusk-svm` while
  remaining 100% Hopper-owned above the eBPF interpreter.
- **`hopper-svm` Phase 2.1 - crypto syscalls wired in.**
  Adds `sol_keccak256_`, `sol_blake3`, and
  `sol_secp256k1_recover_` to the BPF engine. Each delegates to
  a published, well-vetted crate:
  - `sol_keccak256_` → `sha3 = "0.10"`'s `Keccak256` (the legacy
    Ethereum variant - *not* the standardised SHA3-256, which
    differs in padding and produces different digests).
  - `sol_blake3` → `blake3 = "1"`.
  - `sol_secp256k1_recover_` → `secp256k1 = "0.29"` with the
    `recovery` feature.
  Wire shape: hashes accept the same `(addr, len)` chunk-list
  format as `sol_log_data` and the PDA-derive seed list - the
  `translate_seeds` adapter helper is reused. secp256k1 recover
  takes a 32-byte hash, recovery id (0..=3), 64-byte (r || s)
  signature, and writes a 64-byte uncompressed public key
  (X || Y, no leading 0x04 marker - matches upstream's wire).
  CU costs match the production runtime: hash = 85 base + 1
  per 16-byte chunk, secp256k1 recover = 25_000 flat. **8 new
  unit tests** pin known-good digests for Keccak-256
  (empty input → c5d24601…, "abc" → 4e03657a… - pinning these
  exact hex strings catches the SHA3-vs-Keccak swap bug class),
  BLAKE3 empty input → af1349b9…, streaming (multi-chunk) hashing
  matches one-shot, hash CU formula at 0/1/16/17/32 bytes,
  secp256k1 rejects bad signatures, secp256k1 rejects out-of-
  range recovery_id (7), out-of-meter on hash returns OutOfMeter
  without touching the output.

  Not covered yet: **CPI** (`sol_invoke_signed_*`) - the
  recursive harness-dispatch one. After that, the BPF surface
  is feature-complete for the typical Hopper test workload.
- **`hopper-svm` Phase 2.1 - heap allocator wired in.**
  Adds `sol_alloc_free_` to the BPF engine. Bump-allocator
  semantics (matches upstream `agave-syscalls::SyscallAllocFree`):
  alloc returns monotonically-increasing 8-byte-aligned VM
  addresses inside the 32 KiB heap region at `MM_HEAP_START`;
  free is a no-op. Heap exhaustion returns null (0) without
  moving the cursor, so a subsequent alloc that fits can still
  proceed. Cursor lives on `BpfContext::heap_cursor` and resets
  to 0 at every fresh instruction (matches per-instruction
  allocator lifetime). New constants exposed: `HEAP_ALIGN = 8`,
  `HEAP_SIZE = 32 KiB`, `HEAP_VM_START = 0x300000000`. **6 new
  unit tests** pin: monotonic VM addresses with expected offsets
  (16, 16+24, etc.), 1-byte alloc rounds to 8, 9-byte rounds to
  16, free-is-noop (cursor unchanged after a free), exhaustion
  returns null and leaves cursor untouched (subsequent fitting
  allocs still succeed), zero-size alloc returns the cursor
  address without moving it (sentinel pattern), out-of-meter
  returns null without partial cursor movement.

  Not covered yet: crypto syscalls (`sol_keccak256_`,
  `sol_secp256k1_recover_`, `sol_blake3`), CPI
  (`sol_invoke_signed_*`).
- **`hopper-svm` Phase 2.1 - sysvar fetches wired in.**
  Adds `sol_get_clock_sysvar`, `sol_get_rent_sysvar`,
  `sol_get_epoch_schedule_sysvar`, `sol_get_last_restart_slot_sysvar`
  to the BPF engine. Each writes a fixed-size `#[repr(C)]`-shaped
  byte buffer that's wire-compatible with the upstream
  `solana_sdk::sysvar::*` structs:
  - `Clock` - 40 bytes (5 * 8-byte fields).
  - `Rent` - 24 bytes (u64 + f64 + u8 + 7-byte zero pad).
  - `EpochSchedule` - 40 bytes (2 * u64 + bool with 7-byte pad +
    2 * u64).
  - `LastRestartSlot` - 8 bytes (single u64).
  Sysvar state lives on `Sysvars` (extended this release with
  `EpochSchedule` + `LastRestartSlot` fields, defaulted to
  mainnet-typical values). The engine snapshots sysvars onto
  `BpfContext::sysvars` at instruction start so a program sees
  a consistent view even if the outer test code mutates the
  harness mid-chain. **6 new unit tests** pin canonical layout
  for each sysvar (specifically including the zero-padding
  bytes - a future change to `Rent` or `EpochSchedule` can't
  silently leak garbage into the wire format), short-buffer
  rejection, and out-of-meter short-circuit.

### Changed

### Pre-publication checklist

- LICENSE: Apache-2.0, present at repo root.
- CONTRIBUTING.md: see [CONTRIBUTING.md](CONTRIBUTING.md).
- SECURITY.md: see [SECURITY.md](SECURITY.md).
- All published crates have `homepage = "https://hopperzero.dev"`,
  version-pinned `documentation = "https://docs.rs/crate/<crate>/0.2.0"`, and a per-crate
  `README.md`.

## [0.1.0] - 2026-05-10

### Added

- First public release line for the Hopper framework, CLI, and public companion
  crates. The top-level package target is `hopper-lang` with library crate
  name `hopper`.
