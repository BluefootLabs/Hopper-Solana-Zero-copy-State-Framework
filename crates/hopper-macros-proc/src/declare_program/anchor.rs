//! Read an Anchor IDL as the interface `declare_program!` generates from.
//!
//! An Anchor IDL says what a Hopper manifest's instruction rows say: the
//! bytes an instruction starts with, its accounts in order with their
//! privileges, and its arguments in order. This module rewrites one into
//! the other, so the rest of the macro has one input to read and a program
//! written with Anchor is called the way a Hopper program is:
//!
//! ```ignore
//! hopper::declare_program!(amm, "idl/amm.json");
//!
//! amm::cpi::Swap { pool, user, user_in, user_out, amount_in, minimum_out }.invoke()?;
//! ```
//!
//! Anchor encodes arguments with Borsh, and the generated call writes what
//! Borsh writes. Every argument of every instruction gets a field:
//!
//! | the IDL says | the call takes | what is written |
//! | --- | --- | --- |
//! | an integer, `bool`, `pubkey` | that type | its little-endian bytes |
//! | an array, `f32`, `f64`, `u256` | `[u8; N]` | the bytes |
//! | an enum whose variants carry nothing | `u8` | the variant's index |
//! | `string` | `&str` | a four-byte count, then the text |
//! | `bytes`, a `vec` of one-byte values | `&[u8]` | a four-byte count, then the bytes |
//! | a `vec` of wider fixed-size values | `&[T]`, `T` any `Pod` type of that size | a four-byte count, then the elements |
//! | an `option` of any of the above | `Option<..>` of it | one byte, then the value when there is one |
//! | a struct | a field for each of its fields, named `<argument>_<field>` | the fields in order |
//! | anything else | `hopper::cpi::Encoded` | the bytes the caller encoded for that one argument |
//!
//! "Anything else" is an enum whose variants carry values, a vector of
//! strings or of vectors, an option of a struct that holds a string, a
//! generic type, a map. The caller encodes that argument and nothing more:
//! the discriminator and every other argument are still the call's to
//! write.
//!
//! Both IDL generations are read: the one Anchor 0.30 introduced, with a
//! `discriminator` on every instruction and `writable` / `signer` flags,
//! and the earlier one, with `isMut` / `isSigner` and discriminators
//! derived from the instruction name.
//!
//! The earlier one spells names in camelCase, and the discriminator is the
//! hash of the name in snake case. The name is turned back one capital at a
//! time, which is exact for a name such as `createVault`. A name with a run
//! of capitals, `setURI`, does not survive the round trip. Give such an
//! instruction its `discriminator` in the file, which is read from either
//! generation.

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use syn::LitStr;

use super::{camel_to_snake, snake_to_pascal};

/// How deep a chain of type definitions is followed before it is taken for
/// a cycle.
const MAX_TYPE_DEPTH: usize = 8;

/// Whether `document` is an Anchor IDL.
///
/// A Hopper manifest gives every instruction a `tag`. An Anchor IDL never
/// does: it gives a `discriminator`, or nothing, and marks itself with
/// `metadata.spec` or with `isMut` on its accounts.
pub(super) fn is_anchor_idl(document: &Value) -> bool {
    let Some(instructions) = document.get("instructions").and_then(Value::as_array) else {
        return false;
    };
    if instructions.iter().any(|ix| ix.get("tag").is_some()) {
        return false;
    }
    if instructions.is_empty() {
        // Subscribers and account indexers can import just the data declarations.
        // Legacy IDLs carry each account type inline and give events a field list.
        let declares = |section: &str, field: &str| {
            document[section].as_array().is_some_and(|rows| {
                rows.iter()
                    .any(|row| row["name"].is_string() && row.get(field).is_some())
            })
        };
        return document
            .pointer("/metadata/spec")
            .is_some_and(Value::is_string)
            || (document["version"].is_string()
                && document["name"].is_string()
                && (declares("accounts", "type") || declares("events", "fields")));
    }
    document.pointer("/metadata/spec").is_some()
        || instructions.iter().any(|ix| {
            ix.get("discriminator").is_some_and(Value::is_array)
                || ix
                    .get("accounts")
                    .and_then(Value::as_array)
                    .is_some_and(|accounts| accounts.iter().any(|a| a.get("isMut").is_some()))
        })
}

/// The selector used by both outgoing calls and incoming program dispatch.
pub(crate) fn instruction_discriminator(
    ix: &Value,
    written: &str,
    span: &LitStr,
) -> syn::Result<Vec<u8>> {
    let bytes = match ix.get("discriminator") {
        Some(value) => serde_json::from_value::<Vec<u8>>(value.clone()).map_err(|_| {
            syn::Error::new_spanned(
                span,
                format!("Anchor IDL: the `discriminator` of `{written}` is not a list of bytes"),
            )
        })?,
        None => {
            let mut hash = Sha256::new();
            hash.update(b"global:");
            hash.update(camel_to_snake(written).as_bytes());
            hash.finalize()[..8].to_vec()
        }
    };
    if !(1..=8).contains(&bytes.len()) {
        return Err(syn::Error::new_spanned(span, format!(
            "Anchor IDL: `{written}` has a discriminator of {} bytes, and an instruction starts with 1 to 8", bytes.len()
        )));
    }
    Ok(bytes)
}

