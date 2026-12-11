#![cfg(feature = "proc-macros")]

//! `declare_program!` over an Anchor IDL: the interface of a program
//! written with Anchor, read from the file Anchor publishes for it.

use hopper::address::Address;
use hopper::cpi::Encoded;
use hopper::prelude::{AccountView, ProgramError, WireI64, WireU32};

// The IDL Anchor 0.30 and later write: a discriminator on each instruction,
// `writable` and `signer` flags, nested account groups, defined types.
hopper::declare_program!(
    lanes,
    "tests/fixtures/anchor_idl_lanes.json",
    decode { post_rates, quote }
);

// The IDL before that: `isMut` and `isSigner`, camelCase names, and no
// discriminators, which are derived from the instruction name.
hopper::declare_program!(
    old_desk,
    "tests/fixtures/anchor_idl_legacy.json",
    decode { initialize }
);

#[test]
fn incoming_and_outgoing_calls_share_the_idl_and_borrow_the_original_bytes() {
    let mut buffer = [0; 96];
    let rates = [WireU32::new(513), WireU32::new(u32::MAX)];
    let call = lanes::cpi::PostRates {
        lane_id: 17,
        rates: &rates,
        memo: Some("été"),
        valid_until: None,
        codes: &[7, 9],
        flags: Some(&[1, 0]),
    };
    let wire = call.encode(&mut buffer).unwrap();
    let body = &wire[lanes::POST_RATES_DISCRIMINATOR.len()..];
    let args = lanes::inputs::PostRates::parse(body).unwrap();
    assert_eq!(args.lane_id, 17);
    assert_eq!(args.rates[1].get(), u32::MAX);
    assert_eq!(args.rates.as_ptr().cast::<u8>(), body[12..].as_ptr());
    assert_eq!(args.memo, Some("été"));
    assert_eq!(args.codes, &[7, 9]);
    assert_eq!(args.valid_until, None);
    assert!(args.flags.unwrap()[0].get());
    let mut invalid = body.to_vec();
    *invalid.last_mut().unwrap() = 2;
    assert!(matches!(
        lanes::inputs::PostRates::parse(&invalid),
        Err(ProgramError::InvalidAccountData)
    ));
    for end in 0..body.len() {
        assert!(lanes::inputs::PostRates::parse(&body[..end]).is_err());
    }
    let old = [3; 40];
    let legacy = old_desk::inputs::Initialize::parse(&old).unwrap();
    assert_eq!(legacy.opening_float, u64::from_le_bytes([3; 8]));
    assert_eq!(legacy.keeper.as_array().as_ptr(), old[8..].as_ptr());
}

#[test]
fn borrowed_structs_validate_nested_enum_and_boolean_fields() {
    // amount followed by QuoteParams { side, limit: Limit(u64, bool) }.
    let mut body = [0u8; 18];
    body[8] = 1;
    body[17] = 1;
    let quote = lanes::inputs::Quote::parse(&body).unwrap();
    assert_eq!(quote.params.side, 1);
    assert!(quote.params.limit.1.get());
    for offset in [8, 17] {
        let mut invalid = body;
        invalid[offset] = 2;
        assert!(matches!(
            lanes::inputs::Quote::parse(&invalid),
            Err(ProgramError::InvalidAccountData)
        ));
    }
}

#[test]
fn an_anchor_idl_names_the_program_and_its_address() {
    assert_eq!(lanes::PROGRAM_NAME, "lane_desk");
    assert_eq!(
        lanes::PROGRAM_ID_STR,
        "LaneDesk11111111111111111111111111111111111"
    );
    // The address decodes, so calls have `invoke` and the program is a type.
    assert_eq!(<lanes::Id as hopper::__runtime::ProgramId>::ID, lanes::ID);
    // An IDL that names no address leaves it to the caller.
    assert_eq!(old_desk::PROGRAM_NAME, "old_desk");
    assert_eq!(old_desk::PROGRAM_ID_STR, "");
}

#[test]
fn fixed_arguments_are_written_little_endian_after_the_discriminator() {
    assert_eq!(
        lanes::OPEN_LANE_DISCRIMINATOR,
        [44, 9, 201, 77, 130, 18, 5, 250]
    );
    assert_eq!(lanes::role::open_lane::payer, 0);
    assert_eq!(lanes::role::open_lane::lane, 1);
    assert_eq!(lanes::role::open_lane::system_program, 2);

    let program = Address::new([9u8; 32]);
    let accounts = lanes::OpenLaneAccounts {
        payer: Address::new([1u8; 32]),
        lane: Address::new([2u8; 32]),
        system_program: Address::new([0u8; 32]),
    };
    let built = lanes::open_lane(
        &program,
        &accounts,
        lanes::OpenLaneArgs {
            lane_id: 0x0102_0304_0506_0708,
            fee_bps: 250,
            operator: Address::new([7u8; 32]),
        },
    );
    // Eight bytes of discriminator, then Borsh: integers little-endian, a
    // key as its 32 bytes.
    assert_eq!(built.data.len(), 8 + 8 + 2 + 32);
    assert_eq!(built.data[..8], lanes::OPEN_LANE_DISCRIMINATOR);
    assert_eq!(built.data[8..16], 0x0102_0304_0506_0708u64.to_le_bytes());
    assert_eq!(built.data[16..18], 250u16.to_le_bytes());
    assert_eq!(built.data[18..50], [7u8; 32]);

    assert!(built.accounts[0].is_writable && built.accounts[0].is_signer);
    assert!(built.accounts[1].is_writable && !built.accounts[1].is_signer);
    assert!(!built.accounts[2].is_writable && !built.accounts[2].is_signer);
    assert_eq!(
        lanes::OPEN_LANE_ACCOUNT_SPECS[2].expected_address,
        "11111111111111111111111111111111"
    );
}

