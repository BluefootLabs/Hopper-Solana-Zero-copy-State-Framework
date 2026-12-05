//! Compiled fixture: a journal whose handlers take every form an argument
//! comes in and answer with a number worked out from what they read. The
//! scribe fixture next to it imports this program's manifest and calls it,
//! so an answer that comes back right is an argument that arrived as sent.
//!
//! Instruction data: `[0, len, len, text..]` titles a page and `[1, ..]`
//! describes it. `[2, count, count, marks..]` tallies eight-byte marks and
//! `[3, count, count, tags..]` takes one-byte tags. `[4, tag, number, tag,
//! address]` sets two optional values. `[5, page, page, body..]` appends
//! every byte that is left. `[6, ..]` takes all of them at once, and
//! `[7, len, len, text..]` takes a chapter of up to 1,000 bytes. Lengths,
//! counts and pages are two little-endian bytes and numbers eight.
#![cfg_attr(target_os = "solana", no_std)]
#![cfg_attr(not(target_os = "solana"), allow(dead_code))]

use hopper::prelude::*;

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

pub mod fold;

/// The longest title a page takes, in bytes.
pub const TITLE_MAX: usize = 24;
/// The most marks one instruction carries.
pub const MARKS_MAX: usize = 4;
/// The most tags one instruction carries.
pub const TAGS_MAX: usize = 6;
/// The longest chapter, in bytes. With its count and the discriminator the
/// data comes to 1,003 bytes, just under what a generated call keeps on
/// its own stack.
pub const CHAPTER_MAX: usize = 1000;

#[derive(Accounts)]
pub struct Page<'info> {
    pub book: UncheckedAccount<'info>,
}

fn numbers<'a>(marks: &'a [WireU64]) -> impl Iterator<Item = u64> + 'a {
    marks.iter().map(|mark| mark.get())
}

#[program]
mod journal {
    use super::*;

    /// A string with a bound in its type.
    #[instruction(0)]
    pub fn title(_ctx: Ctx<Page>, name: BoundedStr<'_, TITLE_MAX>) -> Result<u64, ProgramError> {
        Ok(fold::title(name.as_str()))
    }

    /// A string whose only bound is the wire format's.
    #[instruction(1)]
    pub fn describe(_ctx: Ctx<Page>, text: &str) -> Result<u64, ProgramError> {
        Ok(fold::describe(text))
    }

    /// A vector of eight-byte numbers.
    #[instruction(2)]
    pub fn tally(
        _ctx: Ctx<Page>,
        marks: BoundedSlice<'_, WireU64, MARKS_MAX>,
    ) -> Result<u64, ProgramError> {
        Ok(fold::tally(numbers(marks.as_slice())))
    }

    /// A vector of bytes.
    #[instruction(3)]
    pub fn tag(_ctx: Ctx<Page>, tags: BoundedSlice<'_, u8, TAGS_MAX>) -> Result<u64, ProgramError> {
        Ok(fold::tag(tags.as_slice()))
    }

    /// Two values that may be absent.
    #[instruction(4)]
    pub fn pace(
        _ctx: Ctx<Page>,
        every: Option<u64>,
        keeper: Option<Address>,
    ) -> Result<u64, ProgramError> {
        Ok(fold::pace(every, keeper.as_ref().map(Address::as_array)))
    }

    /// A fixed argument, then every byte that is left.
    #[instruction(5)]
    pub fn append(_ctx: Ctx<Page>, page: u16, body: &[u8]) -> Result<u64, ProgramError> {
        Ok(fold::append(page, body))
    }

    /// All of them in one instruction.
    #[instruction(6)]
    pub fn entry(
        _ctx: Ctx<Page>,
        page: u16,
        limit: Option<u64>,
        title: BoundedStr<'_, TITLE_MAX>,
        marks: BoundedSlice<'_, WireU64, MARKS_MAX>,
        body: &[u8],
    ) -> Result<u64, ProgramError> {
        Ok(fold::entry(
            page,
            limit,
            title.as_str(),
            numbers(marks.as_slice()),
            body,
        ))
    }

    /// A long string with a bound.
    #[instruction(7)]
    pub fn chapter(
        _ctx: Ctx<Page>,
        text: BoundedStr<'_, CHAPTER_MAX>,
    ) -> Result<u64, ProgramError> {
        Ok(fold::chapter(text.as_str()))
    }
}

hopper::program_manifest! {
    program = journal,
    layouts = [],
}

#[cfg(test)]
mod tests {
    /// The scribe fixture imports a copy of this program's manifest. The
    /// copy has to be the manifest this source produces.
    #[test]
    fn the_imported_manifest_is_this_programs_manifest() {
        let rendered = std::format!(
            "{}",
            hopper::hopper_schema::codama::ManifestJsonWithIndexes(
                &super::PROGRAM_MANIFEST,
                super::PROGRAM_FIELD_RULES,
                super::PROGRAM_INDEXES,
            )
        );
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../scribe/interfaces/journal.json");
        if std::env::var_os("HOPPER_WRITE_INTERFACES").is_some() {
            std::fs::write(&path, &rendered).unwrap();
        }
        let imported = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            imported.replace("\r\n", "\n"),
            rendered,
            "run this test with HOPPER_WRITE_INTERFACES=1 to refresh the copy"
        );
    }
}
