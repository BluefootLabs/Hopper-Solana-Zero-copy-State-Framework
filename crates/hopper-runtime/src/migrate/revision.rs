//! In-place revisions that keep every stored seed at its creation offset.
use super::{check_migratable, signer_tail::reserved_zero};
use crate::{
    layout::{self, SeedPair, SeedPart, StoredSeeds},
    AccountView, Address, BorshReader, LayoutContract, Pod, ProgramError, ProgramResult,
};
use core::{marker::PhantomData, mem::size_of};

/// Generated for managed origins and fixed revision bodies.
pub trait RevisionBody: LayoutContract + Pod {
    /// Full identity when projected into an existing account. A managed
    /// standalone header can change without moving the projected fields.
    const REVISION_ID: [u8; 8] = Self::LAYOUT_ID;

    /// Apply the declared field rules to a projected or staged body.
    fn check_revision_rules(&self) -> ProgramResult;
}

#[inline(always)]
pub(super) fn checked_body<B: RevisionBody>(data: &[u8]) -> Result<&B, ProgramError> {
    let value = BorshReader::new(data).pod::<B>()?;
    value.validate_value()?;
    value.check_revision_rules()?;
    Ok(value)
}

/// The immutable account data available to a revision handler.
pub struct OriginSeeds<'a, Origin: StoredSeeds> {
    /// Stored seed fields and any retained bump. The tag names the input revision.
    pub stored: &'a Origin::Seeds,
    /// The original two immutable numbers for a paired layout.
    pub pair: Option<SeedPair>,
}

/// A managed PDA whose new body leaves at least eight bytes for its full ID.
///
/// The old body becomes the new body, zero reserve and an eight-byte ID.
/// Stored keys, paired numbers and any retained bump stay where they were.
/// The final tag records the revision. All on-chain accesses recheck the
/// original PDA, including the curve and bump policy. A program must still
/// enforce its own signer and business rules inside or before the callback.
pub struct Revision<Origin, Body>(PhantomData<(Origin, Body)>);

impl<O: RevisionBody + StoredSeeds, T: RevisionBody> Revision<O, T> {
    /// The full ID stored for a regular or short-pair instance.
    pub const LAYOUT_ID: [u8; 8] = T::REVISION_ID;
    /// ID for an instance whose original seed pair uses the wide encoding.
    pub const WIDE_LAYOUT_ID: [u8; 8] = layout::wide_pair_id(Self::LAYOUT_ID);
    /// Account offset of the current layout ID.
    pub const ID_OFFSET: usize = size_of::<O>().saturating_sub(8);
    /// Revisions 2 through 63 are disjoint from creation and signed tags.
    pub const TAG: u8 = 0x40 | T::VERSION;

    #[inline(always)]
    fn identity(len: usize) -> Result<[u8; 8], ProgramError> {
        if !O::BOUND_ORIGIN
            || !O::TAG0
            || !layout::carries_seeded_disc::<O>()
            || !matches!(O::SEED_PARTS.first(), Some(SeedPart::Fixed(word)) if word.ends_with(&O::LAYOUT_ID))
        {
            return Err(ProgramError::InvalidSeeds);
        }
        let pair = if O::PAIRED { SeedPair::SHORT } else { 0 };
        let block = size_of::<O::Seeds>();
        if O::TYPE_OFFSET != 0
            || block < 1 + usize::from(O::KEEPS_BUMP)
            || O::SIZE != size_of::<O>() + pair + block
            || O::SEED_BLOCK != (size_of::<O>() + pair, block)
            || O::VERSION != 1
            || O::SCHEMA_EPOCH != 1
            || !T::SEED_PARTS.is_empty()
            || T::SCHEMA_EPOCH != 1
            || !(2..=63).contains(&T::VERSION)
            || T::REVISION_ID == O::LAYOUT_ID
        {
            return Err(ProgramError::InvalidAccountData);
        }
        if len < O::SIZE || size_of::<O>() < 8 || size_of::<T>() > Self::ID_OFFSET {
            return Err(ProgramError::AccountDataTooSmall);
        }
        match len - O::SIZE {
            0 => Ok(T::REVISION_ID),
            extra if O::PAIRED && extra == SeedPair::WIDE - SeedPair::SHORT => {
                Ok(Self::WIDE_LAYOUT_ID)
            }
            _ => Err(ProgramError::InvalidAccountData),
        }
    }

