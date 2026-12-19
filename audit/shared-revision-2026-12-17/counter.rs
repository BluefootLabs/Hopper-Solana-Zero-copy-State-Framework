//! Upgrade the original counter without discarding any value of its u64.
#![cfg_attr(target_os = "solana", no_std)]

use hopper::migration::SharedRevision;
use hopper::prelude::*;
use hopper::substrate::log::log;
hopper::nostd_runtime!();

const PROGRAM: Address = Address::new_from_array([9; 32]);
const ADMIN: Address = Address::new_from_array([3; 32]);

#[account(tag0, discriminator = 1, bind = b"counter")]
pub struct Counter {
    #[bump]
    pub bump: u8,
    pub count: u64,
}

#[account(version = 2)]
pub struct Limit {
    pub remaining: u64,
}

pub const CURRENT: SharedRevision<Counter, Limit> = SharedRevision::new(PROGRAM, b"counter");

#[derive(Accounts)]
pub struct Register<'info> {
    #[account(mut,address=ADMIN)]
    pub admin: Signer<'info>,
    #[account(mut)]
    pub record: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Change<'info> {
    pub authority: Signer<'info>,
    #[account(mut)]
    pub counter: UncheckedAccount<'info>,
    pub record: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct Inspect<'info> {
    pub authority: Signer<'info>,
    pub counter: UncheckedAccount<'info>,
    pub record: UncheckedAccount<'info>,
}

#[program(profile = "tiny")]
mod counter_program {
    use super::*;

    #[instruction(0)]
    pub fn register(ctx: Ctx<Register>) -> ProgramResult {
        CURRENT.register(
            ctx.program_id(),
            ctx.accounts.record.as_account(),
            ctx.accounts.admin.as_account(),
        )
    }

    #[instruction(1)]
    pub fn increment(ctx: Ctx<Change>) -> ProgramResult {
        let a = &ctx.accounts;
        let rev = CURRENT.open(ctx.program_id(), a.record.as_account())?;
        rev.update(a.counter.as_account(), a.authority.as_account(), |body| {
            body.remaining.checked_sub_assign(1)
        })?;
        log("Counter incremented");
        Ok(())
    }

    #[instruction(2)]
    pub fn upgrade(ctx: Ctx<Change>) -> ProgramResult {
        let a = &ctx.accounts;
        let rev = CURRENT.open(ctx.program_id(), a.record.as_account())?;
        rev.migrate_from_origin(a.counter.as_account(), a.authority.as_account(), |old| {
            Ok(Limit {
                remaining: (u64::MAX - old.count.get()).into(),
            })
        })
    }

    #[instruction(3)]
    pub fn check(ctx: Ctx<Inspect>, expected: u64) -> ProgramResult {
        let a = &ctx.accounts;
        let rev = CURRENT.open(ctx.program_id(), a.record.as_account())?;
        rev.read(a.counter.as_account(), a.authority.as_account(), |body| {
            require!(
                u64::MAX - body.remaining.get() == expected,
                ProgramError::InvalidAccountData
            );
            Ok(())
        })
    }
}
