//! # Python client emitter
//!
//! Produces a standalone Python module from a `ProgramManifest` that mirrors
//! the TypeScript emitter in `clientgen.rs`. The generated Python has no
//! runtime dependency outside of the standard library. everything decodes
//! through `struct` (the stdlib module).
//!
//! ## What gets emitted
//!
//! - One dataclass per account layout (`Vault`, `Config`, …) with a
//!   `decode(bytes) -> Self` classmethod that verifies a headered layout ID or
//!   fixed compact exact size (or dynamic compact minimum size) plus
//!   discriminator before reading raw field offsets.
//! - One dataclass per event with a `decode(bytes) -> Self` classmethod
//!   keyed off the 1-byte event tag.
//! - `build_<instruction>` helper functions that return the raw `bytes`
//!   instruction payload. The caller wires the returned bytes into their
//!   preferred Solana client (solders, solana-py, …).
//! - A `DISCRIMINATORS` dict mapping layout name to `(disc, layout_id)`.
//!
//! ## Design notes
//!
//! Hopper emits Python that:
//!   1. Verifies the header `layout_id`, or compact size and discriminator,
//!      before decoding.
//!   2. Honors `FieldIntent` by emitting typed `int` / `bytes` / `bool`
//!      field types that match the field's semantic role, not just the
//!      underlying u8/u64.
//!   3. Ships segment-aware partial readers (`Vault.read_balance(buf)`)
//!      parallel to the zero-copy on-chain side.

use core::fmt;

extern crate alloc;
use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use crate::placement::{AddressRecipe, RecipeProgram, RecipeSeed};
use crate::roll::{self, Owner, Roll};
use crate::{
    clientgen::layout_is_compact, ArgEncoding, EventDescriptor, InstructionDescriptor,
    LayoutManifest, ProgramManifest,
};

/// The Python type of a canonical type. A wire integer is its primitive.
/// An address stays `bytes`: this module picks no Solana library.
fn py_type(canonical: &str) -> &'static str {
    match crate::clientgen::canonical_wire_type(canonical) {
        "u8" | "u16" | "u32" | "i8" | "i16" | "i32" => "int",
        "u64" | "u128" | "i64" | "i128" => "int",
        "bool" => "bool",
        "Pubkey" => "bytes",
        _ => "bytes",
    }
}

fn struct_format(canonical: &str, size: u16) -> String {
    match crate::clientgen::canonical_wire_type(canonical) {
        "u8" => "<B".to_string(),
        "u16" => "<H".to_string(),
        "u32" => "<I".to_string(),
        "u64" => "<Q".to_string(),
        "i8" => "<b".to_string(),
        "i16" => "<h".to_string(),
        "i32" => "<i".to_string(),
        "i64" => "<q".to_string(),
        "bool" => "<?".to_string(),
        _ => {
            let mut s = String::from("<");
            let n = size.to_string();
            s.push_str(&n);
            s.push('s');
            s
        }
    }
}

/// The expression that reads one field from `buf` at `offset`. `struct` has
/// no 16-byte integer, so those go through `int.from_bytes`.
fn read_expr(canonical: &str, size: u16, offset: usize) -> String {
    match crate::clientgen::canonical_wire_type(canonical) {
        wide @ ("u128" | "i128") => format!(
            "int.from_bytes(buf[{}:{}], \"little\", signed={})",
            offset,
            offset + 16,
            if wide == "i128" { "True" } else { "False" }
        ),
        _ => format!(
            "struct.unpack_from(\"{}\", buf, {})[0]",
            struct_format(canonical, size),
            offset
        ),
    }
}

/// `name` in the case the client writes it.
fn snake(name: &str) -> String {
    format!(
        "{}",
        crate::clientgen::Rendered(|f: &mut fmt::Formatter<'_>| write_snake(f, name))
    )
}

/// A program's name as a field of a generated dataclass. A keyword gets
/// an underscore after it (`from_`), and so does `decode`, which the
/// dataclass defines.
fn field(name: &str) -> String {
    crate::reserved::python_field(&snake(name))
}

/// A program's name as a parameter of a generated builder, which a caller
/// may pass by name.
fn parameter(name: &str) -> String {
    crate::reserved::python_parameter(&snake(name))
}

/// What a generated `decode` calls the local it binds for each of
/// `names`, in their order. One named as `decode` names its own (`buf`,
/// `struct`, `len`) is set apart from it and from the others.
fn locals<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let snakes: Vec<String> = names.map(snake).collect();
    snakes
        .iter()
        .map(|name| crate::reserved::python_local(name, &snakes))
        .collect()
}

