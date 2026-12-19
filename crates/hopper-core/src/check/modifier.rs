//! Modifier-style composable account wrappers.
//!
//! Account constraints as nested type wrappers that compose at compile time.
//! Each wrapper adds one constraint and delegates the rest to the inner type.
//!
//! ```text
//! Signer<Mut<Account<'a, Vault>>>  -- verified signer + writable + typed overlay
//! Mut<Account<'a, Vault>>          -- verified writable + typed overlay
//! Account<'a, Vault>               -- verified owner + disc + layout_id
//! ReadOnly<'a, Vault>              -- foreign account, read-only
//! ```
//!
//! ## Design Principles
//!
//! - Zero runtime cost: wrapper structs are transparent or ZST stacks
//! - Each modifier validates exactly one property
//! - Inner value is accessible via `.inner()` or `Deref`
//! - All validation happens in `from_account()` -- if you have the type, it's valid

use crate::account::{FixedLayout, Pod, VerifiedAccount, VerifiedAccountMut};
use crate::check;
use hopper_runtime::error::ProgramError;
use hopper_runtime::{AccountView, Address};

/// A typed, owner-validated account (immutable).
///
/// Proves: owner == program_id, disc match, version match, layout_id match, size match.
pub struct Account<'a, T: Pod + FixedLayout> {
    view: &'a AccountView<'a>,
    verified: VerifiedAccount<'a, T>,
}

impl<'a, T: Pod + FixedLayout> Account<'a, T> {
    /// The underlying AccountView.
    #[inline(always)]
    pub fn view(&self) -> &'a AccountView<'a> {
        self.view
    }

    /// The verified typed overlay.
    #[inline(always)]
    pub fn get(&self) -> &T {
        self.verified.get()
    }

    /// The raw verified data.
    #[inline(always)]
    pub fn data(&self) -> &[u8] {
        self.verified.data()
    }

    /// Project a field from the typed overlay.
    #[inline(always)]
    pub fn map<U, F>(&self, f: F) -> U
    where
        F: FnOnce(&T) -> U,
    {
        self.verified.map(f)
    }
}

/// A typed, owner-validated account (mutable).
///
/// Proves: owner == program_id, writable, disc match, layout_id match, size match.
pub struct AccountMut<'a, T: Pod + FixedLayout> {
    view: &'a AccountView<'a>,
    verified: VerifiedAccountMut<'a, T>,
}

impl<'a, T: Pod + FixedLayout> AccountMut<'a, T> {
    /// The underlying AccountView.
    #[inline(always)]
    pub fn view(&self) -> &'a AccountView<'a> {
        self.view
    }

    /// The verified typed overlay (immutable).
    #[inline(always)]
    pub fn get(&self) -> &T {
        self.verified.get()
    }

    /// The verified typed overlay (mutable).
    #[inline(always)]
    pub fn get_mut(&mut self) -> &mut T {
        self.verified.get_mut()
    }

    /// Map a field mutably.
    #[inline(always)]
    pub fn map_mut<U, F>(&mut self, f: F) -> U
    where
        F: FnOnce(&mut T) -> U,
    {
        self.verified.map_mut(f)
    }
}

/// Signer wrapper -- validates that the account is a signer.
///
/// Wraps any inner account type that provides `view()`.
pub struct Signer<I> {
    inner: I,
}

impl<I> Signer<I> {
    /// Access the inner account.
    #[inline(always)]
    pub fn inner(&self) -> &I {
        &self.inner
    }

    /// Consume the wrapper and return the inner account.
    #[inline(always)]
    pub fn into_inner(self) -> I {
        self.inner
    }
}

/// Writable wrapper -- validates that the account is writable.
pub struct Mut<I> {
    inner: I,
}

impl<I> Mut<I> {
    /// Access the inner account.
    #[inline(always)]
    pub fn inner(&self) -> &I {
        &self.inner
    }

    /// Consume the wrapper and return the inner account.
    #[inline(always)]
    pub fn into_inner(self) -> I {
        self.inner
    }
}

