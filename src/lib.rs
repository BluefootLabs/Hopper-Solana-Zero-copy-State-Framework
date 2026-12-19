//! # Hopper
//!
//! A Rust framework for Solana with zero-copy account state. Start with the account/context
//! facade, then opt into layout, segment, receipt, policy, migration, and
//! schema modules only when the program needs them. Unsafe is available when
//! you need it, and it is spelled `unsafe` so you can find it again.
//!
//! The goals, in priority order:
//!
//! 1. **Safety by default.** Generated typed contexts validate their declared
//!    owner, signer, layout, and borrow contracts before exposing typed state.
//!    Raw and unchecked APIs remain explicit escape hatches with caller-held
//!    safety contracts.
//! 2. **Low-overhead performance.** Account data points directly at
//!    the runtime input region. No deserialization pass, no heap
//!    allocation, and no mandatory serialization pass. Optional policies,
//!    receipts, CPI checks, and metadata have explicit, measurable costs.
//! 3. **Framework-grade ergonomics.** `#[hopper::account]`,
//!    `#[hopper::accounts]`, `#[hopper::program]`, typed wrappers such as
//!    `Account<'info, T>` and `Signer<'info>`, and the facade modules under
//!    `hopper::{account, cpi, token, system}` keep the beginner surface small.
//! 4. **Schema that travels.** Macro- and manifest-declared layouts,
//!    instructions, events, and errors can be emitted as compile-time metadata.
//!    Off-chain SDKs, IDLs, client generators, and diff tools consume that
//!    declared surface without parsing source.
//!
//! In the unreleased source, `#[hopper::args]` layouts can be accepted as
//! `&MyArgs` parameters in `#[hopper::program]` handlers. The dispatcher borrows
//! the original instruction bytes, validates nested representations, and then
//! binds the account context. Scalars remain decoded values; account admission
//! and application rules are separate checks.
//! `BoundedSlice<'_, T, N>` extends that borrowed path to u16-counted batches:
//! every element is checked before admission, with no capacity-sized copy.
//!
//! ## Layers
//!
//! - `hopper::prelude`: beginner and migration path. Same runtime, clean import
//!   story.
//! - `hopper::{account, context, cpi, system, token, associated_token, memo}`:
//!   everyday program modules.
//! - `hopper::{layout, segment, receipt, migration, interface, schema, policy}`:
//!   systems-mode modules for layout evolution, field leasing, manifests, and
//!   reviewed escape hatches.
//! - `hopper::substrate`: raw Hopper Runtime and Hopper Native building blocks
//!   for programs that want Pinocchio-class control with Hopper's account and
//!   wire contracts still visible.
//! - `hopper::internal`: explicit lower-crate escape hatch.
//!
//! ## Crate map
//!
//! - `hopper_core`: wire types, account header, segment maps, validation,
//!   collections, and opt-in advanced subsystems (frame, receipt, policy,
//!   diff, migration) behind feature gates.
//! - `hopper_runtime`: the runtime surface a program actually calls.
//!   Context, Account, Pod, guards, CPI, migrations, log macros,
//!   entrypoint bridges.
//! - `hopper_macros`: declarative macros. `hopper_layout!`, `hopper_check!`,
//!   `hopper_error!`, `hopper_init!`, `hopper_close!`, `hopper_require!`,
//!   `hopper_register_discs!`, `hopper_verify_pda!`, `hopper_invariant!`,
//!   `hopper_manifest!`, `hopper_segment!`, `hopper_validate!`,
//!   `hopper_virtual!`, `hopper_interface!`, `hopper_accounts!`,
//!   `hopper_assert_compatible!`, `hopper_assert_fingerprint!`, and
//!   `const_assert_pod!`.
//! - `hopper_derive` (`hopper-derive` package): proc-macro DX layer.
//!   `#[hopper::state]`, `#[hopper::pod]`, `#[hopper::context]`,
//!   `#[derive(Accounts)]`, `#[hopper::program]`, `#[hopper::migrate]`,
//!   `#[hopper::args]`, `#[hopper::error_code]`, `#[hopper::event]`,
//!   `#[hopper::constant]`, `#[hopper::crank]`, `hopper::declare_program!`,
//!   `#[hopper::dynamic]`, and `#[hopper::dynamic_account]`.
//! - `hopper_solana`: SPL Token/Mint readers, Token-2022 checks, CPI
//!   guards, Pyth oracle, TWAP, Ed25519/Merkle crypto, authority rotation.
//! - `hopper_system`: System Program instruction builders.
//! - `hopper_token`: SPL Token instruction builders.
//! - `hopper_token_2022`: Token-2022 instruction builders plus extension
//!   screening helpers.
//! - `hopper_associated_token`: ATA derivation and instruction builders.
//! - `hopper_schema`: layout manifests, fingerprinting, field-level
//!   diffing, compatibility verdicts, Codama/IDL projections, client
//!   generation.
//!
//! ## Access model
//!
//! Four reads, one rule: safety first, unsafe by name.
//!
//! ```text
//! Safe full:    account.load::<T>()        / account.load_mut::<T>()
//! Safe segment: ctx.segment_ref::<T>(i,o)  / ctx.segment_mut::<T>(i,o)
//! Explicit raw: unsafe { account.raw_ref() / account.raw_mut() }
//! Cross-prog:   account.load_cross_program::<T>()
//! ```
//!
//! `load` and `segment_ref` are the defaults. `raw_ref` is the escape
//! hatch. `load_cross_program` is the Hopper-specific verb for reading
//! an account owned by another program (foreign-ownership checked at
//! the type level).
//!
//! ## Quick start
//!
//! Declare an account layout, bind it in a context, ship a handler.
//!
//! ```ignore
//! use hopper::prelude::*;
//!
//! #[account(disc = 1, version = 1)]
//! #[repr(C)]
//! #[derive(Clone, Copy)]
//! pub struct Vault {
//!     pub authority: Address,
//!     pub balance: WireU64,
//!     pub bump: u8,
//! }
//! ```
//!
//! `Vault` is now a zero-copy account layout with a Hopper header, layout
//! fingerprint, schema metadata, and typed `Account<'info, Vault>` access. No
//! Borsh pass, no hidden writeback pass.

#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]

// ---------------------------------------------------------------------

#[doc(hidden)]
pub mod __macro_support;
pub mod guards;
pub mod once;
pub mod pda;
pub mod prelude;
pub mod receipts;
#[cfg(feature = "proc-macros")]
mod serial_namespace;

// Re-export crates
pub use hopper_associated_token;
pub use hopper_core;
pub use hopper_runtime;
pub use hopper_schema;
pub use hopper_solana;
pub use hopper_system;
pub use hopper_token;
pub use hopper_token_2022;

// Program-wide tuned memory intrinsics (opt-in, builtins). The anonymous
// `as _` import forces the hopper-builtins rlib onto the linker command
// line even though no item is named, so its `#[no_mangle]`
// memcmp/bcmp/memcpy/memset definitions are pulled from our archive
// before the platform-tools compiler-builtins archive is searched.
// SBF-only: on host targets the crate exports nothing to link.
#[cfg(all(target_os = "solana", feature = "builtins"))]
use hopper_builtins as _;

/// Beginner-facing account surface.
///
/// This module is the framework-first import path for account roles and typed
/// account access. The lower-level crates remain available, but normal program
/// authors should be able to stay inside `hopper::prelude::*` and these facade
/// modules.
pub mod account {
    pub use hopper_core::abi::{
        Authority, Mint, Token, TokenAccount, TypedAddress, UntypedAddress,
    };
    pub use hopper_core::accounts::{
        HopperAccount, HopperAccounts, HopperCtx, HopperIx, ProgramAccount, ProgramRef,
        SegmentedAccount, SignerAccount, ValidateAccount,
    };
    pub use hopper_runtime::{
        Account, AccountChoice, AccountGroup, AccountView, ChoiceArm, ChoiceKey,
        CompactDynamicLayout, CompactLayout, ExplainExternal, ExternalAccount, ExternalBytes,
        ExternalChecked, ExternalExplainSink, ExternalLens, ExternalLensValue, ExternalOverlay,
        ExternalProof, ExternalResolve, ExternalZeroCopy, GroupKeys, HopperSigner as Signer,
        InTurn, InitAccount, Interface, InterfaceAccount, InterfaceAccountLayout,
        InterfaceAccountResolve, InterfaceSpec, OneOf, Program, ProgramId, Rest, RestKeys, State,
        StateMut, SystemAccount, SystemId, Token2022Id, TokenId, TokenPrograms, UncheckedAccount,
        COMPACT_BODY_OFFSET,
    };

