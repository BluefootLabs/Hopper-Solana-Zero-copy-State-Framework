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
