//! Marinade pause and resume compatibility fixture for a private validator.
#![no_std]

use hopper::prelude::*;

hopper::declare_program!(marinade, "idl.json");
hopper::nostd_runtime!();
#[cfg(target_os = "solana")]
hopper::program_entrypoint!(process);

use marinade::accounts::{State, StateFixed};
const PAUSE: [u8; 8] = [211, 22, 221, 251, 74, 121, 193, 47];
const RESUME: [u8; 8] = [1, 166, 51, 170, 127, 32, 141, 206];
const PAUSED_OFFSET: usize = core::mem::offset_of!(StateFixed, paused);

fn state_fields(raw: &[u8]) -> Result<(&Address, bool), ProgramError> {
    let tag = raw.first_chunk::<8>().ok_or(ProgramError::Custom(3001))?;
    if tag != &State::DISCRIMINATOR {
        return Err(ProgramError::Custom(3002));
    }
    const INVALID: ProgramError = ProgramError::Custom(3003);
    let state = State::from_bytes(raw).map_err(|_| INVALID)?;
    // The fixed overlay accepts every bit pattern. Anchor's Borsh decoder
    // requires canonical boolean bytes, including the second stored flag.
    if raw[PAUSED_OFFSET] > 1
        || raw[core::mem::offset_of!(StateFixed, withdraw_stake_account_enabled)] > 1
    {
        return Err(INVALID);
    }
    // The SDK's final dynamic field is DelinquentUpgraderState. Its three
    // variants carry (u32,u64,u64), (u32,u64), or no payload. Two FeeCents
    // values follow. Borsh accepts trailing account allocation.
    let tail = &raw[State::FIXED_LEN..];
    let payload = match tail.first() {
        Some(0) => 20,
        Some(1) => 12,
        Some(2) => 0,
        _ => return Err(INVALID),
    };
    if tail.len() < 1 + payload + 2 * core::mem::size_of::<u32>() {
        return Err(INVALID);
    }
    Ok((&state.pause_authority, state.paused.get()))
}

pub fn process(id: &Address, accounts: &[AccountView], data: &[u8]) -> ProgramResult {
    if id != &marinade::ID {
        return Err(ProgramError::Custom(4100));
    }
    let selector = data.first_chunk::<8>().ok_or(ProgramError::Custom(100))?;
    let pause = match *selector {
        PAUSE => true,
        RESUME => false,
        _ => return Err(ProgramError::Custom(101)),
    };
    let [account, authority, extra @ ..] = accounts else {
        return Err(ProgramError::Custom(3005));
    };
    if account.lamports() == 0
        && account
            .check_owned_by(&Address::new_from_array([0; 32]))
            .is_ok()
    {
        return Err(ProgramError::Custom(3012));
    }
    account
        .check_owned_by(id)
        .map_err(|_| ProgramError::Custom(3007))?;
    {
        let raw = account.try_borrow()?;
        let (expected, paused) = state_fields(&raw)?;
        authority
            .check_signer()
            .map_err(|_| ProgramError::Custom(3010))?;
        if !account.is_writable() {
            return Err(ProgramError::Custom(2000));
        }
        if authority.address() != expected {
            return Err(ProgramError::Custom(6078));
        }
        if !extra.is_empty() {
            return Err(ProgramError::Custom(6012));
        }
        if paused == pause {
            return Err(ProgramError::Custom(if pause { 6075 } else { 6076 }));
        }
    }
    account.try_borrow_mut()?[PAUSED_OFFSET] = u8::from(pause);
    if pause {
        marinade::events::EmergencyPauseEvent {
            state: account.address(),
        }
        .emit(&mut [0; marinade::events::EmergencyPauseEvent::WIRE_LEN])
    } else {
        marinade::events::ResumeEvent {
            state: account.address(),
        }
        .emit(&mut [0; marinade::events::ResumeEvent::WIRE_LEN])
    }
}
