//! Physical placement for once-only, unordered operations. Page seeds are
//! `[b"once-page-v1", book address, page number as eight little-endian bytes]`.

pub use hopper_core::once::{folded_code, locate, locate_stored, Location};

/// Generate a standalone program that consumes each u64 nonce once per book.
/// Book creation fixes the authority and placement. Anyone can fund its canonical
/// pages. Only the authority can consume a nonce. Invoke once at the crate root.
#[cfg(feature = "proc-macros")]
#[macro_export]
macro_rules! once_namespace {
    ($program:ident, book = $book:ident($book_disc:literal), page = $page:ident($page_disc:literal) $(,)?) => {
        use ::hopper::prelude::*;

        const _: () = assert!($book_disc != $page_disc, "book and page need distinct discriminators");

        #[derive(Clone, Copy)]
        #[repr(C)]
        #[hopper::state(disc = $book_disc, version = 1)]
        pub struct $book {
            pub authority: Address,
            pub lane_bits: u8,
        }

        #[derive(Clone, Copy)]
        #[repr(C)]
        #[hopper::state(disc = $page_disc, version = 1)]
        pub struct $page {
            pub book: Address,
            pub authority: Address,
            pub number: WireU64,
            pub lane_bits: u8,
            pub used: [u8; 32],
        }

        hopper::hopper_error! {
            base = 7950;
            InvalidLaneCount,
            WrongBook,
            WrongPage,
            AlreadyUsed
        }

        #[derive(Accounts)]
        pub struct OpenBook<'info> {
            #[account(mut)]
            pub payer: Signer<'info>,
            #[account(init, payer = payer, space = $book::LEN)]
            pub book: InitAccount<'info, $book>,
            pub system_program: Program<'info, System>,
        }

        #[derive(Accounts)]
        #[instruction(number: u64)]
        pub struct OpenPage<'info> {
            #[account(mut)]
            pub payer: Signer<'info>,
            pub book: Account<'info, $book>,
            #[account(init, payer = payer, space = $page::LEN,
                seeds = [b"once-page-v1", book.address().as_array(), &number.to_le_bytes()], bump)]
            pub page: InitAccount<'info, $page>,
            pub system_program: Program<'info, System>,
        }

        #[derive(Accounts)]
        #[accounts(strict_writes, lamports())]
        pub struct Consume<'info> {
            pub authority: Signer<'info>,
            #[account(mut(used), has_one = authority)]
            pub page: Account<'info, $page>,
        }

        impl OpenBookCtx<'_, '_> {
            fn write_placement(self, authority: Address, placement: u8) -> ProgramResult {
                self.init_book()?;
                let mut book = self.accounts.book.get_mut_after_init()?;
                book.authority = authority;
                book.lane_bits = placement;
                Ok(())
            }
        }

        #[program(max_accounts = 4, sealed)]
        pub mod $program {
            use super::*;

            #[instruction(0)]
            pub fn open_book(ctx: Ctx<OpenBook>, authority: Address, lanes: u16) -> ProgramResult {
                hopper::hopper_require!(lanes.is_power_of_two() && lanes <= 256, InvalidLaneCount);
                ctx.write_placement(authority, lanes.trailing_zeros() as u8)
            }

            #[instruction(1, ctx_args = 1)]
            pub fn open_page(ctx: Ctx<OpenPage>, number: u64) -> ProgramResult {
                hopper::hopper_require!(number <= u64::MAX >> 8, WrongPage);
                ctx.init_page(number)?;
                let book = ctx.accounts.book.get()?;
                let mut page = ctx.accounts.page.get_mut_after_init()?;
                page.book = *ctx.accounts.book.key();
                page.authority = book.authority;
                page.number = WireU64::new(number);
                page.lane_bits = book.lane_bits;
                page.used = [0; 32];
                Ok(())
            }

            #[instruction(2)]
            pub fn consume(mut ctx: Ctx<Consume>, book: Address, nonce: u64) -> ProgramResult {
                let bit = {
                    let page = ctx.accounts.page.get()?;
                    hopper::hopper_require!(page.book == book, WrongBook);
                    let at = ::hopper::once::locate_stored(nonce, page.lane_bits).ok_or(InvalidLaneCount)?;
                    hopper::hopper_require!(page.number.get() == at.page, WrongPage);
                    at.bit
                };
                let mut used = ctx.page_used_mut()?;
                let byte = &mut used[usize::from(bit >> 3)];
                let mask = 1u8 << (bit & 7);
                hopper::hopper_require!(*byte & mask == 0, AlreadyUsed);
                *byte |= mask;
                Ok(())
            }

            #[instruction(3)]
            pub fn open_folded_book(ctx: Ctx<OpenBook>, authority: Address, lanes: u16) -> ProgramResult {
                let placement = ::hopper::once::folded_code(lanes).ok_or(InvalidLaneCount)?;
                ctx.write_placement(authority, placement)
            }
        }

        hopper::program_manifest! {
            program = $program,
            layouts = [$book, $page],
            events = [],
        }
    };
}
