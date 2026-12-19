//! Typed account wrappers for `#[derive(Accounts)]` and Hopper
//! context lowering.
//!
//! These are thin, type-directed wrappers that
//! programs can use in context structs to
//! name an account's *role* rather than paint it with an
//! `#[account(signer)]` attribute.
//!
//! ```ignore
//! #[derive(Accounts)]
//! pub struct Deposit<'info> {
//!     pub authority: Signer<'info>,
//!     pub vault: Account<'info, Vault>,
//!     pub system_program: Program<'info, SystemId>,
//! }
//! ```
//!
//! The derive/context lowering recognizes these type names via
//! `skips_layout_validation` and auto-derives the appropriate
//! checks (`check_signer`, `check_owned_by`, `check_executable`,
//! address-pin). The wrappers themselves are
//! `#[repr(transparent)]` over `&AccountView`, giving them the same
//! representation as the wrapped reference.
//!
//! # Why wrappers alongside the attribute path
//!
//! The attribute-directed lowering (`#[account(signer, mut)]`) and
//! the wrapper-directed lowering (`pub authority: Signer<'info>`)
//! both cover the same safety story. The wrapper form is
//! Anchor-familiar and makes the role visible in every signature
//! that accepts the account; the attribute form stays available for
//! callers who prefer explicit constraint-lists. Both paths flow
//! through the same canonical runtime checks. There is no
//! duplicate safety implementation.

use core::marker::PhantomData;

use crate::account::AccountView;
use crate::address::Address;

/// Account that must be a transaction signer.
///
/// Hopper's `#[derive(Accounts)]` / context lowering treats a `Signer<'info>`
/// field identically to `#[account(signer)] pub x: AccountView`. The emitted
/// validation calls `check_signer()`.
#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct Signer<'info> {
    inner: &'info AccountView<'info>,
}

impl<'info> Signer<'info> {
    /// Wrap an `AccountView` that has already been verified as a
    /// signer. The macro-generated `validate_{field}()` call emits
    /// the `check_signer` first, so by the time the wrapper is
    /// constructed the invariant already holds.
    #[inline(always)]
    ///
    /// # Safety
    ///
    /// Caller must uphold the invariants documented for this unsafe API before invoking it.
    pub unsafe fn new_unchecked(view: &'info AccountView<'info>) -> Self {
        Self { inner: view }
    }

    /// Wrap an `AccountView` after verifying the signer invariant.
    /// Prefer the macro-emitted `validate_{field}()` path when the
    /// account is part of a `#[derive(Accounts)]` context struct.
    #[inline]
    pub fn try_new(view: &'info AccountView<'info>) -> Result<Self, crate::error::ProgramError> {
        view.check_signer()?;
        Ok(Self { inner: view })
    }

    /// The underlying account view.
    #[inline(always)]
    pub fn as_account(&self) -> &'info AccountView<'info> {
        self.inner
    }

    /// The signer's public key.
    #[inline(always)]
    pub fn key(&self) -> &Address {
        self.inner.address()
    }
}

impl<'info> core::ops::Deref for Signer<'info> {
    type Target = AccountView<'info>;
    #[inline(always)]
    fn deref(&self) -> &AccountView<'info> {
        self.inner
    }
}

/// Account with a verified Hopper layout owned by the executing program.
///
/// `Account<'info, T>` expands to the same checks as
/// `#[account]` with `layout = T`: `check_owned_by(program_id)` +
/// `load::<T>()` (which verifies the header, discriminator, version,
/// and wire fingerprint). Field access is through `get()` / `get_mut()`
/// which return typed references into the borrowed account data.
///
/// Binding checks ownership and layout. Each fresh typed borrow checks the
/// current layout again. Keep the guard returned by `get()` or `get_mut()`
/// across related field accesses to share one validation.
#[repr(transparent)]
pub struct Account<'info, T: crate::layout::LayoutContract + crate::Pod> {
    inner: &'info AccountView<'info>,
    _ty: PhantomData<T>,
}

impl<'info, T: crate::layout::LayoutContract + crate::Pod> Clone for Account<'info, T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<'info, T: crate::layout::LayoutContract + crate::Pod> Copy for Account<'info, T> {}

impl<'info, T: crate::layout::LayoutContract + crate::Pod> Account<'info, T> {
    /// Wrap an already-validated `AccountView`. Unsafe because the
    /// caller must have verified owner + layout header.
    #[inline(always)]
    ///
    /// # Safety
    ///
    /// Caller must uphold the invariants documented for this unsafe API before invoking it.
    pub unsafe fn new_unchecked(view: &'info AccountView<'info>) -> Self {
        Self {
            inner: view,
            _ty: PhantomData,
        }
    }

    /// Wrap with owner + layout verification.
    #[inline]
    pub fn try_new(
        view: &'info AccountView<'info>,
        owner: &Address,
    ) -> Result<Self, crate::error::ProgramError> {
        view.check_owned_by(owner)?;
        let _ = view.load::<T>()?;
        Ok(Self {
            inner: view,
            _ty: PhantomData,
        })
    }

    /// The underlying account view.
    #[inline(always)]
    pub fn as_account(&self) -> &'info AccountView<'info> {
        self.inner
    }

    /// The account public key.
    #[inline(always)]
    pub fn key(&self) -> &Address {
        self.inner.address()
    }

    /// Borrow the typed layout for reading.
    #[inline(always)]
    pub fn load(&self) -> Result<crate::borrow::Ref<'_, T>, crate::error::ProgramError> {
        self.inner.load::<T>()
    }

    /// Friendly alias for [`Self::load`].
    #[inline(always)]
    pub fn get(&self) -> Result<crate::borrow::Ref<'_, T>, crate::error::ProgramError> {
        self.load()
    }

    /// Borrow the typed layout for the duration of a closure.
    ///
    /// The borrow guard stays scoped to the closure, so handlers can keep the
    /// Quasar/Anchor-simple shape without bypassing Hopper's validation path.
    #[inline]
    pub fn with<R, F>(&self, f: F) -> Result<R, crate::error::ProgramError>
    where
        F: FnOnce(&T) -> Result<R, crate::error::ProgramError>,
    {
        let account = self.load()?;
        f(&*account)
    }

    /// Borrow the typed layout for writing.
    ///
    /// This takes `&self` because `Account<'info, T>` is a transparent
    /// role wrapper over `AccountView`. Mutable exclusivity is enforced
    /// by the account data borrow guard and Hopper borrow registry, so
    /// copying the wrapper cannot create aliased writable access.
    #[inline(always)]
    pub fn load_mut(&self) -> Result<crate::borrow::RefMut<'_, T>, crate::error::ProgramError> {
        self.inner.load_mut::<T>()
    }

    /// Friendly alias for [`Self::load_mut`].
    #[inline(always)]
    pub fn get_mut(&self) -> Result<crate::borrow::RefMut<'_, T>, crate::error::ProgramError> {
        self.load_mut()
    }

    /// Mutably borrow the typed layout for the duration of a closure.
    ///
    /// This is the first-touch mutation sugar:
    /// `ctx.accounts.counter.with_mut(|counter| counter.value.checked_add_assign(1))?;`
    #[inline]
    pub fn with_mut<R, F>(&self, f: F) -> Result<R, crate::error::ProgramError>
    where
        F: FnOnce(&mut T) -> Result<R, crate::error::ProgramError>,
    {
        let mut account = self.load_mut()?;
        f(&mut *account)
    }
}

impl<'info, T> Account<'info, T>
where
    T: crate::layout::LayoutContract + crate::Pod + crate::layout::StoredSeeds,
{
    /// Read the immutable pair through the shared data borrow.
    #[inline(always)]
    pub fn seed_pair(&self) -> Result<crate::layout::SeedPair, crate::ProgramError> {
        crate::layout::read_seed_pair::<T>(&self.inner.try_borrow()?)
    }

    /// The seeds this account was created at: the stored values and the
    /// bump. Read only; the layout's fields do not include them.
    ///
    /// `InvalidSeeds` when the block was wiped: see
    /// [`AccountView::stored_seeds`].
    #[inline]
    pub fn seeds(&self) -> Result<crate::borrow::Ref<'_, T::Seeds>, crate::error::ProgramError> {
        self.as_account().stored_seeds::<T>()
    }
}

/// Compile-time proof that `T`'s seed block lies inside an account of `T`,
/// evaluated where a held account's block is read without a length test.
struct SeedBlockFits<T>(core::marker::PhantomData<T>);

impl<T> SeedBlockFits<T>
where
    T: crate::layout::LayoutContract + crate::layout::StoredSeeds,
{
    const PROVEN: () = assert!(
        core::mem::size_of::<T::Seeds>() != 0
            && core::mem::align_of::<T::Seeds>() == 1
            && T::TYPE_OFFSET <= T::SIZE
            && T::SEEDS_OFFSET + core::mem::size_of::<T::Seeds>() <= T::SIZE,
        "a layout's seed block must lie inside the layout"
    );
}

/// The seed block of an account that is held as a `T`, refusing one whose
/// bump reads zero: no account is created at bump 0, and a block that was
/// cut off and grew back reads as zeros.
///
/// # Safety
///
/// `state_ptr` was projected at `T::TYPE_OFFSET` from the start of an account
/// data slice of `len >= T::SIZE` bytes, with provenance over the
/// whole account data slice, and a borrow of the account is held for as long
/// as the returned reference lives, so no mutable borrow of the seed block can
/// begin.
#[inline(always)]
unsafe fn held_seeds<'a, T>(
    state_ptr: *const T,
    len: usize,
) -> Result<&'a T::Seeds, crate::error::ProgramError>
where
    T: crate::layout::LayoutContract + crate::Pod + crate::layout::StoredSeeds,
{
    #[allow(clippy::let_unit_value)]
    let () = SeedBlockFits::<T>::PROVEN;
    let offset = T::SEEDS_OFFSET + crate::layout::seed_shift::<T>(len);
    // SAFETY: `state_ptr` sits at `data_ptr.add(T::TYPE_OFFSET)` inside an
    // account buffer of at least `T::SIZE` bytes, and `SeedBlockFits` proves
    // both `T::TYPE_OFFSET <= T::SIZE` and `T::SEEDS_OFFSET + size <= T::SIZE`,
    // so the short block is in bounds. The shift is at most len - T::SIZE,
    // keeping the entire shifted block inside that same allocation.
    let block = unsafe { (state_ptr as *const u8).sub(T::TYPE_OFFSET).add(offset) };
    // SAFETY: the block has at least one byte and lies inside the data, as
    // above, so its last byte is readable.
    if !T::TAG0 && unsafe { *block.add(core::mem::size_of::<T::Seeds>() - 1) } == 0 {
        return Err(crate::error::ProgramError::InvalidSeeds);
    }
    // SAFETY: the block is inside the data, as above, and nothing can write
    // it while the reference lives. `T::Seeds: Pod` accepts every bit
    // pattern, and the constant proves alignment one. The block does not
    // overlap the fields a held `&mut T` covers: it starts where they end.
    Ok(unsafe { &*(block as *const T::Seeds) })
}

impl<'info, T> State<'info, T>
where
    T: crate::layout::LayoutContract + crate::Pod + crate::layout::StoredSeeds,
{
    /// Read the immutable pair through the shared data borrow.
    #[inline(always)]
    pub fn seed_pair(&self) -> Result<crate::layout::SeedPair, crate::ProgramError> {
        crate::layout::read_seed_pair::<T>(&self.view.try_borrow()?)
    }

    /// The seeds this account was created at: the stored values and the
    /// bump. Read only; the layout's fields do not include them.
    ///
    /// `InvalidSeeds` when the block was wiped: see
    /// [`AccountView::stored_seeds`].
    #[inline(always)]
    pub fn seeds(&self) -> Result<&T::Seeds, crate::error::ProgramError> {
        // SAFETY: `self.guard` holds a shared borrow of a validated `T`
        // projected from the account's full data slice at `T::TYPE_OFFSET`.
        unsafe { held_seeds::<T>(self.guard.as_ptr(), self.view.data_len()) }
    }
}

impl<'info, T> StateMut<'info, T>
where
    T: crate::layout::LayoutContract + crate::Pod + crate::layout::StoredSeeds,
{
    /// The seeds this account was created at: the stored values and the
    /// bump. Read only, also here: the exclusive hold is over the layout's
    /// fields, and the seeds sit after them.
    ///
    /// `InvalidSeeds` when the block was wiped: see
    /// [`AccountView::stored_seeds`].
    #[inline(always)]
    pub fn seeds(&self) -> Result<&T::Seeds, crate::error::ProgramError> {
        // SAFETY: `self.guard` holds the exclusive borrow of a validated `T`
        // projected from the account's full data slice at `T::TYPE_OFFSET`.
        // `lend_mut` releases it only while `self` is borrowed mutably, so
        // no reference returned here is alive then.
        unsafe { held_seeds::<T>(self.guard.as_ptr(), self.view.data_len()) }
    }
}

impl<'info, T: crate::layout::LayoutContract + crate::Pod> core::ops::Deref for Account<'info, T> {
    type Target = AccountView<'info>;

    #[inline(always)]
    fn deref(&self) -> &AccountView<'info> {
        self.inner
    }
}

/// A program-owned account whose state is held for reading, from bind until
/// the bound context is dropped.
///
/// `#[derive(Accounts)]` checks the owner and the layout once, takes the
/// shared data borrow, and keeps it. The handler reads fields in place:
///
/// ```ignore
/// #[derive(Accounts)]
/// pub struct Quote<'info> {
///     pub config: State<'info, Config>,
/// }
///
/// let fee = ctx.accounts.config.fee_bps.get();
/// ```
///
/// While the account is held:
///
/// - other shared borrows still succeed, and a CPI may name it read-only;
/// - a mutable borrow, `close`, `resize` or migration of it is refused with
///   `AccountBorrowFailed`, through this slot or any other that names the
///   same account, so the layout these fields show cannot change under them.
///
/// Declare the field [`StateMut`] when the instruction closes the account or
/// names it writable in a CPI, and [`Account`] when it resizes or migrates
/// it.
///
/// A hold the entrypoint of a `profile = "tiny"` program takes for a
/// handler lasts until the instruction ends, as a [`StateMut`] one does:
/// dropping it does not make the account writable again in that
/// instruction.
pub struct State<'info, T: crate::layout::LayoutContract + crate::Pod> {
    guard: crate::borrow::Ref<'info, T>,
    view: &'info AccountView<'info>,
}

impl<'info, T: crate::layout::LayoutContract + crate::Pod> State<'info, T> {
    /// Check the owner and the layout, then hold the account for reading.
    #[inline]
    pub fn try_new(
        view: &'info AccountView<'info>,
        owner: &Address,
    ) -> Result<Self, crate::error::ProgramError> {
        view.check_owned_by(owner)?;
        Ok(Self {
            guard: view.load::<T>()?,
            view,
        })
    }

    /// Hold an account whose owner and layout were checked moments ago.
    ///
    /// # Safety
    ///
    /// `view.check_loadable::<T>()` succeeded earlier in this instruction
    /// and nothing has written, resized, closed or reassigned the account
    /// since. The generated `bind()` calls this straight after the field's
    /// validator, with no user code in between.
    #[inline(always)]
    pub unsafe fn hold_validated(
        view: &'info AccountView<'info>,
    ) -> Result<Self, crate::error::ProgramError> {
        Ok(Self {
            // SAFETY: this function's contract is `load_prevalidated`'s.
            guard: unsafe { view.load_prevalidated::<T>()? },
            view,
        })
    }

    /// Keep this hold until the instruction ends: see
    /// [`StateMut::__hopper_scoped`].
    #[doc(hidden)]
    #[inline(always)]
    pub fn __hopper_scoped(mut self, scoped: bool) -> Self {
        if scoped {
            self.guard.scope();
        }
        self
    }

    /// The underlying account view.
    #[inline(always)]
    pub fn as_account(&self) -> &'info AccountView<'info> {
        self.view
    }

    /// The account address.
    #[inline(always)]
    pub fn address(&self) -> &Address {
        self.view.address()
    }

    /// The account address. Same as [`address`](Self::address).
    #[inline(always)]
    pub fn key(&self) -> &Address {
        self.view.address()
    }

    /// The account balance.
    #[inline(always)]
    pub fn lamports(&self) -> u64 {
        self.view.lamports()
    }

