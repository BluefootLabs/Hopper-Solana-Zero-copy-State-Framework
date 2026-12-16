//! # Hopper Macros (Declarative)
//!
//! **Support infrastructure, not the main public entry.** These
//! `macro_rules!` macros generate layout structure, field metadata, and
//! validation primitives at compile time. They are deliberately limited
//! to *structure* generation: no hidden runtime logic, no surprise
//! control flow, no validation engines.
//!
//! Programs that want richer DX should enable the `proc-macros` feature
//! and reach for `#[hopper::state]`, `#[hopper::context]`, and
//! `#[hopper::program]` in the `hopper-derive` package. Programs that prefer a
//! zero-tool-chain authoring path can use these declarative macros
//! directly, both paths lower to the same runtime.
//!
//! ## Topical index
//!
//! | Section            | Macros |
//! |--------------------|--------|
//! | Layout             | `hopper_layout!` |
//! | Validation         | `hopper_check!`, `hopper_error!`, `hopper_require!` |
//! | Lifecycle          | `hopper_init!`, `hopper_close!` |
//! | Dispatch           | `hopper_register_discs!` |
//! | PDA                | `hopper_verify_pda!` |
//! | Invariants         | `hopper_invariant!` |
//! | Manifest           | `hopper_manifest!` |
//! | Segments           | `hopper_segment!` |
//! | Pipelines          | `hopper_validate!` |
//! | Virtual state      | `hopper_virtual!` |
//! | Compat / ABI       | `hopper_assert_compatible!`, `hopper_assert_fingerprint!`, `const_assert_pod!` |
//! | Cross-program      | `hopper_interface!` |
//! | Account structs    | `hopper_accounts!` |
//!
//! Every macro below is `#[macro_export]`ed and usable from the root of
//! the `hopper-macros` crate regardless of the section banner it lives
//! under. The banners exist only to help readers navigate the file.

#![no_std]

// -- Section: Layout ----------------------------------------

