//! Lower a before/after predicate into three ordinary checked instructions.
use proc_macro2::Span;
use quote::{format_ident, quote};
use syn::{
    parse::{Parse, ParseStream},
    parse_quote, FnArg, Ident, Item, ItemFn, Pat, Path, Result, Token, Type,
};

struct Declaration {
    measure: Path,
    probe: syn::Expr,
    begin: syn::Expr,
    end: syn::Expr,
}

impl Parse for Declaration {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let measure = input.parse()?;
        let tag = |name: &str| -> Result<syn::Expr> {
            input.parse::<Token![,]>()?;
            let label: Ident = input.parse()?;
            if label != name {
                return Err(syn::Error::new(
                    label.span(),
                    format!("expected {name} discriminator"),
                ));
            }
            input.parse::<Token![=]>()?;
            input.parse()
        };
        Ok(Self {
            measure,
            probe: tag("probe")?,
            begin: tag("begin")?,
            end: tag("end")?,
        })
    }
}

pub(crate) fn expand(items: &mut Vec<Item>) -> Result<()> {
    let mut generated = Vec::new();
    for item in items.iter_mut() {
        let Item::Fn(f) = item else { continue };
        let Some(at) = f
            .attrs
            .iter()
            .position(|a| a.path().is_ident("observation"))
        else {
            continue;
        };
        let decl = f.attrs.remove(at).parse_args::<Declaration>()?;
        if f.attrs.iter().any(|a| !a.path().is_ident("doc"))
            || !f.sig.generics.params.is_empty()
            || f.sig.generics.where_clause.is_some()
            || f.sig.asyncness.is_some()
            || f.sig.unsafety.is_some()
        {
            return Err(syn::Error::new_spanned(
                &f.sig,
                "expected an unconditional, safe, synchronous observation predicate",
            ));
        }
        if generated.is_empty() {
            generated.push(parse_quote! {
                #[derive(::hopper::Accounts)]
                pub struct HopperObservationSubject<'info> { pub subject: ::hopper::prelude::UncheckedAccount<'info> }
            });
            generated.push(parse_quote! {
                #[derive(::hopper::Accounts)]
                pub struct HopperObservationEnd<'info> {
                    pub instructions: ::hopper::prelude::UncheckedAccount<'info>,
                    pub subject: ::hopper::prelude::UncheckedAccount<'info>,
                }
            });
        }
        lower(f, decl, &mut generated)?;
    }
    items.extend(generated);
    Ok(())
}

fn reading<'a>(param: Option<&'a FnArg>, f: &ItemFn) -> Result<&'a Type> {
    if let Some(FnArg::Typed(arg)) = param {
        if let Type::Reference(r) = &*arg.ty {
            if r.mutability.is_none() {
                return Ok(&r.elem);
            }
        }
    }
    Err(syn::Error::new_spanned(
        &f.sig,
        "an observation takes two shared reading references, then its signed arguments",
    ))
}

fn lower(f: &ItemFn, decl: Declaration, generated: &mut Vec<Item>) -> Result<()> {
    let mut params = f.sig.inputs.iter();
    let ty = reading(params.next(), f)?;
    reading(params.next(), f)?;
    let args: Vec<_> = params.collect();
    let mut names = Vec::new();
    for arg in &args {
        if let FnArg::Typed(arg) = arg {
            if let Pat::Ident(p) = &*arg.pat {
                if p.ident != "start_index"
                    && p.subpat.is_none()
                    && p.by_ref.is_none()
                    && p.mutability.is_none()
                {
                    names.push(&p.ident);
                    continue;
                }
            }
        }
        return Err(syn::Error::new_spanned(
            arg,
            "expected a named observation argument; start_index is generated",
        ));
    }
    let name = &f.sig.ident;
    let probe_fn = format_ident!("probe_{name}");
    let begin_fn = format_ident!("begin_{name}");
    let end_fn = format_ident!("end_{name}");
    let bytes = format_ident!("__HopperObservationBytes_{name}");
    let ctx = Ident::new("__hopper_context", Span::mixed_site());
    let Declaration {
        measure,
        probe,
        begin,
        end,
    } = decl;
    // The program dispatcher validates the literal prefixes and checks collisions
    // with all other instructions. Reuse its parsed start prefix in the verifier.
    let attribute = |tag: &syn::Expr| -> syn::Attribute {
        if matches!(tag, syn::Expr::Array(_)) {
            parse_quote!(#[instruction(discriminator = #tag)])
        } else {
            parse_quote!(#[instruction(#tag)])
        }
    };
    let probe_attr = attribute(&probe);
    let start_attr = attribute(&begin);
    let end_attr = attribute(&end);
    let start = super::program::observation_discriminator(&start_attr)?;
    let contract = quote!(::hopper::sysvar::AccountObservation::<#ty>::new(*#ctx.program_id(), &[#(#start),*], #measure));
    generated.push(parse_quote! {
        #[allow(non_camel_case_types)]
        type #bytes = [u8; ::core::mem::size_of::<#ty>()];
    });
    generated.push(parse_quote! {
        const _: () = assert!(::core::mem::size_of::<#ty>() > 0 && ::core::mem::size_of::<#ty>() <= ::hopper::return_data::MAX_RETURN_DATA,
            "an observation must fit the Solana return-data channel");
    });
    generated.push(parse_quote! {
        #probe_attr
        pub fn #probe_fn(#ctx: ::hopper::prelude::Ctx<HopperObservationSubject>) -> ::hopper::prelude::ProgramResult {
            let value: #ty = #measure(#ctx.accounts.subject.as_account())?;
            ::hopper::return_data::try_set_return_pod(&value)
        }
    });
    generated.push(parse_quote! {
        #start_attr
        pub fn #begin_fn(#ctx: ::hopper::prelude::Ctx<HopperObservationSubject>, proposed: &#bytes) -> ::hopper::prelude::ProgramResult {
            #contract.verify(#ctx.accounts.subject.as_account(), ::hopper::hopper_core::account::pod_from_bytes(proposed)?)
        }
    });
    generated.push(parse_quote! {
        #end_attr
        pub fn #end_fn(#ctx: ::hopper::prelude::Ctx<HopperObservationEnd>, start_index: u16, #(#args),*) -> ::hopper::prelude::ProgramResult {
            #contract.with_change(#ctx.accounts.instructions.as_account(), start_index, #ctx.accounts.subject.as_account(),
                |before, after| #name(before, after, #(#names),*))
        }
    });
    Ok(())
}
