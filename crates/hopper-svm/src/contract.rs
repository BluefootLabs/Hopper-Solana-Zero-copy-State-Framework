//! Deterministic rejection probes and snapshot effect checks for known-good
//! Hopper instructions. Uses the same manifest and write policy as codegen.

use crate::{AccountFixture, HopperSvm, ProcessInstruction, ProcessResult};
use hopper_runtime::{
    diagnostics::{self, ValidationFailure},
    write_policy::{LamportPolicy, WritePolicy},
    Address, ProgramError,
};
use hopper_schema::{
    accounts::AccountLifecycle, ArgEncoding, InstructionDescriptor, ProgramManifest,
};

/// A known-good invocation. Instruction names select the complete
/// discriminator, not just the first byte.
pub struct ContractCase<'a> {
    pub manifest: &'a ProgramManifest,
    pub instruction: &'a str,
    pub program_id: Address,
    pub accounts: &'a [AccountFixture],
    pub data: &'a [u8],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContractError {
    InvalidFixture(&'static str),
    BaselineRejected {
        error: ProgramError,
        failures: Vec<ValidationFailure>,
    },
    BaselinePanicked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mutation {
    RemoveSigner(usize),
    RemoveWritable(usize),
    ReplaceOwner(usize),
    ReplaceAddress(usize),
    FlipLayoutByte { slot: usize, offset: usize },
    TruncateLayout { slot: usize, len: usize },
    OmitOptional(usize),
    Alias { slot: usize, other: usize },
    TruncateAccounts(usize),
    TruncateInstruction,
    UnknownDiscriminator(u8),
    RemainingOverflow(usize),
}

/// Review mutations may change several predicates, exercise optional
/// business logic, or create a state that the real runtime cannot produce.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expectation {
    Reject,
    Review,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Probe {
    pub mutation: Mutation,
    pub expectation: Expectation,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeInput {
    pub accounts: Vec<AccountFixture>,
    pub data: Vec<u8>,
}

impl Probe {
    /// Reconstruct this probe from the original fixture, without randomness.
    pub fn materialize(&self, case: &ContractCase<'_>) -> Result<ProbeInput, ContractError> {
        let mut accounts = normalized(case.accounts)?;
        let mut data = case.data.to_vec();
        let invalid = ContractError::InvalidFixture("mutation does not fit fixture");
        match self.mutation {
            Mutation::RemoveSigner(slot) | Mutation::RemoveWritable(slot) => {
                let key = accounts.get(slot).ok_or(invalid.clone())?.address;
                for account in accounts.iter_mut().filter(|account| account.address == key) {
                    if matches!(self.mutation, Mutation::RemoveSigner(_)) {
                        account.is_signer = false;
                    } else {
                        account.is_writable = false;
                    }
                }
            }
            Mutation::ReplaceOwner(slot) => {
                let owner = fresh_address(case.program_id, &accounts)?;
                let account = accounts.get_mut(slot).ok_or(invalid)?;
                account.owner = owner;
            }
            Mutation::ReplaceAddress(slot) => {
                let replacement = fresh_address(case.program_id, &accounts)?;
                accounts.get_mut(slot).ok_or(invalid)?.address = replacement;
            }
            Mutation::FlipLayoutByte { slot, offset } => {
                *accounts
                    .get_mut(slot)
                    .and_then(|a| a.data.get_mut(offset))
                    .ok_or(invalid)? ^= 0x80;
            }
            Mutation::TruncateLayout { slot, len } => {
                let account = accounts.get_mut(slot).ok_or(invalid.clone())?;
                if len >= account.data.len() {
                    return Err(invalid);
                }
                account.data.truncate(len);
            }
            Mutation::OmitOptional(slot) => {
                let sentinel = accounts
                    .iter()
                    .find(|a| a.address == case.program_id)
                    .cloned()
                    .unwrap_or_else(|| {
                        AccountFixture::new(case.program_id, Address::default(), 1, 0).executable()
                    });
                *accounts.get_mut(slot).ok_or(invalid)? = sentinel;
            }
            Mutation::Alias { slot, other } => {
                let source = accounts.get(other).ok_or(invalid.clone())?.clone();
                let target = accounts.get_mut(slot).ok_or(invalid)?;
                let signer = target.is_signer || source.is_signer;
                let writable = target.is_writable || source.is_writable;
                *target = source;
                target.is_signer = signer;
                target.is_writable = writable;
            }
            Mutation::TruncateAccounts(len) => {
                if len >= accounts.len() {
                    return Err(invalid);
                }
                accounts.truncate(len);
            }
            Mutation::TruncateInstruction => {
                data.pop().ok_or(invalid)?;
            }
            Mutation::UnknownDiscriminator(byte) => {
                *data.first_mut().ok_or(invalid)? = byte;
            }
            Mutation::RemainingOverflow(len) => {
                if len <= accounts.len() || len > hopper_native::MAX_TX_ACCOUNTS {
                    return Err(invalid);
                }
                while accounts.len() < len {
                    let key = fresh_address(case.program_id, &accounts)?;
                    accounts.push(AccountFixture::new(key, Address::default(), 1, 0));
                }
            }
        }
        Ok(ProbeInput {
            accounts: normalized(&accounts)?,
            data,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EffectViolation {
    SnapshotShape,
    AddressChanged(usize),
    ReadOnlyChanged(usize),
    LamportsOutsidePolicy(usize),
    TransitionOutsidePolicy(usize),
    ByteOutsidePolicy { slot: usize, offset: usize },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProbeOutcome {
    RejectedClean(ProgramError),
    RejectedWithChanges(ProgramError),
    Accepted,
    Panicked,
    InvalidFixture,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeResult {
    pub probe: Probe,
    pub outcome: ProbeOutcome,
    /// Generated field failures observed in this execution. An empty list
    /// is not evidence of which validation stage rejected an instruction.
    pub validation_failures: Vec<ValidationFailure>,
    /// Present for successful executions of the original instruction data.
    pub effects: Option<Vec<EffectViolation>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoverageGap {
    pub slot: Option<usize>,
    pub reason: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContractReport {
    pub baseline_effects: Vec<EffectViolation>,
    pub baseline_failures: Vec<ValidationFailure>,
    pub probes: Vec<ProbeResult>,
    pub gaps: Vec<CoverageGap>,
}

impl ContractReport {
    /// Review cases may succeed or cleanly reject; strict rejection cases
    /// must reject. Panics, partial host writes, malformed fixtures and
    /// observed policy escapes never count as passing.
    pub fn passed(&self) -> bool {
        self.baseline_effects.is_empty()
            && self.probes.iter().all(|result| {
                let outcome_ok = match result.outcome {
                    ProbeOutcome::RejectedClean(_) => true,
                    ProbeOutcome::Accepted => result.probe.expectation == Expectation::Review,
                    _ => false,
                };
                outcome_ok && result.effects.as_ref().is_none_or(Vec::is_empty)
            })
    }
}

fn normalized(input: &[AccountFixture]) -> Result<Vec<AccountFixture>, ContractError> {
    if input.len() > hopper_native::MAX_TX_ACCOUNTS {
        return Err(ContractError::InvalidFixture("too many account slots"));
    }
    let mut output = input.to_vec();
    for account in &mut output {
        if account.data.len() > 10 * 1024 * 1024 {
            return Err(ContractError::InvalidFixture(
                "account exceeds maximum data size",
            ));
        }
        for alias in input
            .iter()
            .filter(|alias| alias.address == account.address)
        {
            if alias.owner != account.owner
                || alias.lamports != account.lamports
                || alias.data != account.data
                || alias.executable != account.executable
            {
                return Err(ContractError::InvalidFixture("conflicting alias state"));
            }
            account.is_signer |= alias.is_signer;
            account.is_writable |= alias.is_writable;
        }
    }
    Ok(output)
}

fn fresh_address(program: Address, accounts: &[AccountFixture]) -> Result<Address, ContractError> {
    for nonce in 0..=accounts.len() + 1 {
        let mut bytes = [0xa5; 32];
        bytes[..8].copy_from_slice(&(nonce as u64).to_le_bytes());
        let candidate = Address::new_from_array(bytes);
        if candidate != program
            && accounts
                .iter()
                .all(|a| a.address != candidate && a.owner != candidate)
        {
            return Ok(candidate);
        }
    }
    // Owners can occupy as many candidates as addresses; search the rest.
    for nonce in accounts.len() + 2..=accounts.len() * 2 + 2 {
        let mut bytes = [0xa5; 32];
        bytes[..8].copy_from_slice(&(nonce as u64).to_le_bytes());
        let candidate = Address::new_from_array(bytes);
        if candidate != program
            && accounts
                .iter()
                .all(|a| a.address != candidate && a.owner != candidate)
        {
            return Ok(candidate);
        }
    }
    Err(ContractError::InvalidFixture(
        "no distinct synthetic address",
    ))
}

/// Decode selectors from the actual instruction bytes. The selector index
/// is an index in the policy's selector array, not in the handler arguments.
fn selectors(ix: &InstructionDescriptor, data: &[u8]) -> Result<Vec<u32>, ContractError> {
    let invalid = ContractError::InvalidFixture("instruction bytes do not match manifest");
    let mut rest = data.strip_prefix(ix.discriminator).ok_or(invalid.clone())?;
    let mut fields = Vec::with_capacity(ix.args.len());
    for arg in ix.args {
        let size = match arg.encoding {
            ArgEncoding::Fixed => usize::from(arg.size),
            ArgEncoding::BoundedVec {
                max_len,
                element_size,
            } => {
                let count = u16::from_le_bytes(
                    rest.get(..2)
                        .ok_or(invalid.clone())?
                        .try_into()
                        .map_err(|_| invalid.clone())?,
                );
                if count > max_len {
                    return Err(invalid);
                }
                2usize
                    .checked_add(
                        usize::from(count)
                            .checked_mul(usize::from(element_size))
                            .ok_or(invalid.clone())?,
                    )
                    .ok_or(invalid.clone())?
            }
            ArgEncoding::BoundedString { max_len } => {
                let len = u16::from_le_bytes(
                    rest.get(..2)
                        .ok_or(invalid.clone())?
                        .try_into()
                        .map_err(|_| invalid.clone())?,
                );
                if len > max_len {
                    return Err(invalid);
                }
                2 + usize::from(len)
            }
            // Everything that is left, whatever its length.
            ArgEncoding::Rest => rest.len(),
        };
        let (field, tail) = rest.split_at_checked(size).ok_or(invalid.clone())?;
        fields.push((arg, field));
        rest = tail;
    }
    if !rest.is_empty() {
        return Err(invalid);
    }

    let count = ix
        .parametric_write_ranges
        .iter()
        .map(|rule| usize::from(rule.argument_index) + 1)
        .max()
        .unwrap_or(0);
    if count > hopper_runtime::write_policy::AMBIENT_GATE_ARG_CAPACITY {
        return Err(ContractError::InvalidFixture("too many policy selectors"));
    }
    let mut values = vec![None; count];
    for rule in ix.parametric_write_ranges {
        let (arg, bytes) = fields
            .iter()
            .find(|(arg, _)| arg.name == rule.argument_name)
            .ok_or(ContractError::InvalidFixture(
                "missing policy selector argument",
            ))?;
        // The integer the argument's type declares or the handler spells,
        // so a selector behind a type alias is read like any other.
        let value = match (arg.scalar(), *bytes) {
            (Some(hopper_schema::Scalar::U8), [a]) => u32::from(*a),
            (Some(hopper_schema::Scalar::U16), [a, b]) => u32::from(u16::from_le_bytes([*a, *b])),
            (Some(hopper_schema::Scalar::U32), [a, b, c, d]) => {
                u32::from_le_bytes([*a, *b, *c, *d])
            }
            _ => return Err(ContractError::InvalidFixture("unsupported selector type")),
        };
        let entry = &mut values[usize::from(rule.argument_index)];
        if entry.is_some_and(|old| old != value) {
            return Err(ContractError::InvalidFixture("conflicting policy selector"));
        }
        *entry = Some(value);
    }
    values
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or(ContractError::InvalidFixture("incomplete policy selectors"))
}

/// Compare final snapshots to the declared account policy. Duplicate
/// account roles contribute the union of their authorized bytes. A length
/// transition permits zero-filled growth and removal of the truncated
/// region; nonzero appended bytes must also be authorized.
pub fn audit_effects(
    ix: &InstructionDescriptor,
    args: &[u32],
    before: &[AccountFixture],
    after: &[AccountFixture],
) -> Vec<EffectViolation> {
    let mut violations = Vec::new();
    if before.len() != after.len() {
        return vec![EffectViolation::SnapshotShape];
    }
    let policy = WritePolicy {
        allows: ix.write_ranges,
        parametric: ix.parametric_write_ranges,
        lamports: if ix.mutation_complete && ix.strict_writes {
            LamportPolicy::Declared(ix.lamport_accounts)
        } else {
            LamportPolicy::Undeclared
        },
    };
    for (slot, (old, new)) in before.iter().zip(after).enumerate() {
        if old.address != new.address {
            violations.push(EffectViolation::AddressChanged(slot));
            continue;
        }
        let aliases: Vec<_> = before
            .iter()
            .enumerate()
            .filter(|(_, a)| a.address == old.address)
            .collect();
        if aliases.iter().any(|(i, _)| after[*i] != *new) {
            violations.push(EffectViolation::SnapshotShape);
            continue;
        }
        if aliases[0].0 != slot {
            continue;
        }
        let changed = old.lamports != new.lamports
            || old.data != new.data
            || old.owner != new.owner
            || old.executable != new.executable;
        if changed && !aliases.iter().any(|(_, a)| a.is_writable) {
            violations.push(EffectViolation::ReadOnlyChanged(slot));
        }
        if !ix.strict_writes {
            continue;
        }
        let indices: Vec<u8> = aliases
            .iter()
            .filter_map(|(index, _)| {
                (*index < ix.accounts.len())
                    .then(|| u8::try_from(*index).ok())
                    .flatten()
            })
            .collect();
        if ix.mutation_complete
            && old.lamports != new.lamports
            && !indices.iter().any(|&i| policy.allows_lamport_mutation(i))
        {
            violations.push(EffectViolation::LamportsOutsidePolicy(slot));
        }
        if (old.data.len() != new.data.len()
            || old.owner != new.owner
            || old.executable != new.executable)
            && !indices.iter().any(|&i| policy.allows_any_account_write(i))
        {
            violations.push(EffectViolation::TransitionOutsidePolicy(slot));
        }
        for (offset, byte) in new.data.iter().enumerate() {
            if *byte == old.data.get(offset).copied().unwrap_or(0) {
                continue;
            }
            let authorized = u32::try_from(offset).ok().is_some_and(|offset| {
                indices.iter().any(|&i| {
                    policy
                        .first_unauthorized_byte_with_args(i, offset, 1, args)
                        .is_none()
                })
            });
            if !authorized {
                violations.push(EffectViolation::ByteOutsidePolicy { slot, offset });
                break;
            }
        }
    }
    violations
}

fn plan(
    case: &ContractCase<'_>,
    ix: &InstructionDescriptor,
    accounts: &[AccountFixture],
) -> Result<(Vec<Probe>, Vec<CoverageGap>), ContractError> {
    let ctx = case
        .manifest
        .instruction_context(ix)
        .ok_or(ContractError::InvalidFixture(
            "no unambiguous context for instruction",
        ))?;
    let mut probes = Vec::new();
    let mut gaps = Vec::new();
    if ctx.strict_writes != ix.strict_writes
        || ctx.mutation_complete != ix.mutation_complete
        || ctx.write_ranges != ix.write_ranges
        || ctx.parametric_write_ranges != ix.parametric_write_ranges
        || ctx.lamport_accounts != ix.lamport_accounts
    {
        return Err(ContractError::InvalidFixture(
            "instruction and context policies disagree",
        ));
    }
    let mut push = |mutation, expectation| {
        probes.push(Probe {
            mutation,
            expectation,
        })
    };
    let required = ctx
        .accounts
        .iter()
        .rposition(|role| !role.optional)
        .map_or(0, |i| i + 1);
    if accounts.len() < required {
        return Err(ContractError::InvalidFixture("missing required slots"));
    }
    if required > 0 {
        push(
            Mutation::TruncateAccounts(required - 1),
            Expectation::Reject,
        );
    }
    if !case.data.is_empty() {
        let shorter = &case.data[..case.data.len() - 1];
        if !case
            .manifest
            .instructions
            .iter()
            .any(|other| other.name != ix.name && shorter.starts_with(other.discriminator))
        {
            push(Mutation::TruncateInstruction, Expectation::Reject);
        }
    }
    if let Some(byte) = (0..=254u8).find(|byte| {
        !case
            .manifest
            .instructions
            .iter()
            .any(|other| other.discriminator.first() == Some(byte))
    }) {
        push(Mutation::UnknownDiscriminator(byte), Expectation::Reject);
    }
    if let Some(remaining) = ix.remaining_accounts {
        let len = ix.accounts.len() + usize::from(remaining.max) + 1;
        if len <= hopper_native::MAX_TX_ACCOUNTS && len > accounts.len() {
            push(Mutation::RemainingOverflow(len), Expectation::Reject);
        } else {
            gaps.push(CoverageGap {
                slot: None,
                reason: "remaining overflow cannot fit the loader limit",
            });
        }
    }
    for (slot, role) in ctx.accounts.iter().enumerate() {
        let Some(account) = accounts.get(slot) else {
            continue;
        };
        if role.optional && account.address == case.program_id {
            continue;
        }
        if role.signer
            && account.is_signer
            && !ctx.accounts[..slot]
                .iter()
                .enumerate()
                .any(|(i, prior)| prior.signer && accounts[i].address == account.address)
        {
            push(Mutation::RemoveSigner(slot), Expectation::Reject);
        }
        if role.writable
            && ix.effective_writable(slot, true)
            && account.is_writable
            && !ctx.accounts[..slot].iter().enumerate().any(|(i, prior)| {
                prior.writable
                    && ix.effective_writable(i, true)
                    && accounts[i].address == account.address
            })
        {
            push(Mutation::RemoveWritable(slot), Expectation::Reject);
        }
        if role.optional {
            push(Mutation::OmitOptional(slot), Expectation::Review);
        }
        if accounts
            .iter()
            .filter(|a| a.address == account.address)
            .count()
            != 1
        {
            gaps.push(CoverageGap {
                slot: Some(slot),
                reason: "identity mutations on aliased accounts are not isolated",
            });
            continue;
        }
        if !role.expected_address.is_empty() || !role.seeds.is_empty() {
            push(Mutation::ReplaceAddress(slot), Expectation::Review);
        }
        if !role.expected_owner.is_empty() || !role.layout_ref.is_empty() {
            push(Mutation::ReplaceOwner(slot), Expectation::Review);
        }
        // Lifecycle and migration paths can deliberately accept other
        // initial layouts. Only probe an existing matching layout.
        if role.lifecycle == AccountLifecycle::Existing && !role.layout_ref.is_empty() {
            let mut layouts = case.manifest.layouts.iter().filter(|layout| {
                layout.name == role.layout_ref
                    && account.data.first() == Some(&layout.disc)
                    && account.data.len() >= layout.total_size
                    && (!layout.is_headered()
                        || (account.data.get(1) == Some(&layout.version)
                            && account.data.get(4..12) == Some(layout.layout_id.as_slice())))
            });
            if let Some(layout) = layouts.next().filter(|_| layouts.next().is_none()) {
                // Alternate layout acceptance is not fully described by the
                // manifest, so header corruptions remain review probes.
                push(
                    Mutation::FlipLayoutByte { slot, offset: 0 },
                    Expectation::Review,
                );
                if layout.is_headered() {
                    push(
                        Mutation::FlipLayoutByte { slot, offset: 1 },
                        Expectation::Review,
                    );
                    push(
                        Mutation::FlipLayoutByte { slot, offset: 4 },
                        Expectation::Review,
                    );
                }
                if layout.total_size > 0 {
                    push(
                        Mutation::TruncateLayout {
                            slot,
                            len: layout.total_size - 1,
                        },
                        Expectation::Review,
                    );
                }
            } else {
                gaps.push(CoverageGap {
                    slot: Some(slot),
                    reason: "no unique matching existing layout",
                });
            }
        }
        if role.writable {
            if let Some(other) = ctx.accounts[..slot]
                .iter()
                .enumerate()
                .find_map(|(i, prior)| {
                    (prior.writable && accounts[i].address != account.address).then_some(i)
                })
            {
                push(Mutation::Alias { slot, other }, Expectation::Review);
            }
        }
    }
    gaps.push(CoverageGap { slot: None, reason: "opaque predicates, canonical bump and lifecycle-specific obligations require explicit fixtures" });
    Ok((probes, gaps))
}

fn run(
    execute: &mut impl FnMut(&[u8], &[AccountFixture]) -> ProcessResult,
    data: &[u8],
    accounts: &[AccountFixture],
) -> (Result<ProcessResult, ()>, Vec<ValidationFailure>) {
    diagnostics::capture(|| {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| execute(data, accounts)))
            .map_err(|_| ())
    })
}

/// Run the manifest's rejection probes using Hopper's direct host backend.
pub fn verify_contract(
    svm: &HopperSvm,
    case: &ContractCase<'_>,
    dispatch: ProcessInstruction,
) -> Result<ContractReport, ContractError> {
    verify_contract_with(case, |data, accounts| {
        svm.process_instruction(case.program_id, data, accounts, dispatch)
    })
}

/// A backend adapter can supply equivalent ordered before/after snapshots.
/// Do not substitute an already rolled-back snapshot when testing early host
/// rejection. Report errors and effects from the actual execution tier.
pub fn verify_contract_with(
    case: &ContractCase<'_>,
    mut execute: impl FnMut(&[u8], &[AccountFixture]) -> ProcessResult,
) -> Result<ContractReport, ContractError> {
    let mut matching = case
        .manifest
        .instructions
        .iter()
        .filter(|ix| ix.name == case.instruction);
    let ix = matching
        .next()
        .filter(|_| matching.next().is_none())
        .ok_or(ContractError::InvalidFixture(
            "unknown or ambiguous instruction",
        ))?;
    if ix.discriminator.is_empty()
        || !case.data.starts_with(ix.discriminator)
        || case
            .manifest
            .instructions
            .iter()
            .any(|other| other.name != ix.name && case.data.starts_with(other.discriminator))
    {
        return Err(ContractError::InvalidFixture(
            "ambiguous instruction discriminator",
        ));
    }
    let args = selectors(ix, case.data)?;
    let accounts = normalized(case.accounts)?;
    let (probes, mut gaps) = plan(case, ix, &accounts)?;
    let (baseline, baseline_failures) = run(&mut execute, case.data, &accounts);
    let baseline = baseline.map_err(|_| ContractError::BaselinePanicked)?;
    if let Err(error) = baseline.program_result {
        return Err(ContractError::BaselineRejected {
            error,
            failures: baseline_failures,
        });
    }
    let baseline_effects = audit_effects(ix, &args, &accounts, &baseline.resulting_accounts);
    let mut results = Vec::with_capacity(probes.len());
    for probe in probes {
        let mut validation_failures = Vec::new();
        let (outcome, effects) = match probe.materialize(case) {
            Err(_) => (ProbeOutcome::InvalidFixture, None),
            Ok(input) => {
                let (execution, failures) = run(&mut execute, &input.data, &input.accounts);
                validation_failures = failures;
                match execution {
                    Err(()) => (ProbeOutcome::Panicked, None),
                    Ok(result) => match result.program_result {
                        Err(error) if result.resulting_accounts == input.accounts => {
                            (ProbeOutcome::RejectedClean(error), None)
                        }
                        Err(error) => (ProbeOutcome::RejectedWithChanges(error), None),
                        Ok(()) => {
                            let effects = (input.data == case.data).then(|| {
                                audit_effects(
                                    ix,
                                    &args,
                                    &input.accounts,
                                    &result.resulting_accounts,
                                )
                            });
                            (ProbeOutcome::Accepted, effects)
                        }
                    },
                }
            }
        };
        let panicked = outcome == ProbeOutcome::Panicked;
        results.push(ProbeResult {
            probe,
            outcome,
            effects,
            validation_failures,
        });
        if panicked {
            gaps.push(CoverageGap {
                slot: None,
                reason: "stopped after panic; backend state may not be reusable",
            });
            break;
        }
    }
    Ok(ContractReport {
        baseline_effects,
        baseline_failures,
        probes: results,
        gaps,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hopper_schema::{
        accounts::{ContextAccountDescriptor, ContextDescriptor},
        AccountEntry, ArgDescriptor, ArgEncoding, ParametricWriteRange, WriteRange,
    };

    static ACCOUNTS: &[AccountEntry] = &[AccountEntry {
        name: "vault",
        writable: true,
        signer: true,
        layout_ref: "",
        seeds: &[],
        address: None,
        variants: &[],
    }];
    static ROLES: &[ContextAccountDescriptor] = &[ContextAccountDescriptor {
        name: "vault",
        kind: "Signer",
        writable: true,
        signer: true,
        layout_ref: "",
        policy_ref: "",
        seeds: &[],
        optional: false,
        lifecycle: AccountLifecycle::Existing,
        payer: "",
        init_space: 0,
        has_one: &[],
        expected_address: "",
        expected_owner: "",
        variants: &[],
    }];
    static RANGES: &[WriteRange] = &[WriteRange::new(0, 0, 4)];
    static SELECTORS: &[ParametricWriteRange] =
        &[ParametricWriteRange::new(0, 0, 1, 1, 4, 0, "cell", "cells")];
    static ARGS: &[ArgDescriptor] = &[ArgDescriptor {
        name: "cell",
        canonical_type: "u8",
        size: 1,
        encoding: ArgEncoding::Fixed,
        kind: hopper_schema::ArgKind::Undeclared,
    }];
    static IX: InstructionDescriptor = InstructionDescriptor {
        name: "update",
        tag: 5,
        discriminator: &[5],
        args: ARGS,
        accounts: ACCOUNTS,
        remaining_accounts: None,
        capabilities: &[],
        policy_pack: "",
        receipt_expected: false,
        strict_writes: true,
        write_ranges: RANGES,
        parametric_write_ranges: SELECTORS,
        mutation_complete: true,
        lamport_accounts: &[],
        cu_estimate: 0,
        returns: None,
    };
    static CONTEXT: ContextDescriptor = ContextDescriptor {
        name: "Update",
        instructions: &["update"],
        accounts: ROLES,
        policies: &[],
        receipts_expected: false,
        mutation_classes: &[],
        strict_writes: true,
        write_ranges: RANGES,
        parametric_write_ranges: SELECTORS,
        mutation_complete: true,
        lamport_accounts: &[],
    };

    static INSTRUCTIONS: &[InstructionDescriptor] = &[IX];
    static CONTEXTS: &[ContextDescriptor] = &[CONTEXT];

    fn manifest() -> ProgramManifest {
        ProgramManifest {
            name: "vault",
            instructions: INSTRUCTIONS,
            contexts: CONTEXTS,
            ..ProgramManifest::empty()
        }
    }

    #[test]
    fn probes_are_replayable_and_detect_a_missing_signer_check() {
        let program = Address::new_from_array([9; 32]);
        let fixtures = [
            AccountFixture::new(Address::new_from_array([1; 32]), program, 41, 4)
                .signer()
                .writable(),
        ];
        let manifest = manifest();
        let case = ContractCase {
            manifest: &manifest,
            instruction: "update",
            program_id: program,
            accounts: &fixtures,
            data: &[5, 2],
        };
        let report = verify_contract_with(&case, |data, accounts| {
            let mut result = ProcessResult {
                program_result: Ok(()),
                resulting_accounts: accounts.to_vec(),
                compute_units_consumed: 0,
            };
            if data != [5, 2] || accounts.is_empty() || !accounts[0].is_writable {
                result.program_result = Err(ProgramError::InvalidArgument);
            } else {
                result.resulting_accounts[0].data[2] = 7;
            }
            result
        })
        .unwrap();
        assert!(report.baseline_effects.is_empty());
        assert!(!report.passed());
        let survivor = report
            .probes
            .iter()
            .find(|r| r.probe.mutation == Mutation::RemoveSigner(0))
            .unwrap();
        assert_eq!(survivor.outcome, ProbeOutcome::Accepted);
        let replay = survivor.probe.materialize(&case).unwrap();
        assert_eq!(replay.data, [5, 2]);
        assert!(!replay.accounts[0].is_signer);
        assert!(fixtures[0].is_signer);
    }

    #[test]
    fn effect_audit_enforces_selected_cells_and_lamports() {
        let program = Address::new_from_array([9; 32]);
        let before =
            [AccountFixture::new(Address::new_from_array([1; 32]), program, 41, 4).writable()];
        let mut after = before.clone();
        after[0].data[2] = 7;
        assert!(audit_effects(&IX, &[2], &before, &after).is_empty());
        after[0].data[1] = 8;
        after[0].lamports += 1;
        assert_eq!(
            audit_effects(&IX, &[2], &before, &after),
            [
                EffectViolation::LamportsOutsidePolicy(0),
                EffectViolation::ByteOutsidePolicy { slot: 0, offset: 1 },
            ]
        );
        assert_eq!(selectors(&IX, &[5, 2]).unwrap(), [2]);

        // A trailing byte slice is the rest of the data: any number of
        // bytes after the selector, and none of them is a count.
        let args: &'static [ArgDescriptor] = Box::leak(Box::new([
            ARGS[0],
            ArgDescriptor {
                name: "body",
                canonical_type: "&[u8]",
                size: 0,
                encoding: ArgEncoding::Rest,
                kind: hopper_schema::ArgKind::Undeclared,
            },
        ]));
        let with_rest = InstructionDescriptor { args, ..IX };
        assert_eq!(selectors(&with_rest, &[5, 2]).unwrap(), [2]);
        assert_eq!(selectors(&with_rest, &[5, 2, 9, 0, 255]).unwrap(), [2]);
        // The same bytes with no such argument are trailing data.
        assert!(selectors(&IX, &[5, 2, 9, 0, 255]).is_err());
    }

    #[test]
    fn rejected_host_writes_are_not_hidden_by_the_report() {
        let program = Address::new_from_array([9; 32]);
        let fixtures = [
            AccountFixture::new(Address::new_from_array([1; 32]), program, 41, 4)
                .signer()
                .writable(),
        ];
        let manifest = manifest();
        let case = ContractCase {
            manifest: &manifest,
            instruction: "update",
            program_id: program,
            accounts: &fixtures,
            data: &[5, 2],
        };
        let report = verify_contract_with(&case, |data, accounts| {
            let mut resulting_accounts = accounts.to_vec();
            let program_result = if data == [5, 2]
                && accounts
                    .first()
                    .is_some_and(|a| a.is_writable && a.is_signer)
            {
                Ok(())
            } else {
                if let Some(account) = resulting_accounts.first_mut() {
                    account.lamports = 0;
                }
                Err(ProgramError::InvalidArgument)
            };
            ProcessResult {
                program_result,
                resulting_accounts,
                compute_units_consumed: 0,
            }
        })
        .unwrap();
        assert!(!report.passed());
        assert!(report
            .probes
            .iter()
            .any(|r| matches!(r.outcome, ProbeOutcome::RejectedWithChanges(_))));
    }
}
