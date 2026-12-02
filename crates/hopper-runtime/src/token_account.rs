//! Creation of token accounts under SPL Token and Token-2022.
//!
//! A [`TokenAccountPlan`] states what a token account is: the program that
//! owns it, its mint, the authority that holds it, and whether that authority
//! is fixed for good. [`create`](TokenAccountPlan::create) allocates and
//! initializes exactly that account. [`check`](TokenAccountPlan::check) and
//! [`check_untouched`](TokenAccountPlan::check_untouched) answer the other
//! half of the question for an account that already exists: is this an
//! account `create` would have produced?
//!
//! The plan never sends an instruction to a program that is not one of the
//! two token programs, because [`TokenProgram`] has no other value.

use crate::instruction::Signer;
use crate::token::{InitializeAccount3, TokenProgram, SPL_MINT_LEN, SPL_TOKEN_ACCOUNT_LEN};
use crate::token_2022_ext::{
    find_extension, validate_tlv_structure, ACCOUNT_TYPE_OFFSET, ACCOUNT_TYPE_TOKEN,
    EXT_CONFIDENTIAL_TRANSFER_ACCOUNT, EXT_CPI_GUARD, EXT_IMMUTABLE_OWNER, EXT_MEMO_TRANSFER,
    TLV_OFFSET, TOKEN_MULTISIG_LEN,
};
use crate::token_admin::{GetAccountDataSize, InitializeImmutableOwner};
use crate::{AccountView, Address, ProgramError, ProgramResult};

const MINT_OFFSET: usize = 0;
const AUTHORITY_OFFSET: usize = 32;
const DELEGATE_TAG_OFFSET: usize = 72;
const STATE_OFFSET: usize = 108;
const CLOSE_AUTHORITY_TAG_OFFSET: usize = 129;

/// What a token account is created as, and what an existing one is checked
/// against.
#[derive(Clone, Copy)]
pub struct TokenAccountPlan<'a> {
    /// The token program that owns the account. The mint must be owned by
    /// the same program.
    pub program: TokenProgram,
    pub mint: &'a AccountView<'a>,
    /// The authority that may move the account's tokens (the token
    /// program's `owner` field).
    pub authority: &'a Address,
    /// Fix the authority for good with `InitializeImmutableOwner`. Under
    /// Token-2022 this adds the `ImmutableOwner` extension to the account;
    /// SPL Token accepts the instruction and stores nothing.
    pub immutable_owner: bool,
}

impl<'a> TokenAccountPlan<'a> {
    /// The number of bytes the account needs.
    ///
    /// SPL Token accounts are always 165 bytes. A Token-2022 account for a
    /// mint without extensions is 165 bytes as well. When the mint carries
    /// extensions, or the plan asks for an immutable owner, the size depends
    /// on rules that live in the token program, so the program is asked
    /// (`GetAccountDataSize`, one CPI) instead of the rules being copied
    /// here.
    #[inline]
    pub fn space(&self) -> Result<usize, ProgramError> {
        match self.program {
            TokenProgram::Legacy => Ok(SPL_TOKEN_ACCOUNT_LEN),
            TokenProgram::Token2022 => {
                if !self.immutable_owner && self.mint.data_len() == SPL_MINT_LEN {
                    return Ok(SPL_TOKEN_ACCOUNT_LEN);
                }
                let extensions: &[u16] = if self.immutable_owner {
                    &[EXT_IMMUTABLE_OWNER]
                } else {
                    &[]
                };
                let size = GetAccountDataSize {
                    mint: self.mint,
                    extension_types: extensions,
                }
                .query(self.program)?;
                usize::try_from(size).map_err(|_| ProgramError::InvalidAccountData)
            }
        }
    }

