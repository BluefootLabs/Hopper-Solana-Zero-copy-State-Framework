#![cfg(feature = "proc-macros")]

//! A name Rust keeps, spelled raw.
//!
//! A rugby club keeps its games on chain, and the game has its own words.
//! There is a `match`, a `ref`, a `try`. A game is played somewhere, which
//! the club's book calls `where`. It is of a `type`, league or cup, it may
//! be the `final`, and there is a `break` at half time. The score is the
//! points `for` and the points against.
//!
//! Rust keeps every one of those, and takes each behind `r#`. The prefix
//! is how the source says it and no part of the name. The manifest, the
//! constants a layout gets and every client call the field `type`.

use hopper::hopper_schema::codama::ManifestJson;
use hopper::ix::Built;
use hopper::layout::{write_header, HEADER_LEN};
use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm};

/// One game.
#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 58, version = 1)]
pub struct Game {
    /// The ground it is played at.
    pub r#where: Address,
    /// Minutes of the break at half time.
    pub r#break: WireU16,
    /// League or cup.
    pub r#type: u8,
    /// Points for the home side.
    pub r#for: u8,
    /// Points against it.
    pub against: u8,
    /// Whether it is the final.
    pub r#final: WireBool,
}

/// The whistle at full time.
#[hopper::event(tag = 0x5a)]
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Whistle {
    pub r#match: Address,
    pub r#for: u8,
    pub against: u8,
}

#[derive(Accounts)]
#[instruction(r#break: u16)]
pub struct Report<'info> {
    /// The referee.
    pub r#ref: Signer<'info>,
    /// The game, at the ground it names.
    #[account(mut, has_one = r#where)]
    pub r#match: StateMut<'info, Game>,
    pub r#where: UncheckedAccount<'info>,
    /// The press box at that ground, one for each length of break.
    #[account(seeds = [b"box", r#where, &r#break.to_le_bytes()], bump)]
    pub r#box: UncheckedAccount<'info>,
}

/// A try the referee sends upstairs, and the side it would be for.
#[derive(AccountGroup)]
pub struct Review<'info> {
    #[account(mut)]
    pub r#match: StateMut<'info, Game>,
    /// The ground, which the game names.
    #[account(address = r#match.r#where)]
    pub r#where: UncheckedAccount<'info>,
}

/// Two tries are looked at together.
#[derive(Accounts)]
pub struct Award<'info> {
    pub r#ref: Signer<'info>,
    pub r#try: [Review<'info>; 2],
}

#[hopper::program(entrypoint = false)]
pub mod rugby_club {
    use super::*;

    /// Write the score down at full time.
    #[instruction(0, ctx_args = 1)]
    pub fn report(
        ctx: Ctx<Report>,
        r#break: u16,
        r#type: u8,
        r#for: u8,
        against: u8,
        r#final: bool,
    ) -> ProgramResult {
        let game = &mut ctx.accounts.r#match;
        game.r#break.set(r#break);
        game.r#type = r#type;
        game.r#for = r#for;
        game.against = against;
        game.r#final = WireBool::new(r#final);
        Ok(())
    }

    /// Give each try under review its five points.
    #[instruction(1)]
    pub fn r#move(ctx: Ctx<Award>, r#for: u8) -> ProgramResult {
        for review in ctx.accounts.r#try.iter_mut() {
            review.r#match.r#for += r#for;
        }
        Ok(())
    }
}

hopper::program_manifest! {
    program = rugby_club,
    name = "rugby_club",
    version = "0.1.0",
    layouts = [Game],
    events = [Whistle],
}

const PROGRAM: Address = Address::new_from_array([9; 32]);
const SYSTEM: Address = Address::new_from_array([0; 32]);
const REFEREE: Address = Address::new_from_array([1; 32]);
const GROUND: Address = Address::new_from_array([2; 32]);
const ELSEWHERE: Address = Address::new_from_array([3; 32]);
const BODY: usize = HEADER_LEN;
const BREAK: u16 = 15;

/// The account of game `n`.
const fn game(n: u8) -> Address {
    Address::new_from_array([0x30 + n; 32])
}

