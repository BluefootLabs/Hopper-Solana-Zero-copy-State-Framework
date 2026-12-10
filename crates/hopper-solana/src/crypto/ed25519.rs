//! Ed25519 precompile signature verification.
//!
//! On Solana, Ed25519 signature verification happens via the Ed25519
//! precompile program. A transaction includes an Ed25519 instruction with
//! the signature data, and your program reads the Sysvar Instructions to
//! verify the precompile ran with the expected signer and message.
//!
//! Used for gasless relayers, signed price feeds, and off-chain authorization.
//!
//! ## Ed25519 precompile instruction data layout
//!
//! ```text
//! [num_signatures: u8]
//! [padding: u8]
//! For each signature:
//!   [signature_offset: u16 LE]
//!   [signature_instruction_index: u16 LE]
//!   [public_key_offset: u16 LE]
//!   [public_key_instruction_index: u16 LE]
//!   [message_data_offset: u16 LE]
//!   [message_data_size: u16 LE]
//!   [message_instruction_index: u16 LE]
//! ```
//!
//! When all data is in the same instruction (the typical case),
//! all `*_instruction_index` fields equal `0xFFFF`.
//!
//! ```rust,ignore
//! let sysvar_data = sysvar_ix.try_borrow()?;
//! check_ed25519_signature(&sysvar_data, 0, expected_signer, expected_message)?;
//! ```

use hopper_runtime::address;
use hopper_runtime::{error::ProgramError, AccountView, Address};

use crate::introspect::{current_index, instruction_count, instruction_data_range, program_id_at};

/// Ed25519 precompile program address.
pub const ED25519_PROGRAM: Address = address!("Ed25519SigVerify111111111111111111111111111");

/// Size of one Ed25519 signature parameter block (14 bytes).
const SIG_PARAM_SIZE: usize = 14;

/// Size of an Ed25519 public key (32 bytes).
const PUBKEY_LEN: usize = 32;

/// Size of one Ed25519 signature (64 bytes).
const SIGNATURE_LEN: usize = 64;

/// Solana's sentinel for data stored in the same precompile instruction.
const SAME_INSTRUCTION: u16 = u16::MAX;

const SYSVAR_OWNER: Address = address!("Sysvar1111111111111111111111111111111111111");

#[derive(Clone, Copy)]
struct Ed25519Offsets {
    signature_offset: usize,
    signature_instruction_index: u16,
    public_key_offset: usize,
    public_key_instruction_index: u16,
    message_offset: usize,
    message_size: usize,
    message_instruction_index: u16,
}

/// Verify that an Ed25519 precompile instruction at `ed25519_ix_index`
/// contains a valid signature from `expected_signer` over `expected_message`.
///
/// This checks:
/// 1. The instruction at `ed25519_ix_index` is the Ed25519 precompile
/// 2. At least one signature exists
/// 3. The first signature's public key matches `expected_signer`
/// 4. The first signature's message matches `expected_message`
///
/// The runtime already verified the cryptographic signature. We just
/// need to confirm it was over the right key + message.
#[inline]
pub fn check_ed25519_signature(
    sysvar_data: &[u8],
    ed25519_ix_index: u16,
    expected_signer: &[u8; 32],
    expected_message: &[u8],
) -> Result<(), ProgramError> {
    check_ed25519_signature_at(
        sysvar_data,
        ed25519_ix_index,
        0,
        expected_signer,
        expected_message,
    )
}

/// Same as [`check_ed25519_signature`], but verifies a selected signature
/// entry inside a multi-signature Ed25519 precompile instruction.
#[inline]
pub fn check_ed25519_signature_at(
    sysvar_data: &[u8],
    ed25519_ix_index: u16,
    signature_index: usize,
    expected_signer: &[u8; 32],
    expected_message: &[u8],
) -> Result<(), ProgramError> {
    let ix_data = ed25519_instruction_data(sysvar_data, ed25519_ix_index)?;
    let offsets = signature_offsets(ix_data, signature_index)?;
    offsets.require_inline()?;
    offsets.require_payload_bounds(ix_data)?;

    let signer = inline_range(ix_data, offsets.public_key_offset, PUBKEY_LEN)?;
    if signer != expected_signer {
        return Err(ProgramError::InvalidArgument);
    }

    if offsets.message_size != expected_message.len() {
        return Err(ProgramError::InvalidArgument);
    }
    let message = inline_range(ix_data, offsets.message_offset, offsets.message_size)?;
    if message != expected_message {
        return Err(ProgramError::InvalidArgument);
    }

    Ok(())
}

