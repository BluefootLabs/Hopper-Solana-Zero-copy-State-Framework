//! Compiled fixture: token accounts, mints and associated token accounts
//! created by `init` and `init_if_needed` from the constraints that describe
//! them. Each handler does nothing but run the generated helper, so what the
//! tests observe is what the derive produced.
#![cfg_attr(target_os = "solana", no_std)]
#![cfg_attr(not(target_os = "solana"), allow(dead_code))]

use hopper::prelude::*;

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

pub const VAULT_SEED: &[u8] = b"vault";
pub const MINT_SEED: &[u8] = b"mint";

/// A token account at an address that signs, under SPL Token.
#[derive(Accounts)]
pub struct OpenVault<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    pub mint: UncheckedAccount<'info>,
    pub holder: UncheckedAccount<'info>,
    #[account(init, payer = payer, token::mint = mint, token::authority = holder)]
    pub vault: Signer<'info>,
    pub token_program: Program<'info, TokenId>,
    pub system_program: Program<'info, System>,
}

/// The same account, accepted when it already exists. Its address proves
/// nothing about who created it, so an existing account has to be untouched.
#[derive(Accounts)]
pub struct EnsureVault<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    pub mint: UncheckedAccount<'info>,
    pub holder: UncheckedAccount<'info>,
    #[account(init_if_needed, payer = payer, token::mint = mint, token::authority = holder)]
    pub vault: UncheckedAccount<'info>,
    pub token_program: Program<'info, TokenId>,
    pub system_program: Program<'info, System>,
}

/// A token account at an address derived from its mint, under whichever
/// token program the instruction carries.
#[derive(Accounts)]
pub struct OpenDerived<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    pub mint: UncheckedAccount<'info>,
    pub holder: UncheckedAccount<'info>,
    #[account(
        init,
        payer = payer,
        seeds = [VAULT_SEED, mint.address().as_array()],
        bump,
        token::mint = mint,
        token::authority = holder,
        token::token_program = token_program,
    )]
    pub vault: UncheckedAccount<'info>,
    pub token_program: Interface<'info, TokenPrograms>,
    pub system_program: Program<'info, System>,
}

/// The derived account, accepted when it already exists. Only this program
/// signs for the address, so what the holder did to the account since is the
/// holder's business.
#[derive(Accounts)]
pub struct EnsureDerived<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    pub mint: UncheckedAccount<'info>,
    pub holder: UncheckedAccount<'info>,
    #[account(
        init_if_needed,
        payer = payer,
        seeds = [VAULT_SEED, mint.address().as_array()],
        bump,
        token::mint = mint,
        token::authority = holder,
        token::token_program = token_program,
    )]
    pub vault: UncheckedAccount<'info>,
    pub token_program: Interface<'info, TokenPrograms>,
    pub system_program: Program<'info, System>,
}

/// A token account whose holder can never be changed. The dispatcher creates
/// it before the handler runs.
#[derive(Accounts)]
pub struct OpenImmutable<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    pub mint: UncheckedAccount<'info>,
    pub holder: UncheckedAccount<'info>,
    #[account(
        init,
        auto,
        payer = payer,
        token::mint = mint,
        token::authority = holder,
        token::token_program = token_program,
        extensions::immutable_owner,
    )]
    pub vault: Signer<'info>,
    pub token_program: Interface<'info, TokenPrograms>,
    pub system_program: Program<'info, System>,
}

/// A wallet's associated token account.
#[derive(Accounts)]
pub struct OpenAssociated<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    pub wallet: UncheckedAccount<'info>,
    pub mint: UncheckedAccount<'info>,
    #[account(
        init,
        payer = payer,
        associated_token::mint = mint,
        associated_token::authority = wallet,
        associated_token::token_program = token_program,
    )]
    pub tokens: UncheckedAccount<'info>,
    pub token_program: Interface<'info, TokenPrograms>,
    pub associated_token_program: Program<'info, AssociatedTokenId>,
    pub system_program: Program<'info, System>,
}

/// The associated token account, accepted when it already exists.
#[derive(Accounts)]
pub struct EnsureAssociated<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    pub wallet: UncheckedAccount<'info>,
    pub mint: UncheckedAccount<'info>,
    #[account(
        init_if_needed,
        payer = payer,
        associated_token::mint = mint,
        associated_token::authority = wallet,
        associated_token::token_program = token_program,
    )]
    pub tokens: UncheckedAccount<'info>,
    pub token_program: Interface<'info, TokenPrograms>,
    pub associated_token_program: Program<'info, AssociatedTokenId>,
    pub system_program: Program<'info, System>,
}

