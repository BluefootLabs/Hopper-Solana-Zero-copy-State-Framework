//! The only input account is the vault. Neither authority nor seeds are instruction data.
#![cfg_attr(target_os = "solana", no_std)]

use hopper::prelude::*;

hopper::nostd_runtime!();
pub const SEED: &[u8] = b"vault";

#[hopper::managed::account(seeds = [SEED, authority: Address], any_bump)]
pub struct Vault {
    pub balance: u64,
    pub deposits: u64,
}

mod other {
    use super::{Address, SEED};

    #[hopper::managed::account(seeds = [SEED, authority: Address], any_bump)]
    pub struct Vault {
        pub balance: u64,
        pub total_deposits: u64,
    }
}

const _: () = {
    assert!(Vault::LEN == other::Vault::LEN);
    assert!(Vault::LAYOUT_ID[0] & 63 == other::Vault::LAYOUT_ID[0] & 63);
    assert!(u64::from_le_bytes(Vault::LAYOUT_ID) != u64::from_le_bytes(other::Vault::LAYOUT_ID));
};

#[derive(Accounts)]
pub struct Inspect<'info> {
    pub vault: UncheckedAccount<'info>,
}

#[program(profile = "tiny")]
mod inspect {
    use super::*;

    #[instruction(0)]
    pub fn original(ctx: Ctx<Inspect>, bump: u8) -> ProgramResult {
        Vault::verify_origin(ctx.accounts.vault.as_account(), ctx.program_id(), bump)
    }

    #[instruction(1)]
    pub fn renamed(ctx: Ctx<Inspect>, bump: u8) -> ProgramResult {
        other::Vault::verify_origin(ctx.accounts.vault.as_account(), ctx.program_id(), bump)
    }
}
