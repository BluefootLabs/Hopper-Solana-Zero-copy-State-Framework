//! `hopper lint` - account-relationship checker for Hopper programs.
//!
//! Walks every `.rs` file under the project `src/` tree, parses
//! `#[derive(Accounts)]`, `#[hopper::context]` and `#[accounts]` structs
//! with `syn` (inline modules included), extracts account constraints, and
//! emits a cross-context relationship graph in one of four formats (ASCII,
//! Mermaid, DOT, JSON) alongside a diagnostic list that calls out:
//!
//! - An instruction nobody signs while it holds a writable account. Anyone
//!   can run it, which is right for a crank and wrong for most other
//!   things, so the context has to say so with a `/// PERMISSIONLESS:` line.
//! - A signer whose signature is required and then compared with nothing:
//!   no `has_one`, seed, `constraint` or token authority names it, and it
//!   pays for nothing. Any keypair satisfies such a check. A `/// CHECK:`
//!   line on the field records a reason the handler makes the comparison
//!   itself.
//! - Accounts declared writable (`mut`) without an `#[invariant(...)]`
//!   tag on the containing context. Writable accounts should carry at
//!   least one named invariant so the receipt chain can surface
//!   meaningful failure attribution.
//! - `has_one` references that do not resolve to a sibling field in
//!   the same context.
//! - `dup` references that do not resolve.
//! - Fields with `init` but no `payer` (restated here because the context
//!   macro error is deep in proc-macro land and not all IDEs surface it
//!   promptly).
//! - `seeds = [...]` without `bump`.
//! - Token-2022 `extensions::*` constraints without a matching
//!   `token::token_program` or `mint::token_program` override pinning
//!   the account to Token-2022.
//! - Metaplex `metadata::*` / `master_edition::*` account keywords that
//!   are only partially declared.
//! - Program-like crates that do not opt into Hopper's on-chain
//!   `no_allocator!()` / `nostd_panic_handler!()` markers.
//!
//! The graph models relationships between contexts. An edge
//! `Deposit -> vault` means the `Deposit` context declares a field
//! named `vault`; edges carry the field's constraints as a
//! space-separated label. Cross-context edges (`Deposit.vault`
//! referencing the same account type `Vault` declared with
//! `#[hopper::state]`) are drawn when we can resolve the type.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process;

use syn::{Attribute, File, Item, ItemStruct, Type};

pub fn cmd_lint(args: &[String]) {
    if matches!(args.first().map(String::as_str), Some("svm" | "zc")) {
        cmd_lint_zc(&args[1..]);
        return;
    }

    if args.iter().any(|a| matches!(a.as_str(), "--help" | "-h")) {
        print_usage();
        return;
    }

    let mut project = PathBuf::from(".");
    let mut format = OutputFormat::Ascii;
    let mut fail_on_warn = false;
    let mut deny_escapes = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--project" => {
                i += 1;
                project = PathBuf::from(args.get(i).cloned().unwrap_or_default());
            }
            "--graph" => {
                i += 1;
                format = match args.get(i).map(String::as_str) {
                    Some("ascii") => OutputFormat::Ascii,
                    Some("mermaid") => OutputFormat::Mermaid,
                    Some("dot") => OutputFormat::Dot,
                    Some("json") => OutputFormat::Json,
                    Some(other) => {
                        eprintln!("unknown --graph format: {other}");
                        eprintln!("allowed: ascii, mermaid, dot, json");
                        process::exit(1);
                    }
                    None => {
                        eprintln!("`--graph` requires a value");
                        process::exit(1);
                    }
                };
            }
            "--fail-on-warn" => fail_on_warn = true,
            "--deny-escapes" => deny_escapes = true,
            other => {
                eprintln!("unknown lint flag: {other}");
                print_usage();
                process::exit(1);
            }
        }
        i += 1;
    }

    let mut report = match lint_project(&project) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("hopper lint failed: {e}");
            process::exit(1);
        }
    };

    // Policy-escape audit: every ledger-bypassing accessor in program
    // source is surfaced, Warn by default (systems mode is legal),
    // Error under --deny-escapes (CI: the safe path is provably the
    // only path taken).
    report
        .diagnostics
        .extend(scan_policy_escapes(&project, deny_escapes));

    match format {
        OutputFormat::Ascii => render_ascii(&report),
        OutputFormat::Mermaid => render_mermaid(&report),
        OutputFormat::Dot => render_dot(&report),
        OutputFormat::Json => render_json(&report),
    }

    for d in &report.diagnostics {
        println!("{}", d.format());
    }

    let has_errors = report.diagnostics.iter().any(|d| d.level == Level::Error);
    let has_warns = report.diagnostics.iter().any(|d| d.level == Level::Warn);
    if has_errors || (fail_on_warn && has_warns) {
        process::exit(1);
    }
}

fn print_usage() {
    eprintln!("Usage: hopper lint [options]");
    eprintln!("       hopper lint --deny-escapes   # policy-escape audit as errors (CI)");
    eprintln!("       hopper lint zc [--project <path>] [--fail-on-warn]");
    eprintln!("       hopper lint svm [--project <path>] [--fail-on-warn]  # compatibility alias");
    eprintln!();
    eprintln!("Options:");
    eprintln!("  --project <path>       Project root (default: current dir)");
    eprintln!("  --graph <format>       Output format: ascii | mermaid | dot | json");
    eprintln!("                         default: ascii");
    eprintln!("  --fail-on-warn         Exit 1 on warnings in addition to errors");
    eprintln!("  zc                     Scan for zero-copy footguns in typed contexts");
    eprintln!("  svm                    Compatibility alias for zc");
    eprintln!();
    eprintln!("Lints the cross-context account relationship graph in a Hopper");
    eprintln!("project, including Metaplex context keywords and on-chain");
    eprintln!("zero-allocation markers. Prints the graph and every diagnostic");
    eprintln!("found. Exits non-zero when an error-level diagnostic is surfaced.");
}

fn cmd_lint_zc(args: &[String]) {
    let mut project = PathBuf::from(".");
    let mut fail_on_warn = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--project" => {
                i += 1;
                project = PathBuf::from(args.get(i).cloned().unwrap_or_default());
            }
            "--fail-on-warn" => fail_on_warn = true,
            "--help" | "-h" => {
                print_usage();
                return;
            }
            other => {
                eprintln!("unknown lint zc flag: {other}");
                print_usage();
                process::exit(1);
            }
        }
        i += 1;
    }

    let mut files = Vec::new();
    collect_rs_files(&project.join("src"), &mut files);
    collect_rs_files(&project.join("programs"), &mut files);
    if files.is_empty() {
        eprintln!("hopper lint zc found no Rust source files under src/ or programs/");
        process::exit(1);
    }

    let mut diagnostics = Vec::new();
    for file in files {
        let Ok(text) = fs::read_to_string(&file) else {
            continue;
        };
        let context_is_typed = text.contains("derive(Accounts)")
            || text.contains("#[derive(hopper::Accounts)]")
            || text.contains("#[hopper::context]");
        if !context_is_typed {
            continue;
        }
        for (idx, line) in text.lines().enumerate() {
            let message = if line.contains(".is_signer()") || line.contains(".check_signer()") {
                Some("manual signer check found in a typed-context source; prefer Signer<'info> or #[account(signer)] unless this is a raw remaining account")
            } else if line.contains(".check_owned_by(") || line.contains(".owned_by(") {
                Some("manual owner check found in a typed-context source; prefer owner = expr on the account field unless this is a raw remaining account")
            } else if line.contains(".is_writable()") || line.contains(".check_writable()") {
                Some("manual writable check found in a typed-context source; prefer #[account(mut)] unless this is a raw remaining account")
            } else if line.contains("try_borrow()?") && line.contains(".to_vec()") {
                Some("account data copied into Vec inside a typed-context source; prefer a zero-copy account view or field accessor")
            } else if line.contains("try_from_slice(") || line.contains("deserialize(") {
                Some("deserialization found in a typed-context source; prefer Hopper zero-copy views when the account layout is known")
            } else {
                None
            };
            if let Some(message) = message {
                diagnostics.push(Diagnostic {
                    level: Level::Warn,
                    context: format!("{}:{}", file.display(), idx + 1),
                    field: None,
                    message: message.to_string(),
                    source_file: file.clone(),
                });
            }
        }
    }

    if diagnostics.is_empty() {
        println!("PASS lint zc: no zero-copy footguns found");
        return;
    }
    for diagnostic in &diagnostics {
        println!("{}", diagnostic.format());
    }
    if fail_on_warn {
        process::exit(1);
    }
}

