//! `#[hopper::error_code]`. stable error-code enum derive.
//!
//! Decorates a `#[repr(u32)]` enum of unit variants. Emits:
//! - `From<T> for u32` using the stable codes assigned by the user (or by
//!   SHA-256 fingerprint when no `= N` discriminant is given).
//! - `From<T> for ProgramError` lowering to `ProgramError::Custom(code)`, so a
//!   handler can `return Err(MyError::Foo.into())` like Anchor's `#[error_code]`.
//! - A `code(self) -> u32` inherent method.
//! - A `variant_name(self) -> &'static str` inherent method.
//! - A `CODE_TABLE: &[(&str, u32)]` const slice so the schema crate can
//!   export the full error registry in the manifest.
//! - An `INVARIANT_TABLE: &[(&str, &str)]` slice that links each variant to
//!   the named invariant that produces it, allowing clients to display the
//!   declared check name alongside the numeric code.
//! - An `ERROR_DESCRIPTORS: &[ErrorDescriptor]` slice, one manifest row per
//!   variant: name, code, invariant and message. The message is the
//!   variant's `#[msg("...")]` when it has one, its doc comment otherwise.
//!   `hopper::program_manifest! { errors = [VaultError] }` publishes it.
//!
//! ## Design notes
//!
//! Most framework errors are codes + messages. Hopper's errors can also carry
//! `invariant = "…"`
//! metadata, so when an off-chain client sees error 0x42AA it can surface
//! "Invariant `balance_nonzero` failed" instead of "Error: 0x42AA".
//!
//! ## Example
//!
//! ```ignore
//! #[hopper::error_code]
//! #[repr(u32)]
//! pub enum VaultError {
//!     #[invariant = "balance_nonzero"]
//!     InsufficientBalance = 0x1001,
//!     #[invariant = "authority_match"]
//!     Unauthorized = 0x1002,
//!     MigrationRequired,           // auto-assigned stable code
//! }
//! ```

use proc_macro2::TokenStream;
use quote::quote;
use sha2::{Digest, Sha256};
use syn::{parse2, Fields, ItemEnum, LitInt, LitStr};

