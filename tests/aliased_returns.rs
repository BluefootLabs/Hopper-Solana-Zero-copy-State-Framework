//! A returned value behind a type alias, from the handler to every client.
//!
//! The manifest row of a returned value has the handler's spelling of its
//! type, and an alias hides what is behind it: `type Level = u64` is spelled
//! `Level`. The row also carries what the type declares it is, so a client
//! decodes a 64-bit integer and does not hand its caller eight bytes to
//! pick apart.

#![cfg(feature = "proc-macros")]

use hopper::hopper_schema::{ArgKind, Scalar};
use hopper::layout::write_header;
use hopper::prelude::*;
use hopper_svm::{AccountFixture, HopperSvm};

/// Water over the datum, in millimetres.
pub type Level = u64;
/// Who reads the gauge.
pub type Keeper = Address;
/// The change since the last reading. Negative on the ebb.
pub type Drift = i32;
/// Whether the water is over a mark.
pub type Flooding = bool;
/// The twelve bytes the gauge stamps a reading with.
pub type Stamp = [u8; 12];

#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 9, version = 1)]
pub struct Gauge {
    pub level: WireU64,
    pub keeper: [u8; 32],
    pub drift: WireI32,
    pub stamp: [u8; 12],
}

#[derive(Accounts)]
pub struct Reading<'info> {
    pub gauge: State<'info, Gauge>,
}

#[program(entrypoint = false)]
mod tide_gauge {
    use super::*;

    #[instruction(0)]
    pub fn level(ctx: Ctx<Reading>) -> Result<Level, ProgramError> {
        Ok(ctx.accounts.gauge.level.get())
    }

    #[instruction(1)]
    pub fn keeper(ctx: Ctx<Reading>) -> Result<Keeper, ProgramError> {
        Ok(Address::new_from_array(ctx.accounts.gauge.keeper))
    }

    #[instruction(2)]
    pub fn drift(ctx: Ctx<Reading>) -> Result<Drift, ProgramError> {
        Ok(ctx.accounts.gauge.drift.get())
    }

    #[instruction(3)]
    pub fn flooding(ctx: Ctx<Reading>, mark: u64) -> Result<Flooding, ProgramError> {
        Ok(ctx.accounts.gauge.level.get() > mark)
    }

    /// A byte array declares nothing, behind an alias or not.
    #[instruction(4)]
    pub fn stamp(ctx: Ctx<Reading>) -> Result<Stamp, ProgramError> {
        Ok(ctx.accounts.gauge.stamp)
    }

    /// Spelled out, so the row is the one it always was.
    #[instruction(5)]
    pub fn datum(ctx: Ctx<Reading>) -> Result<u64, ProgramError> {
        Ok(ctx.accounts.gauge.level.get() / 1_000)
    }
}

hopper::program_manifest! {
    program = tide_gauge,
    layouts = [Gauge],
}

const PROGRAM_ID: Address = Address::new_from_array([11u8; 32]);
const KEEPER: [u8; 32] = [0x5A; 32];
const STAMP: [u8; 12] = *b"neap-0412-ab";
const LEVEL: u64 = 4_310;
const DRIFT: i32 = -27;

fn drive<'info>(
    program_id: &'info Address,
    accounts: &'info [AccountView<'info>],
    instruction_data: &'info [u8],
) -> ProgramResult {
    let mut ctx = Context::new(program_id, accounts, instruction_data);
    tide_gauge::process_instruction(&mut ctx)
}

/// Run one instruction against a gauge and hand back the return data.
fn read_gauge(data: &[u8]) -> std::vec::Vec<u8> {
    // Whatever an earlier call on this thread published is not this call's.
    hopper::cpi::set_return_data(&[]);

    let mut gauge = vec![0u8; Gauge::LEN];
    write_header(&mut gauge, Gauge::DISC, Gauge::VERSION, &Gauge::LAYOUT_ID).unwrap();
    gauge[16..24].copy_from_slice(&LEVEL.to_le_bytes());
    gauge[24..56].copy_from_slice(&KEEPER);
    gauge[56..60].copy_from_slice(&DRIFT.to_le_bytes());
    gauge[60..72].copy_from_slice(&STAMP);
    let accounts = [AccountFixture::with_data(
        Address::new_from_array([3u8; 32]),
        PROGRAM_ID,
        1_000_000,
        gauge,
    )];
    let result = HopperSvm::new()
        .process_instruction(PROGRAM_ID, data, &accounts, drive)
        .program_result;
    assert_eq!(result, Ok(()));
    hopper::cpi::get_return_data()
        .map(|returned| returned.data().to_vec())
        .expect("the handler returns a value")
}

