//! Layouts with no header, in the layout model and in every client.
//!
//! An account of such a layout begins with its first field. Nothing in
//! front names it. A layout bound to its address stores nothing that says
//! what it is, so a client can hold it only to its exact length. A layout
//! that stores its seeds closes with one tag made from its fingerprint,
//! and the client checks any retained bump immediately before the tag.

use hopper_schema::{
    anchor_idl::AnchorIdlFromManifest,
    c_client::CClientGen,
    clientgen::{KtClientGen, TsClientGen, TsKitClient},
    codama::ManifestJson,
    codama_idl::CodamaIdl,
    go_client::GoClientGen,
    identify_account, is_backward_readable,
    python_client::PyClientGen,
    rust_client::RsClientGen,
    ArgKind, FieldDescriptor, FieldIntent, LayoutManifest, MigrationPlan, MigrationPolicy,
    ProgramManifest, Scalar,
};

const ADDRESS: &str = "11111111111111111111111111111111";

const fn row(
    name: &'static str,
    canonical_type: &'static str,
    size: u16,
    offset: u16,
    intent: FieldIntent,
    scalar: Scalar,
) -> FieldDescriptor {
    FieldDescriptor {
        name,
        canonical_type,
        size,
        offset,
        intent,
        kind: ArgKind::Scalar(scalar),
    }
}

const fn layout(
    name: &'static str,
    disc: u8,
    first_id_byte: u8,
    total_size: usize,
    fields: &'static [FieldDescriptor],
) -> LayoutManifest {
    LayoutManifest {
        name,
        disc,
        version: 1,
        layout_id: [first_id_byte, 0x62, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68],
        total_size,
        has_dynamic_tail: false,
        field_count: fields.len(),
        fields,
    }
}

/// A berth is bound to its address: no seeds are stored, and no tag.
const BERTH: LayoutManifest = layout(
    "Berth",
    1,
    0x51,
    40,
    &[
        row(
            "vessel",
            "Address",
            32,
            0,
            FieldIntent::Custom,
            Scalar::Address,
        ),
        row("draft", "WireU64", 8, 32, FieldIntent::Custom, Scalar::U64),
    ],
);

/// A mooring declares seeds that are all fields, so it closes with the
/// tag alone: 0x80 and the low six bits of 0xe1.
const MOORING: LayoutManifest = layout(
    "Mooring",
    0x5D,
    0xe1,
    41,
    &[
        row("fee", "WireU64", 8, 0, FieldIntent::Custom, Scalar::U64),
        row(
            "harbour",
            "Address",
            32,
            8,
            FieldIntent::Custom,
            Scalar::Address,
        ),
        row("tag", "u8", 1, 40, FieldIntent::Hash, Scalar::U8),
    ],
);

/// A lease keeps a seed and its bump before the tag, so it can sign.
const LEASE: LayoutManifest = layout(
    "Lease",
    0x5D,
    0x3a,
    12,
    &[
        row("paid", "WireU64", 8, 0, FieldIntent::Custom, Scalar::U64),
        row("slip", "WireU16", 2, 8, FieldIntent::PDASeed, Scalar::U16),
        row("bump", "u8", 1, 10, FieldIntent::Bump, Scalar::U8),
        row("tag", "u8", 1, 11, FieldIntent::Hash, Scalar::U8),
    ],
);

/// The nine-byte header, for contrast.
const PILOT: LayoutManifest = layout(
    "Pilot",
    2,
    0x21,
    17,
    &[row(
        "calls",
        "WireU64",
        8,
        9,
        FieldIntent::Custom,
        Scalar::U64,
    )],
);

/// The sixteen-byte header, for contrast.
const HARBOUR: LayoutManifest = layout(
    "Harbour",
    3,
    0x01,
    24,
    &[row(
        "berths",
        "WireU64",
        8,
        16,
        FieldIntent::Custom,
        Scalar::U64,
    )],
);

