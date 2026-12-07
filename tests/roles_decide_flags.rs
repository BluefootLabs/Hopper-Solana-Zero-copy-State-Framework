//! What a role needs of an account, the program says for it.
//!
//! A payer is debited. The account a `close` or a `sweep` names is
//! credited. Both are written, and the System program and the runtime
//! refuse the call when they arrive read-only. The macro knows each role
//! from the attribute that names it, so the field itself need not say
//! `mut`: the manifest row and the program's own builder ask for a
//! writable account either way.
//!
//! A cloakroom. A guest hands a coat in and pays for a ticket. A longer
//! stay needs a longer ticket, and the guest pays for the room. Taking the
//! coat back closes the ticket into the guest's account. The tips jar is
//! emptied into the house's. No field here says `mut`.

#![cfg(feature = "proc-macros")]

use hopper::hopper_schema::codama::ManifestJson;
use hopper::ix::Meta;
use hopper::layout::{write_header, HEADER_LEN};
use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm};

#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 58, version = 1)]
pub struct Ticket {
    pub guest: Address,
    pub peg: WireU16,
}

/// A guest hands a coat in. The guest pays for the ticket.
#[derive(Accounts)]
pub struct HandIn<'info> {
    pub guest: Signer<'info>,
    #[account(init, payer = guest, space = Ticket::INIT_SPACE)]
    pub ticket: InitAccount<'info, Ticket>,
    pub system_program: Program<'info, System>,
}

/// A longer stay needs a longer ticket. The guest pays for the room.
#[derive(Accounts)]
pub struct Extend<'info> {
    pub guest: Signer<'info>,
    #[account(
        has_one = guest,
        realloc = Ticket::LEN + NOTE,
        realloc_payer = guest,
        realloc_zero = true
    )]
    pub ticket: Account<'info, Ticket>,
    pub system_program: Program<'info, System>,
}

/// The guest takes the coat back, and the ticket's rent with it.
#[derive(Accounts)]
pub struct TakeBack<'info> {
    pub guest: Signer<'info>,
    #[account(has_one = guest, close = guest)]
    pub ticket: StateMut<'info, Ticket>,
}

/// The tips jar is emptied into the house's account.
#[derive(Accounts)]
pub struct EmptyJar<'info> {
    pub attendant: Signer<'info>,
    #[account(sweep = house)]
    pub jar: UncheckedAccount<'info>,
    pub house: UncheckedAccount<'info>,
}

#[program(entrypoint = false)]
mod cloakroom {
    use super::*;

    #[instruction(0)]
    pub fn hand_in(ctx: Ctx<HandIn>, peg: u16) -> ProgramResult {
        let guest = *ctx.accounts.guest.key();
        let mut ticket = ctx.accounts.ticket.get_mut_after_init()?;
        ticket.guest = guest;
        ticket.peg = WireU16::new(peg);
        Ok(())
    }

    #[instruction(1)]
    pub fn take_back(_ctx: Ctx<TakeBack>) -> ProgramResult {
        Ok(())
    }

    #[instruction(2)]
    pub fn empty_jar(ctx: Ctx<EmptyJar>) -> ProgramResult {
        ctx.sweep_jar()?;
        Ok(())
    }

    #[instruction(3)]
    pub fn extend(ctx: Ctx<Extend>) -> ProgramResult {
        ctx.realloc_ticket()
    }
}

hopper::program_manifest! {
    program = cloakroom,
    name = "cloakroom",
    version = "0.1.0",
    layouts = [Ticket],
}

const PROGRAM: Address = Address::new_from_array([9; 32]);
const SYSTEM: Address = Address::new_from_array([0; 32]);
const GUEST: Address = Address::new_from_array([1; 32]);
const ATTENDANT: Address = Address::new_from_array([2; 32]);
const HOUSE: Address = Address::new_from_array([3; 32]);
const JAR: Address = Address::new_from_array([0x30; 32]);
const TICKET: Address = Address::new_from_array([0x51; 32]);
const PEG: u16 = 44;
/// The bytes a longer stay adds to a ticket.
const NOTE: usize = 16;
const TIPS: u64 = 250_000;
const RENT: u64 = 1_500_000;

