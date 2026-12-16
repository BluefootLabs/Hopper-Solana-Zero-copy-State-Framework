//! One program calling another through the `cpi` module `declare_program!`
//! generates, and reading what the call returns. Both sides are compiled
//! `#[program]` fixtures.
use mollusk_svm::{program::loader_keys::LOADER_V3, result::InstructionResult, Mollusk};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_instruction_error::InstructionError;
use solana_pubkey::Pubkey;
#[path = "../../../typed-calls/client/src/state.rs"]
mod state;

/// The address the client's `declare_program!` names for the desk. The desk
/// is deployed there on devnet, so the same client binary runs on both.
const DESK: Pubkey = Pubkey::from_str_const("AiBfWkJ5frntMhX8GqH8Ca1WdvtzobbfNBvuDtDac5Z3");

struct Harness {
    svm: Mollusk,
    client: Pubkey,
    /// A second deployment of the desk, at an address the client does not
    /// know ahead of time.
    other_desk: Pubkey,
    program: Account,
}

impl Harness {
    fn new() -> Self {
        let read = |var: &str| {
            std::fs::read(std::env::var(var).unwrap_or_else(|_| panic!("set {var}"))).unwrap()
        };
        let client_elf = read("HOPPER_TYPED_CALLS_CLIENT_SBF");
        let desk_elf = read("HOPPER_TYPED_CALLS_DESK_SBF");
        let client = Pubkey::new_unique();
        let other_desk = Pubkey::new_unique();
        let mut svm = Mollusk::default();
        svm.add_program_with_loader_and_elf(&client, &LOADER_V3, &client_elf);
        svm.add_program_with_loader_and_elf(&DESK, &LOADER_V3, &desk_elf);
        svm.add_program_with_loader_and_elf(&other_desk, &LOADER_V3, &desk_elf);
        let program = Account {
            lamports: 1_000_000,
            owner: LOADER_V3,
            executable: true,
            ..Account::default()
        };
        Self {
            svm,
            client,
            other_desk,
            program,
        }
    }

    /// Run a client instruction over `book`, the desk at its declared
    /// address, and any further accounts.
    fn ask(
        &self,
        data: &[u8],
        book: (Pubkey, Account),
        more: &[(Pubkey, Account, bool)],
    ) -> InstructionResult {
        let mut metas = vec![AccountMeta::new_readonly(book.0, false)];
        let mut accounts = vec![book];
        for (key, account, writable) in more {
            metas.push(if *writable {
                AccountMeta::new(*key, false)
            } else {
                AccountMeta::new_readonly(*key, false)
            });
            accounts.push((*key, account.clone()));
        }
        self.svm.process_instruction(
            &Instruction::new_with_bytes(self.client, data, metas),
            &accounts,
        )
    }

    fn desk(&self) -> (Pubkey, Account, bool) {
        (DESK, self.program.clone(), false)
    }
}

fn book(lamports: u64) -> (Pubkey, Account) {
    (
        Pubkey::new_from_array([0xb0; 32]),
        Account::empty(lamports, &Pubkey::new_from_array([0; 32])),
    )
}

#[test]
#[ignore = "requires compiled typed-calls fixtures"]
fn a_call_hands_back_what_the_instruction_returns() {
    let h = Harness::new();

    // A native integer.
    let mut data = vec![0];
    data.extend_from_slice(&14u64.to_le_bytes());
    let result = h.ask(&data, book(1), &[h.desk()]);
    assert_eq!(result.raw_result, Ok(()));
    assert_eq!(result.return_data, 42u64.to_le_bytes());
    println!(
        "u64 through a generated call: {} CU",
        result.compute_units_consumed
    );

    // A bool, both ways.
    for (lamports, open) in [(1, 1u8), (0, 0)] {
        let result = h.ask(&[1], book(lamports), &[h.desk()]);
        assert_eq!(result.raw_result, Ok(()));
        assert_eq!(result.return_data, [open]);
    }

    // An address.
    let result = h.ask(&[2], book(1), &[h.desk()]);
    assert_eq!(result.raw_result, Ok(()));
    assert_eq!(result.return_data, book(1).0.to_bytes());

    // A struct the client does not define: read into the client's own type
    // of the same sixteen bytes. The client returns the price it found.
    let mut data = vec![3];
    data.extend_from_slice(&6u32.to_le_bytes());
    let result = h.ask(&data, book(1), &[h.desk()]);
    assert_eq!(result.raw_result, Ok(()));
    assert_eq!(result.return_data, 42u64.to_le_bytes());

    // Nothing: the call returns `()`, and so does the client.
    let result = h.ask(&[4], book(1), &[h.desk()]);
    assert_eq!(result.raw_result, Ok(()));
    assert!(result.return_data.is_empty());
}

#[test]
#[ignore = "requires compiled typed-calls fixtures"]
fn the_declared_address_is_the_only_program_a_pinned_call_reaches() {
    let h = Harness::new();
    let mut data = vec![0];
    data.extend_from_slice(&14u64.to_le_bytes());

    // `Program<'info, desk::Id>` refuses another deployment of the same code
    // before any call is made.
    let result = h.ask(&data, book(1), &[(h.other_desk, h.program.clone(), false)]);
    assert_eq!(result.raw_result, Err(InstructionError::IncorrectProgramId));

    // `invoke_on` calls the address it is given, and accepts the value that
    // address returns.
    data[0] = 5;
    let result = h.ask(&data, book(1), &[(h.other_desk, h.program.clone(), false)]);
    assert_eq!(result.raw_result, Ok(()));
    assert_eq!(result.return_data, 42u64.to_le_bytes());
}

