//! Token accounts, mints and associated token accounts created by generated
//! `init` and `init_if_needed` code, run against the SPL Token, Token-2022
//! and Associated Token Account programs.
use mollusk_svm::{program::loader_keys::LOADER_V3, result::InstructionResult, Mollusk};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_instruction_error::InstructionError;
use solana_pubkey::Pubkey;
use spl_token_2022_interface::{
    extension::{BaseStateWithExtensions, ExtensionType, StateWithExtensions},
    state::{Account as TokenAccount, AccountState, Mint},
};

const TOKEN: Pubkey = mollusk_svm_programs_token::token::ID;
const TOKEN_2022: Pubkey = mollusk_svm_programs_token::token2022::ID;
const ASSOCIATED: Pubkey = mollusk_svm_programs_token::associated_token::ID;
const SYSTEM: Pubkey = Pubkey::new_from_array([0; 32]);

struct Harness {
    svm: Mollusk,
    program: Pubkey,
}

impl Harness {
    fn new() -> Self {
        let elf = std::fs::read(
            std::env::var("HOPPER_TOKEN_INIT_SBF").expect("set HOPPER_TOKEN_INIT_SBF"),
        )
        .unwrap();
        let program = Pubkey::new_unique();
        let mut svm = Mollusk::default();
        svm.add_program_with_loader_and_elf(&program, &LOADER_V3, &elf);
        mollusk_svm_programs_token::token::add_program(&mut svm);
        // The bundled Token-2022 is older than the one on mainnet. Point
        // HOPPER_TOKEN_2022_ELF at a dump of the deployed program to run
        // the same tests against it.
        match std::env::var("HOPPER_TOKEN_2022_ELF") {
            Ok(path) => svm.add_program_with_loader_and_elf(
                &TOKEN_2022,
                &LOADER_V3,
                &std::fs::read(path).unwrap(),
            ),
            Err(_) => mollusk_svm_programs_token::token2022::add_program(&mut svm),
        }
        mollusk_svm_programs_token::associated_token::add_program(&mut svm);
        Self { svm, program }
    }

    fn rent(&self, len: usize) -> u64 {
        self.svm.rent().minimum_balance(len)
    }

    fn run(&self, data: &[u8], accounts: &[Slot]) -> InstructionResult {
        let metas = accounts
            .iter()
            .map(|slot| AccountMeta {
                pubkey: slot.key,
                is_signer: slot.signer,
                is_writable: slot.writable,
            })
            .collect();
        let keyed: Vec<(Pubkey, Account)> = accounts
            .iter()
            .map(|slot| (slot.key, slot.account.clone()))
            .collect();
        self.svm.process_instruction(
            &Instruction::new_with_bytes(self.program, data, metas),
            &keyed,
        )
    }
}

#[derive(Clone)]
struct Slot {
    key: Pubkey,
    account: Account,
    signer: bool,
    writable: bool,
}

fn slot(key: Pubkey, account: Account, signer: bool, writable: bool) -> Slot {
    Slot {
        key,
        account,
        signer,
        writable,
    }
}

fn wallet(lamports: u64) -> Account {
    Account::empty(lamports, &SYSTEM)
}

fn program_account(id: Pubkey) -> Slot {
    let account = if id == TOKEN {
        mollusk_svm_programs_token::token::account()
    } else if id == TOKEN_2022 {
        mollusk_svm_programs_token::token2022::account()
    } else if id == ASSOCIATED {
        mollusk_svm_programs_token::associated_token::account()
    } else {
        mollusk_svm::program::keyed_account_for_system_program().1
    };
    slot(id, account, false, false)
}

/// An initialized mint with no extensions, owned by `program`.
fn plain_mint(h: &Harness, program: Pubkey) -> Account {
    let mut mint = Account::new_with_data(h.rent(82), vec![0; 82], &program);
    mint.data[0] = 1;
    mint.data[4..36].copy_from_slice(&[0x4d; 32]);
    mint.data[44] = 6;
    mint.data[45] = 1;
    mint
}

/// An initialized, empty token account of `len` bytes.
fn token_account(
    h: &Harness,
    program: Pubkey,
    mint: Pubkey,
    holder: Pubkey,
    len: usize,
) -> Account {
    let mut account = Account::new_with_data(h.rent(len), vec![0; len], &program);
    account.data[..32].copy_from_slice(mint.as_ref());
    account.data[32..64].copy_from_slice(holder.as_ref());
    account.data[108] = 1;
    if len > 165 {
        account.data[165] = 2;
    }
    account
}