fn drive<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    cloakroom::process_instruction(&mut Context::new(program_id, accounts, instruction_data))
}

/// A ticket the guest already holds.
fn held_ticket() -> AccountFixture {
    let mut data = vec![0u8; Ticket::LEN];
    write_header(&mut data, Ticket::DISC, Ticket::VERSION, &Ticket::LAYOUT_ID).unwrap();
    data[HEADER_LEN..HEADER_LEN + 32].copy_from_slice(GUEST.as_array());
    data[HEADER_LEN + 32..HEADER_LEN + 34].copy_from_slice(&PEG.to_le_bytes());
    AccountFixture::with_data(TICKET, PROGRAM, RENT, data)
}

/// The accounts a test may name, with no privileges set. The built
/// instruction decides who signs and what is written.
fn pool(ticket: Option<AccountFixture>) -> std::vec::Vec<AccountFixture> {
    let mut accounts = vec![
        AccountFixture::new(GUEST, SYSTEM, 1_000_000_000, 0),
        AccountFixture::new(ATTENDANT, SYSTEM, 1_000_000, 0),
        AccountFixture::new(HOUSE, SYSTEM, 1_000_000, 0),
        AccountFixture::new(JAR, PROGRAM, TIPS, 0),
        AccountFixture {
            executable: true,
            ..AccountFixture::new(SYSTEM, SYSTEM, 1, 0)
        },
    ];
    accounts.extend(ticket);
    accounts
}

/// The guest pays for the ticket, so the guest is written.
#[test]
fn the_one_who_pays_is_written() {
    let hand_in = cloakroom::ix::hand_in(
        &PROGRAM,
        HandInKeys {
            guest: GUEST,
            ticket: TICKET,
        },
        PEG,
    );
    assert_eq!(
        hand_in.accounts(),
        &[
            Meta::new(GUEST, true, true),
            Meta::new(TICKET, true, true),
            Meta::readonly(SYSTEM),
        ]
    );
    let rows = HandIn::SCHEMA_METADATA.accounts;
    assert!(rows[0].signer && rows[0].writable);

    let result = HopperSvm::new().process_built(&hand_in, &pool(None), drive);
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(result.resulting_accounts[1].owner, PROGRAM);
    assert_eq!(
        &result.resulting_accounts[1].data[HEADER_LEN..HEADER_LEN + 32],
        GUEST.as_array()
    );
    assert!(result.resulting_accounts[0].lamports < 1_000_000_000);
}

/// The guest pays for the ticket's new room, so the guest is written.
#[test]
fn the_one_who_pays_for_room_is_written() {
    let extend = cloakroom::ix::extend(
        &PROGRAM,
        ExtendKeys {
            guest: GUEST,
            ticket: TICKET,
        },
    );
    assert_eq!(
        extend.accounts(),
        &[
            Meta::new(GUEST, true, true),
            Meta::new(TICKET, false, true),
            Meta::readonly(SYSTEM),
        ]
    );
    let rows = Extend::SCHEMA_METADATA.accounts;
    assert!(rows[0].signer && rows[0].writable);

    // A ticket short of the rent its new length needs.
    let short = AccountFixture {
        lamports: 1,
        ..held_ticket()
    };
    let result = HopperSvm::new().process_built(&extend, &pool(Some(short)), drive);
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(result.resulting_accounts[1].data.len(), Ticket::LEN + NOTE);
    let paid = 1_000_000_000 - result.resulting_accounts[0].lamports;
    assert!(paid > 0);
    assert_eq!(result.resulting_accounts[1].lamports, 1 + paid);
}