/// An associated token account whose constraints name no token program, so
/// it is an SPL Token account, in a context whose program slot would take
/// either token program.
#[derive(Accounts)]
pub struct OpenAssociatedDefault<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    pub wallet: UncheckedAccount<'info>,
    pub mint: UncheckedAccount<'info>,
    #[account(
        init,
        payer = payer,
        associated_token::mint = mint,
        associated_token::authority = wallet,
    )]
    pub tokens: UncheckedAccount<'info>,
    pub token_program: Interface<'info, TokenPrograms>,
    pub associated_token_program: Program<'info, AssociatedTokenId>,
    pub system_program: Program<'info, System>,
}

/// The same, with a program slot that checks nothing.
#[derive(Accounts)]
pub struct OpenAssociatedUnchecked<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    pub wallet: UncheckedAccount<'info>,
    pub mint: UncheckedAccount<'info>,
    #[account(
        init,
        payer = payer,
        associated_token::mint = mint,
        associated_token::authority = wallet,
        associated_token::token_program = token_program,
    )]
    pub tokens: UncheckedAccount<'info>,
    pub token_program: UncheckedAccount<'info>,
    pub associated_token_program: Program<'info, AssociatedTokenId>,
    pub system_program: Program<'info, System>,
}

/// A mint at an address that signs. Its decimals come from the instruction.
#[derive(Accounts)]
#[instruction(decimals: u8)]
pub struct CreateMint<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    pub authority: UncheckedAccount<'info>,
    #[account(
        init,
        payer = payer,
        mint::decimals = decimals,
        mint::authority = authority,
        mint::freeze_authority = authority,
    )]
    pub mint: Signer<'info>,
    pub token_program: Program<'info, TokenId>,
    pub system_program: Program<'info, System>,
}

/// A Token-2022 mint with extensions, at an address derived from its
/// authority, accepted when it already exists.
#[derive(Accounts)]
pub struct EnsureMint<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    pub authority: UncheckedAccount<'info>,
    #[account(
        init_if_needed,
        payer = payer,
        seeds = [MINT_SEED, authority.address().as_array()],
        bump,
        mint::decimals = 6,
        mint::authority = authority,
        mint::token_program = token_program,
        extensions::non_transferable,
        extensions::permanent_delegate::delegate = authority,
        extensions::mint_close_authority::authority = authority,
    )]
    pub mint: UncheckedAccount<'info>,
    pub token_program: Program<'info, Token2022Id>,
    pub system_program: Program<'info, System>,
}

#[program]
mod token_init_program {
    use super::*;

    #[instruction(0)]
    pub fn open_vault(_ctx: Ctx<OpenVault>) -> ProgramResult {
        Ok(())
    }

    #[instruction(1)]
    pub fn ensure_vault(_ctx: Ctx<EnsureVault>) -> ProgramResult {
        Ok(())
    }

    #[instruction(2)]
    pub fn open_derived(_ctx: Ctx<OpenDerived>) -> ProgramResult {
        Ok(())
    }

    #[instruction(3)]
    pub fn ensure_derived(_ctx: Ctx<EnsureDerived>) -> ProgramResult {
        Ok(())
    }

    #[instruction(4)]
    pub fn open_immutable(_ctx: Ctx<OpenImmutable>) -> ProgramResult {
        Ok(())
    }

    #[instruction(5)]
    pub fn open_associated(_ctx: Ctx<OpenAssociated>) -> ProgramResult {
        Ok(())
    }

    #[instruction(6)]
    pub fn ensure_associated(_ctx: Ctx<EnsureAssociated>) -> ProgramResult {
        Ok(())
    }

    #[instruction(7, ctx_args = 1)]
    pub fn create_mint(_ctx: Ctx<CreateMint>, _decimals: u8) -> ProgramResult {
        Ok(())
    }

    #[instruction(8)]
    pub fn ensure_mint(_ctx: Ctx<EnsureMint>) -> ProgramResult {
        Ok(())
    }

    #[instruction(9)]
    pub fn open_associated_default(_ctx: Ctx<OpenAssociatedDefault>) -> ProgramResult {
        Ok(())
    }

    #[instruction(10)]
    pub fn open_associated_unchecked(_ctx: Ctx<OpenAssociatedUnchecked>) -> ProgramResult {
        Ok(())
    }
}

hopper::program_manifest! {
    program = token_init_program,
    layouts = [],
}