/// Define a zero-copy account layout.
///
/// Generates a `#[repr(C)]` struct with:
/// - 16-byte Hopper header
/// - Alignment-1 fields
/// - Deterministic `LAYOUT_ID` via SHA-256
/// - Tiered loading: `load`, `load_mut`, `load_cross_program`, `load_compatible`, `load_unverified`
/// - Compile-time size and alignment assertions
///
/// # Example
///
/// ```ignore
/// hopper_layout! {
///     pub struct Vault, disc = 1, version = 1 {
///         authority: [u8; 32]  = 32,
///         mint:      [u8; 32]  = 32,
///         balance:   WireU64   = 8,
///         bump:      u8        = 1,
///     }
/// }
/// ```
#[macro_export]
macro_rules! hopper_layout {
    (
        $(#[$attr:meta])*
        pub struct $name:ident, disc = $disc:literal, version = $ver:literal
        {
            $(
                $(#[$field_attr:meta])*
                $field:ident : $fty:ty = $fsize:literal
            ),+ $(,)?
        }
    ) => {
        $(#[$attr])*
        #[derive(Clone, Copy)]
        #[repr(C)]
        pub struct $name {
            pub header: $crate::hopper_core::account::AccountHeader,
            $(
                $(#[$field_attr])*
                pub $field: $fty,
            )+
        }

        // Compile-time assertions
        const _: () = {
            // Size check: header + sum of field sizes
            let expected = $crate::hopper_core::account::HEADER_LEN $( + $fsize )+;
            assert!(
                core::mem::size_of::<$name>() == expected,
                "Layout size mismatch: struct size != declared field sizes + header"
            );
            // Alignment-1 check
            assert!(
                core::mem::align_of::<$name>() == 1,
                "Layout alignment must be 1 for zero-copy safety"
            );
            // This layout's `&mut` starts at byte 0 and its compatible
            // loads test the discriminator alone, so with the
            // discriminator of the layouts that declare seeds it would
            // load their accounts and cover the seeds they store.
            assert!(
                !$crate::hopper_runtime::layout::SEEDED_DISC_RESERVED
                    || $disc != $crate::hopper_runtime::layout::SEEDED_DISC,
                "discriminator 0x5D is reserved for layouts that declare seeds. Pick another, or build with the `legacy-disc-5d` feature if accounts of this layout are already deployed"
            );
        };

        const _: fn() = || {
            fn __hopper_require_pod<T: $crate::hopper_core::account::Pod>() {}
            $(__hopper_require_pod::<$fty>();)+
        };

        unsafe impl $crate::hopper_core::account::Zeroable for $name {}

        // SAFETY: #[repr(C)] over alignment-1 fields, all bit patterns valid
        // for the constituent Pod types (header, wire integers, byte arrays).
        unsafe impl $crate::hopper_core::account::Pod for $name {
            #[inline]
            fn validate_value(&self) -> $crate::hopper_runtime::__hopper_native::ProgramResult {
                $($crate::hopper_core::account::Pod::validate_value(&self.$field)?;)+
                ::core::result::Result::Ok(())
            }
        }

        // SAFETY: the seal repeats the `Pod` contract (fixed size, alignment 1,
        // no padding, no pointers, every bit pattern valid), which the
        // field proofs this macro emits establish for the type.
        //
        // The seal. `hopper_layout!` stamps the
        // framework-defined marker so the `ZeroCopy` blanket picks up
        // declarative layouts the same way it picks up `#[hopper::state]`
        // ones.
        unsafe impl $crate::hopper_runtime::__sealed::HopperZeroCopySealed for $name {}

        impl $crate::hopper_core::account::FixedLayout for $name {
            const SIZE: usize = $crate::hopper_core::account::HEADER_LEN $( + $fsize )+;
        }

        impl $crate::hopper_core::field_map::FieldMap for $name {
            const FIELDS: &'static [$crate::hopper_core::field_map::FieldInfo] = {
                const FIELD_COUNT: usize = 0 $( + { let _ = stringify!($field); 1 } )+;
                const NAMES: [&str; FIELD_COUNT] = [ $( stringify!($field) ),+ ];
                const SIZES: [usize; FIELD_COUNT] = [ $( $fsize ),+ ];
                const FIELDS: [$crate::hopper_core::field_map::FieldInfo; FIELD_COUNT] = {
                    let mut result = [$crate::hopper_core::field_map::FieldInfo::new("", 0, 0); FIELD_COUNT];
                    let mut offset = $crate::hopper_core::account::HEADER_LEN;
                    let mut index = 0;
                    while index < FIELD_COUNT {
                        result[index] = $crate::hopper_core::field_map::FieldInfo::new(
                            NAMES[index],
                            offset,
                            SIZES[index],
                        );
                        offset += SIZES[index];
                        index += 1;
                    }
                    result
                };
                &FIELDS
            };
        }

        impl $crate::hopper_runtime::LayoutContract for $name {
            const DISC: u8 = $disc;
            const VERSION: u8 = $ver;
            const LAYOUT_ID: [u8; 8] = $name::LAYOUT_ID;
            const SIZE: usize = $name::LEN;
            const TYPE_OFFSET: usize = 0;
            const HEADER_IDENTITY: bool = true;
        }

        impl $crate::hopper_runtime::layout::FixedSpace for $name {
            const SPACE: usize = $name::LEN;
        }

        impl $crate::hopper_schema::SchemaExport for $name {
            fn layout_manifest() -> $crate::hopper_schema::LayoutManifest {
                const FIELD_COUNT: usize = 0 $( + { let _ = stringify!($field); 1 } )+;
                const SIZES: [u16; FIELD_COUNT] = [ $( $fsize ),+ ];
                const NAMES: [&str; FIELD_COUNT] = [ $( stringify!($field) ),+ ];
                const TYPES: [&str; FIELD_COUNT] = [ $( stringify!($fty) ),+ ];
                // What each field's type declares it is, behind an alias or not.
                const KINDS: [$crate::hopper_schema::ArgKind; FIELD_COUNT] = {
                    #[allow(unused_imports)]
                    use $crate::hopper_schema::UndeclaredFieldKind as _;
                    [ $( $crate::hopper_schema::FieldKindOf::<$fty>::KIND ),+ ]
                };
                const FIELDS: [$crate::hopper_schema::FieldDescriptor; FIELD_COUNT] = {
                    let mut result = [$crate::hopper_schema::FieldDescriptor {
                        name: "", canonical_type: "", size: 0, offset: 0,
                        intent: $crate::hopper_schema::FieldIntent::Custom,
                        kind: $crate::hopper_schema::ArgKind::Undeclared,
                    }; FIELD_COUNT];
                    let mut offset = $crate::hopper_core::account::HEADER_LEN as u16;
                    let mut index = 0;
                    while index < FIELD_COUNT {
                        result[index] = $crate::hopper_schema::FieldDescriptor {
                            name: NAMES[index],
                            canonical_type: TYPES[index],
                            size: SIZES[index],
                            offset,
                            intent: $crate::hopper_schema::FieldIntent::Custom,
                            kind: KINDS[index],
                        };
                        offset += SIZES[index];
                        index += 1;
                    }
                    result
                };
                $crate::hopper_schema::LayoutManifest {
                    name: stringify!($name),
                    version: <$name>::VERSION,
                    disc: <$name>::DISC,
                    layout_id: <$name>::LAYOUT_ID,
                    total_size: <$name>::LEN,
                    has_dynamic_tail: false,
                    field_count: FIELD_COUNT,
                    fields: &FIELDS,
                }
            }
        }

        impl $name {
            /// Total byte size of this layout.
            pub const LEN: usize = $crate::hopper_core::account::HEADER_LEN $( + $fsize )+;

            /// Discriminator tag.
            pub const DISC: u8 = $disc;

            /// Layout version.
            pub const VERSION: u8 = $ver;

            /// Deterministic layout fingerprint.
            ///
            /// SHA-256 of: `"hopper:v1:Name:version:field:type:size,..."`
            /// First 8 bytes for efficient comparison.
            pub const LAYOUT_ID: [u8; 8] = {
                // Build the canonical hash input at compile time
                const INPUT: &str = concat!(
                    "hopper:v1:",
                    stringify!($name), ":",
                    stringify!($ver), ":",
                    $( stringify!($field), ":", stringify!($fty), ":", stringify!($fsize), ",", )+
                );
                const HASH: [u8; 32] = $crate::hopper_core::__sha256_const(INPUT.as_bytes());
                [
                    HASH[0], HASH[1], HASH[2], HASH[3],
                    HASH[4], HASH[5], HASH[6], HASH[7],
                ]
            };

            /// Zero-copy overlay over an already-borrowed byte slice (immutable).
            ///
            /// Prefer [`Self::load`] for account data so owner/header checks and
            /// Hopper borrow tracking stay in force. Use this helper for tests,
            /// scratch buffers, and explicitly sliced extension segments whose
            /// surrounding account was already validated.
            #[inline(always)]
            pub fn overlay(data: &[u8]) -> Result<&Self, $crate::hopper_runtime::error::ProgramError> {
                $crate::hopper_core::account::pod_from_bytes::<Self>(data)
            }

            /// Zero-copy overlay over an already-borrowed byte slice (mutable).
            ///
            /// Prefer [`Self::load_mut`] for account data so owner/header checks,
            /// writable checks, and Hopper borrow tracking stay in force. Use this
            /// helper for tests, scratch buffers, and explicitly sliced extension
            /// segments whose surrounding account was already validated.
            #[inline(always)]
            pub fn overlay_mut(data: &mut [u8]) -> Result<&mut Self, $crate::hopper_runtime::error::ProgramError> {
                $crate::hopper_core::account::pod_from_bytes_mut::<Self>(data)
            }

            /// Tier 1: Full validation load (own program accounts).
            ///
            /// Validates: owner + discriminator + version + layout_id + exact size.
            #[inline]
            pub fn load<'a>(
                account: &'a $crate::hopper_runtime::AccountView<'a>,
                program_id: &$crate::hopper_runtime::Address,
            ) -> Result<
                $crate::hopper_core::account::VerifiedAccount<'a, Self>,
                $crate::hopper_runtime::error::ProgramError,
            > {
                $crate::hopper_core::check::check_owner(account, program_id)?;
                let data = account.try_borrow()?;
                $crate::hopper_core::account::check_header(
                    &*data,
                    Self::DISC,
                    Self::VERSION,
                    &Self::LAYOUT_ID,
                )?;
                $crate::hopper_core::check::check_size(&*data, Self::LEN)?;
                $crate::hopper_core::account::VerifiedAccount::from_ref(data)
            }

            /// Tier 1m: Full validation load (mutable).
            #[inline]
            pub fn load_mut<'a>(
                account: &'a $crate::hopper_runtime::AccountView<'a>,
                program_id: &$crate::hopper_runtime::Address,
            ) -> Result<
                $crate::hopper_core::account::VerifiedAccountMut<'a, Self>,
                $crate::hopper_runtime::error::ProgramError,
            > {
                $crate::hopper_core::check::check_owner(account, program_id)?;
                $crate::hopper_core::check::check_writable(account)?;
                let data = account.try_borrow_mut()?;
                $crate::hopper_core::account::check_header(
                    &*data,
                    Self::DISC,
                    Self::VERSION,
                    &Self::LAYOUT_ID,
                )?;
                $crate::hopper_core::check::check_size(&*data, Self::LEN)?;
                $crate::hopper_core::account::VerifiedAccountMut::from_ref_mut(data)
            }

            /// Tier 2: Foreign account load (cross-program reads).
            ///
            /// Validates: owner + layout_id + exact size (no disc/version check).
            ///
            /// **Deprecated:** Renamed to `load_cross_program()` for clarity.
            #[deprecated(since = "0.2.0", note = "renamed to load_cross_program()")]
            #[inline]
            pub fn load_foreign<'a>(
                account: &'a $crate::hopper_runtime::AccountView<'a>,
                expected_owner: &$crate::hopper_runtime::Address,
            ) -> Result<
                $crate::hopper_core::account::VerifiedAccount<'a, Self>,
                $crate::hopper_runtime::error::ProgramError,
            > {
                $crate::hopper_core::check::check_owner(account, expected_owner)?;
                let data = account.try_borrow()?;
                let layout_id = $crate::hopper_core::account::read_layout_id(&*data)?;
                if layout_id != Self::LAYOUT_ID {
                    return Err($crate::hopper_runtime::error::ProgramError::InvalidAccountData);
                }
                $crate::hopper_core::check::check_size(&*data, Self::LEN)?;
                $crate::hopper_core::account::VerifiedAccount::from_ref(data)
            }

            /// Cross-program account load (reads accounts owned by other programs).
            ///
            /// Validates: owner + layout_id + exact size (no disc/version check).
            /// This is the successor to `load_foreign()` with a clearer name.
            #[inline]
            pub fn load_cross_program<'a>(
                account: &'a $crate::hopper_runtime::AccountView<'a>,
                expected_owner: &$crate::hopper_runtime::Address,
            ) -> Result<
                $crate::hopper_core::account::VerifiedAccount<'a, Self>,
                $crate::hopper_runtime::error::ProgramError,
            > {
                $crate::hopper_core::check::check_owner(account, expected_owner)?;
                let data = account.try_borrow()?;
                let layout_id = $crate::hopper_core::account::read_layout_id(&*data)?;
                if layout_id != Self::LAYOUT_ID {
                    return Err($crate::hopper_runtime::error::ProgramError::InvalidAccountData);
                }
                $crate::hopper_core::check::check_size(&*data, Self::LEN)?;
                $crate::hopper_core::account::VerifiedAccount::from_ref(data)
            }

            /// Tier 3: Version-compatible load for migration scenarios.
            ///
            /// Validates: owner + discriminator + minimum version + minimum size.
            /// Does **not** check layout_id, so it accepts any version of this
            /// data is at least as large as this layout.
            ///
            /// Use this during migration rollouts when a single instruction
            /// must accept both old and new versions of an account.
            ///
            /// # Arguments
            /// * `min_version`: lowest acceptable version byte (header byte 1).
            ///   Pass `1` to accept V1+, `2` to accept V2+ only, etc.
            #[inline]
            pub fn load_compatible<'a>(
                account: &'a $crate::hopper_runtime::AccountView<'a>,
                program_id: &$crate::hopper_runtime::Address,
                min_version: u8,
            ) -> Result<
                $crate::hopper_core::account::VerifiedAccount<'a, Self>,
                $crate::hopper_runtime::error::ProgramError,
            > {
                $crate::hopper_core::check::check_owner(account, program_id)?;
                let data = account.try_borrow()?;
                if data.len() < $crate::hopper_core::account::HEADER_LEN {
                    return Err($crate::hopper_runtime::error::ProgramError::AccountDataTooSmall);
                }
                // Check discriminator (same account type, any version).
                if data[0] != Self::DISC {
                    return Err($crate::hopper_runtime::error::ProgramError::InvalidAccountData);
                }
                // Check minimum version.
                if data[1] < min_version {
                    return Err($crate::hopper_runtime::error::ProgramError::InvalidAccountData);
                }
                // Minimum size (account may be larger if migrated to a newer version).
                if data.len() < Self::LEN {
                    return Err($crate::hopper_runtime::error::ProgramError::AccountDataTooSmall);
                }
                $crate::hopper_core::account::VerifiedAccount::from_ref(data)
            }

            /// Tier 3m: Version-compatible load (mutable).
            ///
            /// Same as [`load_compatible`] but returns a mutable overlay.
            #[inline]
            pub fn load_compatible_mut<'a>(
                account: &'a $crate::hopper_runtime::AccountView<'a>,
                program_id: &$crate::hopper_runtime::Address,
                min_version: u8,
            ) -> Result<
                $crate::hopper_core::account::VerifiedAccountMut<'a, Self>,
                $crate::hopper_runtime::error::ProgramError,
            > {
                $crate::hopper_core::check::check_owner(account, program_id)?;
                $crate::hopper_core::check::check_writable(account)?;
                let data = account.try_borrow_mut()?;
                if data.len() < $crate::hopper_core::account::HEADER_LEN {
                    return Err($crate::hopper_runtime::error::ProgramError::AccountDataTooSmall);
                }
                if data[0] != Self::DISC {
                    return Err($crate::hopper_runtime::error::ProgramError::InvalidAccountData);
                }
                if data[1] < min_version {
                    return Err($crate::hopper_runtime::error::ProgramError::InvalidAccountData);
                }
                if data.len() < Self::LEN {
                    return Err($crate::hopper_runtime::error::ProgramError::AccountDataTooSmall);
                }
                $crate::hopper_core::account::VerifiedAccountMut::from_ref_mut(data)
            }

            /// Tier 4: Unchecked load (caller assumes all risk).
            ///
            /// # Safety
            /// Caller must guarantee the data is valid for this layout.
            ///
            /// **Deprecated:** Use `load()` for safe access. For explicit
            /// unsafe access, use the raw byte pointer directly.
            #[deprecated(since = "0.2.0", note = "use load() for safe access")]
            #[inline(always)]
            pub unsafe fn load_unchecked(data: &[u8]) -> &Self {
                &*(data.as_ptr() as *const Self)
            }

            /// Write the header for a freshly initialized account.
            #[inline(always)]
            pub fn write_init_header(data: &mut [u8]) -> Result<(), $crate::hopper_runtime::error::ProgramError> {
                $crate::hopper_core::account::write_header(
                    data,
                    Self::DISC,
                    Self::VERSION,
                    &Self::LAYOUT_ID,
                )
            }

            // -- BUMP_OFFSET PDA Optimization ------
            //
            // Scans fields for a `bump` field. If found, generates
            // BUMP_OFFSET const and verify_pda_cached() convenience method.
            // Saves ~344 CU per PDA check vs find_program_address.

            /// Byte offset of the bump field (if present). Used by BUMP_OFFSET PDA optimization.
            /// If no bump field exists, this is set to usize::MAX as a sentinel.
            pub const BUMP_OFFSET: usize = {
                let mut offset = $crate::hopper_core::account::HEADER_LEN;
                let mut found = usize::MAX;
                $(
                    if $crate::hopper_core::__str_eq(stringify!($field), "bump") {
                        found = offset;
                    }
                    offset += $fsize;
                )+
                let _ = offset;
                found
            };

            /// Returns `true` if this layout has a bump field for PDA optimization.
            #[inline(always)]
            pub const fn has_bump_offset() -> bool {
                Self::BUMP_OFFSET != usize::MAX
            }

            /// Verify a PDA using the bump stored in account data (~200 CU).
            ///
            /// Reads the bump from `BUMP_OFFSET`, appends it to seeds, then
            /// uses SHA-256 verify-only. Saves ~1300 CU vs `find_program_address`.
            ///
            /// Only available on layouts with a `bump` field. Panics at compile
            /// time otherwise (asserts `BUMP_OFFSET != usize::MAX`).
            #[inline]
            pub fn verify_pda_cached(
                account: &$crate::hopper_runtime::AccountView<'_>,
                seeds: &[&[u8]],
                program_id: &$crate::hopper_runtime::Address,
            ) -> Result<(), $crate::hopper_runtime::error::ProgramError> {
                // BUMP_OFFSET is a const, so this comparison is optimized away.
                if Self::BUMP_OFFSET == usize::MAX {
                    return Err($crate::hopper_runtime::error::ProgramError::InvalidArgument);
                }
                $crate::hopper_runtime::pda::verify_pda_from_stored_bump(
                    account, seeds, Self::BUMP_OFFSET, program_id,
                )
            }

            // -- Tier 5: Unverified Overlay ------
            //
            // Best-effort loading for indexers and off-chain tooling.
            // Attempts header validation but returns the overlay even on
            // failure, with a bool indicating whether validation passed.

            /// Tier 5: Unverified overlay for indexers/tooling.
            ///
            /// Attempts to validate the header but returns the overlay
            /// regardless. The returned bool is `true` if validation passed.
            ///
            /// This is safe to call on any data -- it never panics.
            #[inline]
            pub fn load_unverified(data: &[u8]) -> Option<(&Self, bool)> {
                if data.len() < Self::LEN {
                    return None;
                }
                let validated = $crate::hopper_core::account::check_header(
                    data,
                    Self::DISC,
                    Self::VERSION,
                    &Self::LAYOUT_ID,
                )
                .is_ok();
                // SAFETY: Size checked above. T: Pod, alignment-1.
                let overlay = unsafe { &*(data.as_ptr() as *const Self) };
                Some((overlay, validated))
            }

            // -- Multi-Owner Foreign Load ------
            //
            // Load foreign account that could be owned by any of several
            // programs (e.g., Token vs Token-2022).

            /// Tier 2m: Foreign load with multiple possible owners.
            ///
            /// Returns `(VerifiedAccount, owner_index)` where `owner_index`
            /// indicates which owner matched.
            #[inline]
            pub fn load_foreign_multi<'a>(
                account: &'a $crate::hopper_runtime::AccountView<'a>,
                owners: &[&$crate::hopper_runtime::Address],
            ) -> Result<
                ($crate::hopper_core::account::VerifiedAccount<'a, Self>, usize),
                $crate::hopper_runtime::error::ProgramError,
            > {
                let owner_idx = $crate::hopper_core::check::check_owner_multi(account, owners)?;
                let data = account.try_borrow()?;
                let layout_id = $crate::hopper_core::account::read_layout_id(&*data)?;
                if layout_id != Self::LAYOUT_ID {
                    return Err($crate::hopper_runtime::error::ProgramError::InvalidAccountData);
                }
                $crate::hopper_core::check::check_size(&*data, Self::LEN)?;
                let verified = $crate::hopper_core::account::VerifiedAccount::from_ref(data)?;
                Ok((verified, owner_idx))
            }
        }

        // Implement HopperLayout for modifier-style wrappers.
        impl $crate::hopper_core::check::modifier::HopperLayout for $name {
            const DISC: u8 = $disc;
            const VERSION: u8 = $ver;
            const LAYOUT_ID: [u8; 8] = $name::LAYOUT_ID;
            const LEN_WITH_HEADER: usize = $name::LEN;
        }
    };
}

