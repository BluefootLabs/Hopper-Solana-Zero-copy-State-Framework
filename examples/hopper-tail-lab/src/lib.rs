//! Devnet tail lab: bounded compact fields plus explicit bare final tails.
//!
//! The example keeps the authoring surface compact while proving Hopper's
//! layout contracts: role metadata, fingerprints, generated account wrappers,
//! bounded tail editors, and final-only raw tails.

#![cfg_attr(target_os = "solana", no_std)]
#![allow(dead_code)]

use hopper::prelude::*;
use hopper::systems::{init_header, HopperHeader};

#[cfg(target_os = "solana")]
mod __hopper_sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

pub const NOTE_BODY_MAX: usize = 160;
pub const BLOB_BYTES_MAX: usize = 96;
pub const BLOB_TAG_MAX: u8 = 15;

#[hopper::account(discriminator = 21, version = 1)]
pub struct TailNote<'a> {
    #[role(authority)]
    pub authority: Address,

    #[role(version)]
    pub revision: WireU64,

    pub label: String<'a, 32>,
    pub reviewers: Vec<'a, Address, 4>,
    pub body: TailStr<'a>,
}

#[hopper::account(discriminator = 22, version = 1)]
pub struct TailBlob<'a> {
    #[role(authority)]
    pub authority: Address,

    #[role(version)]
    pub revision: WireU64,

    /// A rule on the fixed body: binding an existing blob checks the
    /// stored tag, and `try_set_tag` refuses a new one out of range.
    #[check(value <= BLOB_TAG_MAX, error = TagOutOfRange)]
    pub tag: u8,
    pub payload: TailBytes<'a>,
}

hopper::hopper_error! {
    base = 6700;
    EmptyBody,
    EmptyPayload,
    TagOutOfRange
}

#[derive(Accounts)]
pub struct InitializeNote<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    #[account(init, payer = authority, space = TailNote::space_for_tail(NOTE_BODY_MAX))]
    pub note: InitAccount<'info, TailNote>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct UpdateNote<'info> {
    pub authority: Signer<'info>,

    #[account(mut, has_one = authority)]
    pub note: Account<'info, TailNote>,
}

#[derive(Accounts)]
pub struct InitializeBlob<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    #[account(init, payer = authority, space = TailBlob::space_for_tail(BLOB_BYTES_MAX))]
    pub blob: InitAccount<'info, TailBlob>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct UpdateBlob<'info> {
    pub authority: Signer<'info>,

    #[account(mut, has_one = authority)]
    pub blob: Account<'info, TailBlob>,
}

#[program(max_accounts = 8)]
mod tail_lab_program {
    use super::*;

    #[instruction(0)]
    pub fn init_note(
        ctx: Ctx<InitializeNote>,
        label: HopperString<32>,
        body: HopperString<NOTE_BODY_MAX>,
    ) -> ProgramResult {
        ctx.init_note()?;
        ctx.accounts.initialize(label, body)
    }

    #[instruction(1)]
    pub fn rewrite_note(
        ctx: Ctx<UpdateNote>,
        label: HopperString<32>,
        body: HopperString<NOTE_BODY_MAX>,
    ) -> ProgramResult {
        ctx.accounts.rewrite(label, body)
    }

    #[instruction(2)]
    pub fn add_reviewer(ctx: Ctx<UpdateNote>, reviewer: Address) -> ProgramResult {
        ctx.accounts.add_reviewer(reviewer)
    }

    #[instruction(3)]
    pub fn init_blob(
        ctx: Ctx<InitializeBlob>,
        tag: u8,
        payload: HopperVec<u8, BLOB_BYTES_MAX>,
    ) -> ProgramResult {
        ctx.init_blob()?;
        ctx.accounts.initialize(tag, payload)
    }

    #[instruction(4)]
    pub fn write_blob(
        ctx: Ctx<UpdateBlob>,
        tag: u8,
        payload: HopperVec<u8, BLOB_BYTES_MAX>,
    ) -> ProgramResult {
        ctx.accounts.write(tag, payload)
    }
}

impl<'info> InitializeNote<'info> {
    pub fn initialize(
        &self,
        label: HopperString<32>,
        body: HopperString<NOTE_BODY_MAX>,
    ) -> ProgramResult {
        hopper::hopper_require!(!body.is_empty(), EmptyBody);

        {
            let mut note = self.note.get_mut_after_init()?;
            note.set_inner(*self.authority.key(), 0)?;
        }

        let reviewers = HopperVec::<Address, 4>::from_slice(&[*self.authority.key()])?;
        write_note_tail(
            &mut self.note.as_account().try_borrow_mut()?,
            label,
            reviewers,
            body.as_bytes(),
        )
        .map(|_| ())
    }
}

