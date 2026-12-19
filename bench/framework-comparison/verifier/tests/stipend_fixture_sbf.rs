//! The stipend fixture: an account that stores its own seeds signs a token
//! transfer out of the purse it is the authority of.
//!
//! The suite prints the compute of `open` and `draw` with the account's
//! size, checks the stored state after each step, and checks what the
//! program refuses. The default build of the fixture stores no header and
//! closes with the bump and a final tag; run this suite with the `header0`
//! feature for it. Without the feature the suite expects the build that
//! leads with the nine-byte header.
use mollusk_svm::{
    program::{keyed_account_for_system_program, loader_keys::LOADER_V3},
    result::InstructionResult,
    Mollusk,
};
use mollusk_svm_programs_token::token;
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_instruction_error::InstructionError;
use solana_pubkey::Pubkey;

const PROGRAM: Pubkey = Pubkey::new_from_array([0x53; 32]);
const SYSTEM: Pubkey = Pubkey::new_from_array([0; 32]);
const FUNDER: Pubkey = Pubkey::new_from_array([1; 32]);
const PAYEE: Pubkey = Pubkey::new_from_array([2; 32]);
const OTHER: Pubkey = Pubkey::new_from_array([3; 32]);
const MINT: Pubkey = Pubkey::new_from_array([4; 32]);
const PURSE: Pubkey = Pubkey::new_from_array([5; 32]);
const WALLET: Pubkey = Pubkey::new_from_array([6; 32]);
const FUNDS: u64 = 1_000_000_000;
const LIMIT: u64 = 900;
const HELD: u64 = 5_000;
const AMOUNT: u64 = 400;
const DECIMALS: u8 = 6;

/// The identity byte closes the account, after the bump.
const TAIL: bool = cfg!(feature = "header0");
const HEADER: usize = if TAIL { 0 } else { 9 };
const LIMIT_AT: usize = HEADER;
const DRAWN_AT: usize = HEADER + 8;
const PAYEE_AT: usize = HEADER + 16;
const BUMP_AT: usize = PAYEE_AT + 32;
const LEN: usize = BUMP_AT + 1 + if TAIL { 1 } else { 0 };

/// The bytes of a stipend that say which layout it is.
fn identity() -> std::ops::Range<usize> {
    if TAIL {
        LEN - 1..LEN
    } else {
        1..9
    }
}

struct Stipend {
    svm: Mollusk,
    elf_len: usize,
    address: Pubkey,
    bump: u8,
}

impl Stipend {
    fn new() -> Self {
        let var = "HOPPER_STIPEND_FIXTURE_SBF";
        let elf =
            std::fs::read(std::env::var(var).unwrap_or_else(|_| panic!("set {var}"))).unwrap();
        let mut svm = Mollusk::default();
        svm.add_program_with_loader_and_elf(&PROGRAM, &LOADER_V3, &elf);
        token::add_program(&mut svm);
        let (address, bump) = Pubkey::find_program_address(&[b"stipend", PAYEE.as_ref()], &PROGRAM);
        Self {
            svm,
            elf_len: elf.len(),
            address,
            bump,
        }
    }

    fn rent(&self, len: usize) -> u64 {
        self.svm.rent().minimum_balance(len)
    }

    /// `open(limit, bump)` for `PAYEE`, at `address`.
    fn open_at(&self, address: Pubkey, limit: u64, bump: u8) -> InstructionResult {
        let mut data = vec![0];
        data.extend_from_slice(&limit.to_le_bytes());
        data.push(bump);
        let metas = vec![
            AccountMeta::new(FUNDER, true),
            AccountMeta::new_readonly(PAYEE, false),
            AccountMeta::new(address, false),
            AccountMeta::new_readonly(SYSTEM, false),
        ];
        self.svm.process_instruction(
            &Instruction::new_with_bytes(PROGRAM, &data, metas),
            &[
                (FUNDER, system_account(FUNDS)),
                (PAYEE, system_account(0)),
                (address, Account::default()),
                keyed_account_for_system_program(),
            ],
        )
    }

    fn open(&self) -> Account {
        let opened = self.open_at(self.address, LIMIT, self.bump);
        assert_eq!(opened.raw_result, Ok(()));
        account(&opened, &self.address)
    }

