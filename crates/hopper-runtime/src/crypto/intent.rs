//! Canonical signed instruction intents. This module does not implement a
//! signature algorithm: the caller supplies a trusted verification backend.

/// Persistent, account-backed intent authority policies.
pub mod authority;

use crate::{Address, InstructionView, ProgramError, ProgramResult};

const TAG: &[u8; 16] = b"HOPPER-INTENT-V1";
const HEADER_LEN: usize = 184;
const META_LEN: usize = 33;
const PROOF_TAG: &[u8; 8] = b"HOPPRF01";
const PROOF_HEADER_LEN: usize = 16;

/// The trusted authorization policy. Obtain these fields from program
/// configuration and validated authority state, never from an unsigned
/// request. A deployment identifies a chain or application instance.
/// Suite identifiers are application-defined, including hybrid suites.
/// Advance the key epoch when the set of authorized keys or suites changes;
/// do not reuse the same epoch and nonce space after account recreation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IntentDomain<'a> {
    pub deployment: &'a [u8; 32],
    pub authorizing_program: &'a Address,
    pub authority_account: &'a Address,
    pub suite: u16,
    pub key_epoch: u64,
}

/// Signed replay counter and inclusive slot interval.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IntentWindow {
    pub nonce: u64,
    pub valid_from_slot: u64,
    pub valid_until_slot: u64,
}

/// Size of the canonical message, without allocating or copying anything.
/// The wire format holds a u16 meta count and a u32 payload length.
#[inline]
pub fn intent_message_len(account_count: usize, data_len: usize) -> Result<usize, ProgramError> {
    u16::try_from(account_count).map_err(|_| ProgramError::InvalidArgument)?;
    u32::try_from(data_len).map_err(|_| ProgramError::InvalidArgument)?;
    account_count
        .checked_mul(META_LEN)
        .and_then(|metas| HEADER_LEN.checked_add(metas))
        .and_then(|prefix| prefix.checked_add(data_len))
        .ok_or(ProgramError::InvalidArgument)
}

#[inline(always)]
fn append<'a>(out: &'a mut [u8], bytes: &[u8]) -> Result<&'a mut [u8], ProgramError> {
    let (head, tail) = out
        .split_at_mut_checked(bytes.len())
        .ok_or(ProgramError::AccountDataTooSmall)?;
    head.copy_from_slice(bytes);
    Ok(tail)
}

/// Encode the exact bytes to be signed, into caller-owned scratch.
///
/// Wire order (integers little-endian):
/// tag[16], deployment[32], authorizing program[32], authority[32],
/// target program[32], suite u16, key epoch u64, nonce u64,
/// first slot u64, last slot u64, meta count u16, data length u32,
/// then each ordered meta (address[32], writable bit 0, signer bit 1),
/// then the exact instruction bytes. Repeated metas are not collapsed.
///
/// This commits to one instruction, not its surrounding transaction.
/// The application must execute the exact authorized action and enforce
/// any state-dependent constraints. The backend chooses the standard
/// signature algorithm and its message/prehash mode; no implicit hash,
/// truncation, or fallback signature scheme is applied here.
#[inline]
pub fn encode_intent<'out>(
    domain: &IntentDomain<'_>,
    window: IntentWindow,
    action: &InstructionView<'_, '_, '_, '_>,
    scratch: &'out mut [u8],
) -> Result<&'out [u8], ProgramError> {
    if domain.suite == 0 || window.valid_from_slot > window.valid_until_slot {
        return Err(ProgramError::InvalidArgument);
    }
    let length = intent_message_len(action.accounts.len(), action.data.len())?;
    let out = scratch
        .get_mut(..length)
        .ok_or(ProgramError::AccountDataTooSmall)?;

    let mut tail = append(out, TAG)?;
    tail = append(tail, domain.deployment)?;
    tail = append(tail, domain.authorizing_program.as_array())?;
    tail = append(tail, domain.authority_account.as_array())?;
    tail = append(tail, action.program_id.as_array())?;
    tail = append(tail, &domain.suite.to_le_bytes())?;
    tail = append(tail, &domain.key_epoch.to_le_bytes())?;
    tail = append(tail, &window.nonce.to_le_bytes())?;
    tail = append(tail, &window.valid_from_slot.to_le_bytes())?;
    tail = append(tail, &window.valid_until_slot.to_le_bytes())?;
    tail = append(tail, &(action.accounts.len() as u16).to_le_bytes())?;
    tail = append(tail, &(action.data.len() as u32).to_le_bytes())?;
    for meta in action.accounts {
        tail = append(tail, meta.address.as_array())?;
        let flags = u8::from(meta.is_writable) | (u8::from(meta.is_signer) << 1);
        tail = append(tail, &[flags])?;
    }
    append(tail, action.data)?;
    Ok(&scratch[..length])
}

#[inline(always)]
fn match_prefix<'a>(remaining: &'a [u8], expected: &[u8]) -> Result<&'a [u8], ProgramError> {
    remaining
        .strip_prefix(expected)
        .ok_or(ProgramError::InvalidInstructionData)
}

