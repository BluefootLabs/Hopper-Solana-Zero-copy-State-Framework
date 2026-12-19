//! Calls to the System and token programs, the token accounts, mints and
//! sysvars a body reads, and the seeds a call signs with.
//!
//! A call becomes the builder Hopper's `hopper::system` or `hopper::token`
//! has for it, sent to the program the original sent it to. A signed call
//! signs through the bound context's `sign_as_<account>`, with the seeds
//! the context declares on that account, so the seeds are written once.

use super::*;

/// The feature that keeps the plain token instructions.
pub(super) const LEGACY: &str = "legacy-token-instructions";

/// The token program an instruction goes to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Route {
    /// SPL Token.
    Legacy,
    /// Token-2022.
    Token2022,
    /// The program account the call names: either one.
    Either,
}

/// A context field of the token programs. `either` says whether either
/// token program may own the account.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum TokenField {
    Program(Route),
    Account { either: bool },
    Mint { either: bool },
}

/// What a field's type says about the token programs, through `Box`.
pub(super) fn token_field(ty: &Type) -> Option<TokenField> {
    let head = last_ident(ty)?;
    let args = type_args(ty);
    let inner = args.last().and_then(|a| last_ident(a));
    match head.as_str() {
        "Box" => token_field(args.first()?),
        "Program" => match inner?.as_str() {
            "Token" | "TokenProgram" => Some(TokenField::Program(Route::Legacy)),
            "Token2022" | "Token2022Program" => Some(TokenField::Program(Route::Token2022)),
            _ => None,
        },
        "Interface" if inner.as_deref() == Some("TokenInterface") => {
            Some(TokenField::Program(Route::Either))
        }
        "Account" | "InterfaceAccount" => {
            let either = head == "InterfaceAccount";
            match inner?.as_str() {
                "TokenAccount" => Some(TokenField::Account { either }),
                "Mint" => Some(TokenField::Mint { either }),
                _ => None,
            }
        }
        _ => None,
    }
}

