//! The original's comments and blank lines, carried to the port.
//!
//! The port is printed from a syntax tree, which keeps doc comments and
//! drops the rest. A token the tree took from the original still has its
//! place in the original, so each printed token knows where it came from,
//! and a comment goes back beside the code it sat on. A comment sits in a
//! list, a block's statements or a struct's fields, before an entry: it
//! goes before the first printed entry that carries the list's code from
//! after it, and nothing from outside the list before it. A comment on code
//! the port rewrote goes where the rewrite begins.
//!
//! The printed tokens are checked before and after: a comment never lands
//! where it would change the code.

use super::*;
use proc_macro2::Span;
use std::ops::Range;

/// One token, with a group's delimiters as tokens of their own.
struct Token {
    text: String,
    span: Span,
}

fn flatten(stream: TokenStream, out: &mut Vec<Token>) {
    for tree in stream {
        match tree {
            TokenTree::Group(group) => {
                let (open, close) = match group.delimiter() {
                    Delimiter::Parenthesis => ("(", ")"),
                    Delimiter::Brace => ("{", "}"),
                    Delimiter::Bracket => ("[", "]"),
                    Delimiter::None => ("", ""),
                };
                if !open.is_empty() {
                    out.push(Token {
                        text: open.to_owned(),
                        span: group.span_open(),
                    });
                }
                flatten(group.stream(), out);
                if !close.is_empty() {
                    out.push(Token {
                        text: close.to_owned(),
                        span: group.span_close(),
                    });
                }
            }
            TokenTree::Ident(ident) => out.push(Token {
                text: ident.to_string(),
                span: ident.span(),
            }),
            TokenTree::Punct(punct) => out.push(Token {
                text: punct.as_char().to_string(),
                span: punct.span(),
            }),
            TokenTree::Literal(literal) => out.push(Token {
                text: literal.to_string(),
                span: literal.span(),
            }),
        }
    }
}

/// The tokens of `text`, or None when it does not tokenize.
fn tokens(text: &str) -> Option<Vec<Token>> {
    let stream: TokenStream = text.parse().ok()?;
    let mut out = Vec::new();
    flatten(stream, &mut out);
    Some(out)
}

/// The line, counted from 1, of each byte offset.
struct Lines(Vec<usize>);

impl Lines {
    fn new(text: &str) -> Self {
        let mut starts = vec![0];
        starts.extend(
            text.bytes()
                .enumerate()
                .filter(|(_, b)| *b == b'\n')
                .map(|(at, _)| at + 1),
        );
        Lines(starts)
    }

    fn of(&self, byte: usize) -> usize {
        match self.0.binary_search(&byte) {
            Ok(at) => at + 1,
            Err(at) => at,
        }
    }
}

/// What the original holds between two tokens.
#[derive(Debug, PartialEq)]
enum Aside {
    /// A comment after code on line `line`.
    Trailing { line: usize, text: String },
    /// Whole lines between code that ends on line `after` (0 at the start
    /// of the file) and code that starts on line `before` (`usize::MAX` at
    /// the end): comments, each blank run kept as one empty line, their
    /// common indent taken off. A run of blank lines alone is one empty
    /// line. `at` is the byte where the gap starts.
    Block {
        after: usize,
        before: usize,
        at: usize,
        lines: Vec<String>,
    },
}

/// A list of a file's syntax: a block's statements, the items of a file,
/// a module or an impl, a struct's or a struct literal's fields, an enum's
/// variants, a match's arms or an attribute's arguments.
struct List {
    /// The bytes between its delimiters.
    inner: Range<usize>,
    /// Each entry's bytes, its attributes included.
    entries: Vec<Range<usize>>,
}

fn bytes(tokens: &impl ToTokens) -> Range<usize> {
    syn::spanned::Spanned::span(tokens).byte_range()
}

/// The bytes between a delimiter pair.
fn between(span: &proc_macro2::extra::DelimSpan) -> Range<usize> {
    span.open().byte_range().end..span.close().byte_range().start
}

