//! Repeated groups of accounts.
//!
//! A group is a struct of account wrappers with `#[derive(AccountGroup)]`:
//!
//! ```ignore
//! #[derive(AccountGroup)]
//! pub struct Berth<'info> {
//!     #[account(mut)]
//!     pub ledger: StateMut<'info, Ledger>,
//!     #[account(mut, distinct)]
//!     pub purse: UncheckedAccount<'info>,
//! }
//! ```
//!
//! A context takes groups after its own accounts. A fixed number is an
//! array. However many the transaction brings is a [`Rest`], up to its
//! bound:
//!
//! ```ignore
//! #[derive(Accounts)]
//! pub struct Settle<'info> {
//!     pub harbormaster: Signer<'info>,
//!     pub berths: Rest<Berth<'info>, 6>,
//! }
//!
//! for berth in ctx.accounts.berths.iter_mut() {
//!     berth.ledger.settled.checked_add_assign(1)?;
//! }
//! ```
//!
//! A `Rest` binds every group before the handler runs and holds them all
//! until it returns. An [`InTurn`] takes the same accounts and binds one
//! group at a time, when the handler asks for it:
//!
//! ```ignore
//! pub berths: InTurn<'info, Berth<'info>, 6>,
//!
//! while let Some(mut berth) = ctx.accounts.berths.next()? {
//!     berth.ledger.settled.checked_add_assign(1)?;
//! }
//! ```
//!
//! Taking them in turn costs less, and it is the form for a handler that
//! deals with one group and moves on. A `Rest` is for a handler that needs
//! two groups at once, or the same group twice.
//!
//! Every field of a group binds as the wrapper it is declared as, with the
//! checks that wrapper makes anywhere else: a [`StateMut`] is held while
//! the group lives, a [`Signer`] signed. The accounts are taken in order,
//! a group at a time. A transaction that brings part of a group, or more
//! groups than the bound, is refused before any group is bound.
//!
//! A held account cannot be in two groups of an array or a `Rest`, because
//! the second hold is refused. Taken in turn, the first hold is over by
//! the time the second group binds, so the account can come round again.
//! Any other field is free to repeat, and a route whose legs share a token
//! account depends on that. Marking a field `distinct` ends it in every
//! form: a `distinct` account is in that field of one group only, and is
//! none of the accounts the context itself declares writable. That is
//! compared before any group is bound as well.
//!
//! The derive also writes the caller's side, `BerthKeys`, one address per
//! field. The context's keys struct asks for an array of them, or for a
//! [`RestKeys`] where the count varies:
//!
//! ```ignore
//! SettleKeys {
//!     harbormaster,
//!     berths: [BerthKeys { ledger, purse }].into(),
//! }
//! ```
//!
//! [`StateMut`]: crate::account_wrappers::StateMut
//! [`Signer`]: crate::account_wrappers::Signer

use core::marker::PhantomData;
use core::mem::{ManuallyDrop, MaybeUninit};
use core::ops::{Deref, DerefMut};

use crate::account::AccountView;
use crate::address::Address;
use crate::error::ProgramError;
use crate::ix::Meta;
use crate::ProgramResult;

/// A struct of account wrappers that binds from consecutive accounts.
///
/// `#[derive(AccountGroup)]` implements it, and writes the caller's side
/// next to it: a struct named after the group with `Keys` appended, which
/// implements [`GroupKeys`]. A type of your own can be a group by
/// implementing this and writing that struct, because a context names it
/// in its own keys.
pub trait AccountGroup<'info>: Sized {
    /// How many accounts one group takes. At least one.
    const COUNT: usize;

    /// The fields marked `distinct`, each as its place in the group: `0`
    /// is the group's first account. An account in one of these places is
    /// in that place of no other group.
    const DISTINCT: &'static [usize] = &[];

    /// The layouts each field can hold, for the program-wide layout
    /// comparison. Empty for a group written by hand.
    #[doc(hidden)]
    const LAYOUTS: &'static [&'static [Option<crate::layout::LayoutFacts>]] = &[];

    /// Bind one group from the first [`COUNT`](Self::COUNT) of `accounts`.
    ///
    /// `NotEnoughAccountKeys` when there are fewer. Accounts past the
    /// group are not looked at.
    fn bind_group(
        accounts: &'info [AccountView<'info>],
        program_id: &Address,
    ) -> Result<Self, ProgramError>;
}

/// One account of a group as a caller passes it: the field's name and the
/// flags the group declares for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GroupAccount {
    /// The field's name.
    pub name: &'static str,
    /// Whether the account is passed writable.
    pub writable: bool,
    /// Whether the account signs. A `OneOf` field also signs when the
    /// variant passed does, which is the caller's to say.
    pub signer: bool,
    /// The variants of a `OneOf` field, in the order they are tried.
    /// Empty for any other field.
    pub variants: &'static [crate::choice::ChoiceVariant],
    /// The one address the account can have, when the group fixes it: a
    /// field declared `address = ..` with a literal or a constant, or a
    /// `Program<'info, P>` field. `None` in a compiled row. A program's
    /// manifest export writes it in, and a client then fills the account
    /// in and does not ask for it.
    pub address: Option<[u8; 32]>,
}

/// The caller's side of a group: the addresses one group is made of.
/// `#[derive(AccountGroup)]` writes the type, named after the group with
/// `Keys` appended, and implements this for it.
pub trait GroupKeys {
    /// How many accounts one group takes.
    const COUNT: usize;

