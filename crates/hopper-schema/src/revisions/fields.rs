//! Wire reads and exact integer checks for a projected revision body.
use super::*;

#[derive(Default)]
pub(super) struct Projection {
    pub fields: String,
    pub checks: String,
    pub values: String,
}

impl Projection {
    pub fn new(row: &Revision, lang: Lang) -> Self {
        let mut out = Self::default();
        if row.fields.is_empty() {
            // C, Kotlin and Python need a member for an empty projection.
            match lang {
                C => {
                    out.fields.push_str("    uint8_t empty;\n");
                    out.values.push_str("    result->empty = 0;\n");
                }
                Kotlin => out.fields.push_str("    val empty: Unit = Unit,\n"),
                Python => out.fields.push_str("    pass\n"),
                _ => {}
            }
        }
        let mut at = 1;
        for field in &row.fields {
            out.field(lang, field, at);
            if field.kind == "opaque" {
                out.unsupported(lang);
            }
            for rule in row.rules.iter().filter(|r| r.field == field.name) {
                if !rule.exact
                    || (rule.min.is_none() && rule.max.is_none())
                    || !matches!(field.kind.as_bytes()[0], b'i' | b'u')
                {
                    out.unsupported(lang);
                    continue;
                }
                for (bound, lower) in [(&rule.min, true), (&rule.max, false)] {
                    if let Some(s) = bound {
                        let n = s.parse().expect("validated bound");
                        if let Some(predicate) = outside(lang, field, at, n, lower) {
                            out.reject(lang, &predicate);
                        }
                    }
                }
            }
            at += u32::from(field.size);
        }
        out
    }

    fn unsupported(&mut self, lang: Lang) {
        // Keep builders available, but never return a value we cannot validate.
        self.reject(
            lang,
            match lang {
                Python => "True",
                _ => "true",
            },
        );
    }

    fn reject(&mut self, lang: Lang, test: &str) {
        let w = &mut self.checks;
        match lang {
            Rust => writeln!(w, "    if {test} {{ return None; }}"),
            Python => writeln!(
                w,
                "    if {test}:\n        raise ValueError('invalid or unsupported revision body')"
            ),
            C => writeln!(w, "    if ({test}) return false;"),
            Go => writeln!(w, "\tif {test} {{\n\t\treturn result, errRevision\n\t}}"),
            Kotlin => writeln!(
                w,
                "    require(!({test})) {{ \"invalid or unsupported revision body\" }}"
            ),
            Web3 | Kit => writeln!(
                w,
                "  if ({test}) throw new Error('invalid or unsupported revision body');"
            ),
        }
        .unwrap();
    }