#[test]
fn an_alias_publishes_the_bytes_of_the_type_behind_it() {
    assert_eq!(read_gauge(&[0]), LEVEL.to_le_bytes());
    assert_eq!(read_gauge(&[1]), KEEPER);
    assert_eq!(read_gauge(&[2]), DRIFT.to_le_bytes());

    let mut over = vec![3u8];
    over.extend_from_slice(&4_000u64.to_le_bytes());
    assert_eq!(read_gauge(&over), [1]);
    let mut under = vec![3u8];
    under.extend_from_slice(&5_000u64.to_le_bytes());
    assert_eq!(read_gauge(&under), [0]);

    assert_eq!(read_gauge(&[4]), STAMP);
    assert_eq!(read_gauge(&[5]), 4u64.to_le_bytes());
}

#[test]
fn a_row_carries_what_the_type_behind_the_alias_is() {
    let rows = PROGRAM_MANIFEST.instructions;
    let returned = |index: usize| rows[index].returns.expect("the handler returns a value");

    // The spelling stays the handler's. The kind is the type's.
    let level = returned(0);
    assert_eq!((level.canonical_type, level.size), ("Level", 8));
    assert_eq!(level.kind, ArgKind::Scalar(Scalar::U64));
    assert_eq!(level.value_type(), "u64");

    let keeper = returned(1);
    assert_eq!((keeper.canonical_type, keeper.size), ("Keeper", 32));
    assert_eq!(keeper.kind, ArgKind::Scalar(Scalar::Address));

    let drift = returned(2);
    assert_eq!((drift.canonical_type, drift.size), ("Drift", 4));
    assert_eq!(drift.kind, ArgKind::Scalar(Scalar::I32));

    let flooding = returned(3);
    assert_eq!((flooding.canonical_type, flooding.size), ("Flooding", 1));
    assert_eq!(flooding.kind, ArgKind::Scalar(Scalar::Bool));

    let stamp = returned(4);
    assert_eq!((stamp.canonical_type, stamp.size), ("Stamp", 12));
    assert_eq!(stamp.kind, ArgKind::Undeclared);
    assert_eq!(stamp.value_type(), "Stamp");

    let datum = returned(5);
    assert_eq!((datum.canonical_type, datum.size), ("u64", 8));
    assert_eq!(datum.kind, ArgKind::Scalar(Scalar::U64));
}

#[test]
fn the_manifest_and_the_solana_idl_say_what_each_alias_resolves_to() {
    let manifest = format!(
        "{}",
        hopper::hopper_schema::codama::ManifestJsonWithIndexes(
            &PROGRAM_MANIFEST,
            PROGRAM_FIELD_RULES,
            PROGRAM_INDEXES,
        )
    );
    let parsed: serde_json::Value = serde_json::from_str(&manifest).expect("valid JSON");
    let returns = |index: usize| &parsed["instructions"][index]["returns"];
    assert_eq!(returns(0)["type"], "Level");
    assert_eq!(returns(0)["resolved"], "u64");
    assert_eq!(returns(1)["resolved"], "Address");
    assert_eq!(returns(2)["resolved"], "i32");
    assert_eq!(returns(3)["resolved"], "bool");
    // Bytes resolve to nothing, and a spelled `u64` already says it.
    assert!(returns(4).get("resolved").is_none());
    assert_eq!(returns(5)["type"], "u64");
    assert!(returns(5).get("resolved").is_none());

    let idl = format!(
        "{}",
        hopper::hopper_schema::anchor_idl::AnchorIdlFromManifest {
            manifest: &PROGRAM_MANIFEST,
            address: "11111111111111111111111111111111",
        }
    );
    let parsed: serde_json::Value = serde_json::from_str(&idl).expect("valid JSON");
    assert_eq!(parsed["instructions"][0]["returns"], "u64");
    assert_eq!(parsed["instructions"][1]["returns"], "pubkey");
    assert_eq!(parsed["instructions"][2]["returns"], "i32");
    assert_eq!(parsed["instructions"][3]["returns"], "bool");
    assert_eq!(parsed["instructions"][5]["returns"], "u64");
}

