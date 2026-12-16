//! The program as a Codama IDL.
//!
//! [`CodamaIdl`] writes a Codama root node: the JSON the Codama library
//! reads and its renderers generate clients from. Every fact in it is one
//! the manifest holds, written in Codama's nodes.
//!
//! - A layout is an `accountNode`. Its struct starts with the bytes
//!   every account of the layout starts with: the 16-byte header of a
//!   headered layout, or the one discriminator byte of a compact one. The
//!   header's discriminator, version and layout id are the account's
//!   discriminators, so two layouts that share a discriminator byte are
//!   still told apart.
//! - An instruction is an `instructionNode`. Its discriminator is its
//!   first argument, with the bytes as its default. A bounded string is a
//!   `u16` byte count and the text, a bounded vector a `u16` count and
//!   the elements, an optional scalar one byte and the value's bytes
//!   whether or not it is there, and a `&[u8]` the bytes that are left.
//! - An account the program takes at one address has that address as its
//!   default. One the seeds place has a `pdaValueNode`, and the program's
//!   `pdas` hold the seeds. An account whose seeds a client cannot read
//!   has no default and is the caller's to pass, as in every other
//!   client. An optional account has none either, and neither has one
//!   seeded by an optional account: a Codama client fills a default in
//!   whenever the account is not passed, and leaving an optional account
//!   out says it is absent.
//! - An address under another program is in no row. A manifest document
//!   says where it is in its address recipes, and the manifest carries
//!   them ([`ProgramManifest::address_recipes`]): an associated token
//!   account is a `pdaNode` with the token account program as its
//!   `programId`. A recipe is for an account its row does not place. It
//!   is the account's default where the other builders follow it
//!   ([`ProgramManifest::account_placement`] says `Derived`). Where they
//!   do not, for two recipes that seed each other, the address is still
//!   in `pdas` to find by name and the account is the caller's to pass.
//!   An account with two recipes has neither.
//! - An account group is a `remainingAccounts` entry named as the group's
//!   field.
//! - Events and errors are `eventNode`s and `errorNode`s.
//!
//! What Codama has no node for is left out and is in the Hopper IDL: the
//! value an instruction returns, write ranges, compute estimates,
//! policies, and the variant a `OneOf` account is passed as.
//!
//! Names are in Codama's camel case, by its own rule. Where two names of
//! one list would be the same, the later one takes a number. An account
//! with the name of an instruction is `<name>Account`.

extern crate alloc;

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

use crate::anchor_idl::{fixed_type_width, generic_inner, parse_array_type};
use crate::placement::{AccountPlacement, AddressRecipe, RecipeProgram, RecipeSeed};
use crate::{
    classify_seed, clientgen, seed_hex_bytes, ArgDescriptor, ArgEncoding, Base58Address,
    EventDescriptor, FieldDescriptor, InstructionDescriptor, LayoutManifest, ProgramManifest,
    SeedPart,
};

/// The Codama specification the nodes are written to.
pub const CODAMA_SPEC_VERSION: &str = "1.9.2";

// ---------------------------------------------------------------------------
// JSON
// ---------------------------------------------------------------------------

/// A JSON value, built before it is written so that one node can be laid
/// out by what it holds.
#[derive(Clone, Debug, PartialEq)]
enum Json {
    Bool(bool),
    Number(u64),
    Text(String),
    List(Vec<Json>),
    Object(Vec<(&'static str, Json)>),
}

/// The widest an object may be and still be written on one line.
const ONE_LINE: usize = 96;

impl Json {
    fn text(value: &str) -> Json {
        Json::Text(value.to_string())
    }

    /// The value on one line.
    fn line(&self, out: &mut String) {
        match self {
            Json::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
            Json::Number(value) => out.push_str(&value.to_string()),
            Json::Text(value) => quote(value, out),
            Json::List(items) => {
                out.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push_str(", ");
                    }
                    item.line(out);
                }
                out.push(']');
            }
            Json::Object(fields) => {
                out.push_str("{ ");
                for (index, (key, value)) in fields.iter().enumerate() {
                    if index > 0 {
                        out.push_str(", ");
                    }
                    quote(key, out);
                    out.push_str(": ");
                    value.line(out);
                }
                out.push_str(" }");
            }
        }
    }

    /// Whether a list with something in it is anywhere inside.
    fn holds_a_list(&self) -> bool {
        match self {
            Json::List(items) => !items.is_empty(),
            Json::Object(fields) => fields.iter().any(|(_, value)| value.holds_a_list()),
            _ => false,
        }
    }

    /// The value at `depth`, on one line when it is short and holds no
    /// list, and one member to a line otherwise.
    fn write(&self, out: &mut String, depth: usize) {
        let mut line = String::new();
        self.line(&mut line);
        if !self.holds_a_list() && line.len() <= ONE_LINE {
            out.push_str(&line);
            return;
        }
        let indent = |out: &mut String, depth: usize| {
            for _ in 0..depth {
                out.push_str("  ");
            }
        };
        match self {
            Json::List(items) => {
                out.push_str("[\n");
                for (index, item) in items.iter().enumerate() {
                    indent(out, depth + 1);
                    item.write(out, depth + 1);
                    out.push_str(if index + 1 < items.len() { ",\n" } else { "\n" });
                }
                indent(out, depth);
                out.push(']');
            }
            Json::Object(fields) => {
                out.push_str("{\n");
                for (index, (key, value)) in fields.iter().enumerate() {
                    indent(out, depth + 1);
                    quote(key, out);
                    out.push_str(": ");
                    value.write(out, depth + 1);
                    out.push_str(if index + 1 < fields.len() {
                        ",\n"
                    } else {
                        "\n"
                    });
                }
                indent(out, depth);
                out.push('}');
            }
            _ => out.push_str(&line),
        }
    }
}

fn quote(value: &str, out: &mut String) {
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// A node of `kind` with `fields` after it.
fn node(kind: &'static str, fields: Vec<(&'static str, Json)>) -> Json {
    let mut all = vec![("kind", Json::text(kind))];
    all.extend(fields);
    Json::Object(all)
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::new();
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

// ---------------------------------------------------------------------------
// Names
// ---------------------------------------------------------------------------

/// Whether Codama reads `name` as words in capitals with underscores
/// between them: `VAULT_SEED`.
fn is_screaming_snake(name: &str) -> bool {
    let mut parts = name.split('_');
    let Some(first) = parts.next() else {
        return false;
    };
    let capitals = |part: &str| {
        part.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    };
    if !first.starts_with(|c: char| c.is_ascii_uppercase()) || !capitals(first) {
        return false;
    }
    let mut more = 0;
    for part in parts {
        if part.is_empty() || !capitals(part) {
            return false;
        }
        more += 1;
    }
    more > 0
}

/// `name` in camel case, by the rule Codama's own `camelCase` follows, so
/// that the library reads a name back as it was written. A capital starts
/// a word unless the whole name is in capitals, and so does whatever comes
/// after a character that is neither a letter nor a digit.
pub(crate) fn camel(name: &str) -> String {
    let screaming = is_screaming_snake(name);
    let mut out = String::new();
    let mut starts = true;
    for c in name.chars() {
        if !c.is_ascii_alphanumeric() {
            starts = true;
            continue;
        }
        if !screaming && c.is_ascii_uppercase() {
            starts = true;
        }
        if starts && !out.is_empty() {
            out.push(c.to_ascii_uppercase());
        } else {
            out.push(c.to_ascii_lowercase());
        }
        starts = false;
    }
    out
}

/// `wanted`, or the first of `wanted` with `tail` and then a number after
/// it that is none of `taken`. The name is added to `taken`.
fn free_name(wanted: &str, tail: &str, taken: &mut Vec<String>) -> String {
    let mut name = wanted.to_string();
    let mut round = 1u32;
    while taken.contains(&name) {
        round += 1;
        name = match (tail.is_empty(), round) {
            (false, 2) => format!("{wanted}{tail}"),
            (false, _) => format!("{wanted}{tail}{}", round - 1),
            (true, _) => format!("{wanted}{round}"),
        };
    }
    taken.push(name.clone());
    name
}

/// The names of `items` in camel case, each one once.
fn names_of<T>(items: &[T], name: impl Fn(&T) -> &str, taken: &mut Vec<String>) -> Vec<String> {
    items
        .iter()
        .map(|item| free_name(&camel(name(item)), "", taken))
        .collect()
}

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

fn number(format: &'static str, big_endian: bool) -> Json {
    node(
        "numberTypeNode",
        vec![
            ("format", Json::text(format)),
            ("endian", Json::text(if big_endian { "be" } else { "le" })),
        ],
    )
}

fn bytes_type() -> Json {
    node("bytesTypeNode", vec![])
}

/// `size` bytes a client reads as they are.
fn fixed_bytes(size: usize) -> Json {
    node(
        "fixedSizeTypeNode",
        vec![("size", Json::Number(size as u64)), ("type", bytes_type())],
    )
}

/// The integer or float `canonical` spells, as Codama names it.
fn number_format(canonical: &str) -> Option<&'static str> {
    Some(match canonical {
        "u8" | "WireU8" => "u8",
        "i8" | "WireI8" => "i8",
        "u16" | "WireU16" => "u16",
        "i16" | "WireI16" => "i16",
        "u32" | "WireU32" => "u32",
        "i32" | "WireI32" => "i32",
        "u64" | "WireU64" => "u64",
        "i64" | "WireI64" => "i64",
        "u128" | "WireU128" => "u128",
        "i128" | "WireI128" => "i128",
        "f32" => "f32",
        "f64" => "f64",
        _ => return None,
    })
}

