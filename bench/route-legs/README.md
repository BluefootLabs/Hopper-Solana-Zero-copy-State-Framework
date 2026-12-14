# Route legs

What a router pays to relay one leg of a route to another program.

A route is one instruction. Its accounts are the called program, then every
leg's accounts in order. Its data is the leg count, then for each leg an
account count, a byte count and the bytes for the called program. The router
hands each leg's accounts and bytes to the called program with the
privileges the accounts hold in the transaction.

Four routers run the same routes against the same called program:

- `router`: Hopper, relaying with `cpi::forward`.
- `router` with `--features builder-relay`: Hopper, relaying with `DynCpi`,
  the builder for an instruction a program assembles itself.
- `reference`: Pinocchio 0.11.2, the tightest relay its safe call allows.
  One meta per account in an uninitialized array, the accounts passed as
  the slice they arrived in, the bytes borrowed.
- `reference` with `--features fixed-arrays`: Pinocchio, with 48-entry meta
  and account arrays filled to the end and the bytes copied into a zeroed
  512-byte buffer. Many hand-written routers build a leg this way.

The called program is `venue`: it adds an amount to a tally and ignores every
other account. Run alone with a leg's eight accounts it costs 130 CU.

Each leg lists its tally, the route authority as a signer, then accounts that
alternate writable and read-only. The authority is the same account in every
leg, so legs after the first carry one repeated account.

## Results

sBPF v3, cargo-build-sbf 4.4.0 with platform-tools v1.57, Mollusk 0.15, measured 2026-12-14.

| Router | Bytes | 1 leg of 8 | 6 legs of 8 | 3 legs of 16 | One more leg | Eight more accounts |
|---|---:|---:|---:|---:|---:|---:|
| Hopper, `cpi::forward` | 3,104 | 1,567 | 9,327 | 6,195 | 1,552 | 508 |
| Pinocchio | 4,608 | 1,715 | 10,099 | 6,979 | 1,676 | 637 |
| Hopper, `DynCpi` | 4,752 | 2,522 | 15,057 | 14,100 | 2,507 | 2,188 |
| Pinocchio, fixed arrays | 5,224 | 2,774 | 16,458 | 10,026 | 2,736 | 593 |

Compute units for the whole instruction. "One more leg" is the difference
between six legs and one, divided by five. "Eight more accounts" is the
difference between one leg of sixteen and one leg of eight.

Every row pays the same for the called program and for the runtime's side of
the call, which is most of a leg. What differs is the router's own work:

- `cpi::forward` writes a meta and an account record per account in one
  pass. It compares no addresses, because each meta is built from the
  account beside it.
- Pinocchio's call compares each meta's address with its account before it
  builds the record. The two are 124 CU a leg apart here. They were 100
  apart before Hopper's records dropped the four fields the loader does
  not read.
- The fixed-array router writes 48 metas and 48 references for an
  eight-account leg and clears 512 bytes for eight bytes of data. That is
  1,184 CU a leg more than `cpi::forward`.
- `DynCpi` keeps one account record per address and refuses two writable
  metas for one account. To do that it compares every account it is
  given with the ones before it, so its cost grows faster than the leg:
  one leg of sixteen costs 4,710 CU where `cpi::forward` costs 2,075.
  The next section is what it cost before it kept what it found.

A relay is a small part of a real route. A swap inside a concentrated
liquidity pool costs tens of thousands of compute units, and how many hops
fit in a transaction is decided by its bytes and its 64 account locks. These
numbers are what the router itself adds per leg, nothing more.

## The flagged relay

`router` with `--features flagged-relay` relays with
`cpi::forward_with_flags`. The route carries one flag byte per account and a
bump, and the router signs every leg as the address derived from `"route"`.
The verifier checks that the called program sees that signature, that an
account can be passed with less than it holds, and that a writable flag on a
read-only account, a signer flag the seeds do not cover, a wrong bump and an
unknown flag bit are all refused. One signed leg of four accounts costs
1,387 CU.

## Reproduce