// -- Construction traits --

/// Trait for types that can be constructed from an AccountView with validation.
pub trait FromAccount<'a>: Sized {
    /// Construct this type from an account, performing all required validation.
    fn from_account(
        account: &'a AccountView<'a>,
        program_id: &Address,
    ) -> Result<Self, ProgramError>;
}

// Account<T>: owner + disc + version + layout_id + size
impl<'a, T: Pod + FixedLayout + HopperLayout> FromAccount<'a> for Account<'a, T> {
    #[inline]
    fn from_account(
        account: &'a AccountView<'a>,
        program_id: &Address,
    ) -> Result<Self, ProgramError> {
        check::check_owner(account, program_id)?;
        let data = account.try_borrow()?;
        check_wire_header::<T>(&data)?;
        let length = data.len().saturating_sub(T::OVERLAY_OFFSET);
        let verified = VerifiedAccount::from_ref(data.slice(T::OVERLAY_OFFSET, length)?)?;
        Ok(Self {
            view: account,
            verified,
        })
    }
}

// AccountMut<T>: owner + writable + disc + version + layout_id + size
impl<'a, T: Pod + FixedLayout + HopperLayout> FromAccount<'a> for AccountMut<'a, T> {
    #[inline]
    fn from_account(
        account: &'a AccountView<'a>,
        program_id: &Address,
    ) -> Result<Self, ProgramError> {
        check::check_owner(account, program_id)?;
        check::check_writable(account)?;
        let data = account.try_borrow_mut()?;
        check_wire_header::<T>(&data)?;
        let length = data.len().saturating_sub(T::OVERLAY_OFFSET);
        let verified = VerifiedAccountMut::from_ref_mut(data.slice(T::OVERLAY_OFFSET, length)?)?;
        Ok(Self {
            view: account,
            verified,
        })
    }
}

// Signer<I>: validates signer, then delegates to inner
impl<'a, I: FromAccount<'a> + HasView<'a>> FromAccount<'a> for Signer<I> {
    #[inline]
    fn from_account(
        account: &'a AccountView<'a>,
        program_id: &Address,
    ) -> Result<Self, ProgramError> {
        check::check_signer(account)?;
        let inner = I::from_account(account, program_id)?;
        Ok(Self { inner })
    }
}

// Mut<I>: validates writable, then delegates to inner
impl<'a, I: FromAccount<'a> + HasView<'a>> FromAccount<'a> for Mut<I> {
    #[inline]
    fn from_account(
        account: &'a AccountView<'a>,
        program_id: &Address,
    ) -> Result<Self, ProgramError> {
        check::check_writable(account)?;
        let inner = I::from_account(account, program_id)?;
        Ok(Self { inner })
    }
}

/// Helper trait for types that hold an `&AccountView<'_>`.
pub trait HasView<'a> {
    fn view(&self) -> &'a AccountView<'a>;
}

impl<'a, T: Pod + FixedLayout> HasView<'a> for Account<'a, T> {
    #[inline(always)]
    fn view(&self) -> &'a AccountView<'a> {
        self.view
    }
}

impl<'a, T: Pod + FixedLayout> HasView<'a> for AccountMut<'a, T> {
    #[inline(always)]
    fn view(&self) -> &'a AccountView<'a> {
        self.view
    }
}

impl<'a, I: HasView<'a>> HasView<'a> for Signer<I> {
    #[inline(always)]
    fn view(&self) -> &'a AccountView<'a> {
        self.inner.view()
    }
}

impl<'a, I: HasView<'a>> HasView<'a> for Mut<I> {
    #[inline(always)]
    fn view(&self) -> &'a AccountView<'a> {
        self.inner.view()
    }
}

