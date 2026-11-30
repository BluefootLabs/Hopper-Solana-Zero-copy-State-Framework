# Importing another program's verified result

One independently compiled Solana program consumed two unrelated interfaces. Its only instruction account in both cases was the Instructions sysvar. The handler bound the verified result to an expected account from its signed arguments. It imported the producer manifests as JSON and had no dependency on either producer's Rust crate. [Verifier source](../../bench/contract-import/src/lib.rs) · [Generated verifier manifest](guards-manifest.json)

## Public devnet

On Agave 4.5.0-beta.0, two builders approved one signed memo, the existing publisher updated an entry, and the new program borrowed the digest through that publication. The rebuilt publisher was byte-identical to its existing devnet binary. The deployed verifier also matched its local SBF build. [Program IDs, sizes and SHA-256](programs.json) · [Finalized signed messages, fees, slots and state](devnet.json)

| Transaction | Total CU | Signed bytes | Result |
| --- | ---: | ---: | --- |
| Same publication without a downstream check, earlier run | 3,981 | 691 | Entry updated |
| Publication and downstream digest check | 4,964 | 826 | Entry updated |
| Downstream check with a different digest | 4,965 | 826 | Refused at instruction 4, entry unchanged |
| Downstream check with a different entry | 4,932 | 826 | Refused at instruction 4, entry unchanged |

The extra program and caller predicate added 983 CU and 135 signed bytes against the earlier public run on the same publisher. The consumer allocated no account. The write to the original entry and the transaction's lock on it still exist. The runner checked the initialized entry after each refusal, then compared both successful publisher paths' final bytes. [Guarded transaction](https://explorer.solana.com/tx/3j2FJaTkBu4ChPpnb2Y9bcBjrv1sRj9FvhqURsGQWZWnxfhaZUFT7ZvAN8S57EwgvH7Yr9NiVKRFZuCzwd4FmVRG?cluster=devnet) · [Earlier baseline](../quorum-facts-2026-11-29/README.md#public-devnet)

The isolated devnet payer received 0.11 test SOL for the verifier deployment and exercise. The six application transactions charged 100,000 lamports in fees altogether. After deployment, account creation and transaction fees, the payer held 0.01906976 devnet SOL. [Devnet funding](https://explorer.solana.com/tx/2rkbEP3iRS2D1tAcmFEaXX6HeJMWhSH1Q9fSXdQi8d5GnvcYecDnvbAmt4oUGdixDdpJ8GeyM8tUt1gEBvfM1YVL?cluster=devnet)

## SPL allowance on two local validators

The identical verifier ELF consumed an SPL Token approval through a capped policy decision and an observer. On two independently initialized Agave 4.4.2 ledgers, the additional guard accepted an allowance of three for the expected receipt. It refused a minimum of four, a different receipt, and a revoke between observation and use. All three refusals preserved the previous token account, receipt, policy and delegate balance. The first 15 existing cases also retained their prior signed sizes, outcomes and resulting account bytes. [First ledger](allowance-localnet.json) · [Second ledger](allowance-crosscheck.json) · [Earlier controls](../derived-facts-2026-11-29/localnet.json)

| Guarded transaction | Total CU | Signed bytes |
| --- | ---: | ---: |
| Expected receipt and minimum | 2,726 | 544 |
| Below minimum | 2,731 | 544 |
| Different receipt | 2,720 | 544 |
| Revoke before the guard | 3,029 | 550 |

## Existing program compatibility

All four locally addressed release-program binaries (reviewer, registry, quorum and publication) matched the archived SHA-256 values from the earlier builds. A fresh ledger reproduced the compute units, signed message lengths, instruction outcomes and state digests for all 37 historical transactions, including v1 batches. This comparison measures the cost of changing how the publisher obtains its interface. The downstream guard in the public run adds an instruction and its own validation cost. [Fresh signed controls](publication-localnet.json) · [Previous signed controls and build commands](../quorum-facts-2026-11-29/README.md#reproduce)

## Reproduce

From the framework root, run `python scripts/test-imported-facts.py` with the workspace Rust toolchain and its dependencies cached. It modifies only the JSON between builds and checks that a field reorder, rename, signedness change or array-shape change of the same total size fails. It also checks imports of legacy manifests with explicit local body types.

The following commands generate the clients and replay the archived evidence. The devnet replay performs read-only RPC calls. The local replay verifies signatures, wire instructions, statuses, per-case account bytes, signed sizes and agreement between the two ledgers. Use a new output directory.

```sh
cargo build --locked -p hopper-cli
archive=audit/imported-contracts-2026-11-29
out=target/reproduce-imports
sdk=$out/sdk
guard=Bg6wP1f3Y4KSWjdHwbqZyRQ7cMUMxr4Nq7ERyz9SgYs1
npm install --prefix "$sdk" @solana/web3.js@1.98.4 @solana/spl-token@0.4.14 @solana/kit@8.6.0 @solana/compat@8.6.0 typescript@7.0.2
client() {
  target/debug/hopper compile --emit ts "$2" --out-dir "$sdk/$1"
  node "$sdk/node_modules/typescript/bin/tsc" --strict --skipLibCheck --target ES2020 --module Node16 --outDir "$sdk/$1/js" "$sdk/$1/index.ts"
}
client guards "$archive/guards-manifest.json"
client reviewer examples/hopper-release-registry/interfaces/reviewer.json
client publication bench/contract-import/interfaces/publication.json
client policy examples/hopper-derived-facts/interfaces/policy.json
client consumer bench/contract-import/interfaces/allowance.json
node scripts/test-release-publication.cjs "$sdk" --replay "$archive/devnet.json" --guard "$guard"
mkdir -p "$out/policy" "$out/consumer" "$out/guards"
cp examples/hopper-derived-facts/interfaces/policy.json "$out/policy/manifest.json"
cp bench/contract-import/interfaces/allowance.json "$out/consumer/manifest.json"
cp "$archive/guards-manifest.json" "$out/guards/manifest.json"
node scripts/test-derived-facts.cjs "$out" "$sdk" "$sdk" --guard "$guard" --replay "$archive/allowance-localnet.json" "$archive/allowance-crosscheck.json"
```

For a fresh local execution, build the two allowance roles as in the [allowance exercise](../derived-facts-2026-11-29/README.md), build the guard with `cargo build-sbf --arch v3 --manifest-path bench/contract-import/Cargo.toml --sbf-out-dir "$out/guards" -- --locked`, and run the local command above without `--replay` or its two archives.
