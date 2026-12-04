//! The framework-comparison SOL vault: initialize, deposit, withdraw, close.
//!
//! The flow, the accounts and the amounts are the ones pina's verifier runs
//! for its `vault` case, so the compute printed here reads next to pina's
//! published vault table. This suite also checks the vault's stored state
//! after every step and what the program refuses.
use mollusk_svm::{
    program::{keyed_account_for_system_program, loader_keys::LOADER_V3},
    result::InstructionResult,
    Mollusk,
};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_instruction_error::InstructionError;
use solana_pubkey::Pubkey;

/// The program id pina's vault fixtures declare.
const PROGRAM: Pubkey = Pubkey::from_str_const("9TRo8vkiNyEFLdtMo8QfCAExaXbBkw7nWssUPFFhKT1G");
const AUTHORITY: Pubkey = Pubkey::new_from_array([1; 32]);
const SYSTEM: Pubkey = Pubkey::new_from_array([0; 32]);
const FUNDS: u64 = 1_000_000_000;
const AMOUNT: u64 = 500_000;

/// Header, balance, deposits, then the stored authority and bump.
const VAULT_LEN: usize = 16 + 8 + 8 + 32 + 1;

struct Vault {
    svm: Mollusk,
    elf_len: usize,
    address: Pubkey,
    bump: u8,
}

impl Vault {
    fn new() -> Self {
        Self::from_env("HOPPER_VAULT_FIXTURE_SBF")
    }

    fn from_env(var: &str) -> Self {
        let elf =
            std::fs::read(std::env::var(var).unwrap_or_else(|_| panic!("set {var}"))).unwrap();
        let mut svm = Mollusk::default();
        svm.add_program_with_loader_and_elf(&PROGRAM, &LOADER_V3, &elf);
        let (address, bump) =
            Pubkey::find_program_address(&[b"vault", AUTHORITY.as_ref()], &PROGRAM);
        Self {
            svm,
            elf_len: elf.len(),
            address,
            bump,
        }
    }

    fn run(
        &self,
        data: &[u8],
        signer: Pubkey,
        with_system: bool,
        accounts: &[(Pubkey, Account)],
    ) -> InstructionResult {
        let mut metas = vec![
            AccountMeta::new(signer, true),
            AccountMeta::new(self.address, false),
        ];
        let mut accounts = accounts.to_vec();
        if with_system {
            metas.push(AccountMeta::new_readonly(SYSTEM, false));
            accounts.push(keyed_account_for_system_program());
        }
        self.svm.process_instruction(
            &Instruction::new_with_bytes(PROGRAM, data, metas),
            &accounts,
        )
    }

    fn initialize(&self, vault: Account) -> InstructionResult {
        self.run(
            &[0, self.bump],
            AUTHORITY,
            true,
            &[(AUTHORITY, wallet(FUNDS)), (self.address, vault)],
        )
    }
}

fn wallet(lamports: u64) -> Account {
    Account::new(lamports, 0, &SYSTEM)
}

fn with_amount(tag: u8, amount: u64) -> Vec<u8> {
    let mut data = vec![tag];
    data.extend_from_slice(&amount.to_le_bytes());
    data
}

fn account(result: &InstructionResult, key: &Pubkey) -> Account {
    result
        .resulting_accounts
        .iter()
        .find(|(candidate, _)| candidate == key)
        .map(|(_, account)| account.clone())
        .unwrap()
}

/// The vault's balance and deposit count.
fn state(vault: &Account) -> (u64, u64) {
    let word = |at: usize| u64::from_le_bytes(vault.data[at..at + 8].try_into().unwrap());
    (word(16), word(24))
}

#[test]
#[ignore = "requires the compiled vault fixture"]
fn the_vault_runs_the_published_flow() {
    published_flow("hopper vault", &Vault::new());
}

