# hopper-token-2022

Hopper-owned Token-2022 builders plus extension screening helpers. The
extension-aware companion to [`hopper-token`](https://crates.io/crates/hopper-token).

[![Crates.io](https://img.shields.io/crates/v/hopper-token-2022.svg)](https://crates.io/crates/hopper-token-2022)
[![Docs.rs](https://img.shields.io/docsrs/hopper-token-2022)](https://docs.rs/crate/hopper-token-2022)

Part of the **[Hopper](https://hopperzero.dev)** framework.

## What this crate ships

- **Instruction builders** - `Transfer`, `MintTo`, `Burn`, `CloseAccount`,
  `Approve`, `Revoke`, `InitializeAccount` retargeted at the Token-2022
  program, and the `checked` module with the shared checked set
  (`TransferChecked`, `MintToChecked`, `BurnChecked`, `ApproveChecked`,
  `SetAuthority`, `FreezeAccount`, `ThawAccount`, `InitializeMultisig2`,
  `InitializeImmutableOwner`, `GetAccountDataSize`, `AmountToUiAmount`,
  `UiAmountToAmount`, `WithdrawExcessLamports`, and the rest), sent with
  `invoke_on(TokenProgram::Token2022, ..)` or `invoke_for_owner(..)`.
- **Extension instructions** - `extension_instructions` carries Token-2022 extension instructions including `CreateNativeMint`,
  `InitializeNonTransferableMint`, `Reallocate`, and the transfer fee,
  default account state, memo transfer, interest bearing, CPI guard,
  permanent delegate, transfer hook, metadata / group / group member
  pointer, scaled UI amount, pausable, permissioned burn, and mint close
  authority families (initializers, updates, and toggles), each with
  direct, PDA-signed, and multisig entry points. Their bytes and metas are
  checked against the canonical `spl-token-2022-interface` constructors.
- **Metadata and group instructions** - `metadata_instructions` (new in 0.5) carries the token-metadata interface
  (`InitializeTokenMetadata`, `UpdateMetadataField`, `RemoveMetadataKey`,
  `UpdateMetadataAuthority`, `EmitTokenMetadata`) and the token-group
  interface (`InitializeTokenGroup`, `UpdateTokenGroupMaxSize`,
  `UpdateTokenGroupAuthority`, `InitializeTokenGroupMember`). `invoke()`
  targets Token-2022; `invoke_on_program` targets any program that
  implements the interface. The payload is encoded on the stack, 512 bytes
  at most.
- **Confidential-transfer instructions** - `confidential_instructions` (new in 0.5) carries the fifteen sub-instructions of instruction
  27. Ciphertexts, keys, and proofs are made off chain and carried as
  bytes; a `ProofLocation` names where each proof is, and the builder
  orders the sysvar, context-state, authority, and multisig accounts the
  way the processor reads them.
- **Extension screening** - fail-closed `check_safe_token_2022_mint`,
  `check_no_transfer_fee`, `check_no_permanent_delegate`,
  `check_no_confidential_transfer`, `check_no_transfer_hook`,
  `check_transferable`. The blanket safety gate validates the full TLV stream,
  permits only reviewed metadata and group extensions, and rejects unknown,
  duplicate, or malformed entries.
- **Extension readers** - `read_transfer_fee_config`, `read_transfer_hook`,
  `check_transfer_hook_program`. Zero-copy TLV scanners over the mint or
  token-account extension area.

## Mint creation

`MintPlan` binds exact allocation to the thirteen fixed-size extension
initializers: transfer fee, mint close authority, non-transferable, permanent
delegate, transfer hook, metadata pointer, default account state, interest
bearing, scaled UI amount, pausable, group pointer, group member pointer,
and permissioned burn (the last seven were added in 0.5). It initializes extensions before
`InitializeMint2`, uses live rent, and supports prefunded and PDA mints.
`check_space` rejects both smaller and larger allocations than the plan.

The plan rejects duplicate extensions and invalid configuration before creation.
It does not infer extension semantics, initialize variable-length metadata,
create token accounts, or mint supply. Propagate errors from the multi-CPI
sequence so the enclosing instruction rolls back earlier work.

The original mint plan shipped in 0.3.1; the expanded extension set and new instruction families described above are included in 0.5. See the [Token-2022 guide](https://hopperzero.dev/docs/token-2022) for
complete examples and the distinction between readers, constraints, and creation.

## When to reach for this

Anything that accepts user-supplied Token-2022 mints. The extension family
adds attack surface that legacy SPL Token doesn't have. Hopper's screeners
let a DEX or lending market reject mints with transfer hooks, transfer fees,
permanent delegates, confidential transfers, new unreviewed semantics, or a
malformed extension envelope in one line.

```rust
use hopper::prelude::*;

mint_account.check_owned_by(&hopper::token_2022::TOKEN_2022_PROGRAM_ID)?;
let mint_data = mint_account.try_borrow()?;
hopper::hopper_token_2022::check_safe_token_2022_mint(&mint_data)?;
```

See [`examples/hopper-token-2022-transfer-hook`](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-token-2022-transfer-hook/src/lib.rs)
for an end-to-end transfer-hook validation pattern.

The raw byte screeners do not prove account ownership, expected mint identity,
or caller authority. Check those separately as the example checks ownership.

Versioned API docs: <https://docs.rs/crate/hopper-token-2022>.

Support: `solanadevdao.sol` / `F42ZovBoRJZU4av5MiESVwJWnEx8ZQVFkc1RM29zMxNT`.

License: Apache-2.0.

## Transfer-hook lists and token batches (0.5)

`hook::ExtraAccountMetaList::unpack` selects the Execute discriminator and
checks the declared TLV value length before exposing entries. Resolution
supports literal addresses and PDAs with literal, instruction-data, and
account-key seeds; account-data seeds and pubkey-data entries still require
explicit application resolution. Validate the list account's owner and PDA
before trusting it. Resolution returns errors for reserved kinds and invalid
seed bounds, and leaves the output buffer unchanged on failure.

In the 0.6 source workspace, `list.execute_key_requirements()?` inspects the
entire Execute list before an amount is known. If both `amount` and
`account_data` are false, the five base keys, hook program and current list
determine the extra keys. If `amount` is true, a PDA recipe reads at least one
byte of the amount. If `account_data` is true, resolution must read the account
bytes requested by a recipe. References to earlier extra keys carry their
input dependencies forward. Invalid or forward references return an error.
If the mint, hook configuration or base keys change, analyze the new inputs.
A transfer still needs the requested privileges and the hook's approval.

Run `hopper-topology hook-inputs execute-TLV.bin` on the raw binary data
of the mint's validated extra-account-metas account. The command prints
`entries`, `requiresAmount` and `requiresAccountData` as JSON. The SPL
interface's four-entry test list yields `4`, `true` and `false` respectively.

`TokenBatch` uses fixed-capacity buffers and at most 255 data bytes per inner
instruction. It permits account reuse across instructions while rejecting
repeated writable accounts within one instruction. Send larger payloads or
instructions requiring intentional writable aliases through the appropriate
individual API. A failed push leaves the batch unchanged.