    /// The group's name, as its struct spells it. Empty for keys written
    /// by hand that do not say.
    const NAME: &'static str = "";

    /// The accounts of one group, in order: what a program's manifest
    /// publishes, and what a generated client asks its caller for. Empty
    /// for keys written by hand that do not say, and a client then passes
    /// the group's accounts one by one.
    const ACCOUNTS: &'static [GroupAccount] = &[];

    /// Write one [`Meta`] per account of the group, in the order the group
    /// declares them. `out` holds exactly [`COUNT`](Self::COUNT) entries.
    fn metas(&self, out: &mut [Meta]);

    /// Hand `emit` each account of the group whose address the group
    /// fixes: the field's name and the bytes of the address. Off chain
    /// only, where a program's manifest export reads it. Keys written by
    /// hand that fix no address leave it as it is.
    #[cfg(not(target_os = "solana"))]
    #[doc(hidden)]
    fn fixed_addresses(_emit: &mut dyn FnMut(&'static str, &[u8])) {}
}

/// The groups a transaction brings after a context's own accounts: none,
/// or any number up to `MAX`.
///
/// It reads as a slice of `G`. The groups are dropped with it, which is
/// when a held account in one is let go.
pub struct Rest<G, const MAX: usize> {
    items: [MaybeUninit<G>; MAX],
    len: usize,
}

impl<G, const MAX: usize> Rest<G, MAX> {
    /// No groups.
    #[inline(always)]
    pub const fn new() -> Self {
        Self {
            items: [const { MaybeUninit::uninit() }; MAX],
            len: 0,
        }
    }

    /// Add one group after the ones already there, or hand it back when
    /// there is no room for it.
    #[inline(always)]
    pub fn push(&mut self, group: G) -> Result<(), G> {
        match self.items.get_mut(self.len) {
            Some(slot) => {
                slot.write(group);
                self.len += 1;
                Ok(())
            }
            None => Err(group),
        }
    }

    /// The groups, in the order the transaction passed them.
    #[inline(always)]
    pub fn as_slice(&self) -> &[G] {
        // SAFETY: `push` wrote the first `len` items and is the only code
        // that raises `len`, so they are initialized. `MaybeUninit<G>` has
        // the layout of `G`, and `len <= MAX` keeps the slice inside the
        // array.
        unsafe { core::slice::from_raw_parts(self.items.as_ptr().cast::<G>(), self.len) }
    }

    /// The groups, to write through.
    #[inline(always)]
    pub fn as_mut_slice(&mut self) -> &mut [G] {
        // SAFETY: as in `as_slice`. `&mut self` makes the slice the only
        // way to reach the items while it lives.
        unsafe { core::slice::from_raw_parts_mut(self.items.as_mut_ptr().cast::<G>(), self.len) }
    }

    /// All `MAX` groups as an array, or the groups back when some are
    /// missing.
    #[inline(always)]
    pub fn into_array(self) -> Result<[G; MAX], Self> {
        if self.len != MAX {
            return Err(self);
        }
        let this = ManuallyDrop::new(self);
        // SAFETY: `len == MAX`, so every item is initialized, and an array
        // of `MaybeUninit<G>` has the layout of an array of `G`. `this` is
        // never dropped, so each group is moved out exactly once.
        Ok(unsafe { core::ptr::read(this.items.as_ptr().cast::<[G; MAX]>()) })
    }
}

impl<G, const MAX: usize> Default for Rest<G, MAX> {
    #[inline(always)]
    fn default() -> Self {
        Self::new()
    }
}

impl<G, const MAX: usize> Drop for Rest<G, MAX> {
    #[inline(always)]
    fn drop(&mut self) {
        let groups: *mut [G] = self.as_mut_slice();
        // SAFETY: `groups` is the initialized prefix of the array, and
        // nothing reads it after this: the value is being dropped.
        unsafe { core::ptr::drop_in_place(groups) }
    }
}

impl<G, const MAX: usize> Deref for Rest<G, MAX> {
    type Target = [G];

    #[inline(always)]
    fn deref(&self) -> &[G] {
        self.as_slice()
    }
}

impl<G, const MAX: usize> DerefMut for Rest<G, MAX> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut [G] {
        self.as_mut_slice()
    }
}

impl<'r, G, const MAX: usize> IntoIterator for &'r Rest<G, MAX> {
    type Item = &'r G;
    type IntoIter = core::slice::Iter<'r, G>;

    #[inline(always)]
    fn into_iter(self) -> Self::IntoIter {
        self.as_slice().iter()
    }
}

impl<'r, G, const MAX: usize> IntoIterator for &'r mut Rest<G, MAX> {
    type Item = &'r mut G;
    type IntoIter = core::slice::IterMut<'r, G>;

    #[inline(always)]
    fn into_iter(self) -> Self::IntoIter {
        self.as_mut_slice().iter_mut()
    }
}

impl<G, const MAX: usize> Rest<G, MAX> {
    /// Bind every account of `accounts` as groups of `G` into this `Rest`,
    /// where it stands. What a context runs on its own field, so the groups
    /// are written once and never moved.
    ///
    /// A group that fails leaves the ones bound before it here, and they
    /// are let go of when this is dropped.
    #[doc(hidden)]
    #[inline(always)]
    pub fn bind_in_place<'info>(
        &mut self,
        accounts: &'info [AccountView<'info>],
        program_id: &Address,
    ) -> ProgramResult
    where
        G: AccountGroup<'info>,
    {
        check_groups::<G>(accounts, MAX.saturating_sub(self.len))?;
        // The count is kept in a local and written back once, on every way
        // out, so a group that fails still leaves the ones before it to be
        // let go of.
        let mut len = self.len;
        let mut left = accounts;
        let outcome = loop {
            if left.is_empty() {
                break Ok(());
            }
            let Some(slot) = self.items.get_mut(len) else {
                break Err(crate::ERR_TOO_MANY_ACCOUNTS);
            };
            match G::bind_group(left, program_id) {
                Ok(group) => {
                    slot.write(group);
                    len += 1;
                    left = left.get(G::COUNT..).unwrap_or(&[]);
                }
                Err(error) => break Err(error),
            }
        };
        self.len = len;
        outcome
    }
}

