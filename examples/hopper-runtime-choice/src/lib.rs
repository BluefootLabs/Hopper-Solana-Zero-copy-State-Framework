#![cfg_attr(target_os = "solana", no_std)]

use hopper::prelude::*;
mod state;
pub use state::StockPage;

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

#[derive(Accounts)]
pub struct ReadAssignment<'info> {
    pub feed: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct Receive<'info> {
    pub merchant: Signer<'info>,
    pub producer: UncheckedAccount<'info>,
    pub feed: UncheckedAccount<'info>,
}

#[derive(Accounts)]
#[instruction(id: u64)]
pub struct Open<'info> {
    #[account(mut)]
    pub merchant: Signer<'info>,
    #[account(init, payer = merchant, space = StockPage::LEN, indexed_page(merchant, id))]
    pub page: InitAccount<'info, StockPage>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Publish<'info> {
    #[account(mut)]
    pub feed: Signer<'info>,
}

#[program(max_accounts = 5, sealed)]
pub mod assignment {
    use super::*;

    #[instruction(0)]
    pub fn read_assignment(ctx: Ctx<ReadAssignment>) -> ProgramResult {
        let feed = ctx.accounts.feed.as_account();
        feed.require_owned_by(ctx.program_id())?;
        let data = feed.try_borrow()?;
        let bytes = <[u8; 8]>::try_from(&data[..]).map_err(|_| ProgramError::InvalidAccountData)?;
        hopper::return_data::try_set_return_pod(&bytes)
    }

    #[instruction(1)]
    #[remaining_accounts(max = 2)]
    pub fn receive(ctx: Ctx<Receive>, first: u64, second: u64, quantity: u64) -> ProgramResult {
        // The merchant signs both the provider and the feed. The provider gets
        // one read-only account and no merchant signer or stock page.
        let producer = ctx.accounts.producer.as_account();
        producer.check_executable()?;
        let feed = ctx.accounts.feed.as_account();
        let metas = [hopper::cpi::InstructionAccount::readonly(feed.address())];
        hopper::cpi::invoke(
            &hopper::cpi::InstructionView {
                program_id: producer.address(),
                accounts: &metas,
                data: &[0],
            },
            &[feed],
        )?;
        let bytes = hopper::return_data::read_return_exact::<[u8; 8]>(producer.address())?;
        StockPage::update_indexed_choice::<2>(
            &ctx.remaining_accounts(),
            ctx.program_id(),
            ctx.accounts.merchant.key(),
            &[first, second],
            u64::from_le_bytes(bytes),
            |stock| stock.checked_add_assign(quantity),
        )
    }

    #[instruction(2, ctx_args = 1)]
    pub fn open(ctx: Ctx<Open>, id: u64) -> ProgramResult {
        ctx.init_page(id)
    }

    #[instruction(3)]
    pub fn publish(ctx: Ctx<Publish>, id: u64) -> ProgramResult {
        let feed = ctx.accounts.feed.as_account();
        feed.require_owned_by(ctx.program_id())?;
        let mut data = feed.try_borrow_mut()?;
        let bytes = <&mut [u8; 8]>::try_from(&mut data[..])
            .map_err(|_| ProgramError::InvalidAccountData)?;
        *bytes = id.to_le_bytes();
        Ok(())
    }
}

hopper::program_manifest! { program = assignment, layouts = [StockPage], events = [] }