    /// The bytes of the fields later revisions added: what lies between
    /// the first revision and the final tag. Empty for an account of the
    /// first revision and for a layout that has only one.
    ///
    /// The getters `#[since(N)]` generates read through this.
    #[inline(always)]
    pub fn later(&self) -> &[u8] {
        let len = self.view.data_len();
        if !T::TAG0 || T::PAIRED || T::LATER_LENGTHS.is_empty() || len <= T::SIZE {
            return &[];
        }
        // SAFETY: this value holds a shared borrow of the account's data
        // for as long as it lives, so nothing writes it, and the returned
        // slice keeps `self` borrowed. `T::SIZE - 1..len - 1` was just
        // tested to lie inside the data.
        unsafe {
            core::slice::from_raw_parts(
                self.view.data_ptr_unchecked().add(T::SIZE - 1),
                len - T::SIZE,
            )
        }
    }
}

impl<'info, T: crate::layout::LayoutContract + crate::Pod> core::ops::Deref for State<'info, T> {
    type Target = T;

    #[inline(always)]
    fn deref(&self) -> &T {
        &self.guard
    }
}

/// A writable program-owned account whose state is held exclusively, from
/// bind until the bound context is dropped.
///
/// `#[derive(Accounts)]` checks the writable flag, the owner and the layout
/// once, takes the exclusive data borrow, and keeps it. The type implies
/// `mut`. The handler reads and writes fields in place:
///
/// ```ignore
/// #[derive(Accounts)]
/// pub struct Increment<'info> {
///     pub authority: Signer<'info>,
///     #[account(seeds = [b"counter", authority.address().as_array()], bump = stored)]
///     pub counter: StateMut<'info, Counter>,
/// }
///
/// ctx.accounts.counter.count.checked_add_assign(1)?;
/// ```
///
/// While the account is held, every other borrow of it is refused with
/// `AccountBorrowFailed`: a second field over the same account does not
/// bind, a remaining account that repeats it cannot be loaded, it cannot be
/// closed, resized or migrated, and a CPI cannot name it. Two `StateMut`
/// fields are therefore always two different accounts.
///
/// Three things the instruction may still do with a held account:
///
/// - **Sign or be read by a CPI.** [`lend`](Self::lend) hands the account to
///   a closure for a CPI that names it read-only, which is how a PDA that
///   stores state also signs. Nothing is released and nothing is checked
///   again afterwards.
/// - **Be written by a CPI.** [`lend_mut`](Self::lend_mut) releases the
///   account for a CPI that names it writable, then takes it back and checks
///   it is still the same layout under the same owner.
/// - **Be closed.** `#[account(close = recipient)]` on the field closes the
///   account after the handler returns `Ok`.
///
/// The context can also create the account the field holds.
/// `#[account(init, payer = .., ..)]` on the field creates it when the
/// context binds and takes the hold on what it created, so the handler
/// writes the first values in place:
///
/// ```ignore
/// #[account(init, payer = admin, seeds = [TREASURY, admin], bump = bump)]
/// pub treasury: StateMut<'info, Treasury>,
///
/// ctx.accounts.treasury.threshold = threshold;
/// ```
///
/// Declare the field [`Account`] and take a scoped `get_mut()` instead when
/// the instruction resizes or migrates the account.
///
/// # When the hold ends
///
/// A hold the entrypoint of a `profile = "tiny"` program takes for a
/// handler lasts until the instruction ends. Dropping the field does not
/// give the account back, so the program spends nothing on it when the
/// handler returns and nothing when it refuses. Call
/// [`release`](Self::release) to give the account back before then, for a
/// CPI or an ordinary borrow. Do not count on a drop for that.
///
/// Some of those holds are still given back when the handler returns,
/// because the program needs it or because it costs nothing:
///
/// - A field declared `close`, and a held account its lamports go to. The
///   close runs after the handler and needs them free.
/// - A field the bind resizes with `realloc`.
/// - Every held field of a handler whose body calls `release`, `resize`
///   or `resize_paid_by`, or never names its context.
///
/// In the last two the compiler removes the mark and the release together
/// wherever nothing looks at the account in between, and that is cheaper
/// than a mark that stays.
///
/// Every other hold ends when it is dropped: one you take yourself,
/// through [`try_new`](Self::try_new) or a context's `bind`, one taken
/// under `process_instruction`, which a program may call more than once,
/// and every hold off chain, where a test may pass the same account to a
/// second call.
pub struct StateMut<'info, T: crate::layout::LayoutContract + crate::Pod> {
    guard: crate::borrow::RefMut<'info, T>,
    view: &'info AccountView<'info>,
}

impl<'info, T: crate::layout::LayoutContract + crate::Pod> StateMut<'info, T> {
    /// Check the writable flag, the owner and the layout, then hold the
    /// account for writing.
    #[inline]
    pub fn try_new(
        view: &'info AccountView<'info>,
        owner: &Address,
    ) -> Result<Self, crate::error::ProgramError> {
        view.check_writable()?;
        view.check_owned_by(owner)?;
        Ok(Self {
            guard: view.load_mut::<T>()?,
            view,
        })
    }

    /// Hold an account whose writable flag, owner and layout were checked
    /// moments ago.
    ///
    /// # Safety
    ///
    /// `view.check_loadable::<T>()` succeeded earlier in this instruction
    /// and nothing has written, resized, closed or reassigned the account
    /// since. The generated `bind()` calls this straight after the field's
    /// validator, with no user code in between.
    #[inline(always)]
    pub unsafe fn hold_validated(
        view: &'info AccountView<'info>,
    ) -> Result<Self, crate::error::ProgramError> {
        Ok(Self {
            // SAFETY: this function's contract is `load_mut_prevalidated`'s.
            guard: unsafe { view.load_mut_prevalidated::<T>()? },
            view,
        })
    }

    /// Keep this hold until the instruction ends.
    ///
    /// A hold that is dropped gives the account back: it restores the
    /// account's borrow byte. When the instruction is about to end, that
    /// store has no reader. The loader writes the borrow byte fresh for
    /// every invocation and reads back only lamports, data and owner, so
    /// whatever the byte says when the program returns is discarded, on
    /// success and on failure alike.
    ///
    /// The bind a count-exact entrypoint makes for its handler takes its
    /// holds this way, where giving them back was not already free: that
    /// entrypoint dispatches one handler and returns.
    /// Dropping such a hold does nothing, so the account stays borrowed
    /// for the rest of the instruction, and a bind that fails half way
    /// leaves the accounts it had taken as they are. The instruction is
    /// failing; nothing reads them again. [`release`](Self::release) still
    /// gives the account back at once, for a CPI.
    ///
    /// Only a program running on chain keeps a hold this way. Anywhere
    /// else the argument is ignored, because a test may hand the same
    /// account to a second call.
    ///
    /// The scope is kept in the guard this value already has, as the state
    /// its drop already tests for. A hold that is never scoped is the code
    /// it was before. A flag in this struct was tried first: it grew 13 of
    /// 88 programs, by up to 872 bytes, and as a `bool` it lent its spare
    /// values to the result a bind returns, which then stayed in memory
    /// (49 more compute units on a counter update, measured 2026-12-13).
    #[doc(hidden)]
    #[inline(always)]
    pub fn __hopper_scoped(mut self, scoped: bool) -> Self {
        if scoped {
            self.guard.scope();
        }
        self
    }

    /// The borrow byte of the held account: an account record starts with
    /// it. Lending, a held transfer, a resize and `release` write it through
    /// here, because a guard scoped to the instruction no longer knows where
    /// it is.
    ///
    /// On chain it is found from the pointer the guard reads fields
    /// through, a fixed distance after it. The hold was marked through the
    /// same address, worked out from the same value, so the compiler sees
    /// one pointer. Read back out of the account view it was a second
    /// pointer the compiler could not prove equal, and a mark that a lend
    /// overwrites stayed in `hopper_typed_calls_client`. Letting a guard
    /// that still has its byte use its own was built too, and grew
    /// `hopper_vault` by 72 bytes. Measured 2026-12-13.
    #[inline(always)]
    fn borrow_byte(&self) -> *mut u8 {
        #[cfg(target_os = "solana")]
        {
            // SAFETY: the guard points at a `T` inside this account's data,
            // `T::TYPE_OFFSET` bytes past its start. The data follows the
            // record, whose first byte is the borrow byte, and all of it is
            // one allocation: the loader's input.
            unsafe {
                (self.guard.as_ptr() as *mut u8)
                    .sub(T::TYPE_OFFSET + core::mem::size_of::<hopper_native::RuntimeAccount>())
            }
        }
        #[cfg(not(target_os = "solana"))]
        {
            self.view.account_ptr() as *mut u8
        }
    }

    /// Hold a validated slot inside `ctx` with compile-time knowledge of
    /// whether this slot was already proved unborrowed (`UNBORROWED`),
    /// whether the surrounding bind ran no code that could install a write
    /// gate (`CLEAN_BIND`), and the flattened slot base (`BASE`).
    ///
    /// # Safety
    ///
    /// - The slot at `BASE + offset` passed `check_loadable::<T>()` (or
    ///   `check_loadable_unborrowed::<T>()`) earlier in this bind and nothing
    ///   has written, resized, closed or reassigned the account since.
    /// - When `UNBORROWED` is `true` and `BASE == 0`,
    ///   `check_writable_unborrowed()` succeeded for this slot and no borrow
    ///   of any account has been retained since.
    /// - When `CLEAN_BIND` is `true` and `BASE == 0`, the context installed no
    ///   write policy and ran no expression that could install an ambient gate
    ///   between context creation and this call.
    #[doc(hidden)]
    #[inline(always)]
    pub unsafe fn hold_validated_in<
        const UNBORROWED: bool,
        const CLEAN_BIND: bool,
        const BASE: usize,
    >(
        ctx: &crate::context::Context<'info>,
        offset: usize,
    ) -> Result<Self, crate::error::ProgramError> {
        let view = ctx.account(BASE + offset)?;
        let entry_ungated = CLEAN_BIND && BASE == 0 && ctx.is_entry_ungated();
        let guard = if UNBORROWED && BASE == 0 {
            // SAFETY: this function's contract proves `view` holds a validated
            // `T`, `borrow_state == NOT_BORROWED` with no borrow taken since,
            // and `entry_ungated` is true only at an ungated top-level VM entry.
            unsafe { view.load_mut_prevalidated_at::<T, true>(entry_ungated)? }
        } else {
            // SAFETY: this function's contract proves `view` holds a validated
            // `T`, `UNBORROWED = false` checks `borrow_state` dynamically, and
            // `entry_ungated` is true only at an ungated top-level VM entry.
            unsafe { view.load_mut_prevalidated_at::<T, false>(entry_ungated)? }
        };
        Ok(Self { guard, view })
    }

    /// Hold an account this instruction just created as a `T`.
    ///
    /// `#[derive(Accounts)]` binds an `init` or `init_if_needed` field
    /// declared `StateMut<'info, T>` this way: it creates the account, then
    /// takes the hold, so the handler writes the first values in place and
    /// loads nothing.
    ///
    /// # Safety
    ///
    /// The account holds a loadable `T` right now, for one of two reasons.
    /// Either the creation `#[derive(Accounts)]` generates returned `Ok` for
    /// it earlier in this instruction, which allocated at least `T`'s length
    /// under this program and wrote `T`'s header. Or the account already
    /// held data and `view.check_loadable::<T>()` succeeded for it under
    /// this program's ownership. In both cases nothing has written, resized,
    /// closed or reassigned the account since.
    #[inline(always)]
    pub unsafe fn hold_created(
        view: &'info AccountView<'info>,
    ) -> Result<Self, crate::error::ProgramError> {
        // SAFETY: a `T` the creation just wrote passes `check_loadable::<T>`
        // by construction, and the other case is that check itself, so this
        // function's contract is `hold_validated`'s.
        unsafe { Self::hold_validated(view) }
    }

    /// Hold an account this instruction just created inside `ctx`, eliding the
    /// ambient write-gate lookup at a top-level VM entry when `CLEAN_BIND`
    /// establishes that no write gate was installed during bind.
    ///
    /// # Safety
    ///
    /// - The slot at `BASE + offset` satisfies the contract of
    ///   [`hold_created`](Self::hold_created).
    /// - When `CLEAN_BIND` is `true` and `BASE == 0`, the context installed no
    ///   write policy and ran no expression that could install an ambient gate
    ///   between context creation and this call.
    #[doc(hidden)]
    #[inline(always)]
    pub unsafe fn hold_created_in<const CLEAN_BIND: bool, const BASE: usize>(
        ctx: &crate::context::Context<'info>,
        offset: usize,
    ) -> Result<Self, crate::error::ProgramError> {
        let view = ctx.account(BASE + offset)?;
        let entry_ungated = CLEAN_BIND && BASE == 0 && ctx.is_entry_ungated();
        Ok(Self {
            // SAFETY: `hold_created`'s contract guarantees a loadable `T`, and
            // `UNBORROWED = false` keeps the `borrow_state` check active while
            // `entry_ungated` elides only the ambient gate lookup at a fresh
            // top-level VM entry.
            guard: unsafe { view.load_mut_prevalidated_at::<T, false>(entry_ungated)? },
            view,
        })
    }

    /// Hold an account the context has just resized.
    ///
    /// `#[derive(Accounts)]` binds a `StateMut<'info, T>` field declared
    /// `realloc = <length>` this way: it validates the account, sets its
    /// length, then takes the hold, so the handler finds the room it asked
    /// for already there.
    ///
    /// # Safety
    ///
    /// `view.check_loadable::<T>()` succeeded earlier in this instruction.
    /// Since then the account's length was set by the resize
    /// `#[derive(Accounts)]` generates for the field, which refuses a length
    /// below `T::required_len()`, keeps every byte below the new length and
    /// only adds bytes after the old one. Nothing else has written, resized,
    /// closed or reassigned the account.
    #[inline(always)]
    pub unsafe fn hold_resized(
        view: &'info AccountView<'info>,
    ) -> Result<Self, crate::error::ProgramError> {
        // SAFETY: an account that was a loadable `T` is one at every length
        // of at least `T::required_len()`, because its header and its
        // fields are bytes such a resize keeps. So this function's contract
        // is `hold_validated`'s.
        unsafe { Self::hold_validated(view) }
    }

    /// The underlying account view. A CPI that names it is refused while
    /// this value is alive, outside [`lend`](Self::lend) and
    /// [`lend_mut`](Self::lend_mut).
    #[inline(always)]
    pub fn as_account(&self) -> &'info AccountView<'info> {
        self.view
    }

    /// The account address.
    #[inline(always)]
    pub fn address(&self) -> &Address {
        self.view.address()
    }

    /// The account address. Same as [`address`](Self::address).
    #[inline(always)]
    pub fn key(&self) -> &Address {
        self.view.address()
    }

    /// The account balance.
    #[inline(always)]
    pub fn lamports(&self) -> u64 {
        self.view.lamports()
    }

    /// Lend the account to a CPI that names it read-only, and keep holding
    /// it.
    ///
    /// The closure gets the account view to put in the CPI and the state to
    /// read seeds and amounts from. The usual caller is a PDA that stores
    /// state and also signs:
    ///
    /// ```ignore
    /// ctx.accounts.vault.lend(|vault, state| {
    ///     let bump = [state.bump];
    ///     let seeds = hopper::seeds!(b"vault", owner.as_array(), &bump);
    ///     Transfer { from, to, authority: vault, amount }
    ///         .invoke_signed(&[hopper::cpi::Signer::from(&seeds)])
    /// })?;
    /// ctx.accounts.vault.paid_out.checked_add_assign(amount)?;
    /// ```
    ///
    /// For the length of the closure the account reads as shared-borrowed
    /// with no room for another borrow. A CPI may name it read-only. It
    /// cannot be borrowed, closed or resized through any slot, and a CPI
    /// that names it writable is refused. A callee cannot change an account
    /// it is given read-only, so the hold resumes without a second check and
    /// this call cannot fail on its own: it returns what the closure returns.
    #[inline(always)]
    pub fn lend<R>(&mut self, f: impl FnOnce(&'info AccountView<'info>, &T) -> R) -> R {
        let view = self.view;
        let state: *const T = self.guard.as_ptr();
        let byte = self.borrow_byte();
        // SAFETY: `state` is the pointer this hold validated. While the
        // borrow is parked no mutable borrow of the account can begin, a
        // callee cannot write an account it is passed read-only, and `self`
        // is borrowed mutably, so nothing writes the bytes behind the shared
        // reference while the closure holds it.
        let read = || f(view, unsafe { &*state });
        // SAFETY: `byte` is the borrow byte of the account this hold's
        // guard borrowed.
        unsafe { self.guard.lend_shared(byte, read) }
    }