/// The Anchor IDL `idl` as a Hopper manifest's `name`, `program_id` and
/// `instructions`.
pub(super) fn to_manifest(idl: &Value, span: &LitStr) -> syn::Result<Value> {
    let refuse = |message: String| syn::Error::new_spanned(span, message);
    let name = idl
        .pointer("/metadata/name")
        .or_else(|| idl.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("(unknown)");
    let address = idl
        .get("address")
        .or_else(|| idl.pointer("/metadata/address"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let types = idl
        .get("types")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut instructions = Vec::new();
    for ix in idl
        .get("instructions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let written = ix
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| refuse("Anchor IDL: an instruction has no `name`".to_string()))?;
        let snake = camel_to_snake(written);

        // The first bytes of the instruction data. Anchor 0.30 and later
        // write them out. Before that they were always the first eight
        // bytes of sha256("global:<name in snake case>").
        let discriminator = instruction_discriminator(ix, written, span)?;

        let mut accounts = Vec::new();
        flatten_accounts(
            ix.get("accounts").unwrap_or(&Value::Null),
            "",
            written,
            &mut accounts,
            &refuse,
        )?;

        // Every argument as the rows the call writes, a struct as one row
        // for each of its fields.
        let mut arguments = Vec::new();
        for arg in ix
            .get("args")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let arg_name = arg.get("name").and_then(Value::as_str).ok_or_else(|| {
                refuse(format!(
                    "Anchor IDL: an argument of `{written}` has no `name`"
                ))
            })?;
            let name = field_name(&camel_to_snake(arg_name));
            let ty = arg.get("type").unwrap_or(&Value::Null);
            let rows = arg_rows(&name, ty, &types, 0);
            arguments.push((name, ty, rows));
        }
        let repeated = |rows: &[&Row]| {
            let mut names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
            names.sort_unstable();
            names
                .windows(2)
                .find(|pair| pair[0] == pair[1])
                .map(|pair| pair[0].to_string())
        };
        // Two arguments can flatten to one name (`a_b` and the field `b`
        // of `a`). Then no struct is taken apart: each is one argument
        // under its own name, which the instruction's signature keeps
        // apart from the others.
        let flat: Vec<&Row> = arguments.iter().flat_map(|(_, _, rows)| rows).collect();
        if repeated(&flat).is_some() {
            for (name, ty, rows) in &mut arguments {
                let taken_apart = match rows.as_slice() {
                    [] => false,
                    [only] => only.name != *name,
                    _ => true,
                };
                if taken_apart {
                    *rows = vec![whole(name, ty, rows)];
                }
            }
        }
        let rows: Vec<&Row> = arguments.iter().flat_map(|(_, _, rows)| rows).collect();
        if let Some(name) = repeated(&rows) {
            return Err(refuse(format!(
                "Anchor IDL: `{written}` has two arguments named `{name}`"
            )));
        }

        let returns = ix
            .get("returns")
            .filter(|ty| !ty.is_null())
            .and_then(|ty| fixed_rows("value", ty, &types, 0))
            .filter(|list| list.len() == 1)
            .map(|list| json!({ "type": list[0].canonical, "size": list[0].size }));

        let mut row = json!({
            "name": snake_to_pascal(&snake),
            "tag": discriminator[0],
            "discriminatorBytes": discriminator,
            "accounts": accounts,
        });
        row["args"] = Value::Array(rows.iter().map(|arg| arg.as_manifest_row()).collect());
        if let Some(returns) = returns {
            row["returns"] = returns;
        }
        instructions.push(row);
    }

    Ok(json!({
        "name": name,
        "program_id": address,
        "instructions": instructions,
    }))
}

/// How Borsh lays out the bytes of one argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    /// One size: the value's little-endian bytes.
    Fixed,
    /// A four-byte count, then that many bytes of UTF-8.
    Text,
    /// A four-byte count, then that many bytes.
    Bytes,
    /// A four-byte count, then that many elements of `width` bytes.
    List { width: usize },
    /// A type this macro does not write. The caller hands over its bytes.
    Encoded,
}

/// One argument of a generated call.
#[derive(Debug, PartialEq, Eq)]
struct Row {
    name: String,
    /// The Rust type the call's field has, for a fixed-size value.
    canonical: String,
    /// The type as the IDL spells it, for the field's documentation.
    idl_type: String,
    /// The bytes the argument always takes: all of a fixed-size value, the
    /// count of a string or a vector, the tag of an option. What a string,
    /// a vector or an encoded argument carries comes on top.
    size: usize,
    form: Form,
    /// Behind Borsh's option tag: one byte, then the value when it is 1.
    optional: bool,
}

impl Row {
    /// The row as `declare_program!` reads an instruction argument. A
    /// fixed-size value is the row a Hopper manifest has for one. The rest
    /// are marked `borsh`, with the form and whether an option tag leads.
    fn as_manifest_row(&self) -> Value {
        if self.form == Form::Fixed && !self.optional {
            return json!({
                "name": self.name,
                "canonical_type": self.canonical,
                "size": self.size,
                "encoding": "fixed",
            });
        }
        let form = match self.form {
            Form::Fixed => "value",
            Form::Text => "string",
            Form::Bytes => "bytes",
            Form::List { .. } => "vec",
            Form::Encoded => "encoded",
        };
        let mut row = json!({
            "name": self.name,
            "canonical_type": self.canonical,
            "idlType": self.idl_type,
            "size": self.size,
            "encoding": "borsh",
            "borsh": form,
            "optional": self.optional,
        });
        if let Form::List { width } = self.form {
            row["elementSize"] = json!(width);
        }
        row
    }
}

/// An IDL type the way a Rust signature would spell it, for documentation.
pub(super) fn spelled(ty: &Value) -> String {
    if let Some(name) = ty.as_str() {
        return match name {
            "string" => "String".to_string(),
            "bytes" => "Vec<u8>".to_string(),
            "pubkey" | "publicKey" => "Pubkey".to_string(),
            other => other.to_string(),
        };
    }
    if let Some(inner) = ty.get("vec") {
        return format!("Vec<{}>", spelled(inner));
    }
    if let Some(inner) = ty.get("option") {
        return format!("Option<{}>", spelled(inner));
    }
    if let Some([element, count]) = ty.get("array").and_then(Value::as_array).map(Vec::as_slice) {
        return format!("[{}; {count}]", spelled(element));
    }
    if let Some(defined) = ty.get("defined") {
        if let Some(name) = defined
            .get("name")
            .and_then(Value::as_str)
            .or_else(|| defined.as_str())
        {
            return name.to_string();
        }
    }
    ty.to_string()
}

