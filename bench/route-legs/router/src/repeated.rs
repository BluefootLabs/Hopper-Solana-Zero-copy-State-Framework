//! Repeated CPIs to one account topology with distinct borrowed payloads.

use super::MAX_LEG_ACCOUNTS;
use hopper::prelude::*;

pub fn process_instruction<'info>(
    _program: &Address,
    accounts: &'info [AccountView<'info>],
    data: &[u8],
) -> ProgramResult {
    let (called, run) = accounts
        .split_first()
        .ok_or(ProgramError::NotEnoughAccountKeys)?;
    let (&count, payloads) = data
        .split_first()
        .ok_or(ProgramError::InvalidInstructionData)?;
    if payloads.len() != count as usize * 8 {
        return Err(ProgramError::InvalidInstructionData);
    }
    if count == 0 {
        return Ok(());
    }
    let mut builder = hopper::cpi::DynCpi::<MAX_LEG_ACCOUNTS, 0>::new(called.address());
    for account in run {
        builder.push_account(account, account.is_writable(), account.is_signer())?;
    }

    // Both builds resolve the same account topology once and borrow
    // payloads directly. Only the prepared build retains native metas.
    #[cfg(feature = "alias-relay")]
    {
        builder.with_prepared_allow_aliases(|call| {
            for payload in payloads.chunks_exact(8) {
                call.invoke(payload)?;
            }
            Ok(())
        })
    }

    #[cfg(all(feature = "prepared-relay", not(feature = "alias-relay")))]
    {
        builder.with_prepared(|call| {
            for payload in payloads.chunks_exact(8) {
                call.invoke(payload)?;
            }
            Ok(())
        })
    }

    #[cfg(not(feature = "prepared-relay"))]
    {
        for payload in payloads.chunks_exact(8) {
            builder.invoke_with_data(payload)?;
        }
        Ok(())
    }
}