/// The ledger-bypassing accessor inventory: every `hopper-native`
/// `AccountView` entry point that reaches account bytes WITHOUT the
/// account borrow byte, the segment borrow ledger, the touch log, or
/// the `strict_writes` gate seeing it. Each is a deliberate,
/// documented systems-mode escape hatch, `unsafe fn` (or raw-pointer
/// returning) by construction, and each is what makes the honest
/// claim precise: Hopper's safe path is MEDIATED, and the bypasses are
/// grep-able and CI-deniable, where a competitor's DEFAULT path is the
/// unmediated one.
///
/// Method-call syntax (leading `.`) keeps definitions and doc comments
/// out of scope. The unsafe raw `owner()` getter is deliberately NOT
/// listed: its name collides with the safe `owner()` getters used
/// everywhere, and it grants read-only access; not a write-path
/// escape.
const ESCAPE_PATTERNS: &[(&str, &str)] = &[
    (
        ".borrow_unchecked(",
        "reads account bytes without the borrow byte or the touch log",
    ),
    (
        ".borrow_unchecked_mut(",
        "hands out &mut account bytes past the borrow byte, the segment ledger, the touch log, AND the strict_writes gate",
    ),
    (
        ".segment_ref_unchecked",
        "segment read without a ledger lease",
    ),
    (
        ".segment_mut_unchecked",
        "segment write without a ledger lease or the strict_writes gate",
    ),
    // No trailing paren: these are generic and usually turbofished
    // (`.raw_ref::<T>()`).
    (
        ".raw_ref",
        "raw typed overlay with no borrow or policy mediation",
    ),
    (
        ".raw_mut",
        "raw mutable typed overlay with no borrow or policy mediation",
    ),
    // The loads `#[derive(Accounts)]` binds `State` / `StateMut` fields
    // with. They keep the borrow byte, the write gate and the touch log,
    // and trust the caller for the layout check.
    (
        ".load_prevalidated",
        "typed load that trusts an earlier layout check instead of making one",
    ),
    (
        ".load_mut_prevalidated",
        "typed mutable load that trusts an earlier layout check instead of making one",
    ),
    (
        "::hold_validated(",
        "holds an account as `State` / `StateMut` on the strength of an earlier layout check",
    ),
    (
        ".resize_unchecked(",
        "resizes without the borrow-liveness or rent checks safe_realloc performs",
    ),
    (
        ".close_unchecked(",
        "closes without owner/writable checks or the lamport gate",
    ),
    (
        ".close_to_unchecked(",
        "closes to a destination without owner/writable checks (the ambient transition gate and lamport funnel still apply)",
    ),
    (
        ".data_ptr_unchecked(",
        "leaks the raw data pointer; every later access is invisible to the ledger",
    ),
    (
        ".assign(",
        "rewrites the account OWNER with no lifecycle checks (AccountView::assign)",
    ),
];

/// Scan the project's program source for ledger-bypassing accessor
/// calls (see [`ESCAPE_PATTERNS`]). Comment lines are skipped; every
/// hit names the pattern, the reason it is an escape, and the mediated
/// alternative. `deny` promotes the findings to [`Level::Error`] so a
/// CI invocation (`hopper lint --deny-escapes`) fails the build,
/// making "every write in this program routes through the governed
/// surface" a machine-checked property instead of a code-review hope.
fn scan_policy_escapes(project: &Path, deny: bool) -> Vec<Diagnostic> {
    let mut files = Vec::new();
    collect_rs_files(&project.join("src"), &mut files);
    collect_rs_files(&project.join("programs"), &mut files);

    let level = if deny { Level::Error } else { Level::Warn };
    let mut diagnostics = Vec::new();
    for file in files {
        let Ok(text) = fs::read_to_string(&file) else {
            continue;
        };
        for (idx, line) in text.lines().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("//") || trimmed.starts_with("///") || trimmed.starts_with("//!")
            {
                continue;
            }
            for (pattern, why) in ESCAPE_PATTERNS {
                if trimmed.contains(pattern) {
                    diagnostics.push(Diagnostic {
                        level,
                        context: format!("{}:{}", file.display(), idx + 1),
                        field: None,
                        message: format!(
                            "policy escape `{}`: {why}. Route through Context \
                             (`segment_mut`, typed accessors, `load_mut`) so the borrow \
                             ledger, touch map, and strict_writes gate govern the access, \
                             or keep it deliberately and drop `--deny-escapes`.",
                            pattern.trim_end_matches('(')
                        ),
                        source_file: file.clone(),
                    });
                }
            }
        }
    }
    diagnostics
}

/// Result of an inline lint pass: the count of error- and warn-level
/// diagnostics, plus the formatted lines themselves so callers can
/// print them in their own output stream.
pub struct LintSummary {
    pub errors: usize,
    pub warnings: usize,
    pub lines: Vec<String>,
}

/// Programmatic entry point for `hopper compile --lint`. Runs the
/// account-relationship checker over `project_root` (no graph output,
/// just diagnostics) and returns a structured summary the caller can
/// print and act on. Mirrors the diagnostic surface of `cmd_lint`
/// without printing or process-exiting from inside this function.
pub fn run_lint_diagnostics(project_root: &Path) -> Result<LintSummary, String> {
    let report = lint_project(project_root)?;
    let mut errors = 0usize;
    let mut warnings = 0usize;
    let mut lines = Vec::with_capacity(report.diagnostics.len());
    for d in &report.diagnostics {
        match d.level {
            Level::Error => errors += 1,
            Level::Warn => warnings += 1,
            Level::Info => {}
        }
        lines.push(d.format());
    }
    Ok(LintSummary {
        errors,
        warnings,
        lines,
    })
}

/// The warnings and errors `hopper build` prints after a successful SBF
/// build. Notes are left to `hopper lint`, and a tree this pass cannot read
/// yields nothing: the build has already said what it thinks of it.
pub fn build_findings(project_root: &Path) -> Vec<String> {
    match lint_project(project_root) {
        Ok(report) => report
            .diagnostics
            .iter()
            .filter(|d| d.level != Level::Info)
            .map(Diagnostic::format)
            .collect(),
        Err(_) => Vec::new(),
    }
}

enum OutputFormat {
    Ascii,
    Mermaid,
    Dot,
    Json,
}

// ---- report types ----------------------------------------------------------

struct Report {
    contexts: Vec<ContextInfo>,
    states: Vec<String>,
    diagnostics: Vec<Diagnostic>,
    has_program_entrypoint: bool,
    has_no_allocator: bool,
    has_panic_handler: bool,
}

