# Signed intent with an Ed25519 key

One program, one instruction. It moves lamports out of an address the
program signs for, and only under a signed intent: an Ed25519 signature
over the exact System transfer. The key, the key epoch and the replay
counter sit in an authority account.

There is no proof account. The transaction carries an Ed25519 instruction
ahead of the program's call, and the program borrows the message and the
signature out of the Instructions sysvar with
`with_ed25519_precompile_payload`. The runtime has verified them by then.
The program checks that the key is the one its policy holds and that the
message is the message of the transfer it is about to make.

The funds address is derived from the authority's address, so the program
derives nothing itself. A second authority with a key of its own gets as
far as the transfer and the runtime refuses its signer seeds.

| Case | CU |
|---|---:|
| Signed transfer accepted | 2,616 |
| Same intent replayed | 1,029 |
| A larger amount than signed | 1,115 |
| Another recipient than signed | 1,087 |
| A key the policy does not hold | 1,303 |
| An Ed25519 instruction that is not behind the call | 516 |
| The same bytes in an account that is not the sysvar | 457 |
| Another authority's funds | 2,439 |

Measured on 2026-12-10 in Mollusk, sBPF v3, cargo-build-sbf 4.4.0 with
platform-tools v1.57. The program is 12,904 bytes. Each figure is the
program's whole instruction, the System transfer included. Every refusal
leaves the accounts as they were.

One limit of the measurement. The verifier's Mollusk is built without
precompiles, so the Ed25519 instruction itself does not run here. The test
makes the key and the signature with OpenSSL and checks them with OpenSSL,
and gives the program the Instructions sysvar such a transaction has. On a
cluster the precompile charges for its own check outside the program.

```powershell
cargo build-sbf --manifest-path bench/intent-ed25519/Cargo.toml --arch v3 --sbf-out-dir target/hopper/intent-ed25519
$env:HOPPER_INTENT_ED25519_SBF = (Resolve-Path target/hopper/intent-ed25519/hopper_intent_ed25519_fixture.so).Path
cargo test -p hopper-framework-verifier --test intent_ed25519_sbf --locked -- --ignored --nocapture
```

Any OpenSSL 3 will do. `HOPPER_OPENSSL` names the binary if it is not on
the path.


## Public devnet

Build with `--features cluster-init` to enable a setup call for a new
program-owned account. That account signs the call and supplies its own
Ed25519 public key. The default build used for the Mollusk table above
contains only the transfer instruction.

After deploying the setup-enabled ELF, run the following with
`@anchor-lang/core@1.2.0` available to Node.

```sh
node bench/intent-ed25519/devnet.cjs "$PROGRAM" "$DEVNET_PAYER" "$ELF" receipt.json
```

On December 10, a transfer of 37 lamports finalized and advanced the
nonce from zero to one. Reusing the signature in another transaction
returned the expected instruction error. Both balances and the entire
authority account matched their post-transfer values. [Devnet receipt](../../audit/intent-ed25519-public-2026-12-10.json)
