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
pub struct Deposit<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,
    #[account(mut)]
    pub vault: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Exit<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,
    #[account(mut)]
    pub vault: UncheckedAccount<'info>,
}

#[derive(Accounts)]
#[instruction(bump:u8)]
pub struct Initialize<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,
    #[account(init, payer = authority, seeds = [SEED, authority], bump = bump)]
    pub vault: InitAccount<'info, Vault>,
    pub system_program: Program<'info, System>,
}

fn extend(v: &Vault) -> Result<Extended, ProgramError> {
    Ok(Extended {
        balance: v.balance,
        deposits: v.deposits,
        tier: 1,
    })
}

#[program(profile = "tiny")]
mod upgrades {
    use super::*;

    #[instruction(0)]
    pub fn initialize(ctx: Ctx<Initialize>, bump: u8) -> ProgramResult {
        let a = ctx.accounts.vault.as_account();
        let s = ctx.accounts.authority.as_account();
        First::adopt(a, s, ctx.program_id(), bump)?;
        Second::migrate_from::<Vault, 1>(a, s, ctx.program_id(), extend)
    }

    #[instruction(1)]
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

    #[instruction(2)]
    pub fn withdraw(ctx: Ctx<Exit>, amount: u64) -> ProgramResult {
        require!(amount > 0, ProgramError::InvalidArgument);
        let a = ctx.accounts.vault.as_account();
        let s = ctx.accounts.authority.as_account();
        Second::update(a, s, ctx.program_id(), |v| {
            v.balance
                .checked_sub_assign(amount)
                .map_err(|_| ProgramError::InsufficientFunds)
        })?;
        transfer_lamports(a, s, amount)
    }

    #[instruction(3)]
    pub fn close(ctx: Ctx<Exit>) -> ProgramResult {
        let a = ctx.accounts.vault.as_account();
        let s = ctx.accounts.authority.as_account();
        Second::read(a, s, ctx.program_id(), |v| {
            require!(v.balance.get() == 0, ProgramError::InvalidAccountData);
            Ok(())
        })?;
        a.close_to(s, ctx.program_id())
    }

    #[instruction(4)]
    pub fn upgrade(ctx: Ctx<Change>, bump: u8) -> ProgramResult {
        let a = ctx.accounts.vault.as_account();
        let s = ctx.accounts.authority.as_account();
        First::adopt(a, s, ctx.program_id(), bump)?;
        Second::migrate_from::<Vault, 1>(a, s, ctx.program_id(), extend)
    }
}