struct ContextInfo {
    name: String,
    fields: Vec<FieldInfo>,
    source_file: PathBuf,
    has_validate_hook: bool,
    has_invariant_attr: bool,
    /// The context carries a `/// PERMISSIONLESS:` line: its author states
    /// that anyone may run the instruction.
    permissionless: bool,
    /// A `#[composite]` field embeds another context, whose signers this
    /// pass cannot see, so the signer checks are skipped.
    has_composite: bool,
}

struct FieldInfo {
    name: String,
    type_name: String,
    constraints: Vec<String>,
    is_mut: bool,
    is_signer: bool,
    /// `Option<..>`: the account may be absent, so a signer of this shape
    /// is not guaranteed.
    is_optional: bool,
    /// The field carries a `/// CHECK:` line.
    acknowledged: bool,
    /// Identifiers on the value side of this field's `#[account(..)]`
    /// entries: the sibling accounts its constraints name.
    refs: Vec<String>,
    is_init: bool,
    has_payer: bool,
    has_seeds: bool,
    has_bump: bool,
    has_one_targets: Vec<String>,
    dup_target: Option<String>,
    has_extension_constraint: bool,
    pins_token_2022: bool,
    metadata_keys: Vec<String>,
    master_edition_keys: Vec<String>,
}

struct Diagnostic {
    level: Level,
    context: String,
    field: Option<String>,
    message: String,
    source_file: PathBuf,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Level {
    Error,
    Warn,
    Info,
}

impl Diagnostic {
    fn format(&self) -> String {
        let level = match self.level {
            Level::Error => "ERROR",
            Level::Warn => "WARN ",
            Level::Info => "INFO ",
        };
        let where_ = match &self.field {
            Some(f) => format!("{}.{}", self.context, f),
            None => self.context.clone(),
        };
        format!(
            "{level} {:<28} {} ({})",
            where_,
            self.message,
            self.source_file.display()
        )
    }
}

// ---- driver ----------------------------------------------------------------

fn lint_project(root: &Path) -> Result<Report, String> {
    let src_dirs = [root.join("src"), root.join("programs")];
    let mut files: Vec<PathBuf> = Vec::new();
    for dir in &src_dirs {
        collect_rs_files(dir, &mut files);
    }
    if files.is_empty() {
        return Err(format!(
            "no Rust source files found under {} or {}",
            src_dirs[0].display(),
            src_dirs[1].display()
        ));
    }

    let mut contexts: Vec<ContextInfo> = Vec::new();
    let mut states: Vec<String> = Vec::new();
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    let mut has_program_entrypoint = false;
    let mut has_no_allocator = false;
    let mut has_panic_handler = false;

    for file_path in &files {
        let text = fs::read_to_string(file_path)
            .map_err(|e| format!("read {}: {e}", file_path.display()))?;
        has_program_entrypoint |= looks_like_program_entrypoint(&text);
        // `nostd_runtime!()` is both markers in one call.
        let runtime = text.contains("nostd_runtime!()") || text.contains("nostd_runtime ! ()");
        has_no_allocator |=
            runtime || text.contains("no_allocator!()") || text.contains("no_allocator ! ()");
        has_panic_handler |= runtime
            || text.contains("nostd_panic_handler!()")
            || text.contains("nostd_panic_handler ! ()");
        let parsed: File = match syn::parse_file(&text) {
            Ok(f) => f,
            Err(e) => {
                diagnostics.push(Diagnostic {
                    level: Level::Warn,
                    context: file_path.display().to_string(),
                    field: None,
                    message: format!("skipped (syn parse failed: {e})"),
                    source_file: file_path.clone(),
                });
                continue;
            }
        };
        collect_items(&parsed.items, file_path, &mut contexts, &mut states);
    }

    for ctx in &contexts {
        run_diagnostics(ctx, &mut diagnostics);
    }

    if has_program_entrypoint && !has_no_allocator {
        diagnostics.push(Diagnostic {
            level: Level::Warn,
            context: "crate".into(),
            field: None,
            message: "program entrypoint detected but no `no_allocator!()` marker found; add it near the crate root for on-chain zero-heap enforcement".into(),
            source_file: root.to_path_buf(),
        });
    }
    if has_program_entrypoint && !has_panic_handler {
        diagnostics.push(Diagnostic {
            level: Level::Warn,
            context: "crate".into(),
            field: None,
            message: "program entrypoint detected but no `nostd_panic_handler!()` marker found; add it near the crate root for deterministic on-chain panic behavior".into(),
            source_file: root.to_path_buf(),
        });
    }

    Ok(Report {
        contexts,
        states,
        diagnostics,
        has_program_entrypoint,
        has_no_allocator,
        has_panic_handler,
    })
}

fn looks_like_program_entrypoint(text: &str) -> bool {
    text.contains("hopper_entrypoint!")
        || text.contains("hopper_fast_entrypoint!")
        || text.contains("hopper_lazy_entrypoint!")
        || text.contains("program_entrypoint!")
        || text.contains("fast_entrypoint!")
        || text.contains("lazy_entrypoint!")
        || text.contains("#[hopper::program]")
        || text.contains("#[program]")
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
                if name.starts_with('.') || name == "target" {
                    continue;
                }
            }
            collect_rs_files(&p, out);
        } else if p.extension().map(|e| e == "rs").unwrap_or(false) {
            out.push(p);
        }
    }
}

enum Classify {
    Context,
    State,
    Neither,
}

/// Sort the structs of one file into contexts and states. Programs often
/// declare contexts inside a module, so inline modules are walked too.
fn collect_items(
    items: &[Item],
    source_file: &Path,
    contexts: &mut Vec<ContextInfo>,
    states: &mut Vec<String>,
) {
    for item in items {
        match item {
            Item::Struct(s) => match classify(s) {
                Classify::Context => contexts.push(extract_context(s, source_file)),
                Classify::State => states.push(s.ident.to_string()),
                Classify::Neither => {}
            },
            Item::Mod(module) => {
                if let Some((_, nested)) = &module.content {
                    collect_items(nested, source_file, contexts, states);
                }
            }
            _ => {}
        }
    }
}

fn classify(s: &ItemStruct) -> Classify {
    for attr in &s.attrs {
        let path = attr.path();
        let Some(last) = path.segments.last() else {
            continue;
        };
        if last.ident == "derive" {
            // `#[derive(Accounts)]`, the form most programs use.
            let mut derives_accounts = false;
            let _ = attr.parse_nested_meta(|meta| {
                if meta
                    .path
                    .segments
                    .last()
                    .is_some_and(|segment| segment.ident == "Accounts")
                {
                    derives_accounts = true;
                }
                Ok(())
            });
            if derives_accounts {
                return Classify::Context;
            }
            continue;
        }
        match last.ident.to_string().as_str() {
            "context" | "accounts" | "hopper_context" => return Classify::Context,
            "state" | "account" | "hopper_state" => return Classify::State,
            _ => {}
        }
    }
    Classify::Neither
}

/// Whether any doc line on an item starts with `marker` (`CHECK:` on a
/// field, `PERMISSIONLESS:` on a context).
fn has_doc_marker(attrs: &[Attribute], marker: &str) -> bool {
    attrs.iter().any(|attr| {
        if !attr.path().is_ident("doc") {
            return false;
        }
        match &attr.meta {
            syn::Meta::NameValue(pair) => match &pair.value {
                syn::Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Str(text),
                    ..
                }) => text.value().trim_start().starts_with(marker),
                _ => false,
            },
            _ => false,
        }
    })
}

