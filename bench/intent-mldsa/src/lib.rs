//! Isolated ML-DSA-44 authorization and prepared-CPI fixture.
#![cfg_attr(target_os = "solana", no_std)]

use hopper::prelude::{ProgramError, ProgramResult};
use solana_ml_dsa::ml_dsa_44::{Signature, VerifyingKey};

pub const PUBLIC_KEY_LEN: usize = 1312;
pub const SIGNATURE_LEN: usize = 2420;

/// Verify raw FIPS 204 ML-DSA-44 with the standard empty context.
/// The key and signature are borrowed directly from their wire regions.
pub fn verify_mldsa44(key: &[u8], message: &[u8], signature: &[u8]) -> ProgramResult {
    if key.len() != PUBLIC_KEY_LEN || signature.len() != SIGNATURE_LEN {
        return Err(ProgramError::InvalidInstructionData);
    }
    let key = VerifyingKey::<false>::ref_from_bytes(key)
        .map_err(|_| ProgramError::InvalidAccountData)?;
    let signature = Signature::ref_from_bytes(signature)
        .map_err(|_| ProgramError::InvalidInstructionData)?;
    key.verify(message, signature)
        .map_err(|_| ProgramError::MissingRequiredSignature)
}

#[cfg(target_os = "solana")]
mod onchain {
    use super::*;
    use hopper::cpi::{CpiPlan, CpiRole, Seed, Signer};
    use hopper::crypto::intent::{
        authority::AuthorityAccount, decode_intent_proof, IntentWindow,
    };
    use hopper::prelude::{AccountView, Address};
    use hopper::system::SYSTEM_PROGRAM_ID;

    hopper::program_entrypoint!(process_instruction, 5);
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();

    const DEPLOYMENT: [u8; 32] = [0x5a; 32];
    const SUITE: u16 = 1;
    const SCHEME: u16 = 1;
    const PLAN: CpiPlan<2> = CpiPlan::new([
        CpiRole::new(2, true, true),
        CpiRole::new(3, true, false),
    ]);

    fn process_instruction<'info>(
        program_id: &Address,
        accounts: &'info [AccountView<'info>],
        data: &[u8],
    ) -> ProgramResult {
        let [authority, proof_account, funds, _, system] = accounts else {
            return Err(ProgramError::NotEnoughAccountKeys);
        };
        let data: &[u8; 32] = data.try_into().map_err(|_| ProgramError::InvalidInstructionData)?;
        if system.address() != &SYSTEM_PROGRAM_ID {
            return Err(ProgramError::IncorrectProgramId);
        }
        if proof_account.is_writable() {
            return Err(ProgramError::InvalidArgument);
        }

        let (authority_address, _) = Address::find_program_address(&[b"authority"], program_id);
        let (funds_address, bump) = Address::find_program_address(&[b"funds"], program_id);
        if funds.address() != &funds_address || funds.data_len() != 0 {
            return Err(ProgramError::InvalidAccountData);
        }
        funds.check_owned_by(&SYSTEM_PROGRAM_ID)?;

        let mut authority = AuthorityAccount::load(authority, &authority_address, program_id)?;
        let policy = authority.policy()?;
        if policy.suite() != SUITE || policy.signature_count() != 1 {
            return Err(ProgramError::InvalidAccountData);
        }
        policy.for_each_requirement(|requirement| {
            if requirement.scheme != SCHEME
                || requirement.public_key.len() != PUBLIC_KEY_LEN
                || requirement.min_signature_len != SIGNATURE_LEN as u32
                || requirement.max_signature_len != SIGNATURE_LEN as u32
            {
                return Err(ProgramError::InvalidAccountData);
            }
            Ok(())
        })?;

        let bytes = proof_account.try_borrow()?;
        let mut scratch = [&[][..]; 1];
        let proof = decode_intent_proof(&bytes, 1, &mut scratch)?;
        let window = IntentWindow {
            nonce: u64::from_le_bytes(data[..8].try_into().map_err(|_| ProgramError::InvalidInstructionData)?),
            valid_from_slot: u64::from_le_bytes(data[8..16].try_into().map_err(|_| ProgramError::InvalidInstructionData)?),
            valid_until_slot: u64::from_le_bytes(data[16..24].try_into().map_err(|_| ProgramError::InvalidInstructionData)?),
        };
        let mut transfer = [0u8; 12];
        transfer[..4].copy_from_slice(&2u32.to_le_bytes());
        transfer[4..].copy_from_slice(&data[24..]);
        let bump = [bump];
        let seeds = [Seed::from(b"funds"), Seed::from(&bump)];
        let signers = [Signer::from(&seeds)];

        PLAN.with_bound(&SYSTEM_PROGRAM_ID, accounts, |call| {
            call.invoke_authorized_account(
                &transfer,
                &signers,
                &mut authority,
                &DEPLOYMENT,
                window,
                &proof,
                |scheme, key, message, signature| {
                    if scheme != SCHEME {
                        return Err(ProgramError::InvalidAccountData);
                    }
                    verify_mldsa44(key, message, signature)
                },
            )
        })
    }
}