/// The address a sysvar account has, by the sysvar's type. Written out:
/// the ids in `hopper::sysvar` are the native crate's `Address`, which a
/// context's `address = ..` check does not compare with.
pub(super) fn sysvar_address(name: &str) -> Option<TokenStream> {
    let id = match name {
        "Clock" => "SysvarC1ock11111111111111111111111111111111",
        "Rent" => "SysvarRent111111111111111111111111111111111",
        "EpochSchedule" => "SysvarEpochSchedu1e111111111111111111111111",
        "SlotHashes" => "SysvarS1otHashes111111111111111111111111111",
        "StakeHistory" => "SysvarStakeHistory1111111111111111111111111",
        "Instructions" => "Sysvar1nstructions1111111111111111111111111",
        "EpochRewards" => "SysvarEpochRewards1111111111111111111111111",
        "LastRestartSlot" => "SysvarLastRestartS1ot1111111111111111111111",
        "RecentBlockhashes" => "SysvarRecentB1ockHashes11111111111111111111",
        "Fees" => "SysvarFees111111111111111111111111111111111",
        "Rewards" => "SysvarRewards111111111111111111111111111111",
        "SlotHistory" => "SysvarS1otHistory11111111111111111111111111",
        _ => return None,
    };
    Some(quote!(hopper::address!(#id)))
}

/// The fields of Hopper's `Clock`, which Anchor's has too.
const CLOCK: &[&str] = &[
    "slot",
    "epoch_start_timestamp",
    "epoch",
    "leader_schedule_epoch",
    "unix_timestamp",
];

/// A field of a token account or a mint, read from `view`, an
/// `&AccountView`. Anchor's members are fields and Quasar's are methods
/// of the same names; `owner` is the token account's owner.
pub(super) fn token_read(field: TokenField, view: &Expr, member: &str) -> Option<Expr> {
    let kind: Expr = parse_quote!(hopper::token::TokenProgramKind::for_account(#view)?);
    let data: Expr = parse_quote!(&#view.try_borrow()?);
    let account: Expr =
        parse_quote!(hopper::token::InterfaceTokenAccount::from_data(#data, #kind)?);
    let mint: Expr = parse_quote!(hopper::token::InterfaceMint::from_data(#data, #kind)?);
    Some(match (field, member) {
        (TokenField::Account { either: true }, "amount") => parse_quote!(#account.amount()?),
        (TokenField::Account { either: true }, "mint") => parse_quote!(*#account.mint()?),
        (TokenField::Account { either: true }, "owner") => parse_quote!(*#account.owner()?),
        (TokenField::Account { either: false }, "amount") => {
            parse_quote!(hopper::token::SplTokenAccount::load_view(#view)?.amount())
        }
        (TokenField::Account { either: false }, "mint") => {
            parse_quote!(hopper::token::SplTokenAccount::load_view(#view)?.mint())
        }
        (TokenField::Account { either: false }, "owner") => {
            parse_quote!(hopper::token::SplTokenAccount::load_view(#view)?.authority())
        }
        (TokenField::Mint { either: true }, "supply") => parse_quote!(#mint.supply()?),
        (TokenField::Mint { either: true }, "decimals") => parse_quote!(#mint.decimals()?),
        (TokenField::Mint { either: false }, "supply") => {
            parse_quote!(hopper::token::SplMint::load_view(#view)?.supply())
        }
        (TokenField::Mint { either: false }, "decimals") => {
            parse_quote!(hopper::token::SplMint::load_view(#view)?.decimals())
        }
        _ => return None,
    })
}

/// A token instruction as Anchor and Quasar call it and as Hopper builds
/// it.
pub(super) struct Instruction {
    /// The function the original calls.
    pub(super) name: &'static str,
    /// Hopper's builder in `hopper::token`.
    pub(super) builder: &'static str,
    /// For a plain instruction Hopper keeps behind `legacy-token-instructions`:
    /// the checked one it has instead.
    pub(super) checked: Option<&'static str>,
    /// Each account, in the builder's order: Hopper's field and Anchor's.
    pub(super) accounts: &'static [(&'static str, &'static str)],
    /// The account that authorizes it, by Hopper's name.
    pub(super) authority: Option<&'static str>,
    /// The values after the accounts, in order.
    pub(super) values: &'static [&'static str],
    /// Quasar's accounts after the program, in its order, by Hopper's
    /// names: only for the instructions Quasar has.
    pub(super) quasar: Option<&'static [&'static str]>,
}

pub(super) const INSTRUCTIONS: &[Instruction] = &[
    Instruction {
        name: "transfer",
        builder: "Transfer",
        checked: Some("TransferChecked"),
        accounts: &[("from", "from"), ("to", "to"), ("authority", "authority")],
        authority: Some("authority"),
        values: &["amount"],
        quasar: Some(&["from", "to", "authority"]),
    },
    Instruction {
        name: "transfer_checked",
        builder: "TransferChecked",
        checked: None,
        accounts: &[
            ("from", "from"),
            ("mint", "mint"),
            ("to", "to"),
            ("authority", "authority"),
        ],
        authority: Some("authority"),
        values: &["amount", "decimals"],
        quasar: None,
    },
    Instruction {
        name: "mint_to",
        builder: "MintTo",
        checked: Some("MintToChecked"),
        accounts: &[
            ("mint", "mint"),
            ("account", "to"),
            ("mint_authority", "authority"),
        ],
        authority: Some("mint_authority"),
        values: &["amount"],
        quasar: Some(&["mint", "account", "mint_authority"]),
    },
    Instruction {
        name: "mint_to_checked",
        builder: "MintToChecked",
        checked: None,
        accounts: &[
            ("mint", "mint"),
            ("account", "to"),
            ("mint_authority", "authority"),
        ],
        authority: Some("mint_authority"),
        values: &["amount", "decimals"],
        quasar: None,
    },
    Instruction {
        name: "burn",
        builder: "Burn",
        checked: Some("BurnChecked"),
        accounts: &[
            ("account", "from"),
            ("mint", "mint"),
            ("authority", "authority"),
        ],
        authority: Some("authority"),
        values: &["amount"],
        quasar: Some(&["account", "mint", "authority"]),
    },
    Instruction {
        name: "burn_checked",
        builder: "BurnChecked",
        checked: None,
        accounts: &[
            ("account", "from"),
            ("mint", "mint"),
            ("authority", "authority"),
        ],
        authority: Some("authority"),
        values: &["amount", "decimals"],
        quasar: None,
    },
    Instruction {
        name: "close_account",
        builder: "CloseAccount",
        checked: None,
        accounts: &[
            ("account", "account"),
            ("destination", "destination"),
            ("authority", "authority"),
        ],
        authority: Some("authority"),
        values: &[],
        quasar: Some(&["account", "destination", "authority"]),
    },
    Instruction {
        name: "approve",
        builder: "Approve",
        checked: Some("ApproveChecked"),
        accounts: &[
            ("source", "to"),
            ("delegate", "delegate"),
            ("authority", "authority"),
        ],
        authority: Some("authority"),
        values: &["amount"],
        quasar: None,
    },
    Instruction {
        name: "approve_checked",
        builder: "ApproveChecked",
        checked: None,
        accounts: &[
            ("source", "to"),
            ("mint", "mint"),
            ("delegate", "delegate"),
            ("authority", "authority"),
        ],
        authority: Some("authority"),
        values: &["amount", "decimals"],
        quasar: None,
    },
    Instruction {
        name: "revoke",
        builder: "Revoke",
        checked: None,
        accounts: &[("source", "source"), ("authority", "authority")],
        authority: Some("authority"),
        values: &[],
        quasar: None,
    },
    Instruction {
        name: "freeze_account",
        builder: "FreezeAccount",
        checked: None,
        accounts: &[
            ("account", "account"),
            ("mint", "mint"),
            ("freeze_authority", "authority"),
        ],
        authority: Some("freeze_authority"),
        values: &[],
        quasar: None,
    },
    Instruction {
        name: "thaw_account",
        builder: "ThawAccount",
        checked: None,
        accounts: &[
            ("account", "account"),
            ("mint", "mint"),
            ("freeze_authority", "authority"),
        ],
        authority: Some("freeze_authority"),
        values: &[],
        quasar: None,
    },
    Instruction {
        name: "sync_native",
        builder: "SyncNative",
        checked: None,
        accounts: &[("account", "account")],
        authority: None,
        values: &[],
        quasar: None,
    },
    Instruction {
        name: "set_authority",
        builder: "SetAuthority",
        checked: None,
        accounts: &[
            ("account", "account_or_mint"),
            ("current_authority", "current_authority"),
        ],
        authority: Some("current_authority"),
        values: &["authority_type", "new_authority"],
        quasar: None,
    },
];

/// Values a builder takes by reference where the original passed them by
/// value: `new_authority` is `Option<&Address>`.
const LENT: &[&str] = &["new_authority"];

/// An account a call names.
#[derive(Clone)]
pub(super) enum Place {
    /// A field of the context.
    Field(String),
    /// A local bound to a token account or a mint.
    Local(syn::Ident, TokenField),
    /// A local bound to an optional field of the context where the
    /// account is there, and the field.
    Bound(syn::Ident, String),
}

/// How a call signs.
enum Sign {
    No,
    /// Anchor's signer seeds, as the call is given them: the authority
    /// signs. With the seeds the context declares on it when it declares
    /// some, else with these.
    Authority(Box<Expr>),
    /// Quasar's signer: the account whose seeds sign, and whether they
    /// are the seeds the context declares for certain.
    As(String, bool),
}

/// `expr` under `&`, parentheses and a whole-range index, `seeds[..]`.
fn list(expr: &Expr) -> &Expr {
    match expr {
        Expr::Reference(r) => list(&r.expr),
        Expr::Paren(p) => list(&p.expr),
        Expr::Index(i) if matches!(i.index.as_ref(), Expr::Range(r) if r.start.is_none() && r.end.is_none()) => {
            list(&i.expr)
        }
        other => other,
    }
}

/// One call, its parts rewritten, ready to build.
struct Call {
    /// The builder: `hopper::system::Transfer` or one in `hopper::token`.
    path: syn::Path,
    /// Each account by the builder's name for it, as the original wrote it.
    roles: Vec<(&'static str, Expr)>,
    values: Vec<(&'static str, Expr)>,
    /// The account that authorizes it, by the builder's name.
    authority: Option<&'static str>,
    /// `None` for the System program.
    route: Option<Route>,
    /// The token program account, for a call to the one the caller passes.
    program: Option<Place>,
    /// The checked builder, for a plain instruction.
    checked: Option<&'static str>,
    /// How the notes name the call.
    what: String,
}

/// The parts of an Anchor `CpiContext`.
struct Parts {
    program: Expr,
    accounts: syn::ExprStruct,
    seeds: Option<Expr>,
}

/// A name for a binding, not among `taken`.
fn fresh(base: &str, taken: &mut BTreeSet<String>) -> syn::Ident {
    let mut name = base.to_owned();
    while taken.contains(&name) {
        name.push('_');
    }
    taken.insert(name.clone());
    format_ident!("{name}")
}

/// The expression under any parentheses.
pub(super) fn unparen(expr: &Expr) -> &Expr {
    match expr {
        Expr::Paren(p) => unparen(&p.expr),
        other => other,
    }
}

fn segments(path: &syn::Path) -> Vec<String> {
    path.segments.iter().map(|s| s.ident.to_string()).collect()
}

/// Whether an expression builds an Anchor `CpiContext`.
pub(super) fn builds_cpi_context(expr: &Expr) -> bool {
    match unparen(expr) {
        Expr::MethodCall(m) if m.method == "with_signer" => builds_cpi_context(&m.receiver),
        Expr::Call(call) => matches!(
            call.func.as_ref(),
            Expr::Path(p) if matches!(
                segments(&p.path).as_slice(),
                [.., c, n] if c == "CpiContext" && (n == "new" || n == "new_with_signer")
            )
        ),
        _ => false,
    }
}

/// `self` as the accounts the body reaches it through.
struct Rebase(Expr);

impl VisitMut for Rebase {
    fn visit_expr_mut(&mut self, expr: &mut Expr) {
        if matches!(expr, Expr::Path(p) if p.path.is_ident("self")) {
            *expr = self.0.clone();
            return;
        }
        visit_mut::visit_expr_mut(self, expr);
    }
}

/// Whether dropping the binding of `expr` changes nothing but the binding:
/// it reads, names and borrows, and calls nothing that could fail.
pub(super) fn pure(expr: &Expr) -> bool {
    const VIEWS: &[&str] = &[
        "as_ref",
        "as_slice",
        "as_bytes",
        "address",
        "key",
        "to_bytes",
        "to_le_bytes",
        "to_be_bytes",
        "bump",
        "signer",
        "seeds",
        "with_bump",
        "with_signer",
        "clone",
        "as_array",
        "as_account",
        "to_account_info",
        "get",
    ];
    match expr {
        Expr::Path(_) | Expr::Lit(_) => true,
        Expr::Field(f) => pure(&f.base),
        Expr::Reference(r) => pure(&r.expr),
        Expr::Unary(u) => matches!(u.op, UnOp::Deref(_)) && pure(&u.expr),
        Expr::Paren(p) => pure(&p.expr),
        Expr::Array(a) => a.elems.iter().all(pure),
        Expr::Tuple(t) => t.elems.iter().all(pure),
        Expr::Struct(s) => s.rest.is_none() && s.fields.iter().all(|f| pure(&f.expr)),
        // `seeds[..]` never fails.
        Expr::Index(i) => {
            pure(&i.expr)
                && matches!(i.index.as_ref(), Expr::Range(r) if r.start.is_none() && r.end.is_none())
        }
        Expr::Cast(c) => pure(&c.expr),
        Expr::MethodCall(m) => {
            VIEWS.contains(&m.method.to_string().as_str())
                && pure(&m.receiver)
                && m.args.iter().all(pure)
        }
        Expr::Call(call) => {
            let Expr::Path(func) = call.func.as_ref() else {
                return false;
            };
            let names = segments(&func.path);
            let built = matches!(
                names.as_slice(),
                [.., c, n] if c == "CpiContext" && (n == "new" || n == "new_with_signer")
            ) || names.last().is_some_and(|n| n == "seeds");
            built && call.args.iter().all(pure)
        }
        _ => false,
    }
}

/// Whether a statement reads the local `name`: a path of that one name, or
/// a macro whose tokens or format string name it. A field or a method of
/// the same name is not the local.
fn mentions(stmt: &Stmt, name: &str) -> bool {
    struct Reads<'a> {
        name: &'a str,
        found: bool,
    }
    impl<'ast> Visit<'ast> for Reads<'_> {
        fn visit_expr_path(&mut self, path: &'ast syn::ExprPath) {
            if path.qself.is_none() && path.path.is_ident(self.name) {
                self.found = true;
            }
            visit::visit_expr_path(self, path);
        }

        fn visit_macro(&mut self, mac: &'ast syn::Macro) {
            let printed = mac.tokens.to_string();
            if words(&mac.tokens).contains(self.name)
                || printed.contains(&format!("{{{}}}", self.name))
                || printed.contains(&format!("{{{}:", self.name))
            {
                self.found = true;
            }
        }
    }
    let mut reads = Reads { name, found: false };
    reads.visit_stmt(stmt);
    reads.found
}

/// A `let` of one name, and its value.
pub(super) fn simple_let(stmt: &Stmt) -> Option<(String, &Expr)> {
    let Stmt::Local(local) = stmt else {
        return None;
    };
    let init = local.init.as_ref()?;
    if init.diverge.is_some() || !local.attrs.is_empty() {
        return None;
    }
    let pat = match &local.pat {
        Pat::Type(typed) => typed.pat.as_ref(),
        other => other,
    };
    match pat {
        Pat::Ident(ident) if ident.subpat.is_none() && ident.by_ref.is_none() => {
            Some((ident.ident.to_string(), init.expr.as_ref()))
        }
        _ => None,
    }
}

impl Body<'_> {
    /// Where the accounts are: `ctx.accounts` in a handler, `self` in a
    /// method of the accounts struct.
    fn accounts(&self) -> Expr {
        match &self.root {
            Root::Ctx(ctx) => {
                let ctx = format_ident!("{ctx}");
                parse_quote!(#ctx.accounts)
            }
            _ => parse_quote!(self),
        }
    }

    /// The account `expr` names, under `&`, `*`, parentheses and the
    /// calls that only view an account.
    pub(super) fn place(&self, expr: &Expr) -> Option<Place> {
        let mut inner = expr;
        loop {
            match inner {
                Expr::Reference(r) => inner = &r.expr,
                Expr::Paren(p) => inner = &p.expr,
                Expr::Unary(u) if matches!(u.op, UnOp::Deref(_)) => inner = &u.expr,
                Expr::MethodCall(m)
                    if m.args.is_empty()
                        && matches!(
                            m.method.to_string().as_str(),
                            "to_account_info" | "as_account" | "clone" | "as_ref"
                        ) =>
                {
                    inner = &m.receiver
                }
                _ => break,
            }
        }
        if let Some(field) = self.account(inner) {
            // An optional field is an account only where a binding says
            // it is there.
            if self.context?.optional.contains_key(&field) {
                return None;
            }
            return Some(Place::Field(field));
        }
        let Expr::Path(p) = inner else { return None };
        let ident = p.path.get_ident()?;
        if let Some(field) = self.optionals.get(&ident.to_string()) {
            return Some(Place::Bound(ident.clone(), field.clone()));
        }
        let kind = self.tokens.get(&ident.to_string())?;
        Some(Place::Local(ident.clone(), *kind))
    }

    /// The account as an `&AccountView`.
    fn view(&self, place: &Place) -> Expr {
        match place {
            Place::Field(field) => {
                let accounts = self.accounts();
                let field = format_ident!("{field}");
                parse_quote!(#accounts.#field.as_account())
            }
            Place::Local(local, _) | Place::Bound(local, _) => parse_quote!(#local.as_account()),
        }
    }

    fn token_kind(&self, place: &Place) -> Option<TokenField> {
        match place {
            Place::Field(field) => self.context?.tokens.get(field).copied(),
            Place::Local(_, kind) => Some(*kind),
            Place::Bound(_, field) => *self.context?.optional.get(field)?,
        }
    }

    /// Whether `expr` reads an account: through the context, an alias, a
    /// token local or an optional account's binding.
    pub(super) fn touches(&self, expr: &Expr) -> bool {
        if self.reads_accounts(expr) {
            return true;
        }
        let words = words(expr);
        self.tokens.keys().any(|local| words.contains(local))
    }

    /// The token locals a `let` binds: `let a = x;`, `let (a, b) = (x, y);`
    /// and `let (a, b) = if c { (x, y) } else { (y, x) };`.
    pub(super) fn token_locals(&self, pat: &Pat, init: &Expr) -> Vec<(String, TokenField)> {
        let kind = |expr: &Expr| self.place(expr).and_then(|p| self.token_kind(&p));
        let tail = |block: &syn::Block| match block.stmts.last() {
            Some(Stmt::Expr(expr, None)) => Some(expr.clone()),
            _ => None,
        };
        let pat = match pat {
            Pat::Type(typed) => typed.pat.as_ref(),
            other => other,
        };
        let init = unparen(init);
        match pat {
            Pat::Ident(ident) if ident.subpat.is_none() => kind(init)
                .filter(|k| !matches!(k, TokenField::Program(_)))
                .map(|k| vec![(ident.ident.to_string(), k)])
                .unwrap_or_default(),
            Pat::Tuple(names) => {
                let arms: Vec<Expr> = match init {
                    Expr::Tuple(_) => vec![init.clone()],
                    Expr::If(branch) => {
                        let Some((_, other)) = &branch.else_branch else {
                            return Vec::new();
                        };
                        let other = match other.as_ref() {
                            Expr::Block(b) => tail(&b.block),
                            _ => None,
                        };
                        match (tail(&branch.then_branch), other) {
                            (Some(a), Some(b)) => vec![a, b],
                            _ => return Vec::new(),
                        }
                    }
                    _ => return Vec::new(),
                };
                let mut found = Vec::new();
                for (at, name) in names.elems.iter().enumerate() {
                    let Pat::Ident(name) = name else { continue };
                    let kinds: Vec<Option<TokenField>> = arms
                        .iter()
                        .map(|arm| match unparen(arm) {
                            Expr::Tuple(t) => t.elems.iter().nth(at).and_then(kind),
                            _ => None,
                        })
                        .collect();
                    if let Some(Some(first)) = kinds.first() {
                        if !matches!(first, TokenField::Program(_))
                            && kinds.iter().all(|k| *k == Some(*first))
                        {
                            found.push((name.ident.to_string(), *first));
                        }
                    }
                }
                found
            }
            _ => Vec::new(),
        }
    }

    /// Quasar's `vault.amount()` and Anchor's `vault.amount`: a field of a
    /// token account or a mint, read in place. `deref` is Quasar's
    /// `*vault.mint()`, which is the address itself.
    pub(super) fn token_member(&self, expr: &Expr, deref: bool) -> Option<Expr> {
        let (receiver, member) = match expr {
            Expr::MethodCall(call)
                if self.facts.quasar && call.args.is_empty() && call.turbofish.is_none() =>
            {
                (call.receiver.as_ref(), call.method.to_string())
            }
            Expr::Field(field) if !self.facts.quasar && !deref => match &field.member {
                Member::Named(name) => (field.base.as_ref(), name.to_string()),
                Member::Unnamed(_) => return None,
            },
            _ => return None,
        };
        // Quasar's `owner()` is the program that owns the account.
        if self.facts.quasar && member == "owner" {
            return None;
        }
        let place = self.place(receiver)?;
        let kind = self.token_kind(&place)?;
        let read = token_read(kind, &self.view(&place), &member)?;
        // Quasar's `mint()` lends the address.
        let lent = self.facts.quasar && member == "mint";
        match (lent, deref) {
            (true, true) | (false, false) => Some(read),
            (true, false) => Some(parse_quote!(&(#read))),
            (false, true) => None,
        }
    }

    /// Anchor's and Quasar's sysvar accounts: `clock.unix_timestamp`,
    /// `rent.minimum_balance(n)` and a copy, `clock.to_owned()`, read the
    /// sysvar itself.
    pub(super) fn sysvar_member(&mut self, expr: &Expr) -> Option<Expr> {
        let context = self.context?;
        match expr {
            Expr::Field(field) => {
                let Member::Named(member) = &field.member else {
                    return None;
                };
                let account = self.account(&field.base)?;
                let clock = context.sysvars.get(&account)? == "Clock"
                    && CLOCK.contains(&member.to_string().as_str());
                clock.then(|| parse_quote!(Clock::get()?.#member))
            }
            // A copy of the sysvar the account holds, which Quasar's
            // `Sysvar<T>` and Anchor's deref to: the sysvar itself.
            Expr::MethodCall(call)
                if call.args.is_empty()
                    && matches!(call.method.to_string().as_str(), "to_owned" | "clone") =>
            {
                let account = self.account(&call.receiver)?;
                let sysvar = context.sysvars.get(&account)?;
                matches!(sysvar.as_str(), "Clock" | "Rent").then(|| {
                    let sysvar = format_ident!("{sysvar}");
                    parse_quote!(#sysvar::get()?)
                })
            }
            Expr::MethodCall(call) if call.method == "minimum_balance" && call.args.len() == 1 => {
                let account = self.account(&call.receiver)?;
                if context.sysvars.get(&account)? != "Rent" {
                    return None;
                }
                let mut size = call.args[0].clone();
                self.visit_expr_mut(&mut size);
                Some(parse_quote!(Rent::get()?.minimum_balance(#size)))
            }
            _ => None,
        }
    }

    /// A local's value, when `expr` names one bound in scope, else `expr`.
    fn resolved(&self, expr: &Expr, used: &mut Vec<String>) -> Expr {
        if let Expr::Path(p) = expr {
            if let Some(ident) = p.path.get_ident() {
                let name = ident.to_string();
                if let Some(value) = self.lets.get(&name) {
                    used.push(name);
                    return value.clone();
                }
            }
        }
        expr.clone()
    }

    /// The account whose seeds a Quasar signer stands for, and whether
    /// they are the seeds the context declares for certain:
    /// `escrow.signer()` builds them from the account, `S::seeds(..)` from
    /// the values it is given.
    fn quasar_signer(&self, expr: &Expr, used: &mut Vec<String>) -> Option<(String, bool)> {
        let expr = self.resolved(peeled(expr), used);
        match &expr {
            Expr::MethodCall(m) if m.method == "signer" && m.args.is_empty() => {
                match self.place(&m.receiver)? {
                    Place::Field(field) => Some((field, true)),
                    Place::Local(..) | Place::Bound(..) => None,
                }
            }
            Expr::MethodCall(m) if m.method == "with_bump" && m.args.len() == 1 => self
                .quasar_signer(&m.receiver, used)
                .map(|(field, _)| (field, false)),
            Expr::Call(call) => {
                let Expr::Path(func) = call.func.as_ref() else {
                    return None;
                };
                match segments(&func.path).as_slice() {
                    [.., seeds, method] if method == "seeds" => self
                        .context?
                        .pdas
                        .get(seeds)
                        .map(|field| (field.clone(), false)),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// An Anchor helper on the accounts struct that builds a
    /// `CpiContext`, written out where it is called.
    fn cpi_helper(&mut self, call: &syn::ExprMethodCall) -> Option<Expr> {
        let context = self.context?;
        if !call.args.is_empty() {
            return None;
        }
        let accounts = self.accounts();
        if text(&call.receiver) != text(&accounts) {
            return None;
        }
        let mut built = self
            .facts
            .cpi_helpers
            .get(&(context.name.clone(), call.method.to_string()))?
            .clone();
        Rebase(accounts).visit_expr_mut(&mut built);
        self.visit_expr_mut(&mut built);
        Some(built)
    }

    /// `ctx.accounts.into()`, through the crate's `From` impl that builds
    /// the `CpiContext` of `want`, the accounts struct the call takes.
    fn cpi_from(&mut self, call: &syn::ExprMethodCall, want: &str) -> Option<Expr> {
        let context = self.context?;
        let accounts = self.accounts();
        if !call.args.is_empty() || text(peeled(&call.receiver)) != text(&accounts) {
            return None;
        }
        let mut built = self
            .facts
            .cpi_froms
            .get(&(context.name.clone(), want.to_owned()))?
            .clone();
        Rebase(accounts).visit_expr_mut(&mut built);
        self.visit_expr_mut(&mut built);
        Some(built)
    }

    /// The program, accounts and signer seeds an Anchor `CpiContext`
    /// holds, through the locals it was built in. `want` is the accounts
    /// struct the call takes, which picks the `From` impl `.into()` uses.
    fn cpi_parts(
        &mut self,
        expr: &Expr,
        want: Option<&str>,
        used: &mut Vec<String>,
    ) -> Option<Parts> {
        let expr = self.resolved(unparen(expr), used);
        match &expr {
            Expr::MethodCall(m) if m.method == "with_signer" && m.args.len() == 1 => {
                let mut parts = self.cpi_parts(&m.receiver, want, used)?;
                parts.seeds = Some(m.args[0].clone());
                Some(parts)
            }
            Expr::MethodCall(m) if m.method == "into" => {
                let built = self.cpi_from(m, want?)?;
                self.cpi_parts(&built, want, used)
            }
            Expr::MethodCall(m) => {
                let built = self.cpi_helper(m)?;
                self.cpi_parts(&built, want, used)
            }
            Expr::Call(call) => {
                let Expr::Path(func) = call.func.as_ref() else {
                    return None;
                };
                let signed = match segments(&func.path).as_slice() {
                    [.., c, n] if c == "CpiContext" && n == "new" => false,
                    [.., c, n] if c == "CpiContext" && n == "new_with_signer" => true,
                    _ => return None,
                };
                let args: Vec<&Expr> = call.args.iter().collect();
                if args.len() != if signed { 3 } else { 2 } {
                    return None;
                }
                let program = self.resolved(args[0], used);
                let Expr::Struct(accounts) = self.resolved(peeled(args[1]), used) else {
                    return None;
                };
                Some(Parts {
                    program,
                    accounts,
                    seeds: signed.then(|| args[2].clone()),
                })
            }
            _ => None,
        }
    }

    /// A token program account and the program it stands for. Anchor
    /// names the program of a `CpiContext` by its account or, since 1.0,
    /// by its key: `token_program.key()`, rewritten `*token_program.key()`.
    fn token_program(&self, expr: &Expr) -> Option<(Place, Route)> {
        let mut inner = expr;
        loop {
            match inner {
                Expr::Reference(r) => inner = &r.expr,
                Expr::Paren(p) => inner = &p.expr,
                Expr::Unary(u) if matches!(u.op, UnOp::Deref(_)) => inner = &u.expr,
                Expr::MethodCall(m)
                    if m.args.is_empty()
                        && matches!(m.method.to_string().as_str(), "key" | "address") =>
                {
                    inner = &m.receiver
                }
                _ => break,
            }
        }
        let place = self.place(inner)?;
        match self.token_kind(&place)? {
            TokenField::Program(route) => Some((place, route)),
            _ => None,
        }
    }

    /// The call at `expr`, rewritten, once its parts are.
    pub(super) fn call(&mut self, expr: &Expr) -> Option<Expr> {
        match expr {
            Expr::MethodCall(invoke) if self.facts.quasar => self.quasar_call(invoke),
            Expr::Call(call) if !self.facts.quasar => self.anchor_call(call),
            _ => None,
        }
    }

    /// Quasar's `system_program.transfer(from, to, n)` and
    /// `token::transfer(program, from, to, authority, n)`, sent with
    /// `.invoke()` or `.invoke_signed(&signer)`.
    fn quasar_call(&mut self, invoke: &syn::ExprMethodCall) -> Option<Expr> {
        let signer = match (invoke.method.to_string().as_str(), invoke.args.len()) {
            ("invoke", 0) => None,
            ("invoke_signed", 1) => Some(invoke.args[0].clone()),
            _ => return None,
        };
        let call = match invoke.receiver.as_ref() {
            Expr::MethodCall(transfer)
                if transfer.method == "transfer" && transfer.args.len() == 3 =>
            {
                let Some(Place::Field(program)) = self.place(&transfer.receiver) else {
                    return None;
                };
                if !self.context?.systems.contains(&program) {
                    return None;
                }
                Call {
                    path: parse_quote!(hopper::system::Transfer),
                    roles: vec![
                        ("from", transfer.args[0].clone()),
                        ("to", transfer.args[1].clone()),
                    ],
                    values: vec![("lamports", transfer.args[2].clone())],
                    authority: Some("from"),
                    route: None,
                    program: None,
                    checked: None,
                    what: "the System transfer".to_owned(),
                }
            }
            Expr::Call(call) => {
                let Expr::Path(func) = call.func.as_ref() else {
                    return None;
                };
                let names = segments(&func.path);
                let [.., module, name] = names.as_slice() else {
                    return None;
                };
                if module != "token" || (names.len() == 2 && self.facts.modules.contains(module)) {
                    return None;
                }
                let what = format!("`{}`", show(&func.path));
                let Some(instruction) = INSTRUCTIONS
                    .iter()
                    .find(|i| i.name == name.as_str() && i.quasar.is_some())
                else {
                    self.note(format!("{what} is left as written. Hopper builds a token call from `hopper::token`'s instruction structs: see docs/TOKEN_2022_GUIDE.md"));
                    return None;
                };
                let order = instruction.quasar.unwrap_or_default();
                let args: Vec<Expr> = call.args.iter().cloned().collect();
                if args.len() != 1 + order.len() + instruction.values.len() {
                    return None;
                }
                let Some((program, route)) = self.token_program(&args[0]) else {
                    self.note(format!("{what} is left as written: its program, `{}`, is not a token program field of the context", show(&args[0])));
                    return None;
                };
                Call {
                    path: {
                        let builder = format_ident!("{}", instruction.builder);
                        parse_quote!(hopper::token::#builder)
                    },
                    roles: order
                        .iter()
                        .copied()
                        .zip(args[1..].iter().cloned())
                        .collect(),
                    values: instruction
                        .values
                        .iter()
                        .copied()
                        .zip(args[1 + order.len()..].iter().cloned())
                        .collect(),
                    authority: instruction.authority,
                    route: Some(route),
                    program: Some(program),
                    checked: instruction.checked,
                    what,
                }
            }
            _ => return None,
        };
        self.context?;
        let mut used = Vec::new();
        let sign = match &signer {
            None => Sign::No,
            Some(value) => match self.quasar_signer(value, &mut used) {
                Some((field, declared)) => Sign::As(field, declared),
                None => {
                    let what = call.what.clone();
                    self.note(format!("{what} is left as written: the translator did not find the account its signer seeds belong to. Hopper signs with `ctx.sign_as_<account>(..)`, for an account whose seeds the context declares"));
                    return None;
                }
            },
        };
        let built = self.send(call, sign)?;
        self.consumed.extend(used);
        if let Some(value) = &signer {
            self.consumed.extend(words(value));
        }
        Some(built)
    }

    /// Anchor's `system_program::transfer(ctx, n)` and
    /// `token::transfer(ctx, n)`, with the `CpiContext` written in place
    /// or in locals before it.
    fn anchor_call(&mut self, call: &syn::ExprCall) -> Option<Expr> {
        let Expr::Path(func) = call.func.as_ref() else {
            return None;
        };
        let names = segments(&func.path);
        let name = names.last()?.clone();
        let module = match names.len() {
            1 => self.facts.imported.get(&name)?.clone(),
            // A module of the crate's own is not Anchor's.
            2 if self.facts.modules.contains(&names[0]) => return None,
            n => names[n - 2].clone(),
        };
        let route = match module.as_str() {
            "system_program" => None,
            "token" => Some(Route::Legacy),
            "token_interface" | "token_2022" => Some(Route::Either),
            _ => return None,
        };
        let first = call.args.first()?;
        let found = INSTRUCTIONS.iter().find(|i| i.name == name);
        // The accounts struct the call takes, by Anchor's name, which is
        // the name of Hopper's builder.
        let want = match route {
            None => (name == "transfer").then_some("Transfer"),
            Some(_) => found.map(|i| i.builder),
        };
        let mut used = Vec::new();
        let parts = match self.context {
            Some(_) => self.cpi_parts(first, want, &mut used),
            None => None,
        };
        let helper = match (unparen(first), self.context) {
            (Expr::MethodCall(m), _) if m.method == "into" && m.args.is_empty() => true,
            (Expr::MethodCall(m), Some(context)) => self
                .facts
                .cpi_helpers
                .contains_key(&(context.name.clone(), m.method.to_string())),
            _ => false,
        };
        let built = words(&self.resolved(unparen(first), &mut Vec::new())).contains("CpiContext");
        // A call the translator knows takes a `CpiContext`. Any other is
        // one only when it is given one.
        if parts.is_none() && !helper && !built && want.is_none() {
            return None;
        }
        let what = format!("`{}`", show(&func.path));
        let instruction = match route {
            None if name == "transfer" => None,
            None => {
                self.note(format!("{what} is left as written. Hopper's System calls are in `hopper::system`: see docs/WRITING_HOPPER_PROGRAMS.md"));
                return None;
            }
            Some(_) => match found {
                Some(instruction) => Some(instruction),
                None => {
                    self.note(format!("{what} is left as written. Hopper builds a token call from `hopper::token`'s instruction structs: see docs/TOKEN_2022_GUIDE.md"));
                    return None;
                }
            },
        };
        if self.context.is_none() {
            self.note(format!("{what} is left as written: it is outside a handler, where the translator cannot follow its accounts"));
            return None;
        }
        let Some(parts) = parts else {
            self.note(format!("{what} is left as written: the translator did not find the `CpiContext` it is given. Hopper builds the call from the instruction's struct and sends it with `.invoke()`"));
            return None;
        };
        let (builder, accounts, values, authority, checked) = match instruction {
            None => (
                "Transfer",
                &[("from", "from"), ("to", "to")][..],
                &["lamports"][..],
                Some("from"),
                None,
            ),
            Some(i) => (i.builder, i.accounts, i.values, i.authority, i.checked),
        };
        let given = parts.accounts.path.segments.last()?.ident.to_string();
        if given != builder {
            self.note(format!("{what} is left as written: it is given `{given}`, where the translator expected `{builder}`"));
            return None;
        }
        let mut roles = Vec::new();
        for (hopper, anchor) in accounts {
            let found = parts.accounts.fields.iter().find_map(|f| match &f.member {
                Member::Named(m) if m == anchor => Some(f.expr.clone()),
                _ => None,
            });
            let Some(found) = found else {
                self.note(format!(
                    "{what} is left as written: its `{builder}` has no `{anchor}`"
                ));
                return None;
            };
            roles.push((*hopper, found));
        }
        let given: Vec<Expr> = call.args.iter().skip(1).cloned().collect();
        if given.len() != values.len() {
            self.note(format!("{what} is left as written: it is given {} values after its `CpiContext`, where `{builder}` takes {}", given.len(), values.len()));
            return None;
        }
        let (route, program) = match route {
            None => (None, None),
            Some(Route::Legacy) => (Some(Route::Legacy), None),
            Some(_) => match self.token_program(&parts.program) {
                Some((place, route)) => (Some(route), Some(place)),
                None => {
                    self.note(format!("{what} is left as written: its program, `{}`, is not a token program field of the context", show(&parts.program)));
                    return None;
                }
            },
        };
        let path: syn::Path = match instruction {
            None => parse_quote!(hopper::system::Transfer),
            Some(_) => {
                let builder = format_ident!("{builder}");
                parse_quote!(hopper::token::#builder)
            }
        };
        let call = Call {
            path,
            roles,
            values: values.iter().copied().zip(given).collect(),
            authority,
            route,
            program,
            checked,
            what: if instruction.is_none() {
                "the System transfer".to_owned()
            } else {
                what
            },
        };
        let sign = match &parts.seeds {
            Some(seeds) => Sign::Authority(Box::new(seeds.clone())),
            None => Sign::No,
        };
        let built = self.send(call, sign)?;
        self.consumed.extend(used);
        if let Some(seeds) = &parts.seeds {
            self.consumed.extend(words(seeds));
        }
        Some(built)
    }

    /// Builds the call, signed through `sign_as_<account>` when it signs.
    fn send(&mut self, call: Call, sign: Sign) -> Option<Expr> {
        let context = self.context?;
        let what = call.what.clone();
        let mut places = Vec::new();
        for (role, expr) in &call.roles {
            match self.place(expr) {
                Some(place) => places.push((*role, place)),
                None => {
                    self.note(format!("{what} is left as written: its `{role}`, `{}`, is not an account the translator could follow to the context", show(expr)));
                    return None;
                }
            }
        }
        let authority = call
            .authority
            .and_then(|a| places.iter().find(|(role, _)| *role == a))
            .and_then(|(_, place)| match place {
                Place::Field(field) => Some(field.clone()),
                Place::Local(..) | Place::Bound(..) => None,
            });
        // Seeds the call passes, for an authority whose seeds the context
        // does not declare.
        let mut passed = None;
        let signer = match sign {
            Sign::No => None,
            Sign::Authority(seeds) => match &authority {
                Some(field) if context.signs.contains(field) => Some((field.clone(), false)),
                _ => {
                    passed = Some(*seeds);
                    None
                }
            },
            Sign::As(field, declared) => {
                if authority.as_deref() != Some(field.as_str()) {
                    self.note(format!("{what} is left as written: it signs with the seeds of `{field}`, which does not authorize the call"));
                    return None;
                }
                Some((field, declared))
            }
        };
        if let Some((field, _)) = &signer {
            if !context.signs.contains(field) {
                self.note(format!("{what} is left as written: it signs as `{field}`, and the context declares no seeds on `{field}` to sign with. Declare them, `seeds = [..], bump`, and sign with `ctx.sign_as_{field}(..)`"));
                return None;
            }
        }
        let system = call.route.is_none();
        let mut release = None;
        for (role, place) in &places {
            let field = match place {
                Place::Field(field) => field,
                Place::Bound(local, field) if context.held.contains_key(field) => {
                    self.note(format!("{what} is left as written: it passes `{local}`, the optional `{field}`, which the context holds as this program's layout, and a call refuses an account its caller holds"));
                    return None;
                }
                Place::Local(..) | Place::Bound(..) => continue,
            };
            if !context.held.contains_key(field) {
                continue;
            }
            let signs =
                signer.as_ref().is_some_and(|(s, _)| s == field) && Some(*role) == call.authority;
            if signs && !system {
                continue;
            }
            if system && *role == "to" && signer.is_none() {
                release = Some(field.clone());
                continue;
            }
            self.note(format!("{what} is left as written: it passes `{field}`, which the context holds as this program's layout, as `{role}`, and a call refuses an account its caller holds. Write the fields first, then pass `{field}.release()`"));
            return None;
        }
        let args: Vec<syn::Ident> = match &signer {
            Some((field, _)) if context.args > 0 => match &self.params {
                Some(params) if params.len() >= context.args => params[..context.args].to_vec(),
                _ => {
                    self.note(format!("{what} is left as written: `sign_as_{field}` takes the context's instruction arguments first, and the translator could not tell which values they are here"));
                    return None;
                }
            },
            _ => Vec::new(),
        };
        let ctx = match (&signer, &self.root) {
            (None, _) => None,
            (Some(_), Root::Ctx(ctx)) => Some(format_ident!("{ctx}")),
            (Some((field, _)), _) => {
                self.note(format!("{what} is left as written: it signs as `{field}`, which takes the bound context"));
                return None;
            }
        };
        let exclusive = signer
            .as_ref()
            .is_some_and(|(field, _)| context.exclusive.contains(field));
        // Names the built call binds, clear of every name it reads.
        let mut taken = BTreeSet::new();
        for (_, expr) in call.roles.iter().chain(call.values.iter()) {
            taken.extend(words(expr));
        }
        taken.extend(args.iter().map(ToString::to_string));
        let mut binds: Vec<Stmt> = Vec::new();
        // The seeds the call passes, as Hopper's signers, bound before it.
        let passed = match &passed {
            Some(seeds) => match self.passed_signers(seeds, &mut taken, &mut binds) {
                Some(signers) => Some(signers),
                None => {
                    self.note(format!("{what} is left as written: it signs with `{}`, which the translator could not read as lists of seeds, and the context declares no seeds on its authority. Declare them, `seeds = [..], bump`, and the call signs with `ctx.sign_as_<account>(..)`", show(seeds)));
                    return None;
                }
            },
            None => None,
        };
        if let Some(checked) = call.checked {
            self.deprecated = true;
            self.notes.features.insert(LEGACY);
            let builder = call
                .path
                .segments
                .last()
                .map(|s| s.ident.to_string())
                .unwrap_or_default();
            let fee = if builder == "Transfer" {
                ", and Token-2022 refuses the plain transfer for a mint with a transfer fee"
            } else {
                ""
            };
            self.note(format!("{what} became `hopper::token::{builder}`, which Hopper keeps behind the `{LEGACY}` feature: the port's Cargo.toml turns it on. `{checked}` also checks the mint and its decimals{fee}"));
        }
        if let Some((field, false)) = &signer {
            self.note(format!("{what} signs with the seeds declared on `{field}` and the bump found at bind. Check they are the seeds the original passed"));
        }
        if passed.is_some() {
            self.note(format!("{what} signs with the seeds it is given, as `hopper::cpi::Signer`s. Where the context declares the signing account's seeds, `seeds = [..], bump`, the bump is found once, at bind, and the call signs with `ctx.sign_as_<account>(..)`"));
        }
        if release.is_some() {
            self.note(RELEASED);
        }
        if exclusive {
            self.lends = true;
        }
        let authority_param =
            exclusive.then(|| fresh(call.authority.unwrap_or("authority"), &mut taken));
        let signers = fresh("signers", &mut taken);
        // `from: from` is written `from`.
        let field_of = |name: &syn::Ident, value: &Expr| -> TokenStream {
            if matches!(value, Expr::Path(p) if p.qself.is_none() && p.path.is_ident(name)) {
                quote!(#name)
            } else {
                quote!(#name: #value)
            }
        };
        let mut fields: Vec<TokenStream> = Vec::new();
        for (role, place) in &places {
            let name = format_ident!("{role}");
            let value: Expr = match (&authority_param, place) {
                (Some(param), Place::Field(field))
                    if Some(*role) == call.authority
                        && signer.as_ref().is_some_and(|(s, _)| s == field) =>
                {
                    parse_quote!(#param)
                }
                _ => {
                    let view: Expr = match place {
                        Place::Field(field) if release.as_deref() == Some(field.as_str()) => {
                            let accounts = self.accounts();
                            let field = format_ident!("{field}");
                            parse_quote!(#accounts.#field.release())
                        }
                        _ => self.view(place),
                    };
                    if exclusive {
                        let local = fresh(role, &mut taken);
                        binds.push(parse_quote!(let #local = #view;));
                        parse_quote!(#local)
                    } else {
                        view
                    }
                }
            };
            fields.push(field_of(&name, &value));
        }
        for (name, value) in &call.values {
            let ident = format_ident!("{name}");
            let value: Expr = if exclusive || self.touches(value) {
                let local = fresh(name, &mut taken);
                binds.push(parse_quote!(let #local = #value;));
                parse_quote!(#local)
            } else {
                value.clone()
            };
            // The builder borrows what the original passed by value:
            // `Some(x)` lends `Some(&x)`, any other value `.as_ref()`.
            if LENT.contains(name) {
                let some = match unparen(&value) {
                    Expr::Call(call) if call.args.len() == 1 => matches!(
                        call.func.as_ref(),
                        Expr::Path(p) if p.qself.is_none() && p.path.is_ident("Some")
                    )
                    .then(|| call.args[0].clone()),
                    _ => None,
                };
                let lent: Expr = match some {
                    Some(inner) => parse_quote!(Some(&#inner)),
                    None if matches!(unparen(&value), Expr::Path(p) if p.path.is_ident("None")) => {
                        value.clone()
                    }
                    None => {
                        let value = enclosed(&value);
                        parse_quote!(#value.as_ref())
                    }
                };
                fields.push(quote!(#ident: #lent));
                continue;
            }
            fields.push(field_of(&ident, &value));
        }
        let program: Option<Expr> = match (call.route, &call.program) {
            (Some(Route::Token2022), _) => {
                Some(parse_quote!(hopper::token::TokenProgram::Token2022))
            }
            (Some(Route::Either), Some(place)) => {
                let view = self.view(place);
                let program: Expr =
                    parse_quote!(hopper::token::TokenProgram::from_program_account(#view)?);
                Some(if exclusive {
                    let local = fresh("program", &mut taken);
                    binds.push(parse_quote!(let #local = #program;));
                    parse_quote!(#local)
                } else {
                    program
                })
            }
            (Some(Route::Either), None) => return None,
            _ => None,
        };
        let path = &call.path;
        let built: Expr = parse_quote!(#path { #(#fields),* });
        let given: Expr = match (&signer, &passed) {
            (Some(_), _) => parse_quote!(#signers),
            (None, Some(passed)) => passed.clone(),
            (None, None) => parse_quote!(&[]),
        };
        let invoked: Expr = match &program {
            Some(program) => parse_quote!(#built.invoke_on(#program, &[], #given)),
            None if signer.is_some() || passed.is_some() => {
                parse_quote!(#built.invoke_signed(#given))
            }
            None => parse_quote!(#built.invoke()),
        };
        let out: Expr = match (&signer, ctx) {
            (Some((field, _)), Some(ctx)) => {
                let sign = format_ident!("sign_as_{field}");
                match &authority_param {
                    Some(param) => {
                        parse_quote!(#ctx.#sign(#(#args,)* |#param, _, #signers| #invoked))
                    }
                    None => parse_quote!(#ctx.#sign(#(#args,)* |#signers| #invoked)),
                }
            }
            _ => invoked,
        };
        if binds.is_empty() {
            return Some(out);
        }
        Some(parse_quote!({
            #(#binds)*
            #out
        }))
    }

    /// Anchor's signer seeds, `&[&[seed, ..], ..]`, as the signers a
    /// Hopper call takes: each list of seeds becomes a `[Seed; N]` bound
    /// before the call, and the call takes `&[Signer::from(&list), ..]`.
    /// A list the body bound is read by index, which reads an array and a
    /// slice alike. A list written in place is bound with its type first,
    /// so each seed is a slice and what it borrows lives as long as the
    /// binding.
    fn passed_signers(
        &self,
        seeds: &Expr,
        taken: &mut BTreeSet<String>,
        binds: &mut Vec<Stmt>,
    ) -> Option<Expr> {
        let outer = self.resolved(list(seeds), &mut Vec::new());
        taken.extend(words(seeds));
        taken.extend(words(&outer));
        let Expr::Array(lists) = list(&outer) else {
            return None;
        };
        if lists.elems.is_empty() {
            return None;
        }
        let mut made = Vec::new();
        for each in &lists.elems {
            let seeds = fresh("signer_seeds", taken);
            match list(each) {
                Expr::Path(p) => {
                    let local = p.path.get_ident()?;
                    let value = self.lets.get(&local.to_string())?;
                    let Expr::Array(items) = list(value) else {
                        return None;
                    };
                    taken.extend(words(value));
                    let at = (0..items.elems.len()).map(syn::Index::from);
                    binds.push(parse_quote!(
                        let #seeds = [#(hopper::cpi::Seed::from(#local[#at])),*];
                    ));
                }
                Expr::Array(items) => {
                    let count = proc_macro2::Literal::usize_unsuffixed(items.elems.len());
                    let written = fresh("seeds", taken);
                    let elems = &items.elems;
                    binds.push(parse_quote!(let #written: [&[u8]; #count] = [#elems];));
                    binds.push(parse_quote!(
                        let #seeds = #written.map(hopper::cpi::Seed::from);
                    ));
                }
                _ => return None,
            }
            made.push(seeds);
        }
        Some(parse_quote!(&[#(hopper::cpi::Signer::from(&#made)),*]))
    }

    /// Drops the `let`s a rewritten call no longer reads, and what only
    /// they read, when nothing else names them and dropping them skips
    /// nothing that could fail.
    pub(super) fn prune(&mut self, block: &mut syn::Block) {
        loop {
            let mut dropped = None;
            for at in (0..block.stmts.len()).rev() {
                let Some((name, value)) = simple_let(&block.stmts[at]) else {
                    continue;
                };
                if !self.consumed.contains(&name) || !pure(value) {
                    continue;
                }
                let named = block
                    .stmts
                    .iter()
                    .enumerate()
                    .any(|(other, stmt)| other != at && mentions(stmt, &name));
                if !named {
                    dropped = Some((at, words(value)));
                    break;
                }
            }
            let Some((at, read)) = dropped else { break };
            block.stmts.remove(at);
            self.consumed.extend(read);
        }
    }
}