    /// A mint, and a token account of it that `owner` is the authority of.
    fn mint(&self) -> Account {
        let mut data = vec![0u8; 82];
        data[36..44].copy_from_slice(&1_000_000u64.to_le_bytes());
        data[44] = DECIMALS;
        data[45] = 1;
        program_account(self.rent(82), data, token::ID)
    }

    fn tokens(&self, owner: &Pubkey, amount: u64) -> Account {
        let mut data = vec![0u8; 165];
        data[..32].copy_from_slice(MINT.as_ref());
        data[32..64].copy_from_slice(owner.as_ref());
        data[64..72].copy_from_slice(&amount.to_le_bytes());
        data[108] = 1;
        program_account(self.rent(165), data, token::ID)
    }

    /// `draw(amount, decimals)` signed by `payee`, over `stipend` at
    /// `address` and a purse `purse_owner` is the authority of.
    fn draw_with(
        &self,
        payee: (Pubkey, bool),
        address: Pubkey,
        stipend: &Account,
        purse_owner: &Pubkey,
        amount: u64,
    ) -> InstructionResult {
        let mut data = vec![1];
        data.extend_from_slice(&amount.to_le_bytes());
        data.push(DECIMALS);
        let metas = vec![
            AccountMeta::new_readonly(payee.0, payee.1),
            AccountMeta::new(address, false),
            AccountMeta::new(PURSE, false),
            AccountMeta::new_readonly(MINT, false),
            AccountMeta::new(WALLET, false),
            AccountMeta::new_readonly(token::ID, false),
        ];
        self.svm.process_instruction(
            &Instruction::new_with_bytes(PROGRAM, &data, metas),
            &[
                (payee.0, system_account(0)),
                (address, stipend.clone()),
                (PURSE, self.tokens(purse_owner, HELD)),
                (MINT, self.mint()),
                (WALLET, self.tokens(&PAYEE, 0)),
                (token::ID, token::account()),
            ],
        )
    }

    fn draw(&self, stipend: &Account, amount: u64) -> InstructionResult {
        self.draw_with((PAYEE, true), self.address, stipend, &self.address, amount)
    }

    /// What the token program alone spends on the same transfer, signed by
    /// a key.
    fn transfer_alone(&self) -> u64 {
        let mut data = vec![12];
        data.extend_from_slice(&AMOUNT.to_le_bytes());
        data.push(DECIMALS);
        let metas = vec![
            AccountMeta::new(PURSE, false),
            AccountMeta::new_readonly(MINT, false),
            AccountMeta::new(WALLET, false),
            AccountMeta::new_readonly(OTHER, true),
        ];
        let moved = self.svm.process_instruction(
            &Instruction::new_with_bytes(token::ID, &data, metas),
            &[
                (PURSE, self.tokens(&OTHER, HELD)),
                (MINT, self.mint()),
                (WALLET, self.tokens(&PAYEE, 0)),
                (OTHER, system_account(0)),
            ],
        );
        assert_eq!(moved.raw_result, Ok(()));
        moved.compute_units_consumed
    }
}

fn system_account(lamports: u64) -> Account {
    program_account(lamports, Vec::new(), SYSTEM)
}

fn program_account(lamports: u64, data: Vec<u8>, owner: Pubkey) -> Account {
    Account {
        lamports,
        data,
        owner,
        executable: false,
        rent_epoch: 0,
    }
}

fn account(result: &InstructionResult, key: &Pubkey) -> Account {
    result
        .resulting_accounts
        .iter()
        .find(|(candidate, _)| candidate == key)
        .map(|(_, account)| account.clone())
        .unwrap()
}

fn word(account: &Account, at: usize) -> u64 {
    u64::from_le_bytes(account.data[at..at + 8].try_into().unwrap())
}

fn held(account: &Account) -> u64 {
    word(account, 64)
}

