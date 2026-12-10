//! Seven weighbridge instructions at their existing address and wire layout.
#![cfg_attr(target_os = "solana", no_std)]

use hopper::prelude::*;

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

#[allow(dead_code)]
#[path = "../../reference/src/fold.rs"]
mod fold;

hopper::declare_program!(
    bridge,
    "../caller/idl/weighbridge.json",
    decode {
        adjust,
        inspect,
        weigh,
        declare
    }
);

const SCALE_BODY: usize =
    bridge::accounts::Scale::FIXED_LEN - bridge::accounts::Scale::DISCRIMINATOR.len();

#[derive(Accounts)]
pub struct Initialize<'info> {
    #[account(mut, owner = bridge::ID)]
    pub scale: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct Scales<'info> {
    pub scale: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct Read<'info> {
    pub lane: UncheckedAccount<'info>,
}

#[program(
    discriminators = "../caller/idl/weighbridge.json",
    split_account_scan = true,
    unknown_discriminator_error = 101
)]
mod replacement {
    use super::*;
    use hopper::hopper_runtime::BorshReader;

    // Anchor's JS client reconstructs the structured error from this log.
    // Keep it on the refusal path so a successful write emits nothing.
    #[cold]
    fn constraint_zero() -> ProgramError {
        hopper::hopper_runtime::log::log(concat!(
            "AnchorError caused by account: scale. Error Code: ConstraintZero. ",
            "Error Number: 2013. Error Message: Expected zero account discriminant."
        ));
        ProgramError::Custom(2013)
    }

    // These are the public errors of the original AccountLoader and its
    // constraints. Unexpected failures, including borrow errors, pass through.
    fn initialize_error(err: ProgramError, accounts: &[AccountView<'_>], _: &[u8]) -> ProgramError {
        let Some(scale) = accounts.first() else {
            return ProgramError::Custom(3005);
        };
        match err {
            ProgramError::Immutable | ProgramError::IncorrectProgramId => {
                // Anchor evaluates zero, owner, mutability, then rent. Only
                // revisit that order when Hopper has already refused binding.
                let data = match scale.try_borrow() {
                    Ok(data) => data,
                    Err(borrow_error) => return borrow_error,
                };
                match data.first_chunk::<{ bridge::accounts::Scale::DISCRIMINATOR.len() }>() {
                    None => ProgramError::Custom(3003),
                    Some(tag) if *tag != [0; bridge::accounts::Scale::DISCRIMINATOR.len()] => {
                        constraint_zero()
                    }
                    _ if !scale.owned_by(&bridge::ID) => ProgramError::Custom(3007),
                    _ => ProgramError::Custom(2000),
                }
            }
            other => other,
        }
    }

    fn scale_read_error(err: ProgramError, scale: &AccountView<'_>) -> ProgramError {
        match err {
            ProgramError::IncorrectProgramId => ProgramError::Custom(3007),
            ProgramError::InvalidAccountData => ProgramError::Custom(3002),
            ProgramError::AccountDataTooSmall => match scale.try_borrow() {
                Err(borrow_error) => borrow_error,
                Ok(data) if data.len() < bridge::accounts::Scale::DISCRIMINATOR.len() => {
                    ProgramError::Custom(3001)
                }
                Ok(data) if !data.starts_with(&bridge::accounts::Scale::DISCRIMINATOR) => {
                    ProgramError::Custom(3002)
                }
                Ok(_) => ProgramError::Custom(3003),
            },
            other => other,
        }
    }

    fn invalid_arguments(_: ProgramError) -> ProgramError {
        ProgramError::Custom(102)
    }

    fn read_error(error: ProgramError, accounts: &[AccountView<'_>], _: &[u8]) -> ProgramError {
        if accounts.is_empty() {
            ProgramError::Custom(3005)
        } else {
            error
        }
    }

    #[instruction(parse_tail = bridge::inputs::Adjust::parse, decode_error = invalid_arguments, bind_error = read_error)]
    pub fn adjust(_ctx: Ctx<Read>, args: bridge::inputs::Adjust<'_>) -> Result<u64, ProgramError> {
        Ok(fold::adjust(
            args.fee,
            args.keeper.map(Address::as_array),
            args.window.map(|w| (w.from.get(), w.hours.get())),
            args.open,
        ))
    }

    #[instruction(parse_tail = bridge::inputs::Inspect::parse, decode_error = invalid_arguments, bind_error = read_error)]
    pub fn inspect(
        _ctx: Ctx<Read>,
        args: bridge::inputs::Inspect<'_>,
    ) -> Result<u64, ProgramError> {
        Ok(fold::inspect(
            args.seals
                .iter()
                .map(|seal| (seal.id.get(), seal.intact.get())),
            args.inspector.as_array(),
            args.passed,
        ))
    }

    fn fold_optional(seen: u64, bytes: Option<&[u8]>) -> u64 {
        match bytes {
            Some(bytes) => fold::fold(seen.wrapping_add(1), bytes),
            None => seen.wrapping_mul(977).wrapping_add(3),
        }
    }

    #[instruction(parse_tail = bridge::inputs::Weigh::parse, decode_error = invalid_arguments, bind_error = read_error)]
    pub fn weigh(_ctx: Ctx<Read>, args: bridge::inputs::Weigh<'_>) -> Result<u64, ProgramError> {
        let seen = fold::fold(11, args.plate.as_bytes());
        let seen = fold::fold(seen, &(args.loads.len() as u64).to_le_bytes());
        let seen = args.loads.iter().fold(seen, |seen, load| {
            fold::fold(seen, hopper::hopper_runtime::bytes_of(load))
        });
        Ok(fold_optional(
            seen,
            args.limit.map(u32::to_le_bytes).as_ref().map(|v| &v[..]),
        ))
    }

    #[instruction(parse_tail = bridge::inputs::Declare::parse, decode_error = invalid_arguments, bind_error = read_error)]
    pub fn declare(
        _ctx: Ctx<Read>,
        args: bridge::inputs::Declare<'_>,
    ) -> Result<u64, ProgramError> {
        let seen = fold::fold(23, args.cargo);
        let seen = fold_optional(seen, args.consignee.map(|key| key.as_ref()));
        let seen = fold_optional(seen, args.note.map(str::as_bytes));
        Ok(match args.hazards {
            None => fold_optional(seen, None),
            Some(codes) => {
                let seen = fold::fold(seen.wrapping_add(1), &(codes.len() as u64).to_le_bytes());
                codes.iter().fold(seen, |seen, code| {
                    fold::fold(seen, hopper::hopper_runtime::bytes_of(code))
                })
            }
        })
    }

    pub struct Admission<'a> {
        town: &'a str,
        km: u32,
        toll: Option<u64>,
        class: fold::Class<'a>,
        fee: u64,
    }

    fn read_admission(body: &[u8]) -> Result<Admission<'_>, ProgramError> {
        let mut reader = BorshReader::new(body);
        let town = reader.str()?;
        let km = reader.u32()?;
        let toll = reader.option()?.then(|| reader.u64()).transpose()?;
        let class = match reader.u8()? {
            0 => fold::Class::Car,
            1 => fold::Class::Truck {
                axles: reader.u8()?,
            },
            2 => fold::Class::Convoy(reader.u16()?, reader.str()?),
            _ => return Err(ProgramError::InvalidInstructionData),
        };
        Ok(Admission {
            town,
            km,
            toll,
            class,
            fee: reader.u64()?,
        })
    }

