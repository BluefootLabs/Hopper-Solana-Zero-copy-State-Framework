# Crypto capabilities

Hopper's crypto surface is intentionally Solana-shaped: small no-alloc wrappers
around runtime syscalls, plus strict helpers for native precompile instructions.
The goal is not to bundle a general-purpose crypto library into every program.
The goal is to make the cryptography Solana already verifies easier to use
without losing the exact bytes your protocol depends on.

## Current coverage

| Primitive | Hopper API | Solana mechanism | Status |
|---|---|---|---|
| SHA-256 | `hopper::crypto::sha256`, `sha256_single` | `sol_sha256` / backend hasher | Shipped |
| Keccak-256 | `hopper::crypto::keccak256`, `keccak256_single` | `sol_keccak256` / backend hasher | Shipped |
| BLAKE3 | `hopper::crypto::blake3`, `blake3_single` | `sol_blake3` | Binding shipped; native and runtime calls failed on public devnet on October 7, 2026 |
| Curve point validation | `hopper::crypto::curve_validate_point`, `curve25519_edwards_validate_point` | `sol_curve_validate_point` | Shipped |
| Ed25519 precompile | `check_ed25519_signature`, `check_ed25519_signature_at`, `check_ed25519_signer`, `check_ed25519_signer_at` | Ed25519 program + instructions sysvar | Shipped |
| Secp256k1 precompile | `check_secp256k1_instruction`, `check_secp256k1_instruction_at`, `check_secp256k1_instruction_at_cross_instruction`, `check_secp256k1_message_hash` | secp256k1 native program + instructions sysvar | Shipped |
| Secp256k1 recover | `secp256k1_recover`, `recover_ethereum_address` | `sol_secp256k1_recover` | Shipped on-chain |
| Signed intents | `hopper::crypto::intent`, `PreparedCpi::invoke_authorized`, `invoke_authorized_account`, `with_ed25519_precompile_payload`, `verify_ed25519_precompile_proof` | A verifier the program supplies, Clock sysvar | Shipped |
| Merkle inclusion | `hopper_solana::crypto::merkle` | SHA-256 helper | Shipped |
| Curve group operations | `curve_group_add`, `curve_group_sub`, `curve_group_mul`, `curve_multiscalar_mul` | `sol_curve_group_op`, `sol_curve_multiscalar_mul` | Shipped behind `crypto-curve` |
| Poseidon | `poseidon_hashv`, `poseidon_hash`, `poseidon_bn254_x5` | `sol_poseidon` | Shipped behind `crypto-poseidon` |
| alt_bn128 / BN254 | `alt_bn128_add`, `alt_bn128_mul`, `alt_bn128_pairing`, compression helpers | `sol_alt_bn128_group_op`, `sol_alt_bn128_compression` | Shipped behind `crypto-bn254` |
| Big modular exponentiation | `big_mod_exp` | `sol_big_mod_exp` | Binding behind `crypto-big-mod-exp`; SIMD-0529 absent on devnet, October 7, 2026 |

Host tests that need real digest bytes should use a software hasher in the test
crate. Hopper's on-chain helpers stay dependency-light and route through the
active Solana backend.

A Rust binding and an accepted program deployment are not proof that a syscall
executes on a particular cluster. The October 7 BLAKE3 probe deployed after
overriding only the CLI's local feature selection, with transaction preflight
retained. Both API calls then finalized with `ProgramFailedToComplete` and an
unsupported-instruction log. The default function lab excludes BLAKE3; a
separate opt-in build exercises it in the local VM. SHA-256 and Keccak have
separate successful live probes.

## Hash helpers

```rust
use hopper::crypto::{keccak256, sha256};

let domain = b"hopper:v1:auth";
let user = user_key.as_ref();

let sha = sha256(&[domain, user])?;
let eth = keccak256(&[b"\x19Ethereum Signed Message:\n32", &sha])?;
let receipt_digest = sha256(&[b"receipt", &eth])?;
```

