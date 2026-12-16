# Platform-tools v1.58 trial

[All peer measurements](scorecard.md) · [Retained baseline and build settings](../README.md)

The default backend in cargo-build-sbf 4.6.0 saved 8 bytes on the vault
and 136 on the treasury. It raised four instruction costs and lost the
treasury deposit tie. The retained compiler is v1.57. Both builds used
sBPF v3 and ran under Agave 4.5.0.

| Hopper measurement | v1.57 | v1.58 |
|---|---:|---:|
| Vault bytes | 6,352 | 6,344 |
| Vault deposit CU | 1,235 | 1,236 |
| Vault close CU | 120 | 121 |
| Treasury bytes | 18,392 | 18,256 |
| Treasury deposit CU | 1,217 | 1,218 |
| Create proposal CU | 1,538 | 1,537 |
| Execute proposal CU | 219 | 218 |
| Remove member CU | 189 | 193 |
| Substrate counter bytes | 4,680 | 4,664 |

To reproduce this trial, pass `--platform-tools v1.58 --allow-regression`
and a separate output directory to the [comparison](../../../bench/framework-comparison/README.md).
The final rebuild repeated the same 28 flows and the same local measurements.
