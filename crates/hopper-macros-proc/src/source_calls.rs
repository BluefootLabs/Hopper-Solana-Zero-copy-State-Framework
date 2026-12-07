//! Host-only description of candidate CPI sites in an unexpanded program module.
//! Rust name resolution, external helpers and macro expansion are outside this view.

use proc_macro2::{TokenStream, TokenTree};
use quote::ToTokens;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use syn::visit::{self, Visit};
use syn::{Block, Expr, FnArg, Item, ItemFn, Member, Pat, Stmt, Type};

mod conditions;
mod imports;
mod raw;

fn spelling(node: &impl ToTokens) -> String {
    crate::names::plain_text(&node.to_token_stream().to_string())
}

// Order comes from the builders' emitted instruction metas, independent of
// field order in the user's struct literal. InitializeAccount3 encodes owner
// in instruction data. The owner of a newly created account is data too.
// Each tuple is (builder field, writable, CPI signer).
type WireRoles = &'static [(&'static str, bool, bool)];
fn builder_shape(builder: &str) -> Option<(WireRoles, &'static [&'static str])> {
    match builder {
        "TransferChecked" => Some((
            &[
                ("from", true, false),
                ("mint", false, false),
                ("to", true, false),
                ("authority", false, true),
            ],
            &["amount", "decimals"],
        )),
        "CloseAccount" => Some((
            &[
                ("account", true, false),
                ("destination", true, false),
                ("authority", false, true),
            ],
            &[],
        )),
        "InitializeAccount3" => Some((
            &[("account", true, false), ("mint", false, false)],
            &["owner"],
        )),
        "CreateAccount" => Some((
            &[("from", true, true), ("to", true, true)],
            &["lamports", "space", "owner"],
        )),
        _ => None,
    }
}

#[derive(Clone, Default)]
enum Origin {
    Context,
    Accounts,
    Role(String),
    #[default]
    Unknown,
}

#[derive(Clone, Default)]
struct Binding {
    origin: Origin,
    selection: Option<conditions::Selection>,
    raw_array: Option<raw::AccountArray>,
    // Source spellings only. These are never evaluated as Rust or PDA bytes.
    evidence: Vec<Value>,
    evidence_truncated: bool,
}

type Env = BTreeMap<String, Binding>;

fn origin(expr: &Expr, env: &Env) -> Origin {
    match expr {
        Expr::Path(p) => p
            .path
            .get_ident()
            .and_then(|n| env.get(&crate::names::plain(n)))
            .map(|b| b.origin.clone())
            .unwrap_or_default(),
        Expr::Reference(r) => origin(&r.expr, env),
        Expr::Paren(p) => origin(&p.expr, env),
        Expr::Group(g) => origin(&g.expr, env),
        Expr::Unary(u) if matches!(u.op, syn::UnOp::Deref(_)) => origin(&u.expr, env),
        Expr::Field(f) => match (&f.member, origin(&f.base, env)) {
            (Member::Named(n), Origin::Context) if n == "accounts" => Origin::Accounts,
            (Member::Named(n), Origin::Accounts) => Origin::Role(crate::names::plain(n)),
            _ => Origin::Unknown,
        },
        Expr::MethodCall(m)
            if m.args.is_empty()
                && matches!(
                    m.method.to_string().as_str(),
                    "as_account" | "address" | "key" | "as_array"
                ) =>
        {
            match origin(&m.receiver, env) {
                role @ Origin::Role(_) => role,
                _ => Origin::Unknown,
            }
        }
        _ => Origin::Unknown,
    }
}

