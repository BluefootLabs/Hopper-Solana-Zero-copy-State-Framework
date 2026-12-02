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

const _: () = assert!(Settle::CLOSES_HELD);
const _: () = assert!(!Increment::CLOSES_HELD);

fn main() {}