/// The class a layout is in the module. It is a name at the top of the
/// module, so the roll has it: see [`crate::roll`].
fn layout_class(names: &Roll, layout: &LayoutManifest) -> String {
    names.name(
        Owner::layout(layout.name),
        crate::clientgen::Rendered(|f: &mut fmt::Formatter<'_>| write_pascal(f, layout.name)),
    )
}

/// The class an event is in the module.
fn event_class(names: &Roll, event: &EventDescriptor) -> String {
    names.name(
        Owner::event(event.name),
        crate::clientgen::Rendered(|f: &mut fmt::Formatter<'_>| write_pascal(f, event.name)),
    )
}

/// The function that builds an instruction's data.
fn builder(names: &Roll, ix: &InstructionDescriptor) -> String {
    names.name(
        Owner::instruction(ix.name),
        format_args!("build_{}", snake(ix.name)),
    )
}

/// The function that decodes what an instruction returns.
fn return_decoder(names: &Roll, ix: &InstructionDescriptor) -> String {
    names.name(
        Owner::instruction(ix.name),
        format_args!("decode_{}_return", snake(ix.name)),
    )
}

/// The names of the whole module, settled. Every section is written with
/// them, so a class has one name in `accounts.py`, in `events.py` and in
/// the one-file client.
fn module_names(prog: &ProgramManifest) -> Result<Roll, fmt::Error> {
    roll::heard(crate::reserved::PYTHON_KEPT, &|f, names| {
        write_module(f, prog, names)
    })
}

/// The one-file client: every section, in the order the roll hears them.
fn write_module(f: &mut fmt::Formatter<'_>, prog: &ProgramManifest, names: &Roll) -> fmt::Result {
    write!(f, "{}", PyTypes(prog))?;
    writeln!(f)?;
    write_accounts(f, prog, names)?;
    writeln!(f)?;
    write_instructions(f, prog, names)?;
    writeln!(f)?;
    write_events(f, prog, names)
}

fn write_snake(f: &mut fmt::Formatter<'_>, name: &str) -> fmt::Result {
    for c in name.chars() {
        if c == '-' {
            f.write_str("_")?;
        } else {
            for lc in c.to_lowercase() {
                write!(f, "{}", lc)?;
            }
        }
    }
    Ok(())
}

fn write_pascal(f: &mut fmt::Formatter<'_>, name: &str) -> fmt::Result {
    let mut cap = true;
    for c in name.chars() {
        if c == '_' || c == '-' {
            cap = true;
        } else if cap {
            for uc in c.to_uppercase() {
                write!(f, "{}", uc)?;
            }
            cap = false;
        } else {
            write!(f, "{}", c)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Accounts emitter (`accounts.py`)
// ---------------------------------------------------------------------------

/// Generates `accounts.py` content from a `ProgramManifest`.
pub struct PyAccounts<'a>(pub &'a ProgramManifest);

impl<'a> fmt::Display for PyAccounts<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_accounts(f, self.0, &module_names(self.0)?)
    }
}

fn write_accounts(f: &mut fmt::Formatter<'_>, prog: &ProgramManifest, names: &Roll) -> fmt::Result {
    writeln!(
        f,
        "\"\"\"Hopper account decoders for program `{}`.",
        prog.name
    )?;
    writeln!(f)?;
    writeln!(f, "Auto-generated. Do not edit.")?;
    writeln!(f, "\"\"\"")?;
    writeln!(f, "from dataclasses import dataclass")?;
    writeln!(f, "from typing import ClassVar")?;
    writeln!(f, "import struct")?;
    writeln!(f)?;
    writeln!(
        f,
        "LAYOUT_ID_OFFSET = 4  # bytes [4..12] of the Hopper header"
    )?;
    writeln!(f)?;

    for layout in prog.layouts {
        fmt_layout(f, layout, names)?;
        writeln!(f)?;
    }

    // DISCRIMINATORS map (one-per-layout). The key is text, so it is
    // the program's name whatever the class is called.
    writeln!(f, "DISCRIMINATORS: dict[str, tuple[int, bytes]] = {{")?;
    for layout in prog.layouts {
        write!(f, "    \"")?;
        write_pascal(f, layout.name)?;
        write!(f, "\": ({}, bytes([", layout.disc)?;
        for (i, b) in layout.layout_id.iter().enumerate() {
            if i > 0 {
                write!(f, ", ")?;
            }
            write!(f, "0x{:02x}", b)?;
        }
        writeln!(f, "])),")?;
    }
    writeln!(f, "}}")?;
    Ok(())
}

fn fmt_layout(f: &mut fmt::Formatter<'_>, layout: &LayoutManifest, names: &Roll) -> fmt::Result {
    let class = layout_class(names, layout);
    writeln!(f, "@dataclass(frozen=True, slots=True)")?;
    writeln!(f, "class {class}:")?;
    writeln!(
        f,
        "    \"\"\"Decoder for the `{}` account. total_size={}\"\"\"",
        layout.name, layout.total_size
    )?;

    // Layout-id constant
    write!(f, "    LAYOUT_ID: ClassVar[bytes] = bytes([")?;
    for (i, b) in layout.layout_id.iter().enumerate() {
        if i > 0 {
            write!(f, ", ")?;
        }
        write!(f, "0x{:02x}", b)?;
    }
    writeln!(f, "])")?;
    writeln!(f, "    DISC: ClassVar[int] = {}", layout.disc)?;
    writeln!(f, "    VERSION: ClassVar[int] = {}", layout.version)?;
    writeln!(f, "    TOTAL_SIZE: ClassVar[int] = {}", layout.total_size)?;
    writeln!(
        f,
        "    HAS_DYNAMIC_TAIL: ClassVar[bool] = {}",
        if layout.has_dynamic_tail {
            "True"
        } else {
            "False"
        }
    )?;
    writeln!(f)?;

    // Typed fields (dataclass attributes)
    for fd in layout.fields {
        writeln!(f, "    {}: {}", field(fd.name), py_type(fd.value_type()))?;
    }

    writeln!(f)?;
    writeln!(f, "    @classmethod")?;
    writeln!(f, "    def decode(cls, buf: bytes) -> \"{class}\":")?;
    writeln!(f, "        if len(buf) < cls.TOTAL_SIZE:")?;
    writeln!(f, "            raise ValueError(f\"buffer too short: need {{cls.TOTAL_SIZE}}, got {{len(buf)}}\")")?;
    if layout.has_tag0() {
        writeln!(f, "        if len(buf) != cls.TOTAL_SIZE:")?;
        writeln!(f, "            raise ValueError(f\"account size mismatch: expected {{cls.TOTAL_SIZE}}, got {{len(buf)}}\")")?;
        if let Some(tag) = layout.final_tag() {
            writeln!(f, "        if buf[-1] != {tag}:")?;
            writeln!(f, "            raise ValueError(f\"final tag mismatch: expected {tag}, got {{buf[-1]}}\")")?;
            if layout.kept_bump_offset().is_some() {
                writeln!(f, "        if buf[-2] == 0:")?;
                writeln!(f, "            raise ValueError(\"retained bump is zero\")")?;
            }
        }
    } else if layout_is_compact(layout) {
        writeln!(f, "        if not buf:")?;
        writeln!(
            f,
            "            raise ValueError(\"compact account missing discriminator\")"
        )?;
        if !layout.has_dynamic_tail {
            writeln!(f, "        if len(buf) != cls.TOTAL_SIZE:")?;
            writeln!(f, "            raise ValueError(f\"compact account size mismatch: expected {{cls.TOTAL_SIZE}}, got {{len(buf)}}\")")?;
        }
        writeln!(f, "        if buf[0] != cls.DISC:")?;
        writeln!(f, "            raise ValueError(f\"compact account discriminator mismatch: expected {{cls.DISC}}, got {{buf[0]}}\")")?;
    } else {
        if layout.has_tag9() {
            writeln!(
                f,
                "        if not buf or (buf[0] & 0x{:02x}) != {}:",
                layout.tag9_mask(),
                layout.initial_tag() & layout.tag9_mask()
            )?;
            writeln!(f, "            raise ValueError(\"packed tag mismatch\")")?;
        }
        if layout.has_tag9() || layout.has_packed_epoch() || layout.has_epoch8() {
            writeln!(
                f,
                "        actual_id = bytes(buf[{}:{}])",
                layout.layout_id_offset(),
                layout.header_prefix_len()
            )?;
        } else {
            writeln!(
                f,
                "        actual_id = bytes(buf[LAYOUT_ID_OFFSET:LAYOUT_ID_OFFSET + 8])"
            )?;
        }
        writeln!(f, "        if actual_id != cls.LAYOUT_ID:")?;
        writeln!(f, "            raise ValueError(f\"layout_id mismatch: expected {{cls.LAYOUT_ID.hex()}}, got {{actual_id.hex()}}\")")?;
    }

    let bound = locals(layout.fields.iter().map(|fd| fd.name));
    for (fd, local) in layout.fields.iter().zip(&bound) {
        writeln!(
            f,
            "        {local} = {}",
            read_expr(fd.value_type(), fd.size, fd.offset as usize)
        )?;
    }

    write!(f, "        return cls(")?;
    for (i, (fd, local)) in layout.fields.iter().zip(&bound).enumerate() {
        if i > 0 {
            write!(f, ", ")?;
        }
        write!(f, "{}={local}", field(fd.name))?;
    }
    writeln!(f, ")")?;

    // Partial reader helpers: `Vault.read_balance(buf) -> int`. these are
    // the segment-aware equivalent of hopper-sdk's `SegmentReader::read_u64`.
    writeln!(f)?;
    for fd in layout.fields {
        writeln!(f, "    @classmethod")?;
        write!(f, "    def read_")?;
        write_snake(f, fd.name)?;
        writeln!(f, "(cls, buf: bytes) -> {}:", py_type(fd.value_type()))?;
        writeln!(f, "        \"\"\"Partial read of `{}` (size={}, offset={}). Does not verify account identity; call decode() for full verification.\"\"\"", fd.name, fd.size, fd.offset)?;
        writeln!(
            f,
            "        return {}",
            read_expr(fd.value_type(), fd.size, fd.offset as usize)
        )?;
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// Instructions emitter (`instructions.py`)
// ---------------------------------------------------------------------------

/// Generates `instructions.py` content from a `ProgramManifest`.
pub struct PyInstructions<'a>(pub &'a ProgramManifest);

impl<'a> fmt::Display for PyInstructions<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_instructions(f, self.0, &module_names(self.0)?)
    }
}

fn write_instructions(
    f: &mut fmt::Formatter<'_>,
    prog: &ProgramManifest,
    names: &Roll,
) -> fmt::Result {
    writeln!(
        f,
        "\"\"\"Instruction builders for program `{}`.\"\"\"",
        prog.name
    )?;
    writeln!(f, "import struct")?;
    writeln!(f, "import builtins as _hopper_builtins")?;
    let lays_out = lays_out_accounts(prog);
    if lays_out {
        writeln!(f, "import hashlib as _hopper_hashlib")?;
    }
    writeln!(f)?;
    for ix in prog.instructions {
        fmt_instruction(f, prog, ix, names)?;
        writeln!(f)?;
    }
    // The order of an instruction's accounts is a table until it takes
    // accounts after its own. From there it depends on what is passed,
    // so the module that has such an instruction can lay them out. So
    // can one with an account at a fixed address, one that may be left
    // out, or one the program derives: the function is what fills it in.
    if lays_out {
        for line in DERIVATION.iter().chain(ACCOUNT_METAS) {
            writeln!(f, "{line}")?;
        }
    }
    Ok(())
}

/// `, "variants": {"Warden": True, "Council": False}` in an account's row:
/// the variants a caller chooses between, each with whether it signs.
/// Nothing when no variant is asked for.
fn write_variants(f: &mut fmt::Formatter<'_>, asked: &[crate::ChoiceVariant]) -> fmt::Result {
    if asked.is_empty() {
        return Ok(());
    }
    write!(f, ", \"variants\": {{")?;
    for (i, variant) in asked.iter().enumerate() {
        if i > 0 {
            write!(f, ", ")?;
        }
        write!(
            f,
            "\"{}\": {}",
            variant.name,
            if variant.signer { "True" } else { "False" }
        )?;
    }
    write!(f, "}}")
}

/// Whether the module lays an instruction's accounts out: one of its
/// instructions takes accounts after its own, or has an account at a fixed
/// address, one of several types, one that may be left out, one the
/// program derives, or one an address recipe finds.
fn lays_out_accounts(prog: &ProgramManifest) -> bool {
    prog.instructions.iter().any(|ix| {
        ix.remaining_accounts.is_some()
            || ix.accounts.iter().any(|account| {
                crate::clientgen::account_fixed(prog, ix, account).is_some()
                    || !crate::clientgen::account_asked_variants(prog, ix, account).is_empty()
                    || crate::clientgen::account_is_optional(prog, ix, account)
                    || crate::clientgen::account_is_derived(ix, account)
                    || crate::clientgen::account_recipe(prog, ix, account).is_some()
            })
    })
}

/// `, "seeds": (("bytes", b"foil"), ("account", "drum"), ("arg", "ticket",
/// 4, "little", False),)` in the row of an account the Rust and Kotlin
/// builders derive ([`crate::clientgen::account_is_derived`]). An argument
/// is the name its builder takes it by, its width in bytes, which end
/// comes first and whether it is signed.
fn write_row_seeds(
    f: &mut fmt::Formatter<'_>,
    ix: &InstructionDescriptor,
    account: &crate::AccountEntry,
) -> fmt::Result {
    write!(f, ", \"seeds\": (")?;
    for (n, seed) in account.seeds.iter().enumerate() {
        if n > 0 {
            write!(f, ", ")?;
        }
        match crate::classify_seed(seed) {
            crate::SeedPart::Literal(text) => {
                // Python takes only ASCII between the quotes of a byte
                // string. `account_is_derived` has refused a backslash.
                if text
                    .bytes()
                    .all(|byte| (0x20..0x7f).contains(&byte) && byte != b'"')
                {
                    write!(f, "(\"bytes\", b\"{text}\")")?;
                } else {
                    write!(f, "(\"bytes\", _hopper_builtins.bytes.fromhex(\"")?;
                    for byte in text.bytes() {
                        write!(f, "{byte:02x}")?;
                    }
                    write!(f, "\"))")?;
                }
            }
            crate::SeedPart::Bytes(digits) => {
                write!(f, "(\"bytes\", _hopper_builtins.bytes.fromhex(\"")?;
                for byte in crate::seed_hex_bytes(digits) {
                    write!(f, "{byte:02x}")?;
                }
                write!(f, "\"))")?;
            }
            crate::SeedPart::Account(name) => write!(f, "(\"account\", \"{name}\")")?,
            crate::SeedPart::Arg(_) => {
                // `account_is_derived` admits an argument only as an
                // integer of a known width.
                if let Some(integer) = crate::clientgen::integer_seed(ix, seed) {
                    write!(
                        f,
                        "(\"arg\", \"{}\", {}, \"{}\", {})",
                        parameter(integer.arg.name),
                        integer.width,
                        if integer.big_endian { "big" } else { "little" },
                        if integer.kind.starts_with('i') {
                            "True"
                        } else {
                            "False"
                        }
                    )?;
                }
            }
            // `account_is_derived` admits none.
            crate::SeedPart::Unknown(_) => {}
        }
    }
    // The comma makes one seed a tuple of one.
    write!(f, ",)")
}

/// The row of an account an address recipe finds
/// ([`crate::clientgen::account_recipe`]): `, "seeds": (..)` as
/// [`write_row_seeds`] writes them, with `("address", "Tokenkeg..")` for
/// a seed that is an address, then the program the address is derived
/// under when it is not the program itself. `, "under":
/// "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL"` is a program at an
/// address, and `, "under": ("account", "ledger")` one passed as an
/// account of the instruction.
fn write_recipe_seeds(
    f: &mut fmt::Formatter<'_>,
    ix: &InstructionDescriptor,
    recipe: &AddressRecipe<'_>,
) -> fmt::Result {
    let hex = |f: &mut fmt::Formatter<'_>, bytes: &[u8]| -> fmt::Result {
        write!(f, "(\"bytes\", _hopper_builtins.bytes.fromhex(\"")?;
        for byte in bytes {
            write!(f, "{byte:02x}")?;
        }
        write!(f, "\"))")
    };
    write!(f, ", \"seeds\": (")?;
    for (n, seed) in recipe.seeds.iter().enumerate() {
        if n > 0 {
            write!(f, ", ")?;
        }
        match seed {
            // Between the quotes of a byte string go the bytes Python
            // and the reader both take as they stand.
            RecipeSeed::Bytes(bytes)
                if bytes
                    .iter()
                    .all(|byte| (0x20..0x7f).contains(byte) && !b"\"\\".contains(byte)) =>
            {
                write!(f, "(\"bytes\", b\"")?;
                for byte in *bytes {
                    write!(f, "{}", char::from(*byte))?;
                }
                write!(f, "\")")?;
            }
            RecipeSeed::Bytes(bytes) => hex(f, bytes)?,
            RecipeSeed::Address(address) => {
                write!(f, "(\"address\", \"{}\")", crate::Base58Address(*address))?;
            }
            RecipeSeed::Account(name) => write!(f, "(\"account\", \"{name}\")")?,
            RecipeSeed::Integer { .. } => {
                // `account_recipe` admits an argument only as an integer
                // of the width the seed says.
                if let Some(integer) = crate::clientgen::recipe_integer(ix, seed) {
                    write!(
                        f,
                        "(\"arg\", \"{}\", {}, \"{}\", {})",
                        parameter(integer.arg.name),
                        integer.width,
                        if integer.big_endian { "big" } else { "little" },
                        if integer.kind.starts_with('i') {
                            "True"
                        } else {
                            "False"
                        }
                    )?;
                }
            }
        }
    }
    // The comma makes one seed a tuple of one.
    write!(f, ",)")?;
    match recipe.program {
        RecipeProgram::Executing => Ok(()),
        RecipeProgram::Address(address) => {
            write!(f, ", \"under\": \"{}\"", crate::Base58Address(address))
        }
        RecipeProgram::Account(name) => write!(f, ", \"under\": (\"account\", \"{name}\")"),
    }
}