/// The ticket closes into the guest's account, so the guest is written.
#[test]
fn the_one_a_close_pays_is_written() {
    let take_back = cloakroom::ix::take_back(
        &PROGRAM,
        TakeBackKeys {
            guest: GUEST,
            ticket: TICKET,
        },
    );
    assert_eq!(
        take_back.accounts(),
        &[Meta::new(GUEST, true, true), Meta::new(TICKET, false, true)]
    );
    let rows = TakeBack::SCHEMA_METADATA.accounts;
    assert!(rows[0].signer && rows[0].writable);

    let result = HopperSvm::new().process_built(&take_back, &pool(Some(held_ticket())), drive);
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(result.resulting_accounts[0].lamports, 1_000_000_000 + RENT);
    assert_eq!(result.resulting_accounts[1].lamports, 0);
}

/// The jar is emptied into the house's account, so the house is written.
#[test]
fn the_one_a_sweep_pays_is_written() {
    let empty_jar = cloakroom::ix::empty_jar(
        &PROGRAM,
        EmptyJarKeys {
            attendant: ATTENDANT,
            jar: JAR,
            house: HOUSE,
        },
    );
    assert_eq!(
        empty_jar.accounts(),
        &[
            Meta::new(ATTENDANT, true, false),
            Meta::new(JAR, false, true),
            Meta::new(HOUSE, false, true),
        ]
    );
    let rows = EmptyJar::SCHEMA_METADATA.accounts;
    assert!(!rows[0].writable);
    assert!(rows[1].writable && rows[2].writable);

    let result = HopperSvm::new().process_built(&empty_jar, &pool(None), drive);
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(result.resulting_accounts[1].lamports, 0);
    assert_eq!(result.resulting_accounts[2].lamports, 1_000_000 + TIPS);
}

/// The manifest carries the same flags, so every generated client and a
/// builder working from the manifest ask for the same accounts.
#[test]
fn the_manifest_asks_for_what_each_role_needs() {
    use hopper::hopper_schema::rust_client::RsClientGen;
    use hopper_sdk::builder::InstructionBuilder;

    let json: serde_json::Value =
        serde_json::from_str(&ManifestJson(program_manifest()).to_string()).unwrap();
    let flags = |instruction: &str| -> std::vec::Vec<(std::string::String, bool, bool)> {
        json["instructions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == instruction)
            .unwrap()["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|account| {
                (
                    account["name"].as_str().unwrap().to_string(),
                    account["signer"].as_bool().unwrap(),
                    account["writable"].as_bool().unwrap(),
                )
            })
            .collect()
    };
    let row = |name: &str, signer: bool, writable: bool| (name.to_string(), signer, writable);
    assert_eq!(
        flags("hand_in"),
        [
            row("guest", true, true),
            row("ticket", true, true),
            row("system_program", false, false),
        ]
    );
    assert_eq!(
        flags("take_back"),
        [row("guest", true, true), row("ticket", false, true)]
    );
    assert_eq!(
        flags("empty_jar"),
        [
            row("attendant", true, false),
            row("jar", false, true),
            row("house", false, true),
        ]
    );

    let rust = RsClientGen(program_manifest()).to_string();
    assert!(
        rust.contains(
            "        AccountMeta::new(accounts.jar, false),\n        AccountMeta::new(accounts.house, false),\n"
        ),
        "{rust}"
    );

    // A builder working from the manifest writes what the program's own
    // builder writes, and the program takes it.
    let built = InstructionBuilder::new(program_manifest(), *PROGRAM.as_array(), "take_back")
        .unwrap()
        .named("guest", *GUEST.as_array())
        .named("ticket", *TICKET.as_array())
        .build()
        .unwrap();
    let built: std::vec::Vec<_> = built
        .accounts
        .iter()
        .map(|meta| (meta.pubkey, meta.is_signer, meta.is_writable))
        .collect();
    assert_eq!(
        built,
        [
            (*GUEST.as_array(), true, true),
            (*TICKET.as_array(), false, true),
        ]
    );
}