#[test]
fn every_client_decodes_the_type_behind_the_alias() {
    use hopper::hopper_schema::c_client::CClientGen;
    use hopper::hopper_schema::clientgen::{KtInstructions, TsInstructions, TsKitClient};
    use hopper::hopper_schema::go_client::GoClientGen;
    use hopper::hopper_schema::python_client::PyInstructions;
    use hopper::hopper_schema::rust_client::RsClientGen;

    let go = GoClientGen(program_manifest()).to_string();
    for (name, ty) in [
        ("Level", "uint64"),
        ("Keeper", "Pubkey"),
        ("Drift", "int32"),
        ("Flooding", "bool"),
        ("Stamp", "[12]byte"),
    ] {
        assert!(go.contains(&format!(
            "func Decode{name}Return(data []byte) ({ty}, error)"
        )));
    }
    if let Some(path) = std::env::var_os("HOPPER_GO_RETURNS_CLIENT") {
        std::fs::write(path, go).unwrap();
    }
    let web3 = format!("{}", TsInstructions(&PROGRAM_MANIFEST));
    assert!(
        web3.contains("export function decodeLevelReturn(data: Uint8Array): bigint {"),
        "{web3}"
    );
    assert!(web3.contains("export function decodeKeeperReturn(data: Uint8Array): PublicKey {"));
    assert!(web3.contains("export function decodeDriftReturn(data: Uint8Array): number {"));
    assert!(web3.contains("export function decodeFloodingReturn(data: Uint8Array): boolean {"));
    assert!(web3.contains("export function decodeStampReturn(data: Uint8Array): Uint8Array {"));

    let kit = format!("{}", TsKitClient(&PROGRAM_MANIFEST));
    assert!(
        kit.contains("export function decodeLevelReturn(data: Uint8Array): bigint {"),
        "{kit}"
    );
    assert!(kit.contains("export function decodeKeeperReturn(data: Uint8Array): Address {"));

    let rust = format!("{}", RsClientGen(&PROGRAM_MANIFEST));
    assert!(
        rust.contains("pub fn decode_level_return(data: &[u8]) -> Result<u64, ClientError> {"),
        "{rust}"
    );
    assert!(
        rust.contains("pub fn decode_keeper_return(data: &[u8]) -> Result<Pubkey, ClientError> {")
    );
    assert!(rust.contains("pub fn decode_drift_return(data: &[u8]) -> Result<i32, ClientError> {"));
    assert!(
        rust.contains("pub fn decode_flooding_return(data: &[u8]) -> Result<bool, ClientError> {")
    );
    assert!(
        rust.contains("pub fn decode_stamp_return(data: &[u8]) -> Result<[u8; 12], ClientError> {")
    );

    let kotlin = format!("{}", KtInstructions(&PROGRAM_MANIFEST));
    assert!(
        kotlin.contains("fun decodeLevelReturn(data: ByteArray): ULong {"),
        "{kotlin}"
    );
    assert!(kotlin.contains("fun decodeKeeperReturn(data: ByteArray): PublicKey {"));
    assert!(kotlin.contains("fun decodeDriftReturn(data: ByteArray): Int {"));
    assert!(kotlin.contains("fun decodeFloodingReturn(data: ByteArray): Boolean {"));
    assert!(kotlin.contains("fun decodeStampReturn(data: ByteArray): ByteArray {"));

    let python = format!("{}", PyInstructions(&PROGRAM_MANIFEST));
    assert!(
        python.contains("def decode_level_return(data: bytes) -> int:"),
        "{python}"
    );
    assert!(python.contains("def decode_flooding_return(data: bytes) -> bool:"));
    assert!(python.contains("def decode_stamp_return(data: bytes) -> bytes:"));

    let header = format!("{}", CClientGen(&PROGRAM_MANIFEST));
    assert!(
        header.contains(
            "hopper_decode_level_return(const uint8_t *data, size_t data_len, uint64_t *out) {"
        ),
        "{header}"
    );
    assert!(header.contains(
        "hopper_decode_keeper_return(const uint8_t *data, size_t data_len, HopperPubkey *out) {"
    ));
    assert!(header.contains(
        "hopper_decode_drift_return(const uint8_t *data, size_t data_len, int32_t *out) {"
    ));
    assert!(header.contains(
        "hopper_decode_flooding_return(const uint8_t *data, size_t data_len, bool *out) {"
    ));
    assert!(header.contains(
        "hopper_decode_stamp_return(const uint8_t *data, size_t data_len, uint8_t *out) {"
    ));
}
