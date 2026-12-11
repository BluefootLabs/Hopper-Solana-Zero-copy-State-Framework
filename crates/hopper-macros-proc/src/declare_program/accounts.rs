//! Account types from an Anchor IDL.
//!
//! An Anchor IDL lists the accounts a program keeps and the type of each.
//! `declare_program!` turns every one into a type laid over the account's
//! data, so a Hopper program reads another program's account where it
//! lies:
//!
//! ```ignore
//! hopper::declare_program!(amm, "idl/amm.json");
//!
//! #[derive(Accounts)]
//! pub struct Quote<'info> {
//!     pub pool: ExternalAccount<'info, amm::accounts::Pool>,
//! }
//!
//! let pool = ctx.accounts.pool.view()?;
//! let reserves = (pool.reserve_a.get(), pool.reserve_b.get());
//! let label = pool.label()?;
//! ```
//!
//! Binding the account checks its owner, its discriminator and its length.
//! Nothing is decoded and nothing is copied.
//!
//! Borsh writes fields one after the other, so every field before the
//! first string, vector or option is at a fixed place. Those are fields of
//! a generated `<Name>Fixed` struct, typed with Hopper's wire types, and
//! the account type dereferences to it. A field after that point starts
//! where the ones before it end, and is a method that walks to it:
//!
//! | the IDL says | at a fixed place | after a string or a vector |
//! | --- | --- | --- |
//! | `u8`, `i8` | `u8`, `i8` | `u8`, `i8` |
//! | a wider integer | `WireU64` and the like | the integer |
//! | `bool` | `WireBool` | `bool` |
//! | `pubkey` | `Address` | `&Address` |
//! | an enum whose variants carry nothing | `u8` | `u8` |
//! | an array | an array of the element's type | a reference to one |
//! | a struct of fixed size | `types::<Name>` | `&types::<Name>` |
//! | `f32`, `f64`, `u256` | `[u8; N]` | `&[u8; N]` |
//! | `string` | | `&str` |
//! | `bytes`, `Vec<u8>` | | `&[u8]` |
//! | a `vec` of fixed-size values | | a slice of them |
//! | an `option` of any of these | | `Option<..>` of it |
//! | a struct that holds one of these | | a method for each field, named `<field>_<its field>` |
//! | anything else | | `hopper::cpi::Encoded`: its bytes, still encoded |
//!
//! Every struct of fixed size among the IDL's `types` is generated in
//! `types`, as a `#[hopper::pod]` struct with the same fields. It is what a
//! field or a vector element of that type is read as, and a call that takes
//! a vector of them accepts a slice of it.
//!
//! A zero-copy account (`serialization` is `bytemuck` or `bytemuckunsafe`)
//! is the struct as it sits in the program's memory. Its fields are placed
//! as a C compiler places them, or one after the other when the IDL says
//! the struct is packed, and the gaps are named padding fields.
//!
//! A type whose end the macro cannot find stops the list: a generic type,
//! a map. The fields before it are generated, and the ones after it are
//! not. `as_bytes` is always there.
//!
//! A complete fixed layout also gets named values in `writes`. Encoding checks
//! the destination length and field values before the first store. Padding
//! and spare capacity belong to the destination. Fixed-layout events use
//! the same encoder and log their discriminator and fields in one segment.

use std::collections::{BTreeMap, BTreeSet};

use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use serde_json::Value;
use sha2::{Digest, Sha256};
use syn::{Ident, LitStr};

use super::anchor::{field_name, spelled};
use super::camel_to_snake;
pub(super) mod inputs;
mod writes;

/// How deep a chain of type definitions is followed before it is taken for
/// a cycle.
const MAX_DEPTH: usize = 8;

/// The alignment of a 128-bit integer in a program built for SBF. A
/// zero-copy account holds the struct as that build laid it out.
const ALIGN_128: usize = 8;

/// The `types` and `accounts` modules for the Anchor IDL `idl`, or nothing
/// when it declares neither.
pub(super) fn generate(
    idl: &Value,
    span: &LitStr,
    has_program_id: bool,
) -> syn::Result<TokenStream> {
    let types = idl
        .get("types")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let reader = Reader::new(types);

    let structs = reader.type_items();
    let types_module = if structs.is_empty() {
        TokenStream::new()
    } else {
        quote! {
            /// The structs of fixed size the IDL declares, laid over bytes.
            ///
            /// Each is a `#[hopper::pod]` struct with the IDL's fields in
            /// the IDL's order, so its bytes in memory are the bytes the
            /// program stores and sends. An account field of that type is
            /// read as one, a vector of them as a slice, and a call that
            /// takes a vector of them accepts `&[..]` of it.
            pub mod types {
                #( #structs )*
            }
        }
    };

    let mut accounts = Vec::new();
    let mut writers = Vec::new();
    let mut seen = BTreeSet::new();
    for account in idl
        .get("accounts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(name) = account.get("name").and_then(Value::as_str) else {
            continue;
        };
        if !seen.insert(name.to_string()) {
            return Err(syn::Error::new_spanned(
                span,
                format!("Anchor IDL: two accounts are named `{name}`"),
            ));
        }
        if let Some(item) =
            reader.account_item(name, account, span, has_program_id, &mut writers)?
        {
            accounts.push(item);
        }
    }
    // Each account gets `<Name>Fixed` and `<Name>Rest` beside it.
    for name in &seen {
        for part in ["Fixed", "Rest"] {
            let taken = format!("{name}{part}");
            if seen.contains(&taken) {
                return Err(syn::Error::new_spanned(
                    span,
                    format!(
                        "Anchor IDL: the account `{taken}` has the name of the type generated \
                         for a part of the account `{name}`"
                    ),
                ));
            }
        }
    }
    let accounts_module = if accounts.is_empty() {
        TokenStream::new()
    } else {
        let skips = reader.skip_fns();
        quote! {
            /// The accounts the IDL declares, each laid over its data.
            ///
            /// The fields at a fixed place are fields of `<Name>Fixed`,
            /// which the account type dereferences to. A field after a
            /// string, a vector or an option is a method that walks to
            /// it. Bind one in a context as
            /// `ExternalAccount<'info, accounts::<Name>>`, which checks
            /// the owner, the discriminator and the length, or lay it
            /// over bytes with `from_bytes`.
            pub mod accounts {
                #( #skips )*
                #( #accounts )*
            }
        }
    };

    let writes_module = (!writers.is_empty()).then(|| {
        quote! {
            /// Named field values for writing accounts with a known fixed layout.
            pub mod writes { #( #writers )* }
        }
    });
    let events_module = reader.events(idl, span)?;
    Ok(quote! {
        #types_module
        #accounts_module
        #writes_module
        #events_module
    })
}

/// Which rules place the fields of a struct.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Context {
    /// Borsh: one after the other, whatever the struct's `repr`.
    Borsh,
    /// The struct as it sits in memory: by its `repr`.
    Memory,
}

/// The Rust type laid over a value of fixed size.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Overlay {
    U8,
    I8,
    /// A wider integer: a wire type in place, the native type by value.
    Int {
        wire: &'static str,
        native: &'static str,
    },
    Bool,
    Key,
    Float(&'static str),
    WideInt,
    /// Bytes the macro has no narrower type for.
    Raw,
    /// An enum whose variants carry nothing: the variant's index.
    Enum(usize),
    Array(Box<Fixed>, usize),
    /// A struct generated in `types`.
    Struct(String),
}

/// A value that always takes the same number of bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Fixed {
    size: usize,
    /// Its alignment in a C layout. Borsh has none.
    align: usize,
    overlay: Overlay,
}

/// One field of a struct of fixed size.
#[derive(Clone, Debug)]
struct Slot {
    /// `None` for a field of a tuple struct.
    name: Option<String>,
    offset: usize,
    fixed: Fixed,
    docs: Vec<String>,
}

/// Where the fields of a struct of fixed size lie.
#[derive(Clone, Debug)]
struct Layout {
    size: usize,
    align: usize,
    slots: Vec<Slot>,
}

/// How to move past a value in bytes written with Borsh.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Skip {
    /// A value of fixed size.
    Bytes(usize),
    /// A count, then that many elements of one width.
    Counted(usize),
    /// A count, then that many elements, each skipped in turn.
    Each(Box<Skip>),
    /// An option tag, then the value when the tag is 1.
    Maybe(Box<Skip>),
    /// An array of values that vary in length.
    Times(usize, Box<Skip>),
    /// A struct or an enum that has a function of its own.
    Call(String),
}

/// How a field past the fixed part is read.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Read {
    Fixed(Fixed),
    Text,
    Bytes,
    List(Fixed),
    Option(Box<Read>),
    /// The value's bytes, as they are.
    Encoded(Skip),
}

/// One generated method: a field read by walking to it.
#[derive(Clone, Debug)]
struct Leaf {
    name: String,
    /// What lies between the fixed part and this field.
    before: Vec<Skip>,
    read: Read,
    docs: Vec<String>,
    idl_type: String,
}