/// Check a borrowed canonical transcript against the trusted domain and
/// exact action. Unlike `encode_intent`, this does not copy the message.
/// The entire message must match, including its length, ordered account
/// privileges and payload. Neither a prefix nor trailing bytes are accepted.
///
/// This establishes message correspondence, not signature validity.
#[inline]
pub fn check_intent_message(
    domain: &IntentDomain<'_>,
    window: IntentWindow,
    action: &InstructionView<'_, '_, '_, '_>,
    message: &[u8],
) -> ProgramResult {
    if domain.suite == 0 || window.valid_from_slot > window.valid_until_slot {
        return Err(ProgramError::InvalidArgument);
    }
    if message.len() != intent_message_len(action.accounts.len(), action.data.len())? {
        return Err(ProgramError::InvalidInstructionData);
    }

    let mut remaining = match_prefix(message, TAG)?;
    remaining = match_prefix(remaining, domain.deployment)?;
    remaining = match_prefix(remaining, domain.authorizing_program.as_array())?;
    remaining = match_prefix(remaining, domain.authority_account.as_array())?;
    remaining = match_prefix(remaining, action.program_id.as_array())?;
    remaining = match_prefix(remaining, &domain.suite.to_le_bytes())?;
    remaining = match_prefix(remaining, &domain.key_epoch.to_le_bytes())?;
    remaining = match_prefix(remaining, &window.nonce.to_le_bytes())?;
    remaining = match_prefix(remaining, &window.valid_from_slot.to_le_bytes())?;
    remaining = match_prefix(remaining, &window.valid_until_slot.to_le_bytes())?;
    remaining = match_prefix(remaining, &(action.accounts.len() as u16).to_le_bytes())?;
    remaining = match_prefix(remaining, &(action.data.len() as u32).to_le_bytes())?;
    for meta in action.accounts {
        remaining = match_prefix(remaining, meta.address.as_array())?;
        let flags = u8::from(meta.is_writable) | (u8::from(meta.is_signer) << 1);
        remaining = match_prefix(remaining, &[flags])?;
    }
    if remaining != action.data {
        return Err(ProgramError::InvalidInstructionData);
    }
    Ok(())
}

#[inline(always)]
fn next_intent_nonce(
    window: IntentWindow,
    current_slot: u64,
    next_nonce: &[u8; 8],
) -> Result<u64, ProgramError> {
    if window.nonce != u64::from_le_bytes(*next_nonce)
        || current_slot < window.valid_from_slot
        || current_slot > window.valid_until_slot
    {
        return Err(ProgramError::InvalidInstructionData);
    }
    window
        .nonce
        .checked_add(1)
        .ok_or(ProgramError::ArithmeticOverflow)
}

/// Verify and consume one intent under a trusted authority policy.
///
/// `next_nonce` must be the persistent little-endian counter of the
/// validated authority account, held exclusively for the entire call.
/// `current_slot` must come from the runtime Clock, not instruction data.
/// The trusted verifier must authenticate the exact message using the
/// configured suite and authorized key(s). It must return an error on
/// failure, unsupported suites, and invalid encodings, and must not
/// perform unrelated state changes. A hybrid policy verifies every
/// required signature, not just the first that succeeds.
///
/// Rejections do not advance the counter. Counter exhaustion fails closed
/// before verification. The application must propagate any subsequent
/// action failure so the transaction rolls back the nonce consumption.
/// This helper does not change transaction signer privileges.
#[inline]
pub fn verify_and_consume_intent(
    domain: &IntentDomain<'_>,
    window: IntentWindow,
    action: &InstructionView<'_, '_, '_, '_>,
    current_slot: u64,
    next_nonce: &mut [u8; 8],
    scratch: &mut [u8],
    verify: impl FnOnce(u16, &[u8]) -> ProgramResult,
) -> ProgramResult {
    let next = next_intent_nonce(window, current_slot, next_nonce)?;
    let message = encode_intent(domain, window, action, scratch)?;
    verify(domain.suite, message)?;
    *next_nonce = next.to_le_bytes();
    Ok(())
}

/// Verify an already encoded intent without reconstructing it in scratch.
///
/// The caller can hold a shared account-data guard containing the signed
/// message and signature while this function runs. The verifier receives
/// the original message slice, not a re-encoding. All the trusted policy,
/// runtime Clock, exclusive nonce, verifier and rollback requirements of
/// `verify_and_consume_intent` apply unchanged. Keep the borrowed proof
/// bytes immutable until verification completes and execute the same
/// action that was checked here.
#[inline]
pub fn verify_and_consume_borrowed_intent(
    domain: &IntentDomain<'_>,
    window: IntentWindow,
    action: &InstructionView<'_, '_, '_, '_>,
    current_slot: u64,
    next_nonce: &mut [u8; 8],
    message: &[u8],
    verify: impl FnOnce(u16, &[u8]) -> ProgramResult,
) -> ProgramResult {
    let next = next_intent_nonce(window, current_slot, next_nonce)?;
    check_intent_message(domain, window, action, message)?;
    verify(domain.suite, message)?;
    *next_nonce = next.to_le_bytes();
    Ok(())
}

