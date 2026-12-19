//! Optional proc macro DX layer for Hopper.
//!
//! Provides both the canonical `#[hopper::state]`, `#[hopper::context]`,
//! `#[hopper::program]` surface and the legacy `#[hopper_state]`,
//! `#[hopper_context]`, `#[hopper_program]` aliases. The generated code targets
//! Hopper's runtime and schema primitives.
//!
//! **Optional.** Layouts, account validation, and dispatch can also be authored
//! with Hopper's declarative macros or runtime APIs. This crate provides the
//! attribute and derive syntax for those mechanisms.
//!
//! # Design Philosophy
//!
//! - **Runtime-backed.** Generated implementations call Hopper's public
//!   validation, layout, and dispatch primitives.
//! - **On-chain compatible.** Generated program code is `no_std` and does not
//!   require an allocator.
//! - **Optional dependency.** Hopper's core crates do not depend on this crate.

extern crate proc_macro;

mod args;
mod constant;
mod context;
mod crank;
mod declare_program;
mod dynamic;
mod dynamic_account;
mod error;
mod event;
mod group;
mod init_space;
mod key_argument;
mod migrate;
mod names;
mod observation;
mod one_of;
mod outcomes;
mod pda;
mod pod;
mod program;
mod record_borrows;
mod source_calls;
mod state;
mod unit_enum;

use proc_macro::TokenStream;

/// Derive a canonical PDA and bump during macro expansion.
///
/// The program ID must be a base58 string literal and seeds must be byte
/// string literals. Emits `(hopper::prelude::Address, u8)` with no runtime hashing or
/// curve search. At most 15 seeds of at most 32 bytes each are accepted.
/// Runtime account owner, layout, and privilege checks remain the caller's job.
///
/// ```ignore
/// const CONFIG: (hopper::prelude::Address, u8) = hopper::canonical_pda!(
///     "F4Um7PWsnZfN7y8WFzu1aPYJwqGduJTa4zuCGY9EUqMy", [b"config"]
/// );
/// ```
#[proc_macro]
pub fn canonical_pda(input: TokenStream) -> TokenStream {
    pda::expand(input.into())
        .unwrap_or_else(|error| error.to_compile_error())
        .into()
}

/// Generate a `SegmentMap` implementation for a zero-copy layout struct.
///
/// Computes field offsets at compile time and emits a const segment table.
/// Generated field accessors use the emitted constant offsets. The named
/// `SegmentMap::segment` helper performs a linear scan of the static table.
///
/// # Example
///
/// ```ignore
/// #[hopper_state]
/// #[repr(C)]
/// pub struct Vault {
///     pub authority: [u8; 32],  // TypedAddress<Authority>
///     pub balance: [u8; 8],     // WireU64
///     pub bump: u8,
/// }
///
/// // Generated:
/// // impl SegmentMap for Vault { ... }
/// // const VAULT_SEGMENTS: ... (for direct access)
/// ```
#[proc_macro_attribute]
pub fn hopper_state(attr: TokenStream, item: TokenStream) -> TokenStream {
    state::expand(attr.into(), item.into())
        .unwrap_or_else(|e| e.to_compile_error())
        .into()
}

#[proc_macro_attribute]
pub fn state(attr: TokenStream, item: TokenStream) -> TokenStream {
    hopper_state(attr, item)
}

/// Derive `const INIT_SPACE: usize = size_of::<Self>()` on a struct.
///
/// Anchor-parity derive: programs that have an Anchor-shaped
/// `#[account(init, payer = X, space = 8 + Foo::INIT_SPACE)]`
/// expression can port to Hopper without reshaping the size
/// computation. For types already declared with `#[hopper::state]`
/// the same constant is emitted automatically; this derive exists
/// for hand-authored `#[repr(C)]` Pod structs that want to
/// participate in the pattern without adopting the full state
/// attribute.
///
/// # Example
///
/// ```ignore
/// #[derive(HopperInitSpace)]
/// #[repr(C)]
/// pub struct Profile {
///     pub bump: u8,
///     pub authority: [u8; 32],
/// }
///
/// // Generated:
/// // impl Profile {
/// //     pub const INIT_SPACE: usize = core::mem::size_of::<Self>();
/// // }
/// ```
#[proc_macro_derive(HopperInitSpace)]
pub fn derive_hopper_init_space(input: TokenStream) -> TokenStream {
    init_space::expand(input.into())
        .unwrap_or_else(|e| e.to_compile_error())
        .into()
}