/// Every list of `file`, a parse of a text `len` bytes long.
fn lists(file: &syn::File, len: usize) -> Vec<List> {
    struct Lists(Vec<List>);
    impl Lists {
        fn add<T: ToTokens>(&mut self, inner: Range<usize>, entries: impl IntoIterator<Item = T>) {
            let entries = entries.into_iter().map(|e| bytes(&e)).collect();
            self.0.push(List { inner, entries });
        }
    }
    impl<'ast> Visit<'ast> for Lists {
        fn visit_item_mod(&mut self, m: &'ast syn::ItemMod) {
            if let Some((brace, items)) = &m.content {
                self.add(between(&brace.span), items);
            }
            visit::visit_item_mod(self, m);
        }

        fn visit_item_impl(&mut self, i: &'ast ItemImpl) {
            self.add(between(&i.brace_token.span), &i.items);
            visit::visit_item_impl(self, i);
        }

        fn visit_item_trait(&mut self, t: &'ast syn::ItemTrait) {
            self.add(between(&t.brace_token.span), &t.items);
            visit::visit_item_trait(self, t);
        }

        fn visit_block(&mut self, b: &'ast syn::Block) {
            self.add(between(&b.brace_token.span), &b.stmts);
            visit::visit_block(self, b);
        }

        fn visit_fields_named(&mut self, f: &'ast syn::FieldsNamed) {
            self.add(between(&f.brace_token.span), &f.named);
            visit::visit_fields_named(self, f);
        }

        fn visit_item_enum(&mut self, e: &'ast ItemEnum) {
            self.add(between(&e.brace_token.span), &e.variants);
            visit::visit_item_enum(self, e);
        }

        fn visit_expr_struct(&mut self, s: &'ast syn::ExprStruct) {
            self.add(between(&s.brace_token.span), &s.fields);
            visit::visit_expr_struct(self, s);
        }

        fn visit_expr_match(&mut self, m: &'ast syn::ExprMatch) {
            self.add(between(&m.brace_token.span), &m.arms);
            visit::visit_expr_match(self, m);
        }

        fn visit_meta_list(&mut self, list: &'ast syn::MetaList) {
            let span = match &list.delimiter {
                syn::MacroDelimiter::Paren(p) => p.span,
                syn::MacroDelimiter::Brace(b) => b.span,
                syn::MacroDelimiter::Bracket(b) => b.span,
            };
            self.add(between(&span), pieces(list.tokens.clone()));
            visit::visit_meta_list(self, list);
        }
    }
    let mut found = Lists(Vec::new());
    found.add(0..len, &file.items);
    found.visit_file(file);
    found.0
}

/// The lines of a run of comments, each blank run outside a block comment
/// cut to one, with the common indent taken off.
fn block_lines(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    // How deep in `/* .. */` each line starts.
    let mut depth = 0usize;
    for line in text.split('\n') {
        let line = line.trim_end();
        let inside = depth > 0;
        let bytes = line.as_bytes();
        let mut at = 0;
        while at < bytes.len() {
            if depth == 0 && bytes[at..].starts_with(b"//") {
                break;
            }
            if bytes[at..].starts_with(b"/*") {
                depth += 1;
                at += 2;
            } else if depth > 0 && bytes[at..].starts_with(b"*/") {
                depth -= 1;
                at += 2;
            } else {
                at += 1;
            }
        }
        if line.is_empty()
            && !inside
            && (lines.last().is_some_and(|last| last.is_empty()) || lines.is_empty())
        {
            // A blank run before anything is kept below, as one line.
            if lines.is_empty() {
                lines.push(String::new());
            }
            continue;
        }
        lines.push(line.to_owned());
    }
    while lines.len() > 1
        && lines.last().is_some_and(|l| l.is_empty())
        && lines[lines.len() - 2].is_empty()
    {
        lines.pop();
    }
    let indent = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.bytes().take_while(|b| matches!(b, b' ' | b'\t')).count())
        .min()
        .unwrap_or(0);
    lines
        .into_iter()
        .map(|l| {
            if l.trim().is_empty() {
                String::new()
            } else {
                l[indent..].to_owned()
            }
        })
        .collect()
}

