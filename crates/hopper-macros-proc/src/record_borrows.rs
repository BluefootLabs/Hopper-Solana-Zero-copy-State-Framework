use proc_macro2::{Ident, TokenStream};
use quote::{format_ident, quote};
use serde_json::{json, Value};
use syn::{
    bracketed,
    parse::{Parse, ParseStream},
    punctuated::Punctuated,
    ItemFn, Result, Token,
};

struct Binding {
    mutable: bool,
    name: Ident,
    namespace: Ident,
    from_argument: bool,
    id: Ident,
}

impl Parse for Binding {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let mutable = input.parse::<Option<Token![mut]>>()?.is_some();
        let name = input.parse()?;
        input.parse::<Token![=]>()?;
        let mut namespace: Ident = input.parse()?;
        let from_argument = input.peek(syn::token::Paren);
        if from_argument {
            if namespace != "arg" {
                return Err(syn::Error::new(
                    namespace.span(),
                    "use arg(address) for a namespace supplied as instruction data",
                ));
            }
            let inner;
            syn::parenthesized!(inner in input);
            namespace = inner.parse()?;
            if !inner.is_empty() {
                return Err(inner.error("expected one address argument"));
            }
        }
        let key;
        bracketed!(key in input);
        let id = key.parse()?;
        if !key.is_empty() {
            return Err(key.error("expected one logical ID argument"));
        }
        Ok(Self {
            mutable,
            name,
            namespace,
            from_argument,
            id,
        })
    }
}

pub(crate) struct Records {
    layout: Ident,
    field: Ident,
    producer: Option<(syn::LitStr, [u8; 32])>,
    bindings: Punctuated<Binding, Token![,]>,
}

impl Parse for Records {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let layout = input.parse()?;
        input.parse::<Token![.]>()?;
        let field = input.parse()?;
        let producer = if input.parse::<Option<Token![@]>>()?.is_some() {
            let address: syn::LitStr = input.parse()?;
            let bytes = crate::pda::program_bytes(&address)?;
            Some((address, bytes))
        } else {
            None
        };
        input.parse::<Token![,]>()?;
        let bindings = Punctuated::<Binding, Token![,]>::parse_terminated(input)?;
        if bindings.is_empty() || bindings.len() > 64 {
            return Err(input.error("a record group needs 1 to 64 named records"));
        }
        Ok(Self {
            layout,
            field,
            producer,
            bindings,
        })
    }
}

