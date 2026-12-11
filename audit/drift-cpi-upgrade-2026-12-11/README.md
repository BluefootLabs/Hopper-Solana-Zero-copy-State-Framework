# An external caller and two subscribers across a faucet upgrade

A Pinocchio 0.12.0 program sent Drift's `mintToUser(513)` to the original
faucet and then to Hopper at the same address. We removed the caller's
upgrade authority before the first mint and verified its executable again
after the second. The published Drift SDK generated the same sixteen bytes
for both calls. Agave recorded the same three programs at invocation depths
one, two and three. [Caller source](caller/src/lib.rs) · [Transaction and account receipt](upgrade.json)

| On Agave 4.4.2, local ledger | Before upgrade | After upgrade |
| --- | ---: | ---: |
| Whole mint transaction, including Pinocchio and SPL Token | 7,710 CU | 3,083 CU |
| Tokens minted by the transaction | 513 | 513 |
| Balance delivered to the account listener | 513 | 1,026 |

One confirmed account subscription stayed attached to the recipient, and one
confirmed log subscription stayed attached to the faucet. For each mint the
driver matched the account callback's slot and data hash to the account read,
and the log callback's signature, slot and complete log sequence to the
confirmed transaction. The config, mint and token account kept their data,
owners and lamports through the loader upgrade. The SDK then transferred mint
authority back to the admin.

The receipt covers this version of the Drift faucet and its SPL token-account
and transaction-log subscribers. Drift's mint instruction has no Anchor
application event. The separate Whirlpool receipt covers delivery to an
Anchor event listener. [Whirlpool event test](../whirlpool-wire-2026-12-11/README.md)

## Reproduce

Use the reference ELF and Hopper port identified by SHA-256 in the receipt.
Install `@drift-labs/sdk@2.163.0-beta.0` in the Node module search path and
put Agave 4.4.2's `solana` and `solana-test-validator` on PATH. From the
framework root run the commands below. The driver starts a new local ledger
with a disposable payer.

```sh
cargo build-sbf --tools-version v1.57 --arch v3 --lto \
  --manifest-path audit/drift-cpi-upgrade-2026-12-11/caller/Cargo.toml \
  --sbf-out-dir target/drift-caller -- --locked
node audit/port-verification-2026-12-11/upgrade-drift.cjs \
  reference.so hopper.so fresh-receipt.json target/drift-caller/drift_mint_caller.so
```
