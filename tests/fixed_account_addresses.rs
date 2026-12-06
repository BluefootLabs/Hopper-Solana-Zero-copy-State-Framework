#![cfg(feature = "proc-macros")]

//! An account the program takes at one address has that address in the
//! manifest.
//!
//! The context macro sees a program type or the name of a constant, and
//! neither says what the address is. The manifest export, where both have a
//! value, writes the address into the account's row. The program is then
//! offered each address, and takes that one and no other.

use hopper::hopper_schema::codama::ManifestJson;
use hopper::hopper_schema::release_binding::interface_commitment;
use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm};

/// Where the harbour dues are paid.
pub const TOLL_HOUSE: Address = Address::new_from_array([0x2a; 32]);

pub mod marks {
    /// The harbour office, a constant reached by a path.
    pub const OFFICE: hopper::prelude::Address =
        hopper::prelude::Address::new_from_array([0x51; 32]);
}

/// A context another one takes whole.
#[derive(Accounts)]
pub struct Stamp<'info> {
    #[account(address = marks::OFFICE)]
    pub office: UncheckedAccount<'info>,
}

#[derive(Accounts)]
#[instruction(pilot: Address)]
pub struct Moor<'info> {
    pub captain: Signer<'info>,
    /// A literal.
    #[account(address = hopper::address!("Sysvar1nstructions1111111111111111111111111"))]
    pub instructions: UncheckedAccount<'info>,
    /// A constant, by its name.
    #[account(address = TOLL_HOUSE)]
    pub toll_house: UncheckedAccount<'info>,
    /// An argument: a different address from one call to the next.
    #[account(address = pilot)]
    pub pilot_boat: UncheckedAccount<'info>,
    /// Derived, and a fixed account is one of its seeds.
    #[account(seeds = [b"berth", toll_house], bump)]
    pub berth: UncheckedAccount<'info>,
    /// Left out, an optional account is at the program's own address.
    pub tug: Option<Program<'info, System>>,
    /// A program, at its type's address.
    pub system_program: Program<'info, System>,
    #[composite]
    pub stamp: Stamp<'info>,
}

/// The same context twice gives two accounts one name, and then no row is
/// the one a nested `office` means.
#[derive(Accounts)]
pub struct Survey<'info> {
    #[composite]
    pub first: Stamp<'info>,
    #[composite]
    pub second: Stamp<'info>,
}

/// The program's own account, checked against the id it runs under. No
/// export can print that address, and no caller needs to pass it.
#[derive(Accounts)]
pub struct Careen<'info> {
    pub captain: Signer<'info>,
    #[account(address = *ctx.program_id())]
    pub yard: UncheckedAccount<'info>,
}

#[hopper::program(entrypoint = false)]
pub mod quay {
    use super::*;

    #[instruction(0, ctx_args = 1)]
    pub fn moor(_ctx: Ctx<Moor>, pilot: Address) -> ProgramResult {
        assert_eq!(pilot, PILOT);
        Ok(())
    }

    #[instruction(1)]
    pub fn survey(_ctx: Ctx<Survey>) -> ProgramResult {
        Ok(())
    }

    #[instruction(2)]
    pub fn careen(_ctx: Ctx<Careen>) -> ProgramResult {
        Ok(())
    }
}

hopper::program_manifest! { program = quay, layouts = [], events = [] }

const PROGRAM: Address = Address::new_from_array([9; 32]);
const CAPTAIN: Address = Address::new_from_array([1; 32]);
const PILOT: Address = Address::new_from_array([3; 32]);
const SYSTEM: Address = Address::new_from_array([0; 32]);
const INSTRUCTIONS: Address = hopper::address!("Sysvar1nstructions1111111111111111111111111");

/// What the manifest export collects before it prints.
fn fixed() -> std::vec::Vec<(&'static str, &'static str, [u8; 32])> {
    let mut fixed = std::vec::Vec::new();
    quay::__hopper_visit_fixed_addresses(&mut |instruction, role, address| {
        fixed.push((instruction, role, address));
    });
    fixed
}

