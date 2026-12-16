//! A token stipend: one account per payee that pays out of a purse it
//! signs for.
//!
//! A funder opens a stipend for a payee with a limit, then funds the purse:
//! a token account whose authority is the stipend's own address. The payee
//! draws from the purse up to the limit. Nobody holds a key for the purse.
//! The stipend signs each payment with the seeds and the bump it stores.
//!
//! - `seeds = [SEED, payee: Address]` on the layout declares the derivation
//!   once. `init` creates the account when `Open` binds, signs the creation
//!   with those seeds and the bump the instruction carries, and stores the
//!   payee and the bump after the fields.
//! - `draw` names the same seeds. The context checks the owner and the
//!   layout, then compares the signer with the stored payee. No hash runs.
//! - The handler reads the bump with `seeds()` and signs the token transfer
//!   with it. The stored seeds are sealed: no handler writes them, so the
//!   address this account signs for is the one it was created at.
//!
//! The default build stores no header. The account is 50 bytes: limit,
//! drawn, payee, bump, final tag. `keep_bump` is what keeps the bump before
//! the tag, so the account can sign. With the `header9` feature the account
//! leads with the nine-byte header and is 58 bytes: header, limit, drawn,
//! payee, bump.
//!
//! Instruction data: `[0, limit, bump]` opens, `[1, amount, decimals]`
//! draws. The limit and the amount are eight little-endian bytes.
#![cfg_attr(target_os = "solana", no_std)]

use hopper::prelude::*;
use hopper::token::TransferChecked;

hopper::nostd_runtime!();

pub const SEED: &[u8] = b"stipend";

#[cfg(not(feature = "header9"))]
#[account(tag0, keep_bump, seeds = [SEED, payee: Address], any_bump)]
pub struct Stipend {
    pub limit: u64,
    pub drawn: u64,
}

#[cfg(feature = "header9")]
#[account(tag9, seeds = [SEED, payee: Address], any_bump)]
pub struct Stipend {
    pub limit: u64,
    pub drawn: u64,
}

#[derive(Accounts)]
#[instruction(limit: u64, bump: u8)]
pub struct Open<'info> {
    #[account(mut)]
    pub funder: Signer<'info>,

    pub payee: UncheckedAccount<'info>,

    #[account(init, payer = funder, seeds = [SEED, payee], bump = bump)]
    pub stipend: StateMut<'info, Stipend>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Draw<'info> {
    pub payee: Signer<'info>,

    #[account(seeds = [SEED, payee])]
    pub stipend: StateMut<'info, Stipend>,

    #[account(mut)]
    pub purse: UncheckedAccount<'info>,

    pub mint: UncheckedAccount<'info>,

    #[account(mut)]
    pub wallet: UncheckedAccount<'info>,

    pub token_program: Program<'info, TokenId>,
}

#[program(profile = "tiny")]
mod stipend_program {
    use super::*;

    #[instruction(0)]
    pub fn open(ctx: Ctx<Open>, limit: u64, _bump: u8) -> ProgramResult {
        require!(limit > 0, ProgramError::InvalidArgument);
        ctx.accounts.stipend.limit.set(limit);
        Ok(())
    }

    #[instruction(1)]
    pub fn draw(ctx: Ctx<Draw>, amount: u64, decimals: u8) -> ProgramResult {
        require!(amount > 0, ProgramError::InvalidArgument);
        let stipend = &mut ctx.accounts.stipend;
        stipend.drawn.checked_add_assign(amount)?;
        require!(
            stipend.drawn.get() <= stipend.limit.get(),
            ProgramError::InsufficientFunds
        );

        // The stipend's own seeds, with the bump its creation was signed
        // with.
        let bump = [stipend.seeds()?.bump];
        let seeds = hopper::seeds!(SEED, ctx.accounts.payee.key().as_array(), &bump);
        let signers = [hopper::cpi::Signer::from(&seeds)];
        TransferChecked {
            from: ctx.accounts.purse.as_account(),
            mint: ctx.accounts.mint.as_account(),
            to: ctx.accounts.wallet.as_account(),
            authority: ctx.accounts.stipend.release(),
            amount,
            decimals,
        }
        .invoke_signed(&signers)
    }
}
