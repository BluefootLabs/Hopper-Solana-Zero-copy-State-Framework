#![cfg(all(feature = "proc-macros", not(feature = "legacy-disc-5d")))]

use hopper::hopper_schema::{
    c_client::CClientGen,
    clientgen::{KtInstructions, TsInstructions, TsKitClient},
    go_client::GoClientGen,
    python_client::PyInstructions,
    release_binding::interface_commitment,
    rust_client::RsClientGen,
    Base58Address,
};
use hopper::migration::SharedRevision;
use hopper::prelude::*;
use hopper_sdk::builder::{AccountMeta, BuildError, InstructionBuilder};

const PROGRAM: Address = Address::new_from_array([9; 32]);

#[account(tag0, discriminator = 1, bind = b"counter")]
pub struct Counter {
    #[bump]
    pub bump: u8,
    pub count: u64,
}

#[account(version = 2)]
pub struct Limit {
    pub remaining: u64,
}

#[account(version = 3)]
pub struct Balance {
    pub available: u64,
}

const PREVIOUS: SharedRevision<Counter, Limit> = SharedRevision::new(PROGRAM, b"counter");
const CURRENT: SharedRevision<Counter, Balance> = SharedRevision::new(PROGRAM, b"counter");

#[derive(Accounts)]
pub struct Change<'info> {
    pub authority: Signer<'info>,
    #[account(mut)]
    pub counter: UncheckedAccount<'info>,
    pub previous: UncheckedAccount<'info>,
    pub record: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct Register<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    #[account(mut)]
    pub record: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}

#[hopper::program(entrypoint = false)]
pub mod meter {
    use super::*;
    #[instruction(0)]
    pub fn register(ctx: Ctx<Register>) -> ProgramResult {
        CURRENT.register(
            ctx.program_id(),
            ctx.accounts.record.as_account(),
            ctx.accounts.payer.as_account(),
        )
    }

    #[instruction(1)]
    pub fn advance(ctx: Ctx<Change>) -> ProgramResult {
        let accounts = &ctx.accounts;
        let old = PREVIOUS.open(ctx.program_id(), accounts.previous.as_account())?;
        let next = CURRENT.open(ctx.program_id(), accounts.record.as_account())?;
        next.migrate_from(
            &old,
            accounts.counter.as_account(),
            accounts.authority.as_account(),
            |limit| {
                Ok(Balance {
                    available: limit.remaining,
                })
            },
        )
    }
}

hopper::program_manifest! {
    program = meter,
    revisions = [previous = PREVIOUS, record = CURRENT],
}

#[test]
fn records_are_filled_in_wire_order_and_never_overridable() {
    let m = program_manifest();
    let id = PROGRAM.to_bytes();
    let previous = PREVIOUS.address().to_bytes();
    let current = CURRENT.address().to_bytes();
    assert_ne!(previous, current);
    assert_eq!(
        interface_commitment(m),
        interface_commitment(&PROGRAM_MANIFEST)
    );
    let register = InstructionBuilder::new(m, id, "register").unwrap();
    assert_eq!(register.asked_accounts(), ["payer"]);
    let ix = register.account([5; 32]).build().unwrap();
    assert_eq!(
        ix.accounts,
        [
            AccountMeta::new([5; 32], true, true),
            AccountMeta::new(current, false, true),
            AccountMeta::new([0; 32], false, false)
        ]
    );
    let advance = || InstructionBuilder::new(m, id, "advance").unwrap();
    assert_eq!(advance().asked_accounts(), ["authority", "counter"]);
    let ix = advance().account([5; 32]).account([6; 32]).build().unwrap();
    assert_eq!(
        ix.accounts,
        [
            AccountMeta::new([5; 32], true, false),
            AccountMeta::new([6; 32], false, true),
            AccountMeta::new(previous, false, false),
            AccountMeta::new(current, false, false)
        ]
    );
    assert_eq!(
        advance()
            .named("record", previous)
            .account([5; 32])
            .account([6; 32])
            .build()
            .map(|_| ()),
        Err(BuildError::FixedAccountMismatch { index: 3 })
    );
}

#[test]
fn role_errors_stop_export() {
    for role in ["missing", "payer", "system_program", "authority", "record"] {
        let mut fixed = vec![("advance", "record", [0; 32])];
        let error = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            PROGRAM_MANIFEST.add_revision_addresses(&mut fixed, &[(role, [1; 32])]);
        }));
        assert!(error.is_err(), "{role}");
    }
}

