use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    Account,
    Event,
}

impl Reader<'_> {
    pub(super) fn events(&self, idl: &Value, span: &LitStr) -> syn::Result<TokenStream> {
        let mut items = Vec::new();
        for event in idl["events"].as_array().into_iter().flatten() {
            let Some(name) = event["name"].as_str() else {
                continue;
            };
            let Some(ty) = ident(name) else { continue };
            let legacy;
            let definition = if let Some(fields) = event["fields"].as_array() {
                legacy = serde_json::json!({ "type": { "kind": "struct", "fields": fields } });
                &legacy
            } else {
                let Some(def) = self.def(name) else { continue };
                def
            };
            let tag = match event.get("discriminator") {
                Some(bytes) => serde_json::from_value::<Vec<u8>>(bytes.clone()).map_err(|_| {
                    syn::Error::new_spanned(
                        span,
                        format!("Anchor IDL: invalid discriminator for event `{name}`"),
                    )
                })?,
                None if event["fields"].is_array() => {
                    hopper_native::sha256::sha256_prefix8(b"event:", name.as_bytes()).to_vec()
                }
                None => continue,
            };
            if let Some(mut layout) = self.layout(definition, Context::Borsh, 0) {
                for (index, slot) in layout.slots.iter_mut().enumerate() {
                    slot.name.get_or_insert_with(|| own_field_name(None, index));
                }
                items.extend(self.fixed_writer(&ty, &layout, Context::Borsh, &tag, Target::Event));
            }
        }
        if items.is_empty() {
            return Ok(TokenStream::new());
        }
        Ok(quote! {
            /// Fixed-layout Anchor events as their original subscribers receive them.
            pub mod events { #(#items)* }
        })
    }

    /// A C layout can have padding inside an array element or nested struct.
    /// Copy the declared fields and leave the destination's gaps alone.
    fn copy_without_padding(&self, fixed: &Fixed) -> Option<TokenStream> {
        match &fixed.overlay {
            Overlay::Array(element, _) => {
                let copy = self.copy_without_padding(element)?;
                let width = element.size;
                Some(quote! {
                    for (src, dst) in src.chunks_exact(#width).zip(dst.chunks_exact_mut(#width)) {
                        #copy
                    }
                })
            }
            Overlay::Struct(name) => {
                let layout = self.layout(self.def(name)?, Context::Memory, 0)?;
                let mut copies = Vec::new();
                let mut padded = layout.size
                    != layout
                        .slots
                        .iter()
                        .map(|slot| slot.fixed.size)
                        .sum::<usize>();
                for slot in &layout.slots {
                    let start = slot.offset;
                    let end = start + slot.fixed.size;
                    if let Some(copy) = self.copy_without_padding(&slot.fixed) {
                        padded = true;
                        copies.push(quote! {{
                            let src = &src[#start..#end];
                            let dst = &mut dst[#start..#end];
                            #copy
                        }});
                    } else {
                        copies.push(quote!(dst[#start..#end].copy_from_slice(&src[#start..#end]);));
                    }
                }
                padded.then(|| quote!(#(#copies)*))
            }
            _ => None,
        }
    }

    pub(super) fn fixed_writer(
        &self,
        name: &Ident,
        layout: &Layout,
        context: Context,
        discriminator: &[u8],
        target: Target,
    ) -> Option<TokenStream> {
        let tag_len = discriminator.len();
        let size = tag_len + layout.size;
        let mut members = Vec::new();
        let mut checks = Vec::new();
        let mut stores = Vec::new();
        let mut borrows = false;
        for slot in &layout.slots {
            let field = ident(slot.name.as_ref()?)?;
            let value = quote!(self.#field);
            let start = tag_len + slot.offset;
            let end = start + slot.fixed.size;
            let (ty, bytes) = match &slot.fixed.overlay {
                Overlay::U8 => (quote!(u8), quote!(&[#value])),
                Overlay::I8 => (quote!(i8), quote!(&#value.to_le_bytes())),
                Overlay::Int { native, .. } => {
                    let ty = ident(native)?;
                    (quote!(#ty), quote!(&#value.to_le_bytes()))
                }
                Overlay::Bool => (quote!(bool), quote!(&[u8::from(#value)])),
                Overlay::Enum(_) => {
                    checks.extend(self.invalid_overlay(
                        &slot.fixed,
                        quote!(&#value),
                        Some(context),
                    )?);
                    (quote!(u8), quote!(&[#value]))
                }
                Overlay::Float(float) => {
                    let ty = ident(float)?;
                    if context == Context::Borsh {
                        checks.push(quote!(#value.is_nan()));
                    }
                    (quote!(#ty), quote!(&#value.to_le_bytes()))
                }
                Overlay::WideInt => {
                    borrows = true;
                    (quote!(&'a [u8; 32]), value)
                }
                Overlay::Raw => return None,
                Overlay::Key => {
                    borrows = true;
                    (
                        quote!(&'a ::hopper::__runtime::Address),
                        quote!(#value.as_ref()),
                    )
                }
                Overlay::Array(..) | Overlay::Struct(_) => {
                    borrows = true;
                    let ty = Self::overlay_type(&slot.fixed);
                    checks.extend(self.invalid_overlay(
                        &slot.fixed,
                        value.clone(),
                        Some(context),
                    )?);
                    (
                        quote!(&'a #ty),
                        quote!(::hopper::hopper_runtime::bytes_of(#value)),
                    )
                }
            };
            let docs = &slot.docs;
            members.push(quote!(#(#[doc = #docs])* pub #field: #ty));
            let scatter = (context == Context::Memory)
                .then(|| self.copy_without_padding(&slot.fixed))
                .flatten();
            stores.push(match scatter {
                Some(copy) => quote! {{
                    let src = #bytes;
                    let dst = &mut body[#start..#end];
                    #copy
                }},
                None => quote!(body[#start..#end].copy_from_slice(#bytes);),
            });
        }
        let lifetime = borrows.then(|| quote!(<'a>));
        let validate = (!checks.is_empty()).then(|| {
            quote! {
                if #(#checks)||* {
                    return Err(::hopper::__runtime::ProgramError::InvalidAccountData);
                }
            }
        });
        let tag = match target {
            Target::Account => quote!(super::accounts::#name::DISCRIMINATOR),
            Target::Event => quote!([#(#discriminator),*]),
        };
        let init = (target == Target::Account && discriminator.iter().any(|byte| *byte != 0)).then(|| quote! {
            /// Require an unused (all-zero) discriminator before initializing the account.
            #[inline]
            pub fn initialize(&self, data: &mut [u8]) -> ::hopper::__runtime::ProgramResult {
                let body = data.first_chunk_mut::<#size>().ok_or(::hopper::__runtime::ProgramError::AccountDataTooSmall)?;
                if body[..#tag_len] != [0; #tag_len] {
                    return Err(::hopper::__runtime::ProgramError::AccountAlreadyInitialized);
                }
                self.encode_into(body)
            }
        });
        let update = (target == Target::Account && tag_len != 0).then(|| quote! {
            /// Replace the fields of an account with the declared discriminator.
            #[inline]
            pub fn update(&self, data: &mut [u8]) -> ::hopper::__runtime::ProgramResult {
                let body = data.first_chunk_mut::<#size>().ok_or(::hopper::__runtime::ProgramError::AccountDataTooSmall)?;
                if body[..#tag_len] != #tag {
                    return Err(::hopper::__runtime::ProgramError::InvalidAccountData);
                }
                self.encode_into(body)
            }
        });
        let emit = (target == Target::Event).then(|| quote! {
            /// Encode and log one Anchor event. Only the event bytes enter the log.
            #[inline]
            pub fn emit(&self, scratch: &mut [u8]) -> ::hopper::__runtime::ProgramResult {
                let buffer = scratch.first_chunk_mut::<#size>().ok_or(::hopper::__runtime::ProgramError::AccountDataTooSmall)?;
                self.encode_into(buffer)?;
                ::hopper::substrate::log::log_data(&[buffer]);
                Ok(())
            }
        });
        Some(quote! {
            /// Named field values for the fixed layout in the IDL.
            pub struct #name #lifetime { #(#members),* }
            impl #lifetime #name #lifetime {
                /// Encoded length, including the discriminator.
                pub const WIRE_LEN: usize = #size;

                /// Encode the discriminator and all fields into a caller-supplied buffer.
                /// The caller controls access to the destination. An error leaves it intact.
                #[inline(always)]
                pub fn encode_into(&self, data: &mut [u8]) -> ::hopper::__runtime::ProgramResult {
                    let body = data.first_chunk_mut::<#size>().ok_or(::hopper::__runtime::ProgramError::AccountDataTooSmall)?;
                    #validate
                    body[..#tag_len].copy_from_slice(&#tag);
                    #(#stores)*
                    Ok(())
                }
                #init
                #update
                #emit
            }
        })
    }
}