/// A signature required by a trusted authority policy.
///
/// The key and size bounds come from validated authority state or program
/// constants, not the submitted proof. A scheme identifies the algorithm,
/// parameter set and message mode in the application's backend registry.
/// Exact-size schemes set both bounds to the same value. Epochs must
/// advance when any required key, scheme or parameter changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequiredSignature<'a> {
    pub scheme: u16,
    pub public_key: &'a [u8],
    pub min_signature_len: u32,
    pub max_signature_len: u32,
}

/// Check a complete ordered set of signatures over the original message.
///
/// Every required signature must verify. The backend receives the key
/// selected by the trusted policy, never a key selected by the proof.
/// Validate the entire proof shape before spending compute on any signature.
/// No algorithm is implicitly supported: the backend must reject unknown
/// schemes and enforce the standard's key, signature and message encoding.
#[inline]
pub fn verify_required_signatures(
    requirements: &[RequiredSignature<'_>],
    signatures: &[&[u8]],
    message: &[u8],
    mut verify: impl FnMut(u16, &[u8], &[u8], &[u8]) -> ProgramResult,
) -> ProgramResult {
    if requirements.is_empty() || requirements.len() != signatures.len() {
        return Err(ProgramError::InvalidArgument);
    }
    for (requirement, signature) in requirements.iter().zip(signatures) {
        if requirement.scheme == 0
            || requirement.public_key.is_empty()
            || requirement.min_signature_len == 0
            || requirement.min_signature_len > requirement.max_signature_len
        {
            return Err(ProgramError::InvalidArgument);
        }
        let len =
            u32::try_from(signature.len()).map_err(|_| ProgramError::InvalidInstructionData)?;
        if len < requirement.min_signature_len || len > requirement.max_signature_len {
            return Err(ProgramError::InvalidInstructionData);
        }
    }
    for (requirement, signature) in requirements.iter().zip(signatures) {
        verify(
            requirement.scheme,
            requirement.public_key,
            message,
            signature,
        )?;
    }
    Ok(())
}

/// Verify and consume a borrowed intent under a complete signature policy.
///
/// The caller must derive `domain.suite`, `domain.key_epoch` and the
/// ordered requirements from the same trusted policy. In particular,
/// an unsigned request may not choose a classical-only policy in place of
/// a hybrid one. Each signature may be borrowed from instruction data or
/// a proof account. Nonce consumption happens only after all verifications
/// succeed. The other requirements of `verify_and_consume_borrowed_intent`
/// apply here, including a runtime slot and rollback on action failure.
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn verify_and_consume_required_intent(
    domain: &IntentDomain<'_>,
    window: IntentWindow,
    action: &InstructionView<'_, '_, '_, '_>,
    current_slot: u64,
    next_nonce: &mut [u8; 8],
    message: &[u8],
    requirements: &[RequiredSignature<'_>],
    signatures: &[&[u8]],
    verify: impl FnMut(u16, &[u8], &[u8], &[u8]) -> ProgramResult,
) -> ProgramResult {
    verify_and_consume_borrowed_intent(
        domain,
        window,
        action,
        current_slot,
        next_nonce,
        message,
        |_, message| verify_required_signatures(requirements, signatures, message, verify),
    )
}

/// An account-backed intent message and ordered signature slices.
/// The envelope itself is transport, not authorization: verify the
/// message and every signature against a trusted policy before dispatch.
pub struct IntentProof<'a, 'scratch> {
    pub message: &'a [u8],
    pub signatures: &'scratch [&'a [u8]],
}

#[inline(always)]
fn take_bytes(data: &[u8], len: usize) -> Result<(&[u8], &[u8]), ProgramError> {
    data.split_at_checked(len)
        .ok_or(ProgramError::InvalidInstructionData)
}

#[inline(always)]
fn take_u32(data: &[u8]) -> Result<(u32, &[u8]), ProgramError> {
    let (head, remaining) = take_bytes(data, 4)?;
    let value = head
        .try_into()
        .map_err(|_| ProgramError::InvalidInstructionData)?;
    Ok((u32::from_le_bytes(value), remaining))
}

#[inline(always)]
fn take_signature(data: &[u8]) -> Result<(&[u8], &[u8]), ProgramError> {
    let (len, remaining) = take_u32(data)?;
    if len == 0 {
        return Err(ProgramError::InvalidInstructionData);
    }
    take_bytes(remaining, len as usize)
}

/// Borrow a message and its ordered signatures from a proof envelope.
///
/// Wire format: tag[8], message length u32 LE, signature count u16 LE,
/// reserved u16 (zero), message bytes, then one u32 LE length and byte
/// slice per signature. No trailing bytes are allowed. The expected
/// count comes from the trusted policy, not the envelope. Scratch holds
/// only references, not copies of any message or signature bytes.
/// Malformed envelopes do not change scratch.
#[inline]
pub fn decode_intent_proof<'a, 'scratch>(
    bytes: &'a [u8],
    expected_signatures: usize,
    scratch: &'scratch mut [&'a [u8]],
) -> Result<IntentProof<'a, 'scratch>, ProgramError> {
    if expected_signatures == 0 || u16::try_from(expected_signatures).is_err() {
        return Err(ProgramError::InvalidArgument);
    }
    let slots = scratch
        .get_mut(..expected_signatures)
        .ok_or(ProgramError::AccountDataTooSmall)?;
    let tail = match_prefix(bytes, PROOF_TAG)?;
    let (message_len, tail) = take_u32(tail)?;
    let tail = match_prefix(tail, &(expected_signatures as u16).to_le_bytes())?;
    let tail = match_prefix(tail, &[0, 0])?;
    let (message, signatures) = take_bytes(tail, message_len as usize)?;
    if message.len() < HEADER_LEN || !message.starts_with(TAG) {
        return Err(ProgramError::InvalidInstructionData);
    }

    // Check the complete framing before publishing any borrowed slices.
    let mut tail = signatures;
    for _ in 0..expected_signatures {
        (_, tail) = take_signature(tail)?;
    }
    if !tail.is_empty() {
        return Err(ProgramError::InvalidInstructionData);
    }

    tail = signatures;
    for slot in slots.iter_mut() {
        let (signature, rest) = take_signature(tail)?;
        *slot = signature;
        tail = rest;
    }
    Ok(IntentProof {
        message,
        signatures: slots,
    })
}