    /// Anchor-style spelling for the System Program marker.
    pub type System = SystemId;

    pub use hopper_associated_token::AssociatedTokenId;
}

/// Tier 2 of the three-tier metadata model: the on-chain program
/// registry (see `docs/THREE_TIER_METADATA.md`).
pub mod manifest {
    pub use hopper_core::manifest::*;
}

/// Zero-copy collections for on-chain account data, including the `Tail*`
/// views (`TailVec`, `TailRing`, `TailSlab`, `TailBitSet`) and the
/// [`CompactTail`](hopper_core::collections::CompactTail) bridge that overlays
/// them on a compact dynamic account's tail.
///
/// Enable with `--features collections` (the collections crate surface is
/// opt-in to keep the minimal build small).
#[cfg(feature = "collections")]
pub mod collections {
    pub use hopper_core::collections::*;
}

/// Typed instruction context and account-binding helpers.
pub mod context {
    pub use hopper_core::accounts::{hopper_entry, HopperAccounts, HopperCtx, HopperIx};
    pub use hopper_runtime::{Context, ScopedContext};
}

/// Cross-program invocation helpers and generated instruction parts.
pub mod cpi {
    pub use hopper_core::cpi::*;
    pub use hopper_runtime::cpi::{
        forward, forward_in, forward_indexed_compact_in, forward_indexed_in, forward_with_flags,
        forward_with_flags_in, PreparedIndexedCpi, FORWARD_SIGNER, FORWARD_WRITABLE,
    };
    pub use hopper_runtime::cpi::{
        invoke, invoke_borrow_checked, invoke_checked, invoke_signed, invoke_signed_borrow_checked,
        invoke_signed_checked, MAX_CPI_ACCOUNTS, MAX_STATIC_CPI_ACCOUNTS,
    };
    pub use hopper_runtime::cpi::{
        invoke_signed_deduped_in, invoke_signed_unchecked, invoke_signed_with_bounds,
        invoke_unchecked, invoke_with_bounds,
    };
    pub use hopper_runtime::dyn_cpi::{CpiPlan, CpiRole, CpiSlot, DynCpi, PreparedCpi};
    pub use hopper_runtime::return_data::{
        get_return_data, set_return_data, try_set_return_data, ReturnData, MAX_RETURN_DATA,
    };
    pub use hopper_runtime::CpiAccount;
    pub use hopper_runtime::{
        InstructionAccount, InstructionView, Seed, Signer, StoredAccountMeta, StoredInstruction,
    };

    /// One argument of a call into a program written with Anchor, already
    /// encoded by the caller.
    ///
    /// `declare_program!` gives every argument in an Anchor IDL a type: an
    /// integer, a `&str`, a slice, an `Option`. A type it does not write,
    /// an enum whose variants carry values or a vector of strings, becomes
    /// a field of this type. It holds the bytes Borsh writes for that one
    /// argument, and the call sends them as they are, between the
    /// arguments before and after.
    ///
    /// ```ignore
    /// // enum Class { Car, Truck { axles: u8 } }, and this is a truck.
    /// desk::cpi::Admit { lane, class: Encoded(&[1, 3]), fee: 40 }.invoke_in(&mut scratch)?;
    /// ```
    ///
    /// The wrapper is there so the two kinds of byte slice read apart at
    /// the call: a `&[u8]` field is a `Vec<u8>` and the call writes its
    /// count, and an `Encoded` is written with nothing added.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Encoded<'a>(pub &'a [u8]);
}

/// Instructions built from a program's own handlers: what the functions in
/// a program's generated `ix` module return, and the keys they take.
pub mod ix {
    pub use hopper_runtime::ix::{Built, IxAccounts, IxKeys, Meta};
}

/// On-chain cryptography and precompile-verification helpers.
pub mod crypto {
    pub use hopper_runtime::crypto::*;
    pub use hopper_solana::crypto::{ed25519::*, merkle::*, secp256k1::*};
}

/// Compute-budget helpers.
///
/// Backed by the SIMD-0049 syscall, which no public cluster has activated;
/// on-chain builds include this module only with the
/// `remaining-compute-units-syscall` feature.
#[cfg(any(not(target_os = "solana"), feature = "remaining-compute-units-syscall"))]
pub mod compute {
    pub use hopper_runtime::compute::*;
}

/// SVM memory helpers with safe slice wrappers.
pub mod memory {
    pub use hopper_runtime::memory::*;
}

/// CPI return-data helpers.
pub mod return_data {
    pub use hopper_runtime::return_data::*;
}

/// The heap of a program that installed `default_allocator!`: how much is
/// used, and checkpoints that give it back inside a loop.
pub mod heap {
    pub use hopper_runtime::__hopper_native::heap::*;
    pub use hopper_runtime::__hopper_native::{BumpAllocator, HEAP_LENGTH, MAX_HEAP_LENGTH};
}

/// Sysvar access (Clock, Rent, EpochSchedule, SlotHashes, StakeHistory,
/// LastRestartSlot, epoch stake) via direct syscalls, no account passing,
/// no deserialization.
///
/// Framework-mode programs that need on-chain time, rent-exempt minimums, or
/// epoch/slot context import these here (`hopper::sysvar::Clock::get()`,
/// `hopper::sysvar::get_rent()`), instead of descending into the low-level
/// `hopper::substrate::sysvar` substrate path.
pub mod sysvar {
    pub use hopper_runtime::__hopper_native::sysvar::*;

    /// The hash of a given slot, read from SlotHashes in windows: 110
    /// compute units for a recent slot, 220 for an older one, and an
    /// answer that tells a skipped slot from one that is too old.
    pub use hopper_runtime::__hopper_native::slot_hashes::{
        slot_hash, slot_hash_lookup, slot_hash_lookup_with, SlotHashLookup, SlotHashStatus,
    };

    // Instructions-sysvar introspection lives here too, so a single
    // `hopper::sysvar` import covers both the direct-syscall sysvars
    // (Clock/Rent/EpochRewards/…) and reading the Instructions sysvar
    // account (parity with Pinocchio `Instructions<T>` / Quasar
    // introspection). The richer guard helpers stay in `hopper::systems`.
    pub use hopper_core::check::{
        current_instruction_index, fold_account_writes, instruction_count, read_program_id_at,
        AccountFact, AccountFactWithRoles, AccountObservation, BalanceChanges, CommonOriginFact,
        DerivedAccountFact, FactRole, InstructionAccountMeta, InstructionsSysvar,
        IntrospectedInstruction, JoinedAccountFact, VerifiedAccountFact, VerifiedReviews,
    };
}

/// System Program helpers.
#[allow(unused_imports)]
pub mod system {
    pub use hopper_system::instructions::*;
    pub use hopper_system::SYSTEM_PROGRAM_ID;
    pub use hopper_system::*;
}

/// SPL Token helpers.
#[allow(ambiguous_glob_reexports, unused_imports)]
pub mod token {
    pub use hopper_runtime::token::*;
    pub use hopper_solana::interface::{
        interface_transfer_checked, interface_transfer_checked_signed,
        interface_transfer_checked_signed_with_program, interface_transfer_checked_with_program,
        InterfaceMint, InterfaceTokenAccount, TokenProgramKind,
    };
    pub use hopper_token::instructions::*;
    pub use hopper_token::TOKEN_PROGRAM_ID;
    pub use hopper_token::*;
}

/// SPL Token-2022 helpers.
#[allow(ambiguous_glob_reexports, unused_imports)]
pub mod token_2022 {
    pub use hopper_runtime::token_2022_ext::*;
    pub use hopper_token_2022::instructions::*;
    pub use hopper_token_2022::TOKEN_2022_PROGRAM_ID;
    pub use hopper_token_2022::*;
}

