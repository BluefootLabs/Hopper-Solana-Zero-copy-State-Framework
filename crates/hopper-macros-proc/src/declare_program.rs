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
//! An argument the handler takes as a string, a vector or a trailing
//! `&[u8]` is a `&str`, a `&[u8]` or a slice of byte arrays in the call, and
//! an `Option<T>` is an `Option<T>`:
//!
//! ```ignore
//! journal::cpi::Title { book, name: "north" }.invoke()?;
//! journal::cpi::Append { book, page: 3, body }.invoke_in(&mut scratch)?;
//! ```
//!
//! The first has a longest length the manifest gives, and `invoke` keeps a
//! buffer of that size. The second ends in a byte slice with no bound, so
//! the caller hands it the buffer.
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
//! An incoming handler can also borrow its arguments from the same IDL.
//! Select each instruction whose arguments the port consumes. For example,
//! `decode { inspect }` generates `inputs::Inspect::parse` for use with
//! `#[instruction(parse_tail = amm::inputs::Inspect::parse)]`. `decode { * }`
//! selects every instruction and exposes raw bytes for arguments it cannot
//! decode. Use `decode_checked { * }` when every instruction must have a
//! checked decoder. An unsupported field then produces a compile error
//! naming its instruction, field and IDL type.
//!
//! An argument that varies in length is borrowed too. A struct that holds a
//! string, or an enum whose variants carry values, gets a view in `views`
//! with the same fields and variants, and a vector of them is a `BorshSeq`
//! that is checked once and read in order:
//!
//! ```ignore
//! hopper::declare_program!(amm, "idl/amm.json", decode { route });
//!
//! #[instruction(parse_tail = amm::inputs::Route::parse)]
//! pub fn route(_ctx: Ctx<Read>, args: amm::inputs::Route<'_>) -> Result<u64, ProgramError> {
//!     Ok(args.hops.iter().map(|hop| u64::from(hop.fee_bps)).sum())
//! }
//! ```
//!
//! A float is an `f32` or an `f64`, and a NaN is refused as Borsh refuses
//! it. `tests/declare_program_views.rs` holds the decoders to the Borsh
//! crate one changed byte at a time.
//!
//! Every instruction gets a typed call, and the call writes what Borsh
//! writes. A `string` is a `&str`, `bytes` and a `vec` are slices, an
//! `option` is an `Option`:
//!
//! ```ignore
//! amm::cpi::SetLabel { pool, admin, label: "north" }.invoke_in(&mut scratch)?;
//! ```
//!
//! Borsh sets no bound on a string or a vector, so a call with one takes
//! the caller's buffer. An argument of a type the macro does not write, an
//! enum whose variants carry values for one, is a `hopper::cpi::Encoded`:
//! the caller encodes that argument and the call writes the rest. See
//! [`anchor`] for what is read and how arguments are named.
//!
//! The accounts an Anchor IDL declares are generated too, each as a type
//! laid over the account's data:
//!
//! ```ignore
//! #[derive(Accounts)]
//! pub struct Quote<'info> {
//!     pub pool: ExternalAccount<'info, amm::accounts::Pool>,
//! }
//!
//! let pool = ctx.accounts.pool.view()?;
//! let reserves = (pool.reserve_a.get(), pool.reserve_b.get());
//! let label = pool.label()?;
//! ```
//!
//! Binding one checks the owner, the discriminator and the length. A field
//! before the first string or vector is a field of a struct over the bytes.
//! A field after it is a method that walks to it. Nothing is decoded and
//! nothing is copied. The structs of fixed size among the IDL's types are
//! in `types`. See [`accounts`] for the type each field is read as.

use std::path::PathBuf;

use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use sha2::{Digest, Sha256};
use syn::{parse2, Ident, LitStr, Token};
mod accounts;
mod anchor;
pub(crate) use anchor::instruction_discriminator;
mod facts;

/// Input of the `declare_program!` macro: `<ident>, "path/to/manifest.json"`,
/// followed by optional `id = "<address>"`, `facts { .. }` and `decode { .. }`
/// selections in any order.
struct Input {
    module_name: Ident,
    manifest_path: LitStr,
    /// The address the importing crate says the program is deployed at.
    id: Option<LitStr>,
    facts: Vec<facts::Binding>,
    decode: accounts::inputs::Selection,
}

impl syn::parse::Parse for Input {
    fn parse(input: syn::parse::ParseStream<'_>) -> syn::Result<Self> {
        let module_name: Ident = input.parse()?;
        let _: Token![,] = input.parse()?;
        let manifest_path: LitStr = input.parse()?;
        let mut id: Option<LitStr> = None;
        let mut facts = Vec::new();
        let mut decode = accounts::inputs::Selection::Named(Vec::new());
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
            } else if keyword == "decode" || keyword == "decode_checked" {
                if !decode.is_empty() {
                    return Err(syn::Error::new(keyword.span(), "`decode` is given twice"));
                }
                let content;
                syn::braced!(content in input);
                decode = if content.peek(Token![*]) {
                    content.parse::<Token![*]>()?;
                    if !content.is_empty() {
                        return Err(content.error("`*` selects every instruction and stands alone"));
                    }
                    if keyword == "decode_checked" {
                        accounts::inputs::Selection::AllChecked(keyword.span())
                    } else {
                        accounts::inputs::Selection::All(keyword.span())
                    }
                } else {
                    accounts::inputs::Selection::Named(
                        content
                            .parse_terminated(Ident::parse, Token![,])?
                            .into_iter()
                            .collect(),
                    )
                };
                if decode.is_empty() {
                    return Err(syn::Error::new(
                        keyword.span(),
                        "select at least one instruction to decode",
                    ));
                }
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
                    "expected `id = \"<address>\"`, `decode { instruction, ... }`, `decode { * }`, `decode_checked { * }` or `facts { NAME: [Body, ...] }`",
                ));
            }
        }
        Ok(Self {
            module_name,
            manifest_path,
            id,
            facts,
            decode,
        })
    }
}

