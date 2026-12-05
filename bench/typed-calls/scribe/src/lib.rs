//! Compiled fixture: a scribe that writes to the journal fixture through
//! the `cpi` module `declare_program!` generates from the journal's
//! manifest. Each handler passes its own arguments on and returns what the
//! journal answered, so a test reads whether they arrived.
//!
//! The journal takes a string, a vector, an optional value and a trailing
//! byte slice. None of them has one length, so each call writes its data
//! into a buffer: its own when the manifest bounds the data, the scribe's
//! when it does not.
//!
//! `title_by_hand` and `append_by_hand` write the same bytes themselves and
//! make the same call. They are what the generated calls are measured
//! against.
#![cfg_attr(target_os = "solana", no_std)]
#![cfg_attr(not(target_os = "solana"), allow(dead_code))]

use hopper::prelude::*;

#[cfg(target_os = "solana")]
mod sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

// The journal's manifest, and the address this program calls it at.
hopper::declare_program!(
    journal,
    "interfaces/journal.json",
    id = "HgddY8WfT5oBAKTkgr1rABqFDXVtrsuHmUxJ8sUNjdt1"
);

/// The longest title the journal takes, as its manifest gives it: the
/// discriminator, a two-byte count and the text.
const TITLE_MAX: usize = journal::TITLE_DATA_LEN - 3;

/// The longest body `append` sends. The journal sets no bound, so this one
/// is the scribe's own.
const BODY_ROOM: usize = 64;

#[derive(Accounts)]
pub struct Write<'info> {
    pub book: UncheckedAccount<'info>,
    pub journal_program: Program<'info, journal::Id>,
}

/// Make the call with data written by hand and read the journal's answer.
fn send(book: &AccountView<'_>, data: &[u8]) -> Result<u64, ProgramError> {
    let metas = [hopper::cpi::InstructionAccount::readonly(book.address())];
    hopper::cpi::invoke(
        &hopper::cpi::InstructionView {
            program_id: &journal::ID,
            accounts: &metas,
            data,
        },
        &[book],
    )?;
    hopper::return_data::read_return_le::<u64>(&journal::ID)
}

#[program]
mod scribe {
    use super::*;

    /// A string the journal bounds at 24 bytes. The call keeps the buffer.
    #[instruction(0)]
    pub fn title(ctx: Ctx<Write>, name: &str) -> Result<u64, ProgramError> {
        journal::cpi::Title {
            book: ctx.accounts.book.as_account(),
            name,
        }
        .invoke()
    }

    /// The same call with the data written by hand.
    #[instruction(1)]
    pub fn title_by_hand(ctx: Ctx<Write>, name: &str) -> Result<u64, ProgramError> {
        let text = name.as_bytes();
        require!(
            text.len() <= TITLE_MAX,
            ProgramError::InvalidInstructionData
        );
        let mut data = [0u8; journal::TITLE_DATA_LEN];
        data[..1].copy_from_slice(&journal::TITLE_DISCRIMINATOR);
        data[1..3].copy_from_slice(&(text.len() as u16).to_le_bytes());
        data[3..3 + text.len()].copy_from_slice(text);
        send(ctx.accounts.book.as_account(), &data[..3 + text.len()])
    }

    /// A string whose bound is the wire format's 65,533 bytes: more than a
    /// call keeps on its stack, so the scribe hands it a buffer.
    #[instruction(2)]
    pub fn describe(ctx: Ctx<Write>, text: &str) -> Result<u64, ProgramError> {
        let mut scratch = [0u8; 80];
        journal::cpi::Describe {
            book: ctx.accounts.book.as_account(),
            text,
        }
        .invoke_in(&mut scratch)
    }

    /// A vector of eight-byte numbers, passed as the wire integers this
    /// handler borrowed. The call copies them once, into the data.
    #[instruction(3)]
    pub fn tally(
        ctx: Ctx<Write>,
        marks: BoundedSlice<'_, WireU64, 4>,
    ) -> Result<u64, ProgramError> {
        journal::cpi::Tally {
            book: ctx.accounts.book.as_account(),
            marks: marks.as_slice(),
        }
        .invoke()
    }

    /// A vector of bytes.
    #[instruction(4)]
    pub fn tag(ctx: Ctx<Write>, tags: BoundedSlice<'_, u8, 6>) -> Result<u64, ProgramError> {
        journal::cpi::Tag {
            book: ctx.accounts.book.as_account(),
            tags: tags.as_slice(),
        }
        .invoke()
    }

    /// Two values that may be absent, as `Option`s on both sides.
    #[instruction(5)]
    pub fn pace(
        ctx: Ctx<Write>,
        every: Option<u64>,
        keeper: Option<Address>,
    ) -> Result<u64, ProgramError> {
        journal::cpi::Pace {
            book: ctx.accounts.book.as_account(),
            every,
            keeper,
        }
        .invoke()
    }

    /// A fixed argument, then every byte that is left. The data has no
    /// longest length, so the scribe hands the call a buffer.
    #[instruction(6)]
    pub fn append(ctx: Ctx<Write>, page: u16, body: &[u8]) -> Result<u64, ProgramError> {
        let mut scratch = [0u8; journal::APPEND_DATA_LEN + BODY_ROOM];
        journal::cpi::Append {
            book: ctx.accounts.book.as_account(),
            page,
            body,
        }
        .invoke_in(&mut scratch)
    }

    /// The same call with the data written by hand.
    #[instruction(7)]
    pub fn append_by_hand(ctx: Ctx<Write>, page: u16, body: &[u8]) -> Result<u64, ProgramError> {
        require!(
            body.len() <= BODY_ROOM,
            ProgramError::InvalidInstructionData
        );
        let mut data = [0u8; journal::APPEND_DATA_LEN + BODY_ROOM];
        data[..1].copy_from_slice(&journal::APPEND_DISCRIMINATOR);
        data[1..3].copy_from_slice(&page.to_le_bytes());
        data[3..3 + body.len()].copy_from_slice(body);
        send(ctx.accounts.book.as_account(), &data[..3 + body.len()])
    }

    /// Every form in one instruction.
    #[instruction(8)]
    pub fn entry(
        ctx: Ctx<Write>,
        page: u16,
        limit: Option<u64>,
        title: BoundedStr<'_, 24>,
        marks: BoundedSlice<'_, WireU64, 4>,
        body: &[u8],
    ) -> Result<u64, ProgramError> {
        let mut scratch = [0u8; journal::ENTRY_DATA_LEN + BODY_ROOM];
        journal::cpi::Entry {
            book: ctx.accounts.book.as_account(),
            page,
            limit,
            title: title.as_str(),
            marks: marks.as_slice(),
            body,
        }
        .invoke_in(&mut scratch)
    }

    /// A string the journal bounds at 1,000 bytes. The data can be 1,003
    /// bytes, and the call still keeps the buffer.
    #[instruction(9)]
    pub fn chapter(ctx: Ctx<Write>, text: &str) -> Result<u64, ProgramError> {
        journal::cpi::Chapter {
            book: ctx.accounts.book.as_account(),
            text,
        }
        .invoke()
    }
}

hopper::program_manifest! {
    program = scribe,
    layouts = [],
}
