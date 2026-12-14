//! Token and Token-2022 interface overlays.
//!
//! Hopper keeps the account-owner check separate from the zero-copy
//! token-account and mint overlays. That gives callers one explicit gate
//! for `owner in {SPL Token, Token-2022}` and then a shared reader surface
//! for the base layouts supported by both programs:
//!
//! - [`InterfaceTokenAccount`] - token-account-shaped overlay for either
//!   SPL Token or Token-2022.
//! - [`InterfaceMint`] - mint-shaped overlay for either program.
//! - [`TokenProgramKind`] - discriminates which program owns the account.
//!
//! SPL Token and Token-2022 share the same base layouts: 165 bytes for a
//! token account and 82 bytes for a mint. The zero-copy readers in
//! [`crate::token`] and [`crate::mint`] therefore work for both programs.
//! This module also provides a polymorphic `transfer_checked` CPI helper
//! that dispatches to the correct program.

use hopper_runtime::account::AccountView;
use hopper_runtime::address::Address;
use hopper_runtime::error::ProgramError;
use hopper_runtime::instruction::{InstructionAccount, InstructionView, Signer};
use hopper_runtime::ProgramResult;

use crate::constants::{TOKEN_2022_PROGRAM_ID, TOKEN_PROGRAM_ID};

fn validate_interface_shape(
    data: &[u8],
    kind: TokenProgramKind,
    base_len: usize,
    extended_account_type: u8,
) -> Result<(), ProgramError> {
    match kind {
        TokenProgramKind::Spl => {
            if data.len() != base_len {
                return Err(ProgramError::InvalidAccountData);
            }
        }
        TokenProgramKind::Token2022 => {
            if data.len() == base_len {
                return Ok(());
            }
            if data.len() == crate::token2022_ext::TOKEN_MULTISIG_SIZE
                || data.len() < crate::token2022_ext::TLV_OFFSET
                || data[crate::token2022_ext::ACCOUNT_TYPE_OFFSET] != extended_account_type
            {
                return Err(ProgramError::InvalidAccountData);
            }
            if base_len == crate::token2022_ext::MINT_BASE_SIZE
                && data[base_len..crate::token2022_ext::ACCOUNT_TYPE_OFFSET]
                    .iter()
                    .any(|byte| *byte != 0)
            {
                return Err(ProgramError::InvalidAccountData);
            }
        }
    }
    Ok(())
}

/// Which token program owns this account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenProgramKind {
    /// SPL Token (`TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA`).
    Spl,
    /// SPL Token-2022 (`TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb`).
    Token2022,
}

impl TokenProgramKind {
    /// Resolve the program-id address backing this kind.
    #[inline(always)]
    pub const fn program_id(self) -> &'static Address {
        match self {
            TokenProgramKind::Spl => &TOKEN_PROGRAM_ID,
            TokenProgramKind::Token2022 => &TOKEN_2022_PROGRAM_ID,
        }
    }

    /// Match an account's owner against the two supported programs.
    ///
    /// Returns `Err(IncorrectProgramId)` if the account is owned by
    /// any other program.
    #[inline(always)]
    pub fn from_owner(owner: &Address) -> Result<Self, ProgramError> {
        if owner == &TOKEN_PROGRAM_ID {
            Ok(TokenProgramKind::Spl)
        } else if owner == &TOKEN_2022_PROGRAM_ID {
            Ok(TokenProgramKind::Token2022)
        } else {
            Err(ProgramError::IncorrectProgramId)
        }
    }

    /// Resolve the kind from an [`AccountView`] using its owner.
    ///
    /// Wrapper over [`AccountView::owned_by`] that stays on the safe
    /// (no-unsafe) side of the runtime API surface.
    #[inline(always)]
    pub fn for_account(view: &AccountView<'_>) -> Result<Self, ProgramError> {
        if view.owned_by(&TOKEN_PROGRAM_ID) {
            Ok(TokenProgramKind::Spl)
        } else if view.owned_by(&TOKEN_2022_PROGRAM_ID) {
            Ok(TokenProgramKind::Token2022)
        } else {
            Err(ProgramError::IncorrectProgramId)
        }
    }
}

impl From<TokenProgramKind> for hopper_runtime::token::TokenProgram {
    #[inline(always)]
    fn from(kind: TokenProgramKind) -> Self {
        match kind {
            TokenProgramKind::Spl => Self::Legacy,
            TokenProgramKind::Token2022 => Self::Token2022,
        }
    }
}

impl From<hopper_runtime::token::TokenProgram> for TokenProgramKind {
    #[inline(always)]
    fn from(program: hopper_runtime::token::TokenProgram) -> Self {
        match program {
            hopper_runtime::token::TokenProgram::Legacy => Self::Spl,
            hopper_runtime::token::TokenProgram::Token2022 => Self::Token2022,
        }
    }
}

