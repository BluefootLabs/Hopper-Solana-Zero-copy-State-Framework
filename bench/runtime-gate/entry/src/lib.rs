//! Compiled-SBF fixture: a gate installed by hand ahead of a typed bind.
//!
//! A count-exact program starts every instruction with no gate installed,
//! and a context the dispatcher binds relies on that to skip the gate
//! lookup. A handler that installs a gate itself and binds a context
//! afterwards is the other case, and the one this fixture holds: that gate
//! has to govern the bind, both the hold it opens and the account it
//! creates.
//!
//! Instruction data: `[0]` creates the tally, `[1, amount]` adds to it,
//! `[2, amount]` and `[3, amount]` add under a gate that grants nothing and
//! one that grants the tally, `[4]` creates under the gate that grants
//! nothing.
#![cfg_attr(target_os = "solana", no_std)]

use hopper::hopper_runtime::write_policy::{
    try_install_ambient_gate_with_args as install, WritePolicy, WriteRange,
};
use hopper::prelude::*;

hopper::nostd_runtime!();

#[account(discriminator = 84)]
pub struct Tally {
    pub total: u64,
}

#[derive(Accounts)]
pub struct Open<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,

    #[account(init, payer = payer)]
    pub tally: InitAccount<'info, Tally>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Post<'info> {
    #[account(mut)]
    pub tally: StateMut<'info, Tally>,
}

/// No byte may change and no balance may move.
static SEALED: WritePolicy = WritePolicy::with_lamports(&[], &[]);
/// Every byte of the first account may change.
static GRANTED: WritePolicy = WritePolicy::new(&[WriteRange::whole_account(0)]);

#[program(profile = "tiny")]
mod entry_gate {
    use super::*;

    #[instruction(0)]
    pub fn open(_ctx: Ctx<Open>) -> ProgramResult {
        Ok(())
    }

    #[instruction(1)]
    pub fn post(ctx: Ctx<Post>, amount: u64) -> ProgramResult {
        ctx.accounts.tally.total.checked_add_assign(amount)
    }

    #[instruction(2)]
    pub fn post_sealed(ctx: &mut Context<'_>, amount: u64) -> ProgramResult {
        let _gate = install(ctx.accounts(), &SEALED, &[])?;
        let mut bound = Post::bind(ctx)?;
        bound.accounts.tally.total.checked_add_assign(amount)
    }

    #[instruction(3)]
    pub fn post_granted(ctx: &mut Context<'_>, amount: u64) -> ProgramResult {
        let _gate = install(ctx.accounts(), &GRANTED, &[])?;
        let mut bound = Post::bind(ctx)?;
        bound.accounts.tally.total.checked_add_assign(amount)
    }

    #[instruction(4)]
    pub fn open_sealed(ctx: &mut Context<'_>) -> ProgramResult {
        let _gate = install(ctx.accounts(), &SEALED, &[])?;
        Open::bind(ctx).map(|_| ())
    }
}