/// One account slot that binds as one of several account types.
///
/// The derive goes on an enum whose variants each hold one account wrapper.
/// A context field typed `OneOf<TheEnum<'info>>` then binds as the first
/// variant that admits the account in its slot, in the order the variants
/// are written, and the handler matches on the field.
///
/// ```ignore
/// #[derive(OneOf)]
/// pub enum Authority<'info> {
///     Wallet(Signer<'info>),
///     Council(State<'info, Council>),
/// }
///
/// #[derive(Accounts)]
/// pub struct Approve<'info> {
///     pub authority: OneOf<Authority<'info>>,
///     #[account(mut)]
///     pub order: StateMut<'info, Order>,
/// }
///
/// match &ctx.accounts.authority {
///     Authority::Wallet(wallet) => check_key(wallet.address())?,
///     Authority::Council(council) => check_quorum(council)?,
/// }
/// ```
///
/// A variant is the wrapper a field of that type would be, with the checks
/// that field would make. The variants need not be layouts of one program
/// or layouts at all, so the role of the slot can vary and not only the
/// bytes behind it. When no variant admits the account the error is the
/// last variant's. A variant that admits every account (`UncheckedAccount`)
/// has to be last, and a choice with a `StateMut` variant has to sit on a
/// field declared `#[account(mut)]`. Both are compile errors.
#[proc_macro_derive(OneOf)]
pub fn derive_one_of(input: TokenStream) -> TokenStream {
    one_of::expand(input.into())
        .unwrap_or_else(|e| e.to_compile_error())
        .into()
}

/// A struct of accounts a context can take several of.
///
/// The derive goes on a struct whose fields are account wrappers. A context
/// then takes groups after its own accounts: a fixed number as an array, or
/// however many the transaction brings as a `Rest` or an `InTurn`.
///
/// ```ignore
/// #[derive(AccountGroup)]
/// pub struct Berth<'info> {
///     #[account(mut)]
///     pub ledger: StateMut<'info, Ledger>,
///     #[account(mut, distinct)]
///     pub purse: UncheckedAccount<'info>,
/// }
///
/// #[derive(Accounts)]
/// pub struct Settle<'info> {
///     pub harbormaster: Signer<'info>,
///     pub berths: Rest<Berth<'info>, 6>,
/// }
///
/// for berth in ctx.accounts.berths.iter_mut() {
///     berth.ledger.nights = 0u64.into();
/// }
/// ```
///
/// An array or a `Rest` is bound before the handler runs and held until it
/// returns. `InTurn<'info, Berth<'info>, 6>` takes the same accounts as the
/// `Rest` and binds each group when the handler calls `next()`, one at a
/// time, which costs less.
///
/// A field is the wrapper a context field of that type would be, with the
/// checks that field would make, and a `StateMut` is held while the group
/// lives. `#[account(..)]` on a field takes `mut`, `signer`, `distinct`,
/// `address = <expr>` and `constraint = <expr>`, the last two with an
/// optional `@ error`. A constraint runs once the whole group is bound and
/// names each field as the wrapper it is. `distinct` refuses a transaction
/// that passes one account in that field of two groups, or passes there an
/// account the context itself writes, before any group is bound.
///
/// The derive also writes `BerthKeys`, one address per field, which the
/// context's keys struct asks for when an instruction is built.
#[proc_macro_derive(AccountGroup, attributes(account))]
pub fn derive_account_group(input: TokenStream) -> TokenStream {
    group::expand(input.into())
        .unwrap_or_else(|e| e.to_compile_error())
        .into()
}

/// Anchor / Quasar naming alias for [`state`].
///
/// Declare a zero-copy account layout with the familiar `#[account]`
/// spelling. Functionally identical to `#[hopper::state]`. The same
/// `#[account(mut(...))]` field-attribute syntax inside a
/// `#[hopper::context]` keeps working because field-level attrs are
/// consumed by the outer macro, not by this proc macro.
///
/// `#[account(header12)]` stores a 16-bit epoch in place of the flags and
/// keeps the full eight-byte fingerprint. Use it for new fixed accounts
/// at schema epoch one. Existing declarations retain their 16-byte header.
#[proc_macro_attribute]
pub fn account(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand_account(attr, item, false)
}