// -- Section: Validation (check / error / require) ----------------------------------------

/// Composable account constraint checking.
///
/// ```ignore
/// hopper_check!(vault,
///     owner = program_id,
///     writable,
///     signer,
///     disc = Vault::DISC,
///     size >= Vault::LEN,
/// );
/// ```
#[macro_export]
macro_rules! hopper_check {
    ($account:expr, $( $constraint:tt )+) => {{
        $crate::_hopper_check_inner!($account, $( $constraint )+)
    }};
}

// Internal constraint dispatcher
#[doc(hidden)]
#[macro_export]
macro_rules! _hopper_check_inner {
    // owner = $id
    ($account:expr, owner = $id:expr $(, $($rest:tt)+ )?) => {{
        $crate::hopper_core::check::check_owner($account, $id)?;
        $( $crate::_hopper_check_inner!($account, $($rest)+); )?
    }};
    // writable
    ($account:expr, writable $(, $($rest:tt)+ )?) => {{
        $crate::hopper_core::check::check_writable($account)?;
        $( $crate::_hopper_check_inner!($account, $($rest)+); )?
    }};
    // signer
    ($account:expr, signer $(, $($rest:tt)+ )?) => {{
        $crate::hopper_core::check::check_signer($account)?;
        $( $crate::_hopper_check_inner!($account, $($rest)+); )?
    }};
    // disc = $d
    ($account:expr, disc = $d:expr $(, $($rest:tt)+ )?) => {{
        let data = $account.try_borrow()?;
        $crate::hopper_core::check::check_discriminator(&*data, $d)?;
        $( $crate::_hopper_check_inner!($account, $($rest)+); )?
    }};
    // size >= $n
    ($account:expr, size >= $n:expr $(, $($rest:tt)+ )?) => {{
        let data = $account.try_borrow()?;
        $crate::hopper_core::check::check_size(&*data, $n)?;
        $( $crate::_hopper_check_inner!($account, $($rest)+); )?
    }};
    // Base case
    ($account:expr,) => {};
}

