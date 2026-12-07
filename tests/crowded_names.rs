#![cfg(feature = "proc-macros")]

//! Two names of one spelling.
//!
//! A fundraiser keeps a pledge for each backer, and the instruction that
//! adds to one is called what the account is: `pledge`. The pledge holds
//! its `total`. Nothing about that troubles the program. A generated
//! client is one flat list of names, though, and there `PLEDGE_DISC` is
//! the account's discriminator and the instruction's tag, and
//! `PLEDGE_TOTAL_SIZE` is the size of the account and of its field.
//!
//! The client gives each name to the first that asks for it, and the
//! later one takes an underscore.
//!
//! The program also logs a receipt for each pledge, in a module of its
//! own, and calls that `Pledge` too. A Python module has one class for
//! the account and one for the event, and Python lets the second class of
//! a name replace the first without a word.

use hopper::ix::Built;
use hopper::layout::{write_header, HEADER_LEN};
use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm};

/// What one backer has promised.
#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 61, version = 1)]
pub struct Pledge {
    /// Who made it.
    pub backer: Address,
    /// Everything promised so far.
    pub total: WireU64,
}

/// What the program logs.
pub mod receipts {
    use hopper::prelude::*;

    /// A pledge that was made: how much was added and what it came to.
    #[hopper::pod]
    #[hopper::event(tag = 1)]
    #[derive(Clone, Copy)]
    #[repr(C)]
    pub struct Pledge {
        pub amount: WireU64,
        pub total: WireU64,
    }
}

#[derive(Accounts)]
pub struct Give<'info> {
    pub backer: Signer<'info>,
    #[account(mut, has_one = backer)]
    pub pledge: StateMut<'info, Pledge>,
}

#[hopper::program(entrypoint = false)]
pub mod fundraiser {
    use super::*;

    /// Promise `amount` more.
    #[instruction(0)]
    pub fn pledge(ctx: Ctx<Give>, amount: u64) -> ProgramResult {
        let pledge = &mut ctx.accounts.pledge;
        let total = pledge.total.get() + amount;
        pledge.total.set(total);
        hopper::systems::emit_event_tagged(
            1,
            &receipts::Pledge {
                amount: WireU64::new(amount),
                total: WireU64::new(total),
            },
        )
    }
}

hopper::program_manifest! {
    program = fundraiser,
    name = "fundraiser",
    version = "0.1.0",
    layouts = [Pledge],
    events = [receipts::Pledge],
}

const PROGRAM: Address = Address::new_from_array([13; 32]);
const SYSTEM: Address = Address::new_from_array([0; 32]);
const BACKER: Address = Address::new_from_array([2; 32]);
const PLEDGE: Address = Address::new_from_array([0x70; 32]);
const BODY: usize = HEADER_LEN;
const PROMISED: u64 = 4_000;

fn books() -> std::vec::Vec<AccountFixture> {
    let plain = |address: Address| AccountFixture::new(address, SYSTEM, 1, 0);
    let mut data = vec![0u8; Pledge::LEN];
    write_header(&mut data, Pledge::DISC, Pledge::VERSION, &Pledge::LAYOUT_ID).unwrap();
    data[BODY..BODY + 32].copy_from_slice(BACKER.as_array());
    data[BODY + 32..BODY + 40].copy_from_slice(&PROMISED.to_le_bytes());
    vec![
        plain(PROGRAM),
        plain(BACKER),
        AccountFixture::with_data(PLEDGE, PROGRAM, 1_000_000, data),
    ]
}

fn drive<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    fundraiser::process_instruction(&mut Context::new(program_id, accounts, instruction_data))
}

/// The program's own builder.
fn give(amount: u64) -> Built<2, 9> {
    let keys = GiveKeys {
        backer: BACKER,
        pledge: PLEDGE,
    };
    fundraiser::ix::pledge(&PROGRAM, keys, amount)
}

