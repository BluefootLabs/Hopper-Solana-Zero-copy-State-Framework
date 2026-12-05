#![cfg(feature = "proc-macros")]

use hopper::address::Address;

hopper::declare_program!(
    demo_manifest,
    "tests/fixtures/declare_program_manifest.json"
);

#[test]
fn declare_program_builds_borrowed_instruction_parts() {
    assert_eq!(demo_manifest::role::deposit::authority, 0);
    assert_eq!(demo_manifest::role::deposit::vault, 1);
    let program_id = Address::new([9u8; 32]);
    let accounts = demo_manifest::DepositAccounts {
        authority: Address::new([1u8; 32]),
        vault: Address::new([2u8; 32]),
    };
    let args = demo_manifest::DepositArgs {
        amount: 1_000_000,
        memo: *b"memo",
        authority_key: Address::new([3u8; 32]),
    };

    let built = demo_manifest::deposit(&program_id, &accounts, args);
    assert_eq!(built.data[0], 7);
    assert_eq!(
        u64::from_le_bytes(built.data[1..9].try_into().unwrap()),
        1_000_000
    );
    assert_eq!(&built.data[9..13], b"memo");
    assert_eq!(&built.data[13..45], &[3u8; 32]);

    assert_eq!(built.accounts.len(), 2);
    assert!(built.accounts[0].is_signer);
    assert!(!built.accounts[0].is_writable);
    assert_eq!(built.accounts[0].address, &accounts.authority);
    assert!(built.accounts[1].is_writable);
    assert_eq!(built.accounts[1].address, &accounts.vault);

    let view = built.view();
    assert_eq!(view.program_id, &program_id);
    assert_eq!(view.data.len(), 45);
    assert_eq!(view.accounts.len(), 2);

    assert_eq!(demo_manifest::DEPOSIT_SPEC.account_count, 2);
    assert_eq!(demo_manifest::DEPOSIT_SPEC.args_size, 44);
    assert_eq!(demo_manifest::DEPOSIT_ACCOUNT_SPECS[1].resolver, "pda");
    assert_eq!(demo_manifest::DEPOSIT_ACCOUNT_SPECS[1].lifecycle, "init");
    assert_eq!(demo_manifest::DEPOSIT_ACCOUNT_SPECS[1].payer, "authority");
    assert_eq!(
        demo_manifest::DEPOSIT_ACCOUNT_SPECS[1].expected_owner,
        "DemoProgram"
    );
    assert_eq!(demo_manifest::DEPOSIT_EFFECT_SPECS.len(), 3);
    assert_eq!(demo_manifest::DEPOSIT_EFFECT_SPECS[2].kind, "emits_receipt");
}

#[test]
fn declare_program_preserves_the_entire_instruction_prefix() {
    let id = Address::new([1; 32]);
    let accounts = demo_manifest::CheckPrefixAccounts {};
    let call = demo_manifest::check_prefix(
        &id,
        &accounts,
        demo_manifest::CheckPrefixArgs { value: 0x1234 },
    );
    assert_eq!(call.data, [0xab, 0xcd, 0x34, 0x12]);
}

/// A string, two vectors, an optional value and a trailing byte slice, as
/// the dispatcher reads them: counts are two little-endian bytes, an
/// optional value is a tag byte and its bytes, and the rest has no count.
#[test]
fn a_call_writes_arguments_of_a_length_the_caller_chooses() {
    let call = demo_manifest::cpi::Annotate {
        page: 513,
        limit: Some(7),
        title: "north",
        tags: &[1, 2],
        marks: &[9u64.to_le_bytes()],
        body: &[0xaa, 0xbb, 0xcc],
    };
    let mut scratch = [0xff_u8; 64];
    let mut expected = vec![9u8];
    expected.extend_from_slice(&513u16.to_le_bytes());
    expected.push(1);
    expected.extend_from_slice(&7u64.to_le_bytes());
    expected.extend_from_slice(&5u16.to_le_bytes());
    expected.extend_from_slice(b"north");
    expected.extend_from_slice(&2u16.to_le_bytes());
    expected.extend_from_slice(&[1, 2]);
    expected.extend_from_slice(&1u16.to_le_bytes());
    expected.extend_from_slice(&9u64.to_le_bytes());
    expected.extend_from_slice(&[0xaa, 0xbb, 0xcc]);
    assert_eq!(call.encode(&mut scratch).unwrap(), expected);
    // The discriminator and every bounded argument at its longest. The
    // trailing slice adds what it carries.
    assert_eq!(demo_manifest::ANNOTATE_DATA_LEN, 1 + 2 + 9 + 14 + 6 + 26);

    // The elements of a vector are the caller's own type of the manifest's
    // size: byte arrays above, a wire integer here, and the same bytes.
    let typed = demo_manifest::cpi::Annotate {
        page: 513,
        limit: Some(7),
        title: "north",
        tags: &[1, 2],
        marks: &[hopper::prelude::WireU64::new(9)],
        body: &[0xaa, 0xbb, 0xcc],
    };
    let mut scratch = [0xff_u8; 64];
    assert_eq!(typed.encode(&mut scratch).unwrap(), expected);

    // Nothing in any of them: an absent value is nine zero bytes, and an
    // empty string or vector is its count alone. An empty vector of wider
    // elements still says what the elements would be.
    let empty = demo_manifest::cpi::Annotate {
        page: 0,
        limit: None,
        title: "",
        tags: &[],
        marks: &[[0u8; 8]; 0],
        body: &[],
    };
    let mut scratch = [0xff_u8; 64];
    assert_eq!(
        empty.encode(&mut scratch).unwrap(),
        [&[9u8][..], &[0; 17]].concat()
    );

    // Every bound is the manifest's, checked before the call is made.
    let refused = Err(hopper::prelude::ProgramError::InvalidInstructionData);
    let mut scratch = [0u8; 128];
    let long_title = demo_manifest::cpi::Annotate {
        title: "thirteen byte",
        ..call
    };
    assert_eq!(long_title.encode(&mut scratch), refused);
    let many_tags = demo_manifest::cpi::Annotate {
        tags: &[0; 5],
        ..call
    };
    assert_eq!(many_tags.encode(&mut scratch), refused);
    let many_marks = demo_manifest::cpi::Annotate {
        marks: &[[0; 8]; 4],
        ..call
    };
    assert_eq!(many_marks.encode(&mut scratch), refused);
    // At the bound is fine.
    let full = demo_manifest::cpi::Annotate {
        title: "twelve bytes",
        tags: &[0; 4],
        marks: &[[0; 8]; 3],
        ..call
    };
    assert_eq!(
        full.encode(&mut scratch).unwrap().len(),
        demo_manifest::ANNOTATE_DATA_LEN + 3
    );

    // A buffer one byte short of the data is refused, and one that fits it
    // exactly is not.
    let mut exact = vec![0u8; expected.len()];
    assert_eq!(call.encode(&mut exact).unwrap(), expected);
    assert_eq!(call.encode(&mut exact[..expected.len() - 1]), refused);
}

