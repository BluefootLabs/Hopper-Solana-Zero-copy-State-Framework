//! Anchor's nested accounts structs, written out in the struct that holds
//! them.
//!
//! Anchor reads a field whose type is another `#[derive(Accounts)]` struct
//! as that struct's accounts, in its place: `foo: Foo<'info>` takes the
//! accounts of `Foo` at that point of the instruction's list. Hopper embeds
//! only a context that holds no account data, creates nothing and takes no
//! arguments, and most nested structs do one of those. So the port writes
//! the nested accounts into the outer struct, in the same place and order,
//! named `foo_<field>`. The instruction's account list does not change, and
//! a handler's `ctx.accounts.foo.x` becomes `ctx.accounts.foo_x`.
//!
//! This runs on the source, before any fact about a context is gathered,
//! so the passes after it see flat contexts only. Each nested struct stays
//! declared: it may be an instruction's own context too.

use super::*;

/// The program accounts Hopper's derive finds by name. A nested struct's
/// keeps its name when the outer struct has no account of that name.
const ROLES: &[&str] = &[
    "system_program",
    "token_program",
    "associated_token_program",
];

/// An accounts struct as the source declares it, and where.
struct Declared {
    item: ItemStruct,
    file: usize,
    module: Vec<String>,
}

/// A field of a struct once its nested structs are written out.
#[derive(Clone)]
struct Flat {
    field: syn::Field,
    name: String,
    /// The names that reach it in the source: `["foo", "x"]` for the
    /// field `x` of the nested `foo`.
    path: Vec<String>,
}

/// A struct once its nested structs are written out.
#[derive(Clone)]
struct Written {
    fields: Vec<Flat>,
    /// The `#[instruction(..)]` arguments, None when the translator cannot
    /// read the list.
    args: Option<Vec<(syn::Ident, Type)>>,
    /// Whether a nested struct's list is longer than the struct's own.
    extended: bool,
    /// The path of each nested struct written out, and its name.
    nested: Vec<(Vec<String>, String)>,
}

/// What the bodies of a flattened struct read through.
#[derive(Default)]
struct Names {
    /// Each path in the source that reaches a field, and the field's name.
    flat: BTreeMap<Vec<String>, String>,
    /// Each path that reaches a nested struct, the struct's name and the
    /// fields it became.
    nested: BTreeMap<Vec<String>, (String, Vec<String>)>,
}

impl Names {
    fn of(written: &Written) -> Self {
        let mut names = Names::default();
        for flat in &written.fields {
            if flat.path.len() > 1 {
                names.flat.insert(flat.path.clone(), flat.name.clone());
            }
        }
        for (path, name) in &written.nested {
            let fields = written
                .fields
                .iter()
                .filter(|f| f.path.len() > path.len() && f.path.starts_with(path))
                .map(|f| f.name.clone())
                .collect();
            names.nested.insert(path.clone(), (name.clone(), fields));
        }
        names
    }

    /// The longest path among `names[..]` that reaches a field, at least
    /// `least` names long: how many names it takes, and the field.
    fn field(&self, names: &[String], least: usize) -> Option<(usize, &str)> {
        (least.max(2)..=names.len())
            .rev()
            .find_map(|end| self.flat.get(&names[..end]).map(|f| (end, f.as_str())))
    }

    /// The nested struct the longest path among `names[..]` reaches.
    fn struct_at(&self, names: &[String]) -> Option<&(String, Vec<String>)> {
        (1..=names.len())
            .rev()
            .find_map(|end| self.nested.get(&names[..end]))
    }
}

/// A field of a struct being written out: its own, or one a nested struct
/// brings.
enum Entry {
    Own(syn::Field),
    Nested {
        field: syn::Field,
        inner: String,
        written: Written,
        /// The nested struct's argument names that the outer list names
        /// otherwise.
        renames: BTreeMap<String, String>,
    },
}

struct Flattener<'f> {
    facts: &'f Facts,
    structs: BTreeMap<String, Declared>,
    done: BTreeMap<String, Result<Written, String>>,
    stack: Vec<String>,
    notes: Vec<(String, String)>,
}

/// Writes out every nested accounts struct of the crate, and the reads of
/// them in bodies. Returns the notes for `PORTING.md`, each with its place.
pub(super) fn flatten(files: &mut [&mut syn::File], facts: &Facts) -> Vec<(String, String)> {
    let mut structs = BTreeMap::new();
    for (at, file) in files.iter().enumerate() {
        collect(&file.items, at, &mut Vec::new(), &mut structs);
    }
    let nests = structs.values().any(|d| {
        d.item
            .fields
            .iter()
            .any(|f| nested_in(&f.ty, &structs).is_some())
    });
    if !nests {
        return Vec::new();
    }
    let mut flattener = Flattener {
        facts,
        structs,
        done: BTreeMap::new(),
        stack: Vec::new(),
        notes: Vec::new(),
    };
    let names: Vec<String> = flattener.structs.keys().cloned().collect();
    let mut written = BTreeMap::new();
    for name in names {
        let nests = flattener.structs[&name]
            .item
            .fields
            .iter()
            .any(|f| nested_in(&f.ty, &flattener.structs).is_some());
        if !nests {
            continue;
        }
        match flattener.write(&name) {
            Ok(w) if !w.nested.is_empty() => {
                written.insert(name, w);
            }
            Ok(_) => {}
            Err(reason) => flattener.notes.push((
                name,
                format!("its nested contexts stay nested, and Hopper embeds one only when it holds no account data, creates nothing and takes no arguments: {reason}"),
            )),
        }
    }
    for file in files.iter_mut() {
        apply(&mut file.items, &written);
    }
    let contexts: BTreeMap<String, Names> = written
        .iter()
        .map(|(name, w)| (name.clone(), Names::of(w)))
        .collect();
    let mut notes = flattener.notes;
    narrow_readers(files, &contexts, &flattener.structs, facts, &mut notes);
    let mut bodies = Bodies {
        contexts: &contexts,
        bases: Vec::new(),
        place: String::new(),
        notes: Vec::new(),
    };
    for file in files.iter_mut() {
        bodies.visit_file_mut(file);
    }
    notes.extend(bodies.notes);
    notes
}

