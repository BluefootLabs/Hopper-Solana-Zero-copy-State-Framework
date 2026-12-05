//! One program calling another through the `cpi` module `declare_program!`
//! generates, with arguments that have no one length: a string, a vector,
//! an optional value and a trailing byte slice. Both sides are compiled
//! `#[program]` fixtures. The journal answers with a number worked out from
//! what it read, so an answer that matches is data that arrived as sent.
use mollusk_svm::{program::loader_keys::LOADER_V3, result::InstructionResult, Mollusk};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_instruction_error::InstructionError;
use solana_pubkey::Pubkey;
#[path = "../../../typed-calls/journal/src/fold.rs"]
mod fold;

/// The address the scribe's `declare_program!` names for the journal.
const JOURNAL: Pubkey = Pubkey::from_str_const("HgddY8WfT5oBAKTkgr1rABqFDXVtrsuHmUxJ8sUNjdt1");

struct Harness {
    svm: Mollusk,
    scribe: Pubkey,
    program: Account,
}

impl Harness {
    fn new() -> Self {
        let read = |var: &str| {
            std::fs::read(std::env::var(var).unwrap_or_else(|_| panic!("set {var}"))).unwrap()
        };
        let scribe_elf = read("HOPPER_TYPED_CALLS_SCRIBE_SBF");
        let journal_elf = read("HOPPER_TYPED_CALLS_JOURNAL_SBF");
        let scribe = Pubkey::new_unique();
        let mut svm = Mollusk::default();
        svm.add_program_with_loader_and_elf(&scribe, &LOADER_V3, &scribe_elf);
        svm.add_program_with_loader_and_elf(&JOURNAL, &LOADER_V3, &journal_elf);
        let program = Account {
            lamports: 1_000_000,
            owner: LOADER_V3,
            executable: true,
            ..Account::default()
        };
        Self {
            svm,
            scribe,
            program,
        }
    }

    /// Run a scribe instruction over the book and the journal.
    fn write(&self, data: &[u8]) -> InstructionResult {
        let book = Pubkey::new_from_array([0xb0; 32]);
        self.svm.process_instruction(
            &Instruction::new_with_bytes(
                self.scribe,
                data,
                vec![
                    AccountMeta::new_readonly(book, false),
                    AccountMeta::new_readonly(JOURNAL, false),
                ],
            ),
            &[
                (book, Account::new(1, 0, &Pubkey::new_from_array([0; 32]))),
                (JOURNAL, self.program.clone()),
            ],
        )
    }

    /// Run one and expect the journal's answer back.
    fn answered(&self, label: &str, data: &[u8], expected: u64) -> u64 {
        let result = self.write(data);
        assert_eq!(result.raw_result, Ok(()), "{label}");
        assert_eq!(result.return_data, expected.to_le_bytes(), "{label}");
        result.compute_units_consumed
    }
}

/// A two-byte count and the bytes it counts.
fn counted(count: usize, bytes: &[u8]) -> Vec<u8> {
    let mut out = (count as u16).to_le_bytes().to_vec();
    out.extend_from_slice(bytes);
    out
}

fn text(tag: u8, value: &str) -> Vec<u8> {
    [&[tag][..], &counted(value.len(), value.as_bytes())].concat()
}

fn marks(values: &[u64]) -> Vec<u8> {
    let bytes: Vec<u8> = values.iter().flat_map(|mark| mark.to_le_bytes()).collect();
    counted(values.len(), &bytes)
}

fn optional(value: Option<&[u8]>, width: usize) -> Vec<u8> {
    match value {
        Some(bytes) => [&[1u8][..], bytes].concat(),
        None => vec![0; 1 + width],
    }
}