#[test]
fn the_export_writes_each_address_the_program_fixes() {
    // A literal, a constant, a program type and a constant in a nested
    // context. Nothing for the argument, the derived account, the optional
    // program or a name two accounts share.
    assert_eq!(
        fixed(),
        [
            ("moor", "instructions", *INSTRUCTIONS.as_array()),
            ("moor", "toll_house", *TOLL_HOUSE.as_array()),
            ("moor", "system_program", *SYSTEM.as_array()),
            ("moor", "office", *marks::OFFICE.as_array()),
        ]
    );

    let manifest = PROGRAM_MANIFEST.with_account_addresses(&fixed());
    let moor = manifest
        .instructions
        .iter()
        .find(|ix| ix.name == "moor")
        .unwrap();
    let address = |name: &str| {
        moor.accounts
            .iter()
            .find(|account| account.name == name)
            .unwrap()
            .address
    };
    assert_eq!(address("instructions"), Some(*INSTRUCTIONS.as_array()));
    assert_eq!(address("toll_house"), Some([0x2a; 32]));
    assert_eq!(address("system_program"), Some([0; 32]));
    assert_eq!(address("office"), Some([0x51; 32]));
    for name in ["captain", "pilot_boat", "berth", "tug"] {
        assert_eq!(address(name), None, "{name}");
    }

    // The rows the program is compiled with carry no address, and the
    // release binding does not commit to one: the export changes neither.
    assert!(PROGRAM_MANIFEST
        .instructions
        .iter()
        .all(|ix| ix.accounts.iter().all(|account| account.address.is_none())));
    assert_eq!(
        interface_commitment(&manifest),
        interface_commitment(&PROGRAM_MANIFEST)
    );

    // The row says it in base58, which is the literal the context spells.
    let json: serde_json::Value =
        serde_json::from_str(&ManifestJson(&manifest).to_string()).unwrap();
    let rows = |ix: usize| json["instructions"][ix]["accounts"].as_array().unwrap();
    let text = |name: &str| {
        rows(0)
            .iter()
            .find(|row| row["name"] == name)
            .unwrap()
            .get("address")
            .map(|address| address.as_str().unwrap().to_owned())
    };
    assert_eq!(
        text("instructions").as_deref(),
        Some("Sysvar1nstructions1111111111111111111111111")
    );
    assert_eq!(
        text("system_program").as_deref(),
        Some("11111111111111111111111111111111")
    );
    assert_eq!(text("berth"), None);
    assert_eq!(text("tug"), None);
    assert_eq!(rows(1).len(), 2);
    assert!(rows(1).iter().all(|row| row.get("address").is_none()));
}

#[test]
fn the_program_takes_the_address_in_the_manifest_and_no_other() {
    let berth = hopper::pda::find_program_address(&[b"berth", TOLL_HOUSE.as_array()], &PROGRAM).0;
    let run = |instructions: Address, toll_house: Address, system: Address, office: Address| {
        let plain = |address: Address| AccountFixture::new(address, SYSTEM, 1, 0);
        let accounts = [
            plain(CAPTAIN).signer(),
            plain(instructions),
            plain(toll_house),
            plain(PILOT),
            plain(berth),
            // The tug is left out.
            plain(PROGRAM).executable(),
            plain(system).executable(),
            plain(office),
        ];
        let wire = [&[0][..], PILOT.as_array()].concat();
        HopperSvm::new()
            .process_instruction(PROGRAM, &wire, &accounts, |id, views, bytes| {
                quay::process_instruction(&mut Context::new(id, views, bytes))
            })
            .program_result
    };
    let elsewhere = Address::new_from_array([4; 32]);
    assert_eq!(run(INSTRUCTIONS, TOLL_HOUSE, SYSTEM, marks::OFFICE), Ok(()));
    assert_eq!(
        run(elsewhere, TOLL_HOUSE, SYSTEM, marks::OFFICE),
        Err(ProgramError::InvalidAccountData)
    );
    assert_eq!(
        run(INSTRUCTIONS, elsewhere, SYSTEM, marks::OFFICE),
        Err(ProgramError::InvalidAccountData)
    );
    assert_eq!(
        run(INSTRUCTIONS, TOLL_HOUSE, elsewhere, marks::OFFICE),
        Err(ProgramError::IncorrectProgramId)
    );
    assert_eq!(
        run(INSTRUCTIONS, TOLL_HOUSE, SYSTEM, elsewhere),
        Err(ProgramError::InvalidAccountData)
    );
}

