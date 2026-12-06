#![cfg(feature = "proc-macros")]

//! A seed that is a constant of the program reaches a client as its bytes.
//!
//! The context macro sees the constant's name and not its value. The address
//! recipe names it by its place, and the manifest export, where the constant
//! has a value, writes the bytes in. Each recipe here is derived again on the
//! host and offered to the program, which accepts that address and no other.
//!
//! A caller that links the program reads the same bytes in the rows of
//! `program_manifest()`, and builds the instruction with no recipe at all.

use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm};

pub const LANTERN: &[u8] = b"lantern";
pub const WARD: [u8; 3] = [0xff, 0x00, 0x7f];
pub const SERIES: u16 = 0x0102;
pub const TOO_LONG: [u8; 33] = [7; 33];

pub mod marks {
    pub const HARBOR: &str = "harbor/east";
}

#[derive(Accounts)]
#[instruction(round: u64)]
pub struct Posts<'info> {
    pub keeper: Signer<'info>,
    /// A constant and an account, by its bare name.
    #[account(seeds = [LANTERN, keeper], bump)]
    pub lantern: UncheckedAccount<'info>,
    /// Bytes that are no text, the bytes of a constant integer, an argument.
    #[account(seeds = [&WARD, &SERIES.to_be_bytes(), &round.to_le_bytes()], bump)]
    pub ward: UncheckedAccount<'info>,
    /// A constant reached by a path, and another derived account.
    #[account(seeds = [marks::HARBOR.as_bytes(), lantern.address().as_array()], bump)]
    pub harbor: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct Unreachable<'info> {
    /// No address has a seed of 33 bytes, so no client is told to derive one.
    #[account(seeds = [&TOO_LONG], bump)]
    pub nowhere: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct Buoys<'info> {
    pub keeper: Signer<'info>,
    /// A literal with an escape in it, which no two languages spell alike.
    #[account(seeds = [b"buoy\x00", keeper], bump)]
    pub buoy: UncheckedAccount<'info>,
}

#[hopper::program(entrypoint = false)]
pub mod posts {
    use super::*;

    #[instruction(0, ctx_args = 1)]
    pub fn post(_ctx: Ctx<Posts>, round: u64) -> ProgramResult {
        assert_eq!(round, 41);
        Ok(())
    }

    #[instruction(1)]
    pub fn lose(_ctx: Ctx<Unreachable>) -> ProgramResult {
        Ok(())
    }

    #[instruction(2)]
    pub fn mark(_ctx: Ctx<Buoys>) -> ProgramResult {
        Ok(())
    }
}

hopper::program_manifest! { program = posts, layouts = [], events = [] }

const PROGRAM: Address = Address::new_from_array([9; 32]);
const KEEPER: Address = Address::new_from_array([1; 32]);
const ROUND: u64 = 41;

/// Derive a recipe the way a client does: each operand to its bytes, then
/// the canonical address under the executing program.
fn derive(recipe: &serde_json::Value, known: &dyn Fn(&str) -> Address) -> Address {
    assert_eq!(
        recipe["program"],
        serde_json::json!({"executingProgram": true})
    );
    let seeds: std::vec::Vec<std::vec::Vec<u8>> = recipe["seeds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|operand| {
            if let Some(bytes) = operand.get("bytes") {
                bytes
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|byte| byte.as_u64().unwrap() as u8)
                    .collect()
            } else if let Some(role) = operand.get("account") {
                known(role.as_str().unwrap()).as_array().to_vec()
            } else {
                assert_eq!(
                    operand,
                    &serde_json::json!({"argument": 0, "type": "u64", "endian": "le"})
                );
                ROUND.to_le_bytes().to_vec()
            }
        })
        .collect();
    let slices: std::vec::Vec<&[u8]> = seeds.iter().map(|seed| seed.as_slice()).collect();
    hopper::pda::find_program_address(&slices, &PROGRAM).0
}

/// Offer the program `post` with these three accounts after the keeper.
fn run(lantern: Address, ward: Address, harbor: Address) -> ProgramResult {
    let mut accounts = [KEEPER, lantern, ward, harbor]
        .map(|address| AccountFixture::new(address, Address::new_from_array([0; 32]), 1, 0));
    accounts[0] = accounts[0].clone().signer();
    let wire = [&[0][..], &ROUND.to_le_bytes()].concat();
    HopperSvm::new()
        .process_instruction(PROGRAM, &wire, &accounts, |id, views, bytes| {
            posts::process_instruction(&mut Context::new(id, views, bytes))
        })
        .program_result
}

