# Can I replace my existing program with Hopper?

Published and fixture clients have run across loader upgrades. The weighbridge covers all
13 instructions in its Anchor 1.2.0 IDL, including a variable-length Borsh
ledger. Drift's independently maintained token faucet covers all three legacy
instructions, PDA signing and SPL Token CPIs with its published TypeScript
SDK. We can name the operations and versions that work. A percentage for
every Anchor, Quasar, Pina or Pinocchio application would need a defined
population and a much broader migration study.
[Drift client and upgrade](../audit/port-verification-2026-12-11/README.md)

Whirlpool's historical pool now has a state-changing upgrade test. An immutable external program set the fee through the original executable, restored the historical bytes, then set the same fee through Hopper. One Anchor account subscriber observed all three writes. Both executables preserved the pool on an excessive fee and a wrong authority. Coverage here is the fee-setting instruction. [Whirlpool inputs and receipts](../audit/whirlpool-fee-upgrade-2026-12-11/README.md)

Marinade's SDK 6.1.0 IDL and Anchor 0.28.0 event listeners also survived a private upgrade. An immutable Pinocchio caller paused and resumed the historical account on each side. All four events matched the expected bytes, signatures and slots. Both implementations changed only the pause byte and preserved all 2,616 account bytes on three refusals. [Fixture and ten transaction receipts](../audit/framework-cycle-2026-12-12/marinade/README.md)

Drift's faucet now has a second upgrade test. An immutable Pinocchio caller
sent the same mint instruction before and after the upgrade. Two subscriptions
stayed connected. The account listener saw balances of 513 and 1,026, and the
log listener matched each confirmed transaction. The complete mint went from
7,710 CU to 3,083 CU. [Caller, receipts and reproduction](../audit/drift-cpi-upgrade-2026-12-11/README.md)

| Question | What we can demonstrate | What still needs testing |
| --- | --- | --- |
| Will existing instructions work? | Two weighbridge clients agree on 55 calls across 13 handlers. Drift's SDK drives all three faucet operations. Marinade's client decodes both pause and resume events across a state-changing upgrade through an external caller. | Check each additional application instruction against its published client and original executable. |
| Can I keep my accounts? | Both compiled programs write Ledger and Dial accounts, read each other's output and agree on the complete account bytes, including spare capacity. On public devnet the original client exercised all thirteen instructions before and after the loader upgrade. Five reads of the original accounts returned the same eight bytes. [Devnet receipts](../audit/weighbridge-devnet-2026-12-10/README.md) | Exercise several historical account versions from the same application and compare failures as well as successful reads. |
| How much work is a port? | `hopper port` scaffolds the crate, imports the IDL and account roles, preserves custom error numbers, and can cross-check handler names against the Anchor source. Every stub takes its original arguments already decoded, strings, enums with payloads and nested vectors included, so a port writes no parser. The weighbridge's own parsers were replaced by the generated ones and every row got cheaper. [Numbers](../bench/anchor-idl/README.md#generated-views-against-parsers-written-by-hand) | Measure how long independent developers take to implement, debug and deploy a working port. An IDL cannot supply the original business logic. |
| Will it cost less? | Compare each instruction, signer path and program size in the pinned fixtures. Raw hello and macro hello have separate entries. | Close every trailing row with the same checks and run the rest of the fixtures against the new build. |

Start with the [working migration and reproduction commands](../bench/anchor-idl/README.md).
The [treasury audit](../audit/treasury-cu-2026-12-09/README.md) includes the
ELF sizes, signers and peer verifier inputs. Hopper 0.6.0 remains unreleased.

## Remaining instruction gaps

The [December 13 compiler comparison](../audit/call-records-2026-12-13/scorecard.md) includes Pinocchio's r2 entrypoint. Hopper leads or ties on 16 of 17 operations. Counter and vault creation lead at 1,448 and 1,356 CU. Treasury deposit ties Quasar's release branch at 1,217 CU, since a call's account record stopped writing the four fields the loader does not read. [What changed](../audit/call-records-2026-12-13/README.md) Default counter updates take 328 CU against Quasar master's 330 CU, and guardian pause ties Quasar master at 64 CU. A hold the entrypoint takes now lasts the instruction, and a creation refuses a target that already signs, which together removed most of the code that never runs on an accepted call. [What changed and what was dropped](../audit/scoped-holds-2026-12-13/README.md)

| Instruction | Hopper | Best pinned peer | Difference |
| --- | ---: | ---: | ---: |
| Macro hello vs log only | 112 CU | Pinocchio r2 105 | 7 CU |

The checked hello uses 112 CU and 736 bytes against 120 CU and 1,008 bytes for Pinocchio r2 with the same checks. Hopper's treasury is 18,392 bytes against 20,008 for Pinocchio r2. Pinocchio r2's log-only hello, counter and vault remain smaller than Hopper's, by 144, 160 and 360 bytes. The [typed creation frame](../audit/framework-bump-2026-12-12/README.md) saved 40 bytes across the comparison programs without changing account layouts.