/// The definition a `{"defined": ..}` type names, when it takes no generic
/// arguments.
fn definition<'a>(ty: &Value, types: &'a [Value]) -> Option<&'a Value> {
    let defined = ty.get("defined")?;
    let wanted = defined
        .get("name")
        .and_then(Value::as_str)
        .or_else(|| defined.as_str())?;
    // A generic type is a different type for each argument list.
    if defined
        .get("generics")
        .and_then(Value::as_array)
        .is_some_and(|generics| !generics.is_empty())
    {
        return None;
    }
    types
        .iter()
        .find(|candidate| candidate.get("name").and_then(Value::as_str) == Some(wanted))?
        .get("type")
}

/// `ty` with every `type X = Y` alias followed to the type it stands for.
fn unaliased<'a>(mut ty: &'a Value, types: &'a [Value]) -> &'a Value {
    for _ in 0..MAX_TYPE_DEPTH {
        let Some(alias) = definition(ty, types)
            .filter(|definition| definition.get("kind").and_then(Value::as_str) == Some("type"))
            .and_then(|definition| definition.get("alias"))
        else {
            break;
        };
        ty = alias;
    }
    ty
}

/// The one row of a string, a byte vector or a vector of fixed-size values.
fn counted_row(name: &str, ty: &Value, types: &[Value], depth: usize) -> Option<Row> {
    let ty = unaliased(ty, types);
    let row = |form: Form| Row {
        name: name.to_string(),
        canonical: String::new(),
        idl_type: spelled(ty),
        size: 4,
        form,
        optional: false,
    };
    match ty.as_str() {
        Some("string") => return Some(row(Form::Text)),
        Some("bytes") => return Some(row(Form::Bytes)),
        _ => {}
    }
    let element = fixed_rows(name, ty.get("vec")?, types, depth + 1)?;
    Some(match element.iter().map(|row| row.size).sum::<usize>() {
        1 => row(Form::Bytes),
        width => row(Form::List { width }),
    })
}

/// The argument `name` of Anchor type `ty` as one row that is not taken
/// apart: `rows` are what it flattened to.
fn whole(name: &str, ty: &Value, rows: &[Row]) -> Row {
    let fixed = rows
        .iter()
        .all(|row| row.form == Form::Fixed && !row.optional);
    let size: usize = rows.iter().map(|row| row.size).sum();
    if fixed && size != 0 {
        Row {
            name: name.to_string(),
            canonical: format!("[u8; {size}]"),
            idl_type: spelled(ty),
            size,
            form: Form::Fixed,
            optional: false,
        }
    } else {
        encoded(name, ty)
    }
}

/// The row of an argument the caller encodes.
fn encoded(name: &str, ty: &Value) -> Row {
    Row {
        name: name.to_string(),
        canonical: String::new(),
        idl_type: spelled(ty),
        size: 0,
        form: Form::Encoded,
        optional: false,
    }
}

/// The rows a value of Anchor type `ty` is written as, named from `name`.
/// A struct is one row for each field. A type this macro does not write is
/// one [`Form::Encoded`] row, so the answer is never "no call".
fn arg_rows(name: &str, ty: &Value, types: &[Value], depth: usize) -> Vec<Row> {
    if let Some(fixed) = fixed_rows(name, ty, types, depth) {
        return fixed;
    }
    if depth > MAX_TYPE_DEPTH {
        return vec![encoded(name, ty)];
    }
    let ty = unaliased(ty, types);
    if let Some(row) = counted_row(name, ty, types, depth) {
        return vec![row];
    }

    if let Some(inner) = ty.get("option") {
        // A fixed-size value behind the tag. One the macro has a type for
        // keeps it, and a struct or an array is its bytes.
        if let Some(value) = fixed_rows(name, inner, types, depth + 1) {
            let width: usize = value.iter().map(|row| row.size).sum();
            let canonical = match value.as_slice() {
                [only] => only.canonical.clone(),
                _ => format!("[u8; {width}]"),
            };
            return vec![Row {
                name: name.to_string(),
                canonical: format!("Option<{canonical}>"),
                idl_type: spelled(ty),
                size: 1 + width,
                form: Form::Fixed,
                optional: true,
            }];
        }
        if let Some(mut row) = counted_row(name, inner, types, depth + 1) {
            row.optional = true;
            row.size += 1;
            row.idl_type = spelled(ty);
            return vec![row];
        }
        return vec![encoded(name, ty)];
    }

    // A struct with a field that is not of fixed size: Borsh writes the
    // fields one after the other, so each is an argument of its own.
    let fields = definition(ty, types)
        .filter(|definition| definition.get("kind").and_then(Value::as_str) == Some("struct"))
        .map(|definition| {
            definition
                .get("fields")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
        });
    if let Some(fields) = fields {
        let mut rows = Vec::new();
        for (index, field) in fields.iter().enumerate() {
            let (suffix, field_ty) = match field.get("name").and_then(Value::as_str) {
                Some(named) => (
                    camel_to_snake(named),
                    field.get("type").unwrap_or(&Value::Null),
                ),
                None => (index.to_string(), field),
            };
            rows.extend(arg_rows(
                &format!("{name}_{suffix}"),
                field_ty,
                types,
                depth + 1,
            ));
        }
        // A struct with no fields writes nothing, and has no rows.
        return rows;
    }

    vec![encoded(name, ty)]
}