/// Bind every account of `accounts` as groups of `G`, at most `MAX`.
///
/// `NotEnoughAccountKeys` when the accounts do not divide into whole
/// groups, and [`ERR_TOO_MANY_ACCOUNTS`](crate::ERR_TOO_MANY_ACCOUNTS)
/// when they make more than `MAX`. A group that fails to bind lets go of
/// the ones bound before it.
#[inline(always)]
pub fn bind_rest<'info, G: AccountGroup<'info>, const MAX: usize>(
    accounts: &'info [AccountView<'info>],
    program_id: &Address,
) -> Result<Rest<G, MAX>, ProgramError> {
    let mut groups = Rest::<G, MAX>::new();
    groups.bind_in_place(accounts, program_id)?;
    Ok(groups)
}

/// Bind the first `N` groups of `accounts` and return the accounts after
/// them. `NotEnoughAccountKeys` when there are fewer.
#[inline(always)]
pub fn bind_array<'info, G: AccountGroup<'info>, const N: usize>(
    accounts: &'info [AccountView<'info>],
    program_id: &Address,
) -> Result<([G; N], &'info [AccountView<'info>]), ProgramError> {
    let (mine, after) = split_groups::<G, N>(accounts)?;
    Ok((bind_exactly(mine, program_id)?, after))
}

/// Bind `accounts` as exactly `N` groups. `NotEnoughAccountKeys` when
/// they make fewer, and
/// [`ERR_TOO_MANY_ACCOUNTS`](crate::ERR_TOO_MANY_ACCOUNTS) when they make
/// more. A context passes the accounts [`split_groups`] cut for the field.
#[doc(hidden)]
#[inline(always)]
pub fn bind_exactly<'info, G: AccountGroup<'info>, const N: usize>(
    accounts: &'info [AccountView<'info>],
    program_id: &Address,
) -> Result<[G; N], ProgramError> {
    let mut groups = Rest::<G, N>::new();
    groups.bind_in_place(accounts, program_id)?;
    match groups.into_array() {
        Ok(array) => Ok(array),
        Err(_) => Err(ProgramError::NotEnoughAccountKeys),
    }
}

/// The groups after a context's own accounts, bound one at a time: none,
/// or any number up to `MAX`.
///
/// A [`Rest`] binds every group before the handler runs and holds them all
/// until it returns. An `InTurn` binds a group when the handler takes it,
/// and the handler lets go of it before it takes the next:
///
/// ```ignore
/// #[derive(Accounts)]
/// pub struct Settle<'info> {
///     pub harbormaster: Signer<'info>,
///     pub berths: InTurn<'info, Berth<'info>, 6>,
/// }
///
/// while let Some(mut berth) = ctx.accounts.berths.next()? {
///     berth.ledger.settled.checked_add_assign(1)?;
/// }
/// ```
///
/// The accounts are counted before the handler runs: whole groups, and no
/// more than `MAX`. What is `distinct` is compared then too, with the other
/// groups and with the accounts the context itself writes. Everything else
/// about a group is checked when it is taken, with every check a group in
/// a `Rest` gets. A group the handler never takes is never checked, and
/// never used.
///
/// One group is held at a time, so this is the cheapest way to take a
/// count that varies, and nothing stops a transaction from passing the same
/// held account in two groups: the second is bound after the first is let
/// go of. Mark the field `distinct` to refuse that.
pub struct InTurn<'info, G, const MAX: usize> {
    /// The accounts of the groups not taken yet.
    left: &'info [AccountView<'info>],
    program_id: &'info Address,
    group: PhantomData<fn() -> G>,
}

impl<'info, G: AccountGroup<'info>, const MAX: usize> InTurn<'info, G, MAX> {
    /// Take `accounts` as groups of `G`, binding none of them yet.
    ///
    /// `NotEnoughAccountKeys` when the accounts do not divide into whole
    /// groups, [`ERR_TOO_MANY_ACCOUNTS`](crate::ERR_TOO_MANY_ACCOUNTS) when
    /// they make more than `MAX`, and `InvalidArgument` when one account is
    /// in a `distinct` place of two groups.
    #[inline(always)]
    pub fn bind(
        accounts: &'info [AccountView<'info>],
        program_id: &'info Address,
    ) -> Result<Self, ProgramError> {
        check_groups::<G>(accounts, MAX)?;
        Ok(Self {
            left: accounts,
            program_id,
            group: PhantomData,
        })
    }

    /// Bind the next group, or `None` when every group has been taken.
    ///
    /// The group is the caller's: what it holds is let go of when it is
    /// dropped, which a `while let` loop does at the end of each turn.
    // Not `Iterator::next`: a group can fail to bind, and the failure is
    // the instruction's, so it comes out in front of the `Option`.
    #[allow(clippy::should_implement_trait)]
    #[inline(always)]
    pub fn next(&mut self) -> Result<Option<G>, ProgramError> {
        if self.left.is_empty() {
            return Ok(None);
        }
        let group = G::bind_group(self.left, self.program_id)?;
        self.left = self.left.get(G::COUNT..).unwrap_or(&[]);
        Ok(Some(group))
    }

    /// How many groups have not been taken yet. Before the first is taken,
    /// how many the transaction brought.
    #[inline(always)]
    pub fn remaining(&self) -> usize {
        self.left.len() / G::COUNT
    }
}

