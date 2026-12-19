use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{
    meta::ParseNestedMeta, punctuated::Punctuated, Field, Ident, LitInt, Result, Token, Type,
};

#[derive(Clone)]
pub(super) struct Index {
    field: Ident,
    lanes: Option<u16>,
    page_mask: Option<u8>,
    placement: Option<syn::LitStr>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PlacementFile {
    schema: String,
    layout: String,
    field: String,
    slots: u16,
    page_mask: Option<u8>,
    bank_bits: Option<Vec<u8>>,
}

impl Index {
    pub(super) fn parse(meta: ParseNestedMeta<'_>) -> Result<Self> {
        let mut field = None;
        let mut lanes = None;
        let mut page_mask = None;
        let mut placement = None;
        meta.parse_nested_meta(|arg| {
            if arg.path.is_ident("field") && field.is_none() {
                field = Some(arg.value()?.parse()?);
            } else if arg.path.is_ident("lanes") && lanes.is_none() {
                lanes = Some(arg.value()?.parse::<LitInt>()?.base10_parse()?);
            } else if arg.path.is_ident("page_mask") && page_mask.is_none() {
                page_mask = Some(arg.value()?.parse::<LitInt>()?.base10_parse()?);
            } else if arg.path.is_ident("placement") && placement.is_none() {
                placement = Some(arg.value()?.parse()?);
            } else {
                return Err(
                    arg.error("expected field and an optional lanes, page_mask or placement")
                );
            }
            Ok(())
        })?;
        if [lanes.is_some(), page_mask.is_some(), placement.is_some()]
            .into_iter()
            .filter(|&set| set)
            .count()
            > 1
        {
            return Err(meta.error("choose only one of lanes, page_mask and placement"));
        }
        Ok(Self {
            field: field.ok_or_else(|| meta.error("indexed requires field = array_name"))?,
            lanes,
            page_mask,
            placement,
        })
    }

