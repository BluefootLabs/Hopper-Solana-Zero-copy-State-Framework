use hopper::prelude::*;

// `State` and `StateMut` hold the account from bind until the context is
// dropped, so a handler reads and writes fields with no load step.
#[derive(Clone, Copy)]
#[repr(C)]
#[account(discriminator = 1, version = 1)]
pub struct Counter {
    #[bump]
    pub bump: u8,
    pub count: WireU64,
}

#[derive(Clone, Copy)]
#[repr(C)]
#[account(discriminator = 2, version = 1)]
pub struct Limits {
    pub ceiling: WireU64,
}

#[derive(Accounts)]
pub struct Increment<'info> {
    pub authority: Signer<'info>,

    // Read in place. The type needs no attribute.
    pub limits: State<'info, Limits>,

    // Written in place. `StateMut` implies `mut`.
    #[account(seeds = [b"counter", authority.address().as_array()], bump = stored)]
    pub counter: StateMut<'info, Counter>,

    // An optional slot holds its account only when one is passed.
    pub archive: Option<State<'info, Counter>>,
}

#[program(entrypoint = false)]
mod held {
    use super::*;

    #[instruction(0)]
    pub fn increment(ctx: Ctx<Increment>, by: u64) -> ProgramResult {
        let ceiling = ctx.accounts.limits.ceiling.get();
        ctx.accounts.counter.count.checked_add_assign(by)?;
        if ctx.accounts.counter.count.get() > ceiling {
            return Err(ProgramError::InvalidArgument);
        }

        // The whole state as one `&mut`, for a helper that takes it.
        bump_once(&mut ctx.accounts.counter)?;

        if let Some(archive) = &ctx.accounts.archive {
            let _ = archive.count.get();
        }
        let _ = ctx.accounts.counter.address();
        let _ = ctx.accounts.limits.lamports();
        Ok(())
    }
}

fn bump_once(counter: &mut Counter) -> ProgramResult {
    counter.count.checked_add_assign(1)
}

// A held account can still sign a CPI, receive lamports from one, and be
// closed.
#[derive(Accounts)]
pub struct Settle<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    #[account(
        seeds = [b"counter", authority.address().as_array()],
        bump = stored,
        close = authority,
    )]
    pub counter: StateMut<'info, Counter>,

    #[account(mut)]
    pub till: UncheckedAccount<'info>,

    pub system_program: Program<'info, System>,
}

#[program(entrypoint = false)]
mod settle {
    use super::*;

    #[instruction(0)]
    pub fn settle(ctx: Ctx<Settle>, tip: u64) -> ProgramResult {
        let authority = ctx.accounts.authority.as_account();
        let till = ctx.accounts.till.as_account();

        // Read-only in the CPI: the hold stays, and the state is readable.
        // The seeds come from the field's own declaration.
        let paid = ctx.sign_as_counter(|counter, state, signers| {
            hopper::system::Transfer {
                from: authority,
                to: till,
                lamports: state.count.get(),
            }
            .invoke_signed(signers)?;
            let _ = counter.address();
            Ok(state.count.get())
        })?;

        // The same loan with the seeds spelled by hand.
        ctx.accounts.counter.lend(|counter, state| {
            let bump = [state.bump];
            let seeds = hopper::seeds!(b"counter", authority.address().as_array(), &bump);
            let _ = hopper::cpi::Signer::from(&seeds);
            let _ = counter.address();
        });

        // Writable in the CPI: released for the call, then held again.
        ctx.accounts.counter.lend_mut(|counter| {
            hopper::system::Transfer {
                from: authority,
                to: counter,
                lamports: tip,
            }
            .invoke()
        })?;

        ctx.accounts.counter.count.checked_sub_assign(paid)
        // `close = authority` runs after this returns `Ok`.
    }
}

// A layout that stores its seeds: a ticket keeps the owner it was issued
// to and its number.
pub const TICKET: &[u8] = b"ticket";

#[account(seeds = [TICKET, owner: Address, number: u64], any_bump)]
pub struct Ticket {
    pub uses: u64,
    pub issued_by: Address,
}

// `init` on a `StateMut` field: the context creates the account and then
// holds it, so the handler writes the first values in place.
#[derive(Accounts)]
#[instruction(number: u64, bump: u8)]
pub struct Issue<'info> {
    #[account(mut)]
    pub owner: Signer<'info>,

    // Held already when the ticket is created, and still readable by the
    // creation, which runs before any hold is taken.
    pub limits: StateMut<'info, Limits>,

    #[account(
        init,
        payer = owner,
        seeds = [TICKET, owner, &number.to_le_bytes()],
        bump = bump
    )]
    pub ticket: StateMut<'info, Ticket>,

    pub system_program: Program<'info, System>,
}

// `_` takes a stored seed as it is: any ticket of this owner, whatever its
// number.
#[derive(Accounts)]
pub struct Punch<'info> {
    pub owner: Signer<'info>,

    #[account(seeds = [TICKET, owner, _])]
    pub ticket: StateMut<'info, Ticket>,
}

#[program(entrypoint = false)]
mod tickets {
    use super::*;

    #[instruction(0)]
    pub fn issue(ctx: Ctx<Issue>, _number: u64, _bump: u8) -> ProgramResult {
        let ticket = &mut ctx.accounts.ticket;
        ticket.uses.set(1);
        ticket.issued_by = *ctx.accounts.owner.key();
        ctx.accounts.limits.ceiling.checked_add_assign(1)
    }

    #[instruction(1)]
    pub fn punch(ctx: Ctx<Punch>) -> ProgramResult {
        let ticket = &mut ctx.accounts.ticket;
        ticket.uses.checked_add_assign(1)?;
        // The number the context did not name is still there to read.
        let _ = ticket.seeds()?.number.get();
        Ok(())
    }
}

const _: () = assert!(Settle::CLOSES_HELD);
const _: () = assert!(!Increment::CLOSES_HELD);

fn main() {}
