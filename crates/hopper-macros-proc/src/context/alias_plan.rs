//! Compile cross-context alias checks from rebased mutable-role summaries.

use super::{
    classify_wrapper, composite_spec_ty, fixed_role_address, layout_type_for_field,
    option_inner_type, skips_layout_validation, token_creation, with_lifetimes, ContextField,
    WrapperKind,
};
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{Ident, Result, Type};

pub(super) fn writable_leaf(field: &ContextField) -> bool {
    !field.attr.composite
        && (field.attr.is_mut
            || !field.attr.mut_segments.is_empty()
            || !field.attr.tail_segments.is_empty()
            || field.attr.epoch_migrate)
}

/// The layout whose exact header check admits this role, when that check is
/// all its validator does to the account data.
///
/// A role that is created, zeroed, migrated or healed while the context
/// binds has no such layout: its data is not yet, or not only, what the
/// header check of its type accepts. Neither has a role without a Hopper
/// layout. The field validator reports which branch it took, and
/// `expand_inner` refuses to expand if the two ever disagree.
pub(super) fn layout_witness(field: &ContextField) -> Option<Type> {
    let attr = &field.attr;
    if attr.composite
        || attr.init
        || attr.init_if_needed
        || attr.zero
        || attr.migrate.is_some()
        || attr.epoch_migrate
    {
        return None;
    }
    let effective = option_inner_type(&field.ty).unwrap_or(&field.ty);
    match classify_wrapper(effective) {
        Some(WrapperKind::Account { inner, .. }) => Some(inner),
        Some(_) => None,
        None if skips_layout_validation(effective) => None,
        None => Some(effective.clone()),
    }
}

/// The first seed of `field`, when it is spelled as a layout's bound seed:
/// `Counter::BOUND_SEED`. The layout it belongs to is settled when the
/// program compiles, from the bytes.
fn bound_seed(field: &ContextField) -> Option<&syn::Expr> {
    if field.attr.seeds_program.is_some() {
        return None;
    }
    let first = field.attr.seeds.as_ref()?.first()?;
    let syn::Expr::Path(path) = super::address_recipes::inner(first) else {
        return None;
    };
    let segments = &path.path.segments;
    (path.qself.is_none() && segments.len() > 1 && segments.last()?.ident == "BOUND_SEED")
        .then_some(first)
}

/// Whether the account `field` names is one of the program's own layouts:
/// no other program owns it, and it is no token account or mint.
fn names_own_layout(field: &ContextField) -> bool {
    let attr = &field.attr;
    attr.owner.is_none()
        && attr.owner_any.is_empty()
        && token_creation(attr).is_none()
        && attr.token_mint.is_none()
        && attr.mint_authority.is_none()
        && attr.mint_decimals.is_none()
        && attr.associated_token_mint.is_none()
}

