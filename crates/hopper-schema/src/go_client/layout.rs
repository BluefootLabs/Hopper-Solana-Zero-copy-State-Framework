//! The last pass over a generated Go file: the layout `gofmt` gives it.
//!
//! The writers emit correct Go without regard to columns. `gofmt` changes
//! seven things in what they write, and this pass makes the same seven, so
//! a generated file is one `gofmt -l` leaves alone:
//!
//! - the paths of an import block are sorted,
//! - the field types of a struct start in one column,
//! - an `if` or a `for` written on one line gets its body on a line of its
//!   own,
//! - so does the statement of a `case` or a `default`,
//! - a literal with nothing in it closes on the line it opens on,
//! - a declaration that follows one of another kind, or carries a comment,
//!   is set off by an empty line,
//! - the file ends with its last line and no empty one after it.
//!
//! It is not a Go formatter. It knows the shapes the writers in this module
//! produce and leaves every other line as it found it.

extern crate alloc;

use alloc::{format, string::String, vec::Vec};

/// `source` laid out as `gofmt` lays it out.
pub(super) fn canonical(source: &str) -> String {
    let lines: Vec<&str> = source.lines().collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len() + 32);
    let mut last_declaration: Option<&str> = None;
    let mut at = 0;
    while at < lines.len() {
        let line = lines[at];

        if let Some(kind) = declaration(line) {
            set_off(&mut out, last_declaration.is_some_and(|last| last != kind));
            last_declaration = Some(kind);
        }

        if line == "import (" {
            out.push(line.into());
            at = sorted_imports(&lines, at + 1, &mut out);
            continue;
        }
        if line.ends_with("struct {") {
            out.push(line.into());
            at = aligned_fields(&lines, at + 1, &mut out);
            continue;
        }
        // `Type{` with nothing before the closing brace is a literal, where
        // a block opens with a space before its brace.
        let closes_next = lines
            .get(at + 1)
            .is_some_and(|next| next.trim_start_matches('\t') == "}");
        if closes_next && line.ends_with('{') && !line.ends_with(" {") {
            out.push(format!("{line}}}"));
            at += 2;
            continue;
        }
        if let Some(three) = one_line_block(line) {
            out.extend(three);
        } else if let Some(two) = one_line_case(line) {
            out.extend(two);
        } else {
            out.push(line.into());
        }
        at += 1;
    }
    while out.last().is_some_and(|line| line.is_empty()) {
        out.pop();
    }
    let mut text = out.join("\n");
    text.push('\n');
    text
}

/// The keyword a top-level declaration starts with.
fn declaration(line: &str) -> Option<&'static str> {
    ["const", "var", "type", "func", "import"]
        .into_iter()
        .find(|keyword| {
            line.strip_prefix(keyword)
                .is_some_and(|rest| rest.starts_with(' '))
        })
}

/// Put an empty line before the declaration about to be written, above
/// its comment if it has one, when its kind differs from the one before
/// it or it carries a comment. Nothing is added at the top of the file or
/// where an empty line already stands.
fn set_off(out: &mut Vec<String>, kind_changed: bool) {
    let mut above = out.len();
    while above > 0 && out[above - 1].starts_with("//") {
        above -= 1;
    }
    let documented = above < out.len();
    if above == 0 || out[above - 1].is_empty() || !(kind_changed || documented) {
        return;
    }
    // A comment at the top of the file, before `package`, is the file's.
    if out[..above].iter().all(|line| line.starts_with("//")) {
        return;
    }
    out.insert(above, String::new());
}

/// Write the lines of an import block from `at`, each run between empty
/// lines sorted, and return the index of the closing line.
fn sorted_imports(lines: &[&str], mut at: usize, out: &mut Vec<String>) -> usize {
    while at < lines.len() && lines[at] != ")" {
        let mut end = at;
        while end < lines.len() && lines[end] != ")" && !lines[end].is_empty() {
            end += 1;
        }
        let mut run = lines[at..end].to_vec();
        run.sort_unstable();
        out.extend(run.into_iter().map(String::from));
        if end < lines.len() && lines[end].is_empty() {
            out.push(String::new());
            end += 1;
        }
        at = end;
    }
    at
}

