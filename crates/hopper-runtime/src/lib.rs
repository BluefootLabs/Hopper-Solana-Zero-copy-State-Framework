//! Hopper Runtime -- canonical semantic runtime surface.
//!
//! Hopper Runtime owns the public rules, validation, typed loading, CPI
//! semantics, and execution context that authored Hopper code targets.
//! Hopper Native owns the raw execution boundary.

#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]
// The backend `AccountView` is `Copy` only under the `copy` feature. The
// `.clone()` in our manual `Clone` impl is required in the default lane, so we
// silence `clone_on_copy` only in the lane where the type is actually `Copy`.
#![cfg_attr(feature = "copy", allow(clippy::clone_on_copy))]

#[cfg(any(
    test,
    feature = "thread-local-registry",
    all(not(target_os = "solana"), feature = "validation-diagnostics")
))]
extern crate std;

// As in `hopper-native`: the host arms of this crate (a CPI that only
// validates, for one) must not be built for the upstream BPF target.
#[cfg(all(target_arch = "bpf", not(target_os = "solana")))]
compile_error!(
    "Hopper selects its on-chain code with `target_os = \"solana\"`. Build with `cargo build-sbf`; \
     the upstream `bpfel-unknown-none` target is not supported."
);

#[doc(hidden)]
pub mod native_boundary;

pub mod account;
pub mod account_wrappers;
pub mod address;
pub mod audit;
pub mod behavior;
pub mod borrow;
pub(crate) mod borrow_registry;
pub mod borsh;
pub mod bounded_slice;
pub mod bounded_str;
#[cfg(any(test, feature = "check-logs"))]
pub mod check_log;
pub mod choice;
pub mod compact;
#[cfg(any(not(target_os = "solana"), feature = "remaining-compute-units-syscall"))]
pub mod compute;
pub mod cpi;
pub mod cpi_event;
pub mod crank;
pub mod crypto;
#[cfg(all(not(target_os = "solana"), feature = "validation-diagnostics"))]
pub mod diagnostics;
pub mod dyn_cpi;
pub mod error;
pub mod field_map;
pub mod foreign;
pub mod group;
pub mod interop;
pub mod lamports;
pub mod lazy;
pub mod log;
pub mod memory;
pub mod migrate;
pub mod pod;
pub mod policy;
pub mod proof;
pub mod ref_only;
pub mod result;
pub mod segment;
pub mod tail;
pub mod transient;
pub mod utils;
pub mod zerocopy;
// Re-export the sealed marker module at the crate root so macro
// codegen can address it as `::hopper_runtime::__sealed::...`. It's
// doc-hidden because it is the sealed enforcement surface,
// not a normal-user-facing API.
#[doc(hidden)]
pub use zerocopy::__sealed;
pub mod context;
pub mod enum_byte;
pub mod instruction;
pub mod ix;
pub mod layout;
pub mod option_byte;
pub mod pda;
#[cfg(test)]
mod pda_host_tests;
pub mod remaining;
pub mod rent;
pub mod return_data;
pub mod rollup;
pub mod segment_borrow;
pub mod segment_lease;
pub mod syscall;
pub mod syscalls;
pub mod system;
pub mod token;
pub mod token_2022_ext;
pub mod token_2022_ix;
pub mod token_account;
pub mod token_admin;
pub mod token_batch;
pub mod token_confidential_ix;
#[cfg(test)]
mod token_differential_tests;
pub mod token_metadata_ix;
pub mod token_mint;
#[cfg(test)]
mod unsafe_site_tests;
pub mod write_policy;

pub use account::AccountView;
pub use account_wrappers::{
    Account, InitAccount, Interface, InterfaceAccount, InterfaceAccountLayout,
    InterfaceAccountResolve, InterfaceSpec, Program, ProgramId, Signer as HopperSigner, State,
    StateMut, SystemAccount, SystemId, Token2022Id, TokenId, TokenPrograms, UncheckedAccount,
};
pub use address::Address;
pub use audit::{AccountAudit, DuplicateAccount};
pub use behavior::{BehaviorChecked, BehaviorWrite, HopperBehavior};
pub use borrow::{Ref, RefMut};
pub use borsh::{BorshArray, BorshReader, BorshSeq, BorshSeqIter, BorshView};
pub use bounded_slice::BoundedSlice;
pub use bounded_str::{parse_str_exact, parse_str_prefix, BoundedStr, MAX_STR_ARG_LEN};
pub use choice::{
    check_choice_flags, choice_meta, choose_for_field, AccountChoice, ChoiceArm, ChoiceKey,
    ChoiceVariant, OneOf,
};
pub use compact::{CompactDynamicLayout, CompactLayout, COMPACT_BODY_OFFSET};
#[cfg(any(not(target_os = "solana"), feature = "remaining-compute-units-syscall"))]
pub use compute::{check_compute_units, remaining_compute_units, require_compute_units};
pub use context::{Context, ScopedContext};
pub use cpi::{invoke, invoke_checked, invoke_signed, invoke_signed_checked};
#[cfg(feature = "crypto-big-mod-exp")]
pub use crypto::big_mod_exp;
#[cfg(feature = "crypto-bn254")]
pub use crypto::{
    alt_bn128_add, alt_bn128_g1_addition_be, alt_bn128_g1_compress_be, alt_bn128_g1_decompress_be,
    alt_bn128_g1_multiplication_be, alt_bn128_g2_compress_be, alt_bn128_g2_decompress_be,
    alt_bn128_mul, alt_bn128_pairing, alt_bn128_pairing_be,
};
pub use crypto::{
    blake3, blake3_single, keccak256, keccak256_single, recover_ethereum_address,
    secp256k1_recover, sha256, sha256_single,
};
#[cfg(feature = "crypto-curve")]
pub use crypto::{curve_group_add, curve_group_mul, curve_group_sub, curve_multiscalar_mul};
#[cfg(feature = "crypto-poseidon")]
pub use crypto::{poseidon_bn254_x5, poseidon_hash, poseidon_hashv};
pub use error::ProgramError;
pub use field_map::{FieldInfo, FieldMap};
pub use foreign::{
    ExplainExternal, ExternalAccount, ExternalBytes, ExternalChecked, ExternalExplainSink,
    ExternalLens, ExternalLensValue, ExternalOverlay, ExternalProof, ExternalResolve,
    ExternalZeroCopy, ForeignLens, ForeignManifest,
};
pub use group::{AccountGroup, GroupAccount, GroupKeys, InTurn, Rest, RestKeys};
pub use interop::TransparentAddress;
pub use lamports::transfer_lamports;
pub use lazy::LazyContext;
#[cfg(not(target_os = "solana"))]
pub use migrate::RevisionSnapshot;
pub use migrate::{
    apply_pending_migrations, ensure_fits_with_rent, migrate_layout, migrate_layout_resizing,
    validate_header_for_epoch_migration, LayoutMigration, MigrationEdge, OpenRevision, OriginSeeds,
    Revision, RevisionBody, SharedRevision, SignerSeed, SignerTail,
};
pub use policy::{HopperInstructionPolicy, HopperProgramPolicy, HopperProgramProfile};
pub use proof::{
    AccountProof, ExecutableChecked, HasOneChecked, LayoutChecked, OwnerChecked, SeedsChecked,
    SignerChecked, TokenExtensionsChecked, Unchecked, WritableChecked,
};
pub use ref_only::HopperRefOnly;
pub use remaining::{
    RemainingAccountViews, RemainingAccounts, RemainingError, RemainingExternalAccounts,
    RemainingGroup, RemainingLazy, RemainingLazySlot, RemainingMode, RemainingSigners,
    RemainingTyped, MAX_REMAINING_ACCOUNTS,
};
pub use return_data::{get_return_data, set_return_data, try_set_return_data, ReturnData};
pub use tail::{
    borrow_address_slice, borrow_bounded_str, read_tail, read_tail_len, replace_tail_field,
    seq_capacity_for, seq_region_bytes_for, tail_capacity, tail_payload, vec_field_extent,
    write_tail, write_tail_payload, BoundedString, BoundedVec, HopperString, HopperVec, SeqElement,
    SeqTailRead, SeqTailWrite, TailBytes, TailCodec, TailElement, TailSeq, TailSeqIter, TailSeqMut,
    TailStr, SEQ_LEN_PREFIX,
};

