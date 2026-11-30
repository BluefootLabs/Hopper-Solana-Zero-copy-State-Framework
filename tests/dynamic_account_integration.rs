#![cfg(feature = "proc-macros")]
// These tests assert derived associated consts (HAS_DYNAMIC_TAIL, etc.); the
// constant value of the assertion is precisely what is under test.
#![allow(clippy::assertions_on_constants)]

use hopper::__runtime::ProgramError;
use hopper::prelude::*;

#[hopper::dynamic_account(discriminator = 7, version = 1)]
pub struct InlineMultisig {
    pub creator: Address,
    pub threshold: u8,
    pub slots: u64,

    #[tail(string<32>)]
    pub label: String,

    #[tail(vec<Address, 10>)]
    pub signers: Vec<Address>,
}

#[hopper::dynamic_account(discriminator = 9, version = 1)]
pub struct WeightedVotes {
    pub epoch: u64,

    #[tail(vec<u16, 4>)]
    pub weights: Vec<u16>,
}

#[hopper::account(discriminator = 12, version = 1)]
pub struct BareNote<'a> {
    pub author: Address,
    pub content: TailStr<'a>,
}

#[hopper::account(discriminator = 13, version = 1)]
pub struct BareBlob<'a> {
    pub tag: u8,
    pub blob: TailBytes<'a>,
}

#[hopper::account(discriminator = 15, version = 1)]
pub struct LabeledBareNote<'a> {
    pub author: Address,
    pub label: String<'a, 16>,
    pub reviewers: Vec<'a, Address, 2>,
    pub content: TailStr<'a>,
}

#[hopper::account(discriminator = 10, version = 1)]
pub struct PrettyMultisig<'a> {
    pub creator: Address,
    pub threshold: u8,
    pub label: String<'a, 32>,
    pub signers: Vec<'a, Address, 10>,
}

#[allow(dead_code)]
fn generated_account_wrapper_methods_compile<'info>(
    account: Account<'info, PrettyMultisig>,
) -> ProgramResult {
    let _label = account.label()?;
    let _signers = account.signers()?;
    account.set_label("ops")?;
    let _ = account.push_unique_signer(Address::new([7u8; 32]))?;
    Ok(())
}

#[test]
fn dynamic_account_generates_fixed_body_tail_and_views() {
    let creator = Address::new([1u8; 32]);
    let signer_a = Address::new([2u8; 32]);
    let signer_b = Address::new([3u8; 32]);

    let body = InlineMultisig::new(creator, 2, 42);
    assert_eq!(body.creator(), creator);
    assert_eq!(body.threshold(), 2);
    assert_eq!(body.slots(), 42);
    assert!(InlineMultisig::HAS_DYNAMIC_TAIL);
    assert_eq!(InlineMultisig::TAIL_PREFIX_OFFSET, InlineMultisig::LEN);

    let mut tail = InlineMultisigTail::default();
    tail.label.set_str("council").unwrap();
    tail.signers.push(signer_a).unwrap();
    tail.signers.push(signer_b).unwrap();

    let mut data = vec![0u8; InlineMultisig::ALLOC_SPACE];
    InlineMultisig::tail_write(&mut data, &tail).unwrap();

    let view = InlineMultisig::tail_view(&data).unwrap();
    assert_eq!(view.label().unwrap(), "council");
    assert_eq!(view.signers().unwrap(), &[signer_a, signer_b]);
    assert_eq!(InlineMultisig::label(&data).unwrap(), "council");
    assert_eq!(
        InlineMultisig::signers(&data).unwrap(),
        &[signer_a, signer_b]
    );
}

