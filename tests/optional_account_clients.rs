#![cfg(feature = "proc-macros")]

//! An account a call may leave out, in every client.
//!
//! A tombola at a village fete. Whoever keeps the drum turns it and draws
//! a ticket. Sometimes a steward stands by and signs for the draw.
//! Sometimes the ticket wins and the prize table is written. Sometimes the
//! buyer kept the counterfoil. None of the three has to be there.
//!
//! An account that is left out goes on the wire as the program's own
//! address, read-only and unsigned. A caller should not have to know that.
//! It says `None`, `null` or `NULL`, and the client writes the rest.

use hopper::hopper_schema::codama::ManifestJson;
use hopper::ix::Built;
use hopper::layout::{write_header, HEADER_LEN};
use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm};

/// The drum the tickets are drawn from.
#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 71, version = 1)]
pub struct Drum {
    /// Who keeps the drum.
    pub keeper: Address,
    /// Tickets drawn so far.
    pub drawn: WireU32,
    /// The last ticket drawn.
    pub last: WireU32,
    /// Who was there for the last draw: the steward is bit 0, the prize
    /// table bit 1, the counterfoil bit 2. After a claim, bit 3 says the
    /// winner handed the stub in.
    pub there: u8,
}

#[derive(Accounts)]
#[instruction(ticket: u32)]
pub struct Draw<'info> {
    /// Whoever keeps the drum.
    pub keeper: Signer<'info>,
    #[account(mut, has_one = keeper)]
    pub drum: StateMut<'info, Drum>,
    /// A steward who signs for the draw, when one stands by.
    pub steward: Option<Signer<'info>>,
    /// The prize table, written when the ticket wins.
    #[account(mut)]
    pub table: Option<UncheckedAccount<'info>>,
    /// The counterfoil of the ticket, when the buyer kept it.
    #[account(seeds = [b"foil", drum, &ticket.to_le_bytes()], bump)]
    pub foil: Option<UncheckedAccount<'info>>,
    /// The tally the draw is counted on: the steward's, or the fete's own
    /// when no steward stands by.
    #[account(seeds = [b"tally", steward], bump)]
    pub tally: UncheckedAccount<'info>,
}

/// A prize is claimed. The winner hands in the stub of the ticket when
/// they still have it.
#[derive(Accounts)]
pub struct Claim<'info> {
    /// Whoever keeps the drum.
    pub keeper: Signer<'info>,
    #[account(mut, has_one = keeper)]
    pub drum: StateMut<'info, Drum>,
    /// The stub of the winning ticket. It is at an address the drum
    /// gives it, and it may be lost.
    #[account(seeds = [b"stub", drum], bump)]
    pub stub: Option<UncheckedAccount<'info>>,
    /// The page of the prize book the claim goes on: the stub's, or the
    /// fete's own when the stub is lost.
    #[account(seeds = [b"page", stub], bump)]
    pub page: UncheckedAccount<'info>,
}

#[hopper::program(entrypoint = false)]
pub mod tombola {
    use super::*;

    /// Draw one ticket and note who was there.
    #[instruction(0, ctx_args = 1)]
    pub fn draw(ctx: Ctx<Draw>, ticket: u32) -> ProgramResult {
        let there = u8::from(ctx.accounts.steward.is_some())
            | u8::from(ctx.accounts.table.is_some()) << 1
            | u8::from(ctx.accounts.foil.is_some()) << 2;
        let drum = &mut ctx.accounts.drum;
        let drawn = drum.drawn.get();
        drum.drawn.set(drawn + 1);
        drum.last.set(ticket);
        drum.there = there;
        Ok(())
    }

    /// Claim the prize and note whether the stub was handed in.
    #[instruction(1)]
    pub fn claim(ctx: Ctx<Claim>) -> ProgramResult {
        let handed_in = ctx.accounts.stub.is_some();
        ctx.accounts.drum.there = u8::from(handed_in) << 3;
        Ok(())
    }
}

hopper::program_manifest! {
    program = tombola,
    name = "tombola",
    version = "0.1.0",
    layouts = [Drum],
}

const PROGRAM: Address = Address::new_from_array([9; 32]);
const SYSTEM: Address = Address::new_from_array([0; 32]);
const KEEPER: Address = Address::new_from_array([1; 32]);
const STEWARD: Address = Address::new_from_array([2; 32]);
const TABLE: Address = Address::new_from_array([3; 32]);
const DRUM: Address = Address::new_from_array([0x40; 32]);
const BODY: usize = HEADER_LEN;
const TICKET: u32 = 317;

const STEWARD_THERE: u8 = 1;
const TABLE_THERE: u8 = 2;
const FOIL_THERE: u8 = 4;
const STUB_THERE: u8 = 8;

