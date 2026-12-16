//! Account lifecycle operations: init, close, realloc.
//!
//! Close uses `lamports::drain_for_close`. Rent top-ups and refunds use
//! the same lamport gate through the runtime. Under a `strict_writes`
//! context that declared its lamport dimension with `lamports(...)`, that
//! gate refuses mutation on any undeclared account. The macro's implied
//! permission set (init account + payer,
//! close account + destination, realloc account + payer, whole-`mut`
//! and `sweep` accounts) exists precisely so these lifecycle helpers
//! keep working for declared roles.

use crate::check::{check_owner, check_signer, check_writable};
use hopper_runtime::{error::ProgramError, AccountView, Address, ProgramResult};

/// Sentinel byte written to byte 0 when an account is closed.
/// Prevents account revival attacks.
pub const CLOSE_SENTINEL: u8 = 0xFF;

/// Zero-initialize a byte slice. Must be called before `write_header`.
///
/// Solana does NOT guarantee zeroed account data on creation.
/// Always call this on freshly allocated accounts.
#[inline(always)]
pub fn zero_init(data: &mut [u8]) {
    // NOTE: Using a byte-by-byte fill to avoid any alignment issues.
    // The compiler will optimize this to memset.
    for byte in data.iter_mut() {
        *byte = 0;
    }
}

/// Safely close a program-owned account by draining all lamports to `destination`.
///
/// This is the advanced no-sentinel primitive: it zeroes account data but does
/// not mark byte 0 with [`CLOSE_SENTINEL`]. Generated Hopper close helpers use
/// [`safe_close_with_sentinel`] via `hopper_close!`.
///
/// The source account must be writable and owned by `program_id`. The
/// destination must be writable because its lamport balance is credited.
#[inline]
pub fn safe_close(
    account: &AccountView<'_>,
    destination: &AccountView<'_>,
    program_id: &Address,
) -> ProgramResult {
    check_writable(account)?;
    check_owner(account, program_id)?;
    check_writable(destination)?;
    safe_close_unchecked(account, destination)
}

/// Explicitly unchecked variant of [`safe_close`].
///
/// The caller must verify ownership. The drain still requires writable
/// accounts, an exclusive data borrow and permission to move both balances.
#[inline]
pub fn safe_close_unchecked(
    account: &AccountView<'_>,
    destination: &AccountView<'_>,
) -> ProgramResult {
    close_into(account, destination, false)
}

/// Drain `account` into `destination`, zero its data and, when `sentinel`
/// is set, mark byte 0 with [`CLOSE_SENTINEL`].
///
/// The account is borrowed exclusively once, for the whole close. A borrow
/// that is already out fails here, before a lamport moves, and the zeroing
/// and the sentinel are written through that one borrow. An account's
/// balance is not part of its data borrow, so the lamports move while it is
/// held.
#[inline(always)]
fn close_into(
    account: &AccountView<'_>,
    destination: &AccountView<'_>,
    sentinel: bool,
) -> ProgramResult {
    let mut data = hopper_runtime::lamports::drain_for_close(account, destination)?;

    // Zero account data even when the source has no lamports; closing is a data
    // lifecycle transition, not only a balance transfer.
    hopper_runtime::memory::zero_bytes(&mut data);
    if sentinel {
        // The sentinel keeps a closed account from being revived as live
        // state within the transaction.
        if let Some(first) = data.first_mut() {
            *first = CLOSE_SENTINEL;
        }
    }
    Ok(())
}

/// Close with sentinel -- writes `CLOSE_SENTINEL` to byte 0 after zeroing.
#[inline]
pub fn safe_close_with_sentinel(
    account: &AccountView<'_>,
    destination: &AccountView<'_>,
    program_id: &Address,
) -> ProgramResult {
    check_writable(account)?;
    check_owner(account, program_id)?;
    check_writable(destination)?;
    close_into(account, destination, true)
}

/// Explicitly unchecked sentinel close variant.
#[inline]
pub fn safe_close_with_sentinel_unchecked(
    account: &AccountView<'_>,
    destination: &AccountView<'_>,
) -> ProgramResult {
    close_into(account, destination, true)
}

