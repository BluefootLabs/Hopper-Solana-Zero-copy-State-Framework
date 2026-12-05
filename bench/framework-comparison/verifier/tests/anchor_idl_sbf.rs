//! One program calling two others through the interfaces `declare_program!`
//! reads from their Anchor IDLs. All three are compiled fixtures.
//!
//! The gate is a Hopper program that speaks Anchor's wire format. The
//! weighbridge is written with Anchor: the entrypoint, the dispatcher and
//! the Borsh decoding are Anchor's own, and its IDL is the one Anchor
//! builds. It answers with a number folded from the values it decoded, so
//! an answer that matches is data Anchor read as it was meant.
use mollusk_svm::{program::loader_keys::LOADER_V3, result::InstructionResult, Mollusk};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_instruction_error::InstructionError;
use solana_pubkey::Pubkey;
#[path = "../../../anchor-idl/reference/src/fold.rs"]
mod fold;

/// The address the IDL names for the gate.
const GATE: Pubkey = Pubkey::from_str_const("9F74TjpF9PEe23WvDSo6VoA4nNfZAkm3AnK47NU69eMF");

/// The address the weighbridge declares, which its IDL carries.
const BRIDGE: Pubkey = Pubkey::from_str_const("BpUv7aGZcYze72nDMhSyPMsxHtjQaNCU1XLJ3pwPgdGD");

/// What Anchor answers when it cannot decode an instruction's arguments:
/// `ErrorCode::InstructionDidNotDeserialize`.
const DID_NOT_DESERIALIZE: u32 = 102;

struct Harness {
    svm: Mollusk,
    caller: Pubkey,
    /// A second deployment of the gate, at an address the IDL does not name.
    other_gate: Pubkey,
    program: Account,
}

fn elf(var: &str) -> Vec<u8> {
    std::fs::read(std::env::var(var).unwrap_or_else(|_| panic!("set {var}"))).unwrap()
}

