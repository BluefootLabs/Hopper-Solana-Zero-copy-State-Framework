use super::{composite_spec_ty, option_inner_type, BumpSpec, ContextField, InstructionArgDecl};
use proc_macro2::TokenStream;
use quote::quote;
use serde_json::{json, Value};
use syn::{Expr, Lit, UnOp};

const ATA: &str = "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL";
const TOKEN: &str = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";

fn inner(expr: &Expr) -> &Expr {
    match expr {
        Expr::Paren(e) => inner(&e.expr),
        Expr::Group(e) => inner(&e.expr),
        Expr::Reference(e) => inner(&e.expr),
        Expr::Unary(e) if matches!(e.op, UnOp::Deref(_)) => inner(&e.expr),
        _ => expr,
    }
}

fn key(expr: &Expr, fields: &[ContextField]) -> Option<Value> {
    match inner(expr) {
        Expr::MethodCall(m) if m.args.is_empty() && m.method == "address" => {
            let Expr::Path(p) = inner(&m.receiver) else {
                return None;
            };
            let role = p.path.get_ident()?;
            fields
                .iter()
                .any(|f| f.name == *role && !f.attr.composite && option_inner_type(&f.ty).is_none())
                .then(|| json!({"account":role.to_string()}))
        }
        Expr::Macro(m)
            if m.mac
                .path
                .segments
                .iter()
                .map(|s| s.ident.to_string())
                .eq(["hopper", "address"].map(String::from)) =>
        {
            let literal = m.mac.parse_body::<syn::LitStr>().ok()?;
            crate::pda::program_bytes(&literal).ok()?;
            Some(json!({"address":literal.value()}))
        }
        _ => None,
    }
}

fn seed(expr: &Expr, fields: &[ContextField], arguments: &[InstructionArgDecl]) -> Option<Value> {
    match inner(expr) {
        Expr::Lit(l) => match &l.lit {
            Lit::ByteStr(b) if b.value().len() <= 32 => Some(json!({"bytes":b.value()})),
            _ => None,
        },
        Expr::MethodCall(m) if m.args.is_empty() => {
            if ["as_ref", "as_array", "as_bytes"]
                .iter()
                .any(|s| m.method == *s)
            {
                return key(&m.receiver, fields).or_else(|| seed(&m.receiver, fields, arguments));
            }
            let endian = if m.method == "to_le_bytes" {
                "le"
            } else if m.method == "to_be_bytes" {
                "be"
            } else {
                return None;
            };
            let Expr::Path(p) = inner(&m.receiver) else {
                return None;
            };
            let name = p.path.get_ident()?;
            let (index, arg) = arguments
                .iter()
                .enumerate()
                .find(|(_, a)| a.name == *name)?;
            let syn::Type::Path(ty) = &arg.ty else {
                return None;
            };
            let kind = ty.path.get_ident()?.to_string();
            matches!(
                kind.as_str(),
                "u8" | "u16" | "u32" | "u64" | "u128" | "i8" | "i16" | "i32" | "i64" | "i128"
            )
            .then(|| json!({"argument":index, "type":kind, "endian":endian}))
        }
        _ => None,
    }
}

fn recipe(
    field: &ContextField,
    fields: &[ContextField],
    arguments: &[InstructionArgDecl],
) -> Option<Value> {
    if option_inner_type(&field.ty).is_some() {
        return None;
    }
    let a = &field.attr;
    let (program, seeds) = if let (Some(wallet), Some(mint)) =
        (&a.associated_token_authority, &a.associated_token_mint)
    {
        if a.seeds.is_some() {
            return None;
        }
        let token = match &a.associated_token_token_program {
            Some(expr) => key(expr, fields)?,
            None => json!({"address":TOKEN}),
        };
        (
            json!({"address":ATA}),
            vec![key(wallet, fields)?, token, key(mint, fields)?],
        )
    } else {
        if !matches!(a.bump, Some(BumpSpec::Inferred)) {
            return None;
        }
        let expressions = a.seeds.as_ref()?;
        let seeds = expressions
            .iter()
            .map(|e| seed(e, fields, arguments))
            .collect::<Option<Vec<_>>>()?;
        let program = match &a.seeds_program {
            Some(expr) => key(expr, fields)?,
            None if seeds
                .iter()
                .any(|s| s.get("argument").is_some() || s.get("address").is_some())
                || expressions
                    .iter()
                    .any(|e| quote!(#e).to_string().contains('\\')) =>
            {
                json!({"executingProgram":true})
            }
            None => return None, // Static local seed lists already have a base client builder.
        };
        (program, seeds)
    };
    Some(json!({"role":field.name.to_string(), "program":program, "seeds":seeds}))
}

pub(super) fn visitors(
    fields: &[ContextField],
    arguments: &[InstructionArgDecl],
) -> syn::Result<Vec<TokenStream>> {
    let mut calls = Vec::new();
    for field in fields {
        if field.attr.composite {
            let spec = composite_spec_ty(&field.ty)?;
            calls.push(quote!(#spec::__hopper_visit_address_recipes(emit);));
        } else if let Some(recipe) = recipe(field, fields, arguments) {
            let role = field.name.to_string();
            let named = recipe["program"]
                .get("account")
                .into_iter()
                .chain(
                    recipe["seeds"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|s| s.get("account")),
                )
                .filter_map(Value::as_str);
            let serialized = recipe.to_string();
            calls.push(quote!(emit(#serialized, &[#role, #(#named),*]);));
        }
    }
    Ok(calls)
}