/// Reallocate a program-owned account to a new size.
///
/// Handles the rent-exemption delta and transfers lamports from `payer` after
/// preflighting rent and balance checks. The order is intentional: the function
/// does all arithmetic and validates a top-up before the account data length
/// is changed, then performs the resize, then applies the lamport movement.
///
/// The resized account must be writable and owned by `program_id`. When a rent
/// top-up is required, `payer` must be writable and a signer.
///
/// A shorter length sends the rent the dropped bytes needed back to `payer`,
/// which then has to be writable and does not have to sign. The refund is
/// never more than the account holds above its new minimum, and lamports it
/// holds beyond its rent stay where they are. The refund is settled after
/// the length changed, so a payer that cannot take it is refused with the
/// account already shorter. Return the error, as `?` does, and the runtime
/// undoes the resize with the rest of the instruction.
#[inline]
pub fn safe_realloc(
    account: &AccountView<'_>,
    new_size: usize,
    payer: &AccountView<'_>,
    program_id: &Address,
) -> ProgramResult {
    resize_settling_rent(account, new_size, payer, true, Some(program_id))
}

/// [`safe_realloc`] with a lower bound on the new length.
///
/// A resize below `min_size` (normally the layout's `required_len()`) is
/// refused with `InvalidRealloc` before any preflight or mutation. Without
/// this floor a handler can shrink an account under the length its own
/// layout needs to load, which bricks the account: every later bind fails
/// with `AccountDataTooSmall` while the rent stays locked. The generated
/// `realloc_<field>()` accessors pass the field's layout minimum here.
#[inline]
pub fn safe_realloc_bounded(
    account: &AccountView<'_>,
    new_size: usize,
    min_size: usize,
    payer: &AccountView<'_>,
    program_id: &Address,
) -> ProgramResult {
    if new_size < min_size {
        return Err(ProgramError::InvalidRealloc);
    }
    safe_realloc(account, new_size, payer, program_id)
}

/// [`safe_realloc_bounded`] with the checks on the account made in the
/// caller.
///
/// A context's `realloc` calls this one. The context has just checked that
/// the account is writable and owned by the program, and with the same two
/// tests inlined beside those the compiler keeps one copy of each. Behind
/// the call, where [`safe_realloc`] makes them, they run a second time: 18
/// compute units on a resize at bind. A handler that resizes behind a
/// branch wants the opposite, the smallest call site, and `safe_realloc`
/// gives it that.
#[doc(hidden)]
#[inline(always)]
pub fn safe_realloc_bounded_inline(
    account: &AccountView<'_>,
    new_size: usize,
    min_size: usize,
    payer: &AccountView<'_>,
    program_id: &Address,
) -> ProgramResult {
    if new_size < min_size {
        return Err(ProgramError::InvalidRealloc);
    }
    check_writable(account)?;
    check_owner(account, program_id)?;
    resize_settling_rent(account, new_size, payer, true, None)
}

/// Explicitly unchecked variant of [`safe_realloc`].
///
/// This does not verify the resized account's writability or ownership. When
/// `require_payer_signature_for_top_up` is true, payer signer+writable checks
/// still run if more lamports are required.
#[inline]
pub fn safe_realloc_unchecked(
    account: &AccountView<'_>,
    new_size: usize,
    payer: &AccountView<'_>,
    require_payer_signature_for_top_up: bool,
) -> ProgramResult {
    resize_settling_rent(
        account,
        new_size,
        payer,
        require_payer_signature_for_top_up,
        None,
    )
}

/// The one decision a caller inlines: shorter or not. Everything else,
/// the checks on the account included, is behind one of two calls with the
/// same arguments, so a handler that resizes behind a branch carries a
/// comparison and two call sites.
///
/// It is asked before anything else is computed, so an account that grows
/// pays one comparison for the refund it does not get.
#[inline(always)]
fn resize_settling_rent(
    account: &AccountView<'_>,
    new_size: usize,
    payer: &AccountView<'_>,
    require_payer_signature_for_top_up: bool,
    owner: Option<&Address>,
) -> ProgramResult {
    if new_size < account.data_len() {
        return shrink_returning_rent(
            account,
            new_size,
            payer,
            require_payer_signature_for_top_up,
            owner,
        );
    }
    resize_topping_up(
        account,
        new_size,
        payer,
        require_payer_signature_for_top_up,
        owner,
    )
}

