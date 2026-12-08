# Hopper Manager

## Current Model

Hopper Manager is the program-level inspection surface built into
`hopper-cli`. Today it is manifest-centric: point it at a manifest on disk.
`hopper fetch <program-id>` / `hopper manager fetch <program-id>` can read only
the legacy `MANIFEST_SEED` PDA when an application has provisioned one with its
own publisher; Hopper ships no generic publisher for that PDA.

That makes Manager the operational layer of Hopper's state-contract model,
not a separate product bolted on after the fact.

## What the Manager Does

Given a `ProgramManifest`, Hopper Manager can:

1. **Summarize** a program's layouts, instructions, policies, events, and contexts.
2. **Identify** a headered account's layout from supplied raw bytes.
3. **Decode** every field of a matching headered account with type-aware formatting.
4. **Inspect** layout fingerprints, segment metadata, and receipt payloads.
5. **Compare** before/after account states against manifest metadata.
6. **Simulate** instruction requirements from manifest-declared accounts, args, and policies.
7. **Invoke** an instruction: build it from its manifest row, then print it, simulate it or send it.
8. **Explore interactively** through the TUI.

## CLI Command Reference

`hopper manager` is a subcommand family:

```bash
hopper manager summary <manifest>
hopper manager identify <manifest> <hex>
hopper manager decode <manifest> <hex>
hopper manager instruction <manifest> <tag|name>
hopper manager layouts <manifest>
hopper manager policies <manifest>
hopper manager events <manifest>
hopper manager fingerprints <manifest>
hopper manager compat <manifest> <hex-old> <hex-new>
hopper manager receipt <hex-64-or-72-bytes>
hopper manager explain <manifest>
hopper manager diff <manifest> <hex-before> <hex-after>
hopper manager simulate <manifest> <instruction>
hopper manager invoke <program-id> <instruction> [options]
hopper manager crank list <manifest>
hopper manager crank run <manifest> [options]
hopper manager fetch <program-id> [--rpc <url>]
hopper manager interactive <manifest>
```

Related commands outside the `manager` family:

```bash
hopper fetch <program-id> [--rpc <url>] [--json]
hopper explain context <manifest> [--type <ContextName>]
hopper interactive <manifest>
```

Manifest arguments accept inline JSON or `@path/to/file.json`. The current
`identify`, `decode`, and byte-diff paths require Hopper's 16-byte header and do
not identify compact `[disc][body]` accounts; use a generated compact client or
the compact manifest offsets for those bytes.

## Typical Workflows

### Start from a local manifest

```bash
hopper manager summary @hopper.manifest.json
hopper manager layouts @hopper.manifest.json
hopper manager instruction @hopper.manifest.json deposit
```

### Decode supplied account bytes against a known schema

```bash
hopper manager identify @hopper.manifest.json <hex-data>
hopper manager decode @hopper.manifest.json <hex-data>
hopper manager diff @hopper.manifest.json <hex-before> <hex-after>
```

### Read an application-provisioned legacy manifest PDA

```bash
hopper fetch <program-id>
hopper manager fetch <program-id>
```

These commands do not read Program Metadata IDL records and do not imply that
the program published a legacy manifest PDA. Start from a checked-in manifest
unless application-specific tooling created that PDA.

### Call an instruction

```bash
hopper manager invoke <program-id> pay \
  --manifest hopper.manifest.json \
  --account publisher=<address> \
  --account press=<address> \
  --group titles=book:<address>,author:<address> \
  --group titles=book:<address>,author:<address> \
  --arg cap=5000 \
  --print
```

`invoke` builds one instruction from its row in the manifest. The row has the
discriminator, the encoding of each argument, the order and flags of the
accounts, their seeds and the account groups. The command line carries the
values and nothing else. That call, against the press in
[`bench/account-groups`](../bench/account-groups/README.md), prints:

