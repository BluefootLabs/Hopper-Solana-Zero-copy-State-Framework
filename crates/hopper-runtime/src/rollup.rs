//! Take an account back from an ephemeral rollup.
//!
//! The delegation program owns an account for as long as a rollup runs it.
//! When it settles, it zeroes the account, gives it back to this program and
//! calls the program with the settled bytes, which the program must copy in
//! unchanged. Refusing that call makes the settlement fail and leaves the
//! account with the delegation program.
//!
//! [`accept_return`] is that callback. Before the copy it requires the
//! settled bytes to be an account of the expected layout, at its exact
//! length, whose stored seeds still derive the account's address, and whose
//! values pass the layout's own checks. Fields that make up the address can
//! therefore not have changed while the account was away, and nothing has to
//! be stored on Solana to know it.
//!
//! Instruction data: the eight byte [`RETURN_DISCRIMINATOR`], the bump of the
//! delegation state account, then optionally a four byte offset and a four
//! byte length into a payload buffer. Accounts: the returning account, the
//! delegation state account, the payload buffer when a range is present, and
//! the delegation program's vault, which is not read.

use crate::{layout, pda, AccountView, Address, LayoutContract, Pod, ProgramError, ProgramResult};

/// `DELeGGvXpWV2fqJUhqcF5ZSYMS4JTLjteaAMARRSaeSh`
pub const DELEGATION_PROGRAM: Address = Address::new_from_array([
    181, 183, 0, 225, 242, 87, 58, 192, 204, 6, 34, 1, 52, 74, 207, 151, 184, 53, 6, 235, 140, 229,
    25, 152, 204, 98, 126, 24, 147, 128, 167, 62,
]);

/// First eight bytes of the delegation program's return call.
pub const RETURN_DISCRIMINATOR: [u8; 8] = [165, 116, 103, 117, 21, 205, 210, 135];

const STATE_SEED: &[u8] = b"delegation-state";

/// Whether `data` is the delegation program's return call. Check this
/// before a program's own dispatch byte, which it may share.
#[inline(always)]
pub fn is_return(data: &[u8]) -> bool {
    data.first_chunk::<8>() == Some(&RETURN_DISCRIMINATOR)
}

