# Marinade pause and resume across a loader upgrade

An immutable Pinocchio caller invoked Marinade's deployed program and a Hopper port of its pause and resume instructions at the same address on a private Agave 4.4.2 validator. Two Anchor 0.28.0 event listeners registered before the first call received all four successful transaction signatures through the upgrade. The original and replacement emitted identical 40-byte events. [Transactions, executable hashes and callbacks](upgrade.json) · [Client and assertions](client/replay.cjs)

| Instruction through the external caller | Original CU | Hopper CU | Result on both programs |
| --- | ---: | ---: | --- |
| Pause | 10,501 | 1,623 | Pause byte set, one `EmergencyPauseEvent` |
| Pause again | 8,871 | 1,357 | Custom 6075, state preserved |
| Resume with another signer | 9,196 | 1,336 | Custom 6078, state preserved |
| Resume | 10,499 | 1,623 | Pause byte cleared, one `ResumeEvent` |
| Resume again | 8,768 | 1,360 | Custom 6076, state preserved |

The starting account came from finalized mainnet slot 480,542,395. The client used SDK 6.1.0's own IDL to decode and re-encode its 647-byte serialized prefix. For local genesis it substituted a fresh pause authority and preserved the rest of the 2,616-byte allocation, the program owner and 23,280,517 lamports. Each successful instruction changed one byte. After each refusal the client checked the entire account and confirmed the transaction contained zero program-data event logs. [Source snapshot](state-rpc.json) · [Upstream checks, compiler settings and SDK integrity](provenance.json)

The port imports the state overlay and both event types from the SDK. It checks the original account discriminator, owner, signature, write privilege, pause authority, current state and remaining-account count. It also validates canonical Borsh booleans and the variable-width enum at the end of the stored state before writing. The executable comparison in this test covers these two operations. [Hopper port](port/src/lib.rs) · [Independent caller](caller/src/lib.rs) · [Marinade's two handlers](https://github.com/marinade-finance/liquid-staking-program/blob/5948b2f5f479671070f327d36917ea780c89012f/programs/marinade-finance/src/instructions/admin/emergency_pause.rs)

## Reproduce

We rebuilt the port and caller from the archived Rust sources and lockfiles. Both executable hashes matched the first run. On a fresh ledger with a new local pause authority, all ten transactions reproduced the instruction bytes, CU and outcomes. The Anchor listeners received the same four event payloads. [Second upgrade receipt](rebuild-upgrade.json)

From this directory, use cargo-build-sbf 4.4.0, platform tools v1.57, Agave 4.4.2 and the locked Node client. The executable dump is a public read. The replay sends transactions to its own loopback validator. If Marinade upgrades its public program, supply the historical image whose SHA-256 is recorded in the receipt.

```sh
npm ci --prefix client --ignore-scripts
python prepare-idl.py
for crate in port caller; do
  cargo-build-sbf --tools-version v1.57 --arch v3 --lto \
    --manifest-path "$crate/Cargo.toml" --sbf-out-dir "$PWD/bin" -- --locked
done
solana program dump --url https://api.mainnet-beta.solana.com \
  MarBmsSgKXdrN1egZf5sqe1TMai9K1rChYNDJgjq7aD original.so
node client/replay.cjs original.so bin/marinade_pause_port.so \
  bin/marinade_pause_caller.so state-rpc.json local-replay.json
```