/// The type of a value spelled `canonical` that is `size` bytes on the
/// wire. A spelling that says nothing a client can use, or one whose width
/// is not `size`, is `size` plain bytes: the width is always right.
fn type_of(canonical: &str, size: usize) -> Json {
    let canonical = canonical.trim();
    if fixed_type_width(canonical) == Some(size) {
        if let Some(format) = number_format(canonical) {
            return number(format, false);
        }
        match canonical {
            "bool" | "WireBool" => {
                return node("booleanTypeNode", vec![("size", number("u8", false))]);
            }
            "Pubkey" | "Address" | "pubkey" | "UntypedAddress" => {
                return node("publicKeyTypeNode", vec![]);
            }
            _ if generic_inner(canonical, "TypedAddress").is_some() => {
                return node("publicKeyTypeNode", vec![]);
            }
            _ => {}
        }
    }
    if let Some((element, _)) = parse_array_type(canonical) {
        let element = element.trim();
        match fixed_type_width(element) {
            Some(width) if width > 1 && size.is_multiple_of(width) => {
                return node(
                    "arrayTypeNode",
                    vec![
                        ("item", type_of(element, width)),
                        (
                            "count",
                            node(
                                "fixedCountNode",
                                vec![("value", Json::Number((size / width) as u64))],
                            ),
                        ),
                    ],
                );
            }
            _ => {}
        }
    }
    fixed_bytes(size)
}

/// The type of an instruction's argument, or of the value it returns.
fn arg_type(arg: &ArgDescriptor) -> Json {
    match arg.encoding {
        ArgEncoding::Fixed => match arg.optional_value_type() {
            Some(value) => node(
                "optionTypeNode",
                vec![
                    ("fixed", Json::Bool(true)),
                    (
                        "item",
                        type_of(value, usize::from(arg.size).saturating_sub(1)),
                    ),
                    ("prefix", number("u8", false)),
                ],
            ),
            None => type_of(arg.value_type(), usize::from(arg.size)),
        },
        ArgEncoding::BoundedString { .. } => node(
            "sizePrefixTypeNode",
            vec![
                (
                    "type",
                    node("stringTypeNode", vec![("encoding", Json::text("utf8"))]),
                ),
                ("prefix", number("u16", false)),
            ],
        ),
        ArgEncoding::BoundedVec { element_size, .. } => node(
            "arrayTypeNode",
            vec![
                (
                    "item",
                    type_of(arg.element_type().unwrap_or(""), usize::from(element_size)),
                ),
                (
                    "count",
                    node("prefixedCountNode", vec![("prefix", number("u16", false))]),
                ),
            ],
        ),
        ArgEncoding::Rest => bytes_type(),
    }
}

fn number_value(value: u64) -> Json {
    node("numberValueNode", vec![("number", Json::Number(value))])
}

fn bytes_value(bytes: &[u8]) -> Json {
    node(
        "bytesValueNode",
        vec![
            ("data", Json::Text(hex(bytes))),
            ("encoding", Json::text("base16")),
        ],
    )
}

/// A field of a struct. One with a default is written by an encoder and
/// never asked for.
fn struct_field(name: &str, ty: Json, default: Option<Json>) -> Json {
    let mut fields = vec![("name", Json::text(name))];
    if default.is_some() {
        fields.push(("defaultValueStrategy", Json::text("omitted")));
    }
    fields.push(("type", ty));
    if let Some(value) = default {
        fields.push(("defaultValue", value));
    }
    node("structFieldTypeNode", fields)
}

fn field_discriminator(name: &str, offset: usize) -> Json {
    node(
        "fieldDiscriminatorNode",
        vec![
            ("name", Json::text(name)),
            ("offset", Json::Number(offset as u64)),
        ],
    )
}

/// The fields of a body, in the order of their bytes, with the bytes no
/// field names between them as padding. `names` holds the name of each
/// field, `first` is where the body starts and `shift` what a field's
/// offset is counted from. `constant` is a byte the layout fixes, as its
/// place and its value: the field there takes the value as its default,
/// so an encoder writes it and never asks for it. `None` when two fields
/// share a byte: a struct has no way to say so.
fn body_fields(
    fields: &[FieldDescriptor],
    names: &[String],
    first: usize,
    shift: usize,
    end: Option<usize>,
    constant: Option<(usize, u8)>,
    taken: &mut Vec<String>,
) -> Option<Vec<Json>> {
    let mut order: Vec<(&FieldDescriptor, &String)> = fields.iter().zip(names).collect();
    order.sort_by_key(|(field, _)| field.offset);

    let mut out = Vec::new();
    let mut at = first;
    for (field, name) in order {
        let offset = usize::from(field.offset) + shift;
        if offset < at {
            return None;
        }
        if offset > at {
            let name = free_name("padding", "", taken);
            out.push(struct_field(&name, fixed_bytes(offset - at), None));
        }
        let size = usize::from(field.size);
        let default = constant
            .filter(|(place, _)| *place == offset && size == 1)
            .map(|(_, value)| number_value(u64::from(value)));
        out.push(struct_field(
            name,
            type_of(field.value_type(), size),
            default,
        ));
        at = offset + size;
    }
    match end {
        Some(end) if end > at => {
            let name = free_name("padding", "", taken);
            out.push(struct_field(&name, fixed_bytes(end - at), None));
        }
        _ => {}
    }
    Some(out)
}

// ---------------------------------------------------------------------------
// Accounts and events
// ---------------------------------------------------------------------------

fn account_node(layout: &LayoutManifest, name: &str) -> Json {
    // The names of the layout's own fields come first, so one called
    // `version` keeps its name and the header's takes a number.
    let mut taken = Vec::new();
    let names = names_of(layout.fields, |f| f.name, &mut taken);
    let headered = layout.is_headered();
    let mut head = Vec::new();
    let mut discriminators = Vec::new();

    let bare = layout.has_tag0();
    if !bare {
        let disc = free_name("discriminator", "", &mut taken);
        head.push(struct_field(
            &disc,
            number("u8", false),
            Some(number_value(u64::from(layout.initial_tag()))),
        ));
        discriminators.push(field_discriminator(&disc, 0));
    }
    let first = if bare {
        // Nothing leads the fields. The exact size tells the account,
        // and a layout that stores its seeds closes with a constant.
        discriminators.push(node(
            "sizeDiscriminatorNode",
            vec![("size", Json::Number(layout.total_size as u64))],
        ));
        if let Some(tag) = layout.final_tag() {
            discriminators.push(node(
                "constantDiscriminatorNode",
                vec![
                    ("offset", Json::Number(layout.total_size as u64 - 1)),
                    (
                        "constant",
                        node(
                            "constantValueNode",
                            vec![
                                ("type", number("u8", false)),
                                ("value", number_value(u64::from(tag))),
                            ],
                        ),
                    ),
                ],
            ));
        }
        0
    } else if headered {
        let version = free_name(
            if layout.has_packed_epoch() {
                "versionAndEpoch"
            } else {
                "version"
            },
            "",
            &mut taken,
        );
        let flags = free_name("flags", "", &mut taken);
        let layout_id = free_name("layoutId", "", &mut taken);
        let epoch = free_name("schemaEpoch", "", &mut taken);
        if !layout.has_tag9() {
            head.push(struct_field(
                &version,
                number("u8", false),
                Some(number_value(u64::from(layout.initial_version_byte()))),
            ));
        }
        let short = layout.has_short_header();
        let word = if short { &epoch } else { &flags };
        let width = if layout.has_epoch8() { "u8" } else { "u16" };
        if !layout.has_tag9() && !layout.has_packed_epoch() {
            head.push(struct_field(word, number(width, false), None));
        }
        head.push(struct_field(
            &layout_id,
            fixed_bytes(layout.layout_id.len()),
            Some(bytes_value(&layout.layout_id)),
        ));
        if !short {
            head.push(struct_field(&epoch, number("u32", false), None));
        }
        if !layout.has_tag9() {
            discriminators.push(field_discriminator(&version, 1));
        }
        discriminators.push(field_discriminator(&layout_id, layout.layout_id_offset()));
        layout.header_len()
    } else {
        if !layout.has_dynamic_tail {
            discriminators.push(node(
                "sizeDiscriminatorNode",
                vec![("size", Json::Number(layout.total_size as u64))],
            ));
        }
        1
    };

    let end = (layout.total_size >= first).then_some(layout.total_size);
    let known = layout.fields.len() == layout.field_count;
    // The byte that closes a layout with no header is one of its rows.
    let closing = layout
        .final_tag()
        .map(|tag| (layout.total_size.saturating_sub(1), tag));
    let body = known
        .then(|| body_fields(layout.fields, &names, first, 0, end, closing, &mut taken))
        .flatten();
    let mut fields = head;
    match body {
        Some(body) => fields.extend(body),
        None => {
            if layout.total_size > first {
                let name = free_name("body", "", &mut taken);
                fields.push(struct_field(
                    &name,
                    fixed_bytes(layout.total_size - first),
                    None,
                ));
            }
        }
    }
    if layout.has_dynamic_tail {
        let name = free_name("tail", "", &mut taken);
        fields.push(struct_field(&name, bytes_type(), None));
    }

    let mut out = vec![("name", Json::text(name))];
    if !layout.has_dynamic_tail {
        out.push(("size", Json::Number(layout.total_size as u64)));
    }
    out.push((
        "data",
        node("structTypeNode", vec![("fields", Json::List(fields))]),
    ));
    out.push(("discriminators", Json::List(discriminators)));
    node("accountNode", out)
}

