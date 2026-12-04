//! Named CPI selectors use the same flattened offsets as account validation.

use super::{composite_spec_ty, option_inner_type, ContextField};
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{Ident, Result, Type, TypePath, Visibility};

fn composite_slots_ty(ty: &Type) -> Result<TokenStream> {
    match ty {
        Type::Path(TypePath { qself: None, path }) => {
            let mut path = path.clone();
            let last = path.segments.last_mut().ok_or_else(|| {
                syn::Error::new_spanned(ty, "composite context type must be a named path")
            })?;
            last.ident = format_ident!("{}CpiSlots", last.ident);
            last.arguments = syn::PathArguments::None;
            Ok(quote! { #path })
        }
        _ => Err(syn::Error::new_spanned(
            ty,
            "composite context type must be a named path",
        )),
    }
}

/// The generated selector tree is a constant, not a runtime account
/// wrapper. A composite's selectors are rebased by its flattened offset,
/// exactly like its validators.
pub(super) fn generate(
    name: &Ident,
    vis: &Visibility,
    fields: &[ContextField],
    offsets: &[TokenStream],
    count: &TokenStream,
) -> Result<(TokenStream, TokenStream, TokenStream)> {
    let slots_ty = format_ident!("{}CpiSlots", name);
    let mut declarations = Vec::new();
    let mut values = Vec::new();

    for field in fields {
        let field_name = &field.name;
        let offset = &offsets[field.index];
        if field.attr.composite {
            let inner = composite_spec_ty(&field.ty)?;
            let inner_slots = composite_slots_ty(&field.ty)?;
            declarations.push(quote! { pub #field_name: #inner_slots });
            values.push(quote! {
                #field_name: #inner::__hopper_cpi_slots_at(__hopper_cpi_base + #offset)
            });
        } else {
            let optional = option_inner_type(&field.ty).is_some();
            declarations.push(quote! { pub #field_name: ::hopper::cpi::CpiSlot });
            values.push(quote! {
                #field_name: ::hopper::cpi::CpiSlot::new(
                    __hopper_cpi_base + #offset,
                    #optional,
                )
            });
        }
    }

    let items = quote! {
        /// Named source slots for this account context's CPI plans.
        #[derive(Clone, Copy)]
        #vis struct #slots_ty {
            #( #declarations, )*
        }
    };

    let spec_items = quote! {
        /// Source slots relative to this context, including flattened
        /// composite members. Select the callee privileges explicitly.
        pub const CPI_SLOTS: #slots_ty = Self::__hopper_cpi_slots_at(0);

        #[doc(hidden)]
        pub const fn __hopper_cpi_slots_at(__hopper_cpi_base: usize) -> #slots_ty {
            let _ = __hopper_cpi_base;
            #slots_ty {
                #( #values, )*
            }
        }
    };

    let bound_items = quote! {
        /// Prepare a CPI using slots relative to this bound context.
        ///
        /// Only the declared account range is visible to the plan. A
        /// generated optional selector refuses an absent source account.
        /// The plan retains immutable topology, not a live borrow or
        /// permission decision. Every call still checks current state.
        #[inline]
        #vis fn with_cpi_plan<'__hopper_call, __HopperR, const __HOPPER_N: usize>(
            &'__hopper_call self,
            program_id: &'__hopper_call ::hopper::prelude::Address,
            plan: &::hopper::cpi::CpiPlan<__HOPPER_N>,
            f: impl ::core::ops::FnOnce(
                &::hopper::cpi::PreparedCpi<'_, '__hopper_call, __HOPPER_N>,
            ) -> ::core::result::Result<__HopperR, ::hopper::__runtime::ProgramError>,
        ) -> ::core::result::Result<__HopperR, ::hopper::__runtime::ProgramError>
        where
            'a: '__hopper_call,
        {
            let accounts = self.ctx.accounts().get(__HOPPER_BASE..)
                .ok_or(::hopper::__runtime::ProgramError::NotEnoughAccountKeys)?;
            let count = ::core::cmp::min(accounts.len(), #count);
            plan.with_bound_for_caller(
                self.ctx.program_id(),
                program_id,
                &accounts[..count],
                f,
            )
        }

        /// Prepare a callee contract with intentional writable aliases.
        /// Source presence, scope and live CPI checks are unchanged.
        #[inline]
        #vis fn with_cpi_plan_allow_aliases<'__hopper_call, __HopperR, const __HOPPER_N: usize>(
            &'__hopper_call self,
            program_id: &'__hopper_call ::hopper::prelude::Address,
            plan: &::hopper::cpi::CpiPlan<__HOPPER_N>,
            f: impl ::core::ops::FnOnce(
                &::hopper::cpi::PreparedCpi<'_, '__hopper_call, __HOPPER_N>,
            ) -> ::core::result::Result<__HopperR, ::hopper::__runtime::ProgramError>,
        ) -> ::core::result::Result<__HopperR, ::hopper::__runtime::ProgramError>
        where
            'a: '__hopper_call,
        {
            let accounts = self.ctx.accounts().get(__HOPPER_BASE..)
                .ok_or(::hopper::__runtime::ProgramError::NotEnoughAccountKeys)?;
            let count = ::core::cmp::min(accounts.len(), #count);
            plan.with_bound_allow_aliases_for_caller(
                self.ctx.program_id(),
                program_id,
                &accounts[..count],
                f,
            )
        }
    };

    Ok((items, spec_items, bound_items))
}