/// An account and an instruction of one name are nothing to the program.
#[test]
fn the_program_takes_a_pledge_called_pledge() {
    let result = HopperSvm::new().process_built(&give(250), &books(), drive);
    assert_eq!(result.program_result, Ok(()), "{result:?}");
    let pledge = result
        .resulting_accounts
        .iter()
        .find(|account| account.address == PLEDGE)
        .expect("the pledge was passed");
    assert_eq!(
        pledge.data[BODY + 32..BODY + 40],
        (PROMISED + 250).to_le_bytes()
    );
}

/// How often `line` is in `client`.
fn times(client: &str, line: &str) -> usize {
    client.matches(line).count()
}

/// The Rust client keeps the account's discriminator and size under the
/// names they had, and the instruction's tag and the field's size take an
/// underscore. Both of each used to be written under one name, and the
/// client did not compile.
#[test]
fn the_rust_client_writes_each_name_once() {
    use hopper::hopper_schema::rust_client::RsClientGen;

    let rust = RsClientGen(program_manifest()).to_string();
    for line in [
        "pub const PLEDGE_DISC: u8 = 61;\n",
        "pub const PLEDGE_DISC_: u8 = 0;\n",
        "pub const PLEDGE_DISCRIMINATOR: &[u8] = &[0];\n",
        "pub const PLEDGE_TOTAL_SIZE: usize = 56;\n",
        "pub const PLEDGE_TOTAL_OFFSET: usize = 48;\n",
        "pub const PLEDGE_TOTAL_SIZE_: usize = 8;\n",
        "    if data.len() < PLEDGE_TOTAL_SIZE {\n",
        "pub struct Pledge {\n    pub backer: Pubkey,\n    pub total: u64,\n}\n",
        "pub struct PledgeArgs {\n    pub amount: u64,\n}\n",
        "pub fn pledge_ix(\n",
        "pub fn decode_pledge(data: &[u8]) -> Result<Pledge, ClientError> {\n",
    ] {
        assert_eq!(times(&rust, line), 1, "{line}\n{rust}");
    }
}

/// The C header had the same two macros of one name. A compiler that
/// only warns of a macro defined twice went on with the instruction's
/// tag where the account's discriminator was meant.
#[test]
fn the_c_header_writes_each_name_once() {
    use hopper::hopper_schema::c_client::CClientGen;

    let header = CClientGen(program_manifest()).to_string();
    for line in [
        "#define HOPPER_PLEDGE_DISC 61u\n",
        "#define HOPPER_PLEDGE_DISC_ 0u\n",
        "#define HOPPER_PLEDGE_TOTAL_SIZE 56u\n",
        "#define HOPPER_PLEDGE_DATA_LEN 9u\n",
        "} HopperPledge;\n",
        "} HopperPledgeArgs;\n",
    ] {
        assert_eq!(times(&header, line), 1, "{line}\n{header}");
    }
}

/// The Go file declared `PledgeDisc` twice, which Go refuses. Now the
/// account's is first and the instruction's takes the underscore.
#[test]
fn the_go_file_writes_each_name_once() {
    use hopper::hopper_schema::go_client::GoClientGen;

    let go = GoClientGen(program_manifest()).to_string();
    for line in [
        "const PledgeDisc byte = 61\n",
        "const PledgeDisc_ byte = 0\n",
        "const PledgeTotalSize = 56\n",
        "const PledgeDataLen = 9\n",
        "type Pledge struct {\n",
        "type PledgeArgs struct {\n",
        "func BuildPledgeInstruction(programID Pubkey, accounts PledgeAccounts, args PledgeArgs) (Instruction, error) {\n",
    ] {
        assert_eq!(times(&go, line), 1, "{line}\n{go}");
    }
}