#[test]
fn a_client_derives_the_address_the_program_accepts() {
    let mut recipes = std::collections::BTreeMap::new();
    posts::__hopper_visit_address_recipes(&mut |instruction, recipe| {
        let pda: serde_json::Value = serde_json::from_str(recipe).unwrap();
        recipes.insert((instruction, pda["role"].as_str().unwrap().to_owned()), pda);
    });
    let of = |role: &str| &recipes[&("post", role.to_owned())];

    // Every constant is written as its bytes. None is left as a place.
    assert_eq!(
        of("lantern")["seeds"],
        serde_json::json!([{"bytes": [108, 97, 110, 116, 101, 114, 110]}, {"account": "keeper"}])
    );
    assert_eq!(
        of("ward")["seeds"],
        serde_json::json!([
            {"bytes": [255, 0, 127]},
            {"bytes": [1, 2]},
            {"argument": 0, "type": "u64", "endian": "le"}
        ])
    );
    assert_eq!(
        of("harbor")["seeds"],
        serde_json::json!([
            {"bytes": [104, 97, 114, 98, 111, 114, 47, 101, 97, 115, 116]},
            {"account": "lantern"}
        ])
    );
    // A seed too long for any address leaves its recipe out, and the
    // instruction keeps its account as one the caller passes. The fourth
    // recipe is the buoy's, whose literal has an escape in it.
    assert_eq!(recipes.len(), 4, "{recipes:?}");
    assert_eq!(
        recipes[&("mark", "buoy".to_owned())]["seeds"],
        serde_json::json!([{"bytes": [98, 117, 111, 121, 0]}, {"account": "keeper"}])
    );

    let lantern = derive(of("lantern"), &|role| {
        assert_eq!(role, "keeper");
        KEEPER
    });
    let ward = derive(of("ward"), &|role| panic!("ward names no account: {role}"));
    let harbor = derive(of("harbor"), &|role| {
        assert_eq!(role, "lantern");
        lantern
    });

    // The same addresses, from the constants themselves.
    assert_eq!(
        lantern,
        hopper::pda::find_program_address(&[LANTERN, KEEPER.as_array()], &PROGRAM).0
    );
    assert_eq!(
        ward,
        hopper::pda::find_program_address(
            &[&WARD, &SERIES.to_be_bytes(), &ROUND.to_le_bytes()],
            &PROGRAM
        )
        .0
    );

    let elsewhere = Address::new_from_array([4; 32]);
    assert_eq!(run(lantern, ward, harbor), Ok(()));
    assert_eq!(
        run(elsewhere, ward, harbor),
        Err(ProgramError::InvalidSeeds)
    );
    assert_eq!(
        run(lantern, elsewhere, harbor),
        Err(ProgramError::InvalidSeeds)
    );
    assert_eq!(
        run(lantern, ward, elsewhere),
        Err(ProgramError::InvalidSeeds)
    );
}