fn foil() -> Address {
    DrawKeys::find_foil(&PROGRAM, &DRUM, TICKET).0
}

/// The tally of a steward, or of the fete when `steward` is the program.
fn tally(steward: Address) -> Address {
    DrawKeys::find_tally(&PROGRAM, &steward).0
}

fn stub() -> Address {
    ClaimKeys::find_stub(&PROGRAM, &DRUM).0
}

/// The page of a stub, or of the fete when `stub` is the program.
fn page(stub: Address) -> Address {
    ClaimKeys::find_page(&PROGRAM, &stub).0
}

fn fete() -> std::vec::Vec<AccountFixture> {
    let plain = |address: Address| AccountFixture::new(address, SYSTEM, 1, 0);
    let mut data = vec![0u8; Drum::LEN];
    write_header(&mut data, Drum::DISC, Drum::VERSION, &Drum::LAYOUT_ID).unwrap();
    data[BODY..BODY + 32].copy_from_slice(KEEPER.as_array());
    vec![
        plain(PROGRAM),
        plain(KEEPER),
        plain(STEWARD),
        plain(TABLE),
        plain(foil()),
        plain(tally(STEWARD)),
        plain(tally(PROGRAM)),
        plain(stub()),
        plain(page(stub())),
        plain(page(PROGRAM)),
        AccountFixture::with_data(DRUM, PROGRAM, 1_000_000, data),
    ]
}

fn drive<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    tombola::process_instruction(&mut Context::new(program_id, accounts, instruction_data))
}

fn run<const A: usize, const D: usize>(instruction: &Built<A, D>) -> hopper_svm::ProcessResult {
    HopperSvm::new().process_built(instruction, &fete(), drive)
}

/// Who the program found there after a run.
fn there(result: &hopper_svm::ProcessResult) -> u8 {
    result
        .resulting_accounts
        .iter()
        .find(|account| account.address == DRUM)
        .expect("the drum was passed")
        .data[BODY + 40]
}

/// The program's own builder, with the three that `who` names.
fn draw(who: u8) -> Built<6, 5> {
    let steward = (who & STEWARD_THERE != 0).then_some(STEWARD);
    let keys = DrawKeys {
        keeper: KEEPER,
        drum: DRUM,
        steward,
        table: (who & TABLE_THERE != 0).then_some(TABLE),
        foil: (who & FOIL_THERE != 0).then_some(foil()),
        tally: tally(steward.unwrap_or(PROGRAM)),
    };
    tombola::ix::draw(&PROGRAM, keys, TICKET)
}

/// The program's own builder for a claim, with the stub or without, on
/// the page given.
fn claim(handed_in: bool, page: Address) -> Built<4, 1> {
    let keys = ClaimKeys {
        keeper: KEEPER,
        drum: DRUM,
        stub: handed_in.then_some(stub()),
        page,
    };
    tombola::ix::claim(&PROGRAM, keys)
}

fn manifest_json() -> serde_json::Value {
    serde_json::from_str(&ManifestJson(program_manifest()).to_string()).unwrap()
}

#[test]
fn the_program_takes_each_of_the_three_or_not() {
    for who in 0..8 {
        let built = draw(who);
        let result = run(&built);
        assert_eq!(result.program_result, Ok(()), "who {who}: {result:?}");
        assert_eq!(there(&result), who);

        // An account left out is the program, and asks for nothing.
        let metas = built.accounts();
        for (at, bit) in [(2, STEWARD_THERE), (3, TABLE_THERE), (4, FOIL_THERE)] {
            if who & bit == 0 {
                assert_eq!(metas[at].address, PROGRAM);
                assert!(!metas[at].is_signer && !metas[at].is_writable);
            }
        }
        assert_eq!(metas[2].is_signer, who & STEWARD_THERE != 0);
        assert_eq!(metas[3].is_writable, who & TABLE_THERE != 0);
    }
}