fn parsed(account: &Account) -> TokenAccount {
    StateWithExtensions::<TokenAccount>::unpack(&account.data)
        .unwrap()
        .base
}

fn extensions_of_account(account: &Account) -> Vec<ExtensionType> {
    StateWithExtensions::<TokenAccount>::unpack(&account.data)
        .unwrap()
        .get_extension_types()
        .unwrap()
}

/// Assert that `account` is exactly what creation leaves: owned by the token
/// program, funded with the rent for its size and nothing more, empty, and
/// carrying no authority but its holder.
fn assert_fresh(h: &Harness, account: &Account, program: Pubkey, mint: Pubkey, holder: Pubkey) {
    assert_eq!(account.owner, program);
    assert_eq!(account.lamports, h.rent(account.data.len()));
    let state = parsed(account);
    assert_eq!(state.mint, mint);
    assert_eq!(state.owner, holder);
    assert_eq!(state.amount, 0);
    assert_eq!(state.state, AccountState::Initialized);
    assert!(state.delegate.is_none());
    assert!(state.close_authority.is_none());
    assert!(state.is_native.is_none());
}

/// Accounts for the two instructions that take a vault at a signing address.
fn vault_accounts(h: &Harness, mint_owner: Pubkey, vault: Account, vault_signs: bool) -> Vec<Slot> {
    vec![
        slot(
            Pubkey::new_from_array([1; 32]),
            wallet(1_000_000_000),
            true,
            true,
        ),
        slot(
            Pubkey::new_from_array([2; 32]),
            plain_mint(h, mint_owner),
            false,
            false,
        ),
        slot(Pubkey::new_from_array([3; 32]), wallet(0), false, false),
        slot(Pubkey::new_from_array([4; 32]), vault, vault_signs, true),
        program_account(TOKEN),
        program_account(SYSTEM),
    ]
}

#[test]
#[ignore = "requires compiled HOPPER_TOKEN_INIT_SBF fixture"]
fn a_signing_address_becomes_a_token_account() {
    let h = Harness::new();
    for prefund in [0, 1_000, h.rent(165), h.rent(165) + 77] {
        let accounts = vault_accounts(&h, TOKEN, wallet(prefund), true);
        let result = h.run(&[0], &accounts);
        assert_eq!(result.raw_result, Ok(()), "prefund {prefund}");
        let vault = result.get_account(&accounts[3].key).unwrap();
        assert_eq!(vault.owner, TOKEN);
        assert_eq!(vault.data.len(), 165);
        // The payer covers the shortfall and no more; lamports already at
        // the address stay there.
        let shortfall = h.rent(165).saturating_sub(prefund);
        assert_eq!(vault.lamports, prefund + shortfall);
        assert_eq!(
            result.get_account(&accounts[0].key).unwrap().lamports,
            1_000_000_000 - shortfall
        );
        let state = parsed(vault);
        assert_eq!(state.mint, accounts[1].key);
        assert_eq!(state.owner, accounts[2].key);
        assert_eq!(state.state, AccountState::Initialized);
        assert!(state.delegate.is_none() && state.close_authority.is_none());
        println!(
            "token account at a signing address, prefund {prefund}: {} CU",
            result.compute_units_consumed
        );
    }
}

#[test]
#[ignore = "requires compiled HOPPER_TOKEN_INIT_SBF fixture"]
fn creation_is_refused_before_anything_is_paid_for() {
    let h = Harness::new();
    let refused = |label: &str, accounts: &[Slot], expected: InstructionError| {
        let result = h.run(&[0], accounts);
        assert_eq!(result.raw_result, Err(expected), "{label}");
    };

    // The new address has to sign: the context declares it `Signer`.
    refused(
        "vault does not sign",
        &vault_accounts(&h, TOKEN, wallet(0), false),
        InstructionError::MissingRequiredSignature,
    );
    // A mint of the other token program cannot have an SPL Token account.
    refused(
        "mint under Token-2022",
        &vault_accounts(&h, TOKEN_2022, wallet(0), true),
        InstructionError::IncorrectProgramId,
    );
    // An address that already holds data is not created again.
    let mint = Pubkey::new_from_array([2; 32]);
    let holder = Pubkey::new_from_array([3; 32]);
    refused(
        "vault already exists",
        &vault_accounts(&h, TOKEN, token_account(&h, TOKEN, mint, holder, 165), true),
        InstructionError::AccountAlreadyInitialized,
    );
    // `Program<'info, TokenId>` pins the program slot.
    let mut accounts = vault_accounts(&h, TOKEN, wallet(0), true);
    accounts[4] = program_account(TOKEN_2022);
    refused(
        "token program slot holds Token-2022",
        &accounts,
        InstructionError::IncorrectProgramId,
    );
}