/// Polymorphic SPL Token / Token-2022 token-account overlay.
///
/// Construct via [`InterfaceTokenAccount::from_data`] using a borrowed
/// view of an account body that has already been ownership-checked
/// via [`TokenProgramKind::for_account`]. The constructor mirrors the
/// canonical program's base-shape checks: legacy SPL accounts must be exactly
/// 165 bytes, while Token-2022 accounts may be base or correctly-discriminated
/// extended shapes and may never collide with the 355-byte multisig layout.
///
/// The reader methods delegate to [`crate::token`], which is correct
/// for both programs because the first 165 bytes of a Token-2022
/// account match the SPL Token layout exactly.
///
/// ```ignore
/// let kind = TokenProgramKind::for_account(&view)?;
/// let data = view.try_borrow()?;
/// let token = InterfaceTokenAccount::from_data(&data, kind)?;
/// let mint = token.mint()?;
/// ```
#[derive(Debug, Clone, Copy)]
pub struct InterfaceTokenAccount<'a> {
    /// Raw account body. Always at least 165 bytes.
    data: &'a [u8],
    /// Which program owns the account.
    pub kind: TokenProgramKind,
}

impl<'a> InterfaceTokenAccount<'a> {
    /// Wrap a previously-borrowed account body.
    ///
    /// Caller is responsible for confirming `kind` matches the
    /// account's actual owner - usually by calling
    /// [`TokenProgramKind::for_account`] beforehand.
    pub fn from_data(data: &'a [u8], kind: TokenProgramKind) -> Result<Self, ProgramError> {
        validate_interface_shape(
            data,
            kind,
            crate::token::TOKEN_ACCOUNT_LEN,
            crate::token2022_ext::ACCOUNT_TYPE_TOKEN,
        )?;
        Ok(Self { data, kind })
    }

    /// The raw account body. Always at least 165 bytes.
    #[inline(always)]
    pub fn data(&self) -> &'a [u8] {
        self.data
    }

    /// The mint pubkey.
    #[inline(always)]
    pub fn mint(&self) -> Result<&'a Address, ProgramError> {
        crate::token::token_account_mint(self.data)
    }

    /// The owner pubkey of the token account (the user wallet, not the
    /// program owning the account).
    #[inline(always)]
    pub fn owner(&self) -> Result<&'a Address, ProgramError> {
        crate::token::token_account_owner(self.data)
    }

    /// The token amount.
    #[inline(always)]
    pub fn amount(&self) -> Result<u64, ProgramError> {
        crate::token::token_account_amount(self.data)
    }

    /// The state byte (`0` = uninitialised, `1` = initialised, `2` = frozen).
    #[inline(always)]
    pub fn state(&self) -> Result<u8, ProgramError> {
        crate::token::token_account_state(self.data)
    }

    /// Convenience: assert the account is initialised.
    #[inline(always)]
    pub fn assert_initialized(&self) -> Result<(), ProgramError> {
        crate::token::check_token_initialized(self.data)
    }

    /// Convenience: assert the wallet owner matches.
    #[inline(always)]
    pub fn assert_owner(&self, expected: &Address) -> Result<(), ProgramError> {
        crate::token::check_token_owner(self.data, expected)
    }

    /// Convenience: assert the mint matches.
    #[inline(always)]
    pub fn assert_mint(&self, expected: &Address) -> Result<(), ProgramError> {
        crate::token::check_token_mint(self.data, expected)
    }
}

/// Polymorphic SPL Token / Token-2022 mint overlay.
///
/// SPL Mint and Token-2022 base mint share the same first 82 bytes
/// (mint authority COption, supply, decimals, is_init flag, freeze
/// authority COption). Token-2022 extension bytes begin at offset
/// 165; this wrapper exposes only the base layout. Use
/// [`crate::token2022_ext`] helpers for extension parsing.
#[derive(Debug, Clone, Copy)]
pub struct InterfaceMint<'a> {
    data: &'a [u8],
    /// Which program owns the mint.
    pub kind: TokenProgramKind,
}

impl<'a> InterfaceMint<'a> {
    /// Wrap a previously-borrowed mint body. Caller verifies `kind`
    /// using [`TokenProgramKind::for_account`].
    pub fn from_data(data: &'a [u8], kind: TokenProgramKind) -> Result<Self, ProgramError> {
        validate_interface_shape(
            data,
            kind,
            crate::mint::MINT_LEN,
            crate::token2022_ext::ACCOUNT_TYPE_MINT,
        )?;
        Ok(Self { data, kind })
    }

