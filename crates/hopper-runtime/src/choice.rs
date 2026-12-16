//! One account slot that binds as one of several account types.
//!
//! A context field declared [`OneOf<C>`] binds as whichever arm of `C`
//! admits the account in its slot. `C` is an enum of account wrappers with
//! `#[derive(OneOf)]`:
//!
//! ```ignore
//! #[derive(OneOf)]
//! pub enum Authority<'info> {
//!     Wallet(Signer<'info>),
//!     Council(State<'info, Council>),
//! }
//!
//! #[derive(Accounts)]
//! pub struct Approve<'info> {
//!     pub authority: OneOf<Authority<'info>>,
//!     pub order: StateMut<'info, Order>,
//! }
//!
//! match &ctx.accounts.authority {
//!     Authority::Wallet(wallet) => check_key(wallet.address())?,
//!     Authority::Council(council) => check_quorum(council)?,
//! }
//! ```
//!
//! The arms are tried in the order they are written and the first that
//! admits the account binds. An arm is the wrapper a field of that type
//! would be: a [`StateMut`] arm is held for writing until the context is
//! dropped, a [`SystemAccount`] arm is an account the System Program owns.
//! When no arm admits the account, the error is the last arm's.
//!
//! What picks the arm is what the account is: its owner and its layout
//! header, the signer flag for a [`Signer`] arm, the writable flag for a
//! [`StateMut`] arm. A layout's `#[check]` rules are then enforced the way
//! they are on a plain field. An account that is a `Council` and breaks one
//! of `Council`'s rules is refused. It is not passed on to the next arm.
//! A held arm is bound first and its rules read the value it holds, so the
//! account is validated once.
//!
//! The arms need not be layouts of one program, or layouts at all. That is
//! the difference from a discriminator switch: the slot's role varies, not
//! only the bytes behind it.
//!
//! The derive also writes the caller's side, `AuthorityKey`, with the same
//! variants over an address. The context's keys struct asks for one, so an
//! instruction is built knowing which arm it passes and whether that arm
//! signs:
//!
//! ```ignore
//! ApproveKeys {
//!     authority: AuthorityKey::Wallet(wallet),
//!     order,
//! }
//! ```

use crate::account::AccountView;
use crate::account_wrappers::{
    Account, Interface, InterfaceAccount, InterfaceAccountLayout, InterfaceSpec, Program,
    ProgramId, Signer, State, StateMut, SystemAccount, SystemId, UncheckedAccount,
};
use crate::address::Address;
use crate::error::ProgramError;
use crate::foreign::{ExternalAccount, ExternalZeroCopy};
use crate::layout::{FieldRules, LayoutContract};
use crate::ProgramResult;

/// The type of a context field that binds as one arm of `C`.
///
/// It is `C` itself, so a handler matches on the field directly.
/// `#[derive(Accounts)]` reads the name to know the field is a choice.
pub type OneOf<C> = C;

/// An account type that can be one arm of a choice.
///
/// Implemented for the account wrappers. A wrapper of your own can be an
/// arm by implementing it.
pub trait ChoiceArm<'info>: Sized {
    /// Whether binding takes the account's data for writing. A choice with
    /// such an arm has to be declared `#[account(mut)]`, and the arm tests
    /// the writable flag itself, in [`admits`](Self::admits).
    const WRITES: bool;

    /// Whether the account has to sign. An instruction built from the
    /// context's keys marks the account a signer when it passes this arm.
    const SIGNS: bool = false;

    /// Whether every account is admitted. Such an arm has to be the last,
    /// since no arm after it could ever bind.
    const ADMITS_ANY: bool = false;

    /// What the program-wide layout comparison needs from this arm, for an
    /// arm that is one of the program's own layouts.
    #[doc(hidden)]
    const LAYOUT: Option<crate::layout::LayoutFacts> = None;

    /// Whether `account` is one of these. Reads only.
    fn admits(account: &'info AccountView<'info>, program_id: &Address) -> ProgramResult;

    /// Bind the account as this type.
    ///
    /// # Safety
    ///
    /// [`admits`](Self::admits) returned `Ok` for `account` earlier in this
    /// instruction, and nothing has written, resized, closed or reassigned
    /// the account since.
    unsafe fn bind_admitted(account: &'info AccountView<'info>) -> Result<Self, ProgramError>;

    /// The account behind the wrapper.
    fn view(&self) -> &'info AccountView<'info>;

    /// Whether `account` is one of these: `Ok(false)` hands it to the next
    /// arm.
    ///
    /// An account whose data is borrowed for writing cannot be read, so
    /// what it is cannot be told. That is an error here and not a `false`:
    /// the same account in a second slot is refused, as it is between two
    /// plain fields, and never falls through to an arm that asks less.
    #[inline(always)]
    fn is_admitted(
        account: &'info AccountView<'info>,
        program_id: &Address,
    ) -> Result<bool, ProgramError> {
        match Self::admits(account, program_id) {
            Ok(()) => Ok(true),
            Err(ProgramError::AccountBorrowFailed) => Err(ProgramError::AccountBorrowFailed),
            Err(_) => Ok(false),
        }
    }

    /// Check the account and bind it as this type.
    ///
    /// `rules` runs on the bound arm, and its error refuses the account and
    /// lets go of it. `#[derive(OneOf)]` passes the `#[check]` rules of the
    /// arm's layout, which read the value a held arm already holds.
    #[inline(always)]
    fn bind(
        account: &'info AccountView<'info>,
        program_id: &Address,
        rules: impl FnOnce(&Self) -> ProgramResult,
    ) -> Result<Self, ProgramError> {
        Self::admits(account, program_id)?;
        // SAFETY: `admits` returned `Ok` for this account on the line above
        // and nothing has run since.
        let bound = unsafe { Self::bind_admitted(account) }?;
        rules(&bound)?;
        Ok(bound)
    }

    /// Bind the account as this type if it is admitted, and return
    /// `Ok(None)` if it is not, so the next arm can be tried.
    ///
    /// An error is an account that was refused outright: by `rules` after
    /// it was admitted, or because another field already holds it.
    #[inline(always)]
    fn bind_if_admitted(
        account: &'info AccountView<'info>,
        program_id: &Address,
        rules: impl FnOnce(&Self) -> ProgramResult,
    ) -> Result<Option<Self>, ProgramError> {
        if !Self::is_admitted(account, program_id)? {
            return Ok(None);
        }
        // SAFETY: `is_admitted` returned `Ok(true)` for this account just
        // above, which is `admits` returning `Ok`, and nothing has run
        // since.
        let bound = unsafe { Self::bind_admitted(account) }?;
        rules(&bound)?;
        Ok(Some(bound))
    }
}