/// Compose a layout's `LayoutMigration::MIGRATIONS` chain from a list
/// of `#[hopper::migrate]`-emitted edge constants.
///
/// ```ignore
/// #[hopper::migrate(from = 1, to = 2)]
/// pub fn vault_v1_to_v2(body: &mut [u8]) -> ProgramResult { Ok(()) }
///
/// hopper::layout_migrations! {
///     Vault = [VAULT_V1_TO_V2_EDGE, VAULT_V2_TO_V3_EDGE],
/// }
/// ```
///
/// Emits `impl LayoutMigration for Vault { const MIGRATIONS = .. }`.
/// Each list entry must evaluate to a
/// [`MigrationEdge`](crate::migrate::MigrationEdge). typically the
/// `<UPPER_SNAKE_FN_NAME>_EDGE` constant that
/// `#[hopper::migrate]` emits alongside each migration function.
/// Chain continuity (every adjacent pair must satisfy
/// `a.to_epoch == b.from_epoch`) is enforced at runtime by
/// [`apply_pending_migrations`].
#[macro_export]
macro_rules! layout_migrations {
    ( $layout:ty = [ $( $edge:expr ),+ $(,)? ] $(,)? ) => {
        impl $crate::migrate::LayoutMigration for $layout {
            const MIGRATIONS: &'static [$crate::migrate::MigrationEdge] = &[
                $( $edge ),+
            ];
        }
    };
}
pub use enum_byte::{EnumByte, UnitEnum};
pub use instruction::CpiAccount;
pub use instruction::{
    InstructionAccount, InstructionView, Seed, Signer, StoredAccountMeta, StoredInstruction,
};
pub use layout::{HopperHeader, LayoutContract, LayoutInfo};
pub use option_byte::OptionByte;
pub use pod::{bytes_of, bytes_of_slice, read_unaligned_value, Pod, ValuePod, Zeroable};
pub use result::ProgramResult;
pub use segment::{
    FieldCapability, Segment, TypedSegment, FIELD_POLICY_AUTHORITY_GATED,
    FIELD_POLICY_CHECKED_MATH, FIELD_POLICY_IMMUTABLE_AFTER_INIT, FIELD_ROLE_AUTHORITY,
    FIELD_ROLE_BALANCE, FIELD_ROLE_DATA, FIELD_ROLE_VERSION,
};
pub use segment_borrow::{AccessKind, SegmentBorrow, SegmentBorrowGuard, SegmentBorrowRegistry};
pub use segment_lease::{SegRef, SegRefMut, SegmentLease, SegmentsMut};
pub use write_policy::{
    ParametricWriteRange, WritePolicy, WriteRange, WRITE_POLICY_VIOLATION_PAGE,
};
pub use zerocopy::{AccountLayout, WireLayout, ZeroCopy};

pub const MAX_TX_ACCOUNTS: usize = native_boundary::BACKEND_MAX_TX_ACCOUNTS;
pub const SUCCESS: u64 = native_boundary::BACKEND_SUCCESS;

#[doc(hidden)]
pub use hopper_native as __hopper_native;
pub use hopper_native::sha256;

#[doc(hidden)]
pub use hopper_native::address::decode_base58_32 as __decode_base58_32;

/// Compile-time base58 address literal.
#[macro_export]
macro_rules! address {
    ( $literal:literal ) => {
        const { $crate::Address::new_from_array($crate::__decode_base58_32($literal)) }
    };
    ( $literal:expr ) => {
        $crate::Address::new_from_array($crate::__decode_base58_32($literal))
    };
}

/// Declare a program's on-chain id, mirroring the `declare_id!` convention
/// every other Solana framework ships (Anchor, Pinocchio, Quasar).
///
/// Expands to a `pub const ID: Address` decoded at compile time, a
/// `pub const fn id() -> Address` accessor, and a `pub fn check_id(&Address)
/// -> bool` guard. Programs that pin their own id for self-PDA derivation,
/// CPI-guard checks, or `require_keys_eq!(program.key(), &crate::ID)` use this
/// instead of hand-rolling an [`address!`] constant.
///
/// ```ignore
/// hopper::declare_id!("D8UGWDX5QRwEkKs2J9Sweabf4zd6hzdLqv7CB11SF91F");
/// assert!(crate::check_id(&crate::ID));
/// ```
#[macro_export]
macro_rules! declare_id {
    ( $literal:expr ) => {
        /// The program's on-chain address, decoded at compile time.
        pub const ID: $crate::Address = $crate::address!($literal);

        /// Return the program's declared id.
        #[inline]
        pub const fn id() -> $crate::Address {
            ID
        }

        /// Return true if `other` equals the declared program id.
        #[inline]
        pub fn check_id(other: &$crate::Address) -> bool {
            *other == ID
        }
    };
}

/// A program-derived address evaluated at compile time:
/// `const_pda!(PROGRAM_ID, [seed, ...], bump)` is
/// [`pda::const_program_address`] with the seed list spelled inline (each
/// seed anything that casts to `&[u8]`: a byte-string literal, an
/// `Address::as_array()`, a `&[u8; N]`). See that function for the bump
/// contract and the soundness note.
///
/// ```ignore
/// hopper::declare_id!("F4Um7PWsnZfN7y8WFzu1aPYJwqGduJTa4zuCGY9EUqMy");
/// pub const VAULT: hopper::Address = hopper::const_pda!(ID, [b"vault", ID.as_array()], 255);
/// ```
#[macro_export]
macro_rules! const_pda {
    ( $program_id:expr, [ $( $seed:expr ),* $(,)? ], $bump:expr ) => {
        $crate::pda::const_program_address(&$program_id, &[ $( $seed as &[u8] ),* ], $bump)
    };
}

/// Early-return with an error if the condition is false.
#[macro_export]
macro_rules! require {
    ( $cond:expr, $err:expr ) => {
        if !($cond) {
            $crate::__hopper_refused!(::core::stringify!($cond));
            return Err($err);
        }
    };
    ( $cond:expr ) => {
        if !($cond) {
            $crate::__hopper_refused!(::core::stringify!($cond));
            return Err($crate::ProgramError::InvalidArgument);
        }
    };
}

/// Assert two values are equal, returning an error on mismatch.
#[macro_export]
macro_rules! require_eq {
    ( $left:expr, $right:expr, $err:expr ) => {
        if ($left) != ($right) {
            $crate::__hopper_refused!(
                ::core::stringify!($left),
                " == ",
                ::core::stringify!($right)
            );
            return Err($err);
        }
    };
    ( $left:expr, $right:expr ) => {
        if ($left) != ($right) {
            $crate::__hopper_refused!(
                ::core::stringify!($left),
                " == ",
                ::core::stringify!($right)
            );
            return Err($crate::ProgramError::InvalidArgument);
        }
    };
}

/// Assert two values are not equal. Early-returns with the supplied
/// error on match (or `ProgramError::InvalidArgument` in the short
/// form). Symmetric with [`require_eq!`].
#[macro_export]
macro_rules! require_neq {
    ( $left:expr, $right:expr, $err:expr ) => {
        if ($left) == ($right) {
            $crate::__hopper_refused!(
                ::core::stringify!($left),
                " != ",
                ::core::stringify!($right)
            );
            return Err($err);
        }
    };
    ( $left:expr, $right:expr ) => {
        if ($left) == ($right) {
            $crate::__hopper_refused!(
                ::core::stringify!($left),
                " != ",
                ::core::stringify!($right)
            );
            return Err($crate::ProgramError::InvalidArgument);
        }
    };
}

/// Assert two public keys (or any byte slices convertible via
/// [`AsRef<[u8; 32]>`]) are equal. Narrower than [`require_eq!`] but
/// matches the ergonomic spelling ecosystem migrators coming from
/// Anchor / Jiminy are familiar with.
///
/// ```ignore
/// hopper::require_keys_eq!(
///     vault.authority,
///     ctx.signer.address(),
///     ProgramError::InvalidAccountData,
/// );
/// ```
#[macro_export]
macro_rules! require_keys_eq {
    ( $left:expr, $right:expr, $err:expr ) => {
        if !$crate::address::keys_eq(
            ::core::convert::AsRef::<[u8; 32]>::as_ref(&$left),
            ::core::convert::AsRef::<[u8; 32]>::as_ref(&$right),
        ) {
            $crate::__hopper_refused!(
                ::core::stringify!($left),
                " == ",
                ::core::stringify!($right)
            );
            return Err($err);
        }
    };
    ( $left:expr, $right:expr ) => {
        if !$crate::address::keys_eq(
            ::core::convert::AsRef::<[u8; 32]>::as_ref(&$left),
            ::core::convert::AsRef::<[u8; 32]>::as_ref(&$right),
        ) {
            $crate::__hopper_refused!(
                ::core::stringify!($left),
                " == ",
                ::core::stringify!($right)
            );
            return Err($crate::ProgramError::InvalidAccountData);
        }
    };
}

/// Assert two public keys are *not* equal. Used for pinning distinct
/// accounts (authority != user, source != destination). Same coercion
/// and error semantics as [`require_keys_eq!`].
#[macro_export]
macro_rules! require_keys_neq {
    ( $left:expr, $right:expr, $err:expr ) => {
        if $crate::address::keys_eq(
            ::core::convert::AsRef::<[u8; 32]>::as_ref(&$left),
            ::core::convert::AsRef::<[u8; 32]>::as_ref(&$right),
        ) {
            $crate::__hopper_refused!(
                ::core::stringify!($left),
                " != ",
                ::core::stringify!($right)
            );
            return Err($err);
        }
    };
    ( $left:expr, $right:expr ) => {
        if $crate::address::keys_eq(
            ::core::convert::AsRef::<[u8; 32]>::as_ref(&$left),
            ::core::convert::AsRef::<[u8; 32]>::as_ref(&$right),
        ) {
            $crate::__hopper_refused!(
                ::core::stringify!($left),
                " != ",
                ::core::stringify!($right)
            );
            return Err($crate::ProgramError::InvalidAccountData);
        }
    };
}