/// Authenticate an exact signature, public key and message using the
/// runtime-owned Instructions sysvar.
///
/// Unlike the byte-level introspection helpers, this checks the sysvar's
/// identity, owner and privileges itself. The selected precompile must
/// precede the current top-level instruction. Only inline offsets are
/// supported; cross-instruction references fail closed. The signature
/// argument must match the bytes verified by the runtime, so this can be
/// used as a backend for an account-backed signed-intent proof.
///
/// On a host without a verifying SVM, a fabricated sysvar is not evidence
/// of cryptographic validity. Host callers must independently verify.
#[inline]
pub fn verify_ed25519_precompile_proof(
    instructions: &AccountView<'_>,
    ed25519_ix_index: u16,
    signature_index: usize,
    expected_signer: &[u8],
    expected_message: &[u8],
    expected_signature: &[u8],
) -> Result<(), ProgramError> {
    check_instructions_sysvar(instructions)?;
    if expected_signer.len() != PUBKEY_LEN || expected_signature.len() != SIGNATURE_LEN {
        return Err(ProgramError::InvalidInstructionData);
    }
    let data = instructions.try_borrow()?;
    check_preceding_proof(
        &data,
        ed25519_ix_index,
        signature_index,
        expected_signer,
        expected_message,
        expected_signature,
    )
}

/// One entry of an Ed25519 precompile instruction: the key, the message
/// and the signature the runtime verified together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ed25519Payload<'a> {
    pub public_key: &'a [u8],
    pub message: &'a [u8],
    pub signature: &'a [u8],
}

impl Ed25519Payload<'_> {
    /// Whether these are the bytes the runtime verified. A signed-intent
    /// verifier whose proof was borrowed from this entry has nothing else
    /// to decide for the Ed25519 scheme.
    #[inline]
    pub fn matches(&self, public_key: &[u8], message: &[u8], signature: &[u8]) -> bool {
        self.public_key == public_key && self.message == message && self.signature == signature
    }
}

/// Borrow what an earlier Ed25519 precompile instruction verified, for as
/// long as `read` runs.
///
/// The transaction already carries the key, the message and the signature
/// in that instruction. A program that takes its signed-intent proof from
/// here needs no proof account and copies nothing: the message it checks
/// and the signature it names are the sysvar's own bytes.
///
/// The sysvar is held to the same tests as in
/// [`verify_ed25519_precompile_proof`]: its address, owner and privileges,
/// a precompile instruction that ran before the current one, and offsets
/// that stay inside that instruction. Which key signed is the caller's to
/// decide: compare `public_key` with the key its own policy holds.
///
/// On a host without a verifying SVM, a fabricated sysvar is not evidence
/// of cryptographic validity.
#[inline]
pub fn with_ed25519_precompile_payload<R>(
    instructions: &AccountView<'_>,
    ed25519_ix_index: u16,
    signature_index: usize,
    read: impl FnOnce(Ed25519Payload<'_>) -> Result<R, ProgramError>,
) -> Result<R, ProgramError> {
    check_instructions_sysvar(instructions)?;
    let data = instructions.try_borrow()?;
    read(preceding_payload(&data, ed25519_ix_index, signature_index)?)
}

#[inline]
fn check_instructions_sysvar(instructions: &AccountView<'_>) -> Result<(), ProgramError> {
    if instructions.address() != &crate::constants::SYSVAR_INSTRUCTIONS_ID {
        return Err(ProgramError::InvalidArgument);
    }
    instructions.check_owned_by(&SYSVAR_OWNER)?;
    if instructions.is_writable() || instructions.is_signer() {
        return Err(ProgramError::InvalidArgument);
    }
    Ok(())
}

fn preceding_payload(
    sysvar_data: &[u8],
    ed25519_ix_index: u16,
    signature_index: usize,
) -> Result<Ed25519Payload<'_>, ProgramError> {
    let count = instruction_count(sysvar_data)?;
    let current = current_index(sysvar_data)?;
    if current >= count || ed25519_ix_index >= current {
        return Err(ProgramError::InvalidInstructionData);
    }
    let ix_data = ed25519_instruction_data(sysvar_data, ed25519_ix_index)?;
    let offsets = signature_offsets(ix_data, signature_index)?;
    offsets.require_inline()?;
    offsets.require_payload_bounds(ix_data)?;
    Ok(Ed25519Payload {
        public_key: inline_range(ix_data, offsets.public_key_offset, PUBKEY_LEN)?,
        message: inline_range(ix_data, offsets.message_offset, offsets.message_size)?,
        signature: inline_range(ix_data, offsets.signature_offset, SIGNATURE_LEN)?,
    })
}

