//! What a layout field's type declares, beside its spelling.
//!
//! A field row has the layout's spelling of its type, which a layout id
//! hashes, and the kind the type declares, which nothing hashes. A client
//! reads the scalar the kind names when the field's size is that scalar's,
//! and the spelling otherwise.

use hopper_schema::{
    c_client::CClientGen, codama::ManifestJson, compare_fields, is_backward_readable,
    release_binding::interface_commitment, rust_client::RsClientGen, ArgKind, FieldCompat,
    FieldDescriptor, FieldIntent, LayoutManifest, ProgramManifest, Scalar,
};

const fn silo_field(
    name: &'static str,
    canonical_type: &'static str,
    size: u16,
    offset: u16,
    kind: ArgKind,
) -> FieldDescriptor {
    FieldDescriptor {
        name,
        canonical_type,
        size,
        offset,
        intent: FieldIntent::Custom,
        kind,
    }
}

/// A silo. Its fields are behind aliases, but for the last three.
static DECLARED: &[FieldDescriptor] = &[
    // `type Bushels = WireU64`.
    silo_field("stored", "Bushels", 8, 16, ArgKind::Scalar(Scalar::U64)),
    // `type Warden = Address`.
    silo_field("warden", "Warden", 32, 24, ArgKind::Scalar(Scalar::Address)),
    // `type Ticket = [u8; 6]` declares nothing.
    silo_field("ticket", "Ticket", 6, 56, ArgKind::Undeclared),
    // Spelled out: the kind says what the name already does.
    silo_field("capacity", "WireU64", 8, 62, ArgKind::Scalar(Scalar::U64)),
    // A kind that is not of the field's size.
    silo_field("bent", "Bent", 6, 70, ArgKind::Scalar(Scalar::U64)),
    // An optional kind means nothing on a field.
    silo_field("odd", "Odd", 9, 76, ArgKind::Optional(Scalar::U64)),
];

/// The same silo with every kind left out, as a manifest written before the
/// kind existed has it.
static SPELLED_ONLY: &[FieldDescriptor] = &[
    silo_field("stored", "Bushels", 8, 16, ArgKind::Undeclared),
    silo_field("warden", "Warden", 32, 24, ArgKind::Undeclared),
    silo_field("ticket", "Ticket", 6, 56, ArgKind::Undeclared),
    silo_field("capacity", "WireU64", 8, 62, ArgKind::Undeclared),
    silo_field("bent", "Bent", 6, 70, ArgKind::Undeclared),
    silo_field("odd", "Odd", 9, 76, ArgKind::Undeclared),
];

const fn silo(fields: &'static [FieldDescriptor]) -> LayoutManifest {
    LayoutManifest {
        name: "Silo",
        disc: 14,
        version: 1,
        layout_id: [0x51, 0x10, 0x0a, 0x7e, 0x33, 0x08, 0xc4, 0x92],
        total_size: 85,
        has_dynamic_tail: false,
        field_count: fields.len(),
        fields,
    }
}

static DECLARED_SILO: [LayoutManifest; 1] = [silo(DECLARED)];
static SPELLED_SILO: [LayoutManifest; 1] = [silo(SPELLED_ONLY)];

