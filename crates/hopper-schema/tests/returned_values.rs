//! What a handler returns, in every generated client.
//!
//! A return row has the handler's spelling of the type and what the type
//! declares it is. A value behind an alias is spelled by the alias, so the
//! spelling alone tells a client nothing: `type Level = u64` is `Level`.
//! Each client reads the scalar the row declares, when the row's size is
//! that scalar's, and bytes for anything else.

use hopper_schema::{
    anchor_idl::AnchorIdlFromManifest,
    c_client::CClientGen,
    clientgen::{KtInstructions, TsInstructions, TsKitClient},
    codama::ManifestJson,
    python_client::PyInstructions,
    release_binding::interface_commitment,
    rust_client::RsClientGen,
    ArgDescriptor, ArgEncoding, ArgKind, InstructionDescriptor, ProgramManifest, Scalar,
};

const fn gauge_reading(
    name: &'static str,
    tag: u8,
    discriminator: &'static [u8],
    returns: Option<ArgDescriptor>,
) -> InstructionDescriptor {
    InstructionDescriptor {
        returns,
        name,
        tag,
        discriminator,
        args: &[],
        accounts: &[],
        remaining_accounts: None,
        capabilities: &[],
        policy_pack: "",
        receipt_expected: false,
        strict_writes: false,
        write_ranges: &[],
        parametric_write_ranges: &[],
        mutation_complete: false,
        lamport_accounts: &[],
        cu_estimate: 0,
    }
}

const fn gauge_value(
    canonical_type: &'static str,
    size: u16,
    kind: ArgKind,
) -> Option<ArgDescriptor> {
    Some(ArgDescriptor {
        name: "",
        canonical_type,
        size,
        encoding: ArgEncoding::Fixed,
        kind,
    })
}

/// A tide gauge. Most of what it returns is behind an alias.
static READINGS: &[InstructionDescriptor] = &[
    // `type Level = u64`.
    gauge_reading(
        "level",
        0,
        &[0],
        gauge_value("Level", 8, ArgKind::Scalar(Scalar::U64)),
    ),
    // `type Keeper = Address`.
    gauge_reading(
        "keeper",
        1,
        &[1],
        gauge_value("Keeper", 32, ArgKind::Scalar(Scalar::Address)),
    ),
    // `type Drift = i32`.
    gauge_reading(
        "drift",
        2,
        &[2],
        gauge_value("Drift", 4, ArgKind::Scalar(Scalar::I32)),
    ),
    // Spelled out, so the row needs nothing more.
    gauge_reading(
        "flooding",
        3,
        &[3],
        gauge_value("bool", 1, ArgKind::Scalar(Scalar::Bool)),
    ),
    // A wire integer says what it is by its name.
    gauge_reading(
        "serial",
        4,
        &[4],
        gauge_value("WireU128", 16, ArgKind::Scalar(Scalar::U128)),
    ),
    // `type Stamp = [u8; 12]` declares nothing. It is bytes.
    gauge_reading(
        "stamp",
        5,
        &[5],
        gauge_value("Stamp", 12, ArgKind::Undeclared),
    ),
    // A row that names an integer its size does not hold.
    gauge_reading("torn", 6, &[6], gauge_value("u64", 4, ArgKind::Undeclared)),
    // A row whose kind is not of its size.
    gauge_reading(
        "bent",
        7,
        &[7],
        gauge_value("Bent", 6, ArgKind::Scalar(Scalar::U64)),
    ),
    gauge_reading("sound", 8, &[8], None),
];

static SILENT: &[InstructionDescriptor] = &[gauge_reading("sound", 0, &[0], None)];

const fn program(instructions: &'static [InstructionDescriptor]) -> ProgramManifest {
    ProgramManifest {
        errors: &[],
        name: "tide_gauge",
        version: "0.1.0",
        description: "",
        layouts: &[],
        layout_metadata: &[],
        instructions,
        events: &[],
        policies: &[],
        compatibility_pairs: &[],
        tooling_hints: &[],
        contexts: &[],
        address_recipes: &[],
    }
}

static GAUGE: ProgramManifest = program(READINGS);
static QUIET: ProgramManifest = program(SILENT);