fn check_preceding_proof(
    sysvar_data: &[u8],
    ed25519_ix_index: u16,
    signature_index: usize,
    expected_signer: &[u8],
    expected_message: &[u8],
    expected_signature: &[u8],
) -> Result<(), ProgramError> {
    let signed = preceding_payload(sysvar_data, ed25519_ix_index, signature_index)?;
    if !signed.matches(expected_signer, expected_message, expected_signature) {
        return Err(ProgramError::MissingRequiredSignature);
    }
    Ok(())
}

/// Same as [`check_ed25519_signature`] but only verifies the signer,
/// not the message content. Useful when you just need to confirm "this
/// key signed something in this transaction".
#[inline]
pub fn check_ed25519_signer(
    sysvar_data: &[u8],
    ed25519_ix_index: u16,
    expected_signer: &[u8; 32],
) -> Result<(), ProgramError> {
    check_ed25519_signer_at(sysvar_data, ed25519_ix_index, 0, expected_signer)
}

/// Same as [`check_ed25519_signer`], but verifies a selected signature entry
/// inside a multi-signature Ed25519 precompile instruction.
#[inline]
pub fn check_ed25519_signer_at(
    sysvar_data: &[u8],
    ed25519_ix_index: u16,
    signature_index: usize,
    expected_signer: &[u8; 32],
) -> Result<(), ProgramError> {
    let ix_data = ed25519_instruction_data(sysvar_data, ed25519_ix_index)?;
    let offsets = signature_offsets(ix_data, signature_index)?;
    offsets.require_inline()?;
    offsets.require_payload_bounds(ix_data)?;

    let signer = inline_range(ix_data, offsets.public_key_offset, PUBKEY_LEN)?;
    if signer != expected_signer {
        return Err(ProgramError::InvalidArgument);
    }

    Ok(())
}

#[inline]
fn ed25519_instruction_data(
    sysvar_data: &[u8],
    ed25519_ix_index: u16,
) -> Result<&[u8], ProgramError> {
    let program_id = program_id_at(sysvar_data, ed25519_ix_index)?;
    if program_id != ED25519_PROGRAM {
        return Err(ProgramError::InvalidArgument);
    }

    let (ix_data_offset, ix_data_len) = instruction_data_range(sysvar_data, ed25519_ix_index)?;
    Ok(&sysvar_data[ix_data_offset..ix_data_offset + ix_data_len])
}