#[test]
#[ignore = "requires compiled HOPPER_TOKEN_INIT_SBF fixture"]
fn an_existing_account_at_a_signing_address_must_be_untouched() {
    let h = Harness::new();
    let mint = Pubkey::new_from_array([2; 32]);
    let holder = Pubkey::new_from_array([3; 32]);

    // Nothing there yet: it is created, and it has to sign for that.
    let accounts = vault_accounts(&h, TOKEN, wallet(0), true);
    let created = h.run(&[1], &accounts);
    assert_eq!(created.raw_result, Ok(()));
    assert_fresh(
        &h,
        created.get_account(&accounts[3].key).unwrap(),
        TOKEN,
        mint,
        holder,
    );

    // The account creation leaves is accepted as it is, without a
    // signature, and nothing moves.
    let existing = token_account(&h, TOKEN, mint, holder, 165);
    let accounts = vault_accounts(&h, TOKEN, existing.clone(), false);
    let kept = h.run(&[1], &accounts);
    assert_eq!(kept.raw_result, Ok(()));
    assert_eq!(kept.get_account(&accounts[3].key).unwrap(), &existing);
    assert_eq!(
        kept.get_account(&accounts[0].key).unwrap().lamports,
        1_000_000_000
    );
    println!(
        "existing token account accepted: {} CU",
        kept.compute_units_consumed
    );

    // A balance and a frozen state are things an untouched account can have.
    let mut funded = existing.clone();
    funded.data[64..72].copy_from_slice(&500u64.to_le_bytes());
    funded.data[108] = 2;
    assert_eq!(
        h.run(&[1], &vault_accounts(&h, TOKEN, funded, false))
            .raw_result,
        Ok(())
    );

    let refused = |label: &str, change: &dyn Fn(&mut Account), expected: InstructionError| {
        let mut account = existing.clone();
        change(&mut account);
        let accounts = vault_accounts(&h, TOKEN, account, false);
        let result = h.run(&[1], &accounts);
        assert_eq!(result.raw_result, Err(expected), "{label}");
    };
    // Someone created this account, approved a delegate, and only then gave
    // it to the holder. The mint and the holder match; the delegate could
    // still take the tokens.
    refused(
        "delegate",
        &|a| {
            a.data[72] = 1;
            a.data[76..108].copy_from_slice(&[9; 32]);
            a.data[121..129].copy_from_slice(&u64::MAX.to_le_bytes());
        },
        InstructionError::IncorrectAuthority,
    );
    refused(
        "close authority",
        &|a| {
            a.data[129] = 1;
            a.data[133..165].copy_from_slice(&[9; 32]);
        },
        InstructionError::IncorrectAuthority,
    );
    refused(
        "another mint",
        &|a| a.data[0] ^= 1,
        InstructionError::InvalidAccountData,
    );
    refused(
        "another holder",
        &|a| a.data[32] ^= 1,
        InstructionError::IncorrectAuthority,
    );
    refused(
        "uninitialized",
        &|a| a.data[108] = 0,
        InstructionError::UninitializedAccount,
    );
    refused(
        "the other token program",
        &|a| a.owner = TOKEN_2022,
        InstructionError::IncorrectProgramId,
    );
    refused(
        "not a token account",
        &|a| a.data.truncate(82),
        InstructionError::AccountDataTooSmall,
    );
}

fn derived_vault(h: &Harness, mint: Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[b"vault", mint.as_ref()], &h.program).0
}

fn derived_accounts(
    token_program: Pubkey,
    mint: (Pubkey, Account),
    vault: (Pubkey, Account),
) -> Vec<Slot> {
    vec![
        slot(
            Pubkey::new_from_array([1; 32]),
            wallet(1_000_000_000),
            true,
            true,
        ),
        slot(mint.0, mint.1, false, false),
        slot(Pubkey::new_from_array([3; 32]), wallet(0), false, false),
        slot(vault.0, vault.1, false, true),
        program_account(token_program),
        program_account(SYSTEM),
    ]
}

