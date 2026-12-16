# Indexed pages and full-width proposal numbers · December 15, 2026

[Compiler scorecard](scorecard.md) · [Deployment scorecard](packed.md) · [VM records](pages.json) · [Verification](verification.json) · [Retained changes](retained.patch)

**The record ledger now fits 16 balances in 138 bytes at the same page PDAs.**
The default still uses 144 bytes. Each packed page saves 15,450 lamports at
the measured rate. Both compiled programs shrink by 48 bytes.

This result is for indexed accounts. The [main comparison](flows.json)
still leads or ties on 16 of 17 instructions, three of four ELF sizes
and **zero of five** account sizes. It has no equivalent indexed ledger
fixture. No main fixture changed.

## Where the eight bytes go

| Account | Hopper bytes / lamports | Smallest matched bytes / lamports |
|---|---:|---:|
| Counter | 18 / 375,950 | 10 / 355,350 |
| Vault | 58 / 478,950 | 50 / 458,350 |
| Treasury | 93 / 569,075 | 85 / 548,475 |
| Member | 91 / 563,925 | 83 / 543,325 |
| Proposal | 156 / 731,300 | 148 / 710,700 |

The 83-byte member is a [local Pinocchio variant](../member-storage-2026-12-15/pinocchio-permissions.patch)
with the same permission encoding. Upstream uses 84 bytes and 545,900 lamports.
[Optional peer receipts](extensions.json) · [Matched member](pinocchio-permissions.json)