#[test]
fn a_struct_argument_is_one_argument_for_each_field() {
    // A group of accounts is passed in place, each named after its group.
    assert_eq!(lanes::role::quote::lane, 0);
    assert_eq!(lanes::role::quote::oracle_feed, 1);
    assert_eq!(lanes::role::quote::oracle_authority, 2);
    assert!(lanes::QUOTE_ACCOUNT_SPECS[2].optional);
    assert!(lanes::QUOTE_ACCOUNT_SPECS[2].signer);

    let program = Address::new([9u8; 32]);
    let accounts = lanes::QuoteAccounts {
        lane: Address::new([1u8; 32]),
        oracle_feed: Address::new([2u8; 32]),
        oracle_authority: Address::new([3u8; 32]),
    };
    let built = lanes::quote(
        &program,
        &accounts,
        lanes::QuoteArgs {
            amount: 5_000,
            // `QuoteParams { side: Side, limit: Limit(u64, bool) }`: an enum
            // without values is its variant index, a tuple struct's fields
            // are numbered.
            params_side: 1,
            params_limit_0: 9_999,
            params_limit_1: true,
        },
    );
    assert_eq!(built.data.len(), 8 + 8 + 1 + 8 + 1);
    assert_eq!(built.data[..8], lanes::QUOTE_DISCRIMINATOR);
    assert_eq!(built.data[8..16], 5_000u64.to_le_bytes());
    assert_eq!(built.data[16], 1);
    assert_eq!(built.data[17..25], 9_999u64.to_le_bytes());
    assert_eq!(built.data[25], 1);
    assert_eq!(lanes::QUOTE_SPEC.args_size, 18);
}

/// The calls are typed. Nothing here runs: a host test has no program to
/// call, and the compiled suites cover the call itself.
#[allow(dead_code)]
fn the_calls_take_accounts_and_arguments<'a>(
    lane: &'a AccountView<'a>,
    feed: &'a AccountView<'a>,
    authority: &'a AccountView<'a>,
    operator: &'a AccountView<'a>,
    elsewhere: &Address,
) -> Result<u64, ProgramError> {
    // Fixed arguments: the call writes them, and reads the `u64` the IDL
    // says the instruction returns.
    let quoted: u64 = lanes::cpi::Quote {
        lane,
        oracle_feed: feed,
        oracle_authority: authority,
        amount: 5_000,
        params_side: 0,
        params_limit_0: 9_999,
        params_limit_1: false,
    }
    .invoke()?;

    // A string is a `&str`. Borsh sets no bound on one, so the call
    // writes the data into a buffer of the caller's: the discriminator,
    // the four-byte count, the text.
    let mut scratch = [0u8; lanes::SET_LABEL_DATA_LEN + 16];
    let label = lanes::cpi::SetLabel {
        lane,
        operator,
        label: "north",
    };
    label.invoke_in(&mut scratch)?;
    label.invoke_signed_in(&mut scratch, &[])?;
    label.invoke_on_in(elsewhere, &mut scratch, &[])?;

    // Options of fixed-size values have a longest length, so the call
    // keeps the buffer itself.
    let tune = lanes::cpi::Tune {
        fee_bps: Some(25),
        operator: None,
        window: None,
        paused: false,
    };
    tune.invoke()?;
    tune.invoke_signed(&[])?;
    tune.invoke_on(elsewhere, &[])?;
    Ok(quoted)
}

#[test]
fn an_instruction_with_a_string_has_a_discriminator_and_no_fixed_builder() {
    assert_eq!(
        lanes::SET_LABEL_DISCRIMINATOR,
        [200, 14, 3, 88, 41, 167, 250, 12]
    );
    assert_eq!(lanes::role::set_label::lane, 0);
    assert_eq!(lanes::role::set_label::operator, 1);
    assert_eq!(lanes::SET_LABEL_SPEC.account_count, 2);
    // The count. The text comes on top of it.
    assert_eq!(lanes::SET_LABEL_SPEC.args_size, 4);
    assert_eq!(lanes::SET_LABEL_DATA_LEN, 8 + 4);
}

/// What Borsh writes for a `u32` count.
fn count(n: u32) -> [u8; 4] {
    n.to_le_bytes()
}

#[test]
fn strings_vectors_and_options_are_written_as_borsh_writes_them() {
    let rates = [WireU32::new(250), WireU32::new(40)];
    let call = lanes::cpi::PostRates {
        lane_id: 7,
        rates: &rates,
        memo: Some("late"),
        valid_until: Some(-2),
        codes: &[9, 8, 7],
        flags: Some(&[1, 0]),
    };
    let mut expected = lanes::POST_RATES_DISCRIMINATOR.to_vec();
    expected.extend_from_slice(&7u64.to_le_bytes());
    // Vec<u32>: a four-byte count, then each value.
    expected.extend_from_slice(&count(2));
    expected.extend_from_slice(&250u32.to_le_bytes());
    expected.extend_from_slice(&40u32.to_le_bytes());
    // Option<String>: the tag, then the string with its own count.
    expected.push(1);
    expected.extend_from_slice(&count(4));
    expected.extend_from_slice(b"late");
    // Option<i64>.
    expected.push(1);
    expected.extend_from_slice(&(-2i64).to_le_bytes());
    // Vec<u8>.
    expected.extend_from_slice(&count(3));
    expected.extend_from_slice(&[9, 8, 7]);
    // Option<Vec<bool>>: a `bool` is one byte.
    expected.push(1);
    expected.extend_from_slice(&count(2));
    expected.extend_from_slice(&[1, 0]);
    let mut scratch = [0xff_u8; 96];
    assert_eq!(call.encode(&mut scratch).unwrap(), expected);

    // The elements are the caller's type of the right size: a wire integer
    // above, its bytes here.
    let bytes = lanes::cpi::PostRates {
        lane_id: 7,
        rates: &[250u32.to_le_bytes(), 40u32.to_le_bytes()],
        memo: Some("late"),
        valid_until: Some(-2),
        codes: &[9, 8, 7],
        flags: Some(&[1, 0]),
    };
    let mut scratch = [0xff_u8; 96];
    assert_eq!(bytes.encode(&mut scratch).unwrap(), expected);

    // Nothing in any of them. An absent value is its tag and no more: a
    // Borsh option does not keep the value's room.
    let empty = lanes::cpi::PostRates {
        lane_id: 0,
        rates: &[[0u8; 4]; 0],
        memo: None,
        valid_until: None,
        codes: &[],
        flags: None,
    };
    let mut expected = lanes::POST_RATES_DISCRIMINATOR.to_vec();
    expected.extend_from_slice(&[0; 8]);
    expected.extend_from_slice(&count(0));
    expected.push(0);
    expected.push(0);
    expected.extend_from_slice(&count(0));
    expected.push(0);
    let mut scratch = [0xff_u8; 96];
    assert_eq!(empty.encode(&mut scratch).unwrap(), expected);

    // The constant is what the data takes before the text and the
    // elements: the discriminator, the `u64`, a count, a tag and a count,
    // a tag and an `i64`, a count, a tag and a count.
    assert_eq!(lanes::POST_RATES_DATA_LEN, 8 + 8 + 4 + 5 + 9 + 4 + 5);
    // With every option there, the constant plus the bytes sent is the
    // data exactly: two rates, the memo, three codes and two flags.
    const SENT: usize = 2 * 4 + 4 + 3 + 2;
    let mut exact = [0u8; lanes::POST_RATES_DATA_LEN + SENT];
    assert_eq!(call.encode(&mut exact).unwrap().len(), exact.len());
    // A buffer one byte short is refused.
    let mut short = [0u8; lanes::POST_RATES_DATA_LEN + SENT - 1];
    assert_eq!(
        call.encode(&mut short),
        Err(ProgramError::InvalidInstructionData)
    );
}

