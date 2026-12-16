//! Replay identical instructions while the producer's selected ID changes.
use mollusk_svm::{program::loader_keys::LOADER_V3, Mollusk};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_instruction_error::InstructionError;
use solana_pubkey::Pubkey;

#[path = "../../../../examples/hopper-runtime-choice/src/state.rs"]
pub mod state;

type Accounts = Vec<(Pubkey, Account)>;

struct Fixture {
    svm: Mollusk,
    caller: Pubkey,
    accounts: Accounts,
}

impl Fixture {
    fn new() -> Self {
        let caller = Pubkey::new_unique();
        let producer = Pubkey::new_unique();
        let merchant = Pubkey::new_unique();
        let feed = Pubkey::new_unique();
        let mut svm = Mollusk::default();
        let elf = std::fs::read(
            std::env::var_os("HOPPER_RUNTIME_CHOICE_SBF").expect("build hopper-runtime-choice"),
        )
        .unwrap();
        for key in [caller, producer] {
            svm.add_program_with_loader_and_elf(&key, &LOADER_V3, &elf);
        }
        let executable = Account {
            executable: true,
            ..Account::empty(1_000_000, &LOADER_V3)
        };
        let mut accounts = vec![
            (merchant, Account::empty(10_000_000, &Pubkey::default())),
            (producer, executable),
            (
                feed,
                Account::new_with_data(1_000_000, vec![0; 8], &producer),
            ),
        ];
        // IDs 0 and 1 route to pages 0 and 1 under the declared four-lane wire layout.
        for number in [0u64, 1] {
            let (page, _) = Pubkey::find_program_address(
                &[
                    b"hopper-index-v1",
                    &state::StockPage::LAYOUT_ID,
                    merchant.as_ref(),
                    &number.to_le_bytes(),
                ],
                &caller,
            );
            let mut account =
                Account::new_with_data(2_000_000, vec![0; state::StockPage::LEN], &caller);
            state::StockPage::write_init_header(&mut account.data).unwrap();
            // Distinct sentinels let the test detect writes to a neighboring cell or page.
            for (i, cell) in account.data[16..]
                .as_chunks_mut::<8>()
                .0
                .iter_mut()
                .enumerate()
            {
                cell.copy_from_slice(&(100 * number + i as u64).to_le_bytes());
            }
            accounts.push((page, account));
        }
        Self {
            svm,
            caller,
            accounts,
        }
    }

    fn ix(&self, first: u64, second: u64, quantity: u64) -> Instruction {
        let mut data = vec![1];
        for value in [first, second, quantity] {
            data.extend_from_slice(&value.to_le_bytes());
        }
        let keys = self
            .accounts
            .iter()
            .enumerate()
            .map(|(i, (key, _))| match i {
                0 => AccountMeta::new_readonly(*key, true),
                1 | 2 => AccountMeta::new_readonly(*key, false),
                _ => AccountMeta::new(*key, false),
            })
            .collect();
        Instruction::new_with_bytes(self.caller, &data, keys)
    }

    fn feed(&self, selected: u64) -> Accounts {
        let mut accounts = self.accounts.clone();
        accounts[2].1.data.copy_from_slice(&selected.to_le_bytes());
        accounts
    }

    fn accept(
        &self,
        ix: &Instruction,
        selected: u64,
        page_index: usize,
        slot: usize,
        balance: u64,
    ) {
        let accounts = self.feed(selected);
        let result = self.svm.process_instruction(ix, &accounts);
        assert_eq!(result.raw_result, Ok(()), "selection {selected}");
        let mut expected = accounts;
        let start = 16 + slot * 8;
        expected[page_index].1.data[start..start + 8].copy_from_slice(&balance.to_le_bytes());
        assert_eq!(
            result.resulting_accounts, expected,
            "all account state for ID {selected}"
        );
        println!("selected {selected}: {} CU", result.compute_units_consumed);
    }