/// Generate sequential error codes.
///
/// ```ignore
/// hopper_error! {
///     base = 6000;
///     Undercollateralized,  // 6000
///     Expired,              // 6001
///     InvalidOracle,        // 6002
/// }
/// ```
#[macro_export]
macro_rules! hopper_error {
    (
        base = $base:literal;
        $( $name:ident ),+ $(,)?
    ) => {
        $crate::_hopper_error_inner!($base; $( $name ),+);
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! _hopper_error_inner {
    // Base case: single ident
    ($code:expr; $name:ident) => {
        pub struct $name;
        impl $name {
            pub const CODE: u32 = $code;
        }
        impl From<$name> for $crate::hopper_runtime::error::ProgramError {
            fn from(_: $name) -> $crate::hopper_runtime::error::ProgramError {
                $crate::hopper_runtime::error::ProgramError::Custom($code)
            }
        }
    };
    // Recursive case: first ident + rest
    ($code:expr; $name:ident, $($rest:ident),+) => {
        $crate::_hopper_error_inner!($code; $name);
        $crate::_hopper_error_inner!($code + 1; $($rest),+);
    };
}

/// Require a condition, returning a custom error if false.
///
/// ```ignore
/// hopper_require!(amount > 0, ZeroAmount)?;
/// ```
#[macro_export]
macro_rules! hopper_require {
    ($cond:expr, $err:expr) => {
        if !$cond {
            return Err($err.into());
        }
    };
}

// -- Section: Lifecycle (init / close) ----------------------------------------

/// Initialize an account: allocate, assign, zero-init, write header.
///
/// ```ignore
/// hopper_init!(payer, account, system_program, program_id, Vault)?;
/// hopper_init!(payer, account, system_program, program_id, Vault, Vault::ALLOC_SPACE)?;
/// // PDA accounts must sign their own creation with seeds:
/// hopper_init!(payer, account, system_program, program_id, Vault, Vault::LEN,
///     signers = &[Signer::from(&seeds[..])])?;
/// ```
#[macro_export]
macro_rules! hopper_init {
    ($payer:expr, $account:expr, $system:expr, $program_id:expr, $layout:ty) => {{
        $crate::hopper_init!(
            $payer,
            $account,
            $system,
            $program_id,
            $layout,
            <$layout>::LEN
        )
    }};
    ($payer:expr, $account:expr, $system:expr, $program_id:expr, $layout:ty, $space:expr) => {{
        $crate::hopper_init!(
            $payer,
            $account,
            $system,
            $program_id,
            $layout,
            $space,
            signers = &[]
        )
    }};
    ($payer:expr, $account:expr, $system:expr, $program_id:expr, $layout:ty, $space:expr, signers = $signers:expr) => {{
        $crate::hopper_init!(
            $payer,
            $account,
            $system,
            $program_id,
            $layout,
            $space,
            signers = $signers,
            bump = ::core::option::Option::<u8>::None
        )
    }};
    // `bump = Some(b)`: after the header, store `b` in the layout's `#[bump]`
    // byte under the same borrow. A layout without the marker resolves to the
    // no-op probe and the argument folds away.
    //
    // None of the forms up to here writes a stored seed, so a layout that
    // declares its seeds refuses them at compile time.
    ($payer:expr, $account:expr, $system:expr, $program_id:expr, $layout:ty, $space:expr, signers = $signers:expr, bump = $bump:expr) => {{
        $crate::hopper_init!(
            $payer, $account, $system, $program_id, $layout, $space,
            signers = $signers, bump = $bump,
            rent = $crate::hopper_runtime::rent::minimum_balance_live
        )
    }};
    // `rent = <fn>`: where the balance the account is created with comes
    // from, as a function of its size. It must not return zero: the System
    // program creates an account with no lamports without complaint, and
    // the runtime drops it when the transaction ends. The forms above use
    // `minimum_balance_live`, which caches the sysvar for the rest of the
    // instruction. `#[derive(Accounts)]` passes `minimum_balance_once` when
    // nothing else in the context needs the rent, and a closure over the
    // caller's own figure for `rent = <expr>` on the field.
    ($payer:expr, $account:expr, $system:expr, $program_id:expr, $layout:ty, $space:expr, signers = $signers:expr, bump = $bump:expr, rent = $rent:expr) => {{
        $crate::hopper_init!(
            @create $payer, $account, $system, $program_id, $layout, $space,
            signers = $signers, bump = $bump, rent = $rent,
            refuse_existing = true,
            entry_ungated = false,
            stamp = |__hopper_data: &mut [u8],
                     __hopper_init_bump: ::core::option::Option<u8>|
             -> $crate::hopper_runtime::ProgramResult {
                #[allow(unused_imports)]
                use $crate::hopper_runtime::layout::{
                    AllowUnseeded as _, NoStoredBump as _, RefuseUnseeded as _,
                    WriteStoredBump as _,
                };
                (&$crate::hopper_runtime::layout::SeedsProbe::<$layout>(
                    ::core::marker::PhantomData,
                ))
                    .creation_writes_no_seeds()?;
                // A layout that declares its seeds has no `write_init_header`
                // at all, so this line is a second refusal for one.
                <$layout>::write_init_header(__hopper_data)?;
                match __hopper_init_bump {
                    ::core::option::Option::Some(__hopper_init_bump) => {
                        (&$crate::hopper_runtime::layout::BumpProbe::<$layout>(
                            ::core::marker::PhantomData,
                        ))
                            .write_stored_bump_into(__hopper_data, __hopper_init_bump)
                    }
                    ::core::option::Option::None => ::core::result::Result::Ok(()),
                }
            }
        )
    }};
    // The two forms `#[derive(Accounts)]` emits, not for use by hand. The
    // derive has refused an account that holds data before it gets here,
    // so neither tests that again, and it picks one by whether the layout
    // declares seeds, a constant, so the other is never in the program.
    //
    // `@derive_plain` writes the header and, for a layout that marks one,
    // the `#[bump]` byte.
    (@derive_plain $payer:expr, $account:expr, $system:expr, $program_id:expr, $layout:ty, $space:expr, signers = $signers:expr, bump = $bump:expr, rent = $rent:expr) => {{
        $crate::hopper_init!(
            @derive_plain $payer, $account, $system, $program_id, $layout, $space,
            signers = $signers, bump = $bump, rent = $rent,
            entry_ungated = false
        )
    }};
    (@derive_plain $payer:expr, $account:expr, $system:expr, $program_id:expr, $layout:ty, $space:expr, signers = $signers:expr, bump = $bump:expr, rent = $rent:expr, entry_ungated = $entry_ungated:expr $(, share_funded = $shared:expr)?) => {{
        $crate::hopper_init!(
            @create $payer, $account, $system, $program_id, $layout, $space,
            signers = $signers, bump = $bump, rent = $rent,
            refuse_existing = false,
            entry_ungated = $entry_ungated, $(share_funded = $shared,)?
            stamp = |__hopper_data: &mut [u8],
                     __hopper_init_bump: ::core::option::Option<u8>|
             -> $crate::hopper_runtime::ProgramResult {
                #[allow(unused_imports)]
                use $crate::hopper_runtime::layout::{NoStoredBump as _, WriteStoredBump as _};
                $crate::hopper_runtime::layout::write_created_header::<$layout>(__hopper_data)?;
                match __hopper_init_bump {
                    ::core::option::Option::Some(__hopper_init_bump) => {
                        (&$crate::hopper_runtime::layout::BumpProbe::<$layout>(
                            ::core::marker::PhantomData,
                        ))
                            .write_stored_bump_into(__hopper_data, __hopper_init_bump)
                    }
                    ::core::option::Option::None => ::core::result::Result::Ok(()),
                }
            }
        )
    }};
    // `@derive_seeded` stores the seeds the creation is signed with. Each
    // pair is one of them and its place in the layout's declared seeds; the
    // derive has checked the constants. This form checks that the pairs are
    // the seeds the layout stores, each once and in order, and writes them,
    // then the bump, then the header: until every seed is in place the
    // account is not one of this layout. A bump of zero is refused, because
    // zero is what a wiped seed block reads as.
    (@derive_seeded $payer:expr, $account:expr, $system:expr, $program_id:expr, $layout:ty, $space:expr, signers = $signers:expr, bump = $bump:expr, stored_seeds = [$(($index:expr, $seed:expr)),* $(,)?], rent = $rent:expr) => {{
        $crate::hopper_init!(
            @derive_seeded $payer, $account, $system, $program_id, $layout, $space,
            signers = $signers, bump = $bump, stored_seeds = [$(($index, $seed)),*], rent = $rent,
            entry_ungated = false
        )
    }};
    (@derive_seeded $payer:expr, $account:expr, $system:expr, $program_id:expr, $layout:ty, $space:expr, signers = $signers:expr, bump = $bump:expr, stored_seeds = [$(($index:expr, $seed:expr)),* $(,)?], rent = $rent:expr, entry_ungated = $entry_ungated:expr $(, share_funded = $shared:expr)? $(, seed_pair = $value:expr)?) => {{
        const __PAIRED: bool = <$layout as $crate::hopper_runtime::layout::LayoutContract>::PAIRED;
        const _: () = ::core::assert!(
            __PAIRED == !::core::stringify!($($value)?).is_empty(),
            "seed_pair must be present on both the layout and its init"
        );
        let mut __space = $space;
        let mut __pair = $crate::hopper_runtime::layout::SeedPair { seed: 0, value: 0 };
        $(__pair.value = $value;)?
        $(
            if __PAIRED && $index + 1 == <$layout as $crate::hopper_runtime::layout::LayoutContract>::SEED_PARTS.len() {
                __pair.seed = u64::from_le_bytes(<[u8; 8]>::try_from($seed)
                    .map_err(|_| $crate::hopper_runtime::ProgramError::InvalidSeeds)?);
                __space += __pair.len_bytes() - $crate::hopper_runtime::layout::SeedPair::SHORT;
            }
        )*
        $crate::hopper_init!(
            @create $payer, $account, $system, $program_id, $layout, __space,
            signers = $signers, bump = $bump, rent = $rent,
            refuse_existing = false,
            entry_ungated = $entry_ungated, $(share_funded = $shared,)?
            stamp = |__hopper_data: &mut [u8],
                     __hopper_init_bump: ::core::option::Option<u8>|
             -> $crate::hopper_runtime::ProgramResult {
                const _: () = ::core::assert!(
                    <$layout as $crate::hopper_runtime::layout::LayoutContract>::SEED_PARTS
                        .is_empty()
                        || $crate::hopper_runtime::layout::writes_every_stored_seed(
                            <$layout as $crate::hopper_runtime::layout::LayoutContract>::SEED_PARTS,
                            &[$($index),*],
                        ),
                    "every seed the layout stores is written once, in the order it declares them"
                );
                $(
                    if __PAIRED && $index + 1 == <$layout as $crate::hopper_runtime::layout::LayoutContract>::SEED_PARTS.len() {
                        let (block, fixed) = <$layout as $crate::hopper_runtime::layout::LayoutContract>::SEED_BLOCK;
                        let start = block.saturating_sub($crate::hopper_runtime::layout::SeedPair::SHORT);
                        let end = __hopper_data.len().saturating_sub(fixed);
                        __pair.encode(__hopper_data.get_mut(start..end).ok_or(
                            $crate::hopper_runtime::ProgramError::AccountDataTooSmall,
                        )?)?;
                    } else {
                        $crate::hopper_runtime::layout::write_stored_seed::<$layout>(
                            __hopper_data, $index, $seed,
                        )?;
                    }
                )*
                $crate::hopper_runtime::layout::write_seed_bump::<$layout>(
                    __hopper_data,
                    __hopper_init_bump,
                )?;
                $crate::hopper_runtime::layout::write_created_seeded_header::<$layout>(__hopper_data)
            }
        )
    }};
    (@create $payer:expr, $account:expr, $system:expr, $program_id:expr, $layout:ty, $space:expr, signers = $signers:expr, bump = $bump:expr, rent = $rent:expr, refuse_existing = $refuse_existing:tt, entry_ungated = $entry_ungated:expr, $(share_funded = $shared:expr,)? stamp = $stamp:expr) => {{
        let payer = $payer;
        let account = $account;
        let program_id = $program_id;
        let __hopper_entry_ungated: bool = $entry_ungated;
        // PDA signer seeds for the created account. Empty for accounts
        // that sign the transaction themselves (fresh keypairs); the
        // System Program requires the created/assigned account to sign,
        // so a PDA must supply its derivation seeds here.
        let __hopper_init_signers: &[$crate::hopper_runtime::Signer<'_, '_>] = $signers;

        let space = ($space) as usize;
        if space < <$layout>::LEN {
            Err($crate::hopper_runtime::ProgramError::InvalidAccountData)?;
        }

        // An account that already holds data is refused before the rent
        // read. The System program would refuse it too, with its own error
        // and after the CPI has started. `#[derive(Accounts)]` refuses such
        // an account when it validates the field and passes `false`, so the
        // creation it generates does not test the same length twice.
        if $refuse_existing && account.data_len() != 0 {
            Err($crate::hopper_runtime::ProgramError::AccountAlreadyInitialized)?;
        }

        // Live Rent sysvar on-chain (SIMD-0194 moved the whole price into
        // `lamports_per_byte_year`, and SIMD-0437 repriced it, so a baked
        // constant either overfunds or underfunds); the documented launch
        // snapshot on hosts, where no sysvar exists.
        let lamports: u64 = ($rent)(space)?;
        let space = space as u64;

        // One CPI whether or not the account was pre-funded: the System
        // Program's CreateAccountAllowPrefund allocates, assigns, and tops the
        // balance up by exactly the rent shortfall. A fully funded account
        // sends a zero delta, which the System Program ignores along with the
        // payer, so the payer's balance is never touched and one CPI body
        // serves both shapes (the builder keeps the payer in the instruction
        // for exactly that reason).
        // Derived PDA sites have a fixed signer list. Keep the calculation
        // beside their CPI unless the program shares its creation code.
        let __hopper_shared_create = false $(|| $shared)?;
        let balance = account.lamports();
        let shortfall = if $refuse_existing || __hopper_shared_create || __hopper_init_signers.is_empty() {
            $crate::hopper_runtime::rent::funding_shortfall(lamports, balance)
        } else {
            $crate::hopper_runtime::rent::pda_funding_shortfall(lamports, balance)
        };
        // SAFETY: `__hopper_entry_ungated` is `true` only inside `#[derive(Accounts)]`
        // auto-creation at `BASE == 0` when `clean_gate` and `ctx.is_entry_ungated()`
        // both hold; public `hopper_init!` invocations pass `false`.
        #[allow(unsafe_code)]
        unsafe {
            $crate::hopper_system::CreateAccountAllowPrefund {
                to: account,
                funding: Some((payer, shortfall)),
                space,
                owner: program_id,
            }
            .invoke_signed_planned_at(__hopper_init_signers, __hopper_entry_ungated, __hopper_shared_create)?;
        }

        // The account's data was allocated by the System Program inside the
        // CPI above, and the runtime zero-fills every allocation (Agave
        // `set_data_length` zero-extends; CreateAccount and
        // `CreateAccountAllowPrefund` refuse an account that already holds
        // data, so there is never stale content to clear). Re-zeroing here
        // compiled to a `sol_memset_` syscall on every init: 100 CU for
        // nothing (removed 2026-09-21). Only the header is written.
        //
        // The CPI above refused an account whose data was borrowed, and
        // nothing has run since, so the header goes in through the data
        // itself: a borrow taken here would test and set a flag that is
        // known to be clear, and release it four lines later.
        // SAFETY: no borrow of the account is alive, as above, `data` is last
        // used by the closure call that ends this block, and
        // `__hopper_entry_ungated` carries the same top-level VM entry proof.
        #[allow(unsafe_code)]
        let data = unsafe { account.created_data_mut_at(__hopper_entry_ungated) }?;
        // One length test for the header, the stored seeds and the bump.
        if data.len() < <$layout>::LEN {
            Err($crate::hopper_runtime::ProgramError::AccountDataTooSmall)?;
        }
        // The header and the bump of a layout that marks one, or the stored
        // seeds, their bump and then the header, or, on the forms a program
        // calls, the refusal of a layout that declares seeds. A closure so
        // that it names the data through its own parameter.
        ($stamp)(data, $bump)
    }};
}

/// Safely close an account with sentinel protection.
///
/// ```ignore
/// hopper_close!(account, destination, program_id)?;
/// ```
#[macro_export]
macro_rules! hopper_close {
    ($account:expr, $destination:expr, $program_id:expr) => {
        $crate::hopper_core::account::safe_close_with_sentinel($account, $destination, $program_id)
    };
    ($account:expr, $destination:expr) => {
        $crate::hopper_core::account::safe_close_with_sentinel_unchecked($account, $destination)
    };
}

// -- Section: Dispatch (discriminator registry) ----------------------------------------

/// Discriminator registry -- compile-time uniqueness enforcement.
///
/// Lists all account types for a program and asserts that no two share
/// a discriminator. This prevents silent bugs where `Vault::load()` could
/// accidentally succeed on a `Pool` account.
///
/// ```ignore
/// hopper_register_discs! {
///     Vault,
///     Pool,
///     Position,
/// }
/// ```
///
/// Fails at compile time if any two types share the same DISC value. The
/// one pair that may: two layouts that both declare seeds, which all carry
/// the reserved discriminator and are told apart by fingerprint.
#[macro_export]
macro_rules! hopper_register_discs {
    ( $( $layout:ty ),+ $(,)? ) => {
        const _: () = {
            #[allow(unused_imports)]
            use $crate::hopper_runtime::layout::DeclaresNoSeeds as _;
            let discs: &[u8] = &[ $( <$layout>::DISC, )+ ];
            let seeded: &[bool] = &[
                $( $crate::hopper_runtime::layout::SeedsProbe::<$layout>::DECLARES_SEEDS, )+
            ];
            let n = discs.len();
            let mut i = 0;
            while i < n {
                let mut j = i + 1;
                while j < n {
                    // Layouts that declare seeds all carry the reserved
                    // discriminator and are told apart by fingerprint. No
                    // other pair may share one.
                    assert!(
                        discs[i] != discs[j] || (seeded[i] && seeded[j]),
                        // Can't format at const time, but this gives a clear enough message
                        "Duplicate discriminator detected in hopper_register_discs!"
                    );
                    j += 1;
                }
                i += 1;
            }
        };
    };
}

// -- Section: PDA ----------------------------------------

/// PDA verification with BUMP_OFFSET optimization.
///
/// If the layout has a bump field, reads bump from account data and uses
/// `create_program_address` (~200 CU). Otherwise falls back to
/// `find_program_address` (~544 CU).
///
/// ```ignore
/// hopper_verify_pda!(vault_account, &[b"vault", authority.as_ref()], program_id, Vault)?;
/// ```
#[macro_export]
macro_rules! hopper_verify_pda {
    ($account:expr, $seeds:expr, $program_id:expr, $layout:ty) => {{
        if <$layout>::has_bump_offset() {
            $crate::hopper_core::check::verify_pda_cached(
                $account,
                $seeds,
                <$layout>::BUMP_OFFSET,
                $program_id,
            )
        } else {
            // Fallback: no bump field, use regular verify
            match $crate::hopper_core::check::find_and_verify_pda($account, $seeds, $program_id) {
                Ok(_bump) => Ok(()),
                Err(e) => Err(e),
            }
        }
    }};
}

// -- Section: Invariants ----------------------------------------

/// Invariant checking macro.
///
/// Defines a set of invariants for an instruction that run after mutation.
/// Each invariant is a closure over account data that returns `ProgramResult`.
///
/// ```ignore
/// hopper_invariant! {
///     "balance_conserved" => |vault: &Vault| {
///         let bal = vault.balance.get();
///         hopper_require!(bal <= MAX_SUPPLY, BalanceOverflow);
///         Ok(())
///     },
///     "authority_unchanged" => |vault: &Vault, old: &Vault| {
///         hopper_require!(vault.authority == old.authority, AuthorityChanged);
///         Ok(())
///     },
/// }
/// ```
///
/// Generates an inline invariant runner that returns the first failure.
#[macro_export]
macro_rules! hopper_invariant {
    ( $( $label:literal => $check:expr ),+ $(,)? ) => {{
        let mut _result: $crate::hopper_runtime::ProgramResult = Ok(());
        $(
            if _result.is_ok() {
                _result = $check;
            }
        )+
        _result
    }};
}

// -- Section: Manifest (schema export) ----------------------------------------

/// Generate a layout manifest for schema tooling.
///
/// Produces a `const LayoutManifest` for a layout type, with field
/// descriptors suitable for off-chain tooling, indexers, and migration
/// compatibility checks.
///
/// ```ignore
/// hopper_manifest! {
///     VAULT_MANIFEST = Vault {
///         authority: [u8; 32]  = 32,
///         mint:      [u8; 32]  = 32,
///         balance:   WireU64   = 8,
///         bump:      u8        = 1,
///     }
/// }
/// ```
///
/// Generates: `pub const VAULT_MANIFEST: hopper_schema::LayoutManifest`
#[macro_export]
macro_rules! hopper_manifest {
    (
        $const_name:ident = $name:ident {
            $( $field:ident : $fty:ty = $fsize:literal ),+ $(,)?
        }
    ) => {
        pub const $const_name: $crate::hopper_schema::LayoutManifest = {
            const FIELD_COUNT: usize = 0 $( + { let _ = stringify!($field); 1 } )+;
            const SIZES: [u16; FIELD_COUNT] = [ $( $fsize ),+ ];
            const NAMES: [&str; FIELD_COUNT] = [ $( stringify!($field) ),+ ];
            const TYPES: [&str; FIELD_COUNT] = [ $( stringify!($fty) ),+ ];
            // What each field's type declares it is, behind an alias or not.
            const KINDS: [$crate::hopper_schema::ArgKind; FIELD_COUNT] = {
                #[allow(unused_imports)]
                use $crate::hopper_schema::UndeclaredFieldKind as _;
                [ $( $crate::hopper_schema::FieldKindOf::<$fty>::KIND ),+ ]
            };
            const FIELDS: [$crate::hopper_schema::FieldDescriptor; FIELD_COUNT] = {
                let h = $crate::hopper_core::account::HEADER_LEN as u16;
                let mut result = [$crate::hopper_schema::FieldDescriptor {
                    name: "", canonical_type: "", size: 0, offset: 0,
                    intent: $crate::hopper_schema::FieldIntent::Custom,
                    kind: $crate::hopper_schema::ArgKind::Undeclared,
                }; FIELD_COUNT];
                let mut offset = h;
                let mut i = 0;
                while i < FIELD_COUNT {
                    result[i] = $crate::hopper_schema::FieldDescriptor {
                        name: NAMES[i],
                        canonical_type: TYPES[i],
                        size: SIZES[i],
                        offset,
                        intent: $crate::hopper_schema::FieldIntent::Custom,
                        kind: KINDS[i],
                    };
                    offset += SIZES[i];
                    i += 1;
                }
                result
            };
            $crate::hopper_schema::LayoutManifest {
                name: stringify!($name),
                version: <$name>::VERSION,
                disc: <$name>::DISC,
                layout_id: <$name>::LAYOUT_ID,
                total_size: <$name>::LEN,
                has_dynamic_tail: false,
                field_count: FIELD_COUNT,
                fields: &FIELDS,
            }
        };
    };
}

// -- Section: Segmented accounts ----------------------------------------

/// Declare a segmented account with typed segments.
///
/// Generates:
/// - Segment ID constants (FNV-1a)
/// - A `register_segments` function that initializes the segment registry
/// - Per-segment accessor methods on a generated context struct
///
/// ```ignore
/// hopper_segment! {
///     pub struct Treasury, disc = 3 {
///         core:        TreasuryCore        = 128,
///         permissions: PermissionsTable     = 256,
///         history:     HistoryLog           = 512,
///     }
/// }
///
/// // Initialize:
/// Treasury::init_segments(data)?;
///
/// // Read:
/// let core: &TreasuryCore = Treasury::load_segment::<TreasuryCore>(data, Treasury::CORE_ID)?;
/// ```
#[macro_export]
macro_rules! hopper_segment {
    (
        $(#[$attr:meta])*
        pub struct $name:ident, disc = $disc:literal
        {
            $( $seg:ident : $sty:ty = $ssize:literal ),+ $(,)?
        }
    ) => {
        $(#[$attr])*
        pub struct $name;

        impl $name {
            pub const DISC: u8 = $disc;

            // Generate segment ID constants
            $crate::_hopper_segment_ids!($( $seg ),+);

            // Segment count
            pub const SEGMENT_COUNT: usize = $crate::_hopper_segment_count!($( $seg ),+);

            /// Total account size: header + registry header + entries + segment data.
            pub const TOTAL_SIZE: usize = {
                let registry_size = $crate::hopper_core::account::registry::REGISTRY_HEADER_SIZE
                    + (Self::SEGMENT_COUNT * $crate::hopper_core::account::registry::SEGMENT_ENTRY_SIZE);
                $crate::hopper_core::account::HEADER_LEN
                    + registry_size
                    $( + $ssize )+
            };

            /// Initialize the segment registry with all declared segments.
            #[inline]
            pub fn init_segments(data: &mut [u8]) -> Result<(), $crate::hopper_runtime::error::ProgramError> {
                let specs: &[($crate::hopper_core::account::registry::SegmentId, u32, u8)] = &[
                    $(
                        (
                            $crate::hopper_core::account::registry::segment_id(stringify!($seg)),
                            $ssize as u32,
                            1u8,
                        ),
                    )+
                ];
                $crate::hopper_core::account::SegmentRegistryMut::init(data, specs)
            }

            /// Load a typed overlay from a named segment (immutable).
            #[inline]
            pub fn load_segment<T: $crate::hopper_core::account::Pod + $crate::hopper_core::account::FixedLayout>(
                data: &[u8],
                seg_id: &$crate::hopper_core::account::registry::SegmentId,
            ) -> Result<&T, $crate::hopper_runtime::error::ProgramError> {
                let registry = $crate::hopper_core::account::SegmentRegistry::from_account(data)?;
                registry.segment_overlay::<T>(seg_id)
            }

            /// Load a typed overlay from a named segment (mutable).
            #[inline]
            pub fn load_segment_mut<T: $crate::hopper_core::account::Pod + $crate::hopper_core::account::FixedLayout>(
                data: &mut [u8],
                seg_id: &$crate::hopper_core::account::registry::SegmentId,
            ) -> Result<&mut T, $crate::hopper_runtime::error::ProgramError> {
                let mut registry = $crate::hopper_core::account::SegmentRegistryMut::from_account_mut(data)?;
                registry.segment_overlay_mut::<T>(seg_id)
            }
        }
    };
}

/// Generate uppercase segment ID constants from field names.
#[doc(hidden)]
#[macro_export]
macro_rules! _hopper_segment_ids {
    ( $( $seg:ident ),+ ) => {
        $(
            // Use paste-style approach: just use the name directly as a const
            // The user references it as TypeName::SEGNAME_ID
            $crate::_hopper_segment_id_const!($seg);
        )+
    };
}

/// Generate a single segment ID constant.
///
/// Produces `pub const {NAME}_ID: SegmentId = segment_id("name");`
/// Due to macro_rules limitations we use the exact field name in
/// uppercase manually. This generates as-is with _ID suffix.
#[doc(hidden)]
#[macro_export]
macro_rules! _hopper_segment_id_const {
    ($seg:ident) => {
        #[doc = concat!("Segment ID for `", stringify!($seg), "`.")]
        #[allow(non_upper_case_globals)]
        pub const $seg: $crate::hopper_core::account::registry::SegmentId =
            $crate::hopper_core::account::registry::segment_id(stringify!($seg));
    };
}

/// Count segments.
#[doc(hidden)]
#[macro_export]
macro_rules! _hopper_segment_count {
    ( $( $seg:ident ),+ ) => {
        {
            let mut _n = 0usize;
            $( let _ = stringify!($seg); _n += 1; )+
            _n
        }
    };
}

// -- Section: Validation pipeline builder ----------------------------------------

/// Build a validation pipeline declaratively.
///
/// Each rule is a combinator that returns `impl Fn(&ValidationContext) -> ProgramResult`.
/// The macro creates a context, enforces unique writable accounts by default,
/// and then invokes each rule in order (fail-fast).
#[macro_export]
macro_rules! hopper_validate {
    (
        accounts = $accounts:expr,
        program_id = $program_id:expr,
        data = $data:expr,
        rules {
            $( $rule:expr ),+ $(,)?
        }
    ) => {{
        let _vctx = $crate::hopper_core::check::graph::ValidationContext::new(
            $program_id,
            $accounts,
            $data,
        );
        $crate::hopper_core::check::graph::require_unique_writable_accounts()(&_vctx)?;
        $( ($rule)(&_vctx)?; )+
        Ok::<(), $crate::hopper_runtime::error::ProgramError>(())
    }};
}

// -- Section: Virtual state (multi-account mapping) ----------------------------------------

/// Declare a multi-account virtual state mapping.
///
/// ```ignore
/// let market = hopper_virtual! {
///     slots = 3,
///     map {
///         0 => account_index: 1, owned, writable,
///         1 => account_index: 2, owned,
///         2 => account_index: 3,
///     }
/// };
///
/// market.validate(accounts, program_id)?;
/// let core: &MarketCore = market.overlay::<MarketCore>(accounts, 0)?;
/// ```
#[macro_export]
macro_rules! hopper_virtual {
    (
        slots = $n:literal,
        map {
            $( $slot:literal => account_index: $idx:literal
                $(, owned $( = $owner:expr )? )?
                $(, writable )?
            ),+ $(,)?
        }
    ) => {{
        let mut vs = $crate::hopper_core::virtual_state::VirtualState::<$n>::new();
        $(
            vs = $crate::_hopper_virtual_slot!(vs, $slot, $idx
                $(, owned $( = $owner )? )?
                $(, writable )?
            );
        )+
        vs
    }};
}

/// Apply a single virtual slot mapping.
#[doc(hidden)]
#[macro_export]
macro_rules! _hopper_virtual_slot {
    // owned + writable
    ($vs:expr, $slot:literal, $idx:literal, owned, writable) => {
        $vs.map_mut($slot, $idx)
    };
    // owned only
    ($vs:expr, $slot:literal, $idx:literal, owned) => {
        $vs.map($slot, $idx)
    };
    // writable only (no owner check)
    ($vs:expr, $slot:literal, $idx:literal, writable) => {
        $vs.set_slot(
            $slot,
            $crate::hopper_core::virtual_state::VirtualSlot {
                account_index: $idx,
                require_owned: false,
                require_writable: true,
            },
        )
    };
    // bare (no constraints)
    ($vs:expr, $slot:literal, $idx:literal) => {
        $vs.map_foreign($slot, $idx)
    };
}

// -- Section: Compile-time compatibility & ABI assertions ----------------------------------------

/// Assert that two layout versions have compatible fingerprints.
///
/// Fails at compile time if the assertion doesn't hold.
/// Use this in tests and CI to catch accidental schema breaks.
///
/// ```ignore
/// // Assert V2 is a strict superset of V1 (append-only):
/// hopper_assert_compatible!(VaultV1, VaultV2, append);
///
/// // Assert two layouts have different fingerprints (version bump required):
/// hopper_assert_compatible!(VaultV1, VaultV2, differs);
/// ```
#[macro_export]
macro_rules! hopper_assert_compatible {
    // Assert V2 is append-compatible with V1: different fingerprint + larger size + same disc
    ($old:ty, $new:ty, append) => {
        const _: () = {
            assert!(
                <$new>::LEN > <$old>::LEN,
                "New layout must be larger than old for append compatibility"
            );
            assert!(
                <$new>::DISC == <$old>::DISC,
                "Discriminator must remain the same across versions"
            );
            assert!(
                <$new>::VERSION > <$old>::VERSION,
                "New version must be strictly greater"
            );
            // Layout IDs must differ (field set changed)
            let old_id = <$old>::LAYOUT_ID;
            let new_id = <$new>::LAYOUT_ID;
            let mut same = true;
            let mut i = 0;
            while i < 8 {
                if old_id[i] != new_id[i] {
                    same = false;
                }
                i += 1;
            }
            assert!(!same, "Layout IDs must differ between versions");
        };
    };
    // Assert two layouts have different fingerprints
    ($old:ty, $new:ty, differs) => {
        const _: () = {
            let old_id = <$old>::LAYOUT_ID;
            let new_id = <$new>::LAYOUT_ID;
            let mut same = true;
            let mut i = 0;
            while i < 8 {
                if old_id[i] != new_id[i] {
                    same = false;
                }
                i += 1;
            }
            assert!(!same, "Layout IDs must differ between versions");
        };
    };
}

/// Assert that a layout's fingerprint matches an expected value.
///
/// Use this to pin a layout's fingerprint in tests. If someone changes the
/// layout fields, this assertion catches the ABI break at compile time.
///
/// ```ignore
/// hopper_assert_fingerprint!(Vault, [0x1a, 0x2b, 0x3c, 0x4d, 0x5e, 0x6f, 0x70, 0x81]);
/// ```
#[macro_export]
macro_rules! hopper_assert_fingerprint {
    ($layout:ty, $expected:expr) => {
        const _: () = {
            let actual = <$layout>::LAYOUT_ID;
            let expected: [u8; 8] = $expected;
            let mut i = 0;
            while i < 8 {
                assert!(
                    actual[i] == expected[i],
                    "Layout fingerprint doesn't match expected value -- ABI may have changed"
                );
                i += 1;
            }
        };
    };
}

// Re-export dispatch from core
pub use hopper_core;
pub use hopper_runtime;
pub use hopper_schema;
pub use hopper_system;

/// Compile-time assertion for safe manual `Pod` implementations.
///
/// Verifies that a type meets all Pod requirements:
/// - `align_of == 1` (required for zero-copy overlay at any offset)
/// - `size_of == SIZE` matches declared SIZE
///
/// Use this when implementing `Pod` manually (outside of `hopper_layout!`).
///
/// ```ignore
/// #[repr(C)]
/// #[derive(Clone, Copy)]
/// pub struct MyEntry {
///     pub key: [u8; 32],
///     pub value: WireU64,
/// }
///
/// const_assert_pod!(MyEntry, 40);
/// unsafe impl Pod for MyEntry {}
/// ```
#[macro_export]
macro_rules! const_assert_pod {
    ($ty:ty, $size:expr) => {
        const _: () = assert!(
            core::mem::align_of::<$ty>() == 1,
            concat!(
                "Pod type `",
                stringify!($ty),
                "` must have alignment 1 for zero-copy safety. ",
                "Ensure all fields use alignment-1 wire types ([u8; N], WireU64, etc.)."
            )
        );
        const _: () = assert!(
            core::mem::size_of::<$ty>() == $size,
            concat!(
                "Pod type `",
                stringify!($ty),
                "` size mismatch: ",
                "expected ",
                stringify!($size),
                " bytes"
            )
        );
    };
}

// -- Section: Cross-program interface ----------------------------------------

/// Declare a cross-program interface view.
///
/// Generates a read-only overlay struct for reading accounts owned by
/// another program **without any crate dependency**. The interface is
/// pinned by `LAYOUT_ID` -- the same deterministic SHA-256 fingerprint
/// used by `hopper_layout!`. If the originating program changes its
/// layout, the fingerprint will differ and `load_foreign()` will reject
/// the account at runtime.
///
/// The generated struct includes:
/// - `#[repr(C)]` zero-copy overlay with alignment-1 guarantee
/// - Deterministic `LAYOUT_ID` matching the originating layout
/// - `load_foreign(account, expected_owner)` for Tier-2 cross-program reads
/// - `load_foreign_multi(account, owners)` for multi-owner scenarios
/// - `load_with_profile(account, TrustProfile)` for configurable trust
/// - Compile-time size and alignment assertions
///
/// # Example
///
/// Program A defines a Vault:
/// ```ignore
/// hopper_layout! {
///     pub struct Vault, disc = 1, version = 1 {
///         authority: TypedAddress<Authority> = 32,
///         balance:   WireU64                = 8,
///         bump:      u8                     = 1,
///     }
/// }
/// ```
///
/// Program B reads it **without importing Program A**:
/// ```ignore
/// hopper_interface! {
///     /// Read-only view of Program A's Vault.
///     pub struct VaultView as Vault, disc = 1, version = 1 {
///         authority: TypedAddress<Authority> = 32,
///         balance:   WireU64                = 8,
///         bump:      u8                     = 1,
///     }
/// }
///
/// let verified = VaultView::load_cross_program(vault_account, &PROGRAM_A_ID)?;
/// let balance = verified.get().balance.get();
/// ```
///
/// The layout's name is part of the fingerprint, so the view has to say
/// which layout it reads. `pub struct VaultView as Vault` names the local
/// type `VaultView` and fingerprints it as `Vault`; `pub struct Vault`
/// alone does both with one name. With the name, version, and fields of
/// Program A's `Vault`, the LAYOUT_IDs are identical and the load
/// succeeds. Any structural divergence produces a different hash and the
/// load fails.
#[macro_export]
macro_rules! hopper_interface {
    (
        $(#[$attr:meta])*
        pub struct $name:ident as $origin:ident, disc = $disc:literal, version = $ver:literal
        { $($body:tt)+ }
    ) => {
        $crate::hopper_interface! {
            @origin $origin;
            $(#[$attr])*
            pub struct $name, disc = $disc, version = $ver
            { $($body)+ }
        }
    };
    // The rule every earlier release had, unchanged, so existing callers
    // match it exactly as before.
    (
        $(#[$attr:meta])*
        pub struct $name:ident, disc = $disc:literal, version = $ver:literal
        {
            $(
                $(#[$field_attr:meta])*
                $field:ident : $fty:ty = $fsize:literal
            ),+ $(,)?
        }
    ) => {
        $crate::hopper_interface! {
            @origin $name;
            $(#[$attr])*
            pub struct $name, disc = $disc, version = $ver
            {
                $(
                    $(#[$field_attr])*
                    $field : $fty = $fsize
                ),+
            }
        }
    };
    (
        @origin $origin:ident;
        $(#[$attr:meta])*
        pub struct $name:ident, disc = $disc:literal, version = $ver:literal
        {
            $(
                $(#[$field_attr:meta])*
                $field:ident : $fty:ty = $fsize:literal
            ),+ $(,)?
        }
    ) => {
        $(#[$attr])*
        #[derive(Clone, Copy)]
        #[repr(C)]
        pub struct $name {
            pub header: $crate::hopper_core::account::AccountHeader,
            $(
                $(#[$field_attr])*
                pub $field: $fty,
            )+
        }

        // Compile-time assertions
        const _: () = {
            let expected = $crate::hopper_core::account::HEADER_LEN $( + $fsize )+;
            assert!(
                core::mem::size_of::<$name>() == expected,
                "Interface size mismatch: struct size != declared field sizes + header"
            );
            assert!(
                core::mem::align_of::<$name>() == 1,
                "Interface alignment must be 1 for zero-copy safety"
            );
        };

        const _: fn() = || {
            fn __hopper_require_pod<T: $crate::hopper_core::account::Pod>() {}
            $(__hopper_require_pod::<$fty>();)+
        };

        unsafe impl $crate::hopper_core::account::Zeroable for $name {}

        // SAFETY: #[repr(C)] over alignment-1 fields, all bit patterns valid.
        unsafe impl $crate::hopper_core::account::Pod for $name {
            #[inline]
            fn validate_value(&self) -> $crate::hopper_runtime::__hopper_native::ProgramResult {
                $($crate::hopper_core::account::Pod::validate_value(&self.$field)?;)+
                ::core::result::Result::Ok(())
            }
        }

        // SAFETY: the seal repeats the `Pod` contract (fixed size, alignment 1,
        // no padding, no pointers, every bit pattern valid), which the
        // field proofs this macro emits establish for the type.
        //
        // The seal (second declarative-macro form).
        unsafe impl $crate::hopper_runtime::__sealed::HopperZeroCopySealed for $name {}

        impl $crate::hopper_core::account::FixedLayout for $name {
            const SIZE: usize = $crate::hopper_core::account::HEADER_LEN $( + $fsize )+;
        }

        impl $crate::hopper_core::field_map::FieldMap for $name {
            const FIELDS: &'static [$crate::hopper_core::field_map::FieldInfo] = {
                const FIELD_COUNT: usize = 0 $( + { let _ = stringify!($field); 1 } )+;
                const NAMES: [&str; FIELD_COUNT] = [ $( stringify!($field) ),+ ];
                const SIZES: [usize; FIELD_COUNT] = [ $( $fsize ),+ ];
                const FIELDS: [$crate::hopper_core::field_map::FieldInfo; FIELD_COUNT] = {
                    let mut result = [$crate::hopper_core::field_map::FieldInfo::new("", 0, 0); FIELD_COUNT];
                    let mut offset = $crate::hopper_core::account::HEADER_LEN;
                    let mut index = 0;
                    while index < FIELD_COUNT {
                        result[index] = $crate::hopper_core::field_map::FieldInfo::new(
                            NAMES[index],
                            offset,
                            SIZES[index],
                        );
                        offset += SIZES[index];
                        index += 1;
                    }
                    result
                };
                &FIELDS
            };
        }

        impl $crate::hopper_runtime::LayoutContract for $name {
            const DISC: u8 = $disc;
            const VERSION: u8 = $ver;
            const LAYOUT_ID: [u8; 8] = $name::LAYOUT_ID;
            const SIZE: usize = $name::LEN;
            const TYPE_OFFSET: usize = 0;
            const HEADER_IDENTITY: bool = true;
        }

        impl $crate::hopper_runtime::layout::FixedSpace for $name {
            const SPACE: usize = $name::LEN;
        }

        impl $crate::hopper_schema::SchemaExport for $name {
            fn layout_manifest() -> $crate::hopper_schema::LayoutManifest {
                const FIELD_COUNT: usize = 0 $( + { let _ = stringify!($field); 1 } )+;
                const SIZES: [u16; FIELD_COUNT] = [ $( $fsize ),+ ];
                const NAMES: [&str; FIELD_COUNT] = [ $( stringify!($field) ),+ ];
                const TYPES: [&str; FIELD_COUNT] = [ $( stringify!($fty) ),+ ];
                // What each field's type declares it is, behind an alias or not.
                const KINDS: [$crate::hopper_schema::ArgKind; FIELD_COUNT] = {
                    #[allow(unused_imports)]
                    use $crate::hopper_schema::UndeclaredFieldKind as _;
                    [ $( $crate::hopper_schema::FieldKindOf::<$fty>::KIND ),+ ]
                };
                const FIELDS: [$crate::hopper_schema::FieldDescriptor; FIELD_COUNT] = {
                    let mut result = [$crate::hopper_schema::FieldDescriptor {
                        name: "", canonical_type: "", size: 0, offset: 0,
                        intent: $crate::hopper_schema::FieldIntent::Custom,
                        kind: $crate::hopper_schema::ArgKind::Undeclared,
                    }; FIELD_COUNT];
                    let mut offset = $crate::hopper_core::account::HEADER_LEN as u16;
                    let mut index = 0;
                    while index < FIELD_COUNT {
                        result[index] = $crate::hopper_schema::FieldDescriptor {
                            name: NAMES[index],
                            canonical_type: TYPES[index],
                            size: SIZES[index],
                            offset,
                            intent: $crate::hopper_schema::FieldIntent::Custom,
                            kind: KINDS[index],
                        };
                        offset += SIZES[index];
                        index += 1;
                    }
                    result
                };
                $crate::hopper_schema::LayoutManifest {
                    name: stringify!($name),
                    version: <$name>::VERSION,
                    disc: <$name>::DISC,
                    layout_id: <$name>::LAYOUT_ID,
                    total_size: <$name>::LEN,
                    has_dynamic_tail: false,
                    field_count: FIELD_COUNT,
                    fields: &FIELDS,
                }
            }
        }

        impl $name {
            /// Total byte size of this interface view.
            pub const LEN: usize = $crate::hopper_core::account::HEADER_LEN $( + $fsize )+;

            /// Expected discriminator of the originating layout.
            pub const DISC: u8 = $disc;

            /// Expected version of the originating layout.
            pub const VERSION: u8 = $ver;

            /// Name of the layout this view reads, as the owning program
            /// declared it.
            pub const ORIGIN: &'static str = stringify!($origin);

            /// Deterministic layout fingerprint.
            ///
            /// Matches the originating layout's `LAYOUT_ID` if the layout
            /// name, version, and the field names, types, sizes, and
            /// ordering are identical.
            pub const LAYOUT_ID: [u8; 8] = {
                const INPUT: &str = concat!(
                    "hopper:v1:",
                    stringify!($origin), ":",
                    stringify!($ver), ":",
                    $( stringify!($field), ":", stringify!($fty), ":", stringify!($fsize), ",", )+
                );
                const HASH: [u8; 32] = $crate::hopper_core::__sha256_const(INPUT.as_bytes());
                [
                    HASH[0], HASH[1], HASH[2], HASH[3],
                    HASH[4], HASH[5], HASH[6], HASH[7],
                ]
            };

            /// Read-only overlay (immutable).
            #[inline(always)]
            pub fn overlay(data: &[u8]) -> Result<&Self, $crate::hopper_runtime::error::ProgramError> {
                $crate::hopper_core::account::pod_from_bytes::<Self>(data)
            }

            /// Tier 2: Cross-program foreign load (read-only).
            ///
            /// Validates: owner + layout_id + exact size.
            /// No discriminator or version check -- the layout_id is the ABI proof.
            ///
            /// **Deprecated:** Renamed to `load_cross_program()` for clarity.
            #[deprecated(since = "0.2.0", note = "renamed to load_cross_program()")]
            #[inline]
            pub fn load_foreign<'a>(
                account: &'a $crate::hopper_runtime::AccountView<'a>,
                expected_owner: &$crate::hopper_runtime::Address,
            ) -> Result<
                $crate::hopper_core::account::VerifiedAccount<'a, Self>,
                $crate::hopper_runtime::error::ProgramError,
            > {
                Self::load_cross_program(account, expected_owner)
            }

            /// Tier 2: Cross-program load (read-only).
            ///
            /// Validates: owner + layout_id + exact size.
            /// The layout_id is the ABI proof, so no discriminator or version check is needed.
            #[inline]
            pub fn load_cross_program<'a>(
                account: &'a $crate::hopper_runtime::AccountView<'a>,
                expected_owner: &$crate::hopper_runtime::Address,
            ) -> Result<
                $crate::hopper_core::account::VerifiedAccount<'a, Self>,
                $crate::hopper_runtime::error::ProgramError,
            > {
                $crate::hopper_core::check::check_owner(account, expected_owner)?;
                let data = account.try_borrow()?;
                let layout_id = $crate::hopper_core::account::read_layout_id(&*data)?;
                if layout_id != Self::LAYOUT_ID {
                    return Err($crate::hopper_runtime::error::ProgramError::InvalidAccountData);
                }
                $crate::hopper_core::check::check_size(&*data, Self::LEN)?;
                $crate::hopper_core::account::VerifiedAccount::from_ref(data)
            }

            /// Tier 2m: Foreign load with multiple possible owners.
            ///
            /// Returns `(VerifiedAccount, owner_index)` where `owner_index`
            /// indicates which expected owner matched.
            #[inline]
            pub fn load_foreign_multi<'a>(
                account: &'a $crate::hopper_runtime::AccountView<'a>,
                owners: &[&$crate::hopper_runtime::Address],
            ) -> Result<
                ($crate::hopper_core::account::VerifiedAccount<'a, Self>, usize),
                $crate::hopper_runtime::error::ProgramError,
            > {
                let owner_idx = $crate::hopper_core::check::check_owner_multi(account, owners)?;
                let data = account.try_borrow()?;
                let layout_id = $crate::hopper_core::account::read_layout_id(&*data)?;
                if layout_id != Self::LAYOUT_ID {
                    return Err($crate::hopper_runtime::error::ProgramError::InvalidAccountData);
                }
                $crate::hopper_core::check::check_size(&*data, Self::LEN)?;
                let verified = $crate::hopper_core::account::VerifiedAccount::from_ref(data)?;
                Ok((verified, owner_idx))
            }

            /// Load with a TrustProfile for configurable cross-program validation.
            ///
            /// Supports Strict, Compatible, and Observational trust levels.
            #[inline]
            pub fn load_with_profile<'a>(
                account: &'a $crate::hopper_runtime::AccountView<'a>,
                profile: &$crate::hopper_core::check::trust::TrustProfile<'a>,
            ) -> Result<
                $crate::hopper_core::account::VerifiedAccount<'a, Self>,
                $crate::hopper_runtime::error::ProgramError,
            > {
                let data = profile.load(account)?;
                $crate::hopper_core::account::VerifiedAccount::from_ref(data)
            }

            /// Tier 5: Unverified overlay for indexers/tooling.
            #[inline]
            pub fn load_unverified(data: &[u8]) -> Option<(&Self, bool)> {
                if data.len() < Self::LEN {
                    return None;
                }
                let validated = $crate::hopper_core::account::check_header(
                    data,
                    Self::DISC,
                    Self::VERSION,
                    &Self::LAYOUT_ID,
                )
                .is_ok();
                // SAFETY: Size checked above. T: Pod, alignment-1.
                let overlay = unsafe { &*(data.as_ptr() as *const Self) };
                Some((overlay, validated))
            }
        }
    };
}

// -- Section: Typed account-struct context generation ----------------------------------------

/// Generate a typed instruction context struct with validated account parsing.
///
/// Produces:
/// - The account struct itself
/// - A `Bumps` struct for PDA bump storage
/// - A `HopperAccounts` impl with `try_from_accounts`
/// - A static `ContextDescriptor` for schema/explain
///
/// # Account kinds
///
/// Each field specifies a `kind` wrapped in parentheses, with optional modifiers:
///
/// | Kind                 | Description                     | Writable | Signer |
/// |----------------------|---------------------------------|----------|--------|
/// | `(signer)`           | Verified signer (SignerAccount) | no       | yes    |
/// | `(mut signer)`       | Mutable + signer                | yes      | yes    |
/// | `(account<T>)`       | Layout-bound HopperAccount      | no       | no     |
/// | `(mut account<T>)`   | Mutable layout-bound account    | yes      | no     |
/// | `(program)`          | Verified executable (ProgramRef)| no       | no     |
/// | `(unchecked)`        | No-validation passthrough       | no       | no     |
/// | `(mut unchecked)`    | Mutable unchecked passthrough   | yes      | no     |
///
/// # Example
///
/// ```ignore
/// hopper_accounts! {
///     pub struct Deposit {
///         authority: (mut signer),
///         vault: (mut account<VaultState>),
///         system_program: (program),
///     }
/// }
/// ```
///
/// Then use with `hopper_entry`:
///
/// ```ignore
/// hopper_entry::<DepositIx, _>(program_id, accounts, data, |ctx, args| {
///     let vault = ctx.accounts.vault.write()?;
///     // ...
///     Ok(())
/// })
/// ```
#[macro_export]
macro_rules! hopper_accounts {
    // Main entry: parse struct with field list
    (
        $(#[$attr:meta])*
        pub struct $name:ident {
            $( $field:ident : ( $($kind:tt)+ ) ),+ $(,)?
        }
    ) => {
        // Wrap each kind in parens so it becomes a single tt group,
        // which eliminates the greedy-tt ambiguity in the inner macro.
        $crate::_hopper_accounts_struct!($name; $( $field: ($($kind)+) ; )+);
    };
}

/// Internal: parse each field's kind and generate the struct + impls.
///
/// Each `$kind` is a single parenthesised token tree, e.g. `(mut signer)`.
#[doc(hidden)]
#[macro_export]
macro_rules! _hopper_accounts_struct {
    ($name:ident; $( $field:ident : $kind:tt ; )+) => {

        // --- Context struct ---
        pub struct $name<'a> {
            $(
                pub $field: $crate::_hopper_field_type!($kind),
            )+
        }

        // --- HopperAccounts impl ---
        impl<'a> $crate::hopper_core::accounts::HopperAccounts<'a> for $name<'a> {
            type Bumps = ();

            const ACCOUNT_COUNT: usize = {
                // Count fields at compile time using the array-length trick.
                #[allow(unused)]
                const N: usize = [$( { let _ = stringify!($field); 0u8 }, )+].len();
                N
            };

            fn try_from_accounts(
                program_id: &'a $crate::hopper_runtime::Address,
                accounts: &'a [$crate::hopper_runtime::AccountView<'a>],
                _instruction_data: &'a [u8],
            ) -> Result<(Self, Self::Bumps), $crate::hopper_runtime::error::ProgramError> {
                let mut _idx: usize = 0;
                $(
                    if _idx >= accounts.len() {
                        return Err($crate::hopper_runtime::error::ProgramError::NotEnoughAccountKeys);
                    }
                    let $field = $crate::_hopper_field_parse!(
                        &accounts[_idx], program_id, $kind
                    )?;
                    _idx += 1;
                )+
                Ok((Self { $( $field, )+ }, ()))
            }

            // Emitted by hopper-core under ITS `explain` feature, where the
            // trait method lives; a `cfg` here would be evaluated against
            // the calling crate's features (see `__hopper_context_schema_fn`).
            $crate::hopper_core::__hopper_context_schema_fn!(
                $name ;
                $(
                    (
                        stringify!($field),
                        $crate::_hopper_field_kind_name!($kind),
                        $crate::_hopper_field_is_mut!($kind),
                        $crate::_hopper_field_is_signer!($kind),
                        $crate::_hopper_field_layout_name!($kind)
                    )
                ),+
            );
        }
    };
}

// --- Field type resolution ---

#[doc(hidden)]
#[macro_export]
macro_rules! _hopper_field_type {
    ((mut signer)) => { $crate::hopper_core::accounts::SignerAccount<'a> };
    ((signer)) => { $crate::hopper_core::accounts::SignerAccount<'a> };
    ((mut account < $layout:ty >)) => { $crate::hopper_core::accounts::HopperAccount<'a, $layout> };
    ((account < $layout:ty >)) => { $crate::hopper_core::accounts::HopperAccount<'a, $layout> };
    ((program)) => { $crate::hopper_core::accounts::ProgramRef<'a> };
    ((unchecked)) => { $crate::hopper_core::accounts::UncheckedAccount<'a> };
    ((mut unchecked)) => { $crate::hopper_core::accounts::UncheckedAccount<'a> };
}

// --- Field parsing at runtime ---

#[doc(hidden)]
#[macro_export]
macro_rules! _hopper_field_parse {
    ($account:expr, $program_id:expr, (mut signer)) => {{
        $crate::hopper_core::check::check_writable($account)?;
        $crate::hopper_core::accounts::SignerAccount::from_account($account)
    }};
    ($account:expr, $program_id:expr, (signer)) => {
        $crate::hopper_core::accounts::SignerAccount::from_account($account)
    };
    ($account:expr, $program_id:expr, (mut account < $layout:ty >)) => {
        $crate::hopper_core::accounts::HopperAccount::<$layout>::from_account_mut(
            $account,
            $program_id,
        )
    };
    ($account:expr, $program_id:expr, (account < $layout:ty >)) => {
        $crate::hopper_core::accounts::HopperAccount::<$layout>::from_account($account, $program_id)
    };
    ($account:expr, $program_id:expr, (program)) => {
        $crate::hopper_core::accounts::ProgramRef::from_account($account)
    };
    ($account:expr, $program_id:expr, (unchecked)) => {
        Ok::<_, $crate::hopper_runtime::error::ProgramError>(
            $crate::hopper_core::accounts::UncheckedAccount::new($account),
        )
    };
    ($account:expr, $program_id:expr, (mut unchecked)) => {{
        $crate::hopper_core::check::check_writable($account)?;
        Ok::<_, $crate::hopper_runtime::error::ProgramError>(
            $crate::hopper_core::accounts::UncheckedAccount::new($account),
        )
    }};
}

// --- Static metadata helpers ---

#[doc(hidden)]
#[macro_export]
macro_rules! _hopper_field_kind_name {
    ((mut signer)) => {
        "Signer"
    };
    ((signer)) => {
        "Signer"
    };
    ((mut account < $layout:ty >)) => {
        "HopperAccount"
    };
    ((account < $layout:ty >)) => {
        "HopperAccount"
    };
    ((program)) => {
        "ProgramRef"
    };
    ((unchecked)) => {
        "Unchecked"
    };
    ((mut unchecked)) => {
        "Unchecked"
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! _hopper_field_is_mut {
    ((mut signer)) => {
        true
    };
    ((signer)) => {
        false
    };
    ((mut account < $layout:ty >)) => {
        true
    };
    ((account < $layout:ty >)) => {
        false
    };
    ((program)) => {
        false
    };
    ((unchecked)) => {
        false
    };
    ((mut unchecked)) => {
        true
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! _hopper_field_is_signer {
    ((mut signer)) => {
        true
    };
    ((signer)) => {
        true
    };
    ((mut account < $layout:ty >)) => {
        false
    };
    ((account < $layout:ty >)) => {
        false
    };
    ((program)) => {
        false
    };
    ((unchecked)) => {
        false
    };
    ((mut unchecked)) => {
        false
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! _hopper_field_layout_name {
    ((mut signer)) => {
        None
    };
    ((signer)) => {
        None
    };
    ((mut account < $layout:ty >)) => {
        Some(stringify!($layout))
    };
    ((account < $layout:ty >)) => {
        Some(stringify!($layout))
    };
    ((program)) => {
        None
    };
    ((unchecked)) => {
        None
    };
    ((mut unchecked)) => {
        None
    };
}