/// One reading as the desk declares it: `{ at: i64, count: u32 }`. Borsh
/// writes the fields in order with nothing between them, which is what a
/// `#[hopper::pod]` struct of wire integers is in memory.
#[hopper::pod]
#[derive(Clone, Copy)]
#[repr(C)]
struct Reading {
    at: WireI64,
    count: WireU32,
}

#[test]
fn a_struct_is_its_fields_and_an_enum_with_values_is_the_callers_bytes() {
    let readings = [
        Reading {
            at: WireI64::new(1_700_000_000),
            count: WireU32::new(12),
        },
        Reading {
            at: WireI64::new(-1),
            count: WireU32::new(u32::MAX),
        },
    ];
    // `Severity::Fault { code: 513 }`: the variant's index, then its field.
    let fault = [1u8, 1, 2];
    let call = lanes::cpi::FileReport {
        // `report: Report { title, readings, signed_by }`, field by field.
        report_title: "north",
        report_readings: &readings,
        report_signed_by: Some(Address::new([4u8; 32])),
        severity: Encoded(&fault),
        reviewed: true,
    };
    let mut expected = lanes::FILE_REPORT_DISCRIMINATOR.to_vec();
    expected.extend_from_slice(&count(5));
    expected.extend_from_slice(b"north");
    expected.extend_from_slice(&count(2));
    expected.extend_from_slice(&1_700_000_000i64.to_le_bytes());
    expected.extend_from_slice(&12u32.to_le_bytes());
    expected.extend_from_slice(&(-1i64).to_le_bytes());
    expected.extend_from_slice(&u32::MAX.to_le_bytes());
    expected.push(1);
    expected.extend_from_slice(&[4u8; 32]);
    expected.extend_from_slice(&fault);
    // The argument after the encoded one lands after it.
    expected.push(1);
    let mut scratch = [0xff_u8; 128];
    assert_eq!(call.encode(&mut scratch).unwrap(), expected);

    // Count, count, tag and key, nothing for the encoded value, the bool.
    assert_eq!(lanes::FILE_REPORT_DATA_LEN, 8 + 4 + 4 + 33 + 1);
}

#[test]
fn options_of_fixed_values_have_a_longest_length() {
    // Everything there: 8 + (1 + 2) + (1 + 32) + (1 + 9) + 1.
    assert_eq!(lanes::TUNE_DATA_LEN, 55);
    let mut window = [0u8; 9];
    window[..8].copy_from_slice(&600u64.to_le_bytes());
    window[8] = 1;
    let all = lanes::cpi::Tune {
        fee_bps: Some(25),
        operator: Some(Address::new([6u8; 32])),
        // `Option<Limit>`, a struct of fixed size: its bytes.
        window: Some(window),
        paused: true,
    };
    let mut expected = lanes::TUNE_DISCRIMINATOR.to_vec();
    expected.push(1);
    expected.extend_from_slice(&25u16.to_le_bytes());
    expected.push(1);
    expected.extend_from_slice(&[6u8; 32]);
    expected.push(1);
    expected.extend_from_slice(&window);
    expected.push(1);
    let mut scratch = [0xff_u8; lanes::TUNE_DATA_LEN];
    assert_eq!(all.encode(&mut scratch).unwrap(), expected);
    assert_eq!(expected.len(), lanes::TUNE_DATA_LEN);

    // Nothing there: three tags and the bool, twelve bytes in all.
    let none = lanes::cpi::Tune {
        fee_bps: None,
        operator: None,
        window: None,
        paused: false,
    };
    let mut scratch = [0xff_u8; lanes::TUNE_DATA_LEN];
    assert_eq!(
        none.encode(&mut scratch).unwrap(),
        [&lanes::TUNE_DISCRIMINATOR[..], &[0, 0, 0, 0]].concat()
    );
}