/// The same flow against the build that requires the canonical bump, then
/// the one thing that build refuses and the other accepts.
#[test]
#[ignore = "requires the compiled vault fixture"]
fn the_canonical_vault_runs_the_same_flow_and_refuses_other_bumps() {
    let canonical = Vault::from_env("HOPPER_VAULT_FIXTURE_CANONICAL_SBF");
    published_flow("hopper vault, canonical bump", &canonical);

    // A lower bump that also derives a valid address for this authority.
    let any = Vault::new();
    let (bump, address) = (0..canonical.bump)
        .rev()
        .find_map(|bump| {
            Pubkey::create_program_address(&[b"vault", AUTHORITY.as_ref(), &[bump]], &PROGRAM)
                .ok()
                .map(|address| (bump, address))
        })
        .unwrap();
    let create = |vault: &Vault| {
        let metas = vec![
            AccountMeta::new(AUTHORITY, true),
            AccountMeta::new(address, false),
            AccountMeta::new_readonly(SYSTEM, false),
        ];
        vault.svm.process_instruction(
            &Instruction::new_with_bytes(PROGRAM, &[0, bump], metas),
            &[
                (AUTHORITY, wallet(FUNDS)),
                (address, Account::default()),
                keyed_account_for_system_program(),
            ],
        )
    };
    assert!(create(&canonical).raw_result.is_err());
    assert_eq!(create(&any).raw_result, Ok(()));
}

fn published_flow(name: &str, vault: &Vault) {
    let rent = vault.svm.sysvars.rent.minimum_balance(VAULT_LEN);

    let created = vault.initialize(Account::default());
    assert_eq!(created.raw_result, Ok(()));
    let (authority, held) = (
        account(&created, &AUTHORITY),
        account(&created, &vault.address),
    );
    assert_eq!(held.owner, PROGRAM);
    assert_eq!(held.data.len(), VAULT_LEN);
    assert_eq!(held.lamports, rent);
    assert_eq!(authority.lamports, FUNDS - rent);
    assert_eq!(state(&held), (0, 0));
    assert_eq!(&held.data[32..64], AUTHORITY.as_ref());
    assert_eq!(held.data[64], vault.bump);

    let deposited = vault.run(
        &with_amount(1, AMOUNT),
        AUTHORITY,
        true,
        &[(AUTHORITY, authority), (vault.address, held)],
    );
    assert_eq!(deposited.raw_result, Ok(()));
    let (authority, held) = (
        account(&deposited, &AUTHORITY),
        account(&deposited, &vault.address),
    );
    assert_eq!(held.lamports, rent + AMOUNT);
    assert_eq!(authority.lamports, FUNDS - rent - AMOUNT);
    assert_eq!(state(&held), (AMOUNT, 1));

    let withdrawn = vault.run(
        &with_amount(2, AMOUNT),
        AUTHORITY,
        false,
        &[(AUTHORITY, authority), (vault.address, held)],
    );
    assert_eq!(withdrawn.raw_result, Ok(()));
    let (authority, held) = (
        account(&withdrawn, &AUTHORITY),
        account(&withdrawn, &vault.address),
    );
    assert_eq!(held.lamports, rent);
    assert_eq!(authority.lamports, FUNDS - rent);
    assert_eq!(state(&held), (0, 1));

    let closed = vault.run(
        &[3],
        AUTHORITY,
        false,
        &[(AUTHORITY, authority), (vault.address, held)],
    );
    assert_eq!(closed.raw_result, Ok(()));
    assert_eq!(account(&closed, &vault.address).lamports, 0);
    assert_eq!(account(&closed, &AUTHORITY).lamports, FUNDS);

    println!(
        "{name}: {} bytes, initialize {} CU, deposit {} CU, withdraw {} CU, close {} CU",
        vault.elf_len,
        created.compute_units_consumed,
        deposited.compute_units_consumed,
        withdrawn.compute_units_consumed,
        closed.compute_units_consumed,
    );
}

#[test]
#[ignore = "requires the compiled vault fixture"]
fn lamports_sent_ahead_do_not_block_creation() {
    let vault = Vault::new();
    let rent = vault.svm.sysvars.rent.minimum_balance(VAULT_LEN);
    for ahead in [1, rent, rent + 42] {
        let created = vault.initialize(Account::new(ahead, 0, &SYSTEM));
        assert_eq!(created.raw_result, Ok(()), "{ahead} lamports ahead");
        let held = account(&created, &vault.address);
        assert_eq!(held.owner, PROGRAM);
        assert_eq!(held.lamports, ahead.max(rent));
        assert_eq!(
            account(&created, &AUTHORITY).lamports,
            FUNDS - rent.saturating_sub(ahead)
        );
    }
}