```text
-- hopper manager invoke --
program id    : EWn7dE93GeQJu72WEkEmC5MZpm5FhiJzkcJEf1xpRdWP
instruction   : pay (tag 0)
accounts      : 6 metas
  [0] publisher                writable=false signer=true 4vJ9JU1bJJE96FWSJKvHsmmFADCg4gpZQff4P3bkLKi
  [1] press                    writable=true signer=false 8qbHbw2BbbTHBW1sbeqakYXVKRQM8Ne7pLK7m6CVfeR
  [2] titles[0].book           writable=true signer=false gBxS1f6uyyGPuW5MzGBukidSb71jdsCb5fZaoSzULE5
  [3] titles[0].author         writable=true signer=false k7FaK87WHGVXzkaoHb7CdVPgkKDQhZ29VLDeBVbDfYn
  [4] titles[1].book           writable=true signer=false p2Yicb86aZig616Eav2VWG9vuXR5mEqhtzshZYBxzsV
  [5] titles[1].author         writable=true signer=false swqrv48gsrwpBFbftEwnP2vB4jckpvfGJfXkwaniLCC
instruction data: 9 bytes
  hex         : 008813000000000000
```

What each flag takes:

- **`--arg name=value`** is read by the argument's type. `42`, `-7`, `0x2a`
  and `1_000` are integers, and one the type cannot hold is refused. `true`
  and `false` are booleans. An address is base58. A string is the text. A
  vector is `a,b,c`. An option that is not set is `none`, or left out. Bytes
  are `hex:..`, `base58:..`, `base64:..` or `utf8:..`, which is also how a
  type the manifest only gives a size for is written.
- **`--account name=<address>`** is one of the instruction's own accounts. An
  account whose seeds the manifest gives is derived when you do not pass it: a
  literal, constant bytes, another account of the instruction, an integer
  argument. So is an account under another program, where the manifest has
  an address recipe for it: a wallet's token account comes from the wallet
  and the mint. Pass it anyway and your address is sent. If the seeds derive
  a different one, a note says so. An account the manifest gives an `address`,
  such as `system_program`, is filled in the same way, and a note says so
  when you pass another. The printout marks an address it filled in with
  `(derived)` or `(fixed)`.
- **`--account name=none`** leaves out an account the program can do
  without, one its context takes as an `Option`. On the wire that is the
  program's own address, read-only and unsigned, and the printout marks it
  `(left out)`. Say nothing of such an account and it is left out too,
  unless its seeds find it. Then it is passed, and `none` is how you leave
  it out. An account seeded by one that is left out is derived from the
  program's address, because that is what the program reads in the slot.
- **`--group field=name:<address>,..`** is one group of an account-group
  field. Repeat it once for each group, in order. A count the program would
  refuse is refused here. An account the group's row gives an `address` can
  be left out of the group. It is filled in and marked `(fixed)`.
- **`--remaining <address>`** is one remaining account. `:w` after the
  address passes it writable, `:s` as a signer, `:ws` both. The manifest
  bounds how many there can be.
- **`--signer <keypair.json>`** adds a keypair. The first one pays the fee,
  and with none the Solana CLI's default keypair does. An address written
  `@keypair.json` is that keypair's address, and the keypair signs.
- **`--print`** stops once the instruction is built: no RPC call, and no
  keypair is read. **`--dry-run`** simulates the transaction and prints its
  logs. With neither, it is sent.

