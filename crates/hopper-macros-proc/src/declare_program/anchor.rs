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
//! Anchor encodes arguments with Borsh. For a value of fixed size that is
//! its little-endian bytes, which is what the generated call writes: the
//! integers, `bool`, `pubkey`, arrays of those, and structs made of them,
//! whose fields become arguments named `<argument>_<field>`. An argument
//! whose length depends on its value (a string, a vector, an option) is
//! not written by the call. An instruction with one gets a call that takes
//! the encoded data from the caller and checks the discriminator on it.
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
    if instructions.is_empty() || instructions.iter().any(|ix| ix.get("tag").is_some()) {
        return false;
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
        let discriminator: Vec<u8> = match ix.get("discriminator") {
            Some(bytes) => serde_json::from_value(bytes.clone()).map_err(|_| {
                refuse(format!(
                    "Anchor IDL: the `discriminator` of `{written}` is not a list of bytes"
                ))
            })?,
            None => {
                let mut hash = Sha256::new();
                hash.update(b"global:");
                hash.update(snake.as_bytes());
                hash.finalize()[..8].to_vec()
            }
        };
        if discriminator.is_empty() || discriminator.len() > 8 {
            return Err(refuse(format!(
                "Anchor IDL: `{written}` has a discriminator of {} bytes, and an instruction \
                 starts with 1 to 8",
                discriminator.len()
            )));
        }

        let mut accounts = Vec::new();
        flatten_accounts(
            ix.get("accounts").unwrap_or(&Value::Null),
            "",
            written,
            &mut accounts,
            &refuse,
        )?;

        // Every argument as fixed-size rows, or `None` for the whole list
        // if one of them has a length that depends on its value.
        let mut rows = Some(Vec::new());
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
            let fixed = fixed_rows(
                &field_name(&camel_to_snake(arg_name)),
                arg.get("type").unwrap_or(&Value::Null),
                &types,
                0,
            );
            rows = match (rows, fixed) {
                (Some(mut so_far), Some(more)) => {
                    so_far.extend(more);
                    Some(so_far)
                }
                _ => None,
            };
        }
        // Two arguments can flatten to one name (`a_b` and the field `b`
        // of `a`). Such a list is left to the caller to encode.
        if let Some(list) = &rows {
            let mut names: Vec<&str> = list.iter().map(|row| row.name.as_str()).collect();
            names.sort_unstable();
            if names.windows(2).any(|pair| pair[0] == pair[1]) {
                rows = None;
            }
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
        match rows {
            Some(list) => {
                row["args"] = Value::Array(
                    list.iter()
                        .map(|arg| {
                            json!({
                                "name": arg.name,
                                "canonical_type": arg.canonical,
                                "size": arg.size,
                                "encoding": "fixed",
                            })
                        })
                        .collect(),
                );
            }
            None => {
                row["args"] = json!([]);
                row["callerEncodedArgs"] = json!(true);
            }
        }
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

/// One fixed-size argument of a generated call.
struct Row {
    name: String,
    canonical: String,
    size: usize,
}

/// A name that is a Rust keyword cannot be a field. It gets an underscore.
fn field_name(name: &str) -> String {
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
/// is not one this reads.
fn fixed_rows(name: &str, ty: &Value, types: &[Value], depth: usize) -> Option<Vec<Row>> {
    if depth > MAX_TYPE_DEPTH {
        return None;
    }
    let scalar = |canonical: &str, size: usize| {
        Some(vec![Row {
            name: name.to_string(),
            canonical: canonical.to_string(),
            size,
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

        // A string has no fixed size, so the caller encodes the data.
        let set_label = &manifest["instructions"][1];
        assert_eq!(set_label["name"], "SetLabel");
        assert_eq!(set_label["callerEncodedArgs"], true);
        assert_eq!(set_label["args"], json!([]));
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