#[test]
fn an_older_idl_gets_the_discriminator_anchor_derives() {
    // The first eight bytes of sha256("global:initialize"), which every
    // Anchor program with an `initialize` instruction starts it with.
    assert_eq!(
        old_desk::INITIALIZE_DISCRIMINATOR,
        [175, 175, 109, 31, 13, 152, 155, 237]
    );
    assert_eq!(old_desk::role::initialize::desk_owner, 0);
    assert_eq!(old_desk::role::initialize::desk, 1);
    assert_eq!(old_desk::role::initialize::audit_log, 2);
    assert!(old_desk::INITIALIZE_ACCOUNT_SPECS[0].writable);
    assert!(old_desk::INITIALIZE_ACCOUNT_SPECS[0].signer);
    assert!(old_desk::INITIALIZE_ACCOUNT_SPECS[2].optional);

    let program = Address::new([9u8; 32]);
    let accounts = old_desk::InitializeAccounts {
        desk_owner: Address::new([1u8; 32]),
        desk: Address::new([2u8; 32]),
        audit_log: program,
    };
    let built = old_desk::initialize(
        &program,
        &accounts,
        old_desk::InitializeArgs {
            opening_float: 77,
            keeper: Address::new([5u8; 32]),
        },
    );
    assert_eq!(built.data[..8], old_desk::INITIALIZE_DISCRIMINATOR);
    assert_eq!(built.data[8..16], 77u64.to_le_bytes());
    assert_eq!(built.data[16..48], [5u8; 32]);
}

// ---------------------------------------------------------------------
// Accounts. An IDL's accounts become types laid over the account's data.

/// A `Lane` account as Anchor stores one: the discriminator, then every
/// field as Borsh writes it.
struct LaneData<'a> {
    label: &'a str,
    readings: &'a [(i64, u32)],
    codes: &'a [u8],
    closed_at: Option<i64>,
    note: Option<&'a str>,
    signed_by: Option<[u8; 32]>,
    severity: &'a [u8],
    history: &'a [(&'a str, &'a [(i64, u32)])],
    passes: u32,
}

const LANE_ID: u64 = 0x0102_0304_0506_0708;

impl LaneData<'_> {
    fn reading(out: &mut Vec<u8>, (at, n): (i64, u32)) {
        out.extend_from_slice(&at.to_le_bytes());
        out.extend_from_slice(&n.to_le_bytes());
    }

    fn report(
        out: &mut Vec<u8>,
        title: &str,
        readings: &[(i64, u32)],
        signed_by: Option<[u8; 32]>,
    ) {
        out.extend_from_slice(&count(title.len() as u32));
        out.extend_from_slice(title.as_bytes());
        out.extend_from_slice(&count(readings.len() as u32));
        for reading in readings {
            Self::reading(out, *reading);
        }
        match signed_by {
            Some(key) => {
                out.push(1);
                out.extend_from_slice(&key);
            }
            None => out.push(0),
        }
    }

    fn bytes(&self) -> Vec<u8> {
        let mut out = lanes::accounts::Lane::DISCRIMINATOR.to_vec();
        out.extend_from_slice(&[3u8; 32]); // operator
        out.extend_from_slice(&LANE_ID.to_le_bytes());
        out.extend_from_slice(&250u16.to_le_bytes()); // fee_bps
        out.push(1); // open
        out.push(1); // side: Leaving
        out.extend_from_slice(&600u64.to_le_bytes()); // limit.0
        out.push(1); // limit.1
        for total in [10u64, 20, 30] {
            out.extend_from_slice(&total.to_le_bytes());
        }
        assert_eq!(out.len(), lanes::accounts::Lane::FIXED_LEN);

        out.extend_from_slice(&count(self.label.len() as u32));
        out.extend_from_slice(self.label.as_bytes());
        Self::reading(&mut out, (-7, 9)); // last_reading
        out.extend_from_slice(&count(self.readings.len() as u32));
        for reading in self.readings {
            Self::reading(&mut out, *reading);
        }
        out.extend_from_slice(&count(self.codes.len() as u32));
        out.extend_from_slice(self.codes);
        match self.closed_at {
            Some(at) => {
                out.push(1);
                out.extend_from_slice(&at.to_le_bytes());
            }
            None => out.push(0),
        }
        match self.note {
            Some(note) => {
                out.push(1);
                out.extend_from_slice(&count(note.len() as u32));
                out.extend_from_slice(note.as_bytes());
            }
            None => out.push(0),
        }
        Self::report(&mut out, "weekly", &[(5, 6)], self.signed_by);
        out.extend_from_slice(self.severity);
        out.extend_from_slice(&self.history_bytes());
        out.extend_from_slice(&[8u8; 32]); // keeper
        out.extend_from_slice(&self.passes.to_le_bytes());
        out
    }

    fn history_bytes(&self) -> Vec<u8> {
        let mut out = count(self.history.len() as u32).to_vec();
        for (title, readings) in self.history {
            Self::report(&mut out, title, readings, None);
        }
        out
    }
}

/// A lane with something in every field.
fn busy_lane() -> LaneData<'static> {
    LaneData {
        label: "north gate",
        readings: &[(1_700_000_000, 12), (-1, u32::MAX)],
        codes: &[9, 8, 7],
        closed_at: Some(-42),
        note: Some("resurfaced"),
        signed_by: Some([4u8; 32]),
        // `Severity::Closed("ice")`: index 2, then the string.
        severity: &[2, 3, 0, 0, 0, b'i', b'c', b'e'],
        history: &[("first", &[(1, 2), (3, 4)]), ("", &[])],
        passes: 77_000,
    }
}

#[test]
fn the_fields_before_the_first_string_are_fields_of_a_struct() {
    use lanes::accounts::{Lane, LaneFixed};

    // Discriminator 8, key 32, u64, u16, bool, enum, (u64, bool), [u64; 3].
    assert_eq!(Lane::FIXED_LEN, 8 + 32 + 8 + 2 + 1 + 1 + 9 + 24);
    assert_eq!(core::mem::size_of::<LaneFixed>(), Lane::FIXED_LEN);
    assert_eq!(core::mem::align_of::<LaneFixed>(), 1);
    assert_eq!(Lane::DISCRIMINATOR, [201, 17, 64, 9, 233, 150, 2, 88]);

    let data = busy_lane().bytes();
    let lane = Lane::from_bytes(&data).unwrap();
    assert_eq!(lane.operator, Address::new([3u8; 32]));
    assert_eq!(lane.lane_id.get(), LANE_ID);
    assert_eq!(lane.fee_bps.get(), 250);
    assert!(lane.open.get());
    // An enum whose variants carry nothing is its index.
    assert_eq!(lane.side, 1);
    // `Limit(u64, bool)` is the struct `types::Limit`.
    let limit: &lanes::types::Limit = &lane.limit;
    assert_eq!(limit.0.get(), 600);
    assert!(limit.1.get());
    assert_eq!(lane.totals.map(|total| total.get()), [10, 20, 30]);

    // Nothing was copied: a field is a place in the data.
    assert!(core::ptr::eq(
        core::ptr::from_ref(&lane.operator).cast::<u8>(),
        data[8..].as_ptr()
    ));
    assert!(core::ptr::eq(
        core::ptr::from_ref(&lane.totals[2]).cast::<u8>(),
        data[77..].as_ptr()
    ));
    assert_eq!(lane.as_bytes(), &data[..]);
}