#[test]
#[ignore = "requires the compiled vault fixture"]
fn the_vault_refuses_what_it_should() {
    let vault = Vault::new();
    let created = vault.initialize(Account::default());
    let (authority, held) = (
        account(&created, &AUTHORITY),
        account(&created, &vault.address),
    );
    let both = [
        (AUTHORITY, authority.clone()),
        (vault.address, held.clone()),
    ];

    // A second creation at the same address.
    let again = vault.run(&[0, vault.bump], AUTHORITY, true, &both);
    assert!(again.raw_result.is_err());

    // Nothing to deposit or withdraw.
    for tag in [1, 2] {
        let zero = vault.run(&with_amount(tag, 0), AUTHORITY, tag == 1, &both);
        assert_eq!(zero.raw_result, Err(InstructionError::InvalidArgument));
    }

    // More than the vault holds.
    let over = vault.run(&with_amount(2, 1), AUTHORITY, false, &both);
    assert_eq!(over.raw_result, Err(InstructionError::InsufficientFunds));

    // Another signer, for every instruction that touches an existing vault.
    let stranger = Pubkey::new_from_array([9; 32]);
    let theirs = [(stranger, wallet(FUNDS)), (vault.address, held.clone())];
    for (data, with_system) in [
        (with_amount(1, AMOUNT), true),
        (with_amount(2, AMOUNT), false),
        (vec![3], false),
    ] {
        let refused = vault.run(&data, stranger, with_system, &theirs);
        assert!(refused.raw_result.is_err(), "{data:?}");
        assert_eq!(account(&refused, &vault.address), held);
    }

    // The authority without a signature.
    let mut unsigned = Instruction::new_with_bytes(
        PROGRAM,
        &with_amount(2, AMOUNT),
        vec![
            AccountMeta::new(AUTHORITY, false),
            AccountMeta::new(vault.address, false),
        ],
    );
    assert!(vault
        .svm
        .process_instruction(&unsigned, &both)
        .raw_result
        .is_err());
    unsigned.data = vec![3];
    assert!(vault
        .svm
        .process_instruction(&unsigned, &both)
        .raw_result
        .is_err());

    // An account of the right size that this program does not own.
    let mut foreign = held.clone();
    foreign.owner = stranger;
    let forged = vault.run(
        &with_amount(2, AMOUNT),
        AUTHORITY,
        false,
        &[(AUTHORITY, authority.clone()), (vault.address, foreign)],
    );
    assert!(forged.raw_result.is_err());

    // A vault that still holds a balance does not close.
    let deposited = vault.run(&with_amount(1, AMOUNT), AUTHORITY, true, &both);
    let funded = [
        (AUTHORITY, account(&deposited, &AUTHORITY)),
        (vault.address, account(&deposited, &vault.address)),
    ];
    let kept = vault.run(&[3], AUTHORITY, false, &funded);
    assert_eq!(kept.raw_result, Err(InstructionError::InvalidAccountData));
}

/// A vault is trusted for the seeds it stores, which is why no instruction
/// hashes for its address. So a vault whose stored authority, bump, header
/// or owner is not what creation left has to be refused by every
/// instruction that takes one, before anything changes.
#[test]
#[ignore = "requires the compiled vault fixture"]
fn a_vault_with_changed_seeds_header_or_owner_is_refused() {
    let vault = Vault::new();
    let created = vault.initialize(Account::default());
    assert_eq!(created.raw_result, Ok(()));
    let authority = account(&created, &AUTHORITY);
    let held = account(&created, &vault.address);
    let instructions = [
        (with_amount(1, AMOUNT), true),
        (with_amount(2, AMOUNT), false),
        (vec![3], false),
    ];
    let refused_by_all = |changed: Account, expected: InstructionError, what: &str| {
        let inputs = [
            (AUTHORITY, authority.clone()),
            (vault.address, changed.clone()),
        ];
        for (data, system) in &instructions {
            let result = vault.run(data, AUTHORITY, *system, &inputs);
            assert_eq!(
                result.raw_result,
                Err(expected.clone()),
                "{what}, instruction {}",
                data[0]
            );
            assert_eq!(account(&result, &vault.address), changed, "{what}");
            assert_eq!(account(&result, &AUTHORITY), authority, "{what}");
        }
    };

    // The stored authority follows the header and the two fields. One
    // flipped bit anywhere in it is another authority.
    for offset in 32..VAULT_LEN - 1 {
        let mut changed = held.clone();
        changed.data[offset] ^= 1;
        refused_by_all(
            changed,
            InstructionError::InvalidSeeds,
            &format!("authority byte {offset}"),
        );
    }

    // The bump is the last byte. No account is created at bump 0, so a
    // zero there is a seed block that was cut off or wiped.
    let mut wiped = held.clone();
    wiped.data[VAULT_LEN - 1] = 0;
    refused_by_all(wiped, InstructionError::InvalidSeeds, "zero bump");

    // The stored seeds prove nothing in an account this program does not
    // own, or one that does not carry this layout's header.
    let mut foreign = held.clone();
    foreign.owner = SYSTEM;
    refused_by_all(
        foreign,
        InstructionError::IncorrectProgramId,
        "foreign owner",
    );
    let mut other_layout = held.clone();
    other_layout.data[4] ^= 1;
    refused_by_all(
        other_layout,
        InstructionError::InvalidAccountData,
        "another layout id",
    );
    let mut other_version = held.clone();
    other_version.data[1] ^= 1;
    refused_by_all(
        other_version,
        InstructionError::InvalidAccountData,
        "another version",
    );
    let mut short = held.clone();
    short.data.pop();
    refused_by_all(
        short,
        InstructionError::AccountDataTooSmall,
        "one byte short",
    );
}