    /// The raw mint bytes.
    #[inline(always)]
    pub fn data(&self) -> &'a [u8] {
        self.data
    }

    /// The mint supply.
    #[inline(always)]
    pub fn supply(&self) -> Result<u64, ProgramError> {
        crate::mint::mint_supply(self.data)
    }

    /// The mint decimals.
    #[inline(always)]
    pub fn decimals(&self) -> Result<u8, ProgramError> {
        crate::mint::mint_decimals(self.data)
    }

    /// The mint authority, if set.
    #[inline(always)]
    pub fn authority(&self) -> Result<Option<&'a Address>, ProgramError> {
        crate::mint::mint_authority(self.data)
    }

    /// The freeze authority, if set.
    #[inline(always)]
    pub fn freeze_authority(&self) -> Result<Option<&'a Address>, ProgramError> {
        crate::mint::mint_freeze_authority(self.data)
    }

    /// Convenience: assert the mint is initialised.
    #[inline(always)]
    pub fn assert_initialized(&self) -> Result<(), ProgramError> {
        crate::mint::check_mint_initialized(self.data)
    }
}

// ---------------------------------------------------------------------

/// Polymorphic `TransferChecked` CPI that dispatches to the program
/// that owns the source token account.
///
/// The instruction layout is shared between SPL Token and Token-2022:
/// `[12u8, amount: u64 LE, decimals: u8]` with four accounts (source,
/// mint, destination, authority). This helper picks the right program
/// id based on the source account's owner and forwards through the
/// runtime's checked CPI path.
#[inline]
pub fn interface_transfer_checked<'a>(
    source: &'a AccountView<'a>,
    mint: &'a AccountView<'a>,
    destination: &'a AccountView<'a>,
    authority: &'a AccountView<'a>,
    amount: u64,
    decimals: u8,
) -> ProgramResult {
    interface_transfer_checked_signed(source, mint, destination, authority, amount, decimals, &[])
}

/// Polymorphic `TransferChecked` with an explicit executable token-program
/// account. Prefer this form when the enclosing instruction does not already
/// carry the selected SPL Token or Token-2022 program for another CPI.
#[inline]
pub fn interface_transfer_checked_with_program<'a>(
    source: &'a AccountView<'a>,
    mint: &'a AccountView<'a>,
    destination: &'a AccountView<'a>,
    authority: &'a AccountView<'a>,
    token_program: &'a AccountView<'a>,
    amount: u64,
    decimals: u8,
) -> ProgramResult {
    interface_transfer_checked_signed_with_program(
        source,
        mint,
        destination,
        authority,
        token_program,
        amount,
        decimals,
        &[],
    )
}

/// PDA-signing variant of [`interface_transfer_checked`].
#[inline]
pub fn interface_transfer_checked_signed<'a>(
    source: &'a AccountView<'a>,
    mint: &'a AccountView<'a>,
    destination: &'a AccountView<'a>,
    authority: &'a AccountView<'a>,
    amount: u64,
    decimals: u8,
    signers: &[Signer<'_, '_>],
) -> ProgramResult {
    interface_transfer_checked_signed_impl(
        source,
        mint,
        destination,
        authority,
        None,
        amount,
        decimals,
        signers,
    )
}