/// A struct field on one line: its indent, its name and the rest.
fn field(line: &str) -> Option<(&str, &str, &str)> {
    let body = line.trim_start_matches('\t');
    let indent = &line[..line.len() - body.len()];
    let (name, rest) = body.split_once(' ')?;
    let rest = rest.trim_start_matches(' ');
    let plain = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !plain || rest.is_empty() || rest.ends_with('{') || line.contains("//") {
        return None;
    }
    Some((indent, name, rest))
}

/// Write the body of a struct from `at`, with the types of each run of
/// fields in one column, and return the index of the line that closes it.
fn aligned_fields(lines: &[&str], mut at: usize, out: &mut Vec<String>) -> usize {
    while at < lines.len() && !lines[at].trim_start_matches('\t').starts_with('}') {
        if lines[at].ends_with("struct {") {
            out.push(lines[at].into());
            at = aligned_fields(lines, at + 1, out);
            if at < lines.len() {
                out.push(lines[at].into());
                at += 1;
            }
            continue;
        }
        let mut end = at;
        while end < lines.len() && field(lines[end]).is_some() {
            end += 1;
        }
        if end == at {
            out.push(lines[at].into());
            at += 1;
            continue;
        }
        let width = lines[at..end]
            .iter()
            .filter_map(|line| field(line))
            .map(|(_, name, _)| name.len())
            .max()
            .unwrap_or(0);
        for line in &lines[at..end] {
            if let Some((indent, name, rest)) = field(line) {
                out.push(format!("{indent}{name:<width$} {rest}"));
            }
        }
        at = end;
    }
    at
}

/// `if cond { statement }` or `for clause { statement }` as the three
/// lines `gofmt` writes it on.
fn one_line_block(line: &str) -> Option<[String; 3]> {
    let body = line.trim_start_matches('\t');
    let indent = &line[..line.len() - body.len()];
    let opens = body.starts_with("if ") || body.starts_with("for ");
    if !opens || !body.ends_with(" }") {
        return None;
    }
    let open = body.find(" { ")?;
    let statement = &body[open + 3..body.len() - 2];
    if statement.is_empty() || statement.contains(" { ") || statement.contains("} else") {
        return None;
    }
    Some([
        format!("{indent}{} {{", &body[..open]),
        format!("{indent}\t{statement}"),
        format!("{indent}}}"),
    ])
}

/// `case label: statement` or `default: statement` as the two lines
/// `gofmt` writes it on.
fn one_line_case(line: &str) -> Option<[String; 2]> {
    let body = line.trim_start_matches('\t');
    let indent = &line[..line.len() - body.len()];
    if !body.starts_with("case ") && !body.starts_with("default: ") {
        return None;
    }
    let colon = body.find(": ")?;
    let statement = &body[colon + 2..];
    if statement.is_empty() {
        return None;
    }
    Some([
        format!("{indent}{}", &body[..=colon]),
        format!("{indent}\t{statement}"),
    ])
}

#[cfg(test)]
mod tests {
    use super::canonical;

    // Every expectation below is what `gofmt` 1.27.5 printed for the same
    // lines of a generated client.

    #[test]
    fn imports_are_sorted() {
        let written = "import (\n\t\"crypto/sha256\"\n\t\"math/big\"\n\t\"encoding/binary\"\n\t\"errors\"\n\t\"fmt\"\n\t\"unicode/utf8\"\n)\n";
        let wanted = "import (\n\t\"crypto/sha256\"\n\t\"encoding/binary\"\n\t\"errors\"\n\t\"fmt\"\n\t\"math/big\"\n\t\"unicode/utf8\"\n)\n";
        assert_eq!(canonical(written), wanted);
    }

