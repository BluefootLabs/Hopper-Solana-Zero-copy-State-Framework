//! A layout field behind a type alias, from the layout to every client.
//!
//! A field's manifest row has the layout's spelling of its type, and an
//! alias hides what is behind it: `type Bushels = WireU64` is spelled
//! `Bushels`. The row also carries what the type declares it is, so a
//! client decodes a 64-bit integer and does not hand its caller eight bytes
//! to pick apart. The spelling stays where it was, and the layout id that
//! hashes it does not move.

#![cfg(feature = "proc-macros")]

use hopper::hopper_schema::{ArgKind, Scalar};
use hopper::prelude::*;

/// Grain in store.
pub type Bushels = WireU64;
/// Who holds the key.
pub type Warden = Address;
/// Water in the grain, in tenths of a percent.
pub type Moisture = WireU16;
/// Whether the doors are sealed for the winter.
pub type Sealed = WireBool;
/// Six bytes the weighbridge stamps on a load.
pub type Ticket = [u8; 6];

#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 12, version = 1)]
pub struct Granary {
    pub stored: Bushels,
    pub warden: Warden,
    pub moisture: Moisture,
    pub sealed: Sealed,
    pub ticket: Ticket,
    /// Spelled out, so its row is the one it always was.
    pub capacity: WireU64,
}

/// A load crossing the weighbridge.
#[hopper::event(tag = 0x2c)]
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Weighed {
    pub load: Bushels,
    pub warden: Warden,
    pub ticket: Ticket,
}

#[derive(Accounts)]
pub struct Survey<'info> {
    pub granary: State<'info, Granary>,
}

#[program(entrypoint = false)]
mod granary_program {
    use super::*;

    #[instruction(0)]
    pub fn room(ctx: Ctx<Survey>) -> Result<u64, ProgramError> {
        let granary = &ctx.accounts.granary;
        Ok(granary.capacity.get() - granary.stored.get())
    }
}

hopper::program_manifest! {
    program = granary_program,
    layouts = [Granary],
    events = [Weighed],
}

fn granary_row(name: &str) -> hopper::hopper_schema::FieldDescriptor {
    *Granary::LAYOUT_MANIFEST
        .fields
        .iter()
        .find(|row| row.name == name)
        .expect("the layout has the field")
}

#[test]
fn a_field_row_carries_what_the_type_behind_the_alias_is() {
    // The spelling stays the layout's. The kind is the type's.
    let stored = granary_row("stored");
    assert_eq!((stored.canonical_type, stored.size), ("Bushels", 8));
    assert_eq!(stored.kind, ArgKind::Scalar(Scalar::U64));
    assert_eq!(stored.value_type(), "u64");
    assert_eq!(stored.resolved(), Some("u64"));

    let warden = granary_row("warden");
    assert_eq!((warden.canonical_type, warden.size), ("Warden", 32));
    assert_eq!(warden.kind, ArgKind::Scalar(Scalar::Address));
    assert_eq!(warden.resolved(), Some("Address"));

    let moisture = granary_row("moisture");
    assert_eq!(moisture.kind, ArgKind::Scalar(Scalar::U16));
    assert_eq!(moisture.resolved(), Some("u16"));

    let sealed = granary_row("sealed");
    assert_eq!(sealed.kind, ArgKind::Scalar(Scalar::Bool));
    assert_eq!(sealed.resolved(), Some("bool"));

    // A byte array declares nothing, behind an alias or not.
    let ticket = granary_row("ticket");
    assert_eq!((ticket.canonical_type, ticket.size), ("Ticket", 6));
    assert_eq!(ticket.kind, ArgKind::Undeclared);
    assert_eq!(ticket.value_type(), "Ticket");
    assert_eq!(ticket.resolved(), None);

    // A wire integer says what it is by its name, so the row says no more.
    let capacity = granary_row("capacity");
    assert_eq!(capacity.canonical_type, "WireU64");
    assert_eq!(capacity.kind, ArgKind::Scalar(Scalar::U64));
    assert_eq!(capacity.value_type(), "u64");
    assert_eq!(capacity.resolved(), None);
}

