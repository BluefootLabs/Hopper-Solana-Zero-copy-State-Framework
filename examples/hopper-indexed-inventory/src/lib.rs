#![cfg_attr(target_os = "solana", no_std)]

use hopper::prelude::*;

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

#[derive(Clone, Copy)]
#[repr(C)]
#[cfg_attr(feature = "linear", hopper::state(disc = 96, indexed(field = stock)))]
#[cfg_attr(not(feature = "linear"), hopper::state(disc = 96, indexed(field = stock, lanes = 4)))]
pub struct Inventory {
    pub stock: [WireU64; 16],
}

#[derive(Accounts)]
#[instruction(id: u64)]
pub struct Open<'info> {
    #[account(mut)]
    pub merchant: Signer<'info>,
    #[account(init, payer = merchant, space = Inventory::LEN, indexed_page(merchant, id))]
    pub page: InitAccount<'info, Inventory>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Adjust<'info> {
    pub merchant: Signer<'info>,
    #[account(mut)]
    pub page: Account<'info, Inventory>,
}

#[program(max_accounts = 3, sealed)]
pub mod inventory {
    use super::*;

    #[instruction(0, ctx_args = 1)]
    pub fn open(ctx: Ctx<Open>, id: u64) -> ProgramResult {
        ctx.init_page(id)
    }

    #[instruction(1)]
    #[transition(credit(page.stock[merchant, id]) = quantity)]
    pub fn restock(ctx: Ctx<Adjust>, id: u64, quantity: u64) -> ProgramResult {}
}

hopper::program_manifest! { program = inventory, layouts = [Inventory], events = [] }

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(feature = "linear"))]
    mod linear {
        use super::*;
        #[derive(Clone, Copy)]
        #[repr(C)]
        #[hopper::state(disc = 96, indexed(field = stock))]
        pub struct Inventory {
            pub stock: [WireU64; 16],
        }
    }

    #[derive(Clone, Copy)]
    #[repr(C)]
    #[hopper::state(compact, disc = 97, indexed(field = flags, lanes = 2))]
    struct Flags {
        flags: [u8; 8],
    }

    #[test]
    fn geometry_is_bound_to_the_layout_and_exported_for_clients() {
        let lanes = if cfg!(feature = "linear") { 1 } else { 4 };
        #[cfg(not(feature = "linear"))]
        {
            assert_ne!(Inventory::LAYOUT_ID, linear::Inventory::LAYOUT_ID);
            assert_eq!(linear::Inventory::index_location(1), (0, 1));
        }
        assert_eq!(Inventory::index_location(1), (u64::from(lanes != 1), 1));
        assert_eq!(Flags::index_location(9), (0, 1));
        let index = PROGRAM_INDEXES[0].unwrap();
        assert_eq!(
            (index.layout, index.field, index.slots, index.lanes),
            ("Inventory", "stock", 16, lanes)
        );
    }
}