impl Records {
    pub(crate) fn describe_group(&self) -> Value {
        let mut group = self.describe();
        if let Some((address, _)) = &self.producer {
            group["ownerProgram"] = json!(address.value());
        }
        for (description, binding) in group["bindings"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .zip(&self.bindings)
        {
            description["writable"] = json!(binding.mutable);
        }
        group
    }

    pub(crate) fn apply_groups(
        groups: &[Self],
        function: &mut ItemFn,
        ctx: &Ident,
        args: &[String],
    ) -> Result<syn::Expr> {
        let mut layouts = std::collections::BTreeSet::new();
        let mut names = std::collections::BTreeSet::new();
        let total: usize = groups.iter().map(|group| group.bindings.len()).sum();
        if total > 64 {
            return Err(syn::Error::new_spanned(
                &function.sig,
                "at most 64 named records per instruction",
            ));
        }
        let pages = Ident::new("__hopper_record_pages", proc_macro2::Span::mixed_site());
        let cursor = Ident::new("__hopper_record_cursor", proc_macro2::Span::mixed_site());
        let guard = Ident::new("__hopper_record_guards", proc_macro2::Span::mixed_site());
        let storage = Ident::new("__hopper_record_storage", proc_macro2::Span::mixed_site());
        let body = &function.block;
        let mut next = quote!({
            if #cursor != #pages.len() { return Err(::hopper::__runtime::ProgramError::InvalidArgument); }
            #body
        });
        for group in groups.iter().rev() {
            if !layouts.insert((
                group.layout.to_string(),
                group.producer.as_ref().map(|(_, bytes)| bytes),
            )) {
                return Err(syn::Error::new(
                    group.layout.span(),
                    "declare all records of a layout from the same producer in one group",
                ));
            }
            let mut symbolic = std::collections::BTreeMap::new();
            for r in &group.bindings {
                if group.producer.is_some() && r.mutable {
                    return Err(syn::Error::new(
                        r.name.span(),
                        "records from a pinned producer require shared access",
                    ));
                }
                r.validate_name(ctx, args, &mut names)?;
                let key = (r.from_argument, r.namespace.to_string(), r.id.to_string());
                if let Some(previous) = symbolic.insert(key, r.mutable) {
                    if previous || r.mutable {
                        return Err(syn::Error::new(
                            r.id.span(),
                            "overlapping records require shared access",
                        ));
                    }
                }
            }
            let layout = &group.layout;
            let owner = match &group.producer {
                Some((_, bytes)) => quote!(&::hopper::prelude::Address::new([#(#bytes),*])),
                None => quote!(#ctx.program_id()),
            };
            if group.bindings.len() == 1 {
                let binding = &group.bindings[0];
                let (name, ns, id) = (&binding.name, binding.namespace_key(ctx), &binding.id);
                let method = if binding.mutable {
                    format_ident!("__hopper_write_one_{}", group.field)
                } else {
                    format_ident!("__hopper_read_one_{}", group.field)
                };
                next = quote!({
                    let mut #storage = None;
                    let #name = #layout::#method(&mut #storage,
                        #pages.get(#cursor)?.ok_or(::hopper::__runtime::ProgramError::NotEnoughAccountKeys)?,
                        #owner, #ns, #id)?;
                    let #cursor = #cursor + 1;
                    #next
                });
                continue;
            }
            let select = format_ident!("__hopper_access_{}", group.field);
            let keys = group.bindings.iter().map(|r| {
                let (ns, id) = (r.namespace_key(ctx), &r.id);
                quote!((#ns, #id))
            });
            let modes = group.bindings.iter().map(|r| r.mutable);
            let patterns = group.bindings.iter().map(|r| {
                let mode = if r.mutable {
                    quote!(Write)
                } else {
                    quote!(Read)
                };
                let name = &r.name;
                quote!(::hopper::__macro_support::RecordCell::#mode(#name))
            });
            let lend = quote!({
                let [#(#patterns),*] = #layout::__hopper_lend_index(#guard)? else { return Err(::hopper::__runtime::ProgramError::InvalidAccountData); };
                #next
            });
            let lend = if group.bindings.len() > 16 {
                quote!(::hopper::__macro_support::lend_in_frame(|| #lend))
            } else {
                lend
            };
            next = quote!({
                let mut #storage = #layout::#select(&#pages, #cursor, #owner, &[#(#keys),*], &[#(#modes),*]);
                let #guard = match #storage { Ok(ref mut group) => group, Err(error) => return Err(error) };
                let #cursor = #cursor + #guard.page_count();
                #lend
            });
            if group.bindings.len() > 16 {
                next = quote!(::hopper::__macro_support::lend_in_frame(|| #next));
            }
        }
        *function.block = syn::parse2(quote!({
            let #pages = #ctx.remaining_accounts();
            let #cursor = 0usize;
            #next
        }))?;
        Ok(syn::parse_quote!(#total))
    }

    pub(crate) fn uses_id(&self, name: &str) -> bool {
        self.bindings.iter().any(|binding| binding.id == name)
    }
    pub(crate) fn uses_address(&self, name: &str) -> bool {
        self.bindings
            .iter()
            .any(|binding| binding.from_argument && binding.namespace == name)
    }

    pub(crate) fn describe(&self) -> Value {
        let bindings: Vec<_> = self.bindings.iter().map(|r| json!({
            "name":crate::names::plain(&r.name), "namespace":if r.from_argument { json!({"argument":crate::names::plain(&r.namespace)}) } else { json!(r.namespace.to_string()) }, "id":r.id.to_string()
        })).collect();
        json!({"layout":self.layout.to_string(), "field":crate::names::plain(&self.field), "bindings":bindings})
    }

    pub(crate) fn apply(
        &self,
        function: &mut ItemFn,
        ctx: &Ident,
        args: &[String],
    ) -> Result<syn::Expr> {
        if let Some((address, _)) = &self.producer {
            return Err(syn::Error::new(
                address.span(),
                "records_mut cannot write records from a pinned producer",
            ));
        }
        let mut names = std::collections::BTreeSet::new();
        let mut keys = std::collections::BTreeSet::new();
        for r in &self.bindings {
            if r.mutable {
                return Err(syn::Error::new(
                    r.name.span(),
                    "records_mut already gives every binding mutable access",
                ));
            }
            if !keys.insert((r.from_argument, r.namespace.to_string(), r.id.to_string())) {
                return Err(syn::Error::new(
                    r.id.span(),
                    "the same namespace and ID cannot be borrowed mutably twice",
                ));
            }
            r.validate_name(ctx, args, &mut names)?;
        }
        let layout = &self.layout;
        let select = format_ident!("__hopper_records_{}_mut", self.field);
        let names = self.bindings.iter().map(|r| &r.name);
        let keys = self.bindings.iter().map(|r| {
            let (ns, id) = (r.namespace_key(ctx), &r.id);
            quote!((#ns, #id))
        });
        let body = &function.block;
        let count = self.bindings.len();
        let expanded: TokenStream = quote!({
            #layout::#select(&#ctx.remaining_accounts(), #ctx.program_id(),
                [#(#keys),*], |[#(#names),*]| #body)
        });
        *function.block = syn::parse2(expanded)?;
        Ok(syn::parse_quote!(#count))
    }
}

impl Binding {
    fn namespace_key(&self, ctx: &Ident) -> TokenStream {
        let name = &self.namespace;
        if self.from_argument {
            quote!(&#name)
        } else {
            quote!(#ctx.accounts.#name.key())
        }
    }

    fn validate_name(
        &self,
        ctx: &Ident,
        args: &[String],
        names: &mut std::collections::BTreeSet<String>,
    ) -> Result<()> {
        if self.from_argument && !args.contains(&self.namespace.to_string()) {
            return Err(syn::Error::new(
                self.namespace.span(),
                "namespace must name a decoded Address argument",
            ));
        }
        if !names.insert(self.name.to_string())
            || self.name == *ctx
            || args.contains(&self.name.to_string())
        {
            return Err(syn::Error::new(
                self.name.span(),
                "record binding must have its own local name",
            ));
        }
        if !args.contains(&self.id.to_string()) {
            return Err(syn::Error::new(
                self.id.span(),
                "record ID must be a decoded instruction argument",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_programs_require_a_valid_address_and_shared_access() {
        assert!(syn::parse2::<Records>(quote!(Deck.cards @ "bad", a = player[id])).is_err());
        let mut function: ItemFn = syn::parse_quote!(
            fn play(ctx: Ctx<Players>, id: u64) -> ProgramResult {
                Ok(())
            }
        );
        let ctx = syn::parse_quote!(ctx);
        let args = ["id".into()];
        let read: Records =
            syn::parse_quote!(Deck.cards @ "11111111111111111111111111111111", a = player[id]);
        assert!(read.apply(&mut function, &ctx, &args).is_err());
        let write: Records =
            syn::parse_quote!(Deck.cards @ "11111111111111111111111111111111", mut a = player[id]);
        assert!(Records::apply_groups(&[write], &mut function, &ctx, &args).is_err());
        let duplicate: Records =
            syn::parse_quote!(Deck.cards @ "11111111111111111111111111111111", b = player[id]);
        assert!(Records::apply_groups(&[read, duplicate], &mut function, &ctx, &args).is_err());
    }

    #[test]
    fn rejects_ambiguous_or_unbound_names_at_program_expansion() {
        for attribute in [
            quote!(Deck.cards, a = player[id], a = player[other]),
            quote!(Deck.cards, a = player[id], b = player[id]),
            quote!(Deck.cards, a = player[missing]),
            quote!(Deck.cards, id = player[other]),
            quote!(Deck.cards, ctx = player[id]),
        ] {
            let group: Records = syn::parse2(attribute).unwrap();
            let mut f: ItemFn = syn::parse_quote!(
                fn edit(ctx: Ctx<Players>, id: u64, other: u64) -> ProgramResult {
                    Ok(())
                }
            );
            assert!(group
                .apply(
                    &mut f,
                    &syn::parse_quote!(ctx),
                    &["id".into(), "other".into()]
                )
                .is_err());
        }
    }
}