/// Assert `left >= right`, returning the supplied error on underrun.
/// Useful for lamport / balance checks.
#[macro_export]
macro_rules! require_gte {
    ( $left:expr, $right:expr, $err:expr ) => {
        if !($left >= $right) {
            $crate::__hopper_refused!(
                ::core::stringify!($left),
                " >= ",
                ::core::stringify!($right)
            );
            return Err($err);
        }
    };
    ( $left:expr, $right:expr ) => {
        if !($left >= $right) {
            $crate::__hopper_refused!(
                ::core::stringify!($left),
                " >= ",
                ::core::stringify!($right)
            );
            return Err($crate::ProgramError::InsufficientFunds);
        }
    };
}

/// Assert `left > right` strictly.
#[macro_export]
macro_rules! require_gt {
    ( $left:expr, $right:expr, $err:expr ) => {
        if !($left > $right) {
            $crate::__hopper_refused!(::core::stringify!($left), " > ", ::core::stringify!($right));
            return Err($err);
        }
    };
    ( $left:expr, $right:expr ) => {
        if !($left > $right) {
            $crate::__hopper_refused!(::core::stringify!($left), " > ", ::core::stringify!($right));
            return Err($crate::ProgramError::InvalidArgument);
        }
    };
}

/// Assert `left < right` strictly. Anchor-parity sibling of
/// [`require_gt!`]. Default error is `ProgramError::InvalidArgument`
/// because a failed ordering check most often flags a bad user input.
#[macro_export]
macro_rules! require_lt {
    ( $left:expr, $right:expr, $err:expr ) => {
        if !($left < $right) {
            $crate::__hopper_refused!(::core::stringify!($left), " < ", ::core::stringify!($right));
            return Err($err);
        }
    };
    ( $left:expr, $right:expr ) => {
        if !($left < $right) {
            $crate::__hopper_refused!(::core::stringify!($left), " < ", ::core::stringify!($right));
            return Err($crate::ProgramError::InvalidArgument);
        }
    };
}

/// Assert `left <= right`. Anchor-parity sibling of [`require_gte!`].
#[macro_export]
macro_rules! require_lte {
    ( $left:expr, $right:expr, $err:expr ) => {
        if !($left <= $right) {
            $crate::__hopper_refused!(
                ::core::stringify!($left),
                " <= ",
                ::core::stringify!($right)
            );
            return Err($err);
        }
    };
    ( $left:expr, $right:expr ) => {
        if !($left <= $right) {
            $crate::__hopper_refused!(
                ::core::stringify!($left),
                " <= ",
                ::core::stringify!($right)
            );
            return Err($crate::ProgramError::InvalidArgument);
        }
    };
}

/// Return an error immediately. Parallel to Anchor's `err!`.
///
/// The macro expands to a bare `return Err(...)`, so the call site
/// reads like a control-flow keyword rather than an expression. The
/// argument is evaluated as an expression so either a Hopper-generated
/// error code or a raw `ProgramError` works.
///
/// ```ignore
/// if amount == 0 {
///     return err!(VaultError::ZeroDeposit);
/// }
/// ```
#[cfg(not(feature = "check-logs"))]
#[macro_export]
macro_rules! err {
    ( $e:expr ) => {
        return ::core::result::Result::Err($crate::ProgramError::from($e))
    };
}

/// [`err!`] under `check-logs`: the same return, after a line that says
/// where it stands and which error it is.
#[cfg(feature = "check-logs")]
#[macro_export]
macro_rules! err {
    ( $e:expr ) => {
        return ::core::result::Result::Err({
            $crate::__hopper_refused!(::core::stringify!($e));
            $crate::ProgramError::from($e)
        })
    };
}

/// Alias for [`err!`]. Anchor-style spelling for ported code. Functionally
/// identical.
#[cfg(not(feature = "check-logs"))]
#[macro_export]
macro_rules! error {
    ( $e:expr ) => {
        return ::core::result::Result::Err($crate::ProgramError::from($e))
    };
}

/// [`error!`] under `check-logs`: the same return, after a line that says
/// where it stands and which error it is.
#[cfg(feature = "check-logs")]
#[macro_export]
macro_rules! error {
    ( $e:expr ) => {
        return ::core::result::Result::Err({
            $crate::__hopper_refused!(::core::stringify!($e));
            $crate::ProgramError::from($e)
        })
    };
}

/// Auditable raw-pointer boundary.
///
/// Wraps a block that needs `unsafe` in a named Hopper macro so an
/// auditor can grep `hopper_unsafe_region!` and find every raw
/// reinterpretation in the tree with one command. The macro expands
/// to a plain `unsafe { ... }` block: zero runtime cost, identical
/// codegen, but the invocation site is nameable and documented.
///
/// Usage:
///
/// ```ignore
/// let cleared = hopper::hopper_unsafe_region!("clear rewards via raw ptr", {
///     let ptr = ctx.as_mut_ptr(0)?;
///     (ptr.add(24) as *mut u64).write_unaligned(0);
///     0u64
/// });
/// ```
///
/// The label is a compile-time string literal. It is discarded by
/// the expansion but serves as inline documentation an auditor
/// reads alongside the `unsafe` body.
#[macro_export]
macro_rules! hopper_unsafe_region {
    ( $label:literal, $body:block ) => {{
        // The label is a compile-time string literal, captured so it
        // surfaces in `cargo expand` output and can be grep'd out of
        // the expanded tree the same way as the macro name.
        const _HOPPER_UNSAFE_REGION_LABEL: &str = $label;
        #[allow(unused_unsafe)]
        // SAFETY: This macro marks a region the caller has labelled and
        // reviewed; the justification for `$body` is written at the call
        // site.
        unsafe {
            $body
        }
    }};
}

/// Backend-neutral logging macro. A formatted message is built in a
/// 256-byte stack buffer; a longer one is cut at the last whole
/// character that fits.
#[macro_export]
macro_rules! msg {
    ( $literal:expr ) => {{
        $crate::log::log($literal);
    }};
    ( $fmt:expr, $($arg:tt)* ) => {{
        #[cfg(target_os = "solana")]
        {
            use core::fmt::Write;
            let mut buf = [0u8; 256];
            let mut wrapper = $crate::log::StackWriter::new(&mut buf);
            let _ = write!(wrapper, $fmt, $($arg)*);
            $crate::log::log(wrapper.as_str());
        }
        #[cfg(not(target_os = "solana"))]
        {
            let _ = ($fmt, $($arg)*);
        }
    }};
}

/// Emit a Hopper event via self-CPI for reliable indexing, the
/// manual-wiring form.
///
/// Most programs should not call this directly: `#[hopper::context(event_cpi)]`
/// plus `ctx.emit_event_cpi(&event)` wires the same emission (accounts,
/// bump, sink) with zero hand-written plumbing. Reach for this macro
/// only when the context macro is out of the picture (raw handlers,
/// hand-rolled account handling, a custom sink).
///
/// Wraps [`cpi_event::encode_event_cpi`] and a call into the active
/// backend's `invoke_signed` so indexers see the event as an inner
/// instruction in the transaction metadata. Log output is size-capped; inner
/// instructions are retained. Anchor's `emit_cpi!` solves the same problem
/// with the same trick; Hopper's lives in pure Rust so it works under
/// `no_std` and any of the three backends, and its wire format is
/// 3 bytes of overhead (2-byte marker + 1-byte tag) against Anchor's 16
/// (8-byte instruction tag + 8-byte event discriminator).
///
/// ## Required program plumbing (manual form only)
///
/// The caller must declare a sentinel handler so the dispatcher routes
/// the self-CPI somewhere, and should authenticate it rather than
/// no-op, or forged events become possible:
///
/// ```ignore
/// #[instruction(discriminator = [0xE0, 0x1E])]
/// fn __hopper_event_sink(ctx: &mut Context<'_>) -> ProgramResult {
///     hopper_runtime::cpi_event::handle_event_sink(ctx, ctx.instruction_data())
/// }
/// ```
///
/// And a PDA account seeded with [`cpi_event::EVENT_AUTHORITY_SEED`]
/// (`b"__hopper_event_authority"`) so the CPI has a signer, plus the
/// program's own account in the instruction so the runtime can resolve
/// the self-CPI target.
///
/// ## Usage
///
/// ```ignore
/// hopper_emit_cpi!(
///     ctx.program_id(),
///     event_authority: &AccountView,
///     event_authority_bump: u8,
///     Deposited { amount, depositor }
/// );
/// ```
///
/// `$event` must be a `#[hopper::event]` type (anything implementing
/// [`cpi_event::CpiEvent`]). Expands to: build instruction bytes,
/// invoke_signed with the event_authority PDA as the signer. One CPI,
/// bounded stack allocation, zero heap.
#[macro_export]
macro_rules! hopper_emit_cpi {
    ( $program_id:expr, $event_authority:expr, $bump:expr, $event:expr ) => {{
        // Build the wire format into a stack buffer. MAX_EVENT_PAYLOAD
        // (512) bytes fits every sensibly-sized event; callers with
        // larger events should grow the buffer at the call site or use
        // `emit!` with the log-based path.
        let __ev = $event;
        // The stack buffer below holds MAX_EVENT_PAYLOAD bytes; an event
        // that cannot fit fails here at compile time instead of at every
        // emit.
        $crate::cpi_event::assert_event_fits(&__ev);
        let __tag: u8 = $crate::cpi_event::CpiEvent::tag(&__ev);
        let __payload: &[u8] = $crate::cpi_event::CpiEvent::payload_bytes(&__ev);
        let mut __buf = [0u8; 2 + 1 + $crate::cpi_event::MAX_EVENT_PAYLOAD];
        let __n = $crate::cpi_event::encode_event_cpi(__tag, __payload, &mut __buf[..])
            .ok_or($crate::ProgramError::InvalidInstructionData)?;
        // Signer seeds for the event-authority PDA. The caller
        // derived and cached `$bump` so this is a stored-bump CPI.
        let __bump_byte: [u8; 1] = [$bump];
        let __seed_slices: [&[u8]; 2] = [$crate::cpi_event::EVENT_AUTHORITY_SEED, &__bump_byte[..]];
        $crate::cpi_event::invoke_event_cpi(
            $program_id,
            $event_authority,
            &__buf[..__n],
            &__seed_slices[..],
        )?;
    }};
}

