#![cfg(feature = "proc-macros")]

//! The program as a Codama IDL, held against the program's own builder.
//!
//! A bell tower. A ringer rings a peal of so many changes on the rope the
//! tower hangs for that count, and sometimes a conductor stands by with a
//! score. The warden can cut a motto into the tower.
//!
//! A Codama client is generated from the IDL and nothing else, so the IDL
//! has to say what the program's own builder writes: the same tag, the same
//! bytes for each argument, the same accounts in the same order with the
//! same flags, at the same addresses. Each test here writes bytes or finds
//! an address from the IDL alone and holds it against the builder.

use hopper::hopper_schema::codama_idl::{CodamaIdl, CodamaIdlError, CODAMA_SPEC_VERSION};
use hopper::hopper_schema::Base58Address;
use hopper::prelude::*;
use serde_json::{json, Value};

#[hopper::error_code]
pub enum BelfryError {
    NoSuchBell = 6_100,
}

/// A peal was rung.
#[hopper::event(tag = 3)]
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Rung {
    pub changes: WireU32,
    pub bell: u8,
}

/// The tower and what was last rung in it.
#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 88, version = 1)]
pub struct Tower {
    pub warden: Address,
    pub peals: WireU32,
    pub last_bell: u8,
}

#[derive(Accounts)]
#[instruction(changes: u32)]
pub struct Ring<'info> {
    pub ringer: Signer<'info>,
    #[account(mut)]
    pub tower: StateMut<'info, Tower>,
    /// The rope hung for a peal of this many changes.
    #[account(seeds = [b"rope", tower, &changes.to_le_bytes()], bump)]
    pub rope: UncheckedAccount<'info>,
    /// Whoever calls the changes, when someone does.
    pub conductor: Option<Signer<'info>>,
    /// The conductor's score.
    #[account(seeds = [b"score", conductor], bump)]
    pub score: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Inscribe<'info> {
    pub warden: Signer<'info>,
    #[account(mut, has_one = warden)]
    pub tower: StateMut<'info, Tower>,
}

#[hopper::program(entrypoint = false)]
pub mod belfry {
    use super::*;

    /// Ring a peal of `changes` changes, led by `bell`.
    #[instruction(0, ctx_args = 1)]
    pub fn ring(ctx: Ctx<Ring>, changes: u32, bell: u8) -> ProgramResult {
        if bell == 0 || changes == 0 {
            return Err(BelfryError::NoSuchBell.into());
        }
        let tower = &mut ctx.accounts.tower;
        let peals = tower.peals.get();
        tower.peals.set(peals + 1);
        tower.last_bell = bell;
        Ok(())
    }

    /// Cut a motto into the tower and say the year the bells were cast,
    /// when it is known.
    #[instruction(1)]
    pub fn inscribe(_ctx: Ctx<Inscribe>, cast: Option<u64>, motto: &str) -> ProgramResult {
        if cast == Some(0) || motto.len() > 64 {
            return Err(ProgramError::InvalidInstructionData);
        }
        Ok(())
    }
}

hopper::program_manifest! {
    program = belfry,
    name = "belfry",
    version = "0.3.1",
    layouts = [Tower],
    events = [Rung],
    errors = [BelfryError],
}

const PROGRAM: Address = Address::new_from_array([9; 32]);
const RINGER: Address = Address::new_from_array([1; 32]);
const TOWER: Address = Address::new_from_array([2; 32]);
const CONDUCTOR: Address = Address::new_from_array([3; 32]);
const CHANGES: u32 = 5_040;
const BELL: u8 = 7;

fn base58(address: &Address) -> std::string::String {
    Base58Address(*address.as_array()).to_string()
}

fn idl() -> Value {
    let program = base58(&PROGRAM);
    let idl = CodamaIdl {
        manifest: program_manifest(),
        address: &program,
        recipes: &[],
    };
    assert_eq!(idl.validate(), Ok(()));
    serde_json::from_str(&idl.to_string()).expect("the IDL is JSON")
}

/// The node of `list` called `name`.
fn named<'a>(list: &'a Value, name: &str) -> &'a Value {
    list.as_array()
        .expect("a list of nodes")
        .iter()
        .find(|node| node["name"] == name)
        .unwrap_or_else(|| panic!("no node is called {name}"))
}