/// A name that is a Rust keyword cannot be a field. It gets an underscore.
pub(super) fn field_name(name: &str) -> String {
    const KEYWORDS: [&str; 36] = [
        "as", "break", "const", "continue", "crate", "else", "enum", "extern", "false", "fn",
        "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref",
        "return", "self", "static", "struct", "super", "trait", "true", "type", "unsafe", "use",
        "where", "while", "async", "dyn",
    ];
    if KEYWORDS.contains(&name) {
        format!("{name}_")
    } else {
        name.to_string()
    }
}

/// The accounts of an instruction in the order they are passed. Anchor
/// nests a composite accounts struct as a group; its accounts are passed
/// in place, and each is named `<group>_<account>` here.
fn flatten_accounts(
    list: &Value,
    prefix: &str,
    instruction: &str,
    out: &mut Vec<Value>,
    refuse: &dyn Fn(String) -> syn::Error,
) -> syn::Result<()> {
    for account in list.as_array().into_iter().flatten() {
        let name = account.get("name").and_then(Value::as_str).ok_or_else(|| {
            refuse(format!(
                "Anchor IDL: an account of `{instruction}` has no `name`"
            ))
        })?;
        let name = field_name(&format!("{prefix}{}", camel_to_snake(name)));
        if account.get("accounts").is_some_and(Value::is_array) {
            flatten_accounts(
                &account["accounts"],
                &format!("{name}_"),
                instruction,
                out,
                refuse,
            )?;
            continue;
        }
        let flag = |new: &str, old: &str| {
            account
                .get(new)
                .or_else(|| account.get(old))
                .and_then(Value::as_bool)
                .unwrap_or(false)
        };
        let mut row = json!({
            "name": name,
            "writable": flag("writable", "isMut"),
            "signer": flag("signer", "isSigner"),
            "optional": flag("optional", "isOptional"),
        });
        if let Some(address) = account.get("address").and_then(Value::as_str) {
            row["address"] = json!(address);
        }
        out.push(row);
    }
    Ok(())
}