/// Trait implemented by `hopper_layout!` types providing layout metadata.
///
/// This bridges the macro-generated constants (DISC, VERSION, LAYOUT_ID, LEN)
/// into a trait for generic consumption by modifier wrappers.
pub trait HopperLayout: Pod + FixedLayout {
    const DISC: u8;
    const VERSION: u8;
    const LAYOUT_ID: [u8; 8];
    const LEN_WITH_HEADER: usize;
    /// Offset of the Rust overlay within the complete account bytes.
    /// Declarative `hopper_layout!` structs include their header (offset 0).
    /// Proc-macro state structs contain only the body, after their header.
    const OVERLAY_OFFSET: usize = 0;

    /// Fixed nine-byte header with a packed tag.
    const HEADER9: bool = false;

    /// No leading header, with [`Self::HEADER9`], and no stored
    /// fingerprint: a final tag for a layout that declares its seeds and
    /// none for one that does not.
    const HEADER0: bool = false;

    /// Alternate fingerprint for a 16-byte seed pair.
    const WIDE_PAIR_ID: Option<[u8; 8]> = None;

    /// With [`Self::HEADER0`] and seeds: the lengths of the later
    /// revisions, at each of which the tag is the last byte.
    const LATER_LENGTHS: &'static [usize] = &[];

    /// Fixed 10-byte header with version and epoch in the same byte.
    const HEADER10: bool = false;

    /// Fixed 11-byte header for initial-epoch layouts.
    const HEADER11: bool = false;

    /// Fixed 12-byte header for initial-epoch layouts.
    const HEADER12: bool = false;
}

#[inline]
pub(crate) fn check_wire_header<T: HopperLayout>(data: &[u8]) -> Result<(), ProgramError> {
    if T::HEADER9 {
        check::check_size(data, T::LEN_WITH_HEADER)?;
        let id = match T::WIDE_PAIR_ID {
            Some(wide) if data.len() != T::LEN_WITH_HEADER => {
                if data.len().wrapping_sub(T::LEN_WITH_HEADER)
                    != hopper_runtime::layout::SeedPair::WIDE
                        - hopper_runtime::layout::SeedPair::SHORT
                {
                    return Err(ProgramError::AccountDataTooSmall);
                }
                wide
            }
            _ => T::LAYOUT_ID,
        };
        if T::HEADER0 {
            return if T::DISC == hopper_runtime::layout::SEEDED_DISC {
                let exact = T::WIDE_PAIR_ID.is_some()
                    || data.len() == T::LEN_WITH_HEADER
                    || T::LATER_LENGTHS.contains(&data.len());
                if exact && data.last() == Some(&hopper_runtime::layout::seeded_tag(id)) {
                    Ok(())
                } else {
                    Err(ProgramError::InvalidAccountData)
                }
            } else {
                if data.len() == T::LEN_WITH_HEADER {
                    Ok(())
                } else {
                    Err(ProgramError::InvalidAccountData)
                }
            };
        }
        hopper_runtime::layout::check_tag9(
            data,
            T::DISC,
            T::VERSION,
            &id,
            hopper_runtime::layout::DEFAULT_SCHEMA_EPOCH,
        )
    } else if T::HEADER10 {
        check::check_size(data, T::LEN_WITH_HEADER)?;
        hopper_runtime::layout::check_packed_header(
            data,
            T::DISC,
            T::VERSION,
            &T::LAYOUT_ID,
            hopper_runtime::layout::DEFAULT_SCHEMA_EPOCH,
        )
    } else if T::HEADER11 {
        check::check_size(data, T::LEN_WITH_HEADER)?;
        hopper_runtime::layout::check_header11(
            data,
            T::DISC,
            T::VERSION,
            &T::LAYOUT_ID,
            hopper_runtime::layout::DEFAULT_SCHEMA_EPOCH,
        )
    } else if T::HEADER12 {
        check::check_size(data, T::LEN_WITH_HEADER)?;
        hopper_runtime::layout::check_header12(
            data,
            T::DISC,
            T::VERSION,
            &T::LAYOUT_ID,
            hopper_runtime::layout::DEFAULT_SCHEMA_EPOCH,
        )
    } else {
        crate::account::check_header(data, T::DISC, T::VERSION, &T::LAYOUT_ID)?;
        check::check_size(data, T::LEN_WITH_HEADER)
    }
}