    /// End the exclusive data borrow and return the underlying account view.
    ///
    /// Use this after the final typed write when the next operation needs
    /// the account for a CPI. Consuming the hold runs its usual destructor.
    /// The CPI builder then checks the borrow state and write policy for the
    /// privileges requested by that call.
    #[inline(always)]
    #[cfg_attr(not(target_os = "solana"), allow(unused_mut))]
    pub fn release(mut self) -> &'info AccountView<'info> {
        #[cfg(target_os = "solana")]
        {
            // The store a drop would make, made here, so that a hold scoped
            // to the instruction is given back as well.
            // SAFETY: the byte is this account's borrow byte, and this
            // value is the borrow it records.
            unsafe { *self.borrow_byte() = hopper_native::NOT_BORROWED };
            self.guard.detach();
        }
        self.view
    }

    /// Receive lamports through the builtin System Program without
    /// relinquishing the layout proof to arbitrary handler code.
    ///
    /// The exclusive data borrow is suspended for the transfer and
    /// acquired again before returning. The builtin Transfer instruction
    /// cannot change the destination's owner, data bytes or data length,
    /// so the SBF path does not repeat those layout checks. Borrow and
    /// write-policy checks still run before the CPI. Both accounts need
    /// lamport permission; the fixed transfer does not require full data
    /// delegation. The runtime verifies the source's signature and privileges.
    ///
    /// The source and destination must be different accounts. Use
    /// `lend_mut` for arbitrary writable CPIs.
    #[inline(always)]
    pub fn receive_system_transfer(
        &mut self,
        from: &AccountView<'_>,
        lamports: u64,
    ) -> crate::ProgramResult {
        self.receive_system_transfer_signed(from, lamports, &[])
    }

    /// Signed variant of [`Self::receive_system_transfer`]. PDA authority
    /// is resolved by the runtime using the caller's program ID.
    ///
    /// Like every method here that gives the hold up for a call, this one is
    /// always part of its caller. Left as a function of its own it would be
    /// handed `&mut self`, and a pointer to this value is a pointer into the
    /// handler's accounts: the compiler then has to keep all of them, and the
    /// context they came from, in memory for the whole handler. What is
    /// called from here takes the two accounts and nothing else.
    #[inline(always)]
    pub fn receive_system_transfer_signed(
        &mut self,
        from: &AccountView<'_>,
        lamports: u64,
        signers: &[crate::instruction::Signer<'_, '_>],
    ) -> crate::ProgramResult {
        if crate::context::same_record(from, self.view) {
            return Err(crate::ProgramError::AccountBorrowFailed);
        }

        // Host emulation runs the general reclaim path, including unwind
        // protection. It is not evidence that a real SVM CPI succeeded.
        #[cfg(not(target_os = "solana"))]
        {
            self.lend_mut(|to| {
                crate::cpi::invoke_system_transfer::<true>(from, to, lamports, signers)
            })
        }

        #[cfg(target_os = "solana")]
        {
            // No arbitrary closure or user-selected callee runs while the
            // guard is suspended. System Transfer debits and credits only
            // lamports; it cannot invalidate the existing typed projection.
            let byte = self.borrow_byte();
            // SAFETY: `byte` is the borrow byte of the account this hold's
            // guard borrowed.
            unsafe { self.guard.suspend(byte) };
            let result =
                crate::cpi::invoke_system_transfer::<true>(from, self.view, lamports, signers);
            // SAFETY: the same byte.
            if unsafe { self.guard.resume(byte) }.is_err() {
                self.guard.detach();
                hold_lost();
            }
            result
        }
    }

    /// How many bytes the account holds right now.
    #[inline(always)]
    pub fn data_len(&self) -> usize {
        self.view.data_len()
    }

    /// The first byte the layout does not describe: the end of the layout,
    /// or of the seeds it stores when that is later.
    #[inline(always)]
    fn tail_start() -> usize {
        let layout = T::required_len();
        let seeds = T::SEED_BLOCK.0 + T::SEED_BLOCK.1;
        if seeds > layout {
            seeds
        } else {
            layout
        }
    }

    /// The bytes after the layout.
    ///
    /// An account may be longer than its layout. What follows the layout is
    /// the program's to use, and [`resize`](Self::resize) is how it gets
    /// more of it. Empty for an account that is exactly its layout.
    #[inline(always)]
    pub fn tail(&self) -> &[u8] {
        // A layout with later revisions closes with its tag at every
        // length: what follows its fields is theirs, read with `later`.
        if T::PAIRED || (T::TAG0 && !T::LATER_LENGTHS.is_empty()) {
            return &[];
        }
        self.after_fields()
    }

    /// The immutable final seed and its companion value. The hold has
    /// already validated the width and the complete fingerprint.
    #[inline(always)]
    pub fn seed_pair(&self) -> Result<crate::layout::SeedPair, crate::ProgramError>
    where
        T: crate::layout::StoredSeeds,
    {
        if !T::PAIRED {
            return Err(crate::ProgramError::InvalidSeeds);
        }
        self.seeds()?;
        crate::layout::SeedPair::decode(self.after_fields())
    }

    #[inline(always)]
    fn after_fields(&self) -> &[u8] {
        let start = if T::PAIRED {
            // A hand-written LayoutContract cannot move this view inside T.
            T::SEED_BLOCK
                .0
                .saturating_sub(crate::layout::SeedPair::SHORT)
                .max(T::projected_len())
        } else {
            Self::tail_start()
        };
        let len = if T::PAIRED {
            self.view.data_len().saturating_sub(T::SEED_BLOCK.1)
        } else {
            self.view.data_len()
        };
        if len <= start {
            return &[];
        }
        // SAFETY: this value holds the account's exclusive data borrow for
        // as long as it lives, so nothing else reads or writes the data,
        // and the returned slice keeps `self` borrowed. `start..len` was
        // just tested to lie inside the data. It starts after the layout's
        // own bytes, so it does not overlap what the guard points at.
        unsafe {
            core::slice::from_raw_parts(self.view.data_ptr_unchecked().add(start), len - start)
        }
    }

    /// The bytes after the layout, to write.
    #[inline(always)]
    pub fn tail_mut(&mut self) -> &mut [u8] {
        if T::PAIRED || (T::TAG0 && !T::LATER_LENGTHS.is_empty()) {
            return &mut [];
        }
        let start = Self::tail_start();
        let len = self.view.data_len();
        if len <= start {
            return &mut [];
        }
        // SAFETY: as in `tail`. `self` is borrowed mutably, so no reference
        // to the layout or to the tail made through this value is alive.
        unsafe {
            core::slice::from_raw_parts_mut(self.view.data_ptr_unchecked().add(start), len - start)
        }
    }

    /// The bytes after the layout as a slice of `U`.
    ///
    /// Bytes at the end that do not make up a whole `U` are left out, so a
    /// list of entries is `tail_as::<Entry>()` whatever the account's length.
    #[inline(always)]
    pub fn tail_as<U: crate::Pod>(&self) -> &[U] {
        let bytes = self.tail();
        let size = core::mem::size_of::<U>();
        if size == 0 {
            return &[];
        }
        // SAFETY: `U: Pod` has alignment one and accepts every bit pattern,
        // and `bytes.len() / size` whole values fit in `bytes`. The slice
        // borrows `self` as `bytes` does.
        unsafe { core::slice::from_raw_parts(bytes.as_ptr().cast::<U>(), bytes.len() / size) }
    }

    /// The bytes after the layout as a slice of `U`, to write.
    #[inline(always)]
    pub fn tail_as_mut<U: crate::Pod>(&mut self) -> &mut [U] {
        let bytes = self.tail_mut();
        let size = core::mem::size_of::<U>();
        if size == 0 {
            return &mut [];
        }
        // SAFETY: as in `tail_as`, over bytes borrowed mutably.
        unsafe {
            core::slice::from_raw_parts_mut(bytes.as_mut_ptr().cast::<U>(), bytes.len() / size)
        }
    }

    /// The bytes of the fields later revisions added: what lies between
    /// the first revision and the final tag. Empty for an account of the
    /// first revision and for a layout that has only one.
    ///
    /// The accessors `#[since(N)]` generates read and write through this.
    #[inline(always)]
    pub fn later(&self) -> &[u8] {
        let len = self.view.data_len();
        if !T::TAG0 || T::PAIRED || T::LATER_LENGTHS.is_empty() || len <= T::SIZE {
            return &[];
        }
        // SAFETY: this value holds the account's exclusive data borrow for
        // as long as it lives, and the returned slice keeps `self`
        // borrowed. `T::SIZE - 1..len - 1` was just tested to lie inside
        // the data. It starts where the first revision's tag stood, after
        // the fields and the stored seeds, so it does not overlap what the
        // guard points at.
        unsafe {
            core::slice::from_raw_parts(
                self.view.data_ptr_unchecked().add(T::SIZE - 1),
                len - T::SIZE,
            )
        }
    }

    /// The bytes of the fields later revisions added, to write. The final
    /// tag is past the end of the slice.
    #[inline(always)]
    pub fn later_mut(&mut self) -> &mut [u8] {
        let len = self.view.data_len();
        if !T::TAG0 || T::PAIRED || T::LATER_LENGTHS.is_empty() || len <= T::SIZE {
            return &mut [];
        }
        // SAFETY: as in `later`. `self` is borrowed mutably, so no
        // reference to the layout or to these bytes made through this
        // value is alive.
        unsafe {
            core::slice::from_raw_parts_mut(
                self.view.data_ptr_unchecked().add(T::SIZE - 1),
                len - T::SIZE,
            )
        }
    }

    /// Whether a plain change of length leaves an account of this layout
    /// loadable. A layout with no header is checked at an exact length
    /// and closes with its tag, so at another length no instruction would
    /// take the account again and whatever it holds would stay there. Its
    /// later revisions are reached by [`grow_paid_by`](Self::grow_paid_by),
    /// which puts the tag last again.
    #[inline(always)]
    fn resizes_to(&self, new_len: usize) -> bool {
        !T::TAG0 || new_len == self.view.data_len()
    }

    /// Whether growth may take an account of this layout to `new_len`: any
    /// length for a layout with a header, the length of a later revision
    /// for one without.
    #[inline(always)]
    fn grows_to(new_len: usize) -> bool {
        if T::PAIRED {
            false
        } else if T::TAG0 {
            !T::SEED_PARTS.is_empty() && crate::layout::later_length::<T>(new_len)
        } else {
            true
        }
    }

    /// Grow the account to `new_len` and keep holding it.
    ///
    /// `payer` sends the rent of the bytes added, whatever the account
    /// already holds. Use this for an account whose lamports the program
    /// counts as a balance: [`resize_paid_by`](Self::resize_paid_by) asks
    /// only for what the account is short of, so a balance above the rent
    /// would pay for the growth and the last withdrawal would fail.
    ///
    /// A layout with no header grows only to the length of one of its
    /// later revisions (fields marked `#[since(N)]`), and its final tag
    /// moves to the new last byte. Any other length is `InvalidRealloc`.
    ///
    /// A payer the System program owns has to sign. A payer this program
    /// owns is debited directly. Does nothing when the account is that
    /// long already. `payer` cannot be the account itself.
    #[inline(always)]
    pub fn grow_paid_by(
        &mut self,
        new_len: usize,
        payer: &AccountView<'_>,
    ) -> crate::ProgramResult {
        if new_len <= self.view.data_len() {
            return Ok(());
        }
        if !Self::grows_to(new_len) {
            return Err(crate::ProgramError::InvalidRealloc);
        }
        // As in `resize_paid_by`: the hold is given up once, for the
        // transfer and the change of length together. Neither runs
        // handler code, and the only program called is System, which moves
        // lamports and cannot change this account's owner, data or length.
        let byte = self.borrow_byte();
        // SAFETY: `byte` is the borrow byte of the account this hold's
        // guard borrowed. The account's data does not move when its length
        // changes, so it is the same byte afterwards.
        unsafe { self.guard.suspend(byte) };
        let result = grow_released::<false>(self.view, payer, 0, new_len, T::TAG0);
        // SAFETY: the same byte.
        if unsafe { self.guard.resume(byte) }.is_err() {
            self.guard.detach();
            hold_lost();
        }
        result
    }

    /// Receive `lamports` from `from` and grow to `new_len` in one
    /// transfer: `from` also sends the rent of the bytes added. An account
    /// that is `new_len` long already receives `lamports` and keeps its
    /// length.
    ///
    /// A program that moves lamports into the account anyway brings an
    /// older account to its newest revision on that transfer:
    ///
    /// ```ignore
    /// vault.receive_system_transfer_growing(authority, amount, Vault::NEWEST_LEN)?;
    /// vault.set_tier(1)?;
    /// ```
    ///
    /// Growth follows the rules of [`grow_paid_by`](Self::grow_paid_by).
    /// As for [`receive_system_transfer`](Self::receive_system_transfer),
    /// `from` is an account the System program owns, and it signs. It
    /// cannot be the account itself.
    #[inline(always)]
    pub fn receive_system_transfer_growing(
        &mut self,
        from: &AccountView<'_>,
        lamports: u64,
        new_len: usize,
    ) -> crate::ProgramResult {
        if new_len > self.view.data_len() && !Self::grows_to(new_len) {
            return Err(crate::ProgramError::InvalidRealloc);
        }
        // As in `grow_paid_by`: one release for the transfer and the
        // change of length.
        let byte = self.borrow_byte();
        // SAFETY: `byte` is the borrow byte of the account this hold's
        // guard borrowed, and stays that byte when the length changes.
        unsafe { self.guard.suspend(byte) };
        let result = grow_released::<true>(self.view, from, lamports, new_len, T::TAG0);
        // SAFETY: the same byte.
        if unsafe { self.guard.resume(byte) }.is_err() {
            self.guard.detach();
            hold_lost();
        }
        result
    }

    /// Set the account's length and keep holding it.
    ///
    /// ```ignore
    /// let roster = &mut ctx.accounts.roster;
    /// roster.resize(roster.data_len() + 32)?;
    /// roster.tail_as_mut::<Address>()[seat] = member;
    /// roster.seats += 1;
    /// ```
    ///
    /// Bytes the account gains are zero. A length that would cut into the
    /// layout or the seeds it stores is `InvalidRealloc`, and so is growth
    /// past what one instruction may add. So is any change of length on
    /// a layout with no header, which is loaded at one exact length. The
    /// balance is not touched:
    /// [`resize_paid_by`](Self::resize_paid_by) also settles the rent.
    ///
    /// The account's data does not move when its length changes, so the
    /// value this hold points at stays where it is and stays a `T`.
    #[inline(always)]
    pub fn resize(&mut self, new_len: usize) -> crate::ProgramResult {
        if T::PAIRED || new_len < Self::tail_start() || !self.resizes_to(new_len) {
            return Err(crate::ProgramError::InvalidRealloc);
        }
        // A resize is refused on a borrowed account, and this value is the
        // borrow. It is given up for the one call, which runs no handler
        // code and no other program: it writes the account's length and
        // zeroes the bytes it adds.
        let byte = self.borrow_byte();
        // SAFETY: `byte` is the borrow byte of the account this hold's
        // guard borrowed. The account's data does not move when its length
        // changes, so it is the same byte afterwards.
        unsafe { self.guard.suspend(byte) };
        let result = resize_released(self.view, new_len);
        // SAFETY: the same byte.
        if unsafe { self.guard.resume(byte) }.is_err() {
            self.guard.detach();
            hold_lost();
        }
        result
    }

    /// [`resize`](Self::resize), with the rent settled against `payer`.
    ///
    /// Growing, `payer` sends what the account needs to stay rent exempt at
    /// its new length, before the length changes. A payer the System
    /// program owns has to sign, and is debited by a System transfer. A
    /// payer this program owns is debited directly. Shrinking, the rent the
    /// dropped bytes needed goes back to `payer`. Lamports the account holds
    /// beyond its rent are never moved out, but growing they count toward
    /// the new rent. For an account that holds a balance its users own,
    /// grow with [`grow_paid_by`](Self::grow_paid_by).
    ///
    /// `payer` cannot be the account itself.
    #[inline(always)]
    pub fn resize_paid_by(
        &mut self,
        new_len: usize,
        payer: &AccountView<'_>,
    ) -> crate::ProgramResult {
        if T::PAIRED || new_len < Self::tail_start() || !self.resizes_to(new_len) {
            return Err(crate::ProgramError::InvalidRealloc);
        }
        if new_len == self.view.data_len() {
            return Ok(());
        }
        // The hold is given up once, for the transfer that pays for the
        // new length and the change of length together. Neither runs
        // handler code, and the only program called is System, which moves
        // lamports and cannot change this account's owner, data or length.
        let byte = self.borrow_byte();
        // SAFETY: `byte` is the borrow byte of the account this hold's
        // guard borrowed. The account's data does not move when its length
        // changes, so it is the same byte afterwards.
        unsafe { self.guard.suspend(byte) };
        let result = resize_released_paid_by(self.view, new_len, payer);
        // SAFETY: the same byte.
        if unsafe { self.guard.resume(byte) }.is_err() {
            self.guard.detach();
            hold_lost();
        }
        result
    }