#[test]
fn generated_editor_commits_string_and_vector_changes() {
    let signer = Address::new([9u8; 32]);
    let mut data = vec![0u8; InlineMultisig::ALLOC_SPACE];
    InlineMultisig::tail_write(&mut data, &InlineMultisigTail::default()).unwrap();

    InlineMultisig::set_label(&mut data, "ops").unwrap();
    assert_eq!(InlineMultisig::label(&data).unwrap(), "ops");

    assert!(InlineMultisig::push_unique_signer(&mut data, signer).unwrap());
    assert!(!InlineMultisig::push_unique_signer(&mut data, signer).unwrap());
    assert_eq!(InlineMultisig::signers(&data).unwrap(), &[signer]);
    assert!(InlineMultisig::remove_signer(&mut data, &signer).unwrap());
    assert!(InlineMultisig::signers(&data).unwrap().is_empty());
}

#[test]
fn dynamic_account_accepts_generic_tail_vectors() {
    let body = WeightedVotes::new(99);
    assert_eq!(body.epoch(), 99);

    let mut tail = WeightedVotesTail::default();
    tail.weights.push(7).unwrap();
    tail.weights.push(11).unwrap();

    let mut data = vec![0u8; WeightedVotes::ALLOC_SPACE];
    WeightedVotes::tail_write(&mut data, &tail).unwrap();

    let view = WeightedVotes::tail_view(&data).unwrap();
    let weights = view.weights().unwrap();
    assert_eq!(weights.as_slice(), &[7, 11]);

    let weights = WeightedVotes::weights(&data).unwrap();
    assert_eq!(weights.as_slice(), &[7, 11]);

    assert!(WeightedVotes::push_unique_weight(&mut data, 13).unwrap());
    assert!(!WeightedVotes::push_unique_weight(&mut data, 13).unwrap());
    assert!(WeightedVotes::remove_weight(&mut data, &7).unwrap());
    let weights = WeightedVotes::weights(&data).unwrap();
    assert_eq!(weights.as_slice(), &[11, 13]);
}

#[test]
fn bare_tail_str_consumes_remaining_payload() {
    let author = Address::new([8u8; 32]);
    let body = BareNote::new(author);
    assert_eq!(body.author(), author);
    assert!(BareNote::HAS_DYNAMIC_TAIL);
    assert!(BareNote::HAS_RAW_DYNAMIC_TAIL);
    assert_eq!(BareNote::TAIL_PREFIX_OFFSET, BareNote::LEN);

    let mut data = vec![0u8; BareNote::space_for_tail("hello hopper".len())];
    let tail = BareNoteTail {
        content: TailStr::from_str("hello hopper"),
    };
    BareNote::tail_write(&mut data, &tail).unwrap();

    assert_eq!(
        BareNote::tail_len(&data).unwrap(),
        "hello hopper".len() as u32
    );
    assert_eq!(
        BareNote::content(&data).unwrap().as_str().unwrap(),
        "hello hopper"
    );
    assert_eq!(
        BareNote::tail_read(&data)
            .unwrap()
            .content
            .as_str()
            .unwrap(),
        "hello hopper"
    );

    BareNote::set_content(&mut data, "raw tail").unwrap();
    assert_eq!(
        BareNote::content(&data).unwrap().as_str().unwrap(),
        "raw tail"
    );
}

#[test]
fn bare_tail_bytes_are_binary_safe() {
    let body = BareBlob::new(7);
    assert_eq!(body.tag(), 7);

    let raw = [0, 1, 2, 0xFF, 4, 5];
    let mut data = vec![0u8; BareBlob::space_for_tail(raw.len())];
    let tail = BareBlobTail {
        blob: TailBytes::new(&raw),
    };
    BareBlob::tail_write(&mut data, &tail).unwrap();

    let view = BareBlob::tail_view(&data).unwrap();
    assert_eq!(view.blob().unwrap().as_bytes(), raw);
    assert_eq!(BareBlob::blob(&data).unwrap().as_bytes(), raw);

    BareBlob::set_blob(&mut data, &[9, 8, 7]).unwrap();
    assert_eq!(BareBlob::blob(&data).unwrap().as_bytes(), &[9, 8, 7]);
}

