//! Account-backed intent policies with monotonic key generations.

use super::{
    check_intent_message, next_intent_nonce, take_bytes, take_u32, IntentDomain, IntentProof,
    IntentWindow, RequiredSignature,
};
use crate::{
    AccountView, Address, InstructionAccount, InstructionView, ProgramError, ProgramResult, RefMut,
};

const STATE_TAG: &[u8; 8] = b"HOPAUT01";
const POLICY_TAG: &[u8; 8] = b"HOPPOL01";
const ROTATE_TAG: &[u8; 8] = b"HOPROT01";
const STATE_HEADER: usize = 32;
const POLICY_HEADER: usize = 12;
const NONCE_OFFSET: usize = 16;

#[inline(always)]
fn invalid(_: ProgramError) -> ProgramError {
    ProgramError::InvalidAccountData
}

#[inline(always)]
fn take_u16(data: &[u8]) -> Result<(u16, &[u8]), ProgramError> {
    let (head, rest) = take_bytes(data, 2).map_err(invalid)?;
    Ok((
        u16::from_le_bytes(
            head.try_into()
                .map_err(|_| ProgramError::InvalidAccountData)?,
        ),
        rest,
    ))
}

#[inline(always)]
fn take_u64(data: &[u8]) -> Result<(u64, &[u8]), ProgramError> {
    let (head, rest) = take_bytes(data, 8).map_err(invalid)?;
    Ok((
        u64::from_le_bytes(
            head.try_into()
                .map_err(|_| ProgramError::InvalidAccountData)?,
        ),
        rest,
    ))
}

fn take_requirement(data: &[u8]) -> Result<(RequiredSignature<'_>, &[u8]), ProgramError> {
    let (scheme, rest) = take_u16(data)?;
    let (reserved, rest) = take_u16(rest)?;
    let (min, rest) = take_u32(rest).map_err(invalid)?;
    let (max, rest) = take_u32(rest).map_err(invalid)?;
    let (len, rest) = take_u32(rest).map_err(invalid)?;
    if scheme == 0 || reserved != 0 || min == 0 || min > max || len == 0 {
        return Err(ProgramError::InvalidAccountData);
    }
    let (key, rest) = take_bytes(rest, len as usize).map_err(invalid)?;
    Ok((
        RequiredSignature {
            scheme,
            public_key: key,
            min_signature_len: min,
            max_signature_len: max,
        },
        rest,
    ))
}

/// Canonical borrowed key policy.
///
/// Wire format: tag HOPPOL01, suite u16, count u16, then exactly count
/// ordered records (scheme u16, zero u16, minimum signature size u32,
/// maximum signature size u32, key length u32, key bytes). Integers are LE.
/// Scheme IDs and their encodings are selected by the application's
/// trusted verifier registry. This parser checks framing, not cryptography.
#[derive(Clone, Copy)]
pub struct AuthorityPolicy<'a> {
    encoded: &'a [u8],
    records: &'a [u8],
    suite: u16,
    count: u16,
}

impl<'a> AuthorityPolicy<'a> {
    /// Check the complete policy before exposing any keys.
    pub fn parse(encoded: &'a [u8]) -> Result<Self, ProgramError> {
        let rest = encoded
            .strip_prefix(POLICY_TAG)
            .ok_or(ProgramError::InvalidAccountData)?;
        let (suite, rest) = take_u16(rest)?;
        let (count, records) = take_u16(rest)?;
        if suite == 0 || count == 0 {
            return Err(ProgramError::InvalidAccountData);
        }
        let mut tail = records;
        for _ in 0..count {
            (_, tail) = take_requirement(tail)?;
        }
        if !tail.is_empty() {
            return Err(ProgramError::InvalidAccountData);
        }
        Ok(Self {
            encoded,
            records,
            suite,
            count,
        })
    }

    pub const fn suite(&self) -> u16 {
        self.suite
    }

    pub const fn signature_count(&self) -> usize {
        self.count as usize
    }