#[inline]
fn signature_offsets(
    ix_data: &[u8],
    signature_index: usize,
) -> Result<Ed25519Offsets, ProgramError> {
    if ix_data.len() < 2 + SIG_PARAM_SIZE {
        return Err(ProgramError::InvalidAccountData);
    }

    let num_signatures = ix_data[0] as usize;
    if num_signatures == 0 || signature_index >= num_signatures {
        return Err(ProgramError::InvalidAccountData);
    }

    let table_len = num_signatures
        .checked_mul(SIG_PARAM_SIZE)
        .and_then(|len| len.checked_add(2))
        .ok_or(ProgramError::InvalidAccountData)?;
    if table_len > ix_data.len() {
        return Err(ProgramError::InvalidAccountData);
    }

    let params_start = signature_index
        .checked_mul(SIG_PARAM_SIZE)
        .and_then(|offset| offset.checked_add(2))
        .ok_or(ProgramError::InvalidAccountData)?;
    let params_end = params_start + SIG_PARAM_SIZE;
    let params = &ix_data[params_start..params_end];

    Ok(Ed25519Offsets {
        signature_offset: u16::from_le_bytes([params[0], params[1]]) as usize,
        signature_instruction_index: u16::from_le_bytes([params[2], params[3]]),
        public_key_offset: u16::from_le_bytes([params[4], params[5]]) as usize,
        public_key_instruction_index: u16::from_le_bytes([params[6], params[7]]),
        message_offset: u16::from_le_bytes([params[8], params[9]]) as usize,
        message_size: u16::from_le_bytes([params[10], params[11]]) as usize,
        message_instruction_index: u16::from_le_bytes([params[12], params[13]]),
    })
}

impl Ed25519Offsets {
    #[inline]
    fn require_inline(self) -> Result<(), ProgramError> {
        if self.signature_instruction_index != SAME_INSTRUCTION
            || self.public_key_instruction_index != SAME_INSTRUCTION
            || self.message_instruction_index != SAME_INSTRUCTION
        {
            return Err(ProgramError::InvalidArgument);
        }

        Ok(())
    }

    #[inline]
    fn require_payload_bounds(self, data: &[u8]) -> Result<(), ProgramError> {
        inline_range(data, self.signature_offset, SIGNATURE_LEN)?;
        inline_range(data, self.public_key_offset, PUBKEY_LEN)?;
        inline_range(data, self.message_offset, self.message_size)?;
        Ok(())
    }
}

#[inline]
fn inline_range(data: &[u8], offset: usize, len: usize) -> Result<&[u8], ProgramError> {
    let end = offset
        .checked_add(len)
        .ok_or(ProgramError::AccountDataTooSmall)?;
    if end > data.len() {
        return Err(ProgramError::AccountDataTooSmall);
    }
    Ok(&data[offset..end])
}

#[cfg(test)]
mod tests {
    extern crate alloc;

    use super::*;
    use alloc::vec;
    use alloc::vec::Vec;

    const SIGNER_A: [u8; 32] = [7; 32];
    const SIGNER_B: [u8; 32] = [8; 32];
    const MESSAGE_A: &[u8] = b"hopper-auth";
    const MESSAGE_B: &[u8] = b"hopper-second";

    #[test]
    fn checks_single_signature_payload() {
        let ix_data = ed25519_data(&[(SIGNER_A, MESSAGE_A, SAME_INSTRUCTION)]);
        let sysvar = sysvar_with_instruction(&ix_data);

        assert_eq!(
            check_ed25519_signature(&sysvar, 0, &SIGNER_A, MESSAGE_A),
            Ok(())
        );
    }

    #[test]
    fn checks_selected_signature_payload() {
        let ix_data = ed25519_data(&[
            (SIGNER_A, MESSAGE_A, SAME_INSTRUCTION),
            (SIGNER_B, MESSAGE_B, SAME_INSTRUCTION),
        ]);
        let sysvar = sysvar_with_instruction(&ix_data);

        assert_eq!(
            check_ed25519_signature_at(&sysvar, 0, 1, &SIGNER_B, MESSAGE_B),
            Ok(())
        );
        assert_eq!(
            check_ed25519_signature(&sysvar, 0, &SIGNER_B, MESSAGE_B),
            Err(ProgramError::InvalidArgument)
        );
    }

    #[test]
    fn rejects_cross_instruction_offsets() {
        let ix_data = ed25519_data(&[(SIGNER_A, MESSAGE_A, 0)]);
        let sysvar = sysvar_with_instruction(&ix_data);

        assert_eq!(
            check_ed25519_signature(&sysvar, 0, &SIGNER_A, MESSAGE_A),
            Err(ProgramError::InvalidArgument)
        );
    }

