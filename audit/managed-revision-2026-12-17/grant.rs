//! The two original seed accounts are absent after initialization.
#![cfg_attr(target_os = "solana", no_std)]

use hopper::managed::{account, Accounts};
use hopper::migration::Revision;
use hopper::prelude::*;

hopper::nostd_runtime!();

pub const ADMIN: Address = Address::new_from_array([3; 32]);
pub const WORD: &[u8] = b"grant";

#[account(seeds = [WORD, fund: Address, payee: Address])]
pub struct Grant {
    #[check(value > 0)]
    pub issued: u64,
    pub paid: u64,
    pub remaining: u64,
}

#[account(version = 2)]
pub struct Terms {
    #[check(value > 0)]
    pub issued: u64,
    pub paid: u64,
}

#[account(version = 3)]
pub struct Settled {
    pub paid: u64,
}

type Active = Revision<Grant, Terms>;
type Closed = Revision<Grant, Settled>;

#[derive(Accounts)]
#[instruction(bump: u8)]
pub struct Initialize<'info> {
    #[account(mut, address = ADMIN)]
    pub admin: Signer<'info>,
    pub fund: UncheckedAccount<'info>,
    pub payee: UncheckedAccount<'info>,
    #[account(init, payer = admin, seeds = [WORD, fund, payee], bump = bump)]
    pub grant: StateMut<'info, Grant>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Change<'info> {
    #[account(address = ADMIN)]
    pub admin: Signer<'info>,
    #[account(mut)]
    pub grant: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct Inspect<'info> {
    pub grant: UncheckedAccount<'info>,
}

#[program(profile = "tiny")]
mod grants {
    use super::*;

    #[instruction(0)]
    pub fn initialize(ctx: Ctx<Initialize>, _bump: u8, issued: u64, paid: u64) -> ProgramResult {
        require!(issued != 0 && issued >= paid, ProgramError::InvalidArgument);
        let grant = &mut ctx.accounts.grant;
        grant.issued.set(issued);
        grant.paid.set(paid);
        grant.remaining.set(issued - paid);
        Ok(())
    }

    #[instruction(1)]
    pub fn upgrade(ctx: Ctx<Change>, bump: u8) -> ProgramResult {
        Active::migrate_from_origin(
            ctx.accounts.grant.as_account(),
            ctx.program_id(),
            bump,
            |old, _| {
                require!(
                    old.issued.get().checked_sub(old.paid.get()) == Some(old.remaining.get()),
                    ProgramError::InvalidAccountData
                );
                Ok(Terms {
                    issued: old.issued,
                    paid: old.paid,
                })
            },
        )
    }

    #[instruction(2)]
    pub fn inspect(ctx: Ctx<Inspect>, bump: u8) -> ProgramResult {
        Active::read(
            ctx.accounts.grant.as_account(),
            ctx.program_id(),
            bump,
            |terms, _| {
                require!(
                    terms.issued.get() >= terms.paid.get(),
                    ProgramError::InvalidAccountData
                );
                Ok(())
            },
        )
    }

    #[instruction(3)]
    pub fn record(ctx: Ctx<Change>, bump: u8, amount: u64) -> ProgramResult {
        Active::update(
            ctx.accounts.grant.as_account(),
            ctx.program_id(),
            bump,
            |terms, _| {
                terms.paid.checked_add_assign(amount)?;
                require!(
                    terms.paid.get() <= terms.issued.get(),
                    ProgramError::InsufficientFunds
                );
                Ok(())
            },
        )
    }

    #[instruction(4)]
    pub fn settle(ctx: Ctx<Change>, bump: u8) -> ProgramResult {
        Closed::migrate_from::<Terms>(
            ctx.accounts.grant.as_account(),
            ctx.program_id(),
            bump,
            |terms, _| {
                require!(terms.paid == terms.issued, ProgramError::InvalidAccountData);
                Ok(Settled { paid: terms.paid })
            },
        )
    }

    #[instruction(5)]
    pub fn inspect_closed(ctx: Ctx<Inspect>, bump: u8) -> ProgramResult {
        Closed::read(
            ctx.accounts.grant.as_account(),
            ctx.program_id(),
            bump,
            |terms, _| {
                require!(terms.paid.get() > 0, ProgramError::InvalidAccountData);
                Ok(())
            },
        )
    }
}