pub fn expand(input: TokenStream) -> syn::Result<TokenStream> {
    let Input {
        module_name,
        manifest_path,
        id,
        facts,
        decode,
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
    let mut anchor_idl = None;
    let manifest_json = if anchor::is_anchor_idl(&manifest_json) {
        if !facts.is_empty() {
            return Err(syn::Error::new_spanned(
                &manifest_path,
                "declare_program!: `facts { .. }` selects account facts a Hopper manifest \
                 declares, and this file is an Anchor IDL, which declares none",
            ));
        }
        let rewritten = anchor::to_manifest(&manifest_json, &manifest_path)?;
        anchor_idl = Some(manifest_json);
        rewritten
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
    let decode_address = |text: &str| -> Option<Vec<u8>> {
        bs58::decode(text)
            .into_vec()
            .ok()
            .filter(|bytes| bytes.len() == 32)
    };
    let program_id_bytes: Option<Vec<u8>> = match &id {
        Some(literal) => Some(decode_address(&literal.value()).ok_or_else(|| {
            syn::Error::new_spanned(
                literal,
                "declare_program!: `id` must be a base58 address of 32 bytes",
            )
        })?),
        None => decode_address(program_id_str),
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

    // The accounts an Anchor IDL declares, and the structs of fixed size
    // among its types, each laid over bytes. A Hopper manifest's accounts
    // are read through `facts { .. }`.
    let account_items = match &anchor_idl {
        Some(idl) => accounts::generate(idl, &manifest_path, program_id_bytes.is_some())?,
        None => TokenStream::new(),
    };
    let inputs = if decode.is_empty() {
        TokenStream::new()
    } else {
        let idl = anchor_idl.as_ref().ok_or_else(|| {
            syn::Error::new_spanned(&manifest_path, "`decode` requires the original Anchor IDL")
        })?;
        accounts::inputs::generate(idl, &decode)?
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

            #account_items
            #inputs

            /// One call per instruction: accounts, arguments, the CPI, and
            /// the value the instruction returns.
            ///
            /// `invoke` and `invoke_signed` exist when the manifest names
            /// the program's address; `invoke_on` takes the address. An
            /// account this program holds for the instruction (`State`,
            /// `StateMut`) is passed from inside `lend` or `lend_mut`.
            ///
            /// An instruction with a string, a vector or a trailing byte
            /// slice among its arguments takes them as `&str`, `&[u8]` or
            /// a slice of byte arrays. Its data has no one length, so the
            /// call writes it into a buffer: `invoke_in` takes one from
            /// the caller, and `invoke` keeps one on its own stack when
            /// the manifest bounds the data at 1,024 bytes or fewer.
            /// `encode` writes the data and makes no call.
            ///
            /// An instruction read from an Anchor IDL takes the same
            /// types, and the call writes them as Borsh does: a four-byte
            /// count before a string or a vector, one byte before an
            /// optional value and the value only when there is one. A
            /// string or a vector there has no bound, so such a call has
            /// the `_in` forms. An argument of a type the call does not
            /// write is a `hopper::cpi::Encoded`: the bytes Borsh writes
            /// for that one argument, encoded by the caller.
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

    let name_ident = spelled(&camel_to_snake(name));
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

    let discriminator_ident = format_ident!("{}_DISCRIMINATOR", upper_snake(name));

    let mut args_fields: Vec<TokenStream> = Vec::new();
    let mut args_serialize: Vec<TokenStream> = Vec::new();
    let mut arg_rows: Vec<ArgRow> = Vec::new();
    // Whether `cpi` gets a call for this instruction.
    let mut callable = true;
    for (position, a) in args.iter().enumerate() {
        let aname = a
            .get("name")
            .and_then(|v| v.as_str())
            .ok_or_else(|| syn::Error::new_spanned(manifest_span, "arg missing `name`"))?;
        let size = a.get("size").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        // What the type resolves to, when the manifest says: a row spelled
        // `Nonce` that resolves to `u16`. Then the handler's spelling. The
        // key holds a scalar, an optional one or a vector of them. Anything
        // else is a file this macro does not understand, and reading it as
        // bytes would hide that.
        if let Some(resolved) = a.get("resolved") {
            let known = resolved
                .as_str()
                .and_then(hopper_schema::ArgKind::from_resolved);
            if known.is_none() {
                return Err(syn::Error::new_spanned(
                    manifest_span,
                    format!(
                        "instruction `{name}`: argument `{aname}` resolves to `{}`, which is \
                         no type a manifest resolves to",
                        resolved
                            .as_str()
                            .map_or_else(|| resolved.to_string(), str::to_string)
                    ),
                ));
            }
        }
        let canonical_type = a
            .get("resolved")
            .or_else(|| a.get("canonical_type"))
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
        let shape = arg_shape(
            a,
            size,
            canonical_type,
            position + 1 == args.len(),
            manifest_span,
            name,
            aname,
        )?;
        if shape == ArgShape::Unknown {
            callable = false;
        }
        let field = spelled(aname);
        let (ty, serialize_stmt) =
            arg_type_for_descriptor(size, canonical_type, &quote! { __args.#field });
        args_fields.push(quote! { pub #field: #ty, });
        args_serialize.push(serialize_stmt);
        arg_rows.push(ArgRow {
            name: aname.to_string(),
            size,
            canonical: canonical_type.map(str::to_string),
            idl_type: a
                .get("idlType")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            shape,
        });
    }
    // An argument with a length the caller chooses: a string, a vector, a
    // trailing byte slice, or a Borsh option, which is a byte longer when
    // the value is there. The call writes it into a buffer and sends what
    // it wrote. The fixed-size builder below cannot, so an instruction with
    // one has no builder.
    let sized_by_caller = callable && arg_rows.iter().any(|row| row.shape != ArgShape::Fixed);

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
        let field = spelled(aname);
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
    let call = if callable {
        build_call(
            ix,
            manifest_span,
            name,
            &discriminator,
            &account_rows,
            &arg_rows,
            has_program_id,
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

    // How long the data gets.
    let data_len_item = {
        let data_len_ident = format_ident!("{}_DATA_LEN", upper_snake(name));
        let doc = if arg_rows.iter().any(|row| row.shape == ArgShape::Rest) {
            "The longest this instruction's data can be before its trailing byte slice, \
             which adds the bytes it carries."
        } else if arg_rows.iter().any(|row| row.shape.is_unbounded_borsh()) {
            "The length of this instruction's data before what its strings, vectors and \
             encoded arguments carry: the discriminator, the arguments of fixed size, and \
             each count and option tag. A buffer this long plus the bytes you send holds \
             the data."
        } else if sized_by_caller {
            "The longest this instruction's data can be: the discriminator and every \
             argument at its bound."
        } else {
            "The length of this instruction's data: the discriminator and the arguments."
        };
        quote! {
            #[doc = #doc]
            pub const #data_len_ident: usize = #data_size;
        }
    };

    // The fixed-size builder and the two structs it takes. An instruction
    // whose data has no one size has none of the three.
    let builder = if sized_by_caller {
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

            #data_len_item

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
    // What the type resolves to, where the manifest says so: the value
    // behind a type alias, which the spelling does not name.
    let spelled = returned
        .get("resolved")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|resolved| !resolved.is_empty())
        .unwrap_or(spelled);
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

/// How one argument's bytes are laid out in the instruction data.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ArgShape {
    /// One size, the row's `size`.
    Fixed,
    /// A two-byte count, then that many bytes of UTF-8, `max` at most.
    Text { max: usize },
    /// A two-byte count, then that many elements of `width` bytes, `max`
    /// elements at most.
    List { max: usize, width: usize },
    /// Every byte that is left. Always the last argument.
    Rest,
    /// An argument of a program written with Anchor, laid out as Borsh
    /// writes it and not of one fixed size. With `optional`, one byte comes
    /// first, and the value follows only when that byte is 1.
    Borsh { form: BorshForm, optional: bool },
    /// A shape this macro does not write. The instruction gets no call.
    Unknown,
}

/// What Borsh writes for an argument that is not of one fixed size.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BorshForm {
    /// A value of fixed size, which is only here behind an option tag.
    Value,
    /// A four-byte count, then that many bytes of UTF-8.
    Text,
    /// A four-byte count, then that many bytes.
    Bytes,
    /// A four-byte count, then that many elements of `width` bytes.
    List { width: usize },
    /// Bytes the caller encoded, written as they are.
    Encoded,
}

impl ArgShape {
    /// Whether this is a Borsh argument with no longest length.
    fn is_unbounded_borsh(self) -> bool {
        matches!(self, ArgShape::Borsh { form, .. } if form != BorshForm::Value)
    }

    /// Whether the call's field for it borrows.
    fn borrows(self) -> bool {
        match self {
            ArgShape::Fixed | ArgShape::Unknown => false,
            ArgShape::Text { .. } | ArgShape::List { .. } | ArgShape::Rest => true,
            ArgShape::Borsh { form, .. } => form != BorshForm::Value,
        }
    }
}

/// One argument of an instruction, as its call and its builder read it.
struct ArgRow {
    name: String,
    /// The most bytes the argument takes. Zero for [`ArgShape::Rest`]. For
    /// a Borsh argument, the bytes it takes before what a string, a vector
    /// or an encoded value carries.
    size: usize,
    canonical: Option<String>,
    /// The type as an Anchor IDL spells it, for the field's documentation.
    idl_type: Option<String>,
    shape: ArgShape,
}

/// The longest string an instruction argument carries: what its two-byte
/// count and the manifest's two-byte size leave room for.
const MAX_TEXT_BYTES: usize = u16::MAX as usize - 2;

/// Read an argument row's encoding. A row that contradicts itself is an
/// error, because the call sizes its buffer from these numbers.
fn arg_shape(
    arg: &serde_json::Value,
    size: usize,
    canonical: Option<&str>,
    last: bool,
    manifest_span: &LitStr,
    instruction: &str,
    name: &str,
) -> syn::Result<ArgShape> {
    let encoding = arg
        .get("encoding")
        .and_then(|v| v.as_str())
        .unwrap_or("fixed");
    let number = |key: &str| arg.get(key).and_then(|v| v.as_u64()).map(|n| n as usize);
    let refuse = |what: String| {
        syn::Error::new_spanned(
            manifest_span,
            format!("instruction `{instruction}`: argument `{name}` {what}"),
        )
    };
    if encoding.eq_ignore_ascii_case("fixed") {
        if size != 0 {
            return Ok(ArgShape::Fixed);
        }
        // A manifest written before the encoding had a name gives a
        // trailing `&[u8]` as a fixed argument of no bytes.
        return Ok(if last && canonical.is_some_and(is_byte_slice) {
            ArgShape::Rest
        } else {
            ArgShape::Unknown
        });
    }
    if encoding.eq_ignore_ascii_case("boundedString") {
        let max = number("maxLen").ok_or_else(|| refuse("is a string with no `maxLen`".into()))?;
        if max > MAX_TEXT_BYTES || size != 2 + max {
            return Err(refuse(format!(
                "is a string of at most {max} bytes and the manifest gives its size as {size}"
            )));
        }
        return Ok(ArgShape::Text { max });
    }
    if encoding.eq_ignore_ascii_case("boundedVec") {
        let max = number("maxLen").ok_or_else(|| refuse("is a vector with no `maxLen`".into()))?;
        let width = number("elementSize")
            .filter(|width| *width != 0)
            .ok_or_else(|| refuse("is a vector with no `elementSize`".into()))?;
        let longest = max
            .checked_mul(width)
            .and_then(|bytes| bytes.checked_add(2));
        if max > u16::MAX as usize || longest != Some(size) {
            return Err(refuse(format!(
                "is a vector of at most {max} elements of {width} bytes and the manifest \
                 gives its size as {size}"
            )));
        }
        return Ok(ArgShape::List { max, width });
    }
    if encoding.eq_ignore_ascii_case("rest") {
        if !last {
            return Err(refuse(
                "takes the rest of the instruction data and is not the last argument".into(),
            ));
        }
        return Ok(ArgShape::Rest);
    }
    if encoding.eq_ignore_ascii_case("borsh") {
        let optional = arg
            .get("optional")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let tag = usize::from(optional);
        let spelled = arg.get("borsh").and_then(|v| v.as_str()).unwrap_or("");
        let (form, expected) = match spelled {
            // A fixed-size value is a Borsh argument only behind an option
            // tag. Its type has to be one this macro knows the width of,
            // because the field is that type.
            "value" => {
                let width = canonical
                    .map(str::trim)
                    .and_then(option_inner)
                    .and_then(known_width);
                match width {
                    Some(width) if optional => (BorshForm::Value, 1 + width),
                    _ => {
                        return Err(refuse(
                            "is a Borsh value that is not an `Option` of a type with a known \
                             width"
                                .into(),
                        ))
                    }
                }
            }
            "string" => (BorshForm::Text, 4 + tag),
            "bytes" => (BorshForm::Bytes, 4 + tag),
            "vec" => {
                let width = number("elementSize")
                    .filter(|width| *width != 0)
                    .ok_or_else(|| refuse("is a vector with no `elementSize`".into()))?;
                let form = if width == 1 {
                    BorshForm::Bytes
                } else {
                    BorshForm::List { width }
                };
                (form, 4 + tag)
            }
            "encoded" if !optional => (BorshForm::Encoded, 0),
            _ => return Ok(ArgShape::Unknown),
        };
        if size != expected {
            return Err(refuse(format!(
                "is a Borsh {spelled} that takes {expected} bytes before what it carries, \
                 and the manifest gives its size as {size}"
            )));
        }
        return Ok(ArgShape::Borsh { form, optional });
    }
    Ok(ArgShape::Unknown)
}

/// Whether a canonical type is `&[u8]`, with or without a lifetime.
fn is_byte_slice(canonical: &str) -> bool {
    let compact: String = canonical.chars().filter(|c| !c.is_whitespace()).collect();
    let Some(pointee) = compact.strip_prefix('&') else {
        return false;
    };
    let pointee = match pointee.strip_prefix('\'') {
        Some(named) => named.trim_start_matches(|c: char| c.is_alphanumeric() || c == '_'),
        None => pointee,
    };
    pointee == "[u8]"
}

/// The byte width of an argument type this macro encodes by name.
fn known_width(canonical: &str) -> Option<usize> {
    if let Some(inner) = option_inner(canonical) {
        return known_width(inner).map(|width| 1 + width);
    }
    if let Some(length) = byte_array_len(canonical) {
        return Some(length);
    }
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
    args: &[ArgRow],
    has_program_id: bool,
) -> syn::Result<TokenStream> {
    let call_ident = format_ident!("{}", snake_to_pascal(name));
    let prefix_len = discriminator.len();
    let account_count = accounts.len();
    let data_size = prefix_len + args.iter().map(|row| row.size).sum::<usize>();
    let sized_by_caller = args.iter().any(|row| row.shape != ArgShape::Fixed);

    let mut fields: Vec<TokenStream> = Vec::new();
    let mut metas: Vec<TokenStream> = Vec::new();
    let mut views: Vec<TokenStream> = Vec::new();
    for (account, writable, signer, optional) in accounts {
        let field = spelled(account);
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
    // What writes each argument into a fixed buffer, and what writes it
    // through an encoder. A call uses one or the other.
    let mut serialize: Vec<TokenStream> = Vec::new();
    let mut encode: Vec<TokenStream> = Vec::new();
    // One type parameter for each vector of elements wider than a byte:
    // the caller's own element type.
    let mut elements: Vec<Ident> = Vec::new();
    for row in args {
        let arg = &row.name;
        // An argument that shares its name with an account is spelled
        // `<name>_arg`, so both fit in one struct.
        let field = if accounts.iter().any(|(account, ..)| account == arg) {
            format_ident!("{}_arg", arg)
        } else {
            spelled(arg)
        };
        let (ty, statement) =
            arg_type_for_descriptor(row.size, row.canonical.as_deref(), &quote! { self.#field });
        let (ty, doc, write) = match row.shape {
            ArgShape::Fixed | ArgShape::Unknown => (
                ty,
                format!("Argument `{arg}`."),
                quote! {
                    ::hopper::__macro_support::EncodeInstructionArg::encode(
                        &self.#field,
                        &mut __encoder,
                    )?;
                },
            ),
            ArgShape::Text { max } => (
                quote!(&'a str),
                format!("Argument `{arg}`: text of at most {max} bytes."),
                quote! {
                    ::hopper::__macro_support::encode_str(self.#field, #max, &mut __encoder)?;
                },
            ),
            ArgShape::List { max, width: 1 } => (
                quote!(&'a [u8]),
                format!("Argument `{arg}`: at most {max} bytes."),
                quote! {
                    ::hopper::__macro_support::encode_bytes(self.#field, #max, &mut __encoder)?;
                },
            ),
            ArgShape::List { max, width } => {
                // The leading underscores keep it apart from every call,
                // whose names are Pascal case: an instruction `line_item`
                // with a vector `line` would otherwise be the call
                // `LineItem` with a parameter `LineItem`.
                let mut element = format_ident!("__{}Item", snake_to_pascal(arg));
                if elements.contains(&element) {
                    element = format_ident!("{}{}", element, elements.len());
                }
                let written = (
                    quote!(&'a [#element]),
                    format!(
                        "Argument `{arg}`: at most {max} elements of {width} bytes each. The \
                         element type is yours: any `Pod` type of that size, which is checked \
                         when the call is compiled."
                    ),
                    quote! {
                        let () = ::hopper::__macro_support::ElementSize::<#element, #width>::MATCHES;
                        ::hopper::__macro_support::encode_elements(
                            self.#field,
                            #max,
                            &mut __encoder,
                        )?;
                    },
                );
                elements.push(element);
                written
            }
            ArgShape::Rest => (
                quote!(&'a [u8]),
                format!(
                    "Argument `{arg}`: every byte after the arguments before it, with no count."
                ),
                quote! { __encoder.write(self.#field)?; },
            ),
            ArgShape::Borsh { form, optional } => {
                let named = match row.idl_type.as_deref() {
                    Some(idl) if !idl.is_empty() => format!("Argument `{arg}` (`{idl}`)"),
                    _ => format!("Argument `{arg}`"),
                };
                // The value's type, how it is described, and what writes
                // `__value`, which is the field or what its `Some` holds.
                let (value_ty, what, write_value) = match form {
                    // `ty` is the `Option<T>` the row's type spells. The
                    // helper writes the tag and, when there is one, the
                    // value: never the zeros a Hopper option keeps.
                    BorshForm::Value => (ty, String::new(), TokenStream::new()),
                    BorshForm::Text => (
                        quote!(&'a str),
                        "text, written after a four-byte count".to_string(),
                        quote! {
                            ::hopper::__macro_support::encode_borsh_str(__value, &mut __encoder)?;
                        },
                    ),
                    BorshForm::Bytes => (
                        quote!(&'a [u8]),
                        "bytes, written after a four-byte count".to_string(),
                        quote! {
                            ::hopper::__macro_support::encode_borsh_bytes(__value, &mut __encoder)?;
                        },
                    ),
                    BorshForm::List { width } => {
                        let mut element = format_ident!("__{}Item", snake_to_pascal(arg));
                        if elements.contains(&element) {
                            element = format_ident!("{}{}", element, elements.len());
                        }
                        let written = (
                            quote!(&'a [#element]),
                            format!(
                                "elements of {width} bytes each, written after a four-byte \
                                 count. The element type is yours: any `Pod` type of that \
                                 size, which is checked when the call is compiled. Its bytes \
                                 are sent as they are, so its fields are in the order the \
                                 called program declares them"
                            ),
                            quote! {
                                let () = ::hopper::__macro_support::ElementSize::<#element, #width>::MATCHES;
                                ::hopper::__macro_support::encode_borsh_elements(
                                    __value,
                                    &mut __encoder,
                                )?;
                            },
                        );
                        elements.push(element);
                        written
                    }
                    BorshForm::Encoded => (
                        quote!(::hopper::cpi::Encoded<'a>),
                        "a type this call does not write. Pass the bytes Borsh writes for \
                         it, which the call sends as they are"
                            .to_string(),
                        quote! { __encoder.write(__value.0)?; },
                    ),
                };
                match (form, optional) {
                    (BorshForm::Value, _) => (
                        value_ty,
                        format!(
                            "{named}: one byte that says whether it is there, then the value \
                             when it is."
                        ),
                        quote! {
                            ::hopper::__macro_support::encode_borsh_option(
                                &self.#field,
                                &mut __encoder,
                            )?;
                        },
                    ),
                    (_, false) => (
                        value_ty,
                        format!("{named}: {what}."),
                        quote! {
                            {
                                let __value = self.#field;
                                #write_value
                            }
                        },
                    ),
                    (_, true) => (
                        quote!(::core::option::Option<#value_ty>),
                        format!(
                            "{named}: one byte that says whether it is there, then, when it \
                             is, {what}."
                        ),
                        quote! {
                            match self.#field {
                                ::core::option::Option::Some(__value) => {
                                    __encoder.write(&[1])?;
                                    #write_value
                                }
                                ::core::option::Option::None => __encoder.write(&[0])?,
                            }
                        },
                    ),
                }
            }
        };
        fields.push(quote! {
            #[doc = #doc]
            pub #field: #ty,
        });
        serialize.push(statement);
        encode.push(write);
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

    if sized_by_caller {
        return Ok(sized_call(
            name,
            &call_ident,
            discriminator,
            &fields,
            &metas,
            &views,
            &encode,
            &elements,
            (&generics, &bound, &returned, &read),
            has_program_id,
            SizedData {
                longest: data_size,
                open: if args.iter().any(|row| row.shape == ArgShape::Rest) {
                    Open::Rest
                } else if args.iter().any(|row| row.shape.is_unbounded_borsh()) {
                    Open::Counted
                } else {
                    Open::No
                },
                borrows: !accounts.is_empty() || args.iter().any(|row| row.shape.borrows()),
            },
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

/// The longest instruction data a call builds on its own stack. A call
/// whose data can be longer takes the buffer from the caller.
const STACK_DATA_MAX: usize = 1024;

/// How long the data of a call with a string, a vector or a trailing byte
/// slice can get.
struct SizedData {
    /// The discriminator and every argument at its longest. A trailing byte
    /// slice adds nothing to it, and a Borsh string or vector adds its
    /// count alone.
    longest: usize,
    /// Whether the data has a longest length, and what takes it away.
    open: Open,
    /// Whether the call holds a reference: an account, or an argument that
    /// is a slice. A call that holds none has no lifetime.
    borrows: bool,
}

/// What leaves a call's data without a longest length.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Open {
    /// Nothing: every argument has a bound.
    No,
    /// The last argument takes the rest of the data.
    Rest,
    /// A Borsh string or vector, which has a count and no bound, or an
    /// argument the caller encodes.
    Counted,
}

/// The call of an instruction with a string, a vector or a trailing byte
/// slice among its arguments. `encode` writes the data into a buffer, and
/// the `_in` calls send what it wrote. When the data has a longest length
/// that fits [`STACK_DATA_MAX`], `invoke` and its two siblings keep the
/// buffer themselves.
#[allow(clippy::too_many_arguments)]
fn sized_call(
    name: &str,
    call_ident: &Ident,
    discriminator: &[u8],
    fields: &[TokenStream],
    metas: &[TokenStream],
    views: &[TokenStream],
    encode: &[TokenStream],
    elements: &[Ident],
    (generics, bound, returned, read): (&TokenStream, &TokenStream, &TokenStream, &TokenStream),
    has_program_id: bool,
    data: SizedData,
) -> TokenStream {
    let account_count = metas.len();
    let longest = data.longest;
    let on_stack = data.open == Open::No && longest <= STACK_DATA_MAX;
    // `'a` first, when the call holds a reference, then one parameter for
    // each vector's element type.
    let lifetime = data.borrows.then(|| quote!('a));
    let declared: Vec<TokenStream> = lifetime
        .iter()
        .cloned()
        .chain(
            elements
                .iter()
                .map(|element| quote!(#element: ::hopper::__runtime::Pod)),
        )
        .collect();
    let named: Vec<TokenStream> = lifetime
        .iter()
        .cloned()
        .chain(elements.iter().map(|element| quote!(#element)))
        .collect();
    let (declared, named) = if declared.is_empty() {
        (TokenStream::new(), TokenStream::new())
    } else {
        (quote!(< #( #declared ),* >), quote!(< #( #named ),* >))
    };

    let pinned_in = if has_program_id {
        quote! {
            /// Call the program at the address the manifest names, building
            /// the instruction data in `scratch`.
            #[inline]
            pub fn invoke_in #generics (&self, scratch: &mut [u8])
                -> ::core::result::Result<#returned, ::hopper::__runtime::ProgramError>
            {
                self.invoke_on_in #bound (&super::ID, scratch, &[])
            }

            /// Call the program at the address the manifest names, building
            /// the instruction data in `scratch` and signing for
            /// program-derived accounts with `signers`.
            #[inline]
            pub fn invoke_signed_in #generics (
                &self,
                scratch: &mut [u8],
                signers: &[::hopper::__runtime::Signer<'_, '_>],
            ) -> ::core::result::Result<#returned, ::hopper::__runtime::ProgramError>
            {
                self.invoke_on_in #bound (&super::ID, scratch, signers)
            }
        }
    } else {
        TokenStream::new()
    };

    let stack = if on_stack {
        let pinned = if has_program_id {
            quote! {
                /// Call the program at the address the manifest names.
                #[inline]
                pub fn invoke #generics (&self)
                    -> ::core::result::Result<#returned, ::hopper::__runtime::ProgramError>
                {
                    self.invoke_on #bound (&super::ID, &[])
                }

                /// Call the program at the address the manifest names,
                /// signing for program-derived accounts with `signers`.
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
        quote! {
            #pinned

            /// Call the program deployed at `program`. The instruction data
            /// is built in a buffer on this call's stack, as long as the
            /// data can get.
            #[inline]
            pub fn invoke_on #generics (
                &self,
                __program: &::hopper::__runtime::Address,
                signers: &[::hopper::__runtime::Signer<'_, '_>],
            ) -> ::core::result::Result<#returned, ::hopper::__runtime::ProgramError>
            {
                let mut __scratch = [0u8; #longest];
                self.invoke_on_in #bound (__program, &mut __scratch, signers)
            }
        }
    } else {
        TokenStream::new()
    };

    let doc = if on_stack {
        format!(
            "The `{name}` instruction as a call. Fill in the accounts and arguments, then \
             invoke. Its data is at most {longest} bytes, which `invoke` keeps on its own \
             stack. The `_in` forms build it in a buffer of yours instead."
        )
    } else if data.open == Open::Rest {
        format!(
            "The `{name}` instruction as a call. Its last argument takes the rest of the \
             instruction data, so the data has no longest length: fill in the accounts and \
             arguments, then `invoke_in` with a buffer that holds what you send."
        )
    } else if data.open == Open::Counted {
        format!(
            "The `{name}` instruction as a call. Borsh sets no bound on a string or a \
             vector, so the data has no longest length: fill in the accounts and arguments, \
             then `invoke_in` with a buffer that holds what you send."
        )
    } else {
        format!(
            "The `{name}` instruction as a call. Its data can be {longest} bytes, more than a \
             call keeps on its own stack ({STACK_DATA_MAX}): fill in the accounts and \
             arguments, then `invoke_in` with a buffer that holds what you send."
        )
    };
    quote! {
        #[doc = #doc]
        #[derive(Clone, Copy)]
        pub struct #call_ident #declared {
            #( #fields )*
        }

        impl #declared #call_ident #named {
            /// Write the instruction data into `out`: the discriminator,
            /// then each argument as the program reads it. Returns what was
            /// written. `InvalidInstructionData` when a string or a vector
            /// is past its bound, or `out` is too short.
            #[inline]
            pub fn encode<'b>(
                &self,
                out: &'b mut [u8],
            ) -> ::core::result::Result<&'b [u8], ::hopper::__runtime::ProgramError> {
                let mut __encoder = ::hopper::__macro_support::Encoder::new(out);
                __encoder.write(&[#(#discriminator),*])?;
                #( #encode )*
                ::core::result::Result::Ok(__encoder.into_written())
            }

            #stack

            #pinned_in

            /// Call the program deployed at `program`, building the
            /// instruction data in `scratch`. A value the instruction
            /// returns is accepted only when that same program set it, with
            /// exactly the expected length.
            pub fn invoke_on_in #generics (
                &self,
                __program: &::hopper::__runtime::Address,
                scratch: &mut [u8],
                signers: &[::hopper::__runtime::Signer<'_, '_>],
            ) -> ::core::result::Result<#returned, ::hopper::__runtime::ProgramError>
            {
                let __data = self.encode(scratch)?;
                let __accounts = [ #( #metas ),* ];
                ::hopper::cpi::invoke_signed::<#account_count>(
                    &::hopper::__runtime::InstructionView {
                        program_id: __program,
                        accounts: &__accounts,
                        data: __data,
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
    // An optional value of a type this macro knows: one byte that is 0 or
    // 1, then the value's bytes, which stay zero when it is absent. The
    // buffer starts out zeroed, so `None` writes nothing.
    if let Some(inner) = option_inner(canonical) {
        if let Some(width) = known_width(inner).filter(|width| 1 + width == size) {
            let (inner_ty, write_value) =
                arg_type_for_descriptor(width, Some(inner), &quote! { __value });
            return (
                quote!(::core::option::Option<#inner_ty>),
                quote! {
                    if let ::core::option::Option::Some(__value) = #field {
                        data[__offset] = 1;
                        __offset += 1;
                        #write_value
                    } else {
                        __offset += #size;
                    }
                },
            );
        }
    }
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

/// The `T` of a canonical `Option<T>`.
fn option_inner(canonical: &str) -> Option<&str> {
    [
        "Option<",
        "core::option::Option<",
        "::core::option::Option<",
    ]
    .iter()
    .find_map(|prefix| canonical.strip_prefix(prefix))
    .and_then(|rest| rest.strip_suffix('>'))
    .map(str::trim)
}

/// The `N` of a canonical `[u8; N]` whose length is written as a number. A
/// length written as a constant's name is not one this macro can read.
fn byte_array_len(canonical: &str) -> Option<usize> {
    let inner = canonical.strip_prefix('[')?.strip_suffix(']')?;
    let (element, length) = inner.split_once(';')?;
    if element.trim() != "u8" {
        return None;
    }
    length.trim().parse().ok()
}

/// Convert a camelCase or PascalCase identifier into snake_case.
/// We need this because manifest instruction names follow the
/// in-code Rust fn name (snake_case already) in practice, but
/// Hopper also accepts CamelCase in older manifests.
pub(crate) fn camel_to_snake(s: &str) -> String {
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

/// The words Rust keeps, in every edition. An interface written in another
/// language, or in Rust behind `r#`, may name an instruction, an account or
/// an argument with one.
const RUST_WORDS: &[&str] = &[
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "do", "dyn",
    "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if", "impl", "in", "let",
    "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref", "return",
    "static", "struct", "trait", "true", "try", "type", "typeof", "unsafe", "unsized", "use",
    "virtual", "where", "while", "yield",
];

/// `name` as an item or a field of the generated module. A word Rust keeps
/// is written raw, `r#type`, which reads as `type` everywhere but in the
/// source. The four words with no raw form take an underscore.
fn spelled(name: &str) -> Ident {
    if matches!(name, "crate" | "self" | "Self" | "super") {
        format_ident!("{}_", name)
    } else if RUST_WORDS.contains(&name) {
        Ident::new_raw(name, proc_macro2::Span::call_site())
    } else {
        format_ident!("{}", name)
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn span() -> LitStr {
        LitStr::new("manifest.json", proc_macro2::Span::call_site())
    }

    fn shape(row: serde_json::Value, last: bool) -> syn::Result<ArgShape> {
        let size = row["size"].as_u64().unwrap_or(0) as usize;
        let canonical = row["type"].as_str().map(str::to_string);
        arg_shape(
            &row,
            size,
            canonical.as_deref(),
            last,
            &span(),
            "note",
            "arg",
        )
    }

    fn refusal(row: serde_json::Value, last: bool) -> String {
        match shape(row, last) {
            Ok(_) => panic!("the row was accepted"),
            Err(error) => error.to_string(),
        }
    }

    #[test]
    fn an_argument_row_says_how_its_bytes_are_laid_out() {
        let read = |row, last| shape(row, last).unwrap();
        assert!(
            read(
                json!({ "type": "u64", "size": 8, "encoding": "fixed" }),
                false
            ) == ArgShape::Fixed
        );
        // A row with no encoding is a fixed one, as older manifests wrote it.
        assert!(read(json!({ "type": "u64", "size": 8 }), true) == ArgShape::Fixed);
        assert!(
            read(
                json!({ "type": "&str", "size": 65535, "encoding": "boundedString", "maxLen": 65533 }),
                false
            ) == ArgShape::Text { max: 65533 }
        );
        assert!(
            read(
                json!({ "type": "BoundedSlice<'_,WireU64,4>", "size": 34, "encoding": "boundedVec", "maxLen": 4, "elementSize": 8 }),
                false
            ) == ArgShape::List { max: 4, width: 8 }
        );
        assert!(
            read(
                json!({ "type": "&[u8]", "size": 0, "encoding": "rest" }),
                true
            ) == ArgShape::Rest
        );
        // Before the encoding had a name, a trailing `&[u8]` was a fixed
        // argument of no bytes.
        assert!(
            read(
                json!({ "type": "&'a [u8]", "size": 0, "encoding": "fixed" }),
                true
            ) == ArgShape::Rest
        );
        // Anything else of no bytes, and an encoding this macro has not
        // heard of, is not written: the instruction gets no call.
        assert!(
            read(
                json!({ "type": "[u8;0]", "size": 0, "encoding": "fixed" }),
                true
            ) == ArgShape::Unknown
        );
        assert!(
            read(
                json!({ "type": "&[u8]", "size": 0, "encoding": "fixed" }),
                false
            ) == ArgShape::Unknown
        );
        assert!(
            read(
                json!({ "type": "Map", "size": 9, "encoding": "keyed" }),
                true
            ) == ArgShape::Unknown
        );
    }

    #[test]
    fn a_row_that_contradicts_itself_is_refused() {
        assert!(refusal(
            json!({ "type": "&str", "size": 14, "encoding": "boundedString" }),
            true
        )
        .contains("is a string with no `maxLen`"));
        assert!(refusal(
            json!({ "type": "BoundedStr<'_,12>", "size": 12, "encoding": "boundedString", "maxLen": 12 }),
            true
        )
        .contains("is a string of at most 12 bytes and the manifest gives its size as 12"));
        assert!(refusal(
            json!({ "type": "&str", "size": 65535, "encoding": "boundedString", "maxLen": 65534 }),
            true
        )
        .contains("is a string of at most 65534 bytes"));
        assert!(refusal(
            json!({ "type": "V", "size": 34, "encoding": "boundedVec", "maxLen": 4 }),
            true
        )
        .contains("is a vector with no `elementSize`"));
        assert!(refusal(
            json!({ "type": "V", "size": 34, "encoding": "boundedVec", "maxLen": 4, "elementSize": 0 }),
            true
        )
        .contains("is a vector with no `elementSize`"));
        assert!(refusal(
            json!({ "type": "V", "size": 30, "encoding": "boundedVec", "maxLen": 4, "elementSize": 8 }),
            true
        )
        .contains("is a vector of at most 4 elements of 8 bytes"));
        assert!(refusal(
            json!({ "type": "&[u8]", "size": 0, "encoding": "rest" }),
            false
        )
        .contains("takes the rest of the instruction data and is not the last argument"));
    }

    #[test]
    fn a_width_is_read_from_the_types_this_macro_spells() {
        assert_eq!(known_width("u64"), Some(8));
        assert_eq!(known_width("Option<u64>"), Some(9));
        assert_eq!(known_width("Option<Address>"), Some(33));
        assert_eq!(known_width("core::option::Option<bool>"), Some(2));
        assert_eq!(known_width("[u8;4]"), Some(4));
        assert_eq!(known_width("[u8; 12]"), Some(12));
        assert_eq!(known_width("Option<[u8;4]>"), Some(5));
        // A length written as a constant's name, an element that is not a
        // byte, and a type this macro does not define.
        assert_eq!(known_width("[u8;NAME_MAX]"), None);
        assert_eq!(known_width("[u16;4]"), None);
        assert_eq!(known_width("Option<Side>"), None);

        assert!(is_byte_slice("&[u8]"));
        assert!(is_byte_slice("&'a [u8]"));
        assert!(is_byte_slice("& 'info [ u8 ]"));
        assert!(!is_byte_slice("&[u8;4]"));
        assert!(!is_byte_slice("[u8]"));
        assert!(!is_byte_slice("&str"));
        assert!(!is_byte_slice("&[u16]"));
    }

    /// A value returned behind a type alias is spelled by the alias, which
    /// this macro cannot define. Where the row says what the alias resolves
    /// to, the caller gets that type and names none.
    #[test]
    fn a_returned_alias_is_read_as_what_it_resolves_to() {
        let returned =
            |row: serde_json::Value| returns_of(&json!({ "returns": row }), &span(), "level");

        // The spelling alone: a type the caller supplies.
        assert!(matches!(
            returned(json!({ "type": "Level", "size": 8, "encoding": "fixed" })),
            Ok(Returns::Named(8))
        ));
        match returned(
            json!({ "type": "Level", "size": 8, "encoding": "fixed", "resolved": "u64" }),
        ) {
            Ok(Returns::Integer(ty)) => assert_eq!(ty.to_string(), "u64"),
            _ => panic!("the alias was not read as the integer it resolves to"),
        }
        assert!(matches!(
            returned(json!({ "type": "Keeper", "size": 32, "resolved": "Address" })),
            Ok(Returns::Wire(_))
        ));
        assert!(matches!(
            returned(json!({ "type": "Flooding", "size": 1, "resolved": "bool" })),
            Ok(Returns::Bool)
        ));
        // An empty key says nothing.
        assert!(matches!(
            returned(json!({ "type": "Level", "size": 8, "resolved": " " })),
            Ok(Returns::Named(8))
        ));
        // What a row resolves to has to be of the row's size.
        let refused = match returned(json!({ "type": "Level", "size": 4, "resolved": "u64" })) {
            Ok(_) => panic!("the row was accepted"),
            Err(error) => error.to_string(),
        };
        assert!(
            refused.contains("the manifest says it returns `u64` in 4 bytes"),
            "{refused}"
        );
    }

    /// The items and the call of one instruction, with whitespace removed.
    fn generated(ix: serde_json::Value, has_program_id: bool) -> (String, String) {
        let manifest = json!({ "instructions": [ix.clone()] });
        let (items, _, call) = build_instruction(&ix, &manifest, &span(), has_program_id).unwrap();
        let compact = |tokens: TokenStream| -> String {
            tokens
                .to_string()
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect()
        };
        (compact(items), compact(call))
    }

    fn one_argument(name: &str, argument: serde_json::Value) -> serde_json::Value {
        json!({ "name": name, "tag": 10, "accounts": [], "args": [argument] })
    }

    const STACK: [&str; 3] = ["fninvoke(", "fninvoke_signed(", "fninvoke_on("];
    const SCRATCH: [&str; 3] = ["fninvoke_in(", "fninvoke_signed_in(", "fninvoke_on_in("];

    #[test]
    fn a_bounded_instruction_keeps_its_own_buffer() {
        let rename = one_argument(
            "rename",
            json!({ "name": "name", "type": "BoundedStr<'_,12>", "size": 14, "encoding": "boundedString", "maxLen": 12 }),
        );
        let (items, call) = generated(rename.clone(), true);
        for method in STACK.iter().chain(&SCRATCH) {
            assert!(call.contains(method), "{method}");
        }
        assert!(call.contains("pubname:&'astr"));
        assert!(call.contains("fnencode<'b>(&self,out:&'bmut[u8]"));
        assert!(call.contains("[0u8;15usize]"));
        assert!(call.contains("encode_str(self.name,12usize,&mut__encoder)"));
        assert!(items.contains("pubconstRENAME_DATA_LEN:usize=15usize;"));
        // No fixed-size builder, and neither of the structs it takes.
        assert!(!items.contains("fnrename"));
        assert!(!items.contains("renameArgs"));
        assert!(!items.contains("renameAccounts"));

        // With no address to pin, the two forms that take one are all
        // there is.
        let (_, call) = generated(rename, false);
        for method in ["fninvoke_on(", "fninvoke_on_in("] {
            assert!(call.contains(method), "{method}");
        }
        for method in [
            "fninvoke(",
            "fninvoke_signed(",
            "fninvoke_in(",
            "fninvoke_signed_in(",
        ] {
            assert!(!call.contains(method), "{method}");
        }
    }

    #[test]
    fn the_stack_buffer_stops_at_its_limit() {
        let text = |max: usize| {
            one_argument(
                "describe",
                json!({ "name": "text", "type": "BoundedStr<'_,N>", "size": 2 + max, "encoding": "boundedString", "maxLen": max }),
            )
        };
        // The discriminator, the count and 1,021 bytes are 1,024.
        let (_, call) = generated(text(STACK_DATA_MAX - 3), true);
        for method in STACK.iter().chain(&SCRATCH) {
            assert!(call.contains(method), "{method}");
        }
        // One more byte and the caller hands over the buffer.
        for longer in [STACK_DATA_MAX - 2, 65533] {
            let (items, call) = generated(text(longer), true);
            for method in SCRATCH {
                assert!(call.contains(method), "{method}");
            }
            for method in STACK {
                assert!(!call.contains(method), "{method}");
            }
            assert!(items.contains(&format!(
                "pubconstDESCRIBE_DATA_LEN:usize={}usize;",
                3 + longer
            )));
        }
    }

    #[test]
    fn a_trailing_byte_slice_has_no_longest_length() {
        let append = json!({
            "name": "append",
            "tag": 5,
            "accounts": [{ "name": "book", "writable": false, "signer": false }],
            "args": [
                { "name": "page", "type": "u16", "size": 2, "encoding": "fixed" },
                { "name": "body", "type": "&[u8]", "size": 0, "encoding": "rest" }
            ]
        });
        let (items, call) = generated(append, true);
        for method in SCRATCH {
            assert!(call.contains(method), "{method}");
        }
        for method in STACK {
            assert!(!call.contains(method), "{method}");
        }
        assert!(call.contains("pubbody:&'a[u8]"));
        assert!(call.contains("__encoder.write(self.body)?;"));
        // The fixed argument before it goes through the same encoder.
        assert!(call.contains("EncodeInstructionArg::encode(&self.page,&mut__encoder"));
        // The length before the slice.
        assert!(items.contains("pubconstAPPEND_DATA_LEN:usize=3usize;"));
    }

    #[test]
    fn wider_elements_are_a_type_of_the_callers() {
        let tally = json!({
            "name": "tally",
            "tag": 2,
            "accounts": [],
            "args": [
                { "name": "tags", "type": "BoundedSlice<'_,u8,6>", "size": 8, "encoding": "boundedVec", "maxLen": 6, "elementSize": 1 },
                { "name": "marks", "type": "BoundedSlice<'_,WireU64,4>", "size": 34, "encoding": "boundedVec", "maxLen": 4, "elementSize": 8 }
            ]
        });
        let (_, call) = generated(tally, false);
        assert!(call.contains("pubstructTally<'a,__MarksItem:::hopper::__runtime::Pod>"));
        assert!(call.contains("impl<'a,__MarksItem:::hopper::__runtime::Pod>Tally<'a,__MarksItem>"));
        assert!(call.contains("pubtags:&'a[u8]"));
        assert!(call.contains("pubmarks:&'a[__MarksItem]"));
        assert!(call.contains("encode_bytes(self.tags,6usize,&mut__encoder)"));
        assert!(call.contains("ElementSize::<__MarksItem,8usize>::MATCHES"));
        assert!(call.contains("encode_elements(self.marks,4usize,&mut__encoder"));

        // Two vectors whose names spell one parameter still get two.
        let pair = json!({
            "name": "pair",
            "tag": 3,
            "accounts": [],
            "args": [
                { "name": "a_b", "type": "V", "size": 10, "encoding": "boundedVec", "maxLen": 2, "elementSize": 4 },
                { "name": "a__b", "type": "V", "size": 18, "encoding": "boundedVec", "maxLen": 2, "elementSize": 8 }
            ]
        });
        let (_, call) = generated(pair, false);
        assert!(call.contains(
            "pubstructPair<'a,__ABItem:::hopper::__runtime::Pod,__ABItem1:::hopper::__runtime::Pod>"
        ));
    }

    #[test]
    fn a_fixed_instruction_is_what_it_was() {
        let pace = json!({
            "name": "pace",
            "tag": 4,
            "accounts": [],
            "args": [
                { "name": "every", "type": "Option<u64>", "size": 9, "encoding": "fixed" },
                { "name": "lot", "type": "u32", "size": 4 }
            ]
        });
        let (items, call) = generated(pace, true);
        for method in STACK {
            assert!(call.contains(method), "{method}");
        }
        for method in SCRATCH {
            assert!(!call.contains(method), "{method}");
        }
        assert!(!call.contains("fnencode"));
        assert!(items.contains("fnpace"));
        assert!(
            items.contains("pubstructpaceArgs{pubevery:::core::option::Option<u64>,publot:u32,}")
        );
        assert!(items.contains("pubconstPACE_DATA_LEN:usize=14usize;"));
        assert!(call.contains("pubevery:::core::option::Option<u64>"));

        // A row spelled through a type alias says what it resolves to, and
        // the call takes that: a signed integer, an address, a boolean and
        // an optional value, where the size alone gave `u64`, 32 bytes,
        // `u8` and nine bytes.
        let aliased = json!({
            "name": "file",
            "tag": 7,
            "accounts": [],
            "args": [
                { "name": "shift", "type": "Shift", "size": 8, "encoding": "fixed", "resolved": "i64" },
                { "name": "keeper", "type": "Keeper", "size": 32, "encoding": "fixed", "resolved": "Address" },
                { "name": "sealed", "type": "Sealed", "size": 1, "encoding": "fixed", "resolved": "bool" },
                { "name": "cap", "type": "Cap", "size": 9, "encoding": "fixed", "resolved": "Option<u64>" },
                { "name": "salt", "type": "Salt", "size": 3, "encoding": "fixed" }
            ]
        });
        let (items, _) = generated(aliased, true);
        assert!(
            items.contains(
                "pubstructfileArgs{pubshift:i64,pubkeeper:::hopper::__runtime::Address,\
                 pubsealed:bool,pubcap:::core::option::Option<u64>,pubsalt:[u8;3usize],}"
            ),
            "{items}"
        );
        // What it resolves to has to agree with the size beside it.
        let wrong = one_argument(
            "file",
            json!({ "name": "shift", "type": "Shift", "size": 4, "encoding": "fixed", "resolved": "i64" }),
        );
        let manifest = json!({ "instructions": [wrong.clone()] });
        let error = build_instruction(&wrong, &manifest, &span(), true)
            .expect_err("the row was accepted")
            .to_string();
        assert!(
            error.contains("is `i64` (8 bytes) and the manifest gives its size as 4"),
            "{error}"
        );
        // A text that names no scalar is refused. Read as a spelling it
        // would have been eight bytes and nobody the wiser.
        let wrong = one_argument(
            "file",
            json!({ "name": "shift", "type": "Shift", "size": 8, "encoding": "fixed", "resolved": "Shift" }),
        );
        let manifest = json!({ "instructions": [wrong.clone()] });
        let error = build_instruction(&wrong, &manifest, &span(), true)
            .expect_err("the row was accepted")
            .to_string();
        assert!(
            error.contains("argument `shift` resolves to `Shift`, which is no type"),
            "{error}"
        );

        // An optional value of the wrong size is a row that contradicts
        // itself.
        let wrong = one_argument(
            "pace",
            json!({ "name": "every", "type": "Option<u64>", "size": 8, "encoding": "fixed" }),
        );
        let manifest = json!({ "instructions": [wrong.clone()] });
        let error = build_instruction(&wrong, &manifest, &span(), true)
            .expect_err("the row was accepted")
            .to_string();
        assert!(error.contains("is `Option<u64>` (9 bytes) and the manifest gives its size as 8"));
    }

    #[test]
    fn an_encoding_this_macro_does_not_know_gets_no_call() {
        let (items, call) = generated(
            one_argument(
                "chart",
                json!({ "name": "cells", "type": "Map", "size": 9, "encoding": "keyed" }),
            ),
            true,
        );
        assert!(call.is_empty());
        // The builder and the spec are still there, as before.
        assert!(items.contains("fnchart"));
        assert!(items.contains("CHART_SPEC"));
    }

    /// A row as the Anchor reader writes one for an argument that is not
    /// of one fixed size.
    fn borsh(name: &str, form: &str, size: usize, optional: bool) -> serde_json::Value {
        json!({
            "name": name, "canonical_type": "", "idlType": "", "size": size,
            "encoding": "borsh", "borsh": form, "optional": optional
        })
    }

    #[test]
    fn a_borsh_row_says_how_its_bytes_are_laid_out() {
        let read = |row, last| shape(row, last).unwrap();
        let is = |form, optional| ArgShape::Borsh { form, optional };
        assert!(read(borsh("a", "string", 4, false), false) == is(BorshForm::Text, false));
        assert!(read(borsh("a", "string", 5, true), false) == is(BorshForm::Text, true));
        assert!(read(borsh("a", "bytes", 4, false), true) == is(BorshForm::Bytes, false));
        assert!(read(borsh("a", "encoded", 0, false), false) == is(BorshForm::Encoded, false));
        let mut wide = borsh("a", "vec", 5, true);
        wide["elementSize"] = json!(34);
        assert!(read(wide.clone(), false) == is(BorshForm::List { width: 34 }, true));
        // Elements of one byte are bytes.
        wide["elementSize"] = json!(1);
        assert!(read(wide, false) == is(BorshForm::Bytes, true));
        let value = json!({
            "name": "a", "type": "Option<Pubkey>", "size": 33,
            "encoding": "borsh", "borsh": "value", "optional": true
        });
        assert!(read(value, false) == is(BorshForm::Value, true));
        // A form this macro has not heard of gets no call.
        assert!(read(borsh("a", "map", 4, false), false) == ArgShape::Unknown);
        // An encoded argument has no tag of the macro's: the caller wrote
        // every byte of it.
        assert!(read(borsh("a", "encoded", 1, true), false) == ArgShape::Unknown);

        // A size that is not the count and the tag.
        assert!(refusal(borsh("a", "string", 6, false), false).contains("takes 4 bytes"));
        assert!(refusal(borsh("a", "bytes", 4, true), false).contains("takes 5 bytes"));
        assert!(refusal(borsh("a", "encoded", 2, false), false).contains("takes 0 bytes"));
        assert!(refusal(borsh("a", "vec", 4, false), false).contains("no `elementSize`"));
        // A fixed-size value is only a Borsh row as an option of a type
        // the macro can spell.
        for wrong in [
            json!({ "type": "u64", "size": 8, "encoding": "borsh", "borsh": "value", "optional": true }),
            json!({ "type": "Option<u64>", "size": 9, "encoding": "borsh", "borsh": "value" }),
            json!({ "type": "Option<Seal>", "size": 10, "encoding": "borsh", "borsh": "value", "optional": true }),
        ] {
            assert!(
                refusal(wrong.clone(), false).contains("not an `Option` of a type"),
                "{wrong}"
            );
        }
    }

    #[test]
    fn a_borsh_string_or_vector_takes_the_callers_buffer() {
        let mut loads = borsh("loads", "vec", 4, false);
        loads["elementSize"] = json!(4);
        loads["idlType"] = json!("Vec<u32>");
        let weigh = json!({
            "name": "weigh",
            "tag": 9,
            "discriminatorBytes": [9, 8, 7, 6, 5, 4, 3, 2],
            "accounts": [{ "name": "lane" }],
            "args": [
                borsh("plate", "string", 4, false),
                loads,
                { "name": "limit", "type": "Option<u32>", "size": 5,
                  "encoding": "borsh", "borsh": "value", "optional": true },
                borsh("cargo", "bytes", 5, true),
                borsh("class", "encoded", 0, false),
                { "name": "fee", "type": "u64", "size": 8, "encoding": "fixed" }
            ]
        });
        let (items, call) = generated(weigh, true);
        // Borsh sets no bound, so no call keeps the buffer itself.
        for method in STACK {
            assert!(!call.contains(method), "{method}");
        }
        for method in SCRATCH {
            assert!(call.contains(method), "{method}");
        }
        assert!(call.contains("fnencode<'b>("));
        // The discriminator, both counts, the two tags, a present `u32`,
        // the count behind the second tag, and the `u64`.
        assert!(items.contains("pubconstWEIGH_DATA_LEN:usize=34usize;"));
        assert!(items.contains("args_size:26usize"));
        assert!(!items.contains("WeighArgs"));

        assert!(call.contains("pubstructWeigh<'a,__LoadsItem:::hopper::__runtime::Pod>"));
        assert!(call.contains("pubplate:&'astr"));
        assert!(call.contains("publoads:&'a[__LoadsItem]"));
        assert!(call.contains("publimit:::core::option::Option<u32>"));
        assert!(call.contains("pubcargo:::core::option::Option<&'a[u8]>"));
        assert!(call.contains("pubclass:::hopper::cpi::Encoded<'a>"));
        assert!(call.contains("pubfee:u64"));

        assert!(call.contains("encode_borsh_str(__value,&mut__encoder)"));
        assert!(call.contains("ElementSize::<__LoadsItem,4usize>::MATCHES"));
        assert!(call.contains("encode_borsh_elements(__value,&mut__encoder"));
        assert!(call.contains("encode_borsh_option(&self.limit,&mut__encoder"));
        assert!(call.contains("encode_borsh_bytes(__value,&mut__encoder)"));
        assert!(call.contains("__encoder.write(__value.0)?"));
        // An optional slice writes its own tag, and nothing after a 0.
        assert!(call.contains(
            "matchself.cargo{::core::option::Option::Some(__value)=>{__encoder.write(&[1])?;"
        ));
        assert!(call.contains("::core::option::Option::None=>__encoder.write(&[0])?"));
        // The documentation names the type the IDL gave.
        assert!(call.contains("Argument`loads`(`Vec<u32>`)"));
    }

    #[test]
    fn borsh_options_of_fixed_values_keep_the_stack_buffer() {
        let adjust = json!({
            "name": "adjust",
            "tag": 4,
            "discriminatorBytes": [4, 4, 4, 4, 4, 4, 4, 4],
            "accounts": [],
            "args": [
                { "name": "fee", "type": "Option<u64>", "size": 9,
                  "encoding": "borsh", "borsh": "value", "optional": true },
                { "name": "keeper", "type": "Option<Pubkey>", "size": 33,
                  "encoding": "borsh", "borsh": "value", "optional": true },
                { "name": "open", "type": "bool", "size": 1, "encoding": "fixed" }
            ]
        });
        let (items, call) = generated(adjust, true);
        // Both present is the longest the data gets: 8 + 9 + 33 + 1.
        for method in STACK.iter().chain(&SCRATCH) {
            assert!(call.contains(method), "{method}");
        }
        assert!(call.contains("letmut__scratch=[0u8;51usize];"));
        assert!(items.contains("pubconstADJUST_DATA_LEN:usize=51usize;"));
        // Nothing in it borrows, so the call has no lifetime.
        assert!(call.contains("pubstructAdjust{"));
        assert!(call.contains("implAdjust{"));
        assert!(call.contains("pubkeeper:::core::option::Option<::hopper::__runtime::Address>"));
        // The length depends on which are there, so there is no builder
        // that writes one fixed length.
        assert!(!items.contains("AdjustArgs"));
    }

    #[test]
    fn a_word_rust_keeps_is_written_raw() {
        assert_eq!(spelled("amount").to_string(), "amount");
        assert_eq!(spelled("type").to_string(), "r#type");
        assert_eq!(spelled("move").to_string(), "r#move");
        // Kept from the 2024 edition on. Raw, it reads the same in every
        // edition.
        assert_eq!(spelled("gen").to_string(), "r#gen");
        for word in ["crate", "self", "Self", "super"] {
            assert_eq!(spelled(word).to_string(), format!("{word}_"));
        }
        // In order and each once, so a word is found or is not there.
        assert!(RUST_WORDS.windows(2).all(|pair| pair[0] < pair[1]));
    }
}