/// The outermost wrapper of a field type and whether it sits in an
/// `Option`: `Option<Signer<'info>>` gives `("Signer", true)`.
fn outer_wrapper(ty: &Type) -> (String, bool) {
    let Type::Path(path) = ty else {
        return (String::new(), false);
    };
    let Some(last) = path.path.segments.last() else {
        return (String::new(), false);
    };
    if last.ident == "Option" {
        if let syn::PathArguments::AngleBracketed(args) = &last.arguments {
            for arg in &args.args {
                if let syn::GenericArgument::Type(inner) = arg {
                    return (outer_wrapper(inner).0, true);
                }
            }
        }
    }
    (last.ident.to_string(), false)
}

/// Identifiers on the value side of each entry of an `#[account(..)]` list.
///
/// `has_one = authority`, `seeds = [b"v", authority.address().as_array()]`
/// and `token::authority = authority` all yield `authority`. Keys are not
/// collected, so a field that happens to be called `payer` is not mistaken
/// for a reference in every `payer = other` entry.
fn value_idents(attr: &Attribute, out: &mut Vec<String>) {
    fn walk(tree: &proc_macro2::TokenTree, out: &mut Vec<String>) {
        match tree {
            proc_macro2::TokenTree::Ident(ident) => out.push(ident.to_string()),
            proc_macro2::TokenTree::Group(group) => {
                for inner in group.stream() {
                    walk(&inner, out);
                }
            }
            _ => {}
        }
    }
    let syn::Meta::List(list) = &attr.meta else {
        return;
    };
    let mut in_value = false;
    for tree in list.tokens.clone() {
        match &tree {
            proc_macro2::TokenTree::Punct(punct) if punct.as_char() == ',' => in_value = false,
            proc_macro2::TokenTree::Punct(punct) if punct.as_char() == '=' && !in_value => {
                in_value = true
            }
            _ if in_value => walk(&tree, out),
            _ => {}
        }
    }
}

fn extract_context(s: &ItemStruct, source_file: &Path) -> ContextInfo {
    let name = s.ident.to_string();
    let has_validate_hook = s.attrs.iter().any(|a| a.path().is_ident("validate"));
    let has_invariant_attr = s.attrs.iter().any(|a| a.path().is_ident("invariant"));
    let permissionless = has_doc_marker(&s.attrs, "PERMISSIONLESS:");
    let mut has_composite = false;

    let mut fields: Vec<FieldInfo> = Vec::new();
    if let syn::Fields::Named(named) = &s.fields {
        for f in &named.named {
            let Some(ident) = &f.ident else { continue };
            let type_name = type_to_string(&f.ty);
            let (wrapper, is_optional) = outer_wrapper(&f.ty);
            has_composite |= f.attrs.iter().any(|a| a.path().is_ident("composite"));
            let mut info = FieldInfo {
                name: ident.to_string(),
                type_name,
                constraints: Vec::new(),
                // `StateMut<'info, T>` implies `mut`, as the derive reads it.
                is_mut: wrapper == "StateMut",
                is_signer: matches!(wrapper.as_str(), "Signer" | "HopperSigner"),
                is_optional,
                acknowledged: has_doc_marker(&f.attrs, "CHECK:"),
                refs: Vec::new(),
                is_init: false,
                has_payer: false,
                has_seeds: false,
                has_bump: false,
                has_one_targets: Vec::new(),
                dup_target: None,
                has_extension_constraint: false,
                pins_token_2022: false,
                metadata_keys: Vec::new(),
                master_edition_keys: Vec::new(),
            };
            for attr in &f.attrs {
                if attr.path().is_ident("signer") {
                    info.is_signer = true;
                    info.constraints.push("signer".into());
                } else if attr.path().is_ident("account") {
                    scrape_account_attr(attr, &mut info);
                    value_idents(attr, &mut info.refs);
                }
            }
            fields.push(info);
        }
    }

    ContextInfo {
        name,
        fields,
        source_file: source_file.to_path_buf(),
        has_validate_hook,
        has_invariant_attr,
        permissionless,
        has_composite,
    }
}

fn scrape_account_attr(attr: &Attribute, info: &mut FieldInfo) {
    let _ = attr.parse_nested_meta(|meta| {
        let ident = meta.path.get_ident().map(|i| i.to_string());
        // Handle two-segment paths (token::mint, extensions::non_transferable, ...).
        if meta.path.segments.len() == 2 {
            let ns = meta.path.segments[0].ident.to_string();
            let key = meta.path.segments[1].ident.to_string();
            let joined = format!("{ns}::{key}");
            info.constraints.push(joined.clone());
            if ns == "metadata" {
                info.metadata_keys.push(key.clone());
                info.is_mut = true;
            }
            if ns == "master_edition" {
                info.master_edition_keys.push(key.clone());
                info.is_mut = true;
            }
            if ns == "token" && key == "token_program" {
                let _ = meta.value().and_then(|v| v.parse::<syn::Expr>()).map(|e| {
                    let s = quote_to_string(&e);
                    if s.contains("TOKEN_2022_PROGRAM_ID") {
                        info.pins_token_2022 = true;
                    }
                });
            }
            if ns == "mint" && key == "token_program" {
                let _ = meta.value().and_then(|v| v.parse::<syn::Expr>()).map(|e| {
                    let s = quote_to_string(&e);
                    if s.contains("TOKEN_2022_PROGRAM_ID") {
                        info.pins_token_2022 = true;
                    }
                });
            }
            if ns == "extensions" {
                info.has_extension_constraint = true;
            }
            // Eat remaining tokens so nested parser does not error.
            let _ = meta.value().and_then(|v| v.parse::<syn::Expr>());
            return Ok(());
        }
        // Three-segment extension paths: extensions::transfer_hook::authority.
        if meta.path.segments.len() == 3 && meta.path.segments[0].ident == "extensions" {
            info.has_extension_constraint = true;
            let joined = format!(
                "extensions::{}::{}",
                meta.path.segments[1].ident, meta.path.segments[2].ident
            );
            info.constraints.push(joined);
            let _ = meta.value().and_then(|v| v.parse::<syn::Expr>());
            return Ok(());
        }
        let Some(name) = ident else {
            return Ok(());
        };
        // `mut(a, b)`, `read(a)` and `tail(a)` name layout segments in a
        // parenthesized list. Left unread, the list stops the scrape and
        // every later entry of the attribute is lost.
        let skip_list = |meta: &syn::meta::ParseNestedMeta| {
            if meta.input.peek(syn::token::Paren) {
                let content;
                syn::parenthesized!(content in meta.input);
                let _ = content.parse::<proc_macro2::TokenStream>();
            }
            Ok::<(), syn::Error>(())
        };
        match name.as_str() {
            "mut" => {
                info.is_mut = true;
                info.constraints.push("mut".into());
                skip_list(&meta)?;
            }
            "tail" => {
                info.is_mut = true;
                info.constraints.push("tail".into());
                skip_list(&meta)?;
            }
            "signer" => {
                info.is_signer = true;
                info.constraints.push("signer".into());
            }
            "init" | "init_if_needed" => {
                info.is_init = true;
                info.is_mut = true;
                info.constraints.push(name);
            }
            "space" => {
                info.constraints.push("space".into());
                let _ = meta.value().and_then(|v| v.parse::<syn::Expr>());
            }
            "payer" => {
                info.has_payer = true;
                info.constraints.push("payer".into());
                let _ = meta.value().and_then(|v| v.parse::<syn::Ident>());
            }
            "seeds" => {
                info.has_seeds = true;
                info.constraints.push("seeds".into());
                // Consume the =[...] value.
                let content;
                if let Ok(eq) = meta.value() {
                    let _ = syn::bracketed!(content in eq);
                    let _ = content
                        .parse_terminated(<syn::Expr as syn::parse::Parse>::parse, syn::Token![,]);
                }
            }
            "seeds_fn" => {
                info.has_seeds = true;
                info.constraints.push("seeds_fn".into());
                let _ = meta.value().and_then(|v| v.parse::<syn::Expr>());
            }
            "bump" => {
                info.has_bump = true;
                info.constraints.push("bump".into());
                if meta.input.peek(syn::Token![=]) {
                    let _ = meta.value().and_then(|v| v.parse::<syn::Expr>());
                }
            }
            "has_one" => {
                if let Ok(ident) = meta.value().and_then(|v| v.parse::<syn::Ident>()) {
                    info.has_one_targets.push(ident.to_string());
                    info.constraints.push(format!("has_one={}", ident));
                }
            }
            "dup" => {
                if let Ok(ident) = meta.value().and_then(|v| v.parse::<syn::Ident>()) {
                    info.dup_target = Some(ident.to_string());
                    info.constraints.push(format!("dup={}", ident));
                }
            }
            "owner" | "address" | "close" | "realloc" | "zero" | "sweep" => {
                // Closing and resizing both write the account.
                if matches!(name.as_str(), "close" | "realloc") {
                    info.is_mut = true;
                }
                info.constraints.push(name);
                if meta.input.peek(syn::Token![=]) {
                    let _ = meta.value().and_then(|v| v.parse::<syn::Expr>());
                }
            }
            "constraint" => {
                info.constraints.push("constraint".into());
                let _ = meta.value().and_then(|v| v.parse::<syn::Expr>());
            }
            other => {
                info.constraints.push(other.to_string());
                skip_list(&meta)?;
                if meta.input.peek(syn::Token![=]) {
                    let _ = meta.value().and_then(|v| v.parse::<syn::Expr>());
                }
            }
        }
        Ok(())
    });
}

