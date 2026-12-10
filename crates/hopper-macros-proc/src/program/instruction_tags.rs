//! Bind instruction dispatch to the selectors in an existing client interface.
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

use proc_macro2::TokenTree;
use serde_json::Value;
use syn::{Error, Ident, ItemFn, LitStr, Meta, Result};

use crate::declare_program::{camel_to_snake, instruction_discriminator};

pub(super) struct Imported {
    by_name: BTreeMap<String, Vec<u8>>,
    pub(super) path: LitStr,
}

impl Imported {
    pub(super) fn load(file: &LitStr) -> Result<Self> {
        let root = std::env::var_os("CARGO_MANIFEST_DIR")
            .ok_or_else(|| Error::new(file.span(), "missing CARGO_MANIFEST_DIR"))?;
        let path = PathBuf::from(root).join(file.value());
        let bytes = std::fs::read(&path)
            .map_err(|e| Error::new(file.span(), format!("cannot read {}: {e}", path.display())))?;
        let idl: Value = serde_json::from_slice(&bytes)
            .map_err(|e| Error::new(file.span(), format!("invalid IDL JSON: {e}")))?;
        let path = path
            .to_str()
            .ok_or_else(|| Error::new(file.span(), "IDL path must be UTF-8"))?;
        Self::from_idl(&idl, &LitStr::new(path, file.span()))
    }

    fn from_idl(idl: &Value, file: &LitStr) -> Result<Self> {
        let instructions = idl["instructions"]
            .as_array()
            .ok_or_else(|| Error::new(file.span(), "expected an IDL instructions array"))?;
        let mut by_name = BTreeMap::new();
        for ix in instructions {
            let name = ix["name"]
                .as_str()
                .ok_or_else(|| Error::new(file.span(), "an IDL instruction is missing its name"))?;
            if ix.get("tag").is_some() || ix.get("discriminatorBytes").is_some() {
                return Err(Error::new(
                    file.span(),
                    "discriminators expects an Anchor IDL, found a Hopper manifest",
                ));
            }
            if ix.get("discriminator").is_none()
                && (idl.pointer("/metadata/spec").is_some() || idl["version"].as_str().is_none())
            {
                return Err(Error::new(
                    file.span(),
                    format!("IDL instruction `{name}` is missing its discriminator"),
                ));
            }
            if ix.get("discriminator").is_none()
                && name
                    .as_bytes()
                    .windows(2)
                    .any(|pair| pair.iter().all(u8::is_ascii_uppercase))
            {
                return Err(Error::new(file.span(), format!(
                    "legacy IDL name `{name}` has ambiguous capitalization; supply its original discriminator bytes"
                )));
            }
            let tag = instruction_discriminator(ix, name, file)?;
            if by_name.insert(camel_to_snake(name), tag).is_some() {
                return Err(Error::new(
                    file.span(),
                    format!("duplicate IDL instruction name `{name}` after normalization"),
                ));
            }
        }
        // A short implemented instruction must never handle a longer,
        // unimplemented instruction from the same interface.
        let mut ordered: Vec<_> = by_name.iter().collect();
        ordered.sort_unstable_by_key(|(_, tag)| *tag);
        for pair in ordered.windows(2) {
            if pair[1].1.starts_with(pair[0].1) {
                return Err(Error::new(
                    file.span(),
                    format!(
                        "overlapping discriminators for `{}` and `{}`",
                        pair[0].0, pair[1].0
                    ),
                ));
            }
        }
        Ok(Self {
            by_name,
            path: file.clone(),
        })
    }

    pub(super) fn require_all(&self, names: impl Iterator<Item = String>) -> Result<()> {
        let implemented: BTreeSet<_> = names.collect();
        let missing: Vec<_> = self
            .by_name
            .keys()
            .filter(|name| !implemented.contains(*name))
            .map(String::as_str)
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        Err(Error::new(
            self.path.span(),
            format!("missing IDL instruction handlers: {}", missing.join(", ")),
        ))
    }