    pub const fn encoded(&self) -> &'a [u8] {
        self.encoded
    }

    /// Visit the exact ordered key records without allocating a key list.
    pub fn for_each_requirement(
        &self,
        mut visit: impl FnMut(RequiredSignature<'a>) -> ProgramResult,
    ) -> ProgramResult {
        let mut tail = self.records;
        for _ in 0..self.count {
            let (requirement, rest) = take_requirement(tail)?;
            visit(requirement)?;
            tail = rest;
        }
        Ok(())
    }

    fn verify(
        &self,
        proof: &IntentProof<'_, '_>,
        mut backend: impl FnMut(u16, &[u8], &[u8], &[u8]) -> ProgramResult,
    ) -> ProgramResult {
        if proof.signatures.len() != self.signature_count() {
            return Err(ProgramError::InvalidInstructionData);
        }
        let mut signatures = proof.signatures.iter();
        self.for_each_requirement(|requirement| {
            let signature = signatures
                .next()
                .ok_or(ProgramError::InvalidInstructionData)?;
            let len =
                u32::try_from(signature.len()).map_err(|_| ProgramError::InvalidInstructionData)?;
            if len < requirement.min_signature_len || len > requirement.max_signature_len {
                return Err(ProgramError::InvalidInstructionData);
            }
            Ok(())
        })?;
        let mut signatures = proof.signatures.iter();
        self.for_each_requirement(|requirement| {
            let signature = signatures
                .next()
                .ok_or(ProgramError::InvalidInstructionData)?;
            backend(
                requirement.scheme,
                requirement.public_key,
                proof.message,
                signature,
            )
        })
    }
}

#[derive(Clone, Copy)]
struct State {
    epoch: u64,
    nonce: u64,
    policy_len: usize,
    suite: u16,
    count: u16,
}

impl State {
    fn with_policy(epoch: u64, nonce: u64, policy: AuthorityPolicy<'_>) -> Self {
        Self {
            epoch,
            nonce,
            policy_len: policy.encoded.len(),
            suite: policy.suite,
            count: policy.count,
        }
    }

    // The authority's exclusive guard keeps these validated ranges and
    // key records stable. Rotation replaces the state together with the
    // bytes; advancing a nonce does not change the policy.
    fn policy<'a>(&self, bytes: &'a [u8]) -> Result<AuthorityPolicy<'a>, ProgramError> {
        let encoded = bytes
            .get(STATE_HEADER..)
            .and_then(|body| body.get(..self.policy_len))
            .ok_or(ProgramError::InvalidAccountData)?;
        let records = encoded
            .get(POLICY_HEADER..)
            .ok_or(ProgramError::InvalidAccountData)?;
        Ok(AuthorityPolicy {
            encoded,
            records,
            suite: self.suite,
            count: self.count,
        })
    }
}

fn read_state(bytes: &[u8]) -> Result<State, ProgramError> {
    let rest = bytes
        .strip_prefix(STATE_TAG)
        .ok_or(ProgramError::InvalidAccountData)?;
    let (epoch, rest) = take_u64(rest)?;
    let (nonce, rest) = take_u64(rest)?;
    let (len, rest) = take_u32(rest).map_err(invalid)?;
    let (reserved, rest) = take_u32(rest).map_err(invalid)?;
    if epoch == 0 || reserved != 0 {
        return Err(ProgramError::InvalidAccountData);
    }
    let (encoded, _) = take_bytes(rest, len as usize).map_err(invalid)?;
    Ok(State::with_policy(
        epoch,
        nonce,
        AuthorityPolicy::parse(encoded)?,
    ))
}

fn check_capacity(bytes: &[u8], policy: AuthorityPolicy<'_>) -> ProgramResult {
    u32::try_from(policy.encoded.len()).map_err(|_| ProgramError::InvalidArgument)?;
    if STATE_HEADER
        .checked_add(policy.encoded.len())
        .ok_or(ProgramError::InvalidArgument)?
        > bytes.len()
    {
        return Err(ProgramError::AccountDataTooSmall);
    }
    Ok(())
}