/// The comments and blank lines of `text`, a whole file, in order.
fn asides(text: &str) -> Option<Vec<Aside>> {
    let found = tokens(text)?;
    let lines = Lines::new(text);
    let mut out = Vec::new();
    let mut reach = 0usize;
    let mut started = false;
    let mut gaps = Vec::new();
    for token in &found {
        let range = token.span.byte_range();
        if range.start > reach {
            gaps.push((reach, range.start, started));
        }
        reach = reach.max(range.end);
        started = true;
    }
    if reach < text.len() {
        gaps.push((reach, text.len(), started));
    }
    for (from, to, after_code) in gaps {
        let piece = &text[from..to];
        let after = if after_code { lines.of(from) } else { 0 };
        let before = if to < text.len() {
            lines.of(to)
        } else {
            usize::MAX
        };
        let (rest_of_line, whole) = match piece.find('\n') {
            Some(at) if after_code => (&piece[..at], Some(&piece[at + 1..])),
            Some(_) => ("", Some(piece)),
            None if after_code => (piece, None),
            None => ("", Some(piece)),
        };
        let trailing = rest_of_line.trim();
        if !trailing.is_empty() {
            out.push(Aside::Trailing {
                line: after,
                text: trailing.to_owned(),
            });
        }
        let Some(whole) = whole else { continue };
        // `whole` holds the lines after the previous code, then what
        // starts the next code's line: drop that last indent.
        let whole = match whole.rfind('\n') {
            Some(at) if whole[at + 1..].trim().is_empty() => &whole[..at + 1],
            None if whole.trim().is_empty() => "",
            _ => whole,
        };
        if whole.is_empty() {
            continue;
        }
        let block = block_lines(whole.strip_suffix('\n').unwrap_or(whole));
        if block.iter().all(|l| l.is_empty()) && !whole.contains('\n') {
            continue;
        }
        let block = if block.iter().all(|l| l.is_empty()) {
            vec![String::new()]
        } else {
            block
        };
        out.push(Aside::Block {
            after,
            before,
            at: from,
            lines: block,
        });
    }
    Some(out)
}

/// Pairs of indexes, into `a` and `b`, of a longest common subsequence:
/// Myers' method, which is quick when the two differ in few places, as a
/// tree and its printed text do. None past `limit` differences.
fn common(a: &[&str], b: &[&str], limit: usize) -> Option<Vec<(usize, usize)>> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    let limit = (limit as isize).min(n + m);
    let offset = limit + 1;
    let mut v = vec![0isize; (2 * limit + 3) as usize];
    // After d differences, the furthest x on each diagonal k in -d..=d.
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let mut found = None;
    for d in 0..=limit {
        for k in (-d..=d).step_by(2) {
            let at = (k + offset) as usize;
            let mut x = if k == -d || (k != d && v[at - 1] < v[at + 1]) {
                v[at + 1]
            } else {
                v[at - 1] + 1
            };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[at] = x;
            if x >= n && y >= m {
                found = Some(d);
                break;
            }
        }
        trace.push(v[(offset - d) as usize..=(offset + d) as usize].to_vec());
        if found.is_some() {
            break;
        }
    }
    let found = found?;
    let mut pairs = Vec::new();
    let (mut x, mut y) = (n, m);
    for d in (1..=found).rev() {
        let v = &trace[(d - 1) as usize];
        let at = |k: isize| v[(k + d - 1) as usize];
        let k = x - y;
        let previous = if k == -d || (k != d && at(k - 1) < at(k + 1)) {
            k + 1
        } else {
            k - 1
        };
        let start_x = at(previous);
        let start_y = start_x - previous;
        while x > start_x && y > start_y {
            x -= 1;
            y -= 1;
            pairs.push((x as usize, y as usize));
        }
        x = start_x;
        y = start_y;
    }
    while x > 0 && y > 0 {
        x -= 1;
        y -= 1;
        pairs.push((x as usize, y as usize));
    }
    pairs.reverse();
    Some(pairs)
}

/// An entry of a printed list: a place a comment can go before.
struct Unit {
    /// The printed line it starts on.
    line: usize,
    /// Whether only indentation comes before it on that line.
    leads: bool,
    /// The printed tokens it holds, by index.
    tokens: Range<usize>,
    /// The furthest byte of the original any of them came from.
    furthest: Option<usize>,
}