/// Associated Token Account helpers.
#[allow(unused_imports)]
pub mod associated_token {
    pub use hopper_associated_token::instructions::*;
    pub use hopper_associated_token::ATA_PROGRAM_ID;
    pub use hopper_associated_token::*;
}

/// SPL Memo helper surface.
pub mod memo {
    pub use hopper_memo::*;
}

/// Event and log helpers.
pub mod events {
    pub use crate::receipts::{emit_receipt, emit_tagged_receipt, emit_typed_receipt, Receipt};
    pub use hopper_core::event::{emit_event, emit_event_tagged, emit_slices};
    pub use hopper_runtime::{hopper_emit_cpi, hopper_log, msg};
}

/// Advanced layout and header surface.
pub mod layout {
    pub use hopper_core::abi::{FingerprintTransition, LayoutFingerprint, WireType};
    pub use hopper_core::account::{
        check_header, read_discriminator, read_header_flags, read_layout_id, read_version,
        write_header, AccountHeader, AccountReader, FixedLayout, HEADER_FORMAT, HEADER_LEN,
    };
    pub use hopper_core::field_map::{FieldInfo, FieldMap};
    pub use hopper_runtime::layout::{
        effective_schema_epoch, init_header, read_schema_epoch, write_header_with_epoch,
        HopperHeader, LayoutContract, LayoutInfo,
    };
    pub use hopper_runtime::{AccountLayout, Pod, WireLayout, ZeroCopy};
}

/// Advanced segment and field-lease surface.
pub mod segment {
    pub use hopper_core::account::segment_role::{
        SegmentRole, SEG_ROLE_AUDIT, SEG_ROLE_CACHE, SEG_ROLE_CORE, SEG_ROLE_EXTENSION,
        SEG_ROLE_INDEX, SEG_ROLE_JOURNAL, SEG_ROLE_SHARD,
    };
    pub use hopper_core::account::{
        segment_id, SegmentDescriptor, SegmentEntry, SegmentId, SegmentRegistry,
        SegmentRegistryMut, SegmentSlice, SegmentSliceMut, SegmentTable, SegmentTableMut,
        MAX_REGISTRY_SEGMENTS, MAX_SEGMENTS, REGISTRY_HEADER_SIZE, REGISTRY_OFFSET,
        SEGMENT_DESC_SIZE, SEGMENT_ENTRY_SIZE, SEG_FLAG_DYNAMIC, SEG_FLAG_FROZEN, SEG_FLAG_LOCKED,
    };
    pub use hopper_core::segment_map::{assert_segment_field_alignment, SegmentMap, StaticSegment};
    pub use hopper_runtime::{
        AccessKind, FieldCapability, Ref, RefMut, SegRef, SegRefMut, Segment, SegmentBorrow,
        SegmentBorrowGuard, SegmentBorrowRegistry, SegmentLease, TypedSegment,
        FIELD_POLICY_AUTHORITY_GATED, FIELD_POLICY_CHECKED_MATH, FIELD_POLICY_IMMUTABLE_AFTER_INIT,
        FIELD_ROLE_AUTHORITY, FIELD_ROLE_BALANCE, FIELD_ROLE_DATA, FIELD_ROLE_VERSION,
    };
}

/// Receipt helpers and receipt wire types.
pub mod receipt {
    pub use crate::receipts::{emit_receipt, emit_tagged_receipt, emit_typed_receipt, Receipt};
    #[cfg(feature = "receipt")]
    pub use hopper_core::receipt::*;
}

/// Layout migration helpers.
pub mod migration {
    #[cfg(feature = "migrate")]
    pub use hopper_core::migrate::*;
    #[cfg(not(target_os = "solana"))]
    pub use hopper_runtime::RevisionSnapshot;
    pub use hopper_runtime::{
        apply_pending_migrations, ensure_fits_with_rent, migrate_layout, migrate_layout_resizing,
        validate_header_for_epoch_migration, LayoutMigration, MigrationEdge, OpenRevision,
        OriginSeeds, Revision, SharedRevision, SignerTail,
    };
}

/// Cross-program layout/interface pinning helpers.
pub mod interface {
    pub use hopper_runtime::{
        BorshArray, BorshReader, BorshSeq, BorshView, ExplainExternal, ExternalAccount,
        ExternalBytes, ExternalChecked, ExternalExplainSink, ExternalLens, ExternalLensValue,
        ExternalOverlay, ExternalProof, ExternalResolve, ExternalZeroCopy, ForeignLens,
        ForeignManifest, Interface, InterfaceAccount, InterfaceAccountLayout,
        InterfaceAccountResolve, InterfaceSpec, TransparentAddress,
    };
    pub use hopper_solana::interface::*;
}

/// Checked arithmetic and protocol-grade unit wrappers.
pub mod math {
    pub use hopper_core::math::*;
}

/// Schema, manifest, and IDL projection surface.
pub mod schema {
    pub use hopper_schema::*;
}

/// Policy engine surface for systems-mode programs.
pub mod policy {
    #[cfg(feature = "policy")]
    pub use hopper_core::policy::*;
    pub use hopper_runtime::{HopperInstructionPolicy, HopperProgramPolicy, HopperProgramProfile};
}

/// Protocol-grade Hopper surface.
///
/// Import this when a program deliberately reaches beyond framework mode into
/// layout contracts, segment registries, receipts, policies, migrations,
/// manifests, overlays, or cross-program interface pinning.
#[allow(ambiguous_glob_reexports, unused_imports)]
pub mod systems {
    #[cfg(any(not(target_os = "solana"), feature = "remaining-compute-units-syscall"))]
    pub use crate::compute;
    #[cfg(any(not(target_os = "solana"), feature = "remaining-compute-units-syscall"))]
    pub use crate::compute::*;
    pub use crate::interface::*;
    pub use crate::layout::*;
    pub use crate::math::*;
    pub use crate::memory::*;
    pub use crate::migration::*;
    pub use crate::policy::*;
    pub use crate::receipt::*;
    pub use crate::return_data::*;
    pub use crate::schema::*;
    pub use crate::segment::*;
    pub use crate::{
        crypto, interface, layout, math, memory, migration, policy, receipt, return_data, schema,
        segment,
    };

    pub use hopper_core::account::{
        overlay, overlay_mut, read_dynamic_u16, read_dynamic_u32, read_dynamic_u8, safe_close,
        safe_close_with_sentinel, safe_realloc, safe_realloc_bounded, write_dynamic_u16,
        write_dynamic_u32, write_dynamic_u8, DynamicView, DynamicViewMut, ReallocGuard,
        VerifiedAccount, VerifiedAccountMut, CLOSE_SENTINEL,
    };
    #[allow(deprecated)]
    pub use hopper_core::check::{find_and_verify_pda, rent_exempt_min};
    pub use hopper_core::prelude_advanced::*;
    pub use hopper_core::prelude_core::*;
    pub use hopper_runtime::CpiAccount;
    pub use hopper_runtime::{
        default_allocator, fast_entrypoint, hopper_entrypoint, hopper_exact_entrypoint,
        hopper_fast_entrypoint, hopper_lazy_entrypoint, lazy_entrypoint, no_allocator,
        nostd_panic_handler, nostd_runtime, program_entrypoint, AccountProof, BoundedSlice,
        BoundedStr, BoundedString, BoundedVec, ExecutableChecked, ExplainExternal, ExternalBytes,
        ExternalChecked, ExternalExplainSink, ExternalLens, ExternalLensValue, ExternalProof,
        ExternalResolve, HasOneChecked, HopperString, HopperVec, InstructionAccount,
        InstructionView, LayoutChecked, OwnerChecked, RemainingExternalAccounts, RemainingGroup,
        RemainingLazy, RemainingLazySlot, Seed, SeedsChecked, SignerChecked, StoredAccountMeta,
        StoredInstruction, TailCodec, TailElement, TokenExtensionsChecked, Unchecked,
        WritableChecked,
    };

