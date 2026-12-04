//! Instruction builders, end to end.
//!
//! `#[program]` writes one function per handler into a module named `ix`,
//! and `#[derive(Accounts)]` writes a `<Context>Keys` struct for each
//! context. A test names addresses and passes the handler's own arguments;
//! the account order, the signer and writable flags, the discriminator and
//! the argument bytes all come from what the program declares.
//!
//! Every test here builds an instruction that way and hands it to the
//! program's dispatcher, so what a builder writes is checked against what
//! the dispatcher reads, not against a second copy of the encoding.

#![cfg(feature = "proc-macros")]

use hopper::ix::{Built, IxKeys, Meta};
use hopper::layout::{write_header, HEADER_LEN};
use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm, ProcessResult};

#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 41, version = 1)]
pub struct Shelf {
    pub count: WireU64,
    pub noted: WireU64,
    pub flags: u8,
}

#[hopper::args]
#[repr(C)]
pub struct Batch {
    pub lot: WireU32,
    pub units: WireU64,
}

const SHELF: &[u8] = b"shelf";

/// A signer, a derived account held for writing, and a program account.
#[derive(Accounts)]
#[instruction(aisle: u16, bump: u8)]
pub struct Stock<'info> {
    #[account(mut)]
    pub clerk: Signer<'info>,
    #[account(seeds = [SHELF, clerk, &aisle.to_le_bytes()], bump = bump)]
    pub shelf: StateMut<'info, Shelf>,
    pub system_program: Program<'info, System>,
}

/// An account the context creates at an address with a keypair behind it.
#[derive(Accounts)]
pub struct Open<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    #[account(init, payer = payer, space = Shelf::LEN)]
    pub shelf: InitAccount<'info, Shelf>,
    pub system_program: Program<'info, System>,
}

/// An account that may be left out.
#[derive(Accounts)]
pub struct Label<'info> {
    pub clerk: Signer<'info>,
    #[account(mut)]
    pub shelf: Account<'info, Shelf>,
    #[account(mut)]
    pub ledger: Option<Account<'info, Shelf>>,
}

#[derive(Accounts)]
pub struct Counted<'info> {
    pub clerk: Signer<'info>,
    #[account(mut)]
    pub shelf: Account<'info, Shelf>,
}

/// A nested context, and an account after it.
#[derive(Accounts)]
pub struct Audit<'info> {
    pub auditor: Signer<'info>,
    #[composite]
    pub counted: Counted<'info>,
    pub witness: UncheckedAccount<'info>,
}

/// The two accounts a self-CPI event needs are appended by the option.
#[hopper::context(event_cpi)]
pub struct Announce<'info> {
    pub clerk: Signer<'info>,
}

std::thread_local! {
    /// What the handlers saw, for the tests to read back.
    static SEEN: std::cell::RefCell<std::vec::Vec<std::string::String>> =
        const { std::cell::RefCell::new(std::vec::Vec::new()) };
}

fn saw(line: std::string::String) {
    SEEN.with(|seen| seen.borrow_mut().push(line));
}

fn seen() -> std::vec::Vec<std::string::String> {
    SEEN.with(|seen| core::mem::take(&mut *seen.borrow_mut()))
}

#[program(entrypoint = false)]
mod shop {
    use super::*;

    /// Fixed arguments, two of them the context's, and an optional one.
    #[instruction(0)]
    pub fn stock(
        ctx: Ctx<Stock>,
        aisle: u16,
        bump: u8,
        units: u64,
        note: Option<u64>,
    ) -> ProgramResult {
        ctx.accounts.shelf.count.checked_add_assign(units)?;
        if let Some(note) = note {
            ctx.accounts.shelf.noted = WireU64::new(note);
        }
        saw(std::format!("stock {aisle} {bump} {units} {note:?}"));
        Ok(())
    }

    #[instruction(1)]
    pub fn open(_ctx: Ctx<Open>) -> ProgramResult {
        Ok(())
    }

    /// A bounded string, an optional flag and a string with no bound of
    /// its own, all borrowed from the instruction data.
    #[instruction(2)]
    pub fn label(
        ctx: Ctx<Label>,
        tag: BoundedStr<'_, 8>,
        flag: Option<bool>,
        text: &str,
    ) -> ProgramResult {
        let data = ctx.instruction_data();
        // An empty string at the end of the data starts where the data ends.
        let range = data.as_ptr_range();
        let inside = |s: &str| range.start <= s.as_ptr() && s.as_ptr() <= range.end;
        saw(std::format!(
            "label {} {flag:?} {text} ledger={} borrowed={}",
            tag.as_str(),
            ctx.accounts.ledger.is_some(),
            inside(tag.as_str()) && inside(text),
        ));
        ctx.accounts.shelf.load_mut()?.flags = text.len() as u8;
        Ok(())
    }