/// The printed port, line by line, with what each line carries.
struct Printed {
    /// Lines from 1; the 0th is unused.
    lines: Vec<String>,
    /// Where in the original each printed token came from, by byte.
    origin: Vec<Option<usize>>,
    /// The printed line of each token.
    token_line: Vec<usize>,
    /// The entries of every printed list, in the order they are printed,
    /// an entry before the entries inside it.
    units: Vec<Unit>,
    /// Whether a token starts on the line.
    code: Vec<bool>,
    /// Whether a token from an earlier line runs into the line, so nothing
    /// may go before it.
    crossed: Vec<bool>,
    /// The original line of the line's first token, if it has one.
    first: Vec<Option<usize>>,
    /// The original line of the last token before the line that has one.
    recent: Vec<Option<usize>>,
    /// The original lines of the line's tokens.
    carries: Vec<BTreeSet<usize>>,
    /// The line's last token.
    last: Vec<String>,
    /// Every original line some printed token carries.
    present: BTreeSet<usize>,
}

impl Printed {
    fn count(&self) -> usize {
        self.lines.len() - 1
    }

    /// Whether a line can go before line `at`.
    fn open(&self, at: usize) -> bool {
        at > self.count() || (self.code[at] && !self.crossed[at])
    }

    /// Whether the code line before `at` ends a statement, an item or a
    /// list entry, or opens a block.
    fn after_statement(&self, at: usize) -> bool {
        match (1..at).rev().find(|&l| self.code[l]) {
            Some(l) => matches!(self.last[l].as_str(), ";" | "{" | "}" | ","),
            None => true,
        }
    }

    /// Where a block that sat after original line `after` and before line
    /// `before` goes, at `from` or later: before the first line that
    /// carries the code after it, or, when that code was rewritten, where
    /// the rewrite begins.
    fn place(&self, from: usize, after: usize, before: usize) -> usize {
        // The last code before the comment that the port kept.
        let kept = self
            .present
            .range(..=after)
            .next_back()
            .copied()
            .unwrap_or(0);
        for at in from..=self.count() {
            if !self.open(at) {
                continue;
            }
            if self.first[at].is_some_and(|line| line >= before)
                || self.recent[at].is_some_and(|line| line >= before)
            {
                return at;
            }
            if self.first[at].is_none()
                && self.after_statement(at)
                && self.recent[at].map_or(kept == 0, |line| line >= kept)
            {
                return at;
            }
        }
        self.count() + 1
    }

    /// Where a block that starts at byte `at` of the original goes, at
    /// line `from` or later, by the list it sits in: before the first
    /// printed entry whose code from after it is the list's, and whose code
    /// from before it is the list's earlier entries, not what holds the
    /// list. At the end of the list, before its closing delimiter. None
    /// when the list's code is not found.
    fn target(&self, from: usize, at: usize, original: &[List]) -> Option<usize> {
        let list = original
            .iter()
            .filter(|l| l.inner.start <= at && at < l.inner.end)
            .min_by_key(|l| l.inner.len())?;
        let inside = |o: usize| list.inner.start <= o && o < list.inner.end;
        let earlier = |o: usize| {
            list.entries
                .iter()
                .any(|e| e.start < at && e.start <= o && o < e.end)
        };
        for unit in &self.units {
            if unit.line < from {
                continue;
            }
            let Some(furthest) = unit.furthest else {
                continue;
            };
            if furthest < at || !inside(furthest) {
                continue;
            }
            let fits = self.origin[unit.tokens.clone()].iter().flatten().all(|&o| {
                if o < at {
                    earlier(o)
                } else {
                    inside(o)
                }
            });
            if fits && (unit.leads || self.open(unit.line)) {
                return Some(unit.line);
            }
        }
        // The end of the list: its closing delimiter, when the line starts
        // with it.
        let close = self
            .origin
            .iter()
            .position(|o| *o == Some(list.inner.end))?;
        let line = self.token_line[close];
        let leads = close == 0 || self.token_line[close - 1] < line;
        (leads && line >= from).then_some(line)
    }

    /// The printed line that ends original line `line`'s code, at `from` or
    /// later, when a comment can follow it.
    fn ends(&self, from: usize, line: usize) -> Option<usize> {
        let mut at = (from..=self.count()).find(|&at| self.carries[at].contains(&line))?;
        while at < self.count() && self.carries[at + 1].contains(&line) {
            at += 1;
        }
        let next_open = at + 1 > self.count() || !self.crossed[at + 1];
        next_open.then_some(at)
    }

    fn indent(&self, at: usize) -> String {
        if at > self.count() {
            return String::new();
        }
        let line = &self.lines[at];
        let indent = &line[..line.len() - line.trim_start().len()];
        if line.trim_start().starts_with(['}', ')', ']']) {
            format!("{indent}    ")
        } else {
            indent.to_owned()
        }
    }
}

