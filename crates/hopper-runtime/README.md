# hopper-runtime

`token::require_initialized_mint` and
`token::require_initialized_token_account` validate borrowed account data
under SPL Token or Token-2022. They check the owner, base size, option
tags and initialization, plus padding and account type for extended data.
A frozen account is initialized. Enforce the instruction's authority,
mint and extension rules separately. A live mutable data borrow is an error.

For a System transfer, use a writable signer with no account data. The
host emulator rejects a source carrying data with `InvalidArgument` and
a debit from a different program's account with `IncorrectProgramId`.
These checks run before either balance changes. To fund growth directly
from an account the running program owns, use `grow_paid_by`.

A `tag9` account with `seed_pair` stores a final numeric seed and an
immutable value before the fixed seeds and bump. `layout::SeedPair`
encodes them in six or sixteen bytes. The runtime authenticates the
selected width and all eight fingerprint bytes. `StateMut::seed_pair`
checks the final bump byte before reading the pair. The fixed seed block
moves ten bytes in the wide form. Typed tail writes, resizes and
fixed-block migrations cannot overwrite the pair.

`layout::check_tag9` validates every byte of the layout ID. Stored seeds
require the exact marker `0x5d` at version one and epoch one. Unseeded
layouts use three discriminator bits, three version bits and two epoch bits.
The alias planner keeps the dynamic check across tag formats because
a packed tag can equal a literal discriminator.
[Tag limits and migration](../../docs/WRITING_HOPPER_PROGRAMS.md)

