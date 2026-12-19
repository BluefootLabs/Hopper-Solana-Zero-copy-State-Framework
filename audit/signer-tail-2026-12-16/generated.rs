//! Migration and read/write probes for accounts funded by the normal vault.
#![cfg_attr(target_os = "solana", no_std)]

use hopper::{migration::SignerTail, prelude::*};

hopper::nostd_runtime!();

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

#[derive(Accounts)]
pub struct Change<'info> {
    pub authority: Signer<'info>,
    #[account(mut)]
    pub vault: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct Read<'info> {
    pub authority: Signer<'info>,
    pub vault: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct Deposit<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,
    #[account(mut)]
    pub vault: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}

#[program(profile = "tiny")]
mod upgrades {
    use super::*;

    #[instruction(0)]
    pub fn adopt(ctx: Ctx<Change>, bump: u8) -> ProgramResult {
        First::adopt(
            ctx.accounts.vault.as_account(),
            ctx.accounts.authority.as_account(),
            ctx.program_id(),
            bump,
        )
    }

    #[instruction(1)]
    pub fn upgrade(ctx: Ctx<Change>, tier: u8) -> ProgramResult {
        Second::migrate_from::<Vault, 1>(
            ctx.accounts.vault.as_account(),
            ctx.accounts.authority.as_account(),
            ctx.program_id(),
            |v| {
                Ok(Extended {
                    balance: v.balance,
                    deposits: v.deposits,
                    tier,
                })
            },
        )
    }

    #[instruction(2)]
    pub fn check(ctx: Ctx<Read>) -> ProgramResult {
        Second::read(
            ctx.accounts.vault.as_account(),
            ctx.accounts.authority.as_account(),
            ctx.program_id(),
            |v| {
                require!(v.balance.get() > 0, ProgramError::InsufficientFunds);
                Ok(())
            },
        )
    }

    #[instruction(3)]
    pub fn deposit(ctx: Ctx<Deposit>, amount: u64) -> ProgramResult {
        require!(amount > 0, ProgramError::InvalidArgument);
        let authority = ctx.accounts.authority.as_account();
        let vault = ctx.accounts.vault.as_account();
        Second::update(vault, authority, ctx.program_id(), |v| {
            v.balance.checked_add_assign(amount)?;
            v.deposits.checked_add_assign(1)
        })?;
        hopper::system::Transfer {
            from: authority,
            to: vault,
            lamports: amount,
        }
        .invoke()
    }
}
