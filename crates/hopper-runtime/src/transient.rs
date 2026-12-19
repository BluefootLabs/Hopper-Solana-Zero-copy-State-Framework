//! State that lasts one transaction.
//!
//! A [`Lane`] is an ordinary program-owned account that is closed at every
//! transaction boundary: its body and marker are zero and only its eight
//! byte lane id remains. Opening one names a later top-level instruction of
//! the same transaction that will close it, and refuses unless the
//! instructions sysvar shows that instruction calling this program's close
//! entry with the lane as a writable account. A transaction either runs that
//! close or fails as a whole, so no open lane outlives the transaction that
//! opened it.
//!
//! Every instruction between the open and the close can then read and write
//! the typed body in place, with no account creation, no rent per use, and
//! no copy. A nonzero marker is itself a proof: whoever reads it, this
//! program or another one, knows the body was written in the current
//! transaction.
//!
//! Account bytes: `[body: T][close index: u16 LE][lane id: 8]`. The lane id
//! sits in the closed form too, and together with the exact length tells a
//! lane from any other account the program owns.

use core::marker::PhantomData;
use core::mem::size_of;

use crate::{AccountView, Address, Pod, ProgramError, ProgramResult};

const SYSVAR: [u8; 32] = *hopper_native::sysvar::INSTRUCTIONS_ID.as_array();
const WRITABLE: u8 = 2;

/// The lane id of `name`: the first eight bytes of
/// `SHA-256("hopper:lane:" + name)`, so two lanes with different names never
/// share an id by accident.
pub const fn lane_id(name: &[u8]) -> [u8; 8] {
    let hash = crate::sha256::ConstSha256::new()
        .update(b"hopper:lane:")
        .update(name)
        .finalize();
    [
        hash[0], hash[1], hash[2], hash[3], hash[4], hash[5], hash[6], hash[7],
    ]
}

/// A transaction-scoped, zero-copy `T` held in a reusable account.
pub struct Lane<T> {
    id: [u8; 8],
    close: &'static [u8],
    at: u8,
    body: PhantomData<T>,
}

impl<T: Pod> Lane<T> {
    /// Account length of a lane holding `T`.
    pub const LEN: usize = size_of::<T>() + 10;
    const MARK: usize = size_of::<T>();
    const ID: usize = size_of::<T>() + 2;

    /// A lane named `name` whose close entry is the instruction data prefix
    /// `close`, receiving the lane as account `at`.
    pub const fn new(name: &[u8], close: &'static [u8], at: u8) -> Self {
        assert!(!close.is_empty(), "a lane needs a close prefix");
        Self {
            id: lane_id(name),
            close,
            at,
            body: PhantomData,
        }
    }

    /// This lane's id.
    pub const fn id(&self) -> [u8; 8] {
        self.id
    }

    /// Write the closed form into a newly created, zeroed account.
    pub fn format(&self, program_id: &Address, lane: &AccountView<'_>) -> ProgramResult {
        if !lane.owned_by(program_id) {
            return Err(ProgramError::IncorrectProgramId);
        }
        let mut data = lane.try_borrow_mut()?;
        if data.len() != Self::LEN || data.iter().any(|b| *b != 0) {
            return Err(ProgramError::AccountAlreadyInitialized);
        }
        data[Self::ID..].copy_from_slice(&self.id);
        Ok(())
    }

    /// Open the lane until top-level instruction `close_at` of this
    /// transaction, then let `init` fill the zeroed body.
    pub fn open(
        &self,
        program_id: &Address,
        lane: &AccountView<'_>,
        sysvar: &AccountView<'_>,
        close_at: u16,
        init: impl FnOnce(&mut T) -> ProgramResult,
    ) -> ProgramResult {
        let mut data = self.lane_bytes(program_id, lane)?;
        if data[Self::MARK..Self::ID] != [0, 0] {
            return Err(ProgramError::AccountAlreadyInitialized);
        }
        if sysvar.address().as_array() != &SYSVAR {
            return Err(ProgramError::UnsupportedSysvar);
        }
        let ixs = sysvar.try_borrow()?;
        self.require_close(&ixs, program_id, lane.address(), close_at)?;
        data[Self::MARK..Self::ID].copy_from_slice(&close_at.to_le_bytes());
        init(body_mut::<T>(&mut data))
    }

    /// Read and write the body of the open lane.
    #[inline]
    pub fn with<R>(
        &self,
        program_id: &Address,
        lane: &AccountView<'_>,
        f: impl FnOnce(&mut T) -> Result<R, ProgramError>,
    ) -> Result<R, ProgramError> {
        let mut data = self.lane_bytes(program_id, lane)?;
        if data[Self::MARK..Self::ID] == [0, 0] {
            return Err(ProgramError::UninitializedAccount);
        }
        f(body_mut::<T>(&mut data))
    }