    pub use crate::{
        const_assert_pod, hopper_accounts, hopper_assert_compatible, hopper_assert_fingerprint,
        hopper_check, hopper_close, hopper_dynamic_fields, hopper_dynamic_tail, hopper_error,
        hopper_init, hopper_interface, hopper_invariant, hopper_layout, hopper_load,
        hopper_manifest, hopper_register_discs, hopper_require, hopper_segment, hopper_validate,
        hopper_verify_pda, hopper_virtual, layout_migrations,
    };

    #[cfg(feature = "proc-macros")]
    pub use crate::{args, declare_program, dynamic, migrate, pod, state};
}

/// Sovereign substrate surface.
///
/// This is the lowest public layer for programs that want direct account,
/// syscall, PDA, hashing, memory, budget, and raw-entrypoint tools while still
/// staying inside Hopper's crate graph. Framework-mode code should prefer
/// `hopper::prelude::*`; systems-mode code should prefer `hopper::systems::*`.
#[allow(ambiguous_glob_reexports, unused_imports)]
pub mod substrate {
    pub use crate::return_data as hopper_return_data;
    pub use crate::{crypto, memory};
    // Compute-budget items need the SIMD-0049 syscall, which no public
    // cluster has activated; see the `remaining-compute-units-syscall`
    // feature.
    #[cfg(any(not(target_os = "solana"), feature = "remaining-compute-units-syscall"))]
    pub use crate::compute;
    #[cfg(any(not(target_os = "solana"), feature = "remaining-compute-units-syscall"))]
    pub use hopper_runtime::__hopper_native::{budget, CuBudget};
    pub use hopper_runtime::CpiAccount;
    pub use hopper_runtime::{
        AccountView, Address, InstructionAccount, InstructionView, ProgramError, ProgramResult,
        Ref, RefMut, RemainingLazy, RemainingLazySlot, Seed, Signer, StoredAccountMeta,
        StoredInstruction, SUCCESS,
    };

    pub use hopper_runtime::__hopper_native::{
        account_view, address, batch, capability, entrypoint, error, hash, introspect, lazy, lens,
        log, mem, pda, pod, raw, raw_account, raw_input, return_data, safe, syscalls, sysvar,
        verify, wire, AccountView as NativeAccountView, Address as NativeAddress, DataFingerprint,
        LamportSnapshot, ReturnData,
    };

    pub use hopper_runtime::__hopper_native::{
        find_bump_for_address, read_bump_from_account, verify_pda_from_stored_bump,
        verify_pda_strict, RuntimeAccount,
    };
}

/// First-party DeFi math helpers. Enable with `features = ["finance"]`.
#[cfg(feature = "finance")]
pub mod finance {
    pub use hopper_finance::*;
}

/// First-party lending helpers. Enable with `features = ["lending"]`.
#[cfg(feature = "lending")]
pub mod lending {
    pub use hopper_lending::*;
}

/// First-party staking helpers. Enable with `features = ["staking"]`.
#[cfg(feature = "staking")]
pub mod staking {
    pub use hopper_staking::*;
}

/// First-party vesting helpers. Enable with `features = ["vesting"]`.
#[cfg(feature = "vesting")]
pub mod vesting {
    pub use hopper_vesting::*;
}

/// First-party distribution helpers. Enable with `features = ["distribute"]`.
#[cfg(feature = "distribute")]
pub mod distribute {
    pub use hopper_distribute::*;
}

/// First-party multisig helpers. Enable with `features = ["multisig"]`.
#[cfg(feature = "multisig")]
pub mod multisig {
    pub use hopper_multisig::*;
}

/// Anchor interop helpers. Enable with `features = ["anchor-interop"]`.
#[cfg(feature = "anchor-interop")]
pub mod anchor {
    pub use hopper_anchor::*;
}

/// Explicit escape hatch for lower layers. Normal programs should not need it.
#[doc(hidden)]
pub mod internal {
    pub use crate::{hopper_core, hopper_runtime, hopper_schema, hopper_solana};
}

/// Optional Metaplex Token Metadata builders. Behind `--features metaplex`.
/// Reach for this via `hopper::hopper_metaplex::CreateMetadataAccountV3`,
/// `CreateMasterEditionV3`, `UpdateMetadataAccountV2`, plus the
/// `metadata_pda` / `master_edition_pda` PDA helpers.
#[cfg(feature = "metaplex")]
pub use hopper_metaplex;

/// Small utilities. Re-exported at the crate root so `use hopper::utils::hint::likely;`
/// just works.
pub use hopper_runtime::utils;

// Re-export macros at the crate root
pub use hopper_core::hopper_dispatch;
pub use hopper_macros::{
    const_assert_pod, hopper_accounts, hopper_assert_compatible, hopper_assert_fingerprint,
    hopper_check, hopper_close, hopper_error, hopper_init, hopper_interface, hopper_invariant,
    hopper_layout, hopper_manifest, hopper_register_discs, hopper_require, hopper_segment,
    hopper_validate, hopper_verify_pda, hopper_virtual,
};

// Schema-epoch migration: schema-epoch migration chain composition. `#[macro_export]`
// macros are always anchored at the defining crate's root, so the
// user-facing path `hopper::layout_migrations!` requires an explicit
// re-export here.
pub use hopper_runtime::layout_migrations;

// PDA signer-seed array builder (`hopper::seeds!`). Same re-export
// rationale as above: a `#[macro_export]` macro anchored in hopper-native,
// surfaced through the runtime, needs an explicit facade re-export.
pub use hopper_runtime::seeds;
// Typed multi-hop migration chain (same re-export rationale as above).
pub use hopper_runtime::migrate_chain;

/// Destructuring sugar for raw-dispatch handlers.
///
/// Replaces the common pattern:
///
/// ```ignore
/// let [user, vault, system_program, ..] = accounts else {
///     return Err(ProgramError::NotEnoughAccountKeys);
/// };
/// ```
///
/// with the tighter form:
///
/// ```ignore
/// hopper_load!(accounts => [user, vault, system_program]);
/// ```
///
/// The bindings are plain `&AccountView<'_>` references (not owned values),
/// matching the destructuring pattern. A trailing `..` is accepted and
/// discards any extra accounts. The macro bails with
/// `ProgramError::NotEnoughAccountKeys` when the slice is too short,
/// mirroring Hopper's existing idiom.
///
/// Use this in the raw-dispatch authoring style (no `#[hopper::context]`).
/// The proc-macro context already binds accounts by name, so this is only
/// useful when you are working with `&[AccountView<'_>]` directly - typically
/// inside `fn process_instruction(_, accounts: &[AccountView<'_>], _)` before
/// routing to per-variant handlers.
///
/// ## Examples
///
/// ```ignore
/// fn process_deposit(
///     program_id: &Address,
///     accounts: &[AccountView<'_>],
///     data: &[u8],
/// ) -> ProgramResult {
///     hopper_load!(accounts => [user, vault, system_program]);
///     user.require_signer()?;
///     vault.require_writable()?;
///     // ... rest of handler ...
///     Ok(())
/// }
/// ```
///
/// With a trailing rest pattern (accept more accounts, ignore them):
///
/// ```ignore
/// hopper_load!(accounts => [user, vault, ..]);
/// ```
///
/// The trailing `..` is redundant with the default behaviour (the macro
/// always accepts more accounts than declared) but is supported for
/// stylistic parity with the native Rust slice pattern.
#[macro_export]
macro_rules! hopper_load {
    ( $slice:expr => [ $($binding:ident),+ $(, ..)? $(,)? ] ) => {
        let [ $($binding,)+ .. ] = $slice else {
            return ::core::result::Result::Err(
                $crate::hopper_runtime::error::ProgramError::NotEnoughAccountKeys,
            );
        };
    };
}

