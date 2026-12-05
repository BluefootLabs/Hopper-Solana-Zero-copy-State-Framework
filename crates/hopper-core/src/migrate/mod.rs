//! Migration helpers -- safe version upgrades for on-chain accounts.
//!
//! Hopper's migration system supports three patterns:
//!
//! 1. **Append-safe**: New fields appended to the end, realloc to larger size
//! 2. **Segment-safe**: New segments added to the segment table
//! 3. **Full migration**: Data reshuffled between versions
//!
//! ## Safety
//!
//! - Migration always validates the source layout_id before touching data
//! - The destination version must be strictly greater than the source
//! - Realloc is rent-safe (payer provides lamports for the delta)

use crate::account::{read_layout_id, read_version, write_header, FixedLayout};
use crate::check::{check_owner, check_writable};
use hopper_runtime::{error::ProgramError, AccountView, Address, ProgramResult};

/// Migrate an account in-place by appending new fields.
///
/// This is the cheapest migration: no data movement, just realloc + header update.
///
/// ## Preconditions
///
/// - Account must be owned by `program_id`
/// - Account must be writable
/// - Account layout_id must match `old_layout_id`
/// - `new_size > old_size` (append-only growth)
///
/// ## What it does
///
/// 1. Validates ownership, writable, and old layout_id
/// 2. Reallocs account data to `new_size`. The resize zeroes the bytes
///    it adds.
/// 3. Updates header: new version, new layout_id
///
/// New fields are left zero-initialized. The caller should fill them after.
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn migrate_append(
    account: &AccountView<'_>,
    payer: &AccountView<'_>,
    program_id: &Address,
    old_layout_id: &[u8; 8],
    new_version: u8,
    new_layout_id: &[u8; 8],
    new_disc: u8,
    new_size: usize,
) -> ProgramResult {
    check_owner(account, program_id)?;
    check_writable(account)?;

    // A layout that declares its seeds keeps them in a block after its
    // fields. Stamping its header here would give it to an account that was
    // not created at those seeds, and appending to one would leave the
    // block where the old fields ended. Both go through
    // `hopper_runtime::migrate_layout`, which checks the seeds and carries
    // the block. Such layouts all carry one reserved discriminator, which is
    // what this function, working from raw ids, can test. A layout with a
    // header and no seeds can carry the same byte, chosen or derived; it is
    // refused here too and migrates through `migrate_layout`.
    let reserved = hopper_runtime::layout::SEEDED_DISC_RESERVED;
    if reserved && new_disc == hopper_runtime::layout::SEEDED_DISC {
        return Err(ProgramError::InvalidSeeds);
    }

    let data = account.try_borrow()?;
    if reserved && data.first() == Some(&hopper_runtime::layout::SEEDED_DISC) {
        return Err(ProgramError::InvalidSeeds);
    }
    let current_layout = read_layout_id(&data)?;
    if &current_layout != old_layout_id {
        return Err(ProgramError::InvalidAccountData);
    }
    let current_version = read_version(&data)?;
    if new_version <= current_version {
        return Err(ProgramError::InvalidAccountData);
    }

    let old_size = data.len();
    if new_size <= old_size {
        return Err(ProgramError::InvalidArgument);
    }
    drop(data);

    // Realloc
    crate::account::safe_realloc(account, new_size, payer, program_id)?;

    // Write updated header. The appended region needs nothing: the resize
    // zeroed every byte it added, over whatever an earlier shrink in this
    // instruction left there.
    let mut data = account.try_borrow_mut()?;
    write_header(&mut data, new_disc, new_version, new_layout_id)?;

    Ok(())
}

/// Check if a migration from OldLayout to NewLayout would be append-compatible.
///
/// Append-compatible means:
/// - New layout is strictly larger
/// - The first `old_size` bytes can stay as-is
/// - Only new fields were added at the end
///
/// This is a compile-time check helper -- use in tests and CI.
pub const fn is_append_compatible<Old: FixedLayout, New: FixedLayout>() -> bool {
    New::SIZE > Old::SIZE
}

/// Migration descriptor for schema export.
#[derive(Clone, Copy)]
pub struct MigrationDescriptor {
    /// Source layout name.
    pub from_name: &'static str,
    /// Source version.
    pub from_version: u8,
    /// Source layout_id.
    pub from_layout_id: [u8; 8],
    /// Target layout name.
    pub to_name: &'static str,
    /// Target version.
    pub to_version: u8,
    /// Target layout_id.
    pub to_layout_id: [u8; 8],
    /// Migration kind.
    pub kind: MigrationKind,
}

/// The kind of migration.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MigrationKind {
    /// Fields appended to the end -- realloc only, no data movement.
    Append,
    /// Segments added to segment table -- realloc + table update.
    SegmentAppend,
    /// Full data migration -- copy with transformation.
    Full,
}