/// Choose a fixed account representation locally for a new program.
/// Import together with `ManagedAccounts` from the facade's managed module.
#[proc_macro_attribute]
pub fn managed_account(attr: TokenStream, item: TokenStream) -> TokenStream {
    expand_account(attr, item, true)
}

fn expand_account(attr: TokenStream, item: TokenStream, managed: bool) -> TokenStream {
    let item: proc_macro2::TokenStream = item.into();
    if dynamic_account::looks_dynamic_account(&item) {
        dynamic_account::expand(attr.into(), item)
            .unwrap_or_else(|e| e.to_compile_error())
            .into()
    } else {
        state::expand_account(attr.into(), item, managed)
            .unwrap_or_else(|e| e.to_compile_error())
            .into()
    }
}

/// Generate typed context accessors with segment-level borrow tracking.
///
/// Each field annotated with `#[account(mut(field1, field2))]` gets accessor
/// methods that:
/// 1. Look up the segment by const offset (no string matching)
/// 2. Register a segment borrow in the registry
/// 3. Return a typed reference via pointer cast
///
/// # Example
///
/// ```ignore
/// #[hopper_context]
/// pub struct Deposit {
///     #[account(signer, mut)]
///     pub depositor: AccountView,
///
///     #[account(mut(balance))]
///     pub vault: Vault,
/// }
///
/// // Generated:
/// // impl<'a> Deposit<'a> {
/// //     pub fn vault_balance_mut(&mut self) -> Result<RefMut<WireU64>, ProgramError> { ... }
/// // }
/// ```
#[proc_macro_attribute]
pub fn hopper_context(attr: TokenStream, item: TokenStream) -> TokenStream {
    context::expand(attr.into(), item.into())
        .unwrap_or_else(|e| e.to_compile_error())
        .into()
}

#[proc_macro_attribute]
pub fn context(attr: TokenStream, item: TokenStream) -> TokenStream {
    hopper_context(attr, item)
}

/// Anchor-style plural alias for [`context`].
///
/// Anchor writes `#[derive(Accounts)]` on the accounts struct. Hopper
/// uses attribute macros instead of derive macros, so this is the
/// closest naturally-spelled alias: `#[accounts]`. Functionally
/// identical to `#[hopper::context]`. Pick whichever spelling reads
/// best to the rest of your codebase.
#[proc_macro_attribute]
pub fn accounts(attr: TokenStream, item: TokenStream) -> TokenStream {
    hopper_context(attr, item)
}

/// `#[derive(Accounts)]` - Anchor-spelled drop-in for `#[hopper::context]`.
///
/// The derive accepts Hopper's context constraints, including `init`,
/// `init_if_needed`, `mut`, `signer`, `seeds`, `bump`,
/// `payer`, `space`, `has_one`, `owner`, `address`, `constraint`,
/// `token::*`, `mint::*`, `associated_token::*`, the Token-2022 extension
/// gates, `dup`, `sweep`, `executable`, `rent_exempt`, `realloc`, `zero`,
/// and `close`. Hopper-specific authoring syntax
/// (segment-tagged `mut(field, …)`, `read(field, …)`, the inline
/// `#[hopper::pipeline]` / `#[hopper::receipt]` / `#[hopper::invariant]`
/// stack) also works untouched.
///
/// The derive registers `account`, `accounts`, `signer`, `instruction`, and `validate`
/// as helper attributes so the existing `#[account(...)]`, `#[accounts(...)]`, `#[signer]`,
/// `#[instruction(...)]`, and `#[validate]` field/struct annotations
/// compile without an extra `use` line. Helper attributes are silently
/// consumed by `rustc` once the derive runs, just like Anchor's setup.
///
/// # When to use which spelling
///
/// - **`#[hopper::context]`** when you want Hopper-native vocabulary and
///   are starting from scratch.
/// - **`#[derive(Accounts)]`** when you're porting from Anchor or want a
///   spelling that matches the broader Solana-Rust convention. The
///   `Accounts` symbol comes from `hopper::prelude::*`.
///
/// # Example
///
/// ```ignore
/// use hopper::prelude::*;
///
/// #[derive(Accounts)]
/// #[instruction(amount: u64)]
/// pub struct Deposit {
///     #[account(mut)]
///     pub vault: Vault,
///
///     #[signer]
///     pub authority: AccountView,
///
///     pub system_program: AccountView,
/// }
/// ```
///
/// The derive and attribute forms feed the same context expansion pipeline,
/// producing the same binder and constraint-validation model for equivalent
/// input.
#[proc_macro_derive(
    Accounts,
    attributes(account, accounts, signer, instruction, validate, composite)
)]
pub fn derive_accounts(input: TokenStream) -> TokenStream {
    context::expand_for_derive(input.into())
        .unwrap_or_else(|e| e.to_compile_error())
        .into()
}