/// A caller that links the program builds from `program_manifest()`, and is
/// asked for the accounts nothing places.
#[test]
fn a_builder_working_from_the_manifest_is_asked_for_the_rest() {
    use hopper_sdk::builder::{AccountMeta, BuildError, InstructionBuilder};

    // Read once. No seed of this program is a constant, so these are the
    // rows the export prints.
    let manifest = program_manifest();
    assert!(core::ptr::eq(manifest, program_manifest()));
    assert_eq!(
        ManifestJson(manifest).to_string(),
        ManifestJson(&PROGRAM_MANIFEST.with_account_addresses(&fixed())).to_string()
    );

    let key = |address: Address| *address.as_array();
    let moor = || {
        InstructionBuilder::new(manifest, key(PROGRAM), "moor")
            .unwrap()
            .arg(PILOT.as_array())
    };
    // The literal, the constant, the program and the nested constant are
    // fixed, and the berth is derived from one of them.
    assert_eq!(moor().asked_accounts(), ["captain", "pilot_boat", "tug"]);

    let built = moor()
        .named("pilot_boat", key(PILOT))
        .named("captain", key(CAPTAIN))
        .absent("tug")
        .build()
        .unwrap();
    let berth = hopper::pda::find_program_address(&[b"berth", TOLL_HOUSE.as_array()], &PROGRAM).0;
    let meta = |address: Address, signer| AccountMeta::new(key(address), signer, false);
    assert_eq!(
        built.accounts,
        [
            meta(CAPTAIN, true),
            meta(INSTRUCTIONS, false),
            meta(TOLL_HOUSE, false),
            meta(PILOT, false),
            meta(berth, false),
            // The tug, left out.
            meta(PROGRAM, false),
            meta(SYSTEM, false),
            meta(marks::OFFICE, false),
        ]
    );
    assert_eq!(built.data, [&[0][..], PILOT.as_array()].concat());
    // In order, the program's own address is the tug left out.
    let in_order = moor()
        .account(key(CAPTAIN))
        .account(key(PILOT))
        .account(key(PROGRAM))
        .build()
        .unwrap();
    assert_eq!(in_order.accounts, built.accounts);

    // The program takes what was built.
    let accounts: std::vec::Vec<AccountFixture> = built
        .accounts
        .iter()
        .map(|meta| {
            let address = Address::new_from_array(meta.pubkey);
            let mut fixture = AccountFixture::new(address, SYSTEM, 1, 0);
            fixture.is_signer = meta.is_signer;
            fixture.is_writable = meta.is_writable;
            if address == PROGRAM || address == SYSTEM {
                fixture.executable()
            } else {
                fixture
            }
        })
        .collect();
    let result = HopperSvm::new()
        .process_instruction(PROGRAM, &built.data, &accounts, |id, views, bytes| {
            quay::process_instruction(&mut Context::new(id, views, bytes))
        })
        .program_result;
    assert_eq!(result, Ok(()));

    // An address the program would refuse is refused before it is sent.
    assert_eq!(
        moor()
            .named("toll_house", [4; 32])
            .account(key(CAPTAIN))
            .account(key(PILOT))
            .account(key(PROGRAM))
            .build()
            .map(|_| ()),
        Err(BuildError::FixedAccountMismatch { index: 2 })
    );
    // The captain is not an account a call can leave out.
    assert_eq!(
        moor().absent("captain").build().map(|_| ()),
        Err(BuildError::AccountNotOptional { index: 0 })
    );
}

/// An account checked against the id the program runs under is the program,
/// whatever the field is called. A client writes the program id there.
#[test]
fn the_program_itself_is_written_by_the_client() {
    use hopper::hopper_schema::clientgen::TsInstructions;
    use hopper::hopper_schema::AccountPlacement;
    use hopper_sdk::builder::{AccountMeta, BuildError, InstructionBuilder};

    let manifest = program_manifest();
    let careen = manifest
        .instructions
        .iter()
        .find(|ix| ix.name == "careen")
        .unwrap();
    // The export has no address for it: the id is not known there.
    assert!(fixed()
        .iter()
        .all(|(instruction, _, _)| *instruction != "careen"));
    assert_eq!(careen.accounts[1].address, None);
    assert_eq!(
        manifest.account_placement(careen, 0),
        AccountPlacement::Asked
    );
    assert_eq!(
        manifest.account_placement(careen, 1),
        AccountPlacement::Program
    );
    // The optional program of `moor` is not it: left out it is the program's
    // address, and passed it is another.
    let moor = &manifest.instructions[0];
    assert_eq!(manifest.account_placement(moor, 5), AccountPlacement::Asked);

    let key = |address: Address| *address.as_array();
    let builder = || InstructionBuilder::new(manifest, key(PROGRAM), "careen").unwrap();
    assert_eq!(builder().asked_accounts(), ["captain"]);
    let built = builder().account(key(CAPTAIN)).build().unwrap();
    assert_eq!(
        built.accounts,
        [
            AccountMeta::new(key(CAPTAIN), true, false),
            AccountMeta::new(key(PROGRAM), false, false),
        ]
    );
    // Another address there is refused before it is sent.
    assert_eq!(
        builder()
            .named("yard", [4; 32])
            .account(key(CAPTAIN))
            .build()
            .map(|_| ()),
        Err(BuildError::FixedAccountMismatch { index: 1 })
    );

    // The program takes its own account there and no other.
    let run = |yard: Address| {
        let plain = |address: Address| AccountFixture::new(address, SYSTEM, 1, 0);
        HopperSvm::new()
            .process_instruction(
                PROGRAM,
                &built.data,
                &[plain(CAPTAIN).signer(), plain(yard).executable()],
                |id, views, bytes| quay::process_instruction(&mut Context::new(id, views, bytes)),
            )
            .program_result
    };
    assert_eq!(run(PROGRAM), Ok(()));
    assert_eq!(
        run(Address::new_from_array([4; 32])),
        Err(ProgramError::InvalidAccountData)
    );

    // A generated client leaves it out of what it asks for.
    let web3 = TsInstructions(manifest).to_string();
    assert!(
        web3.contains("export interface CareenAccounts {\n  captain: PublicKey;\n}\n"),
        "{web3}"
    );
    assert!(web3.contains("  const yard = programId;\n"), "{web3}");
}