#[test]
#[ignore = "requires compiled typed-calls fixtures"]
fn a_string_reaches_the_called_program() {
    let h = Harness::new();

    // Bounded at 24 bytes by the journal: empty, short, with a character of
    // more than one byte, and exactly at the bound.
    for name in ["", "north", "caf\u{e9} 9", "twenty-four bytes of it."] {
        let typed = h.answered(name, &text(0, name), fold::title(name));
        let by_hand = h.answered(name, &text(1, name), fold::title(name));
        println!(
            "title of {} bytes: generated call {typed} CU, by hand {by_hand} CU",
            name.len()
        );
    }

    // One byte past the journal's bound is refused by the call, before the
    // journal is asked. Written by hand, the scribe's own test refuses it.
    let long = "twenty-five bytes of it..";
    assert_eq!(long.len(), 25);
    for tag in [0, 1] {
        assert_eq!(
            h.write(&text(tag, long)).raw_result,
            Err(InstructionError::InvalidInstructionData)
        );
    }

    // A string with no bound of the journal's own goes through a buffer
    // the scribe keeps, and is refused when it does not fit that buffer.
    let line = "a description that is longer than a title may be";
    h.answered("describe", &text(2, line), fold::describe(line));
    h.answered("describe nothing", &text(2, ""), fold::describe(""));
    let long = "x".repeat(78);
    assert_eq!(
        h.write(&text(2, &long)).raw_result,
        Err(InstructionError::InvalidInstructionData)
    );
    // 77 bytes is the discriminator, the count and the text in 80.
    let fits = "x".repeat(77);
    h.answered(
        "describe to the brim",
        &text(2, &fits),
        fold::describe(&fits),
    );

    // The journal bounds a chapter at 1,000 bytes, which makes the data
    // 1,003: the longest a call keeps on its own stack is 1,024.
    for length in [0, 40, 1000] {
        let chapter = "y".repeat(length);
        let cost = h.answered("chapter", &text(9, &chapter), fold::chapter(&chapter));
        println!("chapter of {length} bytes through a generated call: {cost} CU");
    }
    let long = "y".repeat(1001);
    assert_eq!(
        h.write(&text(9, &long)).raw_result,
        Err(InstructionError::InvalidInstructionData)
    );
}

#[test]
#[ignore = "requires compiled typed-calls fixtures"]
fn a_vector_reaches_the_called_program() {
    let h = Harness::new();

    for values in [&[][..], &[7], &[1, u64::MAX, 3, 4]] {
        let data = [&[3u8][..], &marks(values)].concat();
        let cost = h.answered("tally", &data, fold::tally(values.iter().copied()));
        println!(
            "tally of {} marks through a generated call: {cost} CU",
            values.len()
        );
    }

    for tags in [&[][..], &[9], &[1, 2, 3, 4, 5, 6]] {
        let data = [&[4u8][..], &counted(tags.len(), tags)].concat();
        h.answered("tag", &data, fold::tag(tags));
    }
}

#[test]
#[ignore = "requires compiled typed-calls fixtures"]
fn an_optional_value_reaches_the_called_program() {
    let h = Harness::new();
    let keeper = [0x5a; 32];
    for (every, with_keeper) in [
        (None, false),
        (Some(0u64), false),
        (Some(u64::MAX), true),
        (None, true),
    ] {
        let data = [
            &[5u8][..],
            &optional(every.map(u64::to_le_bytes).as_ref().map(|b| &b[..]), 8),
            &optional(with_keeper.then_some(&keeper[..]), 32),
        ]
        .concat();
        let expected = fold::pace(every, with_keeper.then_some(&keeper));
        h.answered("pace", &data, expected);
    }
}

#[test]
#[ignore = "requires compiled typed-calls fixtures"]
fn the_rest_of_the_data_reaches_the_called_program() {
    let h = Harness::new();

    let long = [0xa5u8; 64];
    for body in [&[][..], &[9, 0, 255], &long[..]] {
        let data = |tag: u8| [&[tag][..], &513u16.to_le_bytes(), body].concat();
        let typed = h.answered("append", &data(6), fold::append(513, body));
        let by_hand = h.answered("append by hand", &data(7), fold::append(513, body));
        println!(
            "append of {} bytes: generated call {typed} CU, by hand {by_hand} CU",
            body.len()
        );
    }

    // One byte more than the scribe's buffer holds, either way.
    let over = [0u8; 65];
    for tag in [6, 7] {
        let data = [&[tag][..], &513u16.to_le_bytes(), &over[..]].concat();
        assert_eq!(
            h.write(&data).raw_result,
            Err(InstructionError::InvalidInstructionData)
        );
    }
}

#[test]
#[ignore = "requires compiled typed-calls fixtures"]
fn every_form_in_one_instruction() {
    let h = Harness::new();
    /// A page, a limit, a title, marks and a body.
    type Entry<'a> = (u16, Option<u64>, &'a str, &'a [u64], &'a [u8]);
    let cases: [Entry<'_>; 3] = [
        (0, None, "", &[], &[]),
        (7, Some(40), "ledger", &[3, 5], &[1, 2, 3]),
        (
            u16::MAX,
            Some(u64::MAX),
            "twenty-four bytes of it.",
            &[1, 2, 3, 4],
            &[0xee; 64],
        ),
    ];
    for (page, limit, title, values, body) in cases {
        let data = [
            &[8u8][..],
            &page.to_le_bytes(),
            &optional(limit.map(u64::to_le_bytes).as_ref().map(|b| &b[..]), 8),
            &counted(title.len(), title.as_bytes()),
            &marks(values),
            body,
        ]
        .concat();
        let expected = fold::entry(page, limit, title, values.iter().copied(), body);
        let cost = h.answered("entry", &data, expected);
        println!(
            "entry of {} data bytes through a generated call: {cost} CU",
            data.len()
        );
    }
}
