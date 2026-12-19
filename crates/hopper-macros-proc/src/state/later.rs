//! Fields a later revision of a layout adds.
//!
//! `#[since(N)]` on a field says revision `N` of the layout added it. Such
//! a field is not part of the struct. It lives between the stored seeds
//! and the final tag, so the fields and seeds an earlier revision wrote
//! never move, and an account that revision created simply does not have
//! it yet. The account's length says which revision it is, and the tag is
//! its last byte at every length.
//!
//! The macro takes the marked fields out of the struct, hands the layout
//! the length of each revision, and writes two accessor traits. The first
//! reads, on either hold, and gives the default for a field a shorter
//! account does not have. The second writes, on the held account: a setter
//! for a field the account has, and a setter that grows the account first
//! and has a payer cover the bytes it adds.

use proc_macro2::{Literal, TokenStream};
use quote::{format_ident, quote};
use syn::{Fields, Ident, ItemStruct, LitInt, Result, Type, Visibility};

/// One field a later revision adds.
struct LaterField {
    name: Ident,
    ty: Type,
    docs: Vec<syn::Attribute>,
    /// `true` for `bool`, stored as one byte.
    flag: bool,
    /// Bytes from where the first revision's tag stood.
    offset: usize,
    width: usize,
}

/// The fields a layout's later revisions add, in the order they are stored.
pub(super) struct Later {
    name: Ident,
    vis: Visibility,
    fields: Vec<LaterField>,
    /// How many bytes each later revision has behind the first, shortest
    /// first.
    lengths: Vec<usize>,
}

/// Methods of `State` and `StateMut` themselves. A getter of one of these
/// names would never be called: the wrapper's own method is found first.
const WRAPPER_METHODS: &[&str] = &[
    "address",
    "after_fields",
    "as_account",
    "borrow_byte",
    "data_len",
    "deref",
    "deref_mut",
    "grow_paid_by",
    "grows_to",
    "hold_created",
    "hold_created_in",
    "hold_resized",
    "hold_validated",
    "hold_validated_in",
    "key",
    "lamports",
    "later",
    "later_mut",
    "lend",
    "lend_mut",
    "receive_system_transfer",
    "receive_system_transfer_growing",
    "receive_system_transfer_signed",
    "release",
    "resize",
    "resize_paid_by",
    "resizes_to",
    "seed_pair",
    "seeds",
    "tail",
    "tail_as",
    "tail_as_mut",
    "tail_mut",
    "tail_start",
    "try_new",
];

/// The width of a type a later revision may add, and whether it is a
/// `bool`.
fn width_of(ty: &Type) -> Option<(usize, bool)> {
    let Type::Path(path) = ty else {
        return None;
    };
    if path.qself.is_some() {
        return None;
    }
    let ident = path.path.get_ident()?.to_string();
    Some(match ident.as_str() {
        "bool" => (1, true),
        "u8" | "i8" => (1, false),
        "u16" | "i16" => (2, false),
        "u32" | "i32" => (4, false),
        "u64" | "i64" => (8, false),
        "u128" | "i128" => (16, false),
        _ => return None,
    })
}

