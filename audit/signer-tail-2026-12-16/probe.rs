//! Migration and read/write probes for accounts funded by the normal vault.
#![cfg_attr(target_os = "solana", no_std)]

use hopper::{migration::SignerTail, prelude::*};

hopper::nostd_runtime!();
#[cfg(target_os = "solana")]
hopper::program_entrypoint!(process, 3);

pub const SEED: &[u8] = b"vault";

#[account(tag0, seeds = [SEED, authority: Address], any_bump)]
pub struct Vault {
    pub balance: u64,
    pub deposits: u64,
}

#[account(tag0, seeds = [SEED, authority: Address], any_bump)]
pub struct Extended {
    pub balance: u64,
    pub deposits: u64,
    #[check(value <= 10)]
    pub tier: u8,
}

type First = SignerTail<Vault, 49, 1>;
type Second = SignerTail<Extended, 49, 2>;

pub fn process(pid: &Address, accounts: &[AccountView<'_>], data: &[u8]) -> ProgramResult {
    match (accounts, data) {
        ([s, a], [0, bump]) => First::adopt(a, s, pid, *bump),
        ([s, a], [1, tier]) => Second::migrate_from::<Vault, 1>(a, s, pid, |v| {
            Ok(Extended {
                balance: v.balance,
                deposits: v.deposits,
                tier: *tier,
            })
        }),
        ([s, a], [2]) => Second::read(a, s, pid, |v| {
            require!(v.balance.get() > 0, ProgramError::InsufficientFunds);
            Ok(())
        }),
        ([s, a, system], [3, amount @ ..]) => {
            system.check_address(&Address::new_from_array([0; 32]))?;
            require!(system.executable(), ProgramError::IncorrectProgramId);
            let amount = u64::from_le_bytes(
                amount
                    .try_into()
                    .map_err(|_| ProgramError::InvalidInstructionData)?,
            );
            require!(amount > 0, ProgramError::InvalidArgument);
            Second::update(a, s, pid, |v| {
                v.balance.checked_add_assign(amount)?;
                v.deposits.checked_add_assign(1)
            })?;
            hopper::system::Transfer {
                from: s,
                to: a,
                lamports: amount,
            }
            .invoke()
        }
        _ => Err(ProgramError::InvalidInstructionData),
    }
}
