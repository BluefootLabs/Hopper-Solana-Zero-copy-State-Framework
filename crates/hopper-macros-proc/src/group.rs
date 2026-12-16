//! `#[derive(AccountGroup)]`: a struct of account wrappers that binds from
//! consecutive accounts, so a context can take several of it.

use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::parse::{Parse, ParseStream};
use syn::{
    Data, DeriveInput, Expr, Fields, GenericParam, Ident, PathArguments, Result, Token, Type,
    TypePath,
};

use crate::one_of::with_static;

/// The most accounts one group may take. A group is bound a field at a
/// time and compared a field at a time, so a long one is a slow one.
const MAX_FIELDS: usize = 16;

/// What `#[account(..)]` says on one field of a group.
#[derive(Default)]
struct FieldRules {
    writable: bool,
    signer: bool,
    distinct: bool,
    address: Option<(Expr, Option<Expr>)>,
    constraints: Vec<(Expr, Option<Expr>)>,
}

/// `= <expr>`, then `@ <error>` if the rule names what it fails with.
fn rule_and_error(input: ParseStream<'_>) -> Result<(Expr, Option<Expr>)> {
    input.parse::<Token![=]>()?;
    let rule: Expr = input.parse()?;
    let error = if input.peek(Token![@]) {
        input.parse::<Token![@]>()?;
        Some(input.parse()?)
    } else {
        None
    };
    Ok((rule, error))
}

impl Parse for FieldRules {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let mut rules = FieldRules::default();
        while !input.is_empty() {
            let key: Ident = if input.peek(Token![mut]) {
                let token: Token![mut] = input.parse()?;
                Ident::new("mut", token.span)
            } else {
                input.parse()?
            };
            match key.to_string().as_str() {
                "mut" => rules.writable = true,
                "signer" => rules.signer = true,
                "distinct" => rules.distinct = true,
                "address" => {
                    if rules.address.replace(rule_and_error(input)?).is_some() {
                        return Err(syn::Error::new(key.span(), "`address` is given twice"));
                    }
                }
                "constraint" => rules.constraints.push(rule_and_error(input)?),
                other => {
                    return Err(syn::Error::new(
                        key.span(),
                        format!(
                            "`{other}` is not something a field of an account group declares. A \
                             group field takes `mut`, `signer`, `distinct`, `address = <expr>` \
                             and `constraint = <expr>`. What creates, closes or resizes an \
                             account, and what derives its address, belongs on a field of the \
                             context"
                        ),
                    ));
                }
            }
            if input.is_empty() {
                break;
            }
            input.parse::<Token![,]>()?;
        }
        Ok(rules)
    }
}

/// The last segment of a plain path type and its one type argument, when
/// the segment is named `name`: `C` of `OneOf<C>`.
fn single_argument<'t>(ty: &'t Type, name: &str) -> Option<&'t Type> {
    let Type::Path(TypePath { qself: None, path }) = ty else {
        return None;
    };
    let last = path.segments.last()?;
    if last.ident != name {
        return None;
    }
    let PathArguments::AngleBracketed(args) = &last.arguments else {
        return None;
    };
    match args.args.first()? {
        syn::GenericArgument::Type(inner) if args.args.len() == 1 => Some(inner),
        _ => None,
    }
}

/// Whether a type is spelled `OneOf<..>`, the way a context field that is
/// a choice is spelled.
fn choice_of(ty: &Type) -> Option<&Type> {
    single_argument(ty, "OneOf")
}