const fn program(layouts: &'static [LayoutManifest]) -> ProgramManifest {
    ProgramManifest {
        errors: &[],
        name: "quay",
        version: "0.1.0",
        description: "",
        layouts,
        layout_metadata: &[],
        instructions: &[],
        events: &[],
        policies: &[],
        compatibility_pairs: &[],
        tooling_hints: &[],
        contexts: &[],
        address_recipes: &[],
    }
}

static QUAY: ProgramManifest = program(&[BERTH, MOORING, LEASE, PILOT, HARBOUR]);
/// The same program with no layout of the new form.
static OLD_QUAY: ProgramManifest = program(&[PILOT, HARBOUR]);

fn mooring_bytes() -> Vec<u8> {
    let mut data = vec![0u8; 41];
    data[40] = 0xa1;
    data
}

#[test]
fn the_first_field_at_byte_zero_is_a_layout_with_no_header() {
    for bare in [&BERTH, &MOORING, &LEASE] {
        assert!(bare.has_tag0(), "{}", bare.name);
        assert_eq!(bare.header_len(), 0, "{}", bare.name);
        assert!(!bare.is_headered(), "{}", bare.name);
        assert!(!bare.has_tag9(), "{}", bare.name);
        assert!(!bare.named_by_fingerprint(), "{}", bare.name);
    }
    for headed in [&PILOT, &HARBOUR] {
        assert!(!headed.has_tag0(), "{}", headed.name);
        assert_eq!(headed.final_tag(), None, "{}", headed.name);
    }
    assert_eq!(PILOT.header_len(), 9);
    assert_eq!(HARBOUR.header_len(), 16);
}

#[test]
fn only_a_layout_that_stores_its_seeds_closes_with_a_tag() {
    assert_eq!(BERTH.final_tag(), None);
    assert_eq!(MOORING.final_tag(), Some(0xa1));
    assert_eq!(LEASE.final_tag(), Some(0xba));

    // A last row that is not the one-byte `tag` is a field like any other.
    const NO_TAG: LayoutManifest = layout(
        "Untagged",
        0x5D,
        0xe1,
        40,
        &[
            row("fee", "WireU64", 8, 0, FieldIntent::Custom, Scalar::U64),
            row(
                "harbour",
                "Address",
                32,
                8,
                FieldIntent::Custom,
                Scalar::Address,
            ),
        ],
    );
    assert_eq!(NO_TAG.final_tag(), None);
    assert!(!NO_TAG.matches_tag0(&[0; NO_TAG.total_size]));
    // And a `tag` row under another discriminator is the author's field.
    const OWN_TAG: LayoutManifest = layout(
        "OwnTag",
        4,
        0xe1,
        9,
        &[
            row("fee", "WireU64", 8, 0, FieldIntent::Custom, Scalar::U64),
            row("tag", "u8", 1, 8, FieldIntent::Custom, Scalar::U8),
        ],
    );
    assert_eq!(OWN_TAG.final_tag(), None);
}

#[test]
fn an_account_matches_by_its_exact_length_and_its_final_tag() {
    assert!(BERTH.matches_tag0(&[0u8; 40]));
    assert!(!BERTH.matches_tag0(&[0u8; 39]));
    assert!(!BERTH.matches_tag0(&[0u8; 41]));

    let good = mooring_bytes();
    assert!(MOORING.matches_tag0(&good));
    let mut wrong_tag = good.clone();
    wrong_tag[40] = 0xa0;
    assert!(!MOORING.matches_tag0(&wrong_tag));
    assert!(!MOORING.matches_tag0(&good[..40]));
    // Zeroed data is no mooring: the tag is never zero.
    assert!(!MOORING.matches_tag0(&[0u8; 41]));

    // A layout with a header is never matched this way.
    assert!(!PILOT.matches_tag0(&[0u8; 17]));
}

