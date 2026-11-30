# Feature accounts on November 30, 2026

`mainnet.json`, `devnet.json` and `testnet.json` are the reports printed by the workspace CLI. Each one is a single finalized `getMultipleAccounts` read of the known feature keys, with the cluster's genesis hash checked first.

```sh
hopper feature-gate --cluster mainnet --json > mainnet.json
hopper feature-gate --cluster devnet --json > devnet.json
hopper feature-gate --cluster testnet --json > testnet.json
```

Mainnet-beta reported Agave 4.4.2. Devnet and testnet reported 4.5.0-beta.0.

| Feature | Mainnet-beta | Devnet | Testnet |
|---|---|---|---|
| SIMD-0321 instruction-data pointer in `r2` | 410,400,000 | 446,688,000 | 388,028,256 |
| Virtual address space adjustments | 473,472,000 | 463,536,000 | 407,900,256 |
| Account-data direct mapping | 473,904,000 | 463,968,000 | 408,332,256 |
| SIMD-0449 direct account pointers | Absent | 474,768,000 | 418,268,256 |
| SHA-512 syscall | Absent | 471,744,000 | 416,540,256 |
| SIMD-0500 restriction on new sBPF v0 to v2 deployments | Unowned | Absent | 468,380,256 |
| SIMD-0049 remaining compute units | Absent | Absent | Absent |

On mainnet-beta the SIMD-0500 key (`B8JJXCy5amZyWG9r7EnUYLwzXSXTxG7GZ1qZ1qggo83g`) held a System-owned account with 0.01 SOL and no data. The report lists it as `unowned`. Before this change the CLI treated that owner as a malformed record and printed no mainnet report.

These are RPC observations at one finalized slot per cluster. They are not ledger proofs, and a later slot can differ. [Compatibility guide](../../docs/SOLANA_NETWORK.md)
