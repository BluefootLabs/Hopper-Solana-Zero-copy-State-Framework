//! pinocchio-token's instruction builders, as Hopper's. pinocchio-token
//! 0.5 writes an instruction as a struct literal and 0.8 with `new` or
//! `with_multisig_signers`. Hopper's builders are struct literals, and a
//! multisig authority's signers go to the call that sends the
//! instruction.

use super::{segments, Kind, Port};
use proc_macro2::TokenStream;
use quote::ToTokens;
use std::collections::BTreeSet;
use syn::punctuated::Punctuated;
use syn::{parse_quote, Expr, GenericArgument, Member, PathArguments};

/// Each instruction, with the parameters pinocchio-token 0.8's `new` takes
/// in order. `with_multisig_signers` takes the same, then the signers.
const BUILDERS: &[(&str, &[&str])] = &[
    ("AmountToUiAmount", &["mint", "amount"]),
    ("Approve", &["source", "delegate", "authority", "amount"]),
    (
        "ApproveChecked",
        &[
            "source",
            "mint",
            "delegate",
            "authority",
            "amount",
            "decimals",
        ],
    ),
    ("Burn", &["account", "mint", "authority", "amount"]),
    (
        "BurnChecked",
        &["account", "mint", "authority", "amount", "decimals"],
    ),
    ("CloseAccount", &["account", "destination", "authority"]),
    ("FreezeAccount", &["account", "mint", "freeze_authority"]),
    ("GetAccountDataSize", &["mint"]),
    (
        "InitializeAccount",
        &["account", "mint", "owner", "rent_sysvar"],
    ),
    (
        "InitializeAccount2",
        &["account", "mint", "rent_sysvar", "owner"],
    ),
    ("InitializeAccount3", &["account", "mint", "owner"]),
    ("InitializeImmutableOwner", &["account"]),
    (
        "InitializeMint",
        &[
            "mint",
            "rent_sysvar",
            "decimals",
            "mint_authority",
            "freeze_authority",
        ],
    ),
    (
        "InitializeMint2",
        &["mint", "decimals", "mint_authority", "freeze_authority"],
    ),
    (
        "InitializeMultisig",
        &["multisig", "rent_sysvar", "multisig_signers", "m"],
    ),
    (
        "InitializeMultisig2",
        &["multisig", "multisig_signers", "m"],
    ),
    ("MintTo", &["mint", "account", "mint_authority", "amount"]),
    (
        "MintToChecked",
        &["mint", "account", "mint_authority", "amount", "decimals"],
    ),
    ("Revoke", &["source", "authority"]),
    (
        "SetAuthority",
        &["account", "authority", "authority_type", "new_authority"],
    ),
    ("SyncNative", &["native_token", "rent_sysvar"]),
    ("ThawAccount", &["account", "mint", "freeze_authority"]),
    ("Transfer", &["from", "to", "authority", "amount"]),
    (
        "TransferChecked",
        &["from", "mint", "to", "authority", "amount", "decimals"],
    ),
    ("UiAmountToAmount", &["mint", "amount"]),
    (
        "UnwrapLamports",
        &["source", "destination", "authority", "amount"],
    ),
    (
        "WithdrawExcessLamports",
        &["source", "destination", "authority"],
    ),
];

/// The one builder Hopper sends with `invoke()` alone: it names its token
/// program in a field and lists no signer. Every other builder also has
/// `invoke_on(program, multisig_signers, seeds)`.
const MINT2: &str = "InitializeMint2";

/// The builders that take PDA seeds with `invoke_signed`. The others take
/// them through `invoke_on`.
const SIGNED: &[&str] = &[
    "Approve",
    "ApproveChecked",
    "Burn",
    "BurnChecked",
    "CloseAccount",
    "FreezeAccount",
    "MintTo",
    "MintToChecked",
    "Revoke",
    "SetAuthority",
    "ThawAccount",
    "Transfer",
    "TransferChecked",
    "UnwrapLamports",
    "WithdrawExcessLamports",
];

/// The unchecked instructions, which Hopper keeps behind a feature.
pub(super) const LEGACY: &[&str] = &["Transfer", "MintTo", "Burn", "Approve"];

/// The calls that send a pinocchio-token instruction.
const SENDS: &[&str] = &[
    "invoke",
    "invoke_signed",
    "invoke_with_program",
    "invoke_signed_with_program",
    "invoke_with_unverified_program",
    "invoke_signed_with_unverified_program",
];