/// Whether the fields of `layout` can be written one after another.
fn layout_is_sequential(layout: &LayoutManifest) -> bool {
    let first = layout.header_len();
    let mut taken = Vec::new();
    let names = names_of(layout.fields, |f| f.name, &mut taken);
    body_fields(layout.fields, &names, first, 0, None, None, &mut taken).is_some()
}

fn event_node(event: &EventDescriptor, name: &str) -> Json {
    let mut taken = Vec::new();
    let names = names_of(event.fields, |f| f.name, &mut taken);
    let disc = free_name("discriminator", "", &mut taken);
    let mut fields = vec![struct_field(
        &disc,
        number("u8", false),
        Some(number_value(u64::from(event.tag))),
    )];
    // An event's fields are counted from the byte after its tag.
    let body: usize = event.fields.iter().map(|f| usize::from(f.size)).sum();
    match body_fields(event.fields, &names, 1, 1, None, None, &mut taken) {
        Some(body) => fields.extend(body),
        None => {
            let name = free_name("body", "", &mut taken);
            fields.push(struct_field(&name, fixed_bytes(body), None));
        }
    }
    node(
        "eventNode",
        vec![
            ("name", Json::text(name)),
            (
                "data",
                node("structTypeNode", vec![("fields", Json::List(fields))]),
            ),
            (
                "discriminators",
                Json::List(vec![field_discriminator(&disc, 0)]),
            ),
        ],
    )
}

// ---------------------------------------------------------------------------
// Addresses
// ---------------------------------------------------------------------------

/// One seed of a derived address.
#[derive(Clone, Debug, PartialEq)]
enum Seed {
    /// Bytes the manifest holds.
    Bytes(Vec<u8>),
    /// The 32 bytes of an address the manifest holds.
    Address([u8; 32]),
    /// The address of the instruction's account of this name.
    Account(String),
    /// An integer argument of this name, as Codama spells the integer.
    Argument {
        name: String,
        format: &'static str,
        big_endian: bool,
    },
}

/// The program an address is derived under.
#[derive(Clone, Debug, PartialEq)]
enum PdaProgram {
    /// The program itself.
    Own,
    /// The program at this address.
    Address([u8; 32]),
    /// The program passed as the instruction's account of this name.
    Account(String),
}

/// A program-derived address the program's instructions use.
#[derive(Clone, Debug, PartialEq)]
struct Pda {
    name: String,
    program: PdaProgram,
    seeds: Vec<Seed>,
}

fn public_key_value(address: [u8; 32]) -> Json {
    node(
        "publicKeyValueNode",
        vec![("publicKey", Json::Text(Base58Address(address).to_string()))],
    )
}

impl Pda {
    fn node(&self) -> Json {
        let seeds = self
            .seeds
            .iter()
            .map(|seed| match seed {
                Seed::Bytes(bytes) => node(
                    "constantPdaSeedNode",
                    vec![("type", bytes_type()), ("value", bytes_value(bytes))],
                ),
                Seed::Address(address) => node(
                    "constantPdaSeedNode",
                    vec![
                        ("type", node("publicKeyTypeNode", vec![])),
                        ("value", public_key_value(*address)),
                    ],
                ),
                Seed::Account(name) => node(
                    "variablePdaSeedNode",
                    vec![
                        ("name", Json::text(name)),
                        ("type", node("publicKeyTypeNode", vec![])),
                    ],
                ),
                Seed::Argument {
                    name,
                    format,
                    big_endian,
                } => node(
                    "variablePdaSeedNode",
                    vec![
                        ("name", Json::text(name)),
                        ("type", number(format, *big_endian)),
                    ],
                ),
            })
            .collect();
        // A program passed as an account is named where the address is
        // used, in the account's default. Only a fixed one is said here.
        let mut fields = vec![("name", Json::text(&self.name))];
        if let PdaProgram::Address(address) = &self.program {
            fields.push(("programId", Json::Text(Base58Address(*address).to_string())));
        }
        fields.push(("seeds", Json::List(seeds)));
        node("pdaNode", fields)
    }
}

/// What the recipe for `recipe.account` derives, with each account and
/// argument under the name the instruction node gives it. A recipe that
/// names something the instruction does not have, or seeds that have no
/// address, gives nothing and the account is the caller's to pass.
fn recipe_seeds(
    ix: &InstructionDescriptor,
    recipe: &AddressRecipe<'_>,
    accounts: &[String],
    arguments: &[String],
) -> Option<(PdaProgram, Vec<Seed>)> {
    let account = |name: &str| {
        let at = ix.accounts.iter().position(|a| a.name == name)?;
        accounts.get(at).cloned()
    };
    let program = match recipe.program {
        RecipeProgram::Executing => PdaProgram::Own,
        RecipeProgram::Address(address) => PdaProgram::Address(address),
        RecipeProgram::Account(name) => PdaProgram::Account(account(name)?),
    };
    if recipe.seeds.len() > 15 {
        return None;
    }
    let mut seeds = Vec::new();
    for seed in recipe.seeds {
        seeds.push(match *seed {
            RecipeSeed::Bytes(bytes) if bytes.len() <= 32 => Seed::Bytes(bytes.to_vec()),
            RecipeSeed::Bytes(_) => return None,
            RecipeSeed::Address(address) => Seed::Address(address),
            RecipeSeed::Account(name) => Seed::Account(account(name)?),
            RecipeSeed::Integer {
                argument,
                bits,
                signed,
                big_endian,
            } => {
                let format = match (bits, signed) {
                    (8, false) => "u8",
                    (8, true) => "i8",
                    (16, false) => "u16",
                    (16, true) => "i16",
                    (32, false) => "u32",
                    (32, true) => "i32",
                    (64, false) => "u64",
                    (64, true) => "i64",
                    (128, false) => "u128",
                    (128, true) => "i128",
                    _ => return None,
                };
                // The seed is the argument's own bytes, so the argument is
                // that integer.
                let arg = ix.args.get(argument)?;
                if number_format(arg.value_type()) != Some(format) {
                    return None;
                }
                Seed::Argument {
                    name: arguments.get(argument)?.clone(),
                    format,
                    big_endian,
                }
            }
        });
    }
    Some((program, seeds))
}

/// The seeds of the derived account at `index` of `ix`, with each account
/// and argument under the name the instruction node gives it.
fn seeds_of(
    ix: &InstructionDescriptor,
    index: usize,
    accounts: &[String],
    arguments: &[String],
) -> Option<Vec<Seed>> {
    let entry = ix.accounts.get(index)?;
    let mut seeds = Vec::new();
    for seed in entry.seeds {
        seeds.push(match classify_seed(seed) {
            SeedPart::Literal(text) => Seed::Bytes(text.as_bytes().to_vec()),
            SeedPart::Bytes(digits) => Seed::Bytes(seed_hex_bytes(digits).collect()),
            SeedPart::Account(name) => {
                let at = ix.accounts.iter().position(|a| a.name == name)?;
                Seed::Account(accounts.get(at)?.clone())
            }
            SeedPart::Arg(_) => {
                let integer = clientgen::integer_seed(ix, seed)?;
                let at = ix.args.iter().position(|a| a.name == integer.arg.name)?;
                Seed::Argument {
                    name: arguments.get(at)?.clone(),
                    format: number_format(integer.kind)?,
                    big_endian: integer.big_endian,
                }
            }
            SeedPart::Unknown(_) => return None,
        });
    }
    Some(seeds)
}