#[test]
fn identification_prefers_stored_bytes_and_refuses_a_tie() {
    let layouts = QUAY.layouts;
    let good = mooring_bytes();
    assert_eq!(
        identify_account(&good, layouts).map(|(_, l)| l.name),
        Some("Mooring")
    );
    assert_eq!(
        QUAY.identify_from_data(&good).map(|l| l.name),
        Some("Mooring")
    );

    let mut lease = vec![0u8; 12];
    lease[11] = 0xba;
    assert!(identify_account(&lease, layouts).is_none());
    lease[10] = 254;
    assert_eq!(
        identify_account(&lease, layouts).map(|(_, l)| l.name),
        Some("Lease")
    );

    // Forty bytes with no tag can only be the berth.
    assert_eq!(
        identify_account(&[7u8; 40], layouts).map(|(_, l)| l.name),
        Some("Berth")
    );
    // Forty-one bytes without the mooring's tag are nothing here.
    assert_eq!(
        identify_account(&[0u8; 41], layouts).map(|(_, l)| l.name),
        None
    );

    // A nine-byte header still names its layout before any length does.
    let mut pilot = vec![0u8; 17];
    pilot[0] = 0x4a;
    pilot[1..9].copy_from_slice(&PILOT.layout_id);
    assert_eq!(
        identify_account(&pilot, layouts).map(|(_, l)| l.name),
        Some("Pilot")
    );

    // Two address-bound layouts of one length cannot be told apart by
    // their bytes, so neither is named.
    const TWIN: LayoutManifest = layout(
        "Twin",
        5,
        0x77,
        40,
        &[row(
            "words",
            "[u8; 40]",
            40,
            0,
            FieldIntent::Custom,
            Scalar::U8,
        )],
    );
    let pair = [BERTH, TWIN];
    assert!(identify_account(&[7u8; 40], &pair).is_none());
}

#[test]
fn a_layout_with_no_header_does_not_migrate_in_place() {
    const WIDER: LayoutManifest = layout(
        "Berth",
        1,
        0x52,
        48,
        &[
            row(
                "vessel",
                "Address",
                32,
                0,
                FieldIntent::Custom,
                Scalar::Address,
            ),
            row("draft", "WireU64", 8, 32, FieldIntent::Custom, Scalar::U64),
            row("beam", "WireU64", 8, 40, FieldIntent::Custom, Scalar::U64),
        ],
    );
    assert!(!is_backward_readable(&BERTH, &WIDER));
    let plan = MigrationPlan::<8>::generate(&BERTH, &WIDER);
    assert_eq!(plan.policy, MigrationPolicy::Incompatible);
    // Nor from a header to none.
    let plan = MigrationPlan::<8>::generate(&PILOT, &BERTH);
    assert_eq!(plan.policy, MigrationPolicy::Incompatible);
}