// Token inspection here is *only* for displaying the local definitions whose
// names occur in a signer argument, including names inside seeds! tokens.
fn binding(name: &str, value: &Expr, env: &Env) -> Binding {
    // A signer expression can reference a diamond-shaped graph of locals.
    // Bound both traversal and distinct preserved definitions in each result.
    fn references(
        tokens: TokenStream,
        env: &Env,
        found: &mut Vec<Value>,
        budget: &mut usize,
        truncated: &mut bool,
    ) {
        for token in tokens {
            if *budget == 0 || found.len() >= 32 {
                *truncated = true;
                return;
            }
            *budget -= 1;
            match token {
                TokenTree::Ident(id) => {
                    if let Some(b) = env.get(&crate::names::plain(&id)) {
                        *truncated |= b.evidence_truncated;
                        for row in &b.evidence {
                            if found.len() >= 32 {
                                *truncated = true;
                                return;
                            }
                            if !found.contains(row) {
                                found.push(row.clone());
                            }
                        }
                    }
                }
                TokenTree::Group(group) => {
                    references(group.stream(), env, found, budget, truncated)
                }
                _ => {}
            }
        }
    }
    let mut evidence = Vec::new();
    let mut evidence_truncated = false;
    let mut budget = 512;
    references(
        value.to_token_stream(),
        env,
        &mut evidence,
        &mut budget,
        &mut evidence_truncated,
    );
    let mut expression = spelling(value);
    if let Some((end, _)) = expression.char_indices().nth(512) {
        expression.truncate(end);
        evidence_truncated = true;
    }
    evidence.push(json!({"name":name,"expression":expression}));
    Binding {
        origin: origin(value, env),
        selection: None,
        raw_array: raw::account_array(value, env),
        evidence,
        evidence_truncated,
    }
}

fn shadow_pattern(pat: &Pat, env: &mut Env) {
    struct Shadow<'a>(&'a mut Env);
    impl<'ast> Visit<'ast> for Shadow<'_> {
        fn visit_pat_ident(&mut self, p: &'ast syn::PatIdent) {
            self.0
                .insert(crate::names::plain(&p.ident), Binding::default());
            visit::visit_pat_ident(self, p);
        }
    }
    Shadow(env).visit_pat(pat);
}

struct Walker<'a> {
    imports: &'a imports::Imports,
    functions: &'a BTreeMap<String, Vec<&'a ItemFn>>,
    env: Env,
    via: Vec<String>,
    guards: Vec<Value>,
    sites: Vec<Value>,
    account_conditions: Vec<Value>,
    unknowns: Vec<Value>,
    // Bound expansion of helpers that recursively call into a branching graph.
    steps: usize,
}

impl<'a> Walker<'a> {
    fn unknown(&mut self, expression: &str, reason: &str) {
        if self.unknowns.len() > 128 {
            return;
        }
        let row =
            json!({"expression":expression,"reason":reason,"via":self.via,"guards":self.guards});
        if !self.unknowns.contains(&row) {
            if self.unknowns.len() == 128 {
                self.unknowns.push(json!({"expression":"handler","reason":"additional unknowns omitted","via":[],"guards":[]}));
            } else {
                self.unknowns.push(row);
            }
        }
    }