impl<'info> UpdateNote<'info> {
    pub fn rewrite(
        &self,
        label: HopperString<32>,
        body: HopperString<NOTE_BODY_MAX>,
    ) -> ProgramResult {
        hopper::hopper_require!(!body.is_empty(), EmptyBody);
        bump_note_revision(&self.note)?;

        let mut data = self.note.as_account().try_borrow_mut()?;
        replace_note_text(&mut data, label.as_str()?, body.as_str()?)
    }

    pub fn add_reviewer(&self, reviewer: Address) -> ProgramResult {
        bump_note_revision(&self.note)?;

        // An insertion shifts the encoded body by one address.
        let mut data = self.note.as_account().try_borrow_mut()?;
        insert_reviewer(&mut data, reviewer)
    }
}

impl<'info> InitializeBlob<'info> {
    pub fn initialize(&self, tag: u8, payload: HopperVec<u8, BLOB_BYTES_MAX>) -> ProgramResult {
        hopper::hopper_require!(!payload.is_empty(), EmptyPayload);

        {
            let mut blob = self.blob.get_mut_after_init()?;
            blob.set_inner(*self.authority.key(), 0, tag)?;
            blob.check_rules()?;
        }

        TailBlob::tail_write(
            &mut self.blob.as_account().try_borrow_mut()?,
            &TailBlobTail {
                payload: TailBytes::new(payload.as_slice()),
            },
        )
        .map(|_| ())
    }
}

impl<'info> UpdateBlob<'info> {
    pub fn write(&self, tag: u8, payload: HopperVec<u8, BLOB_BYTES_MAX>) -> ProgramResult {
        hopper::hopper_require!(!payload.is_empty(), EmptyPayload);

        {
            let mut blob = self.blob.get_mut()?;
            blob.revision.checked_add_assign(1)?;
            blob.try_set_tag(tag)?;
        }

        TailBlob::tail_write(
            &mut self.blob.as_account().try_borrow_mut()?,
            &TailBlobTail {
                payload: TailBytes::new(payload.as_slice()),
            },
        )
        .map(|_| ())
    }
}

pub fn initialize_note_data(
    data: &mut [u8],
    authority: Address,
    label: &str,
    body: &str,
    reviewers: &[Address],
) -> ProgramResult {
    if body.is_empty() {
        return Err(EmptyBody.into());
    }
    init_header::<TailNote>(data)?;
    let note = TailNote::overlay_mut(&mut data[HopperHeader::SIZE..TailNote::TAIL_PREFIX_OFFSET])?;
    *note = TailNote::new(authority, 0.into());
    write_note_tail(
        data,
        HopperString::from_str(label)?,
        HopperVec::from_slice(reviewers)?,
        body.as_bytes(),
    )
    .map(|_| ())
}

pub fn rewrite_note_data(data: &mut [u8], label: &str, body: &str) -> ProgramResult {
    if body.is_empty() {
        return Err(EmptyBody.into());
    }
    let fixed = TailNote::overlay_mut(&mut data[HopperHeader::SIZE..TailNote::TAIL_PREFIX_OFFSET])?;
    fixed.revision.checked_add_assign(1)?;

    replace_note_text(data, label, body)
}

#[cfg(not(feature = "bench-sequential-rewrite"))]
fn replace_note_text(data: &mut [u8], label: &str, body: &str) -> ProgramResult {
    TailNoteTail::set_label_and_body(data, label, body)
}

#[cfg(feature = "bench-sequential-rewrite")]
fn replace_note_text(data: &mut [u8], label: &str, body: &str) -> ProgramResult {
    TailNote::set_label(data, label)?;
    TailNote::set_body(data, body)
}

pub fn add_reviewer_data(data: &mut [u8], reviewer: Address) -> ProgramResult {
    let fixed = TailNote::overlay_mut(&mut data[HopperHeader::SIZE..TailNote::TAIL_PREFIX_OFFSET])?;
    fixed.revision.checked_add_assign(1)?;

    insert_reviewer(data, reviewer)
}

#[inline]
fn insert_reviewer(data: &mut [u8], reviewer: Address) -> ProgramResult {
    #[cfg(feature = "bench-separate-lookup")]
    {
        if !TailNote::reviewers(data)?.contains(&reviewer) {
            TailNote::push_reviewer(data, reviewer)?;
        }
        Ok(())
    }
    #[cfg(not(feature = "bench-separate-lookup"))]
    {
        TailNote::push_unique_reviewer(data, reviewer).map(|_| ())
    }
}

