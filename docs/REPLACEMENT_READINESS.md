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

A local inlining trial shrank the treasury executable from 21,208 to
21,144 bytes. On the same verifier it raised guardian pause from 66 to
67 CU and deposit from 1,227 to 1,228 CU. Extending inlining to handlers
with scalar arguments grew the executable to 21,928 bytes and produced
the same two regressions. We kept the existing code. [All ten measurements](../audit/treasury-cu-2026-12-09/inlining-2026-12-10.json)

## What we verified on December 10

The comparison runner reproduced all twelve pinned peer binaries and their
instruction results across hello, vault and treasury. Hopper's vault led on
all four instructions. Its treasury led on eight of ten. The three rows
above still decide the performance claim. [Peer rebuilds](../audit/peer-rebuild-2026-12-10.json)

We also rebuilt and ran all twelve peers from the updated Pina checkout
at `c88bc380`, including its Anchor v2 RC4 fixtures. All twelve
executables matched the pinned builds byte for byte. Every instruction
returned the same result and used the same CU. These runs cover hello,
vault and treasury. A capability claim across whole frameworks still
needs a source review against the current revisions.
[Pina lockfile changes](https://github.com/pina-rs/pina/compare/e54da905c161e366f4c0a4d164457aff6a6a4320...c88bc3801df2cdf87c449607855ca885502a4d55) · [Anchor v2 RC4](https://github.com/otter-sec/anchor/tree/2cdb58ba8fd9139942ffe235ed5c5c01072138b8)

For a port whose original source uses canonical bumps and standard seed
encodings, the scaffold can enforce the IDL's PDA recipes. A recipe it
cannot translate stops generation in that mode. Account-data seed paths
and programs with mixed bump policies still need hand-written checks.
On public devnet, the canonical address reached the unfinished handler.
Changing either the supplied account or the seed argument returned Anchor
error 2006. All three transactions finalized against the same verified
2,584-byte executable. [CLI usage](../tools/hopper-cli/README.md#start-an-anchor-port) · [PDA transactions](../audit/port-pda-devnet-2026-12-10.json)

With `decode { * }`, an imported variable-length Borsh account can expose
the same borrowed nested types as an instruction. For a supported modern
IDL, bind the external account first and pass its checked overlay to
`views::Ledger::from_account`. The view borrows strings and vector elements
from the account. Unused capacity after the last field is permitted.

The Ed25519 intent fixture finalized a signed transfer on public devnet.
The same proof submitted in a fresh transaction failed. The authority
nonce advanced once and exactly 37 lamports moved. [Signed-intent receipt](../audit/intent-ed25519-public-2026-12-10.json)

We also ran `hopper port` against Drift's token faucet with its original
crate and legacy IDL. It generated all three handler signatures. The Rust
source checks the faucet PDA and its admin, but that IDL omits the seeds
and the admin relation. A developer still has to recover those checks
from source. This exercise covers scaffold generation only.
[Drift faucet source](https://github.com/drift-labs/protocol-v2/blob/0ae3e3b1db782a6765c3525b3dec38ad4d9d3a62/programs/token_faucet/src/lib.rs) · [Faucet IDL](https://github.com/drift-labs/protocol-v2/blob/0ae3e3b1db782a6765c3525b3dec38ad4d9d3a62/sdk/src/idl/token_faucet.json)

The next replacement test needs an independently maintained application
with historical accounts and a client that branches on program errors.
Replay its transactions across an upgrade, including nested CPIs and event
decoding. Then ask developers unfamiliar with Hopper to complete that port
from the public instructions and record completion, time and where they
needed help. Those are still open tests of compatibility and developer experience.

## What changed on December 11

The 21,200-byte treasury completed all ten instructions on public devnet
at the same CU as the local verifier. It is 432 bytes smaller than
handwritten Pinocchio in the pinned comparison. The three trailing CU
rows above are still open. [Devnet receipts](../audit/treasury-cu-2026-12-09/devnet-2026-12-11.json)

Ports generated with typed arguments now fail compilation if a new IDL argument cannot be decoded.
For borrowed account and instruction sequences, indexed reads can use the
validated byte extent to skip preceding elements. In a two-instruction program,
reading the last of 128 one-byte votes fell from 2,189 to 1,047 CU. With 127
weighted votes preceding it, the same operation fell from 2,697 to 2,572 CU.
Both figures compare Hopper with the previous Hopper revision. The study
includes the peer implementations, Solana feature activations, all 21 measured
inputs and the independent migration and developer trials still needed.
[Source study and measurements](../research/borrowed-sequences-2026-12-11.md)

### What the Drift port still needs

The token faucet exposes three instructions. Its authority-transfer handler
derives the faucet config from the mint and checks that its stored admin
signed. The legacy IDL omits both rules. With the original crate supplied,
`hopper port` now shows the field type and source attributes beside the
generated field. A developer can see exactly which rules to implement.
The scaffold still refuses the operation. A complete port must initialize
the original config layout, mint through the token program and transfer mint
authority under the original signer seeds.
[Drift program](https://github.com/drift-labs/protocol-v2/blob/13e8e9b8d614f3b62e3a65a8c372c819e6529aeb/programs/token_faucet/src/lib.rs)

Hopper and Anchor 0.29.0 decoded the same admin, mint, mint authority and
bump from the deployed faucet's 105-byte config. Hopper borrowed the original
bytes and refused the same config with its last byte missing. The 2,496-byte
scaffold ran all three calls built with Drift's pinned Anchor client in the
local VM. Each reached an unfinished handler. A truncated mint amount returned
102 and an unknown selector returned 101. [Public bytes, client inputs and reproduction steps](../bench/anchor-idl/README.md#replay-a-scaffold-from-an-independent-legacy-idl)

For this application, the next acceptance test is to run the original
TypeScript client through those three operations on both executables.
Compare mint authority, token balances, config bytes and the result of a
second initialization or an unauthorized transfer. Count developer time
separately from instruction cost. The weighbridge and the faucet exercise
different account and client contracts. Neither alone establishes a
replacement percentage for all programs.
[Drift client](https://github.com/drift-labs/protocol-v2/blob/13e8e9b8d614f3b62e3a65a8c372c819e6529aeb/sdk/src/tokenFaucet.ts)