/// Required wire size for an intent proof envelope.
#[inline]
pub fn intent_proof_len(message: &[u8], signatures: &[&[u8]]) -> Result<usize, ProgramError> {
    if message.len() < HEADER_LEN
        || !message.starts_with(TAG)
        || signatures.is_empty()
        || u16::try_from(signatures.len()).is_err()
        || u32::try_from(message.len()).is_err()
    {
        return Err(ProgramError::InvalidArgument);
    }
    let mut len = PROOF_HEADER_LEN
        .checked_add(message.len())
        .ok_or(ProgramError::InvalidArgument)?;
    for signature in signatures {
        if signature.is_empty() || u32::try_from(signature.len()).is_err() {
            return Err(ProgramError::InvalidArgument);
        }
        len = len
            .checked_add(4)
            .and_then(|n| n.checked_add(signature.len()))
            .ok_or(ProgramError::InvalidArgument)?;
    }
    Ok(len)
}

/// Write the canonical transport envelope into a caller-owned buffer.
/// The complete size is checked before writing. The signed message
/// itself is unchanged; framing bytes do not enter the signature scheme.
#[inline]
pub fn encode_intent_proof<'out>(
    message: &[u8],
    signatures: &[&[u8]],
    scratch: &'out mut [u8],
) -> Result<&'out [u8], ProgramError> {
    let len = intent_proof_len(message, signatures)?;
    let output = scratch
        .get_mut(..len)
        .ok_or(ProgramError::AccountDataTooSmall)?;
    let mut tail = append(output, PROOF_TAG)?;
    tail = append(tail, &(message.len() as u32).to_le_bytes())?;
    tail = append(tail, &(signatures.len() as u16).to_le_bytes())?;
    tail = append(tail, &[0, 0])?;
    tail = append(tail, message)?;
    for signature in signatures {
        tail = append(tail, &(signature.len() as u32).to_le_bytes())?;
        tail = append(tail, signature)?;
    }
    Ok(&scratch[..len])
}

/// Borrowed inputs for authorizing one exact instruction.
///
/// The domain and signature requirements must come from the same validated
/// authority policy; the proof and window can come from an untrusted caller.
/// The nonce is the persistent counter of that authority, held exclusively.
/// The current slot must come from the runtime Clock. Keep the message, keys
/// and signatures immutable until verification and dispatch have finished.
///
/// This is an input bundle, not evidence that verification has succeeded.
/// It neither grants Solana signer privileges nor authenticates the policy.
pub struct IntentAuthorization<'a, 'nonce> {
    pub domain: &'a IntentDomain<'a>,
    pub window: IntentWindow,
    pub current_slot: u64,
    pub next_nonce: &'nonce mut [u8; 8],
    pub message: &'a [u8],
    pub requirements: &'a [RequiredSignature<'a>],
    pub signatures: &'a [&'a [u8]],
}