Default counter state uses 25 bytes and 1,064,880 rent-exempt lamports in the VM. Storing seeds lowers increment to 167 CU and uses 57 bytes and 1,287,600 lamports. The five default layouts each require 104,400 more lamports than the smallest peer.

## Earlier comparisons

The [December 10 public runs](../audit/weighbridge-devnet-2026-12-10/README.md)
check Hopper independently of the peer comparison. The admin pause path also
cost one extra CU in the local runner, 63 against 62. Raw hello measured
105 CU and has its own entrypoint contract.

The [December 11 scorecard](../audit/framework-baseline-2026-12-11/README.md)
added stable Anchor and Pina 0.26.0 to every default row. Hopper led 14 of
17 instructions against the releases and 13 of 17 when the development branches enter the comparison. Each of its five default account layouts needs 104,400
more rent-exempt lamports than the smallest peer layout. Pina's optional
SIMD-0312 counter is 104 bytes smaller than Hopper's default executable.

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
handwritten Pinocchio in the pinned comparison. [Devnet receipts](../audit/treasury-cu-2026-12-09/devnet-2026-12-11.json)

Ports generated with typed arguments now fail compilation if a new IDL argument cannot be decoded.
For borrowed account and instruction sequences, indexed reads can use the
validated byte extent to skip preceding elements. In a two-instruction program,
reading the last of 128 one-byte votes fell from 2,189 to 1,047 CU. With 127
weighted votes preceding it, the same operation fell from 2,697 to 2,572 CU.
Both figures compare Hopper with the previous Hopper revision. The study
includes the peer implementations, Solana feature activations, all 21 measured
inputs and the independent migration and developer trials still needed.
[Source study and measurements](../research/borrowed-sequences-2026-12-11.md)

### From a Drift scaffold to a working port

The token faucet exposes three instructions. Its authority-transfer handler
derives the faucet config from the mint and checks that its stored admin
signed. The legacy IDL omits both rules. With the original crate supplied,
`hopper port` now shows the field type and source attributes beside the
generated field. A developer can see exactly which rules to implement.
The generated scaffold refuses the operation until the developer implements
those rules. The completed fixture initializes the original config layout,
mints through the token program and transfers mint authority with the
original signer seeds.
[Drift program](https://github.com/drift-labs/protocol-v2/blob/13e8e9b8d614f3b62e3a65a8c372c819e6529aeb/programs/token_faucet/src/lib.rs)

Hopper and Anchor 0.29.0 decoded the same admin, mint, mint authority and
bump from the deployed faucet's 105-byte config. Hopper borrowed the original
bytes and refused the same config with its last byte missing. The 2,496-byte
scaffold ran all three calls built with Drift's pinned Anchor client in the
local VM. Each reached an unfinished handler. A truncated mint amount returned
102 and an unknown selector returned 101. [Public bytes, client inputs and reproduction steps](../bench/anchor-idl/README.md#replay-a-scaffold-from-an-independent-legacy-idl)

The completed port used 4,190 CU for initialization, 1,741 CU to mint
and 2,509 CU to transfer authority in the paired VM run. The downloaded
Drift executable used 16,348, 6,368 and 10,353 CU on the same inputs.
On a local validator, the original SDK minted 513 units before the upgrade
and seven afterward. All three account data hashes, owners and lamport
balances matched across the upgrade. On public devnet a separate fresh
mint completed all three operations. Both refusals preserved state.
[Measurements, fixture source and receipts](../audit/port-verification-2026-12-11/README.md)

### What would change the readiness assessment

1. Run the [independent developer trial](../bench/anchor-idl/developer-trial.md).
   The [observer kit](../bench/anchor-idl/observer/README.md) is ready. Participants, completion rates, deployment times and the top three obstacles are still outstanding.
2. Keep Marinade's two-instruction event test, Drift's nested mint and Whirlpool's historical fee update as compatibility regressions. The Whirlpool trade-event probe separately covers delivery of a historical payload. Executing the swap and its asset transfers would extend that coverage. [Marinade upgrade](../audit/framework-cycle-2026-12-12/marinade/README.md) · [Whirlpool schemas and public receipt](../audit/whirlpool-wire-2026-12-11/README.md)
3. Close the three CU gaps above and reduce program and state sizes with the same account, borrow and write checks.
   Rebuild the pinned peers and replay all the other measured instructions.
   Compare CPI return handling against the current `anchor-next` branch
   alongside its RC4 release. [Source refresh](../research/borrowed-sequences-2026-12-11.md#december-11-source-refresh)

The faucet now reads and writes its four config fields by name from one IDL.
The port rebuilt to the same 15,408 bytes as its handwritten initializer. Its
published SDK replayed all three operations and both refusals against that
executable on public devnet. [Run with a fresh test mint](../audit/port-verification-2026-12-11/named-writes-devnet.json)
