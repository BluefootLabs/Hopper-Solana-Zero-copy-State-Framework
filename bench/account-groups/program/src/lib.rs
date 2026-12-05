//! A press paying its authors: one royalty run, written five ways.
//!
//! A title is two accounts. The book is an account of this program that
//! names its author and counts what the author is owed. The author's wallet
//! is where the money goes. A run pays each title out of the press's own
//! account, up to a cap, and writes down what it paid.
//!
//! `Title` is an account group. Each book is held for writing, each wallet
//! is checked against its book, no wallet is paid twice in one run, and no
//! title pays the press.
//!
//! - `pay` takes its titles as `Rest<Title, 6>`: however many the
//!   transaction brings, none to six, all of them bound before the handler
//!   runs and held until it returns.
//! - `pay_in_turn` takes the same accounts as `InTurn<Title, 6>`: each
//!   title is bound when the handler takes it and let go of before the
//!   next.
//! - `pay_three` takes exactly three, as `[Title; 3]`.
//! - `pay_three_flat` is the three titles spelled out, a field for each of
//!   the six accounts. A program without groups writes this, and writes it
//!   again for every number of titles it wants to pay at once.
//! - `pay_by_hand` declares the press and nothing else, and walks the
//!   remaining accounts two at a time in the handler.
//!
//! Instruction data: a tag byte, then the cap as eight little-endian bytes.
//! The tags are `0` `pay`, `1` `pay_three`, `2` `pay_three_flat`,
//! `3` `pay_by_hand` and `4` `pay_in_turn`.
#![cfg_attr(target_os = "solana", no_std)]

use hopper::prelude::*;

hopper::nostd_runtime!();

/// The most titles one run pays.
pub const MOST_TITLES: usize = 6;

#[error_code]
pub enum PressError {
    /// The wallet is not the one the book names as its author.
    NotThisBooksAuthor = 6_500,
}

/// The press: who runs it, how many runs it has made and what they paid.
#[account]
pub struct Press {
    pub publisher: Address,
    pub runs: u32,
    pub paid_out: u64,
}

/// One title: its author, what the author is owed and has been paid.
#[account]
pub struct Book {
    pub author: Address,
    pub owed: u64,
    pub paid: u64,
}

/// One title of a run: the book, and the wallet its author is paid into.
#[derive(AccountGroup)]
pub struct Title<'info> {
    #[account(mut)]
    pub book: StateMut<'info, Book>,

    /// No two titles of one run pay the same wallet, and none pays the
    /// press.
    #[account(
        mut,
        distinct,
        constraint = book.author == *author.address() @ PressError::NotThisBooksAuthor,
    )]
    pub author: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct Run<'info> {
    pub publisher: Signer<'info>,

    #[account(mut, has_one = publisher)]
    pub press: StateMut<'info, Press>,

    pub titles: Rest<Title<'info>, MOST_TITLES>,
}

/// A run that takes its titles one at a time.
#[derive(Accounts)]
pub struct RunInTurn<'info> {
    pub publisher: Signer<'info>,

    #[account(mut, has_one = publisher)]
    pub press: StateMut<'info, Press>,

    pub titles: InTurn<'info, Title<'info>, MOST_TITLES>,
}

#[derive(Accounts)]
pub struct RunOfThree<'info> {
    pub publisher: Signer<'info>,

    #[account(mut, has_one = publisher)]
    pub press: StateMut<'info, Press>,

    pub titles: [Title<'info>; 3],
}

/// Three titles, a field for each account.
#[derive(Accounts)]
pub struct ThreeFlat<'info> {
    pub publisher: Signer<'info>,

    #[account(mut, has_one = publisher)]
    pub press: StateMut<'info, Press>,

    pub first_book: StateMut<'info, Book>,
    #[account(mut)]
    pub first_author: UncheckedAccount<'info>,

    pub second_book: StateMut<'info, Book>,
    #[account(mut)]
    pub second_author: UncheckedAccount<'info>,

    pub third_book: StateMut<'info, Book>,
    #[account(mut)]
    pub third_author: UncheckedAccount<'info>,
}

/// The press, with the titles left to the handler.
#[derive(Accounts)]
pub struct ByHand<'info> {
    pub publisher: Signer<'info>,

    #[account(mut, has_one = publisher)]
    pub press: StateMut<'info, Press>,
}

hopper::program_manifest! {
    program = press,
    layouts = [Press, Book],
}

/// What a run pays for one book: what it is owed, up to `cap`. The book is
/// marked paid that much.
#[inline(always)]
fn settle(book: &mut Book, cap: u64) -> Result<u64, ProgramError> {
    let owed = book.owed.get();
    let due = if owed < cap { owed } else { cap };
    book.owed.set(owed - due);
    book.paid.checked_add_assign(due)?;
    Ok(due)
}