// A private helper can borrow one layout instead of the whole nested
// context. Change its signature only if every parameter use is a field
// read and every use of the function is a direct shared-borrow call.
fn narrow_readers(
    files: &mut [&mut syn::File],
    contexts: &BTreeMap<String, Names>,
    structs: &BTreeMap<String, Declared>,
    facts: &Facts,
    notes: &mut Vec<(String, String)>,
) {
    let nested: BTreeSet<_> = contexts
        .values()
        .flat_map(|n| n.nested.values().map(|(name, _)| name.as_str()))
        .collect();
    if nested.is_empty() {
        return;
    }
    let all = files
        .iter()
        .map(|file| file.to_token_stream())
        .collect::<TokenStream>();
    for file in files.iter_mut() {
        let helpers: Vec<_> = file
            .items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| {
                let Item::Fn(f) = item else { return None };
                let (function, field) = reader(f, &nested, structs, facts)?;
                Some((index, function, field))
            })
            .collect();
        for (index, function, field) in helpers {
            let name = &function.sig.ident;
            // A reference in a macro, a shadowing binding or a second
            // declaration makes the count differ. Keep the original then.
            let uses = occurrences(all.clone(), name);
            let mut calls = ReaderCalls {
                name,
                field: &field,
                count: 0,
            };
            let mut trial = file.clone();
            calls.visit_file_mut(&mut trial);
            if calls.count > 0 && calls.count + 1 == uses {
                notes.push((name.to_string(), format!("borrows the `{field}` layout directly. The enclosing context still checks every account before this call.")));
                trial.items[index] = Item::Fn(function);
                **file = trial;
            }
        }
    }
}

fn occurrences(stream: TokenStream, name: &syn::Ident) -> usize {
    stream
        .into_iter()
        .map(|token| match token {
            TokenTree::Ident(id) => usize::from(id == *name),
            TokenTree::Group(group) => occurrences(group.stream(), name),
            _ => 0,
        })
        .sum()
}

fn reader(
    f: &syn::ItemFn,
    nested: &BTreeSet<&str>,
    structs: &BTreeMap<String, Declared>,
    facts: &Facts,
) -> Option<(syn::ItemFn, syn::Ident)> {
    if !matches!(f.vis, syn::Visibility::Inherited)
        || f.sig.inputs.len() != 1
        || !f.sig.generics.params.is_empty()
        || !f.attrs.is_empty()
    {
        return None;
    }
    let mut result = f.clone();
    let FnArg::Typed(input) = result.sig.inputs.first_mut()? else {
        return None;
    };
    let Pat::Ident(param) = input.pat.as_ref() else {
        return None;
    };
    let Type::Reference(ty) = input.ty.as_mut() else {
        return None;
    };
    let context = last_ident(&ty.elem)?;
    if ty.mutability.is_some() || !nested.contains(context.as_str()) || param.subpat.is_some() {
        return None;
    }
    let source = &structs.get(&context)?.item;
    for field in &source.fields {
        if last_ident(&field.ty).as_deref() != Some("Account") {
            continue;
        }
        let Some(layout) = held(&field.ty, facts) else {
            continue;
        };
        if facts.states.get(&layout.layout)?.dynamic() {
            continue;
        }
        let mut accesses = Reads {
            param: &param.ident,
            field: field.ident.as_ref()?,
            layout: &layout.layout,
            facts,
            count: 0,
        };
        let mut body = f.block.clone();
        accesses.visit_block_mut(&mut body);
        if accesses.count > 0
            && accesses.count == occurrences(f.block.to_token_stream(), &param.ident)
        {
            result.block = body;
            *ty.elem = layout.path;
            return Some((result, field.ident.clone()?));
        }
    }
    None
}

struct Reads<'a> {
    param: &'a syn::Ident,
    field: &'a syn::Ident,
    layout: &'a str,
    facts: &'a Facts,
    count: usize,
}

impl VisitMut for Reads<'_> {
    fn visit_macro_mut(&mut self, mac: &mut syn::Macro) {
        each_argument(mac, |expr| self.visit_expr_mut(expr));
    }

    fn visit_expr_field_mut(&mut self, access: &mut syn::ExprField) {
        if let Expr::Field(account) = access.base.as_ref() {
            if matches!(&account.member, Member::Named(id) if id == self.field)
                && matches!(account.base.as_ref(), Expr::Path(p) if p.path.is_ident(self.param))
                && matches!(&access.member, Member::Named(id) if self.facts.field_type(self.layout, &id.to_string()).is_some())
            {
                access.base = account.base.clone();
                self.count += 1;
                return;
            }
        }
        visit_mut::visit_expr_field_mut(self, access);
    }
}

struct ReaderCalls<'a> {
    name: &'a syn::Ident,
    field: &'a syn::Ident,
    count: usize,
}

impl VisitMut for ReaderCalls<'_> {
    fn visit_expr_call_mut(&mut self, call: &mut syn::ExprCall) {
        visit_mut::visit_expr_call_mut(self, call);
        if call.args.len() != 1
            || !matches!(call.func.as_ref(), Expr::Path(p) if p.path.is_ident(self.name))
        {
            return;
        }
        let Expr::Reference(arg) = &mut call.args[0] else {
            return;
        };
        if arg.mutability.is_none() && matches!(arg.expr.as_ref(), Expr::Field(_)) {
            let base = &arg.expr;
            let field = self.field;
            arg.expr = parse_quote!(#base.#field);
            self.count += 1;
        }
    }
}

