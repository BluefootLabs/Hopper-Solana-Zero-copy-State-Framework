# Hopper 0.6 validation

Hopper 0.6.0 went to crates.io on December 14, 2026. This page says what was
checked on the release commit, and what was checked again from the registry
after the upload.

| | |
| --- | --- |
| Release commit | `8a8ff82ec5e3485eec4ff40160341e02d5b627e7` |
| Tag | [`v0.6.0`](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/releases/tag/v0.6.0) |
| Packages | 29, uploaded in the order of [`release/publish-order.toml`](../release/publish-order.toml) |
| Versions | 25 at 0.6.0. `grillo-manifest`, `grillo-verifier` and `hopper-topology` at 0.2.0. `hopper-builtins` at 0.4.1 |
| License | Apache-2.0 on every package |

Upgrade the Hopper crates together.
[Moving to Hopper 0.6](MIGRATION_0_6.md) lists what changes in a program and
in its clients.

## Which version am I using?

These two lines give you this release:

```sh
cargo add hopper-lang@0.6.0 --rename hopper --features proc-macros
cargo install hopper-cli --version 0.6.0 --locked
```

`hopper --version` prints `hopper 0.6.0`. The `hopper-zero-copy-v1` label in
a generated IDL names the account serialization format, not the crate
version. `version = 1` on an account declaration versions that account's
layout. [Framework registry history](https://index.crates.io/ho/pp/hopper-lang) · [CLI registry history](https://index.crates.io/ho/pp/hopper-cli)

## What the registry holds

All 29 archives were downloaded from crates.io after the upload. Together
they are 3,889,340 bytes and 1,056 files.

- Each archive's SHA-256 is the checksum the crates.io index lists.
- Each is, byte for byte, the archive the package check built from the clean
  release commit before anything was uploaded.
- Each names the release commit in `.cargo_vcs_info.json`.

[The record](../audit/registry-publication-0.6.0-2026-12-14/registry.json)
has every checksum. You can run the download and the comparison yourself:

```sh
python scripts/check-published-archives.py audit/registry-publication-0.6.0-2026-12-14/registry.json
```

## A program built from the registry alone

The seeded counter of the framework comparison was copied into an empty
crate. That crate depends on `hopper-lang = "=0.6.0"` from crates.io and on
nothing in this repository.
[Its manifest and lock file](../audit/registry-publication-0.6.0-2026-12-14/consumer/Cargo.toml)
are in the record.

Built for sBPF v3 with platform-tools v1.57, the program is 3,160 bytes and
its SHA-256 is
`17a01cd9d76d4b4209dda1fb1ee057ac425a32bd70a823d60868bcb35a0414ce`. That is
the same file the comparison measured in this repository: 1,458 compute
units to create the counter and 167 to update it
([results](../bench/framework-comparison/results/results.json)). The
published numbers are the numbers of the published crates.

`cargo install hopper-cli --version 0.6.0 --locked` built the CLI from the
registry in an empty install root. That binary and the one built in this
repository wrote the same Python, TypeScript, Rust, Kotlin, C and Go clients
for one manifest, byte for byte.

## docs.rs

docs.rs built the API pages for all 28 library packages at their new
versions. `hopper-cli` is a binary package: docs.rs has a crate page for it
and no API pages, as it did for 0.5.0.
[The list](../audit/registry-publication-0.6.0-2026-12-14/docs-rs.json)
has every page.

## Checks on the release commit

- `cargo test --workspace`: 3,590 pass and none fail in 359 suites, with 447 ignored. The format check passes.
- Clippy over every target with warnings denied.
- The public API of each library against its last published version. That
  comparison set the three 0.2.0 versions.
- Miri: the 70 tests of the aliasing core under Tree Borrows.
- Kani: 1,346 proofs, none failing. 8 are in the runtime, 1,264 cover the
  native raw input and 74 cover the SPL layouts.
- The unsafe map: 1,090 sites, each with its safety comment.
- 969 links across 143 guides, 225 citations and 66 evidence bundles resolve
  and match their checksums.
- The package check: all 29 packages build their archive from a clean tree.

Miri and Kani ran on commit `a2f69f66`, four commits before the release.
Clippy and the API comparison ran on `8befd19f`, two commits before it. The
workspace's Rust sources and manifests are the same in all three, but for
one comment in the root manifest. The tests, the format check, the unsafe
map, the link, citation and evidence checks and the package check ran on the
release commit itself. [The receipt](../audit/registry-publication-0.6.0-2026-12-14/receipt.json)
lists each command and where it ran.

## On chain

Nothing in this release was deployed to mainnet. The devnet runs are dated
and each used the source of its day:

- December 13: the comparison vault and treasury, 7 finalized transactions,
  and all six compute unit figures equal to the test VM's.
  [Transactions and receipt](../audit/checked-calls-2026-12-13/README.md#on-devnet)
- December 3: 15 programs from one clean commit, 220 finalized transactions,
  109 of them refusals the runs expected.
  [The round's index](../audit/devnet-evidence-2026-12-03/README.md)

They were not repeated on the release commit.

## What this release does not have

- An independent security review. None has been made of any Hopper release.
- A hosted CI run. The three workflows started for the release commit and
  stopped within three seconds: "The job was not started because your
  account is locked due to a billing issue." Every check on this page ran on
  one developer machine.

[Release readiness](RELEASE_READINESS.md) tracks both.
[Earlier 0.5 validation](RELEASE_0_5_VALIDATION.md).