#[test]
fn a_field_after_a_string_is_read_by_walking_to_it() {
    let source = busy_lane();
    let data = source.bytes();
    let lane = lanes::accounts::Lane::from_bytes(&data).unwrap();

    let label = lane.label().unwrap();
    assert_eq!(label, "north gate");
    // The text is the account's bytes, not a copy of them.
    assert!(core::ptr::eq(label.as_ptr(), data[89..].as_ptr()));

    // A struct of fixed size after the string is still read in place.
    let last: &lanes::types::Reading = lane.last_reading().unwrap();
    assert_eq!((last.at.get(), last.count.get()), (-7, 9));

    // A vector of them is a slice of them.
    let readings: &[lanes::types::Reading] = lane.readings().unwrap();
    assert_eq!(readings.len(), 2);
    assert_eq!(readings[0].at.get(), 1_700_000_000);
    assert_eq!(readings[1].count.get(), u32::MAX);

    assert_eq!(lane.codes().unwrap(), &[9, 8, 7]);
    assert_eq!(lane.closed_at().unwrap(), Some(-42));
    assert_eq!(lane.note().unwrap(), Some("resurfaced"));

    // `report: Report` holds a string, so each of its fields is a method.
    assert_eq!(lane.report_title().unwrap(), "weekly");
    let reported = lane.report_readings().unwrap();
    assert_eq!((reported[0].at.get(), reported[0].count.get()), (5, 6));
    assert_eq!(
        lane.report_signed_by().unwrap(),
        Some(&Address::new([4u8; 32]))
    );

    // An enum whose variants carry values, and a vector of structs that
    // hold strings: the bytes of that one field, still encoded.
    assert_eq!(lane.severity().unwrap(), Encoded(source.severity));
    assert_eq!(lane.history().unwrap().0, source.history_bytes());

    // Everything after them is found all the same.
    assert_eq!(lane.keeper().unwrap(), &Address::new([8u8; 32]));
    assert_eq!(lane.passes().unwrap(), 77_000);
}

#[test]
fn empty_and_absent_fields_take_only_their_counts_and_tags() {
    let source = LaneData {
        label: "",
        readings: &[],
        codes: &[],
        closed_at: None,
        note: None,
        signed_by: None,
        // `Severity::Note`: the index and nothing else.
        severity: &[0],
        history: &[],
        passes: 1,
    };
    let data = source.bytes();
    let lane = lanes::accounts::Lane::from_bytes(&data).unwrap();
    assert_eq!(lane.label().unwrap(), "");
    assert!(lane.readings().unwrap().is_empty());
    assert!(lane.codes().unwrap().is_empty());
    assert_eq!(lane.closed_at().unwrap(), None);
    assert_eq!(lane.note().unwrap(), None);
    assert_eq!(lane.report_signed_by().unwrap(), None);
    assert_eq!(lane.severity().unwrap(), Encoded(&[0]));
    assert_eq!(lane.history().unwrap(), Encoded(&[0, 0, 0, 0]));
    assert_eq!(lane.passes().unwrap(), 1);
}

#[test]
fn an_account_is_refused_by_its_discriminator_and_its_length() {
    use lanes::accounts::Lane;

    let mut data = busy_lane().bytes();
    // Shorter than the fixed part.
    assert_eq!(
        Lane::from_bytes(&data[..Lane::FIXED_LEN - 1]).err(),
        Some(ProgramError::AccountDataTooSmall)
    );
    // The fixed part alone is enough to read the fixed fields. The walk
    // then finds no data, and says so at the first field.
    let bare = Lane::from_bytes(&data[..Lane::FIXED_LEN]).unwrap();
    assert_eq!(bare.fee_bps.get(), 250);
    assert_eq!(bare.label(), Err(ProgramError::AccountDataTooSmall));

    // Data cut short inside `codes`: the fields before it read, and the
    // ones from it on do not.
    let label_end = Lane::FIXED_LEN + 4 + 10;
    let codes_at = label_end + 12 + 4 + 2 * 12;
    let cut = Lane::from_bytes(&data[..codes_at + 4 + 1]).unwrap();
    assert_eq!(cut.label().unwrap(), "north gate");
    assert_eq!(cut.readings().unwrap().len(), 2);
    assert_eq!(cut.codes().err(), Some(ProgramError::AccountDataTooSmall));
    assert_eq!(cut.passes(), Err(ProgramError::AccountDataTooSmall));

    // A tag Borsh never writes.
    let closed_at = codes_at + 4 + 3;
    assert_eq!(data[closed_at], 1);
    data[closed_at] = 2;
    let lane = Lane::from_bytes(&data).unwrap();
    assert_eq!(lane.codes().unwrap(), &[9, 8, 7]);
    assert_eq!(lane.closed_at(), Err(ProgramError::InvalidAccountData));
    assert_eq!(lane.note().err(), Some(ProgramError::InvalidAccountData));
    data[closed_at] = 1;

    // Text that is not UTF-8 is refused as text. Walking past it does not
    // read it, so the fields after it are still there.
    data[Lane::FIXED_LEN + 4] = 0xff;
    let lane = Lane::from_bytes(&data).unwrap();
    assert_eq!(lane.label().err(), Some(ProgramError::InvalidAccountData));
    assert_eq!(lane.passes().unwrap(), 77_000);

    // Another account's discriminator.
    data[0] ^= 1;
    assert_eq!(
        Lane::from_bytes(&data).err(),
        Some(ProgramError::InvalidAccountData)
    );
}