    #[test]
    fn field_types_start_in_one_column() {
        let written = "type AccountMeta struct {\n\tPubkey Pubkey\n\tIsSigner bool\n\tIsWritable bool\n\tLayout string\n}\n\ntype Instruction struct {\n\tProgramID Pubkey\n\tAccounts []AccountMeta\n\tData []byte\n}\n";
        let wanted = "type AccountMeta struct {\n\tPubkey     Pubkey\n\tIsSigner   bool\n\tIsWritable bool\n\tLayout     string\n}\n\ntype Instruction struct {\n\tProgramID Pubkey\n\tAccounts  []AccountMeta\n\tData      []byte\n}\n";
        assert_eq!(canonical(written), wanted);
    }

    #[test]
    fn a_struct_of_one_field_is_left_alone() {
        let written = "type One struct {\n\tActual [8]byte\n}\n";
        assert_eq!(canonical(written), written);
    }

    #[test]
    fn a_for_on_one_line_gets_its_body_on_its_own_line() {
        let written = "func f() {\n\tfor i := range seed2 { seed2[i] = args.Mass[15-i] }\n}\n";
        let wanted =
            "func f() {\n\tfor i := range seed2 {\n\t\tseed2[i] = args.Mass[15-i]\n\t}\n}\n";
        assert_eq!(canonical(written), wanted);
    }

    #[test]
    fn the_statement_of_a_case_goes_on_its_own_line() {
        let written = "func f() error {\n\tswitch as {\n\tcase \"\": signs = false\n\tcase \"Board\": signs = true\n\tdefault: return fmt.Errorf(\"unknown variant %q\", as)\n\t}\n\treturn nil\n}\n";
        let wanted = "func f() error {\n\tswitch as {\n\tcase \"\":\n\t\tsigns = false\n\tcase \"Board\":\n\t\tsigns = true\n\tdefault:\n\t\treturn fmt.Errorf(\"unknown variant %q\", as)\n\t}\n\treturn nil\n}\n";
        assert_eq!(canonical(written), wanted);
    }

    #[test]
    fn a_literal_with_nothing_in_it_closes_where_it_opens() {
        let written =
            "func f() []AccountMeta {\n\tmetas := []AccountMeta{\n\t}\n\treturn metas\n}\n";
        let wanted = "func f() []AccountMeta {\n\tmetas := []AccountMeta{}\n\treturn metas\n}\n";
        assert_eq!(canonical(written), wanted);
    }

    #[test]
    fn an_if_on_one_line_gets_its_body_on_its_own_line() {
        let written = "func f() (Instruction, error) {\n\tif err != nil { return Instruction{}, err }\n\treturn ix, nil\n}\n";
        let wanted = "func f() (Instruction, error) {\n\tif err != nil {\n\t\treturn Instruction{}, err\n\t}\n\treturn ix, nil\n}\n";
        assert_eq!(canonical(written), wanted);
    }

    #[test]
    fn a_declaration_of_another_kind_is_set_off() {
        let written = "const EscrowTotalSize = 192\nconst EscrowHasDynamicTail = false\nvar EscrowLayoutID = [8]byte{0xb2}\n";
        let wanted = "const EscrowTotalSize = 192\nconst EscrowHasDynamicTail = false\n\nvar EscrowLayoutID = [8]byte{0xb2}\n";
        assert_eq!(canonical(written), wanted);
    }

    #[test]
    fn the_header_and_lines_already_set_off_are_left_alone() {
        let written = "// Code generated; DO NOT EDIT.\n// Program: escrow v0.4.0\npackage hopperclient\n\nimport (\n\t\"errors\"\n)\n\nvar _ = errors.New\nvar ErrShort = errors.New(\"short\")\n\ntype Pubkey [32]byte\n";
        assert_eq!(canonical(written), written);
    }

    #[test]
    fn the_file_ends_with_its_last_line() {
        assert_eq!(canonical("func f() {\n}\n\n"), "func f() {\n}\n");
    }

    #[test]
    fn a_second_pass_changes_nothing() {
        let written = "import (\n\t\"fmt\"\n\t\"errors\"\n)\nconst A = 1\nvar B = 2\ntype T struct {\n\tLong int\n\tX []byte\n}\nfunc f() error {\n\tif B > A { return nil }\n\treturn nil\n}\n\n";
        let once = canonical(written);
        assert_eq!(canonical(&once), once);
    }
}