fn printed(text: &str, tree: &[Token], reference: Span) -> Option<Printed> {
    let out = tokens(text)?;
    let a: Vec<&str> = tree.iter().map(|t| t.text.as_str()).collect();
    let b: Vec<&str> = out.iter().map(|t| t.text.as_str()).collect();
    let pairs = common(&a, &b, 2_000)?;
    let mut origin: Vec<Option<usize>> = vec![None; out.len()];
    let mut origin_at: Vec<Option<usize>> = vec![None; out.len()];
    for (i, j) in pairs {
        let span = tree[i].span;
        if reference.join(span).is_some() {
            origin[j] = Some(span.start().line);
            origin_at[j] = Some(span.byte_range().start);
        }
    }
    let token_line: Vec<usize> = out.iter().map(|t| t.span.start().line).collect();
    // The entries of the printed lists, each with the tokens it holds.
    let starts: Vec<usize> = out.iter().map(|t| t.span.byte_range().start).collect();
    let mut entries: Vec<Range<usize>> = match syn::parse_file(text) {
        Ok(file) => lists(&file, text.len())
            .into_iter()
            .flat_map(|list| list.entries)
            .filter(|e| e.start < e.end)
            .collect(),
        Err(_) => Vec::new(),
    };
    entries.sort_by_key(|e| (e.start, std::cmp::Reverse(e.end)));
    entries.dedup();
    let line_of = Lines::new(text);
    let units: Vec<Unit> = entries
        .into_iter()
        .map(|e| {
            let tokens =
                starts.partition_point(|&b| b < e.start)..starts.partition_point(|&b| b < e.end);
            let line = line_of.of(e.start);
            let line_start = line_of.0.get(line - 1).copied().unwrap_or(0);
            Unit {
                line,
                leads: text[line_start.min(e.start)..e.start].trim().is_empty(),
                furthest: origin_at[tokens.clone()].iter().flatten().max().copied(),
                tokens,
            }
        })
        .collect();
    let lines: Vec<String> = std::iter::once(String::new())
        .chain(text.lines().map(str::to_owned))
        .collect();
    let count = lines.len() - 1;
    let mut code = vec![false; count + 2];
    let mut crossed = vec![false; count + 2];
    let mut first: Vec<Option<usize>> = vec![None; count + 2];
    let mut recent: Vec<Option<usize>> = vec![None; count + 2];
    let mut carries: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); count + 2];
    let mut last = vec![String::new(); count + 2];
    let mut present = BTreeSet::new();
    let mut running = None;
    let mut line_seen = 0;
    for (token, origin) in out.iter().zip(&origin) {
        let start = token.span.start().line;
        let end = token.span.end().line;
        if start > count {
            continue;
        }
        if start != line_seen {
            if let Some(between) = recent.get_mut(line_seen + 1..=start) {
                between.fill(running);
            }
            line_seen = start;
        }
        if !code[start] {
            code[start] = true;
            first[start] = *origin;
        }
        if let Some(spanned) = crossed.get_mut(start + 1..=end.min(count)) {
            spanned.fill(true);
        }
        if let Some(line) = origin {
            carries[start].insert(*line);
            present.insert(*line);
            running = Some(*line);
        }
        last[start] = token.text.clone();
    }
    if let Some(rest) = recent.get_mut(line_seen + 1..=count + 1) {
        rest.fill(running);
    }
    Some(Printed {
        lines,
        origin: origin_at,
        token_line,
        units,
        code,
        crossed,
        first,
        recent,
        carries,
        last,
        present,
    })
}