    /// Allocate `account`, hand it to the token program and initialize it.
    ///
    /// `account` must be empty and System-owned, and must sign: directly, or
    /// through `signers` when it is a program-derived address. `payer` is
    /// charged the rent the account does not already hold, so an address
    /// that was sent lamports ahead of time is still created.
    ///
    /// The System and token programs must be among the instruction's
    /// accounts. Any failure must fail the instruction: the steps are
    /// separate CPIs and only the transaction rolls the earlier ones back.
    pub fn create(
        &self,
        payer: &'a AccountView<'a>,
        account: &'a AccountView<'a>,
        signers: &[Signer<'_, '_>],
    ) -> ProgramResult {
        // A payer that names itself as the new account would be allocated
        // and handed to the token program with its own lamports inside.
        if payer.address() == account.address() {
            return Err(ProgramError::InvalidArgument);
        }
        if !self.mint.owned_by(self.program.address()) {
            return Err(ProgramError::IncorrectProgramId);
        }
        if account.data_len() != 0 {
            return Err(ProgramError::AccountAlreadyInitialized);
        }
        let space = self.space()?;
        let rent = crate::rent::minimum_balance_live(space)?;
        crate::system::CreateAccountAllowPrefund {
            to: account,
            funding: Some((payer, rent.saturating_sub(account.lamports()))),
            space: space as u64,
            owner: self.program.address(),
        }
        .invoke_signed(signers)?;
        if self.immutable_owner {
            InitializeImmutableOwner { account }.invoke_on(self.program, &[], &[])?;
        }
        InitializeAccount3 {
            account,
            mint: self.mint,
            owner: self.authority,
        }
        .invoke_on(self.program, &[], &[])
    }

    /// Whether `account` is an initialized token account of this plan's
    /// program, for this plan's mint, held by this plan's authority.
    ///
    /// This is the whole check for an address that only the authority can
    /// have changed, such as an associated token account whose stored
    /// authority still matches: a delegate or a close authority on it was
    /// put there by the authority itself.
    #[inline]
    pub fn check(&self, account: &AccountView<'_>) -> ProgramResult {
        self.check_fields(account, false)
    }

    /// [`check`](Self::check), and the account carries nothing an earlier
    /// holder could have set: no delegate, no close authority, and under
    /// Token-2022 none of the extensions a holder configures on its own
    /// account (required memos, the CPI guard, confidential transfers).
    ///
    /// Use it for an address whose earlier holders are unknown. Anyone can
    /// create a token account at a key they hold, set themselves as its
    /// close authority, and then hand the account to another holder. The
    /// mint and the holder of that account match, and the earlier holder
    /// can still close it. Handing an account over clears a delegate but
    /// keeps the close authority and the extensions.
    #[inline]
    pub fn check_untouched(&self, account: &AccountView<'_>) -> ProgramResult {
        self.check_fields(account, true)
    }

    fn check_fields(&self, account: &AccountView<'_>, untouched: bool) -> ProgramResult {
        if !account.owned_by(self.program.address()) {
            return Err(ProgramError::IncorrectProgramId);
        }
        let data = account.try_borrow()?;
        check_shape(self.program, &data)?;
        match data[STATE_OFFSET] {
            0 => return Err(ProgramError::UninitializedAccount),
            1 | 2 => {}
            _ => return Err(ProgramError::InvalidAccountData),
        }
        if !crate::address::keys_eq_bytes(
            &data[MINT_OFFSET..MINT_OFFSET + 32],
            self.mint.address().as_array(),
        ) {
            return Err(ProgramError::InvalidAccountData);
        }
        if !crate::address::keys_eq_bytes(
            &data[AUTHORITY_OFFSET..AUTHORITY_OFFSET + 32],
            self.authority.as_array(),
        ) {
            return Err(ProgramError::IncorrectAuthority);
        }
        if untouched {
            if option_is_some(&data, DELEGATE_TAG_OFFSET)
                || option_is_some(&data, CLOSE_AUTHORITY_TAG_OFFSET)
            {
                return Err(ProgramError::IncorrectAuthority);
            }
            if data.len() > TLV_OFFSET {
                let extensions = &data[TLV_OFFSET..];
                validate_tlv_structure(extensions)?;
                for holder_set in [
                    EXT_MEMO_TRANSFER,
                    EXT_CPI_GUARD,
                    EXT_CONFIDENTIAL_TRANSFER_ACCOUNT,
                ] {
                    if find_extension(extensions, holder_set).is_some() {
                        return Err(ProgramError::InvalidAccountData);
                    }
                }
            }
        }
        Ok(())
    }
}

