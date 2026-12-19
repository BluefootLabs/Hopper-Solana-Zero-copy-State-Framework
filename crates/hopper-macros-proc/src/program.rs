//! `#[hopper_program]`, instruction dispatch codegen.
//!
//! Annotate a module to generate the Hopper entrypoint bridge plus a
//! `process_instruction` dispatcher based on instruction data discriminators.
//!
//! ```ignore
//! #[hopper_program]
//! mod vault {
//!     #[instruction(0)]
//!     fn initialize(ctx: &mut Context<'_>) -> ProgramResult { ... }
//!
//!     #[instruction(1)]
//!     fn deposit(ctx: Context<Deposit>, amount: u64) -> ProgramResult { ... }
//!     fn withdraw(ctx: Ctx<Withdraw>, amount: u64) -> ProgramResult { ... }
//!
//!     // Context declared with `#[instruction(amount: u64, nonce: u8)]`:
//!     // `ctx_args = 2` forwards the first two decoded args into
//!     // `Swap::bind_with_args(ctx, amount, nonce)?` so seed / constraint
//!     // expressions in the context struct can reference them by name.
//!     #[instruction(2, ctx_args = 2)]
//!     fn swap(ctx: Context<Swap>, amount: u64, nonce: u8) -> ProgramResult { ... }
//! }
//! ```

use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote, ToTokens};
use syn::{
    parse2, punctuated::Punctuated, spanned::Spanned, Attribute, Expr, ExprLit, FnArg,
    GenericArgument, Ident, Item, ItemFn, ItemMod, Lit, Meta, Pat, Path, PathArguments, Result,
    ReturnType, Token, Type, TypePath,
};

mod instruction_tags;
mod layout_lock;

/// A discovered instruction handler.
///
/// The discriminator is a `Vec<u8>` with length 1 for the legacy
/// single-byte form and length `N` (up to 8) for the multi-byte form.
/// Anchor programs use 8-byte SHA-256 prefixes; Quasar lets the author
/// pick any length. Hopper caps at 8 bytes because longer prefixes
/// cost CU at the dispatcher with no real uniqueness benefit past a
/// decent hash. Dispatch matches on the prefix of instruction_data.
#[derive(Debug, Clone)]
struct Handler {
    discriminator: Vec<u8>,
    fn_name: Ident,
    binding: ContextBinding,
    /// Authored value-argument names, parallel to `arg_types`. A
    /// non-identifier pattern (destructuring, `_`) falls back to the
    /// positional `arg{i}` so the manifest row is always well-formed.
    arg_names: Vec<String>,
    arg_types: Vec<Type>,
    /// Whether the handler carries the `#[receipt]` modifier, the
    /// per-instruction truth behind the manifest's `receipt_expected`
    /// column (a receipt is emitted on the Ok path iff the author
    /// opted in; the context-level `RECEIPT_EXPECTED` const only says
    /// the context is receipt-scope *capable*).
    receipt: bool,
    /// Maximum ordered account suffix accepted by this handler.
    remaining_accounts_max: Option<Expr>,
    instruction_policy: InstructionPolicyArgs,
    /// `T` for a handler declared `-> Result<T, ..>` with a `T` other than
    /// `()`. The dispatcher publishes the `Ok` value as return data and the
    /// manifest row names the type.
    returns: Option<Type>,
}

#[derive(Default)]
struct HandlerModifiers {
    pipeline: bool,
    receipt: bool,
    invariants: Vec<InvariantSpec>,
    /// `#[access_control(expr)]` pre-handler gates. Each expression is
    /// evaluated in handler scope (so it can reference `ctx`, any args,
    /// and any typed accessors) and must evaluate to `bool`. A false
    /// result bails with `ProgramError::MissingRequiredSignature` -
    /// the canonical Anchor default for access-control failures -
    /// unless the user wraps the call in a manual `require!(expr, err)`.
    /// Multiple attributes are ANDed in declaration order.
    access_control: Vec<Expr>,
    remaining_accounts_max: Option<Expr>,
}

/// A single `#[invariant(...)]` attribute on a handler.
///
/// Supports two forms:
/// - `#[invariant(cond)]`. bare condition, a violation returns
///   `ProgramError::InvalidAccountData` and leaves the receipt's
///   failure payload empty.
/// - `#[invariant(cond, err = MyError::Variant)]`. typed error
///   variant (declared via `#[hopper::error_code]`). On violation the
///   handler returns `ProgramError::Custom(MyError::Variant.code())`
///   and the receipt is stamped with the variant's code, its index
///   in `INVARIANT_TABLE`, and `FailureStage::Invariant`, closing the
///   on-chain → off-chain invariant chain.
struct InvariantSpec {
    condition: Expr,
    error_variant: Option<Expr>,
}

#[derive(Debug, Clone)]
enum ContextBinding {
    Raw,
    Typed { spec: Path },
}

/// Parsed `#[hopper::program(...)]` attribute arguments. Stored as
/// explicit per-field `Option<bool>` so a caller can supply partial
/// overrides (`#[hopper::program(strict = false)]` still implies the
/// other defaults from `HopperProgramPolicy::default_policy()`).
///
/// Named shorthand (`strict`, `raw`, `sealed`) pre-fills every field
/// to the matching `HopperProgramPolicy::*` constant; an explicit
/// `name = value` after the shorthand overrides individual levers.
#[derive(Default)]
struct ProgramPolicyArgs {
    strict: Option<bool>,
    enforce_token_checks: Option<bool>,
    allow_unsafe: Option<bool>,
    entrypoint: Option<bool>,
    split_account_scan: bool,
    /// Numeric refusal used by an existing full-account dispatch ABI.
    unknown_discriminator_error: Option<u32>,
    max_accounts: Option<usize>,
    profile: Option<ProgramProfile>,
    manifest: Option<ManifestProfile>,
    /// `builders = false` leaves the `ix` module out.
    builders: Option<bool>,
    /// Manifest-relative Anchor IDL supplying handler selectors.
    discriminators: Option<syn::LitStr>,
    layout_lock: Option<syn::LitStr>,
    require_all_instructions: Option<Span>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProgramProfile {
    Tiny,
    Strict,
    Audit,
    Raw,
}

/// Which of the three metadata tiers a program opts into. Mirrors
/// `hopper_core::manifest::ManifestProfile`; parsed from
/// `#[hopper::program(manifest = "offchain" | "onchain" | "governed")]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ManifestProfile {
    Offchain,
    Onchain,
    Governed,
}

impl ProgramPolicyArgs {
    /// Resolve unset levers from `HopperProgramPolicy::STRICT`.
    fn strict(&self) -> bool {
        self.strict.unwrap_or(true)
    }
    fn enforce_token_checks(&self) -> bool {
        self.enforce_token_checks.unwrap_or(true)
    }
    fn allow_unsafe(&self) -> bool {
        self.allow_unsafe.unwrap_or(true)
    }
    fn entrypoint(&self) -> bool {
        self.entrypoint.unwrap_or(true)
    }
    fn max_accounts(&self) -> Option<usize> {
        self.max_accounts
    }
    fn builders(&self) -> bool {
        self.builders.unwrap_or(true)
    }
    fn profile_tokens(&self) -> TokenStream {
        match self.profile.unwrap_or(ProgramProfile::Strict) {
            ProgramProfile::Tiny => quote! { ::hopper::__runtime::HopperProgramProfile::TINY },
            ProgramProfile::Strict => quote! { ::hopper::__runtime::HopperProgramProfile::STRICT },
            ProgramProfile::Audit => quote! { ::hopper::__runtime::HopperProgramProfile::AUDIT },
            ProgramProfile::Raw => quote! { ::hopper::__runtime::HopperProgramProfile::RAW },
        }
    }

    fn is_tiny_profile(&self) -> bool {
        matches!(self.profile, Some(ProgramProfile::Tiny))
    }

    fn manifest_tokens(&self) -> TokenStream {
        match self.manifest.unwrap_or(ManifestProfile::Offchain) {
            ManifestProfile::Offchain => {
                quote! { ::hopper::manifest::ManifestProfile::Offchain }
            }
            ManifestProfile::Onchain => {
                quote! { ::hopper::manifest::ManifestProfile::Onchain }
            }
            ManifestProfile::Governed => {
                quote! { ::hopper::manifest::ManifestProfile::Governed }
            }
        }
    }
}

impl HandlerModifiers {
    fn is_empty(&self) -> bool {
        !self.pipeline
            && !self.receipt
            && self.invariants.is_empty()
            && self.access_control.is_empty()
    }
}

/// Parsed per-handler `#[instruction(N, unsafe_memory, skip_token_checks, allow_arbitrary_cpi, ctx_args = K)]`
/// flags. Bare flag form only: `unsafe_memory` equivalent to
/// `unsafe_memory = true`.
///
/// `ctx_args = K` ties the handler to a typed context spec that was
/// declared with `#[instruction(name: Type, ...)]`. It tells the
/// dispatch codegen: "the first `K` decoded args belong to the context
/// binder. thread them to `bind_with_args(...)`. and *all* decoded
/// args (including those K) are still forwarded to the handler
/// function". Without it, a `#[hopper::context]` with instruction args
/// cannot compose with the `ctx: Context<MyAccounts>` sugar, because
/// the args-less `bind(...)` is intentionally not emitted for such
/// specs.
///
/// Validation rules applied later in `prepare_handler`:
/// - `ctx_args > 0` requires the leading parameter to be a typed
///   context (not `&mut Context<'_>`).
/// - `ctx_args` must be ≤ the number of handler value args, otherwise
///   the decoder would be asked for more than exist.
/// - `ctx_args` defaults to `0`, preserving the legacy behavior where
///   dispatch calls `bind(ctx)?` on argument-free context specs.
///
/// `cu = N` publishes the compute units the author measured for the
/// instruction. It becomes the manifest row's `cu_estimate`, from which
/// generated clients take the limit a transaction requests. Nothing is
/// published without it.
///
/// `shared_bind` trades compute units for size. Each handler normally gets
/// its own compiled copy of its context's checks, which the compiler folds
/// into it. Handlers marked `shared_bind` that take the same context call
/// one copy between them: about 30 compute units more per call, and the
/// checks are in the program once for all of them. It suits instructions
/// that run rarely.
#[derive(Default, Clone, Debug)]
struct InstructionPolicyArgs {
    unsafe_memory: bool,
    skip_token_checks: bool,
    allow_arbitrary_cpi: bool,
    shared_bind: bool,
    /// Translate failures from this instruction's typed account binding.
    bind_error: Option<Path>,
    decode_error: Option<Path>,
    /// Decode the final wire tail into the handler's authored argument type.
    parse_tail: Option<Path>,
    ctx_args: u8,
    /// Whether `ctx_args` was written. Left out, the context takes the
    /// leading arguments it declared: see [`Handler::infers_ctx_args`].
    ctx_args_given: bool,
    cu: u32,
}

impl Handler {
    /// Whether the context works out for itself how many of this handler's
    /// arguments it takes: a typed context, a handler with values, and no
    /// `ctx_args` written. The handler then hands the context references to
    /// all of them and the context's binder keeps the leading ones it
    /// declared with `#[instruction(..)]`. The binder is implemented for up
    /// to twelve values; a longer handler keeps the stated count, which is
    /// zero when nothing is written.
    fn infers_ctx_args(&self) -> bool {
        const MAX_INFERRED_ARGS: usize = 12;
        matches!(self.binding, ContextBinding::Typed { .. })
            && !self.arg_types.is_empty()
            && self.arg_types.len() <= MAX_INFERRED_ARGS
            && !self.instruction_policy.ctx_args_given
            && self.instruction_policy.ctx_args == 0
    }
}

pub(crate) enum SourceReport {
    Standalone,
    Facade,
}

pub fn expand(attr: TokenStream, item: TokenStream) -> Result<TokenStream> {
    expand_program(attr, item, SourceReport::Standalone)
}

