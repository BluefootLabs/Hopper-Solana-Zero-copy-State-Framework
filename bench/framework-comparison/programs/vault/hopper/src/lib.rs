//! A SOL vault: one account per authority, four instructions.
//!
//! The vault sits at the address derived from `"vault"` and its authority.
//! It keeps the lamports deposited into it, a running balance and a count
//! of deposits. Only the authority deposits, withdraws and closes.
//!
//! - `seeds = [SEED, authority: Address]` on the layout declares the
//!   derivation once. `init` creates the account when `Initialize` binds,
//!   signs the creation with those seeds and the bump the instruction
//!   carries, and stores the authority and a final tag after the fields.
//! - `deposit`, `withdraw` and `close` name the same seeds. The context
//!   checks the owner, the exact length and the tag, then compares the
//!   signer with the stored authority. No hash runs after creation.
//! - The vault is `StateMut`, validated once and held, so `vault.balance`
//!   is the account's own bytes. `deposit` lends it to the System program
//!   for the one call that credits it.
//! - `withdraw` moves lamports out of the program-owned vault directly.
//! - `close = authority` pays the vault's lamports to the authority after
//!   `close` returns, and `close` refuses a vault that still holds a
//!   balance.
//!
//! The account is 49 bytes: balance, deposits, authority, final tag. No
//! header leads it, and it keeps no bump because it never signs.
//!
//! Instruction data: `[0, bump]` initializes, `[1, amount]` deposits,
//! `[2, amount]` withdraws, `[3]` closes. Amounts are eight little-endian
//! bytes.
#![cfg_attr(target_os = "solana", no_std)]

use hopper::prelude::*;

hopper::nostd_runtime!();

pub const SEED: &[u8] = b"vault";

// Creation takes whichever valid bump the caller passes, as the Pina and
// Pinocchio vaults this is measured next to do.
#[cfg(not(feature = "canonical-bump"))]
#[account(tag0, seeds = [SEED, authority: Address], any_bump)]
pub struct Vault {
    pub balance: u64,
    pub deposits: u64,
}

// With `canonical-bump`, creation proves the bump is the canonical one, so
// an authority has one vault. That is the promise the Quasar and Anchor
// vaults make by searching for the bump on chain.
#[cfg(feature = "canonical-bump")]
#[account(tag0, seeds = [SEED, authority: Address])]
pub struct Vault {
    pub balance: u64,
    pub deposits: u64,
}

#[derive(Accounts)]
#[instruction(bump: u8)]
pub struct Initialize<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    #[account(init, payer = authority, seeds = [SEED, authority], bump = bump)]
    pub vault: InitAccount<'info, Vault>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Deposit<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    #[account(seeds = [SEED, authority])]
    pub vault: StateMut<'info, Vault>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Withdraw<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    #[account(seeds = [SEED, authority])]
    pub vault: StateMut<'info, Vault>,
}

#[derive(Accounts)]
pub struct Close<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    #[account(seeds = [SEED, authority], close = authority)]
    pub vault: StateMut<'info, Vault>,
}

#[program(profile = "tiny")]
mod vault_program {
    use super::*;

    #[instruction(0)]
    pub fn initialize(_ctx: Ctx<Initialize>, _bump: u8) -> ProgramResult {
        Ok(())
    }

    #[instruction(1)]
    pub fn deposit(ctx: Ctx<Deposit>, amount: u64) -> ProgramResult {
        require!(amount > 0, ProgramError::InvalidArgument);
        ctx.accounts.vault.balance.checked_add_assign(amount)?;
        ctx.accounts.vault.deposits.checked_add_assign(1)?;

        let authority = ctx.accounts.authority.as_account();
        hopper::system::Transfer {
            from: authority,
            to: ctx.accounts.vault.release(),
            lamports: amount,
        }
        .invoke()
    }

    #[instruction(2)]
    pub fn withdraw(ctx: Ctx<Withdraw>, amount: u64) -> ProgramResult {
        require!(amount > 0, ProgramError::InvalidArgument);
        ctx.accounts
            .vault
            .balance
            .checked_sub_assign(amount)
            .map_err(|_| ProgramError::InsufficientFunds)?;
        transfer_lamports(
            ctx.accounts.vault.as_account(),
            ctx.accounts.authority.as_account(),
            amount,
        )
    }

    #[instruction(3)]
    pub fn close(ctx: Ctx<Close>) -> ProgramResult {
        require!(
            ctx.accounts.vault.balance.get() == 0,
            ProgramError::InvalidAccountData
        );
        Ok(())
    }
}
