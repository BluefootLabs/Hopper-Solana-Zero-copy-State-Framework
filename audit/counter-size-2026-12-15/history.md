# PDA counter history

The [0.6.0 receipt](release.json) is from the release tag. The first row repeats it under the same toolchain as the other rows, including the Agave 4.5 rent schedule. Each link includes the ELF hash and build settings.

## Address hashed

| Measurement | ELF bytes | Create CU | Update CU | Account bytes | Minimum lamports |
|---|---:|---:|---:|---:|---:|
| [0.6.0 on Agave 4.5](../agave-4.5-2026-12-14/results.json) | 3,360 | 1,448 | 328 | 25 | 393,975 |
| [12-byte header](../header12-2026-12-14/results.json) | 3,352 | 1,447 | 328 | 21 | 383,675 |
| [11-byte header](../header11-2026-12-14/dispatch/results.json) | 3,344 | 1,447 | 328 | 20 | 381,100 |
| [Fixed header](../fixed-header-2026-12-15/results.json) | 3,344 | 1,447 | 328 | 20 | 381,100 |
| [Binary reductions](../binary-size-2026-12-15/results.json) | 3,256 | 1,447 | 328 | 20 | 381,100 |
| [Current](results.json) | 3,240 | 1,447 | 328 | 20 | 381,100 |

## Authority stored, any bump

| Measurement | ELF bytes | Create CU | Update CU | Account bytes | Minimum lamports |
|---|---:|---:|---:|---:|---:|
| [0.6.0 on Agave 4.5](../agave-4.5-2026-12-14/results.json) | 3,160 | 1,458 | 167 | 57 | 476,375 |
| [12-byte header](../header12-2026-12-14/results.json) | 3,152 | 1,457 | 167 | 53 | 466,075 |
| [11-byte header](../header11-2026-12-14/dispatch/results.json) | 3,144 | 1,457 | 167 | 52 | 463,500 |
| [Fixed header](../fixed-header-2026-12-15/results.json) | 3,136 | 1,457 | 166 | 51 | 460,925 |
| [Binary reductions](../binary-size-2026-12-15/results.json) | 3,048 | 1,457 | 166 | 51 | 460,925 |
| [Current](results.json) | 3,032 | 1,457 | 166 | 51 | 460,925 |

The stored version records a 32-byte authority at creation and compares the signer with it on updates. Its shorter header saves one byte. Both variants verify the PDA at creation. The quoted-rent and canonical-bump variants have separate creation rules and separate rows in [the results](results.json).