#[test]
fn generated_clients_use_the_exported_keys() {
    let manifest = __hopper_spelled_manifest();
    let outputs = [
        ("web3", TsInstructions(&manifest).to_string()),
        ("kit", TsKitClient(&manifest).to_string()),
        ("rust", RsClientGen(&manifest).to_string()),
        ("python", PyInstructions(&manifest).to_string()),
        ("c", CClientGen(&manifest).to_string()),
        ("go", GoClientGen(&manifest).to_string()),
        ("kotlin", KtInstructions(&manifest).to_string()),
    ];
    for (language, text) in outputs {
        for key in [PREVIOUS.address(), CURRENT.address()] {
            let encoded = Base58Address(key.to_bytes()).to_string();
            assert!(text.contains(&encoded), "{language} omitted {encoded}");
        }
        let binding = match language {
            "web3" => "const record = new PublicKey(",
            "kit" => "kitAccountMeta(address(",
            "rust" => "AccountMeta::new_readonly(previous, false)",
            "c" => "out[3].pubkey = HOPPER_ADVANCE_RECORD_ADDRESS;",
            "go" => "accounts.Previous = want",
            "python" => "_hopper_address_bytes(flags[\"address\"])",
            "kotlin" => "val previous = PublicKey(",
            _ => unreachable!(),
        };
        assert!(text.contains(binding), "{language} skipped the binding");
    }
}

#[test]
fn a_resolved_upgrade_consumes_both_records_and_checks_their_contents() {
    use hopper::hopper_runtime::pda;
    use hopper::migration::RevisionSnapshot;
    use hopper_svm::{AccountFixture, HopperSvm};
    use std::vec::Vec;

    let authority = Address::new_from_array([5; 32]);
    let (instance, bump) =
        pda::find_program_address(&[Counter::BOUND_SEED, authority.as_array()], &PROGRAM);
    let ix = InstructionBuilder::new(program_manifest(), PROGRAM.to_bytes(), "advance")
        .unwrap()
        .account(authority.to_bytes())
        .account(instance.to_bytes())
        .build()
        .unwrap();
    let mut data = vec![PREVIOUS.creation_bump(bump)];
    data.extend_from_slice(&u64::MAX.to_le_bytes());
    let payloads = [
        Vec::new(),
        data,
        Limit::LAYOUT_ID.to_vec(),
        Balance::LAYOUT_ID.to_vec(),
    ];
    let mut rows: Vec<_> = ix
        .accounts
        .iter()
        .zip(payloads)
        .map(|(meta, bytes)| {
            let mut row = AccountFixture::with_data(
                Address::new_from_array(meta.pubkey),
                PROGRAM,
                1_000_000,
                bytes,
            );
            if meta.is_signer {
                row = row.signer();
            }
            if meta.is_writable {
                row = row.writable();
            }
            row
        })
        .collect();
    let run = |accounts: &[AccountFixture]| {
        HopperSvm::new().process_instruction(PROGRAM, &ix.data, accounts, |id, views, bytes| {
            meter::process_instruction(&mut Context::new(id, views, bytes))
        })
    };
    let result = run(&rows);
    result.program_result.unwrap();
    fn snapshot(row: &AccountFixture) -> RevisionSnapshot<'_> {
        RevisionSnapshot {
            address: &row.address,
            owner: &row.owner,
            data: &row.data,
        }
    }
    let after = &result.resulting_accounts;
    let current = CURRENT
        .decode(snapshot(&after[1]), &authority, snapshot(&after[3]))
        .unwrap();
    assert_eq!(current.available.get(), u64::MAX);
    assert_eq!(after[1].data.len(), rows[1].data.len());
    assert!(PREVIOUS
        .decode(snapshot(&after[1]), &authority, snapshot(&after[2]))
        .is_err());
    for index in [2, 3] {
        rows[index].data[7] ^= 0x80;
        let failed = run(&rows);
        assert_eq!(failed.program_result, Err(ProgramError::InvalidAccountData));
        assert_eq!(failed.resulting_accounts[1].data, rows[1].data);
        rows[index].data[7] ^= 0x80;
    }
}
