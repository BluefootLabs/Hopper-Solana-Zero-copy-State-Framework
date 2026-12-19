//! Check the manifest saved with a deployment against the next program's
//! typed contexts. The compiler evaluates the comparison on the SBF build.

use proc_macro2::TokenStream;
use quote::quote;
use serde::Deserialize;
use std::path::PathBuf;
use syn::{Error, LitStr, Result};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    layouts: Vec<Layout>,
    #[serde(default)]
    address_recipes: Option<Recipes>,
}

#[derive(Deserialize)]
struct Recipes {
    entries: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Layout {
    name: String,
    layout_id: String,
    total_size: usize,
    disc: u8,
    version: u8,
    header_len: Option<usize>,
    final_tag: Option<u8>,
    fields: Vec<Field>,
    field_count: usize,
    has_dynamic_tail: bool,
}

#[derive(Deserialize)]
struct Field {
    name: String,
    offset: usize,
    size: usize,
}

impl Manifest {
    // The bound word precedes the ID. A change to just that word moves
    // every account even when the layout fingerprint stays the same.
    fn first_seed(&self, id: &[u8; 8]) -> std::result::Result<Vec<u8>, &'static str> {
        let mut found = None;
        for row in &self
            .address_recipes
            .as_ref()
            .ok_or("missing addressRecipes")?
            .entries
        {
            if row
                .pointer("/pda/program/executingProgram")
                .and_then(serde_json::Value::as_bool)
                != Some(true)
            {
                continue;
            }
            let Some(bytes) = row.pointer("/pda/seeds/0/bytes") else {
                continue;
            };
            let seed: Vec<u8> = serde_json::from_value(bytes.clone())
                .map_err(|_| "invalid first seed in addressRecipes")?;
            if (9..=32).contains(&seed.len()) && seed.ends_with(id) {
                if found.as_ref().is_some_and(|first| first != &seed) {
                    return Err("different first seeds end in this layout ID");
                }
                found = Some(seed);
            }
        }
        found.ok_or("missing bound first seed in addressRecipes")
    }