/// Same source contract and seed layout, different transfer lowering.
#[test]
#[ignore = "requires HOPPER_VAULT_BASELINE_SBF and HOPPER_VAULT_FIXTURE_SBF"]
fn held_transfer_reduces_vault_deposit_cost_without_changing_state() {
    let old = Vault::from_env("HOPPER_VAULT_BASELINE_SBF");
    let new = Vault::new();
    let before = old.initialize(Account::default());
    let after = new.initialize(Account::default());
    assert_eq!(before.raw_result, Ok(()));
    assert_eq!(after.raw_result, before.raw_result);
    assert_eq!(after.resulting_accounts, before.resulting_accounts);

    let authority = account(&before, &AUTHORITY);
    let held = account(&before, &old.address);
    let inputs = [(AUTHORITY, authority.clone()), (old.address, held.clone())];
    let deposit = with_amount(1, AMOUNT);
    let before = old.run(&deposit, AUTHORITY, true, &inputs);
    let after = new.run(&deposit, AUTHORITY, true, &inputs);
    assert_eq!(before.raw_result, Ok(()));
    assert_eq!(after.raw_result, before.raw_result);
    assert_eq!(after.resulting_accounts, before.resulting_accounts);
    assert_eq!(state(&account(&after, &new.address)), (AMOUNT, 1));
    assert_eq!(
        account(&after, &new.address).lamports,
        held.lamports + AMOUNT
    );
    assert_eq!(
        account(&after, &AUTHORITY).lamports,
        authority.lamports - AMOUNT
    );
    println!(
        "vault deposit: {} -> {} CU; ELF: {} -> {} B",
        before.compute_units_consumed, after.compute_units_consumed, old.elf_len, new.elf_len
    );
    assert!(after.compute_units_consumed < before.compute_units_consumed);
    assert!(new.elf_len <= old.elf_len);

    // Insufficient source funds, a source carrying data, a foreign
    // vault owner and a malformed layout must all fail identically.
    let mut short = authority.clone();
    short.lamports = AMOUNT - 1;
    let mut has_data = authority.clone();
    has_data.data = vec![1];
    let mut foreign = held.clone();
    foreign.owner = SYSTEM;
    let mut invalid = held.clone();
    invalid.data[4] ^= 1;
    for inputs in [
        [(AUTHORITY, short), (old.address, held.clone())],
        [(AUTHORITY, has_data), (old.address, held.clone())],
        [(AUTHORITY, authority.clone()), (old.address, foreign)],
        [(AUTHORITY, authority.clone()), (old.address, invalid)],
    ] {
        let before = old.run(&deposit, AUTHORITY, true, &inputs);
        let after = new.run(&deposit, AUTHORITY, true, &inputs);
        assert!(before.raw_result.is_err());
        assert_eq!(after.raw_result, before.raw_result);
        assert_eq!(after.resulting_accounts, before.resulting_accounts);
    }
}
