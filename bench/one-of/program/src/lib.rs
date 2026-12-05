//! A granary: one `deliver` instruction that takes whichever store and
//! whichever approval it is handed.
//!
//! Grain is kept in a silo or in a loft. They are different layouts: a silo
//! counts sacks, and a loft counts the deliveries as well. Each names its
//! keeper, and a keeper is a wallet or the growers' council. A wallet
//! approves by signing. The council is an account of this program, so it
//! cannot sign. It approves by being a council with a quorum.
//!
//! - `deliver` declares both accounts as choices. `store` is
//!   `OneOf<Store>`, a silo or a loft held for writing, and `approval` is
//!   `OneOf<Approval>`, a signer or a council. The context decides which
//!   variant each account is when it binds, and the handler matches.
//! - `deliver_to_silo` and `deliver_to_loft` are the same delivery with the
//!   types fixed. A program without a choice ships one of these for every
//!   pairing it accepts.
//! - `deliver_by_hand` takes both accounts unchecked and sorts them out in
//!   the handler.
//!
//! Instruction data: a tag byte, `0` to `3` in the order above, then the
//! sacks as eight little-endian bytes.
#![cfg_attr(target_os = "solana", no_std)]

use hopper::prelude::*;

hopper::nostd_runtime!();

/// The seats a council needs before it approves anything.
pub const QUORUM: u8 = 3;

#[error_code]
pub enum GranaryError {
    /// The council has fewer seats than a quorum.
    NoQuorum = 6_400,
}

/// Grain kept loose.
#[account]
pub struct Silo {
    pub keeper: Address,
    pub sacks: u64,
}

/// Grain kept bagged. It counts the deliveries as well as the sacks.
#[account]
pub struct Loft {
    pub keeper: Address,
    pub deliveries: u32,
    pub sacks: u64,
}

/// The growers' council.
#[account]
pub struct Council {
    #[check(value >= QUORUM, error = GranaryError::NoQuorum)]
    pub seats: u8,
}

/// Where a delivery goes.
#[derive(OneOf)]
pub enum Store<'info> {
    Silo(StateMut<'info, Silo>),
    Loft(StateMut<'info, Loft>),
}

/// Who lets a delivery in.
#[derive(OneOf)]
pub enum Approval<'info> {
    /// The keeper's own wallet. It signs.
    Warden(Signer<'info>),
    /// The growers' council, for a store the council keeps.
    Council(State<'info, Council>),
}

#[derive(Accounts)]
pub struct Deliver<'info> {
    pub approval: OneOf<Approval<'info>>,

    #[account(mut)]
    pub store: OneOf<Store<'info>>,
}

#[derive(Accounts)]
pub struct ToSilo<'info> {
    pub warden: Signer<'info>,

    pub store: StateMut<'info, Silo>,
}

#[derive(Accounts)]
pub struct ToLoft<'info> {
    pub council: State<'info, Council>,

    pub store: StateMut<'info, Loft>,
}

/// The accounts with nothing promised about them.
#[derive(Accounts)]
pub struct ByHand<'info> {
    pub approval: UncheckedAccount<'info>,

    #[account(mut)]
    pub store: UncheckedAccount<'info>,
}

hopper::program_manifest! {
    program = granary,
    layouts = [Silo, Loft, Council],
}

#[program(profile = "tiny")]
pub mod granary {
    use super::*;

    #[instruction(0)]
    pub fn deliver(ctx: Ctx<Deliver>, sacks: u64) -> ProgramResult {
        let approved_by = ctx.accounts.approval.address();
        match &mut ctx.accounts.store {
            Store::Silo(silo) => {
                require_keys_eq!(silo.keeper, *approved_by, ProgramError::IncorrectAuthority);
                silo.sacks.checked_add_assign(sacks)
            }
            Store::Loft(loft) => {
                require_keys_eq!(loft.keeper, *approved_by, ProgramError::IncorrectAuthority);
                loft.deliveries.checked_add_assign(1)?;
                loft.sacks.checked_add_assign(sacks)
            }
        }
    }

    #[instruction(1)]
    pub fn deliver_to_silo(ctx: Ctx<ToSilo>, sacks: u64) -> ProgramResult {
        let approved_by = ctx.accounts.warden.address();
        let silo = &mut ctx.accounts.store;
        require_keys_eq!(silo.keeper, *approved_by, ProgramError::IncorrectAuthority);
        silo.sacks.checked_add_assign(sacks)
    }

    #[instruction(2)]
    pub fn deliver_to_loft(ctx: Ctx<ToLoft>, sacks: u64) -> ProgramResult {
        let approved_by = ctx.accounts.council.address();
        let loft = &mut ctx.accounts.store;
        require_keys_eq!(loft.keeper, *approved_by, ProgramError::IncorrectAuthority);
        loft.deliveries.checked_add_assign(1)?;
        loft.sacks.checked_add_assign(sacks)
    }

    /// What `deliver` does, written out. Each test is made once: the flags
    /// and the owner first, then the discriminator picks the layout to load.
    #[instruction(3)]
    pub fn deliver_by_hand(ctx: Ctx<ByHand>, sacks: u64) -> ProgramResult {
        let program_id = ctx.program_id();
        let approval = ctx.accounts.approval.as_account();
        let store = ctx.accounts.store.as_account();

        // A wallet approves by signing. Anything else has to be a council
        // of this program with a quorum.
        if !approval.is_signer() {
            let council = State::<Council>::try_new(approval, program_id)?;
            require!(council.seats >= QUORUM, GranaryError::NoQuorum.into());
        }

        store.check_writable()?;
        store.check_owned_by(program_id)?;
        if store.disc() == Silo::DISC {
            let mut silo = store.load_mut::<Silo>()?;
            require_keys_eq!(
                silo.keeper,
                *approval.address(),
                ProgramError::IncorrectAuthority
            );
            silo.sacks.checked_add_assign(sacks)
        } else {
            let mut loft = store.load_mut::<Loft>()?;
            require_keys_eq!(
                loft.keeper,
                *approval.address(),
                ProgramError::IncorrectAuthority
            );
            loft.deliveries.checked_add_assign(1)?;
            loft.sacks.checked_add_assign(sacks)
        }
    }
}