impl IntentAuthorization<'_, '_> {
    /// Verify the complete policy and consume its nonce for this action.
    #[inline]
    pub fn verify_and_consume(
        &mut self,
        action: &InstructionView<'_, '_, '_, '_>,
        verify: impl FnMut(u16, &[u8], &[u8], &[u8]) -> ProgramResult,
    ) -> ProgramResult {
        verify_and_consume_required_intent(
            self.domain,
            self.window,
            action,
            self.current_slot,
            self.next_nonce,
            self.message,
            self.requirements,
            self.signatures,
            verify,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::InstructionAccount;

    const DEPLOYMENT: [u8; 32] = [1; 32];
    const PROGRAM: Address = Address::new_from_array([2; 32]);
    const AUTHORITY: Address = Address::new_from_array([3; 32]);
    const TARGET: Address = Address::new_from_array([4; 32]);
    const FIRST: Address = Address::new_from_array([5; 32]);
    const SECOND: Address = Address::new_from_array([6; 32]);
    const DOMAIN: IntentDomain<'static> = IntentDomain {
        deployment: &DEPLOYMENT,
        authorizing_program: &PROGRAM,
        authority_account: &AUTHORITY,
        suite: 7,
        key_epoch: 11,
    };
    const WINDOW: IntentWindow = IntentWindow {
        nonce: 13,
        valid_from_slot: 17,
        valid_until_slot: 19,
    };
    const METAS: [InstructionAccount<'static>; 2] = [
        InstructionAccount::writable(&FIRST),
        InstructionAccount::readonly_signer(&SECOND),
    ];

    fn action() -> InstructionView<'static, 'static, 'static, 'static> {
        InstructionView {
            program_id: &TARGET,
            accounts: &METAS,
            data: &[1, 2, 3],
        }
    }

    #[test]
    fn canonical_message_has_stable_wire_bytes() {
        let mut scratch = [0u8; 256];
        let bytes = encode_intent(&DOMAIN, WINDOW, &action(), &mut scratch).unwrap();
        assert_eq!(bytes.len(), 253);
        assert_eq!(&bytes[..16], TAG);
        // Independent little-endian wire encoding, hashed only as a
        // compact regression vector, not as the signing algorithm.
        assert_eq!(
            crate::crypto::sha256_single(bytes).unwrap(),
            [
                0xa0, 0x98, 0xe6, 0xe0, 0xc1, 0x6d, 0xd6, 0x4c, 0x1c, 0x41, 0xcb, 0xf8, 0xfa, 0xbe,
                0xcb, 0x92, 0x64, 0x2c, 0x46, 0x61, 0x41, 0xcc, 0xbf, 0x49, 0x39, 0xd2, 0x80, 0x19,
                0xc6, 0x70, 0x88, 0x6d,
            ]
        );
    }

    #[test]
    fn message_binds_the_domain_action_and_ordered_privileges() {
        let mut original = [0u8; 256];
        let reference = encode_intent(&DOMAIN, WINDOW, &action(), &mut original).unwrap();
        let mut scratch = [0u8; 256];
        let other_deployment = [9; 32];
        let other = Address::new_from_array([9; 32]);
        for domain in [
            IntentDomain {
                deployment: &other_deployment,
                ..DOMAIN
            },
            IntentDomain {
                authorizing_program: &other,
                ..DOMAIN
            },
            IntentDomain {
                authority_account: &other,
                ..DOMAIN
            },
            IntentDomain { suite: 8, ..DOMAIN },
            IntentDomain {
                key_epoch: 12,
                ..DOMAIN
            },
        ] {
            assert_ne!(
                encode_intent(&domain, WINDOW, &action(), &mut scratch).unwrap(),
                reference
            );
        }
        for window in [
            IntentWindow {
                nonce: 14,
                ..WINDOW
            },
            IntentWindow {
                valid_from_slot: 18,
                ..WINDOW
            },
            IntentWindow {
                valid_until_slot: 20,
                ..WINDOW
            },
        ] {
            assert_ne!(
                encode_intent(&DOMAIN, window, &action(), &mut scratch).unwrap(),
                reference
            );
        }
        let swapped = [METAS[1], METAS[0]];
        let repeated = [METAS[0], METAS[0]];
        let changed_flags = [InstructionAccount::readonly(&FIRST), METAS[1]];
        for metas in [&swapped[..], &repeated[..], &changed_flags[..], &METAS[..1]] {
            let changed = InstructionView {
                accounts: metas,
                ..action()
            };
            assert_ne!(
                encode_intent(&DOMAIN, WINDOW, &changed, &mut scratch).unwrap(),
                reference
            );
        }
        let changed_target = InstructionView {
            program_id: &other,
            ..action()
        };
        assert_ne!(
            encode_intent(&DOMAIN, WINDOW, &changed_target, &mut scratch).unwrap(),
            reference
        );
        let changed_data = InstructionView {
            data: &[1, 2, 4],
            ..action()
        };
        assert_ne!(
            encode_intent(&DOMAIN, WINDOW, &changed_data, &mut scratch).unwrap(),
            reference
        );
    }

    #[test]
    fn malformed_inputs_refuse_before_touching_scratch() {
        let mut scratch = [0x55u8; 252];
        assert_eq!(
            encode_intent(&DOMAIN, WINDOW, &action(), &mut scratch),
            Err(ProgramError::AccountDataTooSmall)
        );
        assert_eq!(scratch, [0x55; 252]);
        assert_eq!(
            intent_message_len(usize::MAX, 0),
            Err(ProgramError::InvalidArgument)
        );
        assert_eq!(
            intent_message_len(0, usize::MAX),
            Err(ProgramError::InvalidArgument)
        );
        let bad_window = IntentWindow {
            valid_until_slot: 16,
            ..WINDOW
        };
        assert_eq!(
            encode_intent(&DOMAIN, bad_window, &action(), &mut scratch),
            Err(ProgramError::InvalidArgument)
        );
        assert_eq!(scratch, [0x55; 252]);
    }

    #[test]
    fn borrowed_message_matches_encoder_and_rejects_every_changed_byte() {
        let mut encoded = [0u8; 256];
        let message = encode_intent(&DOMAIN, WINDOW, &action(), &mut encoded).unwrap();
        assert_eq!(
            check_intent_message(&DOMAIN, WINDOW, &action(), message),
            Ok(())
        );
        for end in 0..message.len() {
            assert_eq!(
                check_intent_message(&DOMAIN, WINDOW, &action(), &message[..end]),
                Err(ProgramError::InvalidInstructionData)
            );
        }
        let mut changed = [0u8; 256];
        changed[..message.len()].copy_from_slice(message);
        assert_eq!(
            check_intent_message(&DOMAIN, WINDOW, &action(), &changed[..message.len() + 1]),
            Err(ProgramError::InvalidInstructionData)
        );
        for index in 0..message.len() {
            for bit in 0..8 {
                changed[index] ^= 1u8 << bit;
                assert_eq!(
                    check_intent_message(&DOMAIN, WINDOW, &action(), &changed[..message.len()]),
                    Err(ProgramError::InvalidInstructionData),
                    "byte {index}, bit {bit}"
                );
                changed[index] ^= 1u8 << bit;
            }
        }
    }

    #[test]
    fn borrowed_verifier_receives_original_slice_and_preserves_nonce_on_refusal() {
        let mut encoded = [0u8; 256];
        let message = encode_intent(&DOMAIN, WINDOW, &action(), &mut encoded).unwrap();
        let mut nonce = WINDOW.nonce.to_le_bytes();
        let mut changed = [0u8; 256];
        changed[..message.len()].copy_from_slice(message);
        changed[message.len() - 1] ^= 1;
        assert_eq!(
            verify_and_consume_borrowed_intent(
                &DOMAIN,
                WINDOW,
                &action(),
                18,
                &mut nonce,
                &changed[..message.len()],
                |_, _| panic!("mismatched action reached verifier"),
            ),
            Err(ProgramError::InvalidInstructionData)
        );
        assert_eq!(
            verify_and_consume_borrowed_intent(
                &DOMAIN,
                WINDOW,
                &action(),
                18,
                &mut nonce,
                message,
                |_, _| Err(ProgramError::MissingRequiredSignature),
            ),
            Err(ProgramError::MissingRequiredSignature)
        );
        assert_eq!(nonce, WINDOW.nonce.to_le_bytes());
        verify_and_consume_borrowed_intent(
            &DOMAIN,
            WINDOW,
            &action(),
            18,
            &mut nonce,
            message,
            |suite, actual| {
                assert_eq!(suite, DOMAIN.suite);
                assert_eq!(actual.as_ptr(), message.as_ptr());
                assert_eq!(actual.len(), message.len());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(u64::from_le_bytes(nonce), 14);
        assert_eq!(
            verify_and_consume_borrowed_intent(
                &DOMAIN,
                WINDOW,
                &action(),
                18,
                &mut nonce,
                message,
                |_, _| panic!("replay reached verifier"),
            ),
            Err(ProgramError::InvalidInstructionData)
        );
    }

    #[test]
    fn borrowed_message_handles_empty_and_repeated_roles() {
        for (metas, data) in [
            (&METAS[..0], &[][..]),
            (&METAS[..1], &[0u8][..]),
            (&METAS[..], &[0u8, 1, 2][..]),
        ] {
            let action = InstructionView {
                accounts: metas,
                data,
                ..action()
            };
            let mut scratch = [0u8; 256];
            let message = encode_intent(&DOMAIN, WINDOW, &action, &mut scratch).unwrap();
            assert_eq!(
                check_intent_message(&DOMAIN, WINDOW, &action, message),
                Ok(())
            );
        }
        let repeated = [METAS[0], METAS[0]];
        let action = InstructionView {
            accounts: &repeated,
            ..action()
        };
        let mut scratch = [0u8; 256];
        let message = encode_intent(&DOMAIN, WINDOW, &action, &mut scratch).unwrap();
        assert_eq!(
            check_intent_message(&DOMAIN, WINDOW, &action, message),
            Ok(())
        );
        let bad = IntentDomain { suite: 0, ..DOMAIN };
        assert_eq!(
            check_intent_message(&bad, WINDOW, &action, message),
            Err(ProgramError::InvalidArgument)
        );
    }

    const CLASSICAL: RequiredSignature<'static> = RequiredSignature {
        scheme: 1,
        public_key: &[1; 32],
        min_signature_len: 64,
        max_signature_len: 64,
    };
    const QUANTUM: RequiredSignature<'static> = RequiredSignature {
        scheme: 2,
        public_key: &[2; 1312],
        min_signature_len: 2420,
        max_signature_len: 2420,
    };

    #[test]
    fn malformed_signature_sets_are_refused_before_any_backend_work() {
        let classical = [3; 64];
        let quantum = [4; 2420];
        let requirements = [CLASSICAL, QUANTUM];
        for signatures in [
            &[][..],
            &[&classical[..]][..],
            &[&classical[..], &quantum[..2419]][..],
            &[&quantum[..], &classical[..]][..],
            &[&classical[..], &quantum[..], &classical[..]][..],
        ] {
            assert!(verify_required_signatures(
                &requirements,
                signatures,
                b"message",
                |_, _, _, _| panic!("malformed proof reached backend"),
            )
            .is_err());
        }
        for requirement in [
            RequiredSignature {
                scheme: 0,
                ..CLASSICAL
            },
            RequiredSignature {
                public_key: &[],
                ..CLASSICAL
            },
            RequiredSignature {
                min_signature_len: 0,
                ..CLASSICAL
            },
            RequiredSignature {
                min_signature_len: 65,
                ..CLASSICAL
            },
        ] {
            assert_eq!(
                verify_required_signatures(
                    &[requirement],
                    &[&classical],
                    b"message",
                    |_, _, _, _| panic!("invalid policy reached backend"),
                ),
                Err(ProgramError::InvalidArgument)
            );
        }
        assert!(
            verify_required_signatures(&[], &[], b"message", |_, _, _, _| panic!(
                "empty policy reached backend"
            ),)
            .is_err()
        );
    }

    #[test]
    fn hybrid_policy_requires_every_signature_and_consumes_one_nonce() {
        let classical = [3; 64];
        let quantum = [4; 2420];
        let requirements = [CLASSICAL, QUANTUM];
        let signatures = [&classical[..], &quantum[..]];
        let mut scratch = [0u8; 256];
        let message = encode_intent(&DOMAIN, WINDOW, &action(), &mut scratch).unwrap();
        let mut nonce = WINDOW.nonce.to_le_bytes();

        for rejected in [1, 2] {
            let mut seen = 0;
            assert_eq!(
                verify_and_consume_required_intent(
                    &DOMAIN,
                    WINDOW,
                    &action(),
                    18,
                    &mut nonce,
                    message,
                    &requirements,
                    &signatures,
                    |scheme, key, bytes, signature| {
                        seen += 1;
                        assert_eq!(bytes.as_ptr(), message.as_ptr());
                        let index = usize::from(scheme - 1);
                        assert_eq!(key, requirements[index].public_key);
                        assert_eq!(signature.as_ptr(), signatures[index].as_ptr());
                        if scheme == rejected {
                            return Err(ProgramError::MissingRequiredSignature);
                        }
                        Ok(())
                    },
                ),
                Err(ProgramError::MissingRequiredSignature)
            );
            assert_eq!(seen, rejected);
            assert_eq!(nonce, WINDOW.nonce.to_le_bytes());
        }

        let mut seen = 0;
        verify_and_consume_required_intent(
            &DOMAIN,
            WINDOW,
            &action(),
            18,
            &mut nonce,
            message,
            &requirements,
            &signatures,
            |scheme, _, _, _| {
                seen += 1;
                assert_eq!(scheme, seen);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(seen, 2);
        assert_eq!(nonce, 14u64.to_le_bytes());
    }

    #[test]
    fn large_proof_envelope_borrows_the_original_message_and_signatures() {
        let mut canonical = [0u8; 256];
        let message = encode_intent(&DOMAIN, WINDOW, &action(), &mut canonical).unwrap();
        let classical = [3; 64];
        let quantum = [4; 2420];
        let signatures = [&classical[..], &quantum[..]];
        let len = intent_proof_len(message, &signatures).unwrap();
        assert_eq!(len, 2761);

        // The transport fits in account data, even though it cannot fit
        // in one ordinary Solana transaction packet.
        let mut wire = [0u8; 2761];
        let encoded = encode_intent_proof(message, &signatures, &mut wire).unwrap();
        let mut scratch = [&[][..]; 2];
        let proof = decode_intent_proof(encoded, 2, &mut scratch).unwrap();
        assert_eq!(proof.message, message);
        assert_eq!(proof.message.as_ptr(), encoded[16..].as_ptr());
        assert_eq!(proof.signatures, &signatures);
        let first = 16 + message.len() + 4;
        assert_eq!(proof.signatures[0].as_ptr(), encoded[first..].as_ptr());
        assert_eq!(
            proof.signatures[1].as_ptr(),
            encoded[first + 64 + 4..].as_ptr()
        );

        let mut nonce = WINDOW.nonce.to_le_bytes();
        let mut authorization = IntentAuthorization {
            domain: &DOMAIN,
            window: WINDOW,
            current_slot: 18,
            next_nonce: &mut nonce,
            message: proof.message,
            requirements: &[CLASSICAL, QUANTUM],
            signatures: proof.signatures,
        };
        authorization
            .verify_and_consume(&action(), |scheme, _, bytes, signature| {
                assert_eq!(bytes.as_ptr(), proof.message.as_ptr());
                assert_eq!(
                    signature.as_ptr(),
                    proof.signatures[usize::from(scheme - 1)].as_ptr()
                );
                Ok(())
            })
            .unwrap();
        assert_eq!(nonce, 14u64.to_le_bytes());
    }

    #[test]
    fn malformed_proof_envelopes_leave_reference_scratch_untouched() {
        let mut canonical = [0u8; 256];
        let message = encode_intent(&DOMAIN, WINDOW, &action(), &mut canonical).unwrap();
        let signatures = [&[3u8; 4][..], &[4u8; 7][..]];
        let mut wire = [0u8; 288];
        let len = encode_intent_proof(message, &signatures, &mut wire)
            .unwrap()
            .len();
        assert_eq!(len, 288);
        let sentinel: &[u8] = b"unchanged";
        let mut scratch = [sentinel; 2];

        for end in 0..len {
            assert!(decode_intent_proof(&wire[..end], 2, &mut scratch).is_err());
            assert_eq!(scratch, [sentinel; 2]);
        }
        for offset in [0, 8, 12, 14, 16, 16 + message.len(), 16 + message.len() + 8] {
            let mut corrupt = wire;
            corrupt[offset] ^= 0x80;
            let mut local = [sentinel; 2];
            assert!(
                decode_intent_proof(&corrupt, 2, &mut local).is_err(),
                "offset {offset}"
            );
            assert_eq!(local, [sentinel; 2]);
        }
        let mut extended = [0u8; 289];
        extended[..len].copy_from_slice(&wire);
        assert!(decode_intent_proof(&extended, 2, &mut scratch).is_err());
        assert!(decode_intent_proof(&wire, 1, &mut scratch).is_err());
        assert!(decode_intent_proof(&wire, 2, &mut scratch[..1]).is_err());
        assert_eq!(scratch, [sentinel; 2]);

        let mut too_small = [0x55; 287];
        assert_eq!(
            encode_intent_proof(message, &signatures, &mut too_small),
            Err(ProgramError::AccountDataTooSmall)
        );
        assert_eq!(too_small, [0x55; 287]);
    }

    #[test]
    fn nonce_advances_only_on_backend_success() {
        let mut nonce = WINDOW.nonce.to_le_bytes();
        let mut scratch = [0u8; 256];
        for slot in [16, 20] {
            assert_eq!(
                verify_and_consume_intent(
                    &DOMAIN,
                    WINDOW,
                    &action(),
                    slot,
                    &mut nonce,
                    &mut scratch,
                    |_, _| { panic!("expired or premature intent reached verifier") }
                ),
                Err(ProgramError::InvalidInstructionData)
            );
        }
        assert_eq!(
            verify_and_consume_intent(
                &DOMAIN,
                WINDOW,
                &action(),
                18,
                &mut nonce,
                &mut scratch,
                |_, _| { Err(ProgramError::MissingRequiredSignature) }
            ),
            Err(ProgramError::MissingRequiredSignature)
        );
        assert_eq!(u64::from_le_bytes(nonce), 13);

        // This closure exercises the backend contract, not cryptography.
        let mut signed = [0u8; 256];
        let expected = encode_intent(&DOMAIN, WINDOW, &action(), &mut signed).unwrap();
        verify_and_consume_intent(
            &DOMAIN,
            WINDOW,
            &action(),
            18,
            &mut nonce,
            &mut scratch,
            |suite, message| {
                assert_eq!(suite, DOMAIN.suite);
                assert_eq!(message, expected);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(u64::from_le_bytes(nonce), 14);
        assert_eq!(
            verify_and_consume_intent(
                &DOMAIN,
                WINDOW,
                &action(),
                18,
                &mut nonce,
                &mut scratch,
                |_, _| { panic!("replay reached verifier") }
            ),
            Err(ProgramError::InvalidInstructionData)
        );

        let mut exhausted = u64::MAX.to_le_bytes();
        let last = IntentWindow {
            nonce: u64::MAX,
            ..WINDOW
        };
        assert_eq!(
            verify_and_consume_intent(
                &DOMAIN,
                last,
                &action(),
                18,
                &mut exhausted,
                &mut scratch,
                |_, _| { panic!("exhausted nonce reached verifier") }
            ),
            Err(ProgramError::ArithmeticOverflow)
        );
    }
}