/// The types of one IDL, and what was worked out about each.
struct Reader<'a> {
    types: &'a [Value],
    /// Whether a value of the named struct always takes at least one byte.
    advances: BTreeMap<String, bool>,
    /// Whether the end of a value of the named type can be found.
    skippable: BTreeMap<String, bool>,
    /// The function that skips each struct or enum of varying length.
    skip_names: BTreeMap<String, Ident>,
}

/// The name a `{"defined": ..}` type gives, and whether it passes generic
/// arguments.
fn defined(ty: &Value) -> Option<(&str, bool)> {
    let defined = ty.get("defined")?;
    let name = defined
        .get("name")
        .and_then(Value::as_str)
        .or_else(|| defined.as_str())?;
    let generic = defined
        .get("generics")
        .and_then(Value::as_array)
        .is_some_and(|generics| !generics.is_empty());
    Some((name, generic))
}

/// `name` as an identifier, with an underscore when it is a reserved word.
fn ident(name: &str) -> Option<Ident> {
    syn::parse_str::<Ident>(name)
        .or_else(|_| syn::parse_str::<Ident>(&format!("{name}_")))
        .ok()
}

/// The name of an account's own field: the IDL's in snake case, or `_0`,
/// `_1` and so on for the fields of a tuple struct, which have none.
fn own_field_name(name: Option<&str>, index: usize) -> String {
    match name {
        Some(name) => field_name(&camel_to_snake(name)),
        None => format!("_{index}"),
    }
}

/// The `docs` of an IDL entry as doc attributes.
fn doc_lines(entry: &Value) -> Vec<String> {
    entry
        .get("docs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|line| format!(" {}", line.trim()))
        .collect()
}

/// The fields of a struct definition or an enum variant: each a name, when
/// it has one, and its type.
fn fields_of(holder: &Value) -> Vec<(Option<&str>, &Value, &Value)> {
    holder
        .get("fields")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|field| match field.get("name").and_then(Value::as_str) {
            Some(name) => (Some(name), field.get("type").unwrap_or(&Value::Null), field),
            None => (None, field, &Value::Null),
        })
        .collect()
}