#[test]
fn bare_tail_str_validates_utf8_on_access() {
    let mut data = vec![0u8; BareNote::space_for_tail(1)];
    let offset = BareNote::TAIL_PREFIX_OFFSET;
    data[offset..offset + 4].copy_from_slice(&1u32.to_le_bytes());
    data[offset + 4] = 0xFF;

    let err = BareNote::content(&data).unwrap().as_str().unwrap_err();
    assert!(matches!(err, ProgramError::InvalidAccountData));

    let err =
        BareNote::tail_write_parts(&mut data, &BareNoteTailHead::default(), &[0xFF]).unwrap_err();
    assert!(matches!(err, ProgramError::InvalidAccountData));
}

#[test]
fn bare_tail_can_follow_bounded_compact_head() {
    let author = Address::new([6u8; 32]);
    let reviewer = Address::new([7u8; 32]);
    let body = LabeledBareNote::new(author);
    assert_eq!(body.author(), author);
    assert!(LabeledBareNote::HAS_DYNAMIC_TAIL);
    assert!(LabeledBareNote::HAS_RAW_DYNAMIC_TAIL);

    let mut label = HopperString::<16>::empty();
    label.set_str("audit").unwrap();
    let mut reviewers = HopperVec::<Address, 2>::empty();
    reviewers.push(reviewer).unwrap();
    let tail = LabeledBareNoteTail {
        label,
        reviewers,
        content: TailStr::from_str("remaining bytes are the note body"),
    };

    let mut data = vec![0u8; LabeledBareNote::space_for_tail(tail.content.len())];
    let written = LabeledBareNote::tail_write(&mut data, &tail).unwrap();
    assert_eq!(LabeledBareNote::tail_len(&data).unwrap() as usize, written);

    let view = LabeledBareNote::tail_view(&data).unwrap();
    assert_eq!(view.label().unwrap(), "audit");
    assert_eq!(view.reviewers().unwrap(), &[reviewer]);
    assert_eq!(
        view.content().unwrap().as_str().unwrap(),
        "remaining bytes are the note body"
    );

    let read = LabeledBareNote::tail_read(&data).unwrap();
    assert_eq!(read.label.as_str().unwrap(), "audit");
    assert_eq!(read.reviewers.as_slice(), &[reviewer]);
    assert_eq!(
        read.content.as_str().unwrap(),
        "remaining bytes are the note body"
    );

    let mut editor = LabeledBareNote::tail_editor(&mut data).unwrap();
    editor.set_label("ops").unwrap();
    editor
        .commit_with_raw("edited raw body".as_bytes())
        .unwrap();
    assert_eq!(LabeledBareNote::label(&data).unwrap(), "ops");
    assert_eq!(
        LabeledBareNote::content(&data).unwrap().as_str().unwrap(),
        "edited raw body"
    );
}

#[test]
fn account_attribute_auto_upgrades_pretty_dynamic_fields() {
    let creator = Address::new([4u8; 32]);
    let signer = Address::new([5u8; 32]);

    let body = PrettyMultisig::new(creator, 3);
    assert_eq!(body.creator(), creator);
    assert_eq!(body.threshold(), 3);
    assert!(PrettyMultisig::HAS_DYNAMIC_TAIL);
    assert_eq!(PrettyMultisig::TAIL_PREFIX_OFFSET, PrettyMultisig::LEN);

    let mut tail = PrettyMultisigTail::default();
    tail.label.set_str("governance").unwrap();
    tail.signers.push(signer).unwrap();

    let mut data = vec![0u8; PrettyMultisig::ALLOC_SPACE];
    PrettyMultisig::tail_write(&mut data, &tail).unwrap();
    assert_eq!(PrettyMultisig::label(&data).unwrap(), "governance");
    assert_eq!(PrettyMultisig::signers(&data).unwrap(), &[signer]);

    PrettyMultisig::set_label(&mut data, "ops").unwrap();
    assert_eq!(PrettyMultisig::label(&data).unwrap(), "ops");
}

mod pretty_cap_32 {
    use super::*;

    #[hopper::account(discriminator = 11, version = 1)]
    pub struct PrettySameFixedBody<'a> {
        pub creator: Address,
        pub label: String<'a, 32>,
    }
}