fn names(list: &Value) -> std::vec::Vec<&str> {
    list.as_array()
        .expect("a list of nodes")
        .iter()
        .map(|node| node["name"].as_str().expect("a name"))
        .collect()
}

fn unhex(text: &str) -> std::vec::Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("two hex digits"))
        .collect()
}

/// How many bytes a value of the type node `ty` takes, for the types whose
/// width does not depend on the value.
fn width(ty: &Value) -> usize {
    match ty["kind"].as_str().expect("a kind") {
        "numberTypeNode" => match ty["format"].as_str().expect("a format") {
            "u8" => 1,
            "u16" => 2,
            "u32" => 4,
            "u64" => 8,
            other => panic!("no width for {other}"),
        },
        "publicKeyTypeNode" => 32,
        "fixedSizeTypeNode" => ty["size"].as_u64().expect("a size") as usize,
        other => panic!("no width for {other}"),
    }
}

/// The bytes of `value`, written as the type node `ty` says.
fn write(ty: &Value, value: &Value, out: &mut std::vec::Vec<u8>) {
    match ty["kind"].as_str().expect("a kind") {
        "numberTypeNode" => {
            assert_eq!(ty["endian"], "le");
            let number = value.as_u64().expect("a number");
            out.extend_from_slice(&number.to_le_bytes()[..width(ty)]);
        }
        "optionTypeNode" => {
            // One byte says whether the value is there, and its bytes
            // follow either way.
            assert_eq!(ty["fixed"], true);
            write(&ty["prefix"], &json!(u8::from(!value.is_null())), out);
            if value.is_null() {
                out.resize(out.len() + width(&ty["item"]), 0);
            } else {
                write(&ty["item"], value, out);
            }
        }
        "sizePrefixTypeNode" => {
            assert_eq!(ty["type"]["kind"], "stringTypeNode");
            assert_eq!(ty["type"]["encoding"], "utf8");
            let text = value.as_str().expect("a string");
            write(&ty["prefix"], &json!(text.len()), out);
            out.extend_from_slice(text.as_bytes());
        }
        other => panic!("no writer for {other}"),
    }
}

/// The data of `instruction` for `values`, by what its arguments say. An
/// argument that is not given is one the IDL gives a value to.
fn data(instruction: &Value, values: &[(&str, Value)]) -> std::vec::Vec<u8> {
    let mut out = std::vec::Vec::new();
    for argument in instruction["arguments"].as_array().expect("arguments") {
        let name = argument["name"].as_str().expect("a name");
        let value = match values.iter().find(|(given, _)| *given == name) {
            Some((_, value)) => value.clone(),
            None => {
                assert_eq!(argument["defaultValueStrategy"], "omitted", "{name}");
                argument["defaultValue"]["number"].clone()
            }
        };
        write(&argument["type"], &value, &mut out);
    }
    out
}

/// Where the seeds of the `pdaNode` put an address, given the accounts and
/// arguments its seeds name.
fn found(pda: &Value, accounts: &[(&str, Address)], arguments: &[(&str, Value)]) -> Address {
    let mut seeds: std::vec::Vec<std::vec::Vec<u8>> = std::vec::Vec::new();
    for seed in pda["seeds"].as_array().expect("seeds") {
        let mut bytes = std::vec::Vec::new();
        match seed["kind"].as_str().expect("a kind") {
            "constantPdaSeedNode" => {
                assert_eq!(seed["type"]["kind"], "bytesTypeNode");
                assert_eq!(seed["value"]["encoding"], "base16");
                bytes = unhex(seed["value"]["data"].as_str().expect("hex"));
            }
            "variablePdaSeedNode" => {
                let name = seed["name"].as_str().expect("a name");
                if seed["type"]["kind"] == "publicKeyTypeNode" {
                    let (_, address) = accounts
                        .iter()
                        .find(|(given, _)| *given == name)
                        .unwrap_or_else(|| panic!("no account {name}"));
                    bytes.extend_from_slice(address.as_array());
                } else {
                    let (_, value) = arguments
                        .iter()
                        .find(|(given, _)| *given == name)
                        .unwrap_or_else(|| panic!("no argument {name}"));
                    write(&seed["type"], value, &mut bytes);
                }
            }
            other => panic!("no seed of kind {other}"),
        }
        seeds.push(bytes);
    }
    let seeds: std::vec::Vec<&[u8]> = seeds.iter().map(|seed| seed.as_slice()).collect();
    hopper::hopper_runtime::pda::try_find_program_address(&seeds, &PROGRAM)
        .expect("an address")
        .0
}