The [Pinocchio documentation](https://github.com/anza-xyz/pinocchio/blob/d14e7f6c4983550c00c8e89845a79de63b585cc4/README.md)
describes low-level account access. The comparison's
[counter](https://github.com/pina-rs/pina/blob/565bfc4e43bc8714601a31ea748a5f4c18e58ca9/benchmarks/framework-comparison/programs/counter/pinocchio/src/lib.rs)
uses a tag, bump and one eight-byte number. The
[vault](https://github.com/pina-rs/pina/blob/565bfc4e43bc8714601a31ea748a5f4c18e58ca9/benchmarks/framework-comparison/programs/vault/pinocchio/src/lib.rs)
adds an authority and a second number. The
[treasury](https://github.com/pina-rs/pina/blob/565bfc4e43bc8714601a31ea748a5f4c18e58ca9/benchmarks/framework-comparison/programs/treasury/pinocchio/src/lib.rs)
stores four keys and two u64 values alongside the proposal's tag,
bump, execution flag and approval count. These layouts have no alignment
gap to reclaim. The r2 entrypoint uses the same account sizes.

[Pina's discriminator convention](https://github.com/pina-rs/pina/blob/565bfc4e43bc8714601a31ea748a5f4c18e58ca9/docs/src/adrs/0001-discriminator-first-layout.md),
[typed account model](https://github.com/pina-rs/pina/blob/565bfc4e43bc8714601a31ea748a5f4c18e58ca9/docs/src/adrs/0002-zero-copy-account-model.md)
and [compact account tutorial](https://github.com/pina-rs/pina/blob/565bfc4e43bc8714601a31ea748a5f4c18e58ca9/docs/src/tutorials/compact-accounts.md)
separate account kind from bounded variable payloads.
[Quasar's account checks](https://quasar-lang.com/docs/core-concepts/accounts-and-validation)
and [fixed layout derivation](https://github.com/blueshift-gg/quasar/blob/b0de7db4cd271654a2dcf78807dd865e98e0b339/derive/src/account/fixed.rs)
also support tightly laid out fields. The three sets of
[comparison programs](https://github.com/pina-rs/pina/tree/565bfc4e43bc8714601a31ea748a5f4c18e58ca9/benchmarks/framework-comparison/programs)
do not store an independent 64-bit writer fingerprint. Source hashes are
in [verification.json](verification.json).

A tag and the current program's schema cannot distinguish two writers
that used the same owner, address, tag and state bytes. The
[same-address replay](../layout-identity-2026-12-15/README.md)
constructs such a pair. Substituting a PDA key for the fingerprint
would accept those records interchangeably. That result rules out this
shortcut. It does not establish a lower bound for every possible encoding.

## Proposal trials

[SQLite record types 8 and 9](https://sqlite.org/fileformat2.html#record_format)
represent zero and one without value bytes.
[PostgreSQL short values](https://www.postgresql.org/docs/current/storage-toast.html)
use a different length representation for small payloads.
[Avro single-object encoding](https://avro.apache.org/docs/1.12.0/specification/#single-object-encoding)
retains an eight-byte schema fingerprint alongside encoded data.

For a proposal, the immutable final seed is an unsigned 64-bit ID. A
variable-length integer would require a decoder and destroy direct access
to its full-width representation. Using the account's exact length for
one common value leaves every other ID at full width and makes account
creation the only point where the size must be chosen. The experiments
kept the PDA inputs unchanged, placed the bump before the optional word
and checked the layout and length before borrowing the body.

| Form for ID zero | Bytes / lamports | Create CU | Approve CU | Execute CU | Treasury ELF |
|---|---:|---:|---:|---:|---:|
| [Control](control/flows.json) | 156 / 731,300 | 1,531 | 166 | 212 | 17,688 |
| [Complement the long ID](zero/variant.patch) | 148 / 710,700 | 1,547 | 174 | 220 | 18,128 |
| [Mix the exact size into the ID](width/variant.patch) | 148 / 710,700 | 1,548 | 171 | 216 | 18,024 |

The second trial combined length and fingerprint work to reduce code
size. Both versions increased cost on all three calls. All tested nonzero
IDs still used 156 bytes. Neither prototype ships. Both used a zero-size
marker during lowering and still needed complete typed seed access and
client support. A pre-existing member comparison assumed the old proposal
offsets and was excluded from the two diagnostic nonce runs. It passed on
the retained build. The control and both experiments ran the full grid.
The experimental patches apply separately to the working tree before
[the retained changes](retained.patch).

The [retained VM test](../../bench/framework-comparison/verifier/tests/treasury_fixture_sbf.rs)
checks eleven successful creations through `u64::MAX - 1`, the stored
seed and bump, rent debits, voting, payment and rollback on nonce overflow.
[Control](control/nonces.json) · [First trial](zero/nonces.json) · [Second trial](width/nonces.json) · [Retained](nonces.json)

## Indexed pages

The original page PDA uses the layout fingerprint as its second seed.
Hashing the shorter format directly into that seed would move the page.
Reusing the same wire identity after moving the body would risk reading a
balance at the wrong offset. Instead, the macro derives two values from
the existing geometry and field contract at compile time.

| Encoding | Header | Fingerprint bytes | First balance | Second PDA seed |
|---|---:|---|---:|---|
| Standard | 16 | `4..12` | 16 | `[a,b,c,d,e,f,g,h]` |
| Packed | 10 | `2..10` | 10 | `[a,b,c,d,e,f,g,h]` |

For seed `[a,b,c,d,e,f,g,h]`, the new wire fingerprint is
`[g,h,!a,!b,!c,!d,!e,!f]`. Each byte at offsets 4 through 9 disagrees
with the standard fingerprint for that very same page. Padding a short
record and presenting epoch zero cannot make the two readers agree.
The [mapping and Kani proof](../../crates/hopper-core/src/placement.rs)
show that all 64 bits survive and no seed maps to itself. This is a
reversible representation of the existing fingerprint, with the same
collision budget. It provides no extra cryptographic protection.

Use `fixed_header` with `indexed` for fixed fields at schema epoch one,
versions through 63, without independent flags or additional stored seeds.
The [ledger feature](../../examples/hopper-record-ledger/README.md#smaller-pages)
is opt-in. Existing accounts require an explicit migration and clients
must be regenerated. The default builds retained identical ELF and manifest
bytes for both placements. An intermediate version changed the displayed
seed expression in legacy manifests, changing their embedded metadata hash.
The retained macro preserves the old expression when the two IDs coincide.

On packed pages the manifest's index carries `addressId` for routing.
`layoutId` remains the wire check. The CLI and topology router reject
inconsistent address metadata. The [client check](clients.cjs) compiled
against four generated SDKs and verified 22 routes including the largest
ID, full-cell decoding, every fingerprint bit, truncation and the other
format. The other three placement features passed host compilation.

| Layout | Page bytes / rent | Wide ELF | Packed ELF | Open CU for ID 0 | Issue CU for ID 8 | Settle CU for IDs 8, 1, 3 |
|---|---:|---:|---:|---:|---:|---:|
| One lane | 144 / 700,400 → 138 / 684,950 | 10,952 | 10,904 | 1,829 → 1,828 | 539 → 537 | 929 → 928 |
| Four lanes | 144 / 700,400 → 138 / 684,950 | 11,064 | 11,016 | 2,166 → 2,165 | 873 → 871 | 2,942 → 2,939 |

[All 176 paired calls](pages.json) used the same program ID, issuer,
addresses, inputs and placements. The 18 accepted calls each saved 1–3 CU.
The [VM test](../../bench/framework-comparison/verifier/tests/record_ledger_sbf.rs)
checks each balance after settlement and exact rollback on every failure.
Of 158 refusals, 14 cost less and 144 tied. They include the wrong owner,
missing signatures, short accounts, wrong epochs, tag and version changes,
each of the 64 fingerprint bits, padded cross-format data, page ordering,
readonly access, duplicate locations and overflow.

## Reproduce

The source is a working tree based on `cac37fd5be4912f64d697c6f44364d57da0ff5e9`.
[Build hashes](builds.json) · [Toolchain and local variants](results.json) · [Peer refs](../agave-4.5-2026-12-14/refs.json).
The grid uses Pina commit `565bfc4e43bc8714601a31ea748a5f4c18e58ca9`,
Agave 4.5.0, Mollusk 0.18.1, solana-sbpf 0.27.0, Rust 1.99.1,
cargo-build-sbf 4.6.0, platform-tools v1.57, sBPF v3, fat LTO,
one codegen unit, opt-level 3 and release overflow checks off. Rent uses
2,575 lamports per byte with 128 bytes of overhead. The 28 grid builds
and ten local variants ran again. The 20 extra deployment inputs came
from the [previous pinned builds](../gate-calls-2026-12-15/README.md).
The paired packer replay reproduced all 58 [deployment rows](deployments.json).

```sh
python scripts/bench-framework-comparison.py --peer-checkout "$PINA" --out target/account-grid
python audit/account-domain-2026-12-15/check.py

export CARGO_PROFILE_RELEASE_OPT_LEVEL=3 CARGO_PROFILE_RELEASE_LTO=fat
export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS=false
for form in wide packed; do
  for mode in one four; do
    dir="target/account-pages/$form/$mode"
    mkdir -p "$dir"
    features=""
    if [ "$mode" = one ]; then features=linear; fi
    if [ "$form" = packed ]; then features="${features:+$features,}packed-pages"; fi
    set --
    if [ -n "$features" ]; then set -- --features "$features"; fi
    cargo build-sbf --tools-version v1.57 --arch v3 --lto --manifest-path examples/hopper-record-ledger/Cargo.toml --sbf-out-dir "$dir" -- --locked "$@"
    hopper compile --emit manifest --package hopper-record-ledger "$@" --out "$dir/manifest.json"
  done
  HOPPER_RECORD_BUILDS="$PWD/target/account-pages/$form" cargo test --locked -p hopper-framework-verifier --test record_ledger_sbf -- --ignored --nocapture
done
cargo kani -p hopper-systems --harness packed_page_identity_is_reversible_and_disjoint
```

Use the workspace CLI. Generate TypeScript for each manifest with
`hopper compile --emit ts "$dir/manifest.json" --out-dir "$dir/sdk"`.
With TypeScript 5.9.3 and web3.js 1.98.0 installed in a parent directory,
compile each `index.ts` using `tsc --strict --skipLibCheck --target ES2020 --module Node16 --outDir js index.ts`
from the SDK directory. Run `node audit/account-domain-2026-12-15/clients.cjs`
with the four SDK directories in this order, one lane wide, one lane packed,
four lanes wide, four lanes packed.

The [verification record](verification.json) separates ignored tests,
selected proofs and bounded fuzz runs. The independent developer trial
remains open. No release or network deployment was made.