pub fn initialize_blob_data(
    data: &mut [u8],
    authority: Address,
    tag: u8,
    payload: &[u8],
) -> ProgramResult {
    if payload.is_empty() {
        return Err(EmptyPayload.into());
    }
    init_header::<TailBlob>(data)?;
    let blob = TailBlob::overlay_mut(&mut data[HopperHeader::SIZE..TailBlob::TAIL_PREFIX_OFFSET])?;
    *blob = TailBlob::new(authority, 0.into(), tag);
    blob.check_rules()?;
    TailBlob::tail_write(
        data,
        &TailBlobTail {
            payload: TailBytes::new(payload),
        },
    )
    .map(|_| ())
}

pub fn write_blob_data(data: &mut [u8], tag: u8, payload: &[u8]) -> ProgramResult {
    if payload.is_empty() {
        return Err(EmptyPayload.into());
    }
    let fixed = TailBlob::overlay_mut(&mut data[HopperHeader::SIZE..TailBlob::TAIL_PREFIX_OFFSET])?;
    fixed.revision.checked_add_assign(1)?;
    fixed.try_set_tag(tag)?;
    TailBlob::tail_write(
        data,
        &TailBlobTail {
            payload: TailBytes::new(payload),
        },
    )
    .map(|_| ())
}

fn write_note_tail(
    data: &mut [u8],
    label: HopperString<32>,
    reviewers: HopperVec<Address, 4>,
    body: &[u8],
) -> Result<usize, ProgramError> {
    TailNote::tail_write(
        data,
        &TailNoteTail {
            label,
            reviewers,
            body: TailStr::new(body),
        },
    )
}