#[test]
fn it_is_a_root_node_of_nodes() {
    let idl = idl();
    assert_eq!(idl["kind"], "rootNode");
    assert_eq!(idl["standard"], "codama");
    assert_eq!(idl["version"], CODAMA_SPEC_VERSION);
    let program = &idl["program"];
    assert_eq!(program["kind"], "programNode");
    assert_eq!(program["name"], "belfry");
    assert_eq!(program["publicKey"], base58(&PROGRAM));
    assert_eq!(program["version"], "0.3.1");

    // Every object in the document is a node, and says which.
    fn walk(value: &Value, nodes: &mut usize) {
        match value {
            Value::Object(fields) => {
                let kind = fields.get("kind").and_then(Value::as_str);
                assert!(
                    kind.is_some_and(|kind| kind.ends_with("Node")),
                    "{value} is not a node"
                );
                *nodes += 1;
                for field in fields.values() {
                    walk(field, nodes);
                }
            }
            Value::Array(items) => {
                for item in items {
                    walk(item, nodes);
                }
            }
            _ => {}
        }
    }
    let mut nodes = 0;
    walk(&idl, &mut nodes);
    assert!(nodes > 60, "{nodes} nodes");
}

#[test]
fn a_peal_is_what_the_programs_own_builder_writes() {
    let idl = idl();
    let ring = named(&idl["program"]["instructions"], "ring");
    let rope = RingKeys::find_rope(&PROGRAM, &TOWER, CHANGES).0;
    let score = RingKeys::find_score(&PROGRAM, &CONDUCTOR).0;
    let built = belfry::ix::ring(
        &PROGRAM,
        RingKeys {
            ringer: RINGER,
            tower: TOWER,
            rope,
            conductor: Some(CONDUCTOR),
            score,
        },
        CHANGES,
        BELL,
    );

    // The tag, which the IDL gives, and the two arguments.
    let arguments = [("changes", json!(CHANGES)), ("bell", json!(BELL))];
    assert_eq!(data(ring, &arguments), built.data());

    // The accounts, in the builder's order and with its flags.
    let accounts = &ring["accounts"];
    assert_eq!(
        names(accounts),
        [
            "ringer",
            "tower",
            "rope",
            "conductor",
            "score",
            "systemProgram"
        ]
    );
    let metas = built.accounts();
    for (account, meta) in accounts.as_array().unwrap().iter().zip(metas) {
        assert_eq!(account["isWritable"], meta.is_writable, "{account}");
        assert_eq!(account["isSigner"], meta.is_signer, "{account}");
    }

    // The system program is where the builder put it.
    assert_eq!(
        accounts[5]["defaultValue"],
        json!({ "kind": "publicKeyValueNode", "publicKey": base58(&metas[5].address) })
    );

    // The rope is where its seeds put it: the word, the tower and the
    // count, low byte first.
    let default = &accounts[2]["defaultValue"];
    assert_eq!(default["kind"], "pdaValueNode");
    assert_eq!(
        default["seeds"],
        json!([
            {
                "kind": "pdaSeedValueNode",
                "name": "tower",
                "value": { "kind": "accountValueNode", "name": "tower" }
            },
            {
                "kind": "pdaSeedValueNode",
                "name": "changes",
                "value": { "kind": "argumentValueNode", "name": "changes" }
            }
        ])
    );
    let pdas = &idl["program"]["pdas"];
    let pda = named(pdas, default["pda"]["name"].as_str().unwrap());
    assert_eq!(found(pda, &[("tower", TOWER)], &arguments), rope);
}

