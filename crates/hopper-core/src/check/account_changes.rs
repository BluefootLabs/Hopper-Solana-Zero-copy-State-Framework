use super::account_fact::{borrow_history, metas, AccountFact, AccountFactWithRoles, FactRole};
use super::{InstructionsSysvar, IntrospectedInstruction};
use crate::account::{pod_bytes, FixedLayout, Pod};
use hopper_runtime::{AccountView, Address, ProgramError};

/// A signed measurement checked against one live account at two points.
///
/// The issuer's single-account instruction must call `verify` on the signed
/// body and propagate errors. Later, `with_change` binds the earlier account
/// address to the live view and applies the same projection again. Intervening
/// writable instructions, including opaque CPIs, are permitted. The caller
/// chooses the measurement interval and the relation between the two values.
pub struct AccountObservation<T> {
    start: AccountFactWithRoles<T, 1>,
    measure: fn(&AccountView<'_>) -> Result<T, ProgramError>,
}

impl<T: Pod + FixedLayout> AccountObservation<T> {
    /// Pin the issuer, instruction discriminator and validated account projection.
    pub const fn new(
        issuer: Address,
        discriminator: &'static [u8],
        measure: fn(&AccountView<'_>) -> Result<T, ProgramError>,
    ) -> Self {
        Self {
            start: AccountFact::new(issuer, discriminator).with_roles([FactRole::Identity]),
            measure,
        }
    }

    /// Check the proposed reading at execution time. Use as the issuer's handler.
    #[inline]
    pub fn verify(&self, subject: &AccountView<'_>, proposed: &T) -> Result<(), ProgramError> {
        proposed.validate_value()?;
        if pod_bytes(&(self.measure)(subject)?) != pod_bytes(proposed) {
            return Err(ProgramError::InvalidArgument);
        }
        Ok(())
    }

    /// Borrow the prior reading and compare it with a new reading of that account.
    /// The earlier value records history even if the account changed in the interim.
    #[inline]
    pub fn with_change<R>(
        &self,
        instructions: &AccountView<'_>,
        at: u16,
        subject: &AccountView<'_>,
        compare: impl FnOnce(&T, &T) -> Result<R, ProgramError>,
    ) -> Result<R, ProgramError> {
        self.start.with(instructions, at, |before, issuer| {
            if issuer
                .account(0)?
                .ok_or(ProgramError::NotEnoughAccountKeys)?
                .address()
                != *subject.address()
            {
                return Err(ProgramError::InvalidArgument);
            }
            let after = (self.measure)(subject)?;
            after.validate_value()?;
            compare(before, &after)
        })
    }

    /// Historical contract for manifest export and composition with other decisions.
    pub const fn contract(&self) -> &AccountFactWithRoles<T, 1> {
        &self.start
    }
}

/// Fold every earlier top-level instruction that received `subject` writable.
///
/// `classify` describes the effect of a successful instruction on the property
/// being measured. It must bind the issuer, wire format and account roles that
/// establish the effect. Return `None` for unknown behavior, including an
/// opaque program that might forward the account to a CPI. Unrecognized
/// writers fail the entire fold. Repeated metas count as one instruction.
///
/// The interval starts at instruction zero and ends before the current outer
/// instruction. Fees, the current instruction and future calls are outside it.
pub fn fold_account_writes<A, E>(
    instructions: &AccountView<'_>,
    subject: &Address,
    initial: A,
    mut classify: impl FnMut(&IntrospectedInstruction<'_>, &Address) -> Option<E>,
    mut apply: impl FnMut(A, E) -> Result<A, ProgramError>,
) -> Result<A, ProgramError> {
    let data = borrow_history(instructions)?;
    if subject == instructions.address() {
        return Err(ProgramError::InvalidArgument);
    }
    let history = InstructionsSysvar::new(&data);
    let current = history.current_index()?;
    if current >= history.len()? {
        return Err(ProgramError::InvalidAccountData);
    }
    let mut result = initial;
    for index in 0..current {
        let ix = history.instruction(index)?;
        if metas(&ix).any(|meta| meta[0] & 2 != 0 && &meta[1..] == subject.as_array()) {
            let effect = classify(&ix, subject).ok_or(ProgramError::InvalidInstructionData)?;
            result = apply(result, effect)?;
        }
    }
    Ok(result)
}

/// Instruction effects on a lamport balance or a classic SPL token account's amount.
#[derive(Clone, Copy)]
pub enum BalanceChanges {
    /// System Program Transfer instructions.
    SystemTransfers,
    /// Classic SPL TransferChecked, MintToChecked and BurnChecked for this mint.
    ClassicTokens { mint: Address },
}

impl BalanceChanges {
    /// Net units credited to the subject by the completed transaction prefix.
    /// A zero result alone establishes neither the subject's existence nor its balance.
    pub fn net_before(
        &self,
        instructions: &AccountView<'_>,
        subject: &Address,
    ) -> Result<i128, ProgramError> {
        fold_account_writes(
            instructions,
            subject,
            0i128,
            |ix, key| self.effect(ix, key),
            // At most u16::MAX instructions, each moving at most u64::MAX units.
            |net, change| Ok(net + change),
        )
    }

    /// Return the signed effect of one recognized, successfully executed instruction.
    /// This interpreter can also be used as part of an application's rule set.
    pub fn effect(&self, ix: &IntrospectedInstruction<'_>, subject: &Address) -> Option<i128> {
        let data = ix.instruction_data();
        let key = |index| ix.account(index).ok().flatten().map(|meta| meta.address());
        let (amount, debit, credit) = match self {
            Self::SystemTransfers => {
                if ix.program_id() != hopper_runtime::system::SYSTEM_PROGRAM_ID
                    || ix.account_count() < 2
                    || data.len() != 12
                    || data[..4] != [2, 0, 0, 0]
                {
                    return None;
                }
                (&data[4..], Some(key(0)?), Some(key(1)?))
            }
            Self::ClassicTokens { mint } => {
                if ix.program_id() != hopper_runtime::token::TOKEN_PROGRAM_ID || data.len() != 10 {
                    return None;
                }
                let (mint_role, debit, credit) = match data[0] {
                    12 if ix.account_count() >= 4 => (1, Some(key(0)?), Some(key(2)?)),
                    14 if ix.account_count() >= 3 => (0, None, Some(key(1)?)),
                    15 if ix.account_count() >= 3 => (1, Some(key(0)?), None),
                    _ => return None,
                };
                if key(mint_role)? != *mint {
                    return None;
                }
                (&data[1..9], debit, credit)
            }
        };
        let units = i128::from(u64::from_le_bytes(amount.try_into().ok()?));
        let received = credit.as_ref() == Some(subject);
        let spent = debit.as_ref() == Some(subject);
        Some(match (received, spent) {
            (true, false) => units,
            (false, true) => -units,
            _ => 0,
        })
    }
}