/// `find_program_address` and `find_account`: the address a program
/// derives, found the way the runtime finds it, with nothing but the
/// standard library. An address is the hash of the seeds, a bump, the
/// program and a marker, for the highest bump whose hash is not a point of
/// the ed25519 curve.
const DERIVATION: &[&str] = &[
    "",
    "_HOPPER_P = 2**255 - 19",
    "_HOPPER_D = -121665 * _hopper_builtins.pow(121666, _HOPPER_P - 2, _HOPPER_P) % _HOPPER_P",
    "_HOPPER_BASE58 = \"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz\"",
    "",
    "",
    "def _hopper_address_bytes(address):",
    "    \"\"\"An address as its 32 bytes. Base58 text is decoded.\"\"\"",
    "    if _hopper_builtins.isinstance(address, _hopper_builtins.str):",
    "        number = 0",
    "        for digit in address:",
    "            number = number * 58 + _HOPPER_BASE58.index(digit)",
    "        zeros = _hopper_builtins.len(address) - _hopper_builtins.len(address.lstrip(\"1\"))",
    "        raw = _hopper_builtins.bytes(zeros) + number.to_bytes(",
    "            (number.bit_length() + 7) // 8, \"big\"",
    "        )",
    "    elif _hopper_builtins.isinstance(address, _hopper_builtins.int):",
    "        raise _hopper_builtins.ValueError(\"an address is 32 bytes, not a number\")",
    "    else:",
    "        raw = _hopper_builtins.bytes(address)",
    "    if _hopper_builtins.len(raw) != 32:",
    "        raise _hopper_builtins.ValueError(\"an address is 32 bytes\")",
    "    return raw",
    "",
    "",
    "def _hopper_on_curve(key):",
    "    \"\"\"Whether 32 bytes are a point of the ed25519 curve.\"\"\"",
    "    y = _hopper_builtins.int.from_bytes(key, \"little\") % (1 << 255) % _HOPPER_P",
    "    u = (y * y - 1) % _HOPPER_P",
    "    v = (_HOPPER_D * y * y + 1) % _HOPPER_P",
    "    ratio = u * _hopper_builtins.pow(v, _HOPPER_P - 2, _HOPPER_P) % _HOPPER_P",
    "    return ratio == 0 or _hopper_builtins.pow(ratio, (_HOPPER_P - 1) // 2, _HOPPER_P) == 1",
    "",
    "",
    "def find_program_address(seeds, program_id):",
    "    \"\"\"The address `program_id` derives from `seeds`, and its bump.",
    "",
    "    `seeds` are byte strings, at most 15 of at most 32 bytes each, and",
    "    `program_id` is 32 bytes or base58 text. Returns `(address, bump)`,",
    "    the address as 32 bytes. This is the search the runtime makes: the",
    "    highest bump whose hash is not a point of the ed25519 curve.",
    "    \"\"\"",
    "    program = _hopper_address_bytes(program_id)",
    "    seeds = _hopper_builtins.list(seeds)",
    "    if _hopper_builtins.len(seeds) > 15 or _hopper_builtins.any(",
    "        _hopper_builtins.len(seed) > 32 for seed in seeds",
    "    ):",
    "        raise _hopper_builtins.ValueError(\"at most 15 seeds of at most 32 bytes each\")",
    "    head = b\"\".join(seeds)",
    "    for bump in _hopper_builtins.range(255, 0, -1):",
    "        found = _hopper_hashlib.sha256(",
    "            head + _hopper_builtins.bytes([bump]) + program + b\"ProgramDerivedAddress\"",
    "        ).digest()",
    "        if not _hopper_on_curve(found):",
    "            return found, bump",
    "    raise _hopper_builtins.ValueError(\"no bump gives an address off the curve\")",
    "",
    "",
    "def _hopper_seed_account(builder, name, accounts, program_id, args, pending):",
    "    \"\"\"The address of one account of a call, for a seed that names it.",
    "",
    "    One left out of the call is the program's own address, which is what",
    "    the program reads there.",
    "    \"\"\"",
    "    flags = _hopper_builtins.dict(builder.ACCOUNT_ORDER)[name]",
    "    passed = accounts.get(name)",
    "    if passed is not None and passed is not True:",
    "        return _hopper_address_bytes(_hopper_passed_as(name, flags, passed)[0])",
    "    left_out = flags.get(\"optional\") and passed is None",
    "    if \"seeds\" in flags and not left_out:",
    "        return find_account(builder, name, accounts, program_id, args, pending)[0]",
    "    if \"address\" in flags and not left_out:",
    "        return _hopper_address_bytes(flags[\"address\"])",
    "    if left_out or flags.get(\"program\"):",
    "        if program_id is None:",
    "            raise _hopper_builtins.ValueError(",
    "                \"%s is the program's own address, which takes the program_id\" % name",
    "            )",
    "        return _hopper_address_bytes(program_id)",
    "    raise _hopper_builtins.KeyError(name)",
    "",
    "",
    "def find_account(builder, name, accounts, program_id, args=None, _pending=()):",
    "    \"\"\"The address the program derives for the account `name`, and its bump.",
    "",
    "    `builder` is one of the `build_` functions, and `name` an account",
    "    whose row in its `ACCOUNT_ORDER` has `seeds`. `accounts` maps the",
    "    accounts those seeds name to their addresses, and `args` the",
    "    arguments they name, as the builder takes them, to their values.",
    "    Returns `(address, bump)`, the address as 32 bytes. A seed that",
    "    names an account left out of the call is the program's own address,",
    "    which is what the program reads.",
    "",
    "    A row with `under` is derived under that program and not under",
    "    `program_id`: an address in base58, or `(\"account\", name)` for a",
    "    program that is an account of the call. An associated token",
    "    account is one, and the token program is an `address` among its",
    "    seeds.",
    "    \"\"\"",
    "    flags = _hopper_builtins.dict(builder.ACCOUNT_ORDER)[name]",
    "    under = flags.get(\"under\")",
    "    if under is None and program_id is None:",
    "        raise _hopper_builtins.ValueError(",
    "            \"%s is derived, which takes the program_id\" % name",
    "        )",
    "    if name in _pending:",
    "        raise _hopper_builtins.ValueError(\"%s is derived from itself\" % name)",
    "    seeds = []",
    "    for seed in flags[\"seeds\"]:",
    "        if seed[0] == \"bytes\":",
    "            seeds.append(seed[1])",
    "        elif seed[0] == \"account\":",
    "            seeds.append(",
    "                _hopper_seed_account(",
    "                    builder, seed[1], accounts, program_id, args, _pending + (name,)",
    "                )",
    "            )",
    "        elif seed[0] == \"address\":",
    "            seeds.append(_hopper_address_bytes(seed[1]))",
    "        else:",
    "            if args is None or seed[1] not in args:",
    "                raise _hopper_builtins.ValueError(",
    "                    \"%s is derived from the argument %s\" % (name, seed[1])",
    "                )",
    "            seeds.append(args[seed[1]].to_bytes(seed[2], seed[3], signed=seed[4]))",
    "    if under is None:",
    "        return find_program_address(seeds, program_id)",
    "    if _hopper_builtins.isinstance(under, _hopper_builtins.str):",
    "        return find_program_address(seeds, under)",
    "    return find_program_address(",
    "        seeds,",
    "        _hopper_seed_account(",
    "            builder, under[1], accounts, program_id, args, _pending + (name,)",
    "        ),",
    "    )",
    "",
];

/// `account_metas`: every account of one call in the order the program
/// takes them, from the tables the builders carry. The client names no
/// transport, so an account is `(address, signer, writable)`.
const ACCOUNT_METAS: &[&str] = &[
    "",
    "def _hopper_passed_as(name, flags, passed):",
    "    \"\"\"The address and the signer flag of one account as it is passed.\"\"\"",
    "    variants = flags.get(\"variants\")",
    "    if variants is None:",
    "        return passed, flags[\"signer\"]",
    "    if not (",
    "        _hopper_builtins.isinstance(passed, _hopper_builtins.tuple)",
    "        and _hopper_builtins.len(passed) == 2",
    "        and passed[0] in variants",
    "    ):",
    "        raise _hopper_builtins.ValueError(",
    "            \"%s is passed as (variant, address), the variant one of %s\"",
    "            % (name, \", \".join(variants))",
    "        )",
    "    return passed[1], variants[passed[0]]",
    "",
    "",
    "def account_metas(builder, accounts, remaining_accounts=(), program_id=None, args=None):",
    "    \"\"\"The accounts of one call, in the order the program takes them.",
    "",
    "    `builder` is one of the `build_` functions. `accounts` maps each name",
    "    in its `ACCOUNT_ORDER` to an address, and each name in its",
    "    `ACCOUNT_GROUPS` to a list of groups, each a mapping from the group's",
    "    account names to addresses. Returns `(address, signer, writable)` for",
    "    each account. `remaining_accounts` are tuples of that shape and come",
    "    last. A count the program would refuse raises `ValueError`.",
    "",
    "    An account whose row has an `address` is one the program fixes. Leave",
    "    it out of `accounts` and the row's address goes in, as base58 text.",
    "    The same holds for an account of a group: leave it out of each group.",
    "    An account whose row says `program` is the program itself. Leave it",
    "    out and `program_id` goes in, when one is given.",
    "    An account whose row has `variants` is one of several account types.",
    "    Pass it as `(variant, address)`: a variant that signs makes it a signer.",
    "    An account whose row says `optional` may be left out. Leave it out of",
    "    `accounts`, or map it to `None`, and `program_id` goes in its place,",
    "    read-only and unsigned. That takes a `program_id`.",
    "    An account whose row has `seeds` is at an address the program derives.",
    "    Leave it out, or map it to `True`, and it is derived here, as 32",
    "    bytes. That takes a `program_id`, and `args` when a seed is an",
    "    argument: `args` maps each argument, by the name the builder takes",
    "    it by, to its value. One that may also be left out is derived for",
    "    `True` only, and `True` passes an optional account at its `address`.",
    "    A row with `under` beside its `seeds` is derived under that program,",
    "    as an associated token account is, and takes no `program_id`.",
    "    \"\"\"",
    "    metas = []",
    "    for name, flags in _hopper_builtins.getattr(builder, \"ACCOUNT_ORDER\", ()):",
    "        if flags.get(\"optional\") and accounts.get(name) is None:",
    "            if program_id is None:",
    "                raise _hopper_builtins.ValueError(",
    "                    \"%s is left out, which takes the program_id\" % name",
    "                )",
    "            metas.append((program_id, False, False))",
    "            continue",
    "        if \"seeds\" in flags and (",
    "            accounts.get(name) is None or accounts.get(name) is True",
    "        ):",
    "            address = find_account(builder, name, accounts, program_id, args)[0]",
    "            metas.append((address, flags[\"signer\"], flags[\"writable\"]))",
    "            continue",
    "        if name in accounts and accounts[name] is not True:",
    "            address = accounts[name]",
    "        elif \"address\" in flags:",
    "            address = flags[\"address\"]",
    "        elif flags.get(\"program\") and program_id is not None:",
    "            address = program_id",
    "        else:",
    "            address = accounts[name]",
    "        address, signer = _hopper_passed_as(name, flags, address)",
    "        if \"address\" in flags and address != flags[\"address\"]:",
    "            if _hopper_address_bytes(address) != _hopper_address_bytes(flags[\"address\"]):",
    "                raise _hopper_builtins.ValueError(\"wrong address for %s\" % name)",
    "        metas.append((address, signer, flags[\"writable\"]))",
    "    for name, group in _hopper_builtins.getattr(builder, \"ACCOUNT_GROUPS\", ()):",
    "        passed = accounts[name]",
    "        count = _hopper_builtins.len(passed)",
    "        if count < group[\"min\"] or count > group[\"max\"]:",
    "            raise _hopper_builtins.ValueError(",
    "                \"%s takes %d to %d, got %d\" % (name, group[\"min\"], group[\"max\"], count)",
    "            )",
    "        for keys in passed:",
    "            for account, flags in group[\"accounts\"]:",
    "                if account in keys or \"address\" not in flags:",
    "                    given = keys[account]",
    "                else:",
    "                    given = flags[\"address\"]",
    "                address, signer = _hopper_passed_as(account, flags, given)",
    "                metas.append((address, signer, flags[\"writable\"]))",
    "    most = _hopper_builtins.getattr(builder, \"REMAINING_ACCOUNTS_MAX\", 0)",
    "    if _hopper_builtins.len(remaining_accounts) > most:",
    "        raise _hopper_builtins.ValueError(",
    "            \"takes at most %d remaining accounts, got %d\"",
    "            % (most, _hopper_builtins.len(remaining_accounts))",
    "        )",
    "    metas.extend(remaining_accounts)",
    "    return metas",
];

/// The element of a vector argument that Python takes as a list of values:
/// `list[int]` or `list[bool]`. A `u8` element makes a byte string, and an
/// address or an element of the program's own type stays its encoded bytes,
/// as a fixed argument of the kind does.
fn py_vec_element(arg: &crate::ArgDescriptor) -> Option<&'static str> {
    crate::clientgen::vec_element_type(arg)
        .filter(|element| *element != "u8" && py_type(element) != "bytes")
}

/// The statements that append the variable `value`, one value of a fixed
/// size: a fixed argument, or one element of a vector.
fn fmt_fixed_value(
    f: &mut fmt::Formatter<'_>,
    name: &str,
    canonical: &str,
    size: u16,
    indent: &str,
    value: &str,
) -> fmt::Result {
    let canonical = crate::clientgen::canonical_wire_type(canonical);
    if py_type(canonical) == "bytes" {
        writeln!(
            f,
            "{indent}if not _hopper_builtins.isinstance({value}, (_hopper_builtins.bytes, _hopper_builtins.bytearray)) or _hopper_builtins.len({value}) != {size}:"
        )?;
        writeln!(
            f,
            "{indent}    raise _hopper_builtins.ValueError(\"{name} width mismatch\")"
        )?;
    }
    if matches!(canonical, "u128" | "i128") {
        writeln!(
            f,
            "{indent}parts.append({value}.to_bytes(16, \"little\", signed={}))",
            if canonical == "i128" { "True" } else { "False" }
        )
    } else {
        let fmt = struct_format(canonical, size);
        writeln!(f, "{indent}parts.append(struct.pack(\"{fmt}\", {value}))")
    }
}

