# Program sizes by build and peer set

Each row links to a measured sBPF v3 run. Sizes are full ELF bytes. The last column compares Hopper with the default Pinocchio, Pina, Quasar, Anchor 1 and Anchor 2 builds in that run. Compiler and runtime pins belong to each capture. The history alone cannot isolate a compiler effect.

| Hopper build | Hello | Counter | Vault | Treasury | Hopper leads or ties |
|---|---:|---:|---:|---:|---:|
| [Dec 11](../framework-cycle-2026-12-11/flows.json) | 776 | 4,000 | 7,200 | 21,160 | 4/4 |
| [Dec 12](../framework-baseline-2026-12-12/flows.json) | 736 | 3,984 | 7,136 | 21,024 | 4/4 |
| [Dec 13](../call-records-2026-12-13/flows.json) | 736 | 3,360 | 6,352 | 18,392 | 4/4 |
| [Dec 14](../agave-4.5-2026-12-14/flows.json) | 736 | 3,360 | 6,352 | 18,392 | 4/4 |
| [Dec 15 fixed header](../fixed-header-2026-12-15/flows.json) | 736 | 3,344 | 6,312 | 18,256 | 4/4 |
| [Dec 15 runtime](flows.json) | 736 | 3,256 | 6,136 | 18,104 | 4/4 |

## Hold the current Hopper binaries fixed

Each cell below shows the smallest peer in that column. The last row sets the [published score](scorecard.md). All extra builds come from [the same toolchain](extensions.json).

| Peer set | Hello | Counter | Vault | Treasury | Hopper leads or ties |
|---|---:|---:|---:|---:|---:|
| Five default builds | 912 | 4,256 | 7,424 | 21,632 | 4/4 |
| Add Pina options | 704 | 3,896 | 7,424 | 21,632 | 3/4 |
| Also add Pinocchio r2 | 592 | 3,200 | 5,992 | 20,008 | 1/4 |
| All measured peers | 592 | 3,200 | 5,992 | 20,008 | 1/4 |

Pinocchio r2 and the Pina hello option omit checks present in Hopper's default hello. The checked r2 hello in the scorecard keeps the same selector, count and signer checks. The log-only Hopper program appears in the [variant results](results.json).