/// The instruction a canonical path names, if it is one of pinocchio-token's.
fn instruction(full: &[String]) -> Option<&'static str> {
    if full.len() != 3 || full[0] != "pinocchio_token" || full[1] != "instructions" {
        return None;
    }
    BUILDERS
        .iter()
        .map(|(name, _)| *name)
        .find(|name| *name == full[2])
}

/// The builder a canonical path names, with how many segments follow it:
/// none for the type `TransferChecked`, one for `TransferChecked::new`.
pub(super) fn builder_type(full: &[String]) -> Option<(&'static str, usize)> {
    if full.len() < 3 {
        return None;
    }
    instruction(&full[..3]).map(|name| (name, full.len() - 3))
}

/// The generic arguments a builder's type keeps in Hopper: its lifetimes,
/// as many as Hopper's builder takes, where the original named each one.
/// pinocchio-token 0.8's builders also take a lifetime for the signers and
/// the signers' type, and Hopper's take references to views.
pub(super) fn builder_arguments(name: &str, arguments: &PathArguments) -> PathArguments {
    let PathArguments::AngleBracketed(angle) = arguments else {
        return PathArguments::None;
    };
    // Hopper's `InitializeMint2` names the mint's lifetime and the
    // authorities', as pinocchio-token 0.8's does. Every other builder
    // takes one.
    let wanted = if name == MINT2 { 2 } else { 1 };
    let named: Vec<syn::Lifetime> = angle
        .args
        .iter()
        .filter_map(|a| match a {
            GenericArgument::Lifetime(l) => Some(l.clone()),
            _ => None,
        })
        .take(wanted)
        .collect();
    if named.len() == wanted && named.iter().all(|l| l.ident != "_") {
        PathArguments::AngleBracketed(parse_quote!(<#(#named),*>))
    } else {
        PathArguments::None
    }
}

/// A pinocchio-token instruction the program builds.
pub(super) struct Built {
    pub(super) name: &'static str,
    /// The original's path to the instruction, without generic arguments.
    path: syn::Path,
    fields: Vec<(String, Expr)>,
    /// The signers `with_multisig_signers` was given.
    pub(super) multisig: Option<Expr>,
}

/// The instruction an expression builds, if it builds one: a struct literal
/// or a call to `new` or `with_multisig_signers`.
pub(super) fn built(port: &Port, expr: &Expr) -> Option<Built> {
    match expr {
        Expr::Paren(p) => built(port, &p.expr),
        Expr::Group(g) => built(port, &g.expr),
        Expr::Struct(s) if s.rest.is_none() && s.qself.is_none() => {
            let name = instruction(&port.krate.pinocchio_path(&segments(&s.path))?)?;
            let fields = s
                .fields
                .iter()
                .filter_map(|f| match &f.member {
                    Member::Named(n) => Some((n.to_string(), f.expr.clone())),
                    Member::Unnamed(_) => None,
                })
                .collect();
            Some(Built {
                name,
                path: bare(&s.path, s.path.segments.len()),
                fields,
                multisig: None,
            })
        }
        Expr::Call(c) => {
            let Expr::Path(func) = &*c.func else {
                return None;
            };
            if func.qself.is_some() || func.path.segments.len() < 2 {
                return None;
            }
            let names = segments(&func.path);
            let (constructor, type_path) = names.split_last()?;
            let name = instruction(&port.krate.pinocchio_path(type_path)?)?;
            let params = BUILDERS.iter().find(|(n, _)| *n == name)?.1;
            let mut args: Vec<Expr> = c.args.iter().cloned().collect();
            let multisig = match constructor.as_str() {
                "new" => None,
                "with_multisig_signers" => Some(args.pop()?),
                _ => return None,
            };
            if args.len() != params.len() {
                return None;
            }
            let fields = params.iter().map(|p| (*p).to_owned()).zip(args).collect();
            Some(Built {
                name,
                path: bare(&func.path, func.path.segments.len() - 1),
                fields,
                multisig,
            })
        }
        _ => None,
    }
}

/// The first `count` segments of a path, without generic arguments.
fn bare(path: &syn::Path, count: usize) -> syn::Path {
    let segments: Punctuated<syn::PathSegment, syn::Token![::]> = path
        .segments
        .iter()
        .take(count)
        .map(|s| syn::PathSegment {
            ident: s.ident.clone(),
            arguments: PathArguments::None,
        })
        .collect();
    syn::Path {
        leading_colon: path.leading_colon,
        segments,
    }
}

/// A struct literal, with a field written short where its value is a name
/// of the same spelling.
pub(super) fn literal(path: syn::Path, fields: Vec<(String, Expr)>) -> Expr {
    let fields: Punctuated<syn::FieldValue, syn::Token![,]> = fields
        .into_iter()
        .map(|(name, expr)| {
            let member = Member::Named(syn::Ident::new(&name, proc_macro2::Span::call_site()));
            let short =
                matches!(&expr, Expr::Path(p) if p.qself.is_none() && p.path.is_ident(&name));
            syn::FieldValue {
                attrs: Vec::new(),
                member,
                colon_token: (!short).then(Default::default),
                expr,
            }
        })
        .collect();
    Expr::Struct(syn::ExprStruct {
        attrs: Vec::new(),
        qself: None,
        path,
        brace_token: Default::default(),
        fields,
        dot2_token: None,
        rest: None,
    })
}

fn take(fields: &mut Vec<(String, Expr)>, name: &str) -> Option<Expr> {
    let at = fields.iter().position(|(n, _)| n == name)?;
    Some(fields.remove(at).1)
}

fn rename(fields: &mut [(String, Expr)], from: &str, to: &str) {
    for (name, _) in fields.iter_mut() {
        if name == from {
            *name = to.to_owned();
        }
    }
}

fn is_none(expr: &Expr) -> bool {
    matches!(expr, Expr::Path(p) if p.path.is_ident("None"))
}

/// Whether an expression only names values: nothing it does is lost when
/// the port leaves it out or evaluates it twice.
pub(super) fn plain(expr: &Expr) -> bool {
    match expr {
        Expr::Path(_) | Expr::Lit(_) => true,
        Expr::Reference(r) => plain(&r.expr),
        Expr::Paren(p) => plain(&p.expr),
        Expr::Group(g) => plain(&g.expr),
        Expr::Field(f) => plain(&f.base),
        Expr::Unary(u) => plain(&u.expr),
        Expr::Call(c) => is_named(&c.func, "Some") && c.args.iter().all(plain),
        _ => false,
    }
}

fn is_named(expr: &Expr, name: &str) -> bool {
    matches!(expr, Expr::Path(p) if p.path.is_ident(name))
}

/// The expression as the printer writes it, on one line.
pub(super) fn text(expr: &Expr) -> String {
    let file: syn::File = parse_quote!(fn f() { let _ = #expr; });
    let printed = prettyplease::unparse(&file);
    let body = printed
        .split_once("let _ = ")
        .and_then(|(_, rest)| rest.rsplit_once(';'))
        .map_or(printed.as_str(), |(expr, _)| expr);
    body.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Built {
    /// Why the port leaves this instruction as written, where it does:
    /// Hopper takes multisig signers and members as references to views,
    /// and a slice of views cannot be lent as one.
    pub(super) fn refusal(&self, port: &Port) -> Option<String> {
        let views = |expr: &Expr| port.kind_of(expr) == Some(Kind::Accounts);
        if self.multisig.as_ref().is_some_and(views) {
            return Some(format!(
                "`{}::with_multisig_signers` is left as written: its signers are a slice of account views, and Hopper takes them as references, `&[&AccountView]`, in `invoke_on`. Write them as an array of references, `[&a, &b]`, and port the call by hand",
                self.name
            ));
        }
        let members = self.fields.iter().find(|(n, _)| n == "multisig_signers");
        if members.is_some_and(|(_, m)| views(m)) {
            return Some(format!(
                "`{}` is left as written: its members are a slice of account views, and Hopper's `signers` field takes references, `&[&AccountView]`. Write them as an array of references, `[&a, &b]`, and port it by hand",
                self.name
            ));
        }
        None
    }

    /// The Hopper builder, as a struct literal. `program` is the token
    /// program an `InitializeMint2` is sent to, where the call names one.
    /// Rewriting a literal this returns again changes nothing.
    pub(super) fn literal(&self, port: &mut Port, program: Option<Expr>) -> Expr {
        let mut fields = self.fields.clone();
        match self.name {
            "SetAuthority" => rename(&mut fields, "authority", "current_authority"),
            "SyncNative" => {
                rename(&mut fields, "native_token", "account");
                if let Some(rent) = take(&mut fields, "rent_sysvar") {
                    if !is_none(&rent) {
                        port.used.insert("token_rent");
                        if !plain(&rent) {
                            port.note(format!(
                                "the rent account `{}` given to `SyncNative` is left out, and with it whatever that expression did: Hopper's `SyncNative` sends the native account alone. Keep the expression as a statement of its own if the program needs it",
                                text(&rent)
                            ));
                        }
                    }
                }
            }
            "InitializeMultisig" | "InitializeMultisig2" => {
                port.used.insert("token_multisig");
                rename(&mut fields, "multisig_signers", "signers");
            }
            "UiAmountToAmount" => rename(&mut fields, "amount", "ui_amount"),
            "GetAccountDataSize" => {
                if !fields.iter().any(|(n, _)| n == "extension_types") {
                    fields.push(("extension_types".to_owned(), parse_quote!(&[])));
                }
            }
            MINT2 => {
                port.used.insert("token_mint");
                let parts = ["decimals", "mint_authority", "freeze_authority"];
                if parts.iter().all(|p| fields.iter().any(|(n, _)| n == p)) {
                    let config: Vec<(String, Expr)> = parts
                        .iter()
                        .filter_map(|p| take(&mut fields, p).map(|e| ((*p).to_owned(), e)))
                        .collect();
                    let program = program
                        .unwrap_or_else(|| parse_quote!(hopper::token::TokenProgram::Legacy));
                    fields.push(("program".to_owned(), program));
                    fields.push((
                        "config".to_owned(),
                        literal(parse_quote!(hopper::token::MintConfig), config),
                    ));
                }
            }
            _ => {}
        }
        if LEGACY.contains(&self.name) {
            port.used.insert("legacy_token");
        }
        port.used.insert("token");
        literal(self.path.clone(), fields)
    }
}

/// Every name an expression's tokens hold.
pub(super) fn idents(stream: TokenStream, out: &mut BTreeSet<String>) {
    for tree in stream {
        match tree {
            proc_macro2::TokenTree::Ident(ident) => {
                out.insert(ident.to_string());
            }
            proc_macro2::TokenTree::Group(group) => idents(group.stream(), out),
            _ => {}
        }
    }
}

/// A name for the token program the call selects, which none of `exprs`
/// uses.
fn fresh(exprs: &[&Expr]) -> syn::Ident {
    let mut taken = BTreeSet::new();
    for expr in exprs {
        idents(expr.to_token_stream(), &mut taken);
    }
    let name = ["program", "token_program", "selected_program"]
        .iter()
        .map(|n| (*n).to_owned())
        .chain((2..).map(|i| format!("program_{i}")))
        .find(|n| !taken.contains(n))
        .expect("an unused name");
    syn::Ident::new(&name, proc_macro2::Span::call_site())
}

/// The call sent to the token program at `address`: SPL Token or
/// Token-2022, as pinocchio-token's `invoke_with_program` accepted, and
/// `IncorrectProgramId` from the call itself for any other address.
fn on_program(address: &Expr, program: &syn::Ident, call: Expr) -> Expr {
    parse_quote! {
        hopper::token::TokenProgram::from_address(#address)
            .ok_or(hopper::prelude::ProgramError::IncorrectProgramId)
            .and_then(|#program| #call)
    }
}

/// Whether an expression is an empty slice, `&[]`.
fn is_empty_slice(expr: &Expr) -> bool {
    match expr {
        Expr::Reference(r) => matches!(&*r.expr, Expr::Array(a) if a.elems.is_empty()),
        Expr::Paren(p) => is_empty_slice(&p.expr),
        _ => false,
    }
}

/// Rewrites a call that sends a pinocchio-token instruction, built right
/// there or held by a name. Returns the call Hopper makes.
pub(super) fn send(port: &mut Port, call: &syn::ExprMethodCall) -> Option<Expr> {
    let method = call.method.to_string();
    if !SENDS.contains(&method.as_str()) {
        return None;
    }
    let args: Vec<&Expr> = call.args.iter().collect();
    let (signers, address) = match (method.as_str(), args.as_slice()) {
        ("invoke", []) => (None, None),
        ("invoke_signed", [s]) => (Some(*s), None),
        ("invoke_with_program" | "invoke_with_unverified_program", [p]) => (None, Some(*p)),
        ("invoke_signed_with_program" | "invoke_signed_with_unverified_program", [s, p]) => {
            (Some(*s), Some(*p))
        }
        _ => return None,
    };
    // The builder: written right here, or a name that holds one.
    let here = match built(port, &call.receiver) {
        Some(built) => {
            if let Some(why) = built.refusal(port) {
                port.note(why);
                return None;
            }
            Some(built)
        }
        None => None,
    };
    let (name, multisig) = match &here {
        Some(built) => (built.name, built.multisig.clone()),
        None => {
            let Expr::Path(p) = &*call.receiver else {
                return None;
            };
            let local = p.path.get_ident()?.to_string();
            port.held(&local)?
        }
    };
    if method.contains("unverified") {
        port.used.insert("token_unverified");
    }
    let none: Expr = parse_quote!(&[]);
    if name == MINT2 {
        if signers.is_some_and(|s| !is_empty_slice(s)) {
            port.note(format!(
                "`{MINT2}` lists no signer, so the seeds `{method}` was given are left out: Hopper's `{MINT2}` is sent with `invoke()`"
            ));
        }
        return Some(match (address, here) {
            (None, Some(built)) => {
                let receiver = built.literal(port, None);
                let receiver = parenthesized(port, receiver);
                parse_quote!(#receiver.invoke())
            }
            (None, None) => {
                let receiver = &call.receiver;
                parse_quote!(#receiver.invoke())
            }
            (Some(address), Some(built)) => {
                let program = fresh(&[&call.receiver, address]);
                let receiver = built.literal(port, Some(parse_quote!(#program)));
                on_program(address, &program, parse_quote!(#receiver.invoke()))
            }
            // A name that holds the instruction gets the program in a copy.
            (Some(address), None) => {
                let program = fresh(&[&call.receiver, address]);
                let receiver = &call.receiver;
                on_program(
                    address,
                    &program,
                    parse_quote!(hopper::token::InitializeMint2 { program: #program, ..#receiver }.invoke()),
                )
            }
        });
    }
    let receiver = match here {
        Some(built) => built.literal(port, None),
        None => (*call.receiver).clone(),
    };
    Some(match (multisig, address, signers) {
        (None, None, None) => {
            let receiver = parenthesized(port, receiver);
            parse_quote!(#receiver.invoke())
        }
        (None, None, Some(s)) if SIGNED.contains(&name) => {
            let receiver = parenthesized(port, receiver);
            parse_quote!(#receiver.invoke_signed(#s))
        }
        (multisig, None, signers) => {
            let receiver = parenthesized(port, receiver);
            let multisig = multisig.unwrap_or_else(|| none.clone());
            let signers = signers.cloned().unwrap_or(none);
            parse_quote!(#receiver.invoke_on(hopper::token::TokenProgram::Legacy, #multisig, #signers))
        }
        (multisig, Some(address), signers) => {
            let multisig = multisig.unwrap_or_else(|| none.clone());
            let signers = signers.cloned().unwrap_or(none);
            let program = fresh(&[&receiver, &multisig, &signers, address]);
            on_program(
                address,
                &program,
                parse_quote!(#receiver.invoke_on(#program, #multisig, #signers)),
            )
        }
    })
}

/// A struct literal as a method's receiver, in parentheses where an `if`,
/// `while` or `match` would read its brace as the start of its block.
fn parenthesized(port: &Port, receiver: Expr) -> Expr {
    if port.in_condition > 0 && matches!(receiver, Expr::Struct(_)) {
        parse_quote!((#receiver))
    } else {
        receiver
    }
}

/// The Hopper path for one of pinocchio-token's constants or types that
/// Hopper spells another way, by the canonical path, whatever the program
/// imported.
pub(super) fn renamed(full: &[String]) -> Option<syn::Path> {
    if full.first().map(String::as_str) != Some("pinocchio_token") {
        return None;
    }
    let tail: Vec<&str> = full[1..].iter().map(String::as_str).collect();
    Some(match tail.as_slice() {
        // An `Amount` is an `Option<u64>` in Hopper's `UnwrapLamports`.
        ["instructions", "Amount"] | ["instructions", "unwrap_lamports", "Amount"] => {
            parse_quote!(Option<u64>)
        }
        ["instructions", "Amount", "All"]
        | ["instructions", "unwrap_lamports", "Amount", "All"] => {
            parse_quote!(None)
        }
        ["instructions", "Amount", "Some"]
        | ["instructions", "unwrap_lamports", "Amount", "Some"] => {
            parse_quote!(Some)
        }
        ["state", "Account" | "TokenAccount", "LEN"] => {
            parse_quote!(hopper::token::SPL_TOKEN_ACCOUNT_LEN)
        }
        ["state", "Mint", "LEN"] => parse_quote!(hopper::token::SPL_MINT_LEN),
        ["state", "Multisig", "LEN"] => parse_quote!(hopper::token_2022::TOKEN_MULTISIG_LEN),
        _ => return None,
    })
}

/// Whether an import names something [`renamed`] rewrites wherever it is
/// used, so the import itself goes.
pub(super) fn imported_away(full: &[String]) -> bool {
    let tail: Vec<&str> = full.iter().map(String::as_str).collect();
    match tail.as_slice() {
        ["pinocchio_token", "instructions", rest @ ..] => matches!(
            rest,
            ["Amount"]
                | ["Amount", "All" | "Some"]
                | ["unwrap_lamports", "Amount"]
                | ["unwrap_lamports", "Amount", "All" | "Some"]
        ),
        _ => false,
    }
}
