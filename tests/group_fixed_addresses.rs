#![cfg(feature = "proc-macros")]

//! An account of an account group at an address the group fixes.
//!
//! A beekeeper works a row of hives. A hive is its comb, which the program
//! holds for writing, the keeper the comb names, and three accounts that
//! are the same at every hive: the honey house the apiary weighs into, the
//! clock and the System program. The group says so with `address = ..` and
//! with a `Program` field. The manifest export writes each of those
//! addresses on the group's row, and a client writes them for every hive
//! it passes and asks its caller for the comb and the keeper alone.

use hopper::hopper_schema::codama::ManifestJson;
use hopper::hopper_schema::release_binding::interface_commitment;
use hopper::ix::Built;
use hopper::layout::{write_header, HEADER_LEN};
use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm};

#[hopper::error_code]
pub enum ApiaryError {
    NotTheKeeper = 6_700,
    NotTheHoneyHouse = 6_701,
}

/// Where every hive's honey is weighed.
pub const HONEY_HOUSE: Address = Address::new_from_array([0x6b; 32]);

pub mod yard {
    /// The apiary's register, a constant reached by a path.
    pub const BOOK: hopper::prelude::Address = hopper::prelude::Address::new_from_array([0x33; 32]);
}

/// What one hive holds.
#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 81, version = 1)]
pub struct Comb {
    pub keeper: Address,
    pub frames: WireU64,
    pub drawn: WireU64,
}

/// One hive.
#[derive(AccountGroup)]
pub struct Hive<'info> {
    /// The hive's comb.
    #[account(mut)]
    pub comb: StateMut<'info, Comb>,
    /// Who keeps the hive: the account the comb names, so a different one
    /// at each hive.
    #[account(address = comb.keeper @ ApiaryError::NotTheKeeper)]
    pub keeper: UncheckedAccount<'info>,
    /// Where the honey is weighed. A constant, by its name.
    #[account(mut, address = HONEY_HOUSE @ ApiaryError::NotTheHoneyHouse)]
    pub honey_house: UncheckedAccount<'info>,
    /// The clock. A literal.
    #[account(address = hopper::address!("SysvarC1ock11111111111111111111111111111111"))]
    pub clock: UncheckedAccount<'info>,
    /// A program, at its type's address.
    pub system_program: Program<'info, System>,
}

/// A mark in the apiary's register. Its one account is fixed, so nothing
/// differs from one mark to the next.
#[derive(AccountGroup)]
pub struct Mark<'info> {
    #[account(address = yard::BOOK)]
    pub yard_book: UncheckedAccount<'info>,
}

/// Always two hives.
#[derive(Accounts)]
pub struct Inspect<'info> {
    pub beekeeper: Signer<'info>,
    pub hives: [Hive<'info>; 2],
}

/// As many hives as the transaction brings.
#[derive(Accounts)]
pub struct Harvest<'info> {
    pub beekeeper: Signer<'info>,
    pub hives: Rest<Hive<'info>, 3>,
}

/// A mark, then hives taken in turn.
#[derive(Accounts)]
pub struct Smoke<'info> {
    pub beekeeper: Signer<'info>,
    pub marks: [Mark<'info>; 1],
    pub hives: InTurn<'info, Hive<'info>, 3>,
}

#[hopper::program(entrypoint = false)]
pub mod apiary {
    use super::*;

    /// Note on the first hive how many frames the second has.
    #[instruction(0)]
    pub fn inspect(ctx: Ctx<Inspect>) -> ProgramResult {
        let [first, second] = &mut ctx.accounts.hives;
        first.comb.drawn.set(second.comb.frames.get());
        Ok(())
    }

    /// Draw `frames` from every hive brought.
    #[instruction(1)]
    pub fn harvest(ctx: Ctx<Harvest>, frames: u64) -> ProgramResult {
        for hive in ctx.accounts.hives.iter_mut() {
            hive.comb.drawn.checked_add_assign(frames)?;
        }
        Ok(())
    }