    /// Read the open lane of program `owner`, which may be another program.
    /// Succeeds only when the body was written in this transaction.
    #[inline]
    pub fn read<R>(
        &self,
        owner: &Address,
        lane: &AccountView<'_>,
        f: impl FnOnce(&T) -> Result<R, ProgramError>,
    ) -> Result<R, ProgramError> {
        if !lane.owned_by(owner) {
            return Err(ProgramError::IncorrectProgramId);
        }
        let data = lane.try_borrow()?;
        if data.len() != Self::LEN || data[Self::ID..] != self.id {
            return Err(ProgramError::InvalidAccountData);
        }
        if data[Self::MARK..Self::ID] == [0, 0] {
            return Err(ProgramError::UninitializedAccount);
        }
        // SAFETY: `data` holds `LEN` bytes, the first `size_of::<T>()` of
        // which are the body. `T: Pod` has alignment one and accepts every
        // bit pattern, and the reference lives no longer than the borrow.
        f(unsafe { &*(data.as_ptr() as *const T) })
    }

    /// Settle the open lane with `settle`, then return it to the closed form.
    pub fn close(
        &self,
        program_id: &Address,
        lane: &AccountView<'_>,
        settle: impl FnOnce(&T) -> ProgramResult,
    ) -> ProgramResult {
        let mut data = self.lane_bytes(program_id, lane)?;
        if data[Self::MARK..Self::ID] == [0, 0] {
            return Err(ProgramError::UninitializedAccount);
        }
        settle(body_mut::<T>(&mut data))?;
        data[..Self::ID].fill(0);
        Ok(())
    }

    #[inline(always)]
    fn lane_bytes<'a>(
        &self,
        program_id: &Address,
        lane: &'a AccountView<'_>,
    ) -> Result<crate::RefMut<'a, [u8]>, ProgramError> {
        if !lane.owned_by(program_id) {
            return Err(ProgramError::IncorrectProgramId);
        }
        let data = lane.try_borrow_mut()?;
        if data.len() != Self::LEN || data[Self::ID..] != self.id {
            return Err(ProgramError::InvalidAccountData);
        }
        Ok(data)
    }

    /// Instruction `close_at` must come after the current one and be this
    /// program's close entry with `lane` writable at position `at`.
    fn require_close(
        &self,
        ixs: &[u8],
        program_id: &Address,
        lane: &Address,
        close_at: u16,
    ) -> ProgramResult {
        match self.names_close(ixs, program_id, lane, close_at) {
            Some(true) => Ok(()),
            _ => Err(ProgramError::InvalidInstructionData),
        }
    }

    #[inline(always)]
    fn names_close(
        &self,
        ixs: &[u8],
        program_id: &Address,
        lane: &Address,
        close_at: u16,
    ) -> Option<bool> {
        let count = read_u16(ixs, 0)?;
        let current = read_u16(ixs, ixs.len().checked_sub(2)?)?;
        if close_at <= current || close_at >= count {
            return Some(false);
        }
        let start = read_u16(ixs, 2 + 2 * close_at as usize)? as usize;
        let metas = read_u16(ixs, start)? as usize;
        if self.at as usize >= metas {
            return Some(false);
        }
        let meta = start + 2 + 33 * self.at as usize;
        let program_at = start + 2 + 33 * metas;
        let data_at = program_at + 34;
        let flags = *ixs.get(meta)?;
        let key = ixs.get(meta + 1..meta + 33)?;
        let program = ixs.get(program_at..program_at + 32)?;
        let len = read_u16(ixs, program_at + 32)? as usize;
        let data = ixs.get(data_at..data_at + len)?;
        Some(
            flags & WRITABLE != 0
                && key == lane.as_array()
                && program == program_id.as_array()
                && data.starts_with(self.close),
        )
    }
}

#[inline(always)]
fn read_u16(data: &[u8], at: usize) -> Option<u16> {
    match data.get(at..at.wrapping_add(2)) {
        Some(&[lo, hi]) => Some(u16::from_le_bytes([lo, hi])),
        _ => None,
    }
}

#[inline(always)]
fn body_mut<T: Pod>(data: &mut [u8]) -> &mut T {
    // SAFETY: callers pass a slice of `Lane::<T>::LEN` bytes, so the first
    // `size_of::<T>()` are in bounds. `T: Pod` has alignment one and accepts
    // every bit pattern, and the exclusive borrow of `data` covers the
    // returned reference.
    unsafe { &mut *(data.as_mut_ptr() as *mut T) }
}
