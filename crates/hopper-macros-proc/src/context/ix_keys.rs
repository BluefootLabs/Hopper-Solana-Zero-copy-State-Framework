//! The addresses an instruction is built from.
//!
//! Every context gets a `<Context>Keys` struct: one field per account the
//! caller has to name. What the instruction asks of each account, signer
//! and writable, comes from [`leaf_privileges`], the same function the
//! published schema reads, so a built instruction and a manifest row cannot
//! disagree. A field whose address is a derived one also gets a
//! `find_<field>` function that evaluates the context's own seed list.

use super::groups::{self, GroupField};
use super::{
    classify_wrapper, composite_spec_ty, field_choice, option_inner_type, token_creation,
    AccountAttr, ContextField, InstructionArgDecl, SyntheticFieldRole, TokenCreation, WrapperKind,
};
use proc_macro2::{TokenStream, TokenTree};
use quote::{format_ident, quote};
use syn::{Expr, GenericArgument, Ident, Member, PathArguments, Result, Type, TypePath, UnOp};

/// Whether the context creates the field's account at an address that has
/// a keypair behind it. The System program requires the account being
/// created to sign, and only a derived address can sign from inside the
/// program, so any other created account signs the transaction.
pub(super) fn created_at_a_keypair(attr: &AccountAttr) -> bool {
    (attr.init || attr.init_if_needed)
        && attr.seeds.is_none()
        && attr.seeds_fn.is_none()
        && !attr.stored_seeds
        && token_creation(attr) != Some(TokenCreation::Associated)
}

/// What an instruction asks of a leaf field's account: `(writable, signer)`.
pub(super) fn leaf_privileges(cf: &ContextField) -> (bool, bool) {
    let writable = cf.attr.is_mut
        || !cf.attr.mut_segments.is_empty()
        || !cf.attr.tail_segments.is_empty()
        || cf.attr.epoch_migrate;
    // What `validate()` enforces, the attribute or the `Signer` wrapper,
    // and what the System program enforces at creation.
    let effective_ty: &Type = option_inner_type(&cf.ty).unwrap_or(&cf.ty);
    let signer = cf.attr.is_signer
        || matches!(classify_wrapper(effective_ty), Some(WrapperKind::Signer))
        || created_at_a_keypair(&cf.attr);
    (writable, signer)
}

/// Whether a sibling names this field for a role that writes its account,
/// whatever the field itself declares.
///
/// The payer of a creation or of a growth is debited by the System
/// program, which refuses a payer that is not writable. The account a
/// `close` or a `sweep` pays into is credited, and `validate()` refuses it
/// read-only. The payer and the mint of a Metaplex creation are handed
/// over writable by the call the context writes.
pub(super) fn written_for_a_sibling(fields: &[ContextField], cf: &ContextField) -> bool {
    let named = |role: &Option<Ident>| role.as_ref() == Some(&cf.name);
    fields.iter().any(|other| {
        let attr = &other.attr;
        ((attr.init || attr.init_if_needed) && named(&attr.payer))
            || (attr.realloc.is_some() && named(&attr.realloc_payer))
            || named(&attr.close)
            || named(&attr.sweep)
            || (super::metadata_cpi_helper_declared(attr) && named(&attr.metadata_payer))
            || (super::master_edition_cpi_helper_declared(attr)
                && (named(&attr.master_edition_payer) || named(&attr.master_edition_mint)))
    })
}

/// What an instruction asks of a leaf field's account once the roles its
/// siblings give it are counted: `(writable, signer)`. This is what the
/// manifest row and the instruction builder say. The field's own checks
/// and the alias plan read [`leaf_privileges`], which is what the field
/// declares.
pub(super) fn asked_privileges(fields: &[ContextField], cf: &ContextField) -> (bool, bool) {
    let (writable, signer) = leaf_privileges(cf);
    (writable || written_for_a_sibling(fields, cf), signer)
}