/// A shorter account needs less rent, and what it no longer needs goes back
/// to the payer.
///
/// The resize is the one every length takes, so an account that is short
/// of its rent even at the smaller length is still topped up. It then holds
/// exactly its minimum and there is nothing to send back.
#[inline(never)]
fn shrink_returning_rent(
    account: &AccountView<'_>,
    new_size: usize,
    payer: &AccountView<'_>,
    require_payer_signature_for_top_up: bool,
    owner: Option<&Address>,
) -> ProgramResult {
    let old_size = account.data_len();
    // The resize asked for the new minimum first, so the rent is cached.
    resize_topping_up(
        account,
        new_size,
        payer,
        require_payer_signature_for_top_up,
        owner,
    )?;
    hopper_runtime::rent::return_freed_rent_cached(account, payer, old_size)
}

/// Set the length and bring the balance up to its rent.
///
/// With an `owner`, the account has to be writable and owned by it, and
/// that is asked here, before anything is read or changed.
///
/// Out of line on purpose: growing and shrinking both call it, and one copy
/// is what a program should carry.
#[inline(never)]
fn resize_topping_up(
    account: &AccountView<'_>,
    new_size: usize,
    payer: &AccountView<'_>,
    require_payer_signature_for_top_up: bool,
    owner: Option<&Address>,
) -> ProgramResult {
    if let Some(program_id) = owner {
        check_writable(account)?;
        check_owner(account, program_id)?;
    }
    let rent_needed = rent_exempt_min_internal(new_size)?;
    let current_lamports = account.lamports();
    let deficit = rent_needed.saturating_sub(current_lamports);

    let payer_lamports_after = if deficit > 0 {
        check_writable(payer)?;
        if require_payer_signature_for_top_up {
            check_signer(payer)?;
        }
        Some(
            payer
                .lamports()
                .checked_sub(deficit)
                .ok_or(ProgramError::InsufficientFunds)?,
        )
    } else {
        None
    };
    let account_lamports_after = if deficit > 0 {
        Some(
            current_lamports
                .checked_add(deficit)
                .ok_or(ProgramError::ArithmeticOverflow)?,
        )
    } else {
        None
    };

    // Fail fast on outstanding data borrows before changing data length.
    //
    // This is a LIVENESS probe, not a write: it asks "could an exclusive
    // borrow be taken right now?" and wants no authority over the bytes.
    // Acquiring a real whole-account borrow here would demand whole-account
    // write authority from the instruction-ambient write gate, which a
    // legitimately narrow declaration does not grant, a `tail(seq)` grant
    // that resizes its own tail would be refused by its own policy. The
    // length transition itself is governed, separately and precisely, by
    // `resize` -> `check_account_transition` on the next line.
    account.check_borrow_mut()?;

    account.resize(new_size)?;

    if let (Some(payer_lamports), Some(account_lamports)) =
        (payer_lamports_after, account_lamports_after)
    {
        if payer.owned_by(&hopper_runtime::system::SYSTEM_PROGRAM_ID) {
            // Only the System program may debit an account it owns, which
            // is what a wallet is. Writing the two balances directly is
            // refused by the runtime when the instruction ends.
            hopper_runtime::system::Transfer {
                from: payer,
                to: account,
                lamports: deficit,
            }
            .invoke()?;
        } else {
            payer.try_set_lamports(payer_lamports)?;
            account.try_set_lamports(account_lamports)?;
        }
    }

    Ok(())
}