pub(crate) fn expand_program(
    attr: TokenStream,
    item: TokenStream,
    report: SourceReport,
) -> Result<TokenStream> {
    let policy = parse_program_policy(attr)?;
    let mut input: ItemMod = parse2(item.clone()).map_err(|_| {
        syn::Error::new_spanned(
            &item,
            "hopper_program expects a module, e.g. `mod vault { ... }`",
        )
    })?;

    let mut handlers: Vec<Handler> = Vec::new();
    let mut key_forms = std::collections::BTreeMap::new();
    let mut key_bounds: Vec<Item> = Vec::new();
    if input.content.is_none() {
        return Err(syn::Error::new_spanned(
            &input,
            "hopper_program requires an inline module body",
        ));
    }
    let (_, items) = input.content.as_mut().expect("checked above");
    // Preserve the original module before prepare_handler rewrites its attributes.
    // The facade reexports the nested macro. Direct derive users can use Hopper
    // without its proc-macros feature, so their expansion carries a literal.
    let source_calls = match report {
        SourceReport::Facade => quote!(::hopper::__hopper_source_calls_json!(#item)),
        SourceReport::Standalone => {
            let json = crate::source_calls::analyze(items).to_string();
            quote!(#json)
        }
    };

    crate::observation::expand(items)?;
    let tags = policy
        .discriminators
        .as_ref()
        .map(instruction_tags::Imported::load)
        .transpose()?;
    for module_item in items.iter_mut() {
        if let Item::Fn(method) = module_item {
            if let Some(tags) = &tags {
                tags.fill(method)?;
            }
            let form = crate::key_argument::from_attrs(&method.attrs)?;
            method
                .attrs
                .retain(|a| !a.path().is_ident("account_key_arg"));
            if let Some(mut handler) = prepare_handler(method, policy.is_tiny_profile())? {
                method
                    .attrs
                    .retain(|attr| !attr.path().is_ident("instruction"));
                // A handler has one caller, the dispatch helper written
                // below. A program built alone is linked with LTO, which
                // folds the handler into it. A program that builds a
                // library next to itself (`crate-type = ["cdylib", "lib"]`,
                // the way to reach the `ix` builders from its own tests)
                // gets no LTO from cargo, and there a `pub fn` stays a
                // function of its own: the helper writes the context to the
                // stack and calls it. `#[inline]` makes the handler local to
                // its caller in both builds. An inline attribute the author
                // wrote wins, so `#[inline(never)]` keeps the separate frame.
                if !method.attrs.iter().any(|a| a.path().is_ident("inline")) {
                    method.attrs.push(syn::parse_quote!(#[inline]));
                }
                handler.fn_name = method.sig.ident.clone();
                if let Some(form) = form {
                    let ContextBinding::Typed { spec } = &handler.binding else {
                        return Err(syn::Error::new_spanned(
                            &method.sig,
                            "account_key_arg requires a typed account context",
                        ));
                    };
                    let position = handler
                        .arg_names
                        .iter()
                        .position(|n| wire_arg_name(&form.name) == *n)
                        .ok_or_else(|| {
                            syn::Error::new(
                                form.name.span(),
                                "expected an Address instruction argument",
                            )
                        })?;
                    if handler.instruction_policy.parse_tail.is_some()
                        && position + 1 == handler.arg_types.len()
                    {
                        return Err(syn::Error::new_spanned(
                            &form.name,
                            "a parsed tail cannot also be transported as an account key",
                        ));
                    }
                    handler.arg_types[position] = syn::parse_quote!(::hopper::prelude::Address);
                    let mut packed = handler.clone();
                    packed.fn_name = format_ident!("key_form_{}", handler.fn_name);
                    packed.discriminator = vec![form.tag];
                    let remaining = handler
                        .remaining_accounts_max
                        .clone()
                        .unwrap_or_else(|| syn::parse_quote!(0usize));
                    packed.remaining_accounts_max = Some(syn::parse_quote!((#remaining) + 1usize));
                    let limit = policy.max_accounts().map_or_else(
                        || quote!(::hopper::__runtime::MAX_TX_ACCOUNTS),
                        |n| quote!(#n),
                    );
                    key_bounds.push(syn::parse_quote! {
                        const _: () = assert!(#spec::ACCOUNT_ROOM + (#remaining) < #limit,
                            "account_key_arg requires room for its trailing account in the program account limit");
                    });
                    key_forms.insert(packed.fn_name.clone(), (handler.fn_name.clone(), position));
                    handlers.push(packed);
                }
                handlers.push(handler);
            } else if form.is_some() {
                return Err(syn::Error::new_spanned(
                    &method.sig,
                    "account_key_arg requires an instruction",
                ));
            }
        }
    }

    items.extend(key_bounds);
    if let Some(tags) = &tags {
        for handler in &handlers {
            tags.check(
                &handler.fn_name,
                &handler.discriminator,
                key_forms.contains_key(&handler.fn_name),
            )?;
        }
        if policy.require_all_instructions.is_some() {
            tags.require_all(
                handlers
                    .iter()
                    .filter(|handler| !key_forms.contains_key(&handler.fn_name))
                    .map(|handler| crate::names::plain(&handler.fn_name)),
            )?;
        }
        let path = &tags.path;
        items.push(syn::parse_quote! {
            const _: &[u8] = include_bytes!(#path);
        });
    }
    for handler in &handlers {
        let (ContextBinding::Typed { spec }, Some(_)) =
            (&handler.binding, &handler.remaining_accounts_max)
        else {
            continue;
        };
        // The packed key form of a handler declares one remaining account
        // of its own, the key. The handler it packs is the one that says
        // what it takes.
        if key_forms.contains_key(&handler.fn_name) {
            continue;
        }
        let message = format!(
            "`{}` declares remaining accounts, and its context has a `Rest<..>` or `InTurn<..>` \
             field, which takes every account after the context's own. Drop \
             `#[remaining_accounts]`, or take a fixed number of groups as an array",
            handler.fn_name
        );
        items.push(syn::parse_quote! {
            const _: () = assert!(!<#spec>::__HOPPER_GROUPS_TAKE_THE_REST, #message);
        });
    }
    if handlers.iter().any(|h| {
        key_forms.contains_key(&h.fn_name)
            && items
                .iter()
                .any(|i| matches!(i, Item::Fn(f) if f.sig.ident == h.fn_name))
    }) {
        return Err(syn::Error::new_spanned(
            &input,
            "instruction name collides with a generated account-key form",
        ));
    }
    if policy.is_tiny_profile() {
        for handler in &handlers {
            if handler.discriminator.len() != 1 {
                return Err(syn::Error::new_spanned(
                    &input,
                    format!(
                        "profile = \"tiny\" requires one-byte instruction discriminators; `{}` uses {} bytes",
                        handler.fn_name,
                        handler.discriminator.len()
                    ),
                ));
            }
        }
    }

    if handlers.is_empty() {
        return Err(syn::Error::new_spanned(
            &input,
            "hopper_program requires at least one #[instruction(N)] function",
        ));
    }

    // Sort for deterministic codegen AND correct dispatch ordering:
    // longer discriminators first so a 4-byte prefix can't be shadowed
    // by a 1-byte prefix it happens to start with. Within a length,
    // sort by bytes so the emitted `if` chain is stable.
    handlers.sort_by(|a, b| {
        b.discriminator
            .len()
            .cmp(&a.discriminator.len())
            .then_with(|| a.discriminator.cmp(&b.discriminator))
    });

    // Exact-duplicate detection. Two handlers with the same bytes is
    // always a bug, no matter the length.
    for i in 0..handlers.len() {
        for j in (i + 1)..handlers.len() {
            if handlers[i].discriminator == handlers[j].discriminator {
                return Err(syn::Error::new_spanned(
                    &input,
                    format!(
                        "duplicate instruction discriminator {:02x?}: `{}` and `{}`",
                        handlers[i].discriminator, handlers[i].fn_name, handlers[j].fn_name,
                    ),
                ));
            }
        }
    }

    // Prefix-shadow detection. If handler A's discriminator is a
    // strict prefix of handler B's, then B's bytes coming in would
    // match A's prefix first (in the sorted-by-length-desc emission,
    // B runs first, which is correct ordering, but the program author
    // probably didn't intend it). Flag it so the author either
    // lengthens A or shortens B.
    for i in 0..handlers.len() {
        for j in 0..handlers.len() {
            if i == j {
                continue;
            }
            let short = &handlers[i].discriminator;
            let long = &handlers[j].discriminator;
            if short.len() < long.len() && long.starts_with(short) {
                return Err(syn::Error::new_spanned(
                    &input,
                    format!(
                        "instruction discriminator {:02x?} (`{}`) is a prefix of {:02x?} (`{}`). Either lengthen the shorter one or shorten the longer one so the dispatcher can distinguish them unambiguously.",
                        short, handlers[i].fn_name, long, handlers[j].fn_name,
                    ),
                ));
            }
        }
    }

    // ── Self-CPI event sink (`event_cpi`) ──────────────────────────────
    //
    // `#[hopper::context(event_cpi)]` advertises `EVENT_CPI = true` on
    // the spec type (the same const-advertisement shape as
    // `EMIT_TOUCH_MAP`). The dispatcher cannot know at MACRO time
    // whether any bound context opted in, contexts are usually
    // declared outside the module; so it emits a module const
    // `__HOPPER_EVENT_CPI_ENABLED` that ORs `EVENT_CPI` across every
    // typed context spec referenced by a handler, and guards the
    // reserved `[0xE0, 0x1E]` event sink behind it. The OR resolves at
    // type-check time and const-folds:
    //
    // - some bound context opted in → marker-prefixed instruction data
    //   routes to the runtime's authenticated `handle_event_sink`
    //   (marker + signer + on-chain PDA pin), so the author writes no
    //   sentinel handler at all;
    // - no context opted in → the guard folds to `false`, the sink
    //   helper collapses to the same `InvalidInstructionData` the
    //   fallthrough arm returns, and the dispatch hot path is
    //   untouched (unknown-discriminator semantics are preserved
    //   byte-for-byte).
    //
    // Programs with ONLY raw `&mut Context<'_>` handlers have no typed
    // spec to consult, so nothing is emitted and their expansion stays
    // byte-identical; raw handlers keep the documented manual-sentinel
    // path (the same exclusion the touch-map emit documents).
    let mut typed_specs: Vec<Path> = Vec::new();
    for handler in &handlers {
        if let ContextBinding::Typed { spec } = &handler.binding {
            if !typed_specs
                .iter()
                .any(|seen| quote!(#seen).to_string() == quote!(#spec).to_string())
            {
                typed_specs.push(spec.clone());
            }
        }
    }
    // A user discriminator that collides with the reserved marker,
    // exactly `[0xE0]` (which would shadow every marker-prefixed
    // payload) or anything starting `[0xE0, 0x1E]` (which would shadow
    // specific events), cannot coexist with a live sink. Whether any
    // context opted in is unknowable here, so the collision lowers to a
    // const-assert on `__HOPPER_EVENT_CPI_ENABLED` that fails the
    // downstream build ONLY when both the colliding discriminator and
    // an opted-in context exist; the sink arm itself is withheld.
    let imported_marker = tags
        .as_ref()
        .is_some_and(|tags| tags.overlapping(&[0xE0, 0x1E]).is_some());
    let marker_conflict = imported_marker
        || handlers.iter().any(|h| {
            h.discriminator.as_slice() == [0xE0]
                || (h.discriminator.len() >= 2
                    && h.discriminator[0] == 0xE0
                    && h.discriminator[1] == 0x1E)
        });
    let event_sink_live = !typed_specs.is_empty() && !marker_conflict;

    // Fast path: every discriminator is exactly one byte. Emit the
    // dense `match data[0] { b => handler, ... }` form so the compiler
    // keeps the jump-table optimization. Anchor programs that never
    // touched the multi-byte syntax see byte-for-byte identical
    // codegen to the pre-multi-byte Hopper.
    let all_single_byte = handlers.iter().all(|h| h.discriminator.len() == 1);
    // Tiny profile: the count-exact entrypoint calls a per-instruction
    // `__hopper_exact_*` helper that returns the entry's `u64` code itself,
    // so the entry is `call; exit` with no result test and no success code
    // held across the call. That helper is the out-of-line frame; the
    // `Result` helper inlines into it. The scanning `process_instruction`
    // that also names the `Result` helpers is never called from a tiny
    // program's SBF entrypoint, so inlining them there cannot grow a frame
    // that runs on chain.
    let tiny = policy.is_tiny_profile();
    if tiny && !typed_specs.is_empty() {
        items.push(syn::parse2(quote! {
            #[doc(hidden)]
            const __HOPPER_CREATE_MODE: u32 = if 0usize #( + <#typed_specs>::__HOPPER_HELD_CREATES )* > 1 {
                ::hopper::hopper_runtime::system::SHARED_CREATE_SITE
            } else { 0 };
        })?);
    }
    let dispatch_inline = if tiny {
        quote! { #[inline(always)] }
    } else {
        quote! { #[inline(never)] }
    };
    let dispatch_helpers: Vec<(Vec<u8>, Ident, Item)> = handlers
        .iter()
        .enumerate()
        .map(|(index, h)| {
            let helper = format_ident!("__hopper_dispatch_{}", h.fn_name);
            // Each helper asks for its own copy of the context's bind. Site
            // 0 is a bind called from anywhere else, and the one a handler
            // marked `shared_bind` asks for.
            let site = if h.instruction_policy.shared_bind {
                0
            } else {
                // A handler that calls `release` gives an account back before
                // it returns, and one that calls `resize` or `resize_paid_by`
                // gives it up for the length of that call. Its holds stay the
                // kind a drop gives back: every path out of it then restores
                // the account, and the compiler can drop the pair of stores
                // where nothing looks in between. Missing a call made
                // somewhere else costs one store and changes nothing the
                // program does. A handler that never names its context is
                // treated the same way: it uses no hold at all.
                // Bit 30 is the runtime's `DROPPED_HOLDS_SITE`.
                (index as u32 + 1)
                    | if handler_ends_a_hold(items, h) {
                        1 << 30
                    } else {
                        0
                    }
            };
            let invocation =
                handler_invocation_form(h, key_forms.get(&h.fn_name), tiny, site, false);
            // `pub(crate)` so the count-exact entrypoint emitted beside the
            // module (tiny profile) can name the helper directly.
            let item = syn::parse2(quote! {
                #[doc(hidden)]
                #dispatch_inline
                pub(crate) fn #helper(
                    ctx: &mut ::hopper::prelude::Context<'_>,
                    data: &[u8],
                ) -> ::core::result::Result<(), ::hopper::__runtime::ProgramError> {
                    #invocation
                }
            })?;
            Ok::<_, syn::Error>((h.discriminator.clone(), helper, item))
        })
        .collect::<Result<_>>()?;
    // The count-exact entrypoint dispatches one handler and returns, so the
    // bind it makes may take holds that last the instruction. That is a
    // property of who calls, and `process_instruction` can be called twice,
    // so the entrypoint gets a copy of each helper whose site says so.
    let entry_helpers: Vec<Item> = if tiny {
        handlers
            .iter()
            .enumerate()
            .map(|(index, h)| {
                let helper = format_ident!("__hopper_entry_{}", h.fn_name);
                let site = if h.instruction_policy.shared_bind {
                    0
                } else {
                    (index as u32 + 1)
                        | if handler_ends_a_hold(items, h) {
                            1 << 30
                        } else {
                            0
                        }
                };
                let invocation =
                    handler_invocation_form(h, key_forms.get(&h.fn_name), tiny, site, true);
                syn::parse2(quote! {
                    #[doc(hidden)]
                    #[inline(always)]
                    pub(crate) fn #helper(
                        ctx: &mut ::hopper::prelude::Context<'_>,
                        data: &[u8],
                    ) -> ::core::result::Result<(), ::hopper::__runtime::ProgramError> {
                        #invocation
                    }
                })
            })
            .collect::<Result<_>>()?
    } else {
        Vec::new()
    };
    // A program with one instruction has no second frame to keep apart, so
    // its helper folds into the entrypoint and the call, the return and the
    // argument moves between them go away. In multi-instruction tiny programs,
    // small register-only leaf contexts (`__HOPPER_LEAF_BIND`) with scalar
    // arguments whose handler body performs no CPI, lamport transfer or
    // logging fold directly into the entrypoint via a single monomorphized
    // specialization, while heavy or CPI handlers keep their own frame.
    let exact_helpers: Vec<Item> = if tiny {
        let mut out = Vec::with_capacity(handlers.len());
        for h in &handlers {
            let helper = format_ident!("__hopper_entry_{}", h.fn_name);
            let exact = format_ident!("__hopper_exact_{}", h.fn_name);
            let floor = exact_account_floor(h);
            if !h.arg_types.is_empty() && !key_forms.contains_key(&h.fn_name) {
                let width = format_ident!("__hopper_payload_width_{}", h.fn_name);
                let types = &h.arg_types;
                // Resolve aliases and module-private argument types in the
                // same scope as the decoder that consumes them.
                out.push(syn::parse2(quote! {
                    #[doc(hidden)]
                    #[allow(non_upper_case_globals)]
                    pub(super) const #width: ::core::option::Option<usize> =
                        ::hopper::__macro_support::exact_args_len(&[
                            #(::hopper::__macro_support::fixed_arg_len::<#types>()),*
                        ]);
                })?);
            }
            // The direct one-view entrypoint can fold its errors into the
            // caller. Larger contexts still share the cold conversion.
            let refusal = match &h.binding {
                ContextBinding::Typed { spec }
                    if handlers.len() == 1 && h.remaining_accounts_max.is_none() =>
                {
                    quote! {
                        if <#spec>::ACCOUNT_ROOM == 1 {
                            ::hopper::__runtime::entry_refusal_single(error)
                        } else {
                            ::hopper::__runtime::entry_refusal(error)
                        }
                    }
                }
                // Keeping owner words live for PDA verification also keeps
                // a shared converter's error payload live through the layout
                // guards. Let these arms fold known errors into local exits.
                ContextBinding::Typed { spec } if handlers.len() > 1 => quote! {
                    if <#spec>::__HOPPER_OWNER_WORDS {
                        ::hopper::__runtime::entry_refusal_single(error)
                    } else {
                        ::hopper::__runtime::entry_refusal(error)
                    }
                },
                _ => quote! { ::hopper::__runtime::entry_refusal(error) },
            };
            let body = quote! {
                // SAFETY: the caller's contract, restated for the
                // optimizer so the binder's count test and the
                // argument decoder's length test fold away.
                unsafe { ::hopper::__runtime::assume_entry_checked(accounts, #floor, data) };
                // SAFETY: this helper is only called from the top-level
                // Solana VM entrypoint before any `WriteGate` can be
                // installed on the fresh invocation heap.
                let mut ctx = unsafe {
                    ::hopper::prelude::Context::new_from_entrypoint(program_id, accounts, data)
                };
                match #helper(&mut ctx, data) {
                    ::core::result::Result::Ok(()) => ::hopper::__runtime::__hopper_native::SUCCESS,
                    ::core::result::Result::Err(error) => #refusal,
                }
            };
            let leaf_candidate_spec = if handlers.len() > 1
                && !h.instruction_policy.shared_bind
                && h.remaining_accounts_max.is_none()
                && h.returns.is_none()
                && !h.receipt
                && is_scalar_leaf_args(&h.arg_types)
                && items.iter().any(|i| {
                    matches!(
                        i,
                        Item::Fn(f)
                            if f.sig.ident == h.fn_name
                                && !f.attrs.iter().any(|a| a.path().is_ident("inline") && a.to_token_stream().to_string().contains("never"))
                                && !tokens_contain_non_leaf_ident(f.block.to_token_stream())
                    )
                })
            {
                match &h.binding {
                    ContextBinding::Typed { spec } => Some(spec),
                    ContextBinding::Raw => None,
                }
            } else {
                None
            };
            let from_frame = format_ident!("__hopper_from_frame_{}", h.fn_name);
            let frame_candidate = match &leaf_candidate_spec {
                Some(spec)
                    if !h.arg_types.is_empty()
                        && !key_forms.contains_key(&h.fn_name)
                        && h.instruction_policy.decode_error.is_none() =>
                {
                    let width = format_ident!("__hopper_payload_width_{}", h.fn_name);
                    quote! {
                        <#spec>::__HOPPER_SINGLE_CREATE
                            && <#spec>::REQUIRED_ACCOUNT_COUNT == <#spec>::ACCOUNT_ROOM
                            && #width.is_some()
                            && ::hopper::__runtime::__hopper_native::raw_input::SIMD_0449_TABLE_ENABLED
                    }
                }
                _ => quote! { false },
            };
            if !h.arg_types.is_empty()
                && !key_forms.contains_key(&h.fn_name)
                && h.instruction_policy.decode_error.is_none()
            {
                out.push(syn::parse2(quote! {
                    #[doc(hidden)]
                    #[allow(non_upper_case_globals)]
                    pub(super) const #from_frame: bool = #frame_candidate;
                })?);
            }
            if handlers.len() == 1 {
                out.push(syn::parse2(quote! {
                    #[inline(always)]
                    /// # Safety
                    ///
                    /// `accounts` holds at least this instruction's
                    /// required accounts and `data` is not empty. The
                    /// count-exact entrypoint dispatches on `data[0]` and
                    /// tests the loader's count before it calls here.
                    #[doc(hidden)]
                    pub(crate) unsafe fn #exact<'a>(
                        program_id: &'a ::hopper::__runtime::Address,
                        accounts: &'a [::hopper::__runtime::AccountView<'a>],
                        data: &'a [u8],
                    ) -> u64 {
                        #body
                    }
                })?);
            } else if let Some(spec) = leaf_candidate_spec {
                let bind_only = h.arg_types.is_empty() && items.iter().any(|item| {
                    matches!(item, Item::Fn(f) if f.sig.ident == h.fn_name && returns_unit_success(f))
                });
                out.push(syn::parse2(quote! {
                    #[inline(always)]
                    /// # Safety
                    ///
                    /// `accounts` holds at least this instruction's
                    /// required accounts and `data` is not empty. The
                    /// count-exact entrypoint dispatches on `data[0]` and
                    /// tests the loader's count before it calls here.
                    #[doc(hidden)]
                    pub(crate) unsafe fn #exact<'a>(
                        program_id: &'a ::hopper::__runtime::Address,
                        accounts: &'a [::hopper::__runtime::AccountView<'a>],
                        data: &'a [u8],
                    ) -> u64 {
                        trait __HopperLeafDispatch {
                            /// # Safety
                            ///
                            /// Same contract as the enclosing exact-count entrypoint helper:
                            /// `accounts` holds at least this instruction's required accounts,
                            /// `data` is non-empty, and execution is at the top-level VM entry.
                            unsafe fn run<'b>(
                                program_id: &'b ::hopper::__runtime::Address,
                                accounts: &'b [::hopper::__runtime::AccountView<'b>],
                                data: &'b [u8],
                            ) -> u64;
                        }
                        struct __HopperLeafMode<const LEAF: bool>;
                        impl<__HopperGate> __HopperLeafDispatch
                            for (__HopperLeafMode<true>, ::core::marker::PhantomData<__HopperGate>)
                        {
                            #[inline(always)]
                            // SAFETY: implements `__HopperLeafDispatch::run` under its exact
                            // count, non-empty instruction data, and top-level VM entry contract.
                            unsafe fn run<'b>(
                                program_id: &'b ::hopper::__runtime::Address,
                                accounts: &'b [::hopper::__runtime::AccountView<'b>],
                                data: &'b [u8],
                            ) -> u64 {
                                #body
                            }
                        }
                        impl<__HopperGate> __HopperLeafDispatch
                            for (__HopperLeafMode<false>, ::core::marker::PhantomData<__HopperGate>)
                        {
                            #[inline(never)]
                            // SAFETY: implements `__HopperLeafDispatch::run` under its exact
                            // count, non-empty instruction data, and top-level VM entry contract.
                            unsafe fn run<'b>(
                                program_id: &'b ::hopper::__runtime::Address,
                                accounts: &'b [::hopper::__runtime::AccountView<'b>],
                                data: &'b [u8],
                            ) -> u64 {
                                #body
                            }
                        }
                        // The one-pointer adapter already owns a separate stack
                        // frame, so the dispatcher can inline into that adapter.
                        const __HOPPER_IS_LEAF: bool = <#spec>::__HOPPER_LEAF_BIND || (#frame_candidate)
                            || (#bind_only && <#spec>::__HOPPER_PLAIN_CREATE);
                        // SAFETY: forwards this function's contract unchanged.
                        unsafe {
                            <(
                                __HopperLeafMode<__HOPPER_IS_LEAF>,
                                ::core::marker::PhantomData<()>,
                            ) as __HopperLeafDispatch>::run(program_id, accounts, data)
                        }
                    }
                })?);
            } else {
                out.push(syn::parse2(quote! {
                    #[inline(never)]
                    /// # Safety
                    ///
                    /// `accounts` holds at least this instruction's
                    /// required accounts and `data` is not empty. The
                    /// count-exact entrypoint dispatches on `data[0]` and
                    /// tests the loader's count before it calls here.
                    #[doc(hidden)]
                    pub(crate) unsafe fn #exact<'a>(
                        program_id: &'a ::hopper::__runtime::Address,
                        accounts: &'a [::hopper::__runtime::AccountView<'a>],
                        data: &'a [u8],
                    ) -> u64 {
                        #body
                    }
                })?);
            }
        }
        out
    } else {
        Vec::new()
    };

    // Fn-pointer-table eligibility: every discriminator is one byte
    // AND together they form the dense range 0..=N-1. The handlers are
    // already sorted bytes-ascending within the single-byte length
    // class (see the sort above), so "index == byte" is a complete
    // contiguity test: N distinct sorted bytes matching 0..N leave no
    // gaps and no offset.
    let contiguous_from_zero = all_single_byte
        && handlers
            .iter()
            .enumerate()
            .all(|(index, h)| usize::from(h.discriminator[0]) == index);

    // Instruction-level disassembly (CU-path audit, 2026-07-07) showed the
    // indirect `callx` costs ~7 instructions of setup plus lost inlining,
    // a small dispatch `match` (2 instructions for N=1) beats the table
    // until roughly 6-10 arms. Only emit the table when it can win.
    const MIN_TABLE_DISPATCH_ARMS: usize = 8;
    let table_worthwhile = handlers.len() >= MIN_TABLE_DISPATCH_ARMS;

    // Data no handler of this program takes, under the name a program built
    // with `check-logs` logs for it. Without the feature this is the error
    // itself, the tokens the dispatcher always had.
    let unknown_line = "dispatch failed: unknown instruction";
    let unknown_error = match policy.unknown_discriminator_error {
        Some(code) => quote!(::hopper::__runtime::ProgramError::Custom(#code)),
        None => quote!(::hopper::__runtime::ProgramError::InvalidInstructionData),
    };
    let unknown = quote! {
        ::hopper::__runtime::__hopper_named_refusal!(
            #unknown_line,
            #unknown_error,
            ::core::result::Result::Err(#unknown_error,)
        )
    };

    // Slow path entries for the multi-byte case. Emitted as an
    // ordered `if data.starts_with(&[...]) { ... } else if ...` chain
    // because `match` in Rust cannot branch on a variable-length slice
    // prefix.
    let dispatch_body = if contiguous_from_zero && table_worthwhile && policy.is_tiny_profile() {
        // `profile = "tiny"` + dense 0..=N-1 discriminators: dispatch
        // through a static fn-pointer table instead of a `match`. On
        // sBPF, LLVM lowers the indirect call to a single `callx`
        // (~5 CU), beating the compare-and-branch ladder the `match`
        // form can degrade into. The table is a `static`, so it is
        // const-evaluated into rodata - no lazy init, no_std-safe.
        //
        // Error semantics are byte-identical to the `match` form:
        // empty data and any byte >= N both return
        // `ProgramError::InvalidInstructionData`. Argument decoding is
        // untouched because the table holds the exact same
        // `__hopper_dispatch_*` helpers the match arms call.
        let table_len = handlers.len();
        let helper_idents: Vec<&Ident> = dispatch_helpers
            .iter()
            .map(|(_, helper, _)| helper)
            .collect();
        // Sink integration for the table form: the marker's first byte
        // (0xE0 = 224) is out of the dense 0..N range whenever the
        // table is sink-eligible (a table covering 224 means a handler
        // OWNS `[0xE0]`, which `marker_conflict` catches), so the check
        // lives inside the existing >= bounds-miss branch, zero cost
        // for every real instruction.
        let table_sink_check: TokenStream = if event_sink_live {
            quote! {
                if __hopper_disc == 0xE0usize {
                    return __hopper_dispatch_event_sink(ctx, data);
                }
            }
        } else {
            TokenStream::new()
        };
        quote! {
            if data.is_empty() {
                return #unknown;
            }
            static __HOPPER_DISPATCH_TABLE: [
                for<'ctx, 'view, 'data> fn(
                    &'ctx mut ::hopper::prelude::Context<'view>,
                    &'data [u8],
                ) -> ::core::result::Result<(), ::hopper::__runtime::ProgramError>;
                #table_len
            ] = [ #(#helper_idents),* ];
            let __hopper_disc = data[0] as usize;
            if __hopper_disc >= #table_len {
                #table_sink_check
                return #unknown;
            }
            __HOPPER_DISPATCH_TABLE[__hopper_disc](ctx, data)
        }
    } else if all_single_byte {
        let match_arms: Vec<TokenStream> = handlers
            .iter()
            .zip(dispatch_helpers.iter())
            .map(|(h, (_, helper, _))| {
                let byte = h.discriminator[0];
                quote! { #byte => #helper(ctx, data), }
            })
            .collect();
        // Sink integration for the match form: one more literal arm on
        // the marker's first byte, before the fallthrough. The arm is a
        // plain helper call like every other, so the jump-table shape
        // survives; the helper itself validates the second marker byte.
        // `marker_conflict` guarantees no user arm already claims 0xE0.
        let match_sink_arm: TokenStream = if event_sink_live {
            quote! { 0xE0u8 => __hopper_dispatch_event_sink(ctx, data), }
        } else {
            TokenStream::new()
        };
        quote! {
            if data.is_empty() {
                return #unknown;
            }
            match data[0] {
                #(#match_arms)*
                #match_sink_arm
                _ => #unknown,
            }
        }
    } else {
        // Prefix-match chain, longest first.
        let arms: Vec<TokenStream> = handlers
            .iter()
            .zip(dispatch_helpers.iter())
            .map(|(h, (_, helper, _))| {
                let bytes = &h.discriminator;
                let byte_lits: Vec<u8> = bytes.clone();
                quote! {
                    if data.starts_with(&[ #(#byte_lits),* ]) {
                        return #helper(ctx, data);
                    }
                }
            })
            .collect();
        // Sink integration for the chain form: one more prefix test
        // after every user arm (order is safe: `marker_conflict` bars
        // any user discriminator that is `[0xE0]` or `[0xE0, 0x1E, ..]`,
        // so no earlier arm can shadow the marker and the marker cannot
        // shadow any user arm).
        let chain_sink_check: TokenStream = if event_sink_live {
            quote! {
                if data.starts_with(&[0xE0u8, 0x1Eu8]) {
                    return __hopper_dispatch_event_sink(ctx, data);
                }
            }
        } else {
            TokenStream::new()
        };
        quote! {
            #(#arms)*
            #chain_sink_check
            #unknown
        }
    };

    // Apply per-handler policy: when the program disallows unsafe and
    // the handler does not opt back in via `unsafe_memory`, emit
    // `#[deny(unsafe_code)]` on the handler. Surfacing it as an
    // attribute (rather than wrapping the function body) keeps the
    // policy visible in `cargo expand` output.
    if !policy.allow_unsafe() {
        for module_item in items.iter_mut() {
            let Item::Fn(method) = module_item else {
                continue;
            };
            let Some(handler) = handlers.iter().find(|h| h.fn_name == method.sig.ident) else {
                continue;
            };
            if handler.instruction_policy.unsafe_memory {
                continue;
            }
            method.attrs.push(syn::parse_quote!(#[deny(unsafe_code)]));
        }
    }

    // Emit per-handler `<HANDLER>_POLICY: HopperInstructionPolicy`
    // constants so downstream code can branch on them at compile time
    // the same way it branches on `HOPPER_PROGRAM_POLICY`.
    for handler in handlers.iter() {
        if key_forms.contains_key(&handler.fn_name) {
            continue;
        }
        let const_name = format_ident!(
            "{}_POLICY",
            crate::names::plain(&handler.fn_name).to_uppercase()
        );
        let unsafe_memory = handler.instruction_policy.unsafe_memory;
        let skip_token_checks = handler.instruction_policy.skip_token_checks;
        let allow_arbitrary_cpi = handler.instruction_policy.allow_arbitrary_cpi;
        let ctx_args = match &handler.binding {
            ContextBinding::Typed { spec } if handler.infers_ctx_args() => {
                quote! { <#spec>::CONTEXT_ARGS.len() as u8 }
            }
            _ => {
                let stated = handler.instruction_policy.ctx_args;
                quote! { #stated }
            }
        };
        items.push(syn::parse_quote! {
            #[allow(non_upper_case_globals, dead_code)]
            pub const #const_name: ::hopper::__runtime::HopperInstructionPolicy =
                ::hopper::__runtime::HopperInstructionPolicy {
                    unsafe_memory: #unsafe_memory,
                    skip_token_checks: #skip_token_checks,
                    allow_arbitrary_cpi: #allow_arbitrary_cpi,
                    ctx_args: #ctx_args,
                };
        });
    }

    // Emit the program-level policy const at module scope so handlers
    // can consult it via `super::HOPPER_PROGRAM_POLICY.<lever>`.
    let strict = policy.strict();
    let enforce_token_checks = policy.enforce_token_checks();
    let allow_unsafe = policy.allow_unsafe();
    let profile = policy.profile_tokens();
    items.push(syn::parse_quote! {
        #[allow(dead_code)]
        pub const HOPPER_PROGRAM_POLICY: ::hopper::__runtime::HopperProgramPolicy =
            ::hopper::__runtime::HopperProgramPolicy {
                strict: #strict,
                enforce_token_checks: #enforce_token_checks,
                allow_unsafe: #allow_unsafe,
            };
    });

    items.push(syn::parse_quote! {
        #[allow(dead_code)]
        pub const HOPPER_PROGRAM_PROFILE: ::hopper::__runtime::HopperProgramProfile = #profile;
    });

    let manifest_profile = policy.manifest_tokens();
    items.push(syn::parse_quote! {
        /// Which metadata tier this program opts into (Tier 2/3).
        /// Defaults to `Offchain`; set with `#[hopper::program(manifest = "...")]`.
        #[allow(dead_code)]
        pub const HOPPER_PROGRAM_MANIFEST_PROFILE: ::hopper::manifest::ManifestProfile =
            #manifest_profile;
    });

    // ── Manifest schema statics (Phase B) ──────────────────────────────
    //
    // Everything `hopper::program_manifest!` needs from the program side,
    // emitted with zero authoring:
    //
    // - `__HOPPER_INSTRUCTION_DESCRIPTORS`: one `InstructionDescriptor`
    //   row per TYPED handler (`ctx: Ctx<Spec>` / `Context<Spec>`), in
    //   dispatch order. RAW `&mut Context<'_>` handlers are skipped,
    //   their account shape is opaque to the schema layer (no spec type
    //   to consult), the same exclusion the touch-map/event-sink emits
    //   document. `tag` remains byte zero for compact/legacy lookup while
    //   `discriminator` publishes the exact 1..=8-byte dispatch prefix.
    // - per-row account lists CONVERTED at const-eval from the spec's
    //   `SCHEMA_METADATA.accounts` through the module-level LEN-const
    //   copy-loop pattern (`__HOPPER_SCHEMA_ACCOUNTS`'s shape), so
    //   composed/optional/event_cpi contexts of ANY flattened length
    //   convert without small-literal assumptions and the published
    //   list can never drift from the enforced one.
    // - `__HOPPER_CONTEXT_DESCRIPTORS`: each distinct bound spec's
    //   `SCHEMA_METADATA`, verbatim.
    //
    // Columns the macro cannot know are never fabricated: `args` sizes
    // come from a fixed wire-size table (`0` = unknown), `capabilities`
    // / `policy_pack` stay empty, and `cu_estimate` is the handler's
    // `cu = N` when it states one and `0` otherwise.
    let mut instruction_rows: Vec<TokenStream> = Vec::new();
    let mut address_visitors = Vec::new();
    let mut fixed_visitors = Vec::new();
    let mut group_visitors = Vec::new();
    let mut seed_visitors = Vec::new();
    for handler in &handlers {
        if key_forms.contains_key(&handler.fn_name) {
            continue;
        }
        let ContextBinding::Typed { spec } = &handler.binding else {
            continue;
        };
        let fn_name = &handler.fn_name;
        let fn_name_str = crate::names::plain(fn_name);
        let accounts_arr_ident = format_ident!("__HOPPER_IX_{}_ACCOUNTS", fn_name);
        // What each argument is, as its decoder declares it. A recipe that
        // seeds an address with an argument spelled through a type alias
        // gets its integer from here.
        let arg_kinds: Vec<TokenStream> = handler
            .arg_types
            .iter()
            .map(|arg_ty| arg_wire_metadata(arg_ty).2)
            .collect();
        address_visitors.push(quote! {
            #spec::__hopper_visit_address_recipes(&mut |recipe, roles, constants| {
                if roles.iter().all(|role| #accounts_arr_ident.iter().filter(|a| a.name == *role).count() == 1) {
                    if let Some(text) = ::hopper::hopper_schema::address_recipe_text(
                        recipe, constants, &[#(#arg_kinds),*],
                    ) {
                        recipes.push((#fn_name_str, text));
                    }
                }
            });
        });
        // An address is 32 bytes, and it belongs to the one account of
        // the row with that name. A nested context can repeat a name, and
        // then no row is the one meant.
        fixed_visitors.push(quote! {
            #spec::__hopper_visit_fixed_addresses(&mut |role, bytes| {
                if let Ok(address) = <[u8; 32] as ::core::convert::TryFrom<&[u8]>>::try_from(bytes) {
                    if #accounts_arr_ident.iter().filter(|a| a.name == role).count() == 1 {
                        emit(#fn_name_str, role, address);
                    }
                }
            });
        });
        // A group field is one row of the instruction's groups, and an
        // account one row of that group, by the names the derive gave them.
        group_visitors.push(quote! {
            #spec::__hopper_visit_group_addresses(&mut |group, account, bytes| {
                if let Ok(address) = <[u8; 32] as ::core::convert::TryFrom<&[u8]>>::try_from(bytes) {
                    emit(#fn_name_str, group, account, address);
                }
            });
        });
        // The account is the one row of its name, and so is each account
        // its seeds name, the rule a recipe follows. A seed longer than an
        // address can hold derives nothing, and then none is written.
        seed_visitors.push(quote! {
            #spec::__hopper_visit_seed_bytes(&mut |roles, seeds| {
                let placed = roles.iter().all(|role| {
                    #accounts_arr_ident.iter().filter(|a| a.name == *role).count() == 1
                });
                if let (true, Some(role)) = (placed, roles.first()) {
                    if seeds.iter().all(|(_, bytes)| bytes.len() <= 32) {
                        for (place, bytes) in seeds {
                            emit(#fn_name_str, *role, *place, bytes);
                        }
                    }
                }
            });
        });
        let tag_byte = handler.discriminator[0];
        let discriminator = &handler.discriminator;
        let accounts_len_ident = format_ident!("__HOPPER_IX_{}_ACCOUNTS_LEN", fn_name);

        // Length lives at MODULE level (same rationale as the context
        // macro's `__HOPPER_{Name}_WRITE_RANGES_LEN`): an array length is
        // an anonymous const, and routing it through a named const keeps
        // the copy-loop below fully concrete for any account count.
        items.push(syn::parse_quote! {
            #[doc(hidden)]
            #[allow(non_upper_case_globals, dead_code)]
            pub const #accounts_len_ident: usize =
                #spec::SCHEMA_METADATA.accounts.len();
        });
        items.push(syn::parse_quote! {
            /// Manifest `AccountEntry` rows for one typed handler,
            /// converted at const-eval from the bound context's
            /// `SCHEMA_METADATA.accounts`. `name` / `writable` /
            /// `signer` / `layout_ref` / `seeds` carry over verbatim.
            #[doc(hidden)]
            #[allow(non_upper_case_globals, dead_code)]
            pub const #accounts_arr_ident:
                [::hopper::hopper_schema::AccountEntry; #accounts_len_ident] = {
                let __src = #spec::SCHEMA_METADATA.accounts;
                // Descriptor count and the module-level length const are
                // the same contract; a mismatch is a macro bug and must
                // fail the build, not ship a lying manifest.
                assert!(
                    __src.len() == #accounts_len_ident,
                    "instruction account conversion must cover the context's full descriptor set"
                );
                let mut __out =
                    [::hopper::hopper_schema::AccountEntry::PROVIDED; #accounts_len_ident];
                let mut __i = 0;
                while __i < __src.len() {
                    __out[__i] = ::hopper::hopper_schema::AccountEntry {
                        name: __src[__i].name,
                        writable: __src[__i].writable,
                        signer: __src[__i].signer,
                        layout_ref: __src[__i].layout_ref,
                        seeds: __src[__i].seeds,
                        address: None,
                        variants: __src[__i].variants,
                    };
                    __i += 1;
                }
                __out
            };
        });

        // The context binder receives the first `ctx_args` decoded handler
        // values by position, while parametric Effect ABI rules identify
        // selectors by their context argument names. Pin both views together
        // at const-eval so reordering `(b, a)` in a handler cannot make the
        // runtime authorize one cell while an independent verifier resolves
        // another.
        // A handler that states `ctx_args` hands the context exactly that
        // many. One that leaves it out hands over all of its arguments, and
        // the context's are the leading ones.
        let inferred = handler.infers_ctx_args();
        let ctx_args = handler.instruction_policy.ctx_args as usize;
        let bound_arg_names = if inferred {
            &handler.arg_names[..]
        } else {
            &handler.arg_names[..ctx_args]
        };
        items.push(syn::parse_quote! {
            const _: () = {
                let __context_args = #spec::CONTEXT_ARGS;
                let __handler_args: &[&str] = &[#(#bound_arg_names),*];
                assert!(
                    if #inferred {
                        __context_args.len() <= __handler_args.len()
                    } else {
                        __context_args.len() == __handler_args.len()
                    },
                    "the context declares instruction arguments with `#[instruction(..)]` that the handler does not hand it: they have to be the handler's first arguments, and a stated `ctx_args = K` has to be how many the context declares",
                );
                let mut __i = 0usize;
                while __i < __context_args.len() {
                    assert!(
                        ::hopper::hopper_schema::const_str_eq(
                            __context_args[__i].0,
                            __handler_args[__i],
                        ),
                        "handler/context instruction arguments must have identical names and order",
                    );
                    __i += 1;
                }
            };
        });

        let arg_rows: Vec<TokenStream> = handler
            .arg_names
            .iter()
            .zip(handler.arg_types.iter())
            .map(|(arg_name, arg_ty)| {
                let canonical = arg_ty.to_token_stream().to_string().replace(' ', "");
                let canonical = if canonical == "::hopper::prelude::Address" {
                    "Pubkey"
                } else {
                    canonical.as_str()
                };
                let (size, encoding, kind) = arg_wire_metadata(arg_ty);
                quote! {
                    ::hopper::hopper_schema::ArgDescriptor {
                        name: #arg_name,
                        canonical_type: #canonical,
                        size: #size,
                        encoding: #encoding,
                        kind: #kind,
                    }
                }
            })
            .collect();

        // A context's account groups are passed after its own accounts,
        // so the manifest publishes them as the front of the remaining
        // accounts: their room in `max`, and what each group is in
        // `groups`. A client that knows nothing of groups passes them in
        // order where it passes remaining accounts. `GROUP_ROOM` is `0`
        // and the groups are empty for every other context, which leaves
        // the descriptor as it was.
        let remaining_accounts = match (&handler.remaining_accounts_max, &handler.binding) {
            (Some(max), ContextBinding::Typed { spec }) => quote! {
                ::core::option::Option::Some(
                    ::hopper::hopper_schema::RemainingAccountsDescriptor {
                        max: (<#spec>::GROUP_ROOM + (#max)) as u16,
                        groups: <#spec>::__HOPPER_GROUP_SCHEMA,
                    }
                )
            },
            (Some(max), ContextBinding::Raw) => quote! {
                ::core::option::Option::Some(
                    ::hopper::hopper_schema::RemainingAccountsDescriptor {
                        max: (#max) as u16,
                        groups: &[],
                    }
                )
            },
            (None, ContextBinding::Typed { spec }) => quote! {
                match <#spec>::GROUP_ROOM {
                    0 => ::core::option::Option::None,
                    room => ::core::option::Option::Some(
                        ::hopper::hopper_schema::RemainingAccountsDescriptor {
                            max: room as u16,
                            groups: <#spec>::__HOPPER_GROUP_SCHEMA,
                        }
                    ),
                }
            },
            (None, ContextBinding::Raw) => quote! { ::core::option::Option::None },
        };

        // `receipt_expected` is the HANDLER's `#[receipt]` opt-in, not
        // the context's `RECEIPT_EXPECTED` const: the latter only says
        // the context is receipt-scope capable (it is `true` for any
        // context with a mutable account), while a receipt is actually
        // emitted iff the author put `#[receipt]` on this handler.
        let receipt_flag = handler.receipt;
        let cu_estimate = proc_macro2::Literal::u32_unsuffixed(handler.instruction_policy.cu);

        // The returned type's byte size is its in-memory size: a native
        // integer goes out little-endian and every other returnable type is
        // a padding-free wire value. The size is evaluated in the program
        // crate, so an alias or a user struct publishes its real size.
        let returns_row = match &handler.returns {
            Some(ty) => {
                let canonical = ty.to_token_stream().to_string().replace(' ', "");
                let canonical = if canonical == "::hopper::prelude::Address" {
                    "Pubkey"
                } else {
                    canonical.as_str()
                };
                quote! {
                    ::core::option::Option::Some(::hopper::hopper_schema::ArgDescriptor {
                        name: "",
                        canonical_type: #canonical,
                        size: {
                            let size = ::core::mem::size_of::<#ty>();
                            assert!(
                                size != 0 && size <= 1024,
                                "a handler's return value must be between 1 and 1,024 bytes, \
                                 the limits of Solana's return data"
                            );
                            size as u16
                        },
                        encoding: ::hopper::hopper_schema::ArgEncoding::Fixed,
                        // What the type declares it is, so a client reads
                        // a value behind an alias as what it is.
                        kind: {
                            #[allow(unused_imports)]
                            use ::hopper::__macro_support::UndeclaredReturn as _;
                            ::hopper::__macro_support::ReturnKind::<#ty>::KIND
                        },
                    })
                }
            }
            None => quote! { ::core::option::Option::None },
        };

        instruction_rows.push(quote! {
            ::hopper::hopper_schema::InstructionDescriptor {
                returns: #returns_row,
                name: #fn_name_str,
                tag: #tag_byte,
                discriminator: &[#(#discriminator),*],
                args: &[ #(#arg_rows),* ],
                accounts: &#accounts_arr_ident,
                remaining_accounts: #remaining_accounts,
                capabilities: &[],
                policy_pack: "",
                receipt_expected: #receipt_flag,
                strict_writes: #spec::STRICT_WRITES,
                write_ranges: #spec::WRITE_RANGES,
                parametric_write_ranges: #spec::PARAMETRIC_WRITE_RANGES,
                mutation_complete: #spec::MUTATION_COMPLETE,
                lamport_accounts: #spec::LAMPORT_ACCOUNTS,
                cu_estimate: #cu_estimate,
            }
        });
    }
    // ── Instruction builders ───────────────────────────────────────────
    //
    // One function per typed handler, gathered in a module named `ix`. A
    // builder takes the program id, the keys of the handler's context and
    // the handler's own arguments, and returns the instruction the
    // dispatcher above decodes. The functions are written at this level,
    // where every type in the handler's signature resolves as the author
    // wrote it, and `ix` re-exports them under the handlers' names.
    //
    // A raw `&mut Context<'_>` handler has no context to take keys from
    // and gets none. `builders = false` leaves the module out.
    if policy.builders() {
        let mut exports: Vec<TokenStream> = Vec::new();
        for handler in &handlers {
            if key_forms.contains_key(&handler.fn_name) {
                continue;
            }
            let ContextBinding::Typed { spec } = &handler.binding else {
                continue;
            };
            let (builder_items, export) = instruction_builder(handler, spec)?;
            items.extend(builder_items);
            exports.push(export);
        }
        if !exports.is_empty() {
            items.push(syn::parse_quote! {
                /// This program's instructions, one function per handler.
                ///
                /// Each takes the program id, the keys of the handler's
                /// context and the handler's own arguments, and returns the
                /// instruction with its accounts and data in the order the
                /// dispatcher reads them.
                #[allow(unused_imports)]
                pub mod ix {
                    #( #exports )*
                }
            });
        }
    }

    items.push(syn::parse_quote! {
        #[cfg(test)]
        #[doc(hidden)]
        pub const __HOPPER_SOURCE_CALLS_JSON: &str = #source_calls;
    });
    items.push(syn::parse_quote! {
        /// Every address recipe of every instruction: the instruction and
        /// the recipe's text, each constant seed written in as its bytes.
        /// Off chain only: `program_manifest()` reads it, and so does the
        /// export.
        #[cfg(not(target_os = "solana"))]
        #[doc(hidden)]
        #[allow(dead_code)]
        pub fn __hopper_visit_address_recipes(emit: &mut dyn FnMut(&'static str, &'static str)) {
            extern crate std;
            #[allow(unused_imports)]
            use ::hopper::hopper_schema::DefaultAddressRecipes as _;
            // Visitors borrow the same resolved text for the lifetime of the program.
            type Recipe = (&'static str, std::borrow::Cow<'static, str>);
            static RECIPES: std::sync::OnceLock<std::vec::Vec<Recipe>> = std::sync::OnceLock::new();
            let saved = RECIPES.get_or_init(|| {
                #[allow(unused_mut)]
                let mut recipes = std::vec::Vec::new();
                #(#address_visitors)*
                recipes
            });
            for (name, text) in saved {
                emit(name, text);
            }
        }
    });
    items.push(syn::parse_quote! {
        /// Every account of every instruction whose address the program
        /// fixes: the instruction, the account, the address. Off chain
        /// only: `program_manifest()` reads it, and so does the export.
        #[cfg(not(target_os = "solana"))]
        #[doc(hidden)]
        #[allow(dead_code)]
        pub fn __hopper_visit_fixed_addresses(
            emit: &mut ::hopper::hopper_schema::ProgramFixedAddressSink<'_>,
        ) {
            #[allow(unused_imports)]
            use ::hopper::hopper_schema::DefaultFixedAddresses as _;
            let _ = &emit;
            #(#fixed_visitors)*
        }
    });
    items.push(syn::parse_quote! {
        /// Every account of every instruction's account groups whose
        /// address its group fixes: the instruction, the group field, the
        /// account, the address. Off chain only: `program_manifest()`
        /// reads it, and so does the export.
        #[cfg(not(target_os = "solana"))]
        #[doc(hidden)]
        #[allow(dead_code)]
        pub fn __hopper_visit_group_addresses(
            emit: &mut ::hopper::hopper_schema::ProgramGroupAddressSink<'_>,
        ) {
            #[allow(unused_imports)]
            use ::hopper::hopper_schema::DefaultGroupAddresses as _;
            let _ = &emit;
            #(#group_visitors)*
        }
    });
    items.push(syn::parse_quote! {
        /// Every seed of every instruction whose text in the row does not
        /// say its bytes: the instruction, the account, the seed's place
        /// among the account's seeds, the bytes. Off chain only:
        /// `program_manifest()` writes them into its rows.
        #[cfg(not(target_os = "solana"))]
        #[doc(hidden)]
        #[allow(dead_code)]
        pub fn __hopper_visit_seed_bytes(
            emit: &mut ::hopper::hopper_schema::ProgramSeedBytesSink<'_>,
        ) {
            #[allow(unused_imports)]
            use ::hopper::hopper_schema::DefaultSeedBytes as _;
            let _ = &emit;
            #(#seed_visitors)*
        }
    });
    items.push(syn::parse_quote! {
        /// Instruction rows for `hopper::program_manifest!`, one per
        /// typed handler, wired from the same generated consts the
        /// runtime enforces (`SCHEMA_METADATA`, `STRICT_WRITES`,
        /// `WRITE_RANGES`, `MUTATION_COMPLETE`, `LAMPORT_ACCOUNTS`)
        /// plus the handler's own `#[receipt]` opt-in. Raw
        /// `&mut Context<'_>` handlers publish no row (their shape is
        /// opaque); multi-byte discriminators publish byte 0 as legacy `tag`
        /// and the complete prefix as `discriminator`;
        /// `cu_estimate` is the handler's `cu = N`, or 0 when it states
        /// none (never fabricated).
        #[doc(hidden)]
        #[allow(dead_code)]
        pub static __HOPPER_INSTRUCTION_DESCRIPTORS:
            &[::hopper::hopper_schema::InstructionDescriptor] = &[
            #(#instruction_rows),*
        ];
    });
    // Each row is the spec's own `SCHEMA_METADATA` plus the names of the
    // handlers bound to it, so a manifest consumer can join an instruction
    // to its context by name rather than by account shape (two contexts
    // with the same shape would otherwise be indistinguishable).
    let context_rows: Vec<TokenStream> = typed_specs
        .iter()
        .map(|spec| {
            let spec_key = quote!(#spec).to_string();
            let names: Vec<String> = handlers
                .iter()
                .filter(|h| !key_forms.contains_key(&h.fn_name))
                .filter(|h| match &h.binding {
                    ContextBinding::Typed { spec: bound } => quote!(#bound).to_string() == spec_key,
                    ContextBinding::Raw => false,
                })
                .map(|h| crate::names::plain(&h.fn_name))
                .collect();
            quote! {
                ::hopper::hopper_schema::accounts::ContextDescriptor {
                    instructions: &[ #(#names),* ],
                    ..#spec::SCHEMA_METADATA
                }
            }
        })
        .collect();
    items.push(syn::parse_quote! {
        /// Context descriptors for `hopper::program_manifest!`, each
        /// distinct typed spec's `SCHEMA_METADATA` with the bound handler
        /// names filled in, in first-bound order.
        #[doc(hidden)]
        #[allow(dead_code)]
        pub static __HOPPER_CONTEXT_DESCRIPTORS:
            &[::hopper::hopper_schema::accounts::ContextDescriptor] = &[
            #(#context_rows),*
        ];
    });

    // The stored check of no account type may pass on an account of
    // another. Settled here, over every layout the contexts name, so a
    // layout can keep one byte of identity, or none, and the program runs
    // no check for it.
    let locked = policy
        .layout_lock
        .as_ref()
        .map(layout_lock::check)
        .transpose()?;
    if !typed_specs.is_empty() || locked.is_some() {
        items.push(syn::parse_quote! {
            const _: () = {
                const TABLES: &[&::hopper::__runtime::layout::LayoutTable] =
                    &[#(&#typed_specs::__HOPPER_LAYOUTS),*];
                const COUNT: usize = ::hopper::__runtime::layout::table_count(TABLES);
                ::hopper::__runtime::layout::assert_told_apart::<COUNT>(TABLES);
                #locked
            };
        });
    }

    // Self-CPI event sink plumbing (only when a typed spec exists to
    // consult; raw-only programs emit nothing and stay byte-identical).
    if !typed_specs.is_empty() {
        // `false || A::EVENT_CPI || B::EVENT_CPI || ...`, built by
        // folding rather than a `quote!` separator so the expression is
        // a plain const-evaluable OR chain over the deduplicated specs.
        let mut event_cpi_or: TokenStream = quote! { false };
        for spec in &typed_specs {
            event_cpi_or = quote! { #event_cpi_or || #spec::EVENT_CPI };
        }
        items.push(syn::parse_quote! {
            /// Whether any typed context bound by this program's
            /// handlers opted into `#[hopper::context(event_cpi)]`.
            ///
            /// Resolved at type-check time by ORing each spec's
            /// `EVENT_CPI` const, then const-folded: `true` arms the
            /// reserved `[0xE0, 0x1E]` event sink in the dispatcher;
            /// `false` collapses the sink to the ordinary
            /// unknown-discriminator error, costing nothing.
            #[doc(hidden)]
            #[allow(dead_code)]
            pub const __HOPPER_EVENT_CPI_ENABLED: bool = #event_cpi_or;
        });

        if marker_conflict {
            // The colliding discriminator is only fatal when a context
            // actually opted in; a program that never uses event_cpi
            // keeps its 0xE0-prefixed instruction untouched.
            items.push(syn::parse_quote! {
                const _: () = assert!(
                    !__HOPPER_EVENT_CPI_ENABLED,
                    "an instruction discriminator collides with the reserved Hopper \
                     CPI-event marker [0xE0, 0x1E] while a #[hopper::context(event_cpi)] \
                     context is bound by this program; renumber the instruction (any \
                     discriminator that is exactly [0xE0] or starts with [0xE0, 0x1E]) \
                     or drop the event_cpi option"
                );
            });
        }

        if event_sink_live && tiny {
            items.push(syn::parse_quote! {
                /// The event sink's count-exact entry helper: the entry
                /// code, as the per-instruction `__hopper_exact_*` helpers
                /// return it.
                ///
                /// # Safety
                ///
                /// None beyond a valid `ctx`: the sink has no account
                /// floor. It is `unsafe` so the entrypoint calls every
                /// helper the same way.
                #[doc(hidden)]
                #[inline(never)]
                #[allow(dead_code)]
                pub(crate) unsafe fn __hopper_exact_event_sink<'a>(
                    program_id: &'a ::hopper::__runtime::Address,
                    accounts: &'a [::hopper::__runtime::AccountView<'a>],
                    data: &'a [u8],
                ) -> u64 {
                    let mut ctx = ::hopper::prelude::Context::new(program_id, accounts, data);
                    match __hopper_dispatch_event_sink(&mut ctx, data) {
                        ::core::result::Result::Ok(()) => ::hopper::__runtime::__hopper_native::SUCCESS,
                        ::core::result::Result::Err(error) => ::hopper::__runtime::entry_refusal(error),
                    }
                }
            });
        }

        if event_sink_live {
            items.push(syn::parse_quote! {
                /// Reserved `[0xE0, 0x1E]` self-CPI event sink.
                ///
                /// Const-guarded: when no bound context opted into
                /// `event_cpi` this collapses to the same
                /// `InvalidInstructionData` the dispatcher's fallthrough
                /// arm returns (and the arm that calls it is
                /// dead-code-eliminated). When live, it delegates to the
                /// runtime's authenticated sink: full marker check,
                /// event-authority signer requirement, and the on-chain
                /// PDA address pin.
                #[inline(never)]
                #[allow(dead_code)]
                pub(crate) fn __hopper_dispatch_event_sink(
                    ctx: &mut ::hopper::prelude::Context<'_>,
                    data: &[u8],
                ) -> ::core::result::Result<(), ::hopper::__runtime::ProgramError> {
                    if !__HOPPER_EVENT_CPI_ENABLED {
                        return ::core::result::Result::Err(
                            #unknown_error,
                        );
                    }
                    ::hopper::__runtime::cpi_event::handle_event_sink(ctx, data)
                }
            });
        }
    }

    for helper in entry_helpers {
        items.push(helper);
    }
    for (_, _, helper) in dispatch_helpers {
        items.push(helper);
    }
    for helper in exact_helpers {
        items.push(helper);
    }

    // The dispatcher is a few instructions (discriminator read, match or
    // table `callx`); every handler body lives behind an `#[inline(never)]`
    // `__hopper_dispatch_*` helper with its own frame, so inlining the
    // dispatcher into the bridge cannot grow any frame past the helper's.
    // It removes one call/return and one round of argument reloads from
    // every instruction (measured 2026-09-21 on the hello fixture).
    items.push(syn::parse_quote! {
        #[inline(always)]
        pub fn process_instruction(
            ctx: &mut ::hopper::prelude::Context<'_>,
        ) -> ::core::result::Result<(), ::hopper::__runtime::ProgramError> {
            let data = ctx.instruction_data();
            #dispatch_body
        }
    });

    let program_mod = input.ident.clone();
    let bridge_fn = format_ident!("__hopper_process_instruction_{}", program_mod);
    let (bridge_result, dispatch) = if policy.split_account_scan {
        (
            quote!(u64),
            quote! {
                match #program_mod::process_instruction(&mut ctx) {
                    Ok(()) => ::hopper::__runtime::__hopper_native::SUCCESS,
                    Err(error) => u64::from(error),
                }
            },
        )
    } else {
        (
            quote!(::core::result::Result<(), ::hopper::__runtime::ProgramError>),
            quote!(#program_mod::process_instruction(&mut ctx)),
        )
    };
    // `fast_entrypoint!` is feature-aware: without `simd-0321` it is an
    // exact alias for the scanning `program_entrypoint!` (byte-identical
    // default builds); with the feature it emits the r2 two-argument
    // entrypoint, null-checked back to the scanning parse on any runtime
    // that leaves r2 zero. Emitting it here is what makes the
    // `simd-0321` feature reach macro programs. The feature stays
    // opt-in: A/B runs measured the r2 path CU-neutral (+/- 2) on
    // in-repo programs for ~368 bytes of dual-path `.text`; its real
    // value is as the base of the SIMD-0449 table path.
    let entrypoint_macro = if policy.split_account_scan {
        let bound = policy.max_accounts().map_or_else(
            || quote!({ ::hopper::__runtime::MAX_TX_ACCOUNTS }),
            |max| quote!(#max),
        );
        quote! { ::hopper::hopper_runtime::__hopper_split_entrypoint!(#bridge_fn, #bound); }
    } else {
        match policy.max_accounts() {
            Some(max_accounts) => quote! { ::hopper::fast_entrypoint!(#bridge_fn, #max_accounts); },
            None => quote! { ::hopper::fast_entrypoint!(#bridge_fn); },
        }
    };
    // `profile = "tiny"`: count-exact entry. The discriminator is read from
    // the SIMD-0321 `r2` pointer before any account is touched, and the
    // matched arm materializes exactly its context's declared bound
    // (`ACCOUNT_ROOM`, plus a declared `#[remaining_accounts(max)]`), so
    // the transaction-sized pointer table and the walk to the instruction
    // tail disappear from the entry path. Raw `&mut Context` handlers keep
    // the full bound (`max_accounts` or the transaction maximum) because
    // they may read any account. Undeclared extra accounts are not
    // materialized on this path; declare them with `#[remaining_accounts]`.
    let exact_entrypoint: Option<TokenStream> = if policy.is_tiny_profile() {
        let raw_bound = match policy.max_accounts() {
            Some(max_accounts) => quote! { #max_accounts },
            None => quote! { ::hopper::__runtime::MAX_TX_ACCOUNTS },
        };
        let mut arms: Vec<TokenStream> = handlers
            .iter()
            .map(|h| {
                let disc = h.discriminator[0];
                let helper = format_ident!("__hopper_exact_{}", h.fn_name);
                let bound = match (&h.binding, &h.remaining_accounts_max) {
                    (ContextBinding::Typed { spec }, Some(max)) => {
                        quote! { <#spec>::ACCOUNT_ROOM + (#max) }
                    }
                    (ContextBinding::Typed { spec }, None) => quote! { <#spec>::ACCOUNT_ROOM },
                    (ContextBinding::Raw, _) => raw_bound.clone(),
                };
                let floor = exact_account_floor(h);
                let wire = if !h.arg_types.is_empty()
                    && !key_forms.contains_key(&h.fn_name)
                    && h.instruction_policy.decode_error.is_none()
                {
                    let width = format_ident!("__hopper_payload_width_{}", h.fn_name);
                    let line = format!("{} failed: data length", h.fn_name);
                    let from_frame = format_ident!("__hopper_from_frame_{}", h.fn_name);
                    quote! { , #program_mod::#width, #line, #program_mod::#from_frame }
                } else {
                    TokenStream::new()
                };
                let owner_words = match (&h.binding, &h.remaining_accounts_max) {
                    (ContextBinding::Typed { spec }, None)
                        if handlers.len() > 1 && h.arg_types.is_empty() =>
                    {
                        quote! { ; <#spec>::__HOPPER_OWNER_WORDS }
                    }
                    _ => TokenStream::new(),
                };
                quote! { (#disc, #floor, #bound, #program_mod::#helper #wire #owner_words) }
            })
            .collect();
        if event_sink_live {
            // Guarded by the program's resolved `event_cpi` constant: when
            // no bound context opted in, the arm folds away and 0xE0 takes
            // the unknown-discriminator refusal, exactly what the collapsed
            // sink would have returned, without a compare on every entry.
            arms.push(quote! {
                (0xE0u8 if #program_mod::__HOPPER_EVENT_CPI_ENABLED, 0usize, #raw_bound, #program_mod::__hopper_exact_event_sink)
            });
        }
        Some(quote! { ::hopper::hopper_exact_entrypoint! { #(#arms),* } })
    } else {
        None
    };
    // The bridge owns the `Context` frame (about 1 KiB: the segment borrow
    // registry). With the default 254-slot account table the entrypoint
    // frame is already 2 KiB, so the bridge stays a separate frame to keep
    // both under the 4 KiB SBF v1 limit. A program that declares a small
    // `max_accounts` has room to spare, and inlining the bridge into the
    // entrypoint drops a call/return and the argument shuffle per
    // instruction. Programs using split_account_scan keep the scanning array in its own
    // frame, so their bridge can inline even with the full transaction bound.
    const BRIDGE_INLINE_MAX_ACCOUNTS: usize = 64;
    let bridge_inline: TokenStream = match policy.max_accounts() {
        _ if policy.split_account_scan => quote! { #[inline(always)] },
        Some(max) if max <= BRIDGE_INLINE_MAX_ACCOUNTS => quote! { #[inline(always)] },
        _ => quote! { #[inline(never)] },
    };
    let entrypoint_bridge = if let (true, Some(exact)) = (policy.entrypoint(), exact_entrypoint) {
        quote! {
            #[allow(unexpected_cfgs)]
            #[cfg(target_os = "solana")]
            #exact
        }
    } else if policy.entrypoint() {
        quote! {
            #[allow(unexpected_cfgs)]
            #[cfg(target_os = "solana")]
            #entrypoint_macro

            #[doc(hidden)]
            #[cfg_attr(not(target_os = "solana"), allow(dead_code))]
            #bridge_inline
            fn #bridge_fn(
                program_id: &::hopper::__runtime::Address,
                accounts: &[::hopper::__runtime::AccountView<'_>],
                instruction_data: &[u8],
            ) -> #bridge_result {
                let mut ctx = ::hopper::prelude::Context::new(program_id, accounts, instruction_data);
                #dispatch
            }
        }
    } else {
        quote! {}
    };

    // Off-chain the entrypoint is not compiled, so nothing calls into a
    // private program module and every handler would be reported as unused.
    // On the chain target the lint still sees the module as written.
    input
        .attrs
        .push(syn::parse_quote!(#[cfg_attr(not(target_os = "solana"), allow(dead_code))]));
    let expanded = quote! {
        #input
        #entrypoint_bridge
    };

    Ok(expanded)
}

/// Whether an argument is `&[u8]`: the rest of the instruction data, with no
/// length before it.
fn is_rest_arg(ty: &Type) -> bool {
    matches!(ty, Type::Reference(reference) if matches!(&*reference.elem, Type::Slice(_)))
}

/// Whether an argument can be any length: the rest of the instruction data
/// as `&[u8]`, or a `&str` bounded only by its length prefix. The builder
/// of a handler that takes one lets the caller say how much room to keep.
fn is_unbounded_arg(ty: &Type) -> bool {
    let Type::Reference(reference) = ty else {
        return false;
    };
    match &*reference.elem {
        Type::Slice(_) => true,
        Type::Path(TypePath { qself: None, path }) => path.is_ident("str"),
        _ => false,
    }
}

/// The builder's parameter names: the handler's own where they are plain
/// identifiers that do not collide, `arg{i}` otherwise.
fn builder_params(names: &[String]) -> Vec<Ident> {
    let mut params: Vec<Ident> = Vec::with_capacity(names.len());
    for (index, name) in names.iter().enumerate() {
        let ident = match syn::parse_str::<Ident>(name) {
            Ok(ident) if name != "program_id" && name != "keys" && !params.contains(&ident) => {
                ident
            }
            _ => format_ident!("arg{index}"),
        };
        params.push(ident);
    }
    params
}

/// The builder of one typed handler: its two capacity constants, the
/// function, and the line that exports it from `ix` under the handler's
/// name.
fn instruction_builder(handler: &Handler, spec: &Path) -> Result<(Vec<Item>, TokenStream)> {
    let fn_name = &handler.fn_name;
    let builder = format_ident!("__hopper_ix_{}", fn_name);
    let account_room = format_ident!("__HOPPER_IX_{}_ACCOUNT_ROOM", fn_name);
    let data_room = format_ident!("__HOPPER_IX_{}_DATA_ROOM", fn_name);
    let discriminator = &handler.discriminator;
    let disc_len = discriminator.len();
    let remaining = match &handler.remaining_accounts_max {
        Some(max) => quote! { + (#max) },
        None => TokenStream::new(),
    };
    let arg_types = &handler.arg_types;
    let params = builder_params(&handler.arg_names);
    let unbounded = arg_types.iter().any(is_unbounded_arg);

    let mut items: Vec<Item> = Vec::new();
    items.push(syn::parse_quote! {
        /// The most accounts the instruction can name: the context's own,
        /// its account groups at their fullest, and the remaining accounts
        /// the handler declares room for.
        #[doc(hidden)]
        #[allow(non_upper_case_globals, dead_code)]
        pub const #account_room: usize = #spec::ACCOUNT_ROOM #remaining;
    });

    let arguments = quote! {
        |__hopper_encoder| {
            #(
                ::hopper::__macro_support::EncodeInstructionArg::encode(
                    &#params,
                    __hopper_encoder,
                )?;
            )*
            ::core::result::Result::Ok(())
        }
    };
    let doc = format!(
        "The `{fn_name}` instruction: its accounts from `keys`, then its arguments as the          handler takes them."
    );
    if unbounded {
        items.push(syn::parse_quote! {
            #[doc = #doc]
            ///
            /// `D` is the room kept for the instruction data. Data that does
            /// not fit it is `InvalidInstructionData`.
            #[doc(hidden)]
            #[allow(
                clippy::too_many_arguments,
                private_interfaces,
                dead_code,
                unused_variables,
                elided_lifetimes_in_paths
            )]
            #[inline]
            pub fn #builder<const D: usize>(
                program_id: &::hopper::__runtime::Address,
                keys: <#spec as ::hopper::__runtime::ix::IxAccounts>::Keys,
                #( #params: #arg_types, )*
            ) -> ::core::result::Result<
                ::hopper::__runtime::ix::Built<{ #account_room }, D>,
                ::hopper::__runtime::ProgramError,
            > {
                ::hopper::__macro_support::build_ix(
                    program_id,
                    &keys,
                    &[ #( #discriminator ),* ],
                    #arguments,
                )
            }
        });
    } else {
        items.push(syn::parse_quote! {
            /// The most bytes the instruction data can take: the
            /// discriminator and each argument at its largest.
            #[doc(hidden)]
            #[allow(non_upper_case_globals, dead_code)]
            pub const #data_room: usize = ::hopper::__macro_support::ix_data_room(
                #disc_len,
                &[ #( <#arg_types as ::hopper::__macro_support::DecodeInstructionArg>::WIRE_SIZE ),* ],
            );
        });
        items.push(syn::parse_quote! {
            #[doc = #doc]
            #[doc(hidden)]
            #[allow(
                clippy::too_many_arguments,
                private_interfaces,
                dead_code,
                unused_variables,
                elided_lifetimes_in_paths
            )]
            #[inline]
            pub fn #builder(
                program_id: &::hopper::__runtime::Address,
                keys: <#spec as ::hopper::__runtime::ix::IxAccounts>::Keys,
                #( #params: #arg_types, )*
            ) -> ::hopper::__runtime::ix::Built<{ #account_room }, { #data_room }> {
                ::hopper::__macro_support::build_ix_bounded(
                    program_id,
                    &keys,
                    &[ #( #discriminator ),* ],
                    #arguments,
                )
            }
        });
    }

    let export = quote! {
        #[doc(inline)]
        pub use super::#builder as #fn_name;
    };
    Ok((items, export))
}

/// The name an instruction argument goes by in the manifest, in clients
/// and when it is matched with a context's `#[instruction(..)]`. A leading
/// underscore is Rust's mark for a value the body does not read, so
/// `_id: u64` in a handler whose context consumes `id` is the argument
/// `id`.
fn wire_arg_name(ident: &Ident) -> String {
    let name = crate::names::plain(ident);
    match name.strip_prefix('_') {
        Some(rest) if !rest.is_empty() => rest.to_owned(),
        _ => name,
    }
}

/// The fewest accounts a handler can run with on the count-exact entry: its
/// context's required accounts, or none for a raw `&mut Context` handler,
/// which reads whatever it was given.
fn exact_account_floor(handler: &Handler) -> TokenStream {
    match &handler.binding {
        ContextBinding::Typed { spec } => quote! { <#spec>::REQUIRED_ACCOUNT_COUNT },
        ContextBinding::Raw => quote! { 0usize },
    }
}

/// Only a literal unit success has no work of its own after binding.
/// This is an inlining hint only. The dispatcher still executes the entire
/// bind and calls the original function, including its error mapping.
fn returns_unit_success(f: &ItemFn) -> bool {
    let [syn::Stmt::Expr(Expr::Call(call), None)] = f.block.stmts.as_slice() else {
        return false;
    };
    matches!(&*call.func, Expr::Path(path) if path.path.is_ident("Ok"))
        && call.args.len() == 1
        && matches!(call.args.first(), Some(Expr::Tuple(t)) if t.elems.is_empty())
}

/// Whether a handler's arguments are few and small enough for the handler
/// to fold into the entrypoint: at most two, each a scalar or a scalar that
/// may be absent.
///
/// `Option<u64>` is on the list by measurement. A handler that took one
/// kept its own frame while the same handler written with a tag byte and a
/// number folded, and the call between them was the whole difference: 75
/// compute units against 66 for a set interval in
/// `hopper_argument_forms_fixture`, 67 once it folds. Measured 2026-12-13.
fn is_scalar_leaf_args(arg_types: &[Type]) -> bool {
    arg_types.len() <= 2 && arg_types.iter().all(is_scalar_leaf_arg)
}

/// A scalar, or `Option` of one.
fn is_scalar_leaf_arg(ty: &Type) -> bool {
    let Some(seg) = plain_last_segment(ty) else {
        return false;
    };
    match &seg.arguments {
        syn::PathArguments::None => is_scalar_name(&seg.ident),
        syn::PathArguments::AngleBracketed(inner) if seg.ident == "Option" => {
            let mut types = inner.args.iter();
            match (types.next(), types.next()) {
                (Some(syn::GenericArgument::Type(value)), None) => plain_last_segment(value)
                    .is_some_and(|seg| seg.arguments.is_empty() && is_scalar_name(&seg.ident)),
                _ => false,
            }
        }
        _ => false,
    }
}

/// The last segment of a type written as a plain path.
fn plain_last_segment(ty: &Type) -> Option<&syn::PathSegment> {
    match ty {
        Type::Path(tp) if tp.qself.is_none() => tp.path.segments.last(),
        _ => None,
    }
}

fn is_scalar_name(ident: &Ident) -> bool {
    matches!(
        ident.to_string().as_str(),
        "bool" | "u8" | "i8" | "u16" | "i16" | "u32" | "i32" | "u64" | "i64" | "usize" | "isize"
    )
}

/// The calls that give a hold up before the handler returns: `release`
/// for good, the two resizes for the length of the call.
const HOLD_ENDING_CALLS: [&str; 3] = ["release", "resize", "resize_paid_by"];

/// Whether a handler's holds stay the kind a drop gives back: its body
/// makes one of the hold-ending calls, or never names its context.
///
/// A resize is on the list by measurement. A handler that grows an account
/// only when it has to gives the hold up on one path and not on the other,
/// so the mark of a hold kept to the end is a store the growing path
/// overwrites: 2 compute units on a growing mark and on a trim in
/// `hopper_held_growth_fixture`, measured 2026-12-13.
///
/// A handler that never names its context wants the bind's checks and
/// creations and nothing else. With a hold a drop gives back, the compiler
/// removes the hold's two stores together where it can see the borrow
/// check. A mark that is meant to stay it has to keep: 1 compute unit and
/// 40 bytes on `open` in the same fixture, measured the same day.
fn handler_ends_a_hold(items: &[Item], handler: &Handler) -> bool {
    items.iter().any(|item| {
        matches!(
            item,
            Item::Fn(f) if f.sig.ident == handler.fn_name
                && (HOLD_ENDING_CALLS
                    .iter()
                    .any(|call| tokens_contain_ident(f.block.to_token_stream(), call))
                    || !handler_names_its_context(f))
        )
    })
}

/// Whether a handler's body mentions its first parameter. A handler whose
/// first parameter is not a plain name is taken to use it.
fn handler_names_its_context(f: &syn::ItemFn) -> bool {
    let Some(syn::FnArg::Typed(first)) = f.sig.inputs.first() else {
        return true;
    };
    let syn::Pat::Ident(name) = &*first.pat else {
        return true;
    };
    tokens_contain_ident(f.block.to_token_stream(), &name.ident.to_string())
}

fn tokens_contain_ident(ts: TokenStream, name: &str) -> bool {
    ts.into_iter().any(|tt| match tt {
        proc_macro2::TokenTree::Ident(id) => id == name,
        proc_macro2::TokenTree::Group(g) => tokens_contain_ident(g.stream(), name),
        _ => false,
    })
}

fn tokens_contain_non_leaf_ident(ts: TokenStream) -> bool {
    for tt in ts {
        match tt {
            proc_macro2::TokenTree::Ident(id)
                if matches!(
                    id.to_string().as_str(),
                    "invoke"
                        | "invoke_signed"
                        | "invoke_unchecked"
                        | "invoke_signed_unchecked"
                        | "transfer_lamports"
                        | "receive_system_transfer"
                        | "msg"
                        | "sol_log"
                ) =>
            {
                return true;
            }
            proc_macro2::TokenTree::Group(g) if tokens_contain_non_leaf_ident(g.stream()) => {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// Parse `#[hopper::program(...)]` attribute args.
///
/// Accepts:
/// - empty args: defaults to `HopperProgramPolicy::STRICT`
/// - bare shorthand: `strict` | `raw` | `sealed`
/// - explicit levers: `strict = bool`, `enforce_token_checks = bool`, `allow_unsafe = bool`, `entrypoint = bool`, `builders = bool`, `max_accounts = usize`, `profile = "tiny|strict|audit|raw"`
/// - any combination (shorthand sets defaults; explicit levers override)
fn parse_program_policy(attr: TokenStream) -> Result<ProgramPolicyArgs> {
    let mut policy = ProgramPolicyArgs::default();
    if attr.is_empty() {
        return Ok(policy);
    }

    let metas: Punctuated<Meta, Token![,]> =
        syn::parse::Parser::parse2(Punctuated::<Meta, Token![,]>::parse_terminated, attr)?;

    for meta in metas {
        match meta {
            Meta::Path(path) => match path_ident(&path)?.as_str() {
                "require_all_instructions" => {
                    if policy
                        .require_all_instructions
                        .replace(path.span())
                        .is_some()
                    {
                        return Err(syn::Error::new_spanned(
                            path,
                            "require_all_instructions was supplied twice",
                        ));
                    }
                }
                "strict" => {
                    policy.strict.get_or_insert(true);
                    policy.enforce_token_checks.get_or_insert(true);
                    policy.allow_unsafe.get_or_insert(true);
                    policy.profile.get_or_insert(ProgramProfile::Strict);
                }
                "sealed" => {
                    policy.strict.get_or_insert(true);
                    policy.enforce_token_checks.get_or_insert(true);
                    policy.allow_unsafe.get_or_insert(false);
                    policy.profile.get_or_insert(ProgramProfile::Audit);
                    // Explicit `sealed` locks allow_unsafe off even if
                    // defaulting left it unset as true.
                    policy.allow_unsafe = Some(false);
                }
                "raw" => {
                    policy.strict = Some(false);
                    policy.enforce_token_checks = Some(false);
                    policy.allow_unsafe.get_or_insert(true);
                    policy.profile.get_or_insert(ProgramProfile::Raw);
                }
                other => {
                    return Err(syn::Error::new(
                        path.span(),
                        format!(
                            "unknown program policy shorthand `{other}`; expected `strict`, `sealed`, `raw`, or `require_all_instructions`",
                        ),
                    ));
                }
            },
            Meta::NameValue(nv) => {
                let name = path_ident(&nv.path)?;
                if name == "layout_lock" {
                    let Expr::Lit(ExprLit {
                        lit: Lit::Str(file),
                        ..
                    }) = nv.value
                    else {
                        return Err(syn::Error::new_spanned(
                            nv,
                            "layout_lock expects a path to the deployed Hopper manifest",
                        ));
                    };
                    if policy.layout_lock.replace(file).is_some() {
                        return Err(syn::Error::new_spanned(
                            nv.path,
                            "layout_lock was supplied twice",
                        ));
                    }
                    continue;
                }
                if name == "discriminators" {
                    let Expr::Lit(ExprLit {
                        lit: Lit::Str(path),
                        ..
                    }) = nv.value
                    else {
                        return Err(syn::Error::new_spanned(
                            nv,
                            "discriminators expects a path to an Anchor IDL in a string literal",
                        ));
                    };
                    if policy.discriminators.replace(path).is_some() {
                        return Err(syn::Error::new_spanned(
                            nv.path,
                            "discriminators was supplied twice",
                        ));
                    }
                    continue;
                }
                if name == "profile" {
                    policy.profile = Some(expect_profile_lit(&nv.value)?);
                    if matches!(policy.profile, Some(ProgramProfile::Raw)) {
                        policy.strict = Some(false);
                        policy.enforce_token_checks = Some(false);
                        policy.allow_unsafe.get_or_insert(true);
                    }
                    continue;
                }
                if name == "unknown_discriminator_error" {
                    let Expr::Lit(ExprLit {
                        lit: Lit::Int(code),
                        ..
                    }) = &nv.value
                    else {
                        return Err(syn::Error::new_spanned(
                            nv.value,
                            "expected a u32 program error code",
                        ));
                    };
                    if policy
                        .unknown_discriminator_error
                        .replace(code.base10_parse::<u32>()?)
                        .is_some()
                    {
                        return Err(syn::Error::new_spanned(
                            nv,
                            "unknown_discriminator_error was supplied twice",
                        ));
                    }
                    continue;
                }
                if name == "max_accounts" {
                    policy.max_accounts = Some(expect_usize_lit(&nv.value, "max_accounts")?);
                    continue;
                }
                if name == "manifest" {
                    policy.manifest = Some(expect_manifest_lit(&nv.value)?);
                    continue;
                }
                let value = expect_bool_lit(&nv.value)?;
                match name.as_str() {
                    "strict" => policy.strict = Some(value),
                    "enforce_token_checks" => policy.enforce_token_checks = Some(value),
                    "allow_unsafe" => policy.allow_unsafe = Some(value),
                    "entrypoint" => policy.entrypoint = Some(value),
                    "split_account_scan" => policy.split_account_scan = value,
                    "builders" => policy.builders = Some(value),
                    other => {
                        return Err(syn::Error::new(
                            nv.path.span(),
                            format!(
                                "unknown program policy lever `{other}`; expected `strict`, `enforce_token_checks`, `allow_unsafe`, `entrypoint`, `split_account_scan`, `unknown_discriminator_error`, `builders`, `max_accounts`, `profile`, `manifest`, `layout_lock`, or `discriminators`",
                            ),
                        ));
                    }
                }
            }
            Meta::List(list) => {
                return Err(syn::Error::new(
                    list.span(),
                    "hopper::program policy expects bare flags or `name = bool` pairs",
                ));
            }
        }
    }

    if policy.unknown_discriminator_error.is_some() && policy.profile == Some(ProgramProfile::Tiny)
    {
        return Err(syn::Error::new(
            Span::call_site(),
            "unknown_discriminator_error is supported by the full-account entrypoint",
        ));
    }
    if policy.split_account_scan && policy.profile == Some(ProgramProfile::Tiny) {
        return Err(syn::Error::new(Span::call_site(),
            "split_account_scan applies to the full-account entrypoint; profile = \"tiny\" has a count-exact entrypoint"));
    }
    if let Some(span) = policy.require_all_instructions {
        if policy.discriminators.is_none() {
            return Err(syn::Error::new(
                span,
                "require_all_instructions needs discriminators = \"path/to/idl.json\"",
            ));
        }
    }
    Ok(policy)
}

fn expect_profile_lit(expr: &Expr) -> Result<ProgramProfile> {
    if let Expr::Lit(ExprLit {
        lit: Lit::Str(value),
        ..
    }) = expr
    {
        match value.value().as_str() {
            "tiny" => Ok(ProgramProfile::Tiny),
            "strict" => Ok(ProgramProfile::Strict),
            "audit" => Ok(ProgramProfile::Audit),
            "raw" => Ok(ProgramProfile::Raw),
            other => Err(syn::Error::new(
                value.span(),
                format!(
                    "unknown program profile `{other}`; expected `tiny`, `strict`, `audit`, or `raw`"
                ),
            )),
        }
    } else {
        Err(syn::Error::new(
            expr.span(),
            "expected a string literal (`tiny`, `strict`, `audit`, or `raw`)",
        ))
    }
}

fn expect_manifest_lit(expr: &Expr) -> Result<ManifestProfile> {
    if let Expr::Lit(ExprLit {
        lit: Lit::Str(value),
        ..
    }) = expr
    {
        match value.value().as_str() {
            "offchain" => Ok(ManifestProfile::Offchain),
            "onchain" => Ok(ManifestProfile::Onchain),
            "governed" => Ok(ManifestProfile::Governed),
            other => Err(syn::Error::new(
                value.span(),
                format!(
                    "unknown manifest profile `{other}`; expected `offchain`, `onchain`, or `governed`"
                ),
            )),
        }
    } else {
        Err(syn::Error::new(
            expr.span(),
            "manifest expects a string literal (`offchain`, `onchain`, or `governed`)",
        ))
    }
}

fn path_ident(path: &Path) -> Result<String> {
    path.get_ident()
        .map(|ident| ident.to_string())
        .ok_or_else(|| syn::Error::new(path.span(), "expected a bare identifier"))
}

fn expect_bool_lit(expr: &Expr) -> Result<bool> {
    if let Expr::Lit(ExprLit {
        lit: Lit::Bool(b), ..
    }) = expr
    {
        Ok(b.value)
    } else {
        Err(syn::Error::new(
            expr.span(),
            "expected a boolean literal (`true` or `false`)",
        ))
    }
}

fn expect_usize_lit(expr: &Expr, name: &str) -> Result<usize> {
    if let Expr::Lit(ExprLit {
        lit: Lit::Int(int), ..
    }) = expr
    {
        int.base10_parse::<usize>()
            .map_err(|_| syn::Error::new(expr.span(), format!("`{name}` must fit in usize")))
    } else {
        Err(syn::Error::new(
            expr.span(),
            format!("expected an integer literal for `{name}`"),
        ))
    }
}

/// Extract a u8 literal for `ctx_args = K`. The cap matches the
/// Hopper-wide 255-item limit already used by `#[hopper::error_code]`
/// receipts and SchemaExport positional slots. Anything larger almost
/// certainly indicates a typo rather than a 256-arg handler.
fn expect_u8_lit(expr: &Expr) -> Result<u8> {
    if let Expr::Lit(ExprLit {
        lit: Lit::Int(int), ..
    }) = expr
    {
        int.base10_parse::<u8>()
            .map_err(|_| syn::Error::new(expr.span(), "`ctx_args` must fit in a u8 (0..=255)"))
    } else {
        Err(syn::Error::new(
            expr.span(),
            "expected an integer literal for `ctx_args`",
        ))
    }
}

/// Best-effort wire size in bytes for one typed handler argument,
/// resolved from a fixed table over the type's last path segment.
///
/// This feeds `ArgDescriptor.size` in the generated manifest rows. The
/// table covers exactly the fixed-size `DecodeInstructionArg`
/// implementations (primitives, their `Wire*` twins, 32-byte address
/// types, and `[u8; N]`-style arrays with literal lengths). Anything
/// else, variable-length args (`&[u8]`, `BoundedString`,
/// `BoundedVec`), const-generic lengths, unknown user types, returns
/// `0`, the documented "unknown" sentinel: a size is never fabricated.
fn arg_wire_size(ty: &Type) -> u16 {
    match ty {
        // `&[u8; N]` decodes as a borrowed fixed array: same wire size
        // as the owned form. (`&[u8]` recurses into `Type::Slice`,
        // which falls through to 0, its length is caller-defined.)
        Type::Reference(reference) => arg_wire_size(&reference.elem),
        Type::Array(array) => {
            let elem = arg_wire_size(&array.elem);
            let len = match &array.len {
                Expr::Lit(ExprLit {
                    lit: Lit::Int(int), ..
                }) => int.base10_parse::<u16>().unwrap_or(0),
                _ => 0,
            };
            elem.saturating_mul(len)
        }
        Type::Path(TypePath { path, .. }) => {
            let Some(last) = path.segments.last() else {
                return 0;
            };
            match last.ident.to_string().as_str() {
                "u8" | "i8" | "bool" | "WireBool" | "EnumByte" => 1,
                "u16" | "i16" | "WireU16" | "WireI16" => 2,
                "u32" | "i32" | "WireU32" | "WireI32" => 4,
                "u64" | "i64" | "WireU64" | "WireI64" => 8,
                "u128" | "i128" | "WireU128" | "WireI128" => 16,
                "Address" | "Pubkey" | "TypedAddress" | "UntypedAddress" => 32,
                _ => 0,
            }
        }
        _ => 0,
    }
}

/// Publish both the resolved maximum size and the encoding shape. Unlike the
/// legacy `arg_wire_size` table, the returned tokens are evaluated in the
/// program crate, so const-generic capacities such as `MAX_ROUTE_DATA` remain
/// exact instead of collapsing to zero in the proc-macro process.
fn arg_wire_metadata(ty: &Type) -> (TokenStream, TokenStream, TokenStream) {
    let unwrapped = match ty {
        Type::Reference(reference) => &*reference.elem,
        other => other,
    };

    let legacy_size = arg_wire_size(unwrapped);
    let size = if matches!(unwrapped, Type::Array(_) | Type::Path(_)) {
        // Borrowed user layouts publish their size through the same decoder
        // that consumes them. Type aliases therefore keep the wire contract.
        quote! {{
            let size = <#ty as ::hopper::__macro_support::DecodeInstructionArg>::WIRE_SIZE;
            assert!(size <= u16::MAX as usize, "instruction argument exceeds manifest size range");
            size as u16
        }}
    } else {
        quote! { #legacy_size }
    };
    let encoding = if matches!(unwrapped, Type::Array(_) | Type::Path(_)) {
        quote! { <#ty as ::hopper::__macro_support::DecodeInstructionArg>::ENCODING }
    } else if is_rest_arg(ty) {
        // The rest of the data. A client has to know that to send it
        // anything: published as a fixed argument of no bytes, every
        // generated builder refused a slice that was not empty. An alias of
        // the slice type is a path, and reaches the same answer through its
        // decoder above.
        quote! { ::hopper::hopper_schema::ArgEncoding::Rest }
    } else {
        quote! { ::hopper::hopper_schema::ArgEncoding::Fixed }
    };
    // What the value is comes from the decoder too. The spelling published
    // beside it stops at a type alias: `type Nonce = u16` is `Nonce` there,
    // and a `u16` here.
    let kind = if matches!(unwrapped, Type::Array(_) | Type::Path(_)) {
        quote! { <#ty as ::hopper::__macro_support::DecodeInstructionArg>::KIND }
    } else {
        quote! { ::hopper::hopper_schema::ArgKind::Undeclared }
    };
    (size, encoding, kind)
}

pub(super) fn observation_discriminator(attr: &Attribute) -> Result<Vec<u8>> {
    extract_instruction_attribute(core::slice::from_ref(attr))?
        .map(|(tag, _)| tag)
        .ok_or_else(|| syn::Error::new_spanned(attr, "expected observation instruction tag"))
}

fn prepare_handler(function: &mut ItemFn, tiny_profile: bool) -> Result<Option<Handler>> {
    if !function
        .attrs
        .iter()
        .any(|attr| attr_has_name(attr, "instruction"))
    {
        return Ok(None);
    }

    let mut outcomes = Vec::new();
    for attr in &function.attrs {
        if attr.path().is_ident("outcome") {
            outcomes.extend(crate::outcomes::parse_attribute(attr)?);
        }
    }
    function
        .attrs
        .retain(|attr| !attr.path().is_ident("outcome"));
    let mut transitions = Vec::new();
    for attr in function
        .attrs
        .iter()
        .filter(|a| a.path().is_ident("transition"))
    {
        transitions.extend(crate::outcomes::parse_attribute(attr)?);
    }
    function.attrs.retain(|a| !a.path().is_ident("transition"));
    let mut record_attrs = function
        .attrs
        .iter()
        .filter(|a| a.path().is_ident("records_mut"));
    let records = record_attrs
        .next()
        .map(|a| a.parse_args::<crate::record_borrows::Records>())
        .transpose()?;
    if let Some(extra) = record_attrs.next() {
        return Err(syn::Error::new_spanned(
            extra,
            "declare record bindings in one #[records_mut] attribute",
        ));
    }
    let groups = function
        .attrs
        .iter()
        .filter(|a| a.path().is_ident("records"))
        .map(|a| a.parse_args::<crate::record_borrows::Records>())
        .collect::<syn::Result<Vec<_>>>()?;
    if records.is_some() && !groups.is_empty() {
        return Err(syn::Error::new_spanned(
            &function.sig,
            "use one record declaration style per handler",
        ));
    }
    function
        .attrs
        .retain(|a| !a.path().is_ident("records_mut") && !a.path().is_ident("records"));
    let mut modifiers = extract_handler_modifiers(&mut function.attrs)?;
    if tiny_profile && !modifiers.is_empty() {
        return Err(syn::Error::new_spanned(
            &function.sig,
            "profile = \"tiny\" does not allow #[pipeline], #[receipt], #[invariant], or #[access_control] handler modifiers; use profile = \"strict\" or profile = \"audit\" for modifier instrumentation",
        ));
    }

    let (discriminator, instruction_policy) = extract_instruction_attribute(&function.attrs)?
        .ok_or_else(|| {
            syn::Error::new_spanned(
                &function.sig,
                "hopper_program requires #[instruction(N)] on each generated handler",
            )
        })?;

    if function.sig.inputs.is_empty() {
        return Err(syn::Error::new_spanned(
            &function.sig,
            "hopper_program handlers must start with either `ctx: &mut Context<'_>`, `ctx: Context<MyAccounts>`, or `ctx: Ctx<MyAccounts>`",
        ));
    }

    let mut inputs = function.sig.inputs.iter_mut();
    let first = inputs.next().expect("checked above");
    let binding = classify_context_binding(first)?;
    if let Some(path) = &instruction_policy.bind_error {
        if matches!(binding, ContextBinding::Raw) {
            return Err(syn::Error::new_spanned(
                path,
                "`bind_error` requires a typed account context",
            ));
        }
    }

    let mut arg_names = Vec::new();
    let mut arg_types = Vec::new();
    for (index, input) in inputs.enumerate() {
        match input {
            FnArg::Typed(pat_type) => {
                arg_names.push(match pat_type.pat.as_ref() {
                    Pat::Ident(pat_ident) => wire_arg_name(&pat_ident.ident),
                    _ => format!("arg{index}"),
                });
                arg_types.push((*pat_type.ty).clone());
            }
            FnArg::Receiver(receiver) => {
                return Err(syn::Error::new_spanned(
                    receiver,
                    "hopper_program does not support methods; use free functions inside the module",
                ));
            }
        }
    }

    // A byte slice takes every byte that is left, so an argument after it
    // would always find the data empty. Say so here, where the handler is
    // written, and not as a refusal on chain.
    if let Some(parser) = &instruction_policy.parse_tail {
        let tail = arg_types.last_mut().ok_or_else(|| {
            syn::Error::new_spanned(parser, "`parse_tail` requires a final instruction argument")
        })?;
        // Builders, address recipes and account constraints share the wire
        // representation. The handler receives the parser's return value.
        *tail = syn::parse_quote!(&[u8]);
    }
    if arg_types.is_empty() {
        if let Some(path) = &instruction_policy.decode_error {
            return Err(syn::Error::new_spanned(
                path,
                "`decode_error` needs at least one instruction argument",
            ));
        }
    }
    if let Some(early) = arg_types.iter().rev().skip(1).find(|ty| is_rest_arg(ty)) {
        return Err(syn::Error::new_spanned(
            early,
            "`&[u8]` takes the rest of the instruction data, so it has to be the handler's last \
             argument. Move it to the end, or give it a length: `&[u8; N]` or a bounded vector",
        ));
    }

    // `ctx_args = K` is only valid when the handler's leading arg is a
    // typed `Context<MyAccounts>`. the `&mut Context<'_>` raw form
    // doesn't have a `bind_with_args` to route to. And K must not
    // exceed the handler's own value-arg count, because we decode one
    // arg per slot and the first K go to the binder.
    if instruction_policy.shared_bind && matches!(binding, ContextBinding::Raw) {
        return Err(syn::Error::new_spanned(
            &function.sig,
            "`shared_bind` is about the checks of a typed context, and this handler takes \
             `&mut Context<'_>`, which has none. Remove it, or take `Ctx<MyAccounts>`",
        ));
    }
    let ctx_args = instruction_policy.ctx_args as usize;
    if ctx_args > 0 {
        if matches!(binding, ContextBinding::Raw) {
            return Err(syn::Error::new_spanned(
                &function.sig,
                "`ctx_args = ...` requires a typed `Context<MyAccounts>` parameter, not `&mut Context<'_>`",
            ));
        }
        if ctx_args > arg_types.len() {
            return Err(syn::Error::new_spanned(
                &function.sig,
                format!(
                    "`ctx_args = {ctx_args}` exceeds the handler's {} value argument(s)",
                    arg_types.len(),
                ),
            ));
        }
    }

    if records.is_some() || !groups.is_empty() {
        if matches!(binding, ContextBinding::Raw)
            || modifiers.remaining_accounts_max.is_some()
            || !transitions.is_empty()
        {
            return Err(syn::Error::new_spanned(
                &function.sig,
                "record bindings require a typed handler body and own its remaining account list",
            ));
        }
        let ctx = context_ident(function)?;
        modifiers.remaining_accounts_max = Some(if let Some(legacy) = &records {
            legacy.apply(function, &ctx, &arg_names)?
        } else {
            crate::record_borrows::Records::apply_groups(&groups, function, &ctx, &arg_names)?
        });
        // Record IDs and address operands have concrete wire types even when
        // the author spells the handler parameter using a type alias.
        for (name, ty) in arg_names.iter().zip(&mut arg_types) {
            if records.iter().chain(&groups).any(|g| g.uses_id(name)) {
                if instruction_policy.parse_tail.is_some() && arg_names.last() == Some(name) {
                    return Err(syn::Error::new_spanned(
                        ty,
                        "a parsed tail cannot also be a record ID",
                    ));
                }
                if records.iter().chain(&groups).any(|g| g.uses_address(name)) {
                    return Err(syn::Error::new_spanned(
                        ty,
                        "a record ID and its namespace require separate arguments",
                    ));
                }
                *ty = syn::parse_quote!(u64);
            } else if records.iter().chain(&groups).any(|g| g.uses_address(name)) {
                if instruction_policy.parse_tail.is_some() && arg_names.last() == Some(name) {
                    return Err(syn::Error::new_spanned(
                        ty,
                        "a parsed tail cannot also be a record namespace",
                    ));
                }
                *ty = syn::parse_quote!(::hopper::prelude::Address);
            }
        }
    }
    if let Some(rule) = transitions.first() {
        if transitions.len() != 1 || !outcomes.is_empty() || !modifiers.is_empty() {
            return Err(syn::Error::new_spanned(&function.sig, "#[transition] describes one edit and requires a handler without other execution modifiers"));
        }
        if matches!(binding, ContextBinding::Raw) {
            return Err(syn::Error::new_spanned(
                &function.sig,
                "#[transition] requires a typed account context",
            ));
        }
        let ctx = context_ident(function)?;
        crate::outcomes::transition(function, &ctx, rule)?;
    }
    let returns = handler_return_type(&function.sig.output);
    if returns.is_some() && (!outcomes.is_empty() || !transitions.is_empty()) {
        return Err(syn::Error::new_spanned(
            &function.sig.output,
            "a handler with #[outcome] or #[transition] returns `ProgramResult`: its result is \
             the state change the attribute describes, so it has no value to publish as return \
             data",
        ));
    }
    apply_handler_modifiers(function, &binding, &modifiers)?;
    if !outcomes.is_empty() {
        if matches!(binding, ContextBinding::Raw) {
            return Err(syn::Error::new_spanned(
                &function.sig,
                "#[outcome] requires a typed account context",
            ));
        }
        let ctx = context_ident(function)?;
        crate::outcomes::apply(function, &ctx, &outcomes)?;
    }

    Ok(Some(Handler {
        discriminator,
        fn_name: function.sig.ident.clone(),
        binding,
        arg_names,
        arg_types,
        receipt: modifiers.receipt,
        remaining_accounts_max: modifiers.remaining_accounts_max,
        instruction_policy,
        returns,
    }))
}

/// `T` when a handler is declared `-> Result<T, ..>` and `T` is not `()`.
///
/// `ProgramResult`, `Result<(), E>` and any other spelling return nothing:
/// the handler's value is the instruction's success or failure and no
/// return data is set.
fn handler_return_type(output: &ReturnType) -> Option<Type> {
    let ReturnType::Type(_, ty) = output else {
        return None;
    };
    let Type::Path(TypePath { path, .. }) = ty.as_ref() else {
        return None;
    };
    let last = path.segments.last()?;
    if last.ident != "Result" {
        return None;
    }
    let PathArguments::AngleBracketed(arguments) = &last.arguments else {
        return None;
    };
    let GenericArgument::Type(value) = arguments.args.first()? else {
        return None;
    };
    if matches!(value, Type::Tuple(tuple) if tuple.elems.is_empty()) {
        return None;
    }
    Some(value.clone())
}

#[cfg(test)]
fn handler_invocation(handler: &Handler) -> TokenStream {
    handler_invocation_form(handler, None, false, 1, false)
}

/// The body of one dispatch helper: decode, bind, call the handler.
///
/// `site` numbers the helper within the program. A typed context is bound
/// through `__hopper_bind_sited::<site>`, which is the context's ordinary
/// bind compiled once for this helper. A context that one handler uses is
/// folded into that handler by the compiler either way. A context that two
/// handlers share used to be one function both called: the helper wrote
/// the whole context to the stack for it and copied the bound accounts
/// back out, about 30 compute units a call. With a copy each, both fold.
fn handler_invocation_form(
    handler: &Handler,
    form: Option<&(Ident, usize)>,
    tiny: bool,
    site: u32,
    scoped: bool,
) -> TokenStream {
    let fn_name = form.map_or(&handler.fn_name, |(name, _)| name);
    let ctx_args = handler.instruction_policy.ctx_args as usize;
    let site = proc_macro2::Literal::u32_unsuffixed(site);
    // The low bits identify the bind specialization. The high bit selects
    // one funded CPI body across contexts that create held accounts.
    // `scoped` is the count-exact entrypoint's own copy of the helper.
    let site = if tiny && scoped {
        quote! {
            { #site | __HOPPER_CREATE_MODE | ::hopper::hopper_runtime::system::SCOPED_HOLDS_SITE }
        }
    } else if tiny {
        quote! { { #site | __HOPPER_CREATE_MODE } }
    } else {
        quote! { #site }
    };

    // A handler declared `-> Result<T, ..>` hands its `Ok` value to the
    // dispatcher, which publishes it as return data after everything else
    // on the Ok path has run. `returning` is the binding that receives the
    // value and `finish` the tail expression that publishes it; both are
    // the old shape, a bare call and `Ok(())`, for a handler that returns
    // nothing.
    let returning = handler
        .returns
        .as_ref()
        .map(|_| quote! { let __hopper_returned = });
    let finish = match &handler.returns {
        Some(_) => quote! {{
            #[allow(unused_imports)]
            use ::hopper::__macro_support::{PublishNative as _, PublishWire as _};
            (&::hopper::__macro_support::Returned(&__hopper_returned)).publish()
        }},
        None => quote! { ::core::result::Result::Ok(()) },
    };
    // Retain the original account slice for a port's failure diagnostics.
    // The binder temporarily borrows the context mutably, and may reorder
    // independent checks compared with the program being replaced.
    let bind_accounts = handler
        .instruction_policy
        .bind_error
        .as_ref()
        .map(|_| quote!(let __hopper_error_accounts = ctx.accounts();));
    let disc_len = handler.discriminator.len();
    let bind_error = handler
        .instruction_policy
        .bind_error
        .as_ref()
        .map(|path| quote!(.map_err(|error| #path(error, __hopper_error_accounts, data.get(#disc_len..).unwrap_or(&[])))));
    let decode_error = handler
        .instruction_policy
        .decode_error
        .as_ref()
        .map(|path| quote!(.map_err(#path)));

    // Fast path: no instruction args at all.
    if handler.arg_types.is_empty() {
        return match &handler.binding {
            // Raw `&mut Context<'_>` handlers have no typed context spec
            // to name, so there is no `EMIT_TOUCH_MAP` const to consult
            // and this form never emits a touch map (documented). Keep
            // the prior codegen shape byte-for-byte.
            ContextBinding::Raw if handler.returns.is_none() => quote! { #fn_name(ctx) },
            ContextBinding::Raw => quote! {{
                #returning #fn_name(ctx)?;
                #finish
            }},
            // Typed context, args-less: bind, run the handler, and on the
            // Ok path only, const-guard the self-describing touch-map
            // emit (touch-map). See `ok_path_touch_map_emit` for the rationale.
            ContextBinding::Typed { spec } => {
                let emit = ok_path_touch_map_emit(spec);
                quote! {{
                    #bind_accounts
                    #returning #fn_name(#spec::__hopper_bind_sited::<#site>(ctx) #bind_error ?)?;
                    #emit
                    #finish
                }}
            }
        };
    }

    let arg_idents: Vec<Ident> = (0..handler.arg_types.len())
        .map(|index| format_ident!("__hopper_arg_{index}"))
        .collect();
    let bind_views = handler.infers_ctx_args() && form.is_none();
    let tail_parser = |index: usize| {
        handler
            .instruction_policy
            .parse_tail
            .as_ref()
            .filter(|_| index + 1 == handler.arg_types.len())
    };
    let decode_stmts: Vec<_> = handler
        .arg_types
        .iter()
        .zip(arg_idents.iter())
        .enumerate()
        .map(|(index, (arg_ty, arg_ident))| {
            if form.is_some_and(|(_, position)| *position == index) {
                return quote!(let #arg_ident: #arg_ty = __hopper_key;);
            }
            // The last argument of an ordinary handler has to use every
            // byte that is left, and its decoder is told so: a string then
            // tests its count against the remaining length once, where
            // decoding it and testing for leftovers would be two tests. A
            // key form keeps its own closing test below.
            let decode = if form.is_none() && index + 1 == handler.arg_types.len() {
                quote!(decode_last)
            } else {
                quote!(decode)
            };
            // A program built with `check-logs` says which argument it
            // could not read. Without the feature this is `decode(..)?`.
            let line = format!("{fn_name} failed: argument {}", handler.arg_names[index]);
            if let Some(parse) = tail_parser(index) {
                // The parser is the author's function and it runs before
                // the bind. A count-exact entry's context still says no
                // gate has been installed, which the bind may no longer
                // take for granted. Every other context never said so.
                let forget = tiny.then(|| quote!(ctx.forget_entry_proof();));
                return quote! {
                    let __hopper_tail_bytes = __hopper_decoder.take_remaining();
                    let #arg_ident = ::hopper::__runtime::__hopper_named_try!(#line,
                        #parse(__hopper_tail_bytes) #decode_error
                    );
                    #forget
                };
            }
            if bind_views {
                let last = index + 1 == handler.arg_types.len();
                return quote! {
                    #[allow(unused_imports)]
                    use ::hopper::__macro_support::DecodeOwnedArg as _;
                    let #arg_ident = ::hopper::__runtime::__hopper_named_try!(#line,
                        ::hopper::__macro_support::BindArg::<#arg_ty>(::core::marker::PhantomData)
                            .read_for_bind::<#last>(&mut __hopper_decoder) #decode_error
                    );
                };
            }
            quote! {
                let #arg_ident: #arg_ty = ::hopper::__runtime::__hopper_named_try!(
                    #line,
                    <#arg_ty as ::hopper::__macro_support::DecodeInstructionArg>::#decode(
                        &mut __hopper_decoder,
                    ) #decode_error
                );
            }
        })
        .collect();

    // Build the context expression. `ctx_args == 0` keeps the legacy
    // `bind(ctx)?` (or raw `ctx`). `ctx_args > 0` routes to
    // `bind_with_args(ctx, arg0, ..., arg{K-1})?`. the same decoded
    // values are *also* reused as handler arguments, so the pattern
    // matches Anchor's "seeds refer to an arg the handler also sees"
    // ergonomics but with real typed bindings.
    //
    // `emit` is the Ok-path, const-guarded touch-map finish call (touch-map);
    // it is empty for raw contexts, which have no typed spec to name.
    let references = arg_idents.iter().enumerate().map(|(index, id)| {
        if tail_parser(index).is_some() {
            quote!(&__hopper_tail_bytes)
        } else if bind_views {
            quote!(#id.as_arg())
        } else {
            quote!(&#id)
        }
    });
    let values: Vec<_> = arg_idents
        .iter()
        .enumerate()
        .map(|(index, id)| {
            if bind_views && tail_parser(index).is_none() {
                quote!(#id.into_arg())
            } else {
                quote!(#id)
            }
        })
        .collect();
    let (ctx_expr, emit) = match (&handler.binding, ctx_args) {
        (ContextBinding::Raw, _) => (quote! { ctx }, TokenStream::new()),
        // No `ctx_args` written: the context's binder is handed every
        // value and keeps the ones it declared. Wire-backed arguments
        // borrow the input until the context or handler needs the value.
        (ContextBinding::Typed { spec }, _) if handler.infers_ctx_args() => (
            quote! { #spec::__hopper_bind_from::<_, #site>(ctx, ( #( #references, )* )) #bind_error ? },
            ok_path_touch_map_emit(spec),
        ),
        (ContextBinding::Typed { spec }, 0) => (
            quote! { #spec::__hopper_bind_sited::<#site>(ctx) #bind_error ? },
            ok_path_touch_map_emit(spec),
        ),
        (ContextBinding::Typed { spec }, k) => {
            let binder_args = arg_idents[..k].iter().enumerate().map(|(index, id)| {
                if tail_parser(index).is_some() {
                    quote!(__hopper_tail_bytes)
                } else {
                    quote!(#id)
                }
            });
            (
                quote! { #spec::__hopper_bind_sited::<#site>(ctx, #(#binder_args),*) #bind_error ? },
                ok_path_touch_map_emit(spec),
            )
        }
    };

    // Raw contexts keep the exact prior tail expression (`handler(ctx,
    // args)`); typed contexts split it so the touch-map emit lands on the
    // Ok path only. `emit` is empty for the raw case, so its branch is
    // still `handler(...)` with no epilogue.
    let call = match &handler.binding {
        ContextBinding::Raw if handler.returns.is_none() => {
            quote! { #fn_name(#ctx_expr, #(#values),*) }
        }
        ContextBinding::Raw => quote! {
            #returning #fn_name(#ctx_expr, #(#values),*)?;
            #finish
        },
        ContextBinding::Typed { .. } => quote! {
            #bind_accounts
            #returning #fn_name(#ctx_expr, #(#values),*)?;
            #emit
            #finish
        },
    };

    // Skip the discriminator prefix so the arg decoder starts at the
    // first payload byte. `disc_len` is the source of truth; it is
    // computed from the parsed bytes (1 for single-byte, N for
    // multi-byte). Single-byte programs keep the exact old offset.
    // The name a wrong data length is refused under.
    let length_line = format!("{fn_name} failed: data length");
    if form.is_some() {
        // The tiny entrypoint reserves one physical slot for a trailing key.
        // After key resolution, its logical account ceiling is the ordinary handler's.
        let logical_bound = match (&handler.binding, &handler.remaining_accounts_max) {
            (ContextBinding::Typed { spec }, Some(physical_remaining)) if tiny => quote! {
                if ctx.num_accounts() >= <#spec>::ACCOUNT_ROOM + (#physical_remaining) {
                    return Err(::hopper::__runtime::ERR_TOO_MANY_ACCOUNTS);
                }
            },
            _ => TokenStream::new(),
        };
        return quote! {{
            let mut __hopper_decoder = ::hopper::__macro_support::Decoder::new(data.get(#disc_len..).unwrap_or(&[]));
            let [selector] = ::hopper::__runtime::__hopper_named_try!(
                #length_line,
                __hopper_decoder.read_array::<1>() #decode_error
            );
            ctx.with_key_argument(selector, |ctx, __hopper_key| {
                #logical_bound
                #(#decode_stmts)*
                ::hopper::__runtime::__hopper_named_try!(#length_line, __hopper_decoder.finish() #decode_error);
                #call
            })
        }};
    }
    // Where every argument has a fixed size, the whole length is tested
    // once, up front. The decoder below then reads from data whose length
    // is a known constant, and the compiler drops its per-argument tests.
    // The sizes are the decoders' own constants, so a type alias or a user
    // layout counts as what it decodes to, and one argument without a
    // fixed size makes the list `None` and the test disappear.
    //
    // The length is a constant item, so it is computed when the program
    // compiles whatever the number of arguments. Left to the optimizer, the
    // sum folds for a handful of arguments and stays a loop for sixty.
    //
    // The refusal goes through a `#[cold]` constructor. A plain early return
    // is a branch the compiler weighs as even, and it halves what it thinks
    // the odds of reaching the handler are. Enough of those and the handler
    // call counts as cold, is no longer inlined into this function, and the
    // pair comes out about a kilobyte larger. The cold call tells it which
    // side is the rare one.
    let arg_types = &handler.arg_types;
    let invalid_data = quote!(::hopper::__runtime::ProgramError::InvalidInstructionData);
    let logged_length_error = match &handler.instruction_policy.decode_error {
        Some(map) => quote!(#map(#invalid_data)),
        None => invalid_data,
    };
    quote! {{
        const __HOPPER_ARGS_LEN: ::core::option::Option<usize> =
            ::hopper::__macro_support::exact_args_len(&[
                #( ::hopper::__macro_support::fixed_arg_len::<#arg_types>() ),*
            ]);
        if let ::core::option::Option::Some(__hopper_args_len) = __HOPPER_ARGS_LEN {
            if data.len() != #disc_len + __hopper_args_len {
                return ::hopper::__runtime::__hopper_named_refusal!(
                    #length_line,
                    #logged_length_error,
                    ::hopper::__runtime::ProgramError::err_invalid_instruction_data() #decode_error
                );
            }
        }
        let mut __hopper_decoder = ::hopper::__macro_support::Decoder::new(data.get(#disc_len..).unwrap_or(&[]));
        #(#decode_stmts)*
        #call
    }}
}

/// Touch-map support: the Ok-path, const-guarded self-describing touch-map
/// emit that a dispatch helper runs after its typed handler returns Ok.
///
/// `<Spec>::EMIT_TOUCH_MAP` is a `const bool` the `#[hopper::context]`
/// macro emits on the spec type: `true` only when the author opted in
/// via `#[hopper::context(emit_touch_map)]`, `false` otherwise. Because
/// the guard is a `const`, the compiler dead-code-eliminates the whole
/// `if` (zero instructions) for every context that did not opt in, so
/// this taxes nobody on the golden path.
///
/// It runs ONLY on the Ok path, the dispatch helper places it after
/// `handler(...)?`, so any `Err` (via `?`, `require!`, a failed
/// invariant, an access-control gate) short-circuits before reaching it.
/// A failed, rolled-back instruction therefore never emits a
/// self-describing record advertising Write ranges it did not keep. This
/// is the fix for the failed-instruction emission regression where a `Drop`-based emit fired on
/// every scope exit, including error returns. `ctx` is borrowable here
/// because the bound context (which reborrowed `&mut ctx`) was moved into
/// the handler and dropped when it returned, so the reborrow has ended.
///
/// The same Ok-path slot closes the context's held accounts first: a
/// `StateMut<..>` field declared `close = target` is still borrowed while
/// the handler runs, and is free again here. `<Spec>::CLOSES_HELD` is a
/// `const bool` too, so a context with nothing to close compiles to nothing.
fn ok_path_touch_map_emit(spec: &Path) -> TokenStream {
    quote! {
        if #spec::CLOSES_HELD {
            #spec::close_held(ctx)?;
        }
        if #spec::EMIT_TOUCH_MAP {
            ctx.finish_with_touch_map();
        }
    }
}

fn classify_context_binding(arg: &mut FnArg) -> Result<ContextBinding> {
    let FnArg::Typed(pat_type) = arg else {
        return Err(syn::Error::new_spanned(
            arg,
            "hopper_program handlers must use a typed context parameter, not a method receiver",
        ));
    };

    if is_raw_context_ref(&pat_type.ty) {
        return Ok(ContextBinding::Raw);
    }

    if let Some(spec) = extract_typed_context_spec(&pat_type.ty)? {
        let spec = strip_context_type_args(spec);
        let bound_ty = bind_type_for(&spec)?;
        *pat_type.ty = bound_ty;
        mark_pattern_mutable(&mut pat_type.pat)?;
        return Ok(ContextBinding::Typed { spec });
    }

    Err(syn::Error::new_spanned(
        &pat_type.ty,
        "hopper_program handlers must start with either `ctx: &mut Context<'_>`, `ctx: Context<MyAccounts>`, or `ctx: Ctx<MyAccounts>`",
    ))
}

/// Parse an `#[invariant(...)]` attribute on a handler.
///
/// Accepts:
/// - `#[invariant(expr)]`. condition only.
/// - `#[invariant(expr, err = MyError::Variant)]`. condition plus
///   typed error variant. The variant must come from an enum decorated
///   with `#[hopper::error_code]` so that `.code()` and `.invariant_idx()`
///   exist on it at expansion time.
///
/// Additional positional args or repeated `err =` keys are rejected
/// so mistakes surface early rather than silently emit stray code.
fn parse_invariant_attr(attr: &Attribute) -> Result<InvariantSpec> {
    let args = attr.parse_args_with(Punctuated::<Expr, Token![,]>::parse_terminated)?;
    let mut items = args.into_iter();
    let condition = items.next().ok_or_else(|| {
        syn::Error::new_spanned(attr, "#[invariant(...)] requires a boolean condition")
    })?;

    let mut error_variant: Option<Expr> = None;
    for extra in items {
        if let Expr::Assign(ref assign) = extra {
            if let Expr::Path(ref left) = *assign.left {
                if left.path.is_ident("err") {
                    if error_variant.is_some() {
                        return Err(syn::Error::new_spanned(
                            &extra,
                            "#[invariant(...)]: `err = ...` may only be set once",
                        ));
                    }
                    error_variant = Some((*assign.right).clone());
                    continue;
                }
            }
        }
        return Err(syn::Error::new_spanned(
            extra,
            "#[invariant(cond[, err = MyError::Variant])] supports only `err = ...` after the condition",
        ));
    }

    Ok(InvariantSpec {
        condition,
        error_variant,
    })
}

fn extract_handler_modifiers(attrs: &mut Vec<Attribute>) -> Result<HandlerModifiers> {
    let mut modifiers = HandlerModifiers::default();
    let mut retained = Vec::with_capacity(attrs.len());

    for attr in attrs.drain(..) {
        if attr_has_name(&attr, "pipeline") {
            modifiers.pipeline = true;
            continue;
        }
        if attr_has_name(&attr, "receipt") {
            if !matches!(attr.meta, syn::Meta::Path(_)) {
                return Err(syn::Error::new_spanned(
                    attr,
                    "receipt does not take arguments yet; use bare #[receipt]",
                ));
            }
            modifiers.receipt = true;
            continue;
        }
        if attr_has_name(&attr, "invariant") {
            modifiers.invariants.push(parse_invariant_attr(&attr)?);
            continue;
        }
        if attr_has_name(&attr, "access_control") {
            // `#[access_control(expr)]` - parse the expression inside
            // the parens. Anchor's spelling. Multiple attributes are
            // allowed and each gate is evaluated in declaration order;
            // the first false bails the handler.
            let expr: Expr = attr.parse_args().map_err(|e| {
                syn::Error::new(
                    e.span(),
                    "#[access_control(expr)] requires a boolean expression inside the parens",
                )
            })?;
            modifiers.access_control.push(expr);
            continue;
        }
        if attr_has_name(&attr, "remaining_accounts") {
            if modifiers.remaining_accounts_max.is_some() {
                return Err(syn::Error::new_spanned(
                    attr,
                    "#[remaining_accounts(...)] may only be declared once",
                ));
            }
            let entries = attr.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)?;
            let mut max = None;
            for entry in entries {
                match entry {
                    Meta::NameValue(value) if value.path.is_ident("max") => {
                        if max.is_some() {
                            return Err(syn::Error::new_spanned(
                                value,
                                "remaining_accounts max may only be set once",
                            ));
                        }
                        max = Some(value.value);
                    }
                    other => {
                        return Err(syn::Error::new_spanned(
                            other,
                            "expected #[remaining_accounts(max = CONST)]",
                        ));
                    }
                }
            }
            modifiers.remaining_accounts_max = Some(max.ok_or_else(|| {
                syn::Error::new_spanned(&attr, "remaining_accounts requires `max = CONST`")
            })?);
            continue;
        }
        retained.push(attr);
    }

    *attrs = retained;
    Ok(modifiers)
}

fn apply_handler_modifiers(
    function: &mut ItemFn,
    binding: &ContextBinding,
    modifiers: &HandlerModifiers,
) -> Result<()> {
    if !modifiers.pipeline
        && !modifiers.receipt
        && modifiers.invariants.is_empty()
        && modifiers.access_control.is_empty()
    {
        return Ok(());
    }

    let ctx_ident = context_ident(function)?;
    let raw_ctx = raw_context_expr(&ctx_ident, binding);
    let original_block = function.block.clone();

    if modifiers.receipt && matches!(binding, ContextBinding::Raw) {
        return Err(syn::Error::new_spanned(
            &function.sig,
            "#[receipt] currently requires a typed Hopper context so receipt segments can be derived from #[hopper_context]",
        ));
    }

    let pipeline_checks = if modifiers.pipeline {
        quote! {
            #raw_ctx.require_unique_writable_accounts()?;
            #raw_ctx.require_unique_signer_accounts()?;
        }
    } else {
        TokenStream::new()
    };

    let receipt_begin = if modifiers.receipt {
        match binding {
            ContextBinding::Typed { spec } => quote! {
                const _: () = ::core::assert!(
                    !#spec::__HOPPER_HOLDS_EXCLUSIVE,
                    "#[receipt] snapshots each mutable account before and after the handler, \
                     and a `StateMut<..>` field keeps its account exclusively borrowed for the \
                     whole handler. Declare that field `Account<'info, T>` in a context used \
                     with #[receipt]."
                );
                let __hopper_receipt_scope = #spec::begin_receipt_scope::<256>(&#raw_ctx)?;
            },
            ContextBinding::Raw => TokenStream::new(),
        }
    } else {
        TokenStream::new()
    };

    let receipt_finish = if modifiers.receipt {
        quote! {
            __hopper_receipt_scope.finish(
                &#raw_ctx,
                __hopper_invariants_passed,
                __hopper_invariants_checked,
                __hopper_failure_info,
            )?;
        }
    } else {
        TokenStream::new()
    };

    // Build the failure-capture block for each invariant. Two flavors:
    //
    // 1. Bare condition (`#[invariant(cond)]`). on violation we preserve
    //    the legacy behavior: `ProgramError::InvalidAccountData`, no
    //    failure payload recorded.
    //
    // 2. Typed-error form (`#[invariant(cond, err = MyError::Variant)]`)
    //. on violation we extract `.code()` and `.invariant_idx()` from
    //    the variant (methods emitted by `#[hopper::error_code]`), stamp the
    //    receipt's failure slot when a receipt is in scope, and return
    //    `ProgramError::Custom(code)`. This is what makes the invariant
    //    name visible to off-chain consumers without a hand-written
    //    lookup table.
    //
    // When `#[receipt]` is not on the handler, the failure stamp has
    // nowhere to go and we skip the assignment. that also avoids an
    // `unused_assignments` warning from the generated code.
    let receipt_enabled = modifiers.receipt;
    let invariant_checks: Vec<_> = modifiers
        .invariants
        .iter()
        .enumerate()
        .map(|(position, spec)| {
            let cond = &spec.condition;
            let line = format!("{} failed: invariant #{position}", function.sig.ident);
            let on_fail = match &spec.error_variant {
                Some(err) => {
                    let stamp = if receipt_enabled {
                        quote! {
                            __hopper_failure_info = ::core::option::Option::Some((
                                __hopper_err_code,
                                __hopper_err_idx,
                                ::hopper::receipt::FailureStage::Invariant,
                            ));
                        }
                    } else {
                        TokenStream::new()
                    };
                    quote! {
                        let __hopper_err_variant = #err;
                        let __hopper_err_code: u32 = __hopper_err_variant.code();
                        let __hopper_err_idx: u8 = __hopper_err_variant.invariant_idx();
                        #stamp
                        __hopper_modifier_error = ::core::option::Option::Some(
                            ::hopper::__runtime::ProgramError::Custom(__hopper_err_code),
                        );
                    }
                }
                None => quote! {
                    __hopper_modifier_error = ::core::option::Option::Some(
                        ::hopper::__runtime::ProgramError::InvalidAccountData,
                    );
                },
            };
            quote! {
                if __hopper_modifier_error.is_none() {
                    let __hopper_invariant_value = (|| -> ::core::result::Result<bool, ::hopper::__runtime::ProgramError> {
                        Ok(#cond)
                    })()?;
                    __hopper_invariants_checked = __hopper_invariants_checked.saturating_add(1);
                    if !__hopper_invariant_value {
                        __hopper_invariants_passed = false;
                        ::hopper::__runtime::__hopper_note!(#line);
                        #on_fail
                    }
                }
            }
        })
        .collect();

    // Only declare `__hopper_failure_info` when a receipt scope will
    // consume it, otherwise the generated code would have an unused
    // variable. The variable must exist in scope for any
    // `__hopper_failure_info = Some(...)` assignment the checks emit,
    // so its declaration gates off the typed-error stamp above.
    let failure_info_decl = if receipt_enabled {
        quote! {
            let mut __hopper_failure_info: ::core::option::Option<(
                u32,
                u8,
                ::hopper::receipt::FailureStage,
            )> = None;
        }
    } else {
        TokenStream::new()
    };

    // Pre-handler access-control gates. Emitted before the pipeline
    // checks so a denied caller never even reaches the deduplication
    // pass. Each gate is an expression that evaluates in the handler's
    // scope (so it can reference `ctx`, any typed accessors, and all
    // handler arguments). A false result returns
    // `ProgramError::MissingRequiredSignature` - the canonical default
    // Anchor uses. Users who want a specific error can wrap the gate
    // in `require!(expr, MyError::NotAllowed)` inside the body
    // instead.
    let access_control_gates: Vec<_> = modifiers
        .access_control
        .iter()
        .enumerate()
        .map(|(position, expr)| {
            let line = format!("{} failed: access_control #{position}", function.sig.ident);
            quote! {
                if !(#expr) {
                    return ::hopper::__runtime::__hopper_named_refusal!(
                        #line,
                        ::hopper::__runtime::ProgramError::MissingRequiredSignature,
                        ::core::result::Result::Err(
                            ::hopper::__runtime::ProgramError::MissingRequiredSignature,
                        )
                    );
                }
            }
        })
        .collect();

    *function.block = syn::parse_quote!({
        #(#access_control_gates)*
        #pipeline_checks
        #receipt_begin
        let mut __hopper_invariants_passed = true;
        let mut __hopper_invariants_checked: u16 = 0;
        let __hopper_result = (|| #original_block)();

        match __hopper_result {
            Ok(__hopper_value) => {
                let mut __hopper_modifier_error: ::core::option::Option<::hopper::__runtime::ProgramError> = None;
                #failure_info_decl
                #(#invariant_checks)*
                #receipt_finish
                if let ::core::option::Option::Some(__hopper_error) = __hopper_modifier_error {
                    Err(__hopper_error)
                } else {
                    Ok(__hopper_value)
                }
            }
            Err(__hopper_error) => Err(__hopper_error),
        }
    });

    Ok(())
}

fn context_ident(function: &ItemFn) -> Result<Ident> {
    let Some(first) = function.sig.inputs.first() else {
        return Err(syn::Error::new_spanned(
            &function.sig,
            "hopper_program handlers require a leading context parameter",
        ));
    };
    let FnArg::Typed(pat_type) = first else {
        return Err(syn::Error::new_spanned(
            first,
            "hopper_program handlers must use a simple context identifier when execution modifiers are present",
        ));
    };
    let Pat::Ident(ident) = pat_type.pat.as_ref() else {
        return Err(syn::Error::new_spanned(
            pat_type.pat.as_ref(),
            "execution modifiers require a simple identifier like `ctx` for the first parameter",
        ));
    };
    Ok(ident.ident.clone())
}

fn raw_context_expr(ctx_ident: &Ident, binding: &ContextBinding) -> TokenStream {
    match binding {
        ContextBinding::Raw => quote! { #ctx_ident },
        ContextBinding::Typed { .. } => quote! { #ctx_ident.raw() },
    }
}

fn attr_has_name(attr: &Attribute, name: &str) -> bool {
    attr.path()
        .segments
        .last()
        .map(|segment| segment.ident == name)
        .unwrap_or(false)
}

fn is_raw_context_ref(ty: &Type) -> bool {
    let Type::Reference(reference) = ty else {
        return false;
    };
    if reference.mutability.is_none() {
        return false;
    }
    is_context_path(reference.elem.as_ref())
}

fn is_context_path(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Path(TypePath { qself: None, path })
            if path.segments.last().map(|segment| segment.ident == "Context" || segment.ident == "Ctx").unwrap_or(false)
    )
}

fn extract_typed_context_spec(ty: &Type) -> Result<Option<Path>> {
    let Type::Path(TypePath { qself: None, path }) = ty else {
        return Ok(None);
    };
    let Some(last) = path.segments.last() else {
        return Ok(None);
    };
    if last.ident != "Context" && last.ident != "Ctx" {
        return Ok(None);
    }

    let PathArguments::AngleBracketed(args) = &last.arguments else {
        return Err(syn::Error::new_spanned(
            last,
            "typed Hopper handlers use `Context<MyAccounts>` or `Ctx<MyAccounts>`",
        ));
    };

    let mut spec = None;
    for arg in &args.args {
        if let GenericArgument::Type(Type::Path(type_path)) = arg {
            if spec.is_some() {
                return Err(syn::Error::new_spanned(
                    arg,
                    "typed Hopper handlers accept exactly one context type argument",
                ));
            }
            spec = Some(type_path.path.clone());
        }
    }

    spec.map(Some).ok_or_else(|| {
        syn::Error::new_spanned(
            args,
            "typed Hopper handlers require a path type, e.g. `Context<Deposit>`",
        )
    })
}

fn bind_type_for(spec: &Path) -> Result<Type> {
    let mut bound = spec.clone();
    let Some(last) = bound.segments.last_mut() else {
        return Err(syn::Error::new_spanned(
            spec,
            "expected a concrete context type path",
        ));
    };
    last.arguments = PathArguments::None;
    last.ident = format_ident!("{}Ctx", last.ident);

    Ok(syn::parse_quote! { #bound<'_, '_> })
}

fn strip_context_type_args(mut spec: Path) -> Path {
    if let Some(last) = spec.segments.last_mut() {
        last.arguments = PathArguments::None;
    }
    spec
}

fn mark_pattern_mutable(pattern: &mut Box<Pat>) -> Result<()> {
    let Pat::Ident(ident) = pattern.as_mut() else {
        return Err(syn::Error::new_spanned(
            pattern.as_ref(),
            "typed Hopper context parameters must use a simple identifier pattern",
        ));
    };
    if ident.mutability.is_none() {
        ident.mutability = Some(Default::default());
    }
    Ok(())
}

/// Extract the discriminator plus any per-handler policy flags from
/// `#[instruction(N)]`, `#[instruction(discriminator = [0x1a, 0xf4])]`,
/// or either plus trailing `unsafe_memory` / `skip_token_checks` /
/// `allow_arbitrary_cpi` /
/// `ctx_args = K` levers.
///
/// Two discriminator forms are accepted:
///
/// - **Single byte.** `#[instruction(3)]` parses as a `u8` literal.
///   Dispatch emits a classic `match data[0]` so the compiler keeps
///   its jump-table optimization. This is the legacy shape and the
///   recommended one for programs with ≤256 instructions.
/// - **Multi-byte.** `#[instruction(discriminator = [0x1a, 0xf4, 0x3c, 0x2d])]`
///   parses as a byte-array literal (up to 8 bytes). Dispatch emits
///   a `data.starts_with(&[...])` chain ordered longest-prefix-first.
///   Used for Anchor-style 8-byte SHA-256 discriminators, namespaced
///   program ports, or any multi-program interop surface where a
///   single byte cannot be guaranteed unique across ABIs.
///
/// Returns the discriminator as `Vec<u8>` so both forms feed the
/// same downstream dispatch/codegen paths.
fn extract_instruction_attribute(
    attrs: &[Attribute],
) -> Result<Option<(Vec<u8>, InstructionPolicyArgs)>> {
    for attr in attrs {
        if !attr_has_name(attr, "instruction") {
            continue;
        }

        let tokens = match &attr.meta {
            syn::Meta::List(list) => list.tokens.clone(),
            _ => {
                return Err(syn::Error::new_spanned(
                    attr,
                    "hopper_program requires #[instruction(N, ...flags)] or #[instruction(discriminator = [bytes], ...flags)]",
                ));
            }
        };

        use syn::parse::{ParseStream, Parser};

        let parser = |input: ParseStream<'_>| -> Result<(Vec<u8>, InstructionPolicyArgs)> {
            // Peek to decide single-byte vs multi-byte form. A leading
            // `discriminator` identifier signals the array form; anything
            // else (integer literal, bare flag, nothing) falls through to
            // the single-byte / legacy path.
            let disc: Vec<u8> = if input.peek(syn::Ident)
                && input
                    .fork()
                    .parse::<Ident>()
                    .map(|i| i == "discriminator")
                    .unwrap_or(false)
            {
                let _: Ident = input.parse()?;
                let _: Token![=] = input.parse()?;
                let arr: syn::ExprArray = input.parse()?;
                if arr.elems.is_empty() {
                    return Err(syn::Error::new_spanned(
                        &arr,
                        "discriminator array must not be empty",
                    ));
                }
                if arr.elems.len() > 8 {
                    return Err(syn::Error::new_spanned(
                        &arr,
                        "discriminator array may be at most 8 bytes; longer prefixes cost CU at the dispatcher with no meaningful uniqueness benefit",
                    ));
                }
                let mut bytes = Vec::with_capacity(arr.elems.len());
                for elem in &arr.elems {
                    match elem {
                        Expr::Lit(ExprLit {
                            lit: Lit::Int(int), ..
                        }) => {
                            bytes.push(int.base10_parse::<u8>().map_err(|_| {
                                syn::Error::new_spanned(
                                    elem,
                                    "discriminator bytes must fit in u8 (0..=255)",
                                )
                            })?);
                        }
                        _ => {
                            return Err(syn::Error::new_spanned(
                                elem,
                                "discriminator array entries must be u8 integer literals",
                            ));
                        }
                    }
                }
                bytes
            } else {
                let disc_lit: Lit = input.parse()?;
                match disc_lit {
                    Lit::Int(lit_int) => vec![lit_int.base10_parse::<u8>()?],
                    other => {
                        return Err(syn::Error::new(
                            other.span(),
                            "instruction discriminator must be an integer literal or `discriminator = [bytes]`",
                        ));
                    }
                }
            };

            let mut policy = InstructionPolicyArgs::default();
            while input.peek(Token![,]) {
                input.parse::<Token![,]>()?;
                if input.is_empty() {
                    break;
                }
                let meta: Meta = input.parse()?;
                match meta {
                    Meta::Path(path) => match path_ident(&path)?.as_str() {
                        "unsafe_memory" => policy.unsafe_memory = true,
                        "skip_token_checks" => policy.skip_token_checks = true,
                        "allow_arbitrary_cpi" => policy.allow_arbitrary_cpi = true,
                        "shared_bind" => policy.shared_bind = true,
                        other => {
                            return Err(syn::Error::new(
                                path.span(),
                                format!(
                                    "unknown instruction policy flag `{other}`; expected `unsafe_memory`, `skip_token_checks`, `allow_arbitrary_cpi`, `shared_bind`, `ctx_args = K`, or `cu = N`",
                                ),
                            ));
                        }
                    },
                    Meta::NameValue(nv) => {
                        let name = path_ident(&nv.path)?;
                        match name.as_str() {
                            "unsafe_memory" => {
                                policy.unsafe_memory = expect_bool_lit(&nv.value)?;
                            }
                            "skip_token_checks" => {
                                policy.skip_token_checks = expect_bool_lit(&nv.value)?;
                            }
                            "allow_arbitrary_cpi" => {
                                policy.allow_arbitrary_cpi = expect_bool_lit(&nv.value)?;
                            }
                            "shared_bind" => {
                                policy.shared_bind = expect_bool_lit(&nv.value)?;
                            }
                            lever @ ("bind_error" | "decode_error" | "parse_tail") => {
                                let Expr::Path(path) = &nv.value else {
                                    return Err(syn::Error::new_spanned(
                                        &nv.value,
                                        format!("expected a function path for `{lever}`"),
                                    ));
                                };
                                let slot = match lever {
                                    "bind_error" => &mut policy.bind_error,
                                    "decode_error" => &mut policy.decode_error,
                                    _ => &mut policy.parse_tail,
                                };
                                if path.qself.is_some() || slot.replace(path.path.clone()).is_some()
                                {
                                    return Err(syn::Error::new_spanned(
                                        &nv.value,
                                        format!("supply one function path for `{lever}`"),
                                    ));
                                }
                            }
                            // `ctx_args = K`. forward the first K decoded
                            // instruction args to the typed context's
                            // `bind_with_args(...)`. A u8 cap matches the
                            // Hopper runtime's schema-wide 255-item limit
                            // (same cap as error variants) and sidesteps
                            // any argument-count collision with a huge
                            // handler signature.
                            "ctx_args" => {
                                let count = expect_u8_lit(&nv.value)?;
                                policy.ctx_args = count;
                                policy.ctx_args_given = true;
                            }
                            // `cu = N`: the measured compute units, for
                            // the manifest and the clients generated
                            // from it.
                            "cu" => {
                                let Expr::Lit(ExprLit {
                                    lit: Lit::Int(units),
                                    ..
                                }) = &nv.value
                                else {
                                    return Err(syn::Error::new(
                                        nv.value.span(),
                                        "expected an integer literal for `cu`",
                                    ));
                                };
                                policy.cu = units.base10_parse::<u32>().map_err(|_| {
                                    syn::Error::new(nv.value.span(), "`cu` must fit in a u32")
                                })?;
                                if policy.cu == 0 || policy.cu > 1_400_000 {
                                    return Err(syn::Error::new(
                                        nv.value.span(),
                                        "`cu` is the measured compute units of one instruction: 1 to 1,400,000",
                                    ));
                                }
                            }
                            other => {
                                return Err(syn::Error::new(
                                    nv.path.span(),
                                    format!(
                                        "unknown instruction policy lever `{other}`; expected `unsafe_memory`, `skip_token_checks`, `allow_arbitrary_cpi`, `shared_bind`, `bind_error`, `decode_error`, `parse_tail`, `ctx_args`, or `cu`",
                                    ),
                                ));
                            }
                        }
                    }
                    Meta::List(list) => {
                        return Err(syn::Error::new(
                            list.span(),
                            "instruction policy expects bare flags or `name = bool` pairs",
                        ));
                    }
                }
            }
            Ok((disc, policy))
        };

        let (disc, policy) = parser.parse2(tokens)?;
        return Ok(Some((disc, policy)));
    }
    Ok(None)
}

// ─────────────────────────────────────────────────────────────────────
// Regression tests for `#[instruction(N, ctx_args = K, ...)]` parsing
// and `handler_invocation` routing. These live in the proc-macro crate
// itself so they exercise `extract_instruction_attribute` /
// `handler_invocation` with real `syn` inputs, catching grammar-level
// regressions (parser rejects `ctx_args`, wrong error message shape,
// wrong bind target) before the framework-wide build ever runs.
// ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod ctx_args_tests {
    use super::*;
    use syn::parse_quote;

    fn extract(attr: Attribute) -> (Vec<u8>, InstructionPolicyArgs) {
        extract_instruction_attribute(&[attr])
            .expect("parse succeeded")
            .expect("attr present")
    }

    #[test]
    fn ctx_args_zero_is_default_when_absent() {
        let (disc, pol) = extract(parse_quote!(#[instruction(0)]));
        assert_eq!(disc, vec![0u8]);
        assert_eq!(pol.ctx_args, 0);
        assert!(!pol.unsafe_memory);
        assert!(!pol.skip_token_checks);
        assert!(!pol.allow_arbitrary_cpi);
    }

    #[test]
    fn single_byte_discriminator_becomes_one_element_vec() {
        let (disc, _) = extract(parse_quote!(#[instruction(42)]));
        assert_eq!(disc, vec![42u8]);
    }

    #[test]
    fn multi_byte_discriminator_parses_to_byte_vec() {
        let (disc, _) = extract(parse_quote!(
            #[instruction(discriminator = [0x1a, 0xf4, 0x3c, 0x2d])]
        ));
        assert_eq!(disc, vec![0x1a, 0xf4, 0x3c, 0x2d]);
    }

    #[test]
    fn multi_byte_rejects_empty_array() {
        let res = extract_instruction_attribute(&[parse_quote!(
            #[instruction(discriminator = [])]
        )]);
        let err = res.expect_err("empty array should error");
        assert!(err.to_string().contains("empty"));
    }

    #[test]
    fn multi_byte_rejects_oversize_array() {
        let res = extract_instruction_attribute(&[parse_quote!(
            #[instruction(discriminator = [1, 2, 3, 4, 5, 6, 7, 8, 9])]
        )]);
        let err = res.expect_err("9-byte array should error");
        assert!(err.to_string().contains("8 bytes"));
    }

    #[test]
    fn multi_byte_accepts_flags_after_array() {
        let (disc, pol) = extract(parse_quote!(
            #[instruction(discriminator = [0xde, 0xad, 0xbe, 0xef], unsafe_memory, ctx_args = 1)]
        ));
        assert_eq!(disc, vec![0xde, 0xad, 0xbe, 0xef]);
        assert!(pol.unsafe_memory);
        assert_eq!(pol.ctx_args, 1);
    }

    #[test]
    fn ctx_args_is_threaded_from_attribute() {
        let (_, pol) = extract(parse_quote!(#[instruction(1, ctx_args = 2)]));
        assert_eq!(pol.ctx_args, 2);
    }

    #[test]
    fn ctx_args_coexists_with_other_flags() {
        let (_, pol) = extract(parse_quote!(
            #[instruction(3, unsafe_memory, ctx_args = 1, skip_token_checks, allow_arbitrary_cpi)]
        ));
        assert!(pol.unsafe_memory);
        assert!(pol.skip_token_checks);
        assert!(pol.allow_arbitrary_cpi);
        assert_eq!(pol.ctx_args, 1);
    }

    #[test]
    fn arbitrary_cpi_flag_accepts_name_value_form() {
        let (_, pol) = extract(parse_quote!(
            #[instruction(7, allow_arbitrary_cpi = true)]
        ));
        assert!(pol.allow_arbitrary_cpi);

        let (_, pol) = extract(parse_quote!(
            #[instruction(8, allow_arbitrary_cpi = false)]
        ));
        assert!(!pol.allow_arbitrary_cpi);
    }

    #[test]
    fn ctx_args_rejects_non_integer_literal() {
        let result =
            extract_instruction_attribute(&[parse_quote!(#[instruction(0, ctx_args = "two")])]);
        let err = result.expect_err("should reject string literal");
        let msg = err.to_string();
        assert!(
            msg.contains("integer literal"),
            "unexpected error message: {msg}",
        );
    }

    #[test]
    fn ctx_args_rejects_u8_overflow() {
        let result =
            extract_instruction_attribute(&[parse_quote!(#[instruction(0, ctx_args = 256)])]);
        let err = result.expect_err("should reject 256");
        let msg = err.to_string();
        assert!(msg.contains("u8"), "unexpected error message: {msg}");
    }

    #[test]
    fn unknown_flag_lists_ctx_args_in_suggestion() {
        let result =
            extract_instruction_attribute(&[parse_quote!(#[instruction(0, unknown_flag)])]);
        let err = result.expect_err("should reject unknown flag");
        let msg = err.to_string();
        assert!(
            msg.contains("ctx_args"),
            "diagnostic must mention ctx_args: {msg}",
        );
    }

    // Parse a handler function body end-to-end through `prepare_handler`
    // to verify the combined ctx_args + typed context validation path.
    fn run_prepare(mut function: syn::ItemFn) -> Result<Handler> {
        prepare_handler(&mut function, false).map(|o| o.expect("handler discovered"))
    }

    #[test]
    fn error_translation_is_scoped_to_decode_and_bind() {
        let handler = run_prepare(parse_quote! {
            #[instruction(7, decode_error = wire::decode, bind_error = wire::accounts)]
            fn send(ctx: Ctx<Pay>, amount: u64) -> ProgramResult { Ok(()) }
        })
        .unwrap();
        let body = handler_invocation(&handler).to_string().replace(' ', "");
        assert!(body.contains(".read_for_bind::<true>(&mut__hopper_decoder).map_err(wire::decode)"));
        assert!(body.contains("wire::accounts(error,__hopper_error_accounts,data.get("));
        assert!(
            !body.contains("into_arg()).map_err"),
            "handler and CPI errors pass through"
        );

        for function in [
            parse_quote! { #[instruction(2, bind_error = f)] fn bad(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) } },
            parse_quote! { #[instruction(2, decode_error = f)] fn bad(ctx: Ctx<Pay>) -> ProgramResult { Ok(()) } },
            parse_quote! { #[instruction(2, bind_error = a, bind_error = b)] fn bad(ctx: Ctx<Pay>) -> ProgramResult { Ok(()) } },
        ] {
            assert!(run_prepare(function).is_err());
        }
    }

    #[test]
    fn a_custom_parser_requires_one_final_wire_argument() {
        for function in [
            parse_quote! { #[instruction(2, parse_tail = wire)] fn bad(ctx: Ctx<Pay>) -> ProgramResult { Ok(()) } },
            parse_quote! { #[instruction(2, parse_tail = a, parse_tail = b)] fn bad(ctx: Ctx<Pay>, value: Input) -> ProgramResult { Ok(()) } },
            parse_quote! { #[instruction(2, parse_tail = 3)] fn bad(ctx: Ctx<Pay>, value: Input) -> ProgramResult { Ok(()) } },
            parse_quote! { #[instruction(2, parse_tail = wire)] fn bad(ctx: Ctx<Pay>, first: &[u8], second: Input) -> ProgramResult { Ok(()) } },
        ] {
            assert!(run_prepare(function).is_err());
        }
    }

    #[test]
    fn ctx_args_without_typed_context_errors_clearly() {
        let f: syn::ItemFn = parse_quote! {
            #[instruction(0, ctx_args = 1)]
            fn handler(ctx: &mut Context<'_>, amount: u64) -> ProgramResult { Ok(()) }
        };
        let err = run_prepare(f).expect_err("should reject raw context + ctx_args");
        let msg = err.to_string();
        assert!(msg.contains("typed"), "want 'typed' in error: {msg}");
    }

    #[test]
    fn ctx_args_exceeding_arity_errors_clearly() {
        let f: syn::ItemFn = parse_quote! {
            #[instruction(0, ctx_args = 3)]
            fn handler(ctx: Context<Swap>, amount: u64) -> ProgramResult { Ok(()) }
        };
        let err = run_prepare(f).expect_err("should reject ctx_args > arity");
        let msg = err.to_string();
        assert!(msg.contains("exceeds"), "want 'exceeds' in error: {msg}");
    }

    #[test]
    fn ctx_args_valid_typed_context_builds() {
        let f: syn::ItemFn = parse_quote! {
            #[instruction(0, ctx_args = 2)]
            fn handler(ctx: Context<Swap>, amount: u64, nonce: u8) -> ProgramResult { Ok(()) }
        };
        let h = run_prepare(f).expect("should accept typed context + matching ctx_args");
        assert_eq!(h.instruction_policy.ctx_args, 2);
        assert!(matches!(h.binding, ContextBinding::Typed { .. }));
        assert_eq!(h.arg_types.len(), 2);
    }

    #[test]
    fn handler_invocation_threads_ctx_args_to_bind_with_args() {
        let h = Handler {
            returns: None,
            discriminator: vec![0u8],
            fn_name: format_ident!("swap"),
            binding: ContextBinding::Typed {
                spec: parse_quote!(Swap),
            },
            arg_names: vec!["amount".into(), "nonce".into(), "flag".into()],
            arg_types: vec![
                parse_quote!(u64),
                parse_quote!(u8),
                parse_quote!(::core::primitive::bool),
            ],
            receipt: false,
            remaining_accounts_max: None,
            instruction_policy: InstructionPolicyArgs {
                ctx_args: 2,
                ctx_args_given: true,
                ..Default::default()
            },
        };
        let raw = handler_invocation(&h).to_string();
        // Normalize whitespace. `quote`'s pretty-printer inserts spaces
        // between every token, so raw `.contains` against a readable
        // snippet is brittle. We collapse runs of whitespace and drop
        // space around grouping punctuation before substring-matching
        // the semantic shape.
        let out: String = raw
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .replace(" (", "(")
            .replace("( ", "(")
            .replace(" )", ")")
            .replace(") ", ")")
            .replace(" ,", ",")
            .replace(", ", ",")
            .replace(" ::", "::")
            .replace(":: ", "::");

        // The context's binder is called as this helper's own copy of it.
        let flat: String = out.split_whitespace().collect();
        assert!(
            flat.contains("Swap::__hopper_bind_sited::<1>(ctx,__hopper_arg_0,__hopper_arg_1)?"),
            "missing the binder call with its arguments: {out}",
        );
        assert!(out.contains("swap("), "handler name should appear: {out}");
        assert!(
            out.contains("__hopper_arg_2"),
            "third arg should reach handler: {out}",
        );
        // Extra belt-and-suspenders: a bind without the arguments MUST NOT
        // appear here. that would silently bypass the args-aware
        // validation path.
        assert!(
            !flat.contains("Swap::bind(ctx)")
                && !flat.contains("Swap::__hopper_bind_sited::<1>(ctx)"),
            "a bind without arguments should not appear alongside ctx_args: {out}",
        );
    }

    #[test]
    fn handler_invocation_without_ctx_args_preserves_legacy_bind() {
        let h = Handler {
            returns: None,
            discriminator: vec![0u8],
            fn_name: format_ident!("deposit"),
            binding: ContextBinding::Typed {
                spec: parse_quote!(Deposit),
            },
            arg_names: vec!["amount".into()],
            arg_types: vec![parse_quote!(u64)],
            receipt: false,
            remaining_accounts_max: None,
            instruction_policy: InstructionPolicyArgs::default(),
        };
        let raw = handler_invocation(&h).to_string();
        let out: String = raw
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .replace(" (", "(")
            .replace("( ", "(")
            .replace(" )", ")")
            .replace(") ", ")")
            .replace(" ,", ",")
            .replace(" ::", "::")
            .replace(":: ", "::");

        // Nothing says how many arguments the context takes, so it is
        // handed all of them and keeps the ones it declared.
        let flat: String = out.split_whitespace().collect();
        assert!(
            flat.contains("Deposit::__hopper_bind_from::<_,1>(ctx,(__hopper_arg_0.as_arg(),))?"),
            "the context works the count out: {out}",
        );
        assert!(
            !flat.contains("bind_with_args") && !flat.contains("__hopper_bind_sited"),
            "{out}",
        );

        // `ctx_args = 0` written out is the handler saying none of them.
        let stated = Handler {
            instruction_policy: InstructionPolicyArgs {
                ctx_args_given: true,
                ..InstructionPolicyArgs::default()
            },
            ..h
        };
        let out = handler_invocation(&stated).to_string();
        let flat: String = out.split_whitespace().collect();
        assert!(
            flat.contains("Deposit::__hopper_bind_sited::<1>(ctx)?"),
            "{out}"
        );
        assert!(!out.contains("__hopper_bind_from"), "{out}");
    }

    #[test]
    fn handler_invocation_raw_ctx_never_calls_bind() {
        let h = Handler {
            returns: None,
            discriminator: vec![0u8],
            fn_name: format_ident!("raw"),
            binding: ContextBinding::Raw,
            arg_names: vec![],
            arg_types: vec![],
            receipt: false,
            remaining_accounts_max: None,
            instruction_policy: InstructionPolicyArgs::default(),
        };
        let out = handler_invocation(&h).to_string();
        assert!(
            !out.contains("bind"),
            "raw ctx handler must not reference any bind*: {out}",
        );
        assert!(
            out.contains("raw (ctx)"),
            "raw ctx dispatch expected: {out}"
        );
    }

    /// Token-per-space normalization so structural assertions are stable
    /// against `quote`'s pretty-printer spacing.
    fn tokens(ts: TokenStream) -> String {
        ts.to_string()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// touch-map regression (failed-instruction emission regression fix): an args-less TYPED handler emits
    /// the self-describing touch-map finish call on the **Ok path only**.
    /// The generated shape runs `handler(Spec::bind(ctx)?)?` first, so any
    /// `Err` short-circuits via `?` BEFORE the const-guarded
    /// `finish_with_touch_map()`, a failed instruction emits nothing.
    /// The guard is `if Spec::EMIT_TOUCH_MAP { ... }`, a `const` the
    /// compiler dead-code-eliminates when the context did not opt in.
    #[test]
    fn handler_invocation_argless_typed_emits_ok_only_touch_map() {
        let h = Handler {
            returns: None,
            discriminator: vec![0u8],
            fn_name: format_ident!("report"),
            binding: ContextBinding::Typed {
                spec: parse_quote!(Report),
            },
            arg_names: vec![],
            arg_types: vec![],
            receipt: false,
            remaining_accounts_max: None,
            instruction_policy: InstructionPolicyArgs::default(),
        };
        let out = tokens(handler_invocation(&h));
        // One substring pins the whole ordering: the handler's `?`
        // (Err short-circuit) precedes the const-guarded finish, which
        // precedes the final `Ok(())`.
        assert!(
            out.contains(
                "? ; if Report :: CLOSES_HELD { Report :: close_held (ctx) ? ; } \
                 if Report :: EMIT_TOUCH_MAP { ctx . finish_with_touch_map () ; } \
                 :: core :: result :: Result :: Ok (())"
            ),
            "args-less typed handler must emit the Ok-only, const-guarded touch map: {out}",
        );
    }

    /// The same Ok-only shape for the args + `bind_with_args` form (the
    /// typed-context sugar with `ctx_args`): the finish call still lands
    /// after `handler(...)?`, guarded by the const, before `Ok(())`.
    #[test]
    fn handler_invocation_with_args_emits_ok_only_touch_map() {
        let h = Handler {
            returns: None,
            discriminator: vec![0u8],
            fn_name: format_ident!("swap"),
            binding: ContextBinding::Typed {
                spec: parse_quote!(Swap),
            },
            arg_names: vec!["amount".into(), "nonce".into()],
            arg_types: vec![parse_quote!(u64), parse_quote!(u8)],
            receipt: false,
            remaining_accounts_max: None,
            instruction_policy: InstructionPolicyArgs {
                ctx_args: 2,
                ctx_args_given: true,
                ..Default::default()
            },
        };
        let out = tokens(handler_invocation(&h));
        assert!(
            out.contains(
                ") ? ; if Swap :: CLOSES_HELD { Swap :: close_held (ctx) ? ; } \
                 if Swap :: EMIT_TOUCH_MAP { ctx . finish_with_touch_map () ; } \
                 :: core :: result :: Result :: Ok (())"
            ),
            "with-args typed handler must emit the Ok-only, const-guarded touch map: {out}",
        );
    }

    /// A RAW `&mut Context<'_>` handler has no typed context spec to name,
    /// so it can consult no `EMIT_TOUCH_MAP` const and must emit no touch
    /// map; this form simply never self-describes. Its codegen also stays
    /// byte-for-byte the prior tail expression.
    #[test]
    fn handler_invocation_raw_never_emits_touch_map() {
        let argless = Handler {
            returns: None,
            discriminator: vec![0u8],
            fn_name: format_ident!("raw0"),
            binding: ContextBinding::Raw,
            arg_names: vec![],
            arg_types: vec![],
            receipt: false,
            remaining_accounts_max: None,
            instruction_policy: InstructionPolicyArgs::default(),
        };
        let with_args = Handler {
            returns: None,
            discriminator: vec![0u8],
            fn_name: format_ident!("raw1"),
            binding: ContextBinding::Raw,
            arg_names: vec!["amount".into()],
            arg_types: vec![parse_quote!(u64)],
            receipt: false,
            remaining_accounts_max: None,
            instruction_policy: InstructionPolicyArgs::default(),
        };
        for h in [argless, with_args] {
            let out = handler_invocation(&h).to_string();
            assert!(
                !out.contains("EMIT_TOUCH_MAP"),
                "raw ctx handler must not consult a touch-map const: {out}",
            );
            assert!(
                !out.contains("finish_with_touch_map"),
                "raw ctx handler must not emit a touch map: {out}",
            );
        }
    }
}

// ─────────────────────────────────────────────────────────────────────
// Macro-expansion tests for the fn-pointer-table dispatch fast path
// (`profile = "tiny"` + contiguous single-byte discriminators 0..=N-1).
// These drive `expand` end-to-end with real module token streams and
// substring-match the normalized output, so a regression in the
// eligibility predicate (table emitted for a gappy range, or the match
// silently replaced outside tiny) fails here before any consumer crate
// builds.
// ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod dispatch_table_tests {
    use super::*;

    /// Expand `#[hopper_program(#attr)] mod ...` and normalize the
    /// token-stream string the same way the ctx_args tests do, so
    /// substring assertions are stable against `quote`'s spacing.
    fn expand_normalized(attr: TokenStream, module: TokenStream) -> String {
        let raw = expand(attr, module)
            .expect("program expansion should succeed")
            .to_string();
        raw.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .replace(" (", "(")
            .replace("( ", "(")
            .replace(" )", ")")
            .replace(") ", ")")
            .replace(" [", "[")
            .replace("[ ", "[")
            .replace(" ]", "]")
            .replace("] ", "]")
            .replace(" ,", ",")
            .replace(", ", ",")
            .replace(" ::", "::")
            .replace(":: ", "::")
            .replace(" .", ".")
            .replace(". ", ".")
    }

    /// A handler folds into the dispatch helper that calls it, with LTO or
    /// without. The author's own inline attribute is kept as written.
    #[test]
    fn a_handler_is_marked_inline_unless_its_author_said_otherwise() {
        fn compact(out: &str) -> String {
            out.chars().filter(|c| !c.is_whitespace()).collect()
        }
        for profile in [quote!(), quote!(profile = "tiny")] {
            let out = compact(&expand_normalized(
                profile,
                quote! {
                    mod vault {
                        #[instruction(0)]
                        pub fn deposit(ctx: Ctx<Deposit>) -> ProgramResult { Ok(()) }
                        #[instruction(1)]
                        #[inline(never)]
                        pub fn sweep(ctx: Ctx<Sweep>) -> ProgramResult { Ok(()) }
                        #[instruction(2)]
                        #[inline(always)]
                        pub fn tick(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                        fn helper() {}
                    }
                },
            ));
            assert!(out.contains("#[inline]pubfndeposit("), "{out}");
            assert!(out.contains("#[inline(never)]pubfnsweep("), "{out}");
            assert!(!out.contains("#[inline]pubfnsweep("), "{out}");
            assert!(out.contains("#[inline(always)]pubfntick("), "{out}");
            // A function that is no handler is left alone.
            assert!(out.contains("fnhelper(){}"), "{out}");
            assert!(!out.contains("#[inline]fnhelper"), "{out}");
        }
    }

    /// Every dispatch helper binds through its own copy of the context's
    /// bind, numbered from one. Two handlers that share a context therefore
    /// name two functions, and each has the one caller that lets the
    /// compiler fold it in.
    #[test]
    fn each_handler_asks_for_its_own_copy_of_the_bind() {
        fn compact(out: &str) -> String {
            out.chars().filter(|c| !c.is_whitespace()).collect()
        }
        for (profile, tiny) in [(quote!(), false), (quote!(profile = "tiny"), true)] {
            let out = compact(&expand_normalized(
                profile,
                quote! {
                    mod tally {
                        #[instruction(0)]
                        pub fn mark(ctx: Ctx<Mark>, value: u64) -> ProgramResult { Ok(()) }
                        #[instruction(1)]
                        pub fn trim(ctx: Ctx<Mark>) -> ProgramResult { Ok(()) }
                        #[instruction(2, ctx_args = 1)]
                        pub fn reserve(ctx: Ctx<Reserve>, room: u16) -> ProgramResult { Ok(()) }
                        #[instruction(3)]
                        pub fn raw(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                    }
                },
            ));
            // No handler here names its context, so each site also carries
            // bit 30: holds a drop gives back.
            let site = |n: u32| {
                let n = n | (1 << 30);
                if tiny {
                    format!("{{{n}|__HOPPER_CREATE_MODE}}")
                } else {
                    n.to_string()
                }
            };
            if tiny {
                assert_eq!(out.matches("<Mark>::__HOPPER_HELD_CREATES").count(), 1);
                assert_eq!(out.matches("<Reserve>::__HOPPER_HELD_CREATES").count(), 1);
            }
            // `mark` leaves the count of context arguments to the context.
            assert!(
                out.contains(&format!("Mark::__hopper_bind_from::<_,{}>(ctx,", site(1))),
                "{out}"
            );
            assert!(
                out.contains(&format!("Mark::__hopper_bind_sited::<{}>(ctx)?", site(2))),
                "{out}"
            );
            assert!(
                out.contains(&format!(
                    "Reserve::__hopper_bind_sited::<{}>(ctx,__hopper_arg_0)?",
                    site(3)
                )),
                "{out}"
            );
            // No helper goes through the copy every other caller shares.
            assert!(!out.contains("::bind(ctx)"), "{out}");
            assert!(!out.contains("::bind_with_args("), "{out}");
            assert!(
                !out.contains("::<_,0>(") && !out.contains("sited::<0>("),
                "{out}"
            );
        }
    }

    /// `shared_bind` sends a handler to copy 0, the one every other caller
    /// of the context's bind uses, so handlers that say it share one.
    #[test]
    fn a_handler_can_share_one_copy_of_the_bind() {
        fn compact(out: &str) -> String {
            out.chars().filter(|c| !c.is_whitespace()).collect()
        }
        let out = compact(&expand_normalized(
            quote!(),
            quote! {
                mod tally {
                    #[instruction(0)]
                    pub fn mark(ctx: Ctx<Mark>) -> ProgramResult { Ok(()) }
                    #[instruction(1, shared_bind)]
                    pub fn pause(ctx: Ctx<Admin>) -> ProgramResult { Ok(()) }
                    #[instruction(2, shared_bind = true)]
                    pub fn rename(ctx: Ctx<Admin>, name: u64) -> ProgramResult { Ok(()) }
                    #[instruction(3, shared_bind = false)]
                    pub fn trim(ctx: Ctx<Mark>) -> ProgramResult { Ok(()) }
                }
            },
        ));
        // Bit 30 rides along on the two sites that are not 0, because no
        // handler here names its context.
        assert!(
            out.contains("Mark::__hopper_bind_sited::<1073741825>(ctx)?"),
            "{out}"
        );
        assert!(
            out.contains("Admin::__hopper_bind_sited::<0>(ctx)?"),
            "{out}"
        );
        assert!(
            out.contains("Admin::__hopper_bind_from::<_,0>(ctx,"),
            "{out}"
        );
        assert!(
            out.contains("Mark::__hopper_bind_sited::<1073741828>(ctx)?"),
            "{out}"
        );

        // A handler without a typed context has no checks to share.
        let error = crate::program::expand(
            quote!(),
            quote! {
                mod tally {
                    #[instruction(0, shared_bind)]
                    pub fn raw(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                }
            },
        )
        .expect_err("a raw handler cannot share a bind")
        .to_string();
        assert!(
            error.contains("`shared_bind` is about the checks"),
            "{error}"
        );
    }

    #[test]
    fn a_handler_that_releases_a_hold_asks_for_holds_a_drop_gives_back() {
        let out = expand_normalized(
            quote!(profile = "tiny"),
            quote! {
                mod till {
                    #[instruction(0)]
                    fn ring(ctx: Ctx<Ring>) -> ProgramResult {
                        ctx.accounts.drawer.rung = 1;
                        Ok(())
                    }
                    #[instruction(1)]
                    fn pay_in(ctx: Ctx<PayIn>) -> ProgramResult {
                        pay(ctx.accounts.drawer.release())
                    }
                    #[instruction(2)]
                    fn widen(ctx: Ctx<Widen>) -> ProgramResult {
                        ctx.accounts.drawer.resize(96)
                    }
                    #[instruction(3)]
                    fn widen_paid(ctx: Ctx<WidenPaid>) -> ProgramResult {
                        ctx.accounts.drawer.resize_paid_by(96, ctx.accounts.clerk)
                    }
                    #[instruction(4)]
                    fn open(_ctx: Ctx<Open>) -> ProgramResult {
                        Ok(())
                    }
                }
            },
        );
        let compact: String = out.chars().filter(|c| !c.is_whitespace()).collect();
        // So does a handler that never names its context.
        assert!(
            compact.contains("Open::__hopper_bind_sited::<{1073741829|__HOPPER_CREATE_MODE}>(ctx)"),
            "{compact}"
        );
        // A handler that resizes carries bit 30 as well.
        assert!(
            compact
                .contains("Widen::__hopper_bind_sited::<{1073741827|__HOPPER_CREATE_MODE}>(ctx)"),
            "{compact}"
        );
        assert!(
            compact.contains(
                "WidenPaid::__hopper_bind_sited::<{1073741828|__HOPPER_CREATE_MODE}>(ctx)"
            ),
            "{compact}"
        );
        // The second handler's site carries bit 30.
        assert!(
            compact.contains("Ring::__hopper_bind_sited::<{1|__HOPPER_CREATE_MODE}>(ctx)"),
            "{compact}"
        );
        assert!(
            compact
                .contains("PayIn::__hopper_bind_sited::<{1073741826|__HOPPER_CREATE_MODE}>(ctx)"),
            "{compact}"
        );
        // The entrypoint's own copy of each helper also says that it runs
        // one handler and returns. Whether a hold is then scoped is the
        // bind's to decide from both bits.
        let scope = "|::hopper::hopper_runtime::system::SCOPED_HOLDS_SITE}>(ctx)";
        assert!(
            compact.contains(&format!(
                "Ring::__hopper_bind_sited::<{{1|__HOPPER_CREATE_MODE{scope}"
            )),
            "{compact}"
        );
        assert!(
            compact.contains(&format!(
                "PayIn::__hopper_bind_sited::<{{1073741826|__HOPPER_CREATE_MODE{scope}"
            )),
            "{compact}"
        );
        assert!(
            compact.contains("match__hopper_entry_ring(&mutctx,data)"),
            "{compact}"
        );
    }

    #[test]
    fn a_scalar_that_may_be_absent_folds_like_a_scalar() {
        let small = |types: &[Type]| is_scalar_leaf_args(types);
        let one = |ty: Type| small(&[ty]);
        assert!(small(&[]));
        assert!(one(syn::parse_quote!(u64)));
        assert!(one(syn::parse_quote!(Option<u64>)));
        assert!(one(syn::parse_quote!(core::option::Option<bool>)));
        assert!(small(&[
            syn::parse_quote!(u8),
            syn::parse_quote!(Option<i64>)
        ]));
        // Not scalars: an address, text, a nested option, a qualified path.
        assert!(!one(syn::parse_quote!(Address)));
        assert!(!one(syn::parse_quote!(Option<Address>)));
        assert!(!one(syn::parse_quote!(Option<Option<u64>>)));
        assert!(!one(syn::parse_quote!(Option<&str>)));
        assert!(!one(syn::parse_quote!(&str)));
        assert!(!one(syn::parse_quote!(<T as Shape>::Unit)));
        // Two at most.
        assert!(!small(&[
            syn::parse_quote!(u8),
            syn::parse_quote!(u8),
            syn::parse_quote!(u8)
        ]));
    }

    #[test]
    fn only_a_unit_success_can_share_a_creation_frame() {
        let out = expand_normalized(
            quote!(profile = "tiny"),
            quote! {
                mod registry {
                    #[instruction(0)]
                    fn register(ctx: Ctx<Register>) -> ProgramResult { Ok(()) }
                    #[instruction(1)]
                    fn adjust(ctx: Ctx<Adjust>) -> ProgramResult { update(ctx)?; Ok(()) }
                    #[instruction(2)]
                    fn deposit(ctx: Ctx<Deposit>, amount: u64) -> ProgramResult { Ok(()) }
                    #[instruction(3)]
                    #[inline(never)]
                    fn create(ctx: Ctx<Create>) -> ProgramResult { Ok(()) }
                }
            },
        );
        let compact: String = out.chars().filter(|c| !c.is_whitespace()).collect();
        assert!(compact.contains("true&&<Register>::__HOPPER_PLAIN_CREATE"));
        assert!(compact.contains("false&&<Adjust>::__HOPPER_PLAIN_CREATE"));
        assert!(!compact.contains("<Create>::__HOPPER_PLAIN_CREATE"));
        assert!(compact.contains("__hopper_from_frame_deposit"));
        assert!(compact.contains("<Deposit>::__HOPPER_SINGLE_CREATE"));
        assert!(compact.contains("register(Register::__hopper_bind_sited"));
    }

    #[test]
    fn tiny_profile_emits_the_count_exact_entrypoint() {
        // Token-level comparison: strip every space so the check does not
        // depend on how the token stream is printed.
        fn compact(out: &str) -> String {
            out.chars().filter(|c| !c.is_whitespace()).collect()
        }
        // A typed handler contributes its context's `ACCOUNT_ROOM`, a raw
        // handler the transaction maximum (or `max_accounts`), and a handler
        // with a declared remaining-account ceiling adds it to the bound.
        let out = compact(&expand_normalized(
            quote!(profile = "tiny"),
            quote! {
                mod vault {
                    #[instruction(0)]
                    fn typed(ctx: Ctx<Deposit>) -> ProgramResult { Ok(()) }
                    #[instruction(1)]
                    fn raw(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                    #[instruction(2)]
                    #[remaining_accounts(max = 4)]
                    fn extras(ctx: Ctx<Sweep>) -> ProgramResult { Ok(()) }
                }
            },
        ));
        assert!(
            out.contains("hopper_exact_entrypoint!{"),
            "tiny profile must use the count-exact entrypoint: {out}"
        );
        assert!(
            out.contains("(0u8,<Deposit>::REQUIRED_ACCOUNT_COUNT,<Deposit>::ACCOUNT_ROOM,vault::__hopper_exact_typed;<Deposit>::__HOPPER_OWNER_WORDS)"),
            "typed arm carries the context bound: {out}"
        );
        assert!(
            out.contains(
                "(1u8,0usize,::hopper::__runtime::MAX_TX_ACCOUNTS,vault::__hopper_exact_raw)"
            ),
            "raw arm keeps the transaction maximum: {out}"
        );
        assert!(
            out.contains("(2u8,<Sweep>::REQUIRED_ACCOUNT_COUNT,<Sweep>::ACCOUNT_ROOM+(4),vault::__hopper_exact_extras)"),
            "declared remaining accounts widen the bound: {out}"
        );
        assert!(
            !out.contains("fast_entrypoint!"),
            "the scanning entrypoint must not also be emitted: {out}"
        );

        // `max_accounts` bounds only the raw arm on this path.
        let out = compact(&expand_normalized(
            quote!(profile = "tiny", max_accounts = 7),
            quote! {
                mod vault {
                    #[instruction(0)]
                    fn raw(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                }
            },
        ));
        assert!(
            out.contains("(0u8,0usize,7usize,vault::__hopper_exact_raw)"),
            "raw arm takes max_accounts: {out}"
        );

        // The other profiles keep the scanning entrypoint and the bridge.
        let out = compact(&expand_normalized(
            quote!(),
            quote! {
                mod vault {
                    #[instruction(0)]
                    fn typed(ctx: Ctx<Deposit>) -> ProgramResult { Ok(()) }
                }
            },
        ));
        assert!(out.contains("fast_entrypoint!"), "{out}");
        assert!(!out.contains("hopper_exact_entrypoint!"), "{out}");
    }

    #[test]
    fn split_scanning_is_an_explicit_full_account_entry_choice() {
        let program = quote! {
            mod example {
                #[instruction(1)]
                fn ping(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
            }
        };
        assert!(
            expand_normalized(quote!(split_account_scan = true), program.clone())
                .contains("__hopper_split_entrypoint")
        );
        assert!(expand_normalized(quote!(), program).contains("fast_entrypoint"));
        assert!(parse_program_policy(quote!(profile = "tiny", split_account_scan = true)).is_err());
        assert!(parse_program_policy(quote!(unknown_discriminator_error = 4294967296)).is_err());
        assert!(parse_program_policy(quote!(
            unknown_discriminator_error = 3,
            unknown_discriminator_error = 4
        ))
        .is_err());
    }

    #[test]
    fn contiguous_tiny_emits_fn_pointer_table() {
        // 8 arms: exactly the MIN_TABLE_DISPATCH_ARMS threshold, where the
        // indirect-call setup starts beating the compare ladder.
        let out = expand_normalized(
            quote!(profile = "tiny", entrypoint = false),
            quote! {
                mod vault {
                    #[instruction(0)]
                    fn i0(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                    #[instruction(1)]
                    fn i1(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                    #[instruction(2)]
                    fn i2(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                    #[instruction(3)]
                    fn i3(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                    #[instruction(4)]
                    fn i4(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                    #[instruction(5)]
                    fn i5(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                    #[instruction(6)]
                    fn i6(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                    #[instruction(7)]
                    fn i7(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                }
            },
        );
        assert!(
            out.contains("static __HOPPER_DISPATCH_TABLE"),
            "contiguous tiny should emit the dispatch table: {out}",
        );
        assert!(
            !out.contains("match data[0"),
            "contiguous tiny must not fall back to the match ladder: {out}",
        );
        // Bounds check + empty-data check preserve error semantics.
        assert!(
            out.contains("if data.is_empty()"),
            "empty-data guard must survive: {out}",
        );
        assert!(
            out.contains("if __hopper_disc >= 8usize"),
            "unknown-discriminator bounds check must gate the table: {out}",
        );
        assert!(
            out.contains("__HOPPER_DISPATCH_TABLE[__hopper_disc](ctx,data)"),
            "indirect call through the table expected: {out}",
        );
    }

    #[test]
    fn table_entries_are_ordered_by_discriminator_not_declaration() {
        // `beta` is declared first but carries discriminator 1;
        // `alpha` carries 0. Slot i of the table must be disc i.
        let out = expand_normalized(
            quote!(profile = "tiny", entrypoint = false),
            quote! {
                mod vault {
                    #[instruction(1)]
                    fn beta(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                    #[instruction(0)]
                    fn alpha(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                    #[instruction(2)]
                    fn f2(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                    #[instruction(3)]
                    fn f3(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                    #[instruction(4)]
                    fn f4(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                    #[instruction(5)]
                    fn f5(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                    #[instruction(6)]
                    fn f6(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                    #[instruction(7)]
                    fn f7(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                }
            },
        );
        assert!(
            out.contains("[__hopper_dispatch_alpha,__hopper_dispatch_beta,"),
            "table slots must follow discriminator order: {out}",
        );
    }

    #[test]
    fn small_dispatch_tiny_keeps_match_below_threshold() {
        // Below MIN_TABLE_DISPATCH_ARMS the compare ladder is cheaper than
        // the callx setup (CU-path audit 2026-07-07: predicted +8..13 CU
        // regression for tiny N), so small programs keep the match.
        let out = expand_normalized(
            quote!(profile = "tiny", entrypoint = false),
            quote! {
                mod vault {
                    #[instruction(0)]
                    fn only(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                }
            },
        );
        assert!(
            !out.contains("static __HOPPER_DISPATCH_TABLE"),
            "N=1 must not pay the fn-pointer table: {out}",
        );
    }

    #[test]
    fn non_contiguous_tiny_falls_back_to_match() {
        let out = expand_normalized(
            quote!(profile = "tiny", entrypoint = false),
            quote! {
                mod vault {
                    #[instruction(0)]
                    fn initialize(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                    #[instruction(2)]
                    fn withdraw(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                }
            },
        );
        assert!(
            !out.contains("__HOPPER_DISPATCH_TABLE"),
            "gappy discriminators must not get a table: {out}",
        );
        assert!(
            out.contains("match data[0]"),
            "gappy tiny keeps the match dispatch: {out}",
        );
    }

    #[test]
    fn tiny_range_not_starting_at_zero_falls_back_to_match() {
        let out = expand_normalized(
            quote!(profile = "tiny", entrypoint = false),
            quote! {
                mod vault {
                    #[instruction(1)]
                    fn first(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                    #[instruction(2)]
                    fn second(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                }
            },
        );
        assert!(
            !out.contains("__HOPPER_DISPATCH_TABLE"),
            "range 1..=2 does not start at 0 and must not get a table: {out}",
        );
        assert!(
            out.contains("match data[0]"),
            "offset tiny range keeps the match dispatch: {out}",
        );
    }

    #[test]
    fn contiguous_non_tiny_profile_keeps_match() {
        for attr in [
            quote!(entrypoint = false),
            quote!(profile = "strict", entrypoint = false),
            quote!(profile = "audit", entrypoint = false),
            quote!(profile = "raw", entrypoint = false),
        ] {
            let out = expand_normalized(
                attr,
                quote! {
                    mod vault {
                        #[instruction(0)]
                        fn initialize(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                        #[instruction(1)]
                        fn deposit(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                    }
                },
            );
            assert!(
                !out.contains("__HOPPER_DISPATCH_TABLE"),
                "only profile = \"tiny\" opts into the table: {out}",
            );
            assert!(
                out.contains("match data[0]"),
                "non-tiny single-byte keeps the match dispatch: {out}",
            );
        }
    }

    #[test]
    fn multi_byte_non_tiny_keeps_prefix_chain() {
        // Multi-byte discriminators are rejected under tiny, so the
        // table interplay only needs checking on the default profile:
        // the starts_with chain must be untouched.
        let out = expand_normalized(
            quote!(entrypoint = false),
            quote! {
                mod vault {
                    #[instruction(discriminator = [0x1a, 0xf4])]
                    fn ported(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                    #[instruction(5)]
                    fn native(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                }
            },
        );
        assert!(
            !out.contains("__HOPPER_DISPATCH_TABLE"),
            "multi-byte programs never get the table: {out}",
        );
        assert!(
            out.contains("data.starts_with"),
            "multi-byte keeps the prefix chain: {out}",
        );
    }

    #[test]
    fn table_dispatch_preserves_argument_decoding_helpers() {
        // The table stores the same `__hopper_dispatch_*` helpers the
        // match arms call, so arg decoding stays inside the helpers.
        let out = expand_normalized(
            quote!(profile = "tiny", entrypoint = false),
            quote! {
                mod vault {
                    #[instruction(0)]
                    fn initialize(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                    #[instruction(1)]
                    fn deposit(ctx: &mut Context<'_>, amount: u64) -> ProgramResult { Ok(()) }
                }
            },
        );
        assert!(
            out.contains("fn __hopper_dispatch_deposit"),
            "helper fns must still be emitted: {out}",
        );
        assert!(
            out.contains("DecodeInstructionArg"),
            "arg decoding must still run inside the helper: {out}",
        );
    }

    // ── Self-CPI event sink (`event_cpi`) dispatch integration ─────────

    /// A program with typed handlers arms the const-guarded event sink:
    /// the `__HOPPER_EVENT_CPI_ENABLED` OR over its context specs, the
    /// sink helper delegating to the runtime's authenticated
    /// `handle_event_sink`, and a `0xE0` match arm ahead of the
    /// fallthrough. The user arms are untouched.
    #[test]
    fn typed_handler_program_arms_the_event_sink_in_the_match_form() {
        let out = expand_normalized(
            quote!(entrypoint = false),
            quote! {
                mod vault {
                    #[instruction(0)]
                    fn init(ctx: Context<Init>) -> ProgramResult { Ok(()) }
                    #[instruction(1)]
                    fn poke(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                }
            },
        );
        assert!(
            out.contains("pub const __HOPPER_EVENT_CPI_ENABLED : bool = false || Init::EVENT_CPI"),
            "the enable const must OR the typed specs' EVENT_CPI: {out}",
        );
        assert!(
            out.contains("fn __hopper_dispatch_event_sink"),
            "the sink helper must be emitted: {out}",
        );
        assert!(
            out.contains("0xE0u8 => __hopper_dispatch_event_sink(ctx,data)"),
            "the match form must gain the marker arm: {out}",
        );
        assert!(
            out.contains("cpi_event::handle_event_sink(ctx,data)"),
            "the sink must delegate to the runtime's authenticated handler: {out}",
        );
        assert!(
            out.contains("if ! __HOPPER_EVENT_CPI_ENABLED"),
            "the sink must be const-guarded so non-participating programs fold it away: {out}",
        );
    }

    /// A program whose handlers are all raw `&mut Context<'_>` has no
    /// typed spec to consult: NOTHING event-sink-related is emitted and
    /// the dispatch output stays byte-identical to the pre-feature
    /// shape (raw programs keep the documented manual-sentinel path).
    #[test]
    fn raw_only_program_emits_no_event_sink_plumbing() {
        let out = expand_normalized(
            quote!(entrypoint = false),
            quote! {
                mod vault {
                    #[instruction(0)]
                    fn initialize(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                    #[instruction(1)]
                    fn deposit(ctx: &mut Context<'_>, amount: u64) -> ProgramResult { Ok(()) }
                }
            },
        );
        assert!(
            !out.contains("__HOPPER_EVENT_CPI_ENABLED"),
            "raw-only programs must not emit the enable const: {out}",
        );
        assert!(
            !out.contains("event_sink") && !out.contains("0xE0"),
            "raw-only programs must not emit any sink arm or helper: {out}",
        );
    }

    /// Two handlers binding the same context spec consult its
    /// `EVENT_CPI` const exactly once in the OR chain.
    #[test]
    fn shared_context_spec_is_consulted_once() {
        let out = expand_normalized(
            quote!(entrypoint = false),
            quote! {
                mod vault {
                    #[instruction(0)]
                    fn first(ctx: Context<Shared>) -> ProgramResult { Ok(()) }
                    #[instruction(1)]
                    fn second(ctx: Context<Shared>) -> ProgramResult { Ok(()) }
                }
            },
        );
        assert_eq!(
            out.matches("Shared::EVENT_CPI").count(),
            1,
            "a spec bound by several handlers must appear once in the OR: {out}",
        );
    }

    /// The tiny fn-pointer table keeps its shape; the marker check rides
    /// the existing bounds-miss branch (0xE0 = 224 is always >= a
    /// sink-eligible table's length), so real instructions pay nothing.
    #[test]
    fn tiny_table_program_checks_the_marker_in_the_bounds_miss_branch() {
        let out = expand_normalized(
            quote!(profile = "tiny", entrypoint = false),
            quote! {
                mod vault {
                    #[instruction(0)]
                    fn i0(ctx: Context<Init>) -> ProgramResult { Ok(()) }
                    #[instruction(1)]
                    fn i1(ctx: Context<Init>) -> ProgramResult { Ok(()) }
                    #[instruction(2)]
                    fn i2(ctx: Context<Init>) -> ProgramResult { Ok(()) }
                    #[instruction(3)]
                    fn i3(ctx: Context<Init>) -> ProgramResult { Ok(()) }
                    #[instruction(4)]
                    fn i4(ctx: Context<Init>) -> ProgramResult { Ok(()) }
                    #[instruction(5)]
                    fn i5(ctx: Context<Init>) -> ProgramResult { Ok(()) }
                    #[instruction(6)]
                    fn i6(ctx: Context<Init>) -> ProgramResult { Ok(()) }
                    #[instruction(7)]
                    fn i7(ctx: Context<Init>) -> ProgramResult { Ok(()) }
                }
            },
        );
        assert!(
            out.contains("static __HOPPER_DISPATCH_TABLE"),
            "the fn-pointer table must survive the sink integration: {out}",
        );
        assert!(
            out.contains(
                "if __hopper_disc == 0xE0usize { return __hopper_dispatch_event_sink(ctx,data); }"
            ),
            "the marker check must live inside the >= bounds-miss branch: {out}",
        );
    }

    /// Multi-byte programs get the sink as one more prefix test after
    /// every user arm in the starts_with chain.
    #[test]
    fn multi_byte_typed_program_appends_the_chain_sink() {
        let out = expand_normalized(
            quote!(entrypoint = false),
            quote! {
                mod vault {
                    #[instruction(discriminator = [0x1a, 0xf4])]
                    fn ported(ctx: Context<Ported>) -> ProgramResult { Ok(()) }
                    #[instruction(5)]
                    fn native(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                }
            },
        );
        assert!(
            out.contains("if data.starts_with(&[0xE0u8,0x1Eu8])"),
            "the chain form must append the marker prefix test: {out}",
        );
        assert!(
            out.contains("fn __hopper_dispatch_event_sink"),
            "the sink helper must be emitted for the chain form: {out}",
        );
    }

    /// A user discriminator colliding with the reserved marker lowers to
    /// a const-assert that fires only when a bound context actually
    /// opted in; the sink arm itself is withheld so the user's
    /// instruction keeps its bytes when nothing opted in.
    #[test]
    fn marker_colliding_discriminator_lowers_to_a_const_assert() {
        let out = expand_normalized(
            quote!(entrypoint = false),
            quote! {
                mod vault {
                    #[instruction(0)]
                    fn init(ctx: Context<Init>) -> ProgramResult { Ok(()) }
                    #[instruction(224)]
                    fn legacy(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                }
            },
        );
        assert!(
            out.contains("__HOPPER_EVENT_CPI_ENABLED"),
            "the enable const must still be emitted for the assert to consult: {out}",
        );
        assert!(
            out.contains("renumber the instruction"),
            "the collision must lower to a const-assert with a pointed message: {out}",
        );
        assert!(
            !out.contains("fn __hopper_dispatch_event_sink"),
            "a colliding program must not emit the (shadowed) sink helper: {out}",
        );
        assert!(
            !out.contains("0xE0u8 => "),
            "a colliding program must not gain a marker arm: {out}",
        );
    }
}

// ─────────────────────────────────────────────────────────────────────
// Macro-expansion tests for the manifest schema statics (Phase B):
// `__HOPPER_INSTRUCTION_DESCRIPTORS` / `__HOPPER_CONTEXT_DESCRIPTORS`
// plus the per-handler const-eval account conversion. Pins match the
// space-stripped expansion (the same normalization the state-macro
// tests use), so a regression in the emission shape fails here before
// any consumer crate builds.
// ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod manifest_statics_tests {
    use super::*;

    #[test]
    fn facade_defers_the_same_report_that_standalone_derives_embed() {
        let module = quote! {
            mod vault {
                #[instruction(0)]
                fn deposit(ctx: Ctx<Deposit>) -> ProgramResult { collect(ctx) }
            }
        };
        let report_const = |report| {
            let output = expand_program(quote!(), module.clone(), report).unwrap();
            let file = syn::parse2::<syn::File>(output).unwrap();
            file.items
                .into_iter()
                .find_map(|item| {
                    let Item::Mod(module) = item else { return None };
                    module.content?.1.into_iter().find_map(|item| match item {
                        Item::Const(c) if c.ident == "__HOPPER_SOURCE_CALLS_JSON" => Some(c),
                        _ => None,
                    })
                })
                .unwrap()
        };
        let direct = report_const(SourceReport::Standalone);
        let deferred = report_const(SourceReport::Facade);
        assert!(deferred.attrs.iter().any(|attr| {
            attr.path().is_ident("cfg") && attr.parse_args::<syn::Ident>().unwrap() == "test"
        }));
        let syn::Expr::Lit(literal) = *direct.expr else {
            panic!("direct derive must be self-contained")
        };
        let syn::Lit::Str(json) = literal.lit else {
            panic!("expected JSON string")
        };
        let syn::Expr::Macro(invocation) = *deferred.expr else {
            panic!("expected a deferred macro")
        };
        assert_eq!(
            invocation.mac.path.segments.last().unwrap().ident,
            "__hopper_source_calls_json"
        );
        let original = syn::parse2::<ItemMod>(invocation.mac.tokens).unwrap();
        assert_eq!(
            json.value(),
            crate::source_calls::analyze(&original.content.unwrap().1).to_string()
        );
    }

    /// Space-stripped expansion: exact-token pins without `quote`
    /// pretty-printer spacing noise.
    fn expand_spaceless(attr: TokenStream, module: TokenStream) -> String {
        expand(attr, module)
            .expect("program expansion should succeed")
            .to_string()
            .replace(char::is_whitespace, "")
    }

    fn two_handler_program() -> String {
        expand_spaceless(
            quote!(entrypoint = false),
            quote! {
                mod vault {
                    #[instruction(0)]
                    fn initialize(ctx: Ctx<Initialize>) -> ProgramResult { Ok(()) }
                    #[instruction(1)]
                    fn deposit(ctx: Ctx<Deposit>, amount: u64) -> ProgramResult { Ok(()) }
                }
            },
        )
    }

    #[test]
    fn typed_handlers_emit_one_instruction_row_each_in_tag_order() {
        let out = two_handler_program();
        assert!(
            out.contains(
                "pubstatic__HOPPER_INSTRUCTION_DESCRIPTORS:\
                 &[::hopper::hopper_schema::InstructionDescriptor]=&["
            ),
            "the instruction static must be emitted: {out}",
        );
        let init_pos = out
            .find("name:\"initialize\",tag:0u8")
            .expect("initialize row present");
        let deposit_pos = out
            .find("name:\"deposit\",tag:1u8")
            .expect("deposit row present");
        assert!(
            init_pos < deposit_pos,
            "instruction rows must be in dispatch (tag) order: {out}",
        );
    }

    #[test]
    fn account_conversion_uses_the_module_level_len_const_copy_loop() {
        let out = two_handler_program();
        // Length const at module level, fed by the spec's own
        // SCHEMA_METADATA, no small-literal assumptions anywhere, so
        // composed/optional/event_cpi contexts of any flattened length
        // convert unchanged.
        assert!(
            out.contains(
                "pubconst__HOPPER_IX_initialize_ACCOUNTS_LEN:usize=\
                 Initialize::SCHEMA_METADATA.accounts.len();"
            ),
            "module-level LEN const expected: {out}",
        );
        // The converted array is sized by that const and filled by a
        // const-eval while-loop copying every public account-contract column.
        assert!(
            out.contains(
                "[::hopper::hopper_schema::AccountEntry;__HOPPER_IX_initialize_ACCOUNTS_LEN]"
            ),
            "array length must route through the LEN const: {out}",
        );
        assert!(
            out.contains("::hopper::hopper_schema::AccountEntry::PROVIDED"),
            "fill seed must be the PROVIDED constructor: {out}",
        );
        for column in [
            "name:__src[__i].name",
            "writable:__src[__i].writable",
            "signer:__src[__i].signer",
            "layout_ref:__src[__i].layout_ref",
            "seeds:__src[__i].seeds",
        ] {
            assert!(
                out.contains(column),
                "conversion loop must carry `{column}`: {out}",
            );
        }
        assert!(
            out.contains("while__i<__src.len()"),
            "conversion must be a const-eval copy loop: {out}",
        );
    }

    #[test]
    fn instruction_rows_wire_spec_consts_and_never_fabricate() {
        let out = two_handler_program();
        for wired in [
            "receipt_expected:false",
            "strict_writes:Deposit::STRICT_WRITES",
            "write_ranges:Deposit::WRITE_RANGES",
            "mutation_complete:Deposit::MUTATION_COMPLETE",
            "lamport_accounts:Deposit::LAMPORT_ACCOUNTS",
            "cu_estimate:0",
            "capabilities:&[]",
            "policy_pack:\"\"",
        ] {
            assert!(
                out.contains(wired),
                "instruction row must wire `{wired}`: {out}",
            );
        }
    }

    /// `receipt_expected` is the HANDLER's `#[receipt]` opt-in, the
    /// context-level `RECEIPT_EXPECTED` const (true for any context
    /// with a mutable account) must NOT back the column, or every
    /// mutating instruction would falsely claim a receipt.
    #[test]
    fn handler_receipt_modifier_publishes_receipt_expected_true() {
        let out = expand_spaceless(
            quote!(entrypoint = false),
            quote! {
                mod vault {
                    #[instruction(0)]
                    #[receipt]
                    fn settle(ctx: Ctx<Settle>) -> ProgramResult { Ok(()) }
                }
            },
        );
        assert!(
            out.contains("name:\"settle\",tag:0u8"),
            "settle row expected: {out}",
        );
        assert!(
            out.contains("receipt_expected:true"),
            "#[receipt] handlers must publish receipt_expected = true: {out}",
        );
        assert!(
            !out.contains("RECEIPT_EXPECTED"),
            "the context-level capability const must not back the column: {out}",
        );
    }

    #[test]
    fn typed_args_publish_real_names_types_and_decoder_metadata() {
        let out = expand_spaceless(
            quote!(entrypoint = false),
            quote! {
                mod vault {
                    #[instruction(0)]
                    fn swap(
                        ctx: Ctx<Swap>,
                        amount: u64,
                        memo: [u8; 12],
                        blob: &[u8],
                    ) -> ProgramResult { Ok(()) }
                }
            },
        );
        assert!(
            out.contains(
                "::hopper::hopper_schema::ArgDescriptor{\
                 name:\"amount\",canonical_type:\"u64\",size:{\
                 letsize=<u64as::hopper::__macro_support::DecodeInstructionArg>::WIRE_SIZE;"
            ),
            "u64 arg must use its decoder's wire size: {out}",
        );
        assert!(
            out.contains(
                "name:\"memo\",canonical_type:\"[u8;12]\",\
                 size:{letsize=<[u8;12]as::hopper::__macro_support::DecodeInstructionArg>::WIRE_SIZE;"
            ),
            "byte-array arg must use its decoder's wire size: {out}",
        );
        for ty in ["u64", "[u8;12]"] {
            assert!(
                out.contains(&format!(
                    "encoding:<{ty}as::hopper::__macro_support::DecodeInstructionArg>::ENCODING"
                )),
                "argument encoding must come from the same decoder as its size: {out}",
            );
        }
        assert!(
            out.contains("assert!(size<=u16::MAXasusize,"),
            "manifest sizes must reject overflow before narrowing: {out}",
        );
        // What the value is comes from the decoder as well, so a type alias
        // publishes the integer behind it.
        for ty in ["u64", "[u8;12]"] {
            assert!(
                out.contains(&format!(
                    "::ENCODING,kind:<{ty}as::hopper::__macro_support::DecodeInstructionArg>::KIND,}}"
                )),
                "the kind must come from the same decoder as the encoding: {out}",
            );
        }
        assert!(
            out.contains(
                "encoding:::hopper::hopper_schema::ArgEncoding::Rest,\
                 kind:::hopper::hopper_schema::ArgKind::Undeclared,}"
            ),
            "a byte slice declares nothing: {out}",
        );
        // A byte slice has no size to publish. It publishes what it is, the
        // rest of the data, so a client knows to append what it is given.
        assert!(
            out.contains(
                "name:\"blob\",canonical_type:\"&[u8]\",size:0u16,\
                 encoding:::hopper::hopper_schema::ArgEncoding::Rest"
            ),
            "a byte slice must publish size 0 and the rest encoding: {out}",
        );
    }

    /// A byte slice takes everything that is left, so nothing can follow it.
    #[test]
    fn a_byte_slice_has_to_be_the_last_argument() {
        let refused = expand(
            quote!(entrypoint = false),
            quote! {
                mod vault {
                    #[instruction(0)]
                    fn swap(ctx: Ctx<Swap>, blob: &[u8], amount: u64) -> ProgramResult { Ok(()) }
                }
            },
        )
        .expect_err("an argument after a byte slice can never be decoded")
        .to_string();
        assert!(
            refused.contains("has to be the handler's last argument"),
            "{refused}"
        );

        // Last is fine, with or without a lifetime, and after other arguments.
        for tail in [quote!(&[u8]), quote!(&'_ [u8])] {
            expand(
                quote!(entrypoint = false),
                quote! {
                    mod vault {
                        #[instruction(0)]
                        fn swap(ctx: Ctx<Swap>, amount: u64, blob: #tail) -> ProgramResult { Ok(()) }
                    }
                },
            )
            .expect("a trailing byte slice is the rest of the data");
        }
    }

    #[test]
    fn raw_handlers_publish_no_instruction_row() {
        let out = expand_spaceless(
            quote!(entrypoint = false),
            quote! {
                mod vault {
                    #[instruction(0)]
                    fn typed(ctx: Ctx<Typed>) -> ProgramResult { Ok(()) }
                    #[instruction(1)]
                    fn raw(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                }
            },
        );
        assert!(
            out.contains("name:\"typed\""),
            "typed handler row expected: {out}",
        );
        assert!(
            !out.contains("name:\"raw\""),
            "raw handlers are opaque and must publish no row: {out}",
        );
        // Exactly three consultations of the typed spec's metadata: the
        // LEN const, the copy-loop source, and the context static. The
        // raw handler contributes none.
        assert_eq!(
            out.matches("Typed::SCHEMA_METADATA").count(),
            3,
            "only the typed spec's SCHEMA_METADATA may be consulted: {out}",
        );
    }

    #[test]
    fn context_descriptors_deduplicate_shared_specs() {
        let out = expand_spaceless(
            quote!(entrypoint = false),
            quote! {
                mod vault {
                    #[instruction(0)]
                    fn first(ctx: Ctx<Shared>) -> ProgramResult { Ok(()) }
                    #[instruction(1)]
                    fn second(ctx: Ctx<Shared>) -> ProgramResult { Ok(()) }
                }
            },
        );
        assert!(
            out.contains(
                "pubstatic__HOPPER_CONTEXT_DESCRIPTORS:\
                 &[::hopper::hopper_schema::accounts::ContextDescriptor]=\
                 &[::hopper::hopper_schema::accounts::ContextDescriptor{\
                 instructions:&[\"first\",\"second\"],..Shared::SCHEMA_METADATA}];"
            ),
            "shared spec must appear exactly once in the context static, naming both handlers: {out}",
        );
    }

    #[test]
    fn multi_byte_discriminator_publishes_byte_zero_as_tag() {
        let out = expand_spaceless(
            quote!(entrypoint = false),
            quote! {
                mod vault {
                    #[instruction(discriminator = [0x1a, 0xf4])]
                    fn ported(ctx: Ctx<Ported>) -> ProgramResult { Ok(()) }
                }
            },
        );
        assert!(
            out.contains("name:\"ported\",tag:26u8"),
            "multi-byte disc must publish byte 0 (0x1a = 26) as tag: {out}",
        );
    }

    #[test]
    fn raw_only_program_still_exports_empty_statics() {
        let out = expand_spaceless(
            quote!(entrypoint = false),
            quote! {
                mod vault {
                    #[instruction(0)]
                    fn only(ctx: &mut Context<'_>) -> ProgramResult { Ok(()) }
                }
            },
        );
        assert!(
            out.contains(
                "pubstatic__HOPPER_INSTRUCTION_DESCRIPTORS:\
                 &[::hopper::hopper_schema::InstructionDescriptor]=&[];"
            ),
            "raw-only programs export an empty instruction table: {out}",
        );
        assert!(
            out.contains(
                "pubstatic__HOPPER_CONTEXT_DESCRIPTORS:\
                 &[::hopper::hopper_schema::accounts::ContextDescriptor]=&[];"
            ),
            "raw-only programs export an empty context table: {out}",
        );
    }

    #[test]
    fn arg_wire_size_table_is_honest() {
        // Fixed-size entries.
        for (ty, size) in [
            (quote!(u8), 1u16),
            (quote!(bool), 1),
            (quote!(WireBool), 1),
            (quote!(i16), 2),
            (quote!(u32), 4),
            (quote!(WireI32), 4),
            (quote!(u64), 8),
            (quote!(WireU64), 8),
            (quote!(u128), 16),
            (quote!(Address), 32),
            (quote!(Pubkey), 32),
            (quote!(hopper::prelude::Address), 32),
            (quote!(TypedAddress<Authority>), 32),
            (quote!([u8; 32]), 32),
            (quote!(&[u8; 12]), 12),
            (quote!([u16; 4]), 8),
        ] {
            let parsed: Type = syn::parse2(ty.clone()).unwrap();
            assert_eq!(
                arg_wire_size(&parsed),
                size,
                "wire size for `{ty}` must be {size}",
            );
        }
        // Unknown / variable-length entries stay 0, never fabricated.
        for ty in [
            quote!(&[u8]),
            quote!(BoundedString<16>),
            quote!(BoundedVec<u16, 4>),
            quote!(MyCustomArgs),
            quote!([u8; LEN]),
        ] {
            let parsed: Type = syn::parse2(ty.clone()).unwrap();
            assert_eq!(arg_wire_size(&parsed), 0, "`{ty}` must publish size 0");
        }
    }
}

#[cfg(test)]
mod wire_arg_name_tests {
    use super::*;

    /// An argument the handler does not read is written `_id`, and the
    /// instruction still calls it `id`.
    #[test]
    fn an_unused_marker_is_not_part_of_the_name() {
        let name =
            |text: &str| wire_arg_name(&syn::Ident::new(text, proc_macro2::Span::call_site()));
        assert_eq!(name("_id"), "id");
        assert_eq!(name("amount"), "amount");
        assert_eq!(name("_"), "_");
        assert_eq!(name("__seed"), "_seed");
    }
}

#[cfg(test)]
mod instruction_builder_tests {
    use super::*;

    fn expanded(attr: TokenStream, module: TokenStream) -> String {
        expand(attr, module)
            .expect("program expansion should succeed")
            .to_string()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect()
    }

    /// The text of one function, from its name to the next `fn`.
    fn fn_window<'a>(s: &'a str, fn_name: &str) -> &'a str {
        let needle = format!("fn{fn_name}");
        let start = s
            .find(&needle)
            .unwrap_or_else(|| panic!("missing `{needle}` in: {s}"));
        let tail = &s[start + needle.len()..];
        let end = tail.find("pubfn").unwrap_or(tail.len());
        &s[start..start + needle.len() + end]
    }

    /// One builder per typed handler, exported from `ix` under the
    /// handler's name. A raw handler has no context to take keys from.
    #[test]
    fn every_typed_handler_gets_a_builder_and_a_raw_one_gets_none() {
        let s = expanded(
            quote!(entrypoint = false),
            quote! {
                mod vault {
                    #[instruction(0)]
                    fn deposit(ctx: Ctx<Deposit>, amount: u64, memo: [u8; 4]) -> ProgramResult { Ok(()) }
                    #[instruction(1)]
                    fn poke(ctx: &mut Context<'_>, amount: u64) -> ProgramResult { Ok(()) }
                    #[instruction(2)]
                    #[remaining_accounts(max = 4)]
                    fn sweep(ctx: Ctx<Sweep>) -> ProgramResult { Ok(()) }
                }
            },
        );
        let ix = &s[s.find("pubmodix{").expect("the ix module is emitted")..];
        assert!(
            ix.contains("pubusesuper::__hopper_ix_depositasdeposit;"),
            "{ix}"
        );
        assert!(
            ix.contains("pubusesuper::__hopper_ix_sweepassweep;"),
            "{ix}"
        );
        assert!(!s.contains("__hopper_ix_poke"), "{s}");

        // Fixed-size arguments: the room for the data is a constant, and
        // the builder cannot fail.
        assert!(
            s.contains("pubconst__HOPPER_IX_deposit_ACCOUNT_ROOM:usize=Deposit::ACCOUNT_ROOM;"),
            "{s}"
        );
        assert!(
            s.contains(
                "pubconst__HOPPER_IX_deposit_DATA_ROOM:usize=::hopper::__macro_support::ix_data_room(1usize,&[\
                 <u64as::hopper::__macro_support::DecodeInstructionArg>::WIRE_SIZE,\
                 <[u8;4]as::hopper::__macro_support::DecodeInstructionArg>::WIRE_SIZE]"
            ),
            "{s}"
        );
        let deposit = fn_window(&s, "__hopper_ix_deposit");
        assert!(
            deposit.contains(
                "(program_id:&::hopper::__runtime::Address,\
                 keys:<Depositas::hopper::__runtime::ix::IxAccounts>::Keys,\
                 amount:u64,memo:[u8;4],)\
                 ->::hopper::__runtime::ix::Built<{__HOPPER_IX_deposit_ACCOUNT_ROOM},{__HOPPER_IX_deposit_DATA_ROOM}>"
            ),
            "{deposit}"
        );
        assert!(
            deposit.contains("build_ix_bounded(program_id,&keys,&[0u8],"),
            "{deposit}"
        );
        // Encoded in the order the dispatcher decodes them.
        let amount = deposit.find("encode(&amount,").expect("amount is encoded");
        let memo = deposit.find("encode(&memo,").expect("memo is encoded");
        assert!(amount < memo, "{deposit}");

        // Remaining accounts the handler declares room for count.
        assert!(
            s.contains("pubconst__HOPPER_IX_sweep_ACCOUNT_ROOM:usize=Sweep::ACCOUNT_ROOM+(4);"),
            "{s}"
        );
    }

    /// An argument of any length makes the caller say how much room to
    /// keep, and the builder can refuse.
    #[test]
    fn an_argument_of_any_length_takes_its_room_from_the_caller() {
        let s = expanded(
            quote!(entrypoint = false),
            quote! {
                mod notes {
                    #[instruction(0)]
                    fn write(ctx: Ctx<Write>, slot: u8, body: &[u8]) -> ProgramResult { Ok(()) }
                    #[instruction(1)]
                    fn title(ctx: Ctx<Write>, text: &str) -> ProgramResult { Ok(()) }
                    #[instruction(2)]
                    fn label(ctx: Ctx<Write>, text: BoundedStr<'_, 16>) -> ProgramResult { Ok(()) }
                }
            },
        );
        for unbounded in ["write", "title"] {
            let builder = fn_window(&s, &format!("__hopper_ix_{unbounded}"));
            assert!(
                builder.starts_with(&format!("fn__hopper_ix_{unbounded}<constD:usize>(")),
                "{builder}"
            );
            assert!(
                builder.contains(&format!(
                    "->::core::result::Result<::hopper::__runtime::ix::Built<{{__HOPPER_IX_{unbounded}_ACCOUNT_ROOM}},D>,::hopper::__runtime::ProgramError,>"
                )),
                "{builder}"
            );
            assert!(
                builder.contains("::hopper::__macro_support::build_ix(program_id,"),
                "{builder}"
            );
            assert!(
                !s.contains(&format!("__HOPPER_IX_{unbounded}_DATA_ROOM")),
                "{s}"
            );
        }
        // A bounded string has a largest size, so its builder is the plain one.
        assert!(s.contains("__HOPPER_IX_label_DATA_ROOM"), "{s}");
        assert!(fn_window(&s, "__hopper_ix_label").contains("build_ix_bounded("));
    }

    /// A parameter named like one of the builder's own, or written as a
    /// pattern, gets a positional name.
    #[test]
    fn a_colliding_argument_name_is_replaced() {
        let names = |given: &[&str]| -> Vec<String> {
            builder_params(&given.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>())
                .iter()
                .map(Ident::to_string)
                .collect()
        };
        assert_eq!(names(&["amount", "memo"]), ["amount", "memo"]);
        assert_eq!(names(&["program_id", "keys", "x"]), ["arg0", "arg1", "x"]);
        assert_eq!(names(&["x", "x"]), ["x", "arg1"]);
        assert_eq!(names(&["(a, b)", "_"]), ["arg0", "arg1"]);
    }

    /// `builders = false` leaves the module out, and so does a program
    /// with nothing but raw handlers.
    #[test]
    fn the_module_is_left_out_when_asked_or_when_empty() {
        let module = quote! {
            mod vault {
                #[instruction(0)]
                fn deposit(ctx: Ctx<Deposit>, amount: u64) -> ProgramResult { Ok(()) }
            }
        };
        let on = expanded(quote!(entrypoint = false), module.clone());
        assert!(on.contains("pubmodix{"), "{on}");
        let off = expanded(quote!(entrypoint = false, builders = false), module);
        assert!(!off.contains("pubmodix{"), "{off}");
        assert!(!off.contains("__hopper_ix_"), "{off}");
        assert!(!off.contains("_ACCOUNT_ROOM"), "{off}");
        // Nothing else moves: the dispatcher is the same text.
        assert_eq!(
            fn_window(&on, "__hopper_dispatch_deposit"),
            fn_window(&off, "__hopper_dispatch_deposit")
        );

        let raw = expanded(
            quote!(entrypoint = false),
            quote! {
                mod vault {
                    #[instruction(0)]
                    fn poke(ctx: &mut Context<'_>, amount: u64) -> ProgramResult { Ok(()) }
                }
            },
        );
        assert!(!raw.contains("pubmodix{"), "{raw}");
    }

    /// The last argument is told it is the last, so it accounts for every
    /// byte that is left and no second test follows it.
    #[test]
    fn the_last_argument_closes_the_instruction_data() {
        let s = expanded(
            quote!(entrypoint = false),
            quote! {
                mod notes {
                    #[instruction(0)]
                    fn title(ctx: Ctx<Write>, slot: u8, text: &str) -> ProgramResult { Ok(()) }
                    #[instruction(1)]
                    fn clear(ctx: Ctx<Write>) -> ProgramResult { Ok(()) }
                }
            },
        );
        let title = fn_window(&s, "__hopper_dispatch_title");
        // Each decode runs under the argument's name, which a program
        // built with `check-logs` logs when the bytes do not decode.
        assert!(
            title.contains(concat!(
                "::hopper::__runtime::__hopper_named_try!(\"titlefailed:argumentslot\",",
                "::hopper::__macro_support::BindArg::<u8>(::core::marker::PhantomData).read_for_bind::<false>(&mut__hopper_decoder))"
            )),
            "{title}"
        );
        assert!(
            title.contains(concat!(
                "::hopper::__runtime::__hopper_named_try!(\"titlefailed:argumenttext\",",
                "::hopper::__macro_support::BindArg::<&str>(::core::marker::PhantomData).read_for_bind::<true>(&mut__hopper_decoder))"
            )),
            "{title}"
        );
        // `clear` has a fixed length, tested once and refused by name.
        assert!(
            fn_window(&s, "__hopper_dispatch_title").contains(concat!(
                "return::hopper::__runtime::__hopper_named_refusal!(\"titlefailed:datalength\",",
                "::hopper::__runtime::ProgramError::InvalidInstructionData,",
                "::hopper::__runtime::ProgramError::err_invalid_instruction_data())"
            )),
            "{title}"
        );
        // Data no handler takes is refused under the dispatcher's name.
        assert!(
            s.contains(concat!(
                "::hopper::__runtime::__hopper_named_refusal!(\"dispatchfailed:unknowninstruction\",",
                "::hopper::__runtime::ProgramError::InvalidInstructionData,",
                "::core::result::Result::Err(::hopper::__runtime::ProgramError::InvalidInstructionData,))"
            )),
            "{s}"
        );
        assert_eq!(title.matches("read_for_bind::<true>").count(), 1, "{title}");
        assert!(!title.contains("__hopper_decoder.finish()"), "{title}");
        // No arguments, nothing to decode.
        assert!(!fn_window(&s, "__hopper_dispatch_clear").contains("decode_last"));
    }

    /// The gates a handler declares are named by position, counted from
    /// zero in the order written.
    #[test]
    fn handler_gates_are_named_by_position() {
        let s = expanded(
            quote!(entrypoint = false),
            quote! {
                mod ledger {
                    #[instruction(0)]
                    #[access_control(ctx.is_open())]
                    #[access_control(amount > 0)]
                    #[invariant(ctx.balanced())]
                    fn settle(ctx: Ctx<Settle>, amount: u64) -> ProgramResult { Ok(()) }
                }
            },
        );
        for line in [
            "settlefailed:access_control#0",
            "settlefailed:access_control#1",
        ] {
            assert!(
                s.contains(&format!(
                    "return::hopper::__runtime::__hopper_named_refusal!(\"{line}\",\
                     ::hopper::__runtime::ProgramError::MissingRequiredSignature,"
                )),
                "{line}: {s}"
            );
        }
        assert!(
            s.contains("::hopper::__runtime::__hopper_note!(\"settlefailed:invariant#0\");"),
            "{s}"
        );
    }

    /// A key form resolves one argument from an account, so its closing
    /// test stays its own.
    #[test]
    fn a_key_form_keeps_its_own_closing_test() {
        let s = expanded(
            quote!(entrypoint = false),
            quote! {
                mod router {
                    #[instruction(0)]
                    #[account_key_arg(target, tag = 9)]
                    fn route(ctx: Ctx<Route>, amount: u64, target: Address) -> ProgramResult { Ok(()) }
                }
            },
        );
        let packed = fn_window(&s, "__hopper_dispatch_key_form_route");
        // The name is the handler's, which the packed form is another way
        // to call.
        assert!(
            packed.contains(concat!(
                "::hopper::__runtime::__hopper_named_try!(\"routefailed:datalength\",",
                "__hopper_decoder.finish());"
            )),
            "{packed}"
        );
        assert!(
            packed.contains("__hopper_named_try!(\"routefailed:argumentamount\","),
            "{packed}"
        );
        assert!(!packed.contains("decode_last"), "{packed}");
        let plain = fn_window(&s, "__hopper_dispatch_route");
        assert_eq!(plain.matches("read_for_bind::<true>").count(), 1, "{plain}");
        // The packed form is another way to send `route`, not an
        // instruction of its own.
        assert!(!s.contains("__hopper_ix_key_form_route"), "{s}");
        assert!(s.contains("pubusesuper::__hopper_ix_routeasroute;"), "{s}");
    }
}