/// The name of the address with `seeds` under `program` among `pdas`, added
/// when it is not there. The first address an account name is used for has that name. A
/// second one, with other seeds, has the instruction's name before it.
fn pda_name(
    pdas: &mut Vec<Pda>,
    account: &str,
    instruction: &str,
    program: PdaProgram,
    seeds: Vec<Seed>,
) -> String {
    if let Some(pda) = pdas
        .iter()
        .find(|pda| pda.program == program && pda.seeds == seeds)
    {
        return pda.name.clone();
    }
    let mut taken: Vec<String> = pdas.iter().map(|pda| pda.name.clone()).collect();
    let name = if taken.iter().any(|name| name == account) {
        let mut joined = String::from(instruction);
        let mut chars = account.chars();
        if let Some(first) = chars.next() {
            joined.push(first.to_ascii_uppercase());
            joined.push_str(chars.as_str());
        }
        free_name(&joined, "", &mut taken)
    } else {
        account.to_string()
    };
    pdas.push(Pda {
        name: name.clone(),
        program,
        seeds,
    });
    name
}

// ---------------------------------------------------------------------------
// Instructions
// ---------------------------------------------------------------------------

fn instruction_node(
    program: &ProgramManifest,
    ix: &InstructionDescriptor,
    name: &str,
    pdas: &mut Vec<Pda>,
) -> Json {
    // Accounts, arguments and groups are all members of what a generated
    // client takes, so they are named from one list: accounts first.
    let mut taken = Vec::new();
    let account_names = names_of(ix.accounts, |a| a.name, &mut taken);
    let argument_names: Vec<String> = ix
        .args
        .iter()
        .map(|arg| free_name(&camel(arg.name), "Arg", &mut taken))
        .collect();
    let context = program.instruction_context(ix);
    let optional: Vec<bool> = ix
        .accounts
        .iter()
        .map(|account| {
            context
                .and_then(|ctx| ctx.accounts.iter().find(|a| a.name == account.name))
                .is_some_and(|a| a.optional)
        })
        .collect();

    let mut accounts = Vec::new();
    for (index, (account, account_name)) in ix.accounts.iter().zip(&account_names).enumerate() {
        let variants = clientgen::account_asked_variants(program, ix, account);
        let signer = if variants.iter().any(|v| v.signer) && !variants.iter().all(|v| v.signer) {
            Json::text("either")
        } else {
            Json::Bool(account.signer)
        };
        let mut fields = vec![
            ("name", Json::text(account_name)),
            (
                "isWritable",
                Json::Bool(ix.effective_writable(index, account.writable)),
            ),
            ("isSigner", signer),
        ];
        // A client fills a default in whenever the account is not passed,
        // so an optional account has none: leaving it out says it is
        // absent, as in every other client.
        let placement = program.account_placement(ix, index);
        if optional[index] {
            fields.push(("isOptional", Json::Bool(true)));
            if let AccountPlacement::Fixed(address) = placement {
                fields.push((
                    "docs",
                    Json::List(vec![Json::Text(format!(
                        "When it is passed, it is the account at {}.",
                        Base58Address(address)
                    ))]),
                ));
            }
        }
        // The row says where the account is. Where it places nothing, a
        // recipe of the manifest may. The address is written wherever its
        // seeds can be read, also where a builder would ask for the
        // account, so a caller can still find it by name.
        let by_row = ix.account_placement(index) == AccountPlacement::Derived;
        let derived = match placement {
            AccountPlacement::Derived if by_row => {
                seeds_of(ix, index, &account_names, &argument_names)
                    .map(|seeds| (PdaProgram::Own, seeds))
            }
            AccountPlacement::Asked | AccountPlacement::Derived => {
                let mut recipes = program.address_recipes.iter().filter(|recipe| {
                    recipe.instruction == ix.name && recipe.account == account.name
                });
                match (recipes.next(), recipes.next()) {
                    (Some(recipe), None) => {
                        recipe_seeds(ix, recipe, &account_names, &argument_names)
                    }
                    // No recipe, or two that say different things about
                    // where the account is.
                    _ => None,
                }
            }
            _ => None,
        };
        // A recipe is the account's default where every builder follows
        // it, which is where the manifest says the account is derived.
        // One no builder follows is still an address: two recipes that
        // seed each other have no first one to find, and Codama refuses
        // a whole program whose defaults go round.
        let followed = placement == AccountPlacement::Derived;
        let default = match placement {
            AccountPlacement::Fixed(_) | AccountPlacement::Program if optional[index] => None,
            AccountPlacement::Fixed(address) => Some(public_key_value(address)),
            AccountPlacement::Program => Some(node("programIdValueNode", vec![])),
            AccountPlacement::Asked | AccountPlacement::Derived => {
                derived.and_then(|(under, seeds)| {
                    // Codama derives nothing from an account that may be
                    // left out, so the address is in `pdas` for a caller
                    // to find and the account has no default.
                    let may_be_absent = |name: &String| {
                        account_names
                            .iter()
                            .position(|account| account == name)
                            .is_some_and(|at| optional[at])
                    };
                    let asks_optional = optional[index]
                        || seeds.iter().any(|seed| match seed {
                            Seed::Account(seed) => may_be_absent(seed),
                            _ => false,
                        })
                        || matches!(&under, PdaProgram::Account(name) if may_be_absent(name));
                    let values = seeds
                        .iter()
                        .filter_map(|seed| match seed {
                            Seed::Bytes(_) | Seed::Address(_) => None,
                            Seed::Account(seed) => Some(node(
                                "pdaSeedValueNode",
                                vec![
                                    ("name", Json::text(seed)),
                                    (
                                        "value",
                                        node("accountValueNode", vec![("name", Json::text(seed))]),
                                    ),
                                ],
                            )),
                            Seed::Argument { name, .. } => Some(node(
                                "pdaSeedValueNode",
                                vec![
                                    ("name", Json::text(name)),
                                    (
                                        "value",
                                        node("argumentValueNode", vec![("name", Json::text(name))]),
                                    ),
                                ],
                            )),
                        })
                        .collect();
                    let passed_program = match &under {
                        PdaProgram::Account(name) => Some(name.clone()),
                        _ => None,
                    };
                    let pda = pda_name(pdas, account_name, name, under, seeds);
                    (followed && !asks_optional).then(|| {
                        let mut fields = vec![
                            ("pda", node("pdaLinkNode", vec![("name", Json::Text(pda))])),
                            ("seeds", Json::List(values)),
                        ];
                        if let Some(program) = passed_program {
                            fields.push((
                                "programId",
                                node("accountValueNode", vec![("name", Json::Text(program))]),
                            ));
                        }
                        node("pdaValueNode", fields)
                    })
                })
            }
        };
        if let Some(default) = default {
            fields.push(("defaultValue", default));
        }
        accounts.push(node("instructionAccountNode", fields));
    }

    // The discriminator is the first argument, and a client never passes
    // it. A manifest written before the bytes were kept has the one tag.
    let tag = [ix.tag];
    let prefix: &[u8] = if ix.discriminator.is_empty() {
        &tag
    } else {
        ix.discriminator
    };
    let disc = free_name("discriminator", "", &mut taken);
    let (disc_type, disc_value) = match prefix {
        [byte] => (number("u8", false), number_value(u64::from(*byte))),
        bytes => (fixed_bytes(bytes.len()), bytes_value(bytes)),
    };
    let mut arguments = vec![node(
        "instructionArgumentNode",
        vec![
            ("name", Json::text(&disc)),
            ("defaultValueStrategy", Json::text("omitted")),
            ("type", disc_type),
            ("defaultValue", disc_value),
        ],
    )];
    for (arg, arg_name) in ix.args.iter().zip(&argument_names) {
        arguments.push(node(
            "instructionArgumentNode",
            vec![("name", Json::text(arg_name)), ("type", arg_type(arg))],
        ));
    }

    let mut remaining = Vec::new();
    if let Some(rest) = ix.remaining_accounts {
        if rest.groups_are_typed() {
            for group in rest.groups {
                // Whether each account signs: always, never, or in one
                // variant of a choice and not in another.
                let signs: Vec<Option<bool>> = group
                    .accounts
                    .iter()
                    .map(|a| {
                        let variants = clientgen::group_asked_variants(group, a);
                        let some = variants.iter().any(|v| v.signer);
                        let every = variants.iter().all(|v| v.signer);
                        (!some || every).then_some(a.signer)
                    })
                    .collect();
                let all = signs.iter().all(|s| *s == Some(true));
                let any = signs.iter().any(|s| *s != Some(false));
                let per = group.accounts.len();
                // The list is flat and has one flag for all of it, so what
                // is true of each account is said beside its name.
                let listed: Vec<String> = group
                    .accounts
                    .iter()
                    .zip(&signs)
                    .map(|(a, signs)| {
                        let mut notes = Vec::new();
                        if a.writable {
                            notes.push(String::from("writable"));
                        }
                        match signs {
                            Some(true) => notes.push(String::from("signer")),
                            Some(false) => {}
                            None => notes.push(String::from("may sign")),
                        }
                        if let Some(address) = a.address {
                            notes.push(format!("at {}", Base58Address(address)));
                        }
                        if notes.is_empty() {
                            a.name.to_string()
                        } else {
                            format!("{} ({})", a.name, notes.join(", "))
                        }
                    })
                    .collect();
                let count = if group.min == group.max {
                    format!("{} of them", group.max)
                } else {
                    format!("{} to {} of them", group.min, group.max)
                };
                remaining.push(node(
                    "instructionRemainingAccountsNode",
                    vec![
                        ("isOptional", Json::Bool(group.min == 0)),
                        (
                            "isSigner",
                            match (all, any) {
                                (true, _) => Json::Bool(true),
                                (false, true) => Json::text("either"),
                                (false, false) => Json::Bool(false),
                            },
                        ),
                        (
                            "isWritable",
                            Json::Bool(group.accounts.iter().any(|a| a.writable)),
                        ),
                        (
                            "docs",
                            Json::List(vec![Json::Text(format!(
                                "Groups of {per} accounts in this order: {}. {count}.",
                                listed.join(", ")
                            ))]),
                        ),
                        (
                            "value",
                            node(
                                "argumentValueNode",
                                vec![(
                                    "name",
                                    Json::Text(free_name(
                                        &camel(group.name),
                                        "Accounts",
                                        &mut taken,
                                    )),
                                )],
                            ),
                        ),
                    ],
                ));
            }
        }
        if let Some(free) = ix.free_remaining() {
            remaining.push(node(
                "instructionRemainingAccountsNode",
                vec![
                    ("isOptional", Json::Bool(true)),
                    ("isSigner", Json::text("either")),
                    ("isWritable", Json::Bool(true)),
                    (
                        "docs",
                        Json::List(vec![Json::Text(format!(
                            "Up to {free} more accounts. The manifest does not say which of \
                             them the program writes, so each is passed writable."
                        ))]),
                    ),
                    (
                        "value",
                        node(
                            "argumentValueNode",
                            vec![(
                                "name",
                                Json::Text(free_name("remainingAccounts", "", &mut taken)),
                            )],
                        ),
                    ),
                ],
            ));
        }
    }

    let mut out = vec![
        ("name", Json::text(name)),
        ("accounts", Json::List(accounts)),
        ("arguments", Json::List(arguments)),
    ];
    if !remaining.is_empty() {
        out.push(("remainingAccounts", Json::List(remaining)));
    }
    out.push((
        "discriminators",
        Json::List(vec![field_discriminator(&disc, 0)]),
    ));
    node("instructionNode", out)
}

