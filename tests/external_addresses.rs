#![cfg(feature = "proc-macros")]

use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm};

#[derive(Accounts)]
#[instruction(sequence: i64)]
pub struct Routes<'info> {
    pub wallet: Signer<'info>,
    pub mint: UncheckedAccount<'info>,
    pub router: UncheckedAccount<'info>,
    #[account(associated_token::mint = *mint.address(), associated_token::authority = *wallet.address())]
    pub holding: UncheckedAccount<'info>,
    #[account(seeds = [entry.address().as_array(), &sequence.to_le_bytes()], bump)]
    pub checkpoint: UncheckedAccount<'info>,
    #[account(seeds = [b"ext\0", &sequence.to_be_bytes()], bump, seeds::program = *router.address())]
    pub entry: UncheckedAccount<'info>,
}

#[hopper::program(entrypoint = false)]
pub mod routes {
    use super::*;
    #[instruction(0, ctx_args = 1)]
    pub fn route(_ctx: Ctx<Routes>, sequence: i64) -> ProgramResult {
        assert_eq!(sequence, -257);
        Ok(())
    }
}

hopper::program_manifest! { program = routes, layouts = [], events = [] }

#[test]
fn host_and_generated_recipes_match_independent_solana_sdk_vectors() {
    // @solana/spl-token getAssociatedTokenAddressSync and web3.js findProgramAddressSync.
    let ata = hopper::address!("CsYkfSfTUTWwnoeRkGchtai5kkYz2SC33kKJwA99wVr3");
    let entry = hopper::address!("F3smqcJQBVizmNpg5uPGT4capCB2A7V7ikqv81mMEUT9");
    let checkpoint = hopper::address!("995md4hmJ9wwhTHDFhvppPRnJoMZgrPxzMBWMMscwZnB");
    let key = |n| Address::new_from_array([n; 32]);
    let run = |router, holding, entry, checkpoint| {
        let mut accounts = [key(1), key(2), router, holding, checkpoint, entry]
            .map(|address| AccountFixture::new(address, key(0), 1, 0));
        accounts[0] = accounts[0].clone().signer();
        let wire = [&[0][..], &(-257i64).to_le_bytes()].concat();
        HopperSvm::new()
            .process_instruction(key(9), &wire, &accounts, |id, views, bytes| {
                routes::process_instruction(&mut Context::new(id, views, bytes))
            })
            .program_result
    };
    assert_eq!(run(key(3), ata, entry, checkpoint), Ok(()));
    assert_eq!(
        run(key(3), key(4), entry, checkpoint),
        Err(ProgramError::InvalidSeeds)
    );
    assert_eq!(
        run(key(4), ata, entry, checkpoint),
        Err(ProgramError::InvalidSeeds)
    );
    assert_eq!(
        run(key(3), ata, entry, key(4)),
        Err(ProgramError::InvalidSeeds)
    );
    let mut recipes = std::collections::BTreeMap::new();
    routes::__hopper_visit_address_recipes(&mut |_, recipe| {
        let pda: serde_json::Value = serde_json::from_str(recipe).unwrap();
        recipes.insert(pda["role"].as_str().unwrap().to_owned(), pda);
    });
    assert_eq!(recipes.len(), 3);
    assert_eq!(
        recipes["checkpoint"]["program"],
        serde_json::json!({"executingProgram": true})
    );
    assert_eq!(
        recipes["entry"]["program"],
        serde_json::json!({"account": "router"})
    );
    assert_eq!(
        recipes["entry"]["seeds"],
        serde_json::json!([
            {"bytes": [101,120,116,0]}, {"argument": 0, "endian": "be", "type": "i64"}
        ])
    );
}