    /// A borrowed layout, then whatever bytes are left.
    #[instruction(discriminator = [3, 9])]
    pub fn bulk(_ctx: Ctx<Counted>, batch: &Batch, rest: &[u8]) -> ProgramResult {
        saw(std::format!(
            "bulk {} {} {:?}",
            batch.lot.get(),
            batch.units.get(),
            rest
        ));
        Ok(())
    }

    /// Accounts after the context's own.
    #[instruction(4)]
    #[remaining_accounts(max = 2)]
    pub fn audit(ctx: Ctx<Audit>, sample: [u8; 3]) -> ProgramResult {
        saw(std::format!(
            "audit {:?} extra={}",
            sample,
            ctx.remaining_accounts().len()
        ));
        Ok(())
    }

    #[instruction(5)]
    pub fn announce(_ctx: Ctx<Announce>, round: u32) -> ProgramResult {
        saw(std::format!("announce {round}"));
        Ok(())
    }
}

const PROGRAM_ID: Address = Address::new([9; 32]);
const SYSTEM: Address = Address::new([0; 32]);
const CLERK: Address = Address::new([1; 32]);
const PLAIN_SHELF: Address = Address::new([2; 32]);
const LEDGER: Address = Address::new([3; 32]);
const AUDITOR: Address = Address::new([4; 32]);
const WITNESS: Address = Address::new([5; 32]);
const BODY: usize = HEADER_LEN;

fn drive<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    shop::process_instruction(&mut Context::new(program_id, accounts, instruction_data))
}

fn shelf_at(address: Address) -> AccountFixture {
    let mut data = vec![0u8; Shelf::LEN];
    write_header(&mut data, Shelf::DISC, Shelf::VERSION, &Shelf::LAYOUT_ID).unwrap();
    AccountFixture::with_data(address, PROGRAM_ID, 1_000_000, data)
}

/// The accounts a test may name, in no particular order and with no
/// privileges set: the built instruction decides both.
fn pool(extra: &[AccountFixture]) -> std::vec::Vec<AccountFixture> {
    let mut accounts = vec![
        shelf_at(LEDGER),
        AccountFixture::new(WITNESS, SYSTEM, 1, 0),
        AccountFixture::new(AUDITOR, SYSTEM, 1, 0),
        shelf_at(PLAIN_SHELF),
        AccountFixture::new(CLERK, SYSTEM, 1_000_000, 0),
    ];
    accounts.extend_from_slice(extra);
    accounts
}

fn run<const A: usize, const D: usize>(
    instruction: &Built<A, D>,
    extra: &[AccountFixture],
) -> ProcessResult {
    HopperSvm::new().process_built(instruction, &pool(extra), drive)
}

fn word(result: &ProcessResult, account: usize, offset: usize) -> u64 {
    let data = &result.resulting_accounts[account].data;
    u64::from_le_bytes(data[BODY + offset..BODY + offset + 8].try_into().unwrap())
}

#[test]
fn a_built_instruction_runs_as_the_handler_declares_it() {
    let aisle = 0x0102u16;
    // The context's own seed list, evaluated for these inputs.
    let (shelf, bump) = StockKeys::find_shelf(&PROGRAM_ID, &CLERK, aisle);
    assert_eq!(
        (shelf, bump),
        hopper::pda::find_program_address(
            &[SHELF, CLERK.as_array(), &aisle.to_le_bytes()],
            &PROGRAM_ID
        )
    );

    let keys = StockKeys {
        clerk: CLERK,
        shelf,
    };
    // Three accounts, and one byte of discriminator with 2 + 1 + 8 + 9
    // bytes of arguments: the room is the handler's signature.
    let stock: Built<3, 21> = shop::ix::stock(&PROGRAM_ID, keys, aisle, bump, 500, Some(7));

    // The program account is not a key: its address is the type's.
    assert_eq!(
        stock.accounts(),
        &[
            Meta::new(CLERK, true, true),
            Meta::new(shelf, false, true),
            Meta::readonly(SYSTEM),
        ]
    );
    assert_eq!(stock.data().len(), 21);
    assert_eq!(stock.data()[0], 0);

    let result = run(&stock, &[shelf_at(shelf)]);
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(seen(), [std::format!("stock 258 {bump} 500 Some(7)")]);
    assert_eq!((word(&result, 1, 0), word(&result, 1, 8)), (500, 7));

    // Absent takes the same bytes, so nothing else moves.
    let absent = shop::ix::stock(&PROGRAM_ID, keys, aisle, bump, 3, None);
    assert_eq!(absent.data().len(), 21);
    assert_eq!(absent.data()[12..], [0; 9]);
    let result = run(&absent, &[shelf_at(shelf)]);
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(seen(), [std::format!("stock 258 {bump} 3 None")]);
    assert_eq!((word(&result, 1, 0), word(&result, 1, 8)), (3, 0));
}