fn quote_to_string(expr: &syn::Expr) -> String {
    use quote::ToTokens;
    let mut s = String::new();
    expr.to_tokens(&mut proc_macro2::TokenStream::new());
    let ts = expr.to_token_stream();
    s.push_str(&ts.to_string());
    s
}

fn type_to_string(ty: &Type) -> String {
    use quote::ToTokens;
    ty.to_token_stream().to_string()
}

fn run_diagnostics(ctx: &ContextInfo, out: &mut Vec<Diagnostic>) {
    let sibling_names: std::collections::BTreeSet<String> =
        ctx.fields.iter().map(|f| f.name.clone()).collect();
    for f in &ctx.fields {
        // init without payer. `space` is optional: a layout of one fixed
        // size supplies it, and the compiler refuses the others.
        if f.is_init && !f.has_payer {
            out.push(Diagnostic {
                level: Level::Error,
                context: ctx.name.clone(),
                field: Some(f.name.clone()),
                message: "`init` requires `payer = <field>`".into(),
                source_file: ctx.source_file.clone(),
            });
        }
        // seeds without bump.
        if f.has_seeds && !f.has_bump {
            out.push(Diagnostic {
                level: Level::Error,
                context: ctx.name.clone(),
                field: Some(f.name.clone()),
                message: "`seeds` or `seeds_fn` requires `bump` (inferred or stored)".into(),
                source_file: ctx.source_file.clone(),
            });
        }
        // has_one references.
        for target in &f.has_one_targets {
            if !sibling_names.contains(target) {
                out.push(Diagnostic {
                    level: Level::Error,
                    context: ctx.name.clone(),
                    field: Some(f.name.clone()),
                    message: format!("`has_one = {target}` does not match any sibling field"),
                    source_file: ctx.source_file.clone(),
                });
            }
        }
        // dup references.
        if let Some(target) = &f.dup_target {
            if !sibling_names.contains(target) {
                out.push(Diagnostic {
                    level: Level::Error,
                    context: ctx.name.clone(),
                    field: Some(f.name.clone()),
                    message: format!("`dup = {target}` does not match any sibling field"),
                    source_file: ctx.source_file.clone(),
                });
            }
        }
        // Token-2022 extension without token_program pin.
        if f.has_extension_constraint && !f.pins_token_2022 {
            out.push(Diagnostic {
                level: Level::Warn,
                context: ctx.name.clone(),
                field: Some(f.name.clone()),
                message: "`extensions::*` constraints should be paired with `token::token_program = TOKEN_2022_PROGRAM_ID` so a legacy SPL account does not short-circuit the TLV scan".into(),
                source_file: ctx.source_file.clone(),
            });
        }
        // Metaplex metadata keywords must be complete before the
        // generated context helper can build a CreateMetadataAccountV3
        // call. Keep this in the lint pass so users see a direct
        // project-level diagnostic instead of only a proc-macro error.
        let metadata_data_any = has_any(
            &f.metadata_keys,
            &[
                "name",
                "symbol",
                "uri",
                "seller_fee_basis_points",
                "is_mutable",
            ],
        );
        let metadata_data_complete = has_all(
            &f.metadata_keys,
            &["name", "symbol", "uri", "seller_fee_basis_points"],
        );
        let metadata_cpi_any = has_any(
            &f.metadata_keys,
            &[
                "mint",
                "mint_authority",
                "payer",
                "update_authority",
                "system_program",
                "rent",
            ],
        );
        if metadata_data_any && !metadata_data_complete {
            out.push(Diagnostic {
                level: Level::Error,
                context: ctx.name.clone(),
                field: Some(f.name.clone()),
                message: "metadata fields require `metadata::{name,symbol,uri,seller_fee_basis_points}` together".into(),
                source_file: ctx.source_file.clone(),
            });
        }
        if metadata_cpi_any
            && (!metadata_data_complete
                || !has_all(
                    &f.metadata_keys,
                    &[
                        "mint",
                        "mint_authority",
                        "payer",
                        "update_authority",
                        "system_program",
                    ],
                ))
        {
            out.push(Diagnostic {
                level: Level::Error,
                context: ctx.name.clone(),
                field: Some(f.name.clone()),
                message: "metadata CPI helper requires metadata::{mint,mint_authority,payer,update_authority,system_program,name,symbol,uri,seller_fee_basis_points}; `metadata::rent` is optional".into(),
                source_file: ctx.source_file.clone(),
            });
        }

        let master_edition_any = !f.master_edition_keys.is_empty();
        if (metadata_data_any || metadata_cpi_any) && master_edition_any {
            out.push(Diagnostic {
                level: Level::Error,
                context: ctx.name.clone(),
                field: Some(f.name.clone()),
                message: "declare `metadata::*` and `master_edition::*` on separate account fields"
                    .into(),
                source_file: ctx.source_file.clone(),
            });
        }
        if master_edition_any
            && !has_all(
                &f.master_edition_keys,
                &[
                    "max_supply",
                    "mint",
                    "metadata",
                    "update_authority",
                    "mint_authority",
                    "payer",
                    "token_program",
                    "system_program",
                ],
            )
        {
            out.push(Diagnostic {
                level: Level::Error,
                context: ctx.name.clone(),
                field: Some(f.name.clone()),
                message: "master_edition helper requires master_edition::{max_supply,mint,metadata,update_authority,mint_authority,payer,token_program,system_program}; `master_edition::rent` is optional".into(),
                source_file: ctx.source_file.clone(),
            });
        }
        // Writable without context-level invariant or validate hook. A
        // note, not a warning: it describes what a receipt will say, not a
        // fault, and it applies to most writable fields.
        if f.is_mut && !ctx.has_invariant_attr && !ctx.has_validate_hook {
            out.push(Diagnostic {
                level: Level::Info,
                context: ctx.name.clone(),
                field: Some(f.name.clone()),
                message: "writable field declared with no `#[validate]` hook and no `#[invariant]` on the containing context; receipt-chain attribution will be empty on failure".into(),
                source_file: ctx.source_file.clone(),
            });
        }
    }
    signer_diagnostics(ctx, out);
}