The flags are the row's, with the two changes every generated client
makes. An account that is left out is read-only and signs nothing. An
account the row declares writable goes out read-only when the instruction
says everything it changes, bytes and balances, and the account is in
neither list. See [An account the write set
clears](CLIENT_GENERATION.md#an-account-the-write-set-clears).

Two things are left to you. A seed that is a constant whose bytes the
manifest does not carry cannot be derived, and the error names the seed. And
the transaction is a legacy one: no lookup tables, and a call that does not
fit in 1,232 bytes is refused.

A manifest exported before the rows carried an `address` has none for a
program or sysvar account. With one of those, pass it: `--account
system_program=11111111111111111111111111111111`.

`hopper manager crank list <manifest>` shows the instructions whose
`capabilities` contain `"Crank"`. `crank run` sends each of them on an
interval, signed by one keypair. It builds the accounts the way `invoke`
does, and runs without an optional account it has no way to find.

### Explore interactively

```bash
hopper manager interactive @hopper.manifest.json
hopper explain context @hopper.manifest.json
```

## Illustrative output: Account Identification

The fingerprints in this example are placeholders, not generated evidence.

```
=== Account Identification ===
  Data size    : 57 bytes
  Header disc  : 1
  Header ver   : 1
  Layout ID    : a1b2c3d4e5f60718

  MATCH: Vault v1
  Expected size: 57 bytes
  Fields       : 3

Use 'hopper manager decode' to see field values.
```

## Illustrative output: Program Summary

The fingerprints in this example are placeholders, not generated evidence.

```
Program: hopper_registry v0.3.0

Layouts (3):
  Vault      v1  disc=1  57 bytes   fingerprint=a1b2c3d4e5f60718
  VaultV2    v2  disc=1  73 bytes   fingerprint=b2c3d4e5f6071829
  Config     v1  disc=2  43 bytes   fingerprint=c3d4e5f607182930

Instructions (4):
  0  init_vault      accounts=3  caps=CreatesAccount
  1  deposit         accounts=2  caps=MutatesState,MutatesTreasury
  2  withdraw        accounts=2  caps=MutatesState,MutatesTreasury
  3  update_config   accounts=2  caps=MutatesState,ModifiesAuthority

Policies (2):
  TREASURY_WRITE      Authority + Snapshot + Conservation + Invariants
  AUTHORITY_CHANGE     Authority + CpiGuard + PostMutationCheck + InvariantCheck

Compatibility:
  Vault v1 -> v2: append-safe, backward-readable
```

## Schema Requirements

Hopper Manager depends on:

- **Hopper Manifest** for layout definitions and instruction metadata
- **hopper-schema** types for decoding, compatibility, and migration
- **Field maps + layout info** for manager-readable runtime metadata

The manifest is the bridge between raw bytes and meaningful state.
Without a manifest, Hopper can still do header-level analysis with
`hopper inspect` and `hopper explain`. With a manifest, Manager delivers
field-level decoding, instruction metadata, policies, contexts, and
semantic program summaries.

## Architecture

```
                    ┌─────────────────────┐
                    │   hopper manager    │
                    │  subcommand family  │
                    └──────────┬──────────┘
                               │
              ┌────────────────┼────────────────┐
              │                │                │
    ┌─────────v─────┐ ┌───────v───────┐ ┌──────v──────┐
    │  Manifest     │ │  Account      │ │  Receipt    │
    │  Loader       │ │  Decoder      │ │  Decoder    │
    └─────────┬─────┘ └───────┬───────┘ └──────┬──────┘
              │                │                │
    ┌─────────v─────────────────v────────────────v──────┐
    │              hopper-schema                        │
    │  ProgramManifest, ManagerMetadata, decode_*      │
    └──────────────────────────────────────────────────┘
```

The Manager is a CLI subcommand family that coordinates existing schema
primitives into a unified operational interface. It adds no new
dependencies and reuses the same decode, compare, explain, and clientgen
metadata that power the rest of the Hopper CLI.

## Value Proposition

Hopper Manager makes Hopper:

- **Easier to inspect than raw cast frameworks** -- load a program, see everything
- **More operable than hex-dump tooling** -- structured decode, not guesswork
- **More production-friendly than schema-light frameworks** -- compatibility and receipts are built in
- **More coherent than fragmented toolchains** -- one manifest-driven surface for the whole lifecycle

When a protocol team can run `hopper manager` and instantly understand
every layout, every instruction, every policy, and every receipt in
their program, Hopper becomes operationally legible in a way most
Solana frameworks still are not.