impl<'a> Reader<'a> {
    fn new(types: &'a [Value]) -> Self {
        let mut reader = Self {
            types,
            advances: BTreeMap::new(),
            skippable: BTreeMap::new(),
            skip_names: BTreeMap::new(),
        };
        let names: Vec<&str> = types
            .iter()
            .filter_map(|def| def.get("name").and_then(Value::as_str))
            .collect();

        // A struct advances when any of its fields does. Start from "none
        // does" and add until nothing changes.
        loop {
            let mut changed = false;
            for name in &names {
                if reader.advances.get(*name) == Some(&true) {
                    continue;
                }
                let advances = reader.def(name).is_some_and(|def| {
                    let body = &def["type"];
                    match body.get("kind").and_then(Value::as_str) {
                        Some("struct") => fields_of(body)
                            .iter()
                            .any(|(_, ty, _)| reader.type_advances(ty, 0)),
                        Some("enum") => true,
                        Some("type") => reader.type_advances(&body["alias"], 0),
                        _ => false,
                    }
                });
                if advances {
                    reader.advances.insert(name.to_string(), true);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }

        // The end of a type can be found when the end of everything in it
        // can. Start from "all can" and remove until nothing changes, so
        // a type that holds itself behind a vector stays in.
        for name in &names {
            reader.skippable.insert(name.to_string(), true);
        }
        loop {
            let mut changed = false;
            for name in &names {
                if reader.skippable.get(*name) != Some(&true) {
                    continue;
                }
                let holds = reader.def(name).is_some_and(|def| {
                    let generic = def
                        .get("generics")
                        .and_then(Value::as_array)
                        .is_some_and(|generics| !generics.is_empty());
                    let body = &def["type"];
                    !generic
                        && match body.get("kind").and_then(Value::as_str) {
                            Some("struct") => fields_of(body)
                                .iter()
                                .all(|(_, ty, _)| reader.skip_of(ty, 0).is_some()),
                            Some("enum") => body
                                .get("variants")
                                .and_then(Value::as_array)
                                .into_iter()
                                .flatten()
                                .all(|variant| {
                                    fields_of(variant)
                                        .iter()
                                        .all(|(_, ty, _)| reader.skip_of(ty, 0).is_some())
                                }),
                            Some("type") => reader.skip_of(&body["alias"], 0).is_some(),
                            _ => false,
                        }
                });
                if !holds {
                    reader.skippable.insert(name.to_string(), false);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }

        // One function for each struct or enum whose length varies.
        let mut taken = BTreeSet::new();
        for name in &names {
            let varies = reader.def(name).is_some_and(|def| {
                matches!(
                    def["type"].get("kind").and_then(Value::as_str),
                    Some("struct" | "enum")
                )
            }) && reader.skippable[*name]
                && reader.advances.get(*name) == Some(&true)
                && reader
                    .fixed_of(
                        &serde_json::json!({ "defined": { "name": name } }),
                        Context::Borsh,
                        0,
                    )
                    .is_none();
            if !varies {
                continue;
            }
            let mut spelled: String = camel_to_snake(name)
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect();
            while !taken.insert(spelled.clone()) {
                spelled.push('_');
            }
            reader
                .skip_names
                .insert(name.to_string(), format_ident!("__skip_{}", spelled));
        }
        reader
    }

    /// The definition of the type `name`.
    fn def(&self, name: &str) -> Option<&'a Value> {
        self.types
            .iter()
            .find(|def| def.get("name").and_then(Value::as_str) == Some(name))
    }

    /// Which rules lay out the definition `def` where the program keeps
    /// it, or `None` for a serialization this does not read.
    fn own_context(def: &Value) -> Option<Context> {
        match def.get("serialization") {
            None => Some(Context::Borsh),
            Some(Value::String(how)) => match how.as_str() {
                "borsh" => Some(Context::Borsh),
                "bytemuck" | "bytemuckunsafe" => Some(Context::Memory),
                _ => None,
            },
            Some(_) => None,
        }
    }

    /// Whether the fields of `def` are placed at multiples of their
    /// alignment, in `context`. `None` when the IDL does not say: a
    /// `repr(Rust)` struct in memory is the compiler's to arrange.
    fn aligned(def: &Value, context: Context) -> Option<bool> {
        if context == Context::Borsh {
            return Some(false);
        }
        match def.get("repr") {
            Some(repr) => {
                if repr.get("packed").and_then(Value::as_bool) == Some(true) {
                    return Some(false);
                }
                match repr.get("kind").and_then(Value::as_str) {
                    Some("c" | "transparent") => Some(true),
                    _ => None,
                }
            }
            // Anchor's `zero_copy` is `repr(C)` when the struct names no
            // `repr`, and `zero_copy(unsafe)` is `repr(packed)`.
            None => match def.get("serialization").and_then(Value::as_str) {
                Some("bytemuck") => Some(true),
                Some("bytemuckunsafe") => Some(false),
                _ => None,
            },
        }
    }

    /// Where the fields of the struct `def` lie under `context`, when all
    /// of them have a fixed size.
    fn layout(&self, def: &Value, context: Context, depth: usize) -> Option<Layout> {
        if depth > MAX_DEPTH {
            return None;
        }
        let generic = def
            .get("generics")
            .and_then(Value::as_array)
            .is_some_and(|generics| !generics.is_empty());
        let body = def.get("type")?;
        if generic || body.get("kind").and_then(Value::as_str) != Some("struct") {
            return None;
        }
        let aligned = Self::aligned(def, context)?;
        let mut slots = Vec::new();
        let mut end = 0usize;
        let mut align = 1usize;
        for (name, ty, field) in fields_of(body) {
            let fixed = self.fixed_of(ty, context, depth + 1)?;
            let offset = if aligned {
                end.checked_next_multiple_of(fixed.align)?
            } else {
                end
            };
            if aligned {
                align = align.max(fixed.align);
            }
            end = offset.checked_add(fixed.size)?;
            slots.push(Slot {
                name: name.map(|name| field_name(&camel_to_snake(name))),
                offset,
                fixed,
                docs: doc_lines(field),
            });
        }
        if aligned {
            if let Some(wanted) = def.pointer("/repr/align").and_then(Value::as_u64) {
                align = align.max(usize::try_from(wanted).ok()?);
            }
            end = end.checked_next_multiple_of(align)?;
        }
        Some(Layout {
            size: end,
            align,
            slots,
        })
    }

    /// Whether `types` gets a struct for the definition `def`.
    fn has_type(&self, def: &Value, depth: usize) -> bool {
        let Some(context) = Self::own_context(def) else {
            return false;
        };
        let Some(layout) = self.layout(def, context, depth) else {
            return false;
        };
        let named = layout.slots.iter().all(|slot| slot.name.is_some());
        let unnamed = layout.slots.iter().all(|slot| slot.name.is_none());
        let padded = layout.size
            != layout
                .slots
                .iter()
                .map(|slot| slot.fixed.size)
                .sum::<usize>();
        layout.size != 0
            && (named || (unnamed && !padded))
            && def
                .get("name")
                .and_then(Value::as_str)
                .and_then(ident)
                .is_some()
    }

    /// The value of IDL type `ty` when it always takes the same number of
    /// bytes under `context`.
    fn fixed_of(&self, ty: &Value, context: Context, depth: usize) -> Option<Fixed> {
        if depth > MAX_DEPTH {
            return None;
        }
        let fixed = |size: usize, align: usize, overlay: Overlay| {
            Some(Fixed {
                size,
                align: if context == Context::Memory { align } else { 1 },
                overlay,
            })
        };
        let int = |size: usize, align: usize, wire: &'static str, native: &'static str| {
            fixed(size, align, Overlay::Int { wire, native })
        };
        if let Some(name) = ty.as_str() {
            return match name {
                "bool" => fixed(1, 1, Overlay::Bool),
                "u8" => fixed(1, 1, Overlay::U8),
                "i8" => fixed(1, 1, Overlay::I8),
                "u16" => int(2, 2, "WireU16", "u16"),
                "i16" => int(2, 2, "WireI16", "i16"),
                "u32" => int(4, 4, "WireU32", "u32"),
                "i32" => int(4, 4, "WireI32", "i32"),
                "u64" => int(8, 8, "WireU64", "u64"),
                "i64" => int(8, 8, "WireI64", "i64"),
                "u128" => int(16, ALIGN_128, "WireU128", "u128"),
                "i128" => int(16, ALIGN_128, "WireI128", "i128"),
                "f32" => fixed(4, 4, Overlay::Float("f32")),
                "f64" => fixed(8, 8, Overlay::Float("f64")),
                // Not a type the compiler lays out, so only Borsh says
                // where its bytes are.
                "u256" | "i256" if context == Context::Borsh => fixed(32, 1, Overlay::WideInt),
                "pubkey" | "publicKey" => fixed(32, 1, Overlay::Key),
                _ => None,
            };
        }

        if let Some(array) = ty.get("array").and_then(Value::as_array) {
            let [element, count] = array.as_slice() else {
                return None;
            };
            let count = usize::try_from(count.as_u64()?).ok()?;
            let element = self.fixed_of(element, context, depth + 1)?;
            let size = element.size.checked_mul(count)?;
            if size == 0 {
                return None;
            }
            let align = element.align;
            return fixed(size, align, Overlay::Array(Box::new(element), count));
        }

        let (name, generic) = defined(ty)?;
        if generic {
            return None;
        }
        let def = self.def(name)?;
        let body = def.get("type")?;
        match body.get("kind").and_then(Value::as_str)? {
            "struct" => {
                let layout = self.layout(def, context, depth + 1)?;
                if layout.size == 0 {
                    return None;
                }
                // The struct in `types` is laid out the way the program
                // keeps the type on its own. Inside a parent that follows
                // the other rules its bytes are still of one size, with no
                // type of ours over them.
                let overlay =
                    if Self::own_context(def) == Some(context) && self.has_type(def, depth + 1) {
                        Overlay::Struct(name.to_string())
                    } else {
                        Overlay::Raw
                    };
                fixed(layout.size, layout.align, overlay)
            }
            "enum" => {
                let variants = body.get("variants").and_then(Value::as_array)?;
                let plain = variants.iter().all(|variant| fields_of(variant).is_empty());
                if !plain || variants.is_empty() || variants.len() > 256 {
                    return None;
                }
                // A `repr(C)` enum in memory is as wide as a C `int`.
                let c_enum = context == Context::Memory
                    && def.pointer("/repr/kind").and_then(Value::as_str) == Some("c");
                if c_enum {
                    fixed(4, 4, Overlay::Raw)
                } else {
                    fixed(1, 1, Overlay::Enum(variants.len()))
                }
            }
            "type" => self.fixed_of(body.get("alias")?, context, depth + 1),
            _ => None,
        }
    }

    /// Whether a value of `ty` always takes at least one byte in Borsh.
    fn type_advances(&self, ty: &Value, depth: usize) -> bool {
        if depth > MAX_DEPTH {
            return false;
        }
        if self.fixed_of(ty, Context::Borsh, depth).is_some() {
            return true;
        }
        if matches!(ty.as_str(), Some("string" | "bytes"))
            || ty.get("vec").is_some()
            || ty.get("option").is_some()
        {
            return true;
        }
        if let Some([element, count]) = ty.get("array").and_then(Value::as_array).map(Vec::as_slice)
        {
            return count.as_u64().is_some_and(|count| count != 0)
                && self.type_advances(element, depth + 1);
        }
        match defined(ty) {
            Some((name, false)) => self.advances.get(name) == Some(&true),
            _ => false,
        }
    }

    /// How to move past a value of `ty` in Borsh, when its end can be
    /// found.
    fn skip_of(&self, ty: &Value, depth: usize) -> Option<Skip> {
        if depth > MAX_DEPTH {
            return None;
        }
        if let Some(fixed) = self.fixed_of(ty, Context::Borsh, depth) {
            return Some(Skip::Bytes(fixed.size));
        }
        if matches!(ty.as_str(), Some("string" | "bytes")) {
            return Some(Skip::Counted(1));
        }
        if let Some(element) = ty.get("vec") {
            if let Some(fixed) = self.fixed_of(element, Context::Borsh, depth + 1) {
                return Some(Skip::Counted(fixed.size));
            }
            // An element that can take no bytes would let a count alone
            // decide how long the walk runs.
            if !self.type_advances(element, depth + 1) {
                return None;
            }
            return Some(Skip::Each(Box::new(self.skip_of(element, depth + 1)?)));
        }
        if let Some(inner) = ty.get("option") {
            return Some(Skip::Maybe(Box::new(self.skip_of(inner, depth + 1)?)));
        }
        if let Some([element, count]) = ty.get("array").and_then(Value::as_array).map(Vec::as_slice)
        {
            let count = usize::try_from(count.as_u64()?).ok()?;
            return Some(Skip::Times(
                count,
                Box::new(self.skip_of(element, depth + 1)?),
            ));
        }
        let (name, generic) = defined(ty)?;
        if generic {
            return None;
        }
        let def = self.def(name)?;
        match def["type"].get("kind").and_then(Value::as_str)? {
            "struct" | "enum" => {
                if self.skippable.get(name) != Some(&true) {
                    return None;
                }
                if self.advances.get(name) == Some(&true) {
                    Some(Skip::Call(name.to_string()))
                } else {
                    // A struct that takes no bytes has nothing to move
                    // past. One that takes none and holds itself would
                    // never end, and is not skipped.
                    self.takes_nothing(ty, depth).then_some(Skip::Bytes(0))
                }
            }
            "type" => self.skip_of(def["type"].get("alias")?, depth + 1),
            _ => None,
        }
    }

    /// Whether a value of `ty` takes no bytes at all: a struct with no
    /// fields, or one that holds only such structs.
    fn takes_nothing(&self, ty: &Value, depth: usize) -> bool {
        if depth > MAX_DEPTH {
            return false;
        }
        if let Some([element, count]) = ty.get("array").and_then(Value::as_array).map(Vec::as_slice)
        {
            return count.as_u64() == Some(0) || self.takes_nothing(element, depth + 1);
        }
        let Some((name, false)) = defined(ty) else {
            return false;
        };
        self.def(name).is_some_and(|def| {
            let body = &def["type"];
            match body.get("kind").and_then(Value::as_str) {
                Some("struct") => fields_of(body)
                    .iter()
                    .all(|(_, ty, _)| self.takes_nothing(ty, depth + 1)),
                Some("type") => self.takes_nothing(&body["alias"], depth + 1),
                _ => false,
            }
        })
    }

    /// The Rust type laid over a value of fixed size.
    fn overlay_type(fixed: &Fixed) -> TokenStream {
        match &fixed.overlay {
            Overlay::U8 | Overlay::Enum(_) => quote!(u8),
            Overlay::I8 => quote!(i8),
            Overlay::Int { wire, .. } => {
                let wire = format_ident!("{}", wire);
                quote!(::hopper::hopper_core::abi::#wire)
            }
            Overlay::Bool => quote!(::hopper::hopper_core::abi::WireBool),
            Overlay::Key => quote!(::hopper::__runtime::Address),
            Overlay::Raw | Overlay::Float(_) | Overlay::WideInt => {
                let size = fixed.size;
                quote!([u8; #size])
            }
            Overlay::Array(element, count) => {
                let element = Self::overlay_type(element);
                quote!([#element; #count])
            }
            Overlay::Struct(name) => {
                let name = ident(name).expect("checked by has_type");
                quote!(super::types::#name)
            }
        }
    }

    /// The fields of a generated struct for `layout`, gaps as padding.
    fn struct_fields(layout: &Layout, start: usize) -> Vec<TokenStream> {
        let mut fields = Vec::new();
        let mut end = start;
        let mut pads = 0usize;
        let mut pad = |fields: &mut Vec<TokenStream>, gap: usize| {
            if gap != 0 {
                let name = format_ident!("_pad{}", pads);
                pads += 1;
                fields.push(quote! { #name: [u8; #gap] });
            }
        };
        for slot in &layout.slots {
            pad(&mut fields, start + slot.offset - end);
            let ty = Self::overlay_type(&slot.fixed);
            let docs = &slot.docs;
            match slot.name.as_deref().and_then(ident) {
                Some(name) => fields.push(quote! { #( #[doc = #docs] )* pub #name: #ty }),
                None => fields.push(quote! { #( #[doc = #docs] )* pub #ty }),
            }
            end = start + slot.offset + slot.fixed.size;
        }
        pad(&mut fields, start + layout.size - end);
        fields
    }

    /// One struct for each definition in `types` that is a struct of fixed
    /// size.
    fn type_items(&self) -> Vec<TokenStream> {
        let mut items = Vec::new();
        for def in self.types {
            if !self.has_type(def, 0) {
                continue;
            }
            let context = Self::own_context(def).expect("checked by has_type");
            let layout = self.layout(def, context, 0).expect("checked by has_type");
            let name = def["name"]
                .as_str()
                .and_then(ident)
                .expect("checked by has_type");
            let fields = Self::struct_fields(&layout, 0);
            let docs = doc_lines(def);
            let size = layout.size;
            let summary = format!(
                " `{}` as the IDL declares it: {size} bytes, read where they lie.",
                def["name"].as_str().unwrap_or_default()
            );
            let named = layout.slots.iter().all(|slot| slot.name.is_some());
            let body = if named {
                quote! { { #( #fields ),* } }
            } else {
                quote! { ( #( #fields ),* ); }
            };
            items.push(quote! {
                #( #[doc = #docs] )*
                #[doc = ""]
                #[doc = #summary]
                #[::hopper::pod]
                #[derive(Clone, Copy)]
                #[repr(C)]
                pub struct #name #body
            });
        }
        items
    }

    /// The tokens that move `reader` past `skip`.
    fn skip_tokens(&self, skip: &Skip) -> TokenStream {
        match skip {
            Skip::Bytes(0) => TokenStream::new(),
            Skip::Bytes(size) => quote! { reader.skip(#size)?; },
            Skip::Counted(width) => quote! { reader.skip_counted(#width)?; },
            Skip::Each(element) => {
                let element = self.skip_tokens(element);
                quote! { for _ in 0..reader.count()? { #element } }
            }
            Skip::Maybe(inner) => {
                let inner = self.skip_tokens(inner);
                quote! { if reader.option()? { #inner } }
            }
            Skip::Times(count, element) => {
                let element = self.skip_tokens(element);
                quote! { for _ in 0..#count { #element } }
            }
            Skip::Call(name) => {
                let function = &self.skip_names[name];
                quote! { #function(reader)?; }
            }
        }
    }

    /// The tokens for a run of skips, neighbours of fixed size as one.
    fn skips_tokens(&self, skips: &[Skip]) -> TokenStream {
        let mut merged: Vec<Skip> = Vec::new();
        for skip in skips {
            match (merged.last_mut(), skip) {
                (Some(Skip::Bytes(total)), Skip::Bytes(more)) => *total += more,
                _ => merged.push(skip.clone()),
            }
        }
        let tokens = merged.iter().map(|skip| self.skip_tokens(skip));
        quote! { #( #tokens )* }
    }

    /// The functions that skip the structs and enums of varying length.
    fn skip_fns(&self) -> Vec<TokenStream> {
        let mut functions = Vec::new();
        for (name, function) in &self.skip_names {
            let def = self.def(name).expect("named from the definitions");
            let body = &def["type"];
            let skips_of = |holder: &Value| -> TokenStream {
                let skips: Vec<Skip> = fields_of(holder)
                    .iter()
                    .map(|(_, ty, _)| self.skip_of(ty, 0).expect("the type is skippable"))
                    .collect();
                self.skips_tokens(&skips)
            };
            let walk = if body.get("kind").and_then(Value::as_str) == Some("enum") {
                let arms = body
                    .get("variants")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .map(|(index, variant)| {
                        let index = index as u8;
                        let fields = skips_of(variant);
                        quote! { #index => { #fields } }
                    });
                quote! {
                    match reader.u8()? {
                        #( #arms )*
                        _ => return Err(::hopper::__runtime::ProgramError::InvalidAccountData),
                    }
                }
            } else {
                skips_of(body)
            };
            let summary = format!(" Move past one `{name}`.");
            functions.push(quote! {
                #[doc = #summary]
                #[allow(dead_code)]
                fn #function(
                    reader: &mut ::hopper::__runtime::BorshReader<'_>,
                ) -> Result<(), ::hopper::__runtime::ProgramError> {
                    #walk
                    Ok(())
                }
            });
        }
        functions
    }

    /// How a value of `ty` that is not taken apart is read, when its end
    /// can be found.
    fn read_of(&self, ty: &Value, depth: usize) -> Option<Read> {
        if let Some(fixed) = self.fixed_of(ty, Context::Borsh, depth) {
            return Some(Read::Fixed(fixed));
        }
        match ty.as_str() {
            Some("string") => return Some(Read::Text),
            Some("bytes") => return Some(Read::Bytes),
            _ => {}
        }
        if let Some(element) = ty.get("vec") {
            if let Some(fixed) = self.fixed_of(element, Context::Borsh, depth + 1) {
                return Some(if fixed.overlay == Overlay::U8 {
                    Read::Bytes
                } else {
                    Read::List(fixed)
                });
            }
        }
        if let Some(inner) = ty.get("option") {
            if depth < MAX_DEPTH {
                return Some(Read::Option(Box::new(self.read_of(inner, depth + 1)?)));
            }
        }
        if let Some((name, false)) = defined(ty) {
            let alias = self
                .def(name)
                .map(|def| &def["type"])
                .filter(|body| body.get("kind").and_then(Value::as_str) == Some("type"))
                .and_then(|body| body.get("alias"));
            if let (Some(alias), true) = (alias, depth < MAX_DEPTH) {
                return self.read_of(alias, depth + 1);
            }
        }
        self.skip_of(ty, depth).map(Read::Encoded)
    }

    /// The methods for a field `name` of type `ty` past the fixed part. A
    /// struct of varying length is a method for each of its fields when
    /// `flatten` is set. Returns whether the walk can go on past it.
    #[allow(clippy::too_many_arguments)]
    fn leaves(
        &self,
        name: &str,
        ty: &Value,
        field: &Value,
        flatten: bool,
        before: &mut Vec<Skip>,
        out: &mut Vec<Leaf>,
        depth: usize,
    ) -> bool {
        let apart = match defined(ty) {
            Some((defined_name, false)) if flatten && depth < MAX_DEPTH => self
                .def(defined_name)
                .filter(|def| {
                    def["type"].get("kind").and_then(Value::as_str) == Some("struct")
                        && self.fixed_of(ty, Context::Borsh, depth).is_none()
                })
                .map(|def| fields_of(&def["type"])),
            _ => None,
        };
        if let Some(fields) = apart {
            for (index, (sub, sub_ty, sub_field)) in fields.into_iter().enumerate() {
                let suffix = match sub {
                    Some(sub) => camel_to_snake(sub),
                    None => index.to_string(),
                };
                let more = self.leaves(
                    &format!("{name}_{suffix}"),
                    sub_ty,
                    sub_field,
                    flatten,
                    before,
                    out,
                    depth + 1,
                );
                if !more {
                    return false;
                }
            }
            return true;
        }
        let (Some(read), Some(skip)) = (self.read_of(ty, depth), self.skip_of(ty, depth)) else {
            return false;
        };
        out.push(Leaf {
            name: name.to_string(),
            before: before.clone(),
            read,
            docs: doc_lines(field),
            idl_type: spelled(ty),
        });
        before.push(skip);
        true
    }

    /// The type a read of `read` produces, and the expression that reads
    /// it from `reader`. `life` is the lifetime a borrowed value is given:
    /// none in a method's return type, where it is the borrow of `self`.
    fn read_tokens(&self, read: &Read, life: Option<&syn::Lifetime>) -> (TokenStream, TokenStream) {
        let amp = match life {
            Some(life) => quote!(&#life),
            None => quote!(&),
        };
        match read {
            Read::Fixed(fixed) => match &fixed.overlay {
                Overlay::U8 | Overlay::Enum(_) => (quote!(u8), quote!(reader.u8()?)),
                Overlay::I8 => (quote!(i8), quote!(reader.i8()?)),
                Overlay::Int { native, .. } => {
                    let native = format_ident!("{}", native);
                    (quote!(#native), quote!(reader.#native()?))
                }
                Overlay::Bool => (quote!(bool), quote!(reader.bool()?)),
                _ => {
                    let ty = Self::overlay_type(fixed);
                    (quote!(#amp #ty), quote!(reader.pod::<#ty>()?))
                }
            },
            Read::Text => (quote!(#amp str), quote!(reader.str()?)),
            Read::Bytes => (quote!(#amp [u8]), quote!(reader.byte_vec()?)),
            Read::List(element) => {
                let ty = Self::overlay_type(element);
                (quote!(#amp [#ty]), quote!(reader.pods::<#ty>()?))
            }
            Read::Option(inner) => {
                let (ty, value) = self.read_tokens(inner, life);
                (
                    quote!(Option<#ty>),
                    quote!(if reader.option()? { Some(#value) } else { None }),
                )
            }
            Read::Encoded(skip) => {
                let skip = self.skip_tokens(skip);
                let encoded = match life {
                    Some(life) => quote!(::hopper::cpi::Encoded<#life>),
                    None => quote!(::hopper::cpi::Encoded<'_>),
                };
                (
                    encoded,
                    quote!({
                        let from = reader.remaining();
                        #skip
                        ::hopper::cpi::Encoded(&from[..from.len() - reader.remaining().len()])
                    }),
                )
            }
        }
    }

    /// The type for the account `name`, or `None` when the IDL has no
    /// definition for it.
    fn account_item(
        &self,
        name: &str,
        account: &Value,
        span: &LitStr,
        has_program_id: bool,
        writers: &mut Vec<TokenStream>,
    ) -> syn::Result<Option<TokenStream>> {
        let refuse = |message: String| syn::Error::new_spanned(span, message);
        // Since Anchor 0.30 the account names a type in `types`. Before
        // that it carried the definition itself.
        let Some(def) = account
            .get("type")
            .is_some()
            .then_some(account)
            .or_else(|| self.def(name))
        else {
            return Ok(None);
        };
        let Some(type_name) = ident(name) else {
            return Ok(None);
        };
        let fixed_name = format_ident!("{}Fixed", type_name);

        let discriminator: Vec<u8> = match account.get("discriminator") {
            Some(bytes) => serde_json::from_value(bytes.clone()).map_err(|_| {
                refuse(format!(
                    "Anchor IDL: the `discriminator` of the account `{name}` is not a list of bytes"
                ))
            })?,
            None => {
                let mut hash = Sha256::new();
                hash.update(b"account:");
                hash.update(name.as_bytes());
                hash.finalize()[..8].to_vec()
            }
        };
        let tag_len = discriminator.len();

        // The fixed part: every field of a zero-copy account, and the
        // fields of a Borsh account before the first of varying length.
        let body = &def["type"];
        let is_struct = body.get("kind").and_then(Value::as_str) == Some("struct");
        let context = Self::own_context(def);
        let fields = if is_struct {
            fields_of(body)
        } else {
            Vec::new()
        };
        let mut head = Layout {
            size: 0,
            align: 1,
            slots: Vec::new(),
        };
        let mut leaves: Vec<Leaf> = Vec::new();
        let mut whole = true;
        match context {
            Some(Context::Memory) => match self.layout(def, Context::Memory, 0) {
                Some(layout) => {
                    head = layout;
                    for (index, slot) in head.slots.iter_mut().enumerate() {
                        slot.name.get_or_insert_with(|| own_field_name(None, index));
                    }
                }
                None => whole = false,
            },
            Some(Context::Borsh) => {
                let mut tail_from = fields.len();
                for (index, (field, ty, entry)) in fields.iter().enumerate() {
                    let Some(fixed) = self.fixed_of(ty, Context::Borsh, 0) else {
                        tail_from = index;
                        break;
                    };
                    head.slots.push(Slot {
                        name: Some(own_field_name(*field, index)),
                        offset: head.size,
                        fixed,
                        docs: doc_lines(entry),
                    });
                    head.size += head.slots.last().map_or(0, |slot| slot.fixed.size);
                }
                let walk = |flatten: bool| {
                    let mut before = Vec::new();
                    let mut out = Vec::new();
                    let mut reached = true;
                    for (index, (field, ty, entry)) in fields.iter().enumerate().skip(tail_from) {
                        let field = own_field_name(*field, index);
                        if !self.leaves(&field, ty, entry, flatten, &mut before, &mut out, 0) {
                            reached = false;
                            break;
                        }
                    }
                    (out, reached)
                };
                let repeats = |leaves: &[Leaf]| {
                    let mut names: Vec<&str> =
                        leaves.iter().map(|leaf| leaf.name.as_str()).collect();
                    names.sort_unstable();
                    names
                        .windows(2)
                        .find(|pair| pair[0] == pair[1])
                        .map(|pair| pair[0].to_string())
                };
                // Two fields can flatten to one name. Then no struct is
                // taken apart, and each is its own field's bytes.
                let (mut found, mut reached) = walk(true);
                if repeats(&found).is_some() {
                    (found, reached) = walk(false);
                }
                if let Some(repeated) = repeats(&found) {
                    return Err(refuse(format!(
                        "Anchor IDL: the account `{name}` has two fields named `{repeated}`"
                    )));
                }
                leaves = found;
                // An account that is not a struct has no fields to name.
                whole = reached && is_struct;
            }
            None => whole = false,
        }
        let mut fixed_names = BTreeSet::new();
        for slot in &head.slots {
            let field = slot.name.as_deref().unwrap_or_default();
            if !fixed_names.insert(field) {
                return Err(refuse(format!(
                    "Anchor IDL: the account `{name}` has two fields named `{field}`"
                )));
            }
        }
        let names = head
            .slots
            .iter()
            .filter_map(|slot| slot.name.as_deref())
            .chain(leaves.iter().map(|leaf| leaf.name.as_str()));
        for field in names {
            if ident(field).is_none() {
                return Err(refuse(format!(
                    "Anchor IDL: the account `{name}` has a field named `{field}`, which is not \
                     a name a Rust field can have"
                )));
            }
        }

        let head_len = tag_len + head.size;
        let generic = def["generics"]
            .as_array()
            .is_some_and(|args| !args.is_empty());
        if whole && is_struct && !generic && head.slots.len() == fields.len() {
            if let Some(context) = context {
                writers.extend(self.fixed_writer(
                    &type_name,
                    &head,
                    context,
                    &discriminator,
                    writes::Target::Account,
                ));
            }
        }
        let mut head_fields = Vec::new();
        if tag_len != 0 {
            head_fields.push(quote! { _discriminator: [u8; #tag_len] });
        }
        head_fields.extend(Self::struct_fields(&head, tag_len));
        if head
            .slots
            .iter()
            .any(|slot| slot.name.as_deref() == Some("_discriminator"))
        {
            return Err(refuse(format!(
                "Anchor IDL: the account `{name}` has a field named `_discriminator`, which the \
                 generated struct uses for the account's own"
            )));
        }

        let docs = doc_lines(def);
        let kept = match context {
            Some(Context::Memory) => "a zero-copy account, read as the program keeps it in memory",
            _ => "written with Borsh",
        };
        let summary = format!(
            " The account `{name}`, laid over its data: {kept}. The first {head_len} bytes are \
             the discriminator and the fields at a fixed place."
        );
        let partial = (!whole).then_some(
            " The IDL declares a field this cannot find the end of, so the fields from it on \
             have no method. `as_bytes` has all of the data.",
        );
        let partial = partial.iter();
        let fixed_summary = format!(
            " The part of a `{name}` account at a fixed place: {head_len} bytes, the \
             discriminator first."
        );

        // An account whose data starts with nothing fixed has no struct
        // to dereference to.
        let (head_item, head_type, deref) = if head_len == 0 {
            (TokenStream::new(), quote!(()), TokenStream::new())
        } else {
            (
                quote! {
                    #[doc = #fixed_summary]
                    #[::hopper::pod]
                    #[derive(Clone, Copy)]
                    #[repr(C)]
                    pub struct #fixed_name { #( #head_fields ),* }
                },
                quote!(#fixed_name),
                quote! {
                    impl ::core::ops::Deref for #type_name {
                        type Target = #fixed_name;

                        #[inline(always)]
                        fn deref(&self) -> &#fixed_name {
                            &self.fixed
                        }
                    }
                },
            )
        };

        let methods = leaves.iter().map(|leaf| {
            // A field cannot share a name with what every account type has.
            let method = match leaf.name.as_str() {
                "from_bytes" | "as_bytes" | "rest" => format!("{}_", leaf.name),
                other => other.to_string(),
            };
            let method = ident(&method).expect("field names were checked above");
            let before = self.skips_tokens(&leaf.before);
            let (ty, value) = self.read_tokens(&leaf.read, None);
            let docs = &leaf.docs;
            let summary = format!(
                " `{}`, which the IDL declares as `{}`. Read by walking to it from the end of \
                 the fixed part.",
                leaf.name, leaf.idl_type
            );
            quote! {
                #( #[doc = #docs] )*
                #[doc = ""]
                #[doc = #summary]
                #[inline]
                pub fn #method(&self) -> Result<#ty, ::hopper::__runtime::ProgramError> {
                    let reader = &mut ::hopper::__runtime::BorshReader::new(&self.rest);
                    #before
                    let value = #value;
                    Ok(value)
                }
            }
        });

        // Every field past the fixed part from one walk, for a caller that
        // wants most of them: a method of its own starts over each time.
        let rest_name = format_ident!("{}Rest", type_name);
        let life = syn::Lifetime::new("'a", proc_macro2::Span::call_site());
        let rest_fields: Vec<(Ident, TokenStream, TokenStream, &Leaf)> = leaves
            .iter()
            .map(|leaf| {
                let field = ident(&leaf.name).expect("field names were checked above");
                let (ty, value) = self.read_tokens(&leaf.read, Some(&life));
                (field, ty, value, leaf)
            })
            .collect();
        let (rest_item, rest_method) = if rest_fields.is_empty() {
            (TokenStream::new(), TokenStream::new())
        } else {
            let declared = rest_fields.iter().map(|(field, ty, _, leaf)| {
                let docs = &leaf.docs;
                let summary = format!(
                    " `{}`, which the IDL declares as `{}`.",
                    leaf.name, leaf.idl_type
                );
                quote! {
                    #( #[doc = #docs] )*
                    #[doc = ""]
                    #[doc = #summary]
                    pub #field: #ty
                }
            });
            let reads = rest_fields
                .iter()
                .map(|(field, _, value, _)| quote! { let #field = #value; });
            let names = rest_fields.iter().map(|(field, _, _, _)| field);
            let rest_summary = format!(
                " The fields of a `{name}` account past the fixed part, read in one walk. Each \
                 borrows the account's data."
            );
            (
                quote! {
                    #[doc = #rest_summary]
                    #[derive(Clone, Copy)]
                    pub struct #rest_name<#life> {
                        #( #declared ),*
                    }
                },
                quote! {
                    /// Every field past the fixed part, from one walk over
                    /// them. A string is checked as it is passed. For one
                    /// field or two, the field's own method reads less.
                    #[inline]
                    pub fn rest(&self) -> Result<#rest_name<'_>, ::hopper::__runtime::ProgramError> {
                        let reader = &mut ::hopper::__runtime::BorshReader::new(&self.rest);
                        #( #reads )*
                        Ok(#rest_name { #( #names ),* })
                    }
                },
            )
        };

        // Binding the account checks who owns it, so the type is an
        // account type only when the program's address is known.
        let binding = if has_program_id {
            quote! {
                impl ::hopper::__runtime::ExternalZeroCopy for #type_name {
                    type View<'a> = ::hopper::__runtime::Ref<'a, #type_name>;

                    const OWNER: Option<::hopper::__runtime::Address> = Some(super::ID);
                    const DISCRIMINATOR: Option<&'static [u8]> = Some(&#type_name::DISCRIMINATOR);
                    const MIN_LEN: usize = #head_len;

                    #[inline]
                    fn validate(
                        account: &::hopper::__runtime::AccountView<'_>,
                    ) -> ::hopper::__runtime::ProgramResult {
                        Self::load_view(account).map(drop)
                    }

                    // One borrow: the owner, then the length and the
                    // discriminator on the bytes the view keeps.
                    #[inline]
                    fn load_view<'a>(
                        account: &'a ::hopper::__runtime::AccountView<'a>,
                    ) -> Result<Self::View<'a>, ::hopper::__runtime::ProgramError> {
                        account.check_owned_by(&super::ID)?;
                        Self::view(account.try_borrow()?)
                    }

                    #[inline]
                    fn view<'a>(
                        data: ::hopper::__runtime::Ref<'a, [u8]>,
                    ) -> Result<Self::View<'a>, ::hopper::__runtime::ProgramError> {
                        <Self as ::hopper::__runtime::ExternalOverlay>::from_ref(data)
                    }
                }
            }
        } else {
            TokenStream::new()
        };

        Ok(Some(quote! {
            #head_item

            #( #[doc = #docs] )*
            #[doc = ""]
            #[doc = #summary]
            #( #[doc = #partial] )*
            #[repr(C)]
            pub struct #type_name {
                fixed: #head_type,
                rest: [u8],
            }

            // SAFETY: the struct above is `repr(C)`, a head of the named
            // `Pod` type and then a byte slice, and `cast` is the plain
            // pointer cast. That is the whole of the trait's contract.
            unsafe impl ::hopper::__runtime::ExternalOverlay for #type_name {
                type Head = #head_type;
                const DISCRIMINATOR: &'static [u8] = &[#( #discriminator ),*];

                #[inline(always)]
                fn cast(bytes: *const [u8]) -> *const Self {
                    bytes as *const Self
                }
            }

            #deref

            impl #type_name {
                /// The bytes every account of this type starts with.
                pub const DISCRIMINATOR: [u8; #tag_len] = [#( #discriminator ),*];

                /// The length of the fixed part, which is the least data
                /// an account of this type has.
                pub const FIXED_LEN: usize = #head_len;

                /// Lay the type over `data`, after checking its length and
                /// its discriminator. Who owns the account is not in its
                /// data: on chain, bind it as an `ExternalAccount`.
                #[inline]
                pub fn from_bytes(data: &[u8]) -> Result<&Self, ::hopper::__runtime::ProgramError> {
                    <Self as ::hopper::__runtime::ExternalOverlay>::from_bytes(data)
                }

                /// All of the account's data, discriminator included.
                #[inline(always)]
                pub fn as_bytes(&self) -> &[u8] {
                    <Self as ::hopper::__runtime::ExternalOverlay>::as_bytes(self)
                }

                #rest_method

                #( #methods )*
            }

            #rest_item

            #binding
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn span() -> LitStr {
        LitStr::new("idl.json", proc_macro2::Span::call_site())
    }

    /// A struct definition with `extra` keys beside its name and its type.
    fn def(name: &str, fields: Value, extra: Value) -> Value {
        let mut def = json!({ "name": name, "type": { "kind": "struct", "fields": fields } });
        for (key, value) in extra.as_object().into_iter().flatten() {
            def[key] = value.clone();
        }
        def
    }

    fn mixed(extra: Value) -> Value {
        def(
            "Mixed",
            json!([
                { "name": "kind", "type": "u8" },
                { "name": "level", "type": "u64" },
                { "name": "armed", "type": "bool" },
                { "name": "peak", "type": "u128" },
                { "name": "ticks", "type": "u16" }
            ]),
            extra,
        )
    }

    /// Where the fields of `def` lie, and its size.
    fn placed(def: &Value, context: Context) -> Option<(Vec<usize>, usize)> {
        let types = [def.clone()];
        let reader = Reader::new(&types);
        reader.layout(def, context, 0).map(|layout| {
            (
                layout.slots.iter().map(|slot| slot.offset).collect(),
                layout.size,
            )
        })
    }

    /// The generated code for an IDL with these accounts and types, as text.
    fn generated(accounts: Value, types: Value) -> syn::Result<String> {
        let idl = json!({ "accounts": accounts, "types": types });
        generate(&idl, &span(), true).map(|tokens| tokens.to_string())
    }

    fn refused(accounts: Value, types: Value) -> String {
        generated(accounts, types).unwrap_err().to_string()
    }

    #[test]
    fn writers_require_the_entire_layout_and_unambiguous_initialization() {
        let account = |fields: Value, tag: Value| {
            json!([{
                "name": "Example", "discriminator": tag,
                "type": {"kind": "struct", "fields": fields}
            }])
        };
        for tail in [json!("string"), json!({"defined": "Unknown"})] {
            let code = generated(account(json!(["u32", tail]), json!([1])), json!([])).unwrap();
            assert!(!code.contains("mod writes"));
        }
        for tag in [json!([]), json!([0]), json!([0, 0])] {
            let code = generated(account(json!(["u64"]), tag.clone()), json!([])).unwrap();
            assert!(code.contains("mod writes"));
            assert!(!code.contains("fn initialize"));
            assert_eq!(
                code.contains("fn update"),
                !tag.as_array().unwrap().is_empty()
            );
        }
    }

    #[test]
    fn borsh_puts_fields_end_to_end_whatever_the_repr() {
        let end_to_end = Some((vec![0, 1, 9, 10, 26], 28));
        for extra in [
            json!({}),
            json!({ "repr": { "kind": "c" } }),
            json!({ "serialization": "bytemuck", "repr": { "kind": "c" } }),
        ] {
            assert_eq!(placed(&mixed(extra), Context::Borsh), end_to_end);
        }
    }

    #[test]
    fn a_struct_in_memory_is_placed_by_its_repr() {
        let c = Some((vec![0, 8, 16, 24, 40], 48));
        let packed = Some((vec![0, 1, 9, 10, 26], 28));
        // Anchor's `zero_copy` is `repr(C)` and `zero_copy(unsafe)` is
        // packed, when the struct names no repr of its own.
        assert_eq!(
            placed(
                &mixed(json!({ "serialization": "bytemuck" })),
                Context::Memory
            ),
            c
        );
        assert_eq!(
            placed(
                &mixed(json!({ "serialization": "bytemuckunsafe" })),
                Context::Memory
            ),
            packed
        );
        // A repr it does name decides.
        assert_eq!(
            placed(
                &mixed(json!({ "serialization": "bytemuckunsafe", "repr": { "kind": "c" } })),
                Context::Memory
            ),
            c
        );
        for repr in [
            json!({ "kind": "rust", "packed": true }),
            json!({ "kind": "c", "packed": true }),
        ] {
            assert_eq!(
                placed(
                    &mixed(json!({ "serialization": "bytemuck", "repr": repr })),
                    Context::Memory
                ),
                packed
            );
        }
        // `repr(Rust)` without `packed` is the compiler's to arrange.
        assert_eq!(
            placed(
                &mixed(json!({ "serialization": "bytemuck", "repr": { "kind": "rust" } })),
                Context::Memory
            ),
            None
        );
        // A plain Borsh struct has no memory layout the IDL vouches for.
        assert_eq!(placed(&mixed(json!({})), Context::Memory), None);
    }

    #[test]
    fn an_alignment_the_repr_asks_for_widens_the_struct() {
        let wide = def(
            "Wide",
            json!([{ "name": "flag", "type": "u8" }]),
            json!({ "serialization": "bytemuck", "repr": { "kind": "c", "align": 16 } }),
        );
        assert_eq!(placed(&wide, Context::Memory), Some((vec![0], 16)));
        assert_eq!(placed(&wide, Context::Borsh), Some((vec![0], 1)));
    }

    #[test]
    fn a_nested_struct_and_an_array_keep_their_own_alignment() {
        let types = json!([
            def(
                "Mark",
                json!([{ "name": "at", "type": "u32" }, { "name": "low", "type": "bool" }]),
                json!({ "serialization": "bytemuck", "repr": { "kind": "c" } })
            ),
            def(
                "Holder",
                json!([
                    { "name": "tag", "type": "u8" },
                    { "name": "marks", "type": { "array": [{ "defined": { "name": "Mark" } }, 2] } },
                    { "name": "wide", "type": "u128" }
                ]),
                json!({ "serialization": "bytemuck", "repr": { "kind": "c" } })
            )
        ]);
        let reader = Reader::new(types.as_array().unwrap());
        // `Mark` is eight bytes with three of padding, aligned to four.
        let mark = reader
            .fixed_of(
                &json!({ "defined": { "name": "Mark" } }),
                Context::Memory,
                0,
            )
            .unwrap();
        assert_eq!((mark.size, mark.align), (8, 4));
        assert_eq!(mark.overlay, Overlay::Struct("Mark".into()));
        let holder = reader.layout(&types[1], Context::Memory, 0).unwrap();
        let offsets: Vec<usize> = holder.slots.iter().map(|slot| slot.offset).collect();
        assert_eq!(offsets, [0, 4, 24]);
        assert_eq!((holder.size, holder.align), (40, 8));
        // In Borsh the same `Mark` is five bytes. The generated struct is
        // the eight-byte one, so there it is plain bytes.
        let borsh = reader
            .fixed_of(&json!({ "defined": { "name": "Mark" } }), Context::Borsh, 0)
            .unwrap();
        assert_eq!(
            (borsh.size, borsh.align, borsh.overlay),
            (5, 1, Overlay::Raw)
        );
    }

    #[test]
    fn only_a_value_of_one_size_is_at_a_fixed_place() {
        let types = json!([
            { "name": "Side", "type": { "kind": "enum", "variants": [{ "name": "Buy" }, { "name": "Sell" }] } },
            { "name": "CSide", "repr": { "kind": "c" },
              "type": { "kind": "enum", "variants": [{ "name": "Buy" }, { "name": "Sell" }] } },
            { "name": "Shape", "type": { "kind": "enum", "variants": [
                { "name": "Dot" }, { "name": "Box", "fields": ["u32", "u32"] }] } },
            { "name": "Never", "type": { "kind": "enum", "variants": [] } },
            { "name": "Price", "type": { "kind": "type", "alias": "u64" } },
            { "name": "Slot", "generics": [{ "kind": "type", "name": "T" }],
              "type": { "kind": "struct", "fields": [{ "name": "value", "type": { "generic": "T" } }] } },
            { "name": "Nothing", "type": { "kind": "struct", "fields": [] } }
        ]);
        let reader = Reader::new(types.as_array().unwrap());
        let size =
            |ty: Value, context: Context| reader.fixed_of(&ty, context, 0).map(|fixed| fixed.size);
        let named = |name: &str| json!({ "defined": { "name": name } });

        for ty in [
            json!("string"),
            json!("bytes"),
            json!({ "vec": "u8" }),
            json!({ "option": "u8" }),
            json!({ "array": ["u8", 0] }),
            json!({ "array": ["string", 2] }),
            json!({ "generic": "T" }),
            json!({ "defined": { "name": "Slot", "generics": [{ "kind": "type", "type": "u8" }] } }),
            named("Shape"),
            named("Never"),
            named("Nothing"),
            named("Missing"),
            json!({ "hashMap": ["u8", "u8"] }),
        ] {
            assert_eq!(size(ty.clone(), Context::Borsh), None, "{ty}");
            assert_eq!(size(ty.clone(), Context::Memory), None, "{ty}");
        }

        assert_eq!(
            size(json!({ "array": ["u16", 3] }), Context::Borsh),
            Some(6)
        );
        assert_eq!(size(json!("pubkey"), Context::Borsh), Some(32));
        // The older spelling.
        assert_eq!(size(json!("publicKey"), Context::Borsh), Some(32));
        assert_eq!(size(named("Price"), Context::Borsh), Some(8));
        // An enum whose variants carry nothing is one byte in Borsh, and
        // as wide as a C `int` in memory when it is `repr(C)`.
        assert_eq!(size(named("Side"), Context::Borsh), Some(1));
        assert_eq!(size(named("Side"), Context::Memory), Some(1));
        assert_eq!(size(named("CSide"), Context::Borsh), Some(1));
        assert_eq!(size(named("CSide"), Context::Memory), Some(4));
        // Borsh says where the bytes of a `u256` are. No compiler does.
        assert_eq!(size(json!("u256"), Context::Borsh), Some(32));
        assert_eq!(size(json!("u256"), Context::Memory), None);
        // 128-bit integers align to eight on SBF.
        let wide = reader.fixed_of(&json!("u128"), Context::Memory, 0).unwrap();
        assert_eq!((wide.size, wide.align), (16, 8));
    }

    #[test]
    fn the_walk_past_a_value_follows_its_type() {
        let types = json!([
            def("Stop", json!([{ "name": "town", "type": "string" }, { "name": "km", "type": "u32" }]), json!({})),
            def("Seal", json!([{ "name": "id", "type": "u64" }, { "name": "intact", "type": "bool" }]), json!({})),
            { "name": "Class", "type": { "kind": "enum", "variants": [
                { "name": "Car" }, { "name": "Convoy", "fields": ["u16", "string"] }] } },
            { "name": "Note", "type": { "kind": "type", "alias": "string" } },
            def("Tree", json!([{ "name": "leaf", "type": "u8" },
                               { "name": "kids", "type": { "vec": { "defined": { "name": "Tree" } } } }]), json!({})),
            def("Nothing", json!([]), json!({})),
            def("Shell", json!([{ "name": "inner", "type": { "defined": { "name": "Nothing" } } }]), json!({})),
            def("Loop", json!([{ "name": "next", "type": { "defined": { "name": "Loop" } } }]), json!({})),
            { "name": "Slot", "generics": [{ "kind": "type", "name": "T" }],
              "type": { "kind": "struct", "fields": [{ "name": "value", "type": { "generic": "T" } }] } },
            def("Holder", json!([{ "name": "slot", "type": {
                "defined": { "name": "Slot", "generics": [{ "kind": "type", "type": "u8" }] } } }]), json!({}))
        ]);
        let reader = Reader::new(types.as_array().unwrap());
        let skip = |ty: Value| reader.skip_of(&ty, 0);
        let named = |name: &str| json!({ "defined": { "name": name } });
        let call = |name: &str| Some(Skip::Call(name.to_string()));

        assert_eq!(skip(json!("u64")), Some(Skip::Bytes(8)));
        assert_eq!(skip(named("Seal")), Some(Skip::Bytes(9)));
        assert_eq!(skip(json!("string")), Some(Skip::Counted(1)));
        assert_eq!(skip(json!("bytes")), Some(Skip::Counted(1)));
        assert_eq!(skip(json!({ "vec": "u32" })), Some(Skip::Counted(4)));
        assert_eq!(
            skip(json!({ "vec": named("Seal") })),
            Some(Skip::Counted(9))
        );
        assert_eq!(
            skip(json!({ "vec": "string" })),
            Some(Skip::Each(Box::new(Skip::Counted(1))))
        );
        assert_eq!(
            skip(json!({ "option": "string" })),
            Some(Skip::Maybe(Box::new(Skip::Counted(1))))
        );
        assert_eq!(
            skip(json!({ "array": ["string", 2] })),
            Some(Skip::Times(2, Box::new(Skip::Counted(1))))
        );
        assert_eq!(skip(named("Note")), Some(Skip::Counted(1)));
        assert_eq!(skip(named("Stop")), call("Stop"));
        assert_eq!(skip(named("Class")), call("Class"));
        // A type that holds itself behind a vector ends where its counts
        // say it does.
        assert_eq!(skip(named("Tree")), call("Tree"));
        // A struct with nothing in it is passed by doing nothing.
        assert_eq!(skip(named("Nothing")), Some(Skip::Bytes(0)));
        assert_eq!(skip(named("Shell")), Some(Skip::Bytes(0)));
        // A count alone would decide how long a walk over these runs.
        assert_eq!(skip(json!({ "vec": named("Nothing") })), None);
        // A struct that holds itself and nothing else never ends.
        assert_eq!(skip(named("Loop")), None);
        // A generic type, and what holds one.
        assert_eq!(skip(named("Holder")), None);
        assert_eq!(skip(json!({ "hashMap": ["u8", "u8"] })), None);

        // One function for each struct or enum of varying length that can
        // be walked, and none for the rest.
        let functions: Vec<String> = reader.skip_names.values().map(Ident::to_string).collect();
        assert_eq!(functions, ["__skip_class", "__skip_stop", "__skip_tree"]);
    }

    #[test]
    fn an_idl_with_no_accounts_and_no_types_generates_nothing() {
        assert!(generate(&json!({}), &span(), true).unwrap().is_empty());
        assert!(generated(json!([]), json!([])).unwrap().is_empty());
        // A type that is not a struct of fixed size has no struct.
        let text = generated(
            json!([]),
            json!([def(
                "Memo",
                json!([{ "name": "text", "type": "string" }]),
                json!({})
            )]),
        )
        .unwrap();
        assert!(text.is_empty(), "{text}");
        // An account the IDL names and never defines is passed over.
        assert!(generated(
            json!([{ "name": "Ghost", "discriminator": [1] }]),
            json!([])
        )
        .unwrap()
        .is_empty());
    }

    #[test]
    fn an_account_is_an_account_type_only_when_the_address_is_known() {
        let idl = json!({
            "accounts": [{ "name": "Pool", "discriminator": [1, 2, 3, 4, 5, 6, 7, 8] }],
            "types": [def("Pool", json!([{ "name": "reserve", "type": "u64" }]), json!({}))]
        });
        let with = generate(&idl, &span(), true).unwrap().to_string();
        let without = generate(&idl, &span(), false).unwrap().to_string();
        assert!(with.contains("ExternalZeroCopy for Pool"));
        assert!(!without.contains("ExternalZeroCopy for Pool"));
        for text in [&with, &without] {
            assert!(text.contains("pub struct PoolFixed"));
            assert!(text.contains("ExternalOverlay for Pool"));
            assert!(text.contains("pub const FIXED_LEN : usize = 16usize"));
        }
        // The account's type is also a struct of fixed size, so `types`
        // has it too.
        assert!(with.contains("pub mod types"));
    }

    #[test]
    fn a_struct_past_the_fixed_part_is_a_method_for_each_of_its_fields() {
        let stop = def(
            "Stop",
            json!([{ "name": "town", "type": "string" }, { "name": "km", "type": "u32" }]),
            json!({}),
        );
        let account = |fields: Value| {
            generated(
                json!([{ "name": "Trip", "discriminator": [9] }]),
                json!([def("Trip", fields, json!({})), stop.clone()]),
            )
            .unwrap()
        };
        let apart = account(json!([
            { "name": "tag", "type": "string" },
            { "name": "stop", "type": { "defined": { "name": "Stop" } } }
        ]));
        assert!(apart.contains("fn stop_town"));
        assert!(apart.contains("fn stop_km"));
        assert!(!apart.contains("fn stop ("));

        // A field of the account already has one of those names, so the
        // struct stays whole and is its bytes.
        let whole = account(json!([
            { "name": "tag", "type": "string" },
            { "name": "stop", "type": { "defined": { "name": "Stop" } } },
            { "name": "stopTown", "type": "u8" }
        ]));
        assert!(whole.contains("fn stop ("));
        assert!(whole.contains("fn stop_town"));
        assert!(!whole.contains("fn stop_km"));
    }

    #[test]
    fn a_field_named_like_a_method_of_every_account_gets_an_underscore() {
        let text = generated(
            json!([{ "name": "Odd", "discriminator": [9] }]),
            json!([def(
                "Odd",
                json!([
                    { "name": "label", "type": "string" },
                    { "name": "rest", "type": "u8" },
                    { "name": "asBytes", "type": "u8" },
                    { "name": "fromBytes", "type": "u8" },
                    { "name": "type", "type": "u8" }
                ]),
                json!({})
            )]),
        )
        .unwrap();
        for method in [
            "fn rest_ (",
            "fn as_bytes_ (",
            "fn from_bytes_ (",
            "fn type_ (",
        ] {
            assert!(text.contains(method), "{method}");
        }
    }

    #[test]
    fn the_fields_of_a_tuple_struct_are_numbered() {
        let text = generated(
            json!([{ "name": "Pair", "discriminator": [9] }]),
            json!([{ "name": "Pair", "type": { "kind": "struct", "fields": ["u64", "string", "u8"] } }]),
        )
        .unwrap();
        assert!(text.contains("pub _0 :"));
        assert!(text.contains("fn _1 ("));
        assert!(text.contains("fn _2 ("));

        let zero_copy = generated(
            json!([{ "name": "Pair", "discriminator": [9] }]),
            json!([{ "name": "Pair", "serialization": "bytemuck",
                     "type": { "kind": "struct", "fields": ["u8", "u64"] } }]),
        )
        .unwrap();
        assert!(zero_copy.contains("pub _0 : u8"));
        assert!(zero_copy.contains("pub _1 :"));
        // Seven bytes between them, as a C compiler leaves.
        assert!(zero_copy.contains("_pad0 : [u8 ; 7usize]"));
    }

    #[test]
    fn an_older_account_carries_its_own_fields_and_a_hashed_discriminator() {
        let text = generated(
            json!([{ "name": "Desk", "type": { "kind": "struct", "fields": [
                { "name": "openingFloat", "type": "u64" }, { "name": "memo", "type": "string" }] } }]),
            json!([]),
        )
        .unwrap();
        assert!(text.contains("pub opening_float :"));
        assert!(text.contains("fn memo"));
        // sha256("account:Desk"), the first eight bytes.
        assert!(text.contains("33u8 , 28u8 , 147u8 , 6u8 , 226u8 , 158u8 , 166u8 , 73u8"));
    }

    #[test]
    fn an_account_that_cannot_be_generated_is_refused_by_name() {
        let pool = || {
            def(
                "Pool",
                json!([{ "name": "reserve", "type": "u64" }]),
                json!({}),
            )
        };
        let one = |name: &str| json!({ "name": name, "discriminator": [1] });

        assert!(refused(json!([one("Pool"), one("Pool")]), json!([pool()]))
            .contains("two accounts are named `Pool`"));
        assert!(refused(
            json!([one("Pool"), one("PoolFixed")]),
            json!([pool(), def("PoolFixed", json!([]), json!({}))])
        )
        .contains("the account `PoolFixed` has the name of the type generated"));
        assert!(refused(
            json!([{ "name": "Pool", "discriminator": "0xff" }]),
            json!([pool()])
        )
        .contains("is not a list of bytes"));

        let fields = |fields: Value| {
            refused(
                json!([one("Pool")]),
                json!([def("Pool", fields, json!({}))]),
            )
        };
        assert!(
            fields(json!([{ "name": "a", "type": "u8" }, { "name": "a", "type": "u8" }]))
                .contains("two fields named `a`")
        );
        assert!(fields(json!([
            { "name": "s", "type": "string" },
            { "name": "a", "type": "u8" },
            { "name": "a", "type": "u8" }
        ]))
        .contains("two fields named `a`"));
        assert!(fields(json!([{ "name": "_discriminator", "type": "u8" }]))
            .contains("has a field named `_discriminator`"));
        assert!(fields(json!([{ "name": "two words", "type": "u8" }]))
            .contains("is not a name a Rust field can have"));
        assert!(
            fields(json!([{ "name": "s", "type": "string" }, { "name": "2x", "type": "u8" }]))
                .contains("is not a name a Rust field can have")
        );
    }

    #[test]
    fn a_field_with_no_findable_end_stops_the_list_and_says_so() {
        let text = generated(
            json!([{ "name": "Queue", "discriminator": [9] }]),
            json!([
                def(
                    "Queue",
                    json!([
                        { "name": "head", "type": "u32" },
                        { "name": "name", "type": "string" },
                        { "name": "slots", "type": { "vec": {
                            "defined": { "name": "Slot", "generics": [{ "kind": "type", "type": "u64" }] } } } },
                        { "name": "tail", "type": "u32" }
                    ]),
                    json!({})
                ),
                { "name": "Slot", "generics": [{ "kind": "type", "name": "T" }],
                  "type": { "kind": "struct", "fields": [{ "name": "value", "type": { "generic": "T" } }] } }
            ]),
        )
        .unwrap();
        assert!(text.contains("pub head :"));
        assert!(text.contains("fn name"));
        assert!(!text.contains("fn slots"));
        assert!(!text.contains("fn tail"));
        assert!(text.contains("cannot find the end of"));

        // An account kept in a serialization this does not read is its
        // discriminator and its bytes.
        let other = generated(
            json!([{ "name": "Blob", "discriminator": [9, 9] }]),
            json!([def(
                "Blob",
                json!([{ "name": "a", "type": "u8" }]),
                json!({ "serialization": "custom" })
            )]),
        )
        .unwrap();
        assert!(other.contains("pub const FIXED_LEN : usize = 2usize"));
        assert!(!other.contains("pub a :"));
        assert!(other.contains("cannot find the end of"));
    }
}