```powershell
$out = 'target/hopper/route-legs'
cargo build-sbf --manifest-path bench/route-legs/venue/Cargo.toml --arch v3 --sbf-out-dir $out/venue -- --locked
cargo build-sbf --manifest-path bench/route-legs/router/Cargo.toml --arch v3 --sbf-out-dir $out/forward -- --locked
cargo build-sbf --manifest-path bench/route-legs/router/Cargo.toml --arch v3 --sbf-out-dir $out/builder --features builder-relay -- --locked
cargo build-sbf --manifest-path bench/route-legs/router/Cargo.toml --arch v3 --sbf-out-dir $out/flagged --features flagged-relay -- --locked
cargo build-sbf --manifest-path bench/route-legs/reference/Cargo.toml --arch v3 --sbf-out-dir $out/pinocchio -- --locked
cargo build-sbf --manifest-path bench/route-legs/reference/Cargo.toml --arch v3 --sbf-out-dir $out/pinocchio-fixed --features fixed-arrays -- --locked
$env:HOPPER_ROUTE_CALLED_SBF = "$out/venue/hopper_route_legs_venue.so"
$env:HOPPER_ROUTE_FORWARD_SBF = "$out/forward/hopper_route_legs_router.so"
$env:HOPPER_ROUTE_BUILDER_SBF = "$out/builder/hopper_route_legs_router.so"
$env:HOPPER_ROUTE_FLAGGED_SBF = "$out/flagged/hopper_route_legs_router.so"
$env:HOPPER_ROUTE_PINOCCHIO_SBF = "$out/pinocchio/route_legs_pinocchio.so"
$env:HOPPER_ROUTE_PINOCCHIO_FIXED_SBF = "$out/pinocchio-fixed/route_legs_pinocchio.so"
cargo test -p hopper-framework-verifier --test route_legs_sbf --locked -- --ignored --nocapture
```

The Pinocchio router is a standalone crate with its own lockfile, outside
the Hopper workspace. It was written for this measurement and uses the same
release profile as the workspace.

## The builder, before and after

`DynCpi` used to search addresses three times for every call: as each
account was pushed, again to refuse two writable metas for one account,
and again to match every meta to its account record. It now answers all
three when the account is pushed and keeps the answers in one 16-bit word
per account. A call checks privileges, borrows and the write policy, and
searches nothing. On chain it tells two accounts apart by their loader
record, which one pointer comparison settles.

| `builder-relay` router | Bytes | 1 leg of 8 | 6 legs of 8 | 1 leg of 16 | 3 legs of 16 | 1 leg of 32 |
|---|---:|---:|---:|---:|---:|---:|
| `ec9d5210ee65`: three searches a call | 5,672 | 3,494 | 20,884 | 7,592 | 22,744 | 21,112 |
| `5c617851620d`: answers kept at insertion | 5,008 | 2,884 | 17,224 | 5,624 | 16,840 | 14,172 |
| `74b77ec7def0`: one packed word per account | 4,680 | 2,732 | 16,312 | 5,264 | 15,760 | 13,204 |
| `92fb64814e4f`: the caller's own list when nothing repeats | 4,936 | 2,609 | 15,574 | 5,013 | 15,007 | 12,697 |
| The two loops read without a bounds check, December 10 | 4,752 | 2,554 | 15,244 | 4,774 | 14,290 | 11,706 |
| The tree of December 14 | 4,752 | 2,522 | 15,057 | 4,710 | 14,100 | 11,578 |

Each row is the same router source built at the commit or on the day named. The fourth
step cost bytes: the router was 256 bytes larger than at `74b77ec7def0`,
because the path that builds a deduplicated list stays for the routes
that need it. It bought 123 compute units on an eight-account leg. The
last step takes 184 of those bytes back. The builder's two loops read
their own tables without a bounds check, under the invariant every push
keeps. An eight-account leg is 55 units cheaper for it and a
thirty-two-account leg 991. The last row is 32 and 128 units under that.

```powershell
git worktree add --detach ../hopper-cpi-baseline ec9d5210ee659a8bed57de2c8a8acfd6627ed79d
cargo build-sbf --manifest-path ../hopper-cpi-baseline/bench/route-legs/router/Cargo.toml --arch v3 --sbf-out-dir "$PWD/target/hopper/route-legs/baseline" --features builder-relay -- --locked
$env:HOPPER_DYN_CPI_BASELINE_SBF = 'target/hopper/route-legs/baseline/hopper_route_legs_router.so'
cargo test -p hopper-framework-verifier --test indexed_dyn_cpi_sbf --locked indexed_builder -- --ignored --nocapture
```