/// Accounts for the derived Token-2022 mint with three extensions.
fn mint_accounts(h: &Harness, mint: Account) -> Vec<Slot> {
    let authority = Pubkey::new_from_array([6; 32]);
    let address = Pubkey::find_program_address(&[b"mint", authority.as_ref()], &h.program).0;
    vec![
        slot(
            Pubkey::new_from_array([1; 32]),
            wallet(1_000_000_000),
            true,
            true,
        ),
        slot(authority, wallet(0), false, false),
        slot(address, mint, false, true),
        program_account(TOKEN_2022),
        program_account(SYSTEM),
    ]
}

/// The extended mint the fixture itself creates.
fn extended_mint(h: &Harness) -> (Pubkey, Account) {
    let accounts = mint_accounts(h, wallet(0));
    let result = h.run(&[8], &accounts);
    assert_eq!(result.raw_result, Ok(()));
    (
        accounts[2].key,
        result.get_account(&accounts[2].key).unwrap().clone(),
    )
}

#[test]
#[ignore = "requires compiled HOPPER_TOKEN_INIT_SBF fixture"]
fn a_derived_address_is_created_under_either_token_program() {
    let h = Harness::new();
    let holder = Pubkey::new_from_array([3; 32]);
    for program in [TOKEN, TOKEN_2022] {
        let mint = Pubkey::new_from_array([2; 32]);
        let vault = derived_vault(&h, mint);
        let accounts =
            derived_accounts(program, (mint, plain_mint(&h, program)), (vault, wallet(0)));
        let result = h.run(&[2], &accounts);
        assert_eq!(result.raw_result, Ok(()), "{program}");
        let created = result.get_account(&vault).unwrap();
        // A mint without extensions needs no size query under either program.
        assert_eq!(created.data.len(), 165);
        assert_fresh(&h, created, program, mint, holder);
        println!(
            "derived token account under {program}: {} CU",
            result.compute_units_consumed
        );

        // The address is the one the seeds give and no other.
        let stranger = Pubkey::new_unique();
        let accounts = derived_accounts(
            program,
            (mint, plain_mint(&h, program)),
            (stranger, wallet(0)),
        );
        assert!(h.run(&[2], &accounts).raw_result.is_err());

        // The mint and the token program have to agree.
        let other = if program == TOKEN { TOKEN_2022 } else { TOKEN };
        let accounts = derived_accounts(program, (mint, plain_mint(&h, other)), (vault, wallet(0)));
        assert_eq!(
            h.run(&[2], &accounts).raw_result,
            Err(InstructionError::IncorrectProgramId)
        );
    }

    // A program that is not a token program is never called.
    let mint = Pubkey::new_from_array([2; 32]);
    let mut accounts = derived_accounts(
        TOKEN,
        (mint, plain_mint(&h, TOKEN)),
        (derived_vault(&h, mint), wallet(0)),
    );
    accounts[4] = program_account(ASSOCIATED);
    assert_eq!(
        h.run(&[2], &accounts).raw_result,
        Err(InstructionError::IncorrectProgramId)
    );
}

#[test]
#[ignore = "requires compiled HOPPER_TOKEN_INIT_SBF fixture"]
fn a_token_2022_account_gets_the_size_its_mint_requires() {
    let h = Harness::new();
    let (mint, mint_account) = extended_mint(&h);
    let vault = derived_vault(&h, mint);
    let accounts = derived_accounts(TOKEN_2022, (mint, mint_account), (vault, wallet(0)));
    let result = h.run(&[2], &accounts);
    assert_eq!(result.raw_result, Ok(()));
    let created = result.get_account(&vault).unwrap();
    // A non-transferable mint makes every account carry two extensions. The
    // size comes from the token program, so it matches whatever the program
    // requires for this mint.
    let required = [
        ExtensionType::NonTransferableAccount,
        ExtensionType::ImmutableOwner,
    ];
    let mut found = extensions_of_account(created);
    found.sort_by_key(|extension| *extension as u16);
    let mut expected = required.to_vec();
    expected.sort_by_key(|extension| *extension as u16);
    assert_eq!(found, expected);
    assert_eq!(
        created.data.len(),
        ExtensionType::try_calculate_account_len::<TokenAccount>(&required).unwrap()
    );
    assert_fresh(&h, created, TOKEN_2022, mint, accounts[2].key);
    println!(
        "token account for an extended Token-2022 mint, {} bytes: {} CU",
        created.data.len(),
        result.compute_units_consumed
    );
}