/// A game at the ground, nothing scored.
fn game_at(n: u8) -> AccountFixture {
    let mut data = vec![0u8; Game::LEN];
    write_header(&mut data, Game::DISC, Game::VERSION, &Game::LAYOUT_ID).unwrap();
    data[BODY..BODY + 32].copy_from_slice(GROUND.as_array());
    AccountFixture::with_data(game(n), PROGRAM, 1_000_000, data)
}

fn press_box() -> Address {
    hopper::pda::find_program_address(&[b"box", GROUND.as_array(), &BREAK.to_le_bytes()], &PROGRAM)
        .0
}

fn club() -> std::vec::Vec<AccountFixture> {
    let plain = |address: Address| AccountFixture::new(address, SYSTEM, 1, 0);
    vec![
        plain(REFEREE),
        plain(GROUND),
        plain(ELSEWHERE),
        plain(press_box()),
        plain(ReportKeys::find_box(&PROGRAM, &ELSEWHERE, BREAK).0),
        game_at(1),
        game_at(2),
    ]
}

fn drive<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    rugby_club::process_instruction(&mut Context::new(program_id, accounts, instruction_data))
}

fn run<const A: usize, const D: usize>(instruction: &Built<A, D>) -> hopper_svm::ProcessResult {
    HopperSvm::new().process_built(instruction, &club(), drive)
}

/// The body of game `n` after a run.
fn body(result: &hopper_svm::ProcessResult, n: u8) -> std::vec::Vec<u8> {
    result
        .resulting_accounts
        .iter()
        .find(|account| account.address == game(n))
        .expect("the game was passed")
        .data[BODY..]
        .to_vec()
}

/// The program's own builder for a full-time report on game 1.
fn report(ground: Address) -> Built<4, 7> {
    let keys = ReportKeys {
        r#ref: REFEREE,
        r#match: game(1),
        r#where: ground,
        r#box: ReportKeys::find_box(&PROGRAM, &ground, BREAK).0,
    };
    rugby_club::ix::report(&PROGRAM, keys, BREAK, 1, 24, 17, true)
}

/// The program's own builder for two tries under review.
fn award(first: (u8, Address), second: (u8, Address)) -> Built<5, 2> {
    let review = |(n, ground): (u8, Address)| ReviewKeys {
        r#match: game(n),
        r#where: ground,
    };
    let keys = AwardKeys {
        r#ref: REFEREE,
        r#try: [review(first), review(second)],
    };
    rugby_club::ix::r#move(&PROGRAM, keys, 5)
}

fn manifest_json() -> serde_json::Value {
    serde_json::from_str(&ManifestJson(program_manifest()).to_string()).unwrap()
}

fn names(rows: &serde_json::Value) -> std::vec::Vec<&str> {
    rows.as_array()
        .expect("rows")
        .iter()
        .map(|row| row["name"].as_str().expect("a name"))
        .collect()
}

#[test]
fn the_manifest_has_the_name_and_not_the_prefix() {
    // Nowhere: no row, no seed, no list of instructions.
    let text = ManifestJson(program_manifest()).to_string();
    assert!(!text.contains("r#"), "{text}");

    let json = manifest_json();
    assert_eq!(
        names(&json["layouts"][0]["fields"]),
        ["where", "break", "type", "for", "against", "final"]
    );
    assert_eq!(
        names(&json["events"][0]["fields"]),
        ["match", "for", "against"]
    );
    assert_eq!(names(&json["instructions"]), ["report", "move"]);

    let report = &json["instructions"][0];
    assert_eq!(names(&report["accounts"]), ["ref", "match", "where", "box"]);
    assert_eq!(
        names(&report["args"]),
        ["break", "type", "for", "against", "final"]
    );
    // A seed is read by a client for the account and the argument it
    // names, so it names them plain too.
    assert_eq!(
        report["accounts"][3]["seeds"],
        serde_json::json!([
            "b\"box\"",
            "where.address().as_array()",
            "& break.to_le_bytes()"
        ])
    );

    let award = &json["instructions"][1];
    let group = &award["accountGroups"][0];
    assert_eq!(group["name"], "try");
    assert_eq!(names(&group["accounts"]), ["match", "where"]);

    let contexts = &json["contexts"];
    assert_eq!(
        contexts[0]["accounts"][1]["hasOne"],
        serde_json::json!(["where"])
    );
    assert_eq!(contexts[0]["instructions"], serde_json::json!(["report"]));
    assert_eq!(contexts[1]["instructions"], serde_json::json!(["move"]));
}