#[test]
#[ignore = "requires compiled typed-calls fixtures"]
fn a_held_account_is_lent_to_the_call() {
    let h = Harness::new();
    // The client's own account, built the way its layout says.
    let ledger_key = Pubkey::new_unique();
    let mut ledger = Account::new_with_data(7_000, vec![0; state::Ledger::LEN], &h.client);
    state::Ledger::write_init_header(&mut ledger.data).unwrap();

    let mut data = vec![6];
    data.extend_from_slice(&10u64.to_le_bytes());
    let result = h.svm.process_instruction(
        &Instruction::new_with_bytes(
            h.client,
            &data,
            vec![
                AccountMeta::new(ledger_key, false),
                AccountMeta::new_readonly(DESK, false),
            ],
        ),
        &[(ledger_key, ledger.clone()), (DESK, h.program.clone())],
    );
    assert_eq!(result.raw_result, Ok(()));
    // The quote (three for one) plus the lamports the desk weighed.
    assert_eq!(result.return_data, (30u64 + 7_000).to_le_bytes());
    // And the client wrote the quote into the account once it held it again.
    let after = result.get_account(&ledger_key).unwrap();
    assert_eq!(after.data[state::Ledger::LEN - 8..], 30u64.to_le_bytes());
    assert_eq!(after.lamports, 7_000);
    println!(
        "two calls over a held account: {} CU",
        result.compute_units_consumed
    );
}

/// The ledger the program creates for itself is the account `held` lends:
/// what a deployment on a live cluster does, where nothing can hand the
/// program an account that is already its own.
#[test]
#[ignore = "requires compiled typed-calls fixtures"]
fn the_program_opens_the_ledger_it_then_lends() {
    let h = Harness::new();
    let payer = Pubkey::new_unique();
    let ledger_key = Pubkey::new_unique();
    let (system, system_account) = mollusk_svm::program::keyed_account_for_system_program();
    let opened = h.svm.process_instruction(
        &Instruction::new_with_bytes(
            h.client,
            &[13],
            vec![
                AccountMeta::new(payer, true),
                AccountMeta::new(ledger_key, true),
                AccountMeta::new_readonly(system, false),
            ],
        ),
        &[
            (payer, Account::empty(10_000_000, &system)),
            (ledger_key, Account::default()),
            (system, system_account),
        ],
    );
    assert_eq!(opened.raw_result, Ok(()));
    let ledger = opened.get_account(&ledger_key).unwrap().clone();
    assert_eq!(ledger.owner, h.client);
    assert_eq!(ledger.data.len(), state::Ledger::LEN);
    let mut expected = vec![0u8; state::Ledger::LEN];
    state::Ledger::write_init_header(&mut expected).unwrap();
    assert_eq!(ledger.data, expected);

    let mut data = vec![6];
    data.extend_from_slice(&10u64.to_le_bytes());
    let result = h.svm.process_instruction(
        &Instruction::new_with_bytes(
            h.client,
            &data,
            vec![
                AccountMeta::new(ledger_key, false),
                AccountMeta::new_readonly(DESK, false),
            ],
        ),
        &[(ledger_key, ledger.clone()), (DESK, h.program.clone())],
    );
    assert_eq!(result.raw_result, Ok(()));
    assert_eq!(result.return_data, (30u64 + ledger.lamports).to_le_bytes());
    let after = result.get_account(&ledger_key).unwrap();
    assert_eq!(after.data[state::Ledger::LEN - 8..], 30u64.to_le_bytes());
}

#[test]
#[ignore = "requires compiled typed-calls fixtures"]
fn an_optional_role_is_filled_in_or_left_out() {
    let h = Harness::new();
    let jar = (
        Pubkey::new_from_array([0x7a; 32]),
        Account::empty(1, &Pubkey::new_from_array([0; 32])),
        true,
    );
    for (with_jar, expected) in [(1u8, 1u64), (0, 0)] {
        let result = h.ask(&[7, with_jar], book(1), &[jar.clone(), h.desk()]);
        assert_eq!(result.raw_result, Ok(()), "with_jar {with_jar}");
        assert_eq!(result.return_data, expected.to_le_bytes());
    }
}

#[test]
#[ignore = "requires compiled typed-calls fixtures"]
fn a_value_the_called_program_did_not_produce_is_refused() {
    let h = Harness::new();
    let refused = |label: &str, result: InstructionResult, expected: InstructionError| {
        assert_eq!(result.raw_result, Err(expected), "{label}");
    };

    // The interface says `touch` returns a value. The desk sets nothing.
    refused(
        "nothing returned",
        h.ask(&[8], book(1), &[h.desk()]),
        InstructionError::InvalidAccountData,
    );

    // `relay` sets nothing itself; the deployment it calls does. The bytes
    // are there and well formed, and they are not the desk's.
    refused(
        "set by a program the desk called",
        h.ask(
            &[9],
            book(1),
            &[h.desk(), (h.other_desk, h.program.clone(), false)],
        ),
        InstructionError::IncorrectProgramId,
    );

    // Four bytes where the interface says eight.
    refused(
        "shorter than declared",
        h.ask(&[10], book(1), &[h.desk()]),
        InstructionError::AccountDataTooSmall,
    );

    // One byte, as declared, that is not a bool.
    refused(
        "not a bool",
        h.ask(&[11], book(1), &[h.desk()]),
        InstructionError::InvalidAccountData,
    );

    // Eight bytes where the interface says four.
    let mut data = vec![12];
    data.extend_from_slice(&14u64.to_le_bytes());
    refused(
        "longer than declared",
        h.ask(&data, book(1), &[h.desk()]),
        InstructionError::InvalidAccountData,
    );
}
