#![cfg_attr(target_os = "solana", no_std)]
use hopper::prelude::*;

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 100, indexed(field = prices))]
pub struct Catalog {
    pub prices: [WireU32; 16],
}

#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 101, indexed(field = totals, lanes = 4))]
pub struct Orders {
    pub totals: [WireU64; 16],
}

#[derive(Accounts)]
pub struct Quote<'info> {
    /// The buyer chooses a catalog namespace and signs for their own quotes.
    pub shop: UncheckedAccount<'info>,
    pub buyer: Signer<'info>,
}

#[derive(Accounts)]
#[instruction(id: u64)]
pub struct OpenCatalog<'info> {
    #[account(mut)]
    pub shop: Signer<'info>,
    #[account(init, payer = shop, space = Catalog::LEN, indexed_page(shop, id))]
    pub page: InitAccount<'info, Catalog>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
#[instruction(id: u64)]
pub struct OpenOrders<'info> {
    #[account(mut)]
    pub buyer: Signer<'info>,
    #[account(init, payer = buyer, space = Orders::LEN, indexed_page(buyer, id))]
    pub page: InitAccount<'info, Orders>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Publish<'info> {
    pub shop: Signer<'info>,
}

#[cfg(not(feature = "external-catalogs"))]
#[program(max_accounts = 6, sealed)]
pub mod quotes {
    use super::*;

    #[instruction(0)]
    #[records(Catalog.prices, unit = shop[item], shipping = shop[zone])]
    #[records(Orders.totals, previous = buyer[prior_id], mut total = buyer[order_id])]
    pub fn quote(
        ctx: Ctx<Quote>,
        item: u64,
        zone: u64,
        prior_id: u64,
        order_id: u64,
        quantity: u32,
    ) -> ProgramResult {
        let charge = u64::from(unit.get()) * u64::from(quantity);
        let amount = previous
            .get()
            .checked_add(charge)
            .and_then(|n| n.checked_add(u64::from(shipping.get())))
            .ok_or(ProgramError::ArithmeticOverflow)?;
        total.set(amount);
        Ok(())
    }

    #[instruction(1, ctx_args = 1)]
    pub fn open_catalog(ctx: Ctx<OpenCatalog>, id: u64) -> ProgramResult {
        ctx.init_page(id)
    }

    #[instruction(2, ctx_args = 1)]
    pub fn open_orders(ctx: Ctx<OpenOrders>, id: u64) -> ProgramResult {
        ctx.init_page(id)
    }

    #[instruction(3)]
    #[records(Catalog.prices, mut price = shop[item])]
    pub fn publish_price(ctx: Ctx<Publish>, item: u64, amount: u32) -> ProgramResult {
        price.set(amount);
        Ok(())
    }
}

#[cfg(all(feature = "external-catalogs", not(feature = "address-catalogs")))]
#[program(max_accounts = 5, sealed)]
pub mod quotes {
    use super::*;

    #[instruction(0)]
    #[records(Catalog.prices @ "CQ5hfvqgz8zq5uQB76h51atbVpMSS7qsYezFhp3VYywq", unit = shop[item])]
    #[records(Catalog.prices @ "5EUs3Q13owixUbjaMpE37DkB9sNqEdGr97DezYthGAkC", shipping = shop[zone])]
    #[records(Orders.totals, mut total = buyer[order_id])]
    pub fn quote(
        ctx: Ctx<Quote>,
        item: u64,
        zone: u64,
        order_id: u64,
        quantity: u32,
        limit: u64,
    ) -> ProgramResult {
        let amount = u64::from(unit.get()) * u64::from(quantity) + u64::from(shipping.get());
        if amount > limit {
            return Err(ProgramError::InvalidArgument);
        }
        total.set(amount);
        Ok(())
    }

    #[instruction(2, ctx_args = 1)]
    pub fn open_orders(ctx: Ctx<OpenOrders>, id: u64) -> ProgramResult {
        ctx.init_page(id)
    }
}