/// Declare a dynamic-tail payload with bounded dynamic fields.
///
/// The generated type implements `TailCodec`, so it can be used directly with
/// `#[hopper::state(dynamic_tail = MyTail)]`. Fields are encoded in declaration
/// order. Use `HopperString<N>` for bounded UTF-8 strings and
/// `HopperVec<T, N>` for bounded element lists. The longer
/// `BoundedString<N>` and `BoundedVec<T, N>` names remain available when a
/// protocol wants the storage tradeoff to be explicit in source. For
/// Quasar-shaped account syntax, prefer `#[hopper::dynamic_account]`; use this
/// macro when you want an explicit custom `TailCodec` payload.
///
/// ```ignore
/// hopper::hopper_dynamic_tail! {
///     pub struct MultisigTail {
///         label: HopperString<32>,
///         signers: HopperVec<Address, 10>,
///     }
/// }
/// ```
#[macro_export]
macro_rules! hopper_dynamic_tail {
    (
        $(#[$meta:meta])*
        $vis:vis struct $name:ident {
            $( $field:ident : $ty:ty ),* $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Default)]
        $vis struct $name {
            $( pub $field: $ty, )*
        }

        impl $crate::__runtime::TailCodec for $name {
            const MAX_ENCODED_LEN: usize = 0 $(+ <$ty as $crate::__runtime::TailCodec>::MAX_ENCODED_LEN)*;

            #[inline]
            fn encode(
                &self,
                out: &mut [u8],
            ) -> ::core::result::Result<usize, $crate::__runtime::ProgramError> {
                let mut cursor = 0usize;
                $(
                    let written = <$ty as $crate::__runtime::TailCodec>::encode(
                        &self.$field,
                        &mut out[cursor..],
                    )?;
                    cursor = cursor
                        .checked_add(written)
                        .ok_or($crate::__runtime::ProgramError::AccountDataTooSmall)?;
                )*
                Ok(cursor)
            }

            #[inline]
            fn decode(
                input: &[u8],
            ) -> ::core::result::Result<(Self, usize), $crate::__runtime::ProgramError> {
                let mut cursor = 0usize;
                $(
                    let ($field, consumed) = <$ty as $crate::__runtime::TailCodec>::decode(
                        &input[cursor..],
                    )?;
                    cursor = cursor
                        .checked_add(consumed)
                        .ok_or($crate::__runtime::ProgramError::InvalidAccountData)?;
                )*
                Ok((Self { $( $field, )* }, cursor))
            }
        }
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __hopper_dynamic_fields_tail {
    (@emit [$($meta:tt)*] [$vis:vis] [$name:ident] [$($fields:tt)*]) => {
        $crate::hopper_dynamic_tail! {
            $($meta)*
            $vis struct $name {
                $($fields)*
            }
        }
    };

    (@parse [$($meta:tt)*] [$vis:vis] [$name:ident] [$($fields:tt)*]) => {
        $crate::__hopper_dynamic_fields_tail!(@emit [$($meta)*] [$vis] [$name] [$($fields)*]);
    };
    (@parse [$($meta:tt)*] [$vis:vis] [$name:ident] [$($fields:tt)*] ,) => {
        $crate::__hopper_dynamic_fields_tail!(@emit [$($meta)*] [$vis] [$name] [$($fields)*]);
    };

    (@parse [$($meta:tt)*] [$vis:vis] [$name:ident] [$($fields:tt)*]
        $field:ident : string < $cap:literal >, $($rest:tt)+
    ) => {
        $crate::__hopper_dynamic_fields_tail!(@parse [$($meta)*] [$vis] [$name]
            [$($fields)* $field: $crate::__runtime::HopperString<$cap>,]
            $($rest)+
        );
    };
    (@parse [$($meta:tt)*] [$vis:vis] [$name:ident] [$($fields:tt)*]
        $field:ident : string < $cap:literal > $(,)?
    ) => {
        $crate::__hopper_dynamic_fields_tail!(@emit [$($meta)*] [$vis] [$name]
            [$($fields)* $field: $crate::__runtime::HopperString<$cap>,]
        );
    };

    (@parse [$($meta:tt)*] [$vis:vis] [$name:ident] [$($fields:tt)*]
        $field:ident : vec < $ty:ty, $cap:literal >, $($rest:tt)+
    ) => {
        $crate::__hopper_dynamic_fields_tail!(@parse [$($meta)*] [$vis] [$name]
            [$($fields)* $field: $crate::__runtime::HopperVec<$ty, $cap>,]
            $($rest)+
        );
    };
    (@parse [$($meta:tt)*] [$vis:vis] [$name:ident] [$($fields:tt)*]
        $field:ident : vec < $ty:ty, $cap:literal > $(,)?
    ) => {
        $crate::__hopper_dynamic_fields_tail!(@emit [$($meta)*] [$vis] [$name]
            [$($fields)* $field: $crate::__runtime::HopperVec<$ty, $cap>,]
        );
    };

    (@parse [$($meta:tt)*] [$vis:vis] [$name:ident] [$($fields:tt)*]
        $field:ident : $ty:ty, $($rest:tt)+
    ) => {
        $crate::__hopper_dynamic_fields_tail!(@parse [$($meta)*] [$vis] [$name]
            [$($fields)* $field: $ty,]
            $($rest)+
        );
    };
    (@parse [$($meta:tt)*] [$vis:vis] [$name:ident] [$($fields:tt)*]
        $field:ident : $ty:ty $(,)?
    ) => {
        $crate::__hopper_dynamic_fields_tail!(@emit [$($meta)*] [$vis] [$name]
            [$($fields)* $field: $ty,]
        );
    };
}

/// Explicit sugar for declaring bounded dynamic-tail fields.
///
/// This is a small front end over `hopper_dynamic_tail!`. It keeps Hopper's
/// explicit fixed-body plus encoded-tail model, while letting ported programs
/// spell custom tail fields as `string<N>` and `vec<T, N>`. For a full account
/// declaration with inline tail fields, use `#[hopper::dynamic_account]`.
///
/// ```ignore
/// hopper::hopper_dynamic_fields! {
///     pub struct MultisigTail {
///         label: string<32>,
///         signers: vec<Address, 10>,
///         nonce: u32,
///     }
/// }
/// ```
#[macro_export]
macro_rules! hopper_dynamic_fields {
    (
        $(#[$meta:meta])*
        $vis:vis struct $name:ident {
            $($body:tt)*
        }
    ) => {
        $crate::__hopper_dynamic_fields_tail!(@parse [$(#[$meta])*] [$vis] [$name] [] $($body)*);
    };
}

// Ergonomic guard macros. All are `#[macro_export]` from
// hopper_runtime and are re-exported here so programs see them at
// the top-level `hopper::*` path without needing to reach through
// `hopper_runtime::`.
pub use hopper_runtime::{
    address, const_pda, declare_id, default_allocator, err, error, fast_entrypoint,
    hopper_emit_cpi, hopper_entrypoint, hopper_exact_entrypoint, hopper_fast_entrypoint,
    hopper_lazy_entrypoint, hopper_log, hopper_unsafe_region, lazy_entrypoint, msg, no_allocator,
    nostd_panic_handler, nostd_runtime, program_entrypoint, require, require_eq, require_gt,
    require_gte, require_keys_eq, require_keys_neq, require_lt, require_lte, require_neq,
};

/// Declare a bounded multi-layout interface account resolver.
///
/// Use this when one account slot may hold one of several Hopper-header layouts
/// owned by the same interface program set, such as a migration reader that
/// accepts `VaultV1` or `VaultV2`.
///
/// ```ignore
/// hopper::interface_account_set! {
///     pub struct AnyVaultAccount: VaultPrograms;
///     pub enum AnyVault {
///         V1(VaultV1),
///         V2(VaultV2),
///     }
/// }
/// ```
#[macro_export]
macro_rules! interface_account_set {
    (
        $(#[$marker_meta:meta])*
        $vis:vis struct $marker:ident : $interface:ty;
        $(#[$resolved_meta:meta])*
        $enum_vis:vis enum $resolved:ident {
            $($variant:ident($layout:ty)),+ $(,)?
        }
    ) => {
        $(#[$marker_meta])*
        #[derive(Clone, Copy, Debug, Default)]
        $vis struct $marker;

        impl $crate::__runtime::FieldMap for $marker {
            const FIELDS: &'static [$crate::__runtime::FieldInfo] = &[];
        }

        impl $crate::__runtime::LayoutContract for $marker {
            const DISC: u8 = 0;
            const VERSION: u8 = 0;
            const LAYOUT_ID: [u8; 8] = [0; 8];
            const SIZE: usize = $crate::__runtime::HopperHeader::SIZE;
        }

        impl $crate::__runtime::InterfaceAccountLayout for $marker {
            type Interface = $interface;

            #[inline]
            fn validate_interface_account(
                view: &$crate::__runtime::AccountView<'_>,
            ) -> ::core::result::Result<(), $crate::__runtime::ProgramError> {
                let data = view.try_borrow()?;
                let info = $crate::__runtime::LayoutInfo::from_data(&data)
                    .ok_or($crate::__runtime::ProgramError::AccountDataTooSmall)?;
                if false $(|| info.matches::<$layout>())+ {
                    Ok(())
                } else {
                    Err($crate::__runtime::ProgramError::InvalidAccountData)
                }
            }
        }

        $(#[$resolved_meta])*
        $enum_vis enum $resolved<'a> {
            $($variant($crate::__runtime::Ref<'a, $layout>)),+
        }

        impl $crate::__runtime::InterfaceAccountResolve for $marker {
            type Resolved<'a> = $resolved<'a>;

            #[inline]
            fn resolve<'a>(
                view: &'a $crate::__runtime::AccountView<'a>,
            ) -> ::core::result::Result<Self::Resolved<'a>, $crate::__runtime::ProgramError> {
                let info = {
                    let data = view.try_borrow()?;
                    $crate::__runtime::LayoutInfo::from_data(&data)
                        .ok_or($crate::__runtime::ProgramError::AccountDataTooSmall)?
                };
                $(
                    if info.matches::<$layout>() {
                        return Ok($resolved::$variant(view.load_cross_program::<$layout>()?));
                    }
                )+
                Err($crate::__runtime::ProgramError::InvalidAccountData)
            }
        }
    };
}

/// Generate the small runtime bridge for a `#[program(entrypoint = false)]`
/// module.
///
/// New programs do not need this macro: `#[program]` emits the same reviewed
/// Hopper entrypoint bridge automatically. Keep `program_dispatch!` for
/// compatibility and for unusual crates that intentionally disable the
/// automatic bridge.
///
/// ```ignore
/// #[program(entrypoint = false)]
/// mod counter_program {
///     // handlers
/// }
///
/// hopper::program_dispatch!(counter_program);
/// ```
#[macro_export]
macro_rules! program_dispatch {
    ($program_mod:ident) => {
        #[cfg(target_os = "solana")]
        $crate::program_entrypoint!(__hopper_process_instruction);

        #[doc(hidden)]
        fn __hopper_process_instruction(
            program_id: &$crate::__runtime::Address,
            accounts: &[$crate::__runtime::AccountView<'_>],
            instruction_data: &[u8],
        ) -> ::core::result::Result<(), $crate::__runtime::ProgramError> {
            let mut ctx = $crate::prelude::Context::new(program_id, accounts, instruction_data);
            $program_mod::process_instruction(&mut ctx)
        }
    };
}

/// `(user tokens or default)` selector for `program_manifest!`'s
/// optional keys: expands to the user-supplied expression when present,
/// the default otherwise.
#[doc(hidden)]
#[macro_export]
macro_rules! __hopper_manifest_default {
    (() ($($default:tt)*)) => { $($default)* };
    (($value:expr) ($($default:tt)*)) => { $value };
}

/// Export the program-wide schema manifest with near-zero authoring.
///
/// Expands to `pub static PROGRAM_MANIFEST: hopper_schema::ProgramManifest`,
/// the export `hopper compile --emit manifest --package <name>` renders
/// to `hopper.manifest.json`. Everything deep is pulled from macro-
/// generated metadata, so the published schema is built from the SAME
/// consts the runtime enforces and cannot drift from the code:
///
/// - **instructions / contexts** come from the named `#[hopper::program]`
///   module's `__HOPPER_INSTRUCTION_DESCRIPTORS` /
///   `__HOPPER_CONTEXT_DESCRIPTORS` statics (one instruction row per
///   typed handler, wired to each context's `SCHEMA_METADATA`,
///   `STRICT_WRITES`, `WRITE_RANGES`, `MUTATION_COMPLETE`,
///   `LAMPORT_ACCOUNTS`, `RECEIPT_EXPECTED`);
/// - **layouts** are each listed type's macro-generated
///   `LAYOUT_MANIFEST` (`#[account]` / `#[hopper::state]`);
/// - **events** are each listed type's `EVENT_DESCRIPTOR`
///   (`#[hopper::event]`);
/// - **errors** are each listed type's `ERROR_DESCRIPTORS`
///   (`#[hopper::error_code]`): name, code, invariant and message, in
///   declaration order;
/// - **revisions** binds a required account name to one
///   [shared revision](crate::migration::SharedRevision) across instructions.
///   For example, `revisions = [record = CURRENT]` brings the record into generated
///   builders. The exported manifest also drives snapshot readers for the
///   instance and record from one RPC context. Use distinct role names for
///   previous and current records.
///   The handler still calls `open` or `register` on chain.
/// - **name / version / description** default to the crate's
///   `CARGO_PKG_*` values; pass `name = ...`, `version = ...`, or
///   `description = ...` to override.
///
/// The author writes one short block naming the program module and the
/// layout/event types (Rust has no sound compile-time type registry, so
/// the explicit lists are the honest v1). Invoke at crate root, the
/// manifest exporter resolves `<crate>::PROGRAM_MANIFEST`:
///
/// ```ignore
/// hopper::program_manifest! {
///     program = counter_program,
///     layouts = [Counter],
///     events = [Deposited],
///     errors = [CounterError],
/// }
/// ```
#[macro_export]
macro_rules! program_manifest {
    (
        program = $program_mod:ident
        $(, name = $name:expr)?
        $(, version = $version:expr)?
        $(, description = $description:expr)?
        $(, layouts = [ $($layout:ty),* $(,)? ])?
        $(, events = [ $($event:ty),* $(,)? ])?
        $(, errors = [ $($error:ty),* $(,)? ])?
        $(, facts = [ $($fact:ident),* $(,)? ])?
        $(, revisions = [ $($role:ident = $revision:path),+ $(,)? ])?
        $(,)?
    ) => {
        /// Program-wide schema manifest (exported by
        /// [`hopper::program_manifest!`](macro@hopper::program_manifest)).
        ///
        /// `hopper compile --emit manifest` renders this static, built
        /// from the same macro-generated consts the runtime enforces,
        /// to `hopper.manifest.json`.
        pub static PROGRAM_MANIFEST: $crate::hopper_schema::ProgramManifest =
            $crate::hopper_schema::ProgramManifest {
                errors: {
                    const __HOPPER_ERROR_COUNT: usize =
                        0 $($( + <$error>::ERROR_DESCRIPTORS.len() )*)?;
                    const __HOPPER_ERRORS:
                        [$crate::hopper_schema::ErrorDescriptor; __HOPPER_ERROR_COUNT] = {
                        #[allow(unused_mut)]
                        let mut rows = [$crate::hopper_schema::ErrorDescriptor::EMPTY;
                            __HOPPER_ERROR_COUNT];
                        #[allow(unused_mut, unused_variables)]
                        let mut at = 0;
                        $($(
                            let listed = <$error>::ERROR_DESCRIPTORS;
                            let mut index = 0;
                            while index < listed.len() {
                                rows[at] = listed[index];
                                at += 1;
                                index += 1;
                            }
                        )*)?
                        rows
                    };
                    &__HOPPER_ERRORS
                },
                name: $crate::__hopper_manifest_default!(
                    ($($name)?) (env!("CARGO_PKG_NAME"))
                ),
                version: $crate::__hopper_manifest_default!(
                    ($($version)?) (env!("CARGO_PKG_VERSION"))
                ),
                description: $crate::__hopper_manifest_default!(
                    ($($description)?) (env!("CARGO_PKG_DESCRIPTION"))
                ),
                layouts: &[ $($( <$layout>::LAYOUT_MANIFEST ),*)? ],
                layout_metadata: &[],
                instructions: $program_mod::__HOPPER_INSTRUCTION_DESCRIPTORS,
                events: &[ $($( <$event>::EVENT_DESCRIPTOR ),*)? ],
                policies: &[],
                compatibility_pairs: &[],
                tooling_hints: &[],
                contexts: $program_mod::__HOPPER_CONTEXT_DESCRIPTORS,
                address_recipes: &[],
            };

        /// The `#[check]` rules of every listed layout, exported under
        /// the manifest's `fieldRules` key so an upgrade review sees a
        /// loosened bound the way it sees a dropped signer.
        pub static PROGRAM_FIELD_RULES: &[$crate::hopper_schema::LayoutRules] = &[
            $($( $crate::hopper_schema::LayoutRules {
                layout: <$layout>::LAYOUT_MANIFEST.name,
                rules: <$layout>::FIELD_RULES,
            } ),*)?
        ];

        /// Indexed layouts described by a contiguous lane count.
        pub static PROGRAM_INDEXES: &[Option<$crate::hopper_schema::LayoutIndex>] = &[
            $($( {
                #[allow(unused_imports)]
                use $crate::hopper_schema::DefaultLayoutIndex as _;
                <$layout>::HOPPER_INDEX
            } ),*)?
        ];

        /// Indexed layouts addressed by a sparse page mask.
        pub static PROGRAM_MASKED_INDEXES: &[Option<$crate::hopper_schema::MaskedLayoutIndex>] = &[
            $($( {
                #[allow(unused_imports)]
                use $crate::hopper_schema::DefaultLayoutIndex as _;
                <$layout>::HOPPER_MASKED_INDEX
            } ),*)?
        ];

        /// Indexed layouts with one compiled routing bit per slot.
        pub static PROGRAM_BANKED_INDEXES: &[Option<$crate::hopper_schema::BankedLayoutIndex>] = &[
            $($( {
                #[allow(unused_imports)]
                use $crate::hopper_schema::DefaultLayoutIndex as _;
                <$layout>::HOPPER_BANKED_INDEX
            } ),*)?
        ];

        /// [`PROGRAM_MANIFEST`] with what only a build off chain can read
        /// written into its rows: the manifest an off-chain caller builds
        /// from.
        ///
        /// A row is compiled before a constant or a program type has a
        /// value, so the static has neither the address of a fixed
        /// account nor the bytes of a seed that is a constant by name.
        /// This reads both once, the first time it is called. A fixed
        /// account gets its address. A constant seed, and a literal seed
        /// with an escape in it, is written as its bytes. It also has
        /// the program's address recipes, which say where an account
        /// under another program is: a wallet's token account for one.
        /// It is not in the program's on-chain build.
        ///
        /// The release binding commits to [`PROGRAM_MANIFEST`], which
        /// spells each seed the way the source does. Compare a deployed
        /// program against the static, or against the manifest `hopper
        /// compile --emit manifest` prints, and not against this.
        #[cfg(not(target_os = "solana"))]
        #[allow(dead_code)]
        pub fn program_manifest() -> &'static $crate::hopper_schema::ProgramManifest {
            extern crate std;
            static FILLED: std::sync::OnceLock<$crate::hopper_schema::ProgramManifest> =
                std::sync::OnceLock::new();
            FILLED.get_or_init(|| {
                let mut seeds = std::vec::Vec::new();
                $program_mod::__hopper_visit_seed_bytes(&mut |name, role, place, bytes| {
                    seeds.push((name, role, place, std::vec::Vec::from(bytes)));
                });
                let seeds: std::vec::Vec<_> = seeds
                    .iter()
                    .map(|(name, role, place, bytes)| (*name, *role, *place, bytes.as_slice()))
                    .collect();
                // An address under another program is in no row. Its
                // recipe says where it is, so a caller that builds from
                // this finds a wallet's token account as a generated
                // client does.
                let mut recipes = std::vec::Vec::new();
                $program_mod::__hopper_visit_address_recipes(&mut |name, recipe| {
                    recipes.extend(
                        $crate::hopper_schema::placement::AddressRecipe::read(name, recipe),
                    );
                });
                let mut filled = __hopper_spelled_manifest().with_seed_bytes(&seeds);
                filled.address_recipes = std::boxed::Box::leak(recipes.into_boxed_slice());
                filled
            })
        }

        /// [`PROGRAM_MANIFEST`] with the address of each fixed account in
        /// its row and every seed as the source spells it: the rows
        /// `hopper compile --emit manifest` prints. The bytes of a
        /// constant seed go out beside them, in the address recipes.
        #[cfg(not(target_os = "solana"))]
        #[doc(hidden)]
        #[allow(dead_code)]
        pub fn __hopper_spelled_manifest() -> $crate::hopper_schema::ProgramManifest {
            extern crate std;
            let mut fixed = std::vec::Vec::new();
            $program_mod::__hopper_visit_fixed_addresses(&mut |name, role, address| {
                fixed.push((name, role, address));
            });
            $(
                PROGRAM_MANIFEST.add_revision_addresses(
                    &mut fixed,
                    &[$((
                        stringify!($role),
                        $crate::migration::SharedRevision::address(&$revision).to_bytes(),
                    )),+],
                );
            )?
            let mut grouped = std::vec::Vec::new();
            $program_mod::__hopper_visit_group_addresses(
                &mut |name, group, account, address| {
                    grouped.push((name, group, account, address));
                },
            );
            PROGRAM_MANIFEST
                .with_account_addresses(&fixed)
                .with_group_addresses(&grouped)
        }

        #[cfg(test)]
        #[doc(hidden)]
        fn __hopper_visit_shared_revisions(_visit: &mut dyn ::core::ops::FnMut(&dyn ::core::fmt::Display)) {
            $($(_visit(&$crate::hopper_schema::codama::RevisionJson(
                stringify!($role), &$revision
            ));)+)?
        }

        /// Manifest printer behind `hopper compile --emit manifest --package`.
        ///
        /// The CLI runs `cargo test --lib -- __hopper_print_manifest
        /// --nocapture` on the program crate and reads the JSON printed
        /// between two marker lines, the way Anchor builds its IDL. A test
        /// binary compiles the crate source directly, so this works for a
        /// program crate whose `crate-type` is `["cdylib"]` alone and needs
        /// no scratch harness that links the crate as a library.
        #[cfg(test)]
        #[doc(hidden)]
        mod __hopper_manifest_export {
            extern crate std;

            #[test]
            fn __hopper_print_manifest() {
                let mut rows = std::vec::Vec::new();
                super::$program_mod::__hopper_visit_address_recipes(&mut |name, recipe| {
                    rows.push(std::format!(r#"{{"instruction":"{}","pda":{}}}"#, name, recipe));
                });
                let recipes = (!rows.is_empty()).then(|| std::format!(
                    r#"{{"schema":"hopper.address-recipes.v1","entries":[{}]}}"#, rows.join(",")
                ));
                // The address of a program account, or of one checked
                // against a constant, has a value here and not where the
                // rows are compiled. It is written into the printed rows.
                // A seed stays as the source spells it, which is what the
                // release binding commits to, and a recipe carries the
                // bytes of a constant.
                let manifest = super::__hopper_spelled_manifest();
                let mut revisions = std::vec::Vec::new();
                super::__hopper_visit_shared_revisions(&mut |row| {
                    revisions.push(std::format!("{row}"));
                });
                let revisions_json = (!revisions.is_empty())
                    .then(|| std::format!("[{}]", revisions.join(",")));
                let facts: &[(&str, &dyn $crate::hopper_core::check::DescribeAccountFact)] =
                    &[ $($( (stringify!($fact), &super::$fact) ),*)? ];
                let facts_json = (!facts.is_empty()).then(|| {
                    let mut entries = std::vec::Vec::new();
                    for (name, fact) in facts {
                        let mut steps = std::vec::Vec::new();
                        fact.visit_steps(&mut |step| steps.push(std::format!("{step}")));
                        entries.push(std::format!(r#""{}":[{}]"#, name, steps.join(",")));
                    }
                    std::format!("{{{}}}", entries.join(","))
                });
                std::print!(
                    "\n{}\n{}\n{}\n",
                    $crate::hopper_schema::codama::MANIFEST_EXPORT_BEGIN,
                    $crate::hopper_schema::codama::ManifestJsonWithIndexes(
                        &manifest,
                        super::PROGRAM_FIELD_RULES,
                        super::PROGRAM_INDEXES,
                    ).with_revisions(
                        Some(super::$program_mod::__HOPPER_SOURCE_CALLS_JSON),
                        recipes.as_deref(), super::PROGRAM_MASKED_INDEXES,
                        super::PROGRAM_BANKED_INDEXES, facts_json.as_deref(),
                        revisions_json.as_deref(),
                    ),
                    $crate::hopper_schema::codama::MANIFEST_EXPORT_END,
                );
            }
        }

        /// SHA-256 commitment to the program's canonical executable
        /// interface declaration.
        #[allow(unexpected_cfgs)]
        #[cfg(target_os = "solana")]
        pub const PROGRAM_INTERFACE_COMMITMENT: [u8; 32] =
            $crate::hopper_schema::release_binding::interface_commitment(
                &PROGRAM_MANIFEST,
            );

        // Keep one structured record in the Solana release ELF. Host tooling
        // computes the same commitment from PROGRAM_MANIFEST at runtime, which
        // avoids forcing large manifests through rustc's host const evaluator.
        #[doc(hidden)]
        #[allow(unexpected_cfgs)]
        #[cfg(target_os = "solana")]
        #[no_mangle]
        pub static __HOPPER_RELEASE_BINDING_V1:
            [u8; $crate::hopper_schema::release_binding::RELEASE_BINDING_RECORD_LEN] =
            $crate::hopper_schema::release_binding::release_binding_record_from_commitment(
                PROGRAM_INTERFACE_COMMITMENT,
            );
    };
}

/// Layout selection for **new** program accounts. Import
/// `hopper::managed::{account, Accounts}` alongside the prelude. A fixed
/// first seed can gain eight fingerprint bytes, changing the PDA. Use the
/// ordinary macros for deployed declarations and pin live layouts with
/// `layout_lock`. Explicit storage choices always take precedence.
#[cfg(feature = "proc-macros")]
pub mod managed {
    pub use hopper_macros_proc::{managed_account as account, ManagedAccounts as Accounts};
}

// Optional proc macro re-exports (enabled with `proc-macros` feature)
#[cfg(feature = "proc-macros")]
pub use hopper_macros_proc::{
    account, accounts, args, canonical_pda, constant, context, crank, declare_program, dynamic,
    dynamic_account, error as error_code, event, hopper_args, hopper_constant, hopper_context,
    hopper_crank, hopper_dynamic, hopper_dynamic_account, hopper_event, hopper_migrate, hopper_pod,
    hopper_state, hopper_unit_enum, migrate, pod, state, unit_enum, AccountGroup, Accounts,
    HopperInitSpace, OneOf,
};

/// Generate a Hopper program's instruction dispatcher from its annotated handlers.
#[cfg(feature = "proc-macros")]
#[doc(inline)]
pub use hopper_macros_proc::__hopper_facade_program as program;

/// Generate a Hopper program's instruction dispatcher from its annotated handlers.
#[cfg(feature = "proc-macros")]
#[doc(inline)]
pub use hopper_macros_proc::__hopper_facade_program as hopper_program;

#[doc(hidden)]
#[cfg(feature = "proc-macros")]
pub use hopper_macros_proc::__hopper_source_calls_json;

// Private re-export for generated code to reference runtime types
#[doc(hidden)]
pub mod __runtime {
    pub use hopper_runtime::__hopper_field_validation;
    pub use hopper_runtime::__hopper_named;
    pub use hopper_runtime::__hopper_named_refusal;
    pub use hopper_runtime::__hopper_named_try;
    pub use hopper_runtime::__hopper_named_value;
    pub use hopper_runtime::__hopper_note;
    pub use hopper_runtime::choice;
    pub use hopper_runtime::group;
    pub use hopper_runtime::ix;
    pub use hopper_runtime::layout;
    pub use hopper_runtime::layout::AccountFields;
    pub use hopper_runtime::rent;
    pub use hopper_runtime::token_2022_ext;
    pub use hopper_runtime::ProgramResult;
    pub use hopper_runtime::ERR_TOO_MANY_ACCOUNTS;
    pub use hopper_runtime::{
        apply_pending_migrations, borrow_address_slice, borrow_bounded_str, read_tail,
        read_tail_len, replace_tail_field, seq_capacity_for, seq_region_bytes_for, tail_capacity,
        tail_payload, transfer_lamports, vec_field_extent, write_tail, write_tail_payload, Account,
        AccountChoice, AccountLayout, AccountView, Address, BorshArray, BorshReader, BorshSeq,
        BorshView, BoundedString, BoundedVec, ChoiceArm, ChoiceKey, Context, ExternalOverlay,
        ExternalZeroCopy, FieldInfo, FieldMap, HopperHeader, HopperInstructionPolicy,
        HopperProgramPolicy, HopperProgramProfile, HopperSigner, HopperString, HopperVec,
        InitAccount, InstructionAccount, InstructionView, Interface, InterfaceAccount,
        InterfaceAccountLayout, InterfaceAccountResolve, InterfaceSpec, LayoutContract, LayoutInfo,
        LayoutMigration, MigrationEdge, Pod, Program, ProgramError, ProgramId, Ref, RefMut, Seed,
        SegRef, SegRefMut, SegmentLease, SegmentsMut, SeqElement, SeqTailRead, SeqTailWrite,
        Signer, SystemAccount, SystemId, TailBytes, TailCodec, TailElement, TailSeq, TailSeqIter,
        TailSeqMut, TailStr, UncheckedAccount, Zeroable, MAX_TX_ACCOUNTS, SEQ_LEN_PREFIX,
    };
    pub use hopper_runtime::{check_choice_flags, choice_meta, choose_for_field};
    pub use hopper_runtime::{EnumByte, OptionByte, UnitEnum};

    // Crank marker type plus dynamic-CPI builder, emitted by
    // `#[hopper::crank]` and by hand-written programs that need
    // variable-length CPIs respectively. Exposed through this
    // doc-hidden module so user code never reaches into
    // `hopper_runtime::*` directly.
    pub use hopper_runtime::crank::CrankMarker;
    pub use hopper_runtime::dyn_cpi::DynCpi;

    // The count-exact entrypoint's per-instruction helpers return the
    // entry code, mapping a refusal through the runtime's cold converter,
    // and restate the account count the entrypoint already tested.
    pub use hopper_runtime::{assume_entry_checked, entry_refusal, entry_refusal_single};

    // `#[hopper::state]` and `#[hopper::pod]` emit Hopper-owned
    // zero-copy proofs through this path so user code never needs a
    // direct runtime-internals dependency.
    pub use hopper_runtime::__hopper_native;

    // Doc-hidden re-export of the
    // sealed-trait module so macros can emit
    // `unsafe impl ::hopper::__runtime::__sealed::HopperZeroCopySealed for Foo {}`
    // without the user ever naming the private module.
    pub use hopper_runtime::__sealed;

    // Re-export `hopper_runtime::token` so `#[hopper::context]` can
    // emit `::hopper::__runtime::token::require_token_mint(...)`
    // without dragging the user into a direct `hopper_runtime`
    // dependency. The helpers (require_token_mint / require_mint_*
    // / require_token_authority) are read-only account-byte
    // preconditions used to lower Anchor's `token::mint`,
    // `mint::authority`, etc. constraints to a single inline check.
    pub use hopper_runtime::token;

    // Write-policy generation: `#[hopper::context(strict_writes)]` emits a
    // `static ::hopper::__runtime::write_policy::WritePolicy` compiled
    // from the context's `mut` / `mut(seg, ...)` declarations and
    // installs it on the raw context during `bind()`.
    pub use hopper_runtime::write_policy;

    // Self-CPI events: `#[hopper::context(event_cpi)]` emits
    // `::hopper::__runtime::cpi_event::verify_event_authority(...)` at
    // bind and an `emit_event_cpi` method on the bound context;
    // `#[hopper::event]` implements `cpi_event::CpiEvent`; and the
    // `#[hopper::program]` dispatcher routes the reserved
    // `[0xE0, 0x1E]` marker to `cpi_event::handle_event_sink`.
    pub use hopper_runtime::cpi_event;
}