/// An older manifest gives a trailing `&[u8]` as a fixed argument of no
/// bytes. It is the same argument.
#[test]
fn an_older_trailing_byte_slice_is_the_rest_of_the_data() {
    let mut scratch = [0u8; 8];
    let call = demo_manifest::cpi::Trail { tail: &[4, 5, 6] };
    assert_eq!(call.encode(&mut scratch).unwrap(), [13, 4, 5, 6]);
    assert_eq!(demo_manifest::TRAIL_DATA_LEN, 1);
}

/// An optional argument is an `Option` in the builder and in the call. Its
/// bytes are the same length present or absent.
#[test]
fn an_optional_argument_is_an_option() {
    let id = Address::new([1; 32]);
    let accounts = demo_manifest::PaceAccounts {};
    let set = demo_manifest::pace(
        &id,
        &accounts,
        demo_manifest::PaceArgs {
            every: Some(0x0102),
            keeper: Some(Address::new([7; 32])),
            armed: Some(true),
            code: Some(*b"abcd"),
        },
    );
    let mut expected = vec![12u8, 1];
    expected.extend_from_slice(&0x0102u64.to_le_bytes());
    expected.push(1);
    expected.extend_from_slice(&[7; 32]);
    expected.extend_from_slice(&[1, 1]);
    expected.push(1);
    expected.extend_from_slice(b"abcd");
    assert_eq!(set.data.as_slice(), expected);

    let cleared = demo_manifest::pace(
        &id,
        &accounts,
        demo_manifest::PaceArgs {
            every: None,
            keeper: None,
            armed: None,
            code: None,
        },
    );
    assert_eq!(cleared.data.as_slice(), [&[12u8][..], &[0; 49]].concat());
    // `Some(false)` is not `None`: the tag says the value is there.
    let disarmed = demo_manifest::pace(
        &id,
        &accounts,
        demo_manifest::PaceArgs {
            every: None,
            keeper: None,
            armed: Some(false),
            code: None,
        },
    );
    assert_eq!(disarmed.data[43..45], [1, 0]);
}

/// What each kind of call offers. Nothing runs here: a call needs a
/// program to call, and the compiled fixtures make that one.
#[allow(dead_code)]
fn the_calls_a_length_decides(
    elsewhere: &Address,
    scratch: &mut [u8],
) -> Result<(), hopper::prelude::ProgramError> {
    // Bounded at 15 bytes: the call keeps the buffer.
    let rename = demo_manifest::cpi::Rename { name: "north" };
    rename.invoke_on(elsewhere, &[])?;
    rename.invoke_on_in(elsewhere, scratch, &[])?;
    // A `&str` argument can be 65,533 bytes, and a trailing slice has no
    // bound: the caller hands over the buffer.
    demo_manifest::cpi::Describe { text: "north" }.invoke_on_in(elsewhere, scratch, &[])?;
    demo_manifest::cpi::Trail { tail: &[1] }.invoke_on_in(elsewhere, scratch, &[])?;
    // Fixed size, as before, with the optional values typed.
    demo_manifest::cpi::Pace {
        every: Some(1),
        keeper: None,
        armed: None,
        code: None,
    }
    .invoke_on(elsewhere, &[])
}

/// An instruction with a string keeps its discriminator and its spec. It
/// has no fixed-size builder, which the macro's own tests pin.
#[test]
fn a_sized_instruction_keeps_its_discriminator_and_spec() {
    assert_eq!(demo_manifest::RENAME_DISCRIMINATOR, [10]);
    assert_eq!(demo_manifest::RENAME_SPEC.args_size, 14);
    assert_eq!(demo_manifest::RENAME_DATA_LEN, 15);
    assert_eq!(demo_manifest::DESCRIBE_DATA_LEN, 65_536);
    // A fixed instruction's length is its one length.
    assert_eq!(demo_manifest::DEPOSIT_DATA_LEN, 45);
    assert_eq!(demo_manifest::CHECK_PREFIX_DATA_LEN, 4);
}