fn write_state(
    bytes: &mut [u8],
    epoch: u64,
    nonce: u64,
    policy: AuthorityPolicy<'_>,
    old_len: usize,
) -> ProgramResult {
    check_capacity(bytes, policy)?;
    let (header, body) = bytes
        .split_at_mut_checked(STATE_HEADER)
        .ok_or(ProgramError::AccountDataTooSmall)?;
    let new_len = policy.encoded.len();
    // Resolve every range before changing the account. The unused suffix
    // is not part of the policy; clear retired key bytes on a shrink.
    let header: &mut [u8; STATE_HEADER] = header
        .try_into()
        .map_err(|_| ProgramError::InvalidAccountData)?;
    if old_len > body.len() {
        return Err(ProgramError::InvalidAccountData);
    }
    let (target, spare) = body
        .split_at_mut_checked(new_len)
        .ok_or(ProgramError::AccountDataTooSmall)?;
    if old_len > new_len {
        spare
            .get_mut(..old_len - new_len)
            .ok_or(ProgramError::InvalidAccountData)?
            .fill(0);
    }
    header[..8].copy_from_slice(STATE_TAG);
    header[8..16].copy_from_slice(&epoch.to_le_bytes());
    header[16..24].copy_from_slice(&nonce.to_le_bytes());
    header[24..28].copy_from_slice(&(new_len as u32).to_le_bytes());
    header[28..32].fill(0);
    target.copy_from_slice(policy.encoded);
    Ok(())
}

fn set_nonce(bytes: &mut [u8], nonce: u64) -> ProgramResult {
    bytes
        .get_mut(NONCE_OFFSET..NONCE_OFFSET + 8)
        .ok_or(ProgramError::InvalidAccountData)?
        .copy_from_slice(&nonce.to_le_bytes());
    Ok(())
}

/// A dedicated authority account held exclusively for authorization.
///
/// The expected account address, owning program ID and deployment ID
/// must come from trusted application configuration or validated account
/// relationships. The account's policy, epoch and replay counter are
/// never taken from the proof. Ordinary account-data write permissions
/// and borrow checks remain in force.
///
/// State wire: tag HOPAUT01, epoch u64, next nonce u64, policy length u32,
/// zero u32, then the canonical policy and unused capacity. The unused
/// capacity is not interpreted. Do not close/recreate this account with
/// a previously used epoch and nonce space.
pub struct AuthorityAccount<'a> {
    bytes: RefMut<'a, [u8]>,
    address: Address,
    owner: Address,
    state: State,
}

impl<'a> AuthorityAccount<'a> {
    /// Initialize a dedicated, zeroed account. The application must
    /// authenticate this operation, select a fresh initial epoch, and
    /// validate the policy's algorithms and public keys before calling.
    pub fn initialize(
        account: &'a AccountView<'_>,
        expected_address: &Address,
        owner: &Address,
        initial_epoch: u64,
        policy: AuthorityPolicy<'_>,
    ) -> ProgramResult {
        if account.address() != expected_address {
            return Err(ProgramError::IncorrectAuthority);
        }
        account.check_owned_by(owner)?;
        account.check_writable()?;
        let mut bytes = account.try_borrow_mut()?;
        if initial_epoch == 0 {
            return Err(ProgramError::InvalidArgument);
        }
        check_capacity(&bytes, policy)?;
        if bytes.iter().any(|&byte| byte != 0) {
            return Err(ProgramError::AccountAlreadyInitialized);
        }
        write_state(&mut bytes, initial_epoch, 0, policy, 0)
    }

    /// Acquire the authority's live, exclusive account-data guard.
    pub fn load(
        account: &'a AccountView<'_>,
        expected_address: &Address,
        owner: &Address,
    ) -> Result<Self, ProgramError> {
        if account.address() != expected_address {
            return Err(ProgramError::IncorrectAuthority);
        }
        account.check_owned_by(owner)?;
        account.check_writable()?;
        let bytes = account.try_borrow_mut()?;
        let state = read_state(&bytes)?;
        Ok(Self {
            bytes,
            address: *expected_address,
            owner: *owner,
            state,
        })
    }