The unreleased runtime wrappers share the native boundary's 20,000-slice limit;
0.5.0 runtime wrappers allow 16. Excess slices are rejected, never silently
dropped. Stack, heap and compute budgets impose lower practical bounds. The
[function lab](../bench/function-lab/README.md) checks 0 through 64 slices on
compiled native and runtime paths. Host SHA-256, Keccak-256 and feature-enabled
SHA-512 compute real digests. BLAKE3 still returns a host stub and is not a
digest oracle. Host digest correctness does not establish syscall availability
on a target cluster.

## Ed25519 precompile checks

The strict checkers below differ from native/runtime `require_*_instruction`
helpers, which check only a processed sibling's program ID. See
[instruction inspection](INSTRUCTION_INTROSPECTION.md) for trace scope, scratch
capacity, and the authorization checks required when using those low-level APIs.

```rust
use hopper::crypto::check_ed25519_signature_at;

check_ed25519_signature_at(
    instructions_sysvar_data,
    ed25519_ix_index,
    0,
    expected_signer,
    expected_message,
)?;
```

Hopper validates the Ed25519 program id, selected signature index, inline
signature/public-key/message indexes, and all referenced offset bounds before it
compares signer and message bytes. The runtime verifies the signature; Hopper
verifies that the verified payload is the payload your program intended.

## Secp256k1 precompile checks

```rust
use hopper::crypto::check_secp256k1_instruction_at;

check_secp256k1_instruction_at(
    instructions_sysvar_data,
    secp_ix_index,
    0,
    expected_eth_address,
    expected_message,
)?;
```

The strict checker only accepts signature, recovery id, Ethereum address, and
message bytes stored in the secp256k1 instruction itself. If a protocol
deliberately stores those bytes in another transaction instruction, use the
cross-instruction variant so that choice is visible in code review:

```rust
use hopper::crypto::check_secp256k1_instruction_at_cross_instruction;

check_secp256k1_instruction_at_cross_instruction(
    instructions_sysvar_data,
    secp_ix_index,
    signature_index,
    expected_eth_address,
    expected_message,
)?;
```

## Secp256k1 recover

```rust
use hopper::crypto::{recover_ethereum_address, secp256k1_recover};

let pubkey64 = secp256k1_recover(message_hash, recovery_id, signature)?;
let eth_address = recover_ethereum_address(message_hash, recovery_id, signature)?;
```

`secp256k1_recover` is a low-level primitive. Prefer the precompile checker
when the transaction can include a native secp256k1 verification instruction,
especially for batches. Reach for recovery when the protocol truly needs the
recovered key in-program.

## Signed intents

A signed intent lets a key that signs no transaction authorize one exact
instruction. The key signs a fixed message: a deployment id, the authorizing
program, the authority account, the target program, a suite number, a key
epoch, a nonce, a slot window, every account in order with its writable and
signer bits, and the instruction bytes. Change any of them and the message
no longer matches.

Hopper builds or checks that message and keeps the replay counter. It does
not pick a signature scheme. The program hands in a verifier, so one code
path takes an Ed25519 check today, a post-quantum scheme when its cost
fits, or both at once.

```rust
use hopper::crypto::intent::{authority::AuthorityAccount, decode_intent_proof};

let mut authority = AuthorityAccount::load(authority_account, &authority_address, program_id)?;
let mut slots = [&[][..]; 2];
let proof = decode_intent_proof(&proof_bytes, 2, &mut slots)?;

PLAN.with_bound(&TARGET_PROGRAM, accounts, |call| {
    call.invoke_authorized_account(
        &data,
        &signers,
        &mut authority,
        &DEPLOYMENT,
        window,
        &proof,
        |scheme, key, message, signature| verify(scheme, key, message, signature),
    )
})?;
```

The call runs only if the proof's message is the message of that prepared
call: same target, same accounts in the same order with the same flags,
same bytes. The plan supplies them, so a relayer cannot hand the verifier
one instruction and the runtime another.

