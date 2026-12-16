#![cfg_attr(target_os = "solana", no_std)]
use hopper::prelude::*;

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

macro_rules! ledger_page {
    ($($placement:meta),*) => {
        #[derive(Clone, Copy)]
        #[repr(C)]
        #[cfg_attr(feature = "packed-pages", hopper::state(disc = 98, fixed_header, indexed(field = balances $(, $placement)*)))]
        #[cfg_attr(not(feature = "packed-pages"), hopper::state(disc = 98, indexed(field = balances $(, $placement)*)))]
        pub struct Book {
            pub balances: [WireU64; 16],
        }
    }
}

#[cfg(feature = "linear")]
ledger_page!();
#[cfg(all(not(feature = "linear"), feature = "profiled"))]
ledger_page!(placement = "settlements.placement.json");
#[cfg(all(
    not(feature = "linear"),
    not(feature = "profiled"),
    feature = "two-lane"
))]
ledger_page!(lanes = 2);
#[cfg(all(
    feature = "grouped",
    not(any(feature = "linear", feature = "profiled", feature = "two-lane"))
))]
ledger_page!(placement = "grouped.placement.json");
#[cfg(not(any(
    feature = "linear",
    feature = "profiled",
    feature = "two-lane",
    feature = "grouped"
)))]
ledger_page!(lanes = 4);

#[derive(Accounts)]
#[instruction(id: u64)]
pub struct Open<'info> {
    #[account(mut)]
    pub issuer: Signer<'info>,
    #[account(init, payer = issuer, space = Book::LEN, indexed_page(issuer, id))]
    pub page: InitAccount<'info, Book>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Ledger<'info> {
    pub issuer: Signer<'info>,
}

#[program(max_accounts = 4, sealed)]
pub mod ledger {
    use super::*;

    #[instruction(0, ctx_args = 1)]
    pub fn open(_ctx: Ctx<Open>, _id: u64) -> ProgramResult {
        Ok(())
    }

    #[instruction(1)]
    #[records_mut(Book.balances, balance = issuer[id])]
    pub fn issue(ctx: Ctx<Ledger>, id: u64, amount: u64) -> ProgramResult {
        balance.checked_add_assign(amount)
    }

    #[instruction(2)]
    #[records_mut(Book.balances, source = issuer[from_id], recipient = issuer[to_id], fees = issuer[fee_id])]
    pub fn settle(
        ctx: Ctx<Ledger>,
        from_id: u64,
        to_id: u64,
        fee_id: u64,
        amount: u64,
        fee: u64,
    ) -> ProgramResult {
        let net = amount
            .checked_sub(fee)
            .ok_or(ProgramError::InvalidInstructionData)?;
        source.checked_sub_assign(amount)?;
        recipient.checked_add_assign(net)?;
        fees.checked_add_assign(fee)
    }
}

hopper::program_manifest! { program = ledger, layouts = [Book], events = [] }