    fn field(&mut self, lang: Lang, f: &Field, at: u32) {
        let name = &f.name;
        let kind = f.kind.as_str();
        let n = f.size;
        let end = at + u32::from(n);
        let raw = matches!(kind, "Address" | "bytes" | "opaque");
        let boolean = kind == "bool";
        let signed = kind.starts_with('i');
        let bits = u32::from(n) * 8;
        let sign = if signed { "" } else { "u" };
        let (defs, values) = (&mut self.fields, &mut self.values);
        match lang {
            Rust => {
                let field = reserved::rust_member(name);
                let (ty, value) = if raw {
                    (
                        format!("[u8; {n}]"),
                        format!("d[{at}..{end}].try_into().ok()?"),
                    )
                } else if boolean {
                    ("bool".into(), format!("d[{at}] != 0"))
                } else {
                    (
                        kind.into(),
                        format!("{kind}::from_le_bytes(d[{at}..{end}].try_into().ok()?)"),
                    )
                };
                writeln!(defs, "    pub {field}: {ty},").unwrap();
                writeln!(values, "        {field}: {value},").unwrap();
            }
            Python => {
                let field = reserved::python_field(name);
                let (ty, value) = if raw {
                    ("bytes", format!("d[{at}:{end}]"))
                } else if boolean {
                    ("bool", format!("d[{at}] != 0"))
                } else {
                    let flag = if signed { ", signed=True" } else { "" };
                    (
                        "int",
                        format!("int.from_bytes(d[{at}:{end}], 'little'{flag})"),
                    )
                };
                writeln!(defs, "    {field}: {ty}").unwrap();
                writeln!(values, "        {field}={value},").unwrap();
            }
            C => {
                let field = reserved::c_member(name);
                if raw || n == 16 {
                    writeln!(defs, "    uint8_t {field}[{n}];").unwrap();
                    writeln!(values, "    memcpy(result->{field}, d + {at}, {n});").unwrap();
                } else {
                    let ty = if boolean {
                        "bool".into()
                    } else {
                        format!("{sign}int{bits}_t")
                    };
                    let expr = if n == 1 {
                        format!("d[{at}]")
                    } else {
                        format!("hopper_read_le_u{bits}(d + {at})")
                    };
                    writeln!(defs, "    {ty} {field};").unwrap();
                    writeln!(values, "    result->{field} = ({ty}){expr};").unwrap();
                }
            }
            Go => {
                let field = pascal(name);
                let (ty, value) = if raw || n == 16 {
                    (format!("[{n}]byte"), format!("[{n}]byte(d[{at}:{end}])"))
                } else if boolean {
                    ("bool".into(), format!("d[{at}] != 0"))
                } else {
                    let ty = format!("{sign}int{bits}");
                    let x = if n == 1 {
                        format!("d[{at}]")
                    } else {
                        format!("binary.LittleEndian.Uint{bits}(d[{at}:{end}])")
                    };
                    (ty.clone(), if signed { format!("{ty}({x})") } else { x })
                };
                writeln!(defs, "\t{field} {ty}").unwrap();
                writeln!(values, "\tresult.{field} = {value}").unwrap();
            }
            Kotlin => {
                let field = reserved::kotlin_member(name);
                let (ty, value) = if raw {
                    ("ByteArray".into(), format!("d.copyOfRange({at}, {end})"))
                } else if boolean {
                    ("Boolean".into(), format!("d[{at}].toInt() != 0"))
                } else if n == 16 {
                    let extra = if signed { "" } else { "1, " };
                    ("java.math.BigInteger".into(),format!("java.math.BigInteger({extra}d.copyOfRange({at}, {end}).reversedArray())"))
                } else {
                    let base = match n {
                        1 => "Byte",
                        2 => "Short",
                        4 => "Int",
                        _ => "Long",
                    };
                    let x = if n == 1 {
                        format!("d[{at}]")
                    } else {
                        format!("java.nio.ByteBuffer.wrap(d).order(java.nio.ByteOrder.LITTLE_ENDIAN).get{base}({at})")
                    };
                    if signed {
                        (base.into(), x)
                    } else {
                        (format!("U{base}"), format!("{x}.toU{base}()"))
                    }
                };
                writeln!(defs, "    val {field}: {ty},").unwrap();
                writeln!(values, "        {field} = {value},").unwrap();
            }
            Web3 | Kit => {
                let value = if raw {
                    format!("d.slice({at}, {end})")
                } else if boolean {
                    format!("d[{at}] !== 0")
                } else if n == 16 {
                    let x = format!(
                        "view.getBigUint64({at}, true) | (view.getBigUint64({}, true) << 64n)",
                        at + 8
                    );
                    if signed {
                        format!("BigInt.asIntN(128, {x})")
                    } else {
                        x
                    }
                } else {
                    let big = if n == 8 { "Big" } else { "" };
                    let ty = if signed { "Int" } else { "Uint" };
                    let le = if n == 1 { "" } else { ", true" };
                    format!("view.get{big}{ty}{bits}({at}{le})")
                };
                writeln!(values, "    ['{name}']: {value},").unwrap();
            }
        }
    }
}

// Compare from the most significant byte. Flipping the high bit orders
// two's-complement fields as unsigned bytes. No client has to represent
// a 128-bit literal, round through a float, or sign-extend a wire load.
fn byte(lang: Lang, at: u32, flip: bool) -> String {
    match (lang, flip) {
        (Kotlin, true) => format!("((d[{at}].toInt() and 255) xor 128)"),
        (Kotlin, false) => format!("(d[{at}].toInt() and 255)"),
        (Web3 | Kit, true) => format!("(d[{at}]! ^ 128)"),
        (Web3 | Kit, false) => format!("d[{at}]!"),
        (_, true) => format!("(d[{at}] ^ 128)"),
        (_, false) => format!("d[{at}]"),
    }
}

fn outside(lang: Lang, f: &Field, at: u32, bound: i128, lower: bool) -> Option<String> {
    let signed = f.kind.starts_with('i');
    let bits = u32::from(f.size) * 8;
    let min = if signed { i128::MIN >> (128 - bits) } else { 0 };
    let max = if signed {
        i128::MAX >> (128 - bits)
    } else {
        (u128::MAX >> (128 - bits)).min(i128::MAX as u128) as i128
    };
    if lower && bound <= min || !lower && bound >= max && (signed || bits < 128) {
        return None;
    }
    if lower && bound > max || !lower && bound < min {
        return Some(if lang == Python { "True" } else { "true" }.into());
    }
    let (and, or, eq) = match lang {
        Python => ("and", "or", "=="),
        Web3 | Kit => ("&&", "||", "==="),
        _ => ("&&", "||", "=="),
    };
    let op = if lower { "<" } else { ">" };
    let mut expr = None;
    for (i, b) in bound.to_le_bytes().iter().take(f.size.into()).enumerate() {
        let flip = signed && i + 1 == usize::from(f.size);
        let x = byte(lang, at + i as u32, flip);
        let v = if flip { b ^ 128 } else { *b };
        let edge = if lower { 0 } else { 255 };
        let direct = format!("{x} {op} {v}");
        expr = match (expr, v == edge) {
            (None, true) => None,
            (None, false) => Some(direct),
            (Some(low), true) => Some(format!("{x} {eq} {v} {and} ({low})")),
            (Some(low), false) => Some(format!("{direct} {or} ({x} {eq} {v} {and} ({low}))")),
        };
    }
    expr
}