#[test]
fn every_client_holds_a_bare_account_to_its_length_and_final_tag() {
    let c = CClientGen(&QUAY).to_string();
    assert!(c.contains(
        "    if (data_len != HOPPER_BERTH_TOTAL_SIZE) return HOPPER_CLIENT_LAYOUT_MISMATCH;\n    (void)data;\n    return HOPPER_CLIENT_OK;"
    ));
    assert!(c.contains(
        "    if (data[HOPPER_MOORING_TOTAL_SIZE - 1u] != 0xa1u) return HOPPER_CLIENT_LAYOUT_MISMATCH;"
    ));
    assert!(c.contains(
        "    if (data[HOPPER_LEASE_TOTAL_SIZE - 1u] != 0xbau) return HOPPER_CLIENT_LAYOUT_MISMATCH;"
    ));
    assert!(c.contains("if (data[HOPPER_LEASE_TOTAL_SIZE - 2u] == 0u)"));
    assert!(!c.contains("HOPPER_MOORING_TOTAL_SIZE - 2u"));
    assert!(c.contains("out->draft = hopper_read_le_u64(data + 32);"));

    let go = GoClientGen(&QUAY).to_string();
    assert!(go.contains("\tif len(data) != BerthTotalSize {"));
    assert!(go.contains("\tif data[MooringTotalSize-1] != 161 {"));
    assert!(go.contains("\tif data[LeaseTotalSize-1] != 186 {"));

    assert!(go.contains("if data[LeaseTotalSize-2] == 0"));
    assert!(!go.contains("MooringTotalSize-2"));

    let py = PyClientGen(&QUAY).to_string();
    assert!(py.contains("        if buf[-1] != 161:"));
    assert!(py.contains("        if buf[-1] != 186:"));
    assert!(py.contains("        fee = struct.unpack_from(\"<Q\", buf, 0)[0]"));

    assert_eq!(py.matches("if buf[-2] == 0:").count(), 1);
    let rust = RsClientGen(&QUAY).to_string();
    assert!(rust.contains("if data[LEASE_TOTAL_SIZE - 2] == 0"));
    assert!(!rust.contains("MOORING_TOTAL_SIZE - 2]"));
    assert!(rust.contains("// Berth (40 bytes total, 40 body bytes)"));
    assert!(rust.contains("    if data.len() != BERTH_TOTAL_SIZE {"));
    assert!(rust.contains("    if data[MOORING_TOTAL_SIZE - 1] != 161 {"));
    assert!(rust.contains("    if data[LEASE_TOTAL_SIZE - 1] != 186 {"));
    // The contrast layouts keep their header in the count.
    assert!(rust.contains("// Pilot (17 bytes total, 8 body bytes)"));
    assert!(rust.contains("// Harbour (24 bytes total, 8 body bytes)"));

    for ts in [
        TsClientGen(&QUAY).to_string(),
        TsKitClient(&QUAY).to_string(),
    ] {
        assert!(ts.contains("if (data[LEASE_SIZE - 2] === 0)"));
        assert!(!ts.contains("MOORING_SIZE - 2]"));
        assert!(ts.contains("export type AccountEncoding = \"headered\" | \"compact\" | \"bare\";"));
        assert!(ts.contains("export const BERTH_ACCOUNT_ENCODING: AccountEncoding = \"bare\";"));
        assert!(ts.contains(
            "  if (data.length !== MOORING_SIZE) throw new Error(`Hopper account size mismatch for Mooring: ${data.length} !== ${MOORING_SIZE}`);"
        ));
        assert!(ts.contains(
            "  if (data[MOORING_SIZE - 1] !== 161) throw new Error(\"Hopper final tag mismatch for Mooring\");"
        ));
        assert!(ts.contains("export const PILOT_ACCOUNT_ENCODING: AccountEncoding = \"headered\";"));
    }

    let kotlin = KtClientGen(&QUAY).to_string();
    assert!(kotlin.contains("require(data[LEASE_SIZE - 2].toInt() != 0)"));
    assert!(!kotlin.contains("MOORING_SIZE - 2]"));
    assert!(kotlin.contains("enum class AccountEncoding { Headered, Compact, Bare }"));
    assert!(kotlin.contains("val LEASE_ACCOUNT_ENCODING: AccountEncoding = AccountEncoding.Bare"));
    assert!(kotlin.contains(
        "    require((data[MOORING_SIZE - 1].toInt() and 0xFF) == 161) { \"Hopper final tag mismatch for Mooring\" }"
    ));
}

#[test]
fn a_program_without_the_form_gets_the_client_text_it_had() {
    let ts = TsClientGen(&OLD_QUAY).to_string();
    assert!(ts.contains("export type AccountEncoding = \"headered\" | \"compact\";"));
    assert!(!ts.contains("bare"));
    let kit = TsKitClient(&OLD_QUAY).to_string();
    assert!(kit.contains("export type AccountEncoding = \"headered\" | \"compact\";"));
    let kotlin = KtClientGen(&OLD_QUAY).to_string();
    assert!(kotlin.contains("enum class AccountEncoding { Headered, Compact }"));
    let manifest = ManifestJson(&OLD_QUAY).to_string();
    assert!(!manifest.contains("headerLen"));
    assert!(!manifest.contains("finalTag"));
}

