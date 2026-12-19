//! The port as a Rust programmer lays it out, where the printer does not.
//!
//! The printer writes an attribute's arguments token by token, so a long
//! `#[account(..)]` breaks inside `()` and at every comma of a seed list,
//! and `#[instruction(name: Type)]` loses its spaces. Those two attributes
//! are laid out again here: each value is printed as the expression it is,
//! on one line when the attribute fits and one argument a line when it does
//! not. A call on a struct literal, `Transfer { .. }.invoke()`, is indented
//! past the literal's closing brace by the printer and lined up with it
//! here, as rustfmt does. A turbofish the printer breaks over lines,
//! `invoke_with_bounds::<\n    64,\n>(..)`, is joined again.
//!
//! No pass changes a token: each checks the text it made, and keeps the
//! printed text when it would.

use super::*;
use std::ops::Range;
use syn::parse::Parser;

/// The widest line an attribute is kept on, as rustfmt's default.
const WIDTH: usize = 100;

/// The bytes of each token, a group's delimiters as tokens of their own,
/// and whether a token opens a group or closes one.
fn flat(tokens: TokenStream, out: &mut Vec<(Range<usize>, bool, bool)>) {
    for tree in tokens {
        match tree {
            TokenTree::Group(group) => {
                let delimited = group.delimiter() != Delimiter::None;
                if delimited {
                    out.push((group.span_open().byte_range(), true, false));
                }
                flat(group.stream(), out);
                if delimited {
                    out.push((group.span_close().byte_range(), false, true));
                }
            }
            other => out.push((other.span().byte_range(), false, false)),
        }
    }
}

/// The tokens on one line, spaced as `text` spaces them where it keeps
/// them on a line. They are tokens of `text`.
fn one_line(text: &str, tokens: TokenStream) -> String {
    let mut found = Vec::new();
    flat(tokens, &mut found);
    let mut out = String::new();
    for (at, (bytes, opens, _)) in found.iter().enumerate() {
        out.push_str(&text[bytes.clone()]);
        if let Some((next, _, closes)) = found.get(at + 1) {
            let gap = &text[bytes.end..next.start];
            if !gap.contains('\n') {
                out.push_str(gap);
            } else if !*opens && !*closes {
                out.push(' ');
            }
        }
    }
    out
}

