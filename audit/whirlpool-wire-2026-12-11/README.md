# Two Whirlpool account layouts and a live Anchor subscriber

The same mainnet pool occupied 653 bytes at slots **350,580,573** and
**480,165,435**. Its address and discriminator match. The older IDL calls
a 32-byte reward field `authority`. The newer one calls it `extension` and
the program uses that space differently for each reward. The discriminator
alone cannot tell a reader which meaning applies.
[Orca's historical snapshot](https://github.com/orca-so/whirlpools/blob/044d08286c12eff1948b78f8cb692bb9e05ebdcd/legacy-sdk/whirlpool/tests/preload_account/migrate_repurpose_reward_authority_space/whirlpool.json) · [Current interpretation](https://github.com/orca-so/whirlpools/blob/044d08286c12eff1948b78f8cb692bb9e05ebdcd/programs/whirlpool/src/state/whirlpool.rs)

We imported the account definitions from Orca's published SDK versions
0.13.5 and 0.22.0 and selected the schema by snapshot. Hopper read the named
fields and wrote each account into a fresh buffer. Both outputs matched all
653 original bytes. The Anchor 0.29.0 and 0.32.1 account coders independently
decoded and re-encoded the same snapshots. The fixture IDLs contain the
original account, reward and trade definitions with documentation and
unrelated entries omitted. The receipt records the full IDL hashes.
[Historical IDL](https://cdn.jsdelivr.net/npm/@orca-so/whirlpools-sdk@0.13.5/dist/artifacts/whirlpool.json) · [Current IDL](https://cdn.jsdelivr.net/npm/@orca-so/whirlpools-sdk@0.22.0/dist/artifacts/whirlpool.json) · [Addresses, slots and hashes](provenance.json)

## Event delivery

A finalized mainnet transaction emitted a 121-byte `Traded` event for
this pool. On public devnet, a separate Hopper program decoded the trade
arguments and emitted the event by field name. An Anchor 0.32.1
`Program.addEventListener` callback received all ten fields for the submitted
signature. The finalized transaction contained a single program-data log
matching the mainnet payload byte for byte. The probe used **447 CU**,
including argument decoding and logging. This tests subscriber compatibility.
The exercise did not execute a swap or move pool assets.
[Original transaction](https://explorer.solana.com/tx/4gHv53JZhUGhENQz2pS9i7Kj9wXRCcwtPwJGY9mUouF7ictovHwq8y4kjeor2fGh7V9Vg7CrMpkaw3xNddfhiriy) · [Devnet transaction](https://explorer.solana.com/tx/5QSHdoZaqZjJeHmfbyBP355Bed1kpvwjBaBpFDr6qq2Jk1GywMhuQnmYUxnVWGz3SECZxWz4EPYA6CxQekhdSdCP?cluster=devnet) · [Subscriber receipt](subscriber-devnet.json)

## Reproduce

Run the Rust fixture from the framework root. The client check uses the two
published Anchor packages in a temporary directory.

```sh
cargo test --locked -p hopper-lang --features proc-macros --test declare_program_whirlpool
sdk=$(mktemp -d)
npm install --prefix "$sdk" --ignore-scripts @coral-xyz/anchor@0.32.1 anchor-old@npm:@coral-xyz/anchor@0.29.0
NODE_PATH="$sdk/node_modules" node audit/whirlpool-wire-2026-12-11/check-clients.cjs
```

To repeat delivery, start with a `hopper init` program that depends on this
checkout. Copy [the probe](emit-trade.rs) to `src/lib.rs` and the
[current schema](current-idl.json) to `idl/current.json`. Build with
platform-tools v1.57, sBPF v3 and LTO, then deploy to a fresh devnet address.
Use the deployment JSON containing `programId` and `signature`. The
subscriber checks the deployed bytes before and after the call.

```sh
NODE_PATH="$sdk/node_modules" node audit/whirlpool-wire-2026-12-11/subscribe.cjs \
  "$devnet_payer" "$deployment_json" "$probe_elf" "$new_receipt"
```