impl Harness {
    fn new() -> Self {
        let caller_elf = elf("HOPPER_ANCHOR_IDL_CALLER_SBF");
        let gate_elf = elf("HOPPER_ANCHOR_IDL_GATE_SBF");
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

    /// The same, with the program written with Anchor at its own address.
    fn with_bridge() -> Self {
        let mut harness = Self::new();
        harness.svm.add_program_with_loader_and_elf(
            &BRIDGE,
            &LOADER_V3,
            &elf("HOPPER_ANCHOR_IDL_WEIGHBRIDGE_SBF"),
        );
        harness
    }

    /// Run a caller instruction over a lane and the program at `callee`.
    fn run(&self, data: &[u8], callee: Pubkey) -> InstructionResult {
        let lane = Pubkey::new_from_array([0x1a; 32]);
        self.svm.process_instruction(
            &Instruction::new_with_bytes(
                self.caller,
                data,
                vec![
                    AccountMeta::new_readonly(lane, false),
                    AccountMeta::new_readonly(callee, false),
                ],
            ),
            &[
                (lane, Account::new(1, 0, &Pubkey::new_from_array([0; 32]))),
                (callee, self.program.clone()),
            ],
        )
    }

    /// Run one that reaches the weighbridge and expect its answer back.
    /// Returns what the whole instruction cost.
    fn answered(&self, label: &str, data: &[u8], expected: u64) -> u64 {
        let result = self.run(data, BRIDGE);
        assert_eq!(result.raw_result, Ok(()), "{label}");
        assert_eq!(result.return_data, expected.to_le_bytes(), "{label}");
        result.compute_units_consumed
    }
}

fn price(amount: u64, floor: u64) -> Vec<u8> {
    let mut data = vec![0];
    data.extend_from_slice(&amount.to_le_bytes());
    data.extend_from_slice(&floor.to_le_bytes());
    data
}

// The caller is a Hopper program, so its own arguments are in Hopper's
// format: a two-byte count before a string or a vector, and an optional
// value as a tag and the value's width whether it is there or not.

fn counted(count: usize, bytes: &[u8]) -> Vec<u8> {
    let mut out = (count as u16).to_le_bytes().to_vec();
    out.extend_from_slice(bytes);
    out
}

fn text(value: &str) -> Vec<u8> {
    counted(value.len(), value.as_bytes())
}

fn optional(value: Option<&[u8]>, width: usize) -> Vec<u8> {
    match value {
        Some(bytes) => [&[1u8][..], bytes].concat(),
        None => vec![0; 1 + width],
    }
}

fn label(value: &[u8]) -> Vec<u8> {
    [&[1u8][..], &counted(value.len(), value)].concat()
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

    // A string. The call wrote the four-byte count and the text, and the
    // gate, which reads them as Borsh wrote them, answered with the length.
    for value in [&b"north"[..], b"", &[b'x'; 32]] {
        let result = h.run(&label(value), GATE);
        assert_eq!(result.raw_result, Ok(()), "{value:?}");
        assert_eq!(result.return_data, (value.len() as u64).to_le_bytes());
    }
    println!(
        "string through a call read from an Anchor IDL: {} CU",
        h.run(&label(b"north"), GATE).compute_units_consumed
    );
}

#[test]
#[ignore = "requires the compiled anchor-idl fixtures"]
fn a_call_is_refused_before_it_is_made_when_it_cannot_be_sent() {
    let h = Harness::new();

    // The caller keeps room for a label of 32 bytes. One more does not fit
    // the buffer it hands the call, and the call stops there. A
    // cross-program call costs at least a thousand compute units, and this
    // instruction used fewer.
    let result = h.run(&label(&[b'x'; 33]), GATE);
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

fn loads(values: &[u32]) -> Vec<u8> {
    let bytes: Vec<u8> = values.iter().flat_map(|load| load.to_le_bytes()).collect();
    counted(values.len(), &bytes)
}

fn weigh(tag: u8, plate: &str, values: &[u32], limit: Option<u32>) -> Vec<u8> {
    [
        &[tag][..],
        &optional(limit.map(u32::to_le_bytes).as_ref().map(|b| &b[..]), 4),
        &text(plate),
        &loads(values),
    ]
    .concat()
}

#[test]
#[ignore = "requires the compiled anchor-idl fixtures"]
fn a_string_a_vector_and_an_option_reach_a_program_written_with_anchor() {
    let h = Harness::with_bridge();
    let cases: [(&str, &[u32], Option<u32>); 4] = [
        ("", &[], None),
        ("KX-4471", &[8_200, 9_100, 7_600], Some(26_000)),
        ("caf\u{e9} 9", &[u32::MAX], Some(0)),
        // The most this caller forwards of each.
        ("TWELVE-BYTES", &[1, 2, 3, 4, 5, 6], None),
    ];
    for (plate, values, limit) in cases {
        let expected = fold::weigh(plate, values, limit);
        let typed = h.answered(plate, &weigh(3, plate, values, limit), expected);
        let by_hand = h.answered(plate, &weigh(4, plate, values, limit), expected);
        println!(
            "weigh, plate of {} bytes and {} loads: generated call {typed} CU, by hand {by_hand} CU",
            plate.len(),
            values.len()
        );
    }
}

#[test]
#[ignore = "requires the compiled anchor-idl fixtures"]
fn bytes_and_optional_strings_and_vectors_reach_it() {
    let h = Harness::with_bridge();
    let consignee = [0x5c; 32];
    let sheet = [0xa5u8; 48];
    for with in 0..4u8 {
        for (cargo, key, note, hazards) in [
            (&[][..], None, "", &[][..]),
            (
                &[9, 0, 255][..],
                Some(&consignee),
                "fragile",
                &[3u16, 1_202][..],
            ),
            (
                &sheet[..],
                None,
                "twenty-four bytes of it.",
                &[1, 2, 3, 4][..],
            ),
        ] {
            let codes: Vec<u8> = hazards.iter().flat_map(|code| code.to_le_bytes()).collect();
            let data = [
                &[5u8][..],
                &optional(key.map(|key| &key[..]), 32),
                &[with],
                &text(note),
                &counted(hazards.len(), &codes),
                cargo,
            ]
            .concat();
            // An absent note and an empty one are two different answers.
            let expected = fold::declare(
                cargo,
                key,
                (with & 1 != 0).then_some(note),
                (with & 2 != 0).then_some(hazards),
            );
            h.answered("declare", &data, expected);
        }
    }
}

#[test]
#[ignore = "requires the compiled anchor-idl fixtures"]
fn a_vector_of_structs_reaches_it() {
    let h = Harness::with_bridge();
    let inspector = [0x77; 32];
    let cases: [&[(u64, bool)]; 3] = [
        &[],
        &[(7, true)],
        &[(1, true), (u64::MAX, false), (3, false), (4, true)],
    ];
    for seals in cases {
        for passed in [false, true] {
            // Each seal as the caller's struct holds it: the number, then
            // one byte for the flag.
            let bytes: Vec<u8> = seals
                .iter()
                .flat_map(|(id, intact)| [&id.to_le_bytes()[..], &[u8::from(*intact)]].concat())
                .collect();
            let data = [
                &[6u8][..],
                &inspector[..],
                &[u8::from(passed)],
                &counted(seals.len(), &bytes),
            ]
            .concat();
            let expected = fold::inspect(seals.iter().copied(), &inspector, passed);
            let cost = h.answered("inspect", &data, expected);
            println!(
                "inspect, {} seals through a generated call: {cost} CU",
                seals.len()
            );
        }
    }
}

fn admit(km: u32, toll: Option<u64>, fee: u64, town: &str, class: &[u8]) -> Vec<u8> {
    [
        &[7u8][..],
        &km.to_le_bytes(),
        &optional(toll.map(u64::to_le_bytes).as_ref().map(|b| &b[..]), 8),
        &fee.to_le_bytes(),
        &text(town),
        class,
    ]
    .concat()
}

#[test]
#[ignore = "requires the compiled anchor-idl fixtures"]
fn a_struct_with_a_string_and_an_enum_with_values_reach_it() {
    let h = Harness::with_bridge();

    // The enum is the one argument the call does not write. These are the
    // bytes Borsh writes for each variant: the variant's index, then its
    // fields.
    let car = [0u8];
    let truck = [1u8, 5];
    let convoy = [
        &[2u8][..],
        &12u16.to_le_bytes(),
        &4u32.to_le_bytes(),
        b"lead",
    ]
    .concat();
    let cases = [
        ("", 0, None, 0, &car[..], fold::Class::Car),
        (
            "Northgate",
            140,
            Some(2_500),
            90,
            &truck[..],
            fold::Class::Truck { axles: 5 },
        ),
        (
            "sixteen bytes ok",
            u32::MAX,
            Some(u64::MAX),
            u64::MAX,
            &convoy[..],
            fold::Class::Convoy(12, "lead"),
        ),
    ];
    for (town, km, toll, fee, class, decoded) in cases {
        // The fee comes after the enum in the weighbridge's arguments, so
        // a right answer is a fee that landed after the caller's bytes.
        let expected = fold::admit(town, km, toll, decoded, fee);
        h.answered(town, &admit(km, toll, fee, town, class), expected);
    }

    // The call sends the caller's bytes as they are, and Anchor is the
    // judge of them. A variant the weighbridge does not have is its
    // refusal, and so is a truck with no axles byte, which leaves the fee
    // to be read in its place and the data short by one.
    for class in [&[9u8][..], &[1]] {
        let result = h.run(&admit(1, None, 1, "x", class), BRIDGE);
        assert_eq!(
            result.raw_result,
            Err(InstructionError::Custom(DID_NOT_DESERIALIZE)),
            "{class:?}"
        );
    }
}

#[test]
#[ignore = "requires the compiled anchor-idl fixtures"]
fn optional_values_of_fixed_size_reach_it() {
    let h = Harness::with_bridge();
    let keeper = [0x3e; 32];
    // `Window { from: i64, hours: u16 }`, as the bytes of its fields.
    let (from, hours) = (-86_400i64, 36u16);
    let window = [&from.to_le_bytes()[..], &hours.to_le_bytes()].concat();
    for bits in 0..8u8 {
        let fee = (bits & 1 != 0).then_some(u64::MAX - 1);
        let key = (bits & 2 != 0).then_some(&keeper);
        let open_window = bits & 4 != 0;
        let data = [
            &[8u8][..],
            &optional(fee.map(u64::to_le_bytes).as_ref().map(|b| &b[..]), 8),
            &optional(key.map(|key| &key[..]), 32),
            &optional(open_window.then_some(&window[..]), 10),
            &[u8::from(bits % 3 == 0)],
        ]
        .concat();
        let expected = fold::adjust(
            fee,
            key,
            open_window.then_some((from, hours)),
            bits % 3 == 0,
        );
        let cost = h.answered("adjust", &data, expected);
        if bits == 0 || bits == 7 {
            println!("adjust, {bits:03b} present, through a generated call: {cost} CU");
        }
    }
}
