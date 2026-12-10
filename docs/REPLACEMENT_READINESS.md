# Can I replace my existing program with Hopper?

The weighbridge fixture implements all 13 instructions in its Anchor 1.2.0
IDL. It gives us a concrete migration target with two zero-copy layouts and
a variable-length Borsh ledger. The same claim for an arbitrary Anchor,
Quasar, Pina or Pinocchio application would require evidence from that
application and its clients.

| Question | What we can demonstrate | What still needs testing |
| --- | --- | --- |
| Will existing instructions work? | `require_all_instructions` checks selector coverage. Anchor's original Rust and TypeScript clients encode the same 55 calls across all thirteen handlers, byte for byte, and both compiled programs answer each one alike. | Repeat on an independently maintained program with multiple signers, CPI callers, events and a deployed client. |
| Can I keep my accounts? | Both compiled programs write Ledger and Dial accounts, read each other's output and agree on the complete account bytes, including spare capacity. On public devnet the original client exercised all thirteen instructions before and after the loader upgrade. Five reads of the original accounts returned the same eight bytes. [Devnet receipts](../audit/weighbridge-devnet-2026-12-10/README.md) | Exercise several historical account versions from the same application and compare failures as well as successful reads. |
| How much work is a port? | `hopper port` scaffolds the crate, imports the IDL and account roles, preserves custom error numbers, and can cross-check handler names against the Anchor source. Every stub takes its original arguments already decoded, strings, enums with payloads and nested vectors included, so a port writes no parser. The weighbridge's own parsers were replaced by the generated ones and every row got cheaper. [Numbers](../bench/anchor-idl/README.md#generated-views-against-parsers-written-by-hand) | Measure how long independent developers take to implement, debug and deploy a working port. An IDL cannot supply the original business logic. |
| Will it cost less? | Compare each instruction, signer path and program size in the pinned fixtures. Raw hello and macro hello have separate entries. | Close every trailing row with the same checks and run the rest of the fixtures against the new build. |

Start with the [working migration and reproduction commands](../bench/anchor-idl/README.md).
The [treasury audit](../audit/treasury-cu-2026-12-09/README.md) includes the
ELF sizes, signers and peer verifier inputs. Hopper 0.6.0 remains unreleased.

## The three remaining measurements

| Instruction | Hopper | Best pinned peer | Difference |
| --- | ---: | ---: | ---: |
| Treasury pause as guardian | 66 CU | Quasar 65 | 1 CU |
| Treasury deposit | 1,227 CU | Quasar 1,217 | 10 CU |
| Macro hello | 112 CU | Pinocchio 111 | 1 CU |

The [December 10 public runs](../audit/weighbridge-devnet-2026-12-10/README.md)
check Hopper independently of the peer comparison. The admin pause path also
cost one extra CU in the local runner, 63 against 62. Raw hello measured
105 CU and has its own entrypoint contract.