fn fmt_instruction(
    f: &mut fmt::Formatter<'_>,
    prog: &ProgramManifest,
    ix: &InstructionDescriptor,
    names: &Roll,
) -> fmt::Result {
    let build = builder(names, ix);
    write!(f, "def {build}(")?;
    for (i, a) in ix.args.iter().enumerate() {
        if i > 0 {
            write!(f, ", ")?;
        }
        write!(f, "{}", parameter(a.name))?;
        let optional = crate::clientgen::option_value_type(a);
        let ty = match a.encoding {
            // A list of numbers or booleans when the manifest spells the
            // element. Otherwise one-byte elements are a byte string and
            // wider ones a list, each element its encoded bytes.
            ArgEncoding::BoundedVec { element_size, .. } => match (py_vec_element(a), element_size)
            {
                (Some("bool"), _) => "list[bool]",
                (Some(_), _) => "list[int]",
                (None, 1) => "bytes",
                (None, _) => "list[bytes]",
            },
            ArgEncoding::BoundedString { .. } => "str",
            // The rest of the data, as many bytes as there are.
            ArgEncoding::Rest => "bytes",
            ArgEncoding::Fixed => py_type(optional.unwrap_or(a.value_type())),
        };
        if optional.is_some() {
            // Quoted, so the annotation asks nothing of the interpreter.
            write!(f, ": \"{} | None\"", ty)?;
        } else {
            write!(f, ": {}", ty)?;
        }
    }
    writeln!(f, ") -> bytes:")?;
    writeln!(
        f,
        "    \"\"\"Assemble the raw instruction data for `{}`. tag={}\"\"\"",
        ix.name, ix.tag
    )?;
    write!(f, "    _hopper_args = (")?;
    for arg in ix.args {
        write!(f, "{}, ", parameter(arg.name))?;
    }
    writeln!(f, ")")?;
    writeln!(f, "    import builtins as _hopper_builtins")?;
    writeln!(f, "    import struct")?;
    writeln!(
        f,
        "    parts = [_hopper_builtins.bytes({:?})]",
        ix.discriminator
    )?;
    for (index, a) in ix.args.iter().enumerate() {
        writeln!(f, "    value = _hopper_args[{}]", index)?;
        match a.encoding {
            ArgEncoding::BoundedVec {
                max_len,
                element_size,
            } => {
                writeln!(f, "    if _hopper_builtins.len(value) > {}:", max_len)?;
                writeln!(
                    f,
                    "        raise _hopper_builtins.ValueError(\"{} exceeds capacity\")",
                    a.name
                )?;
                if element_size == 1 {
                    // A byte string is its own encoding. A list of one-byte
                    // strings is still taken.
                    writeln!(f, "    if _hopper_builtins.isinstance(value, (_hopper_builtins.bytes, _hopper_builtins.bytearray)):")?;
                    writeln!(
                        f,
                        "        value = [_hopper_builtins.bytes(value[i:i + 1]) for i in _hopper_builtins.range(_hopper_builtins.len(value))]"
                    )?;
                }
                if let Some(element) = py_vec_element(a) {
                    // Each value packed the way a fixed argument of the
                    // type is. An element already given as its encoded
                    // bytes, of the right width, goes in as it is.
                    writeln!(
                        f,
                        "    parts.append(struct.pack(\"<H\", _hopper_builtins.len(value)))"
                    )?;
                    writeln!(f, "    for item in value:")?;
                    writeln!(f, "        if _hopper_builtins.isinstance(item, (_hopper_builtins.bytes, _hopper_builtins.bytearray)):")?;
                    writeln!(
                        f,
                        "            if _hopper_builtins.len(item) != {element_size}:"
                    )?;
                    writeln!(
                        f,
                        "                raise _hopper_builtins.ValueError(\"{} element width mismatch\")",
                        a.name
                    )?;
                    writeln!(f, "            parts.append(_hopper_builtins.bytes(item))")?;
                    writeln!(f, "            continue")?;
                    fmt_fixed_value(f, a.name, element, element_size, "        ", "item")?;
                    continue;
                }
                writeln!(f, "    if _hopper_builtins.any(not _hopper_builtins.isinstance(item, (_hopper_builtins.bytes, _hopper_builtins.bytearray)) or _hopper_builtins.len(item) != {} for item in value):", element_size)?;
                writeln!(
                    f,
                    "        raise _hopper_builtins.ValueError(\"{} element width mismatch\")",
                    a.name
                )?;
                writeln!(
                    f,
                    "    parts.append(struct.pack(\"<H\", _hopper_builtins.len(value)))"
                )?;
                writeln!(
                    f,
                    "    parts.extend(_hopper_builtins.bytes(item) for item in value)"
                )?;
            }
            ArgEncoding::BoundedString { max_len } => {
                writeln!(
                    f,
                    "    encoded = value.encode(\"utf-8\", errors=\"strict\")"
                )?;
                writeln!(f, "    if _hopper_builtins.len(encoded) > {}:", max_len)?;
                writeln!(
                    f,
                    "        raise _hopper_builtins.ValueError(\"{} exceeds byte capacity\")",
                    a.name
                )?;
                writeln!(
                    f,
                    "    parts.append(struct.pack(\"<H\", _hopper_builtins.len(encoded)))"
                )?;
                writeln!(f, "    parts.append(encoded)")?;
            }
            // No count before it: the bytes run to the end of the data.
            ArgEncoding::Rest => {
                writeln!(f, "    if not _hopper_builtins.isinstance(value, (_hopper_builtins.bytes, _hopper_builtins.bytearray)):")?;
                writeln!(
                    f,
                    "        raise _hopper_builtins.ValueError(\"{} must be bytes\")",
                    a.name
                )?;
                writeln!(f, "    parts.append(_hopper_builtins.bytes(value))")?;
            }
            ArgEncoding::Fixed => match crate::clientgen::option_value_type(a) {
                // One tag byte, then the value's bytes, which are zero when
                // there is no value. The argument is the same size either
                // way, so what follows it does not move.
                Some(inner) => {
                    writeln!(f, "    if value is None:")?;
                    writeln!(
                        f,
                        "        parts.append(_hopper_builtins.bytes({}))",
                        a.size
                    )?;
                    writeln!(f, "    else:")?;
                    writeln!(f, "        parts.append(b\"\\x01\")")?;
                    fmt_fixed_value(f, a.name, inner, a.size - 1, "        ", "value")?;
                }
                None => fmt_fixed_value(f, a.name, a.value_type(), a.size, "    ", "value")?,
            },
        }
    }
    writeln!(f, "    return b\"\".join(parts)")?;

    // Account ordering doc. helpful for consumers since Python has no
    // statically typed AccountMeta.
    if !ix.accounts.is_empty() {
        // Program-derived accounts: the seed plan, in words. The row below
        // carries the same seeds for `account_metas` to derive from.
        for ae in ix.accounts {
            if crate::clientgen::account_is_derived(ix, ae) {
                write!(f, "\n# PDA ")?;
                crate::clientgen::write_seed_plan(f, ix, ae)?;
                write!(f, " (`account_metas` derives it when it is left out)")?;
            } else if let Some(recipe) = crate::clientgen::account_recipe(prog, ix, ae) {
                write!(f, "\n# PDA ")?;
                crate::clientgen::write_recipe_plan(f, ix, recipe)?;
                write!(f, " (`account_metas` derives it when it is left out)")?;
            }
        }
        writeln!(f, "\n{build}.ACCOUNT_ORDER = (")?;
        for (idx, ae) in ix.accounts.iter().enumerate() {
            // An account a complete write set clears goes read-only, as
            // it does in every client.
            let writable = ix.effective_writable(idx, ae.writable);
            write!(
                f,
                "    (\"{}\", {{\"writable\": {}, \"signer\": {}, \"layout\": \"{}\"",
                ae.name,
                if writable { "True" } else { "False" },
                if ae.signer { "True" } else { "False" },
                ae.layout_ref,
            )?;
            // The address the program fixes for the account, in base58.
            // `account_metas` uses it when the caller names no other.
            if let Some(address) = crate::clientgen::account_fixed_address(ae) {
                write!(f, ", \"address\": \"{address}\"")?;
            }
            // The program itself. `account_metas` writes the program id
            // it is given.
            if crate::clientgen::account_is_program(prog, ix, ae) {
                write!(f, ", \"program\": True")?;
            }
            // An account the caller may leave out. `account_metas` writes
            // the program id in its place.
            if crate::clientgen::account_is_optional(prog, ix, ae) {
                write!(f, ", \"optional\": True")?;
            }
            // The seeds of an address the program derives. `account_metas`
            // derives from them when the caller names no address.
            // An address recipe gives its own seeds, and the program
            // they are derived under.
            if crate::clientgen::account_is_derived(ix, ae) {
                write_row_seeds(f, ix, ae)?;
            } else if let Some(recipe) = crate::clientgen::account_recipe(prog, ix, ae) {
                write_recipe_seeds(f, ix, recipe)?;
            }
            // A choice the caller names: each variant, and whether it
            // signs.
            write_variants(f, crate::clientgen::account_asked_variants(prog, ix, ae))?;
            writeln!(f, "}}),")?;
        }
        writeln!(f, ")")?;
    }

    // What comes after them: the groups a caller passes by name, and how
    // many accounts are left for it to pass one by one.
    let py_bool = |flag: bool| if flag { "True" } else { "False" };
    let groups = ix.typed_groups();
    if ix.remaining_accounts.is_some() && ix.accounts.is_empty() {
        writeln!(f)?;
    }
    if !groups.is_empty() {
        writeln!(f, "{build}.ACCOUNT_GROUPS = (")?;
        for group in groups {
            writeln!(
                f,
                "    (\"{}\", {{\"group\": \"{}\", \"min\": {}, \"max\": {}, \"accounts\": (",
                group.name, group.group, group.min, group.max
            )?;
            for account in group.accounts {
                write!(
                    f,
                    "        (\"{}\", {{\"writable\": {}, \"signer\": {}",
                    account.name,
                    py_bool(account.writable),
                    py_bool(account.signer),
                )?;
                // The address the group fixes for the account, in base58.
                // `account_metas` uses it when a group names no other.
                if let Some(address) = crate::clientgen::group_account_fixed(group, account) {
                    write!(f, ", \"address\": \"{address}\"")?;
                }
                write_variants(f, crate::clientgen::group_asked_variants(group, account))?;
                writeln!(f, "}}),")?;
            }
            writeln!(f, "    )}}),")?;
        }
        writeln!(f, ")")?;
    }
    if ix.remaining_accounts.is_some() {
        writeln!(
            f,
            "{build}.REMAINING_ACCOUNTS_MAX = {}",
            ix.free_remaining().unwrap_or(0)
        )?;
    }
    // The decoder for the value the handler returns. The caller passes the
    // return data of a simulation, after checking that this program is the
    // one that set it.
    if let Some(returned) = ix.returns {
        let canonical = crate::clientgen::returned_read_type(&returned);
        writeln!(f)?;
        writeln!(
            f,
            "def {}(data: bytes) -> {}:",
            return_decoder(names, ix),
            py_type(canonical)
        )?;
        writeln!(
            f,
            "    \"\"\"The value `{}` returns, from the instruction's return data.\"\"\"",
            ix.name
        )?;
        writeln!(f, "    buf = bytes(data)")?;
        writeln!(f, "    if len(buf) != {}:", returned.size)?;
        writeln!(
            f,
            "        raise ValueError(\"{} returns {} bytes, got %d\" % len(buf))",
            ix.name, returned.size
        )?;
        writeln!(f, "    return {}", read_expr(canonical, returned.size, 0))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Events emitter (`events.py`)
// ---------------------------------------------------------------------------

/// Generates `events.py` content from a `ProgramManifest`.
pub struct PyEvents<'a>(pub &'a ProgramManifest);

impl<'a> fmt::Display for PyEvents<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_events(f, self.0, &module_names(self.0)?)
    }
}

fn write_events(f: &mut fmt::Formatter<'_>, prog: &ProgramManifest, names: &Roll) -> fmt::Result {
    writeln!(f, "\"\"\"Event decoders for program `{}`.\"\"\"", prog.name)?;
    writeln!(f, "from dataclasses import dataclass")?;
    writeln!(f, "from typing import ClassVar")?;
    writeln!(f, "import struct")?;
    writeln!(f)?;
    for e in prog.events {
        fmt_event(f, e, names)?;
        writeln!(f)?;
    }

    // Event tag → decoder table.
    writeln!(f, "EVENT_DECODERS: dict[int, type] = {{")?;
    for e in prog.events {
        writeln!(f, "    {}: {},", e.tag, event_class(names, e))?;
    }
    writeln!(f, "}}")?;
    Ok(())
}