#[test]
fn what_a_layout_makes_from_a_name_is_made_from_the_plain_one() {
    // The rows the layout is compiled with.
    let fields = Game::LAYOUT_MANIFEST.fields;
    assert_eq!(fields[2].name, "type");
    assert_eq!(fields[3].name, "for");
    // A constant for each field, by its name in capitals.
    assert_eq!(Game::WHERE_OFFSET, 0);
    assert_eq!(Game::BREAK_OFFSET, 32);
    assert_eq!(Game::TYPE_OFFSET, 34);
    assert_eq!(GAME_FOR_OFFSET, 35);
    assert_eq!(Game::FINAL_ABS_OFFSET as usize, HEADER_LEN + 37);
    assert_eq!(Game::LEN, HEADER_LEN + 38);
    // A raw field is read and written like any other.
    let mut game = Game {
        r#where: GROUND,
        r#break: WireU16::new(BREAK),
        r#type: 1,
        r#for: 0,
        against: 0,
        r#final: WireBool::new(false),
    };
    game.r#for += 5;
    assert_eq!((game.r#type, game.r#for, game.r#break.get()), (1, 5, 15));
}

#[test]
fn the_program_runs_with_raw_names() {
    assert_eq!(
        ReportKeys::find_box(&PROGRAM, &GROUND, BREAK).0,
        press_box()
    );

    let result = run(&report(GROUND));
    assert_eq!(result.program_result, Ok(()));
    // After the ground: the break, the type, for, against, the final.
    assert_eq!(body(&result, 1)[32..], [15, 0, 1, 24, 17, 1]);

    // `has_one = r#where`: the ground has to be the one the game names.
    let result = run(&report(ELSEWHERE));
    assert!(result.program_result.is_err(), "{result:?}");

    // An instruction whose handler is `r#move`, over a group `r#try`.
    let result = run(&award((1, GROUND), (2, GROUND)));
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(body(&result, 1)[35], 5);
    assert_eq!(body(&result, 2)[35], 5);
    let result = run(&award((1, GROUND), (2, ELSEWHERE)));
    assert_eq!(result.program_result, Err(ProgramError::InvalidAccountData));
}

/// A caller that builds from the manifest says `ref`, `match` and `try`,
/// and asks for the instruction `move`.
#[test]
fn a_builder_working_from_the_manifest_names_them_plain() {
    use hopper_sdk::builder::{AccountMeta, InstructionBuilder};

    let manifest = program_manifest();
    let key = |address: Address| *address.as_array();
    let same = |built: &[AccountMeta], own: &[hopper::ix::Meta]| {
        built.len() == own.len()
            && built.iter().zip(own).all(|(built, own)| {
                (built.pubkey, built.is_signer, built.is_writable)
                    == (key(own.address), own.is_signer, own.is_writable)
            })
    };

    const ARGS: [&[u8]; 5] = [&BREAK.to_le_bytes(), &[1], &[24], &[17], &[1]];
    let from_rows = ARGS.iter().fold(
        InstructionBuilder::new(manifest, key(PROGRAM), "report").unwrap(),
        |builder, bytes| builder.arg(bytes),
    );
    // The press box is derived from the ground and the break.
    assert_eq!(from_rows.asked_accounts(), ["ref", "match", "where"]);
    let built = from_rows
        .named("where", key(GROUND))
        .named("match", key(game(1)))
        .named("ref", key(REFEREE))
        .build()
        .unwrap();
    let own = report(GROUND);
    assert_eq!(built.data, own.data());
    assert!(same(&built.accounts, own.accounts()), "{built:?}");

    let built = InstructionBuilder::new(manifest, key(PROGRAM), "move")
        .unwrap()
        .arg(&[5])
        .named("ref", key(REFEREE))
        .group("try", &[key(game(1)), key(GROUND)])
        .group("try", &[key(game(2)), key(GROUND)])
        .build()
        .unwrap();
    let own = award((1, GROUND), (2, GROUND));
    assert_eq!(built.data, own.data());
    assert!(same(&built.accounts, own.accounts()), "{built:?}");
}

/// The name reaches each client plain, and the client spells it its own
/// way: raw again in Rust, and as that language escapes its own words.
#[test]
fn every_client_spells_the_name_its_own_way() {
    use hopper::hopper_schema::c_client::CClientGen;
    use hopper::hopper_schema::clientgen::{KtClientGen, TsClientGen};
    use hopper::hopper_schema::python_client::PyClientGen;
    use hopper::hopper_schema::rust_client::RsClientGen;

    let manifest = program_manifest();
    let has = |client: &str, text: &str| assert!(client.contains(text), "{text}\n\n{client}");

    // The Rust client says what the program's source says.
    let rust = RsClientGen(manifest).to_string();
    has(
        &rust,
        "pub struct Game {\n    pub r#where: Pubkey,\n    pub r#break: u16,\n    pub r#type: u8,\n    \
         pub r#for: u8,\n    pub against: u8,\n    pub r#final: bool,\n}\n",
    );
    has(
        &rust,
        "pub struct ReportAccounts {\n    pub r#ref: Pubkey,\n    pub r#match: Pubkey,\n    pub \
         r#where: Pubkey,\n}\n",
    );
    has(&rust, "pub fn move_ix(\n");
    has(&rust, "    pub r#try: [ReviewKeys; 2],\n");

    // `where`, `type` and `final` are plain words in C. `break`, `for`
    // and `try` are not.
    let c = CClientGen(manifest).to_string();
    has(
        &c,
        "    HopperPubkey where;\n    uint16_t break_;\n    uint8_t type;\n    uint8_t for_;\n",
    );
    has(&c, "    HopperReviewKeys try_[2];\n");

    let python = PyClientGen(manifest).to_string();
    has(&python, "    break_: int\n    type: int\n    for_: int\n");
    has(
        &python,
        "def build_report(break_: int, type: int, for_: int, against: int, final: bool) -> bytes:\n",
    );
    has(&python, "def build_move(for_: int) -> bytes:\n");

    let kotlin = KtClientGen(manifest).to_string();
    has(&kotlin, "    val `break`: UShort,\n");
    has(&kotlin, "    val `for`: UByte,\n");
    has(&kotlin, "    val `try`: List<ReviewKeys>");

    // A TypeScript property is any word.
    let web3 = TsClientGen(manifest).to_string();
    has(
        &web3,
        "export interface ReportAccounts {\n  ref: PublicKey;\n  match: PublicKey;\n  where: \
         PublicKey;\n  box: PublicKey;\n}\n",
    );
    has(&web3, "export function createMoveInstruction(\n");
    for client in [&rust, &c, &python, &kotlin, &web3] {
        // Raw only where Rust writes a member: never in text, never
        // inside another name.
        assert!(!client.contains("\"r#"), "{client}");
        assert!(!client.contains("_r#"), "{client}");
    }
}

/// A card the referee shows: an argument struct read in place.
#[hopper::args]
#[repr(C)]
pub struct Card {
    pub r#for: u8,
    pub r#type: u8,
    pub minute: u8,
}

#[test]
fn an_argument_struct_describes_its_fields_by_the_plain_name() {
    let described: std::vec::Vec<&str> = Card::ARG_DESCRIPTORS.iter().map(|row| row.name).collect();
    assert_eq!(described, ["for", "type", "minute"]);

    let Ok(card) = Card::parse(&[2, 1, 67]) else {
        panic!("three bytes are a card");
    };
    assert_eq!((card.r#for, card.r#type, card.minute), (2, 1, 67));
}