/// `printed`, the port of `original`, with the original's comments and
/// blank lines carried over. `tree` is what was printed; `reference` is a
/// span of the original's parse, which says which of the tree's tokens came
/// from it. None when they cannot be carried without changing the code.
pub(super) fn carry(
    original: &str,
    tree: &syn::File,
    printed: &str,
    reference: Span,
) -> Option<String> {
    let original = original.strip_prefix('\u{feff}').unwrap_or(original);
    let asides = asides(original)?;
    if asides.is_empty() {
        return Some(printed.to_owned());
    }
    let mut tree_tokens = Vec::new();
    flatten(tree.to_token_stream(), &mut tree_tokens);
    let lines = self::printed(printed, &tree_tokens, reference)?;
    let original_lists = match syn::parse_file(original) {
        Ok(file) => lists(&file, original.len()),
        Err(_) => Vec::new(),
    };
    // What goes before each line, and after it.
    let mut before: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    let mut after: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    let mut cursor = 1;
    for aside in asides {
        match aside {
            Aside::Trailing { line, text } => {
                if let Some(at) = lines.ends(cursor, line) {
                    after.entry(at).or_default().push(text);
                    cursor = at + 1;
                    continue;
                }
                let at = lines.place(cursor, line, line + 1);
                let indent = lines.indent(at);
                before
                    .entry(at)
                    .or_default()
                    .push(format!("{indent}{text}"));
                cursor = at;
            }
            Aside::Block {
                after: from,
                before: to,
                at: byte,
                lines: block,
            } => {
                let at = lines
                    .target(cursor, byte, &original_lists)
                    .unwrap_or_else(|| lines.place(cursor, from, to));
                cursor = at;
                let blank = block.iter().all(|l| l.is_empty());
                if blank {
                    // A blank line goes between statements and items, not
                    // at the edge of a block or of the file.
                    let opens = (1..at)
                        .rev()
                        .find(|&l| lines.code[l])
                        .is_none_or(|l| matches!(lines.last[l].as_str(), "{" | "(" | "["));
                    let closes = at > lines.count()
                        || lines.lines[at].trim_start().starts_with(['}', ')', ']']);
                    let doubled = before
                        .get(&at)
                        .and_then(|lines| lines.last())
                        .is_some_and(|l| l.is_empty());
                    if opens || closes || doubled {
                        continue;
                    }
                    before.entry(at).or_default().push(String::new());
                    continue;
                }
                let indent = lines.indent(at);
                let entry = before.entry(at).or_default();
                for line in block {
                    if line.is_empty() {
                        if entry.last().is_some_and(|l| !l.is_empty())
                            || (entry.is_empty() && at > 1)
                        {
                            entry.push(String::new());
                        }
                    } else {
                        entry.push(format!("{indent}{line}"));
                    }
                }
                while entry.last().is_some_and(|l| l.is_empty()) && at > lines.count() {
                    entry.pop();
                }
            }
        }
    }
    let mut out = String::with_capacity(printed.len() + printed.len() / 4);
    for at in 1..=lines.count() + 1 {
        if let Some(inserted) = before.get(&at) {
            for line in inserted {
                out.push_str(line);
                out.push('\n');
            }
        }
        if at > lines.count() {
            break;
        }
        out.push_str(&lines.lines[at]);
        if let Some(trailing) = after.get(&at) {
            for text in trailing {
                out.push(' ');
                out.push_str(text);
            }
        }
        out.push('\n');
    }
    // The comments change no token.
    same(printed, &out).then_some(out)
}

/// Whether two texts hold the same tokens.
pub(super) fn same(a: &str, b: &str) -> bool {
    match (tokens(a), tokens(b)) {
        (Some(a), Some(b)) => a.len() == b.len() && a.iter().zip(&b).all(|(x, y)| x.text == y.text),
        _ => false,
    }
}