mod pretty_cap_64 {
    use super::*;

    #[hopper::account(discriminator = 11, version = 1)]
    pub struct PrettySameFixedBody<'a> {
        pub creator: Address,
        pub label: String<'a, 64>,
    }
}

#[test]
fn account_pretty_tail_schema_changes_layout_fingerprint() {
    assert_ne!(
        pretty_cap_32::PrettySameFixedBody::LAYOUT_ID,
        pretty_cap_64::PrettySameFixedBody::LAYOUT_ID
    );
}

#[test]
fn invalid_utf8_in_compact_tail_is_rejected_by_borrowed_view() {
    let mut data = vec![0u8; InlineMultisig::ALLOC_SPACE];
    let tail_offset = InlineMultisig::TAIL_PREFIX_OFFSET;
    data[tail_offset..tail_offset + 4].copy_from_slice(&5u32.to_le_bytes());
    data[tail_offset + 4..tail_offset + 9].copy_from_slice(&[1, 0, 0xFF, 0, 0]);

    let err = InlineMultisig::label(&data).unwrap_err();
    assert!(matches!(err, ProgramError::InvalidAccountData));
}

#[test]
fn bounded_tail_capacity_is_enforced() {
    let mut tail = InlineMultisigTail::default();
    let too_long = "x".repeat(33);
    assert!(tail.label.set_str(&too_long).is_err());

    for value in 0u8..10 {
        tail.signers.push(Address::new([value; 32])).unwrap();
    }
    let err = tail.signers.push(Address::new([42u8; 32])).unwrap_err();
    assert!(matches!(err, ProgramError::AccountDataTooSmall));
}

#[test]
fn account_too_small_errors_before_tail_write() {
    let tail = InlineMultisigTail::default();
    let mut data = vec![0u8; InlineMultisig::INIT_SPACE + 4 + 2];

    assert_eq!(InlineMultisig::tail_capacity(&data).unwrap(), 2);
    let err = InlineMultisig::tail_write(&mut data, &tail).unwrap_err();
    assert!(matches!(err, ProgramError::AccountDataTooSmall));
}

mod tail_cap_32 {
    use super::*;

    #[hopper::dynamic_account(disc = 8, version = 1)]
    pub struct SameFixedBody {
        pub creator: Address,

        #[tail(string<32>)]
        pub label: String,
    }
}

mod tail_cap_64 {
    use super::*;

    #[hopper::dynamic_account(disc = 8, version = 1)]
    pub struct SameFixedBody {
        pub creator: Address,

        #[tail(string<64>)]
        pub label: String,
    }
}

mod bare_tail_str_fp {
    use super::*;

    #[hopper::account(discriminator = 14, version = 1)]
    pub struct SameFixedBody<'a> {
        pub author: Address,
        pub content: TailStr<'a>,
    }
}

mod bare_tail_bytes_fp {
    use super::*;

    #[hopper::account(discriminator = 14, version = 1)]
    pub struct SameFixedBody<'a> {
        pub author: Address,
        pub content: TailBytes<'a>,
    }
}

#[hopper::account(discriminator = 16, version = 1)]
pub struct PrettySignedWide<'a> {
    pub delta: i64,
    pub cap: u128,
    pub label: String<'a, 8>,
}

#[hopper::dynamic_account(discriminator = 17, version = 1)]
pub struct ExplicitSignedWide {
    pub delta: i64,
    pub cap: u128,

    #[tail(string<8>)]
    pub label: String,
}

#[test]
fn account_sugar_lowers_signed_and_wide_scalars_to_wire() {
    let body = PrettySignedWide::new(-7, 123_456_789_000_000_000_000u128);
    assert_eq!(body.delta(), -7);
    assert_eq!(body.cap(), 123_456_789_000_000_000_000u128);
    assert_eq!(core::mem::align_of::<PrettySignedWide>(), 1);
}

