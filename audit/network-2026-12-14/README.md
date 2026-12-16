# Feature accounts on December 14, 2026

`mainnet.json`, `devnet.json` and `testnet.json` are the reports printed by the published 0.6.0 CLI. Each one is a single finalized `getMultipleAccounts` read of the known feature keys, with the cluster's genesis hash checked first.

```sh
hopper feature-gate --cluster mainnet --json > mainnet.json
hopper feature-gate --cluster devnet --json > devnet.json
hopper feature-gate --cluster testnet --json > testnet.json
```

The reads were taken at mainnet-beta slot 481,589,486, devnet slot 533,144,769 and testnet slot 476,367,499.

| Feature | Mainnet-beta | Devnet | Testnet |
|---|---|---|---|
| SIMD-0312 `CreateAccountAllowPrefund` | 422,928,004 | 454,464,000 | 406,604,256 |
| SIMD-0268 CPI nesting depth of eight | Unowned | Absent | Absent |
| SIMD-0321 instruction-data pointer in `r2` | 410,400,000 | 446,688,000 | 388,028,256 |
| SIMD-0339 CPI account-info limit of 255 | 403,056,000 | 435,456,000 | 385,868,256 |
| SIMD-0385 transaction version 1 | 447,120,000 | 492,480,000 | 437,276,256 |
| SIMD-0433 program data sized to the ELF | 480,384,000 | 528,336,000 | 467,084,260 |
| SIMD-0437 rent of 2,575 lamports per byte | 479,520,000 | 527,904,000 | 466,652,256 |
| SIMD-0437 rent of 1,322 lamports per byte | Unowned | Absent | Absent |
| SIMD-0449 direct account pointers | 476,064,000 | 474,768,000 | 418,268,256 |
| SIMD-0459 syscall parameter address restrictions | 429,840,000 | 462,240,000 | 407,468,256 |
| Virtual address space adjustments | 473,472,000 | 463,536,000 | 407,900,256 |
| sBPF v3 deployment and execution | 428,976,000 | 461,808,000 | 406,604,256 |
| SIMD-0500 restriction on new sBPF v0 to v2 deployments | 479,952,000 | 528,768,000 | 468,380,256 |
| SHA-512 syscall | 476,496,000 | 471,744,000 | 416,540,256 |
| SIMD-0529 modular exponentiation syscall | Unowned | Absent | Absent |
| SIMD-0565 secp256r1 syscalls | Absent | Absent | Absent |
| SIMD-0567 associated token account program | Unowned | Absent | Absent |
| SIMD-0049 remaining compute units | Unowned | Absent | Absent |
| SIMD-0194 rent exemption threshold | 407,376,000 | 441,936,000 | 386,300,256 |
| Account-data direct mapping | 473,904,000 | 463,968,000 | 408,332,256 |

Three rows changed since [December 1](../network-2026-12-01/README.md). SIMD-0500 activated on mainnet-beta at slot 479,952,000 and on devnet at slot 528,768,000. The SHA-512 syscall activated on mainnet-beta at slot 476,496,000. The SIMD-0049 key on mainnet-beta now holds an account the Feature program does not own, which the report lists as `unowned`. The report names 20 keys where the December 1 report named 13.

`rent.json` holds each cluster's answers to `getGenesisHash`, `getSlot`, `getVersion` and `getMinimumBalanceForRentExemption` for 0 and 1,000 bytes, at finalized commitment. They were read at mainnet-beta slot 481,590,957, devnet slot 533,146,113 and testnet slot 476,368,990. All three clusters reported Agave 4.5.0, 329,600 lamports for an empty account and 2,904,600 for 1,000 bytes, which is 2,575 lamports per byte.

These are RPC observations at one finalized slot per cluster. They are not ledger proofs, and a later slot can differ. [Compatibility guide](../../docs/SOLANA_NETWORK.md)