/// Cheap structured logging for hot handlers.
///
/// `hopper_log!` is the compute-unit-aware sibling of [`msg!`]. It
/// dispatches to the backend's native log syscall with no format
/// machinery, no stack buffer, and no UTF-8 formatting pass. The
/// tradeoff: fewer ergonomics, predictable CU.
///
/// Forms:
///
/// - `hopper_log!("static message")` - one `sol_log_` syscall.
/// - `hopper_log!(my_str_slice)` - same, but for runtime `&str` values.
/// - `hopper_log!("label:", u64_value)` - one `sol_log_` plus one
///   `sol_log_64_`. Five `u64` slots (the `sol_log_64_` ABI) are
///   populated left-to-right and the rest zero.
/// - `hopper_log!("label:", a, b)` through `hopper_log!("label:", a, b, c, d, e)` -
///   same pattern; up to five integer values per call.
///
/// Reach for `msg!` when you need `{}`-style formatting. Reach for
/// `hopper_log!` when you are paying for every CU and you already
/// know the shape of the data.
#[macro_export]
macro_rules! hopper_log {
    // One label + 1..=5 integer values. Each integer is cast to `u64`
    // at the call site so callers do not need to sprinkle `as u64`.
    ($label:expr, $a:expr) => {{
        $crate::log::log($label);
        $crate::log::log_64($a as u64, 0, 0, 0, 0);
    }};
    ($label:expr, $a:expr, $b:expr) => {{
        $crate::log::log($label);
        $crate::log::log_64($a as u64, $b as u64, 0, 0, 0);
    }};
    ($label:expr, $a:expr, $b:expr, $c:expr) => {{
        $crate::log::log($label);
        $crate::log::log_64($a as u64, $b as u64, $c as u64, 0, 0);
    }};
    ($label:expr, $a:expr, $b:expr, $c:expr, $d:expr) => {{
        $crate::log::log($label);
        $crate::log::log_64($a as u64, $b as u64, $c as u64, $d as u64, 0);
    }};
    ($label:expr, $a:expr, $b:expr, $c:expr, $d:expr, $e:expr) => {{
        $crate::log::log($label);
        $crate::log::log_64($a as u64, $b as u64, $c as u64, $d as u64, $e as u64);
    }};
    // Bare message. Uses the one-argument `log::log` syscall.
    ($msg:expr) => {{
        $crate::log::log($msg);
    }};
}

/// Declare the explicit Hopper runtime entrypoint bridge.
///
/// This is Hopper's direct runtime entrypoint over Solana account memory.
#[macro_export]
macro_rules! hopper_entrypoint {
    ( $process_instruction:expr ) => {
        $crate::hopper_entrypoint!($process_instruction, { $crate::MAX_TX_ACCOUNTS });
    };
    ( $process_instruction:expr, $maximum:expr ) => {
        $crate::__hopper_scan_entrypoint!([
            /// # Safety
            /// The Solana loader must supply a complete, aligned invocation buffer.
            #[no_mangle]
            pub unsafe extern "C" fn entrypoint
        ], result, $process_instruction, $maximum);
    };
}

/// Emit the same loader walk for a public entry or a private fallback.
#[doc(hidden)]
#[macro_export]
macro_rules! __hopper_scan_entrypoint {
    (@return result, $call:expr) => {
        match $call {
            Ok(()) => $crate::__hopper_native::SUCCESS,
            Err(error) => error.into(),
        }
    };
    (@return code, $call:expr) => { $call };
    ([$($signature:tt)*], $mode:ident, $process_instruction:expr, $maximum:expr) => {
        $($signature)* (input: *mut u8) -> u64 {
            const UNINIT: core::mem::MaybeUninit<$crate::__hopper_native::AccountView<'static>> =
                core::mem::MaybeUninit::<$crate::__hopper_native::AccountView<'static>>::uninit();
            let mut accounts = [UNINIT; $maximum];

            // SAFETY: `input` is the loader's input buffer (the entrypoint's
            // contract) and `accounts` has `$maximum` slots, the bound the
            // parser is given.
            let (program_id, count, instruction_data) = unsafe {
                $crate::__hopper_native::raw_input::deserialize_accounts::<$maximum>(
                    input,
                    &mut accounts,
                )
            };

            // SAFETY: The native and runtime `Address` are both
            // `#[repr(transparent)]` over `[u8; 32]`.
            let hopper_program_id = unsafe {
                &*(program_id as *const $crate::__hopper_native::Address as *const $crate::Address)
            };
            // SAFETY: The parser initialized the first `count` slots, and the
            // runtime `AccountView` is `#[repr(transparent)]` over the native
            // one (its size and alignment are asserted where it is defined).
            let hopper_accounts = unsafe {
                core::slice::from_raw_parts(
                    accounts.as_ptr() as *const $crate::AccountView<'_>,
                    count,
                )
            };

            $crate::__hopper_scan_entrypoint!(@return $mode,
                $process_instruction(hopper_program_id, hopper_accounts, instruction_data)
            )
        }
    };
}

/// Declare the canonical Hopper program entrypoint.
#[macro_export]
macro_rules! program_entrypoint {
    ( $process_instruction:expr ) => {
        $crate::hopper_entrypoint!($process_instruction);
    };
    ( $process_instruction:expr, $maximum:expr ) => {
        $crate::hopper_entrypoint!($process_instruction, $maximum);
    };
}

/// Declare the fast two-argument Hopper entrypoint.
///
/// Uses the SVM's second register (`r2`) to receive instruction data
/// directly under [SIMD-0321], whose gate is active on all public
/// clusters (mainnet-beta since 2026-04-01). Post the 2026-07-07 fused
/// single-pass walk this is CU-neutral (+/- 2, measured 2026-07-21) on
/// programs whose accounts fit the declared maximum, the fused scanner
/// already banks the old "~30-40 CU" saving; so the feature stays
/// opt-in; it is the foundation of the SIMD-0449 table path.
///
/// Without the `simd-0321` cargo feature this macro expands to the
/// standard scanning entrypoint, identical semantics, sound everywhere
/// today. With the feature it expands to the two-argument form, which
/// null-checks `r2` and falls back to the scanning parse as defense in
/// depth.
///
/// [SIMD-0321]: https://github.com/solana-foundation/solana-improvement-documents/blob/main/proposals/0321-vm-r2-instruction-data-pointer.md
#[cfg(feature = "simd-0321")]
#[macro_export]
macro_rules! hopper_fast_entrypoint {
    ( $process_instruction:expr ) => {
        $crate::hopper_fast_entrypoint!($process_instruction, { $crate::MAX_TX_ACCOUNTS });
    };
    ( $process_instruction:expr, $maximum:expr ) => {
        /// # Safety
        ///
        /// Called by the Solana runtime; `input` is a valid BPF input buffer.
        /// When SIMD-0321 is active, `ix_data` points to the instruction data
        /// with its u64 length stored at offset -8; when it is not active the
        /// register is zero and the scanning fallback is taken.
        #[no_mangle]
        pub unsafe extern "C" fn entrypoint(input: *mut u8, ix_data: *const u8) -> u64 {
            const UNINIT: core::mem::MaybeUninit<$crate::__hopper_native::AccountView> =
                core::mem::MaybeUninit::<$crate::__hopper_native::AccountView>::uninit();
            let mut accounts = [UNINIT; $maximum];

            let (program_id, count, instruction_data) = if ix_data.is_null() {
                // SIMD-0321 not active on this cluster: r2 is zero. Fall back
                // to the full scanning parse so the program stays correct.
                // SAFETY: `input` is the loader-provided input buffer; the
                // scanning parser owns all bounds/duplicate-marker checks.
                unsafe {
                    $crate::__hopper_native::raw_input::deserialize_accounts::<$maximum>(
                        input,
                        &mut accounts,
                    )
                }
            } else {
                // SAFETY: SIMD-0321 guarantees `ix_data` points at the
                // instruction-data bytes, with the u64 length prefix at
                // `ix_data - 8` and the 32-byte program id after the data.
                let ix_len =
                    unsafe { core::ptr::read_unaligned(ix_data.sub(8) as *const u64) as usize };
                let instruction_data: &'static [u8] =
                    unsafe { core::slice::from_raw_parts(ix_data, ix_len) };
                // SAFETY: program id trails the instruction data per the
                // loader serialization layout; `Address` is a transparent
                // `[u8; 32]`, so a reference into the buffer is valid at any
                // offset and lives as long as the invocation.
                let program_id: &'static $crate::__hopper_native::Address =
                    unsafe { &*(ix_data.add(ix_len) as *const $crate::__hopper_native::Address) };

                if $crate::__hopper_native::raw_input::SIMD_0449_TABLE_ENABLED {
                    // SIMD-0449 build: the accounts are the runtime's
                    // appended, pre-deduplicated pointer table, read in
                    // place below. Nothing is walked or copied here. The
                    // gate is a `const`, so the untaken branch folds away
                    // entirely.
                    // SAFETY: `input` is the loader input buffer.
                    let count = unsafe {
                        $crate::__hopper_native::raw_input::account_table_len::<$maximum>(input)
                    };
                    (program_id, count, instruction_data)
                } else {
                    // SAFETY: `input` is the loader input buffer; account-slot
                    // framing is validated by `deserialize_accounts_fast`.
                    unsafe {
                        $crate::__hopper_native::raw_input::deserialize_accounts_fast::<$maximum>(
                            input,
                            &mut accounts,
                            instruction_data,
                            program_id,
                        )
                    }
                }
            };

            // SAFETY: `Address` is a transparent 32-byte wrapper shared by the
            // native and runtime layers; the reinterpret is layout-identical.
            let hopper_program_id = unsafe {
                &*(program_id as *const $crate::__hopper_native::Address as *const $crate::Address)
            };
            // Where the views are: the loader's table in a `simd-0449`
            // build that was handed `r2`, the array the walk filled otherwise.
            let views: *const $crate::AccountView =
                if $crate::__hopper_native::raw_input::SIMD_0449_TABLE_ENABLED && !ix_data.is_null()
                {
                    // SAFETY: the `simd-0449` feature states that the runtime
                    // serializes the table, and `instruction_data` came from
                    // the `r2` pointer, so the table follows the program id
                    // that trails it.
                    unsafe {
                        $crate::__hopper_native::raw_input::account_table_in_frame::<false>(
                            ix_data,
                            instruction_data,
                        ) as *const $crate::AccountView
                    }
                } else {
                    accounts.as_ptr() as *const $crate::AccountView
                };
            // SAFETY: `views` holds at least `count` views: table entries
            // the loader wrote, or slots the walk initialized. Runtime
            // `AccountView` is repr(transparent) over the native view, which
            // is one record pointer.
            let hopper_accounts = unsafe { core::slice::from_raw_parts(views, count) };

            match $process_instruction(hopper_program_id, hopper_accounts, instruction_data) {
                Ok(()) => $crate::__hopper_native::SUCCESS,
                Err(error) => error.into(),
            }
        }
    };
}