`layout::check_tag0` validates an account with no header: the exact
length, and for a layout that stores its seeds the final tag
`seeded_tag(LAYOUT_ID)`. With `keep_bump` the byte before the tag must
also hold a nonzero bump. A zero bump returns `InvalidSeeds` before CPI.
Bound layouts require the context's PDA check. `layout::assert_told_apart` is the compile-time
comparison `#[program]` runs over the layouts of its contexts. For
equal-length address-bound accounts it refuses first seeds where one
is a prefix of the other. Later seed bytes can make those addresses
coincide. With `layout_lock` the compiler also compares the saved full
IDs and bound first seeds against these same contexts.
[Upgrade checks](../../docs/WRITING_HOPPER_PROGRAMS.md#checking-an-upgrade)
`migrate_layout` and the epoch migrations refuse a layout with no header.
For a fixed seed and one signing address, [`SignerTail`](../../docs/WRITING_HOPPER_PROGRAMS.md#upgrading-a-headerless-account)
can store a full eight-byte ID and revision in the space that held the
address. Adoption requires known provenance. Reads and writes recheck
the signer and PDA. Existing decoders need the new wire contract.
[No header](../../docs/WRITING_HOPPER_PROGRAMS.md#leave-the-header-out)

For [managed PDAs](../../docs/WRITING_HOPPER_PROGRAMS.md#managed-layouts-for-new-pdas),
`verify_origin` checks the owner, headerless layout, original bump and
the PDA derived from the full layout ID and stored seeds. Paired numbers
always sign as eight bytes. `SignerTail::migrate_from_origin` authenticates
a single-key source and stages the updated body before writing revision two.
The transition already verifies the origin. Both entry points check the
entire digest and reject on-curve addresses before applying the declared
bump policy. The program needs the SHA-256 and Edwards point validation
syscalls. [Compiled vault measurements](../../audit/origin-cost-2026-12-16/README.md)

`migration::Revision<Origin, Body>` keeps the stored seeds in place
when the new fixed body frees at least eight bytes. The original PDA
authenticates the source. The final byte identifies the revision and
eight bytes in the original body identify the new layout. Use `read`
and `update` on chain. `decode` checks a snapshot without verifying
ownership or the address. [Grant example](../../audit/managed-revision-2026-12-17/grant.rs)

For a stored revision ID use `Revision::<Origin, Body>::LAYOUT_ID`,
`WIDE_LAYOUT_ID` for wide seed pairs, or `SharedRevision::layout_id`
for a shared record. `Body::LAYOUT_ID` includes its standalone header
format, which the managed import can select independently.

For address-bound accounts that start with a stored bump,
[`SharedRevision`](../../audit/shared-revision-2026-12-17/README.md)
stores one eight-byte ID per origin and version in a canonical PDA.
Register it once and keep it immutable. Opening the record holds its
read borrow. The view checks each instance against the original signer
and address, leaving the entire remaining body available to the program.
The program caches the program ID and PDA marker together for hashing.
Only the eight-byte ID lives in the shared account. Generated instruction
builders can [supply the record](../../docs/WRITING_HOPPER_PROGRAMS.md#when-every-value-bit-is-in-use)
from the manifest. The address check hashes the original seed, a 33-byte
authority and bump pair, and the program and marker. The created address
stays the same. The host exporter gets the bound seed and program ID from
`SharedRevision::origin`. Rust clients can check both snapshots with
`SharedRevision::decode` or a generated reader.

When a tiny instruction checks exactly two accounts and uses the owner
address in a PDA hash, the entrypoint can hold the two views locally.
Both views refer to the original account records. Duplicates still share
borrow state. [Compiled cases](../../audit/counter-layout-2026-12-15/README.md)

For a signed `InitAccount` with a single live rent read, the runtime
handles the threshold in the creation frame. It reads the same sysvar
and saturates on overflow. [The equivalence proof and compiled cases](../../audit/counter-size-2026-12-15/README.md)
cover the fallback arithmetic and prefunded addresses.

The exact entrypoint checks each instruction's original account range.
After a failed check, adjacent limits can use one comparison to distinguish
short and excessive lists. Empty instruction data retains its own error.
On sBPF, a lamport transfer reads the installed policy once and checks
the source before the destination. A denied debit still stops the transfer
before the credit check. [Compiled replays](../../audit/binary-size-2026-12-15/README.md)

For fixed layouts at schema epoch one, `#[account(fixed_header)]` packs
versions 0 through 63 and the epoch into byte 1. The fingerprint spans
bytes 2 through 9. Epoch zero still reads as one. A larger version uses
the 11-byte format. The version is never truncated.

Fixed `#[account(header11)]` layouts store the epoch at byte 2, the full
fingerprint at bytes 3 through 10 and the body from byte 11. The `header12`
format has a two-byte epoch, a fingerprint at byte 4 and a body at byte 12.
Use `LayoutContract::validate_header` before reading the body and
`layout::read_layout_epoch::<T>` for the stored epoch. Untyped header
readers assume the original 16-byte format. Switching formats changes
the layout ID and requires an explicit migration.

Use `transfer_lamports` for an exact amount. The account close helper
uses the entire source balance after acquiring the data borrow. Both
paths check the lamport policy and writability of both accounts before
writing either balance. The caller must authenticate the debit.
[Balance limits and compiled replays](../../audit/vault-dispatch-2026-12-15/README.md)

The shared dispatcher returns nonzero custom error codes unchanged and
maps `Custom(0)` to `1u64 << 32`. It negates each custom code in 32 bits
and subtracts the widened result from `2^32`. Built-in codes use a wrapping
64-bit offset from the same value. The [compiled replays](../../audit/layout-identity-2026-12-15/README.md)
cover error codes, account state, write permissions and compute costs.

[![Crates.io](https://img.shields.io/crates/v/hopper-runtime.svg)](https://crates.io/crates/hopper-runtime)
[![Docs.rs](https://img.shields.io/docsrs/hopper-runtime)](https://docs.rs/hopper-runtime)

Canonical low-level runtime surface for [Hopper](https://hopperzero.dev). This is the runtime boundary for account memory, CPI, syscalls, validation, and zero-copy state access.

In 0.6, `ExternalAccount<SplMint>` and `ExternalAccount<SplTokenAccount>` check the classic Token Program owner, exact packed length, option tags and state flags. A typed view retains the checked data borrow. Callers can require initialization and compare the token authority and mint with the accounts supplied to their instruction. [Live SPL balance example](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-balance-checkpoint/README.md)

These Rust APIs execute inside your Solana program. Checked account borrows
track live references; checked CPI rejects incompatible borrows. Shared reads
can coexist with read-only CPI, while a writable CPI requires exclusive access.
Release a mutable guard before invoking and load the result afterward. Raw and
unsafe paths have separate caller obligations. Validation does not replace
Solana's ownership, signer, writable-account, or PDA rules.

In 0.6, `State<'info, T>` and `StateMut<'info, T>` hold a
validated account's borrow for as long as the value lives and dereference to
`T`. While a `StateMut` is alive every other borrow of the account is refused.
`lend` parks the hold for a CPI that names the account read-only: the borrow
byte reads as a full shared count, so the CPI check passes, no borrow can be
added, and the hold resumes without a second check. `lend_mut` releases the
account for a CPI that names it writable, then takes it back and re-checks the
owner and the layout, aborting the transaction if either changed. In a
`profile = "tiny"` program a hold the entrypoint takes lasts until the
instruction ends: dropping it on chain does not free the account, and
`release()` does.

For sequential access to a fixed-width field, `with_field_bytes` and `with_field_bytes_mut` lend only the requested bytes to a closure. The mutable form takes an exclusive account borrow, checks the write grant for that exact range, and releases the borrow on return. It needs no segment registry. Both forms record the range when `touch-map` is enabled. Validate the account's identity and wire layout first; a byte offset alone establishes neither. Keep using segment guards when a handler needs several live ranges at once. [Measured vault example](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-parity-vault/README.md#four-handlers-versus-two)

In 0.6 the framework facade accepts `&MyArgs` from a `#[hopper::args]`
layout in a normal program handler. Argument representation checks run before
account binding; the runtime's account and CPI checks still apply. This is a
`hopper-lang`/`hopper-derive` authoring feature, and does not change the runtime
account ABI. See [borrowed arguments](https://hopperzero.dev/docs/borrowed-arguments).

The runtime `AccountView` wraps the native backend's view. The framework facade
uses the runtime wrapper; native entrypoints use the backend type. Porting code
requires reviewing its types and validation contract, not just imports. See
[the execution model](https://hopperzero.dev/docs/model).

## Runtime checks (0.6)

The [function lab](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/bench/function-lab)
checks runtime calls inside compiled SBF and on public devnet. Runtime hashes
now share the native 20,000-slice input bound; the prior runtime-only bound was
16. Memory and compute budgets still limit practical input sizes. Host SHA-256
computes a real digest; host Keccak and BLAKE3 stubs are not correctness oracles.
Modular exponentiation uses little-endian integers and requires the SIMD-0529
cluster gate, which was absent on public devnet on October 7, 2026.
Native and runtime BLAKE3 probes failed on that devnet despite an accepted
deployment. EpochSchedule also disagreed with Clock and RPC; its decoded
account bytes were correct. Consult the dated
[network baseline](https://hopperzero.dev/docs/network-baseline) before relying
on a cluster-dependent call. Host stubs and compilation do not prove execution.

## Token account and mint creation (0.6)

`TokenAccountPlan { program, mint, authority, immutable_owner }` describes a
token account to create or to check. `create(payer, account, signers)`
allocates it under SPL Token or Token-2022 and has that program initialize
it. When the mint or the plan calls for extensions, the size comes from the
token program. `check(account)` returns `Ok` when the account is owned by
that program, is initialized, and has that mint and authority.
`check_untouched(account)` also requires no delegate and no close authority,
and under Token-2022 none of the MemoTransfer, CpiGuard or
ConfidentialTransferAccount extensions. Use it for an address whose earlier
holders you do not know. `MintConfig::check(program, mint)`
does the same for a mint's decimals and authorities. `#[derive(Accounts)]`
builds these from `token::`, `mint::` and `associated_token::` constraints.

## Reading a returned value (0.6)

`read_return_exact::<T>(program)` reads a wire type from the return data of
the CPI you just made. It refuses data set by another program and data of
another length. `read_return_le::<u64>(program)` does the same for the native
integers, which a handler publishes little-endian, and
`read_return_bool(program)` for a `bool`. `declare_program!` calls these for
the instructions a manifest says return a value.

## Composable value validation (0.6)

`Pod::validate_value(&value)` checks a value's protocol representation in place.
`OptionByte<T>` validates its tag and each present payload; `EnumByte<E>` checks
the declared variants. Arrays and macro-authored layouts delegate to their
fields, including through aliases. This hook is separate from the unsafe `Pod`
layout contract and from account ownership or application rules. Raw overlays
retain their existing behavior. See
[borrowed arguments](https://hopperzero.dev/docs/borrowed-arguments) for checked
instruction parsing and custom-type behavior.

## Which crate should I start with?

For a new application, use [`hopper-lang`](https://crates.io/crates/hopper-lang)
under the Rust name `hopper`. This runtime crate is for teams that need direct
account, CPI, and validation APIs or are building framework integrations.
See the [vault walkthrough](https://hopperzero.dev/docs/start) for application authoring.

## What's here

`layout::AccountFields` is an open input trait for generated or application-defined
initialization values. It writes through an existing mutable layout and grants
no ownership, signer, or write-policy authority. Propagate failures from a
composed initialization helper to the instruction boundary for transaction
rollback; the input trait does not undo earlier writes locally.

Typed AccountView with checked and unchecked borrow paths.

Safe headered, compact, and compact-dynamic typed loads independently check the
actual Rust type's byte range. Custom validation and reported-size methods cannot
bypass this memory bound. Compact-tail initialization also rejects overlapping
and overflowing tail-prefix offsets before writing.

Context<'a>: the canonical execution object for typed and raw handlers. The
separate LazyContext surface defers loader parsing for lazy programs.

CPI: invoke, invoke_signed, invoke_signed_in_one_pass (the same checks with each record written as its account passes), invoke_checked, invoke_signed_checked, plus the unsafe cpi::invoke_unchecked / cpi::invoke_signed_unchecked variants, whose `# Safety` contract requires the caller to rule out conflicting account-data borrows.

In 0.4.3, host System-transfer emulation resolves deduplicated account infos by
address even when reordered or accompanied by extra infos. Host mutable guards
also retain their native borrow through a movable release lease, fixing pointer
provenance during wrapping and projection. Both regressions pass Miri. Other
host CPIs remain validation-only no-ops; test callee behavior in an SVM or on devnet.

PDA helpers: find_program_address, create_program_address, plus Hopper's verify-only sha256 path that skips curve_validate for stored-bump PDA verification. They run in a plain `cargo test` with the cluster's answers, and `find_program_address_const` derives an address and bump at compile time.

In 0.5, `pda::try_find_program_address` returns
`Result<(Address, u8), ProgramError>` for canonical search without panicking
on malformed seeds. It uses Hopper's native, allocation-free implementation.

All PDA paths reject oversized seed lists instead of truncating them. The
16-seed limit includes the bump, and each seed is limited to 32 bytes.
`const_pda!` evaluates the supplied-bump hash at compile time; it does not
find or prove a canonical bump. SHA-only checks require the documented
program-owned account or signed-creation binding. For unchecked accounts,
use `verify_pda_address_checked` or `find_canonical_bump_checked`.

`find_bump_for_address` finds a matching bump and does not establish
canonicality, even for an owned account. Use `find_canonical_bump_checked`
for uniqueness. The facade's optional `canonical_pda!` proc macro derives
both the canonical address and bump at build time for explicit literal seeds.

Layout contract: LayoutContract trait, header read/write, layout fingerprint comparison.

Ambient write policies: data ranges, lamport authority, and writable CPI
delegation remain enforced while a policy is installed. On SBF, installation
registers the evaluator in reserved VM memory. Programs with no installation
path can omit the evaluator from their binary without disabling guard APIs.

Guard macros: require!, require_eq!, require_neq!, require_keys_eq!, require_keys_neq!, require_gt!, require_gte!, require_lt!, require_lte!, plus err! / error! short-form.

Native boundary: direct routing to hopper-native for loader input, account memory, CPI, PDA helpers, and syscall access.

System Program builders: Transfer, CreateAccount, CreateAccountAllowPrefund (one CPI that creates a possibly pre-funded account; the `init` lifecycle uses it), Allocate, Assign.

Rent-exemption helper: rent::check_rent_exempt(account) backing the #[account(rent_exempt = enforce)] field keyword.

Token / Token-2022 readers: base-layout SplMint and SplTokenAccount external views, plus the token_2022_ext TLV scanner that powers the extensions::* constraints.

New in 0.3.1: `token_mint` provides `InitializeMint2` and a
checked, allocation-free `MintPlan` for legacy and Token-2022 mints. It ties exact
space to explicit extension initialization, reads live rent, and supports PDA
and prefunded creation. It does not initialize unsupported extensions or infer
application authority policy. Propagate CPI errors to preserve rollback.

Token-2022 confidential transfers: a builder for each of the fifteen
instructions in `token_confidential_ix`, run end to end against mainnet's
Token-2022 with real proofs in the repository's confidential lab.

In 0.5, `AccountView::layout_id` returns `Option<[u8; 8]>` by value, and
`token::MintProgram` is an alias of `TokenProgram`. See the
[migration notes](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/docs/MIGRATION_0_5.md).

Most users touch this crate transitively through hopper::prelude::*. Reach for hopper-runtime directly when writing a crate that needs the runtime surface without higher-level framework features.

## License

Apache-2.0. See [LICENSE](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/LICENSE).

## Native execution hardening

The 0.4.1 implementation uses the SVM abort syscall for no-allocation failures
and `no_std` panics. It requires no experimental inline assembly and terminates
without a compute-burning spin loop. Failure rolls back the transaction; it is
not a recoverable `ProgramError` return.

A token builder's `invoke()` rejects a missing authority signature before
the CPI. System and token builders check that no account in the instruction is
borrowed, plus the lamport gate when a write policy is installed; token builders
also refuse one account in two writable roles, since SPL Token accepts a
self-transfer and moves nothing. Signer and writable privileges are left to the
runtime, which refuses an escalation before the callee runs, and a multisig
authority's signers take the fully checked path; `invoke_signed` keeps every
local check. Nonempty seeds do not prove authority: Solana still derives and
verifies the PDA at the CPI boundary.

The native `invoke_and_read<T>` helper also checks the return-data producer and
typed prefix, rejecting a nested program's unforwarded result. Applications
remain responsible for validating the returned value's meaning.

For a CPI that promises an exact fixed-size result, the producer can call
`hopper_runtime::return_data::try_set_return_pod(&quote)`. Immediately after
invoking it, the caller reads `hopper_runtime::return_data::read_return_exact::<Quote>(&oracle_program)?`.
Both sides use the same `Pod` wire type and check its representation. The reader
checks the producer and complete byte length as it reads directly into storage
for one value. A nested producer, a short value and trailing bytes are refused.
The Solana return channel supports typed results from 1 through 1,024 bytes.

## Account lifecycle safety in 0.4.2

Segment guards retain their native account borrow on SBF. Conflicting access,
resizing, closure, and writable checked CPI are refused until the guard drops.
Runtime callers edit multiple fields through the checked `split_segments_mut`
API; its raw constructor is no longer public. Close refusals preserve account
state even when caught. Direct self-transfers are balance-checked net zero.

Native `Ref` / `RefMut` mapping keeps the original lease while selecting a
field. Native `batch::ResizeWithPayer` (feature `cpi`) grows program-owned state
using live rent and a checked System transfer from a wallet or System-owned
PDA. It checks growth before charging, zeroes exposed bytes, and retains excess
rent on shrink. The application must authorize the operation. Runtime write
policies do not govern APIs deliberately called at the native layer.

[Compiled and devnet evidence](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/tree/main/audit/native-lifecycle-2026-09-26).

## Processed sibling instructions

`crypto::get_processed_instruction_into` reads a prior sibling into caller-owned data
and account buffers, without heap allocation. It queries exact sizes before
copying, returns only the initialized prefixes, and distinguishes absence from
insufficient capacity. Account records include the address and signer/writable
flags. The list contains earlier calls at the same depth and caller; the
current instruction's parent and children are excluded.

The 0.4.3 native/0.4.4 runtime release corrected the wrappers' syscall return-code and length
handling. The owned convenience reader retains its 1,232-byte / 64-account limit;
the bounded data reader selects its byte capacity but still uses 64 account
records. The new API lets the program choose both scratch capacities. Host calls return
absence because host stubs have no instruction trace. Program-ID inspection does
not authorize a transfer or validate a signature payload.

[Instruction inspection guide](https://hopperzero.dev/docs/instruction-introspection).

## Visit an ordered account table (0.6)

`RemainingAccounts::visit_rows` admits each distinct account on its first row. An admission callback can retain a checked borrow or produce application state for that account, such as the amount available in an SPL token holding. A second callback processes every row in the signed order, including revisits. The visitor enforces the table capacity, first-use order, distinct identities and use of every supplied account. It allocates bounded stack storage and releases admitted values when the call returns. Propagate a failure to obtain transaction rollback. [Quote and SPL budget examples](https://github.com/BluefootLabs/Hopper-Solana-Zero-copy-State-Framework/blob/main/examples/hopper-record-quote/README.md#visit-accounts-in-first-use-order)

## Token batches (0.5)

`TokenBatch` collects supported token instructions for one CPI. Accounts can
be reused across separate inner instructions; duplicate writable roles
within one are rejected, including token self-transfers. Failed pushes leave
the existing batch unchanged, including when a custom `TokenInstruction`
emits data and then returns an error. Each inner payload is limited to 255
bytes by the token batch wire format, in addition to the chosen buffer size.

## Borrow checked instruction batches (0.6)

`BoundedSlice<'_, T, N>` reads a u16-length-prefixed batch of alignment-1
`Pod` values. It checks capacity, byte length, and every nested representation
before returning a shared view of the original bytes. `parse_prefix` composes
with later arguments; `parse_exact` refuses a suffix. No element array is
allocated or copied. See [borrowed batches](https://hopperzero.dev/docs/borrowed-slices).

Owned instruction-vector metadata requires an exact element width. Custom
`TailCodec` implementations declare `FIXED_ENCODED_LEN = Some(width)` only when
every value has that encoding width; the default is unknown. Variable-length
account-tail codecs keep working. See the [0.6 migration guide](https://hopperzero.dev/docs/migration-0-6).
