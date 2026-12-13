//! Observer's implementation for the three-operation Drift faucet rehearsal.
#![no_std]

use pinocchio::cpi::{Seed, Signer};
use pinocchio::{error::ProgramError, AccountView, Address, ProgramResult};
use pinocchio_system::instructions::CreateAccountAllowPrefund;
use pinocchio_token::instructions::{AuthorityType, MintTo, SetAuthority};
use pinocchio_token::state::{Account as TokenAccount, Mint};

pinocchio::program_entrypoint!(process);
pinocchio::no_allocator!();
pinocchio::nostd_panic_handler!();

const INITIALIZE: [u8; 8] = [0xaf, 0xaf, 0x6d, 0x1f, 0x0d, 0x98, 0x9b, 0xed];
const MINT: [u8; 8] = [0x4b, 0xc2, 0x2c, 0x4d, 0x0a, 0x41, 0xe8, 0x55];
const TRANSFER: [u8; 8] = [0x57, 0xed, 0xbb, 0x54, 0xa8, 0xaf, 0xf1, 0x4b];
const CONFIG: [u8; 8] = [0xd8, 0x1f, 0x31, 0x9a, 0x6a, 0x7d, 0x8f, 0x8e];
const CONFIG_SPACE: usize = 105;

fn writable(account: &AccountView) -> ProgramResult {
    if !account.is_writable() {
        return Err(ProgramError::Custom(2000));
    }
    Ok(())
}

fn signer(account: &AccountView) -> ProgramResult {
    if !account.is_signer() {
        return Err(ProgramError::Custom(3010));
    }
    Ok(())
}

fn program(account: &AccountView, id: &Address) -> ProgramResult {
    if account.address() != id {
        return Err(ProgramError::Custom(3008));
    }
    if !account.executable() {
        return Err(ProgramError::Custom(3009));
    }
    Ok(())
}

fn config_bump(id: &Address, config: &AccountView, mint: &AccountView) -> Result<u8, ProgramError> {
    let (key, bump) =
        Address::find_program_address(&[b"faucet_config", mint.address().as_ref()], id);
    if &key != config.address() {
        return Err(ProgramError::Custom(2006));
    }
    Ok(bump)
}

fn checked_mint(mint: &AccountView) -> ProgramResult {
    if !Mint::from_account_view(mint)?.is_initialized() {
        return Err(ProgramError::Custom(3003));
    }
    writable(mint)
}

struct Faucet {
    admin: Address,
    mint: Address,
    bump: [u8; 1],
}

impl Faucet {
    fn read(id: &Address, config: &AccountView) -> Result<Self, ProgramError> {
        if !config.owned_by(id) {
            return Err(ProgramError::Custom(3007));
        }
        let bytes = config.try_borrow()?;
        let fields = bytes
            .get(..CONFIG_SPACE)
            .ok_or(ProgramError::Custom(3003))?;
        if fields[..8] != CONFIG {
            return Err(ProgramError::Custom(3002));
        }
        Ok(Self {
            admin: Address::new_from_array(fields[8..40].try_into().unwrap()),
            mint: Address::new_from_array(fields[40..72].try_into().unwrap()),
            bump: [fields[104]],
        })
    }

    fn seeds(&self) -> [Seed<'_>; 3] {
        [
            Seed::from(b"mint_authority"),
            Seed::from(self.mint.as_array()),
            Seed::from(&self.bump),
        ]
    }
}

fn initialize(id: &Address, accounts: &mut [AccountView]) -> ProgramResult {
    let [config, admin, mint, rent, system, token, ..] = accounts else {
        return Err(ProgramError::Custom(3005));
    };
    signer(admin)?;
    writable(admin)?;
    writable(config)?;
    checked_mint(mint)?;
    program(system, &pinocchio_system::ID)?;
    program(token, &pinocchio_token::ID)?;
    let bump = [config_bump(id, config, mint)?];
    let seeds = [
        Seed::from(b"faucet_config"),
        Seed::from(mint.address().as_array()),
        Seed::from(&bump),
    ];
    CreateAccountAllowPrefund::with_minimum_balance(
        admin,
        config,
        CONFIG_SPACE as u64,
        id,
        Some(rent),
    )?
    .invoke_signed(&[Signer::from(&seeds)])?;
    let (authority, nonce) =
        Address::find_program_address(&[b"mint_authority", mint.address().as_ref()], id);
    SetAuthority::new(mint, admin, AuthorityType::MintTokens, Some(&authority)).invoke()?;
    let mut data = config.try_borrow_mut()?;
    data[..8].copy_from_slice(&CONFIG);
    data[8..40].copy_from_slice(admin.address().as_ref());
    data[40..72].copy_from_slice(mint.address().as_ref());
    data[72..104].copy_from_slice(authority.as_ref());
    data[104] = nonce;
    Ok(())
}

fn mint_to_user(id: &Address, accounts: &[AccountView], amount: u64) -> ProgramResult {
    let [config, mint, recipient, authority, token, ..] = accounts else {
        return Err(ProgramError::Custom(3005));
    };
    let faucet = Faucet::read(id, config)?;
    checked_mint(mint)?;
    if !TokenAccount::from_account_view(recipient)?.is_initialized() {
        return Err(ProgramError::Custom(3003));
    }
    writable(recipient)?;
    program(token, &pinocchio_token::ID)?;
    MintTo::new(mint, recipient, authority, amount).invoke_signed(&[Signer::from(&faucet.seeds())])
}

fn transfer_authority(id: &Address, accounts: &[AccountView]) -> ProgramResult {
    let [config, admin, mint, authority, token, ..] = accounts else {
        return Err(ProgramError::Custom(3005));
    };
    let faucet = Faucet::read(id, config)?;
    signer(admin)?;
    writable(admin)?;
    checked_mint(mint)?;
    program(token, &pinocchio_token::ID)?;
    config_bump(id, config, mint)?;
    if admin.address() != &faucet.admin {
        return Err(ProgramError::Custom(2001));
    }
    SetAuthority::new(
        mint,
        authority,
        AuthorityType::MintTokens,
        Some(admin.address()),
    )
    .invoke_signed(&[Signer::from(&faucet.seeds())])
}

fn process(id: &Address, accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    let (tag, args) = data.split_at_checked(8).ok_or(ProgramError::Custom(101))?;
    match tag.try_into().unwrap() {
        INITIALIZE => initialize(id, accounts),
        MINT => {
            let amount = args.first_chunk().ok_or(ProgramError::Custom(102))?;
            mint_to_user(id, accounts, u64::from_le_bytes(*amount))
        }
        TRANSFER => transfer_authority(id, accounts),
        _ => Err(ProgramError::Custom(101)),
    }
}