The authority account stores the policy: a suite, and one record for each
signature it requires, with a scheme, a key and the signature size. Every
record has to verify, in order, so a hybrid policy cannot be answered with
its classical half. An accepted intent moves the nonce up by one and a
refused one leaves it alone. `rotate` replaces the policy under the
signatures of the old one and moves the key epoch, so nothing signed for
the old keys works again.

Three limits. An intent does not make its signer a Solana signer. It covers
one instruction, not the transaction around it. And the verifier you pass
in is trusted code: it must refuse a scheme it does not know.

### With an Ed25519 key

The transaction already carries an Ed25519 proof when it holds an Ed25519
instruction: the key, the message and the signature sit in that
instruction's data, and the runtime has verified them before the program
runs. `with_ed25519_precompile_payload` lends the program those three
slices out of the Instructions sysvar. Nothing is copied and no proof
account is needed.

```rust
use hopper::crypto::intent::IntentProof;
use hopper::crypto::with_ed25519_precompile_payload;

with_ed25519_precompile_payload(instructions, ed25519_ix_index, 0, |signed| {
    let signatures = [signed.signature];
    let proof = IntentProof { message: signed.message, signatures: &signatures };
    PLAN.with_bound(&TARGET_PROGRAM, accounts, |call| {
        call.invoke_authorized_account(
            &data,
            &signers,
            &mut authority,
            &DEPLOYMENT,
            window,
            &proof,
            |scheme, key, message, signature| {
                if scheme == ED25519 && signed.matches(key, message, signature) {
                    Ok(())
                } else {
                    Err(ProgramError::MissingRequiredSignature)
                }
            },
        )
    })
})?;
```

The reader checks the sysvar's address and owner itself, and it accepts
only a precompile instruction that ran before the current one, with the
key, the message and the signature stored inline. The key is the policy's
to name: `matches` compares it with the key the authority account holds.
`verify_ed25519_precompile_proof` makes the same checks for a program that
keeps its proof somewhere else.

A signed transfer out of a program address costs 2,616 CU this way, in a
12,904 byte program. A replay is refused in 1,029 CU.
[Fixture](../bench/intent-ed25519/README.md)

### With a post-quantum key

With ML-DSA-44 verified inside the program, the same transfer costs
1,345,601 CU in a 281,328 byte program. A refusal before the verifier runs
costs under 1,700 CU, so nearly all of that is the signature check, and it
leaves little of a 1.4 million CU transaction for anything else. A
replayed intent is refused in 1,498 CU.
[Fixture](../bench/intent-mldsa/README.md)

## Feature-gated heavy crypto

The heavy-crypto surface is feature-gated so tiny programs do not pay for APIs
they never call:

| Feature | API family |
|---|---|
| `crypto-curve` | curve group add/sub/mul and multiscalar wrappers |
| `crypto-poseidon` | Poseidon hash wrappers |
| `crypto-bn254` | alt_bn128 add/mul/pairing wrappers |
| `crypto-big-mod-exp` | bounded big modular exponentiation wrappers |

The wrappers deliberately expose Solana's byte-level contracts. BN254 helpers
use the same operation ids and byte lengths as Solana's `solana-bn254` crate;
Poseidon accepts 1 to 12 32-byte inputs; curve multiplication passes the scalar
as the left operand and point as the right operand, matching Solana's syscall
ABI. Big modular exponentiation writes into a caller-provided output buffer whose
length must match the modulus length. Its operands and output are little-endian,
each operand is limited to 512 bytes, and the modulus must be odd and greater
than one. These are the [Solana SDK contracts](https://github.com/anza-xyz/solana-sdk/tree/master/big-mod-exp).

The function lab exercises named curve, Poseidon and BN254 vectors. This is
bounded test coverage, not exhaustive cryptographic validation. Modular
exponentiation is excluded from its default build: the public devnet feature
account was absent on October 7, and the pinned Agave 4.2.1 VM's implementation
returns a failure stub. A declared Rust API does not establish cluster support.