/// Use the first seed selected by a managed account in checks and address recipes.
#[proc_macro_derive(
    ManagedAccounts,
    attributes(account, accounts, signer, instruction, validate, composite)
)]
pub fn derive_managed_accounts(input: TokenStream) -> TokenStream {
    context::expand_managed(input.into())
        .unwrap_or_else(|e| e.to_compile_error())
        .into()
}

/// Generate a dispatch table for a Hopper program module.
///
/// Maps instruction discriminator bytes to handler functions, generating
/// a clean entrypoint with minimal branching.
///
/// # Example
///
/// ```ignore
/// #[hopper_program]
/// mod vault {
///     pub fn deposit(ctx: &mut Context, amount: u64) -> ProgramResult { ... }
///     pub fn withdraw(ctx: &mut Context, amount: u64) -> ProgramResult { ... }
/// }
///
/// // Generated:
/// // pub fn __hopper_dispatch(program_id, accounts, data) -> ProgramResult { ... }
/// ```
#[proc_macro_attribute]
pub fn hopper_program(attr: TokenStream, item: TokenStream) -> TokenStream {
    program::expand(attr.into(), item.into())
        .unwrap_or_else(|e| e.to_compile_error())
        .into()
}

#[proc_macro_attribute]
pub fn program(attr: TokenStream, item: TokenStream) -> TokenStream {
    hopper_program(attr, item)
}

/// Generate a Hopper instruction dispatcher and host manifest from an inline module.
#[doc(hidden)]
#[proc_macro_attribute]
pub fn __hopper_facade_program(attr: TokenStream, item: TokenStream) -> TokenStream {
    program::expand_program(attr.into(), item.into(), program::SourceReport::Facade)
        .unwrap_or_else(|e| e.to_compile_error())
        .into()
}

