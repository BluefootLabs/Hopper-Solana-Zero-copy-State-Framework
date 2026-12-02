//! Typed handler returns and declared errors, from the handler signature to
//! the manifest a client reads.
//!
//! A handler declared `-> Result<T, ProgramError>` publishes its `Ok` value
//! as return data, and its manifest row names the type. An error enum listed
//! under `errors = [..]` reaches the manifest and the Anchor IDL projection
//! with its names, codes and messages.

#![cfg(feature = "proc-macros")]

use hopper::layout::write_header;
use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm};

#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 5, version = 1)]
pub struct Desk {
    pub rate: WireU64,
    pub owner: [u8; 32],
}

#[hopper::error_code]
#[repr(u32)]
pub enum DeskError {
    /// The desk has no rate yet.
    RateUnset = 6000,
    #[msg("The amount is larger than the desk quotes")]
    #[invariant = "amount_within_limit"]
    AmountTooLarge = 6001,
}

#[derive(Accounts)]
pub struct Read<'info> {
    pub desk: State<'info, Desk>,
}

#[program(entrypoint = false)]
mod desk_program {
    use super::*;

    /// A native integer goes out little-endian. `cu` is what the author
    /// measured the instruction to cost; clients size their request by it.
    #[instruction(0, cu = 400)]
    pub fn quote(ctx: Ctx<Read>, amount: u64) -> Result<u64, ProgramError> {
        let rate = ctx.accounts.desk.rate.get();
        if rate == 0 {
            return Err(DeskError::RateUnset.into());
        }
        if amount > 1_000 {
            return Err(DeskError::AmountTooLarge.into());
        }
        Ok(amount * rate)
    }

    /// A wire type goes out as its own bytes.
    #[instruction(1)]
    pub fn owner(ctx: Ctx<Read>) -> Result<Address, ProgramError> {
        Ok(Address::new_from_array(ctx.accounts.desk.owner))
    }

    /// `ProgramResult` publishes nothing.
    #[instruction(2)]
    pub fn touch(ctx: Ctx<Read>) -> ProgramResult {
        let _ = ctx.accounts.desk.rate.get();
        Ok(())
    }

    /// A raw-context handler returns a value the same way.
    #[instruction(3)]
    pub fn open(ctx: &mut Context<'_>) -> Result<bool, ProgramError> {
        Ok(ctx.num_accounts() == 1)
    }
}

/// The count-exact entry dispatches a returning handler the same way.
#[program(profile = "tiny", entrypoint = false, max_accounts = 2)]
mod tiny_desk {
    use super::*;

    #[instruction(0)]
    pub fn rate(ctx: Ctx<Read>) -> Result<u64, ProgramError> {
        Ok(ctx.accounts.desk.rate.get())
    }
}

hopper::program_manifest! {
    program = desk_program,
    layouts = [Desk],
    errors = [DeskError],
}

const PROGRAM_ID: Address = Address::new_from_array([9u8; 32]);
const OWNER: [u8; 32] = [0x42; 32];

fn drive<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    let mut ctx = Context::new(program_id, accounts, instruction_data);
    desk_program::process_instruction(&mut ctx)
}

fn drive_tiny<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    let mut ctx = Context::new(program_id, accounts, instruction_data);
    tiny_desk::process_instruction(&mut ctx)
}

/// Run one instruction and hand back its result and the return data it
/// left, if any.
fn run(rate: u64, data: &[u8]) -> (ProgramResult, Option<std::vec::Vec<u8>>) {
    run_with(rate, data, drive)
}