/// `Authority<'info>` to `AuthorityKey`, module path kept: the caller's
/// side of a choice, which `#[derive(OneOf)]` writes next to the enum.
fn choice_key_ty(choice: &Type) -> Option<TokenStream> {
    let Type::Path(TypePath { qself: None, path }) = choice else {
        return None;
    };
    let mut path = path.clone();
    let last = path.segments.last_mut()?;
    last.ident = format_ident!("{}Key", last.ident);
    last.arguments = PathArguments::None;
    Some(quote! { #path })
}

/// `P` of a field spelled `Program<'info, P>`, which binds only the
/// account at `P`'s address.
fn program_of(ty: &Type) -> Option<&Type> {
    let Type::Path(TypePath { qself: None, path }) = ty else {
        return None;
    };
    let last = path.segments.last()?;
    if last.ident != "Program" {
        return None;
    }
    let PathArguments::AngleBracketed(args) = &last.arguments else {
        return None;
    };
    args.args.iter().find_map(|arg| match arg {
        syn::GenericArgument::Type(program) => Some(program),
        _ => None,
    })
}

/// The one address an `address = ..` rule allows, as an expression that
/// has a value where the manifest is exported: a `hopper::address!`
/// literal, or a constant by its name. Any other expression reads an
/// account, and is a different address from one group to the next.
fn fixed_address(expected: &Expr, fields: &[&Ident]) -> Option<TokenStream> {
    use crate::context::address_recipes::{address_literal, inner, spelled_as_constant};
    if let Some(bytes) = address_literal(expected) {
        let bytes = bytes.iter();
        return Some(quote!([#(#bytes),*]));
    }
    match inner(expected) {
        Expr::Path(path) if spelled_as_constant(path, |name| fields.contains(&name)) => {
            Some(quote!(#path))
        }
        _ => None,
    }
}

/// Why a field's type cannot be one account of a group, when the reason is
/// visible in how the type is spelled.
fn refuse_field_type(field: &Ident, ty: &Type) -> Result<()> {
    let reason = match ty {
        Type::Array(_) => "an array",
        Type::Reference(_) => "a reference",
        _ if single_argument(ty, "Option").is_some() => "optional",
        Type::Path(TypePath { qself: None, path })
            if path
                .segments
                .last()
                .is_some_and(|last| last.ident == "Rest") =>
        {
            "a `Rest`"
        }
        Type::Path(TypePath { qself: None, path })
            if path
                .segments
                .last()
                .is_some_and(|last| last.ident == "InTurn") =>
        {
            "an `InTurn`"
        }
        _ => return Ok(()),
    };
    Err(syn::Error::new_spanned(
        ty,
        format!(
            "`{field}` is {reason}, and every field of an account group is one account that is \
             always passed: an account wrapper such as `StateMut<'info, T>`, `Signer<'info>` or \
             `UncheckedAccount<'info>`, or a `OneOf<..>` of them"
        ),
    ))
}

pub fn expand(input: TokenStream) -> Result<TokenStream> {
    let input: DeriveInput = syn::parse2(input)?;
    let name = &input.ident;
    let vis = &input.vis;

    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "`#[derive(AccountGroup)]` goes on a struct whose fields are account wrappers, such \
             as `pub ledger: StateMut<'info, Ledger>`",
        ));
    };
    let Fields::Named(fields) = &data.fields else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "an account group has named fields, one for each account it takes",
        ));
    };

    let mut lifetimes = input
        .generics
        .params
        .iter()
        .filter_map(|param| match param {
            GenericParam::Lifetime(lifetime) => Some(&lifetime.lifetime),
            _ => None,
        });
    let (Some(info), None) = (lifetimes.next(), lifetimes.next()) else {
        return Err(syn::Error::new_spanned(
            &input.generics,
            "an account group takes exactly one lifetime, the one its account wrappers borrow \
             for: `struct Berth<'info> { .. }`",
        ));
    };
    if input
        .generics
        .params
        .iter()
        .any(|param| !matches!(param, GenericParam::Lifetime(_)))
    {
        return Err(syn::Error::new_spanned(
            &input.generics,
            "an account group takes one lifetime and no type or const parameters",
        ));
    }
    if fields.named.is_empty() {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "an account group takes at least one account",
        ));
    }
    if fields.named.len() > MAX_FIELDS {
        return Err(syn::Error::new_spanned(
            &input.ident,
            format!("an account group has at most {MAX_FIELDS} fields"),
        ));
    }

    let mut names: Vec<&Ident> = Vec::new();
    let mut types: Vec<&Type> = Vec::new();
    let mut rules: Vec<FieldRules> = Vec::new();
    let mut docs: Vec<Vec<&syn::Attribute>> = Vec::new();
    for field in &fields.named {
        let field_name = field.ident.as_ref().expect("named field");
        refuse_field_type(field_name, &field.ty)?;
        let mut declared = FieldRules::default();
        for attr in &field.attrs {
            if attr.path().is_ident("account") {
                let more: FieldRules = attr.parse_args()?;
                declared.writable |= more.writable;
                declared.signer |= more.signer;
                declared.distinct |= more.distinct;
                if let Some(address) = more.address {
                    if declared.address.replace(address).is_some() {
                        return Err(syn::Error::new_spanned(attr, "`address` is given twice"));
                    }
                }
                declared.constraints.extend(more.constraints);
            } else if attr.path().is_ident("cfg") {
                return Err(syn::Error::new_spanned(
                    attr,
                    "a field of an account group cannot be compiled out: the fields are the \
                     accounts a caller passes, in order, and a build that drops one reads the \
                     rest from the wrong places. Put the `cfg` on the whole struct",
                ));
            }
        }
        names.push(field_name);
        types.push(&field.ty);
        docs.push(
            field
                .attrs
                .iter()
                .filter(|attr| attr.path().is_ident("doc"))
                .collect(),
        );
        rules.push(declared);
    }

    let count = names.len();
    // The fields marked `distinct`, each as its place in the group.
    let distinct_places: Vec<usize> = rules
        .iter()
        .enumerate()
        .filter(|(_, rule)| rule.distinct)
        .map(|(place, _)| place)
        .collect();
    // What each field can hold, for the program-wide layout comparison.
    let layout_rows: Vec<TokenStream> = types
        .iter()
        .map(|ty| match choice_of(ty) {
            Some(choice) => {
                let choice = with_static(quote!(#choice), info);
                quote! { <#choice as ::hopper::__runtime::AccountChoice<'static>>::LAYOUTS }
            }
            None => {
                let ty = with_static(quote!(#ty), info);
                quote! { &[<#ty as ::hopper::__runtime::ChoiceArm<'static>>::LAYOUT] }
            }
        })
        .collect();
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    let arm = quote! { ::hopper::__runtime::ChoiceArm<#info> };

    // One statement per field: test the flags the field declares, then
    // bind the account as the wrapper the field is.
    let binds = names
        .iter()
        .zip(&types)
        .zip(&rules)
        .map(|((field, ty), rule)| {
            let writable = rule.writable;
            let signer = rule.signer;
            let address = rule.address.as_ref().map(|(expected, error)| {
                let error = match error {
                    Some(error) => quote! { (#error).into() },
                    None => quote! { ::hopper::__runtime::ProgramError::InvalidAccountData },
                };
                quote! {
                    if #field.address() != &(#expected) {
                        return ::core::result::Result::Err(#error);
                    }
                }
            });
            if let Some(choice) = choice_of(ty) {
                // The keys mark the account writable from what the field
                // declares, so a choice with a variant that writes needs the
                // field declared `mut`. Asked of the type with `'static` in
                // an item of its own, which is settled where the group is
                // declared and not where it is first used.
                let needs_mut = (!writable).then(|| {
                    let message = format!(
                        "`{name}.{field}` binds as one of the account types its `OneOf` declares, \
                     and one of them takes the account for writing (a `StateMut` variant): \
                     declare the field `#[account(mut)]`"
                    );
                    let choice = with_static(quote!(#choice), info);
                    quote! {
                        const _: () = ::core::assert!(
                            !<#choice as ::hopper::__runtime::AccountChoice<'static>>::WRITES,
                            #message
                        );
                    }
                });
                return quote! {
                    #needs_mut
                    ::hopper::__runtime::check_choice_flags::<#choice, #signer, #writable>(#field)?;
                    #address
                    let #field: #ty = ::hopper::__runtime::choose_for_field::<#choice, #writable>(
                        #field,
                        program_id,
                    )?;
                };
            }
            // A wrapper that writes tests the writable flag itself, in one
            // compare with the borrow state. Any other field marked `mut` is
            // tested here, together with a declared signature.
            let flags = if writable {
                quote! {
                    if #signer || !<#ty as #arm>::WRITES {
                        #field.expect_signer_writable(#signer, !<#ty as #arm>::WRITES)?;
                    }
                }
            } else {
                let message = format!(
                    "`{name}.{field}` takes its account for writing: declare the field \
                 `#[account(mut)]`"
                );
                let signature = signer.then(|| {
                    quote! { #field.expect_signer_writable(true, false)?; }
                });
                // An item of its own, with `'static` for the group's lifetime,
                // so the build stops where the group is declared.
                let ty = with_static(quote!(#ty), info);
                quote! {
                    const _: () = ::core::assert!(
                        !<#ty as ::hopper::__runtime::ChoiceArm<'static>>::WRITES,
                        #message
                    );
                    #signature
                }
            };
            quote! {
                #flags
                #address
                let #field: #ty = <#ty as #arm>::bind(#field, program_id, |bound: &#ty| {
                    #[allow(unused_imports)]
                    use ::hopper::__runtime::choice::{CheckArmRules as _, NoArmRules as _};
                    let rules =
                        &::hopper::__runtime::choice::ArmRules::<#ty>(::core::marker::PhantomData);
                    rules.check_bound(bound)
                })?;
            }
        });

    // The rules run on the bound group, so each reads a field as the
    // wrapper it is, whichever field the rule was written on.
    let constraints: Vec<TokenStream> = rules
        .iter()
        .enumerate()
        .flat_map(|(index, rule)| rule.constraints.iter().map(move |rule| (index, rule)))
        .map(|(index, (rule, error))| {
            let error = match error {
                Some(error) => quote! { (#error).into() },
                None => {
                    let code = 0xc000_u32 | index as u32;
                    quote! { ::hopper::__runtime::ProgramError::Custom(#code) }
                }
            };
            quote! {
                if !(#rule) {
                    return ::core::result::Result::Err(#error);
                }
            }
        })
        .collect();
    let rules_block = if constraints.is_empty() {
        TokenStream::new()
    } else {
        quote! {
            {
                #[allow(unused_variables)]
                let Self { #(#names),* } = &__hopper_group;
                #(#constraints)*
            }
        }
    };

    // The accounts whose address the group fixes, for the manifest export
    // to write into the group's row: an `address = ..` that is a literal or
    // a constant, and the program a `Program<'info, P>` field is. A choice
    // is never one, since which variant it is passed as is the caller's to
    // say.
    let fixed_visits: Vec<TokenStream> = names
        .iter()
        .zip(&types)
        .zip(&rules)
        .filter(|((_, ty), _)| choice_of(ty).is_none())
        .filter_map(|((field, ty), rule)| {
            let address = match &rule.address {
                Some((expected, _)) => fixed_address(expected, &names)?,
                None => {
                    let program = program_of(ty)?;
                    quote! { <#program as ::hopper::__runtime::ProgramId>::ID }
                }
            };
            let field_name = crate::names::plain(field);
            Some(quote! {
                emit(#field_name, ::core::convert::AsRef::<[u8]>::as_ref(&(#address)));
            })
        })
        .collect();
    let fixed_addresses = if fixed_visits.is_empty() {
        TokenStream::new()
    } else {
        quote! {
            #[cfg(not(target_os = "solana"))]
            fn fixed_addresses(emit: &mut dyn FnMut(&'static str, &[u8])) {
                #(#fixed_visits)*
            }
        }
    };

    // The caller's side: one address per field, or the variant passed for
    // a field that is a choice.
    let keys_name = format_ident!("{}Keys", name);
    let group_name = name.to_string();
    let keys_doc = format!(
        "The addresses of one [`{name}`], in the order it takes them. A context with `{name}` \
         groups asks for these in its keys struct."
    );
    let mut key_fields = Vec::with_capacity(count);
    let mut key_metas = Vec::with_capacity(count);
    // What the manifest says of each account: its name and its flags.
    let mut key_accounts = Vec::with_capacity(count);
    for (index, ((field, ty), rule)) in names.iter().zip(&types).zip(&rules).enumerate() {
        let writable = rule.writable;
        let signer = rule.signer;
        let docs = &docs[index];
        let field_name = crate::names::plain(field);
        // A choice publishes its variants beside its own flags.
        let variants = match choice_of(ty) {
            Some(choice) => {
                let choice = with_static(quote!(#choice), info);
                quote! { <#choice as ::hopper::__runtime::AccountChoice<'static>>::VARIANTS }
            }
            None => quote! { &[] },
        };
        let (key_ty, meta, signs) = match choice_of(ty)
            .map(|choice| (choice, choice_key_ty(choice)))
        {
            // Which arm a choice binds is the caller's to say, and an arm
            // that signs adds the signer flag.
            Some((_, Some(key_ty))) => (
                key_ty,
                quote! { ::hopper::__runtime::choice_meta(&self.#field, #signer, #writable) },
                // The row signs when the field does, or every variant.
                quote! {
                    #signer
                        || ::hopper::__runtime::choice::ChoiceVariant::every_one_signs(#variants)
                },
            ),
            Some((choice, None)) => {
                return Err(syn::Error::new_spanned(
                    choice,
                    "the choice of a `OneOf<..>` field is named by a path, such as \
                     `OneOf<Authority<'info>>`",
                ));
            }
            None => {
                let ty = with_static(quote!(#ty), info);
                let signs = quote! {
                    #signer || <#ty as ::hopper::__runtime::ChoiceArm<'static>>::SIGNS
                };
                (
                    quote! { ::hopper::__runtime::Address },
                    quote! {
                        ::hopper::__runtime::ix::Meta::new(self.#field, #signs, #writable)
                    },
                    signs,
                )
            }
        };
        key_accounts.push(quote! {
            ::hopper::__runtime::group::GroupAccount {
                name: #field_name,
                writable: #writable,
                signer: #signs,
                variants: #variants,
                address: ::core::option::Option::None,
            }
        });
        key_fields.push(quote! { #(#docs)* pub #field: #key_ty });
        key_metas.push(quote! {
            if let ::core::option::Option::Some(slot) = out.get_mut(#index) {
                *slot = #meta;
            }
        });
    }

    Ok(quote! {
        impl #impl_generics ::hopper::__runtime::group::AccountGroup<#info> for #name #ty_generics
        #where_clause
        {
            const COUNT: usize = #count;
            const DISTINCT: &'static [usize] = &[#(#distinct_places),*];
            const LAYOUTS: &'static [
                &'static [::core::option::Option<::hopper::__runtime::layout::LayoutFacts>]
            ] = &[#(#layout_rows),*];

            #[inline(always)]
            fn bind_group(
                accounts: &#info [::hopper::__runtime::AccountView<#info>],
                program_id: &::hopper::__runtime::Address,
            ) -> ::core::result::Result<Self, ::hopper::__runtime::ProgramError> {
                let [#(#names,)* ..] = accounts else {
                    return ::core::result::Result::Err(
                        ::hopper::__runtime::ProgramError::NotEnoughAccountKeys,
                    );
                };
                #(#binds)*
                let __hopper_group = Self { #(#names),* };
                #rules_block
                ::core::result::Result::Ok(__hopper_group)
            }
        }

        #[doc = #keys_doc]
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #vis struct #keys_name {
            #(#key_fields,)*
        }

        impl ::hopper::__runtime::group::GroupKeys for #keys_name {
            const COUNT: usize = #count;
            const NAME: &'static str = #group_name;
            const ACCOUNTS: &'static [::hopper::__runtime::group::GroupAccount] =
                &[#(#key_accounts),*];

            #[inline]
            fn metas(&self, out: &mut [::hopper::__runtime::ix::Meta]) {
                #(#key_metas)*
            }

            #fixed_addresses
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expanded(item: TokenStream) -> String {
        expand(item)
            .expect("expands")
            .to_string()
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect()
    }

    fn refused(item: TokenStream) -> String {
        expand(item).expect_err("refused").to_string()
    }

    #[test]
    fn a_group_binds_its_fields_in_order_as_the_wrappers_they_are() {
        let out = expanded(quote! {
            pub struct Berth<'info> {
                #[account(mut)]
                pub ledger: StateMut<'info, Ledger>,
                /// Where the berth is paid.
                #[account(mut, distinct)]
                pub purse: UncheckedAccount<'info>,
                pub keeper: Signer<'info>,
            }
        });
        assert!(out.contains("AccountGroup<'info>forBerth<'info>"), "{out}");
        assert!(out.contains("constCOUNT:usize=3usize;"), "{out}");
        // Only the marked field is compared: the second account of each
        // group.
        assert!(
            out.contains("constDISTINCT:&'static[usize]=&[1usize];"),
            "{out}"
        );
        assert!(
            out.contains("let[ledger,purse,keeper,..]=accounts"),
            "{out}"
        );
        // A field marked `mut` leaves the flag to a wrapper that tests it.
        assert!(
            out.contains(
                "iffalse||!<StateMut<'info,Ledger>as::hopper::__runtime::ChoiceArm<'info>>::WRITES{"
            ),
            "{out}"
        );
        // A field that is not marked may not write.
        assert!(
            out.contains(
                "const_:()=::core::assert!(!<Signer<'static>as::hopper::__runtime::ChoiceArm<'static>>::WRITES,"
            ),
            "{out}"
        );
        assert!(
            out.contains("letledger:StateMut<'info,Ledger>=<StateMut<'info,Ledger>as"),
            "{out}"
        );
    }

    #[test]
    fn the_keys_name_each_field_and_know_what_signs() {
        let out = expanded(quote! {
            struct Berth<'info> {
                #[account(mut)]
                ledger: StateMut<'info, Ledger>,
                /// Where the berth is paid.
                keeper: Signer<'info>,
                #[account(signer)]
                dock: UncheckedAccount<'info>,
                agent: OneOf<Agent<'info>>,
            }
        });
        assert!(out.contains("structBerthKeys{"), "{out}");
        assert!(
            out.contains("publedger:::hopper::__runtime::Address,"),
            "{out}"
        );
        assert!(out.contains("pubagent:AgentKey,"), "{out}");
        assert!(out.contains("Wheretheberthispaid."), "{out}");
        assert!(out.contains("GroupKeysforBerthKeys"), "{out}");
        // What the manifest says of the group: its name, and each account
        // with the flags its key is passed with.
        assert!(out.contains("constNAME:&'staticstr=\"Berth\";"), "{out}");
        assert!(
            out.contains(
                "GroupAccount{name:\"ledger\",writable:true,signer:false||<StateMut<'static,Ledger>\
                 as::hopper::__runtime::ChoiceArm<'static>>::SIGNS,variants:&[],address:::core::option::Option::None,}"
            ),
            "{out}"
        );
        assert!(
            out.contains(
                "GroupAccount{name:\"dock\",writable:false,signer:true||<UncheckedAccount<'static>\
                 as::hopper::__runtime::ChoiceArm<'static>>::SIGNS,variants:&[],address:::core::option::Option::None,}"
            ),
            "{out}"
        );
        // A choice signs when the variant passed does, which only the
        // caller knows. The row carries the variants for a client to ask,
        // and signs by itself when every one of them does.
        assert!(
            out.contains(
                "GroupAccount{name:\"agent\",writable:false,signer:false||::hopper::__runtime::\
                 choice::ChoiceVariant::every_one_signs(<Agent<'static>as::hopper::__runtime::\
                 AccountChoice<'static>>::VARIANTS),variants:<Agent<'static>\
                 as::hopper::__runtime::AccountChoice<'static>>::VARIANTS,address:::core::option::Option::None,}"
            ),
            "{out}"
        );
        // No field is marked, so nothing is compared.
        assert!(out.contains("constDISTINCT:&'static[usize]=&[];"), "{out}");
        assert!(
            out.contains(
                "self.keeper,false||<Signer<'static>as::hopper::__runtime::ChoiceArm<'static>>::SIGNS,false)"
            ),
            "{out}"
        );
        assert!(
            out.contains("self.dock,true||<UncheckedAccount<'static>as"),
            "{out}"
        );
        assert!(
            out.contains("::hopper::__runtime::choice_meta(&self.agent,false,false)"),
            "{out}"
        );
        // The choice is not marked, so none of its variants may write.
        assert!(
            out.contains(
                "const_:()=::core::assert!(!<Agent<'static>as::hopper::__runtime::AccountChoice<'static>>::WRITES,"
            ),
            "{out}"
        );
        // A choice binds through the field helpers, flags first.
        assert!(
            out.contains("check_choice_flags::<Agent<'info>,false,false>(agent)?;"),
            "{out}"
        );
        assert!(
            out.contains("choose_for_field::<Agent<'info>,false>("),
            "{out}"
        );
    }

    #[test]
    fn rules_run_on_the_bound_group_with_their_own_errors() {
        let out = expanded(quote! {
            struct Berth<'info> {
                #[account(mut, constraint = ledger.keeper == *keeper.address() @ Harbor::NotKeeper)]
                ledger: StateMut<'info, Ledger>,
                #[account(address = HARBOR_PURSE, constraint = keeper.lamports() > 0)]
                keeper: Signer<'info>,
            }
        });
        assert!(
            out.contains("letSelf{ledger,keeper}=&__hopper_group;"),
            "{out}"
        );
        assert!(
            out.contains("if!(ledger.keeper==*keeper.address()){return::core::result::Result::Err((Harbor::NotKeeper).into());}"),
            "{out}"
        );
        // An unnamed failure carries the field's place in the group.
        assert!(
            out.contains("::hopper::__runtime::ProgramError::Custom(49153u32)"),
            "{out}"
        );
        assert!(
            out.contains("ifkeeper.address()!=&(HARBOR_PURSE){return::core::result::Result::Err(::hopper::__runtime::ProgramError::InvalidAccountData);}"),
            "{out}"
        );
        // The address is tested before the account is bound.
        let address = out.find("ifkeeper.address()!=").unwrap();
        let bound = out.find("letkeeper:Signer<'info>=").unwrap();
        assert!(address < bound, "{out}");
    }

    /// The export is told each account the group fixes the address of: a
    /// constant, a literal, and the program a `Program` field is. An
    /// address that reads another account is not one, and neither is a
    /// choice.
    #[test]
    fn the_keys_report_the_addresses_the_group_fixes() {
        let out = expanded(quote! {
            struct Sluice<'info> {
                #[account(mut)]
                gate: StateMut<'info, Gate>,
                #[account(address = TOLL_HOUSE)]
                toll_house: UncheckedAccount<'info>,
                #[account(address = hopper::address!("11111111111111111111111111111111"))]
                ledger_of_record: UncheckedAccount<'info>,
                #[account(address = gate.keeper)]
                keeper: UncheckedAccount<'info>,
                #[account(address = canal::WARDEN)]
                warden: OneOf<Warden<'info>>,
                pump: Program<'info, Pump>,
            }
        });
        assert!(
            out.contains(
                "#[cfg(not(target_os=\"solana\"))]fnfixed_addresses(emit:&mutdynFnMut(&'staticstr,&[u8])){"
            ),
            "{out}"
        );
        assert!(
            out.contains(
                "emit(\"toll_house\",::core::convert::AsRef::<[u8]>::as_ref(&(TOLL_HOUSE)));"
            ),
            "{out}"
        );
        let zeros = "0u8,".repeat(32);
        let zeros = zeros.trim_end_matches(',');
        assert!(
            out.contains(&format!(
                "emit(\"ledger_of_record\",::core::convert::AsRef::<[u8]>::as_ref(&([{zeros}])));"
            )),
            "{out}"
        );
        assert!(
            out.contains(
                "emit(\"pump\",::core::convert::AsRef::<[u8]>::as_ref(&(<Pumpas::hopper::__runtime::ProgramId>::ID)));"
            ),
            "{out}"
        );
        assert!(!out.contains("emit(\"keeper\""), "{out}");
        assert!(!out.contains("emit(\"warden\""), "{out}");
        assert!(!out.contains("emit(\"gate\""), "{out}");
        // Every row is compiled without an address. The export writes it.
        assert_eq!(
            out.matches("address:::core::option::Option::None,").count(),
            6
        );

        // A group that fixes nothing keeps the trait's own hook.
        let plain = expanded(quote! {
            struct Berth<'info> {
                #[account(mut)]
                ledger: StateMut<'info, Ledger>,
                #[account(address = ledger.keeper)]
                keeper: Signer<'info>,
            }
        });
        assert!(!plain.contains("fixed_addresses"), "{plain}");
    }

    #[test]
    fn what_is_not_a_group_is_refused_with_the_reason() {
        assert!(
            refused(quote! { enum Berth<'info> { A(Signer<'info>) } }).contains("goes on a struct")
        );
        assert!(refused(quote! { struct Berth<'info>(Signer<'info>); }).contains("named fields"));
        assert!(
            refused(quote! { struct Berth { keeper: Signer } }).contains("exactly one lifetime")
        );
        assert!(
            refused(quote! { struct Berth<'info, T> { keeper: Signer<'info>, other: T } })
                .contains("no type or const parameters")
        );
        assert!(refused(quote! { struct Berth<'info> {} }).contains("at least one account"));
        assert!(refused(quote! {
            struct Berth<'info> {
                #[account(init, payer = keeper)]
                ledger: StateMut<'info, Ledger>,
            }
        })
        .contains("`init` is not something a field of an account group declares"));
        assert!(refused(quote! {
            struct Berth<'info> {
                #[cfg(feature = "wide")]
                keeper: Signer<'info>,
            }
        })
        .contains("cannot be compiled out"));
        assert!(refused(quote! {
            struct Berth<'info> { keeper: Option<Signer<'info>> }
        })
        .contains("`keeper` is optional"));
        assert!(refused(quote! {
            struct Berth<'info> { inner: [Leg<'info>; 2] }
        })
        .contains("`inner` is an array"));
        assert!(refused(quote! {
            struct Berth<'info> { legs: Rest<Leg<'info>, 2> }
        })
        .contains("`legs` is a `Rest`"));
        assert!(refused(quote! {
            struct Berth<'info> { legs: InTurn<'info, Leg<'info>, 2> }
        })
        .contains("`legs` is an `InTurn`"));
        assert!(refused(quote! {
            struct Berth<'info> {
                #[account(address = A, address = B)]
                keeper: Signer<'info>,
            }
        })
        .contains("`address` is given twice"));
    }
}