/// Write a finished run into the press.
#[inline(always)]
fn close_run(press: &mut Press, paid_out: u64) -> ProgramResult {
    press.runs.checked_add_assign(1)?;
    press.paid_out.checked_add_assign(paid_out)
}

#[program(profile = "tiny")]
pub mod press {
    use super::*;

    #[instruction(0)]
    pub fn pay(ctx: Ctx<Run>, cap: u64) -> ProgramResult {
        let purse = ctx.accounts.press.as_account();
        let mut paid_out = 0u64;
        for title in ctx.accounts.titles.iter_mut() {
            let due = settle(&mut title.book, cap)?;
            transfer_lamports(purse, title.author.as_account(), due)?;
            paid_out += due;
        }
        close_run(&mut ctx.accounts.press, paid_out)
    }

    #[instruction(1)]
    pub fn pay_three(ctx: Ctx<RunOfThree>, cap: u64) -> ProgramResult {
        let purse = ctx.accounts.press.as_account();
        let mut paid_out = 0u64;
        for title in ctx.accounts.titles.iter_mut() {
            let due = settle(&mut title.book, cap)?;
            transfer_lamports(purse, title.author.as_account(), due)?;
            paid_out += due;
        }
        close_run(&mut ctx.accounts.press, paid_out)
    }

    /// The three titles, a field each. A context refuses an account it
    /// would write under two names, so no wallet is paid twice here and
    /// none is the press. What is left for the handler is the rule that
    /// ties a wallet to its book.
    #[instruction(2)]
    pub fn pay_three_flat(ctx: Ctx<ThreeFlat>, cap: u64) -> ProgramResult {
        let purse = ctx.accounts.press.as_account();
        let accounts = &mut ctx.accounts;

        let author = accounts.first_author.as_account();
        require_keys_eq!(
            accounts.first_book.author,
            *author.address(),
            PressError::NotThisBooksAuthor.into()
        );
        let first = settle(&mut accounts.first_book, cap)?;
        transfer_lamports(purse, author, first)?;

        let author = accounts.second_author.as_account();
        require_keys_eq!(
            accounts.second_book.author,
            *author.address(),
            PressError::NotThisBooksAuthor.into()
        );
        let second = settle(&mut accounts.second_book, cap)?;
        transfer_lamports(purse, author, second)?;

        let author = accounts.third_author.as_account();
        require_keys_eq!(
            accounts.third_book.author,
            *author.address(),
            PressError::NotThisBooksAuthor.into()
        );
        let third = settle(&mut accounts.third_book, cap)?;
        transfer_lamports(purse, author, third)?;

        close_run(&mut accounts.press, first + second + third)
    }

    #[instruction(4)]
    pub fn pay_in_turn(ctx: Ctx<RunInTurn>, cap: u64) -> ProgramResult {
        let purse = ctx.accounts.press.as_account();
        let mut paid_out = 0u64;
        while let Some(mut title) = ctx.accounts.titles.next()? {
            let due = settle(&mut title.book, cap)?;
            transfer_lamports(purse, title.author.as_account(), due)?;
            paid_out += due;
        }
        close_run(&mut ctx.accounts.press, paid_out)
    }

    /// What `pay` does, written out. Every test the group makes is made
    /// here once: whole pairs, a writable book of this program, a writable
    /// wallet that the book names, and no wallet twice.
    #[instruction(3)]
    #[remaining_accounts(max = 12)]
    pub fn pay_by_hand(ctx: Ctx<ByHand>, cap: u64) -> ProgramResult {
        let program_id = ctx.program_id();
        let purse = ctx.accounts.press.as_account();
        let titles = ctx.remaining_accounts_raw();
        if !titles.len().is_multiple_of(2) {
            return Err(ProgramError::NotEnoughAccountKeys);
        }

        let mut paid_out = 0u64;
        let mut left = titles;
        while let [book, author, later @ ..] = left {
            book.check_writable()?;
            book.check_owned_by(program_id)?;
            author.check_writable()?;
            if author.address() == purse.address() {
                return Err(ProgramError::InvalidArgument);
            }
            let mut others = later;
            while let [_, other, after @ ..] = others {
                if other.address() == author.address() {
                    return Err(ProgramError::InvalidArgument);
                }
                others = after;
            }

            let mut book = book.load_mut::<Book>()?;
            require_keys_eq!(
                book.author,
                *author.address(),
                PressError::NotThisBooksAuthor.into()
            );
            let due = settle(&mut book, cap)?;
            drop(book);
            transfer_lamports(purse, author, due)?;
            paid_out += due;
            left = later;
        }
        close_run(&mut ctx.accounts.press, paid_out)
    }
}