/// What is tested before any group of a field is bound. `accounts` are the
/// field's groups laid end to end: they make whole groups, no more than
/// `most`, and no account is in a `distinct` place of two of them.
#[inline(always)]
fn check_groups<'info, G: AccountGroup<'info>>(
    accounts: &[AccountView<'_>],
    most: usize,
) -> ProgramResult {
    const { assert!(G::COUNT > 0, "an account group takes at least one account") };
    if !accounts.len().is_multiple_of(G::COUNT) {
        return Err(ProgramError::NotEnoughAccountKeys);
    }
    if accounts.len() > most.saturating_mul(G::COUNT) {
        return Err(crate::ERR_TOO_MANY_ACCOUNTS);
    }
    // Each `distinct` place of each group against the same place of every
    // group after it. Walked by position, which compiles to one load and
    // one compare a pair.
    for &place in G::DISTINCT {
        let mut mine_at = place;
        while let Some(mine) = accounts.get(mine_at) {
            let mut theirs_at = mine_at + G::COUNT;
            while let Some(theirs) = accounts.get(theirs_at) {
                if crate::context::same_record(theirs, mine) {
                    return Err(ProgramError::InvalidArgument);
                }
                theirs_at += G::COUNT;
            }
            mine_at += G::COUNT;
        }
    }
    Ok(())
}

/// Refuse `account` when it is in a `distinct` place of one of the groups
/// laid end to end in `accounts`. Nothing for a group without such a
/// place. A context calls this with each account of its own that it
/// declares writable, so a `distinct` account is not one the context
/// writes under another name.
#[doc(hidden)]
#[inline(always)]
pub fn distinct_from_account<'info, G: AccountGroup<'info>>(
    accounts: &[AccountView<'_>],
    account: &AccountView<'_>,
) -> ProgramResult {
    const { assert!(G::COUNT > 0, "an account group takes at least one account") };
    for &place in G::DISTINCT {
        let mut theirs_at = place;
        while let Some(theirs) = accounts.get(theirs_at) {
            if crate::context::same_record(theirs, account) {
                return Err(ProgramError::InvalidArgument);
            }
            theirs_at += G::COUNT;
        }
    }
    Ok(())
}

/// The first `N` groups of `G` in `accounts`, and the accounts after them.
/// `NotEnoughAccountKeys` when there are fewer. What a context reads
/// before it binds an array of groups, to compare their `distinct` places
/// with its own accounts.
#[doc(hidden)]
#[inline(always)]
pub fn split_groups<'info, G: AccountGroup<'info>, const N: usize>(
    accounts: &'info [AccountView<'info>],
) -> Result<(&'info [AccountView<'info>], &'info [AccountView<'info>]), ProgramError> {
    accounts
        .split_at_checked(const { N * G::COUNT })
        .ok_or(ProgramError::NotEnoughAccountKeys)
}

/// The addresses of the groups a [`Rest`] or an [`InTurn`] takes: none, or
/// any number up to `MAX`. The keys struct of a context with either field
/// asks for one over the group's keys.
///
/// ```ignore
/// let two: RestKeys<BerthKeys, 6> = [first, second].into();
/// let some = RestKeys::<BerthKeys, 6>::from_slice(&found)?;
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RestKeys<K, const MAX: usize> {
    keys: [Option<K>; MAX],
    len: usize,
}

impl<K: Copy, const MAX: usize> RestKeys<K, MAX> {
    /// No groups.
    #[inline]
    pub const fn new() -> Self {
        Self {
            keys: [None; MAX],
            len: 0,
        }
    }

    /// Add one group's keys after the ones already there.
    /// [`ERR_TOO_MANY_ACCOUNTS`](crate::ERR_TOO_MANY_ACCOUNTS) when the
    /// context takes no more.
    #[inline]
    pub fn push(&mut self, keys: K) -> ProgramResult {
        let slot = self
            .keys
            .get_mut(self.len)
            .ok_or(crate::ERR_TOO_MANY_ACCOUNTS)?;
        *slot = Some(keys);
        self.len += 1;
        Ok(())
    }

    /// The keys of `groups`, in order.
    /// [`ERR_TOO_MANY_ACCOUNTS`](crate::ERR_TOO_MANY_ACCOUNTS) when there
    /// are more than `MAX`.
    #[inline]
    pub fn from_slice(groups: &[K]) -> Result<Self, ProgramError> {
        let mut keys = Self::new();
        for group in groups {
            keys.push(*group)?;
        }
        Ok(keys)
    }

    /// How many groups.
    #[inline(always)]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Whether there are no groups.
    #[inline(always)]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Each group's keys, in order.
    #[inline]
    pub fn iter(&self) -> impl Iterator<Item = &K> {
        self.keys.iter().flatten()
    }
}