#[track_caller]
fn has(text: &str, wanted: &str) {
    assert!(text.contains(wanted), "missing `{wanted}` in:\n{text}");
}

#[track_caller]
fn lacks(text: &str, unwanted: &str) {
    assert!(!text.contains(unwanted), "found `{unwanted}` in:\n{text}");
}

#[test]
fn a_row_is_read_as_the_scalar_it_declares() {
    let read = |index: usize| READINGS[index].returns.unwrap().value_type();
    assert_eq!(read(0), "u64");
    assert_eq!(read(1), "Address");
    assert_eq!(read(2), "i32");
    assert_eq!(read(3), "bool");
    assert_eq!(read(4), "u128");
    // Nothing declared, or a kind of another size: the spelling stands.
    assert_eq!(read(5), "Stamp");
    assert_eq!(read(6), "u64");
    assert_eq!(read(7), "Bent");
}

#[test]
fn the_manifest_says_what_an_alias_resolves_to_and_nothing_where_the_spelling_does() {
    let json = format!("{}", ManifestJson(&GAUGE));
    has(
        &json,
        "\"returns\": { \"type\": \"Level\", \"size\": 8, \"encoding\": \"fixed\", \"resolved\": \"u64\" },",
    );
    has(
        &json,
        "\"returns\": { \"type\": \"Keeper\", \"size\": 32, \"encoding\": \"fixed\", \"resolved\": \"Address\" },",
    );
    has(
        &json,
        "\"returns\": { \"type\": \"Drift\", \"size\": 4, \"encoding\": \"fixed\", \"resolved\": \"i32\" },",
    );
    // These three are the rows a manifest had before the key existed.
    has(
        &json,
        "\"returns\": { \"type\": \"bool\", \"size\": 1, \"encoding\": \"fixed\" },",
    );
    has(
        &json,
        "\"returns\": { \"type\": \"WireU128\", \"size\": 16, \"encoding\": \"fixed\" },",
    );
    has(
        &json,
        "\"returns\": { \"type\": \"Stamp\", \"size\": 12, \"encoding\": \"fixed\" },",
    );
    // A kind that is not of the row's size is not written.
    has(
        &json,
        "\"returns\": { \"type\": \"Bent\", \"size\": 6, \"encoding\": \"fixed\" },",
    );
    assert_eq!(json.matches("\"resolved\"").count(), 3, "{json}");
}

#[test]
fn the_solana_idl_names_the_type_behind_an_alias() {
    let idl = format!(
        "{}",
        AnchorIdlFromManifest {
            manifest: &GAUGE,
            address: "11111111111111111111111111111111",
        }
    );
    has(&idl, "\"returns\": \"u64\"");
    has(&idl, "\"returns\": \"pubkey\"");
    has(&idl, "\"returns\": \"i32\"");
    has(&idl, "\"returns\": \"bool\"");
    has(&idl, "\"returns\": \"u128\"");
}

#[test]
fn both_typescript_clients_type_an_aliased_return() {
    let web3 = format!("{}", TsInstructions(&GAUGE));
    has(
        &web3,
        "export function decodeLevelReturn(data: Uint8Array): bigint {",
    );
    has(
        &web3,
        "export function decodeKeeperReturn(data: Uint8Array): PublicKey {",
    );
    has(
        &web3,
        "export function decodeDriftReturn(data: Uint8Array): number {",
    );
    has(
        &web3,
        "export function decodeStampReturn(data: Uint8Array): Uint8Array {",
    );
    lacks(&web3, "decodeSoundReturn");

    let kit = format!("{}", TsKitClient(&GAUGE));
    has(
        &kit,
        "export function decodeLevelReturn(data: Uint8Array): bigint {",
    );
    has(
        &kit,
        "export function decodeKeeperReturn(data: Uint8Array): Address {",
    );
    has(
        &kit,
        "export function decodeDriftReturn(data: Uint8Array): number {",
    );
}

