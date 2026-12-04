#![cfg(feature = "proc-macros")]

//! `declare_program!` over an Anchor IDL: the interface of a program
//! written with Anchor, read from the file Anchor publishes for it.

use hopper::address::Address;
use hopper::prelude::{AccountView, ProgramError};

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

    // A string has no fixed size. The call takes the accounts, and the
    // caller hands it the data: the discriminator, then the Borsh string.
    let mut data = [0u8; 8 + 4 + 5];
    data[..8].copy_from_slice(&lanes::SET_LABEL_DISCRIMINATOR);
    data[8..12].copy_from_slice(&5u32.to_le_bytes());
    data[12..].copy_from_slice(b"north");
    let label = lanes::cpi::SetLabel { lane, operator };
    label.invoke_with_data(&data)?;
    label.invoke_signed_with_data(&data, &[])?;
    label.invoke_on_with_data(elsewhere, &data, &[])?;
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
    assert_eq!(lanes::SET_LABEL_SPEC.args_size, 0);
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
