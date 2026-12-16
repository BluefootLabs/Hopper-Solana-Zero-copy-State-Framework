# Account storage and deployment size · December 15, 2026

[Compiler scorecard](scorecard.md) · [Deployment scorecard](packed.md) · [Paired runs](deployments.json) · [Tests](verification.json)

The counter packs to **2,768 bytes** and increments in **322 CU**.
Checked hello packs to **384 bytes** and still uses **112 CU**.
The [compiler outputs](builds.json) of all 28 programs match the
[previous run](../member-storage-2026-12-15/builds.json). All five
account lengths, rents and stored fingerprints remain unchanged.

| Program | Compiler bytes | Compact headers and folded returns | With short loads where supported | Smallest peer with the same options |
|---|---:|---:|---:|---:|
| Checked hello | 736 | 392 | 384 | 240 log only, 648 checked r2 |
| Counter | 3,200 | 2,856 | 2,768 | 2,760 |
| Vault | 5,960 | 5,616 | 5,616 | 5,520 |
| Treasury | 17,688 | 17,344 | 17,344 | 18,920 |

Hopper leads or ties on 16 of 17 CU rows and three of four compiler
sizes. In deployment copies it leads on 16 instructions and one size.
Pinocchio r2's log-only hello uses 105 CU. Its checked hello uses 120 CU
before packing and 119 after. The 18,920-byte treasury uses a
[local r2 variant](../member-storage-2026-12-15/pinocchio-permissions.patch)
with one permission byte. Plain r2 packs to 19,184 bytes.

## Proposal storage

The [compiled test](../../bench/framework-comparison/verifier/tests/treasury_fixture_sbf.rs)
starts with one new proposal. Two members alternate votes. Either can
vote first. For each count from 1 to 255, one of those two histories
ends with member two. The test executes a copy of that proposal at
each count, keeping the unexecuted version for the next vote.

That gives **510 different proposal records** at the same PDA. For
each record the test compares the full account, including the header,
last approver and all other fields, with the initial record adjusted
only for that fixed last approver, count and execution flag. A 256th
approval returns `ArithmeticOverflow` without a write in both histories.
The [two test runs](verification.json) cover compiler and packed images.
The benchmark counts approvals and blocks consecutive votes by one signer.
It does not enforce a quorum of distinct people.

A byte has 256 values. Combining just these two fields in one byte would
lose information. Keeping seven count bits fails at 128, and a sentinel
for executed proposals loses the final count. This rules out that field
packing under the existing contract. It says nothing about a different
account model.

| Account | Data bytes / lamports | Smallest peer bytes / lamports |
|---|---:|---:|
| Counter | 18 / 375,950 | 10 / 355,350 |
| Vault | 58 / 478,950 | 50 / 458,350 |
| Treasury | 93 / 569,075 | 85 / 548,475 |
| Member | 91 / 563,925 | 83 / 543,325 |
| Proposal | 156 / 731,300 | 148 / 710,700 |

With matching member packing, every row still costs eight bytes and
20,600 lamports more. The [same-PDA replays](same-pda.json) use the
[alternate counter](../layout-identity-2026-12-15/alternate.patch)
and the current one, both packed. They have the same account length,
tag, bump, address and owner. All 12 attempts to cross layouts returned
`InvalidAccountData` at 41 CU with unchanged accounts. The other 12
calls either incremented correctly or returned `ArithmeticOverflow`
at the maximum count. No address recipe, field capacity, instruction
argument, rent payer or authentication check changed.

## Compiler experiments

The first alternative borrows the program ID in the hash input after
the owner check. That avoids copying four words but adds a slice to
the hash call. The next two alternatives change the overflow calculation
on the rent path. Each used the full comparison including the account
walk and stored-authority builds. All three changes were reverted.

| Candidate | Counter bytes | Create / update CU | Vault bytes | Vault create CU |
|---|---:|---:|---:|---:|
| [Original](../member-storage-2026-12-15/flows.json) | 3,200 | 1,447 / 325 | 5,960 | 1,355 |
| [Borrow ID](borrow-id/variant.patch) · [grid](borrow-id/flows.json) | 3,184 | 1,447 / 333 | 5,960 | 1,355 |
| [Broadcast sign](signed-mask/variant.patch) · [grid](signed-mask/flows.json) | 3,208 | 1,448 / 325 | 5,968 | 1,356 |
| [Broadcast carry](carry-mask/variant.patch) · [grid](carry-mask/flows.json) | 3,216 | 1,448 / 325 | 5,976 | 1,356 |
| [Strict repeat](flows.json) | 3,200 | 1,447 / 325 | 5,960 | 1,355 |

## Short loads

