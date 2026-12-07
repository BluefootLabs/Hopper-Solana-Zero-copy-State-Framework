//! Signed field outcomes on typed program handlers.
use proc_macro2::{Ident, Span, TokenStream};
use quote::{format_ident, quote};
use syn::{
    bracketed, parenthesized,
    parse::{Parse, ParseStream},
    Block, Expr, ExprClosure, ItemFn, Member, Result, Stmt, Token,
};

pub(crate) struct Outcome {
    relation: Ident,
    role: Ident,
    field: Ident,
    argument: Ident,
    record: Option<(Ident, Ident)>,
}

pub(crate) fn parse_attribute(attr: &syn::Attribute) -> Result<Vec<Outcome>> {
    let rules =
        attr.parse_args_with(syn::punctuated::Punctuated::<Outcome, Token![,]>::parse_terminated)?;
    if rules.is_empty() {
        return Err(syn::Error::new_spanned(
            attr,
            "expected at least one field outcome",
        ));
    }
    Ok(rules.into_iter().collect())
}

impl Parse for Outcome {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let relation: Ident = input.parse()?;
        if !matches!(relation.to_string().as_str(), "credit" | "debit" | "equals") {
            return Err(syn::Error::new(
                relation.span(),
                "expected credit, debit or equals",
            ));
        }
        let target;
        parenthesized!(target in input);
        let role = target.parse()?;
        target.parse::<Token![.]>()?;
        let field = target.parse()?;
        let record = if target.peek(syn::token::Bracket) {
            let key;
            bracketed!(key in target);
            let namespace = key.parse()?;
            key.parse::<Token![,]>()?;
            let id = key.parse()?;
            if !key.is_empty() {
                return Err(key.error("expected namespace role and logical ID argument"));
            }
            Some((namespace, id))
        } else {
            None
        };
        if !target.is_empty() {
            return Err(target.error("expected account.field"));
        }
        input.parse::<Token![=]>()?;
        Ok(Self {
            relation,
            role,
            field,
            argument: input.parse()?,
            record,
        })
    }
}

impl Outcome {
    pub(crate) fn description(&self) -> serde_json::Value {
        let mut rule = serde_json::json!({"role":crate::names::plain(&self.role), "field":crate::names::plain(&self.field),
            "relation":self.relation.to_string(), "argument":crate::names::plain(&self.argument)});
        if let Some((namespace, id)) = &self.record {
            rule["record"] =
                serde_json::json!({"namespace":namespace.to_string(), "id":id.to_string()});
        }
        rule
    }
}

fn require_argument(function: &ItemFn, argument: &Ident) -> Result<()> {
    if function.sig.inputs.iter().skip(1).any(|p| {
        matches!(p, syn::FnArg::Typed(t)
        if matches!(&*t.pat, syn::Pat::Ident(id) if id.ident == *argument))
    }) {
        return Ok(());
    }
    Err(syn::Error::new(
        argument.span(),
        "an outcome must reference a decoded instruction argument",
    ))
}

