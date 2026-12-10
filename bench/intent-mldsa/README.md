# Signed intent with ML-DSA-44

One program, one instruction. It moves lamports out of an address the
program signs for, and only under a signed intent: an ML-DSA-44 signature
over the exact System transfer, checked inside the program by the
`solana-ml-dsa` crate. The policy, the key epoch and the replay counter sit
in an authority account. The message and the signature arrive in a second,
read-only account, because 2,420 bytes of signature do not fit beside the
rest of a transaction.

| Case | CU |
|---|---:|
| Signed transfer accepted | 1,345,601 |
| Same intent replayed | 1,498 |
| Amount changed after signing | 1,678 |
| Recipient changed after signing | 1,650 |
| Signature changed | 134,216 |
| Key in the policy changed | 1,344,351 |

Measured on 2026-12-10 in Mollusk, sBPF v3, cargo-build-sbf 4.4.0 with
platform-tools v1.57. The program is 281,328 bytes. The first three
refusals happen before the verifier runs. A changed signature fails early
in the verifier and a changed key fails at its end. Every refusal leaves
all five accounts as they were.

The accepted case uses 96% of a 1.4 million CU transaction, so this is a
measurement of what a post-quantum check costs in a program today, not a
recipe. The same call path under an Ed25519 key costs
[2,616 CU](../intent-ed25519/README.md).

```powershell
cargo build-sbf --manifest-path bench/intent-mldsa/Cargo.toml --arch v3 --sbf-out-dir target/hopper/intent-mldsa
$env:HOPPER_INTENT_MLDSA_SBF = (Resolve-Path target/hopper/intent-mldsa/hopper_intent_mldsa_fixture.so).Path
cargo test -p hopper-framework-verifier --test intent_mldsa_sbf --locked -- --ignored --nocapture
```

The test makes a fresh key and signature with OpenSSL each run, so it needs
OpenSSL 3.5 or later. `HOPPER_OPENSSL` names the binary where the one on
the path is older.

The verifier packages are built without overflow checks, as their own crate
builds them. With the checks on, the number-theoretic transform grows past
the reach of an SBF branch and the backend refuses the program.
