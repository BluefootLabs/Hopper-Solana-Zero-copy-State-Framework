#![cfg(feature = "proc-macros")]

//! `declare_program!` over an Anchor IDL: the interface of a program
//! written with Anchor, read from the file Anchor publishes for it.

use hopper::address::Address;
use hopper::cpi::Encoded;
use hopper::prelude::{AccountView, ProgramError, WireI64, WireU32};

// The IDL Anchor 0.30 and later write: a discriminator on each instruction,
// `writable` and `signer` flags, nested account groups, defined types.
hopper::declare_program!(lanes, "tests/fixtures/anchor_idl_lanes.json");

// The IDL before that: `isMut` and `isSigner`, camelCase names, and no
// discriminators, which are derived from the instruction name.
hopper::declare_program!(old_desk, "tests/fixtures/anchor_idl_legacy.json");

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