    /// Number the hives in the order they are taken.
    #[instruction(2)]
    pub fn smoke(ctx: Ctx<Smoke>) -> ProgramResult {
        let mut taken = 0u64;
        while let Some(mut hive) = ctx.accounts.hives.next()? {
            taken += 1;
            hive.comb.drawn.set(taken);
        }
        Ok(())
    }
}

hopper::program_manifest! {
    program = apiary,
    name = "apiary",
    version = "0.1.0",
    layouts = [Comb],
    errors = [ApiaryError],
}

const PROGRAM: Address = Address::new_from_array([9; 32]);
const SYSTEM: Address = Address::new_from_array([0; 32]);
const BEEKEEPER: Address = Address::new_from_array([1; 32]);
const CLOCK: Address = hopper::address!("SysvarC1ock11111111111111111111111111111111");
const ELSEWHERE: Address = Address::new_from_array([0x7e; 32]);
const BODY: usize = HEADER_LEN;
const COMB_FRAMES: usize = 32;
const COMB_DRAWN: usize = 40;

/// The comb and the keeper of hive `n`.
const fn comb(n: u8) -> Address {
    Address::new_from_array([0x10 + n; 32])
}
const fn keeper(n: u8) -> Address {
    Address::new_from_array([0x40 + n; 32])
}

/// Hive `n` as the program's own keys spell it, every account named.
const fn hive(n: u8) -> HiveKeys {
    HiveKeys {
        comb: comb(n),
        keeper: keeper(n),
        honey_house: HONEY_HOUSE,
        clock: CLOCK,
        system_program: SYSTEM,
    }
}

fn comb_at(n: u8) -> AccountFixture {
    let mut data = vec![0u8; Comb::LEN];
    write_header(&mut data, Comb::DISC, Comb::VERSION, &Comb::LAYOUT_ID).unwrap();
    data[BODY..BODY + 32].copy_from_slice(keeper(n).as_array());
    data[BODY + COMB_FRAMES..BODY + COMB_FRAMES + 8]
        .copy_from_slice(&(10 * u64::from(n)).to_le_bytes());
    AccountFixture::with_data(comb(n), PROGRAM, 1_000_000, data)
}

/// Every account a test may name. The built instruction decides who signs
/// and what is written.
fn apiary_pool() -> std::vec::Vec<AccountFixture> {
    let plain = |address: Address| AccountFixture::new(address, SYSTEM, 1, 0);
    let mut accounts = vec![
        plain(BEEKEEPER),
        plain(HONEY_HOUSE),
        plain(CLOCK),
        plain(SYSTEM).executable(),
        plain(ELSEWHERE).executable(),
        plain(yard::BOOK),
    ];
    for n in 1..=3u8 {
        accounts.push(comb_at(n));
        accounts.push(plain(keeper(n)));
    }
    accounts
}

fn drive_apiary<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    apiary::process_instruction(&mut Context::new(program_id, accounts, instruction_data))
}

fn run_apiary<const A: usize, const D: usize>(
    instruction: &Built<A, D>,
) -> hopper_svm::ProcessResult {
    HopperSvm::new().process_built(instruction, &apiary_pool(), drive_apiary)
}

fn drawn(result: &hopper_svm::ProcessResult, n: u8) -> u64 {
    let account = result
        .resulting_accounts
        .iter()
        .find(|account| account.address == comb(n))
        .expect("the comb was passed");
    u64::from_le_bytes(
        account.data[BODY + COMB_DRAWN..BODY + COMB_DRAWN + 8]
            .try_into()
            .unwrap(),
    )
}

/// What the manifest export collects from the groups before it prints.
fn group_addresses() -> std::vec::Vec<(&'static str, &'static str, &'static str, [u8; 32])> {
    let mut found = std::vec::Vec::new();
    apiary::__hopper_visit_group_addresses(&mut |instruction, group, account, address| {
        found.push((instruction, group, account, address));
    });
    found
}