fn run_with(
    rate: u64,
    data: &[u8],
    program: for<'info> fn(
        &'info Address,
        &'info [AccountView<'info>],
        &'info [u8],
    ) -> ProgramResult,
) -> (ProgramResult, Option<std::vec::Vec<u8>>) {
    // Whatever an earlier call on this thread published is not this call's.
    hopper::cpi::set_return_data(&[]);

    let mut desk = vec![0u8; Desk::LEN];
    write_header(&mut desk, Desk::DISC, Desk::VERSION, &Desk::LAYOUT_ID).unwrap();
    desk[16..24].copy_from_slice(&rate.to_le_bytes());
    desk[24..56].copy_from_slice(&OWNER);
    let accounts = [AccountFixture::with_data(
        Address::new_from_array([1u8; 32]),
        PROGRAM_ID,
        1_000_000,
        desk,
    )];
    let result = HopperSvm::new()
        .process_instruction(PROGRAM_ID, data, &accounts, program)
        .program_result;
    let returned = hopper::cpi::get_return_data().map(|data| data.data().to_vec());
    (result, returned)
}

fn quote_data(amount: u64) -> std::vec::Vec<u8> {
    let mut data = vec![0u8];
    data.extend_from_slice(&amount.to_le_bytes());
    data
}

#[test]
fn an_ok_value_becomes_the_return_data() {
    let (result, returned) = run(7, &quote_data(6));
    assert_eq!(result, Ok(()));
    assert_eq!(returned.as_deref(), Some(&42u64.to_le_bytes()[..]));

    let (result, returned) = run(7, &[1]);
    assert_eq!(result, Ok(()));
    assert_eq!(returned.as_deref(), Some(&OWNER[..]));

    let (result, returned) = run(7, &[3]);
    assert_eq!(result, Ok(()));
    assert_eq!(returned.as_deref(), Some(&[1u8][..]));
}

#[test]
fn the_count_exact_profile_publishes_a_return_value_too() {
    let (result, returned) = run_with(9, &[0], drive_tiny);
    assert_eq!(result, Ok(()));
    assert_eq!(returned.as_deref(), Some(&9u64.to_le_bytes()[..]));
}

#[test]
fn an_error_and_a_unit_handler_publish_nothing() {
    let (result, returned) = run(0, &quote_data(6));
    assert_eq!(result, Err(ProgramError::Custom(6000)));
    assert_eq!(returned, None);

    let (result, returned) = run(7, &quote_data(1_001));
    assert_eq!(result, Err(ProgramError::Custom(6001)));
    assert_eq!(returned, None);

    let (result, returned) = run(7, &[2]);
    assert_eq!(result, Ok(()));
    assert_eq!(returned, None);
}

#[test]
fn the_manifest_names_what_each_handler_returns() {
    // Typed handlers publish rows; the raw handler has no account shape to
    // describe and publishes none.
    let rows = desk_program::__HOPPER_INSTRUCTION_DESCRIPTORS;
    assert_eq!(rows.len(), 3);

    let quote = rows[0].returns.expect("quote returns a value");
    assert_eq!(quote.canonical_type, "u64");
    assert_eq!(quote.size, 8);
    let owner = rows[1].returns.expect("owner returns a value");
    assert_eq!(owner.canonical_type, "Address");
    assert_eq!(owner.size, 32);
    assert!(rows[2].returns.is_none());
}

#[test]
fn listed_errors_reach_the_manifest_and_the_anchor_idl() {
    let errors = PROGRAM_MANIFEST.errors;
    assert_eq!(errors.len(), 2);
    assert_eq!(
        (errors[0].name, errors[0].code, errors[0].doc),
        ("RateUnset", 6000, "The desk has no rate yet.")
    );
    assert_eq!(
        (errors[1].name, errors[1].code, errors[1].invariant),
        ("AmountTooLarge", 6001, "amount_within_limit")
    );
    assert_eq!(errors[1].doc, "The amount is larger than the desk quotes");

    let manifest = format!(
        "{}",
        hopper::hopper_schema::codama::ManifestJsonWithIndexes(
            &PROGRAM_MANIFEST,
            PROGRAM_FIELD_RULES,
            PROGRAM_INDEXES,
        )
    );
    let parsed: serde_json::Value = serde_json::from_str(&manifest).expect("valid JSON");
    assert_eq!(parsed["errors"][0]["name"], "RateUnset");
    assert_eq!(parsed["errors"][0]["code"], 6000);
    assert_eq!(parsed["errors"][0]["msg"], "The desk has no rate yet.");
    assert_eq!(parsed["errors"][1]["invariant"], "amount_within_limit");
    assert_eq!(parsed["instructions"][0]["returns"]["type"], "u64");
    assert_eq!(parsed["instructions"][0]["returns"]["size"], 8);
    assert_eq!(parsed["instructions"][1]["returns"]["type"], "Address");
    assert!(parsed["instructions"][2].get("returns").is_none());

    let idl = format!(
        "{}",
        hopper::hopper_schema::anchor_idl::AnchorIdlFromManifest {
            manifest: &PROGRAM_MANIFEST,
            address: "11111111111111111111111111111111",
        }
    );
    let parsed: serde_json::Value = serde_json::from_str(&idl).expect("valid JSON");
    assert_eq!(parsed["errors"][0]["code"], 6000);
    assert_eq!(parsed["errors"][0]["name"], "RateUnset");
    assert_eq!(parsed["errors"][0]["msg"], "The desk has no rate yet.");
    assert_eq!(parsed["errors"][1]["name"], "AmountTooLarge");
    assert_eq!(parsed["instructions"][0]["returns"], "u64");
    assert_eq!(parsed["instructions"][1]["returns"], "pubkey");
    assert!(parsed["instructions"][2].get("returns").is_none());
}