/// Every `#[derive(Accounts)]` struct, by name: the first of a name.
fn collect(
    items: &[Item],
    file: usize,
    module: &mut Vec<String>,
    out: &mut BTreeMap<String, Declared>,
) {
    for item in items {
        match item {
            Item::Struct(s) if derives(&s.attrs, "Accounts") => {
                out.entry(s.ident.to_string()).or_insert_with(|| Declared {
                    item: s.clone(),
                    file,
                    module: module.clone(),
                });
            }
            Item::Mod(m) => {
                if let Some((_, inner)) = &m.content {
                    module.push(m.ident.to_string());
                    collect(inner, file, module, out);
                    module.pop();
                }
            }
            _ => {}
        }
    }
}

/// The accounts struct a field's type names, which Anchor reads in place.
fn nested_in(ty: &Type, structs: &BTreeMap<String, Declared>) -> Option<String> {
    let Type::Path(p) = ty else { return None };
    if p.qself.is_some() {
        return None;
    }
    let name = p.path.segments.last()?.ident.to_string();
    structs.contains_key(&name).then_some(name)
}

impl Flattener<'_> {
    fn write(&mut self, name: &str) -> Result<Written, String> {
        if let Some(done) = self.done.get(name) {
            return done.clone();
        }
        if self.stack.iter().any(|n| n == name) {
            return Err(format!("`{name}` holds itself"));
        }
        self.stack.push(name.to_owned());
        let written = self.write_new(name);
        self.stack.pop();
        self.done.insert(name.to_owned(), written.clone());
        written
    }

    /// Whether a nested struct can be written out where it is used.
    fn nestable(&self, name: &str) -> Result<(), String> {
        let item = &self.structs[name].item;
        if self.facts.contexts_twice.contains(name) {
            return Err(format!(
                "`{name}` is declared more than once, and the translator cannot tell which declaration this is"
            ));
        }
        if item
            .generics
            .params
            .iter()
            .any(|p| !matches!(p, syn::GenericParam::Lifetime(_)))
        {
            return Err(format!("`{name}` takes a type or constant parameter"));
        }
        if has_attr(&item.attrs, "event_cpi") {
            return Err(format!(
                "`{name}` has `#[event_cpi]`, whose two accounts would land in the middle of this struct"
            ));
        }
        Ok(())
    }

    fn write_new(&mut self, name: &str) -> Result<Written, String> {
        if self.facts.contexts_twice.contains(name) {
            return Err(format!(
                "`{name}` is declared more than once, and the translator keeps one set of facts per name"
            ));
        }
        let s = self.structs[name].item.clone();
        let own_args = match s.attrs.iter().find(|a| a.path().is_ident("instruction")) {
            None => Some(Vec::new()),
            Some(attr) => attr
                .meta
                .require_list()
                .ok()
                .and_then(|list| instruction_args(list.tokens.clone())),
        };
        let mut args = own_args.clone();
        let mut entries = Vec::new();
        for field in &s.fields {
            let Some(ident) = &field.ident else {
                return Err(format!("`{name}` has fields with no names"));
            };
            let Some(inner) = nested_in(&field.ty, &self.structs) else {
                entries.push(Entry::Own(field.clone()));
                continue;
            };
            let merged = self
                .nestable(&inner)
                .and_then(|()| self.write(&inner))
                .and_then(|written| {
                    if written.fields.is_empty() && account_attrs(field) {
                        return Err(format!(
                            "`{inner}` has no accounts to carry the constraint on `{ident}`"
                        ));
                    }
                    let mut list = args.clone();
                    let renames = merge(&mut list, written.args.as_deref(), name, &inner)?;
                    args = list;
                    Ok((written, renames))
                });
            match merged {
                Ok((written, renames)) => entries.push(Entry::Nested {
                    field: field.clone(),
                    inner,
                    written,
                    renames,
                }),
                Err(reason) => {
                    self.notes.push((
                        format!("{name}.{ident}"),
                        format!("stays a nested context, which Hopper embeds only when it holds no account data, creates nothing and takes no arguments: {reason}"),
                    ));
                    entries.push(Entry::Own(field.clone()));
                }
            }
        }
        let extended = match (&own_args, &args) {
            (Some(own), Some(all)) => all.len() > own.len(),
            _ => false,
        };
        // Names: an own field keeps its name; a nested one is
        // `<outer>_<inner>`, or its bare name for a program Hopper finds by
        // name, and ends in `_` when that is taken.
        let mut taken: BTreeSet<String> = entries
            .iter()
            .filter_map(|e| match e {
                Entry::Own(f) => f.ident.as_ref().map(ToString::to_string),
                Entry::Nested { .. } => None,
            })
            .collect();
        let mut fields: Vec<Flat> = Vec::new();
        let mut nested: Vec<(Vec<String>, String)> = Vec::new();
        // The last field each nested struct brings, by the nested field's
        // place among `fields`, and the constraints written on that field.
        let mut moved: Vec<(usize, String, Vec<Arg>)> = Vec::new();
        for entry in entries {
            match entry {
                Entry::Own(field) => {
                    let own = field
                        .ident
                        .as_ref()
                        .map(ToString::to_string)
                        .unwrap_or_default();
                    fields.push(Flat {
                        name: own.clone(),
                        path: vec![own],
                        field,
                    });
                }
                Entry::Nested {
                    field,
                    inner,
                    written,
                    renames,
                } => {
                    let outer = field
                        .ident
                        .as_ref()
                        .map(ToString::to_string)
                        .unwrap_or_default();
                    let mut map = renames;
                    let mut news = Vec::new();
                    for flat in &written.fields {
                        let role =
                            ROLES.contains(&flat.name.as_str()) && !taken.contains(&flat.name);
                        let mut new = if role {
                            flat.name.clone()
                        } else {
                            format!("{outer}_{}", flat.name)
                        };
                        if taken.contains(&new) {
                            let first = new.clone();
                            while taken.contains(&new) {
                                new.push('_');
                            }
                            self.notes.push((
                                format!("{name}.{new}"),
                                format!("is the field `{}` of the nested `{outer}`, and `{first}` was taken, so its name ends in `_`", flat.name),
                            ));
                        }
                        taken.insert(new.clone());
                        map.insert(flat.name.clone(), new.clone());
                        news.push(new);
                    }
                    let ticks = lifetimes(&self.structs[&inner].item, &field.ty);
                    for (flat, new) in written.fields.iter().zip(&news) {
                        let mut copy = flat.field.clone();
                        copy.ident = Some(syn::Ident::new(new, proc_macro2::Span::call_site()));
                        let place = format!("{name}.{new}");
                        copy.attrs = copy
                            .attrs
                            .iter()
                            .map(|attr| {
                                if attr.path().is_ident("account") {
                                    self.carry(attr, &map, new, &copy.ty, &place)
                                } else {
                                    attr.clone()
                                }
                            })
                            .collect();
                        let mut path = vec![outer.clone()];
                        path.extend(flat.path.iter().cloned());
                        fields.push(Flat {
                            field: rebuilt(&copy, &ticks),
                            name: new.clone(),
                            path,
                        });
                    }
                    let constraints: Vec<Arg> = field
                        .attrs
                        .iter()
                        .filter(|a| a.path().is_ident("account"))
                        .flat_map(account_args)
                        .collect();
                    if !constraints.is_empty() && !news.is_empty() {
                        moved.push((fields.len() - 1, outer.clone(), constraints));
                    }
                    nested.push((vec![outer.clone()], inner.clone()));
                    for (path, under) in &written.nested {
                        let mut full = vec![outer.clone()];
                        full.extend(path.iter().cloned());
                        nested.push((full, under.clone()));
                    }
                    let mut listed: Vec<String> = news.iter().map(|n| format!("`{n}`")).collect();
                    if listed.is_empty() {
                        listed.push("none".to_owned());
                    }
                    let elsewhere = {
                        let (a, b) = (&self.structs[name], &self.structs[&inner]);
                        a.file != b.file || a.module != b.module
                    };
                    let scope = if elsewhere {
                        format!(" `{inner}` is declared in another module: a type its fields name must be in scope here")
                    } else {
                        String::new()
                    };
                    self.notes.push((
                        format!("{name}.{outer}"),
                        format!("the accounts of the nested `{inner}` are fields of `{name}` now, in the same place: {}. A client passes the same accounts in the same order, and the manifest names them so.{scope}", listed.join(", ")),
                    ));
                }
            }
        }
        let written = Written {
            fields,
            args,
            extended,
            nested,
        };
        let names = Names::of(&written);
        let mut written = written;
        // The outer struct's own constraints name nested accounts as
        // `foo.x`, which is `foo_x` now.
        for flat in &mut written.fields {
            if flat.path.len() != 1 {
                continue;
            }
            let place = format!("{name}.{}", flat.name);
            for attr in &mut flat.field.attrs {
                if !attr.path().is_ident("account") {
                    continue;
                }
                let syn::Meta::List(list) = &mut attr.meta else {
                    continue;
                };
                let mut whole = BTreeSet::new();
                list.tokens = walk(
                    list.tokens.clone(),
                    &BTreeMap::new(),
                    Some(&names),
                    &mut whole,
                );
                self.whole(&place, &whole, &names);
            }
        }
        // A constraint on the nested field checks on the last account it
        // brings.
        for (last, outer, constraints) in moved {
            let mut pieces = Vec::new();
            let mut whole = BTreeSet::new();
            for arg in constraints {
                if arg.key != "constraint" {
                    continue;
                }
                let value = walk(arg.value, &BTreeMap::new(), Some(&names), &mut whole);
                let error = arg
                    .error
                    .map(|e| walk(e, &BTreeMap::new(), Some(&names), &mut whole));
                pieces.push(emit("constraint", value, error));
            }
            if pieces.is_empty() {
                continue;
            }
            let target = &mut written.fields[last];
            target
                .field
                .attrs
                .push(parse_quote!(#[account(#(#pieces),*)]));
            self.notes.push((
                format!("{name}.{outer}"),
                format!("the constraint on the nested `{outer}` is checked on `{}`, the last of its accounts", target.name),
            ));
            self.whole(&format!("{name}.{outer}"), &whole, &names);
        }
        Ok(written)
    }

    /// Notes a nested struct a constraint names whole, which no field is.
    fn whole(&mut self, place: &str, whole: &BTreeSet<String>, names: &Names) {
        for outer in whole {
            let Some((inner, fields)) = names.nested.get(&vec![outer.clone()]) else {
                continue;
            };
            let listed: Vec<String> = fields.iter().map(|f| format!("`{f}`")).collect();
            self.notes.push((
                place.to_owned(),
                format!("a constraint names the nested `{outer}` whole, and it is left as written: the accounts of `{inner}` are {} now. Write the check over those", listed.join(", ")),
            ));
        }
    }

    /// A nested field's `#[account(..)]` with its sibling names and
    /// argument names as the outer struct writes them. `has_one = x` on a
    /// renamed `x` becomes a constraint, since Hopper's `has_one` needs the
    /// layout field and the account to share a name.
    fn carry(
        &mut self,
        attr: &Attribute,
        map: &BTreeMap<String, String>,
        field: &str,
        ty: &Type,
        place: &str,
    ) -> Attribute {
        let args = account_args(attr);
        if args.is_empty() {
            return attr.clone();
        }
        let token = matches!(token_field(ty), Some(TokenField::Account { .. }));
        let mut pieces = Vec::new();
        for arg in args {
            let mut ignored = BTreeSet::new();
            let error = arg.error.clone().map(|e| walk(e, map, None, &mut ignored));
            let target = text(&arg.value);
            let renamed = map.get(&target).filter(|new| **new != target);
            match (
                arg.key.as_str(),
                renamed,
                syn::parse_str::<syn::Ident>(&target),
            ) {
                ("has_one", Some(new), Ok(old)) => {
                    let new = format_ident!("{new}");
                    let this = format_ident!("{field}");
                    if token && (target == "owner" || target == "mint") {
                        let key = if target == "owner" {
                            "token::authority"
                        } else {
                            "token::mint"
                        };
                        pieces.push(emit(key, quote!(#new), error));
                    } else {
                        let failed = error
                            .clone()
                            .unwrap_or_else(|| quote!(ProgramError::InvalidAccountData));
                        pieces.push(emit(
                            "constraint",
                            quote!(#this.#old == #new.key()),
                            Some(failed),
                        ));
                        let fails = if error.is_some() {
                            "It fails with the original's error"
                        } else {
                            "It fails with `InvalidAccountData`, as Hopper's `has_one` does"
                        };
                        self.notes.push((
                            place.to_owned(),
                            format!("`has_one = {old}` became the constraint `{this}.{old} == {new}.key()`, since Hopper's `has_one` needs the layout field and the account to share a name, and the account is `{new}` now. {fails}"),
                        ));
                    }
                }
                _ => {
                    let value = walk(arg.value, map, None, &mut ignored);
                    pieces.push(emit(&arg.key, value, error));
                }
            }
        }
        parse_quote!(#[account(#(#pieces),*)])
    }
}

/// Whether the field carries `#[account(..)]`.
fn account_attrs(field: &syn::Field) -> bool {
    field.attrs.iter().any(|a| a.path().is_ident("account"))
}

/// Lines up a nested struct's `#[instruction(..)]` list with the outer
/// one's. Anchor decodes each list from the start of the instruction data,
/// so they agree by place. Returns the nested names the outer list names
/// otherwise; a longer nested list extends the outer one.
fn merge(
    args: &mut Option<Vec<(syn::Ident, Type)>>,
    inner: Option<&[(syn::Ident, Type)]>,
    outer: &str,
    nested: &str,
) -> Result<BTreeMap<String, String>, String> {
    let mut renames = BTreeMap::new();
    let Some(inner) = inner else {
        return Err(format!(
            "the translator cannot read the `#[instruction(..)]` of `{nested}`"
        ));
    };
    if inner.is_empty() {
        return Ok(renames);
    }
    let Some(args) = args else {
        return Err(format!(
            "the translator cannot read the `#[instruction(..)]` of `{outer}` to line up the arguments of `{nested}` with it"
        ));
    };
    for (at, (name, ty)) in inner.iter().enumerate() {
        match args.get(at) {
            Some((known, known_ty)) => {
                if text(known_ty) != text(ty) {
                    return Err(format!(
                        "`{nested}` reads `{name}: {}` where `{outer}` reads `{known}: {}`",
                        show(ty),
                        show(known_ty)
                    ));
                }
                if known != name {
                    renames.insert(name.to_string(), known.to_string());
                }
            }
            None => args.push((name.clone(), ty.clone())),
        }
    }
    Ok(renames)
}

/// The nested struct's lifetimes, by the ones the outer struct gives it.
fn lifetimes(inner: &ItemStruct, used: &Type) -> BTreeMap<String, String> {
    let params: Vec<String> = inner
        .generics
        .lifetimes()
        .map(|l| l.lifetime.ident.to_string())
        .collect();
    let Type::Path(p) = used else {
        return BTreeMap::new();
    };
    let Some(PathArguments::AngleBracketed(args)) = p.path.segments.last().map(|s| &s.arguments)
    else {
        return BTreeMap::new();
    };
    let given: Vec<String> = args
        .args
        .iter()
        .filter_map(|a| match a {
            GenericArgument::Lifetime(l) => Some(l.ident.to_string()),
            _ => None,
        })
        .collect();
    if given.iter().any(|l| l == "_") {
        return BTreeMap::new();
    }
    params
        .into_iter()
        .zip(given)
        .filter(|(a, b)| a != b)
        .collect()
}

/// The field with its lifetimes renamed and no place in the original, so
/// the comments of the struct it came from stay with that struct.
fn rebuilt(field: &syn::Field, lifetimes: &BTreeMap<String, String>) -> syn::Field {
    let tokens = relifetime(unplaced(field), lifetimes);
    syn::parse::Parser::parse2(syn::Field::parse_named, tokens).unwrap_or_else(|_| field.clone())
}

fn relifetime(tokens: TokenStream, map: &BTreeMap<String, String>) -> TokenStream {
    if map.is_empty() {
        return tokens;
    }
    let mut out = Vec::new();
    let mut tick = false;
    for tree in tokens {
        let next = match tree {
            TokenTree::Group(group) => {
                let mut inner =
                    proc_macro2::Group::new(group.delimiter(), relifetime(group.stream(), map));
                inner.set_span(group.span());
                TokenTree::Group(inner)
            }
            TokenTree::Ident(ident) if tick => match map.get(&ident.to_string()) {
                Some(new) => TokenTree::Ident(syn::Ident::new(new, ident.span())),
                None => TokenTree::Ident(ident),
            },
            other => other,
        };
        tick = matches!(&next, TokenTree::Punct(p) if p.as_char() == '\'');
        out.push(next);
    }
    out.into_iter().collect()
}

/// `key = value @ error`, `key @ error` or `key`.
fn emit(key: &str, value: TokenStream, error: Option<TokenStream>) -> TokenStream {
    let key: TokenStream = key.parse().unwrap_or_default();
    let base = if value.is_empty() {
        key
    } else {
        quote!(#key = #value)
    };
    match error {
        Some(error) => quote!(#base @ #error),
        None => base,
    }
}

/// Whether the name at `at` stands alone: not a member after `.`, a path
/// segment next to `::`, a lifetime or a macro's name.
fn free(trees: &[TokenTree], at: usize) -> bool {
    let is = |offset: isize, c: char| {
        at.checked_add_signed(offset)
            .and_then(|i| trees.get(i))
            .is_some_and(|t| punct(t, c))
    };
    let member = is(-1, '.') && !is(-2, '.');
    let segment = (is(-1, ':') && is(-2, ':')) || (is(1, ':') && is(2, ':'));
    !(member || segment || is(-1, '\'') || is(1, '!'))
}

/// `tokens` with each free name in `names` written as its new name, and,
/// when `paths` is given, each `foo.x` that reaches a field written as the
/// field it is now. A nested struct named whole goes into `whole`.
fn walk(
    tokens: TokenStream,
    names: &BTreeMap<String, String>,
    paths: Option<&Names>,
    whole: &mut BTreeSet<String>,
) -> TokenStream {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let mut out: Vec<TokenTree> = Vec::with_capacity(trees.len());
    let mut at = 0;
    while at < trees.len() {
        match &trees[at] {
            TokenTree::Group(group) => {
                let mut inner = proc_macro2::Group::new(
                    group.delimiter(),
                    walk(group.stream(), names, paths, whole),
                );
                inner.set_span(group.span());
                out.push(TokenTree::Group(inner));
                at += 1;
            }
            TokenTree::Ident(ident) if free(&trees, at) => {
                if let Some(paths) = paths {
                    // The names of `a.b.c`, each at its place.
                    let mut chain = vec![(ident.to_string(), at)];
                    let mut next = at + 1;
                    while let (Some(dot), Some(TokenTree::Ident(member))) =
                        (trees.get(next), trees.get(next + 1))
                    {
                        if !punct(dot, '.') {
                            break;
                        }
                        chain.push((member.to_string(), next + 1));
                        next += 2;
                    }
                    let names_only: Vec<String> = chain.iter().map(|(n, _)| n.clone()).collect();
                    if let Some((taken, flat)) = paths.field(&names_only, 2) {
                        out.push(TokenTree::Ident(syn::Ident::new(flat, ident.span())));
                        at = chain[taken - 1].1 + 1;
                        continue;
                    }
                    if paths.nested.contains_key(&names_only[..1]) {
                        whole.insert(ident.to_string());
                    }
                }
                match names.get(&ident.to_string()) {
                    Some(new) => out.push(TokenTree::Ident(syn::Ident::new(new, ident.span()))),
                    None => out.push(trees[at].clone()),
                }
                at += 1;
            }
            other => {
                out.push(other.clone());
                at += 1;
            }
        }
    }
    out.into_iter().collect()
}

/// Writes each flattened struct's fields and argument list into the file.
fn apply(items: &mut [Item], written: &BTreeMap<String, Written>) {
    for item in items {
        match item {
            Item::Struct(s) if derives(&s.attrs, "Accounts") => {
                let Some(w) = written.get(&s.ident.to_string()) else {
                    continue;
                };
                let Fields::Named(named) = &mut s.fields else {
                    continue;
                };
                named.named = w.fields.iter().map(|f| f.field.clone()).collect();
                if let (true, Some(args)) = (w.extended, &w.args) {
                    let params = args.iter().map(|(n, t)| quote!(#n: #t));
                    let attr: Attribute = parse_quote!(#[instruction(#(#params),*)]);
                    match s
                        .attrs
                        .iter()
                        .position(|a| a.path().is_ident("instruction"))
                    {
                        Some(at) => s.attrs[at] = attr,
                        None => s.attrs.push(attr),
                    }
                }
            }
            Item::Mod(m) => {
                if let Some((_, inner)) = &mut m.content {
                    apply(inner, written);
                }
            }
            _ => {}
        }
    }
}

/// A name a body reads a flattened struct through.
#[derive(Clone)]
struct Base {
    /// The name or chain: `ctx.accounts`, `self`, `accounts`.
    text: String,
    /// What a field written out is read from, for a local that stood for
    /// a nested struct: `ctx.accounts` for `let foo = &ctx.accounts.foo;`.
    instead: Option<Expr>,
    /// The flattened struct. None for a name that hides a base.
    context: Option<String>,
    /// The nested fields a local stood for: `["foo"]` above.
    prefix: Vec<String>,
}

impl Base {
    fn hiding(name: String) -> Self {
        Base {
            text: name,
            instead: None,
            context: None,
            prefix: Vec::new(),
        }
    }
}

/// What an expression that reads fields reaches.
enum Found {
    /// A field written out, and the expression that reads it now.
    Flat(Expr),
    /// A nested struct named whole: the struct, the outer one and the
    /// fields it became.
    Whole(String, String, Vec<String>),
    None,
}

/// `expr` as the expression it reads fields from and those fields' names:
/// `ctx.accounts.foo.x` is `ctx` and `[accounts, foo, x]`.
fn chain(expr: &Expr) -> (&Expr, Vec<&syn::Ident>) {
    let mut names = Vec::new();
    let mut at = expr;
    while let Expr::Field(field) = at {
        let Member::Named(name) = &field.member else {
            break;
        };
        names.push(name);
        at = &field.base;
    }
    names.reverse();
    (at, names)
}

fn rebuild(root: &Expr, names: &[&syn::Ident]) -> Expr {
    let mut out = root.clone();
    for name in names {
        out = parse_quote!(#out.#name);
    }
    out
}

/// The names a pattern binds.
fn bound(pat: &Pat) -> Vec<String> {
    struct Bound(Vec<String>);
    impl<'ast> Visit<'ast> for Bound {
        fn visit_pat_ident(&mut self, p: &'ast syn::PatIdent) {
            self.0.push(p.ident.to_string());
            visit::visit_pat_ident(self, p);
        }
    }
    let mut found = Bound(Vec::new());
    found.visit_pat(pat);
    found.0
}

/// The reads of flattened structs in function bodies.
struct Bodies<'n> {
    contexts: &'n BTreeMap<String, Names>,
    bases: Vec<Base>,
    place: String,
    notes: Vec<(String, String)>,
}

/// A local bound to a flattened struct or to a nested one.
enum Local {
    Accounts(Base),
    Nested(Base),
}

impl Bodies<'_> {
    /// The base an expression reads through, and how many of its names
    /// that takes: `ctx.accounts` takes `accounts` of `ctx`.
    fn base_of(&self, root: &Expr, names: &[&syn::Ident]) -> Option<(&Base, usize)> {
        let root_text = text(root);
        let mut keys = vec![root_text.clone()];
        for name in names {
            let next = format!("{}.{name}", keys.last().expect("one key"));
            keys.push(next);
        }
        for base in self.bases.iter().rev() {
            if base.context.is_none() {
                if base.text == root_text {
                    return None;
                }
                continue;
            }
            if let Some(taken) = keys.iter().position(|key| *key == base.text) {
                return Some((base, taken));
            }
        }
        None
    }

    fn resolve(&self, expr: &Expr) -> Found {
        let (root, names) = chain(expr);
        let Some((base, taken)) = self.base_of(root, &names) else {
            return Found::None;
        };
        let context = base.context.as_deref().expect("a base");
        let Some(of) = self.contexts.get(context) else {
            return Found::None;
        };
        let rest: Vec<String> = base
            .prefix
            .iter()
            .cloned()
            .chain(names[taken..].iter().map(ToString::to_string))
            .collect();
        if let Some((used, flat)) = of.field(&rest, base.prefix.len() + 1) {
            let from = match &base.instead {
                Some(instead) => instead.clone(),
                None => rebuild(root, &names[..taken]),
            };
            let first = names[taken];
            let flat = syn::Ident::new(flat, first.span());
            let out: Expr = parse_quote!(#from.#flat);
            return Found::Flat(rebuild(&out, &names[taken + (used - base.prefix.len())..]));
        }
        match of.struct_at(&rest) {
            Some((inner, fields)) => {
                Found::Whole(inner.clone(), context.to_owned(), fields.clone())
            }
            None => Found::None,
        }
    }

    /// The base a `let` binds, when its value is a flattened struct or a
    /// nested one.
    fn local(&self, stmt: &Stmt) -> Option<(String, Local)> {
        let Stmt::Local(local) = stmt else {
            return None;
        };
        let name = match &local.pat {
            Pat::Ident(p) if p.subpat.is_none() => p.ident.to_string(),
            Pat::Type(t) => match t.pat.as_ref() {
                Pat::Ident(p) if p.subpat.is_none() => p.ident.to_string(),
                _ => return None,
            },
            _ => return None,
        };
        let init = local.init.as_ref().filter(|i| i.diverge.is_none())?;
        let mut expr = init.expr.as_ref();
        if let Expr::Reference(r) = expr {
            expr = &r.expr;
        }
        let (root, names) = chain(expr);
        let (base, taken) = self.base_of(root, &names)?;
        let context = base.context.clone()?;
        let of = self.contexts.get(&context)?;
        let rest: Vec<String> = base
            .prefix
            .iter()
            .cloned()
            .chain(names[taken..].iter().map(ToString::to_string))
            .collect();
        if rest.is_empty() {
            return Some((
                name.clone(),
                Local::Accounts(Base {
                    text: name,
                    instead: None,
                    context: Some(context),
                    prefix: Vec::new(),
                }),
            ));
        }
        if !of.nested.contains_key(&rest) {
            return None;
        }
        let instead = match &base.instead {
            Some(instead) => instead.clone(),
            None => rebuild(root, &names[..taken]),
        };
        Some((
            name.clone(),
            Local::Nested(Base {
                text: name,
                instead: Some(instead),
                context: Some(context),
                prefix: rest,
            }),
        ))
    }

    /// Whether every use of `name` in `stmts` reads a field through it.
    fn through(&self, name: &str, base: &Base, stmts: &[Stmt]) -> bool {
        struct Through<'a> {
            name: &'a str,
            base: &'a Base,
            of: &'a Names,
            ok: bool,
        }
        impl<'ast> Visit<'ast> for Through<'_> {
            fn visit_expr(&mut self, expr: &'ast Expr) {
                if let Expr::Field(_) = expr {
                    let (root, names) = chain(expr);
                    if text(root) == self.name {
                        let rest: Vec<String> = self
                            .base
                            .prefix
                            .iter()
                            .cloned()
                            .chain(names.iter().map(ToString::to_string))
                            .collect();
                        if self.of.field(&rest, self.base.prefix.len() + 1).is_none() {
                            self.ok = false;
                        }
                        return;
                    }
                }
                if let Expr::Path(p) = expr {
                    if p.path.is_ident(self.name) {
                        self.ok = false;
                    }
                }
                visit::visit_expr(self, expr);
            }

            fn visit_macro(&mut self, mac: &'ast syn::Macro) {
                match mac.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated) {
                    Ok(args) => {
                        for arg in &args {
                            self.visit_expr(arg);
                        }
                    }
                    Err(_) => {
                        if words(&mac.tokens).contains(self.name) {
                            self.ok = false;
                        }
                    }
                }
            }

            fn visit_pat_ident(&mut self, p: &'ast syn::PatIdent) {
                if p.ident == self.name {
                    self.ok = false;
                }
                visit::visit_pat_ident(self, p);
            }

            fn visit_item(&mut self, _: &'ast Item) {}
        }
        let Some(of) = base.context.as_ref().and_then(|c| self.contexts.get(c)) else {
            return false;
        };
        let mut through = Through {
            name,
            base,
            of,
            ok: true,
        };
        for stmt in stmts {
            through.visit_stmt(stmt);
        }
        through.ok
    }

    /// The bases a function's parameters give: `ctx.accounts` and
    /// `ctx.bumps` of a `Context` of a flattened struct, and a parameter
    /// that is one. Any other parameter hides a base of its name.
    fn params(&mut self, sig: &syn::Signature) {
        for input in &sig.inputs {
            let FnArg::Typed(typed) = input else { continue };
            let Pat::Ident(pat) = typed.pat.as_ref() else {
                continue;
            };
            let name = pat.ident.to_string();
            let mut ty = typed.ty.as_ref();
            while let Type::Reference(r) = ty {
                ty = &r.elem;
            }
            let head = last_ident(ty);
            let context = if matches!(head.as_deref(), Some("Context" | "Ctx")) {
                type_args(ty).first().and_then(|t| last_ident(t))
            } else {
                None
            };
            match (context, head) {
                (Some(context), _) if self.contexts.contains_key(&context) => {
                    for part in ["accounts", "bumps"] {
                        self.bases.push(Base {
                            text: format!("{name}.{part}"),
                            instead: None,
                            context: Some(context.clone()),
                            prefix: Vec::new(),
                        });
                    }
                }
                (None, Some(head)) if self.contexts.contains_key(&head) => {
                    self.bases.push(Base {
                        text: name,
                        instead: None,
                        context: Some(head),
                        prefix: Vec::new(),
                    });
                }
                _ => self.bases.push(Base::hiding(name)),
            }
        }
    }

    fn note_whole(&mut self, expr: &Expr, inner: &str, outer: &str, fields: &[String]) {
        let listed: Vec<String> = fields.iter().map(|f| format!("`{f}`")).collect();
        self.notes.push((
            self.place.clone(),
            format!("`{}` is left as written: the accounts of the nested `{inner}` are fields of `{outer}` now, {}. Pass those where the nested struct went", show(expr), listed.join(", ")),
        ));
    }
}

impl VisitMut for Bodies<'_> {
    fn visit_item_fn_mut(&mut self, f: &mut syn::ItemFn) {
        let depth = self.bases.len();
        let place = std::mem::replace(&mut self.place, f.sig.ident.to_string());
        self.params(&f.sig);
        visit_mut::visit_item_fn_mut(self, f);
        self.bases.truncate(depth);
        self.place = place;
    }

    fn visit_impl_item_fn_mut(&mut self, f: &mut syn::ImplItemFn) {
        let depth = self.bases.len();
        let place = std::mem::replace(&mut self.place, f.sig.ident.to_string());
        self.params(&f.sig);
        visit_mut::visit_impl_item_fn_mut(self, f);
        self.bases.truncate(depth);
        self.place = place;
    }

    fn visit_item_impl_mut(&mut self, i: &mut ItemImpl) {
        let depth = self.bases.len();
        match last_ident(&i.self_ty).filter(|name| self.contexts.contains_key(name)) {
            Some(name) => self.bases.push(Base {
                text: "self".to_owned(),
                instead: None,
                context: Some(name),
                prefix: Vec::new(),
            }),
            None => self.bases.push(Base::hiding("self".to_owned())),
        }
        visit_mut::visit_item_impl_mut(self, i);
        self.bases.truncate(depth);
    }

    fn visit_expr_closure_mut(&mut self, c: &mut syn::ExprClosure) {
        let depth = self.bases.len();
        for input in &c.inputs {
            for name in bound(input) {
                self.bases.push(Base::hiding(name));
            }
        }
        visit_mut::visit_expr_closure_mut(self, c);
        self.bases.truncate(depth);
    }

    fn visit_block_mut(&mut self, block: &mut syn::Block) {
        let depth = self.bases.len();
        let mut at = 0;
        while at < block.stmts.len() {
            match self.local(&block.stmts[at]) {
                Some((_, Local::Accounts(base))) => {
                    self.visit_stmt_mut(&mut block.stmts[at]);
                    self.bases.push(base);
                }
                Some((name, Local::Nested(base))) => {
                    if self.through(&name, &base, &block.stmts[at + 1..]) {
                        block.stmts.remove(at);
                        self.bases.push(base);
                        continue;
                    }
                    self.visit_stmt_mut(&mut block.stmts[at]);
                    self.bases.push(Base::hiding(name));
                }
                None => {
                    self.visit_stmt_mut(&mut block.stmts[at]);
                    if let Stmt::Local(local) = &block.stmts[at] {
                        for name in bound(&local.pat) {
                            self.bases.push(Base::hiding(name));
                        }
                    }
                }
            }
            at += 1;
        }
        self.bases.truncate(depth);
    }

    fn visit_macro_mut(&mut self, mac: &mut syn::Macro) {
        each_argument(mac, |expr| self.visit_expr_mut(expr));
    }

    fn visit_expr_mut(&mut self, expr: &mut Expr) {
        if let Expr::Field(_) = expr {
            match self.resolve(expr) {
                Found::Flat(new) => {
                    *expr = new;
                    return;
                }
                Found::Whole(inner, outer, fields) => {
                    let shown = expr.clone();
                    self.note_whole(&shown, &inner, &outer, &fields);
                    return;
                }
                Found::None => {}
            }
        }
        visit_mut::visit_expr_mut(self, expr);
    }
}
