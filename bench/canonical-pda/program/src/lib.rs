//! Compare a canonical runtime PDA search with a macro-expanded constant.
#![cfg_attr(target_os = "solana", no_std)]

use hopper::prelude::Address;
#[cfg(not(feature = "alias-checks"))]
use hopper::prelude::{AccountView, Context, ProgramError, ProgramResult};

hopper::declare_id!("EmBeyHT9d63GbViY9LrrzxNgm4B5zUQhncmcxkQLJUbE");
pub const CONFIG: (Address, u8) = hopper::canonical_pda!(
    "EmBeyHT9d63GbViY9LrrzxNgm4B5zUQhncmcxkQLJUbE",
    [b"config", b"v1"]
);

#[derive(hopper::Accounts)]
pub struct Inferred<'info> {
    #[account(seeds = [b"config", b"v1"], bump)]
    pub config: hopper::prelude::UncheckedAccount<'info>,
}

#[derive(hopper::Accounts)]
pub struct FixedInferred<'info> {
    #[account(seeds = [b"config", b"v1"], bump, seeds::program = const { ID })]
    pub config: hopper::prelude::UncheckedAccount<'info>,
}

mod config;
use config::Config;

#[derive(hopper::Accounts)]
pub struct TypedFixedInferred<'info> {
    #[account(seeds = [b"config", b"v1"], bump, seeds::program = const { ID })]
    pub config: hopper::prelude::Account<'info, Config>,
}

#[derive(hopper::Accounts)]
pub struct TypedInferred<'info> {
    #[account(seeds = [b"config", b"v1"], bump)]
    pub config: hopper::prelude::Account<'info, Config>,
}

#[derive(hopper::Accounts)]
pub struct CompositeInferred<'info> {
    #[composite]
    pub inner: TypedInferred<'info>,
}

#[derive(hopper::Accounts)]
pub struct TypedStored<'info> {
    #[account(seeds = [b"config", b"v1"], bump = stored)]
    pub config: hopper::prelude::Account<'info, Config>,
}

#[derive(hopper::Accounts)]
pub struct Initialize<'info> {
    #[account(init, payer = payer, space = Config::LEN, seeds = [b"config", b"v1"], bump)]
    pub config: hopper::prelude::InitAccount<'info, Config>,
    #[account(mut)]
    pub payer: hopper::prelude::Signer<'info>,
    pub system_program: hopper::prelude::Program<'info, hopper::prelude::System>,
}

fn config_seeds() -> [&'static [u8]; 2] {
    [b"config", b"v1"]
}

#[derive(hopper::Accounts)]
pub struct TypedSeeds<'info> {
    #[account(seeds_fn = config_seeds())]
    pub config: hopper::prelude::Account<'info, Config>,
}

#[hopper::state(seeds = [b"provenance", authority: Address])]
pub struct Provenance {
    pub count: u64,
}

#[derive(hopper::Accounts)]
pub struct InitializeProvenance<'info> {
    #[account(mut)]
    pub authority: hopper::prelude::Signer<'info>,
    #[account(init, payer = authority, seeds = [b"provenance", authority], bump)]
    pub record: hopper::prelude::InitAccount<'info, Provenance>,
    pub system_program: hopper::prelude::Program<'info, hopper::prelude::System>,
}

#[derive(hopper::Accounts)]
pub struct OptionalProvenance<'info> {
    pub authority: hopper::prelude::Signer<'info>,
    #[account(seeds = [b"provenance", authority], seeds::stored)]
    pub record: Option<hopper::prelude::Account<'info, Provenance>>,
}

#[derive(hopper::Accounts)]
pub struct OptionalHashedProvenance<'info> {
    pub authority: hopper::prelude::Signer<'info>,
    // The explicit program is the executing program in this fixture.
    // Supplying it forces the stored-bump hash path for comparison.
    #[account(seeds = [b"provenance", authority], bump = stored, seeds::program = ID)]
    pub record: Option<hopper::prelude::Account<'info, Provenance>>,
}

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
    hopper::program_entrypoint!(super::process_instruction, 3);
}

#[cfg(all(
    feature = "alias-checks",
    not(feature = "composite-alias-checks"),
    not(feature = "layout-alias-checks")
))]
mod aliases;
#[cfg(all(
    feature = "alias-checks",
    not(feature = "composite-alias-checks"),
    not(feature = "layout-alias-checks")
))]
pub use aliases::process_instruction;

#[cfg(feature = "composite-alias-checks")]
mod composite_aliases;
#[cfg(feature = "composite-alias-checks")]
pub use composite_aliases::process_instruction;

#[cfg(feature = "layout-alias-checks")]
mod layout_aliases;
#[cfg(feature = "layout-alias-checks")]
mod ledger;
#[cfg(feature = "layout-alias-checks")]
pub use layout_aliases::process_instruction;

