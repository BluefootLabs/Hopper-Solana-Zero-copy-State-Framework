# Issue capped ticket numbers from independent Solana accounts

Suppose eight venues sell tickets for one event. The organizer promises that every serial from 0 to 63 can be issued once. If every sale increments the organizer's counter, all venues compete for the same writable account. Here the organizer divides the available serials before sales begin. Each venue signs against its own 96-byte Hopper account. The event's public key travels as instruction data and identifies the namespace without loading the organizer's account.

This is a source-workspace experiment. It allocates serials for applications such as numbered inventory or game rewards. An application handling admission, payments, redemption, ownership or minting must implement those operations separately.

## Declare the program

Enable Hopper's `proc-macros` feature and put this declaration at the root of a standalone program crate alongside its allocator and panic handler. The program name and layout name are customizable. The v1 instruction tags and receipt encoding are fixed.

```rust
hopper::serial_namespace!(tickets, state = TicketRange, disc = 93);
```

This emits the checked handlers and their manifest. From the workspace, `hopper compile --emit manifest --package hopper-ticket-ranges --out target/ticket-ranges/manifest.json` generates the source-derived schema. For this declaration the 96-byte layout fingerprint is `8bbcb3d9ee3fb461`. The TypeScript client generator emits `createOpenInstruction`, `createSplitInstruction`, `createIssueInstruction` and `createRefillInstruction`. [Program crate](src/lib.rs) · [Macro implementation](../../src/serial_namespace.rs)

## Instructions

All integers are little-endian `u64`. The first instruction byte selects the operation. A fresh account signs its creation.

| Tag | Instruction arguments in wire order | Accounts in order | Effect |
| --- | --- | --- | --- |
| 0 | `open(cap)` | writable signer authority, fresh writable signer root, System Program | Creates namespace equal to the root key with available interval `[0, cap)`. |
| 1 | `split(expected_end, count, delegate_pubkey)` | writable signer parent authority, writable parent, fresh writable signer child, System Program | Moves the unissued suffix into the child. The delegate may issue or subdivide it. |
| 2 | `issue(namespace_pubkey, expected_next, count)` | signer range authority, writable range | Advances the range cursor and returns 48 bytes containing the namespace, first issued serial and exclusive end. |
| 3 | `refill(expected_end, expected_empty, count)` | signer donor authority, signer receiver authority, writable donor, writable receiver | Moves an unissued suffix into an exhausted range in the same namespace, reusing the existing account and its rent deposit. |

For example, split the last 20 tickets from a 100-ticket root. The child starts at 80. Issuing three tickets returns `[80, 83)`. A retry with an expected cursor of 80 fails. Splitting the child again can delegate any unissued suffix inside `[83, 100)`. A transaction consuming return data through CPI must check its producer program and expected namespace. A receipt alone conveys no right to redeem a ticket.

## Why the cap holds

At creation the root owns the entire interval. A split replaces one available interval with two disjoint intervals whose union is the original. Issue removes a nonempty prefix and returns precisely that prefix. Refill moves an unissued suffix into an empty interval. Both authorities consent and both accounts identify the same namespace. Solana commits the two account writes atomically. Together these four transitions conserve every serial across available and issued sets. Account closure, administrative resets or upgrade-authority changes to the program would require a new analysis.

Refill can move an account's cursor backwards to smaller, still-unissued numbers. A client should identify a ticket by namespace and serial and use the expected cursor when submitting an issue. Applications that need sale order to match global serial order require a different contract. A venue can run out before a cooperating donor is available. Refill temporarily locks both ranges. A shared payment vault or fee sponsor can introduce a common write across otherwise independent sales.

## Public devnet