`HOPPER_ROUTE_BUILDER_SBF` and `HOPPER_ROUTE_CALLED_SBF` are the builds
from the block above. The next two rows have a test each, with the
baseline built the same way at its commit and named by
`HOPPER_CPI_PACKED_BASELINE_SBF` or `HOPPER_CPI_INFO_REUSE_BASELINE_SBF`.
The `92fb64814e4f` row has no test of its own: it is the builder router
built there and run through `route_legs_sbf` and `indexed_dyn_cpi_sbf`.
Every test compares whole account snapshots for accepted and refused
routes, a read-only account listed twice among them, and two writable
metas for one account, which both builds must refuse.

## One account list, several calls

The repeat and prepared variants resolve the same accounts once and call
one program several times with a different eight-byte payload each time.
`repeat-relay` calls `DynCpi::invoke_with_data`, which builds the metas on
every call. `prepared-relay` calls `with_prepared`, which builds them once.
Both check privileges, borrows and the write policy on every call, and
both build fresh account records, so a length the called program changed
is the length the next call passes.

| Calls x accounts | `invoke_with_data` | `with_prepared` |
|---|---:|---:|
| 1 x 8 | 2,456 | 2,633 |
| 6 x 8 | 10,141 | 9,958 |
| 12 x 8 | 19,363 | 18,748 |
| 1 x 16 | 4,560 | 4,865 |
| 6 x 16 | 14,745 | 14,370 |
| 12 x 16 | 26,967 | 25,776 |
| 1 x 32 | 11,068 | 11,629 |
| 6 x 32 | 26,233 | 25,474 |
| 12 x 32 | 44,431 | 42,088 |

Preparing costs 177 compute units up front at eight accounts and saves
about 72 on every call after the first, so it pays from the fourth call.
At thirty-two accounts it costs 561 and saves about 264 a call, and pays
from the fourth as well. One call is cheaper without it. The prepared
router is 5,880 bytes against 4,776: 1,104 bytes for the second pass and
the closure. Measured 2026-12-14.

```powershell
$out = 'target/hopper/route-legs'
cargo build-sbf --manifest-path bench/route-legs/router/Cargo.toml --arch v3 --sbf-out-dir $out/repeat -- --locked --features repeat-relay
cargo build-sbf --manifest-path bench/route-legs/router/Cargo.toml --arch v3 --sbf-out-dir $out/prepared -- --locked --features prepared-relay
cargo build-sbf --manifest-path bench/route-legs/venue/Cargo.toml --arch v3 --sbf-out-dir $out/growing -- --locked --features grow-on-call
$env:HOPPER_REPEAT_CPI_SBF = "$out/repeat/hopper_route_legs_router.so"
$env:HOPPER_PREPARED_CPI_SBF = "$out/prepared/hopper_route_legs_router.so"
$env:HOPPER_GROWING_CALLED_SBF = "$out/growing/hopper_route_legs_venue.so"
$env:HOPPER_ROUTE_CALLED_SBF = "$out/venue/hopper_route_legs_venue.so"
cargo test -p hopper-framework-verifier --test prepared_cpi_sbf --locked prepared_ -- --ignored --nocapture
```

The suite compares whole account snapshots between the two routers,
including a read-only account listed twice, two writable metas for one
account, and a second call that fails after the first succeeded. It
requires the prepared router to cost less at six and at twelve calls and
to be at most 1,200 bytes larger. The `grow-on-call` venue
appends eight bytes to its tally on every call. Six calls through either
router must leave all six appended, which they only do if each call
passes the length the one before it left.

## Named selectors

The two context-plan variants bind the same composite context and prepare
the same eight roles. `context-plan` names them through
`Route::CPI_SLOTS`. `context-plan-indices` writes the same slots as
numbers. Both routers are 7,528 bytes and cost the same: 2,565 compute
units for one call, 9,890 for six and 18,680 for twelve. The names
compile away.