    /// Release the account for a CPI that names it writable, then hold it
    /// again.
    ///
    /// ```ignore
    /// ctx.accounts.vault.lend_mut(|vault| {
    ///     hopper::system::Transfer { from: payer, to: vault, lamports }.invoke()
    /// })?;
    /// ctx.accounts.vault.received.checked_add_assign(lamports)?;
    /// ```
    ///
    /// Inside the closure the account is not borrowed at all, so the callee
    /// may credit it and, when the callee is this program, rewrite it. When
    /// the closure returns, the hold is taken back and the account is
    /// checked again: same owner, and still a loadable `T`.
    ///
    /// If that fails, the transaction is aborted on the spot. A borrow of
    /// the account that outlives the closure, or a callee that closed,
    /// reassigned or re-laid-out the account, would leave this value pointing
    /// at something that is no longer a `T`, and no handler code may run
    /// against that. On chain an error return and an abort both fail the
    /// transaction; the abort also covers a handler that would have ignored
    /// the error. Off chain it is a panic.
    #[inline]
    pub fn lend_mut<R>(&mut self, f: impl FnOnce(&'info AccountView<'info>) -> R) -> R {
        struct Reclaim<'g, 'info, T: crate::layout::LayoutContract + crate::Pod> {
            held: &'g mut StateMut<'info, T>,
            owner: Address,
        }

        impl<T: crate::layout::LayoutContract + crate::Pod> Drop for Reclaim<'_, '_, T> {
            #[inline]
            fn drop(&mut self) {
                let view = self.held.view;
                let byte = self.held.borrow_byte();
                let intact = view.owned_by(&self.owner)
                    && view.check_loadable::<T>().is_ok()
                    // SAFETY: `byte` is the borrow byte of the account the
                    // held value's guard borrowed.
                    && unsafe { self.held.guard.resume(byte) }.is_ok();
                if !intact {
                    // Whoever took the account in between owns its borrow
                    // byte now, so this guard must not release it.
                    self.held.guard.detach();
                    hold_lost();
                }
            }
        }

        let view = self.view;
        let owner = view.read_owner();
        let byte = self.borrow_byte();
        // SAFETY: `byte` is the borrow byte of the account this hold's
        // guard borrowed.
        unsafe { self.guard.suspend(byte) };
        let _reclaim = Reclaim { held: self, owner };
        f(view)
    }
}

/// Set the length of an account whose hold is given up for the call.
#[inline(always)]
fn resize_released(account: &AccountView<'_>, new_len: usize) -> crate::ProgramResult {
    let result = account.resize(new_len);
    #[cfg(feature = "touch-map")]
    if result.is_ok() {
        crate::segment_borrow::touch_log::record_account(
            account.address(),
            new_len as u32,
            crate::segment_borrow::AccessKind::Write,
        );
    }
    result
}

/// What [`StateMut::resize_paid_by`] does between giving the hold up and
/// taking it back: settle the rent against `payer` and set the length.
///
/// It is handed the two accounts and nothing of the value that holds one
/// of them, so the caller keeps that value in registers across the call.
/// It does not depend on the layout either: every `StateMut` of a program
/// that grows or shrinks shares this one function.
#[inline]
fn resize_released_paid_by(
    account: &AccountView<'_>,
    new_len: usize,
    payer: &AccountView<'_>,
) -> crate::ProgramResult {
    if crate::context::same_record(payer, account) {
        return Err(crate::ProgramError::InvalidArgument);
    }
    let old_len = account.data_len();
    let needed = crate::rent::minimum_balance_live(new_len)?;
    if new_len > old_len {
        let shortfall = needed.saturating_sub(account.lamports());
        if shortfall != 0 {
            if payer.owned_by(&crate::system::SYSTEM_PROGRAM_ID) {
                crate::cpi::invoke_system_transfer::<false>(payer, account, shortfall, &[])?;
            } else {
                crate::lamports::transfer_lamports(payer, account, shortfall)?;
            }
        }
        return resize_released(account, new_len);
    }
    resize_released(account, new_len)?;
    // `minimum_balance_live` above read the rent, so the cache is full.
    crate::rent::return_freed_rent_cached(account, payer, old_len)
}

/// What growth does between giving the hold up and taking it back: `from`
/// sends `lamports` and the rent of the bytes added in one transfer, then
/// the length changes. What the account already holds is not looked at.
/// An account that is `new_len` long already receives `lamports` and keeps
/// its length.
///
/// `from` is moved from by the System program when the System program
/// owns it. With `SYSTEM_ONLY` false, a `from` this program owns is
/// debited directly instead, and a program that never asks for that does
/// not carry the code for it.
///
/// It is handed the two accounts and nothing of the value that holds one
/// of them, and it does not depend on the layout: every growth of every
/// layout in a program, and every field a later revision adds, goes
/// through one of its two forms.
#[inline]
fn grow_released<const SYSTEM_ONLY: bool>(
    account: &AccountView<'_>,
    from: &AccountView<'_>,
    lamports: u64,
    new_len: usize,
    tagged: bool,
) -> crate::ProgramResult {
    if crate::context::same_record(from, account) {
        return Err(crate::ProgramError::InvalidArgument);
    }
    let old_len = account.data_len();
    let grows = new_len > old_len;
    // One sum and one transfer for both cases. Written as two paths, the
    // compiler keeps a copy of the transfer for each.
    let rent = if grows {
        crate::rent::added_rent_once(new_len - old_len)?
    } else {
        0
    };
    let Some(total) = lamports.checked_add(rent) else {
        return Err(crate::ProgramError::ArithmeticOverflow);
    };
    if SYSTEM_ONLY || from.owned_by(&crate::system::SYSTEM_PROGRAM_ID) {
        crate::cpi::invoke_system_transfer::<false>(from, account, total, &[])?;
    } else {
        crate::lamports::transfer_lamports(from, account, total)?;
    }
    if grows {
        extend_released(account, new_len, tagged)
    } else {
        Ok(())
    }
}

/// Set a longer length on an account whose hold is given up for the call.
/// For a layout that closes with a tag, put the tag last again: the byte
/// it left is the first of the fields the later revisions add, and reads
/// zero like the rest of what the account gained.
#[inline(always)]
fn extend_released(
    account: &AccountView<'_>,
    new_len: usize,
    tagged: bool,
) -> crate::ProgramResult {
    let old_len = account.data_len();
    resize_released(account, new_len)?;
    if tagged && old_len != 0 && new_len > old_len {
        // SAFETY: the resize succeeded, so the account's data is `new_len`
        // bytes long and both offsets are inside it. The hold on the
        // account is given up for this call, so no reference to its data
        // is alive.
        unsafe {
            let data = account.data_ptr_unchecked();
            *data.add(new_len - 1) = *data.add(old_len - 1);
            *data.add(old_len - 1) = 0;
        }
    }
    Ok(())
}

/// Abort: an account released with `lend_mut` could not be held again.
#[cold]
#[inline(never)]
fn hold_lost() -> ! {
    const MESSAGE: &str = "an account released with lend_mut came back borrowed, or no longer \
                           holds the layout it was held as";
    #[cfg(target_os = "solana")]
    // SAFETY: the pointer and length describe a static string, which is all
    // the syscall reads before it ends the transaction.
    unsafe {
        hopper_native::syscalls::sol_panic_(MESSAGE.as_ptr(), MESSAGE.len() as u64, 0, 0)
    }
    #[cfg(not(target_os = "solana"))]
    panic!("{MESSAGE}");
}

impl<'info, T: crate::layout::LayoutContract + crate::Pod> core::ops::Deref for StateMut<'info, T> {
    type Target = T;

    #[inline(always)]
    fn deref(&self) -> &T {
        &self.guard
    }
}

impl<'info, T: crate::layout::LayoutContract + crate::Pod> core::ops::DerefMut
    for StateMut<'info, T>
{
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut T {
        &mut self.guard
    }
}

/// Account that is expected to be *created* during this instruction.
///
/// `InitAccount<'info, T>` skips the layout-header check at validation
/// time (there's nothing to validate yet. the CPI hasn't run) but
/// otherwise behaves like `Account<'info, T>`. Hopper context lowering pairs it
/// with `#[account(init, payer = ..., space = ...)]` to emit the
/// `init_{field}()` lifecycle helper that actually performs the System Program
/// CPI.
///
/// It is the type for an account the handler does not write: the System
/// Program zero-fills what it allocates, and nothing is held or loaded. A
/// handler that writes the new account's first values declares the field
/// [`StateMut`] with the same `init` attributes and writes them in place.
#[repr(transparent)]
pub struct InitAccount<'info, T: crate::layout::LayoutContract + crate::Pod> {
    inner: &'info AccountView<'info>,
    _ty: PhantomData<T>,
}

impl<'info, T: crate::layout::LayoutContract + crate::Pod> Clone for InitAccount<'info, T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<'info, T: crate::layout::LayoutContract + crate::Pod> Copy for InitAccount<'info, T> {}

impl<'info, T: crate::layout::LayoutContract + crate::Pod> InitAccount<'info, T> {
    /// Wrap an `AccountView` slot that will be created + initialised
    /// by a lifecycle helper later in this instruction. Unsafe
    /// because no state invariants hold for the account at wrap time.
    #[inline(always)]
    ///
    /// # Safety
    ///
    /// Caller must uphold the invariants documented for this unsafe API before invoking it.
    pub unsafe fn new_unchecked(view: &'info AccountView<'info>) -> Self {
        Self {
            inner: view,
            _ty: PhantomData,
        }
    }

    /// The underlying account view.
    #[inline(always)]
    pub fn as_account(&self) -> &'info AccountView<'info> {
        self.inner
    }

    /// The account public key.
    #[inline(always)]
    pub fn key(&self) -> &Address {
        self.inner.address()
    }

    /// After `init_{field}()` has run, load the freshly-initialised
    /// layout for reads / writes. The caller is responsible for
    /// ordering this after the lifecycle helper.
    #[inline(always)]
    pub fn load_after_init(
        &self,
    ) -> Result<crate::borrow::RefMut<'_, T>, crate::error::ProgramError> {
        self.inner.load_mut::<T>()
    }

    /// Friendly alias for [`Self::load_after_init`].
    #[inline(always)]
    pub fn get_mut_after_init(
        &self,
    ) -> Result<crate::borrow::RefMut<'_, T>, crate::error::ProgramError> {
        self.load_after_init()
    }

    /// Anchor-compatible alias for [`Self::load_after_init`].
    #[inline(always)]
    pub fn load_init(&self) -> Result<crate::borrow::RefMut<'_, T>, crate::error::ProgramError> {
        self.load_after_init()
    }

    /// Mutably borrow the freshly-initialised layout for the duration of a closure.
    #[inline]
    pub fn with_mut_after_init<R, F>(&self, f: F) -> Result<R, crate::error::ProgramError>
    where
        F: FnOnce(&mut T) -> Result<R, crate::error::ProgramError>,
    {
        self.inner.with_mut::<T, R, F>(f)
    }
}

impl<'info, T: crate::layout::LayoutContract + crate::Pod> core::ops::Deref
    for InitAccount<'info, T>
{
    type Target = AccountView<'info>;

    #[inline(always)]
    fn deref(&self) -> &AccountView<'info> {
        self.inner
    }
}

/// Account with no role or layout validation.
///
/// Use this when a context needs a raw account in the `ctx.accounts.*`
/// facade while keeping the role explicit in the type signature. Add
/// field-level constraints such as `#[account(mut)]`, `owner = ...`, or
/// `address = ...` when the account must satisfy additional checks.
#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct UncheckedAccount<'info> {
    inner: &'info AccountView<'info>,
}

impl<'info> UncheckedAccount<'info> {
    /// Wrap without validation.
    #[inline(always)]
    ///
    /// # Safety
    ///
    /// Caller must ensure any required invariants are checked elsewhere.
    pub unsafe fn new_unchecked(view: &'info AccountView<'info>) -> Self {
        Self { inner: view }
    }

    /// Wrap without validation. This is intentionally explicit at the
    /// type level: `UncheckedAccount` means no role has been proven.
    #[inline(always)]
    pub fn new(view: &'info AccountView<'info>) -> Self {
        Self { inner: view }
    }

    /// The underlying account view.
    #[inline(always)]
    pub fn as_account(&self) -> &'info AccountView<'info> {
        self.inner
    }

    /// The account public key.
    #[inline(always)]
    pub fn key(&self) -> &Address {
        self.inner.address()
    }
}

impl<'info> core::ops::Deref for UncheckedAccount<'info> {
    type Target = AccountView<'info>;

    #[inline(always)]
    fn deref(&self) -> &AccountView<'info> {
        self.inner
    }
}

/// Account owned by the System Program.
#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct SystemAccount<'info> {
    inner: &'info AccountView<'info>,
}

impl<'info> SystemAccount<'info> {
    /// Wrap after verifying System Program ownership.
    #[inline]
    pub fn try_new(view: &'info AccountView<'info>) -> Result<Self, crate::error::ProgramError> {
        view.check_owned_by(&SystemId::ID)?;
        Ok(Self { inner: view })
    }

    /// Wrap an already-verified system-owned account.
    #[inline(always)]
    ///
    /// # Safety
    ///
    /// Caller must have verified the account is owned by the System Program.
    pub unsafe fn new_unchecked(view: &'info AccountView<'info>) -> Self {
        Self { inner: view }
    }

    /// The underlying account view.
    #[inline(always)]
    pub fn as_account(&self) -> &'info AccountView<'info> {
        self.inner
    }

    /// The account public key.
    #[inline(always)]
    pub fn key(&self) -> &Address {
        self.inner.address()
    }
}

impl<'info> core::ops::Deref for SystemAccount<'info> {
    type Target = AccountView<'info>;

    #[inline(always)]
    fn deref(&self) -> &AccountView<'info> {
        self.inner
    }
}

/// Account that must be a named program. `P: ProgramId` identifies
/// which program the account's address must equal.
///
/// ```ignore
/// pub system_program: Program<'info, SystemId>,
/// ```
#[repr(transparent)]
pub struct Program<'info, P: ProgramId> {
    inner: &'info AccountView<'info>,
    _ty: PhantomData<P>,
}

impl<'info, P: ProgramId> Clone for Program<'info, P> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<'info, P: ProgramId> Copy for Program<'info, P> {}

impl<'info, P: ProgramId> Program<'info, P> {
    /// Wrap an account already known to be the program `P`.
    ///
    /// # Safety
    ///
    /// The caller has checked that the account's address is `P::ID` and
    /// that the account is executable.
    #[inline(always)]
    pub unsafe fn new_unchecked(view: &'info AccountView<'info>) -> Self {
        Self {
            inner: view,
            _ty: PhantomData,
        }
    }

    /// Wrap with address-pin and executable-flag verification.
    #[inline]
    pub fn try_new(view: &'info AccountView<'info>) -> Result<Self, crate::error::ProgramError> {
        if view.address() != &P::ID {
            return Err(crate::error::ProgramError::IncorrectProgramId);
        }
        if !P::BUILTIN && !view.executable() {
            return Err(crate::error::ProgramError::InvalidAccountData);
        }
        Ok(Self {
            inner: view,
            _ty: PhantomData,
        })
    }

    #[inline(always)]
    pub fn as_account(&self) -> &'info AccountView<'info> {
        self.inner
    }

    /// The program account public key.
    #[inline(always)]
    pub fn key(&self) -> &Address {
        self.inner.address()
    }
}

impl<'info, P: ProgramId> core::ops::Deref for Program<'info, P> {
    type Target = AccountView<'info>;

    #[inline(always)]
    fn deref(&self) -> &AccountView<'info> {
        self.inner
    }
}

/// Compile-time owner/program set for generic interface wrappers.
///
/// Implement this on a zero-sized marker type when a program context accepts
/// one of several compatible programs. `Interface<'info, I>` validates an
/// executable program account by key against this set, while
/// `InterfaceAccount<'info, T>` validates account ownership through
/// `T::Interface`.
pub trait InterfaceSpec: 'static {
    /// Program IDs accepted by this interface.
    const IDS: &'static [Address];

    /// Whether `program_id` belongs to this interface.
    #[inline(always)]
    fn contains(program_id: &Address) -> bool {
        Self::IDS.iter().any(|candidate| candidate == program_id)
    }
}