/// A caller that links the program builds from `program_manifest()`, which
/// reads the program's own recipes. It passes the wallet, the mint and the
/// router. The builder finds the token account, the entry under the router
/// and the checkpoint the entry seeds, at the addresses the Solana
/// libraries gave above.
#[test]
fn a_caller_that_links_the_program_finds_all_three() {
    use hopper::hopper_schema::placement::{AccountPlacement, RecipeProgram, RecipeSeed};
    use hopper_sdk::builder::{AccountMeta, InstructionBuilder};

    let ata = hopper::address!("CsYkfSfTUTWwnoeRkGchtai5kkYz2SC33kKJwA99wVr3");
    let entry = hopper::address!("F3smqcJQBVizmNpg5uPGT4capCB2A7V7ikqv81mMEUT9");
    let checkpoint = hopper::address!("995md4hmJ9wwhTHDFhvppPRnJoMZgrPxzMBWMMscwZnB");
    let key = |n: u8| [n; 32];

    // The static was compiled before an address had a value. It has no
    // recipe, and a builder working from it asks for the two accounts
    // another program's seeds place. The checkpoint is under this
    // program, so its row has the seeds and the static derives it.
    assert!(PROGRAM_MANIFEST.address_recipes.is_empty());
    let compiled = InstructionBuilder::new(&PROGRAM_MANIFEST, key(9), "route").unwrap();
    assert_eq!(
        compiled.asked_accounts(),
        ["wallet", "mint", "router", "holding", "entry"]
    );

    let manifest = program_manifest();
    let recipe_of = |account: &str| {
        manifest
            .address_recipes
            .iter()
            .find(|recipe| recipe.account == account)
            .unwrap_or_else(|| panic!("no recipe for {account}"))
    };
    assert_eq!(manifest.address_recipes.len(), 3);
    let holding = recipe_of("holding");
    assert_eq!(holding.instruction, "route");
    assert_eq!(
        holding.program,
        RecipeProgram::Address(
            *hopper::address!("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL").as_array()
        )
    );
    assert_eq!(
        holding.seeds,
        [
            RecipeSeed::Account("wallet"),
            RecipeSeed::Address(
                *hopper::address!("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA").as_array()
            ),
            RecipeSeed::Account("mint"),
        ]
    );
    assert_eq!(recipe_of("entry").program, RecipeProgram::Account("router"));
    assert_eq!(
        recipe_of("entry").seeds,
        [
            RecipeSeed::Bytes(b"ext\0"),
            RecipeSeed::Integer {
                argument: 0,
                bits: 64,
                signed: true,
                big_endian: true,
            },
        ]
    );
    assert_eq!(recipe_of("checkpoint").program, RecipeProgram::Executing);
    let route = &manifest.instructions[0];
    for index in 3..6 {
        assert_eq!(
            manifest.account_placement(route, index),
            AccountPlacement::Derived,
            "{}",
            route.accounts[index].name
        );
    }

    let sequence = (-257i64).to_le_bytes();
    let routed = || {
        InstructionBuilder::new(manifest, key(9), "route")
            .unwrap()
            .arg(&sequence)
    };
    assert_eq!(routed().asked_accounts(), ["wallet", "mint", "router"]);
    let built = routed()
        .named("wallet", key(1))
        .named("mint", key(2))
        .named("router", key(3))
        .build()
        .unwrap();
    let meta = |address: [u8; 32], signer| AccountMeta::new(address, signer, false);
    assert_eq!(
        built.accounts,
        [
            meta(key(1), true),
            meta(key(2), false),
            meta(key(3), false),
            meta(*ata.as_array(), false),
            meta(*checkpoint.as_array(), false),
            meta(*entry.as_array(), false),
        ]
    );
    assert_eq!(built.data, [&[0][..], &sequence].concat());

    // Another router is another entry, and another checkpoint with it.
    let elsewhere = routed()
        .named("wallet", key(1))
        .named("mint", key(2))
        .named("router", key(4))
        .build()
        .unwrap();
    assert_eq!(elsewhere.accounts[3], built.accounts[3]);
    assert_ne!(elsewhere.accounts[4], built.accounts[4]);
    assert_ne!(elsewhere.accounts[5], built.accounts[5]);
}