```powershell
$out = 'target/hopper/route-legs'
cargo build-sbf --manifest-path bench/route-legs/router/Cargo.toml --arch v3 --sbf-out-dir $out/named -- --locked --features context-plan
cargo build-sbf --manifest-path bench/route-legs/router/Cargo.toml --arch v3 --sbf-out-dir $out/indices -- --locked --features context-plan-indices
$env:HOPPER_CONTEXT_NAMED_SBF = "$out/named/hopper_route_legs_router.so"
$env:HOPPER_CONTEXT_INDEXED_SBF = "$out/indices/hopper_route_legs_router.so"
$env:HOPPER_ROUTE_CALLED_SBF = "$out/venue/hopper_route_legs_venue.so"
cargo test -p hopper-framework-verifier --test prepared_cpi_sbf --locked named_context_plans_match_explicit_indices -- --ignored --nocapture
```

The test requires equal compute, equal size and the same resulting
accounts, and the same refusal from both for a missing optional account,
one account in two writable roles and a missing signature.

## A repeated writable account, on purpose

`alias-relay` prepares with `with_prepared_allow_aliases`, for a called
program whose contract takes one writable account in two positions. The
`check-alias` venue requires exactly that: its third account must be the
tally again, writable. The strict router refuses that route before the
first call. The alias router makes six calls for 10,155 compute units.
Given a route without the repeat, the venue refuses it.

```powershell
$out = 'target/hopper/route-legs'
cargo build-sbf --manifest-path bench/route-legs/router/Cargo.toml --arch v3 --sbf-out-dir $out/alias -- --locked --features alias-relay
cargo build-sbf --manifest-path bench/route-legs/venue/Cargo.toml --arch v3 --sbf-out-dir $out/alias-venue -- --locked --features check-alias
$env:HOPPER_ALIAS_CPI_SBF = "$out/alias/hopper_route_legs_router.so"
$env:HOPPER_ALIAS_CALLED_SBF = "$out/alias-venue/hopper_route_legs_venue.so"
cargo test -p hopper-framework-verifier --test prepared_cpi_sbf --locked intentional_writable_aliases -- --ignored --nocapture
```

### Caller-owned direct forwarding

The `wide-scratch` router uses the checked deduplicated CPI API with
caller-owned ABI records. The `wide-forward` router instead allocates its
meta and record buffers once per instruction, then forwards each leg
directly into their active prefixes. Both use the same route payload and
called program. The direct path preserves intentional repeated roles;
use deduplicated plans when collapsing repeated infos is more important.

Build the router with `--features wide-scratch` and
`--features wide-forward`, saving each ELF separately, and the venue with
`--features wide-scratch`. Run the ignored
`direct_wide_forwarding_matches_checked_routes` verifier test with
`HOPPER_WIDE_SCRATCH_ROUTER_SBF`, `HOPPER_WIDE_FORWARD_ROUTER_SBF` and
`HOPPER_WIDE_SCRATCH_CALLED_SBF` pointing to those files. It compares the
entire resulting account set for seven route shapes and a later-leg
refusal, and checks the wide-call compute gate. The
`wide_forward_preserves_intentional_writable_roles` test additionally uses
the venue built with `check-alias` as `HOPPER_ALIAS_CALLED_SBF`.

### Indexed routes

The `indexed-forward` router uses one source account table for the whole
instruction and borrows its role stream directly from instruction data:

```text
legs capacity | width len (index flags).. bytes.. | ..
```

The first outer account is the called program. The table starts immediately
after it; each zero-based byte index selects a view from that table. The
second byte of each role supplies the requested forwarding flags. The same
slot may appear in multiple legs or roles, without adding another outer
account meta. The fixture allocates its meta and ABI record scratch once
at the declared capacity, then rebuilds the live prefixes for each CPI.

Build the router with `--features indexed-forward` and set
`HOPPER_INDEXED_FORWARD_ROUTER_SBF` to its ELF. Use the existing
`wide-forward`, `wide-scratch` venue and `check-alias` venue binaries:

```sh
cargo test -p hopper-framework-verifier --test route_legs_sbf --locked indexed_routes -- --ignored --nocapture
```

The three tests check equivalent resulting accounts for seven shapes,
explicit signer downgrades, intentional writable aliases from a single
source slot and rollback after malformed roles or later-leg failure. The
comparison prints CU, ELF size, outer meta counts and instruction-data
bytes. The indexed format trades role bytes for account-table reuse; these
counts are not signed transaction sizes. No CU advantage is assumed before
the fixtures are compiled and measured.