// Internal rent calculation. Delegates to the canonical runtime rent
// helper, which reads the **live** Rent sysvar on-chain (so a cluster
// re-governing the rent parameters is reflected here) and falls back to
// the documented launch constants off-chain. This replaces a previously
// duplicated hard-coded `(128 + data_len) * 6960` formula.
pub(crate) fn rent_exempt_min_internal(data_len: usize) -> Result<u64, ProgramError> {
    let _ = u64::try_from(data_len).map_err(|_| ProgramError::ArithmeticOverflow)?;
    hopper_runtime::rent::minimum_balance_live(data_len)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hopper_native::{
        AccountView as NativeAccountView, Address as NativeAddress, RuntimeAccount,
        MAX_PERMITTED_DATA_INCREASE, NOT_BORROWED,
    };

    const PROGRAM_BYTES: [u8; 32] = [2; 32];
    const OTHER_OWNER_BYTES: [u8; 32] = [9; 32];

    fn program_id() -> Address {
        Address::new_from_array(PROGRAM_BYTES)
    }

    fn make_account_with_flags(
        data_len: usize,
        lamports: u64,
        seed: u8,
        owner: [u8; 32],
        is_writable: bool,
        is_signer: bool,
    ) -> (std::vec::Vec<u64>, AccountView<'static>) {
        // The Solana loader always reserves `MAX_PERMITTED_DATA_INCREASE` bytes
        // of growth capacity after the account data (see `raw_input` parsing).
        // `resize` zero-fills into that reserve, so the test backing buffer must
        // include it; otherwise a realloc growth writes past the allocation and
        // corrupts the host heap.
        let mut backing = std::vec![0u64; (RuntimeAccount::SIZE + data_len + MAX_PERMITTED_DATA_INCREASE).div_ceil(8)];
        let raw = backing.as_mut_ptr() as *mut RuntimeAccount;
        // SAFETY: The test owns `backing`, writes one valid RuntimeAccount header,
        // and keeps the backing buffer alive for the returned AccountView.
        unsafe {
            raw.write(RuntimeAccount {
                borrow_state: NOT_BORROWED,
                is_signer: u8::from(is_signer),
                is_writable: u8::from(is_writable),
                executable: 0,
                resize_delta: 0,
                address: NativeAddress::new_from_array([seed; 32]),
                owner: NativeAddress::new_from_array(owner),
                lamports,
                data_len: data_len as u64,
            });
        }
        // SAFETY: `raw` points at the RuntimeAccount header just initialized above.
        let backend = unsafe { NativeAccountView::new_unchecked(raw) };
        // SAFETY: hopper-runtime AccountView is repr(transparent) over the active
        // hopper-native AccountView when the hopper-native backend feature is enabled.
        let view = unsafe { core::mem::transmute::<NativeAccountView, AccountView>(backend) };
        (backing, view)
    }

    fn make_account(
        data_len: usize,
        lamports: u64,
        seed: u8,
    ) -> (std::vec::Vec<u64>, AccountView<'static>) {
        make_account_with_flags(data_len, lamports, seed, PROGRAM_BYTES, true, true)
    }

    #[test]
    fn close_clears_the_entire_record_even_with_no_lamports() {
        for len in [0, 1, 2, 8, 9, 58, 92, 156] {
            for sentinel in [false, true] {
                let (_from, source) = make_account(len, 0, 78);
                let (_to, destination) = make_account(0, 5, 79);
                source.try_borrow_mut().unwrap().fill(0x6a);
                if sentinel {
                    safe_close_with_sentinel(&source, &destination, &program_id()).unwrap();
                } else {
                    safe_close(&source, &destination, &program_id()).unwrap();
                }
                let data = source.try_borrow().unwrap();
                assert_eq!(data.len(), len);
                for (index, byte) in data.iter().enumerate() {
                    let mark = sentinel && index == 0;
                    assert_eq!(*byte, if mark { CLOSE_SENTINEL } else { 0 });
                }
                assert_eq!(source.lamports(), 0);
                assert_eq!(destination.lamports(), 5);
            }
        }
    }

    #[test]
    fn close_reports_borrow_and_permission_errors_in_order() {
        use hopper_runtime::write_policy::{
            install_lamport_gate, write_policy_violation, WritePolicy, WriteRange,
        };

        let (_from, source) = make_account(8, 10, 80);
        let (_to, destination) = make_account_with_flags(0, 5, 81, PROGRAM_BYTES, false, false);
        let accounts = [source, destination];
        let [source, destination] = &accounts;
        let close = || safe_close_with_sentinel_unchecked(source, destination);

        let held = source.try_borrow().unwrap();
        assert_eq!(close(), Err(ProgramError::AccountBorrowFailed));
        assert_eq!(
            safe_close_with_sentinel(source, destination, &program_id()),
            Err(ProgramError::InvalidAccountData)
        );
        drop(held);
        {
            static POLICY: WritePolicy =
                WritePolicy::with_lamports(&[WriteRange::whole_account(0)], &[0]);
            let _gate = install_lamport_gate(&accounts, &POLICY);
            assert_eq!(close(), Err(write_policy_violation(1)));
        }
        assert_eq!(close(), Err(ProgramError::Immutable));
        assert_eq!(source.lamports(), 10);
        assert_eq!(destination.lamports(), 5);
        assert!(source.try_borrow_mut().is_ok());
    }

    #[test]
    fn safe_close_rejects_non_writable_source() {
        let (_account_backing, account) =
            make_account_with_flags(8, 10, 1, PROGRAM_BYTES, false, true);
        let (_dest_backing, destination) = make_account(0, 5, 2);

        let result = safe_close(&account, &destination, &program_id());

        assert_eq!(result, Err(ProgramError::InvalidAccountData));
        assert_eq!(account.lamports(), 10);
        assert_eq!(destination.lamports(), 5);
    }

    #[test]
    fn safe_close_rejects_non_writable_destination() {
        let (_account_backing, account) = make_account(8, 10, 3);
        let (_dest_backing, destination) =
            make_account_with_flags(0, 5, 4, PROGRAM_BYTES, false, true);

        let result = safe_close(&account, &destination, &program_id());

        assert_eq!(result, Err(ProgramError::InvalidAccountData));
        assert_eq!(account.lamports(), 10);
        assert_eq!(destination.lamports(), 5);
    }

    #[test]
    fn safe_close_rejects_wrong_owner() {
        let (_account_backing, account) =
            make_account_with_flags(8, 10, 5, OTHER_OWNER_BYTES, true, true);
        let (_dest_backing, destination) = make_account(0, 5, 6);

        let result = safe_close(&account, &destination, &program_id());

        assert_eq!(result, Err(ProgramError::IncorrectProgramId));
        assert_eq!(account.lamports(), 10);
        assert_eq!(destination.lamports(), 5);
    }

    #[test]
    fn safe_close_fails_before_lamports_move_when_data_is_borrowed() {
        let (_account_backing, account) = make_account(8, 10, 7);
        let (_dest_backing, destination) = make_account(0, 5, 8);
        let _borrow = account.try_borrow().unwrap();

        let result = safe_close(&account, &destination, &program_id());

        assert_eq!(result, Err(ProgramError::AccountBorrowFailed));
        assert_eq!(account.lamports(), 10);
        assert_eq!(destination.lamports(), 5);
    }

    #[test]
    fn closed_account_and_recipient_keep_their_balances_on_policy_refusal() {
        use hopper_runtime::write_policy::{
            install_lamport_gate, write_policy_violation, WritePolicy, WriteRange,
            RAW_SURFACES_GUARDED,
        };

        if !RAW_SURFACES_GUARDED {
            return;
        }
        let (_source_backing, source) = make_account(8, 10, 7);
        let (_recipient_backing, recipient) = make_account(0, 5, 8);
        let accounts = [source, recipient];
        static POLICY: WritePolicy =
            WritePolicy::with_lamports(&[WriteRange::whole_account(0)], &[1]);
        let _gate = install_lamport_gate(&accounts, &POLICY);

        assert_eq!(
            safe_close_with_sentinel(&accounts[0], &accounts[1], &program_id()),
            Err(write_policy_violation(0))
        );
        assert_eq!((accounts[0].lamports(), accounts[1].lamports()), (10, 5));
        assert_ne!(accounts[0].try_borrow().unwrap()[0], CLOSE_SENTINEL);
    }

    #[test]
    fn safe_close_with_sentinel_moves_lamports_and_marks_data() {
        let (_account_backing, account) = make_account(8, 10, 9);
        let (_dest_backing, destination) = make_account(0, 5, 10);

        safe_close_with_sentinel(&account, &destination, &program_id()).unwrap();

        assert_eq!(account.lamports(), 0);
        assert_eq!(destination.lamports(), 15);
        let data = account.try_borrow().unwrap();
        assert_eq!(data[0], CLOSE_SENTINEL);
        assert!(data[1..].iter().all(|byte| *byte == 0));
    }

    #[test]
    fn safe_realloc_rejects_non_writable_account() {
        let (_account_backing, account) = make_account_with_flags(
            16,
            rent_exempt_min_internal(32).unwrap(),
            11,
            PROGRAM_BYTES,
            false,
            true,
        );
        let (_payer_backing, payer) = make_account(0, 0, 12);

        let result = safe_realloc(&account, 32, &payer, &program_id());

        assert_eq!(result, Err(ProgramError::InvalidAccountData));
        assert_eq!(account.data_len(), 16);
    }

    #[test]
    fn safe_realloc_rejects_wrong_owner() {
        let (_account_backing, account) = make_account_with_flags(
            16,
            rent_exempt_min_internal(32).unwrap(),
            13,
            OTHER_OWNER_BYTES,
            true,
            true,
        );
        let (_payer_backing, payer) = make_account(0, 0, 14);

        let result = safe_realloc(&account, 32, &payer, &program_id());

        assert_eq!(result, Err(ProgramError::IncorrectProgramId));
        assert_eq!(account.data_len(), 16);
    }

    #[test]
    fn safe_realloc_checks_funding_before_resize() {
        let (_account_backing, account) = make_account(16, 0, 15);
        let (_payer_backing, payer) = make_account(0, 1, 16);

        let result = safe_realloc(&account, 64, &payer, &program_id());

        assert_eq!(result, Err(ProgramError::InsufficientFunds));
        assert_eq!(account.data_len(), 16);
        assert_eq!(account.lamports(), 0);
        assert_eq!(payer.lamports(), 1);
    }

    #[test]
    fn safe_realloc_rejects_non_writable_payer_when_top_up_required() {
        let needed = rent_exempt_min_internal(32).unwrap();
        let (_account_backing, account) = make_account(16, 0, 17);
        let (_payer_backing, payer) =
            make_account_with_flags(0, needed, 18, PROGRAM_BYTES, false, true);

        let result = safe_realloc(&account, 32, &payer, &program_id());

        assert_eq!(result, Err(ProgramError::InvalidAccountData));
        assert_eq!(account.data_len(), 16);
        assert_eq!(account.lamports(), 0);
        assert_eq!(payer.lamports(), needed);
    }

    #[test]
    fn safe_realloc_rejects_unsigned_payer_when_top_up_required() {
        let needed = rent_exempt_min_internal(32).unwrap();
        let (_account_backing, account) = make_account(16, 0, 19);
        let (_payer_backing, payer) =
            make_account_with_flags(0, needed, 20, PROGRAM_BYTES, true, false);

        let result = safe_realloc(&account, 32, &payer, &program_id());

        assert_eq!(result, Err(ProgramError::MissingRequiredSignature));
        assert_eq!(account.data_len(), 16);
        assert_eq!(account.lamports(), 0);
        assert_eq!(payer.lamports(), needed);
    }

    #[test]
    fn safe_realloc_fails_before_resize_when_data_is_borrowed() {
        let needed = rent_exempt_min_internal(32).unwrap();
        let (_account_backing, account) = make_account(16, needed, 21);
        let (_payer_backing, payer) = make_account(0, 0, 22);
        let _borrow = account.try_borrow().unwrap();

        let result = safe_realloc(&account, 32, &payer, &program_id());

        assert_eq!(result, Err(ProgramError::AccountBorrowFailed));
        assert_eq!(account.data_len(), 16);
        assert_eq!(account.lamports(), needed);
        assert_eq!(payer.lamports(), 0);
    }

    #[test]
    fn a_shrink_returns_the_rent_of_the_bytes_dropped() {
        let (rent_64, rent_32) = (
            rent_exempt_min_internal(64).unwrap(),
            rent_exempt_min_internal(32).unwrap(),
        );
        let (_account_backing, account) = make_account(64, rent_64, 30);
        // Writable, and it did not sign: a credit asks for no signature.
        let (_payer_backing, payer) =
            make_account_with_flags(0, 7, 31, OTHER_OWNER_BYTES, true, false);

        safe_realloc(&account, 32, &payer, &program_id()).unwrap();

        assert_eq!(account.data_len(), 32);
        assert_eq!(account.lamports(), rent_32);
        assert_eq!(payer.lamports(), 7 + rent_64 - rent_32);
    }

    #[test]
    fn a_shrink_leaves_lamports_beyond_the_rent_with_the_account() {
        let (rent_64, rent_32) = (
            rent_exempt_min_internal(64).unwrap(),
            rent_exempt_min_internal(32).unwrap(),
        );
        let (_account_backing, account) = make_account(64, rent_64 + 5_000, 32);
        let (_payer_backing, payer) = make_account(0, 0, 33);

        safe_realloc(&account, 32, &payer, &program_id()).unwrap();

        assert_eq!(account.lamports(), rent_32 + 5_000);
        assert_eq!(payer.lamports(), rent_64 - rent_32);
    }

    #[test]
    fn a_shrink_never_takes_an_account_below_its_new_minimum() {
        let rent_32 = rent_exempt_min_internal(32).unwrap();
        // Short of what 64 bytes need, and ten lamports above what 32 need.
        let (_account_backing, account) = make_account(64, rent_32 + 10, 34);
        let (_payer_backing, payer) = make_account(0, 0, 35);

        safe_realloc(&account, 32, &payer, &program_id()).unwrap();

        assert_eq!(account.lamports(), rent_32);
        assert_eq!(payer.lamports(), 10);
    }

    #[test]
    fn a_shrink_is_refused_when_the_payer_cannot_take_the_refund() {
        let rent_64 = rent_exempt_min_internal(64).unwrap();
        let (_account_backing, account) = make_account(64, rent_64, 36);
        let (_payer_backing, payer) =
            make_account_with_flags(0, 0, 37, OTHER_OWNER_BYTES, false, true);

        let result = safe_realloc(&account, 32, &payer, &program_id());

        // No lamports moved. The length did: the refund is settled after
        // the resize, and on chain the error undoes that too.
        assert_eq!(result, Err(ProgramError::Immutable));
        assert_eq!(account.data_len(), 32);
        assert_eq!(account.lamports(), rent_64);
        assert_eq!(payer.lamports(), 0);
    }

    #[test]
    fn a_shrink_with_nothing_to_return_asks_nothing_of_the_payer() {
        let rent_32 = rent_exempt_min_internal(32).unwrap();
        let (_account_backing, account) = make_account(64, rent_32, 38);
        let (_payer_backing, payer) =
            make_account_with_flags(0, 0, 39, OTHER_OWNER_BYTES, false, false);

        safe_realloc(&account, 32, &payer, &program_id()).unwrap();

        assert_eq!(account.data_len(), 32);
        assert_eq!(account.lamports(), rent_32);
        assert_eq!(payer.lamports(), 0);
    }

    #[test]
    fn a_shrink_paid_to_the_account_itself_moves_nothing() {
        let rent_64 = rent_exempt_min_internal(64).unwrap();
        let (_account_backing, account) = make_account(64, rent_64, 40);

        safe_realloc(&account, 32, &account, &program_id()).unwrap();

        assert_eq!(account.data_len(), 32);
        assert_eq!(account.lamports(), rent_64);
    }

    #[test]
    fn a_shrink_below_the_new_minimum_is_still_topped_up() {
        let rent_32 = rent_exempt_min_internal(32).unwrap();
        let (_account_backing, account) = make_account(64, rent_32 - 3, 41);
        let (_payer_backing, payer) = make_account(0, 3, 42);

        safe_realloc(&account, 32, &payer, &program_id()).unwrap();

        assert_eq!(account.data_len(), 32);
        assert_eq!(account.lamports(), rent_32);
        assert_eq!(payer.lamports(), 0);
    }

    #[test]
    fn safe_realloc_moves_lamports_after_successful_resize() {
        let needed = rent_exempt_min_internal(32).unwrap();
        let (_account_backing, account) = make_account(16, 0, 23);
        let (_payer_backing, payer) = make_account(0, needed, 24);

        safe_realloc(&account, 32, &payer, &program_id()).unwrap();

        assert_eq!(account.data_len(), 32);
        assert_eq!(account.lamports(), needed);
        assert_eq!(payer.lamports(), 0);
    }

    /// Growth leaves the added bytes zero even when the room behind the
    /// account is not: the resize clears what it adds. A context's
    /// `realloc` rests on this and clears nothing itself.
    #[test]
    fn a_grow_zeroes_the_bytes_it_adds_over_a_dirty_reserve() {
        let needed = rent_exempt_min_internal(48).unwrap();
        let (_account_backing, account) = make_account(48, needed, 60);
        let (_payer_backing, payer) = make_account(0, 0, 61);
        {
            let mut data = account.try_borrow_mut().unwrap();
            for byte in data.iter_mut() {
                *byte = 0xAA;
            }
        }
        // SAFETY: the account is writable and unborrowed and the length
        // only drops. The bytes cut off stay as they are, which is the
        // state under test, and nothing reads them before the grow.
        unsafe { account.resize_unchecked(16) };

        safe_realloc_bounded(&account, 48, 16, &payer, &program_id()).unwrap();

        let data = account.try_borrow().unwrap();
        assert_eq!(data.len(), 48);
        assert!(data[..16].iter().all(|byte| *byte == 0xAA));
        assert!(data[16..].iter().all(|byte| *byte == 0));
    }

    // Lifecycle lamport moves cross the gated funnel.

    use hopper_runtime::write_policy::{
        install_lamport_gate, write_policy_violation, WritePolicy, WriteRange,
    };

    #[test]
    fn safe_close_is_refused_when_the_destination_lacks_lamport_permission() {
        let (_account_backing, account) = make_account(8, 10, 50);
        let (_dest_backing, destination) = make_account(0, 5, 51);
        let accounts = [account, destination];

        // Account 0 (closed) is declared; the destination (index 1) is
        // not, the credit side of the drain must be refused before any
        // balance moves.
        static P: WritePolicy = WritePolicy::with_lamports(&[WriteRange::whole_account(0)], &[0]);
        let _gate = install_lamport_gate(&accounts, &P);

        let result = safe_close(&accounts[0], &accounts[1], &program_id());
        assert_eq!(result, Err(write_policy_violation(1)));
        assert_eq!(accounts[0].lamports(), 10);
        assert_eq!(accounts[1].lamports(), 5);
    }

    #[test]
    fn safe_close_succeeds_when_both_sides_are_declared() {
        let (_account_backing, account) = make_account(8, 10, 52);
        let (_dest_backing, destination) = make_account(0, 5, 53);
        let accounts = [account, destination];

        static P: WritePolicy =
            WritePolicy::with_lamports(&[WriteRange::whole_account(0)], &[0, 1]);
        let _gate = install_lamport_gate(&accounts, &P);

        safe_close_with_sentinel(&accounts[0], &accounts[1], &program_id()).unwrap();
        assert_eq!(accounts[0].lamports(), 0);
        assert_eq!(accounts[1].lamports(), 15);
    }

    #[test]
    fn safe_realloc_top_up_is_refused_when_the_payer_lacks_lamport_permission() {
        let needed = rent_exempt_min_internal(32).unwrap();
        let (_account_backing, account) = make_account(16, 0, 54);
        let (_payer_backing, payer) = make_account(0, needed, 55);
        let accounts = [account, payer];

        // The resized account (0) is declared; the top-up payer (1) is
        // not, so the debit is refused at the funnel.
        static P: WritePolicy = WritePolicy::with_lamports(&[WriteRange::whole_account(0)], &[0]);
        let _gate = install_lamport_gate(&accounts, &P);

        let result = safe_realloc(&accounts[0], 32, &accounts[1], &program_id());
        assert_eq!(result, Err(write_policy_violation(1)));
        assert_eq!(accounts[0].lamports(), 0);
        assert_eq!(accounts[1].lamports(), needed);
    }

    #[test]
    fn a_shrink_refund_is_refused_when_the_payer_lacks_lamport_permission() {
        let rent_64 = rent_exempt_min_internal(64).unwrap();
        let (_account_backing, account) = make_account(64, rent_64, 58);
        let (_payer_backing, payer) = make_account(0, 0, 59);
        let accounts = [account, payer];

        static P: WritePolicy = WritePolicy::with_lamports(&[WriteRange::whole_account(0)], &[0]);
        let _gate = install_lamport_gate(&accounts, &P);

        let result = safe_realloc(&accounts[0], 32, &accounts[1], &program_id());
        assert_eq!(result, Err(write_policy_violation(1)));
        assert_eq!(accounts[0].lamports(), rent_64);
        assert_eq!(accounts[1].lamports(), 0);
    }

    #[test]
    fn safe_realloc_top_up_succeeds_when_both_sides_are_declared() {
        let needed = rent_exempt_min_internal(32).unwrap();
        let (_account_backing, account) = make_account(16, 0, 56);
        let (_payer_backing, payer) = make_account(0, needed, 57);
        let accounts = [account, payer];

        static P: WritePolicy =
            WritePolicy::with_lamports(&[WriteRange::whole_account(0)], &[0, 1]);
        let _gate = install_lamport_gate(&accounts, &P);

        safe_realloc(&accounts[0], 32, &accounts[1], &program_id()).unwrap();
        assert_eq!(accounts[0].data_len(), 32);
        assert_eq!(accounts[0].lamports(), needed);
        assert_eq!(accounts[1].lamports(), 0);
    }
}