#[test]
#[ignore = "requires compiled HOPPER_TOKEN_INIT_SBF fixture"]
fn an_existing_derived_account_carries_nothing_an_earlier_holder_set() {
    let h = Harness::new();
    let mint = Pubkey::new_from_array([2; 32]);
    let holder = Pubkey::new_from_array([3; 32]);
    let vault = derived_vault(&h, mint);

    let accounts = derived_accounts(TOKEN, (mint, plain_mint(&h, TOKEN)), (vault, wallet(0)));
    let created = h.run(&[3], &accounts);
    assert_eq!(created.raw_result, Ok(()));
    assert_fresh(
        &h,
        created.get_account(&vault).unwrap(),
        TOKEN,
        mint,
        holder,
    );

    // The account as creation left it is accepted and not rewritten.
    let untouched = created.get_account(&vault).unwrap().clone();
    let accounts = derived_accounts(
        TOKEN,
        (mint, plain_mint(&h, TOKEN)),
        (vault, untouched.clone()),
    );
    let kept = h.run(&[3], &accounts);
    assert_eq!(kept.raw_result, Ok(()));
    assert_eq!(kept.get_account(&vault).unwrap(), &untouched);
    println!(
        "existing token account at a derived address: {} CU",
        kept.compute_units_consumed
    );

    // These seeds name the mint and not the holder, so the account may have
    // been created through this instruction for someone else, who set a
    // close authority and handed it on. The handover keeps that authority.
    let mut closable = untouched.clone();
    closable.data[129] = 1;
    closable.data[133..165].copy_from_slice(&[9; 32]);
    let accounts = derived_accounts(TOKEN, (mint, plain_mint(&h, TOKEN)), (vault, closable));
    assert_eq!(
        h.run(&[3], &accounts).raw_result,
        Err(InstructionError::IncorrectAuthority)
    );

    let mut delegated = untouched.clone();
    delegated.data[72] = 1;
    delegated.data[76..108].copy_from_slice(&[9; 32]);
    let accounts = derived_accounts(TOKEN, (mint, plain_mint(&h, TOKEN)), (vault, delegated));
    assert_eq!(
        h.run(&[3], &accounts).raw_result,
        Err(InstructionError::IncorrectAuthority)
    );

    let mut other_holder = untouched.clone();
    other_holder.data[32] ^= 1;
    let accounts = derived_accounts(TOKEN, (mint, plain_mint(&h, TOKEN)), (vault, other_holder));
    assert_eq!(
        h.run(&[3], &accounts).raw_result,
        Err(InstructionError::IncorrectAuthority)
    );
}

#[test]
#[ignore = "requires compiled HOPPER_TOKEN_INIT_SBF fixture"]
fn an_immutable_owner_account_is_created_before_the_handler_runs() {
    let h = Harness::new();
    for (program, len) in [(TOKEN, 165), (TOKEN_2022, 170)] {
        let mut accounts = vault_accounts(&h, program, wallet(0), true);
        accounts[4] = program_account(program);
        let result = h.run(&[4], &accounts);
        assert_eq!(result.raw_result, Ok(()), "{program}");
        let vault = result.get_account(&accounts[3].key).unwrap();
        assert_eq!(vault.data.len(), len);
        assert_fresh(&h, vault, program, accounts[1].key, accounts[2].key);
        if program == TOKEN_2022 {
            assert_eq!(
                extensions_of_account(vault),
                vec![ExtensionType::ImmutableOwner]
            );
        }
        println!(
            "immutable-owner token account under {program}: {} CU",
            result.compute_units_consumed
        );
    }
}

fn associated_address(wallet: Pubkey, mint: Pubkey, token_program: Pubkey) -> Pubkey {
    Pubkey::find_program_address(
        &[wallet.as_ref(), token_program.as_ref(), mint.as_ref()],
        &ASSOCIATED,
    )
    .0
}