    #[test]
    fn rejects_signature_offset_out_of_bounds() {
        let mut ix_data = ed25519_data(&[(SIGNER_A, MESSAGE_A, SAME_INSTRUCTION)]);
        let out_of_bounds = ix_data.len() as u16;
        ix_data[2..4].copy_from_slice(&out_of_bounds.to_le_bytes());
        let sysvar = sysvar_with_instruction(&ix_data);

        assert_eq!(
            check_ed25519_signature(&sysvar, 0, &SIGNER_A, MESSAGE_A),
            Err(ProgramError::AccountDataTooSmall)
        );
    }

    #[test]
    fn rejects_selected_signature_out_of_range() {
        let ix_data = ed25519_data(&[(SIGNER_A, MESSAGE_A, SAME_INSTRUCTION)]);
        let sysvar = sysvar_with_instruction(&ix_data);

        assert_eq!(
            check_ed25519_signature_at(&sysvar, 0, 1, &SIGNER_A, MESSAGE_A),
            Err(ProgramError::InvalidAccountData)
        );
    }

    #[test]
    fn preceding_proof_matches_all_three_payloads() {
        let ix_data = ed25519_data(&[
            (SIGNER_A, MESSAGE_A, SAME_INSTRUCTION),
            (SIGNER_B, MESSAGE_B, SAME_INSTRUCTION),
        ]);
        let sysvar = sysvar_with_preceding_instruction(&ix_data);
        assert_eq!(
            check_preceding_proof(&sysvar, 0, 1, &SIGNER_B, MESSAGE_B, &[3; 64]),
            Ok(())
        );
        for (key, message, signature) in [
            (&SIGNER_A[..], MESSAGE_B, &[3; 64][..]),
            (&SIGNER_B[..], MESSAGE_A, &[3; 64][..]),
            (&SIGNER_B[..], MESSAGE_B, &[4; 64][..]),
            (&SIGNER_B[..], MESSAGE_B, &[3; 63][..]),
        ] {
            assert_eq!(
                check_preceding_proof(&sysvar, 0, 1, key, message, signature),
                Err(ProgramError::MissingRequiredSignature)
            );
        }
        assert!(check_preceding_proof(&sysvar, 0, 2, &SIGNER_B, MESSAGE_B, &[3; 64]).is_err());
    }

    #[test]
    fn preceding_payload_borrows_the_bytes_the_precompile_carried() {
        let ix_data = ed25519_data(&[
            (SIGNER_A, MESSAGE_A, SAME_INSTRUCTION),
            (SIGNER_B, MESSAGE_B, SAME_INSTRUCTION),
        ]);
        let sysvar = sysvar_with_preceding_instruction(&ix_data);
        let signed = preceding_payload(&sysvar, 0, 1).unwrap();
        assert_eq!(signed.public_key, &SIGNER_B[..]);
        assert_eq!(signed.message, MESSAGE_B);
        assert_eq!(signed.signature, &[3; 64][..]);
        // Nothing is copied: each slice lies inside the sysvar's bytes.
        let whole = sysvar.as_ptr_range();
        for part in [signed.public_key, signed.message, signed.signature] {
            let part = part.as_ptr_range();
            assert!(whole.start <= part.start && part.end <= whole.end);
        }
        assert!(signed.matches(&SIGNER_B, MESSAGE_B, &[3; 64]));
        assert!(!signed.matches(&SIGNER_A, MESSAGE_B, &[3; 64]));
        assert!(!signed.matches(&SIGNER_B, MESSAGE_A, &[3; 64]));
        assert!(!signed.matches(&SIGNER_B, MESSAGE_B, &[4; 64]));
        // An entry the instruction does not have, and an instruction
        // that has not run yet.
        assert!(preceding_payload(&sysvar, 0, 2).is_err());
        assert!(preceding_payload(&sysvar, 1, 0).is_err());
    }

    #[test]
    fn current_and_future_precompiles_are_not_authorization() {
        let ix_data = ed25519_data(&[(SIGNER_A, MESSAGE_A, SAME_INSTRUCTION)]);
        let mut sysvar = sysvar_with_preceding_instruction(&ix_data);
        let n = sysvar.len();
        for current in [0u16, 2, u16::MAX] {
            sysvar[n - 2..].copy_from_slice(&current.to_le_bytes());
            assert_eq!(
                check_preceding_proof(&sysvar, 0, 0, &SIGNER_A, MESSAGE_A, &[3; 64]),
                Err(ProgramError::InvalidInstructionData)
            );
        }
        let cross = ed25519_data(&[(SIGNER_A, MESSAGE_A, 1)]);
        let sysvar = sysvar_with_preceding_instruction(&cross);
        assert!(check_preceding_proof(&sysvar, 0, 0, &SIGNER_A, MESSAGE_A, &[3; 64]).is_err());
    }