/// Selector for the `#[check]` rules of an arm's layout in generated code.
///
/// `(&ArmRules::<A>(..)).check_bound(&arm)` resolves to the layout's rules
/// when `A` is [`Account`], [`State`] or [`StateMut`] over a layout that
/// declares some, and to nothing for every other arm. The arm is named by
/// its type and not by how the enum spells it, so a type alias of a wrapper
/// keeps its rules.
#[doc(hidden)]
pub struct ArmRules<A>(pub core::marker::PhantomData<A>);

#[doc(hidden)]
pub trait CheckArmRules {
    type Arm;

    /// The rules of the arm's layout, on a bound arm.
    fn check_bound(&self, bound: &Self::Arm) -> ProgramResult;

    /// The same rules on an account that was admitted and not bound.
    fn check_admitted(&self, account: &AccountView<'_>) -> ProgramResult;
}

impl<'info, T: LayoutContract + crate::Pod + FieldRules> CheckArmRules
    for ArmRules<State<'info, T>>
{
    type Arm = State<'info, T>;

    #[inline(always)]
    fn check_bound(&self, bound: &Self::Arm) -> ProgramResult {
        (**bound).check_rules()
    }

    #[inline(always)]
    fn check_admitted(&self, account: &AccountView<'_>) -> ProgramResult {
        T::check_account(account)
    }
}

impl<'info, T: LayoutContract + crate::Pod + FieldRules> CheckArmRules
    for ArmRules<StateMut<'info, T>>
{
    type Arm = StateMut<'info, T>;

    #[inline(always)]
    fn check_bound(&self, bound: &Self::Arm) -> ProgramResult {
        (**bound).check_rules()
    }

    #[inline(always)]
    fn check_admitted(&self, account: &AccountView<'_>) -> ProgramResult {
        T::check_account(account)
    }
}

impl<'info, T: LayoutContract + crate::Pod + FieldRules> CheckArmRules
    for ArmRules<Account<'info, T>>
{
    type Arm = Account<'info, T>;

    /// An `Account` holds nothing between accesses, so its rules load the
    /// layout the way a plain field's do.
    #[inline(always)]
    fn check_bound(&self, bound: &Self::Arm) -> ProgramResult {
        T::check_account(bound.as_account())
    }

    #[inline(always)]
    fn check_admitted(&self, account: &AccountView<'_>) -> ProgramResult {
        T::check_account(account)
    }
}

#[doc(hidden)]
pub trait NoArmRules {
    type Arm;

    #[inline(always)]
    fn check_bound(&self, _bound: &Self::Arm) -> ProgramResult {
        Ok(())
    }

    #[inline(always)]
    fn check_admitted(&self, _account: &AccountView<'_>) -> ProgramResult {
        Ok(())
    }
}

impl<A> NoArmRules for &ArmRules<A> {
    type Arm = A;
}

/// One variant of a choice as a caller sees it: its name, and whether an
/// account passed as that variant signs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChoiceVariant {
    /// The variant's name, as the enum spells it.
    pub name: &'static str,
    /// Whether an account passed as this variant signs.
    pub signer: bool,
}

impl ChoiceVariant {
    /// The variants a caller has to choose between, for a field that
    /// declares `signer` itself and binds as one of `variants`. They are
    /// `variants` when the answer changes the instruction: the field does
    /// not sign on its own, one variant signs and another does not. Empty
    /// otherwise, and then the address alone says everything.
    pub const fn asked(
        signer: bool,
        variants: &'static [ChoiceVariant],
    ) -> &'static [ChoiceVariant] {
        if signer {
            return &[];
        }
        let mut signs = false;
        let mut does_not = false;
        let mut i = 0;
        while i < variants.len() {
            if variants[i].signer {
                signs = true;
            } else {
                does_not = true;
            }
            i += 1;
        }
        if signs && does_not {
            variants
        } else {
            &[]
        }
    }

    /// Whether an account signs whichever variant it is passed as: there
    /// are variants, and every one signs. The row of such a field says
    /// `signer`, so nothing is left to ask.
    pub const fn every_one_signs(variants: &[ChoiceVariant]) -> bool {
        if variants.is_empty() {
            return false;
        }
        let mut i = 0;
        while i < variants.len() {
            if !variants[i].signer {
                return false;
            }
            i += 1;
        }
        true
    }
}

/// An enum of account types one slot may bind as. `#[derive(OneOf)]`
/// implements it.
pub trait AccountChoice<'info>: Sized {
    /// Whether any arm takes the account's data for writing.
    const WRITES: bool;

    /// The variants in the order they are tried, as a program's manifest
    /// publishes them. A client asks its caller which one it passes when
    /// that changes the instruction. Empty for a choice written by hand
    /// that does not say.
    const VARIANTS: &'static [ChoiceVariant] = &[];

    /// The layout of each arm that is one of the program's own, for the
    /// program-wide layout comparison. Empty for a choice written by hand.
    #[doc(hidden)]
    const LAYOUTS: &'static [Option<crate::layout::LayoutFacts>] = &[];

    /// Whether every arm does. Each such arm tests the writable flag
    /// itself, so a field whose arms all write makes no test of its own.
    const EVERY_ARM_WRITES: bool = false;

    /// Whether some arm admits `account` and the rules of that arm's
    /// layout hold. Reads only. This is what a context's `validate()` runs
    /// for the field.
    fn admit(account: &'info AccountView<'info>, program_id: &Address) -> ProgramResult;

    /// Bind `account` as the first arm that admits it.
    ///
    /// A writing arm also needs the account writable, which the arm checks
    /// itself, so this is safe to call on any account: a remaining account,
    /// say, that a handler wants to read as one of several types.
    fn choose(
        account: &'info AccountView<'info>,
        program_id: &Address,
    ) -> Result<Self, ProgramError>;

    /// The account that was bound, whichever arm bound it.
    fn account(&self) -> &'info AccountView<'info>;

    /// The address of the account that was bound.
    #[inline(always)]
    fn address(&self) -> &'info Address {
        self.account().address()
    }
}

