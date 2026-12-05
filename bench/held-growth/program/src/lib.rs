//! A tally: one account per keeper that grows as marks are added to it.
//!
//! The account is its layout, a count and a running total, followed by the
//! marks themselves, eight bytes each. It starts with room for none.
//!
//! - `mark` holds the tally as `StateMut` for the whole instruction. When
//!   the marks fill the account it grows by one with `resize_paid_by`, which
//!   sends the rent from the keeper's wallet and keeps the hold, and the new
//!   mark is written through `tail_as_mut`. Nothing is loaded twice.
//! - `reserve` makes room ahead of time. The length is the context's own
//!   `realloc`, computed from an instruction argument and applied when the
//!   context binds, before the hold is taken.
//! - `trim` drops the unused room and the keeper gets its rent back.
//! - `mark_unheld` is the same growth with the tally declared `Account`,
//!   borrowed per access: load to read the count, release, resize, borrow
//!   to write the mark, load again to count it.
//!
//! Instruction data: `[0]` opens, `[1, room]` reserves room for `room`
//! marks, `[2, value]` and `[4, value]` add a mark, `[3]` trims. `room` is
//! two little-endian bytes and `value` eight.
#![cfg_attr(target_os = "solana", no_std)]

use hopper::prelude::*;

hopper::nostd_runtime!();

pub const TALLY: &[u8] = b"tally";

/// The bytes one mark takes.
pub const MARK: usize = 8;

#[account(seeds = [TALLY, keeper: Address])]
pub struct Tally {
    pub marks: u32,
    pub total: u64,
}

impl Tally {
    /// The account length that holds `marks` marks.
    pub const fn space_for(marks: usize) -> usize {
        Self::LEN + marks * MARK
    }
}

#[derive(Accounts)]
pub struct Open<'info> {
    #[account(mut)]
    pub keeper: Signer<'info>,

    #[account(init, payer = keeper, seeds = [TALLY, keeper], bump)]
    pub tally: StateMut<'info, Tally>,

    pub system_program: Program<'info, System>,
}

/// The tally at the length `room` marks need, set when the context binds.
#[derive(Accounts)]
#[instruction(room: u16)]
pub struct Reserve<'info> {
    #[account(mut)]
    pub keeper: Signer<'info>,

    #[account(
        seeds = [TALLY, keeper],
        realloc = Tally::space_for(room as usize),
        realloc_payer = keeper,
        realloc_zero = true,
    )]
    pub tally: StateMut<'info, Tally>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Mark<'info> {
    #[account(mut)]
    pub keeper: Signer<'info>,

    #[account(seeds = [TALLY, keeper])]
    pub tally: StateMut<'info, Tally>,

    pub system_program: Program<'info, System>,
}

/// The same accounts with the tally borrowed per access.
#[derive(Accounts)]
pub struct MarkUnheld<'info> {
    #[account(mut)]
    pub keeper: Signer<'info>,

    #[account(mut, seeds = [TALLY, keeper])]
    pub tally: Account<'info, Tally>,

    pub system_program: Program<'info, System>,
}

hopper::program_manifest! {
    program = tally_program,
    layouts = [Tally],
}

#[program(profile = "tiny")]
pub mod tally_program {
    use super::*;

    #[instruction(0)]
    pub fn open(_ctx: Ctx<Open>) -> ProgramResult {
        Ok(())
    }

    #[instruction(1)]
    pub fn reserve(ctx: Ctx<Reserve>, room: u16) -> ProgramResult {
        // The context has already set the length. Room for fewer marks than
        // the tally holds would have cut some off, so refuse it and let the
        // instruction fail whole.
        require!(
            ctx.accounts.tally.marks.get() <= u32::from(room),
            ProgramError::InvalidArgument
        );
        Ok(())
    }

    #[instruction(2)]
    pub fn mark(ctx: Ctx<Mark>, value: u64) -> ProgramResult {
        let keeper = ctx.accounts.keeper.as_account();
        let tally = &mut ctx.accounts.tally;
        let at = tally.marks.get() as usize;
        if at == tally.tail_as::<WireU64>().len() {
            tally.resize_paid_by(Tally::space_for(at + 1), keeper)?;
        }
        // `get_mut`, not `[at]`. An index the compiler cannot prove in
        // range keeps a panic that prints the index and the length, and
        // that one message links about 5 KB of number formatting.
        let Some(slot) = tally.tail_as_mut::<WireU64>().get_mut(at) else {
            return Err(ProgramError::AccountDataTooSmall);
        };
        *slot = WireU64::new(value);
        tally.marks.checked_add_assign(1)?;
        tally.total.checked_add_assign(value)
    }

    #[instruction(3)]
    pub fn trim(ctx: Ctx<Mark>) -> ProgramResult {
        let keeper = ctx.accounts.keeper.as_account();
        let tally = &mut ctx.accounts.tally;
        let marks = tally.marks.get() as usize;
        tally.resize_paid_by(Tally::space_for(marks), keeper)
    }

    #[instruction(4)]
    pub fn mark_unheld(ctx: Ctx<MarkUnheld>, value: u64) -> ProgramResult {
        let keeper = ctx.accounts.keeper.as_account();
        let account = ctx.accounts.tally.as_account();
        let at = ctx.accounts.tally.load()?.marks.get() as usize;
        if at == (account.data_len() - Tally::LEN) / MARK {
            hopper::hopper_core::account::safe_realloc_bounded(
                account,
                Tally::space_for(at + 1),
                Tally::LEN,
                keeper,
                ctx.program_id(),
            )?;
        }
        {
            let mut data = account.try_borrow_mut()?;
            let slot = data
                .get_mut(Tally::space_for(at)..)
                .and_then(|room| room.first_chunk_mut::<MARK>())
                .ok_or(ProgramError::AccountDataTooSmall)?;
            *slot = value.to_le_bytes();
        }
        let mut tally = ctx.accounts.tally.load_mut()?;
        tally.marks.checked_add_assign(1)?;
        tally.total.checked_add_assign(value)
    }
}