#[test]
fn a_legacy_event_uses_anchors_name_hash_and_checks_nested_floats() {
    let mut wire = [0x99; old_desk::events::DeskRate::WIRE_LEN + 1];
    let prices = [(-0.0f64).to_le_bytes(), f64::INFINITY.to_le_bytes()];
    old_desk::events::DeskRate { prices: &prices }
        .encode_into(&mut wire)
        .unwrap();
    let mut expected = vec![14, 184, 122, 66, 37, 197, 169, 44];
    expected.extend(borsh::to_vec(&[-0.0f64, f64::INFINITY]).unwrap());
    expected.push(0x99);
    assert_eq!(&wire[..], expected);
    let invalid = [prices[0], f64::NAN.to_le_bytes()];
    assert_eq!(
        old_desk::events::DeskRate { prices: &invalid }.emit(&mut wire),
        Err(ProgramError::InvalidAccountData)
    );
    assert_eq!(&wire[..], expected);
}

#[test]
fn named_writes_match_borsh_and_leave_the_destination_intact_on_error() {
    use hopper::prelude::{WireBool, WireU64};
    use lanes::accounts::RateSample;
    use lanes::types::{Limit, QuoteParams};

    let mut quotes = [QuoteParams {
        side: 1,
        limit: Limit(WireU64::new(u64::MAX), WireBool::TRUE),
    }; 2];
    let price = -0.0_f32;
    let writer = lanes::writes::RateSample {
        price,
        quotes: &quotes,
    };
    let mut expected = vec![173];
    expected.extend(borsh::to_vec(&(price, [(1_u8, u64::MAX, true); 2])).unwrap());
    let mut data = vec![0x99; expected.len() + 3];
    data[0] = 0;
    writer.initialize(&mut data).unwrap();
    expected.extend([0x99; 3]);
    assert_eq!(data, expected);
    assert_eq!(RateSample::from_bytes(&data).unwrap().quotes[1].side, 1);
    assert_eq!(
        writer.initialize(&mut data),
        Err(ProgramError::AccountAlreadyInitialized)
    );
    assert_eq!(data, expected);
    for end in 0..RateSample::FIXED_LEN {
        assert_eq!(
            writer.encode_into(&mut data[..end]),
            Err(ProgramError::AccountDataTooSmall)
        );
        assert_eq!(data, expected);
    }
    let other = lanes::writes::RateSample {
        price: f32::INFINITY,
        quotes: &quotes,
    };
    other.update(&mut data).unwrap();
    expected[1..5].copy_from_slice(&f32::INFINITY.to_le_bytes());
    assert_eq!(data, expected);
    assert_eq!(
        lanes::writes::RateSample {
            price: f32::NAN,
            quotes: &quotes
        }
        .update(&mut data),
        Err(ProgramError::InvalidAccountData)
    );
    assert_eq!(data, expected);
    quotes[1].side = 2;
    let invalid = lanes::writes::RateSample {
        price: 1.0,
        quotes: &quotes,
    };
    assert_eq!(
        invalid.encode_into(&mut data),
        Err(ProgramError::InvalidAccountData)
    );
    assert_eq!(data, expected);
    data[0] = 9;
    expected[0] = 9;
    let valid = lanes::writes::RateSample {
        price,
        quotes: &[quotes[0]; 2],
    };
    assert_eq!(
        valid.update(&mut data),
        Err(ProgramError::InvalidAccountData)
    );
    assert_eq!(data, expected);
}