/// [`AccountChoice::choose`] for a context field, which says whether it was
/// declared `#[account(mut)]`.
///
/// A context's write set, its generated clients and its alias checks are
/// all written from the field's declaration, before the arms are known. So
/// a choice with a writing arm on a field that is not `mut` stops the build
/// here, with the reason.
#[inline(always)]
pub fn choose_for_field<'info, C: AccountChoice<'info>, const MUT: bool>(
    account: &'info AccountView<'info>,
    program_id: &Address,
) -> Result<C, ProgramError> {
    const {
        assert!(
            !C::WRITES || MUT,
            "an arm of this `OneOf` field takes the account for writing (a `StateMut` arm): \
             declare the field `#[account(mut)]`"
        )
    };
    C::choose(account, program_id)
}

/// The signer and writable flags a choice field declares, tested before
/// its arms are tried.
///
/// An arm that writes tests "writable and unborrowed" in one compare of its
/// own. When every arm does, a test here would read the same flag a second
/// time, so the field leaves it to the arm.
#[inline(always)]
pub fn check_choice_flags<'c, C: AccountChoice<'c>, const SIGNER: bool, const MUT: bool>(
    account: &AccountView<'_>,
) -> ProgramResult {
    let writable = MUT && !C::EVERY_ARM_WRITES;
    if SIGNER || writable {
        account.expect_signer_writable(SIGNER, writable)?;
    }
    Ok(())
}

/// The caller's side of a choice: which arm an instruction passes and the
/// address it passes for it. `#[derive(OneOf)]` writes the type, named
/// after the enum with `Key` appended, and implements this for it.
pub trait ChoiceKey {
    /// The address passed.
    fn address(&self) -> &Address;

    /// Whether the arm passed has to sign.
    fn signs(&self) -> bool;
}

/// What an instruction asks of the account passed for a choice field.
/// `signer` and `writable` are what the field declares. An arm that signs
/// adds the signer flag.
#[inline(always)]
pub fn choice_meta<K: ChoiceKey>(key: &K, signer: bool, writable: bool) -> crate::ix::Meta {
    crate::ix::Meta::new(*key.address(), signer || key.signs(), writable)
}

impl<'info> ChoiceArm<'info> for Signer<'info> {
    const WRITES: bool = false;
    const SIGNS: bool = true;

    #[inline(always)]
    fn admits(account: &'info AccountView<'info>, _program_id: &Address) -> ProgramResult {
        account.check_signer().map(|_| ())
    }

    /// The flag itself. A miss builds no error to throw away.
    #[inline(always)]
    fn is_admitted(
        account: &'info AccountView<'info>,
        _program_id: &Address,
    ) -> Result<bool, ProgramError> {
        Ok(account.is_signer())
    }

    #[inline(always)]
    unsafe fn bind_admitted(account: &'info AccountView<'info>) -> Result<Self, ProgramError> {
        // SAFETY: by this function's contract `admits` found the signer
        // flag set, and a flag does not change during an instruction.
        Ok(unsafe { Signer::new_unchecked(account) })
    }

    #[inline(always)]
    fn view(&self) -> &'info AccountView<'info> {
        self.as_account()
    }
}

impl<'info> ChoiceArm<'info> for SystemAccount<'info> {
    const WRITES: bool = false;

    #[inline(always)]
    fn admits(account: &'info AccountView<'info>, _program_id: &Address) -> ProgramResult {
        account.check_owned_by(&SystemId::ID).map(|_| ())
    }

    /// The owner compare itself. A miss builds no error to throw away.
    #[inline(always)]
    fn is_admitted(
        account: &'info AccountView<'info>,
        _program_id: &Address,
    ) -> Result<bool, ProgramError> {
        Ok(account.owned_by(&SystemId::ID))
    }

    #[inline(always)]
    unsafe fn bind_admitted(account: &'info AccountView<'info>) -> Result<Self, ProgramError> {
        // SAFETY: by this function's contract `admits` found the System
        // Program as owner and the account has not been reassigned since.
        Ok(unsafe { SystemAccount::new_unchecked(account) })
    }

    #[inline(always)]
    fn view(&self) -> &'info AccountView<'info> {
        self.as_account()
    }
}

impl<'info> ChoiceArm<'info> for UncheckedAccount<'info> {
    const WRITES: bool = false;
    const ADMITS_ANY: bool = true;

    #[inline(always)]
    fn admits(_account: &'info AccountView<'info>, _program_id: &Address) -> ProgramResult {
        Ok(())
    }

    #[inline(always)]
    fn is_admitted(
        _account: &'info AccountView<'info>,
        _program_id: &Address,
    ) -> Result<bool, ProgramError> {
        Ok(true)
    }

    #[inline(always)]
    unsafe fn bind_admitted(account: &'info AccountView<'info>) -> Result<Self, ProgramError> {
        // SAFETY: this wrapper promises no role, owner or layout, so there
        // is nothing for the account to have kept.
        Ok(unsafe { UncheckedAccount::new_unchecked(account) })
    }

    #[inline(always)]
    fn view(&self) -> &'info AccountView<'info> {
        self.as_account()
    }
}

impl<'info, T: LayoutContract + crate::Pod> ChoiceArm<'info> for Account<'info, T> {
    const WRITES: bool = false;
    const LAYOUT: Option<crate::layout::LayoutFacts> = Some(crate::layout::layout_facts::<T>(""));

    #[inline(always)]
    fn admits(account: &'info AccountView<'info>, program_id: &Address) -> ProgramResult {
        account.check_owned_by(program_id)?;
        account.check_loadable::<T>()
    }

    #[inline(always)]
    unsafe fn bind_admitted(account: &'info AccountView<'info>) -> Result<Self, ProgramError> {
        // SAFETY: by this function's contract `admits` checked the owner
        // and the layout and the account is unchanged. Every later access
        // through the wrapper checks the layout again.
        Ok(unsafe { Account::new_unchecked(account) })
    }

    #[inline(always)]
    fn view(&self) -> &'info AccountView<'info> {
        self.as_account()
    }
}

