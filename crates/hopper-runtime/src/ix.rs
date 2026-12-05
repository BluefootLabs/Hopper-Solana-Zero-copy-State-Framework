//! Instructions built from a program's own handlers.
//!
//! `#[program]` writes one function per instruction into a module named
//! `ix`, and `#[derive(Accounts)]` writes a `<Context>Keys` struct that
//! holds the addresses the instruction needs. Together they turn a test's
//! hand-assembled bytes into a call with the handler's own argument types:
//!
//! ```ignore
//! let (vault, bump) = OpenKeys::find_vault(&PROGRAM_ID, &owner);
//! let open = vault_program::ix::open(&PROGRAM_ID, OpenKeys { owner, vault }, bump);
//! let deposit = vault_program::ix::deposit(&PROGRAM_ID, DepositKeys { owner, vault }, 500);
//! ```
//!
//! The account order, the signer and writable flags, the discriminator and
//! the argument encoding all come from what the program declares, so a
//! builder cannot drift from the dispatcher that reads what it wrote.
//!
//! Nothing here allocates. A [`Built`] instruction is a plain value whose
//! capacity is fixed by the handler's signature, so it works in a `no_std`
//! crate as well as in a host test.

use crate::{Address, ProgramError};

/// One account of an instruction: its address and what the instruction asks
/// of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Meta {
    pub address: Address,
    pub is_signer: bool,
    pub is_writable: bool,
}

impl Meta {
    #[inline(always)]
    pub const fn new(address: Address, is_signer: bool, is_writable: bool) -> Self {
        Self {
            address,
            is_signer,
            is_writable,
        }
    }

    /// An account the instruction only reads.
    #[inline(always)]
    pub const fn readonly(address: Address) -> Self {
        Self::new(address, false, false)
    }

    /// An account the instruction may write.
    #[inline(always)]
    pub const fn writable(address: Address) -> Self {
        Self::new(address, false, true)
    }
}

/// The addresses of a context's accounts, in the shape `#[derive(Accounts)]`
/// generates as `<Context>Keys`.
///
/// A field per account the caller has to name. Program accounts are left
/// out, because their addresses are fixed. An optional account is an
/// `Option<Address>`, and `None` becomes the program id with no privileges,
/// which is how an absent optional account is passed. A composite field is
/// the inner context's own keys.
pub trait IxKeys {
    /// How many accounts the context declares, composites flattened and
    /// each array of account groups counted in full.
    const COUNT: usize;

    /// How many accounts these keys name. [`COUNT`](Self::COUNT), except
    /// for a context that takes a [`Rest`](crate::group::Rest) or an
    /// [`InTurn`](crate::group::InTurn) of account groups, whose keys name
    /// as many groups as the caller put in them.
    #[inline(always)]
    fn count(&self) -> usize {
        Self::COUNT
    }

    /// Write one [`Meta`] per account, in the order the context declares
    /// them. `out` holds exactly [`count`](Self::count) entries.
    fn metas(&self, program_id: &Address, out: &mut [Meta]);
}

/// A context an instruction can be built for.
pub trait IxAccounts {
    /// The generated `<Context>Keys`.
    type Keys: IxKeys;
}

/// Stands in for an account where a seed expression asks for its address.
///
/// A context spells a seed as `owner.address().as_array()`. The generated
/// `find_<field>` functions evaluate the same expression with each account
/// replaced by one of these, so the seeds are written once.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct KeyOf<'a>(pub &'a Address);

impl<'a> KeyOf<'a> {
    #[inline(always)]
    pub const fn address(&self) -> &'a Address {
        self.0
    }

    #[inline(always)]
    pub const fn key(&self) -> &'a Address {
        self.0
    }
}

/// An instruction: the program, its accounts in the order the handler's
/// context declares them, and the data the dispatcher decodes.
///
/// `A` is the most accounts it can name and `D` the most bytes its data can
/// take. Both come from the handler's signature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Built<const A: usize, const D: usize> {
    program_id: Address,
    accounts: [Meta; A],
    account_len: usize,
    data: [u8; D],
    data_len: usize,
}

impl<const A: usize, const D: usize> Built<A, D> {
    /// An instruction for `program_id` with no accounts and no data.
    #[inline]
    pub const fn new(program_id: Address) -> Self {
        Self {
            program_id,
            accounts: [Meta::readonly(Address::new([0u8; 32])); A],
            account_len: 0,
            data: [0u8; D],
            data_len: 0,
        }
    }

    /// The program the instruction is for.
    #[inline(always)]
    pub const fn program_id(&self) -> &Address {
        &self.program_id
    }

    /// The accounts, in the order the program reads them.
    #[inline(always)]
    pub fn accounts(&self) -> &[Meta] {
        &self.accounts[..self.account_len]
    }

    /// The accounts, to change one. A test that needs an instruction the
    /// builder would not produce, such as one with a signature missing,
    /// clears the flag here.
    #[inline(always)]
    pub fn accounts_mut(&mut self) -> &mut [Meta] {
        &mut self.accounts[..self.account_len]
    }

    /// The instruction data: the discriminator, then the arguments.
    #[inline(always)]
    pub fn data(&self) -> &[u8] {
        &self.data[..self.data_len]
    }

