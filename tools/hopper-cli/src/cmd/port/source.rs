//! Source declarations that a port author needs when the IDL omits a rule.
use quote::ToTokens;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};
use syn::{FnArg, GenericArgument, Item, PathArguments, Type, UseTree};

pub(super) type FieldNotes = BTreeMap<String, Vec<String>>;

pub(super) struct Source {
    pub handlers: BTreeMap<String, Option<String>>,
    contexts: BTreeMap<String, Option<FieldNotes>>,
    root_paths: BTreeSet<String>,
}

fn could_import(tree: &UseTree, name: &str) -> bool {
    match tree {
        UseTree::Name(n) => n.ident == name || n.ident == "self",
        UseTree::Rename(n) => n.rename == name,
        UseTree::Path(p) => could_import(&p.tree, name),
        UseTree::Glob(_) => true,
        UseTree::Group(g) => g.items.iter().any(|t| could_import(t, name)),
    }
}

// Only attach a root field when the written path or an unambiguous import
// connects it to the handler. Other contexts keep their source path for review.
fn uses_root(path: &str, items: &[Item]) -> bool {
    if path.contains("::") {
        return root_context(path) != path && !root_context(path).contains("::");
    }
    let mut imported = false;
    for item in items {
        match item {
            Item::Fn(_) => {}
            Item::Use(u) => {
                let direct = matches!(&u.tree, UseTree::Path(p) if (p.ident == "super" || p.ident == "crate")
                    && (matches!(&*p.tree, UseTree::Glob(_)) || matches!(&*p.tree, UseTree::Name(n) if n.ident == path)));
                if direct && u.attrs.is_empty() {
                    imported = true;
                } else if could_import(&u.tree, path) {
                    return false;
                }
            }
            _ => return false,
        }
    }
    imported
}

fn context_name(function: &syn::ItemFn) -> Option<String> {
    let FnArg::Typed(arg) = function.sig.inputs.first()? else {
        return None;
    };
    let Type::Path(ty) = arg.ty.as_ref() else {
        return None;
    };
    let context = ty.path.segments.last()?;
    if context.ident != "Context" {
        return None;
    }
    let PathArguments::AngleBracketed(args) = &context.arguments else {
        return None;
    };
    let GenericArgument::Type(Type::Path(accounts)) = args.args.last()? else {
        return None;
    };
    Some(
        accounts
            .path
            .segments
            .iter()
            .map(|s| s.ident.to_string())
            .collect::<Vec<_>>()
            .join("::"),
    )
}

impl Source {
    pub fn read(root: &Path) -> Result<Self, String> {
        let path = root.join("src/lib.rs");
        let body = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let file = syn::parse_file(&body).map_err(|e| e.to_string())?;
        let module = file
            .items
            .iter()
            .find_map(|item| match item {
                Item::Mod(m)
                    if m.attrs.iter().any(|a| {
                        a.path()
                            .segments
                            .last()
                            .is_some_and(|s| s.ident == "program")
                    }) =>
                {
                    Some(m)
                }
                _ => None,
            })
            .ok_or_else(|| format!("no Anchor program module in {}", path.display()))?;
        let (_, items) = module
            .content
            .as_ref()
            .ok_or("expected an inline Anchor program module")?;
        let mut handlers = BTreeMap::new();
        for item in items {
            let Item::Fn(f) = item else { continue };
            if matches!(f.vis, syn::Visibility::Public(_)) {
                // Feature-selected handlers can share a name and take different contexts.
                handlers
                    .entry(f.sig.ident.to_string())
                    .and_modify(|context| *context = None)
                    .or_insert_with(|| context_name(f));
            }
        }
        let mut contexts = BTreeMap::new();
        let root_paths: BTreeSet<_> = handlers
            .values()
            .flatten()
            .filter(|path| uses_root(path, items))
            .cloned()
            .collect();
        for item in &file.items {
            let Item::Struct(s) = item else { continue };
            let name = s.ident.to_string();
            if !root_paths
                .iter()
                .any(|context| root_context(context) == name)
            {
                continue;
            }
            // Two feature-selected definitions with the same name need a human
            // to choose the build. Never present one as the other's declaration.
            if let Some(ambiguous) = contexts.get_mut(&name) {
                *ambiguous = None;
                continue;
            }
            let mut fields = BTreeMap::new();
            for f in &s.fields {
                let Some(id) = &f.ident else { continue };
                let mut notes = vec![format!(
                    "Review src/lib.rs {name}.{id} ({})",
                    f.ty.to_token_stream()
                )];
                for attr in &f.attrs {
                    if attr.path().is_ident("account")
                        || attr.path().is_ident("cfg_attr")
                        || attr.path().is_ident("cfg")
                    {
                        notes.push(attr.to_token_stream().to_string());
                    }
                }
                fields
                    .entry(id.to_string())
                    .or_insert_with(Vec::new)
                    .extend(notes);
            }
            contexts.insert(name, Some(fields));
        }
        Ok(Self {
            handlers,
            contexts,
            root_paths,
        })
    }

    pub fn fields(&self, handler: &str) -> Option<&FieldNotes> {
        let name = self.handlers.get(handler)?.as_deref()?;
        if !self.root_paths.contains(name) {
            return None;
        }
        self.contexts.get(root_context(name))?.as_ref()
    }
}

fn root_context(path: &str) -> &str {
    path.strip_prefix("crate::")
        .or_else(|| path.strip_prefix("super::"))
        .unwrap_or(path)
}