#[test]
fn the_export_writes_each_address_a_group_fixes() {
    // A constant, a literal and a program type, at every instruction that
    // takes the group. Nothing for the comb, and nothing for the keeper,
    // whose address is read from the comb.
    let honey = *HONEY_HOUSE.as_array();
    let clock = *CLOCK.as_array();
    let hives = |instruction: &'static str| {
        [
            (instruction, "hives", "honey_house", honey),
            (instruction, "hives", "clock", clock),
            (instruction, "hives", "system_program", [0u8; 32]),
        ]
    };
    let mut expected = std::vec::Vec::new();
    expected.extend(hives("inspect"));
    expected.extend(hives("harvest"));
    expected.push(("smoke", "marks", "yard_book", [0x33; 32]));
    expected.extend(hives("smoke"));
    assert_eq!(group_addresses(), expected);

    let manifest = PROGRAM_MANIFEST.with_group_addresses(&group_addresses());
    let groups_of = |name: &str| {
        manifest
            .instructions
            .iter()
            .find(|ix| ix.name == name)
            .unwrap()
            .typed_groups()
    };
    for name in ["inspect", "harvest", "smoke"] {
        let hives = groups_of(name)
            .iter()
            .find(|group| group.name == "hives")
            .unwrap();
        let addresses: std::vec::Vec<_> = hives
            .accounts
            .iter()
            .map(|account| (account.name, account.address))
            .collect();
        assert_eq!(
            addresses,
            [
                ("comb", None),
                ("keeper", None),
                ("honey_house", Some(honey)),
                ("clock", Some(clock)),
                ("system_program", Some([0u8; 32])),
            ],
            "{name}"
        );
        // A client is asked for the two that differ from hive to hive.
        assert_eq!(hives.asked_len(), 2, "{name}");
        assert_eq!(hives.fixed_address(&hives.accounts[0]), None);
        assert_eq!(hives.fixed_address(&hives.accounts[2]), Some(honey));
        // The flags are the group's own, fixed or not.
        assert!(hives.accounts[2].writable && !hives.accounts[3].writable);
    }

    // A group that fixes every account still has its row say so, and a
    // client asks for the account all the same: keys with nothing in them
    // could not be passed once for each group.
    let marks = groups_of("smoke")[0];
    assert_eq!(marks.name, "marks");
    assert_eq!(marks.accounts[0].address, Some([0x33; 32]));
    assert_eq!(marks.fixed_address(&marks.accounts[0]), None);
    assert_eq!(marks.asked_len(), 1);

    // The rows the program is compiled with carry no address, and the
    // release binding does not commit to one: the export changes neither.
    assert!(PROGRAM_MANIFEST
        .instructions
        .iter()
        .all(|ix| ix.typed_groups().iter().all(|group| group
            .accounts
            .iter()
            .all(|account| account.address.is_none()))));
    assert_eq!(
        interface_commitment(&manifest),
        interface_commitment(&PROGRAM_MANIFEST)
    );

    // `program_manifest()` hands a caller that links the program the same
    // rows the export prints.
    assert_eq!(
        ManifestJson(program_manifest()).to_string(),
        ManifestJson(&manifest).to_string()
    );

    // The row says it in base58, which is the literal the group spells.
    let json: serde_json::Value =
        serde_json::from_str(&ManifestJson(&manifest).to_string()).unwrap();
    let rows = json["instructions"][0]["accountGroups"][0]["accounts"]
        .as_array()
        .unwrap();
    let text = |at: usize| {
        rows[at]
            .get("address")
            .map(|address| address.as_str().unwrap())
    };
    assert_eq!(text(0), None);
    assert_eq!(text(1), None);
    assert_eq!(text(3), Some("SysvarC1ock11111111111111111111111111111111"));
    assert_eq!(text(4), Some("11111111111111111111111111111111"));
    // A manifest read back from that JSON is the one that was written.
    assert_eq!(rows[2]["writable"], true);
    assert_eq!(rows[2]["name"], "honey_house");
}

