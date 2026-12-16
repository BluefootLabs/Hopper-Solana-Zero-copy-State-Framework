//! `#[derive(OneOf)]`: an enum of account wrappers one slot may bind as.

use proc_macro2::{TokenStream, TokenTree};
use quote::{format_ident, quote};
use syn::{Data, DeriveInput, Fields, GenericParam, Lifetime, Result, Type};

/// The most arms a choice may have. Each arm is tried in turn, so a long
/// list is a slow one.
const MAX_ARMS: usize = 16;

/// One variant: its name and the wrapper it holds.
struct Arm<'a> {
    variant: &'a syn::Ident,
    ty: &'a Type,
    docs: Vec<&'a syn::Attribute>,
}

/// `tokens` with every use of the lifetime `from` written `'static`.
pub(crate) fn with_static(tokens: TokenStream, from: &Lifetime) -> TokenStream {
    let mut out = Vec::new();
    let mut after_tick = false;
    for token in tokens {
        match token {
            TokenTree::Ident(ident) if after_tick && ident == from.ident => {
                out.push(TokenTree::Ident(proc_macro2::Ident::new(
                    "static",
                    ident.span(),
                )));
                after_tick = false;
            }
            TokenTree::Group(group) => {
                let mut inner =
                    proc_macro2::Group::new(group.delimiter(), with_static(group.stream(), from));
                inner.set_span(group.span());
                out.push(TokenTree::Group(inner));
                after_tick = false;
            }
            TokenTree::Punct(punct) => {
                after_tick = punct.as_char() == '\'';
                out.push(TokenTree::Punct(punct));
            }
            other => {
                after_tick = false;
                out.push(other);
            }
        }
    }
    out.into_iter().collect()
}