#[cfg(all(not(feature = "single-pda-size"), not(feature = "alias-checks")))]
pub fn process_instruction<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    data: &'info [u8],
) -> ProgramResult {
    if *program_id != ID {
        return Err(ProgramError::IncorrectProgramId);
    }
    let &[mode, supplied_bump] = data else {
        return Err(ProgramError::InvalidInstructionData);
    };
    if mode == 8 {
        let mut context = Context::new(program_id, accounts, data);
        let bound = Initialize::bind(&mut context)?;
        let validated_bump = bound.bumps().config;
        if supplied_bump != validated_bump {
            return Err(ProgramError::InvalidSeeds);
        }
        // Initialization must persist the validated result, not an independent
        // instruction-data byte or a second bump expression.
        bound.accounts.config.get_mut_after_init()?.value = validated_bump;
        return Ok(());
    }
    if mode == 13 {
        let mut context = Context::new(program_id, accounts, data);
        let bound = InitializeProvenance::bind(&mut context)?;
        if supplied_bump != bound.bumps().record {
            return Err(ProgramError::InvalidSeeds);
        }
        return Ok(());
    }
    if mode == 14 || mode == 15 {
        let mut context = Context::new(program_id, accounts, data);
        let validated_bump = if mode == 14 {
            OptionalProvenance::bind(&mut context)?.bumps().record
        } else {
            OptionalHashedProvenance::bind(&mut context)?.bumps().record
        };
        // Seeded layouts forbid bump zero at creation, so zero in the
        // fixture's instruction data represents an absent optional.
        if validated_bump == (supplied_bump != 0).then_some(supplied_bump) {
            return Ok(());
        }
        return Err(ProgramError::InvalidSeeds);
    }
    let account = accounts.first().ok_or(ProgramError::NotEnoughAccountKeys)?;
    let canonical_bump = match mode {
        0 => hopper::pda::find_canonical_bump_checked(
            &[b"config", b"v1"],
            program_id,
            account.address(),
        )?,
        1 => {
            if *account.address() != CONFIG.0 {
                return Err(ProgramError::InvalidSeeds);
            }
            CONFIG.1
        }
        2 | 3 => {
            let mut context = Context::new(program_id, accounts, data);
            // Mode 3 explicitly repeats validation as a comparison. Mode 2
            // exercises the generated bind and its retained validated bump.
            if mode == 3 {
                Inferred::validate(&context)?;
            }
            let bound = Inferred::bind(&mut context)?;
            bound.bumps().config
        }
        4 => {
            let context = Context::new(program_id, accounts, data);
            Inferred::validate_config::<0>(&context)?;
            CONFIG.1
        }
        5 => {
            let mut context = Context::new(program_id, accounts, data);
            TypedInferred::bind(&mut context)?.bumps().config
        }
        6 => {
            let mut context = Context::new(program_id, accounts, data);
            TypedSeeds::bind(&mut context)?.bumps().config
        }
        7 => {
            let mut context = Context::new(program_id, accounts, data);
            TypedStored::bind(&mut context)?.bumps().config
        }
        9 => {
            let mut context = Context::new(program_id, accounts, data);
            FixedInferred::bind(&mut context)?.bumps().config
        }
        10 => {
            let mut context = Context::new(program_id, accounts, data);
            TypedFixedInferred::bind(&mut context)?.bumps().config
        }
        11 => {
            let context = Context::new(program_id, accounts, data);
            // The repeated-work side of the comparison with mode 12:
            // validate the inner context, then derive the nested bump
            // again. Neither path writes account data or changes the
            // accepted address.
            CompositeInferred::validate(&context)?;
            TypedInferred::__hopper_gather_bumps_at::<0>(&context)?.config
        }
        12 => {
            let mut context = Context::new(program_id, accounts, data);
            CompositeInferred::bind(&mut context)?.bumps().inner.config
        }
        _ => return Err(ProgramError::InvalidInstructionData),
    };
    if supplied_bump != canonical_bump {
        return Err(ProgramError::InvalidSeeds);
    }
    Ok(())
}

// The two isolated builds differ only in the generated PDA binder. Keep
// instruction decoding, account type, owner/layout validation and refusal
// semantics identical so the ELF size includes the actual cost of each path.
#[cfg(all(feature = "single-pda-size", not(feature = "alias-checks")))]
pub fn process_instruction<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    data: &'info [u8],
) -> ProgramResult {
    if *program_id != ID {
        return Err(ProgramError::IncorrectProgramId);
    }
    let &[5, supplied_bump] = data else {
        return Err(ProgramError::InvalidInstructionData);
    };
    let mut context = Context::new(program_id, accounts, data);
    #[cfg(feature = "fixed-pda-size")]
    let validated_bump = TypedFixedInferred::bind(&mut context)?.bumps().config;
    #[cfg(not(feature = "fixed-pda-size"))]
    let validated_bump = TypedInferred::bind(&mut context)?.bumps().config;
    if supplied_bump != validated_bump {
        return Err(ProgramError::InvalidSeeds);
    }
    Ok(())
}