#[test]
fn the_program_takes_the_address_in_the_manifest_and_no_other() {
    let inspect = |first: HiveKeys, second: HiveKeys| {
        apiary::ix::inspect(
            &PROGRAM,
            InspectKeys {
                beekeeper: BEEKEEPER,
                hives: [first, second],
            },
        )
    };
    let result = run_apiary(&inspect(hive(1), hive(2)));
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(drawn(&result, 1), 20);

    let refused = |first: HiveKeys| run_apiary(&inspect(first, hive(2))).program_result;
    assert_eq!(
        refused(HiveKeys {
            honey_house: ELSEWHERE,
            ..hive(1)
        }),
        Err(ApiaryError::NotTheHoneyHouse.into())
    );
    assert_eq!(
        refused(HiveKeys {
            clock: ELSEWHERE,
            ..hive(1)
        }),
        Err(ProgramError::InvalidAccountData)
    );
    assert_eq!(
        refused(HiveKeys {
            system_program: ELSEWHERE,
            ..hive(1)
        }),
        Err(ProgramError::IncorrectProgramId)
    );
    // The keeper is read from the comb: another hive's keeper is refused,
    // and no export can say which address it is.
    assert_eq!(
        refused(HiveKeys {
            keeper: keeper(2),
            ..hive(1)
        }),
        Err(ApiaryError::NotTheKeeper.into())
    );

    // The other two forms bind the same group.
    let harvest = apiary::ix::harvest(
        &PROGRAM,
        HarvestKeys {
            beekeeper: BEEKEEPER,
            hives: RestKeys::from_slice(&[hive(1), hive(3)]).unwrap(),
        },
        4,
    );
    let result = run_apiary(&harvest);
    assert_eq!(result.program_result, Ok(()));
    assert_eq!((drawn(&result, 1), drawn(&result, 3)), (4, 4));

    let smoke = apiary::ix::smoke(
        &PROGRAM,
        SmokeKeys {
            beekeeper: BEEKEEPER,
            marks: [MarkKeys {
                yard_book: yard::BOOK,
            }],
            hives: RestKeys::from_slice(&[hive(2), hive(3), hive(1)]).unwrap(),
        },
    );
    let result = run_apiary(&smoke);
    assert_eq!(result.program_result, Ok(()));
    assert_eq!(
        (drawn(&result, 2), drawn(&result, 3), drawn(&result, 1)),
        (1, 2, 3)
    );
}

/// A caller that links the program builds from `program_manifest()`, and
/// passes the accounts of a group that differ.
#[test]
fn a_builder_working_from_the_manifest_fills_the_fixed_accounts_of_a_group() {
    use hopper_sdk::builder::{BuildError, InstructionBuilder};

    let key = |address: Address| *address.as_array();
    let inspect = || InstructionBuilder::new(program_manifest(), key(PROGRAM), "inspect").unwrap();
    let asked = |n: u8| [key(comb(n)), key(keeper(n))];
    let built = inspect()
        .account(key(BEEKEEPER))
        .group("hives", &asked(1))
        .group("hives", &asked(2))
        .build()
        .unwrap();

    // The same accounts, in the same order and with the same flags, as the
    // program's own builder writes from keys that name all five.
    let own = apiary::ix::inspect(
        &PROGRAM,
        InspectKeys {
            beekeeper: BEEKEEPER,
            hives: [hive(1), hive(2)],
        },
    );
    let own_metas: std::vec::Vec<_> = own
        .accounts()
        .iter()
        .map(|meta| (*meta.address.as_array(), meta.is_signer, meta.is_writable))
        .collect();
    let built_metas: std::vec::Vec<_> = built
        .accounts
        .iter()
        .map(|meta| (meta.pubkey, meta.is_signer, meta.is_writable))
        .collect();
    assert_eq!(built_metas, own_metas);
    assert_eq!(built_metas.len(), 11);
    assert_eq!(built_metas[3], (key(HONEY_HOUSE), false, true));
    assert_eq!(built_metas[4], (key(CLOCK), false, false));
    assert_eq!(built_metas[5], (key(SYSTEM), false, false));

    // A whole group works too, when the fixed accounts are the ones the
    // program takes.
    let whole = |n: u8, clock: Address| {
        [
            key(comb(n)),
            key(keeper(n)),
            key(HONEY_HOUSE),
            key(clock),
            key(SYSTEM),
        ]
    };
    let again = inspect()
        .account(key(BEEKEEPER))
        .group("hives", &whole(1, CLOCK))
        .group("hives", &asked(2))
        .build()
        .unwrap();
    assert_eq!(again.accounts, built.accounts);
    assert_eq!(
        inspect()
            .account(key(BEEKEEPER))
            .group("hives", &asked(1))
            .group("hives", &whole(2, ELSEWHERE))
            .build()
            .unwrap_err(),
        BuildError::GroupFixedAccountMismatch {
            index: 1,
            account: 3
        }
    );
    // Part of a group is neither.
    assert_eq!(
        inspect()
            .account(key(BEEKEEPER))
            .group("hives", &asked(1))
            .group("hives", &[key(comb(2))])
            .build()
            .unwrap_err(),
        BuildError::GroupSizeMismatch {
            index: 1,
            expected: 2,
            got: 1
        }
    );

    // A mark's one account is asked for, fixed as it is.
    let smoke = InstructionBuilder::new(program_manifest(), key(PROGRAM), "smoke")
        .unwrap()
        .account(key(BEEKEEPER))
        .group("marks", &[key(yard::BOOK)])
        .group("hives", &asked(3))
        .build()
        .unwrap();
    assert_eq!(smoke.accounts.len(), 7);
    assert_eq!(smoke.accounts[1].pubkey, key(yard::BOOK));
    assert_eq!(
        InstructionBuilder::new(program_manifest(), key(PROGRAM), "smoke")
            .unwrap()
            .account(key(BEEKEEPER))
            .group("marks", &[])
            .build()
            .unwrap_err(),
        BuildError::GroupSizeMismatch {
            index: 0,
            expected: 1,
            got: 0
        }
    );
}

