//! Compiled fixture: a program that calls the desk fixture through the `cpi`
//! module `declare_program!` generates from the desk's manifest. Every
//! handler hands its result on as its own return value, so a test reads what
//! the call produced.
#![cfg_attr(target_os = "solana", no_std)]
#![cfg_attr(not(target_os = "solana"), allow(dead_code))]

use hopper::prelude::*;

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

mod state;
pub use state::Ledger;

// The desk's manifest, and the address this program calls it at.
hopper::declare_program!(
    desk,
    "interfaces/desk.json",
    id = "AiBfWkJ5frntMhX8GqH8Ca1WdvtzobbfNBvuDtDac5Z3"
);

// A copy of the interface that has drifted from the program. It carries no
// address, so every call names one.
hopper::declare_program!(drifted, "interfaces/desk-drifted.json");

/// The desk's `Terms`, as this program reads it: the same sixteen bytes.
#[hopper::pod]
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Terms {
    pub price: WireU64,
    pub lot: WireU32,
    pub open: u8,
    pub reserved: [u8; 3],
}

#[derive(Accounts)]
pub struct Ask<'info> {
    pub book: UncheckedAccount<'info>,
    pub desk_program: Program<'info, desk::Id>,
}

/// Another deployment of the desk, at whatever address the instruction
/// carries.
#[derive(Accounts)]
pub struct AskAt<'info> {
    pub book: UncheckedAccount<'info>,
    #[account(executable)]
    pub desk_program: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct AskThrough<'info> {
    pub book: UncheckedAccount<'info>,
    pub desk_program: Program<'info, desk::Id>,
    #[account(executable)]
    pub other_program: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct Held<'info> {
    pub ledger: StateMut<'info, Ledger>,
    pub desk_program: Program<'info, desk::Id>,
}

#[derive(Accounts)]
pub struct AskWithTip<'info> {
    pub book: UncheckedAccount<'info>,
    #[account(mut)]
    pub jar: UncheckedAccount<'info>,
    pub desk_program: Program<'info, desk::Id>,
}

/// The client's own account, created at an address that signs. On a live
/// cluster this is the only way the program comes to hold one.
#[derive(Accounts)]
pub struct OpenLedger<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    #[account(init, payer = payer)]
    pub ledger: InitAccount<'info, Ledger>,
    pub system_program: Program<'info, System>,
}

#[program]
mod client {
    use super::*;

    #[instruction(0)]
    pub fn price(ctx: Ctx<Ask>, amount: u64) -> Result<u64, ProgramError> {
        desk::cpi::Quote {
            book: ctx.accounts.book.as_account(),
            amount,
        }
        .invoke()
    }

    #[instruction(1)]
    pub fn open(ctx: Ctx<Ask>) -> Result<bool, ProgramError> {
        desk::cpi::IsOpen {
            book: ctx.accounts.book.as_account(),
        }
        .invoke()
    }

    #[instruction(2)]
    pub fn keeper(ctx: Ctx<Ask>) -> Result<Address, ProgramError> {
        desk::cpi::Keeper {
            book: ctx.accounts.book.as_account(),
        }
        .invoke()
    }

    /// The desk returns a struct this crate does not define, so the call
    /// reads it into the type the result is bound to.
    #[instruction(3)]
    pub fn terms(ctx: Ctx<Ask>, lot: u32) -> Result<u64, ProgramError> {
        let terms: Terms = desk::cpi::Terms {
            book: ctx.accounts.book.as_account(),
            lot,
        }
        .invoke()?;
        if terms.lot.get() != lot || terms.open != 1 {
            return Err(ProgramError::InvalidAccountData);
        }
        Ok(terms.price.get())
    }

    /// An instruction that returns nothing is a call that returns `()`.
    #[instruction(4)]
    pub fn touch(ctx: Ctx<Ask>) -> ProgramResult {
        desk::cpi::Touch {
            book: ctx.accounts.book.as_account(),
        }
        .invoke()
    }

    #[instruction(5)]
    pub fn price_at(ctx: Ctx<AskAt>, amount: u64) -> Result<u64, ProgramError> {
        desk::cpi::Quote {
            book: ctx.accounts.book.as_account(),
            amount,
        }
        .invoke_on(ctx.accounts.desk_program.key(), &[])
    }

    /// An account this program holds is lent for the call: read-only for a
    /// role the desk reads, released for a role the desk takes writable.
    #[instruction(6)]
    pub fn held(ctx: Ctx<Held>, amount: u64) -> Result<u64, ProgramError> {
        let quoted = ctx.accounts.ledger.lend(|ledger, _| {
            desk::cpi::Quote {
                book: ledger,
                amount,
            }
            .invoke()
        })?;
        let weight = ctx
            .accounts
            .ledger
            .lend_mut(|ledger| desk::cpi::Weigh { book: ledger }.invoke())?;
        ctx.accounts.ledger.last.set(quoted);
        quoted
            .checked_add(weight)
            .ok_or(ProgramError::ArithmeticOverflow)
    }

    /// The desk's optional role, filled in or left out. Left out means the
    /// desk's own account in that position.
    #[instruction(7)]
    pub fn tip(ctx: Ctx<AskWithTip>, with_jar: bool) -> Result<u64, ProgramError> {
        let tip = if with_jar {
            ctx.accounts.jar.as_account()
        } else {
            ctx.accounts.desk_program.as_account()
        };
        desk::cpi::Tip {
            book: ctx.accounts.book.as_account(),
            tip,
        }
        .invoke()
    }

    // The interface below says each of these returns a value. The deployed
    // desk disagrees, and each call is refused for its own reason.

    /// The desk sets nothing.
    #[instruction(8)]
    pub fn drifted_touch(ctx: Ctx<Ask>) -> Result<u64, ProgramError> {
        drifted::cpi::Touch {
            book: ctx.accounts.book.as_account(),
        }
        .invoke_on(&desk::ID, &[])
    }

    /// The desk sets nothing, and the program it called did.
    #[instruction(9)]
    pub fn drifted_relay(ctx: Ctx<AskThrough>) -> Result<u64, ProgramError> {
        drifted::cpi::Relay {
            other: ctx.accounts.other_program.as_account(),
            book: ctx.accounts.book.as_account(),
        }
        .invoke_on(&desk::ID, &[])
    }

    /// The desk returns four bytes where eight are expected.
    #[instruction(10)]
    pub fn drifted_level(ctx: Ctx<Ask>) -> Result<u64, ProgramError> {
        drifted::cpi::Level {
            book: ctx.accounts.book.as_account(),
        }
        .invoke_on(&desk::ID, &[])
    }

    /// The desk returns a byte that is not a `bool`.
    #[instruction(11)]
    pub fn drifted_flag(ctx: Ctx<Ask>) -> Result<bool, ProgramError> {
        drifted::cpi::Flag {
            book: ctx.accounts.book.as_account(),
        }
        .invoke_on(&desk::ID, &[])
    }

    /// The desk returns eight bytes where four are expected.
    #[instruction(12)]
    pub fn drifted_quote(ctx: Ctx<Ask>, amount: u64) -> Result<u32, ProgramError> {
        drifted::cpi::Quote {
            book: ctx.accounts.book.as_account(),
            amount,
        }
        .invoke_on(&desk::ID, &[])
    }

    /// Create the ledger `held` works on. The context does it when it binds.
    #[instruction(13)]
    pub fn open_ledger(_ctx: Ctx<OpenLedger>) -> ProgramResult {
        Ok(())
    }
}

hopper::program_manifest! {
    program = client,
    layouts = [Ledger],
}