impl<K: Copy, const MAX: usize> Default for RestKeys<K, MAX> {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

/// An array of at most `MAX` groups. A longer one does not compile.
impl<K: Copy, const N: usize, const MAX: usize> From<[K; N]> for RestKeys<K, MAX> {
    #[inline]
    fn from(groups: [K; N]) -> Self {
        const { assert!(N <= MAX, "more groups than the context's `Rest` takes") };
        let mut keys = Self::new();
        for group in groups {
            // There is room: `N <= MAX` was tested when this compiled.
            let _ = keys.push(group);
        }
        keys
    }
}

/// Write the metas of `groups`, one group after another, into `out` and
/// return how many were written. `out` is the room left in an instruction.
#[doc(hidden)]
#[inline]
pub fn write_group_metas<'k, K: GroupKeys + 'k>(
    groups: impl IntoIterator<Item = &'k K>,
    out: &mut [Meta],
) -> usize {
    let mut written = 0;
    for group in groups {
        let Some(slot) = out.get_mut(written..written + K::COUNT) else {
            break;
        };
        group.metas(slot);
        written += K::COUNT;
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account_wrappers::{Signer, StateMut, UncheckedAccount};
    use crate::choice::ChoiceArm;
    use crate::layout::{HopperHeader, LayoutContract};

    use hopper_native::{
        AccountView as NativeAccountView, Address as NativeAddress, RuntimeAccount, NOT_BORROWED,
    };

    const PROGRAM: Address = Address::new_from_array([0xB7; 32]);

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    struct Ledger {
        settled: [u8; 8],
    }

    // SAFETY: one byte array, no padding, every bit pattern valid.
    unsafe impl crate::Zeroable for Ledger {}
    // SAFETY: as above.
    unsafe impl crate::Pod for Ledger {}

    impl crate::field_map::FieldMap for Ledger {
        const FIELDS: &'static [crate::field_map::FieldInfo] = &[crate::field_map::FieldInfo::new(
            "settled",
            HopperHeader::SIZE,
            8,
        )];
    }

    impl LayoutContract for Ledger {
        const DISC: u8 = 73;
        const VERSION: u8 = 1;
        const LAYOUT_ID: [u8; 8] = [0x73; 8];
        const SIZE: usize = HopperHeader::SIZE + core::mem::size_of::<Self>();
    }

    /// An account at `address`. Two accounts a test holds at once need two
    /// addresses: the host borrow registry tells accounts apart by address.
    fn account(
        address: [u8; 32],
        data_len: usize,
        owner: Address,
        signer: bool,
        writable: bool,
    ) -> (std::vec::Vec<u64>, AccountView<'static>) {
        let mut backing = std::vec![0u64; (RuntimeAccount::SIZE + data_len).div_ceil(8)];
        let raw = backing.as_mut_ptr() as *mut RuntimeAccount;
        // SAFETY: the test owns `backing`, which has room for one header
        // and `data_len` bytes, and keeps it alive next to the view.
        unsafe {
            raw.write(RuntimeAccount {
                borrow_state: NOT_BORROWED,
                is_signer: signer as u8,
                is_writable: writable as u8,
                executable: 0,
                resize_delta: 0,
                address: NativeAddress::new_from_array(address),
                owner: NativeAddress::new_from_array(*owner.as_array()),
                lamports: 42,
                data_len: data_len as u64,
            });
        }
        // SAFETY: `raw` points at the header written above.
        let backend = unsafe { NativeAccountView::new_unchecked(raw) };
        (backing, AccountView::from_backend(backend))
    }

    /// A `Ledger` this program owns, writable.
    fn ledger(address: [u8; 32]) -> (std::vec::Vec<u64>, AccountView<'static>) {
        let (backing, view) = account(address, Ledger::SIZE, PROGRAM, false, true);
        crate::layout::init_header::<Ledger>(&mut view.try_borrow_mut().unwrap()).unwrap();
        (backing, view)
    }

    fn purse(address: [u8; 32]) -> (std::vec::Vec<u64>, AccountView<'static>) {
        account(address, 0, Address::new_from_array([0; 32]), false, true)
    }