/// Take the `#[since(N)]` fields out of a layout struct.
///
/// Returns the struct without them. A struct that marks no field comes
/// back as it was written.
pub(super) fn split(item: TokenStream) -> Result<(TokenStream, Option<Later>)> {
    let Ok(mut input) = syn::parse2::<ItemStruct>(item.clone()) else {
        return Ok((item, None));
    };
    let Fields::Named(named) = &mut input.fields else {
        return Ok((item, None));
    };
    if !named
        .named
        .iter()
        .any(|field| field.attrs.iter().any(|attr| attr.path().is_ident("since")))
    {
        return Ok((item, None));
    }

    let mut kept = syn::punctuated::Punctuated::new();
    let mut fields: Vec<LaterField> = Vec::new();
    let mut lengths = Vec::new();
    let mut revision = 1usize;
    let mut offset = 0usize;
    for field in core::mem::take(&mut named.named) {
        let mut revisions = field
            .attrs
            .iter()
            .filter(|attr| attr.path().is_ident("since"));
        let Some(since) = revisions.next() else {
            if let Some(first) = fields.first() {
                return Err(syn::Error::new_spanned(
                    &field,
                    format!(
                        "a field of the first revision goes before `{}`: the fields a later \
                         revision adds are stored behind everything the first one wrote",
                        first.name
                    ),
                ));
            }
            kept.push(field);
            continue;
        };
        if let Some(duplicate) = revisions.next() {
            return Err(syn::Error::new_spanned(
                duplicate,
                "a field can have only one #[since(N)] attribute",
            ));
        }
        let named_revision = since.parse_args::<LitInt>()?.base10_parse::<usize>()?;
        if named_revision < 2 || (named_revision != revision && named_revision != revision + 1) {
            return Err(syn::Error::new_spanned(
                since,
                format!(
                    "`#[since({named_revision})]` is out of order: revisions count up from 2 in \
                     the order their fields are declared, and this one follows revision \
                     {revision}"
                ),
            ));
        }
        if named_revision > revision {
            if revision >= 2 {
                lengths.push(offset);
            }
            revision = named_revision;
        }
        let Some((width, flag)) = width_of(&field.ty) else {
            return Err(syn::Error::new_spanned(
                &field.ty,
                "a field a later revision adds is a native integer or a `bool`",
            ));
        };
        if let Some(other) = field
            .attrs
            .iter()
            .find(|attr| !attr.path().is_ident("since") && !attr.path().is_ident("doc"))
        {
            return Err(syn::Error::new_spanned(
                other,
                "a field a later revision adds takes `#[since(N)]` and doc comments, and no \
                 other attribute",
            ));
        }
        let Some(name) = field.ident.clone() else {
            return Err(syn::Error::new_spanned(&field, "the field needs a name"));
        };
        let plain = crate::names::plain(&name);
        let taken = kept
            .iter()
            .filter_map(|kept: &syn::Field| kept.ident.as_ref())
            .chain(fields.iter().map(|earlier| &earlier.name))
            .any(|other| crate::names::plain(other) == plain);
        if taken {
            return Err(syn::Error::new_spanned(
                &name,
                format!("the layout already has a field named `{plain}`"),
            ));
        }
        if WRAPPER_METHODS.contains(&plain.as_str()) {
            return Err(syn::Error::new_spanned(
                &name,
                format!(
                    "`{plain}` is a method of the held account, which a getter of that name \
                     would never reach: name the field something else"
                ),
            ));
        }
        fields.push(LaterField {
            name,
            ty: field.ty.clone(),
            docs: field
                .attrs
                .iter()
                .filter(|attr| attr.path().is_ident("doc"))
                .cloned()
                .collect(),
            flag,
            offset,
            width,
        });
        offset += width;
    }
    lengths.push(offset);
    named.named = kept;

    let later = Later {
        name: input.ident.clone(),
        vis: input.vis.clone(),
        fields,
        lengths,
    };
    Ok((quote! { #input }, Some(later)))
}

impl Later {
    /// How many bytes each later revision has behind the first.
    pub(super) fn grown(&self) -> Vec<usize> {
        self.lengths.clone()
    }

    /// The names of the fields the later revisions add.
    pub(super) fn names(&self) -> Vec<Ident> {
        self.fields.iter().map(|field| field.name.clone()).collect()
    }

    /// The two accessor traits and the length of the newest revision.
    pub(super) fn accessors(&self) -> TokenStream {
        let name = &self.name;
        let vis = &self.vis;
        let reads = format_ident!("{}Later", name);
        let writes = format_ident!("{}LaterMut", name);
        let newest = Literal::usize_unsuffixed(self.lengths.last().copied().unwrap_or(0));
        let short = quote!(::hopper::__runtime::ProgramError::AccountDataTooSmall);
        let result = quote!(::hopper::__runtime::ProgramResult);

        let mut read_signatures = Vec::new();
        let mut read_bodies = Vec::new();
        let mut write_signatures = Vec::new();
        let mut write_bodies = Vec::new();
        for field in &self.fields {
            let getter = &field.name;
            let setter = format_ident!("set_{}", crate::names::plain(&field.name));
            let paid = format_ident!("set_{}_paid_by", crate::names::plain(&field.name));
            let ty = &field.ty;
            let docs = &field.docs;
            let start = Literal::usize_unsuffixed(field.offset);
            let end = Literal::usize_unsuffixed(field.offset + field.width);
            let width = Literal::usize_unsuffixed(field.width);

            let (read, write) = if field.width == 1 {
                let plain = matches!(ty, Type::Path(path) if path.path.is_ident("u8"));
                let (read, stored) = if field.flag {
                    (quote!(*byte != 0), quote!(value as u8))
                } else if plain {
                    (quote!(*byte), quote!(value))
                } else {
                    (quote!(*byte as #ty), quote!(value as u8))
                };
                let absent = if field.flag { quote!(false) } else { quote!(0) };
                (
                    quote! {
                        match self.later().get(#start) {
                            Some(byte) => #read,
                            None => #absent,
                        }
                    },
                    quote! {
                        match self.later_mut().get_mut(#start) {
                            Some(slot) => {
                                *slot = #stored;
                                Ok(())
                            }
                            None => Err(#short),
                        }
                    },
                )
            } else {
                (
                    quote! {
                        match self.later().get(#start..#end) {
                            Some(bytes) => match <[u8; #width] as ::core::convert::TryFrom<&[u8]>>::try_from(bytes) {
                                Ok(bytes) => <#ty>::from_le_bytes(bytes),
                                Err(_) => 0,
                            },
                            None => 0,
                        }
                    },
                    quote! {
                        match self.later_mut().get_mut(#start..#end) {
                            Some(slot) => match <&mut [u8; #width] as ::core::convert::TryFrom<&mut [u8]>>::try_from(slot) {
                                Ok(slot) => {
                                    *slot = value.to_le_bytes();
                                    Ok(())
                                }
                                Err(_) => Err(#short),
                            },
                            None => Err(#short),
                        }
                    },
                )
            };

            read_signatures.push(quote! {
                #(#docs)*
                ///
                /// Reads the default from an account an earlier revision
                /// wrote.
                fn #getter(&self) -> #ty;
            });
            read_bodies.push(quote! {
                #[inline(always)]
                fn #getter(&self) -> #ty {
                    #read
                }
            });
            write_signatures.push(quote! {
                /// Write the field. An account an earlier revision wrote
                /// does not have it and is refused.
                fn #setter(&mut self, value: #ty) -> #result;
                /// Write the field. An account an earlier revision wrote
                /// grows to the newest one first, and `payer`, an account
                /// the System program owns, signs and sends the rent of the
                /// bytes added. To pay from an account this program owns,
                /// call `grow_paid_by` and then the plain setter.
                fn #paid(
                    &mut self,
                    value: #ty,
                    payer: &::hopper::hopper_runtime::AccountView<'_>,
                ) -> #result;
            });
            write_bodies.push(quote! {
                #[inline(always)]
                fn #setter(&mut self, value: #ty) -> #result {
                    #write
                }
                #[inline(always)]
                fn #paid(
                    &mut self,
                    value: #ty,
                    payer: &::hopper::hopper_runtime::AccountView<'_>,
                ) -> #result {
                    if self.data_len() < <#name>::NEWEST_LEN {
                        self.receive_system_transfer_growing(payer, 0, <#name>::NEWEST_LEN)?;
                    }
                    #write
                }
            });
        }

        let reads_doc =
            format!("The fields later revisions of [`{name}`] add, read on the held account.");
        let writes_doc =
            format!("The fields later revisions of [`{name}`] add, written on the held account.");
        quote! {
            impl #name {
                /// The length of an account of the newest revision, which is
                /// the length `init` creates.
                pub const NEWEST_LEN: usize = <#name>::LEN + #newest;
            }

            #[doc = #reads_doc]
            #vis trait #reads {
                #(#read_signatures)*
            }

            impl #reads for ::hopper::hopper_runtime::State<'_, #name> {
                #(#read_bodies)*
            }

            impl #reads for ::hopper::hopper_runtime::StateMut<'_, #name> {
                #(#read_bodies)*
            }

            #[doc = #writes_doc]
            #vis trait #writes {
                #(#write_signatures)*
            }

            impl #writes for ::hopper::hopper_runtime::StateMut<'_, #name> {
                #(#write_bodies)*
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spaceless(tokens: &TokenStream) -> String {
        tokens
            .to_string()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect()
    }

    #[test]
    fn an_unmarked_struct_comes_back_as_written() {
        let item = quote! { pub struct Vault { pub balance: u64 } };
        let (out, later) = split(item.clone()).unwrap();
        assert!(later.is_none());
        assert_eq!(out.to_string(), item.to_string());
    }

    #[test]
    fn marked_fields_leave_the_struct_and_name_each_revision_length() {
        let (out, later) = split(quote! {
            pub struct Vault {
                pub balance: u64,
                #[since(2)]
                pub tier: u8,
                #[since(2)]
                pub frozen: bool,
                #[since(3)]
                pub limit: u64,
            }
        })
        .unwrap();
        let later = later.unwrap();
        let out = spaceless(&out);
        assert!(out.contains("pubbalance:u64"));
        assert!(!out.contains("tier") && !out.contains("limit") && !out.contains("since"));
        assert_eq!(later.lengths, [2, 10]);
        let accessors = spaceless(&later.accessors());
        assert!(accessors.contains("pubconstNEWEST_LEN:usize=<Vault>::LEN+10;"));
        assert!(accessors.contains("pubtraitVaultLater{"));
        assert!(accessors.contains("pubtraitVaultLaterMut{"));
        assert!(accessors.contains("implVaultLaterfor::hopper::hopper_runtime::State<'_,Vault>"));
        assert!(accessors.contains("fntier(&self)->u8;"));
        assert!(accessors.contains("fnset_limit(&mutself,value:u64)->"));
        assert!(accessors.contains("fnset_frozen_paid_by("));
        assert!(accessors.contains("self.later().get(2..10)"));
    }

    #[test]
    fn revisions_count_up_in_declaration_order() {
        for item in [
            quote! { struct A { #[since(1)] a: u8 } },
            quote! { struct A { #[since(3)] a: u8 } },
            quote! { struct A { #[since(2)] a: u8, #[since(4)] b: u8 } },
            quote! { struct A { #[since(3)] a: u8, #[since(2)] b: u8 } },
        ] {
            let error = split(item).err().expect("refused").to_string();
            assert!(error.contains("out of order"), "{error}");
        }
        let error = split(quote! { struct A { #[since(2)] a: u8, b: u8 } })
            .err()
            .expect("refused")
            .to_string();
        assert!(error.contains("goes before `a`"), "{error}");
        let error = split(quote! { struct A { #[since(2)] a: Address } })
            .err()
            .expect("refused")
            .to_string();
        assert!(error.contains("native integer"), "{error}");
        let error = split(quote! { struct A { #[since(2)] #[role = "balance"] a: u64 } })
            .err()
            .expect("refused")
            .to_string();
        assert!(error.contains("no other attribute"), "{error}");
    }

    #[test]
    fn a_second_since_attribute_cannot_silently_change_the_revision() {
        for next in [2u8, 3] {
            let item = quote! { struct A { n: u8, #[since(2)] #[since(#next)] tier: u16 } };
            let err = split(item).err().expect("duplicate revision");
            assert!(err.to_string().contains("only one #[since(N)]"));
        }
    }

    #[test]
    fn a_later_field_takes_a_name_nothing_else_answers_to() {
        for (item, words) in [
            (
                quote! { struct A { balance: u64, #[since(2)] balance: u64 } },
                "already has a field named `balance`",
            ),
            (
                quote! { struct A { n: u8, #[since(2)] tier: u8, #[since(3)] tier: u16 } },
                "already has a field named `tier`",
            ),
            (
                quote! { struct A { r#type: u8, #[since(2)] r#type: u8 } },
                "already has a field named `type`",
            ),
            (
                quote! { struct A { n: u8, #[since(2)] lamports: u64 } },
                "`lamports` is a method of the held account",
            ),
        ] {
            let error = split(item).err().expect("refused").to_string();
            assert!(error.contains(words), "{error}");
        }
    }
}
