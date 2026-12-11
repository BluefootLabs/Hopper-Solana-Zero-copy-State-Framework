//! A signed intent under an Ed25519 key. The proof is not copied anywhere:
//! the message and the signature are borrowed from the transaction's own
//! Ed25519 instruction, which the runtime has already verified.
#![cfg_attr(target_os = "solana", no_std)]

/// What the program expects of its authority policy.
pub const SUITE: u16 = 2;
/// The one scheme the policy may name.
pub const ED25519: u16 = 2;
/// The application instance every intent is signed for.
pub const DEPLOYMENT: [u8; 32] = [0x5a; 32];

#[cfg(target_os = "solana")]
mod onchain {
    use super::{DEPLOYMENT, ED25519, SUITE};
    use hopper::cpi::{CpiPlan, CpiRole, Seed, Signer};
    use hopper::crypto::intent::{authority::AuthorityAccount, IntentProof, IntentWindow};
    use hopper::crypto::with_ed25519_precompile_payload;
    use hopper::prelude::{AccountView, Address, ProgramError, ProgramResult};
    use hopper::system::SYSTEM_PROGRAM_ID;

    hopper::program_entrypoint!(process_instruction, 5);
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();

    // The System transfer the intent authorizes: funds to the recipient.
    const PLAN: CpiPlan<2> =
        CpiPlan::new([CpiRole::new(1, true, true), CpiRole::new(2, true, false)]);

    fn word(bytes: &[u8]) -> Result<u64, ProgramError> {
        let bytes: [u8; 8] = bytes
            .try_into()
            .map_err(|_| ProgramError::InvalidInstructionData)?;
        Ok(u64::from_le_bytes(bytes))
    }

    fn process_instruction<'info>(
        program_id: &Address,
        accounts: &'info [AccountView<'info>],
        data: &[u8],
    ) -> ProgramResult {
        #[cfg(feature = "cluster-init")]
        if data == b"init" {
            let [authority] = accounts else {
                return Err(ProgramError::NotEnoughAccountKeys);
            };
            authority.check_signer()?;
            // The new account signs for its own Ed25519 key. Every other
            // byte selects the same one-key policy as the transfer path.
            let mut policy = [0u8; 60];
            policy[..8].copy_from_slice(b"HOPPOL01");
            policy[8..10].copy_from_slice(&SUITE.to_le_bytes());
            policy[10] = 1;
            policy[12..14].copy_from_slice(&ED25519.to_le_bytes());
            policy[16] = 64;
            policy[20] = 64;
            policy[24] = 32;
            policy[28..].copy_from_slice(authority.address().as_array());
            return AuthorityAccount::initialize(
                authority,
                authority.address(),
                program_id,
                1,
                hopper::crypto::intent::authority::AuthorityPolicy::parse(&policy)?,
            );
        }
        let [authority, _, _, system, instructions] = accounts else {
            return Err(ProgramError::NotEnoughAccountKeys);
        };
        // First slot, last slot, lamports, the funds bump and the index of
        // the Ed25519 instruction.
        let data: &[u8; 26] = data
            .try_into()
            .map_err(|_| ProgramError::InvalidInstructionData)?;
        if system.address() != &SYSTEM_PROGRAM_ID {
            return Err(ProgramError::IncorrectProgramId);
        }

        // Any authority this program owns will do, because the funds are
        // derived from the authority's address: the runtime refuses the
        // transfer's signer seeds for any other pair.
        let authority_address = *authority.address();
        let mut held = AuthorityAccount::load(authority, &authority_address, program_id)?;
        let policy = held.policy()?;
        if policy.suite() != SUITE || policy.signature_count() != 1 {
            return Err(ProgramError::InvalidAccountData);
        }
        policy.for_each_requirement(|requirement| {
            if requirement.scheme != ED25519
                || requirement.public_key.len() != 32
                || requirement.min_signature_len != 64
                || requirement.max_signature_len != 64
            {
                return Err(ProgramError::InvalidAccountData);
            }
            Ok(())
        })?;

        let (_, nonce) = held.epoch_and_nonce()?;
        let window = IntentWindow {
            nonce,
            valid_from_slot: word(&data[..8])?,
            valid_until_slot: word(&data[8..16])?,
        };
        let mut transfer = [0u8; 12];
        transfer[..4].copy_from_slice(&2u32.to_le_bytes());
        transfer[4..].copy_from_slice(&data[16..24]);
        let bump = [data[24]];
        let seeds = [
            Seed::from(b"funds"),
            Seed::from(authority_address.as_array()),
            Seed::from(&bump),
        ];
        let signers = [Signer::from(&seeds)];

        with_ed25519_precompile_payload(instructions, u16::from(data[25]), 0, |signed| {
            let signatures = [signed.signature];
            let proof = IntentProof {
                message: signed.message,
                signatures: &signatures,
            };
            PLAN.with_bound(&SYSTEM_PROGRAM_ID, accounts, |call| {
                call.invoke_authorized_account(
                    &transfer,
                    &signers,
                    &mut held,
                    &DEPLOYMENT,
                    window,
                    &proof,
                    |scheme, key, message, signature| {
                        if scheme == ED25519 && signed.matches(key, message, signature) {
                            Ok(())
                        } else {
                            Err(ProgramError::MissingRequiredSignature)
                        }
                    },
                )
            })
        })
    }
}