    pub(super) fn generate(
        &self,
        name: &Ident,
        fields: &Punctuated<Field, Token![,]>,
        compact: bool,
        packed: bool,
        layout_id: &mut [u8; 8],
    ) -> Result<TokenStream> {
        let field = &self.field;
        let ty = &fields
            .iter()
            .find(|f| f.ident.as_ref() == Some(field))
            .ok_or_else(|| syn::Error::new_spanned(field, "indexed field does not exist"))?
            .ty;
        let Type::Array(array) = ty else {
            return Err(syn::Error::new_spanned(
                ty,
                "indexed field must be a fixed-size array",
            ));
        };
        let slots = syn::parse2::<LitInt>(quote::ToTokens::to_token_stream(&array.len))
            .and_then(|n| n.base10_parse::<u16>())
            .map_err(|_| {
                syn::Error::new_spanned(
                    &array.len,
                    "indexed array length must be a literal power of two from 1 to 256",
                )
            })?;
        let mut mask = self.page_mask;
        let mut banks = None;
        let mut input_dependency = TokenStream::new();
        if let Some(file) = &self.placement {
            let dir = std::env::var_os("CARGO_MANIFEST_DIR")
                .ok_or_else(|| syn::Error::new_spanned(file, "missing Cargo package directory"))?;
            let path = std::path::PathBuf::from(dir).join(file.value());
            let bytes = std::fs::read(&path).map_err(|e| {
                syn::Error::new_spanned(file, format!("cannot read placement file: {e}"))
            })?;
            let plan: PlacementFile = serde_json::from_slice(&bytes).map_err(|e| {
                syn::Error::new_spanned(file, format!("invalid placement file: {e}"))
            })?;
            if name != &plan.layout || field != &plan.field || slots != plan.slots {
                return Err(syn::Error::new_spanned(
                    file,
                    "placement file must match the layout, indexed field and slot count",
                ));
            }
            match (plan.schema.as_str(), plan.page_mask, plan.bank_bits) {
                ("hopper.index-placement.v1", Some(m), None) => mask = Some(m),
                ("hopper.index-placement.v2", None, Some(bits))
                    if hopper_core::placement::BankMap::new(slots, &bits).is_some() =>
                {
                    banks = Some(bits)
                }
                _ => {
                    return Err(syn::Error::new_spanned(
                        file,
                        "invalid or noncanonical index placement contract",
                    ))
                }
            }
            let path = path
                .to_str()
                .ok_or_else(|| syn::Error::new_spanned(file, "placement path must be UTF-8"))?;
            input_dependency = quote!(
                const __HOPPER_PLACEMENT_SOURCE: () = {
                    let _ = include_bytes!(#path);
                };
            );
        }
        let lanes = if banks.is_some() {
            2
        } else {
            mask.map_or(self.lanes.unwrap_or(1), |m| 1u16 << m.count_ones())
        };
        if !slots.is_power_of_two() || slots > 256 || !lanes.is_power_of_two() || lanes > slots {
            return Err(syn::Error::new_spanned(
                field,
                "indexed slots and lanes must be powers of two with 1 <= lanes <= slots <= 256",
            ));
        }
        let mask = mask.unwrap_or((lanes - 1) as u8);
        if u16::from(mask) >= slots {
            return Err(syn::Error::new_spanned(
                field,
                "page mask must select bits within the slot",
            ));
        }
        let sparse = u16::from(mask) != lanes - 1;
        // Changing where an ID lives changes the interpretation of existing data.
        // Bind geometry to both the typed layout check and the PDA namespace.
        let mut hash = hopper_native::sha256::ConstSha256::new();
        hash = hash.update(if banks.is_some() {
            hopper_core::placement::BANK_SCHEME.as_bytes()
        } else if sparse {
            &b"hopper-index-mask-v1"[..]
        } else {
            &b"hopper-index-v1"[..]
        });
        hash = hash.update(layout_id);
        hash = hash.update(&slots.to_le_bytes());
        if let Some(bits) = &banks {
            hash = hash.update(bits);
        } else if sparse {
            hash = hash.update(&[mask]);
        } else {
            hash = hash.update(&lanes.to_le_bytes());
        }
        hash = hash.update(field.to_string().as_bytes());
        layout_id.copy_from_slice(&hash.finalize()[..8]);
        let page_seed = if packed {
            quote!(::hopper::hopper_core::placement::packed_page_seed(
                Self::LAYOUT_ID
            ))
        } else {
            quote!(Self::LAYOUT_ID)
        };
        let elem = &array.elem;
        let select_field = format_ident!("__hopper_indexed_{}_mut", field);
        let borrow_records = format_ident!("__hopper_records_{}_mut", field);
        let access = format_ident!("__hopper_access_{}", field);
        let (read, write) = if compact {
            (quote!(load_compact), quote!(load_compact_mut))
        } else {
            (quote!(load), quote!(load_mut))
        };
        // A one-record group has a known page count and cannot alias another slot in the group.
        // The caller holds the page guard while the handler uses the typed field reference.
        let single_record = [false, true].map(|mutable| {
            let (method, load, guard, mode) = if mutable {
                (format_ident!("__hopper_write_one_{}", field), &write, quote!(RefMut), quote!(mut))
            } else {
                (format_ident!("__hopper_read_one_{}", field), &read, quote!(Ref), quote!())
            };
            quote! {
                #[doc(hidden)]
                pub fn #method<'guard, 'account: 'guard>(
                    storage: &'guard mut Option<::hopper::__runtime::#guard<'account, Self>>,
                    page: &'account ::hopper::prelude::AccountView<'account>,
                    program: &::hopper::prelude::Address, namespace: &::hopper::prelude::Address, id: u64,
                ) -> Result<&'guard #mode #elem, ::hopper::__runtime::ProgramError> {
                    let slot = Self::checked_index(page, program, namespace, id)?;
                    let state = storage.insert(Self::#load(page, program)?);
                    Ok(&#mode state.#field[slot])
                }
            }
        });
        let page_visits = [
            (format_ident!("visit_indexed_page"), format_ident!("visit_indexed_pages"), &read, quote!(), format_ident!("get")),
            (format_ident!("visit_indexed_page_mut"), format_ident!("visit_indexed_pages_mut"), &write, quote!(mut), format_ident!("get_mut")),
        ].into_iter().map(|(name, several, load, mode, get)| quote! {
            /// Process rows in caller order against one canonical page. Each call receives the
            /// full logical ID and a reference scoped to that row. Repeated slots execute again.
            pub fn #name<Row>(page: &::hopper::prelude::AccountView<'_>, program: &::hopper::prelude::Address,
                namespace: &::hopper::prelude::Address, number: u64, rows: &[Row],
                slot_of: impl Fn(&Row) -> u8, mut visit: impl FnMut(u64, &Row, &#mode #elem) -> ::hopper::__runtime::ProgramResult)
                -> ::hopper::__runtime::ProgramResult {
                if rows.is_empty() || Self::index_id(number, 0).is_none() {
                    return Err(::hopper::__runtime::ProgramError::InvalidInstructionData);
                }
                if Self::__hopper_index_page_address(program, namespace, number)?.0 != *page.address() {
                    return Err(::hopper::__runtime::ProgramError::InvalidSeeds);
                }
                let #mode state = Self::#load(page, program)?;
                for row in rows {
                    let slot = slot_of(row);
                    let id = Self::index_id(number, slot).ok_or(::hopper::__runtime::ProgramError::InvalidInstructionData)?;
                    let cell = state.#field.#get(usize::from(slot)).ok_or(::hopper::__runtime::ProgramError::InvalidInstructionData)?;
                    visit(id, row, cell)?;
                }
                Ok(())
            }

            /// Visit records in signed row order across a first-use table of canonical pages.
            /// Page selectors and slots are checked, and each page stays borrowed through the call.
            pub fn #several<const MAX: usize, Row>(
                pages: &::hopper::hopper_runtime::remaining::RemainingAccounts<'_>,
                program: &::hopper::prelude::Address, namespace: &::hopper::prelude::Address,
                numbers: &[::hopper::prelude::WireU64], rows: &[Row],
                route: impl Fn(&Row) -> (u8, u8),
                mut visit: impl FnMut(u64, &Row, &#mode #elem) -> ::hopper::__runtime::ProgramResult,
            ) -> ::hopper::__runtime::ProgramResult {
                use ::hopper::__runtime::ProgramError;
                if numbers.len() != pages.len() {
                    return Err(ProgramError::InvalidArgument);
                }
                pages.visit_rows::<MAX, _, _, _>(rows, route, |index, account| {
                    let number = numbers[index].get();
                    if Self::index_id(number, 0).is_none() {
                        return Err(ProgramError::InvalidInstructionData);
                    }
                    if Self::__hopper_index_page_address(program, namespace, number)?.0 != *account.address() {
                        return Err(ProgramError::InvalidSeeds);
                    }
                    Ok((number, Self::#load(account, program)?))
                }, |row, slot, (number, state)| {
                    let id = Self::index_id(*number, slot).ok_or(ProgramError::InvalidInstructionData)?;
                    let cell = state.#field.#get(usize::from(slot)).ok_or(ProgramError::InvalidInstructionData)?;
                    visit(id, row, cell)
                })
            }
        });
        let index = quote!(::hopper::hopper_schema::LayoutIndex {
                layout: Self::LAYOUT_MANIFEST.name, field: stringify!(#field), slots: #slots, lanes: #lanes,
        });
        let descriptor = if let Some(bits) = &banks {
            quote! { pub const HOPPER_BANKED_INDEX: Option<::hopper::hopper_schema::BankedLayoutIndex> =
            Some(::hopper::hopper_schema::BankedLayoutIndex { index: #index, bank_bits: &[#(#bits),*] }); }
        } else if sparse {
            quote! { pub const HOPPER_MASKED_INDEX: Option<::hopper::hopper_schema::MaskedLayoutIndex> =
            Some(::hopper::hopper_schema::MaskedLayoutIndex { index: #index, page_mask: #mask }); }
        } else {
            quote!(pub const HOPPER_INDEX: Option<::hopper::hopper_schema::LayoutIndex> = Some(#index);)
        };
        let geometry = if let Some(bits) = &banks {
            quote! { const GEOMETRY: ::hopper::hopper_core::placement::BankMap =
            ::hopper::hopper_core::placement::BankMap::new(#slots, &[#(#bits),*]).unwrap(); }
        } else {
            quote! { const GEOMETRY: ::hopper::hopper_core::placement::PageGeometry =
            ::hopper::hopper_core::placement::PageGeometry::with_mask(#slots, #mask).unwrap(); }
        };
        Ok(quote! {
            #(#single_record)*
            #(#page_visits)*
            #input_dependency
            #descriptor
            /// Layout seed used for page PDAs, independent of header packing.
            pub const INDEX_ADDRESS_ID: [u8;8] = #page_seed;
            /// Physical page number and slot for a logical ID.
            pub const fn index_location(id: u64) -> (u64, u8) {
                #geometry
                GEOMETRY.locate(id)
            }
            /// Resolve the logical ID named by a page number and slot.
            pub const fn index_id(number: u64, slot: u8) -> Option<u64> {
                #geometry
                GEOMETRY.id_at(number, slot)
            }
            /// Canonical page address and bump under this program and namespace.
            pub fn index_address(program: &::hopper::prelude::Address, namespace: &::hopper::prelude::Address, id: u64)
                -> Result<(::hopper::prelude::Address, u8), ::hopper::__runtime::ProgramError> {
                Self::__hopper_index_page_address(program, namespace, Self::index_location(id).0)
            }
            fn __hopper_index_page_address(program: &::hopper::prelude::Address, namespace: &::hopper::prelude::Address, page: u64)
                -> Result<(::hopper::prelude::Address, u8), ::hopper::__runtime::ProgramError> {
                ::hopper::hopper_runtime::pda::try_find_program_address(&[
                    ::hopper::hopper_core::placement::INDEX_SEED, &Self::INDEX_ADDRESS_ID,
                    namespace.as_array(), &page.to_le_bytes()
                ], program)
            }
            fn checked_index(page: &::hopper::prelude::AccountView<'_>, program: &::hopper::prelude::Address,
                namespace: &::hopper::prelude::Address, id: u64) -> Result<usize, ::hopper::__runtime::ProgramError> {
                if Self::index_address(program, namespace, id)?.0 != *page.address() {
                    return Err(::hopper::__runtime::ProgramError::InvalidSeeds);
                }
                Ok(Self::index_location(id).1 as usize)
            }
            /// Select the checked record in an already borrowed page. Used by generated transitions.
            #[doc(hidden)]
            #[inline(always)]
            pub fn #select_field(&mut self, page: &::hopper::prelude::AccountView<'_>, program: &::hopper::prelude::Address,
                namespace: &::hopper::prelude::Address, id: u64) -> Result<&mut #elem, ::hopper::__runtime::ProgramError> {
                let slot = Self::checked_index(page, program, namespace, id)?;
                Ok(&mut self.#field[slot])
            }
            /// Lend the declared cells together after checking their canonical pages.
            #[doc(hidden)]
            pub fn #borrow_records<const N: usize, R>(
                pages: &::hopper::hopper_runtime::remaining::RemainingAccounts<'_>,
                program: &::hopper::prelude::Address,
                records: [(&::hopper::prelude::Address, u64); N],
                edit: impl FnOnce([&mut #elem; N]) -> Result<R, ::hopper::__runtime::ProgramError>,
            ) -> Result<R, ::hopper::__runtime::ProgramError> {
                ::hopper::__macro_support::with_records_mut(pages, records, Self::index_location,
                    |ns, id| Self::index_address(program, ns, id).map(|pair| pair.0),
                    |page| Self::#write(page, program), |state| &mut state.#field, edit)
            }
            /// Lend one group's shared and exclusive references to the generated handler.
            #[doc(hidden)]
            pub fn #access<'a, const N: usize>(
                pages: &::hopper::hopper_runtime::remaining::RemainingAccounts<'a>, start: usize,
                program: &::hopper::prelude::Address, records: &[(&::hopper::prelude::Address, u64); N], exclusive: &'static [bool; N],
            ) -> Result<::hopper::__macro_support::RecordPages<'a, Self, N>, ::hopper::__runtime::ProgramError> {
                ::hopper::__macro_support::prepare_records(pages, start, records, exclusive, Self::index_location,
                    |ns, id| Self::index_address(program, ns, id).map(|pair| pair.0),
                    |page| Self::#read(page, program), |page| Self::#write(page, program))
            }
            #[doc(hidden)]
            pub fn __hopper_lend_index<'b, const N: usize>(
                pages: &'b mut ::hopper::__macro_support::RecordPages<'_, Self, N>,
            ) -> Result<[::hopper::__macro_support::RecordCell<'b, #elem>; N], ::hopper::__runtime::ProgramError> {
                pages.lend(|state| &state.#field, |state| &mut state.#field)
            }
            /// Borrow one logical record for the duration of the callback.
            pub fn read_indexed<R>(page: &::hopper::prelude::AccountView<'_>, program: &::hopper::prelude::Address,
                namespace: &::hopper::prelude::Address, id: u64, read: impl FnOnce(&#elem) -> R)
                -> Result<R, ::hopper::__runtime::ProgramError> {
                let slot = Self::checked_index(page, program, namespace, id)?;
                let state = Self::#read(page, program)?;
                Ok(read(&state.#field[slot]))
            }
            /// Borrow one logical record for mutation after checking its PDA, owner, layout and write privilege.
            pub fn update_indexed(page: &::hopper::prelude::AccountView<'_>, program: &::hopper::prelude::Address,
                namespace: &::hopper::prelude::Address, id: u64, update: impl FnOnce(&mut #elem) -> ::hopper::__runtime::ProgramResult)
                -> ::hopper::__runtime::ProgramResult {
                let slot = Self::checked_index(page, program, namespace, id)?;
                let mut state = Self::#write(page, program)?;
                update(&mut state.#field[slot])
            }

            /// Mutate an execution-selected record within the caller's allowed IDs
            /// and predeclared page accounts. IDs sharing a page remain distinct.
            pub fn update_indexed_choice<const MAX_PAGES: usize>(
                pages: &::hopper::hopper_runtime::remaining::RemainingAccounts<'_>,
                program: &::hopper::prelude::Address,
                namespace: &::hopper::prelude::Address,
                allowed_ids: &[u64],
                selected: u64,
                update: impl FnOnce(&mut #elem) -> ::hopper::__runtime::ProgramResult,
            ) -> ::hopper::__runtime::ProgramResult {
                if !allowed_ids.contains(&selected) {
                    return Err(::hopper::__runtime::ProgramError::InvalidInstructionData);
                }
                let (key, _) = Self::index_address(program, namespace, selected)?;
                let page = pages.select_unique::<MAX_PAGES>(&key)?;
                let (_, slot) = Self::index_location(selected);
                let mut state = Self::#write(page, program)?;
                update(&mut state.#field[slot as usize])
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::expand;
    use quote::quote;

    #[test]
    fn rejects_incompatible_collection_declarations() {
        let state = quote!(
            #[repr(C)]
            struct Cells {
                count: u8,
                values: [u8; 8],
            }
        );
        for options in [
            quote!(indexed(field = missing)),
            quote!(indexed(field = count)),
            quote!(indexed(field = values, lanes = 16)),
            quote!(indexed(field = values, lanes = 3)),
            quote!(indexed(field = values, lanes = 2, page_mask = 2)),
            quote!(indexed(field = values, page_mask = 255)),
            quote!(indexed(
                field = values,
                placement = "no-such-placement.json"
            )),
            quote!(indexed(field = values), indexed(field = values)),
        ] {
            assert!(expand(options, state.clone()).is_err());
        }
    }

    #[test]
    fn contiguous_mask_preserves_legacy_layout_and_sparse_masks_are_distinct() {
        let state = quote!(
            #[repr(C)]
            struct Book {
                balances: [WireU64; 16],
            }
        );
        let emit = |options| expand(options, state.clone()).unwrap().to_string();
        assert_eq!(
            emit(quote!(indexed(field = balances, lanes = 4))),
            emit(quote!(indexed(field = balances, page_mask = 3)))
        );
        assert_ne!(
            emit(quote!(indexed(field = balances, page_mask = 4))),
            emit(quote!(indexed(field = balances, page_mask = 8)))
        );
        let path = std::env::temp_dir().join(format!(
            "hopper-derive-placement-{}.json",
            std::process::id()
        ));
        std::fs::write(&path, br#"{"schema":"hopper.index-placement.v1","layout":"Book","field":"balances","slots":16,"pageMask":4}"#).unwrap();
        let file = path.to_str().unwrap();
        let plan = quote!(indexed(field = balances, placement = #file));
        let from_file = emit(plan.clone());
        assert!(from_file.contains("include_bytes"));
        let changed = quote!(
            #[repr(C)]
            struct Book {
                balances: [WireU64; 8],
            }
        );
        assert!(expand(plan, changed)
            .unwrap_err()
            .to_string()
            .contains("must match"));
        std::fs::remove_file(path).unwrap();
    }
}