/// The two signer checks: an instruction nobody signs, and a signature that
/// is required and then compared with nothing.
///
/// Both read declarations only. A handler that makes the comparison in its
/// own code is invisible here, which is what the `/// CHECK:` line is for:
/// it turns an unstated assumption into a sentence a reviewer can read.
fn signer_diagnostics(ctx: &ContextInfo, out: &mut Vec<Diagnostic>) {
    // An embedded context may hold the signer this one lacks.
    if ctx.has_composite {
        return;
    }
    let writable: Vec<&str> = ctx
        .fields
        .iter()
        .filter(|f| f.is_mut && !f.is_signer)
        .map(|f| f.name.as_str())
        .collect();
    if writable.is_empty() {
        return;
    }

    let guaranteed_signers: Vec<&FieldInfo> = ctx
        .fields
        .iter()
        .filter(|f| f.is_signer && !f.is_optional)
        .collect();
    if guaranteed_signers.is_empty() {
        if !ctx.permissionless {
            out.push(Diagnostic {
                level: Level::Warn,
                context: ctx.name.clone(),
                field: None,
                message: format!(
                    "no account signs this instruction and it can write {}, so anyone can run it. If that is the design, say why in a `/// PERMISSIONLESS: ...` line on the context",
                    name_list(&writable)
                ),
                source_file: ctx.source_file.clone(),
            });
        }
        return;
    }

    // A `#[validate]` hook is the author's own comparison code.
    if ctx.has_validate_hook {
        return;
    }
    for signer in guaranteed_signers {
        // A writable signer is taken to be paying for something, and its
        // signature is what lets its own lamports move.
        if signer.is_mut || signer.acknowledged {
            continue;
        }
        // An address pin or a `constraint` on the signer itself compares it.
        let pinned = signer.constraints.iter().any(|c| c != "signer");
        let named = ctx
            .fields
            .iter()
            .any(|other| other.name != signer.name && other.refs.iter().any(|r| r == &signer.name));
        if pinned || named {
            continue;
        }
        out.push(Diagnostic {
            level: Level::Warn,
            context: ctx.name.clone(),
            field: Some(signer.name.clone()),
            message: format!(
                "this signature is required but compared with nothing, so any keypair passes while the instruction can write {}. Tie it to the account it authorizes with `has_one`, a seed, a token authority or a `constraint`, or record why the handler does that itself in a `/// CHECK: ...` line",
                name_list(&writable)
            ),
            source_file: ctx.source_file.clone(),
        });
    }
}

/// `a`, `a and b`, `a, b and c`, each in backticks.
fn name_list(names: &[&str]) -> String {
    let quoted: Vec<String> = names.iter().map(|name| format!("`{name}`")).collect();
    match quoted.as_slice() {
        [] => String::new(),
        [only] => only.clone(),
        [init @ .., last] => format!("{} and {}", init.join(", "), last),
    }
}

fn has_all(keys: &[String], required: &[&str]) -> bool {
    required
        .iter()
        .all(|needle| keys.iter().any(|key| key == needle))
}

fn has_any(keys: &[String], needles: &[&str]) -> bool {
    needles
        .iter()
        .any(|needle| keys.iter().any(|key| key == needle))
}

// ---- renderers -------------------------------------------------------------

fn render_ascii(r: &Report) {
    println!("Hopper account-relationship graph");
    println!("=================================");
    println!(
        "[crate] entrypoint={} no_allocator={} panic_handler={}",
        r.has_program_entrypoint, r.has_no_allocator, r.has_panic_handler
    );
    if r.contexts.is_empty() {
        println!("(no #[hopper::context] / #[accounts] structs found)");
        return;
    }
    for ctx in &r.contexts {
        println!();
        println!("[context] {}", ctx.name);
        if ctx.has_validate_hook {
            println!("  [validate hook present]");
        }
        for f in &ctx.fields {
            let role = if f.is_signer {
                "signer"
            } else if f.is_mut {
                "mut"
            } else {
                "ro"
            };
            let c = if f.constraints.is_empty() {
                String::new()
            } else {
                format!(" ({})", f.constraints.join(" "))
            };
            println!("  |- {} [{}] {}{}", f.name, role, f.type_name, c);
        }
    }
    println!();
    println!("[states] {}", r.states.join(", "));
}

fn render_mermaid(r: &Report) {
    println!("```mermaid");
    println!("graph TD");
    for ctx in &r.contexts {
        let ctx_id = node_id("ctx", &ctx.name);
        println!("  {ctx_id}[\"{}\"]:::ctx", ctx.name);
        for f in &ctx.fields {
            let field_id = node_id(&format!("f{}", ctx.name), &f.name);
            let role = if f.is_signer {
                "signer"
            } else if f.is_mut {
                "mut"
            } else {
                "ro"
            };
            println!(
                "  {field_id}([\"{}<br/>{}<br/>{}\"])",
                f.name, f.type_name, role
            );
            let label = f.constraints.join(" ");
            println!("  {ctx_id} -->|\"{}\"| {field_id}", label);
            // Edge to the state type if we recognize it.
            if r.states
                .iter()
                .any(|s| s == strip_generic(&f.type_name).as_str())
            {
                let state_id = node_id("st", &strip_generic(&f.type_name));
                println!(
                    "  {state_id}[/\"{}\"/]:::state",
                    strip_generic(&f.type_name)
                );
                println!("  {field_id} -.-> {state_id}");
            }
        }
    }
    println!("  classDef ctx fill:#CECBF6,stroke:#3C3489;");
    println!("  classDef state fill:#9FE1CB,stroke:#085041;");
    println!("```");
}

fn render_dot(r: &Report) {
    println!("digraph hopper_accounts {{");
    println!("  rankdir=LR;");
    println!("  node [fontname=\"Inter\"];");
    for ctx in &r.contexts {
        let ctx_id = node_id("ctx", &ctx.name);
        println!(
            "  {ctx_id} [label=\"{}\" shape=box style=\"filled,rounded\" fillcolor=\"#CECBF6\"];",
            ctx.name
        );
        for f in &ctx.fields {
            let field_id = node_id(&format!("f{}", ctx.name), &f.name);
            let role = if f.is_signer {
                "signer"
            } else if f.is_mut {
                "mut"
            } else {
                "ro"
            };
            println!(
                "  {field_id} [label=\"{}\\n{}\\n{}\" shape=ellipse fillcolor=\"#FAEEDA\" style=filled];",
                f.name, f.type_name, role
            );
            let label = f.constraints.join(" ");
            println!("  {ctx_id} -> {field_id} [label=\"{label}\"];");
            if r.states
                .iter()
                .any(|s| s == strip_generic(&f.type_name).as_str())
            {
                let state_id = node_id("st", &strip_generic(&f.type_name));
                println!(
                    "  {state_id} [label=\"{}\" shape=folder fillcolor=\"#9FE1CB\" style=filled];",
                    strip_generic(&f.type_name)
                );
                println!("  {field_id} -> {state_id} [style=dashed];");
            }
        }
    }
    println!("}}");
}

