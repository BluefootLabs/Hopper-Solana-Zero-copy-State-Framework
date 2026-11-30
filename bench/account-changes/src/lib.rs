#![cfg_attr(target_os = "solana", no_std)]
use hopper::prelude::*;
use hopper::sysvar::BalanceChanges;

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

#[derive(Accounts)]
pub struct Check<'info> {
    pub instructions: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct Route<'info> {
    #[account(mut)]
    pub source: UncheckedAccount<'info>,
    pub mint: UncheckedAccount<'info>,
    #[account(mut)]
    pub destination: UncheckedAccount<'info>,
    pub authority: Signer<'info>,
    pub token_program: UncheckedAccount<'info>,
}

#[program(max_accounts = 5, sealed)]
pub mod changes {
    use super::*;

    #[instruction(0)]
    pub fn require_lamports(ctx: Ctx<Check>, subject: Address, expected: i128) -> ProgramResult {
        let net = BalanceChanges::SystemTransfers
            .net_before(ctx.accounts.instructions.as_account(), &subject)?;
        if net != expected {
            return Err(ProgramError::InvalidArgument);
        }
        Ok(())
    }

    #[instruction(1)]
    pub fn require_tokens(
        ctx: Ctx<Check>,
        subject: Address,
        mint: Address,
        expected: i128,
    ) -> ProgramResult {
        let net = BalanceChanges::ClassicTokens { mint }
            .net_before(ctx.accounts.instructions.as_account(), &subject)?;
        if net != expected {
            return Err(ProgramError::InvalidArgument);
        }
        Ok(())
    }

    #[instruction(2)]
    pub fn route(ctx: Ctx<Route>, amount: u64, decimals: u8) -> ProgramResult {
        let a = &ctx.accounts;
        if a.token_program.key() != &hopper::token::TOKEN_PROGRAM_ID {
            return Err(ProgramError::IncorrectProgramId);
        }
        hopper::token::TransferChecked {
            from: a.source.as_account(),
            mint: a.mint.as_account(),
            to: a.destination.as_account(),
            authority: a.authority.as_account(),
            amount,
            decimals,
        }
        .invoke_strict()
    }
}

hopper::program_manifest! { program = changes, layouts = [] }