The opt-in [packer](../../tools/hopper-cli/src/cmd/pack.rs) works on
sBPF v3 images. A two-slot `LDDW` can use a one-slot `MOV64` when
sign-extending its low 32 bits produces exactly the original value.
The [first pass](short-loads/variant.patch) cut the [folded counter](short-loads/deployments.json)
from 2,856 to 2,800 bytes at 1,446 / 324 CU.

The [second pass](stack-store/variant.patch) recognizes a constant used
to initialize a stack slot. If the destination register is overwritten
before its next use, one immediate store replaces the load and store.
The scan stops at control flow, a register use or an unfamiliar instruction.
This [saved another 32 bytes](stack-store/deployments.json) on the counter
and two CU on each call. The final run reproduced these results.

The packer maps instruction starts to their new positions. Every branch,
direct call and entrypoint must resolve. Syscall hashes are unchanged.
The packer rejects entry into the upper half of a load or into an absorbed
store. A register call may take its destination from memory, so the tool
refuses that image. The harness then keeps the original folded image.
The CLI never silently substitutes another option.

The [measurement script](measure.py) tried the same options on the
28 grid entries, 19 pinned optional builds, one additional member
variant and ten local entries. Of those 58 entries, 42 shrank and 16
kept their previous deployment copies, including Hopper vault and
treasury. Across 217 instruction measurements 80 got cheaper and
none cost more. Some entries repeat a compiler image under a separate
verifier. The 58 entries are not 58 distinct programs.

| Deployment counter | ELF bytes | Create / update CU | Account bytes / lamports |
|---|---:|---:|---:|
| Default | 2,768 | 1,444 / 322 | 18 / 375,950 |
| Account walk | 3,464 | 1,469 / 330 | 18 / 375,950 |
| Stored authority, canonical | 3,016 | 3,036 / 164 | 50 / 458,350 |
| Stored authority, any nonzero valid bump | 2,608 | 1,453 / 164 | 50 / 458,350 |
| Stored authority, any nonzero valid bump and quoted rent | 2,384 | 1,331 / 164 | 50 / 458,350 |

A rent quote adds eight instruction bytes. The per-account rent figures
come from the verifier with the network rate of 2,575 lamports per byte
and 128 bytes of overhead. Program sizes are serialized ELF lengths.
No cluster transaction was sent.

## Reproduce

Base commit `cac37fd5be4912f64d697c6f44364d57da0ff5e9` plus the
[previous working tree](../member-storage-2026-12-15/README.md)
and [retained changes](retained.patch). [Verification](verification.json)
identifies normalized sources and the VM files used to check instruction
semantics. [Builds](builds.json), [toolchain](results.json),
[peer revisions](../agave-4.5-2026-12-14/refs.json),
[optional images](extensions.json) and [member comparison](pinocchio-permissions.json)
pin the input hashes. The additional images came from the preceding
same-toolchain build. The harness selects inputs by SHA-256.

Host Rust 1.99.1, cargo-build-sbf 4.6.0, platform-tools v1.57, sBPF v3,
optimization level 3, fat LTO, one codegen unit, overflow checks off.
Mollusk 0.18.1 used Agave 4.5.0 with solana-sbpf 0.27.0.

```sh
git clone https://github.com/pina-rs/pina.git target/pina
git -C target/pina checkout --detach 565bfc4e43bc8714601a31ea748a5f4c18e58ca9
python scripts/bench-framework-comparison.py --peer-checkout target/pina --out target/compare
cargo build --locked -p hopper-cli
cargo test --locked -p hopper-cli cmd::pack
export HOPPER_TREASURY_FIXTURE_SBF=target/compare/grid/treasury/hopper/treasury_hopper.so
cargo test --locked -p hopper-framework-verifier --test treasury_fixture_sbf approval_count_and_execution -- --ignored --nocapture
python audit/account-words-2026-12-15/check.py
```

For fresh deployment measurements build the [optional fixtures](../member-storage-2026-12-15/README.md#reproduction)
into separate directories. Supply those directories as the final arguments
to the command below. Use the verifier binaries produced by the comparison
and a new output directory. Change `target/debug` if using a custom Cargo
target directory.

```sh
python audit/account-words-2026-12-15/measure.py target/debug/hopper target/debug/peer-observer target/debug/framework-verifier target/compare target/paired target/optional target/packed-member
```

The [ordinary](replays.json) and [packed](packed-replays.json) comparisons
each include 120 counter inputs, 32 stored-authority calls, 32 vault
initialization cases and 29 exit cases. The independent [gate programs](gates.json)
kept both hashes and all 37 costs. The workspace passed 3,618 tests
including trybuild, with 150 ignored. The compiled suites ran separately.
Seventeen doctests passed with 304 ignored. Clippy passed with warnings
denied. Miri passed 107 tests. Kani verified 16 runtime, 74 SPL, one
permission and 18 selected native harnesses. The full native set was
outside this run. Five fuzz targets completed 55,487,792 executions.
These suites cover framework behavior. The packer has nine host tests
and the paired program runs above.
