#![cfg_attr(target_os = "solana", no_std)]
use hopper::prelude::*;

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

hopper::declare_program!(allowances, "interfaces/allowance.json", facts { OBSERVED });
hopper::declare_program!(releases, "interfaces/publication.json", facts { JOINT });

#[derive(Accounts)]
pub struct Check<'info> {
    pub instructions: UncheckedAccount<'info>,
}

#[program(max_accounts = 1, sealed)]
pub mod guards {
    use super::*;

    #[instruction(0)]
    pub fn require_allowance(
        ctx: Ctx<Check>,
        observed_at: u16,
        receipt: Address,
        minimum: u64,
    ) -> ProgramResult {
        allowances::facts::OBSERVED.with_chain(
            ctx.accounts.instructions.as_account(),
            observed_at,
            |observed| {
                let actual = observed
                    .issuer
                    .account(allowances::role::observe::receipt)?
                    .ok_or(ProgramError::NotEnoughAccountKeys)?;
                if actual.address() != receipt || observed.parent.body.permitted.get() < minimum {
                    return Err(ProgramError::InvalidArgument);
                }
                Ok(())
            },
        )
    }

    #[instruction(1)]
    pub fn require_release(
        ctx: Ctx<Check>,
        published_at: u16,
        entry: Address,
        digest: [u8; 64],
    ) -> ProgramResult {
        releases::facts::JOINT.with_chain(
            ctx.accounts.instructions.as_account(),
            published_at,
            |publication| {
                let actual = publication
                    .issuer
                    .account(releases::role::publish_joint::entry)?
                    .ok_or(ProgramError::NotEnoughAccountKeys)?;
                if actual.address() != entry || publication.parent.origin.body.digest != digest {
                    return Err(ProgramError::InvalidArgument);
                }
                Ok(())
            },
        )
    }
}

hopper::program_manifest! { program = guards, layouts = [] }
