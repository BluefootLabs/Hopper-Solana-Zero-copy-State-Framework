# Fixed accounts on platform-tools v1.58

[Scorecard](scorecard.md) · [Builds](builds.json) · [Counter variants](results.json)

The [compiler control](../../agave-4.5-2026-12-14/v1.58/README.md) and
[account layout comparison](../README.md) use the same programs and
settings. This diagnostic rebuild uses the 12-byte account header and
platform-tools v1.58 with cargo-build-sbf 4.6.0, Agave 4.5.0, Mollusk
0.18.1 and sBPF v3. The separate branch builds use the matching v1.58
[measurements](../../agave-4.5-2026-12-14/v1.58/extensions.json).

Against the 16-byte accounts on v1.58, each of the five allocations saved
four bytes, 10,300 lamports and one CU at creation. The hello ELF stayed
at 736 bytes. Counter fell from 3,360 to 3,352 bytes, vault from 6,344 to
6,336 and treasury from 18,256 to 18,232. Every peer in the 28-program
grid reproduced its v1.58 control.

Against the [same accounts on v1.57](../scorecard.md), the following
calls cost more. The backend stays at v1.57 under the no-regression rule.

| Hopper instruction | v1.57 CU | v1.58 CU |
|---|---:|---:|
| Vault deposit | 1,235 | 1,236 |
| Vault close | 120 | 121 |
| Treasury deposit | 1,217 | 1,218 |
| Treasury remove member | 189 | 193 |

The optional Pina treasury build also grew from 21,824 to 22,416 bytes.
Its add member call went from 1,674 to 1,675 CU.