Two operators divided a cap of 12. The second issued `[8,12)` and exhausted its range. Both signed a refill that transferred `[5,8)` from the first range into the same second account. The issuers then consumed `[0,5)` and `[5,8)` in separate finalized transactions. The two compiled messages shared no writable keys, and neither included the root. The runner checked the producer and bytes of all three returns, the final owner and full 96 bytes of each range and root, and the on-chain executable before and after the run. [Finalized evidence](../../audit/serial-namespace-2026-11-27/devnet-receipt.json) · [Devnet program](https://explorer.solana.com/address/Ga9kcKJ2M5ror9Ui5hhRXiBQMt1innfHThKNMQFRG7Xn?cluster=devnet)

| Successful instruction | Devnet CU |
| --- | ---: |
| Open | 1,509 |
| Split | 1,808 |
| Issue | 700 |
| Refill | 1,146 |

The nonempty receiver, wrong receiver authority and stale issue each finalized with the expected application error. Earlier three-instruction builds measured 647 CU for issue in Mollusk. The four-instruction build costs 53 CU more on that fixture. Each range retained its 1,137,920-lamport rent deposit across the refill. The 11 test transactions incurred 80,000 lamports in devnet fees, excluding deployment. [Deployment](https://explorer.solana.com/tx/27J4QnEBrD86UtL1hGGEHbKmQ8acTUpw5XBwehU2qGxL7MsbznPRa4LgGmfLdsWpFovTdbzKobpwYbAeP7vatsds?cluster=devnet) · [Refill transaction](https://explorer.solana.com/tx/tFt1pWFRB6PcCGfPB8k6q1uyzufGLbynbCvPD4nH8VaEnY1KNNvY47vqMZS5UFWXEqpXzRDDnJNrJqbcabmKhNT?cluster=devnet) · [Devnet runner](../../scripts/test-ticket-ranges-devnet.py)

## Reproduce

Run from the repository root with Cargo and cargo-build-sbf. These PowerShell commands execute the compiled program in Mollusk.

```powershell
cargo build-sbf --arch v3 --manifest-path examples/hopper-ticket-ranges/Cargo.toml --sbf-out-dir target/ticket-ranges -- --locked
$env:HOPPER_TICKET_ELF = (Resolve-Path target/ticket-ranges/hopper_ticket_ranges.so).Path
cargo test --locked -p hopper-ticket-ranges --test issuance -- --ignored --nocapture
```

To repeat the public run, use a funded devnet payer, a compatible build of the deployed ELF, and the workspace `hopper` and `hopper-topology` binaries. The script checks the devnet genesis and executable before submitting. It stores the fresh test keypairs under the ignored output directory. The shareable file is `evidence.json`.

```powershell
hopper compile --emit manifest --package hopper-ticket-ranges --out target/ticket-ranges/manifest.json --force
python scripts/test-ticket-ranges-devnet.py --program Ga9kcKJ2M5ror9Ui5hhRXiBQMt1innfHThKNMQFRG7Xn --payer <devnet-keypair> --elf target/ticket-ranges/hopper_ticket_ranges.so --manifest target/ticket-ranges/manifest.json --hopper hopper --loom hopper-topology --out target/ticket-ranges/my-devnet-run
```

The eight-issuer test issued all 64 serials, matched every receipt against the unsplit counter, checked all range-account bytes, and reached the same final state in forward and reverse order. It also exercises exhausted parents, retries, wrong authority and namespace, out-of-range counts, arithmetic overflow, and reuse of a child account. A second test traversed 342 reachable interval states and 1,140 successful sBPF transitions for a cap of three with up to three accounts. At every step it accounted for each serial exactly once across issued numbers and live ranges.

| Eight compiled Solana messages | Pairs sharing a key with at least one writer |
| --- | ---: |
| All issue against one counter, distinct payers | 28 of 28 |
| Eight delegated ranges, distinct payers | 0 of 28 |
| Eight delegated ranges, one fee sponsor | 28 of 28 |
| Eight delegated ranges, separate buyers paying one treasury | 28 of 28 |
| Eight delegated ranges, separate buyers paying separate tills | 0 of 28 |

The last two rows execute a System Program transfer followed by ticket issuance in the same Mollusk transaction. The test checks the payment balance and the returned interval. Repeating a stale purchase rolls back its transfer. Till ownership, withdrawals, price enforcement and checkout policy belong to the application.

The sBPF v3 ELF in the public run was 29,760 bytes, SHA-256 `af09d88eba4b0da3fd0bf3f29947a9eb44cba982de1b772699cd34cccaf3bffb`. The eight-venue payment scenarios above were executed in Mollusk. The two-venue public run establishes correctness on devnet. Cluster throughput and inclusion latency remain unmeasured. [Verifier](tests/issuance.rs)

For the same account-overlap check on saved RPC responses from your own application, see [Hopper Loom](../../crates/hopper-topology/README.md#compare-two-transaction-messages).