// Only expanded inside the consumer's cfg(test) manifest constant.
#[doc(hidden)]
#[proc_macro]
pub fn __hopper_source_calls_json(item: TokenStream) -> TokenStream {
    let module = syn::parse_macro_input!(item as syn::ItemMod);
    let Some((_, items)) = &module.content else {
        return syn::Error::new_spanned(module, "expected an inline program module")
            .to_compile_error()
            .into();
    };
    let json = source_calls::analyze(items).to_string();
    quote::quote!(#json).into()
}

/// Derive the Hopper zero-copy marker contract for a user-defined struct.
///
/// Unlike `#[hopper::state]` (which emits the full Hopper layout: 16-byte
/// header, layout_id, schema export, typed load helpers), `#[hopper::pod]`
/// is the minimal opt-in: it asserts that the struct satisfies the
/// Pod + FixedLayout + alignment-1 + non-padded + non-zero-sized contract
/// at compile time, and emits the matching `unsafe impl Pod` and
/// `impl FixedLayout` so it can participate in every Hopper segment /
/// raw access API.
///
/// Use this standalone derive on sub-structs, wire
/// helpers, or any `#[repr(C)]` overlay that isn't a full top-level
/// account layout.
///
/// # Example
///
/// ```ignore
/// #[hopper::pod]
/// #[repr(C)]
/// pub struct Cursor {
///     pub head: WireU64,
///     pub tail: WireU64,
///     pub capacity: WireU64,
/// }
///
/// // Now usable as:
/// let c: Ref<'_, Cursor> = account.segment_ref::<Cursor>(&mut borrows, 0, 24)?;
/// ```
#[proc_macro_attribute]
pub fn hopper_pod(attr: TokenStream, item: TokenStream) -> TokenStream {
    pod::expand(attr.into(), item.into())
        .unwrap_or_else(|e| e.to_compile_error())
        .into()
}

/// Short alias: `#[hopper::pod]`. Functionally identical to `#[hopper_pod]`.
#[proc_macro_attribute]
pub fn pod(attr: TokenStream, item: TokenStream) -> TokenStream {
    hopper_pod(attr, item)
}

/// Make a fieldless enum storable in one byte.
///
/// Implements `hopper_runtime::UnitEnum` for the enum, forces
/// `#[repr(u8)]`, and adds `Clone, Copy, PartialEq, Eq, Debug` when the
/// enum declares no derive of its own. Store it as `EnumByte<E>` in a
/// `#[hopper::state]` layout, a `#[hopper::pod]` struct, or
/// `#[hopper::args]`; `EnumByte::get` refuses a byte that names no
/// variant, so an account can never hand a handler an invalid enum.
///
/// ```ignore
/// #[hopper::unit_enum]
/// pub enum Status { Open = 1, Settled = 2, Cancelled = 3 }
/// ```
#[proc_macro_attribute]
pub fn hopper_unit_enum(attr: TokenStream, item: TokenStream) -> TokenStream {
    unit_enum::expand(attr.into(), item.into())
        .unwrap_or_else(|e| e.to_compile_error())
        .into()
}

/// Short alias: `#[hopper::unit_enum]`.
#[proc_macro_attribute]
pub fn unit_enum(attr: TokenStream, item: TokenStream) -> TokenStream {
    hopper_unit_enum(attr, item)
}

/// Declare a schema-epoch migration edge.
///
/// Decorates a function of signature
/// `fn(&mut [u8]) -> Result<(), ProgramError>` that mutates an
/// account body in-place from schema epoch `from` to epoch `to`.
/// The macro emits the fn unchanged plus a paired
/// `<FN_NAME>_EDGE: hopper_runtime::MigrationEdge` constant so the
/// layout author can compose edges via `hopper::layout_migrations!`.
///
/// Generates schema-epoch migration metadata and in-place helpers.
/// Runtime chain application and
/// atomic-per-edge `schema_epoch` bump live in
/// `hopper_runtime::migrate`.
///
/// # Example
///
/// ```ignore
/// #[hopper::migrate(from = 1, to = 2)]
/// pub fn vault_v1_to_v2(body: &mut [u8]) -> ProgramResult {
///     // Reinterpret bytes to match the epoch-2 shape.
///     Ok(())
/// }
/// ```
#[proc_macro_attribute]
pub fn hopper_migrate(attr: TokenStream, item: TokenStream) -> TokenStream {
    migrate::expand(attr.into(), item.into())
        .unwrap_or_else(|e| e.to_compile_error())
        .into()
}

/// Short alias: `#[hopper::migrate]`. Functionally identical to
/// `#[hopper_migrate]`.
#[proc_macro_attribute]
pub fn migrate(attr: TokenStream, item: TokenStream) -> TokenStream {
    hopper_migrate(attr, item)
}

// -----------------------------------------------------------------------------
// Newly added derives (added alongside the existing surface, not replacing it):
//   - `#[hopper::event]`. segment-tagged events with a stable tag byte.
//   - `#[hopper::error_code]`. error codes linked to invariant IDs.
//   - `#[hopper::args]`. borrowing zero-copy instruction argument parser.
//   - `#[hopper::dynamic]`- field-level dynamic tail opt-in.
// -----------------------------------------------------------------------------

/// Derive a Hopper event: emits a stable 1-byte tag, optional segment source,
/// a `NAME` string, a `FIELD_COUNT` const, and an `as_bytes(&self)` view for
/// the framework's log-emission pathway.
///
/// # Example
/// ```ignore
/// #[hopper::event(tag = 7, segment = 1)]
/// #[repr(C)]
/// pub struct Deposited {
///     pub amount: [u8; 8],
///     pub depositor: [u8; 32],
/// }
/// ```
#[proc_macro_attribute]
pub fn hopper_event(attr: TokenStream, item: TokenStream) -> TokenStream {
    event::expand(attr.into(), item.into())
        .unwrap_or_else(|e| e.to_compile_error())
        .into()
}

/// Short alias: `#[hopper::event]`.
#[proc_macro_attribute]
pub fn event(attr: TokenStream, item: TokenStream) -> TokenStream {
    hopper_event(attr, item)
}

/// Mark an instruction handler as an autonomous crank.
///
/// Attaches a `"Crank"` capability tag to the instruction descriptor
/// in the program manifest and optionally captures
/// `seeds(account_name = [...])` hints so a keeper-bot CLI can
/// resolve the PDA inputs described by those hints.
///
/// Cranks must be zero-arg handlers. Any value argument is a
/// compile-time error, because the crank runner cannot invent
/// instruction data on behalf of the caller.
#[proc_macro_attribute]
pub fn hopper_crank(attr: TokenStream, item: TokenStream) -> TokenStream {
    crank::expand(attr.into(), item.into())
        .unwrap_or_else(|e| e.to_compile_error())
        .into()
}

/// Short alias: `#[hopper::crank]`.
#[proc_macro_attribute]
pub fn crank(attr: TokenStream, item: TokenStream) -> TokenStream {
    hopper_crank(attr, item)
}

/// Import CPI builders, named account roles and selected account facts from a Hopper manifest.
///
/// ```ignore
/// hopper::declare_program!(amm, "idl/amm.json");
/// hopper::declare_program!(policy, "interfaces/policy.json", facts { CAPPED_ALLOWANCE });
/// ```
///
/// Emits a module with `PROGRAM_NAME`, `PROGRAM_ID_STR`, a
/// `FINGERPRINT: [u8; 32]` compile-time manifest-hash const, and one
/// builder per instruction. A selected fact exposes a verifier in `module::facts`,
/// its borrowed body and a `Contract` type for further composition. Portable
/// layouts generate Rust body types. For a legacy body, supply its type in
/// first-use order with `facts { RULE: [LocalBody] }`.
///
/// The file can be an Anchor IDL. Then `module::cpi` has a typed call for
/// every instruction, `module::accounts` has a type for every account the
/// IDL declares, laid over the account's data and bound in a context as
/// `ExternalAccount<'info, module::accounts::Name>`, and `module::types` has
/// the IDL's structs of fixed size.
#[proc_macro]
pub fn declare_program(input: TokenStream) -> TokenStream {
    declare_program::expand(input.into())
        .unwrap_or_else(|e| e.to_compile_error())
        .into()
}

/// Derive a Hopper error-code enum. Emits `code()`, `variant_name()`,
/// `From<T> for u32`, and two const tables (`CODE_TABLE`, `INVARIANT_TABLE`)
/// that the schema crate surfaces in the manifest.
///
/// Per-variant `#[invariant = "name"]` attributes link an error variant to
/// invariant metadata so off-chain tooling can render the declared name
/// alongside the numeric code.
///
/// # Example
/// ```ignore
/// #[hopper::error_code]
/// #[repr(u32)]
/// pub enum VaultError {
///     #[invariant = "balance_nonzero"]
///     InsufficientBalance = 0x1001,
///     MigrationRequired,   // auto-assigned stable code
/// }
/// ```
#[proc_macro_attribute]
pub fn hopper_error(attr: TokenStream, item: TokenStream) -> TokenStream {
    error::expand(attr.into(), item.into())
        .unwrap_or_else(|e| e.to_compile_error())
        .into()
}

/// Public alias re-exported as `#[hopper::error_code]` (the macro-namespace
/// name `error` is taken by the `error!` guard macro from `hopper-runtime`).
#[proc_macro_attribute]
pub fn error(attr: TokenStream, item: TokenStream) -> TokenStream {
    hopper_error(attr, item)
}

/// Derive a zero-copy borrowing parser for an instruction argument struct.
///
/// Emits `parse(&[u8]) -> Result<&Self, ArgParseError>`, `PACKED_SIZE`,
/// `ARG_DESCRIPTORS`, and `CU_HINT`. The `cu` attribute lets a program
/// declare a compute-unit budget clients can inspect via the manifest before
/// submission.
///
/// In the unreleased source, the macro also generates a checked decoder for
/// `&MyArgs` handler parameters. It borrows exactly `PACKED_SIZE` bytes and
/// validates nested representations before account binding. Subsequent
/// parameters consume subsequent bytes; the program dispatcher rejects any
/// unconsumed suffix. Use an explicit `&[u8]` parameter to accept a byte tail.
///
/// # Example
/// ```ignore
/// #[hopper::args(cu = 1200)]
/// #[repr(C)]
/// pub struct DepositArgs {
///     pub amount: [u8; 8],
///     pub memo:   [u8; 16],
/// }
/// ```
#[proc_macro_attribute]
pub fn hopper_args(attr: TokenStream, item: TokenStream) -> TokenStream {
    args::expand(attr.into(), item.into())
        .unwrap_or_else(|e| e.to_compile_error())
        .into()
}

/// Short alias: `#[hopper::args]`.
#[proc_macro_attribute]
pub fn args(attr: TokenStream, item: TokenStream) -> TokenStream {
    hopper_args(attr, item)
}

/// Declare which field of a `#[repr(C)]` struct is the dynamic-tail region.
///
/// Attaches to the **struct**, not the field, because stable Rust does not
/// permit `#[proc_macro_attribute]` macros on struct fields. The field name
/// is passed as a string via `field = "<name>"`.
///
/// # Example
///
/// ```ignore
/// #[hopper::dynamic(field = "entries")]
/// #[derive(Clone, Copy)]
/// #[hopper::state]
/// #[repr(C)]
/// pub struct Ledger {
///     pub head: WireU64,
///     pub tail: WireU64,
///     pub entries: DynamicRegion<LedgerEntry>,
/// }
/// ```
#[proc_macro_attribute]
pub fn hopper_dynamic(attr: TokenStream, item: TokenStream) -> TokenStream {
    dynamic::expand(attr.into(), item.into())
        .unwrap_or_else(|e| e.to_compile_error())
        .into()
}

/// Short alias: `#[hopper::dynamic(field = "…")]`.
#[proc_macro_attribute]
pub fn dynamic(attr: TokenStream, item: TokenStream) -> TokenStream {
    hopper_dynamic(attr, item)
}

/// Quasar-style bounded dynamic fields lowered into Hopper's fixed-body +
/// compact-tail account layout.
///
/// Fields annotated with `#[tail(string<N>)]` or `#[tail(vec<T, N>)]`
/// are removed from the fixed body, encoded into a generated `NameTail`, and
/// exposed through generated view / owned editor helpers. `Address` / `Pubkey`
/// vectors keep borrowed-slice views; other `T: TailElement` vectors return
/// `HopperVec<T, N>` values. The account still uses Hopper's canonical
/// `[body][u32 tail_len][tail_payload]` wire format.
///
/// # Example
///
/// ```ignore
/// #[hopper::dynamic_account(disc = 7, version = 1)]
/// pub struct Multisig {
///     pub creator: Address,
///     pub threshold: u8,
///
///     #[tail(string<32>)]
///     pub label: String,
///
///     #[tail(vec<Address, 10>)]
///     pub signers: Vec<Address>,
///
///     #[tail(vec<u16, 10>)]
///     pub weights: Vec<u16>,
/// }
/// ```
#[proc_macro_attribute]
pub fn hopper_dynamic_account(attr: TokenStream, item: TokenStream) -> TokenStream {
    dynamic_account::expand(attr.into(), item.into())
        .unwrap_or_else(|e| e.to_compile_error())
        .into()
}

/// Short alias: `#[hopper::dynamic_account]`.
#[proc_macro_attribute]
pub fn dynamic_account(attr: TokenStream, item: TokenStream) -> TokenStream {
    hopper_dynamic_account(attr, item)
}

/// Mark a `pub const` so it is surfaced in the Anchor IDL `"constants"`
/// array.
///
/// Anchor-compatible surface for `#[constant]`. The original constant is
/// preserved unchanged; alongside it a hidden
/// `__HOPPER_CONST_<NAME>: hopper_schema::ConstantDescriptor` sibling
/// is emitted, capturing the stringified type and initializer
/// expression. Collect the descriptors into a slice and hand it to
/// `hopper_schema::anchor_idl::AnchorIdlWithConstants` (or
/// `hopper_schema::anchor_idl::AnchorIdlFromManifestWithConstants`) when
/// emitting the IDL.
///
/// # Example
///
/// ```ignore
/// #[hopper::constant]
/// pub const MAX_DEPOSIT: u64 = 1_000_000;
///
/// // A hidden sibling const is emitted:
/// // pub const __HOPPER_CONST_MAX_DEPOSIT: ConstantDescriptor = ...;
///
/// pub const PROGRAM_CONSTANTS: &[ConstantDescriptor] = &[__HOPPER_CONST_MAX_DEPOSIT];
/// ```
#[proc_macro_attribute]
pub fn hopper_constant(attr: TokenStream, item: TokenStream) -> TokenStream {
    constant::expand(attr.into(), item.into())
        .unwrap_or_else(|e| e.to_compile_error())
        .into()
}

/// Short alias: `#[hopper::constant]`.
#[proc_macro_attribute]
pub fn constant(attr: TokenStream, item: TokenStream) -> TokenStream {
    hopper_constant(attr, item)
}
