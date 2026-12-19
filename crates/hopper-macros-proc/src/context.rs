//! `#[hopper_context]`. typed context accessor codegen.
//!
//! Parses context structs with `#[account(...)]` annotations and generates:
//! - A typed binder over `hopper_runtime::Context`
//! - Per-field account accessors (`vault_account()`, `vault_load()`, etc.)
//! - Per-field segment accessors (`vault_balance_mut()`, etc.)
//! - Up-front signer, writable, owner, and layout validation
//! - Receipt scopes derived from the same mutable segment metadata
//!
//! All generated accessors are `#[inline(always)]` with const segment offsets.

use proc_macro2::TokenStream;
pub(crate) mod address_recipes;
mod alias_plan;
mod cpi_slots;
mod groups;
mod ix_keys;
use quote::{format_ident, quote, quote_spanned, ToTokens};
use syn::{
    parse::{Parse, ParseStream, Parser},
    parse2,
    punctuated::Punctuated,
    spanned::Spanned,
    token::Comma,
    Attribute, Expr, Fields, GenericParam, Ident, ItemStruct, Result, Token, Type, TypePath,
};

/// Parsed `#[account(...)]` attributes supported by Hopper.
///
/// The first three groups (`is_signer`, `is_mut`, `mut_segments`,
/// `read_segments`) are the pre-Stage-2 Hopper baseline. The remainder
/// mirrors Anchor's `#[derive(Accounts)]` constraint set so programs
/// can lower declarative account validation and lifecycle (init,
/// realloc, close) through the same canonical path.
#[derive(Default)]
struct AccountAttr {
    managed_first: bool,
    /// Whether the account is a signer.
    is_signer: bool,
    /// Whether the entire account is mutable.
    is_mut: bool,
    /// Specific mutable segment names (from `mut(field1, field2)`).
    mut_segments: Vec<String>,
    /// Specific read-only segment names (from `read(field1, field2)`).
    read_segments: Vec<String>,
    /// Growable `Seq<T>` tail segment names (from `tail(field)`). Each
    /// lowers to an OPEN-ENDED `WriteRange::tail_from` grant: the whole
    /// tail region is writable and growable, while the fixed head stays
    /// byte-protected and CPI writable-meta delegation stays refused
    /// (an open tail range starting past the head is not a whole-account
    /// grant). A tail-declared field is writable and may carry `realloc`.
    tail_segments: Vec<String>,
    /// Runtime-selected array cells. Each group also contributes its segments
    /// to `mut_segments`, preserving the existing static write envelope while
    /// adding an invocation-parametric narrowing rule.
    cell_groups: Vec<CellGroup>,

    // Declarative account constraints.
    /// `init`. account must be created fresh this instruction.
    /// Requires `payer`; implies `mut`. `space` defaults to the layout's
    /// fixed size. PDA-init also requires `seeds` + `bump`.
    init: bool,
    /// `init_if_needed`. Anchor-parity sibling of `init`. Empty account slots
    /// are allowed through binding so the handler can create them with the
    /// generated lifecycle helper. Nonempty slots are owner-checked and
    /// layout-checked during binding before the handler receives a typed
    /// account wrapper.
    init_if_needed: bool,
    /// Per-field opt-in for bind-time lifecycle execution.
    auto_lifecycle: bool,
    /// `manual`: the account is created when the handler calls
    /// `ctx.init_<field>()`, not when the context binds.
    manual_init: bool,
    /// `zero`. assert the account was previously zero-initialized.
    /// Cheaper than `init` for already-allocated accounts.
    zero: bool,
    /// `close = target`. at the end of the instruction, transfer the
    /// account's lamports to `target` and mark the data for reclaim.
    /// Implies `mut`.
    close: Option<Ident>,
    /// `realloc = new_size_expr`. resize account data before the
    /// instruction body. Requires `realloc_payer` and `realloc_zero`.
    realloc: Option<Expr>,
    /// Field that pays for realloc top-up lamports.
    realloc_payer: Option<Ident>,
    /// `realloc_zero`, or `realloc::zero` as Anchor spells it. Required
    /// with `realloc`, and it emits no code: the resize zero-fills the
    /// bytes it adds on every path. A context states it all the same.
    realloc_zero: bool,
    /// `payer = field`. the field in this context struct that funds
    /// an `init` or `realloc` operation. Must itself be a signer.
    payer: Option<Ident>,
    /// `space = expr`. byte count for an `init`. Left out, the layout's
    /// `FixedSpace::SPACE` is used; a layout with a tail has to state it.
    space: Option<Expr>,
    /// `rent = expr`. the balance `init` creates the account with, quoted
    /// by the caller, in place of a read of the Rent sysvar. The runtime
    /// refuses any transaction that leaves a new account below rent
    /// exemption, so a quote that is too low fails the transaction.
    quoted_rent: Option<Expr>,
    /// `seeds = [expr1, expr2, ...]`. PDA derivation input.
    seeds: Option<Vec<Expr>>,
    // Only bind-time init uses these readers. Keep the source expressions
    // for the IDL, variable-seed classification and diagnostics.
    field_seeds: Vec<(usize, Expr)>,
    seed_pair: Option<Ident>,
    /// Namespace account and logical ID for an indexed state page.
    indexed_page: Option<(Ident, Ident)>,
    /// `seeds_fn = Type::seeds(&arg1, &arg2)`. Typed-seeds sugar. The
    /// provided expression must evaluate to a value that implements
    /// `AsRef<[Seed]>` or equivalently yields `&[&[u8]]`. Hopper uses
    /// it in place of the inline `seeds = [...]` array. Inspired by
    /// Quasar's `Type::seeds(...)` pattern; the point is that each
    /// type can centralize its PDA seed layout in one place and
    /// every context just calls the helper.
    seeds_fn: Option<Expr>,
    /// `bump` (inferred each call) or `bump = stored_byte`.
    bump: Option<BumpSpec>,
    /// `has_one = other_field`. require `self.field == other.key()`
    /// after layout load. Can appear multiple times.
    has_one: Vec<Ident>,
    /// Parallel to `has_one`: the optional Anchor-style `@ CustomError`
    /// override for each `has_one` entry. `has_one_errs[i]` is the error
    /// named by `has_one = field @ Err`; `None` when that constraint
    /// used no `@`, in which case the generic error is emitted unchanged.
    has_one_errs: Vec<Option<Expr>>,
    /// `owner = expr`. require the account's owner equal `expr`.
    /// Default for layout fields is `ctx.program_id()`.
    owner: Option<Expr>,
    /// Optional `@ CustomError` for `owner = expr @ Err`. `None` keeps
    /// the generic owner-mismatch error unchanged.
    owner_err: Option<Expr>,
    /// `owner_any = [expr, ...]`. require the account's owner to equal *one of*
    /// the listed program ids. The motivating case is accepting an account from
    /// either SPL Token or Token-2022:
    /// `owner_any = [token::ID, token_2022::ID]`. Mutually exclusive with
    /// `owner`.
    owner_any: Vec<Expr>,
    /// `address = expr`. require the account's key equal `expr`.
    address: Option<Expr>,
    /// Optional `@ CustomError` for `address = expr @ Err`. `None` keeps
    /// the generic `InvalidAccountData` error unchanged.
    address_err: Option<Expr>,
    /// `constraint = expr`. arbitrary boolean guard, evaluated as the
    /// last step of validation.
    constraint: Vec<Expr>,
    /// Parallel to `constraint`: the optional Anchor-style `@ CustomError`
    /// override for each guard. `constraint_errs[i]` is the error named
    /// by `constraint = expr @ Err`; `None` keeps the generic
    /// `Custom(0xC000 | idx)` error for that guard unchanged.
    constraint_errs: Vec<Option<Expr>>,

    // SPL Token account constraints.
    //
    // Each attribute is parsed in the nested-meta pass below
    // and lowered into a call to the matching `require_*` helper in
    // `hopper_runtime::token`. Those helpers read exactly the bytes
    // that matter from an already-borrowed account buffer. no
    // full-struct deserialize, no new crate dependencies, no ABI
    // coupling to an external spl-token version.
    //
    /// `token::mint = expr`. require this SPL TokenAccount's bytes
    /// `[0..32]` equal the pubkey produced by `expr`.
    token_mint: Option<Expr>,
    /// Optional `@ CustomError` for `token::mint = expr @ Err`. `None`
    /// keeps the generic `require_token_mint` error unchanged.
    token_mint_err: Option<Expr>,
    /// `token::authority = expr`. require this SPL TokenAccount's
    /// bytes `[32..64]` equal the pubkey produced by `expr`.
    token_authority: Option<Expr>,
    /// Optional `@ CustomError` for `token::authority = expr @ Err`.
    /// `None` keeps the generic `require_token_owner_eq` error unchanged.
    token_authority_err: Option<Expr>,
    /// `token::token_program = expr`. require this account's Solana
    /// owner-program equals `expr`. The usual case is pointing at
    /// Token-2022 instead of the default SPL Token program, so the
    /// program can validate a Token-2022 token account the same way
    /// it validates a legacy SPL one. Defaults to SPL Token when
    /// `token::mint` or `token::authority` are set without an
    /// explicit `token_program`.
    token_token_program: Option<Expr>,
    /// `mint::authority = expr`. require this SPL Mint's
    /// `mint_authority` COption equals `Some(expr)`.
    mint_authority: Option<Expr>,
    /// `mint::decimals = expr`. require this SPL Mint's byte 44 equal
    /// `expr as u8`.
    mint_decimals: Option<Expr>,
    /// `mint::freeze_authority = expr`. require this SPL Mint's
    /// `freeze_authority` COption equals `Some(expr)`.
    mint_freeze_authority: Option<Expr>,
    /// `mint::token_program = expr`. require this account's Solana
    /// owner-program equals `expr`. Defaults to SPL Token when any
    /// `mint::*` constraint is set without an explicit `token_program`.
    /// The Token-2022 parity lever for the mint axis.
    mint_token_program: Option<Expr>,
    /// `associated_token::mint = expr`. ATA derivation input.
    associated_token_mint: Option<Expr>,
    /// `associated_token::authority = expr`. ATA derivation input.
    associated_token_authority: Option<Expr>,
    /// `associated_token::token_program = expr`. optional token-program
    /// override. defaults to the legacy SPL Token program ID when
    /// the user omits it. Accepting this value is what lets Hopper
    /// support ATAs over Token-2022 mints without a second attribute.
    associated_token_token_program: Option<Expr>,
    /// `seeds::program = expr`. when present, PDA derivation for this
    /// field uses the given program ID instead of
    /// `ctx.program_id()`. Anchor emits this as the third positional
    /// argument to `Pubkey::find_program_address(..., program_id)`.
    seeds_program: Option<Expr>,
    /// `seeds::stored`: the layout declares these seeds and stores the
    /// variable ones. On `init` they are written into the account. On an
    /// existing account they are compared with what it stores, after the
    /// owner and layout checks, and no hash runs.
    stored_seeds: bool,

    // ── Token-2022 extension constraints (zero-copy TLV readers) ──
    //
    // Each lever lowers to a single call into
    // `hopper_runtime::token_2022_ext::require_*`. The readers scan
    // the mint or token-account TLV region in place, no heap, no full
    // decode. Generated extension constraints establish Token-2022
    // ownership before invoking these byte readers.
    ext_non_transferable: bool,
    ext_immutable_owner: bool,
    ext_cpi_guard: bool,
    ext_confidential_transfer_mint: bool,
    ext_confidential_transfer_account: bool,
    ext_scaled_ui_amount_config: bool,
    ext_mint_close_authority: Option<Expr>,
    ext_permanent_delegate: Option<Expr>,
    ext_transfer_hook_authority: Option<Expr>,
    ext_transfer_hook_program: Option<Expr>,
    ext_metadata_pointer_authority: Option<Expr>,
    ext_metadata_pointer_address: Option<Expr>,
    ext_default_account_state: Option<Expr>,
    ext_interest_bearing_authority: Option<Expr>,
    ext_transfer_fee_config_authority: Option<Expr>,
    ext_transfer_fee_withdraw_authority: Option<Expr>,

    // ── Metaplex Token Metadata constraints / CPI helpers ─────────────
    /// `metadata::name = expr`. Name for `CreateMetadataAccountV3`.
    metadata_name: Option<Expr>,
    /// `metadata::symbol = expr`. Symbol for `CreateMetadataAccountV3`.
    metadata_symbol: Option<Expr>,
    /// `metadata::uri = expr`. URI for `CreateMetadataAccountV3`.
    metadata_uri: Option<Expr>,
    /// `metadata::seller_fee_basis_points = expr`. Royalty basis points.
    metadata_seller_fee_basis_points: Option<Expr>,
    /// `metadata::is_mutable = expr`. Defaults to true when omitted.
    metadata_is_mutable: Option<Expr>,
    /// `metadata::mint = field`. Mint account used by the CPI helper.
    metadata_mint: Option<Ident>,
    /// `metadata::mint_authority = field`. Mint-authority signer.
    metadata_mint_authority: Option<Ident>,
    /// `metadata::payer = field`. Payer signer+writable account.
    metadata_payer: Option<Ident>,
    /// `metadata::update_authority = field`. Update-authority signer.
    metadata_update_authority: Option<Ident>,
    /// `metadata::system_program = field`. System Program account.
    metadata_system_program: Option<Ident>,
    /// `metadata::rent = field`. Optional rent sysvar account.
    metadata_rent: Option<Ident>,

    /// `master_edition::max_supply = expr`. Accepts u64 or Option<u64>.
    master_edition_max_supply: Option<Expr>,
    /// `master_edition::mint = field`. Mint account used by the CPI helper.
    master_edition_mint: Option<Ident>,
    /// `master_edition::metadata = field`. Metadata account sibling.
    master_edition_metadata: Option<Ident>,
    /// `master_edition::update_authority = field`. Update-authority signer.
    master_edition_update_authority: Option<Ident>,
    /// `master_edition::mint_authority = field`. Mint-authority signer.
    master_edition_mint_authority: Option<Ident>,
    /// `master_edition::payer = field`. Payer signer+writable account.
    master_edition_payer: Option<Ident>,
    /// `master_edition::token_program = field`. SPL Token program account.
    master_edition_token_program: Option<Ident>,
    /// `master_edition::system_program = field`. System Program account.
    master_edition_system_program: Option<Ident>,
    /// `master_edition::rent = field`. Optional rent sysvar account.
    master_edition_rent: Option<Ident>,

    /// `dup = other_field`. This slot must alias `other_field` (the
    /// caller intentionally passes the same account in two roles); the
    /// bind refuses two different accounts. The pair is left out of the
    /// distinct-mutable-accounts check every context runs first, which
    /// refuses one account in two undeclared mutable roles. Does NOT
    /// imply `mut`.
    dup: Option<Ident>,

    /// `sweep = target_field`. After the handler returns Ok, move
    /// any remaining lamports from this account to `target_field`'s
    /// address. Runs as a post-handler epilogue emitted by `bind`.
    /// Used for pool fee sweeps, keeper cleanup, and rent-reclaim
    /// patterns. Implies `mut` on both the source and target.
    sweep: Option<Ident>,

    /// `migrate(from = OldLayout, with = path::to::transform)`. Lazy
    /// migration at bind: every instruction that touches this account
    /// becomes a migration crank. `(old_type, transform_path)`.
    ///
    /// `bind()` first checks, on a scoped read borrow, whether the
    /// slot still holds a **fully-valid** `OldLayout` header
    /// (`LayoutContract::validate_header`, the complete disc / version /
    /// layout_id / epoch identity, never a partial sniff). If it does,
    /// `::hopper::migration::migrate_layout::<Old, New, _>` rewrites the
    /// account in place through the typed transform BEFORE any context
    /// validator runs, so the normal New-layout validation sees the
    /// upgraded account. An already-current account skips the call; any
    /// other header falls through to the normal New-layout validation
    /// error, unchanged. `validate()` (the read-only standalone surface)
    /// accepts EITHER version without writing: the field's layout-header
    /// check becomes "valid New, or fully-valid Old that already fits
    /// the New shape", exactly the sets `bind()` accepts.
    ///
    /// v1 restrictions (all compile errors): requires `mut` on the same
    /// field (a migration writes); not combinable with `init` /
    /// `init_if_needed` / `zero` / `close` / `realloc` / `sweep`, with
    /// `Option<..>` fields, or with `#[composite]` fields; `from` must
    /// name a different layout than the field's own. Because the
    /// pre-step lives in this context's own `bind()`, an outer
    /// `#[composite]` bind runs inner *validators*, never inner bind
    /// pre-steps, a context carrying a migrate field is NOT embeddable:
    /// it advertises `__HOPPER_EMBEDDABLE = false`, and embedding it is
    /// refused at compile time rather than silently skipping the
    /// migration. Resizing is out of scope: the New shape must already
    /// fit the existing allocation (`realloc` first when it does not).
    migrate: Option<(Type, syn::Path)>,
    /// `migrate(..., resize = grow|fit, payer = <field>)`: the bind-time
    /// migration crank calls `migrate_layout_resizing` instead of the
    /// in-place `migrate_layout`, growing the allocation to fit the New
    /// shape with a rent top-up debited from `payer`, and for `fit` also
    /// shrinking afterwards with the freed rent DELTA (never the surplus;
    /// deposits stay put) refunded to `payer`. `Some(false)` = grow,
    /// `Some(true)` = fit (grow + shrink), `None` = in-place only.
    migrate_resize_fit: Option<bool>,
    /// Payer/refund counterparty field for `migrate(resize = ...)`.
    migrate_resize_payer: Option<Ident>,
    /// `epoch_migrate`: bind's crank heals a stale `schema_epoch` by
    /// running the layout's declared `LayoutMigration` chain
    /// (`apply_pending_migrations`) in place. The field's layout type
    /// must implement `LayoutMigration` (edges via `#[hopper::migrate]`
    /// + `layout_migrations!`) and declare its target epoch
    ///   (`#[hopper::state(schema_epoch = N)]`). `validate()` widens to
    ///   accept any healable (lagging, never leading) epoch.
    epoch_migrate: bool,
    /// `skip_rules`: do not check the layout's `#[check]` rules here.
    skip_rules: bool,

    /// `executable`. Anchor-parity keyword. Requires the account's
    /// `executable` flag to be true - i.e. it must be a deployed BPF
    /// program. Hopper's `Program<P>` wrapper type already implies
    /// this, but the bare keyword exists for ports of Anchor code and
    /// for cases where the field type is `AccountView` instead of a
    /// typed wrapper.
    executable: bool,

    /// `rent_exempt = enforce | skip`. Anchor-parity keyword. When set
    /// to `enforce` the context binder checks that the account's
    /// lamport balance is at or above the rent-exemption minimum for
    /// its data length. When set to `skip` the check is explicitly
    /// omitted (useful when the caller has asserted rent-exemption
    /// through a different pathway and wants the intent recorded).
    /// When unset (the default), no check is emitted and the caller
    /// is responsible for rent safety.
    rent_exempt: Option<RentExemptPolicy>,

    /// `#[composite]` (bare marker). This field is a NESTED context: its
    /// type is another `#[derive(Accounts)]` / `#[hopper::context]` struct
    /// whose account slots flatten into this one in declaration order
    /// (Anchor's composite-accounts feature). The field is NOT a single
    /// account slot; it consumes `<Inner>::ACCOUNT_COUNT` slots. A
    /// composite field carries no per-account constraints of its own, its
    /// validation is the inner context's, run at the flattened offset.
    ///
    /// Detection is an explicit marker (not Anchor's auto-detect-by-
    /// non-wrapper) because Hopper already assigns meaning to a bare layout
    /// type in a context field ("an account of this layout"), so
    /// "not a known wrapper" is ambiguous here. The explicit marker keeps
    /// every existing layout-typed field valid and makes nesting opt-in.
    composite: bool,
}

#[derive(Clone)]
struct CellGroup {
    selector: Ident,
    segments: Vec<String>,
}

/// Policy for the `rent_exempt` field keyword.
#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
enum RentExemptPolicy {
    /// `rent_exempt = enforce`. Runtime check that
    /// `account.lamports() >= Rent::minimum_balance(data_len)`.
    Enforce,
    /// `rent_exempt = skip`. Explicitly opts out; emits no check but
    /// records the intent in the generated code (and in the schema
    /// manifest) so an auditor can see the acknowledgment.
    Skip,
}

/// How the bump for a PDA-derived account is supplied.
#[derive(Clone)]
#[allow(dead_code)]
enum BumpSpec {
    /// `bump`. re-derive via `find_program_address` each call.
    /// More expensive but removes the need to store the bump byte.
    Inferred,
    /// `bump = self.field_name.bump`. read the bump byte from a
    /// struct member, then use `create_program_address` for a cheap
    /// verification. Matches the on-chain-PDA cache pattern from
    /// `hopper_verify_pda!`.
    Stored(Expr),
    /// `bump = stored`, and what `seeds = [..]` with no `bump` means on a
    /// typed account: a layout that declares seeds is compared with the
    /// seeds the account stores; any other is hashed once with the bump
    /// its `#[bump]` field keeps. The layout's own declaration picks,
    /// through a constant, so nothing is detected by name.
    StoredField,
}

/// Role of a macro-synthesized (auto-appended) context field.
///
/// `#[hopper::context(event_cpi)]` appends the two Anchor-parity
/// trailing accounts without the author declaring them. Synthetic
/// fields are real account slots; they count toward `ACCOUNT_COUNT`,
/// get per-field validators, accessors, schema entries, and (for the
/// authority) a `Bumps` slot; but they are NOT fields of the user's
/// struct, so the typed `accounts` facade must skip them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SyntheticFieldRole {
    /// The event-authority PDA (seeds `[b"__hopper_event_authority"]`).
    /// Verified at bind via the runtime's sha256 verify loop (on-chain);
    /// its bump lands on the generated `Bumps` struct so
    /// `emit_event_cpi` signs the self-CPI with a stored bump.
    EventAuthority,
    /// The program's own account (`address == ctx.program_id()`),
    /// required in the instruction so the runtime can resolve the
    /// self-CPI target. Validated with the plain `address = ...`
    /// lowering.
    EventProgram,
}

/// Parsed context field.
struct ContextField {
    name: Ident,
    ty: Type,
    attr: AccountAttr,
    index: usize,
    /// `Some(role)` when this field was auto-appended by a context
    /// option rather than declared by the author. See
    /// [`SyntheticFieldRole`].
    synthetic: Option<SyntheticFieldRole>,
}

struct AccountsBindingFragments {
    field_decl: TokenStream,
    init_stmt: TokenStream,
    bound_field: TokenStream,
    /// What runs once the bound context is built. Empty unless a group
    /// field is a `Rest`.
    fill_stmt: TokenStream,
    /// Whether this context installs no write policy and runs no expression
    /// during validation/creation that could install an ambient `WriteGate`.
    clean_gate: bool,
    /// Whether this context is a small, zero-CPI, lifecycle-free leaf context
    /// whose count-exact entrypoint wrapper can inline into `entrypoint`
    /// without merging heavy stack frames.
    leaf_bind: bool,
}

/// A single `name: Type` binding inside a struct-level
/// `#[instruction(...)]` attribute.
///
/// ## Design notes
///
/// Anchor's `#[instruction(...)]` is a **parse-only** hint. its argument
/// names never appear in generated `impl` bodies beyond the accounts
/// constraint expressions themselves, so there's no way to cross-check
/// the declared arg list against the actual instruction decoder. a
/// mismatch is only caught when the seed expression fails to typecheck.
///
/// Hopper threads the declared args through both:
/// - every per-field `validate_<field>` function, so that each constraint
///   gets the same Rust parameters (and the compiler surfaces a
///   helpful error if the type doesn't match), and
/// - the emitted `SCHEMA_METADATA` (`context_args`), so off-chain tooling
///   (hopper-sdk, Codama, IDL) can see the declared args without
///   re-parsing source.
///
/// The args also drive a dedicated `*_with_args` pair of `validate` /
/// `bind` entry points. the args-less `validate` / `bind` are **not**
/// emitted in that case, because a seed/constraint expression referring
/// to an arg cannot compile without the binding in scope. forcing the
/// user to call `bind_with_args` keeps the contract honest.
#[derive(Debug)]
struct InstructionArgDecl {
    name: Ident,
    ty: Type,
}

impl Parse for InstructionArgDecl {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let name: Ident = input.parse()?;
        let _: Token![:] = input.parse()?;
        let ty: Type = input.parse()?;
        Ok(Self { name, ty })
    }
}

#[derive(Default)]
struct ContextOptions {
    /// Opt-in Anchor-like lifecycle execution. When true, bind runs generated
    /// init/realloc/close helpers in field declaration order after built-in
    /// validation and before returning the bound context. `init` and
    /// `init_if_needed` run at bind without it.
    auto_lifecycle: bool,
    /// `manual_lifecycle`: every `init` / `init_if_needed` field of the
    /// context waits for `ctx.init_<field>()`, as `manual` does for one.
    manual_lifecycle: bool,
    /// Write-policy generation: compile the context's `mut` / `mut(seg, ...)` /
    /// lifecycle declarations into a `static` [`WritePolicy`] installed on
    /// the raw context during `bind()`. Every Context-mediated write
    /// acquire outside the declared set then fails with
    /// `Custom(0xD000 | account_index)` at acquisition time, Sealevel's
    /// account-level `writable` flag, enforced at byte-range granularity.
    strict_writes: bool,
    /// The declared lamport dimension of the write set.
    ///
    /// `Some(fields)` when the context carries `lamports(field, ...)`
    /// (requires `strict_writes`): the named fields, plus the implied
    /// lifecycle set (whole-`mut` accounts, init account + payer, close
    /// account + destination, realloc account + payer, sweep account +
    /// target), are the ONLY accounts whose lamports the instruction
    /// may mutate; the runtime refuses everything else at the lamport
    /// choke points, making the write set mutation-complete.
    /// `lamports()` (empty list) is valid: only the implied lifecycle
    /// set may move lamports.
    ///
    /// `None` (the default) leaves the dimension undeclared: lamport
    /// mutation stays ungoverned as it does without a declared lamport dimension, and the
    /// context is NOT mutation-complete. The dimension is opt-in
    /// because retroactively refusing lamport writes on existing
    /// `strict_writes` programs would silently change deployed
    /// behavior on upgrade.
    lamports: Option<Vec<Ident>>,
    /// Touch-map support: opt-in self-describing transactions. When `true`
    /// (the context carries `emit_touch_map`) the context advertises
    /// `EMIT_TOUCH_MAP = true` as a public associated const. The
    /// generated dispatcher reads that const on the handler's **Ok** path
    /// and, only then, calls `Context::finish_with_touch_map()`, which
    /// emits the instruction's cumulative touch map as a single
    /// `sol_log_data` record, **only** when the downstream build also
    /// enables hopper-runtime's `touch-map` feature; with the feature off
    /// the helper is a no-op, so the generated call emits nothing.
    ///
    /// The emit is routed through the dispatcher (not a `Drop`) precisely
    /// because only the dispatcher can see the handler's `Result`: a
    /// `Drop` would run on every scope exit, including `?`/`Err` returns,
    /// and would emit a misleading record advertising Write ranges for a
    /// failed, rolled-back instruction (failed-instruction emission regression). Routing on the Ok
    /// path makes the record fire exclusively on success.
    ///
    /// `false` (the default) sets `EMIT_TOUCH_MAP = false`, so the
    /// dispatcher's `const`-guarded call is dead-code-eliminated to zero
    /// instructions and nothing is ever emitted. Opt-in because each emit
    /// costs a `sol_log_data` record (compute + log budget) and must not
    /// tax handlers that did not ask for it.
    emit_touch_map: bool,
    /// Self-CPI events with Anchor's `#[event_cpi]` ergonomics. When
    /// `true` the macro auto-appends two trailing account slots, the
    /// event-authority PDA (seeds `[b"__hopper_event_authority"]`,
    /// verified at bind via the runtime sha256 verify loop, bump
    /// captured on the `Bumps` struct) and the program's own account
    /// (`address == ctx.program_id()`), WITHOUT the author declaring
    /// them: `ACCOUNT_COUNT` grows by 2, both slots get validators,
    /// accessors, and schema entries, and the bound context gains
    /// `emit_event_cpi(&event)`, which encodes
    /// `[0xE0, 0x1E, tag, payload]` and self-invokes with the
    /// event-authority signer seeds.
    ///
    /// The spec type also advertises `EVENT_CPI = true` as a public
    /// associated const; the `#[hopper::program]` dispatcher ORs that
    /// const across its typed contexts to decide (at compile time)
    /// whether the reserved `[0xE0, 0x1E]` sink arm is live.
    ///
    /// `false` (the default) appends nothing, emits no method, and sets
    /// `EVENT_CPI = false`, so the dispatcher's sink guard
    /// dead-code-eliminates and non-participating programs pay zero.
    event_cpi: bool,
}

/// Parse the field list of a `lamports(field, ...)` option into the
/// options struct, merging with any previously declared list so the
/// option composes across the attribute forms. An empty list is valid
/// (only the implied lifecycle set may move lamports).
fn merge_lamports_fields(options: &mut ContextOptions, fields: Vec<Ident>) {
    match &mut options.lamports {
        Some(existing) => {
            for f in fields {
                if !existing.contains(&f) {
                    existing.push(f);
                }
            }
        }
        None => options.lamports = Some(fields),
    }
}

fn parse_context_options(attr: TokenStream, attrs: &mut Vec<Attribute>) -> Result<ContextOptions> {
    let mut options = ContextOptions::default();

    if !attr.is_empty() {
        // `lamports(field, ...)` is a list, not a bare ident, so the
        // option list parses as `Meta` items.
        let parsed: Punctuated<syn::Meta, Comma> =
            Punctuated::<syn::Meta, Comma>::parse_terminated.parse2(attr)?;
        for meta in parsed {
            if meta.path().is_ident("auto_lifecycle") {
                options.auto_lifecycle = true;
            } else if meta.path().is_ident("manual_lifecycle") {
                options.manual_lifecycle = true;
            } else if meta.path().is_ident("strict_writes") {
                options.strict_writes = true;
            } else if meta.path().is_ident("emit_touch_map") {
                options.emit_touch_map = true;
            } else if meta.path().is_ident("event_cpi") {
                options.event_cpi = true;
            } else if meta.path().is_ident("lamports") {
                let list = meta.require_list()?;
                let fields: Punctuated<Ident, Comma> =
                    list.parse_args_with(Punctuated::<Ident, Comma>::parse_terminated)?;
                merge_lamports_fields(&mut options, fields.into_iter().collect());
            } else {
                return Err(syn::Error::new_spanned(
                    meta,
                    "unknown Hopper context option; supported: `auto_lifecycle`, \
                     `manual_lifecycle`, `strict_writes`, `emit_touch_map`, `event_cpi`, \
                     `lamports(field, ...)`",
                ));
            }
        }
    }

    let mut retained = Vec::with_capacity(attrs.len());
    for attr in attrs.drain(..) {
        if attr.path().is_ident("accounts") {
            attr.parse_nested_meta(|meta| {
                if meta.path.is_ident("auto_lifecycle") {
                    options.auto_lifecycle = true;
                    Ok(())
                } else if meta.path.is_ident("manual_lifecycle") {
                    options.manual_lifecycle = true;
                    Ok(())
                } else if meta.path.is_ident("strict_writes") {
                    options.strict_writes = true;
                    Ok(())
                } else if meta.path.is_ident("emit_touch_map") {
                    options.emit_touch_map = true;
                    Ok(())
                } else if meta.path.is_ident("event_cpi") {
                    options.event_cpi = true;
                    Ok(())
                } else if meta.path.is_ident("lamports") {
                    let content;
                    syn::parenthesized!(content in meta.input);
                    let fields: Punctuated<Ident, Comma> =
                        content.parse_terminated(Ident::parse, Token![,])?;
                    merge_lamports_fields(&mut options, fields.into_iter().collect());
                    Ok(())
                } else {
                    Err(meta.error(
                        "unknown #[accounts(...)] option; supported: auto_lifecycle, \
                         manual_lifecycle, strict_writes, emit_touch_map, event_cpi, \
                         lamports(field, ...)",
                    ))
                }
            })?;
            continue;
        }

        if attr.path().is_ident("account") {
            let mut only_context_options = true;
            attr.parse_nested_meta(|meta| {
                if meta.path.is_ident("auto_lifecycle") {
                    options.auto_lifecycle = true;
                    Ok(())
                } else if meta.path.is_ident("manual_lifecycle") {
                    options.manual_lifecycle = true;
                    Ok(())
                } else if meta.path.is_ident("strict_writes") {
                    options.strict_writes = true;
                    Ok(())
                } else if meta.path.is_ident("emit_touch_map") {
                    options.emit_touch_map = true;
                    Ok(())
                } else if meta.path.is_ident("event_cpi") {
                    options.event_cpi = true;
                    Ok(())
                } else if meta.path.is_ident("lamports") {
                    let content;
                    syn::parenthesized!(content in meta.input);
                    let fields: Punctuated<Ident, Comma> =
                        content.parse_terminated(Ident::parse, Token![,])?;
                    merge_lamports_fields(&mut options, fields.into_iter().collect());
                    Ok(())
                } else {
                    only_context_options = false;
                    Ok(())
                }
            })?;
            if only_context_options {
                continue;
            }
        }

        retained.push(attr);
    }
    *attrs = retained;

    if options.lamports.is_some() && !options.strict_writes {
        return Err(syn::Error::new(
            proc_macro2::Span::call_site(),
            "`lamports(...)` declares the lamport dimension of a strict write set; \
             it requires `strict_writes` on the same context",
        ));
    }

    Ok(options)
}

/// Scan a struct's outer attribute list for `#[instruction(...)]`,
/// returning the parsed `(name, type)` bindings and stripping the
/// attribute from the struct so it doesn't leak through the emitted
/// code path.
///
/// Accepts exactly one `#[instruction(...)]` attribute per struct.
/// Multiple attributes or duplicate arg names are rejected with a
/// span-attached compile error so the failure points at the offending
/// token rather than bubbling up as an opaque runtime symbol clash.
fn parse_instruction_attr(attrs: &mut Vec<Attribute>) -> Result<Vec<InstructionArgDecl>> {
    let mut out: Vec<InstructionArgDecl> = Vec::new();
    let mut seen = 0usize;

    for attr in attrs.iter() {
        if !attr.path().is_ident("instruction") {
            continue;
        }
        if seen > 0 {
            return Err(syn::Error::new_spanned(
                attr,
                "#[hopper::context] accepts at most one #[instruction(...)] attribute; \
                 put every arg in a single list, comma-separated",
            ));
        }
        seen += 1;

        let parsed: Punctuated<InstructionArgDecl, Comma> =
            attr.parse_args_with(Punctuated::<InstructionArgDecl, Comma>::parse_terminated)?;
        for arg in parsed {
            if out.iter().any(|a| a.name == arg.name) {
                return Err(syn::Error::new_spanned(
                    &arg.name,
                    format!(
                        "duplicate instruction argument `{}`: each binding must be uniquely named",
                        arg.name
                    ),
                ));
            }
            out.push(arg);
        }
    }

    attrs.retain(|a| !a.path().is_ident("instruction"));
    Ok(out)
}

/// Public entry point for the `#[hopper::context]` attribute.
///
/// Backward-compatible wrapper around [`expand_inner`]; emits the original
/// struct definition, since attribute macros are responsible for the
/// passthrough.
pub fn expand(attr: TokenStream, item: TokenStream) -> Result<TokenStream> {
    expand_inner(attr, item, /* emit_struct */ true, false)
}

/// Public entry point for the `#[derive(Accounts)]` proc-macro derive.
///
/// Functionally identical to [`expand`], except the original input struct
/// is **not** re-emitted (the user already declared it themselves). Helper
/// attributes - `#[account(...)]`, `#[signer]`, `#[instruction(...)]`,
/// `#[validate]` - are still parsed off the input but cannot be stripped
/// in place because the struct is not under our attribute. We rely on the
/// `attributes(...)` declaration on the derive macro to silence the
/// compiler's "unknown attribute" check; the helpers are dropped from the
/// final compilation unit by `rustc` once all derives have run.
pub fn expand_for_derive(item: TokenStream) -> Result<TokenStream> {
    expand_inner(
        TokenStream::new(),
        item,
        /* emit_struct */ false,
        false,
    )
}

pub fn expand_managed(item: TokenStream) -> Result<TokenStream> {
    expand_inner(TokenStream::new(), item, false, true)
}

/// Collect, in first-appearance order, the context fields referenced by
/// name anywhere in `tokens` (recursing into delimited groups). This is
/// what lets a `seeds = [...]`, `bump = ...`, or `constraint = ...`
/// expression name a sibling account the Anchor way (`vault.address()`,
/// `config.load::<T>()?.bump`) instead of hand-writing `ctx.account(i)`.
/// Each hit is returned once as `(ident, field_index)`.
///
/// A name is the account only where it stands as a value. After `.` it is
/// a member of something else (`vault.load::<Vault>()?.authority` next to a
/// field called `authority`), and on either side of `::` it is part of a
/// path. Neither is bound: the binding would shadow nothing and be unused.
fn collect_field_refs(
    tokens: TokenStream,
    ctx_fields: &[ContextField],
    out: &mut Vec<(Ident, usize)>,
) {
    use proc_macro2::TokenTree;

    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    let punct = |at: Option<usize>, ch: char| {
        matches!(
            at.and_then(|at| tokens.get(at)),
            Some(TokenTree::Punct(p)) if p.as_char() == ch
        )
    };
    for (at, tt) in tokens.iter().enumerate() {
        match tt {
            TokenTree::Ident(id) => {
                let one_back = at.checked_sub(1);
                let two_back = at.checked_sub(2);
                // `a.name`, and not the end of a range (`..name`).
                let member = punct(one_back, '.') && !punct(two_back, '.');
                let in_path = (punct(one_back, ':') && punct(two_back, ':'))
                    || (punct(Some(at + 1), ':') && punct(Some(at + 2), ':'));
                if member || in_path {
                    continue;
                }
                if let Some(cf) = ctx_fields.iter().find(|c| c.name == *id) {
                    if !out.iter().any(|(name, _)| name == id) {
                        out.push((id.clone(), cf.index));
                    }
                }
            }
            TokenTree::Group(g) => {
                collect_field_refs(g.stream(), ctx_fields, out);
            }
            _ => {}
        }
    }
}

fn expand_inner(
    attr: TokenStream,
    item: TokenStream,
    emit_struct: bool,
    managed: bool,
) -> Result<TokenStream> {
    let mut input: ItemStruct = parse2(item)?;
    let context_options = parse_context_options(attr, &mut input.attrs)?;
    if context_options.auto_lifecycle && context_options.manual_lifecycle {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "`auto_lifecycle` and `manual_lifecycle` ask for opposite things: \
             `init` already runs when the context binds, so leave `manual_lifecycle` \
             out, or drop `auto_lifecycle` to keep `realloc` and `close` explicit",
        ));
    }

    // Instruction-argument typing.
    //
    // Parse the struct-level `#[instruction(name: Type, ...)]` attribute
    // before anything else touches `input.attrs`. we strip it in place
    // so the emitted struct doesn't re-export an attribute with no
    // attached proc-macro (Rust would emit `unknown attribute` otherwise).
    //
    // When non-empty, the declared args are threaded as ordinary Rust
    // parameters into every per-field validator and into the top-level
    // entry points. seed / constraint / owner / address expressions
    // that reference these names compile the same way any other local
    // binding compiles. no magic, no hidden thread-local, no runtime
    // lookup. this is the piece that lets declarative seeds say
    // `seeds = [b"vault", nonce.to_le_bytes().as_ref()]` and have
    // `nonce` resolve to the typed instruction argument.
    let instruction_args = parse_instruction_attr(&mut input.attrs)?;
    let has_instruction_args = !instruction_args.is_empty();

    // Anchor-parity `#[validate]` opt-in. When the author adds
    // `#[validate]` at the struct level, `bind()` calls a
    // user-provided inherent method
    // `fn validate(&self) -> Result<(), ProgramError>` on the bound
    // context struct after every built-in constraint has passed.
    //
    // Why a marker instead of auto-detect: Rust trait dispatch cannot
    // tell "user implemented validate" apart from "user didn't touch
    // it" without specialization. An explicit opt-in keeps the call
    // path honest, and an unset `#[validate]` on a struct that
    // happens to have its own `validate(&self)` is a dead method the
    // compiler warns about, which is the correct failure mode.
    let user_validate = input.attrs.iter().any(|a| a.path().is_ident("validate"));
    input.attrs.retain(|a| !a.path().is_ident("validate"));

    // Prebuilt fragments for the declared instruction args. each one
    // is used in several places in the emitted output (per-field
    // validator signatures, top-level validate/bind signatures, call
    // sites that forward args down), so we compute them once.
    let arg_params: Vec<TokenStream> = instruction_args
        .iter()
        .map(|a| {
            let n = &a.name;
            let t = &a.ty;
            quote! { #n: #t }
        })
        .collect();
    let arg_names: Vec<Ident> = instruction_args.iter().map(|a| a.name.clone()).collect();
    // `_with_args` suffix on the top-level entry points when the user
    // has declared any typed args. this gives callers a distinct symbol
    // and lets us *omit* the args-less `validate`/`bind` entirely when
    // they'd be incomplete (a seed expression that references an arg
    // can't compile without the binding in scope, so silently emitting
    // a half-validated `validate` would be a footgun).
    let top_validate_ident = if has_instruction_args {
        format_ident!("validate_with_args")
    } else {
        format_ident!("validate")
    };
    let top_bind_ident = if has_instruction_args {
        format_ident!("bind_with_args")
    } else {
        format_ident!("bind")
    };

    let name = &input.ident;
    let vis = &input.vis;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    let bound_name = format_ident!("{}Ctx", name);
    let receipt_scope_name = format_ident!("{}ReceiptScope", name);

    let fields = match &mut input.fields {
        Fields::Named(f) => &mut f.named,
        _ => {
            return Err(syn::Error::new_spanned(
                &input,
                "hopper_context requires a struct with named fields",
            ))
        }
    };

    let mut ctx_fields = Vec::new();
    let mut managed_items = Vec::new();
    // The account groups the context takes after its own accounts: fields
    // typed `[G; N]`, `Rest<G, MAX>` or `InTurn<'info, G, MAX>`. They are
    // not account slots, so they never enter `ctx_fields`.
    let mut group_fields: Vec<groups::GroupField> = Vec::new();
    for (i, field) in fields.iter_mut().enumerate() {
        let field_name = field.ident.as_ref().unwrap().clone();
        let field_ty = field.ty.clone();
        reject_reference_wrapped_account(&field_name, &field_ty)?;
        if let Some(group) = groups::classify(&field_name, &field_ty)? {
            if let Some(attr) = field.attrs.iter().find(|attr| {
                attr.path().is_ident("account")
                    || attr.path().is_ident("signer")
                    || attr.path().is_ident("composite")
            }) {
                return Err(syn::Error::new_spanned(
                    attr,
                    format!(
                        "`{field_name}` is a field of account groups. What an account of a \
                         group has to be is declared on the group: put `#[account(..)]` on the \
                         fields of the struct that derives `AccountGroup`"
                    ),
                ));
            }
            if let Some(rest) = group_fields.iter().find(|group| group.takes_the_rest()) {
                return Err(syn::Error::new_spanned(
                    &field_name,
                    format!(
                        "`{}` takes every account the transaction has left, so `{field_name}` \
                         cannot come after it. Declare `{}` last",
                        rest.name, rest.name
                    ),
                ));
            }
            group_fields.push(group);
            continue;
        }
        if let Some(first) = group_fields.first() {
            return Err(syn::Error::new_spanned(
                &field_name,
                format!(
                    "`{field_name}` is declared after the account groups in `{}`. Groups are \
                     bound from the accounts after the context's own, so they are its last \
                     fields",
                    first.name
                ),
            ));
        }
        let mut attr = parse_account_attr(&field.attrs)?;
        if managed {
            managed_items.extend(manage_first_seed(name, &field_name, &field_ty, &mut attr));
        }
        if let Some((namespace, id)) = attr.indexed_page.clone() {
            if attr.seeds.is_some()
                || attr.seeds_fn.is_some()
                || attr.bump.is_some()
                || attr.seeds_program.is_some()
            {
                return Err(syn::Error::new_spanned(
                    &field_name,
                    "indexed_page supplies the canonical seeds, program and bump",
                ));
            }
            let layout = match classify_wrapper(&field_ty) {
                Some(WrapperKind::Account { inner, .. })
                | Some(WrapperKind::InitAccount { inner }) => inner,
                _ => {
                    return Err(syn::Error::new_spanned(
                        &field_ty,
                        "indexed_page requires Account or InitAccount",
                    ))
                }
            };
            attr.seeds = Some(vec![
                syn::parse_quote!(::hopper::hopper_core::placement::INDEX_SEED),
                syn::parse_quote!(&<#layout>::INDEX_ADDRESS_ID),
                syn::parse_quote!(#namespace.address().as_array()),
                syn::parse_quote!(&<#layout>::index_location(#id).0.to_le_bytes()),
            ]);
            attr.bump = Some(BumpSpec::Inferred);
        }
        if attr.composite {
            // A composite field is a nested context, not a single account
            // slot: it must not also carry `#[account(...)]` / `#[signer]`
            // constraints. Those belong on the inner context's own fields
            // and would be silently dropped here.
            let has_slot_attrs = field
                .attrs
                .iter()
                .any(|a| a.path().is_ident("account") || a.path().is_ident("signer"));
            validate_composite_field(&field_name, &field_ty, has_slot_attrs)?;
        } else {
            validate_held_field(&field_name, &field_ty, &mut attr)?;
            // A typed account of this program that lists its seeds and no
            // bump is checked with what the account stores: the seeds of a
            // layout that declares them, or the bump of one that marks a
            // `#[bump]` field. Creation fields take their bump from the
            // instruction or search for it.
            let typed_program_account = matches!(
                classify_wrapper(option_inner_type(&field_ty).unwrap_or(&field_ty)),
                Some(WrapperKind::Account { .. })
            );
            if attr.bump.is_none()
                && !(attr.init || attr.init_if_needed || attr.zero)
                && (attr.stored_seeds || (attr.seeds.is_some() && typed_program_account))
            {
                attr.bump = Some(BumpSpec::StoredField);
            }
            validate_wildcard_seeds(&field_name, &attr)?;
            validate_account_attr(&field_name, &attr)?;
            validate_optional_field(&field_name, &field_ty, &attr)?;
            validate_one_of_field(&field_name, &field_ty, &attr)?;
            validate_migrate_field(&field_name, &field_ty, &attr)?;
            if (!attr.mut_segments.is_empty()
                || !attr.read_segments.is_empty()
                || !attr.tail_segments.is_empty())
                && skips_layout_validation(&field_ty)
            {
                return Err(syn::Error::new_spanned(
                    &field.ty,
                    "segment/tail accessors require a Hopper layout type, not a raw account view",
                ));
            }
            if attr.epoch_migrate && skips_layout_validation(&field_ty) {
                return Err(syn::Error::new_spanned(
                    &field.ty,
                    "`epoch_migrate` requires a Hopper layout type (the epoch chain is                      declared on the layout via `LayoutMigration`), not a raw account view",
                ));
            }
            if attr.epoch_migrate && attr.migrate.is_some() {
                return Err(syn::Error::new_spanned(
                    &field.ty,
                    "`epoch_migrate` cannot combine with `migrate(...)` on one field: the                      cross-version migration stamps the NEW layout's schema epoch directly,                      leaving no pending epoch edges to heal, pick one",
                ));
            }
        }
        field.attrs.retain(|attr| {
            !attr.path().is_ident("account")
                && !attr.path().is_ident("signer")
                && !attr.path().is_ident("composite")
        });
        ctx_fields.push(ContextField {
            name: field_name,
            ty: field_ty,
            attr,
            index: i,
            synthetic: None,
        });
    }

    // A `StateMut` field that is created is created by the context, before
    // it takes the hold. `manual_lifecycle` hands every creation to the
    // handler, which runs after the hold, so the two cannot be combined.
    if context_options.manual_lifecycle {
        if let Some(cf) = ctx_fields.iter().find(|cf| held_init(cf)) {
            return Err(syn::Error::new_spanned(
                &cf.ty,
                format!(
                    "`StateMut<..>` field `{}` is held from the moment the context binds, so \
                     the context has to create it, and `manual_lifecycle` leaves every \
                     creation to the handler. Drop `manual_lifecycle`, or declare the field \
                     `InitAccount<'info, T>`.",
                    cf.name
                ),
            ));
        }
    }

    // A seed that is nothing but the name of an account of this context is
    // that account's address, so `seeds = [SEED, authority]` reads as the
    // layout's own `seeds = [SEED, authority: Address]` does. Written out
    // here once, so every later stage sees the full expression.
    let account_names: Vec<Ident> = ctx_fields.iter().map(|field| field.name.clone()).collect();
    let sources: Vec<_> = ctx_fields
        .iter()
        .map(|f| {
            if f.attr.init
                || f.attr.init_if_needed
                || f.attr.zero
                || f.attr.realloc.is_some()
                || f.attr.migrate.is_some()
                || f.attr.epoch_migrate
                || f.attr.composite
                || option_inner_type(&f.ty).is_some()
            {
                return None;
            }
            match classify_wrapper(&f.ty) {
                Some(WrapperKind::Account { inner, .. }) => Some(inner),
                _ => None,
            }
        })
        .collect();
    for field in ctx_fields.iter_mut() {
        let at_bind = field.attr.init && init_at_bind(field, &context_options);
        if let Some(arg) = &field.attr.seed_pair {
            if !at_bind
                || !held_init(field)
                || field.attr.space.is_some()
                || field.attr.seeds.is_none()
                || !instruction_args.iter().any(|a| {
                    a.name == *arg && matches!(&a.ty,Type::Path(p) if p.path.is_ident("u64"))
                })
            {
                return Err(syn::Error::new(arg.span(),"seed_pair needs a u64 instruction argument and a seeded StateMut init with inferred space"));
            }
        }
        for (pos, seed) in field.attr.seeds.iter_mut().flatten().enumerate() {
            if let Some((role, member, index)) = account_seed_field(seed, &account_names) {
                let Some(ty) = sources[index].as_ref().filter(|_| at_bind) else {
                    return Err(syn::Error::new_spanned(&*seed,
                        "an account field seed needs a bind-time init and an existing typed source account"));
                };
                let size = format_ident!("{}_SIZE", crate::names::plain(member).to_uppercase());
                field.attr.field_seeds.push((
                    pos,
                    syn::parse_quote!({
                        const WIDTH: usize = <#ty>::#size as usize;
                        const _: () = ::core::assert!(WIDTH != 0 && WIDTH <= 32,
                            "a field seed must occupy 1 through 32 wire bytes");
                        let offset = <#ty as ::hopper::__runtime::LayoutContract>::TYPE_OFFSET
                            + ::core::mem::offset_of!(#ty, #member);
                        let bytes = ::hopper::prelude::AccountView::try_borrow(#role)?;
                        *bytes.get(offset..).and_then(|s| s.first_chunk::<WIDTH>())
                            .ok_or(::hopper::__runtime::ProgramError::AccountDataTooSmall)?
                    }),
                ));
                continue;
            }

            let Expr::Path(path) = &*seed else { continue };
            let Some(ident) = path.path.get_ident().filter(|_| path.qself.is_none()) else {
                continue;
            };
            if account_names.contains(ident) {
                *seed = syn::parse_quote!(#ident.address().as_array());
            }
        }
    }

    // The bare identifier `stored` is RESERVED in `bump = ...` position
    // (it selects the account's `#[bump]`-marked field). A declared
    // `#[instruction(stored: u8)]` argument would previously have been
    // captured there as a caller-supplied byte, so the reservation
    // silently changes that context's meaning. Refuse the collision
    // loudly instead: the author must rename the argument or spell the
    // argument form as `bump = (stored)` (a parenthesized expression is
    // never the reserved keyword).
    if instruction_args.iter().any(|a| a.name == "stored") {
        for cf in &ctx_fields {
            if matches!(cf.attr.bump, Some(BumpSpec::StoredField)) {
                return Err(syn::Error::new_spanned(
                    &cf.name,
                    "`bump = stored` is ambiguous here: this context also declares an \
                     `#[instruction(stored: ...)]` argument. The bare identifier `stored` \
                     is reserved for the account's `#[bump]`-marked field; write \
                     `bump = (stored)` to use the instruction argument, or rename it",
                ));
            }
        }
    }

    // ── Composite (nested) contexts: options compose (v2) ─────────────
    //
    // A context that embeds a `#[composite]` field flattens the inner
    // context's slots in place. Since composite v2 the CONTAINER's
    // options compose across the nesting boundary instead of being
    // rejected (the v1 gate): `strict_writes` / `lamports(...)` compose
    // the authority write-set at const time, outer leaves at their
    // flattened const-expr offsets, each inner context's declared ranges
    // spliced with rebased indices (see the write-ranges emission below);
    // `event_cpi`'s two synthetic slots trail the flattened total at
    // const-expr indices; `emit_touch_map` needs no rebasing at all (the
    // emission is dispatcher-side and the touch log already records
    // flattened instruction slots by construction); and `auto_lifecycle`
    // drives the outer's own leaf helpers, whose slots, including every
    // sibling-role lookup (payer, system_program, close/sweep targets,
    // Metaplex roles), are `__HOPPER_BASE + flattened-offset`
    // expressions. What stays restricted is the INNER side: an embedded
    // context must still be a plain validation context (no options, no
    // args, no lifecycle; see `__HOPPER_EMBEDDABLE` below).
    let has_composite = ctx_fields.iter().any(|cf| cf.attr.composite);

    // ── event_cpi: auto-append the two Anchor-parity trailing slots ──
    //
    // The author declares NOTHING: the macro appends the event-authority
    // PDA and the program's own account as real trailing account slots
    // (Anchor's `#[event_cpi]` appends the same two). They count toward
    // `ACCOUNT_COUNT`, are validated at bind (authority: PDA verify via
    // the runtime sha256 loop + bump capture; program: address pin to
    // `ctx.program_id()`), gain `_account()` accessors and schema
    // entries; but they are NOT struct fields, so the typed `accounts`
    // facade skips them (see `accounts_binding_fragments`). Appended
    // last so every user-declared field keeps its index.
    if context_options.event_cpi {
        for reserved in ["event_authority", "event_program"] {
            if ctx_fields.iter().any(|cf| cf.name == reserved) {
                return Err(syn::Error::new_spanned(
                    name,
                    format!(
                        "`event_cpi` auto-appends a trailing `{reserved}` account slot; \
                         rename the declared `{reserved}` field (the macro provides it)"
                    ),
                ));
            }
        }
        // The seed expression is carried on the attr for SCHEMA display
        // only (`bump` stays `None`, so the generic seeds+bump lowering
        // never fires); the actual verification is the dedicated
        // `verify_event_authority` check emitted in the validator loop,
        // which works on-chain (sha256 verify loop) and degrades
        // documented-ly on hosts (no sha256 syscall off-chain).
        ctx_fields.push(ContextField {
            name: format_ident!("event_authority"),
            ty: syn::parse_quote!(AccountView),
            attr: AccountAttr {
                seeds: Some(vec![syn::parse_quote!(
                    ::hopper::__runtime::cpi_event::EVENT_AUTHORITY_SEED
                )]),
                ..AccountAttr::default()
            },
            index: ctx_fields.len(),
            synthetic: Some(SyntheticFieldRole::EventAuthority),
        });
        // `address = *ctx.program_id()` reuses the plain stage-2 address
        // lowering: one compare, and the runtime needs this account in
        // the instruction to resolve the self-CPI target.
        ctx_fields.push(ContextField {
            name: format_ident!("event_program"),
            ty: syn::parse_quote!(AccountView),
            attr: AccountAttr {
                address: Some(syn::parse_quote!(*ctx.program_id())),
                ..AccountAttr::default()
            },
            index: ctx_fields.len(),
            synthetic: Some(SyntheticFieldRole::EventProgram),
        });
    }

    let has_groups = !group_fields.is_empty();
    if let Some(first) = group_fields.first() {
        if let Some(cf) = ctx_fields.iter().find(|cf| cf.attr.composite) {
            return Err(syn::Error::new_spanned(
                &cf.name,
                format!(
                    "a context with account groups (`{}`) does not also nest a context: the \
                     groups are found after the context's own accounts, and a nested context \
                     is bound at an offset fixed when the program compiles. Declare the \
                     accounts of `{}` here",
                    first.name, cf.name
                ),
            ));
        }
        if context_options.strict_writes || context_options.lamports.is_some() {
            return Err(syn::Error::new_spanned(
                &first.name,
                format!(
                    "`strict_writes` and `lamports(..)` declare what may be written account \
                     by account, and the accounts of `{}` are not known until the transaction \
                     arrives. A context with account groups leaves both out",
                    first.name
                ),
            ));
        }
    }

    let accounts_binding = accounts_binding_fragments(
        name,
        &input.generics,
        &ctx_fields,
        &group_fields,
        &context_options,
        &account_names,
    );
    let accounts_field_decl = accounts_binding.field_decl;
    let accounts_init_stmt = accounts_binding.init_stmt;
    let accounts_bound_field = accounts_binding.bound_field;
    let clean_gate = accounts_binding.clean_gate;
    let leaf_bind = accounts_binding.leaf_bind;
    // A simple auto-create has a bounded account list and a single
    // system CPI. Keep richer lifecycles on the ordinary dispatch path.
    let single_create = clean_gate
        && !user_validate
        && !context_options.event_cpi
        && !context_options.emit_touch_map
        && ctx_fields.len() <= 3
        && ctx_fields.iter().filter(|f| f.attr.init).count() == 1
        && ctx_fields.iter().all(|f| {
            f.attr.close.is_none()
                && f.attr.sweep.is_none()
                && !f.attr.init_if_needed
                && match classify_wrapper(&f.ty) {
                    Some(WrapperKind::InitAccount { .. }) => init_at_bind(f, &context_options),
                    Some(WrapperKind::Signer | WrapperKind::Program) => !f.attr.init,
                    _ => false,
                }
        });
    let plain_create = single_create
        && ctx_fields
            .iter()
            .all(|f| f.attr.seeds.is_none() && f.attr.seeds_fn.is_none() && f.attr.bump.is_none());
    let mut owner_hashes = Vec::new();
    let held_creates = ctx_fields.iter().filter(|field| held_init(field)).count();
    // A `Rest` binds its groups after the bound context is built, into the
    // field it is. Empty for every other context, which is then written as
    // it always was.
    let accounts_fill_stmt = accounts_binding.fill_stmt;
    let accounts_bound_mut = if accounts_fill_stmt.is_empty() {
        TokenStream::new()
    } else {
        quote! { mut }
    };
    // Whether the bound context carries the typed accounts: every declared
    // field a wrapper. A choice field binds its variant there.
    let binds_typed_accounts = !accounts_init_stmt.is_empty();
    if let (false, Some(first)) = (binds_typed_accounts, group_fields.first()) {
        return Err(syn::Error::new_spanned(
            &first.name,
            format!(
                "the groups of `{}` are bound into `ctx.accounts`, which a context has when \
                 every account it declares is an account wrapper (`Signer<'info>`, \
                 `StateMut<'info, T>`, `UncheckedAccount<'info>` and the rest) and its only \
                 parameters are lifetimes",
                first.name
            ),
        ));
    }

    // ── Flattened slot offsets (composite / nested contexts) ──────────
    //
    // `local_offsets[i]` is the base-0 flattened start slot of field `i`
    // WITHIN this context: a leaf field occupies one slot, a `#[composite]`
    // field occupies `<Inner>::ACCOUNT_COUNT` slots. For a composite-FREE
    // context every offset is the plain `usize` literal `cf.index`, so the
    // lowering below is byte-identical to the pre-composite one. Once a
    // composite appears, the following offsets become const expressions
    // (`1usize + <Inner>::ACCOUNT_COUNT + ...`) that const-fold at compile
    // time. `account_count_expr` is the matching flattened total.
    //
    // The RUNTIME absolute slot used inside per-field validators and bound
    // accessors is `__HOPPER_BASE + local_offset`, where `__HOPPER_BASE` is
    // a `const` generic that is `0` at the top level (so `0 + k` folds to
    // `k`, preserving the zero-cost top-level lowering) and a concrete
    // literal offset when this context is embedded. `__slot(i)` builds it.
    let hopper_base = format_ident!("__HOPPER_BASE");

    // Trailing `Option<W>` fields may be left out of the transaction
    // entirely (an older client, an optional appended in a later release):
    // a slot that is not there binds `None` exactly like Anchor's
    // program-id filler. Only the trailing run can be omitted, because a
    // missing middle slot would shift every later binding; the required
    // count below is what `bind` and `validate` demand.
    let trailing_optional_count: usize = if has_groups {
        // The groups are read from where the context's own accounts end,
        // so every one of those is passed. An optional account that is
        // absent is the program's own id, as it is in the middle of any
        // context.
        0
    } else {
        ctx_fields
            .iter()
            .rev()
            .take_while(|cf| option_inner_type(&cf.ty).is_some())
            .count()
    };

    let (local_offsets, account_count_expr): (Vec<TokenStream>, TokenStream) = if !has_composite {
        let offsets = ctx_fields
            .iter()
            .map(|cf| {
                let i = cf.index;
                quote! { #i }
            })
            .collect();
        let len = ctx_fields.len();
        (offsets, quote! { #len })
    } else {
        let mut offsets = Vec::with_capacity(ctx_fields.len());
        let mut terms: Vec<TokenStream> = Vec::new();
        for cf in &ctx_fields {
            offsets.push(if terms.is_empty() {
                quote! { 0usize }
            } else {
                quote! { #(#terms)+* }
            });
            if cf.attr.composite {
                // Path form with generic args dropped: the outer's `'info`
                // is not in scope where these const expressions land
                // (`ACCOUNT_COUNT`, the flattened offsets, the delegation
                // turbofishes), so the lifetime must be elided.
                let inner_spec = composite_spec_ty(&cf.ty)?;
                terms.push(quote! { #inner_spec::ACCOUNT_COUNT });
            } else {
                terms.push(quote! { 1usize });
            }
        }
        let total = if terms.is_empty() {
            quote! { 0usize }
        } else {
            quote! { #(#terms)+* }
        };
        (offsets, total)
    };
    let (cpi_slot_items, cpi_slot_spec_items, cpi_slot_bound_items) =
        cpi_slots::generate(name, vis, &ctx_fields, &local_offsets, &account_count_expr)?;
    let ix_key_items = ix_keys::generate(
        name,
        vis,
        &input.generics,
        &ctx_fields,
        &group_fields,
        &instruction_args,
        &local_offsets,
        &account_count_expr,
    )?;

    // Absolute runtime slot for the field at `ctx_fields` position `pos`
    // inside a `__HOPPER_BASE`-parametric scope (validators / accessors).
    let slot_abs = |pos: usize| -> TokenStream {
        let local = &local_offsets[pos];
        quote! { #hopper_base + #local }
    };

    // Anchor-parity sibling binding: given the seed/bump/constraint
    // expressions of ONE field, emit `let <name> = <ctx>.account(<slot>)?;`
    // for every sibling account they reference by name, so those
    // expressions resolve against a borrowed `&AccountView` (supporting
    // `.address()`, `.load::<T>()`, `.is_signer()`, …). Bindings are shared
    // `ctx.account(...)` borrows, so several referenced fields, or a field
    // referencing itself in its own stored-bump expression, never
    // conflict. `ctx_access` is the base path (`ctx` inside a validator,
    // `self.ctx` inside a bind-time lifecycle block).
    let sibling_binds = |exprs: &[TokenStream], ctx_access: &TokenStream| -> TokenStream {
        let mut refs: Vec<(Ident, usize)> = Vec::new();
        for e in exprs {
            collect_field_refs(e.clone(), &ctx_fields, &mut refs);
        }
        let binds = refs.iter().map(|(name, index)| {
            let slot = slot_abs(*index);
            quote! { let #name = #ctx_access.account(#slot)?; }
        });
        quote! { #(#binds)* }
    };

    // Init seeds bind their sibling accounts again before the signing CPI.
    // Keep the original short-lived flag check for those fields.
    let mut init_seed_accounts = Vec::new();
    for field in ctx_fields
        .iter()
        .filter(|field| field.attr.init || field.attr.init_if_needed)
    {
        for seed in field
            .attr
            .seeds
            .iter()
            .flatten()
            .chain(field.attr.seeds_fn.iter())
        {
            collect_field_refs(quote! { #seed }, &ctx_fields, &mut init_seed_accounts);
        }
    }

    // A struct whose only use of the rent is one `init` reads the sysvar
    // without filling the cache; any other reads through the cache, which
    // makes the second read free. A nested context may read it too, so a
    // struct with one keeps the cache.
    let rent_uses = ctx_fields
        .iter()
        .filter(|c| {
            (c.attr.init && c.attr.quoted_rent.is_none())
                || c.attr.init_if_needed
                || c.attr.realloc.is_some()
                || matches!(c.attr.rent_exempt, Some(RentExemptPolicy::Enforce))
                || c.attr.migrate.is_some()
        })
        .count();
    let nests_a_context = ctx_fields.iter().any(|c| c.attr.composite);
    let read_rent = if rent_uses == 1 && !nests_a_context {
        quote! { ::hopper::__runtime::rent::minimum_balance_once }
    } else {
        quote! { ::hopper::__runtime::rent::minimum_balance_live }
    };

    // Whether a seed changes from one account to the next: it mentions an
    // account of this context or an instruction argument. Any other seed is
    // a constant.
    let variable_names: Vec<String> = ctx_fields
        .iter()
        .map(|c| c.name.to_string())
        .chain(arg_names.iter().map(|a| a.to_string()))
        .collect();
    let seed_is_variable =
        |expr: &Expr| -> bool { mentions_any(quote! { #expr }, &variable_names) };

    // Accounts that the stored-seed comparisons of two or more fields name:
    // `treasury` where a member and a proposal both store it. Each such
    // comparison reads the account's address fresh. The compiler would
    // otherwise keep its four words from the first comparison for the
    // second, which in a context of three or four accounts sends them to
    // the stack and back (see `AccountView::data_matches_reread`).
    let twice_compared_accounts: Vec<String> = ctx_fields
        .iter()
        .map(|candidate| candidate.name.to_string())
        .filter(|candidate| {
            ctx_fields
                .iter()
                .filter(|cf| matches!(cf.attr.bump, Some(BumpSpec::StoredField)))
                .filter(|cf| {
                    cf.attr.seeds.iter().flatten().any(|seed| {
                        mentions_any(quote! { #seed }, core::slice::from_ref(candidate))
                    })
                })
                .count()
                >= 2
        })
        .collect();

    // An address a token constraint names. A bare sibling field name is that
    // account's address; any other expression is an `Address`, with the
    // sibling accounts it mentions bound first. Returns the bindings and a
    // `&Address` expression.
    let address_tokens = |expr: &Expr, ctx_access: &TokenStream| -> (TokenStream, TokenStream) {
        match sibling_field_named(expr, &ctx_fields) {
            Some(index) => {
                let slot = slot_abs(index);
                (
                    TokenStream::new(),
                    quote! { #ctx_access.account(#slot)?.address() },
                )
            }
            None => (
                sibling_binds(&[quote! { #expr }], ctx_access),
                quote! { &(#expr) },
            ),
        }
    };
    // One check with the sibling bindings it needs. Without bindings the
    // check is emitted exactly as written.
    let scoped = |binds: TokenStream, check: TokenStream| -> TokenStream {
        if binds.is_empty() {
            check
        } else {
            quote! { { #binds #check } }
        }
    };
    // The token program a creation runs under: SPL Token unless the
    // constraint names another, and never a program that is not one of the
    // two token programs.
    let token_program_tokens = |program: &Option<Expr>,
                                ctx_access: &TokenStream|
     -> (TokenStream, TokenStream) {
        match program {
            None => (
                TokenStream::new(),
                quote! { ::hopper::hopper_runtime::token::TokenProgram::Legacy },
            ),
            Some(expr) => {
                let (binds, address) = address_tokens(expr, ctx_access);
                (
                    binds,
                    quote! {
                        match ::hopper::hopper_runtime::token::TokenProgram::from_address(#address) {
                            ::core::option::Option::Some(program) => program,
                            ::core::option::Option::None => {
                                return ::core::result::Result::Err(
                                    ::hopper::__runtime::ProgramError::IncorrectProgramId,
                                );
                            }
                        }
                    },
                )
            }
        }
    };
    // Statements that leave `__hopper_plan`, the `TokenAccountPlan` a token
    // account or associated token account field describes, in scope.
    let token_plan_tokens =
        |cf: &ContextField, kind: TokenCreation, ctx_access: &TokenStream| -> Result<TokenStream> {
            let (mint, authority, program, family) = match kind {
                TokenCreation::Associated => (
                    &cf.attr.associated_token_mint,
                    &cf.attr.associated_token_authority,
                    &cf.attr.associated_token_token_program,
                    "associated_token",
                ),
                _ => (
                    &cf.attr.token_mint,
                    &cf.attr.token_authority,
                    &cf.attr.token_token_program,
                    "token",
                ),
            };
            let (Some(mint), Some(authority)) = (mint, authority) else {
                return Err(syn::Error::new_spanned(
                    &cf.name,
                    format!("`{family}::mint` and `{family}::authority` are both required"),
                ));
            };
            let mint_index = sibling_field_named(mint, &ctx_fields).ok_or_else(|| {
                syn::Error::new_spanned(
                    mint,
                    format!(
                        "`{family}::mint` on `{}` must name an account field of this context: \
                     creating the account passes the mint itself to the token program, and \
                     an address alone is not enough",
                        cf.name
                    ),
                )
            })?;
            let mint_slot = slot_abs(mint_index);
            let (authority_binds, authority_address) = address_tokens(authority, ctx_access);
            let (program_binds, program_value) = token_program_tokens(program, ctx_access);
            let immutable_owner = cf.attr.ext_immutable_owner;
            Ok(quote! {
                #authority_binds
                #program_binds
                let __hopper_authority: &::hopper::__runtime::Address = #authority_address;
                let __hopper_plan = ::hopper::hopper_runtime::token_account::TokenAccountPlan {
                    program: #program_value,
                    mint: #ctx_access.account(#mint_slot)?,
                    authority: __hopper_authority,
                    immutable_owner: #immutable_owner,
                };
            })
        };
    // Statements that leave `__hopper_program` and `__hopper_config`, the
    // token program and `MintConfig` a mint field describes, in scope.
    let mint_config_tokens = |cf: &ContextField, ctx_access: &TokenStream| -> Result<TokenStream> {
        let (Some(decimals), Some(authority)) = (&cf.attr.mint_decimals, &cf.attr.mint_authority)
        else {
            return Err(syn::Error::new_spanned(
                &cf.name,
                "`mint::decimals` and `mint::authority` are both required",
            ));
        };
        let (authority_binds, authority_address) = address_tokens(authority, ctx_access);
        let (freeze_binds, freeze_value) = match &cf.attr.mint_freeze_authority {
            Some(freeze) => {
                let (binds, address) = address_tokens(freeze, ctx_access);
                (binds, quote! { ::core::option::Option::Some(#address) })
            }
            None => (TokenStream::new(), quote! { ::core::option::Option::None }),
        };
        let (program_binds, program_value) =
            token_program_tokens(&cf.attr.mint_token_program, ctx_access);
        let decimals_binds = sibling_binds(&[quote! { #decimals }], ctx_access);
        Ok(quote! {
            #authority_binds
            #freeze_binds
            #program_binds
            #decimals_binds
            let __hopper_program = #program_value;
            let __hopper_mint_authority: &::hopper::__runtime::Address = #authority_address;
            let __hopper_freeze_authority: ::core::option::Option<&::hopper::__runtime::Address> =
                #freeze_value;
            let __hopper_config = ::hopper::hopper_runtime::token_mint::MintConfig {
                decimals: (#decimals) as u8,
                mint_authority: __hopper_mint_authority,
                freeze_authority: __hopper_freeze_authority,
            };
        })
    };

    // Generate per-field validation functions and collect check descriptions.
    let mut validation_stmts = Vec::new();
    // `bind()`'s copy of the validation sequence. Identical per-field
    // validator CALLS (no code duplication, the same fns `validate()`
    // composes), except the synthetic event-authority slot, whose call
    // is swapped for a direct `verify_event_authority` that BINDS the
    // bump into a local. `validate()` and `bind()` would otherwise each
    // run the sha256 verify loop, ~200+ CU per attempt on-chain, paid
    // twice per event-emitting instruction, and unlike user PDA fields
    // there is no `bump = expr` spelling to store it, so the fuse is the
    // only way an `event_cpi` bind pays for exactly one derivation.
    // Also used for direct PDA fields and embedded contexts whose validated
    // bumps are retained in the binding rather than gathered a second time.
    let mut bind_validation_stmts = Vec::new();
    let mut per_field_validators = Vec::new();
    let mut check_descriptions: Vec<String> = Vec::new();

    // -- Distinct mutable accounts ------------------------------------
    //
    // Two mutable roles bound to one account (`from` and `to` both the
    // same vault) let a handler's sequential writes land on one account
    // without any borrow overlapping, which is the one aliasing the
    // segment borrow registry cannot see (it tracks borrows that are live
    // at the same time). The loader hands a repeated account to the
    // program as one record plus duplicate markers, so on chain two slots
    // alias exactly when their views share the record pointer: one
    // pointer compare per mutable pair, emitted as the first validation
    // statement. A pair the author declared with `dup = other` is the
    // intended alias and is left out (its own check requires the alias);
    // Optional pairs use the same record comparison. Only a failed
    // comparison needs to distinguish a real alias from absent slots.
    // Two statically pinned, unequal addresses cannot alias after their
    // own address checks pass, so their pair is a compile-time condition.
    let (distinct_pairs, specialized_distinct_pairs) = {
        let mutable: Vec<&ContextField> = ctx_fields
            .iter()
            .filter(|cf| alias_plan::writable_leaf(cf))
            .collect();
        let mut pairs = Vec::new();
        let mut specialized_pairs = Vec::new();
        for (i, left) in mutable.iter().enumerate() {
            for right in mutable.iter().skip(i + 1) {
                let declared = left.attr.dup.as_ref() == Some(&right.name)
                    || right.attr.dup.as_ref() == Some(&left.name);
                if declared {
                    continue;
                }
                let a = slot_abs(left.index);
                let b = slot_abs(right.index);
                // If both slots are optional, probe the later one on
                // failure: an omitted earlier slot implies that it too is
                // omitted. A required slot is covered by the count check.
                let optional_slot = if option_inner_type(&right.ty).is_some() {
                    Some(b.clone())
                } else if option_inner_type(&left.ty).is_some() {
                    Some(a.clone())
                } else {
                    None
                };
                let may_alias = alias_plan::may_alias_conditions(left, right);
                if optional_slot.is_some() || !may_alias.is_empty() {
                    specialized_pairs.push((a, b, optional_slot, may_alias));
                } else {
                    pairs.push(quote! { (#a, #b) });
                }
            }
        }
        (pairs, specialized_pairs)
    };
    if !distinct_pairs.is_empty() {
        // One pair (the common `from`/`to` shape) is a direct compare; a
        // larger context shares one loop over a static pair table.
        let distinct_stmt = if distinct_pairs.len() == 1 {
            let only = &distinct_pairs[0];
            quote! { ctx.require_distinct_pair #only?; }
        } else {
            quote! {
                ctx.require_distinct_slots(&[ #(#distinct_pairs),* ])?;
            }
        };
        validation_stmts.push(distinct_stmt.clone());
        bind_validation_stmts.push(distinct_stmt);
        check_descriptions.push(
            "mutable accounts are distinct: one account cannot fill two mutable roles \
             unless a `dup` declaration names the alias"
                .to_string(),
        );
    }
    if !specialized_distinct_pairs.is_empty() {
        let checks = specialized_distinct_pairs
            .iter()
            .map(|(a, b, optional_slot, may_alias)| {
                let compare = if let Some(optional_slot) = optional_slot {
                    // A successful record comparison already proves
                    // distinctness. On failure, a single presence check
                    // distinguishes a real alias from absent optionals.
                    quote! {
                        if let ::core::result::Result::Err(__hopper_alias_error) =
                            ctx.require_distinct_pair(#a, #b)
                        {
                            match ctx.account(#optional_slot) {
                                ::core::result::Result::Ok(__hopper_optional)
                                    if __hopper_optional.address() != ctx.program_id() =>
                                {
                                    return ::core::result::Result::Err(__hopper_alias_error);
                                }
                                _ => {}
                            }
                        }
                    }
                } else {
                    quote! { ctx.require_distinct_pair(#a, #b)?; }
                };
                if may_alias.is_empty() {
                    compare
                } else {
                    // Unequal pinned addresses, or layouts whose header checks
                    // no account passes together, prove the accepted accounts
                    // distinct. The guard stays when every condition holds.
                    quote! { if #(#may_alias)&&* { #compare } }
                }
            });
        let distinct_stmt = quote! { #(#checks)* };
        validation_stmts.push(distinct_stmt.clone());
        bind_validation_stmts.push(distinct_stmt);
        check_descriptions.push(
            "mutable roles with specialized address, layout or presence checks must be distinct \
             unless a `dup` declaration names the alias; unequal fixed addresses and distinct \
             checked layouts prove distinctness, and omitted optionals and program-id fillers \
             are absent"
                .to_string(),
        );
    }
    let alias_role_summary = alias_plan::leaf_summary(&ctx_fields, &local_offsets);
    let cross_alias_validator = alias_plan::cross_validator(name, &ctx_fields, &local_offsets)?;
    let (layout_table, bound_seed_rules) =
        alias_plan::layout_table(&ctx_fields, &groups::layout_rows(&group_fields), managed)?;
    if has_composite {
        let cross_check = quote! { Self::__hopper_validate_cross_aliases(ctx)?; };
        validation_stmts.push(cross_check.clone());
        bind_validation_stmts.push(cross_check);
        check_descriptions.push(
            "mutable roles in different composite groups must be distinct unless a declared \
             duplicate names the same role; fixed unequal addresses and distinct checked \
             layouts need no comparison"
                .to_string(),
        );
    }
    // Lazy-migration pre-steps (`migrate(from = Old, with = path)`), one
    // per migrate field in declaration order. Spliced into `bind()` BEFORE
    // its validation fragment, never into `validate()` (read-only),
    // so the account is upgraded in place before any validator sees it.
    let mut migration_stmts: Vec<TokenStream> = Vec::new();

    // Direct and composite binds retain the bumps returned by validation.
    // Only PDA fields have bump entries; optional PDAs carry Option<u8>
    // because every u8, including zero, can be a valid bump.
    let mut bump_entries: Vec<(Ident, TokenStream)> = Vec::new();
    let mut fused_bump_fields: Vec<Ident> = Vec::new();
    let mut optional_bump_fields: Vec<Ident> = Vec::new();
    // Whether `bind()` leaves some choice field's variants to the
    // construction of the typed accounts. It then has to run its own
    // sequence of validators, not the standalone `validate()`.
    let mut binds_a_choice = false;
    // Composite (nested) fields, collected in declaration order. Each is
    // lowered into: (1) an inner-context validation delegation at its
    // flattened offset (pushed into `validation_stmts` / `bind_validation_stmts`
    // right here so error precedence follows field order), (2) a nested
    // `Bumps` slot, (3) an inner-access method on the bound context, and
    // (4) a compile-time embeddability assertion. `(field, offset_expr)`.
    let mut composite_fields: Vec<(&ContextField, TokenStream)> = Vec::new();

    for cf in &ctx_fields {
        // Composite (nested) fields are not individual account slots: they
        // delegate to the inner context's own validators at the flattened
        // offset. `<Inner>::validate_at::<{offset}>(ctx)` runs the inner's
        // full validation with every slot rebased. A composite-container is
        // always top-level (base 0, nesting a container inside another is
        // rejected via `__HOPPER_EMBEDDABLE`), so the offset is a concrete
        // const expression and the turbofish needs no `generic_const_exprs`.
        if cf.attr.composite {
            let inner_spec = composite_spec_ty(&cf.ty)?;
            let local = &local_offsets[cf.index];
            let offset_expr = quote! { #hopper_base + #local };
            composite_fields.push((cf, offset_expr.clone()));
            validation_stmts.push(quote! {
                #inner_spec::__hopper_validate_sited_at::<{ #offset_expr }, __HOPPER_SITE>(ctx)?;
            });
            let bound_bump = format_ident!("__hopper_validated_bump_{}", cf.name);
            bind_validation_stmts.push(quote! {
                let #bound_bump =
                    #inner_spec::__hopper_gather_sited_at::<{ #offset_expr }, __HOPPER_SITE>(ctx)?;
            });
            continue;
        }
        let idx = cf.index;
        // Absolute runtime slot inside the `__HOPPER_BASE`-parametric
        // per-field validator: `__HOPPER_BASE + <flattened local offset>`.
        // `idx` (a plain `usize`) stays the base-0 field index used only in
        // human-readable descriptions and the `constraint` error code.
        // `let _ = &slot;` pins it as used even for a checkless raw-view
        // field, which emits an empty validator body.
        let slot = slot_abs(cf.index);
        let _ = &slot;
        let field_name = &cf.name;
        let validate_fn = format_ident!("validate_{}", field_name);
        let mut field_checks = Vec::new();
        // The name the next check of this field is known by. A program
        // built with the runtime's `check-logs` feature logs it when that
        // check refuses. `name_checks` folds each mark into the check that
        // follows it before the validator is assembled.
        let role_label = crate::names::plain(field_name);
        let check_site = format!("{}.{}", name, role_label);
        let mark = |rule: &str| -> TokenStream {
            let line = format!("{check_site} failed: {rule}");
            let marker = format_ident!("{}", CHECK_NAME_MARK);
            quote! { #marker #line }
        };
        // Where this field's check descriptions begin, so the optional
        // gate below can prepend its own entry after the fact.
        let desc_start = check_descriptions.len();

        // ── event_cpi synthetic authority (auto-appended) ──────────────
        //
        // The event-authority slot verifies against the PDA of
        // `EVENT_AUTHORITY_SEED` under the executing program id and
        // yields its bump. Verification runs through the dedicated
        // runtime helper rather than the generic `seeds`+`bump` lowering
        // because (a) on-chain the helper uses the sha256-only verify
        // loop (`find_and_verify_pda`, ~200 CU at bump 255, the
        // cheapest verify path in the repo, no `create_program_address`
        // syscalls) and (b) the generic lowering's
        // `::hopper::pda::find_program_address` does not exist on host
        // targets, which would make every `event_cpi` context
        // host-uncompilable. The same helper backs the `Bumps` gather,
        // so `emit_event_cpi` signs with a stored bump.
        if cf.synthetic == Some(SyntheticFieldRole::EventAuthority) {
            field_checks.push(mark("event authority"));
            field_checks.push(quote! {
                let _ = ::hopper::__runtime::cpi_event::verify_event_authority(
                    ctx.account(#slot)?,
                    ctx.program_id(),
                )?;
            });
            check_descriptions.push(format!(
                "accounts[{}] ({}) must be the event-authority PDA \
                 (seeds [b\"__hopper_event_authority\"], sha256 verify loop on-chain)",
                idx, field_name
            ));
            // The gather expression is a LOCAL read: `bind()`'s fused
            // validation sequence (see `bind_validation_stmts`) already
            // ran the one-and-only `verify_event_authority` and bound
            // its bump to this local, so the `Bumps` struct costs no
            // second derivation. (Bump gathers only ever appear inside
            // `bind()`, where the local is in scope.)
            bump_entries.push((field_name.clone(), quote! { __hopper_event_authority_bump }));
        }

        // Deterministic validation ordering.
        //
        // 1. presence (handled by `require_accounts` at top of validate())
        // 2. signer / mut / owner / executable / address
        // 3. duplicate-writable / signer rules
        // 4. PDA derivation
        // 5. init / realloc / close preconditions
        // 6. custom `constraint = expr`
        //
        // We accumulate checks into `field_checks` in that order so the
        // emitted error always points at the most specific reason first.

        // Wrapper-type auto-promotion.
        //
        // If the field type is a Hopper-owned wrapper
        // (`Signer<'info>`, `Account<'info, T>`,
        // `InitAccount<'info, T>`, `Program<'info, P>`), emit the
        // wrapper-specific checks first. Attribute-based constraints
        // layer on top of the wrapper-derived defaults. both paths
        // compose, neither overrides.
        //
        // ── Optional accounts (Anchor ≥ 0.26 parity) ───────────────────
        //
        // An `Option<W>` field follows Anchor's optional-account calling
        // convention: an ABSENT account is passed as the executing
        // program's own id in that slot. Classification and check
        // emission below run against the INNER type `W`, and the wrap
        // just before validator assembly gates every accumulated check
        // for the field behind one `slot address != program id` compare.
        // `validate_optional_field` already rejected illegal shapes
        // (nested `Option`, lifecycle targets, segment lists,
        // non-wrapper inners), so `effective_ty` is a plain wrapper or
        // `AccountView` here.
        let option_inner = option_inner_type(&cf.ty);
        let is_optional = option_inner.is_some();
        // Retain the exact value checked by validation. Besides avoiding a
        // second search/read, this prevents an explicit bump expression from
        // being evaluated again with a different result during bind.
        let fuse_bump =
            cf.attr.seeds_fn.is_some() || (cf.attr.seeds.is_some() && cf.attr.bump.is_some());
        let bump_ty = if is_optional {
            quote! { ::core::option::Option<u8> }
        } else {
            quote! { u8 }
        };
        let fused_validate_fn = format_ident!("__hopper_validate_{}_and_bump", field_name);
        let bound_bump = format_ident!("__hopper_validated_bump_{}", field_name);
        if fuse_bump {
            fused_bump_fields.push(field_name.clone());
            if is_optional {
                optional_bump_fields.push(field_name.clone());
            }
        }
        let effective_ty: &Type = option_inner.unwrap_or(&cf.ty);
        let wrapper = classify_wrapper(effective_ty);
        let wrapper_is_signer = matches!(wrapper, Some(WrapperKind::Signer));
        let wrapper_is_init = matches!(wrapper, Some(WrapperKind::InitAccount { .. }));
        // The has_layout / layout_ty computation below resolves
        // `Account<'info, T>` → `T` so `load::<T>()` targets the
        // right layout.
        if let Some(WrapperKind::Program) = &wrapper {
            // Program<'info, P>. require address == P::ID + executable.
            // P is the last type arg of the path.
            if let Type::Path(TypePath { path, .. }) = effective_ty {
                if let Some(segment) = path.segments.last() {
                    if let syn::PathArguments::AngleBracketed(args) = &segment.arguments {
                        if let Some(program_ty) = args.args.iter().find_map(|arg| {
                            if let syn::GenericArgument::Type(t) = arg {
                                Some(t.clone())
                            } else {
                                None
                            }
                        }) {
                            field_checks.push(mark("program address"));
                            field_checks.push(quote! {
                                if ctx.account(#slot)?.address()
                                    != &<#program_ty as ::hopper::__runtime::ProgramId>::ID
                                {
                                    return ::core::result::Result::Err(
                                        ::hopper::__runtime::ProgramError::IncorrectProgramId
                                    );
                                }
                                // The address above is the whole check for
                                // a builtin: the runtime keeps its account
                                // executable. The constant folds the test
                                // away for those and leaves it for the rest.
                                if !<#program_ty as ::hopper::__runtime::ProgramId>::BUILTIN
                                    && !ctx.account(#slot)?.executable()
                                {
                                    return ::core::result::Result::Err(
                                        ::hopper::__runtime::ProgramError::InvalidAccountData
                                    );
                                }
                            });
                            check_descriptions.push(format!(
                                "accounts[{}] ({}) must be the declared program (address + executable pin)",
                                idx, field_name
                            ));
                        }
                    }
                }
            }
        }
        if let Some(WrapperKind::Interface { spec }) = &wrapper {
            field_checks.push(mark("interface program"));
            field_checks.push(quote! {
                if !<#spec as ::hopper::__runtime::InterfaceSpec>::contains(
                    ctx.account(#slot)?.address()
                ) {
                    return ::core::result::Result::Err(
                        ::hopper::__runtime::ProgramError::IncorrectProgramId
                    );
                }
                if !ctx.account(#slot)?.executable() {
                    return ::core::result::Result::Err(
                        ::hopper::__runtime::ProgramError::InvalidAccountData
                    );
                }
            });
            check_descriptions.push(format!(
                "accounts[{}] ({}) must be one of the declared interface programs (address set + executable pin)",
                idx, field_name
            ));
        }
        if let Some(WrapperKind::InterfaceAccount { inner }) = &wrapper {
            field_checks.push(mark("interface owner and layout"));
            field_checks.push(quote! {
                let _ = ::hopper::prelude::InterfaceAccount::<#inner>::try_new(
                    ctx.account(#slot)?
                )?;
            });
            check_descriptions.push(format!(
                "accounts[{}] ({}) owner must belong to its declared interface and match the Hopper layout header",
                idx, field_name
            ));
        }
        if let Some(WrapperKind::ExternalAccount { inner }) = &wrapper {
            field_checks.push(mark("external account"));
            field_checks.push(quote! {
                let _ = ::hopper::prelude::ExternalAccount::<#inner>::try_new(
                    ctx.account(#slot)?
                )?;
            });
            check_descriptions.push(format!(
                "accounts[{}] ({}) must satisfy its declared external account adapter",
                idx, field_name
            ));
        }
        if let Some(WrapperKind::SystemAccount) = &wrapper {
            field_checks.push(mark("System owner"));
            field_checks.push(quote! {
                ctx.account(#slot)?.check_owned_by(&::hopper::prelude::SystemId::ID)?;
            });
            check_descriptions.push(format!(
                "accounts[{}] ({}) must be owned by the System Program",
                idx, field_name
            ));
        }

        // -- Stage 2: signer / mut / address / owner / layout -------------
        //
        // Keep permission checks in field order. The generic helper takes
        // literal requirements so it can specialize a packed header check
        // and preserve signer-first errors. A creation target that needs
        // only write permission can use the direct byte check below.

        let needs_signer = cf.attr.is_signer || wrapper_is_signer;
        let needs_writable = cf.attr.is_mut
            || !cf.attr.mut_segments.is_empty()
            || !cf.attr.tail_segments.is_empty()
            || cf.attr.epoch_migrate;
        // A `StateMut` field is held for writing once every field has been
        // validated, and that hold needs the account unborrowed. Testing
        // "unborrowed" here, in the same masked compare as the writable
        // flag, costs nothing more than the flag test, and it lets the
        // compiler drop the borrow test the layout check below would make.
        // A field the context creates is empty until then and keeps the
        // plain test.
        let held_for_writing = !is_optional
            && !needs_signer
            && !cf.attr.init
            && !cf.attr.init_if_needed
            && field_hold(&cf.ty) == Some(Hold::Exclusive);
        if held_for_writing {
            field_checks.push(mark("mut"));
            let guard = if init_seed_accounts.iter().any(|(_, slot)| *slot == idx) {
                quote! { check_writable_unborrowed }
            } else {
                quote! { check_writable_unborrowed_packed }
            };
            field_checks.push(quote! {
                ctx.account(#slot)?.#guard()?;
            });
            check_descriptions.push(format!(
                "accounts[{}] ({}) must be writable",
                idx, field_name
            ));
        } else if needs_signer || needs_writable {
            field_checks.push(mark(match (needs_signer, needs_writable) {
                (true, true) => "signer and mut",
                (true, false) => "signer",
                _ => "mut",
            }));
            field_checks.push(match &wrapper {
                // A variant that writes tests the writable flag itself, in
                // the compare that also finds the account unborrowed. The
                // enum knows whether every variant does, and then the field
                // makes no second test.
                Some(WrapperKind::OneOf { choice }) => {
                    let choice = with_inferred_lifetimes(quote!(#choice));
                    quote! {
                        ::hopper::__runtime::check_choice_flags::<
                            #choice,
                            #needs_signer,
                            #needs_writable,
                        >(ctx.account(#slot)?)?;
                    }
                }
                // A plain creation target needs one write permission. Its
                // signer bit is read separately if a PDA must be verified.
                // Keep the named check here, before the empty-data test.
                _ if cf.attr.init && needs_writable && !needs_signer => quote! {
                    ctx.account(#slot)?.require_writable()?;
                },
                _ => quote! {
                    ctx.account(#slot)?.expect_signer_writable(#needs_signer, #needs_writable)?;
                },
            });
            if needs_signer {
                check_descriptions.push(format!(
                    "accounts[{}] ({}) must be a signer",
                    idx, field_name
                ));
            }
            if needs_writable {
                check_descriptions.push(format!(
                    "accounts[{}] ({}) must be writable",
                    idx, field_name
                ));
            }
        }
        if cf.attr.executable {
            // Anchor-parity `executable` keyword. Routes through
            // AccountView::check_executable which returns an error
            // when the `executable` flag on the loader-provided
            // account header is unset.
            field_checks.push(mark("executable"));
            field_checks.push(quote! {
                ctx.account(#slot)?.check_executable()?;
            });
            check_descriptions.push(format!(
                "accounts[{}] ({}) must be executable (deployed BPF program)",
                idx, field_name
            ));
        }
        if let Some(policy) = cf.attr.rent_exempt {
            match policy {
                RentExemptPolicy::Enforce => {
                    // Anchor-parity `rent_exempt = enforce`. Requires
                    // `lamports() >= Rent::minimum_balance(data_len)`.
                    // Uses the runtime helper that reads the Rent
                    // sysvar lazily - the check is explicit, not a
                    // heuristic.
                    field_checks.push(mark("rent exemption"));
                    field_checks.push(quote! {
                        ::hopper::hopper_runtime::rent::check_rent_exempt(
                            ctx.account(#slot)?,
                        )?;
                    });
                    check_descriptions.push(format!(
                        "accounts[{}] ({}) must be rent-exempt (lamports >= Rent::minimum_balance(data_len))",
                        idx, field_name
                    ));
                }
                RentExemptPolicy::Skip => {
                    // `rent_exempt = skip` is an explicit acknowledgment
                    // that the caller is handling rent-exemption through
                    // a different pathway. Emits no check; only records
                    // the intent in the schema so auditors can see it.
                    check_descriptions.push(format!(
                        "accounts[{}] ({}) rent-exemption intentionally skipped (rent_exempt = skip)",
                        idx, field_name
                    ));
                }
            }
        }
        if let Some(addr_expr) = &cf.attr.address {
            // `address = k @ MyError::X`: an @-named error resolves to
            // `(#err).into()` (feeding #[hopper::error_code] invariant
            // metadata); without `@` the generic error is unchanged.
            let addr_err = match &cf.attr.address_err {
                Some(e) => quote! { (#e).into() },
                None => quote! { ::hopper::__runtime::ProgramError::InvalidAccountData },
            };
            field_checks.push(mark("address"));
            field_checks.push(quote! {
                if ctx.account(#slot)?.address() != &(#addr_expr) {
                    return ::core::result::Result::Err(#addr_err);
                }
            });
            check_descriptions.push(format!(
                "accounts[{}] ({}) address must match `address = ...`",
                idx, field_name
            ));
        }
        let owner_expr = cf.attr.owner.clone();
        let owner_any = cf.attr.owner_any.clone();
        // Optional Anchor `owner = expr @ Err` override. When present the
        // owner check returns `(#err).into()` on mismatch; when absent the
        // generic `?`-propagated error path is emitted byte-unchanged.
        let owner_err = cf.attr.owner_err.clone();
        // Wrapper-aware layout handling:
        //   Account<'info, T>     → layout = T, has_layout = true
        //   InitAccount<'info, T> → has_layout = false at validate time
        //   Signer/Program/raw    → has_layout = false
        //   Plain T               → has_layout from skips_layout_validation
        let (has_layout, layout_ty): (bool, Option<Type>) = match &wrapper {
            Some(WrapperKind::Account { inner, .. }) => (true, Some(inner.clone())),
            Some(WrapperKind::InitAccount { .. })
            | Some(WrapperKind::Signer)
            | Some(WrapperKind::Program)
            | Some(WrapperKind::Interface { .. })
            | Some(WrapperKind::InterfaceAccount { .. })
            | Some(WrapperKind::ExternalAccount { .. })
            | Some(WrapperKind::UncheckedAccount)
            | Some(WrapperKind::SystemAccount)
            | Some(WrapperKind::OneOf { .. }) => (false, None),
            // Unreachable: `wrapper` classifies `effective_ty`, which is
            // already the unwrapped inner type for `Option<..>` fields.
            Some(WrapperKind::Optional { .. }) => (false, None),
            None => {
                // `effective_ty` (not `cf.ty`) so an `Option<AccountView>`
                // field resolves like the raw view it wraps instead of
                // an opaque layout named `Option`. Required fields are
                // unchanged: `effective_ty` aliases `cf.ty` for them.
                let h = !skips_layout_validation(effective_ty);
                (h, if h { Some(effective_ty.clone()) } else { None })
            }
        };

        // For `init` accounts the account hasn't been created yet, so we
        // skip the owner+load step. the `init_{field}()` lifecycle
        // helper will allocate and write the header later. `init_if_needed`
        // is conditional: empty slots are allowed through binding for
        // creation, while nonempty slots are owner-checked and layout-checked
        // before the handler receives a typed wrapper. Other cases
        // (including `zero`) assume the account already exists. The same
        // reasoning applies when the field is typed as `InitAccount<T>`.
        let is_init_field = cf.attr.init || wrapper_is_init;
        // Set only where the exact header check is emitted, and compared
        // with the alias plan's own reading of the field below.
        let mut exact_header_check = false;
        if has_layout && cf.attr.init_if_needed && !is_init_field {
            let field_ty = layout_ty.as_ref().unwrap_or(&cf.ty);
            let owner_check = if !owner_any.is_empty() {
                let ids = owner_any.iter().map(|expr| quote! { &(#expr) });
                quote! {
                    __hopper_account.check_owned_by_any(&[ #(#ids),* ])?;
                }
            } else if let Some(expr) = &owner_expr {
                match &owner_err {
                    Some(e) => quote! {
                        if __hopper_account.check_owned_by(&(#expr)).is_err() {
                            return ::core::result::Result::Err((#e).into());
                        }
                    },
                    None => quote! {
                        __hopper_account.check_owned_by(&(#expr))?;
                    },
                }
            } else {
                quote! {
                    __hopper_account.check_owned_by(ctx.program_id())?;
                }
            };
            field_checks.push(mark(
                "init_if_needed, owner and layout of an existing account",
            ));
            field_checks.push(quote! {
                let __hopper_account = ctx.account(#slot)?;
                if __hopper_account.data_len() > 0 {
                    #owner_check
                    __hopper_account.check_loadable::<#field_ty>()?;
                }
            });
            check_descriptions.push(format!(
                "accounts[{}] ({}) may be empty for init_if_needed; if nonempty, owner matches and {} header is valid",
                idx,
                field_name,
                type_ident(field_ty)
                    .map(|i| i.to_string())
                    .unwrap_or_default()
            ));
        } else if has_layout && !is_init_field {
            let field_ty = layout_ty.as_ref().unwrap_or(&cf.ty);
            let owner_check = if !owner_any.is_empty() {
                let ids = owner_any.iter().map(|expr| quote! { &(#expr) });
                quote! {
                    ctx.account(#slot)?.check_owned_by_any(&[ #(#ids),* ])?;
                }
            } else if let Some(expr) = &owner_expr {
                match &owner_err {
                    Some(e) => quote! {
                        if ctx.account(#slot)?.check_owned_by(&(#expr)).is_err() {
                            return ::core::result::Result::Err((#e).into());
                        }
                    },
                    None => quote! {
                        ctx.account(#slot)?.check_owned_by(&(#expr))?;
                    },
                }
            } else {
                quote! {
                    ctx.account(#slot)?.check_owned_by(ctx.program_id())?;
                }
            };
            // `zero` fields are allocated but deliberately NOT yet stamped
            // with a layout header, so the typed `load` would reject them.
            // Owner is still pinned; the zero-discriminator check itself is
            // emitted with the lifecycle preconditions below.
            //
            // `migrate(from = Old, ...)` fields widen the header check to
            // EITHER version, "would bind accept this set?" semantics for
            // the read-only `validate()` surface. Each arm is the FULL
            // `validate_header` identity (disc / version / layout_id /
            // epoch), never a partial sniff, and the Old arm additionally
            // requires the allocation to already fit the New shape (the
            // same `required_len` gate `migrate_layout` enforces during
            // bind, since resizing is `realloc`'s job). Anything that is
            // neither version surfaces the New layout's own validation
            // error, unchanged.
            let load_check = if cf.attr.zero {
                TokenStream::new()
            } else if let Some((from_ty, _)) = &cf.attr.migrate {
                // With `resize = grow|fit`, bind's crank grows the
                // allocation itself, so the read-only "would bind accept
                // this set?" surface must not demand that the Old
                // allocation already fits New. Without resize, it must
                // (in-place migration cannot grow).
                let fit_clause = if cf.attr.migrate_resize_fit.is_some() {
                    quote! { false }
                } else {
                    quote! {
                        __hopper_migrate_data.len()
                            < <#field_ty as ::hopper::__runtime::LayoutContract>::required_len()
                    }
                };
                quote! {
                    // A layout that declares its seeds takes over only an
                    // account whose old layout declares the same ones, and
                    // one that keeps one account per set of seeds does not
                    // take over accounts created at any bump.
                    const _: () = ::core::assert!(
                        ::hopper::__runtime::layout::migration_keeps_seeds::<#from_ty, #field_ty>(),
                        "`migrate`: the new layout declares seeds its old layout does not, or \
                         drops `any_bump` where the old layout had it. An account that was not \
                         created at those seeds cannot become one that stores them, and one \
                         created at any bump cannot become one whose bump is the canonical one"
                    );
                    {
                        let __hopper_migrate_data = ctx.account(#slot)?.try_borrow()?;
                        if let ::core::result::Result::Err(__hopper_new_err) =
                            <#field_ty as ::hopper::__runtime::LayoutContract>::validate_header(
                                &__hopper_migrate_data,
                            )
                        {
                            if <#from_ty as ::hopper::__runtime::LayoutContract>::validate_header(
                                &__hopper_migrate_data,
                            )
                            .is_err()
                                || #fit_clause
                            {
                                return ::core::result::Result::Err(__hopper_new_err);
                            }
                        }
                    }
                }
            } else if cf.attr.epoch_migrate {
                // Widened header check, "would bind accept this set?"
                // semantics: a stale-but-healable epoch (exact identity,
                // lagging epoch, the SAME shared predicate bind's crank
                // uses) is accepted read-only; everything else surfaces
                // the layout's own validation error, unchanged.
                quote! {
                    {
                        let __hopper_epoch_data = ctx.account(#slot)?.try_borrow()?;
                        if let ::core::result::Result::Err(__hopper_epoch_err) =
                            <#field_ty as ::hopper::__runtime::LayoutContract>::validate_header(
                                &__hopper_epoch_data,
                            )
                        {
                            if ::hopper::migration::validate_header_for_epoch_migration::<#field_ty>(
                                &__hopper_epoch_data,
                            )
                            .is_err()
                            {
                                return ::core::result::Result::Err(__hopper_epoch_err);
                            }
                        }
                    }
                }
            } else if held_for_writing {
                exact_header_check = true;
                quote! {
                    // SAFETY: this field's `check_writable_unborrowed` ran
                    // above and found nothing borrowing the account. Between
                    // there and here are only this field's address and owner
                    // constraints, expressions whose borrows end with them,
                    // so no mutable borrow of the account is active now.
                    unsafe {
                        ctx.account(#slot)?.check_loadable_unborrowed::<#field_ty>()?;
                    }
                }
            } else {
                exact_header_check = true;
                quote! { ctx.account(#slot)?.check_loadable::<#field_ty>()?; }
            };
            field_checks.push(mark("owner and layout"));
            field_checks.push(quote! {
                #owner_check
                #load_check
            });
            check_descriptions.push(if cf.attr.zero {
                format!(
                    "accounts[{}] ({}) owner matches (layout load deferred: `zero` field is not yet initialized)",
                    idx, field_name
                )
            } else if let Some((from_ty, _)) = &cf.attr.migrate {
                format!(
                    "accounts[{}] ({}) owner matches; header is a valid {}, or a fully-valid {} \
                     lazy-migration source whose allocation already fits {} (bind migrates it in \
                     place before validation)",
                    idx,
                    field_name,
                    type_ident(field_ty)
                        .map(|i| i.to_string())
                        .unwrap_or_default(),
                    type_ident(from_ty)
                        .map(|i| i.to_string())
                        .unwrap_or_default(),
                    type_ident(field_ty)
                        .map(|i| i.to_string())
                        .unwrap_or_default()
                )
            } else if cf.attr.epoch_migrate {
                format!(
                    "accounts[{}] ({}) owner matches; header is a valid {}, or the same                      identity at a LAGGING schema epoch (bind heals it through the declared                      LayoutMigration chain before validation; leading epochs are refused)",
                    idx,
                    field_name,
                    type_ident(field_ty)
                        .map(|i| i.to_string())
                        .unwrap_or_default()
                )
            } else {
                format!(
                    "accounts[{}] ({}) owner matches, valid {} header",
                    idx,
                    field_name,
                    type_ident(field_ty)
                        .map(|i| i.to_string())
                        .unwrap_or_default()
                )
            });
        } else if !has_layout {
            // For raw AccountView fields, still honor an explicit
            // `owner = expr` / `owner_any = [..]` even without a layout header.
            if !owner_any.is_empty() {
                let ids = owner_any.iter().map(|expr| quote! { &(#expr) });
                field_checks.push(mark("owner_any"));
                field_checks.push(quote! {
                    ctx.account(#slot)?.check_owned_by_any(&[ #(#ids),* ])?;
                });
                check_descriptions.push(format!(
                    "accounts[{}] ({}) owner must match one of `owner_any = [..]`",
                    idx, field_name
                ));
            } else if let Some(expr) = &owner_expr {
                field_checks.push(mark("owner"));
                field_checks.push(match &owner_err {
                    Some(e) => quote! {
                        if ctx.account(#slot)?.check_owned_by(&(#expr)).is_err() {
                            return ::core::result::Result::Err((#e).into());
                        }
                    },
                    None => quote! {
                        ctx.account(#slot)?.check_owned_by(&(#expr))?;
                    },
                });
                check_descriptions.push(format!(
                    "accounts[{}] ({}) owner must match `owner = ...`",
                    idx, field_name
                ));
            }
        }
        // A choice: some variant of the enum has to admit the account.
        // `choice_admit_at` is where the check sits among this field's, so
        // `bind()` can leave it out when it binds the variant itself.
        let mut choice_admit_at: Option<usize> = None;
        if let Some(WrapperKind::OneOf { choice }) = &wrapper {
            let choice = with_inferred_lifetimes(quote!(#choice));
            // The instruction's write set, its keys and its alias checks
            // are written from what the field declares, before any variant
            // is known. So a variant that writes needs the field declared
            // writable, and that is settled when the program compiles.
            let needs_mut = format!(
                "`{}` binds as one of the account types `{}` declares, and one of them takes \
                 the account for writing (a `StateMut` variant): declare the field \
                 `#[account(mut)]`",
                field_name,
                quote!(#choice).to_string().replace(' ', "")
            );
            choice_admit_at = Some(field_checks.len());
            field_checks.push(mark(CHOICE_RULE));
            field_checks.push(quote! {
                const _: () = ::core::assert!(
                    !<#choice as ::hopper::__runtime::AccountChoice<'_>>::WRITES
                        || #needs_writable,
                    #needs_mut
                );
                <#choice as ::hopper::__runtime::AccountChoice<'_>>::admit(
                    ctx.account(#slot)?,
                    ctx.program_id(),
                )?;
            });
            check_descriptions.push(format!(
                "accounts[{}] ({}) must be one of the account types `{}` declares, tried in \
                 the order written",
                idx,
                field_name,
                quote!(#choice).to_string().replace(' ', "")
            ));
        }
        // The alias plan drops a comparison between two roles only when
        // each runs the exact header check. It decides that from the field
        // alone, before this validator is built, so hold the two together.
        if exact_header_check != alias_plan::layout_witness(cf).is_some() {
            return Err(syn::Error::new_spanned(
                &cf.name,
                "internal: the alias plan and the field validator disagree on whether this \
                 role runs the exact layout header check. Please report this declaration",
            ));
        }

        // -- Stage 3.5: lazy migration at bind (`migrate(from = Old, with = f)`) --
        //
        // Emitted into `bind()`'s pre-validation prologue (see
        // `migration_stmts`), NOT into this field's validator: `validate()`
        // is the read-only surface and must never write. The pre-step
        // checks, on a scoped read borrow, released before the migrate
        // call takes its own exclusive borrow, whether the slot still
        // holds a fully-valid OLD-layout header, and only then runs the
        // typed in-place `migrate_layout` (which re-verifies the Old
        // identity under its own borrow, checks the New shape fits, and
        // re-stamps the header LAST with flags preserved). An
        // already-migrated account fails the Old header check and skips
        // the call; anything else falls through to the normal New-layout
        // validation error below. `#slot` is the composite-aware absolute
        // slot (`__HOPPER_BASE + local_offset`), the same expression the
        // validators use, so a migrate leaf inside a composite CONTAINER
        // cranks at its flattened offset. (A migrate context can never be
        // the EMBEDDED side: it advertises `__HOPPER_EMBEDDABLE = false`,
        // because an outer bind runs inner validators, not inner bind
        // pre-steps.)
        if let Some((from_ty, with_path)) = &cf.attr.migrate {
            let field_ty = layout_ty.as_ref().unwrap_or(&cf.ty);
            // The migrate call is owner+writable-gated INSIDE the runtime
            // (`check_migratable`): the crank runs before the per-field
            // validators, so the runtime entry point is the first
            // authority to look at the account, a foreign-owned or
            // read-only account is refused before the user transform
            // reads a byte.
            let migrate_call = if let Some(shrink) = cf.attr.migrate_resize_fit {
                let payer_ident = cf
                    .attr
                    .migrate_resize_payer
                    .as_ref()
                    .expect("parser enforces resize/payer pairing");
                let p_idx = ctx_fields
                    .iter()
                    .position(|c| c.name == *payer_ident)
                    .ok_or_else(|| {
                        syn::Error::new_spanned(
                            payer_ident,
                            format!(
                                "migrate payer `{payer_ident}`: no field named \
                                 `{payer_ident}` in this context"
                            ),
                        )
                    })?;
                let p_slot = slot_abs(p_idx);
                quote! {
                    ::hopper::migration::migrate_layout_resizing::<#from_ty, #field_ty, _>(
                        __hopper_migrate_view,
                        ctx.account(#p_slot)?,
                        ctx.program_id(),
                        #shrink,
                        #with_path,
                    )?;
                }
            } else {
                quote! {
                    ::hopper::migration::migrate_layout::<#from_ty, #field_ty, _>(
                        __hopper_migrate_view,
                        ctx.program_id(),
                        #with_path,
                    )?;
                }
            };
            migration_stmts.push(quote! {
                {
                    let __hopper_migrate_view = ctx.account(#slot)?;
                    let __hopper_migrate_is_old = {
                        let __hopper_migrate_data = __hopper_migrate_view.try_borrow()?;
                        <#from_ty as ::hopper::__runtime::LayoutContract>::validate_header(
                            &__hopper_migrate_data,
                        )
                        .is_ok()
                    };
                    if __hopper_migrate_is_old {
                        #migrate_call
                    }
                }
            });
        }

        // -- Stage 3.6: epoch-chain healing at bind (`epoch_migrate`) --
        //
        // Same crank slot and same security posture as Stage 3.5: the
        // probe uses the SHARED acceptance predicate
        // (`validate_header_for_epoch_migration`, exact identity,
        // lagging epoch only), and `apply_pending_migrations` carries
        // the runtime owner+writable gate plus a no-op fast path when
        // the epoch is already current, so binding a healthy account
        // costs one header parse.
        if cf.attr.epoch_migrate {
            let field_ty = layout_ty.as_ref().unwrap_or(&cf.ty);
            migration_stmts.push(quote! {
                {
                    let __hopper_epoch_view = ctx.account(#slot)?;
                    let __hopper_epoch_stored = {
                        let __hopper_epoch_data = __hopper_epoch_view.try_borrow()?;
                        ::hopper::migration::validate_header_for_epoch_migration::<#field_ty>(
                            &__hopper_epoch_data,
                        )
                        .ok()
                    };
                    if let ::core::option::Option::Some(__hopper_epoch) = __hopper_epoch_stored {
                        ::hopper::migration::apply_pending_migrations::<#field_ty>(
                            __hopper_epoch_view,
                            ctx.program_id(),
                            __hopper_epoch,
                        )?;
                    }
                }
            });
        }

        // `init` creates the account, so one that already holds data is
        // refused before its address is checked, before anything is created
        // and before the handler runs, and the creation does not test it
        // again. `init_if_needed` takes such an account as it is.
        if cf.attr.init {
            field_checks.push(mark("init, the account already holds data"));
            field_checks.push(quote! {
                if ctx.account(#slot)?.data_len() != 0 {
                    return ::core::result::Result::Err(
                        ::hopper::__runtime::ProgramError::AccountAlreadyInitialized
                    );
                }
            });
            check_descriptions.push(format!(
                "accounts[{}] ({}) must hold no data (init)",
                idx, field_name
            ));
        }

        // -- Stage 4a: typed-seeds sugar (`seeds_fn = Type::seeds(...)`) --
        //
        // PDA seed wiring: the user centralizes their PDA seed
        // layout on the account type via a `seeds(...) -> ...` helper,
        // and every context references it by name. We lower to
        // `find_program_address(expr(), program_id)` and verify the
        // resulting pubkey matches the account at `#idx`. Bumps come
        // back on the returned value from `find_program_address` so
        // no separate `bump` attribute is needed with this form.
        if let Some(seeds_fn_expr) = &cf.attr.seeds_fn {
            // Reject a combination that would be ambiguous: the user
            // supplied both a seeds array AND a seeds_fn. Which
            // derivation wins is a coin flip the author should not
            // depend on.
            if cf.attr.seeds.is_some() {
                return Err(syn::Error::new_spanned(
                    seeds_fn_expr,
                    "`seeds_fn = ...` cannot be combined with `seeds = [...]`. Pick one.",
                ));
            }
            let pda_program_expr = if let Some(prog) = &cf.attr.seeds_program {
                quote! { &(#prog) }
            } else {
                quote! { ctx.program_id() }
            };
            // An inferred bump must be canonical. Ownership proves neither
            // that this is the highest off-curve bump nor uniqueness among
            // the valid addresses for these base seeds.
            let find_bump_fn = quote! { ::hopper::pda::find_canonical_bump_checked };
            field_checks.push(mark("seeds"));
            field_checks.push(quote! {
                let __hopper_validated_bump: u8 = {
                    let __seed_value = (#seeds_fn_expr);
                    let __seed_slices: &[&[u8]] = __seed_value.as_ref();
                    #find_bump_fn(
                        __seed_slices,
                        #pda_program_expr,
                        ctx.account(#slot)?.address(),
                    )?
                };
            });
            check_descriptions.push(format!(
                "accounts[{}] ({}) matches PDA derived from typed seeds helper",
                idx, field_name
            ));
            bump_entries.push((
                field_name.clone(),
                quote! {
                    {
                        let __seed_value = (#seeds_fn_expr);
                        let __seed_slices: &[&[u8]] = __seed_value.as_ref();
                        #find_bump_fn(
                            __seed_slices,
                            #pda_program_expr,
                            ctx.account(#slot)?.address(),
                        )?
                    }
                },
            ));
        }

        // -- Stage 4: PDA derivation (seeds + bump) ----------------------
        if let (Some(seeds), Some(bump)) = (&cf.attr.seeds, &cf.attr.bump) {
            let seed_exprs: Vec<_> = seeds.iter().collect();
            // `seeds::program = X` (Anchor-compat) redirects PDA
            // derivation to a program ID other than the currently
            // executing one. This is how a program verifies that an
            // account is a PDA of *another* program. a common pattern
            // when interoperating with governance or registry programs.
            // When omitted, we keep the existing behavior of using
            // `ctx.program_id()`.
            let pda_program_expr = if let Some(prog) = &cf.attr.seeds_program {
                quote! { &(#prog) }
            } else {
                quote! { ctx.program_id() }
            };
            // Bind any sibling accounts the seeds / stored-bump name so
            // they resolve as `&AccountView` locals (Anchor parity).
            let ctx_ref = quote! { ctx };
            let mut ref_exprs: Vec<TokenStream> =
                seed_exprs.iter().map(|e| quote! { #e }).collect();
            if let Some(program) = &cf.attr.seeds_program {
                ref_exprs.push(quote!(#program));
            }
            if let BumpSpec::Stored(bump_expr) = bump {
                ref_exprs.push(quote! { #bump_expr });
            }
            let seed_binds = sibling_binds(&ref_exprs, &ctx_ref);
            // One-sha256 verification (no `create_program_address`
            // syscall, no curve check) is sound where the address is
            // already bound to something only a PDA can be: an `init`
            // field, whose CreateAccount CPI is signed with these seeds
            // and refused by the runtime for an on-curve address, or a
            // typed program-owned wrapper, whose owner and layout checks
            // no key-holder can satisfy at a hash output. Unchecked and
            // system accounts keep the curve-checked syscall. Measured
            // 2026-09-21 on the framework-comparison counter: 1,500 CU
            // to about 150 per stored-bump check.
            let cheap_pda = cheap_pda_field(cf);
            let verify_fn = if cheap_pda {
                quote! { ::hopper::pda::verify_pda_address }
            } else {
                quote! { ::hopper::pda::verify_pda_address_checked }
            };
            // CPI-proven PDA: an `init` / `init_if_needed` field with a
            // supplied bump is created by the lifecycle helper through a
            // System Program CPI signed with exactly these seeds and this
            // bump, and the System Program requires the created account
            // to sign. An account that is not a transaction signer can
            // satisfy that only as the one address the runtime derives
            // from the seeds under this program, so the CPI's own signer
            // check is the PDA check, at no hash cost here; a wrong
            // address fails the transaction at the CPI with a privilege
            // escalation error instead of `InvalidSeeds`. The hash runs
            // only where the CPI cannot prove the address: an account
            // that already signs, or one that already holds data
            // (`init_if_needed`'s existing path, where no CPI happens).
            // A plain `init` refuses both instead: see below. Measured
            // 2026-09-21 on the
            // framework-comparison counter: one sha256 and its seed
            // staging off the `initialize` path. A custom `seeds::program`
            // is never CPI-proven, since the helper signs under this
            // program's id (the derive refuses that combination anyway).
            let cpi_proven =
                (cf.attr.init || cf.attr.init_if_needed) && cf.attr.seeds_program.is_none();
            // Supplied/stored bumps may use hash-only verification after
            // the checks above. A bare bump instead requires the highest
            // off-curve bump, even for an owned or newly initialized account.
            let find_bump_fn = quote! { ::hopper::pda::find_canonical_bump_checked };
            let fixed_pda = if matches!(bump, BumpSpec::Inferred) {
                static_pda_expression(seeds, cf.attr.seeds_program.as_ref())
            } else {
                None
            };
            let verify_call = match bump {
                BumpSpec::Inferred if fixed_pda.is_some() => {
                    let fixed = fixed_pda.as_ref().expect("fixed PDA");
                    quote! {
                        let __hopper_validated_bump: u8 = {
                            let (address, bump) = #fixed;
                            if ctx.account(#slot)?.address() != &address {
                                return ::core::result::Result::Err(
                                    ::hopper::__runtime::ProgramError::InvalidSeeds
                                );
                            }
                            bump
                        };
                    }
                }
                BumpSpec::Inferred => quote! {
                    let __hopper_validated_bump: u8 = {
                        #seed_binds
                        #find_bump_fn(
                            &[ #( AsRef::<[u8]>::as_ref(&(#seed_exprs)) ),* ],
                            #pda_program_expr,
                            ctx.account(#slot)?.address(),
                        )?
                    };
                },
                BumpSpec::Stored(bump_expr) if cpi_proven && !cf.attr.init_if_needed => {
                    // Plain `init`. The field has already refused an account
                    // that holds data, so the one thing the creation CPI
                    // cannot prove is an account that already signs: the
                    // System Program then has its signature and never asks
                    // for the one these seeds give. Such an account is
                    // refused here. It is a keypair, or another program's
                    // address, or this program's own address signed for in
                    // a call to itself, and that last caller has no need to
                    // sign, since this instruction signs the creation.
                    // Deriving the address to tell them apart took 408
                    // bytes of every program that creates one, measured
                    // 2026-12-13.
                    // Only the bump is read here, so only what it names
                    // is bound.
                    let bump_binds = sibling_binds(&[quote! { #bump_expr }], &ctx_ref);
                    quote! {
                        let __hopper_validated_bump: u8 = {
                            #bump_binds
                            let bump: u8 = #bump_expr;
                            if ctx.account(#slot)?.is_signer() {
                                return ::core::result::Result::Err(
                                    ::hopper::__runtime::ProgramError::InvalidSeeds
                                );
                            }
                            bump
                        };
                    }
                }
                BumpSpec::Stored(bump_expr) if cpi_proven => {
                    // `init_if_needed` takes an account that already holds
                    // data, where no CPI happens, so that case and a signer
                    // are derived.
                    let unproven = quote! {
                        __hopper_pda_view.is_signer() || __hopper_pda_view.data_len() != 0
                    };
                    quote! {
                        let __hopper_validated_bump: u8 = {
                            #seed_binds
                            let bump: u8 = #bump_expr;
                            let __hopper_pda_view = ctx.account(#slot)?;
                            // Proven by the creation CPI's signer derivation
                            // unless the account signs or holds data; see
                            // the derive's note on CPI-proven PDAs.
                            if #unproven {
                                // A copy, so that taking its address here
                                // does not put `bump` in memory on the path
                                // that skips this branch.
                                let __hopper_cold_bump: u8 = bump;
                                ::hopper::pda::verify_pda_address_cold(
                                    &[
                                        #( AsRef::<[u8]>::as_ref(&(#seed_exprs)) ),*,
                                        ::core::slice::from_ref(&__hopper_cold_bump),
                                    ],
                                    #pda_program_expr,
                                    __hopper_pda_view.address(),
                                )?;
                            }
                            bump
                        };
                    }
                }
                BumpSpec::Stored(bump_expr) => quote! {
                    let __hopper_validated_bump: u8 = {
                        #seed_binds
                        let bump: u8 = #bump_expr;
                        // The seed slice is built INLINE as the argument (not
                        // a separate `let`), so the `&(expr)` temporaries live
                        // until the end of this call, a separate binding would
                        // drop them first (E0716) whenever a seed evaluates to
                        // an owned value or a borrow like `&[u8; 32]`.
                        #verify_fn(
                            &[
                                #( AsRef::<[u8]>::as_ref(&(#seed_exprs)) ),*,
                                ::core::slice::from_ref(&bump),
                            ],
                            #pda_program_expr,
                            ctx.account(#slot)?.address(),
                        )?;
                        bump
                    };
                },
                // `bump = stored`, or `seeds = [..]` and no bump on a typed
                // account of this program. Two ways to check the address,
                // and a constant of the layout picks one, so a program holds
                // only the one its layout needs:
                //
                // - The layout declares the seeds its address derives from.
                //   `init` wrote the variable ones into the account under
                //   the signature that proved the address, and the owner and
                //   layout checks above show this program created it, so
                //   comparing the stored seeds with the ones given here
                //   answers what the hash would, with no hash. The constant
                //   seeds are the layout's: checked when the program
                //   compiles for a literal, and by a comparison of two
                //   constants, which folds away, for anything else.
                // - Any other layout: one hash under the bump its `#[bump]`
                //   field stores. Neither ownership nor this check
                //   establishes canonicality or proves how initialization
                //   chose the byte.
                BumpSpec::StoredField => {
                    // Where the stored seeds are those of the address: an
                    // account this program owns and created, checked as a
                    // typed layout, with no other owner or program named.
                    // An optional typed account establishes the same owner
                    // and layout facts inside its presence gate. Absence skips
                    // this entire comparison, including the bump read.
                    let comparable = cheap_pda
                        && cf.attr.seeds_program.is_none()
                        && !cf.attr.zero
                        && cf.attr.owner.is_none()
                        && cf.attr.owner_any.is_empty();
                    // An ordinary held layout has just compared its owner to
                    // this program. Reuse those word loads in the hash input.
                    // This only selects the copy strategy of the hash-only
                    // verifier. Never replace curve-checked verification.
                    let reuse_owner = comparable
                        && field_is_held(&cf.ty)
                        && !cf.attr.init
                        && !cf.attr.init_if_needed;
                    let verify_fn = if reuse_owner {
                        quote! { ::hopper::pda::verify_pda_address_after_owner }
                    } else {
                        verify_fn
                    };
                    let hashed = layout_ty.as_ref().map(|bump_ty| {
                        let base = kept_bump_offset(&cf.name, bump_ty);
                        let offset=quote!((#base)+::hopper::__runtime::layout::seed_shift::<#bump_ty>(ctx.account(#slot)?.data_len()));
                        quote! {
                            {
                                #seed_binds
                                let bump: u8 = ctx.account(#slot)?.data_byte(#offset)?;
                                #verify_fn(
                                    &[
                                        #( AsRef::<[u8]>::as_ref(&(#seed_exprs)) ),*,
                                        ::core::slice::from_ref(&bump),
                                    ],
                                    #pda_program_expr,
                                    ctx.account(#slot)?.address(),
                                )?;
                                bump
                            }
                        }
                    });
                    match (&layout_ty, hashed) {
                        (Some(seeds_ty), Some(hashed)) if comparable => {
                            let (asserts, stored, constants) = stored_seed_positions(
                                &cf.name,
                                seeds_ty,
                                &seed_exprs,
                                &seed_is_variable,
                                cf.attr.stored_seeds,
                            );
                            // The compares and the bump, against the layout
                            // `ty`. The bump is refused when it reads zero: no
                            // account is created at bump 0, and a seed block
                            // that was cut off and grew back reads as zeros.
                            let compared_as = |ty: &Type| {
                                let compares = stored.iter().map(|(index, expr)| {
                                    // A key another field compares too is
                                    // read fresh; see
                                    // `twice_compared_accounts`.
                                    let check = if mentions_any(
                                        quote! { #expr },
                                        &twice_compared_accounts,
                                    ) {
                                        quote! { check_stored_seed_reread }
                                    } else {
                                        quote! { check_stored_seed }
                                    };
                                    quote! {
                                        ::hopper::__runtime::layout::#check::<#ty>(
                                            __hopper_pda_view,
                                            #index,
                                            ::core::convert::AsRef::<[u8]>::as_ref(&(#expr)),
                                        )?;
                                    }
                                });
                                quote! {
                                    #(#compares)*
                                    ::hopper::__runtime::layout::stored_seed_bump::<#ty>(
                                        __hopper_pda_view,
                                    )?
                                }
                            };
                            let constant_checks = constants.iter().map(|(index, expr)| {
                                quote! {
                                    ::hopper::__runtime::layout::check_constant_seed::<#seeds_ty>(
                                        #index,
                                        ::core::convert::AsRef::<[u8]>::as_ref(&(#expr)),
                                    )?;
                                }
                            });
                            let as_new = compared_as(seeds_ty);
                            let compare = match &cf.attr.migrate {
                                // A field that migrates is bound after the
                                // migration, as its new layout. Checked
                                // read-only it may still be the old one, whose
                                // seed block sits where the old fields end. The
                                // header check above accepted one of the two,
                                // and their versions differ.
                                Some((from_ty, _)) => {
                                    let as_old = compared_as(from_ty);
                                    quote! {
                                        // The version byte is what tells the
                                        // two layouts apart here.
                                        const _: () = ::core::assert!(
                                            <#seeds_ty as ::hopper::__runtime::LayoutContract>::SEED_PARTS.is_empty()
                                                || <#seeds_ty as ::hopper::__runtime::LayoutContract>::VERSION
                                                    > <#from_ty as ::hopper::__runtime::LayoutContract>::VERSION,
                                            "`migrate`: the new layout's version has to be higher than the version of the layout it migrates from"
                                        );
                                        if __hopper_pda_view.data_byte(1)?
                                            == <#seeds_ty as ::hopper::__runtime::LayoutContract>::VERSION
                                        {
                                            #as_new
                                        } else {
                                            #as_old
                                        }
                                    }
                                }
                                None => as_new,
                            };
                            let compared = quote! {
                                #asserts
                                #seed_binds
                                let __hopper_pda_view = ctx.account(#slot)?;
                                #(#constant_checks)*
                                #compare
                            };
                            if cf.attr.stored_seeds || has_wildcard_seed(&cf.attr) {
                                // `seeds::stored` says the layout declares
                                // seeds, and the asserts refuse one that
                                // does not, so there is nothing to hash. A
                                // `_` in the list says the same: its assert
                                // refuses a layout that stores no seed at
                                // that place, and a hash could not be given
                                // the seed the `_` leaves out.
                                quote! {
                                    let __hopper_validated_bump: u8 = { #compared };
                                }
                            } else {
                                // Stored seeds select comparisons instead of the hash.
                                // Keep the error conversion shared on that path.
                                if reuse_owner {
                                    owner_hashes.push(quote! {
                                        <#seeds_ty as ::hopper::__runtime::LayoutContract>::SEED_PARTS.is_empty()
                                    });
                                }
                                quote! {
                                    let __hopper_validated_bump: u8 = if <#seeds_ty as ::hopper::__runtime::LayoutContract>::SEED_PARTS.is_empty() {
                                        #hashed
                                    } else {
                                        #compared
                                    };
                                }
                            }
                        }
                        _ if cf.attr.stored_seeds => syn::Error::new_spanned(
                            &cf.name,
                            "`seeds::stored` requires a typed `Account<'info, T>` wrapper whose `T` \
                             declares `seeds = [..]`: the owner and layout checks on the wrapper \
                             are what show the stored seeds belong to this address",
                        )
                        .to_compile_error(),
                        _ if has_wildcard_seed(&cf.attr) => syn::Error::new_spanned(
                            &cf.name,
                            "a `_` seed is accepted as whatever the account stores at that place, \
                             which takes a typed account of this program whose layout declares \
                             `seeds = [..]`. `owner = ..`, `zero` and an untyped account each \
                             rule the stored comparison out",
                        )
                        .to_compile_error(),
                        (Some(_), Some(hashed)) => quote! {
                            let __hopper_validated_bump: u8 = #hashed;
                        },
                        _ => syn::Error::new_spanned(
                            &cf.name,
                            "`bump = stored` requires a typed `Account<'info, T>` wrapper whose \
                             `T` declares `seeds = [..]` or marks its stored-bump field with \
                             `#[bump]`",
                        )
                        .to_compile_error(),
                    }
                }
            };
            field_checks.push(mark("seeds"));
            field_checks.push(verify_call);
            check_descriptions.push(format!(
                "accounts[{}] ({}) matches PDA derived from declared seeds{}",
                idx,
                field_name,
                if matches!(bump, BumpSpec::StoredField) && cf.attr.seeds_program.is_none() {
                    " (compared with the seeds the account stores when its layout declares them, creation having proved them; hashed with the stored bump otherwise)"
                } else if cf.attr.seeds_program.is_some() {
                    " (under custom program ID)"
                } else if cpi_proven && matches!(bump, BumpSpec::Stored(_)) {
                    " (proven by the creation CPI's signer derivation; hashed only for a signer or a non-empty account)"
                } else {
                    ""
                }
            ));

            // Build the derive expression used by the generated Bumps
            // struct gatherer. Direct fields retain the validator's result
            // at bind. Composite hooks use this expression after validation.
            let bump_gather_expr: TokenStream = match bump {
                BumpSpec::Stored(bump_expr) => {
                    let gather_binds = sibling_binds(&[quote! { #bump_expr }], &ctx_ref);
                    quote! {
                        { #gather_binds let __b: u8 = #bump_expr; __b }
                    }
                }
                // `bump = stored`: re-read the already-verified byte. Zero
                // hashes; the verify in Stage 4 has bound it to the
                // account address, so the gather is a plain field read.
                BumpSpec::StoredField => match &layout_ty {
                    Some(bump_ty) => {
                        let base = kept_bump_offset(&cf.name, bump_ty);
                        let offset = quote!((#base)+::hopper::__runtime::layout::seed_shift::<#bump_ty>(ctx.account(#slot)?.data_len()));
                        quote! { ctx.account(#slot)?.data_byte(#offset)? }
                    }
                    // The verify arm already emitted the compile error for
                    // a missing typed wrapper; keep the gather well-formed.
                    None => quote! { 0u8 },
                },
                BumpSpec::Inferred if fixed_pda.is_some() => {
                    let fixed = fixed_pda.as_ref().expect("fixed PDA");
                    // Preserve address rejection for callers of the
                    // standalone gather hook, without doing a PDA search.
                    quote! {
                        {
                            let (address, bump) = #fixed;
                            if ctx.account(#slot)?.address() != &address {
                                return ::core::result::Result::Err(
                                    ::hopper::__runtime::ProgramError::InvalidSeeds
                                );
                            }
                            bump
                        }
                    }
                }
                BumpSpec::Inferred => {
                    let gather_binds = sibling_binds(&ref_exprs, &ctx_ref);
                    quote! {
                        {
                            #gather_binds
                            #find_bump_fn(
                                &[ #( AsRef::<[u8]>::as_ref(&(#seed_exprs)) ),* ],
                                #pda_program_expr,
                                ctx.account(#slot)?.address(),
                            )?
                        }
                    }
                }
            };
            bump_entries.push((field_name.clone(), bump_gather_expr));
        }

        // The composite gather hook must honor the same presence rule as
        // validation, including an omitted trailing slot. Do not evaluate
        // seed expressions or touch the account bytes on the absent path.
        if is_optional && fuse_bump {
            let (_, gather) = bump_entries
                .last_mut()
                .expect("PDA validation produces a bump entry");
            let present = gather.clone();
            *gather = quote! {
                match ctx.account(#slot) {
                    ::core::result::Result::Ok(__hopper_optional)
                        if __hopper_optional.address() != ctx.program_id() =>
                    {
                        ::core::option::Option::Some(#present)
                    }
                    _ => ::core::option::Option::None,
                }
            };
        }

        // -- Stage 5: init / realloc / close preconditions ----------------
        //
        // The preconditions live with validate(); the *execution* of
        // init / realloc / close happens via the per-field lifecycle
        // methods on the bound context. The payer/space/target
        // existence checks are cheap and catch malformed Context
        // wiring up-front.
        if cf.attr.init || cf.attr.init_if_needed {
            // Precondition: the account must be writable and, once the
            // lifecycle helper runs for an empty slot, owned by this
            // program. The helper itself handles CPI + header write.
            // For `init_if_needed`, nonempty slots have already taken
            // the owner+layout validation path above. The fused flag test
            // at the top of the field already required the writable bit
            // whenever the field is `mut`, which `init` implies.
            if !needs_writable {
                field_checks.push(mark("mut"));
                field_checks.push(quote! {
                    ctx.account(#slot)?.check_writable()?;
                });
            }
            let lifecycle = if cf.attr.init_if_needed {
                "init_if_needed"
            } else {
                "init"
            };
            check_descriptions.push(format!(
                "accounts[{}] ({}) must be writable ({} precondition)",
                idx, field_name, lifecycle
            ));
        }
        if cf.attr.realloc.is_some() {
            if !needs_writable {
                field_checks.push(mark("mut, needed by realloc"));
                field_checks.push(quote! {
                    ctx.account(#slot)?.check_writable()?;
                });
            }
            check_descriptions.push(format!(
                "accounts[{}] ({}) must be writable (realloc precondition)",
                idx, field_name
            ));
        }
        if cf.attr.zero {
            // `zero`, the account must be allocated but not yet
            // initialized as any Hopper layout. Every `#[hopper::state]`
            // layout compile-asserts `DISC != 0`, so a zero first byte
            // proves "no layout has been stamped here", the same
            // re-initialization-attack guard as Anchor's `zero`
            // (discriminator-is-zero) constraint. An empty account (no
            // data) is rejected too: `zero` means *pre-allocated* and
            // zeroed, not absent.
            field_checks.push(mark("zero"));
            field_checks.push(quote! {
                {
                    let __hopper_data = ctx.account(#slot)?.try_borrow()?;
                    if __hopper_data.first().copied() != ::core::option::Option::Some(0u8) {
                        return ::core::result::Result::Err(
                            ::hopper::__runtime::ProgramError::AccountAlreadyInitialized
                        );
                    }
                }
            });
            // A pre-allocated account sits at whatever address its creator
            // chose, so it cannot become a layout whose accounts are known
            // to store the seeds of their address.
            if let Some(zero_ty) = &layout_ty {
                let refusal = refuse_declared_seeds(
                    zero_ty,
                    "this layout declares the seeds its address derives from, so it cannot be adopted with `zero`: create it with `init` and `seeds = [..]`",
                );
                field_checks.push(mark("zero"));
                field_checks.push(quote! { { #refusal } });
            }
            check_descriptions.push(format!(
                "accounts[{}] ({}) must be allocated with a zero discriminator (uninitialized)",
                idx, field_name
            ));
        }
        if cf.attr.close.is_some() {
            if !needs_writable {
                field_checks.push(mark("mut, needed by close"));
                field_checks.push(quote! {
                    ctx.account(#slot)?.check_writable()?;
                });
            }
            check_descriptions.push(format!(
                "accounts[{}] ({}) must be writable (close precondition)",
                idx, field_name
            ));
            // The close target receives the drained lamports, and the SVM
            // rejects lamport changes on non-writable accounts, catch a
            // read-only destination at validate time instead of failing
            // the whole transaction at commit. The sibling resolves at
            // its flattened, base-parametric slot (composite-aware).
            if let Some(target) = &cf.attr.close {
                if let Some(target_idx) = ctx_fields.iter().position(|c| c.name == *target) {
                    let target_slot = slot_abs(target_idx);
                    field_checks.push(mark("close, the receiving account must be mut"));
                    field_checks.push(quote! {
                        ctx.account(#target_slot)?.check_writable()?;
                    });
                    check_descriptions.push(format!(
                        "accounts[{}] ({}) must be writable (receives lamports from `close = {}`)",
                        target_idx, target, field_name
                    ));
                }
            }
        }
        // `sweep = target`: same lamport-flow reasoning as `close`, the
        // target must be writable to receive the drained lamports. The
        // source's own writability is enforced through the `mut`
        // implication set at parse time. Flattened, base-parametric slot
        // (composite-aware), like every sibling-role lookup.
        if let Some(target) = &cf.attr.sweep {
            if let Some(target_idx) = ctx_fields.iter().position(|c| c.name == *target) {
                let target_slot = slot_abs(target_idx);
                field_checks.push(mark("sweep, the receiving account must be mut"));
                field_checks.push(quote! {
                    ctx.account(#target_slot)?.check_writable()?;
                });
                check_descriptions.push(format!(
                    "accounts[{}] ({}) must be writable (receives lamports from `sweep = {}`)",
                    target_idx, target, field_name
                ));
            }
        }

        // -- Stage 5.5: has_one. field value must equal other account's key.
        // Runs after layout load so we can read the struct field.
        for (hi, target_ident) in cf.attr.has_one.iter().enumerate() {
            let target_name = crate::names::plain(target_ident);
            let target_idx = ctx_fields
                .iter()
                .position(|c| c.name == *target_ident)
                .ok_or_else(|| {
                    syn::Error::new_spanned(
                        target_ident,
                        format!(
                            "has_one = `{}`: no field named `{}` in this context",
                            target_name, target_name
                        ),
                    )
                })?;
            // `has_one` is a plain constraint (not lifecycle), so it can
            // appear on an embeddable context: the referenced sibling must
            // be resolved at the flattened, base-parametric slot.
            let target_slot = slot_abs(target_idx);
            let field_ty = layout_type_for_field(cf).ok_or_else(|| {
                syn::Error::new_spanned(
                    &cf.ty,
                    "has_one requires a Hopper layout field or Account<'info, T> wrapper",
                )
            })?;
            let target_field_ident = target_ident.clone();
            // `has_one = field @ MyError::X`: the @-named error replaces
            // the generic `InvalidAccountData`; without `@` the generic
            // error is emitted byte-unchanged.
            let has_one_err = match cf.attr.has_one_errs.get(hi).cloned().flatten() {
                Some(e) => quote! { (#e).into() },
                None => quote! { ::hopper::__runtime::ProgramError::InvalidAccountData },
            };
            field_checks.push(mark(&format!("has_one = {}", target_name)));
            field_checks.push(quote! {
                {
                    let view = ctx.account(#slot)?;
                    let layout = view.load::<#field_ty>()?;
                    let expected_key = ctx.account(#target_slot)?.address();
                    // Convention: the cross-referenced field on the
                    // layout must be named identically to the target
                    // account's field, and must coerce to an `Address`.
                    // Rewrap the field's bytes as an `Address` so the
                    // comparison hits the runtime's 4 x u64 word-compare
                    // `PartialEq` instead of a bytewise slice compare.
                    if ::hopper::__runtime::Address::new(
                        *::core::convert::AsRef::<[u8; 32]>::as_ref(&layout.#target_field_ident),
                    ) != *expected_key
                    {
                        return ::core::result::Result::Err(#has_one_err);
                    }
                }
            });
            check_descriptions.push(format!(
                "accounts[{}] ({}) .{} must equal accounts[{}] ({}) key",
                idx, field_name, target_name, target_idx, target_name
            ));
        }

        // -- Stage 5.6: the layout's `#[check]` rules ---------------------
        // An existing account's stored values must satisfy the rules its
        // layout declares. The probe resolves to a no-op for a layout
        // without rules, so only a ruled layout pays for the load. A
        // field being created or migrated holds no settled values yet.
        if !(cf.attr.init
            || cf.attr.init_if_needed
            || cf.attr.zero
            || cf.attr.epoch_migrate
            || cf.attr.skip_rules)
        {
            if let Some(field_ty) = layout_type_for_field(cf) {
                field_checks.push(mark("layout rules"));
                field_checks.push(quote! {
                    {
                        #[allow(unused_imports)]
                        use ::hopper::__runtime::layout::{
                            CheckFieldRules as _, NoFieldRules as _,
                        };
                        (&::hopper::__runtime::layout::RulesProbe::<#field_ty>(
                            ::core::marker::PhantomData,
                        ))
                            .check_account_rules(ctx.account(#slot)?)?;
                    }
                });
            }
        }

        // -- Stage 6: arbitrary `constraint = expr` -----------------------
        for (i, expr) in cf.attr.constraint.iter().enumerate() {
            // `constraint = expr @ MyError::X`: the @-named error replaces
            // the generic `Custom(0xC000 | idx)`; without `@` the generic
            // error is emitted byte-unchanged.
            let constraint_err = match cf.attr.constraint_errs.get(i).cloned().flatten() {
                Some(e) => quote! { (#e).into() },
                None => {
                    quote! { ::hopper::__runtime::ProgramError::Custom(0xc0_00 | (#idx as u32)) }
                }
            };
            // The expression names accounts the way a seed list does: a
            // field of the context is that account, as a `&AccountView`.
            let named = sibling_binds(&[quote! { #expr }], &quote! { ctx });
            field_checks.push(mark(&format!("constraint #{}", i)));
            field_checks.push(quote! {
                if !({ #named #expr }) {
                    return ::core::result::Result::Err(#constraint_err);
                }
            });
            check_descriptions.push(format!(
                "accounts[{}] ({}) custom constraint #{} must hold",
                idx, field_name, i
            ));
        }

        // -- Stage 7: Anchor SPL parity -----------------------------------
        //
        // token::mint / token::authority / mint::authority / mint::decimals /
        // mint::freeze_authority / associated_token::{mint,authority,token_program}.
        //
        // Each of these lowers to a single call to a `hopper_runtime::token`
        // precondition helper, each of which reads only the exact bytes
        // it needs from the already-borrowed account buffer. no
        // full-struct deserialize, no new crate dependencies.
        //
        // The helpers live in `hopper_runtime::token` (for Token + Mint
        // shape checks) and in `hopper_solana::ata` (for ATA
        // derivation. only on-chain via `#[cfg(target_os = "solana")]`).
        // Owner-program override for the `token::*` family. Emitted
        // exactly once when any `token::mint` / `token::authority` /
        // `token::token_program` is present, so the owner check runs
        // before the byte-level shape checks and rejects a wrong-program
        // account without reading its payload.
        //
        // Default: SPL Token. Explicit `token::token_program = X`
        // routes to X instead (the Token-2022 pattern). A standalone
        // `token::token_program` with no shape check is valid and
        // still enforces owner alone, matching Anchor's behavior.
        let token_family_start = (field_checks.len(), check_descriptions.len());
        let has_token_shape = cf.attr.token_mint.is_some() || cf.attr.token_authority.is_some();
        if has_token_shape || cf.attr.token_token_program.is_some() {
            let (prog_binds, prog_expr) = if let Some(tp) = &cf.attr.token_token_program {
                address_tokens(tp, &quote! { ctx })
            } else {
                (
                    TokenStream::new(),
                    quote! { &::hopper::__runtime::token::TOKEN_PROGRAM_ID },
                )
            };
            field_checks.push(mark("token program"));
            field_checks.push(scoped(
                prog_binds,
                quote! {
                    ctx.account(#slot)?.check_owned_by(#prog_expr)?;
                },
            ));
            check_descriptions.push(format!(
                "accounts[{}] ({}) is owned by the declared token program{}",
                idx,
                field_name,
                if cf.attr.token_token_program.is_some() {
                    " (explicit token_program override)"
                } else {
                    " (SPL Token default)"
                }
            ));
        }

        if let Some(expected_mint) = &cf.attr.token_mint {
            // `token::mint = m @ MyError::X`: the @-named error replaces
            // the generic `require_token_mint` error; without `@` the
            // original `?`-propagated call is emitted byte-unchanged.
            let (mint_binds, mint_address) = address_tokens(expected_mint, &quote! { ctx });
            field_checks.push(mark("token::mint"));
            field_checks.push(scoped(
                mint_binds,
                match &cf.attr.token_mint_err {
                    Some(e) => quote! {
                        if ::hopper::__runtime::token::require_token_mint(
                            ctx.account(#slot)?,
                            #mint_address,
                        ).is_err() {
                            return ::core::result::Result::Err((#e).into());
                        }
                    },
                    None => quote! {
                        ::hopper::__runtime::token::require_token_mint(
                            ctx.account(#slot)?,
                            #mint_address,
                        )?;
                    },
                },
            ));
            check_descriptions.push(format!(
                "accounts[{}] ({}) is a token account for the declared mint",
                idx, field_name
            ));
        }
        if let Some(expected_authority) = &cf.attr.token_authority {
            let (authority_binds, authority_address) =
                address_tokens(expected_authority, &quote! { ctx });
            field_checks.push(mark("token::authority"));
            field_checks.push(scoped(
                authority_binds,
                match &cf.attr.token_authority_err {
                    Some(e) => quote! {
                        if ::hopper::__runtime::token::require_token_owner_eq(
                            ctx.account(#slot)?,
                            #authority_address,
                        ).is_err() {
                            return ::core::result::Result::Err((#e).into());
                        }
                    },
                    None => quote! {
                        ::hopper::__runtime::token::require_token_owner_eq(
                            ctx.account(#slot)?,
                            #authority_address,
                        )?;
                    },
                },
            ));
            check_descriptions.push(format!(
                "accounts[{}] ({}) token account authority matches declared authority",
                idx, field_name
            ));
        }
        // Owner-program override for the `mint::*` family. Same
        // pattern as the token-axis check: emit once whenever any
        // `mint::authority` / `mint::decimals` / `mint::freeze_authority` /
        // `mint::token_program` appears, so the owner is pinned before
        // any layout-byte check runs.
        let has_mint_shape = cf.attr.mint_authority.is_some()
            || cf.attr.mint_decimals.is_some()
            || cf.attr.mint_freeze_authority.is_some();
        if has_mint_shape || cf.attr.mint_token_program.is_some() {
            let (prog_binds, prog_expr) = if let Some(tp) = &cf.attr.mint_token_program {
                address_tokens(tp, &quote! { ctx })
            } else {
                (
                    TokenStream::new(),
                    quote! { &::hopper::__runtime::token::TOKEN_PROGRAM_ID },
                )
            };
            field_checks.push(mark("mint token program"));
            field_checks.push(scoped(
                prog_binds,
                quote! {
                    ctx.account(#slot)?.check_owned_by(#prog_expr)?;
                },
            ));
            check_descriptions.push(format!(
                "accounts[{}] ({}) is a mint owned by the declared token program{}",
                idx,
                field_name,
                if cf.attr.mint_token_program.is_some() {
                    " (explicit token_program override)"
                } else {
                    " (SPL Token default)"
                }
            ));
        }

        if let Some(expected_mint_authority) = &cf.attr.mint_authority {
            let (binds, address) = address_tokens(expected_mint_authority, &quote! { ctx });
            field_checks.push(mark("mint::authority"));
            field_checks.push(scoped(
                binds,
                quote! {
                    ::hopper::__runtime::token::require_mint_authority(
                        ctx.account(#slot)?,
                        #address,
                    )?;
                },
            ));
            check_descriptions.push(format!(
                "accounts[{}] ({}) mint_authority matches declared authority",
                idx, field_name
            ));
        }
        if let Some(decimals_expr) = &cf.attr.mint_decimals {
            field_checks.push(mark("mint::decimals"));
            field_checks.push(quote! {
                ::hopper::__runtime::token::require_mint_decimals(
                    ctx.account(#slot)?,
                    (#decimals_expr) as u8,
                )?;
            });
            check_descriptions.push(format!(
                "accounts[{}] ({}) mint decimals equals declared value",
                idx, field_name
            ));
        }
        if let Some(expected_freeze) = &cf.attr.mint_freeze_authority {
            let (binds, address) = address_tokens(expected_freeze, &quote! { ctx });
            field_checks.push(mark("mint::freeze_authority"));
            field_checks.push(scoped(
                binds,
                quote! {
                    ::hopper::__runtime::token::require_mint_freeze_authority(
                        ctx.account(#slot)?,
                        #address,
                    )?;
                },
            ));
            check_descriptions.push(format!(
                "accounts[{}] ({}) mint freeze_authority matches declared authority",
                idx, field_name
            ));
        }

        let token_family_base_end = (field_checks.len(), check_descriptions.len());
        // An extension constraint must never authenticate caller-owned bytes
        // merely because they resemble a Token-2022 TLV envelope. Establish
        // owner provenance even when no mint/token constraint was also named.
        let has_token_2022_extensions = cf.attr.ext_non_transferable
            || cf.attr.ext_immutable_owner
            || cf.attr.ext_cpi_guard
            || cf.attr.ext_confidential_transfer_mint
            || cf.attr.ext_confidential_transfer_account
            || cf.attr.ext_scaled_ui_amount_config
            || cf.attr.ext_mint_close_authority.is_some()
            || cf.attr.ext_permanent_delegate.is_some()
            || cf.attr.ext_transfer_hook_authority.is_some()
            || cf.attr.ext_transfer_hook_program.is_some()
            || cf.attr.ext_metadata_pointer_authority.is_some()
            || cf.attr.ext_metadata_pointer_address.is_some()
            || cf.attr.ext_default_account_state.is_some()
            || cf.attr.ext_interest_bearing_authority.is_some()
            || cf.attr.ext_transfer_fee_config_authority.is_some()
            || cf.attr.ext_transfer_fee_withdraw_authority.is_some();
        if has_token_2022_extensions {
            field_checks.push(mark("extensions, Token-2022 owner"));
            field_checks.push(quote! {
                ctx.account(#slot)?.check_owned_by(
                    &::hopper::token_2022::TOKEN_2022_PROGRAM_ID,
                )?;
            });
            check_descriptions.push(format!(
                "accounts[{}] ({}) is owned by Token-2022 before extension constraints",
                idx, field_name
            ));
        }
        if cf.attr.ext_non_transferable {
            field_checks.push(mark("extensions::non_transferable"));
            field_checks.push(quote! {
                ::hopper::__runtime::token_2022_ext::require_non_transferable(
                    ctx.account(#slot)?,
                )?;
            });
            check_descriptions.push(format!(
                "accounts[{}] ({}) carries NonTransferable extension",
                idx, field_name
            ));
        }
        if cf.attr.ext_immutable_owner {
            field_checks.push(mark("extensions::immutable_owner"));
            field_checks.push(quote! {
                ::hopper::__runtime::token_2022_ext::require_immutable_owner(
                    ctx.account(#slot)?,
                )?;
            });
            check_descriptions.push(format!(
                "accounts[{}] ({}) carries ImmutableOwner extension",
                idx, field_name
            ));
        }
        if cf.attr.ext_cpi_guard {
            field_checks.push(mark("extensions::cpi_guard"));
            field_checks.push(quote! {
                ::hopper::__runtime::token_2022_ext::require_cpi_guard(
                    ctx.account(#slot)?,
                )?;
            });
            check_descriptions.push(format!(
                "accounts[{}] ({}) carries CpiGuard extension",
                idx, field_name
            ));
        }
        if cf.attr.ext_confidential_transfer_mint {
            field_checks.push(mark("extensions::confidential_transfer_mint"));
            field_checks.push(quote! {
                ::hopper::__runtime::token_2022_ext::require_confidential_transfer_mint(
                    ctx.account(#slot)?,
                )?;
            });
            check_descriptions.push(format!(
                "accounts[{}] ({}) carries ConfidentialTransferMint extension",
                idx, field_name
            ));
        }
        if cf.attr.ext_confidential_transfer_account {
            field_checks.push(mark("extensions::confidential_transfer_account"));
            field_checks.push(quote! {
                ::hopper::__runtime::token_2022_ext::require_confidential_transfer_account(
                    ctx.account(#slot)?,
                )?;
            });
            check_descriptions.push(format!(
                "accounts[{}] ({}) carries ConfidentialTransferAccount extension",
                idx, field_name
            ));
        }
        if cf.attr.ext_scaled_ui_amount_config {
            field_checks.push(mark("extensions::scaled_ui_amount"));
            field_checks.push(quote! {
                ::hopper::__runtime::token_2022_ext::require_scaled_ui_amount_config(
                    ctx.account(#slot)?,
                )?;
            });
            check_descriptions.push(format!(
                "accounts[{}] ({}) carries ScaledUiAmountConfig extension",
                idx, field_name
            ));
        }
        if let Some(expected) = &cf.attr.ext_mint_close_authority {
            let (binds, address) = address_tokens(expected, &quote! { ctx });
            field_checks.push(mark("extensions::mint_close_authority"));
            field_checks.push(scoped(
                binds,
                quote! {
                    ::hopper::__runtime::token_2022_ext::require_mint_close_authority(
                        ctx.account(#slot)?,
                        #address,
                    )?;
                },
            ));
            check_descriptions.push(format!(
                "accounts[{}] ({}) MintCloseAuthority matches",
                idx, field_name
            ));
        }
        if let Some(expected) = &cf.attr.ext_permanent_delegate {
            let (binds, address) = address_tokens(expected, &quote! { ctx });
            field_checks.push(mark("extensions::permanent_delegate"));
            field_checks.push(scoped(
                binds,
                quote! {
                    ::hopper::__runtime::token_2022_ext::require_permanent_delegate(
                        ctx.account(#slot)?,
                        #address,
                    )?;
                },
            ));
            check_descriptions.push(format!(
                "accounts[{}] ({}) PermanentDelegate matches",
                idx, field_name
            ));
        }
        if let Some(expected) = &cf.attr.ext_transfer_hook_authority {
            let (binds, address) = address_tokens(expected, &quote! { ctx });
            field_checks.push(mark("extensions::transfer_hook authority"));
            field_checks.push(scoped(
                binds,
                quote! {
                    ::hopper::__runtime::token_2022_ext::require_transfer_hook_authority(
                        ctx.account(#slot)?,
                        #address,
                    )?;
                },
            ));
            check_descriptions.push(format!(
                "accounts[{}] ({}) TransferHook authority matches",
                idx, field_name
            ));
        }
        if let Some(expected) = &cf.attr.ext_transfer_hook_program {
            let (binds, address) = address_tokens(expected, &quote! { ctx });
            field_checks.push(mark("extensions::transfer_hook program"));
            field_checks.push(scoped(
                binds,
                quote! {
                    ::hopper::__runtime::token_2022_ext::require_transfer_hook_program(
                        ctx.account(#slot)?,
                        #address,
                    )?;
                },
            ));
            check_descriptions.push(format!(
                "accounts[{}] ({}) TransferHook program_id matches",
                idx, field_name
            ));
        }
        if let Some(expected) = &cf.attr.ext_metadata_pointer_authority {
            let (binds, address) = address_tokens(expected, &quote! { ctx });
            field_checks.push(mark("extensions::metadata_pointer authority"));
            field_checks.push(scoped(
                binds,
                quote! {
                    ::hopper::__runtime::token_2022_ext::require_metadata_pointer_authority(
                        ctx.account(#slot)?,
                        #address,
                    )?;
                },
            ));
            check_descriptions.push(format!(
                "accounts[{}] ({}) MetadataPointer authority matches",
                idx, field_name
            ));
        }
        if let Some(expected) = &cf.attr.ext_metadata_pointer_address {
            let (binds, address) = address_tokens(expected, &quote! { ctx });
            field_checks.push(mark("extensions::metadata_pointer address"));
            field_checks.push(scoped(
                binds,
                quote! {
                    ::hopper::__runtime::token_2022_ext::require_metadata_pointer_address(
                        ctx.account(#slot)?,
                        #address,
                    )?;
                },
            ));
            check_descriptions.push(format!(
                "accounts[{}] ({}) MetadataPointer metadata_address matches",
                idx, field_name
            ));
        }
        if let Some(expected) = &cf.attr.ext_default_account_state {
            field_checks.push(mark("extensions::default_account_state"));
            field_checks.push(quote! {
                ::hopper::__runtime::token_2022_ext::require_default_account_state(
                    ctx.account(#slot)?,
                    (#expected) as u8,
                )?;
            });
            check_descriptions.push(format!(
                "accounts[{}] ({}) DefaultAccountState matches",
                idx, field_name
            ));
        }
        if let Some(expected) = &cf.attr.ext_interest_bearing_authority {
            let (binds, address) = address_tokens(expected, &quote! { ctx });
            field_checks.push(mark("extensions::interest_bearing rate authority"));
            field_checks.push(scoped(
                binds,
                quote! {
                    ::hopper::__runtime::token_2022_ext::require_interest_bearing_authority(
                        ctx.account(#slot)?,
                        #address,
                    )?;
                },
            ));
            check_descriptions.push(format!(
                "accounts[{}] ({}) InterestBearing rate_authority matches",
                idx, field_name
            ));
        }
        if let Some(expected) = &cf.attr.ext_transfer_fee_config_authority {
            let (binds, address) = address_tokens(expected, &quote! { ctx });
            field_checks.push(mark("extensions::transfer_fee authority"));
            field_checks.push(scoped(
                binds,
                quote! {
                    ::hopper::__runtime::token_2022_ext::require_transfer_fee_config_authority(
                        ctx.account(#slot)?,
                        #address,
                    )?;
                },
            ));
            check_descriptions.push(format!(
                "accounts[{}] ({}) TransferFeeConfig authority matches",
                idx, field_name
            ));
        }
        if let Some(expected) = &cf.attr.ext_transfer_fee_withdraw_authority {
            let (binds, address) = address_tokens(expected, &quote! { ctx });
            field_checks.push(mark("extensions::transfer_fee withdraw authority"));
            field_checks.push(scoped(
                binds,
                quote! {
                    ::hopper::__runtime::token_2022_ext::require_transfer_fee_withdraw_authority(
                        ctx.account(#slot)?,
                        #address,
                    )?;
                },
            ));
            check_descriptions.push(format!(
                "accounts[{}] ({}) TransferFeeConfig withdraw_authority matches",
                idx, field_name
            ));
        }

        let token_family_end = (field_checks.len(), check_descriptions.len());

        // Metaplex Token Metadata constraints. These are primarily
        // CPI-helper inputs, but validation still performs the cheap
        // data-shape checks up front so an oversized name/symbol/uri
        // fails in Hopper before issuing a Metaplex CPI.
        if let (Some(name_expr), Some(symbol_expr), Some(uri_expr), Some(sfbp_expr)) = (
            &cf.attr.metadata_name,
            &cf.attr.metadata_symbol,
            &cf.attr.metadata_uri,
            &cf.attr.metadata_seller_fee_basis_points,
        ) {
            field_checks.push(mark("metadata limits"));
            field_checks.push(quote! {
                ::hopper::hopper_metaplex::DataV2::simple(
                    #name_expr,
                    #symbol_expr,
                    #uri_expr,
                    (#sfbp_expr) as u16,
                ).validate_for_context()?;
            });
            check_descriptions.push(format!(
                "accounts[{}] ({}) metadata data fits Metaplex name/symbol/uri limits",
                idx, field_name
            ));
        }

        if let Some(max_supply_expr) = &cf.attr.master_edition_max_supply {
            field_checks.push(mark("master edition max supply"));
            field_checks.push(quote! {
                let _max_supply: ::core::option::Option<u64> =
                    ::hopper::hopper_metaplex::IntoMasterEditionMaxSupply::into_master_edition_max_supply(
                        #max_supply_expr
                    );
            });
            check_descriptions.push(format!(
                "accounts[{}] ({}) master-edition max_supply is a valid u64/Option<u64> value",
                idx, field_name
            ));
        }

        // `dup = other_field`. Require this slot to alias the named
        // other slot. The caller explicitly opted into aliasing by
        // declaring it, which is the safe pattern. If the caller
        // actually passes different accounts, we reject rather than
        // silently accept, matching Quasar's dup semantic.
        if let Some(other) = &cf.attr.dup {
            let other_idx = ctx_fields
                .iter()
                .position(|f| &f.name == other)
                .ok_or_else(|| {
                    syn::Error::new_spanned(
                        other,
                        format!(
                            "`dup = {}` must name a sibling field on the same context",
                            other
                        ),
                    )
                })?;
            // `dup` is a plain constraint (not lifecycle), so the aliased
            // sibling resolves at the flattened, base-parametric slot.
            let other_slot = slot_abs(other_idx);
            field_checks.push(mark(&format!("dup = {}", other)));
            field_checks.push(quote! {
                if ctx.account(#slot)?.address() != ctx.account(#other_slot)?.address() {
                    return ::core::result::Result::Err(
                        ::hopper::__runtime::ProgramError::InvalidAccountData
                    );
                }
            });
            check_descriptions.push(format!(
                "accounts[{}] ({}) aliases accounts[{}] ({})",
                idx, field_name, other_idx, other
            ));
        }
        let associated_start = (field_checks.len(), check_descriptions.len());
        // ATA derivation: both mint and authority must be declared to
        // be verifiable. Validation enforces that in
        // `validate_account_attr`. Here we can assume the pair is
        // coherent.
        if let (Some(ata_mint), Some(ata_auth)) = (
            &cf.attr.associated_token_mint,
            &cf.attr.associated_token_authority,
        ) {
            // Optional token-program override. when omitted we fall
            // back to the canonical SPL Token program ID re-exported
            // from `hopper_runtime::token`.
            let ctx_ref = quote!(ctx);
            let (program_binds, token_program_expr) =
                if let Some(tp) = &cf.attr.associated_token_token_program {
                    address_tokens(tp, &ctx_ref)
                } else {
                    (
                        TokenStream::new(),
                        quote! { &::hopper::__runtime::token::TOKEN_PROGRAM_ID },
                    )
                };
            let (authority_binds, authority_address) = address_tokens(ata_auth, &ctx_ref);
            let (mint_binds, mint_address) = address_tokens(ata_mint, &ctx_ref);
            field_checks.push(mark("associated_token"));
            field_checks.push(quote! {
                {
                    #authority_binds
                    #mint_binds
                    #program_binds
                    let (expected, _) = ::hopper::hopper_associated_token::derive_ata_for_program(
                        #authority_address, #mint_address, #token_program_expr,
                    );
                    if ctx.account(#slot)?.address() != &expected {
                        return Err(::hopper::__runtime::ProgramError::InvalidSeeds);
                    }
                }
            });
            check_descriptions.push(format!(
                "accounts[{}] ({}) is the ATA for (authority, mint, token_program)",
                idx, field_name
            ));
        }

        // A field that creates its token account, mint or associated token
        // account holds nothing when the context binds: the constraints
        // above say what the creation produces, so they are not checks
        // here. `init_if_needed` runs them only for an account that already
        // holds data, and compares that account with what the creation
        // would have left.
        if let Some(kind) = token_creation(&cf.attr) {
            let associated_end = (field_checks.len(), check_descriptions.len());
            let associated_checks: Vec<TokenStream> = field_checks
                .drain(associated_start.0..associated_end.0)
                .collect();
            let extension_checks: Vec<TokenStream> = field_checks
                .drain(token_family_base_end.0..token_family_end.0)
                .collect();
            field_checks.drain(token_family_start.0..token_family_base_end.0);
            check_descriptions.drain(associated_start.1..associated_end.1);
            check_descriptions.drain(token_family_start.1..token_family_end.1);
            if cf.attr.init_if_needed {
                let ctx_ref = quote! { ctx };
                // A mint's extension constraints are checked on an existing
                // mint as written. A token account declares at most the
                // immutable owner, which the comparison below handles.
                let kept_extension_checks: Vec<TokenStream> = if kind == TokenCreation::Mint {
                    extension_checks
                } else {
                    Vec::new()
                };
                let (existing, how) = match kind {
                    TokenCreation::Mint => {
                        let config = mint_config_tokens(cf, &ctx_ref)?;
                        (
                            quote! {
                                #config
                                __hopper_config.check(__hopper_program, ctx.account(#slot)?)?;
                            },
                            "has the declared decimals and authorities",
                        )
                    }
                    TokenCreation::Account | TokenCreation::Associated => {
                        let plan = token_plan_tokens(cf, kind, &ctx_ref)?;
                        // The extension exists only under Token-2022: SPL
                        // Token accepts the instruction that sets it and
                        // stores nothing. So an existing account has to
                        // carry it only where creation would have left it.
                        let plan = if cf.attr.ext_immutable_owner {
                            quote! {
                                #plan
                                if matches!(
                                    __hopper_plan.program,
                                    ::hopper::hopper_runtime::token::TokenProgram::Token2022
                                ) {
                                    ::hopper::__runtime::token_2022_ext::require_immutable_owner(
                                        ctx.account(#slot)?,
                                    )?;
                                }
                            }
                        } else {
                            plan
                        };
                        // An associated address derives from the wallet,
                        // so the account at it was created for this holder
                        // and only this holder could have changed it. No
                        // other address says that much: a key can sign for
                        // anything, and an address derived from this
                        // program's seeds may have been created through
                        // this very instruction for an earlier holder, who
                        // set a close authority and then handed the account
                        // on.
                        let known_history = kind == TokenCreation::Associated;
                        if known_history {
                            (
                                quote! {
                                    #plan
                                    __hopper_plan.check(ctx.account(#slot)?)?;
                                },
                                "is the declared mint's account under the declared authority",
                            )
                        } else {
                            (
                                quote! {
                                    #plan
                                    __hopper_plan.check_untouched(ctx.account(#slot)?)?;
                                },
                                "is the declared mint's account under the declared authority, \
                                 with no delegate and no close authority",
                            )
                        }
                    }
                };
                // The checks of an existing account sit inside one test of
                // its length, so each takes its name here: the fold before
                // the validator only sees the outer statement.
                let associated_checks = name_checks(associated_checks);
                let kept_extension_checks = name_checks(kept_extension_checks);
                let existing = name_checks(vec![
                    mark("init_if_needed, the existing account"),
                    quote! { { #existing } },
                ]);
                field_checks.push(quote! {
                    if ctx.account(#slot)?.data_len() > 0 {
                        #(#associated_checks)*
                        #(#existing)*
                        #(#kept_extension_checks)*
                    }
                });
                check_descriptions.push(format!(
                    "accounts[{}] ({}) may be empty for init_if_needed; an existing {} {}",
                    idx,
                    field_name,
                    kind.noun(),
                    how
                ));
            } else {
                check_descriptions.push(format!(
                    "accounts[{}] ({}) is created here as a {}",
                    idx,
                    field_name,
                    kind.noun()
                ));
            }
        }

        // ── Optional gate: absent ⇒ zero checks ────────────────────────
        //
        // Wrap EVERY check accumulated for an `Option<W>` field,
        // wrapper-derived role checks, signer/mut flags, owner + layout
        // load, PDA derivation, has_one, token::*/mint::* shapes,
        // custom constraints, in one presence test. Absence (slot
        // address == executing program id, Anchor's optional-account
        // convention) short-circuits before any of them runs; presence
        // runs the exact token-for-token checks the required form
        // emits. One address compare is the entire cost of absence.
        //
        // Static write and lamport policy entries stay outside the gate.
        // An optional PDA returns its verified bump only when present.
        // A slot that is not passed at all (a trailing optional an older
        // client omitted) is absent too: the count check above only
        // demanded the required prefix.
        let gate_absent = |gated: Vec<TokenStream>| -> TokenStream {
            if fuse_bump {
                quote! {
                    let __hopper_validated_bump = match ctx.account(#slot) {
                        ::core::result::Result::Ok(__hopper_optional)
                            if __hopper_optional.address() != ctx.program_id() =>
                        {
                            #(#gated)*
                            ::core::option::Option::Some(__hopper_validated_bump)
                        }
                        _ => ::core::option::Option::None,
                    };
                }
            } else {
                quote! {
                    match ctx.account(#slot) {
                        ::core::result::Result::Ok(__hopper_optional)
                            if __hopper_optional.address() != ctx.program_id() =>
                        {
                            #(#gated)*
                        }
                        _ => {}
                    }
                }
            }
        };
        // A choice field of a context that builds the typed accounts binds
        // its variant there, and trying the variants is how it binds. So
        // `bind()` runs this field's other checks here and leaves the
        // choice to the construction: the variants are tried once.
        let before_choice: Option<Vec<TokenStream>> = match choice_admit_at {
            Some(at) if binds_typed_accounts => {
                let mut rest = field_checks.clone();
                rest.drain(at..at + 2);
                let rest = name_checks(rest);
                Some(if is_optional && !rest.is_empty() {
                    vec![gate_absent(rest)]
                } else {
                    rest
                })
            }
            _ => None,
        };
        let mut field_checks = name_checks(field_checks);
        if is_optional && !field_checks.is_empty() {
            let gated = ::core::mem::take(&mut field_checks);
            let gate = gate_absent(gated);
            field_checks.push(gate);
            check_descriptions.insert(
                desc_start,
                format!(
                    "accounts[{}] ({}) is optional: when the slot carries the executing \
                     program's id, or a trailing optional slot is not passed at all, it \
                     binds `None` and every following check for this field is skipped; \
                     when present, all of them run",
                    idx, field_name
                ),
            );
        }

        if !field_checks.is_empty() {
            // When the user declared `#[instruction(...)]` at the struct
            // level, every per-field validator threads the declared
            // args through its signature. The fragment
            // `#(#arg_params),*` expands to an empty token span when
            // `has_instruction_args` is false, so the args-less case
            // is still `fn validate_<field>(ctx: &Context<'_>)` exactly
            // as before. The leading comma is guarded the same way,
            // giving us a single unified emission path.
            // Quote's repetition `#(#v)*` consumes `v` via `IntoIterator`,
            // so we clone the arg token streams per call site. this matches
            // the pattern used in `error.rs` (`idents_for_from`,
            // `idents_for_code`, etc.) and keeps the outer loop safe.
            let arg_param_fragment = if has_instruction_args {
                let aps = arg_params.clone();
                quote! { , #(#aps),* }
            } else {
                TokenStream::new()
            };
            let arg_name_fragment = if has_instruction_args {
                let ans = arg_names.clone();
                quote! { , #(#ans),* }
            } else {
                TokenStream::new()
            };
            let arg_use_stmt = if has_instruction_args {
                let ans = arg_names.clone();
                quote! { #(let _ = &#ans;)* }
            } else {
                TokenStream::new()
            };
            let validator_body = if fuse_bump {
                quote! {
                    Self::#fused_validate_fn::<__HOPPER_BASE>(ctx #arg_name_fragment).map(|_| ())
                }
            } else {
                quote! {
                    ::hopper::__runtime::__hopper_field_validation!(
                        ctx.program_id(), stringify!(#name), #role_label, #slot,
                        { #arg_use_stmt #(#field_checks)* Ok(()) }
                    )
                }
            };
            let fused_validator = if fuse_bump {
                quote! {
                    #[inline(always)]
                    fn #fused_validate_fn<const __HOPPER_BASE: usize>(
                        ctx: &::hopper::prelude::Context<'_>
                        #arg_param_fragment
                    ) -> ::core::result::Result<#bump_ty, ::hopper::__runtime::ProgramError> {
                        ::hopper::__runtime::__hopper_field_validation!(
                            ctx.program_id(), stringify!(#name), #role_label, #slot,
                            {
                                #arg_use_stmt
                                #(#field_checks)*
                                Ok(__hopper_validated_bump)
                            }
                        )
                    }
                }
            } else {
                TokenStream::new()
            };
            per_field_validators.push(quote! {
                #fused_validator
                /// Validate the `#field_name` account (index #idx).
                ///
                /// Generic over `__HOPPER_BASE`, the flattened slot offset
                /// of the enclosing context. `0` at the top level (where
                /// `__HOPPER_BASE + idx` const-folds back to `idx`, so the
                /// lowering is byte-identical to a non-composite context)
                /// and a concrete offset when this context is embedded as a
                /// `#[composite]` field of another.
                #[inline(always)]
                #vis fn #validate_fn<const __HOPPER_BASE: usize>(
                    ctx: &::hopper::prelude::Context<'_>
                    #arg_param_fragment
                ) -> ::core::result::Result<(), ::hopper::__runtime::ProgramError> {
                    #validator_body
                }
            });

            // Monolithic `validate` / `validate_with_args` composition.
            // Forwards whatever args were declared at the struct level
            // so each per-field validator sees the same typed bindings.
            // The base is threaded through as the const generic argument:
            // `__HOPPER_BASE` resolves to the generic param inside
            // `validate_at`, and to a `const __HOPPER_BASE: usize = 0` local
            // inside a composite-container's base-0 `validate`.
            validation_stmts.push(quote! {
                Self::#validate_fn::<#hopper_base>(ctx #arg_name_fragment)?;
            });
            // `bind()`'s sequence: same call, EXCEPT the synthetic
            // event authority, where the single fused verify replaces
            // the validator call and captures the bump for the `Bumps`
            // gather (same check, same helper, same error, same slot in
            // the ordering; just not run twice).
            if cf.synthetic == Some(SyntheticFieldRole::EventAuthority) {
                bind_validation_stmts.push(quote! {
                    let __hopper_event_authority_bump: u8 =
                        ::hopper::__runtime::cpi_event::verify_event_authority(
                            ctx.account(#slot)?,
                            ctx.program_id(),
                        )?;
                });
            } else if let Some(before_choice) = before_choice {
                binds_a_choice = true;
                let before_choice_fn =
                    format_ident!("__hopper_validate_{}_before_choice", field_name);
                if fuse_bump {
                    per_field_validators.push(quote! {
                        #[inline(always)]
                        fn #before_choice_fn<const __HOPPER_BASE: usize>(
                            ctx: &::hopper::prelude::Context<'_>
                            #arg_param_fragment
                        ) -> ::core::result::Result<#bump_ty, ::hopper::__runtime::ProgramError> {
                            ::hopper::__runtime::__hopper_field_validation!(
                                ctx.program_id(), stringify!(#name), #role_label, #slot,
                                {
                                    #arg_use_stmt
                                    #(#before_choice)*
                                    Ok(__hopper_validated_bump)
                                }
                            )
                        }
                    });
                    bind_validation_stmts.push(quote! {
                        let #bound_bump: #bump_ty =
                            Self::#before_choice_fn::<#hopper_base>(ctx #arg_name_fragment)?;
                    });
                } else if !before_choice.is_empty() {
                    per_field_validators.push(quote! {
                        #[inline(always)]
                        fn #before_choice_fn<const __HOPPER_BASE: usize>(
                            ctx: &::hopper::prelude::Context<'_>
                            #arg_param_fragment
                        ) -> ::core::result::Result<(), ::hopper::__runtime::ProgramError> {
                            ::hopper::__runtime::__hopper_field_validation!(
                                ctx.program_id(), stringify!(#name), #role_label, #slot,
                                { #arg_use_stmt #(#before_choice)* Ok(()) }
                            )
                        }
                    });
                    bind_validation_stmts.push(quote! {
                        Self::#before_choice_fn::<#hopper_base>(ctx #arg_name_fragment)?;
                    });
                }
            } else if fuse_bump {
                bind_validation_stmts.push(quote! {
                    let #bound_bump: #bump_ty = Self::#fused_validate_fn::<#hopper_base>(ctx #arg_name_fragment)?;
                });
            } else {
                bind_validation_stmts.push(quote! {
                    Self::#validate_fn::<#hopper_base>(ctx #arg_name_fragment)?;
                });
            }
        }
    }

    let check_desc_literals: Vec<_> = check_descriptions
        .iter()
        .map(|s| {
            let s = crate::names::plain_text(s);
            quote! { #s }
        })
        .collect();
    let check_count = check_descriptions.len();

    // Generate segment accessor methods with const segment bindings.
    let mut accessors = Vec::new();
    // Creation helpers of `StateMut` fields the context creates. Bind runs
    // them before it builds the bound accounts, so they are methods of a
    // small value that has the raw context and the bumps and nothing else.
    let mut creator_methods: Vec<TokenStream> = Vec::new();
    // The calls bind makes to those helpers, in field order.
    let mut held_creation_calls: Vec<TokenStream> = Vec::new();
    // `close = target` on a `StateMut` field: the account is still held
    // while the handler runs, so there is no `close_<field>()` to call from
    // inside it. These statements run after the handler returned `Ok`.
    let mut held_close_stmts: Vec<TokenStream> = Vec::new();

    for cf in &ctx_fields {
        // Composite fields expose the inner bound context through a
        // dedicated accessor emitted below, not the per-field slot
        // accessors.
        if cf.attr.composite {
            continue;
        }
        let field_name = &cf.name;
        // Base-parametric slot for accessors on the bound context (which
        // carries the `__HOPPER_BASE` const generic).
        let slot = slot_abs(cf.index);
        let layout_ty = layout_type_for_field(cf);
        let display_ty = layout_ty.as_ref().unwrap_or(&cf.ty);
        let type_ident = type_ident(display_ty)?;
        let type_upper = to_screaming_snake(&type_ident.to_string());

        // `sweep = target` emits an inherent method `sweep_<field>()`
        // on the bound context. The method moves every remaining
        // lamport from this slot into the target slot. Calling it is
        // up to the user: bind() does not auto-run sweeps because
        // handler semantics (short-circuit on error, skip cleanup on
        // failure) vary per program. Typically called in the happy
        // path right before the handler returns Ok.
        if let Some(target) = &cf.attr.sweep {
            let target_idx = ctx_fields
                .iter()
                .position(|f| &f.name == target)
                .ok_or_else(|| {
                    syn::Error::new_spanned(
                        target,
                        format!(
                            "`sweep = {}` must name a sibling field on the same context",
                            target
                        ),
                    )
                })?;
            // A self-target would credit the drain back into the slot
            // being drained: the two-step move below computes the
            // credit from the pre-drain balance, so aliasing source
            // and target would mint lamports. Statically impossible
            // is better than a runtime footgun.
            if target_idx == cf.index {
                return Err(syn::Error::new_spanned(
                    target,
                    format!(
                        "`sweep = {}` cannot target its own field; name a different sibling",
                        target
                    ),
                ));
            }
            let sweep_fn = format_ident!("sweep_{}", field_name);
            // Sibling-role lookup at the flattened, base-parametric slot
            // (composite-aware): a target declared after a `#[composite]`
            // field lives past the inner context's flattened block.
            let target_slot = slot_abs(target_idx);
            accessors.push(quote! {
                /// Drain every lamport from this slot into the declared
                /// sweep target. Call in the happy path just before
                /// returning. Returns the drained amount.
                #[inline]
                #vis fn #sweep_fn(&self)
                    -> ::core::result::Result<u64, ::hopper::__runtime::ProgramError>
                {
                    let src = self.ctx.account(#slot)?;
                    let dst = self.ctx.account(#target_slot)?;
                    // Distinct field indices can still alias one
                    // account at runtime (duplicate metas). Crediting
                    // an alias with its own pre-drain balance would
                    // mint lamports, so refuse aliases outright, the
                    // same contract as `safe_close_unchecked`.
                    if src.address() == dst.address() {
                        return ::core::result::Result::Err(
                            ::hopper::__runtime::ProgramError::InvalidArgument,
                        );
                    }
                    let amount = src.lamports();
                    if amount == 0 {
                        return ::core::result::Result::Ok(0);
                    }
                    let new_dst = dst
                        .lamports()
                        .checked_add(amount)
                        .ok_or(::hopper::__runtime::ProgramError::ArithmeticOverflow)?;
                    // Both writes flow through the runtime lamport
                    // funnel (`try_set_lamports`), so the mutation-completeness gate
                    // observes the sweep: source and target are both in
                    // the macro's implied lamport permission set.
                    dst.try_set_lamports(new_dst)?;
                    src.try_set_lamports(0)?;
                    ::core::result::Result::Ok(amount)
                }
            });
        }

        let account_fn = format_ident!("{}_account", field_name);
        accessors.push(quote! {
            /// Return the underlying Hopper account view for `#field_name`.
            #[inline(always)]
            #vis fn #account_fn(
                &self,
            ) -> ::core::result::Result<
                &::hopper::prelude::AccountView<'_>,
                ::hopper::__runtime::ProgramError,
            > {
                self.ctx.account(#slot)
            }
        });

        // Presence-aware accessor for `Option<...>` fields, so contexts
        // that do not qualify for the typed `accounts` facade (mixed
        // wrapper / layout / raw-view fields) still get a first-class
        // `None`-vs-`Some` read on the bound context.
        if option_inner_type(&cf.ty).is_some() {
            let account_opt_fn = format_ident!("{}_account_opt", field_name);
            accessors.push(quote! {
                /// Presence-aware raw view of the optional `#field_name`
                /// slot. Anchor's optional-account convention: an absent
                /// optional is passed as the executing program's own id,
                /// so this returns `None` exactly when `bind()` bound
                /// `None`. The unconditional `<field>_account()` accessor
                /// still returns the raw slot view either way.
                #[inline(always)]
                #vis fn #account_opt_fn(
                    &self,
                ) -> ::core::result::Result<
                    ::core::option::Option<&::hopper::prelude::AccountView<'_>>,
                    ::hopper::__runtime::ProgramError,
                > {
                    match self.ctx.account(#slot) {
                        ::core::result::Result::Ok(view)
                            if view.address() != self.ctx.program_id() =>
                        {
                            ::core::result::Result::Ok(::core::option::Option::Some(view))
                        }
                        _ => ::core::result::Result::Ok(::core::option::Option::None),
                    }
                }
            });
        }

        if let Some(field_ty) = layout_ty.as_ref() {
            let load_fn = format_ident!("{}_load", field_name);
            let raw_ref_fn = format_ident!("{}_raw_ref", field_name);

            accessors.push(quote! {
                /// Validate the current layout and borrow it for reading.
                #[inline(always)]
                #vis fn #load_fn(
                    &self,
                ) -> ::core::result::Result<
                    ::hopper::__runtime::Ref<'_, #field_ty>,
                    ::hopper::__runtime::ProgramError,
                > {
                    self.ctx.account(#slot)?.load::<#field_ty>()
                }
            });

            accessors.push(quote! {
                /// Explicit raw typed read of the full buffer for `#field_name`.
                #[inline(always)]
                #vis fn #raw_ref_fn(
                    &self,
                ) -> ::core::result::Result<
                    ::hopper::__runtime::Ref<'_, #field_ty>,
                    ::hopper::__runtime::ProgramError,
                > {
                    // SAFETY: `#field_ty: Pod` guarantees an alignment-one,
                    // all-bit-pattern-valid overlay. `raw_ref` checks the
                    // account length and holds its shared borrow for the
                    // returned guard. This explicitly named accessor is the
                    // caller's opt-in to bypass Hopper layout validation.
                    unsafe { self.ctx.account(#slot)?.raw_ref::<#field_ty>() }
                }
            });

            if cf.attr.is_mut {
                let load_mut_fn = format_ident!("{}_load_mut", field_name);
                let raw_mut_fn = format_ident!("{}_raw_mut", field_name);
                let segment_mut_fn = format_ident!("{}_segment_mut", field_name);
                let segment_ref_fn = format_ident!("{}_segment_ref", field_name);

                accessors.push(quote! {
                    /// Validate and mutably load the full typed layout for `#field_name`.
                    #[inline(always)]
                    #vis fn #load_mut_fn(
                        &self,
                    ) -> ::core::result::Result<
                        ::hopper::__runtime::RefMut<'_, #field_ty>,
                        ::hopper::__runtime::ProgramError,
                    > {
                        self.ctx.account(#slot)?.load_mut::<#field_ty>()
                    }
                });

                accessors.push(quote! {
                    /// Explicit raw typed write of the full buffer for `#field_name`.
                    #[inline(always)]
                    #vis fn #raw_mut_fn(
                        &self,
                ) -> ::core::result::Result<
                    ::hopper::__runtime::RefMut<'_, #field_ty>,
                    ::hopper::__runtime::ProgramError,
                > {
                    // SAFETY: `#field_ty: Pod` guarantees an alignment-one,
                    // all-bit-pattern-valid overlay. `raw_mut` checks
                    // writability and length and holds the exclusive account
                    // borrow for the returned guard. This explicitly named
                    // accessor is the caller's opt-in to bypass layout checks.
                    unsafe { self.ctx.account(#slot)?.raw_mut::<#field_ty>() }
                }
                });

                // General-purpose typed segment escape for full-mut fields.
                // Lets callers project any segment of `#field_name` without
                // pre-declaring it via `mut(field1, field2)`. The `abs_offset`
                // argument is intended to be a const segment offset (e.g.
                // `HEADER_LEN as u32 + VAULT_BALANCE_OFFSET`) so the call
                // collapses to the same const arithmetic as the named accessors.
                accessors.push(quote! {
                    /// Mutable segment escape: project an arbitrary
                    /// typed sub-slice of `#field_name`. Borrow tracking
                    /// is registered against the instruction-scoped
                    /// segment registry as a RAII **lease**. the
                    /// returned [`SegRefMut`] releases both the account
                    /// byte guard and the registry entry on drop.
                    #[inline(always)]
                    #vis fn #segment_mut_fn<__SegT: ::hopper::__runtime::Pod>(
                        &mut self,
                        abs_offset: u32,
                    ) -> ::core::result::Result<
                        ::hopper::__runtime::SegRefMut<'_, __SegT>,
                        ::hopper::__runtime::ProgramError,
                    > {
                        self.ctx.segment_mut::<__SegT>(#slot, abs_offset)
                    }
                });

                accessors.push(quote! {
                    /// Read-only segment escape: project an arbitrary
                    /// typed sub-slice of `#field_name`. The returned
                    /// [`SegRef`] is a RAII-leased guard that releases
                    /// the shared byte borrow on drop, so the same
                    /// account can be accessed in non-overlapping
                    /// segments sequentially within one instruction.
                    /// For pre-declared `read(...)` segments, prefer
                    /// the field-specific `<field>_<seg>_ref()`
                    /// accessor for type safety and clarity.
                    #[inline(always)]
                    #vis fn #segment_ref_fn<__SegT: ::hopper::__runtime::Pod>(
                        &mut self,
                        abs_offset: u32,
                    ) -> ::core::result::Result<
                        ::hopper::__runtime::SegRef<'_, __SegT>,
                        ::hopper::__runtime::ProgramError,
                    > {
                        self.ctx.segment_ref::<__SegT>(#slot, abs_offset)
                    }
                });
            }
        }

        // Generate mutable segment accessors.
        //
        // We reference both the module-level constants (`VAULT_BALANCE_OFFSET`,
        // `VAULT_BALANCE_TYPE`) emitted by `#[hopper::state]` and the inherent
        // associated constants (`Vault::BALANCE_OFFSET`) it also emits. Using
        // the inherent constant for the offset means contexts compile cleanly
        // even when the layout type is imported from another module.
        if let Some(field_ty) = layout_ty.as_ref() {
            for seg_name in &cf.attr.mut_segments {
                let fn_name = format_ident!("{}_{}_mut", field_name, seg_name);
                let seg_upper = to_screaming_snake(seg_name);
                let assoc_offset = format_ident!("{}_OFFSET", seg_upper);
                let type_alias = format_ident!("{}_{}_TYPE", type_upper, seg_upper);

                accessors.push(quote! {
                    /// Mutable access to the `#seg_name` segment of `#field_name`.
                    ///
                    /// Returns a [`SegRefMut`](::hopper::__runtime::SegRefMut)
                    ///. a RAII-leased guard that releases both the account
                    /// byte borrow and the segment registry entry on drop.
                    #[inline(always)]
                    #vis fn #fn_name(
                        &mut self,
                    ) -> ::core::result::Result<
                        ::hopper::__runtime::SegRefMut<'_, #type_alias>,
                        ::hopper::__runtime::ProgramError,
                    > {
                        // const offset folded at the call site; this lowers to a
                        // single immediate add over `data_ptr` on Solana SBF.
                        const ABS_OFFSET: u32 =
                            ::hopper::hopper_core::account::HEADER_LEN as u32 + <#field_ty>::#assoc_offset;
                        self.ctx.segment_mut::<#type_alias>(#slot, ABS_OFFSET)
                    }
                });
            }
        }

        // Generate read-only segment accessors.
        if let Some(field_ty) = layout_ty.as_ref() {
            for seg_name in &cf.attr.read_segments {
                let fn_name = format_ident!("{}_{}_ref", field_name, seg_name);
                let seg_upper = to_screaming_snake(seg_name);
                let assoc_offset = format_ident!("{}_OFFSET", seg_upper);
                let type_alias = format_ident!("{}_{}_TYPE", type_upper, seg_upper);

                accessors.push(quote! {
                    /// Read-only access to the `#seg_name` segment of `#field_name`.
                    ///
                    /// Returns a [`SegRef`](::hopper::__runtime::SegRef) - a
                    /// RAII-leased guard that releases the shared byte borrow
                    /// on drop, allowing sequential non-overlapping reads
                    /// from the same account within one instruction.
                    #[inline(always)]
                    #vis fn #fn_name(
                        &mut self,
                    ) -> ::core::result::Result<
                        ::hopper::__runtime::SegRef<'_, #type_alias>,
                        ::hopper::__runtime::ProgramError,
                    > {
                        const ABS_OFFSET: u32 =
                            ::hopper::hopper_core::account::HEADER_LEN as u32 + <#field_ty>::#assoc_offset;
                        self.ctx.segment_ref::<#type_alias>(#slot, ABS_OFFSET)
                    }
                });
            }
        }
    }

    // ── Stage 2.4 lifecycle helpers (init / realloc / close) ───────────
    //
    // Emit `init_{field}()`, `realloc_{field}()`, and `close_{field}()`
    // methods on the bound context struct so programs can execute the
    // account-lifecycle step declared in `#[account(init/realloc/close)]`
    // with one call instead of hand-plumbing the System Program CPI
    // sequence + header write + receipt.
    //
    // The helpers call into the existing declarative macros
    // (`hopper_init!`, `hopper_close!`) so there's exactly one code
    // path for CPI + zero-init + header write. That also means
    // lifecycle flows honor whatever policy those declarative macros
    // enforce (rent-exempt minimum, sentinel-protected close, etc.).
    for cf in &ctx_fields {
        if cf.attr.composite {
            continue;
        }
        let field_name = &cf.name;
        let layout_ty = layout_type_for_field(cf);
        let field_ty = layout_ty.as_ref().unwrap_or(&cf.ty);
        // Base-parametric slot for lifecycle helpers on the bound context.
        // Lifecycle features make a context non-embeddable (base is always
        // 0), so `__HOPPER_BASE + idx` folds to `idx`; the slot keeps the
        // codegen uniform. `let _ = &slot;` pins it for fields with no
        // lifecycle attrs.
        let slot = slot_abs(cf.index);
        let _ = &slot;

        let token_kind = token_creation(&cf.attr);
        if let Some(kind) = token_kind {
            // The account is a token program's, so there is no layout to
            // size and no header to write: the helper allocates it under
            // the token program and has that program initialize it.
            let kw = if cf.attr.init_if_needed {
                "init_if_needed"
            } else {
                "init"
            };
            let creatable_type = matches!(
                classify_wrapper(&cf.ty),
                Some(WrapperKind::Signer) | Some(WrapperKind::UncheckedAccount)
            ) || (classify_wrapper(&cf.ty).is_none()
                && skips_layout_validation(&cf.ty));
            if !creatable_type {
                return Err(syn::Error::new_spanned(
                    &cf.ty,
                    format!(
                        "the {} `{}` does not exist when this context binds, so its type \
                         cannot check it. Declare it `UncheckedAccount<'info>`, or \
                         `Signer<'info>` when the new address signs.",
                        kind.noun(),
                        field_name
                    ),
                ));
            }
            let signs =
                cf.attr.is_signer || matches!(classify_wrapper(&cf.ty), Some(WrapperKind::Signer));
            if cf.attr.init
                && kind != TokenCreation::Associated
                && cf.attr.seeds.is_none()
                && !signs
            {
                return Err(syn::Error::new_spanned(
                    field_name,
                    format!(
                        "the new {} `{}` must sign its own creation. Declare it \
                         `Signer<'info>`, or give it `seeds = [..], bump` so this program \
                         signs for it.",
                        kind.noun(),
                        field_name
                    ),
                ));
            }
            let payer_ident = cf
                .attr
                .payer
                .as_ref()
                .expect("validate_account_attr guarantees init/init_if_needed has payer");
            let payer_idx = sibling_index(&ctx_fields, payer_ident, "init payer")?;
            let payer_slot = slot_abs(payer_idx);
            if !ctx_fields.iter().any(|c| c.name == "system_program") {
                return Err(syn::Error::new_spanned(
                    field_name,
                    "#[account(init | init_if_needed)] requires a `system_program` field in the context",
                ));
            }
            // The token program is called by the creation, so the
            // instruction has to carry it: the field the constraint names,
            // or one called `token_program`.
            let program_constraint = match kind {
                TokenCreation::Account => &cf.attr.token_token_program,
                TokenCreation::Mint => &cf.attr.mint_token_program,
                TokenCreation::Associated => &cf.attr.associated_token_token_program,
            };
            let token_program_idx = program_constraint
                .as_ref()
                .and_then(|expr| sibling_field_named(expr, &ctx_fields))
                .or_else(|| ctx_fields.iter().position(|c| c.name == "token_program"))
                .ok_or_else(|| {
                    syn::Error::new_spanned(
                        field_name,
                        format!(
                            "`{kw}` on the {} `{}` calls the token program, which must be one \
                             of this instruction's accounts. Add a `token_program` field.",
                            kind.noun(),
                            field_name
                        ),
                    )
                })?;
            let self_ctx = quote! { self.ctx };
            // A program-derived address signs through its seeds and the
            // bump `bind()` gathered; an address that signs the
            // transaction needs nothing here.
            let (seed_prelude, signers) = if let Some(seeds) = &cf.attr.seeds {
                let seed_exprs: Vec<_> = seeds.iter().collect();
                let seed_tokens: Vec<TokenStream> =
                    seed_exprs.iter().map(|e| quote! { #e }).collect();
                let seed_binds = sibling_binds(&seed_tokens, &self_ctx);
                let seed_locals: Vec<Ident> = (0..seed_exprs.len())
                    .map(|i| format_ident!("__hopper_seed_{}", i))
                    .collect();
                let seed_local_bindings = seed_locals
                    .iter()
                    .zip(seed_exprs.iter())
                    .map(|(local, expr)| quote! { let #local = &(#expr); });
                (
                    quote! {
                        #seed_binds
                        #(#seed_local_bindings)*
                        let __hopper_bump: u8 = self.bumps.#field_name;
                        let __hopper_seeds = [
                            #( ::hopper::__runtime::Seed::from(
                                ::core::convert::AsRef::<[u8]>::as_ref(#seed_locals)
                            ), )*
                            ::hopper::__runtime::Seed::from(
                                ::core::slice::from_ref(&__hopper_bump)
                            ),
                        ];
                    },
                    quote! { &[::hopper::__runtime::Signer::from(&__hopper_seeds[..])] },
                )
            } else {
                (TokenStream::new(), quote! { &[] })
            };
            let create = match kind {
                TokenCreation::Account => {
                    let plan = token_plan_tokens(cf, kind, &self_ctx)?;
                    quote! {
                        #plan
                        #seed_prelude
                        __hopper_plan.create(__hopper_payer, __hopper_account, #signers)
                    }
                }
                TokenCreation::Associated => {
                    let (Some(mint), Some(wallet)) = (
                        &cf.attr.associated_token_mint,
                        &cf.attr.associated_token_authority,
                    ) else {
                        unreachable!("validate_account_attr requires the pair");
                    };
                    let named = |expr: &Expr, role: &str| {
                        sibling_field_named(expr, &ctx_fields).ok_or_else(|| {
                            syn::Error::new_spanned(
                                expr,
                                format!(
                                    "`associated_token::{role}` on `{field_name}` must name an \
                                     account field of this context: creating the account passes \
                                     that account to the associated token account program"
                                ),
                            )
                        })
                    };
                    let mint_slot = slot_abs(named(mint, "mint")?);
                    let wallet_slot = slot_abs(named(wallet, "authority")?);
                    let system_program_idx = ctx_fields
                        .iter()
                        .position(|c| c.name == "system_program")
                        .expect("checked above");
                    let system_program_slot = slot_abs(system_program_idx);
                    let token_program_slot = slot_abs(token_program_idx);
                    if !ctx_fields
                        .iter()
                        .any(|c| c.name == "associated_token_program")
                    {
                        return Err(syn::Error::new_spanned(
                            field_name,
                            format!(
                                "`{kw}` on the associated token account `{field_name}` calls \
                                 the associated token account program, which must be one of \
                                 this instruction's accounts. Add an \
                                 `associated_token_program` field."
                            ),
                        ));
                    }
                    // The associated token account program derives the
                    // address under, and then calls, whichever program it
                    // is handed. So the account in the token program slot
                    // has to be the program the constraints name, and the
                    // mint has to be that program's, before the call.
                    let plan = token_plan_tokens(cf, kind, &self_ctx)?;
                    quote! {
                        #plan
                        let __hopper_token_program = self.ctx.account(#token_program_slot)?;
                        if __hopper_token_program.address() != __hopper_plan.program.address()
                            || !__hopper_plan.mint.owned_by(__hopper_plan.program.address())
                        {
                            return ::core::result::Result::Err(
                                ::hopper::__runtime::ProgramError::IncorrectProgramId,
                            );
                        }
                        ::hopper::hopper_associated_token::Create {
                            payer: __hopper_payer,
                            associated_account: __hopper_account,
                            wallet: self.ctx.account(#wallet_slot)?,
                            mint: self.ctx.account(#mint_slot)?,
                            system_program: self.ctx.account(#system_program_slot)?,
                            token_program: __hopper_token_program,
                        }
                        .invoke()
                    }
                }
                TokenCreation::Mint => {
                    let config = mint_config_tokens(cf, &self_ctx)?;
                    let mut extension_binds: Vec<TokenStream> = Vec::new();
                    let mut extensions: Vec<TokenStream> = Vec::new();
                    let mut address = |expr: &Expr| {
                        let (binds, value) = address_tokens(expr, &self_ctx);
                        extension_binds.push(binds);
                        value
                    };
                    let optional = |value: Option<TokenStream>| match value {
                        Some(value) => quote! { ::core::option::Option::Some(#value) },
                        None => quote! { ::core::option::Option::None },
                    };
                    let ext = quote! { ::hopper::hopper_runtime::token_mint::MintExtension };
                    if cf.attr.ext_non_transferable {
                        extensions.push(quote! { #ext::NonTransferable });
                    }
                    if let Some(authority) = &cf.attr.ext_mint_close_authority {
                        let authority = address(authority);
                        extensions.push(quote! {
                            #ext::MintCloseAuthority(::core::option::Option::Some(#authority))
                        });
                    }
                    if let Some(delegate) = &cf.attr.ext_permanent_delegate {
                        let delegate = address(delegate);
                        extensions.push(quote! { #ext::PermanentDelegate(#delegate) });
                    }
                    if cf.attr.ext_transfer_hook_authority.is_some()
                        || cf.attr.ext_transfer_hook_program.is_some()
                    {
                        let authority = optional(
                            cf.attr
                                .ext_transfer_hook_authority
                                .as_ref()
                                .map(&mut address),
                        );
                        let program =
                            optional(cf.attr.ext_transfer_hook_program.as_ref().map(&mut address));
                        extensions.push(quote! {
                            #ext::TransferHook { authority: #authority, program_id: #program }
                        });
                    }
                    if cf.attr.ext_metadata_pointer_authority.is_some()
                        || cf.attr.ext_metadata_pointer_address.is_some()
                    {
                        let authority = optional(
                            cf.attr
                                .ext_metadata_pointer_authority
                                .as_ref()
                                .map(&mut address),
                        );
                        let metadata = optional(
                            cf.attr
                                .ext_metadata_pointer_address
                                .as_ref()
                                .map(&mut address),
                        );
                        extensions.push(quote! {
                            #ext::MetadataPointer {
                                authority: #authority,
                                metadata_address: #metadata,
                            }
                        });
                    }
                    if let Some(state) = &cf.attr.ext_default_account_state {
                        let binds = sibling_binds(&[quote! { #state }], &self_ctx);
                        extension_binds.push(binds);
                        extensions.push(quote! { #ext::DefaultAccountState((#state) as u8) });
                    }
                    let extension_count = extensions.len();
                    quote! {
                        #config
                        #(#extension_binds)*
                        let __hopper_extensions: [#ext<'_>; #extension_count] =
                            [ #(#extensions),* ];
                        #seed_prelude
                        ::hopper::hopper_runtime::token_mint::MintPlan::new(
                            __hopper_program,
                            __hopper_config,
                            &__hopper_extensions,
                        )?
                        .create(__hopper_payer, __hopper_account, #signers)
                    }
                }
            };
            let existing = if cf.attr.init_if_needed {
                // An account that already holds data was compared with the
                // constraints when the context bound.
                quote! {
                    if __hopper_account.data_len() > 0 {
                        return ::core::result::Result::Ok(());
                    }
                }
            } else {
                TokenStream::new()
            };
            let doc = format!(
                "Create the {} `{}`: allocate it under the token program and have that \
                 program initialize it with the declared constraints.{}",
                kind.noun(),
                field_name,
                if cf.attr.init_if_needed {
                    " Does nothing when the account already holds data."
                } else {
                    ""
                }
            );
            // The constraint expressions may name declared instruction
            // arguments, so the helper takes them like a seeded init does.
            let init_arg_fragment = if has_instruction_args {
                let aps = arg_params.clone();
                quote! { , #(#aps),* }
            } else {
                TokenStream::new()
            };
            let real_init_fn = format_ident!("__hopper_init_{}", field_name);
            accessors.push(quote! {
                #[doc = #doc]
                #[doc(hidden)]
                #[allow(unused_variables)]
                #vis fn #real_init_fn(&self #init_arg_fragment) -> ::core::result::Result<(), ::hopper::__runtime::ProgramError> {
                    // Named so that a sibling the constraints mention,
                    // bound below under its own field name, cannot take
                    // their place.
                    let __hopper_account = self.ctx.account(#slot)?;
                    #existing
                    let __hopper_payer = self.ctx.account(#payer_slot)?;
                    #create
                }
            });
        }

        if token_kind.is_none() && (cf.attr.init || cf.attr.init_if_needed) {
            let is_if_needed = cf.attr.init_if_needed;
            let payer_ident = cf
                .attr
                .payer
                .as_ref()
                .expect("validate_account_attr guarantees init/init_if_needed has payer");
            let payer_idx = ctx_fields
                .iter()
                .position(|c| c.name == *payer_ident)
                .ok_or_else(|| {
                    syn::Error::new_spanned(
                        payer_ident,
                        format!(
                            "init payer `{}`: no field named `{}` in this context",
                            payer_ident, payer_ident
                        ),
                    )
                })?;
            // Find the system_program field. by convention named
            // `system_program` and typed as AccountView or Program<'info, System>.
            let system_program_idx = ctx_fields
                .iter()
                .position(|c| c.name == format_ident!("system_program"))
                .ok_or_else(|| {
                    syn::Error::new_spanned(
                        field_name,
                        "#[account(init | init_if_needed)] requires a `system_program` field in the context",
                    )
                })?;
            // A field that states no `space` allocates its layout's one
            // fixed size. A layout with a tail has no such size and does
            // not implement `FixedSpace`, so leaving `space` off there is a
            // compile error that says to state it.
            let space_expr = match &cf.attr.space {
                None if cf.attr.seed_pair.is_some() => quote!(<#field_ty>::LEN),
                Some(expr) => quote! { #expr },
                None => quote! {
                    <#field_ty as ::hopper::hopper_runtime::layout::FixedSpace>::SPACE
                },
            };
            // Sibling-role lookups at their flattened, base-parametric
            // slots (composite-aware): a payer / system_program declared
            // after a `#[composite]` field lives past the inner
            // context's flattened block, so the raw field position would
            // read the wrong account there.
            let payer_slot = slot_abs(payer_idx);
            let system_program_slot = slot_abs(system_program_idx);

            // PDA-aware account creation.
            //
            // The System Program requires the created (or allocated +
            // assigned) account to SIGN. A fresh keypair signs the
            // transaction itself, but a PDA declared with `seeds = [...]`
            // can only sign via `invoke_signed` with its derivation
            // seeds + canonical bump. The pre-fix emission always used
            // the unsigned `invoke()`, so `#[account(init, seeds = ...)]`
            // validated the PDA and then failed the CPI at runtime.
            //
            // The bump comes from `self.bumps.<field>`: `bind()` gathered
            // it before any lifecycle helper can run, and for `init` the
            // attribute grammar guarantees `seeds` implies `bump`.
            // `seeds_fn` fields keep the unsigned path (their seed count
            // is not known at expansion time); non-PDA inits are
            // unaffected (`signers = &[]` is the old behavior).
            // `rent = <expr>`: the caller quotes the balance. The runtime
            // compares every writable account's balance with its
            // rent-exempt minimum when the transaction ends and refuses one
            // that is new and holds some lamports but too few, so a quote
            // between one lamport and the minimum fails the transaction and
            // a high one costs the payer, with the payer's signature on it.
            // Zero is the one figure the runtime lets through: an account
            // with no lamports is not underfunded, it is dropped, after the
            // instruction that created it has succeeded. That one is
            // refused here.
            let init_rent = match &cf.attr.quoted_rent {
                Some(quote_expr) => {
                    let self_ctx_ref = quote! { self.ctx };
                    let quote_binds = sibling_binds(&[quote! { #quote_expr }], &self_ctx_ref);
                    quote! {
                        |_: usize| -> ::core::result::Result<
                            u64,
                            ::hopper::__runtime::ProgramError,
                        > {
                            #quote_binds
                            match #quote_expr {
                                0u64 => ::core::result::Result::Err(
                                    ::hopper::__runtime::ProgramError::AccountNotRentExempt,
                                ),
                                __hopper_quote => ::core::result::Result::Ok(__hopper_quote),
                            }
                        }
                    }
                }
                None if rent_uses == 1
                    && !nests_a_context
                    && matches!(
                        classify_wrapper(&cf.ty),
                        Some(WrapperKind::InitAccount { .. })
                    )
                    && cf.attr.seeds.is_some() =>
                {
                    quote! { ::hopper::__runtime::rent::minimum_balance_once_signed }
                }
                None => read_rent.clone(),
            };
            let init_takes_args =
                has_instruction_args && (cf.attr.seeds.is_some() || cf.attr.quoted_rent.is_some());
            let gate = if init_at_bind(cf, &context_options) && clean_gate {
                quote! { (__HOPPER_BASE == 0 && self.ctx.is_entry_ungated()) }
            } else {
                quote! { false }
            };
            let init_ungated = if held_init(cf) {
                quote! { , entry_ungated = #gate, share_funded = (__HOPPER_SITE & ::hopper::hopper_runtime::system::SHARED_CREATE_SITE != 0) }
            } else if init_at_bind(cf, &context_options) && clean_gate {
                quote! { , entry_ungated = #gate }
            } else {
                TokenStream::new()
            };
            let init_invoke = if let Some(seeds) = &cf.attr.seeds {
                let seed_exprs: Vec<_> = seeds.iter().collect();
                // Sibling accounts named by the PDA-init seeds resolve as
                // `&AccountView` locals bound off `self.ctx` (Anchor
                // parity), the same as the validator path above.
                let self_ctx_ref = quote! { self.ctx };
                let mut init_seed_exprs: Vec<TokenStream> =
                    seed_exprs.iter().map(|e| quote! { #e }).collect();
                for (i, reader) in &cf.attr.field_seeds {
                    init_seed_exprs[*i] = quote!(#reader);
                }
                let init_seed_binds = sibling_binds(&init_seed_exprs, &self_ctx_ref);
                // Bind each seed to a lifetime-extended local BEFORE building
                // the `Seed` array. `let s = &(expr);` extends an owned seed's
                // temporary to the block scope (a `&(expr)` buried in the
                // `Seed::from(..)` call arg would not extend, so the array
                // would dangle across the `hopper_init!` CPI, E0716).
                let seed_locals: Vec<Ident> = (0..seed_exprs.len())
                    .map(|i| format_ident!("__hopper_seed_{}", i))
                    .collect();
                let seed_local_bindings = seed_locals
                    .iter()
                    .zip(init_seed_exprs.iter())
                    .map(|(local, expr)| quote! { let #local = &(#expr); });
                // A layout that declares its seeds stores the variable ones
                // the creation is signed with, each at its place in the
                // layout's declared seeds, after the constant ones are
                // checked to be the layout's; any other layout gets its
                // header and, if it marks one, its `#[bump]` byte. The
                // layout's constant picks the form, so a program holds the
                // one it needs.
                //
                // A bump the caller supplies to a layout that declares seeds
                // is checked to be the canonical one, unless the layout says
                // `any_bump`, so the bump such an account stores always is
                // and one set of seeds has one account. Nothing to check for
                // 255; one hash and one curve test for each bump skipped
                // otherwise. Bare `bump` found the canonical one already.
                let canonical_check = if matches!(cf.attr.bump, Some(BumpSpec::Stored(_))) {
                    quote! {
                        if !<#field_ty as ::hopper::__runtime::LayoutContract>::SEEDS_ANY_BUMP {
                            ::hopper::pda::require_canonical_bump(
                                &[ #( ::core::convert::AsRef::<[u8]>::as_ref(#seed_locals) ),* ],
                                __hopper_bump,
                                self.ctx.program_id(),
                            )?;
                        }
                    }
                } else {
                    TokenStream::new()
                };
                let (stored_seed_asserts, stored, constants) = stored_seed_positions(
                    &cf.name,
                    field_ty,
                    &seed_exprs,
                    &seed_is_variable,
                    cf.attr.stored_seeds,
                );
                let pairs = stored.iter().map(|(index, _)| {
                    let local = &seed_locals[*index];
                    quote! { (#index, ::core::convert::AsRef::<[u8]>::as_ref(#local)) }
                });
                let constant_checks = constants.iter().map(|(index, _)| {
                    let local = &seed_locals[*index];
                    quote! {
                        ::hopper::__runtime::layout::check_constant_seed::<#field_ty>(
                            #index,
                            ::core::convert::AsRef::<[u8]>::as_ref(#local),
                        )?;
                    }
                });
                let paired = cf
                    .attr
                    .seed_pair
                    .as_ref()
                    .map(|arg| quote!(, seed_pair = #arg));
                let seeded_creation = quote! {
                    #(#constant_checks)*
                    #canonical_check
                    ::hopper::hopper_init!(
                        @derive_seeded
                        __hopper_payer,
                        __hopper_account,
                        __hopper_system_program,
                        self.ctx.program_id(),
                        #field_ty,
                        #space_expr,
                        signers = &[::hopper::__runtime::Signer::from(&__hopper_seeds[..])],
                        bump = ::core::option::Option::Some(__hopper_bump),
                        stored_seeds = [#(#pairs),*],
                        rent = #init_rent
                        #init_ungated #paired
                    )
                };
                // `seeds::stored` says the layout declares seeds, and the
                // asserts refuse one that does not: the seeded creation is
                // the only one. Otherwise the layout's constant picks.
                let creation = if cf.attr.stored_seeds {
                    seeded_creation
                } else {
                    quote! {
                        if <#field_ty as ::hopper::__runtime::LayoutContract>::SEED_PARTS.is_empty() {
                            ::hopper::hopper_init!(
                                @derive_plain
                                __hopper_payer,
                                __hopper_account,
                                __hopper_system_program,
                                self.ctx.program_id(),
                                #field_ty,
                                #space_expr,
                                signers = &[::hopper::__runtime::Signer::from(&__hopper_seeds[..])],
                                bump = ::core::option::Option::Some(__hopper_bump),
                                rent = #init_rent
                                #init_ungated
                            )
                        } else {
                            #seeded_creation
                        }
                    }
                };
                quote! {
                    {
                        #stored_seed_asserts
                        #init_seed_binds
                        #(#seed_local_bindings)*
                        let __hopper_bump: u8 = self.bumps.#field_name;
                        let __hopper_seeds = [
                            #( ::hopper::__runtime::Seed::from(
                                ::core::convert::AsRef::<[u8]>::as_ref(#seed_locals)
                            ), )*
                            ::hopper::__runtime::Seed::from(
                                ::core::slice::from_ref(&__hopper_bump)
                            ),
                        ];
                        #creation
                    }
                }
            } else {
                let refusal = refuse_declared_seeds(
                    field_ty,
                    "this layout declares the seeds its address derives from, so it is created at them: give this `init` field `seeds = [..]` and a `bump`",
                );
                quote! {
                    {
                        #refusal
                        ::hopper::hopper_init!(
                            @derive_plain
                            __hopper_payer,
                            __hopper_account,
                            __hopper_system_program,
                            self.ctx.program_id(),
                            #field_ty,
                            #space_expr,
                            signers = &[],
                            bump = ::core::option::Option::<u8>::None,
                            rent = #init_rent
                            #init_ungated
                        )
                    }
                }
            };

            // Two emission shapes:
            //
            //   init            - call hopper_init! to create the account
            //                     (one CreateAccountAllowPrefund CPI, pre-funded or not)
            //                     a zero-data account, then write the header.
            //
            //   init_if_needed  - skip the lifecycle CPI entirely
            //                     when the account already has data.
            //                     The account is then assumed to be
            //                     set up by a prior invocation; the
            //                     caller is responsible for verifying
            //                     the existing layout separately.
            let body = if is_if_needed {
                quote! {
                    let __hopper_account = self.ctx.account(#slot)?;
                    if __hopper_account.data_len() > 0 {
                        // Already allocated; nothing to do. Caller
                        // should still validate the layout via
                        // `<ctx>_load()` or equivalent.
                        return ::core::result::Result::Ok(());
                    }
                    let __hopper_payer = self.ctx.account(#payer_slot)?;
                    let __hopper_system_program = self.ctx.account(#system_program_slot)?;
                    #init_invoke
                }
            } else {
                quote! {
                    let __hopper_payer = self.ctx.account(#payer_slot)?;
                    let __hopper_account = self.ctx.account(#slot)?;
                    let __hopper_system_program = self.ctx.account(#system_program_slot)?;
                    #init_invoke
                }
            };

            let doc = if is_if_needed {
                "Create the account via one System Program CreateAccountAllowPrefund CPI if it doesn't exist yet (init_if_needed). \
                 If the account is already allocated (data_len > 0) the helper returns Ok(()) without \
                 touching lamports or data - caller is responsible for validating the existing layout."
            } else {
                "Create the account via one System Program CreateAccountAllowPrefund CPI, zero-init its data, and write the Hopper header. \
                  Errors if the account already has data."
            };

            // Seed expressions may reference declared instruction args
            // (`seeds = [b"vault", nonce.to_le_bytes().as_ref()]`), so a
            // seeded init helper threads the args through its signature
            // exactly like the metadata CPI helpers do. Arg-less contexts
            // and unseeded inits keep the zero-arg shape.
            let init_arg_fragment = if init_takes_args {
                let aps = arg_params.clone();
                quote! { , #(#aps),* }
            } else {
                TokenStream::new()
            };

            // The threaded args exist for the seed expressions; an arg the
            // seeds never name (a `bump = <arg>` proof, say) is legitimately
            // unused here and must not warn at the user's attribute site.
            let real_init_fn = format_ident!("__hopper_init_{}", field_name);
            let real_init_vis = if init_at_bind(cf, &context_options) {
                TokenStream::new()
            } else {
                quote! { #vis }
            };
            let helper = quote! {
                #[doc = #doc]
                #[doc(hidden)]
                #[inline]
                #[allow(unused_variables)]
                #real_init_vis fn #real_init_fn(&self #init_arg_fragment) -> ::core::result::Result<(), ::hopper::__runtime::ProgramError> {
                    #body
                }
            };
            // A `StateMut` field is created before the bound accounts
            // exist: the hold it is built with is taken on the account the
            // helper just wrote. The helper reads `self.ctx` and
            // `self.bumps` only, which the creator value also has, so the
            // same body serves both.
            if held_init(cf) {
                let call_args = if init_takes_args {
                    quote! { #(#arg_names),* }
                } else {
                    TokenStream::new()
                };
                creator_methods.push(helper);
                let line = format!(
                    "{}.{} failed: {}",
                    name,
                    field_name,
                    if cf.attr.init_if_needed {
                        "init_if_needed"
                    } else {
                        "init"
                    }
                );
                held_creation_calls.push(quote! {
                    ::hopper::__runtime::__hopper_named_try!(
                        #line,
                        __hopper_creator.#real_init_fn(#call_args)
                    );
                });
            } else {
                accessors.push(helper);
            }

            // Initialization values are an open trait on the input, not a new
            // requirement on every hand-written layout. Not offered for
            // `init_if_needed`, where it could reset an account's data, or
            // for a `StateMut` field, which the handler writes in place.
            if cf.attr.init && !held_init(cf) {
                let init_with_fn = format_ident!("init_{}_with", field_name);
                let real_init_fn = format_ident!("__hopper_init_{}", field_name);
                let call_args = if init_takes_args {
                    quote! { #(#arg_names),* }
                } else {
                    TokenStream::new()
                };
                let create = if init_at_bind(cf, &context_options) {
                    TokenStream::new()
                } else {
                    quote! { self.#real_init_fn(#call_args)?; }
                };
                accessors.push(quote! {
                    /// Write the first values into the account `init`
                    /// creates, through a checked mutable layout, from named
                    /// values or an application-defined initializer. Where
                    /// the account is created when the context binds, it is
                    /// there already; a field marked `manual` is created
                    /// here first. Dynamic tails require separate
                    /// initialization. Propagate errors to the instruction
                    /// boundary for transaction rollback; this helper does
                    /// not undo a successful CPI locally.
                    #[inline]
                    #[allow(unused_variables)]
                    #vis fn #init_with_fn<__HopperFields>(
                        &self,
                        __hopper_fields: __HopperFields
                        #init_arg_fragment
                    ) -> ::hopper::__runtime::ProgramResult
                    where
                        __HopperFields: ::hopper::__runtime::AccountFields<Layout = #field_ty>,
                    {
                        #create
                        let mut __hopper_layout = self.ctx.account(#slot)?.load_mut::<#field_ty>()?;
                        ::hopper::__runtime::AccountFields::write(__hopper_fields, &mut __hopper_layout)
                    }
                });
            }
        }

        // `init_<field>`: the account is created when the context binds,
        // and the call does nothing and is deprecated, or, for a field
        // marked `manual`, the call creates it. A `StateMut` field never
        // had the call, so it gets neither form.
        if (cf.attr.init || cf.attr.init_if_needed) && !held_init(cf) {
            let init_fn = format_ident!("init_{}", field_name);
            let real_init_fn = format_ident!("__hopper_init_{}", field_name);
            let takes_args = has_instruction_args
                && (cf.attr.seeds.is_some()
                    || cf.attr.quoted_rent.is_some()
                    || token_creation(&cf.attr).is_some());
            let (params, call_args) = if takes_args {
                let aps = arg_params.clone();
                (quote! { , #(#aps),* }, quote! { #(#arg_names),* })
            } else {
                (TokenStream::new(), TokenStream::new())
            };
            if init_at_bind(cf, &context_options) {
                accessors.push(quote! {
                    /// Nothing to do: `init` created the account when the
                    /// context bound, before the handler ran.
                    #[deprecated(
                        note = "`init` creates the account when the context binds, before the handler runs, so this call does nothing. Remove it, or write `manual` on the field to create the account with this call"
                    )]
                    #[inline(always)]
                    #[allow(unused_variables)]
                    #vis fn #init_fn(&self #params) -> ::core::result::Result<(), ::hopper::__runtime::ProgramError> {
                        ::core::result::Result::Ok(())
                    }
                });
            } else {
                accessors.push(quote! {
                    /// Create the account. The field is marked `manual`, so
                    /// the context did not create it when it bound.
                    #[inline(always)]
                    #vis fn #init_fn(&self #params) -> ::core::result::Result<(), ::hopper::__runtime::ProgramError> {
                        self.#real_init_fn(#call_args)
                    }
                });
            }
        }

        if let (
            Some(name_expr),
            Some(symbol_expr),
            Some(uri_expr),
            Some(sfbp_expr),
            Some(mint_ident),
            Some(mint_authority_ident),
            Some(payer_ident),
            Some(update_authority_ident),
            Some(system_program_ident),
        ) = (
            &cf.attr.metadata_name,
            &cf.attr.metadata_symbol,
            &cf.attr.metadata_uri,
            &cf.attr.metadata_seller_fee_basis_points,
            &cf.attr.metadata_mint,
            &cf.attr.metadata_mint_authority,
            &cf.attr.metadata_payer,
            &cf.attr.metadata_update_authority,
            &cf.attr.metadata_system_program,
        ) {
            let create_fn = format_ident!("create_{}", field_name);
            let mint_idx = sibling_index(&ctx_fields, mint_ident, "metadata::mint")?;
            let mint_authority_idx = sibling_index(
                &ctx_fields,
                mint_authority_ident,
                "metadata::mint_authority",
            )?;
            let payer_idx = sibling_index(&ctx_fields, payer_ident, "metadata::payer")?;
            let update_authority_idx = sibling_index(
                &ctx_fields,
                update_authority_ident,
                "metadata::update_authority",
            )?;
            let system_program_idx = sibling_index(
                &ctx_fields,
                system_program_ident,
                "metadata::system_program",
            )?;
            // Every sibling role resolves at its flattened,
            // base-parametric slot (composite-aware).
            let mint_slot = slot_abs(mint_idx);
            let mint_authority_slot = slot_abs(mint_authority_idx);
            let payer_slot = slot_abs(payer_idx);
            let update_authority_slot = slot_abs(update_authority_idx);
            let system_program_slot = slot_abs(system_program_idx);
            let rent_expr = if let Some(rent_ident) = &cf.attr.metadata_rent {
                let rent_idx = sibling_index(&ctx_fields, rent_ident, "metadata::rent")?;
                let rent_slot = slot_abs(rent_idx);
                quote! { ::core::option::Option::Some(self.ctx.account(#rent_slot)?) }
            } else {
                quote! { ::core::option::Option::None }
            };
            let is_mutable_expr = if let Some(expr) = &cf.attr.metadata_is_mutable {
                quote! { (#expr) }
            } else {
                quote! { true }
            };
            let method_arg_fragment = if has_instruction_args {
                let aps = arg_params.clone();
                quote! { , #(#aps),* }
            } else {
                TokenStream::new()
            };

            accessors.push(quote! {
                /// Invoke Metaplex `CreateMetadataAccountV3` using the
                /// `metadata::*` accounts and data declared on this field.
                #[inline]
                #vis fn #create_fn(
                    &self
                    #method_arg_fragment
                ) -> ::core::result::Result<(), ::hopper::__runtime::ProgramError> {
                    ::hopper::hopper_metaplex::CreateMetadataAccountV3 {
                        metadata: self.ctx.account(#slot)?,
                        mint: self.ctx.account(#mint_slot)?,
                        mint_authority: self.ctx.account(#mint_authority_slot)?,
                        payer: self.ctx.account(#payer_slot)?,
                        update_authority: self.ctx.account(#update_authority_slot)?,
                        system_program: self.ctx.account(#system_program_slot)?,
                        rent: #rent_expr,
                        data: ::hopper::hopper_metaplex::DataV2::simple(
                            #name_expr,
                            #symbol_expr,
                            #uri_expr,
                            (#sfbp_expr) as u16,
                        ),
                        is_mutable: #is_mutable_expr,
                    }.invoke()
                }
            });
        }

        if let (
            Some(max_supply_expr),
            Some(mint_ident),
            Some(metadata_ident),
            Some(update_authority_ident),
            Some(mint_authority_ident),
            Some(payer_ident),
            Some(token_program_ident),
            Some(system_program_ident),
        ) = (
            &cf.attr.master_edition_max_supply,
            &cf.attr.master_edition_mint,
            &cf.attr.master_edition_metadata,
            &cf.attr.master_edition_update_authority,
            &cf.attr.master_edition_mint_authority,
            &cf.attr.master_edition_payer,
            &cf.attr.master_edition_token_program,
            &cf.attr.master_edition_system_program,
        ) {
            let create_fn = format_ident!("create_{}", field_name);
            let mint_idx = sibling_index(&ctx_fields, mint_ident, "master_edition::mint")?;
            let metadata_idx =
                sibling_index(&ctx_fields, metadata_ident, "master_edition::metadata")?;
            let update_authority_idx = sibling_index(
                &ctx_fields,
                update_authority_ident,
                "master_edition::update_authority",
            )?;
            let mint_authority_idx = sibling_index(
                &ctx_fields,
                mint_authority_ident,
                "master_edition::mint_authority",
            )?;
            let payer_idx = sibling_index(&ctx_fields, payer_ident, "master_edition::payer")?;
            let token_program_idx = sibling_index(
                &ctx_fields,
                token_program_ident,
                "master_edition::token_program",
            )?;
            let system_program_idx = sibling_index(
                &ctx_fields,
                system_program_ident,
                "master_edition::system_program",
            )?;
            // Every sibling role resolves at its flattened,
            // base-parametric slot (composite-aware).
            let mint_slot = slot_abs(mint_idx);
            let metadata_slot = slot_abs(metadata_idx);
            let update_authority_slot = slot_abs(update_authority_idx);
            let mint_authority_slot = slot_abs(mint_authority_idx);
            let payer_slot = slot_abs(payer_idx);
            let token_program_slot = slot_abs(token_program_idx);
            let system_program_slot = slot_abs(system_program_idx);
            let rent_expr = if let Some(rent_ident) = &cf.attr.master_edition_rent {
                let rent_idx = sibling_index(&ctx_fields, rent_ident, "master_edition::rent")?;
                let rent_slot = slot_abs(rent_idx);
                quote! { ::core::option::Option::Some(self.ctx.account(#rent_slot)?) }
            } else {
                quote! { ::core::option::Option::None }
            };
            let method_arg_fragment = if has_instruction_args {
                let aps = arg_params.clone();
                quote! { , #(#aps),* }
            } else {
                TokenStream::new()
            };

            accessors.push(quote! {
                /// Invoke Metaplex `CreateMasterEditionV3` using the
                /// `master_edition::*` accounts and max_supply declared
                /// on this field.
                #[inline]
                #vis fn #create_fn(
                    &self
                    #method_arg_fragment
                ) -> ::core::result::Result<(), ::hopper::__runtime::ProgramError> {
                    let __max_supply: ::core::option::Option<u64> =
                        ::hopper::hopper_metaplex::IntoMasterEditionMaxSupply::into_master_edition_max_supply(
                            #max_supply_expr
                        );
                    ::hopper::hopper_metaplex::CreateMasterEditionV3 {
                        edition: self.ctx.account(#slot)?,
                        mint: self.ctx.account(#mint_slot)?,
                        update_authority: self.ctx.account(#update_authority_slot)?,
                        mint_authority: self.ctx.account(#mint_authority_slot)?,
                        payer: self.ctx.account(#payer_slot)?,
                        metadata: self.ctx.account(#metadata_slot)?,
                        token_program: self.ctx.account(#token_program_slot)?,
                        system_program: self.ctx.account(#system_program_slot)?,
                        rent: #rent_expr,
                        max_supply: __max_supply,
                    }.invoke()
                }
            });
        }

        // ── Seeds written once: `sign_as_{field}` ───────────────────────
        //
        // A field that declares `seeds` and `bump` under this program has
        // already said everything a CPI signer needs. The accessor rebuilds
        // the same seed list, appends the bump gathered at bind, and hands
        // the closure a one-element signer array, so no handler spells the
        // seeds a second time and a seed that changes in the context changes
        // in every CPI with it.
        //
        // The seed expressions are evaluated inside the one statement that
        // calls the closure, the way the validator evaluates them inside its
        // one verify call, so a seed that is a temporary (`id.to_le_bytes()`)
        // lives exactly as long as the signer that points at it.
        //
        // A `StateMut` field is lent for the call: its closure also gets the
        // account view and the state, and the accessor takes `&mut self`.
        // `seeds::program` names another program's PDA, which this program
        // cannot sign for, and an optional slot may hold no account, so
        // neither gets the accessor. Nor does a list with a `_` in it: a
        // signer needs every seed, and the list leaves one unnamed.
        if let (Some(seeds), Some(_)) = (&cf.attr.seeds, &cf.attr.bump) {
            if cf.attr.seeds_program.is_none()
                && option_inner_type(&cf.ty).is_none()
                && !has_wildcard_seed(&cf.attr)
            {
                let sign_fn = format_ident!("sign_as_{}", field_name);
                let mut seed_exprs: Vec<TokenStream> =
                    seeds.iter().map(|e| quote! { #e }).collect();
                for (i, reader) in &cf.attr.field_seeds {
                    seed_exprs[*i] = quote!(#reader);
                }
                // The source counter can advance before the first CPI. Use
                // the word saved by init, with its original eight-byte width.
                let signed_pair = if cf.attr.seed_pair.is_some() {
                    let Some(last) = seed_exprs.last_mut() else {
                        return Err(syn::Error::new_spanned(
                            &cf.name,
                            "seed_pair requires a final seed",
                        ));
                    };
                    *last = quote!(__hopper_pair_seed);
                    quote! {
                        let __hopper_pair_seed = self.accounts.#field_name.seed_pair()?.seed.to_le_bytes();
                    }
                } else {
                    TokenStream::new()
                };
                let self_ctx_ref = quote! { self.ctx };
                let seed_binds = sibling_binds(&seed_exprs, &self_ctx_ref);
                let method_arg_fragment = if has_instruction_args {
                    let aps = arg_params.clone();
                    quote! { , #(#aps),* }
                } else {
                    TokenStream::new()
                };
                let signers = quote! {
                    &[::hopper::cpi::Signer::from(&[
                        #( ::hopper::cpi::Seed::from(
                            ::core::convert::AsRef::<[u8]>::as_ref(&(#seed_exprs))
                        ), )*
                        ::hopper::cpi::Seed::from(&__hopper_bump[..]),
                    ][..])]
                };
                let held_inner = match classify_wrapper(&cf.ty) {
                    Some(WrapperKind::Account {
                        inner,
                        hold: Hold::Exclusive,
                    }) => Some(inner),
                    _ => None,
                };
                if let Some(inner) = held_inner {
                    accessors.push(quote! {
                        /// Sign a CPI as `#field_name`, with the seeds declared
                        /// on the field and the bump gathered at bind.
                        ///
                        /// The account is held, so it is lent for the call:
                        /// the closure gets the account view to name in the
                        /// CPI (read-only), the state to read from, and the
                        /// signer array to pass to `invoke_signed`. The hold
                        /// resumes when the closure returns.
                        #[inline]
                        #[allow(unused_variables)]
                        #vis fn #sign_fn<__HopperR>(
                            &mut self
                            #method_arg_fragment,
                            __hopper_f: impl ::core::ops::FnOnce(
                                &::hopper::prelude::AccountView<'_>,
                                &#inner,
                                &[::hopper::cpi::Signer<'_, '_>; 1],
                            ) -> ::core::result::Result<__HopperR, ::hopper::__runtime::ProgramError>,
                        ) -> ::core::result::Result<__HopperR, ::hopper::__runtime::ProgramError> {
                            #seed_binds
                            let __hopper_bump = [self.bumps.#field_name];
                            #signed_pair
                            self.accounts.#field_name.lend(|__hopper_account, __hopper_state| {
                                __hopper_f(__hopper_account, __hopper_state, #signers)
                            })
                        }
                    });
                } else {
                    accessors.push(quote! {
                        /// Sign a CPI as `#field_name`, with the seeds declared
                        /// on the field and the bump gathered at bind. The
                        /// closure gets the signer array to pass to
                        /// `invoke_signed`.
                        #[inline]
                        #[allow(unused_variables)]
                        #vis fn #sign_fn<__HopperR>(
                            &self
                            #method_arg_fragment,
                            __hopper_f: impl ::core::ops::FnOnce(
                                &[::hopper::cpi::Signer<'_, '_>; 1],
                            ) -> ::core::result::Result<__HopperR, ::hopper::__runtime::ProgramError>,
                        ) -> ::core::result::Result<__HopperR, ::hopper::__runtime::ProgramError> {
                            #seed_binds
                            let __hopper_bump = [self.bumps.#field_name];
                            __hopper_f(#signers)
                        }
                    });
                }
            }
        }

        if let Some(close_target) = &cf.attr.close {
            let close_fn = format_ident!("close_{}", field_name);
            let close_target_idx = ctx_fields
                .iter()
                .position(|c| c.name == *close_target)
                .ok_or_else(|| {
                    syn::Error::new_spanned(
                        close_target,
                        format!(
                            "close target `{}`: no field named `{}` in this context",
                            close_target, close_target
                        ),
                    )
                })?;
            // Sibling-role lookup at the flattened, base-parametric slot
            // (composite-aware).
            let close_target_slot = slot_abs(close_target_idx);
            if field_is_held(&cf.ty) {
                held_close_stmts.push(quote! {
                    ::hopper::hopper_close!(
                        ctx.account(#slot)?,
                        ctx.account(#close_target_slot)?,
                        ctx.program_id()
                    )?;
                });
            } else {
                accessors.push(quote! {
                /// Drain lamports from `#field_name` into the declared
                /// close target and mark the data for reclaim. Uses the
                /// sentinel-protected close path so a double-close (via
                /// a re-entered instruction) is detected rather than
                /// silently zeroing a reused account.
                #[inline]
                #vis fn #close_fn(&self) -> ::core::result::Result<(), ::hopper::__runtime::ProgramError> {
                    let account = self.ctx.account(#slot)?;
                    let destination = self.ctx.account(#close_target_slot)?;
                    ::hopper::hopper_close!(account, destination, self.ctx.program_id())
                }
            });
            }
        }

        if let Some(realloc_expr) = &cf.attr.realloc {
            let realloc_fn = format_ident!("realloc_{}", field_name);
            let payer_path = cf
                .attr
                .realloc_payer
                .as_ref()
                .map(|p_ident| {
                    let p_idx = ctx_fields
                        .iter()
                        .position(|c| c.name == *p_ident)
                        .ok_or_else(|| {
                            syn::Error::new_spanned(
                                p_ident,
                                format!(
                                    "realloc_payer `{}`: no field named `{}` in this context",
                                    p_ident, p_ident
                                ),
                            )
                        })?;
                    // Flattened, base-parametric slot (composite-aware).
                    let p_slot = slot_abs(p_idx);
                    Ok::<_, syn::Error>(quote! { Some(self.ctx.account(#p_slot)?) })
                })
                .transpose()?
                .unwrap_or_else(|| quote! { None });

            // The resize floor: a typed field may never shrink below the
            // length its own layout needs to load, or the account bricks
            // (every later bind fails `AccountDataTooSmall` with the rent
            // still locked). Raw and unchecked fields carry no layout, so
            // they keep the unbounded resize.
            let realloc_effective_ty: &Type = option_inner_type(&cf.ty).unwrap_or(&cf.ty);
            //
            // A layout with no header is loaded only at the length of one
            // of its revisions, with its tag last, and a resize moves no
            // tag: it is refused when the program builds. Such an account
            // grows with `grow_paid_by`, a generated `set_<field>_paid_by`
            // or `receive_system_transfer_growing`.
            let realloc_floor = match classify_wrapper(realloc_effective_ty) {
                Some(WrapperKind::Account { inner, .. }) => quote! {
                    {
                        const _: () = ::core::assert!(!<#inner as ::hopper::__runtime::LayoutContract>::PAIRED,
                            "the immutable seed pair fixes account length at creation");
                        const _: () = ::core::assert!(!<#inner as ::hopper::__runtime::LayoutContract>::TAG0,
                            "`realloc` cannot change the length of an account with no header: grow it with `grow_paid_by` or a generated `set_<field>_paid_by`");
                        <#inner as ::hopper::__runtime::LayoutContract>::required_len()
                    }
                },
                None if !skips_layout_validation(realloc_effective_ty) => quote! {
                    {
                        const _: () = ::core::assert!(!<#realloc_effective_ty as ::hopper::__runtime::LayoutContract>::TAG0,
                            "`realloc` cannot change the length of an account with no header: grow it with `grow_paid_by` or a generated `set_<field>_paid_by`");
                        <#realloc_effective_ty as ::hopper::__runtime::LayoutContract>::required_len()
                    }
                },
                _ => quote! { 0usize },
            };

            // A `StateMut` field is resized before the bound accounts
            // exist, as a held field is created: the hold is then taken on
            // an account that already has its new length, and the handler
            // writes into the room straight away. The length expression
            // may name the context's instruction arguments, which `bind`
            // has in scope. The body reads `self.ctx` only, which the
            // creator value has too.
            let held_resize = field_is_held(&cf.ty);
            let (resize_fn, resize_params, resize_doc_hidden) = if held_resize {
                let aps = arg_params.clone();
                (
                    format_ident!("__hopper_size_{}", field_name),
                    quote! { #(, #aps)* },
                    quote! { #[doc(hidden)] #[allow(unused_variables)] },
                )
            } else {
                (realloc_fn.clone(), TokenStream::new(), TokenStream::new())
            };
            let resize_helper = quote! {
                /// Resize `#field_name`'s data to the declared length,
                /// topping up the rent-exempt lamport minimum from the
                /// declared `realloc_payer` if needed. Bytes the account
                /// gains are zero: the resize clears them as it sets the
                /// length.
                /// A shorter length sends the rent the dropped bytes
                /// needed back to the `realloc_payer`.
                /// A length below the layout's `required_len()` is refused
                /// with `InvalidRealloc` before any mutation.
                #resize_doc_hidden
                #[inline]
                #vis fn #resize_fn(&self #resize_params) -> ::core::result::Result<(), ::hopper::__runtime::ProgramError> {
                    let account = self.ctx.account(#slot)?;
                    let new_len: usize = (#realloc_expr) as usize;
                    let payer = #payer_path.ok_or(::hopper::__runtime::ProgramError::InvalidArgument)?;
                    // Nothing is zeroed here. The resize clears the bytes
                    // it adds as it sets the length, under the transition
                    // authority it checks itself. `realloc` is a bind-time
                    // lifecycle, outside the handler's governed byte-range
                    // surface (see the DeclaredRange classification note):
                    // the bytes it adds did not exist when the policy was
                    // declared, so a narrow grant, `mut(seg)` + `realloc`
                    // or a `tail(seq)` growing its own tail, is not asked
                    // for a range over them.
                    //
                    // The `_inline` entry keeps the writable and owner
                    // tests in this function, where they fold against the
                    // ones the context already made on this account.
                    ::hopper::hopper_core::account::safe_realloc_bounded_inline(
                        account,
                        new_len,
                        #realloc_floor,
                        payer,
                        self.ctx.program_id(),
                    )
                }
            };
            if held_resize {
                let names = arg_names.clone();
                creator_methods.push(resize_helper);
                let line = format!("{}.{} failed: realloc", name, field_name);
                held_creation_calls.push(quote! {
                    ::hopper::__runtime::__hopper_named_try!(
                        #line,
                        __hopper_creator.#resize_fn(#(#names),*)
                    );
                });
            } else {
                accessors.push(resize_helper);
            }
        }
    }

    let mut receipt_scope_fields = Vec::new();
    let mut receipt_begin_inits = Vec::new();
    let mut receipt_finish_blocks = Vec::new();

    for cf in &ctx_fields {
        if cf.attr.composite {
            continue;
        }
        let Some(field_ty) = layout_type_for_field(cf) else {
            continue;
        };
        if !cf.attr.is_mut && cf.attr.mut_segments.is_empty() {
            continue;
        }

        let field_name = &cf.name;
        // Receipt scopes run at the top level (base 0); the flattened
        // local offset IS the absolute slot. `begin_receipt_scope` /
        // `finish` are not `__HOPPER_BASE`-parametric.
        let slot = local_offsets[cf.index].clone();
        let receipt_field_name = format_ident!("{}_receipt", field_name);
        let layout_ident = type_ident(&field_ty)?;

        receipt_scope_fields.push(quote! {
            #receipt_field_name: ::hopper::receipt::StateReceipt<SNAP>,
        });

        receipt_begin_inits.push(quote! {
            #receipt_field_name: {
                let account = ctx.account(#slot)?;
                let data = account.try_borrow()?;
                ::hopper::receipt::StateReceipt::<SNAP>::begin(
                    &<#field_ty as ::hopper::hopper_runtime::LayoutContract>::LAYOUT_ID,
                    &data,
                )
            }
        });

        let segment_pairs: Vec<_> = if cf.attr.mut_segments.is_empty() {
            vec![quote! {
                (
                    ::hopper::hopper_core::account::HEADER_LEN,
                    <#field_ty as ::hopper::hopper_runtime::LayoutContract>::SIZE
                        - ::hopper::hopper_core::account::HEADER_LEN,
                )
            }]
        } else {
            let type_upper = to_screaming_snake(&layout_ident.to_string());
            cf.attr
                .mut_segments
                .iter()
                .map(|seg_name| {
                    let seg_upper = to_screaming_snake(seg_name);
                    let offset_const = format_ident!("{}_{}_OFFSET", type_upper, seg_upper);
                    let size_const = format_ident!("{}_{}_SIZE", type_upper, seg_upper);
                    quote! {
                        (
                            ::hopper::hopper_core::account::HEADER_LEN + #offset_const as usize,
                            #size_const as usize,
                        )
                    }
                })
                .collect()
        };

        receipt_finish_blocks.push(quote! {
            {
                let account = ctx.account(#slot)?;
                let data = account.try_borrow()?;
                self.#receipt_field_name.commit_with_segments(&data, &[#(#segment_pairs),*]);
                self.#receipt_field_name.set_invariants(invariants_passed, invariants_checked);
                // If a failure was recorded for this instruction, stamp the
                // receipt *before* emission so off-chain consumers can map the
                // code → invariant name via the program's ErrorRegistry.
                if let ::core::option::Option::Some((__hp_code, __hp_idx, __hp_stage)) = failure {
                    self.#receipt_field_name.set_failure(__hp_code, __hp_idx, __hp_stage);
                }
                ::hopper::receipt::emit_receipt(&self.#receipt_field_name.to_bytes())?;
            }
        });
    }

    let account_count = ctx_fields.len();
    let receipt_expected = !receipt_scope_fields.is_empty();
    let mutable_account_count = receipt_scope_fields.len();

    // Schema-metadata emission.
    //
    // For every `#[hopper::context]` struct, emit a `const
    // SCHEMA_METADATA: ContextDescriptor` that captures each declared
    // constraint field so downstream tooling (IDL generators,
    // Codama, client builders, `hopper compile --emit schema`) can
    // consume the full picture without re-parsing the source. The
    // same data is available at runtime via
    // `Deposit::SCHEMA_METADATA` and at compile time as a `const`.
    //
    // A `#[composite]` field is NOT one account: it is
    // `<Inner>::ACCOUNT_COUNT` flattened slots. Its schema entry is
    // therefore not a literal descriptor but a SPLICE of the inner
    // context's own `SCHEMA_METADATA.accounts` (evaluated at compile
    // time below), so the published descriptor list stays exactly one
    // entry per flattened slot; coverage never drops to a
    // single opaque row. Inner descriptors are spliced VERBATIM: their
    // `name`s are the inner context's field names (slot order, not
    // name, is the descriptor key; tooling that wants the grouping
    // recurses via the inner context's own SCHEMA_METADATA).
    let recipe_visitors = address_recipes::visitors(&ctx_fields, &instruction_args)?;
    let seed_bytes_visitors = address_recipes::seed_bytes_visitors(&ctx_fields, &instruction_args)?;
    // A program type that is one of the context's own parameters has no one
    // address, the same rule the instruction keys follow.
    let fixed_visitors = address_recipes::fixed_visitors(
        &ctx_fields,
        &instruction_args,
        input.generics.type_params().next().is_none(),
    )?;
    enum SchemaEntry {
        /// One leaf slot: a ready descriptor literal.
        Leaf(TokenStream),
        /// A nested context occupying `<Inner>::ACCOUNT_COUNT` slots;
        /// carries the generics-dropped spec path (`composite_spec_ty`),
        /// usable in const positions where the outer `'info` is absent.
        Composite(TokenStream),
    }
    let mut account_schema_entries: Vec<SchemaEntry> = Vec::with_capacity(ctx_fields.len());
    for cf in &ctx_fields {
        if cf.attr.composite {
            account_schema_entries.push(SchemaEntry::Composite(composite_spec_ty(&cf.ty)?));
            continue;
        }
        account_schema_entries.push(build_leaf_schema_entry(&ctx_fields, cf));
    }

    fn build_leaf_schema_entry(siblings: &[ContextField], cf: &ContextField) -> SchemaEntry {
        {
            let name_lit = crate::names::plain(&cf.name);
            let layout_ty = layout_type_for_field(cf);
            // `Option<W>` publishes the INNER wrapper's name as its
            // kind (`Signer`, `Program`, ... or the layout type for
            // `Option<Account<'info, T>>`) plus `optional: true`, so
            // manifest consumers see the role, not the literal
            // `Option` ident.
            let display_ty: &Type = layout_ty
                .as_ref()
                .unwrap_or_else(|| option_inner_type(&cf.ty).unwrap_or(&cf.ty));
            let kind_lit = type_ident(display_ty)
                .map(|i| i.to_string())
                .unwrap_or_else(|_| "AccountView".to_string());
            let layout_lit = if layout_ty.is_some() {
                kind_lit.clone()
            } else {
                String::new()
            };
            // Signer-ness must match what `validate()` actually enforces:
            // the `#[signer]` / `#[account(signer)]` attribute OR the
            // type-level `Signer<'info>` wrapper (the fused
            // `expect_signer_writable` check treats both identically).
            // Publishing only the attribute form under-reported every
            // wrapper-declared signer in SCHEMA_METADATA, and through
            // it in every generated manifest row. An account the context
            // creates at an address with a keypair behind it signs too:
            // the System program refuses the creation otherwise. A role
            // a sibling gives the field counts the same way: a payer and
            // the account a `close` or a `sweep` pays into are written.
            // The instruction builders read the same pair.
            let (writable, signer) = ix_keys::asked_privileges(siblings, cf);
            let optional = option_inner_type(&cf.ty).is_some();
            // A `seeds::program = X` PDA is derived under a foreign program.
            // The descriptor has no slot for that program, and generated
            // clients and the Solana IDL projection derive every published
            // seed list under the program being described. Publishing these
            // seeds here would derive the wrong address. Keep the base descriptor
            // caller-provided. The host address recipe carries the derivation program
            // for clients that understand it.
            let seeds_lits: Vec<TokenStream> = if cf.attr.seeds_program.is_some() {
                Vec::new()
            } else {
                cf.attr
                    .seeds
                    .as_deref()
                    .unwrap_or(&[])
                    .iter()
                    .enumerate()
                    .map(|(i, e)| {
                        let seed = crate::names::plain_text(&quote!(#e).to_string());
                        if cf.attr.indexed_page.is_some() && i == 1 {
                            // The second page seed used to be the wire fingerprint.
                            // Preserve that manifest and its embedded ABI hash when
                            // the two IDs still coincide.
                            let original = crate::names::plain_text(
                                &quote!(&<#display_ty>::LAYOUT_ID).to_string(),
                            );
                            quote! {
                                if u64::from_le_bytes(<#display_ty>::INDEX_ADDRESS_ID)
                                    == u64::from_le_bytes(<#display_ty>::LAYOUT_ID) {
                                    #original
                                } else {
                                    #seed
                                }
                            }
                        } else {
                            quote!(#seed)
                        }
                    })
                    .collect()
            };
            let has_one_lits: Vec<String> =
                cf.attr.has_one.iter().map(crate::names::plain).collect();
            let lifecycle_path = if cf.attr.init {
                quote! { ::hopper::hopper_schema::accounts::AccountLifecycle::Init }
            } else if cf.attr.init_if_needed {
                quote! { ::hopper::hopper_schema::accounts::AccountLifecycle::InitIfNeeded }
            } else if cf.attr.realloc.is_some() {
                quote! { ::hopper::hopper_schema::accounts::AccountLifecycle::Realloc }
            } else if cf.attr.close.is_some() {
                quote! { ::hopper::hopper_schema::accounts::AccountLifecycle::Close }
            } else {
                quote! { ::hopper::hopper_schema::accounts::AccountLifecycle::Existing }
            };
            let payer_lit = cf
                .attr
                .payer
                .as_ref()
                .map(crate::names::plain)
                .unwrap_or_default();
            let init_space_expr = if let Some(expr) = &cf.attr.space {
                quote! { (#expr) as u32 }
            } else if let Some(kind) = token_creation(&cf.attr) {
                // SPL Token sizes are fixed. Under another token program,
                // or with extensions, the program decides at run time and
                // no size is published.
                let plain = declared_extensions(&cf.attr).is_empty();
                match kind {
                    TokenCreation::Account if plain && cf.attr.token_token_program.is_none() => {
                        quote! { 165u32 }
                    }
                    TokenCreation::Associated
                        if cf.attr.associated_token_token_program.is_none() =>
                    {
                        quote! { 165u32 }
                    }
                    TokenCreation::Mint if plain && cf.attr.mint_token_program.is_none() => {
                        quote! { 82u32 }
                    }
                    _ => quote! { 0u32 },
                }
            } else if cf.attr.seed_pair.is_some() {
                // The exact allocation depends on the two values at bind.
                quote!(0u32)
            } else if cf.attr.init || cf.attr.init_if_needed {
                // No `space`: the layout's one fixed size, the same value
                // the lifecycle helper allocates.
                let space_ty = layout_ty.as_ref().unwrap_or(&cf.ty);
                quote! {
                    (<#space_ty as ::hopper::hopper_runtime::layout::FixedSpace>::SPACE) as u32
                }
            } else {
                quote! { 0u32 }
            };
            let expected_address_lit = cf
                .attr
                .address
                .as_ref()
                .map(|e| crate::names::plain_text(&quote!(#e).to_string()))
                .unwrap_or_default();
            let expected_owner_lit = cf
                .attr
                .owner
                .as_ref()
                .map(|e| crate::names::plain_text(&quote!(#e).to_string()))
                .unwrap_or_default();

            // A choice publishes its variants. No `'info` is in scope
            // where the row is written, so the choice is named `'static`.
            // A choice whose every variant signs is a signer whoever is
            // passed, and its row says so.
            let (variants, signer) = match field_choice(&cf.ty) {
                Some(choice) => {
                    let choice = with_lifetimes(quote!(#choice), "static");
                    let variants = quote! {
                        <#choice as ::hopper::__runtime::AccountChoice<'static>>::VARIANTS
                    };
                    let signer = quote! {
                        #signer
                            || ::hopper::__runtime::choice::ChoiceVariant::every_one_signs(#variants)
                    };
                    (variants, signer)
                }
                None => (quote! { &[] }, quote! { #signer }),
            };

            SchemaEntry::Leaf(quote! {
                ::hopper::hopper_schema::accounts::ContextAccountDescriptor {
                    name: #name_lit,
                    kind: #kind_lit,
                    writable: #writable,
                    signer: #signer,
                    layout_ref: #layout_lit,
                    policy_ref: "",
                    seeds: &[ #( #seeds_lits ),* ],
                    optional: #optional,
                    lifecycle: #lifecycle_path,
                    payer: #payer_lit,
                    init_space: #init_space_expr,
                    has_one: &[ #( #has_one_lits ),* ],
                    expected_address: #expected_address_lit,
                    expected_owner: #expected_owner_lit,
                    variants: #variants,
                }
            })
        }
    }

    // Composite-free contexts publish the inline literal slice,
    // byte-identical to the pre-composite emission. A context with a
    // composite field publishes a compile-time-COMPOSED array instead:
    // one descriptor per flattened slot, leaves as literals, each
    // composite spliced from the inner context's SCHEMA_METADATA, with
    // a const assert pinning the composed length to ACCOUNT_COUNT so a
    // descriptor/slot mismatch can never ship again.
    let has_composite_schema = account_schema_entries
        .iter()
        .any(|e| matches!(e, SchemaEntry::Composite(_)));
    // Length lives at MODULE level (mangled like `__HOPPER_{Name}_WRITE_RANGES`)
    // because an array length is an anonymous const, where neither `Self`
    // nor the outer `'info` may appear; the spec paths inside it are
    // generics-dropped, so the const is fully concrete.
    let schema_accounts_len_ident = format_ident!("__HOPPER_{}_SCHEMA_ACCOUNTS_LEN", name);
    let (schema_len_module_item, schema_support_items, schema_accounts_expr): (
        TokenStream,
        TokenStream,
        TokenStream,
    ) = if !has_composite_schema {
        let lits: Vec<&TokenStream> = account_schema_entries
            .iter()
            .map(|e| match e {
                SchemaEntry::Leaf(lit) => lit,
                SchemaEntry::Composite(_) => unreachable!("guarded by has_composite_schema"),
            })
            .collect();
        (
            TokenStream::new(),
            TokenStream::new(),
            quote! { &[ #( #lits ),* ] },
        )
    } else {
        let len_terms: Vec<TokenStream> = account_schema_entries
            .iter()
            .map(|e| match e {
                SchemaEntry::Leaf(_) => quote! { 1usize },
                SchemaEntry::Composite(spec) => quote! {
                    #spec::SCHEMA_METADATA.accounts.len()
                },
            })
            .collect();
        let fill_stmts: Vec<TokenStream> = account_schema_entries
            .iter()
            .map(|e| match e {
                SchemaEntry::Leaf(lit) => quote! {
                    __out[__n] = #lit;
                    __n += 1;
                },
                SchemaEntry::Composite(spec) => quote! {
                    {
                        let __inner = #spec::SCHEMA_METADATA.accounts;
                        let mut __i = 0;
                        while __i < __inner.len() {
                            __out[__n] = __inner[__i];
                            __n += 1;
                            __i += 1;
                        }
                    }
                },
            })
            .collect();
        let module_item = quote! {
            /// Number of flattened account slots described by the
            /// context's `SCHEMA_METADATA`, leaves count one,
            /// `#[composite]` fields count the inner context's full
            /// descriptor set.
            #[doc(hidden)]
            #[allow(non_upper_case_globals)]
            #vis const #schema_accounts_len_ident: usize = 0 #( + #len_terms )*;
        };
        let impl_item = quote! {
            /// Compile-time-composed per-slot descriptors: leaf
            /// literals in declaration order with each composite
            /// field spliced (verbatim) from the inner context's
            /// own `SCHEMA_METADATA.accounts`.
            #[doc(hidden)]
            pub const __HOPPER_SCHEMA_ACCOUNTS: [::hopper::hopper_schema::accounts::ContextAccountDescriptor;
                #schema_accounts_len_ident] = {
                // Descriptor count and flattened slot count are the
                // same contract; a mismatch is a macro bug and must
                // fail the build, not ship a lying manifest.
                assert!(
                    #schema_accounts_len_ident == Self::ACCOUNT_COUNT,
                    "composite SCHEMA_METADATA slot count must equal ACCOUNT_COUNT"
                );
                const __EMPTY: ::hopper::hopper_schema::accounts::ContextAccountDescriptor =
                    ::hopper::hopper_schema::accounts::ContextAccountDescriptor {
                        name: "",
                        kind: "",
                        writable: false,
                        signer: false,
                        layout_ref: "",
                        policy_ref: "",
                        seeds: &[],
                        optional: false,
                        lifecycle: ::hopper::hopper_schema::accounts::AccountLifecycle::Existing,
                        payer: "",
                        init_space: 0u32,
                        has_one: &[],
                        expected_address: "",
                        expected_owner: "",
                        variants: &[],
                    };
                let mut __out = [__EMPTY; #schema_accounts_len_ident];
                let mut __n = 0;
                #( #fill_stmts )*
                let _ = __n;
                __out
            };
        };
        (
            module_item,
            impl_item,
            quote! { &Self::__HOPPER_SCHEMA_ACCOUNTS },
        )
    };

    let ctx_name_lit = name.to_string();

    // Precomputed signature / call-site fragments for the top-level
    // `validate` / `bind` entry points. Kept as one-shot `TokenStream`s
    // so the `quote! { ... }` block below stays readable. The leading
    // comma is only emitted when there are actually args to declare. // which is how we keep the args-less case byte-for-byte identical
    // to pre-instruction-args output.
    let top_arg_param_fragment = if has_instruction_args {
        let aps = arg_params.clone();
        quote! { , #(#aps),* }
    } else {
        TokenStream::new()
    };
    let top_arg_name_fragment = if has_instruction_args {
        let names = arg_names.clone();
        quote! { , #(#names),* }
    } else {
        TokenStream::new()
    };
    // The binder `#[program]` calls for a handler that does not state
    // `ctx_args`: it is handed references to every value the handler takes
    // and keeps the leading ones this context declared. The bound names the
    // declared types, where an elided lifetime cannot be written, so a
    // context with a reference-typed argument has no such binder and its
    // handlers state the count.
    let arg_tys: Vec<&Type> = instruction_args.iter().map(|a| &a.ty).collect();
    let names_a_lifetime = arg_tys.iter().any(|ty| {
        let tokens = ty.to_token_stream().to_string();
        tokens.contains('&') || tokens.contains('\'')
    });
    let bind_from = if names_a_lifetime {
        TokenStream::new()
    } else {
        let bound_name = format_ident!("{}Ctx", input.ident);
        quote! {
            #[doc(hidden)]
            #[inline(always)]
            pub fn __hopper_bind_from<'ctx, 'a, __HopperArgs, const __HOPPER_SITE: u32>(
                ctx: &'ctx mut ::hopper::prelude::Context<'a>,
                args: __HopperArgs,
            ) -> ::core::result::Result<#bound_name<'ctx, 'a>, ::hopper::__runtime::ProgramError>
            where
                __HopperArgs: ::hopper::__macro_support::ArgPrefix<( #( #arg_tys, )* )>,
            {
                let ( #( #arg_names, )* ) = ::hopper::__macro_support::ArgPrefix::prefix(args);
                Self::__hopper_bind_sited::<__HOPPER_SITE>(ctx #top_arg_name_fragment)
            }
        }
    };

    // ── bind()'s validation entry ──────────────────────────────────────
    //
    // Contexts with event authority, direct PDAs or embedded contexts
    // retain the bumps returned by validation. Bind runs the same field
    // checks in the same order. Standalone validation discards the bumps.
    let has_event_authority = ctx_fields
        .iter()
        .any(|cf| cf.synthetic == Some(SyntheticFieldRole::EventAuthority));
    let has_fused_validation =
        has_event_authority || !fused_bump_fields.is_empty() || has_composite || binds_a_choice;
    let bind_validate_fragment: TokenStream = if has_fused_validation {
        quote! {
            ctx.require_accounts(Self::REQUIRED_ACCOUNT_COUNT)?;
            #(#bind_validation_stmts)*
        }
    } else {
        quote! { Self::__hopper_validate_sited::<__HOPPER_SITE>(ctx #top_arg_name_fragment)?; }
    };

    // ── Tooling surface for declared instruction args ─────────────────
    //
    // Expose the declared arg list as `(name, canonical_type)` pairs
    // so tooling (hopper-sdk, Codama, IDL generators) can see the
    // context's instruction-arg contract without re-parsing source.
    // The canonical-type rendering is best-effort: we stringify the
    // Rust type via `quote`, matching the same vocabulary the
    // `#[hopper::args]` derive already uses ("u64", "[u8; 32]", etc.).
    //
    // Emitted as a `pub const CONTEXT_ARGS: &[(&str, &str)]` on the
    // impl block (see the `quote!` block below). We keep this off
    // `ContextDescriptor` for now so this change remains purely
    // additive. the schema crate can grow a dedicated field in a
    // future pass without breaking the runtime ABI here.
    let context_arg_entries: Vec<TokenStream> = instruction_args
        .iter()
        .map(|a| {
            let n = crate::names::plain(&a.name);
            let ty = &a.ty;
            let t = quote!(#ty).to_string();
            quote! { (#n, #t) }
        })
        .collect();

    // ── Bumps struct (Anchor-parity ergonomic) ─────────────────────
    //
    // Emit a u8 for required PDAs and Option<u8> for optional PDAs
    // on `<Name>Bumps`, populated during `bind()`. The
    // resulting struct is reachable as `ctx.bumps()` on the bound
    // context, which is exactly what a CPI signer-seeds block wants:
    //
    //   let bumps = vault_ctx.bumps();
    //   let seeds: &[&[u8]] = &[b"vault", authority.as_ref(), &[bumps.vault]];
    //
    // Contexts with zero PDAs still get a unit-ish `struct <Name>Bumps {}`
    // so downstream code can spell the type unconditionally. `#[derive]`
    // is split: `Default` is always on (so construction is trivial),
    // `Copy / Clone / Debug` only when at least one field exists (an
    // empty-fields struct still derives them cleanly, so emit both
    // paths identically for simplicity).
    let bumps_name = format_ident!("{}Bumps", name);
    let mut bumps_field_defs: Vec<TokenStream> = bump_entries
        .iter()
        .map(|(ident, _)| {
            if optional_bump_fields.contains(ident) {
                quote! { pub #ident: ::core::option::Option<u8>, }
            } else {
                quote! { pub #ident: u8, }
            }
        })
        .collect();
    let bumps_gather_stmts_hook: Vec<TokenStream> = bump_entries
        .iter()
        .map(|(ident, expr)| quote! { __hopper_bumps.#ident = #expr; })
        .collect();
    let mut bumps_gather_stmts: Vec<TokenStream> = bump_entries
        .iter()
        .map(|(ident, expr)| {
            if fused_bump_fields.contains(ident) {
                let bound_bump = format_ident!("__hopper_validated_bump_{}", ident);
                quote! { __hopper_bumps.#ident = #bound_bump; }
            } else {
                quote! { __hopper_bumps.#ident = #expr; }
            }
        })
        .collect();
    let mut bumps_registry_entries: Vec<TokenStream> = bump_entries
        .iter()
        .map(|(ident, _)| {
            let s = crate::names::plain(ident);
            quote! { #s }
        })
        .collect();
    // Nested bumps for `#[composite]` fields (Anchor parity: the outer
    // `Bumps` struct carries the inner context's `Bumps` as a field, so
    // `ctx.bumps().<inner>.<leaf>` reads a nested PDA bump). The inner's
    // bumps are returned by its validator at the flattened offset.
    for (cf, _) in &composite_fields {
        let field_name = &cf.name;
        let bound_bump = format_ident!("__hopper_validated_bump_{}", field_name);
        let inner_bumps_ty = composite_bumps_ty(&cf.ty)?;
        let s = crate::names::plain(field_name);
        bumps_field_defs.push(quote! { pub #field_name: #inner_bumps_ty, });
        bumps_gather_stmts.push(quote! {
            __hopper_bumps.#field_name = #bound_bump;
        });
        bumps_registry_entries.push(quote! { #s });
    }

    // Generate a static WritePolicy from strict_writes declarations.
    //
    // The context's own declarations already carve the write surface:
    // `mut` grants the whole account, `mut(seg, ...)` grants exact field
    // ranges, and the lifecycle attrs (init / realloc / close) rewrite
    // the account wholesale. Under `strict_writes` those declarations
    // stop being documentation and become a `static` write-set the
    // runtime enforces at every Context-mediated write acquire. The
    // range expressions below are the *same* const arithmetic the
    // generated segment accessors use, so a declared accessor can never
    // be refused by the policy compiled from its own declaration.
    //
    // Emit the range set once as a module-level constant.
    // and every consumer reads that const: the runtime `WritePolicy`
    // installed by `bind()`, the `WRITE_RANGES` associated const, and
    // `SCHEMA_METADATA.write_ranges`. Routing all three through one
    // const makes the published (manifest/IDL) write-set byte-identical
    // to the enforced one by construction; they cannot drift. The
    // const lives at module scope (not inside `bind()`, not on the
    // impl) so the function-local `static WritePolicy` can reference it
    // even when the context struct carries generic lifetimes.
    let strict_writes_enabled = context_options.strict_writes;
    // The context name is embedded VERBATIM (not case-folded): struct
    // idents are unique per module, so the raw name keeps the generated
    // const collision-free. A screaming-snake fold is lossy (`AbC` and
    // `Ab_c` both fold to `AB_C`) and would turn two legal context names
    // into a duplicate-definition error inside hidden macro output.
    let write_ranges_const_ident = format_ident!("__HOPPER_{}_WRITE_RANGES", name);
    let parametric_write_ranges_const_ident =
        format_ident!("__HOPPER_{}_PARAMETRIC_WRITE_RANGES", name);
    // Track whether the context declared the lamport dimension.
    // `mutation_complete` is claimed ONLY for `strict_writes` +
    // `lamports(...)`, a bare `strict_writes` context leaves lamports
    // ungoverned under the legacy passthrough and stays incomplete, so
    // adopting the framework can never retroactively refuse lamport
    // writes an already-deployed program performs.
    let lamports_declared = context_options.lamports.is_some();
    let mutation_complete = strict_writes_enabled && lamports_declared;

    // ── Declared-range classification (composite v2) ───────────────────
    //
    // The context's `mut` / `mut(seg, ...)` / lifecycle declarations are
    // classified ONCE into position-keyed entries, then rendered into
    // whichever token shape each consumer needs:
    //
    //   1. the hidden `__HOPPER_DECLARED_WRITE_RANGES` associated const,
    //      emitted on every composite-FREE context regardless of
    //      `strict_writes`, because an embedding OUTER's `strict_writes`
    //      must be able to splice the inner's declared structure at const
    //      time even though an embeddable inner can never enable
    //      `strict_writes` itself (the const carries NO authority; only
    //      the outer's opt-in confers it);
    //   2. the composite-free `strict_writes` authority const, the
    //      legacy `#idx_u8`-literal lowering, byte-identical to the
    //      pre-composite emission;
    //   3. the composite container's compile-time-COMPOSED authority
    //      array, outer leaves at const-expr flattened offsets, each
    //      inner context's declared const spliced with rebased indices.
    enum DeclaredRange {
        /// Whole-account grant (plain `mut` or an init / init_if_needed /
        /// realloc / close lifecycle rewrite) on the field at this
        /// `ctx_fields` position.
        Whole(usize),
        /// One exact `mut(seg)` range on the field at this position,
        /// resolved through the `#[hopper::state]` constants.
        Segment {
            pos: usize,
            field_ty: Type,
            seg_name: String,
        },
        /// An OPEN-ENDED growable `Seq<T>` tail range (from `tail(seg)`) on
        /// the field at this position: `[HEADER_LEN + <Ty>::SEG_OFFSET,
        /// +inf)`. Lowers to `WriteRange::tail_from`, so the whole tail
        /// region is writable and grows without re-declaration, while the
        /// fixed head stays protected (an open tail range starting past the
        /// head is not a whole-account grant, so CPI delegation stays
        /// refused). Composes with Feature 1's realloc carve-out: the same
        /// field carries `realloc` to grow the tail.
        Tail {
            pos: usize,
            field_ty: Type,
            seg_name: String,
        },
    }
    let mut declared_ranges: Vec<DeclaredRange> = Vec::new();
    // Field positions carrying a whole-account data grant (used to dedupe
    // the implied writable-CPI-meta delegation grants below: init payer,
    // Metaplex helper roles).
    let mut whole_account_positions: Vec<usize> = Vec::new();
    for cf in &ctx_fields {
        if cf.attr.composite {
            continue;
        }
        // A field combining `realloc` with explicit `mut(seg, ...)`
        // segments is NOT a whole-account handler grant. `realloc` is a
        // BIND-time lifecycle: it resizes the account and tops up rent
        // lamports, both of which happen OUTSIDE the handler's governed
        // write surface -- `safe_realloc` resizes and moves lamports
        // without crossing the `Context` byte-range gate, and the
        // implied-lamport scan below keeps the account in the lamport set
        // by keying off `realloc.is_some()` directly (not this
        // classification). The declared `mut(seg)` ranges are what the
        // HANDLER may write. Classifying such a field `Whole` here would
        // silently widen its enforced/published surface to the entire
        // account and discard the segment scoping -- the strict_writes +
        // realloc silent-degrade bug. So a realloc'd field that ALSO
        // declares segments falls through to the `Segment` arm; `realloc`
        // ALONE (no `mut(seg)`) keeps `Whole`, carrying `mut` semantics on
        // its own.
        //
        // NOTE (parser reality): `realloc = ...` sets `is_mut = true` at
        // parse time (a realloc'd account is writable), so `is_mut` cannot
        // distinguish a *bare* `mut` from the realloc-implied one -- a
        // realloc field always presents `is_mut == true`. We therefore
        // special-case realloc explicitly rather than subtracting it from
        // the `is_mut` term. `init` / `init_if_needed` / `close` keep
        // `Whole` even alongside segments: those lifecycles (re)write or
        // destroy the entire account at bind, so scoping the handler
        // surface to a segment would be meaningless there.
        // `tail(seg)` also scopes the field: a growable-tail grant is an
        // open-ended range past the head, never whole-account.
        let has_scoped_segments =
            !cf.attr.mut_segments.is_empty() || !cf.attr.tail_segments.is_empty();
        let realloc_scoped_by_segments = cf.attr.realloc.is_some() && has_scoped_segments;
        // `epoch_migrate` belongs here for the same reason the other
        // lifecycles do: bind's Stage-3.6 crank calls
        // `apply_pending_migrations`, which REWRITES the account body. The
        // attribute already implies writability everywhere else; it is in
        // the runtime `expect_signer_writable` check and in the published
        // `writable` flag; so omitting it from the declared range left the
        // write set claiming an account is never written while bind writes
        // it. That inconsistency is not cosmetic: `effective_writable`
        // demotes an account with no declared range under a
        // mutation-complete set, so generated clients sent an
        // `epoch_migrate` account read-only and every such instruction
        // failed its own writability check. Data dimension only, the
        // epoch crank heals in place and moves no lamports.
        let whole_account = !realloc_scoped_by_segments
            && (cf.attr.is_mut
                || cf.attr.init
                || cf.attr.init_if_needed
                || cf.attr.realloc.is_some()
                || cf.attr.close.is_some()
                || cf.attr.epoch_migrate);
        if whole_account {
            whole_account_positions.push(cf.index);
            declared_ranges.push(DeclaredRange::Whole(cf.index));
            continue;
        }
        if !has_scoped_segments {
            continue;
        }
        // `mut(seg, ...)` / `tail(seg)` fields: one range per declared
        // segment, resolved through the `#[hopper::state]` constants.
        let field_ty = layout_type_for_field(cf).unwrap_or_else(|| cf.ty.clone());
        for seg_name in &cf.attr.mut_segments {
            declared_ranges.push(DeclaredRange::Segment {
                pos: cf.index,
                field_ty: field_ty.clone(),
                seg_name: seg_name.clone(),
            });
        }
        for seg_name in &cf.attr.tail_segments {
            declared_ranges.push(DeclaredRange::Tail {
                pos: cf.index,
                field_ty: field_ty.clone(),
                seg_name: seg_name.clone(),
            });
        }
    }

    // Exact-cell rules layer runtime argument selection over the conservative
    // static column ranges above. The selector list is deduplicated so the
    // Context stores only values actually used by policy rules (bounded at
    // eight by the runtime), and each rule records the corresponding compact
    // index plus stable names for schema consumers.
    let mut parametric_selectors: Vec<(Ident, Type, u16)> = Vec::new();
    let mut parametric_range_exprs: Vec<TokenStream> = Vec::new();
    for cf in &ctx_fields {
        if cf.attr.cell_groups.is_empty() {
            continue;
        }
        if !strict_writes_enabled {
            return Err(syn::Error::new_spanned(
                &cf.name,
                "cells(...) requires #[accounts(strict_writes)]",
            ));
        }
        if cf.attr.composite || has_composite {
            return Err(syn::Error::new_spanned(
                &cf.name,
                "cells(...) is not yet supported through composite contexts",
            ));
        }
        let field_ty = layout_type_for_field(cf).unwrap_or_else(|| cf.ty.clone());
        for group in &cf.attr.cell_groups {
            let selector_arg = instruction_args
                .iter()
                .find(|arg| arg.name == group.selector)
                .ok_or_else(|| syn::Error::new_spanned(
                    &group.selector,
                    "cells selector must be declared by #[instruction(selector: Type)] on the context",
                ))?;
            let Some(selector_wire_size) = exact_cell_selector_wire_size(&selector_arg.ty) else {
                return Err(syn::Error::new_spanned(
                    &selector_arg.ty,
                    "cells selector type must be u8, u16, or u32; signed and wider integers would make runtime and manifest resolution diverge",
                ));
            };
            let argument_index = match parametric_selectors
                .iter()
                .position(|(name, _, _)| *name == group.selector)
            {
                Some(index) => index,
                None => {
                    parametric_selectors.push((
                        group.selector.clone(),
                        selector_arg.ty.clone(),
                        selector_wire_size,
                    ));
                    parametric_selectors.len() - 1
                }
            };
            if argument_index > u8::MAX as usize {
                return Err(syn::Error::new_spanned(
                    &group.selector,
                    "too many parametric write selectors",
                ));
            }
            let idx_u8 = cf.index as u8;
            let argument_index = argument_index as u8;
            let argument_name = crate::names::plain(&group.selector);
            for segment in &group.segments {
                let segment_upper = to_screaming_snake(segment);
                let assoc_abs_offset = format_ident!("{}_ABS_OFFSET", segment_upper);
                let assoc_element_size = format_ident!("{}_ELEMENT_SIZE", segment_upper);
                let assoc_element_count = format_ident!("{}_ELEMENT_COUNT", segment_upper);
                let field_name = &cf.name;
                let type_upper = to_screaming_snake(&type_ident(&field_ty)?.to_string());
                let column_type = format_ident!("{}_{}_TYPE", type_upper, segment_upper);
                let element_type = quote! {
                    <#column_type as ::core::ops::Index<usize>>::Output
                };
                let cell_mut_fn = format_ident!("{}_{}_cell_mut", field_name, segment);
                let cell_ref_fn = format_ident!("{}_{}_cell_ref", field_name, segment);
                let selector_index = argument_index as usize;
                let slot = slot_abs(cf.index);
                let cell_offset = quote! {
                    let selected = self.__hopper_cell_selectors[#selector_index];
                    if selected >= <#field_ty>::#assoc_element_count {
                        return ::core::result::Result::Err(
                            ::hopper::__runtime::ProgramError::InvalidInstructionData,
                        );
                    }
                    let offset = selected
                        .checked_mul(<#field_ty>::#assoc_element_size)
                        .and_then(|relative| <#field_ty>::#assoc_abs_offset.checked_add(relative))
                        .ok_or(::hopper::__runtime::ProgramError::ArithmeticOverflow)?;
                };
                accessors.push(quote! {
                    /// Mutably borrow the array element selected when this context was bound.
                    /// The selector, column type, and offset come from `cells(...)`; callers
                    /// cannot accidentally select a different cell through this accessor.
                    /// The ordinary byte policy and borrow registry still govern the acquire.
                    #[inline(always)]
                    #vis fn #cell_mut_fn(
                        &mut self,
                    ) -> ::core::result::Result<
                        ::hopper::__runtime::SegRefMut<'_, #element_type>,
                        ::hopper::__runtime::ProgramError,
                    > {
                        #cell_offset
                        self.ctx.segment_mut::<#element_type>(#slot, offset)
                    }

                    /// Read the array element selected when this context was bound.
                    /// This is a convenient selected-cell read, not a restriction on other
                    /// reads from the account. Out-of-range selectors are refused.
                    #[inline(always)]
                    #vis fn #cell_ref_fn(
                        &mut self,
                    ) -> ::core::result::Result<
                        ::hopper::__runtime::SegRef<'_, #element_type>,
                        ::hopper::__runtime::ProgramError,
                    > {
                        #cell_offset
                        self.ctx.segment_ref::<#element_type>(#slot, offset)
                    }
                });
                parametric_range_exprs.push(quote! {
                    ::hopper::__runtime::write_policy::ParametricWriteRange::new(
                        #idx_u8,
                        <#field_ty>::#assoc_abs_offset,
                        <#field_ty>::#assoc_element_size,
                        <#field_ty>::#assoc_element_size,
                        <#field_ty>::#assoc_element_count,
                        #argument_index,
                        #argument_name,
                        #segment,
                    )
                });
            }
        }
    }
    if parametric_selectors.len() > 8 {
        return Err(syn::Error::new_spanned(
            name,
            "a context may bind at most eight distinct cells(...) selectors",
        ));
    }
    let has_parametric_writes = !parametric_range_exprs.is_empty();
    let parametric_selector_type_asserts = parametric_selectors.iter().map(
        |(_, selector_ty, authored_wire_size)| {
            quote! {
                const _: () = ::core::assert!(
                    <#selector_ty as ::hopper::__runtime::write_policy::ExactCellSelector>::WIRE_SIZE
                        == #authored_wire_size,
                    "cells selector primitive spelling does not match its semantic wire width",
                );
            }
        },
    );
    let parametric_write_ranges_item = quote! {
        #(#parametric_selector_type_asserts)*

        #[doc(hidden)]
        #[allow(non_upper_case_globals)]
        #vis const #parametric_write_ranges_const_ident:
            &[::hopper::__runtime::write_policy::ParametricWriteRange] = &[
                #(#parametric_range_exprs),*
            ];

        // Grillo and other independent consumers resolve parametric policies
        // as an unordered set of governed envelopes.  Reject order-dependent
        // overlap at compile time so that view is byte-identical to the
        // runtime's first-matching-rule scan.
        const _: () = {
            let __rules = #parametric_write_ranges_const_ident;
            let mut __i = 0usize;
            while __i < __rules.len() {
                let __left = &__rules[__i];
                ::core::assert!(__left.count > 0, "cells rule count must be non-zero");
                ::core::assert!(__left.cell_size > 0, "cells rule size must be non-zero");
                ::core::assert!(
                    __left.count <= 1 || __left.stride >= __left.cell_size,
                    "cells rule stride must not overlap adjacent cells",
                );
                let __left_end = __left.base_offset as u64
                    + __left.stride as u64 * (__left.count - 1) as u64
                    + __left.cell_size as u64;
                let mut __j = __i + 1;
                while __j < __rules.len() {
                    let __right = &__rules[__j];
                    let __right_end = __right.base_offset as u64
                        + __right.stride as u64 * (__right.count - 1) as u64
                        + __right.cell_size as u64;
                    ::core::assert!(
                        __left.account_index != __right.account_index
                            || __left_end <= __right.base_offset as u64
                            || __right_end <= __left.base_offset as u64,
                        "cells rules on one account must have disjoint envelopes",
                    );
                    __j += 1;
                }
                __i += 1;
            }
        };
    };

    // Consumer 2: the composite-free authority ranges, byte-identical to
    // the pre-composite lowering (`#idx_u8` literals, alias-typed sizes).
    // The writable-CPI delegation extras are appended after the lamport
    // scan below, in grant order, exactly as before.
    let mut range_exprs: Vec<TokenStream> = Vec::new();
    if strict_writes_enabled && !has_composite {
        for dr in &declared_ranges {
            range_exprs.push(match dr {
                DeclaredRange::Whole(pos) => {
                    let idx_u8 = *pos as u8;
                    quote! {
                        ::hopper::__runtime::write_policy::WriteRange::whole_account(#idx_u8)
                    }
                }
                DeclaredRange::Segment {
                    pos,
                    field_ty,
                    seg_name,
                } => {
                    let idx_u8 = *pos as u8;
                    let type_ident = type_ident(field_ty)?;
                    let type_upper = to_screaming_snake(&type_ident.to_string());
                    let seg_upper = to_screaming_snake(seg_name);
                    let assoc_offset = format_ident!("{}_OFFSET", seg_upper);
                    let type_alias = format_ident!("{}_{}_TYPE", type_upper, seg_upper);
                    quote! {
                        ::hopper::__runtime::write_policy::WriteRange::new(
                            #idx_u8,
                            ::hopper::hopper_core::account::HEADER_LEN as u32
                                + <#field_ty>::#assoc_offset,
                            ::core::mem::size_of::<#type_alias>() as u32,
                        )
                    }
                }
                DeclaredRange::Tail {
                    pos,
                    field_ty,
                    seg_name,
                } => {
                    let idx_u8 = *pos as u8;
                    let seg_upper = to_screaming_snake(seg_name);
                    let assoc_offset = format_ident!("{}_OFFSET", seg_upper);
                    quote! {
                        ::hopper::__runtime::write_policy::WriteRange::tail_from(
                            #idx_u8,
                            ::hopper::hopper_core::account::HEADER_LEN as u32
                                + <#field_ty>::#assoc_offset,
                        )
                    }
                }
            });
        }
    }

    // Consumer 1: the always-on hidden declared-range const. Assoc-const
    // spellings only (`<Ty>::SEG_OFFSET` / `<Ty>::SEG_SIZE`) so the const
    // resolves wherever the field type resolves, unlike the legacy
    // alias-typed spelling above, it must not impose a name-in-scope
    // requirement on contexts that never asked for `strict_writes`.
    // Values are identical (`{SEG}_SIZE` is `size_of` of the same field
    // type). Indices are LOCAL (base-0 within this context): the
    // embedding outer rebases them by the composite's flattened offset.
    let declared_write_ranges_item: TokenStream = if has_composite {
        // A composite CONTAINER cannot itself be embedded (nesting is
        // single-level, refused via `__HOPPER_EMBEDDABLE`), so nothing
        // ever splices its declared set, skip the const instead of
        // emitting a second composed array nobody can reference.
        TokenStream::new()
    } else {
        let mut declared_lits: Vec<TokenStream> = Vec::new();
        for dr in &declared_ranges {
            declared_lits.push(match dr {
                DeclaredRange::Whole(pos) => {
                    let idx_u8 = *pos as u8;
                    quote! {
                        ::hopper::__runtime::write_policy::WriteRange::whole_account(#idx_u8)
                    }
                }
                DeclaredRange::Segment {
                    pos,
                    field_ty,
                    seg_name,
                } => {
                    let idx_u8 = *pos as u8;
                    let seg_upper = to_screaming_snake(seg_name);
                    let assoc_offset = format_ident!("{}_OFFSET", seg_upper);
                    let assoc_size = format_ident!("{}_SIZE", seg_upper);
                    quote! {
                        ::hopper::__runtime::write_policy::WriteRange::new(
                            #idx_u8,
                            ::hopper::hopper_core::account::HEADER_LEN as u32
                                + <#field_ty>::#assoc_offset,
                            <#field_ty>::#assoc_size
                        )
                    }
                }
                DeclaredRange::Tail {
                    pos,
                    field_ty,
                    seg_name,
                } => {
                    let idx_u8 = *pos as u8;
                    let seg_upper = to_screaming_snake(seg_name);
                    let assoc_offset = format_ident!("{}_OFFSET", seg_upper);
                    quote! {
                        ::hopper::__runtime::write_policy::WriteRange::tail_from(
                            #idx_u8,
                            ::hopper::hopper_core::account::HEADER_LEN as u32
                                + <#field_ty>::#assoc_offset,
                        )
                    }
                }
            });
        }
        quote! {
            /// Raw declared write-range structure of this context, the
            /// ranges its `mut` / `mut(seg, ...)` / lifecycle
            /// declarations describe, at LOCAL (base-0) account indices,
            /// emitted regardless of `strict_writes` and carrying **no
            /// authority** on their own (`WRITE_RANGES` stays empty
            /// without the opt-in). Exists so a `strict_writes` context
            /// embedding this one as a `#[composite]` field can splice
            /// the inner structure into its composed policy at const
            /// time with each index rebased by the flattened offset.
            #[doc(hidden)]
            pub const __HOPPER_DECLARED_WRITE_RANGES:
                &'static [::hopper::__runtime::write_policy::WriteRange] = &[
                    #(#declared_lits),*
                ];
        }
    };

    // Generate the lamport permission set.
    //
    // Explicit `lamports(field, ...)` names PLUS the implied lifecycle
    // set. The implication mirrors what the generated lifecycle helpers
    // *actually do* with lamports (so declared helpers keep working
    // under the gate, and the published set is true, not convenient):
    //
    //   - whole-account `mut` / `init` / `realloc` / `close` fields:
    //     full control of the account includes its balance (init
    //     credits it, realloc tops it up, close drains it);
    //   - `init` payer: debited by `CreateAccount` / the top-up
    //     `CreateAccountAllowPrefund` inside `hopper_init!`;
    //   - `realloc` payer (`realloc_payer`): debited by
    //     `safe_realloc`'s rent top-up;
    //   - `close = target` destination and `sweep = target` target:
    //     credited with the drained balance;
    //   - `sweep` source: drained;
    //   - Metaplex helper roles (`metadata::*` / `master_edition::*`):
    //     the generated `create_<field>()` methods CPI into Metaplex
    //     with **writable** metas on the created metadata/edition PDA
    //     (this field), the payer, and, master edition only, the
    //     mint. The payer is debited and the created PDA credited by
    //     the inner System CPI, so all of them move lamports.
    //
    // Additionally, every account the macro's own helpers hand
    // **writable** to a CPI callee (the `init` payer to the System
    // Program; the Metaplex roles above) is unbounded delegation of
    // both dimensions; so each also receives a whole-account data
    // range (published in WRITE_RANGES; the delegation is real, the
    // set states it; `check_lamport_delegation` demands both). These
    // extra ranges are emitted only under `lamports(...)`, keeping
    // bare `strict_writes` output byte-identical to the legacy contract.
    let lamport_accounts_const_ident = format_ident!("__HOPPER_{}_LAMPORT_ACCOUNTS", name);
    // Both sets are collected as FIELD POSITIONS (not `u8` indices) so
    // one scan serves both renderings: `u8` literals composite-free
    // (byte-identical to the pre-composite lowering, positions ARE the
    // indices there), const-expr flattened offsets in a container.
    let mut lamport_positions: Vec<usize> = Vec::new();
    // Writable-CPI-meta delegation extras (init payer, Metaplex roles):
    // whole-account ranges appended AFTER the declared set, in grant
    // order, exactly like the pre-composite lowering.
    let mut delegable_extra_positions: Vec<usize> = Vec::new();
    if mutation_complete {
        let push_pos = |v: &mut Vec<usize>, pos: usize| {
            if !v.contains(&pos) {
                v.push(pos);
            }
        };
        if let Some(named) = &context_options.lamports {
            for ident in named {
                let idx = sibling_index(&ctx_fields, ident, "lamports")?;
                if ctx_fields[idx].attr.composite {
                    return Err(syn::Error::new_spanned(
                        ident,
                        format!(
                            "`lamports({ident})` names a `#[composite]` field: the lamport \
                             dimension grants only the outer context's own account fields. An \
                             account inside an embedded context cannot be granted lamport \
                             permission from the outer (an embeddable inner carries no \
                             lifecycle or `lamports(...)` of its own), flatten the inner \
                             context into this one if one of its accounts must move lamports."
                        ),
                    ));
                }
                push_pos(&mut lamport_positions, idx);
            }
        }
        for cf in &ctx_fields {
            let whole_account = cf.attr.is_mut
                || cf.attr.init
                || cf.attr.init_if_needed
                || cf.attr.realloc.is_some()
                || cf.attr.close.is_some();
            if whole_account {
                push_pos(&mut lamport_positions, cf.index);
            }
            if cf.attr.sweep.is_some() {
                push_pos(&mut lamport_positions, cf.index);
            }
            if let (true, Some(payer_ident)) = (
                cf.attr.init || cf.attr.init_if_needed,
                cf.attr.payer.as_ref(),
            ) {
                let payer_idx = sibling_index(&ctx_fields, payer_ident, "init payer")?;
                // Writable CPI hand-off to the System Program: the payer
                // needs lamport permission AND the whole-account data
                // grant.
                grant_cpi_delegable(
                    payer_idx,
                    &mut lamport_positions,
                    &mut whole_account_positions,
                    &mut delegable_extra_positions,
                );
            }
            // Generated Metaplex CPI helpers: `create_<field>()` hands
            // writable metas to Metaplex, CreateMetadataAccountV3
            // marks the metadata PDA (this field) and the payer
            // writable; CreateMasterEditionV3 marks the edition PDA
            // (this field), the mint, and the payer writable (see the
            // account tables in `hopper-metaplex::instructions`).
            // Every writable meta is a both-dimension delegation, so
            // each of these accounts gets lamports + a whole-account
            // range; otherwise the gate refuses the helper's own CPI
            // at runtime and the published helper is unusable.
            if metadata_cpi_helper_declared(&cf.attr) {
                let payer_ident = cf.attr.metadata_payer.as_ref().unwrap();
                let payer_idx = sibling_index(&ctx_fields, payer_ident, "metadata::payer")?;
                for idx in [cf.index, payer_idx] {
                    grant_cpi_delegable(
                        idx,
                        &mut lamport_positions,
                        &mut whole_account_positions,
                        &mut delegable_extra_positions,
                    );
                }
            }
            if master_edition_cpi_helper_declared(&cf.attr) {
                let mint_ident = cf.attr.master_edition_mint.as_ref().unwrap();
                let mint_idx = sibling_index(&ctx_fields, mint_ident, "master_edition::mint")?;
                let payer_ident = cf.attr.master_edition_payer.as_ref().unwrap();
                let payer_idx = sibling_index(&ctx_fields, payer_ident, "master_edition::payer")?;
                for idx in [cf.index, mint_idx, payer_idx] {
                    grant_cpi_delegable(
                        idx,
                        &mut lamport_positions,
                        &mut whole_account_positions,
                        &mut delegable_extra_positions,
                    );
                }
            }
            if cf.attr.realloc.is_some() {
                if let Some(payer_ident) = &cf.attr.realloc_payer {
                    let payer_idx = sibling_index(&ctx_fields, payer_ident, "realloc_payer")?;
                    push_pos(&mut lamport_positions, payer_idx);
                }
            }
            if let Some(target) = &cf.attr.close {
                let target_idx = sibling_index(&ctx_fields, target, "close target")?;
                push_pos(&mut lamport_positions, target_idx);
            }
            if let Some(target) = &cf.attr.sweep {
                let target_idx = sibling_index(&ctx_fields, target, "sweep target")?;
                push_pos(&mut lamport_positions, target_idx);
            }
        }
        // Field positions are monotone in flattened offset, so sorting
        // positions sorts the published indices in both renderings.
        lamport_positions.sort_unstable();
    }
    // The composite-free delegation extras join the authority ranges
    // AFTER the declared set, in grant order (the pre-composite shape).
    if strict_writes_enabled && !has_composite {
        for pos in &delegable_extra_positions {
            let idx_u8 = *pos as u8;
            range_exprs.push(quote! {
                ::hopper::__runtime::write_policy::WriteRange::whole_account(#idx_u8)
            });
        }
    }
    let lamport_index_lits: Vec<TokenStream> = lamport_positions
        .iter()
        .map(|&pos| {
            if has_composite {
                // Flattened local offset, a const expression. The `as u8`
                // is bounded by the composed array's `<= 256` assert,
                // `mutation_complete` implies `strict_writes`, so the
                // composed array (and its eagerly-evaluated assert)
                // always exists alongside this list.
                let local = &local_offsets[pos];
                quote! { (#local) as u8 }
            } else {
                let idx = pos as u8;
                quote! { #idx }
            }
        })
        .collect();
    // Single source of truth for the lamport permission set, mirroring
    // the write-ranges const: the runtime `WritePolicy`, the
    // `LAMPORT_ACCOUNTS` associated const, and
    // `SCHEMA_METADATA.lamport_accounts` all read this one const.
    let lamport_accounts_const_item = quote! {
        #[doc(hidden)]
        #[allow(non_upper_case_globals)]
        #vis const #lamport_accounts_const_ident: &[u8] = &[
            #(#lamport_index_lits),*
        ];
    };
    // Consumer 3: the composite container's authority set under
    // `strict_writes` is a compile-time-COMPOSED module-level array,
    // the same const-eval copy-loop pattern as `__HOPPER_SCHEMA_ACCOUNTS`
    // (outer leaves in declaration order, each `#[composite]` field
    // spliced from the inner context's `__HOPPER_DECLARED_WRITE_RANGES`
    // with every account index rebased by the composite's flattened base
    // offset, delegation extras appended last). Module level (not on the
    // impl) because `bind()`'s function-local `static WritePolicy` must
    // reference the result with no generics in scope; every path inside
    // is generics-dropped, so the consts are fully concrete.
    let write_ranges_len_ident = format_ident!("__HOPPER_{}_WRITE_RANGES_LEN", name);
    let write_ranges_arr_ident = format_ident!("__HOPPER_{}_WRITE_RANGES_ARR", name);
    let (composed_write_ranges_items, write_ranges_value): (TokenStream, TokenStream) =
        if !(strict_writes_enabled && has_composite) {
            (TokenStream::new(), quote! { &[ #(#range_exprs),* ] })
        } else {
            let mut len_terms: Vec<TokenStream> = Vec::new();
            let mut fill_stmts: Vec<TokenStream> = Vec::new();
            for cf in &ctx_fields {
                let local = &local_offsets[cf.index];
                if cf.attr.composite {
                    let inner_spec = composite_spec_ty(&cf.ty)?;
                    len_terms.push(quote! {
                        #inner_spec::__HOPPER_DECLARED_WRITE_RANGES.len()
                    });
                    fill_stmts.push(quote! {
                        {
                            // Inner context spliced with every account
                            // index rebased by the composite's flattened
                            // base offset. The inner's offsets/sizes are
                            // copied VERBATIM, an inner `mut(seg)` lease
                            // is enforceable from the outer gate exactly
                            // as it would be standalone.
                            let __inner = #inner_spec::__HOPPER_DECLARED_WRITE_RANGES;
                            let __base: usize = #local;
                            let mut __i = 0;
                            while __i < __inner.len() {
                                let mut __r = __inner[__i];
                                let __abs = __base + __r.account_index as usize;
                                ::core::assert!(
                                    __abs < 256,
                                    "composite write-range rebase exceeds the u8 \
                                     account-index space of WritePolicy"
                                );
                                __r.account_index = __abs as u8;
                                __out[__n] = __r;
                                __n += 1;
                                __i += 1;
                            }
                        }
                    });
                    continue;
                }
                // Same realloc+segments carve-out as the composite-free
                // classification above (see the long note there): a
                // realloc'd field that also declares `mut(seg)` is scoped
                // to its segments, not whole-account. `realloc` sets
                // `is_mut` at parse time, so it must be special-cased
                // explicitly.
                let has_scoped_segments =
                    !cf.attr.mut_segments.is_empty() || !cf.attr.tail_segments.is_empty();
                let realloc_scoped_by_segments = cf.attr.realloc.is_some() && has_scoped_segments;
                let whole_account = !realloc_scoped_by_segments
                    && (cf.attr.is_mut
                        || cf.attr.init
                        || cf.attr.init_if_needed
                        || cf.attr.realloc.is_some()
                        || cf.attr.close.is_some());
                if whole_account {
                    len_terms.push(quote! { 1usize });
                    fill_stmts.push(quote! {
                        __out[__n] =
                            ::hopper::__runtime::write_policy::WriteRange::whole_account(
                                (#local) as u8
                            );
                        __n += 1;
                    });
                    continue;
                }
                if !has_scoped_segments {
                    continue;
                }
                // Assoc-const spellings (like the declared const above):
                // the composed array lives at module scope, where only
                // path-resolved constants are guaranteed to be in scope.
                let field_ty = layout_type_for_field(cf).unwrap_or_else(|| cf.ty.clone());
                for seg_name in &cf.attr.mut_segments {
                    let seg_upper = to_screaming_snake(seg_name);
                    let assoc_offset = format_ident!("{}_OFFSET", seg_upper);
                    let assoc_size = format_ident!("{}_SIZE", seg_upper);
                    len_terms.push(quote! { 1usize });
                    fill_stmts.push(quote! {
                        __out[__n] = ::hopper::__runtime::write_policy::WriteRange::new(
                            (#local) as u8,
                            ::hopper::hopper_core::account::HEADER_LEN as u32
                                + <#field_ty>::#assoc_offset,
                            <#field_ty>::#assoc_size
                        );
                        __n += 1;
                    });
                }
                for seg_name in &cf.attr.tail_segments {
                    let seg_upper = to_screaming_snake(seg_name);
                    let assoc_offset = format_ident!("{}_OFFSET", seg_upper);
                    len_terms.push(quote! { 1usize });
                    fill_stmts.push(quote! {
                        __out[__n] = ::hopper::__runtime::write_policy::WriteRange::tail_from(
                            (#local) as u8,
                            ::hopper::hopper_core::account::HEADER_LEN as u32
                                + <#field_ty>::#assoc_offset,
                        );
                        __n += 1;
                    });
                }
            }
            // Writable-CPI delegation extras, appended after the declared
            // set in grant order, same shape as the composite-free path.
            for pos in &delegable_extra_positions {
                let local = &local_offsets[*pos];
                len_terms.push(quote! { 1usize });
                fill_stmts.push(quote! {
                    __out[__n] = ::hopper::__runtime::write_policy::WriteRange::whole_account(
                        (#local) as u8
                    );
                    __n += 1;
                });
            }
            let items = quote! {
                /// Number of composed write ranges: one per outer leaf
                /// grant plus each inner context's full declared set.
                #[doc(hidden)]
                #[allow(non_upper_case_globals)]
                #vis const #write_ranges_len_ident: usize = 0usize #( + #len_terms )*;

                /// Compile-time-composed write-range set for a composite
                /// container under `strict_writes`: outer leaves at their
                /// flattened const-expr indices, inner contexts spliced
                /// from `__HOPPER_DECLARED_WRITE_RANGES` with rebased
                /// indices, delegation extras last. Referenced by the
                /// module-level authority slice below (and through it by
                /// the installed `WritePolicy`, `WRITE_RANGES`, and
                /// `SCHEMA_METADATA`), so published == enforced holds in
                /// the composed world too.
                #[doc(hidden)]
                #[allow(non_upper_case_globals)]
                #vis const #write_ranges_arr_ident:
                    [::hopper::__runtime::write_policy::WriteRange; #write_ranges_len_ident] = {
                    // WritePolicy addresses accounts with `u8`; a
                    // flattened context wider than that index space
                    // cannot be strictly gated. This assert also bounds
                    // every `(offset) as u8` cast in the fill below and
                    // in the composed lamport list (module consts are
                    // evaluated eagerly, so it can never be skipped).
                    ::core::assert!(
                        (#account_count_expr) <= 256,
                        "composite context exceeds the u8 account-index space of WritePolicy"
                    );
                    let mut __out =
                        [::hopper::__runtime::write_policy::WriteRange::new(0, 0, 0);
                            #write_ranges_len_ident];
                    let mut __n = 0usize;
                    #(#fill_stmts)*
                    ::core::assert!(
                        __n == #write_ranges_len_ident,
                        "composed write-range fill must cover the declared length"
                    );
                    __out
                };
            };
            (items, quote! { &#write_ranges_arr_ident })
        };

    // Empty (and carrying no authority) unless `strict_writes` is on,
    // mirroring `InstructionDescriptor.write_ranges` semantics. With a
    // `#[composite]` field the strict set is the composed array above;
    // composite-free output stays byte-identical to the pre-composite
    // inline-literal lowering.
    let write_ranges_const_item = quote! {
        #[doc(hidden)]
        // The verbatim context name keeps the ident injective; consts
        // are conventionally SCREAMING so silence the case lint.
        #[allow(non_upper_case_globals)]
        #vis const #write_ranges_const_ident:
            &[::hopper::__runtime::write_policy::WriteRange] = #write_ranges_value;
    };
    // Under the lamport dimension the policy carries both dimensions and
    // `bind()` additionally installs the instruction-scoped lamport gate;
    // the returned RAII guard is stored on the bound context so the gate
    // lives exactly as long as the bound instruction scope. The install
    // is fallible (gate-store capacity/occupancy, `0xD1__` error page)
    // and fails the bind loudly via `?` rather than truncating the
    // governed set or sharing another gate's slot. The `static` is
    // emitted at function-statement level (no wrapping block) so the
    // guard binding stays in scope for the bound-struct constructor.
    // Collected (not a lazy Map): the parametric argument values are
    // interpolated more than once, into `set_parametric_write_policy`
    // AND into the ambient gate install below; so the sequence must be
    // re-iterable.
    let parametric_arg_values: Vec<TokenStream> = parametric_selectors
        .iter()
        .map(|(selector, selector_ty, _)| {
            quote! {
                <#selector_ty as ::hopper::__runtime::write_policy::ExactCellSelector>::to_u32(
                    #selector,
                )
            }
        })
        .collect();
    // Retain the same selectors used by the policy for the generated typed
    // cell accessors. No storage is added to contexts without cells(...).
    let cell_selector_count = parametric_selectors.len();
    let cell_selectors_field_decl = has_parametric_writes.then(|| {
        quote! {
            __hopper_cell_selectors: [u32; #cell_selector_count],
        }
    });
    let cell_selectors_bound_field = has_parametric_writes.then(|| {
        quote! {
            __hopper_cell_selectors: [#(#parametric_arg_values),*],
        }
    });
    let write_policy_install_stmt: TokenStream = if mutation_complete && has_parametric_writes {
        quote! {
            static __HOPPER_WRITE_POLICY:
                ::hopper::__runtime::write_policy::WritePolicy =
                ::hopper::__runtime::write_policy::WritePolicy::with_parametric_and_lamports(
                    #write_ranges_const_ident,
                    #parametric_write_ranges_const_ident,
                    #lamport_accounts_const_ident,
                );
            ctx.set_parametric_write_policy(
                &__HOPPER_WRITE_POLICY,
                &[#(#parametric_arg_values),*],
            )?;
            let __hopper_lamport_gate =
                ::hopper::__runtime::write_policy::try_install_lamport_gate(
                    ctx.accounts(),
                    &__HOPPER_WRITE_POLICY,
                )?;
        }
    } else if mutation_complete {
        quote! {
            static __HOPPER_WRITE_POLICY:
                ::hopper::__runtime::write_policy::WritePolicy =
                ::hopper::__runtime::write_policy::WritePolicy::with_lamports(
                    #write_ranges_const_ident,
                    #lamport_accounts_const_ident,
                );
            ctx.set_write_policy(&__HOPPER_WRITE_POLICY);
            let __hopper_lamport_gate =
                ::hopper::__runtime::write_policy::try_install_lamport_gate(
                    ctx.accounts(),
                    &__HOPPER_WRITE_POLICY,
                )?;
        }
    } else if strict_writes_enabled && has_parametric_writes {
        // Bare `strict_writes` (no `lamports(...)`), parametric cells. A
        // data-only ambient gate is installed just like the
        // mutation-complete case, so the raw `AccountView` surfaces are
        // governed too, the lamport dimension stays passthrough (the
        // documented backward-compat carve-out; see `mutation_complete`).
        // The install is emitted at statement level (no wrapping block) so
        // the guard escapes into the bound-struct constructor. Args are
        // forwarded so parametric cells resolve on the raw surfaces.
        quote! {
            static __HOPPER_WRITE_POLICY:
                ::hopper::__runtime::write_policy::WritePolicy =
                ::hopper::__runtime::write_policy::WritePolicy::with_parametric(
                    #write_ranges_const_ident,
                    #parametric_write_ranges_const_ident,
                );
            ctx.set_parametric_write_policy(
                &__HOPPER_WRITE_POLICY,
                &[#(#parametric_arg_values),*],
            )?;
            let __hopper_lamport_gate =
                ::hopper::__runtime::write_policy::try_install_ambient_gate_with_args(
                    ctx.accounts(),
                    &__HOPPER_WRITE_POLICY,
                    &[#(#parametric_arg_values),*],
                )?;
        }
    } else if strict_writes_enabled {
        // Bare `strict_writes`, no parametric cells. Same data-only
        // ambient gate: raw data mutation, account transitions, writable
        // CPI delegation, and out-of-set accounts are governed; direct
        // lamport arithmetic stays passthrough (data-only carve-out).
        quote! {
            static __HOPPER_WRITE_POLICY:
                ::hopper::__runtime::write_policy::WritePolicy =
                ::hopper::__runtime::write_policy::WritePolicy::new(
                    #write_ranges_const_ident,
                );
            ctx.set_write_policy(&__HOPPER_WRITE_POLICY);
            let __hopper_lamport_gate =
                ::hopper::__runtime::write_policy::try_install_ambient_gate_with_args(
                    ctx.accounts(),
                    &__HOPPER_WRITE_POLICY,
                    &[],
                )?;
        }
    } else {
        TokenStream::new()
    };
    // Soundness fence: a strict-writes context relies on the ambient gate
    // governing the PUBLIC raw AccountView surfaces too (the closed
    // bypass). The `unguarded-raw-surfaces` size opt-out exists only for
    // raw-tier programs that never bind a strict context, so combining
    // the two must be a compile error, never a silent hole.
    let write_policy_install_stmt: TokenStream = if strict_writes_enabled || mutation_complete {
        quote! {
            const _: () = assert!(
                ::hopper::__runtime::write_policy::RAW_SURFACES_GUARDED,
                "strict_writes requires the guarded raw account surfaces; remove the \
                 `unguarded-raw-surfaces` feature from this build"
            );
            #write_policy_install_stmt
        }
    } else {
        write_policy_install_stmt
    };
    // Bound-struct plumbing for the ambient gate guard. Present whenever
    // the install statement above created a guard; i.e. for ANY bound
    // strict context (bare `strict_writes` installs a data-only gate;
    // `mutation_complete` a full data+lamport gate); so the guard lives
    // exactly as long as the bound instruction scope. The guard type is
    // the same regardless of the declared dimensions.
    let installs_ambient_gate = strict_writes_enabled || mutation_complete;
    let lamport_gate_field_decl: TokenStream = if installs_ambient_gate {
        quote! {
            #[doc(hidden)]
            __hopper_lamport_gate:
                ::hopper::__runtime::write_policy::LamportGateGuard<'a>,
        }
    } else {
        TokenStream::new()
    };
    let lamport_gate_bound_field: TokenStream = if installs_ambient_gate {
        quote! { __hopper_lamport_gate, }
    } else {
        TokenStream::new()
    };
    // A mutation-complete context exposes the gated
    // lamport transfer as a first-class bound-context method, so the
    // discoverable spelling under `lamports(...)` is the one whose
    // mutation the gate can see. No new codegen surface style: it is a
    // fixed-name thin delegation like the unconditional `account()` /
    // `program_id()` methods, emitted conditionally exactly like the
    // gate-guard field above. It delegates to
    // `hopper_runtime::transfer_lamports`, which runs the substrate
    // helper's arithmetic through the gated `native_boundary` funnel
    // (both sides checked BEFORE any balance change). The generated
    // lifecycle helpers already route through that same funnel:
    // `sweep_*` calls `try_set_lamports` directly, `close_*` goes via
    // `safe_close_with_sentinel` -> `move_all_lamports`, and
    // `realloc_*` via `safe_realloc`, all `try_set_lamports` inside.
    let gated_transfer_method: TokenStream = if mutation_complete {
        quote! {
            /// Gate-checked lamport transfer between two accounts of
            /// this instruction. Delegates to
            /// `hopper_runtime::transfer_lamports`: both sides are
            /// checked against this context's declared lamport set
            /// **before** any balance changes (refusal is
            /// `Custom(0xD000 | account_index)`), insufficient funds /
            /// overflow are checked before either side is applied, and
            /// a same-address transfer is a balance-checked net zero.
            /// Prefer this over the substrate
            /// `batch::transfer_lamports`, which bypasses the lamport
            /// gate by design.
            #[inline]
            #vis fn transfer_lamports(
                &self,
                from: &::hopper::prelude::AccountView<'_>,
                to: &::hopper::prelude::AccountView<'_>,
                amount: u64,
            ) -> ::core::result::Result<(), ::hopper::__runtime::ProgramError> {
                ::hopper::__runtime::transfer_lamports(from, to, amount)
            }
        }
    } else {
        TokenStream::new()
    };

    let auto_lifecycle_stmts: Vec<TokenStream> = ctx_fields
        .iter()
        .flat_map(|cf| {
            let should_auto = context_options.auto_lifecycle || cf.attr.auto_lifecycle;
            // A `StateMut` field was created before the bound accounts were
            // built; see `held_creation_calls`.
            let creates_at_bind = init_at_bind(cf, &context_options) && !held_init(cf);
            if !should_auto && !creates_at_bind {
                return Vec::new();
            }

            let field_name = &cf.name;
            let mut calls = Vec::new();
            // What bind does to this account after its checks passed runs
            // under a name too, in the words of the attribute. A creation
            // the System or Token program refused is otherwise an error
            // from another program with no field beside it.
            let step = |rule: &str| format!("{}.{} failed: {rule}", name, field_name);
            if creates_at_bind {
                let init_fn = format_ident!("__hopper_init_{}", field_name);
                let line = step(if cf.attr.init_if_needed {
                    "init_if_needed"
                } else {
                    "init"
                });
                // Seeded init helpers take the declared instruction args
                // (their seed expressions may reference them); bind's body
                // has those bindings in scope as parameters.
                if has_instruction_args
                    && (cf.attr.seeds.is_some()
                        || cf.attr.quoted_rent.is_some()
                        || token_creation(&cf.attr).is_some())
                {
                    let names = arg_names.clone();
                    calls.push(quote! {
                        ::hopper::__runtime::__hopper_named_try!(
                            #line,
                            __hopper_bound.#init_fn(#(#names),*)
                        );
                    });
                } else {
                    calls.push(quote! {
                        ::hopper::__runtime::__hopper_named_try!(#line, __hopper_bound.#init_fn());
                    });
                }
            }
            // A held field was resized before the bound accounts were
            // built, by the creator.
            if should_auto && cf.attr.realloc.is_some() && !field_is_held(&cf.ty) {
                let realloc_fn = format_ident!("realloc_{}", field_name);
                let line = step("realloc");
                calls.push(quote! {
                    ::hopper::__runtime::__hopper_named_try!(#line, __hopper_bound.#realloc_fn());
                });
            }
            if should_auto && cf.attr.close.is_some() && !field_is_held(&cf.ty) {
                let close_fn = format_ident!("close_{}", field_name);
                let line = step("close");
                calls.push(quote! {
                    ::hopper::__runtime::__hopper_named_try!(#line, __hopper_bound.#close_fn());
                });
            }
            calls
        })
        .collect();

    // `StateMut` fields the context creates. Bind runs their creation
    // after validation and the write policy and before it builds the bound
    // accounts, so the hold a field is built with is taken on the account
    // the creation just wrote. Nothing is held yet at that point, so a seed
    // of such a field may read any other account of the context.
    //
    // The helpers are methods of a value that carries the raw context and
    // the bumps, the two things a creation reads, because the bound context
    // does not exist yet.
    let creator_name = format_ident!("__Hopper{}Creator", name);
    let (creator_items, held_creation_stmt) = if creator_methods.is_empty() {
        (TokenStream::new(), TokenStream::new())
    } else {
        (
            quote! {
                #[doc(hidden)]
                #vis struct #creator_name<
                    'ctx,
                    'a,
                    const __HOPPER_BASE: usize = 0,
                    const __HOPPER_SITE: u32 = 0,
                > {
                    ctx: &'ctx ::hopper::prelude::Context<'a>,
                    bumps: &'ctx #bumps_name,
                }

                impl<'ctx, 'a, const __HOPPER_BASE: usize, const __HOPPER_SITE: u32>
                    #creator_name<'ctx, 'a, __HOPPER_BASE, __HOPPER_SITE>
                {
                    #(#creator_methods)*
                }
            },
            quote! {
                {
                    let __hopper_creator =
                        #creator_name::<'_, '_, { __HOPPER_BASE }, { __HOPPER_SITE }> {
                        ctx: &*ctx,
                        bumps: &__hopper_bumps,
                    };
                    #(#held_creation_calls)*
                }
            },
        )
    };

    // Emit the user-validate call only when the author opted in.
    // The call is spelled `<Bound>::validate(&bound)` so a user who
    // forgets to define the method sees a clean "no method named
    // `validate`" error pointing at their own impl block, not at
    // macro-generated code.
    let user_validate_call: TokenStream = if user_validate {
        quote! {
            #bound_name::validate(&__hopper_bound)?;
        }
    } else {
        TokenStream::new()
    };

    // When called from `#[derive(Accounts)]` the struct already exists in
    // the user's source. Skip re-emitting it - emitting twice would be a
    // duplicate-definition error. When called from `#[hopper::context]`
    // we keep the original passthrough since attribute macros own the
    // item they decorate.
    let original_struct: TokenStream = if emit_struct {
        quote! { #input }
    } else {
        TokenStream::new()
    };

    // Generate opt-in touch-map support for self-describing transactions.
    //
    // Under `emit_touch_map` this context advertises `EMIT_TOUCH_MAP =
    // true` as a public associated const (emitted below on the spec
    // type). The DISPATCHER; which alone can see the handler's `Result`,
    // reads that const on the Ok path and, only then, calls
    // `Context::finish_with_touch_map()` to emit the instruction's
    // cumulative touch map as one `sol_log_data` record. That is what
    // makes the emit fire ONLY on success: a handler that returns `Err`
    // (via `?`, `require!`, a failed invariant, an access-control gate,
    // …) short-circuits before the dispatcher reaches the finish call, so
    // a failed, rolled-back instruction never advertises Write ranges for
    // state it did not keep.
    //
    // A `Drop` would be wrong here: Rust runs drop glue on EVERY scope
    // exit, the Ok return AND every early `?`/`Err` return, and a Drop
    // hook cannot observe the handler's `Result`, so it could not be
    // Ok-only (adversarial review, failed-instruction emission regression).
    //
    // The dispatcher spells the call as a `const`-guarded `if`, so for
    // every context whose `EMIT_TOUCH_MAP` is `false` (the default) the
    // call is dead-code-eliminated to zero instructions. The runtime
    // helper additionally no-ops when hopper-runtime's `touch-map`
    // feature is off, so even an opted-in context pays nothing on a build
    // without that feature (the feature gate lives in the runtime helper,
    // not in macro-emitted `#[cfg]`).
    let emit_touch_map_flag: bool = context_options.emit_touch_map;

    // ── Self-CPI events: the bound-context one-liner ───────────────────
    //
    // Under `event_cpi`, the bound context gains the fixed-name
    // `emit_event_cpi(&event)` delegation (the same conditional
    // same fixed-name pattern as the gated `transfer_lamports` method):
    // encode `[0xE0, 0x1E, tag, payload]` via the runtime's zero-alloc
    // encoder, then self-invoke through the checked `invoke_signed`
    // tier with the event-authority signer seeds. The bump comes from
    // `self.bumps.event_authority`, gathered once at bind by the same
    // verify call that validated the PDA; so the emit itself derives
    // nothing.
    let emit_event_cpi_method: TokenStream = if context_options.event_cpi {
        // The synthetic fields are the two trailing slots. The authority
        // resolves at its FLATTENED local offset, the plain field index
        // composite-free (byte-identical to the pre-composite lowering),
        // a const-expr sum past a `#[composite]` field; so the emit
        // reads the correct trailing slot in both worlds.
        let authority_idx = &local_offsets[account_count - 2];
        quote! {
            /// Emit a `#[hopper::event]` as an authenticated self-CPI so
            /// indexers read it from the transaction's inner-instruction
            /// metadata (which RPC nodes do not truncate, unlike logs).
            ///
            /// Wire format: `[0xE0, 0x1E, tag, payload]`, 3 bytes of
            /// instruction-data overhead per event vs Anchor
            /// `emit_cpi!`'s 16 (8-byte instruction tag + 8-byte event
            /// discriminator). The self-CPI is signed by this context's
            /// auto-appended event-authority PDA using the bump captured
            /// at bind; the generated program dispatcher authenticates
            /// the event in the reserved `[0xE0, 0x1E]` sink before
            /// accepting it.
            #[inline]
            #vis fn emit_event_cpi<E: ::hopper::__runtime::cpi_event::CpiEvent>(
                &self,
                event: &E,
            ) -> ::core::result::Result<(), ::hopper::__runtime::ProgramError> {
                let __hopper_authority = self.ctx.account(__HOPPER_BASE + #authority_idx)?;
                let mut __hopper_buf =
                    [0u8; 3 + ::hopper::__runtime::cpi_event::MAX_EVENT_PAYLOAD];
                let __hopper_len = ::hopper::__runtime::cpi_event::encode_event_cpi(
                    <E as ::hopper::__runtime::cpi_event::CpiEvent>::TAG,
                    ::hopper::__runtime::cpi_event::CpiEvent::payload_bytes(event),
                    &mut __hopper_buf,
                )
                .ok_or(::hopper::__runtime::ProgramError::InvalidInstructionData)?;
                let __hopper_bump: [u8; 1] = [self.bumps.event_authority];
                let __hopper_seeds: [&[u8]; 2] = [
                    ::hopper::__runtime::cpi_event::EVENT_AUTHORITY_SEED,
                    &__hopper_bump,
                ];
                ::hopper::__runtime::cpi_event::invoke_event_cpi(
                    self.ctx.program_id(),
                    __hopper_authority,
                    &__hopper_buf[..__hopper_len],
                    &__hopper_seeds,
                )
            }
        }
    } else {
        TokenStream::new()
    };
    let event_cpi_flag: bool = context_options.event_cpi;

    // ── Composite (nested) contexts: embeddability + base-parametric API ──
    //
    // A context is EMBEDDABLE (can be a `#[composite]` field of another)
    // only when validating it is the WHOLE of binding it: no
    // `#[instruction(...)]` args (they can't be threaded through the
    // outer's bind), no `strict_writes` / `lamports(...)` /
    // `emit_touch_map` / `event_cpi` (an outer composite bind runs the
    // inner's validators only; it would never install the inner's
    // policy/gate, run its fused authority verify, or reach its
    // dispatcher consts, so an inner opt-in would be silently inert;
    // note the OUTER may declare all of these since composite v2; they
    // compose across the boundary), no lifecycle / lazy-migration /
    // Metaplex-CPI helpers (bind-time writes and CPI surfaces live in
    // the inner's own `bind()`, which an outer composite bind never
    // invokes, so embedding one would silently stop e.g. the migrate
    // crank), and, because nesting is single-level, no `#[composite]`
    // field of its own. Others assert this const before embedding, so a
    // non-embeddable inner is a clean compile error.
    let has_lifecycle = ctx_fields.iter().any(|cf| {
        cf.attr.init
            || cf.attr.init_if_needed
            || cf.attr.zero
            || cf.attr.close.is_some()
            || cf.attr.realloc.is_some()
            || cf.attr.sweep.is_some()
            || cf.attr.migrate.is_some()
            || metadata_cpi_helper_declared(&cf.attr)
            || master_edition_cpi_helper_declared(&cf.attr)
    });
    // A held field (`State` / `StateMut`) takes its borrow in the full
    // `bind()`. An outer composite bind only validates the inner context
    // and rebuilds its view on each access, long after the validator ran,
    // so the hold's "validated moments ago" contract would not hold there.
    let has_held_field = ctx_fields
        .iter()
        .any(|cf| !cf.attr.composite && field_is_held(&cf.ty));
    let holds_exclusive = ctx_fields
        .iter()
        .any(|cf| !cf.attr.composite && field_hold(&cf.ty) == Some(Hold::Exclusive));
    let closes_held = !held_close_stmts.is_empty();
    // A choice field binds its variant when the typed accounts are built.
    // An outer composite bind builds an inner context's accounts on each
    // access, so the choice would be made again each time, and any hold
    // its variant takes would come and go with the view.
    let has_choice_field = ctx_fields
        .iter()
        .any(|cf| !cf.attr.composite && field_choice(&cf.ty).is_some());
    let embeddable = !has_composite
        && !has_groups
        && !has_held_field
        && !has_choice_field
        && !has_instruction_args
        && !context_options.strict_writes
        && context_options.lamports.is_none()
        && !context_options.emit_touch_map
        && !context_options.event_cpi
        && !context_options.auto_lifecycle
        && !has_lifecycle;

    // Inner-access methods on the bound context: one per `#[composite]`
    // field, returning the inner context's bound view rebased to its
    // flattened slot offset. The outer is always top-level (base 0, a
    // container is not itself embeddable), so the offset is the concrete
    // `local_offsets[..]` and the turbofish is a concrete const expression.
    // The view is reconstructed WITHOUT re-validation (the outer bind
    // already validated the inner) by reborrowing the raw context.
    let mut composite_access_methods: Vec<TokenStream> = Vec::new();
    let mut composite_embeddable_asserts: Vec<TokenStream> = Vec::new();
    for (cf, _offset_expr) in &composite_fields {
        let field_name = &cf.name;
        let inner_spec = composite_spec_ty(&cf.ty)?;
        let inner_bound_ty = composite_bound_ty(&cf.ty)?;
        let local = &local_offsets[cf.index];
        let doc = format!(
            "Access the embedded `{}` context (a `#[composite]` nested context) as its own \
             bound context, rebased to its flattened slot offset. Reborrows the raw context, \
             so the returned view is tied to this `&mut` borrow; read nested PDA bumps through \
             `self.bumps().{}`.",
            field_name, field_name
        );
        composite_access_methods.push(quote! {
            #[doc = #doc]
            #[inline(always)]
            #vis fn #field_name(
                &mut self,
            ) -> ::core::result::Result<
                #inner_bound_ty<'_, 'a, { #local }>,
                ::hopper::__runtime::ProgramError,
            > {
                // SAFETY: this bound context exists only after its `bind`
                // validated the nested context at this offset.
                unsafe {
                    #inner_spec::__hopper_view_at::<{ #local }>(
                        &mut *self.ctx,
                        self.bumps.#field_name,
                    )
                }
            }
        });
        let inner_str = type_ident(&cf.ty)
            .map(|i| i.to_string())
            .unwrap_or_else(|_| quote!(#inner_spec).to_string());
        let msg = format!(
            "composite field `{}`: the inner context `{}` is not embeddable in Hopper v1. A \
             `#[composite]` inner context must be a plain validation context, no \
             `#[instruction(...)]` args, no `strict_writes` / `lamports(...)` / `emit_touch_map` \
             / `event_cpi` options, no `init` / `init_if_needed` / `zero` / `close` / `realloc` \
             / `sweep` / `migrate` (or Metaplex-CPI) lifecycle, no `State<..>` / `StateMut<..>` \
             / `OneOf<..>` field, and no nested `#[composite]` \
             field of its own. Flatten it into the outer context, or split it into a separate \
             instruction.",
            field_name, inner_str
        );
        composite_embeddable_asserts.push(quote! {
            const _: () = ::core::assert!(#inner_spec::__HOPPER_EMBEDDABLE, #msg);
        });
    }

    // What the account groups add. Each fragment is empty, or the tokens a
    // context without groups always had, when there are none.
    let group_room_expr: TokenStream = if has_groups {
        groups::room(&group_fields)
    } else {
        quote! { 0usize }
    };
    let group_required_term: TokenStream = if has_groups {
        let required = groups::required(&group_fields);
        quote! { + (#required) }
    } else {
        TokenStream::new()
    };
    let groups_take_the_rest = group_fields.iter().any(|group| group.takes_the_rest());
    let group_schema_items = groups::schema_items(&group_fields)?;
    let group_address_visitors = groups::address_visitors(&group_fields)?;
    // Read inside the bound context's own `impl`, where `Self` is the
    // bound type and the room is the declared context's.
    let remaining_from_expr: TokenStream = if has_groups {
        quote! { #name::ACCOUNT_ROOM }
    } else {
        account_count_expr.clone()
    };
    let top_validate_body: TokenStream = if has_groups {
        let writable: Vec<TokenStream> = ctx_fields
            .iter()
            .filter(|field| field.synthetic.is_none() && ix_keys::leaf_privileges(field).0)
            .map(|field| {
                let idx = field.index;
                quote! { ctx.account(#idx)? }
            })
            .collect();
        let group_checks =
            groups::validate_stmts(&group_fields, &quote! { Self::ACCOUNT_COUNT }, &writable);
        quote! {
            Self::__hopper_validate_sited::<0>(ctx #top_arg_name_fragment)?;
            #group_checks
            ::core::result::Result::Ok(())
        }
    } else {
        quote! { Self::__hopper_validate_sited::<0>(ctx #top_arg_name_fragment) }
    };

    // The top-level validate/bind surface. Composite-free contexts expose
    // a base-parametric `validate_at` / `bind_at` (real logic) plus zero-cost
    // base-0 forwarders under the public `validate` / `bind` names, and the
    // `__hopper_gather_bumps_at` / `__hopper_view_at` hooks an outer uses to
    // embed them. A composite CONTAINER stays base-0 (a `const __HOPPER_BASE:
    // usize = 0` puts the base in scope for the per-field turbofishes and the
    // inner delegations) and emits no `_at` surface, nesting a container
    // inside another is rejected via `__HOPPER_EMBEDDABLE`.
    // The fused leaf binder returns its validated bumps, so embedding does
    // not repeat derivation or evaluate a supplied bump expression twice.
    // Clone migration pre-steps for whichever bind arm is built.
    let migration_stmts_at = migration_stmts.clone();
    // Only EMBEDDABLE contexts get the base-parametric `_at` surface and the
    // embed hooks. A non-embeddable context, a composite container, or one
    // that opted into args / strict_writes / event_cpi / lifecycle, stays
    // base-0: those features bind bind-local state (`__hopper_lamport_gate`,
    // the fused event-authority bump) that only the full `bind` establishes,
    // so a stripped-down `__hopper_view_at` / `__hopper_gather_bumps_at`
    // could not reference it. Nesting such a context is refused by the
    // `__HOPPER_EMBEDDABLE` assertion at the outer's expansion.
    let validate_bind_fns: TokenStream = if embeddable {
        let bind_validation_body: TokenStream = if has_fused_validation {
            quote! {
                ctx.require_accounts(__HOPPER_BASE + Self::REQUIRED_ACCOUNT_COUNT)?;
                #(#bind_validation_stmts)*
            }
        } else {
            quote! {
                Self::__hopper_validate_sited_at::<__HOPPER_BASE, __HOPPER_SITE>(
                    ctx #top_arg_name_fragment
                )?;
            }
        };
        quote! {
            #(#per_field_validators)*

            /// Validate this context's accounts at a flattened base offset.
            ///
            /// `__HOPPER_BASE` is `0` at the top level (and every
            /// `__HOPPER_BASE + idx` const-folds back to `idx`, so the
            /// lowering is byte-identical to a non-composite context) and a
            /// concrete offset when this context is embedded as a
            /// `#[composite]` field of another. The public `validate` /
            /// `validate_with_args` forwards here with `0`.
            #[inline(always)]
            pub fn validate_at<const __HOPPER_BASE: usize>(
                ctx: &::hopper::prelude::Context<'_>
                #top_arg_param_fragment
            ) -> ::core::result::Result<(), ::hopper::__runtime::ProgramError> {
                Self::__hopper_validate_sited_at::<__HOPPER_BASE, 0>(ctx #top_arg_name_fragment)
            }

            /// The checks `validate_at` runs, as one copy for each place
            /// that asks for them.
            ///
            /// `__HOPPER_SITE` changes nothing in the body. It makes the
            /// function a different one for each handler of a program, so a
            /// context two handlers share is checked inside each of them, the
            /// way a context with one handler already is, and not through a
            /// call that has to find the context on the stack. `0` is every
            /// caller outside a handler.
            #[doc(hidden)]
            #[inline]
            pub fn __hopper_validate_sited_at<
                const __HOPPER_BASE: usize,
                const __HOPPER_SITE: u32,
            >(
                ctx: &::hopper::prelude::Context<'_>
                #top_arg_param_fragment
            ) -> ::core::result::Result<(), ::hopper::__runtime::ProgramError> {
                ctx.require_accounts(__HOPPER_BASE + Self::REQUIRED_ACCOUNT_COUNT)?;
                #(#validation_stmts)*
                Ok(())
            }

            #[inline(always)]
            pub fn #top_validate_ident(
                ctx: &::hopper::prelude::Context<'_>
                #top_arg_param_fragment
            ) -> ::core::result::Result<(), ::hopper::__runtime::ProgramError> {
                Self::validate_at::<0>(ctx #top_arg_name_fragment)
            }

            /// Bind this context at a flattened base offset (see
            /// [`validate_at`](Self::validate_at)). The public `bind` /
            /// `bind_with_args` forwards here with `0`.
            #[inline(always)]
            pub fn bind_at<'ctx, 'a, const __HOPPER_BASE: usize>(
                ctx: &'ctx mut ::hopper::prelude::Context<'a>
                #top_arg_param_fragment
            ) -> ::core::result::Result<
                #bound_name<'ctx, 'a, __HOPPER_BASE>,
                ::hopper::__runtime::ProgramError,
            > {
                // Whoever calls this may have installed a gate first, so
                // the bind looks for one. Only the dispatcher's own bind,
                // which runs before any handler code, skips the lookup.
                ctx.forget_entry_proof();
                Self::__hopper_bind_sited_at::<__HOPPER_BASE, 0>(ctx #top_arg_name_fragment)
            }

            /// The body of `bind_at`, one copy for each handler (see
            /// `__hopper_validate_sited_at`).
            #[doc(hidden)]
            #[inline]
            pub fn __hopper_bind_sited_at<
                'ctx,
                'a,
                const __HOPPER_BASE: usize,
                const __HOPPER_SITE: u32,
            >(
                ctx: &'ctx mut ::hopper::prelude::Context<'a>
                #top_arg_param_fragment
            ) -> ::core::result::Result<
                #bound_name<'ctx, 'a, __HOPPER_BASE>,
                ::hopper::__runtime::ProgramError,
            > {
                // Lazy-migration pre-steps run BEFORE the validation
                // fragment so validators see the upgraded account. Empty
                // by construction today (a migrate field forces the
                // non-embeddable arm); spliced here so "bind migrates
                // before validating" holds structurally in every arm.
                #(#migration_stmts_at)*
                let __hopper_bumps =
                    Self::__hopper_gather_sited_at::<__HOPPER_BASE, __HOPPER_SITE>(ctx)?;
                #write_policy_install_stmt
                #held_creation_stmt
                #accounts_init_stmt
                let __hopper_bound = #bound_name {
                    ctx,
                    #accounts_bound_field
                    #lamport_gate_bound_field
                    #cell_selectors_bound_field
                    bumps: __hopper_bumps,
                };
                #(#auto_lifecycle_stmts)*
                #user_validate_call
                Ok(__hopper_bound)
            }

            #[inline(always)]
            pub fn #top_bind_ident<'ctx, 'a>(
                ctx: &'ctx mut ::hopper::prelude::Context<'a>
                #top_arg_param_fragment
            ) -> ::core::result::Result<#bound_name<'ctx, 'a>, ::hopper::__runtime::ProgramError> {
                Self::bind_at::<0>(ctx #top_arg_name_fragment)
            }

            /// What `#[program]` calls for a handler: the bind, as that
            /// handler's own copy.
            #[doc(hidden)]
            #[inline(always)]
            pub fn __hopper_bind_sited<'ctx, 'a, const __HOPPER_SITE: u32>(
                ctx: &'ctx mut ::hopper::prelude::Context<'a>
                #top_arg_param_fragment
            ) -> ::core::result::Result<#bound_name<'ctx, 'a>, ::hopper::__runtime::ProgramError> {
                Self::__hopper_bind_sited_at::<0, __HOPPER_SITE>(ctx #top_arg_name_fragment)
            }

            /// Validate at a flattened offset and return the exact bumps
            /// established by those checks. Both direct and composite bind
            /// use this path; no seed or supplied-bump expression is rerun.
            #[doc(hidden)]
            #[inline(always)]
            pub fn __hopper_validate_and_gather_bumps_at<const __HOPPER_BASE: usize>(
                ctx: &::hopper::prelude::Context<'_>,
            ) -> ::core::result::Result<#bumps_name, ::hopper::__runtime::ProgramError> {
                Self::__hopper_gather_sited_at::<__HOPPER_BASE, 0>(ctx)
            }

            /// The same, inside the copy of the bind that asked.
            #[doc(hidden)]
            #[inline(always)]
            pub fn __hopper_gather_sited_at<
                const __HOPPER_BASE: usize,
                const __HOPPER_SITE: u32,
            >(
                ctx: &::hopper::prelude::Context<'_>,
            ) -> ::core::result::Result<#bumps_name, ::hopper::__runtime::ProgramError> {
                #bind_validation_body
                let mut __hopper_bumps = <#bumps_name as ::core::default::Default>::default();
                #( #bumps_gather_stmts )*
                Ok(__hopper_bumps)
            }

            /// Gather this context's PDA bumps at a flattened base offset
            /// without running the full account validators, for code that
            /// calls the hook directly. Generated bind uses the fused
            /// validation path instead.
            #[doc(hidden)]
            #[inline]
            pub fn __hopper_gather_bumps_at<const __HOPPER_BASE: usize>(
                ctx: &::hopper::prelude::Context<'_>,
            ) -> ::core::result::Result<#bumps_name, ::hopper::__runtime::ProgramError> {
                // `ctx` is unused when this context declares no PDA seeds.
                let _ = &ctx;
                let mut __hopper_bumps = <#bumps_name as ::core::default::Default>::default();
                #( #bumps_gather_stmts_hook )*
                Ok(__hopper_bumps)
            }

            /// Reconstruct the bound context at a flattened base offset
            /// without validating it again. The inner bumps are supplied by
            /// the caller. Fallible only through the slot lookups.
            ///
            /// # Safety
            ///
            /// This context's accounts at `__HOPPER_BASE` have passed its
            /// validators in the current instruction. An outer context's
            /// `bind` establishes that for each `#[composite]` field.
            #[doc(hidden)]
            #[inline]
            pub unsafe fn __hopper_view_at<'ctx, 'a, const __HOPPER_BASE: usize>(
                ctx: &'ctx mut ::hopper::prelude::Context<'a>,
                __hopper_bumps: #bumps_name,
            ) -> ::core::result::Result<
                #bound_name<'ctx, 'a, __HOPPER_BASE>,
                ::hopper::__runtime::ProgramError,
            > {
                // An inner context's holds end with it.
                #[allow(dead_code)]
                const __HOPPER_SITE: u32 = 0;
                #accounts_init_stmt
                ::core::result::Result::Ok(#bound_name {
                    ctx,
                    #accounts_bound_field
                    #lamport_gate_bound_field
                    #cell_selectors_bound_field
                    bumps: __hopper_bumps,
                })
            }
        }
    } else {
        quote! {
            #(#per_field_validators)*

            /// Validate the account slice against this context spec.
            ///
            /// Runs each per-field validator and each `#[composite]` inner
            /// context's `validate_at` at the flattened offset, in
            /// declaration order (so error precedence follows field order).
            #[inline(always)]
            pub fn #top_validate_ident(
                ctx: &::hopper::prelude::Context<'_>
                #top_arg_param_fragment
            ) -> ::core::result::Result<(), ::hopper::__runtime::ProgramError> {
                #top_validate_body
            }

            /// The checks `validate` runs, as one copy for each place that
            /// asks for them.
            ///
            /// `__HOPPER_SITE` changes nothing in the body. It makes the
            /// function a different one for each handler of a program, so a
            /// context two handlers share is checked inside each of them, the
            /// way a context with one handler already is, and not through a
            /// call that has to find the context on the stack. `0` is every
            /// caller outside a handler.
            #[doc(hidden)]
            #[inline]
            pub fn __hopper_validate_sited<const __HOPPER_SITE: u32>(
                ctx: &::hopper::prelude::Context<'_>
                #top_arg_param_fragment
            ) -> ::core::result::Result<(), ::hopper::__runtime::ProgramError> {
                // A composite container is always top-level; the `const`
                // puts the base in scope for the per-field turbofishes and
                // the inner-context delegations (all concrete const exprs).
                const __HOPPER_BASE: usize = 0;
                ctx.require_accounts(Self::REQUIRED_ACCOUNT_COUNT)?;
                #(#validation_stmts)*
                Ok(())
            }

            /// Bind a raw Hopper context into the typed proc-macro wrapper.
            #[inline(always)]
            pub fn #top_bind_ident<'ctx, 'a>(
                ctx: &'ctx mut ::hopper::prelude::Context<'a>
                #top_arg_param_fragment
            ) -> ::core::result::Result<#bound_name<'ctx, 'a>, ::hopper::__runtime::ProgramError> {
                // Whoever calls this may have installed a gate first, so
                // the bind looks for one. Only the dispatcher's own bind,
                // which runs before any handler code, skips the lookup.
                ctx.forget_entry_proof();
                Self::__hopper_bind_sited::<0>(ctx #top_arg_name_fragment)
            }

            /// The body of the bind, one copy for each handler (see
            /// `__hopper_validate_sited`). `#[program]` calls it with the
            /// handler's own number.
            #[doc(hidden)]
            #[inline]
            pub fn __hopper_bind_sited<'ctx, 'a, const __HOPPER_SITE: u32>(
                ctx: &'ctx mut ::hopper::prelude::Context<'a>
                #top_arg_param_fragment
            ) -> ::core::result::Result<#bound_name<'ctx, 'a>, ::hopper::__runtime::ProgramError> {
                const __HOPPER_BASE: usize = 0;
                // Lazy-migration pre-steps (`migrate(from = Old, with = f)`)
                // fire BEFORE the validation fragment: a slot still holding
                // a fully-valid OLD-layout header is migrated in place, so
                // the New-layout validators below see the upgraded account.
                // A migration error propagates as the instruction error
                // (the runtime then rolls the transaction back), matching
                // `migrate_layout`'s atomicity contract.
                #(#migration_stmts)*
                #bind_validate_fragment
                #write_policy_install_stmt
                let mut __hopper_bumps = <#bumps_name as ::core::default::Default>::default();
                #( #bumps_gather_stmts )*
                #held_creation_stmt
                #accounts_init_stmt
                let #accounts_bound_mut __hopper_bound = #bound_name {
                    ctx,
                    #accounts_bound_field
                    #lamport_gate_bound_field
                    #cell_selectors_bound_field
                    bumps: __hopper_bumps,
                };
                #accounts_fill_stmt
                #(#auto_lifecycle_stmts)*
                #user_validate_call
                Ok(__hopper_bound)
            }
        }
    };

    let expanded = quote! {
        // Emit the original struct unchanged (attribute macro path only).
        #original_struct

        // Single source of truth for this context's declared byte-range
        // write set. Referenced by the runtime `WritePolicy`
        // that `bind()` installs under `strict_writes`, by the
        // `WRITE_RANGES` associated const, and by
        // `SCHEMA_METADATA.write_ranges`, so the scheduler-legible
        // published set is byte-identical to the enforced set. For a
        // composite container under `strict_writes` the slice points at
        // the compile-time-composed array emitted just below it.
        #write_ranges_const_item
        #parametric_write_ranges_item
        #composed_write_ranges_items
        #schema_len_module_item
        #cpi_slot_items
        #ix_key_items

        // Single source of truth for the lamport permission
        // set (explicit `lamports(...)` + implied lifecycle roles).
        // Backs the runtime `WritePolicy`'s lamport dimension,
        // `LAMPORT_ACCOUNTS`, and `SCHEMA_METADATA.lamport_accounts`.
        #lamport_accounts_const_item

        /// Captured PDA bumps for every `seeds = ...` field in this
        /// context. Required PDAs expose a `u8`; optional PDAs expose
        /// an `Option<u8>`, with `None` when the account is absent.
        /// Read the verified bump from `ctx.bumps().<field>` before
        /// building CPI signer seeds.
        ///
        /// Anchor's `ctx.bumps.<field>` pattern, spelled out: the field
        /// set is derived at macro-expansion time from the fields that
        /// carry `seeds`, so there is zero runtime lookup and zero
        /// allocation. A context with no PDA fields still gets a valid
        /// type (empty body) so downstream code can name it uniformly.
        #[derive(::core::default::Default, ::core::clone::Clone, ::core::marker::Copy, ::core::fmt::Debug)]
        #vis struct #bumps_name {
            #( #bumps_field_defs )*
        }

        impl #bumps_name {
            /// Field names that carry a PDA bump, in declaration order.
            /// Lets off-chain tooling iterate the PDA slot set without
            /// needing reflection or a JSON descriptor.
            pub const FIELDS: &'static [&'static str] = &[
                #( #bumps_registry_entries ),*
            ];
        }

        // The bound context is generic over `__HOPPER_BASE`, the flattened
        // slot offset of the fields this context owns within the whole
        // instruction. It defaults to `0`, the top-level case; so every
        // existing spelling `#bound_name<'ctx, 'a>` keeps working and every
        // accessor's `__HOPPER_BASE + idx` const-folds back to `idx` (the
        // pre-composite, zero-cost lowering). When this context is embedded
        // as a `#[composite]` field, the outer binds it at a concrete
        // offset and `__HOPPER_BASE + idx` folds to the correct absolute
        // slot at monomorphization, no runtime add.
        #vis struct #bound_name<'ctx, 'a, const __HOPPER_BASE: usize = 0> {
            ctx: &'ctx mut ::hopper::prelude::Context<'a>,
            #accounts_field_decl
            #lamport_gate_field_decl
            #cell_selectors_field_decl
            pub bumps: #bumps_name,
        }

        #creator_items
        #(#managed_items)*

        #bound_seed_rules

        #vis struct #receipt_scope_name<const SNAP: usize> {
            #(#receipt_scope_fields)*
        }

        impl #impl_generics #name #ty_generics #where_clause {
            /// Number of accounts this context requires.
            pub const ACCOUNT_COUNT: usize = #account_count_expr;

            /// The accounts a transaction must pass: every slot except a
            /// trailing run of `Option<W>` fields, which bind `None` when
            /// they are not passed at all (or carry the program-id filler).
            pub const REQUIRED_ACCOUNT_COUNT: usize =
                (#account_count_expr) - #trailing_optional_count #group_required_term;

            /// The most accounts the context's account groups take: each
            /// `[G; N]` field in full, and a `Rest<G, MAX>` or an
            /// `InTurn<'info, G, MAX>` at its bound. `0` for a context
            /// without groups.
            pub const GROUP_ROOM: usize = #group_room_expr;

            /// The most accounts the context itself takes: its own and its
            /// groups'. A handler's remaining accounts come after these.
            pub const ACCOUNT_ROOM: usize = Self::ACCOUNT_COUNT + Self::GROUP_ROOM;

            /// The context's account groups as its program's manifest
            /// publishes them. Empty for a context without groups.
            #[doc(hidden)]
            pub const __HOPPER_GROUP_SCHEMA:
                &'static [::hopper::hopper_schema::AccountGroupDescriptor] =
                &[#(#group_schema_items),*];

            /// Whether a `Rest<..>` or `InTurn<..>` field takes every
            /// account after the context's own, which leaves a handler no
            /// remaining accounts.
            #[doc(hidden)]
            pub const __HOPPER_GROUPS_TAKE_THE_REST: bool = #groups_take_the_rest;
            #[doc(hidden)]
            pub const __HOPPER_OWNER_WORDS: bool = false #(|| #owner_hashes)*;
            #[doc(hidden)]
            pub const __HOPPER_LEAF_BIND: bool = #leaf_bind;
            #[doc(hidden)]
            pub const __HOPPER_SINGLE_CREATE: bool = #single_create;
            #[doc(hidden)]
            pub const __HOPPER_PLAIN_CREATE: bool = #plain_create;
            #[doc(hidden)]
            pub const __HOPPER_HELD_CREATES: usize = #held_creates;
            pub const RECEIPT_EXPECTED: bool = #receipt_expected;
            pub const MUTABLE_ACCOUNT_COUNT: usize = #mutable_account_count;

            #cpi_slot_spec_items

            #alias_role_summary
            #cross_alias_validator
            #layout_table

            /// Touch-map support: whether this context opts into
            /// self-describing transactions (`#[hopper::context(emit_touch_map)]`).
            ///
            /// `true` only when the author opted in. The generated
            /// dispatcher reads this const on the handler's **Ok** path
            /// and, only then, calls `Context::finish_with_touch_map()`,
            /// so the touch-map `sol_log_data` record is emitted
            /// exclusively on success, never on an `Err`/rolled-back
            /// instruction. `false` (the default) makes the dispatcher's
            /// `const`-guarded call dead-code-eliminate to zero
            /// instructions, so a context that did not opt in pays
            /// nothing.
            pub const EMIT_TOUCH_MAP: bool = #emit_touch_map_flag;

            /// Whether this context opts into self-CPI events
            /// (`#[hopper::context(event_cpi)]`).
            ///
            /// `true` only when the author opted in: the two trailing
            /// event accounts are then auto-appended (they are the last
            /// two of [`ACCOUNT_COUNT`](Self::ACCOUNT_COUNT)) and the
            /// bound context exposes `emit_event_cpi(&event)`. The
            /// generated `#[hopper::program]` dispatcher ORs this const
            /// across its typed contexts to decide, at compile time,
            /// whether the reserved `[0xE0, 0x1E]` event-sink arm is
            /// live; `false` everywhere makes that guard dead-code-
            /// eliminate, so programs without the feature pay nothing.
            pub const EVENT_CPI: bool = #event_cpi_flag;

            /// Number of individual validation checks performed.
            pub const VALIDATION_CHECK_COUNT: usize = #check_count;

            /// Human-readable descriptions of every validation check.
            ///
            /// Inspect this constant (or use `hopper compile --emit rust`) to
            /// see exactly what `validate()` enforces. nothing is hidden.
            pub const VALIDATION_CHECKS: &'static [&'static str] = &[
                #(#check_desc_literals),*
            ];

            #schema_support_items

            #[cfg(not(target_os = "solana"))]
            #[doc(hidden)]
            pub fn __hopper_visit_address_recipes(
                emit: &mut ::hopper::hopper_schema::AddressRecipeSink<'_>,
            ) {
                #[allow(unused_imports)]
                use ::hopper::hopper_schema::DefaultAddressRecipes as _;
                let _ = &emit;
                #(#recipe_visitors)*
            }

            /// Every seed of the context whose text does not say its
            /// bytes, a constant of the program or a literal with an
            /// escape, with the bytes. `program_manifest()` writes them
            /// into the instruction rows, so a caller that builds from it
            /// derives the account.
            #[cfg(not(target_os = "solana"))]
            #[doc(hidden)]
            pub fn __hopper_visit_seed_bytes(
                emit: &mut ::hopper::hopper_schema::SeedBytesSink<'_>,
            ) {
                #[allow(unused_imports)]
                use ::hopper::hopper_schema::DefaultSeedBytes as _;
                let _ = &emit;
                #(#seed_bytes_visitors)*
            }

            /// Every account of the context whose address the program
            /// fixes, with the bytes of the address. The manifest export
            /// writes them into the instruction rows, so a client fills
            /// the account in and does not ask for it.
            #[cfg(not(target_os = "solana"))]
            #[doc(hidden)]
            pub fn __hopper_visit_fixed_addresses(
                emit: &mut ::hopper::hopper_schema::FixedAddressSink<'_>,
            ) {
                #[allow(unused_imports)]
                use ::hopper::hopper_schema::DefaultFixedAddresses as _;
                let _ = &emit;
                #(#fixed_visitors)*
            }

            /// Every account of the context's account groups whose address
            /// its group fixes: the group field, the account and the bytes
            /// of the address. The manifest export writes them into the
            /// group rows, so a client fills the account in for every
            /// group it passes.
            #[cfg(not(target_os = "solana"))]
            #[doc(hidden)]
            pub fn __hopper_visit_group_addresses(
                emit: &mut ::hopper::hopper_schema::GroupAddressSink<'_>,
            ) {
                let _ = &emit;
                #(#group_address_visitors)*
            }

            /// Schema metadata for lifecycle role, PDA
            /// seeds, `has_one` edges, `payer`/`space` for init,
            /// `address`/`owner` pins. Client generators and IDL tools
            /// consume it without re-parsing source. The `const`
            /// guarantees it's available at compile time too. For a
            /// context embedding `#[composite]` fields the descriptor
            /// list is compile-time-composed to one entry per FLATTENED
            /// slot (inner contexts spliced verbatim), length-pinned to
            /// `ACCOUNT_COUNT` by a const assert.
            pub const SCHEMA_METADATA: ::hopper::hopper_schema::accounts::ContextDescriptor =
                ::hopper::hopper_schema::accounts::ContextDescriptor {
                    name: #ctx_name_lit,
                    instructions: &[],
                    accounts: #schema_accounts_expr,
                    policies: &[],
                    receipts_expected: #receipt_expected,
                    mutation_classes: &[],
                    strict_writes: #strict_writes_enabled,
                    write_ranges: #write_ranges_const_ident,
                    parametric_write_ranges: #parametric_write_ranges_const_ident,
                    mutation_complete: #mutation_complete,
                    lamport_accounts: #lamport_accounts_const_ident,
                };

            /// Whether this context was compiled with `strict_writes`.
            ///
            /// When `true`, [`WRITE_RANGES`](Self::WRITE_RANGES) is the
            /// complete, runtime-enforced write surface: `bind()` installs
            /// a `WritePolicy` built from the very same const, so any
            /// Context-mediated write outside the set fails at acquisition
            /// time. When `false`, the range set is empty and carries no
            /// authority.
            pub const STRICT_WRITES: bool = #strict_writes_enabled;

            /// Declared byte-range write-set for this context, compiled
            /// from its `mut` / `mut(seg, ...)` / lifecycle declarations.
            ///
            /// This slice, `SCHEMA_METADATA.write_ranges`, and the runtime
            /// `WritePolicy` installed by `bind()` under `strict_writes`
            /// all read the same generated const, so what schedulers and
            /// indexers see published is byte-identical to what the
            /// runtime enforces. Wire it into a manifest
            /// `InstructionDescriptor` as
            /// `write_ranges: MyCtx::WRITE_RANGES` (with
            /// `strict_writes: MyCtx::STRICT_WRITES`), no hand-authored
            /// offsets.
            pub const WRITE_RANGES:
                &'static [::hopper::__runtime::write_policy::WriteRange] =
                #write_ranges_const_ident;

            /// Invocation-parametric rules that narrow array-column entries in
            /// [`WRITE_RANGES`](Self::WRITE_RANGES) to exact selected cells.
            pub const PARAMETRIC_WRITE_RANGES:
                &'static [::hopper::__runtime::write_policy::ParametricWriteRange] =
                #parametric_write_ranges_const_ident;

            #declared_write_ranges_item

            /// Whether this context's declared write set covers **both**
            /// mutation dimensions, data byte ranges AND lamports
            /// `true` only for `strict_writes` plus
            /// `lamports(...)`: `bind()` then installs a lamport gate and
            /// the runtime refuses any lamport mutation or writable CPI
            /// hand-off outside [`LAMPORT_ACCOUNTS`](Self::LAMPORT_ACCOUNTS).
            /// A bare `strict_writes` context leaves lamports ungoverned
            /// and is deliberately NOT mutation-complete. Wire into a
            /// manifest `InstructionDescriptor` as
            /// `mutation_complete: MyCtx::MUTATION_COMPLETE,
            /// lamport_accounts: MyCtx::LAMPORT_ACCOUNTS`.
            pub const MUTATION_COMPLETE: bool = #mutation_complete;

            /// Account indices permitted to have their lamports mutated:
            /// explicit `lamports(...)` names plus the implied lifecycle
            /// set (whole-`mut` accounts, init account + payer, close
            /// account + destination, realloc account + payer, sweep
            /// account + target, and the writable metas of generated
            /// Metaplex helpers: created metadata/edition PDA, payer,
            /// master-edition mint). The same generated const backs the
            /// enforced `WritePolicy` and `SCHEMA_METADATA`, so published
            /// and enforced sets cannot drift. Empty (no authority)
            /// unless [`MUTATION_COMPLETE`](Self::MUTATION_COMPLETE).
            pub const LAMPORT_ACCOUNTS: &'static [u8] = #lamport_accounts_const_ident;

            /// Declared instruction-arg bindings for this context, as
            /// `(name, canonical_type)` pairs in the order given to
            /// `#[instruction(...)]`. Empty when no args were declared.
            ///
            /// Tooling (hopper-sdk, IDL / Codama projectors, client
            /// generators) consumes this slice directly rather than
            /// re-parsing the source. the same contract Anchor's
            /// `#[derive(Accounts)] #[instruction(...)]` exposes, but
            /// backed by real typed Rust bindings so a mismatch is a
            /// compile error, not a runtime surprise.
            pub const CONTEXT_ARGS: &'static [(&'static str, &'static str)] = &[
                #( #context_arg_entries ),*
            ];

            #bind_from

            // ── Per-field validators + top-level validate/bind ───────────
            //
            // Composite-free contexts get a base-parametric `validate_at` /
            // `bind_at` plus zero-cost base-0 forwarders (`validate` /
            // `bind`, or the `_with_args` variants) and the embed hooks
            // `__hopper_gather_bumps_at` / `__hopper_view_at`. A composite
            // CONTAINER stays base-0 and delegates to each inner context at
            // the flattened offset, retaining its bumps during bind. Both
            // shapes share the per-field validators without duplication.
            #validate_bind_fns

            /// Whether this context may be embedded as a `#[composite]`
            /// field of another (see the embeddability rules on
            /// `#[composite]`). Others assert this before nesting, so a
            /// non-embeddable inner is a clean compile-time error.
            #[doc(hidden)]
            pub const __HOPPER_EMBEDDABLE: bool = #embeddable;

            /// Whether a field of this context keeps its account exclusively
            /// borrowed for the whole handler (`StateMut<..>`). `#[receipt]`
            /// asserts this is `false`: its snapshots borrow each mutable
            /// account while the bound context is alive.
            #[doc(hidden)]
            pub const __HOPPER_HOLDS_EXCLUSIVE: bool = #holds_exclusive;

            /// Whether [`close_held`](Self::close_held) has an account to
            /// close. The generated dispatcher tests this constant, so a
            /// context with nothing to close pays for no call.
            pub const CLOSES_HELD: bool = #closes_held;

            /// Close every `StateMut<..>` field declared `close = target`,
            /// moving its lamports to the target.
            ///
            /// A held account stays borrowed for as long as the bound context
            /// is alive, so it cannot be closed from inside the handler. The
            /// generated dispatcher calls this after the handler returned
            /// `Ok`, when the bound context and its holds are gone. Code that
            /// calls `bind()` by hand calls this the same way, after the
            /// bound context is dropped.
            #[inline]
            pub fn close_held(
                ctx: &::hopper::prelude::Context<'_>,
            ) -> ::core::result::Result<(), ::hopper::__runtime::ProgramError> {
                // A context with a held field is never embedded, so its
                // slots start at zero.
                #[allow(dead_code)]
                const __HOPPER_BASE: usize = 0;
                let _ = &ctx;
                #(#held_close_stmts)*
                Ok(())
            }

            #[inline]
            pub fn begin_receipt_scope<const SNAP: usize>(
                ctx: &::hopper::prelude::ScopedContext<'_, '_>,
            ) -> ::core::result::Result<#receipt_scope_name<SNAP>, ::hopper::__runtime::ProgramError> {
                Ok(#receipt_scope_name {
                    #(#receipt_begin_inits),*
                })
            }
        }

        impl<const SNAP: usize> #receipt_scope_name<SNAP> {
            /// Seal and emit every receipt tracked by this scope.
            ///
            /// `failure` carries `(error_code, invariant_idx, stage)` when
            /// a guard or invariant failed during the handler; it is
            /// stamped into every mutable account's receipt so the
            /// off-chain SDK can resolve the failure to a named
            /// invariant via the program's `ErrorRegistry`. Pass `None`
            /// on the success path.
            #[inline]
            #vis fn finish(
                mut self,
                ctx: &::hopper::prelude::ScopedContext<'_, '_>,
                invariants_passed: bool,
                invariants_checked: u16,
                failure: ::core::option::Option<(
                    u32,
                    u8,
                    ::hopper::receipt::FailureStage,
                )>,
            ) -> ::core::result::Result<(), ::hopper::__runtime::ProgramError> {
                #(#receipt_finish_blocks)*
                Ok(())
            }
        }

        impl<'ctx, 'a, const __HOPPER_BASE: usize> #bound_name<'ctx, 'a, __HOPPER_BASE> {
            /// Borrow-scoped access to the underlying raw Hopper context.
            ///
            /// Account references returned through this value are tied to the
            /// borrow of the generated context, not to the raw instruction
            /// lifetime. Use `raw_unchecked()` only when a reviewed escape
            /// from that restriction is required.
            #[inline(always)]
            #vis fn raw(&mut self) -> ::hopper::prelude::ScopedContext<'_, 'a> {
                ::hopper::prelude::ScopedContext::new(self.ctx)
            }

            /// Direct access to the underlying raw Hopper context.
            ///
            /// # Safety
            ///
            /// Returning `&mut Context<'a>` exposes methods whose account
            /// references are parameterized by the raw instruction lifetime.
            /// Callers must not return, store, or otherwise leak those
            /// references beyond the generated context/instruction scope.
            #[inline(always)]
            #vis unsafe fn raw_unchecked(&mut self) -> &mut ::hopper::prelude::Context<'a> {
                self.ctx
            }

            /// Captured PDA bumps for every `seeds = ...` field.
            ///
            /// Returns a reference, not a copy, so the type can grow
            /// fields later without forcing existing call sites to
            /// update. Hand straight to a CPI signer-seeds block:
            ///
            /// ```ignore
            /// let bumps = ctx.bumps();
            /// let signer_seeds: &[&[u8]] = &[
            ///     b"vault",
            ///     authority_key.as_ref(),
            ///     ::core::slice::from_ref(&bumps.vault),
            /// ];
            /// ```
            #[inline(always)]
            #vis fn bumps(&self) -> &#bumps_name {
                &self.bumps
            }

            #[inline(always)]
            #vis fn program_id(&self) -> &::hopper::prelude::Address {
                self.ctx.program_id()
            }

            #[inline(always)]
            #vis fn instruction_data(&self) -> &[u8] {
                self.ctx.instruction_data()
            }

            #[inline(always)]
            #vis fn account(
                &self,
                index: usize,
            ) -> ::core::result::Result<
                &::hopper::prelude::AccountView<'_>,
                ::hopper::__runtime::ProgramError,
            > {
                self.ctx.account(index)
            }

            #[inline(always)]
            #vis fn account_mut(
                &self,
                index: usize,
            ) -> ::core::result::Result<
                &::hopper::prelude::AccountView<'_>,
                ::hopper::__runtime::ProgramError,
            > {
                self.ctx.account_mut(index)
            }

            #[inline(always)]
            #vis fn remaining_accounts(
                &self,
            ) -> ::hopper::hopper_runtime::remaining::RemainingAccounts<'_> {
                self.ctx.remaining_accounts_strict(#remaining_from_expr)
            }

            #[inline(always)]
            #vis fn remaining_accounts_passthrough(
                &self,
            ) -> ::hopper::hopper_runtime::remaining::RemainingAccounts<'_> {
                self.ctx.remaining_accounts_passthrough(#remaining_from_expr)
            }

            #[inline(always)]
            #vis fn remaining_typed(
                &self,
            ) -> ::hopper::hopper_runtime::remaining::RemainingTyped<'_> {
                self.ctx.remaining_accounts_typed(#remaining_from_expr)
            }

            #[inline(always)]
            #vis fn remaining_lazy(
                &self,
            ) -> ::hopper::hopper_runtime::remaining::RemainingLazy<'_> {
                self.ctx.remaining_accounts_lazy(#remaining_from_expr)
            }

            #[inline(always)]
            #vis fn remaining_accounts_raw(&self) -> &[::hopper::prelude::AccountView<'_>] {
                self.ctx.remaining_accounts(#remaining_from_expr)
            }

            #cpi_slot_bound_items

            #gated_transfer_method

            #emit_event_cpi_method

            // --- Composite (nested) context accessors ---
            #(#composite_access_methods)*

            // --- Generated segment accessors ---
            #(#accessors)*
        }

        // Compile-time embeddability guard for each `#[composite]` field:
        // a non-embeddable inner context fails HERE with an actionable
        // message rather than deeper in the generated delegation.
        #(#composite_embeddable_asserts)*
    };

    Ok(expanded)
}

/// Parse `#[account(...)]` attributes from a field.
///
/// Recognizes Hopper's supported surface: `signer`, `mut`, `mut(seg,...)`,
/// `read(seg,...)`, `init`, `zero`, `close = target`, `realloc = expr`,
/// `realloc_payer = field`, `realloc_zero = bool`, `payer = field`,
/// `space = expr`, `seeds = [...]`, `bump` or `bump = stored_byte`,
/// `has_one = field` (repeatable), `owner = expr`, `address = expr`,
/// `constraint = expr` (repeatable).
///
/// After parsing, `validate_account_attr` runs cross-attribute
/// consistency rules (e.g. `init` requires `payer`).
/// After a constraint's value has been parsed, peek for Anchor's
/// `@ CustomError` error-override token and, if present, consume the
/// `@` and parse the trailing error expression.
///
/// Anchor spells a per-constraint error as
/// `has_one = authority @ MyError::WrongAuth`,
/// `constraint = x == y @ MyError::Bad`, `address = k @ MyError::BadAddr`,
/// etc. `@` (`Token![@]`) is never a valid continuation of an
/// expression, so the preceding `Expr`/`Ident` parse always stops exactly
/// before it, leaving `input` positioned on the `@` for this peek.
/// Returns `None` when no `@` follows, so callers keep their existing
/// generic error path byte-for-byte unchanged.
fn parse_opt_at_error(input: ParseStream) -> Result<Option<Expr>> {
    if input.peek(Token![@]) {
        let _at: Token![@] = input.parse()?;
        Ok(Some(input.parse()?))
    } else {
        Ok(None)
    }
}

/// Whether a seed is a constant the compiler can read where the context
/// is declared: a byte string, or a path to a constant by its name.
fn constant_seed(expr: &Expr) -> bool {
    match address_recipes::inner(expr) {
        Expr::Lit(syn::ExprLit {
            lit: syn::Lit::ByteStr(_),
            ..
        }) => true,
        Expr::Path(path) => {
            address_recipes::spelled_as_constant(path, |_| false)
                && path
                    .path
                    .segments
                    .last()
                    .is_some_and(|last| last.ident != "BOUND_SEED")
        }
        _ => false,
    }
}

/// Rewrite once before both the address recipe and the account checks are emitted.
fn manage_first_seed(
    context: &Ident,
    field: &Ident,
    ty: &Type,
    attr: &mut AccountAttr,
) -> Option<TokenStream> {
    if attr.seeds_program.is_some() || attr.owner.is_some() || !attr.owner_any.is_empty() {
        return None;
    }
    let effective = option_inner_type(ty).unwrap_or(ty);
    let layout = match classify_wrapper(effective) {
        Some(WrapperKind::Account { inner, .. }) | Some(WrapperKind::InitAccount { inner }) => {
            inner
        }
        _ => return None,
    };
    let first = attr.seeds.as_mut()?.first_mut()?;
    if !constant_seed(first) {
        return None;
    }
    let layout = with_lifetimes(quote!(#layout), "static");
    let name = format_ident!(
        "__HOPPER_FIRST_SEED_{}_{}",
        context.to_string().to_uppercase(),
        field.to_string().to_uppercase()
    );
    let written = first.clone();
    *first = syn::parse_quote!(#name);
    attr.managed_first = true;
    Some(quote! {
        #[doc(hidden)]
        #[allow(non_upper_case_globals)]
        const #name: &[u8] = {
            if ::hopper::__runtime::layout::managed_first::<#layout>() {
                &::hopper::__runtime::layout::origin_word::<#layout, { (#written).len() + 8 }>(#written)
            } else {
                #written
            }
        };
    })
}

fn parse_account_attr(attrs: &[Attribute]) -> Result<AccountAttr> {
    let mut result = AccountAttr::default();

    for attr in attrs {
        if attr.path().is_ident("signer") {
            result.is_signer = true;
            continue;
        }

        // `#[composite]` bare marker (parallel to `#[signer]`): the field
        // is a nested context. It must be a `Meta::Path` (no argument
        // list); `#[composite(...)]` is rejected so the surface stays
        // exactly the Anchor-adjacent bare form.
        if attr.path().is_ident("composite") {
            if !matches!(attr.meta, syn::Meta::Path(_)) {
                return Err(syn::Error::new_spanned(
                    attr,
                    "`#[composite]` is a bare marker and takes no arguments; \
                     the nested context's own `#[account(...)]` constraints live \
                     on its fields, not on the composite field",
                ));
            }
            result.composite = true;
            continue;
        }

        if !attr.path().is_ident("account") {
            continue;
        }

        attr.parse_nested_meta(|meta| {
            // Handle double-segment paths first (`token::mint`,
            // `mint::authority`, `associated_token::mint`,
            // `seeds::program`). These are Anchor's established
            // vocabulary for SPL-specific constraints; accepting
            // them by the same spelling makes Anchor programs a
            // mechanical port to Hopper rather than a rewrite.
            // Three-segment Token-2022 extension paths:
            // `extensions::transfer_hook::authority = X`, etc.
            if meta.path.segments.len() == 3
                && meta.path.segments[0].ident == "extensions"
            {
                let group = meta.path.segments[1].ident.to_string();
                let field = meta.path.segments[2].ident.to_string();
                return match (group.as_str(), field.as_str()) {
                    ("mint_close_authority", "authority") => {
                        let expr: Expr = meta.value()?.parse()?;
                        result.ext_mint_close_authority = Some(expr);
                        Ok(())
                    }
                    ("permanent_delegate", "delegate") => {
                        let expr: Expr = meta.value()?.parse()?;
                        result.ext_permanent_delegate = Some(expr);
                        Ok(())
                    }
                    ("transfer_hook", "authority") => {
                        let expr: Expr = meta.value()?.parse()?;
                        result.ext_transfer_hook_authority = Some(expr);
                        Ok(())
                    }
                    ("transfer_hook", "program_id") => {
                        let expr: Expr = meta.value()?.parse()?;
                        result.ext_transfer_hook_program = Some(expr);
                        Ok(())
                    }
                    ("confidential_transfer", "mint") => {
                        result.ext_confidential_transfer_mint = true;
                        Ok(())
                    }
                    ("confidential_transfer", "account") => {
                        result.ext_confidential_transfer_account = true;
                        Ok(())
                    }
                    ("scaled_ui_amount", "config") => {
                        result.ext_scaled_ui_amount_config = true;
                        Ok(())
                    }
                    ("metadata_pointer", "authority") => {
                        let expr: Expr = meta.value()?.parse()?;
                        result.ext_metadata_pointer_authority = Some(expr);
                        Ok(())
                    }
                    ("metadata_pointer", "metadata_address") => {
                        let expr: Expr = meta.value()?.parse()?;
                        result.ext_metadata_pointer_address = Some(expr);
                        Ok(())
                    }
                    ("default_account_state", "state") => {
                        let expr: Expr = meta.value()?.parse()?;
                        result.ext_default_account_state = Some(expr);
                        Ok(())
                    }
                    ("interest_bearing", "rate_authority") => {
                        let expr: Expr = meta.value()?.parse()?;
                        result.ext_interest_bearing_authority = Some(expr);
                        Ok(())
                    }
                    ("transfer_fee_config", "authority") => {
                        let expr: Expr = meta.value()?.parse()?;
                        result.ext_transfer_fee_config_authority = Some(expr);
                        Ok(())
                    }
                    ("transfer_fee_config", "withdraw_withheld_authority") => {
                        let expr: Expr = meta.value()?.parse()?;
                        result.ext_transfer_fee_withdraw_authority = Some(expr);
                        Ok(())
                    }
                    _ => Err(meta.error(format!(
                        "unrecognized extension constraint `extensions::{group}::{field}`. \
                         accepted: extensions::{{mint_close_authority,permanent_delegate,transfer_hook,metadata_pointer,default_account_state,interest_bearing,transfer_fee_config}}::*",
                    ))),
                };
            }

            if meta.path.segments.len() == 2 {
                let ns = meta.path.segments[0].ident.to_string();
                let key = meta.path.segments[1].ident.to_string();
                return match (ns.as_str(), key.as_str()) {
                    ("token", "mint") => {
                        let expr: Expr = meta.value()?.parse()?;
                        result.token_mint = Some(expr);
                        result.token_mint_err = parse_opt_at_error(meta.input)?;
                        Ok(())
                    }
                    ("token", "authority") => {
                        let expr: Expr = meta.value()?.parse()?;
                        result.token_authority = Some(expr);
                        result.token_authority_err = parse_opt_at_error(meta.input)?;
                        Ok(())
                    }
                    ("token", "token_program") => {
                        // Anchor-parity lever for Token-2022 routing.
                        // Without this, a `token::mint` / `token::authority`
                        // check validates the *content* of the token
                        // account but not which token program owns it.
                        // Setting `token::token_program = TOKEN_2022_ID`
                        // binds the account to Token-2022 so a legacy
                        // Token account pasted into the same slot is
                        // rejected before any byte-level check runs.
                        let expr: Expr = meta.value()?.parse()?;
                        result.token_token_program = Some(expr);
                        Ok(())
                    }
                    ("mint", "authority") => {
                        let expr: Expr = meta.value()?.parse()?;
                        result.mint_authority = Some(expr);
                        Ok(())
                    }
                    ("mint", "decimals") => {
                        let expr: Expr = meta.value()?.parse()?;
                        result.mint_decimals = Some(expr);
                        Ok(())
                    }
                    ("mint", "freeze_authority") => {
                        let expr: Expr = meta.value()?.parse()?;
                        result.mint_freeze_authority = Some(expr);
                        Ok(())
                    }
                    ("mint", "token_program") => {
                        // Mint-axis twin of `token::token_program`. Lets
                        // a program assert that a Mint account is owned
                        // by Token-2022 (or any specific program) before
                        // trusting its layout bytes.
                        let expr: Expr = meta.value()?.parse()?;
                        result.mint_token_program = Some(expr);
                        Ok(())
                    }
                    ("associated_token", "mint") => {
                        let expr: Expr = meta.value()?.parse()?;
                        result.associated_token_mint = Some(expr);
                        Ok(())
                    }
                    ("associated_token", "authority") => {
                        let expr: Expr = meta.value()?.parse()?;
                        result.associated_token_authority = Some(expr);
                        Ok(())
                    }
                    ("associated_token", "token_program") => {
                        let expr: Expr = meta.value()?.parse()?;
                        result.associated_token_token_program = Some(expr);
                        Ok(())
                    }
                    ("metadata", "name") => {
                        let expr: Expr = meta.value()?.parse()?;
                        result.metadata_name = Some(expr);
                        result.is_mut = true;
                        Ok(())
                    }
                    ("metadata", "symbol") => {
                        let expr: Expr = meta.value()?.parse()?;
                        result.metadata_symbol = Some(expr);
                        result.is_mut = true;
                        Ok(())
                    }
                    ("metadata", "uri") => {
                        let expr: Expr = meta.value()?.parse()?;
                        result.metadata_uri = Some(expr);
                        result.is_mut = true;
                        Ok(())
                    }
                    ("metadata", "seller_fee_basis_points") => {
                        let expr: Expr = meta.value()?.parse()?;
                        result.metadata_seller_fee_basis_points = Some(expr);
                        result.is_mut = true;
                        Ok(())
                    }
                    ("metadata", "is_mutable") => {
                        let expr: Expr = meta.value()?.parse()?;
                        result.metadata_is_mutable = Some(expr);
                        result.is_mut = true;
                        Ok(())
                    }
                    ("metadata", "mint") => {
                        let ident: Ident = meta.value()?.parse()?;
                        result.metadata_mint = Some(ident);
                        result.is_mut = true;
                        Ok(())
                    }
                    ("metadata", "mint_authority") => {
                        let ident: Ident = meta.value()?.parse()?;
                        result.metadata_mint_authority = Some(ident);
                        result.is_mut = true;
                        Ok(())
                    }
                    ("metadata", "payer") => {
                        let ident: Ident = meta.value()?.parse()?;
                        result.metadata_payer = Some(ident);
                        result.is_mut = true;
                        Ok(())
                    }
                    ("metadata", "update_authority") => {
                        let ident: Ident = meta.value()?.parse()?;
                        result.metadata_update_authority = Some(ident);
                        result.is_mut = true;
                        Ok(())
                    }
                    ("metadata", "system_program") => {
                        let ident: Ident = meta.value()?.parse()?;
                        result.metadata_system_program = Some(ident);
                        result.is_mut = true;
                        Ok(())
                    }
                    ("metadata", "rent") => {
                        let ident: Ident = meta.value()?.parse()?;
                        result.metadata_rent = Some(ident);
                        result.is_mut = true;
                        Ok(())
                    }
                    ("master_edition", "max_supply") => {
                        let expr: Expr = meta.value()?.parse()?;
                        result.master_edition_max_supply = Some(expr);
                        result.is_mut = true;
                        Ok(())
                    }
                    ("master_edition", "mint") => {
                        let ident: Ident = meta.value()?.parse()?;
                        result.master_edition_mint = Some(ident);
                        result.is_mut = true;
                        Ok(())
                    }
                    ("master_edition", "metadata") => {
                        let ident: Ident = meta.value()?.parse()?;
                        result.master_edition_metadata = Some(ident);
                        result.is_mut = true;
                        Ok(())
                    }
                    ("master_edition", "update_authority") => {
                        let ident: Ident = meta.value()?.parse()?;
                        result.master_edition_update_authority = Some(ident);
                        result.is_mut = true;
                        Ok(())
                    }
                    ("master_edition", "mint_authority") => {
                        let ident: Ident = meta.value()?.parse()?;
                        result.master_edition_mint_authority = Some(ident);
                        result.is_mut = true;
                        Ok(())
                    }
                    ("master_edition", "payer") => {
                        let ident: Ident = meta.value()?.parse()?;
                        result.master_edition_payer = Some(ident);
                        result.is_mut = true;
                        Ok(())
                    }
                    ("master_edition", "token_program") => {
                        let ident: Ident = meta.value()?.parse()?;
                        result.master_edition_token_program = Some(ident);
                        result.is_mut = true;
                        Ok(())
                    }
                    ("master_edition", "system_program") => {
                        let ident: Ident = meta.value()?.parse()?;
                        result.master_edition_system_program = Some(ident);
                        result.is_mut = true;
                        Ok(())
                    }
                    ("master_edition", "rent") => {
                        let ident: Ident = meta.value()?.parse()?;
                        result.master_edition_rent = Some(ident);
                        result.is_mut = true;
                        Ok(())
                    }
                    ("seeds", "program") => {
                        let expr: Expr = meta.value()?.parse()?;
                        result.seeds_program = Some(expr);
                        Ok(())
                    }
                    ("seeds", "stored") => {
                        if meta.input.peek(Token![=]) {
                            return Err(meta.error(
                                "`seeds::stored` takes no value: list the seeds in `seeds = [..]`",
                            ));
                        }
                        result.stored_seeds = true;
                        Ok(())
                    }
                    // Anchor colon spelling `realloc::payer = p`. Pure
                    // alias of the underscore `realloc_payer = p` field;
                    // both spellings resolve to the same slot so an Anchor
                    // program ports mechanically without a rewrite.
                    ("realloc", "payer") => {
                        let ident: Ident = meta.value()?.parse()?;
                        result.realloc_payer = Some(ident);
                        Ok(())
                    }
                    // Anchor colon spelling `realloc::zero = true`. Alias
                    // of the underscore `realloc_zero`; accepts the bare
                    // form (meaning true) exactly like its sibling.
                    ("realloc", "zero") => {
                        if meta.input.peek(Token![=]) {
                            let lit: syn::LitBool = meta.value()?.parse()?;
                            result.realloc_zero = lit.value;
                        } else {
                            result.realloc_zero = true;
                        }
                        Ok(())
                    }
                    // Token-2022 extension constraints. Three-segment
                    // paths (extensions::foo::bar) are routed via the
                    // fall-through below; two-segment `extensions::foo`
                    // flags (non_transferable, immutable_owner) hit here.
                    ("extensions", "non_transferable") => {
                        result.ext_non_transferable = true;
                        Ok(())
                    }
                    ("extensions", "immutable_owner") => {
                        result.ext_immutable_owner = true;
                        Ok(())
                    }
                    ("extensions", "cpi_guard") => {
                        result.ext_cpi_guard = true;
                        Ok(())
                    }
                    ("extensions", "confidential_transfer_mint") => {
                        result.ext_confidential_transfer_mint = true;
                        Ok(())
                    }
                    ("extensions", "confidential_transfer_account") => {
                        result.ext_confidential_transfer_account = true;
                        Ok(())
                    }
                    ("extensions", "scaled_ui_amount_config") => {
                        result.ext_scaled_ui_amount_config = true;
                        Ok(())
                    }
                    _ => Err(meta.error(format!(
                        "unrecognized nested account attribute `{ns}::{key}`. \
                         accepted namespaces: token::{{mint,authority,token_program}}, \
                         mint::{{authority,decimals,freeze_authority,token_program}}, \
                         associated_token::{{mint,authority,token_program}}, \
                         metadata::{{name,symbol,uri,seller_fee_basis_points,is_mutable,mint,mint_authority,payer,update_authority,system_program,rent}}, \
                         master_edition::{{max_supply,mint,metadata,update_authority,mint_authority,payer,token_program,system_program,rent}}, \
                         seeds::{{program}}, realloc::{{payer,zero}}",
                    ))),
                };
            }

            let ident = meta.path.get_ident().cloned();
            let name = ident.as_ref().map(|i| i.to_string()).unwrap_or_default();

            match name.as_str() {
                "signer" => {
                    result.is_signer = true;
                    Ok(())
                }
                "mut" => {
                    // `mut(field1, field2)` or bare `mut`
                    if meta.input.peek(syn::token::Paren) {
                        let content;
                        syn::parenthesized!(content in meta.input);
                        let segments: Punctuated<Ident, Comma> =
                            content.parse_terminated(Ident::parse, Token![,])?;
                        for seg in segments {
                            result.mut_segments.push(seg.to_string());
                        }
                    } else {
                        result.is_mut = true;
                    }
                    Ok(())
                }
                "read" => {
                    if meta.input.peek(syn::token::Paren) {
                        let content;
                        syn::parenthesized!(content in meta.input);
                        let segments: Punctuated<Ident, Comma> =
                            content.parse_terminated(Ident::parse, Token![,])?;
                        for seg in segments {
                            result.read_segments.push(seg.to_string());
                        }
                    }
                    Ok(())
                }
                "tail" => {
                    // `tail(seq_field)`, declare a growable `Seq<T>` tail
                    // as writable via an open-ended `tail_from` range. Marks
                    // the field writable (like `mut(seg)`); pair with
                    // `realloc` to grow it.
                    if meta.input.peek(syn::token::Paren) {
                        let content;
                        syn::parenthesized!(content in meta.input);
                        let segments: Punctuated<Ident, Comma> =
                            content.parse_terminated(Ident::parse, Token![,])?;
                        for seg in segments {
                            result.tail_segments.push(seg.to_string());
                        }
                    } else {
                        return Err(meta.error(
                            "`tail` requires a named tail segment, for example `tail(members)`",
                        ));
                    }
                    Ok(())
                }
                "cells" => {
                    // `cells(slot; statuses, claimants)` declares the same
                    // static columns as `mut(statuses, claimants)`, then
                    // narrows each column to the cell selected by the named
                    // `#[instruction(...)]` argument for this invocation.
                    if !meta.input.peek(syn::token::Paren) {
                        return Err(meta.error(
                            "`cells` requires `cells(selector; field, ...)`",
                        ));
                    }
                    let content;
                    syn::parenthesized!(content in meta.input);
                    let selector: Ident = content.parse()?;
                    let _: Token![;] = content.parse().map_err(|_| {
                        syn::Error::new(
                            content.span(),
                            "expected `;` after the cells selector",
                        )
                    })?;
                    let segments: Punctuated<Ident, Comma> =
                        content.parse_terminated(Ident::parse, Token![,])?;
                    if segments.is_empty() {
                        return Err(syn::Error::new(
                            content.span(),
                            "cells requires at least one array field",
                        ));
                    }
                    let mut names = Vec::with_capacity(segments.len());
                    for segment in segments {
                        let name = segment.to_string();
                        if !result.mut_segments.iter().any(|existing| existing == &name) {
                            result.mut_segments.push(name.clone());
                        }
                        names.push(name);
                    }
                    result.cell_groups.push(CellGroup {
                        selector,
                        segments: names,
                    });
                    Ok(())
                }
                "init" => {
                    result.init = true;
                    // `init` implies `mut`. the lifecycle helper must
                    // mutate the account. Callers don't need to write
                    // `init, mut` twice.
                    result.is_mut = true;
                    Ok(())
                }
                "init_if_needed" => {
                    // Anchor-parity. Like `init` but the lifecycle
                    // helper skips the CreateAccount CPI when the
                    // account already has non-zero data. Same
                    // implication: `mut` is required. Doesn't imply
                    // `init` because the two flags emit different
                    // lifecycle-helper bodies.
                    result.init_if_needed = true;
                    result.is_mut = true;
                    Ok(())
                }
                "auto" | "auto_lifecycle" => {
                    result.auto_lifecycle = true;
                    Ok(())
                }
                "manual" | "manual_lifecycle" => {
                    result.manual_init = true;
                    Ok(())
                }
                "zero" => {
                    result.zero = true;
                    Ok(())
                }
                "skip_rules" => {
                    // The layout's `#[check]` rules are not checked for
                    // this field (a repair instruction, for example).
                    result.skip_rules = true;
                    Ok(())
                }
                "epoch_migrate" => {
                    result.epoch_migrate = true;
                    Ok(())
                }
                "close" => {
                    let target: Ident = meta.value()?.parse()?;
                    result.close = Some(target);
                    // `close` implies `mut`. lamports are drained.
                    result.is_mut = true;
                    Ok(())
                }
                "realloc" => {
                    let expr: Expr = meta.value()?.parse()?;
                    result.realloc = Some(expr);
                    result.is_mut = true;
                    Ok(())
                }
                "realloc_payer" => {
                    let ident: Ident = meta.value()?.parse()?;
                    result.realloc_payer = Some(ident);
                    Ok(())
                }
                "realloc_zero" => {
                    // Accept both `realloc_zero = true/false` and bare
                    // `realloc_zero` (meaning true, matching Anchor).
                    if meta.input.peek(Token![=]) {
                        let lit: syn::LitBool = meta.value()?.parse()?;
                        result.realloc_zero = lit.value;
                    } else {
                        result.realloc_zero = true;
                    }
                    Ok(())
                }
                "payer" => {
                    let ident: Ident = meta.value()?.parse()?;
                    result.payer = Some(ident);
                    Ok(())
                }
                "rent" => {
                    let expr: Expr = meta.value()?.parse()?;
                    result.quoted_rent = Some(expr);
                    Ok(())
                }
                "space" => {
                    let expr: Expr = meta.value()?.parse()?;
                    result.space = Some(expr);
                    Ok(())
                }
                "seed_pair" => {
                    if result.seed_pair.is_some(){return Err(meta.error("duplicate seed_pair"));}
                    result.seed_pair = Some(meta.value()?.parse()?);
                    Ok(())
                }
                "seeds" => {
                    // `seeds = [a, b, c]`
                    let content;
                    // meta.value()? consumes the `=`; then an array literal.
                    let _eq = meta.value()?;
                    syn::bracketed!(content in _eq);
                    let items: Punctuated<Expr, Comma> =
                        content.parse_terminated(Expr::parse, Token![,])?;
                    result.seeds = Some(items.into_iter().collect());
                    Ok(())
                }
                "indexed_page" => {
                    let args;
                    syn::parenthesized!(args in meta.input);
                    let namespace = args.parse::<Ident>()?;
                    args.parse::<Token![,]>()?;
                    let id = args.parse::<Ident>()?;
                    if !args.is_empty() || result.indexed_page.replace((namespace, id)).is_some() {
                        return Err(meta.error("expected one indexed_page(namespace_account, id_argument)"));
                    }
                    Ok(())
                }
                "seeds_fn" => {
                    // `seeds_fn = Type::seeds(&arg1, &arg2)`
                    // One expression evaluating to a slice-of-byte-slices
                    // (or anything that coerces to `&[&[u8]]`). The
                    // type author owns the seed layout; every context
                    // reuses it.
                    let expr: Expr = meta.value()?.parse()?;
                    result.seeds_fn = Some(expr);
                    Ok(())
                }
                "bump" => {
                    // `bump` (inferred), `bump = stored` (read the byte
                    // from this account's `#[bump]`-marked field), or
                    // `bump = stored_expr` (caller-supplied byte).
                    if meta.input.peek(Token![=]) {
                        let expr: Expr = meta.value()?.parse()?;
                        let is_bare_stored = matches!(
                            &expr,
                            Expr::Path(p)
                                if p.qself.is_none()
                                    && p.attrs.is_empty()
                                    && p.path.is_ident("stored")
                        );
                        result.bump = Some(if is_bare_stored {
                            BumpSpec::StoredField
                        } else {
                            BumpSpec::Stored(expr)
                        });
                    } else {
                        result.bump = Some(BumpSpec::Inferred);
                    }
                    Ok(())
                }
                "has_one" => {
                    let ident: Ident = meta.value()?.parse()?;
                    result.has_one.push(ident);
                    // Anchor `has_one = field @ Err`: capture the optional
                    // per-constraint error, kept parallel to `has_one`.
                    result.has_one_errs.push(parse_opt_at_error(meta.input)?);
                    Ok(())
                }
                "dup" => {
                    let ident: Ident = meta.value()?.parse()?;
                    if result.dup.is_some() {
                        return Err(meta.error("`dup` may only be set once per field"));
                    }
                    result.dup = Some(ident);
                    Ok(())
                }
                "sweep" => {
                    let ident: Ident = meta.value()?.parse()?;
                    if result.sweep.is_some() {
                        return Err(meta.error("`sweep` may only be set once per field"));
                    }
                    result.sweep = Some(ident);
                    // `sweep` drains this account's lamports, which the SVM
                    // only permits on writable accounts, the documented
                    // "implies `mut`" contract, enforced.
                    result.is_mut = true;
                    Ok(())
                }
                "migrate" => {
                    // `migrate(from = OldLayout, with = path::to::transform)`,
                    // optionally `resize = grow|fit, payer = <field>` to let
                    // bind's crank resize the allocation to fit the New shape
                    // (rent top-up from / freed-rent-delta refund to `payer`).
                    // Every malformed spelling names the expected shape so the
                    // fix is copy-pasteable.
                    const MIGRATE_SHAPE: &str =
                        "expected `migrate(from = OldLayout, with = path::to::transform)` \
                         (optionally `, resize = grow|fit, payer = <payer_field>`)";
                    if result.migrate.is_some() {
                        return Err(meta.error("`migrate(...)` may only be set once per field"));
                    }
                    if !meta.input.peek(syn::token::Paren) {
                        return Err(meta.error(format!(
                            "malformed `migrate` attribute: {MIGRATE_SHAPE}"
                        )));
                    }
                    let content;
                    syn::parenthesized!(content in meta.input);
                    let mut from_ty: Option<Type> = None;
                    let mut with_path: Option<syn::Path> = None;
                    let mut resize_fit: Option<bool> = None;
                    let mut resize_payer: Option<Ident> = None;
                    while !content.is_empty() {
                        let key: Ident = content.parse()?;
                        let _: Token![=] = content.parse()?;
                        match key.to_string().as_str() {
                            "from" => {
                                if from_ty.is_some() {
                                    return Err(syn::Error::new_spanned(
                                        key,
                                        format!("`migrate(...)` sets `from` twice: {MIGRATE_SHAPE}"),
                                    ));
                                }
                                from_ty = Some(content.parse()?);
                            }
                            "with" => {
                                if with_path.is_some() {
                                    return Err(syn::Error::new_spanned(
                                        key,
                                        format!("`migrate(...)` sets `with` twice: {MIGRATE_SHAPE}"),
                                    ));
                                }
                                with_path = Some(content.parse()?);
                            }
                            "resize" => {
                                if resize_fit.is_some() {
                                    return Err(syn::Error::new_spanned(
                                        key,
                                        format!("`migrate(...)` sets `resize` twice: {MIGRATE_SHAPE}"),
                                    ));
                                }
                                let mode: Ident = content.parse()?;
                                resize_fit = Some(match mode.to_string().as_str() {
                                    "grow" => false,
                                    // `fit` = grow + shrink-to-fit. The shrink
                                    // refunds ONLY the freed rent delta; NEVER
                                    // use it on a layout with a dynamic tail
                                    // (the tail lives past `required_len` and
                                    // would be truncated).
                                    "fit" => true,
                                    other => {
                                        return Err(syn::Error::new_spanned(
                                            mode,
                                            format!(
                                                "unknown `resize` mode `{other}`, expected \
                                                 `grow` (grow-only) or `fit` (grow + \
                                                 shrink-to-fit; unsafe for dynamic-tail \
                                                 layouts): {MIGRATE_SHAPE}"
                                            ),
                                        ));
                                    }
                                });
                            }
                            "payer" => {
                                if resize_payer.is_some() {
                                    return Err(syn::Error::new_spanned(
                                        key,
                                        format!("`migrate(...)` sets `payer` twice: {MIGRATE_SHAPE}"),
                                    ));
                                }
                                resize_payer = Some(content.parse()?);
                            }
                            other => {
                                return Err(syn::Error::new_spanned(
                                    key,
                                    format!("unknown `migrate` key `{other}`: {MIGRATE_SHAPE}"),
                                ));
                            }
                        }
                        if content.peek(Token![,]) {
                            let _: Token![,] = content.parse()?;
                        }
                    }
                    let Some(from_ty) = from_ty else {
                        return Err(meta.error(format!(
                            "`migrate(...)` is missing `from = OldLayout`: {MIGRATE_SHAPE}"
                        )));
                    };
                    let Some(with_path) = with_path else {
                        return Err(meta.error(format!(
                            "`migrate(...)` is missing `with = path::to::transform`: {MIGRATE_SHAPE}"
                        )));
                    };
                    // `resize` and `payer` come as a pair: a resize with no
                    // funding source cannot top up rent, and a payer with
                    // nothing to pay for is a typo.
                    match (&resize_fit, &resize_payer) {
                        (Some(_), None) => {
                            return Err(meta.error(format!(
                                "`migrate(resize = ...)` requires `payer = <payer_field>` \
                                 (the rent top-up / refund counterparty): {MIGRATE_SHAPE}"
                            )));
                        }
                        (None, Some(_)) => {
                            return Err(meta.error(format!(
                                "`migrate(payer = ...)` without `resize = grow|fit` has no \
                                 effect: {MIGRATE_SHAPE}"
                            )));
                        }
                        _ => {}
                    }
                    result.migrate = Some((from_ty, with_path));
                    result.migrate_resize_fit = resize_fit;
                    result.migrate_resize_payer = resize_payer;
                    Ok(())
                }
                "owner" => {
                    let expr: Expr = meta.value()?.parse()?;
                    result.owner = Some(expr);
                    result.owner_err = parse_opt_at_error(meta.input)?;
                    Ok(())
                }
                "owner_any" => {
                    let array: syn::ExprArray = meta.value()?.parse()?;
                    if array.elems.is_empty() {
                        return Err(meta.error(
                            "owner_any requires at least one program id, e.g. owner_any = [token::ID, token_2022::ID]",
                        ));
                    }
                    result.owner_any = array.elems.into_iter().collect();
                    Ok(())
                }
                "address" => {
                    let expr: Expr = meta.value()?.parse()?;
                    result.address = Some(expr);
                    result.address_err = parse_opt_at_error(meta.input)?;
                    Ok(())
                }
                "constraint" => {
                    let expr: Expr = meta.value()?.parse()?;
                    result.constraint.push(expr);
                    // Anchor `constraint = expr @ Err`: capture the optional
                    // per-guard error, kept parallel to `constraint`.
                    result
                        .constraint_errs
                        .push(parse_opt_at_error(meta.input)?);
                    Ok(())
                }
                "executable" => {
                    result.executable = true;
                    Ok(())
                }
                "rent_exempt" => {
                    // `rent_exempt = enforce` or `rent_exempt = skip`.
                    // Accept both as plain idents (the canonical Anchor
                    // spelling). Anything else is rejected so typos
                    // don't silently degrade to a no-op.
                    let policy: Ident = meta.value()?.parse()?;
                    match policy.to_string().as_str() {
                        "enforce" => result.rent_exempt = Some(RentExemptPolicy::Enforce),
                        "skip" => result.rent_exempt = Some(RentExemptPolicy::Skip),
                        other => {
                            return Err(meta.error(format!(
                                "rent_exempt must be `enforce` or `skip`, got `{}`",
                                other
                            )));
                        }
                    }
                    Ok(())
                }
                _ => Err(meta.error(format!("unrecognized account attribute `{}`", name))),
            }
        })?;
    }

    Ok(result)
}

/// Post-parse consistency checks. Emits spanned errors for declarations
/// that are syntactically valid but semantically incoherent (e.g. `init`
/// without `payer`). Each violation here corresponds to one entry in
/// the trybuild suite.
/// The runtime's limit on one seed (`MAX_SEED_LEN`).
const MAX_SEED_LEN: usize = 32;
/// The runtime's limit on the seeds of one address, the bump included
/// (`MAX_SEEDS`).
const MAX_SEEDS: usize = 16;

/// Only the absolute Hopper address macro is a recognized address literal.
fn hopper_address_literal(expr: &Expr) -> bool {
    match expr {
        Expr::Macro(m) => {
            let path = &m.mac.path;
            path.leading_colon.is_some()
                && path.segments.len() == 2
                && path.segments[0].ident == "hopper"
                && path.segments[1].ident == "address"
                && m.mac.parse_body::<syn::LitStr>().is_ok()
        }
        _ => false,
    }
}

/// An address established by a field validator, independent of instruction
/// data and account state. Do not infer the value of arbitrary Rust paths or
/// user functions. A fixed canonical PDA uses the very same expression its
/// validator emits.
fn fixed_role_address(field: &ContextField) -> Option<TokenStream> {
    if let Some(address) = &field.attr.address {
        if hopper_address_literal(address) {
            return Some(quote! { #address });
        }
    }
    if !matches!(field.attr.bump, Some(BumpSpec::Inferred)) {
        return None;
    }
    let pda = static_pda_expression(
        field.attr.seeds.as_ref()?,
        field.attr.seeds_program.as_ref(),
    )?;
    Some(quote! { (#pda).0 })
}

/// Evaluate the actual address values in Rust's const evaluator, not the
/// spelling of their seed lists. Distinct seed lists need not hash to
/// distinct addresses. When the addresses differ, no alias check is emitted
/// in the executable; each field still has to pass its address validator.
fn const_address_equality(left: &TokenStream, right: &TokenStream) -> TokenStream {
    quote! {
        const {
            let left = (#left).to_bytes();
            let right = (#right).to_bytes();
            let mut equal = true;
            let mut i = 0;
            while i < 32 {
                if left[i] != right[i] {
                    equal = false;
                    break;
                }
                i += 1;
            }
            equal
        }
    }
}

/// Specialize only expressions that explicitly select a constant program and
/// literal byte seeds. An omitted program still means the executing program,
/// including when the same context is used by a host harness with another ID.
/// Keep arbitrary seed and program expressions on the runtime path.
fn static_pda_expression(seeds: &[Expr], program: Option<&Expr>) -> Option<TokenStream> {
    let program = program?;
    let constant_program = matches!(program, Expr::Const(_)) || hopper_address_literal(program);
    if !constant_program
        || !seeds
            .iter()
            .all(|seed| matches!(seed, Expr::Lit(lit) if matches!(&lit.lit, syn::Lit::ByteStr(_))))
    {
        return None;
    }
    // Rust evaluates the original program expression, not an approximation
    // of its value inferred from tokens. Both the canonical address and its
    // bump are constants; the runtime only has to compare the account key.
    Some(quote! {
        const {
            ::hopper::pda::find_program_address_const(&[#(#seeds),*], &(#program))
        }
    })
}

/// The byte length of a seed expression when the expression alone decides
/// it: a byte-string or string literal, a byte literal array, a repeat
/// with a literal count, and any of those behind `&`, parentheses,
/// `.as_bytes()`, `.as_ref()`, `.as_slice()`, or a full-range index.
/// Anything else (a field, a call, a constant) is `None`: its length is
/// known only to the compiler or the runtime.
fn literal_seed_len(expr: &Expr) -> Option<usize> {
    match expr {
        Expr::Lit(lit) => match &lit.lit {
            syn::Lit::ByteStr(bytes) => Some(bytes.value().len()),
            syn::Lit::Str(text) => Some(text.value().len()),
            _ => None,
        },
        Expr::Reference(reference) => literal_seed_len(&reference.expr),
        Expr::Paren(paren) => literal_seed_len(&paren.expr),
        Expr::Group(group) => literal_seed_len(&group.expr),
        Expr::Array(array) => Some(array.elems.len()),
        Expr::Repeat(repeat) => match repeat.len.as_ref() {
            Expr::Lit(lit) => match &lit.lit {
                syn::Lit::Int(count) => count.base10_parse::<usize>().ok(),
                _ => None,
            },
            _ => None,
        },
        Expr::MethodCall(call)
            if call.args.is_empty()
                && (call.method == "as_bytes"
                    || call.method == "as_ref"
                    || call.method == "as_slice") =>
        {
            literal_seed_len(&call.receiver)
        }
        Expr::Index(index) => match index.index.as_ref() {
            Expr::Range(range) if range.start.is_none() && range.end.is_none() => {
                literal_seed_len(&index.expr)
            }
            _ => None,
        },
        _ => None,
    }
}

/// Refuse a seed list the runtime can never accept: a seed longer than 32
/// bytes, or more seeds than fit next to the bump. Both fail every
/// derivation with `MaxSeedLengthExceeded`, so the program would build,
/// deploy, and refuse every call; the error belongs at the seed.
fn check_seed_list(field_name: &Ident, seeds: &[Expr]) -> Result<()> {
    if seeds.len() + 1 > MAX_SEEDS {
        return Err(syn::Error::new_spanned(
            field_name,
            format!(
                "`{}` declares {} seeds; with the bump that is {} and an address takes at most \
                 {}. Hash the extra parts into one 32-byte seed \
                 (`hopper::hash::sha256`) and pass the digest.",
                field_name,
                seeds.len(),
                seeds.len() + 1,
                MAX_SEEDS
            ),
        ));
    }
    for seed in seeds {
        if let Some(len) = literal_seed_len(seed) {
            if len > MAX_SEED_LEN {
                return Err(syn::Error::new_spanned(
                    seed,
                    format!(
                        "this seed is {} bytes and a seed takes at most {}; every derivation \
                         with it fails with `MaxSeedLengthExceeded`. Shorten the literal, or \
                         hash it and pass the 32-byte digest.",
                        len, MAX_SEED_LEN
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// What an `init` or `init_if_needed` field creates when the account
/// belongs to a token program and not to this one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TokenCreation {
    /// `token::mint` and `token::authority`: a token account.
    Account,
    /// `mint::decimals` and `mint::authority`: a mint.
    Mint,
    /// `associated_token::mint` and `associated_token::authority`.
    Associated,
}

impl TokenCreation {
    fn noun(self) -> &'static str {
        match self {
            Self::Account => "token account",
            Self::Mint => "mint",
            Self::Associated => "associated token account",
        }
    }
}

fn names_token_family(attr: &AccountAttr) -> bool {
    attr.token_mint.is_some()
        || attr.token_authority.is_some()
        || attr.token_token_program.is_some()
}

fn names_mint_family(attr: &AccountAttr) -> bool {
    attr.mint_decimals.is_some()
        || attr.mint_authority.is_some()
        || attr.mint_freeze_authority.is_some()
        || attr.mint_token_program.is_some()
}

fn names_associated_family(attr: &AccountAttr) -> bool {
    attr.associated_token_mint.is_some() || attr.associated_token_authority.is_some()
}

/// The token-program account a creation field makes, if it makes one.
fn token_creation(attr: &AccountAttr) -> Option<TokenCreation> {
    if !(attr.init || attr.init_if_needed) {
        return None;
    }
    if names_associated_family(attr) {
        Some(TokenCreation::Associated)
    } else if names_token_family(attr) {
        Some(TokenCreation::Account)
    } else if names_mint_family(attr) {
        Some(TokenCreation::Mint)
    } else {
        None
    }
}

/// The Token-2022 extension constraints a field declares, as written after
/// `extensions::`.
fn declared_extensions(attr: &AccountAttr) -> Vec<&'static str> {
    [
        (attr.ext_non_transferable, "non_transferable"),
        (attr.ext_immutable_owner, "immutable_owner"),
        (attr.ext_cpi_guard, "cpi_guard"),
        (
            attr.ext_confidential_transfer_mint,
            "confidential_transfer_mint",
        ),
        (
            attr.ext_confidential_transfer_account,
            "confidential_transfer_account",
        ),
        (attr.ext_scaled_ui_amount_config, "scaled_ui_amount_config"),
        (
            attr.ext_mint_close_authority.is_some(),
            "mint_close_authority::authority",
        ),
        (
            attr.ext_permanent_delegate.is_some(),
            "permanent_delegate::delegate",
        ),
        (
            attr.ext_transfer_hook_authority.is_some(),
            "transfer_hook::authority",
        ),
        (
            attr.ext_transfer_hook_program.is_some(),
            "transfer_hook::program_id",
        ),
        (
            attr.ext_metadata_pointer_authority.is_some(),
            "metadata_pointer::authority",
        ),
        (
            attr.ext_metadata_pointer_address.is_some(),
            "metadata_pointer::metadata_address",
        ),
        (
            attr.ext_default_account_state.is_some(),
            "default_account_state::state",
        ),
        (
            attr.ext_interest_bearing_authority.is_some(),
            "interest_bearing::rate_authority",
        ),
        (
            attr.ext_transfer_fee_config_authority.is_some(),
            "transfer_fee_config::authority",
        ),
        (
            attr.ext_transfer_fee_withdraw_authority.is_some(),
            "transfer_fee_config::withdraw_withheld_authority",
        ),
    ]
    .into_iter()
    .filter(|(declared, _)| *declared)
    .map(|(_, name)| name)
    .collect()
}

/// Extension constraints a mint can be created with: the ones whose whole
/// configuration the constraint states.
const CREATABLE_MINT_EXTENSIONS: &[&str] = &[
    "non_transferable",
    "mint_close_authority::authority",
    "permanent_delegate::delegate",
    "transfer_hook::authority",
    "transfer_hook::program_id",
    "metadata_pointer::authority",
    "metadata_pointer::metadata_address",
    "default_account_state::state",
];

/// Rules for a field that creates a token account, a mint or an associated
/// token account, as far as the attribute alone decides them.
fn validate_token_creation(field_name: &Ident, attr: &AccountAttr) -> Result<()> {
    let Some(kind) = token_creation(attr) else {
        return Ok(());
    };
    let kw = if attr.init_if_needed {
        "init_if_needed"
    } else {
        "init"
    };
    let refuse = |message: String| Err(syn::Error::new_spanned(field_name, message));
    let families = [
        names_associated_family(attr),
        names_token_family(attr),
        names_mint_family(attr),
    ];
    if families.iter().filter(|named| **named).count() > 1 {
        return refuse(format!(
            "`{kw}` creates one account, and `{field_name}` mixes `token::`, `mint::` and \
             `associated_token::` constraints. Keep the family that says what is created."
        ));
    }
    if attr.space.is_some() {
        return refuse(format!(
            "`space` does not apply to the {} `{field_name}`: the token program decides its \
             size. Remove `space`.",
            kind.noun()
        ));
    }
    let extensions = declared_extensions(attr);
    match kind {
        TokenCreation::Account => {
            if attr.token_mint.is_none() || attr.token_authority.is_none() {
                return refuse(format!(
                    "`{kw}` on the token account `{field_name}` needs both \
                     `token::mint = <mint field>` and `token::authority = <address>`"
                ));
            }
            if let Some(other) = extensions.iter().find(|name| **name != "immutable_owner") {
                return refuse(format!(
                    "`extensions::{other}` cannot be set up while `{field_name}` is created. \
                     `extensions::immutable_owner` is the one extension `{kw}` creates a token \
                     account with; configure the others in the handler once the account exists."
                ));
            }
        }
        TokenCreation::Mint => {
            if attr.mint_decimals.is_none() || attr.mint_authority.is_none() {
                return refuse(format!(
                    "`{kw}` on the mint `{field_name}` needs both `mint::decimals = <u8>` and \
                     `mint::authority = <address>`"
                ));
            }
            if attr.init_if_needed && attr.seeds.is_none() {
                return refuse(format!(
                    "`init_if_needed` on the mint `{field_name}` needs `seeds`. At an address a \
                     key can sign for, a mint that already exists may have been created by \
                     someone else, who minted supply to themselves and handed the mint \
                     authority over afterwards. Derive the mint's address from seeds, or use \
                     `init`."
                ));
            }
            if let Some(other) = extensions
                .iter()
                .find(|name| !CREATABLE_MINT_EXTENSIONS.contains(*name))
            {
                return refuse(format!(
                    "`extensions::{other}` cannot be created from a constraint, because the \
                     constraint does not state the extension's whole configuration. Build a \
                     `MintPlan` in the handler for `{field_name}`."
                ));
            }
            if !extensions.is_empty() && attr.mint_token_program.is_none() {
                return refuse(format!(
                    "mint extensions exist only under Token-2022: add \
                     `mint::token_program = <the Token-2022 program>` to `{field_name}`"
                ));
            }
        }
        TokenCreation::Associated => {
            if attr.seeds.is_some() {
                return refuse(format!(
                    "the associated token account program derives the address of \
                     `{field_name}`; remove `seeds`"
                ));
            }
            if let Some(first) = extensions.first() {
                return refuse(format!(
                    "the associated token account program decides the extensions of \
                     `{field_name}`; remove `extensions::{first}`"
                ));
            }
        }
    }
    Ok(())
}

fn validate_account_attr(field_name: &Ident, attr: &AccountAttr) -> Result<()> {
    if attr.init && attr.init_if_needed {
        return Err(syn::Error::new_spanned(
            field_name,
            "use either `init` or `init_if_needed`, not both",
        ));
    }
    if attr.owner.is_some() && !attr.owner_any.is_empty() {
        return Err(syn::Error::new_spanned(
            field_name,
            "use either `owner = expr` or `owner_any = [..]`, not both",
        ));
    }
    if attr.init || attr.init_if_needed {
        let kw = if attr.init_if_needed {
            "init_if_needed"
        } else {
            "init"
        };
        if attr.payer.is_none() {
            return Err(syn::Error::new_spanned(
                field_name,
                format!("#[account({})] requires `payer = <field>`", kw),
            ));
        }
        // `space` is optional: without it the layout's `FixedSpace::SPACE`
        // is allocated, and a layout that has no fixed size is refused where
        // that constant is named.
        if attr.seeds.is_some() && attr.bump.is_none() {
            return Err(syn::Error::new_spanned(
                field_name,
                format!(
                    "#[account({}, seeds = ...)] requires `bump` (inferred) or `bump = <stored_byte>`",
                    kw
                ),
            ));
        }
        // A PDA of *another* program cannot sign its own creation from
        // this program, so `init` + `seeds::program` can never succeed
        // at runtime. Reject at compile time instead.
        if attr.seeds_program.is_some() {
            return Err(syn::Error::new_spanned(
                field_name,
                format!(
                    "#[account({}, seeds::program = ...)] cannot be created here: only the owning \
                     program can sign for its PDA. Create the account through that program's own \
                     instruction, then reference it without `{}`.",
                    kw, kw
                ),
            ));
        }
    }
    if attr.realloc.is_some() {
        if attr.realloc_payer.is_none() {
            return Err(syn::Error::new_spanned(
                field_name,
                "#[account(realloc = ...)] requires `realloc_payer = <field>`",
            ));
        }
        if !attr.realloc_zero {
            return Err(syn::Error::new_spanned(
                field_name,
                "#[account(realloc = ...)] requires an explicit `realloc_zero` policy (use `realloc_zero = true` to zero the newly-allocated bytes)",
            ));
        }
    }
    if attr.close.is_some() && !attr.is_mut {
        return Err(syn::Error::new_spanned(
            field_name,
            "#[account(close = ...)] requires `mut`. lamports must be drainable",
        ));
    }
    if attr.manual_init {
        if !(attr.init || attr.init_if_needed) {
            return Err(syn::Error::new_spanned(
                field_name,
                "`manual` says when `init` creates the account, and this field has no \
                 `init` or `init_if_needed`",
            ));
        }
        if attr.auto_lifecycle {
            return Err(syn::Error::new_spanned(
                field_name,
                "`manual` and `auto` ask for opposite things on one field",
            ));
        }
    }
    if attr.seeds.is_some() && attr.bump.is_none() && !attr.init {
        return Err(syn::Error::new_spanned(
            field_name,
            "#[account(seeds = ...)] requires `bump` (or `bump = <stored_byte>`)",
        ));
    }
    if let Some(seeds) = &attr.seeds {
        check_seed_list(field_name, seeds)?;
    }
    if attr.quoted_rent.is_some() {
        if !attr.init {
            return Err(syn::Error::new_spanned(
                field_name,
                "`rent = <expr>` is the balance `init` creates the account with, so it goes on \
                 an `init` field. `init_if_needed` and `realloc` read the Rent sysvar",
            ));
        }
        if token_creation(attr).is_some() {
            return Err(syn::Error::new_spanned(
                field_name,
                "`rent = <expr>` is not supported for token accounts and mints, whose size the \
                 token program can decide",
            ));
        }
    }
    if attr.stored_seeds {
        if attr.seeds.is_none() {
            return Err(syn::Error::new_spanned(
                field_name,
                "`seeds::stored` goes with `seeds = [..]`: the list is what gets compared \
                 with, or written into, the account",
            ));
        }
        if attr.seeds_program.is_some() {
            return Err(syn::Error::new_spanned(
                field_name,
                "`seeds::stored` cannot be combined with `seeds::program`: only an account \
                 this program created is known to store the seeds of its address",
            ));
        }
        if attr.zero {
            return Err(syn::Error::new_spanned(
                field_name,
                "`seeds::stored` cannot be combined with `zero`: a pre-allocated account was \
                 not created at the address the seeds derive",
            ));
        }
        if attr.owner.is_some() || !attr.owner_any.is_empty() {
            return Err(syn::Error::new_spanned(
                field_name,
                "`seeds::stored` cannot be combined with `owner` or `owner_any`: the stored \
                 seeds are only the seeds of the address in an account this program created, \
                 and those constraints replace the check that it did",
            ));
        }
        let creates = attr.init || attr.init_if_needed;
        if !creates && !matches!(attr.bump, Some(BumpSpec::StoredField)) {
            return Err(syn::Error::new_spanned(
                field_name,
                "`seeds::stored` reads the bump the account stores. Leave `bump` out, or write \
                 `bump = stored`",
            ));
        }
    }
    // `seeds::program = X` only makes sense when `seeds = [...]` is
    // declared. otherwise there's no PDA derivation to redirect.
    if attr.seeds_program.is_some() && attr.seeds.is_none() {
        return Err(syn::Error::new_spanned(
            field_name,
            "#[account(seeds::program = ...)] requires `seeds = [...]`",
        ));
    }
    // `bump = stored` reads the canonical bump byte from THIS account's
    // already-initialized data (Stage 4 runs before the init lifecycle
    // helpers execute). On a creation lifecycle the account is empty (or
    // all-zero for `zero`) at verify time, so the bind can never succeed,
    // the instruction that is supposed to create the account would brick
    // with AccountDataTooSmall / InvalidSeeds on every invocation. Refuse
    // at compile time; creation flows must pass the bump explicitly
    // (`bump` inferred, or `bump = <expr>` from an instruction argument).
    if matches!(attr.bump, Some(BumpSpec::StoredField))
        && (attr.init || attr.init_if_needed || attr.zero)
    {
        return Err(syn::Error::new_spanned(
            field_name,
            "`bump = stored` cannot be combined with `init`, `init_if_needed`, or `zero`: \
             the stored bump byte does not exist until AFTER the account is created, so \
             this bind would fail on every invocation. Use inferred `bump` (or \
             `bump = <expr>`) on the creation instruction and `bump = stored` on the \
             instructions that read the account back",
        ));
    }
    // Associated-token pair coherence. the mint/authority inputs are
    // joint input to the ATA PDA derivation and declaring just one
    // would produce an ATA derivation with a missing dimension.
    // Rather than silently skip the check, we raise a compile error
    // pointing at the field with an actionable message.
    match (
        attr.associated_token_mint.is_some(),
        attr.associated_token_authority.is_some(),
    ) {
        (true, false) => {
            return Err(syn::Error::new_spanned(
                field_name,
                "#[account(associated_token::mint = ...)] also requires `associated_token::authority = ...`",
            ));
        }
        (false, true) => {
            return Err(syn::Error::new_spanned(
                field_name,
                "#[account(associated_token::authority = ...)] also requires `associated_token::mint = ...`",
            ));
        }
        _ => {}
    }
    // `associated_token::token_program` only has meaning alongside
    // the derivation pair. on its own it configures nothing.
    if attr.associated_token_token_program.is_some()
        && attr.associated_token_mint.is_none()
        && attr.associated_token_authority.is_none()
    {
        return Err(syn::Error::new_spanned(
            field_name,
            "#[account(associated_token::token_program = ...)] requires `associated_token::mint = ...` and `associated_token::authority = ...`",
        ));
    }

    let metadata_data_any = attr.metadata_name.is_some()
        || attr.metadata_symbol.is_some()
        || attr.metadata_uri.is_some()
        || attr.metadata_seller_fee_basis_points.is_some()
        || attr.metadata_is_mutable.is_some();
    let metadata_data_complete = attr.metadata_name.is_some()
        && attr.metadata_symbol.is_some()
        && attr.metadata_uri.is_some()
        && attr.metadata_seller_fee_basis_points.is_some();
    if metadata_data_any && !metadata_data_complete {
        return Err(syn::Error::new_spanned(
            field_name,
            "metadata constraints require `metadata::name`, `metadata::symbol`, `metadata::uri`, and `metadata::seller_fee_basis_points` together",
        ));
    }
    let metadata_cpi_any = attr.metadata_mint.is_some()
        || attr.metadata_mint_authority.is_some()
        || attr.metadata_payer.is_some()
        || attr.metadata_update_authority.is_some()
        || attr.metadata_system_program.is_some()
        || attr.metadata_rent.is_some();
    if metadata_cpi_any
        && (!metadata_data_complete
            || attr.metadata_mint.is_none()
            || attr.metadata_mint_authority.is_none()
            || attr.metadata_payer.is_none()
            || attr.metadata_update_authority.is_none()
            || attr.metadata_system_program.is_none())
    {
        return Err(syn::Error::new_spanned(
            field_name,
            "metadata CPI helpers require metadata::{mint,mint_authority,payer,update_authority,system_program,name,symbol,uri,seller_fee_basis_points}; `metadata::rent` is optional",
        ));
    }

    let master_edition_any = attr.master_edition_max_supply.is_some()
        || attr.master_edition_mint.is_some()
        || attr.master_edition_metadata.is_some()
        || attr.master_edition_update_authority.is_some()
        || attr.master_edition_mint_authority.is_some()
        || attr.master_edition_payer.is_some()
        || attr.master_edition_token_program.is_some()
        || attr.master_edition_system_program.is_some()
        || attr.master_edition_rent.is_some();
    if (metadata_data_any || metadata_cpi_any) && master_edition_any {
        return Err(syn::Error::new_spanned(
            field_name,
            "declare `metadata::*` and `master_edition::*` on separate account fields",
        ));
    }
    if master_edition_any
        && (attr.master_edition_max_supply.is_none()
            || attr.master_edition_mint.is_none()
            || attr.master_edition_metadata.is_none()
            || attr.master_edition_update_authority.is_none()
            || attr.master_edition_mint_authority.is_none()
            || attr.master_edition_payer.is_none()
            || attr.master_edition_token_program.is_none()
            || attr.master_edition_system_program.is_none())
    {
        return Err(syn::Error::new_spanned(
            field_name,
            "master_edition helpers require master_edition::{max_supply,mint,metadata,update_authority,mint_authority,payer,token_program,system_program}; `master_edition::rent` is optional",
        ));
    }
    validate_token_creation(field_name, attr)
}

/// Whether this field declares the complete `metadata::*` surface that
/// makes `generate` emit the `create_<field>()` CreateMetadataAccountV3
/// CPI helper. Must stay in lock-step with the emission tuple in
/// `generate` and the completeness validation in `validate_account_attr`
/// The implied lamport union keys off this predicate, and a
/// drift would republish an incomplete (dishonest) permission set.
fn metadata_cpi_helper_declared(attr: &AccountAttr) -> bool {
    attr.metadata_name.is_some()
        && attr.metadata_symbol.is_some()
        && attr.metadata_uri.is_some()
        && attr.metadata_seller_fee_basis_points.is_some()
        && attr.metadata_mint.is_some()
        && attr.metadata_mint_authority.is_some()
        && attr.metadata_payer.is_some()
        && attr.metadata_update_authority.is_some()
        && attr.metadata_system_program.is_some()
}

/// Whether this field declares the complete `master_edition::*` surface
/// that makes `generate` emit the `create_<field>()`
/// CreateMasterEditionV3 CPI helper. Same lock-step contract as
/// [`metadata_cpi_helper_declared`].
fn master_edition_cpi_helper_declared(attr: &AccountAttr) -> bool {
    attr.master_edition_max_supply.is_some()
        && attr.master_edition_mint.is_some()
        && attr.master_edition_metadata.is_some()
        && attr.master_edition_update_authority.is_some()
        && attr.master_edition_mint_authority.is_some()
        && attr.master_edition_payer.is_some()
        && attr.master_edition_token_program.is_some()
        && attr.master_edition_system_program.is_some()
}

/// Grant the field at `pos` the permission pair a **writable CPI meta**
/// requires under the mutation-completeness gate: lamport permission plus a
/// whole-account data range. `check_lamport_delegation` demands both,
/// because handing an account writable to a callee is unbounded
/// delegation of both mutation dimensions. Dedupes against grants
/// already implied by lifecycle roles or named explicitly in
/// `lamports(...)`. Operates on FIELD POSITIONS (not `u8` indices) so
/// the caller can render the resulting extra whole-account ranges,
/// recorded in grant order in `delegable_extra_positions`, in either
/// token shape: `u8` literals composite-free, const-expr flattened
/// offsets in a composite container.
fn grant_cpi_delegable(
    pos: usize,
    lamport_positions: &mut Vec<usize>,
    whole_account_positions: &mut Vec<usize>,
    delegable_extra_positions: &mut Vec<usize>,
) {
    if !lamport_positions.contains(&pos) {
        lamport_positions.push(pos);
    }
    if !whole_account_positions.contains(&pos) {
        whole_account_positions.push(pos);
        delegable_extra_positions.push(pos);
    }
}

/// The position of the sibling field an expression names, when the
/// expression is nothing but that field's name.
fn sibling_field_named(expr: &Expr, ctx_fields: &[ContextField]) -> Option<usize> {
    let Expr::Path(path) = expr else {
        return None;
    };
    if path.qself.is_some() {
        return None;
    }
    let ident = path.path.get_ident()?;
    ctx_fields.iter().position(|field| field.name == *ident)
}

fn sibling_index(ctx_fields: &[ContextField], ident: &Ident, role: &str) -> Result<usize> {
    ctx_fields
        .iter()
        .position(|field| field.name == *ident)
        .ok_or_else(|| {
            syn::Error::new_spanned(
                ident,
                format!(
                    "{} references `{}`, but no sibling context field has that name",
                    role, ident
                ),
            )
        })
}

fn type_ident(ty: &Type) -> Result<Ident> {
    match ty {
        Type::Path(TypePath { path, .. }) => path
            .segments
            .last()
            .map(|segment| segment.ident.clone())
            .ok_or_else(|| syn::Error::new_spanned(ty, "expected a path type for account field")),
        _ => Err(syn::Error::new_spanned(
            ty,
            "hopper_context segment accessors require path types such as `Vault`",
        )),
    }
}

/// Exact-cell selectors are serialized and published as unsigned values that
/// Grillo can recover losslessly from instruction bytes.  Keep this list in
/// lockstep with `grillo_manifest::resolve::decode_unsigned_selector`.
fn exact_cell_selector_wire_size(ty: &Type) -> Option<u16> {
    let Type::Path(path) = ty else {
        return None;
    };
    if path.qself.is_some() || path.path.segments.len() != 1 {
        return None;
    }
    let segment = &path.path.segments[0];
    if !matches!(&segment.arguments, syn::PathArguments::None) {
        return None;
    }
    match segment.ident.to_string().as_str() {
        "u8" => Some(1),
        "u16" => Some(2),
        "u32" => Some(4),
        _ => None,
    }
}

fn reject_reference_wrapped_account(field_name: &Ident, ty: &Type) -> Result<()> {
    let Type::Reference(reference) = ty else {
        return Ok(());
    };

    let Some(wrapper) = classify_wrapper(reference.elem.as_ref()) else {
        return Ok(());
    };

    match wrapper {
        WrapperKind::Account { inner, hold } => {
            let inner = type_ident(&inner)
                .map(|ident| ident.to_string())
                .unwrap_or_else(|_| "T".to_string());
            let wrapper_name = match hold {
                Hold::OnDemand => "Account",
                Hold::Shared => "State",
                Hold::Exclusive => "StateMut",
            };
            let account_ty = format!("{}<'info, {}>", wrapper_name, inner);
            let hint = if reference.mutability.is_some() && hold == Hold::OnDemand {
                format!("#[account(mut)] pub {}: {}", field_name, account_ty)
            } else {
                format!("pub {}: {}", field_name, account_ty)
            };
            let reason = if reference.mutability.is_some() {
                "mutable access is enforced by Hopper account-data guards, not by `&mut` on the wrapper"
            } else {
                "the wrapper is already a borrowed role view over the account"
            };
            Err(syn::Error::new_spanned(
                ty,
                format!("Use `{}` in Hopper; {}.", hint, reason),
            ))
        }
        WrapperKind::InitAccount { inner } => {
            let inner = type_ident(&inner)
                .map(|ident| ident.to_string())
                .unwrap_or_else(|_| "T".to_string());
            Err(syn::Error::new_spanned(
                ty,
                format!(
                    "Use `pub {}: InitAccount<'info, {}>` with the appropriate `#[account(init, ...)]` attributes in Hopper; do not wrap Hopper account wrappers in references.",
                    field_name, inner
                ),
            ))
        }
        WrapperKind::Interface { .. }
        | WrapperKind::InterfaceAccount { .. }
        | WrapperKind::ExternalAccount { .. } => Err(syn::Error::new_spanned(
            ty,
            "Hopper interface/external wrappers are value role wrappers; remove `&` or `&mut` from this field type and put mutability in `#[account(...)]` attributes.",
        )),
        WrapperKind::Signer
        | WrapperKind::Program
        | WrapperKind::UncheckedAccount
        | WrapperKind::SystemAccount
        | WrapperKind::OneOf { .. } => Err(syn::Error::new_spanned(
            ty,
            "Hopper account wrappers are value role wrappers; remove `&` or `&mut` from this field type and put mutability in `#[account(...)]` attributes.",
        )),
        WrapperKind::Optional { .. } => Err(syn::Error::new_spanned(
            ty,
            "Hopper optional accounts are value fields; remove `&` or `&mut` and declare the field as a plain `Option<Wrapper>`.",
        )),
    }
}

fn skips_layout_validation(ty: &Type) -> bool {
    match ty {
        Type::Path(TypePath { path, .. }) => path
            .segments
            .last()
            .map(|segment| {
                matches!(
                    segment.ident.to_string().as_str(),
                    "AccountView"
                        | "Signer"
                        | "HopperSigner"
                        | "UncheckedAccount"
                        | "SystemAccount"
                        | "ProgramRef"
                        | "Program"
                        | "Interface"
                        | "InterfaceAccount"
                        | "ExternalAccount"
                        | "OneOf"
                )
            })
            .unwrap_or(false),
        _ => false,
    }
}

/// How long a typed program-owned account keeps its data borrow.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hold {
    /// `Account<'info, T>`: the handler borrows per access.
    OnDemand,
    /// `State<'info, T>`: `bind()` takes the shared borrow and the bound
    /// accounts keep it.
    Shared,
    /// `StateMut<'info, T>`: `bind()` takes the exclusive borrow and the
    /// bound accounts keep it.
    Exclusive,
}

/// Classify wrapper types so the context macro can derive the
/// appropriate checks from the type name alone.
#[derive(Clone)]
#[allow(dead_code)]
enum WrapperKind {
    /// `Signer<'info>`. emit `check_signer`.
    Signer,
    /// `Program<'info, P>`. emit `check_address == P::ID` and
    /// `check_executable`. Layout validation skipped.
    Program,
    /// `Interface<'info, I>`. emit address-in-interface-set and executable.
    Interface { spec: Type },
    /// `UncheckedAccount<'info>`. no type-derived validation.
    UncheckedAccount,
    /// `SystemAccount<'info>`. emit owner == System Program.
    SystemAccount,
    /// `Account<'info, T>`, `State<'info, T>` or `StateMut<'info, T>`.
    /// emit `check_owned_by(program_id)` + `check_loadable::<T>()` using
    /// `T` as the layout. `hold` says how long the data borrow lasts.
    Account { inner: Type, hold: Hold },
    /// `InitAccount<'info, T>`. skip pre-instruction layout check
    /// (account doesn't exist yet); the `init_{field}` lifecycle
    /// helper will create + initialise it.
    InitAccount { inner: Type },
    /// `InterfaceAccount<'info, T>`. emit owner-in-interface-set plus
    /// cross-program Hopper layout validation.
    InterfaceAccount { inner: Type },
    /// `ExternalAccount<'info, T>`. emit adapter validation without Hopper
    /// header validation.
    ExternalAccount { inner: Type },
    /// `OneOf<C>`, where `C` is an enum with `#[derive(OneOf)]`. The slot
    /// binds as the first of `C`'s variants that admits the account.
    OneOf { choice: Type },
    /// `Option<W>` where `W` is a supported wrapper. Anchor's
    /// optional-account convention (Anchor ≥ 0.26): an ABSENT optional
    /// is passed as the executing program's own id in that slot. Bind
    /// yields `None` for that field and skips every check attached to
    /// it; a PRESENT slot runs the inner wrapper's full checks and
    /// binds `Some(inner)`. Absence costs one address compare.
    ///
    /// Duplicate-address note: only fields *declared* `Option<..>` take
    /// this branch. A required `Program<'info, Self>`-style field whose
    /// pinned address happens to equal the executing program id binds
    /// exactly as before, the presence test never runs for required
    /// fields, so the program's own id in a required slot cannot be
    /// mistaken for absence.
    Optional { inner: Box<WrapperKind> },
}

/// Recognize typed wrapper types (`Signer<'info>`, `Account<'info, T>`,
/// `InitAccount<'info, T>`, `Program<'info, P>`) and extract the inner
/// layout type where applicable. Returns `None` for raw `AccountView`
/// or plain layout types.
fn classify_wrapper(ty: &Type) -> Option<WrapperKind> {
    let Type::Path(TypePath { path, .. }) = ty else {
        return None;
    };
    let segment = path.segments.last()?;
    let name = segment.ident.to_string();

    match name.as_str() {
        "Signer" | "HopperSigner" => Some(WrapperKind::Signer),
        "Program" => Some(WrapperKind::Program),
        "Interface" => {
            let syn::PathArguments::AngleBracketed(args) = &segment.arguments else {
                return None;
            };
            let spec = args.args.iter().find_map(|arg| {
                if let syn::GenericArgument::Type(ty) = arg {
                    Some(ty.clone())
                } else {
                    None
                }
            })?;
            Some(WrapperKind::Interface { spec })
        }
        "UncheckedAccount" => Some(WrapperKind::UncheckedAccount),
        "SystemAccount" => Some(WrapperKind::SystemAccount),
        "OneOf" => {
            let syn::PathArguments::AngleBracketed(args) = &segment.arguments else {
                return None;
            };
            let choice = args.args.iter().find_map(|arg| {
                if let syn::GenericArgument::Type(ty) = arg {
                    Some(ty.clone())
                } else {
                    None
                }
            })?;
            Some(WrapperKind::OneOf { choice })
        }
        "Account" | "State" | "StateMut" | "InitAccount" | "InterfaceAccount"
        | "ExternalAccount" => {
            // Pull out the generic `T` arg. `Account<'info, T>` has
            // a lifetime arg first, then a type arg. we want the
            // last type arg.
            let syn::PathArguments::AngleBracketed(args) = &segment.arguments else {
                return None;
            };
            let inner = args.args.iter().find_map(|arg| {
                if let syn::GenericArgument::Type(ty) = arg {
                    Some(ty.clone())
                } else {
                    None
                }
            })?;
            if name == "Account" {
                Some(WrapperKind::Account {
                    inner,
                    hold: Hold::OnDemand,
                })
            } else if name == "State" {
                Some(WrapperKind::Account {
                    inner,
                    hold: Hold::Shared,
                })
            } else if name == "StateMut" {
                Some(WrapperKind::Account {
                    inner,
                    hold: Hold::Exclusive,
                })
            } else if name == "InitAccount" {
                Some(WrapperKind::InitAccount { inner })
            } else if name == "ExternalAccount" {
                Some(WrapperKind::ExternalAccount { inner })
            } else {
                Some(WrapperKind::InterfaceAccount { inner })
            }
        }
        "Option" => {
            // `Option<W>`, Anchor-parity optional account. Classify
            // the inner wrapper form; the expansion entry point has
            // already rejected illegal shapes (nested Option, lifecycle
            // targets, non-wrapper inners) with targeted errors via
            // `validate_optional_field`, so consumers of this kind only
            // ever see a legal inner. `Option<AccountView>` returns
            // `None` here on purpose: raw views are not role wrappers
            // and never participate in the typed `accounts` facade,
            // their attribute checks are still presence-gated through
            // `option_inner_type` in the main expansion loop.
            let inner_ty = option_inner_type(ty)?;
            let inner = classify_wrapper(inner_ty)?;
            Some(WrapperKind::Optional {
                inner: Box::new(inner),
            })
        }
        _ => None,
    }
}

/// Extract `T` from an `Option<T>` context-field type. Returns `None`
/// for every non-`Option` type. Matches on the last path segment so the
/// `core::option::Option<T>` / `std::option::Option<T>` spellings work
/// the same as the bare `Option<T>` prelude form.
fn option_inner_type(ty: &Type) -> Option<&Type> {
    let Type::Path(TypePath { qself: None, path }) = ty else {
        return None;
    };
    let segment = path.segments.last()?;
    if segment.ident != "Option" {
        return None;
    }
    let syn::PathArguments::AngleBracketed(args) = &segment.arguments else {
        return None;
    };
    args.args.iter().find_map(|arg| {
        if let syn::GenericArgument::Type(ty) = arg {
            Some(ty)
        } else {
            None
        }
    })
}

/// Whether the type is a raw `AccountView` (the only supported
/// non-wrapper inner for `Option<...>` context fields).
fn is_account_view(ty: &Type) -> bool {
    match ty {
        Type::Path(TypePath { path, .. }) => path
            .segments
            .last()
            .map(|segment| segment.ident == "AccountView")
            .unwrap_or(false),
        _ => false,
    }
}

/// How long a field's data borrow lasts, looking through `Option<..>`.
/// `None` for every field that is not a typed program-owned account.
fn field_hold(ty: &Type) -> Option<Hold> {
    match classify_wrapper(ty)? {
        WrapperKind::Account { hold, .. } => Some(hold),
        WrapperKind::Optional { inner } => match *inner {
            WrapperKind::Account { hold, .. } => Some(hold),
            _ => None,
        },
        _ => None,
    }
}

/// Whether `bind()` takes this field's data borrow and the bound accounts
/// keep it (`State<..>` / `StateMut<..>`).
fn field_is_held(ty: &Type) -> bool {
    matches!(field_hold(ty), Some(Hold::Shared) | Some(Hold::Exclusive))
}

/// Rules for `State<'info, T>` and `StateMut<'info, T>` fields.
///
/// The bound accounts keep the field's data borrow until the context is
/// dropped, so anything that must resize, rewrite or re-borrow the account
/// during the instruction cannot be declared on it: the runtime would refuse
/// it with `AccountBorrowFailed` every time. Those spellings are compile
/// errors here, each naming `Account<'info, T>` as the type that borrows per
/// access. Three things are the exception on a `StateMut` field. `close` runs
/// after the handler returned and the hold is gone. `init` and
/// `init_if_needed` run before the hold is taken: the context creates the
/// account and then holds it, so the handler writes its first values in
/// place. `realloc` runs before the hold is taken too: the context sets the
/// account's length and then holds it. `StateMut` implies `mut`.
fn validate_held_field(field_name: &Ident, ty: &Type, attr: &mut AccountAttr) -> Result<()> {
    let Some(hold) = field_hold(ty) else {
        return Ok(());
    };
    if hold == Hold::OnDemand {
        return Ok(());
    }
    let wrapper = if hold == Hold::Exclusive {
        "StateMut"
    } else {
        "State"
    };
    if attr.init || attr.init_if_needed {
        if token_creation(attr).is_some() {
            return Err(syn::Error::new_spanned(
                ty,
                format!(
                    "`{wrapper}<..>` field `{field_name}` holds a layout of this program, and \
                     the `token::`, `mint::` and `associated_token::` constraints create an \
                     account of the token program. Declare the field `UncheckedAccount<'info>` \
                     or `Signer<'info>`, as a token account or mint the context creates is."
                ),
            ));
        }
        if hold == Hold::Shared {
            return Err(syn::Error::new_spanned(
                ty,
                format!(
                    "`State<..>` field `{field_name}` is held for reading, and the instruction \
                     that creates an account writes it. Declare the field \
                     `StateMut<'info, T>`: the context creates the account, then holds it for \
                     writing."
                ),
            ));
        }
        if attr.manual_init {
            return Err(syn::Error::new_spanned(
                ty,
                format!(
                    "`StateMut<..>` field `{field_name}` is held from the moment the context \
                     binds, so the context has to create it, and `manual` leaves the creation \
                     to the handler. Drop `manual`, or declare the field \
                     `InitAccount<'info, T>` and create it with `init_{field_name}()`."
                ),
            ));
        }
    }
    let instead = "Account";
    let refused: Option<&str> = if attr.zero {
        Some("`zero` stamps the layout after the context is bound")
    } else if attr.close.is_some() && hold == Hold::Shared {
        return Err(syn::Error::new_spanned(
            ty,
            format!(
                "`State<..>` field `{field_name}` is held for reading, and `close` empties the \
                 account. Declare the field `StateMut<'info, T>`: it is closed after the handler \
                 returns `Ok`."
            ),
        ));
    } else if attr.realloc.is_some() && hold == Hold::Shared {
        return Err(syn::Error::new_spanned(
            ty,
            format!(
                "`State<..>` field `{field_name}` is held for reading, and `realloc` changes \
                 the account. Declare the field `StateMut<'info, T>`: the context sets its \
                 length, then holds it for writing."
            ),
        ));
    } else if attr.realloc.is_some() && (attr.init || attr.init_if_needed) {
        return Err(syn::Error::new_spanned(
            ty,
            format!(
                "`StateMut<..>` field `{field_name}` is created by this context, so its length \
                 is the one it is created with. Give that length as `space = ..` and drop \
                 `realloc`, or resize it in the handler with `resize_paid_by`."
            ),
        ));
    } else if attr.sweep.is_some() {
        Some("`sweep` needs the data borrow released")
    } else if attr.migrate.is_some() || attr.epoch_migrate {
        Some("a migration rewrites the layout the held value points at")
    } else if attr.dup.is_some() {
        Some(
            "`dup` names a second slot for the same account, and a held account admits no \
             second borrow",
        )
    } else if !attr.mut_segments.is_empty()
        || !attr.read_segments.is_empty()
        || !attr.tail_segments.is_empty()
        || !attr.cell_groups.is_empty()
    {
        Some("segment, tail and cell accessors take their own leases on the account")
    } else {
        None
    };
    if let Some(reason) = refused {
        return Err(syn::Error::new_spanned(
            ty,
            format!(
                "`{wrapper}<..>` field `{field_name}` holds its data borrow from bind until the \
                 context is dropped: {reason}. Declare the field `{instead}<'info, T>`, which \
                 borrows per access."
            ),
        ));
    }
    if hold == Hold::Exclusive {
        attr.is_mut = true;
    }
    Ok(())
}

/// Expansion-time legality of `Option<...>` context fields (Anchor's
/// optional-accounts convention).
///
/// Accepts `Option<W>` where `W` is a supported role wrapper
/// (`Account<'info, T>`, `Signer<'info>`, `UncheckedAccount<'info>`,
/// `SystemAccount<'info>`, `Program<'info, P>`, `Interface<'info, I>`,
/// `InterfaceAccount<'info, T>`, `ExternalAccount<'info, T>`) or a raw
/// `AccountView<'info>`. Everything else is rejected here with an
/// actionable message instead of falling through to the opaque-layout
/// path (the pre-optional failure mode: `Option<T>` silently bound as a
/// layout type named `Option`).
fn validate_optional_field(field_name: &Ident, ty: &Type, attr: &AccountAttr) -> Result<()> {
    let Some(inner) = option_inner_type(ty) else {
        return Ok(());
    };
    if option_inner_type(inner).is_some() {
        return Err(syn::Error::new_spanned(
            ty,
            "nested `Option<Option<...>>` is not supported: an account slot is either present \
             or absent. Declare the field as a single `Option<Wrapper>`.",
        ));
    }
    match classify_wrapper(inner) {
        Some(WrapperKind::InitAccount { .. }) => {
            return Err(syn::Error::new_spanned(
                ty,
                "`Option<InitAccount<...>>` is not supported: optional accounts cannot be \
                 lifecycle targets. Make the field required, or declare it \
                 `Option<Account<'info, T>>` and create the account in a separate instruction.",
            ));
        }
        Some(_) => {}
        None if is_account_view(inner) => {}
        None => {
            return Err(syn::Error::new_spanned(
                ty,
                "unsupported `Option<...>` context field: optional accounts support \
                 `Option<Account<'info, T>>`, `Option<Signer<'info>>`, \
                 `Option<UncheckedAccount<'info>>`, `Option<SystemAccount<'info>>`, \
                 `Option<Program<'info, P>>`, `Option<Interface<'info, I>>`, \
                 `Option<InterfaceAccount<'info, T>>`, `Option<ExternalAccount<'info, T>>`, \
                 and `Option<AccountView<'info>>`. For a Hopper layout type, wrap it as \
                 `Option<Account<'info, T>>`.",
            ));
        }
    }
    // Lifecycle attributes rewrite the slot (create / resize / drain /
    // zero-check), and the generated helpers assume the account is
    // unconditionally present. Reject the combination at expansion time
    // rather than fail the CPI at runtime, Anchor 1.x restricts several
    // of these combos on optional accounts the same way.
    let lifecycle = [
        (attr.init, "init"),
        (attr.init_if_needed, "init_if_needed"),
        (attr.zero, "zero"),
        (attr.close.is_some(), "close"),
        (attr.realloc.is_some(), "realloc"),
        (attr.sweep.is_some(), "sweep"),
    ];
    if let Some((_, kw)) = lifecycle.iter().find(|(on, _)| *on) {
        return Err(syn::Error::new_spanned(
            field_name,
            format!(
                "`{kw}` cannot target the optional account `{field_name}`: lifecycle \
                 operations (init / init_if_needed / zero / close / realloc / sweep) require \
                 the account to be unconditionally present. Make the field required."
            ),
        ));
    }
    // Segment accessors project const offsets through the layout type
    // and are emitted unconditionally on the bound context; an absent
    // slot has no layout bytes to project. Whole-account `mut` remains
    // supported (the strict_writes range set is static; an absent
    // account simply never writes).
    if !attr.mut_segments.is_empty()
        || !attr.read_segments.is_empty()
        || !attr.tail_segments.is_empty()
    {
        return Err(syn::Error::new_spanned(
            field_name,
            format!(
                "`mut(...)`/`read(...)`/`tail(...)` segment lists are not supported on the \
                 optional account `{field_name}`; use whole-account `mut` and access the layout \
                 through the bound `Option` field."
            ),
        ));
    }
    Ok(())
}

/// The name a choice field's own check is logged under.
const CHOICE_RULE: &str = "one of the declared account types";

/// The choice a `OneOf<C>` field names, looking through `Option<..>`.
fn field_choice(ty: &Type) -> Option<Type> {
    match classify_wrapper(option_inner_type(ty).unwrap_or(ty)) {
        Some(WrapperKind::OneOf { choice }) => Some(choice),
        _ => None,
    }
}

/// `tokens` with every named lifetime written `'_`. A generated validator
/// has no `'info` in scope, so the choice is named with the lifetime left
/// for the compiler to find.
fn with_inferred_lifetimes(tokens: TokenStream) -> TokenStream {
    with_lifetimes(tokens, "_")
}

/// `tokens` with every named lifetime written `'<to>`.
fn with_lifetimes(tokens: TokenStream, to: &str) -> TokenStream {
    let mut out = Vec::new();
    let mut after_tick = false;
    for token in tokens {
        match token {
            proc_macro2::TokenTree::Ident(ident) if after_tick && ident != "static" => {
                out.push(proc_macro2::TokenTree::Ident(proc_macro2::Ident::new(
                    to,
                    ident.span(),
                )));
                after_tick = false;
            }
            proc_macro2::TokenTree::Group(group) => {
                let mut inner =
                    proc_macro2::Group::new(group.delimiter(), with_lifetimes(group.stream(), to));
                inner.set_span(group.span());
                out.push(proc_macro2::TokenTree::Group(inner));
                after_tick = false;
            }
            proc_macro2::TokenTree::Punct(punct) => {
                after_tick = punct.as_char() == '\'';
                out.push(proc_macro2::TokenTree::Punct(punct));
            }
            other => {
                after_tick = false;
                out.push(other);
            }
        }
    }
    out.into_iter().collect()
}

/// What a `OneOf<C>` field may declare.
///
/// Which variant the slot binds as is decided when the context binds, so
/// the field can declare only what holds for every variant: `mut`,
/// `signer`, an `address`, the seeds its address derives from, `executable`,
/// `rent_exempt` and `constraint`. Anything the derive writes from one
/// layout is refused here by name: the handler does it in the variant it
/// belongs to, where the layout is known.
fn validate_one_of_field(field_name: &Ident, ty: &Type, attr: &AccountAttr) -> Result<()> {
    let Some(choice) = field_choice(ty) else {
        return Ok(());
    };
    let named = match &choice {
        Type::Path(TypePath { qself: None, path }) => path.segments.last().is_some_and(|last| {
            matches!(
                &last.arguments,
                syn::PathArguments::AngleBracketed(args)
                    if args.args.len() == 1
                        && matches!(args.args[0], syn::GenericArgument::Lifetime(_))
            )
        }),
        _ => false,
    };
    if !named {
        return Err(syn::Error::new_spanned(
            &choice,
            format!(
                "`{field_name}`: `OneOf<..>` names an enum with `#[derive(OneOf)]` and the \
                 context's lifetime, as in `OneOf<Authority<'info>>`"
            ),
        ));
    }
    let token_family = attr.token_mint.is_some()
        || attr.token_authority.is_some()
        || attr.token_token_program.is_some()
        || attr.mint_authority.is_some()
        || attr.mint_decimals.is_some()
        || attr.mint_freeze_authority.is_some()
        || attr.mint_token_program.is_some()
        || attr.associated_token_mint.is_some()
        || attr.associated_token_authority.is_some()
        || attr.associated_token_token_program.is_some()
        || !declared_extensions(attr).is_empty()
        || metadata_cpi_helper_declared(attr)
        || master_edition_cpi_helper_declared(attr);
    let refused: Option<(&str, &str)> = if attr.init || attr.init_if_needed || attr.zero {
        Some((
            "`init`, `init_if_needed` and `zero`",
            "an account that is still to be created is none of the variants yet",
        ))
    } else if attr.close.is_some() || attr.realloc.is_some() || attr.sweep.is_some() {
        Some((
            "`close`, `realloc` and `sweep`",
            "each is written for one account type",
        ))
    } else if attr.migrate.is_some() || attr.epoch_migrate {
        Some(("a migration", "it names the one layout it rewrites"))
    } else if attr.stored_seeds || matches!(attr.bump, Some(BumpSpec::StoredField)) {
        Some((
            "`seeds::stored` and `bump = stored`",
            "both read what one layout keeps. Write `bump` to search for the canonical bump, or \
             `bump = <expression>` to supply it",
        ))
    } else if !attr.has_one.is_empty() {
        Some(("`has_one`", "it reads a field of one layout"))
    } else if attr.owner.is_some() || !attr.owner_any.is_empty() {
        Some((
            "`owner` and `owner_any`",
            "each variant already says which program owns its account",
        ))
    } else if !attr.mut_segments.is_empty()
        || !attr.read_segments.is_empty()
        || !attr.tail_segments.is_empty()
        || !attr.cell_groups.is_empty()
    {
        Some((
            "segment, tail and cell lists",
            "they name fields of one layout",
        ))
    } else if attr.dup.is_some() {
        Some((
            "`dup`",
            "a variant that holds its account admits no second role for it",
        ))
    } else if attr.skip_rules {
        Some((
            "`skip_rules`",
            "each variant checks the rules of its own layout",
        ))
    } else if token_family {
        Some((
            "the `token::`, `mint::`, `associated_token::`, `extensions::` and Metaplex \
             constraints",
            "each describes one kind of account. Make that kind a variant",
        ))
    } else {
        None
    };
    if let Some((what, why)) = refused {
        return Err(syn::Error::new_spanned(
            field_name,
            format!(
                "`{field_name}` binds as one of several account types, and {what} cannot be \
                 declared on it: {why}. Declare what holds for every variant here, and do the \
                 rest in the handler, in the variant it belongs to."
            ),
        ));
    }
    Ok(())
}

/// Expansion-time legality of `migrate(from = ..., with = ...)` fields
/// (lazy migration at bind).
///
/// A migration is a bind-time WRITE that rewrites an existing account of
/// the old layout into the field's (new) layout, so it composes only
/// with fields that (a) are writable, (b) unconditionally present, and
/// (c) carry a Hopper layout to migrate INTO. Every violation is a
/// compile error with the fix spelled out; none degrade to a runtime
/// surprise.
fn validate_migrate_field(field_name: &Ident, ty: &Type, attr: &AccountAttr) -> Result<()> {
    let Some((from_ty, _)) = &attr.migrate else {
        return Ok(());
    };
    // Optional accounts: an absent slot has nothing to migrate, and the
    // pre-step (like every lifecycle write) assumes unconditional
    // presence. Same restriction class as init/close/realloc.
    if option_inner_type(ty).is_some() {
        return Err(syn::Error::new_spanned(
            field_name,
            format!(
                "`migrate(...)` cannot target the optional account `{field_name}`: an absent \
                 slot has nothing to migrate. Make the field required."
            ),
        ));
    }
    // Lifecycle combos: those attrs create/resize/drain/zero-check the
    // slot, while a migration rewrites an EXISTING account of the OLD
    // layout, the two contracts are mutually exclusive on one field.
    let lifecycle = [
        (attr.init, "init"),
        (attr.init_if_needed, "init_if_needed"),
        (attr.zero, "zero"),
        (attr.close.is_some(), "close"),
        (attr.realloc.is_some(), "realloc"),
        (attr.sweep.is_some(), "sweep"),
    ];
    if let Some((_, kw)) = lifecycle.iter().find(|(on, _)| *on) {
        return Err(syn::Error::new_spanned(
            field_name,
            format!(
                "`migrate(...)` cannot be combined with `{kw}` on `{field_name}`: lifecycle \
                 attributes create/resize/drain the slot, while a lazy migration rewrites an \
                 EXISTING account of the old layout. Declare the migration on a plain \
                 `#[account(mut, migrate(...))]` field."
            ),
        ));
    }
    // Resolve the layout the field migrates INTO. `InitAccount` is the
    // type-directed `init` spelling (rejected for the same reason as the
    // attr); every other wrapper carries no migratable Hopper layout.
    let layout_ty: Type = match classify_wrapper(ty) {
        Some(WrapperKind::Account { inner, .. }) => inner,
        Some(WrapperKind::InitAccount { .. }) => {
            return Err(syn::Error::new_spanned(
                field_name,
                format!(
                    "`migrate(...)` cannot target `InitAccount<..>` `{field_name}`: a \
                     freshly-created account starts at the new layout and has nothing to \
                     migrate. Use `Account<'info, NewLayout>`."
                ),
            ));
        }
        Some(_) => {
            return Err(syn::Error::new_spanned(
                field_name,
                format!(
                    "`migrate(...)` on `{field_name}` requires a Hopper layout field: declare \
                     the field as `Account<'info, NewLayout>` or as a plain `#[hopper::state]` \
                     layout type."
                ),
            ));
        }
        None => {
            if skips_layout_validation(ty) {
                return Err(syn::Error::new_spanned(
                    field_name,
                    format!(
                        "`migrate(...)` on `{field_name}` requires a Hopper layout field: \
                         declare the field as `Account<'info, NewLayout>` or as a plain \
                         `#[hopper::state]` layout type."
                    ),
                ));
            }
            ty.clone()
        }
    };
    // Writability: the migration rewrites the account bytes at bind.
    // Required explicitly (never implied) so the context's declared
    // write set stays an honest description of what bind may touch.
    if !attr.is_mut {
        return Err(syn::Error::new_spanned(
            field_name,
            format!(
                "`migrate(...)` requires `mut` on `{field_name}`: a lazy migration rewrites \
                 the account bytes at bind. Add `mut` to the same `#[account(...)]` list."
            ),
        ));
    }
    // Same-spelling source/target is the compile-catchable form of a
    // non-forward migration (the runtime's `New::VERSION > Old::VERSION`
    // guard would refuse it on every bind at runtime; differently-spelled
    // paths to the same type still fall through to that guard).
    if quote!(#from_ty).to_string() == quote!(#layout_ty).to_string() {
        return Err(syn::Error::new_spanned(
            field_name,
            format!(
                "`migrate(from = ...)` on `{field_name}`: migration source must be a different \
                 layout version, `from` names the OLD layout, the field's type is the NEW one \
                 (e.g. `migrate(from = VaultV1, with = ...)` on `Account<'info, VaultV2>`)."
            ),
        ));
    }
    Ok(())
}

/// Expansion-time legality of a `#[composite]` field (nested context).
///
/// A composite field's type must be another context struct
/// (`#[derive(Accounts)]` / `#[hopper::context]`), embedded so its account
/// slots flatten in place. v1 rejects, with actionable messages:
/// - `Option<Inner>` composites (an inner context is present-or-absent as a
///   unit, out of v1 scope),
/// - `#[account(...)]` / `#[signer]` constraints on the composite field
///   itself (they belong on the inner context's fields),
/// - wrapper types (`Account<..>`, `Signer`, `Program<..>`, …) and raw
///   `AccountView`: those are single account slots, not nested contexts.
fn validate_composite_field(field_name: &Ident, ty: &Type, has_slot_attrs: bool) -> Result<()> {
    if option_inner_type(ty).is_some() {
        return Err(syn::Error::new_spanned(
            ty,
            "`Option<..>` composite contexts are not supported in v1: a nested context is \
             embedded as a fixed block of account slots, not an optional one. Make the \
             composite field required, or gate presence with a separate instruction.",
        ));
    }
    if has_slot_attrs {
        return Err(syn::Error::new_spanned(
            field_name,
            format!(
                "the composite field `{field_name}` is a nested context, not a single \
                 account slot: it cannot carry `#[account(...)]` or `#[signer]` \
                 constraints. Move those constraints onto the inner context's own fields."
            ),
        ));
    }
    if classify_wrapper(ty).is_some() || is_account_view(ty) {
        return Err(syn::Error::new_spanned(
            ty,
            "a `#[composite]` field's type must be another context struct \
             (`#[derive(Accounts)]` / `#[hopper::context]`), not a role wrapper \
             (`Account<..>`, `Signer`, `Program<..>`, …) or a raw `AccountView`. \
             A single account slot needs no `#[composite]` marker.",
        ));
    }
    Ok(())
}

/// Build the inner context's generated `Bumps` type path for a
/// `#[composite]` field. `Foo<'info>` → `FooBumps`, `crate::m::Bar` →
/// `crate::m::BarBumps` (module qualification preserved, generic args
/// dropped, the `Bumps` struct is non-generic). The nested context type
/// is already validated to be a plain path by `validate_composite_field`.
fn composite_bumps_ty(ty: &Type) -> Result<TokenStream> {
    match ty {
        Type::Path(TypePath { qself: None, path }) => {
            let mut path = path.clone();
            let last = path.segments.last_mut().ok_or_else(|| {
                syn::Error::new_spanned(ty, "composite context type must be a named path")
            })?;
            last.ident = format_ident!("{}Bumps", last.ident);
            last.arguments = syn::PathArguments::None;
            Ok(quote! { #path })
        }
        _ => Err(syn::Error::new_spanned(
            ty,
            "composite context type must be a named path (e.g. `Inner` or `module::Inner`)",
        )),
    }
}

/// Build the inner context's spec-type PATH (generic args dropped) for a
/// `#[composite]` field, e.g. `Foo<'info>` → `Foo`. Used to call the
/// generated associated fns (`Foo::validate_at::<{..}>(ctx)`) in path form
/// so the elided lifetime is inferred, the outer's `'info` is not in scope
/// inside the generated `validate` / `bind`.
fn composite_spec_ty(ty: &Type) -> Result<TokenStream> {
    match ty {
        Type::Path(TypePath { qself: None, path }) => {
            let mut path = path.clone();
            let last = path.segments.last_mut().ok_or_else(|| {
                syn::Error::new_spanned(ty, "composite context type must be a named path")
            })?;
            last.arguments = syn::PathArguments::None;
            Ok(quote! { #path })
        }
        _ => Err(syn::Error::new_spanned(
            ty,
            "composite context type must be a named path (e.g. `Inner` or `module::Inner`)",
        )),
    }
}

/// Build the inner context's generated bound-context type path for a
/// `#[composite]` field. `Foo<'info>` → `FooCtx`, `crate::m::Bar` →
/// `crate::m::BarCtx` (module qualification preserved, generic args
/// dropped, the caller re-applies the `<'_, 'a, { OFFSET }>` arguments).
fn composite_bound_ty(ty: &Type) -> Result<TokenStream> {
    match ty {
        Type::Path(TypePath { qself: None, path }) => {
            let mut path = path.clone();
            let last = path.segments.last_mut().ok_or_else(|| {
                syn::Error::new_spanned(ty, "composite context type must be a named path")
            })?;
            last.ident = format_ident!("{}Ctx", last.ident);
            last.arguments = syn::PathArguments::None;
            Ok(quote! { #path })
        }
        _ => Err(syn::Error::new_spanned(
            ty,
            "composite context type must be a named path (e.g. `Inner` or `module::Inner`)",
        )),
    }
}

fn wrapper_takes_borrow(kind: &WrapperKind) -> bool {
    match kind {
        WrapperKind::Account {
            hold: Hold::Shared | Hold::Exclusive,
            ..
        }
        | WrapperKind::OneOf { .. } => true,
        WrapperKind::Optional { inner } => wrapper_takes_borrow(inner),
        _ => false,
    }
}

fn account_seed_field<'a>(
    seed: &'a Expr,
    names: &[Ident],
) -> Option<(&'a Ident, &'a Ident, usize)> {
    let Expr::Field(projection) = seed else {
        return None;
    };
    let (Expr::Path(path), syn::Member::Named(member)) = (&*projection.base, &projection.member)
    else {
        return None;
    };
    let role = path.path.get_ident().filter(|_| path.qself.is_none())?;
    Some((role, member, names.iter().position(|n| n == role)?))
}

fn is_pure_seed_expr(expr: &Expr, account_names: &[Ident]) -> bool {
    match expr {
        Expr::Path(_) | Expr::Infer(_) | Expr::Lit(_) => true,
        Expr::Reference(r) => is_pure_seed_expr(&r.expr, account_names),
        Expr::MethodCall(outer) if outer.method == "as_array" && outer.args.is_empty() => {
            matches!(
                &*outer.receiver,
                Expr::MethodCall(inner)
                    if inner.method == "address"
                        && inner.args.is_empty()
                        && matches!(
                            &*inner.receiver,
                            Expr::Path(p)
                                if p.qself.is_none()
                                    && p.path
                                        .get_ident()
                                        .is_some_and(|id| account_names.contains(id))
                        )
            )
        }
        _ => false,
    }
}

fn is_pure_scalar_expr(expr: &Expr, account_names: &[Ident]) -> bool {
    match expr {
        Expr::Lit(_) => true,
        Expr::Path(p) => p
            .path
            .get_ident()
            .is_none_or(|id| !account_names.contains(id)),
        _ => false,
    }
}

fn has_pure_gate_exprs(attr: &AccountAttr, account_names: &[Ident]) -> bool {
    let AccountAttr {
        managed_first: _,
        is_signer: _,
        is_mut: _,
        mut_segments: _,
        read_segments: _,
        tail_segments: _,
        cell_groups,
        init: _,
        init_if_needed: _,
        auto_lifecycle: _,
        manual_init: _,
        zero: _,
        close: _,
        realloc,
        realloc_payer: _,
        realloc_zero: _,
        payer: _,
        space,
        quoted_rent,
        seeds,
        indexed_page,
        field_seeds,
        seed_pair: _,
        seeds_fn,
        bump,
        has_one: _,
        has_one_errs,
        owner,
        owner_err,
        owner_any,
        address,
        address_err,
        constraint,
        constraint_errs: _,
        token_mint,
        token_mint_err,
        token_authority,
        token_authority_err,
        token_token_program,
        mint_authority,
        mint_decimals,
        mint_freeze_authority,
        mint_token_program,
        associated_token_mint,
        associated_token_authority,
        associated_token_token_program,
        seeds_program,
        stored_seeds: _,
        ext_non_transferable: _,
        ext_immutable_owner: _,
        ext_cpi_guard: _,
        ext_confidential_transfer_mint: _,
        ext_confidential_transfer_account: _,
        ext_scaled_ui_amount_config: _,
        ext_mint_close_authority,
        ext_permanent_delegate,
        ext_transfer_hook_authority,
        ext_transfer_hook_program,
        ext_metadata_pointer_authority,
        ext_metadata_pointer_address,
        ext_default_account_state,
        ext_interest_bearing_authority,
        ext_transfer_fee_config_authority,
        ext_transfer_fee_withdraw_authority,
        metadata_name,
        metadata_symbol,
        metadata_uri,
        metadata_seller_fee_basis_points,
        metadata_is_mutable,
        metadata_mint,
        metadata_mint_authority,
        metadata_payer,
        metadata_update_authority,
        metadata_system_program,
        metadata_rent,
        master_edition_max_supply,
        master_edition_mint,
        master_edition_metadata,
        master_edition_update_authority,
        master_edition_mint_authority,
        master_edition_payer,
        master_edition_token_program,
        master_edition_system_program,
        master_edition_rent,
        dup: _,
        sweep: _,
        migrate,
        migrate_resize_fit: _,
        migrate_resize_payer: _,
        epoch_migrate,
        skip_rules: _,
        executable: _,
        rent_exempt: _,
        composite,
    } = attr;

    !composite
        && !epoch_migrate
        && cell_groups.is_empty()
        && realloc.is_none()
        && space
            .as_ref()
            .is_none_or(|e| is_pure_scalar_expr(e, account_names))
        && quoted_rent
            .as_ref()
            .is_none_or(|e| is_pure_scalar_expr(e, account_names))
        && indexed_page.is_none()
        && seeds_fn.is_none()
        && seeds_program.is_none()
        && migrate.is_none()
        && constraint.is_empty()
        && has_one_errs.iter().all(|e| e.is_none())
        && owner.is_none()
        && owner_err.is_none()
        && owner_any.is_empty()
        && address.is_none()
        && address_err.is_none()
        && token_mint.is_none()
        && token_mint_err.is_none()
        && token_authority.is_none()
        && token_authority_err.is_none()
        && token_token_program.is_none()
        && mint_authority.is_none()
        && mint_decimals.is_none()
        && mint_freeze_authority.is_none()
        && mint_token_program.is_none()
        && associated_token_mint.is_none()
        && associated_token_authority.is_none()
        && associated_token_token_program.is_none()
        && ext_mint_close_authority.is_none()
        && ext_permanent_delegate.is_none()
        && ext_transfer_hook_authority.is_none()
        && ext_transfer_hook_program.is_none()
        && ext_metadata_pointer_authority.is_none()
        && ext_metadata_pointer_address.is_none()
        && ext_default_account_state.is_none()
        && ext_interest_bearing_authority.is_none()
        && ext_transfer_fee_config_authority.is_none()
        && ext_transfer_fee_withdraw_authority.is_none()
        && metadata_name.is_none()
        && metadata_symbol.is_none()
        && metadata_uri.is_none()
        && metadata_seller_fee_basis_points.is_none()
        && metadata_is_mutable.is_none()
        && metadata_mint.is_none()
        && metadata_mint_authority.is_none()
        && metadata_payer.is_none()
        && metadata_update_authority.is_none()
        && metadata_system_program.is_none()
        && metadata_rent.is_none()
        && master_edition_max_supply.is_none()
        && master_edition_mint.is_none()
        && master_edition_metadata.is_none()
        && master_edition_update_authority.is_none()
        && master_edition_mint_authority.is_none()
        && master_edition_payer.is_none()
        && master_edition_token_program.is_none()
        && master_edition_system_program.is_none()
        && master_edition_rent.is_none()
        && matches!(
            bump,
            None | Some(BumpSpec::Inferred)
                | Some(BumpSpec::StoredField)
                | Some(BumpSpec::Stored(Expr::Path(_) | Expr::Lit(_)))
        )
        && seeds.as_ref().is_none_or(|s| {
            s.iter().enumerate().all(|(i, e)| {
                field_seeds.iter().any(|(pos, _)| *pos == i) || is_pure_seed_expr(e, account_names)
            })
        })
}

fn accounts_binding_fragments(
    name: &Ident,
    generics: &syn::Generics,
    ctx_fields: &[ContextField],
    group_fields: &[groups::GroupField],
    context_options: &ContextOptions,
    account_names: &[Ident],
) -> AccountsBindingFragments {
    let has_only_lifetime_generics = generics
        .params
        .iter()
        .all(|param| matches!(param, GenericParam::Lifetime(_)));
    // Synthetic (auto-appended) fields are account slots, not struct
    // fields: the facade constructs the USER's struct, so only
    // author-declared fields participate, both in the all-wrappers
    // eligibility test and in the constructor. A context whose declared
    // fields are all wrappers keeps its facade when `event_cpi` appends
    // the two raw trailing slots.
    let user_fields: Vec<&ContextField> = ctx_fields
        .iter()
        .filter(|field| field.synthetic.is_none())
        .collect();
    let all_fields_are_wrappers = user_fields
        .iter()
        .all(|field| classify_wrapper(&field.ty).is_some());

    if (user_fields.is_empty() && group_fields.is_empty())
        || !has_only_lifetime_generics
        || !all_fields_are_wrappers
    {
        return AccountsBindingFragments {
            field_decl: TokenStream::new(),
            init_stmt: TokenStream::new(),
            bound_field: TokenStream::new(),
            fill_stmt: TokenStream::new(),
            clean_gate: false,
            leaf_bind: false,
        };
    }

    let generic_args: Vec<TokenStream> = generics.params.iter().map(|_| quote! { 'a }).collect();
    let accounts_ty = if generic_args.is_empty() {
        quote! { #name }
    } else {
        quote! { #name<#(#generic_args),*> }
    };

    let has_resize_or_migrate = ctx_fields
        .iter()
        .any(|f| f.attr.realloc.is_some() || f.attr.migrate.is_some() || f.attr.epoch_migrate);
    let has_bind_mutations = has_resize_or_migrate
        || ctx_fields
            .iter()
            .any(|f| f.attr.init || f.attr.init_if_needed);
    let clean_gate = !has_resize_or_migrate
        && group_fields.is_empty()
        && !context_options.strict_writes
        && context_options.lamports.is_none()
        && ctx_fields.iter().all(|f| {
            has_pure_gate_exprs(&f.attr, account_names)
                && !matches!(
                    classify_wrapper(&f.ty),
                    Some(WrapperKind::ExternalAccount { .. })
                )
        });
    let leaf_bind = clean_gate
        && !has_bind_mutations
        && !context_options.event_cpi
        && !context_options.emit_touch_map
        && ctx_fields.len() <= 2
        && ctx_fields.iter().all(|f| {
            f.attr.close.is_none()
                && f.attr.sweep.is_none()
                && !matches!(
                    classify_wrapper(&f.ty),
                    Some(
                        WrapperKind::Program
                            | WrapperKind::Interface { .. }
                            | WrapperKind::OneOf { .. }
                    )
                )
        });

    let mut prior_borrow = !group_fields.is_empty();
    let mut scoped_holds = false;
    let field_inits: Vec<TokenStream> = user_fields
        .iter()
        .map(|field| {
            let field_name = &field.name;
            let idx = field.index;
            let kind = classify_wrapper(&field.ty).expect("checked above");
            let held_exclusive_non_signer = !field.attr.is_signer
                && !field.attr.init
                && !field.attr.init_if_needed
                && !field.attr.zero
                && !field.attr.composite
                && matches!(
                    kind,
                    WrapperKind::Account {
                        hold: Hold::Exclusive,
                        ..
                    }
                );
            let expr = if held_init(field) {
                if clean_gate {
                    quote! {
                        // SAFETY: `bind()` ran this field's creation just before
                        // this struct expression, establishing `hold_created`'s
                        // layout contract, and `clean_gate` proves no write
                        // policy or arbitrary expression installed an ambient
                        // gate since context creation.
                        unsafe {
                            ::hopper::prelude::StateMut::hold_created_in::<true, __HOPPER_BASE>(
                                ctx,
                                #idx,
                            )?
                        }
                    }
                } else {
                    quote! {
                        // SAFETY: `bind()` ran this field's creation just before
                        // this struct expression. For `init` it returned `Ok` after
                        // allocating the layout's length under this program and
                        // writing its header. For `init_if_needed` it did that, or
                        // the account already held data and the generated validator
                        // checked its owner and ran `check_loadable` for the layout.
                        // No user code runs and nothing writes the account between
                        // the creation and this line.
                        unsafe {
                            ::hopper::prelude::StateMut::hold_created(ctx.account(__HOPPER_BASE + #idx)?)?
                        }
                    }
                }
            } else if field.attr.realloc.is_some() && field_is_held(&field.ty) {
                quote! {
                    // SAFETY: the generated validator ran `check_loadable` for
                    // the declared layout on this slot. Since then `bind()` ran
                    // this field's resize and nothing else: it refuses a length
                    // below the layout's `required_len()`, keeps every byte
                    // under the new length and zeroes what it adds.
                    // No user code runs between that and this line.
                    unsafe {
                        ::hopper::prelude::StateMut::hold_resized(ctx.account(__HOPPER_BASE + #idx)?)?
                    }
                }
            } else if !has_resize_or_migrate
                && held_exclusive_non_signer
                && (clean_gate || (!has_bind_mutations && !prior_borrow))
            {
                let unborrowed = !has_bind_mutations && !prior_borrow;
                quote! {
                    // SAFETY: the generated validator ran `check_loadable` (or
                    // `check_loadable_unborrowed` after `check_writable_unborrowed`)
                    // for this slot, no resize or migration ran in between,
                    // `unborrowed` is true only when no lifecycle step or prior
                    // field took a borrow, and `clean_gate` is true only when
                    // this bind installs no write policy and runs no expression
                    // that could install an ambient gate.
                    unsafe {
                        ::hopper::prelude::StateMut::hold_validated_in::<#unborrowed, #clean_gate, __HOPPER_BASE>(
                            ctx,
                            #idx,
                        )?
                    }
                }
            } else {
                wrapper_init_expr(&kind, name, field)
            };
            if wrapper_takes_borrow(&kind) {
                prior_borrow = true;
            }
            // A hold the dispatcher's bind takes lasts until the
            // instruction ends, so nothing gives it back.
            // A held account the context closes after the handler has to
            // be given back first, and so does a held account it pays the
            // closed one's lamports to.
            let closes = field.attr.close.is_some()
                || user_fields.iter().any(|other| {
                    other.attr.close.as_ref() == Some(&field.name) && field_is_held(&other.ty)
                });
            // A field the bind resizes is held through a borrow check the
            // compiler reads in plain sight. Where the handler then calls
            // nothing, the mark and the store a drop makes both go. Kept to
            // the end, the mark would stay: 1 compute unit on both bind-time
            // rows of `hopper_held_growth_fixture`, measured 2026-12-13.
            let resized = field.attr.realloc.is_some();
            let expr = match kind {
                WrapperKind::Account {
                    hold: Hold::Shared, ..
                } if !closes && !resized => {
                    scoped_holds = true;
                    quote! { ::hopper::prelude::State::__hopper_scoped(#expr, __hopper_scoped) }
                }
                WrapperKind::Account {
                    hold: Hold::Exclusive,
                    ..
                } if !closes && !resized => {
                    scoped_holds = true;
                    quote! { ::hopper::prelude::StateMut::__hopper_scoped(#expr, __hopper_scoped) }
                }
                _ => expr,
            };
            quote! { #field_name: #expr }
        })
        .collect();
    // Only the count-exact entrypoint's own dispatch asks for scoped holds:
    // it runs one handler and returns, where a dispatch someone calls by
    // hand may be followed by another over the same accounts. A handler
    // that ends a hold itself asks for holds a drop gives back. Both are in
    // the site, so this is decided when the program compiles and nothing
    // is read to decide it.
    let scoped_stmt = scoped_holds.then(|| {
        quote! {
            let __hopper_scoped: bool = (__HOPPER_SITE
                & ::hopper::hopper_runtime::system::SCOPED_HOLDS_SITE)
                != 0
                && (__HOPPER_SITE & ::hopper::hopper_runtime::system::DROPPED_HOLDS_SITE) == 0;
        }
    });

    let init_stmt = if group_fields.is_empty() {
        quote! {
            #scoped_stmt
            let __hopper_accounts: #accounts_ty = #name {
                #(#field_inits),*
            };
        }
    } else {
        // The groups are bound after the context's own fields, in the
        // order they are declared, from the accounts after the context's
        // own. A field that fails lets go of everything bound before it.
        let writable: Vec<TokenStream> = user_fields
            .iter()
            .filter(|field| ix_keys::leaf_privileges(field).0)
            .map(|field| {
                let idx = field.index;
                quote! { ctx.account(__HOPPER_BASE + #idx)? }
            })
            .collect();
        let group_accounts = groups::accounts_stmts(
            group_fields,
            &quote! { __HOPPER_BASE + Self::ACCOUNT_COUNT },
            &writable,
        );
        let group_inits = group_fields.iter().map(groups::field_init);
        quote! {
            #scoped_stmt
            #group_accounts
            let __hopper_accounts: #accounts_ty = #name {
                #(#field_inits,)*
                #(#group_inits),*
            };
        }
    };

    AccountsBindingFragments {
        field_decl: quote! { pub accounts: #accounts_ty, },
        init_stmt,
        bound_field: quote! { accounts: __hopper_accounts, },
        fill_stmt: groups::fill_stmts(group_fields),
        clean_gate,
        leaf_bind,
    }
}

/// The construction expression for one bound wrapper field. `bind()`
/// runs strictly after the per-field validators, and each validator has
/// already made the check its wrapper stands for, so every wrapper is
/// built with `new_unchecked`. Testing the role a second time here would
/// repeat loads and branches the optimizer cannot always merge across the
/// calls in between.
fn wrapper_init_expr(kind: &WrapperKind, context: &Ident, field: &ContextField) -> TokenStream {
    let idx = field.index;
    match kind {
        WrapperKind::Signer => quote! {
            // SAFETY: the generated validator required this slot's signer
            // flag (`expect_signer_writable`) before `bind()` reached here.
            unsafe {
                ::hopper::prelude::Signer::new_unchecked(ctx.account(__HOPPER_BASE + #idx)?)
            }
        },
        WrapperKind::Program => quote! {
            // SAFETY: the generated validator compared this slot's address
            // with the declared program id and required the executable flag.
            unsafe {
                ::hopper::prelude::Program::new_unchecked(ctx.account(__HOPPER_BASE + #idx)?)
            }
        },
        WrapperKind::Interface { spec } => quote! {
            // SAFETY: the generated validator required this slot's address
            // to be one of the interface's programs and the executable flag.
            unsafe {
                ::hopper::prelude::Interface::<#spec>::new_unchecked(ctx.account(__HOPPER_BASE + #idx)?)
            }
        },
        WrapperKind::UncheckedAccount => quote! {
            // SAFETY: This wrapper intentionally promises no role, owner, or
            // layout invariant. `validate()` established that the account slot
            // exists, and the wrapper only retains the borrowed view.
            unsafe {
                ::hopper::prelude::UncheckedAccount::new_unchecked(ctx.account(__HOPPER_BASE + #idx)?)
            }
        },
        WrapperKind::SystemAccount => quote! {
            // SAFETY: the generated validator required System Program
            // ownership of this slot.
            unsafe {
                ::hopper::prelude::SystemAccount::new_unchecked(ctx.account(__HOPPER_BASE + #idx)?)
            }
        },
        WrapperKind::Account {
            hold: Hold::OnDemand,
            ..
        } => quote! {
            // SAFETY: `bind()` runs only after the generated validator has
            // checked this account's owner and Hopper layout for the declared
            // account type.
            unsafe {
                ::hopper::prelude::Account::new_unchecked(ctx.account(__HOPPER_BASE + #idx)?)
            }
        },
        WrapperKind::Account {
            hold: Hold::Shared, ..
        } => quote! {
            // SAFETY: the generated validator ran `check_loadable` for the
            // declared layout on this slot, and `bind()` runs no user code
            // and writes no account between that check and this line.
            unsafe {
                ::hopper::prelude::State::hold_validated(ctx.account(__HOPPER_BASE + #idx)?)?
            }
        },
        WrapperKind::Account {
            hold: Hold::Exclusive,
            ..
        } => quote! {
            // SAFETY: the generated validator ran `check_loadable` for the
            // declared layout on this slot, and `bind()` runs no user code
            // and writes no account between that check and this line.
            unsafe {
                ::hopper::prelude::StateMut::hold_validated(ctx.account(__HOPPER_BASE + #idx)?)?
            }
        },
        WrapperKind::InitAccount { .. } => quote! {
            // SAFETY: The generated validator established the declared init
            // lifecycle constraints for this slot. `InitAccount` deliberately
            // carries no initialized-layout promise until its helper runs.
            unsafe {
                ::hopper::prelude::InitAccount::new_unchecked(ctx.account(__HOPPER_BASE + #idx)?)
            }
        },
        WrapperKind::InterfaceAccount { .. } => quote! {
            // SAFETY: The generated validator checked interface-owner
            // membership and layout identity before `bind()` constructs this
            // wrapper.
            unsafe {
                ::hopper::prelude::InterfaceAccount::new_unchecked(ctx.account(__HOPPER_BASE + #idx)?)
            }
        },
        WrapperKind::ExternalAccount { .. } => quote! {
            // SAFETY: The generated validator ran the declared external
            // adapter's validation contract for this account before `bind()`.
            unsafe {
                ::hopper::prelude::ExternalAccount::new_unchecked(ctx.account(__HOPPER_BASE + #idx)?)
            }
        },
        WrapperKind::OneOf { .. } => {
            // Nothing is assumed here: the choice checks each variant and
            // binds the first that admits the account. The field's
            // validator ran its flag, address and seed checks, and left
            // this one to be made where the variant is bound. The constant
            // is whether the field was declared writable, which a variant
            // that writes requires when the program compiles.
            let (writable, _) = ix_keys::leaf_privileges(field);
            let line = format!("{}.{} failed: {}", context, field.name, CHOICE_RULE);
            quote! {
                ::hopper::__runtime::__hopper_named_try!(
                    #line,
                    ::hopper::__runtime::choose_for_field::<_, #writable>(
                        ctx.account(__HOPPER_BASE + #idx)?,
                        ctx.program_id(),
                    )
                )
            }
        }
        WrapperKind::Optional { inner } => {
            let inner_expr = wrapper_init_expr(inner, context, field);
            // Anchor optional-account convention: an absent optional is
            // passed as the executing program's own id in the slot. One
            // address compare selects `None`; anything else takes the
            // exact construction path the required form emits.
            // `validate()` gated this field's checks behind the same
            // compare, so a present slot has already passed every check
            // by the time this runs.
            quote! {
                match ctx.account(__HOPPER_BASE + #idx) {
                    ::core::result::Result::Ok(__hopper_optional)
                        if __hopper_optional.address() != ctx.program_id() =>
                    {
                        ::core::option::Option::Some(#inner_expr)
                    }
                    _ => ::core::option::Option::None,
                }
            }
        }
    }
}

/// A compile-time refusal for a creation path that stores no seeds, when
/// the layout it creates declares them. A layout that declares none passes.
/// The account-absolute offset of the bump `layout` keeps, as a constant
/// expression that names nothing a layout may lack: the last byte of its
/// seed block when it declares seeds, its `#[bump]` field otherwise. A
/// layout that keeps neither is a compile error naming `field`.
fn kept_bump_offset(field: &Ident, layout: &Type) -> TokenStream {
    let message = format!(
        "`{}` checks its address with the bump the account keeps, and `{}` keeps none: \
         declare `seeds = [..]` on the layout, mark a `u8` field `#[bump]`, or write \
         `bump` on the field to search for the canonical bump",
        field,
        layout.to_token_stream().to_string().replace(' ', ""),
    );
    quote! {{
        #[allow(unused_imports)]
        use ::hopper::__runtime::layout::StoresNoBump as _;
        const _: () = ::core::assert!(
            !<#layout as ::hopper::__runtime::LayoutContract>::SEED_PARTS.is_empty()
                || ::hopper::__runtime::layout::BumpProbe::<#layout>::STORES_BUMP,
            #message
        );
        if <#layout as ::hopper::__runtime::LayoutContract>::SEED_PARTS.is_empty() {
            ::hopper::__runtime::layout::BumpProbe::<#layout>::BUMP_OFFSET
        } else {
            ::hopper::__runtime::layout::seed_bump_offset::<#layout>()
        }
    }}
}

/// The identifier a check's name is pushed under until [`name_checks`]
/// folds it into the check that follows.
const CHECK_NAME_MARK: &str = "__hopper_check_name";

/// The name a mark carries, when `tokens` is one.
fn check_name_of(tokens: &TokenStream) -> Option<proc_macro2::Literal> {
    let mut tokens = tokens.clone().into_iter();
    match (tokens.next(), tokens.next(), tokens.next()) {
        (
            Some(proc_macro2::TokenTree::Ident(marker)),
            Some(proc_macro2::TokenTree::Literal(name)),
            None,
        ) if marker == CHECK_NAME_MARK => Some(name),
        _ => None,
    }
}

/// Statements, as the body of a block holds them.
struct CheckStmts(Vec<syn::Stmt>);

impl syn::parse::Parse for CheckStmts {
    fn parse(input: syn::parse::ParseStream<'_>) -> syn::Result<Self> {
        Ok(Self(syn::Block::parse_within(input)?))
    }
}

/// Fold every name mark into the check pushed after it.
///
/// A check is named through the runtime's `__hopper_named!`, which is the
/// check itself unless the program is built with `check-logs`. One binding
/// outlives its check: the bump a seed check proved, which the validator
/// returns. A check that is the one `let` of it keeps the binding and
/// names the value. A longer check that binds it is left without a name,
/// since wrapping it would hide the bump.
fn name_checks(checks: Vec<TokenStream>) -> Vec<TokenStream> {
    let mut named = Vec::with_capacity(checks.len());
    let mut pending = None;
    for check in checks {
        if let Some(name) = check_name_of(&check) {
            pending = Some(name);
            continue;
        }
        named.push(match pending.take() {
            Some(name) => named_check(&name, check),
            None => check,
        });
    }
    named
}

/// The name a `let` binds, through a type annotation if it has one.
fn bound_ident(pat: &syn::Pat) -> Option<&syn::Ident> {
    match pat {
        syn::Pat::Ident(pat) => Some(&pat.ident),
        syn::Pat::Type(pat) => bound_ident(&pat.pat),
        _ => None,
    }
}

fn named_check(name: &proc_macro2::Literal, check: TokenStream) -> TokenStream {
    let Ok(CheckStmts(stmts)) = syn::parse2::<CheckStmts>(check.clone()) else {
        return check;
    };
    let binds_the_bump = stmts.iter().any(|stmt| match stmt {
        syn::Stmt::Local(local) => {
            bound_ident(&local.pat).is_some_and(|ident| ident == "__hopper_validated_bump")
        }
        _ => false,
    });
    if !binds_the_bump {
        return quote! { ::hopper::__runtime::__hopper_named!(#name, { #check }); };
    }
    if let [syn::Stmt::Local(local)] = stmts.as_slice() {
        if let Some(init) = &local.init {
            if init.diverge.is_none() && local.attrs.is_empty() {
                let pat = &local.pat;
                let value = &init.expr;
                return quote! {
                    let #pat = ::hopper::__runtime::__hopper_named_value!(#name, { #value });
                };
            }
        }
    }
    check
}

fn refuse_declared_seeds(layout: &Type, message: &str) -> TokenStream {
    quote! {
        const _: () = ::core::assert!(
            <#layout as ::hopper::__runtime::LayoutContract>::SEED_PARTS.is_empty(),
            #message
        );
    }
}

/// Whether bind creates the account of an `init` or `init_if_needed`
/// field: unless the field says `manual` or the context says
/// `manual_lifecycle`.
fn init_at_bind(cf: &ContextField, options: &ContextOptions) -> bool {
    (cf.attr.init || cf.attr.init_if_needed) && !cf.attr.manual_init && !options.manual_lifecycle
}

/// Whether a seed is written `_`: the place of a seed the account stores,
/// which this context accepts whatever it is.
fn is_wildcard_seed(seed: &Expr) -> bool {
    matches!(seed, Expr::Infer(_))
}

/// Whether the field's seed list has a `_` in it.
fn has_wildcard_seed(attr: &AccountAttr) -> bool {
    attr.seeds.iter().flatten().any(is_wildcard_seed)
}

/// Where a `_` seed may be written.
///
/// A layout that declares its seeds stores the variable ones in every
/// account of it, and a context that lists them compares what it is given
/// with what is stored. A `_` in the list leaves one stored seed out of the
/// comparison: `seeds = [MEMBER, treasury, _]` says "a member of this
/// treasury, whoever it belongs to". Only that comparison can leave a seed
/// out. A hash needs every seed, and so does a creation, which stores them.
fn validate_wildcard_seeds(field_name: &Ident, attr: &AccountAttr) -> Result<()> {
    let Some(seed) = attr
        .seeds
        .iter()
        .flatten()
        .find(|seed| is_wildcard_seed(seed))
    else {
        return Ok(());
    };
    let refused = if attr.init || attr.init_if_needed {
        Some("the context creates this account, and a creation stores every seed, so it has to be given each one")
    } else if attr.seeds_program.is_some() {
        Some("`seeds::program` names another program's address, which is checked with a hash, and a hash needs every seed")
    } else if !matches!(attr.bump, Some(BumpSpec::StoredField)) {
        Some("this field's address is checked with a hash, and a hash needs every seed. `_` works on a typed account of this program (`Account`, `State`, `StateMut`) whose layout declares `seeds = [..]`, with no `bump` or with `bump = stored`")
    } else {
        None
    };
    match refused {
        Some(reason) => Err(syn::Error::new_spanned(
            seed,
            format!(
                "seeds on `{field_name}`: `_` stands for a seed the account stores, accepted \
                 whatever it is, and {reason}."
            ),
        )),
        None => Ok(()),
    }
}

/// Whether the field is a `StateMut<..>` the context creates: an `init` or
/// `init_if_needed` field that is held for writing. Bind creates such an
/// account before it builds the bound accounts, and builds the field by
/// taking the hold on what it created.
fn held_init(cf: &ContextField) -> bool {
    !cf.attr.composite
        && (cf.attr.init || cf.attr.init_if_needed)
        && field_hold(&cf.ty) == Some(Hold::Exclusive)
}

/// Whether `tokens` names any of `names`, at any depth.
fn mentions_any(tokens: TokenStream, names: &[String]) -> bool {
    tokens.into_iter().any(|tt| match tt {
        proc_macro2::TokenTree::Ident(id) => {
            let id = crate::names::plain(&id);
            names
                .iter()
                .any(|name| id == name.strip_prefix("r#").unwrap_or(name))
        }
        proc_macro2::TokenTree::Group(group) => mentions_any(group.stream(), names),
        _ => false,
    })
}

/// Line a field's `seeds = [..]` up with the seeds its layout declares, for
/// the stored-seed path.
///
/// Every assertion holds for a layout that declares no seeds, which never
/// takes that path, so the code can be emitted for any layout and the
/// layout's constant decides. Returns the compile-time assertions (the
/// same count; each seed that names an account or an argument sits where
/// the layout stores one; each literal is the layout's constant at its
/// place), the variable seeds with their places, and the other constant
/// seeds with their places. The path compares those at run time, two
/// constants, which the compiler folds away. A seed written some other way
/// than a literal cannot be named in a constant item for every layout.
#[allow(clippy::type_complexity)]
fn stored_seed_positions<'a>(
    field: &Ident,
    layout: &Type,
    seeds: &[&'a Expr],
    is_variable: &dyn Fn(&Expr) -> bool,
    stated: bool,
) -> (TokenStream, Vec<(usize, &'a Expr)>, Vec<(usize, &'a Expr)>) {
    let parts = quote! {
        <#layout as ::hopper::__runtime::LayoutContract>::SEED_PARTS
    };
    let layout_name = layout.to_token_stream().to_string().replace(' ', "");
    let count = seeds.len();
    let count_message = format!(
        "seeds on `{field}`: {count} seed(s) are listed here, and `{layout_name}` declares a different number in its `seeds = [..]`"
    );
    let disc_message = format!(
        "seeds on `{field}`: `{layout_name}` does not carry the discriminator reserved for layouts that declare seeds, or this build does not reserve it"
    );
    let mut asserts = vec![quote_spanned! {field.span()=>
        const _: () = ::core::assert!(#parts.is_empty() || #parts.len() == #count, #count_message);
        // What the layout stores is trusted because nothing else this
        // program owns can carry its discriminator.
        const _: () = ::core::assert!(
            ::hopper::__runtime::layout::carries_seeded_disc::<#layout>(),
            #disc_message
        );
    }];
    if stated {
        let message = format!(
            "`seeds::stored` on `{field}`: `{layout_name}` declares no seeds. Declare them on the layout, `seeds = [CONSTANT, name: Type]`, or drop `seeds::stored`"
        );
        asserts.push(quote_spanned! {field.span()=>
            const _: () = ::core::assert!(!#parts.is_empty(), #message);
        });
    }
    let mut stored = Vec::new();
    let mut constants = Vec::new();
    for (index, seed) in seeds.iter().enumerate() {
        // The messages name the field, the seed's place and the seed as it
        // is written, and the error points at the seed.
        let written = seed.to_token_stream().to_string();
        let place = index + 1;
        if is_wildcard_seed(seed) {
            // A `_` is the place of a stored seed that this context does
            // not compare. The layout has to store one there; nothing is
            // read for it and nothing is checked at run time.
            let message = format!(
                "seeds on `{field}`: seed {place} is `_`, which stands for a seed the account stores, and `{layout_name}` declares a constant at that place or declares no seeds"
            );
            asserts.push(quote_spanned! {seed.span()=>
                const _: () = ::core::assert!(
                    ::hopper::__runtime::layout::seed_part_is_stored(#parts, #index),
                    #message
                );
            });
            continue;
        }
        if is_variable(seed) {
            let message = format!(
                "seeds on `{field}`: seed {place}, `{written}`, names an account or an argument, and `{layout_name}` declares a constant at that place"
            );
            asserts.push(quote_spanned! {seed.span()=>
                const _: () = ::core::assert!(
                    #parts.is_empty() || ::hopper::__runtime::layout::seed_part_is_stored(#parts, #index),
                    #message
                );
            });
            stored.push((index, *seed));
        } else if is_literal_seed(seed) || stated {
            // A literal is a constant whatever the program says, and a field
            // that states `seeds::stored` promises its other seeds are
            // constants, so both are compared when the program compiles. A
            // named seed on a field that does not state it may be any
            // expression, and is compared by `check_constant_seed`, which
            // folds away when the two constants match.
            let message = format!(
                "seeds on `{field}`: seed {place}, `{written}`, is a constant, and `{layout_name}` declares another constant or a stored seed at that place"
            );
            asserts.push(quote_spanned! {seed.span()=>
                const _: () = {
                    const __HOPPER_SEED: &[u8] = #seed;
                    ::core::assert!(
                        #parts.is_empty()
                            || ::hopper::__runtime::layout::seed_part_is_fixed(
                                #parts,
                                #index,
                                __HOPPER_SEED,
                            ),
                        #message
                    );
                };
            });
        } else {
            constants.push((index, *seed));
        }
    }
    (quote! { #(#asserts)* }, stored, constants)
}

/// Whether a seed is written as a literal: a byte string, or a reference
/// to an array of integer literals. Those are `&[u8]` constants whatever
/// else the program says, so they can be compared in a constant item.
fn is_literal_seed(seed: &Expr) -> bool {
    match seed {
        Expr::Lit(lit) => matches!(lit.lit, syn::Lit::ByteStr(_)),
        Expr::Reference(reference) => match &*reference.expr {
            Expr::Array(array) => array
                .elems
                .iter()
                .all(|elem| matches!(elem, Expr::Lit(lit) if matches!(lit.lit, syn::Lit::Int(_)))),
            _ => false,
        },
        _ => false,
    }
}

/// Whether a field's PDA check may use the one-sha256 verifier (no
/// `create_program_address` syscall, no curve check). True for `init` and
/// `init_if_needed` fields, whose CreateAccount CPI is signed with the same
/// seeds and refused by the runtime for an on-curve address, and for typed
/// program-owned wrappers (`Account`, `InitAccount`, and their `Option`
/// forms), whose owner and layout validation no key-holder can satisfy at
/// a hash output. Everything else keeps the curve-checked derivation.
fn cheap_pda_field(field: &ContextField) -> bool {
    if field.attr.init || field.attr.init_if_needed {
        return true;
    }
    match classify_wrapper(&field.ty) {
        Some(WrapperKind::Account { .. }) | Some(WrapperKind::InitAccount { .. }) => true,
        Some(WrapperKind::Optional { inner }) => matches!(
            *inner,
            WrapperKind::Account { .. } | WrapperKind::InitAccount { .. }
        ),
        _ => false,
    }
}

fn layout_type_for_field(field: &ContextField) -> Option<Type> {
    match classify_wrapper(&field.ty) {
        Some(WrapperKind::Account { inner, .. }) | Some(WrapperKind::InitAccount { inner }) => {
            Some(inner)
        }
        // `Option<Account<'info, T>>` resolves to `T` so `has_one`
        // sources, typed accessors, and the schema `layout_ref` see the
        // real layout; the emitted checks and loads stay fallible /
        // presence-gated. Non-layout optional wrappers carry no layout,
        // exactly like their required forms.
        Some(WrapperKind::Optional { inner }) => match *inner {
            WrapperKind::Account { inner, .. } | WrapperKind::InitAccount { inner } => Some(inner),
            _ => None,
        },
        Some(WrapperKind::Signer)
        | Some(WrapperKind::Program)
        | Some(WrapperKind::Interface { .. })
        | Some(WrapperKind::InterfaceAccount { .. })
        | Some(WrapperKind::ExternalAccount { .. })
        | Some(WrapperKind::UncheckedAccount)
        | Some(WrapperKind::SystemAccount)
        | Some(WrapperKind::OneOf { .. }) => None,
        None => {
            // `Option<AccountView>` classifies as no wrapper but must
            // not fall through to the opaque-layout path: a raw view
            // (optional or not) has no Hopper layout.
            if option_inner_type(&field.ty).is_some() || skips_layout_validation(&field.ty) {
                None
            } else {
                Some(field.ty.clone())
            }
        }
    }
}

fn to_screaming_snake(s: &str) -> String {
    let mut result = String::with_capacity(s.len() + 4);
    for (i, c) in s.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            result.push('_');
        }
        result.push(c.to_ascii_uppercase());
    }
    result
}

// -----------------------------------------------------------------------------
// Regression tests
// -----------------------------------------------------------------------------
//
// The proc-macro expansion path itself is best exercised through a
// downstream trybuild suite (see `tests/context/ui/*.rs`). These unit
// tests target the pure-function helpers that don't require spawning
// a fresh `rustc` invocation. `parse_instruction_attr` is one of the
// more fragile pieces because it combines attribute-walking with a
// hand-rolled `Parse` impl for `name: Type` pairs, so it gets the
// lion's share of coverage here.
#[cfg(test)]
mod instruction_arg_tests {
    use super::*;
    use quote::ToTokens;
    use syn::{parse_quote, ItemStruct};

    #[test]
    fn empty_lamport_declarations_survive_both_helper_attribute_forms() {
        for mut input in [
            parse_quote! {
                #[accounts(strict_writes, lamports())]
                pub struct NoLamports {}
            },
            parse_quote! {
                #[account(strict_writes, lamports())]
                pub struct NoLamports {}
            },
        ] as [ItemStruct; 2]
        {
            let options = parse_context_options(TokenStream::new(), &mut input.attrs).unwrap();
            assert!(options.strict_writes);
            assert_eq!(options.lamports, Some(Vec::new()));
            assert!(input.attrs.is_empty());
        }

        let mut input: ItemStruct = parse_quote! {
            #[accounts(lamports())]
            pub struct MissingStrict {}
        };
        assert!(parse_context_options(TokenStream::new(), &mut input.attrs).is_err());
    }

    fn args_of(mut s: ItemStruct) -> Vec<(String, String)> {
        let decls = parse_instruction_attr(&mut s.attrs).expect("parse ok");
        decls
            .into_iter()
            .map(|a| (a.name.to_string(), a.ty.to_token_stream().to_string()))
            .collect()
    }

    #[test]
    fn parses_single_primitive_arg() {
        let input: ItemStruct = parse_quote! {
            #[instruction(amount: u64)]
            pub struct Swap {}
        };
        let out = args_of(input);
        assert_eq!(out, vec![("amount".into(), "u64".into())]);
    }

    #[test]
    fn parses_multiple_args_including_array() {
        let input: ItemStruct = parse_quote! {
            #[instruction(nonce: u64, memo: [u8; 32], kind: u8)]
            pub struct Swap {}
        };
        let out = args_of(input);
        // We verify count + names + scalar types exactly. the array
        // type's stringified form is quote-spacing-dependent, so for
        // that one we just check that both `u8` and `32` appear in
        // the rendered token stream.
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].0, "nonce");
        assert_eq!(out[1].0, "memo");
        assert_eq!(out[2].0, "kind");
        assert_eq!(out[0].1, "u64");
        assert!(out[1].1.contains("u8"));
        assert!(out[1].1.contains("32"));
        assert_eq!(out[2].1, "u8");
    }

    #[test]
    fn rejects_duplicate_arg_names() {
        let mut input: ItemStruct = parse_quote! {
            #[instruction(amount: u64, amount: u128)]
            pub struct Swap {}
        };
        let err = parse_instruction_attr(&mut input.attrs).expect_err("expected error");
        let msg = err.to_string();
        assert!(msg.contains("duplicate"), "got: {msg}");
        assert!(msg.contains("amount"), "got: {msg}");
    }

    #[test]
    fn rejects_multiple_instruction_attributes() {
        let mut input: ItemStruct = parse_quote! {
            #[instruction(amount: u64)]
            #[instruction(extra: u8)]
            pub struct Swap {}
        };
        let err = parse_instruction_attr(&mut input.attrs).expect_err("expected error");
        let msg = err.to_string();
        assert!(msg.contains("at most one"), "got: {msg}");
    }

    #[test]
    fn empty_on_struct_without_instruction_attr() {
        let input: ItemStruct = parse_quote! {
            pub struct NoArgs {}
        };
        let out = args_of(input);
        assert!(out.is_empty());
    }

    /// `#[derive(Accounts)]` mirrors `#[hopper::context]` exactly except
    /// it does NOT re-emit the user's input struct (the user already
    /// declared it). This pins the flag plumbing: we lower the same
    /// constraint surface to a binder type but skip the struct
    /// passthrough. If this test starts asserting `pub struct Deposit`
    /// in the derive output, the duplicate-definition guard regressed.
    #[test]
    fn derive_does_not_reemit_struct_definition() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct Deposit {
                #[signer]
                pub authority: AccountView,
            }
        };
        let derived = expand_for_derive(item).expect("derive expand ok");
        let s = derived.to_string();
        // Generated items still include the binder.
        assert!(
            s.contains("DepositCtx"),
            "derive output missing the bound context type: {s}"
        );
        // But the input struct itself is NOT in the emitted token stream
        // - that would be a duplicate definition once the user's
        // declaration compiles.
        assert!(
            !s.contains("pub struct Deposit "),
            "derive must not re-emit the user's struct: {s}"
        );
    }

    /// And the attribute form keeps emitting the struct, since it owns
    /// the item it decorates. This is the existing contract the rest
    /// of the codebase depends on.
    #[test]
    fn attr_does_reemit_struct_definition() {
        let item: TokenStream = quote! {
            pub struct Deposit {
                #[signer]
                pub authority: AccountView,
            }
        };
        let attr = expand(TokenStream::new(), item).expect("attr expand ok");
        let s = attr.to_string();
        assert!(
            s.contains("pub struct Deposit"),
            "attribute form must re-emit the input struct: {s}"
        );
        assert!(
            s.contains("DepositCtx"),
            "attribute form missing the bound context type: {s}"
        );
    }

    #[test]
    fn init_lifecycle_passes_explicit_space_to_hopper_init() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct Initialize<'info> {
                #[account(mut)]
                pub payer: Signer<'info>,

                #[account(init, payer = payer, space = AuditState::ALLOC_SPACE)]
                pub state: InitAccount<'info, AuditState>,

                pub system_program: Program<'info, System>,
            }
        };

        let derived = expand_for_derive(item).expect("derive expand ok");
        let s = derived.to_string();
        let call_idx = s
            .find("hopper_init")
            .expect("generated init helper should call hopper_init!");
        let call_tail = &s[call_idx..];
        assert!(
            call_tail.contains("AuditState :: ALLOC_SPACE"),
            "init helper must pass the explicit `space =` expression into hopper_init!: {s}"
        );
    }

    /// The lamport dimension lowers explicit `lamports(...)`
    /// names PLUS the implied lifecycle roles, and an init payer (handed
    /// writable to the System Program CPI) additionally receives a
    /// whole-account data range so the CPI delegation gate admits it.
    #[test]
    fn lamports_option_lowers_explicit_and_implied_permission_set() {
        let attr: TokenStream = quote! { strict_writes, lamports(recipient) };
        let item: TokenStream = quote! {
            pub struct Funding<'info> {
                pub payer: Signer<'info>,

                #[account(init, payer = payer, space = FundState::ALLOC_SPACE)]
                pub state: InitAccount<'info, FundState>,

                pub recipient: AccountView,

                pub system_program: Program<'info, System>,
            }
        };
        let expanded = expand(attr, item).expect("expand ok");
        let s = expanded.to_string();

        // Complete: both dimensions declared.
        assert!(
            s.contains("MUTATION_COMPLETE : bool = true"),
            "lamports(...) context must publish MUTATION_COMPLETE = true: {s}"
        );
        // Permission set: payer (0, implied by init), state (1, init),
        // recipient (2, explicit), sorted, deduped.
        assert!(
            s.contains("0u8 , 1u8 , 2u8"),
            "lamport set must be payer+state+recipient: {s}"
        );
        // The init payer is not `mut`, so its whole-account delegation
        // range is the extra one emitted for the System Program CPI.
        assert!(
            s.contains("whole_account (0u8)"),
            "init payer must receive a whole-account delegation range: {s}"
        );
        assert!(
            s.contains("whole_account (1u8)"),
            "init account keeps its whole-account range: {s}"
        );
        // Both dimensions are wired into one policy + the ambient gate.
        assert!(
            s.contains("with_lamports"),
            "bind must build the two-dimension policy: {s}"
        );
        assert!(
            s.contains("install_lamport_gate"),
            "bind must install the instruction-scoped lamport gate: {s}"
        );
    }

    /// A bare `strict_writes` context (no `lamports(...)`) installs the
    /// ambient gate as a DATA-ONLY policy: the raw `AccountView` surfaces
    /// are governed too, closing the historical raw-borrow bypass. It is
    /// still not `mutation_complete` (the lamport dimension is undeclared
    /// and stays passthrough), and it builds a `WritePolicy::new` (data
    /// ranges only), never `with_lamports`.
    /// `epoch_migrate` must DECLARE the range its bind-time crank writes.
    ///
    /// The attribute already implies writability in the runtime check and
    /// in the published `writable` flag, and Stage 3.6 calls
    /// `apply_pending_migrations`, which rewrites the account body. Leaving
    /// it out of the declared ranges made the write set claim the account
    /// is never written; which under a mutation-complete set causes
    /// `effective_writable` to DEMOTE it, so generated clients sent it
    /// read-only and the instruction failed its own writability check.
    #[test]
    fn epoch_migrate_declares_the_range_its_bind_crank_rewrites() {
        let attr: TokenStream = quote! { strict_writes, lamports(fee_sink) };
        let item: TokenStream = quote! {
            pub struct Crank<'info> {
                #[account(epoch_migrate)]
                pub config: Account<'info, ConfigLayout>,
                pub fee_sink: UncheckedAccount<'info>,
                pub cranker: Signer<'info>,
            }
        };
        let expanded = expand(attr, item).expect("expand ok");
        let s = expanded.to_string();
        // Slot 0 (the epoch-migrated account) carries a whole-account
        // range, so nothing downstream can conclude it is untouched.
        assert!(
            s.contains("whole_account (0u8)"),
            "epoch_migrate must declare a whole-account range: {s}"
        );
    }

    #[test]
    fn bare_strict_writes_installs_a_data_only_ambient_gate() {
        let attr: TokenStream = quote! { strict_writes };
        let item: TokenStream = quote! {
            pub struct Plain<'info> {
                #[account(mut)]
                pub vault: Account<'info, VaultState>,
            }
        };
        let expanded = expand(attr, item).expect("expand ok");
        let s = expanded.to_string();
        // Not mutation-complete: the lamport dimension was never declared.
        assert!(s.contains("MUTATION_COMPLETE : bool = false"), "got: {s}");
        // The ambient gate IS installed (data-only), so raw surfaces are
        // governed, the whole point of closing the bypass.
        assert!(
            s.contains("try_install_ambient_gate_with_args"),
            "bare strict_writes must install the data-only ambient gate: {s}"
        );
        // Data-only policy: no lamport dimension.
        assert!(!s.contains("with_lamports"), "got: {s}");
        // The RAII guard is stored on the bound context so it lives for the
        // instruction scope.
        assert!(
            s.contains("__hopper_lamport_gate"),
            "the ambient gate guard must be stored on the bound context: {s}"
        );
    }

    #[test]
    fn lamports_without_strict_writes_is_rejected() {
        let attr: TokenStream = quote! { lamports(payer) };
        let item: TokenStream = quote! {
            pub struct Loose<'info> {
                pub payer: Signer<'info>,
            }
        };
        let err = expand(attr, item).expect_err("lamports requires strict_writes");
        assert!(err.to_string().contains("strict_writes"), "got: {err}");
    }

    /// touch-map opt-in: `emit_touch_map` advertises `EMIT_TOUCH_MAP = true` as
    /// a public associated const on the spec type. The dispatcher reads
    /// that const on the handler's Ok path to decide whether to emit the
    /// touch-map record, the const is the whole macro-side surface now.
    /// Crucially, the CONTEXT macro must NOT generate a `Drop` (that
    /// would emit on every scope exit, including `?`/`Err` returns, the
    /// failed-instruction emission regression) and must NOT itself call `finish_with_touch_map`;
    /// the finish call lives in the dispatcher (program.rs) on the Ok
    /// path only.
    #[test]
    fn emit_touch_map_opt_in_advertises_the_const_and_no_drop() {
        let attr: TokenStream = quote! { emit_touch_map };
        let item: TokenStream = quote! {
            pub struct Report<'info> {
                #[account(mut)]
                pub vault: Account<'info, VaultState>,
            }
        };
        let expanded = expand(attr, item).expect("expand ok");
        let s = expanded.to_string();
        assert!(
            s.contains("const EMIT_TOUCH_MAP : bool = true"),
            "opt-in must advertise EMIT_TOUCH_MAP = true: {s}"
        );
        assert!(
            !s.contains(":: core :: ops :: Drop for ReportCtx"),
            "opt-in must NOT generate a Drop (Drop fires on Err too): {s}"
        );
        // The actual finish CALL (`ctx.finish_with_touch_map()`) belongs
        // in the dispatcher, not the context macro. The const's doc
        // comment names `Context::finish_with_touch_map()` in prose, so
        // match the call's receiver form to avoid tripping on the doc.
        assert!(
            !s.contains("ctx . finish_with_touch_map"),
            "the finish call belongs in the dispatcher, not the context macro: {s}"
        );
    }

    /// touch-map opt-in composes with `strict_writes` and, like every other
    /// context option, is accepted in the same attribute list, still via
    /// the const, still no `Drop`.
    #[test]
    fn emit_touch_map_composes_with_strict_writes() {
        let attr: TokenStream = quote! { strict_writes, emit_touch_map };
        let item: TokenStream = quote! {
            pub struct ReportStrict<'info> {
                #[account(mut)]
                pub vault: Account<'info, VaultState>,
            }
        };
        let expanded = expand(attr, item).expect("expand ok");
        let s = expanded.to_string();
        assert!(
            s.contains("const EMIT_TOUCH_MAP : bool = true"),
            "emit_touch_map must still advertise the const alongside strict_writes: {s}"
        );
        assert!(
            !s.contains(":: core :: ops :: Drop for ReportStrictCtx"),
            "no Drop must be generated under strict_writes either: {s}"
        );
    }

    /// Without the opt-in, the const is `false` (so the dispatcher's
    /// const-guarded call dead-code-eliminates), and NOTHING else
    /// touch-map-related is generated: no `Drop`, no `finish` call. This
    /// pins the "did not opt in pays nothing" guarantee for every context.
    #[test]
    fn no_emit_touch_map_opt_in_defaults_const_false_and_no_drop() {
        let item: TokenStream = quote! {
            pub struct Plain<'info> {
                #[account(mut)]
                pub vault: Account<'info, VaultState>,
            }
        };
        let expanded = expand(TokenStream::new(), item).expect("expand ok");
        let s = expanded.to_string();
        assert!(
            s.contains("const EMIT_TOUCH_MAP : bool = false"),
            "no opt-in must default EMIT_TOUCH_MAP = false: {s}"
        );
        // No actual finish CALL in the context macro (the const's doc
        // names the method in prose; match the call's receiver form).
        assert!(
            !s.contains("ctx . finish_with_touch_map"),
            "no opt-in must emit no touch-map finish call: {s}"
        );
        assert!(
            !s.contains("Drop for PlainCtx"),
            "no opt-in must generate no Drop for the bound context: {s}"
        );
    }

    /// `event_cpi` appends the two Anchor-parity trailing account slots
    /// WITHOUT the author declaring them: `ACCOUNT_COUNT` grows by 2,
    /// both slots get per-field validators (authority: PDA verify via
    /// the runtime helper; program: `address == ctx.program_id()` pin),
    /// the authority's bump lands on the `Bumps` struct, both get
    /// `_account()` accessors, the spec advertises `EVENT_CPI = true`,
    /// and the bound context gains the `emit_event_cpi` one-liner.
    #[test]
    fn event_cpi_appends_validates_and_exposes_the_two_trailing_accounts() {
        let attr: TokenStream = quote! { event_cpi };
        let item: TokenStream = quote! {
            pub struct Deposit<'info> {
                #[account(mut)]
                pub vault: Account<'info, VaultState>,
            }
        };
        let expanded = expand(attr, item).expect("expand ok");
        let s = expanded.to_string();

        // One user field + two appended slots.
        assert!(
            s.contains("ACCOUNT_COUNT : usize = 3"),
            "event_cpi must append two trailing account slots: {s}"
        );
        assert!(
            s.contains("const EVENT_CPI : bool = true"),
            "opt-in must advertise EVENT_CPI = true: {s}"
        );

        // Both slots are validated at bind.
        assert!(
            s.contains("fn validate_event_authority"),
            "the appended authority slot must get a validator: {s}"
        );
        assert!(
            s.contains("verify_event_authority"),
            "authority validation must run the runtime PDA verify helper: {s}"
        );
        assert!(
            s.contains("fn validate_event_program"),
            "the appended program slot must get a validator: {s}"
        );
        assert!(
            s.contains("(* ctx . program_id ())"),
            "the program slot must be pinned to ctx.program_id(): {s}"
        );

        // The authority bump is captured at bind for the CPI signer.
        assert!(
            s.contains("__hopper_bumps . event_authority ="),
            "the authority bump must be gathered onto the Bumps struct: {s}"
        );

        // Both slots are exposed for the emit call.
        assert!(
            s.contains("fn event_authority_account"),
            "the authority slot must get an accessor: {s}"
        );
        assert!(
            s.contains("fn event_program_account"),
            "the program slot must get an accessor: {s}"
        );

        // The one-liner: encode + stored-bump self-invoke.
        assert!(
            s.contains("fn emit_event_cpi"),
            "the bound context must expose emit_event_cpi: {s}"
        );
        assert!(
            s.contains("encode_event_cpi") && s.contains("invoke_event_cpi"),
            "emit_event_cpi must encode the wire format and self-invoke: {s}"
        );
        assert!(
            s.contains("self . bumps . event_authority"),
            "emit_event_cpi must sign with the bind-captured bump: {s}"
        );
    }

    /// A context whose declared fields are all wrapper types keeps its
    /// typed `accounts` facade when `event_cpi` appends the two raw
    /// trailing slots: the facade mirrors the USER's struct only, so the
    /// synthetic slots must be skipped by the constructor, not counted
    /// against wrapper-eligibility.
    #[test]
    fn event_cpi_keeps_the_wrapper_accounts_facade() {
        let attr: TokenStream = quote! { event_cpi };
        let item: TokenStream = quote! {
            pub struct Ping<'info> {
                pub payer: Signer<'info>,
            }
        };
        let expanded = expand(attr, item).expect("expand ok");
        let s = expanded.to_string();
        assert!(
            s.contains("pub accounts :"),
            "the all-wrappers facade must survive the appended raw slots: {s}"
        );
        // The facade constructor mirrors the USER's struct only: slice
        // the `= Ping { ... }` initializer out of the expansion and
        // require it to construct `payer` but neither synthetic slot.
        let ctor_start = s.find("= Ping {").expect("facade constructor present");
        let ctor = &s[ctor_start..];
        let ctor = &ctor[..ctor.find('}').expect("constructor closes")];
        assert!(
            ctor.contains("payer"),
            "the facade constructor must build the declared field: {ctor}"
        );
        assert!(
            !ctor.contains("event_authority") && !ctor.contains("event_program"),
            "the facade constructor must not name the synthetic slots: {ctor}"
        );
        assert!(
            s.contains("ACCOUNT_COUNT : usize = 3"),
            "the two slots still count toward ACCOUNT_COUNT: {s}"
        );
    }

    /// Without the opt-in, nothing event-related is generated: the const
    /// defaults to `false`, no accounts are appended, and no emit method
    /// or event validators exist. This pins the "did not opt in pays
    /// nothing" guarantee.
    #[test]
    fn no_event_cpi_opt_in_appends_nothing() {
        let item: TokenStream = quote! {
            pub struct Plain<'info> {
                #[account(mut)]
                pub vault: Account<'info, VaultState>,
            }
        };
        let expanded = expand(TokenStream::new(), item).expect("expand ok");
        let s = expanded.to_string();
        assert!(
            s.contains("const EVENT_CPI : bool = false"),
            "no opt-in must default EVENT_CPI = false: {s}"
        );
        assert!(
            s.contains("ACCOUNT_COUNT : usize = 1"),
            "no opt-in must not append account slots: {s}"
        );
        // The EVENT_CPI const's doc prose names the method and the
        // dispatcher marker, so match generated CODE forms only: the
        // method definition, the appended validators/accessors, and the
        // bump gather must all be absent.
        assert!(
            !s.contains("fn emit_event_cpi"),
            "no opt-in must not emit the event-CPI method: {s}"
        );
        assert!(
            !s.contains("fn validate_event_authority") && !s.contains("fn validate_event_program"),
            "no opt-in must not append event-account validators: {s}"
        );
        assert!(
            !s.contains("__hopper_bumps . event_authority"),
            "no opt-in must not gather an event-authority bump: {s}"
        );
        assert!(
            !s.contains("verify_event_authority"),
            "no opt-in must not call the event-authority verifier: {s}"
        );
    }

    /// `event_cpi` composes with the other context options; the appended
    /// slots are read-only so a strict write set is unchanged.
    #[test]
    fn event_cpi_composes_with_strict_writes() {
        let attr: TokenStream = quote! { strict_writes, event_cpi };
        let item: TokenStream = quote! {
            pub struct Report<'info> {
                #[account(mut)]
                pub vault: Account<'info, VaultState>,
            }
        };
        let expanded = expand(attr, item).expect("expand ok");
        let s = expanded.to_string();
        assert!(
            s.contains("const EVENT_CPI : bool = true"),
            "event_cpi must compose with strict_writes: {s}"
        );
        assert!(
            s.contains("const STRICT_WRITES : bool = true"),
            "strict_writes must survive the composition: {s}"
        );
        assert!(
            s.contains("ACCOUNT_COUNT : usize = 3"),
            "the appended slots must still count: {s}"
        );
    }

    /// A declared field named like a reserved auto-appended slot is
    /// rejected with an error that names the collision, instead of
    /// silently generating duplicate accessors/validators.
    #[test]
    fn event_cpi_rejects_reserved_field_names() {
        let attr: TokenStream = quote! { event_cpi };
        let item: TokenStream = quote! {
            pub struct Clash<'info> {
                pub event_authority: AccountView<'info>,
            }
        };
        let err = expand(attr, item).expect_err("reserved name must be rejected");
        assert!(
            err.to_string().contains("event_authority"),
            "error must name the colliding reserved field: {err}"
        );
    }

    /// An unknown context option is still rejected, and the error text
    /// advertises `emit_touch_map` as a supported option so a typo points
    /// the author at the real name.
    #[test]
    fn unknown_option_error_lists_emit_touch_map() {
        let attr: TokenStream = quote! { emit_touchmap };
        let item: TokenStream = quote! {
            pub struct Typo<'info> {
                pub payer: Signer<'info>,
            }
        };
        let err = expand(attr, item).expect_err("unknown option must be rejected");
        assert!(
            err.to_string().contains("emit_touch_map"),
            "error must advertise the emit_touch_map option: {err}"
        );
    }

    /// Mutation completeness over the macro's own CPI surface: the
    /// generated Metaplex helpers hand writable metas to the callee,
    /// CreateMetadataAccountV3 marks the metadata PDA and the payer
    /// writable; CreateMasterEditionV3 marks the edition PDA, the mint,
    /// and the payer writable. A `lamports(...)` context must imply
    /// lamport permission AND a whole-account delegation range for
    /// every one of them, or the gate refuses the helper's CPI at
    /// runtime while the manifest still claims mutation completeness.
    #[test]
    fn metaplex_helpers_imply_cpi_delegation_roles() {
        let attr: TokenStream = quote! { strict_writes, lamports(fee_sink) };
        let item: TokenStream = quote! {
            pub struct MintNft<'info> {
                #[account(signer)]
                pub authority: AccountView<'static>,

                pub mint: AccountView<'static>,

                #[account(
                    metadata::mint = mint,
                    metadata::mint_authority = authority,
                    metadata::payer = authority,
                    metadata::update_authority = authority,
                    metadata::system_program = system_program,
                    metadata::name = "Name",
                    metadata::symbol = "SYM",
                    metadata::uri = "https://example.com/nft.json",
                    metadata::seller_fee_basis_points = 500,
                )]
                pub metadata: AccountView<'static>,

                #[account(
                    master_edition::mint = mint,
                    master_edition::metadata = metadata,
                    master_edition::update_authority = authority,
                    master_edition::mint_authority = authority,
                    master_edition::payer = authority,
                    master_edition::token_program = token_program,
                    master_edition::system_program = system_program,
                    master_edition::max_supply = 0u64,
                )]
                pub master_edition: AccountView<'static>,

                pub fee_sink: AccountView<'static>,
                pub token_program: AccountView<'static>,
                pub system_program: AccountView<'static>,
            }
        };
        let expanded = expand(attr, item).expect("expand ok");
        let s = expanded.to_string();

        // Lamport set (sorted, deduped): payer/authority (0, writable
        // meta of both helpers), mint (1, writable meta of the master-
        // edition helper), metadata (2, created PDA), master_edition
        // (3, created PDA), fee_sink (4, explicit). token_program and
        // system_program (5, 6) are read-only metas: NOT implied.
        assert!(
            s.contains("0u8 , 1u8 , 2u8 , 3u8 , 4u8"),
            "lamport set must cover every writable Metaplex CPI meta plus the explicit name: {s}"
        );
        // Every writable CPI meta additionally carries the whole-account
        // delegation range `check_lamport_delegation` demands.
        for idx in ["0u8", "1u8", "2u8", "3u8"] {
            assert!(
                s.contains(&format!("whole_account ({idx})")),
                "writable Metaplex CPI meta {idx} must receive a whole-account delegation range: {s}"
            );
        }
        // The explicit lamports(...) name is lamports-only: no implied
        // data grant, and read-only metas get nothing.
        for idx in ["4u8", "5u8", "6u8"] {
            assert!(
                !s.contains(&format!("whole_account ({idx})")),
                "account {idx} is not a writable CPI meta and must not get a data grant: {s}"
            );
        }
    }

    /// `sweep = target` lowers through the real fallible lamport API
    /// (`try_set_lamports`, the runtime funnel used by the mutation-completeness gate).
    /// The earlier emission called a nonexistent
    /// `try_borrow_mut_lamports` and could never compile, and both
    /// sweep roles land in the implied lamport permission set.
    #[test]
    fn sweep_helper_lowers_through_the_lamport_funnel() {
        let attr: TokenStream = quote! { strict_writes, lamports() };
        let item: TokenStream = quote! {
            pub struct Cleanup<'info> {
                #[account(sweep = treasury)]
                pub fees: AccountView<'static>,

                pub treasury: AccountView<'static>,
            }
        };
        let expanded = expand(attr, item).expect("expand ok");
        let s = expanded.to_string();
        assert!(
            s.contains("sweep_fees"),
            "sweep field must emit its helper: {s}"
        );
        assert!(
            s.contains("try_set_lamports"),
            "sweep helper must move lamports through the runtime funnel: {s}"
        );
        assert!(
            !s.contains("try_borrow_mut_lamports"),
            "sweep helper must not call the nonexistent borrow-lamports API: {s}"
        );
        // Implied roles: source (0, sweep implies mut) + target (1).
        assert!(
            s.contains("0u8 , 1u8"),
            "sweep source and target must be in the implied lamport set: {s}"
        );
    }

    /// A sweep targeting its own field would credit the drained amount
    /// back into the slot being drained (minting lamports in the
    /// two-step move), rejected at expansion time.
    #[test]
    fn sweep_targeting_its_own_field_is_rejected() {
        let item: TokenStream = quote! {
            pub struct SelfSweep<'info> {
                #[account(sweep = fees)]
                pub fees: AccountView<'static>,
            }
        };
        let err = expand(TokenStream::new(), item).expect_err("self-sweep must be rejected");
        assert!(
            err.to_string().contains("cannot target its own field"),
            "got: {err}"
        );
    }

    #[test]
    fn lamports_naming_an_unknown_field_is_rejected() {
        let attr: TokenStream = quote! { strict_writes, lamports(ghost) };
        let item: TokenStream = quote! {
            pub struct Haunted<'info> {
                pub payer: Signer<'info>,
            }
        };
        let err = expand(attr, item).expect_err("unknown lamports field");
        assert!(err.to_string().contains("ghost"), "got: {err}");
    }

    #[test]
    fn context_auto_lifecycle_bind_calls_helpers_in_declaration_order() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            #[accounts(auto_lifecycle)]
            pub struct Lifecycle<'info> {
                #[account(mut)]
                pub payer: Signer<'info>,

                #[account(init, payer = payer, space = FirstState::INIT_SPACE)]
                pub first: InitAccount<'info, FirstState>,

                #[account(realloc = SecondState::NEW_LEN, realloc_payer = payer, realloc_zero = true)]
                pub second: Account<'info, SecondState>,

                #[account(close = payer)]
                pub third: Account<'info, ThirdState>,

                pub system_program: Program<'info, System>,
            }
        };

        let derived = expand_for_derive(item).expect("derive expand ok");
        let s = derived.to_string();
        let init_idx = s
            .find("__hopper_bound . __hopper_init_first")
            .expect("bind should create first");
        let realloc_idx = s
            .find("__hopper_bound . realloc_second")
            .expect("auto lifecycle should call realloc_second in bind");
        let close_idx = s
            .find("__hopper_bound . close_third")
            .expect("auto lifecycle should call close_third in bind");
        assert!(
            init_idx < realloc_idx && realloc_idx < close_idx,
            "auto lifecycle calls must follow field declaration order: {s}"
        );
    }

    /// `init` creates the account when the context binds. `manual` on a
    /// field leaves the creation to `ctx.init_<field>()`; the public helper
    /// of a field created at bind does nothing and is deprecated.
    #[test]
    fn init_creates_at_bind_unless_the_field_is_manual() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct Mixed<'info> {
                #[account(mut)]
                pub payer: Signer<'info>,

                #[account(init, payer = payer, space = AutoState::INIT_SPACE)]
                pub auto_state: InitAccount<'info, AutoState>,

                #[account(init, payer = payer, space = ExplicitState::INIT_SPACE, manual)]
                pub explicit_state: InitAccount<'info, ExplicitState>,

                pub system_program: Program<'info, System>,
            }
        };

        let s = expand_for_derive(item)
            .expect("derive expand ok")
            .to_string();
        assert!(
            s.contains(
                ":: hopper :: __runtime :: __hopper_named_try ! (\"Mixed.auto_state failed: init\" , __hopper_bound . __hopper_init_auto_state ()) ;"
            ),
            "an init field is created at bind, under its name: {s}"
        );
        assert!(
            !s.contains("__hopper_bound . __hopper_init_explicit_state"),
            "a manual field is not: {s}"
        );
        let compact: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        let auto_public = compact
            .find("pubfninit_auto_state(&self)")
            .expect("the field created at bind keeps its public helper");
        let deprecated = compact[..auto_public]
            .rfind("#[deprecated(")
            .expect("and the helper is deprecated");
        assert!(
            !compact[deprecated..auto_public].contains("pubfn"),
            "the deprecation sits on that helper: {compact}"
        );
        assert!(
            compact.contains("pubfninit_explicit_state(&self)->::core::result::Result<(),::hopper::__runtime::ProgramError>{self.__hopper_init_explicit_state()}"),
            "the manual field's helper creates the account: {compact}"
        );
    }

    /// `manual_lifecycle` on the context opts every field out at once.
    #[test]
    fn manual_lifecycle_leaves_every_creation_to_the_handler() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            #[accounts(manual_lifecycle)]
            pub struct Open<'info> {
                #[account(mut)]
                pub payer: Signer<'info>,
                #[account(init, payer = payer, space = 64)]
                pub first: InitAccount<'info, Note>,
                #[account(init_if_needed, payer = payer, space = 64)]
                pub second: Account<'info, Note>,
                pub system_program: Program<'info, System>,
            }
        };
        let s = expand_for_derive(item)
            .expect("derive expand ok")
            .to_string();
        assert!(!s.contains("__hopper_bound . __hopper_init_"), "{s}");
        assert!(!s.contains("deprecated"), "{s}");
    }

    #[test]
    fn held_fields_validate_once_and_bind_through_the_hold() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct Tally<'info> {
                pub authority: Signer<'info>,
                pub config: State<'info, AuditState>,
                pub counter: StateMut<'info, AuditState>,
                pub spare: Option<StateMut<'info, AuditState>>,
            }
        };

        let s = expand_for_derive(item)
            .expect("derive expand ok")
            .to_string();
        assert!(
            s.contains("check_loadable :: < AuditState > ()"),
            "a held field keeps the validator's layout check: {s}"
        );
        // A field held for writing tests "writable" and "unborrowed" in one
        // compare, and its layout check does not test the borrow again. A
        // field held for reading, and an optional one, keep the plain pair.
        let counter = fn_window(&s, "validate_counter");
        assert!(
            counter
                .matches("check_writable_unborrowed_packed ()")
                .count()
                == 1
                && !counter.contains("check_writable_unborrowed ()")
                && counter.contains("check_loadable_unborrowed :: < AuditState > ()")
                && !counter.contains("expect_signer_writable"),
            "{counter}"
        );
        let config = fn_window(&s, "validate_config");
        assert!(
            config.contains("check_loadable :: < AuditState > ()")
                && !config.contains("unborrowed"),
            "{config}"
        );
        let spare = fn_window(&s, "validate_spare");
        assert!(
            spare.contains("expect_signer_writable (false , true)")
                && spare.contains("check_loadable :: < AuditState > ()")
                && !spare.contains("unborrowed"),
            "{spare}"
        );
        assert!(
            s.contains(":: hopper :: prelude :: State :: hold_validated"),
            "State binds through the shared hold: {s}"
        );
        assert!(
            s.contains(":: hopper :: prelude :: StateMut :: hold_validated"),
            "StateMut binds through the exclusive hold: {s}"
        );
        assert!(
            !s.contains("Account :: new_unchecked"),
            "no held field binds as an on-demand handle: {s}"
        );
        // `StateMut` implies `mut`: `counter` and `spare` are the mutable
        // accounts, `config` is not.
        assert!(
            s.contains("MUTABLE_ACCOUNT_COUNT : usize = 2usize"),
            "StateMut implies mut: {s}"
        );
        assert!(
            s.contains("__HOPPER_HOLDS_EXCLUSIVE : bool = true"),
            "the context reports its exclusive hold: {s}"
        );
        assert!(
            s.contains("__HOPPER_EMBEDDABLE : bool = false"),
            "a context with held fields is not embeddable: {s}"
        );
    }

    #[test]
    fn a_read_only_hold_reports_no_exclusive_hold() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct Quote<'info> {
                pub config: State<'info, AuditState>,
                #[account(mut)]
                pub ledger: Account<'info, AuditState>,
            }
        };

        let s = expand_for_derive(item)
            .expect("derive expand ok")
            .to_string();
        assert!(s.contains("__HOPPER_HOLDS_EXCLUSIVE : bool = false"), "{s}");
        assert!(s.contains("MUTABLE_ACCOUNT_COUNT : usize = 1usize"), "{s}");
        assert!(s.contains("Account :: new_unchecked"), "{s}");
    }

    /// A field's seeds are written once. `sign_as_<field>` rebuilds them,
    /// appends the bump gathered at bind, and hands a closure the signer; a
    /// `StateMut` field is lent for the call.
    #[test]
    fn a_seeded_field_gets_a_signer_built_from_its_own_seeds() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct Pay<'info> {
                pub owner: Signer<'info>,
                #[account(seeds = [b"vault", owner.address().as_array()], bump = stored)]
                pub vault: StateMut<'info, AuditState>,
                #[account(seeds = [b"authority", vault.address().as_array()], bump)]
                pub authority: UncheckedAccount<'info>,
                #[account(seeds = [b"theirs"], bump, seeds::program = OTHER)]
                pub foreign: UncheckedAccount<'info>,
                #[account(seeds = [b"maybe"], bump)]
                pub maybe: Option<UncheckedAccount<'info>>,
            }
        };
        let s = expand_for_derive(item).expect("expands").to_string();

        // The plain PDA: `&self`, and a closure over the signer array.
        let plain = s
            .split("fn sign_as_authority")
            .nth(1)
            .expect("sign_as_authority is emitted");
        let plain = plain.split("pub fn ").next().unwrap();
        assert!(plain.contains("& self"), "{plain}");
        assert!(
            plain.contains("let vault = self . ctx . account (__HOPPER_BASE + 1usize) ?"),
            "the seed's sibling is bound from the context: {plain}"
        );
        assert!(
            plain.contains("let __hopper_bump = [self . bumps . authority]"),
            "{plain}"
        );
        assert!(
            plain.contains("as_ref (& (b\"authority\"))")
                && plain.contains("as_ref (& (vault . address () . as_array ()))")
                && plain.contains("Seed :: from (& __hopper_bump [..])"),
            "the declared seeds in order, then the bump: {plain}"
        );

        // The held PDA: `&mut self`, lent, with the view and the state.
        let held = s
            .split("fn sign_as_vault")
            .nth(1)
            .expect("sign_as_vault is emitted");
        let held = held.split("pub fn ").next().unwrap();
        assert!(held.contains("& mut self"), "{held}");
        assert!(held.contains("& AuditState"), "{held}");
        assert!(
            held.contains("self . accounts . vault . lend (| __hopper_account , __hopper_state |"),
            "{held}"
        );

        // Another program's PDA cannot be signed for, and an optional slot
        // may hold nothing.
        assert!(!s.contains("fn sign_as_foreign"), "{s}");
        assert!(!s.contains("fn sign_as_maybe"), "{s}");
    }

    /// `close = target` on a `StateMut` field has no accessor to call from
    /// the handler, where the account is still held. It becomes a statement
    /// of `close_held`, which the dispatcher runs after the handler.
    #[test]
    fn a_held_field_closes_after_the_handler() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct Settle<'info> {
                #[account(mut)]
                pub payer: Signer<'info>,
                #[account(close = payer)]
                pub state: StateMut<'info, AuditState>,
                #[account(mut, close = payer)]
                pub ledger: Account<'info, AuditState>,
            }
        };
        let s = expand_for_derive(item)
            .expect("close on a StateMut field expands")
            .to_string();

        assert!(s.contains("CLOSES_HELD : bool = true"), "{s}");
        // The held field: one statement in `close_held`, no accessor.
        assert!(!s.contains("fn close_state"), "{s}");
        let exit = s
            .split("pub fn close_held")
            .nth(1)
            .expect("close_held is emitted");
        let exit = exit.split("pub fn ").next().unwrap();
        assert_eq!(exit.matches("hopper_close !").count(), 1, "{exit}");
        assert!(
            exit.contains("ctx . account (__HOPPER_BASE + 1usize) ?"),
            "the held account is slot 1: {exit}"
        );
        assert!(
            exit.contains("ctx . account (__HOPPER_BASE + 0usize) ?"),
            "the recipient is slot 0: {exit}"
        );
        // The per-access field keeps its explicit accessor.
        assert!(s.contains("fn close_ledger"), "{s}");

        let plain: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct Touch<'info> {
                pub state: StateMut<'info, AuditState>,
            }
        };
        let s = expand_for_derive(plain).expect("expands").to_string();
        assert!(s.contains("CLOSES_HELD : bool = false"), "{s}");
    }

    #[test]
    fn held_fields_refuse_what_needs_the_borrow_released() {
        // Each case: the field, what the error says is wrong, and the
        // wrapper it names to declare instead.
        let cases: [(TokenStream, &str, &str); 8] = [
            (
                // A read hold cannot be resized: the answer is the write
                // hold, which the context sizes before it holds it.
                quote! {
                    #[account(realloc = 64, realloc_payer = payer)]
                    pub state: State<'info, AuditState>,
                },
                "`realloc` changes the account",
                "Declare the field `StateMut<'info, T>`",
            ),
            (
                // An account the context creates has the length it is
                // created with.
                quote! {
                    #[account(init, payer = payer, space = 64, realloc = 96, realloc_payer = payer)]
                    pub state: StateMut<'info, AuditState>,
                },
                "its length is the one it is created with",
                "Give that length as `space = ..`",
            ),
            (
                // A read hold cannot be created: nothing could write it.
                quote! {
                    #[account(init, payer = payer, space = 64)]
                    pub state: State<'info, AuditState>,
                },
                "the instruction that creates an account writes it",
                "Declare the field `StateMut<'info, T>`",
            ),
            (
                // `manual` hands the creation to the handler, which runs
                // after the hold was taken.
                quote! {
                    #[account(init, manual, payer = payer, space = 64)]
                    pub state: StateMut<'info, AuditState>,
                },
                "`manual` leaves the creation to the handler",
                "declare the field `InitAccount<'info, T>`",
            ),
            (
                // A token account is the token program's, not a layout.
                quote! {
                    #[account(init, payer = payer, token::mint = payer, token::authority = payer)]
                    pub state: StateMut<'info, AuditState>,
                },
                "create an account of the token program",
                "Declare the field `UncheckedAccount<'info>`",
            ),
            (
                quote! { #[account(zero)] pub state: StateMut<'info, AuditState>, },
                "`zero` stamps the layout after the context is bound",
                "Declare the field `Account<'info, T>`",
            ),
            (
                // `close` on a read hold: the answer is the write hold.
                quote! { #[account(mut, close = payer)] pub state: State<'info, AuditState>, },
                "`close` empties the account",
                "Declare the field `StateMut<'info, T>`",
            ),
            (
                quote! { #[account(dup = payer)] pub state: StateMut<'info, AuditState>, },
                "a held account admits no second borrow",
                "Declare the field `Account<'info, T>`",
            ),
        ];

        for (field, expected, instead) in cases {
            let item: TokenStream = quote! {
                #[derive(Accounts)]
                pub struct Held<'info> {
                    #[account(mut)]
                    pub payer: Signer<'info>,
                    #field
                    pub system_program: Program<'info, System>,
                }
            };
            let message = expand_for_derive(item)
                .expect_err("a held field cannot carry this attribute")
                .to_string();
            assert!(
                message.contains(expected),
                "expected `{expected}` in: {message}"
            );
            assert!(
                message.contains(instead),
                "the error names the wrapper to declare instead: {message}"
            );
        }
    }

    /// A `StateMut` field the context creates: the creation runs before
    /// the bound accounts are built, the field is built by holding what
    /// was created, and the handler gets no creation call.
    #[test]
    fn a_created_state_mut_is_created_before_it_is_held() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            #[instruction(bump: u8)]
            pub struct Open<'info> {
                #[account(mut)]
                pub payer: Signer<'info>,

                pub config: StateMut<'info, AuditState>,

                #[account(init, payer = payer, seeds = [b"audit", payer], bump = bump)]
                pub state: StateMut<'info, AuditState>,

                pub system_program: Program<'info, System>,
            }
        };
        let s = expand_for_derive(item).expect("expands").to_string();

        // The creation is a method of the creator value, not of the bound
        // context, and bind calls it with the instruction arguments.
        let creator = s
            .find("struct __HopperOpenCreator")
            .expect("the creator value is emitted");
        assert!(
            s[creator..].contains("fn __hopper_init_state (& self , bump : u8)"),
            "{s}"
        );
        let call = s
            .find(
                "__hopper_named_try ! (\"Open.state failed: init\" , __hopper_creator . __hopper_init_state (bump)) ;",
            )
            .expect("bind creates the account");
        assert!(!s.contains("__hopper_bound . __hopper_init_state"), "{s}");

        // Created first, then every hold: the one on the account another
        // field already holds, and the one on the account just created.
        let held = s[call..]
            .find(":: hopper :: prelude :: StateMut :: hold_validated")
            .expect("the existing account is held after the creation");
        let created = s[call..]
            .find(":: hopper :: prelude :: StateMut :: hold_created")
            .expect("the created account is held");
        assert!(held < created, "holds follow field order: {s}");

        // Nothing for the handler to call, and nothing that loads the
        // account a second time.
        assert!(!s.contains("fn init_state"), "{s}");
        assert!(!s.contains("fn init_state_with"), "{s}");
    }

    /// Every generated check runs under the name a program built with
    /// `check-logs` logs when the check refuses: the context, the field and
    /// the rule as the context spells it.
    #[test]
    fn every_check_carries_the_name_it_logs() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct Settle<'info> {
                pub keeper: Signer<'info>,

                #[account(mut, has_one = keeper, constraint = ledger.open != 0)]
                pub ledger: Account<'info, AuditState>,
            }
        };
        let s = expand_for_derive(item).expect("expands").to_string();

        let keeper = fn_window(&s, "validate_keeper");
        assert!(
            keeper.contains("__runtime :: __hopper_named ! (\"Settle.keeper failed: signer\" ,"),
            "{keeper}"
        );
        let ledger = fn_window(&s, "validate_ledger");
        for rule in [
            "mut",
            "owner and layout",
            "has_one = keeper",
            "constraint #0",
        ] {
            let name = format!("__hopper_named ! (\"Settle.ledger failed: {rule}\" ,");
            assert!(ledger.contains(&name), "{rule}: {ledger}");
        }
        // Each mark was folded into the check after it.
        assert!(!s.contains(CHECK_NAME_MARK), "{s}");
    }

    /// A seed check binds the bump it proved and the validator returns it,
    /// so the name goes around the value and the binding stays outside.
    #[test]
    fn a_seed_check_is_named_around_the_bump_it_binds() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct Tune<'info> {
                pub keeper: Signer<'info>,

                #[account(mut, seeds = [b"beacon", keeper], bump)]
                pub beacon: Account<'info, AuditState>,
            }
        };
        let s = expand_for_derive(item).expect("expands").to_string();
        assert!(
            s.contains(
                "let __hopper_validated_bump : u8 = :: hopper :: __runtime :: \
                 __hopper_named_value ! (\"Tune.beacon failed: seeds\" ,"
            ),
            "{s}"
        );
        assert!(!s.contains(CHECK_NAME_MARK), "{s}");
    }

    /// The fold itself: a statement is wrapped whole, the one `let` of the
    /// bump is wrapped around its value, and a longer check that binds the
    /// bump is passed through.
    #[test]
    fn a_mark_names_the_check_after_it() {
        let marker = format_ident!("{}", CHECK_NAME_MARK);
        let mark = |name: &str| quote! { #marker #name };
        let folded = name_checks(vec![
            quote! { unmarked()?; },
            mark("A.b failed: signer"),
            quote! { ctx.account(0)?.check_signer()?; },
            mark("A.b failed: owner and layout"),
            quote! { let view = ctx.account(0)?; view.check_owned_by(ctx.program_id())?; },
            mark("A.b failed: seeds"),
            quote! { let __hopper_validated_bump: u8 = { prove()? }; },
            mark("A.b failed: seeds"),
            quote! { let view = ctx.account(0)?; let __hopper_validated_bump: u8 = view.prove()?; },
        ]);
        let folded: Vec<String> = folded.iter().map(ToString::to_string).collect();
        assert_eq!(folded.len(), 5, "{folded:?}");
        assert_eq!(folded[0], "unmarked () ? ;");
        assert_eq!(
            folded[1],
            ":: hopper :: __runtime :: __hopper_named ! (\"A.b failed: signer\" , \
             { ctx . account (0) ? . check_signer () ? ; }) ;"
        );
        assert!(
            folded[2].starts_with(
                ":: hopper :: __runtime :: __hopper_named ! (\"A.b failed: owner and layout\" , { let view"
            ),
            "{}",
            folded[2]
        );
        assert_eq!(
            folded[3],
            "let __hopper_validated_bump : u8 = :: hopper :: __runtime :: __hopper_named_value ! \
             (\"A.b failed: seeds\" , { { prove () ? } }) ;"
        );
        assert_eq!(
            folded[4],
            "let view = ctx . account (0) ? ; let __hopper_validated_bump : u8 = view . prove () ? ;"
        );
    }

    /// `bind` and `validate` are copy 0 of bodies that are generic over a
    /// site number, and `#[program]` asks for another copy per handler.
    /// Everything a copy calls that would otherwise be shared carries the
    /// same number: the validation, an embedded context's, and the value
    /// that creates or sizes a held field.
    #[test]
    fn bind_and_validate_are_one_copy_of_a_body_made_per_handler() {
        fn flat(text: &str) -> String {
            text.split_whitespace().collect()
        }

        // A context another could embed keeps the `_at` surface.
        let leaf = expand_for_derive(quote! {
            #[derive(Accounts)]
            pub struct Mark<'info> {
                pub keeper: Signer<'info>,
                pub tally: Account<'info, AuditState>,
            }
        })
        .expect("expands")
        .to_string();
        assert!(
            flat(fn_window(&leaf, "bind_at"))
                .contains("Self::__hopper_bind_sited_at::<__HOPPER_BASE,0>(ctx)"),
            "{leaf}"
        );
        // A bind anyone can call gives up the entry proof first, because a
        // gate may have been installed by hand ahead of it. The body the
        // dispatcher calls does not.
        assert!(
            flat(fn_window(&leaf, "bind_at")).contains(
                "ctx.forget_entry_proof();Self::__hopper_bind_sited_at::<__HOPPER_BASE,0>(ctx)"
            ),
            "{leaf}"
        );
        assert_eq!(leaf.matches("forget_entry_proof").count(), 1, "{leaf}");
        assert!(
            flat(fn_window(&leaf, "validate_at"))
                .contains("Self::__hopper_validate_sited_at::<__HOPPER_BASE,0>(ctx)"),
            "{leaf}"
        );
        assert!(
            flat(fn_window(&leaf, "__hopper_bind_sited <"))
                .contains("Self::__hopper_bind_sited_at::<0,__HOPPER_SITE>(ctx)"),
            "{leaf}"
        );
        assert!(
            flat(fn_window(&leaf, "__hopper_bind_sited_at"))
                .contains("Self::__hopper_gather_sited_at::<__HOPPER_BASE,__HOPPER_SITE>(ctx)?"),
            "{leaf}"
        );
        assert!(
            flat(fn_window(&leaf, "__hopper_gather_sited_at"))
                .contains("Self::__hopper_validate_sited_at::<__HOPPER_BASE,__HOPPER_SITE>(ctx)?"),
            "{leaf}"
        );
        assert!(
            flat(fn_window(&leaf, "__hopper_bind_from"))
                .contains("Self::__hopper_bind_sited::<__HOPPER_SITE>(ctx)"),
            "{leaf}"
        );

        // One with arguments and a field sized at bind does not.
        let sized = expand_for_derive(quote! {
            #[derive(Accounts)]
            #[instruction(room: u16)]
            pub struct Reserve<'info> {
                #[account(mut)]
                pub payer: Signer<'info>,

                #[account(
                    realloc = 64 + room as usize * 8,
                    realloc_payer = payer,
                    realloc_zero = true,
                )]
                pub state: StateMut<'info, AuditState>,

                pub system_program: Program<'info, System>,
            }
        })
        .expect("expands")
        .to_string();
        assert!(
            flat(fn_window(&sized, "bind_with_args"))
                .contains("ctx.forget_entry_proof();Self::__hopper_bind_sited::<0>(ctx,room)"),
            "{sized}"
        );
        assert_eq!(sized.matches("forget_entry_proof").count(), 1, "{sized}");
        assert!(
            flat(fn_window(&sized, "validate_with_args"))
                .contains("Self::__hopper_validate_sited::<0>(ctx,room)"),
            "{sized}"
        );
        let body = flat(fn_window(&sized, "__hopper_bind_sited"));
        assert!(
            body.contains("Self::__hopper_validate_sited::<__HOPPER_SITE>(ctx,room)?"),
            "{body}"
        );
        assert!(
            flat(&sized)
                .contains("__HopperReserveCreator::<'_,'_,{__HOPPER_BASE},{__HOPPER_SITE}>{"),
            "{sized}"
        );
        assert!(
            flat(fn_window(&sized, "__hopper_bind_from"))
                .contains("Self::__hopper_bind_sited::<__HOPPER_SITE>(ctx,room)"),
            "{sized}"
        );

        // An embedded context is checked by the copy its outer asked for.
        let outer = expand_for_derive(quote! {
            #[derive(Accounts)]
            pub struct Outer<'info> {
                pub authority: Signer<'info>,
                #[composite]
                pub inner: Inner<'info>,
            }
        })
        .expect("expands")
        .to_string();
        assert!(
            flat(fn_window(&outer, "__hopper_validate_sited")).contains(
                "Inner::__hopper_validate_sited_at::<{__HOPPER_BASE+1usize},__HOPPER_SITE>(ctx)?"
            ),
            "{outer}"
        );
        assert!(
            flat(fn_window(&outer, "__hopper_bind_sited")).contains(
                "Inner::__hopper_gather_sited_at::<{__HOPPER_BASE+1usize},__HOPPER_SITE>(ctx)?"
            ),
            "{outer}"
        );
    }

    /// A `StateMut` field with `realloc`: the resize runs before the bound
    /// accounts are built, with the instruction arguments in scope, and the
    /// field is built by holding what was resized.
    #[test]
    fn a_resized_state_mut_is_sized_before_it_is_held() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            #[instruction(room: u16)]
            pub struct Reserve<'info> {
                #[account(mut)]
                pub payer: Signer<'info>,

                #[account(
                    realloc = 64 + room as usize * 8,
                    realloc_payer = payer,
                    realloc_zero = true,
                )]
                pub state: StateMut<'info, AuditState>,

                #[account(mut, realloc = 64, realloc_payer = payer, realloc_zero = true)]
                pub ledger: Account<'info, AuditState>,

                pub system_program: Program<'info, System>,
            }
        };
        let s = expand_for_derive(item).expect("expands").to_string();

        // The resize is a method of the creator value and takes the
        // instruction arguments its length may name.
        let creator = s
            .find("struct __HopperReserveCreator")
            .expect("the creator value is emitted");
        assert!(
            s[creator..].contains("fn __hopper_size_state (& self , room : u16)"),
            "{s}"
        );
        let sized = fn_window(&s, "__hopper_size_state");
        assert!(sized.contains("safe_realloc_bounded_inline"), "{sized}");
        assert!(sized.contains("required_len ()"), "{sized}");
        // The resize zero-fills what it adds. Neither the bind-time resize
        // nor the accessor of the borrowed field clears the bytes again.
        assert!(!s.contains("zero_appended"), "{s}");

        // Sized first, then held as an account that was resized.
        let call = s
            .find(
                "__hopper_named_try ! (\"Reserve.state failed: realloc\" , __hopper_creator . __hopper_size_state (room)) ;",
            )
            .expect("bind sizes the account");
        assert!(
            s[call..].contains(":: hopper :: prelude :: StateMut :: hold_resized"),
            "{s}"
        );
        assert!(
            !s[..call].contains(":: hopper :: prelude :: StateMut :: hold_resized"),
            "{s}"
        );

        // The handler has nothing to call on an account that is held, and
        // the field borrowed per access keeps its accessor.
        assert!(!s.contains("fn realloc_state"), "{s}");
        assert!(!s.contains("__hopper_bound . realloc_state"), "{s}");
        assert!(s.contains("fn realloc_ledger (& self)"), "{s}");
    }

    /// `init_if_needed` on a `StateMut` field keeps the checks an existing
    /// account has to pass, and holds it either way.
    #[test]
    fn an_existing_account_is_checked_before_a_created_or_kept_hold() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct Upsert<'info> {
                #[account(mut)]
                pub payer: Signer<'info>,

                #[account(init_if_needed, payer = payer, space = AuditState::ALLOC_SPACE)]
                pub state: StateMut<'info, AuditState>,

                pub system_program: Program<'info, System>,
            }
        };
        let s = expand_for_derive(item).expect("expands").to_string();
        let validator = fn_window(&s, "validate_state");
        assert!(
            validator.contains("check_loadable :: < AuditState >"),
            "an account that already holds data is checked as the layout: {validator}"
        );
        let create = fn_window(&s, "__hopper_init_state");
        assert!(
            create.contains("data_len () > 0"),
            "an account that already holds data is not created again: {create}"
        );
        assert!(
            s.contains(
                "__hopper_named_try ! (\"Upsert.state failed: init_if_needed\" , __hopper_creator . __hopper_init_state ()) ;"
            ),
            "{s}"
        );
        assert!(
            s.contains(":: hopper :: prelude :: StateMut :: hold_created"),
            "{s}"
        );
    }

    /// `manual_lifecycle` hands every creation to the handler, which a
    /// held field cannot wait for.
    #[test]
    fn manual_lifecycle_refuses_a_created_state_mut() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            #[accounts(manual_lifecycle)]
            pub struct Open<'info> {
                #[account(mut)]
                pub payer: Signer<'info>,

                #[account(init, payer = payer, space = 64)]
                pub state: StateMut<'info, AuditState>,

                pub system_program: Program<'info, System>,
            }
        };
        let message = expand_for_derive(item)
            .expect_err("a held field has to be created by the context")
            .to_string();
        assert!(
            message.contains("`manual_lifecycle` leaves every creation to the handler"),
            "{message}"
        );
        assert!(
            message.contains("declare the field `InitAccount<'info, T>`"),
            "{message}"
        );
    }

    #[test]
    fn init_if_needed_allows_empty_but_validates_nonempty_layout_before_binding() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct Upsert<'info> {
                #[account(mut)]
                pub payer: Signer<'info>,

                #[account(init_if_needed, payer = payer, space = AuditState::ALLOC_SPACE)]
                pub state: Account<'info, AuditState>,

                pub system_program: Program<'info, System>,
            }
        };

        let derived = expand_for_derive(item).expect("derive expand ok");
        let s = derived.to_string();
        assert!(
            s.contains("if __hopper_account . data_len () > 0"),
            "init_if_needed validation must branch on the existing data length: {s}"
        );
        assert!(
            s.contains("__hopper_account . check_loadable :: < AuditState > ()"),
            "nonempty init_if_needed accounts must be layout-checked before binding: {s}"
        );
        assert!(
            s.contains("Account :: new_unchecked"),
            "validated init_if_needed Account wrapper should still bind through the generated facade: {s}"
        );
    }

    #[test]
    fn external_account_wrapper_validates_without_hopper_layout() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct ReadOracle<'info> {
                pub oracle: ExternalAccount<'info, PythPrice>,
            }
        };

        let derived = expand_for_derive(item).expect("derive expand ok");
        let s = derived.to_string();
        assert!(
            s.contains("ExternalAccount :: < PythPrice > :: try_new"),
            "ExternalAccount fields must validate through their adapter: {s}"
        );
        assert!(
            s.contains("ExternalAccount :: new_unchecked"),
            "ExternalAccount fields must bind into the generated accounts facade: {s}"
        );
        assert!(
            !s.contains("load :: < PythPrice >"),
            "ExternalAccount must not be treated as a Hopper-header layout: {s}"
        );
    }

    #[test]
    fn strips_attribute_in_place() {
        let mut input: ItemStruct = parse_quote! {
            #[instruction(nonce: u64)]
            #[derive(Clone)]
            pub struct Keep {}
        };
        let _ = parse_instruction_attr(&mut input.attrs).expect("parse ok");
        // After parsing, the #[instruction(...)] attr is removed but
        // other outer attributes (#[derive(Clone)], etc.) are kept. // the emitted struct therefore retains whatever derives the
        // user declared.
        assert!(
            input
                .attrs
                .iter()
                .all(|a| !a.path().is_ident("instruction")),
            "instruction attr was not stripped"
        );
        assert!(
            input.attrs.iter().any(|a| a.path().is_ident("derive")),
            "non-instruction attrs must be preserved"
        );
    }

    #[test]
    fn rejects_positional_form() {
        // `#[instruction(u64)]` (positional, no name) is rejected because
        // seed / constraint expressions need a named binding to refer
        // to. Anchor accepts the positional form but the generated
        // code is harder to read and impossible to regenerate
        // consistently for client tooling.
        let mut input: ItemStruct = parse_quote! {
            #[instruction(u64)]
            pub struct Bad {}
        };
        let err = parse_instruction_attr(&mut input.attrs).expect_err("expected error");
        // The underlying syn error comes from the `:` parser failing
        // once it consumes the type without finding a colon.
        let _ = err;
    }

    // ── `@ CustomError` on constraints ────────
    //
    // Anchor lets a constraint name the error it raises:
    // `has_one = authority @ MyError::WrongAuth`,
    // `constraint = x == y @ MyError::Bad`, `address = k @ MyError::BadAddr`,
    // `owner = p @ MyError::BadOwner`, `token::mint = m @ MyError::BadMint`.
    // Hopper captures the trailing error and lowers it through `.into()`,
    // so an @-named error resolves against `#[hopper::error_code]`
    // invariant metadata instead of a generic Custom/InvalidAccountData
    // code.

    /// (a) `has_one` / `constraint` / `address` / `owner` / `token::mint`
    /// with `@ MyError::X` each emit that error path. We assert the
    /// generated tokens reference the named error and lower through
    /// `.into()`, and that the generic `Custom(0xC000)` fallback is gone
    /// for the guard that named its own error.
    #[test]
    fn at_error_binds_custom_errors_on_constraints() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct WithErrors<'info> {
                #[account(address = EXPECTED @ MyError::BadAddr)]
                pub cfg: AccountView<'info>,

                #[account(owner = ORACLE_OWNER @ MyError::BadOwner)]
                pub oracle: AccountView<'info>,

                #[account(token::mint = MINT @ MyError::BadMint)]
                pub token_acct: AccountView<'info>,

                #[account(
                    has_one = authority @ MyError::WrongAuth,
                    constraint = layout_ok @ MyError::Disabled,
                )]
                pub vault: Account<'info, VaultState>,

                pub authority: AccountView<'info>,
            }
        };
        let s = expand_for_derive(item)
            .expect("derive expand ok")
            .to_string();

        assert!(
            s.contains("MyError :: BadAddr"),
            "address @-error must be emitted: {s}"
        );
        assert!(
            s.contains("MyError :: BadOwner"),
            "owner @-error must be emitted: {s}"
        );
        assert!(
            s.contains("MyError :: BadMint"),
            "token::mint @-error must be emitted: {s}"
        );
        assert!(
            s.contains("MyError :: WrongAuth"),
            "has_one @-error must be emitted: {s}"
        );
        assert!(
            s.contains("MyError :: Disabled"),
            "constraint @-error must be emitted: {s}"
        );
        // Every @-error resolves through `.into()` so it can carry
        // invariant-tagged error_code metadata.
        assert!(
            s.contains(". into ()"),
            "@-errors must lower through .into(): {s}"
        );
        // The only `constraint` guard named its own error, so the generic
        // Custom fallback must not appear for it.
        assert!(
            !s.contains("Custom (0xc0_00"),
            "an @-named constraint replaces the generic Custom code: {s}"
        );
    }

    /// (b) Without `@`, the generic error paths are emitted byte-for-byte
    /// as before: `InvalidAccountData` for address/has_one, the
    /// `Custom(0xC000 | idx)` code for constraint, and never an
    /// `.into()`-bound custom error.
    #[test]
    fn constraints_without_at_keep_generic_errors_unchanged() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct NoErrors<'info> {
                #[account(address = EXPECTED)]
                pub cfg: AccountView<'info>,

                #[account(
                    has_one = authority,
                    constraint = layout_ok,
                )]
                pub vault: Account<'info, VaultState>,

                pub authority: AccountView<'info>,
            }
        };
        let s = expand_for_derive(item)
            .expect("derive expand ok")
            .to_string();

        assert!(
            s.contains(":: hopper :: __runtime :: ProgramError :: InvalidAccountData"),
            "address/has_one without @ keep the generic InvalidAccountData: {s}"
        );
        assert!(
            s.contains("Custom (0xc0_00"),
            "constraint without @ keeps the generic Custom(0xC000 | idx) code: {s}"
        );
        // No @-error anywhere means no custom-error binding leaked in.
        assert!(
            !s.contains("MyError"),
            "a constraint set with no @ must not reference any custom error: {s}"
        );
    }

    // ── `realloc::payer` / `realloc::zero` ────

    /// (c) The Anchor colon spelling `realloc::payer` / `realloc::zero`
    /// parses identically to the underscore `realloc_payer` /
    /// `realloc_zero`: the two contexts expand byte-for-byte the same.
    #[test]
    fn realloc_colon_matches_underscore_spelling() {
        let underscore: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct Grow<'info> {
                #[account(mut)]
                pub payer: Signer<'info>,

                #[account(realloc = NEW_LEN, realloc_payer = payer, realloc_zero = true)]
                pub data: AccountView<'info>,
            }
        };
        let colon: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct Grow<'info> {
                #[account(mut)]
                pub payer: Signer<'info>,

                #[account(realloc = NEW_LEN, realloc::payer = payer, realloc::zero = true)]
                pub data: AccountView<'info>,
            }
        };
        let a = expand_for_derive(underscore)
            .expect("underscore realloc expand ok")
            .to_string();
        let b = expand_for_derive(colon)
            .expect("colon realloc expand ok")
            .to_string();
        assert_eq!(
            a, b,
            "realloc::payer / realloc::zero must expand identically to realloc_payer / realloc_zero"
        );
    }

    /// (d) A full, pre-existing context that uses none of the new syntax
    /// still expands successfully and keeps every generic error path
    /// intact, the additive changes leave existing programs unchanged.
    #[test]
    fn existing_full_context_expands_unchanged() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct Settle<'info> {
                #[account(mut, signer)]
                pub authority: Signer<'info>,

                #[account(
                    mut,
                    has_one = authority,
                    constraint = layout_ok,
                    owner = PROGRAM_ID,
                )]
                pub vault: Account<'info, VaultState>,

                #[account(address = TREASURY)]
                pub treasury: AccountView<'info>,

                pub system_program: Program<'info, System>,
            }
        };
        let s = expand_for_derive(item)
            .expect("derive expand ok")
            .to_string();

        // Generic error surfaces are all present and no custom-error
        // binding was introduced.
        assert!(
            s.contains(":: hopper :: __runtime :: ProgramError :: InvalidAccountData"),
            "generic InvalidAccountData path must remain: {s}"
        );
        assert!(
            s.contains("Custom (0xc0_00"),
            "generic Custom constraint code must remain: {s}"
        );
        assert!(
            s.contains("check_owned_by (& (PROGRAM_ID)) ?"),
            "owner check without @ must stay a plain `?` propagation: {s}"
        );
        assert!(
            !s.contains("MyError") && !s.contains(". into ()"),
            "a context with no @ must not gain any custom-error binding: {s}"
        );
    }

    // ── Optional accounts (Anchor ≥ 0.26 `Option<...>` parity) ──────────
    //
    // Semantics under test: an absent optional account is passed as THE
    // PROGRAM'S OWN ID in its slot. Binding then yields `None` and skips
    // every check attached to the field; a present slot runs the exact
    // checks the required form emits and binds `Some(inner)`.

    /// Slice the expanded output down to one generated fn's body: from
    /// `fn <name>` to the next `fn ` occurrence. Scopes the containment
    /// assertions below to the validator under test instead of the whole
    /// expansion.
    fn fn_window<'a>(s: &'a str, fn_name: &str) -> &'a str {
        let needle = format!("fn {fn_name}");
        let start = s
            .find(&needle)
            .unwrap_or_else(|| panic!("missing `{needle}` in: {s}"));
        let tail = &s[start + needle.len()..];
        let end = tail.find("fn ").unwrap_or(tail.len());
        &s[start..start + needle.len() + end]
    }

    /// Every supported `Option<W>` wrapper form is recognized: the typed
    /// facade binds each optional slot through the one-address-compare
    /// presence gate (None when the slot carries the program id, Some
    /// otherwise), required fields never gain a gate, and the
    /// presence-aware accessor is emitted for optional fields only.
    #[test]
    fn optional_wrapper_forms_bind_none_or_some_per_slot_address() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct Route<'info> {
                pub payer: Signer<'info>,
                pub a: Option<Account<'info, VaultState>>,
                pub b: Option<Signer<'info>>,
                pub c: Option<UncheckedAccount<'info>>,
                pub d: Option<SystemAccount<'info>>,
                pub e: Option<Program<'info, System>>,
                pub f: Option<InterfaceAccount<'info, VaultState>>,
                pub g: Option<Interface<'info, VaultSpec>>,
                pub h: Option<ExternalAccount<'info, PythPrice>>,
            }
        };
        let s = expand_for_derive(item)
            .expect("derive expand ok")
            .to_string();

        for idx in 1..=8usize {
            let gate = format!(
                "match ctx . account (__HOPPER_BASE + {idx}usize) {{ :: core :: result :: Result :: {}",
                "Ok (__hopper_optional) if __hopper_optional . address () != ctx . program_id () =>"
            );
            assert!(
                s.contains(&gate),
                "missing facade presence gate for optional slot {idx}: {s}"
            );
        }
        assert!(
            s.contains("Option :: None"),
            "facade must bind None for an absent optional: {s}"
        );
        assert!(
            s.contains("Option :: Some"),
            "facade must bind Some for a present optional: {s}"
        );
        // The required signer at slot 0 must never be presence-gated.
        assert!(
            !s.contains(
                "if ctx . account (__HOPPER_BASE + 0usize) ? . address () == ctx . program_id ()"
            ),
            "required fields must not be presence-gated: {s}"
        );
        // Presence-aware accessor: optional fields only.
        assert!(
            s.contains("fn a_account_opt") && s.contains("fn h_account_opt"),
            "optional fields must get a `<field>_account_opt` accessor: {s}"
        );
        assert!(
            !s.contains("fn payer_account_opt"),
            "required fields must not get a `<field>_account_opt` accessor: {s}"
        );
    }

    #[test]
    fn owner_word_reuse_only_for_local_held_stored_bumps() {
        fn uses_words(ty: TokenStream, attrs: TokenStream) -> bool {
            let item = quote! {
                pub struct Lookup<'info> {
                    #[account(seeds = [b"entry"], #attrs)]
                    pub record: #ty,
                }
            };
            let text = expand_for_derive(item).unwrap().to_string();
            let used = text.contains("verify_pda_address_after_owner");
            let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
            assert_eq!(
                used,
                compact.contains("const__HOPPER_OWNER_WORDS:bool=false||<Entryas::hopper::__runtime::LayoutContract>::SEED_PARTS.is_empty();")
            );
            used
        }
        let stored = quote!(bump = stored);
        assert!(uses_words(quote!(State<'info, Entry>), stored.clone()));
        assert!(uses_words(quote!(StateMut<'info, Entry>), stored.clone()));
        assert!(!uses_words(quote!(Account<'info, Entry>), stored));
        assert!(!uses_words(
            quote!(State<'info, Entry>),
            quote!(bump = stored, seeds::program = OTHER)
        ));
        assert!(!uses_words(
            quote!(StateMut<'info, Entry>),
            quote!(seeds::stored)
        ));
        assert!(!uses_words(quote!(StateMut<'info, Entry>), quote!(bump)));
    }

    #[test]
    fn a_handler_s_holds_last_the_instruction_except_around_a_close() {
        fn scoped(item: TokenStream) -> (usize, usize, bool) {
            let text = expand_for_derive(item).unwrap().to_string();
            let flat: String = text.chars().filter(|c| !c.is_whitespace()).collect();
            (
                flat.matches("::hopper::prelude::State::__hopper_scoped(")
                    .count(),
                flat.matches("::hopper::prelude::StateMut::__hopper_scoped(")
                    .count(),
                flat.contains("let__hopper_scoped:bool="),
            )
        }
        // A shared and an exclusive hold, each kept to the end.
        let plain = quote! {
            pub struct Post<'info> {
                pub clerk: Signer<'info>,
                pub rules: State<'info, Rules>,
                pub ledger: StateMut<'info, Ledger>,
                pub archive: Account<'info, Ledger>,
            }
        };
        assert_eq!(scoped(plain), (1, 1, true));
        // A field that is closed is given back first, and so is the held
        // account its lamports go to. The third hold is kept.
        let closing = quote! {
            pub struct Settle<'info> {
                pub clerk: Signer<'info>,
                pub till: StateMut<'info, Till>,
                #[account(close = till)]
                pub ticket: StateMut<'info, Ticket>,
                pub ledger: StateMut<'info, Ledger>,
            }
        };
        assert_eq!(scoped(closing), (0, 1, true));
        // A field the bind resizes keeps a hold a drop gives back. The
        // shared hold beside it is kept to the end.
        let resizing = quote! {
            pub struct Widen<'info> {
                #[account(mut)]
                pub clerk: Signer<'info>,
                #[account(realloc = 96, realloc_payer = clerk, realloc_zero = true)]
                pub ledger: StateMut<'info, Ledger>,
                pub rules: State<'info, Rules>,
                pub system_program: Program<'info, System>,
            }
        };
        assert_eq!(scoped(resizing), (1, 0, true));
        // Nothing held, nothing to scope.
        let unheld = quote! {
            pub struct Glance<'info> {
                pub clerk: Signer<'info>,
                pub ledger: Account<'info, Ledger>,
            }
        };
        assert_eq!(scoped(unheld), (0, 0, false));
    }

    #[test]
    fn creation_frames_distinguish_seeded_and_scoped_binds() {
        fn eligible(options: TokenStream, attrs: TokenStream) -> (bool, bool) {
            let item = quote! {
                pub struct Register<'info> {
                    #[account(mut)]
                    pub funder: Signer<'info>,
                    #[account(init, payer = funder, #attrs)]
                    pub record: InitAccount<'info, Registration>,
                    pub system_program: Program<'info, System>,
                }
            };
            let s = expand(options, item).unwrap().to_string();
            let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
            (
                s.contains("const__HOPPER_SINGLE_CREATE:bool=true;"),
                s.contains("const__HOPPER_PLAIN_CREATE:bool=true;"),
            )
        }
        assert_eq!(eligible(quote!(), quote!(space = 72)), (true, true));
        assert_eq!(
            eligible(quote!(), quote!(seeds = [b"registration", funder], bump)),
            (true, false)
        );
        assert_eq!(
            eligible(quote!(strict_writes), quote!(space = 72)),
            (false, false)
        );
    }

    /// A seeded `init` writes the canonical bump it signed the creation
    /// with into the layout's `#[bump]` byte, through the probe that is a
    /// no-op for layouts without the marker; an unseeded `init` never
    /// touches a bump.
    #[test]
    fn seeded_init_writes_the_stored_bump_through_the_probe() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct Initialize<'info> {
                #[account(mut)]
                pub authority: Signer<'info>,

                #[account(
                    init,
                    payer = authority,
                    space = 64,
                    seeds = [b"config", authority.address().as_array()],
                    bump,
                )]
                pub config: InitAccount<'info, Config>,

                #[account(init, payer = authority, space = 64)]
                pub plain: InitAccount<'info, Config>,

                pub system_program: Program<'info, System>,
            }
        };
        let s = expand_for_derive(item)
            .expect("derive expand ok")
            .to_string();
        let compact =
            |window: &str| -> String { window.chars().filter(|c| !c.is_whitespace()).collect() };
        let seeded = compact(fn_window(&s, "__hopper_init_config"));
        assert!(
            seeded.contains("bump=::core::option::Option::Some(__hopper_bump)"),
            "seeded init must hand the bump it signed with to hopper_init!: {seeded}"
        );
        let plain = compact(fn_window(&s, "__hopper_init_plain"));
        assert!(
            plain.contains("bump=::core::option::Option::<u8>::None")
                && !plain.contains("__hopper_bump"),
            "an unseeded init has no bump to store: {plain}"
        );
    }

    fn seeded(seeds: TokenStream) -> Result<TokenStream> {
        expand_for_derive(quote! {
            #[derive(Accounts)]
            pub struct Seeded<'info> {
                pub authority: Signer<'info>,
                #[account(seeds = [#seeds], bump)]
                pub config: Account<'info, Config>,
            }
        })
    }

    #[test]
    fn fixed_program_and_literal_seeds_lower_to_a_constant_pda() {
        let expanded = expand_for_derive(quote! {
            #[derive(Accounts)]
            pub struct Fixed<'info> {
                #[account(seeds = [b"registry", b"v1"], bump, seeds::program = const { OTHER })]
                pub registry: UncheckedAccount<'info>,
                #[account(
                    seeds = [b"config"],
                    bump,
                    seeds::program = ::hopper::address!("11111111111111111111111111111111")
                )]
                pub config: Option<UncheckedAccount<'info>>,
            }
        })
        .unwrap()
        .to_string();
        for field in ["registry", "config"] {
            let validator = fn_window(&expanded, &format!("__hopper_validate_{field}_and_bump"));
            assert!(
                validator.contains("find_program_address_const"),
                "{validator}"
            );
            assert!(validator.contains("InvalidSeeds"), "{validator}");
            assert!(
                !validator.contains("find_canonical_bump_checked"),
                "{validator}"
            );
        }
        let gather = fn_window(&expanded, "__hopper_gather_bumps_at");
        assert!(gather.contains("find_program_address_const"), "{gather}");
        assert!(gather.contains("InvalidSeeds"), "{gather}");
        assert!(!gather.contains("find_canonical_bump_checked"), "{gather}");
        assert!(gather.contains("Option :: None"), "{gather}");
    }

    #[test]
    fn composite_bind_retains_the_result_of_the_inner_validation() {
        let expanded = expand_for_derive(quote! {
            #[derive(Accounts)]
            pub struct Outer<'info> {
                pub authority: Signer<'info>,
                #[composite]
                pub inner: Inner<'info>,
            }
        })
        .unwrap()
        .to_string();
        // The body of `bind` is the per-handler copy it forwards to.
        let bind = fn_window(&expanded, "__hopper_bind_sited");
        assert!(bind.contains("Inner :: __hopper_gather_sited_at"), "{bind}");
        assert!(
            !bind.contains("Inner :: __hopper_gather_bumps_at"),
            "{bind}"
        );
        assert!(
            bind.contains("__hopper_bumps . inner = __hopper_validated_bump_inner"),
            "{bind}"
        );

        let leaf = seeded(quote!(b"config")).unwrap().to_string();
        let fused = fn_window(&leaf, "__hopper_gather_sited_at");
        assert!(
            fused.contains("Self :: __hopper_validate_config_and_bump"),
            "{fused}"
        );
        assert!(
            fused.contains("__hopper_bumps . config = __hopper_validated_bump_config"),
            "{fused}"
        );
        assert!(!fused.contains("find_canonical_bump_checked"), "{fused}");
    }

    #[test]
    fn dynamic_program_seeds_and_explicit_bumps_keep_the_runtime_path() {
        for constraint in [
            quote!(seeds = [b"config"], bump),
            quote!(seeds = [b"config"], bump, seeds::program = other.address()),
            quote!(
                seeds = [other.address().as_array()],
                bump,
                seeds::program = const { OTHER }
            ),
            quote!(
                seeds = [b"config"],
                bump = 254u8,
                seeds::program = const { OTHER }
            ),
        ] {
            let expanded = expand_for_derive(quote! {
                #[derive(Accounts)]
                pub struct Dynamic<'info> {
                    pub other: UncheckedAccount<'info>,
                    #[account(#constraint)]
                    pub config: UncheckedAccount<'info>,
                }
            })
            .unwrap()
            .to_string();
            let validator = fn_window(&expanded, "__hopper_validate_config_and_bump");
            assert!(
                !validator.contains("find_program_address_const"),
                "{validator}"
            );
            assert!(
                validator.contains("find_canonical_bump_checked")
                    || validator.contains("verify_pda_address_checked"),
                "{validator}"
            );
        }
    }

    /// A seed whose literal length the runtime can never accept is a
    /// compile error at the seed, in every literal spelling.
    #[test]
    fn a_literal_seed_longer_than_32_bytes_is_refused() {
        for seeds in [
            quote!(b"0123456789abcdef0123456789abcdef0"),
            quote!("0123456789abcdef0123456789abcdef0".as_bytes()),
            quote!(&b"0123456789abcdef0123456789abcdef0"[..]),
            quote!(b"ok", &[0u8; 33]),
            quote!((b"0123456789abcdef0123456789abcdef0").as_ref()),
        ] {
            let error = seeded(seeds.clone()).expect_err("must refuse").to_string();
            assert!(
                error.contains("33 bytes") && error.contains("at most 32"),
                "{seeds}: {error}"
            );
        }
    }

    /// Exactly 32 bytes, and any seed whose length the expression does
    /// not decide, pass.
    #[test]
    fn seeds_within_the_limits_pass() {
        for seeds in [
            quote!(b"0123456789abcdef0123456789abcdef"),
            quote!(b"config", authority.address().as_array()),
            quote!(&[1u8, 2, 3], SOME_CONST, &[0u8; LEN]),
            quote!(
                b"a", b"b", b"c", b"d", b"e", b"f", b"g", b"h", b"i", b"j", b"k", b"l", b"m", b"n",
                b"o"
            ),
        ] {
            seeded(seeds.clone()).unwrap_or_else(|e| panic!("{seeds}: {e}"));
        }
    }

    /// Sixteen seeds leave no room for the bump.
    #[test]
    fn more_seeds_than_fit_next_to_the_bump_are_refused() {
        let error = seeded(quote!(
            b"a", b"b", b"c", b"d", b"e", b"f", b"g", b"h", b"i", b"j", b"k", b"l", b"m", b"n",
            b"o", b"p"
        ))
        .expect_err("must refuse")
        .to_string();
        assert!(
            error.contains("16 seeds") && error.contains("at most 16"),
            "{error}"
        );
    }

    /// An `init` field with a supplied bump is proven by its creation CPI:
    /// the validator hashes only when the account signs or holds data, and
    /// the hash it then runs is the out-of-line cold twin. A typed sibling
    /// with a supplied bump keeps the inline one-sha256 verify. (`init`
    /// under a custom `seeds::program` is refused by the derive, so there
    /// is no third shape.)
    #[test]
    fn init_with_supplied_bump_is_proven_by_the_creation_cpi() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            #[instruction(bump: u8, other_bump: u8)]
            pub struct Initialize<'info> {
                #[account(mut)]
                pub authority: Signer<'info>,

                #[account(
                    init,
                    payer = authority,
                    space = 32,
                    seeds = [b"counter", authority.address().as_array()],
                    bump = bump,
                )]
                pub counter: InitAccount<'info, Counter>,

                #[account(mut, seeds = [b"other"], bump = other_bump)]
                pub other: Account<'info, Counter>,

                pub system_program: Program<'info, System>,
            }
        };
        let s = expand_for_derive(item)
            .expect("derive expand ok")
            .to_string();
        let compact =
            |window: &str| -> String { window.chars().filter(|c| !c.is_whitespace()).collect() };

        let wrapper = compact(fn_window(&s, "validate_counter"));
        assert!(wrapper.contains("Self::__hopper_validate_counter_and_bump::<__HOPPER_BASE>("));
        let counter = compact(fn_window(&s, "__hopper_validate_counter_and_bump"));
        let writable = counter
            .find(".require_writable()?")
            .expect("init write guard");
        let empty = counter.find(".data_len()!=0").expect("init size guard");
        let signer = counter.find(".is_signer()").expect("signer path");
        assert!(writable < empty && empty < signer, "{counter}");
        assert_eq!(counter.matches(".require_writable()?").count(), 1);
        assert!(!counter.contains("expect_signer_writable"), "{counter}");
        // Plain `init` refuses an account that holds data where the field
        // is validated, and one that already signs where its seeds are.
        // The creation CPI proves every other address, so nothing is
        // derived or hashed here.
        assert!(
            counter.contains(
                "ifctx.account(__HOPPER_BASE+1usize)?.data_len()!=0{return::core::result::Result::Err(::hopper::__runtime::ProgramError::AccountAlreadyInitialized);}"
            ),
            "an account that holds data is refused at validation: {counter}"
        );
        assert!(
            counter.contains(
                "ifctx.account(__HOPPER_BASE+1usize)?.is_signer(){return::core::result::Result::Err(::hopper::__runtime::ProgramError::InvalidSeeds);}"
            ),
            "an account that already signs is refused: {counter}"
        );
        assert!(
            !counter.contains("verify_pda_address") && !counter.contains("__hopper_cold_bump"),
            "nothing is derived on the CPI-proven path: {counter}"
        );

        let other = compact(fn_window(&s, "__hopper_validate_other_and_bump"));
        assert!(
            other.contains("::hopper::pda::verify_pda_address(")
                && !other.contains("is_signer()||"),
            "a typed non-init field keeps the inline one-sha256 verify: {other}"
        );

        // `init_if_needed` takes an account that already holds data, where
        // no creation CPI runs, so that case derives too and is not refused.
        let needed: TokenStream = quote! {
            #[derive(Accounts)]
            #[instruction(bump: u8)]
            pub struct Open<'info> {
                #[account(mut)]
                pub authority: Signer<'info>,
                #[account(
                    init_if_needed,
                    payer = authority,
                    space = 32,
                    seeds = [b"counter", authority.address().as_array()],
                    bump = bump,
                )]
                pub counter: InitAccount<'info, Counter>,
                pub system_program: Program<'info, System>,
            }
        };
        let s = expand_for_derive(needed)
            .expect("derive expand ok")
            .to_string();
        let counter = compact(fn_window(&s, "__hopper_validate_counter_and_bump"));
        assert!(
            counter.contains("if__hopper_pda_view.is_signer()||__hopper_pda_view.data_len()!=0{"),
            "{counter}"
        );
        assert!(!counter.contains("AccountAlreadyInitialized"), "{counter}");
    }

    /// A trailing run of optional fields is not demanded by the count
    /// check, so an older client can omit it; an optional followed by a
    /// required field stays demanded, since a missing middle slot would
    /// shift the later bindings.
    #[test]
    fn trailing_optionals_lower_the_required_count() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct Tip<'info> {
                pub authority: Signer<'info>,
                #[account(mut)]
                pub jar: Account<'info, Jar>,
                #[account(mut)]
                pub referral: Option<Account<'info, Jar>>,
                pub bonus: Option<Signer<'info>>,
            }
        };
        let s = expand_for_derive(item)
            .expect("derive expand ok")
            .to_string();
        let compact: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        assert!(
            compact.contains("pubconstREQUIRED_ACCOUNT_COUNT:usize=(4usize)-2usize;"),
            "two trailing optionals are not required: {compact}"
        );
        assert!(
            compact.contains("ctx.require_accounts(__HOPPER_BASE+Self::REQUIRED_ACCOUNT_COUNT)?;"),
            "validation demands the required prefix only: {compact}"
        );
        assert!(
            compact.contains("matchctx.account(__HOPPER_BASE+2usize){::core::result::Result::Ok(__hopper_optional)if__hopper_optional.address()!=ctx.program_id()=>{"),
            "an optional gate treats a missing slot as absent: {compact}"
        );

        let middle: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct Middle<'info> {
                pub maybe: Option<Signer<'info>>,
                #[account(mut)]
                pub jar: Account<'info, Jar>,
            }
        };
        let s = expand_for_derive(middle)
            .expect("derive expand ok")
            .to_string();
        let compact: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        assert!(
            compact.contains("pubconstREQUIRED_ACCOUNT_COUNT:usize=(2usize)-0usize;"),
            "an optional before a required field stays demanded: {compact}"
        );
    }

    /// Two undeclared mutable roles are checked for aliasing first, with
    /// one pointer compare per pair; a `dup` declaration removes its pair.
    /// Optional pairs inspect the absence sentinel only after a collision
    /// or a missing slot, not on the successful distinctness path.
    #[test]
    fn mutable_slots_must_be_distinct_unless_declared() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct Move<'info> {
                #[account(mut)]
                pub from: Account<'info, Vault>,
                #[account(mut)]
                pub to: Account<'info, Vault>,
                pub authority: Signer<'info>,
                #[account(mut)]
                pub maybe: Option<Account<'info, Vault>>,
            }
        };
        let s = expand_for_derive(item)
            .expect("derive expand ok")
            .to_string();
        let compact: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        assert!(
            compact
                .contains("ctx.require_distinct_pair(__HOPPER_BASE+0usize,__HOPPER_BASE+1usize)?;"),
            "the two mutable required slots are checked directly: {compact}"
        );
        assert_eq!(
            compact.matches("require_distinct_pair").count(),
            3,
            "one required pair and two optional pairs, each checked once: {compact}"
        );
        for slot in ["0usize", "1usize"] {
            assert!(
                compact.contains(&format!(
                    "iflet::core::result::Result::Err(__hopper_alias_error)=ctx.require_distinct_pair(__HOPPER_BASE+{slot},__HOPPER_BASE+3usize)"
                )),
                "the optional pair uses the record comparison first: {compact}"
            );
        }
        assert!(
            compact.contains(
                "matchctx.account(__HOPPER_BASE+3usize){::core::result::Result::Ok(__hopper_optional)if__hopper_optional.address()!=ctx.program_id()"
            ),
            "the absence sentinel is inspected on failure: {compact}"
        );
        assert!(!compact.contains("require_distinct_slots"), "{compact}");

        let three: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct Sweep<'info> {
                #[account(mut)]
                pub a: Account<'info, Vault>,
                #[account(mut)]
                pub b: Account<'info, Vault>,
                #[account(mut)]
                pub c: Account<'info, Vault>,
            }
        };
        let s = expand_for_derive(three)
            .expect("derive expand ok")
            .to_string();
        let compact: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        assert!(
            compact.contains(
                "ctx.require_distinct_slots(&[(__HOPPER_BASE+0usize,__HOPPER_BASE+1usize),\
                 (__HOPPER_BASE+0usize,__HOPPER_BASE+2usize),\
                 (__HOPPER_BASE+1usize,__HOPPER_BASE+2usize)])?;"
            ),
            "three mutable slots share one loop over their three pairs: {compact}"
        );

        let declared: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct Same<'info> {
                #[account(mut)]
                pub from: Account<'info, Vault>,
                #[account(mut, dup = from)]
                pub to: Account<'info, Vault>,
            }
        };
        let s = expand_for_derive(declared)
            .expect("derive expand ok")
            .to_string();
        assert!(
            !s.contains("require_distinct_slots"),
            "a declared alias is not a pair: {s}"
        );
    }

    #[test]
    fn fixed_mutable_addresses_use_const_equality_before_alias_comparison() {
        let expanded = expand_for_derive(quote! {
            #[derive(Accounts)]
            pub struct Fixed<'info> {
                #[account(mut, address = ::hopper::address!("8hkhKL6AQzrpuKWrj4BkAnyxq6ywnFGUhWyoeL7JAymb"))]
                pub left: Account<'info, Vault>,
                #[account(mut, seeds = [b"right"], bump, seeds::program = const { ID })]
                pub right: Account<'info, Vault>,
            }
        })
        .unwrap()
        .to_string();
        let compact: String = expanded.chars().filter(|c| !c.is_whitespace()).collect();
        assert!(
            compact.contains("ifconst{letleft=")
                && compact.contains("letmuti=0;whilei<32")
                && compact.contains("equal}{ctx.require_distinct_pair("),
            "{compact}"
        );
        assert!(compact.contains("find_program_address_const"), "{compact}");

        // An ordinary Rust expression has not established a constant
        // address and must not participate in compile-time elimination.
        let expanded = expand_for_derive(quote! {
            #[derive(Accounts)]
            pub struct Dynamic<'info> {
                #[account(mut, address = key())]
                pub left: Account<'info, Vault>,
                #[account(mut, address = ::hopper::address!("8mfzTdZB1JA43QmNAMWfTfkj5GC9TJxJFveThi9tvK6J"))]
                pub right: Account<'info, Vault>,
            }
        })
        .unwrap()
        .to_string();
        assert!(!expanded.contains("let mut equal"), "{expanded}");
        assert!(expanded.contains("require_distinct_pair"), "{expanded}");
    }

    /// Two writable roles typed with different layouts keep their alias
    /// comparison only behind a compile-time test of the two header
    /// identities. Roles spelled with one type are compared as before.
    #[test]
    fn distinct_layouts_put_the_alias_comparison_behind_a_const_test() {
        let expanded = expand_for_derive(quote! {
            #[derive(Accounts)]
            pub struct Typed<'info> {
                #[account(mut)]
                pub vault: Account<'info, Vault>,
                #[account(mut)]
                pub ledger: Account<'info, Ledger>,
                #[account(mut)]
                pub other: Account<'info, Vault>,
            }
        })
        .unwrap()
        .to_string();
        let compact: String = expanded.chars().filter(|c| !c.is_whitespace()).collect();
        assert!(
            compact.contains(
                "ifconst{!::hopper::__runtime::layout::layouts_never_alias::<Vault,Ledger>()}\
                 {ctx.require_distinct_pair(__HOPPER_BASE+0usize,__HOPPER_BASE+1usize)?;}"
            ),
            "{compact}"
        );
        assert!(
            compact.contains(
                "ifconst{!::hopper::__runtime::layout::layouts_never_alias::<Ledger,Vault>()}\
                 {ctx.require_distinct_pair(__HOPPER_BASE+1usize,__HOPPER_BASE+2usize)?;}"
            ),
            "{compact}"
        );
        assert!(
            compact
                .contains("ctx.require_distinct_pair(__HOPPER_BASE+0usize,__HOPPER_BASE+2usize)?;"),
            "two roles of one type are compared unconditionally: {compact}"
        );
        assert_eq!(
            compact.matches("layouts_never_alias").count(),
            2,
            "{compact}"
        );
        // Each role hands its identity to an enclosing context's plan.
        assert_eq!(
            compact
                .matches("::hopper::__runtime::layout::alias_identity::<")
                .count(),
            3,
            "{compact}"
        );
    }

    /// A role that does not run the exact header check proves nothing: an
    /// account still to be stamped, and one with no Hopper layout.
    #[test]
    fn roles_without_the_exact_header_check_keep_the_alias_comparison() {
        let expanded = expand_for_derive(quote! {
            #[derive(Accounts)]
            pub struct Unproved<'info> {
                #[account(mut)]
                pub vault: Account<'info, Vault>,
                #[account(mut, zero)]
                pub fresh: Account<'info, Ledger>,
                #[account(mut)]
                pub raw: UncheckedAccount<'info>,
            }
        })
        .unwrap()
        .to_string();
        let compact: String = expanded.chars().filter(|c| !c.is_whitespace()).collect();
        assert!(!compact.contains("layouts_never_alias"), "{compact}");
        assert!(
            compact.contains(
                "ctx.require_distinct_slots(&[(__HOPPER_BASE+0usize,__HOPPER_BASE+1usize),\
                 (__HOPPER_BASE+0usize,__HOPPER_BASE+2usize),\
                 (__HOPPER_BASE+1usize,__HOPPER_BASE+2usize)])?;"
            ),
            "{compact}"
        );
        assert_eq!(
            compact
                .matches("::hopper::__runtime::layout::alias_identity::<")
                .count(),
            1,
            "only the plain typed role has an identity: {compact}"
        );
    }

    /// The load-bearing guarantee: EVERY check attached to an optional
    /// field (mut, owner, layout load, PDA seeds, has_one, constraint)
    /// lives INSIDE the presence gate, an absent optional performs one
    /// address compare and ZERO checks, a present one performs ALL of
    /// them, while the required sibling's validator carries the same
    /// checks with no gate.
    #[test]
    fn absent_optional_skips_every_check_present_runs_all_inside_the_gate() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct TipRoute<'info> {
                pub payer: Signer<'info>,

                #[account(
                    mut,
                    has_one = payer,
                    constraint = referral_enabled,
                    seeds = [b"referral"],
                    bump,
                )]
                pub referral: Option<Account<'info, RefState>>,

                #[account(mut, has_one = payer, constraint = referral_enabled)]
                pub vault: Account<'info, RefState>,
            }
        };
        let s = expand_for_derive(item)
            .expect("derive expand ok")
            .to_string();

        let gate = concat!(
            "match ctx . account (__HOPPER_BASE + 1usize) { :: core :: result :: Result :: ",
            "Ok (__hopper_optional) if __hopper_optional . address () != ctx . program_id () =>"
        );
        let w = fn_window(&s, "__hopper_validate_referral_and_bump");
        let gate_at = w
            .find(gate)
            .unwrap_or_else(|| panic!("optional validator missing the presence gate: {w}"));
        assert_eq!(
            w.matches(gate).count(),
            1,
            "absence must cost exactly one address compare: {w}"
        );
        for check in [
            "expect_signer_writable",      // mut
            "check_owned_by",              // default owner pin
            "load :: < RefState >",        // layout header load
            "find_canonical_bump_checked", // inferred bump must be canonical
            "layout . payer",              // has_one field read
            "referral_enabled",            // custom constraint expr
        ] {
            let at = w
                .find(check)
                .unwrap_or_else(|| panic!("optional validator missing `{check}`: {w}"));
            assert!(
                at > gate_at,
                "`{check}` must be INSIDE the presence gate: {w}"
            );
        }

        // The required sibling runs the same checks with no gate.
        let wv = fn_window(&s, "validate_vault");
        assert!(
            !wv.contains("!= ctx . program_id ()"),
            "required field must not be presence-gated: {wv}"
        );
        for check in [
            "expect_signer_writable",
            "check_owned_by",
            "load :: < RefState >",
            "layout . payer",
            "referral_enabled",
        ] {
            assert!(
                wv.contains(check),
                "required validator missing `{check}`: {wv}"
            );
        }

        assert!(
            w.contains("Option :: Some (__hopper_validated_bump)") && w.contains("Option :: None"),
            "the validator must return a bump only for a present account: {w}"
        );
        assert!(
            s.contains("pub referral : :: core :: option :: Option < u8 >"),
            "an absent PDA must not expose a synthetic bump: {s}"
        );
        assert!(
            s.contains("__hopper_bumps . referral = __hopper_validated_bump_referral"),
            "direct bind must reuse the verified bump: {s}"
        );
        let hook = fn_window(&s, "__hopper_gather_bumps_at");
        assert!(
            hook.contains(gate) && hook.contains("Option :: None"),
            "composite bump gathering must also skip absent accounts: {hook}"
        );
        assert!(
            s.contains("is optional: when the slot carries"),
            "VALIDATION_CHECKS must document the optional skip contract: {s}"
        );
    }

    /// `Option<AccountView>`, the raw-view spelling, is supported on
    /// the attribute/accessor path: its attribute checks are
    /// presence-gated and the presence-aware accessor is emitted. Raw
    /// views never participate in the typed `accounts` facade,
    /// optional or not.
    #[test]
    fn optional_raw_account_view_gates_attribute_checks() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct Raw<'info> {
                #[account(mut, owner = FEE_OWNER)]
                pub fee_sink: Option<AccountView<'info>>,

                #[signer]
                pub authority: AccountView<'info>,
            }
        };
        let s = expand_for_derive(item)
            .expect("derive expand ok")
            .to_string();

        let w = fn_window(&s, "validate_fee_sink");
        let gate = concat!(
            "match ctx . account (__HOPPER_BASE + 0usize) { :: core :: result :: Result :: ",
            "Ok (__hopper_optional) if __hopper_optional . address () != ctx . program_id () =>"
        );
        let gate_at = w
            .find(gate)
            .unwrap_or_else(|| panic!("raw-view optional missing the presence gate: {w}"));
        for check in ["expect_signer_writable", "check_owned_by (& (FEE_OWNER))"] {
            let at = w
                .find(check)
                .unwrap_or_else(|| panic!("raw-view optional missing `{check}`: {w}"));
            assert!(
                at > gate_at,
                "`{check}` must be INSIDE the presence gate: {w}"
            );
        }
        assert!(
            s.contains("fn fee_sink_account_opt"),
            "raw-view optional must get the presence-aware accessor: {s}"
        );
        // No opaque-layout misbinding: nothing loads a layout named
        // `Option`, and raw views never form the typed facade.
        assert!(
            !s.contains("load :: < Option") && !s.contains("check_loadable :: < Option"),
            "Option<AccountView> must not be treated as a layout type: {s}"
        );
        assert!(
            !s.contains("__hopper_accounts"),
            "raw-view fields never form the typed accounts facade: {s}"
        );
    }

    /// Nested `Option<Option<..>>` is a compile error with a clear
    /// message, a slot is either present or absent.
    #[test]
    fn nested_option_option_is_rejected() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct Bad<'info> {
                pub x: Option<Option<Signer<'info>>>,
            }
        };
        let err = expand_for_derive(item).expect_err("nested Option must be rejected");
        let msg = err.to_string();
        assert!(msg.contains("nested `Option<Option<...>>`"), "got: {msg}");
    }

    /// Optional fields cannot be lifecycle targets: every
    /// lifecycle keyword is rejected at expansion time with an error
    /// naming the limitation.
    #[test]
    fn optional_lifecycle_targets_are_rejected() {
        let cases: [(TokenStream, &str); 6] = [
            (
                quote! { #[account(init, payer = payer, space = RefState::LEN)] },
                "init",
            ),
            (
                quote! { #[account(init_if_needed, payer = payer, space = RefState::LEN)] },
                "init_if_needed",
            ),
            (quote! { #[account(zero)] }, "zero"),
            (quote! { #[account(mut, close = payer)] }, "close"),
            (
                quote! { #[account(realloc = RefState::LEN, realloc_payer = payer, realloc_zero = true)] },
                "realloc",
            ),
            (quote! { #[account(sweep = payer)] }, "sweep"),
        ];
        for (account_attr, kw) in cases {
            let item: TokenStream = quote! {
                #[derive(Accounts)]
                pub struct Bad<'info> {
                    #[account(mut)]
                    pub payer: Signer<'info>,

                    #account_attr
                    pub target: Option<Account<'info, RefState>>,

                    pub system_program: Program<'info, System>,
                }
            };
            let err = expand_for_derive(item)
                .expect_err(&format!("`{kw}` on an optional account must be rejected"));
            let msg = err.to_string();
            assert!(
                msg.contains(&format!("`{kw}` cannot target the optional account")),
                "{kw}: got {msg}"
            );
        }
    }

    /// `Option<InitAccount<...>>` is the type-directed spelling of a
    /// lifecycle target and is rejected the same way.
    #[test]
    fn optional_init_account_wrapper_is_rejected() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct Bad<'info> {
                pub target: Option<InitAccount<'info, RefState>>,
            }
        };
        let err = expand_for_derive(item).expect_err("Option<InitAccount> must be rejected");
        let msg = err.to_string();
        assert!(
            msg.contains("`Option<InitAccount<...>>` is not supported"),
            "got: {msg}"
        );
    }

    /// A plain layout type inside `Option<...>` is rejected with the
    /// actionable `Option<Account<'info, T>>` suggestion instead of
    /// silently binding as an opaque layout named `Option` (the
    /// pre-optional failure mode).
    #[test]
    fn optional_plain_layout_field_is_rejected() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct Bad<'info> {
                pub jar: Option<RefState>,
            }
        };
        let err = expand_for_derive(item).expect_err("Option<PlainLayout> must be rejected");
        let msg = err.to_string();
        assert!(
            msg.contains("unsupported `Option<...>` context field")
                && msg.contains("Option<Account<'info, T>>"),
            "got: {msg}"
        );
    }

    /// Segment lists project const offsets unconditionally; on an
    /// optional field they are rejected in favor of whole-account `mut`.
    #[test]
    fn optional_segment_lists_are_rejected() {
        let item: TokenStream = quote! {
            #[derive(Accounts)]
            pub struct Bad<'info> {
                #[account(mut(balance))]
                pub jar: Option<Account<'info, RefState>>,
            }
        };
        let err = expand_for_derive(item).expect_err("segment lists on optional must be rejected");
        let msg = err.to_string();
        assert!(
            msg.contains("segment lists are not supported on the optional"),
            "got: {msg}"
        );
    }

    /// Interaction rules that must stay STATIC in the face of runtime
    /// absence: an optional `mut` field still declares its strict_writes
    /// WriteRange and its lamport-set entry (the policy is compiled, not
    /// negotiated per-transaction; an absent account simply never
    /// writes), and the schema publishes `optional: true` with the INNER
    /// wrapper kind.
    #[test]
    fn optional_mut_keeps_static_write_set_and_publishes_schema_optionality() {
        let attr: TokenStream = quote! { strict_writes, lamports(referral) };
        let item: TokenStream = quote! {
            pub struct Pay<'info> {
                #[account(mut)]
                pub referral: Option<Account<'info, RefState>>,

                pub tipper: Option<Signer<'info>>,

                pub payer: Signer<'info>,
            }
        };
        let s = expand(attr, item).expect("expand ok").to_string();

        // strict_writes: the optional mut field's whole-account range is
        // still DECLARED at its slot index.
        assert!(
            s.contains("WriteRange :: whole_account (0u8)"),
            "optional mut field must still declare its static WriteRange: {s}"
        );
        // lamports(referral) + the whole-account `mut` implication both
        // resolve to slot 0 in the static lamport set.
        assert!(
            s.contains("__HOPPER_Pay_LAMPORT_ACCOUNTS : & [u8] = & [0u8]"),
            "optional field named in lamports(...) must stay in the static set: {s}"
        );
        // Schema: inner kind + optional: true for both wrapper shapes;
        // the required field publishes optional: false.
        assert!(
            s.contains("name : \"referral\" , kind : \"RefState\""),
            "Option<Account<T>> must publish the layout kind: {s}"
        );
        assert!(
            s.contains("name : \"tipper\" , kind : \"Signer\""),
            "Option<Signer> must publish the inner wrapper kind: {s}"
        );
        assert_eq!(
            s.matches("optional : true").count(),
            2,
            "exactly the two Option fields publish optional: true: {s}"
        );
        assert!(
            s.contains("optional : false"),
            "required fields keep optional: false: {s}"
        );
    }
}

// ── Lazy migration at bind (`migrate(from = Old, with = path)`) ────────
//
// Expansion-level pins for the typed cross-version migration crank: the
// parsed attribute emits the bind pre-step (and ONLY into bind, the
// read-only `validate()` never writes), `validate()`'s layout-header
// check lowers to the either-version form, and every illegal spelling /
// combination is a compile error with an actionable message.
#[cfg(test)]
mod migrate_attr_tests {
    use super::*;

    /// Slice the expanded output down to one generated fn's body: from
    /// `fn <name>` to the next `fn ` occurrence (same helper shape as the
    /// optional-accounts tests above).
    fn fn_window<'a>(s: &'a str, fn_name: &str) -> &'a str {
        let needle = format!("fn {fn_name}");
        let start = s
            .find(&needle)
            .unwrap_or_else(|| panic!("missing `{needle}` in: {s}"));
        let tail = &s[start + needle.len()..];
        let end = tail.find("fn ").unwrap_or(tail.len());
        &s[start..start + needle.len() + end]
    }

    /// The canonical migrating context used across these tests.
    fn touch_item() -> TokenStream {
        quote! {
            pub struct Touch<'info> {
                pub authority: Signer<'info>,

                #[account(mut, migrate(from = VaultV1, with = crate::migrations::v1_to_v2))]
                pub vault: Account<'info, VaultV2>,
            }
        }
    }

    /// `bind()` gains the pre-step, old-header probe on a scoped read
    /// borrow, then the typed in-place `migrate_layout`, spliced BEFORE
    /// the validation fragment, so validators see the upgraded account.
    /// `validate()` and the per-field validators never contain the
    /// migrate call: the read-only surface never writes.
    #[test]
    fn migrate_emits_the_bind_pre_step_before_validation() {
        let s = expand(TokenStream::new(), touch_item())
            .expect("expand ok")
            .to_string();

        let w = fn_window(&s, "__hopper_bind_sited");
        let migrate_at = w
            .find("migrate_layout :: < VaultV1 , VaultV2 , _ >")
            .unwrap_or_else(|| {
                panic!("bind must call the typed in-place migrate for (Old, New): {w}")
            });
        let validate_at = w
            .find("Self :: __hopper_validate_sited :: < __HOPPER_SITE > (ctx) ?")
            .unwrap_or_else(|| panic!("bind must still delegate to the validation: {w}"));
        assert!(
            migrate_at < validate_at,
            "the migration pre-step must run BEFORE bind's validation fragment: {w}"
        );
        // The probe is the FULL Old identity on a read borrow that is
        // scoped (inner block) so it drops before migrate_layout takes
        // its own exclusive borrow.
        assert!(
            w.contains("try_borrow ()"),
            "the old-header probe must use a read borrow: {w}"
        );
        assert!(
            w.contains(
                "< VaultV1 as :: hopper :: __runtime :: LayoutContract > :: validate_header"
            ),
            "the probe must be the FULL Old validate_header, never a partial sniff: {w}"
        );
        // Exactly one migrate call in the whole expansion: bind's
        // pre-step. Neither validate() nor any per-field validator may
        // carry it (they are the read-only surface).
        assert_eq!(
            s.matches("migrate_layout").count(),
            1,
            "migrate_layout must appear exactly once (bind's pre-step): {s}"
        );
        assert!(
            !fn_window(&s, "validate (").contains("migrate_layout"),
            "validate() must never write: {s}"
        );
    }

    /// `validate()`'s layout-header check for the migrate field lowers to
    /// the either-version form: valid New, or fully-valid Old that
    /// already fits the New shape ("would bind accept this set?"). Both
    /// arms are the complete `validate_header`; the plain `load::<New>`
    /// is replaced; the owner pin stays; anything that is neither
    /// version surfaces the New layout's own error.
    #[test]
    fn migrate_validate_lowers_the_either_version_header_check() {
        let s = expand(TokenStream::new(), touch_item())
            .expect("expand ok")
            .to_string();

        let w = fn_window(&s, "validate_vault");
        assert!(
            w.contains(
                "< VaultV2 as :: hopper :: __runtime :: LayoutContract > :: validate_header"
            ),
            "the New arm must be the full validate_header: {w}"
        );
        assert!(
            w.contains(
                "< VaultV1 as :: hopper :: __runtime :: LayoutContract > :: validate_header"
            ),
            "the Old arm must be the full validate_header: {w}"
        );
        assert!(
            w.contains("< VaultV2 as :: hopper :: __runtime :: LayoutContract > :: required_len"),
            "the Old arm must also require the allocation to fit the New shape: {w}"
        );
        assert!(
            w.contains("Err (__hopper_new_err)"),
            "neither-version accounts must surface the New layout's own error, unchanged: {w}"
        );
        assert!(
            !w.contains("load :: < VaultV2 >") && !w.contains("check_loadable :: < VaultV2 >"),
            "the plain New-only load must be replaced by the either-version check: {w}"
        );
        assert!(
            w.contains("check_owned_by"),
            "the owner pin is unchanged for migrate fields: {w}"
        );
        // The published check description documents the crank honestly.
        assert!(
            s.contains("lazy-migration source"),
            "VALIDATION_CHECKS must document the either-version acceptance: {s}"
        );
    }

    /// Both attribute forms, `#[hopper::context]` and
    /// `#[derive(Accounts)]`, share the expansion path, so both emit the
    /// pre-step and the either-version lowering.
    #[test]
    fn migrate_expands_in_both_attribute_forms() {
        let attr_form = expand(TokenStream::new(), touch_item())
            .expect("attr expand ok")
            .to_string();
        let derive_form = expand_for_derive(touch_item())
            .expect("derive expand ok")
            .to_string();
        for s in [&attr_form, &derive_form] {
            assert!(
                s.contains("migrate_layout :: < VaultV1 , VaultV2 , _ >"),
                "both forms must emit the bind pre-step: {s}"
            );
            assert!(
                s.contains(
                    "< VaultV1 as :: hopper :: __runtime :: LayoutContract > :: validate_header"
                ),
                "both forms must emit the either-version validate lowering: {s}"
            );
        }
    }

    /// A migrate context is NOT embeddable: the pre-step only runs in its
    /// own `bind()`, which an outer `#[composite]` bind never invokes, so
    /// embedding is refused at compile time (via the existing
    /// `__HOPPER_EMBEDDABLE` assertion) instead of silently skipping the
    /// crank.
    #[test]
    fn migrate_context_advertises_not_embeddable() {
        let s = expand(TokenStream::new(), touch_item())
            .expect("expand ok")
            .to_string();
        assert!(
            s.contains("__HOPPER_EMBEDDABLE : bool = false"),
            "a migrate context must refuse composite embedding: {s}"
        );
    }

    /// A migrate LEAF inside a composite CONTAINER is legal and cranks at
    /// its composite-aware flattened slot (`__HOPPER_BASE + const-sum`),
    /// the same expression the validators use.
    #[test]
    fn migrate_leaf_in_a_composite_container_uses_the_flattened_slot() {
        let item: TokenStream = quote! {
            pub struct Operate<'info> {
                pub payer: Signer<'info>,

                #[composite]
                pub check: VaultCheck<'info>,

                #[account(mut, migrate(from = VaultV1, with = crate::migrations::v1_to_v2))]
                pub vault: Account<'info, VaultV2>,
            }
        };
        let s = expand(TokenStream::new(), item)
            .expect("expand ok")
            .to_string();
        let w = fn_window(&s, "__hopper_bind_sited");
        assert!(
            w.contains("migrate_layout :: < VaultV1 , VaultV2 , _ >"),
            "the container's bind must carry the leaf's pre-step: {w}"
        );
        assert!(
            w.contains("account (__HOPPER_BASE + 1usize + VaultCheck :: ACCOUNT_COUNT)"),
            "the pre-step must address the composite-aware flattened slot: {w}"
        );
    }

    // ── Compile-error paths (every one actionable) ──────────────────────

    /// `migrate(...)` without `mut` on the same field is rejected: a
    /// migration writes.
    #[test]
    fn migrate_without_mut_is_rejected() {
        let item: TokenStream = quote! {
            pub struct Touch<'info> {
                #[account(migrate(from = VaultV1, with = crate::migrations::v1_to_v2))]
                pub vault: Account<'info, VaultV2>,
            }
        };
        let err = expand(TokenStream::new(), item).expect_err("migrate requires mut");
        let msg = err.to_string();
        assert!(msg.contains("requires `mut`"), "got: {msg}");
        assert!(msg.contains("rewrites the account bytes"), "got: {msg}");
    }

    /// Every lifecycle keyword is mutually exclusive with `migrate(...)`
    /// on one field: lifecycle attrs create/resize/drain the slot, a
    /// migration rewrites an existing old-layout account.
    #[test]
    fn migrate_lifecycle_combos_are_rejected() {
        let cases: [(TokenStream, &str); 6] = [
            (
                quote! { #[account(init, payer = payer, space = VaultV2::LEN, migrate(from = VaultV1, with = m))] },
                "init",
            ),
            (
                quote! { #[account(init_if_needed, payer = payer, space = VaultV2::LEN, migrate(from = VaultV1, with = m))] },
                "init_if_needed",
            ),
            (
                quote! { #[account(mut, zero, migrate(from = VaultV1, with = m))] },
                "zero",
            ),
            (
                quote! { #[account(mut, close = payer, migrate(from = VaultV1, with = m))] },
                "close",
            ),
            (
                quote! { #[account(mut, realloc = VaultV2::LEN, realloc_payer = payer, realloc_zero = true, migrate(from = VaultV1, with = m))] },
                "realloc",
            ),
            (
                quote! { #[account(mut, sweep = payer, migrate(from = VaultV1, with = m))] },
                "sweep",
            ),
        ];
        for (account_attr, kw) in cases {
            let item: TokenStream = quote! {
                pub struct Touch<'info> {
                    #[account(mut)]
                    pub payer: Signer<'info>,

                    #account_attr
                    pub vault: Account<'info, VaultV2>,

                    pub system_program: Program<'info, System>,
                }
            };
            let err = expand(TokenStream::new(), item)
                .expect_err(&format!("`{kw}` + migrate must be rejected"));
            let msg = err.to_string();
            assert!(
                msg.contains(&format!("cannot be combined with `{kw}`")),
                "{kw}: got {msg}"
            );
        }
    }

    /// `Option<..>` fields cannot migrate: an absent slot has nothing to
    /// rewrite.
    #[test]
    fn migrate_on_an_optional_field_is_rejected() {
        let item: TokenStream = quote! {
            pub struct Touch<'info> {
                #[account(mut, migrate(from = VaultV1, with = crate::migrations::v1_to_v2))]
                pub vault: Option<Account<'info, VaultV2>>,
            }
        };
        let err = expand(TokenStream::new(), item).expect_err("optional migrate must be rejected");
        let msg = err.to_string();
        assert!(
            msg.contains("cannot target the optional account"),
            "got: {msg}"
        );
    }

    /// A `#[composite]` field is a nested context, not an account slot:
    /// it cannot carry `migrate(...)` (or any `#[account(...)]`
    /// constraint), the existing composite guard fires.
    #[test]
    fn migrate_on_a_composite_field_is_rejected() {
        let item: TokenStream = quote! {
            pub struct Touch<'info> {
                #[composite]
                #[account(mut, migrate(from = VaultV1, with = crate::migrations::v1_to_v2))]
                pub check: VaultCheck<'info>,
            }
        };
        let err = expand(TokenStream::new(), item).expect_err("composite migrate must be rejected");
        let msg = err.to_string();
        assert!(msg.contains("cannot carry `#[account(...)]`"), "got: {msg}");
    }

    /// `InitAccount<..>` is the type-directed `init` spelling and is
    /// rejected like the attribute form.
    #[test]
    fn migrate_on_an_init_account_wrapper_is_rejected() {
        let item: TokenStream = quote! {
            pub struct Touch<'info> {
                #[account(mut, migrate(from = VaultV1, with = crate::migrations::v1_to_v2))]
                pub vault: InitAccount<'info, VaultV2>,
            }
        };
        let err =
            expand(TokenStream::new(), item).expect_err("InitAccount migrate must be rejected");
        let msg = err.to_string();
        assert!(
            msg.contains("cannot target `InitAccount<..>`"),
            "got: {msg}"
        );
    }

    /// Migration needs a Hopper layout to migrate INTO: role wrappers and
    /// raw views are rejected with the `Account<'info, NewLayout>` hint.
    #[test]
    fn migrate_on_a_non_layout_field_is_rejected() {
        for field_ty in [quote! { Signer<'info> }, quote! { AccountView }] {
            let item: TokenStream = quote! {
                pub struct Touch<'info> {
                    #[account(mut, migrate(from = VaultV1, with = crate::migrations::v1_to_v2))]
                    pub vault: #field_ty,
                }
            };
            let err =
                expand(TokenStream::new(), item).expect_err("non-layout migrate must be rejected");
            let msg = err.to_string();
            assert!(msg.contains("requires a Hopper layout field"), "got: {msg}");
        }
    }

    /// `from` naming the field's own layout is the compile-catchable form
    /// of a non-forward migration.
    #[test]
    fn migrate_from_the_same_layout_is_rejected() {
        let item: TokenStream = quote! {
            pub struct Touch<'info> {
                #[account(mut, migrate(from = VaultV2, with = crate::migrations::v1_to_v2))]
                pub vault: Account<'info, VaultV2>,
            }
        };
        let err = expand(TokenStream::new(), item).expect_err("same-type migrate must be rejected");
        let msg = err.to_string();
        assert!(
            msg.contains("migration source must be a different layout version"),
            "got: {msg}"
        );
    }

    /// Every malformed spelling names the expected shape so the fix is
    /// copy-pasteable.
    #[test]
    fn migrate_malformed_spellings_are_rejected_naming_the_shape() {
        let cases: [TokenStream; 5] = [
            // Missing `with`.
            quote! { #[account(mut, migrate(from = VaultV1))] },
            // Missing `from`.
            quote! { #[account(mut, migrate(with = crate::migrations::v1_to_v2))] },
            // Empty list.
            quote! { #[account(mut, migrate())] },
            // Bare word.
            quote! { #[account(mut, migrate)] },
            // Unknown key.
            quote! { #[account(mut, migrate(source = VaultV1, with = m))] },
        ];
        for account_attr in cases {
            let item: TokenStream = quote! {
                pub struct Touch<'info> {
                    #account_attr
                    pub vault: Account<'info, VaultV2>,
                }
            };
            let err = expand(TokenStream::new(), item)
                .expect_err("malformed migrate spelling must be rejected");
            let msg = err.to_string();
            assert!(
                msg.contains("migrate(from = OldLayout, with = path::to::transform)"),
                "the error must name the expected shape, got: {msg}"
            );
        }
        // `migrate = path` (name-value instead of a list) is also refused.
        let item: TokenStream = quote! {
            pub struct Touch<'info> {
                #[account(mut, migrate = v1_to_v2)]
                pub vault: Account<'info, VaultV2>,
            }
        };
        let err =
            expand(TokenStream::new(), item).expect_err("name-value migrate must be rejected");
        assert!(
            err.to_string()
                .contains("migrate(from = OldLayout, with = path::to::transform)"),
            "got: {err}"
        );
    }
}

#[cfg(test)]
mod composite_v2_tests {
    //! Composite v2: the container's options compose across the nesting
    //! boundary. These tests pin the composed lowering, rebased write
    //! ranges, const-expr synthetic slots, the spliced schema, and that
    //! the formerly-gated option combinations now expand.

    use super::*;

    /// Slice the expanded output down to one generated fn's body: from
    /// `fn <name>` to the next `fn ` occurrence.
    fn fn_window<'a>(s: &'a str, fn_name: &str) -> &'a str {
        let needle = format!("fn {fn_name}");
        let start = s
            .find(&needle)
            .unwrap_or_else(|| panic!("missing `{needle}` in: {s}"));
        let tail = &s[start + needle.len()..];
        let end = tail.find("fn ").unwrap_or(tail.len());
        &s[start..start + needle.len() + end]
    }

    /// Every composite-free context now publishes the hidden
    /// `__HOPPER_DECLARED_WRITE_RANGES` const, the splice source for an
    /// embedding outer, with LOCAL indices and assoc-const spellings,
    /// independent of `strict_writes` (no authority implied: the
    /// authority const stays empty without the opt-in).
    #[test]
    fn composite_free_context_publishes_declared_ranges_without_strict_writes() {
        let item: TokenStream = quote! {
            pub struct VaultCheck<'info> {
                pub authority: Signer<'info>,

                #[account(mut(balance))]
                pub vault: Account<'info, Vault>,
            }
        };
        let s = expand(TokenStream::new(), item)
            .expect("expand ok")
            .to_string();
        assert!(
            s.contains("pub const __HOPPER_DECLARED_WRITE_RANGES"),
            "the declared const must be emitted without strict_writes: {s}"
        );
        assert!(
            s.contains(
                "WriteRange :: new (1u8 , :: hopper :: hopper_core :: account :: HEADER_LEN \
                 as u32 + < Vault > :: BALANCE_OFFSET , < Vault > :: BALANCE_SIZE)"
            ),
            "the declared range must use local indices + assoc-const spellings: {s}"
        );
        // No strict_writes: the authority const stays empty and no
        // policy is installed.
        assert!(
            s.contains("__HOPPER_VaultCheck_WRITE_RANGES : & [:: hopper :: __runtime :: write_policy :: WriteRange] = & [] ;"),
            "without strict_writes the authority const must stay empty: {s}"
        );
        assert!(
            !s.contains("set_write_policy"),
            "no policy install without strict_writes: {s}"
        );
    }

    /// The v1 gate is gone: `strict_writes` on a composite container
    /// expands, and the authority const is the compile-time-composed
    /// array, outer leaves at flattened const-expr indices, the inner
    /// context spliced from its declared const with rebased indices.
    #[test]
    fn composite_strict_writes_composes_rebased_write_ranges() {
        let attr: TokenStream = quote! { strict_writes };
        let item: TokenStream = quote! {
            pub struct Guarded<'info> {
                #[account(mut)]
                pub ledger: Account<'info, Ledger>,

                #[composite]
                pub check: VaultCheck<'info>,

                #[account(mut(balance))]
                pub tail: Account<'info, Vault>,
            }
        };
        let s = expand(attr, item).expect("expand ok").to_string();

        // Length composes: outer leaf grants count 1 each, the composite
        // contributes the inner's full declared set.
        assert!(
            s.contains(
                "const __HOPPER_Guarded_WRITE_RANGES_LEN : usize = 0usize + 1usize \
                 + VaultCheck :: __HOPPER_DECLARED_WRITE_RANGES . len () + 1usize"
            ),
            "composed length must sum leaves and the inner declared set: {s}"
        );
        // Outer leaf BEFORE the composite keeps its flattened (== plain)
        // index as a const-expr cast.
        assert!(
            s.contains("WriteRange :: whole_account ((0usize) as u8)"),
            "pre-composite leaf must keep its flattened index: {s}"
        );
        // Outer leaf AFTER the composite is rebased past the inner block:
        // exact token match on the composed const-expr index.
        assert!(
            s.contains(
                "WriteRange :: new ((1usize + VaultCheck :: ACCOUNT_COUNT) as u8 , \
                 :: hopper :: hopper_core :: account :: HEADER_LEN as u32 \
                 + < Vault > :: BALANCE_OFFSET , < Vault > :: BALANCE_SIZE)"
            ),
            "post-composite leaf range must carry the rebased const-expr index: {s}"
        );
        // The splice loop rebases the inner's indices by the composite's
        // flattened base offset.
        assert!(
            s.contains("let __inner = VaultCheck :: __HOPPER_DECLARED_WRITE_RANGES"),
            "the inner declared const must be spliced: {s}"
        );
        assert!(
            s.contains("let __base : usize = 1usize")
                && s.contains("__r . account_index = __abs as u8"),
            "the splice must rebase inner indices by the flattened base: {s}"
        );
        // The installed policy reads the composed const (same single
        // source of truth as composite-free contexts; the trailing comma
        // is the install stmt's long-standing token shape).
        assert!(
            s.contains("WritePolicy :: new (__HOPPER_Guarded_WRITE_RANGES ,)"),
            "bind must install the composed set: {s}"
        );
        assert!(
            s.contains("= & __HOPPER_Guarded_WRITE_RANGES_ARR"),
            "the authority slice must point at the composed array: {s}"
        );
        // A container is not itself embeddable, so it publishes no
        // declared const of its own.
        assert!(
            !s.contains("__HOPPER_DECLARED_WRITE_RANGES :"),
            "a container must not publish a declared const: {s}"
        );
    }

    /// `strict_writes, lamports(...)` on a container: the lamport list is
    /// rendered at flattened const-expr indices and the two-dimension
    /// policy + gate install survive the composition.
    #[test]
    fn composite_lamports_renders_flattened_const_expr_indices() {
        let attr: TokenStream = quote! { strict_writes, lamports(fee_sink) };
        let item: TokenStream = quote! {
            pub struct Funded<'info> {
                pub payer: Signer<'info>,

                #[composite]
                pub check: VaultCheck<'info>,

                #[account(mut)]
                pub vault: Account<'info, Vault>,

                pub fee_sink: AccountView,
            }
        };
        let s = expand(attr, item).expect("expand ok").to_string();
        assert!(
            s.contains("MUTATION_COMPLETE : bool = true"),
            "the composed context must stay mutation-complete: {s}"
        );
        // vault (mut, position 2) and fee_sink (explicit, position 3)
        // both sit past the composite: their published indices are the
        // flattened const exprs, sorted by field position.
        assert!(
            s.contains(
                "(1usize + VaultCheck :: ACCOUNT_COUNT) as u8 , \
                 (1usize + VaultCheck :: ACCOUNT_COUNT + 1usize) as u8"
            ),
            "the lamport set must carry rebased const-expr indices: {s}"
        );
        assert!(
            s.contains("with_lamports") && s.contains("try_install_lamport_gate"),
            "the two-dimension policy and gate install must survive: {s}"
        );
    }

    /// `lamports(...)` cannot name the composite field itself, the
    /// dimension grants outer leaves only, and the refusal says what to
    /// do instead.
    #[test]
    fn lamports_naming_a_composite_field_is_rejected() {
        let attr: TokenStream = quote! { strict_writes, lamports(check) };
        let item: TokenStream = quote! {
            pub struct Funded<'info> {
                pub payer: Signer<'info>,

                #[composite]
                pub check: VaultCheck<'info>,
            }
        };
        let err = expand(attr, item).expect_err("lamports(composite) must be rejected");
        let msg = err.to_string();
        assert!(msg.contains("names a `#[composite]` field"), "got: {msg}");
        assert!(msg.contains("flatten the inner context"), "got: {msg}");
    }

    /// `event_cpi` on a container: the two synthetic slots trail the
    /// FLATTENED set at const-expr indices, the fused bind verify, the
    /// emit method, and `ACCOUNT_COUNT` all use the composed expressions.
    #[test]
    fn composite_event_cpi_places_synthetic_slots_at_const_expr_trailing_indices() {
        let attr: TokenStream = quote! { event_cpi };
        let item: TokenStream = quote! {
            pub struct Emitting<'info> {
                pub payer: Signer<'info>,

                #[composite]
                pub check: VaultCheck<'info>,
            }
        };
        let s = expand(attr, item).expect("expand ok").to_string();
        // Flattened total: payer + inner + the two trailing synthetics.
        assert!(
            s.contains(
                "ACCOUNT_COUNT : usize = 1usize + VaultCheck :: ACCOUNT_COUNT + 1usize + 1usize"
            ),
            "the synthetic slots must extend the flattened total: {s}"
        );
        // The fused bind-time verify addresses the authority at its
        // const-expr trailing offset.
        let bind = fn_window(&s, "__hopper_bind_sited");
        assert!(
            bind.contains(
                "verify_event_authority (ctx . account \
                 (__HOPPER_BASE + 1usize + VaultCheck :: ACCOUNT_COUNT) ?"
            ),
            "bind's fused verify must use the const-expr trailing slot: {bind}"
        );
        // The emit one-liner reads the same const-expr slot.
        let emit = fn_window(&s, "emit_event_cpi");
        assert!(
            emit.contains("account (__HOPPER_BASE + 1usize + VaultCheck :: ACCOUNT_COUNT)"),
            "emit_event_cpi must address the const-expr trailing slot: {emit}"
        );
        // The schema splice covers the synthetics per flattened slot.
        assert!(
            s.contains("__HOPPER_Emitting_SCHEMA_ACCOUNTS_LEN"),
            "the composed schema length const must exist: {s}"
        );
        assert!(
            s.contains("name : \"event_authority\"") && s.contains("name : \"event_program\""),
            "the schema splice must include both synthetic slots: {s}"
        );
    }

    /// `emit_touch_map` and `auto_lifecycle` on a container now expand:
    /// the const is advertised, and bind auto-runs the outer leaf's
    /// lifecycle helper (whose slots are composite-aware).
    #[test]
    fn composite_emit_touch_map_and_auto_lifecycle_expand() {
        let attr: TokenStream = quote! { emit_touch_map };
        let item: TokenStream = quote! {
            pub struct Traced<'info> {
                #[composite]
                pub check: VaultCheck<'info>,

                #[account(mut)]
                pub tail: Account<'info, Vault>,
            }
        };
        let s = expand(attr, item).expect("expand ok").to_string();
        assert!(
            s.contains("EMIT_TOUCH_MAP : bool = true"),
            "the touch-map const must be advertised on a container: {s}"
        );

        let attr: TokenStream = quote! { auto_lifecycle };
        let item: TokenStream = quote! {
            pub struct AutoRun<'info> {
                #[account(mut)]
                pub payer: Signer<'info>,

                #[composite]
                pub check: VaultCheck<'info>,

                #[account(init, payer = payer, space = Vault::LEN)]
                pub vault: InitAccount<'info, Vault>,

                pub system_program: Program<'info, System>,
            }
        };
        let s = expand(attr, item).expect("expand ok").to_string();
        let bind = fn_window(&s, "__hopper_bind_sited");
        assert!(
            bind.contains(
                "__hopper_named_try ! (\"AutoRun.vault failed: init\" , __hopper_bound . __hopper_init_vault ()) ;"
            ),
            "auto_lifecycle must call the leaf's init helper from bind: {bind}"
        );
        // The helper's sibling-role lookups are composite-aware: the
        // created account and the system_program sit past the composite,
        // at rebased const-expr slots.
        let init = fn_window(&s, "__hopper_init_vault");
        assert!(
            init.contains("account (__HOPPER_BASE + 1usize + VaultCheck :: ACCOUNT_COUNT)"),
            "the init helper must address the flattened account slot: {init}"
        );
        assert!(
            init.contains(
                "account (__HOPPER_BASE + 1usize + VaultCheck :: ACCOUNT_COUNT + 1usize)"
            ),
            "the init helper must address the flattened system_program slot: {init}"
        );
    }

    /// The inner-side rules did NOT loosen: an inner context carrying an
    /// option still advertises `__HOPPER_EMBEDDABLE = false` (the
    /// embedding site's assert then refuses it); the plain validation
    /// context stays embeddable.
    #[test]
    fn inner_side_embeddability_rules_are_unchanged() {
        for attr in [
            quote! { strict_writes },
            quote! { emit_touch_map },
            quote! { event_cpi },
        ] {
            let item: TokenStream = quote! {
                pub struct Inner<'info> {
                    #[account(mut)]
                    pub vault: Account<'info, Vault>,
                }
            };
            let s = expand(attr, item).expect("expand ok").to_string();
            assert!(
                s.contains("__HOPPER_EMBEDDABLE : bool = false"),
                "an option-carrying context must stay non-embeddable: {s}"
            );
        }
        // Control: the plain validation context stays embeddable.
        let item: TokenStream = quote! {
            pub struct Inner<'info> {
                #[account(mut)]
                pub vault: Account<'info, Vault>,
            }
        };
        let s = expand(TokenStream::new(), item)
            .expect("expand ok")
            .to_string();
        assert!(
            s.contains("__HOPPER_EMBEDDABLE : bool = true"),
            "a plain validation context must stay embeddable: {s}"
        );
    }
}

#[cfg(test)]
mod token_creation_tests {
    use super::*;

    fn expanded(item: TokenStream) -> String {
        expand_for_derive(item).expect("expands").to_string()
    }

    fn refused(item: TokenStream) -> String {
        expand_for_derive(item)
            .expect_err("the derive refuses this context")
            .to_string()
    }

    /// The text of one generated function.
    fn function<'a>(s: &'a str, name: &str) -> &'a str {
        let needle = format!("fn {name} ");
        let start = s
            .find(&needle)
            .unwrap_or_else(|| panic!("missing `{needle}` in: {s}"));
        let tail = &s[start + needle.len()..];
        let end = tail.find(" fn ").unwrap_or(tail.len());
        &s[start..start + needle.len() + end]
    }

    /// `init` with `token::` constraints allocates under the token program
    /// and has it initialize the account. No Hopper header is involved, and
    /// the constraints are not checked against an account that is empty.
    #[test]
    fn a_token_account_is_created_from_the_constraints_that_describe_it() {
        let s = expanded(quote! {
            #[derive(Accounts)]
            pub struct Open<'info> {
                #[account(mut)]
                pub payer: Signer<'info>,
                pub mint: UncheckedAccount<'info>,
                pub holder: UncheckedAccount<'info>,
                #[account(init, payer = payer, token::mint = mint, token::authority = holder)]
                pub vault: Signer<'info>,
                pub token_program: UncheckedAccount<'info>,
                pub system_program: Program<'info, System>,
            }
        });
        let init = function(&s, "__hopper_init_vault");
        assert!(init.contains("TokenAccountPlan"), "{init}");
        assert!(init.contains("TokenProgram :: Legacy"), "{init}");
        assert!(
            init.contains("mint : self . ctx . account (__HOPPER_BASE + 1usize) ?"),
            "the mint is the sibling account itself: {init}"
        );
        assert!(
            init.contains("= self . ctx . account (__HOPPER_BASE + 2usize) ? . address ()"),
            "the authority is the sibling's address: {init}"
        );
        assert!(
            init.contains("__hopper_plan . create (__hopper_payer , __hopper_account , & [])"),
            "{init}"
        );
        assert!(!s.contains("hopper_init !"), "{s}");
        assert!(!s.contains("init_vault_with"), "{s}");
        assert!(
            !s.contains("require_token_mint") && !s.contains("require_token_owner_eq"),
            "an account that does not exist yet is not checked: {s}"
        );
        assert!(s.contains("init_space : 165u32"), "{s}");
    }

    /// A derived address signs through its seeds, and a named token program
    /// is resolved to one of the two token programs or refused.
    #[test]
    fn a_derived_token_account_signs_with_its_seeds_under_the_named_program() {
        let s = expanded(quote! {
            #[derive(Accounts)]
            pub struct Open<'info> {
                #[account(mut)]
                pub payer: Signer<'info>,
                pub mint: UncheckedAccount<'info>,
                #[account(
                    init,
                    payer = payer,
                    seeds = [b"vault", mint.address().as_array()],
                    bump,
                    token::mint = mint,
                    token::authority = *payer.address(),
                    token::token_program = token_program,
                    extensions::immutable_owner,
                )]
                pub vault: UncheckedAccount<'info>,
                pub token_program: UncheckedAccount<'info>,
                pub system_program: Program<'info, System>,
            }
        });
        let init = function(&s, "__hopper_init_vault");
        assert!(
            init.contains(
                "TokenProgram :: from_address (self . ctx . account (__HOPPER_BASE + 3usize) ? . address ())"
            ),
            "{init}"
        );
        assert!(
            init.contains("ProgramError :: IncorrectProgramId"),
            "{init}"
        );
        assert!(init.contains("immutable_owner : true"), "{init}");
        assert!(
            init.contains("let payer = self . ctx . account (__HOPPER_BASE + 0usize) ?")
                && init.contains("& (* payer . address ())"),
            "an address expression has its siblings bound: {init}"
        );
        assert!(
            init.contains("let __hopper_bump : u8 = self . bumps . vault")
                && init.contains("Signer :: from (& __hopper_seeds [..])"),
            "{init}"
        );
        // Under another program, or with an extension, the size is the
        // token program's to decide.
        assert!(s.contains("init_space : 0u32"), "{s}");
    }

    /// `init_if_needed` compares an existing account with what creation
    /// would have left. How much has to match depends on who could have
    /// written the account before.
    #[test]
    fn an_existing_account_is_compared_by_what_its_address_proves() {
        let at = |seeds: TokenStream| {
            expanded(quote! {
                #[derive(Accounts)]
                pub struct Ensure<'info> {
                    #[account(mut)]
                    pub payer: Signer<'info>,
                    pub mint: UncheckedAccount<'info>,
                    #[account(init_if_needed, payer = payer, #seeds token::mint = mint, token::authority = payer)]
                    pub vault: UncheckedAccount<'info>,
                    pub token_program: UncheckedAccount<'info>,
                    pub system_program: Program<'info, System>,
                }
            })
        };
        let keyed = at(TokenStream::new());
        assert!(
            keyed.contains(
                "__hopper_plan . check_untouched (ctx . account (__HOPPER_BASE + 2usize) ?) ?"
            ),
            "an address a key signs for proves nothing about its history: {keyed}"
        );
        // Seeds that do not name the holder say nothing about who held the
        // account before, so a derived address is compared the same way.
        let derived = at(quote! { seeds = [b"vault"], bump, });
        assert!(
            derived.contains(
                "__hopper_plan . check_untouched (ctx . account (__HOPPER_BASE + 2usize) ?) ?"
            ),
            "{derived}"
        );
        for s in [&keyed, &derived] {
            assert!(
                s.contains("if ctx . account (__HOPPER_BASE + 2usize) ? . data_len () > 0"),
                "the comparison runs only for an account that holds data: {s}"
            );
            let init = function(s, "__hopper_init_vault");
            assert!(
                init.contains(
                    "if __hopper_account . data_len () > 0 { return :: core :: result :: Result :: Ok (()) ; }"
                ),
                "{init}"
            );
        }
    }

    #[test]
    fn an_associated_token_account_is_created_by_its_program() {
        let s = expanded(quote! {
            #[derive(Accounts)]
            pub struct Ensure<'info> {
                #[account(mut)]
                pub payer: Signer<'info>,
                pub wallet: UncheckedAccount<'info>,
                pub mint: UncheckedAccount<'info>,
                #[account(
                    init_if_needed,
                    payer = payer,
                    associated_token::mint = mint,
                    associated_token::authority = wallet,
                )]
                pub tokens: UncheckedAccount<'info>,
                pub token_program: UncheckedAccount<'info>,
                pub associated_token_program: UncheckedAccount<'info>,
                pub system_program: Program<'info, System>,
            }
        });
        let init = function(&s, "__hopper_init_tokens");
        assert!(init.contains("hopper_associated_token :: Create"), "{init}");
        assert!(
            init.contains("wallet : self . ctx . account (__HOPPER_BASE + 1usize) ?")
                && init.contains("mint : self . ctx . account (__HOPPER_BASE + 2usize) ?")
                && init.contains(
                    "let __hopper_token_program = self . ctx . account (__HOPPER_BASE + 4usize) ?"
                )
                && init.contains(
                    "__hopper_token_program . address () != __hopper_plan . program . address ()"
                )
                && init.contains("token_program : __hopper_token_program")
                && init
                    .contains("system_program : self . ctx . account (__HOPPER_BASE + 6usize) ?"),
            "{init}"
        );
        // An existing account: the address derives from the wallet, and the
        // account is still the wallet's.
        assert!(s.contains("derive_ata_for_program"), "{s}");
        assert!(
            s.contains("__hopper_plan . check (ctx . account (__HOPPER_BASE + 3usize) ?) ?"),
            "{s}"
        );
    }

    #[test]
    fn a_mint_is_created_with_its_configuration_and_extensions() {
        let s = expanded(quote! {
            #[derive(Accounts)]
            #[instruction(decimals: u8)]
            pub struct Create<'info> {
                #[account(mut)]
                pub payer: Signer<'info>,
                pub authority: UncheckedAccount<'info>,
                #[account(
                    init_if_needed,
                    payer = payer,
                    seeds = [b"mint"],
                    bump,
                    mint::decimals = decimals,
                    mint::authority = authority,
                    mint::token_program = token_program,
                    extensions::non_transferable,
                    extensions::permanent_delegate::delegate = authority,
                    extensions::transfer_hook::program_id = HOOK,
                )]
                pub mint: UncheckedAccount<'info>,
                pub token_program: UncheckedAccount<'info>,
                pub system_program: Program<'info, System>,
            }
        });
        let init = function(&s, "__hopper_init_mint");
        assert!(
            init.contains("& self , decimals : u8"),
            "the constraints may name instruction arguments: {init}"
        );
        assert!(init.contains("decimals : (decimals) as u8"), "{init}");
        assert!(
            init.contains("freeze_authority : __hopper_freeze_authority")
                && init.contains("= :: core :: option :: Option :: None ;"),
            "{init}"
        );
        assert!(
            init.contains("MintExtension < '_ > ; 3usize]"),
            "three extensions, in a fixed array: {init}"
        );
        assert!(
            init.contains("MintExtension :: NonTransferable")
                && init.contains("MintExtension :: PermanentDelegate (")
                && init.contains(
                    "TransferHook { authority : :: core :: option :: Option :: None , program_id : :: core :: option :: Option :: Some (& (HOOK)) }"
                ),
            "{init}"
        );
        assert!(
            init.contains(
                "MintPlan :: new (__hopper_program , __hopper_config , & __hopper_extensions ,) ?"
            ),
            "{init}"
        );
        // An existing mint: its whole configuration, then its extensions.
        assert!(
            s.contains(
                "__hopper_config . check (__hopper_program , ctx . account (__HOPPER_BASE + 2usize) ?) ?"
            ),
            "{s}"
        );
        assert!(
            s.contains("require_non_transferable") && s.contains("require_permanent_delegate"),
            "{s}"
        );
        assert!(
            !s.contains("require_mint_decimals"),
            "the configuration check replaces the per-field checks: {s}"
        );
    }

    /// A constraint on an account that already exists may name a sibling
    /// field directly; an address expression is passed through unchanged.
    #[test]
    fn a_check_names_a_sibling_account_or_an_address() {
        let s = expanded(quote! {
            #[derive(Accounts)]
            pub struct Use<'info> {
                pub mint: UncheckedAccount<'info>,
                pub holder: UncheckedAccount<'info>,
                #[account(token::mint = mint, token::authority = HOLDER)]
                pub vault: UncheckedAccount<'info>,
            }
        });
        assert!(
            s.contains(
                "require_token_mint (ctx . account (__HOPPER_BASE + 2usize) ? , ctx . account (__HOPPER_BASE + 0usize) ? . address () ,)"
            ),
            "{s}"
        );
        assert!(
            s.contains(
                "require_token_owner_eq (ctx . account (__HOPPER_BASE + 2usize) ? , & (HOLDER) ,)"
            ),
            "{s}"
        );
    }

    fn open(vault_attr: TokenStream, vault_ty: TokenStream, extra: TokenStream) -> TokenStream {
        quote! {
            #[derive(Accounts)]
            pub struct Open<'info> {
                #[account(mut)]
                pub payer: Signer<'info>,
                pub mint: UncheckedAccount<'info>,
                pub wallet: UncheckedAccount<'info>,
                #[account(#vault_attr)]
                pub vault: #vault_ty,
                #extra
                pub system_program: Program<'info, System>,
            }
        }
    }

    #[test]
    fn what_cannot_work_is_refused_with_the_reason() {
        let token_program = quote! { pub token_program: UncheckedAccount<'info>, };
        let signer = quote! { Signer<'info> };
        let unchecked = quote! { UncheckedAccount<'info> };
        let cases: [(TokenStream, TokenStream, TokenStream, &str); 14] = [
            (
                quote! { init, payer = payer, token::mint = mint },
                signer.clone(),
                token_program.clone(),
                "needs both `token::mint = <mint field>` and `token::authority = <address>`",
            ),
            (
                quote! { init, payer = payer, token::mint = mint, token::authority = wallet, space = 165 },
                signer.clone(),
                token_program.clone(),
                "the token program decides its size",
            ),
            (
                quote! { init, payer = payer, token::mint = mint, token::authority = wallet, mint::decimals = 6 },
                signer.clone(),
                token_program.clone(),
                "creates one account",
            ),
            (
                quote! { init, payer = payer, token::mint = *mint.address(), token::authority = wallet },
                signer.clone(),
                token_program.clone(),
                "must name an account field of this context",
            ),
            (
                quote! { init, payer = payer, token::mint = mint, token::authority = wallet },
                unchecked.clone(),
                token_program.clone(),
                "must sign its own creation",
            ),
            (
                quote! { init, payer = payer, token::mint = mint, token::authority = wallet },
                signer.clone(),
                TokenStream::new(),
                "Add a `token_program` field",
            ),
            (
                quote! { init, payer = payer, token::mint = mint, token::authority = wallet },
                quote! { Account<'info, Vault> },
                token_program.clone(),
                "does not exist when this context binds",
            ),
            (
                quote! { init, payer = payer, token::mint = mint, token::authority = wallet, extensions::cpi_guard },
                signer.clone(),
                token_program.clone(),
                "`extensions::immutable_owner` is the one extension",
            ),
            (
                quote! { init, payer = payer, mint::decimals = 6 },
                signer.clone(),
                token_program.clone(),
                "needs both `mint::decimals = <u8>` and `mint::authority = <address>`",
            ),
            (
                quote! { init_if_needed, payer = payer, mint::decimals = 6, mint::authority = wallet },
                unchecked.clone(),
                token_program.clone(),
                "who minted supply to themselves",
            ),
            (
                quote! { init, payer = payer, mint::decimals = 6, mint::authority = wallet, extensions::non_transferable },
                signer.clone(),
                token_program.clone(),
                "mint extensions exist only under Token-2022",
            ),
            (
                quote! {
                    init, payer = payer, mint::decimals = 6, mint::authority = wallet,
                    mint::token_program = token_program,
                    extensions::transfer_fee_config::authority = wallet
                },
                signer.clone(),
                token_program.clone(),
                "does not state the extension's whole configuration",
            ),
            (
                quote! {
                    init, payer = payer, seeds = [b"a"], bump,
                    associated_token::mint = mint, associated_token::authority = wallet
                },
                unchecked.clone(),
                token_program.clone(),
                "derives the address",
            ),
            (
                quote! { init, payer = payer, associated_token::mint = mint, associated_token::authority = wallet },
                unchecked.clone(),
                token_program.clone(),
                "Add an `associated_token_program` field",
            ),
        ];
        for (attr, ty, extra, expected) in cases {
            let message = refused(open(attr.clone(), ty, extra));
            assert!(
                message.contains(expected),
                "`{attr}` should say `{expected}`, said: {message}"
            );
        }
    }
}

#[cfg(test)]
mod stored_seeds_tests {
    use super::*;

    fn expanded(item: TokenStream) -> String {
        expand_for_derive(item).expect("expands").to_string()
    }

    fn refused(item: TokenStream) -> String {
        expand_for_derive(item)
            .expect_err("the derive refuses this context")
            .to_string()
    }

    /// The text of one generated function.
    fn function<'a>(s: &'a str, name: &str) -> &'a str {
        let needle = format!("fn {name} ");
        let start = s
            .find(&needle)
            .unwrap_or_else(|| panic!("missing `{needle}` in: {s}"));
        let tail = &s[start + needle.len()..];
        let end = tail.find(" fn ").unwrap_or(tail.len());
        &s[start..start + needle.len() + end]
    }

    /// An existing account is compared with the seeds it stores. The count
    /// and the places are checked at compile time, a named constant by a
    /// comparison of two constants that folds away, the variable seed at
    /// run time, and no address is hashed.
    #[test]
    fn an_existing_account_is_compared_with_the_seeds_it_stores() {
        let s = expanded(quote! {
            #[derive(Accounts)]
            pub struct Increment<'info> {
                pub authority: Signer<'info>,
                #[account(seeds = [SEED, authority.address().as_array()], seeds::stored)]
                pub counter: Account<'info, Counter>,
            }
        });
        assert!(
            s.contains("SEED_PARTS . len () == 2usize"),
            "the count is compared at compile time: {s}"
        );
        assert!(
            s.contains("const __HOPPER_SEED : & [u8] = SEED ;") && s.contains("seed_part_is_fixed"),
            "a field that states `seeds::stored` compares its constants at compile time: {s}"
        );
        assert!(!s.contains("check_constant_seed"), "{s}");
        assert!(
            s.contains(
                "seed_part_is_stored (< Counter as :: hopper :: __runtime :: LayoutContract > :: SEED_PARTS , 1usize)"
            ),
            "the variable seed has to sit where the layout stores one: {s}"
        );
        assert!(
            s.contains("check_stored_seed :: < Counter > (__hopper_pda_view , 1usize ,"),
            "{s}"
        );
        assert!(
            s.contains("layout :: stored_seed_bump :: < Counter > (__hopper_pda_view ,)"),
            "the bump is the one the account stores, refused when it reads zero: {s}"
        );
        assert!(
            !s.contains("verify_pda_address") && !s.contains("find_canonical_bump"),
            "nothing is hashed: {s}"
        );
    }

    #[test]
    fn optional_seed_provenance_is_checked_only_when_present() {
        let s = expanded(quote! {
            #[derive(Accounts)]
            pub struct MaybeIncrement<'info> {
                pub authority: Signer<'info>,
                #[account(seeds = [SEED, authority], seeds::stored)]
                pub counter: Option<Account<'info, Counter>>,
            }
        });
        let validator = function(&s, "__hopper_validate_counter_and_bump");
        let presence = validator
            .find("__hopper_optional . address () != ctx . program_id ()")
            .unwrap();
        for check in [
            "check_owned_by",
            "check_loadable",
            "check_stored_seed",
            "stored_seed_bump",
        ] {
            assert!(validator.find(check).unwrap() > presence, "{validator}");
        }
        assert!(validator.contains("Option :: None"), "{validator}");
        assert!(!validator.contains("verify_pda_address"), "{validator}");
        assert!(!validator.contains("find_canonical_bump"), "{validator}");

        let implicit = expanded(quote! {
            #[derive(Accounts)]
            pub struct MaybeIncrement<'info> {
                pub authority: Signer<'info>,
                #[account(seeds = [SEED, authority])]
                pub counter: Option<Account<'info, Counter>>,
            }
        });
        let validator = function(&implicit, "__hopper_validate_counter_and_bump");
        assert!(
            validator.contains("SEED_PARTS . is_empty ()"),
            "{validator}"
        );
        assert!(validator.contains("check_stored_seed"), "{validator}");
        assert!(validator.contains("verify_pda_address"), "{validator}");
    }

    /// Without `seeds::stored` a named seed may be any expression, so it is
    /// compared with the layout's constant by a check of two constants that
    /// folds away, and the hashed branch stays for a layout with no seeds.
    #[test]
    fn a_named_constant_is_compared_by_a_folding_check_without_seeds_stored() {
        let s = expanded(quote! {
            #[derive(Accounts)]
            pub struct Increment<'info> {
                pub authority: Signer<'info>,
                #[account(seeds = [SEED, authority])]
                pub counter: Account<'info, Counter>,
            }
        });
        assert!(
            s.contains("check_constant_seed :: < Counter > (0usize ,"),
            "{s}"
        );
        assert!(!s.contains("const __HOPPER_SEED : & [u8] = SEED ;"), "{s}");
        assert!(
            s.contains("if < Counter as :: hopper :: __runtime :: LayoutContract > :: SEED_PARTS . is_empty ()"),
            "the layout picks comparison or hash: {s}"
        );

        // A literal is a constant whatever the program says.
        let literal = expanded(quote! {
            #[derive(Accounts)]
            pub struct Increment<'info> {
                pub authority: Signer<'info>,
                #[account(seeds = [b"counter", authority])]
                pub counter: Account<'info, Counter>,
            }
        });
        assert!(
            literal.contains("const __HOPPER_SEED : & [u8] = b\"counter\" ;"),
            "{literal}"
        );
    }

    /// A field that migrates is bound as its new layout. Checked read-only
    /// it may still be the old one, whose seed block sits where the old
    /// fields end, so the stored seeds are compared there. The new layout
    /// has to declare the seeds the old one does and may not promise one
    /// account per set of seeds where the old one took any bump.
    #[test]
    fn a_field_that_migrates_compares_the_seeds_where_the_account_keeps_them() {
        let s = expanded(quote! {
            #[derive(Accounts)]
            pub struct Bump<'info> {
                pub authority: Signer<'info>,
                #[account(
                    mut,
                    migrate(from = CounterV1, with = crate::grow),
                    seeds = [SEED, authority.address().as_array()],
                    seeds::stored,
                )]
                pub counter: Account<'info, Counter>,
            }
        });
        assert!(
            s.contains("__hopper_pda_view . data_byte (1) ? == < Counter as :: hopper :: __runtime :: LayoutContract > :: VERSION"),
            "{s}"
        );
        assert!(
            s.contains("check_stored_seed :: < Counter > (__hopper_pda_view , 1usize ,")
                && s.contains("stored_seed_bump :: < Counter > (__hopper_pda_view ,)"),
            "{s}"
        );
        assert!(
            s.contains("check_stored_seed :: < CounterV1 > (__hopper_pda_view , 1usize ,")
                && s.contains("stored_seed_bump :: < CounterV1 > (__hopper_pda_view ,)"),
            "{s}"
        );
        assert!(
            s.contains("layout :: migration_keeps_seeds :: < CounterV1 , Counter > ()"),
            "{s}"
        );
    }

    #[test]
    fn unsigned_creation_and_shared_rent_keep_their_readers() {
        let plain = expanded(quote! {
            #[derive(Accounts)]
            pub struct Open<'info> {
                #[account(mut)]
                pub payer: Signer<'info>,
                #[account(init, payer = payer)]
                pub tally: InitAccount<'info, Tally>,
                pub system_program: Program<'info, System>,
            }
        });
        let open = function(&plain, "__hopper_init_tally");
        assert!(open.contains("rent :: minimum_balance_once"), "{open}");
        assert!(!open.contains("minimum_balance_once_signed"), "{open}");

        let pair = expanded(quote! {
            #[derive(Accounts)]
            pub struct OpenPair<'info> {
                #[account(mut)]
                pub payer: Signer<'info>,
                #[account(init, payer = payer, seeds = [b"left"], bump)]
                pub left: InitAccount<'info, Tally>,
                #[account(init, payer = payer, seeds = [b"right"], bump)]
                pub right: InitAccount<'info, Tally>,
                pub system_program: Program<'info, System>,
            }
        });
        for name in ["__hopper_init_left", "__hopper_init_right"] {
            let body = function(&pair, name);
            assert!(body.contains("rent :: minimum_balance_live"), "{body}");
        }
    }

    /// `init` writes each variable seed it signs the creation with, at its
    /// position in the layout's seeds.
    #[test]
    fn init_stores_the_seeds_it_signs_with() {
        let s = expanded(quote! {
            #[derive(Accounts)]
            #[instruction(bump: u8)]
            pub struct Initialize<'info> {
                #[account(mut)]
                pub authority: Signer<'info>,
                #[account(
                    init,
                    payer = authority,
                    seeds = [SEED, authority.address().as_array()],
                    seeds::stored,
                    bump = bump,
                )]
                pub counter: InitAccount<'info, Counter>,
                pub system_program: Program<'info, System>,
            }
        });
        let init = function(&s, "__hopper_init_counter");
        assert!(
            init.contains(
                "stored_seeds = [(1usize , :: core :: convert :: AsRef :: < [u8] > :: as_ref (__hopper_seed_1))]"
            ),
            "{init}"
        );
        assert!(
            init.contains("const __HOPPER_SEED : & [u8] = SEED ;")
                && init.contains("seed_part_is_fixed"),
            "the constant is compared with the layout's at compile time: {init}"
        );
        assert!(
            !init.contains("@ derive_plain"),
            "`seeds::stored` creates seeded: {init}"
        );
        assert!(
            init.contains("rent = :: hopper :: __runtime :: rent :: minimum_balance_once_signed"),
            "one account created, one uncached rent read: {init}"
        );
        // The bump is the caller's, so it is checked to be the canonical
        // one before anything is created.
        assert!(
            init.contains(
                "if ! < Counter as :: hopper :: __runtime :: LayoutContract > :: SEEDS_ANY_BUMP"
            ),
            "the layout says whether the bump has to be canonical: {init}"
        );
        let canonical = init
            .find(":: hopper :: pda :: require_canonical_bump (")
            .expect("the supplied bump is checked");
        let create = init.find("hopper_init !").expect("the account is created");
        assert!(canonical < create, "{init}");
    }

    /// Bare `bump` searches for the canonical bump, so there is nothing
    /// left to check, and a layout that declares no seeds keeps the bump it
    /// is given.
    #[test]
    fn only_a_supplied_bump_of_a_seeded_layout_is_checked() {
        let searched = expanded(quote! {
            #[derive(Accounts)]
            pub struct Initialize<'info> {
                #[account(mut)]
                pub authority: Signer<'info>,
                #[account(
                    init,
                    payer = authority,
                    seeds = [SEED, authority.address().as_array()],
                    seeds::stored,
                    bump,
                )]
                pub counter: InitAccount<'info, Counter>,
                pub system_program: Program<'info, System>,
            }
        });
        assert!(!searched.contains("require_canonical_bump"), "{searched}");

        let hashed = expanded(quote! {
            #[derive(Accounts)]
            #[instruction(bump: u8)]
            pub struct Initialize<'info> {
                #[account(mut)]
                pub authority: Signer<'info>,
                #[account(
                    init,
                    payer = authority,
                    seeds = [SEED, authority.address().as_array()],
                    bump = bump,
                )]
                pub counter: InitAccount<'info, Counter>,
                pub system_program: Program<'info, System>,
            }
        });
        // The layout decides, through a constant: one that declares no
        // seeds takes the plain creation, and only the seeded branch checks
        // the bump.
        let branch = hashed
            .find("if < Counter as :: hopper :: __runtime :: LayoutContract > :: SEED_PARTS . is_empty ()")
            .expect("the layout picks the branch");
        let plain = hashed.find("@ derive_plain").expect("plain creation");
        let canonical = hashed
            .find("require_canonical_bump")
            .expect("the seeded branch checks the bump");
        assert!(branch < plain && plain < canonical, "{hashed}");
    }

    /// A seed that is nothing but the name of an account of the context is
    /// that account's address: the short spelling expands to the long one.
    #[test]
    fn a_bare_account_name_in_a_seed_list_is_its_address() {
        let short = expanded(quote! {
            #[derive(Accounts)]
            pub struct Increment<'info> {
                pub authority: Signer<'info>,
                #[account(seeds = [SEED, authority], seeds::stored)]
                pub counter: Account<'info, Counter>,
            }
        });
        let long = expanded(quote! {
            #[derive(Accounts)]
            pub struct Increment<'info> {
                pub authority: Signer<'info>,
                #[account(seeds = [SEED, authority.address().as_array()], seeds::stored)]
                pub counter: Account<'info, Counter>,
            }
        });
        assert_eq!(short, long);
        assert!(
            short.contains("authority . address () . as_array ()"),
            "{short}"
        );

        // A name that is not an account of the context is left as written.
        let constant = expanded(quote! {
            #[derive(Accounts)]
            pub struct Increment<'info> {
                pub authority: Signer<'info>,
                #[account(seeds = [SEED, OTHER], bump = stored)]
                pub counter: Account<'info, Counter>,
            }
        });
        assert!(!constant.contains("OTHER . address ()"), "{constant}");
    }

    /// An instruction argument is a variable seed, the same as an account.
    #[test]
    fn an_instruction_argument_is_a_stored_seed() {
        let s = expanded(quote! {
            #[derive(Accounts)]
            #[instruction(id: u64)]
            pub struct Open<'info> {
                pub owner: Signer<'info>,
                #[account(
                    seeds = [b"order", owner.address().as_array(), &id.to_le_bytes()],
                    seeds::stored,
                )]
                pub order: Account<'info, Order>,
            }
        });
        assert!(
            s.contains("check_stored_seed :: < Order > (__hopper_pda_view , 1usize ,"),
            "{s}"
        );
        assert!(
            s.contains("check_stored_seed :: < Order > (__hopper_pda_view , 2usize ,"),
            "{s}"
        );
        assert!(
            s.contains("const __HOPPER_SEED : & [u8] = b\"order\" ;"),
            "{s}"
        );
    }

    /// `_` leaves one stored seed out of the comparison: the layout has to
    /// store a seed at that place, the other seeds are compared as usual,
    /// and nothing is hashed, because a hash could not be given the seed.
    #[test]
    fn a_wildcard_seed_is_not_compared_and_nothing_is_hashed() {
        let s = expanded(quote! {
            #[derive(Accounts)]
            pub struct Close<'info> {
                pub owner: Signer<'info>,
                #[account(seeds = [b"order", owner, _])]
                pub order: StateMut<'info, Order>,
            }
        });
        let validator = function(&s, "__hopper_validate_order_and_bump");
        assert!(
            validator.contains("check_stored_seed :: < Order > (__hopper_pda_view , 1usize ,"),
            "the named seed is compared: {validator}"
        );
        assert!(
            !validator.contains("2usize ,"),
            "the `_` seed is not compared: {validator}"
        );
        assert!(
            validator.contains("seed_part_is_stored (< Order as :: hopper :: __runtime :: LayoutContract > :: SEED_PARTS , 2usize)"),
            "the layout has to store a seed where the `_` is: {validator}"
        );
        assert!(
            validator.contains("stored_seed_bump :: < Order >"),
            "a wiped seed block is still refused: {validator}"
        );
        assert!(
            !validator.contains("verify_pda_address"),
            "no hash: {validator}"
        );
        // A signer needs every seed, so the field gets no `sign_as_*`.
        assert!(!s.contains("fn sign_as_order"), "{s}");

        // The same context with every seed named still gets one.
        let named = expanded(quote! {
            #[derive(Accounts)]
            #[instruction(id: u64)]
            pub struct Close<'info> {
                pub owner: Signer<'info>,
                #[account(seeds = [b"order", owner, &id.to_le_bytes()])]
                pub order: StateMut<'info, Order>,
            }
        });
        assert!(named.contains("fn sign_as_order"), "{named}");
    }

    /// One key compared with what two accounts store is read fresh for each
    /// comparison, so the compiler does not carry its words from the first
    /// to the second. A key only one field compares is read the plain way.
    #[test]
    fn a_key_two_fields_compare_is_read_fresh() {
        let s = expanded(quote! {
            #[derive(Accounts)]
            pub struct Approve<'info> {
                pub voter: Signer<'info>,
                pub desk: State<'info, Counter>,
                #[account(seeds = [b"order", desk, _])]
                pub first: State<'info, Order>,
                #[account(seeds = [b"order", desk, _])]
                pub second: StateMut<'info, Order>,
                #[account(seeds = [SEED, voter])]
                pub third: StateMut<'info, Counter>,
            }
        });
        for field in ["first", "second"] {
            let validator = function(&s, &format!("__hopper_validate_{field}_and_bump"));
            assert!(
                validator.contains("check_stored_seed_reread :: < Order >"),
                "`desk` is compared by two fields: {validator}"
            );
        }
        let third = function(&s, "__hopper_validate_third_and_bump");
        assert!(
            third.contains("check_stored_seed :: < Counter >") && !third.contains("reread"),
            "`voter` is compared once: {third}"
        );
    }

    /// A `_` needs the stored comparison. A creation stores every seed, a
    /// hash needs every seed, and an account that is not a typed account of
    /// this program has no stored seeds to trust.
    #[test]
    fn a_wildcard_seed_is_refused_where_every_seed_is_needed() {
        let created = refused(quote! {
            #[derive(Accounts)]
            #[instruction(bump: u8)]
            pub struct Open<'info> {
                #[account(mut)]
                pub owner: Signer<'info>,
                #[account(init, payer = owner, seeds = [b"order", owner, _], bump = bump)]
                pub order: InitAccount<'info, Order>,
                pub system_program: Program<'info, System>,
            }
        });
        assert!(
            created.contains("a creation stores every seed"),
            "{created}"
        );

        let hashed = refused(quote! {
            #[derive(Accounts)]
            pub struct Read<'info> {
                pub owner: Signer<'info>,
                #[account(seeds = [b"order", owner, _], bump)]
                pub order: Account<'info, Order>,
            }
        });
        assert!(hashed.contains("a hash needs every seed"), "{hashed}");

        let untyped = refused(quote! {
            #[derive(Accounts)]
            pub struct Read<'info> {
                pub owner: Signer<'info>,
                #[account(seeds = [b"order", owner, _], bump = 255)]
                pub order: UncheckedAccount<'info>,
            }
        });
        assert!(untyped.contains("a hash needs every seed"), "{untyped}");

        let other_program = refused(quote! {
            #[derive(Accounts)]
            pub struct Read<'info> {
                pub owner: Signer<'info>,
                #[account(seeds = [b"order", owner, _], seeds::program = OTHER)]
                pub order: Account<'info, Order>,
            }
        });
        assert!(
            other_program.contains("`seeds::program` names another program's address"),
            "{other_program}"
        );
    }

    #[test]
    fn stored_seeds_need_a_seed_list_a_typed_account_and_the_stored_bump() {
        let no_list = refused(quote! {
            #[derive(Accounts)]
            pub struct Bad<'info> {
                #[account(seeds::stored)]
                pub counter: Account<'info, Counter>,
            }
        });
        assert!(no_list.contains("goes with `seeds = [..]`"), "{no_list}");

        let other_program = refused(quote! {
            #[derive(Accounts)]
            pub struct Bad<'info> {
                #[account(seeds = [SEED], seeds::stored, seeds::program = OTHER)]
                pub counter: Account<'info, Counter>,
            }
        });
        assert!(other_program.contains("seeds::program"), "{other_program}");

        let given_bump = refused(quote! {
            #[derive(Accounts)]
            #[instruction(bump: u8)]
            pub struct Bad<'info> {
                pub authority: Signer<'info>,
                #[account(seeds = [SEED, authority.address().as_array()], seeds::stored, bump = bump)]
                pub counter: Account<'info, Counter>,
            }
        });
        assert!(
            given_bump.contains("reads the bump the account stores"),
            "{given_bump}"
        );

        // A raw account has had no owner or layout check, so nothing shows
        // its bytes are stored seeds.
        let untyped = expanded(quote! {
            #[derive(Accounts)]
            pub struct Bad<'info> {
                pub authority: Signer<'info>,
                #[account(seeds = [SEED, authority.address().as_array()], seeds::stored)]
                pub counter: UncheckedAccount<'info>,
            }
        });
        assert!(untyped.contains("compile_error"), "{untyped}");
        assert!(untyped.contains("requires a typed"), "{untyped}");
    }

    /// `rent = <expr>` funds the account with the caller's figure and reads
    /// no sysvar. It belongs to `init` alone.
    #[test]
    fn a_quoted_balance_replaces_the_rent_read() {
        let s = expanded(quote! {
            #[derive(Accounts)]
            #[instruction(rent: u64)]
            pub struct Open<'info> {
                #[account(mut)]
                pub payer: Signer<'info>,
                #[account(init, payer = payer, rent = rent)]
                pub note: InitAccount<'info, Note>,
                pub system_program: Program<'info, System>,
            }
        });
        let init = function(&s, "__hopper_init_note");
        assert!(
            init.contains("rent : u64"),
            "the helper takes the argument: {init}"
        );
        // The figure is used as given, except zero: an account created with
        // no lamports is dropped when the transaction ends, without an error.
        assert!(
            init.contains("match rent { 0u64 => :: core :: result :: Result :: Err (:: hopper :: __runtime :: ProgramError :: AccountNotRentExempt ,) ,"),
            "{init}"
        );
        assert!(!init.contains("minimum_balance"), "{init}");

        let on_existing = refused(quote! {
            #[derive(Accounts)]
            #[instruction(rent: u64)]
            pub struct Bad<'info> {
                #[account(mut)]
                pub payer: Signer<'info>,
                #[account(init_if_needed, payer = payer, rent = rent)]
                pub note: Account<'info, Note>,
                pub system_program: Program<'info, System>,
            }
        });
        assert!(
            on_existing.contains("goes on an `init` field"),
            "{on_existing}"
        );
    }

    /// Two accounts created in one context share one cached rent read.
    #[test]
    fn two_creations_read_the_rent_through_the_cache() {
        let s = expanded(quote! {
            #[derive(Accounts)]
            pub struct Open<'info> {
                #[account(mut)]
                pub payer: Signer<'info>,
                #[account(init, payer = payer)]
                pub first: InitAccount<'info, Note>,
                #[account(init, payer = payer)]
                pub second: InitAccount<'info, Note>,
                pub system_program: Program<'info, System>,
            }
        });
        assert!(s.contains("rent :: minimum_balance_live"), "{s}");
        assert!(!s.contains("minimum_balance_once"), "{s}");
    }

    /// A pre-allocated account was not created at the seeds a layout
    /// declares, so a `zero` field asks the layout whether it declares any.
    #[test]
    fn a_zero_field_asks_whether_the_layout_declares_seeds() {
        let s = expanded(quote! {
            #[derive(Accounts)]
            pub struct Adopt<'info> {
                #[account(zero)]
                pub note: Account<'info, Note>,
            }
        });
        assert!(
            s.contains(
                "< Note as :: hopper :: __runtime :: LayoutContract > :: SEED_PARTS . is_empty ()"
            ),
            "{s}"
        );
        assert!(!s.contains("creation_writes_no_seeds"), "{s}");
    }
}

#[cfg(test)]
mod one_of_field_tests {
    use super::*;

    fn squeeze(s: &str) -> String {
        s.chars().filter(|c| !c.is_whitespace()).collect()
    }

    fn expanded(item: TokenStream) -> String {
        expand_for_derive(item).expect("expands").to_string()
    }

    fn refused(item: TokenStream) -> String {
        expand_for_derive(item)
            .expect_err("the derive refuses this context")
            .to_string()
    }

    /// The text of one generated function, with its spaces taken out.
    fn function(s: &str, name: &str) -> String {
        let needle = format!("fn {name} ");
        let start = s
            .find(&needle)
            .unwrap_or_else(|| panic!("missing `{needle}` in: {s}"));
        let tail = &s[start + needle.len()..];
        let end = tail.find(" fn ").unwrap_or(tail.len());
        squeeze(&s[start..start + needle.len() + end])
    }

    const ADMIT: &str = "as::hopper::__runtime::AccountChoice<'_>>::admit(";

    fn settle() -> String {
        expanded(quote! {
            #[derive(Accounts)]
            pub struct Settle<'info> {
                pub approver: OneOf<Approver<'info>>,
                #[account(mut)]
                pub slip: OneOf<Slip<'info>>,
                pub ledger: StateMut<'info, Ledger>,
            }
        })
    }

    /// `validate()` asks the enum whether some variant admits the account.
    /// `bind()` does not ask: it binds the variant where it builds the
    /// typed accounts, and binding is what tries the variants. What the
    /// field declares besides its type is still checked in field order.
    #[test]
    fn bind_tries_the_variants_once_where_it_binds_them() {
        let s = settle();

        // The flags go through the enum, which leaves the writable test
        // to its variants when every one of them writes.
        const FLAGS: &str = "::hopper::__runtime::check_choice_flags::<Slip<'_>,false,true,>(";
        let validate_slip = function(&s, "validate_slip");
        assert!(validate_slip.contains(FLAGS), "{validate_slip}");
        assert!(
            !validate_slip.contains("expect_signer_writable"),
            "{validate_slip}"
        );
        assert!(
            validate_slip.contains(&format!("<Slip<'_>{ADMIT}")),
            "{validate_slip}"
        );
        let validate_approver = function(&s, "validate_approver");
        assert!(
            validate_approver.contains(&format!("<Approver<'_>{ADMIT}")),
            "{validate_approver}"
        );

        // The validator `bind()` runs for the slip: the flag, and no
        // variant.
        let before = function(&s, "__hopper_validate_slip_before_choice");
        assert!(before.contains(FLAGS), "{before}");
        assert!(!before.contains("admit("), "{before}");
        // The approver declares nothing but its type, so `bind()` has
        // nothing to run for it before the choice.
        assert!(
            !s.contains("__hopper_validate_approver_before_choice"),
            "{s}"
        );

        let bind = function(&s, "__hopper_bind_sited");
        assert!(
            bind.contains("Self::__hopper_validate_slip_before_choice::<"),
            "{bind}"
        );
        assert!(bind.contains("Self::validate_ledger::<"), "{bind}");
        assert!(!bind.contains("Self::validate_slip::<"), "{bind}");
        assert!(!bind.contains("Self::validate_approver::<"), "{bind}");
        assert!(!bind.contains("Self::validate("), "{bind}");
        // The constant is whether the field was declared writable.
        assert!(
            bind.contains(
                "approver:::hopper::__runtime::__hopper_named_try!(\
                 \"Settle.approverfailed:oneofthedeclaredaccounttypes\",\
                 ::hopper::__runtime::choose_for_field::<_,false>("
            ),
            "{bind}"
        );
        assert!(
            bind.contains(
                "slip:::hopper::__runtime::__hopper_named_try!(\
                 \"Settle.slipfailed:oneofthedeclaredaccounttypes\",\
                 ::hopper::__runtime::choose_for_field::<_,true>("
            ),
            "{bind}"
        );
        // The flag check comes before the ledger's validator, where the
        // slip is declared.
        let slip_at = bind
            .find("__hopper_validate_slip_before_choice")
            .expect("checked above");
        let ledger_at = bind.find("Self::validate_ledger").expect("checked above");
        assert!(slip_at < ledger_at, "{bind}");
    }

    /// A choice is bound where the typed accounts are built, and an outer
    /// context builds an inner one's on every access.
    #[test]
    fn a_context_with_a_choice_is_not_embedded() {
        let s = squeeze(&settle());
        assert!(s.contains("__HOPPER_EMBEDDABLE:bool=false"), "{s}");
    }

    /// A context with a field that is no wrapper builds no typed accounts,
    /// so nothing binds the choice. Its validator makes the check, in
    /// `bind()` as in `validate()`, and the handler calls `choose`.
    #[test]
    fn without_typed_accounts_the_validator_makes_the_check() {
        let s = expanded(quote! {
            #[derive(Accounts)]
            pub struct Loose<'info> {
                pub approver: OneOf<Approver<'info>>,
                pub raw: AccountView,
            }
        });
        assert!(!s.contains("before_choice"), "{s}");
        assert!(!s.contains("choose_for_field"), "{s}");
        let validate = function(&s, "validate_approver");
        assert!(
            validate.contains(&format!("<Approver<'_>{ADMIT}")),
            "{validate}"
        );
    }

    /// An absent optional choice runs nothing and binds `None`. A present
    /// one runs what the required form runs.
    #[test]
    fn an_optional_choice_is_gated_on_presence_in_both_places() {
        let s = expanded(quote! {
            #[derive(Accounts)]
            pub struct Note<'info> {
                pub clerk: Signer<'info>,
                #[account(mut)]
                pub witness: Option<OneOf<Approver<'info>>>,
            }
        });
        const PRESENT: &str = "if__hopper_optional.address()!=ctx.program_id()=>";

        let validate = function(&s, "validate_witness");
        let gate = validate.find(PRESENT).expect("the validator is gated");
        let admit = validate.find(ADMIT).expect("a present account is checked");
        assert!(gate < admit, "{validate}");

        let before = function(&s, "__hopper_validate_witness_before_choice");
        assert!(before.contains(PRESENT), "{before}");
        assert!(
            before.contains("::hopper::__runtime::check_choice_flags::<Approver<'_>,false,true,>("),
            "{before}"
        );
        assert!(!before.contains("admit("), "{before}");

        let bind = function(&s, "__hopper_bind_sited");
        assert!(
            bind.contains(&format!(
                "witness:matchctx.account(__HOPPER_BASE+1usize){{\
                 ::core::result::Result::Ok(__hopper_optional){PRESENT}{{\
                 ::core::option::Option::Some(::hopper::__runtime::__hopper_named_try!("
            )),
            "{bind}"
        );
        assert!(bind.contains("choose_for_field::<_,true>("), "{bind}");
    }

    /// A choice may sit at a derived address. Its seeds are checked with
    /// the field's other checks, the bump they prove is kept, and the
    /// address is curve-checked: a variant may be an account with a key
    /// behind it, so nothing else shows the address is a derived one.
    #[test]
    fn the_seed_check_of_a_choice_runs_before_the_choice_and_keeps_its_bump() {
        let s = expanded(quote! {
            #[derive(Accounts)]
            #[instruction(berth: u16, bump: u8)]
            pub struct Inspect<'info> {
                #[account(seeds = [b"slip", &berth.to_le_bytes()], bump = bump)]
                pub slip: OneOf<SlipView<'info>>,
            }
        });
        let before = function(&s, "__hopper_validate_slip_before_choice");
        assert!(before.contains("->::core::result::Result<u8,"), "{before}");
        assert!(
            before.contains("::hopper::pda::verify_pda_address_checked("),
            "{before}"
        );
        assert!(!before.contains("admit("), "{before}");
        assert!(before.contains("Ok(__hopper_validated_bump)"), "{before}");

        let bind = function(&s, "__hopper_bind_sited");
        assert!(
            bind.contains(
                "let__hopper_validated_bump_slip:u8=\
                 Self::__hopper_validate_slip_before_choice::<"
            ),
            "{bind}"
        );
        assert!(!bind.contains("Self::validate_slip::<"), "{bind}");
    }

    /// The caller's side: the keys ask for the variant, under the name the
    /// enum's own derive gives its key type, wherever the enum lives.
    #[test]
    fn the_keys_ask_which_variant_is_passed() {
        let s = squeeze(&expanded(quote! {
            #[derive(Accounts)]
            pub struct Settle<'info> {
                pub approver: OneOf<crate::roles::Approver<'info>>,
                #[account(mut)]
                pub slip: OneOf<Slip<'info>>,
                #[account(signer)]
                pub witness: Option<OneOf<Approver<'info>>>,
            }
        }));
        assert!(s.contains("pubapprover:crate::roles::ApproverKey,"), "{s}");
        assert!(s.contains("pubslip:SlipKey,"), "{s}");
        assert!(
            s.contains("pubwitness:::core::option::Option<ApproverKey>,"),
            "{s}"
        );
        // (key, signer, writable) as the field declares them. A variant
        // that signs adds to the first.
        assert!(
            s.contains("::hopper::__runtime::choice_meta(&self.approver,false,false);"),
            "{s}"
        );
        assert!(
            s.contains("::hopper::__runtime::choice_meta(&self.slip,false,true);"),
            "{s}"
        );
        assert!(
            s.contains(
                "::core::option::Option::Some(key)=>{\
                 ::hopper::__runtime::choice_meta(key,true,false)}"
            ),
            "{s}"
        );
    }

    /// What is written from one layout cannot be declared on a field whose
    /// layout is decided when the context binds. Each is refused by name.
    #[test]
    fn what_one_layout_decides_is_refused_on_a_choice() {
        let cases: [(TokenStream, &str); 10] = [
            (
                quote! {
                    #[account(mut)]
                    pub payer: Signer<'info>,
                    #[account(init, payer = payer, space = 24)]
                    pub slip: OneOf<Slip<'info>>,
                    pub system_program: Program<'info, System>,
                },
                "`init`, `init_if_needed` and `zero`",
            ),
            (
                quote! {
                    #[account(mut)]
                    pub payer: Signer<'info>,
                    #[account(mut, close = payer)]
                    pub slip: OneOf<Slip<'info>>,
                },
                "`close`, `realloc` and `sweep`",
            ),
            (
                quote! {
                    #[account(seeds = [SEED], seeds::stored)]
                    pub slip: OneOf<Slip<'info>>,
                },
                "`seeds::stored` and `bump = stored`",
            ),
            (
                quote! {
                    #[account(seeds = [SEED], bump = stored)]
                    pub slip: OneOf<Slip<'info>>,
                },
                "`seeds::stored` and `bump = stored`",
            ),
            (
                quote! {
                    pub owner: Signer<'info>,
                    #[account(has_one = owner)]
                    pub slip: OneOf<Slip<'info>>,
                },
                "`has_one`",
            ),
            (
                quote! {
                    #[account(owner = OTHER)]
                    pub slip: OneOf<Slip<'info>>,
                },
                "`owner` and `owner_any`",
            ),
            (
                quote! {
                    #[account(mut(nights))]
                    pub slip: OneOf<Slip<'info>>,
                },
                "segment, tail and cell lists",
            ),
            (
                quote! {
                    pub other: UncheckedAccount<'info>,
                    #[account(dup = other)]
                    pub slip: OneOf<Slip<'info>>,
                },
                "`dup`",
            ),
            (
                quote! {
                    #[account(skip_rules)]
                    pub slip: OneOf<Slip<'info>>,
                },
                "`skip_rules`",
            ),
            (
                quote! {
                    pub mint: UncheckedAccount<'info>,
                    #[account(token::mint = mint)]
                    pub slip: OneOf<Slip<'info>>,
                },
                "the `token::`, `mint::`",
            ),
        ];
        for (fields, what) in cases {
            let message = refused(quote! {
                #[derive(Accounts)]
                pub struct Bad<'info> {
                    #fields
                }
            });
            assert!(
                message.contains("binds as one of several account types"),
                "{what}: {message}"
            );
            assert!(message.contains(what), "{what}: {message}");
        }

        // The enum is named with the context's lifetime and nothing else.
        for ty in [
            quote! { OneOf<Slip> },
            quote! { OneOf<Slip<'info, Mooring>> },
        ] {
            let message = refused(quote! {
                #[derive(Accounts)]
                pub struct Bad<'info> {
                    pub slip: #ty,
                }
            });
            assert!(
                message.contains("names an enum with `#[derive(OneOf)]`"),
                "{message}"
            );
        }

        // A reference around it is refused like any other role wrapper.
        let message = refused(quote! {
            #[derive(Accounts)]
            pub struct Bad<'info> {
                pub slip: &'info OneOf<Slip<'info>>,
            }
        });
        assert!(message.contains("value role wrappers"), "{message}");
    }
}

#[cfg(test)]
mod constraint_ref_tests {
    use super::*;

    fn squeeze(s: &str) -> String {
        s.chars().filter(|c| !c.is_whitespace()).collect()
    }

    /// The text of one generated function, with its spaces taken out.
    fn function(s: &str, name: &str) -> String {
        let needle = format!("fn {name} ");
        let start = s
            .find(&needle)
            .unwrap_or_else(|| panic!("missing `{needle}` in: {s}"));
        let tail = &s[start + needle.len()..];
        let end = tail.find(" fn ").unwrap_or(tail.len());
        squeeze(&s[start..start + needle.len() + end])
    }

    fn pass() -> String {
        expand_for_derive(quote! {
            #[derive(Accounts)]
            #[instruction(toll: u64)]
            pub struct Pass<'info> {
                pub keeper: Signer<'info>,

                #[account(
                    mut,
                    constraint = purse.lamports() >= toll,
                    constraint = purse.address() != &till.load::<Till>()?.keeper,
                )]
                pub purse: UncheckedAccount<'info>,

                #[account(constraint = till.load::<Till>()?.keeper == *keeper.address())]
                pub till: StateMut<'info, Till>,
            }
        })
        .expect("expands")
        .to_string()
    }

    const KEEPER: &str = "letkeeper=ctx.account(__HOPPER_BASE+0usize)?;";
    const PURSE: &str = "letpurse=ctx.account(__HOPPER_BASE+1usize)?;";
    const TILL: &str = "lettill=ctx.account(__HOPPER_BASE+2usize)?;";

    /// A constraint names accounts the way a seed list does: a field of the
    /// context is that account. Each rule binds the ones it names, itself
    /// and a field declared later included, inside its own test.
    #[test]
    fn a_constraint_binds_the_accounts_it_names() {
        let s = pass();
        let purse = function(&s, "validate_purse");
        assert!(
            purse.contains(&format!("if!({{{PURSE}purse.lamports()>=toll}})")),
            "{purse}"
        );
        assert!(
            purse.contains(&format!(
                "if!({{{PURSE}{TILL}purse.address()!=&till.load::<Till>()?.keeper}})"
            )),
            "{purse}"
        );
        let till = function(&s, "validate_till");
        assert!(
            till.contains(&format!(
                "if!({{{TILL}{KEEPER}till.load::<Till>()?.keeper==*keeper.address()}})"
            )),
            "{till}"
        );
    }

    /// `.keeper` is a member of the till. The purse's rules never name the
    /// keeper's account, so they bind no `keeper`: it would be a variable
    /// nothing reads.
    #[test]
    fn a_member_called_like_a_field_is_not_the_account() {
        let purse = function(&pass(), "validate_purse");
        assert!(!purse.contains("letkeeper="), "{purse}");
    }

    fn named(tokens: TokenStream, fields: &[&str]) -> Vec<String> {
        let fields: Vec<ContextField> = fields
            .iter()
            .enumerate()
            .map(|(index, name)| ContextField {
                name: format_ident!("{}", name),
                ty: syn::parse_quote!(AccountView),
                attr: parse_account_attr(&[]).expect("no attributes"),
                index,
                synthetic: None,
            })
            .collect();
        let mut out = Vec::new();
        collect_field_refs(tokens, &fields, &mut out);
        out.into_iter().map(|(name, _)| name.to_string()).collect()
    }

    #[test]
    fn a_name_is_the_account_only_where_it_is_a_value() {
        let fields = ["vault", "owner", "len"];
        // A value, once, in the order it first appears, through groups.
        assert_eq!(
            named(
                quote! { [b"vault", owner.address().as_array(), &(vault.lamports() + owner.lamports()).to_le_bytes()] },
                &fields
            ),
            ["owner", "vault"]
        );
        // A member.
        assert!(named(quote! { config.load::<Config>()?.owner }, &fields).is_empty());
        // A path, at either end.
        assert!(named(quote! { vault::SEED }, &fields).is_empty());
        assert!(named(quote! { Layout::owner(data) }, &fields).is_empty());
        // The end of a range is a value. So is what follows one colon.
        assert_eq!(named(quote! { &data[..len] }, &fields), ["len"]);
        assert_eq!(named(quote! { &data[0..=len] }, &fields), ["len"]);
        assert_eq!(named(quote! { Pair { a: vault } }, &fields), ["vault"]);
    }
}
