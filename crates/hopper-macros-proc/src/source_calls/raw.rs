use super::{origin, spelling, Env, Origin};
use serde_json::{json, Value};
use syn::{Expr, ExprCall, Path};

#[derive(Clone)]
pub(super) struct Meta {
    source: String,
    signer: bool,
    writable: bool,
}

#[derive(Clone)]
pub(super) enum AccountArray {
    Empty,
    Metas(Vec<Meta>),
    Views(Vec<String>),
}

fn path_is(path: &Path, names: &[&str]) -> bool {
    path.segments.len() == names.len()
        && path
            .segments
            .iter()
            .zip(names)
            .all(|(s, n)| s.ident == *n && s.arguments.is_empty())
}

fn strip(expr: &Expr) -> &Expr {
    match expr {
        Expr::Reference(r) if r.mutability.is_none() => strip(&r.expr),
        Expr::Paren(p) => strip(&p.expr),
        Expr::Group(g) => strip(&g.expr),
        e => e,
    }
}

fn role(expr: &Expr, env: &Env) -> Option<String> {
    match origin(expr, env) {
        Origin::Role(name) => Some(name),
        _ => None,
    }
}

fn meta(expr: &Expr, env: &Env) -> Option<Meta> {
    let Expr::Call(call) = expr else { return None };
    let Expr::Path(path) = call.func.as_ref() else {
        return None;
    };
    let method = path.path.segments.last()?.ident.to_string();
    if !path_is(
        &path.path,
        &["hopper", "cpi", "InstructionAccount", &method],
    ) || call.args.len() != 1
    {
        return None;
    }
    let (signer, writable) = match method.as_str() {
        "readonly" => (false, false),
        "writable" => (false, true),
        "readonly_signer" => (true, false),
        "writable_signer" => (true, true),
        _ => return None,
    };
    Some(Meta {
        source: role(call.args.first()?, env)?,
        signer,
        writable,
    })
}

// Resolve array elements at their definition. A later Rust binding can
// shadow an account variable without changing an already constructed meta.
pub(super) fn account_array(expr: &Expr, env: &Env) -> Option<AccountArray> {
    match strip(expr) {
        Expr::Path(path) => env
            .get(&crate::names::plain(path.path.get_ident()?))?
            .raw_array
            .clone(),
        Expr::Array(array) if array.elems.is_empty() => Some(AccountArray::Empty),
        Expr::Array(array) => {
            if let Some(metas) = array
                .elems
                .iter()
                .map(|e| meta(e, env))
                .collect::<Option<_>>()
            {
                Some(AccountArray::Metas(metas))
            } else {
                Some(AccountArray::Views(
                    array
                        .elems
                        .iter()
                        .map(|e| role(e, env))
                        .collect::<Option<_>>()?,
                ))
            }
        }
        _ => None,
    }
}

pub(super) fn candidate(call: &ExprCall, env: &Env) -> Option<Value> {
    let Expr::Path(callee) = call.func.as_ref() else {
        return None;
    };
    if !path_is(&callee.path, &["hopper", "cpi", "invoke"]) || call.args.len() != 2 {
        return None;
    }
    let Expr::Struct(ix) = strip(call.args.first()?) else {
        return None;
    };
    if !path_is(&ix.path, &["hopper", "cpi", "InstructionView"]) || ix.rest.is_some() {
        return None;
    }
    let field = |name| {
        ix.fields
            .iter()
            .find(|f| matches!(&f.member, syn::Member::Named(n) if n == name))
            .map(|f| &f.expr)
    };
    let program = role(field("program_id")?, env)?;
    let accounts = field("accounts")?;
    let views_expr = &call.args[1];
    let metas = match (
        account_array(accounts, env)?,
        account_array(views_expr, env)?,
    ) {
        (AccountArray::Empty, AccountArray::Empty) => Vec::new(),
        (AccountArray::Metas(metas), AccountArray::Views(views))
            if metas.iter().map(|m| &m.source).eq(&views) =>
        {
            metas
        }
        _ => return None,
    };
    let roles: Vec<_> = metas
        .into_iter()
        .enumerate()
        .map(|(i, m)| {
            json!({"name":format!("accounts[{i}]"),"source":m.source,
            "signer":m.signer,"writable":m.writable})
        })
        .collect();
    Some(
        json!({"builder":"InstructionView","builderPath":spelling(&ix.path),"method":"invoke","programSource":program,
        "roles":roles,"operands":{"data":spelling(field("data")?)},"signer":{"argument":null,"bindings":[]}}),
    )
}

#[cfg(test)]
mod tests {
    use super::super::analyze;
    use serde_json::json;

    #[test]
    fn raw_cpi_keeps_captured_roles_and_refuses_mismatched_views() {
        let f: syn::Item = syn::parse_quote! {
            #[instruction(1)] fn pay(ctx: Ctx<Pay>) -> ProgramResult {
                let account = ctx.accounts.seller.as_account();
                let metas = [hopper::cpi::InstructionAccount::writable(account.address())];
                let saved = [account];
                let account = ctx.accounts.buyer.as_account();
                hopper::cpi::invoke(&hopper::cpi::InstructionView {
                    program_id: ctx.accounts.bank.key(), accounts: &metas, data: &[9],
                }, &saved)?;
                hopper::cpi::invoke(&hopper::cpi::InstructionView {
                    program_id: ctx.accounts.bank.key(), accounts: &metas, data: &[9],
                }, &[account])
            }
        };
        let table = analyze(&[f]);
        let handler = &table["handlers"][0];
        let sites = handler["sites"].as_array().unwrap();
        assert_eq!(sites.len(), 1);
        assert_eq!(sites[0]["programSource"], "bank");
        assert_eq!(
            sites[0]["roles"],
            json!([{
                "name":"accounts[0]","source":"seller","signer":false,"writable":true
            }])
        );
        assert!(handler["unknowns"].as_array().unwrap().iter().any(|u| {
            u["expression"]
                .as_str()
                .is_some_and(|e| e.ends_with(":: invoke"))
        }));
    }
}
