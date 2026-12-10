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
        Self::with_bridge_elf("HOPPER_ANCHOR_IDL_WEIGHBRIDGE_SBF")
    }

    fn with_bridge_elf(var: &str) -> Self {
        let mut harness = Self::new();
        harness
            .svm
            .add_program_with_loader_and_elf(&BRIDGE, &LOADER_V3, &elf(var));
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

// ---------------------------------------------------------------------
// Accounts. The weighbridge writes them, so the bytes in an account are
// the ones Anchor put there, and the caller reads them where they lie.

/// The discriminator the weighbridge's IDL gives the instruction `name`.
fn bridge_instruction(name: &str) -> Vec<u8> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../anchor-idl/caller/idl/weighbridge.json"
    );
    let idl: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let instruction = idl["instructions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|instruction| instruction["name"] == name)
        .unwrap_or_else(|| panic!("the IDL has no `{name}`"));
    serde_json::from_value(instruction["discriminator"].clone()).unwrap()
}

/// Borsh, written out: a four-byte count before a string or a vector, and
/// one byte before an optional value.
fn borsh_bytes(bytes: &[u8]) -> Vec<u8> {
    [&(bytes.len() as u32).to_le_bytes()[..], bytes].concat()
}

fn borsh_option(value: Option<Vec<u8>>) -> Vec<u8> {
    match value {
        Some(bytes) => [&[1u8][..], &bytes].concat(),
        None => vec![0],
    }
}

#[derive(Clone)]
struct StopCase {
    town: &'static str,
    km: u32,
    toll: Option<u64>,
}

impl StopCase {
    fn borsh(&self) -> Vec<u8> {
        [
            borsh_bytes(self.town.as_bytes()),
            self.km.to_le_bytes().to_vec(),
            borsh_option(self.toll.map(|toll| toll.to_le_bytes().to_vec())),
        ]
        .concat()
    }

    fn folded(&self) -> fold::Stop<'_> {
        fold::Stop {
            town: self.town.as_bytes(),
            km: self.km,
            toll: self.toll,
        }
    }
}

/// A ledger: what `record` is sent, and what every reader should find.
struct LedgerCase {
    name: &'static str,
    keeper: [u8; 32],
    opened_at: i64,
    crossings: u64,
    fee: u32,
    open: bool,
    grade: u8,
    window: (i64, u16),
    limits: [u32; 4],
    plate: &'static str,
    last: (u64, bool),
    seals: Vec<(u64, bool)>,
    cargo: Vec<u8>,
    closed_at: Option<i64>,
    note: Option<&'static str>,
    stop: StopCase,
    /// The class as Borsh writes it, and as the fold takes it.
    class: (Vec<u8>, fn() -> fold::Class<'static>),
    stops: Vec<StopCase>,
    inspector: [u8; 32],
    total: u64,
}

impl LedgerCase {
    /// The account's fields as Borsh writes them: the argument of `record`,
    /// and the account's data after its discriminator.
    fn borsh(&self) -> Vec<u8> {
        let seal =
            |(id, intact): (u64, bool)| [&id.to_le_bytes()[..], &[u8::from(intact)]].concat();
        let mut out = self.keeper.to_vec();
        out.extend_from_slice(&self.opened_at.to_le_bytes());
        out.extend_from_slice(&self.crossings.to_le_bytes());
        out.extend_from_slice(&self.fee.to_le_bytes());
        out.push(u8::from(self.open));
        out.push(self.grade);
        out.extend_from_slice(&self.window.0.to_le_bytes());
        out.extend_from_slice(&self.window.1.to_le_bytes());
        for limit in self.limits {
            out.extend_from_slice(&limit.to_le_bytes());
        }
        // The fixed part ends here: 80 bytes, 88 with the discriminator.
        assert_eq!(out.len(), 80);
        out.extend(borsh_bytes(self.plate.as_bytes()));
        out.extend(seal(self.last));
        out.extend_from_slice(&(self.seals.len() as u32).to_le_bytes());
        for entry in &self.seals {
            out.extend(seal(*entry));
        }
        out.extend(borsh_bytes(&self.cargo));
        out.extend(borsh_option(
            self.closed_at.map(|at| at.to_le_bytes().to_vec()),
        ));
        out.extend(borsh_option(
            self.note.map(|note| borsh_bytes(note.as_bytes())),
        ));
        out.extend(self.stop.borsh());
        out.extend_from_slice(&self.class.0);
        out.extend_from_slice(&(self.stops.len() as u32).to_le_bytes());
        for stop in &self.stops {
            out.extend(stop.borsh());
        }
        out.extend_from_slice(&self.inspector);
        out.extend_from_slice(&self.total.to_le_bytes());
        out
    }