    #[inline(always)]
    fn seeds(data: &[u8]) -> Result<OriginSeeds<'_, O>, ProgramError> {
        let start = data
            .len()
            .checked_sub(size_of::<O::Seeds>())
            .ok_or(ProgramError::AccountDataTooSmall)?;
        let stored = BorshReader::new(&data[start..]).pod::<O::Seeds>()?;
        stored.validate_value()?;
        let pair = if O::PAIRED {
            Some(layout::decode_seed_pair::<O>(data)?)
        } else {
            None
        };
        Ok(OriginSeeds { stored, pair })
    }

    /// Decode a snapshot. On chain use read or update for owner and address checks.
    pub fn decode(data: &[u8]) -> Result<(&T, OriginSeeds<'_, O>), ProgramError> {
        let id = Self::identity(data.len())?;
        if data.last() != Some(&Self::TAG)
            || data[Self::ID_OFFSET..size_of::<O>()] != id
            || !reserved_zero(&data[size_of::<T>()..Self::ID_OFFSET])
        {
            return Err(ProgramError::InvalidAccountData);
        }
        if O::KEEPS_BUMP && data[data.len() - 2] == 0 {
            return Err(ProgramError::InvalidSeeds);
        }
        Ok((checked_body(data)?, Self::seeds(data)?))
    }

    fn verified<'a>(
        data: &'a [u8],
        key: &Address,
        program_id: &Address,
        bump: u8,
    ) -> Result<(&'a T, OriginSeeds<'a, O>), ProgramError> {
        let view = Self::decode(data)?;
        layout::verify_origin_seeds::<O>(data, key, program_id, bump)?;
        Ok(view)
    }

    /// Inspect the current body and original seeds under one shared borrow.
    pub fn read<R>(
        account: &AccountView<'_>,
        program_id: &Address,
        bump: u8,
        f: impl FnOnce(&T, OriginSeeds<'_, O>) -> Result<R, ProgramError>,
    ) -> Result<R, ProgramError> {
        account.require_owned_by(program_id)?;
        let data = account.try_borrow()?;
        let (value, seeds) = Self::verified(&data, account.address(), program_id, bump)?;
        f(value, seeds)
    }

    /// Stage an update and check all rules before writing the body.
    pub fn update(
        account: &AccountView<'_>,
        program_id: &Address,
        bump: u8,
        f: impl FnOnce(&mut T, OriginSeeds<'_, O>) -> ProgramResult,
    ) -> ProgramResult {
        check_migratable(account, program_id)?;
        let mut data = account.try_borrow_mut()?;
        let (value, seeds) = Self::verified(&data, account.address(), program_id, bump)?;
        let mut next = *value;
        f(&mut next, seeds)?;
        next.validate_value()?;
        next.check_revision_rules()?;
        data[..size_of::<T>()].copy_from_slice(crate::bytes_of(&next));
        Ok(())
    }

    fn commit(data: &mut [u8], id: [u8; 8], next: T) -> ProgramResult {
        next.validate_value()?;
        next.check_revision_rules()?;
        let tag = data.len() - 1;
        data[..size_of::<T>()].copy_from_slice(crate::bytes_of(&next));
        data[size_of::<T>()..Self::ID_OFFSET].fill(0);
        data[Self::ID_OFFSET..size_of::<O>()].copy_from_slice(&id);
        data[tag] = Self::TAG;
        Ok(())
    }

    /// Convert the original managed PDA to revision two at the same address.
    pub fn migrate_from_origin(
        account: &AccountView<'_>,
        program_id: &Address,
        bump: u8,
        transform: impl FnOnce(&O, OriginSeeds<'_, O>) -> Result<T, ProgramError>,
    ) -> ProgramResult {
        check_migratable(account, program_id)?;
        let mut data = account.try_borrow_mut()?;
        if T::VERSION != 2 {
            return Err(ProgramError::InvalidAccountData);
        }
        O::validate_header(&data)?;
        let id = Self::identity(data.len())?;
        layout::verify_origin_seeds::<O>(&data, account.address(), program_id, bump)?;
        let next = transform(checked_body(&data)?, Self::seeds(&data)?)?;
        Self::commit(&mut data, id, next)
    }

    /// Advance one revision with the original seed block and allocation intact.
    pub fn migrate_from<Previous: RevisionBody>(
        account: &AccountView<'_>,
        program_id: &Address,
        bump: u8,
        transform: impl FnOnce(&Previous, OriginSeeds<'_, O>) -> Result<T, ProgramError>,
    ) -> ProgramResult {
        check_migratable(account, program_id)?;
        if Previous::VERSION.checked_add(1) != Some(T::VERSION)
            || Previous::REVISION_ID == T::REVISION_ID
        {
            return Err(ProgramError::InvalidAccountData);
        }
        let mut data = account.try_borrow_mut()?;
        let id = Self::identity(data.len())?;
        let (old, seeds) =
            Revision::<O, Previous>::verified(&data, account.address(), program_id, bump)?;
        let next = transform(old, seeds)?;
        Self::commit(&mut data, id, next)
    }
}