#[test]
fn the_manifest_says_which_layouts_have_no_header() {
    let manifest = ManifestJson(&QUAY).to_string();
    assert_eq!(manifest.matches("\"headerLen\": 0,").count(), 3);
    assert!(manifest.contains("\"finalTag\": 161,"));
    assert!(manifest.contains("\"finalTag\": 186,"));
    assert_eq!(manifest.matches("\"finalTag\"").count(), 2);
}

#[test]
fn codama_tells_a_bare_account_by_size_and_by_the_byte_that_closes_it() {
    let idl = CodamaIdl {
        manifest: &QUAY,
        address: ADDRESS,
    };
    idl.validate().unwrap();
    let text = idl.to_string();

    // The berth's first field is the first thing in its data.
    assert!(text.contains(
        "        \"name\": \"berth\",\n        \"size\": 40,\n        \"data\": {\n          \"kind\": \"structTypeNode\",\n          \"fields\": [\n            { \"kind\": \"structFieldTypeNode\", \"name\": \"vessel\","
    ));
    assert!(text.contains(
        "\"discriminators\": [\n          { \"kind\": \"sizeDiscriminatorNode\", \"size\": 40 }\n        ]"
    ));
    // The mooring: its size, then the constant at its last byte.
    assert!(text.contains(concat!(
        "\"discriminators\": [\n",
        "          { \"kind\": \"sizeDiscriminatorNode\", \"size\": 41 },\n",
        "          {\n",
        "            \"kind\": \"constantDiscriminatorNode\",\n",
        "            \"offset\": 40,\n",
        "            \"constant\": {\n",
        "              \"kind\": \"constantValueNode\",\n",
        "              \"type\": { \"kind\": \"numberTypeNode\", \"format\": \"u8\", \"endian\": \"le\" },\n",
        "              \"value\": { \"kind\": \"numberValueNode\", \"number\": 161 }\n",
        "            }\n",
        "          }\n",
        "        ]"
    )));
    assert!(text.contains("\"offset\": 11,"));
    assert!(text.contains("\"number\": 186 }"));
    // The byte that closes it is a field with that value as its default,
    // so a rendered encoder writes it and does not ask for it.
    assert!(text.contains(concat!(
        "              \"name\": \"tag\",\n",
        "              \"defaultValueStrategy\": \"omitted\",\n",
        "              \"type\": { \"kind\": \"numberTypeNode\", \"format\": \"u8\", \"endian\": \"le\" },\n",
        "              \"defaultValue\": { \"kind\": \"numberValueNode\", \"number\": 161 }\n",
    )));
    assert_eq!(
        text.matches("\"defaultValue\": { \"kind\": \"numberValueNode\", \"number\": 186 }")
            .count(),
        1
    );
    // Three bare layouts, three size nodes, and no more: a layout with
    // a header is still told by its header fields.
    assert_eq!(text.matches("sizeDiscriminatorNode").count(), 3);
    assert_eq!(text.matches("constantDiscriminatorNode").count(), 2);
    assert!(text.contains(
        "{ \"kind\": \"fieldDiscriminatorNode\", \"name\": \"layoutId\", \"offset\": 1 }"
    ));
}

#[test]
fn the_anchor_idl_lists_a_bare_layout_as_a_type_only() {
    let idl = AnchorIdlFromManifest {
        manifest: &QUAY,
        address: ADDRESS,
    };
    idl.validate().unwrap();
    let text = idl.to_string();
    // Anchor names an account by leading bytes, and these have none.
    assert!(text.contains(concat!(
        "\"accounts\": [\n",
        "    { \"name\": \"Pilot\", \"discriminator\": [74, 33, 98, 99, 100, 101, 102, 103, 104] },\n",
        "    { \"name\": \"Harbour\", \"discriminator\": [3, 1] }\n",
        "  ],"
    )));
    let types = &text[text.find("\"types\": [").unwrap()..];
    for name in ["Berth", "Mooring", "Lease", "Pilot", "Harbour"] {
        assert!(types.contains(&format!("\"name\": \"{name}\",")), "{name}");
    }
}