// ---------------------------------------------------------------------------
// The root
// ---------------------------------------------------------------------------

/// Why a manifest has no Codama IDL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CodamaIdlError {
    /// The program's address is not a 32-byte key in base58.
    ProgramAddress {
        /// The address given.
        address: String,
    },
    /// The program's version is not three numbers with dots between them,
    /// which is all Codama takes.
    ProgramVersion {
        /// The version in the manifest.
        version: String,
    },
    /// Two fields of a layout share a byte. A Codama struct is one field
    /// after another.
    OverlappingFields {
        /// The layout.
        layout: String,
    },
}

impl fmt::Display for CodamaIdlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CodamaIdlError::ProgramAddress { address } => write!(
                f,
                "the program address `{address}` is not a 32-byte base58 public key"
            ),
            CodamaIdlError::ProgramVersion { version } => write!(
                f,
                "the program version `{version}` is not of the form 1.2.3, which Codama requires"
            ),
            CodamaIdlError::OverlappingFields { layout } => write!(
                f,
                "two fields of layout `{layout}` share a byte, and a Codama struct cannot say so"
            ),
        }
    }
}

/// Whether `version` is three numbers with dots between them.
fn is_three_numbers(version: &str) -> bool {
    let mut parts = 0;
    for part in version.split('.') {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        parts += 1;
    }
    parts == 3
}

/// A manifest as a Codama IDL: a root node with the one program in it.
///
/// `address` is the program's address in base58. The manifest does not
/// hold it, since one program is built for many clusters.
#[derive(Clone, Copy)]
pub struct CodamaIdl<'a> {
    /// The manifest to write.
    pub manifest: &'a ProgramManifest,
    /// The program's address, in base58.
    pub address: &'a str,
}

impl CodamaIdl<'_> {
    /// Whether everything [`Display`](fmt::Display) writes is true of the
    /// program. A tool checks this before it publishes the IDL.
    pub fn validate(&self) -> Result<(), CodamaIdlError> {
        if !crate::anchor_idl::is_base58_pubkey(self.address) {
            return Err(CodamaIdlError::ProgramAddress {
                address: self.address.to_string(),
            });
        }
        if !is_three_numbers(self.manifest.version) {
            return Err(CodamaIdlError::ProgramVersion {
                version: self.manifest.version.to_string(),
            });
        }
        for layout in self.manifest.layouts {
            if layout.fields.len() == layout.field_count && !layout_is_sequential(layout) {
                return Err(CodamaIdlError::OverlappingFields {
                    layout: layout.name.to_string(),
                });
            }
        }
        Ok(())
    }

    fn root(&self) -> Json {
        let program = self.manifest;
        let mut pdas = Vec::new();

        // An instruction keeps its name. An account with the name of one
        // is written as `<name>Account`: a rendered client exports the
        // discriminator of each under its name, and one name cannot be
        // exported twice.
        let mut taken = Vec::new();
        let instruction_names = names_of(program.instructions, |i| i.name, &mut taken);
        let account_names: Vec<String> = program
            .layouts
            .iter()
            .map(|layout| free_name(&camel(layout.name), "Account", &mut taken))
            .collect();
        let accounts: Vec<Json> = program
            .layouts
            .iter()
            .zip(&account_names)
            .map(|(layout, name)| account_node(layout, name))
            .collect();
        let instructions: Vec<Json> = program
            .instructions
            .iter()
            .zip(&instruction_names)
            .map(|(ix, name)| instruction_node(program, ix, name, &mut pdas))
            .collect();
        let events: Vec<Json> = {
            let mut taken = Vec::new();
            let names = names_of(program.events, |e| e.name, &mut taken);
            program
                .events
                .iter()
                .zip(&names)
                .map(|(event, name)| event_node(event, name))
                .collect()
        };
        let errors: Vec<Json> = {
            let mut taken = Vec::new();
            let names = names_of(program.errors, |e| e.name, &mut taken);
            program
                .errors
                .iter()
                .zip(&names)
                .map(|(error, name)| {
                    let message = match (error.doc.is_empty(), error.invariant.is_empty()) {
                        (false, _) => error.doc.to_string(),
                        (true, false) => format!("invariant `{}` failed", error.invariant),
                        (true, true) => error.name.to_string(),
                    };
                    node(
                        "errorNode",
                        vec![
                            ("name", Json::text(name)),
                            ("code", Json::Number(u64::from(error.code))),
                            ("message", Json::Text(message)),
                        ],
                    )
                })
                .collect()
        };

        let mut fields = vec![
            ("name", Json::Text(camel(program.name))),
            ("publicKey", Json::text(self.address)),
            ("version", Json::text(program.version)),
        ];
        if !program.description.is_empty() {
            fields.push(("docs", Json::List(vec![Json::text(program.description)])));
        }
        fields.push(("accounts", Json::List(accounts)));
        fields.push(("instructions", Json::List(instructions)));
        fields.push(("definedTypes", Json::List(Vec::new())));
        fields.push(("pdas", Json::List(pdas.iter().map(Pda::node).collect())));
        fields.push(("events", Json::List(events)));
        fields.push(("errors", Json::List(errors)));

        node(
            "rootNode",
            vec![
                ("standard", Json::text("codama")),
                ("version", Json::text(CODAMA_SPEC_VERSION)),
                ("program", node("programNode", fields)),
                ("additionalPrograms", Json::List(Vec::new())),
            ],
        )
    }
}