fn bump_note_revision(note: &Account<'_, TailNote>) -> ProgramResult {
    let mut fixed = note.get_mut()?;
    fixed.revision.checked_add_assign(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[hopper::account(discriminator = 23, version = 1)]
    pub struct CaptionedBytes<'a> {
        pub tag: u8,
        pub caption: String<'a, 8>,
        pub image: TailBytes<'a>,
    }

    #[hopper::account(discriminator = 24, version = 1)]
    pub struct ReviewQueue<'a> {
        pub tag: u8,
        pub flags: Vec<'a, bool, 2>,
        pub reviewers: Vec<'a, Address, 2>,
        pub payload: TailBytes<'a>,
    }

    #[test]
    fn unique_appends_preserve_capacity_duplicate_and_validation_semantics() {
        let alice = Address::new([1; 32]);
        let bob = Address::new([2; 32]);
        let mut data = [0; ReviewQueue::space_for_tail(3)];
        ReviewQueue::tail_write(
            &mut data,
            &ReviewQueueTail {
                flags: HopperVec::from_slice(&[true]).unwrap(),
                reviewers: HopperVec::from_slice(&[alice]).unwrap(),
                payload: TailBytes::new(&[8, 9, 10]),
            },
        )
        .unwrap();
        assert_eq!(ReviewQueue::push_unique_flag(&mut data, false), Ok(true));
        assert_eq!(ReviewQueue::push_unique_reviewer(&mut data, bob), Ok(true));
        assert_eq!(ReviewQueue::reviewers(&data).unwrap(), &[alice, bob]);
        assert_eq!(ReviewQueue::payload(&data).unwrap().as_bytes(), &[8, 9, 10]);
        let before = data;
        assert_eq!(ReviewQueue::push_unique_flag(&mut data, true), Ok(false));
        assert_eq!(
            ReviewQueue::push_unique_reviewer(&mut data, alice),
            Ok(false)
        );
        assert!(ReviewQueue::push_unique_reviewer(&mut data, Address::new([3; 32])).is_err());
        assert_eq!(data, before);
        data[ReviewQueue::TAIL_PREFIX_OFFSET + 4 + 2] = 7;
        let before = data;
        assert!(ReviewQueue::push_unique_reviewer(&mut data, alice).is_err());
        assert_eq!(data, before);
    }

    #[test]
    fn paired_note_edits_match_the_live_bytes_of_both_setters() {
        let owner = Address::new([7; 32]);
        for reviewers in [&[][..], &[owner][..], &[owner; 4][..]] {
            for old_label in ["", "a", "label"] {
                for new_label in ["", "x", "📚books"] {
                    for new_body in ["", "old body", "a longer replacement"] {
                        let mut data = [0xA5; TailNote::space_for_tail(NOTE_BODY_MAX)];
                        initialize_note_data(&mut data, owner, old_label, "old body", reviewers)
                            .unwrap();
                        let mut sequential = data;
                        TailNote::set_label(&mut sequential, new_label).unwrap();
                        TailNote::set_body(&mut sequential, new_body).unwrap();
                        let before = data;
                        TailNoteTail::set_label_and_body(&mut data, new_label, new_body).unwrap();
                        let end = TailNote::TAIL_PREFIX_OFFSET
                            + 4
                            + 2
                            + new_label.len()
                            + 2
                            + 32 * reviewers.len()
                            + new_body.len();
                        assert_eq!(data[..end], sequential[..end]);
                        assert_eq!(data[end..], before[end..]);
                    }
                }
            }
        }
    }

    #[test]
    fn paired_note_edit_checks_only_final_capacity_and_rejects_before_writing() {
        let owner = Address::new([7; 32]);
        let mut data = [0; TailNote::space_for_tail(NOTE_BODY_MAX)];
        initialize_note_data(&mut data, owner, "x", "abcdefgh", &[owner]).unwrap();
        let used = TailNote::TAIL_PREFIX_OFFSET + 4 + 3 + 34 + 8;
        let data = &mut data[..used];
        assert!(TailNote::set_label(data, "abcdefgh").is_err());
        TailNoteTail::set_label_and_body(data, "abcdefgh", "x").unwrap();
        assert_eq!(TailNote::reviewers(data).unwrap(), &[owner]);
        assert_eq!(TailNote::body(data).unwrap().as_str().unwrap(), "x");
        let before = data.to_vec();
        assert!(TailNoteTail::set_label_and_body(data, "abcdefgh", "too long").is_err());
        assert!(TailNoteTail::set_label_and_body(data, &"a".repeat(33), "").is_err());
        assert_eq!(data, before.as_slice());

        // An invalid reviewer count is rejected even when the replacement is smaller.
        data[TailNote::TAIL_PREFIX_OFFSET + 4 + 10] = 5;
        let before = data.to_vec();
        assert!(TailNoteTail::set_label_and_body(data, "", "").is_err());
        assert_eq!(data, before.as_slice());
    }

    #[test]
    fn paired_binary_edit_accepts_arbitrary_bytes_with_no_middle_fields() {
        let mut data = [0; CaptionedBytes::space_for_tail(4)];
        CaptionedBytes::tail_write(
            &mut data,
            &CaptionedBytesTail {
                caption: HopperString::from_str("old").unwrap(),
                image: TailBytes::new(&[1]),
            },
        )
        .unwrap();
        CaptionedBytesTail::set_caption_and_image(&mut data, "é", &[0xff, 0, 0xfe]).unwrap();
        assert_eq!(CaptionedBytes::caption(&data).unwrap(), "é");
        assert_eq!(
            CaptionedBytes::image(&data).unwrap().as_bytes(),
            &[0xff, 0, 0xfe]
        );
    }

    #[test]
    fn note_roundtrips_bounded_fields_and_final_text_tail() {
        let authority = Address::new([1u8; 32]);
        let reviewer = Address::new([2u8; 32]);
        let mut data = [0u8; TailNote::space_for_tail(NOTE_BODY_MAX)];

        initialize_note_data(&mut data, authority, "audit", "ship the tail", &[authority]).unwrap();
        assert_eq!(TailNote::label(&data).unwrap(), "audit");
        assert_eq!(TailNote::reviewers(&data).unwrap(), &[authority]);
        assert_eq!(
            TailNote::body(&data).unwrap().as_str().unwrap(),
            "ship the tail"
        );

        add_reviewer_data(&mut data, reviewer).unwrap();
        rewrite_note_data(&mut data, "ops", "edited body").unwrap();

        assert_eq!(TailNote::label(&data).unwrap(), "ops");
        assert_eq!(TailNote::reviewers(&data).unwrap(), &[authority, reviewer]);
        assert_eq!(
            TailNote::body(&data).unwrap().as_str().unwrap(),
            "edited body"
        );
        assert_eq!(
            TailNote::tail_read(&data)
                .unwrap()
                .reviewers
                .as_slice()
                .len(),
            2
        );
    }

    #[test]
    fn blob_roundtrips_binary_tail() {
        let authority = Address::new([3u8; 32]);
        let mut data = [0u8; TailBlob::space_for_tail(BLOB_BYTES_MAX)];

        initialize_blob_data(&mut data, authority, 7, &[0, 1, 2, 0xFF]).unwrap();
        assert_eq!(
            TailBlob::payload(&data).unwrap().as_bytes(),
            &[0, 1, 2, 0xFF]
        );

        write_blob_data(&mut data, 9, &[9, 8, 7]).unwrap();
        assert_eq!(TailBlob::payload(&data).unwrap().as_bytes(), &[9, 8, 7]);
        assert_eq!(
            write_blob_data(&mut data, BLOB_TAG_MAX + 1, &[1]),
            Err(TagOutOfRange.into())
        );
        assert_eq!(TailBlob::payload(&data).unwrap().as_bytes(), &[9, 8, 7]);
        assert_eq!(
            TailBlob::overlay(&data[HopperHeader::SIZE..TailBlob::TAIL_PREFIX_OFFSET])
                .unwrap()
                .tag(),
            9
        );
    }
}