/// Every client asks for the comb and the keeper of a hive, and writes the
/// three accounts the group fixes. A mark is still asked for whole.
#[test]
fn every_client_asks_for_the_comb_and_the_keeper_alone() {
    use hopper::hopper_schema::c_client::CClientGen;
    use hopper::hopper_schema::clientgen::{KtInstructions, TsInstructions, TsKitClient};
    use hopper::hopper_schema::python_client::PyInstructions;
    use hopper::hopper_schema::rust_client::RsClientGen;

    const HONEY: &str = "8EKdKDq6GunEvgmJfxuK8fad7zWY4oTjnfKDEfo6weWe";
    const CLOCK_TEXT: &str = "SysvarC1ock11111111111111111111111111111111";
    const SYSTEM_TEXT: &str = "11111111111111111111111111111111";
    let manifest = program_manifest();
    // The compiled manifest knows none of it, so a client written from
    // that one asks for all five.
    let compiled = TsInstructions(&PROGRAM_MANIFEST).to_string();
    assert!(
        compiled.contains("  honeyHouse: PublicKey;\n"),
        "{compiled}"
    );

    let web3 = TsInstructions(manifest).to_string();
    assert!(
        web3.contains("export interface HiveKeys {\n  comb: PublicKey;\n  keeper: PublicKey;\n}\n"),
        "{web3}"
    );
    for (address, writable) in [(HONEY, true), (CLOCK_TEXT, false), (SYSTEM_TEXT, false)] {
        let line = format!(
            "      {{ pubkey: new PublicKey(\"{address}\"), isSigner: false, isWritable: {writable} }},\n"
        );
        assert_eq!(web3.matches(line.as_str()).count(), 3, "{web3}");
    }
    assert!(
        web3.contains("export interface MarkKeys {\n  yardBook: PublicKey;\n}\n"),
        "{web3}"
    );
    assert!(
        web3.contains("      { pubkey: group.yardBook, isSigner: false, isWritable: false },\n"),
        "{web3}"
    );

    let kit = TsKitClient(manifest).to_string();
    assert!(
        kit.contains("export interface HiveKeys {\n  comb: Address;\n  keeper: Address;\n}\n"),
        "{kit}"
    );
    assert!(
        kit.contains(&format!(
            "      kitAccountMeta(group.keeper, programId, false, false, false),\n      \
             kitAccountMeta(address(\"{HONEY}\"), programId, false, true, false),\n      \
             kitAccountMeta(address(\"{CLOCK_TEXT}\"), programId, false, false, false),\n      \
             kitAccountMeta(address(\"{SYSTEM_TEXT}\"), programId, false, false, false),\n"
        )),
        "{kit}"
    );
    assert!(
        kit.contains("export interface MarkKeys {\n  yardBook: Address;\n}\n"),
        "{kit}"
    );

    let kotlin = KtInstructions(manifest).to_string();
    assert!(
        kotlin.contains(
            "data class HiveKeys(\n    val comb: PublicKey,\n    val keeper: PublicKey,\n)\n"
        ),
        "{kotlin}"
    );
    assert!(
        kotlin.contains(&format!(
            "        keys.add(AccountMeta(group.keeper, signer = false, writable = false))\n        \
             keys.add(AccountMeta(PublicKey(\"{HONEY}\"), signer = false, writable = true))\n        \
             keys.add(AccountMeta(PublicKey(\"{CLOCK_TEXT}\"), signer = false, writable = false))\n        \
             keys.add(AccountMeta(PublicKey(\"{SYSTEM_TEXT}\"), signer = false, writable = false))\n"
        )),
        "{kotlin}"
    );
    assert!(
        kotlin.contains("data class MarkKeys(\n    val yardBook: PublicKey,\n)\n"),
        "{kotlin}"
    );

    let rust = RsClientGen(manifest).to_string();
    assert!(
        rust.contains("pub struct HiveKeys {\n    pub comb: Pubkey,\n    pub keeper: Pubkey,\n}\n"),
        "{rust}"
    );
    assert!(
        rust.contains(&format!(
            "    // {HONEY}\n    let fixed_hives_honey_house = Pubkey::new_from_array([107, 107, "
        )),
        "{rust}"
    );
    assert!(
        rust.contains(
            "        account_metas.push(AccountMeta::new_readonly(group.keeper, false));\n        \
             account_metas.push(AccountMeta::new(fixed_hives_honey_house, false));\n        \
             account_metas.push(AccountMeta::new_readonly(fixed_hives_clock, false));\n        \
             account_metas.push(AccountMeta::new_readonly(fixed_hives_system_program, false));\n"
        ),
        "{rust}"
    );
    assert!(
        rust.contains("pub struct MarkKeys {\n    pub yard_book: Pubkey,\n}\n"),
        "{rust}"
    );

    let c = CClientGen(manifest).to_string();
    assert!(
        c.contains(
            "typedef struct {\n    HopperPubkey comb;\n    HopperPubkey keeper;\n} HopperHiveKeys;\n"
        ),
        "{c}"
    );
    assert!(
        c.contains(&format!(
            "/* `honey_house` is at one address in every group: {HONEY} */\n\
             static const HopperPubkey HOPPER_HIVE_KEYS_HONEY_HOUSE_ADDRESS = {{{{107u, 107u, "
        )),
        "{c}"
    );
    // The constants are written once, however many instructions take hives.
    assert_eq!(
        c.matches("static const HopperPubkey HOPPER_HIVE_KEYS_")
            .count(),
        3,
        "{c}"
    );
    for constant in ["HONEY_HOUSE", "CLOCK", "SYSTEM_PROGRAM"] {
        let line = format!("        out[at].pubkey = HOPPER_HIVE_KEYS_{constant}_ADDRESS;\n");
        assert_eq!(c.matches(line.as_str()).count(), 3, "{c}");
    }
    assert!(
        c.contains("typedef struct {\n    HopperPubkey yard_book;\n} HopperMarkKeys;\n"),
        "{c}"
    );
    assert!(!c.contains("HOPPER_MARK_KEYS_"), "{c}");

    let python = PyInstructions(manifest).to_string();
    assert!(
        python.contains(&format!(
            "        (\"keeper\", {{\"writable\": False, \"signer\": False}}),\n        \
             (\"honey_house\", {{\"writable\": True, \"signer\": False, \"address\": \"{HONEY}\"}}),\n        \
             (\"clock\", {{\"writable\": False, \"signer\": False, \"address\": \"{CLOCK_TEXT}\"}}),\n        \
             (\"system_program\", {{\"writable\": False, \"signer\": False, \"address\": \"{SYSTEM_TEXT}\"}}),\n"
        )),
        "{python}"
    );
    assert!(
        python.contains("        (\"yard_book\", {\"writable\": False, \"signer\": False}),\n"),
        "{python}"
    );
}