impl<'info, T: LayoutContract + crate::Pod> ChoiceArm<'info> for State<'info, T> {
    const WRITES: bool = false;
    const LAYOUT: Option<crate::layout::LayoutFacts> = Some(crate::layout::layout_facts::<T>(""));

    #[inline(always)]
    fn admits(account: &'info AccountView<'info>, program_id: &Address) -> ProgramResult {
        account.check_owned_by(program_id)?;
        account.check_loadable::<T>()
    }

    #[inline(always)]
    unsafe fn bind_admitted(account: &'info AccountView<'info>) -> Result<Self, ProgramError> {
        // SAFETY: by this function's contract `admits` ran
        // `check_loadable::<T>` for this account and nothing has written,
        // resized, closed or reassigned it since, which is the contract of
        // `hold_validated`.
        unsafe { State::hold_validated(account) }
    }

    #[inline(always)]
    fn view(&self) -> &'info AccountView<'info> {
        self.as_account()
    }
}

impl<'info, T: LayoutContract + crate::Pod> ChoiceArm<'info> for StateMut<'info, T> {
    const WRITES: bool = true;
    const LAYOUT: Option<crate::layout::LayoutFacts> = Some(crate::layout::layout_facts::<T>(""));

    /// The checks a `StateMut` field makes, in its order. The account is
    /// about to be held for writing, so writable and unborrowed are one
    /// test, and an account something else borrows is refused before its
    /// owner is looked at.
    #[inline(always)]
    fn admits(account: &'info AccountView<'info>, program_id: &Address) -> ProgramResult {
        account.check_writable_unborrowed()?;
        account.check_owned_by(program_id)?;
        // SAFETY: `check_writable_unborrowed` found no borrow of this
        // account's data two lines up, and only an owner compare has run
        // since.
        unsafe { account.check_loadable_unborrowed::<T>() }
    }

    #[inline(always)]
    unsafe fn bind_admitted(account: &'info AccountView<'info>) -> Result<Self, ProgramError> {
        // SAFETY: by this function's contract `admits` ran
        // `check_loadable::<T>` for this account and nothing has written,
        // resized, closed or reassigned it since, which is the contract of
        // `hold_validated`. The hold itself refuses an account that is
        // already borrowed.
        unsafe { StateMut::hold_validated(account) }
    }

    #[inline(always)]
    fn view(&self) -> &'info AccountView<'info> {
        self.as_account()
    }
}

impl<'info, T: InterfaceAccountLayout> ChoiceArm<'info> for InterfaceAccount<'info, T> {
    const WRITES: bool = false;

    #[inline(always)]
    fn admits(account: &'info AccountView<'info>, _program_id: &Address) -> ProgramResult {
        InterfaceAccount::<T>::try_new(account).map(|_| ())
    }

    #[inline(always)]
    unsafe fn bind_admitted(account: &'info AccountView<'info>) -> Result<Self, ProgramError> {
        // SAFETY: by this function's contract `admits` ran `try_new`, which
        // checks the owner against the interface and the layout, and the
        // account is unchanged. Every load through the wrapper checks again.
        Ok(unsafe { InterfaceAccount::new_unchecked(account) })
    }

    #[inline(always)]
    fn view(&self) -> &'info AccountView<'info> {
        self.as_account()
    }
}

impl<'info, T: ExternalZeroCopy + ?Sized> ChoiceArm<'info> for ExternalAccount<'info, T> {
    const WRITES: bool = false;

    #[inline(always)]
    fn admits(account: &'info AccountView<'info>, _program_id: &Address) -> ProgramResult {
        ExternalAccount::<T>::try_new(account).map(|_| ())
    }

    #[inline(always)]
    unsafe fn bind_admitted(account: &'info AccountView<'info>) -> Result<Self, ProgramError> {
        // SAFETY: by this function's contract `admits` ran `try_new`, the
        // adapter's own validation, and the account is unchanged.
        Ok(unsafe { ExternalAccount::new_unchecked(account) })
    }

    #[inline(always)]
    fn view(&self) -> &'info AccountView<'info> {
        self.as_account()
    }
}

impl<'info, P: ProgramId> ChoiceArm<'info> for Program<'info, P> {
    const WRITES: bool = false;

    #[inline(always)]
    fn admits(account: &'info AccountView<'info>, _program_id: &Address) -> ProgramResult {
        Program::<P>::try_new(account).map(|_| ())
    }

    #[inline(always)]
    unsafe fn bind_admitted(account: &'info AccountView<'info>) -> Result<Self, ProgramError> {
        // SAFETY: by this function's contract `admits` ran `try_new`, which
        // compares the address with `P::ID` and requires the executable
        // flag. Neither changes during an instruction.
        Ok(unsafe { Program::new_unchecked(account) })
    }

    #[inline(always)]
    fn view(&self) -> &'info AccountView<'info> {
        self.as_account()
    }
}

