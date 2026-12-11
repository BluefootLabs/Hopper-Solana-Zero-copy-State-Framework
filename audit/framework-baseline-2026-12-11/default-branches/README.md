# Pinocchio and Anchor 1.x default branches

Pinocchio main produced four executables identical to the registry fixtures. Anchor master reduced the counter update from 2,814 to 2,278 CU and treasury deposit from 3,177 to 2,604 CU. Its hello grew from 63,536 to 63,728 bytes. The leaders on all 17 instructions stayed the same. [Input arguments, sizes, CU, rent and hashes](flows.json)

| Instruction | Pinocchio main CU | Anchor master CU |
| --- | ---: | ---: |
| hello / hello | 111 | 362 |
| counter / initialize | 1,489 | 12,609 |
| counter / increment | 1,719 | 2,278 |
| vault / initialize | 1,393 | 6,690 |
| vault / deposit | 2,837 | 4,000 |
| vault / withdraw | 1,656 | 2,420 |
| vault / close | 1,675 | 2,229 |
| treasury / init_treasury | 1,437 | 5,525 |
| treasury / set_guardian | 1,677 | 2,601 |
| treasury / set_paused | 87 | 994 |
| treasury / deposit | 1,259 | 2,604 |
| treasury / add_member | 3,090 | 10,960 |
| treasury / update_member | 3,349 | 4,533 |
| treasury / create_proposal | 3,150 | 10,001 |
| treasury / approve_proposal | 3,378 | 5,018 |
| treasury / execute_proposal | 3,440 | 5,952 |
| treasury / remove_member | 3,353 | 4,790 |

| ELF bytes | Pinocchio main | Anchor master |
| --- | ---: | ---: |
| hello | 2,520 | 63,728 |
| counter | 5,336 | 131,248 |
| vault | 8,096 | 147,392 |
| treasury | 21,632 | 219,616 |

## Reproduce

Copy each program directory from the pinned Pina fixture checkout to a scratch directory. The source and feature flags stay the same. In the Pinocchio manifests, point the pinocchio dependency to sdk and the pinocchio-system dependency, where used, to programs/system in the Pinocchio checkout. In the Anchor manifests, point anchor-lang to lang in the Anchor checkout. Install the matching CASE-pinocchio.lock or CASE-anchor_v1.lock beside Cargo.toml as Cargo.lock. [Pina fixtures](https://github.com/pina-rs/pina/tree/7e49c7dde4b2b0d937c02507296e8bee00a1e954/benchmarks/framework-comparison/programs) · [Pinocchio checkout](https://github.com/anza-xyz/pinocchio/tree/6cc831022b2a491086544c4d4fc8c782327ad35a) · [Anchor checkout](https://github.com/otter-sec/anchor/tree/bcc23b3d53cddae86db1a5aebe1d4ff758199cfc)

Use platform-tools v1.57, sBPF v3, fat LTO, one codegen unit, opt-level 3 and disabled release overflow checks. Run the observer with the arguments in flows.json for each program. The peer default and release fixtures produced the same account sizes and rent requirements. [Build and verifier settings](../README.md#reproduce)
