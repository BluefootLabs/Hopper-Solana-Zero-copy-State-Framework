# One-byte epoch trial, December 14, 2026

[Grid measurements](flows.json) · [Executable and lock hashes](builds.json) · [Counter variants](results.json) · [12-byte control](../README.md)

This experiment stored the discriminator, version and epoch in one byte each,
followed by the full eight-byte fingerprint at offsets 3 through 10. The
fingerprint included the new format in its hash. The observer used byte 11
for the counter bump and byte 12 for the count. This was an isolated
on-chain layout experiment. The public schema and clients retain the
12-byte format.

Moving the fingerprint changes which bytes a validation reads. The compiler
could no longer use distinct layout IDs at different offsets to prove that
two accounts cannot alias. This trial retained the runtime alias checks.
The signer, owner, version, fingerprint, epoch and write checks remained in
place.

The run used the [same toolchain and pinned peers](../../agave-4.5-2026-12-14/README.md)
as the 12-byte control, including platform-tools v1.57. All 24 peer rows
in the 28-build grid reproduced their prior results. Each of the five
accounts saved one byte and 2,575 lamports relative to the control.

| Program | Control ELF bytes | Trial ELF bytes |
|---|---:|---:|
| Hello | 736 | 736 |
| Counter | 3,352 | 3,360 |
| Vault | 6,344 | 6,352 |
| Treasury | 18,368 | 18,464 |

| Changed instruction | Control CU | Trial CU |
|---|---:|---:|
| Counter initialize | 1,447 | 1,448 |
| Vault initialize | 1,355 | 1,356 |
| Treasury initialize | 1,389 | 1,390 |
| Add member | 1,455 | 1,456 |
| Create proposal | 1,537 | 1,538 |
| Execute proposal | 219 | 223 |
| Remove member | 189 | 191 |

The other ten instructions kept their measured CU. The trial failed the
compute and program-size gates and was discarded.
