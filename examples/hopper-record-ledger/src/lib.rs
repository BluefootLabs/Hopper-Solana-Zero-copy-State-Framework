#![cfg_attr(target_os = "solana", no_std)]
use hopper::prelude::*;

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

#[derive(Clone, Copy)]
#[repr(C)]
#[cfg_attr(feature = "linear", hopper::state(disc = 98, indexed(field = balances)))]
#[cfg_attr(all(not(feature = "linear"), feature = "profiled"), hopper::state(disc = 98, indexed(field = balances, placement = "settlements.placement.json")))]
#[cfg_attr(all(not(feature = "linear"), not(feature = "profiled"), feature = "two-lane"), hopper::state(disc = 98, indexed(field = balances, lanes = 2)))]
#[cfg_attr(all(feature = "grouped", not(any(feature = "linear", feature = "profiled", feature = "two-lane"))), hopper::state(disc = 98, indexed(field = balances, placement = "grouped.placement.json")))]
#[cfg_attr(not(any(feature = "linear", feature = "profiled", feature = "two-lane", feature = "grouped")), hopper::state(disc = 98, indexed(field = balances, lanes = 4)))]
pub struct Book {
    pub balances: [WireU64; 16],
}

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
    pub fn open(ctx: Ctx<Open>, id: u64) -> ProgramResult {
        ctx.init_page(id)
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
