/// Generate a standalone capped serial allocator with a Hopper program manifest.
///
/// Each namespace starts at a fresh root address. Split delegates unissued serials,
/// issue consumes them, and refill moves a suffix to a consenting empty range.
/// The discriminator and state name identify the version-one 96-byte layout.
/// Enable the `proc-macros` feature and invoke once at the program crate root.
///
/// ```ignore
/// hopper::serial_namespace!(tickets, state = TicketRange, disc = 93);
/// ```
#[macro_export]
macro_rules! serial_namespace {
    ($program:ident, state = $state:ident, disc = $disc:literal $(,)?) => {
        use ::hopper::prelude::*;

        #[derive(Clone, Copy)]
        #[repr(C)]
        #[hopper::state(disc = $disc, version = 1)]
        pub struct $state {
            pub namespace: Address,
            pub authority: Address,
            pub next: WireU64,
            pub end: WireU64,
        }

        hopper::hopper_error! {
            base = 7900;
            EmptyRange,
            InsufficientTickets,
            StaleBoundary,
            WrongNamespace,
            ReceiverNotEmpty,
            WrongReceiverAuthority
        }

        #[derive(Accounts)]
        pub struct Open<'info> {
            #[account(mut)]
            pub authority: Signer<'info>,
            #[account(init, payer = authority, space = $state::LEN)]
            pub root: InitAccount<'info, $state>,
            pub system_program: Program<'info, System>,
        }

        #[derive(Accounts)]
        pub struct Split<'info> {
            #[account(mut)]
            pub authority: Signer<'info>,
            #[account(mut(end), has_one = authority)]
            pub parent: Account<'info, $state>,
            #[account(init, payer = authority, space = $state::LEN)]
            pub child: InitAccount<'info, $state>,
            pub system_program: Program<'info, System>,
        }

        #[derive(Accounts)]
        #[accounts(strict_writes, lamports())]
        pub struct Issue<'info> {
            pub authority: Signer<'info>,
            #[account(mut(next), has_one = authority)]
            pub range: Account<'info, $state>,
        }

        #[derive(Accounts)]
        #[accounts(strict_writes, lamports())]
        pub struct Refill<'info> {
            pub authority: Signer<'info>,
            pub receiver_authority: Signer<'info>,
            #[account(mut(end), has_one = authority)]
            pub donor: Account<'info, $state>,
            #[account(mut(next, end))]
            pub receiver: Account<'info, $state>,
        }

        #[program(max_accounts = 4, sealed)]
        pub mod $program {
            use super::*;

            #[instruction(0)]
            pub fn open(ctx: Ctx<Open>, cap: u64) -> ProgramResult {
                hopper::hopper_require!(cap > 0, EmptyRange);
                ctx.init_root()?;
                let mut root = ctx.accounts.root.get_mut_after_init()?;
                root.namespace = *ctx.accounts.root.key();
                root.authority = *ctx.accounts.authority.key();
                root.next = WireU64::new(0);
                root.end = WireU64::new(cap);
                Ok(())
            }

            #[instruction(1)]
            pub fn split(
                mut ctx: Ctx<Split>,
                expected_end: u64,
                count: u64,
                delegate: Address,
            ) -> ProgramResult {
                hopper::hopper_require!(count > 0, EmptyRange);
                let (namespace, start) = {
                    let parent = ctx.accounts.parent.get()?;
                    hopper::hopper_require!(parent.end.get() == expected_end, StaleBoundary);
                    let start = expected_end.checked_sub(count).ok_or(InsufficientTickets)?;
                    hopper::hopper_require!(start >= parent.next.get(), InsufficientTickets);
                    (parent.namespace, start)
                };
                ctx.init_child()?;
                *ctx.parent_end_mut()? = WireU64::new(start);
                let mut child = ctx.accounts.child.get_mut_after_init()?;
                child.namespace = namespace;
                child.authority = delegate;
                child.next = WireU64::new(start);
                child.end = WireU64::new(expected_end);
                Ok(())
            }

            #[instruction(2)]
            pub fn issue(
                mut ctx: Ctx<Issue>,
                namespace: Address,
                expected_next: u64,
                count: u64,
            ) -> ProgramResult {
                hopper::hopper_require!(count > 0, EmptyRange);
                let end = {
                    let range = ctx.accounts.range.get()?;
                    hopper::hopper_require!(range.namespace == namespace, WrongNamespace);
                    hopper::hopper_require!(range.next.get() == expected_next, StaleBoundary);
                    let end = expected_next
                        .checked_add(count)
                        .ok_or(InsufficientTickets)?;
                    hopper::hopper_require!(end <= range.end.get(), InsufficientTickets);
                    end
                };
                *ctx.range_next_mut()? = WireU64::new(end);
                // CPI consumers can bind the program, namespace and both interval endpoints.
                let mut receipt = [0u8; 48];
                receipt[..32].copy_from_slice(namespace.as_ref());
                receipt[32..40].copy_from_slice(&expected_next.to_le_bytes());
                receipt[40..].copy_from_slice(&end.to_le_bytes());
                hopper::return_data::set_return_data(&receipt);
                Ok(())
            }

            /// Both operators consent to moving an unissued suffix into a spent range.
            #[instruction(3)]
            pub fn refill(
                mut ctx: Ctx<Refill>,
                expected_end: u64,
                expected_empty: u64,
                count: u64,
            ) -> ProgramResult {
                hopper::hopper_require!(count > 0, EmptyRange);
                let start = {
                    let receiver = ctx.accounts.receiver.get()?;
                    let donor = ctx.accounts.donor.get()?;
                    hopper::hopper_require!(
                        receiver.authority == *ctx.accounts.receiver_authority.key(),
                        WrongReceiverAuthority
                    );
                    hopper::hopper_require!(receiver.namespace == donor.namespace, WrongNamespace);
                    hopper::hopper_require!(receiver.next == receiver.end, ReceiverNotEmpty);
                    hopper::hopper_require!(
                        receiver.end.get() == expected_empty && donor.end.get() == expected_end,
                        StaleBoundary
                    );
                    let start = expected_end.checked_sub(count).ok_or(InsufficientTickets)?;
                    hopper::hopper_require!(start >= donor.next.get(), InsufficientTickets);
                    start
                };
                *ctx.donor_end_mut()? = WireU64::new(start);
                *ctx.receiver_next_mut()? = WireU64::new(start);
                *ctx.receiver_end_mut()? = WireU64::new(expected_end);
                Ok(())
            }
        }

        hopper::program_manifest! {
            program = $program,
            layouts = [$state],
            events = [],
        }
    };
}