/// The fixed-size rows a value of Anchor type `ty` is written as, named
/// from `name`, or `None` when its length depends on its value or the type
/// is not one this reads. [`arg_rows`] takes it from there.
fn fixed_rows(name: &str, ty: &Value, types: &[Value], depth: usize) -> Option<Vec<Row>> {
    if depth > MAX_TYPE_DEPTH {
        return None;
    }
    let scalar = |canonical: &str, size: usize| {
        Some(vec![Row {
            name: name.to_string(),
            canonical: canonical.to_string(),
            idl_type: spelled(ty),
            size,
            form: Form::Fixed,
            optional: false,
        }])
    };
    // A value this macro has no native type for is written from its bytes.
    let bytes = |size: usize| scalar(&format!("[u8; {size}]"), size);

    if let Some(spelled) = ty.as_str() {
        return match spelled {
            "bool" => scalar("bool", 1),
            "u8" => scalar("u8", 1),
            "i8" => scalar("i8", 1),
            "u16" => scalar("u16", 2),
            "i16" => scalar("i16", 2),
            "u32" => scalar("u32", 4),
            "i32" => scalar("i32", 4),
            "u64" => scalar("u64", 8),
            "i64" => scalar("i64", 8),
            "u128" => scalar("u128", 16),
            "i128" => scalar("i128", 16),
            "f32" => bytes(4),
            "f64" => bytes(8),
            "u256" | "i256" => bytes(32),
            "pubkey" | "publicKey" => scalar("Pubkey", 32),
            // `string` and `bytes` carry a length prefix.
            _ => None,
        };
    }

    // `{"array": [T, N]}`: N values of T one after the other. Written from
    // bytes, whatever T is, as long as T has a fixed size.
    if let Some(array) = ty.get("array").and_then(Value::as_array) {
        let [element, count] = array.as_slice() else {
            return None;
        };
        let count = usize::try_from(count.as_u64()?).ok()?;
        let element = fixed_rows(name, element, types, depth + 1)?;
        let size = element
            .iter()
            .map(|row| row.size)
            .sum::<usize>()
            .checked_mul(count)?;
        return if size == 0 { None } else { bytes(size) };
    }

    // `{"defined": {"name": "T"}}`, or `{"defined": "T"}` before 0.30.
    if let Some(defined) = ty.get("defined") {
        let wanted = defined
            .get("name")
            .and_then(Value::as_str)
            .or_else(|| defined.as_str())?;
        // A generic type is a different type for each argument list.
        if defined
            .get("generics")
            .and_then(Value::as_array)
            .is_some_and(|generics| !generics.is_empty())
        {
            return None;
        }
        let definition = types
            .iter()
            .find(|candidate| candidate.get("name").and_then(Value::as_str) == Some(wanted))?
            .get("type")?;
        return match definition.get("kind").and_then(Value::as_str)? {
            "struct" => {
                let mut rows = Vec::new();
                for (index, field) in definition
                    .get("fields")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .enumerate()
                {
                    // A named field is `{name, type}`. A tuple struct lists
                    // bare types, which are numbered.
                    let (suffix, field_ty) = match field.get("name").and_then(Value::as_str) {
                        Some(named) => (camel_to_snake(named), field.get("type")?),
                        None => (index.to_string(), field),
                    };
                    rows.extend(fixed_rows(
                        &format!("{name}_{suffix}"),
                        field_ty,
                        types,
                        depth + 1,
                    )?);
                }
                if rows.is_empty() {
                    None
                } else {
                    Some(rows)
                }
            }
            // An enum whose variants carry nothing is its variant index in
            // one byte. One whose variants carry values has no fixed size.
            "enum" => {
                let variants = definition.get("variants").and_then(Value::as_array)?;
                let plain = variants.iter().all(|variant| {
                    variant
                        .get("fields")
                        .and_then(Value::as_array)
                        .is_none_or(|fields| fields.is_empty())
                });
                if plain && !variants.is_empty() && variants.len() <= 256 {
                    scalar("u8", 1)
                } else {
                    None
                }
            }
            "type" => fixed_rows(name, definition.get("alias")?, types, depth + 1),
            _ => None,
        };
    }

    // `vec`, `option`, `coption`, `hashMap` and the rest: a length that
    // depends on the value.
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span() -> LitStr {
        LitStr::new("idl.json", proc_macro2::Span::call_site())
    }

    fn rows(ty: Value, types: Value) -> Option<Vec<(String, String, usize)>> {
        fixed_rows("arg", &ty, types.as_array().unwrap(), 0).map(|rows| {
            rows.into_iter()
                .map(|row| (row.name, row.canonical, row.size))
                .collect()
        })
    }

    #[test]
    fn a_hopper_manifest_is_not_taken_for_an_anchor_idl() {
        let manifest = json!({
            "name": "Demo",
            "instructions": [{ "name": "Deposit", "tag": 7, "accounts": [], "args": [] }]
        });
        assert!(!is_anchor_idl(&manifest));
        assert!(!is_anchor_idl(&json!({ "instructions": [] })));
        assert!(!is_anchor_idl(&json!({ "name": "x" })));

        let current = json!({
            "address": "11111111111111111111111111111111",
            "metadata": { "name": "amm", "version": "0.1.0", "spec": "0.1.0" },
            "instructions": [{ "name": "swap", "discriminator": [1, 2, 3, 4, 5, 6, 7, 8] }]
        });
        assert!(is_anchor_idl(&current));
        let legacy = json!({
            "version": "0.1.0",
            "name": "amm",
            "instructions": [{
                "name": "swap",
                "accounts": [{ "name": "pool", "isMut": true, "isSigner": false }],
                "args": []
            }]
        });
        assert!(is_anchor_idl(&legacy));
    }

    #[test]
    fn fixed_size_types_become_little_endian_rows() {
        let none = json!([]);
        assert_eq!(
            rows(json!("u64"), none.clone()),
            Some(vec![("arg".into(), "u64".into(), 8)])
        );
        assert_eq!(
            rows(json!("pubkey"), none.clone()),
            Some(vec![("arg".into(), "Pubkey".into(), 32)])
        );
        assert_eq!(
            rows(json!("publicKey"), none.clone()),
            Some(vec![("arg".into(), "Pubkey".into(), 32)])
        );
        assert_eq!(
            rows(json!({ "array": ["u8", 16] }), none.clone()),
            Some(vec![("arg".into(), "[u8; 16]".into(), 16)])
        );
        assert_eq!(
            rows(json!({ "array": ["u64", 4] }), none.clone()),
            Some(vec![("arg".into(), "[u8; 32]".into(), 32)])
        );
        assert_eq!(
            rows(json!("f64"), none.clone()),
            Some(vec![("arg".into(), "[u8; 8]".into(), 8)])
        );

        // A length that depends on the value.
        for variable in [
            json!("string"),
            json!("bytes"),
            json!({ "vec": "u8" }),
            json!({ "option": "u64" }),
            json!({ "array": ["string", 2] }),
            json!({ "array": ["u8", 0] }),
        ] {
            assert_eq!(rows(variable.clone(), none.clone()), None, "{variable}");
        }
    }

    #[test]
    fn a_struct_of_fixed_fields_is_one_argument_for_each_field() {
        let types = json!([
            {
                "name": "SwapParams",
                "type": {
                    "kind": "struct",
                    "fields": [
                        { "name": "amountIn", "type": "u64" },
                        { "name": "limit", "type": { "defined": { "name": "Limit" } } },
                        { "name": "side", "type": { "defined": { "name": "Side" } } }
                    ]
                }
            },
            {
                "name": "Limit",
                "type": { "kind": "struct", "fields": ["u64", "bool"] }
            },
            {
                "name": "Side",
                "type": { "kind": "enum", "variants": [{ "name": "Buy" }, { "name": "Sell" }] }
            },
            {
                "name": "Order",
                "type": {
                    "kind": "enum",
                    "variants": [{ "name": "Market" }, { "name": "Limit", "fields": ["u64"] }]
                }
            },
            {
                "name": "Note",
                "type": { "kind": "struct", "fields": [{ "name": "text", "type": "string" }] }
            },
            { "name": "Loop", "type": { "kind": "type", "alias": { "defined": { "name": "Loop" } } } },
            { "name": "Price", "type": { "kind": "type", "alias": "u128" } }
        ]);
        assert_eq!(
            rows(
                json!({ "defined": { "name": "SwapParams" } }),
                types.clone()
            ),
            Some(vec![
                ("arg_amount_in".into(), "u64".into(), 8),
                ("arg_limit_0".into(), "u64".into(), 8),
                ("arg_limit_1".into(), "bool".into(), 1),
                ("arg_side".into(), "u8".into(), 1),
            ])
        );
        // The form before Anchor 0.30 names the type with a bare string.
        assert_eq!(
            rows(json!({ "defined": "Price" }), types.clone()),
            Some(vec![("arg".into(), "u128".into(), 16)])
        );
        for variable in ["Order", "Note", "Loop", "Missing"] {
            assert_eq!(
                rows(json!({ "defined": { "name": variable } }), types.clone()),
                None,
                "{variable}"
            );
        }
    }

    #[test]
    fn an_idl_becomes_instruction_rows() {
        let idl = json!({
            "address": "So11111111111111111111111111111111111111112",
            "metadata": { "name": "amm", "version": "0.1.0", "spec": "0.1.0" },
            "instructions": [
                {
                    "name": "swap",
                    "discriminator": [248, 198, 158, 145, 225, 117, 135, 200],
                    "accounts": [
                        { "name": "pool", "writable": true },
                        { "name": "user", "signer": true },
                        {
                            "name": "vaults",
                            "accounts": [
                                { "name": "vault_in", "writable": true },
                                { "name": "vault_out", "writable": true, "optional": true }
                            ]
                        },
                        { "name": "token_program", "address": "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA" }
                    ],
                    "args": [
                        { "name": "amount_in", "type": "u64" },
                        { "name": "type", "type": "u8" }
                    ],
                    "returns": "u64"
                },
                {
                    "name": "set_label",
                    "discriminator": [1, 2, 3, 4, 5, 6, 7, 8],
                    "accounts": [{ "name": "pool", "writable": true }],
                    "args": [{ "name": "label", "type": "string" }]
                }
            ]
        });
        let manifest = to_manifest(&idl, &span()).unwrap();
        assert_eq!(manifest["name"], "amm");
        assert_eq!(
            manifest["program_id"],
            "So11111111111111111111111111111111111111112"
        );

        let swap = &manifest["instructions"][0];
        assert_eq!(swap["name"], "Swap");
        assert_eq!(swap["tag"], 248);
        assert_eq!(
            swap["discriminatorBytes"],
            json!([248, 198, 158, 145, 225, 117, 135, 200])
        );
        let accounts: Vec<(&str, bool, bool, bool)> = swap["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| {
                (
                    a["name"].as_str().unwrap(),
                    a["writable"].as_bool().unwrap(),
                    a["signer"].as_bool().unwrap(),
                    a["optional"].as_bool().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            accounts,
            [
                ("pool", true, false, false),
                ("user", false, true, false),
                ("vaults_vault_in", true, false, false),
                ("vaults_vault_out", true, false, true),
                ("token_program", false, false, false),
            ]
        );
        assert_eq!(
            swap["accounts"][4]["address"],
            "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"
        );
        assert_eq!(swap["args"][0]["name"], "amount_in");
        assert_eq!(swap["args"][0]["size"], 8);
        // A keyword is not a field name.
        assert_eq!(swap["args"][1]["name"], "type_");
        assert_eq!(swap["returns"], json!({ "type": "u64", "size": 8 }));
        assert!(swap.get("callerEncodedArgs").is_none());

        // A string is an argument like the others: four bytes of count,
        // and the text on top.
        let set_label = &manifest["instructions"][1];
        assert_eq!(set_label["name"], "SetLabel");
        assert_eq!(
            set_label["args"],
            json!([{
                "name": "label",
                "canonical_type": "",
                "idlType": "String",
                "size": 4,
                "encoding": "borsh",
                "borsh": "string",
                "optional": false,
            }])
        );
    }

    /// The rows of one argument, as (name, field type, size, form, optional).
    fn forms(ty: Value, types: &Value) -> Vec<(String, String, usize, Form, bool)> {
        arg_rows("arg", &ty, types.as_array().unwrap(), 0)
            .into_iter()
            .map(|row| (row.name, row.canonical, row.size, row.form, row.optional))
            .collect()
    }

    fn desk_types() -> Value {
        json!([
            {
                "name": "Seal",
                "type": {
                    "kind": "struct",
                    "fields": [
                        { "name": "id", "type": "u64" },
                        { "name": "intact", "type": "bool" }
                    ]
                }
            },
            {
                "name": "Stop",
                "type": {
                    "kind": "struct",
                    "fields": [
                        { "name": "townName", "type": "string" },
                        { "name": "km", "type": "u32" },
                        { "name": "toll", "type": { "option": "u64" } },
                        { "name": "seal", "type": { "defined": { "name": "Seal" } } }
                    ]
                }
            },
            {
                "name": "Class",
                "type": {
                    "kind": "enum",
                    "variants": [
                        { "name": "Car" },
                        { "name": "Truck", "fields": [{ "name": "axles", "type": "u8" }] }
                    ]
                }
            },
            { "name": "Plate", "type": { "kind": "type", "alias": "string" } },
            { "name": "Empty", "type": { "kind": "struct", "fields": [] } },
            {
                "name": "Chain",
                "type": {
                    "kind": "struct",
                    "fields": [{ "name": "next", "type": { "vec": { "defined": { "name": "Chain" } } } }]
                }
            }
        ])
    }

    #[test]
    fn a_string_a_vector_and_an_option_are_each_one_row() {
        let types = desk_types();
        let one = |ty: Value| {
            let mut rows = forms(ty.clone(), &types);
            assert_eq!(rows.len(), 1, "{ty}");
            rows.remove(0)
        };
        let row = |canonical: &str, size: usize, form: Form, optional: bool| {
            (
                "arg".to_string(),
                canonical.to_string(),
                size,
                form,
                optional,
            )
        };

        // A count of four bytes, and what it counts on top.
        assert_eq!(one(json!("string")), row("", 4, Form::Text, false));
        assert_eq!(one(json!("bytes")), row("", 4, Form::Bytes, false));
        assert_eq!(one(json!({ "vec": "u8" })), row("", 4, Form::Bytes, false));
        // A vector of any one-byte value is bytes.
        assert_eq!(
            one(json!({ "vec": "bool" })),
            row("", 4, Form::Bytes, false)
        );
        assert_eq!(
            one(json!({ "vec": "u64" })),
            row("", 4, Form::List { width: 8 }, false)
        );
        assert_eq!(
            one(json!({ "vec": "pubkey" })),
            row("", 4, Form::List { width: 32 }, false)
        );
        // The elements of a vector of structs are as wide as the fields.
        assert_eq!(
            one(json!({ "vec": { "defined": { "name": "Seal" } } })),
            row("", 4, Form::List { width: 9 }, false)
        );
        assert_eq!(
            one(json!({ "vec": { "array": ["u16", 3] } })),
            row("", 4, Form::List { width: 6 }, false)
        );
        // An alias is the type it stands for.
        assert_eq!(
            one(json!({ "defined": { "name": "Plate" } })),
            row("", 4, Form::Text, false)
        );

        // An option: one byte of tag, then the value when there is one. A
        // value of fixed size keeps its type.
        assert_eq!(
            one(json!({ "option": "u64" })),
            row("Option<u64>", 9, Form::Fixed, true)
        );
        assert_eq!(
            one(json!({ "option": "pubkey" })),
            row("Option<Pubkey>", 33, Form::Fixed, true)
        );
        assert_eq!(
            one(json!({ "option": "bool" })),
            row("Option<bool>", 2, Form::Fixed, true)
        );
        // A struct or an array behind the tag is its bytes.
        assert_eq!(
            one(json!({ "option": { "defined": { "name": "Seal" } } })),
            row("Option<[u8; 9]>", 10, Form::Fixed, true)
        );
        assert_eq!(
            one(json!({ "option": { "array": ["u8", 4] } })),
            row("Option<[u8; 4]>", 5, Form::Fixed, true)
        );
        assert_eq!(
            one(json!({ "option": "string" })),
            row("", 5, Form::Text, true)
        );
        assert_eq!(
            one(json!({ "option": "bytes" })),
            row("", 5, Form::Bytes, true)
        );
        assert_eq!(
            one(json!({ "option": { "vec": "u32" } })),
            row("", 5, Form::List { width: 4 }, true)
        );
        assert_eq!(
            one(json!({ "option": { "defined": { "name": "Plate" } } })),
            row("", 5, Form::Text, true)
        );
    }

    #[test]
    fn a_struct_with_a_string_is_a_row_for_each_field() {
        let types = desk_types();
        assert_eq!(
            forms(json!({ "defined": { "name": "Stop" } }), &types),
            vec![
                (
                    "arg_town_name".to_string(),
                    String::new(),
                    4,
                    Form::Text,
                    false
                ),
                (
                    "arg_km".to_string(),
                    "u32".to_string(),
                    4,
                    Form::Fixed,
                    false
                ),
                (
                    "arg_toll".to_string(),
                    "Option<u64>".to_string(),
                    9,
                    Form::Fixed,
                    true
                ),
                (
                    "arg_seal_id".to_string(),
                    "u64".to_string(),
                    8,
                    Form::Fixed,
                    false
                ),
                (
                    "arg_seal_intact".to_string(),
                    "bool".to_string(),
                    1,
                    Form::Fixed,
                    false
                ),
            ]
        );
        // A struct with no fields writes nothing.
        assert_eq!(
            forms(json!({ "defined": { "name": "Empty" } }), &types),
            vec![]
        );
    }

    #[test]
    fn a_type_the_call_does_not_write_is_the_callers_bytes() {
        let types = desk_types();
        for (ty, spelled) in [
            (json!({ "defined": { "name": "Class" } }), "Class"),
            (json!({ "vec": "string" }), "Vec<String>"),
            (json!({ "vec": { "vec": "u8" } }), "Vec<Vec<u8>>"),
            (
                json!({ "vec": { "defined": { "name": "Stop" } } }),
                "Vec<Stop>",
            ),
            (
                json!({ "option": { "option": "u8" } }),
                "Option<Option<u8>>",
            ),
            (
                json!({ "option": { "defined": { "name": "Stop" } } }),
                "Option<Stop>",
            ),
            (
                json!({ "option": { "defined": { "name": "Class" } } }),
                "Option<Class>",
            ),
            (json!({ "array": ["string", 2] }), "[String; 2]"),
            (json!({ "defined": { "name": "Missing" } }), "Missing"),
            (
                json!({ "defined": { "name": "Seal", "generics": [{ "kind": "type", "type": "u8" }] } }),
                "Seal",
            ),
            (
                json!({ "hashMap": ["u8", "u8"] }),
                "{\"hashMap\":[\"u8\",\"u8\"]}",
            ),
            (json!({ "coption": "pubkey" }), "{\"coption\":\"pubkey\"}"),
        ] {
            let rows = arg_rows("arg", &ty, types.as_array().unwrap(), 0);
            assert_eq!(
                rows,
                vec![Row {
                    name: "arg".to_string(),
                    canonical: String::new(),
                    idl_type: spelled.to_string(),
                    size: 0,
                    form: Form::Encoded,
                    optional: false,
                }],
                "{ty}"
            );
        }
        // A type that holds a vector of itself ends in the caller's bytes
        // and not in a loop.
        let chain = forms(json!({ "defined": { "name": "Chain" } }), &types);
        assert_eq!(
            chain,
            vec![(
                "arg_next".to_string(),
                String::new(),
                0,
                Form::Encoded,
                false
            )]
        );
    }

    #[test]
    fn every_instruction_gets_rows_for_all_of_its_arguments() {
        let idl = json!({
            "address": "So11111111111111111111111111111111111111112",
            "metadata": { "name": "desk", "version": "0.1.0", "spec": "0.1.0" },
            "instructions": [{
                "name": "admit",
                "discriminator": [9, 8, 7, 6, 5, 4, 3, 2],
                "accounts": [{ "name": "lane" }],
                "args": [
                    { "name": "plate", "type": "string" },
                    { "name": "loads", "type": { "vec": "u32" } },
                    { "name": "limit", "type": { "option": "u32" } },
                    { "name": "class", "type": { "defined": { "name": "Class" } } },
                    { "name": "fee", "type": "u64" }
                ]
            }],
            "types": desk_types()
        });
        let manifest = to_manifest(&idl, &span()).unwrap();
        let admit = &manifest["instructions"][0];
        assert!(admit.get("callerEncodedArgs").is_none());
        assert_eq!(
            admit["args"],
            json!([
                {
                    "name": "plate", "canonical_type": "", "idlType": "String", "size": 4,
                    "encoding": "borsh", "borsh": "string", "optional": false
                },
                {
                    "name": "loads", "canonical_type": "", "idlType": "Vec<u32>", "size": 4,
                    "encoding": "borsh", "borsh": "vec", "optional": false, "elementSize": 4
                },
                {
                    "name": "limit", "canonical_type": "Option<u32>", "idlType": "Option<u32>",
                    "size": 5, "encoding": "borsh", "borsh": "value", "optional": true
                },
                {
                    "name": "class", "canonical_type": "", "idlType": "Class", "size": 0,
                    "encoding": "borsh", "borsh": "encoded", "optional": false
                },
                { "name": "fee", "canonical_type": "u64", "size": 8, "encoding": "fixed" }
            ])
        );
    }

    #[test]
    fn arguments_that_flatten_to_one_name_are_not_taken_apart() {
        let args = |list: Value| {
            let idl = json!({
                "metadata": { "name": "desk", "spec": "0.1.0" },
                "instructions": [{
                    "name": "stamp",
                    "discriminator": [1, 2, 3, 4, 5, 6, 7, 8],
                    "accounts": [],
                    "args": list
                }],
                "types": [
                    { "name": "Pair", "type": { "kind": "struct", "fields": [
                        { "name": "b", "type": "u16" }, { "name": "c", "type": "u8" }
                    ] } },
                    { "name": "One", "type": { "kind": "struct", "fields": [
                        { "name": "b", "type": "u16" }
                    ] } },
                    { "name": "Note", "type": { "kind": "struct", "fields": [
                        { "name": "b", "type": "string" }
                    ] } }
                ]
            });
            to_manifest(&idl, &span()).map(|manifest| manifest["instructions"][0]["args"].clone())
        };
        let names = |list: &Value| -> Vec<(String, String, u64)> {
            list.as_array()
                .unwrap()
                .iter()
                .map(|row| {
                    (
                        row["name"].as_str().unwrap().to_string(),
                        row["canonical_type"].as_str().unwrap().to_string(),
                        row["size"].as_u64().unwrap(),
                    )
                })
                .collect()
        };

        // `a_b` and the field `b` of `a`. The struct stays whole, as the
        // bytes of its fields.
        let rows = args(json!([
            { "name": "a_b", "type": "u8" },
            { "name": "a", "type": { "defined": { "name": "Pair" } } },
            { "name": "last", "type": "u64" }
        ]))
        .unwrap();
        assert_eq!(
            names(&rows),
            [
                ("a_b".to_string(), "u8".to_string(), 1),
                ("a".to_string(), "[u8; 3]".to_string(), 3),
                ("last".to_string(), "u64".to_string(), 8),
            ]
        );
        // A struct of one field flattens to one row, and is still put back.
        let rows = args(json!([
            { "name": "a_b", "type": "u8" },
            { "name": "a", "type": { "defined": { "name": "One" } } }
        ]))
        .unwrap();
        assert_eq!(
            names(&rows),
            [
                ("a_b".to_string(), "u8".to_string(), 1),
                ("a".to_string(), "[u8; 2]".to_string(), 2),
            ]
        );
        // One that holds a string has no fixed bytes: the caller encodes it.
        let rows = args(json!([
            { "name": "a_b", "type": "u8" },
            { "name": "a", "type": { "defined": { "name": "Note" } } }
        ]))
        .unwrap();
        assert_eq!(rows[1]["name"], "a");
        assert_eq!(rows[1]["borsh"], "encoded");
        assert_eq!(rows[1]["idlType"], "Note");
        // Without the clash the same struct is taken apart.
        let rows = args(json!([
            { "name": "a", "type": { "defined": { "name": "Pair" } } }
        ]))
        .unwrap();
        assert_eq!(
            names(&rows),
            [
                ("a_b".to_string(), "u16".to_string(), 2),
                ("a_c".to_string(), "u8".to_string(), 1),
            ]
        );

        // The same name twice is not an instruction Anchor would build.
        let error = args(json!([
            { "name": "a", "type": "u8" },
            { "name": "a", "type": "u16" }
        ]))
        .expect_err("two arguments of one name were accepted")
        .to_string();
        assert!(error.contains("two arguments named `a`"), "{error}");
    }

    #[test]
    fn an_idl_from_before_discriminators_derives_them_from_the_name() {
        let idl = json!({
            "version": "0.1.0",
            "name": "legacy",
            "instructions": [{
                "name": "createVault",
                "accounts": [
                    { "name": "vaultOwner", "isMut": true, "isSigner": true },
                    { "name": "vault", "isMut": true, "isSigner": false, "isOptional": true }
                ],
                "args": [{ "name": "startAmount", "type": "u64" }]
            }]
        });
        assert!(is_anchor_idl(&idl));
        let manifest = to_manifest(&idl, &span()).unwrap();
        let ix = &manifest["instructions"][0];
        assert_eq!(ix["name"], "CreateVault");
        // sha256("global:create_vault")[..8]
        let mut hash = Sha256::new();
        hash.update(b"global:create_vault");
        let expected: Vec<u8> = hash.finalize()[..8].to_vec();
        assert_eq!(ix["discriminatorBytes"], json!(expected));
        assert_eq!(ix["tag"], json!(expected[0]));
        assert_eq!(ix["accounts"][0]["name"], "vault_owner");
        assert_eq!(ix["accounts"][0]["writable"], true);
        assert_eq!(ix["accounts"][0]["signer"], true);
        assert_eq!(ix["accounts"][1]["optional"], true);
        assert_eq!(ix["args"][0]["name"], "start_amount");
    }

    #[test]
    fn a_discriminator_that_is_not_one_to_eight_bytes_is_refused() {
        for bad in [json!([]), json!([1, 2, 3, 4, 5, 6, 7, 8, 9]), json!("abc")] {
            let idl = json!({
                "metadata": { "spec": "0.1.0" },
                "instructions": [{ "name": "x", "discriminator": bad, "accounts": [], "args": [] }]
            });
            assert!(to_manifest(&idl, &span()).is_err(), "{idl}");
        }
    }
}