#[test]
#[ignore = "requires the compiled stipend fixture"]
fn the_stipend_signs_for_its_purse() {
    let s = Stipend::new();

    let opened = s.open_at(s.address, LIMIT, s.bump);
    assert_eq!(opened.raw_result, Ok(()));
    let stipend = account(&opened, &s.address);
    assert_eq!(stipend.owner, PROGRAM);
    assert_eq!(stipend.data.len(), LEN);
    assert_eq!(stipend.lamports, s.rent(LEN));
    assert_eq!(account(&opened, &FUNDER).lamports, FUNDS - s.rent(LEN));
    assert_eq!(
        (word(&stipend, LIMIT_AT), word(&stipend, DRAWN_AT)),
        (LIMIT, 0)
    );
    assert_eq!(&stipend.data[PAYEE_AT..PAYEE_AT + 32], PAYEE.as_ref());
    assert_eq!(stipend.data[BUMP_AT], s.bump);
    if TAIL {
        // The bump is kept and the tag closes the account behind it.
        assert_eq!(BUMP_AT + 2, stipend.data.len());
        assert!((0x80..0xc0).contains(stipend.data.last().unwrap()));
    } else {
        assert_eq!(BUMP_AT + 1, stipend.data.len());
        assert_eq!(stipend.data[0], 0x5d);
    }

    // The payee draws: the stipend's own address signs the transfer.
    let drawn = s.draw(&stipend, AMOUNT);
    assert_eq!(drawn.raw_result, Ok(()));
    assert_eq!(held(&account(&drawn, &PURSE)), HELD - AMOUNT);
    assert_eq!(held(&account(&drawn, &WALLET)), AMOUNT);
    let after = account(&drawn, &s.address);
    assert_eq!(
        (word(&after, LIMIT_AT), word(&after, DRAWN_AT)),
        (LIMIT, AMOUNT)
    );
    let mut expected = stipend.clone();
    expected.data[DRAWN_AT..DRAWN_AT + 8].copy_from_slice(&AMOUNT.to_le_bytes());
    assert_eq!(after, expected, "nothing but the amount drawn changed");

    // Up to the limit and no further.
    let rest = s.draw(&after, LIMIT - AMOUNT);
    assert_eq!(rest.raw_result, Ok(()));
    let spent = account(&rest, &s.address);
    assert_eq!(word(&spent, DRAWN_AT), LIMIT);
    let over = s.draw(&spent, 1);
    assert_eq!(over.raw_result, Err(InstructionError::InsufficientFunds));
    assert_eq!(account(&over, &s.address), spent);
    assert_eq!(held(&account(&over, &PURSE)), HELD);

    let token_alone = s.transfer_alone();
    println!(
        "hopper stipend: account {LEN} B, binary {} B, open {} CU, draw {} CU ({} of it the token program's transfer)",
        s.elf_len, opened.compute_units_consumed, drawn.compute_units_consumed, token_alone
    );
}

/// The layout takes any valid bump, so a payee can have a stipend at
/// another address. It signs with the bump it was created at.
#[test]
#[ignore = "requires the compiled stipend fixture"]
fn a_stipend_at_another_bump_signs_with_that_bump() {
    let s = Stipend::new();
    let (bump, address) = lower_bump(&s);
    let opened = s.open_at(address, LIMIT, bump);
    assert_eq!(opened.raw_result, Ok(()));
    let stipend = account(&opened, &address);
    assert_eq!(stipend.data[BUMP_AT], bump);

    let drawn = s.draw_with((PAYEE, true), address, &stipend, &address, AMOUNT);
    assert_eq!(drawn.raw_result, Ok(()));
    assert_eq!(held(&account(&drawn, &WALLET)), AMOUNT);

    // A bump that derives no address for these seeds creates nothing.
    let none = (0..=255u8)
        .rev()
        .find(|bump| {
            Pubkey::create_program_address(&[b"stipend", PAYEE.as_ref(), &[*bump]], &PROGRAM)
                .is_err()
        })
        .unwrap();
    assert!(s.open_at(s.address, LIMIT, none).raw_result.is_err());
    // And the right bump does not create at an address it does not derive.
    assert!(s.open_at(address, LIMIT, s.bump).raw_result.is_err());
}

/// The next bump below the canonical one that derives an address for the
/// payee, and that address.
fn lower_bump(s: &Stipend) -> (u8, Pubkey) {
    (0..s.bump)
        .rev()
        .find_map(|bump| {
            Pubkey::create_program_address(&[b"stipend", PAYEE.as_ref(), &[bump]], &PROGRAM)
                .ok()
                .map(|address| (bump, address))
        })
        .unwrap()
}

