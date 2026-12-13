# A Whirlpool fee change through a loader upgrade

An immutable Pinocchio program invoked Orca's `set_fee_rate` on a disposable Agave 4.4.2 validator. An Anchor 0.32.1 account subscriber stayed attached while the loader replaced the original program with a Hopper implementation of this instruction. The subscriber decoded fee rates of **123, 10,000 and 123**. Both programs produced identical pool bytes for the same instruction. [Transactions, executable hashes and callbacks](upgrade.json)

| External CPI transaction | Original CU | Hopper CU | Checked outcome |
| --- | ---: | ---: | --- |
| Set the fee to 123 | 5,433 | 1,440 | Exactly the fee field changed |
| Set the fee to 65,535 | 4,841 | 1,428 | Custom error 6028, pool preserved |
| Use another signing authority | 5,604 | 1,413 | Custom error 2012, pool preserved |

The 653-byte starting pool comes from Orca's slot 350,580,573 fixture. The test uses its real address and config address, a generated local fee authority, and 15,000,000 local lamports per account. The original program restored the historical pool bytes before the upgrade. The driver verified the installed executable, the caller's revoked upgrade authority, account owners, balances and expected bytes. One Anchor subscription spanned all seven invocations. The callback observes account state. The earlier `Traded` receipt covers event decoding separately. [Pool and SDK provenance](../whirlpool-wire-2026-12-11/provenance.json) · [Earlier event replay](../whirlpool-wire-2026-12-11/README.md)

The Hopper fixture imports the fee instruction and account types from Orca's SDK 0.22.0 IDL. It checks the declared address, discriminators, account ownership, signer, config relationship, fee authority, writability and rate limit before it mutates the checked field. The scope is one instruction. The downloaded original program account includes loader padding, so its recorded length is unsuitable for a code-size comparison. [Hopper implementation](port/src/lib.rs) · [Immutable caller](caller/src/lib.rs) · [Upstream account definitions](https://github.com/orca-so/whirlpools/blob/044d08286c12eff1948b78f8cb692bb9e05ebdcd/programs/whirlpool/src/state/whirlpool.rs)

## Reproduce

Rebuilding the caller and Hopper program from these checked-in fixture paths reproduced both executable hashes. A second complete replay matched the seven instruction outcomes, transaction CU, pool hashes and three decoded fee updates. [Rebuilt-program receipt](rebuild-upgrade.json)

From the repository root, use cargo-build-sbf 4.4.0, platform-tools v1.57, the Agave 4.4.2 CLI and test validator, and Node with the locked client. Supply the original program image with SHA-256 `c422b22f3eefe86dd55878a4f505b9c68c26e241dc96af1573ca032b24b8ee3f`. Reading the current public program yields the same input only while its deployed bytes and allocation match this hash.

```sh
study=audit/whirlpool-fee-upgrade-2026-12-11
out=target/whirlpool-fee-replay
mkdir -p "$out/bin"
cargo build-sbf --tools-version v1.57 --arch v3 --lto --manifest-path "$study/port/Cargo.toml" --sbf-out-dir "$out/bin" -- --locked
cargo build-sbf --tools-version v1.57 --arch v3 --lto --manifest-path "$study/caller/Cargo.toml" --sbf-out-dir "$out/bin" -- --locked
npm ci --prefix "$study/client"
NODE_PATH="$PWD/$study/client/node_modules" node "$study/replay.cjs" \
  "$out/original.so" "$out/bin/whirlpool_fee_port.so" "$out/bin/whirlpool_fee_caller.so" \
  audit/whirlpool-wire-2026-12-11/historical.bin "$out/upgrade.json"
```