fn associated_accounts(h: &Harness, token_program: Pubkey, tokens: (Pubkey, Account)) -> Vec<Slot> {
    vec![
        slot(
            Pubkey::new_from_array([1; 32]),
            wallet(1_000_000_000),
            true,
            true,
        ),
        slot(Pubkey::new_from_array([7; 32]), wallet(0), false, false),
        slot(
            Pubkey::new_from_array([2; 32]),
            plain_mint(h, token_program),
            false,
            false,
        ),
        slot(tokens.0, tokens.1, false, true),
        program_account(token_program),
        program_account(ASSOCIATED),
        program_account(SYSTEM),
    ]
}

#[test]
#[ignore = "requires compiled HOPPER_TOKEN_INIT_SBF fixture"]
fn an_associated_token_account_is_created_for_its_wallet() {
    let h = Harness::new();
    let owner = Pubkey::new_from_array([7; 32]);
    let mint = Pubkey::new_from_array([2; 32]);
    for (program, len) in [(TOKEN, 165), (TOKEN_2022, 170)] {
        let address = associated_address(owner, mint, program);
        let accounts = associated_accounts(&h, program, (address, wallet(0)));
        let result = h.run(&[5], &accounts);
        assert_eq!(result.raw_result, Ok(()), "{program}");
        let tokens = result.get_account(&address).unwrap();
        assert_eq!(tokens.data.len(), len);
        assert_fresh(&h, tokens, program, mint, owner);
        println!(
            "associated token account under {program}: {} CU",
            result.compute_units_consumed
        );

        // Any other address is refused by the program that derives it.
        let accounts = associated_accounts(&h, program, (Pubkey::new_unique(), wallet(0)));
        assert!(h.run(&[5], &accounts).raw_result.is_err());

        // `init` does not accept an account that is already there.
        let accounts = associated_accounts(
            &h,
            program,
            (address, token_account(&h, program, mint, owner, len)),
        );
        assert!(h.run(&[5], &accounts).raw_result.is_err());
    }
}

#[test]
#[ignore = "requires compiled HOPPER_TOKEN_INIT_SBF fixture"]
fn an_existing_associated_account_is_checked_against_its_wallet() {
    let h = Harness::new();
    let owner = Pubkey::new_from_array([7; 32]);
    let mint = Pubkey::new_from_array([2; 32]);
    let address = associated_address(owner, mint, TOKEN);

    let accounts = associated_accounts(&h, TOKEN, (address, wallet(0)));
    let created = h.run(&[6], &accounts);
    assert_eq!(created.raw_result, Ok(()));
    assert_fresh(
        &h,
        created.get_account(&address).unwrap(),
        TOKEN,
        mint,
        owner,
    );

    // Already there: accepted, with the delegate its wallet approved, and
    // nothing is paid.
    let mut existing = token_account(&h, TOKEN, mint, owner, 165);
    existing.data[72] = 1;
    existing.data[76..108].copy_from_slice(&[9; 32]);
    let accounts = associated_accounts(&h, TOKEN, (address, existing.clone()));
    let kept = h.run(&[6], &accounts);
    assert_eq!(kept.raw_result, Ok(()));
    assert_eq!(kept.get_account(&address).unwrap(), &existing);
    assert_eq!(
        kept.get_account(&accounts[0].key).unwrap().lamports,
        1_000_000_000
    );
    println!(
        "existing associated token account accepted: {} CU",
        kept.compute_units_consumed
    );

    // SPL Token lets a holder hand an associated account to someone else.
    // The address still derives from the wallet; the account is no longer
    // the wallet's.
    let mut reassigned = existing.clone();
    reassigned.data[32..64].copy_from_slice(&[8; 32]);
    let accounts = associated_accounts(&h, TOKEN, (address, reassigned));
    assert_eq!(
        h.run(&[6], &accounts).raw_result,
        Err(InstructionError::IncorrectAuthority)
    );

    // An account for the right wallet and mint at some other address.
    let accounts = associated_accounts(&h, TOKEN, (Pubkey::new_unique(), existing));
    assert_eq!(
        h.run(&[6], &accounts).raw_result,
        Err(InstructionError::InvalidSeeds)
    );
}

