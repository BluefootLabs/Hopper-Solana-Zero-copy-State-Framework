use super::{origin, spelling, Env, Origin};
use syn::{Expr, ExprLet, Pat};

#[derive(Clone)]
pub(super) struct Selection {
    pub role: String,
    pub condition: String,
}

/// Only the propagated result establishes presence on the continuing path.
pub(super) fn checked(expr: &Expr, env: &Env) -> Option<Selection> {
    let Expr::Try(propagate) = expr else {
        return None;
    };
    let Expr::Call(call) = propagate.expr.as_ref() else {
        return None;
    };
    let Expr::Path(function) = call.func.as_ref() else {
        return None;
    };
    let path = &function.path.segments;
    if function.qself.is_some()
        || call.args.len() != 2
        || path.len() != 3
        || path[0].ident != "hopper"
        || path[1].ident != "guards"
        || path[2].ident != "account_when"
    {
        return None;
    }
    // Borrowed optional wrappers keep the same account slot. The guard takes
    // Option<T>, so a handler can pass either its value or an Option<&T>.
    let account = match &call.args[0] {
        Expr::MethodCall(m)
            if m.args.is_empty() && (m.method == "as_ref" || m.method == "as_mut") =>
        {
            &*m.receiver
        }
        account => account,
    };
    let Origin::Role(role) = origin(account, env) else {
        return None;
    };
    Some(Selection {
        role,
        condition: spelling(&call.args[1]),
    })
}

pub(super) fn selected(expr: &Expr, env: &Env) -> Option<Selection> {
    if let Expr::Path(p) = expr {
        return env
            .get(&crate::names::plain(p.path.get_ident()?))?
            .selection
            .clone();
    }
    checked(expr, env)
}

pub(super) fn some_binding(pattern: &ExprLet, env: &Env) -> Option<(String, Selection)> {
    let Pat::TupleStruct(some) = pattern.pat.as_ref() else {
        return None;
    };
    if !some.path.is_ident("Some") || some.elems.len() != 1 {
        return None;
    }
    let Pat::Ident(id) = some.elems.first()? else {
        return None;
    };
    if id.mutability.is_some() || id.subpat.is_some() {
        return None;
    }
    Some((
        crate::names::plain(&id.ident),
        selected(&pattern.expr, env)?,
    ))
}
