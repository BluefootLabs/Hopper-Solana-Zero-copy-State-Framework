# Replaying the Quasar development branch

All four programs ran on Pina's verifier with the same account order, instruction bytes, log checks and state transitions as the release fixtures. The observer found the same five account sizes and rent deposits. The two pause signers ran separately. [CU, rent, sizes, hashes and verifier inputs](flows.json)

The patch for each case updates its instruction attributes and arguments to the current Quasar syntax. The PDA declaration supplies the same seed inputs. Quasar's account derive recognizes the stored bump field and checks it on subsequent calls. Initialization reads the bump from the context. The vault and treasury use checked lamport subtraction and addition, in their original order, when paying a recipient. [Quasar source](https://github.com/blueshift-gg/quasar/tree/b0de7db4cd271654a2dcf78807dd865e98e0b339) · [Original fixtures](https://github.com/pina-rs/pina/tree/7e49c7dde4b2b0d937c02507296e8bee00a1e954/benchmarks/framework-comparison/programs)

For each case, copy the original fixture to a directory outside both checkouts. Apply its patch from inside the copy using `git apply --no-index --unidiff-zero --ignore-space-change /path/to/CASE.patch`. In the copied Cargo.toml point the quasar-lang dependency at the lang directory in the pinned Quasar checkout, preserving its feature settings. Replace Cargo.lock with CASE.lock. Use the release settings in the parent scorecard and run the commands below. Replace CASE with hello, counter, vault or treasury.

```sh
cargo build-sbf --tools-version v1.57 --arch v3 --lto --sbf-out-dir output -- --locked
```

Pass the resulting executable and the recorded arguments to the observer built by the parent scorecard's reproduction command. The master results describe these API adaptations to Pina's fixtures.