pub fn expand(input: TokenStream) -> Result<TokenStream> {
    let input: DeriveInput = syn::parse2(input)?;
    let name = &input.ident;
    let vis = &input.vis;

    let Data::Enum(data) = &input.data else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "`#[derive(OneOf)]` goes on an enum whose variants each hold one account wrapper, \
             such as `Open(StateMut<'info, Position>)`",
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
            "a `OneOf` enum takes exactly one lifetime, the one its account wrappers borrow \
             for: `enum Position<'info> { .. }`",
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
            "a `OneOf` enum takes one lifetime and no type or const parameters",
        ));
    }

    if data.variants.is_empty() {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "a `OneOf` enum needs at least one variant",
        ));
    }
    if data.variants.len() > MAX_ARMS {
        return Err(syn::Error::new_spanned(
            &input.ident,
            format!(
                "a `OneOf` enum has at most {MAX_ARMS} variants: each is tried in turn when the \
                 context binds"
            ),
        ));
    }

    let mut arms: Vec<Arm<'_>> = Vec::with_capacity(data.variants.len());
    for variant in &data.variants {
        let Fields::Unnamed(fields) = &variant.fields else {
            return Err(syn::Error::new_spanned(
                variant,
                "a `OneOf` variant holds one account wrapper: `Open(StateMut<'info, Position>)`",
            ));
        };
        let mut held = fields.unnamed.iter();
        let (Some(field), None) = (held.next(), held.next()) else {
            return Err(syn::Error::new_spanned(
                variant,
                "a `OneOf` variant holds one account wrapper: `Open(StateMut<'info, Position>)`",
            ));
        };
        if variant.discriminant.is_some() {
            return Err(syn::Error::new_spanned(
                variant,
                "a `OneOf` variant takes no discriminant: which arm binds is decided by the \
                 account, in the order the variants are written",
            ));
        }
        if let Some(cfg) = variant
            .attrs
            .iter()
            .find(|attr| attr.path().is_ident("cfg"))
        {
            return Err(syn::Error::new_spanned(
                cfg,
                "a `OneOf` variant cannot be compiled out: the order of the variants is the \
                 order accounts are tried in, and a build that drops one binds differently. Put \
                 the `cfg` on the whole enum",
            ));
        }
        arms.push(Arm {
            variant: &variant.ident,
            ty: &field.ty,
            docs: variant
                .attrs
                .iter()
                .filter(|attr| attr.path().is_ident("doc"))
                .collect(),
        });
    }

    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    let arm = quote! { ::hopper::__runtime::ChoiceArm<#info> };
    let view = quote! { &#info ::hopper::__runtime::AccountView<#info> };

    // The `#[check]` rules of an arm's layout. The probe is the checking
    // call when the arm loads a layout that declares rules and nothing for
    // any other arm. It resolves here, where the arm's type is concrete,
    // and it goes by the type, so an alias of a wrapper keeps its rules.
    let probe = |arm_of: &Arm<'_>, call: TokenStream| -> TokenStream {
        let ty = arm_of.ty;
        quote! {{
            #[allow(unused_imports)]
            use ::hopper::__runtime::choice::{CheckArmRules as _, NoArmRules as _};
            let rules =
                &::hopper::__runtime::choice::ArmRules::<#ty>(::core::marker::PhantomData);
            rules.#call
        }}
    };
    // On an account that was admitted and is not bound: `validate()`.
    let rules_of = |arm_of: &Arm<'_>| probe(arm_of, quote!(check_admitted(account)));
    // On the bound arm: a held arm's rules read the value it holds.
    let rules_hook = |arm_of: &Arm<'_>| -> TokenStream {
        let ty = arm_of.ty;
        let rules = probe(arm_of, quote!(check_bound(bound)));
        quote! { |bound: &#ty| #rules }
    };

    let (last, earlier) = arms.split_last().expect("at least one variant");

    let writes = arms.iter().map(|arm_of| {
        let ty = arm_of.ty;
        quote! { <#ty as #arm>::WRITES }
    });
    let every_arm_writes = writes.clone();
    let order_checks = earlier.iter().map(|arm_of| {
        let ty = arm_of.ty;
        let message = format!(
            "`{name}::{}` admits every account, so no variant after it could bind: move it to \
             the end",
            arm_of.variant
        );
        quote! { ::core::assert!(!<#ty as #arm>::ADMITS_ANY, #message); }
    });

    let admit_earlier = earlier.iter().map(|arm_of| {
        let ty = arm_of.ty;
        let rules = rules_of(arm_of);
        quote! {
            if <#ty as #arm>::is_admitted(account, program_id)? {
                return #rules;
            }
        }
    });
    let choose_earlier = earlier.iter().map(|arm_of| {
        let ty = arm_of.ty;
        let variant = arm_of.variant;
        let hook = rules_hook(arm_of);
        quote! {
            if let ::core::option::Option::Some(bound) =
                <#ty as #arm>::bind_if_admitted(account, program_id, #hook)?
            {
                return ::core::result::Result::Ok(Self::#variant(bound));
            }
        }
    });
    // What the manifest says of each variant: its name, and whether an
    // account passed as it signs.
    let variant_rows = arms.iter().map(|arm_of| {
        let ty = arm_of.ty;
        let variant = arm_of.variant.to_string();
        quote! {
            ::hopper::__runtime::choice::ChoiceVariant {
                name: #variant,
                signer: <#ty as #arm>::SIGNS,
            }
        }
    });
    let account_arms = arms.iter().map(|arm_of| {
        let ty = arm_of.ty;
        let variant = arm_of.variant;
        quote! { Self::#variant(bound) => <#ty as #arm>::view(bound), }
    });

    let last_ty = last.ty;
    let last_variant = last.variant;
    let last_rules = rules_of(last);
    let last_hook = rules_hook(last);

    // The caller's side: the same variants over an address.
    let key_name = format_ident!("{}Key", name);
    let key_doc = format!(
        "Which variant of [`{name}`] an instruction passes, and the address it passes for it.\n\n\
         A context with a `OneOf<{name}>` field asks for one of these in its keys struct, so \
         the instruction is built with the signer flag that variant needs."
    );
    let key_variants = arms.iter().map(|arm_of| {
        let variant = arm_of.variant;
        let docs = &arm_of.docs;
        quote! { #(#docs)* #variant(::hopper::__runtime::Address) }
    });
    let key_addresses = arms.iter().map(|arm_of| {
        let variant = arm_of.variant;
        quote! { Self::#variant(address) => address, }
    });
    let key_signs = arms.iter().map(|arm_of| {
        let variant = arm_of.variant;
        let ty = arm_of.ty;
        let ty = with_static(quote!(#ty), info);
        quote! {
            Self::#variant(_) => <#ty as ::hopper::__runtime::ChoiceArm<'static>>::SIGNS,
        }
    });

    // What each arm can hold, for the program-wide layout comparison.
    let layout_rows = arms.iter().map(|arm_of| {
        let ty = arm_of.ty;
        let ty = with_static(quote!(#ty), info);
        quote! { <#ty as ::hopper::__runtime::ChoiceArm<'static>>::LAYOUT }
    });

    // The order of the variants is checked where the enum is written, so a
    // choice a handler makes itself is checked as well as one a context
    // declares.
    let checked_here = with_static(quote!(#name #ty_generics), info);

    Ok(quote! {
        const _: () = {
            let _ = <#checked_here as ::hopper::__runtime::AccountChoice<'static>>::WRITES;
        };

        impl #impl_generics ::hopper::__runtime::AccountChoice<#info> for #name #ty_generics
        #where_clause
        {
            const WRITES: bool = {
                #(#order_checks)*
                false #(|| #writes)*
            };

            const EVERY_ARM_WRITES: bool = true #(&& #every_arm_writes)*;

            const VARIANTS: &'static [::hopper::__runtime::choice::ChoiceVariant] =
                &[#(#variant_rows),*];

            const LAYOUTS: &'static [
                ::core::option::Option<::hopper::__runtime::layout::LayoutFacts>
            ] = &[#(#layout_rows),*];

            #[inline(always)]
            fn admit(
                account: #view,
                program_id: &::hopper::__runtime::Address,
            ) -> ::hopper::__runtime::ProgramResult {
                #(#admit_earlier)*
                <#last_ty as #arm>::admits(account, program_id)?;
                #last_rules
            }

            #[inline(always)]
            fn choose(
                account: #view,
                program_id: &::hopper::__runtime::Address,
            ) -> ::core::result::Result<Self, ::hopper::__runtime::ProgramError> {
                #(#choose_earlier)*
                ::core::result::Result::Ok(Self::#last_variant(
                    <#last_ty as #arm>::bind(account, program_id, #last_hook)?,
                ))
            }

            #[inline(always)]
            fn account(&self) -> #view {
                match self {
                    #(#account_arms)*
                }
            }
        }

        #[doc = #key_doc]
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #vis enum #key_name {
            #(#key_variants,)*
        }

        impl ::hopper::__runtime::ChoiceKey for #key_name {
            #[inline(always)]
            fn address(&self) -> &::hopper::__runtime::Address {
                match self {
                    #(#key_addresses)*
                }
            }

            #[inline(always)]
            fn signs(&self) -> bool {
                match self {
                    #(#key_signs)*
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The expansion with every space taken out, so a test reads the same
    /// however the token printer spaces its output.
    fn expanded(input: TokenStream) -> String {
        expand(input)
            .unwrap()
            .to_string()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect()
    }

    fn refused(input: TokenStream) -> String {
        expand(input).unwrap_err().to_string()
    }

    const ARM: &str = "as::hopper::__runtime::ChoiceArm<'info>>";

    #[test]
    fn arms_are_tried_in_the_order_written_and_the_last_reports() {
        let out = expanded(quote! {
            pub enum Position<'info> {
                Long(StateMut<'info, LongPosition>),
                Short(StateMut<'info, ShortPosition>),
                Empty(SystemAccount<'info>),
            }
        });
        let choose = &out[out.find("fnchoose").expect("choose is written")..];
        let long = choose
            .find(&format!(
                "<StateMut<'info,LongPosition>{ARM}::bind_if_admitted"
            ))
            .expect("the first arm is tried");
        let short = choose
            .find(&format!(
                "<StateMut<'info,ShortPosition>{ARM}::bind_if_admitted"
            ))
            .expect("the second arm is tried");
        assert!(long < short);
        // The last arm's own result is the choice's when nothing admitted.
        assert!(out.contains(&format!(
            "Self::Empty(<SystemAccount<'info>{ARM}::bind(account,program_id,"
        )));
        assert!(out.contains("return::core::result::Result::Ok(Self::Long(bound))"));
        // Two arms write and one does not, so the field keeps its own test
        // of the writable flag. The constant says which it is.
        assert!(out.contains(&format!(
            "constEVERY_ARM_WRITES:bool=true&&<StateMut<'info,LongPosition>{ARM}::WRITES\
             &&<StateMut<'info,ShortPosition>{ARM}::WRITES\
             &&<SystemAccount<'info>{ARM}::WRITES;"
        )));
        assert!(out.contains("Self::Short(bound)=>"));
        // Nothing the derive writes into a program is `unsafe`.
        assert!(!out.contains("unsafe"));
    }

    #[test]
    fn a_layout_arm_enforces_its_rules_and_another_arm_has_none() {
        let out = expanded(quote! {
            enum Authority<'info> {
                Council(State<'info, Council>),
                Wallet(Signer<'info>),
            }
        });
        // Both paths, `admit` and `choose`, ask each arm for its rules, by
        // the arm's type. Which arms have any is the compiler's to answer.
        const PROBE: &str = "letrules=&::hopper::__runtime::choice::ArmRules::";
        assert_eq!(
            out.matches(&format!("{PROBE}<State<'info,Council>>("))
                .count(),
            2
        );
        assert_eq!(out.matches(&format!("{PROBE}<Signer<'info>>(")).count(), 2);
        let admit = &out[out.find("fnadmit").unwrap()..out.find("fnchoose").unwrap()];
        // An admitted `Council` returns what its rules say, and is not
        // passed on to the wallet arm.
        assert!(admit.contains(&format!(
            "if<State<'info,Council>{ARM}::is_admitted(account,program_id)?{{return{{"
        )));
        assert!(admit.contains("rules.check_admitted(account)"));
        // Where the arm binds, the rules read the bound arm, so a held
        // layout is validated once.
        let choose = &out[out.find("fnchoose").unwrap()..];
        assert!(choose.contains(&format!(
            "<State<'info,Council>{ARM}::bind_if_admitted(account,program_id,\
             |bound:&State<'info,Council>|{{"
        )));
        assert!(choose.contains("rules.check_bound(bound)"));
        assert!(!choose.contains("check_admitted"));
    }

    #[test]
    fn an_arm_that_admits_everything_is_checked_to_be_last() {
        let out = expanded(quote! {
            enum Target<'info> {
                Known(State<'info, Config>),
                Other(UncheckedAccount<'info>),
            }
        });
        // Only the arms before the last are tested. The test is part of a
        // constant, and the enum evaluates that constant where it is
        // written, so a handler that calls `choose` itself is covered too.
        assert!(out.contains(
            "const_:()={let_=<Target<'static>\
             as::hopper::__runtime::AccountChoice<'static>>::WRITES;};"
        ));
        assert!(out.contains(&format!("assert!(!<State<'info,Config>{ARM}::ADMITS_ANY")));
        assert!(!out.contains(&format!("<UncheckedAccount<'info>{ARM}::ADMITS_ANY")));
        assert!(out.contains("`Target::Known`admitseveryaccount"));
    }

    #[test]
    fn the_callers_side_names_the_arm_and_knows_which_ones_sign() {
        let out = expanded(quote! {
            pub(crate) enum Authority<'info> {
                /// A wallet that signs.
                Wallet(Signer<'info>),
                Council(State<'info, Council>),
            }
        });
        assert!(out.contains("#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub(crate)enumAuthorityKey{"));
        assert!(out.contains("Wallet(::hopper::__runtime::Address),"));
        assert!(out.contains("Council(::hopper::__runtime::Address),"));
        // A variant keeps the documentation it was written with.
        assert!(out.contains("Awalletthatsigns."));
        assert!(out.contains("impl::hopper::__runtime::ChoiceKeyforAuthorityKey{"));
        // The key type has no lifetime, so each arm is named at `'static`.
        assert!(out.contains(
            "Self::Wallet(_)=><Signer<'static>as::hopper::__runtime::ChoiceArm<'static>>::SIGNS,"
        ));
        assert!(out.contains(
            "Self::Council(_)=>\
             <State<'static,Council>as::hopper::__runtime::ChoiceArm<'static>>::SIGNS,"
        ));
    }

    #[test]
    fn what_is_not_an_enum_of_single_wrappers_is_refused_with_the_shape() {
        assert!(
            refused(quote! { struct Position<'info> { a: Signer<'info> } })
                .contains("goes on an enum")
        );
        assert!(refused(quote! { enum Position { A(Signer<'static>) } })
            .contains("exactly one lifetime"));
        assert!(
            refused(quote! { enum Position<'a, 'b> { A(Signer<'a>), B(Signer<'b>) } })
                .contains("exactly one lifetime")
        );
        assert!(
            refused(quote! { enum Position<'info, T> { A(Account<'info, T>) } })
                .contains("no type or const parameters")
        );
        assert!(refused(quote! { enum Position<'info> {} }).contains("at least one variant"));
        assert!(
            refused(quote! { enum Position<'info> { A, B(Signer<'info>) } })
                .contains("holds one account wrapper")
        );
        assert!(
            refused(quote! { enum Position<'info> { A(Signer<'info>, Signer<'info>) } })
                .contains("holds one account wrapper")
        );
        assert!(
            refused(quote! { enum Position<'info> { A { a: Signer<'info> } } })
                .contains("holds one account wrapper")
        );
        assert!(refused(quote! {
            enum Position<'info> {
                A(Signer<'info>),
                #[cfg(feature = "wide")]
                B(SystemAccount<'info>),
            }
        })
        .contains("cannot be compiled out"));
    }
}
