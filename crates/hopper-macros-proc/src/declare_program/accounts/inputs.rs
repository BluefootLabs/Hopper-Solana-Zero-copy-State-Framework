//! Borrowed instruction inputs selected from an Anchor IDL.
use super::*;
use crate::declare_program::snake_to_pascal;

pub(in crate::declare_program) fn generate(
    idl: &Value,
    selected: &[Ident],
) -> syn::Result<TokenStream> {
    let reader = Reader::new(
        idl["types"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default(),
    );
    let mut seen = BTreeSet::new();
    let mut items = Vec::new();
    for name in selected {
        let written = name.to_string();
        if !seen.insert(written.clone()) {
            return Err(syn::Error::new(
                name.span(),
                format!("decoder for `{name}` selected twice"),
            ));
        }
        let ix = idl["instructions"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|ix| {
                ix["name"]
                    .as_str()
                    .is_some_and(|s| camel_to_snake(s) == written)
            })
            .ok_or_else(|| {
                syn::Error::new(
                    name.span(),
                    format!("Anchor IDL has no instruction `{name}`"),
                )
            })?;
        let args = ix["args"]
            .as_array()
            .ok_or_else(|| syn::Error::new(name.span(), "missing IDL argument list"))?;
        let mut fields = Vec::new();
        let mut reads = Vec::new();
        let mut names = BTreeSet::new();
        let mut borrows = false;
        for arg in args {
            let field = arg["name"]
                .as_str()
                .and_then(|s| ident(&field_name(&camel_to_snake(s))))
                .ok_or_else(|| syn::Error::new(name.span(), "expected a named Anchor argument"))?;
            if !names.insert(field.to_string()) {
                return Err(syn::Error::new(
                    name.span(),
                    format!("duplicate input field `{name}.{field}`"),
                ));
            }
            let read = reader.read_of(&arg["type"], 0)
                .and_then(|read| reader.checked_input(&read))
                .ok_or_else(|| syn::Error::new(name.span(), format!(
                    "cannot generate a checked decoder for `{name}.{field}` of type {}; use a custom parse_tail for this instruction",
                    spelled(&arg["type"]),
                )))?;
            let (ty, value, borrowed) = read;
            borrows |= borrowed;
            fields.push(quote!(pub #field: #ty));
            reads.push(quote!(#field: #value));
        }
        let ty = format_ident!("{}", snake_to_pascal(&written));
        let generic = borrows.then(|| quote!(<'a>));
        let input = if borrows {
            quote!(&'a [u8])
        } else {
            quote!(&[u8])
        };
        let bytes = if args.is_empty() {
            quote!(_bytes)
        } else {
            quote!(bytes)
        };
        let start = (!args.is_empty())
            .then(|| quote!(let mut reader = ::hopper::__runtime::BorshReader::new(bytes);));
        items.push(quote! {
            pub struct #ty #generic { #(#fields,)* }
            impl #generic #ty #generic {
                /// Read the arguments after the instruction discriminator. Anchor accepts trailing bytes.
                #[inline]
                pub fn parse(#bytes: #input) -> ::core::result::Result<Self, ::hopper::__runtime::ProgramError> {
                    #start
                    ::core::result::Result::Ok(Self { #(#reads,)* })
                }
            }
        });
    }
    Ok(quote! {
        /// Checked, allocation-free decoders for the selected Anchor instruction bodies.
        pub mod inputs { #(#items)* }
    })
}

impl Reader<'_> {
    /// Account views can expose any bit pattern. An instruction decoder must
    /// reject the values Borsh rejects, including those inside borrowed slices.
    fn checked_input(&self, read: &Read) -> Option<(TokenStream, TokenStream, bool)> {
        if let Read::Option(inner) = read {
            let (ty, value, borrows) = self.checked_input(inner)?;
            return Some((
                quote!(::core::option::Option<#ty>),
                quote!(if reader.option()? { ::core::option::Option::Some(#value) } else { ::core::option::Option::None }),
                borrows,
            ));
        }
        let (ty, value) = self.read_tokens(read, Some(&syn::parse_quote!('a)));
        let element = quote!(element);
        let (invalid, borrows) = match read {
            Read::Encoded(_) => return None,
            Read::Fixed(fixed) => match fixed.overlay {
                Overlay::U8 | Overlay::I8 | Overlay::Int { .. } | Overlay::Bool => (None, false),
                Overlay::Enum(count) => (enum_invalid(quote!(value), count), false),
                _ => (self.invalid_overlay(fixed, quote!(value))?, true),
            },
            Read::List(fixed) => {
                let check = self.invalid_overlay(fixed, element)?;
                (
                    check.map(|check| quote!(value.iter().any(|element| #check))),
                    true,
                )
            }
            Read::Text | Read::Bytes => (None, true),
            Read::Option(_) => unreachable!(),
        };
        let value = match invalid {
            None => value,
            Some(invalid) => quote!({
                let value = #value;
                if #invalid { return ::core::result::Result::Err(::hopper::__runtime::ProgramError::InvalidAccountData); }
                value
            }),
        };
        Some((ty, value, borrows))
    }

    /// Outer None means the overlay lacks a strict decoder. Inner None means
    /// that every representable bit pattern is legal and no check is needed.
    fn invalid_overlay(&self, fixed: &Fixed, value: TokenStream) -> Option<Option<TokenStream>> {
        Some(match &fixed.overlay {
            Overlay::Raw => return None,
            Overlay::Bool => Some(quote!(::hopper::hopper_runtime::bytes_of(#value)[0] > 1)),
            Overlay::Enum(count) => enum_invalid(quote!(*(#value)), *count),
            Overlay::Array(element, _) => self
                .invalid_overlay(element, quote!(element))?
                .map(|check| quote!((#value).iter().any(|element| #check))),
            Overlay::Struct(name) => {
                let layout = self.layout(self.def(name)?, Context::Borsh, 0)?;
                let mut checks = Vec::new();
                for (index, slot) in layout.slots.iter().enumerate() {
                    let member = match &slot.name {
                        Some(name) => syn::Member::Named(ident(name)?),
                        None => syn::Member::Unnamed(index.into()),
                    };
                    checks.extend(self.invalid_overlay(&slot.fixed, quote!(&((#value).#member)))?);
                }
                (!checks.is_empty()).then(|| quote!((#(#checks)||*)))
            }
            Overlay::U8 | Overlay::I8 | Overlay::Key | Overlay::Int { .. } => None,
        })
    }
}

fn enum_invalid(value: TokenStream, count: usize) -> Option<TokenStream> {
    u8::try_from(count)
        .ok()
        .map(|count| quote!((#value) >= #count))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn selected_decoders_name_unsupported_fields_and_missing_instructions() {
        let idl = json!({ "instructions": [
            {"name": "ok", "args": [{"name": "flag", "type": "bool"}]},
            {"name": "problem", "args": [{"name": "data", "type": {"vec": "string"}}]}
        ] });
        let select = |names: &[&str]| {
            let names: Vec<_> = names.iter().map(|s| format_ident!("{}", s)).collect();
            generate(&idl, &names)
        };
        assert!(select(&["ok"]).is_ok());
        assert!(select(&["problem"])
            .unwrap_err()
            .to_string()
            .contains("problem.data"));
        assert!(select(&["unknown"])
            .unwrap_err()
            .to_string()
            .contains("no instruction `unknown`"));
        assert!(select(&["ok", "ok"])
            .unwrap_err()
            .to_string()
            .contains("selected twice"));
    }
}