#[test]
fn the_manifest_says_which_accounts_may_be_left_out() {
    let manifest = manifest_json();
    let rows = manifest["contexts"][0]["accounts"].as_array().unwrap();
    let optional: std::vec::Vec<(&str, bool)> = rows
        .iter()
        .map(|row| {
            (
                row["name"].as_str().unwrap(),
                row["optional"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        optional,
        [
            ("keeper", false),
            ("drum", false),
            ("steward", true),
            ("table", true),
            ("foil", true),
            ("tally", false),
        ]
    );
}

/// A caller that builds from the manifest leaves an account out by name,
/// and gets what the program's own builder wrote.
#[test]
fn a_builder_working_from_the_manifest_leaves_them_out_by_name() {
    use hopper_sdk::builder::InstructionBuilder;

    const TICKET_BYTES: [u8; 4] = TICKET.to_le_bytes();
    let manifest = program_manifest();
    let key = |address: Address| *address.as_array();
    for who in 0..8 {
        let mut builder = InstructionBuilder::new(manifest, key(PROGRAM), "draw")
            .unwrap()
            .arg(&TICKET_BYTES)
            .named("keeper", key(KEEPER))
            .named("drum", key(DRUM));
        builder = if who & STEWARD_THERE != 0 {
            builder.named("steward", key(STEWARD))
        } else {
            builder.absent("steward")
        };
        builder = if who & TABLE_THERE != 0 {
            builder.named("table", key(TABLE))
        } else {
            builder.absent("table")
        };
        // The counterfoil is derived when nothing is said about it.
        if who & FOIL_THERE == 0 {
            builder = builder.absent("foil");
        }
        let built = builder.build().unwrap();

        let own = draw(who);
        assert_eq!(built.data, own.data());
        let built: std::vec::Vec<_> = built
            .accounts
            .iter()
            .map(|meta| (meta.pubkey, meta.is_signer, meta.is_writable))
            .collect();
        let own: std::vec::Vec<_> = own
            .accounts()
            .iter()
            .map(|meta| (key(meta.address), meta.is_signer, meta.is_writable))
            .collect();
        assert_eq!(built, own, "who {who}");
    }
}

/// The page is seeded by the stub, and the stub is itself derived and may
/// be left out. Left out, the stub's slot holds the program's address, and
/// that is the seed the program reads: the claim goes on the fete's page.
/// The page of the stub's own address is refused then, though a client
/// that derives the stub knows that address whether it is passed or not.
#[test]
fn a_seed_names_a_derived_account_that_is_left_out() {
    let handed_in = run(&claim(true, page(stub())));
    assert_eq!(handed_in.program_result, Ok(()), "{handed_in:?}");
    assert_eq!(there(&handed_in), STUB_THERE);

    let lost = claim(false, page(PROGRAM));
    assert_eq!(lost.accounts()[2].address, PROGRAM);
    let result = run(&lost);
    assert_eq!(result.program_result, Ok(()), "{result:?}");
    assert_eq!(there(&result), 0);

    // The stub is lost, and the page is still the stub's.
    let wrong = run(&claim(false, page(stub())));
    assert!(wrong.program_result.is_err(), "{wrong:?}");
    // The stub is handed in, and the page is the fete's.
    let wrong = run(&claim(true, page(PROGRAM)));
    assert!(wrong.program_result.is_err(), "{wrong:?}");
}

/// A builder working from the manifest derives the stub and the page, and
/// the page of a stub left out is the fete's.
#[test]
fn a_builder_working_from_the_manifest_seeds_the_page_either_way() {
    use hopper_sdk::builder::InstructionBuilder;

    let manifest = program_manifest();
    let key = |address: Address| *address.as_array();
    for handed_in in [true, false] {
        let mut builder = InstructionBuilder::new(manifest, key(PROGRAM), "claim")
            .unwrap()
            .named("keeper", key(KEEPER))
            .named("drum", key(DRUM));
        if !handed_in {
            builder = builder.absent("stub");
        }
        let built = builder.build().unwrap();
        let own = claim(handed_in, page(if handed_in { stub() } else { PROGRAM }));
        assert_eq!(built.data, own.data());
        let built: std::vec::Vec<_> = built
            .accounts
            .iter()
            .map(|meta| (meta.pubkey, meta.is_signer, meta.is_writable))
            .collect();
        let own: std::vec::Vec<_> = own
            .accounts()
            .iter()
            .map(|meta| (key(meta.address), meta.is_signer, meta.is_writable))
            .collect();
        assert_eq!(built, own, "handed in: {handed_in}");
    }
}

/// The clients that derive the stub seed the page with it only when it is
/// passed.
#[test]
fn a_client_that_derives_seeds_from_what_is_on_the_wire() {
    use hopper::hopper_schema::clientgen::KtClientGen;
    use hopper::hopper_schema::python_client::PyClientGen;
    use hopper::hopper_schema::rust_client::RsClientGen;

    let manifest = program_manifest();
    let has = |client: &str, text: &str| assert!(client.contains(text), "{text}\n{client}");

    let rust = RsClientGen(manifest).to_string();
    has(&rust, "    pub stub: bool,\n");
    has(
        &rust,
        "        &[&b\"page\"[..], (if accounts.stub { &stub } else { program_id }).as_ref()],\n",
    );

    let kotlin = KtClientGen(manifest).to_string();
    has(&kotlin, "    val stub: Boolean = true,\n");
    has(
        &kotlin,
        "            PublicKey(\"page\".toByteArray(Charsets.UTF_8)),\n            \
         if (accounts.stub) stub else programId\n",
    );

    // Python reads the mapping: `True` derives the stub, and a stub left
    // out is the program's address wherever a seed names it.
    let python = PyClientGen(manifest).to_string();
    has(
        &python,
        "    (\"page\", {\"writable\": False, \"signer\": False, \"layout\": \"\", \"seeds\": \
         ((\"bytes\", b\"page\"), (\"account\", \"stub\"),)}),\n",
    );
    has(
        &python,
        "    left_out = flags.get(\"optional\") and passed is None\n",
    );
}

/// Each client lets its caller say an account is left out, and writes the
/// program's address for it, unsigned and read-only.
#[test]
fn every_client_lets_a_caller_leave_one_out() {
    use hopper::hopper_schema::c_client::CClientGen;
    use hopper::hopper_schema::clientgen::{KtClientGen, TsClientGen};
    use hopper::hopper_schema::python_client::PyClientGen;
    use hopper::hopper_schema::rust_client::RsClientGen;

    let manifest = program_manifest();
    let has = |client: &str, text: &str| assert!(client.contains(text), "{text}\n{client}");

    // Rust: an `Option`, and a flag for the one the builder derives.
    let rust = RsClientGen(manifest).to_string();
    has(&rust, "    pub steward: Option<Pubkey>,\n");
    has(&rust, "    pub table: Option<Pubkey>,\n");
    has(&rust, "    pub foil: bool,\n");
    has(
        &rust,
        "        match accounts.steward {\n            Some(key) => \
         AccountMeta::new_readonly(key, true),\n            None => \
         AccountMeta::new_readonly(*program_id, false),\n        },\n",
    );
    has(
        &rust,
        "        match accounts.table {\n            Some(key) => AccountMeta::new(key, false),\n",
    );
    has(
        &rust,
        "        if accounts.foil {\n            AccountMeta::new_readonly(foil, false)\n",
    );
    // The tally is the steward's, or the fete's own.
    has(
        &rust,
        "accounts.steward.as_ref().unwrap_or(program_id).as_ref()",
    );

    // C: a pointer, and the metas function is handed the program id.
    let c = CClientGen(manifest).to_string();
    has(
        &c,
        "    const HopperPubkey *steward; /* NULL leaves it out */\n",
    );
    has(
        &c,
        "hopper_draw_account_metas(const HopperDrawAccounts *accounts, const HopperPubkey \
         *program_id, HopperAccountMeta out[HOPPER_DRAW_ACCOUNT_COUNT])",
    );
    has(
        &c,
        "    if (accounts->table != NULL) {\n        out[3].pubkey = *accounts->table;\n        \
         out[3].is_signer = false;\n        out[3].is_writable = true;\n    } else {\n        \
         out[3].pubkey = *program_id;\n        out[3].is_signer = false;\n        \
         out[3].is_writable = false;\n    }\n",
    );

    // Python: the row says so, and `account_metas` reads it.
    let python = PyClientGen(manifest).to_string();
    has(
        &python,
        "    (\"steward\", {\"writable\": False, \"signer\": True, \"layout\": \"\", \"optional\": \
         True}),\n",
    );
    has(
        &python,
        "        if flags.get(\"optional\") and accounts.get(name) is None:\n",
    );
    // It derives what the Rust and Kotlin builders derive, from the seeds
    // in the row: the counterfoil when asked, the tally when left out.
    has(
        &python,
        "    (\"foil\", {\"writable\": False, \"signer\": False, \"layout\": \"\", \"optional\": True, \
         \"seeds\": ((\"bytes\", b\"foil\"), (\"account\", \"drum\"), (\"arg\", \"ticket\", 4, \
         \"little\", False),)}),\n",
    );
    has(
        &python,
        "    (\"tally\", {\"writable\": False, \"signer\": False, \"layout\": \"\", \"seeds\": \
         ((\"bytes\", b\"tally\"), (\"account\", \"steward\"),)}),\n",
    );
    has(&python, "def find_program_address(seeds, program_id):\n");

    // Kotlin: nullable, and a flag that says yes unless told otherwise.
    let kotlin = KtClientGen(manifest).to_string();
    has(&kotlin, "    val steward: PublicKey? = null,\n");
    has(&kotlin, "    val foil: Boolean = true,\n");
    has(
        &kotlin,
        "        accounts.steward?.let { AccountMeta(it, signer = true, writable = false) } ?: \
         AccountMeta(programId, signer = false, writable = false),\n",
    );
    has(&kotlin, "(accounts.steward ?: programId)");

    // web3.js already asked this way.
    let web3 = TsClientGen(manifest).to_string();
    has(&web3, "  steward?: PublicKey | null;\n");
    has(&web3, "  table?: PublicKey | null;\n");
}