impl<'info, I: InterfaceSpec> ChoiceArm<'info> for Interface<'info, I> {
    const WRITES: bool = false;

    #[inline(always)]
    fn admits(account: &'info AccountView<'info>, _program_id: &Address) -> ProgramResult {
        Interface::<I>::try_new(account).map(|_| ())
    }

    #[inline(always)]
    unsafe fn bind_admitted(account: &'info AccountView<'info>) -> Result<Self, ProgramError> {
        // SAFETY: by this function's contract `admits` ran `try_new`, which
        // requires the address to be one of the interface's programs and
        // the executable flag. Neither changes during an instruction.
        Ok(unsafe { Interface::new_unchecked(account) })
    }

    #[inline(always)]
    fn view(&self) -> &'info AccountView<'info> {
        self.as_account()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::HopperHeader;

    use hopper_native::{
        AccountView as NativeAccountView, Address as NativeAddress, RuntimeAccount, NOT_BORROWED,
    };

    const PROGRAM: Address = Address::new_from_array([0xA1; 32]);
    const OTHER_PROGRAM: Address = Address::new_from_array([0xCC; 32]);

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    struct Berth {
        nights: [u8; 8],
    }

    // SAFETY: one byte array, no padding, every bit pattern valid.
    unsafe impl crate::Zeroable for Berth {}
    // SAFETY: as above.
    unsafe impl crate::Pod for Berth {}

    impl crate::field_map::FieldMap for Berth {
        const FIELDS: &'static [crate::field_map::FieldInfo] = &[crate::field_map::FieldInfo::new(
            "nights",
            HopperHeader::SIZE,
            8,
        )];
    }

    impl LayoutContract for Berth {
        const DISC: u8 = 61;
        const VERSION: u8 = 1;
        const LAYOUT_ID: [u8; 8] = [0x61; 8];
        const SIZE: usize = HopperHeader::SIZE + core::mem::size_of::<Self>();
    }

    /// A stay of more than thirty nights is against the harbor's rules.
    const LONGEST_STAY: u64 = 30;
    const STAYED_TOO_LONG: ProgramError = ProgramError::Custom(30);

    impl FieldRules for Berth {
        fn check_rules(&self) -> ProgramResult {
            if u64::from_le_bytes(self.nights) > LONGEST_STAY {
                return Err(STAYED_TOO_LONG);
            }
            Ok(())
        }

        fn check_account(account: &AccountView<'_>) -> ProgramResult {
            account.load::<Self>()?.check_rules()
        }
    }

    struct Harbors;
    impl InterfaceSpec for Harbors {
        const IDS: &'static [Address] = &[PROGRAM, OTHER_PROGRAM];
    }

    impl InterfaceAccountLayout for Berth {
        type Interface = Harbors;
    }

    struct Harbor;
    impl ProgramId for Harbor {
        const ID: Address = PROGRAM;
    }

    struct Flags {
        signer: bool,
        writable: bool,
        executable: bool,
    }

    const PLAIN: Flags = Flags {
        signer: false,
        writable: false,
        executable: false,
    };

    /// An account at `address`. Two accounts a test holds at once need two
    /// addresses: the host borrow registry tells accounts apart by address.
    fn account(
        address: [u8; 32],
        data_len: usize,
        owner: Address,
        flags: Flags,
    ) -> (std::vec::Vec<u64>, AccountView<'static>) {
        let mut backing = std::vec![0u64; (RuntimeAccount::SIZE + data_len).div_ceil(8)];
        let raw = backing.as_mut_ptr() as *mut RuntimeAccount;
        // SAFETY: the test owns `backing`, which has room for one header
        // and `data_len` bytes, and keeps it alive next to the view.
        unsafe {
            raw.write(RuntimeAccount {
                borrow_state: NOT_BORROWED,
                is_signer: flags.signer as u8,
                is_writable: flags.writable as u8,
                executable: flags.executable as u8,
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

    /// A `Berth` this program owns, writable.
    fn berth(address: [u8; 32], writable: bool) -> (std::vec::Vec<u64>, AccountView<'static>) {
        let (backing, view) = account(
            address,
            Berth::SIZE,
            PROGRAM,
            Flags {
                writable: true,
                ..PLAIN
            },
        );
        crate::layout::init_header::<Berth>(&mut view.try_borrow_mut().unwrap()).unwrap();
        if writable {
            return (backing, view);
        }
        // Same bytes behind a read-only flag.
        let (mut readonly, view) = account(address, Berth::SIZE, PROGRAM, PLAIN);
        let header = RuntimeAccount::SIZE.div_ceil(8);
        readonly[header..].copy_from_slice(&backing[header..]);
        (readonly, view)
    }

    fn no_rules<A>(_: &A) -> ProgramResult {
        Ok(())
    }

    #[test]
    fn each_wrapper_admits_what_a_field_of_its_type_would() {
        let (_a, wallet) = account(
            [1; 32],
            0,
            SystemId::ID,
            Flags {
                signer: true,
                ..PLAIN
            },
        );
        let (_b, quiet) = account([2; 32], 0, SystemId::ID, PLAIN);
        let (_c, held) = berth([3; 32], true);
        let (_d, foreign) = account([4; 32], Berth::SIZE, OTHER_PROGRAM, PLAIN);
        let (_e, program) = account(
            *PROGRAM.as_array(),
            0,
            OTHER_PROGRAM,
            Flags {
                executable: true,
                ..PLAIN
            },
        );

        assert!(<Signer as ChoiceArm>::admits(&wallet, &PROGRAM).is_ok());
        assert_eq!(
            <Signer as ChoiceArm>::admits(&quiet, &PROGRAM),
            Err(ProgramError::MissingRequiredSignature)
        );

        assert!(<SystemAccount as ChoiceArm>::admits(&quiet, &PROGRAM).is_ok());
        assert!(<SystemAccount as ChoiceArm>::admits(&held, &PROGRAM).is_err());

        // Owner first, then the layout header.
        assert!(<Account<Berth> as ChoiceArm>::admits(&held, &PROGRAM).is_ok());
        assert!(<State<Berth> as ChoiceArm>::admits(&held, &PROGRAM).is_ok());
        assert!(<StateMut<Berth> as ChoiceArm>::admits(&held, &PROGRAM).is_ok());
        assert!(<State<Berth> as ChoiceArm>::admits(&foreign, &PROGRAM).is_err());
        assert!(<State<Berth> as ChoiceArm>::admits(&quiet, &PROGRAM).is_err());

        // An interface account is checked against the interface's owners,
        // whatever program is running.
        assert!(<InterfaceAccount<Berth> as ChoiceArm>::admits(&held, &OTHER_PROGRAM).is_ok());
        assert!(<InterfaceAccount<Berth> as ChoiceArm>::admits(&quiet, &PROGRAM).is_err());

        assert!(<Program<Harbor> as ChoiceArm>::admits(&program, &PROGRAM).is_ok());
        assert!(<Program<Harbor> as ChoiceArm>::admits(&held, &PROGRAM).is_err());
        assert!(<Interface<Harbors> as ChoiceArm>::admits(&program, &PROGRAM).is_ok());
        assert!(<Interface<Harbors> as ChoiceArm>::admits(&wallet, &PROGRAM).is_err());

        // The one wrapper that admits everything says so.
        const {
            assert!(<UncheckedAccount as ChoiceArm>::ADMITS_ANY);
            assert!(!<Signer as ChoiceArm>::ADMITS_ANY);
            assert!(<Signer as ChoiceArm>::SIGNS);
            assert!(!<State<Berth> as ChoiceArm>::SIGNS);
            assert!(<StateMut<Berth> as ChoiceArm>::WRITES);
            assert!(!<State<Berth> as ChoiceArm>::WRITES);
            assert!(!<Account<Berth> as ChoiceArm>::WRITES);
        }
        assert!(<UncheckedAccount as ChoiceArm>::admits(&foreign, &PROGRAM).is_ok());
    }

    #[test]
    fn bind_checks_then_binds_and_view_gives_the_account_back() {
        let (_a, wallet) = account(
            [1; 32],
            0,
            SystemId::ID,
            Flags {
                signer: true,
                ..PLAIN
            },
        );
        let (_b, held) = berth([3; 32], true);
        let (_c, program) = account(
            *PROGRAM.as_array(),
            0,
            OTHER_PROGRAM,
            Flags {
                executable: true,
                ..PLAIN
            },
        );

        let signer = <Signer as ChoiceArm>::bind(&wallet, &PROGRAM, no_rules).unwrap();
        assert_eq!(signer.view().address(), wallet.address());
        let system = <SystemAccount as ChoiceArm>::bind(&wallet, &PROGRAM, no_rules).unwrap();
        assert_eq!(system.view().address(), wallet.address());
        let any = <UncheckedAccount as ChoiceArm>::bind(&held, &PROGRAM, no_rules).unwrap();
        assert_eq!(any.view().address(), held.address());
        let on_demand = <Account<Berth> as ChoiceArm>::bind(&held, &PROGRAM, no_rules).unwrap();
        assert_eq!(on_demand.view().address(), held.address());
        let interface =
            <InterfaceAccount<Berth> as ChoiceArm>::bind(&held, &PROGRAM, no_rules).unwrap();
        assert_eq!(interface.view().address(), held.address());
        let harbor = <Program<Harbor> as ChoiceArm>::bind(&program, &PROGRAM, no_rules).unwrap();
        assert_eq!(harbor.view().address(), program.address());
        let harbors =
            <Interface<Harbors> as ChoiceArm>::bind(&program, &PROGRAM, no_rules).unwrap();
        assert_eq!(harbors.view().address(), program.address());

        // A refusal is the wrapper's own error and binds nothing.
        assert_eq!(
            <Signer as ChoiceArm>::bind(&held, &PROGRAM, no_rules).err(),
            Some(ProgramError::MissingRequiredSignature)
        );
    }

    #[test]
    fn a_held_arm_takes_the_borrow_a_field_of_its_type_takes() {
        let (_a, held) = berth([3; 32], true);

        {
            let mut writing = <StateMut<Berth> as ChoiceArm>::bind(&held, &PROGRAM, no_rules)
                .expect("a writable berth of this program");
            writing.nights = 7u64.to_le_bytes();
            assert_eq!(writing.view().address(), held.address());
            // Held for writing: nothing else borrows it.
            assert_eq!(
                held.try_borrow().err(),
                Some(ProgramError::AccountBorrowFailed)
            );
            // A second choice over the same account cannot read it, and
            // that is an error. It is not a miss that hands the account to
            // the next arm.
            assert_eq!(
                <State<Berth> as ChoiceArm>::is_admitted(&held, &PROGRAM),
                Err(ProgramError::AccountBorrowFailed)
            );
            assert_eq!(
                <State<Berth> as ChoiceArm>::bind_if_admitted(&held, &PROGRAM, no_rules).err(),
                Some(ProgramError::AccountBorrowFailed)
            );
            assert_eq!(
                Slip::admit(&held, &PROGRAM),
                Err(ProgramError::AccountBorrowFailed)
            );
            // An arm that reads no data is not in the way of anything.
            assert_eq!(
                <SystemAccount as ChoiceArm>::is_admitted(&held, &PROGRAM),
                Ok(false)
            );
        }

        // Released with the value, and what it wrote is there.
        let reading = <State<Berth> as ChoiceArm>::bind(&held, &PROGRAM, no_rules).unwrap();
        assert_eq!(reading.nights, 7u64.to_le_bytes());
        // Held for reading: another reader is fine, a writer is not.
        assert!(held.try_borrow().is_ok());
        assert_eq!(
            held.try_borrow_mut().err(),
            Some(ProgramError::AccountBorrowFailed)
        );
    }

    #[test]
    fn a_writing_arm_does_not_admit_a_read_only_account() {
        let (_a, readonly) = berth([5; 32], false);
        assert!(<StateMut<Berth> as ChoiceArm>::admits(&readonly, &PROGRAM).is_err());
        // The same account is a fine `State`.
        assert!(<State<Berth> as ChoiceArm>::admits(&readonly, &PROGRAM).is_ok());
        assert!(
            <StateMut<Berth> as ChoiceArm>::bind_if_admitted(&readonly, &PROGRAM, no_rules)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn bind_if_admitted_tells_a_miss_from_a_refusal() {
        let (_a, held) = berth([3; 32], true);
        let (_b, quiet) = account([2; 32], 0, SystemId::ID, PLAIN);

        // Not one of these: the next arm gets its turn, and the rules are
        // not asked.
        let mut asked = false;
        let miss = <State<Berth> as ChoiceArm>::bind_if_admitted(&quiet, &PROGRAM, |_| {
            asked = true;
            Ok(())
        })
        .unwrap();
        assert!(miss.is_none());
        assert!(!asked);

        // One of these, and its rules refuse it: an error, not a miss.
        let refused = <State<Berth> as ChoiceArm>::bind_if_admitted(&held, &PROGRAM, |_| {
            Err(ProgramError::Custom(77))
        });
        assert_eq!(refused.err(), Some(ProgramError::Custom(77)));
        // Nothing was held on the way out.
        assert!(held.try_borrow_mut().is_ok());

        // The same through `bind`, which the last arm uses.
        let refused =
            <State<Berth> as ChoiceArm>::bind(&held, &PROGRAM, |_| Err(ProgramError::Custom(78)));
        assert_eq!(refused.err(), Some(ProgramError::Custom(78)));

        let bound = <State<Berth> as ChoiceArm>::bind_if_admitted(&held, &PROGRAM, no_rules)
            .unwrap()
            .expect("admitted");
        assert_eq!(bound.view().address(), held.address());
    }

    #[test]
    fn bind_admitted_binds_an_account_that_was_just_admitted() {
        let (_a, wallet) = account(
            [1; 32],
            0,
            SystemId::ID,
            Flags {
                signer: true,
                ..PLAIN
            },
        );
        <Signer as ChoiceArm>::admits(&wallet, &PROGRAM).unwrap();
        // SAFETY: `admits` returned `Ok` for this account on the line
        // above and nothing has run since.
        let signer = unsafe { <Signer as ChoiceArm>::bind_admitted(&wallet) }.unwrap();
        assert_eq!(signer.view().address(), wallet.address());
    }

    /// A key type as `#[derive(OneOf)]` writes one.
    #[derive(Clone, Copy)]
    enum ApproverKey {
        Wallet(Address),
        Board(Address),
    }

    impl ChoiceKey for ApproverKey {
        fn address(&self) -> &Address {
            match self {
                Self::Wallet(address) | Self::Board(address) => address,
            }
        }

        fn signs(&self) -> bool {
            match self {
                Self::Wallet(_) => <Signer<'static> as ChoiceArm<'static>>::SIGNS,
                Self::Board(_) => <State<'static, Berth> as ChoiceArm<'static>>::SIGNS,
            }
        }
    }

    #[test]
    fn a_variant_that_signs_adds_the_signer_flag_to_what_the_field_declares() {
        let wallet = ApproverKey::Wallet(PROGRAM);
        let board = ApproverKey::Board(OTHER_PROGRAM);
        assert_eq!(
            choice_meta(&wallet, false, false),
            crate::ix::Meta::new(PROGRAM, true, false)
        );
        assert_eq!(
            choice_meta(&board, false, true),
            crate::ix::Meta::new(OTHER_PROGRAM, false, true)
        );
        // A field declared `signer` asks it of every variant.
        assert_eq!(
            choice_meta(&board, true, false),
            crate::ix::Meta::new(OTHER_PROGRAM, true, false)
        );
    }

    /// A choice written by hand the way the derive writes one, to hold the
    /// field helper to its rule.
    enum Slip<'info> {
        Moored(StateMut<'info, Berth>),
        Vacant(SystemAccount<'info>),
    }

    impl<'info> AccountChoice<'info> for Slip<'info> {
        const WRITES: bool = <StateMut<'info, Berth> as ChoiceArm<'info>>::WRITES
            || <SystemAccount<'info> as ChoiceArm<'info>>::WRITES;

        fn admit(account: &'info AccountView<'info>, program_id: &Address) -> ProgramResult {
            if <StateMut<'info, Berth> as ChoiceArm<'info>>::is_admitted(account, program_id)? {
                return Ok(());
            }
            <SystemAccount<'info> as ChoiceArm<'info>>::admits(account, program_id)
        }

        fn choose(
            account: &'info AccountView<'info>,
            program_id: &Address,
        ) -> Result<Self, ProgramError> {
            if let Some(bound) = <StateMut<'info, Berth> as ChoiceArm<'info>>::bind_if_admitted(
                account, program_id, no_rules,
            )? {
                return Ok(Self::Moored(bound));
            }
            Ok(Self::Vacant(
                <SystemAccount<'info> as ChoiceArm<'info>>::bind(account, program_id, no_rules)?,
            ))
        }

        fn account(&self) -> &'info AccountView<'info> {
            match self {
                Self::Moored(bound) => bound.view(),
                Self::Vacant(bound) => bound.view(),
            }
        }
    }

    #[test]
    fn a_field_binds_the_first_variant_that_admits_and_reports_the_last() {
        let (_a, held) = berth([3; 32], true);
        let (_b, quiet) = account([2; 32], 0, SystemId::ID, PLAIN);
        let (_c, foreign) = account([4; 32], Berth::SIZE, OTHER_PROGRAM, PLAIN);

        assert!(Slip::admit(&held, &PROGRAM).is_ok());
        assert!(Slip::admit(&quiet, &PROGRAM).is_ok());
        assert!(Slip::admit(&foreign, &PROGRAM).is_err());

        {
            let moored = choose_for_field::<Slip<'_>, true>(&held, &PROGRAM).unwrap();
            assert!(matches!(moored, Slip::Moored(_)));
            assert_eq!(moored.address(), held.address());
            assert_eq!(moored.account().address(), held.address());
        }
        let vacant = choose_for_field::<Slip<'_>, true>(&quiet, &PROGRAM).unwrap();
        assert!(matches!(vacant, Slip::Vacant(_)));
        // No variant: the error is the last one's, the System owner check.
        assert_eq!(
            choose_for_field::<Slip<'_>, true>(&foreign, &PROGRAM).err(),
            <SystemAccount as ChoiceArm>::admits(&foreign, &PROGRAM).err()
        );
    }

    /// Ask an arm type for its rules the way generated code does: through
    /// a reference to the probe, so an arm without rules resolves to
    /// nothing.
    macro_rules! arm_rules {
        ($arm:ty, $check:ident($subject:expr)) => {{
            let rules = &ArmRules::<$arm>(core::marker::PhantomData);
            rules.$check($subject)
        }};
    }

    /// A wrapper behind a type alias is the same arm.
    type Moored<'info> = StateMut<'info, Berth>;

    #[test]
    fn the_rules_of_an_arm_are_its_layouts_and_a_held_arm_checks_what_it_holds() {
        let (_a, held) = berth([3; 32], true);
        let (_b, wallet) = account(
            [1; 32],
            0,
            SystemId::ID,
            Flags {
                signer: true,
                ..PLAIN
            },
        );

        // Within the rule: every form of the probe passes it.
        {
            let moored = <StateMut<Berth> as ChoiceArm>::bind(&held, &PROGRAM, |bound| {
                arm_rules!(StateMut<'_, Berth>, check_bound(bound))
            })
            .unwrap();
            assert_eq!(moored.nights, [0; 8]);
        }
        assert!(arm_rules!(State<'_, Berth>, check_admitted(&held)).is_ok());

        // Forty-five nights break it.
        {
            let mut writing =
                <StateMut<Berth> as ChoiceArm>::bind(&held, &PROGRAM, no_rules).unwrap();
            writing.nights = 45u64.to_le_bytes();
        }

        // On an account that was admitted and not bound.
        assert_eq!(
            arm_rules!(State<'_, Berth>, check_admitted(&held)),
            Err(STAYED_TOO_LONG)
        );
        assert_eq!(
            arm_rules!(Account<'_, Berth>, check_admitted(&held)),
            Err(STAYED_TOO_LONG)
        );
        // An alias of a wrapper is the wrapper, and keeps its rules.
        assert_eq!(
            arm_rules!(Moored<'_>, check_admitted(&held)),
            Err(STAYED_TOO_LONG)
        );

        // On the bound arm. A held arm is refused by what it holds, and the
        // hold is let go on the way out.
        let refused = <State<Berth> as ChoiceArm>::bind(&held, &PROGRAM, |bound| {
            arm_rules!(State<'_, Berth>, check_bound(bound))
        });
        assert_eq!(refused.err(), Some(STAYED_TOO_LONG));
        let refused = <Moored<'_> as ChoiceArm>::bind_if_admitted(&held, &PROGRAM, |bound| {
            arm_rules!(Moored<'_>, check_bound(bound))
        });
        assert_eq!(refused.err(), Some(STAYED_TOO_LONG));
        assert!(held.try_borrow_mut().is_ok());
        // An `Account` holds nothing, so its rules load the layout.
        let refused = <Account<Berth> as ChoiceArm>::bind(&held, &PROGRAM, |bound| {
            arm_rules!(Account<'_, Berth>, check_bound(bound))
        });
        assert_eq!(refused.err(), Some(STAYED_TOO_LONG));

        // An arm with no layout has no rules to break.
        let signer = <Signer as ChoiceArm>::bind(&wallet, &PROGRAM, |bound| {
            arm_rules!(Signer<'_>, check_bound(bound))
        })
        .unwrap();
        assert_eq!(signer.view().address(), wallet.address());
        assert!(arm_rules!(SystemAccount<'_>, check_admitted(&held)).is_ok());
        assert!(arm_rules!(UncheckedAccount<'_>, check_admitted(&held)).is_ok());
    }

    /// A choice whose every arm writes.
    struct Refit<'info>(StateMut<'info, Berth>);

    impl<'info> AccountChoice<'info> for Refit<'info> {
        const WRITES: bool = true;
        const EVERY_ARM_WRITES: bool = true;

        fn admit(account: &'info AccountView<'info>, program_id: &Address) -> ProgramResult {
            <StateMut<'info, Berth> as ChoiceArm<'info>>::admits(account, program_id)
        }

        fn choose(
            account: &'info AccountView<'info>,
            program_id: &Address,
        ) -> Result<Self, ProgramError> {
            <StateMut<'info, Berth> as ChoiceArm<'info>>::bind(account, program_id, no_rules)
                .map(Self)
        }

        fn account(&self) -> &'info AccountView<'info> {
            self.0.view()
        }
    }

    #[test]
    fn a_field_tests_the_writable_flag_unless_every_arm_does() {
        let (_a, readonly) = berth([5; 32], false);

        // A slip may be vacant, and a vacant arm tests no flag. So the
        // field does.
        assert_eq!(
            check_choice_flags::<Slip<'_>, false, true>(&readonly),
            Err(ProgramError::Immutable)
        );
        assert!(check_choice_flags::<Slip<'_>, false, false>(&readonly).is_ok());

        // Every arm of a refit writes and tests the flag itself, so the
        // field leaves it to the arm, which refuses the account.
        assert!(check_choice_flags::<Refit<'_>, false, true>(&readonly).is_ok());
        assert_eq!(
            Refit::choose(&readonly, &PROGRAM).err(),
            Some(ProgramError::Immutable)
        );
        assert_eq!(
            Refit::admit(&readonly, &PROGRAM),
            Err(ProgramError::Immutable)
        );
        // The signer flag is the field's to test either way.
        assert_eq!(
            check_choice_flags::<Refit<'_>, true, true>(&readonly),
            Err(ProgramError::MissingRequiredSignature)
        );

        let (_b, writable) = berth([6; 32], true);
        let refit = choose_for_field::<Refit<'_>, true>(&writable, &PROGRAM).unwrap();
        assert_eq!(refit.account().address(), writable.address());
    }

    #[test]
    fn a_caller_is_asked_only_when_the_variant_decides_who_signs() {
        const WALLET: ChoiceVariant = ChoiceVariant {
            name: "Wallet",
            signer: true,
        };
        const DEPUTY: ChoiceVariant = ChoiceVariant {
            name: "Deputy",
            signer: true,
        };
        const BOARD: ChoiceVariant = ChoiceVariant {
            name: "Board",
            signer: false,
        };
        static MIXED: [ChoiceVariant; 3] = [WALLET, DEPUTY, BOARD];
        static SIGNING: [ChoiceVariant; 2] = [WALLET, DEPUTY];
        static QUIET: [ChoiceVariant; 1] = [BOARD];

        // One variant signs and another does not: the caller says which.
        assert_eq!(ChoiceVariant::asked(false, &MIXED), &MIXED[..]);
        // The field signs on its own, so the variant changes nothing.
        assert!(ChoiceVariant::asked(true, &MIXED).is_empty());
        // Every variant passes the same flag.
        assert!(ChoiceVariant::asked(false, &SIGNING).is_empty());
        assert!(ChoiceVariant::asked(false, &QUIET).is_empty());
        assert!(ChoiceVariant::asked(false, &[]).is_empty());

        // A slot signs whoever is passed when every variant does.
        assert!(ChoiceVariant::every_one_signs(&SIGNING));
        assert!(!ChoiceVariant::every_one_signs(&MIXED));
        assert!(!ChoiceVariant::every_one_signs(&QUIET));
        // A choice written by hand publishes nothing and claims nothing.
        assert!(!ChoiceVariant::every_one_signs(&[]));
    }
}