#[test]
fn an_account_that_may_be_left_out_is_the_callers_to_pass() {
    let idl = idl();
    let ring = named(&idl["program"]["instructions"], "ring");
    let conductor = named(&ring["accounts"], "conductor");
    let score = named(&ring["accounts"], "score");

    // A default is filled in whenever the account is not passed. An
    // optional account has none, so leaving it out says it is absent, and
    // neither has the score that is found from it.
    assert_eq!(conductor["isOptional"], true);
    assert!(conductor.get("defaultValue").is_none());
    assert!(score.get("isOptional").is_none());
    assert!(score.get("defaultValue").is_none());

    // The score's address is in the IDL all the same, for a caller to find.
    let pda = named(&idl["program"]["pdas"], "score");
    assert_eq!(
        found(pda, &[("conductor", CONDUCTOR)], &[]),
        RingKeys::find_score(&PROGRAM, &CONDUCTOR).0
    );
    // With no conductor the builder seeds it with the program's address,
    // and so can a caller.
    assert_eq!(
        found(pda, &[("conductor", PROGRAM)], &[]),
        RingKeys::find_score(&PROGRAM, &PROGRAM).0
    );
}

#[test]
fn an_optional_value_and_a_string_are_what_the_builder_writes() {
    let idl = idl();
    let inscribe = named(&idl["program"]["instructions"], "inscribe");
    for (cast, motto) in [(Some(1_706_u64), "ring out, wild bells"), (None, "")] {
        let keys = InscribeKeys {
            warden: RINGER,
            tower: TOWER,
        };
        let built = belfry::ix::inscribe::<96>(&PROGRAM, keys, cast, motto).unwrap();
        let cast = cast.map_or(Value::Null, |year| json!(year));
        assert_eq!(
            data(inscribe, &[("cast", cast), ("motto", json!(motto))]),
            built.data(),
            "{motto:?}"
        );
    }
}

#[test]
fn a_layout_is_an_account_that_starts_with_its_header() {
    let idl = idl();
    let tower = named(&idl["program"]["accounts"], "tower");
    assert_eq!(tower["size"], Tower::LEN);
    let fields = &tower["data"]["fields"];
    assert_eq!(
        names(fields),
        [
            "discriminator",
            "version",
            "flags",
            "layoutId",
            "schemaEpoch",
            "warden",
            "peals",
            "lastBell"
        ]
    );

    // What every tower starts with is written for the caller.
    assert_eq!(fields[0]["defaultValue"]["number"], Tower::DISC);
    assert_eq!(fields[1]["defaultValue"]["number"], Tower::VERSION);
    assert_eq!(
        unhex(fields[3]["defaultValue"]["data"].as_str().unwrap()),
        Tower::LAYOUT_ID
    );
    assert_eq!(
        names(&tower["discriminators"]),
        ["discriminator", "version", "layoutId"]
    );

    // Each field is where the layout has it.
    let mut at = 0;
    let mut offsets = std::vec::Vec::new();
    for field in fields.as_array().unwrap() {
        offsets.push(at);
        at += width(&field["type"]);
    }
    assert_eq!(offsets, [0, 1, 2, 4, 12, 16, 48, 52]);
    assert_eq!(at, Tower::LEN);
}

#[test]
fn an_event_and_an_error_are_nodes_of_their_own() {
    let idl = idl();
    let rung = named(&idl["program"]["events"], "rung");
    let fields = &rung["data"]["fields"];
    assert_eq!(names(fields), ["discriminator", "changes", "bell"]);
    assert_eq!(fields[0]["defaultValue"]["number"], 3);
    assert_eq!(fields[1]["type"]["format"], "u32");
    assert_eq!(fields[2]["type"]["format"], "u8");

    let error = named(&idl["program"]["errors"], "noSuchBell");
    assert_eq!(error["kind"], "errorNode");
    assert_eq!(error["code"], 6_100);
    assert!(!error["message"].as_str().unwrap().is_empty());
}

#[test]
fn an_address_that_is_not_one_is_refused() {
    let idl = CodamaIdl {
        manifest: program_manifest(),
        address: "belfry",
        recipes: &[],
    };
    assert_eq!(
        idl.validate(),
        Err(CodamaIdlError::ProgramAddress {
            address: "belfry".into()
        })
    );
}
