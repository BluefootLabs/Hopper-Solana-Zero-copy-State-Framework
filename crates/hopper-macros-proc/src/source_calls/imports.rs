use std::collections::BTreeMap;
use syn::{Item, Path, UseTree};

// A source description can interpret a named import in the inline program
// module. Type aliases, conditional definitions and glob imports can require
// Rust name resolution outside that module.
#[derive(Default)]
pub(super) struct Imports(BTreeMap<String, Option<Vec<String>>>);

impl Imports {
    pub(super) fn shadows_hopper(&self) -> bool {
        self.0.contains_key("hopper")
    }

    pub(super) fn collect(items: &[Item]) -> Self {
        let mut imports = Self::default();
        for item in items {
            let hidden = match item {
                Item::Use(u) => {
                    let conditional = u
                        .attrs
                        .iter()
                        .any(|a| a.path().is_ident("cfg") || a.path().is_ident("cfg_attr"));
                    imports.use_tree(&u.tree, &mut Vec::new(), conditional);
                    continue;
                }
                Item::Enum(i) => &i.ident,
                Item::Struct(i) => &i.ident,
                Item::Type(i) => &i.ident,
                Item::Union(i) => &i.ident,
                Item::Trait(i) => &i.ident,
                Item::Mod(i) => &i.ident,
                Item::ExternCrate(i) => i.rename.as_ref().map_or(&i.ident, |(_, name)| name),
                _ => continue,
            };
            imports.0.insert(hidden.to_string(), None);
        }
        imports
    }

    fn use_tree(&mut self, tree: &UseTree, prefix: &mut Vec<String>, conditional: bool) {
        let (name, alias) = match tree {
            UseTree::Group(group) => {
                for member in &group.items {
                    self.use_tree(member, prefix, conditional);
                }
                return;
            }
            UseTree::Path(path) => {
                prefix.push(path.ident.to_string());
                self.use_tree(&path.tree, prefix, conditional);
                prefix.pop();
                return;
            }
            UseTree::Glob(_) => return,
            UseTree::Name(name) => (name.ident.to_string(), None),
            UseTree::Rename(rename) => (rename.ident.to_string(), Some(rename.rename.to_string())),
        };
        let mut path = prefix.clone();
        if name != "self" {
            path.push(name);
        }
        if let Some(binding) = alias.or_else(|| path.last().cloned()) {
            self.0
                .entry(binding)
                .and_modify(|bound| *bound = None)
                .or_insert_with(|| (!conditional).then_some(path));
        }
    }

    /// A bare name can supply a shape candidate. Explicit non-Hopper paths
    /// and module-local types never fall back to a matching final segment.
    pub(super) fn builder(&self, path: &Path) -> Option<(String, bool)> {
        let mut names: Vec<_> = path.segments.iter().map(|s| s.ident.to_string()).collect();
        let first = names.first()?;
        if path.leading_colon.is_none() {
            if let Some(bound) = self.0.get(first) {
                let prefix = bound.as_ref()?;
                // A locally bound namespace named hopper can mask the crate.
                if prefix.first().is_some_and(|s| s == "hopper") && self.shadows_hopper() {
                    return None;
                }
                names.splice(..1, prefix.iter().cloned());
            } else if names.len() == 1 {
                return Some((first.clone(), false));
            }
        }
        let [root, module, name] = names.as_slice() else {
            return None;
        };
        if root != "hopper" {
            return None;
        }
        match (module.as_str(), name.as_str()) {
            ("system", "CreateAccount")
            | ("token", "TransferChecked" | "CloseAccount" | "InitializeAccount3") => {
                Some((name.clone(), true))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use syn::parse_quote;

    #[test]
    fn distinguishes_renamed_foreign_calls_from_local_lookalikes() {
        let scope = Imports::collect(&[
            parse_quote!(
                use super::local::TransferChecked;
            ),
            parse_quote!(
                use hopper::token::{self as spl, TransferChecked as Payment};
            ),
            parse_quote!(
                struct CloseAccount;
            ),
            parse_quote!(
                #[cfg(feature = "local")]
                use hopper::system::CreateAccount;
            ),
        ]);
        for (path, expected) in [
            (parse_quote!(TransferChecked), None),
            (parse_quote!(super::local::TransferChecked), None),
            (parse_quote!(foreign::CloseAccount), None),
            (parse_quote!(CloseAccount), None),
            (parse_quote!(CreateAccount), None),
            (parse_quote!(Payment), Some("TransferChecked")),
            (
                parse_quote!(spl::InitializeAccount3),
                Some("InitializeAccount3"),
            ),
            (
                parse_quote!(::hopper::system::CreateAccount),
                Some("CreateAccount"),
            ),
        ] {
            assert_eq!(
                scope.builder(&path),
                expected.map(|name| (name.to_owned(), true))
            );
        }
        let shadow = Imports::collect(&[parse_quote!(
            mod hopper {}
        )]);
        assert!(shadow.shadows_hopper());
        assert_eq!(
            shadow.builder(&parse_quote!(hopper::token::TransferChecked)),
            None
        );
    }
}