#[cfg(feature = "address-catalogs")]
#[derive(Accounts)]
pub struct Buyer<'info> {
    pub buyer: Signer<'info>,
}

#[cfg(feature = "address-catalogs")]
#[inline(always)]
fn quoted_total(unit: u32, shipping: u32, quantity: u32, limit: u64) -> Result<u64, ProgramError> {
    let amount = u64::from(unit) * u64::from(quantity) + u64::from(shipping);
    if amount > limit {
        return Err(ProgramError::InvalidArgument);
    }
    Ok(amount)
}

#[cfg(feature = "page-runs")]
#[derive(Accounts)]
pub struct BuyerPage<'info> {
    pub buyer: Signer<'info>,
    #[account(mut)]
    pub orders: UncheckedAccount<'info>,
}

#[cfg(feature = "page-runs")]
#[hopper::pod]
#[repr(C)]
#[derive(Clone, Copy)]
pub struct QuoteRow {
    pub slot: u8,
    pub quantity: WireU32,
    pub limit: WireU64,
}

#[cfg(feature = "address-catalogs")]
macro_rules! address_consumer {
    ($max:tt $(, $form:meta)?; $($extra:item)*) => {
#[program(max_accounts = $max, sealed)]
pub mod quotes {
    use super::*;

    #[instruction(0)]
    $(#[$form])?
    #[records(Catalog.prices @ "CQ5hfvqgz8zq5uQB76h51atbVpMSS7qsYezFhp3VYywq", unit = arg(shop)[item])]
    #[records(Catalog.prices @ "5EUs3Q13owixUbjaMpE37DkB9sNqEdGr97DezYthGAkC", shipping = arg(shop)[zone])]
    #[records(Orders.totals, mut total = buyer[order_id])]
    pub fn quote(ctx: Ctx<Buyer>, shop: Address, item: u64, zone: u64, order_id: u64, quantity: u32, limit: u64) -> ProgramResult {
        total.set(quoted_total(unit.get(), shipping.get(), quantity, limit)?);
        Ok(())
    }

    #[instruction(2, ctx_args = 1)]
    pub fn open_orders(ctx: Ctx<OpenOrders>, id: u64) -> ProgramResult {
        ctx.init_page(id)
    }
    $($extra)*
}
    };
}

#[cfg(all(feature = "address-catalogs", not(feature = "packed-addresses")))]
address_consumer!(4;);
#[cfg(feature = "packed-addresses")]
macro_rules! packed_consumer {
    ($max:tt; $($handler:item)*) => {
address_consumer!($max, account_key_arg(shop, tag = 4);
    #[instruction(5)]
    #[account_key_arg(expected, tag = 6)]
    pub fn verify_buyer(ctx: Ctx<Buyer>, memo: HopperString<24>, expected: Address) -> ProgramResult {
        if ctx.accounts.buyer.key() != &expected || memo.as_str()?.is_empty() {
            return Err(ProgramError::InvalidArgument);
        }
        if !ctx.remaining_accounts().is_empty() {
            return Err(ProgramError::InvalidAccountData);
        }
        Ok(())
    }
    $($handler)*
);
    };
}

#[cfg(all(feature = "packed-addresses", not(feature = "page-runs")))]
packed_consumer!(5;);

#[cfg(feature = "page-runs")]
macro_rules! page_consumer {
    ($max:tt; $($handler:item)*) => {
    packed_consumer! { $max;
    #[instruction(7)]
    #[account_key_arg(shop, tag = 8)]
    #[records(Catalog.prices @ "CQ5hfvqgz8zq5uQB76h51atbVpMSS7qsYezFhp3VYywq", unit = arg(shop)[item])]
    #[records(Catalog.prices @ "5EUs3Q13owixUbjaMpE37DkB9sNqEdGr97DezYthGAkC", shipping = arg(shop)[zone])]
    pub fn quote_page(ctx: Ctx<BuyerPage>, shop: Address, item: u64, zone: u64, number: u64,
        rows: BoundedSlice<'_, QuoteRow, 64>) -> ProgramResult {
        let (unit, shipping) = (unit.get(), shipping.get());
        Orders::visit_indexed_page_mut(ctx.accounts.orders.as_account(), ctx.program_id(),
            ctx.accounts.buyer.key(), number, rows.as_slice(), |row| row.slot, |_id,row,total| {
                total.set(quoted_total(unit, shipping, row.quantity.get(), row.limit.get())?);
                Ok(())
            })
    }
    $($handler)*
    }
    };
}

#[cfg(all(feature = "page-runs", not(feature = "account-streams")))]
page_consumer!(5;);

#[cfg(feature = "account-streams")]
#[derive(Accounts)]
pub struct StreamBuyer<'info> {
    pub buyer: Signer<'info>,
    pub unit: UncheckedAccount<'info>,
    pub shipping: UncheckedAccount<'info>,
}

