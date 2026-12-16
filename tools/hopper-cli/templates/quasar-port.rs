//! Bounded dynamic-tail port scaffold: fixed vault + dynamic multisig tail.
//!
//! The vault shows the form for an account of fixed size, which stores no
//! header. The multisig grows, so it keeps the header that says how.

#![cfg_attr(target_os = "solana", no_std)]
#![allow(dead_code)]

use hopper::prelude::*;
use hopper::systems::{init_header, HopperHeader};

#[cfg(target_os = "solana")]
mod __hopper_sbf {
    hopper::no_allocator!();

    hopper::nostd_panic_handler!();
}

/// A fixed account in its smallest form. The original leads a vault with
/// a discriminator byte. This one has no header: the authority it is
/// derived from is part of the account, the bump is kept so the vault can
/// sign, and one tag byte closes it. 42 bytes in all.
#[account(tag0, keep_bump, seeds = [b"vault", authority: Address])]
pub struct Vault {
    #[role(balance)]
    pub balance: u64,
}

#[hopper::account(discriminator = 7, version = 1)]
pub struct Multisig<'a> {
    #[role(threshold)]
    pub threshold: u64,
    pub label: String<'a, 32>,
    pub signers: Vec<'a, Address, 10>,
}

#[derive(Accounts)]
pub struct RenameMultisig<'info> {
    #[account(mut)]
    pub multisig: Account<'info, Multisig>,
    /// CHECK: The handler counts this signature toward the stored member threshold.
    pub authority: Signer<'info>,
}

#[derive(Accounts)]
pub struct AddSigner<'info> {
    #[account(mut)]
    pub multisig: Account<'info, Multisig>,
    /// CHECK: The handler counts this signature toward the stored member threshold.
    pub authority: Signer<'info>,
}

use hopper::hopper_runtime::remaining::RemainingSigners;

fn authorize(
    multisig: &Account<'_, Multisig>,
    authority: &Address,
    others: RemainingSigners<'_, 9>,
) -> ProgramResult {
    let data = multisig.as_account().try_borrow()?;
    if members_approve(&data, |member| {
        member == authority || others.iter().any(|signer| signer.key() == member)
    })? {
        Ok(())
    } else {
        Err(ProgramError::MissingRequiredSignature)
    }
}

impl<'info> RenameMultisig<'info> {
    pub fn rename(&self, label: &str, others: RemainingSigners<'_, 9>) -> ProgramResult {
        authorize(&self.multisig, self.authority.key(), others)?;
        self.multisig.set_label(label)
    }
}

impl<'info> AddSigner<'info> {
    pub fn add_signer(&self, signer: Address, others: RemainingSigners<'_, 9>) -> ProgramResult {
        authorize(&self.multisig, self.authority.key(), others)?;
        self.multisig.push_unique_signer(signer).map(|_| ())
    }
}

#[program]
mod quasar_port {
    use super::*;

    #[instruction(0)]
    #[remaining_accounts(max = 9)]
    pub fn rename(ctx: Ctx<RenameMultisig>, label: HopperString<32>) -> ProgramResult {
        let others = ctx.remaining_accounts().signers::<9>()?;
        ctx.accounts.rename(label.as_str()?, others)
    }

    #[instruction(1)]
    #[remaining_accounts(max = 9)]
    pub fn add_signer(ctx: Ctx<AddSigner>, signer: Address) -> ProgramResult {
        let others = ctx.remaining_accounts().signers::<9>()?;
        ctx.accounts.add_signer(signer, others)
    }
}

pub fn initialize_multisig_data(
    data: &mut [u8],
    threshold: u64,
    label: &str,
    signers: &[Address],
) -> ProgramResult {
    if data.len() < Multisig::ALLOC_SPACE {
        return Err(ProgramError::AccountDataTooSmall);
    }
    if threshold == 0 || threshold > signers.len() as u64 {
        return Err(ProgramError::InvalidInstructionData);
    }
    let tail = MultisigTail {
        label: HopperString::from_str(label)?,
        signers: HopperVec::from_slice(signers)?,
    };
    require_unique_members(signers)?;

    init_header::<Multisig>(data)?;
    let body = Multisig::overlay_mut(&mut data[HopperHeader::SIZE..Multisig::TAIL_PREFIX_OFFSET])?;
    *body = Multisig::new(threshold);

    Multisig::tail_write(data, &tail)?;
    Ok(())
}

pub fn threshold_met(data: &[u8], approvals: &[Address]) -> Result<bool, ProgramError> {
    members_approve(data, |member| approvals.contains(member))
}

fn require_unique_members(members: &[Address]) -> ProgramResult {
    for (index, member) in members.iter().enumerate() {
        if members[..index].contains(member) {
            return Err(ProgramError::InvalidAccountData);
        }
    }
    Ok(())
}

fn members_approve(data: &[u8], signed: impl Fn(&Address) -> bool) -> Result<bool, ProgramError> {
    if data.len() < Multisig::TAIL_PREFIX_OFFSET {
        return Err(ProgramError::AccountDataTooSmall);
    }
    let body = Multisig::overlay(&data[HopperHeader::SIZE..Multisig::TAIL_PREFIX_OFFSET])?;
    let needed = body.threshold();
    if needed == 0 {
        return Ok(false);
    }

    let signers = Multisig::signers(data)?;
    require_unique_members(signers)?;
    let mut approved = 0u64;
    for signer in signers {
        if signed(signer) {
            approved += 1;
            if approved >= needed {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

pub fn rename_multisig_data(data: &mut [u8], label: &str) -> ProgramResult {
    Multisig::set_label(data, label)
}

pub fn add_signer_data(data: &mut [u8], signer: Address) -> ProgramResult {
    Multisig::push_unique_signer(data, signer).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_distinct_members_meet_the_stored_threshold() {
        let a = Address::new([1; 32]);
        let b = Address::new([2; 32]);
        let mut data = vec![0; Multisig::ALLOC_SPACE];
        initialize_multisig_data(&mut data, 2, "team", &[a, b]).unwrap();
        assert!(!threshold_met(&data, &[a, a]).unwrap());
        assert!(threshold_met(&data, &[b, a]).unwrap());
    }

    #[test]
    fn a_duplicate_member_list_leaves_the_destination_untouched() {
        let a = Address::new([1; 32]);
        let mut data = vec![0; Multisig::ALLOC_SPACE];
        let before = data.clone();
        assert!(initialize_multisig_data(&mut data, 2, "team", &[a, a]).is_err());
        assert_eq!(data, before);
    }
}