/// Without the `simd-0321` feature the "fast" entrypoint is an alias for
/// the standard scanning entrypoint. The SIMD-0321 gate is live on every
/// public cluster (mainnet-beta 2026-04-01), so the two-argument form is
/// sound to build; it stays opt-in because the r2 path measured CU-neutral
/// against the fused scanning walk for ~368 bytes of extra `.text` (see the
/// `simd-0321` feature note in the workspace `Cargo.toml`). Build with
/// `--features simd-0321` to select the r2 entrypoint.
#[cfg(not(feature = "simd-0321"))]
#[macro_export]
macro_rules! hopper_fast_entrypoint {
    ( $process_instruction:expr ) => {
        $crate::hopper_entrypoint!($process_instruction);
    };
    ( $process_instruction:expr, $maximum:expr ) => {
        $crate::hopper_entrypoint!($process_instruction, $maximum);
    };
}

/// The full-account entry for `#[program(split_account_scan = true)]`. On a table-capable runtime
/// the loader provides the account slice. Keep the scanner's scratch array
/// in its own cold frame so the normal entry can inline the program bridge.
#[doc(hidden)]
#[cfg(feature = "simd-0449")]
#[macro_export]
macro_rules! __hopper_split_entrypoint {
    ($process:path, $maximum:expr) => {
        /// # Safety
        /// Solana supplies a valid loader frame and either its instruction
        /// data pointer under SIMD-0321 or a null register on older loaders.
        #[no_mangle]
        pub unsafe extern "C" fn entrypoint(input: *mut u8, ix_data: *const u8) -> u64 {
            if ix_data.is_null() || !$crate::__hopper_native::raw_input::SIMD_0449_TABLE_ENABLED {
                #[inline(never)]
                fn dispatch(id: &$crate::Address, accounts: &[$crate::AccountView<'_>], data: &[u8]) -> u64 {
                    $process(id, accounts, data)
                }
                $crate::__hopper_scan_entrypoint!([#[cold] #[inline(never)] unsafe fn scan], code, dispatch, $maximum);
                // SAFETY: the loader frame is valid, even without an instruction pointer.
                return unsafe { scan(input) };
            }
            // SAFETY: the loader puts the instruction length immediately before
            // the instruction, then the 32-byte program ID and the SIMD-0449
            // account table after it. The feature selects this ABI. AccountView
            // has the native table entry's pointer layout; both Address types
            // are alignment-one byte arrays. The count retains the normal cap.
            let (id, accounts, data) = unsafe {
                let len = ::core::ptr::read_unaligned(ix_data.sub(8).cast::<u64>()) as usize;
                let data = ::core::slice::from_raw_parts(ix_data, len);
                let id = &*ix_data.add(len).cast::<$crate::Address>();
                let count = $crate::__hopper_native::raw_input::account_table_len::<$maximum>(input);
                let table = $crate::__hopper_native::raw_input::account_table_in_frame::<false>(ix_data, data);
                let accounts = ::core::slice::from_raw_parts(table.cast::<$crate::AccountView<'_>>(), count);
                (id, accounts, data)
            };
            $process(id, accounts, data)
        }
    };
}

#[doc(hidden)]
#[cfg(not(feature = "simd-0449"))]
#[macro_export]
macro_rules! __hopper_split_entrypoint {
    ($process:path, $maximum:expr) => {
        const _: () = {
            #[inline(never)]
            fn dispatch(
                id: &$crate::Address,
                accounts: &[$crate::AccountView<'_>],
                data: &[u8],
            ) -> $crate::ProgramResult {
                match $process(id, accounts, data) {
                    0 => Ok(()),
                    code => Err($crate::ProgramError::from(code)),
                }
            }
            $crate::hopper_fast_entrypoint!(dispatch, $maximum);
        };
    };
}

/// Declare the count-exact program entrypoint.
///
/// Reads the discriminator from the SIMD-0321 `r2` instruction-data pointer
/// first, then materializes exactly the matched instruction's declared
/// account bound before dispatching to the helper `#[program]` generated
/// for it. `arms` pairs each one-byte discriminator (optionally with an
/// `if <const>` guard, which folds the arm away when false) with that bound
/// and that helper. Each helper returns the entry's own return code,
/// `SUCCESS` or the mapped error, so the dispatch is the entrypoint's last
/// call. Accounts past the bound are neither materialized nor walked, and
/// there is no transaction-sized pointer table: the entry cost is the
/// declared accounts only. Each helper builds the `Context` (segment
/// borrow registry, write gate, parametric args) in its own frame, exactly
/// as the scanning path builds it, so the parts an instruction never
/// touches cost it nothing.
///
/// The `r2` gate (`5xXZc66h4UdB6Yq7FzdBxBiRAFMMScMLwHxk2QZDaNZL`) is active
/// on mainnet-beta, devnet, and testnet. There is no scanning fallback,
/// which keeps the dual-path code out of the binary, and no test for the
/// pointer: on a runtime that leaves `r2` zero the entrypoint's first read
/// is at an unmapped address and the program faults there. `hopper
/// feature-gate` reports the gate for a target cluster.
///
/// A transaction that passes more accounts than the matched arm's bound is
/// refused with [`ERR_TOO_MANY_ACCOUNTS`] before any account is walked:
/// the extra accounts would never be materialized, and a handler with
/// `#[remaining_accounts(max = N)]` must not run on a truncated list.
///
/// Each arm also names its floor, the accounts the instruction cannot run
/// without. A transaction below the floor is refused with
/// `NotEnoughAccountKeys` in the same range test, so a helper never binds a
/// short account list and does not test the count again. An arm whose floor
/// equals its bound, the usual case, pays one compare for both limits.
#[macro_export]
macro_rules! hopper_exact_entrypoint {
    ( $( ( $disc:literal $( if $guard:expr )?, $floor:expr, $bound:expr, $helper:path $(, $width:expr, $line:literal $(, $from_frame:expr)? )? $(; $owner_words:expr)? ) ),* $(,)? ) => {
        $(
            // The walk materializes at most `MAX_TX_ACCOUNTS` views, so a
            // floor past that could never be met.
            const _: () = assert!(
                $floor <= $bound && $floor <= $crate::MAX_TX_ACCOUNTS,
                "an instruction's account floor exceeds its bound or the transaction maximum"
            );
        )*
        /// # Safety
        ///
        /// Called by the Solana runtime with the loader input in `input` and,
        /// under SIMD-0321, the instruction-data pointer in `ix_data` (length
        /// at `ix_data - 8`, program id after the data).
        #[no_mangle]
        pub unsafe extern "C" fn entrypoint(input: *mut u8, ix_data: *const u8) -> u64 {
            // No test for a null `ix_data`. A runtime that does not pass the
            // pointer leaves the register zero, and the read below is then
            // at an address in no region: the program faults before it has
            // done anything, which is the refusal, without an instruction
            // spent on every call to make it.
            // SAFETY: SIMD-0321 serialization contract, see above.
            let ix_len =
                unsafe { core::ptr::read_unaligned(ix_data.sub(8) as *const u64) as usize };
            // SAFETY: `ix_len` bytes of instruction data start at `ix_data`
            // and live for the whole invocation.
            let instruction_data: &'static [u8] =
                unsafe { core::slice::from_raw_parts(ix_data, ix_len) };
            // SAFETY: the 32-byte program id trails the data; `Address` is a
            // transparent `[u8; 32]` with alignment 1.
            let program_id: &'static $crate::Address =
                unsafe { &*(ix_data.add(ix_len) as *const $crate::Address) };
            // The discriminator is read once, into a register. The account
            // walk stores into the input region, which the compiler cannot
            // prove misses the instruction data, so a second read of the
            // byte after the walk would be a second load.
            // SAFETY: even an empty instruction is immediately followed by
            // the 32-byte program ID. On that input this reads its first
            // byte. Every possible arm refuses empty data before calling a
            // handler; a fixed-width arm already has to check its length.
            const FIXED_PAYLOAD: bool = false $( $( || $width.is_some() )? )*;
            const DEFER_EMPTY: bool = FIXED_PAYLOAD && WIDEST > 1
                && $crate::__hopper_native::raw_input::SIMD_0449_TABLE_ENABLED;
            // Keep error conversion local only on the single-arm, one-view
            // path. Wider programs benefit from the shared cold converter.
            const INLINE_REFUSAL: bool = WIDEST == 1
                && 0usize $(+ { let _ = $disc; if true $(&& $guard)? { 1 } else { 0 } })* == 1;
            const ONLY_ZERO: bool = true $(&& ($disc == 0 $(|| !$guard)?))*;
            let disc = if ONLY_ZERO && WIDEST == 1 {
                // On the wire, the seven high bytes of the little-endian length
                // are followed by the selector. At tag zero the overlapping word
                // is len >> 8, strictly below every positive length. Any other
                // tag sets bit 56 or higher, beyond an SVM input region's size.
                // This checks both conditions with one comparison.
                // SAFETY: the loader supplies the length before ix_data and
                // at least one readable byte after it, even for empty data
                // where the first byte belongs to the trailing program ID.
                let word = unsafe { core::ptr::read_unaligned(ix_data.sub(7).cast::<u64>()) };
                if ix_len as u64 <= u64::from_le(word) {
                    return $crate::__hopper_entry_unknown!(INLINE_REFUSAL);
                }
                0
            } else if DEFER_EMPTY {
                // SAFETY: the program ID follows even when ix_len is zero.
                unsafe { *ix_data }
            } else {
                match instruction_data.first() {
                    Some(&disc) => disc,
                    None => return $crate::__hopper_entry_unknown!(INLINE_REFUSAL),
                }
            };
            // SAFETY: `input` is the loader input, which starts with the
            // account count.
            let total = unsafe { $crate::__hopper_native::raw_input::loader_account_count(input) };
            // An arm whose guard is a false constant is not in the dispatch,
            // so its bound does not count: a program whose live instructions
            // take one account keeps the one-account path below.
            const BOUNDS: &[usize] = &[
                $( $crate::__hopper_live_bound!($bound $(, $guard)?) ),*
            ];
            const WIDEST: usize = $crate::max_account_bound(BOUNDS);
            const UNINIT: core::mem::MaybeUninit<
                $crate::__hopper_native::AccountView<'static>,
            > = core::mem::MaybeUninit::uninit();
            // Each arm tests the count against its own constants and calls
            // its own helper, so nothing about the matched instruction is
            // carried in registers to a shared tail and the call is direct.
            // A guarded arm whose guard is a false constant folds away.
            match disc {
                $( $disc $( if $guard )? => {
                    // The walk materializes at most `MAX_TX_ACCOUNTS` views.
                    // Capping the bound there refuses a longer list in the
                    // range test, where it used to lose its last account,
                    // and keeps the table arm in step with the walk.
                    const BOUND: usize = if $bound > $crate::MAX_TX_ACCOUNTS {
                        $crate::MAX_TX_ACCOUNTS
                    } else {
                        $bound
                    };
                    // Count-exact means exact. Accounts past the arm's bound
                    // are never materialized, so a remaining-accounts handler
                    // handed more than its declared maximum would otherwise
                    // process a silently truncated batch, and a list below
                    // the floor cannot be bound at all.
                    if total < $floor || total > BOUND {
                        if DEFER_EMPTY && ix_len == 0 {
                            return $crate::__hopper_entry_unknown!(INLINE_REFUSAL);
                        }
                        const SPLIT: usize = $crate::refusal_split(BOUND, BOUNDS);
                        return $crate::entry_count_refusal(total > SPLIT);
                    }
                    $(
                        if let ::core::option::Option::Some(payload) = $width {
                            let len = payload + 1;
                            if ix_len != len {
                                if DEFER_EMPTY && ix_len == 0 {
                                    return $crate::__hopper_entry_unknown!(INLINE_REFUSAL);
                                }
                                return $crate::entry_length_refusal($line);
                            }
                            if $crate::__hopper_native::raw_input::SIMD_0449_TABLE_ENABLED
                                && WIDEST > 1 && BOUND == $floor
                            {
                                $(
                                    if $from_frame {
                                        // A shared reference keeps the checked loader fields
                                        // together across the out-of-line creation call.
                                        const LEN: usize = match $width {
                                            ::core::option::Option::Some(n) => n + 1,
                                            ::core::option::Option::None => 0,
                                        };
                                        #[repr(C)]
                                        struct Frame<'a> {
                                            data: [u8; LEN],
                                            id: $crate::Address,
                                            accounts: [$crate::AccountView<'a>; BOUND],
                                        }
                                        const _: () = {
                                            assert!(core::mem::align_of::<Frame<'static>>() == 8);
                                            assert!(core::mem::offset_of!(Frame<'static>, id) == LEN);
                                            assert!(core::mem::offset_of!(Frame<'static>, accounts) == (LEN + 39) & !7);
                                        };
                                        #[inline(never)]
                                        unsafe fn dispatch_frame<'a>(frame: &'a Frame<'a>) -> u64 {
                                            // SAFETY: the sole caller passed an exact account
                                            // count and checked the complete payload length.
                                            unsafe { $helper(&frame.id, &frame.accounts, &frame.data) }
                                        }
                                        // SAFETY: the loader aligns the data to eight bytes.
                                        // The checked instruction, trailing ID, padding and
                                        // canonical pointer table have the offsets above.
                                        // No reference includes the writable account records.
                                        return unsafe { dispatch_frame(&*ix_data.cast::<Frame<'_>>()) };
                                    }
                                )?
                                // SAFETY: both dimensions of this frame just
                                // matched. The loader places the program ID
                                // after the instruction and supplies exactly
                                // BOUND canonical record pointers in the table.
                                unsafe {
                                    let data = core::slice::from_raw_parts(ix_data, len);
                                    let id = &*ix_data.add(len).cast::<$crate::Address>();
                                    let table = $crate::__hopper_native::raw_input::account_table_in_frame::<true>(ix_data, data);
                                    let accounts = core::slice::from_raw_parts(table.cast(), BOUND);
                                    return $helper(id, accounts, data);
                                }
                            }
                        }
                    )?
                    if DEFER_EMPTY && ix_len == 0 {
                        return $crate::__hopper_entry_unknown!(INLINE_REFUSAL);
                    }
                    $(
                        if $owner_words && $floor == 2 && BOUND == 2 {
                            // Keep both views local while the owner words feed the PDA hash.
                            // SAFETY: this arm checked an exact count of two. The feature
                            // selects the loader format, and the runtime view transparently
                            // wraps the native view. Both live until the helper returns.
                            unsafe {
                                let pair = $crate::__hopper_native::raw_input::account_pair::<{
                                    $crate::__hopper_native::raw_input::SIMD_0449_TABLE_ENABLED
                                }>(input, instruction_data);
                                let accounts = core::slice::from_raw_parts(pair.as_ptr().cast(), 2);
                                return $helper(program_id, accounts, instruction_data);
                            }
                        }
                    )?
                    let mut views;
                    let accounts: &[$crate::AccountView<'_>] = if
                        $crate::__hopper_native::raw_input::SIMD_0449_TABLE_ENABLED && WIDEST > 1
                    {
                        // A `simd-0449` build: the loader wrote one record
                        // pointer per account after the program id, and a
                        // view is that pointer, so the table is the account
                        // slice. No record is walked and nothing is copied.
                        // The gate is a constant, so the other arm is not in
                        // the binary.
                        //
                        // A program whose every instruction takes at most
                        // one account keeps the walk: the first record sits
                        // at a fixed offset, so its view is one store, which
                        // is less than finding where the table starts.
                        // SAFETY: the feature states that the runtime
                        // serializes the table; `instruction_data` came from
                        // the `r2` pointer, so the table follows the program
                        // id that trails it. Runtime `AccountView` is
                        // repr(transparent) over the native view.
                        unsafe {
                            let table = $crate::__hopper_native::raw_input::deserialize_accounts_0449(
                                input,
                                instruction_data,
                            );
                            core::slice::from_raw_parts(
                                table.as_ptr() as *const $crate::AccountView<'_>,
                                table.len(),
                            )
                        }
                    } else {
                        views = [UNINIT; WIDEST];
                        // SAFETY: `input` is the loader input buffer; the
                        // prefix walk validates its own framing and never
                        // exceeds `WIDEST` slots. `total` is the loader's
                        // own count and is at most this arm's bound.
                        let count = unsafe {
                            $crate::__hopper_native::raw_input::deserialize_leading_accounts::<WIDEST>(
                                input,
                                &mut views,
                                total,
                            )
                        };
                        // SAFETY: the first `count` slots were initialized
                        // by the walk; runtime `AccountView` is
                        // repr(transparent) over the native view.
                        unsafe {
                            core::slice::from_raw_parts(
                                views.as_ptr() as *const $crate::AccountView<'_>,
                                count,
                            )
                        }
                    };
                    // The helper builds its own `Context` and returns the
                    // entry code itself (`SUCCESS` or the mapped error), so
                    // this is the last call.
                    // SAFETY: the range test above passed for this arm, so
                    // the loader supplied at least its floor, and the walk
                    // materialized `min(total, MAX_TX_ACCOUNTS)` views,
                    // which the assertion above keeps at or over that
                    // floor. The discriminator was read from
                    // `instruction_data`, so it is not empty.
                    unsafe { $helper(program_id, accounts, instruction_data) }
                } )*
                _ => $crate::__hopper_entry_unknown!(INLINE_REFUSAL),
            }
        }
    };
}

/// The count-exact entrypoint's return for data no instruction takes.
/// Without `check-logs` it is the bare refusal. With it the refusal comes
/// after its line, `dispatch failed: unknown instruction`.
#[doc(hidden)]
#[cfg(not(feature = "check-logs"))]
#[macro_export]
macro_rules! __hopper_entry_unknown {
    ($single:expr) => {
        if $single {
            $crate::entry_refusal_single($crate::ProgramError::InvalidInstructionData)
        } else {
            $crate::__hopper_entry_unknown!()
        }
    };
    () => {
        $crate::entry_refusal($crate::ProgramError::InvalidInstructionData)
    };
}

#[doc(hidden)]
#[cfg(feature = "check-logs")]
#[macro_export]
macro_rules! __hopper_entry_unknown {
    ($single:expr) => {{
        let _ = $single;
        $crate::__hopper_entry_unknown!()
    }};
    () => {
        $crate::check_log::entry_unknown()
    };
}

/// Pick a common error branch for adjacent account limits. This split
/// applies only after the count failed the original range check. Equality
/// with the upper bound is then impossible, so an odd bound can share the
/// previous even arm's comparison without changing either error.
#[doc(hidden)]
pub const fn refusal_split(bound: usize, bounds: &[usize]) -> usize {
    // A zero limit cannot be short. It has no two-way branch to share.
    if bound > 1 && bound & 1 != 0 {
        let mut i = 0;
        while i < bounds.len() {
            if bounds[i] == bound - 1 {
                return bound - 1;
            }
            i += 1;
        }
    }
    bound
}

#[cfg(kani)]
#[kani::proof]
fn rejected_count_keeps_the_direction_of_the_error() {
    let total: usize = kani::any();
    let floor: usize = kani::any();
    let bound: usize = kani::any();
    let neighbor: usize = kani::any();
    kani::assume(floor <= bound && (total < floor || total > bound));
    let split = refusal_split(bound, &[bound, neighbor]);
    assert_eq!(total > split, total > bound);
}

#[cfg(test)]
#[test]
fn only_adjacent_limits_share_count_errors() {
    let bounds = &[1, 2, 3, 6, 7, 9];
    assert_eq!(
        bounds.map(|limit| refusal_split(limit, bounds)),
        [1, 2, 2, 6, 6, 9]
    );
    assert_eq!(refusal_split(0, &[]), 0);
    assert_eq!(refusal_split(1, &[0, 1]), 1);
}

/// The entrypoint's return code for an account count outside the matched
/// instruction's range. Inlining lets a fixed account bound fold the
/// two constant error codes into its existing refusal path.
#[doc(hidden)]
#[cold]
#[inline(always)]
pub fn entry_count_refusal(too_many: bool) -> u64 {
    if too_many {
        #[cfg(feature = "check-logs")]
        check_log::refused("dispatch failed: too many accounts");
        ERR_TOO_MANY_ACCOUNTS.into()
    } else {
        #[cfg(feature = "check-logs")]
        check_log::refused("dispatch failed: not enough accounts");
        crate::ProgramError::NotEnoughAccountKeys.into()
    }
}

/// Preserve the decoder's named refusal when the entrypoint checks its width.
#[doc(hidden)]
#[cold]
#[inline(always)]
pub fn entry_length_refusal(_line: &'static str) -> u64 {
    #[cfg(feature = "check-logs")]
    check_log::refused(_line);
    entry_refusal(crate::ProgramError::InvalidInstructionData)
}

/// Tell the optimizer what the count-exact entrypoint has already tested:
/// `accounts` holds at least `floor` views and `data` starts with the
/// discriminator byte. A binder's own count test and an argument decoder's
/// own length test then fold away.
///
/// # Safety
///
/// `accounts` holds at least `floor` views and `data` is not empty. The
/// count-exact entrypoint establishes both before it calls an instruction's
/// helper: it dispatches on `data[0]` and range-tests the loader's count.
#[doc(hidden)]
#[inline(always)]
pub unsafe fn assume_entry_checked(accounts: &[AccountView<'_>], floor: usize, data: &[u8]) {
    if accounts.len() < floor || data.is_empty() {
        // SAFETY: the caller's contract excludes both conditions.
        unsafe { core::hint::unreachable_unchecked() }
    }
}

/// The entrypoint's return code for a refused instruction. Cold and out of
/// line, so the accepted path neither materializes an error code nor
/// carries the conversion.
#[doc(hidden)]
#[cold]
#[inline(never)]
pub fn entry_refusal(error: crate::ProgramError) -> u64 {
    use crate::error::CUSTOM_ZERO;
    // Share the final subtraction. Negating in u32 puts nonzero custom
    // codes below 2^32 and leaves Custom(0) at 2^32. Builtins wrap in u64.
    let distance = match error {
        crate::ProgramError::Custom(code) => {
            crate::utils::hint::cold_path();
            u64::from(code.wrapping_neg())
        }
        builtin => CUSTOM_ZERO.wrapping_sub(u64::from(builtin)),
    };
    CUSTOM_ZERO.wrapping_sub(distance)
}

/// The cold error conversion for a single-instruction, one-account dispatch.
#[doc(hidden)]
#[cold]
#[inline(always)]
pub fn entry_refusal_single(error: crate::ProgramError) -> u64 {
    error.into()
}

/// Custom-error page for refusals at the program entry, below the
/// `0xC000` context-acquisition page.
pub const ENTRY_REFUSAL_PAGE: u32 = 0xB000;

/// The count-exact entrypoint (`profile = "tiny"`) received more accounts
/// than the matched instruction's bound: its declared context plus any
/// `#[remaining_accounts(max = N)]`. The scanning profiles keep Anchor's
/// lenient rule and ignore extra accounts; the count-exact profile never
/// materializes them, so it refuses them instead of letting a
/// remaining-accounts handler run on a truncated list.
pub const ERR_TOO_MANY_ACCOUNTS: ProgramError = ProgramError::Custom(ENTRY_REFUSAL_PAGE | 0x01);

/// One account was passed in two mutable roles of a context that did not
/// declare the alias with `dup = other`. `#[derive(Accounts)]` emits
/// `Context::require_distinct_slots` for every pair of mutable slots, so a
/// handler's sequential writes through two roles can never land on one
/// account by accident (the segment borrow registry only sees borrows that
/// are live at the same time).
pub const ERR_ALIASED_MUTABLE_ACCOUNTS: ProgramError =
    ProgramError::Custom(ENTRY_REFUSAL_PAGE | 0x02);

/// An arm's account bound as the count-exact entrypoint sizes its scratch
/// by it: the bound, or zero for an arm whose constant guard is false.
#[doc(hidden)]
#[macro_export]
macro_rules! __hopper_live_bound {
    ($bound:expr) => {
        $bound
    };
    ($bound:expr, $guard:expr) => {
        if $guard {
            $bound
        } else {
            0
        }
    };
}

/// The widest of a program's per-instruction account bounds; sizes the
/// scratch the count-exact entrypoint materializes into.
#[doc(hidden)]
pub const fn max_account_bound(bounds: &[usize]) -> usize {
    let mut widest = 0usize;
    let mut i = 0usize;
    while i < bounds.len() {
        if bounds[i] > widest {
            widest = bounds[i];
        }
        i += 1;
    }
    widest
}

/// Backward-compatible alias for the fast Hopper entrypoint macro.
#[macro_export]
macro_rules! fast_entrypoint {
    ( $process_instruction:expr ) => {
        $crate::hopper_fast_entrypoint!($process_instruction);
    };
    ( $process_instruction:expr, $maximum:expr ) => {
        $crate::hopper_fast_entrypoint!($process_instruction, $maximum);
    };
}

/// Declare the Hopper lazy entrypoint, RUNTIME-typed, matching the
/// eager `hopper_fast_entrypoint!`'s layering.
///
/// The handler receives `&mut hopper_runtime::lazy::LazyContext` (also
/// in the facade prelude) and returns the runtime `ProgramResult`; the
/// expansion bridges to the substrate lazy parser and maps errors
/// through the layout-twin glue at the boundary. Substrate authors who
/// want the native-typed context use the substrate layer's own
/// `hopper_lazy_entrypoint!` directly, exactly as with the eager pair.
#[macro_export]
macro_rules! hopper_lazy_entrypoint {
    ( $process:expr ) => {
        $crate::__hopper_native::hopper_lazy_entrypoint!(
            |__hopper_native_ctx: &mut $crate::__hopper_native::LazyContext|
                -> ::core::result::Result<(), $crate::__hopper_native::error::ProgramError> {
                let mut __hopper_ctx =
                    $crate::lazy::LazyContext::from_native(__hopper_native_ctx);
                match $process(&mut __hopper_ctx) {
                    ::core::result::Result::Ok(()) => ::core::result::Result::Ok(()),
                    ::core::result::Result::Err(e) => {
                        ::core::result::Result::Err(::core::convert::From::from(e))
                    }
                }
            }
        );
    };
}

/// Backward-compatible alias for the lazy Hopper entrypoint macro.
#[macro_export]
macro_rules! lazy_entrypoint {
    ( $process:expr ) => {
        $crate::hopper_lazy_entrypoint!($process);
    };
}

/// Refuse allocations immediately using the native SVM abort boundary.
#[macro_export]
macro_rules! no_allocator {
    () => {
        $crate::__hopper_native::no_allocator!();
    };
}

/// Install the default bump allocator over the SVM heap region. Opt-in
/// counterpart to [`no_allocator!`] for programs that need `alloc` on a
/// cold path. See [`hopper_native::BumpAllocator`].
///
/// `default_allocator!(heap = 128 * 1024)` declares a larger heap, up to
/// 256 KiB, for transactions that ask for it: `RequestHeapFrame` in a
/// legacy or version 0 transaction, the header heap size in version 1.
#[macro_export]
macro_rules! default_allocator {
    () => {
        $crate::default_allocator!(heap = $crate::__hopper_native::HEAP_LENGTH);
    };
    (heap = $len:expr) => {
        #[cfg(target_os = "solana")]
        #[global_allocator]
        static ALLOCATOR: $crate::__hopper_native::BumpAllocator =
            $crate::__hopper_native::BumpAllocator::new($len);
    };
}

/// Abort a panicking no_std program immediately without burning its remaining
/// CU. With the `panic-location` feature the file, line, and column are
/// reported first; with `panic-message`, the message.
#[macro_export]
macro_rules! nostd_panic_handler {
    () => {
        $crate::__hopper_native::nostd_panic_handler!();
    };
}

/// What a `no_std` program needs on the chain target, in one line: the
/// allocator that refuses every allocation ([`no_allocator!`]) and the panic
/// handler that aborts ([`nostd_panic_handler!`]). Both are compiled for the
/// chain target only, so host tests of the same crate keep `std`'s. A
/// program that allocates writes [`default_allocator!`] and
/// [`nostd_panic_handler!`] instead.
///
/// ```ignore
/// #![cfg_attr(target_os = "solana", no_std)]
/// hopper::nostd_runtime!();
/// ```
#[macro_export]
macro_rules! nostd_runtime {
    () => {
        #[cfg(target_os = "solana")]
        #[doc(hidden)]
        mod __hopper_nostd_runtime {
            $crate::no_allocator!();
            $crate::nostd_panic_handler!();
        }
    };
}

/// Generated account validation boundary. The inactive expansion is the
/// original body, so no diagnostic strings or branches enter SBF code.
#[doc(hidden)]
#[cfg(all(not(target_os = "solana"), feature = "validation-diagnostics"))]
#[macro_export]
macro_rules! __hopper_field_validation {
    ($program:expr, $context:expr, $role:expr, $slot:expr, $body:block) => {{
        let __hopper_result = (|| $body)();
        $crate::diagnostics::field_result($program, $context, $role, $slot, __hopper_result)
    }};
}

#[doc(hidden)]
#[cfg(not(all(not(target_os = "solana"), feature = "validation-diagnostics")))]
#[macro_export]
macro_rules! __hopper_field_validation {
    ($program:expr, $context:expr, $role:expr, $slot:expr, $body:block) => {
        $body
    };
}

/// One generated account check under the name it logs when it refuses.
/// The derive wraps every check that binds nothing the next one reads.
///
/// Without `check-logs` this is the check itself, token for token. With
/// it the check runs as a closure whose error path, and only that path,
/// passes the name to [`check_log::failed`].
#[doc(hidden)]
#[cfg(not(feature = "check-logs"))]
#[macro_export]
macro_rules! __hopper_named {
    ($name:literal, { $($check:tt)* }) => {
        $($check)*
    };
}

#[doc(hidden)]
#[cfg(feature = "check-logs")]
#[macro_export]
macro_rules! __hopper_named {
    ($name:literal, { $($check:tt)* }) => {
        if let ::core::result::Result::Err(__hopper_error) =
            (|| -> ::core::result::Result<(), $crate::ProgramError> {
                $($check)*
                ::core::result::Result::Ok(())
            })()
        {
            return ::core::result::Result::Err($crate::check_log::failed($name, __hopper_error));
        }
    };
}

/// A refusal a handler makes itself, under the name it logs: where the
/// test stands and what it tested. `require!` and its siblings put this on
/// the branch that returns the error.
///
/// ```text
/// Program log: src/lib.rs:68 failed: text.len() <= NAME_MAX
/// ```
///
/// Without `check-logs` it is nothing, so the branch is the one it was.
#[doc(hidden)]
#[cfg(not(feature = "check-logs"))]
#[macro_export]
macro_rules! __hopper_refused {
    ($($text:tt)+) => {};
}

#[doc(hidden)]
#[cfg(feature = "check-logs")]
#[macro_export]
macro_rules! __hopper_refused {
    ($($text:tt)+) => {
        $crate::check_log::refused(::core::concat!(
            ::core::file!(),
            ":",
            ::core::line!(),
            " failed: ",
            $($text)+
        ))
    };
}

/// A line for a refusal whose name the macro that emits it already has,
/// such as the invariant a handler failed. Nothing without `check-logs`.
#[doc(hidden)]
#[cfg(not(feature = "check-logs"))]
#[macro_export]
macro_rules! __hopper_note {
    ($name:literal) => {};
}

#[doc(hidden)]
#[cfg(feature = "check-logs")]
#[macro_export]
macro_rules! __hopper_note {
    ($name:literal) => {
        $crate::check_log::refused($name)
    };
}

/// `value?` under a name: a step outside a context's validation that can
/// refuse, such as decoding one argument or creating one account.
///
/// Without `check-logs` this is `value?`. With it the error arm, and only
/// that arm, passes the name to [`check_log::failed`].
#[doc(hidden)]
#[cfg(not(feature = "check-logs"))]
#[macro_export]
macro_rules! __hopper_named_try {
    ($name:literal, $value:expr) => {
        $value?
    };
}

#[doc(hidden)]
#[cfg(feature = "check-logs")]
#[macro_export]
macro_rules! __hopper_named_try {
    ($name:literal, $value:expr) => {
        match $value {
            ::core::result::Result::Ok(__hopper_value) => __hopper_value,
            ::core::result::Result::Err(__hopper_error) => {
                return ::core::result::Result::Err($crate::check_log::failed(
                    $name,
                    ::core::convert::From::from(__hopper_error),
                ));
            }
        }
    };
}

/// An error returned outright, under a name. Without `check-logs` this is
/// `plain`, the expression the dispatcher wrote before there were names.
/// With it the result is the same error after its line.
#[doc(hidden)]
#[cfg(not(feature = "check-logs"))]
#[macro_export]
macro_rules! __hopper_named_refusal {
    ($name:literal, $error:expr, $plain:expr) => {
        $plain
    };
}

#[doc(hidden)]
#[cfg(feature = "check-logs")]
#[macro_export]
macro_rules! __hopper_named_refusal {
    ($name:literal, $error:expr, $plain:expr) => {
        ::core::result::Result::Err($crate::check_log::failed($name, $error))
    };
}

/// [`__hopper_named`] for a check that is one `let`: the value it binds,
/// such as the bump a seed check proved.
#[doc(hidden)]
#[cfg(not(feature = "check-logs"))]
#[macro_export]
macro_rules! __hopper_named_value {
    ($name:literal, $value:block) => {
        $value
    };
}

#[doc(hidden)]
#[cfg(feature = "check-logs")]
#[macro_export]
macro_rules! __hopper_named_value {
    ($name:literal, $value:block) => {
        match (|| -> ::core::result::Result<_, $crate::ProgramError> {
            ::core::result::Result::Ok($value)
        })() {
            ::core::result::Result::Ok(__hopper_value) => __hopper_value,
            ::core::result::Result::Err(__hopper_error) => {
                return ::core::result::Result::Err($crate::check_log::failed(
                    $name,
                    __hopper_error,
                ));
            }
        }
    };
}