/// Whether `a` and `b` are the same tokens but for a comma that ends a list
/// before its closing delimiter, which the printer adds where it breaks a
/// call's arguments over lines. A comma before `>` can only end a list of
/// generic arguments.
pub(super) fn same_but_closing_commas(a: &str, b: &str) -> bool {
    let kept = |text: &str| -> Option<Vec<String>> {
        let found = tokens(text)?;
        let closes = |at: usize| {
            found
                .get(at)
                .is_some_and(|t| matches!(t.text.as_str(), ")" | "]" | "}" | ">"))
        };
        Some(
            found
                .iter()
                .enumerate()
                .filter(|(at, t)| !(t.text == "," && closes(at + 1)))
                .map(|(_, t)| t.text.clone())
                .collect(),
        )
    };
    matches!((kept(a), kept(b)), (Some(a), Some(b)) if a == b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_common_subsequence_pairs_equal_items_in_order() {
        let a = ["a", "b", "c", "d", "e"];
        let b = ["a", "x", "c", "d", "y", "e"];
        let pairs = common(&a, &b, 100).unwrap();
        assert_eq!(pairs, vec![(0, 0), (2, 2), (3, 3), (4, 5)]);
        assert_eq!(common(&a, &a, 0).unwrap().len(), 5);
        assert!(common(&a, &["q", "r", "s", "t", "u"], 3).is_none());
        assert_eq!(common(&[], &["q"], 5).unwrap(), Vec::new());
    }

    #[test]
    fn comments_and_blank_lines_are_found_between_tokens() {
        let text = "// head\n\nfn a() {} // after a\n\n\n/// doc\nfn b() {\n    /* one\n\n       two */\n    x();\n}\n";
        let found = asides(text).unwrap();
        assert_eq!(
            found,
            vec![
                Aside::Block {
                    after: 0,
                    before: 3,
                    at: 0,
                    lines: vec!["// head".into(), String::new()],
                },
                Aside::Trailing {
                    line: 3,
                    text: "// after a".into()
                },
                Aside::Block {
                    after: 3,
                    before: 6,
                    at: 18,
                    lines: vec![String::new()]
                },
                Aside::Block {
                    after: 7,
                    before: 11,
                    at: 48,
                    lines: vec!["/* one".into(), String::new(), "   two */".into()],
                },
            ]
        );
    }

    /// The original rewritten by `change`, printed, with its comments.
    fn ported(original: &str, change: impl FnOnce(&mut syn::File)) -> String {
        let mut file = syn::parse_file(original).unwrap();
        let reference = file.to_token_stream().into_iter().next().unwrap().span();
        change(&mut file);
        let printed = prettyplease::unparse(&file);
        carry(original, &file, &printed, reference).unwrap()
    }

    fn body(file: &mut syn::File) -> &mut syn::Block {
        match &mut file.items[0] {
            Item::Fn(f) => &mut f.block,
            _ => panic!("a function first"),
        }
    }

    #[test]
    fn a_comment_on_statements_a_rewrite_merged_goes_before_the_rewrite() {
        let original = "fn f() {\n    // Build it.\n    let a = one();\n    let b = two(a);\n    // Send it.\n    send(b)?;\n\n    // Done.\n    done();\n}\n";
        let port = ported(original, |file| {
            let block = body(file);
            let Stmt::Local(first) = &block.stmts[0] else {
                panic!()
            };
            let one = first.init.as_ref().unwrap().expr.clone();
            let Stmt::Expr(Expr::Try(sent), _) = &block.stmts[2] else {
                panic!()
            };
            let Expr::Call(send) = sent.expr.as_ref() else {
                panic!()
            };
            let b = send.args[0].clone();
            block.stmts.splice(0..3, [parse_quote!(go(#one, #b)?;)]);
        });
        assert_eq!(
            port,
            "fn f() {\n    // Build it.\n    // Send it.\n    go(one(), b)?;\n\n    // Done.\n    done();\n}\n"
        );
    }

    #[test]
    fn a_comment_after_a_rewritten_call_stays_after_it() {
        let original = "fn f() {\n    let s = seeds();\n    pay(s, amount())?;\n    // Mark it.\n    mark();\n}\n";
        let port = ported(original, |file| {
            let block = body(file);
            let Stmt::Expr(Expr::Try(paid), _) = &block.stmts[1] else {
                panic!()
            };
            let Expr::Call(pay) = paid.expr.as_ref() else {
                panic!()
            };
            let amount = pay.args[1].clone();
            block.stmts.splice(
                0..2,
                [parse_quote!({
                    let value = #amount;
                    sign(|s| pay(s, value))
                }?;)],
            );
        });
        assert_eq!(
            port,
            "fn f() {\n    {\n        let value = amount();\n        sign(|s| pay(s, value))\n    }?;\n    // Mark it.\n    mark();\n}\n"
        );
    }

    #[test]
    fn comments_inside_a_block_and_at_its_end_stay_there() {
        let original = "fn f() {\n    if x {\n        // inside\n        foo();\n    }\n    bar();\n    // last\n}\n";
        assert_eq!(ported(original, |_| {}), original);
        let port = ported(original, |file| {
            let block = body(file);
            block.stmts.insert(0, parse_quote!(first();));
        });
        assert_eq!(
            port,
            "fn f() {\n    first();\n    if x {\n        // inside\n        foo();\n    }\n    bar();\n    // last\n}\n"
        );
    }
}