/// A caller that links the program builds from `program_manifest()`. Each
/// constant has a value there, the rows hold its bytes, and the builder
/// derives all three accounts.
#[test]
fn a_builder_working_from_the_manifest_derives_them() {
    use hopper::hopper_schema::codama::ManifestJson;
    use hopper::hopper_schema::release_binding::interface_commitment;
    use hopper_sdk::builder::{AccountMeta, InstructionBuilder};

    // Each seed of an account, with no spaces: where the source spelling
    // has one is up to the compiler's token printer.
    let seed_text_of = |manifest: &'static hopper::hopper_schema::ProgramManifest, role: &str| {
        manifest
            .instructions
            .iter()
            .flat_map(|ix| ix.accounts)
            .find(|account| account.name == role)
            .unwrap()
            .seeds
            .iter()
            .map(|seed| seed.replace(' ', ""))
            .collect::<std::vec::Vec<_>>()
    };
    // The program is compiled with each seed as its source spells it.
    assert_eq!(
        seed_text_of(&PROGRAM_MANIFEST, "lantern"),
        ["LANTERN", "keeper.address().as_array()"]
    );
    assert_eq!(
        seed_text_of(&PROGRAM_MANIFEST, "ward"),
        ["&WARD", "&SERIES.to_be_bytes()", "&round.to_le_bytes()"]
    );
    assert_eq!(
        seed_text_of(&PROGRAM_MANIFEST, "harbor"),
        ["marks::HARBOR.as_bytes()", "lantern.address().as_array()"]
    );

    // Off chain the constants have values, and the rows say them: text
    // where every language spells the bytes alike, hexadecimal where not.
    // An account and an argument stay as they were.
    let manifest = program_manifest();
    assert!(core::ptr::eq(manifest, program_manifest()));
    assert_eq!(
        seed_text_of(manifest, "lantern"),
        ["b\"lantern\"", "keeper.address().as_array()"]
    );
    assert_eq!(
        seed_text_of(manifest, "ward"),
        ["0xff007f", "0x0102", "&round.to_le_bytes()"]
    );
    assert_eq!(
        seed_text_of(manifest, "harbor"),
        ["b\"harbor/east\"", "lantern.address().as_array()"]
    );
    // No seed has 33 bytes, so that one keeps its name.
    assert_eq!(seed_text_of(manifest, "nowhere"), ["&TOO_LONG"]);
    // A literal with an escape is bytes too, and no longer text a client
    // would have to read the way Rust does.
    assert_eq!(
        seed_text_of(&PROGRAM_MANIFEST, "buoy"),
        ["b\"buoy\\x00\"", "keeper.address().as_array()"]
    );
    assert_eq!(
        seed_text_of(manifest, "buoy"),
        ["0x62756f7900", "keeper.address().as_array()"]
    );

    let key = |address: Address| *address.as_array();
    // From the static, each of the three is the caller's to find.
    let compiled = InstructionBuilder::new(&PROGRAM_MANIFEST, key(PROGRAM), "post").unwrap();
    assert_eq!(
        compiled.asked_accounts(),
        ["keeper", "lantern", "ward", "harbor"]
    );
    // From `program_manifest()`, only the keeper is.
    let round = ROUND.to_le_bytes();
    let post = || {
        InstructionBuilder::new(manifest, key(PROGRAM), "post")
            .unwrap()
            .arg(&round)
    };
    assert_eq!(post().asked_accounts(), ["keeper"]);
    let built = post().named("keeper", key(KEEPER)).build().unwrap();

    let find = |seeds: &[&[u8]]| hopper::pda::find_program_address(seeds, &PROGRAM).0;
    let lantern = find(&[LANTERN, KEEPER.as_array()]);
    let ward = find(&[&WARD, &SERIES.to_be_bytes(), &ROUND.to_le_bytes()]);
    let harbor = find(&[marks::HARBOR.as_bytes(), lantern.as_array()]);
    let meta = |address: Address, signer| AccountMeta::new(key(address), signer, false);
    assert_eq!(
        built.accounts,
        [
            meta(KEEPER, true),
            meta(lantern, false),
            meta(ward, false),
            meta(harbor, false),
        ]
    );
    assert_eq!(built.data, [&[0][..], &ROUND.to_le_bytes()].concat());
    // The program takes the accounts the builder found.
    let at = |index: usize| Address::new_from_array(built.accounts[index].pubkey);
    assert_eq!(run(at(1), at(2), at(3)), Ok(()));

    // The account seeded with 33 bytes is still asked for.
    let lose = InstructionBuilder::new(manifest, key(PROGRAM), "lose").unwrap();
    assert_eq!(lose.asked_accounts(), ["nowhere"]);

    // The buoy is asked for from the static and derived from the function.
    let compiled = InstructionBuilder::new(&PROGRAM_MANIFEST, key(PROGRAM), "mark").unwrap();
    assert_eq!(compiled.asked_accounts(), ["keeper", "buoy"]);
    let mark = InstructionBuilder::new(manifest, key(PROGRAM), "mark")
        .unwrap()
        .named("keeper", key(KEEPER))
        .build()
        .unwrap();
    assert_eq!(
        mark.accounts,
        [
            meta(KEEPER, true),
            meta(find(&[b"buoy\x00", KEEPER.as_array()]), false),
        ]
    );

    // The export prints the names, which the release binding commits to.
    // Rows with bytes in them are another text, so a deployed program is
    // compared against the static and never against `program_manifest()`.
    let spelled = __hopper_spelled_manifest();
    assert_eq!(
        ManifestJson(&spelled).to_string(),
        ManifestJson(&PROGRAM_MANIFEST).to_string()
    );
    assert_eq!(
        interface_commitment(&spelled),
        interface_commitment(&PROGRAM_MANIFEST)
    );
    assert_ne!(
        interface_commitment(manifest),
        interface_commitment(&PROGRAM_MANIFEST)
    );
}