impl fmt::Display for CodamaIdl<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut out = String::new();
        self.root().write(&mut out, 0);
        f.write_str(&out)
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use crate::accounts::{AccountLifecycle, ContextAccountDescriptor, ContextDescriptor};
    use crate::{AccountEntry, ArgKind, FieldIntent};
    use std::string::ToString;

    const PROGRAM: &str = "11111111111111111111111111111111";

    #[test]
    fn a_name_is_in_camel_case_as_codama_writes_it() {
        for (name, wanted) in [
            ("amount", "amount"),
            ("mint_a", "mintA"),
            ("Pledge", "pledge"),
            ("HopperHeader", "hopperHeader"),
            ("layoutId", "layoutId"),
            ("VAULT_SEED", "vaultSeed"),
            ("ABC", "aBC"),
            ("name_by_hand", "nameByHand"),
            ("u8_value", "u8Value"),
            ("hopper-escrow", "hopperEscrow"),
            ("V2Vault", "v2Vault"),
            ("__reserved", "reserved"),
        ] {
            assert_eq!(camel(name), wanted, "{name}");
        }
    }

    #[test]
    fn a_taken_name_takes_a_number_or_its_tail() {
        let mut taken = vec!["amount".to_string()];
        assert_eq!(free_name("amount", "Arg", &mut taken), "amountArg");
        assert_eq!(free_name("amount", "Arg", &mut taken), "amountArg2");
        assert_eq!(free_name("padding", "", &mut taken), "padding");
        assert_eq!(free_name("padding", "", &mut taken), "padding2");
        assert_eq!(free_name("padding", "", &mut taken), "padding3");
    }

    fn line(json: &Json) -> String {
        let mut out = String::new();
        json.line(&mut out);
        out
    }

    #[test]
    fn a_spelling_is_typed_by_what_it_is_and_how_wide_it_is() {
        assert_eq!(
            line(&type_of("WireU64", 8)),
            r#"{ "kind": "numberTypeNode", "format": "u64", "endian": "le" }"#
        );
        assert_eq!(
            line(&type_of("Address", 32)),
            r#"{ "kind": "publicKeyTypeNode" }"#
        );
        assert_eq!(
            line(&type_of("TypedAddress<Mint>", 32)),
            r#"{ "kind": "publicKeyTypeNode" }"#
        );
        // A name that is a constant leaves the length to the size.
        assert_eq!(
            line(&type_of("[u8;NAME_MAX]", 30)),
            r#"{ "kind": "fixedSizeTypeNode", "size": 30, "type": { "kind": "bytesTypeNode" } }"#
        );
        assert!(line(&type_of("[WireU64; 4]", 32)).starts_with(
            r#"{ "kind": "arrayTypeNode", "item": { "kind": "numberTypeNode", "format": "u64""#
        ));
        // Codama has no integer of 32 bytes, and a width that is not the
        // spelling's is never guessed at.
        assert_eq!(line(&type_of("WireU256", 32)), line(&fixed_bytes(32)));
        assert_eq!(line(&type_of("u64", 12)), line(&fixed_bytes(12)));
        assert_eq!(line(&type_of("Stamp", 12)), line(&fixed_bytes(12)));
    }

    fn arg(
        name: &'static str,
        ty: &'static str,
        size: u16,
        encoding: ArgEncoding,
    ) -> ArgDescriptor {
        ArgDescriptor {
            name,
            canonical_type: ty,
            size,
            encoding,
            kind: ArgKind::Undeclared,
        }
    }

    #[test]
    fn an_argument_is_typed_by_its_encoding() {
        let text = arg(
            "name",
            "&str",
            65535,
            ArgEncoding::BoundedString { max_len: 65533 },
        );
        assert!(line(&arg_type(&text)).starts_with(
            r#"{ "kind": "sizePrefixTypeNode", "type": { "kind": "stringTypeNode", "encoding": "utf8" }, "prefix": { "kind": "numberTypeNode", "format": "u16""#
        ));
        let every = arg("every", "Option<u64>", 9, ArgEncoding::Fixed);
        assert!(line(&arg_type(&every)).starts_with(
            r#"{ "kind": "optionTypeNode", "fixed": true, "item": { "kind": "numberTypeNode", "format": "u64""#
        ));
        let rest = arg("rest", "&[u8]", 0, ArgEncoding::Rest);
        assert_eq!(line(&arg_type(&rest)), r#"{ "kind": "bytesTypeNode" }"#);
        let list = arg(
            "amounts",
            "BoundedVec<u64,4>",
            34,
            ArgEncoding::BoundedVec {
                max_len: 4,
                element_size: 8,
            },
        );
        let list = line(&arg_type(&list));
        assert!(
            list.contains(r#""item": { "kind": "numberTypeNode", "format": "u64""#),
            "{list}"
        );
        assert!(
            list.contains(r#""count": { "kind": "prefixedCountNode""#),
            "{list}"
        );
    }

    static VAULT_FIELDS: [FieldDescriptor; 3] = [
        FieldDescriptor {
            name: "authority",
            canonical_type: "Address",
            size: 32,
            offset: 16,
            intent: FieldIntent::Custom,
            kind: ArgKind::Undeclared,
        },
        FieldDescriptor {
            name: "version",
            canonical_type: "u8",
            size: 1,
            offset: 48,
            intent: FieldIntent::Custom,
            kind: ArgKind::Undeclared,
        },
        FieldDescriptor {
            name: "balance",
            canonical_type: "WireU64",
            size: 8,
            offset: 52,
            intent: FieldIntent::Custom,
            kind: ArgKind::Undeclared,
        },
    ];

    static LAYOUTS: [LayoutManifest; 1] = [LayoutManifest {
        name: "Vault",
        disc: 7,
        version: 2,
        layout_id: [1, 2, 3, 4, 5, 6, 7, 8],
        total_size: 64,
        has_dynamic_tail: false,
        field_count: 3,
        fields: &VAULT_FIELDS,
    }];

    static ARGS: [ArgDescriptor; 1] = [ArgDescriptor {
        name: "round",
        canonical_type: "u64",
        size: 8,
        encoding: ArgEncoding::Fixed,
        kind: ArgKind::Undeclared,
    }];

    static ACCOUNTS: [AccountEntry; 3] = [
        AccountEntry {
            name: "keeper",
            writable: true,
            signer: true,
            layout_ref: "",
            seeds: &[],
            address: None,
            variants: &[],
        },
        AccountEntry {
            name: "vault",
            writable: true,
            signer: false,
            layout_ref: "Vault",
            seeds: &["b\"vault\"", "keeper", "round.to_be_bytes()"],
            address: None,
            variants: &[],
        },
        AccountEntry {
            name: "system_program",
            writable: false,
            signer: false,
            layout_ref: "",
            seeds: &[],
            address: Some([0; 32]),
            variants: &[],
        },
    ];

    static INSTRUCTIONS: [InstructionDescriptor; 1] = [InstructionDescriptor {
        returns: None,
        name: "open_vault",
        tag: 3,
        discriminator: &[3],
        args: &ARGS,
        accounts: &ACCOUNTS,
        remaining_accounts: None,
        capabilities: &[],
        policy_pack: "",
        receipt_expected: false,
        strict_writes: false,
        write_ranges: &[],
        parametric_write_ranges: &[],
        mutation_complete: false,
        lamport_accounts: &[],
        cu_estimate: 0,
    }];

    fn manifest() -> ProgramManifest {
        ProgramManifest {
            name: "strong_room",
            version: "0.1.0",
            description: "",
            layouts: &LAYOUTS,
            layout_metadata: &[],
            instructions: &INSTRUCTIONS,
            events: &[],
            policies: &[],
            compatibility_pairs: &[],
            tooling_hints: &[],
            contexts: &[],
            errors: &[],
            address_recipes: &[],
        }
    }

    #[test]
    fn a_layout_is_its_header_its_fields_and_the_bytes_between() {
        let out = CodamaIdl {
            manifest: &manifest(),
            address: PROGRAM,
        }
        .to_string();
        for text in [
            r#""kind": "rootNode""#,
            r#""standard": "codama""#,
            r#""name": "strongRoom""#,
            r#""publicKey": "11111111111111111111111111111111""#,
            // The header, with the field called `version` keeping its
            // name and the header's taking a number.
            r#""name": "discriminator""#,
            r#""name": "version2""#,
            r#""name": "layoutId""#,
            r#""data": "0102030405060708""#,
            // Three bytes between `version` and `balance`, and four at
            // the end.
            r#"{ "kind": "fixedSizeTypeNode", "size": 3, "type": { "kind": "bytesTypeNode" } }"#,
            r#"{ "kind": "fixedSizeTypeNode", "size": 4, "type": { "kind": "bytesTypeNode" } }"#,
            r#"{ "kind": "fieldDiscriminatorNode", "name": "layoutId", "offset": 4 }"#,
            r#""size": 64"#,
        ] {
            assert!(out.contains(text), "{text}\n{out}");
        }
    }

    #[test]
    fn an_instruction_has_its_tag_its_accounts_and_where_they_are() {
        let out = CodamaIdl {
            manifest: &manifest(),
            address: PROGRAM,
        }
        .to_string();
        for text in [
            r#""name": "openVault""#,
            r#""defaultValue": { "kind": "numberValueNode", "number": 3 }"#,
            r#"{ "kind": "publicKeyValueNode", "publicKey": "11111111111111111111111111111111" }"#,
            r#""pda": { "kind": "pdaLinkNode", "name": "vault" }"#,
            r#""value": { "kind": "accountValueNode", "name": "keeper" }"#,
            r#""value": { "kind": "argumentValueNode", "name": "round" }"#,
            // The seeds: the literal, the keeper, and the round with its
            // high byte first.
            r#""data": "7661756c74""#,
            r#"{ "kind": "numberTypeNode", "format": "u64", "endian": "be" }"#,
        ] {
            assert!(out.contains(text), "{text}\n{out}");
        }
    }

    #[test]
    fn a_manifest_codama_cannot_hold_is_refused() {
        let good = manifest();
        assert_eq!(
            CodamaIdl {
                manifest: &good,
                address: PROGRAM,
            }
            .validate(),
            Ok(())
        );
        assert_eq!(
            CodamaIdl {
                manifest: &good,
                address: "not-a-key",
            }
            .validate(),
            Err(CodamaIdlError::ProgramAddress {
                address: "not-a-key".to_string()
            })
        );
        let dated = ProgramManifest {
            version: "0.6.0-rc.1",
            ..good
        };
        assert_eq!(
            CodamaIdl {
                manifest: &dated,
                address: PROGRAM,
            }
            .validate(),
            Err(CodamaIdlError::ProgramVersion {
                version: "0.6.0-rc.1".to_string()
            })
        );
        static SHARED: [FieldDescriptor; 2] = [
            FieldDescriptor {
                name: "low",
                canonical_type: "WireU64",
                size: 8,
                offset: 16,
                intent: FieldIntent::Custom,
                kind: ArgKind::Undeclared,
            },
            FieldDescriptor {
                name: "both",
                canonical_type: "WireU64",
                size: 8,
                offset: 20,
                intent: FieldIntent::Custom,
                kind: ArgKind::Undeclared,
            },
        ];
        static OVERLAID: [LayoutManifest; 1] = [LayoutManifest {
            name: "Overlaid",
            disc: 9,
            version: 1,
            layout_id: [0; 8],
            total_size: 28,
            has_dynamic_tail: false,
            field_count: 2,
            fields: &SHARED,
        }];
        let overlaid = ProgramManifest {
            layouts: &OVERLAID,
            ..good
        };
        assert_eq!(
            CodamaIdl {
                manifest: &overlaid,
                address: PROGRAM,
            }
            .validate(),
            Err(CodamaIdlError::OverlappingFields {
                layout: "Overlaid".to_string()
            })
        );
        // It is still written, with the body as bytes and no field that
        // is not where it says.
        let out = CodamaIdl {
            manifest: &overlaid,
            address: PROGRAM,
        }
        .to_string();
        assert!(out.contains(r#""name": "body""#), "{out}");
        assert!(!out.contains(r#""name": "both""#), "{out}");
    }

    const fn role(name: &'static str, optional: bool) -> ContextAccountDescriptor {
        ContextAccountDescriptor {
            name,
            kind: "",
            writable: false,
            signer: false,
            layout_ref: "",
            policy_ref: "",
            seeds: &[],
            optional,
            lifecycle: AccountLifecycle::Existing,
            payer: "",
            init_space: 0,
            has_one: &[],
            expected_address: "",
            expected_owner: "",
            variants: &[],
        }
    }

    const fn passed(
        name: &'static str,
        signer: bool,
        seeds: &'static [&'static str],
        address: Option<[u8; 32]>,
    ) -> AccountEntry {
        AccountEntry {
            name,
            writable: false,
            signer,
            layout_ref: "",
            seeds,
            address,
            variants: &[],
        }
    }

    // A ferry crossing. The mate may be left ashore, and so may the
    // ticket, the log the mate keeps and the clock.
    static BOARD_ACCOUNTS: [AccountEntry; 6] = [
        passed("skipper", true, &[], None),
        passed("mate", true, &[], None),
        passed("ticket", false, &["b\"ticket\"", "skipper"], None),
        passed("log", false, &["b\"log\"", "mate"], None),
        passed("clock", false, &[], Some([0; 32])),
        passed("berth", false, &["b\"berth\"", "skipper"], None),
    ];

    static BOARD: [InstructionDescriptor; 1] = [InstructionDescriptor {
        returns: None,
        name: "board",
        tag: 0,
        discriminator: &[0],
        args: &[],
        accounts: &BOARD_ACCOUNTS,
        remaining_accounts: None,
        capabilities: &[],
        policy_pack: "",
        receipt_expected: false,
        strict_writes: false,
        write_ranges: &[],
        parametric_write_ranges: &[],
        mutation_complete: false,
        lamport_accounts: &[],
        cu_estimate: 0,
    }];

    static BOARD_ROLES: [ContextAccountDescriptor; 6] = [
        role("skipper", false),
        role("mate", true),
        role("ticket", true),
        role("log", false),
        role("clock", true),
        role("berth", false),
    ];

    static BOARD_CONTEXT: [ContextDescriptor; 1] = [ContextDescriptor {
        name: "Board",
        instructions: &["board"],
        accounts: &BOARD_ROLES,
        policies: &[],
        receipts_expected: false,
        mutation_classes: &[],
        strict_writes: false,
        write_ranges: &[],
        parametric_write_ranges: &[],
        mutation_complete: false,
        lamport_accounts: &[],
    }];

    static BOARD_LAYOUT: [LayoutManifest; 1] = [LayoutManifest {
        name: "Board",
        disc: 4,
        version: 1,
        layout_id: [0; 8],
        total_size: 16,
        has_dynamic_tail: false,
        field_count: 0,
        fields: &[],
    }];

    fn ferry() -> ProgramManifest {
        ProgramManifest {
            name: "ferry",
            layouts: &BOARD_LAYOUT,
            instructions: &BOARD,
            contexts: &BOARD_CONTEXT,
            ..manifest()
        }
    }

    #[test]
    fn an_account_that_may_be_left_out_has_no_default() {
        let out = CodamaIdl {
            manifest: &ferry(),
            address: PROGRAM,
        }
        .to_string();
        // Every address is in `pdas`, whoever may be left out.
        assert_eq!(out.matches(r#""kind": "pdaNode""#).count(), 3, "{out}");
        // Only the berth is found for the caller: the ticket may itself be
        // left out, and the log is seeded by a mate who may be.
        assert_eq!(out.matches(r#""kind": "pdaValueNode""#).count(), 1, "{out}");
        assert!(
            out.contains(r#""pda": { "kind": "pdaLinkNode", "name": "berth" }"#),
            "{out}"
        );
        // The clock is at one address, and that is said without making it
        // the default.
        assert!(!out.contains("publicKeyValueNode"), "{out}");
        assert!(
            out.contains(
                "When it is passed, it is the account at 11111111111111111111111111111111."
            ),
            "{out}"
        );
        assert_eq!(out.matches(r#""isOptional": true"#).count(), 3, "{out}");
    }

    #[test]
    fn an_account_with_the_name_of_an_instruction_is_set_apart() {
        let out = CodamaIdl {
            manifest: &ferry(),
            address: PROGRAM,
        }
        .to_string();
        assert!(out.contains(r#""name": "boardAccount""#), "{out}");
        assert_eq!(out.matches(r#""name": "board""#).count(), 1, "{out}");
    }

    // The toll at the quay. The purse is the payer's token account, found
    // under the token account program. The booth is found under the
    // harbour, a program passed as an account. The chart is seeded by a
    // pilot who may be left ashore, and the row itself places the berth.
    static TOLL_ACCOUNTS: [AccountEntry; 8] = [
        passed("payer", true, &[], None),
        passed("mint", false, &[], None),
        passed("purse", false, &[], None),
        passed("harbour", false, &[], None),
        passed("booth", false, &[], None),
        passed("pilot", true, &[], None),
        passed("chart", false, &[], None),
        passed("berth", false, &["b\"berth\"", "payer"], None),
    ];

    static TOLL_ARGS: [ArgDescriptor; 1] = [ArgDescriptor {
        name: "lane",
        canonical_type: "u16",
        size: 2,
        encoding: ArgEncoding::Fixed,
        kind: ArgKind::Undeclared,
    }];

    static TOLL: [InstructionDescriptor; 1] = [InstructionDescriptor {
        returns: None,
        name: "toll",
        tag: 3,
        discriminator: &[3],
        args: &TOLL_ARGS,
        accounts: &TOLL_ACCOUNTS,
        remaining_accounts: None,
        capabilities: &[],
        policy_pack: "",
        receipt_expected: false,
        strict_writes: false,
        write_ranges: &[],
        parametric_write_ranges: &[],
        mutation_complete: false,
        lamport_accounts: &[],
        cu_estimate: 0,
    }];

    static TOLL_ROLES: [ContextAccountDescriptor; 8] = [
        role("payer", false),
        role("mint", false),
        role("purse", false),
        role("harbour", false),
        role("booth", false),
        role("pilot", true),
        role("chart", false),
        role("berth", false),
    ];

    static TOLL_CONTEXT: [ContextDescriptor; 1] = [ContextDescriptor {
        name: "Toll",
        instructions: &["toll"],
        accounts: &TOLL_ROLES,
        policies: &[],
        receipts_expected: false,
        mutation_classes: &[],
        strict_writes: false,
        write_ranges: &[],
        parametric_write_ranges: &[],
        mutation_complete: false,
        lamport_accounts: &[],
    }];

    fn quay() -> ProgramManifest {
        ProgramManifest {
            name: "quay",
            layouts: &[],
            instructions: &TOLL,
            contexts: &TOLL_CONTEXT,
            ..manifest()
        }
    }

    const TOKEN_ACCOUNTS: [u8; 32] = [7; 32];
    const TOKENS: [u8; 32] = [9; 32];

    fn found(account: &'static str, program: RecipeProgram<'static>) -> AddressRecipe<'static> {
        const PURSE: [RecipeSeed<'static>; 3] = [
            RecipeSeed::Account("payer"),
            RecipeSeed::Address(TOKENS),
            RecipeSeed::Account("mint"),
        ];
        const BOOTH: [RecipeSeed<'static>; 3] = [
            RecipeSeed::Bytes(b"booth"),
            RecipeSeed::Account("payer"),
            RecipeSeed::Integer {
                argument: 0,
                bits: 16,
                signed: false,
                big_endian: true,
            },
        ];
        const CHART: [RecipeSeed<'static>; 1] = [RecipeSeed::Account("pilot")];
        const BERTH: [RecipeSeed<'static>; 1] = [RecipeSeed::Bytes(b"elsewhere")];
        AddressRecipe {
            instruction: "toll",
            account,
            program,
            seeds: match account {
                "purse" => &PURSE,
                "booth" => &BOOTH,
                "chart" => &CHART,
                _ => &BERTH,
            },
        }
    }

    fn tolled(recipes: &[AddressRecipe<'_>]) -> String {
        CodamaIdl {
            manifest: &quay().with_address_recipes(recipes),
            address: PROGRAM,
        }
        .to_string()
    }

    #[test]
    fn an_address_under_another_program_is_found_there() {
        let out = tolled(&[found("purse", RecipeProgram::Address(TOKEN_ACCOUNTS))]);
        // The address is a PDA of the other program, by that program's
        // address, and the token program is a constant among the seeds.
        let under = format!(r#""programId": "{}""#, Base58Address(TOKEN_ACCOUNTS));
        assert_eq!(out.matches(&under).count(), 1, "{out}");
        let constant = format!(
            r#"{{ "kind": "publicKeyValueNode", "publicKey": "{}" }}"#,
            Base58Address(TOKENS)
        );
        assert_eq!(out.matches(&constant).count(), 1, "{out}");
        // The purse is found for the caller, from the payer and the mint.
        let link = r#""pda": { "kind": "pdaLinkNode", "name": "purse" }"#;
        assert!(out.contains(link), "{out}");
        assert!(
            out.contains(r#""value": { "kind": "accountValueNode", "name": "mint" }"#),
            "{out}"
        );
        // With no recipe the purse is the caller's to pass, as it was.
        let bare = tolled(&[]);
        assert!(!bare.contains(link), "{bare}");
        assert_eq!(bare.matches(r#""kind": "pdaNode""#).count(), 1, "{bare}");
    }

    #[test]
    fn a_program_passed_as_an_account_is_named_where_the_address_is_used() {
        let out = tolled(&[found("booth", RecipeProgram::Account("harbour"))]);
        // The PDA names no program. The account's default does.
        assert!(!out.contains(r#""programId": ""#), "{out}");
        assert!(
            out.contains(r#""programId": { "kind": "accountValueNode", "name": "harbour" }"#),
            "{out}"
        );
        // The lane is the argument's two bytes, the high one first. The
        // argument itself is written low byte first.
        let high_first = r#"{ "kind": "numberTypeNode", "format": "u16", "endian": "be" }"#;
        assert_eq!(out.matches(high_first).count(), 1, "{out}");
        assert!(
            out.contains(r#""value": { "kind": "argumentValueNode", "name": "lane" }"#),
            "{out}"
        );
    }

    #[test]
    fn a_recipe_gives_way_to_an_account_that_may_be_left_out() {
        // The chart is seeded by a pilot who may be left ashore. Its
        // address is in `pdas` for the caller, and it has no default.
        let out = tolled(&[found("chart", RecipeProgram::Executing)]);
        assert_eq!(out.matches(r#""kind": "pdaNode""#).count(), 2, "{out}");
        assert_eq!(out.matches(r#""kind": "pdaValueNode""#).count(), 1, "{out}");
        assert!(
            !out.contains(r#"{ "kind": "pdaLinkNode", "name": "chart" }"#),
            "{out}"
        );
        // So is the booth under a harbour that may be: the pilot stands
        // in for one here.
        let out = tolled(&[found("booth", RecipeProgram::Account("pilot"))]);
        assert_eq!(out.matches(r#""kind": "pdaValueNode""#).count(), 1, "{out}");
    }

    #[test]
    fn a_recipe_that_does_not_hold_leaves_the_account_with_the_caller() {
        let bare = tolled(&[]);
        // The row places the berth, and the row is followed.
        let other = found("berth", RecipeProgram::Address(TOKEN_ACCOUNTS));
        assert_eq!(tolled(&[other]), bare);
        // A program that is no account of the instruction.
        let stranger = found("purse", RecipeProgram::Account("nobody"));
        assert_eq!(tolled(&[stranger]), bare);
        // An integer wider than the argument, and bytes longer than a
        // seed may be.
        let long = [0u8; 33];
        for seeds in [
            &[RecipeSeed::Integer {
                argument: 0,
                bits: 64,
                signed: false,
                big_endian: false,
            }][..],
            &[RecipeSeed::Bytes(&long)][..],
            &[RecipeSeed::Account("nobody")][..],
        ] {
            let recipe = AddressRecipe {
                instruction: "toll",
                account: "purse",
                program: RecipeProgram::Executing,
                seeds,
            };
            assert_eq!(tolled(&[recipe]), bare, "{seeds:?}");
        }
        // A recipe for another instruction's purse.
        let elsewhere = AddressRecipe {
            instruction: "moor",
            ..found("purse", RecipeProgram::Executing)
        };
        assert_eq!(tolled(&[elsewhere]), bare);
        // Two recipes for the one purse. Which the program takes is not
        // said, so neither is written.
        let twice = [
            found("purse", RecipeProgram::Address(TOKEN_ACCOUNTS)),
            found("purse", RecipeProgram::Executing),
        ];
        assert_eq!(tolled(&twice), bare);
    }

    #[test]
    fn recipes_that_seed_each_other_are_addresses_and_no_defaults() {
        // The purse is seeded by the booth and the booth by the purse.
        // Neither is first, so no builder finds either, and Codama
        // refuses a program whose defaults go round.
        const BY_BOOTH: [RecipeSeed<'static>; 1] = [RecipeSeed::Account("booth")];
        const BY_PURSE: [RecipeSeed<'static>; 2] =
            [RecipeSeed::Bytes(b"booth"), RecipeSeed::Account("purse")];
        let purse = AddressRecipe {
            seeds: &BY_BOOTH,
            ..found("purse", RecipeProgram::Address(TOKEN_ACCOUNTS))
        };
        let booth = AddressRecipe {
            seeds: &BY_PURSE,
            ..found("booth", RecipeProgram::Address(TOKEN_ACCOUNTS))
        };
        let linked = |out: &str, name: &str| {
            out.contains(&format!(r#"{{ "kind": "pdaLinkNode", "name": "{name}" }}"#))
        };
        let out = tolled(&[purse, booth]);
        // Both addresses are there to find by name, beside the berth's.
        assert_eq!(out.matches(r#""kind": "pdaNode""#).count(), 3, "{out}");
        // The berth, which its row places, is the one default.
        assert_eq!(out.matches(r#""kind": "pdaValueNode""#).count(), 1, "{out}");
        assert!(!linked(&out, "purse") && !linked(&out, "booth"), "{out}");
        assert!(linked(&out, "berth"), "{out}");

        // One of the two alone is found: the booth is passed.
        let out = tolled(&[purse]);
        assert!(linked(&out, "purse"), "{out}");

        // A purse seeded by itself is an address and no default.
        const BY_ITSELF: [RecipeSeed<'static>; 1] = [RecipeSeed::Account("purse")];
        let own = AddressRecipe {
            seeds: &BY_ITSELF,
            ..found("purse", RecipeProgram::Executing)
        };
        let out = tolled(&[own]);
        assert_eq!(out.matches(r#""kind": "pdaNode""#).count(), 2, "{out}");
        assert!(!linked(&out, "purse"), "{out}");
    }
}