#[test]
fn an_event_field_carries_it_too() {
    let fields = Weighed::EVENT_DESCRIPTOR.fields;
    assert_eq!(fields[0].canonical_type, "Bushels");
    assert_eq!(fields[0].kind, ArgKind::Scalar(Scalar::U64));
    assert_eq!(fields[1].canonical_type, "Warden");
    assert_eq!(fields[1].kind, ArgKind::Scalar(Scalar::Address));
    assert_eq!(fields[2].kind, ArgKind::Undeclared);
}

#[test]
fn the_manifest_says_what_each_aliased_field_resolves_to() {
    let manifest = format!(
        "{}",
        hopper::hopper_schema::codama::ManifestJsonWithIndexes(
            &PROGRAM_MANIFEST,
            PROGRAM_FIELD_RULES,
            PROGRAM_INDEXES,
        )
    );
    let parsed: serde_json::Value = serde_json::from_str(&manifest).expect("valid JSON");
    let fields = parsed["layouts"][0]["fields"]
        .as_array()
        .expect("the layout lists its fields");
    let row = |name: &str| {
        fields
            .iter()
            .find(|row| row["name"] == name)
            .expect("the layout has the field")
    };
    assert_eq!(row("stored")["type"], "Bushels");
    assert_eq!(row("stored")["resolved"], "u64");
    assert_eq!(row("warden")["resolved"], "Address");
    assert_eq!(row("moisture")["resolved"], "u16");
    assert_eq!(row("sealed")["resolved"], "bool");
    // Bytes resolve to nothing, and `WireU64` already says it.
    assert!(row("ticket").get("resolved").is_none());
    assert_eq!(row("capacity")["type"], "WireU64");
    assert!(row("capacity").get("resolved").is_none());

    let event = parsed["events"][0]["fields"]
        .as_array()
        .expect("the event lists its fields");
    assert_eq!(event[0]["type"], "Bushels");
    assert_eq!(event[0]["resolved"], "u64");
    assert_eq!(event[1]["resolved"], "Address");
    assert!(event[2].get("resolved").is_none());
}

