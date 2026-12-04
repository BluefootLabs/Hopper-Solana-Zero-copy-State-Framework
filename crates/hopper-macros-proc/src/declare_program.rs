//! Import a Hopper program interface at compile time.
//!
//! The generated module provides instruction builders that borrow the caller's
//! addresses, role positions by name, and the SHA-256 of the vendored JSON.
//! Pass the target program address to a generated builder. Pass its returned
//! instruction view to your CPI call.
//!
//! The `cpi` module holds one call per instruction: a struct of the accounts
//! and arguments whose `invoke` makes the CPI. For an instruction the manifest
//! says returns a value, `invoke` reads the return data, checks that the
//! called program is the one that set it and that the length is exact, and
//! returns the value.
//!
//! ```ignore
//! hopper::declare_program!(desk, "interfaces/desk.json", id = "Desk...");
//!
//! let price: u64 = desk::cpi::Quote { book, amount }.invoke()?;
//! ```
//!
//! `id` is the importing program saying which deployment it calls. Without
//! it, and without a `program_id` in the manifest, each call has `invoke_on`,
//! which takes the address.
//!
//! An optional `facts` selection also generates on-chain verifiers for earlier
//! top-level instructions in the same transaction. With portable body layouts,
//! fields are available by name in a borrowed typed view.
//!
//! ```ignore
//! hopper::declare_program!(issuer, "interfaces/issuer.json", facts { DECISION });
//! ```
//!
//! `FINGERPRINT` identifies the input file. Verify who published that interface
//! and which deployed program it describes when choosing a dependency.
//!
//! The file can also be an Anchor IDL, of either generation:
//!
//! ```ignore
//! hopper::declare_program!(amm, "idl/amm.json");
//!
//! let out: u64 = amm::cpi::Swap { pool, user, amount_in, minimum_out }.invoke()?;
//! ```
//!
//! An instruction whose arguments all have a fixed size gets the same
//! typed call a Hopper manifest gives. One with a string, a vector or an
//! option among them gets a call with its accounts and
//! `invoke_with_data(data)`, where the caller encodes the data and the call
//! checks that it starts with the instruction's discriminator. See
//! [`anchor`] for what is read and how arguments are named.

use std::path::PathBuf;

use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use sha2::{Digest, Sha256};
use syn::{parse2, Ident, LitStr, Token};
mod anchor;
mod facts;

/// Input of the `declare_program!` macro: `<ident>, "path/to/manifest.json"`,
/// then optionally `id = "<address>"` and `facts { .. }`, in either order.
struct Input {
    module_name: Ident,
    manifest_path: LitStr,
    /// The address the importing crate says the program is deployed at.
    id: Option<LitStr>,
    facts: Vec<facts::Binding>,
}

impl syn::parse::Parse for Input {
    fn parse(input: syn::parse::ParseStream<'_>) -> syn::Result<Self> {
        let module_name: Ident = input.parse()?;
        let _: Token![,] = input.parse()?;
        let manifest_path: LitStr = input.parse()?;
        let mut id: Option<LitStr> = None;
        let mut facts = Vec::new();
        while !input.is_empty() {
            input.parse::<Token![,]>()?;
            if input.is_empty() {
                break;
            }
            let keyword: Ident = input.parse()?;
            if keyword == "id" {
                if id.is_some() {
                    return Err(syn::Error::new(keyword.span(), "`id` is given twice"));
                }
                input.parse::<Token![=]>()?;
                id = Some(input.parse()?);
            } else if keyword == "facts" {
                if !facts.is_empty() {
                    return Err(syn::Error::new(keyword.span(), "`facts` is given twice"));
                }
                let content;
                syn::braced!(content in input);
                facts = content
                    .parse_terminated(facts::Binding::parse, Token![,])?
                    .into_iter()
                    .collect();
                if facts.is_empty() {
                    return Err(syn::Error::new(
                        keyword.span(),
                        "select at least one account fact",
                    ));
                }
            } else {
                return Err(syn::Error::new(
                    keyword.span(),
                    "expected `id = \"<address>\"` or `facts { NAME: [Body, ...] }`",
                ));
            }
        }
        Ok(Self {
            module_name,
            manifest_path,
            id,
            facts,
        })
    }
}