    pub(super) fn fill(&self, function: &mut ItemFn) -> Result<()> {
        let name = crate::names::plain(&function.sig.ident);
        for attr in &mut function.attrs {
            if !super::attr_has_name(attr, "instruction") {
                continue;
            }
            let flags = match &attr.meta {
                Meta::Path(_) => Default::default(),
                Meta::List(list) => match list.tokens.clone().into_iter().next() {
                    Some(TokenTree::Literal(_)) => continue,
                    Some(TokenTree::Ident(id)) if id == "discriminator" => continue,
                    _ => list.tokens.clone(),
                },
                Meta::NameValue(_) => {
                    return Err(Error::new_spanned(
                        attr,
                        "expected an instruction attribute",
                    ))
                }
            };
            let tag = self.by_name.get(&name).ok_or_else(|| Error::new_spanned(&function.sig.ident,
                format!("no instruction named `{name}` in the IDL; new instructions need an explicit discriminator")))?;
            *attr = syn::parse_quote!(#[instruction(discriminator = [#(#tag),*], #flags)]);
        }
        Ok(())
    }

    pub(super) fn overlapping(&self, tag: &[u8]) -> Option<&str> {
        self.by_name
            .iter()
            .find(|(_, used)| tag.starts_with(used) || used.starts_with(tag))
            .map(|(name, _)| name.as_str())
    }

    pub(super) fn check(&self, ident: &Ident, tag: &[u8], generated_alias: bool) -> Result<()> {
        let name = crate::names::plain(ident);
        if let Some(expected) = self.by_name.get(&name) {
            if generated_alias {
                return Err(Error::new(
                    ident.span(),
                    format!("generated instruction alias `{name}` is reserved by the IDL"),
                ));
            }
            if expected != tag {
                return Err(Error::new(
                    ident.span(),
                    format!("discriminator for `{name}` differs from the IDL"),
                ));
            }
        } else if let Some(other) = self.overlapping(tag) {
            return Err(Error::new(
                ident.span(),
                format!("discriminator for `{name}` overlaps IDL instruction `{other}`"),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use syn::parse_quote;

    fn imported(idl: Value) -> Result<Imported> {
        Imported::from_idl(&idl, &parse_quote!("interface.json"))
    }

    #[test]
    fn imports_custom_bytes_and_preserves_handler_policy() {
        let tags =
            imported(json!({"instructions": [{"name":"moveFunds","discriminator":[45,0,255]}]}))
                .unwrap();
        let mut f = parse_quote!(
            #[instruction(shared_bind)]
            fn move_funds() {}
        );
        tags.fill(&mut f).unwrap();
        let (bytes, policy) = super::super::extract_instruction_attribute(&f.attrs)
            .unwrap()
            .unwrap();
        assert_eq!(bytes, [45, 0, 255]);
        assert!(policy.shared_bind);
        assert!(tags.check(&f.sig.ident, &[45, 0], false).is_err());
        assert!(tags.check(&f.sig.ident, &bytes, true).is_err());
    }

    #[test]
    fn missing_selectors_are_derived_only_for_legacy_idls() {
        let name = json!({"name":"quotePrice"});
        let legacy = imported(json!({"version":"0.1.0","instructions":[name]})).unwrap();
        assert_eq!(
            legacy.by_name["quote_price"],
            [105, 5, 163, 213, 9, 51, 124, 90]
        );
        assert!(imported(
            json!({"version":"0.1.0","metadata":{"spec":"0.1.0"},"instructions":[name]})
        )
        .is_err());
        assert!(imported(json!({"instructions":[name]})).is_err());
        assert!(imported(json!({"version":"0.1.0","instructions":[{"name":"setURI"}]})).is_err());
    }

    #[test]
    fn reserves_unported_selectors_for_the_original_client() {
        let tags =
            imported(json!({"instructions":[{"name":"future","discriminator":[1,2]}]})).unwrap();
        let native = parse_quote!(native);
        assert!(tags.check(&native, &[1], false).is_err());
        assert!(tags.check(&native, &[1, 2, 3], false).is_err());
        assert!(tags.check(&native, &[1, 3], false).is_ok());
        let mut missing = parse_quote!(
            #[instruction]
            fn native() {}
        );
        assert!(tags.fill(&mut missing).is_err());
        let mut added = parse_quote!(
            #[instruction(9)]
            fn native() {}
        );
        tags.fill(&mut added).unwrap();
        let (tag, _) = super::super::extract_instruction_attribute(&added.attrs)
            .unwrap()
            .unwrap();
        tags.check(&added.sig.ident, &tag, false).unwrap();
        assert!(tags
            .require_all(["native".to_owned()].into_iter())
            .unwrap_err()
            .to_string()
            .contains("future"));
        tags.require_all(["native".to_owned(), "future".to_owned()].into_iter())
            .unwrap();
    }

    #[test]
    fn rejects_ambiguous_names_and_selector_prefixes_in_the_source() {
        for second in [
            json!({"name":"createVault","discriminator":[9]}),
            json!({"name":"other","discriminator":[7]}),
            json!({"name":"other","discriminator":[7,0]}),
            json!({"name":"other","discriminator":[]}),
        ] {
            assert!(imported(
                json!({"instructions":[{"name":"create_vault","discriminator":[7]}, second]})
            )
            .is_err());
        }
        assert!(imported(json!({"instructions":[{"name":"hopper","tag":1}]})).is_err());
    }

    #[test]
    fn an_unported_selector_can_reserve_the_builtin_event_prefix() {
        for bytes in [vec![0xe0], vec![0xe0, 0x1e], vec![0xe0, 0x1e, 3]] {
            let tags = imported(json!({"instructions":[{"name":"foreign","discriminator":bytes}]}))
                .unwrap();
            assert_eq!(tags.overlapping(&[0xe0, 0x1e]), Some("foreign"));
        }
    }
}