/// Each client's account type and event type, written from the compiled
/// manifest. Every one of them had these fields as bytes.
#[test]
fn every_client_types_the_fields_behind_the_aliases() {
    use hopper::hopper_schema::c_client::CClientGen;
    use hopper::hopper_schema::clientgen::{
        KtAccounts, KtEvents, TsAccounts, TsEvents, TsKitClient,
    };
    use hopper::hopper_schema::go_client::GoClientGen;
    use hopper::hopper_schema::python_client::{PyAccounts, PyEvents};
    use hopper::hopper_schema::rust_client::RsClientGen;

    let web3 = format!("{}", TsAccounts(&PROGRAM_MANIFEST));
    assert!(
        web3.contains(
            "  stored: bigint;\n  warden: PublicKey;\n  moisture: number;\n  sealed: boolean;\n  ticket: Uint8Array;\n  capacity: bigint;\n"
        ),
        "{web3}"
    );
    let web3_events = format!("{}", TsEvents(&PROGRAM_MANIFEST));
    assert!(
        web3_events.contains("  load: bigint;\n  warden: PublicKey;\n  ticket: Uint8Array;\n"),
        "{web3_events}"
    );

    let kit = format!("{}", TsKitClient(&PROGRAM_MANIFEST));
    assert!(
        kit.contains(
            "export interface Granary {\n  stored: bigint;\n  warden: Address;\n  moisture: number;\n  sealed: boolean;\n  ticket: Uint8Array;\n  capacity: bigint;\n}\n"
        ),
        "{kit}"
    );
    assert!(kit.contains("    stored: view.getBigUint64(16, true),"));
    assert!(kit.contains("    warden: getAddressDecoder().decode(data.subarray(24, 56)),"));

    let rust = format!("{}", RsClientGen(&PROGRAM_MANIFEST));
    assert!(
        rust.contains(
            "pub struct Granary {\n    pub stored: u64,\n    pub warden: Pubkey,\n    pub moisture: u16,\n    pub sealed: bool,\n    pub ticket: [u8; 6],\n    pub capacity: u64,\n}\n"
        ),
        "{rust}"
    );
    assert!(
        rust.contains("    pub load: u64,\n    pub warden: Pubkey,\n    pub ticket: [u8; 6],\n")
    );

    let kotlin = format!("{}", KtAccounts(&PROGRAM_MANIFEST));
    assert!(
        kotlin.contains(
            "data class Granary(\n    val stored: ULong,\n    val warden: PublicKey,\n    val moisture: UShort,\n    val sealed: Boolean,\n    val ticket: ByteArray,\n    val capacity: ULong\n)\n"
        ),
        "{kotlin}"
    );
    let kotlin_events = format!("{}", KtEvents(&PROGRAM_MANIFEST));
    assert!(
        kotlin_events.contains(
            "    val load: ULong,\n    val warden: PublicKey,\n    val ticket: ByteArray\n"
        ),
        "{kotlin_events}"
    );

    let python = format!("{}", PyAccounts(&PROGRAM_MANIFEST));
    assert!(
        python.contains(
            "    stored: int\n    warden: bytes\n    moisture: int\n    sealed: bool\n    ticket: bytes\n    capacity: int\n"
        ),
        "{python}"
    );
    assert!(python.contains("        stored = struct.unpack_from(\"<Q\", buf, 16)[0]"));
    let python_events = format!("{}", PyEvents(&PROGRAM_MANIFEST));
    assert!(
        python_events.contains("    load: int\n    warden: bytes\n    ticket: bytes\n"),
        "{python_events}"
    );

    let header = format!("{}", CClientGen(&PROGRAM_MANIFEST));
    assert!(
        header.contains(
            "typedef struct {\n    uint64_t stored;\n    HopperPubkey warden;\n    uint16_t moisture;\n    bool sealed;\n    uint8_t ticket[6];\n    uint64_t capacity;\n} HopperGranary;\n"
        ),
        "{header}"
    );
    assert!(
        header.contains("    uint64_t load;\n    HopperPubkey warden;\n    uint8_t ticket[6];\n")
    );

    let go = format!("{}", GoClientGen(&PROGRAM_MANIFEST));
    assert!(
        go.contains(
            "type Granary struct {\n\tStored   uint64\n\tWarden   Pubkey\n\tMoisture uint16\n\tSealed   bool\n\tTicket   [6]byte\n\tCapacity uint64\n}\n"
        ),
        "{go}"
    );
}

/// The Solana IDL projection names the type behind each alias as well.
#[test]
fn the_solana_idl_names_the_types_behind_the_aliases() {
    let idl = format!(
        "{}",
        hopper::hopper_schema::anchor_idl::AnchorIdlFromManifest {
            manifest: &PROGRAM_MANIFEST,
            address: "11111111111111111111111111111111",
        }
    );
    let parsed: serde_json::Value = serde_json::from_str(&idl).expect("valid JSON");
    let idl_field_types = |name: &str| -> std::vec::Vec<serde_json::Value> {
        let declared = parsed["types"]
            .as_array()
            .expect("a types list")
            .iter()
            .find(|declared| declared["name"] == name)
            .unwrap_or_else(|| panic!("no type `{name}` in {idl}"));
        declared["type"]["fields"]
            .as_array()
            .expect("a field list")
            .iter()
            .map(|row| row["type"].clone())
            .collect()
    };
    let idl_byte_array = |len: u64| serde_json::json!({ "array": ["u8", len] });
    assert_eq!(
        idl_field_types("Granary"),
        [
            "u64".into(),
            "pubkey".into(),
            "u16".into(),
            "bool".into(),
            idl_byte_array(6),
            "u64".into(),
        ]
    );
    assert_eq!(
        idl_field_types("Weighed"),
        ["u64".into(), "pubkey".into(), idl_byte_array(6)]
    );
}

/// The spelling is what a layout id hashes, and it has not moved: the id
/// is the one this layout had before its rows carried a kind.
#[test]
fn the_layout_id_still_hashes_the_spelling() {
    assert_eq!(
        Granary::LAYOUT_ID,
        [0x27, 0x5a, 0x00, 0x77, 0x9d, 0x47, 0x79, 0x39]
    );
    assert_eq!(Granary::LAYOUT_MANIFEST.layout_id, Granary::LAYOUT_ID);
}