/// `expr` as the printer writes it when it starts at `column`, the lines
/// after the first indented from `indent`.
fn expression(expr: &Expr, column: usize, indent: usize) -> Option<String> {
    // A binding as wide as what comes before the value in place, so the
    // printer breaks the value where it would there.
    let name = "_".repeat(column.saturating_sub(11).max(1));
    let pattern: Pat = Pat::parse_single.parse_str(&name).ok()?;
    let file: syn::File = parse_quote!(fn f() { let #pattern = #expr; });
    let printed = prettyplease::unparse(&file);
    let head = format!("    let {name} =");
    let start = printed.find(&head)? + head.len();
    let end = printed.rfind(";\n}")?;
    let value = printed.get(start..end)?;
    let value = value.strip_prefix(' ').unwrap_or(value);
    let mut out = String::new();
    for (at, line) in value.split('\n').enumerate() {
        if at > 0 {
            out.push('\n');
            // Inside the function, every line is indented four more.
            let line = line.strip_prefix("    ").unwrap_or(line);
            if !line.is_empty() {
                out.push_str(&" ".repeat(indent));
            }
            out.push_str(line);
        } else {
            out.push_str(line);
        }
    }
    Some(out)
}

/// `ty` as the printer writes it, when it fits on a line.
fn type_text(ty: &Type) -> Option<String> {
    let printed = prettyplease::unparse(&parse_quote!(type T = #ty;));
    let start = printed.find("type T = ")? + "type T = ".len();
    let end = printed.rfind(";\n")?;
    let ty = printed.get(start..end)?;
    (!ty.contains('\n')).then(|| ty.to_owned())
}

/// One argument of `#[account(..)]` or `#[instruction(..)]`, starting at
/// `column`: `key = value @ error`, `name: Type`, or a flag.
fn argument(text: &str, piece: TokenStream, column: usize) -> String {
    let trees: Vec<TokenTree> = piece.clone().into_iter().collect();
    let joint = |t: &TokenTree| matches!(t, TokenTree::Punct(p) if p.spacing() == Spacing::Joint);
    // A punctuation mark of its own, not the end of `::`, `==` or `>=`.
    let lone = |at: usize, c: char| {
        matches!(&trees[at], TokenTree::Punct(p) if p.as_char() == c && p.spacing() == Spacing::Alone)
            && (at == 0 || !joint(&trees[at - 1]))
    };
    let stream = |part: &[TokenTree]| part.iter().cloned().collect::<TokenStream>();
    if let Some(colon) = (0..trees.len()).find(|&at| lone(at, ':')) {
        let name = one_line(text, stream(&trees[..colon]));
        let ty = stream(&trees[colon + 1..]);
        let ty = syn::parse2::<Type>(ty.clone())
            .ok()
            .and_then(|t| type_text(&t))
            .unwrap_or_else(|| one_line(text, ty));
        return format!("{name}: {ty}");
    }
    let Some(equals) = (0..trees.len()).find(|&at| lone(at, '=')) else {
        return one_line(text, piece);
    };
    let key = one_line(text, stream(&trees[..equals]));
    let rest = &trees[equals + 1..];
    let error = rest
        .iter()
        .position(|t| matches!(t, TokenTree::Punct(p) if p.as_char() == '@'));
    let (value, error) = match error {
        Some(at) => (&rest[..at], Some(&rest[at + 1..])),
        None => (rest, None),
    };
    let value = syn::parse2::<Expr>(stream(value))
        .ok()
        .and_then(|e| expression(&e, column + key.len() + 3, column))
        .unwrap_or_else(|| one_line(text, stream(value)));
    let mut out = if value.starts_with('\n') {
        format!("{key} ={value}")
    } else {
        format!("{key} = {value}")
    };
    if let Some(error) = error {
        out.push_str(" @ ");
        out.push_str(&one_line(text, stream(error)));
    }
    out
}

/// `#[account(..)]` or `#[instruction(..)]` laid out at `indent`; None for
/// any other attribute.
fn attribute(text: &str, attr: &Attribute, indent: usize) -> Option<String> {
    let name = attr.path().get_ident()?.to_string();
    if name != "account" && name != "instruction" {
        return None;
    }
    let syn::Meta::List(list) = &attr.meta else {
        return None;
    };
    if !matches!(list.delimiter, syn::MacroDelimiter::Paren(_)) {
        return None;
    }
    let args: Vec<String> = pieces(list.tokens.clone())
        .into_iter()
        .map(|piece| argument(text, piece, indent + 4))
        .collect();
    // A comma after the last argument stays only where it was.
    let trailing = list
        .tokens
        .clone()
        .into_iter()
        .last()
        .is_some_and(|t| matches!(t, TokenTree::Punct(p) if p.as_char() == ','));
    let comma = if trailing { "," } else { "" };
    let line = format!("#[{name}({}{comma})]", args.join(", "));
    if !args.iter().any(|a| a.contains('\n')) && indent + line.len() <= WIDTH {
        return Some(line);
    }
    let pad = " ".repeat(indent + 4);
    let mut out = format!("#[{name}(\n");
    for (at, arg) in args.iter().enumerate() {
        out.push_str(&pad);
        out.push_str(arg);
        out.push_str(if at + 1 < args.len() { "," } else { comma });
        out.push('\n');
    }
    out.push_str(&" ".repeat(indent));
    out.push_str(")]");
    Some(out)
}

/// Each `#[account(..)]` and `#[instruction(..)]` that starts a line, by
/// its bytes, laid out.
fn collect(text: &str, stream: TokenStream, found: &mut Vec<(Range<usize>, String)>) {
    let trees: Vec<TokenTree> = stream.into_iter().collect();
    for (at, tree) in trees.iter().enumerate() {
        let TokenTree::Group(group) = tree else {
            continue;
        };
        let outer = group.delimiter() == Delimiter::Bracket
            && at > 0
            && matches!(&trees[at - 1], TokenTree::Punct(p) if p.as_char() == '#');
        if outer {
            let hash = trees[at - 1].span().byte_range();
            let line_start = text[..hash.start].rfind('\n').map_or(0, |n| n + 1);
            let leading = &text[line_start..hash.start];
            if leading.trim().is_empty() {
                let tokens: TokenStream = trees[at - 1..=at].iter().cloned().collect();
                let laid = Attribute::parse_outer
                    .parse2(tokens)
                    .ok()
                    .and_then(|attrs| match attrs.as_slice() {
                        [attr] => attribute(text, attr, leading.len()),
                        _ => None,
                    });
                if let Some(laid) = laid {
                    found.push((hash.start..group.span().byte_range().end, laid));
                    continue;
                }
            }
        }
        collect(text, group.stream(), found);
    }
}

/// The printed port with its `#[account(..)]` and `#[instruction(..)]`
/// arguments laid out.
pub(super) fn attributes(printed: &str) -> String {
    let Ok(stream) = printed.parse::<TokenStream>() else {
        return printed.to_owned();
    };
    let mut found = Vec::new();
    collect(printed, stream, &mut found);
    if found.is_empty() {
        return printed.to_owned();
    }
    // Each attribute is checked on its own, so one the printer would change
    // keeps its printed text and the others are still laid out. The printer
    // ends a call it breaks over lines with a comma, which changes nothing.
    let mut out = printed.to_owned();
    for (range, laid) in found.into_iter().rev() {
        if comments::same_but_closing_commas(&printed[range.clone()], &laid) {
            out.replace_range(range, &laid);
        }
    }
    if comments::same_but_closing_commas(printed, &out) {
        out
    } else {
        printed.to_owned()
    }
}

/// Macros whose arguments are expressions, comma-separated, which the
/// printer writes token by token: `require_keys_eq!(a, * b)`.
const ARGUMENT_MACROS: &[&str] = &[
    "require",
    "require_eq",
    "require_neq",
    "require_keys_eq",
    "require_keys_neq",
    "require_gt",
    "require_gte",
    "msg",
    "emit",
    "err",
    "error",
    "seeds",
];

/// Each call of an argument macro, by its bytes, laid out as the call
/// expression it reads as.
fn collect_macros(text: &str, stream: TokenStream, found: &mut Vec<(Range<usize>, String)>) {
    let trees: Vec<TokenTree> = stream.into_iter().collect();
    for (at, tree) in trees.iter().enumerate() {
        let TokenTree::Group(group) = tree else {
            continue;
        };
        let name = match (
            at.checked_sub(2).map(|n| &trees[n]),
            at.checked_sub(1).map(|n| &trees[n]),
        ) {
            (Some(TokenTree::Ident(name)), Some(TokenTree::Punct(bang)))
                if bang.as_char() == '!'
                    && group.delimiter() == Delimiter::Parenthesis
                    && ARGUMENT_MACROS.contains(&name.to_string().as_str()) =>
            {
                Some(name)
            }
            _ => None,
        };
        let laid = name.and_then(|name| {
            let start = name.span().byte_range().start;
            let line_start = text[..start].rfind('\n').map_or(0, |n| n + 1);
            let line = &text[line_start..];
            let indent = line.len() - line.trim_start().len();
            let args = Punctuated::<Expr, Token![,]>::parse_terminated
                .parse2(group.stream())
                .ok()?;
            let call: Expr = parse_quote!(#name(#args));
            let printed = expression(&call, start - line_start, indent)?;
            // The printed call starts `name(`: the macro's `!` goes before
            // the parenthesis.
            let mut rest = printed.strip_prefix(&name.to_string())?.to_owned();
            // The printer ends a call with a comma only when it breaks it
            // over lines. A macro's arms can tell the two forms apart (one
            // `msg!` arm logs a literal, the other formats it), so the comma
            // stays exactly where it was.
            let trailing = group
                .stream()
                .into_iter()
                .last()
                .is_some_and(|t| matches!(t, TokenTree::Punct(p) if p.as_char() == ','));
            let close = rest.rfind(')')?;
            let end = rest[..close].trim_end().len();
            match (trailing, rest[..end].ends_with(',')) {
                (false, true) => {
                    rest.remove(end - 1);
                }
                (true, false) => rest.insert(end, ','),
                _ => {}
            }
            Some((
                start..group.span().byte_range().end,
                format!("{name}!{rest}"),
            ))
        });
        match laid {
            Some(laid) => found.push(laid),
            None => collect_macros(text, group.stream(), found),
        }
    }
}

/// The printed port with each argument macro's arguments laid out.
pub(super) fn macros(printed: &str) -> String {
    let Ok(stream) = printed.parse::<TokenStream>() else {
        return printed.to_owned();
    };
    let mut found = Vec::new();
    collect_macros(printed, stream, &mut found);
    let mut out = printed.to_owned();
    for (range, laid) in found.into_iter().rev() {
        if comments::same_but_closing_commas(&printed[range.clone()], &laid) {
            out.replace_range(range, &laid);
        }
    }
    if comments::same_but_closing_commas(printed, &out) {
        out
    } else {
        printed.to_owned()
    }
}

/// The printed port with each turbofish the printer broke over lines,
/// `f::<\n    64,\n>(..)`, written on one line again, `f::<64>(..)`, as
/// rustfmt keeps it. Only arguments that are names, paths, numbers or
/// lifetimes are joined, and only where the line stays within the width.
pub(super) fn generics(printed: &str) -> String {
    let lines: Vec<&str> = printed.split('\n').collect();
    let plain = |arg: &str| {
        arg.strip_suffix(',').is_some_and(|arg| {
            !arg.is_empty()
                && arg
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '\''))
        })
    };
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut at = 0;
    while at < lines.len() {
        let line = lines[at];
        at += 1;
        if !line.ends_with("::<") {
            out.push(line.to_owned());
            continue;
        }
        let close = (at..lines.len()).find(|&end| lines[end].trim_start().starts_with('>'));
        let joined = close.and_then(|close| {
            let args: Vec<&str> = lines[at..close].iter().map(|l| l.trim()).collect();
            if args.is_empty() || !args.iter().all(|a| plain(a)) {
                return None;
            }
            let list = args.join(" ");
            let list = list.strip_suffix(',').unwrap_or(&list);
            let joined = format!("{line}{list}{}", lines[close].trim_start());
            (joined.len() <= WIDTH).then_some((joined, close))
        });
        match joined {
            Some((joined, close)) => {
                out.push(joined);
                at = close + 1;
            }
            None => out.push(line.to_owned()),
        }
    }
    let joined = out.join("\n");
    if comments::same_but_closing_commas(printed, &joined) {
        joined
    } else {
        printed.to_owned()
    }
}

/// The printed port with each call on a struct literal lined up with the
/// literal's closing brace.
pub(super) fn chains(printed: &str) -> String {
    let lines: Vec<&str> = printed.split('\n').collect();
    let indent = |line: &str| line.len() - line.trim_start().len();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut at = 0;
    while at < lines.len() {
        let line = lines[at];
        out.push(line.to_owned());
        at += 1;
        if line.trim() != "}" {
            continue;
        }
        let chain = indent(line) + 4;
        let follows = lines
            .get(at)
            .is_some_and(|next| next.trim_start().starts_with('.') && indent(next) == chain);
        if !follows {
            continue;
        }
        while at < lines.len() {
            let next = lines[at];
            if !next.trim().is_empty() && indent(next) < chain {
                break;
            }
            out.push(
                next.get(4..)
                    .filter(|_| indent(next) >= 4)
                    .unwrap_or(next)
                    .to_owned(),
            );
            at += 1;
        }
    }
    let joined = out.join("\n");
    if comments::same(printed, &joined) {
        joined
    } else {
        printed.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_arguments_are_laid_out_as_expressions() {
        let printed = "pub struct Take<'info> {\n    #[account(\n        mut,\n        constraint = escrow.load::<Escrow>(\n\n        )?.amount.get()<= vault_amount,\n        seeds = [b\"escrow\",\n        maker],\n        bump = stored\n    )]\n    pub escrow: StateMut<'info, Escrow>,\n}\n";
        assert_eq!(
            attributes(printed),
            "pub struct Take<'info> {\n    #[account(\n        mut,\n        constraint = escrow.load::<Escrow>()?.amount.get() <= vault_amount,\n        seeds = [b\"escrow\", maker],\n        bump = stored\n    )]\n    pub escrow: StateMut<'info, Escrow>,\n}\n"
        );
        assert_eq!(
            attributes("#[derive(Accounts)]\n#[instruction(name:String, amount:u64)]\npub struct Open<'info> {\n    #[account(mut, has_one = owner@ E::Owner)]\n    pub vault: State<'info, Vault>,\n}\n"),
            "#[derive(Accounts)]\n#[instruction(name: String, amount: u64)]\npub struct Open<'info> {\n    #[account(mut, has_one = owner @ E::Owner)]\n    pub vault: State<'info, Vault>,\n}\n"
        );
    }

    #[test]
    fn argument_macros_are_laid_out_as_calls() {
        let printed = "fn f() {\n    require_keys_eq!(expected, * ctx.accounts.ledger.key(), E::Wrong);\n    other!(* a);\n}\n";
        assert_eq!(
            macros(printed),
            "fn f() {\n    require_keys_eq!(expected, *ctx.accounts.ledger.key(), E::Wrong);\n    other!(* a);\n}\n"
        );
        // Broken over lines, a call keeps the comma after its last argument
        // only where the original had one: a macro may refuse it.
        let long = "fn f() {\n    require_keys_eq!(expected_ledger_address, * ctx.accounts.ledger_of_the_month.key(), ProgramError::Custom(2502));\n    require_keys_eq!(expected_ledger_address, * ctx.accounts.ledger_of_the_month.key(), ProgramError::Custom(2502),);\n}\n";
        assert_eq!(
            macros(long),
            "fn f() {\n    require_keys_eq!(\n        expected_ledger_address,\n        *ctx.accounts.ledger_of_the_month.key(),\n        ProgramError::Custom(2502)\n    );\n    require_keys_eq!(\n        expected_ledger_address,\n        *ctx.accounts.ledger_of_the_month.key(),\n        ProgramError::Custom(2502),\n    );\n}\n"
        );
        // On one line too: `msg!("a {{b}}",)` takes the arm that formats,
        // and without its comma the one that logs the literal.
        let short = "fn f() {\n    msg!(\"rate {{bps}}\" ,);\n    msg!(\"rate {{bps}}\");\n}\n";
        assert_eq!(
            macros(short),
            "fn f() {\n    msg!(\"rate {{bps}}\",);\n    msg!(\"rate {{bps}}\");\n}\n"
        );
    }

    #[test]
    fn a_turbofish_the_printer_broke_is_joined() {
        let printed = "fn f() {\n    hopper::cpi::invoke_signed_with_bounds::<\n        64,\n    >(\n        &instruction,\n        &[booth, target],\n    )\n}\n";
        assert_eq!(
            generics(printed),
            "fn f() {\n    hopper::cpi::invoke_signed_with_bounds::<64>(\n        &instruction,\n        &[booth, target],\n    )\n}\n"
        );
        // Two arguments, a lifetime and a path.
        let two =
            "fn f() {\n    let v = make::<\n        'a,\n        hopper::Max,\n    >(a);\n}\n";
        assert_eq!(
            generics(two),
            "fn f() {\n    let v = make::<'a, hopper::Max>(a);\n}\n"
        );
        // An argument with brackets of its own is left as printed.
        let nested =
            "fn f() {\n    let v = make::<\n        Vec<u8>,\n    >(\n        a,\n    );\n}\n";
        assert_eq!(generics(nested), nested);
    }

    #[test]
    fn a_call_on_a_struct_literal_lines_up_with_its_brace() {
        let printed = "fn f() {\n    Transfer {\n        amount,\n    }\n        .invoke_on(\n            program,\n        )?;\n    done();\n}\n";
        assert_eq!(
            chains(printed),
            "fn f() {\n    Transfer {\n        amount,\n    }\n    .invoke_on(\n        program,\n    )?;\n    done();\n}\n"
        );
    }
}