/// Lower one exact edit. Binding supplies the account checks. A named indexed
/// field additionally supplies its canonical PDA and logical record location.
pub(crate) fn transition(function: &mut ItemFn, ctx: &Ident, rule: &Outcome) -> Result<()> {
    if !function.block.stmts.is_empty() {
        return Err(syn::Error::new_spanned(
            &function.block,
            "#[transition] generates the body; use #[outcome] to check a handwritten handler",
        ));
    }
    let Outcome {
        role,
        field,
        argument,
        record,
        relation,
    } = rule;
    require_argument(function, argument)?;
    let account = Ident::new("__hopper_transition_account", Span::mixed_site());
    let state = Ident::new("__hopper_transition_state", Span::mixed_site());
    let target = if let Some((namespace, id)) = record {
        require_argument(function, id)?;
        let select = format_ident!("__hopper_indexed_{}_mut", field);
        quote! { #state.#select(::hopper::__runtime::Account::as_account(&#account), #ctx.program_id(), #ctx.accounts.#namespace.key(), #id)? }
    } else {
        quote! { &mut #state.#field }
    };
    let action = if relation == "equals" {
        quote! { *(#target) = #argument; ::core::result::Result::Ok(()) }
    } else {
        quote! { ::hopper::__macro_support::TransitionInteger::#relation(#target, #argument) }
    };
    *function.block = syn::parse2(quote!({
        let #account = #ctx.accounts.#role;
        ::hopper::__runtime::Account::with_mut(&#account, |#state| { #action })
    }))?;
    Ok(())
}

// Only fuse a whole handler consisting of exactly the typed account's with_mut
// call. An earlier statement, a second account, a helper or any other expression
// falls back to observations around the entire handler.
fn sole_mutation<'a>(block: &'a Block, ctx: &Ident, role: &Ident) -> Option<&'a ExprClosure> {
    let [Stmt::Expr(Expr::MethodCall(call), None)] = &block.stmts[..] else {
        return None;
    };
    if call.method != "with_mut" || call.turbofish.is_some() || !call.attrs.is_empty() {
        return None;
    }
    let Expr::Field(target) = &*call.receiver else {
        return None;
    };
    let Expr::Field(accounts) = &*target.base else {
        return None;
    };
    let Expr::Path(root) = &*accounts.base else {
        return None;
    };
    if target.member != Member::Named(role.clone())
        || accounts.member != syn::parse_quote!(accounts)
        || !root.path.is_ident(ctx)
        || root.qself.is_some()
        || !target.attrs.is_empty()
        || !accounts.attrs.is_empty()
        || !root.attrs.is_empty()
    {
        return None;
    }
    if call.args.len() != 1 {
        return None;
    }
    match call.args.first()? {
        Expr::Closure(closure) => Some(closure),
        _ => None,
    }
}

pub(crate) fn apply(function: &mut ItemFn, ctx: &Ident, rules: &[Outcome]) -> Result<()> {
    let block = &function.block;
    let role = &rules[0].role;
    let closure = if rules.iter().all(|r| r.role == *role) {
        sole_mutation(block, ctx, role)
    } else {
        None
    };
    let local = |name: &str| Ident::new(name, Span::mixed_site());
    let state = local("__hopper_outcome_state");
    let mut capture = Vec::new();
    let mut start = Vec::new();
    let mut finish = Vec::new();
    for (i, rule) in rules.iter().enumerate() {
        let role = &rule.role;
        let field = &rule.field;
        let arg = &rule.argument;
        require_argument(function, arg)?;
        if rule.record.is_some() {
            return Err(syn::Error::new_spanned(
                field,
                "indexed record targets require #[transition]",
            ));
        }
        let expected = format_ident!("__hopper_outcome_expected_{}", i, span = Span::mixed_site());
        let account = format_ident!("__hopper_outcome_account_{}", i, span = Span::mixed_site());
        let owner = format_ident!("__hopper_outcome_owner_{}", i, span = Span::mixed_site());
        let before = format_ident!("__hopper_outcome_before_{}", i, span = Span::mixed_site());
        let after = format_ident!("__hopper_outcome_after_{}", i, span = Span::mixed_site());
        capture.push(quote! {
            let #expected = #arg;
            let #account = #ctx.accounts.#role;
            let #owner = ::hopper::__runtime::Account::as_account(&#account).read_owner();
        });
        let read = if closure.is_some() {
            quote!(#state.#field)
        } else {
            quote!(::hopper::__runtime::Account::get(&#account)?.#field)
        };
        // The typed context validates the initial owner. A helper or CPI may
        // change ownership. Retain the original binding and check it on exit.
        finish.push(quote! { ::hopper::__runtime::Account::as_account(&#account).check_owned_by(&#owner)?; });
        let valid = if rule.relation == "equals" {
            quote!((#read) == #expected)
        } else {
            start.push(quote! { let #before = (#read).get(); });
            finish.push(quote! { let #after = (#read).get(); });
            if rule.relation == "credit" {
                quote!(#after >= #before && #after.checked_sub(#before) == ::core::option::Option::Some(#expected))
            } else {
                quote!(#before >= #after && #before.checked_sub(#after) == ::core::option::Option::Some(#expected))
            }
        };
        finish.push(quote! { if !(#valid) { return ::core::result::Result::Err(::hopper::__runtime::ProgramError::InvalidAccountData); } });
    }
    let body: TokenStream = if let Some(closure) = closure {
        let bound = format_ident!("__hopper_outcome_account_0", span = Span::mixed_site());
        quote! {
            ::hopper::__runtime::Account::with_mut(&#bound, |#state| {
                #(#start)*
                ::hopper::__macro_support::apply_outcome_edit(#state, #closure)?;
                #(#finish)*
                ::core::result::Result::Ok(())
            })
        }
    } else {
        quote! {
            #(#start)*
            (|| -> ::hopper::__runtime::ProgramResult #block)()?;
            #(#finish)*
            ::core::result::Result::Ok(())
        }
    };
    *function.block = syn::parse2(quote!({ #(#capture)* #body }))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use syn::parse_quote;

    #[test]
    fn transition_rejects_other_execution_modifiers_at_program_entry() {
        for extra in [
            quote!(#[receipt]),
            quote!(#[outcome(credit(vault.count) = amount)]),
            quote!(#[transition(debit(vault.count) = amount)]),
        ] {
            let result = crate::program::expand(
                quote!(),
                quote!(mod sample {
                    #[instruction(0)]
                    #extra
                    #[transition(credit(vault.count) = amount)]
                    pub fn bump(ctx: Ctx<Vaults>, amount: u64) -> ProgramResult {}
                }),
            );
            assert!(result
                .unwrap_err()
                .to_string()
                .contains("describes one edit"));
        }
    }

    #[test]
    fn generated_transition_requires_empty_body_and_bound_arguments() {
        let attr = parse_quote!(#[transition(credit(page.stock[merchant, id]) = quantity)]);
        let rules = parse_attribute(&attr).unwrap();
        let ctx = parse_quote!(ctx);
        let mut valid = parse_quote!(
            fn add(ctx: Ctx<Accounts>, id: u64, quantity: u64) -> ProgramResult {}
        );
        assert!(transition(&mut valid, &ctx, &rules[0]).is_ok());
        for mut invalid in [
            parse_quote!(
                fn add(ctx: Ctx<Accounts>, id: u64, quantity: u64) -> ProgramResult {
                    Ok(())
                }
            ),
            parse_quote!(
                fn add(ctx: Ctx<Accounts>, other_id: u64, quantity: u64) -> ProgramResult {}
            ),
            parse_quote!(
                fn add(ctx: Ctx<Accounts>, id: u64, other_amount: u64) -> ProgramResult {}
            ),
        ] {
            assert!(transition(&mut invalid, &ctx, &rules[0]).is_err());
        }
    }

    #[test]
    fn reject_unbound_and_ambiguous_outcome_declarations() {
        let attr = parse_quote!(#[outcome(credit(vault.count) = minimum)]);
        let rules = parse_attribute(&attr).unwrap();
        let mut handler: ItemFn = parse_quote! {
            fn bump(ctx: Ctx<Vaults>, count: u64) -> ProgramResult { Ok(()) }
        };
        assert!(apply(&mut handler, &parse_quote!(ctx), &rules).is_err());
        for invalid in [
            parse_quote!(#[outcome()]),
            parse_quote!(#[outcome(credit(vault.count) = count + 1)]),
            parse_quote!(#[outcome(adjust(vault.count) = count)]),
            parse_quote!(#[outcome(credit(vault.inner.count) = count)]),
        ] {
            assert!(parse_attribute(&invalid).is_err());
        }
    }
}
