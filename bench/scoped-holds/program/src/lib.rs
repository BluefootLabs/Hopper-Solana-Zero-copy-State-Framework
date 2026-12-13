//! A signal mast and its logbook: one of each per keeper.
//!
//! The mast flies one flag and counts how often it changed. The logbook
//! counts entries and remembers the last flag it was told about. Every
//! instruction holds what it touches as `State` or `StateMut`, and the
//! program is here to show what such a hold does at its edges.
//!
//! A hold the entrypoint takes for a handler lasts until the instruction
//! ends. Nothing gives the account back when the handler returns or
//! refuses, because nothing reads the account's borrow state after that.
//! So:
//!
//! - `look_after_drop` drops the mast's hold and then borrows the mast the
//!   ordinary way. On chain the borrow is refused: the hold was scoped to
//!   the instruction, and dropping it changed nothing.
//! - `look_after_release` calls `release()` first. That is how a handler
//!   gives a held account back, and the borrow succeeds.
//! - `strike` closes the mast after the handler. A field declared `close`
//!   is given back when it is dropped, as it has to be, while the logbook
//!   beside it stays held to the end.
//! - `look_after_handoff` passes the hold to a function that calls
//!   `release()`. The entrypoint cannot see that call, so the hold is one
//!   scoped to the instruction, and `release()` gives it back all the same.
//!
//! Instruction data is one tag byte, then the flag where there is one.
//! `[0]` raises a mast, `[1]` opens a logbook, `[2, flag]` hoists,
//! `[3, flag]` hoists and notes it, `[4]`, `[5]` and `[8]` look, `[6]`
//! copies the flag into the logbook, `[7]` strikes the mast.
#![cfg_attr(target_os = "solana", no_std)]

use hopper::prelude::*;

hopper::nostd_runtime!();

pub const MAST: &[u8] = b"mast";
pub const LOGBOOK: &[u8] = b"logbook";

#[account(seeds = [MAST, keeper: Address])]
pub struct Mast {
    pub flag: u8,
    pub changes: u64,
}

#[account(seeds = [LOGBOOK, keeper: Address])]
pub struct Logbook {
    pub last_flag: u8,
    pub entries: u64,
}

#[derive(Accounts)]
pub struct Raise<'info> {
    #[account(mut)]
    pub keeper: Signer<'info>,

    #[account(init, payer = keeper, seeds = [MAST, keeper], bump)]
    pub mast: StateMut<'info, Mast>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct OpenLogbook<'info> {
    #[account(mut)]
    pub keeper: Signer<'info>,

    #[account(init, payer = keeper, seeds = [LOGBOOK, keeper], bump)]
    pub logbook: StateMut<'info, Logbook>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Hoist<'info> {
    pub keeper: Signer<'info>,

    #[account(seeds = [MAST, keeper])]
    pub mast: StateMut<'info, Mast>,
}

/// Two accounts held for writing. Both are checked before either is
/// taken.
#[derive(Accounts)]
pub struct HoistAndNote<'info> {
    pub keeper: Signer<'info>,

    #[account(seeds = [MAST, keeper])]
    pub mast: StateMut<'info, Mast>,

    #[account(seeds = [LOGBOOK, keeper])]
    pub logbook: StateMut<'info, Logbook>,
}

/// The mast held for reading and the logbook for writing.
#[derive(Accounts)]
pub struct Copy<'info> {
    pub keeper: Signer<'info>,

    #[account(seeds = [MAST, keeper])]
    pub mast: State<'info, Mast>,

    #[account(seeds = [LOGBOOK, keeper])]
    pub logbook: StateMut<'info, Logbook>,
}

#[derive(Accounts)]
pub struct Strike<'info> {
    #[account(mut)]
    pub keeper: Signer<'info>,

    #[account(seeds = [MAST, keeper], close = keeper)]
    pub mast: StateMut<'info, Mast>,

    #[account(seeds = [LOGBOOK, keeper])]
    pub logbook: StateMut<'info, Logbook>,
}

/// Give the mast back and read it the ordinary way.
fn look_at(mast: StateMut<'_, Mast>) -> ProgramResult {
    let account = mast.release();
    let mast = account.load::<Mast>()?;
    require!(mast.changes.get() > 0, ProgramError::InvalidAccountData);
    Ok(())
}

hopper::program_manifest! {
    program = mast_program,
    layouts = [Mast, Logbook],
}

#[program(profile = "tiny")]
pub mod mast_program {
    use super::*;

    #[instruction(0)]
    pub fn raise(_ctx: Ctx<Raise>) -> ProgramResult {
        Ok(())
    }

    #[instruction(1)]
    pub fn open_logbook(_ctx: Ctx<OpenLogbook>) -> ProgramResult {
        Ok(())
    }

    #[instruction(2)]
    pub fn hoist(ctx: Ctx<Hoist>, flag: u8) -> ProgramResult {
        let mast = &mut ctx.accounts.mast;
        // A flag the mast already flies is refused after the hold is
        // taken, so a refusal leaves a held account behind.
        require!(mast.flag != flag, ProgramError::InvalidArgument);
        mast.flag = flag;
        mast.changes.checked_add_assign(1)
    }

    #[instruction(3)]
    pub fn hoist_and_note(ctx: Ctx<HoistAndNote>, flag: u8) -> ProgramResult {
        let mast = &mut ctx.accounts.mast;
        mast.flag = flag;
        mast.changes.checked_add_assign(1)?;
        let logbook = &mut ctx.accounts.logbook;
        logbook.last_flag = flag;
        logbook.entries.checked_add_assign(1)
    }

    /// Dropping a hold the entrypoint took does not give the account back.
    #[instruction(4)]
    pub fn look_after_drop(ctx: Ctx<Hoist>) -> ProgramResult {
        let account = ctx.accounts.mast.as_account();
        drop(ctx.accounts.mast);
        let mast = account.load::<Mast>()?;
        require!(mast.changes.get() > 0, ProgramError::InvalidAccountData);
        Ok(())
    }

    /// `release()` does.
    #[instruction(5)]
    pub fn look_after_release(ctx: Ctx<Hoist>) -> ProgramResult {
        let account = ctx.accounts.mast.release();
        let mast = account.load::<Mast>()?;
        require!(mast.changes.get() > 0, ProgramError::InvalidAccountData);
        Ok(())
    }

    #[instruction(6)]
    pub fn copy(ctx: Ctx<Copy>) -> ProgramResult {
        let flag = ctx.accounts.mast.flag;
        let logbook = &mut ctx.accounts.logbook;
        logbook.last_flag = flag;
        logbook.entries.checked_add_assign(1)
    }

    /// `close = keeper` pays the mast's lamports to the keeper after this
    /// returns. The logbook's last entry is written first.
    #[instruction(7)]
    pub fn strike(ctx: Ctx<Strike>) -> ProgramResult {
        let flag = ctx.accounts.mast.flag;
        let logbook = &mut ctx.accounts.logbook;
        logbook.last_flag = flag;
        logbook.entries.checked_add_assign(1)
    }

    /// The same look with the hold handed to a function first.
    #[instruction(8)]
    pub fn look_after_handoff(ctx: Ctx<Hoist>) -> ProgramResult {
        look_at(ctx.accounts.mast)
    }
}
