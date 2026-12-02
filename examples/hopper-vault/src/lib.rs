//! # Hopper Vault Example
//!
//! Macro-first SOL vault using Hopper's first-touch API:
//! `#[account]`, `#[derive(Accounts)]`, `Ctx<T>`, and `ctx.accounts.*`.
//!
//! `deposit`, `withdraw` and `close` declare the vault
//! `StateMut<'info, Vault>`: it is validated once and held for the handler,
//! so `vault.balance` is the account's own bytes. `deposit` shows the one
//! thing a held account has to be released for, a CPI that names it
//! writable, and returns the new balance as return data. `close` declares
//! `close = authority`, which runs after the handler returns.
//!
//! Instructions:
//! - `0` = Initialize vault
//! - `1` = Deposit SOL, returns the new balance
//! - `2` = Withdraw SOL
//! - `3` = Close the vault, returns the balance it held

#![cfg_attr(target_os = "solana", no_std)]
#![allow(dead_code, unused_variables)]

use hopper::prelude::*;

#[cfg(target_os = "solana")]
mod __hopper_sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

/// Account DSL alternative for teams that want the older systems-style context.
mod dsl;

#[cfg(test)]
mod tests;

// --- State ----------------------------------------------------------

mod state;
pub use state::{Vault, VaultFields};

// --- Errors ---------------------------------------------------------

hopper::hopper_error! {
    base = 6000;
    Unauthorized,
    InsufficientBalance,
    ZeroAmount,
}

// --- Contexts -------------------------------------------------------

#[derive(Accounts)]
pub struct Initialize<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,

    #[account(init, payer = payer, space = Vault::INIT_SPACE)]
    pub vault: InitAccount<'info, Vault>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Deposit<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    #[account(has_one = authority)]
    pub vault: StateMut<'info, Vault>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Withdraw<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    #[account(has_one = authority)]
    pub vault: StateMut<'info, Vault>,
}

#[derive(Accounts)]
pub struct Close<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    #[account(has_one = authority, close = authority)]
    pub vault: StateMut<'info, Vault>,
}

#[program]
mod vault_program {
    use super::*;

    #[instruction(0)]
    pub fn initialize(ctx: Ctx<Initialize>) -> ProgramResult {
        ctx.init_vault_with(VaultFields {
            authority: *ctx.accounts.payer.key(),
            balance: 0,
            bump: 0,
        })
    }

    #[instruction(1)]
    pub fn deposit(ctx: Ctx<Deposit>, amount: u64) -> Result<u64, ProgramError> {
        hopper::hopper_require!(amount > 0, ZeroAmount);

        // The System Program credits the vault, so the vault is released
        // for the call and held again when it returns.
        let authority = ctx.accounts.authority.as_account();
        ctx.accounts.vault.lend_mut(|vault| {
            hopper::system::Transfer {
                from: authority,
                to: vault,
                lamports: amount,
            }
            .invoke()
        })?;

        ctx.accounts.vault.balance.checked_add_assign(amount)?;
        Ok(ctx.accounts.vault.balance.get())
    }

    #[instruction(2)]
    pub fn withdraw(ctx: Ctx<Withdraw>, amount: u64) -> ProgramResult {
        hopper::hopper_require!(amount > 0, ZeroAmount);
        hopper::hopper_require!(
            ctx.accounts.vault.balance.get() >= amount,
            InsufficientBalance
        );
        ctx.accounts.vault.balance.checked_sub_assign(amount)?;

        // The vault is program-owned, so withdraw debits lamports directly
        // after Hopper has validated authority and account layout. A held
        // account's balance is not part of its data borrow.
        transfer_lamports(
            ctx.accounts.vault.as_account(),
            ctx.accounts.authority.as_account(),
            amount,
        )
    }

    /// `close = authority` pays the vault's lamports to the authority after
    /// this returns `Ok`.
    #[instruction(3)]
    pub fn close(ctx: Ctx<Close>) -> Result<u64, ProgramError> {
        Ok(ctx.accounts.vault.balance.get())
    }
}

// The manifest a client is generated from: the instructions, their accounts
// and what `deposit` and `close` return.
hopper::program_manifest! {
    program = vault_program,
    layouts = [Vault],
}

impl<'info> Initialize<'info> {
    pub fn initialize(&self) -> ProgramResult {
        let mut vault = self.vault.get_mut_after_init()?;
        vault.set_fields(VaultFields {
            authority: *self.payer.key(),
            balance: 0,
            bump: 0,
        })
    }
}
