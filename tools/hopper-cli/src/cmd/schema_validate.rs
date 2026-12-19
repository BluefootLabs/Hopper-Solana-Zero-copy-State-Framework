//! Compare the account layouts a program can read, including layouts from a live deployment.

use hopper_schema::{LayoutManifest, ProgramManifest, SEEDED_DISC};

/// Every field of a deployed layout has to keep its interpretation.
/// Layout IDs alone do not cover the resolved kinds behind type aliases.
fn unchanged(old: &LayoutManifest, new: &LayoutManifest) -> bool {
    old.layout_id == new.layout_id
        && old.name == new.name
        && old.disc == new.disc
        && old.version == new.version
        && old.total_size == new.total_size
        && old.has_dynamic_tail == new.has_dynamic_tail
        && old.field_count == new.field_count
        && old.fields.len() == new.fields.len()
        && old.fields.iter().zip(new.fields).all(|(a, b)| {
            a.name == b.name
                && a.offset == b.offset
                && a.size == b.size
                && a.canonical_type == b.canonical_type
                && a.intent == b.intent
                && a.kind == b.kind
        })
}

fn conflict(a: &LayoutManifest, b: &LayoutManifest) -> Option<String> {
    if !a.has_tag0() && !b.has_tag0() {
        let distinct = a.named_by_fingerprint()
            && b.named_by_fingerprint()
            && (a.version != b.version || a.layout_id != b.layout_id);
        return (a.disc == b.disc && !distinct).then(|| {
            format!(
                "Duplicate discriminator {} for {} and {}",
                a.disc, a.name, b.name
            )
        });
    }
    let (bare, other) = if a.has_tag0() { (a, b) } else { (b, a) };
    let size = bare.total_size;
    if !other.has_tag0() {
        // The manifest gives a minimum size for a leading header. A longer
        // account may have arbitrary data where the other layout reads a tag.
        return (size >= other.total_size).then(|| {
            format!(
                "{} and {} can both accept a {size}-byte account with different header forms",
                bare.name, other.name
            )
        });
    }
    if size != other.total_size {
        return None;
    }
    match (bare.final_tag(), other.final_tag()) {
        (Some(x), Some(y)) if x != y => None,
        (None, None) if bare.layout_id != other.layout_id => None,
        (Some(x), Some(_)) => Some(format!(
            "{} and {} share {size} bytes and final tag 0x{x:02x}. Change the salt of the new layout",
            a.name, b.name
        )),
        _ => Some(format!(
            "{} and {} can both accept a {size}-byte account. Use distinct lengths or a stored fingerprint",
            a.name, b.name
        )),
    }
}

fn check_layouts(program: &ProgramManifest, errors: &mut Vec<String>) {
    for (i, layout) in program.layouts.iter().enumerate() {
        if layout.field_count != layout.fields.len() {
            errors.push(format!("{} has an inconsistent field count", layout.name));
        }
        if layout.has_tag0() && layout.disc == SEEDED_DISC && layout.final_tag().is_none() {
            errors.push(format!(
                "{} needs a one-byte tag as its final field",
                layout.name
            ));
        }
        for other in &program.layouts[i + 1..] {
            if let Some(error) = conflict(layout, other) {
                errors.push(error);
            }
        }
    }
}

