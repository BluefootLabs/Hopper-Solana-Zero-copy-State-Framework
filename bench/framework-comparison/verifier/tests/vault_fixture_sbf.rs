//! The framework-comparison SOL vault: initialize, deposit, withdraw, close.
//!
//! The flow, the accounts and the amounts are the ones pina's verifier runs
//! for its `vault` case, so the compute printed here reads next to pina's
//! published vault table. This suite also checks the vault's stored state
//! after every step and what the program refuses.
#[path = "support/layout_bits.rs"]
mod layout_bits;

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
const HEADER: usize = if cfg!(feature = "wide-header") {
    16
} else if cfg!(feature = "header12") {
    12
} else if cfg!(feature = "header11") {
    11
} else if cfg!(feature = "header10") {
    10
} else if cfg!(feature = "header0") {
    0
} else {
    9
};

/// The identity byte closes the account and no bump is stored.
const TAIL: bool = cfg!(feature = "header0");

/// Where the fingerprint of a leading header ends.
const FINGERPRINT_END: usize = if cfg!(feature = "wide-header") {
    12
} else {
    HEADER
};

/// The bytes of an account of `len` bytes that say which layout it is.
fn identity(len: usize) -> std::ops::Range<usize> {
    if TAIL {
        len - 1..len
    } else {
        FINGERPRINT_END.saturating_sub(8)..FINGERPRINT_END
    }
}