fn render_json(r: &Report) {
    let mut contexts_json: Vec<serde_json::Value> = Vec::with_capacity(r.contexts.len());
    for ctx in &r.contexts {
        let mut fields_json: Vec<serde_json::Value> = Vec::with_capacity(ctx.fields.len());
        for f in &ctx.fields {
            fields_json.push(serde_json::json!({
                "name": f.name,
                "type": f.type_name,
                "is_mut": f.is_mut,
                "is_signer": f.is_signer,
                "is_init": f.is_init,
                "has_seeds": f.has_seeds,
                "has_bump": f.has_bump,
                "has_one": f.has_one_targets,
                "dup": f.dup_target,
                "has_extension_constraint": f.has_extension_constraint,
                "pins_token_2022": f.pins_token_2022,
                "metadata_keys": f.metadata_keys,
                "master_edition_keys": f.master_edition_keys,
                "constraints": f.constraints,
            }));
        }
        contexts_json.push(serde_json::json!({
            "name": ctx.name,
            "source_file": ctx.source_file,
            "has_validate_hook": ctx.has_validate_hook,
            "has_invariant_attr": ctx.has_invariant_attr,
            "fields": fields_json,
        }));
    }
    let diagnostics_json: Vec<serde_json::Value> = r
        .diagnostics
        .iter()
        .map(|d| {
            serde_json::json!({
                "level": match d.level {
                    Level::Error => "error",
                    Level::Warn => "warn",
                    Level::Info => "info",
                },
                "context": d.context,
                "field": d.field,
                "message": d.message,
                "source_file": d.source_file,
            })
        })
        .collect();
    let out = serde_json::json!({
        "crate": {
            "has_program_entrypoint": r.has_program_entrypoint,
            "has_no_allocator": r.has_no_allocator,
            "has_panic_handler": r.has_panic_handler,
        },
        "contexts": contexts_json,
        "states": r.states,
        "diagnostics": diagnostics_json,
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&out).unwrap_or_else(|_| "{}".into())
    );
}

fn node_id(prefix: &str, name: &str) -> String {
    let mut out = String::with_capacity(prefix.len() + 1 + name.len());
    out.push_str(prefix);
    out.push('_');
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c);
        } else {
            out.push('_');
        }
    }
    out
}

fn strip_generic(ty: &str) -> String {
    ty.split_whitespace()
        .collect::<String>()
        .split('<')
        .next()
        .unwrap_or(ty)
        .to_string()
}

// Prevent BTreeMap from being dropped as an unused import on stripped
// feature builds. The type is used transitively in render_json; keep
// it referenced explicitly for clarity.
#[allow(dead_code)]
fn _map_anchor(_m: BTreeMap<String, String>) {}

#[cfg(test)]
mod tests {
    use super::*;