#[test]
#[ignore = "requires compiled HOPPER_TOKEN_INIT_SBF fixture"]
fn a_mint_takes_its_decimals_from_the_instruction() {
    let h = Harness::new();
    let accounts = |signs: bool| {
        vec![
            slot(
                Pubkey::new_from_array([1; 32]),
                wallet(1_000_000_000),
                true,
                true,
            ),
            slot(Pubkey::new_from_array([6; 32]), wallet(0), false, false),
            slot(Pubkey::new_from_array([5; 32]), wallet(0), signs, true),
            program_account(TOKEN),
            program_account(SYSTEM),
        ]
    };
    for decimals in [0u8, 6, 9] {
        let accounts = accounts(true);
        let result = h.run(&[7, decimals], &accounts);
        assert_eq!(result.raw_result, Ok(()), "decimals {decimals}");
        let mint = result.get_account(&accounts[2].key).unwrap();
        assert_eq!(mint.owner, TOKEN);
        assert_eq!(mint.data.len(), 82);
        assert_eq!(mint.lamports, h.rent(82));
        let state = StateWithExtensions::<Mint>::unpack(&mint.data)
            .unwrap()
            .base;
        assert!(state.is_initialized);
        assert_eq!(state.decimals, decimals);
        assert_eq!(state.supply, 0);
        assert_eq!(state.mint_authority.unwrap(), accounts[1].key);
        assert_eq!(state.freeze_authority.unwrap(), accounts[1].key);
        println!(
            "mint with {decimals} decimals: {} CU",
            result.compute_units_consumed
        );
    }
    assert_eq!(
        h.run(&[7, 6], &accounts(false)).raw_result,
        Err(InstructionError::MissingRequiredSignature)
    );
}

#[test]
#[ignore = "requires compiled HOPPER_TOKEN_INIT_SBF fixture"]
fn a_derived_token_2022_mint_is_created_with_its_extensions_and_then_recognised() {
    let h = Harness::new();
    let accounts = mint_accounts(&h, wallet(0));
    let created = h.run(&[8], &accounts);
    assert_eq!(created.raw_result, Ok(()));
    let mint = created.get_account(&accounts[2].key).unwrap().clone();
    let authority = accounts[1].key;
    let expected = [
        ExtensionType::NonTransferable,
        ExtensionType::MintCloseAuthority,
        ExtensionType::PermanentDelegate,
    ];
    assert_eq!(mint.owner, TOKEN_2022);
    assert_eq!(
        mint.data.len(),
        ExtensionType::try_calculate_account_len::<Mint>(&expected).unwrap()
    );
    assert_eq!(mint.lamports, h.rent(mint.data.len()));
    let state = StateWithExtensions::<Mint>::unpack(&mint.data).unwrap();
    assert!(state.base.is_initialized);
    assert_eq!(state.base.decimals, 6);
    assert_eq!(state.base.mint_authority.unwrap(), authority);
    assert!(state.base.freeze_authority.is_none());
    let mut found = state.get_extension_types().unwrap();
    found.sort_by_key(|extension| *extension as u16);
    let mut sorted = expected.to_vec();
    sorted.sort_by_key(|extension| *extension as u16);
    assert_eq!(found, sorted);
    println!(
        "derived Token-2022 mint with three extensions, {} bytes: {} CU",
        mint.data.len(),
        created.compute_units_consumed
    );

    // Run again: the mint is recognised and left alone.
    let again = h.run(&[8], &mint_accounts(&h, mint.clone()));
    assert_eq!(again.raw_result, Ok(()));
    assert_eq!(again.get_account(&accounts[2].key).unwrap(), &mint);
    println!(
        "existing extended mint accepted: {} CU",
        again.compute_units_consumed
    );

    let refused = |label: &str, change: &dyn Fn(&mut Account), expected: InstructionError| {
        let mut account = mint.clone();
        change(&mut account);
        let result = h.run(&[8], &mint_accounts(&h, account));
        assert_eq!(result.raw_result, Err(expected), "{label}");
    };
    refused(
        "other decimals",
        &|a| a.data[44] = 9,
        InstructionError::InvalidAccountData,
    );
    refused(
        "another mint authority",
        &|a| a.data[4] ^= 1,
        InstructionError::IncorrectAuthority,
    );
    // The context declares no freeze authority, so an existing mint must
    // have none.
    refused(
        "a freeze authority nobody declared",
        &|a| {
            a.data[46] = 1;
            a.data[50..82].copy_from_slice(&[9; 32]);
        },
        InstructionError::IncorrectAuthority,
    );
    refused(
        "not initialized",
        &|a| a.data[45] = 0,
        InstructionError::UninitializedAccount,
    );
}

