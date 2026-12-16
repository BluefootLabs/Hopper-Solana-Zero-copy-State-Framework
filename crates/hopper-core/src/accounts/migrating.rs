//! Dual-layout migration account wrapper.
//!
//! Wraps an account that is transitioning from one layout version to another.
//! Provides access to the old layout for reading and the new layout for writing
//! after migration.

use hopper_runtime::error::ProgramError;
use hopper_runtime::{AccountView, Address};

use crate::account::{FixedLayout, Pod, VerifiedAccount, VerifiedAccountMut};
use crate::check;
use crate::check::modifier::HopperLayout;
use crate::migrate::MigrationKind;

/// An account undergoing migration from layout `From` to layout `To`.
///
/// Construction validates that the account currently holds a `From` layout.
/// After calling `migrate_append()` or performing manual migration, the
/// caller can access the `To` layout via `into_latest()`.
pub struct MigratingAccount<'a, From, To>
where
    From: Pod + FixedLayout + HopperLayout,
    To: Pod + FixedLayout + HopperLayout,
{
    view: &'a AccountView<'a>,
    program_id: &'a Address,
    _from: core::marker::PhantomData<From>,
    _to: core::marker::PhantomData<To>,
}

impl<'a, From, To> MigratingAccount<'a, From, To>
where
    From: Pod + FixedLayout + HopperLayout,
    To: Pod + FixedLayout + HopperLayout,
{
    /// Construct from an AccountView, validating it holds the `From` layout.
    #[inline]
    pub fn from_account(
        account: &'a AccountView<'a>,
        program_id: &'a Address,
    ) -> Result<Self, ProgramError> {
        check::check_owner(account, program_id)?;
        check::check_writable(account)?;
        let data = account.try_borrow()?;
        crate::check::modifier::check_wire_header::<From>(&data)?;
        Ok(Self {
            view: account,
            program_id,
            _from: core::marker::PhantomData,
            _to: core::marker::PhantomData,
        })
    }

    /// Read the old layout (immutable).
    #[inline]
    pub fn old(&self) -> Result<VerifiedAccount<'a, From>, ProgramError> {
        let data = self.view.try_borrow()?;
        let length = data.len().saturating_sub(From::OVERLAY_OFFSET);
        VerifiedAccount::from_ref(data.slice(From::OVERLAY_OFFSET, length)?)
    }

    /// Read the old layout (mutable) for in-place transformation.
    #[inline]
    pub fn old_mut(&self) -> Result<VerifiedAccountMut<'a, From>, ProgramError> {
        let data = self.view.try_borrow_mut()?;
        let length = data.len().saturating_sub(From::OVERLAY_OFFSET);
        VerifiedAccountMut::from_ref_mut(data.slice(From::OVERLAY_OFFSET, length)?)
    }

    /// Access the new layout after migration has been applied.
    ///
    /// The caller must have already performed the migration (realloc + header
    /// update) before calling this. The header is re-validated against `To`.
    #[inline]
    pub fn into_latest(&self) -> Result<VerifiedAccountMut<'a, To>, ProgramError> {
        let data = self.view.try_borrow_mut()?;
        crate::check::modifier::check_wire_header::<To>(&data)?;
        let length = data.len().saturating_sub(To::OVERLAY_OFFSET);
        VerifiedAccountMut::from_ref_mut(data.slice(To::OVERLAY_OFFSET, length)?)
    }

    /// Perform an append migration in-place using the existing migration helper.
    ///
    /// The append helper writes a 16-byte header. A shorter header on
    /// either side requires a full migration.
    /// After this returns successfully, `into_latest()` will succeed.
    #[inline]
    pub fn migrate_append(&self, payer: &AccountView<'_>) -> Result<(), ProgramError> {
        if From::HEADER0
            || To::HEADER0
            || From::HEADER9
            || To::HEADER9
            || From::HEADER10
            || To::HEADER10
            || From::HEADER11
            || To::HEADER11
            || From::HEADER12
            || To::HEADER12
        {
            return Err(ProgramError::InvalidAccountData);
        }
        crate::migrate::migrate_append(
            self.view,
            payer,
            self.program_id,
            &From::LAYOUT_ID,
            To::VERSION,
            &To::LAYOUT_ID,
            To::DISC,
            To::LEN_WITH_HEADER,
        )
    }

    /// Determine what kind of migration is needed.
    ///
    /// Append migration is valid when the new layout is strictly larger
    /// and shares the same base prefix as the old layout.
    #[inline]
    pub fn migration_kind(&self) -> MigrationKind {
        if !From::HEADER0
            && !To::HEADER0
            && !From::HEADER9
            && !To::HEADER9
            && !From::HEADER10
            && !To::HEADER10
            && !From::HEADER11
            && !To::HEADER11
            && !From::HEADER12
            && !To::HEADER12
            && To::LEN_WITH_HEADER > From::LEN_WITH_HEADER
            && To::DISC == From::DISC
        {
            MigrationKind::Append
        } else {
            MigrationKind::Full
        }
    }

    /// The account's address.
    #[inline(always)]
    pub fn address(&self) -> &Address {
        self.view.address()
    }

    /// The underlying AccountView.
    #[inline(always)]
    pub fn to_account_view(&self) -> &'a AccountView<'a> {
        self.view
    }
}