    /// The instruction data, to change a byte of it.
    #[inline(always)]
    pub fn data_mut(&mut self) -> &mut [u8] {
        &mut self.data[..self.data_len]
    }

    /// Add one account after the ones already there. `NotEnoughAccountKeys`
    /// when the instruction has no room for it.
    #[inline]
    pub fn push_account(&mut self, meta: Meta) -> Result<(), ProgramError> {
        let slot = self
            .accounts
            .get_mut(self.account_len)
            .ok_or(ProgramError::NotEnoughAccountKeys)?;
        *slot = meta;
        self.account_len += 1;
        Ok(())
    }

    /// The same instruction followed by `remaining`, for a handler that
    /// declares remaining accounts. `NotEnoughAccountKeys` when there are
    /// more than the handler declares room for.
    #[inline]
    pub fn with_remaining(mut self, remaining: &[Meta]) -> Result<Self, ProgramError> {
        for meta in remaining {
            self.push_account(*meta)?;
        }
        Ok(self)
    }

    /// Set the context's accounts from its keys.
    #[doc(hidden)]
    #[inline]
    pub fn set_keys<K: IxKeys>(&mut self, keys: &K) -> Result<(), ProgramError> {
        let program_id = self.program_id;
        let count = keys.count();
        let out = self
            .accounts
            .get_mut(..count)
            .ok_or(ProgramError::NotEnoughAccountKeys)?;
        keys.metas(&program_id, out);
        self.account_len = count;
        Ok(())
    }

    /// Set the data to what `fill` writes into the buffer and says it wrote.
    #[doc(hidden)]
    #[inline]
    pub fn set_data_with(
        &mut self,
        fill: impl FnOnce(&mut [u8]) -> Result<usize, ProgramError>,
    ) -> Result<(), ProgramError> {
        let written = fill(&mut self.data)?;
        if written > D {
            return Err(ProgramError::InvalidInstructionData);
        }
        self.data_len = written;
        Ok(())
    }
}

/// What an infallible builder calls if an argument wrote more bytes than its
/// type declares. No type in Hopper does.
#[doc(hidden)]
#[cold]
#[inline(never)]
pub fn arguments_do_not_fit() -> ! {
    panic!("a built instruction's arguments took more bytes than their types declare")
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Pair {
        payer: Address,
        note: Option<Address>,
    }

    impl IxKeys for Pair {
        const COUNT: usize = 2;
        fn metas(&self, program_id: &Address, out: &mut [Meta]) {
            out[0] = Meta::new(self.payer, true, true);
            out[1] = match self.note {
                Some(note) => Meta::writable(note),
                None => Meta::readonly(*program_id),
            };
        }
    }

    const PROGRAM: Address = Address::new([9u8; 32]);

    #[test]
    fn keys_and_data_fill_an_instruction_in_place() {
        let payer = Address::new([1u8; 32]);
        let mut ix = Built::<3, 8>::new(PROGRAM);
        assert!(ix.accounts().is_empty());
        assert!(ix.data().is_empty());

        ix.set_keys(&Pair { payer, note: None }).unwrap();
        ix.set_data_with(|out| {
            out[..3].copy_from_slice(&[7, 1, 2]);
            Ok(3)
        })
        .unwrap();

        assert_eq!(ix.program_id(), &PROGRAM);
        assert_eq!(
            ix.accounts(),
            &[Meta::new(payer, true, true), Meta::readonly(PROGRAM)]
        );
        assert_eq!(ix.data(), &[7, 1, 2]);

        // A test can ask for what the builder would not write.
        ix.accounts_mut()[0].is_signer = false;
        ix.data_mut()[0] = 8;
        assert!(!ix.accounts()[0].is_signer);
        assert_eq!(ix.data()[0], 8);
    }

    #[test]
    fn remaining_accounts_stop_at_the_room_the_handler_declares() {
        let payer = Address::new([1u8; 32]);
        let extra = Meta::readonly(Address::new([2u8; 32]));
        let mut ix = Built::<3, 1>::new(PROGRAM);
        ix.set_keys(&Pair {
            payer,
            note: Some(Address::new([3u8; 32])),
        })
        .unwrap();

        let one = ix.clone().with_remaining(&[extra]).unwrap();
        assert_eq!(one.accounts().len(), 3);
        assert_eq!(one.accounts()[2], extra);
        assert_eq!(
            ix.with_remaining(&[extra, extra]).err(),
            Some(ProgramError::NotEnoughAccountKeys)
        );
    }

    #[test]
    fn keys_that_do_not_fit_and_data_that_overruns_are_refused() {
        let mut small = Built::<1, 2>::new(PROGRAM);
        assert_eq!(
            small
                .set_keys(&Pair {
                    payer: PROGRAM,
                    note: None
                })
                .err(),
            Some(ProgramError::NotEnoughAccountKeys)
        );
        assert_eq!(
            small.set_data_with(|_| Ok(3)).err(),
            Some(ProgramError::InvalidInstructionData)
        );
        assert!(small.data().is_empty());
    }

    #[test]
    fn a_seed_expression_reads_an_address_through_the_stand_in() {
        let owner = Address::new([4u8; 32]);
        let stand_in = KeyOf(&owner);
        assert_eq!(stand_in.address().as_array(), &[4u8; 32]);
        assert_eq!(stand_in.key(), &owner);
    }
}