/// `Foo<'info>` to `FooKeys`, module path kept.
fn composite_keys_ty(ty: &Type) -> Result<TokenStream> {
    match ty {
        Type::Path(TypePath { qself: None, path }) => {
            let mut path = path.clone();
            let last = path.segments.last_mut().ok_or_else(|| {
                syn::Error::new_spanned(ty, "composite context type must be a named path")
            })?;
            last.ident = format_ident!("{}Keys", last.ident);
            last.arguments = PathArguments::None;
            Ok(quote! { #path })
        }
        _ => Err(syn::Error::new_spanned(
            ty,
            "composite context type must be a named path",
        )),
    }
}

/// `Authority<'info>` to `AuthorityKey`, module path kept: the caller's side
/// of a choice, which `#[derive(OneOf)]` writes next to the enum.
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

/// `P` of a required `Program<'info, P>` field with nothing that overrides
/// its address: the one kind of account whose address the type fixes.
pub(super) fn fixed_program(cf: &ContextField) -> Option<Type> {
    if cf.attr.address.is_some() || option_inner_type(&cf.ty).is_some() {
        return None;
    }
    if !matches!(classify_wrapper(&cf.ty), Some(WrapperKind::Program)) {
        return None;
    }
    let Type::Path(TypePath { path, .. }) = &cf.ty else {
        return None;
    };
    let PathArguments::AngleBracketed(args) = &path.segments.last()?.arguments else {
        return None;
    };
    args.args.iter().find_map(|arg| match arg {
        GenericArgument::Type(ty) => Some(ty.clone()),
        _ => None,
    })
}

/// What a seed list names besides constants: accounts of the context, by
/// their address, and instruction arguments.
#[derive(Default)]
struct SeedInputs {
    accounts: Vec<Ident>,
    arguments: Vec<usize>,
}

/// Methods a seed may call on the way from a value to its bytes. All of
/// them exist on an address, an integer, a string or a byte array, and none
/// reads an account.
const SEED_METHODS: &[&str] = &[
    "as_array",
    "as_bytes",
    "as_ref",
    "as_slice",
    "as_str",
    "get",
    "to_be_bytes",
    "to_bytes",
    "to_le_bytes",
];

/// Whether `expr` can be evaluated with nothing but addresses, instruction
/// arguments and constants, recording which of the first two it names.
///
/// An account may appear only as `account.address()` or `account.key()`,
/// which is what the stand-in the finder binds it to answers. Anything that
/// reads account data, calls a function, or names a local is refused, and
/// the field then has no finder.
fn classify(
    expr: &Expr,
    fields: &[ContextField],
    arguments: &[InstructionArgDecl],
    out: &mut SeedInputs,
) -> bool {
    match expr {
        Expr::Lit(_) => true,
        Expr::Paren(e) => classify(&e.expr, fields, arguments, out),
        Expr::Group(e) => classify(&e.expr, fields, arguments, out),
        Expr::Reference(e) => classify(&e.expr, fields, arguments, out),
        Expr::Unary(e) if matches!(e.op, UnOp::Deref(_)) => {
            classify(&e.expr, fields, arguments, out)
        }
        Expr::Cast(e) => classify(&e.expr, fields, arguments, out),
        Expr::Array(e) => e
            .elems
            .iter()
            .all(|elem| classify(elem, fields, arguments, out)),
        Expr::Index(e) => {
            classify(&e.expr, fields, arguments, out) && classify(&e.index, fields, arguments, out)
        }
        Expr::Range(e) => {
            e.start
                .as_deref()
                .is_none_or(|start| classify(start, fields, arguments, out))
                && e.end
                    .as_deref()
                    .is_none_or(|end| classify(end, fields, arguments, out))
        }
        Expr::Field(e) => {
            matches!(e.member, Member::Named(_) | Member::Unnamed(_))
                && argument_rooted(&e.base, arguments)
                && classify(&e.base, fields, arguments, out)
        }
        Expr::Macro(m) => m
            .mac
            .path
            .segments
            .last()
            .is_some_and(|segment| segment.ident == "address"),
        Expr::MethodCall(m) if m.args.is_empty() && m.turbofish.is_none() => {
            if m.method == "address" || m.method == "key" {
                let Expr::Path(path) = &*m.receiver else {
                    return false;
                };
                let Some(name) = path.path.get_ident().filter(|_| path.qself.is_none()) else {
                    return false;
                };
                let named = fields.iter().any(|field| {
                    field.name == *name && !field.attr.composite && field.synthetic.is_none()
                });
                if named && !out.accounts.contains(name) {
                    out.accounts.push(name.clone());
                }
                return named;
            }
            SEED_METHODS.iter().any(|allowed| m.method == *allowed)
                && classify(&m.receiver, fields, arguments, out)
        }
        Expr::Path(path) if path.qself.is_none() => {
            if let Some(name) = path.path.get_ident() {
                if let Some(index) = arguments.iter().position(|arg| arg.name == *name) {
                    if !out.arguments.contains(&index) {
                        out.arguments.push(index);
                    }
                    return true;
                }
                // A bare account is not bytes, and a lowercase name that is
                // neither is a local the finder would not have.
                if fields.iter().any(|field| field.name == *name) {
                    return false;
                }
            }
            // A constant or an associated constant: `SEED`, `Vault::SEED`,
            // `crate::seeds::VAULT`. `Self` would mean the keys struct where
            // the finder is written, and generic arguments could name the
            // context's lifetime.
            path.path
                .segments
                .iter()
                .all(|segment| segment.ident != "Self" && segment.arguments.is_none())
                && path.path.segments.last().is_some_and(|segment| {
                    let name = segment.ident.to_string();
                    name.chars().any(|c| c.is_ascii_uppercase())
                        && name
                            .chars()
                            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
                })
        }
        _ => false,
    }
}

/// Whether a field access starts at an instruction argument: `route.id`.
fn argument_rooted(expr: &Expr, arguments: &[InstructionArgDecl]) -> bool {
    match expr {
        Expr::Field(e) => argument_rooted(&e.base, arguments),
        Expr::Paren(e) => argument_rooted(&e.expr, arguments),
        Expr::Path(path) => path
            .path
            .get_ident()
            .is_some_and(|name| arguments.iter().any(|arg| arg.name == *name)),
        _ => false,
    }
}

/// Whether a type names a lifetime the finder's signature would not declare.
fn names_a_lifetime(ty: &Type) -> bool {
    fn walk(tokens: TokenStream) -> bool {
        let mut after_tick = false;
        for token in tokens {
            match token {
                TokenTree::Punct(p) if p.as_char() == '\'' => after_tick = true,
                TokenTree::Ident(ident) if after_tick => {
                    if ident != "_" && ident != "static" {
                        return true;
                    }
                    after_tick = false;
                }
                TokenTree::Group(group) => {
                    if walk(group.stream()) {
                        return true;
                    }
                    after_tick = false;
                }
                _ => after_tick = false,
            }
        }
        false
    }
    walk(quote!(#ty))
}

/// `find_<field>` for a field whose seed list the caller can evaluate.
fn finder(
    cf: &ContextField,
    fields: &[ContextField],
    arguments: &[InstructionArgDecl],
) -> Option<TokenStream> {
    let seeds = cf.attr.seeds.as_ref()?;
    let mut inputs = SeedInputs::default();
    if !seeds
        .iter()
        .all(|seed| classify(seed, fields, arguments, &mut inputs))
    {
        return None;
    }
    if let Some(program) = &cf.attr.seeds_program {
        if !classify(program, fields, arguments, &mut inputs) {
            return None;
        }
    }
    let taken = |name: &str| {
        inputs.accounts.iter().any(|account| account == name)
            || inputs
                .arguments
                .iter()
                .any(|index| arguments[*index].name == name)
    };
    if taken("program_id")
        || inputs
            .arguments
            .iter()
            .any(|index| names_a_lifetime(&arguments[*index].ty))
        || inputs.accounts.iter().any(|account| {
            inputs
                .arguments
                .iter()
                .any(|index| arguments[*index].name == *account)
        })
    {
        return None;
    }

    let field = &cf.name;
    let find = format_ident!("find_{}", field);
    let accounts = &inputs.accounts;
    let argument_names: Vec<&Ident> = inputs
        .arguments
        .iter()
        .map(|index| &arguments[*index].name)
        .collect();
    let argument_types: Vec<&Type> = inputs
        .arguments
        .iter()
        .map(|index| &arguments[*index].ty)
        .collect();
    let under = match &cf.attr.seeds_program {
        Some(program) => quote! { &(#program) },
        None => quote! { program_id },
    };
    let seed_list = seeds
        .iter()
        .map(|seed| quote!(#seed).to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let doc = format!(
        "The address of `{field}` and its bump: the context's `seeds = [{seed_list}]`, \
         evaluated with the addresses and arguments given here."
    );
    Some(quote! {
        #[doc = #doc]
        #[allow(clippy::too_many_arguments)]
        pub fn #find(
            program_id: &::hopper::__runtime::Address,
            #( #accounts: &::hopper::__runtime::Address, )*
            #( #argument_names: #argument_types, )*
        ) -> (::hopper::__runtime::Address, u8) {
            let _ = program_id;
            #( let #accounts = ::hopper::__runtime::ix::KeyOf(#accounts); )*
            ::hopper::pda::find_program_address(
                &[ #( ::core::convert::AsRef::<[u8]>::as_ref(&(#seeds)) ),* ],
                #under,
            )
        }
    })
}

/// The `<Context>Keys` struct, its `IxKeys` implementation and its finders.
#[allow(clippy::too_many_arguments)]
pub(super) fn generate(
    name: &Ident,
    vis: &syn::Visibility,
    generics: &syn::Generics,
    fields: &[ContextField],
    group_fields: &[GroupField],
    arguments: &[InstructionArgDecl],
    offsets: &[TokenStream],
    count: &TokenStream,
) -> Result<TokenStream> {
    let keys_ty = format_ident!("{}Keys", name);
    // A program type that is one of the context's own parameters has no
    // address the keys could name, so the caller gives it like any other.
    let fixes_programs = generics.type_params().next().is_none();

    let mut declarations = Vec::new();
    let mut metas = Vec::new();
    let mut finders = Vec::new();

    for cf in fields {
        let field = &cf.name;
        let offset = &offsets[cf.index];
        match cf.synthetic {
            Some(SyntheticFieldRole::EventAuthority) => {
                metas.push(quote! {
                    out[#offset] = ::hopper::__runtime::ix::Meta::readonly(
                        ::hopper::pda::find_program_address(
                            &[::hopper::__runtime::cpi_event::EVENT_AUTHORITY_SEED],
                            program_id,
                        )
                        .0,
                    );
                });
                continue;
            }
            Some(SyntheticFieldRole::EventProgram) => {
                metas.push(quote! {
                    out[#offset] = ::hopper::__runtime::ix::Meta::readonly(*program_id);
                });
                continue;
            }
            None => {}
        }
        if cf.attr.composite {
            let inner_keys = composite_keys_ty(&cf.ty)?;
            let inner = composite_spec_ty(&cf.ty)?;
            let doc = format!("The accounts of the nested `{}`.", quote!(#inner));
            declarations.push(quote! {
                #[doc = #doc]
                pub #field: #inner_keys
            });
            metas.push(quote! {
                ::hopper::__runtime::ix::IxKeys::metas(
                    &self.#field,
                    program_id,
                    &mut out[#offset..#offset + #inner::ACCOUNT_COUNT],
                );
            });
            continue;
        }
        if let Some(program) = fixed_program(cf).filter(|_| fixes_programs) {
            metas.push(quote! {
                out[#offset] = ::hopper::__runtime::ix::Meta::readonly(
                    <#program as ::hopper::__runtime::ProgramId>::ID,
                );
            });
            continue;
        }

        let (writable, signer) = asked_privileges(fields, cf);
        let asks = match (signer, writable) {
            (true, true) => "Signs and is written.",
            (true, false) => "Signs.",
            (false, true) => "Written.",
            (false, false) => "Read.",
        };
        // A choice: the caller names the variant it passes, and a variant
        // that signs adds the signer flag to what the field declares.
        if let Some(key_ty) = field_choice(&cf.ty).as_ref().and_then(choice_key_ty) {
            if option_inner_type(&cf.ty).is_some() {
                let doc = format!(
                    "{asks} The variant passed and its address; a variant that signs is marked                      a signer. `None` leaves the account out: its place takes the program's                      own id."
                );
                declarations.push(quote! {
                    #[doc = #doc]
                    pub #field: ::core::option::Option<#key_ty>
                });
                metas.push(quote! {
                    out[#offset] = match &self.#field {
                        ::core::option::Option::Some(key) => {
                            ::hopper::__runtime::choice_meta(key, #signer, #writable)
                        }
                        ::core::option::Option::None => {
                            ::hopper::__runtime::ix::Meta::readonly(*program_id)
                        }
                    };
                });
            } else {
                let doc = format!(
                    "{asks} The variant passed and its address; a variant that signs is marked                      a signer."
                );
                declarations.push(quote! {
                    #[doc = #doc]
                    pub #field: #key_ty
                });
                metas.push(quote! {
                    out[#offset] =
                        ::hopper::__runtime::choice_meta(&self.#field, #signer, #writable);
                });
            }
            if let Some(finder) = finder(cf, fields, arguments) {
                finders.push(finder);
            }
            continue;
        }
        if option_inner_type(&cf.ty).is_some() {
            let doc = format!(
                "{asks} `None` leaves the account out: its place takes the program's own id."
            );
            declarations.push(quote! {
                #[doc = #doc]
                pub #field: ::core::option::Option<::hopper::__runtime::Address>
            });
            metas.push(quote! {
                out[#offset] = match self.#field {
                    ::core::option::Option::Some(address) => {
                        ::hopper::__runtime::ix::Meta::new(address, #signer, #writable)
                    }
                    ::core::option::Option::None => {
                        ::hopper::__runtime::ix::Meta::readonly(*program_id)
                    }
                };
            });
        } else {
            declarations.push(quote! {
                #[doc = #asks]
                pub #field: ::hopper::__runtime::Address
            });
            metas.push(quote! {
                out[#offset] = ::hopper::__runtime::ix::Meta::new(self.#field, #signer, #writable);
            });
        }
        if let Some(finder) = finder(cf, fields, arguments) {
            finders.push(finder);
        }
    }

    // The account groups come after the context's own accounts, a field
    // of keys for each group field. Nothing is added when there are none.
    let group_keys = groups::key_items(group_fields, count)?;
    declarations.extend(group_keys.declarations);
    let group_metas = group_keys.metas;
    let group_count = group_keys.count;
    let group_count_fn = group_keys.count_fn;

    let (impl_generics, ty_generics, where_clause) = generics.split_for_impl();
    let doc = format!(
        "The addresses an instruction with the accounts of [`{name}`] is built from.\n\n\
         One field per account the caller names. A `Program<..>` account is left out, \
         because its address is the program's."
    );
    let finder_impl = if finders.is_empty() {
        TokenStream::new()
    } else {
        quote! {
            impl #keys_ty {
                #( #finders )*
            }
        }
    };
    Ok(quote! {
        #[doc = #doc]
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #vis struct #keys_ty {
            #( #declarations, )*
        }

        impl ::hopper::__runtime::ix::IxKeys for #keys_ty {
            const COUNT: usize = #count #group_count;

            #group_count_fn

            #[inline]
            fn metas(
                &self,
                program_id: &::hopper::__runtime::Address,
                out: &mut [::hopper::__runtime::ix::Meta],
            ) {
                let _ = program_id;
                #( #metas )*
                #group_metas
            }
        }

        #finder_impl

        impl #impl_generics ::hopper::__runtime::ix::IxAccounts for #name #ty_generics #where_clause {
            type Keys = #keys_ty;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::super::expand_for_derive;
    use proc_macro2::TokenStream;
    use quote::quote;

    fn expanded(item: TokenStream) -> String {
        expand_for_derive(item).expect("expands").to_string()
    }

    /// The text of one item, from `start` to the next `impl` or `struct`.
    fn item_window<'a>(s: &'a str, start: &str) -> &'a str {
        let from = s
            .find(start)
            .unwrap_or_else(|| panic!("missing `{start}` in: {s}"));
        let tail = &s[from + start.len()..];
        let end = [" impl ", " struct "]
            .iter()
            .filter_map(|next| tail.find(next))
            .min()
            .unwrap_or(tail.len());
        &s[from..from + start.len() + end]
    }

    /// One field per account the caller names, each with what the
    /// instruction asks of it. A program account is the program's address
    /// and is not asked for.
    #[test]
    fn keys_name_what_the_caller_gives_and_nothing_else() {
        let s = expanded(quote! {
            #[derive(Accounts)]
            pub struct Open<'info> {
                #[account(mut)]
                pub payer: Signer<'info>,

                pub owner: UncheckedAccount<'info>,

                #[account(init, payer = payer, space = 64, seeds = [b"vault", owner], bump)]
                pub vault: Account<'info, Vault>,

                #[account(init, payer = payer, space = 64)]
                pub ledger: Account<'info, Ledger>,

                #[account(mut)]
                pub referrer: Option<UncheckedAccount<'info>>,

                pub system_program: Program<'info, System>,
            }
        });

        let keys = item_window(&s, "pub struct OpenKeys");
        for field in [
            "pub payer : :: hopper :: __runtime :: Address",
            "pub owner : :: hopper :: __runtime :: Address",
            "pub vault : :: hopper :: __runtime :: Address",
            "pub ledger : :: hopper :: __runtime :: Address",
            "pub referrer : :: core :: option :: Option < :: hopper :: __runtime :: Address >",
        ] {
            assert!(keys.contains(field), "{field}: {keys}");
        }
        assert!(!keys.contains("system_program"), "{keys}");

        let metas = item_window(
            &s,
            "impl :: hopper :: __runtime :: ix :: IxKeys for OpenKeys",
        );
        // (address, signer, writable)
        assert!(
            metas.contains("Meta :: new (self . payer , true , true)"),
            "{metas}"
        );
        assert!(
            metas.contains("Meta :: new (self . owner , false , false)"),
            "{metas}"
        );
        // Created at a derived address: the program signs for it.
        assert!(
            metas.contains("Meta :: new (self . vault , false , true)"),
            "{metas}"
        );
        // Created at a keypair: the System program wants its signature.
        assert!(
            metas.contains("Meta :: new (self . ledger , true , true)"),
            "{metas}"
        );
        // An account left out is the program's own id, read only.
        assert!(
            metas.contains("Meta :: new (address , false , true)"),
            "{metas}"
        );
        assert!(
            metas.contains(":: core :: option :: Option :: None => { :: hopper :: __runtime :: ix :: Meta :: readonly (* program_id) }"),
            "{metas}"
        );
        assert!(
            metas.contains(
                "Meta :: readonly (< System as :: hopper :: __runtime :: ProgramId > :: ID ,)"
            ),
            "{metas}"
        );

        assert!(
            s.contains(
                "impl < 'info > :: hopper :: __runtime :: ix :: IxAccounts for Open < 'info >"
            ),
            "{s}"
        );
        assert!(s.contains("type Keys = OpenKeys ;"), "{s}");
    }

    /// A finder takes the program id, then the accounts and the instruction
    /// arguments its seed list names, in the order it names them.
    #[test]
    fn a_finder_takes_what_its_seed_list_names() {
        let s = expanded(quote! {
            #[derive(Accounts)]
            #[instruction(id: u64, memo: u8)]
            pub struct Place<'info> {
                pub owner: Signer<'info>,
                pub market: UncheckedAccount<'info>,

                #[account(seeds = [b"order", market, owner.address().as_array(), &id.to_le_bytes()], bump)]
                pub order: Account<'info, Order>,

                #[account(seeds = [SEED], bump)]
                pub config: Account<'info, Config>,

                #[account(seeds = [SEED, owner], bump, seeds::program = OTHER_PROGRAM)]
                pub foreign: UncheckedAccount<'info>,
            }
        });

        let order = item_window(&s, "pub fn find_order");
        assert!(
            order.contains(
                "(program_id : & :: hopper :: __runtime :: Address , \
                 market : & :: hopper :: __runtime :: Address , \
                 owner : & :: hopper :: __runtime :: Address , \
                 id : u64 ,) -> (:: hopper :: __runtime :: Address , u8)"
            ),
            "{order}"
        );
        // Each account is a stand-in that answers `address()` and `key()`.
        assert!(
            order.contains("let market = :: hopper :: __runtime :: ix :: KeyOf (market) ;"),
            "{order}"
        );
        assert!(
            order.contains("let owner = :: hopper :: __runtime :: ix :: KeyOf (owner) ;"),
            "{order}"
        );
        assert!(!order.contains("memo"), "{order}");

        // Constants only: the program id is all it needs.
        let config = item_window(&s, "pub fn find_config");
        assert!(
            config.contains("(program_id : & :: hopper :: __runtime :: Address ,) ->"),
            "{config}"
        );

        // Derived under another program.
        let foreign = item_window(&s, "pub fn find_foreign");
        assert!(foreign.contains("& (OTHER_PROGRAM)"), "{foreign}");
    }

    /// A seed list the caller cannot evaluate from addresses, arguments and
    /// constants gets no finder. The keys still ask for the address.
    #[test]
    fn a_seed_that_reads_an_account_or_calls_out_has_no_finder() {
        let s = expanded(quote! {
            #[derive(Accounts)]
            #[instruction(name: &'info str, program_id: u64)]
            pub struct Mixed<'info> {
                pub owner: Signer<'info>,
                pub config: Account<'info, Config>,

                // Reads account data.
                #[account(seeds = [b"a", &config.load()?.epoch.to_le_bytes()], bump)]
                pub by_data: UncheckedAccount<'info>,

                // Calls a function.
                #[account(seeds = [b"b", seed_of(owner.address())], bump)]
                pub by_call: UncheckedAccount<'info>,

                // Names a lifetime the finder would not declare.
                #[account(seeds = [b"c", name.as_bytes()], bump)]
                pub by_borrowed: UncheckedAccount<'info>,

                // An argument that hides the finder's own first parameter.
                #[account(seeds = [b"d", &program_id.to_le_bytes()], bump)]
                pub by_shadow: UncheckedAccount<'info>,

                #[account(seeds = [b"e", owner], bump)]
                pub plain: UncheckedAccount<'info>,
            }
        });
        for refused in [
            "find_by_data",
            "find_by_call",
            "find_by_borrowed",
            "find_by_shadow",
        ] {
            assert!(!s.contains(refused), "{refused}: {s}");
        }
        assert!(s.contains("pub fn find_plain"), "{s}");
        let keys = item_window(&s, "pub struct MixedKeys");
        for field in ["by_data", "by_call", "by_borrowed", "by_shadow", "plain"] {
            assert!(keys.contains(&format!("pub {field} :")), "{field}: {keys}");
        }
    }
}