#[test]
fn a_zero_copy_account_is_laid_out_as_the_program_keeps_it() {
    use lanes::accounts::{Gauge, Stamp, Tally};

    // `Tally` is `zero_copy`: `repr(C)`, and no gaps for bytemuck to refuse.
    assert_eq!(Tally::FIXED_LEN, 8 + 72);
    let mut data = Tally::DISCRIMINATOR.to_vec();
    data.extend_from_slice(&[5u8; 32]);
    data.extend_from_slice(&(u128::MAX - 3).to_le_bytes());
    data.extend_from_slice(&41u64.to_le_bytes());
    data.extend_from_slice(&42u64.to_le_bytes());
    data.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
    let tally = Tally::from_bytes(&data).unwrap();
    assert_eq!(tally.operator, Address::new([5u8; 32]));
    assert_eq!(tally.fees.get(), u128::MAX - 3);
    assert_eq!((tally.passes.get(), tally.last_slot.get()), (41, 42));
    assert_eq!(tally.flags, [1, 2, 3, 4, 5, 6, 7, 8]);

    // `Gauge` is `zero_copy(unsafe)` and `repr(C)`: each field sits at a
    // multiple of its alignment, and the gaps are part of the account.
    //
    //   kind u8 at 0, level u64 at 8, armed bool at 16, peak u128 at 24,
    //   marks [Mark; 2] at 40, ticks u16 at 56, 64 bytes in all.
    //
    // `Mark { at: u32, low: bool }` is 8 bytes: five, then three of padding.
    assert_eq!(core::mem::size_of::<lanes::types::Mark>(), 8);
    assert_eq!(core::mem::size_of::<lanes::types::Gauge>(), 64);
    assert_eq!(Gauge::FIXED_LEN, 8 + 64);
    let mut body = [0xeeu8; 64];
    body[0] = 7;
    body[8..16].copy_from_slice(&0x1122_3344_5566_7788u64.to_le_bytes());
    body[16] = 1;
    body[24..40].copy_from_slice(&(1u128 << 100).to_le_bytes());
    body[40..44].copy_from_slice(&1000u32.to_le_bytes());
    body[44] = 0;
    body[48..52].copy_from_slice(&2000u32.to_le_bytes());
    body[52] = 1;
    body[56..58].copy_from_slice(&515u16.to_le_bytes());
    let data = [&Gauge::DISCRIMINATOR[..], &body].concat();
    let gauge = Gauge::from_bytes(&data).unwrap();
    assert_eq!(gauge.kind, 7);
    assert_eq!(gauge.level.get(), 0x1122_3344_5566_7788);
    assert!(gauge.armed.get());
    assert_eq!(gauge.peak.get(), 1u128 << 100);
    assert_eq!(
        (gauge.marks[0].at.get(), gauge.marks[0].low.get()),
        (1000, false)
    );
    assert_eq!(
        (gauge.marks[1].at.get(), gauge.marks[1].low.get()),
        (2000, true)
    );
    assert_eq!(gauge.ticks.get(), 515);
    let writer = lanes::writes::Gauge {
        kind: gauge.kind,
        level: gauge.level.get(),
        armed: gauge.armed.get(),
        peak: gauge.peak.get(),
        marks: &gauge.marks,
        ticks: gauge.ticks.get(),
    };
    let mut copy = [0x77; 73];
    copy[..8].fill(0);
    writer.initialize(&mut copy).unwrap();
    for range in [0..9, 16..25, 32..53, 56..61, 64..66] {
        assert_eq!(copy[range.clone()], data[range]);
    }
    for range in [9..16, 25..32, 53..56, 61..64, 66..73] {
        assert!(copy[range].iter().all(|byte| *byte == 0x77));
    }
    let mut invalid = data.clone();
    invalid[60] = 2;
    let before = copy;
    let invalid = lanes::writes::Gauge {
        marks: &Gauge::from_bytes(&invalid).unwrap().marks,
        ..writer
    };
    assert_eq!(
        invalid.update(&mut copy),
        Err(ProgramError::InvalidAccountData)
    );
    assert_eq!(copy, before);

    // `Stamp` is packed: one field after the other, as in Borsh.
    assert_eq!(Stamp::FIXED_LEN, 8 + 1 + 8 + 2);
    let mut data = Stamp::DISCRIMINATOR.to_vec();
    data.push(3);
    data.extend_from_slice(&(-9i64).to_le_bytes());
    data.extend_from_slice(&600u16.to_le_bytes());
    let stamp = Stamp::from_bytes(&data).unwrap();
    assert_eq!((stamp.kind, stamp.at.get(), stamp.mark.get()), (3, -9, 600));
}

#[test]
fn a_type_with_no_findable_end_stops_the_fields_and_keeps_the_ones_before_it() {
    use lanes::accounts::Queue;

    // `slots: Vec<Slot<u64>>` is generic. `head` and `name` come before it
    // and are read. `tail` comes after it and has no method.
    assert_eq!(Queue::FIXED_LEN, 8 + 4);
    let mut data = Queue::DISCRIMINATOR.to_vec();
    data.extend_from_slice(&6u32.to_le_bytes());
    data.extend_from_slice(&count(4));
    data.extend_from_slice(b"west");
    data.extend_from_slice(&[0xaa; 20]);
    let queue = Queue::from_bytes(&data).unwrap();
    assert_eq!(queue.head.get(), 6);
    assert_eq!(queue.name().unwrap(), "west");
    assert_eq!(queue.as_bytes().len(), data.len());
}

#[test]
fn every_field_past_the_fixed_part_comes_from_one_walk() {
    use lanes::accounts::{Lane, LaneRest};

    let source = busy_lane();
    let data = source.bytes();
    let lane = Lane::from_bytes(&data).unwrap();
    let rest: LaneRest<'_> = lane.rest().unwrap();

    // What each field's own method gives, and each a place in the data.
    assert_eq!(rest.label, "north gate");
    assert!(core::ptr::eq(rest.label.as_ptr(), data[89..].as_ptr()));
    assert_eq!(
        (rest.last_reading.at.get(), rest.last_reading.count.get()),
        (-7, 9)
    );
    assert_eq!(rest.readings.len(), 2);
    assert_eq!(rest.readings[1].count.get(), u32::MAX);
    assert_eq!(rest.codes, &[9, 8, 7]);
    assert_eq!(rest.closed_at, Some(-42));
    assert_eq!(rest.note, Some("resurfaced"));
    assert_eq!(rest.report_title, "weekly");
    assert_eq!(rest.report_readings.len(), 1);
    assert_eq!(rest.report_signed_by, Some(&Address::new([4u8; 32])));
    assert_eq!(rest.severity, Encoded(source.severity));
    assert_eq!(rest.history.0, source.history_bytes());
    assert_eq!(rest.keeper, &Address::new([8u8; 32]));
    assert_eq!(rest.passes, 77_000);

    // The values borrow the data, not the struct that listed them.
    let label = { lane.rest().unwrap().label };
    assert_eq!(label, "north gate");

    // One walk reads every string, so text that is not UTF-8 fails it. The
    // method of a later field walks past the text and still answers.
    let mut bad = data.clone();
    bad[Lane::FIXED_LEN + 4] = 0xff;
    let lane = Lane::from_bytes(&bad).unwrap();
    assert_eq!(lane.rest().err(), Some(ProgramError::InvalidAccountData));
    assert_eq!(lane.passes().unwrap(), 77_000);

    // Data that ends one byte early fails it too.
    let cut = Lane::from_bytes(&data[..data.len() - 1]).unwrap();
    assert_eq!(cut.rest().err(), Some(ProgramError::AccountDataTooSmall));
}

#[test]
fn the_fields_of_a_tuple_struct_are_numbered() {
    use lanes::accounts::Marker;

    // `Marker(u64, String, u8)`: the first is at a fixed place, the other
    // two are walked to.
    assert_eq!(Marker::FIXED_LEN, 8 + 8);
    let mut data = Marker::DISCRIMINATOR.to_vec();
    data.extend_from_slice(&31u64.to_le_bytes());
    data.extend_from_slice(&count(3));
    data.extend_from_slice(b"toll");
    let marker = Marker::from_bytes(&data).unwrap();
    assert_eq!(marker._0.get(), 31);
    assert_eq!(marker._1().unwrap(), "tol");
    assert_eq!(marker._2().unwrap(), b'l');
    let rest = marker.rest().unwrap();
    assert_eq!((rest._1, rest._2), ("tol", b'l'));
}