/// Hopper layout whose owner may be any program in an interface set.
///
/// This is the generic counterpart to token-specific interface helpers.
/// Use it for Hopper-header layouts shared across compatible programs:
///
/// ```ignore
/// pub struct VaultPrograms;
/// impl InterfaceSpec for VaultPrograms {
///     const IDS: &'static [Address] = &[PROGRAM_A, PROGRAM_B];
/// }
///
/// impl InterfaceAccountLayout for SharedVault {
///     type Interface = VaultPrograms;
/// }
/// ```
pub trait InterfaceAccountLayout: crate::layout::LayoutContract {
    /// The owner/program set accepted for this layout.
    type Interface: InterfaceSpec;

    /// Validate this interface account's bytes after owner-set validation.
    ///
    /// Concrete Hopper layouts keep the default: validate and borrow through
    /// layout metadata checks (discriminator/version/layout id + required
    /// length) without requiring the owner to be the executing program. Marker
    /// interface layouts can override this to accept a bounded set of concrete
    /// layout variants while still using the same `InterfaceAccount` wrapper.
    #[inline]
    fn validate_interface_account(
        view: &AccountView<'_>,
    ) -> Result<(), crate::error::ProgramError> {
        let info = view
            .layout_info()
            .ok_or(crate::error::ProgramError::InvalidAccountData)?;
        if !info.matches::<Self>() {
            return Err(crate::error::ProgramError::InvalidAccountData);
        }
        if view.data_len() < Self::required_len() {
            return Err(crate::error::ProgramError::AccountDataTooSmall);
        }
        Ok(())
    }
}

/// Runtime resolver for marker interface account layouts.
///
/// Implement this for an `InterfaceAccountLayout` marker when one account slot
/// may legally hold several concrete Hopper layouts, for example a migration
/// reader that accepts `VaultV1` or `VaultV2`. The marker's
/// `validate_interface_account` should accept exactly the same variants that
/// `resolve` can return.
pub trait InterfaceAccountResolve: InterfaceAccountLayout {
    /// Borrowed resolved view returned by [`InterfaceAccount::resolve`].
    type Resolved<'a>
    where
        Self: 'a;

    /// Resolve the account bytes to a concrete borrowed variant.
    fn resolve<'a>(
        view: &'a AccountView<'a>,
    ) -> Result<Self::Resolved<'a>, crate::error::ProgramError>;
}

/// Executable program account whose key is one of an interface's program IDs.
#[repr(transparent)]
pub struct Interface<'info, I: InterfaceSpec> {
    inner: &'info AccountView<'info>,
    _ty: PhantomData<I>,
}

impl<'info, I: InterfaceSpec> Clone for Interface<'info, I> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<'info, I: InterfaceSpec> Copy for Interface<'info, I> {}

impl<'info, I: InterfaceSpec> Interface<'info, I> {
    /// Wrap an already-validated interface program account.
    #[inline(always)]
    ///
    /// # Safety
    ///
    /// Caller must have verified the account address is in `I::IDS` and the
    /// account is executable.
    pub unsafe fn new_unchecked(view: &'info AccountView<'info>) -> Self {
        Self {
            inner: view,
            _ty: PhantomData,
        }
    }

    /// Wrap after verifying address membership and executability.
    #[inline]
    pub fn try_new(view: &'info AccountView<'info>) -> Result<Self, crate::error::ProgramError> {
        if !I::contains(view.address()) {
            return Err(crate::error::ProgramError::IncorrectProgramId);
        }
        if !view.executable() {
            return Err(crate::error::ProgramError::InvalidAccountData);
        }
        Ok(Self {
            inner: view,
            _ty: PhantomData,
        })
    }

    /// The underlying account view.
    #[inline(always)]
    pub fn as_account(&self) -> &'info AccountView<'info> {
        self.inner
    }

    /// The selected program id.
    #[inline(always)]
    pub fn key(&self) -> &Address {
        self.inner.address()
    }
}

impl<'info, I: InterfaceSpec> core::ops::Deref for Interface<'info, I> {
    type Target = AccountView<'info>;

    #[inline(always)]
    fn deref(&self) -> &AccountView<'info> {
        self.inner
    }
}

/// Hopper-layout account owned by one of a declared interface's programs.
///
/// `InterfaceAccount<'info, T>` validates two things before binding:
/// account owner is in `T::Interface::IDS`, and the account bytes match
/// `T`'s Hopper layout header. Reads use `load_cross_program` so ownership is
/// intentionally decoupled from the executing program.
#[repr(transparent)]
pub struct InterfaceAccount<'info, T: InterfaceAccountLayout> {
    inner: &'info AccountView<'info>,
    _ty: PhantomData<T>,
}

impl<'info, T: InterfaceAccountLayout> Clone for InterfaceAccount<'info, T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<'info, T: InterfaceAccountLayout> Copy for InterfaceAccount<'info, T> {}

impl<'info, T: InterfaceAccountLayout> InterfaceAccount<'info, T> {
    #[inline(always)]
    fn revalidate(&self) -> Result<(), crate::error::ProgramError> {
        let owner = self.inner.read_owner();
        if !<T::Interface as InterfaceSpec>::contains(&owner) {
            return Err(crate::error::ProgramError::IncorrectProgramId);
        }
        T::validate_interface_account(self.inner)
    }

    /// Wrap an already-validated interface-owned layout account.
    #[inline(always)]
    ///
    /// # Safety
    ///
    /// Caller must have verified owner membership and layout identity.
    pub unsafe fn new_unchecked(view: &'info AccountView<'info>) -> Self {
        Self {
            inner: view,
            _ty: PhantomData,
        }
    }

    /// Wrap after verifying owner membership and layout identity.
    #[inline]
    pub fn try_new(view: &'info AccountView<'info>) -> Result<Self, crate::error::ProgramError> {
        let owner = view.read_owner();
        if !<T::Interface as InterfaceSpec>::contains(&owner) {
            return Err(crate::error::ProgramError::IncorrectProgramId);
        }
        T::validate_interface_account(view)?;
        Ok(Self {
            inner: view,
            _ty: PhantomData,
        })
    }

    /// The underlying account view.
    #[inline(always)]
    pub fn as_account(&self) -> &'info AccountView<'info> {
        self.inner
    }

    /// The account public key.
    #[inline(always)]
    pub fn key(&self) -> &Address {
        self.inner.address()
    }

    /// The owning program, copied out of the account header.
    #[inline(always)]
    pub fn owner(&self) -> Address {
        self.inner.read_owner()
    }

    /// Borrow the cross-program layout for reading.
    #[inline(always)]
    pub fn load(&self) -> Result<crate::borrow::Ref<'_, T>, crate::error::ProgramError>
    where
        T: crate::Pod,
    {
        self.revalidate()?;
        self.inner.load_cross_program::<T>()
    }

    /// Friendly alias for [`Self::load`].
    #[inline(always)]
    pub fn get(&self) -> Result<crate::borrow::Ref<'_, T>, crate::error::ProgramError>
    where
        T: crate::Pod,
    {
        self.load()
    }

    /// Borrow the cross-program layout for the duration of a closure.
    #[inline]
    pub fn with<R, F>(&self, f: F) -> Result<R, crate::error::ProgramError>
    where
        T: crate::Pod,
        F: FnOnce(&T) -> Result<R, crate::error::ProgramError>,
    {
        let account = self.load()?;
        f(&*account)
    }

    /// Borrow the account as another concrete layout in the same interface set.
    ///
    /// This is useful for marker interface accounts whose validation accepts a
    /// bounded set of compatible layouts. The associated-type equality keeps a
    /// caller from accidentally loading a layout governed by a different owner
    /// set.
    #[inline(always)]
    pub fn load_as<U>(&self) -> Result<crate::borrow::Ref<'_, U>, crate::error::ProgramError>
    where
        U: InterfaceAccountLayout<Interface = <T as InterfaceAccountLayout>::Interface>
            + crate::Pod,
    {
        self.revalidate()?;
        U::validate_interface_account(self.inner)?;
        self.inner.load_cross_program::<U>()
    }

    /// Friendly alias for [`Self::load_as`].
    #[inline(always)]
    pub fn get_as<U>(&self) -> Result<crate::borrow::Ref<'_, U>, crate::error::ProgramError>
    where
        U: InterfaceAccountLayout<Interface = <T as InterfaceAccountLayout>::Interface>
            + crate::Pod,
    {
        self.load_as::<U>()
    }

    /// Borrow another concrete interface layout for the duration of a closure.
    #[inline]
    pub fn with_as<U, R, F>(&self, f: F) -> Result<R, crate::error::ProgramError>
    where
        U: InterfaceAccountLayout<Interface = <T as InterfaceAccountLayout>::Interface>
            + crate::Pod,
        F: FnOnce(&U) -> Result<R, crate::error::ProgramError>,
    {
        let account = self.load_as::<U>()?;
        f(&*account)
    }

    /// Whether the current bytes match another concrete layout in the same
    /// interface set.
    #[inline(always)]
    pub fn is<U>(&self) -> bool
    where
        U: InterfaceAccountLayout<Interface = <T as InterfaceAccountLayout>::Interface>
            + crate::Pod,
    {
        self.revalidate().is_ok()
            && self
                .inner
                .layout_info()
                .is_some_and(|info| info.matches::<U>())
    }

    /// Resolve a marker interface account to one of its concrete variants.
    #[inline(always)]
    pub fn resolve(&self) -> Result<T::Resolved<'_>, crate::error::ProgramError>
    where
        T: InterfaceAccountResolve,
    {
        self.revalidate()?;
        T::resolve(self.inner)
    }
}

impl<'info, T: InterfaceAccountLayout> core::ops::Deref for InterfaceAccount<'info, T> {
    type Target = AccountView<'info>;

    #[inline(always)]
    fn deref(&self) -> &AccountView<'info> {
        self.inner
    }
}

/// Marker trait for a compile-time-known program ID.
///
/// Callers wire programs into Hopper contexts by implementing this on
/// a unit struct; the canonical names (`SystemId`, `TokenId`,
/// `AssociatedTokenId`, `Token2022Id`) are provided below for the
/// Solana programs most Hopper programs depend on.
pub trait ProgramId: 'static {
    const ID: Address;

    /// Whether the program is one of the runtime's builtins, whose account
    /// is executable on every cluster for as long as the address exists.
    /// `Program<'info, P>` then checks the address and does not read the
    /// executable flag, which cannot be clear. False for every program
    /// that is deployed, since a deployed program can be closed.
    const BUILTIN: bool = false;
}

/// Solana System Program.
pub struct SystemId;
impl ProgramId for SystemId {
    const ID: Address = Address::new_from_array([0u8; 32]);
    const BUILTIN: bool = true;
}

/// SPL Token, for `Program<'info, TokenId>`.
pub struct TokenId;
impl ProgramId for TokenId {
    const ID: Address = crate::token::TOKEN_PROGRAM_ID;
}

/// Token-2022, for `Program<'info, Token2022Id>`.
pub struct Token2022Id;
impl ProgramId for Token2022Id {
    const ID: Address = crate::token::TOKEN_2022_PROGRAM_ID;
}

/// Either token program, for `Interface<'info, TokenPrograms>`: the field
/// accepts SPL Token or Token-2022 and nothing else.
pub struct TokenPrograms;
impl InterfaceSpec for TokenPrograms {
    const IDS: &'static [Address] = &[
        crate::token::TOKEN_PROGRAM_ID,
        crate::token::TOKEN_2022_PROGRAM_ID,
    ];
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signer_wrapper_is_pointer_sized_zero_cost() {
        // `#[repr(transparent)]` guarantees the wrapper has the same
        // ABI as `&AccountView`. This test is a compile-time
        // assertion via `size_of`.
        assert_eq!(
            core::mem::size_of::<Signer<'static>>(),
            core::mem::size_of::<&'static AccountView<'static>>()
        );
    }

    #[test]
    fn system_program_id_is_all_zero() {
        let sys = SystemId::ID;
        assert_eq!(sys.as_array(), &[0u8; 32]);
    }
}

#[cfg(test)]
mod resolver_tests {
    use super::*;
    use crate::layout::{HopperHeader, LayoutContract};

    use hopper_native::{
        AccountView as NativeAccountView, Address as NativeAddress, RuntimeAccount, NOT_BORROWED,
    };

    const PROGRAM_A: Address = Address::new_from_array([0xA1; 32]);
    const PROGRAM_B: Address = Address::new_from_array([0xB2; 32]);
    const OTHER_PROGRAM: Address = Address::new_from_array([0xCC; 32]);

    struct VaultPrograms;
    impl InterfaceSpec for VaultPrograms {
        const IDS: &'static [Address] = &[PROGRAM_A, PROGRAM_B];
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    struct VaultV1 {
        balance: [u8; 8],
    }

    unsafe impl crate::Zeroable for VaultV1 {}
    unsafe impl crate::Pod for VaultV1 {}