#[test]
fn a_test_can_still_send_what_the_builder_would_not() {
    let (shelf, bump) = StockKeys::find_shelf(&PROGRAM_ID, &CLERK, 1);
    let keys = StockKeys {
        clerk: CLERK,
        shelf,
    };
    let good = shop::ix::stock(&PROGRAM_ID, keys, 1, bump, 5, None);

    // A signature missing.
    let mut unsigned = good.clone();
    unsigned.accounts_mut()[0].is_signer = false;
    assert_eq!(
        run(&unsigned, &[shelf_at(shelf)]).program_result,
        Err(ProgramError::MissingRequiredSignature)
    );

    // An absent value with a byte left set under it.
    let mut padded = good.clone();
    *padded.data_mut().last_mut().unwrap() = 1;
    assert_eq!(
        run(&padded, &[shelf_at(shelf)]).program_result,
        Err(ProgramError::InvalidInstructionData)
    );

    // A tag that is neither absent nor present.
    let mut tagged = good.clone();
    tagged.data_mut()[12] = 2;
    assert_eq!(
        run(&tagged, &[shelf_at(shelf)]).program_result,
        Err(ProgramError::InvalidInstructionData)
    );

    // The shelf of another aisle.
    let (other, _) = StockKeys::find_shelf(&PROGRAM_ID, &CLERK, 2);
    let wrong = shop::ix::stock(
        &PROGRAM_ID,
        StockKeys {
            clerk: CLERK,
            shelf: other,
        },
        1,
        bump,
        5,
        None,
    );
    assert!(run(&wrong, &[shelf_at(other)]).program_result.is_err());
    assert!(seen().is_empty());

    assert_eq!(run(&good, &[shelf_at(shelf)]).program_result, Ok(()));
}

#[test]
fn an_account_created_at_a_keypair_signs() {
    let shelf = Address::new([0x51; 32]);
    let open = shop::ix::open(
        &PROGRAM_ID,
        OpenKeys {
            payer: CLERK,
            shelf,
        },
    );
    assert_eq!(
        open.accounts(),
        &[
            Meta::new(CLERK, true, true),
            // The System program refuses to create an account that does
            // not sign, and only a derived address signs from inside.
            Meta::new(shelf, true, true),
            Meta::readonly(SYSTEM),
        ]
    );
    assert_eq!(open.data(), &[1]);

    // The published schema says the same, so generated clients do too.
    let published = Open::SCHEMA_METADATA.accounts;
    assert!(published[1].signer && published[1].writable);
    assert!(!published[2].signer);
    // A derived account the context holds does not sign.
    assert!(!Stock::SCHEMA_METADATA.accounts[1].signer);
}

#[test]
fn strings_are_built_into_the_room_the_caller_names() {
    let keys = LabelKeys {
        clerk: CLERK,
        shelf: PLAIN_SHELF,
        ledger: Some(LEDGER),
    };
    let tag = BoundedStr::<8>::new("fragile").unwrap();
    let label = shop::ix::label::<64>(&PROGRAM_ID, keys, tag, Some(true), "top shelf").unwrap();

    assert_eq!(
        label.accounts(),
        &[
            Meta::new(CLERK, true, false),
            Meta::new(PLAIN_SHELF, false, true),
            Meta::new(LEDGER, false, true),
        ]
    );
    // 1 + (2 + 7) + 2 + (2 + 9)
    assert_eq!(label.data().len(), 23);
    let result = run(&label, &[]);
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(
        seen(),
        ["label fragile Some(true) top shelf ledger=true borrowed=true"]
    );
    assert_eq!(result.resulting_accounts[1].data[BODY + 16], 9);

    // `None` puts the program's own id where the account would be, with
    // no privileges, which is how an absent account is passed.
    let without = LabelKeys {
        ledger: None,
        ..keys
    };
    let label = shop::ix::label::<64>(&PROGRAM_ID, without, tag, None, "").unwrap();
    assert_eq!(label.accounts()[2], Meta::readonly(PROGRAM_ID));
    assert_eq!(run(&label, &[]).program_result, Ok(()));
    assert_eq!(seen(), ["label fragile None  ledger=false borrowed=true"]);

    // Text that does not fit the room is refused when it is built.
    assert_eq!(
        shop::ix::label::<16>(&PROGRAM_ID, keys, tag, None, "top shelf").err(),
        Some(ProgramError::InvalidInstructionData)
    );
    // A bounded string cannot be made longer than its bound.
    assert!(BoundedStr::<8>::new("too long!").is_err());
}