#[test]
#[ignore = "requires compiled HOPPER_TOKEN_INIT_SBF fixture"]
fn an_associated_account_is_created_only_under_the_program_its_constraints_name() {
    let h = Harness::new();
    let owner = Pubkey::new_from_array([7; 32]);
    let mint = Pubkey::new_from_array([2; 32]);

    // No token program is named, so the account is an SPL Token account. The
    // program slot would take Token-2022 as well; the creation does not.
    let address = associated_address(owner, mint, TOKEN);
    let accounts = associated_accounts(&h, TOKEN, (address, wallet(0)));
    let created = h.run(&[9], &accounts);
    assert_eq!(created.raw_result, Ok(()));
    assert_fresh(
        &h,
        created.get_account(&address).unwrap(),
        TOKEN,
        mint,
        owner,
    );

    let address = associated_address(owner, mint, TOKEN_2022);
    let accounts = associated_accounts(&h, TOKEN_2022, (address, wallet(0)));
    assert_eq!(
        h.run(&[9], &accounts).raw_result,
        Err(InstructionError::IncorrectProgramId)
    );

    // A program slot that checks nothing, holding a program that is not a
    // token program, with the address that program would derive. The
    // associated token account program would call whatever it is handed;
    // it is never reached.
    let rogue = h.program;
    let address = associated_address(owner, mint, rogue);
    let mut accounts = associated_accounts(&h, TOKEN, (address, wallet(0)));
    accounts[4] = slot(
        rogue,
        mollusk_svm::program::create_program_account_loader_v3(&rogue),
        false,
        false,
    );
    assert_eq!(
        h.run(&[10], &accounts).raw_result,
        Err(InstructionError::IncorrectProgramId)
    );

    // A mint of the other token program is refused here as well, before the
    // associated token account program is called.
    let address = associated_address(owner, mint, TOKEN);
    let mut accounts = associated_accounts(&h, TOKEN, (address, wallet(0)));
    accounts[2].account = plain_mint(&h, TOKEN_2022);
    assert_eq!(
        h.run(&[10], &accounts).raw_result,
        Err(InstructionError::IncorrectProgramId)
    );
}

#[test]
#[ignore = "requires compiled HOPPER_TOKEN_INIT_SBF fixture"]
fn an_associated_address_that_already_holds_lamports_is_still_created() {
    let h = Harness::new();
    let owner = Pubkey::new_from_array([7; 32]);
    let mint = Pubkey::new_from_array([2; 32]);
    for (program, len) in [(TOKEN, 165), (TOKEN_2022, 170)] {
        let address = associated_address(owner, mint, program);
        let accounts = associated_accounts(&h, program, (address, wallet(1_000)));
        let result = h.run(&[5], &accounts);
        assert_eq!(result.raw_result, Ok(()), "{program}");
        let tokens = result.get_account(&address).unwrap();
        assert_eq!(tokens.data.len(), len);
        assert_fresh(&h, tokens, program, mint, owner);
        assert_eq!(
            result.get_account(&accounts[0].key).unwrap().lamports,
            1_000_000_000 - (h.rent(len) - 1_000)
        );
    }
}

#[test]
#[ignore = "requires compiled HOPPER_TOKEN_INIT_SBF fixture"]
fn an_existing_token_2022_associated_account_is_recognised() {
    let h = Harness::new();
    let owner = Pubkey::new_from_array([7; 32]);
    let mint = Pubkey::new_from_array([2; 32]);
    let address = associated_address(owner, mint, TOKEN_2022);

    // Create it with the real programs, then hand the result back.
    let created = h.run(
        &[6],
        &associated_accounts(&h, TOKEN_2022, (address, wallet(0))),
    );
    assert_eq!(created.raw_result, Ok(()));
    let existing = created.get_account(&address).unwrap().clone();
    assert_eq!(
        extensions_of_account(&existing),
        vec![ExtensionType::ImmutableOwner]
    );

    let accounts = associated_accounts(&h, TOKEN_2022, (address, existing.clone()));
    let kept = h.run(&[6], &accounts);
    assert_eq!(kept.raw_result, Ok(()));
    assert_eq!(kept.get_account(&address).unwrap(), &existing);
    assert_eq!(
        kept.get_account(&accounts[0].key).unwrap().lamports,
        1_000_000_000
    );
}
