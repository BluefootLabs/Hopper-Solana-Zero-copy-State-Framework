# Vault close and lamport transfers · December 15, 2026

[Scorecard for every peer](scorecard.md) · [ELF and lock hashes](builds.json) · [Grid](flows.json) · [Local variants](results.json) · [Optional peers](extensions.json) · [Checks](verification.json)

The vault fell from **6,080 to 5,960 bytes**. Close took **107 CU**
against 118 in the [control](../layout-identity-2026-12-15/README.md).
Pinocchio r2 measured 5,992 bytes. Hopper leads or ties on three of
four program sizes and 16 of 17 instruction costs.

| Program | Control ELF | Retained ELF | Smallest peer ELF | Retained CU in call order |
|---|---:|---:|---:|---|
| Checked hello | 736 | 736 | 592 | 112 |
| Default counter | 3,200 | 3,200 | 3,200 | 1,447 / 325 |
| Vault | 6,080 | 5,960 | 5,992 | 1,355 / 1,233 / 85 / 107 |
| Treasury | 17,840 | 17,720 | 20,008 | 1,389 / 73 / 62 / 1,215 / 1,453 / 122 / 1,531 / 167 / 213 / 175 |

## What a close can reuse

The old close read the source balance to request an exact transfer.
The transfer then loaded the balance again after checking permissions.
The [runtime](../../crates/hopper-runtime/src/lamports.rs) can express
a drain directly. It rejects aliases, takes an exclusive data borrow
and checks both sides of the lamport policy. It reads the fixed writable
flags early and reports a failure only after the borrow and policy checks.
This preserves which error wins when multiple checks would fail.

The debit and credit use the same checked arithmetic as a transfer.
Neither is written until both succeed. The source borrow stays live
while [close](../../crates/hopper-core/src/account/lifecycle.rs) clears
the entire record through `memory::zero_bytes` and writes the optional
sentinel. Empty records and zero-lamport sources remain valid.
The program still checks owner, signer, header, stored authority and bump.
The benchmark programs and wire formats did not change.

| Trial · patch | Vault bytes | Withdraw / close CU | Treasury bytes | Execute / remove CU |
|---|---:|---:|---:|---:|
| [Control](../layout-identity-2026-12-15/flows.json) | 6,080 | 85 / 118 | 17,840 | 213 / 185 |
| [Full balance](balance/variant.patch) · [grid](balance/flows.json) | 6,040 | 85 / 115 | 17,656 | 201 / 183 |
| [Inline both transfers](inline-pair/variant.patch) · [grid](inline-pair/flows.json) | 6,104 | 83 / 131 | 17,656 | 201 / 183 |
| [Drain with exclusive borrow](bound-drain/variant.patch) · [grid](bound-drain/flows.json) | 6,000 | 85 / 112 | 17,760 | 213 / 180 |
| [Clear only the tail](one-pass/variant.patch) · [grid](one-pass/flows.json) | 6,008 | 85 / 113 | 17,760 | 213 / 182 |
| [Runtime zeroing](zero-bytes/variant.patch) · [grid](zero-bytes/flows.json) | 5,960 | 85 / 107 | 17,720 | 213 / 175 |
| [Inline exact transfer](inline-transfer/variant.patch) · [grid](inline-transfer/flows.json) | 5,960 | 85 / 107 | 17,584 | 201 / 175 |

Inlining both transfers hurt close. Its [exit comparison](inline-pair/exits.json)
stopped at the first increase, case 15. Splitting off the first byte
added a branch for the one-byte record. Clearing in one call to the
runtime saved another 40 bytes and five CU over the borrowed drain.

Forcing the exact transfer inline brought treasury execution down to
201 CU, but the bounded multisig grew from 51,616 to 51,840 bytes.
We reverted the forced inline. The retained branch uses runtime zeroing,
keeps execution at 213 CU and cuts member removal from 185 to 175 CU.

## What protects the layout

| Account | Data bytes / lamports | Smallest peer bytes / lamports |
|---|---:|---:|
| Counter | 18 / 375,950 | 10 / 355,350 |
| Vault | 58 / 478,950 | 50 / 458,350 |
| Treasury | 93 / 569,075 | 85 / 548,475 |
| Member | 92 / 566,500 | 84 / 545,900 |
| Proposal | 156 / 731,300 | 148 / 710,700 |

All five differences remain **eight bytes and 20,600 lamports**.
The [two counter layouts](../layout-identity-2026-12-15/same-pda.json)
can have identical address, owner, tag, bump, length and count. Their
fingerprints differ. A ten-byte record has 80 bits. A full-range counter
uses 64, leaving at most 16 for every other distinction even if both tag
and bump were available. Keeping those two bytes fixed leaves no bits
for an independent fingerprint. This bound assumes the same external
inputs, full value range and a self-contained account.