#[test]
fn a_borrowed_layout_and_the_bytes_after_it() {
    let keys = CountedKeys {
        clerk: CLERK,
        shelf: PLAIN_SHELF,
    };
    let batch = Batch {
        lot: WireU32::new(77),
        units: WireU64::new(1_000),
    };
    let bulk = shop::ix::bulk::<32>(&PROGRAM_ID, keys, &batch, &[4, 5, 6]).unwrap();
    assert_eq!(&bulk.data()[..2], &[3, 9]);
    assert_eq!(bulk.data().len(), 2 + Batch::PACKED_SIZE + 3);
    assert_eq!(run(&bulk, &[]).program_result, Ok(()));
    assert_eq!(seen(), ["bulk 77 1000 [4, 5, 6]"]);
}

#[test]
fn nested_keys_flatten_and_remaining_accounts_follow() {
    let keys = AuditKeys {
        auditor: AUDITOR,
        counted: CountedKeys {
            clerk: CLERK,
            shelf: PLAIN_SHELF,
        },
        witness: WITNESS,
    };
    assert_eq!(<AuditKeys as IxKeys>::COUNT, 4);
    let audit = shop::ix::audit(&PROGRAM_ID, keys, [7, 8, 9]);
    assert_eq!(
        audit.accounts(),
        &[
            Meta::new(AUDITOR, true, false),
            Meta::new(CLERK, true, false),
            Meta::new(PLAIN_SHELF, false, true),
            Meta::readonly(WITNESS),
        ]
    );
    assert_eq!(run(&audit, &[]).program_result, Ok(()));
    assert_eq!(seen(), ["audit [7, 8, 9] extra=0"]);

    // The handler declares room for two more accounts, and no more.
    let two = [Meta::readonly(LEDGER), Meta::readonly(SYSTEM)];
    let with_two = audit.clone().with_remaining(&two).unwrap();
    assert_eq!(with_two.accounts().len(), 6);
    assert_eq!(run(&with_two, &[]).program_result, Ok(()));
    assert_eq!(seen(), ["audit [7, 8, 9] extra=2"]);
    assert_eq!(
        with_two.with_remaining(&[Meta::readonly(LEDGER)]).err(),
        Some(ProgramError::NotEnoughAccountKeys)
    );
}

#[test]
fn accounts_the_context_appends_are_filled_in() {
    let announce = shop::ix::announce(&PROGRAM_ID, AnnounceKeys { clerk: CLERK }, 12);
    let (authority, _) = hopper::pda::find_program_address(
        &[hopper::__runtime::cpi_event::EVENT_AUTHORITY_SEED],
        &PROGRAM_ID,
    );
    assert_eq!(
        announce.accounts(),
        &[
            Meta::new(CLERK, true, false),
            Meta::readonly(authority),
            Meta::readonly(PROGRAM_ID),
        ]
    );
    assert_eq!(announce.data(), &[5, 12, 0, 0, 0]);
}

hopper::program_manifest! { program = shop }

/// The manifest row an instruction publishes describes the same bytes the
/// builder wrote: a string is a string and an optional value is one fixed
/// size.
#[test]
fn the_manifest_publishes_what_the_builders_write() {
    let row = |name: &str| {
        PROGRAM_MANIFEST
            .instructions
            .iter()
            .find(|instruction| instruction.name == name)
            .unwrap()
    };
    let stock = row("stock");
    assert_eq!(stock.args[3].name, "note");
    assert_eq!(stock.args[3].size, 9);
    assert_eq!(
        stock.args[3].encoding,
        hopper::hopper_schema::ArgEncoding::Fixed
    );
    assert!(stock.accounts[0].signer && stock.accounts[0].writable);

    let label = row("label");
    assert_eq!(
        label.args[0].encoding,
        hopper::hopper_schema::ArgEncoding::BoundedString { max_len: 8 }
    );
    assert_eq!(label.args[1].size, 2);
    assert_eq!(
        label.args[2].encoding,
        hopper::hopper_schema::ArgEncoding::BoundedString { max_len: 65_533 }
    );

    let open = row("open");
    assert!(open.accounts[1].signer, "a keypair-created account signs");
}