    fn helper(&mut self, c: &'a syn::ExprCall) {
        self.visit_expr(&c.func);
        for arg in &c.args {
            self.visit_expr(arg);
        }
        if let Some(mut site) =
            raw::candidate(c, &self.env).filter(|_| !self.imports.shadows_hopper())
        {
            site["via"] = json!(self.via);
            site["guards"] = json!(self.guards);
            self.sites.push(site);
            return;
        }
        let Expr::Path(p) = c.func.as_ref() else {
            self.unknown("indirect call", "unresolved callee");
            return;
        };
        let called = spelling(&p.path);
        let Some([helper]) = self.functions.get(&called).map(Vec::as_slice) else {
            self.unknown(&called, "callee body unavailable or ambiguous");
            return;
        };
        if self.env.contains_key(&called)
            || self.via.contains(&called)
            || self.via.len() >= 12
            || helper.sig.asyncness.is_some()
            || helper.attrs.iter().any(|a| {
                !["doc", "inline", "allow", "warn"]
                    .iter()
                    .any(|name| a.path().is_ident(*name))
            })
            || helper.sig.inputs.len() != c.args.len()
        {
            self.unknown(&called, "helper binding or execution unresolved");
            return;
        }
        let mut params = Env::new();
        for (param, arg) in helper.sig.inputs.iter().zip(&c.args) {
            let FnArg::Typed(param) = param else {
                self.unknown(&called, "receiver outside local helper subset");
                return;
            };
            let Pat::Ident(id) = param.pat.as_ref() else {
                self.unknown(&called, "helper parameter pattern unresolved");
                return;
            };
            if id.by_ref.is_some() || id.mutability.is_some() || id.subpat.is_some() {
                self.unknown(&called, "helper parameter pattern unresolved");
                return;
            }
            params.insert(
                crate::names::plain(&id.ident),
                binding(&crate::names::plain(&id.ident), arg, &self.env),
            );
        }
        let caller = std::mem::replace(&mut self.env, params);
        self.via.push(called);
        self.visit_block(&helper.block);
        self.via.pop();
        self.env = caller;
    }

    /// `lend`, `lend_mut` and the generated `sign_as_<field>` call the
    /// closure they are given once, in line, so its body is part of the
    /// handler. Walks it with the lent account bound to its role and returns
    /// `true`; returns `false` for any other call.
    fn lending(&mut self, m: &'a syn::ExprMethodCall) -> bool {
        let method = m.method.to_string();
        let Some(Expr::Closure(closure)) = m.args.last() else {
            return false;
        };
        // The role the closure's first parameter stands for, when it is the
        // lent account: the receiver of `lend`, or the field `sign_as_`
        // names when its closure also takes the account and the state.
        let lent = match method.as_str() {
            "lend" | "lend_mut" if m.args.len() == 1 => match origin(&m.receiver, &self.env) {
                role @ Origin::Role(_) => Some(role),
                _ => return false,
            },
            name if name.starts_with("sign_as_")
                && matches!(origin(&m.receiver, &self.env), Origin::Context) =>
            {
                (closure.inputs.len() == 3)
                    .then(|| Origin::Role(name["sign_as_".len()..].to_owned()))
            }
            _ => return false,
        };
        for arg in m.args.iter().take(m.args.len() - 1) {
            self.visit_expr(arg);
        }
        let before = self.env.clone();
        for (index, input) in closure.inputs.iter().enumerate() {
            shadow_pattern(input, &mut self.env);
            if let (0, Some(origin), Pat::Ident(id)) = (index, &lent, input) {
                self.env.insert(
                    crate::names::plain(&id.ident),
                    Binding {
                        origin: origin.clone(),
                        ..Binding::default()
                    },
                );
            }
        }
        self.visit_expr(&closure.body);
        self.env = before;
        true
    }

