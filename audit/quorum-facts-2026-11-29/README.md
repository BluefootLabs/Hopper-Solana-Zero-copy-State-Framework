# Two policies approving one statement

A maintainer and two distinct builder keys sign a transaction. A configured review policy names each builder. A registry entry names the two policies it accepts. Every successful publication checks the package, sequence, digest and signer roles and advances the entry to a higher sequence. The local controls start with initialized policies and entries. The public devnet run creates both through the programs. These endorsements concern an artifact digest. Verifying a reproducible build requires comparing the build and deployed executable. [Programs](../../examples/hopper-release-registry/src/quorum.rs) · [Application cases](../../scripts/release-quorum-cases.cjs)

## What the controls measure

| Publication path | Instructions before the publisher | Registry check |
|---|---|---|
| Separate signed statements | Two SPL Memos and two reviews | Check both policies, both builders and equality of the statements. |
| Separate certification | Two SPL Memos, two reviews and an independent certificate | Follow the certificate and both reviews to their origins and bind the policies. |
| One signed statement, manual check | One SPL Memo with three signing accounts and two reviews | Traverse both reviews, validate the origin twice and compare the signed indices. |
| One signed statement, declared common origin | Same memo and two reviews | `reviewed_together` requires the same signed index, authenticates the origin once and returns both reviews. |

The direct controls use the same publisher executable and equivalent registry entries. Every signer authorizes the complete transaction. The common-origin variant requires co-signing one message. It cannot combine two detached historical attestations. The eight- and thirteen-entry experiments write distinct accounts in one registry program.

## Finalized results

Two independent Agave 4.4.2 ledgers agreed on all 37 signed transactions per ledger, including 21 expected refusals. Replay compared compute, wire size and every snapshot of the 84 tracked accounts. [First ledger](localnet.json) · [Second ledger](crosscheck-localnet.json)

| One entry, signed v0 transaction | Compute units | Bytes |
|---|---:|---:|
| Separate statements checked directly | 4,587 | 798 |
| Separate statements with an additional certification | 5,384 | 837 |
| One statement, checked twice manually | 4,066 | 691 |
| One statement, declared common origin | 3,993 | 691 |

Sharing the statement saved 107 signed bytes versus separate statements. Checking the common origin once saved another 73 CU at identical wire size. With inline account keys, 11 entries fit a v0 packet using separate memos. Sharing one memo admitted 13 entries at 1,195 bytes. The next entry required 1,237 bytes, above the 1,232-byte limit. With separate memos, the 13-entry v0 draft was 1,302 bytes and its finalized v1 transaction was 1,329 bytes. For eight entries in v1, adding certification raised compute from 11,966 to 13,225 CU. [Decoded transactions and packet sizes](localnet.json)

### Public devnet

On Agave 4.5.0-beta.0 the initializer created two policies and two entries. A transaction using byte-identical memos at different signed positions failed at publication and left its entry unchanged. Two successful publications then wrote identical final entries. Both were 691 bytes. The declared common origin used 3,981 CU and the manual control used 4,054 CU. All four finalized transactions and both final account bodies were independently retrieved from RPC. [Initialization](https://explorer.solana.com/tx/2VGxJieyciUoHA8VQdYnoygCEzJjHC7vDtrnfmod8Ja1YTkrRFM4uRtV7PVHgXvLWFC9LeZskPahuFYQu75BNyUU?cluster=devnet) · [Refusal](https://explorer.solana.com/tx/4r3NJy5AGATXfpd6pNQnXpuL3ccGemdPLMtM5MaeDcwPEqXBc4KPANYchXR2FALnHRGdCy5iihKiz9FCJeWcjkwe?cluster=devnet) · [Common origin](https://explorer.solana.com/tx/JKQYqFyoJJo9dQEzRxfPYAAkNcNxvaVTBdB5Eu5mFDeb3pBXJAYfrBLRQotMkW7pYihnXL3t7eLV3DCorGnqK3X?cluster=devnet) · [Manual control](https://explorer.solana.com/tx/25FiHoHTJJYUNMZCmaUfdhQJmXWVh5saytDPYjrcoz5xaMRCmuxLMBwA485FA28Z2R5sGru2N5kYY8kxjvMBs1uH?cluster=devnet) · [Signed wires and account bytes](devnet/evidence.json)

Both executables downloaded after finalization matched the local sBPF v3 builds byte for byte.

| Devnet program | SHA-256 of deployed executable |
|---|---|
| [Reviewer deployment](devnet/reviewer/deployment.json) | `3fc9ab333c019f128855512b964845b1f3e0939ccbd0903508632f20f0dd263d` |
| [Publisher deployment](devnet/publication/deployment.json) | `ed83c70d9a7021f629b56e7077524749431bfe0e3b46aa52a20d6efc47ee66b7` |

The dedicated devnet wallet received 0.4 test SOL and held 0.03811316 SOL after the deployments and exercise. That difference includes rent for the deployed programs and new state. The four application transactions charged 70,000 lamports in fees altogether. [Devnet funding transaction](https://explorer.solana.com/tx/3dkkZFwdEutK6NmLdo8NUjZQtTrw562PzuVftaP1wb86CrPPenfyfTyfkuRdiqstmvacNNzmNNLxBvd5VKNoEX2H?cluster=devnet) · [Application fees](devnet/evidence.json)

## Reproduce

Use the workspace Rust toolchain, Node, Solana build tools and Agave 4.4.2. Choose an empty SDK output directory. Set `HOPPER_QUOTE_VALIDATOR` if the local validator executable is outside PATH.

```sh
cargo build --locked -p hopper-cli
build=target/reproduce-quorum
sdk=$build/sdk
manifest=examples/hopper-release-registry/Cargo.toml
npm install --prefix "$sdk" @solana/web3.js@1.98.4 @solana/kit@8.6.0 @solana/compat@8.6.0 typescript@7.0.2
for role in reviewer registry quorum publication; do
  if [ "$role" = reviewer ]; then set --; else set -- --features "$role"; fi
  cargo build-sbf --arch v3 --manifest-path "$manifest" --sbf-out-dir "$build/$role" -- --locked "$@"
  target/debug/hopper compile --emit manifest --package hopper-release-registry "$@" --out "$build/$role/manifest.json"
  target/debug/hopper compile --emit ts "$build/$role/manifest.json" --out-dir "$sdk/$role"
  node "$sdk/node_modules/typescript/bin/tsc" --strict --skipLibCheck --target ES2020 --module Node16 --outDir "$sdk/$role/js" "$sdk/$role/index.ts"
done
node scripts/test-release-registry.cjs "$build" "$sdk" "$sdk" --quorum --check-drafts
node scripts/test-release-registry.cjs "$build" "$sdk" "$sdk" --quorum
archive=audit/quorum-facts-2026-11-29
node scripts/test-release-registry.cjs "$archive" "$sdk" "$sdk" --quorum --replay "$archive/localnet.json" "$archive/crosscheck-localnet.json"
```

To verify the public transactions with a read-only RPC connection, generate the two clients using the archived devnet addresses. Use the SDK dependency directory from the commands above.

```sh
for role in reviewer publication; do
  dest="$sdk/devnet/$role"
  target/debug/hopper compile --emit ts "$archive/devnet/$role/manifest.json" --out-dir "$dest"
  node "$sdk/node_modules/typescript/bin/tsc" --strict --skipLibCheck --target ES2020 --module Node16 --outDir "$dest/js" "$dest/index.ts"
done
node scripts/test-release-publication.cjs "$sdk/devnet" --replay "$archive/devnet/evidence.json"
```
