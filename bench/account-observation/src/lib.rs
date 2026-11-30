#![cfg_attr(target_os = "solana", no_std)]

use hopper::prelude::*;
use hopper::sysvar::AccountObservation;

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

#[hopper::pod]
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Reading {
    pub mint: Address,
    pub amount: WireU64,
}

fn measure(account: &AccountView<'_>) -> Result<Reading, ProgramError> {
    let holding = hopper::token::SplTokenAccount::load_view(account)?;
    if !holding.is_initialized() {
        return Err(ProgramError::UninitializedAccount);
    }
    Ok(Reading {
        mint: holding.mint(),
        amount: WireU64::new(holding.amount()),
    })
}

fn observation(program_id: &Address) -> AccountObservation<Reading> {
    AccountObservation::new(*program_id, &[0], measure)
}

#[hopper::pod]
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Controller {
    pub authority: Address,
}

fn authority_observation(program_id: &Address) -> AccountObservation<Controller> {
    AccountObservation::new(*program_id, &[2], |account| {
        let holding = hopper::token::SplTokenAccount::load_view(account)?;
        if !holding.is_initialized() {
            return Err(ProgramError::UninitializedAccount);
        }
        Ok(Controller {
            authority: holding.authority(),
        })
    })
}

#[derive(Accounts)]
pub struct Start<'info> {
    pub holding: UncheckedAccount<'info>,
}
#[derive(Accounts)]
pub struct Finish<'info> {
    pub instructions: UncheckedAccount<'info>,
    pub holding: UncheckedAccount<'info>,
}

#[program(max_accounts = 2, sealed)]
pub mod observations {
    use super::*;

    #[instruction(0)]
    pub fn start(ctx: Ctx<Start>, mint: Address, amount: u64) -> ProgramResult {
        observation(ctx.program_id()).verify(
            ctx.accounts.holding.as_account(),
            &Reading {
                mint,
                amount: WireU64::new(amount),
            },
        )
    }

    #[instruction(1)]
    pub fn finish(ctx: Ctx<Finish>, at: u16, expected: i128) -> ProgramResult {
        observation(ctx.program_id()).with_change(
            ctx.accounts.instructions.as_account(),
            at,
            ctx.accounts.holding.as_account(),
            |before, after| {
                if before.mint != after.mint
                    || i128::from(after.amount.get()) - i128::from(before.amount.get()) != expected
                {
                    return Err(ProgramError::InvalidArgument);
                }
                Ok(())
            },
        )
    }
    #[instruction(2)]
    pub fn start_authority(ctx: Ctx<Start>, authority: Address) -> ProgramResult {
        authority_observation(ctx.program_id())
            .verify(ctx.accounts.holding.as_account(), &Controller { authority })
    }

    #[instruction(3)]
    pub fn finish_handoff(ctx: Ctx<Finish>, at: u16, expected: Address) -> ProgramResult {
        authority_observation(ctx.program_id()).with_change(
            ctx.accounts.instructions.as_account(),
            at,
            ctx.accounts.holding.as_account(),
            |before, after| {
                if before.authority == after.authority || after.authority != expected {
                    return Err(ProgramError::InvalidArgument);
                }
                Ok(())
            },
        )
    }
}

hopper::program_manifest! { program = observations, layouts = [] }
