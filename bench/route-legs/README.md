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
  the builder a leg used before `cpi::forward`.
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

sBPF v3, cargo-build-sbf 4.4.0 with platform-tools v1.57, Mollusk 0.15, measured 2026-12-03.

| Router | Bytes | 1 leg of 8 | 6 legs of 8 | 3 legs of 16 | One more leg | Eight more accounts |
|---|---:|---:|---:|---:|---:|---:|
| Hopper, `cpi::forward` | 3,096 | 1,591 | 9,471 | 6,339 | 1,576 | 532 |
| Pinocchio | 4,608 | 1,715 | 10,099 | 6,979 | 1,676 | 637 |
| Pinocchio, fixed arrays | 5,224 | 2,774 | 16,458 | 10,026 | 2,736 | 593 |
| Hopper, `DynCpi` | 5,672 | 3,494 | 20,884 | 22,744 | 3,478 | 4,098 |

Compute units for the whole instruction. "One more leg" is the difference
between six legs and one, divided by five. "Eight more accounts" is the
difference between one leg of sixteen and one leg of eight.

Every row pays the same for the called program and for the runtime's side of
the call, which is most of a leg. What differs is the router's own work:

- `cpi::forward` writes a meta and an account record per account in one
  pass. It compares no addresses, because each meta is built from the
  account beside it.
- Pinocchio's call compares each meta's address with its account before it
  builds the record. That is 100 CU a leg here.
- The fixed-array router writes 48 metas and 48 references for an
  eight-account leg and clears 512 bytes for eight bytes of data. That is
  1,160 CU a leg more than `cpi::forward`.
- `DynCpi` keeps one account record per address and refuses two writable
  metas for one account. Both are pairwise scans, so its cost grows with
  the square of the leg: a sixteen-account leg costs about 7,500 CU.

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
1,399 CU.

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

## Indexed dynamic builder regression

The dynamic builder retains its meta-to-info correspondence and its
duplicate-writable result as accounts are inserted. The two privilege bits
and the representative index occupy one packed word per meta. It still
deduplicates the account list by pubkey, and checks current privileges,
borrow state and delegation permission at every invocation.

Compare two builds of the same `builder-relay` router: the baseline at
`ec9d5210ee659a8bed57de2c8a8acfd6627ed79d`, and the indexed builder. Use
the same SBF architecture, platform tools, release settings and callee.

```powershell
git worktree add --detach ../hopper-cpi-baseline ec9d5210ee659a8bed57de2c8a8acfd6627ed79d
cargo build-sbf --manifest-path ../hopper-cpi-baseline/bench/route-legs/router/Cargo.toml --arch v3 --sbf-out-dir "$PWD/target/hopper/route-legs/baseline" --features builder-relay -- --locked
$env:HOPPER_DYN_CPI_BASELINE_SBF = 'target/hopper/route-legs/baseline/hopper_route_legs_router.so'
cargo test -p hopper-framework-verifier --test indexed_dyn_cpi_sbf --locked -- --ignored --nocapture
```

Set `HOPPER_ROUTE_BUILDER_SBF` and `HOPPER_ROUTE_CALLED_SBF` using the
current-source builds above. The verifier compares complete resulting
account snapshots and successful and rejected invocations, including
repeated read-only accounts and duplicate writable metas. Its performance
gates require lower compute consumption and a smaller router ELF.

## Reusable account topology

The repeat and prepared variants resolve the same account list once and
invoke one callee repeatedly with different borrowed eight-byte payloads.
The first uses `DynCpi::invoke_with_data`, rebuilding native metadata
each time. The second uses `with_prepared`, retaining the immutable
metadata while checking current privileges, borrows and write policy on
every call. Both reconstruct ABI account records before invoking.

```powershell
$out = 'target/hopper/route-legs'
cargo build-sbf --manifest-path bench/route-legs/router/Cargo.toml --arch v3 --sbf-out-dir $out/repeat -- --locked --features repeat-relay
cargo build-sbf --manifest-path bench/route-legs/router/Cargo.toml --arch v3 --sbf-out-dir $out/prepared -- --locked --features prepared-relay
cargo build-sbf --manifest-path bench/route-legs/venue/Cargo.toml --arch v3 --sbf-out-dir $out/growing -- --locked --features grow-on-call
$env:HOPPER_REPEAT_CPI_SBF = "$out/repeat/hopper_route_legs_router.so"
$env:HOPPER_PREPARED_CPI_SBF = "$out/prepared/hopper_route_legs_router.so"
$env:HOPPER_GROWING_CALLED_SBF = "$out/growing/hopper_route_legs_venue.so"
$env:HOPPER_ROUTE_CALLED_SBF = "$out/venue/hopper_route_legs_venue.so"
cargo test -p hopper-framework-verifier --test prepared_cpi_sbf --locked -- --ignored --nocapture
```

The verifier compares whole account snapshots, checks repeated read-only
roles and duplicate writable refusals, and verifies failure parity after
an earlier successful invocation. It measures one, six and twelve calls
with eight, sixteen and thirty-two accounts. The repeated workloads must
consume fewer units and the prepared router must not grow in ELF size.
The growing-callee test checks that each successive invocation receives
the current account length and that all appended bytes persist.

## Named context selectors

The two context-plan variants validate the same composite context and
prepare the same eight ordered CPI roles. One declares the roles by name
through `Route::CPI_SLOTS`; the other declares the equivalent numeric
indices. Both require the final optional source to be present.

```powershell
$out = 'target/hopper/route-legs'
cargo build-sbf --manifest-path bench/route-legs/router/Cargo.toml --arch v3 --sbf-out-dir $out/named -- --locked --features context-plan
cargo build-sbf --manifest-path bench/route-legs/router/Cargo.toml --arch v3 --sbf-out-dir $out/indices -- --locked --features context-plan-indices
$env:HOPPER_CONTEXT_NAMED_SBF = "$out/named/hopper_route_legs_router.so"
$env:HOPPER_CONTEXT_INDEXED_SBF = "$out/indices/hopper_route_legs_router.so"
$env:HOPPER_ROUTE_CALLED_SBF = "$out/venue/hopper_route_legs_venue.so"
cargo test -p hopper-framework-verifier --test prepared_cpi_sbf --locked named_context_plans_match_explicit_indices -- --ignored --nocapture
```

The comparison requires equal CU and ELF size, identical successful
account effects, and matching refusal behavior for missing optional
sources, mutable aliases and missing signatures.