    fn method(&mut self, m: &'a syn::ExprMethodCall) {
        if self.lending(m) {
            return;
        }
        self.visit_expr(&m.receiver);
        for arg in &m.args {
            self.visit_expr(arg);
        }
        let method = m.method.to_string();
        let signed = matches!(method.as_str(), "invoke_signed" | "invoke_signed_strict");
        if !signed && !matches!(method.as_str(), "invoke" | "invoke_strict") {
            self.unknown(&method, "method body unavailable");
            return;
        }
        let Expr::Struct(s) = m.receiver.as_ref() else {
            self.unknown(&method, "receiver is not an inline named builder");
            return;
        };
        let Some((builder, explicit)) = self.imports.builder(&s.path) else {
            self.unknown(
                &spelling(&s.path),
                "builder path outside recognized Hopper imports",
            );
            return;
        };
        let Some((order, data_fields)) = builder_shape(&builder) else {
            self.unknown(&spelling(&s.path), "unrecognized builder");
            return;
        };
        if s.rest.is_some() || m.args.len() != usize::from(signed) {
            self.unknown(&builder, "builder fields or invoke arguments unresolved");
            return;
        }
        let fields: BTreeMap<_, _> = s
            .fields
            .iter()
            .map(|f| (spelling(&f.member), &f.expr))
            .collect();
        if fields.len() != order.len() + data_fields.len()
            || !data_fields.iter().all(|key| fields.contains_key(*key))
        {
            self.unknown(&builder, "builder fields do not match the wire recipe");
            return;
        }
        let mut accounts = Vec::new();
        for &(name, writable, signer) in order {
            let Some(expr) = fields.get(name) else {
                self.unknown(&builder, "incomplete recognized builder fields");
                return;
            };
            let source = match origin(expr, &self.env) {
                Origin::Role(role) => Some(role),
                _ => None,
            };
            accounts.push(json!({"name":name,"source":source,"expression":spelling(*expr),"writable":writable,"signer":signer}));
        }
        let operands: BTreeMap<_, _> = fields
            .iter()
            .filter(|(k, _)| !order.iter().any(|r| r.0 == k.as_str()))
            .map(|(k, v)| (k, spelling(*v)))
            .collect();
        let signer = match m.args.first() {
            Some(arg) => {
                let mut b = binding("argument", arg, &self.env);
                b.evidence.pop();
                json!({"argument":spelling(arg),"bindings":b.evidence,"bindingsTruncated":b.evidence_truncated})
            }
            None => json!({"argument":null,"bindings":[],"bindingsTruncated":false}),
        };
        if !explicit {
            self.unknown(
                &builder,
                "unqualified builder matched by shape with unresolved type identity",
            );
        }
        self.sites
            .push(json!({"builder":builder,"builderPath":spelling(&s.path),"method":method,"roles":accounts,
            "operands":operands,"signer":signer,"guards":self.guards,"via":self.via}));
    }
}