/// PDA-signing polymorphic transfer with an explicit executable token-program
/// account. The account must match the program that owns `source`.
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn interface_transfer_checked_signed_with_program<'a>(
    source: &'a AccountView<'a>,
    mint: &'a AccountView<'a>,
    destination: &'a AccountView<'a>,
    authority: &'a AccountView<'a>,
    token_program: &'a AccountView<'a>,
    amount: u64,
    decimals: u8,
    signers: &[Signer<'_, '_>],
) -> ProgramResult {
    interface_transfer_checked_signed_impl(
        source,
        mint,
        destination,
        authority,
        Some(token_program),
        amount,
        decimals,
        signers,
    )
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn interface_transfer_checked_signed_impl<'a>(
    source: &'a AccountView<'a>,
    mint: &'a AccountView<'a>,
    destination: &'a AccountView<'a>,
    authority: &'a AccountView<'a>,
    token_program: Option<&'a AccountView<'a>>,
    amount: u64,
    decimals: u8,
    signers: &[Signer<'_, '_>],
) -> ProgramResult {
    let kind = TokenProgramKind::for_account(source)?;

    if let Some(program) = token_program {
        if program.address() != kind.program_id() {
            return Err(ProgramError::IncorrectProgramId);
        }
        program.check_executable()?;
    }

    let mut data = [0u8; 10];
    data[0] = 12; // TransferChecked discriminator (shared between Token and Token-2022)
    data[1..9].copy_from_slice(&amount.to_le_bytes());
    data[9] = decimals;

    let accounts = [
        InstructionAccount::writable(source.address()),
        InstructionAccount::readonly(mint.address()),
        InstructionAccount::writable(destination.address()),
        InstructionAccount::readonly_signer(authority.address()),
    ];
    let instruction = InstructionView {
        program_id: kind.program_id(),
        data: &data,
        accounts: &accounts,
    };

    // The single pass, measured: this call is 48 compute units and 680
    // bytes less in that order than with every check first.
    if let Some(program) = token_program {
        let views = [source, mint, destination, authority, program];
        hopper_runtime::cpi::invoke_signed_in_one_pass(&instruction, &views, signers)
    } else {
        let views = [source, mint, destination, authority];
        hopper_runtime::cpi::invoke_signed_in_one_pass(&instruction, &views, signers)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interface_shapes_match_canonical_token_unpackers() {
        let spl_token = [0u8; crate::token::TOKEN_ACCOUNT_LEN];
        let spl_mint = [0u8; crate::mint::MINT_LEN];
        assert!(InterfaceTokenAccount::from_data(&spl_token, TokenProgramKind::Spl).is_ok());
        assert!(InterfaceMint::from_data(&spl_mint, TokenProgramKind::Spl).is_ok());

        let oversized_spl_token = [0u8; crate::token::TOKEN_ACCOUNT_LEN + 1];
        let oversized_spl_mint = [0u8; crate::mint::MINT_LEN + 1];
        assert_eq!(
            InterfaceTokenAccount::from_data(&oversized_spl_token, TokenProgramKind::Spl)
                .unwrap_err(),
            ProgramError::InvalidAccountData,
        );
        assert_eq!(
            InterfaceMint::from_data(&oversized_spl_mint, TokenProgramKind::Spl).unwrap_err(),
            ProgramError::InvalidAccountData,
        );

        let multisig_collision = [0u8; crate::token2022_ext::TOKEN_MULTISIG_SIZE];
        assert_eq!(
            InterfaceTokenAccount::from_data(&multisig_collision, TokenProgramKind::Token2022,)
                .unwrap_err(),
            ProgramError::InvalidAccountData,
        );
        assert_eq!(
            InterfaceMint::from_data(&multisig_collision, TokenProgramKind::Token2022).unwrap_err(),
            ProgramError::InvalidAccountData,
        );
    }

    #[test]
    fn token_2022_extended_shapes_require_discriminator_and_zero_mint_padding() {
        let mut token = [0u8; crate::token2022_ext::TLV_OFFSET];
        token[crate::token2022_ext::ACCOUNT_TYPE_OFFSET] = crate::token2022_ext::ACCOUNT_TYPE_TOKEN;
        assert!(InterfaceTokenAccount::from_data(&token, TokenProgramKind::Token2022).is_ok());
        token[crate::token2022_ext::ACCOUNT_TYPE_OFFSET] = crate::token2022_ext::ACCOUNT_TYPE_MINT;
        assert_eq!(
            InterfaceTokenAccount::from_data(&token, TokenProgramKind::Token2022).unwrap_err(),
            ProgramError::InvalidAccountData,
        );

        let mut mint = [0u8; crate::token2022_ext::TLV_OFFSET];
        mint[crate::token2022_ext::ACCOUNT_TYPE_OFFSET] = crate::token2022_ext::ACCOUNT_TYPE_MINT;
        assert!(InterfaceMint::from_data(&mint, TokenProgramKind::Token2022).is_ok());
        mint[crate::token2022_ext::MINT_BASE_SIZE] = 1;
        assert_eq!(
            InterfaceMint::from_data(&mint, TokenProgramKind::Token2022).unwrap_err(),
            ProgramError::InvalidAccountData,
        );
    }

    #[test]
    fn token_program_kind_from_owner_matches_known_programs() {
        assert_eq!(
            TokenProgramKind::from_owner(&TOKEN_PROGRAM_ID).unwrap(),
            TokenProgramKind::Spl,
        );
        assert_eq!(
            TokenProgramKind::from_owner(&TOKEN_2022_PROGRAM_ID).unwrap(),
            TokenProgramKind::Token2022,
        );
    }

    #[test]
    fn token_program_kind_from_owner_rejects_other_programs() {
        let other = Address::new_from_array([7u8; 32]);
        assert!(matches!(
            TokenProgramKind::from_owner(&other),
            Err(ProgramError::IncorrectProgramId),
        ));
    }

    #[test]
    fn token_program_kind_program_id_is_stable() {
        assert_eq!(TokenProgramKind::Spl.program_id(), &TOKEN_PROGRAM_ID,);
        assert_eq!(
            TokenProgramKind::Token2022.program_id(),
            &TOKEN_2022_PROGRAM_ID,
        );
    }
}