#[test]
fn the_rust_client_decodes_what_each_instruction_returns() {
    let rust = format!("{}", RsClientGen(&GAUGE));
    has(&rust, "pub const LEVEL_RETURN_LEN: usize = 8;");
    has(
        &rust,
        "pub fn decode_level_return(data: &[u8]) -> Result<u64, ClientError> {\n    if data.len() != LEVEL_RETURN_LEN {\n        return Err(ClientError::ReturnDataLength { expected: LEVEL_RETURN_LEN, actual: data.len() });\n    }\n    let value = {\n        let mut buf = [0u8; 8];\n        buf.copy_from_slice(&data[0..8]);\n        u64::from_le_bytes(buf)\n    };\n    Ok(value)\n}\n",
    );
    has(
        &rust,
        "pub fn decode_keeper_return(data: &[u8]) -> Result<Pubkey, ClientError> {",
    );
    has(
        &rust,
        "pub fn decode_drift_return(data: &[u8]) -> Result<i32, ClientError> {",
    );
    has(
        &rust,
        "pub fn decode_flooding_return(data: &[u8]) -> Result<bool, ClientError> {",
    );
    has(
        &rust,
        "pub fn decode_serial_return(data: &[u8]) -> Result<u128, ClientError> {",
    );
    has(
        &rust,
        "pub fn decode_stamp_return(data: &[u8]) -> Result<[u8; 12], ClientError> {",
    );
    // Neither of these is read as an integer of eight bytes.
    has(
        &rust,
        "pub fn decode_torn_return(data: &[u8]) -> Result<[u8; 4], ClientError> {",
    );
    has(
        &rust,
        "pub fn decode_bent_return(data: &[u8]) -> Result<[u8; 6], ClientError> {",
    );
    lacks(&rust, "decode_sound_return");
    has(
        &rust,
        "    ReturnDataLength { expected: usize, actual: usize },",
    );
    has(
        &rust,
        "            Self::ReturnDataLength { expected, actual } => {",
    );
}

#[test]
fn the_kotlin_client_decodes_what_each_instruction_returns() {
    let kotlin = format!("{}", KtInstructions(&GAUGE));
    has(
        &kotlin,
        "fun decodeLevelReturn(data: ByteArray): ULong {\n    require(data.size == 8) { \"level returns 8 bytes, got ${data.size}\" }\n    return ByteBuffer.wrap(data, 0, 8).order(ByteOrder.LITTLE_ENDIAN).long.toULong()\n}\n",
    );
    has(
        &kotlin,
        "fun decodeKeeperReturn(data: ByteArray): PublicKey {",
    );
    has(&kotlin, "    return PublicKey(data.copyOfRange(0, 32))");
    has(&kotlin, "fun decodeDriftReturn(data: ByteArray): Int {");
    has(
        &kotlin,
        "fun decodeFloodingReturn(data: ByteArray): Boolean {",
    );
    has(
        &kotlin,
        "fun decodeStampReturn(data: ByteArray): ByteArray {",
    );
    has(
        &kotlin,
        "fun decodeTornReturn(data: ByteArray): ByteArray {\n    require(data.size == 4) { \"torn returns 4 bytes, got ${data.size}\" }\n    return data.copyOfRange(0, 4)\n}\n",
    );
    lacks(&kotlin, "decodeSoundReturn");
}

#[test]
fn the_python_client_decodes_what_each_instruction_returns() {
    let python = format!("{}", PyInstructions(&GAUGE));
    has(
        &python,
        "def decode_level_return(data: bytes) -> int:\n    \"\"\"The value `level` returns, from the instruction's return data.\"\"\"\n    buf = bytes(data)\n    if len(buf) != 8:\n        raise ValueError(\"level returns 8 bytes, got %d\" % len(buf))\n    return struct.unpack_from(\"<Q\", buf, 0)[0]\n",
    );
    has(&python, "def decode_keeper_return(data: bytes) -> bytes:");
    has(
        &python,
        "    return struct.unpack_from(\"<32s\", buf, 0)[0]",
    );
    has(&python, "def decode_drift_return(data: bytes) -> int:");
    has(&python, "    return struct.unpack_from(\"<i\", buf, 0)[0]");
    has(&python, "def decode_flooding_return(data: bytes) -> bool:");
    has(&python, "def decode_serial_return(data: bytes) -> int:");
    has(
        &python,
        "    return int.from_bytes(buf[0:16], \"little\", signed=False)",
    );
    has(&python, "def decode_torn_return(data: bytes) -> bytes:");
    has(&python, "    return struct.unpack_from(\"<4s\", buf, 0)[0]");
    lacks(&python, "decode_sound_return");
}

