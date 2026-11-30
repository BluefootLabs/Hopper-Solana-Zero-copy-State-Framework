# Checking an account change across instructions

The first program checks proposed net changes by reading signed instructions through the Instructions sysvar. The second checks a signed starting observation against a live account, then compares it with a fresh reading after other instructions. Both run as ordinary Solana programs. The independent control uses Lighthouse's deployed memory writer and delta assertion. [Instruction interpreter](../../bench/account-changes/src/lib.rs) · [Observation program](../../bench/account-observation/src/lib.rs) · [Framework guide](../../docs/INSTRUCTION_INTROSPECTION.md#compare-an-account-across-instructions)

## Direct and opaque transfers

| Transaction | Result | Total CU | Signed v0 bytes | Writable keys |
| --- | --- | ---: | ---: | ---: |
| Lighthouse capture, three checked transfers, compare | Gain of 7 | 5,514 | 456 | 4 |
| Three checked transfers, Hopper instruction interpreter | Gain of 7 | 1,595 | 464 | 3 |
| Opaque route, Hopper instruction interpreter | Refused and rolled back | 1,622 | 431 | 3 |
| Lighthouse capture, same opaque route, compare | Gain of 4 | 6,457 | 455 | 4 |

Two independent Agave 4.4.2 local ledgers and public 4.5.0-beta.0 devnet produced the same CU and message lengths for these four cases. Each workload created a mint and two holdings, seeded the payer-specific Lighthouse memory, then performed the same three transfers on each comparison path. The first transfer credited nine, a self-transfer left the balance unchanged, and the last debited two. The route performed an actual checked SPL transfer by CPI. Each refused application transaction rolled back its account changes. The removed writable key was Lighthouse's memory PDA. The same fee payer already appeared on both paths, so the writable-key result alone establishes no cross-user scheduling gain. [First ledger](localnet.json) · [Independent ledger](crosscheck-localnet.json) · [Public devnet](devnet.json)

