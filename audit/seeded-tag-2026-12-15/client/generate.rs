use hopper_schema::{
    clientgen::TsAccounts, ArgKind, FieldDescriptor, FieldIntent, LayoutManifest, ProgramManifest,
};

fn main() {
    const PACKED: LayoutManifest = LayoutManifest {
        name: "Packed",
        disc: 1,
        version: 1,
        layout_id: [0x77; 8],
        total_size: 10,
        has_dynamic_tail: false,
        field_count: 1,
        fields: &[FieldDescriptor {
            name: "value",
            canonical_type: "u8",
            size: 1,
            offset: 9,
            intent: FieldIntent::Custom,
            kind: ArgKind::Undeclared,
        }],
    };
    const SEEDED: LayoutManifest = LayoutManifest {
        name: "Seeded",
        disc: hopper_schema::SEEDED_DISC,
        layout_id: [0x99; 8],
        ..PACKED
    };
    let manifest = ProgramManifest {
        name: "reader",
        version: "1",
        description: "",
        layouts: &[PACKED, SEEDED],
        layout_metadata: &[],
        instructions: &[],
        events: &[],
        policies: &[],
        compatibility_pairs: &[],
        tooling_hints: &[],
        contexts: &[],
        errors: &[],
        address_recipes: &[],
    };
    print!("{}", TsAccounts(&manifest));
}