#[test]
fn the_c_header_decodes_what_each_instruction_returns() {
    let header = format!("{}", CClientGen(&GAUGE));
    has(
        &header,
        "#define HOPPER_LEVEL_RETURN_LEN 8u\n/* The value `level` returns, from the instruction's return data. */\nstatic inline HopperClientError hopper_decode_level_return(const uint8_t *data, size_t data_len, uint64_t *out) {\n    if (data_len != HOPPER_LEVEL_RETURN_LEN) return HOPPER_CLIENT_RETURN_LENGTH;\n    *out = hopper_read_le_u64(data);\n    return HOPPER_CLIENT_OK;\n}\n",
    );
    has(
        &header,
        "hopper_decode_keeper_return(const uint8_t *data, size_t data_len, HopperPubkey *out) {",
    );
    has(&header, "    memcpy(out->bytes, data, 32u);");
    has(
        &header,
        "hopper_decode_drift_return(const uint8_t *data, size_t data_len, int32_t *out) {",
    );
    has(&header, "    *out = (int32_t)hopper_read_le_u32(data);");
    has(
        &header,
        "hopper_decode_flooding_return(const uint8_t *data, size_t data_len, bool *out) {",
    );
    // C has no integer of 16 bytes: the caller gets the bytes.
    has(
        &header,
        "hopper_decode_serial_return(const uint8_t *data, size_t data_len, uint8_t *out) {",
    );
    has(
        &header,
        "#define HOPPER_TORN_RETURN_LEN 4u\n/* The value `torn` returns, from the instruction's return data. */\nstatic inline HopperClientError hopper_decode_torn_return(const uint8_t *data, size_t data_len, uint8_t *out) {\n    if (data_len != HOPPER_TORN_RETURN_LEN) return HOPPER_CLIENT_RETURN_LENGTH;\n    memcpy(out, data, data_len);\n",
    );
    lacks(&header, "hopper_decode_sound_return");
    has(
        &header,
        "    HOPPER_CLIENT_INVALID_UTF8 = 6,\n    HOPPER_CLIENT_RETURN_LENGTH = 8\n} HopperClientError;\n",
    );
}

/// The error a decoder reports exists only where a decoder does, so a
/// program that returns nothing gets the clients it got before.
#[test]
fn a_program_that_returns_nothing_keeps_its_clients() {
    let rust = format!("{}", RsClientGen(&QUIET));
    lacks(&rust, "ReturnDataLength");
    lacks(&rust, "_RETURN_LEN");

    let header = format!("{}", CClientGen(&QUIET));
    lacks(&header, "RETURN_LENGTH");
    lacks(&header, "_RETURN_LEN");
    has(
        &header,
        "    HOPPER_CLIENT_INVALID_UTF8 = 6\n} HopperClientError;\n",
    );

    lacks(&format!("{}", KtInstructions(&QUIET)), "Return(");
    lacks(&format!("{}", PyInstructions(&QUIET)), "_return(");
    lacks(&format!("{}", ManifestJson(&QUIET)), "\"returns\"");
}

/// What a return resolves to is for clients. It is no part of the release
/// binding, so a program built before the row carried it keeps its hash.
#[test]
fn the_release_binding_does_not_read_what_a_return_resolves_to() {
    static SPELLED_ONLY: &[InstructionDescriptor] = &[gauge_reading(
        "level",
        0,
        &[0],
        gauge_value("Level", 8, ArgKind::Undeclared),
    )];
    static DECLARED: &[InstructionDescriptor] = &[gauge_reading(
        "level",
        0,
        &[0],
        gauge_value("Level", 8, ArgKind::Scalar(Scalar::U64)),
    )];
    assert_eq!(
        interface_commitment(&program(SPELLED_ONLY)),
        interface_commitment(&program(DECLARED)),
    );
}
