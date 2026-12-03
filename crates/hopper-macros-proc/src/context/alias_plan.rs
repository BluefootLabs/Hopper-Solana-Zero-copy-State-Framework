//! Compile cross-context alias checks from rebased mutable-role summaries.

use super::{composite_spec_ty, fixed_role_address, option_inner_type, ContextField};
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{Ident, Result};

pub(super) fn writable_leaf(field: &ContextField) -> bool {
    !field.attr.composite
        && (field.attr.is_mut
            || !field.attr.mut_segments.is_empty()
            || !field.attr.tail_segments.is_empty()
            || field.attr.epoch_migrate)
}

/// Each leaf records its local slot, optionality, fixed address (if proven)
/// and explicitly declared duplicate target. An enclosing context rebases
/// these descriptors during const evaluation; they are not read at runtime.
pub(super) fn leaf_summary(fields: &[ContextField], offsets: &[TokenStream]) -> TokenStream {
    let roles = fields.iter().filter(|field| writable_leaf(field)).map(|field| {
        let slot = &offsets[field.index];
        let optional = option_inner_type(&field.ty).is_some();
        let address = match fixed_role_address(field) {
            // The validator's own base generic is not in scope here.
            Some(expr) if !expr.to_string().contains("__HOPPER_BASE") => {
                quote! { ::core::option::Option::Some((#expr).to_bytes()) }
            }
            _ => quote! { ::core::option::Option::None },
        };
        let duplicate = field.attr.dup.as_ref().and_then(|target| {
            fields.iter().find(|other| &other.name == target)
        });
        let duplicate = match duplicate {
            Some(other) => {
                let target = &offsets[other.index];
                quote! { ::core::option::Option::Some(#target) }
            }
            None => quote! { ::core::option::Option::None },
        };
        quote! { (#slot, #optional, #address, #duplicate) }
    });
    quote! {
        #[doc(hidden)]
        #[allow(dead_code, clippy::type_complexity)]
        pub const __HOPPER_ALIAS_ROLES: &'static [(
            usize,
            bool,
            ::core::option::Option<[u8; 32]>,
            ::core::option::Option<usize>,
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
                                let disjoint = match (left.2, right.2) {
                                    (
                                        ::core::option::Option::Some(a),
                                        ::core::option::Option::Some(b),
                                    ) => !same_address(&a, &b),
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
