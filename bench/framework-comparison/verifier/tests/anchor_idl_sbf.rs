//! One program calling another through the interface `declare_program!`
//! reads from an Anchor IDL. The called program speaks Anchor's wire format:
//! eight-byte discriminators and Borsh arguments. Both sides are compiled
//! fixtures.
use mollusk_svm::{program::loader_keys::LOADER_V3, result::InstructionResult, Mollusk};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_instruction_error::InstructionError;
use solana_pubkey::Pubkey;

/// The address the IDL names for the gate.
const GATE: Pubkey = Pubkey::from_str_const("9F74TjpF9PEe23WvDSo6VoA4nNfZAkm3AnK47NU69eMF");

struct Harness {
    svm: Mollusk,
    caller: Pubkey,
    /// A second deployment of the gate, at an address the IDL does not name.
    other_gate: Pubkey,
    program: Account,
}

impl Harness {
    fn new() -> Self {
        let read = |var: &str| {
            std::fs::read(std::env::var(var).unwrap_or_else(|_| panic!("set {var}"))).unwrap()
        };
        let caller_elf = read("HOPPER_ANCHOR_IDL_CALLER_SBF");
        let gate_elf = read("HOPPER_ANCHOR_IDL_GATE_SBF");
        let caller = Pubkey::new_unique();
        let other_gate = Pubkey::new_unique();
        let mut svm = Mollusk::default();
        svm.add_program_with_loader_and_elf(&caller, &LOADER_V3, &caller_elf);
        svm.add_program_with_loader_and_elf(&GATE, &LOADER_V3, &gate_elf);
        svm.add_program_with_loader_and_elf(&other_gate, &LOADER_V3, &gate_elf);
        let program = Account {
            lamports: 1_000_000,
            owner: LOADER_V3,
            executable: true,
            ..Account::default()
        };
        Self {
            svm,
            caller,
            other_gate,
            program,
        }
    }

    /// Run a caller instruction over a lane and the gate at `gate`.
    fn run(&self, data: &[u8], gate: Pubkey) -> InstructionResult {
        let lane = Pubkey::new_from_array([0x1a; 32]);
        self.svm.process_instruction(
            &Instruction::new_with_bytes(
                self.caller,
                data,
                vec![
                    AccountMeta::new_readonly(lane, false),
                    AccountMeta::new_readonly(gate, false),
                ],
            ),
            &[
                (lane, Account::new(1, 0, &Pubkey::new_from_array([0; 32]))),
                (gate, self.program.clone()),
            ],
        )
    }
}

fn price(amount: u64, floor: u64) -> Vec<u8> {
    let mut data = vec![0];
    data.extend_from_slice(&amount.to_le_bytes());
    data.extend_from_slice(&floor.to_le_bytes());
    data
}

fn label(text: &[u8]) -> Vec<u8> {
    let mut data = vec![1];
    data.extend_from_slice(text);
    data
}

#[test]
#[ignore = "requires the compiled anchor-idl fixtures"]
fn a_call_read_from_an_anchor_idl_reaches_the_program_and_returns_its_value() {
    let h = Harness::new();

    // Fixed arguments. The generated call wrote the discriminator and both
    // integers, the gate decoded them, and the `u64` it returned came back.
    let result = h.run(&price(14, 40), GATE);
    assert_eq!(result.raw_result, Ok(()));
    assert_eq!(result.return_data, 42u64.to_le_bytes());
    println!(
        "u64 through a call read from an Anchor IDL: {} CU",
        result.compute_units_consumed
    );

    // The second argument arrived as the second argument: a floor above the
    // price is the gate's refusal, handed back to the transaction.
    let result = h.run(&price(14, 43), GATE);
    assert_eq!(result.raw_result, Err(InstructionError::InvalidArgument));

    // A string. The caller encoded the data and the call carried it.
    for text in [&b"north"[..], b"", &[b'x'; 32]] {
        let result = h.run(&label(text), GATE);
        assert_eq!(result.raw_result, Ok(()), "{text:?}");
        assert_eq!(result.return_data, (text.len() as u64).to_le_bytes());
    }
    println!(
        "string through a call that takes encoded data: {} CU",
        h.run(&label(b"north"), GATE).compute_units_consumed
    );
    // The gate reads the string as Borsh wrote it, so text that is not
    // UTF-8 is the gate's refusal.
    let result = h.run(&label(&[0xff, 0xfe]), GATE);
    assert_eq!(
        result.raw_result,
        Err(InstructionError::InvalidInstructionData)
    );
}

#[test]
#[ignore = "requires the compiled anchor-idl fixtures"]
fn a_call_is_refused_before_it_is_made_when_it_cannot_be_the_instruction() {
    let h = Harness::new();

    // Data that starts with another instruction's discriminator never
    // leaves the caller. A cross-program call costs at least a thousand
    // compute units, and this instruction used fewer.
    let result = h.run(&[2], GATE);
    assert_eq!(
        result.raw_result,
        Err(InstructionError::InvalidInstructionData)
    );
    assert!(
        result.compute_units_consumed < 1_000,
        "no call was made: {} CU",
        result.compute_units_consumed
    );

    // The IDL names the gate's address, the context pins the program
    // account to it, and another deployment is refused by the context.
    let result = h.run(&price(14, 40), h.other_gate);
    assert_eq!(result.raw_result, Err(InstructionError::IncorrectProgramId));
}
