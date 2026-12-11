#![cfg_attr(target_os = "solana", no_std)]

use hopper::hopper_runtime::instruction::{Seed, Signer as PdaSigner};
use hopper::prelude::*;
use hopper::token::{SetAuthority, SplMint, SplTokenAccount, TokenAuthorityType};

hopper::nostd_runtime!();
hopper::declare_program!(original, "idl/original.json", decode_checked { * });
use original::accounts::FaucetConfig;

const RENT: Address = hopper::address!("SysvarRent111111111111111111111111111111111");

#[derive(Accounts)]
pub struct Initialize<'info> {
    #[account(mut)]
    pub config: UncheckedAccount<'info>,
    #[account(mut)]
    pub admin: Signer<'info>,
    #[account(mut)]
    pub mint: ExternalAccount<'info, SplMint>,
    #[account(address = RENT)]
    pub rent: UncheckedAccount<'info>,
    pub system: Program<'info, System>,
    pub token: Program<'info, TokenId>,
}

#[derive(Accounts)]
pub struct Issue<'info> {
    pub config: UncheckedAccount<'info>,
    #[account(mut)]
    pub mint: ExternalAccount<'info, SplMint>,
    #[account(mut)]
    pub recipient: ExternalAccount<'info, SplTokenAccount>,
    pub authority: UncheckedAccount<'info>,
    pub token: Program<'info, TokenId>,
}

#[derive(Accounts)]
pub struct Release<'info> {
    pub config: UncheckedAccount<'info>,
    #[account(mut)]
    pub admin: Signer<'info>,
    #[account(mut)]
    pub mint: ExternalAccount<'info, SplMint>,
    pub authority: UncheckedAccount<'info>,
    pub token: Program<'info, TokenId>,
}

fn config_address(mint: &Address, program: &Address, supplied: &Address) -> Result<u8> {
    let (address, bump) = pda::find_program_address(&[b"faucet_config", mint.as_ref()], program);
    if &address != supplied {
        return Err(ProgramError::Custom(2006));
    }
    Ok(bump)
}

fn read_config(account: &AccountView<'_>, program: &Address) -> Result<(Address, Address, u8)> {
    account.check_owned_by(program)?;
    let bytes = account.try_borrow()?;
    let config = FaucetConfig::from_bytes(&bytes)?;
    Ok((config.admin, config.mint, config.mint_authority_nonce))
}

fn initialized_mint(mint: &ExternalAccount<'_, SplMint>) -> ProgramResult {
    if mint.with_view(|view| Ok(view.is_initialized()))? {
        Ok(())
    } else {
        Err(ProgramError::Custom(3003))
    }
}

#[program(
    discriminators = "idl/original.json",
    require_all_instructions,
    unknown_discriminator_error = 101
)]
mod faucet {
    use super::*;

    fn invalid_arguments(_: ProgramError) -> ProgramError {
        ProgramError::Custom(102)
    }

    #[instruction]
    pub fn initialize(ctx: Ctx<Initialize>) -> ProgramResult {
        let a = &ctx.accounts;
        initialized_mint(&a.mint)?;
        let bump = [config_address(
            a.mint.key(),
            ctx.program_id(),
            a.config.key(),
        )?];
        let seeds = [
            Seed::from(b"faucet_config"),
            Seed::from(a.mint.key().as_array()),
            Seed::from(&bump),
        ];
        let minimum = hopper::hopper_runtime::rent::minimum_balance_live(FaucetConfig::FIXED_LEN)?;
        hopper::system::CreateAccountAllowPrefund {
            to: a.config.as_account(),
            funding: Some((
                a.admin.as_account(),
                minimum.saturating_sub(a.config.lamports()),
            )),
            space: FaucetConfig::FIXED_LEN as u64,
            owner: ctx.program_id(),
        }
        .invoke_signed(&[PdaSigner::from(&seeds)])?;
        let (authority, nonce) = pda::find_program_address(
            &[b"mint_authority", a.mint.key().as_ref()],
            ctx.program_id(),
        );
        SetAuthority {
            account: a.mint.as_account(),
            current_authority: a.admin.as_account(),
            authority_type: TokenAuthorityType::MintTokens,
            new_authority: Some(&authority),
        }
        .invoke()?;
        let mut data = a.config.as_account().try_borrow_mut()?;
        let body = data
            .first_chunk_mut::<105>()
            .ok_or(ProgramError::AccountDataTooSmall)?;
        body[..8].copy_from_slice(&FaucetConfig::DISCRIMINATOR);
        body[8..40].copy_from_slice(a.admin.key().as_ref());
        body[40..72].copy_from_slice(a.mint.key().as_ref());
        body[72..104].copy_from_slice(authority.as_ref());
        body[104] = nonce;
        Ok(())
    }

    #[instruction(parse_tail = original::inputs::MintToUser::parse, decode_error = invalid_arguments)]
    pub fn mint_to_user(ctx: Ctx<Issue>, inputs: original::inputs::MintToUser) -> ProgramResult {
        let a = &ctx.accounts;
        initialized_mint(&a.mint)?;
        if !a.recipient.with_view(|view| Ok(view.is_initialized()))? {
            return Err(ProgramError::Custom(3003));
        }
        let (_, mint, nonce) = read_config(a.config.as_account(), ctx.program_id())?;
        let bump = [nonce];
        let seeds = [
            Seed::from(b"mint_authority"),
            Seed::from(mint.as_array()),
            Seed::from(&bump),
        ];
        // The original program emits legacy SPL Token instruction 7.
        #[allow(deprecated)]
        hopper::token::MintTo {
            mint: a.mint.as_account(),
            account: a.recipient.as_account(),
            mint_authority: a.authority.as_account(),
            amount: inputs.amount,
        }
        .invoke_signed(&[PdaSigner::from(&seeds)])
    }

    #[instruction]
    pub fn transfer_mint_authority(ctx: Ctx<Release>) -> ProgramResult {
        let a = &ctx.accounts;
        initialized_mint(&a.mint)?;
        let (admin, mint, nonce) = read_config(a.config.as_account(), ctx.program_id())?;
        config_address(a.mint.key(), ctx.program_id(), a.config.key())?;
        if a.admin.key() != &admin {
            return Err(ProgramError::Custom(2001));
        }
        let bump = [nonce];
        let seeds = [
            Seed::from(b"mint_authority"),
            Seed::from(mint.as_array()),
            Seed::from(&bump),
        ];
        SetAuthority {
            account: a.mint.as_account(),
            current_authority: a.authority.as_account(),
            authority_type: TokenAuthorityType::MintTokens,
            new_authority: Some(a.admin.key()),
        }
        .invoke_signed(&[PdaSigner::from(&seeds)])
    }
}