Balances cannot supply a fixed layout word either. In [three surplus cases](exits.json)
the vault held 1, 500,000 or 4,294,967,296 additional lamports. All three
closed successfully and returned the full balance. Using those lamports
to encode identity would change accepted deposits or refunds. No PDA
recipe, account allocation, control byte or layout ID changed.

## Checked hello

On the forced-inline build, the [first-byte trial](first-byte/variant.patch) compiled a direct check
of `instruction_data.first()`. It passed the selector suite but cost
[114 CU at 736 bytes](first-byte/flows.json). The retained 112-CU path
loads the length and an overlapping word, then compares them once.
Loading and checking the account count and signer takes four further
instructions. Those seven executed instructions account for the gap to
the 105-CU log-only programs. With matching validation Pinocchio r2
used 120 CU and 1,008 bytes. The 592-byte log-only entrypoints skip
these checks.

## Verification

The [29 vault comparisons](exits.json) check raw errors and resulting
accounts against the control. They cover the eight privilege combinations
for both exits, malformed inputs, a nonempty vault, surplus funds, owner,
header, authority and reserved byte. Five successful closes fell by 11 CU
each. The other 24 costs stayed fixed. Host tests cover overflow, aliasing,
the order of simultaneous failures and the exact contents of cleared data.

[Two loader paths](replays.json) covered 60 counter calls each.
[Vault initialization and stored authorities](other-calls.json) added
32 calls each. [All 37 write-gate cases](gates.json) and both gate ELFs
matched the control. The [canonical-bump vault](side.json) fell from
6,496 to 6,376 bytes and closed in 107 CU. The scoped-hold example fell
from 11,312 to 11,216 bytes and its close went from 175 to 163 CU.
For fixtures that also emit a Rust library the isolated sBPF build
selected only the cdylib target on both sides so fat LTO could run.

The [additional program builds](programs.json) caught the multisig
regression. Seven tests ran on each account-groups build. All 17 CU
observations for its five payout methods matched. The remaining four
examples in this table were checked for ELF size only.

| Program | Control bytes | Forced inline | Retained bytes |
|---|---:|---:|---:|
| Account groups | 18,112 | 18,112 | 18,112 |
| Bounded multisig | 51,616 | 51,840 | 51,616 |
| Example vault | 10,160 | 10,024 | 10,024 |
| Cicada | 131,384 | 131,304 | 131,304 |
| Smoke | 33,472 | 33,392 | 33,392 |

The [verification record](verification.json) includes 3,612 workspace
tests including trybuild (148 ignored), 16 doctests (304 ignored), Clippy
with warnings denied and 106 Miri tests. Kani verified 16 runtime, 74 SPL
and 18 selected native harnesses. The full native suite was outside this
run. Five fuzz targets completed 47,236,554 executions. The unsafe
contract check covered 402 Rust files across 29 public crates. The map
still has 1,095 sites. No unsafe code changed.

## Reproduce

The [retained patch](retained.patch) applies to the previous measured
working tree at base `cac37fd5be4912f64d697c6f44364d57da0ff5e9`.
Each trial patch starts at that same control. The verification record
identifies the tested source files by SHA-256 with LF line endings.
Use Rust 1.99.1, cargo-build-sbf 4.6.0 and platform-tools v1.57. The
driver builds sBPF v3 with fat LTO, one codegen unit, optimization level
3 and overflow checks disabled. Mollusk 0.18.1 runs Agave 4.5.0 with
2,575 lamports per data byte and 128 bytes of overhead.

Every trial ran 28 grid builds and ten local variants. The strict run
reproduced every grid ELF hash and all ten local measurements. The 19
[optional programs](extensions.json) were rebuilt separately in fresh
target directories, including [Pinocchio r2](../framework-baseline-2026-12-12/pinocchio-r2.py).
Their source, lock and ELF hashes, CU and layouts match the
[earlier capture](../binary-size-2026-12-15/extensions.json).
[Upstream revisions](../agave-4.5-2026-12-14/refs.json) are pinned.

```sh
git clone https://github.com/pina-rs/pina.git target/pina
git -C target/pina checkout --detach 565bfc4e43bc8714601a31ea748a5f4c18e58ca9
python scripts/bench-framework-comparison.py --peer-checkout target/pina --out target/comparison
python audit/vault-dispatch-2026-12-15/check.py
python scripts/test-framework-comparison.py
python scripts/bench-framework-comparison.py --check-docs
```

To build the control in a separate copy, reverse `retained.patch` there
and run the driver with `--allow-regression` and a separate output
directory. That flag records slower diagnostics. The retained comparison
runs without it. In the retained tree, set `HOPPER_VAULT_CONTROL_SBF` and
`HOPPER_VAULT_FIXTURE_SBF` to the respective
`grid/vault/hopper/vault_hopper.so` files. Run
`cargo test --locked -p hopper-framework-verifier --test vault_fixture_sbf vault_exit_permissions -- --ignored --nocapture`.