    /// Scratch project with one src/lib.rs of the given content.
    fn escape_fixture(label: &str, source: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hopper-lint-escapes-{label}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).expect("fixture dir");
        fs::write(dir.join("src").join("lib.rs"), source).expect("fixture source");
        dir
    }

    #[test]
    fn escape_scan_flags_every_bypass_and_skips_comments() {
        let source = r#"
// .borrow_unchecked_mut( in a comment must NOT be flagged
/// nor in docs: .raw_mut(
fn systems_mode(view: &AccountView) {
    let bytes = unsafe { view.borrow_unchecked() };
    let all = unsafe { view.borrow_unchecked_mut() };
    let s = unsafe { view.segment_ref_unchecked::<u64>(8) };
    let m = unsafe { view.segment_mut_unchecked::<u64>(8) };
    let r = unsafe { view.raw_ref::<State>() };
    let w = unsafe { view.raw_mut::<State>() };
    let l = unsafe { view.load_prevalidated::<State>() };
    let m = unsafe { view.load_mut_prevalidated::<State>() };
    let h = unsafe { StateMut::<State>::hold_validated(view) };
    unsafe { view.resize_unchecked(64) };
    unsafe { view.close_unchecked() };
    unsafe { view.close_to_unchecked(&dest) };
    let p = view.data_ptr_unchecked();
    unsafe { view.assign(&other_program) };
}
"#;
        let dir = escape_fixture("all", source);
        let warns = scan_policy_escapes(&dir, false);
        assert_eq!(
            warns.len(),
            ESCAPE_PATTERNS.len(),
            "one finding per bypass, comments excluded (got {})",
            warns.len()
        );
        assert!(warns.iter().all(|d| d.level == Level::Warn));

        // --deny-escapes promotes the same findings to errors.
        let errors = scan_policy_escapes(&dir, true);
        assert_eq!(errors.len(), ESCAPE_PATTERNS.len());
        assert!(errors.iter().all(|d| d.level == Level::Error));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn escape_scan_stays_silent_on_mediated_code() {
        let source = r#"
fn governed(ctx: &mut Context) -> ProgramResult {
    let mut fee = ctx.segment_mut::<[u8; 2]>(0, 16)?;
    let state = ctx.load_mut::<State>(1)?;
    let data = view.try_borrow_mut()?;
    let owner = view.owner(); // the safe getter is not an escape
    Ok(())
}
"#;
        let dir = escape_fixture("clean", source);
        assert!(
            scan_policy_escapes(&dir, true).is_empty(),
            "mediated accessors must never be flagged"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    fn empty_field(name: &str) -> FieldInfo {
        FieldInfo {
            name: name.into(),
            type_name: "AccountView".into(),
            constraints: Vec::new(),
            is_mut: false,
            is_signer: false,
            is_optional: false,
            acknowledged: false,
            refs: Vec::new(),
            is_init: false,
            has_payer: false,
            has_seeds: false,
            has_bump: false,
            has_one_targets: Vec::new(),
            dup_target: None,
            has_extension_constraint: false,
            pins_token_2022: false,
            metadata_keys: Vec::new(),
            master_edition_keys: Vec::new(),
        }
    }

    fn context_with(field: FieldInfo) -> ContextInfo {
        ContextInfo {
            name: "MintNft".into(),
            fields: vec![field],
            source_file: PathBuf::from("src/lib.rs"),
            has_validate_hook: true,
            has_invariant_attr: false,
            permissionless: false,
            has_composite: false,
        }
    }

    /// Parse one context struct and return the signer findings for it.
    fn signer_findings(source: &str) -> Vec<String> {
        let item: ItemStruct = syn::parse_str(source).unwrap();
        assert!(matches!(classify(&item), Classify::Context), "{source}");
        let ctx = extract_context(&item, Path::new("src/lib.rs"));
        let mut diagnostics = Vec::new();
        signer_diagnostics(&ctx, &mut diagnostics);
        diagnostics.iter().map(|d| d.format()).collect()
    }

    #[test]
    fn derive_accounts_contexts_are_linted_inside_modules_too() {
        let file: File = syn::parse_str(
            r#"
            #[derive(Clone, Copy)]
            #[repr(C)]
            #[account(discriminator = 1)]
            pub struct Vault { pub authority: Address }

            mod instructions {
                #[derive(Accounts)]
                pub struct Withdraw<'info> {
                    pub authority: Signer<'info>,
                    #[account(mut, has_one = authority)]
                    pub vault: Account<'info, Vault>,
                }
            }
            "#,
        )
        .unwrap();
        let mut contexts = Vec::new();
        let mut states = Vec::new();
        collect_items(
            &file.items,
            Path::new("src/lib.rs"),
            &mut contexts,
            &mut states,
        );
        assert_eq!(states, ["Vault"]);
        assert_eq!(contexts.len(), 1);
        let withdraw = &contexts[0];
        assert_eq!(withdraw.name, "Withdraw");
        assert!(withdraw.fields[0].is_signer, "a `Signer` field signs");
        assert!(withdraw.fields[1].is_mut);
        assert_eq!(withdraw.fields[1].refs, ["authority"]);
    }

    #[test]
    fn a_state_mut_field_is_mutable_without_the_attribute() {
        let file: File = syn::parse_str(
            r#"
            #[derive(Accounts)]
            pub struct Increment<'info> {
                pub authority: Signer<'info>,
                pub limits: State<'info, Limits>,
                #[account(has_one = authority)]
                pub counter: StateMut<'info, Counter>,
                pub spare: Option<StateMut<'info, Counter>>,
            }
            "#,
        )
        .unwrap();
        let mut contexts = Vec::new();
        let mut states = Vec::new();
        collect_items(
            &file.items,
            Path::new("src/lib.rs"),
            &mut contexts,
            &mut states,
        );
        let fields = &contexts[0].fields;
        assert!(!fields[1].is_mut, "`State` is held for reading");
        assert!(fields[2].is_mut, "`StateMut` implies `mut`");
        assert!(fields[3].is_mut, "and does so inside `Option`");
        assert!(fields[3].is_optional);
    }

    #[test]
    fn an_instruction_nobody_signs_is_reported_until_it_says_so() {
        let open = signer_findings(
            r#"
            #[derive(Accounts)]
            pub struct Settle<'info> {
                #[account(mut)]
                pub market: Account<'info, Market>,
                #[account(mut)]
                pub fees: Account<'info, Fees>,
            }
            "#,
        );
        assert_eq!(open.len(), 1, "{open:?}");
        assert!(open[0].contains("no account signs this instruction"));
        assert!(open[0].contains("`market` and `fees`"), "{open:?}");

        let declared = signer_findings(
            r#"
            /// PERMISSIONLESS: anyone may settle an expired market.
            #[derive(Accounts)]
            pub struct Settle<'info> {
                #[account(mut)]
                pub market: Account<'info, Market>,
            }
            "#,
        );
        assert!(declared.is_empty(), "{declared:?}");

        // Reading accounts needs no signer.
        let read_only = signer_findings(
            r#"
            #[derive(Accounts)]
            pub struct Quote<'info> {
                pub market: Account<'info, Market>,
            }
            "#,
        );
        assert!(read_only.is_empty(), "{read_only:?}");

        // An optional signer may be absent, so it does not count.
        let optional = signer_findings(
            r#"
            #[derive(Accounts)]
            pub struct Settle<'info> {
                pub keeper: Option<Signer<'info>>,
                #[account(mut)]
                pub market: Account<'info, Market>,
            }
            "#,
        );
        assert_eq!(optional.len(), 1, "{optional:?}");
    }

    #[test]
    fn a_signature_compared_with_nothing_is_reported() {
        let unbound = signer_findings(
            r#"
            #[derive(Accounts)]
            pub struct Withdraw<'info> {
                pub authority: Signer<'info>,
                #[account(mut)]
                pub vault: Account<'info, Vault>,
            }
            "#,
        );
        assert_eq!(unbound.len(), 1, "{unbound:?}");
        assert!(unbound[0].contains("Withdraw.authority"));
        assert!(unbound[0].contains("compared with nothing"));

        for bound in [
            // The stored authority is compared with the signer.
            "#[account(mut, has_one = authority)] pub vault: Account<'info, Vault>,",
            // The signer is a seed of the account's address.
            "#[account(mut, seeds = [b\"vault\", authority.address().as_array()], bump = stored)] pub vault: Account<'info, Vault>,",
            // The signer owns the token account.
            "#[account(mut, token::authority = authority)] pub vault: AccountView<'info>,",
            // A written comparison.
            "#[account(mut, constraint = vault.owner == *authority.address())] pub vault: Account<'info, Vault>,",
            // Segment lists do not hide the entries after them.
            "#[account(mut(balance), has_one = authority)] pub vault: Account<'info, Vault>,",
        ] {
            let source = format!(
                "#[derive(Accounts)] pub struct Withdraw<'info> {{ pub authority: Signer<'info>, {bound} }}"
            );
            let findings = signer_findings(&source);
            assert!(findings.is_empty(), "{bound}: {findings:?}");
        }
    }

    #[test]
    fn signer_findings_respect_what_the_author_declared() {
        // A recorded reason.
        let acknowledged = signer_findings(
            r#"
            #[derive(Accounts)]
            pub struct Deposit<'info> {
                /// CHECK: the token program checks this owner in the transfer.
                pub owner: Signer<'info>,
                #[account(mut)]
                pub pool: Account<'info, Pool>,
            }
            "#,
        );
        assert!(acknowledged.is_empty(), "{acknowledged:?}");

        // A writable signer is paying for something.
        let payer = signer_findings(
            r#"
            #[derive(Accounts)]
            pub struct Deposit<'info> {
                #[account(mut)]
                pub depositor: Signer<'info>,
                #[account(mut)]
                pub pool: Account<'info, Pool>,
            }
            "#,
        );
        assert!(payer.is_empty(), "{payer:?}");

        // A pinned signer is compared with a constant.
        let pinned = signer_findings(
            r#"
            #[derive(Accounts)]
            pub struct Pause<'info> {
                #[account(address = ADMIN)]
                pub admin: Signer<'info>,
                #[account(mut)]
                pub config: Account<'info, Config>,
            }
            "#,
        );
        assert!(pinned.is_empty(), "{pinned:?}");

        // The signer may live in the embedded context.
        let composite = signer_findings(
            r#"
            #[derive(Accounts)]
            pub struct Outer<'info> {
                #[composite]
                pub inner: Inner<'info>,
                #[account(mut)]
                pub vault: Account<'info, Vault>,
            }
            "#,
        );
        assert!(composite.is_empty(), "{composite:?}");

        // `#[account(signer)]` on a raw view is a signer as well.
        let raw_signer = signer_findings(
            r#"
            #[hopper::context]
            pub struct Withdraw<'info> {
                #[account(signer)]
                pub authority: AccountView<'info>,
                #[account(mut)]
                pub vault: AccountView<'info>,
            }
            "#,
        );
        assert_eq!(raw_signer.len(), 1, "{raw_signer:?}");
    }

    #[test]
    fn detects_program_entrypoints_and_allocator_markers() {
        assert!(looks_like_program_entrypoint(
            "hopper_entrypoint!(process);"
        ));
        assert!(looks_like_program_entrypoint(
            "#[hopper::program]\nmod app {}"
        ));
        assert!(!looks_like_program_entrypoint("pub fn helper() {}"));
    }

    #[test]
    fn metadata_scrape_tracks_keys_and_marks_writable() {
        let item: ItemStruct = syn::parse_str(
            r#"
            pub struct MintNft {
                #[account(metadata::mint = mint, metadata::name = name)]
                pub metadata: AccountView,
            }
            "#,
        )
        .unwrap();
        let ctx = extract_context(&item, Path::new("src/lib.rs"));
        let field = &ctx.fields[0];
        assert!(field.is_mut);
        assert!(field.metadata_keys.iter().any(|k| k == "mint"));
        assert!(field.metadata_keys.iter().any(|k| k == "name"));
    }

    #[test]
    fn partial_metadata_constraints_are_errors() {
        let mut field = empty_field("metadata");
        field.metadata_keys = vec!["name".into(), "symbol".into()];
        let ctx = context_with(field);
        let mut diagnostics = Vec::new();
        run_diagnostics(&ctx, &mut diagnostics);
        assert!(diagnostics
            .iter()
            .any(|d| { d.level == Level::Error && d.message.contains("metadata fields require") }));
    }

    #[test]
    fn complete_master_edition_constraints_are_valid() {
        let mut field = empty_field("master_edition");
        field.master_edition_keys = [
            "max_supply",
            "mint",
            "metadata",
            "update_authority",
            "mint_authority",
            "payer",
            "token_program",
            "system_program",
        ]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
        let ctx = context_with(field);
        let mut diagnostics = Vec::new();
        run_diagnostics(&ctx, &mut diagnostics);
        assert!(!diagnostics.iter().any(|d| d.level == Level::Error));
    }
}
