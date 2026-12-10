# The weighbridge upgrade on public devnet

Anchor 1.2.0 ran all thirteen instructions. The upgradeable loader then
installed Hopper at the same address. The same Anchor client ran the thirteen
instructions again, followed by five reads against accounts created by the
original program. All 31 transactions finalized. The public test uses a
fresh program address in both builds and in the client's IDL.

| Deployment | Slot | ELF | Evidence |
| --- | ---: | ---: | --- |
| Original Anchor | 531515922 | 136,160 B | [Deploy](https://explorer.solana.com/tx/5txuAFRA6XJXCkRHENyBPZpNUwhckqbREiNTvRfqPtxwe1ycnaNX51qGBmcZnFeM6N7b3nNTGa3d4RSemsMTWf7i?cluster=devnet), [13 calls](anchor.json) |
| Hopper replacement | 531516585 | 29,208 B | [Upgrade](https://explorer.solana.com/tx/GEWEV4ExFbyoxgxawoMFTU3qruWAAHoLmovXhq9JX4HNeh7nfG4Jyqhabxq42fw4cd8ZF786eHsaLkaVEw5fym6?cluster=devnet), [18 calls](hopper.json) |

The client verified the loader's executable bytes and deployment slot at both
ends of each run. It compared all account bytes by SHA-256 and each returned
eight-byte value directly. On the second deployment it checked both fresh
accounts and the original Ledger, Dial and Scale. The two receipts include
the account addresses, returned bytes, transaction signatures and CU. Writes
include a System Program account creation in the same transaction.

Both builds used sBPF v3, platform-tools v1.57, a cdylib, full LTO, one codegen
unit and overflow checks. The Anchor build used size optimization to fit the
available devnet rent. The ELF sizes describe these two deployments.

To repeat with a new test address, set both the reference crate's
`declare_id!` and the imported weighbridge IDL's `address` to the new program
key before building. Deploy Anchor, run the client, upgrade to Hopper and
run the client again with the Anchor receipt as its last argument. Use
`@anchor-lang/core@1.2.0` and the [original client](../../bench/anchor-idl/reference/examples/devnet_takeover.cjs).

```sh
node bench/anchor-idl/reference/examples/devnet_takeover.cjs "$PROGRAM" "$DEVNET_PAYER" weighbridge.so anchor.json
# After upgrading the same program address to Hopper:
node bench/anchor-idl/reference/examples/devnet_takeover.cjs "$PROGRAM" "$DEVNET_PAYER" hopper_anchor_idl_replacement.so hopper.json anchor.json
```

The [original macro hello](hello.json) measured 113 CU and 824 bytes.
The [updated macro hello](hello-optimized.json) measured 112 CU and 816
bytes. Empty data, an unknown selector and a missing signature all
produced their expected errors on public devnet. The pinned Pinocchio
measurement is 111 CU.

The [treasury flow](treasury.json) exercised all ten instructions on a fresh
devnet deployment. It checked balances, proposal execution and account
contents and matched the deployed ELF before and after the flow. Guardian
pause cost 66 CU and deposit cost 1,227 CU. The 21,208-byte ELF matches the
local peer-verifier run by SHA-256.

We also built 21 treasury alternatives and ran all ten instructions with
both the guardian and admin versions of the verifier. The trials changed
the authority comparison, pause-byte normalization, overflow check,
transfer borrow checks and the point where the destination releases its
exclusive borrow. The best costs were still 66 CU for guardian pause, 63
for admin pause and 1,227 for deposit. One variant saved eight bytes while
leaving all three costs unchanged. The deployed treasury is the control.
[Per-build hashes, sizes and instruction costs](treasury-trials.json)

## Workspace checks

All 87 deployable workspace packages built from an empty Cargo target on
sBPF v3 with platform-tools v1.57. Against the December 9 matrix, 80 ELFs
matched byte for byte, six changed and one program was added. The counter,
vault, raw hello and treasury matched their previous binaries. The
[build record](builds.json) lists every package, size and SHA-256.

The library suite passed 1,984 tests with one ignored. The compiled tests
passed all 11 Anchor interoperability cases, seven treasury cases and six
vault cases. The original Rust and TypeScript clients also agreed on all
39 wire cases for the first seven instructions. Workspace formatting and
Clippy passed with warnings treated as errors.