pub fn expand(input: TokenStream) -> syn::Result<TokenStream> {
    let Input {
        module_name,
        manifest_path,
        id,
        facts,
    } = parse2(input)?;

    // Resolve relative paths against CARGO_MANIFEST_DIR so users can
    // write `declare_program!(amm, "idl/amm.json")` from anywhere.
    let candidate = PathBuf::from(manifest_path.value());
    let resolved = if candidate.is_absolute() {
        candidate
    } else {
        let root = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(root).join(candidate)
    };

    let manifest_bytes = std::fs::read(&resolved).map_err(|e| {
        syn::Error::new_spanned(
            &manifest_path,
            format!(
                "declare_program!: could not read `{}`: {e}",
                resolved.display()
            ),
        )
    })?;

    let fingerprint: [u8; 32] = {
        let mut h = Sha256::new();
        h.update(&manifest_bytes);
        h.finalize().into()
    };
    let fingerprint_bytes: Vec<u8> = fingerprint.to_vec();
    let source_path = resolved
        .to_str()
        .ok_or_else(|| syn::Error::new_spanned(&manifest_path, "manifest path must be UTF-8"))?;

    let manifest_json: serde_json::Value =
        serde_json::from_slice(&manifest_bytes).map_err(|e| {
            syn::Error::new_spanned(
                &manifest_path,
                format!("declare_program!: invalid JSON: {e}"),
            )
        })?;

    // An Anchor IDL says what a manifest's instruction rows say, in other
    // words. It is rewritten into those rows here, and everything below
    // reads one shape. `FINGERPRINT` stays the hash of the file as given.
    let manifest_json = if anchor::is_anchor_idl(&manifest_json) {
        if !facts.is_empty() {
            return Err(syn::Error::new_spanned(
                &manifest_path,
                "declare_program!: `facts { .. }` selects account facts a Hopper manifest \
                 declares, and this file is an Anchor IDL, which declares none",
            ));
        }
        anchor::to_manifest(&manifest_json, &manifest_path)?
    } else {
        manifest_json
    };

    let program_name_lit = manifest_json
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("(unknown)");
    let (body_aliases, fact_module) =
        facts::generate(&module_name, &manifest_json, &manifest_path, &facts)?;
    let program_id_str = manifest_json
        .get("program_id")
        .and_then(|v| v.as_str())
        .unwrap_or("");

    // Every instruction becomes: a `<Name>Args` struct, a
    // `<Name>Accounts` struct, and a free `fn <name_snake>(accounts,
    // args) -> Instruction`.
    let instructions = manifest_json
        .get("instructions")
        .and_then(|v| v.as_array())
        .ok_or_else(|| {
            syn::Error::new_spanned(
                &manifest_path,
                "declare_program!: manifest has no `instructions` array",
            )
        })?;

    // The program's address. `id = "..."` is the importing crate saying
    // which deployment it calls, and it has to be an address. A
    // `program_id` in the manifest is used when the macro call gives none
    // and the string decodes.
    let decode = |text: &str| -> Option<Vec<u8>> {
        bs58::decode(text)
            .into_vec()
            .ok()
            .filter(|bytes| bytes.len() == 32)
    };
    let program_id_bytes: Option<Vec<u8>> = match &id {
        Some(literal) => Some(decode(&literal.value()).ok_or_else(|| {
            syn::Error::new_spanned(
                literal,
                "declare_program!: `id` must be a base58 address of 32 bytes",
            )
        })?),
        None => decode(program_id_str),
    };
    let id_item = match &program_id_bytes {
        Some(bytes) => quote! {
            /// The address this program is called at: the `id` given to
            /// `declare_program!`, or the manifest's `program_id`.
            /// `cpi::*::invoke` calls this program and accepts return data
            /// only from it.
            pub const ID: ::hopper::__runtime::Address =
                ::hopper::__runtime::Address::new_from_array([#( #bytes ),*]);

            /// The program as an account type: a context field declared
            /// `Program<'info, Id>` accepts this program's account and no
            /// other.
            pub struct Id;

            impl ::hopper::__runtime::ProgramId for Id {
                const ID: ::hopper::__runtime::Address = ID;
            }
        },
        None => TokenStream::new(),
    };

    let mut instruction_items: Vec<TokenStream> = Vec::new();
    let mut role_modules = Vec::new();
    let mut calls = Vec::new();
    // Two instruction names can spell one call name (`step_1`, `step1`).
    let mut call_names: std::collections::BTreeMap<String, String> =
        std::collections::BTreeMap::new();
    for ix in instructions {
        if let Some(name) = ix.get("name").and_then(|v| v.as_str()) {
            if let Some(other) = call_names.insert(snake_to_pascal(name), name.to_string()) {
                if other != name {
                    return Err(syn::Error::new_spanned(
                        &manifest_path,
                        format!(
                            "declare_program!: instructions `{other}` and `{name}` would both \
                             be the call `cpi::{}`",
                            snake_to_pascal(name)
                        ),
                    ));
                }
            }
        }
        let (builder, roles, call) = build_instruction(
            ix,
            &manifest_json,
            &manifest_path,
            program_id_bytes.is_some(),
        )?;
        instruction_items.push(builder);
        role_modules.push(roles);
        calls.push(call);
    }

    let expanded = quote! {
        #body_aliases
        #[doc = concat!("Typed CPI surface for the `", #program_name_lit, "` Hopper program.")]
        pub mod #module_name {
            #![allow(dead_code, non_snake_case, non_camel_case_types)]
            const _: () = { let _ = include_bytes!(#source_path); };
            #fact_module
            /// Account positions from the imported instruction interface.
            pub mod role { #(#role_modules)* }

            /// SHA-256 of the manifest bytes this module was generated from.
            ///
            /// Compare with a trusted copy to identify the exact build input.
            pub const FINGERPRINT: [u8; 32] = [#( #fingerprint_bytes ),*];

            /// Human-readable program name from the manifest.
            pub const PROGRAM_NAME: &str = #program_name_lit;

            /// Base58 program id encoded in the manifest. Empty
            /// when the manifest did not embed one; callers should
            /// supply their own in that case.
            pub const PROGRAM_ID_STR: &str = #program_id_str;

            #id_item

            /// One call per instruction: accounts, arguments, the CPI, and
            /// the value the instruction returns.
            ///
            /// `invoke` and `invoke_signed` exist when the manifest names
            /// the program's address; `invoke_on` takes the address. An
            /// account this program holds for the instruction (`State`,
            /// `StateMut`) is passed from inside `lend` or `lend_mut`.
            ///
            /// An instruction with a bounded string, a bounded vector or a
            /// trailing byte slice among its arguments has no call here:
            /// its data has a length the caller chooses, which these
            /// fixed-size calls do not encode.
            ///
            /// An instruction read from an Anchor IDL with a string, a
            /// vector or an option among its arguments has a call with its
            /// accounts and `invoke_with_data`: the caller encodes the
            /// data, and the call refuses data that does not start with
            /// the instruction's discriminator.
            pub mod cpi {
                #( #calls )*
            }

            /// Built instruction parts returned by generated CPI builders.
            ///
            /// The account metas borrow addresses from the caller-owned
            /// `<Name>Accounts` value. Keep that value alive until the CPI
            /// invoke using the `view()` helper has completed.
            #[derive(Clone, Debug)]
            pub struct BuiltInstruction<'a, const A: usize, const D: usize> {
                pub program_id: &'a ::hopper::__runtime::Address,
                pub accounts: [::hopper::__runtime::InstructionAccount<'a>; A],
                pub data: [u8; D],
            }

            impl<'a, const A: usize, const D: usize> BuiltInstruction<'a, A, D> {
                pub fn view<'b>(&'b self) -> ::hopper::__runtime::InstructionView<'a, 'b, 'a, 'b>
                where
                    'a: 'b,
                {
                    ::hopper::__runtime::InstructionView {
                        program_id: self.program_id,
                        accounts: &self.accounts,
                        data: &self.data,
                    }
                }
            }

            /// Static resolver metadata generated from the manifest.
            #[derive(Clone, Copy, Debug)]
            pub struct AccountSpec {
                pub name: &'static str,
                pub writable: bool,
                pub signer: bool,
                pub resolver: &'static str,
                pub layout_ref: &'static str,
                pub lifecycle: &'static str,
                pub payer: &'static str,
                pub expected_address: &'static str,
                pub expected_owner: &'static str,
                pub optional: bool,
                pub seeds: &'static [&'static str],
            }

            /// Static effect metadata generated from the manifest.
            #[derive(Clone, Copy, Debug)]
            pub struct EffectSpec {
                pub kind: &'static str,
                pub target: &'static str,
                pub layout_ref: &'static str,
                pub reason: &'static str,
            }

            /// Static instruction metadata generated alongside the builder.
            #[derive(Clone, Copy, Debug)]
            pub struct InstructionSpec {
                pub name: &'static str,
                pub tag: u8,
                pub args_size: usize,
                pub account_count: usize,
                pub accounts: &'static [AccountSpec],
                pub effects: &'static [EffectSpec],
            }

            #( #instruction_items )*
        }
    };

    Ok(expanded)
}

/// Whether the context an exported manifest lists for `instruction` marks
/// `account` optional. An instruction's own account rows carry the name and
/// the privileges; the context rows carry the rest.
fn context_marks_optional(manifest: &serde_json::Value, instruction: &str, account: &str) -> bool {
    let Some(contexts) = manifest.get("contexts").and_then(|v| v.as_array()) else {
        return false;
    };
    contexts
        .iter()
        .filter(|context| {
            context
                .get("instructions")
                .and_then(|v| v.as_array())
                .is_some_and(|names| names.iter().any(|n| n.as_str() == Some(instruction)))
        })
        .filter_map(|context| context.get("accounts").and_then(|v| v.as_array()))
        .flatten()
        .any(|row| {
            row.get("name").and_then(|v| v.as_str()) == Some(account)
                && row.get("optional").and_then(|v| v.as_bool()) == Some(true)
        })
}

fn build_instruction(
    ix: &serde_json::Value,
    manifest: &serde_json::Value,
    manifest_span: &LitStr,
    has_program_id: bool,
) -> syn::Result<(TokenStream, TokenStream, TokenStream)> {
    let name = ix
        .get("name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| syn::Error::new_spanned(manifest_span, "instruction missing `name`"))?;
    let tag = ix
        .get("tag")
        .and_then(|v| v.as_u64())
        .and_then(|n| u8::try_from(n).ok())
        .ok_or_else(|| {
            syn::Error::new_spanned(
                manifest_span,
                format!("instruction `{name}` requires a byte tag"),
            )
        })?;
    let mut discriminator = ix
        .get("discriminatorBytes")
        .or_else(|| ix.get("discriminator_bytes"))
        .map(|value| serde_json::from_value::<Vec<u8>>(value.clone()))
        .transpose()
        .map_err(|e| syn::Error::new_spanned(manifest_span, e))?
        .unwrap_or_default();
    if discriminator.is_empty() {
        discriminator.push(tag);
    }
    if discriminator.len() > 8 || discriminator[0] != tag {
        return Err(syn::Error::new_spanned(
            manifest_span,
            format!(
                "instruction `{name}` requires 1..=8 discriminator bytes beginning with tag {tag}"
            ),
        ));
    }
    let prefix_len = discriminator.len();

    let name_ident = format_ident!("{}", camel_to_snake(name));
    let args_struct_ident = format_ident!("{}Args", name);
    let accounts_struct_ident = format_ident!("{}Accounts", name);
    let account_specs_ident = format_ident!("{}_ACCOUNT_SPECS", upper_snake(name));
    let effect_specs_ident = format_ident!("{}_EFFECT_SPECS", upper_snake(name));
    let spec_ident = format_ident!("{}_SPEC", upper_snake(name));

    let args = ix
        .get("args")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let accounts = ix
        .get("accounts")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    // An instruction from an Anchor IDL whose arguments do not all have a
    // fixed size: the caller encodes its data. It gets its accounts, its
    // discriminator and a call that takes the data, and no builder that
    // would write a fixed-size buffer.
    let caller_encoded = ix
        .get("callerEncodedArgs")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let discriminator_ident = format_ident!("{}_DISCRIMINATOR", upper_snake(name));

    let mut args_fields: Vec<TokenStream> = Vec::new();
    let mut args_serialize: Vec<TokenStream> = Vec::new();
    let mut arg_rows: Vec<(String, usize, Option<String>)> = Vec::new();
    // Whether `cpi` gets a call for this instruction.
    let mut callable = true;
    for a in &args {
        let aname = a
            .get("name")
            .and_then(|v| v.as_str())
            .ok_or_else(|| syn::Error::new_spanned(manifest_span, "arg missing `name`"))?;
        let size = a.get("size").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let canonical_type = a
            .get("canonical_type")
            .or_else(|| a.get("type"))
            .and_then(|v| v.as_str());
        // A type this macro knows the width of has to come with that width:
        // the buffer is sized from `size` and written from the type, so a
        // row that disagrees with itself would write out of bounds or shift
        // every later argument.
        if let Some(width) = known_width(canonical_type.unwrap_or("").trim()) {
            if size != width {
                return Err(syn::Error::new_spanned(
                    manifest_span,
                    format!(
                        "instruction `{name}`: argument `{aname}` is `{}` ({width} bytes) and \
                         the manifest gives its size as {size}",
                        canonical_type.unwrap_or("").trim()
                    ),
                ));
            }
        }
        // The call writes fixed-width arguments. A bounded string or vector,
        // or a trailing byte slice, has a length the caller chooses, which
        // the fixed buffer cannot carry.
        let encoding = a
            .get("encoding")
            .and_then(|v| v.as_str())
            .unwrap_or("fixed");
        if size == 0 || !encoding.eq_ignore_ascii_case("fixed") {
            callable = false;
        }
        let field = format_ident!("{}", aname);
        let (ty, serialize_stmt) =
            arg_type_for_descriptor(size, canonical_type, &quote! { __args.#field });
        args_fields.push(quote! { pub #field: #ty, });
        args_serialize.push(serialize_stmt);
        arg_rows.push((aname.to_string(), size, canonical_type.map(str::to_string)));
    }

    let mut account_fields: Vec<TokenStream> = Vec::new();
    let mut account_metas: Vec<TokenStream> = Vec::new();
    let mut account_specs: Vec<TokenStream> = Vec::new();
    let mut role_indices = Vec::new();
    let mut account_rows: Vec<(String, bool, bool, bool)> = Vec::new();
    for (index, acct) in accounts.iter().enumerate() {
        let aname = acct
            .get("name")
            .and_then(|v| v.as_str())
            .ok_or_else(|| syn::Error::new_spanned(manifest_span, "account missing `name`"))?;
        let writable = acct
            .get("writable")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let signer = acct
            .get("signer")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let field = format_ident!("{}", aname);
        account_fields.push(quote! { pub #field: ::hopper::__runtime::Address, });
        role_indices
            .push(quote!(#[allow(non_upper_case_globals)] pub const #field: usize = #index;));
        account_metas.push(quote! {
            ::hopper::__runtime::InstructionAccount::new(&__accounts.#field, #writable, #signer)
        });

        let resolver = account_resolver(acct);
        let layout_ref = json_str(acct, "layout_ref").or_else_empty(json_str(acct, "layoutRef"));
        let lifecycle = account_lifecycle(acct);
        let payer = json_str(acct, "payer");
        let expected_address =
            json_str(acct, "expected_address").or_else_empty(json_str(acct, "address"));
        let expected_owner =
            json_str(acct, "expected_owner").or_else_empty(json_str(acct, "owner"));
        let optional = acct
            .get("optional")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
            || context_marks_optional(manifest, name, aname);
        account_rows.push((aname.to_string(), writable, signer, optional));
        let seeds = json_string_array(acct, "seeds");
        let seed_lits = seeds.iter().map(String::as_str);
        account_specs.push(quote! {
            AccountSpec {
                name: #aname,
                writable: #writable,
                signer: #signer,
                resolver: #resolver,
                layout_ref: #layout_ref,
                lifecycle: #lifecycle,
                payer: #payer,
                expected_address: #expected_address,
                expected_owner: #expected_owner,
                optional: #optional,
                seeds: &[ #( #seed_lits ),* ],
            }
        });
    }

    let effect_specs = instruction_effect_specs(ix, &accounts);
    let call = if callable || caller_encoded {
        build_call(
            ix,
            manifest_span,
            name,
            &discriminator,
            &account_rows,
            &arg_rows,
            has_program_id,
            caller_encoded,
        )?
    } else {
        TokenStream::new()
    };

    let tag_byte: u8 = tag;

    let accounts_count = account_fields.len();
    let args_size: usize = args
        .iter()
        .map(|a| a.get("size").and_then(|v| v.as_u64()).unwrap_or(0) as usize)
        .sum();
    let data_size = prefix_len + args_size;

    // The fixed-size builder and the two structs it takes. An instruction
    // whose data the caller encodes has none of the three.
    let builder = if caller_encoded {
        TokenStream::new()
    } else {
        quote! {
            /// Typed account metas for this instruction.
            #[derive(Clone, Copy, Debug)]
            pub struct #accounts_struct_ident {
                #( #account_fields )*
            }

            /// Typed argument payload for this instruction.
            #[derive(Clone, Copy, Debug)]
            pub struct #args_struct_ident {
                #( #args_fields )*
            }

            /// Build a CPI-ready instruction struct. The discriminator
            /// prefix is stamped automatically; args serialize little-
            /// endian to match Hopper's `#[hopper::args]` layout.
            ///
            /// The caller supplies the program id because manifest
            /// fingerprints can stay portable across clusters while
            /// the deployed program id changes. When the manifest
            /// embedded a `program_id`, `PROGRAM_ID_STR` carries its
            /// base58 form.
            pub fn #name_ident<'a>(
                __program_id: &'a ::hopper::__runtime::Address,
                __accounts: &'a #accounts_struct_ident,
                __args: #args_struct_ident,
            ) -> BuiltInstruction<'a, #accounts_count, #data_size> {
                let accounts = [ #( #account_metas ),* ];
                let mut data = [0u8; #data_size];
                data[..#prefix_len].copy_from_slice(&[#(#discriminator),*]);
                let mut __offset: usize = #prefix_len;
                #( #args_serialize )*
                let _ = __offset;
                BuiltInstruction {
                    program_id: __program_id,
                    accounts,
                    data,
                }
            }
        }
    };

    Ok((
        quote! {
            /// The bytes this instruction's data starts with.
            pub const #discriminator_ident: [u8; #prefix_len] = [#(#discriminator),*];

            pub const #account_specs_ident: &[AccountSpec] = &[
                #( #account_specs ),*
            ];

            pub const #effect_specs_ident: &[EffectSpec] = &[
                #( #effect_specs ),*
            ];

            pub const #spec_ident: InstructionSpec = InstructionSpec {
                name: #name,
                tag: #tag_byte,
                args_size: #args_size,
                account_count: #accounts_count,
                accounts: #account_specs_ident,
                effects: #effect_specs_ident,
            };

            #builder
        },
        quote! { pub mod #name_ident { #(#role_indices)* } },
        call,
    ))
}

/// What an instruction returns, as the call reads it.
enum Returns {
    Nothing,
    /// A native integer, read little-endian.
    Integer(TokenStream),
    Bool,
    /// A type whose bytes are the value: `u8`, `i8`, a byte array, an address.
    Wire(TokenStream),
    /// A type the manifest names and this crate does not define. The caller
    /// supplies it, and its size is checked against the manifest's.
    Named(usize),
}

fn returns_of(ix: &serde_json::Value, manifest_span: &LitStr, name: &str) -> syn::Result<Returns> {
    let Some(returned) = ix.get("returns").filter(|value| !value.is_null()) else {
        return Ok(Returns::Nothing);
    };
    let refuse = |message: String| Err(syn::Error::new_spanned(manifest_span, message));
    let Some(size) = returned
        .get("size")
        .and_then(|v| v.as_u64())
        .map(|n| n as usize)
    else {
        return refuse(format!("instruction `{name}`: `returns` requires a `size`"));
    };
    if size == 0 || size > 1024 {
        return refuse(format!(
            "instruction `{name}`: a returned value is 1 to 1,024 bytes, and the manifest says {size}"
        ));
    }
    let spelled = returned
        .get("type")
        .or_else(|| returned.get("canonical_type"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let integer = |ty: TokenStream, width: usize| {
        if size == width {
            Ok(Returns::Integer(ty))
        } else {
            refuse(format!(
                "instruction `{name}`: the manifest says it returns `{spelled}` in {size} bytes"
            ))
        }
    };
    match spelled {
        "bool" | "WireBool" | "LeBool" if size == 1 => Ok(Returns::Bool),
        "u8" if size == 1 => Ok(Returns::Wire(quote!(u8))),
        "i8" if size == 1 => Ok(Returns::Wire(quote!(i8))),
        "u16" | "WireU16" | "LeU16" => integer(quote!(u16), 2),
        "i16" | "WireI16" | "LeI16" => integer(quote!(i16), 2),
        "u32" | "WireU32" | "LeU32" => integer(quote!(u32), 4),
        "i32" | "WireI32" | "LeI32" => integer(quote!(i32), 4),
        "u64" | "WireU64" | "LeU64" => integer(quote!(u64), 8),
        "i64" | "WireI64" | "LeI64" => integer(quote!(i64), 8),
        "u128" | "WireU128" | "LeU128" => integer(quote!(u128), 16),
        "i128" | "WireI128" | "LeI128" => integer(quote!(i128), 16),
        "Address" | "Pubkey" | "PublicKey" | "UntypedAddress" if size == 32 => {
            Ok(Returns::Wire(quote!(::hopper::__runtime::Address)))
        }
        other if other.starts_with("[u8;") => Ok(Returns::Wire(quote!([u8; #size]))),
        _ => Ok(Returns::Named(size)),
    }
}

/// The byte width of an argument type this macro encodes by name.
fn known_width(canonical: &str) -> Option<usize> {
    Some(match canonical {
        "bool" | "WireBool" | "LeBool" | "u8" | "i8" => 1,
        "u16" | "WireU16" | "LeU16" | "i16" | "WireI16" | "LeI16" => 2,
        "u32" | "WireU32" | "LeU32" | "i32" | "WireI32" | "LeI32" => 4,
        "u64" | "WireU64" | "LeU64" | "i64" | "WireI64" | "LeI64" => 8,
        "u128" | "WireU128" | "LeU128" | "i128" | "WireI128" | "LeI128" => 16,
        "Address" | "Pubkey" | "PublicKey" | "UntypedAddress" => 32,
        _ => return None,
    })
}

/// One instruction as a call: the accounts it takes as views, its arguments,
/// the CPI, and the value it returns.
#[allow(clippy::too_many_arguments)]
fn build_call(
    ix: &serde_json::Value,
    manifest_span: &LitStr,
    name: &str,
    discriminator: &[u8],
    accounts: &[(String, bool, bool, bool)],
    args: &[(String, usize, Option<String>)],
    has_program_id: bool,
    caller_encoded: bool,
) -> syn::Result<TokenStream> {
    let call_ident = format_ident!("{}", snake_to_pascal(name));
    let prefix_len = discriminator.len();
    let account_count = accounts.len();
    let data_size = prefix_len + args.iter().map(|(_, size, _)| size).sum::<usize>();

    let mut fields: Vec<TokenStream> = Vec::new();
    let mut metas: Vec<TokenStream> = Vec::new();
    let mut views: Vec<TokenStream> = Vec::new();
    for (account, writable, signer, optional) in accounts {
        let field = format_ident!("{}", account);
        let role = match (writable, signer) {
            (true, true) => "writable, signer",
            (true, false) => "writable",
            (false, true) => "signer",
            (false, false) => "read-only",
        };
        let doc = if *optional {
            format!(
                "Account `{account}` ({role}). Optional: pass the called program's own account to leave it out."
            )
        } else {
            format!("Account `{account}` ({role}).")
        };
        fields.push(quote! {
            #[doc = #doc]
            pub #field: &'a ::hopper::__runtime::AccountView<'a>,
        });
        if *optional && (*writable || *signer) {
            metas.push(quote! {
                {
                    let __present = self.#field.address() != __program;
                    ::hopper::__runtime::InstructionAccount::new(
                        self.#field.address(),
                        #writable && __present,
                        #signer && __present,
                    )
                }
            });
        } else {
            metas.push(quote! {
                ::hopper::__runtime::InstructionAccount::new(
                    self.#field.address(),
                    #writable,
                    #signer,
                )
            });
        }
        views.push(quote! { self.#field });
    }
    let mut serialize: Vec<TokenStream> = Vec::new();
    for (arg, size, canonical) in args {
        // An argument that shares its name with an account is spelled
        // `<name>_arg`, so both fit in one struct.
        let field = if accounts.iter().any(|(account, ..)| account == arg) {
            format_ident!("{}_arg", arg)
        } else {
            format_ident!("{}", arg)
        };
        let (ty, statement) =
            arg_type_for_descriptor(*size, canonical.as_deref(), &quote! { self.#field });
        let doc = format!("Argument `{arg}`.");
        fields.push(quote! {
            #[doc = #doc]
            pub #field: #ty,
        });
        serialize.push(statement);
    }

    let (generics, bound, returned, read) = match returns_of(ix, manifest_span, name)? {
        Returns::Nothing => (
            TokenStream::new(),
            TokenStream::new(),
            quote!(()),
            quote! { ::core::result::Result::Ok(()) },
        ),
        Returns::Integer(ty) => (
            TokenStream::new(),
            TokenStream::new(),
            ty.clone(),
            quote! { ::hopper::return_data::read_return_le::<#ty>(__program) },
        ),
        Returns::Bool => (
            TokenStream::new(),
            TokenStream::new(),
            quote!(bool),
            quote! { ::hopper::return_data::read_return_bool(__program) },
        ),
        Returns::Wire(ty) => (
            TokenStream::new(),
            TokenStream::new(),
            ty.clone(),
            quote! { ::hopper::return_data::read_return_exact::<#ty>(__program) },
        ),
        Returns::Named(size) => (
            quote! { <__T: ::hopper::__runtime::Pod> },
            quote! { ::<__T> },
            quote!(__T),
            quote! {
                let () = ::hopper::__macro_support::ReturnSize::<__T, #size>::MATCHES;
                ::hopper::return_data::read_return_exact::<__T>(__program)
            },
        ),
    };

    if caller_encoded {
        return Ok(caller_encoded_call(
            name,
            &call_ident,
            discriminator,
            &fields,
            &metas,
            &views,
            (&generics, &bound, &returned, &read),
            has_program_id,
        ));
    }

    let pinned = if has_program_id {
        quote! {
            /// Call the program at the address the manifest names.
            #[inline]
            pub fn invoke #generics (&self)
                -> ::core::result::Result<#returned, ::hopper::__runtime::ProgramError>
            {
                self.invoke_on #bound (&super::ID, &[])
            }

            /// Call the program at the address the manifest names, signing
            /// for program-derived accounts with `signers`.
            #[inline]
            pub fn invoke_signed #generics (
                &self,
                signers: &[::hopper::__runtime::Signer<'_, '_>],
            ) -> ::core::result::Result<#returned, ::hopper::__runtime::ProgramError>
            {
                self.invoke_on #bound (&super::ID, signers)
            }
        }
    } else {
        TokenStream::new()
    };
    let doc = format!(
        "The `{name}` instruction as a call. Fill in the accounts and arguments, then invoke."
    );
    // A call with no accounts borrows nothing.
    let lifetime = if accounts.is_empty() {
        TokenStream::new()
    } else {
        quote! { <'a> }
    };
    Ok(quote! {
        #[doc = #doc]
        #[derive(Clone, Copy)]
        pub struct #call_ident #lifetime {
            #( #fields )*
        }

        impl #lifetime #call_ident #lifetime {
            #pinned

            /// Call the program deployed at `program`. A value the
            /// instruction returns is accepted only when that same program
            /// set it, with exactly the expected length.
            pub fn invoke_on #generics (
                &self,
                __program: &::hopper::__runtime::Address,
                signers: &[::hopper::__runtime::Signer<'_, '_>],
            ) -> ::core::result::Result<#returned, ::hopper::__runtime::ProgramError>
            {
                let __accounts = [ #( #metas ),* ];
                let mut data = [0u8; #data_size];
                data[..#prefix_len].copy_from_slice(&[#(#discriminator),*]);
                let mut __offset: usize = #prefix_len;
                #( #serialize )*
                let _ = __offset;
                ::hopper::cpi::invoke_signed::<#account_count>(
                    &::hopper::__runtime::InstructionView {
                        program_id: __program,
                        accounts: &__accounts,
                        data: &data,
                    },
                    &[ #( #views ),* ],
                    signers,
                )?;
                #read
            }
        }
    })
}

/// The call of an instruction whose data the caller encodes: its accounts,
/// and `invoke_with_data` in the three forms `invoke` has. The data has to
/// start with the instruction's discriminator, which is the one thing about
/// it this call can check.
#[allow(clippy::too_many_arguments)]
fn caller_encoded_call(
    name: &str,
    call_ident: &Ident,
    discriminator: &[u8],
    fields: &[TokenStream],
    metas: &[TokenStream],
    views: &[TokenStream],
    (generics, bound, returned, read): (&TokenStream, &TokenStream, &TokenStream, &TokenStream),
    has_program_id: bool,
) -> TokenStream {
    let account_count = metas.len();
    let pinned = if has_program_id {
        quote! {
            /// Call the program at the address the interface names, with
            /// instruction data the caller encoded.
            #[inline]
            pub fn invoke_with_data #generics (&self, data: &[u8])
                -> ::core::result::Result<#returned, ::hopper::__runtime::ProgramError>
            {
                self.invoke_on_with_data #bound (&super::ID, data, &[])
            }

            /// Call the program at the address the interface names, with
            /// instruction data the caller encoded, signing for
            /// program-derived accounts with `signers`.
            #[inline]
            pub fn invoke_signed_with_data #generics (
                &self,
                data: &[u8],
                signers: &[::hopper::__runtime::Signer<'_, '_>],
            ) -> ::core::result::Result<#returned, ::hopper::__runtime::ProgramError>
            {
                self.invoke_on_with_data #bound (&super::ID, data, signers)
            }
        }
    } else {
        TokenStream::new()
    };
    let doc = format!(
        "The `{name}` instruction as a call. Its arguments do not all have a fixed size, so \
         the caller encodes the instruction data: the discriminator, then the arguments as \
         the program reads them. Fill in the accounts, then `invoke_with_data`."
    );
    let lifetime = if metas.is_empty() {
        TokenStream::new()
    } else {
        quote! { <'a> }
    };
    quote! {
        #[doc = #doc]
        #[derive(Clone, Copy)]
        pub struct #call_ident #lifetime {
            #( #fields )*
        }

        impl #lifetime #call_ident #lifetime {
            #pinned

            /// Call the program deployed at `program` with instruction data
            /// the caller encoded. Data that does not start with this
            /// instruction's discriminator is refused with
            /// `InvalidInstructionData` before the call. A value the
            /// instruction returns is accepted only when that same program
            /// set it, with exactly the expected length.
            pub fn invoke_on_with_data #generics (
                &self,
                __program: &::hopper::__runtime::Address,
                data: &[u8],
                signers: &[::hopper::__runtime::Signer<'_, '_>],
            ) -> ::core::result::Result<#returned, ::hopper::__runtime::ProgramError>
            {
                if !data.starts_with(&[#(#discriminator),*]) {
                    return ::core::result::Result::Err(
                        ::hopper::__runtime::ProgramError::InvalidInstructionData,
                    );
                }
                let __accounts = [ #( #metas ),* ];
                ::hopper::cpi::invoke_signed::<#account_count>(
                    &::hopper::__runtime::InstructionView {
                        program_id: __program,
                        accounts: &__accounts,
                        data,
                    },
                    &[ #( #views ),* ],
                    signers,
                )?;
                #read
            }
        }
    }
}

/// `quote_price` and `QuotePrice` both become `QuotePrice`.
fn snake_to_pascal(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut upper = true;
    for c in s.chars() {
        if c == '_' {
            upper = true;
        } else if upper {
            out.extend(c.to_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// Translate a manifest-declared type/size into a Rust arg type and
/// a matching little-endian serialization statement.
///
/// Size 1 -> `u8`, 2 -> `u16`, 4 -> `u32`, 8 -> `u64`, 16 -> `u128`,
/// 32 -> `[u8; 32]`, anything else -> `[u8; N]` with a runtime
/// copy. Semantic type hints like `Address`, `bool`, `WireU64`, and
/// `LeU64` produce richer generated Rust while preserving the raw-byte
/// fallback for older manifests.
fn arg_type_for_descriptor(
    size: usize,
    canonical_type: Option<&str>,
    field: &TokenStream,
) -> (TokenStream, TokenStream) {
    let canonical = canonical_type.unwrap_or("").trim();
    if matches!(canonical, "bool" | "WireBool" | "LeBool") && size == 1 {
        return (
            quote!(bool),
            quote! {
                data[__offset] = if #field { 1 } else { 0 };
                __offset += 1;
            },
        );
    }
    if (matches!(
        canonical,
        "Address" | "Pubkey" | "PublicKey" | "UntypedAddress"
    ) || canonical.starts_with("TypedAddress"))
        && size == 32
    {
        return (
            quote!(::hopper::__runtime::Address),
            quote! {
                data[__offset..__offset + 32]
                    .copy_from_slice(#field.as_array());
                __offset += 32;
            },
        );
    }
    if canonical.starts_with("[u8;") {
        return byte_array_arg_tokens(size, field);
    }
    match canonical {
        "u8" => arg_type_for_size(1, field),
        "i8" => (
            quote!(i8),
            quote! {
                data[__offset..__offset + 1]
                    .copy_from_slice(&#field.to_le_bytes());
                __offset += 1;
            },
        ),
        "u16" | "WireU16" | "LeU16" => arg_type_for_size(2, field),
        "i16" | "WireI16" | "LeI16" => int_arg_tokens(quote!(i16), 2, field),
        "u32" | "WireU32" | "LeU32" => arg_type_for_size(4, field),
        "i32" | "WireI32" | "LeI32" => int_arg_tokens(quote!(i32), 4, field),
        "u64" | "WireU64" | "LeU64" => arg_type_for_size(8, field),
        "i64" | "WireI64" | "LeI64" => int_arg_tokens(quote!(i64), 8, field),
        "u128" | "WireU128" | "LeU128" => arg_type_for_size(16, field),
        "i128" | "WireI128" | "LeI128" => int_arg_tokens(quote!(i128), 16, field),
        _ => arg_type_for_size(size, field),
    }
}

fn int_arg_tokens(ty: TokenStream, size: usize, field: &TokenStream) -> (TokenStream, TokenStream) {
    (
        ty,
        quote! {
            data[__offset..__offset + #size]
                .copy_from_slice(&#field.to_le_bytes());
            __offset += #size;
        },
    )
}

fn byte_array_arg_tokens(size: usize, field: &TokenStream) -> (TokenStream, TokenStream) {
    (
        quote!([u8; #size]),
        quote! {
            data[__offset..__offset + #size]
                .copy_from_slice(&#field);
            __offset += #size;
        },
    )
}

fn arg_type_for_size(size: usize, field: &TokenStream) -> (TokenStream, TokenStream) {
    match size {
        1 => (
            quote!(u8),
            quote! {
                data[__offset] = #field;
                __offset += 1;
            },
        ),
        2 => (
            quote!(u16),
            quote! {
                data[__offset..__offset + 2]
                    .copy_from_slice(&#field.to_le_bytes());
                __offset += 2;
            },
        ),
        4 => (
            quote!(u32),
            quote! {
                data[__offset..__offset + 4]
                    .copy_from_slice(&#field.to_le_bytes());
                __offset += 4;
            },
        ),
        8 => (
            quote!(u64),
            quote! {
                data[__offset..__offset + 8]
                    .copy_from_slice(&#field.to_le_bytes());
                __offset += 8;
            },
        ),
        16 => (
            quote!(u128),
            quote! {
                data[__offset..__offset + 16]
                    .copy_from_slice(&#field.to_le_bytes());
                __offset += 16;
            },
        ),
        n => byte_array_arg_tokens(n, field),
    }
}

/// Convert a camelCase or PascalCase identifier into snake_case.
/// We need this because manifest instruction names follow the
/// in-code Rust fn name (snake_case already) in practice, but
/// Hopper also accepts CamelCase in older manifests.
fn camel_to_snake(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    for (i, c) in s.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

/// Convert an instruction name into a stable SCREAMING_SNAKE const prefix.
fn upper_snake(s: &str) -> String {
    camel_to_snake(s).to_ascii_uppercase()
}

fn json_str<'a>(value: &'a serde_json::Value, key: &str) -> &'a str {
    value.get(key).and_then(|v| v.as_str()).unwrap_or("")
}

trait EmptyStrExt {
    fn or_else_empty(self, fallback: Self) -> Self;
}

impl EmptyStrExt for &str {
    fn or_else_empty(self, fallback: Self) -> Self {
        if self.is_empty() {
            fallback
        } else {
            self
        }
    }
}

fn json_string_array(value: &serde_json::Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn account_lifecycle(account: &serde_json::Value) -> String {
    normalize_lifecycle_str(json_str(account, "lifecycle"))
}

fn normalize_lifecycle_str(lifecycle: &str) -> String {
    let lifecycle = lifecycle.trim();
    if lifecycle_token_eq(lifecycle, "initifneeded")
        || lifecycle_token_eq(lifecycle, "createifneeded")
    {
        "init_if_needed".to_string()
    } else if lifecycle_token_eq(lifecycle, "init") || lifecycle_token_eq(lifecycle, "create") {
        "init".to_string()
    } else if lifecycle_token_eq(lifecycle, "realloc")
        || lifecycle_token_eq(lifecycle, "reallocate")
    {
        "realloc".to_string()
    } else if lifecycle_token_eq(lifecycle, "close") {
        "close".to_string()
    } else {
        lifecycle.to_ascii_lowercase()
    }
}

fn lifecycle_token_eq(input: &str, canonical: &str) -> bool {
    let canonical = canonical.as_bytes();
    let mut canonical_idx = 0;
    for byte in input.bytes() {
        if matches!(byte, b'_' | b'-') {
            continue;
        }
        if canonical_idx >= canonical.len() || byte.to_ascii_lowercase() != canonical[canonical_idx]
        {
            return false;
        }
        canonical_idx += 1;
    }
    canonical_idx == canonical.len()
}

fn account_resolver(account: &serde_json::Value) -> String {
    if let Some(resolver) = account.get("resolver").and_then(|v| v.as_str()) {
        return resolver.to_ascii_lowercase();
    }
    if !json_str(account, "expected_address").is_empty() || !json_str(account, "address").is_empty()
    {
        "constant".to_string()
    } else if account
        .get("seeds")
        .and_then(|v| v.as_array())
        .map(|seeds| !seeds.is_empty())
        .unwrap_or(false)
    {
        "pda".to_string()
    } else if account
        .get("optional")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        "optional".to_string()
    } else {
        "provided".to_string()
    }
}

fn instruction_effect_specs(
    ix: &serde_json::Value,
    accounts: &[serde_json::Value],
) -> Vec<TokenStream> {
    if let Some(effects) = ix.get("effects").and_then(|v| v.as_array()) {
        return effects
            .iter()
            .map(|effect| {
                let kind = effect
                    .get("kind")
                    .or_else(|| effect.get("effect"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("custom");
                let target = effect
                    .get("target")
                    .or_else(|| effect.get("account"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let layout_ref = json_str(effect, "layout_ref");
                let reason = json_str(effect, "reason");
                quote! {
                    EffectSpec {
                        kind: #kind,
                        target: #target,
                        layout_ref: #layout_ref,
                        reason: #reason,
                    }
                }
            })
            .collect();
    }

    let mut out = Vec::new();
    for account in accounts {
        let target = json_str(account, "name");
        let layout_ref = json_str(account, "layout_ref");
        let lifecycle = account_lifecycle(account);
        let writable = account
            .get("writable")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let signer = account
            .get("signer")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let kind = match lifecycle.as_str() {
            "init" | "init_if_needed" | "create" | "creates_account" => "creates_account",
            "realloc" | "reallocate" => "reallocates_account",
            "close" => "closes_account",
            _ if writable => "writes",
            _ if signer => "requires_signer",
            _ => "reads",
        };
        let reason = if lifecycle.is_empty() {
            json_str(account, "policy_ref")
        } else {
            lifecycle.as_str()
        };
        out.push(quote! {
            EffectSpec {
                kind: #kind,
                target: #target,
                layout_ref: #layout_ref,
                reason: #reason,
            }
        });
    }
    if ix
        .get("receipt_expected")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        out.push(quote! {
            EffectSpec {
                kind: "emits_receipt",
                target: "receipt",
                layout_ref: "",
                reason: "receipt_expected",
            }
        });
    }
    out
}
