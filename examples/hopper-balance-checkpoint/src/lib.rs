#![cfg_attr(target_os = "solana", no_std)]
use hopper::prelude::*;
use hopper::token::{SplMint, SplTokenAccount};

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 102, indexed(field = amounts))]
pub struct Checkpoints {
    pub amounts: [WireU64; 16],
}

#[derive(Accounts)]
#[instruction(id: u64)]
pub struct Open<'info> {
    #[account(mut)]
    pub wallet: Signer<'info>,
    #[account(init, payer = wallet, space = Checkpoints::LEN, indexed_page(wallet, id))]
    pub page: InitAccount<'info, Checkpoints>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Capture<'info> {
    pub wallet: Signer<'info>,
    pub mint: ExternalAccount<'info, SplMint>,
    #[cfg_attr(not(feature = "generic-seeds"), account(associated_token::mint = *mint.address(), associated_token::authority = *wallet.address()))]
    #[cfg_attr(feature = "generic-seeds", account(
        seeds = [wallet.address().as_array(), hopper::address!("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA").as_array(), mint.address().as_array()],
        bump, seeds::program = hopper::address!("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL")
    ))]
    pub holding: ExternalAccount<'info, SplTokenAccount>,
}

#[program(max_accounts = 4, sealed)]
pub mod checkpoints {
    use super::*;

    #[instruction(0, ctx_args = 1)]
    pub fn open(ctx: Ctx<Open>, id: u64) -> ProgramResult {
        ctx.init_page(id)
    }

    #[instruction(1)]
    #[records(Checkpoints.amounts, mut recorded = wallet[id])]
    pub fn capture(ctx: Ctx<Capture>, id: u64, minimum: u64) -> ProgramResult {
        let a = &ctx.accounts;
        let holding = a.holding.view()?;
        if !a.mint.view()?.is_initialized()
            || !holding.is_initialized()
            || holding.mint() != *a.mint.key()
            || holding.authority() != *a.wallet.key()
        {
            return Err(ProgramError::InvalidAccountData);
        }
        let amount = holding.amount();
        if amount < minimum {
            return Err(ProgramError::InsufficientFunds);
        }
        recorded.set(amount);
        Ok(())
    }
}

hopper::program_manifest! { program = checkpoints, layouts = [Checkpoints], events = [] }