The other cases cover a signed debit, checked mint and burn, the wrong holding or mint, an intervening unrecognized writer, an unrelated SOL write, native credits, a wrong required result and a transfer after the check. The initial public suite finalized 18 transactions including setup and charged 105,000 lamports in application transaction fees. An RPC rate limit interrupted the initial public runner. Recovery reconciled the existing signed messages before submitting the remaining cases. Recovered amounts are labelled in the report. Read-only replay verifies every receipt and the balance changes from finalized metadata. [Direct public comparison](https://explorer.solana.com/tx/48mhDEWpew8Tab2PpVy8nsW3sziMYE65u5RLXnxuWaGBVpN4oTo5mq5eE5Mm6dVnGe37x4nE2BEg7DKX6jvxcq6e?cluster=devnet) · [Lighthouse control](https://explorer.solana.com/tx/2mHVEWfDmeF6cVZ6VoHwgdPf4W6vpvyC7Uysw57Rxduu7rvhCGMjGWmMiWgh4TecrsWvAoXQFuusqm4bWzyJTk5t?cluster=devnet)

The interpreter deployed at `6HoPgEw5R8oEGNyVKTM1qfynrbJ9MeTXp2KcVMTjJBVp`. Its 11,136-byte sBPF v3 binary and finalized devnet dump both had SHA-256 `8dd733606e2e4a888c83df4260251fbe0dab0d3e3f4943f18cadfecdafbffcee`. Lighthouse's immutable mainnet program and its devnet counterpart had identical 424,248-byte binaries with SHA-256 `a89179ae024ac36aa5fc308251caa84cd0a3390ae66d8523514004a86d5148bb`. The isolated devnet payer received 0.06 test SOL for the initial suite and held 0.013872319 afterward. [Devnet deployment](https://explorer.solana.com/tx/3hmh8AyKr7aSyZhd8rruSnwMmeaH4gW1AKh6gEAwg1WGMDma9rUMvxWBmaXy15kkPbPWMp1zo3ur8K8bZKkFXnfe?cluster=devnet) · [Devnet funding](https://explorer.solana.com/tx/48MDiJNHqyKmUg5AtTZavLHRKpxgc2fpkAmgqr1drVX1mfHkfdoVARKar4UkTnrdC1FPTWPVhgfaMY3TeNxJnwFB?cluster=devnet) · [Lighthouse on mainnet](https://explorer.solana.com/address/L2TExMFKdjpN9kozasaurPirfHy9P8sbXoAN1qA3S95)

## Checking a signed observation across a router

A second independently deployed program reads a classic token holding before and after the route. In the first instruction it validates the account and compares every projected byte to the signed proposal. In the last instruction it binds the earlier instruction's program, discriminator and holding address, borrows the starting reading and measures the live account. The route can invoke another program or choose its amount from live state. Its instruction data supplies no evidence to this observer. [First local ledger](observation-localnet.json) · [Second local ledger](observation-crosscheck.json) · [Finalized devnet messages](observation-devnet.json)

| Transaction | Result | Total CU | Signed v0 bytes | Writable keys |
| --- | --- | ---: | ---: | ---: |
| Lighthouse memory and opaque route | Gain of 4 | 6,457 | 455 | 4 |
| Signed starting observation and same opaque route | Gain of 4 | 1,933 | 447 | 3 |
| Stale starting amount | Refused before the route | 199 | 447 | 3 |
| Incorrect required change | Route rolled back | 1,937 | 447 | 3 |
| Check an SPL account-authority handoff | New authority recorded by SPL | 638 | 381 | 2 |

The extended workload ran 28 signed transactions on each of two local 4.4.2 validators and public devnet. A second projection returned the holding's authority. It accepted a real change to the specified authority, rejected an unchanged authority and rolled back a change to a different authority. Read-only public replay checks the confirmed authority change against the finalized transaction's pre- and post-token-balance metadata. The balance projection also refused a different mint, a different final holding and an instruction from a different issuer. [Finalized observed route](https://explorer.solana.com/tx/bVvsHNXjfsdedTXjsn2H9Zn5DFghkESgec17XRpTDjXgfefGXEVbnCHdsmoPDnzAo9Nwqjcg5zAWxeFqaosD1qf?cluster=devnet) · [Authority handoff](https://explorer.solana.com/tx/39FYN8RUkKjWFUwiA5LhYG5oS6MiXa6FQzJ2FzRZRCUiNdppHARzY6ZUQBWs67uPeb5oZ3aR4VrR4xXRuAp6Ui5m?cluster=devnet) · [Stale start](https://explorer.solana.com/tx/4HcSgZ2vwwMA7Lq4sbhPfJ7quBLVyHgEec46VRPFQCjumiyMtsmSE73SKW9oT6TU3ZPM5Un8nHYFTCkmEJVJD89E?cluster=devnet)

The fixture observer at `7sR7RJuJUAMibPodbVirkuScyvUXXHzNnF6a4a1dkvqj` was upgraded before these measurements to check exact wire bytes and load each endpoint once. The 10,856-byte local ELF had SHA-256 `cd7477f700bc60b97c1542e7ce37f36f1d90defdd81d092967e55ff94fa14f43`. Every byte matched the public program, which retained 104 zero bytes at the end of its 10,960-byte allocation. The complete public dump hashed to `1f6837e7e25e4a5567443af8b12f53b84063cd14ca43d19f1d40b92abed22291`. The dedicated payer received an additional 0.055 devnet SOL and finished with 0.004518958. The 28 application transactions charged 155,000 lamports in fees. The configured devnet wallet funded the upgrade buffer and its transaction fees. Mainnet collection was read-only. [Final upgrade](https://explorer.solana.com/tx/2EkzDWt6ioVGGc5Hiob656fyYAGFFW66FvyE5VksHA3Q34vMjHLwkcKass5CpK4YH37qWsMMUB9viqPpgiNu2J2e?cluster=devnet) · [Devnet funding](https://explorer.solana.com/tx/3YpzjzsX45roSZAqWyTNZsGHTwduPsUCNhPP1Gfex6oafyd2PG1BXNeKE5nUcQUfH9ZP7E7qyPT3FcteZu5XnWj8?cluster=devnet)

## Mainnet source comparison

Twelve successful finalized mainnet transactions sampled from Jupiter's four published ledger addresses produced six matched top-level capture and consumption intervals. All six passed the holding writable to an outer program outside the checked SPL instruction interpreter. Readers can replay the signed messages and inspect exactly which instructions had the account. [Signed mainnet sample](mainnet-ledgers.json) · [Source study and sample limits](../../research/framework-study-2026-11-30.md)

The replay also compares the complete signed key lists of the six matched mainnet messages. Four pairs had different fee payers and a shared writable ledger. In one pair, removing that one key from the comparison eliminated the only conflicting account. Those public transactions landed at slots 475655496 and 475654955. The result identifies a real shared write that framework design can target. It supplies no measurement of scheduler delay. [First message](https://explorer.solana.com/tx/Q8dU1LKyhS4ruHjtpNxcrjF4nvcuMR3mWzYAuPKsurBkcsbRcNu69UmwWfSVucS1fWyy4muVNc6uxumdHqKinYZ) · [Second message](https://explorer.solana.com/tx/2onQZBGBrUKaXUtDi3Xssh86NruvUivHUZKWnXQoWTDQ8cNS3JXS5JjRYz27jiG8m2pTWyffsSj4BRZ7AkbAv7NG)

## Reproduce

Use the workspace Rust toolchain, Solana build tools, Node and an Agave validator supporting sBPF v3. Start in the framework repository.

```sh
cargo test --locked -p hopper-lang --test account_changes --test account_facts
cargo build --locked -p hopper-cli
out=target/reproduce-account-changes
sdk=$out/sdk
archive=audit/account-changes-2026-11-30
mkdir -p "$sdk"
npm install --prefix "$sdk" @solana/web3.js@1.98.4 @solana/spl-token@0.4.14 @solana/kit@8.6.0 typescript@7.0.2
for fixture in account-changes account-observation; do
  cargo build-sbf --arch v3 --manifest-path "bench/$fixture/Cargo.toml" --sbf-out-dir "$out" -- --locked
  target/debug/hopper compile --emit manifest --package "hopper-$fixture" --out "$out/$fixture.json"
  target/debug/hopper compile --emit ts "$out/$fixture.json" --out-dir "$sdk/$fixture"
  node "$sdk/node_modules/typescript/bin/tsc" --strict --skipLibCheck --target ES2020 --module Node16 --outDir "$sdk/$fixture/js" "$sdk/$fixture/index.ts"
done
node scripts/test-account-changes.cjs "$sdk/account-changes" --replay "$archive/localnet.json"
node scripts/test-account-changes.cjs "$sdk/account-changes" --replay "$archive/crosscheck-localnet.json"
node scripts/test-account-changes.cjs "$sdk/account-changes" --devnet-replay "$archive/devnet.json"
node scripts/test-account-changes.cjs "$sdk/account-changes" --replay "$archive/observation-localnet.json"
node scripts/test-account-changes.cjs "$sdk/account-changes" --replay "$archive/observation-crosscheck.json"
node scripts/test-account-changes.cjs "$sdk/account-changes" --devnet-replay "$archive/observation-devnet.json"
node scripts/replay-jupiter-ledgers.cjs "$sdk/account-changes" "$sdk" --replay "$archive/mainnet-ledgers.json"
```

The following starts an isolated local validator with the real Lighthouse executable and freshly created token accounts. Point `HOPPER_QUOTE_VALIDATOR` at the 4.4.2 executable if required. The runner takes a fresh output directory and verifies each loaded program. The two Hopper deployment addresses are used only in this local ledger.

```sh
solana program dump L2TExMFKdjpN9kozasaurPirfHy9P8sbXoAN1qA3S95 "$out/lighthouse-mainnet.so" --url https://api.mainnet-beta.solana.com
node scripts/test-account-changes.cjs "$sdk/account-changes" "$out" 6HoPgEw5R8oEGNyVKTM1qfynrbJ9MeTXp2KcVMTjJBVp "$out/run" --observation 7sR7RJuJUAMibPodbVirkuScyvUXXHzNnF6a4a1dkvqj
```