impl<'a> Visit<'a> for Walker<'a> {
    fn visit_block(&mut self, block: &'a Block) {
        let outer = self.env.clone();
        // Block-local items, including uses, can shadow names throughout
        // the block even when written after a call.
        if block.stmts.iter().any(|s| matches!(s, Stmt::Item(_))) {
            self.unknown("block-local item", "local item scope unresolved");
        } else {
            for stmt in &block.stmts {
                self.visit_stmt(stmt);
            }
        }
        self.env = outer;
    }

    fn visit_local(&mut self, local: &'a syn::Local) {
        if let Some(init) = &local.init {
            self.visit_expr(&init.expr);
            if let Some((_, other)) = &init.diverge {
                self.visit_expr(other);
            }
            if let Pat::Ident(id) = &local.pat {
                if id.by_ref.is_none()
                    && id.mutability.is_none()
                    && id.subpat.is_none()
                    && local.attrs.is_empty()
                {
                    let mut local = binding(&crate::names::plain(&id.ident), &init.expr, &self.env);
                    if !self.imports.shadows_hopper() {
                        local.selection = conditions::selected(&init.expr, &self.env);
                    }
                    self.env.insert(crate::names::plain(&id.ident), local);
                    return;
                }
            }
        }
        shadow_pattern(&local.pat, &mut self.env);
    }

    fn visit_macro(&mut self, m: &'a syn::Macro) {
        self.unknown(&spelling(&m.path), "macro expansion unavailable");
    }

    fn visit_expr(&mut self, e: &'a Expr) {
        self.steps += 1;
        if self.steps > 4096 {
            if self.steps == 4097 {
                self.unknown("handler", "analysis budget exhausted");
            }
            return;
        }
        if let Some(choice) =
            conditions::checked(e, &self.env).filter(|_| !self.imports.shadows_hopper())
        {
            self.account_conditions
                .push(json!({"role":choice.role,"condition":choice.condition,
                "guards":self.guards,"via":self.via}));
            // The account and predicate expressions can themselves contain calls.
            if let Expr::Try(t) = e {
                if let Expr::Call(c) = t.expr.as_ref() {
                    for arg in &c.args {
                        self.visit_expr(arg);
                    }
                }
            }
            return;
        }
        match e {
            Expr::Call(c) => self.helper(c),
            Expr::MethodCall(m) => self.method(m),
            Expr::If(i) => {
                self.visit_expr(&i.cond);
                let selection = match i.cond.as_ref() {
                    Expr::Let(p) if !self.imports.shadows_hopper() => {
                        conditions::some_binding(p, &self.env)
                    }
                    _ => None,
                };
                let cond = selection
                    .as_ref()
                    .map_or_else(|| spelling(&i.cond), |(_, choice)| choice.condition.clone());
                self.guards.push(json!({"condition":cond,"branch":"then"}));
                // A pattern can shadow an account alias in the true branch,
                // including an if-let chain. Its bound value is unresolved.
                struct LetNames<'env>(&'env mut Env);
                impl<'ast> Visit<'ast> for LetNames<'_> {
                    fn visit_expr_let(&mut self, e: &'ast syn::ExprLet) {
                        shadow_pattern(&e.pat, self.0);
                    }
                }
                let before = self.env.clone();
                LetNames(&mut self.env).visit_expr(&i.cond);
                if let Some((name, choice)) = selection {
                    self.env.insert(
                        name,
                        Binding {
                            origin: Origin::Role(choice.role),
                            ..Binding::default()
                        },
                    );
                }
                self.visit_block(&i.then_branch);
                self.env = before;
                self.guards.pop();
                if let Some((_, other)) = &i.else_branch {
                    self.guards.push(json!({"condition":cond,"branch":"else"}));
                    self.visit_expr(other);
                    self.guards.pop();
                }
            }
            Expr::ForLoop(_)
            | Expr::Loop(_)
            | Expr::While(_)
            | Expr::Closure(_)
            | Expr::TryBlock(_)
            | Expr::Match(_)
            | Expr::Async(_)
            | Expr::Const(_)
            | Expr::Binary(syn::ExprBinary {
                op: syn::BinOp::And(_) | syn::BinOp::Or(_),
                ..
            }) => self.unknown("control flow", "unevaluated or conditional subtree"),
            _ => visit::visit_expr(self, e),
        }
    }
}