    impl crate::field_map::FieldMap for VaultV1 {
        const FIELDS: &'static [crate::field_map::FieldInfo] = &[crate::field_map::FieldInfo::new(
            "balance",
            HopperHeader::SIZE,
            8,
        )];
    }

    impl LayoutContract for VaultV1 {
        const DISC: u8 = 11;
        const VERSION: u8 = 1;
        const LAYOUT_ID: [u8; 8] = [0x11; 8];
        const SIZE: usize = HopperHeader::SIZE + core::mem::size_of::<Self>();
    }

    impl InterfaceAccountLayout for VaultV1 {
        type Interface = VaultPrograms;
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    struct VaultV2 {
        balance: [u8; 8],
        bump: [u8; 8],
    }

    unsafe impl crate::Zeroable for VaultV2 {}
    unsafe impl crate::Pod for VaultV2 {}

    impl crate::field_map::FieldMap for VaultV2 {
        const FIELDS: &'static [crate::field_map::FieldInfo] = &[
            crate::field_map::FieldInfo::new("balance", HopperHeader::SIZE, 8),
            crate::field_map::FieldInfo::new("bump", HopperHeader::SIZE + 8, 8),
        ];
    }

    impl LayoutContract for VaultV2 {
        const DISC: u8 = 12;
        const VERSION: u8 = 2;
        const LAYOUT_ID: [u8; 8] = [0x22; 8];
        const SIZE: usize = HopperHeader::SIZE + core::mem::size_of::<Self>();
    }

    impl InterfaceAccountLayout for VaultV2 {
        type Interface = VaultPrograms;
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    struct AnyVault {
        _reserved: [u8; 1],
    }

    unsafe impl crate::Zeroable for AnyVault {}
    unsafe impl crate::Pod for AnyVault {}

    impl crate::field_map::FieldMap for AnyVault {
        const FIELDS: &'static [crate::field_map::FieldInfo] = &[];
    }

    impl LayoutContract for AnyVault {
        const DISC: u8 = 0;
        const VERSION: u8 = 0;
        const LAYOUT_ID: [u8; 8] = [0; 8];
        const SIZE: usize = HopperHeader::SIZE;
    }

    impl InterfaceAccountLayout for AnyVault {
        type Interface = VaultPrograms;

        fn validate_interface_account(
            view: &AccountView<'_>,
        ) -> Result<(), crate::error::ProgramError> {
            let data = view.try_borrow()?;
            if VaultV1::validate_header(&data).is_ok() || VaultV2::validate_header(&data).is_ok() {
                Ok(())
            } else {
                Err(crate::error::ProgramError::InvalidAccountData)
            }
        }
    }

    enum ResolvedVault<'a> {
        V1(crate::borrow::Ref<'a, VaultV1>),
        V2(crate::borrow::Ref<'a, VaultV2>),
    }

    impl InterfaceAccountResolve for AnyVault {
        type Resolved<'a> = ResolvedVault<'a>;

        fn resolve<'a>(
            view: &'a AccountView<'a>,
        ) -> Result<Self::Resolved<'a>, crate::error::ProgramError> {
            let info = view
                .layout_info()
                .ok_or(crate::error::ProgramError::AccountDataTooSmall)?;
            if info.matches::<VaultV1>() {
                return Ok(ResolvedVault::V1(view.load_cross_program::<VaultV1>()?));
            }
            if info.matches::<VaultV2>() {
                return Ok(ResolvedVault::V2(view.load_cross_program::<VaultV2>()?));
            }
            Err(crate::error::ProgramError::InvalidAccountData)
        }
    }

    fn make_account(
        total_data_len: usize,
        owner: Address,
    ) -> (std::vec::Vec<u64>, AccountView<'static>) {
        make_account_with_flag(total_data_len, owner, 1)
    }

    fn make_account_with_flag(
        total_data_len: usize,
        owner: Address,
        is_writable: u8,
    ) -> (std::vec::Vec<u64>, AccountView<'static>) {
        make_account_at([0x44; 32], total_data_len, owner, is_writable)
    }

    /// An account at `address`. Two accounts a test holds at once need two
    /// addresses: the host borrow registry tells accounts apart by address.
    fn make_account_at(
        address: [u8; 32],
        total_data_len: usize,
        owner: Address,
        is_writable: u8,
    ) -> (std::vec::Vec<u64>, AccountView<'static>) {
        let mut backing = std::vec![0u64; (RuntimeAccount::SIZE + total_data_len).div_ceil(8)];
        let raw = backing.as_mut_ptr() as *mut RuntimeAccount;
        // SAFETY: The test owns `backing`, writes one RuntimeAccount header,
        // and keeps the buffer alive for the returned AccountView.
        unsafe {
            raw.write(RuntimeAccount {
                borrow_state: NOT_BORROWED,
                is_signer: 1,
                is_writable,
                executable: 0,
                resize_delta: 0,
                address: NativeAddress::new_from_array(address),
                owner: NativeAddress::new_from_array(*owner.as_array()),
                lamports: 42,
                data_len: total_data_len as u64,
            });
        }
        // SAFETY: `raw` points to the RuntimeAccount header initialized above.
        let backend = unsafe { NativeAccountView::new_unchecked(raw) };
        (backing, AccountView::from_backend(backend))
    }

    #[test]
    fn bound_account_checks_the_current_layout_on_each_borrow() {
        let (_backing, account) = make_account(VaultV2::SIZE, PROGRAM_A);
        crate::layout::init_header::<VaultV1>(&mut account.try_borrow_mut().unwrap()).unwrap();
        let bound = Account::<VaultV1>::try_new(&account, &PROGRAM_A).unwrap();
        bound.get_mut().unwrap().balance = 27u64.to_le_bytes();
        assert_eq!(bound.get().unwrap().balance, 27u64.to_le_bytes());

        // Migrate in place. The allocation is large enough for either type.
        crate::layout::init_header::<VaultV2>(&mut account.try_borrow_mut().unwrap()).unwrap();
        assert!(matches!(
            bound.get(),
            Err(crate::ProgramError::InvalidAccountData)
        ));
        assert!(matches!(
            bound.get_mut(),
            Err(crate::ProgramError::InvalidAccountData)
        ));
        assert!(account.load_validated::<VaultV1>().is_err());
        assert!(account.load_mut_validated::<VaultV1>().is_err());
        assert!(account.load::<VaultV2>().is_ok());
    }

    fn stamped_vault(is_writable: u8) -> (std::vec::Vec<u64>, AccountView<'static>) {
        let (backing, account) = make_account_with_flag(VaultV1::SIZE, PROGRAM_A, is_writable);
        crate::layout::init_header::<VaultV1>(&mut account.try_borrow_mut_ungated().unwrap())
            .unwrap();
        (backing, account)
    }

    #[test]
    fn held_state_reads_in_place_and_refuses_every_change_to_the_account() {
        let (_backing, account) = stamped_vault(1);
        account.load_mut::<VaultV1>().unwrap().balance = 9u64.to_le_bytes();

        // The owner and the layout are checked before anything is held.
        assert!(State::<VaultV1>::try_new(&account, &OTHER_PROGRAM).is_err());
        assert!(State::<VaultV2>::try_new(&account, &PROGRAM_A).is_err());
        assert!(account.check_borrow_mut().is_ok());

        {
            let held = State::<VaultV1>::try_new(&account, &PROGRAM_A).unwrap();
            assert_eq!(held.balance, 9u64.to_le_bytes());
            assert_eq!(held.address(), account.address());
            assert_eq!(held.key(), account.address());
            assert_eq!(held.lamports(), 42);
            assert!(core::ptr::eq(held.as_account(), &account));

            // Readers share, and a CPI may name the account read-only.
            let second = State::<VaultV1>::try_new(&account, &PROGRAM_A).unwrap();
            assert_eq!(second.balance, held.balance);
            assert!(account.load::<VaultV1>().is_ok());
            assert!(account.check_borrow().is_ok());

            // Nothing may write, resize or close it while it is held.
            assert!(account.load_mut::<VaultV1>().is_err());
            assert!(StateMut::<VaultV1>::try_new(&account, &PROGRAM_A).is_err());
            assert_eq!(
                account.check_borrow_mut(),
                Err(crate::ProgramError::AccountBorrowFailed)
            );
            assert_eq!(
                account.resize(VaultV2::SIZE),
                Err(crate::ProgramError::AccountBorrowFailed)
            );
            assert_eq!(
                account.close(),
                Err(crate::ProgramError::AccountBorrowFailed)
            );
        }
        assert!(account.check_borrow_mut().is_ok());
    }

    /// A layout that declares seeds: eight bytes of fields, then the block
    /// with a 32-byte seed and the bump.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Tally {
        count: [u8; 8],
    }
    // SAFETY: repr(C), one byte-array field, every bit pattern valid,
    // align 1, no padding.
    unsafe impl crate::Zeroable for Tally {}
    // SAFETY: as above.
    unsafe impl crate::Pod for Tally {}
    impl crate::field_map::FieldMap for Tally {
        const FIELDS: &'static [crate::field_map::FieldInfo] = &[];
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct TallySeeds {
        owner: [u8; 32],
        bump: u8,
    }
    // SAFETY: repr(C), byte-array and byte fields, every bit pattern valid,
    // align 1, no padding.
    unsafe impl crate::Zeroable for TallySeeds {}
    // SAFETY: as above.
    unsafe impl crate::Pod for TallySeeds {}

    const TALLY_BLOCK: usize = HopperHeader::SIZE + 8;
    // SAFETY: `TallySeeds` is 33 bytes of alignment 1 ending in the bump,
    // the block ends at `Tally::SIZE`, starts where the 8 bytes of fields
    // end, and the one stored part is its first 32 bytes.
    unsafe impl crate::layout::StoredSeeds for Tally {
        type Seeds = TallySeeds;
        const SEEDS_OFFSET: usize = TALLY_BLOCK;
        const CANONICAL_BUMP: bool = true;
        const PARTS: &'static [crate::layout::SeedPart] = &[
            crate::layout::SeedPart::Fixed(b"tally"),
            crate::layout::SeedPart::Stored {
                offset: TALLY_BLOCK,
                len: 32,
            },
        ];
    }
    impl LayoutContract for Tally {
        const DISC: u8 = crate::layout::SEEDED_DISC;
        const VERSION: u8 = 1;
        const LAYOUT_ID: [u8; 8] = [0x7a; 8];
        const SIZE: usize = TALLY_BLOCK + 33;
        const SEED_PARTS: &'static [crate::layout::SeedPart] =
            <Tally as crate::layout::StoredSeeds>::PARTS;
        const SEED_BLOCK: (usize, usize) = (TALLY_BLOCK, 33);
    }

    /// An account as `init` leaves it for `owner`: header, zeroed fields,
    /// the seed and the bump in the block.
    fn tally_of(owner: u8, count: u64) -> (std::vec::Vec<u64>, AccountView<'static>) {
        let (backing, account) = make_account_at([0x50 + owner; 32], Tally::SIZE, PROGRAM_A, 1);
        {
            let mut data = account.try_borrow_mut_ungated().unwrap();
            crate::layout::write_header_with_epoch(
                &mut data,
                Tally::DISC,
                Tally::VERSION,
                &Tally::LAYOUT_ID,
                Tally::SCHEMA_EPOCH,
            )
            .unwrap();
            data[16..24].copy_from_slice(&count.to_le_bytes());
            data[TALLY_BLOCK..TALLY_BLOCK + 32].copy_from_slice(&[owner; 32]);
            data[TALLY_BLOCK + 32] = 250 + owner;
        }
        (backing, account)
    }

    /// The seeds an account was created at are read through `seeds()`. The
    /// layout struct ends where the block starts, so assigning or swapping
    /// whole states moves the fields and leaves each account its own seeds.
    #[test]
    fn a_mutable_hold_reads_the_seed_block_and_cannot_reach_it() {
        let (_a, first) = tally_of(1, 10);
        let (_b, second) = tally_of(2, 20);
        let mut held_first = StateMut::<Tally>::try_new(&first, &PROGRAM_A).unwrap();
        let mut held_second = StateMut::<Tally>::try_new(&second, &PROGRAM_A).unwrap();

        assert_eq!(held_first.seeds().unwrap().owner, [1; 32]);
        assert_eq!(held_first.seeds().unwrap().bump, 251);
        assert_eq!(held_second.seeds().unwrap().owner, [2; 32]);
        assert_eq!(held_second.seeds().unwrap().bump, 252);

        // Everything safe code can do to the two states as wholes.
        core::mem::swap(&mut *held_first, &mut *held_second);
        assert_eq!(held_first.count, 20u64.to_le_bytes());
        assert_eq!(held_second.count, 10u64.to_le_bytes());
        *held_first = *held_second;
        assert_eq!(held_first.count, 10u64.to_le_bytes());

        // Each account still stores the seeds of its own address.
        assert_eq!(held_first.seeds().unwrap().owner, [1; 32]);
        assert_eq!(held_first.seeds().unwrap().bump, 251);
        assert_eq!(held_second.seeds().unwrap().owner, [2; 32]);
        assert_eq!(held_second.seeds().unwrap().bump, 252);
        drop(held_first);
        drop(held_second);

        let data = first.try_borrow().unwrap();
        assert_eq!(&data[TALLY_BLOCK..TALLY_BLOCK + 32], &[1; 32]);
        assert_eq!(data[TALLY_BLOCK + 32], 251);
    }

    /// The same read through an account that is not held, as a guard, and
    /// through a shared hold. A scoped mutable borrow covers the fields only.
    #[test]
    fn the_seed_block_is_read_through_every_typed_wrapper() {
        let (_backing, account) = tally_of(3, 7);

        let bound = Account::<Tally>::try_new(&account, &PROGRAM_A).unwrap();
        {
            let seeds = bound.seeds().unwrap();
            assert_eq!(seeds.owner, [3; 32]);
            assert_eq!(seeds.bump, 253);
            // A shared borrow is held while the guard lives.
            assert!(bound.get_mut().is_err());
        }
        {
            let mut fields = bound.get_mut().unwrap();
            *fields = Tally { count: [0xFF; 8] };
            // The block cannot be read under a mutable borrow of the data.
            assert!(bound.seeds().is_err());
        }
        assert_eq!(bound.seeds().unwrap().owner, [3; 32]);
        assert_eq!(bound.seeds().unwrap().bump, 253);

        let held = State::<Tally>::try_new(&account, &PROGRAM_A).unwrap();
        assert_eq!(held.seeds().unwrap().owner, [3; 32]);
        assert_eq!(held.count, [0xFF; 8]);
    }

    /// An account that is not this layout, or is too short to hold the
    /// block, has no seeds to read.
    #[test]
    fn stored_seeds_are_read_only_from_an_account_of_the_layout() {
        let (_backing, vault) = stamped_vault(1);
        assert!(vault.stored_seeds::<Tally>().is_err());

        let (_short, short) = make_account(Tally::SIZE - 1, PROGRAM_A);
        {
            let mut data = short.try_borrow_mut_ungated().unwrap();
            crate::layout::write_header_with_epoch(
                &mut data,
                Tally::DISC,
                Tally::VERSION,
                &Tally::LAYOUT_ID,
                Tally::SCHEMA_EPOCH,
            )
            .unwrap();
        }
        assert!(short.stored_seeds::<Tally>().is_err());
        assert!(StateMut::<Tally>::try_new(&short, &PROGRAM_A).is_err());
    }

    /// The bump is the last byte of the layout, so a truncation that reaches
    /// the block takes it first. An account whose block was cut off and grew
    /// back with zeros still has its header, and its seeds are refused
    /// through every wrapper instead of being read as zeros.
    #[test]
    fn a_seed_block_that_was_cut_off_and_grew_back_is_refused() {
        for cut in [
            TALLY_BLOCK,
            TALLY_BLOCK + 1,
            TALLY_BLOCK + 31,
            TALLY_BLOCK + 32,
        ] {
            let (_backing, account) = tally_of(4, 1);
            account.try_borrow_mut_ungated().unwrap()[cut..].fill(0);

            assert!(matches!(
                account.stored_seeds::<Tally>(),
                Err(crate::ProgramError::InvalidSeeds)
            ));
            let bound = Account::<Tally>::try_new(&account, &PROGRAM_A).unwrap();
            assert!(matches!(
                bound.seeds(),
                Err(crate::ProgramError::InvalidSeeds)
            ));
            {
                let held = State::<Tally>::try_new(&account, &PROGRAM_A).unwrap();
                assert!(matches!(
                    held.seeds(),
                    Err(crate::ProgramError::InvalidSeeds)
                ));
            }
            let held = StateMut::<Tally>::try_new(&account, &PROGRAM_A).unwrap();
            assert!(matches!(
                held.seeds(),
                Err(crate::ProgramError::InvalidSeeds)
            ));
        }
    }

    /// The routes that would bring a cut-off bump back around seeds that
    /// were cleared in between: shrink to the block, grow to one byte short
    /// with a zero-fill, then grow the last byte without one. A shrink
    /// zeroes what it cuts off, so the bump is gone when the byte returns,
    /// and the seeds are refused.
    #[test]
    fn a_bump_that_was_cut_off_does_not_come_back() {
        for raw_shrink in [false, true] {
            let (_backing, account) = tally_of(5, 1);
            if raw_shrink {
                account.resize_raw(TALLY_BLOCK).unwrap();
            } else {
                account.resize(TALLY_BLOCK).unwrap();
            }
            account.resize(Tally::SIZE - 1).unwrap();
            account.resize_raw(Tally::SIZE).unwrap();
            assert_eq!(
                account.try_borrow().unwrap()[TALLY_BLOCK..],
                [0u8; 33],
                "raw shrink: {raw_shrink}"
            );
            assert!(matches!(
                account.stored_seeds::<Tally>(),
                Err(crate::ProgramError::InvalidSeeds)
            ));
        }

        // The same with the seeds cleared by `zero_appended` under a length
        // that reaches into the block.
        let (_backing, account) = tally_of(3, 1);
        account.resize(Tally::SIZE - 1).unwrap();
        account.zero_appended(TALLY_BLOCK).unwrap();
        account.resize_raw(Tally::SIZE).unwrap();
        assert!(matches!(
            account.stored_seeds::<Tally>(),
            Err(crate::ProgramError::InvalidSeeds)
        ));
        assert!(matches!(
            Account::<Tally>::try_new(&account, &PROGRAM_A)
                .unwrap()
                .seeds(),
            Err(crate::ProgramError::InvalidSeeds)
        ));
    }

    #[test]
    fn held_state_mut_writes_in_place_and_admits_no_second_borrow() {
        let (_backing, account) = stamped_vault(1);

        assert!(StateMut::<VaultV1>::try_new(&account, &OTHER_PROGRAM).is_err());
        assert!(StateMut::<VaultV2>::try_new(&account, &PROGRAM_A).is_err());
        assert!(account.check_borrow_mut().is_ok());

        {
            let mut held = StateMut::<VaultV1>::try_new(&account, &PROGRAM_A).unwrap();
            held.balance = 31u64.to_le_bytes();
            assert_eq!(held.balance, 31u64.to_le_bytes());
            assert_eq!(held.address(), account.address());
            assert_eq!(held.key(), account.address());
            assert_eq!(held.lamports(), 42);
            assert!(core::ptr::eq(held.as_account(), &account));

            // No second borrow of any kind, so no CPI can name it either.
            assert!(account.load::<VaultV1>().is_err());
            assert!(account.load_mut::<VaultV1>().is_err());
            assert!(State::<VaultV1>::try_new(&account, &PROGRAM_A).is_err());
            assert!(StateMut::<VaultV1>::try_new(&account, &PROGRAM_A).is_err());
            assert_eq!(
                account.check_borrow(),
                Err(crate::ProgramError::AccountBorrowFailed)
            );
            assert_eq!(
                account.resize(VaultV2::SIZE),
                Err(crate::ProgramError::AccountBorrowFailed)
            );
            assert_eq!(
                account.close(),
                Err(crate::ProgramError::AccountBorrowFailed)
            );
        }

        // Dropping the value releases the account, and the write is in it.
        assert_eq!(
            account.load::<VaultV1>().unwrap().balance,
            31u64.to_le_bytes()
        );
        assert!(account.check_borrow_mut().is_ok());
    }

    #[test]
    fn state_mut_requires_the_writable_flag() {
        let (_backing, account) = stamped_vault(0);
        assert!(StateMut::<VaultV1>::try_new(&account, &PROGRAM_A).is_err());
        // Reading a read-only account is fine.
        assert!(State::<VaultV1>::try_new(&account, &PROGRAM_A).is_ok());
    }

    #[test]
    fn hold_validated_takes_the_borrow_a_checked_load_would() {
        let (_backing, account) = stamped_vault(1);

        account.check_loadable::<VaultV1>().unwrap();
        {
            // SAFETY: `check_loadable::<VaultV1>` passed on the line above
            // and nothing has touched the account since.
            let mut held = unsafe { StateMut::<VaultV1>::hold_validated(&account) }.unwrap();
            held.balance = 5u64.to_le_bytes();
            // SAFETY: as above; the write went through the typed view and
            // left the header alone. The call is refused before it projects.
            assert!(unsafe { State::<VaultV1>::hold_validated(&account) }.is_err());
            assert!(account.load::<VaultV1>().is_err());
        }

        account.check_loadable::<VaultV1>().unwrap();
        {
            // SAFETY: `check_loadable::<VaultV1>` passed on the line above
            // and nothing has touched the account since.
            let first = unsafe { State::<VaultV1>::hold_validated(&account) }.unwrap();
            // SAFETY: as above; a shared hold changes no account data.
            let second = unsafe { State::<VaultV1>::hold_validated(&account) }.unwrap();
            assert_eq!(first.balance, 5u64.to_le_bytes());
            assert_eq!(second.balance, 5u64.to_le_bytes());
            // SAFETY: as above. The call is refused before it projects.
            assert!(unsafe { StateMut::<VaultV1>::hold_validated(&account) }.is_err());
        }
        assert!(account.check_borrow_mut().is_ok());
    }

    #[test]
    fn a_created_account_is_held_like_a_validated_one() {
        // What the generated creation leaves behind: the layout's length
        // under this program, with the header written.
        let (_backing, account) = stamped_vault(1);
        {
            // SAFETY: `stamped_vault` wrote `VaultV1`'s header into
            // `VaultV1::SIZE` bytes owned by `PROGRAM_A` on the line above,
            // so the account holds a loadable `VaultV1`, and nothing has
            // touched it since.
            let mut held = unsafe { StateMut::<VaultV1>::hold_created(&account) }.unwrap();
            held.balance = 11u64.to_le_bytes();
            // An exclusive hold like any other: nothing else gets in.
            assert!(account.load::<VaultV1>().is_err());
            assert_eq!(
                account.check_borrow_mut(),
                Err(crate::ProgramError::AccountBorrowFailed)
            );
        }
        // Dropping it releases the account, and the first values are in it.
        assert_eq!(
            account.load::<VaultV1>().unwrap().balance,
            11u64.to_le_bytes()
        );

        // An account something already borrows is refused, as any hold is.
        let reader = account.load::<VaultV1>().unwrap();
        // SAFETY: as above. The call is refused before it projects.
        assert!(unsafe { StateMut::<VaultV1>::hold_created(&account) }.is_err());
        drop(reader);
        assert!(account.check_borrow_mut().is_ok());
    }

    #[test]
    fn the_fused_check_tells_a_read_only_account_from_a_borrowed_one() {
        let (_backing, read_only) = stamped_vault(0);
        assert_eq!(
            read_only.check_writable_unborrowed(),
            Err(crate::ProgramError::Immutable)
        );

        let (_backing, account) = stamped_vault(1);
        assert_eq!(account.check_writable_unborrowed(), Ok(()));
        // SAFETY: the line above found nothing borrowing the account.
        assert_eq!(
            unsafe { account.check_loadable_unborrowed::<VaultV1>() },
            Ok(())
        );
        // SAFETY: as above. Another layout is refused by its header, the
        // same answer `check_loadable` gives.
        assert_eq!(
            unsafe { account.check_loadable_unborrowed::<VaultV2>() },
            account.check_loadable::<VaultV2>()
        );
        assert!(account.check_loadable::<VaultV2>().is_err());

        {
            let _reader = account.load::<VaultV1>().unwrap();
            assert_eq!(
                account.check_writable_unborrowed(),
                Err(crate::ProgramError::AccountBorrowFailed)
            );
        }
        {
            let _writer = account.load_mut::<VaultV1>().unwrap();
            assert_eq!(
                account.check_writable_unborrowed(),
                Err(crate::ProgramError::AccountBorrowFailed)
            );
        }
        // Released again, it passes again.
        assert_eq!(account.check_writable_unborrowed(), Ok(()));

        // An account too short for the layout is refused before any field
        // of it could be read.
        let (_backing, short) = make_account_at([0x45; 32], 8, PROGRAM_A, 1);
        assert_eq!(short.check_writable_unborrowed(), Ok(()));
        // SAFETY: the line above found nothing borrowing the account.
        assert!(unsafe { short.check_loadable_unborrowed::<VaultV1>() }.is_err());
    }

    #[test]
    fn lend_admits_a_read_only_cpi_and_nothing_else() {
        let (_backing, account) = stamped_vault(1);
        let mut held = StateMut::<VaultV1>::try_new(&account, &PROGRAM_A).unwrap();
        held.balance = 7u64.to_le_bytes();

        let seen = held.lend(|view, state| {
            assert!(core::ptr::eq(view, &account));
            assert_eq!(state.balance, 7u64.to_le_bytes());
            // The test a CPI runs on a read-only account passes.
            assert!(view.check_borrow().is_ok());
            // The test it runs on a writable account does not.
            assert_eq!(
                view.check_borrow_mut(),
                Err(crate::ProgramError::AccountBorrowFailed)
            );
            // No borrow of either kind can be added, through any view.
            assert!(view.load::<VaultV1>().is_err());
            assert!(view.load_mut::<VaultV1>().is_err());
            assert!(view.try_borrow().is_err());
            assert!(State::<VaultV1>::try_new(view, &PROGRAM_A).is_err());
            assert!(StateMut::<VaultV1>::try_new(view, &PROGRAM_A).is_err());
            assert_eq!(
                view.resize(VaultV2::SIZE),
                Err(crate::ProgramError::AccountBorrowFailed)
            );
            assert_eq!(view.close(), Err(crate::ProgramError::AccountBorrowFailed));
            u64::from_le_bytes(state.balance) + 2
        });
        assert_eq!(seen, 9);

        // The hold is exclusive again, with no second check and no gap.
        assert_eq!(
            account.check_borrow(),
            Err(crate::ProgramError::AccountBorrowFailed)
        );
        held.balance = 8u64.to_le_bytes();
        // Lending twice in a row works the same.
        assert_eq!(held.lend(|_, state| state.balance), 8u64.to_le_bytes());
        drop(held);
        assert!(account.check_borrow_mut().is_ok());
        assert_eq!(
            account.load::<VaultV1>().unwrap().balance,
            8u64.to_le_bytes()
        );
    }

    #[test]
    fn a_scoped_hold_is_an_ordinary_one_off_chain() {
        // On chain a scoped hold is never given back by a drop. Off chain
        // the scope is ignored, so a test can pass the account to a second
        // call.
        let (_backing, account) = stamped_vault(1);
        {
            let mut held = StateMut::<VaultV1>::try_new(&account, &PROGRAM_A)
                .unwrap()
                .__hopper_scoped(true);
            held.balance = 3u64.to_le_bytes();
            assert_eq!(
                account.check_borrow(),
                Err(crate::ProgramError::AccountBorrowFailed)
            );
            // Lending and taking back work the same on a scoped hold.
            assert_eq!(held.lend(|_, state| state.balance), 3u64.to_le_bytes());
            assert_eq!(
                account.check_borrow(),
                Err(crate::ProgramError::AccountBorrowFailed)
            );
        }
        assert!(account.check_borrow_mut().is_ok());
        {
            let reader = State::<VaultV1>::try_new(&account, &PROGRAM_A)
                .unwrap()
                .__hopper_scoped(true);
            assert_eq!(reader.balance, 3u64.to_le_bytes());
            assert_eq!(
                account.check_borrow_mut(),
                Err(crate::ProgramError::AccountBorrowFailed)
            );
        }
        assert!(account.check_borrow_mut().is_ok());

        // `release` gives the account back at once, whatever the scope.
        let held = StateMut::<VaultV1>::try_new(&account, &PROGRAM_A)
            .unwrap()
            .__hopper_scoped(true);
        let released = held.release();
        assert!(released.check_borrow_mut().is_ok());
        assert_eq!(
            released.load::<VaultV1>().unwrap().balance,
            3u64.to_le_bytes()
        );
    }

    #[test]
    fn releasing_a_hold_makes_its_original_record_borrowable() {
        let (_backing, account) = stamped_vault(1);
        let mut held = StateMut::<VaultV1>::try_new(&account, &PROGRAM_A).unwrap();
        held.balance = 19u64.to_le_bytes();
        assert_eq!(
            account.check_borrow(),
            Err(crate::ProgramError::AccountBorrowFailed)
        );
        let released = held.release();
        assert!(core::ptr::eq(released, &account));
        assert_eq!(
            released.load_mut::<VaultV1>().unwrap().balance,
            19u64.to_le_bytes()
        );
    }

    #[test]
    fn held_system_transfer_preserves_layout_and_reclaims_on_refusal() {
        let (_backing, account) = stamped_vault(1);
        let (_source_backing, source) =
            make_account_at([0x45; 32], 0, crate::system::SYSTEM_PROGRAM_ID, 1);
        let (_readonly_backing, readonly) =
            make_account_at([0x46; 32], 0, crate::system::SYSTEM_PROGRAM_ID, 0);
        let mut held = StateMut::<VaultV1>::try_new(&account, &PROGRAM_A).unwrap();
        held.balance = 91u64.to_le_bytes();

        held.receive_system_transfer(&source, 7).unwrap();
        assert_eq!((source.lamports(), held.lamports()), (35, 49));
        assert_eq!(held.balance, 91u64.to_le_bytes());

        assert_eq!(
            held.receive_system_transfer(&source, 36),
            Err(crate::ProgramError::InsufficientFunds)
        );
        assert_eq!(
            held.receive_system_transfer(&readonly, 1),
            Err(crate::ProgramError::Immutable)
        );
        assert_eq!(
            held.receive_system_transfer(&account, 1),
            Err(crate::ProgramError::AccountBorrowFailed)
        );
        {
            let _guard = source.try_borrow().unwrap();
            assert_eq!(
                held.receive_system_transfer(&source, 1),
                Err(crate::ProgramError::AccountBorrowFailed)
            );
        }

        // All four refusals leave the original borrow and layout intact.
        assert_eq!((source.lamports(), held.lamports()), (35, 49));
        assert_eq!(held.balance, 91u64.to_le_bytes());
        assert_eq!(
            account.check_borrow_mut(),
            Err(crate::ProgramError::AccountBorrowFailed)
        );
        held.receive_system_transfer(&source, 5).unwrap();
        held.balance = 103u64.to_le_bytes();
        drop(held);
        assert!(account.check_borrow_mut().is_ok());
        assert_eq!(account.read_owner(), PROGRAM_A);
        assert_eq!(account.data_len(), VaultV1::SIZE);
        assert_eq!(
            account.load::<VaultV1>().unwrap().balance,
            103u64.to_le_bytes()
        );
        assert_eq!((source.lamports(), account.lamports()), (30, 54));
    }

    #[test]
    fn held_system_transfer_respects_live_delegation_policy() {
        use crate::write_policy::{install_lamport_gate, WritePolicy, WriteRange};

        let (_backing, account) = stamped_vault(1);
        let (_source_backing, source) =
            make_account_at([0x45; 32], 0, crate::system::SYSTEM_PROGRAM_ID, 1);
        let views = [source, account];
        let mut held = StateMut::<VaultV1>::try_new(&views[1], &PROGRAM_A).unwrap();

        // A held destination still needs lamport authority. In the guarded
        // profile grant both data ranges so only its balance is restricted.
        const DATA: &[WriteRange] = &[WriteRange::whole_account(0), WriteRange::whole_account(1)];
        static POLICY: WritePolicy = WritePolicy::with_lamports(
            if crate::write_policy::RAW_SURFACES_GUARDED {
                DATA
            } else {
                &[]
            },
            &[0],
        );
        {
            let _gate = install_lamport_gate(&views, &POLICY);
            assert!(held.receive_system_transfer(&views[0], 7).is_err());
            assert_eq!((views[0].lamports(), held.lamports()), (42, 42));
            assert_eq!(
                views[1].check_borrow_mut(),
                Err(crate::ProgramError::AccountBorrowFailed)
            );
        }
        held.receive_system_transfer(&views[0], 7).unwrap();
        assert_eq!((views[0].lamports(), held.lamports()), (35, 49));
    }

    #[test]
    fn system_transfer_requires_only_lamport_permission() {
        use crate::write_policy::{install_lamport_gate, write_policy_violation, WritePolicy};

        let (_backing, account) = stamped_vault(1);
        let (_source_backing, source) =
            make_account_at([0x45; 32], 0, crate::system::SYSTEM_PROGRAM_ID, 1);
        let views = [source, account];
        let mut held = StateMut::<VaultV1>::try_new(&views[1], &PROGRAM_A).unwrap();
        held.balance = 91u64.to_le_bytes();

        static BOTH: WritePolicy = WritePolicy::with_lamports(&[], &[0, 1]);
        static SOURCE: WritePolicy = WritePolicy::with_lamports(&[], &[0]);
        static DESTINATION: WritePolicy = WritePolicy::with_lamports(&[], &[1]);

        {
            let _gate = install_lamport_gate(&views, &BOTH);
            held.receive_system_transfer(&views[0], 7).unwrap();
            assert_eq!((views[0].lamports(), held.lamports()), (35, 49));
            assert_eq!(held.balance, 91u64.to_le_bytes());

            let metas = [
                crate::instruction::InstructionAccount::writable_signer(views[0].address()),
                crate::instruction::InstructionAccount::writable(views[1].address()),
            ];
            let data = crate::system::encoders::encode_transfer(1);
            let instruction = crate::instruction::InstructionView {
                program_id: &crate::system::SYSTEM_PROGRAM_ID,
                accounts: &metas,
                data: &data,
            };
            assert_eq!(
                held.lend_mut(|to| crate::cpi::invoke(&instruction, &[&views[0], to])),
                Err(write_policy_violation(0))
            );
            assert_eq!((views[0].lamports(), held.lamports()), (35, 49));
        }
        for (policy, denied) in [(&SOURCE, 1), (&DESTINATION, 0)] {
            let _gate = install_lamport_gate(&views, policy);
            assert_eq!(
                held.receive_system_transfer(&views[0], 1),
                Err(write_policy_violation(denied))
            );
            assert_eq!((views[0].lamports(), held.lamports()), (35, 49));
            assert_eq!(held.balance, 91u64.to_le_bytes());
            assert_eq!(
                views[1].check_borrow_mut(),
                Err(crate::ProgramError::AccountBorrowFailed)
            );
        }
        drop(held);
        assert_eq!(
            views[1].load::<VaultV1>().unwrap().balance,
            91u64.to_le_bytes()
        );
    }

    #[test]
    fn lend_mut_releases_for_a_writable_cpi_and_holds_again() {
        let (_backing, account) = stamped_vault(1);
        let mut held = StateMut::<VaultV1>::try_new(&account, &PROGRAM_A).unwrap();
        held.balance = 1u64.to_le_bytes();

        let credited = held.lend_mut(|view| {
            // The test a CPI runs on a writable account passes.
            assert!(view.check_borrow_mut().is_ok());
            // What a callee may do: credit the account, and when it is this
            // program, write its data under a borrow it gives back.
            view.set_lamports(view.lamports() + 58).unwrap();
            view.load_mut::<VaultV1>().unwrap().balance = 99u64.to_le_bytes();
            58u64
        });
        assert_eq!(credited, 58);

        assert_eq!(
            account.check_borrow(),
            Err(crate::ProgramError::AccountBorrowFailed)
        );
        assert_eq!(held.balance, 99u64.to_le_bytes());
        assert_eq!(held.lamports(), 100);
        held.balance = 100u64.to_le_bytes();
        drop(held);
        assert!(account.check_borrow_mut().is_ok());
        assert_eq!(
            account.load::<VaultV1>().unwrap().balance,
            100u64.to_le_bytes()
        );
    }

    #[test]
    fn a_borrow_that_outlives_lend_mut_ends_the_instruction_and_stays_intact() {
        let (_backing, account) = stamped_vault(1);
        let mut stash = None;
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut held = StateMut::<VaultV1>::try_new(&account, &PROGRAM_A).unwrap();
            held.lend_mut(|view| {
                stash = Some(view.load::<VaultV1>().unwrap());
            });
        }));
        assert!(outcome.is_err());

        // The lost hold released nothing: the borrow that displaced it still
        // stands, and ends when its own guard is dropped.
        assert!(account.check_borrow().is_ok());
        assert_eq!(
            account.check_borrow_mut(),
            Err(crate::ProgramError::AccountBorrowFailed)
        );
        assert!(account.load_mut::<VaultV1>().is_err());
        drop(stash);
        assert!(account.check_borrow_mut().is_ok());
        assert!(account.load_mut::<VaultV1>().is_ok());
    }

    #[test]
    #[should_panic(expected = "released with lend_mut")]
    fn lend_mut_ends_the_instruction_when_the_layout_is_gone() {
        let (_backing, account) = stamped_vault(1);
        let mut held = StateMut::<VaultV1>::try_new(&account, &PROGRAM_A).unwrap();
        held.lend_mut(|view| {
            let mut data = view.try_borrow_mut().unwrap();
            data[0] = !data[0];
        });
    }

    #[test]
    #[should_panic(expected = "released with lend_mut")]
    fn lend_mut_ends_the_instruction_when_the_owner_changed() {
        let (_backing, account) = stamped_vault(1);
        let mut held = StateMut::<VaultV1>::try_new(&account, &PROGRAM_A).unwrap();
        held.lend_mut(|view| {
            // SAFETY: the account is writable and not borrowed inside the
            // closure; the reassignment stands in for what a callee did.
            unsafe { view.assign(&OTHER_PROGRAM) };
        });
    }

    /// A stamped vault that is exactly its layout, with `room` more bytes
    /// allocated behind it for the account to grow into.
    fn stamped_vault_with_room(room: usize) -> (std::vec::Vec<u64>, AccountView<'static>) {
        let (backing, account) = make_account_with_flag(VaultV1::SIZE + room, PROGRAM_A, 1);
        crate::layout::init_header::<VaultV1>(&mut account.try_borrow_mut_ungated().unwrap())
            .unwrap();
        account.resize(VaultV1::SIZE).unwrap();
        (backing, account)
    }

    #[test]
    fn a_held_account_grows_and_shrinks_where_it_is() {
        let (_backing, account) = stamped_vault_with_room(64);
        let mut held = StateMut::<VaultV1>::try_new(&account, &PROGRAM_A).unwrap();
        held.balance = 7u64.to_le_bytes();
        assert_eq!(held.data_len(), VaultV1::SIZE);
        assert!(held.tail().is_empty());
        assert!(held.tail_mut().is_empty());
        assert!(held.tail_as::<[u8; 4]>().is_empty());

        held.resize(VaultV1::SIZE + 10).unwrap();
        assert_eq!(held.data_len(), VaultV1::SIZE + 10);
        // Still held, the value is where it was, and the new bytes are zero.
        assert_eq!(
            account.check_borrow(),
            Err(crate::ProgramError::AccountBorrowFailed)
        );
        assert_eq!(held.balance, 7u64.to_le_bytes());
        assert_eq!(held.tail(), &[0u8; 10]);

        held.tail_mut()
            .copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
        // Whole values only: ten bytes are two `[u8; 4]` and two left over.
        assert_eq!(held.tail_as::<[u8; 4]>(), &[[1, 2, 3, 4], [5, 6, 7, 8]]);
        held.tail_as_mut::<[u8; 4]>()[1] = [9; 4];
        assert_eq!(held.tail(), &[1, 2, 3, 4, 9, 9, 9, 9, 9, 10]);
        assert!(held.tail_as::<[u8; 16]>().is_empty());
        // Writing the tail left the layout alone, and the reverse.
        held.balance = 8u64.to_le_bytes();
        assert_eq!(held.tail()[..4], [1, 2, 3, 4]);

        // Bytes that leave and come back come back as zeros.
        held.resize(VaultV1::SIZE + 4).unwrap();
        assert_eq!(held.tail(), &[1, 2, 3, 4]);
        held.resize(VaultV1::SIZE + 8).unwrap();
        assert_eq!(held.tail(), &[1, 2, 3, 4, 0, 0, 0, 0]);

        // A length that would cut into the layout is refused whole.
        assert_eq!(
            held.resize(VaultV1::SIZE - 1),
            Err(crate::ProgramError::InvalidRealloc)
        );
        assert_eq!(held.resize(0), Err(crate::ProgramError::InvalidRealloc));
        assert_eq!(held.data_len(), VaultV1::SIZE + 8);
        assert_eq!(held.balance, 8u64.to_le_bytes());
        assert_eq!(
            account.check_borrow(),
            Err(crate::ProgramError::AccountBorrowFailed)
        );

        drop(held);
        assert!(account.check_borrow_mut().is_ok());
        assert_eq!(account.data_len(), VaultV1::SIZE + 8);
        assert_eq!(
            account.load::<VaultV1>().unwrap().balance,
            8u64.to_le_bytes()
        );
    }

    #[test]
    fn a_resize_settles_its_rent_with_the_payer() {
        let rent = |len: usize| crate::rent::minimum_balance_live(len).unwrap();
        let (_backing, account) = stamped_vault_with_room(64);
        account.set_lamports(rent(VaultV1::SIZE)).unwrap();
        // A payer this program owns is debited directly.
        let (_payer_backing, payer) = make_account_at([0x55; 32], 0, PROGRAM_A, 1);
        payer.set_lamports(10_000_000).unwrap();
        let pool = payer.lamports() + account.lamports();

        let mut held = StateMut::<VaultV1>::try_new(&account, &PROGRAM_A).unwrap();
        held.balance = 3u64.to_le_bytes();

        held.resize_paid_by(VaultV1::SIZE + 32, &payer).unwrap();
        assert_eq!(held.data_len(), VaultV1::SIZE + 32);
        assert_eq!(held.lamports(), rent(VaultV1::SIZE + 32));
        assert_eq!(payer.lamports() + held.lamports(), pool);

        // Shrinking sends back the rent of the bytes dropped, and no more.
        held.resize_paid_by(VaultV1::SIZE + 8, &payer).unwrap();
        assert_eq!(held.data_len(), VaultV1::SIZE + 8);
        assert_eq!(held.lamports(), rent(VaultV1::SIZE + 8));
        assert_eq!(payer.lamports() + held.lamports(), pool);

        // Lamports held beyond the rent are the account's own.
        account.set_lamports(account.lamports() + 500).unwrap();
        held.resize_paid_by(VaultV1::SIZE, &payer).unwrap();
        assert_eq!(held.lamports(), rent(VaultV1::SIZE) + 500);
        assert_eq!(payer.lamports() + held.lamports(), pool + 500);
        // An account that already holds the rent of its new length takes none.
        account.set_lamports(rent(VaultV1::SIZE + 64)).unwrap();
        let before = payer.lamports();
        held.resize_paid_by(VaultV1::SIZE + 16, &payer).unwrap();
        assert_eq!(payer.lamports(), before);

        // The same length is nothing to do, even with no payer to speak of.
        let me = held.as_account();
        assert_eq!(held.resize_paid_by(VaultV1::SIZE + 16, me), Ok(()));
        // The account cannot pay for itself.
        assert_eq!(
            held.resize_paid_by(VaultV1::SIZE + 24, me),
            Err(crate::ProgramError::InvalidArgument)
        );
        // A payer that cannot cover the rent leaves the length as it was.
        account.set_lamports(rent(VaultV1::SIZE + 16)).unwrap();
        payer.set_lamports(1).unwrap();
        assert_eq!(
            held.resize_paid_by(VaultV1::SIZE + 64, &payer),
            Err(crate::ProgramError::InsufficientFunds)
        );
        assert_eq!(held.data_len(), VaultV1::SIZE + 16);
        assert_eq!(
            held.resize_paid_by(VaultV1::SIZE - 1, &payer),
            Err(crate::ProgramError::InvalidRealloc)
        );

        assert_eq!(held.balance, 3u64.to_le_bytes());
        assert_eq!(
            account.check_borrow(),
            Err(crate::ProgramError::AccountBorrowFailed)
        );
    }

    #[test]
    fn interface_account_resolves_bounded_layout_variants() {
        let (_v1_backing, v1_account) = make_account(VaultV1::SIZE, PROGRAM_B);
        {
            let mut data = v1_account.try_borrow_mut().unwrap();
            crate::layout::init_header::<VaultV1>(&mut data).unwrap();
            data[HopperHeader::SIZE..HopperHeader::SIZE + 8].copy_from_slice(&300u64.to_le_bytes());
        }

        let v1_vault = InterfaceAccount::<AnyVault>::try_new(&v1_account).unwrap();
        match v1_vault.resolve().unwrap() {
            ResolvedVault::V1(v1) => {
                assert_eq!(u64::from_le_bytes(v1.balance), 300);
            }
            ResolvedVault::V2(_) => panic!("expected v1"),
        }

        let (_backing, account) = make_account(VaultV2::SIZE, PROGRAM_A);
        {
            let mut data = account.try_borrow_mut().unwrap();
            crate::layout::init_header::<VaultV2>(&mut data).unwrap();
            data[HopperHeader::SIZE..HopperHeader::SIZE + 8].copy_from_slice(&700u64.to_le_bytes());
            data[HopperHeader::SIZE + 8..HopperHeader::SIZE + 16]
                .copy_from_slice(&9u64.to_le_bytes());
        }

        let vault = InterfaceAccount::<AnyVault>::try_new(&account).unwrap();
        assert!(vault.is::<VaultV2>());
        assert!(!vault.is::<VaultV1>());

        match vault.resolve().unwrap() {
            ResolvedVault::V2(v2) => {
                assert_eq!(u64::from_le_bytes(v2.balance), 700);
                assert_eq!(u64::from_le_bytes(v2.bump), 9);
            }
            ResolvedVault::V1(_) => panic!("expected v2"),
        }

        let v2 = vault.load_as::<VaultV2>().unwrap();
        assert_eq!(u64::from_le_bytes(v2.balance), 700);
        assert!(vault.get_as::<VaultV1>().is_err());
    }

    #[test]
    fn interface_account_resolver_keeps_owner_and_layout_checks() {
        let (_wrong_owner_backing, wrong_owner) = make_account(VaultV1::SIZE, OTHER_PROGRAM);
        {
            let mut data = wrong_owner.try_borrow_mut().unwrap();
            crate::layout::init_header::<VaultV1>(&mut data).unwrap();
        }
        let wrong_owner_result = InterfaceAccount::<AnyVault>::try_new(&wrong_owner);
        assert!(matches!(
            wrong_owner_result,
            Err(crate::error::ProgramError::IncorrectProgramId)
        ));

        let (_bad_layout_backing, bad_layout) = make_account(VaultV1::SIZE, PROGRAM_B);
        {
            let mut data = bad_layout.try_borrow_mut().unwrap();
            crate::layout::write_header(&mut data, 99, 1, &[0x99; 8]).unwrap();
        }
        let bad_layout_result = InterfaceAccount::<AnyVault>::try_new(&bad_layout);
        assert!(matches!(
            bad_layout_result,
            Err(crate::error::ProgramError::InvalidAccountData)
        ));
    }

    #[test]
    fn interface_account_revalidates_owner_after_binding() {
        let (_backing, account) = make_account(VaultV1::SIZE, PROGRAM_A);
        {
            let mut data = account.try_borrow_mut().unwrap();
            crate::layout::init_header::<VaultV1>(&mut data).unwrap();
        }
        let vault = InterfaceAccount::<AnyVault>::try_new(&account).unwrap();

        // Model a writable CPI to the original owner reassigning the account.
        // SAFETY: this test owns the synthetic RuntimeAccount backing and is
        // deliberately exercising the post-CPI owner-change boundary.
        unsafe {
            account.assign(&OTHER_PROGRAM);
        }

        assert!(matches!(
            vault.load_as::<VaultV1>(),
            Err(crate::error::ProgramError::IncorrectProgramId)
        ));
        assert!(matches!(
            vault.resolve(),
            Err(crate::error::ProgramError::IncorrectProgramId)
        ));
        assert!(!vault.is::<VaultV1>());
    }

    #[test]
    fn interface_account_revalidates_layout_after_binding() {
        // Leave enough capacity for either layout so the failure proves type
        // identity was rechecked, rather than merely tripping a length guard.
        let (_backing, account) = make_account(VaultV2::SIZE, PROGRAM_A);
        {
            let mut data = account.try_borrow_mut().unwrap();
            crate::layout::init_header::<VaultV1>(&mut data).unwrap();
        }
        let vault = InterfaceAccount::<VaultV1>::try_new(&account).unwrap();

        // Model the owning program changing the account variant during CPI.
        {
            let mut data = account.try_borrow_mut().unwrap();
            crate::layout::init_header::<VaultV2>(&mut data).unwrap();
        }

        assert!(matches!(
            vault.load(),
            Err(crate::error::ProgramError::InvalidAccountData)
        ));
        assert!(!vault.is::<VaultV1>());
    }

    /// A headerless layout that stores one seed byte and closes with its
    /// tag: ten bytes, and twelve and fifteen in two later revisions.
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    struct Berth {
        calls: [u8; 8],
    }

    unsafe impl crate::Zeroable for Berth {}
    unsafe impl crate::Pod for Berth {}

    impl crate::field_map::FieldMap for Berth {
        const FIELDS: &'static [crate::field_map::FieldInfo] =
            &[crate::field_map::FieldInfo::new("calls", 0, 8)];
    }

    impl LayoutContract for Berth {
        const DISC: u8 = crate::layout::SEEDED_DISC;
        const VERSION: u8 = 1;
        const LAYOUT_ID: [u8; 8] = [0x6b; 8];
        const SIZE: usize = 10;
        const TAG9: bool = true;
        const TAG0: bool = true;
        const TYPE_OFFSET: usize = 0;
        const SEED_PARTS: &'static [crate::layout::SeedPart] =
            &[crate::layout::SeedPart::Stored { offset: 8, len: 1 }];
        const SEED_BLOCK: (usize, usize) = (8, 2);
        const LATER_LENGTHS: &'static [usize] = &[12, 15];
    }

    #[test]
    fn the_bytes_of_later_revisions_lie_between_the_seeds_and_the_tag() {
        let tag = crate::layout::seeded_tag(Berth::LAYOUT_ID);
        for (len, later) in [(10usize, 0usize), (12, 2), (15, 5)] {
            let (_backing, account) = make_account_at([0x6b; 32], len, PROGRAM_A, 1);
            {
                let mut data = account.try_borrow_mut_ungated().unwrap();
                data[8] = 7;
                data[len - 1] = tag;
                for (i, byte) in data[9..len - 1].iter_mut().enumerate() {
                    *byte = 0xA0 + i as u8;
                }
            }
            {
                let held = State::<Berth>::try_new(&account, &PROGRAM_A).unwrap();
                assert_eq!(held.later().len(), later, "length {len}");
                assert!(held
                    .later()
                    .iter()
                    .enumerate()
                    .all(|(i, byte)| *byte == 0xA0 + i as u8));
            }
            {
                let mut held = StateMut::<Berth>::try_new(&account, &PROGRAM_A).unwrap();
                assert_eq!(held.later().len(), later, "length {len}");
                // What follows the fields belongs to the later revisions.
                assert!(held.tail().is_empty());
                assert!(held.tail_mut().is_empty());
                if let Some(first) = held.later_mut().first_mut() {
                    *first = 0x55;
                }
            }
            let data = account.try_borrow().unwrap();
            // The seed and the tag are outside what `later_mut` lends.
            assert_eq!((data[8], data[len - 1]), (7, tag));
            if later > 0 {
                assert_eq!(data[9], 0x55);
            }
        }
        // A length between two revisions is not this layout.
        let (_backing, account) = make_account_at([0x6b; 32], 13, PROGRAM_A, 1);
        account.try_borrow_mut_ungated().unwrap()[12] = tag;
        assert!(StateMut::<Berth>::try_new(&account, &PROGRAM_A).is_err());
    }
}