    /// What `#[derive(AccountGroup)]` writes for a held ledger and the
    /// purse it pays, with the purse marked `distinct`.
    struct Berth<'info> {
        ledger: StateMut<'info, Ledger>,
        purse: UncheckedAccount<'info>,
    }

    impl<'info> AccountGroup<'info> for Berth<'info> {
        const COUNT: usize = 2;
        const DISTINCT: &'static [usize] = &[1];

        fn bind_group(
            accounts: &'info [AccountView<'info>],
            program_id: &Address,
        ) -> Result<Self, ProgramError> {
            let [ledger, purse, ..] = accounts else {
                return Err(ProgramError::NotEnoughAccountKeys);
            };
            let ledger = <StateMut<'info, Ledger> as ChoiceArm<'info>>::bind(
                ledger,
                program_id,
                |_| Ok(()),
            )?;
            let purse =
                <UncheckedAccount<'info> as ChoiceArm<'info>>::bind(purse, program_id, |_| Ok(()))?;
            Ok(Self { ledger, purse })
        }
    }

    /// One signer and nothing else: a group with no `distinct` field.
    struct Witness<'info> {
        signer: Signer<'info>,
    }

    impl<'info> AccountGroup<'info> for Witness<'info> {
        const COUNT: usize = 1;

        fn bind_group(
            accounts: &'info [AccountView<'info>],
            program_id: &Address,
        ) -> Result<Self, ProgramError> {
            let [signer, ..] = accounts else {
                return Err(ProgramError::NotEnoughAccountKeys);
            };
            let signer = <Signer<'info> as ChoiceArm<'info>>::bind(signer, program_id, |_| Ok(()))?;
            Ok(Self { signer })
        }
    }

    /// `count` berths with their own ledgers and purses, the views in the
    /// order a transaction would pass them.
    fn berths(
        first: u8,
        count: u8,
    ) -> (
        std::vec::Vec<std::vec::Vec<u64>>,
        std::vec::Vec<AccountView<'static>>,
    ) {
        let mut backing = std::vec::Vec::new();
        let mut views = std::vec::Vec::new();
        for berth in 0..count {
            let (ledger_backing, ledger_view) = ledger([first + 2 * berth; 32]);
            let (purse_backing, purse_view) = purse([first + 2 * berth + 1; 32]);
            backing.push(ledger_backing);
            backing.push(purse_backing);
            views.push(ledger_view);
            views.push(purse_view);
        }
        (backing, views)
    }

    fn leaked(views: std::vec::Vec<AccountView<'static>>) -> &'static [AccountView<'static>] {
        std::boxed::Box::leak(views.into_boxed_slice())
    }

    #[test]
    fn a_rest_takes_what_it_is_given_and_reads_as_a_slice() {
        let mut rest = Rest::<u32, 3>::new();
        assert!(rest.is_empty());
        assert!(rest.as_slice().is_empty());
        assert_eq!(rest.push(4), Ok(()));
        assert_eq!(rest.push(5), Ok(()));
        assert_eq!(rest.as_slice(), &[4, 5]);
        rest.as_mut_slice()[0] = 9;
        assert_eq!(&rest[..], &[9, 5]);
        for value in &mut rest {
            *value += 1;
        }
        assert_eq!((&rest).into_iter().copied().sum::<u32>(), 16);

        // Short of its bound it is not an array, and comes back whole.
        let Err(mut rest) = rest.into_array() else {
            panic!("two groups are not an array of three");
        };
        assert_eq!(rest.push(7), Ok(()));
        assert_eq!(rest.push(8), Err(8));
        assert_eq!(rest.into_array().ok(), Some([10, 6, 7]));
        assert!(Rest::<u32, 0>::default().into_array().is_ok());
    }

    #[test]
    fn dropping_a_rest_drops_each_group_once() {
        use core::cell::Cell;

        struct Counted<'c>(&'c Cell<u32>);
        impl Drop for Counted<'_> {
            fn drop(&mut self) {
                self.0.set(self.0.get() + 1);
            }
        }

        let drops = Cell::new(0);
        let mut rest = Rest::<Counted<'_>, 4>::new();
        assert!(rest.push(Counted(&drops)).is_ok());
        assert!(rest.push(Counted(&drops)).is_ok());
        drop(rest);
        assert_eq!(drops.get(), 2);

        // Moved out as an array, the groups are the array's to drop.
        let mut full = Rest::<Counted<'_>, 2>::new();
        assert!(full.push(Counted(&drops)).is_ok());
        assert!(full.push(Counted(&drops)).is_ok());
        let array = full.into_array().ok().expect("full");
        assert_eq!(drops.get(), 2);
        drop(array);
        assert_eq!(drops.get(), 4);
    }

    #[test]
    fn bind_rest_binds_whole_groups_up_to_its_bound() {
        let (_backing, views) = berths(10, 3);
        let accounts = leaked(views);

        let none = bind_rest::<Berth<'_>, 3>(&[], &PROGRAM).unwrap();
        assert!(none.is_empty());

        {
            let mut all = bind_rest::<Berth<'_>, 3>(accounts, &PROGRAM).unwrap();
            assert_eq!(all.len(), 3);
            for berth in all.iter_mut() {
                berth.ledger.settled = 7u64.to_le_bytes();
            }
            assert_eq!(all[2].purse.address(), accounts[5].address());
            // Each ledger is held while the groups live.
            assert!(accounts[0].try_borrow_mut().is_err());
        }
        // And let go of with them.
        assert_eq!(
            accounts[4].load::<Ledger>().unwrap().settled,
            7u64.to_le_bytes()
        );

        // Half a group is not a group.
        assert_eq!(
            bind_rest::<Berth<'_>, 3>(&accounts[..3], &PROGRAM).err(),
            Some(ProgramError::NotEnoughAccountKeys)
        );
        // One group more than the bound.
        assert_eq!(
            bind_rest::<Berth<'_>, 2>(accounts, &PROGRAM).err(),
            Some(crate::ERR_TOO_MANY_ACCOUNTS)
        );
        // A refusal let go of the groups bound before it.
        assert!(accounts[0].try_borrow_mut().is_ok());
    }

    #[test]
    fn bind_array_binds_exactly_its_count_and_returns_the_rest() {
        let (_backing, views) = berths(40, 3);
        let accounts = leaked(views);

        {
            let (pair, after) = bind_array::<Berth<'_>, 2>(accounts, &PROGRAM).unwrap();
            assert_eq!(pair[1].ledger.as_account().address(), accounts[2].address());
            assert_eq!(after.len(), 2);
            assert_eq!(after[0].address(), accounts[4].address());
        }
        assert_eq!(
            bind_array::<Berth<'_>, 2>(&accounts[..3], &PROGRAM).err(),
            Some(ProgramError::NotEnoughAccountKeys)
        );
        assert!(accounts[0].try_borrow_mut().is_ok());

        let (empty, after) = bind_array::<Berth<'_>, 0>(accounts, &PROGRAM).unwrap();
        assert!(empty.is_empty());
        assert_eq!(after.len(), 6);
    }

    #[test]
    fn a_distinct_field_cannot_repeat_and_a_held_one_never_can() {
        // Two berths paying the same purse.
        let (_a, first_ledger) = ledger([70; 32]);
        let (_b, shared_purse) = purse([71; 32]);
        let (_c, second_ledger) = ledger([72; 32]);
        let (_d, same_purse) = purse([71; 32]);
        let accounts = leaked(std::vec![
            first_ledger,
            shared_purse,
            second_ledger,
            same_purse
        ]);
        assert!(crate::context::same_record(&accounts[1], &accounts[3]));
        assert_eq!(
            bind_rest::<Berth<'_>, 4>(accounts, &PROGRAM).err(),
            Some(ProgramError::InvalidArgument)
        );
        assert_eq!(
            bind_array::<Berth<'_>, 2>(accounts, &PROGRAM).err(),
            Some(ProgramError::InvalidArgument)
        );

        // The same ledger in two berths: the second hold is refused.
        let (_e, ledger_once) = ledger([80; 32]);
        let (_f, purse_one) = purse([81; 32]);
        let (_g, purse_two) = purse([83; 32]);
        let twice = leaked(std::vec![
            ledger_once.clone(),
            purse_one,
            ledger_once,
            purse_two
        ]);
        assert_eq!(
            bind_rest::<Berth<'_>, 4>(twice, &PROGRAM).err(),
            Some(ProgramError::AccountBorrowFailed)
        );

        // A group with no `distinct` field takes the same account twice.
        let (_h, signer) = account([90; 32], 0, PROGRAM, true, false);
        let both = leaked(std::vec![signer.clone(), signer]);
        let witnesses = bind_rest::<Witness<'_>, 2>(both, &PROGRAM).unwrap();
        assert_eq!(witnesses.len(), 2);
        assert_eq!(witnesses[0].signer.address(), witnesses[1].signer.address());
        // And is compared with nothing of the context's.
        assert!(distinct_from_account::<Witness<'_>>(both, &both[0]).is_ok());
    }

    #[test]
    fn a_distinct_field_is_none_of_the_accounts_a_context_writes() {
        let (_backing, views) = berths(100, 2);
        let accounts = leaked(views);
        let (_t, treasury) = purse([120; 32]);
        let (_p, second_purse_again) = purse([103; 32]);

        assert!(distinct_from_account::<Berth<'_>>(accounts, &treasury).is_ok());
        // The second berth's purse, passed to the context as its own.
        assert_eq!(
            distinct_from_account::<Berth<'_>>(accounts, &second_purse_again),
            Err(ProgramError::InvalidArgument)
        );
        // A ledger is not a `distinct` field, so it is not compared.
        assert!(distinct_from_account::<Berth<'_>>(accounts, &accounts[0]).is_ok());
        // Nor is anything when there are no groups.
        assert!(distinct_from_account::<Berth<'_>>(&[], &second_purse_again).is_ok());
    }

    #[test]
    fn a_rest_binds_where_it_stands() {
        let (_backing, views) = berths(130, 2);
        let accounts = leaked(views);

        let mut rest = Rest::<Berth<'_>, 2>::new();
        rest.bind_in_place(accounts, &PROGRAM).unwrap();
        assert_eq!(rest.len(), 2);
        assert_eq!(rest[1].purse.address(), accounts[3].address());
        drop(rest);

        // Half a group is found before anything is bound.
        let mut short = Rest::<Berth<'_>, 2>::new();
        assert_eq!(
            short.bind_in_place(&accounts[..3], &PROGRAM),
            Err(ProgramError::NotEnoughAccountKeys)
        );
        assert!(short.is_empty());
        assert!(accounts[0].try_borrow_mut().is_ok());

        // A group that fails leaves the ones before it bound, to be let go
        // of with the `Rest`. Here the second berth's ledger is a purse.
        let (_a, good_ledger) = ledger([134; 32]);
        let (_b, good_purse) = purse([135; 32]);
        let (_c, not_a_ledger) = purse([136; 32]);
        let (_d, other_purse) = purse([137; 32]);
        let mixed = leaked(std::vec![
            good_ledger,
            good_purse,
            not_a_ledger,
            other_purse
        ]);
        let mut partly = Rest::<Berth<'_>, 2>::new();
        assert!(partly.bind_in_place(mixed, &PROGRAM).is_err());
        assert_eq!(partly.len(), 1);
        assert!(mixed[0].try_borrow_mut().is_err());
        drop(partly);
        assert!(mixed[0].try_borrow_mut().is_ok());
    }

    #[test]
    fn in_turn_binds_a_group_when_it_is_taken_and_holds_one_at_a_time() {
        let (_backing, views) = berths(140, 3);
        let accounts = leaked(views);

        let mut turns = InTurn::<Berth<'_>, 3>::bind(accounts, &PROGRAM).unwrap();
        assert_eq!(turns.remaining(), 3);
        // Nothing is held until a group is taken.
        assert!(accounts[0].try_borrow_mut().is_ok());

        let mut taken = 0u64;
        while let Some(mut berth) = turns.next().unwrap() {
            taken += 1;
            berth.ledger.settled = taken.to_le_bytes();
            let at = 2 * (taken as usize - 1);
            assert_eq!(berth.purse.address(), accounts[at + 1].address());
            // This berth's ledger is held, and the one before is let go of.
            assert!(accounts[at].try_borrow_mut().is_err());
            if at > 0 {
                assert!(accounts[at - 2].try_borrow_mut().is_ok());
            }
            assert_eq!(turns.remaining(), 3 - taken as usize);
        }
        assert_eq!(taken, 3);
        // Taken to the end, it has nothing more, however often it is asked.
        assert!(turns.next().unwrap().is_none());
        assert_eq!(
            accounts[4].load::<Ledger>().unwrap().settled,
            3u64.to_le_bytes()
        );

        let mut none = InTurn::<Berth<'_>, 3>::bind(&[], &PROGRAM).unwrap();
        assert_eq!(none.remaining(), 0);
        assert!(none.next().unwrap().is_none());
    }

    #[test]
    fn in_turn_counts_its_groups_before_any_is_taken() {
        let (_backing, views) = berths(150, 3);
        let accounts = leaked(views);

        // Half a group is not a group.
        assert_eq!(
            InTurn::<Berth<'_>, 3>::bind(&accounts[..3], &PROGRAM).err(),
            Some(ProgramError::NotEnoughAccountKeys)
        );
        // One group more than the bound.
        assert_eq!(
            InTurn::<Berth<'_>, 2>::bind(accounts, &PROGRAM).err(),
            Some(crate::ERR_TOO_MANY_ACCOUNTS)
        );
        assert!(InTurn::<Berth<'_>, 3>::bind(accounts, &PROGRAM).is_ok());
    }

    #[test]
    fn in_turn_refuses_a_distinct_account_before_any_group_is_taken() {
        // Three berths, the third paying the first one's purse.
        let (_a, first_ledger) = ledger([160; 32]);
        let (_b, first_purse) = purse([161; 32]);
        let (_c, second_ledger) = ledger([162; 32]);
        let (_d, second_purse) = purse([163; 32]);
        let (_e, third_ledger) = ledger([164; 32]);
        let (_f, first_purse_again) = purse([161; 32]);
        let accounts = leaked(std::vec![
            first_ledger,
            first_purse,
            second_ledger,
            second_purse,
            third_ledger,
            first_purse_again,
        ]);

        assert_eq!(
            InTurn::<Berth<'_>, 3>::bind(accounts, &PROGRAM).err(),
            Some(ProgramError::InvalidArgument)
        );
        // Nothing was bound on the way to finding out.
        assert!(accounts[0].try_borrow_mut().is_ok());
        // Without the third berth there is nothing to refuse.
        assert!(InTurn::<Berth<'_>, 3>::bind(&accounts[..4], &PROGRAM).is_ok());

        // A held account that is not `distinct` may come round again: the
        // first hold is over by then.
        let (_g, ledger_once) = ledger([170; 32]);
        let (_h, purse_one) = purse([171; 32]);
        let (_i, purse_two) = purse([173; 32]);
        let twice = leaked(std::vec![
            ledger_once.clone(),
            purse_one,
            ledger_once,
            purse_two
        ]);
        let mut turns = InTurn::<Berth<'_>, 2>::bind(twice, &PROGRAM).unwrap();
        let mut seen = 0;
        while let Some(berth) = turns.next().unwrap() {
            assert_eq!(berth.ledger.as_account().address(), twice[0].address());
            seen += 1;
        }
        assert_eq!(seen, 2);
        // Taken both at once, the second hold is refused.
        let mut turns = InTurn::<Berth<'_>, 2>::bind(twice, &PROGRAM).unwrap();
        let first = turns.next().unwrap();
        assert!(first.is_some());
        assert_eq!(turns.next().err(), Some(ProgramError::AccountBorrowFailed));
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct BerthKeys {
        ledger: Address,
        purse: Address,
    }

    impl GroupKeys for BerthKeys {
        const COUNT: usize = 2;

        fn metas(&self, out: &mut [Meta]) {
            out[0] = Meta::writable(self.ledger);
            out[1] = Meta::writable(self.purse);
        }
    }

    fn keys(seed: u8) -> BerthKeys {
        BerthKeys {
            ledger: Address::new_from_array([seed; 32]),
            purse: Address::new_from_array([seed + 1; 32]),
        }
    }

    #[test]
    fn rest_keys_hold_up_to_their_bound_and_write_their_metas_in_order() {
        let mut some = RestKeys::<BerthKeys, 3>::new();
        assert!(some.is_empty());
        some.push(keys(1)).unwrap();
        some.push(keys(3)).unwrap();
        assert_eq!(some.len(), 2);
        assert_eq!(some, [keys(1), keys(3)].into());
        assert_eq!(some, RestKeys::from_slice(&[keys(1), keys(3)]).unwrap());
        assert_eq!(RestKeys::<BerthKeys, 3>::default().iter().count(), 0);

        some.push(keys(5)).unwrap();
        assert_eq!(some.push(keys(7)), Err(crate::ERR_TOO_MANY_ACCOUNTS));
        assert_eq!(
            RestKeys::<BerthKeys, 1>::from_slice(&[keys(1), keys(3)]).err(),
            Some(crate::ERR_TOO_MANY_ACCOUNTS)
        );

        let mut out = [Meta::readonly(Address::new_from_array([0; 32])); 7];
        assert_eq!(write_group_metas(some.iter(), &mut out), 6);
        assert_eq!(out[0], Meta::writable(keys(1).ledger));
        assert_eq!(out[3], Meta::writable(keys(3).purse));
        assert_eq!(out[5], Meta::writable(keys(5).purse));
        assert_eq!(out[6], Meta::readonly(Address::new_from_array([0; 32])));

        // Room for two groups takes two.
        let mut short = [Meta::readonly(Address::new_from_array([0; 32])); 5];
        assert_eq!(
            write_group_metas(&[keys(1), keys(3), keys(5)], &mut short),
            4
        );
    }
}