pub(crate) fn analyze(items: &[Item]) -> Value {
    let imports = imports::Imports::collect(items);
    let mut functions = BTreeMap::<String, Vec<&ItemFn>>::new();
    for item in items {
        if let Item::Fn(f) = item {
            functions
                .entry(crate::names::plain(&f.sig.ident))
                .or_default()
                .push(f);
        }
    }
    let mut handlers = Vec::new();
    for item in items {
        let Item::Fn(f) = item else { continue };
        if !f
            .attrs
            .iter()
            .any(|attr| attr.path().is_ident("instruction"))
        {
            continue;
        }
        let mut env = Env::new();
        for (index, param) in f.sig.inputs.iter().enumerate() {
            if let FnArg::Typed(p) = param {
                shadow_pattern(&p.pat, &mut env);
                if index == 0 {
                    let ty = match p.ty.as_ref() {
                        Type::Reference(r) => r.elem.as_ref(),
                        t => t,
                    };
                    if let (Pat::Ident(id), Type::Path(path)) = (p.pat.as_ref(), ty) {
                        if id.mutability.is_none()
                            && path
                                .path
                                .segments
                                .last()
                                .is_some_and(|s| s.ident == "Ctx" || s.ident == "Context")
                        {
                            env.insert(
                                crate::names::plain(&id.ident),
                                Binding {
                                    origin: Origin::Context,
                                    ..Binding::default()
                                },
                            );
                        }
                    }
                }
            }
        }
        let mut w = Walker {
            imports: &imports,
            functions: &functions,
            env,
            via: Vec::new(),
            guards: Vec::new(),
            sites: Vec::new(),
            account_conditions: Vec::new(),
            unknowns: Vec::new(),
            steps: 0,
        };
        w.visit_block(&f.block);
        let mut row =
            json!({"name":crate::names::plain(&f.sig.ident),"sites":w.sites,"unknowns":w.unknowns});
        if let Ok(Some(form)) = crate::key_argument::from_attrs(&f.attrs) {
            row["accountKeyForm"] =
                json!({"argument":crate::names::plain(&form.name),"tag":form.tag});
        }
        let outcomes: Vec<_> = f
            .attrs
            .iter()
            .filter(|attr| attr.path().is_ident("outcome") || attr.path().is_ident("transition"))
            .filter_map(|attr| crate::outcomes::parse_attribute(attr).ok())
            .flatten()
            .map(|rule| rule.description())
            .collect();
        if !outcomes.is_empty() {
            row["outcomes"] = json!(outcomes);
        }
        if let Some(records) = f
            .attrs
            .iter()
            .find(|a| a.path().is_ident("records_mut"))
            .and_then(|a| a.parse_args::<crate::record_borrows::Records>().ok())
        {
            row["recordBorrows"] = records.describe();
        }
        let groups: Vec<_> = f
            .attrs
            .iter()
            .filter(|a| a.path().is_ident("records"))
            .filter_map(|a| a.parse_args::<crate::record_borrows::Records>().ok())
            .map(|g| g.describe_group())
            .collect();
        if !groups.is_empty() {
            row["recordGroups"] = json!(groups);
        }
        if !w.account_conditions.is_empty() {
            row["accountConditions"] = json!(w.account_conditions);
        }
        handlers.push(row);
    }
    let mut groups = handlers
        .iter()
        .filter_map(|h| h.get("recordGroups")?.as_array());
    let wire_namespace = handlers.iter().any(|h| {
        h.get("recordBorrows")
            .into_iter()
            .chain(
                h.get("recordGroups")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten(),
            )
            .any(|g| {
                g["bindings"]
                    .as_array()
                    .is_some_and(|bs| bs.iter().any(|b| b["namespace"].is_object()))
            })
    });
    let key_forms = handlers.iter().any(|h| h.get("accountKeyForm").is_some());
    let schema = if key_forms
        || wire_namespace
        || groups
            .clone()
            .flatten()
            .any(|g| g.get("ownerProgram").is_some())
    {
        // An omitted producer in v3 is an incomplete contract. Spell out local ownership too.
        for group in handlers
            .iter_mut()
            .filter_map(|h| h.get_mut("recordGroups")?.as_array_mut())
            .flatten()
        {
            if group.get("ownerProgram").is_none() {
                group["ownerProgram"] = json!("self");
            }
        }
        if key_forms {
            "hopper.source-calls.v5"
        } else if wire_namespace {
            "hopper.source-calls.v4"
        } else {
            "hopper.source-calls.v3"
        }
    } else if groups.next().is_some() {
        "hopper.source-calls.v2"
    } else {
        "hopper.source-calls.v1"
    };
    let observations: Vec<_> = items
        .iter()
        .filter_map(|item| match item {
            Item::Fn(f) if f.attrs.iter().any(|a| a.path().is_ident("observation")) => {
                Some(crate::names::plain(&f.sig.ident))
            }
            _ => None,
        })
        .collect();
    if observations.is_empty() {
        json!({"schema":schema,"handlers":handlers})
    } else {
        json!({"schema":"hopper.source-calls.v6","handlers":handlers,"observations":observations})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn for_module(text: &str) -> Value {
        let module: syn::ItemMod = syn::parse_str(text).unwrap();
        analyze(&module.content.unwrap().1)
    }

    #[test]
    fn reports_propagated_account_checks_and_skips_unexamined_paths() {
        let report = for_module(
            r#"mod p {
            #[instruction(0)]
            fn authorize(ctx: Ctx<Approval>, need: bool) -> ProgramResult {
                let _ignored = hopper::guards::account_when(ctx.accounts.ignored, need);
                let _deferred = || hopper::guards::account_when(ctx.accounts.deferred, need)?;
                let _caught: Result<(), E> = try { hopper::guards::account_when(ctx.accounts.caught, need)?; };
                if need {
                    let checked = hopper::guards::account_when(ctx.accounts.cosigner, need)?;
                    let next = checked;
                    if let Some(key) = next { use_key(key); }
                }
                Ok(())
            }
        }"#,
        );
        let rules = report["handlers"][0]["accountConditions"]
            .as_array()
            .unwrap();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0]["role"], "cosigner");
        assert_eq!(
            rules[0]["guards"],
            json!([{"condition":"need","branch":"then"}])
        );
    }

    #[test]
    fn follows_local_helper_arguments_and_keeps_wire_order() {
        let report = for_module(
            r#"mod payout {
            fn pay(src: &View, dest: &View, admin: &View, coin: &View) {
                TransferChecked {authority:admin, to:dest, decimals:6,
                    amount:99, from:src, mint:coin}.invoke_strict();
            }
            #[instruction(4)] fn finish(ctx: Ctx<End>, flag: bool) {
                let accounts = &ctx.accounts;
                if flag { pay(accounts.pool.as_account(), accounts.user.as_account(), accounts.s.as_account(), accounts.m.as_account()); }
                else { outsider(); }
            }
        }"#,
        );
        let h = &report["handlers"][0];
        let s = &h["sites"][0];
        assert_eq!(s["via"], json!(["pay"]));
        assert_eq!(s["guards"], json!([{"condition":"flag","branch":"then"}]));
        assert_eq!(
            s["roles"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["source"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["pool", "m", "user", "s"]
        );
        assert!(h["unknowns"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["expression"] == "outsider" && r["guards"][0]["branch"] == "else"));
    }

    /// A CPI written inside `lend`, `lend_mut` or `sign_as_<field>` is a
    /// call site of the handler, with the lent account under its own role.
    /// Any other closure stays unexamined.
    #[test]
    fn a_cpi_inside_a_lending_closure_is_a_call_site_of_the_handler() {
        let report = for_module(
            r#"mod vault {
            #[instruction(0)] fn pay(ctx: Ctx<Pay>, amount: u64) -> ProgramResult {
                let from = ctx.accounts.reserve.as_account();
                let mint = ctx.accounts.mint.as_account();
                let to = ctx.accounts.user.as_account();
                ctx.sign_as_vault(|vault, state, signers| {
                    TransferChecked {from, mint, to, authority: vault,
                        amount, decimals: 6}.invoke_signed(signers)
                })?;
                ctx.accounts.vault.lend(|vault, _| {
                    CloseAccount {account: from, destination: to, authority: vault}.invoke()
                })?;
                ctx.sign_as_drawer(|signers| {
                    CloseAccount {account: from, destination: to,
                        authority: ctx.accounts.drawer.as_account()}.invoke_signed(signers)
                })?;
                let later = |vault| CloseAccount {account: from, destination: to,
                    authority: vault}.invoke();
                other.lend(|vault, _| CloseAccount {account: from, destination: to,
                    authority: vault}.invoke());
                Ok(())
            }
        }"#,
        );
        let h = &report["handlers"][0];
        let sites = h["sites"].as_array().unwrap();
        assert_eq!(
            builders_of(sites),
            ["TransferChecked", "CloseAccount", "CloseAccount"]
        );
        let roles = |site: &Value| -> Vec<String> {
            site["roles"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["source"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(roles(&sites[0]), ["reserve", "mint", "user", "vault"]);
        assert_eq!(roles(&sites[1]), ["reserve", "user", "vault"]);
        assert_eq!(roles(&sites[2]), ["reserve", "user", "drawer"]);
        // Straight-line code: no guard on any of the three.
        assert!(sites.iter().all(|s| s["guards"] == json!([])));
        // The stored closure and the receiver that is not an account of the
        // context are not walked.
        let unknowns = h["unknowns"].as_array().unwrap();
        assert!(unknowns.iter().any(|r| r["expression"] == "control flow"));
        assert!(unknowns.iter().any(|r| r["expression"] == "lend"));
    }

    fn builders_of(sites: &[Value]) -> Vec<&str> {
        sites
            .iter()
            .map(|s| s["builder"].as_str().unwrap())
            .collect()
    }

    #[test]
    fn mutable_shadowing_and_unsupported_code_cannot_invent_a_role_or_call() {
        let report = for_module(
            r#"mod m {
            fn recursive(){recursive();}
            #[instruction(2)] fn finish(ctx: Ctx<Test>) {
                let a = &ctx.accounts;
                { let mut a = other();
                  CloseAccount{account:a.vault, destination:a.user, authority:a.admin}.invoke(); }
                CloseAccount{account:a.vault, destination:a.user, authority:a.admin}.invoke();
                for _ in 0..2 { hidden().invoke(); }
                let recursive = other; recursive();
                fn_ref.invoke(); external!();
                TransferChecked {from:a.vault, mint:a.mint, to:a.user, authority:a.admin, different:12}.invoke();
            }
        }"#,
        );
        let h = &report["handlers"][0];
        assert_eq!(h["sites"].as_array().unwrap().len(), 2);
        assert!(h["sites"][0]["roles"][0]["source"].is_null());
        assert_eq!(h["sites"][1]["roles"][0]["source"], "vault");
        for name in [
            "recursive",
            "control flow",
            "invoke",
            "external",
            "TransferChecked",
        ] {
            assert!(h["unknowns"]
                .as_array()
                .unwrap()
                .iter()
                .any(|u| u["expression"] == name));
        }
    }

    #[test]
    fn conditional_shadowing_and_bounded_signer_provenance() {
        let mut vars = String::from("let v0 = &ctx.accounts.admin;");
        for i in 1..48 {
            vars.push_str(&format!("let v{i} = (v{}, v{});", i - 1, i - 1));
        }
        let source = format!("mod m{{#[instruction(0)] fn f(ctx: Ctx<C>, yes: bool){{
            let a = &ctx.accounts; {vars}
            if let Some(a) = other() {{
                CloseAccount{{account:a.vault, destination:a.user, authority:a.admin}}.invoke();
            }}
            if yes && yes {{
                CloseAccount{{account:a.vault, destination:a.user, authority:a.admin}}.invoke_signed(&v47);
            }}
        }} }}");
        let r = for_module(&source);
        let sites = &r["handlers"][0]["sites"];
        assert!(sites[0]["roles"][0]["source"].is_null());
        assert_eq!(sites[1]["roles"][0]["source"], "vault");
        assert_eq!(sites[1]["guards"][0]["condition"], "yes && yes");
        assert_eq!(sites[1]["signer"]["bindingsTruncated"], true);
        assert!(sites[1]["signer"]["bindings"].as_array().unwrap().len() <= 32);
    }

    /// A handler, an account and an argument spelled raw are reported by
    /// the names the manifest has for them.
    #[test]
    fn a_raw_name_is_reported_plain() {
        let report = for_module(
            "mod p {
            #[instruction(0)]
            fn r#move(ctx: Ctx<Approval>, r#final: bool) -> ProgramResult {
                if r#final {
                    hopper::guards::account_when(ctx.accounts.r#ref, r#final)?;
                }
                Ok(())
            }
        }",
        );
        assert_eq!(report["handlers"][0]["name"], "move");
        let rules = report["handlers"][0]["accountConditions"]
            .as_array()
            .unwrap();
        assert_eq!(rules[0]["role"], "ref");
        assert_eq!(
            rules[0]["guards"],
            json!([{"condition":"final","branch":"then"}])
        );
        assert!(!report.to_string().contains("r#"), "{report}");
    }
}