    fn refuse(&self, label: &str, ix: &Instruction, accounts: &Accounts, error: InstructionError) {
        let result = self.svm.process_instruction(ix, accounts);
        assert_eq!(result.raw_result, Err(error), "{label}");
        assert_eq!(
            &result.resulting_accounts, accounts,
            "{label} changed accounts"
        );
        println!(
            "{label}: {:?}, {} CU",
            result.raw_result, result.compute_units_consumed
        );
    }
}

#[test]
#[ignore = "requires HOPPER_RUNTIME_CHOICE_SBF"]
fn selection_after_cpi_is_limited_to_authorized_logical_ids() {
    let f = Fixture::new();
    let ix = f.ix(0, 1, 7);
    f.accept(&ix, 0, 3, 0, 7);
    f.accept(&ix, 1, 4, 1, 108);
    let mut reversed = ix.clone();
    reversed.accounts.swap(3, 4);
    f.accept(&reversed, 1, 4, 1, 108);
    let mut shared = f.ix(0, 4, 7);
    shared.accounts.pop();
    f.accept(&shared, 0, 3, 0, 7);
    f.accept(&shared, 4, 3, 4, 11);
    // ID 4 maps to page 0, already present and writable, but is outside {0,1}.
    f.refuse(
        "unapproved record on supplied page",
        &ix,
        &f.feed(4),
        InstructionError::InvalidInstructionData,
    );
    let mut missing = ix.clone();
    missing.accounts.pop();
    // The framework returns Solana's original ABI code here.
    #[allow(deprecated)]
    let missing_keys = InstructionError::NotEnoughAccountKeys;
    f.refuse("missing selected page", &missing, &f.feed(1), missing_keys);
    let mut duplicated = ix.clone();
    duplicated.accounts[4] = duplicated.accounts[3].clone();
    f.refuse(
        "duplicated page",
        &duplicated,
        &f.feed(0),
        InstructionError::InvalidAccountData,
    );
    let mut alias = ix.clone();
    alias.accounts[4] = alias.accounts[2].clone();
    f.refuse(
        "unused extra aliases declared feed",
        &alias,
        &f.feed(0),
        InstructionError::InvalidAccountData,
    );
    let mut readonly = ix.clone();
    readonly.accounts[3].is_writable = false;
    f.refuse(
        "readonly selected page",
        &readonly,
        &f.feed(0),
        InstructionError::Immutable,
    );
    let mut unsigned = ix.clone();
    unsigned.accounts[0].is_signer = false;
    f.refuse(
        "unsigned merchant",
        &unsigned,
        &f.feed(0),
        InstructionError::MissingRequiredSignature,
    );
    let mut wrong_feed = f.feed(0);
    wrong_feed[2].1.owner = f.caller;
    f.refuse(
        "wrong feed owner",
        &ix,
        &wrong_feed,
        InstructionError::IncorrectProgramId,
    );
    let mut wrong_page = f.feed(0);
    wrong_page[3].1.owner = Pubkey::default();
    f.refuse(
        "wrong selected page owner",
        &ix,
        &wrong_page,
        InstructionError::IncorrectProgramId,
    );
    f.refuse(
        "overflow",
        &f.ix(0, 1, u64::MAX),
        &f.feed(1),
        InstructionError::ArithmeticOverflow,
    );

    let before = f.feed(1);
    let payer = before[0].0;
    let result =
        f.svm
            .process_transaction_instructions(&[ix, f.ix(0, 1, u64::MAX)], &before, Some(&payer));
    match result.program_result {
        mollusk_svm::result::types::TransactionProgramResult::Failure(1, error) => assert_eq!(
            u64::from(error),
            u64::from(hopper::prelude::ProgramError::ArithmeticOverflow),
        ),
        other => panic!("expected an overflow in the second instruction, got {other:?}"),
    }
    assert_eq!(
        result.resulting_accounts, before,
        "a later failure must roll back the first restock"
    );
}