    fn pins(&self, file: &LitStr) -> Result<Vec<TokenStream>> {
        if self.layouts.is_empty() {
            return Err(Error::new(
                file.span(),
                "layout_lock needs a nonempty layouts array",
            ));
        }
        let mut ids = std::collections::BTreeSet::new();
        let mut pins = Vec::new();
        for row in &self.layouts {
            let problem = |detail: &str| {
                Error::new(file.span(), format!("layout_lock: {}: {detail}", row.name))
            };
            if row.layout_id.len() != 16 || !row.layout_id.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(problem("expected 16 hex digits for layoutId"));
            }
            let id = u64::from_str_radix(&row.layout_id, 16)
                .map_err(|_| problem("invalid layoutId"))?
                .to_be_bytes();
            if !ids.insert(id) {
                return Err(problem("duplicate layoutId"));
            }
            let bare = row.header_len == Some(0);
            let name = &row.name;
            let size = row.total_size;
            let disc = row.disc;
            let version = row.version;
            if name.is_empty()
                || row.fields.len() != row.field_count
                || bare != row.fields.first().is_some_and(|f| f.offset == 0)
                || row
                    .header_len
                    .zip(row.fields.first())
                    .is_some_and(|(len, first)| len != first.offset)
                || (bare && row.has_dynamic_tail)
            {
                return Err(problem("inconsistent layout fields or headerLen"));
            }
            let mut seed = Vec::new();
            let tag = match row.final_tag {
                Some(tag) => {
                    if !bare
                        || disc != hopper_schema::SEEDED_DISC
                        || tag != (0x80 | (id[0] & 0x3f))
                        || !row.fields.last().is_some_and(|f| {
                            f.name == "tag" && f.size == 1 && f.offset.checked_add(1) == Some(size)
                        })
                    {
                        return Err(problem("finalTag disagrees with the ID, fields or header"));
                    }
                    quote!(::core::option::Option::Some(#tag))
                }
                None => {
                    if bare {
                        if disc == hopper_schema::SEEDED_DISC {
                            return Err(problem("missing finalTag"));
                        }
                        seed = self.first_seed(&id).map_err(problem)?;
                    }
                    quote!(::core::option::Option::None)
                }
            };
            let seed = syn::LitByteStr::new(&seed, file.span());
            pins.push(quote! {
                ::hopper::__runtime::layout::LockedLayout {
                    name: #name, id: [#(#id),*], size: #size,
                    disc: #disc, version: #version, headerless: #bare,
                    final_tag: #tag, bound_seed: #seed,
                }
            });
        }
        Ok(pins)
    }
}

pub(super) fn check(file: &LitStr) -> Result<TokenStream> {
    let root = std::env::var_os("CARGO_MANIFEST_DIR")
        .ok_or_else(|| Error::new(file.span(), "missing CARGO_MANIFEST_DIR"))?;
    let path = PathBuf::from(root).join(file.value());
    let bytes = std::fs::read(&path)
        .map_err(|e| Error::new(file.span(), format!("cannot read {}: {e}", path.display())))?;
    let manifest: Manifest = serde_json::from_slice(&bytes)
        .map_err(|e| Error::new(file.span(), format!("invalid layout_lock manifest: {e}")))?;
    let pins = manifest.pins(file)?;
    let path = path
        .to_str()
        .ok_or_else(|| Error::new(file.span(), "layout_lock path must be UTF-8"))?;
    Ok(quote! {
        const _: &[u8] = include_bytes!(#path);
        ::hopper::__runtime::layout::assert_locked_layouts::<COUNT>(TABLES, &[#(#pins),*]);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn parse(value: Value) -> Result<Vec<TokenStream>> {
        let manifest: Manifest = serde_json::from_value(value).unwrap();
        manifest.pins(&syn::parse_quote!("live.json"))
    }

    fn layout() -> Value {
        json!({
            "name": "Bid", "layoutId": "0102030405060708", "disc": 93, "version": 1,
            "totalSize": 9, "hasDynamicTail": false, "headerLen": 0, "finalTag": 129,
            "fieldCount": 2, "fields": [
                {"name": "price", "offset": 0, "size": 8},
                {"name": "tag", "offset": 8, "size": 1}
            ]
        })
    }

    #[test]
    fn refuses_incomplete_or_inconsistent_identity() {
        assert!(parse(json!({"layouts": [layout()]})).is_ok());
        assert!(parse(json!({"layouts": []})).is_err());
        assert!(parse(json!({"layouts": [layout(), layout()]})).is_err());
        for (key, value) in [
            ("layoutId", json!("+102030405060708")),
            ("layoutId", json!("01020304050607")),
            ("finalTag", json!(130)),
            ("finalTag", Value::Null),
            ("fieldCount", json!(1)),
            ("headerLen", json!(9)),
            ("totalSize", json!(10)),
            ("hasDynamicTail", json!(true)),
        ] {
            let mut row = layout();
            row[key] = value;
            assert!(parse(json!({"layouts": [row]})).is_err(), "{key}");
        }
    }

    #[test]
    fn require_one_consistent_local_binding() {
        let mut row = layout();
        row["disc"] = json!(1);
        row["finalTag"] = Value::Null;
        row["fields"][1]["name"] = json!("bump");
        let mut manifest = json!({"layouts": [row]});
        assert!(parse(manifest.clone()).is_err());
        let recipe = |local: bool, word: u8| {
            json!({"pda": {
                "program": {"executingProgram": local},
                "seeds": [{"bytes": [word, 1, 2, 3, 4, 5, 6, 7, 8]}]
            }})
        };
        manifest["addressRecipes"] = json!({"entries": [recipe(false, 69)]});
        assert!(parse(manifest.clone()).is_err());
        manifest["addressRecipes"] = json!({"entries": [recipe(true, 69), recipe(true, 69)]});
        assert!(parse(manifest.clone()).is_ok());
        manifest["addressRecipes"] = json!({"entries": [recipe(true, 69), recipe(true, 70)]});
        assert!(parse(manifest).is_err());
    }

    #[test]
    fn two_seed_lists_can_have_the_same_address_despite_different_first_seeds() {
        let program = solana_address::Address::new_from_array([42; 32]);
        let split = solana_address::Address::find_program_address(
            &[b"left12345678", b"abcdefgh", b"user"],
            &program,
        );
        let joined = solana_address::Address::find_program_address(
            &[b"left12345678abcdefgh", b"user"],
            &program,
        );
        assert_eq!(split, joined);
    }
}
