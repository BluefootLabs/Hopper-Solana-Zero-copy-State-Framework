# Feature accounts on December 1, 2026

`mainnet.json`, `devnet.json` and `testnet.json` are the reports printed by the workspace CLI. Each one is a single finalized `getMultipleAccounts` read of the known feature keys, with the cluster's genesis hash checked first.

```sh
hopper feature-gate --cluster mainnet --json > mainnet.json
hopper feature-gate --cluster devnet --json > devnet.json
hopper feature-gate --cluster testnet --json > testnet.json
```

The reads were taken at mainnet-beta slot 476,266,331, devnet slot 528,395,033 and testnet slot 471,089,881.

| Feature | Mainnet-beta | Devnet | Testnet |
|---|---|---|---|
| SIMD-0385 transaction version 1 | 447,120,000 | 492,480,000 | 437,276,256 |
| SIMD-0449 direct account pointers | 476,064,000 | 474,768,000 | 418,268,256 |
| SIMD-0312 `CreateAccountAllowPrefund` | 422,928,004 | 454,464,000 | 406,604,256 |
| SIMD-0321 instruction-data pointer in `r2` | 410,400,000 | 446,688,000 | 388,028,256 |
| Virtual address space adjustments | 473,472,000 | 463,536,000 | 407,900,256 |
| Account-data direct mapping | 473,904,000 | 463,968,000 | 408,332,256 |
| SHA-512 syscall | Pending | 471,744,000 | 416,540,256 |
| SIMD-0500 restriction on new sBPF v0 to v2 deployments | Unowned | Absent | 468,380,256 |
| SIMD-0049 remaining compute units | Absent | Absent | Absent |

Two rows changed since [November 30](../network-2026-11-30/README.md). SIMD-0449 activated on mainnet-beta at slot 476,064,000, the first slot of the epoch these reads fall in. The SHA-512 key on mainnet-beta is now a feature account that has not activated, which the report lists as `pending`.

These are RPC observations at one finalized slot per cluster. They are not ledger proofs, and a later slot can differ. [Compatibility guide](../../docs/SOLANA_NETWORK.md)