#[test]
fn an_older_idl_carries_its_accounts_with_their_fields() {
    use old_desk::accounts::Desk;

    // The first eight bytes of sha256("account:Desk").
    assert_eq!(Desk::DISCRIMINATOR, [33, 28, 147, 6, 226, 158, 166, 73]);
    assert_eq!(Desk::FIXED_LEN, 8 + 32 + 8 + 1 + 9);

    let mut data = Desk::DISCRIMINATOR.to_vec();
    data.extend_from_slice(&[6u8; 32]);
    data.extend_from_slice(&500u64.to_le_bytes());
    data.push(254);
    data.extend_from_slice(&11u64.to_le_bytes());
    data.push(1);
    data.extend_from_slice(&count(4));
    data.extend_from_slice(b"till");
    data.extend_from_slice(&count(2));
    for (paid_in, by_keeper) in [(70u64, 0u8), (80, 1)] {
        data.extend_from_slice(&paid_in.to_le_bytes());
        data.push(by_keeper);
    }

    let desk = Desk::from_bytes(&data).unwrap();
    // camelCase in the file, snake case here.
    assert_eq!(desk.desk_owner, Address::new([6u8; 32]));
    assert_eq!(desk.opening_float.get(), 500);
    assert_eq!(desk.bump, 254);
    assert_eq!(desk.last_entry.paid_in.get(), 11);
    assert!(desk.last_entry.by_keeper.get());
    assert_eq!(desk.memo().unwrap(), "till");
    let entries: &[old_desk::types::Entry] = desk.entries().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(
        (entries[1].paid_in.get(), entries[1].by_keeper.get()),
        (80, true)
    );
}

#[test]
fn a_generated_struct_is_what_a_call_takes_for_a_vector_of_them() {
    // The same call as above, with the IDL's own `Reading` for the
    // elements in place of a struct written out here.
    let readings = [lanes::types::Reading {
        at: WireI64::new(1_700_000_000),
        count: WireU32::new(12),
    }];
    let call = lanes::cpi::FileReport {
        report_title: "n",
        report_readings: &readings,
        report_signed_by: None,
        severity: Encoded(&[0]),
        reviewed: false,
    };
    let mut expected = lanes::FILE_REPORT_DISCRIMINATOR.to_vec();
    expected.extend_from_slice(&count(1));
    expected.push(b'n');
    expected.extend_from_slice(&count(1));
    expected.extend_from_slice(&1_700_000_000i64.to_le_bytes());
    expected.extend_from_slice(&12u32.to_le_bytes());
    expected.extend_from_slice(&[0, 0, 0]);
    let mut scratch = [0xff_u8; 64];
    assert_eq!(call.encode(&mut scratch).unwrap(), expected);
}

/// A program that reads a `Lane` the desk owns.
mod watcher_program {
    use super::lanes;
    use hopper::prelude::*;

    #[derive(Accounts)]
    pub struct Watch<'info> {
        pub lane: ExternalAccount<'info, lanes::accounts::Lane>,
    }

    #[hopper::program(entrypoint = false)]
    pub mod watcher {
        use super::*;

        #[instruction(0)]
        pub fn watch(ctx: Ctx<Watch>, lane_id: u64, passes: u32) -> ProgramResult {
            let lane = ctx.accounts.lane.view()?;
            require!(lane.lane_id.get() == lane_id, ProgramError::InvalidArgument);
            require!(lane.label()? == "north gate", ProgramError::InvalidArgument);
            require!(lane.passes()? == passes, ProgramError::InvalidArgument);
            Ok(())
        }
    }
}

#[test]
fn binding_an_account_checks_its_owner_its_discriminator_and_its_length() {
    use hopper::prelude::{Context, ExternalZeroCopy};
    use hopper_svm::{AccountFixture, HopperSvm};
    use lanes::accounts::Lane;

    assert_eq!(<Lane as ExternalZeroCopy>::OWNER, Some(lanes::ID));
    assert_eq!(<Lane as ExternalZeroCopy>::MIN_LEN, Lane::FIXED_LEN);
    assert_eq!(
        <Lane as ExternalZeroCopy>::DISCRIMINATOR,
        Some(&Lane::DISCRIMINATOR[..])
    );

    let run = |owner: Address, data: Vec<u8>, passes: u32| {
        let account = AccountFixture::with_data(Address::new([2u8; 32]), owner, 1, data);
        let wire = [&[0][..], &LANE_ID.to_le_bytes(), &passes.to_le_bytes()].concat();
        HopperSvm::new()
            .process_instruction(
                Address::new([9u8; 32]),
                &wire,
                &[account],
                |id, views, bytes| {
                    watcher_program::watcher::process_instruction(&mut Context::new(
                        id, views, bytes,
                    ))
                },
            )
            .program_result
    };
    let data = busy_lane().bytes();
    assert_eq!(run(lanes::ID, data.clone(), 77_000), Ok(()));
    // The handler's own check, to show it read what it was given.
    assert_eq!(
        run(lanes::ID, data.clone(), 1),
        Err(ProgramError::InvalidArgument)
    );
    // Not the desk's account.
    assert!(run(Address::new([7u8; 32]), data.clone(), 77_000).is_err());
    // The desk's account, of another type.
    let mut other = data.clone();
    other[..8].copy_from_slice(&lanes::accounts::Tally::DISCRIMINATOR);
    assert_eq!(
        run(lanes::ID, other, 77_000),
        Err(ProgramError::InvalidAccountData)
    );
    // Too short to hold the fixed part.
    assert_eq!(
        run(lanes::ID, data[..40].to_vec(), 77_000),
        Err(ProgramError::AccountDataTooSmall)
    );
}