/// The Python module had `class Pledge` twice. The second was the
/// event's, so `Pledge.decode` of an account read it as a receipt. The
/// account's class is first now and the event's takes the underscore.
#[test]
fn the_python_module_keeps_both_classes() {
    use hopper::hopper_schema::python_client::PyClientGen;

    let python = PyClientGen(program_manifest()).to_string();
    for line in [
        "class Pledge:\n    \"\"\"Decoder for the `Pledge` account. total_size=56\"\"\"\n",
        "class Pledge_:\n    \"\"\"Event Pledge (tag=1)\"\"\"\n",
        "    def decode(cls, buf: bytes) -> \"Pledge\":\n",
        "    def decode(cls, buf: bytes) -> \"Pledge_\":\n",
        "EVENT_DECODERS: dict[int, type] = {\n    1: Pledge_,\n}\n",
        "    \"Pledge\": (61, bytes([",
        "def build_pledge(amount: int) -> bytes:\n",
    ] {
        assert_eq!(times(&python, line), 1, "{line}\n{python}");
    }
}

/// Kotlin puts `Args` after an instruction and `Event` after an event, so
/// the three pledges are three names there and none takes an underscore.
/// The four files are one package all the same, and are on the roll.
#[test]
fn the_kotlin_package_declares_each_name_once() {
    use hopper::hopper_schema::clientgen::KtClientGen;

    let kotlin = KtClientGen(program_manifest()).to_string();
    for line in [
        "data class Pledge(\n",
        "const val PLEDGE_DISC: Byte = 61\n",
        "const val PLEDGE_SIZE: Int = 56\n",
        "fun decodePledge(data: ByteArray): Pledge {\n",
        "data class PledgeArgs(\n",
        "data class PledgeAccounts(\n",
        "fun createPledgeInstruction(\n",
        "data class PledgeEvent(\n",
        "const val PLEDGE_EVENT_DISC: Byte = 1\n",
        "fun decodePledgeEvent(data: ByteArray): PledgeEvent {\n",
    ] {
        assert_eq!(times(&kotlin, line), 1, "{line}\n{kotlin}");
    }
    assert!(!kotlin.contains("_("), "{kotlin}");
}

/// TypeScript puts `Args` after an instruction and `Event` after an
/// event, as Kotlin does, so nothing takes an underscore here either. The
/// web3.js modules are one list of names all the same, since the index
/// exports every one of them, and the Kit client is one file.
#[test]
fn the_typescript_clients_write_each_name_once() {
    use hopper::hopper_schema::clientgen::{TsClientGen, TsKitClient, TsNames};

    let web3 = TsClientGen(program_manifest()).to_string();
    for line in [
        "export interface Pledge {\n",
        "export const PLEDGE_DISC = 61;\n",
        "export const PLEDGE_SIZE = 56;\n",
        "export interface PledgeArgs {\n",
        "export interface PledgeAccounts {\n",
        "export function createPledgeInstruction(\n",
        "export interface PledgeEvent {\n",
        "export const PLEDGE_EVENT_DISC = 1;\n",
    ] {
        assert_eq!(times(&web3, line), 1, "{line}\n{web3}");
    }

    let kit = TsKitClient(program_manifest()).to_string();
    for line in [
        "export interface Pledge {\n",
        "export const PLEDGE_DISC = 61;\n",
        "export interface PledgeArgs {\n",
        "export interface PledgeAccounts {\n",
        "export function createPledgeInstruction(\n",
    ] {
        assert_eq!(times(&kit, line), 1, "{line}\n{kit}");
    }

    // What the CLI writes beside the clients is named through these.
    let pledge = &program_manifest().instructions[0];
    for names in [
        TsNames::web3(program_manifest()).unwrap(),
        TsNames::kit(program_manifest()).unwrap(),
    ] {
        assert_eq!(names.args(pledge), "PledgeArgs");
        assert_eq!(names.accounts(pledge), "PledgeAccounts");
        assert_eq!(names.builder(pledge), "createPledgeInstruction");
    }
}