    fn peeked(&self) -> u64 {
        fold::peek(self.crossings, self.fee, self.window.1, self.limits[3])
    }

    fn audited(&self) -> u64 {
        fold::audit(fold::Ledger {
            keeper: &self.keeper,
            opened_at: self.opened_at,
            crossings: self.crossings,
            fee: self.fee,
            open: self.open,
            grade: self.grade,
            window: self.window,
            limits: self.limits,
            plate: self.plate,
            last: self.last,
            seals: self.seals.iter().copied(),
            cargo: &self.cargo,
            closed_at: self.closed_at,
            note: self.note,
            stop: self.stop.folded(),
            class: (self.class.1)(),
            stops: self.stops.iter().map(StopCase::folded),
            inspector: &self.inspector,
            total: self.total,
        })
    }
}

fn ledgers() -> Vec<LedgerCase> {
    vec![
        // Nothing past the fixed part but counts and tags.
        LedgerCase {
            name: "empty",
            keeper: [0x11; 32],
            opened_at: 0,
            crossings: 0,
            fee: 0,
            open: false,
            grade: 0,
            window: (0, 0),
            limits: [0; 4],
            plate: "",
            last: (0, false),
            seals: vec![],
            cargo: vec![],
            closed_at: None,
            note: None,
            stop: StopCase {
                town: "",
                km: 0,
                toll: None,
            },
            class: (vec![0], || fold::Class::Car),
            stops: vec![],
            inspector: [0x22; 32],
            total: 0,
        },
        // What a ledger in use looks like.
        LedgerCase {
            name: "in use",
            keeper: [0x31; 32],
            opened_at: 1_780_000_000,
            crossings: 4_112,
            fee: 1_250,
            open: true,
            grade: 2,
            window: (-3_600, 18),
            limits: [7_500, 18_000, 26_000, 44_000],
            plate: "KX-4471",
            last: (90_017, true),
            seals: vec![(90_015, true), (90_016, false), (90_017, true)],
            cargo: (0u8..20).collect(),
            closed_at: Some(1_780_086_400),
            note: Some("reweighed"),
            stop: StopCase {
                town: "Port Alma",
                km: 212,
                toll: Some(4_800),
            },
            class: (vec![1, 5], || fold::Class::Truck { axles: 5 }),
            stops: vec![
                StopCase {
                    town: "Hollin",
                    km: 40,
                    toll: None,
                },
                StopCase {
                    town: "Cray Bridge",
                    km: 97,
                    toll: Some(1_100),
                },
            ],
            inspector: [0x32; 32],
            total: 5_140_000,
        },
        // Longer text and more of everything, with the other enum variant.
        LedgerCase {
            name: "full",
            keeper: [0x41; 32],
            opened_at: i64::MIN,
            crossings: u64::MAX,
            fee: u32::MAX,
            open: true,
            grade: 1,
            window: (i64::MAX, u16::MAX),
            limits: [u32::MAX, 1, 2, 3],
            plate: "ZZ-0000-TRAILER-09",
            last: (u64::MAX, false),
            seals: (0..8).map(|n| (n * 31, n % 2 == 0)).collect(),
            cargo: vec![0xc4; 96],
            closed_at: Some(-1),
            note: Some("held at the north gate for a second inspection"),
            stop: StopCase {
                town: "Saint-Aubin-du-Cormier",
                km: u32::MAX,
                toll: Some(u64::MAX),
            },
            class: (
                [&[2u8][..], &12u16.to_le_bytes(), &borsh_bytes(b"lead")].concat(),
                || fold::Class::Convoy(12, "lead"),
            ),
            stops: (0..5)
                .map(|n| StopCase {
                    town: ["Aln", "Burrow", "", "Dunmere Cross", "Eastwick"][n],
                    km: n as u32 * 53,
                    toll: (n % 2 == 1).then_some(n as u64 * 900),
                })
                .collect(),
            inspector: [0x42; 32],
            total: u64::MAX - 7,
        },
    ]
}

/// The accounts the weighbridge keeps are at these addresses in the tests.
const LEDGER: Pubkey = Pubkey::new_from_array([0x51; 32]);
const SCALE: Pubkey = Pubkey::new_from_array([0x52; 32]);
const DIAL: Pubkey = Pubkey::new_from_array([0x53; 32]);

impl Harness {
    /// An account the weighbridge owns, all zeroes, with enough lamports
    /// to be exempt from rent at any size these tests use.
    fn blank(len: usize) -> Account {
        Account {
            lamports: 1_000_000_000,
            data: vec![0; len],
            owner: BRIDGE,
            ..Account::default()
        }
    }