#[test]
fn dynamic_account_sugar_lowers_signed_and_wide_scalars_to_wire() {
    let body = ExplicitSignedWide::new(-9, 42u128);
    assert_eq!(body.delta(), -9);
    assert_eq!(body.cap(), 42u128);
    assert_eq!(core::mem::align_of::<ExplicitSignedWide>(), 1);
}

#[test]
fn layout_fingerprint_includes_dynamic_tail_schema() {
    assert_ne!(
        tail_cap_32::SameFixedBody::LAYOUT_ID,
        tail_cap_64::SameFixedBody::LAYOUT_ID
    );
}

#[test]
fn layout_fingerprint_distinguishes_bare_tail_kind() {
    assert_ne!(
        bare_tail_str_fp::SameFixedBody::LAYOUT_ID,
        bare_tail_bytes_fp::SameFixedBody::LAYOUT_ID
    );
}

/// The account-level setters edit one field in place: a string that grows
/// and shrinks while a vector sits behind it, a vector that pushes and
/// removes from the middle, and every neighbour intact after each step.
#[test]
fn in_place_setters_move_only_the_suffix() {
    let a = Address::new([1u8; 32]);
    let b = Address::new([2u8; 32]);
    let c = Address::new([3u8; 32]);
    let mut data = vec![0u8; InlineMultisig::ALLOC_SPACE];
    InlineMultisig::tail_write(&mut data, &InlineMultisigTail::default()).unwrap();
    for signer in [a, b, c] {
        InlineMultisig::push_signer(&mut data, signer).unwrap();
    }
    assert_eq!(InlineMultisig::signers(&data).unwrap(), &[a, b, c]);

    InlineMultisig::set_label(&mut data, "a much longer label here").unwrap();
    assert_eq!(
        InlineMultisig::label(&data).unwrap(),
        "a much longer label here"
    );
    assert_eq!(InlineMultisig::signers(&data).unwrap(), &[a, b, c]);
    InlineMultisig::set_label(&mut data, "").unwrap();
    assert_eq!(InlineMultisig::label(&data).unwrap(), "");
    assert_eq!(InlineMultisig::signers(&data).unwrap(), &[a, b, c]);
    InlineMultisig::set_label(&mut data, "ops").unwrap();
    assert_eq!(
        InlineMultisig::tail_len(&data).unwrap() as usize,
        2 + 3 + 2 + 3 * 32
    );

    assert!(InlineMultisig::remove_signer(&mut data, &b).unwrap());
    assert_eq!(InlineMultisig::signers(&data).unwrap(), &[a, c]);
    assert!(!InlineMultisig::remove_signer(&mut data, &b).unwrap());
    assert_eq!(InlineMultisig::label(&data).unwrap(), "ops");
    assert!(InlineMultisig::remove_signer(&mut data, &a).unwrap());
    assert!(InlineMultisig::remove_signer(&mut data, &c).unwrap());
    assert!(InlineMultisig::signers(&data).unwrap().is_empty());
    assert_eq!(InlineMultisig::tail_len(&data).unwrap(), 2 + 3 + 2);

    let too_long = "x".repeat(33);
    assert!(InlineMultisig::set_label(&mut data, &too_long).is_err());
    for value in 0u8..10 {
        InlineMultisig::push_signer(&mut data, Address::new([value; 32])).unwrap();
    }
    assert!(matches!(
        InlineMultisig::push_signer(&mut data, Address::new([42u8; 32])),
        Err(ProgramError::AccountDataTooSmall)
    ));
    assert_eq!(InlineMultisig::label(&data).unwrap(), "ops");
}