#[cfg(feature = "account-streams")]
#[hopper::pod]
#[repr(C)]
#[derive(Clone, Copy)]
pub struct StreamOrder {
    pub page: u8,
    pub slot: u8,
    pub quantity: WireU32,
    pub limit: WireU64,
}

#[cfg(feature = "account-streams")]
#[hopper::pod]
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ProposedDebit {
    pub holding: u8,
    pub amount: WireU64,
}

#[cfg(feature = "account-streams")]
page_consumer! { 11;
    #[instruction(9)]
    #[remaining_accounts(max = 8)]
    pub fn quote_stream(ctx: Ctx<StreamBuyer>, shop: Address, item: u64, zone: u64,
        pages: BoundedSlice<'_, WireU64, 8>, rows: BoundedSlice<'_, StreamOrder, 128>) -> ProgramResult {
        let accounts = &ctx.accounts;
        let unit = Catalog::read_indexed(accounts.unit.as_account(),
            &hopper::address!("CQ5hfvqgz8zq5uQB76h51atbVpMSS7qsYezFhp3VYywq"), &shop, item, |p| p.get())?;
        let shipping = Catalog::read_indexed(accounts.shipping.as_account(),
            &hopper::address!("5EUs3Q13owixUbjaMpE37DkB9sNqEdGr97DezYthGAkC"), &shop, zone, |p| p.get())?;
        Orders::visit_indexed_pages_mut::<8, _>(&ctx.remaining_accounts(), ctx.program_id(), accounts.buyer.key(),
            pages.as_slice(), rows.as_slice(), |row| (row.page, row.slot), |_, row, total| {
                total.set(quoted_total(unit, shipping, row.quantity.get(), row.limit.get())?);
                Ok(())
            })
    }

    /// Check a proposed spending plan against ordinary classic SPL token holdings.
    #[instruction(10)]
    #[remaining_accounts(max = 8)]
    pub fn check_debits(ctx: Ctx<Buyer>, mint: Address, rows: BoundedSlice<'_, ProposedDebit, 128>) -> ProgramResult {
        ctx.remaining_accounts().visit_rows::<8, _, _, _>(rows.as_slice(), |row| (row.holding, ()), |_, account| {
            let holding = ExternalAccount::<hopper::token::SplTokenAccount>::try_new(account)?.view()?;
            if !holding.is_initialized() || holding.mint() != mint || holding.authority() != *ctx.accounts.buyer.key() {
                return Err(ProgramError::InvalidAccountData);
            }
            Ok(holding.amount())
        }, |row, (), available| {
            *available = available.checked_sub(row.amount.get()).ok_or(ProgramError::InsufficientFunds)?;
            Ok(())
        })
    }
}

hopper::program_manifest! { program = quotes, layouts = [Catalog, Orders], events = [] }