    /// Run one of the weighbridge's own instructions over one account.
    fn bridge(
        &self,
        name: &str,
        arguments: &[u8],
        key: Pubkey,
        account: &Account,
    ) -> InstructionResult {
        let data = [&bridge_instruction(name)[..], arguments].concat();
        self.svm.process_instruction(
            &Instruction::new_with_bytes(BRIDGE, &data, vec![AccountMeta::new(key, false)]),
            &[(key, account.clone())],
        )
    }

    /// Have the weighbridge write an account, and hand back what it wrote.
    fn written(&self, name: &str, arguments: &[u8], key: Pubkey, len: usize) -> Account {
        let result = self.bridge(name, arguments, key, &Self::blank(len));
        assert_eq!(result.raw_result, Ok(()), "{name}");
        result
            .resulting_accounts
            .into_iter()
            .find(|(address, _)| *address == key)
            .unwrap()
            .1
    }

    /// Run one of the caller's reading instructions over one account.
    fn read(&self, tag: u8, key: Pubkey, account: &Account) -> InstructionResult {
        self.svm.process_instruction(
            &Instruction::new_with_bytes(
                self.caller,
                &[tag],
                vec![AccountMeta::new_readonly(key, false)],
            ),
            &[(key, account.clone())],
        )
    }

    /// The caller's answer and the weighbridge's own to the same question
    /// about the same account, each checked against `expected`. Returns
    /// what each instruction cost.
    fn both(
        &self,
        tag: u8,
        name: &str,
        key: Pubkey,
        account: &Account,
        expected: u64,
    ) -> (u64, u64) {
        let ours = self.read(tag, key, account);
        assert_eq!(ours.raw_result, Ok(()), "the caller's {name}");
        assert_eq!(
            ours.return_data,
            expected.to_le_bytes(),
            "the caller's {name}"
        );
        let theirs = self.bridge(name, &[], key, account);
        assert_eq!(theirs.raw_result, Ok(()), "the weighbridge's {name}");
        assert_eq!(
            theirs.return_data,
            expected.to_le_bytes(),
            "the weighbridge's {name}"
        );
        (ours.compute_units_consumed, theirs.compute_units_consumed)
    }
}

#[test]
#[ignore = "requires the compiled anchor-idl fixtures"]
fn an_account_anchor_wrote_is_read_where_it_lies() {
    let h = Harness::with_bridge();
    let discriminator: Vec<u8> = vec![43, 41, 21, 213, 180, 176, 95, 32];
    for case in ledgers() {
        let body = case.borsh();
        // Room to spare after the fields, as an account sized for growth has.
        let account = h.written("record", &body, LEDGER, 8 + body.len() + 64);
        // Anchor decoded the argument and encoded it again into the account.
        // What it stored is the discriminator and the bytes written out above.
        assert_eq!(account.data[..8], discriminator[..], "{}", case.name);
        assert_eq!(account.data[8..8 + body.len()], body[..], "{}", case.name);

        let (peek, anchor_peek) = h.both(9, "peek", LEDGER, &account, case.peeked());
        let by_hand = h.read(10, LEDGER, &account);
        assert_eq!(by_hand.raw_result, Ok(()));
        assert_eq!(by_hand.return_data, case.peeked().to_le_bytes());
        let (total, anchor_total) = h.both(11, "total", LEDGER, &account, fold::total(case.total));
        let (audit, anchor_audit) = h.both(12, "audit", LEDGER, &account, case.audited());
        let by_field = h.read(13, LEDGER, &account);
        assert_eq!(by_field.raw_result, Ok(()), "{}", case.name);
        assert_eq!(by_field.return_data, case.audited().to_le_bytes());

        println!(
            "ledger {} ({} bytes): peek {peek} CU, by hand {} CU, Anchor {anchor_peek} CU",
            case.name,
            8 + body.len(),
            by_hand.compute_units_consumed,
        );
        println!(
            "ledger {}: total {total} CU, Anchor {anchor_total} CU",
            case.name
        );
        println!(
            "ledger {}: audit {audit} CU, field by field {} CU, Anchor {anchor_audit} CU",
            case.name, by_field.compute_units_consumed,
        );
    }
}

#[test]
#[ignore = "requires the compiled anchor-idl fixtures"]
fn an_account_is_refused_unless_it_is_the_weighbridges_and_of_that_type() {
    let h = Harness::with_bridge();
    let case = &ledgers()[1];
    let body = case.borsh();
    let account = h.written("record", &body, LEDGER, 8 + body.len());
    assert_eq!(h.read(9, LEDGER, &account).raw_result, Ok(()));

    // The same bytes in an account some other program owns.
    let mut stranger = account.clone();
    stranger.owner = Pubkey::new_from_array([0x77; 32]);
    for tag in [9u8, 11, 12, 13] {
        assert_eq!(
            h.read(tag, LEDGER, &stranger).raw_result,
            Err(InstructionError::IncorrectProgramId),
            "{tag}"
        );
    }

    // An account the weighbridge owns, of another type: a scale where a
    // ledger is asked for.
    let scale = h.written("tare", &tare_arguments(), SCALE, 88);
    assert_eq!(
        h.read(9, SCALE, &scale).raw_result,
        Err(InstructionError::InvalidAccountData)
    );
    assert_eq!(
        h.read(14, LEDGER, &account).raw_result,
        Err(InstructionError::InvalidAccountData)
    );

    // An account it owns that has never been written: no discriminator.
    assert_eq!(
        h.read(9, LEDGER, &Harness::blank(200)).raw_result,
        Err(InstructionError::InvalidAccountData)
    );

    // Too short to hold the fixed part.
    let mut short = account.clone();
    short.data.truncate(87);
    assert_eq!(
        h.read(9, LEDGER, &short).raw_result,
        Err(InstructionError::AccountDataTooSmall)
    );

    // Long enough for the fixed part, cut off inside the fields after it.
    // The fixed fields are read. The walk to a later field runs out.
    let mut cut = account.clone();
    cut.data.truncate(8 + body.len() - 4);
    let peeked = h.read(9, LEDGER, &cut);
    assert_eq!(peeked.raw_result, Ok(()));
    assert_eq!(peeked.return_data, case.peeked().to_le_bytes());
    for tag in [11u8, 12, 13] {
        assert_eq!(
            h.read(tag, LEDGER, &cut).raw_result,
            Err(InstructionError::AccountDataTooSmall),
            "{tag}"
        );
    }
}

fn tare_arguments() -> Vec<u8> {
    [
        &[0x61u8; 32][..],
        &(u128::MAX / 3).to_le_bytes(),
        &88_000u64.to_le_bytes(),
        &301_774_112u64.to_le_bytes(),
        &[9, 8, 7, 6, 5, 4, 3, 2, 1, 0, 1, 2, 3, 4, 5, 6],
    ]
    .concat()
}

#[test]
#[ignore = "requires the compiled anchor-idl fixtures"]
fn zero_copy_accounts_are_read_as_the_program_lays_them_out() {
    let h = Harness::with_bridge();

    // `Scale`: `zero_copy`, eighty bytes with no gaps.
    let scale = h.written("tare", &tare_arguments(), SCALE, 88);
    let expected = fold::tally(
        &[0x61; 32],
        u128::MAX / 3,
        88_000,
        301_774_112,
        &[9, 8, 7, 6, 5, 4, 3, 2, 1, 0, 1, 2, 3, 4, 5, 6],
    );
    let (ours, theirs) = h.both(14, "tally", SCALE, &scale, expected);
    println!("scale, zero-copy: tally {ours} CU, Anchor {theirs} CU");

    // `Dial`: `zero_copy(unsafe)` and `repr(C)`. A `u8`, then a `u64` at
    // offset 8, a `bool` at 16, a `u128` at 24, two notches of eight bytes
    // from 40, and a `u16` at 56: 64 bytes with the padding at the end.
    let (kind, level, armed, peak, ticks) =
        (7u8, 0x1122_3344_5566_7788u64, true, 1u128 << 100, 515u16);
    let notches = [(1_000u32, false), (2_000u32, true)];
    let arguments = [
        &[kind][..],
        &level.to_le_bytes(),
        &[u8::from(armed)],
        &peak.to_le_bytes(),
        &notches[0].0.to_le_bytes(),
        &[u8::from(notches[0].1)],
        &notches[1].0.to_le_bytes(),
        &[u8::from(notches[1].1)],
        &ticks.to_le_bytes(),
    ]
    .concat();
    // The weighbridge takes an account of 72 bytes and refuses one of 71,
    // so the struct is the 64 bytes worked out above.
    assert!(h
        .bridge("calibrate", &arguments, DIAL, &Harness::blank(71))
        .raw_result
        .is_err());
    let dial = h.written("calibrate", &arguments, DIAL, 72);
    assert_eq!(dial.data[8], kind);
    assert_eq!(dial.data[16..24], level.to_le_bytes());
    assert_eq!(dial.data[24], 1);
    assert_eq!(dial.data[32..48], peak.to_le_bytes());
    assert_eq!(dial.data[48..52], 1_000u32.to_le_bytes());
    assert_eq!(dial.data[64..66], ticks.to_le_bytes());

    let expected = fold::gauge(kind, level, armed, peak, notches, ticks);
    let (ours, theirs) = h.both(15, "gauge", DIAL, &dial, expected);
    println!("dial, zero-copy with padding: gauge {ours} CU, Anchor {theirs} CU");

    // One byte short of the struct is refused by both.
    let mut short = dial.clone();
    short.data.truncate(71);
    assert_eq!(
        h.read(15, DIAL, &short).raw_result,
        Err(InstructionError::AccountDataTooSmall)
    );
    assert!(h.bridge("gauge", &[], DIAL, &short).raw_result.is_err());
}

#[test]
#[ignore = "requires both weighbridge ELFs"]
fn both_writers_produce_accounts_that_both_programs_can_read() {
    let anchor = Harness::with_bridge();
    let hopper = Harness::with_bridge_elf("HOPPER_ANCHOR_IDL_REPLACEMENT_SBF");
    let calibrate = [
        &[7u8][..],
        &88u64.to_le_bytes(),
        &[1],
        &u128::MAX.to_le_bytes(),
        &23u32.to_le_bytes(),
        &[0],
        &45u32.to_le_bytes(),
        &[1],
        &67u16.to_le_bytes(),
    ]
    .concat();
    let cases = ledgers()
        .into_iter()
        .map(|l| ("record", l.borsh(), LEDGER, &["peek", "total", "audit"][..]))
        .chain(std::iter::once((
            "calibrate",
            calibrate,
            DIAL,
            &["gauge"][..],
        )));
    for (writer, input, key, readers) in cases {
        let mut blank = Harness::blank(8 + input.len().max(64) + 29);
        let last = blank.data.len() - 1;
        blank.data[last] = 0xc1;
        let write = |h: &Harness| {
            let result = h.bridge(writer, &input, key, &blank);
            assert_eq!(result.raw_result, Ok(()), "{writer}");
            let account = result
                .resulting_accounts
                .into_iter()
                .find(|(address, _)| *address == key)
                .unwrap()
                .1;
            (account, result.compute_units_consumed)
        };
        let (original, anchor_units) = write(&anchor);
        let (replacement, hopper_units) = write(&hopper);
        assert_eq!(original, replacement, "{writer}");
        println!(
            "{writer} of {} bytes: Anchor {anchor_units} CU, Hopper {hopper_units} CU",
            input.len()
        );
        assert_eq!(original.data[last], 0xc1);
        for vm in [&anchor, &hopper] {
            assert_eq!(
                vm.bridge(writer, &input, key, &original).raw_result,
                Err(InstructionError::Custom(2013))
            );
        }
        // Every prefix of the arguments, and every byte of them set to a
        // value Borsh never writes for a flag or a tag, gets the same answer
        // from both programs: the same error, or the same account.
        let outcome = |h: &Harness, bytes: &[u8]| {
            let result = h.bridge(writer, bytes, key, &blank);
            let written = result
                .resulting_accounts
                .into_iter()
                .find(|(address, _)| *address == key)
                .unwrap()
                .1;
            (result.raw_result, written)
        };
        let mut refused = 0;
        let mut accepted = 0;
        let mut aborted = 0;
        let mut same = |bytes: &[u8], what: &str| {
            let expected = outcome(&anchor, bytes);
            let actual = outcome(&hopper, bytes);
            if expected.0 == Err(InstructionError::ProgramFailedToComplete) {
                // A count the original cannot hold: it allocates for it and
                // runs out of memory. The port reads in place, so it gets
                // as far as seeing the bytes are not there and refuses the
                // arguments.
                assert_eq!(
                    actual,
                    (Err(InstructionError::Custom(102)), blank.clone()),
                    "{writer}: {what}"
                );
                aborted += 1;
                return;
            }
            assert_eq!(actual, expected, "{writer}: {what}");
            match expected.0 {
                Ok(()) => accepted += 1,
                Err(error) => {
                    assert_eq!(error, InstructionError::Custom(102), "{writer}: {what}");
                    assert_eq!(expected.1, blank, "{writer}: {what}");
                    refused += 1;
                }
            }
        };
        for end in 0..input.len() {
            same(&input[..end], &format!("the first {end} bytes"));
        }
        for at in 0..input.len() {
            for value in [2, 0x80, 0xff] {
                if input[at] == value {
                    continue;
                }
                let mut changed = input.clone();
                changed[at] = value;
                same(&changed, &format!("byte {at} set to {value}"));
            }
        }
        println!(
            "{writer} of {} bytes, changed: {refused} refused alike, {accepted} accepted \
             alike, {aborted} refused where the original ran out of memory",
            input.len()
        );
        assert!(refused >= input.len());
        assert!(accepted > 0);
        for reader in readers {
            let expected = anchor.bridge(reader, &[], key, &replacement);
            let actual = hopper.bridge(reader, &[], key, &original);
            assert_eq!(actual.raw_result, Ok(()), "{reader}");
            assert_eq!(expected.raw_result, Ok(()), "{reader}");
            assert_eq!(expected.return_data, actual.return_data, "{reader}");
            println!(
                "{reader} after {writer} of {} bytes: Anchor {} CU, Hopper {} CU",
                input.len(),
                expected.compute_units_consumed,
                actual.compute_units_consumed
            );
            let mut foreign = original.clone();
            foreign.owner = Pubkey::new_unique();
            for vm in [&anchor, &hopper] {
                assert_eq!(
                    vm.bridge(reader, &[], key, &foreign).raw_result,
                    Err(InstructionError::Custom(3007))
                );
            }
        }
    }
}