fn fmt_event(f: &mut fmt::Formatter<'_>, e: &EventDescriptor, names: &Roll) -> fmt::Result {
    let class = event_class(names, e);
    writeln!(f, "@dataclass(frozen=True, slots=True)")?;
    writeln!(f, "class {class}:")?;
    writeln!(f, "    \"\"\"Event {} (tag={})\"\"\"", e.name, e.tag)?;
    writeln!(f, "    TAG: ClassVar[int] = {}", e.tag)?;
    writeln!(f, "    DATA_LEN: ClassVar[int] = {}", event_data_len(e))?;
    for fd in e.fields {
        writeln!(f, "    {}: {}", field(fd.name), py_type(fd.value_type()))?;
    }

    writeln!(f)?;
    writeln!(f, "    @classmethod")?;
    writeln!(f, "    def decode(cls, buf: bytes) -> \"{class}\":")?;
    writeln!(f, "        if len(buf) < cls.DATA_LEN:")?;
    writeln!(
        f,
        "            raise ValueError(\"event buffer too short\")"
    )?;
    writeln!(f, "        if buf[0] != cls.TAG:")?;
    writeln!(f, "            raise ValueError(\"event tag mismatch\")")?;
    let bound = locals(e.fields.iter().map(|fd| fd.name));
    for (fd, local) in e.fields.iter().zip(&bound) {
        let offset = fd.offset as usize + 1;
        writeln!(
            f,
            "        {local} = {}",
            read_expr(fd.value_type(), fd.size, offset)
        )?;
    }
    write!(f, "        return cls(")?;
    for (i, (fd, local)) in e.fields.iter().zip(&bound).enumerate() {
        if i > 0 {
            write!(f, ", ")?;
        }
        write!(f, "{}={local}", field(fd.name))?;
    }
    writeln!(f, ")")?;
    Ok(())
}

fn event_data_len(event: &EventDescriptor) -> usize {
    1 + event
        .fields
        .iter()
        .map(|field| field.offset as usize + field.size as usize)
        .max()
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Types emitter (`types.py`. shared scaffolding)
// ---------------------------------------------------------------------------

/// Generates the shared `types.py` content: header parser, fingerprint
/// assertion helper, and a single source-of-truth `DECODERS` union table.
pub struct PyTypes<'a>(pub &'a ProgramManifest);

impl<'a> fmt::Display for PyTypes<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "\"\"\"Shared Hopper client primitives for program `{}`.\"\"\"",
            self.0.name
        )?;
        writeln!(f, "from dataclasses import dataclass")?;
        writeln!(f)?;
        writeln!(
            f,
            "HEADER_LEN = 16  # disc(1) + version(1) + flags(2) + layout_id(8) + schema_epoch(4)"
        )?;
        writeln!(f, "LAYOUT_ID_OFFSET = 4")?;
        writeln!(f, "LAYOUT_ID_LENGTH = 8")?;
        writeln!(f)?;
        writeln!(f, "@dataclass(frozen=True, slots=True)")?;
        writeln!(f, "class HopperHeader:")?;
        writeln!(f, "    disc: int")?;
        writeln!(f, "    version: int")?;
        writeln!(f, "    flags: int")?;
        writeln!(f, "    layout_id: bytes")?;
        writeln!(f, "    schema_epoch: int")?;
        writeln!(f)?;
        writeln!(f, "    @classmethod")?;
        writeln!(f, "    def decode(cls, buf: bytes) -> \"HopperHeader\":")?;
        writeln!(f, "        if len(buf) < HEADER_LEN:")?;
        writeln!(
            f,
            "            raise ValueError(\"account too short for Hopper header\")"
        )?;
        writeln!(f, "        return cls(")?;
        writeln!(f, "            disc=buf[0],")?;
        writeln!(f, "            version=buf[1],")?;
        writeln!(f, "            flags=int.from_bytes(buf[2:4], \"little\"),")?;
        writeln!(f, "            layout_id=bytes(buf[LAYOUT_ID_OFFSET:LAYOUT_ID_OFFSET + LAYOUT_ID_LENGTH]),")?;
        writeln!(
            f,
            "            schema_epoch=int.from_bytes(buf[12:16], \"little\"),"
        )?;
        writeln!(f, "        )")?;
        writeln!(f)?;
        writeln!(
            f,
            "def assert_layout_id(buf: bytes, expected: bytes) -> None:"
        )?;
        writeln!(
            f,
            "    \"\"\"Raise if the account header's layout_id doesn't match `expected`.\"\"\""
        )?;
        writeln!(f, "    header = HopperHeader.decode(buf)")?;
        writeln!(f, "    if header.layout_id != expected:")?;
        writeln!(f, "        raise ValueError(f\"layout_id mismatch: expected {{expected.hex()}}, got {{header.layout_id.hex()}}\")")?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Package-level bundle (`__init__.py`)
// ---------------------------------------------------------------------------

/// Generates an `__init__.py` that re-exports the public surface of the
/// generated package.
pub struct PyIndex<'a>(pub &'a ProgramManifest);

impl<'a> fmt::Display for PyIndex<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "\"\"\"Auto-generated Python client for `{}`.\"\"\"",
            self.0.name
        )?;
        writeln!(f, "from .accounts import *  # noqa: F401,F403")?;
        writeln!(f, "from .instructions import *  # noqa: F401,F403")?;
        writeln!(f, "from .events import *  # noqa: F401,F403")?;
        writeln!(
            f,
            "from .types import HopperHeader, assert_layout_id  # noqa: F401"
        )?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Grand bundle: all-in-one emitter
// ---------------------------------------------------------------------------

/// Convenience emitter that produces a single concatenated Python file
/// combining every section above. Useful for CLI users who want one flat
/// file they can `cp` into their project.
pub struct PyClientGen<'a>(pub &'a ProgramManifest);