#[test]
#[ignore = "requires the compiled stipend fixture"]
fn the_stipend_refuses_what_it_should() {
    let s = Stipend::new();
    let stipend = s.open();
    let refused = |result: InstructionResult, expected: InstructionError, case: &str| {
        assert_eq!(result.raw_result, Err(expected), "{case}");
        assert_eq!(account(&result, &s.address), stipend, "{case}");
        assert_eq!(held(&account(&result, &PURSE)), HELD, "{case}");
        assert_eq!(held(&account(&result, &WALLET)), 0, "{case}");
    };
    let changed = |change: &dyn Fn(&mut Account)| {
        let mut other = stipend.clone();
        change(&mut other);
        other
    };
    let refused_as = |other: Account, expected: InstructionError, case: &str| {
        let result = s.draw(&other, AMOUNT);
        assert_eq!(result.raw_result, Err(expected), "{case}");
        assert_eq!(account(&result, &s.address), other, "{case}");
        assert_eq!(held(&account(&result, &PURSE)), HELD, "{case}");
    };

    refused(
        s.draw(&stipend, 0),
        InstructionError::InvalidArgument,
        "nothing to draw",
    );
    refused(
        s.draw(&stipend, LIMIT + 1),
        InstructionError::InsufficientFunds,
        "over the limit",
    );
    // Only the payee draws, and only by signing.
    refused(
        s.draw_with((OTHER, true), s.address, &stipend, &s.address, AMOUNT),
        InstructionError::InvalidSeeds,
        "another signer",
    );
    refused(
        s.draw_with((PAYEE, false), s.address, &stipend, &s.address, AMOUNT),
        InstructionError::MissingRequiredSignature,
        "the payee did not sign",
    );
    // The stipend signs for its own address and no other: a purse with
    // another authority stays where it is. The token program refuses it.
    let foreign_purse = s.draw_with((PAYEE, true), s.address, &stipend, &OTHER, AMOUNT);
    assert!(
        foreign_purse.raw_result.is_err(),
        "a purse of another owner"
    );
    assert_eq!(account(&foreign_purse, &s.address), stipend);
    assert_eq!(held(&account(&foreign_purse, &PURSE)), HELD);

    // The stored payee is what the signer is compared with.
    refused_as(
        changed(&|a| a.data[PAYEE_AT..PAYEE_AT + 32].copy_from_slice(OTHER.as_ref())),
        InstructionError::InvalidSeeds,
        "another stored payee",
    );
    refused_as(
        changed(&|a| a.data[BUMP_AT] = 0),
        InstructionError::InvalidSeeds,
        "zero stored bump with an intact layout tag",
    );
    // The stored bump is what signs. Another bump that derives an address
    // derives another one, and the runtime refuses the signature.
    let (lower, _) = lower_bump(&s);
    refused_as(
        changed(&|a| a.data[BUMP_AT] = lower),
        InstructionError::PrivilegeEscalation,
        "another stored bump",
    );
    // An account of another program, or one that is not this layout.
    refused_as(
        changed(&|a| a.owner = SYSTEM),
        InstructionError::IncorrectProgramId,
        "another owner",
    );
    for at in identity() {
        for bit in 0..8 {
            refused_as(
                changed(&|a| a.data[at] ^= 1 << bit),
                InstructionError::InvalidAccountData,
                &format!("identity byte {at}, bit {bit}"),
            );
        }
    }
    // Cut inside the stored seeds and grown back with zeros. With a
    // leading header the zero bump tells; with a final tag the tag went
    // with whatever else was cut.
    let wiped = if TAIL {
        InstructionError::InvalidAccountData
    } else {
        InstructionError::InvalidSeeds
    };
    for cut in [PAYEE_AT, BUMP_AT] {
        refused_as(
            changed(&|a| a.data[cut..].fill(0)),
            wiped.clone(),
            &format!("cut at {cut}"),
        );
    }
    if TAIL {
        // The exact length is part of the check.
        refused_as(
            changed(&|a| {
                let tag = a.data.pop().unwrap();
                a.data.extend_from_slice(&[0, tag]);
            }),
            InstructionError::InvalidAccountData,
            "one byte longer",
        );
        refused_as(
            changed(&|a| {
                a.data.pop();
            }),
            InstructionError::AccountDataTooSmall,
            "one byte shorter",
        );
    }
}