/// With a raw final field, the bounded setters still work in place: the
/// raw bytes ride along with the suffix move, and the raw setter replaces
/// only the final field.
#[test]
fn in_place_setters_keep_a_raw_final_field_intact() {
    let reviewer = Address::new([7u8; 32]);
    let mut label = HopperString::<16>::empty();
    label.set_str("audit").unwrap();
    let mut reviewers = HopperVec::<Address, 2>::empty();
    reviewers.push(reviewer).unwrap();
    let tail = LabeledBareNoteTail {
        label,
        reviewers,
        content: TailStr::from_str("the note body"),
    };
    let mut data = vec![0u8; LabeledBareNote::space_for_tail(tail.content.len()) + 64];
    LabeledBareNote::tail_write(&mut data, &tail).unwrap();

    LabeledBareNote::set_label(&mut data, "a longer label").unwrap();
    assert_eq!(LabeledBareNote::label(&data).unwrap(), "a longer label");
    assert_eq!(LabeledBareNote::reviewers(&data).unwrap(), &[reviewer]);
    assert_eq!(
        LabeledBareNote::content(&data).unwrap().as_str().unwrap(),
        "the note body"
    );
    let other = Address::new([8u8; 32]);
    assert!(LabeledBareNote::push_unique_reviewer(&mut data, other).unwrap());
    assert!(!LabeledBareNote::push_unique_reviewer(&mut data, other).unwrap());
    assert_eq!(
        LabeledBareNote::reviewers(&data).unwrap(),
        &[reviewer, other]
    );
    assert_eq!(
        LabeledBareNote::content(&data).unwrap().as_str().unwrap(),
        "the note body"
    );
    LabeledBareNote::set_content(&mut data, "a different, longer note body").unwrap();
    assert_eq!(LabeledBareNote::label(&data).unwrap(), "a longer label");
    assert_eq!(
        LabeledBareNote::content(&data).unwrap().as_str().unwrap(),
        "a different, longer note body"
    );
    assert!(LabeledBareNote::remove_reviewer(&mut data, &reviewer).unwrap());
    assert_eq!(LabeledBareNote::reviewers(&data).unwrap(), &[other]);
    assert_eq!(
        LabeledBareNote::content(&data).unwrap().as_str().unwrap(),
        "a different, longer note body"
    );
}

type ShortLabel = HopperString<8>;

#[hopper::account(discriminator = 31, version = 1)]
pub struct TaggedNote<'a> {
    pub revision: u8,
    pub tags: Vec<'a, ShortLabel, 4>,
    pub body: TailBytes<'a>,
}

#[test]
fn remove_validates_the_whole_vector_and_erases_only_the_first_matching_span() {
    let a = ShortLabel::from_str("a").unwrap();
    let wide = ShortLabel::from_str("longer").unwrap();
    let tags = HopperVec::from_slice(&[a, wide, a]).unwrap();
    let body = [7, 8, 9];
    let mut data = vec![0xa5; TaggedNote::space_for_tail(body.len())];
    TaggedNote::tail_write(
        &mut data,
        &TaggedNoteTail {
            tags,
            body: TailBytes::new(&body),
        },
    )
    .unwrap();

    // Corrupt the last element's length after an earlier match.
    let mut malformed = data.clone();
    let third = TaggedNote::TAIL_PREFIX_OFFSET + 4 + 2 + (2 + 1) + (2 + 6);
    malformed[third..third + 2].copy_from_slice(&9u16.to_le_bytes());
    let before = malformed.clone();
    assert_eq!(
        TaggedNote::remove_tag(&mut malformed, &a),
        Err(ProgramError::InvalidAccountData)
    );
    assert_eq!(malformed, before);

    assert_eq!(TaggedNote::remove_tag(&mut data, &a), Ok(true));
    let mut expected = vec![2, 0, 6, 0];
    expected.extend(b"longer");
    expected.extend([1, 0, b'a']);
    expected.extend(body);
    let start = TaggedNote::TAIL_PREFIX_OFFSET + 4;
    assert_eq!(
        TaggedNote::tail_len(&data).unwrap() as usize,
        expected.len()
    );
    assert_eq!(&data[start..start + expected.len()], expected);
    let before = data.clone();
    assert_eq!(
        TaggedNote::remove_tag(&mut data, &ShortLabel::from_str("missing").unwrap()),
        Ok(false)
    );
    assert_eq!(data, before);
}
