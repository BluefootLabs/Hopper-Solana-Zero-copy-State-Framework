use hopper_schema::fact_json::{AccountFacts, BodyLayout, Role, Step};
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use std::collections::{BTreeMap, BTreeSet};
use syn::{parse::ParseStream, Ident, LitStr, Result, Token, Type};

pub(super) struct Binding {
    name: Ident,
    bodies: Option<Vec<Type>>,
}

impl Binding {
    pub(super) fn parse(input: ParseStream<'_>) -> Result<Self> {
        let name = input.parse()?;
        if !input.peek(Token![:]) {
            return Ok(Self { name, bodies: None });
        }
        input.parse::<Token![:]>()?;
        let types;
        syn::bracketed!(types in input);
        let bodies = types.parse_terminated(|stream| stream.parse(), Token![,])?;
        Ok(Self {
            name,
            bodies: Some(bodies.into_iter().collect()),
        })
    }
}

pub(super) fn generate(
    module: &Ident,
    manifest: &serde_json::Value,
    file: &LitStr,
    bindings: &[Binding],
) -> Result<(TokenStream, TokenStream)> {
    if bindings.is_empty() {
        return Ok((TokenStream::new(), TokenStream::new()));
    }
    let json = manifest
        .get("accountFacts")
        .ok_or_else(|| syn::Error::new_spanned(file, "manifest has no accountFacts"))?;
    let contracts: AccountFacts =
        serde_json::from_value(json.clone()).map_err(|e| syn::Error::new_spanned(file, e))?;
    contracts
        .validate()
        .map_err(|e| syn::Error::new_spanned(file, e))?;
    let mut names = BTreeSet::new();
    let mut aliases = TokenStream::new();
    let mut imports = TokenStream::new();
    for binding in bindings {
        let name = &binding.name;
        if !names.insert(name.to_string()) {
            return Err(syn::Error::new_spanned(name, "account fact selected twice"));
        }
        let steps = contracts
            .get(&name.to_string())
            .ok_or_else(|| syn::Error::new_spanned(name, "account fact not found in manifest"))?;
        // Repeated uses of one wire instruction share its Rust body binding.
        // A single discriminator can intentionally accept more than one size.
        let mut shapes = BTreeMap::new();
        let mut bodies = Vec::with_capacity(steps.len());
        for step in steps {
            let next = shapes.len();
            let position = *shapes
                .entry((
                    &step.program,
                    &step.discriminator,
                    step.body_size,
                    &step.body_layout,
                ))
                .or_insert(next);
            bodies.push(format_ident!(
                "__Hopper_{}_{}_Body{}",
                module,
                name,
                position
            ));
        }
        if let Some(types) = &binding.bodies {
            if shapes.len() != types.len() {
                return Err(syn::Error::new_spanned(
                    name,
                    format!(
                        "expected {} body types in first-use order, received {}",
                        shapes.len(),
                        types.len()
                    ),
                ));
            }
        }
        for (shape, index) in shapes {
            let alias = format_ident!("__Hopper_{}_{}_Body{}", module, name, index);
            let supplied = binding
                .bodies
                .as_ref()
                .map(|types| &types[index])
                .filter(|t| !matches!(t, Type::Infer(_)));
            let described = shape
                .3
                .as_ref()
                .map(|layout| {
                    wire_type(layout, &format_ident!("{}_Wire", alias), &mut aliases, file)
                })
                .transpose()?;
            let ty = match (supplied, described) {
                (Some(ty), Some(expected)) => {
                    aliases.extend(quote! {
                        const _: () = assert!(<#ty as ::hopper::__runtime::Pod>::WIRE_SHAPE.agrees(
                            &<#expected as ::hopper::__runtime::Pod>::WIRE_SHAPE),
                            "imported account fact fields differ from the manifest");
                    });
                    quote!(#ty)
                }
                (Some(ty), None) => quote!(#ty),
                (None, Some(ty)) => ty,
                (None, None) => {
                    return Err(syn::Error::new_spanned(
                        name,
                        format!(
                    "wire layout unavailable for body {index}; bind its Rust type explicitly"),
                    ))
                }
            };
            let size = usize::from(shape.2);
            // Resolve the Rust type at the invocation site, including self:: and super:: paths.
            aliases.extend(quote! {
                #[allow(non_camel_case_types)]
                type #alias = #ty;
                const _: () = assert!(::core::mem::size_of::<#alias>() == #size &&
                    <#alias as ::hopper::hopper_core::account::FixedLayout>::SIZE == #size,
                    "imported account fact body size differs from the manifest");
            });
        }
        let items = build_steps(steps, &bodies);
        let root_body = &bodies[0];
        imports.extend(quote! {
            pub mod #name {
                #[allow(unused_imports)]
                use ::hopper::sysvar::{AccountFact, DerivedAccountFact, JoinedAccountFact, CommonOriginFact, FactRole};
                #items
                /// Type of this contract when declaring another instruction that depends on it.
                pub type Contract = Step0;
                pub type Body = super::super::super::#root_body;
            }
            pub use self::#name::STEP_0 as #name;
        });
    }
    Ok((aliases, quote! { pub mod facts { #imports } }))
}

fn wire_type(
    layout: &BodyLayout,
    name: &Ident,
    items: &mut TokenStream,
    file: &LitStr,
) -> Result<TokenStream> {
    Ok(match layout {
        BodyLayout::Atom(atom) => match atom.as_str() {
            "unit" => quote!(()),
            "i8" => quote!(i8),
            "u8" => quote!(u8),
            "address" => quote!(::hopper::__runtime::Address),
            "wireBool" => quote!(::hopper::hopper_core::abi::WireBool),
            integer => {
                // The shared schema validator recognizes only the eight fixed-width integers here.
                let ident = format_ident!("Wire{}", integer.to_ascii_uppercase());
                quote!(::hopper::hopper_core::abi::#ident)
            }
        },
        BodyLayout::Array { array, len } => {
            let element = wire_type(array, &format_ident!("{}_Element", name), items, file)?;
            quote!([#element; #len])
        }
        BodyLayout::Fields { fields } => {
            let mut declarations = Vec::new();
            for (i, field) in fields.iter().enumerate() {
                let ident = syn::parse_str::<Ident>(&field.name)
                    .or_else(|_| syn::parse_str::<Ident>(&format!("r#{}", field.name)))
                    .map_err(|_| {
                        syn::Error::new_spanned(
                            file,
                            format!("invalid Rust wire field {:?}", field.name),
                        )
                    })?;
                let ty = wire_type(
                    &field.ty,
                    &format_ident!("{}_Field{}", name, i),
                    items,
                    file,
                )?;
                declarations.push(quote!(pub #ident: #ty));
            }
            items.extend(quote! {
                #[doc(hidden)] #[allow(non_camel_case_types)]
                #[::hopper::pod] #[repr(C)] #[derive(Clone, Copy)]
                pub struct #name { #(#declarations),* }
            });
            quote!(#name)
        }
    })
}

fn role_type(step: &Step) -> TokenStream {
    if step.roles.iter().any(|role| matches!(role, Role::Identity)) {
        let count = step.roles.len();
        quote!([FactRole; #count])
    } else {
        quote!(())
    }
}

// The shared manifest parser validated preorder, arity and all signed offsets.
// Name each intermediate type to keep expansion linear in the serialized tree.
fn build_steps(steps: &[Step], bodies: &[Ident]) -> TokenStream {
    let mut items = TokenStream::new();
    let mut roots = Vec::new();
    for (i, step) in steps.iter().enumerate().rev() {
        let alias = &bodies[i];
        let body = quote!(super::super::super::#alias);
        let count = step.roles.len();
        let mode = role_type(step);
        let program = &step.program;
        let tag = &step.discriminator;
        let mut base = quote!(AccountFact::<#body, #count>::new(
            ::hopper::__runtime::Address::new([#(#program),*]), &[#(#tag),*]));
        if step.roles.iter().any(|r| matches!(r, Role::Identity)) {
            let roles = step.roles.iter().map(|r| match r {
                Role::State => quote!(FactRole::State),
                Role::Identity => quote!(FactRole::Identity),
            });
            base = quote!(#base.with_roles([#(#roles),*]));
        }
        let base_type = quote!(AccountFact<#body, #count, #mode>);
        let base_id = format_ident!("ISSUER_{}", i);
        let (ty, value) = if let Some(parent) = &step.parent {
            items.extend(quote!(const #base_id: #base_type = #base;));
            let left: usize = roots.pop().expect("validated first parent");
            let left_ty = format_ident!("Step{}", left);
            let left_id = format_ident!("STEP_{}", left);
            let history = parent.history_role;
            let offset = parent.index_offset - tag.len();
            if let Some(second_offset) = step.second_parent_offset {
                let other = second_offset - tag.len();
                let right = roots.pop().expect("validated second parent");
                let right_ty = format_ident!("Step{}", right);
                let right_id = format_ident!("STEP_{}", right);
                if step.same_origin == Some(true) {
                    let review = &bodies[left];
                    let n = steps[left].roles.len();
                    let review_mode = role_type(&steps[left]);
                    // Preorder places the shared review's only input immediately after it.
                    let origin_ty = format_ident!("Step{}", left + 1);
                    (
                        quote!(CommonOriginFact<'static,#body,#count,super::super::super::#review,#n,#origin_ty,#review_mode,#mode>),
                        quote!(#base_id.reviewed_together(#history, &#left_id, [#offset, #other])),
                    )
                } else {
                    (
                        quote!(JoinedAccountFact<'static,#body,#count,#left_ty,#right_ty,#mode>),
                        quote!(#base_id.derived_from_both(#history, (&#left_id, #offset), (&#right_id, #other))),
                    )
                }
            } else {
                (
                    quote!(DerivedAccountFact<'static,#body,#count,#left_ty,#mode>),
                    quote!(#base_id.derived_from(#history, &#left_id, #offset)),
                )
            }
        } else {
            (base_type, base)
        };
        let ty_id = format_ident!("Step{}", i);
        let id = format_ident!("STEP_{}", i);
        let visibility = (i == 0).then(|| quote!(pub));
        items.extend(quote!(type #ty_id = #ty; #visibility const #id: #ty_id = #value;));
        roots.push(i);
    }
    items
}