const fn program(layouts: &'static [LayoutManifest]) -> ProgramManifest {
    ProgramManifest {
        errors: &[],
        name: "silo_program",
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

static DECLARED_PROGRAM: ProgramManifest = program(&DECLARED_SILO);
static SPELLED_PROGRAM: ProgramManifest = program(&SPELLED_SILO);

#[track_caller]
fn has(text: &str, wanted: &str) {
    assert!(text.contains(wanted), "missing `{wanted}` in:\n{text}");
}

#[test]
fn a_field_is_read_as_the_scalar_its_type_declares() {
    let read = |index: usize| DECLARED[index].value_type();
    assert_eq!(read(0), "u64");
    assert_eq!(read(1), "Address");
    assert_eq!(read(2), "Ticket");
    assert_eq!(read(3), "u64");
    // A kind of another size, and an optional one: the spelling stands.
    assert_eq!(read(4), "Bent");
    assert_eq!(read(5), "Odd");

    let resolved = |index: usize| DECLARED[index].resolved();
    assert_eq!(resolved(0), Some("u64"));
    assert_eq!(resolved(1), Some("Address"));
    assert_eq!(resolved(2), None);
    // `WireU64` says it, so the row has no key.
    assert!(DECLARED[3].is_resolved() && DECLARED[3].spelling_resolves());
    assert_eq!(resolved(3), None);
    assert_eq!(resolved(4), None);
    assert_eq!(resolved(5), None);
}

#[test]
fn the_manifest_writes_the_key_only_where_the_spelling_does_not_say_it() {
    let json = format!("{}", ManifestJson(&DECLARED_PROGRAM));
    has(
        &json,
        "{ \"name\": \"stored\", \"type\": \"Bushels\", \"size\": 8, \"offset\": 16, \"intent\": \"custom\", \"resolved\": \"u64\" }",
    );
    has(
        &json,
        "{ \"name\": \"warden\", \"type\": \"Warden\", \"size\": 32, \"offset\": 24, \"intent\": \"custom\", \"resolved\": \"Address\" }",
    );
    has(
        &json,
        "{ \"name\": \"capacity\", \"type\": \"WireU64\", \"size\": 8, \"offset\": 62, \"intent\": \"custom\" }",
    );
    has(
        &json,
        "{ \"name\": \"bent\", \"type\": \"Bent\", \"size\": 6, \"offset\": 70, \"intent\": \"custom\" }",
    );
    assert_eq!(json.matches("\"resolved\"").count(), 2, "{json}");

    // With no kind anywhere it is the manifest written before the key.
    let before = format!("{}", ManifestJson(&SPELLED_PROGRAM));
    assert!(!before.contains("\"resolved\""), "{before}");
}

/// A field that names a scalar its size does not hold is bytes in a client,
/// never read past them.
#[test]
fn a_kind_of_another_size_stays_bytes_in_a_client() {
    let rust = format!("{}", RsClientGen(&DECLARED_PROGRAM));
    has(&rust, "    pub stored: u64,");
    has(&rust, "    pub warden: Pubkey,");
    has(&rust, "    pub ticket: [u8; 6],");
    has(&rust, "    pub capacity: u64,");
    has(&rust, "    pub bent: [u8; 6],");
    has(&rust, "    pub odd: [u8; 9],");

    let header = format!("{}", CClientGen(&DECLARED_PROGRAM));
    has(&header, "    uint64_t stored;");
    has(&header, "    HopperPubkey warden;");
    has(&header, "    uint8_t bent[6];");
    has(&header, "    uint8_t odd[9];");

    // With no kind, the aliased fields are what they were: bytes.
    let before = format!("{}", RsClientGen(&SPELLED_PROGRAM));
    has(&before, "    pub stored: [u8; 8],");
    has(&before, "    pub warden: [u8; 32],");
    has(&before, "    pub capacity: u64,");
}

/// The kind is for clients. The release binding hashes the spelling, and
/// the compatibility checks compare it, so neither sees a kind.
#[test]
fn neither_the_binding_nor_a_compatibility_check_reads_the_kind() {
    assert_eq!(
        interface_commitment(&DECLARED_PROGRAM),
        interface_commitment(&SPELLED_PROGRAM),
    );

    assert!(is_backward_readable(&SPELLED_SILO[0], &DECLARED_SILO[0]));
    assert!(is_backward_readable(&DECLARED_SILO[0], &SPELLED_SILO[0]));
    let report = compare_fields::<8>(&SPELLED_SILO[0], &DECLARED_SILO[0]);
    assert_eq!(report.count, DECLARED.len());
    for entry in &report.entries[..report.count] {
        assert_eq!(entry.status, FieldCompat::Identical, "{}", entry.name);
    }
}