### Compact indexed account records

Build the indexed router with `--features indexed-compact` for one ABI
account record per distinct selected table slot, instead of per ordered
role. The two variants consume identical route bytes; the compact
variant allocates record scratch for at most the account table width.
Build the venue with `--features wide-scratch,check-alias` for the
wide intentional-alias workload. Run the ignored
`compact_indexed_roles_match_full_records_with_intentional_aliases` test
with `HOPPER_INDEXED_FORWARD_ROUTER_SBF`,
`HOPPER_INDEXED_COMPACT_ROUTER_SBF`, and
`HOPPER_WIDE_ALIAS_CALLED_SBF` set to the three corresponding ELF paths.
The verifier reports both costs and compares full account snapshots;
the compact path is not presumed faster for mostly distinct roles.

### Repeated indexed topology

Build the router with `--features indexed-repeat` and
`--features indexed-prepared` for the rebuilding and prepared variants
respectively. Both consume the same bytes: call count, role count, the
ordered index/flag pairs, then each length-prefixed payload. The latter
binds the topology once, retaining union privileges per selected slot.
Each call rebuilds the native records and checks live state.

The ignored `prepared_indexed_routes_refresh_lengths_and_preserve_alias_effects`
test takes `HOPPER_INDEXED_REPEAT_SBF`, `HOPPER_INDEXED_PREPARED_SBF`,
and `HOPPER_WIDE_GROWING_ALIAS_CALLED_SBF` (venue built with
`wide-scratch,check-alias,grow-on-call`). It measures identical calls and
asserts signer propagation, alias behavior, account growth, and rollback
on a truncated final payload.

### What the wide and indexed routers cost

sBPF v3, cargo-build-sbf 4.4.0 with platform-tools v1.57, Mollusk 0.15,
measured 2026-12-14. Compute units for the whole instruction.

| One call of | `invoke_signed_deduped_in` | `forward_in` | `forward_indexed_in` |
|---|---:|---:|---:|
| 8 accounts | 2,898 | 1,824 | 1,948 |
| 64 accounts | 32,841 | 5,545 | 6,649 |
| 80 accounts | 47,876 | 6,608 | 7,992 |
| 96 accounts | 65,792 | 7,672 | 9,336 |

Direct forwarding is the call to make when a leg is wide. The
deduplicating call compares addresses pair by pair, and at 96 accounts
that is most of its 65,792.

An indexed route never cost less than the contiguous one in these runs,
and it carries two bytes of instruction data per role. One call of 64
roles took 140 data bytes where the contiguous route took 11. What it
removes is the repeated outer meta: six legs of eight listed 44 accounts
where the contiguous route listed 49. Reach for it when legs reuse the
same accounts, not to save compute.

| Same roles, called again | Rebuilt each call | Prepared once |
|---|---:|---:|
| 1 call of 8 | 2,143 | 2,248 |
| 2 calls of 32 | 7,897 | 5,821 |
| 6 calls of 32 | 23,077 | 14,053 |
| 6 calls of 96 | 54,427 | 26,459 |
| 12 calls of 96 | 108,547 | 48,845 |

Preparing the topology costs 105 units on a single small call and pays
for itself by the second call of 32 roles.

| Roles over three table slots | Full records | Compact records | Record bytes saved |
|---|---:|---:|---:|
| 8 | 1,970 | 2,075 | 280 |
| 32 | 3,889 | 4,034 | 1,624 |
| 64 | 6,447 | 6,646 | 3,416 |
| 96 | 9,006 | 9,259 | 5,208 |

Compact records trade 105 to 253 units for scratch memory.

| Router build | Bytes |
|---|---:|
| `wide-scratch` | 7,136 |
| `wide-forward` | 4,968 |
| `indexed-forward` | 4,928 |
| `indexed-compact` | 5,344 |
| `indexed-repeat` | 5,664 |
| `indexed-prepared` | 6,216 |

The wide routers take their scratch from the heap with
`try_reserve_exact` and refuse the route when the reservation fails. That
is also what makes them link: with platform-tools v1.57 a `no_std` program
that reaches an allocation path which can abort fails at link time, with
`__rdl_alloc_error_handler` undefined.
