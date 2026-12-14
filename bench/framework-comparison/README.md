# Compiled program fixtures

This directory contains Hopper hello/counter workloads and the host-side
`hopper-framework-verifier` crate. The verifier also runs actual-ELF regression
suites for token escrow, treasury, multisig, mint initialization, PDA validation,
and tracked-write behavior.

Run a named suite with its documented ELF environment variables. The suite
checks account state and failures as well as successful execution. The custody
examples link their instructions and test commands from their own READMEs.

The measurement driver is `scripts/bench-framework-comparison.py`. It records
source identity, lockfile and ELF hashes, and validation results. Use a clean
source checkout and `--require-clean` for a source-bound capture. Reused-artifact
runs do not establish a new build's source identity.

Pass `--peer-checkout PATH` to also rebuild hello, counter, vault and
treasury from the pinned Pina comparison checkout. The four-workload run
checks all 28 builds against the recorded instruction CU, executable size,
account bytes and rent. Its verifier inputs and observations go into
`flows.json`. [Peer revision and scorecard](../../audit/framework-baseline-2026-12-11/README.md)

The cross-check rows rebuild pina's hand-written Pinocchio hello and counter.
They are pina's code, Apache-2.0, and are not kept in this repository. Copy
`benchmarks/framework-comparison/programs/hello/pinocchio` and
`counter/pinocchio` from [pina](https://github.com/pina-rs/pina) at commit
`aa81c8d1d5816bb932832adce1c5550cd74b6782` into `reference/hello` and
`reference/counter` here, unchanged, or pass `--reference-dir`. Pass
`--no-reference` to leave the two rows out. Historical
measurement data remains research evidence. Product measurements and their
scope are documented in [BENCHMARKS.md](../../BENCHMARKS.md).