#[test]
fn the_typescript_client_decodes_returns_and_names_errors() {
    use hopper::hopper_schema::clientgen::{TsInstructions, TsTypes};

    let instructions = format!("{}", TsInstructions(&PROGRAM_MANIFEST));
    assert!(
        instructions.contains("export function decodeQuoteReturn(data: Uint8Array): bigint {"),
        "{instructions}"
    );
    assert!(instructions.contains("return view.getBigUint64(0, true);"));
    assert!(
        instructions.contains("export function decodeOwnerReturn(data: Uint8Array): PublicKey {")
    );
    assert!(instructions.contains("return new PublicKey(data.slice(0, 32));"));
    assert!(!instructions.contains("decodeTouchReturn"));

    let types = format!("{}", TsTypes(&PROGRAM_MANIFEST));
    assert!(
        types.contains("6000: { name: \"RateUnset\", msg: \"The desk has no rate yet.\" },"),
        "{types}"
    );
    assert!(types.contains(
        "6001: { name: \"AmountTooLarge\", msg: \"The amount is larger than the desk quotes\", \
         invariant: \"amount_within_limit\" },"
    ));
    assert!(types.contains("export function describeError(code: number)"));
}

/// A handler states what it was measured to cost. The manifest carries the
/// number, and the generated clients turn it into the limit a transaction
/// requests: an instruction for a legacy or version 0 transaction, and a
/// header value for version 1, which ignores that instruction and treats a
/// limit it was not given as zero.
#[test]
fn a_measured_handler_tells_every_client_what_to_request() {
    use hopper::hopper_schema::clientgen::TsInstructions;
    use hopper::hopper_schema::rust_client::RsClientGen;

    let rows = PROGRAM_MANIFEST.instructions;
    assert_eq!((rows[0].name, rows[0].cu_estimate), ("quote", 400));
    assert!(rows[1..].iter().all(|row| row.cu_estimate == 0));

    let ts = format!("{}", TsInstructions(&PROGRAM_MANIFEST));
    assert!(ts.contains("export const QUOTE_CU_ESTIMATE = 400;"), "{ts}");
    assert!(ts.contains("export const QUOTE_CU_LIMIT = 440;"));
    assert!(ts.contains("export function createQuoteInstructionWithBudget("));
    assert!(ts.contains("export function v1Limits("));
    assert!(!ts.contains("OWNER_CU_LIMIT"));
    // A check outside this test compiles and runs the helper.
    if let Ok(path) = std::env::var("HOPPER_V1_CLIENT_OUT") {
        std::fs::write(path, &ts).unwrap();
    }

    let rust = format!("{}", RsClientGen(&PROGRAM_MANIFEST));
    assert!(
        rust.contains("pub const QUOTE_CU_LIMIT: u32 = 440;"),
        "{rust}"
    );
    assert!(rust.contains("pub fn v1_limits("));
}