    #[instruction(parse_tail = read_admission, decode_error = invalid_arguments, bind_error = read_error)]
    pub fn admit(_ctx: Ctx<Read>, args: Admission<'_>) -> Result<u64, ProgramError> {
        Ok(fold::admit(
            args.town, args.km, args.toll, args.class, args.fee,
        ))
    }

    fn read_scale_body(bytes: &[u8]) -> Result<&[u8; SCALE_BODY], ProgramError> {
        bytes
            .first_chunk()
            .ok_or(ProgramError::InvalidInstructionData)
    }

    #[instruction(parse_tail = read_scale_body, bind_error = initialize_error, decode_error = invalid_arguments)]
    pub fn tare(ctx: Ctx<Initialize>, fields: &[u8; SCALE_BODY]) -> ProgramResult {
        // Every field of Scale has the same width and order in Borsh and in
        // the packed account. Anchor accepts trailing instruction bytes.
        let account = ctx.accounts.scale.as_account();
        let mut data = account.try_borrow_mut()?;
        let (tag, rest) = data
            .split_first_chunk_mut::<{ bridge::accounts::Scale::DISCRIMINATOR.len() }>()
            .ok_or(ProgramError::Custom(3003))?;
        if *tag != [0; bridge::accounts::Scale::DISCRIMINATOR.len()] {
            return Err(constraint_zero());
        }
        // Anchor rejects an initialized scale before consulting the Rent sysvar.
        hopper::hopper_runtime::rent::check_rent_exempt(account).map_err(|err| match err {
            ProgramError::AccountNotRentExempt => ProgramError::Custom(2005),
            other => other,
        })?;
        let state = rest
            .first_chunk_mut::<SCALE_BODY>()
            .ok_or(ProgramError::Custom(3003))?;
        *tag = bridge::accounts::Scale::DISCRIMINATOR;
        state.copy_from_slice(fields);
        Ok(())
    }

    #[instruction(bind_error = read_error)]
    pub fn tally(ctx: Ctx<Scales>) -> Result<u64, ProgramError> {
        // The IDL adapter checks owner, extent and discriminator and keeps
        // that same borrow alive while the fields are read.
        let account = ctx.accounts.scale.as_account();
        let scale = bridge::accounts::Scale::load_view(account)
            .map_err(|error| scale_read_error(error, account))?;
        Ok(fold::tally(
            scale.keeper.as_array(),
            scale.gross.get(),
            scale.weighed.get(),
            scale.last_slot.get(),
            &scale.flags,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_manifest_lists_the_implemented_client_selectors() {
        let rows = replacement::__HOPPER_INSTRUCTION_DESCRIPTORS;
        assert_eq!(rows.len(), 7);
        for (name, expected) in [
            ("tare", bridge::TARE_DISCRIMINATOR),
            ("tally", bridge::TALLY_DISCRIMINATOR),
            ("adjust", bridge::ADJUST_DISCRIMINATOR),
            ("inspect", bridge::INSPECT_DISCRIMINATOR),
            ("admit", bridge::ADMIT_DISCRIMINATOR),
            ("weigh", bridge::WEIGH_DISCRIMINATOR),
            ("declare", bridge::DECLARE_DISCRIMINATOR),
        ] {
            let row = rows.iter().find(|row| row.name == name).unwrap();
            assert_eq!(row.discriminator, expected);
        }
    }
}