    #[test]
    fn preceding_proof_refuses_fake_instruction_program() {
        let ix_data = ed25519_data(&[(SIGNER_A, MESSAGE_A, SAME_INSTRUCTION)]);
        let mut sysvar = sysvar_with_preceding_instruction(&ix_data);
        // Two offsets, then the first instruction's account count.
        sysvar[8] ^= 1;
        assert!(check_preceding_proof(&sysvar, 0, 0, &SIGNER_A, MESSAGE_A, &[3; 64]).is_err());
    }

    fn sysvar_with_preceding_instruction(ix_data: &[u8]) -> Vec<u8> {
        let first = 6u16;
        let second = first + 36 + ix_data.len() as u16;
        let mut data = Vec::new();
        data.extend_from_slice(&2u16.to_le_bytes());
        data.extend_from_slice(&first.to_le_bytes());
        data.extend_from_slice(&second.to_le_bytes());
        data.extend_from_slice(&0u16.to_le_bytes());
        data.extend_from_slice(ED25519_PROGRAM.as_ref());
        data.extend_from_slice(&(ix_data.len() as u16).to_le_bytes());
        data.extend_from_slice(ix_data);
        data.extend_from_slice(&0u16.to_le_bytes());
        data.extend_from_slice(&[42; 32]);
        data.extend_from_slice(&0u16.to_le_bytes());
        data.extend_from_slice(&1u16.to_le_bytes());
        data
    }

    fn ed25519_data(signatures: &[([u8; 32], &[u8], u16)]) -> Vec<u8> {
        let mut data = vec![signatures.len() as u8, 0];
        data.resize(2 + signatures.len() * SIG_PARAM_SIZE, 0);

        let mut payload_offset = data.len();
        for (index, (signer, message, instruction_index)) in signatures.iter().enumerate() {
            let signature_offset = payload_offset as u16;
            data.extend_from_slice(&[3; SIGNATURE_LEN]);
            payload_offset += SIGNATURE_LEN;

            let public_key_offset = payload_offset as u16;
            data.extend_from_slice(signer);
            payload_offset += PUBKEY_LEN;

            let message_offset = payload_offset as u16;
            data.extend_from_slice(message);
            payload_offset += message.len();

            let params_start = 2 + index * SIG_PARAM_SIZE;
            data[params_start..params_start + 2].copy_from_slice(&signature_offset.to_le_bytes());
            data[params_start + 2..params_start + 4]
                .copy_from_slice(&instruction_index.to_le_bytes());
            data[params_start + 4..params_start + 6]
                .copy_from_slice(&public_key_offset.to_le_bytes());
            data[params_start + 6..params_start + 8]
                .copy_from_slice(&instruction_index.to_le_bytes());
            data[params_start + 8..params_start + 10]
                .copy_from_slice(&message_offset.to_le_bytes());
            data[params_start + 10..params_start + 12]
                .copy_from_slice(&(message.len() as u16).to_le_bytes());
            data[params_start + 12..params_start + 14]
                .copy_from_slice(&instruction_index.to_le_bytes());
        }

        data
    }

    fn sysvar_with_instruction(ix_data: &[u8]) -> Vec<u8> {
        let instruction_offset = 4u16;
        let mut data = Vec::new();
        data.extend_from_slice(&1u16.to_le_bytes());
        data.extend_from_slice(&instruction_offset.to_le_bytes());
        data.extend_from_slice(&0u16.to_le_bytes());
        data.extend_from_slice(ED25519_PROGRAM.as_ref());
        data.extend_from_slice(&(ix_data.len() as u16).to_le_bytes());
        data.extend_from_slice(ix_data);
        data.extend_from_slice(&0u16.to_le_bytes());
        data
    }
}