/// A token account is 165 bytes under SPL Token. Under Token-2022 it is 165
/// bytes, or longer with the account-type byte saying "account"; 355 bytes
/// is always a multisig.
#[inline]
fn check_shape(program: TokenProgram, data: &[u8]) -> ProgramResult {
    if data.len() < SPL_TOKEN_ACCOUNT_LEN {
        return Err(ProgramError::AccountDataTooSmall);
    }
    let extended = data.len() > SPL_TOKEN_ACCOUNT_LEN;
    let shaped = match program {
        TokenProgram::Legacy => !extended,
        TokenProgram::Token2022 => {
            !extended
                || (data.len() != TOKEN_MULTISIG_LEN
                    && data[ACCOUNT_TYPE_OFFSET] == ACCOUNT_TYPE_TOKEN)
        }
    };
    if shaped {
        Ok(())
    } else {
        Err(ProgramError::InvalidAccountData)
    }
}

/// The token programs store an optional address as a four-byte tag and the
/// address. Any tag other than zero is treated as present, so a malformed
/// tag is never read as "nothing here".
#[inline]
fn option_is_some(data: &[u8], tag: usize) -> bool {
    data[tag..tag + 4] != [0, 0, 0, 0]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::token::{TOKEN_2022_PROGRAM_ID, TOKEN_PROGRAM_ID};
    use hopper_native::{
        AccountView as NativeAccountView, Address as NativeAddress, RuntimeAccount, NOT_BORROWED,
    };

    struct Host {
        // Words, so the record at the front is aligned.
        backing: std::vec::Vec<u64>,
    }

    impl Host {
        fn new(address: [u8; 32], owner: &Address, data: &[u8]) -> Self {
            let mut backing = std::vec![0u64; (RuntimeAccount::SIZE + data.len()).div_ceil(8)];
            let raw = backing.as_mut_ptr() as *mut RuntimeAccount;
            // SAFETY: the backing vector is aligned for the record and large
            // enough for it and the data that follows, and nothing else
            // points into it yet.
            unsafe {
                raw.write(RuntimeAccount {
                    borrow_state: NOT_BORROWED,
                    is_signer: 0,
                    is_writable: 1,
                    executable: 0,
                    resize_delta: 0,
                    address: NativeAddress::new_from_array(address),
                    owner: NativeAddress::new_from_array(*owner.as_array()),
                    lamports: 1,
                    data_len: data.len() as u64,
                });
                core::ptr::copy_nonoverlapping(
                    data.as_ptr(),
                    (raw as *mut u8).add(RuntimeAccount::SIZE),
                    data.len(),
                );
            }
            Self { backing }
        }

        fn view(&mut self) -> AccountView<'_> {
            let raw = self.backing.as_mut_ptr() as *mut RuntimeAccount;
            // SAFETY: `raw` points at the record written in `new`, which
            // lives as long as `self`.
            AccountView::from_backend(unsafe { NativeAccountView::new_unchecked(raw) })
        }
    }

    const MINT: [u8; 32] = [7; 32];
    const HOLDER: [u8; 32] = [9; 32];

    fn token_bytes(len: usize) -> std::vec::Vec<u8> {
        let mut data = std::vec![0u8; len];
        data[..32].copy_from_slice(&MINT);
        data[32..64].copy_from_slice(&HOLDER);
        data[STATE_OFFSET] = 1;
        if len > SPL_TOKEN_ACCOUNT_LEN {
            data[ACCOUNT_TYPE_OFFSET] = ACCOUNT_TYPE_TOKEN;
        }
        data
    }

    fn checked(
        program: TokenProgram,
        owner: &Address,
        data: &[u8],
        untouched: bool,
    ) -> ProgramResult {
        let mut mint = Host::new(MINT, program.address(), &[0u8; SPL_MINT_LEN]);
        let mut account = Host::new([3; 32], owner, data);
        let mint = mint.view();
        let account = account.view();
        let holder = Address::new_from_array(HOLDER);
        let plan = TokenAccountPlan {
            program,
            mint: &mint,
            authority: &holder,
            immutable_owner: false,
        };
        if untouched {
            plan.check_untouched(&account)
        } else {
            plan.check(&account)
        }
    }

    #[test]
    fn an_account_create_would_have_left_passes_both_checks() {
        for untouched in [false, true] {
            assert_eq!(
                checked(
                    TokenProgram::Legacy,
                    &TOKEN_PROGRAM_ID,
                    &token_bytes(165),
                    untouched
                ),
                Ok(())
            );
            assert_eq!(
                checked(
                    TokenProgram::Token2022,
                    &TOKEN_2022_PROGRAM_ID,
                    &token_bytes(170),
                    untouched
                ),
                Ok(())
            );
        }
    }

    #[test]
    fn a_frozen_account_is_still_the_planned_account() {
        let mut data = token_bytes(165);
        data[STATE_OFFSET] = 2;
        assert_eq!(
            checked(TokenProgram::Legacy, &TOKEN_PROGRAM_ID, &data, true),
            Ok(())
        );
    }

    #[test]
    fn the_other_token_program_is_refused_before_the_bytes_are_read() {
        assert_eq!(
            checked(
                TokenProgram::Legacy,
                &TOKEN_2022_PROGRAM_ID,
                &token_bytes(165),
                false
            ),
            Err(ProgramError::IncorrectProgramId)
        );
    }

    #[test]
    fn mint_and_authority_are_each_checked() {
        let mut data = token_bytes(165);
        data[0] ^= 1;
        assert_eq!(
            checked(TokenProgram::Legacy, &TOKEN_PROGRAM_ID, &data, false),
            Err(ProgramError::InvalidAccountData)
        );
        let mut data = token_bytes(165);
        data[32] ^= 1;
        assert_eq!(
            checked(TokenProgram::Legacy, &TOKEN_PROGRAM_ID, &data, false),
            Err(ProgramError::IncorrectAuthority)
        );
    }

    #[test]
    fn an_uninitialized_or_malformed_state_is_refused() {
        let mut data = token_bytes(165);
        data[STATE_OFFSET] = 0;
        assert_eq!(
            checked(TokenProgram::Legacy, &TOKEN_PROGRAM_ID, &data, false),
            Err(ProgramError::UninitializedAccount)
        );
        data[STATE_OFFSET] = 3;
        assert_eq!(
            checked(TokenProgram::Legacy, &TOKEN_PROGRAM_ID, &data, false),
            Err(ProgramError::InvalidAccountData)
        );
    }

    #[test]
    fn a_delegate_or_close_authority_fails_only_the_untouched_check() {
        for tag in [DELEGATE_TAG_OFFSET, CLOSE_AUTHORITY_TAG_OFFSET] {
            let mut data = token_bytes(165);
            data[tag] = 1;
            assert_eq!(
                checked(TokenProgram::Legacy, &TOKEN_PROGRAM_ID, &data, false),
                Ok(())
            );
            assert_eq!(
                checked(TokenProgram::Legacy, &TOKEN_PROGRAM_ID, &data, true),
                Err(ProgramError::IncorrectAuthority)
            );
            // A tag that is neither "none" nor "some" counts as present.
            data[tag] = 0;
            data[tag + 3] = 0x80;
            assert_eq!(
                checked(TokenProgram::Legacy, &TOKEN_PROGRAM_ID, &data, true),
                Err(ProgramError::IncorrectAuthority)
            );
        }
    }

    /// A holder can turn on required memos, the CPI guard or confidential
    /// transfers on its own Token-2022 account, and handing the account on
    /// keeps them. An account that carries one was not left as created.
    #[test]
    fn a_holder_configured_extension_fails_only_the_untouched_check() {
        for extension in [
            EXT_MEMO_TRANSFER,
            EXT_CPI_GUARD,
            EXT_CONFIDENTIAL_TRANSFER_ACCOUNT,
        ] {
            // Base account, account-type byte, then one TLV entry with a
            // one-byte value.
            let mut data = token_bytes(TLV_OFFSET + 5);
            data[TLV_OFFSET..TLV_OFFSET + 2].copy_from_slice(&extension.to_le_bytes());
            data[TLV_OFFSET + 2..TLV_OFFSET + 4].copy_from_slice(&1u16.to_le_bytes());
            assert_eq!(
                checked(
                    TokenProgram::Token2022,
                    &TOKEN_2022_PROGRAM_ID,
                    &data,
                    false
                ),
                Ok(())
            );
            assert_eq!(
                checked(TokenProgram::Token2022, &TOKEN_2022_PROGRAM_ID, &data, true),
                Err(ProgramError::InvalidAccountData),
                "extension {extension}"
            );
        }
        // The immutable owner is what creation itself can leave.
        let mut data = token_bytes(TLV_OFFSET + 4);
        data[TLV_OFFSET..TLV_OFFSET + 2].copy_from_slice(&EXT_IMMUTABLE_OWNER.to_le_bytes());
        assert_eq!(
            checked(TokenProgram::Token2022, &TOKEN_2022_PROGRAM_ID, &data, true),
            Ok(())
        );
    }

    #[test]
    fn shapes_that_are_not_token_accounts_are_refused() {
        // A mint under SPL Token.
        assert_eq!(
            checked(
                TokenProgram::Legacy,
                &TOKEN_PROGRAM_ID,
                &[0u8; SPL_MINT_LEN],
                false
            ),
            Err(ProgramError::AccountDataTooSmall)
        );
        // SPL Token accounts are never longer than 165 bytes.
        assert_eq!(
            checked(
                TokenProgram::Legacy,
                &TOKEN_PROGRAM_ID,
                &token_bytes(170),
                false
            ),
            Err(ProgramError::InvalidAccountData)
        );
        // An extended Token-2022 mint says "mint" in the account-type byte.
        let mut mint_like = token_bytes(200);
        mint_like[ACCOUNT_TYPE_OFFSET] = 1;
        assert_eq!(
            checked(
                TokenProgram::Token2022,
                &TOKEN_2022_PROGRAM_ID,
                &mint_like,
                false
            ),
            Err(ProgramError::InvalidAccountData)
        );
        // 355 bytes is a multisig whatever byte 165 holds.
        assert_eq!(
            checked(
                TokenProgram::Token2022,
                &TOKEN_2022_PROGRAM_ID,
                &token_bytes(TOKEN_MULTISIG_LEN),
                false
            ),
            Err(ProgramError::InvalidAccountData)
        );
    }

    #[test]
    fn spl_token_and_plain_token_2022_mints_need_no_size_query() {
        for (program, mint_len, expected) in [
            (TokenProgram::Legacy, SPL_MINT_LEN, 165),
            (TokenProgram::Legacy, 300, 165),
            (TokenProgram::Token2022, SPL_MINT_LEN, 165),
        ] {
            let mut mint = Host::new(MINT, program.address(), &std::vec![0u8; mint_len]);
            let mint = mint.view();
            let holder = Address::new_from_array(HOLDER);
            let plan = TokenAccountPlan {
                program,
                mint: &mint,
                authority: &holder,
                immutable_owner: false,
            };
            assert_eq!(plan.space(), Ok(expected));
        }
    }

    fn mint_bytes(decimals: u8, authority: [u8; 32], freeze: Option<[u8; 32]>) -> [u8; 82] {
        let mut data = [0u8; 82];
        data[0] = 1;
        data[4..36].copy_from_slice(&authority);
        data[44] = decimals;
        data[45] = 1;
        if let Some(freeze) = freeze {
            data[46] = 1;
            data[50..82].copy_from_slice(&freeze);
        }
        data
    }

    fn mint_checked(
        program: TokenProgram,
        owner: &Address,
        data: &[u8],
        freeze: Option<[u8; 32]>,
    ) -> ProgramResult {
        let mut mint = Host::new(MINT, owner, data);
        let mint = mint.view();
        let authority = Address::new_from_array(HOLDER);
        let freeze = freeze.map(Address::new_from_array);
        crate::token_mint::MintConfig {
            decimals: 6,
            mint_authority: &authority,
            freeze_authority: freeze.as_ref(),
        }
        .check(program, &mint)
    }

    #[test]
    fn a_mint_is_recognised_by_its_whole_configuration() {
        let plain = mint_bytes(6, HOLDER, None);
        assert_eq!(
            mint_checked(TokenProgram::Legacy, &TOKEN_PROGRAM_ID, &plain, None),
            Ok(())
        );
        let frozen = mint_bytes(6, HOLDER, Some([5; 32]));
        assert_eq!(
            mint_checked(
                TokenProgram::Legacy,
                &TOKEN_PROGRAM_ID,
                &frozen,
                Some([5; 32])
            ),
            Ok(())
        );
        // A freeze authority nobody configured, a different one, and a
        // missing one are all a different mint.
        assert_eq!(
            mint_checked(TokenProgram::Legacy, &TOKEN_PROGRAM_ID, &frozen, None),
            Err(ProgramError::IncorrectAuthority)
        );
        assert_eq!(
            mint_checked(
                TokenProgram::Legacy,
                &TOKEN_PROGRAM_ID,
                &frozen,
                Some([6; 32])
            ),
            Err(ProgramError::IncorrectAuthority)
        );
        assert_eq!(
            mint_checked(
                TokenProgram::Legacy,
                &TOKEN_PROGRAM_ID,
                &plain,
                Some([5; 32])
            ),
            Err(ProgramError::IncorrectAuthority)
        );
        assert_eq!(
            mint_checked(
                TokenProgram::Legacy,
                &TOKEN_PROGRAM_ID,
                &mint_bytes(9, HOLDER, None),
                None
            ),
            Err(ProgramError::InvalidAccountData)
        );
        assert_eq!(
            mint_checked(
                TokenProgram::Legacy,
                &TOKEN_PROGRAM_ID,
                &mint_bytes(6, [1; 32], None),
                None
            ),
            Err(ProgramError::IncorrectAuthority)
        );
        // No mint authority at all is not this mint either.
        let mut fixed_supply = plain;
        fixed_supply[0] = 0;
        assert_eq!(
            mint_checked(TokenProgram::Legacy, &TOKEN_PROGRAM_ID, &fixed_supply, None),
            Err(ProgramError::IncorrectAuthority)
        );
        let mut blank = plain;
        blank[45] = 0;
        assert_eq!(
            mint_checked(TokenProgram::Legacy, &TOKEN_PROGRAM_ID, &blank, None),
            Err(ProgramError::UninitializedAccount)
        );
        assert_eq!(
            mint_checked(TokenProgram::Legacy, &TOKEN_2022_PROGRAM_ID, &plain, None),
            Err(ProgramError::IncorrectProgramId)
        );
    }

    #[test]
    fn a_mint_check_knows_a_mint_from_a_token_account() {
        // 165 bytes under either program is a token account, whatever its
        // first 82 bytes say.
        let mut padded = std::vec![0u8; 165];
        padded[..82].copy_from_slice(&mint_bytes(6, HOLDER, None));
        for (program, owner) in [
            (TokenProgram::Legacy, TOKEN_PROGRAM_ID),
            (TokenProgram::Token2022, TOKEN_2022_PROGRAM_ID),
        ] {
            assert_eq!(
                mint_checked(program, &owner, &padded, None),
                Err(ProgramError::InvalidAccountData)
            );
        }
        // An extended Token-2022 mint says so in the account-type byte.
        let mut extended = std::vec![0u8; 242];
        extended[..82].copy_from_slice(&mint_bytes(6, HOLDER, None));
        extended[ACCOUNT_TYPE_OFFSET] = 1;
        assert_eq!(
            mint_checked(
                TokenProgram::Token2022,
                &TOKEN_2022_PROGRAM_ID,
                &extended,
                None
            ),
            Ok(())
        );
        extended[ACCOUNT_TYPE_OFFSET] = ACCOUNT_TYPE_TOKEN;
        assert_eq!(
            mint_checked(
                TokenProgram::Token2022,
                &TOKEN_2022_PROGRAM_ID,
                &extended,
                None
            ),
            Err(ProgramError::InvalidAccountData)
        );
        // SPL Token mints are never longer than 82 bytes.
        extended[ACCOUNT_TYPE_OFFSET] = 1;
        assert_eq!(
            mint_checked(TokenProgram::Legacy, &TOKEN_PROGRAM_ID, &extended, None),
            Err(ProgramError::InvalidAccountData)
        );
        assert_eq!(
            mint_checked(TokenProgram::Legacy, &TOKEN_PROGRAM_ID, &[0u8; 40], None),
            Err(ProgramError::AccountDataTooSmall)
        );
    }

    #[test]
    fn create_refuses_a_payer_that_names_itself() {
        let holder = Address::new_from_array(HOLDER);
        let mut mint = Host::new(MINT, &TOKEN_PROGRAM_ID, &[0u8; SPL_MINT_LEN]);
        let mut payer = Host::new([1; 32], &Address::default(), &[]);
        let (mint, payer) = (mint.view(), payer.view());
        let plan = TokenAccountPlan {
            program: TokenProgram::Legacy,
            mint: &mint,
            authority: &holder,
            immutable_owner: false,
        };
        assert_eq!(
            plan.create(&payer, &payer, &[]),
            Err(ProgramError::InvalidArgument)
        );
    }

    #[test]
    fn create_refuses_a_mint_of_the_other_program_and_a_used_address() {
        let holder = Address::new_from_array(HOLDER);
        let mut mint = Host::new(MINT, &TOKEN_2022_PROGRAM_ID, &[0u8; SPL_MINT_LEN]);
        let mut payer = Host::new([1; 32], &Address::default(), &[]);
        let mut fresh = Host::new([2; 32], &Address::default(), &[]);
        let (mint, payer, fresh) = (mint.view(), payer.view(), fresh.view());
        let plan = TokenAccountPlan {
            program: TokenProgram::Legacy,
            mint: &mint,
            authority: &holder,
            immutable_owner: false,
        };
        assert_eq!(
            plan.create(&payer, &fresh, &[]),
            Err(ProgramError::IncorrectProgramId)
        );

        let mut mint = Host::new(MINT, &TOKEN_PROGRAM_ID, &[0u8; SPL_MINT_LEN]);
        let mut used = Host::new([4; 32], &Address::default(), &[0u8; 8]);
        let (mint, used) = (mint.view(), used.view());
        let plan = TokenAccountPlan {
            program: TokenProgram::Legacy,
            mint: &mint,
            authority: &holder,
            immutable_owner: false,
        };
        assert_eq!(
            plan.create(&payer, &used, &[]),
            Err(ProgramError::AccountAlreadyInitialized)
        );
    }
}
