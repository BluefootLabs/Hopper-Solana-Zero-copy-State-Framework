#![no_main]
//! Exercise the wide header and compare packed tags with the typed loader.
//!
//! Contract: for any byte slice, `decode_header` returns
//! `Some(DecodedHeader)` with fields whose byte spans lie entirely
//! within the input, or `None`. Never panics, never OOBs.

use libfuzzer_sys::fuzz_target;

use hopper_schema::{ArgKind, FieldDescriptor, FieldIntent, LayoutManifest};

const TAGGED: LayoutManifest = LayoutManifest {
    name: "Tagged",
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

fuzz_target!(|data: &[u8]| {
    let _ = hopper_schema::decode_header(data);
    let accepts = |bytes: &[u8]| {
        let seeded = LayoutManifest {
            disc: 0x5d,
            ..TAGGED
        };
        let decoded_seed = hopper_schema::decode_layout_header(bytes, &seeded);
        let checked_seed = hopper_runtime::layout::check_tag9(bytes, 0x5d, 1, &seeded.layout_id, 1);
        assert_eq!(checked_seed.is_ok(), decoded_seed.is_some());
        if let Some(header) = decoded_seed {
            assert_eq!(
                (bytes[0], header.version, header.schema_epoch),
                (0x5d, 1, 1)
            );
        }
        let decoded = hopper_schema::decode_layout_header(bytes, &TAGGED);
        let checked = hopper_runtime::layout::check_tag9(bytes, 1, 1, &TAGGED.layout_id, 1);
        assert_eq!(
            checked.is_ok(),
            decoded.is_some_and(|header| header.schema_epoch <= 1)
        );
    };
    accepts(data);
    if let Some((&tag, tail)) = data.split_first() {
        let mut prefix = TAGGED.header_prefix();
        prefix[0] = tag;
        for (byte, delta) in prefix[1..9].iter_mut().zip(tail) {
            *byte ^= *delta;
        }
        accepts(&prefix[..9]);
    }
});