/// The last byte is the bump creation was given, or the tag of a layout
/// that stores none.
fn closes_with(data: &[u8], bump: u8) -> bool {
    let last = *data.last().unwrap();
    if TAIL {
        (0x80..0xc0).contains(&last)
    } else {
        last == bump
    }
}
const VAULT_LEN: usize = HEADER + 8 + 8 + 32 + 1;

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
    Account::empty(lamports, &SYSTEM)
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
    (word(HEADER), word(HEADER + 8))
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
    let rent = vault.svm.rent().minimum_balance(VAULT_LEN);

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
    assert_eq!(&held.data[HEADER + 16..HEADER + 48], AUTHORITY.as_ref());
    assert!(closes_with(&held.data, vault.bump));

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
    let rent = vault.svm.rent().minimum_balance(VAULT_LEN);
    for ahead in [1, rent, rent + 42] {
        let created = vault.initialize(Account::empty(ahead, &SYSTEM));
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
    for offset in HEADER + 16..VAULT_LEN - 1 {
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
    let missing = if TAIL {
        InstructionError::InvalidAccountData
    } else {
        InstructionError::InvalidSeeds
    };
    refused_by_all(wiped, missing, "zero last byte");

    // The stored seeds prove nothing in an account this program does not
    // own, or one that does not carry this layout's header.
    let mut foreign = held.clone();
    foreign.owner = SYSTEM;
    refused_by_all(
        foreign,
        InstructionError::IncorrectProgramId,
        "foreign owner",
    );
    let spot = identity(held.data.len());
    for (byte, mask) in layout_bits::mutations(spot.len()) {
        let mut other_layout = held.clone();
        other_layout.data[spot.start + byte] ^= mask;
        refused_by_all(
            other_layout,
            InstructionError::InvalidAccountData,
            &format!("layout byte {byte}, mask {mask:#04x}"),
        );
    }
    let mut other_version = held.clone();
    if TAIL {
        *other_version.data.last_mut().unwrap() ^= 0x40;
    } else if HEADER == 9 {
        other_version.data[0] ^= 0x40;
    } else {
        other_version.data[1] ^= 1;
    }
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

/// Compare both balance-changing exits, including every combination of
/// authority signature, authority writability and vault writability.
#[test]
#[ignore = "requires the control and candidate vault ELFs"]
fn vault_exit_permissions_and_balances_match() {
    let before = Vault::from_env("HOPPER_VAULT_CONTROL_SBF");
    let after = Vault::new();
    let created = before.initialize(Account::default());
    assert_eq!(created.raw_result, Ok(()));
    let held = account(&created, &before.address);
    let authority = account(&created, &AUTHORITY);

    let check = |name: &str, data: &[u8], vault: Account, flags: u8, valid: bool| {
        let accounts = [(AUTHORITY, authority.clone()), (before.address, vault)];
        let ix = Instruction::new_with_bytes(
            PROGRAM,
            data,
            vec![
                AccountMeta {
                    pubkey: AUTHORITY,
                    is_signer: flags & 1 != 0,
                    is_writable: flags & 2 != 0,
                },
                AccountMeta {
                    pubkey: before.address,
                    is_signer: false,
                    is_writable: flags & 4 != 0,
                },
            ],
        );
        let old = before.svm.process_instruction(&ix, &accounts);
        let new = after.svm.process_instruction(&ix, &accounts);
        assert_eq!(old.raw_result, new.raw_result, "{name}");
        assert_eq!(new.raw_result.is_ok(), valid, "{name}");
        assert_eq!(old.resulting_accounts, new.resulting_accounts, "{name}");
        if !valid {
            assert_eq!(new.resulting_accounts, accounts, "{name}");
        } else if data[0] == 3 {
            assert_eq!(account(&new, &before.address).lamports, 0);
            assert_eq!(
                account(&new, &AUTHORITY).lamports,
                authority.lamports + accounts[1].1.lamports
            );
        }
        println!(
            "vault-exit {}",
            serde_json::json!({
                "case": name, "result": format!("{:?}", new.raw_result),
                "controlCu": old.compute_units_consumed, "candidateCu": new.compute_units_consumed
            })
        );
        assert!(
            new.compute_units_consumed <= old.compute_units_consumed,
            "{name}: CU increased from {} to {}",
            old.compute_units_consumed,
            new.compute_units_consumed
        );
    };
    let mut funded = held.clone();
    funded.lamports += AMOUNT;
    funded.data[HEADER..HEADER + 8].copy_from_slice(&AMOUNT.to_le_bytes());
    let withdraw = with_amount(2, AMOUNT);
    for flags in 0..8 {
        check(
            &format!("close flags {flags}"),
            &[3],
            held.clone(),
            flags,
            flags == 7,
        );
        check(
            &format!("withdraw flags {flags}"),
            &withdraw,
            funded.clone(),
            flags,
            flags == 7,
        );
    }
    for surplus in [1, AMOUNT, 1u64 << 32] {
        let mut extra = held.clone();
        extra.lamports += surplus;
        check(&format!("close surplus {surplus}"), &[3], extra, 7, true);
    }
    check("close with balance", &[3], funded.clone(), 7, false);
    check(
        "zero withdrawal",
        &with_amount(2, 0),
        funded.clone(),
        7,
        false,
    );
    check(
        "excess withdrawal",
        &with_amount(2, AMOUNT + 1),
        funded.clone(),
        7,
        false,
    );
    check("short amount", &withdraw[..8], funded, 7, false);
    check("trailing bytes", &[3, 1, 2], held.clone(), 7, true);
    let mut other = held.clone();
    other.owner = SYSTEM;
    check("other owner", &[3], other, 7, false);
    // With no leading header the first bytes are the balance, which a
    // close does not read.
    let checked = if TAIL { HEADER + 16 } else { 0 };
    for offset in [
        checked,
        HEADER.saturating_sub(1).max(checked),
        HEADER + 16,
        VAULT_LEN - 1,
    ] {
        let mut bad = held.clone();
        if offset == VAULT_LEN - 1 {
            bad.data[offset] = 0;
        } else {
            bad.data[offset] ^= 1;
        }
        check(&format!("close byte {offset}"), &[3], bad, 7, false);
    }
}

/// A direct transfer increases spendable lamports without crediting the
/// depositor. Splitting a deposit changes the count without changing funds.
#[test]
#[ignore = "requires the compiled vault fixture"]
fn vault_lamports_cannot_reconstruct_either_state_word() {
    let v = Vault::new();
    let init = v.initialize(Account::default());
    assert_eq!(init.raw_result, Ok(()));
    let accounts = |r: &InstructionResult| {
        [
            (AUTHORITY, account(r, &AUTHORITY)),
            (v.address, account(r, &v.address)),
        ]
    };
    let deposit = |r: &InstructionResult, amount| {
        let next = v.run(&with_amount(1, amount), AUTHORITY, true, &accounts(r));
        assert_eq!(next.raw_result, Ok(()));
        next
    };
    let full = deposit(&init, AMOUNT);
    let half = deposit(&init, AMOUNT / 2);
    let split = deposit(&half, AMOUNT / 2);
    // SystemInstruction::Transfer uses a u32 selector and a u64 amount.
    let mut data = 2u32.to_le_bytes().to_vec();
    data.extend_from_slice(&(AMOUNT / 2).to_le_bytes());
    let transfer = Instruction::new_with_bytes(
        SYSTEM,
        &data,
        vec![
            AccountMeta::new(AUTHORITY, true),
            AccountMeta::new(v.address, false),
        ],
    );
    let gift = v.svm.process_instruction(&transfer, &accounts(&half));
    assert_eq!(gift.raw_result, Ok(()));
    let baseline = account(&full, &v.address);
    assert_eq!(state(&baseline), (AMOUNT, 1));
    for (other, expected, offset, withdraw) in [
        (&split, (AMOUNT, 2), HEADER + 8, Ok(())),
        (
            &gift,
            (AMOUNT / 2, 1),
            HEADER,
            Err(InstructionError::InsufficientFunds),
        ),
    ] {
        assert_eq!(account(other, &AUTHORITY), account(&full, &AUTHORITY));
        let mut held = account(other, &v.address);
        assert_eq!(state(&held), expected);
        held.data[offset..offset + 8].copy_from_slice(&baseline.data[offset..offset + 8]);
        assert_eq!(held, baseline);
        let result = v.run(&with_amount(2, AMOUNT), AUTHORITY, false, &accounts(other));
        assert_eq!(result.raw_result, withdraw);
    }
    assert_eq!(
        v.run(&with_amount(2, AMOUNT), AUTHORITY, false, &accounts(&full))
            .raw_result,
        Ok(())
    );
    println!(
        "vault histories: {} lamports, states {:?}, {:?}, {:?}",
        baseline.lamports,
        state(&baseline),
        state(&account(&split, &v.address)),
        state(&account(&gift, &v.address))
    );
}

/// Replay two compiled layouts in separate VMs with the same program ID.
/// The second image renames the deposits field to rewards. Neither
/// image has a predecessor lock, so both accept the same stored bytes.
#[cfg(feature = "header0")]
#[test]
#[ignore = "requires the two unlocked layout collision controls"]
fn same_tag_across_vault_builds() {
    for (path, id) in [
        ("HOPPER_VAULT_FIXTURE_SBF", 0x40bddebdd2342f6e_u64),
        ("HOPPER_VAULT_RENAMED_SBF", 0xc09e550c732ae0f0_u64),
    ] {
        let elf = std::fs::read(std::env::var(path).unwrap()).unwrap();
        assert!(
            elf.windows(8).any(|bytes| bytes == id.to_be_bytes()),
            "{path}"
        );
    }
    let original = Vault::new();
    let renamed = Vault::from_env("HOPPER_VAULT_RENAMED_SBF");
    assert_eq!(original.address, renamed.address);
    assert_eq!(original.bump, renamed.bump);
    let create = |vault: &Vault| {
        let result = vault.initialize(Account::default());
        assert_eq!(result.raw_result, Ok(()));
        let held = account(&result, &vault.address);
        assert_eq!(held.data.len(), 49);
        assert_eq!(held.data.last(), Some(&0x80));
        [
            (AUTHORITY, account(&result, &AUTHORITY)),
            (vault.address, held),
        ]
    };
    let mut current = create(&original);
    assert_eq!(current, create(&renamed));
    for (i, writer) in [&original, &renamed, &original].into_iter().enumerate() {
        let call = |v: &Vault| v.run(&with_amount(1, AMOUNT), AUTHORITY, true, &current);
        let expected = call(&original);
        let result = call(writer);
        assert_eq!(result.raw_result, Ok(()));
        assert_eq!(result.resulting_accounts, expected.resulting_accounts);
        assert_eq!(
            result.compute_units_consumed,
            expected.compute_units_consumed
        );
        let held = account(&result, &writer.address);
        let count = (i + 1) as u64;
        assert_eq!(state(&held), (AMOUNT * count, count));
        println!(
            "vault replay {}",
            serde_json::json!({
                "address": writer.address.to_string(), "bump": writer.bump, "deposit": count,
                "cu": result.compute_units_consumed, "bytes": held.data.len(), "tag": held.data.last(),
                "balance": state(&held).0, "secondWord": state(&held).1
            })
        );
        current = [
            (AUTHORITY, account(&result, &AUTHORITY)),
            (writer.address, held),
        ];
    }
}
