//! Compatibility fixture for Orca's set_fee_rate instruction.
#![no_std]

use hopper::prelude::*;

hopper::declare_program!(orca, "idl.json");
hopper::nostd_runtime!();
#[cfg(target_os = "solana")]
hopper::program_entrypoint!(process);

const PROGRAM: Address = hopper::address!("whirLbMiicVdio4qvUfM5KAg6Ct8VwpYzGff3uctyCc");
const SELECTOR: [u8; 8] = [53, 243, 137, 65, 8, 140, 158, 6];
const MAX_FEE_RATE: u16 = 60_000;

fn owner(account: &AccountView, id: &Address) -> ProgramResult {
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
    Ok(())
}

fn discriminator(bytes: &[u8], expected: &[u8; 8]) -> ProgramResult {
    let actual = bytes.first_chunk::<8>().ok_or(ProgramError::Custom(3001))?;
    if actual != expected {
        return Err(ProgramError::Custom(3002));
    }
    Ok(())
}

pub fn process(id: &Address, accounts: &[AccountView], data: &[u8]) -> ProgramResult {
    if id != &PROGRAM {
        return Err(ProgramError::Custom(4100));
    }
    let (selector, args) = data.split_at_checked(8).ok_or(ProgramError::Custom(100))?;
    if selector != SELECTOR {
        return Err(ProgramError::Custom(101));
    }
    let rate = u16::from_le_bytes(*args.first_chunk().ok_or(ProgramError::Custom(102))?);
    let [config, pool, signer, ..] = accounts else {
        return Err(ProgramError::Custom(3005));
    };
    owner(config, id)?;
    let authority = {
        let data = config.try_borrow()?;
        discriminator(&data, &orca::accounts::WhirlpoolsConfig::DISCRIMINATOR)?;
        orca::accounts::WhirlpoolsConfig::from_bytes(&data)
            .map_err(|_| ProgramError::Custom(3003))?
            .fee_authority
    };
    owner(pool, id)?;
    let config_key = {
        let data = pool.try_borrow()?;
        discriminator(&data, &orca::accounts::Whirlpool::DISCRIMINATOR)?;
        orca::accounts::Whirlpool::from_bytes(&data)
            .map_err(|_| ProgramError::Custom(3003))?
            .whirlpools_config
    };
    signer
        .check_signer()
        .map_err(|_| ProgramError::Custom(3010))?;
    if !pool.is_writable() {
        return Err(ProgramError::Custom(2000));
    }
    if &config_key != config.address() {
        return Err(ProgramError::Custom(2001));
    }
    if signer.address() != &authority {
        return Err(ProgramError::Custom(2012));
    }
    if rate > MAX_FEE_RATE {
        return Err(ProgramError::Custom(6028));
    }
    const OFFSET: usize = core::mem::offset_of!(orca::accounts::WhirlpoolFixed, fee_rate);
    pool.try_borrow_mut()?[OFFSET..OFFSET + 2].copy_from_slice(&rate.to_le_bytes());
    Ok(())
}