/// Copy the settled bytes of a returning account into it once they pass
/// every check of `T`, then `check` on the typed value.
///
/// `check` is where program invariants go: `T::check_rules` for a layout
/// with `#[check]` rules, or any closure. Refusing settles nothing.
#[inline]
pub fn accept_return<T, F>(
    program_id: &Address,
    accounts: &[AccountView<'_>],
    data: &[u8],
    check: F,
) -> ProgramResult
where
    T: LayoutContract + Pod,
    F: FnOnce(&T) -> ProgramResult,
{
    let (state_bump, range) = parse(data)?;
    let [account, state, rest @ ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if !account.is_writable() || !account.owned_by(program_id) {
        return Err(ProgramError::InvalidAccountData);
    }
    // Only the delegation program can sign for an address its own seeds
    // hash to, so a signing state account at that address proves the call
    // came from it. No key can sign at a hash output, so the hash alone
    // suffices without the curve test.
    if !state.is_signer() || !state.owned_by(&DELEGATION_PROGRAM) {
        return Err(ProgramError::MissingRequiredSignature);
    }
    pda::verify_pda_address(
        &[STATE_SEED, account.address().as_array(), &[state_bump]],
        &DELEGATION_PROGRAM,
        state.address(),
    )?;

    let source = match range {
        None => state,
        Some(_) => rest.first().ok_or(ProgramError::NotEnoughAccountKeys)?,
    };
    let held = source.try_borrow()?;
    let settled = match range {
        None => &held[..],
        Some((offset, len)) => offset
            .checked_add(len)
            .and_then(|end| held.get(offset..end))
            .ok_or(ProgramError::InvalidAccountData)?,
    };
    let mut target = account.try_borrow_mut()?;
    if target.len() != settled.len() {
        return Err(ProgramError::InvalidAccountData);
    }
    let value = settled_value::<T>(settled, account.address(), program_id)?;
    check(value)?;
    target.copy_from_slice(settled);
    Ok(())
}

/// The typed value in `bytes` once they hold an account of `T` stored at
/// `address`. Exposed so tooling can replay the acceptance off chain.
#[inline]
pub fn settled_value<'a, T>(
    bytes: &'a [u8],
    address: &Address,
    program_id: &Address,
) -> Result<&'a T, ProgramError>
where
    T: LayoutContract + Pod,
{
    T::validate_header(bytes)?;
    if bytes.len() < T::projected_len() {
        return Err(ProgramError::AccountDataTooSmall);
    }
    if !T::SEED_PARTS.is_empty() {
        sealed_by_address::<T>(bytes, address, program_id)?;
    }
    // SAFETY: the length test above keeps `size_of::<T>()` bytes at
    // `TYPE_OFFSET` inside `bytes`. `T: Pod` has alignment one and accepts
    // every bit pattern, and the reference borrows `bytes` for `'a`.
    let value = unsafe { &*(bytes.as_ptr().add(T::TYPE_OFFSET) as *const T) };
    value.validate_value()?;
    Ok(value)
}

#[inline(always)]
fn parse(data: &[u8]) -> Result<(u8, Option<(usize, usize)>), ProgramError> {
    match data {
        [_, _, _, _, _, _, _, _, bump] if is_return(data) => Ok((*bump, None)),
        [_, _, _, _, _, _, _, _, bump, o0, o1, o2, o3, l0, l1, l2, l3] if is_return(data) => Ok((
            *bump,
            Some((
                u32::from_le_bytes([*o0, *o1, *o2, *o3]) as usize,
                u32::from_le_bytes([*l0, *l1, *l2, *l3]) as usize,
            )),
        )),
        _ => Err(ProgramError::InvalidInstructionData),
    }
}

/// The seeds `T` stores must still hash to the address. The account was
/// created at that address, so a match means none of those bytes changed.
/// A bump the layout stores is read. Otherwise the bumps are tried from 255
/// down, one hash each, which ends at the first for nearly every address.
#[inline(always)]
fn sealed_by_address<T: LayoutContract>(
    data: &[u8],
    address: &Address,
    program_id: &Address,
) -> ProgramResult {
    let parts = T::SEED_PARTS;
    if parts.len() > 15 {
        return Err(ProgramError::InvalidSeeds);
    }
    let shift = layout::seed_shift::<T>(data.len());
    let paired = if T::PAIRED {
        layout::decode_seed_pair::<T>(data)?.seed.to_le_bytes()
    } else {
        [0; 8]
    };
    let mut recipe: [&[u8]; 16] = [&[]; 16];
    for (slot, part) in recipe.iter_mut().zip(parts) {
        *slot = match *part {
            layout::SeedPart::Fixed(bytes) => bytes,
            layout::SeedPart::Stored { offset, len } => {
                let start = offset.saturating_add(shift);
                data.get(start..start.saturating_add(len))
                    .ok_or(ProgramError::InvalidSeeds)?
            }
            layout::SeedPart::Paired => &paired,
        };
    }
    let stored_bump = if T::KEEPS_BUMP {
        data.get(layout::kept_bump_at::<T>(data.len())).copied()
    } else if !T::TAG0 {
        let (offset, len) = T::SEED_BLOCK;
        (offset + len)
            .checked_sub(1)
            .and_then(|at| data.get(at.saturating_add(shift)))
            .copied()
    } else {
        None
    };
    match stored_bump {
        Some(0) => Err(ProgramError::InvalidSeeds),
        Some(bump) => {
            let nonce = [bump];
            recipe[parts.len()] = &nonce;
            pda::verify_pda_address(&recipe[..=parts.len()], program_id, address)
        }
        None => pda::find_bump_for_address(&recipe[..parts.len()], program_id, address).map(|_| ()),
    }
}