impl<'a> fmt::Display for PyClientGen<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let prog = self.0;
        roll::settled(f, crate::reserved::PYTHON_KEPT, |f, names| {
            write_module(f, prog, names)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        AccountEntry, ArgDescriptor, EventDescriptor, FieldDescriptor, FieldIntent,
        InstructionDescriptor, LayoutManifest,
    };

    fn sample_manifest() -> ProgramManifest {
        static LAYOUTS: [LayoutManifest; 1] = [sample_layout_static()];
        static ACCTS: [AccountEntry; 2] = [
            AccountEntry {
                name: "vault",
                writable: true,
                signer: false,
                layout_ref: "vault",
                seeds: &["b\"vault\"", "authority.key().as_ref()"],
                address: None,
                variants: &[],
            },
            // The account the vault's seed names.
            AccountEntry {
                name: "authority",
                writable: false,
                signer: true,
                layout_ref: "",
                seeds: &[],
                address: None,
                variants: &[],
            },
        ];
        static ARGS: [ArgDescriptor; 1] = [ArgDescriptor {
            name: "amount",
            canonical_type: "u64",
            size: 8,
            encoding: crate::ArgEncoding::Fixed,
            kind: crate::ArgKind::Undeclared,
        }];
        static IX: [InstructionDescriptor; 1] = [InstructionDescriptor {
            returns: None,
            name: "deposit",
            tag: 3,
            discriminator: &[3],
            args: &ARGS,
            accounts: &ACCTS,
            remaining_accounts: None,
            capabilities: &[],
            policy_pack: "",
            receipt_expected: true,
            strict_writes: false,
            write_ranges: &[],
            parametric_write_ranges: &[],
            mutation_complete: false,
            lamport_accounts: &[],
            cu_estimate: 0,
        }];
        static EV_F: [FieldDescriptor; 1] = [FieldDescriptor {
            name: "amount",
            canonical_type: "u64",
            size: 8,
            offset: 1,
            intent: FieldIntent::Balance,
            kind: crate::ArgKind::Undeclared,
        }];
        static EVENTS: [EventDescriptor; 1] = [EventDescriptor {
            name: "deposited",
            tag: 1,
            fields: &EV_F,
        }];

        ProgramManifest {
            errors: &[],
            name: "vault_program",
            version: "0.1.0",
            description: "",
            layouts: &LAYOUTS,
            layout_metadata: &[],
            instructions: &IX,
            events: &EVENTS,
            policies: &[],
            compatibility_pairs: &[],
            tooling_hints: &[],
            contexts: &[],
            address_recipes: &[],
        }
    }

    const fn sample_layout_static() -> LayoutManifest {
        const F: [FieldDescriptor; 2] = [
            FieldDescriptor {
                name: "authority",
                canonical_type: "Pubkey",
                size: 32,
                offset: 16,
                intent: FieldIntent::Authority,
                kind: crate::ArgKind::Undeclared,
            },
            FieldDescriptor {
                name: "balance",
                canonical_type: "u64",
                size: 8,
                offset: 48,
                intent: FieldIntent::Balance,
                kind: crate::ArgKind::Undeclared,
            },
        ];
        LayoutManifest {
            name: "vault",
            disc: 5,
            version: 1,
            layout_id: [1, 2, 3, 4, 5, 6, 7, 8],
            total_size: 64,
            has_dynamic_tail: false,
            field_count: 2,
            fields: &F,
        }
    }

    fn compact_manifest() -> ProgramManifest {
        static FIELDS: [FieldDescriptor; 1] = [FieldDescriptor {
            name: "balance",
            canonical_type: "u64",
            size: 8,
            offset: 1,
            intent: FieldIntent::Balance,
            kind: crate::ArgKind::Undeclared,
        }];
        static LAYOUTS: [LayoutManifest; 1] = [LayoutManifest {
            name: "compact_vault",
            disc: 11,
            version: 1,
            layout_id: [9, 8, 7, 6, 5, 4, 3, 2],
            total_size: 9,
            has_dynamic_tail: false,
            field_count: 1,
            fields: &FIELDS,
        }];
        ProgramManifest {
            errors: &[],
            name: "compact_program",
            version: "0.1.0",
            description: "",
            layouts: &LAYOUTS,
            layout_metadata: &[],
            instructions: &[],
            events: &[],
            policies: &[],
            compatibility_pairs: &[],
            tooling_hints: &[],
            contexts: &[],
            address_recipes: &[],
        }
    }

    fn dynamic_compact_manifest() -> ProgramManifest {
        let fixed = compact_manifest();
        let dynamic_layout = LayoutManifest {
            has_dynamic_tail: true,
            ..fixed.layouts[0]
        };
        ProgramManifest {
            errors: &[],
            layouts: alloc::boxed::Box::leak(alloc::boxed::Box::new([dynamic_layout])),
            ..fixed
        }
    }

    #[test]
    fn accounts_mentions_layout_id_and_fields() {
        let m = sample_manifest();
        let out = alloc::format!("{}", PyAccounts(&m));
        assert!(out.contains("class Vault"));
        assert!(out.contains("LAYOUT_ID"));
        assert!(out.contains("authority"));
        assert!(out.contains("balance"));
        assert!(out.contains("read_balance"));
    }

    #[test]
    fn compact_accounts_validate_exact_size_and_discriminator() {
        let m = compact_manifest();
        let out = alloc::format!("{}", PyAccounts(&m));
        assert!(out.contains("HAS_DYNAMIC_TAIL: ClassVar[bool] = False"));
        assert!(out.contains("if len(buf) < cls.TOTAL_SIZE:"));
        assert!(out.contains("if len(buf) != cls.TOTAL_SIZE:"));
        assert!(out.contains("if buf[0] != cls.DISC:"));
        assert!(!out.contains("actual_id = bytes(buf[LAYOUT_ID_OFFSET:LAYOUT_ID_OFFSET + 8])"));
    }

    #[test]
    fn compact_dynamic_accounts_accept_bytes_beyond_minimum_size() {
        let out = alloc::format!("{}", PyAccounts(&dynamic_compact_manifest()));
        assert!(out.contains("HAS_DYNAMIC_TAIL: ClassVar[bool] = True"));
        assert!(out.contains("if len(buf) < cls.TOTAL_SIZE:"));
        assert!(!out.contains("if len(buf) != cls.TOTAL_SIZE:"));
        assert!(out.contains("if buf[0] != cls.DISC:"));
    }

    #[test]
    fn flat_python_bundle_has_no_mid_file_future_imports_or_dataclass_constants() {
        let m = sample_manifest();
        let out = alloc::format!("{}", PyClientGen(&m));
        assert!(!out.contains("from __future__ import annotations"));
        assert!(out.contains("LAYOUT_ID: ClassVar[bytes]"));
        assert!(out.contains("TAG: ClassVar[int]"));
    }

    #[test]
    fn instructions_pack_tag_byte() {
        let m = sample_manifest();
        let out = alloc::format!("{}", PyInstructions(&m));
        assert!(out.contains("def build_deposit"));
        assert!(out.contains("bytes([3])"));
        assert!(out.contains("amount"));
        assert!(out.contains("build_deposit.ACCOUNT_ORDER = ("));
        assert!(!out.contains("build_\ndeposit.ACCOUNT_ORDER"));
    }

    /// An account a call may leave out says so in its row, and the module
    /// has `account_metas`, which writes the program id in its place.
    #[test]
    fn a_cleared_account_goes_read_only() {
        let mut manifest = sample_manifest();
        manifest.instructions = &crate::clientgen::CLEARED_INSTRUCTIONS;
        manifest.contexts = &[];
        let out = PyInstructions(&manifest).to_string();
        assert!(
            out.contains(
                "    (\"till\", {\"writable\": True, \"signer\": False, \"layout\": \"\"}),\n    (\"rules\", {\"writable\": False, \"signer\": False, \"layout\": \"\"}),\n"
            ),
            "{out}"
        );
    }

    #[test]
    fn an_account_may_be_left_out() {
        let mut manifest = sample_manifest();
        manifest.instructions = &crate::clientgen::OPTIONAL_INSTRUCTIONS;
        manifest.contexts = &crate::clientgen::OPTIONAL_CONTEXTS;
        let out = PyInstructions(&manifest).to_string();
        assert!(
            out.contains(
                "    (\"pilot\", {\"writable\": False, \"signer\": False, \"layout\": \"\", \"optional\": True, \"variants\": {\"Harbour\": True, \"Deckhand\": False}}),\n"
            ),
            "{out}"
        );
        assert!(
            out.contains(
                "    (\"almanac\", {\"writable\": False, \"signer\": False, \"layout\": \"\", \"address\": \"US517G5965aydkZ46HS38QLi7UQiSojurfbQfKCELFx\", \"optional\": True}),\n"
            ),
            "{out}"
        );
        assert!(
            out.contains(
                "    (\"master\", {\"writable\": False, \"signer\": True, \"layout\": \"\"}),\n"
            ),
            "{out}"
        );
        // Left out comes before the row's own address: an account that
        // may be left out is never filled in for the caller.
        let left_out = out
            .find("        if flags.get(\"optional\") and accounts.get(name) is None:\n")
            .expect("the rule");
        let fixed = out
            .find("        elif \"address\" in flags:\n")
            .expect("the rule");
        assert!(left_out < fixed, "{out}");
        assert!(
            out.contains(
                "            metas.append((program_id, False, False))\n            continue\n"
            ),
            "{out}"
        );
    }

    /// An optional argument is a value or `None`, and takes the same bytes
    /// either way: the tag, then the value or zeros.
    #[test]
    fn an_optional_argument_is_a_value_or_none() {
        static ARGS: [ArgDescriptor; 3] = [
            ArgDescriptor {
                name: "every",
                canonical_type: "Option<u64>",
                size: 9,
                encoding: crate::ArgEncoding::Fixed,
                kind: crate::ArgKind::Undeclared,
            },
            ArgDescriptor {
                name: "delegate",
                canonical_type: "Option<Pubkey>",
                size: 33,
                encoding: crate::ArgEncoding::Fixed,
                kind: crate::ArgKind::Undeclared,
            },
            ArgDescriptor {
                name: "slot",
                canonical_type: "u8",
                size: 1,
                encoding: crate::ArgEncoding::Fixed,
                kind: crate::ArgKind::Undeclared,
            },
        ];
        static IX: [InstructionDescriptor; 1] = [InstructionDescriptor {
            returns: None,
            name: "tune",
            tag: 4,
            discriminator: &[4],
            args: &ARGS,
            accounts: &[],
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
        let mut m = sample_manifest();
        m.instructions = &IX;
        let out = alloc::format!("{}", PyInstructions(&m));
        assert!(
            out.contains(
                "def build_tune(every: \"int | None\", delegate: \"bytes | None\", slot: int) -> bytes:"
            ),
            "{out}"
        );
        assert!(
            out.contains(
                "    value = _hopper_args[0]\n    if value is None:\n        \
                 parts.append(_hopper_builtins.bytes(9))\n    else:\n        \
                 parts.append(b\"\\x01\")\n        \
                 parts.append(struct.pack(\"<Q\", value))\n"
            ),
            "{out}"
        );
        // The value is checked like any other of its type, at its own width.
        assert!(
            out.contains(
                "    if value is None:\n        parts.append(_hopper_builtins.bytes(33))\n    \
                 else:\n        parts.append(b\"\\x01\")\n        \
                 if not _hopper_builtins.isinstance(value, (_hopper_builtins.bytes, _hopper_builtins.bytearray)) \
                 or _hopper_builtins.len(value) != 32:\n            \
                 raise _hopper_builtins.ValueError(\"delegate width mismatch\")\n        \
                 parts.append(struct.pack(\"<32s\", value))\n"
            ),
            "{out}"
        );
        // An argument that is not optional is written as it was.
        assert!(
            out.contains(
                "    value = _hopper_args[2]\n    parts.append(struct.pack(\"<B\", value))\n"
            ),
            "{out}"
        );
    }

    /// A trailing `&[u8]` is the rest of the data: `bytes` of any length,
    /// appended with no count before them.
    #[test]
    fn the_rest_of_the_data_is_appended() {
        let mut m = sample_manifest();
        m.instructions = &crate::clientgen::REST_INSTRUCTIONS;
        let out = PyInstructions(&m).to_string();
        assert!(
            out.contains("def build_note(rest: bytes) -> bytes:"),
            "{out}"
        );
        assert!(
            out.contains("def build_label(amount: int, name: str, memo: bytes) -> bytes:"),
            "{out}"
        );
        assert!(
            out.contains("        raise _hopper_builtins.ValueError(\"rest must be bytes\")\n    parts.append(_hopper_builtins.bytes(value))\n"),
            "{out}"
        );
        // The old output: a fixed argument of no bytes.
        assert!(!out.contains("rest width mismatch"), "{out}");
    }

    /// The seeds of an address seeded by integer arguments, in words
    /// above the table and in the row `account_metas` derives from: which
    /// argument, how wide it is, which end comes first and whether it is
    /// signed. An address with a seed the client cannot name has neither,
    /// and stays the caller's to pass.
    #[test]
    fn the_seed_plan_names_integer_arguments() {
        let mut m = sample_manifest();
        m.instructions = &crate::clientgen::SEEDED_INSTRUCTIONS;
        let out = PyClientGen(&m).to_string();
        for line in [
            "leaf: literal \"leaf\", account clerk, arg aisle as u16 little-endian, arg serial as u64 big-endian (`account_metas` derives it when it is left out)\n",
            "tray: account leaf, arg tilt as i32 little-endian, arg mass as u128 big-endian, arg grade as u8 little-endian (`account_metas` derives it when it is left out)\n",
            "rack: arg nudge as i8 big-endian, arg drift as i16 big-endian, arg count as u32 little-endian, arg delta as i64 little-endian, arg debt as i128 little-endian (`account_metas` derives it when it is left out)\n",
        ] {
            assert!(out.contains(line), "{line}\n{out}");
        }
        for absent in ["PDA chit:", "PDA stub:", "PDA slip:"] {
            assert!(!out.contains(absent), "{absent}\n{out}");
        }
        assert_eq!(out.matches("# PDA ").count(), 3, "{out}");
        for row in [
            "    (\"leaf\", {\"writable\": True, \"signer\": False, \"layout\": \"\", \"seeds\": ((\"bytes\", b\"leaf\"), (\"account\", \"clerk\"), (\"arg\", \"aisle\", 2, \"little\", False), (\"arg\", \"serial\", 8, \"big\", False),)}),\n",
            "    (\"tray\", {\"writable\": True, \"signer\": False, \"layout\": \"\", \"seeds\": ((\"account\", \"leaf\"), (\"arg\", \"tilt\", 4, \"little\", True), (\"arg\", \"mass\", 16, \"big\", False), (\"arg\", \"grade\", 1, \"little\", False),)}),\n",
            "    (\"rack\", {\"writable\": True, \"signer\": False, \"layout\": \"\", \"seeds\": ((\"arg\", \"nudge\", 1, \"big\", True), (\"arg\", \"drift\", 2, \"big\", True), (\"arg\", \"count\", 4, \"little\", False), (\"arg\", \"delta\", 8, \"little\", True), (\"arg\", \"debt\", 16, \"little\", True),)}),\n",
            "    (\"chit\", {\"writable\": True, \"signer\": False, \"layout\": \"\"}),\n",
            "    (\"stub\", {\"writable\": True, \"signer\": False, \"layout\": \"\"}),\n",
            "    (\"slip\", {\"writable\": True, \"signer\": False, \"layout\": \"\"}),\n",
        ] {
            assert!(out.contains(row), "{row}\n{out}");
        }
        assert_eq!(out.matches("\"seeds\": (").count(), 3, "{out}");
    }

    /// The module derives an address the way the runtime does, with the
    /// standard library alone: the hash of the seeds, a bump, the program
    /// and a marker, for the highest bump whose hash is off the curve. An
    /// account left out of the call is derived, and so is one mapped to
    /// `True`, which is how an account that may also be left out asks.
    #[test]
    fn a_derived_address_is_found_by_the_module() {
        let mut manifest = sample_manifest();
        manifest.instructions = &crate::clientgen::OPTIONAL_INSTRUCTIONS;
        manifest.contexts = &crate::clientgen::OPTIONAL_CONTEXTS;
        let out = PyInstructions(&manifest).to_string();
        assert!(
            out.contains(
                "    (\"berth\", {\"writable\": True, \"signer\": False, \"layout\": \"\", \"seeds\": ((\"bytes\", b\"berth\"), (\"account\", \"pilot\"),)}),\n"
            ),
            "{out}"
        );
        for line in [
            "import hashlib as _hopper_hashlib\n",
            "_HOPPER_P = 2**255 - 19\n",
            "def find_program_address(seeds, program_id):\n",
            "    for bump in _hopper_builtins.range(255, 0, -1):\n",
            "            head + _hopper_builtins.bytes([bump]) + program + b\"ProgramDerivedAddress\"\n",
            "        if not _hopper_on_curve(found):\n            return found, bump\n",
            "def find_account(builder, name, accounts, program_id, args=None, _pending=()):\n",
            "def account_metas(builder, accounts, remaining_accounts=(), program_id=None, args=None):\n",
            "            address = find_account(builder, name, accounts, program_id, args)[0]\n",
        ] {
            assert_eq!(out.matches(line).count(), 1, "{line}\n{out}");
        }
        // Left out, then derived, then what the caller passes: an account
        // that may be left out is never derived unasked, and an address
        // the caller names is used as it is.
        let left_out = out
            .find("        if flags.get(\"optional\") and accounts.get(name) is None:\n")
            .expect("the rule");
        let derived = out
            .find("        if \"seeds\" in flags and (\n            accounts.get(name) is None or accounts.get(name) is True\n        ):\n")
            .expect("the rule");
        let passed = out
            .find("        if name in accounts and accounts[name] is not True:\n")
            .expect("the rule");
        assert!(left_out < derived && derived < passed, "{out}");
        // A seed that names an account left out is the program's address.
        assert!(
            out.contains(
                "    if left_out or flags.get(\"program\"):\n        if program_id is None:\n            raise _hopper_builtins.ValueError(\n                \"%s is the program's own address, which takes the program_id\" % name\n            )\n        return _hopper_address_bytes(program_id)\n"
            ),
            "{out}"
        );
        // Every builtin goes through the module's own name for them, so a
        // program's `bytes` or `range` shadows nothing.
        for bare in [
            " range(",
            " bytes(",
            " len(",
            " isinstance(",
            " pow(",
            " any(",
        ] {
            let helpers = &out[out.find("_HOPPER_P = ").expect("the helpers")..];
            assert!(!helpers.contains(bare), "{bare}\n{out}");
        }
    }

    /// An address recipe places what a row cannot, and the row says how:
    /// its seeds, an address among them in base58, and `under` for the
    /// program they are derived under. `find_account` reads all three.
    #[test]
    fn a_recipe_address_is_a_row_with_the_program_it_is_under() {
        use crate::clientgen::{
            PRESS_GUILD, PRESS_INSTRUCTIONS, PRESS_RECIPES, PRESS_TOKENS, PRESS_TOKEN_ACCOUNTS,
        };
        let mut m = sample_manifest();
        m.instructions = &PRESS_INSTRUCTIONS;
        m.contexts = &[];
        m.address_recipes = &PRESS_RECIPES;
        let out = PyClientGen(&m).to_string();
        let tokens = crate::Base58Address(PRESS_TOKENS);
        let token_accounts = crate::Base58Address(PRESS_TOKEN_ACCOUNTS);
        let guild = crate::Base58Address(PRESS_GUILD);
        for row in [
            "    (\"tally\", {\"writable\": True, \"signer\": False, \"layout\": \"\", \"seeds\": ((\"bytes\", b\"tally\"), (\"account\", \"basket\"),)}),\n".to_string(),
            format!("    (\"basket\", {{\"writable\": True, \"signer\": False, \"layout\": \"\", \"seeds\": ((\"account\", \"grower\"), (\"address\", \"{tokens}\"), (\"account\", \"fruit\"),), \"under\": \"{token_accounts}\"}}),\n"),
            "    (\"cask\", {\"writable\": True, \"signer\": False, \"layout\": \"\", \"seeds\": ((\"bytes\", b\"cask\"), (\"account\", \"grower\"), (\"arg\", \"batch\", 2, \"big\", False),), \"under\": (\"account\", \"cellar\")}),\n".to_string(),
            format!("    (\"vat\", {{\"writable\": True, \"signer\": False, \"layout\": \"\", \"seeds\": ((\"account\", \"press_house\"), (\"address\", \"{tokens}\"), (\"account\", \"fruit\"),), \"under\": \"{token_accounts}\"}}),\n"),
            format!("    (\"ledger\", {{\"writable\": True, \"signer\": False, \"layout\": \"\", \"seeds\": ((\"bytes\", b\"ledger\"), (\"address\", \"{guild}\"),)}}),\n"),
            // The plan in words, above the rows.
            format!("# PDA basket: account grower, address {tokens}, account fruit, under {token_accounts} (`account_metas` derives it when it is left out)\n"),
            "# PDA cask: literal \"cask\", account grower, arg batch as u16 big-endian, under account cellar (`account_metas` derives it when it is left out)\n".to_string(),
        ] {
            assert!(out.contains(&row), "{row}\n{out}");
        }
        // The program a row is under, and a seed that is an address.
        for line in [
            "    under = flags.get(\"under\")\n    if under is None and program_id is None:\n",
            "        elif seed[0] == \"address\":\n            seeds.append(_hopper_address_bytes(seed[1]))\n",
            "    if under is None:\n        return find_program_address(seeds, program_id)\n    if _hopper_builtins.isinstance(under, _hopper_builtins.str):\n        return find_program_address(seeds, under)\n    return find_program_address(\n        seeds,\n        _hopper_seed_account(\n            builder, under[1], accounts, program_id, args, _pending + (name,)\n        ),\n    )\n",
        ] {
            assert!(out.contains(line), "{line}\n{out}");
        }

        // Bytes Python does not take between quotes go in hexadecimal.
        static ODD: [RecipeSeed<'static>; 2] = [
            RecipeSeed::Bytes(&[0, 0xff, b'"']),
            RecipeSeed::Bytes(b"it's {7}"),
        ];
        let mut recipes = PRESS_RECIPES;
        recipes[3].seeds = &ODD;
        m.address_recipes = alloc::boxed::Box::leak(alloc::boxed::Box::new(recipes));
        let odd = PyClientGen(&m).to_string();
        assert!(
            odd.contains(
                "\"seeds\": ((\"bytes\", _hopper_builtins.bytes.fromhex(\"00ff22\")), (\"bytes\", b\"it's {7}\"),)}),\n"
            ),
            "{odd}"
        );

        // With no recipe the four rows place nothing.
        m.address_recipes = &[];
        let bare = PyClientGen(&m).to_string();
        assert!(
            bare.contains(
                "    (\"basket\", {\"writable\": True, \"signer\": False, \"layout\": \"\"}),\n"
            ),
            "{bare}"
        );
        assert!(!bare.contains("\"under\": "), "{bare}");
    }

    /// A seed can name an account that may be left out and that the
    /// module places: one it derives, or one at an address the program
    /// fixes. The rows say which, and the module reads the mapping: `True`
    /// is the account at the place the module knows, and nothing or `None`
    /// is the program's address, in the account's slot and in the seed.
    #[test]
    fn a_seed_names_a_placed_account_that_is_left_out() {
        let mut m = sample_manifest();
        m.instructions = &crate::clientgen::SOUNDING_INSTRUCTIONS;
        m.contexts = &crate::clientgen::SOUNDING_CONTEXTS;
        let out = PyInstructions(&m).to_string();
        for row in [
            "    (\"lead\", {\"writable\": False, \"signer\": False, \"layout\": \"\", \"optional\": True, \"seeds\": ((\"bytes\", b\"lead\"), (\"account\", \"mate\"),)}),\n",
            "    (\"log\", {\"writable\": False, \"signer\": False, \"layout\": \"\", \"seeds\": ((\"bytes\", b\"log\"), (\"account\", \"lead\"),)}),\n",
            "    (\"chart\", {\"writable\": False, \"signer\": False, \"layout\": \"\", \"address\": \"US517G5965aydkZ46HS38QLi7UQiSojurfbQfKCELFx\", \"optional\": True}),\n",
            "    (\"mark\", {\"writable\": False, \"signer\": False, \"layout\": \"\", \"seeds\": ((\"bytes\", b\"mark\"), (\"account\", \"chart\"),)}),\n",
        ] {
            assert!(out.contains(row), "{row}\n{out}");
        }
        // What a seed's account is: the address passed, then the place
        // the module knows unless it is left out, then the program.
        assert!(
            out.contains(
                "    left_out = flags.get(\"optional\") and passed is None\n    if \"seeds\" in flags and not left_out:\n        return find_account(builder, name, accounts, program_id, args, pending)[0]\n    if \"address\" in flags and not left_out:\n        return _hopper_address_bytes(flags[\"address\"])\n    if left_out or flags.get(\"program\"):\n        if program_id is None:\n            raise _hopper_builtins.ValueError(\n                \"%s is the program's own address, which takes the program_id\" % name\n            )\n        return _hopper_address_bytes(program_id)\n"
            ),
            "{out}"
        );
        // `True` is not an address: it asks for the row's.
        assert!(
            out.contains("        if name in accounts and accounts[name] is not True:\n"),
            "{out}"
        );
    }

    /// An account seeded by itself, or by one that it seeds, has a row
    /// with no seeds: the caller passes it. A row whose seed is listed
    /// later keeps its seeds, and `find_account` goes to that one first.
    #[test]
    fn an_account_whose_seeds_lead_back_to_it_has_no_seeds() {
        let mut m = sample_manifest();
        m.instructions = &crate::clientgen::RELAY_INSTRUCTIONS;
        let out = PyInstructions(&m).to_string();
        for row in [
            "    (\"baton\", {\"writable\": False, \"signer\": False, \"layout\": \"\", \"seeds\": ((\"bytes\", b\"baton\"), (\"account\", \"leg\"),)}),\n",
            "    (\"leg\", {\"writable\": False, \"signer\": False, \"layout\": \"\", \"seeds\": ((\"bytes\", b\"leg\"), (\"account\", \"team\"),)}),\n",
            "    (\"mirror\", {\"writable\": False, \"signer\": False, \"layout\": \"\"}),\n",
            "    (\"glass\", {\"writable\": False, \"signer\": False, \"layout\": \"\"}),\n",
            "    (\"echo\", {\"writable\": False, \"signer\": False, \"layout\": \"\"}),\n",
            "    (\"shade\", {\"writable\": False, \"signer\": False, \"layout\": \"\", \"seeds\": ((\"bytes\", b\"shade\"), (\"account\", \"mirror\"),)}),\n",
        ] {
            assert!(out.contains(row), "{row}\n{out}");
        }
    }

    /// A seed that is not printable ASCII is written as hex, and so are
    /// the bytes of a hex seed.
    #[test]
    fn a_seed_python_cannot_quote_is_hex() {
        static ACCOUNTS: [crate::AccountEntry; 2] = [
            crate::AccountEntry {
                name: "hold",
                writable: true,
                signer: false,
                layout_ref: "",
                seeds: &["b\"caf\u{e9}\"", "0xDEAD"],
                address: None,
                variants: &[],
            },
            crate::AccountEntry {
                name: "lid",
                writable: false,
                signer: false,
                layout_ref: "",
                seeds: &["b\"lid\""],
                address: None,
                variants: &[],
            },
        ];
        let mut m = sample_manifest();
        static STOW: [InstructionDescriptor; 1] = [InstructionDescriptor {
            returns: None,
            name: "stow",
            tag: 3,
            discriminator: &[3],
            args: &[],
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
        m.instructions = &STOW;
        let out = PyInstructions(&m).to_string();
        assert!(
            out.contains(
                "\"seeds\": ((\"bytes\", _hopper_builtins.bytes.fromhex(\"636166c3a9\")), (\"bytes\", _hopper_builtins.bytes.fromhex(\"dead\")),)}),\n"
            ),
            "{out}"
        );
        // One seed is still a tuple.
        assert!(
            out.contains("\"seeds\": ((\"bytes\", b\"lid\"),)}),\n"),
            "{out}"
        );
    }

    /// A vector whose element the manifest spells as a number or a boolean
    /// is a list of them, each packed the way a fixed argument of the type
    /// is. An address stays `bytes`, as a fixed one does.
    #[test]
    fn vector_elements_are_typed() {
        let mut m = sample_manifest();
        m.instructions = &crate::clientgen::VECTOR_INSTRUCTIONS;
        let out = PyInstructions(&m).to_string();
        assert!(
            out.contains(
                "def build_tally(weights: list[int], deltas: list[int], flags: list[bool], \
                 members: list[bytes], totals: list[int], steps: list[int], nudges: list[int], route: bytes, \
                 orders: list[bytes]) -> bytes:"
            ),
            "{out}"
        );
        assert!(
            out.contains(
                "    parts.append(struct.pack(\"<H\", _hopper_builtins.len(value)))\n    \
                 for item in value:\n        \
                 if _hopper_builtins.isinstance(item, (_hopper_builtins.bytes, _hopper_builtins.bytearray)):\n            \
                 if _hopper_builtins.len(item) != 8:\n                \
                 raise _hopper_builtins.ValueError(\"weights element width mismatch\")\n            \
                 parts.append(_hopper_builtins.bytes(item))\n            \
                 continue\n        \
                 parts.append(struct.pack(\"<Q\", item))\n"
            ),
            "{out}"
        );
        assert!(
            out.contains("        parts.append(struct.pack(\"<i\", item))\n"),
            "{out}"
        );
        assert!(
            out.contains("        parts.append(struct.pack(\"<?\", item))\n"),
            "{out}"
        );
        assert!(
            out.contains("        parts.append(item.to_bytes(16, \"little\", signed=False))\n"),
            "{out}"
        );
        assert!(
            out.contains("        parts.append(struct.pack(\"<H\", item))\n"),
            "{out}"
        );
        // Signed bytes are numbers too, and a byte string is still taken for
        // them: it becomes one-byte elements, which go in as they are.
        assert!(
            out.contains("        parts.append(struct.pack(\"<b\", item))\n"),
            "{out}"
        );
        assert_eq!(
            out.matches("        value = [_hopper_builtins.bytes(value[i:i + 1]) for i in")
                .count(),
            3,
            "{out}"
        );
        // The bytes forms are measured as they were.
        assert!(
            out.contains("_hopper_builtins.len(item) != 32 for item in value):"),
            "{out}"
        );
        assert!(
            out.contains("_hopper_builtins.len(item) != 10 for item in value):"),
            "{out}"
        );
    }

    #[test]
    fn instructions_document_pda_seed_plan() {
        // The seed plan is a comment above the table, and the row carries
        // the same seeds for `account_metas`.
        let m = sample_manifest();
        let out = alloc::format!("{}", PyInstructions(&m));
        assert!(out.contains(
            "# PDA vault: literal \"vault\", account authority (`account_metas` derives it when it is left out)\n"
        ));
        // The account stays in ACCOUNT_ORDER: a caller may still pass it.
        assert!(
            out.contains(
                "(\"vault\", {\"writable\": True, \"signer\": False, \"layout\": \"vault\", \"seeds\": ((\"bytes\", b\"vault\"), (\"account\", \"authority\"),)}),\n"
            ),
            "{out}"
        );
    }

    #[test]
    fn events_decoder_table_present() {
        let m = sample_manifest();
        let out = alloc::format!("{}", PyEvents(&m));
        assert!(out.contains("class Deposited"));
        assert!(out.contains("EVENT_DECODERS"));
        assert!(out.contains("1: Deposited"));
        assert!(out.contains("DATA_LEN: ClassVar[int] = 10"));
        assert!(out.contains("if len(buf) < cls.DATA_LEN:"));
        assert!(out.contains("if buf[0] != cls.TAG:"));
        assert!(out.contains("struct.unpack_from(\"<Q\", buf, 2)[0]"));
    }

    #[test]
    fn types_header_matches_runtime_offsets() {
        let m = sample_manifest();
        let out = alloc::format!("{}", PyTypes(&m));
        assert!(out.contains("HEADER_LEN = 16"));
        assert!(out.contains("LAYOUT_ID_OFFSET = 4"));
        assert!(out.contains("LAYOUT_ID_LENGTH = 8"));
        assert!(out.contains("flags=int.from_bytes(buf[2:4], \"little\")"));
        assert!(out.contains(
            "layout_id=bytes(buf[LAYOUT_ID_OFFSET:LAYOUT_ID_OFFSET + LAYOUT_ID_LENGTH])"
        ));
        assert!(out.contains("schema_epoch=int.from_bytes(buf[12:16], \"little\")"));
        assert!(!out.contains("HEADER_LEN = 12"));
        assert!(!out.contains("layout_id=bytes(buf[4:12])"));
    }

    #[test]
    fn account_groups_are_tables_the_module_can_lay_out() {
        let mut m = sample_manifest();
        m.instructions = &crate::clientgen::GROUP_INSTRUCTIONS;
        let out = alloc::format!("{}", PyInstructions(&m));

        // The groups take every remaining account, so none is left.
        assert!(
            out.contains(
                "build_pay_titles.ACCOUNT_ORDER = (\n    (\"press\", {\"writable\": True, \"signer\": False, \"layout\": \"\"}),\n)\nbuild_pay_titles.ACCOUNT_GROUPS = (\n    (\"titles\", {\"group\": \"Title\", \"min\": 0, \"max\": 6, \"accounts\": (\n        (\"book\", {\"writable\": True, \"signer\": False}),\n        (\"author_wallet\", {\"writable\": True, \"signer\": False}),\n    )}),\n)\nbuild_pay_titles.REMAINING_ACCOUNTS_MAX = 0\n"
            ),
            "{out}"
        );
        // Two groups, in the order the program takes them, and four
        // accounts after both.
        assert!(
            out.contains(
                "    (\"titles\", {\"group\": \"Title\", \"min\": 3, \"max\": 3, \"accounts\": (\n"
            ),
            "{out}"
        );
        assert!(
            out.contains(
                "    (\"witnesses\", {\"group\": \"Witness\", \"min\": 1, \"max\": 2, \"accounts\": (\n        (\"witness\", {\"writable\": False, \"signer\": True}),\n    )}),\n)\nbuild_sign_off.REMAINING_ACCOUNTS_MAX = 4\n"
            ),
            "{out}"
        );
        // Remaining accounts with no groups in front of them.
        assert!(
            out.contains(
                "build_route.ACCOUNT_ORDER = (\n    (\"press\", {\"writable\": True, \"signer\": False, \"layout\": \"\"}),\n)\nbuild_route.REMAINING_ACCOUNTS_MAX = 8\n"
            ),
            "{out}"
        );
        assert!(!out.contains("build_route.ACCOUNT_GROUPS"), "{out}");
        // One function lays out any of them.
        assert_eq!(
            out.matches(
                "def account_metas(builder, accounts, remaining_accounts=(), program_id=None, args=None):"
            )
            .count(),
            1,
            "{out}"
        );
    }

    #[test]
    fn a_module_with_no_remaining_accounts_is_what_it_was() {
        // Every account of this one is the caller's to pass.
        let mut m = sample_manifest();
        m.instructions = &crate::clientgen::CLEARED_INSTRUCTIONS;
        let out = alloc::format!("{}", PyInstructions(&m));
        assert!(!out.contains("account_metas"), "{out}");
        assert!(!out.contains("find_program_address"), "{out}");
        assert!(!out.contains("hashlib"), "{out}");
        assert!(!out.contains("ACCOUNT_GROUPS"), "{out}");
        assert!(!out.contains("REMAINING_ACCOUNTS_MAX"), "{out}");
    }

    #[test]
    fn a_fixed_address_is_in_the_table_and_filled_in() {
        let mut m = sample_manifest();
        m.instructions = &crate::clientgen::FIXED_INSTRUCTIONS;
        let out = alloc::format!("{}", PyInstructions(&m));
        assert!(
            out.contains(
                "build_open.ACCOUNT_ORDER = (\n    (\"payer\", {\"writable\": True, \"signer\": True, \"layout\": \"\"}),\n    (\"ledger\", {\"writable\": True, \"signer\": False, \"layout\": \"\", \"seeds\": ((\"bytes\", b\"ledger\"), (\"account\", \"token_program\"),)}),\n    (\"token_program\", {\"writable\": False, \"signer\": False, \"layout\": \"\", \"address\": \"TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA\"}),\n    (\"system_program\", {\"writable\": False, \"signer\": False, \"layout\": \"\", \"address\": \"11111111111111111111111111111111\"}),\n)\n"
            ),
            "{out}"
        );
        // The module can lay the accounts out, which is what fills the
        // address in. One the caller names wins.
        assert_eq!(
            out.matches(
                "def account_metas(builder, accounts, remaining_accounts=(), program_id=None, args=None):"
            )
            .count(),
            1,
            "{out}"
        );
        assert!(
            out.contains(
                "        if name in accounts and accounts[name] is not True:\n            address = accounts[name]\n        elif \"address\" in flags:\n            address = flags[\"address\"]\n        elif flags.get(\"program\") and program_id is not None:\n            address = program_id\n        else:\n            address = accounts[name]\n"
            ),
            "{out}"
        );
    }

    /// A program whose layouts are named as the module's own class, a
    /// name it imports, a word of Python and an exception it raises.
    fn shadowing_manifest() -> ProgramManifest {
        const fn named(name: &'static str, disc: u8) -> LayoutManifest {
            let mut layout = sample_layout_static();
            layout.name = name;
            layout.disc = disc;
            layout
        }
        static LAYOUTS: [LayoutManifest; 5] = [
            named("HopperHeader", 1),
            named("ClassVar", 2),
            named("True", 3),
            named("ValueError", 4),
            named("Vault", 5),
        ];
        let mut manifest = sample_manifest();
        manifest.layouts = &LAYOUTS;
        manifest
    }

    /// What a module binds at its top level, in the order it is written:
    /// classes, functions, constants and imports.
    fn top_level_names(out: &str) -> Vec<String> {
        let ident = |text: &str| -> String {
            text.chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect()
        };
        let mut names = Vec::new();
        for line in out.lines() {
            if let Some(rest) = line.strip_prefix("class ").or(line.strip_prefix("def ")) {
                names.push(ident(rest));
            } else if let Some(rest) = line.strip_prefix("import ") {
                let bound = rest.rsplit(" as ").next().unwrap();
                names.push(ident(bound));
            } else if line.starts_with("from ") {
                let imported = line.split(" import ").nth(1).unwrap();
                names.extend(imported.split(", ").map(ident));
            } else {
                // `NAME = ..` or `NAME: type = ..`. An attribute set on a
                // builder (`build_open.ACCOUNT_ORDER = ..`) binds nothing.
                let name = ident(line);
                let rest = &line[name.len()..];
                if !name.is_empty() && (rest.starts_with(" = ") || rest.starts_with(": ")) {
                    names.push(name);
                }
            }
        }
        names
    }

    /// Python takes a second binding of a name without a word. An event
    /// and an account of one name were both `class Stake`, and decoding
    /// an account ran the event's decoder.
    #[test]
    fn two_names_of_one_spelling_are_set_apart() {
        let out = alloc::format!("{}", PyClientGen(&crate::roll::crowded()));
        for line in [
            // The layout was first to ask for the class.
            "class Stake:\n    \"\"\"Decoder for the `Stake` account. total_size=56\"\"\"\n",
            "class Stake_:\n    \"\"\"Event stake (tag=5)\"\"\"\n",
            "    def decode(cls, buf: bytes) -> \"Stake_\":\n",
            "EVENT_DECODERS: dict[int, type] = {\n    5: Stake_,\n}\n",
            // A key is text, and text is the program's name.
            "    \"Stake\": (7, bytes([",
            // Nothing is in the way of these.
            "class Instruction:\n",
            "class StakeArgs:\n",
            "class Header:\n",
            "def build_stake(amount: int) -> bytes:\n",
            "build_stake.ACCOUNT_ORDER = (\n",
        ] {
            assert_eq!(out.matches(line).count(), 1, "{line}\n{out}");
        }
    }

    /// A layout named as something the module has for itself takes the
    /// underscore, and the module's own is still there.
    #[test]
    fn a_class_does_not_replace_what_the_module_has() {
        let out = alloc::format!("{}", PyClientGen(&shadowing_manifest()));
        for line in [
            "class HopperHeader:\n    disc: int\n",
            "class HopperHeader_:\n",
            "    def decode(cls, buf: bytes) -> \"HopperHeader_\":\n",
            "class ClassVar_:\n",
            "class True_:\n",
            "class ValueError_:\n",
            "class Vault:\n",
            "    \"HopperHeader\": (1, bytes([",
            "    \"True\": (3, bytes([",
        ] {
            assert_eq!(out.matches(line).count(), 1, "{line}\n{out}");
        }
        // A section on its own has the names the whole module has.
        let accounts = alloc::format!("{}", PyAccounts(&shadowing_manifest()));
        assert!(accounts.contains("class HopperHeader_:\n"), "{accounts}");
        assert!(!accounts.contains("class HopperHeader:\n"), "{accounts}");
    }

    /// Every name a module binds at the top is one it keeps for itself or
    /// one the roll gave, and none of the program's is bound twice. Every
    /// exception it raises or catches is kept.
    #[test]
    fn every_top_level_name_is_kept_or_given_by_the_roll() {
        let kept = crate::reserved::PYTHON_KEPT;
        let mut optional = sample_manifest();
        optional.instructions = &crate::clientgen::OPTIONAL_INSTRUCTIONS;
        optional.contexts = &crate::clientgen::OPTIONAL_CONTEXTS;
        let mut groups = sample_manifest();
        groups.instructions = &crate::clientgen::GROUP_INSTRUCTIONS;
        let mut fixed = sample_manifest();
        fixed.instructions = &crate::clientgen::FIXED_INSTRUCTIONS;
        let manifests = [
            sample_manifest(),
            compact_manifest(),
            dynamic_compact_manifest(),
            optional,
            groups,
            fixed,
            shadowing_manifest(),
            crate::roll::crowded(),
        ];
        for manifest in &manifests {
            let out = alloc::format!("{}", PyClientGen(manifest));
            let given = module_names(manifest).unwrap().written();
            let bound = top_level_names(&out);
            assert!(bound.len() > 12, "{out}");
            for (at, name) in bound.iter().enumerate() {
                let is_kept = kept.contains(&name.as_str());
                assert!(
                    is_kept || given.contains(name),
                    "`{name}` in {} is neither kept nor on the roll",
                    manifest.name
                );
                assert!(
                    is_kept || !bound[..at].contains(name),
                    "`{name}` is bound twice in {}\n{out}",
                    manifest.name
                );
            }
            for name in kept {
                assert!(
                    !given.iter().any(|given| given == name),
                    "`{name}` is kept and was given"
                );
            }
            for word in ["raise ", "except "] {
                for (at, _) in out.match_indices(word) {
                    let raised: String = out[at + word.len()..]
                        .chars()
                        .take_while(|c| c.is_alphanumeric() || *c == '_')
                        .collect();
                    assert!(
                        kept.contains(&raised.as_str()),
                        "`{raised}` is raised or caught in {} and not kept",
                        manifest.name
                    );
                }
            }
        }
    }
}