/// Every layout the context names, for the program's check that the stored
/// check of none admits an account of another, and one item per typed
/// field that holds a layout with nothing stored to its bound seed.
///
/// The first is a constant of the context, read where `#[program]`
/// compares the layouts of all its contexts. The second stands beside the
/// context. Neither is read at run time.
pub(super) fn layout_table(
    fields: &[ContextField],
    groups: &[TokenStream],
    managed: bool,
) -> Result<(TokenStream, TokenStream)> {
    let mut own = Vec::new();
    let mut arms = Vec::new();
    let mut nested = Vec::new();
    let mut bound = Vec::new();
    for field in fields {
        if field.attr.composite {
            let inner = composite_spec_ty(&field.ty)?;
            nested.push(quote! { &#inner::__HOPPER_LAYOUTS });
            continue;
        }
        let effective = option_inner_type(&field.ty).unwrap_or(&field.ty);
        if let Some(WrapperKind::OneOf { choice }) = classify_wrapper(effective) {
            let choice = with_lifetimes(quote!(#choice), "static");
            arms.push(quote! {
                <#choice as ::hopper::__runtime::AccountChoice<'static>>::LAYOUTS
            });
            continue;
        }
        if !names_own_layout(field) {
            continue;
        }
        let Some(layout) = layout_type_for_field(field) else {
            continue;
        };
        let name = quote!(#layout).to_string().replace(' ', "");
        let layout = with_lifetimes(quote!(#layout), "static");
        let facts = quote! { ::hopper::__runtime::layout::layout_facts::<#layout>(#name) };
        let seed = if field.attr.managed_first {
            let first = &field.attr.seeds.as_ref().expect("managed seed")[0];
            // A stored-key layout can also be used by roles that omit
            // the seeds. Only a counter relies on this word for every load.
            own.push(quote! {
                ::hopper::__runtime::layout::LayoutFacts {
                    bound_seed: if <#layout as ::hopper::__runtime::LayoutContract>::SEED_PARTS.is_empty()
                        && ::hopper::__runtime::layout::managed_first::<#layout>() { #first } else { &[] },
                    ..#facts
                }
            });
            quote! {
                if ::hopper::__runtime::layout::managed_first::<#layout>() {
                    ::core::option::Option::Some(#first)
                } else {
                    ::core::option::Option::None
                }
            }
        } else if let Some(first) = bound_seed(field) {
            own.push(quote! {
                ::hopper::__runtime::layout::LayoutFacts { bound_seed: #first, ..#facts }
            });
            quote!(::core::option::Option::Some(#first))
        } else {
            own.push(facts);
            if managed {
                let message = format!(
                    "`{name}` stores no tag. Start `{}`'s seeds with a constant word, or use `#[hopper::account]` to retain the original header",
                    field.name
                );
                bound.push(quote! {
                    const _: () = ::core::assert!(
                        !<#layout as ::hopper::__runtime::LayoutContract>::TAG0 ||
                        !<#layout as ::hopper::__runtime::LayoutContract>::SEED_PARTS.is_empty(),
                        #message
                    );
                });
                // That refusal is the whole check, in the words the
                // declaration used. The general one names `BOUND_SEED`,
                // which nobody wrote here.
                continue;
            }
            quote! { ::core::option::Option::None }
        };
        bound.push(quote! {
            const _: () = ::hopper::__runtime::layout::require_bound_seed::<#layout>(#seed);
        });
    }
    Ok((
        quote! {
            #[doc(hidden)]
            pub const __HOPPER_LAYOUTS: ::hopper::__runtime::layout::LayoutTable =
                ::hopper::__runtime::layout::LayoutTable {
                    own: &[#(#own),*],
                    arms: &[#(#arms),*],
                    groups: &[#(#groups),*],
                    nested: &[#(#nested),*],
                };
        },
        quote! { #(#bound)* },
    ))
}

/// The compile-time conditions under which two roles can still be one
/// account. Each is a `bool` constant expression, and the alias comparison
/// is emitted behind their conjunction. An empty list means nothing is
/// known and the comparison is unconditional.
///
/// Two fixed addresses can alias only when they are equal. Two layouts
/// with the default header check can alias only when their identities are
/// equal. Types spelled the same are the same type and need no test.
pub(super) fn may_alias_conditions(left: &ContextField, right: &ContextField) -> Vec<TokenStream> {
    let mut conditions = Vec::new();
    if let (Some(left), Some(right)) = (fixed_role_address(left), fixed_role_address(right)) {
        conditions.push(super::const_address_equality(&left, &right));
    }
    if let (Some(left), Some(right)) = (layout_witness(left), layout_witness(right)) {
        if quote!(#left).to_string() != quote!(#right).to_string() {
            conditions.push(quote! {
                const {
                    !::hopper::__runtime::layout::layouts_never_alias::<#left, #right>()
                }
            });
        }
    }
    conditions
}

/// Each leaf records its local slot, optionality, fixed address (if proven),
/// explicitly declared duplicate target and header identity (if checked). An enclosing context rebases
/// these descriptors during const evaluation; they are not read at runtime.
pub(super) fn leaf_summary(fields: &[ContextField], offsets: &[TokenStream]) -> TokenStream {
    let roles = fields
        .iter()
        .filter(|field| writable_leaf(field))
        .map(|field| {
            let slot = &offsets[field.index];
            let optional = option_inner_type(&field.ty).is_some();
            let address = match fixed_role_address(field) {
                // The validator's own base generic is not in scope here.
                Some(expr) if !expr.to_string().contains("__HOPPER_BASE") => {
                    quote! { ::core::option::Option::Some((#expr).to_bytes()) }
                }
                _ => quote! { ::core::option::Option::None },
            };
            let duplicate = field
                .attr
                .dup
                .as_ref()
                .and_then(|target| fields.iter().find(|other| &other.name == target));
            let duplicate = match duplicate {
                Some(other) => {
                    let target = &offsets[other.index];
                    quote! { ::core::option::Option::Some(#target) }
                }
                None => quote! { ::core::option::Option::None },
            };
            let identity = match layout_witness(field) {
                Some(layout) => quote! { ::hopper::__runtime::layout::alias_identity::<#layout>() },
                None => quote! { ::core::option::Option::None },
            };
            quote! { (#slot, #optional, #address, #duplicate, #identity) }
        });
    quote! {
        #[doc(hidden)]
        #[allow(dead_code, clippy::type_complexity)]
        pub const __HOPPER_ALIAS_ROLES: &'static [(
            usize,
            bool,
            ::core::option::Option<[u8; 32]>,
            ::core::option::Option<usize>,
            ::core::option::Option<::hopper::__runtime::layout::AliasIdentity>,
        )] = &[#(#roles),*];
    }
}

/// Emit only cross-group pairs. Each group already validates its own
/// internal pairs, including intentional aliases. The two-pass const
/// builder sizes the residual table exactly: pairs proved disjoint never
/// occupy a runtime entry.
pub(super) fn cross_validator(
    name: &Ident,
    fields: &[ContextField],
    offsets: &[TokenStream],
) -> Result<TokenStream> {
    let mut groups = Vec::new();
    for field in fields.iter().filter(|field| field.attr.composite) {
        let inner = composite_spec_ty(&field.ty)?;
        let base = &offsets[field.index];
        groups.push(quote! { (#base, #inner::__HOPPER_ALIAS_ROLES) });
    }
    if groups.is_empty() {
        return Ok(TokenStream::new());
    }
    let role_ty = format_ident!("__Hopper{}AliasRole", name);
    let group_ty = format_ident!("__Hopper{}AliasGroup", name);
    let pair_ty = format_ident!("__Hopper{}AliasPair", name);
    Ok(quote! {
        #[inline(always)]
        fn __hopper_validate_cross_aliases(
            ctx: &::hopper::prelude::Context<'_>,
        ) -> ::core::result::Result<(), ::hopper::__runtime::ProgramError> {
            type #role_ty = (
                usize,
                bool,
                ::core::option::Option<[u8; 32]>,
                ::core::option::Option<usize>,
                ::core::option::Option<::hopper::__runtime::layout::AliasIdentity>,
            );
            type #group_ty = (usize, &'static [#role_ty]);
            // Third member is the optional slot whose presence matters,
            // or usize::MAX when both roles are required.
            type #pair_ty = (usize, usize, usize);

            const fn same_address(left: &[u8; 32], right: &[u8; 32]) -> bool {
                let mut i = 0;
                while i < 32 {
                    if left[i] != right[i] {
                        return false;
                    }
                    i += 1;
                }
                true
            }

            const fn plan<const N: usize>(groups: &[#group_ty]) -> (usize, [#pair_ty; N]) {
                let mut result = [(0, 0, 0); N];
                let mut count = 0;
                let mut g = 0;
                while g < groups.len() {
                    let (left_base, left_roles) = groups[g];
                    let mut h = g + 1;
                    while h < groups.len() {
                        let (right_base, right_roles) = groups[h];
                        let mut i = 0;
                        while i < left_roles.len() {
                            let left = left_roles[i];
                            let a = left_base + left.0;
                            let mut j = 0;
                            while j < right_roles.len() {
                                let right = right_roles[j];
                                let b = right_base + right.0;
                                let declared = match left.3 {
                                    ::core::option::Option::Some(slot) => left_base + slot == b,
                                    ::core::option::Option::None => false,
                                } || match right.3 {
                                    ::core::option::Option::Some(slot) => right_base + slot == a,
                                    ::core::option::Option::None => false,
                                };
                                // Unequal fixed addresses, or header
                                // identities no account satisfies together.
                                let disjoint = match (left.2, right.2) {
                                    (
                                        ::core::option::Option::Some(a),
                                        ::core::option::Option::Some(b),
                                    ) => !same_address(&a, &b),
                                    _ => false,
                                } || match (left.4, right.4) {
                                    (
                                        ::core::option::Option::Some(a),
                                        ::core::option::Option::Some(b),
                                    ) => ::hopper::__runtime::layout::identities_differ(&a, &b),
                                    _ => false,
                                };
                                if !declared && !disjoint {
                                    let optional = match (left.1, right.1) {
                                        (true, true) => if a > b { a } else { b },
                                        (true, false) => a,
                                        (false, true) => b,
                                        (false, false) => usize::MAX,
                                    };
                                    if count < N {
                                        result[count] = (a, b, optional);
                                    }
                                    count += 1;
                                }
                                j += 1;
                            }
                            i += 1;
                        }
                        h += 1;
                    }
                    g += 1;
                }
                (count, result)
            }

            const GROUPS: &[#group_ty] = &[
                (0, #name::__HOPPER_ALIAS_ROLES),
                #(#groups),*
            ];
            const COUNT: usize = plan::<0>(GROUPS).0;
            const PAIRS: [#pair_ty; COUNT] = plan::<COUNT>(GROUPS).1;
            for &(a, b, optional) in &PAIRS {
                if let ::core::result::Result::Err(error) = ctx.require_distinct_pair(a, b) {
                    if optional != usize::MAX {
                        match ctx.account(optional) {
                            ::core::result::Result::Ok(view)
                                if view.address() != ctx.program_id() => {}
                            _ => continue,
                        }
                    }
                    return ::core::result::Result::Err(error);
                }
            }
            Ok(())
        }
    })
}
