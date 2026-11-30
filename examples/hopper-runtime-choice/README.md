# Let a provider choose the record during execution

A merchant authorizes seven units of stock for either of two bins. A provider returns the assigned bin when the transaction runs. The wallet can prepare one instruction while either assignment is still possible.

`receive` accepts two bin IDs and a quantity. The merchant signs for the provider program, its feed account and the candidate stock pages. The provider receives only the read-only feed. After the CPI, Hopper checks the program ID that set the return data and requires exactly eight bytes. It then checks the returned ID against the signed alternatives before borrowing one quantity from its canonical page. The source program and the consumer can be deployed under different program IDs. The recorded producer ID identifies a program, not a particular invocation frame. [Program](src/lib.rs) · [Independent bytecode test](../../bench/framework-comparison/verifier/tests/runtime_choice_sbf.rs)

## Build the client

In the source workspace, export the manifest and generate the TypeScript modules.

```sh
hopper compile --emit manifest --package hopper-runtime-choice --out assignment.json
hopper compile --emit ts assignment.json
```

Save each output section under its indicated filename in one directory. With `@solana/web3.js` installed, import `planIndexedWrites` and `createReceiveInstruction` from the generated index.

```typescript
const first = 0n;
const second = 1n;
const pages = planIndexedWrites("StockPage", programId, merchant, [first, second], 2);
const ix = createReceiveInstruction(
  { first, second, quantity: 7n },
  { merchant, producer, feed },
  programId,
  pages,
);
```

Open the candidate pages once with `open`. The sample provider stores a little-endian `u64` in an eight-byte account it owns. Its `publish` instruction requires that account's signature. A merchant choosing a different provider authorizes that provider to select either signed bin.

The Rust planner produces the ordered pages and per-ID slots from the same manifest.

```sh
hopper-topology index-candidates assignment.json StockPage <program-id> <merchant> 2 0 1
```

To inspect the accounts and requested privileges for the entire public example, run the following from the workspace root. The plan binds `receive` and its provider CPI to the manifest. The provider gets the feed. The outer instruction additionally needs the merchant and the possible stock pages.

```sh
hopper-topology call-footprint examples/hopper-runtime-choice/footprint.json 991uiD5XN9DEJKHBNN2jRwxfjAh1hwWwJr6dC6C3qMDq=audit/runtime-choice-2026-11-28/manifest.json
```

When you already have `ix` from the SDK, pass its program ID, metas and data as `entryInstruction`. The planner fills in all five outer positions from the built instruction. Supply the nested provider call separately. The test compares both input forms to the finalized messages. [Generated entry format](../../crates/hopper-topology/README.md#use-a-generated-entry-instruction) · [Client check](../../scripts/test-runtime-choice-client.cjs)

With this layout, IDs 0 and 1 require two writable pages. IDs 0 and 4 share a page and consume one writable slot in the transaction. If the merchant signed for 0 and 1 and the provider returns 4, the program refuses the update even though its page is writable. An absent selected page also fails. Every supplied writable page contributes to the transaction's locking footprint, including the page that execution leaves untouched.

The generated client supplies the canonical candidate pages. A hand-built instruction may supply other unused keys within the suffix bound. The handler checks all supplied positions for aliases and checks the selected page's address, owner, layout and writability.

## Run the compiled program locally

```sh
cargo build-sbf --arch v3 --manifest-path examples/hopper-runtime-choice/Cargo.toml --sbf-out-dir target/runtime-choice -- --locked
HOPPER_RUNTIME_CHOICE_SBF="$PWD/target/runtime-choice/hopper_runtime_choice.so" cargo test --locked -p hopper-framework-verifier --test runtime_choice_sbf -- --ignored --nocapture
```

Set the environment variable to an **absolute** ELF path when launching through Cargo from a different working directory. The test reuses identical instruction data and account metas with different feed states and checks all resulting account data, owners and balances.

On public devnet, the same instruction bytes and account list credited bin 0 and then bin 1 with 13 units after the feed changed. The two receives used 2,406 and 2,408 CU. The provider was the same deployed executable called by CPI. Separate program IDs were tested locally. The runner verified all account bytes and the deployed binary. [First receive](https://explorer.solana.com/tx/5k65T7WZeGtiP9PQYBwwJsohzLEZ3xfiWP6fXHWngDzUWipsStpEJvxgfLMRWAA1AiduzKycey5FzRyjeETXiTYL?cluster=devnet) · [Second receive](https://explorer.solana.com/tx/3h2CZYFopaKy9vr4JT3DRFR459bR35AQwwHUJvKbAhvEucgimpTFDL6ih8UgMhv2giVPGzfC9WqXFgor9RMfXMxm?cluster=devnet) · [Finalized fixture including refusals](../../audit/runtime-choice-2026-11-28/devnet.json)
