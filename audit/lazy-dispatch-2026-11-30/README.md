# Lazy entrypoint dispatch on November 30, 2026

`measure.json` is the output of `python bench/lazy-dispatch/measure.py` from the workspace root. The script builds three programs with `cargo build-sbf --arch v3 --lto` and runs each under Mollusk through the framework verifier. Every program accepts the one-byte instruction `07`, checks that the first account signed, and logs the same message. The verifier supplies 1, 8, 32 and 64 distinct accounts.

Toolchain: cargo-build-sbf 4.4.0, platform-tools v1.57, Mollusk 0.15.1.

| Program | ELF bytes | CU with 1, 8, 32 or 64 accounts |
|---|---:|---:|
| Hopper `lazy_entrypoint!` | 1,120 | 123 |
| Hand-written Pinocchio lazy entrypoint | 744 | 120 |
| Quasar typed dispatch | 1,864 | 116 |

The Hopper entrypoint reads the loader's instruction-data pointer and falls back to walking the account records when a loader passes none. The Pinocchio fixture uses the pointer without a fallback. On November 27 the Hopper default walked the records and cost 136, 199, 415 and 703 CU for the same four account counts. [Earlier measurement](../../research/framework-sources-2026-11-27.md)

The workload consumes one account and performs no state write or CPI. A program that consumes every account still pays to parse them. The ELF hashes in `measure.json` identify the executed programs. [Fixtures](../../bench/lazy-dispatch)