pub fn expand(_attr: TokenStream, item: TokenStream) -> syn::Result<TokenStream> {
    let input: ItemEnum = parse2(item)?;
    let enum_name = input.ident.clone();
    let enum_name_str = enum_name.to_string();

    if input
        .variants
        .iter()
        .any(|v| !matches!(v.fields, Fields::Unit))
    {
        return Err(syn::Error::new_spanned(
            &enum_name,
            "#[hopper::error_code] only supports unit variants",
        ));
    }

    let mut variant_idents = Vec::with_capacity(input.variants.len());
    let mut variant_names = Vec::with_capacity(input.variants.len());
    let mut variant_codes = Vec::with_capacity(input.variants.len());
    let mut variant_code_values = Vec::with_capacity(input.variants.len());
    let mut variant_invariants = Vec::with_capacity(input.variants.len());
    let mut variant_messages = Vec::with_capacity(input.variants.len());

    for v in &input.variants {
        let vname = v.ident.clone();
        let vname_str = vname.to_string();

        let code = match &v.discriminant {
            Some((
                _,
                syn::Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Int(li),
                    ..
                }),
            )) => li.base10_parse::<u32>()?,
            Some((_, other)) => {
                return Err(syn::Error::new_spanned(
                    other,
                    "only integer-literal discriminants are supported",
                ));
            }
            None => derive_code(&enum_name_str, &vname_str),
        };
        if is_reserved_code(code) {
            return Err(syn::Error::new_spanned(
                v,
                format!(
                    "`{vname_str}` would use error code {code:#x}, inside the range Hopper \
                     reserves for framework refusals (0xB000 entry, 0xC000 context \
                     acquisition, 0xD000 write policy, 0xE000 compute budget); give it an \
                     explicit discriminant outside 0xB000..=0xEFFF so `hopper explain` and \
                     clients can tell the two apart"
                ),
            ));
        }

        let mut invariant_name = String::new();
        for a in &v.attrs {
            if a.path().is_ident("invariant") {
                if let Ok(nv) = a.meta.require_name_value() {
                    if let syn::Expr::Lit(syn::ExprLit {
                        lit: syn::Lit::Str(s),
                        ..
                    }) = &nv.value
                    {
                        invariant_name = s.value();
                    }
                }
            }
        }

        variant_idents.push(vname);
        variant_names.push(LitStr::new(&vname_str, input.ident.span()));
        variant_codes.push(LitInt::new(&code.to_string(), input.ident.span()));
        variant_code_values.push(code);
        variant_invariants.push(LitStr::new(&invariant_name, input.ident.span()));
        variant_messages.push(LitStr::new(&variant_message(v)?, input.ident.span()));
    }

    // Build a cleaned enum that strips #[invariant] attrs (those are
    // hopper-internal) but keeps any explicit `= N` discriminants the user
    // wrote. We regenerate a new ItemEnum to emit the cleaned version.
    //
    // Variants WITHOUT an explicit discriminant get their SHA-derived code
    // written back as one. Without this, Rust assigns sequential
    // discriminants (previous + 1), so `MyError::Variant as u32` would
    // silently disagree with `code()` / `CODE_TABLE` / the wire value in
    // `ProgramError::Custom`, an audit-trail integrity hole for any
    // consumer using the natural `as` cast. Writing the code into the enum
    // also makes rustc reject a collision between a derived code and a
    // user-explicit one at compile time.
    let mut cleaned = strip_invariant_attrs(input.clone());
    for (variant, code) in cleaned.variants.iter_mut().zip(variant_code_values.iter()) {
        if variant.discriminant.is_none() {
            let lit = syn::Expr::Lit(syn::ExprLit {
                attrs: Vec::new(),
                lit: syn::Lit::Int(LitInt::new(&code.to_string(), variant.ident.span())),
            });
            variant.discriminant = Some((<syn::Token![=]>::default(), lit));
        }
    }

    let idents_for_from = variant_idents.clone();
    let codes_for_from = variant_codes.clone();
    let idents_for_name = variant_idents.clone();
    let names_for_name = variant_names.clone();
    let idents_for_code = variant_idents.clone();
    let codes_for_code = variant_codes.clone();
    let idents_for_invariant = variant_idents.clone();
    let invariants_for_variant = variant_invariants.clone();
    let idents_for_idx = variant_idents.clone();
    // Position indices for `invariant_idx(self)`. The index matches the
    // variant's position in both `CODE_TABLE` and `INVARIANT_TABLE`, so
    // a receipt carrying `failed_invariant_idx` can be resolved to a
    // name without even parsing the error code.
    //
    // The receipt slot is a single byte, so cap indices at 255. Anything
    // past that is squashed to 0xFF (= "no invariant" sentinel) rather
    // than overflowing. and we surface an early compile error so the
    // user can see the design limit up front.
    if variant_idents.len() > 255 {
        return Err(syn::Error::new_spanned(
            &enum_name,
            "#[hopper::error_code] supports at most 255 variants (receipt's failed_invariant_idx is a u8)",
        ));
    }
    let idx_values: Vec<LitInt> = (0..variant_idents.len())
        .map(|i| LitInt::new(&format!("{}u8", i), enum_name.span()))
        .collect();

    let gen = quote! {
        #cleaned

        impl #enum_name {
            /// Stable numeric error code for this variant.
            #[inline]
            pub const fn code(self) -> u32 {
                match self {
                    #( Self::#idents_for_code => #codes_for_code ),*
                }
            }

            /// Human name of this error variant.
            #[inline]
            pub const fn variant_name(self) -> &'static str {
                match self {
                    #( Self::#idents_for_name => #names_for_name ),*
                }
            }

            /// Invariant name this variant stands for, or `""` if none
            /// was declared with `#[invariant = "..."]`.
            #[inline]
            pub const fn invariant(self) -> &'static str {
                match self {
                    #( Self::#idents_for_invariant => #invariants_for_variant ),*
                }
            }

            /// Zero-based index of this variant in both `CODE_TABLE` and
            /// `INVARIANT_TABLE`. Stamped into receipts as
            /// `failed_invariant_idx` so off-chain consumers can jump
            /// straight to the registry row without a linear scan.
            ///
            /// Returns `0xFF` only if the enum ever grows beyond 255
            /// variants (which would also break the receipt wire slot
            /// by design. such an enum is already an anti-pattern).
            #[inline]
            pub const fn invariant_idx(self) -> u8 {
                match self {
                    #( Self::#idents_for_idx => #idx_values ),*
                }
            }

            /// Full error-code registry as `(name, code)` tuples. The schema
            /// crate consumes this via the `SchemaExport` path to emit the
            /// manifest's `errors[]` array.
            pub const CODE_TABLE: &'static [(&'static str, u32)] = &[
                #( (#variant_names, #variant_codes) ),*
            ];

            /// Map each variant name to the invariant it represents
            /// (empty string if no `#[invariant = "…"]` was declared).
            pub const INVARIANT_TABLE: &'static [(&'static str, &'static str)] = &[
                #( (#variant_names, #variant_invariants) ),*
            ];

            /// One manifest row per variant: name, code, the invariant it
            /// reports and its message. List the enum under `errors = [..]`
            /// in `hopper::program_manifest!` and the rows reach the
            /// manifest, the Anchor IDL projection and generated clients.
            pub const ERROR_DESCRIPTORS: &'static [::hopper::hopper_schema::ErrorDescriptor] = &[
                #( ::hopper::hopper_schema::ErrorDescriptor {
                    name: #variant_names,
                    code: #variant_codes,
                    invariant: #variant_invariants,
                    doc: #variant_messages,
                } ),*
            ];
        }

        impl ::core::convert::From<#enum_name> for u32 {
            #[inline]
            fn from(e: #enum_name) -> u32 {
                match e {
                    #( #enum_name::#idents_for_from => #codes_for_from ),*
                }
            }
        }

        // Lower straight into the program-return channel so handlers can write
        // `return Err(MyError::Foo.into())` exactly like Anchor's `#[error_code]`.
        // The stable code rides in `ProgramError::Custom(u32)`; the runtime then
        // packs it into the syscall return slot.
        impl ::core::convert::From<#enum_name> for ::hopper::__runtime::ProgramError {
            #[inline]
            fn from(e: #enum_name) -> ::hopper::__runtime::ProgramError {
                ::hopper::__runtime::ProgramError::Custom(e.code())
            }
        }
    };

    Ok(gen)
}