pub(crate) fn layout_errors(
    candidate: &ProgramManifest,
    live: Option<&ProgramManifest>,
) -> Vec<String> {
    let mut errors = Vec::new();
    check_layouts(candidate, &mut errors);
    let Some(live) = live else { return errors };
    if candidate.name != live.name {
        errors.push(format!(
            "Expected the live program {}, got {}",
            live.name, candidate.name
        ));
    }
    if live.layouts.is_empty() {
        errors.push("The live manifest has no account layouts to compare".into());
    }
    check_layouts(live, &mut errors);
    // Keeping each live row in the candidate also checks new layouts
    // against every prior writer, including both widths of a seed pair.
    for old in live.layouts {
        if candidate.layouts.iter().any(|new| unchanged(old, new)) {
            continue;
        }
        let id = crate::hex_encode(&old.layout_id);
        if let Some(new) = candidate
            .layouts
            .iter()
            .find(|new| (old.has_tag0() || new.has_tag0()) && conflict(old, new).is_some())
        {
            errors.push(format!(
                "{} ({}) can read live {} ({id}) with a different layout. Retain the old declaration until migration",
                new.name, crate::hex_encode(&new.layout_id), old.name
            ));
        } else {
            errors.push(format!(
                "Live layout {} ({id}) changed or disappeared. Keep its fields and layout ID until migration",
                old.name
            ));
        }
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn tagged(name: &str, id: &str) -> Value {
        json!({
            "name":name,"layoutId":id,"disc":93,"version":1,"totalSize":9,
            "headerLen":0,"finalTag":129,
            "fields":[{"name":"amount","offset":0,"size":8,"type":"WireU64"},
                      {"name":"tag","offset":8,"size":1,"type":"u8"}]
        })
    }

    fn parse(layouts: Value) -> ProgramManifest {
        let json = json!({"name":"book","layouts":layouts}).to_string();
        let owned = crate::parse_program_manifest_json(&json).unwrap();
        crate::to_program_manifest(&owned)
    }

    #[test]
    fn the_manifest_cannot_claim_another_header_or_tag() {
        for (key, value) in [("headerLen", 9), ("finalTag", 130)] {
            let mut row = tagged("Order", "0102030405060708");
            row[key] = json!(value);
            let raw = json!({"name":"book","layouts":[row]}).to_string();
            let err = crate::parse_program_manifest_json(&raw).err().unwrap();
            assert!(err.contains(key));
        }
    }

    #[test]
    fn a_replacement_with_the_same_six_bits_needs_the_full_live_id() {
        let old = parse(json!([tagged("Order", "0102030405060708")]));
        let new = parse(json!([tagged("Quote", "4102030405060708")]));
        assert!(layout_errors(&new, None).is_empty());
        let errors = layout_errors(&new, Some(&old));
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("Order") && errors[0].contains("Quote"));
        assert!(errors[0].contains("0102030405060708"));
        assert!(errors[0].contains("4102030405060708"));
    }

    #[test]
    fn all_live_rows_must_survive_including_the_wide_form() {
        let small = tagged("Order", "0102030405060708");
        let mut wide = tagged("OrderWide", "0102030405060709");
        wide["totalSize"] = json!(19);
        wide["fields"][0]["size"] = json!(18);
        wide["fields"][1]["offset"] = json!(18);
        let old = parse(json!([small, wide]));
        let mut other = tagged("Quote", "0202030405060708");
        other["finalTag"] = json!(130);
        let next = parse(json!([other, wide, small]));
        assert!(layout_errors(&next, Some(&old)).is_empty());
        let lost = parse(json!([small]));
        assert!(layout_errors(&lost, Some(&old))[0].contains("OrderWide"));
        let mut changed = small.clone();
        changed["fields"][0]["type"] = json!("WireI64");
        let changed = parse(json!([changed, wide]));
        assert_eq!(layout_errors(&changed, Some(&old)).len(), 1);
        assert!(!layout_errors(&next, Some(&parse(json!([])))).is_empty());
    }

    #[test]
    fn an_address_check_does_not_exclude_a_tagged_account_of_the_same_length() {
        let bound = json!({"name":"Counter","layoutId":"1122334455667788","disc":1,
                           "version":1,"totalSize":9,"headerLen":0,
                           "fields":[{"name":"data","type":"[u8;9]","size":9,"offset":0}]});
        let other = tagged("Order", "0102030405060708");
        let both = parse(json!([bound, other]));
        assert_eq!(layout_errors(&both, None).len(), 1);
        let mut second = bound.clone();
        second["name"] = json!("Second");
        second["layoutId"] = json!("2211334455667788");
        assert!(layout_errors(&parse(json!([bound, second])), None).is_empty());
    }
}