    pub fn policy(&self) -> Result<AuthorityPolicy<'_>, ProgramError> {
        self.state.policy(&self.bytes)
    }

    pub fn epoch_and_nonce(&self) -> Result<(u64, u64), ProgramError> {
        Ok((self.state.epoch, self.state.nonce))
    }

    #[inline(always)]
    fn advance_nonce(&mut self, nonce: u64) -> ProgramResult {
        set_nonce(&mut self.bytes, nonce)?;
        self.state.nonce = nonce;
        Ok(())
    }

    fn verified_next(
        &self,
        deployment: &[u8; 32],
        window: IntentWindow,
        action: &InstructionView<'_, '_, '_, '_>,
        proof: &IntentProof<'_, '_>,
        backend: impl FnMut(u16, &[u8], &[u8], &[u8]) -> ProgramResult,
    ) -> Result<(u64, u64), ProgramError> {
        let state = self.state;
        let policy = self.policy()?;
        let slot = hopper_native::sysvar::get_clock()
            .map_err(ProgramError::from)?
            .slot;
        let next = next_intent_nonce(window, slot, &state.nonce.to_le_bytes())?;
        let domain = IntentDomain {
            deployment,
            authorizing_program: &self.owner,
            authority_account: &self.address,
            suite: state.suite,
            key_epoch: state.epoch,
        };
        check_intent_message(&domain, window, action, proof.message)?;
        policy.verify(proof, backend)?;
        Ok((state.nonce, next))
    }

    /// Verify and consume an authorization using the persisted policy.
    /// Execute the exact action and propagate subsequent failures so the
    /// transaction rolls back. The backend must be trusted and perform no
    /// unrelated state changes.
    pub fn consume(
        &mut self,
        deployment: &[u8; 32],
        window: IntentWindow,
        action: &InstructionView<'_, '_, '_, '_>,
        proof: &IntentProof<'_, '_>,
        backend: impl FnMut(u16, &[u8], &[u8], &[u8]) -> ProgramResult,
    ) -> ProgramResult {
        let (_, next) = self.verified_next(deployment, window, action, proof, backend)?;
        self.advance_nonce(next)
    }

    // Only the framework's exact-action dispatchers use this path. The
    // authority remains exclusively held across the call, so neither a
    // callee nor a second authorization can observe a stale nonce.
    pub(crate) fn execute(
        &mut self,
        deployment: &[u8; 32],
        window: IntentWindow,
        action: &InstructionView<'_, '_, '_, '_>,
        proof: &IntentProof<'_, '_>,
        backend: impl FnMut(u16, &[u8], &[u8], &[u8]) -> ProgramResult,
        dispatch: impl FnOnce() -> ProgramResult,
    ) -> ProgramResult {
        let (previous, next) = self.verified_next(deployment, window, action, proof, backend)?;
        self.advance_nonce(next)?;
        let result = dispatch();
        if result.is_err() {
            self.advance_nonce(previous)?;
        }
        result
    }

    /// Rotate to a new policy under every signature of the old one.
    ///
    /// Sign a self-targeted action with exactly one writable unsigned
    /// meta, this authority account, and data HOPROT01 || new policy.
    /// The caller supplies the new policy's complete wire bytes in that
    /// action data. The new policy must fit the existing allocation.
    /// Validate candidate algorithms, keys and any downgrade restrictions
    /// in `validate_new`; proof of possession of new keys, if required by
    /// the application, is also its responsibility. There is no implicit
    /// fallback to a classical-only policy. The old epoch and nonce never
    /// repeat: each successful rotation advances both.
    pub fn rotate(
        &mut self,
        deployment: &[u8; 32],
        window: IntentWindow,
        rotation_data: &[u8],
        proof: &IntentProof<'_, '_>,
        backend: impl FnMut(u16, &[u8], &[u8], &[u8]) -> ProgramResult,
        validate_new: impl FnOnce(AuthorityPolicy<'_>) -> ProgramResult,
    ) -> ProgramResult {
        let encoded = rotation_data
            .strip_prefix(ROTATE_TAG)
            .ok_or(ProgramError::InvalidInstructionData)?;
        let policy = AuthorityPolicy::parse(encoded)?;
        check_capacity(&self.bytes, policy)?;
        let epoch = self
            .state
            .epoch
            .checked_add(1)
            .ok_or(ProgramError::ArithmeticOverflow)?;
        let old_len = self.state.policy_len;
        let metas = [InstructionAccount::writable(&self.address)];
        let action = InstructionView {
            program_id: &self.owner,
            accounts: &metas,
            data: rotation_data,
        };
        let (_, next) = self.verified_next(deployment, window, &action, proof, backend)?;
        validate_new(policy)?;
        write_state(&mut self.bytes, epoch, next, policy, old_len)?;
        self.state = State::with_policy(epoch, next, policy);
        Ok(())
    }
}