fn strip_invariant_attrs(mut e: ItemEnum) -> ItemEnum {
    for v in &mut e.variants {
        v.attrs
            .retain(|a| !a.path().is_ident("invariant") && !a.path().is_ident("msg"));
    }
    e
}

/// The message a client shows for a variant: `#[msg("...")]` when present,
/// the doc comment joined into one line otherwise, empty when neither.
fn variant_message(v: &syn::Variant) -> syn::Result<String> {
    for a in &v.attrs {
        if a.path().is_ident("msg") {
            return Ok(a.parse_args::<LitStr>()?.value());
        }
    }
    let mut lines = Vec::new();
    for a in &v.attrs {
        if !a.path().is_ident("doc") {
            continue;
        }
        if let Ok(nv) = a.meta.require_name_value() {
            if let syn::Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(text),
                ..
            }) = &nv.value
            {
                let line = text.value();
                let line = line.trim();
                if !line.is_empty() {
                    lines.push(line.to_owned());
                }
            }
        }
    }
    Ok(lines.join(" "))
}

/// Whether a code lands in a page the framework's own refusals use
/// (`ERR_TOO_MANY_ACCOUNTS` at `0xB001`, `Custom(0xC000 | idx)` context
/// acquisition, `Custom(0xD000 | idx)` write policy, `ERR_INSUFFICIENT_CU`
/// at `0xE000`). A user code there is indistinguishable from a framework
/// refusal, so the macro refuses it; a fingerprint-derived code that lands
/// there (a 3-in-2^19 chance) gets the same error and an explicit
/// discriminant fixes it.
fn is_reserved_code(code: u32) -> bool {
    (0xB000..=0xEFFF).contains(&code)
}

fn derive_code(enum_name: &str, variant_name: &str) -> u32 {
    let mut h = Sha256::new();
    h.update(b"hopper:error:");
    h.update(enum_name.as_bytes());
    h.update(b":");
    h.update(variant_name.as_bytes());
    let d = h.finalize();
    // Low 31 bits only, to keep space for user-explicit high-bit codes.
    let code = u32::from_le_bytes([d[0], d[1], d[2], d[3]]) & 0x7FFF_FFFF;
    if code == 0 {
        1
    } else {
        code
    }
}

#[cfg(test)]
mod reserved_code_tests {
    use super::*;
    use quote::quote;

    #[test]
    fn a_user_code_inside_a_framework_page_is_refused() {
        let item = quote! { pub enum E { Bad = 0xC003 } };
        let err = expand(proc_macro2::TokenStream::new(), item)
            .expect_err("a code in the context-acquisition page must be refused");
        assert!(err.to_string().contains("reserves"), "{err}");
        for code in [0xB001u32, 0xD000, 0xE000, 0xEFFF] {
            let lit = proc_macro2::Literal::u32_unsuffixed(code);
            let item = quote! { pub enum E { Bad = #lit } };
            assert!(
                expand(proc_macro2::TokenStream::new(), item).is_err(),
                "{code:#x}"
            );
        }
    }

    #[test]
    fn each_variant_gets_a_manifest_row_with_its_message() {
        let item = quote! {
            pub enum VaultError {
                /// The vault holds
                /// less than the request.
                #[invariant = "balance_covers_withdrawal"]
                InsufficientBalance = 6000,
                #[msg("Only the vault authority may do this")]
                Unauthorized = 6001,
                Paused = 6002,
            }
        };
        let out = expand(proc_macro2::TokenStream::new(), item)
            .expect("expands")
            .to_string();
        assert!(out.contains("ERROR_DESCRIPTORS"), "{out}");
        assert!(
            out.contains(
                "name : \"InsufficientBalance\" , code : 6000 , invariant : \
                 \"balance_covers_withdrawal\" , doc : \"The vault holds less than the request.\""
            ),
            "{out}"
        );
        assert!(
            out.contains(
                "name : \"Unauthorized\" , code : 6001 , invariant : \"\" , doc : \
                 \"Only the vault authority may do this\""
            ),
            "{out}"
        );
        assert!(
            out.contains("name : \"Paused\" , code : 6002 , invariant : \"\" , doc : \"\""),
            "{out}"
        );
        // `#[msg]` is Hopper's to read; rustc never sees it.
        assert!(!out.contains("# [msg"), "{out}");
    }

    #[test]
    fn a_user_code_outside_the_pages_expands() {
        for code in [6000u32, 0xAFFF, 0xF000, 1] {
            let lit = proc_macro2::Literal::u32_unsuffixed(code);
            let item = quote! { pub enum E { Fine = #lit } };
            expand(proc_macro2::TokenStream::new(), item).expect("expands");
        }
    }
}
