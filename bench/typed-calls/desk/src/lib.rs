//! Compiled fixture: a program whose handlers return values. The client
//! fixture next to it imports this program's manifest and calls it.
#![cfg_attr(target_os = "solana", no_std)]
#![cfg_attr(not(target_os = "solana"), allow(dead_code))]

use hopper::prelude::*;

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

/// What the desk offers for a lot.
#[hopper::pod]
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Terms {
    pub price: WireU64,
    pub lot: WireU32,
    pub open: u8,
    pub reserved: [u8; 3],
}

#[derive(Accounts)]
pub struct Read<'info> {
    pub book: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct Weigh<'info> {
    #[account(mut)]
    pub book: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct Relay<'info> {
    pub other: UncheckedAccount<'info>,
    pub book: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct Tip<'info> {
    pub book: UncheckedAccount<'info>,
    #[account(mut)]
    pub tip: Option<UncheckedAccount<'info>>,
}

#[program]
mod desk {
    use super::*;

    /// Three for one.
    #[instruction(0)]
    pub fn quote(ctx: Ctx<Read>, amount: u64) -> Result<u64, ProgramError> {
        let _ = ctx;
        amount
            .checked_mul(3)
            .ok_or(ProgramError::ArithmeticOverflow)
    }

    #[instruction(1)]
    pub fn is_open(ctx: Ctx<Read>) -> Result<bool, ProgramError> {
        Ok(ctx.accounts.book.lamports() > 0)
    }

    #[instruction(2)]
    pub fn keeper(ctx: Ctx<Read>) -> Result<Address, ProgramError> {
        Ok(*ctx.accounts.book.key())
    }

    #[instruction(3)]
    pub fn terms(ctx: Ctx<Read>, lot: u32) -> Result<Terms, ProgramError> {
        Ok(Terms {
            price: WireU64::new(u64::from(lot) * 7),
            lot: WireU32::new(lot),
            open: u8::from(ctx.accounts.book.lamports() > 0),
            reserved: [0; 3],
        })
    }

    /// Returns nothing.
    #[instruction(4)]
    pub fn touch(ctx: Ctx<Read>) -> ProgramResult {
        let _ = ctx;
        Ok(())
    }

    /// Takes the book writable and reports its lamports.
    #[instruction(5)]
    pub fn weigh(ctx: Ctx<Weigh>) -> Result<u64, ProgramError> {
        Ok(ctx.accounts.book.lamports())
    }

    /// Asks another deployment for a quote and returns nothing itself, so
    /// the return data a caller finds afterwards was set by that deployment.
    #[instruction(6)]
    pub fn relay(ctx: Ctx<Relay>) -> ProgramResult {
        let other = ctx.accounts.other.as_account();
        let book = ctx.accounts.book.as_account();
        let mut data = [0u8; 9];
        data[1..].copy_from_slice(&5u64.to_le_bytes());
        let metas = [hopper::cpi::InstructionAccount::readonly(book.address())];
        hopper::cpi::invoke(
            &hopper::cpi::InstructionView {
                program_id: other.address(),
                accounts: &metas,
                data: &data,
            },
            &[book],
        )
    }

    /// Four bytes.
    #[instruction(7)]
    pub fn level(ctx: Ctx<Read>) -> Result<u32, ProgramError> {
        let _ = ctx;
        Ok(5)
    }

    /// One byte that is neither 0 nor 1.
    #[instruction(8)]
    pub fn flag(ctx: Ctx<Read>) -> Result<u8, ProgramError> {
        let _ = ctx;
        Ok(2)
    }

    /// One when the optional account is there and writable, zero when it is
    /// left out.
    #[instruction(9)]
    pub fn tip(ctx: Ctx<Tip>) -> Result<u64, ProgramError> {
        match &ctx.accounts.tip {
            Some(tip) => {
                if !tip.as_account().is_writable() {
                    return Err(ProgramError::InvalidArgument);
                }
                Ok(1)
            }
            None => Ok(0),
        }
    }
}

hopper::program_manifest! {
    program = desk,
    layouts = [],
}

#[cfg(test)]
mod tests {
    /// The client fixture imports a copy of this program's manifest. The
    /// copy has to be the manifest this source produces.
    #[test]
    fn the_imported_manifest_is_this_programs_manifest() {
        let rendered = std::format!(
            "{}",
            hopper::hopper_schema::codama::ManifestJsonWithIndexes(
                &super::PROGRAM_MANIFEST,
                super::PROGRAM_FIELD_RULES,
                super::PROGRAM_INDEXES,
            )
        );
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../client/interfaces/desk.json");
        if std::env::var_os("HOPPER_WRITE_INTERFACES").is_some() {
            std::fs::write(&path, &rendered).unwrap();
        }
        let imported = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            imported.replace("\r\n", "\n"),
            rendered,
            "run this test with HOPPER_WRITE_INTERFACES=1 to refresh the copy"
        );
    }
}
