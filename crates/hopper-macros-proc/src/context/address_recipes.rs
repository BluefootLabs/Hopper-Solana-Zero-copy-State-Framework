use super::{composite_spec_ty, option_inner_type, ContextField, InstructionArgDecl};
use proc_macro2::TokenStream;
use quote::quote;
use serde_json::{json, Value};
use syn::{Expr, Lit, UnOp};

const ATA: &str = "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL";
const TOKEN: &str = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";

pub(crate) fn inner(expr: &Expr) -> &Expr {
    match expr {
        Expr::Paren(e) => inner(&e.expr),
        Expr::Group(e) => inner(&e.expr),
        Expr::Reference(e) => inner(&e.expr),
        Expr::Unary(e) if matches!(e.op, UnOp::Deref(_)) => inner(&e.expr),
        _ => expr,
    }
}

/// The account of the context that `name` is, when it is one a client
/// passes on its own: not a nested context and not optional.
fn role(name: &syn::Ident, fields: &[ContextField]) -> Option<Value> {
    fields
        .iter()
        .any(|f| f.name == *name && !f.attr.composite && option_inner_type(&f.ty).is_none())
        .then(|| json!({"account":crate::names::plain(name)}))
}

fn key(expr: &Expr, fields: &[ContextField]) -> Option<Value> {
    match inner(expr) {
        Expr::MethodCall(m) if m.args.is_empty() && m.method == "address" => {
            let Expr::Path(p) = inner(&m.receiver) else {
                return None;
            };
            role(p.path.get_ident()?, fields)
        }
        // A bare account name is that account's address, as it is where
        // the context binds.
        Expr::Path(p) => role(p.path.get_ident()?, fields),
        Expr::Macro(m)
            if m.mac
                .path
                .segments
                .iter()
                .map(|s| s.ident.to_string())
                .eq(["hopper", "address"].map(String::from)) =>
        {
            let literal = m.mac.parse_body::<syn::LitStr>().ok()?;
            crate::pda::program_bytes(&literal).ok()?;
            Some(json!({"address":literal.value()}))
        }
        _ => None,
    }
}

/// What a seed is, to a client that derives the address.
enum Seed {
    /// A value the recipe spells out.
    Operand(Value),
    /// A constant of the program. The macro sees its name and not its
    /// value, so the bytes are read when the manifest is exported.
    Constant,
}

/// Whether `path` is spelled the way a constant is: its last segment has
/// capitals and no small letters. `local` says whether a name on its own is
/// something else where the path is written, an account or an argument.
pub(crate) fn spelled_as_constant(
    path: &syn::ExprPath,
    local: impl Fn(&syn::Ident) -> bool,
) -> bool {
    let segments = &path.path.segments;
    let (Some(first), Some(last)) = (segments.first(), segments.last()) else {
        return false;
    };
    let name = last.ident.to_string();
    let spelled = name.chars().any(|c| c.is_ascii_uppercase())
        && !name.chars().any(|c| c.is_ascii_lowercase());
    let local = segments.len() == 1 && local(&last.ident);
    // `Self` is another type where the recipe is emitted.
    path.qself.is_none() && spelled && !local && first.ident != "Self"
}

/// Whether `path` names a constant: its last segment is spelled like one,
/// and it is not an account of the context or an argument.
fn names_constant(
    path: &syn::ExprPath,
    fields: &[ContextField],
    arguments: &[InstructionArgDecl],
) -> bool {
    spelled_as_constant(path, |name| {
        fields.iter().any(|f| f.name == *name) || arguments.iter().any(|a| a.name == *name)
    })
}

fn seed(expr: &Expr, fields: &[ContextField], arguments: &[InstructionArgDecl]) -> Option<Seed> {
    match inner(expr) {
        Expr::Lit(l) => match &l.lit {
            Lit::ByteStr(b) if b.value().len() <= 32 => {
                Some(Seed::Operand(json!({"bytes":b.value()})))
            }
            _ => None,
        },
        Expr::Path(p) => match p.path.get_ident().and_then(|name| role(name, fields)) {
            Some(account) => Some(Seed::Operand(account)),
            None => names_constant(p, fields, arguments).then_some(Seed::Constant),
        },
        Expr::MethodCall(m) if m.args.is_empty() => {
            if ["as_ref", "as_array", "as_bytes"]
                .iter()
                .any(|s| m.method == *s)
            {
                return key(&m.receiver, fields)
                    .map(Seed::Operand)
                    .or_else(|| seed(&m.receiver, fields, arguments));
            }
            let endian = if m.method == "to_le_bytes" {
                "le"
            } else if m.method == "to_be_bytes" {
                "be"
            } else {
                return None;
            };
            let Expr::Path(p) = inner(&m.receiver) else {
                return None;
            };
            let argument = p
                .path
                .get_ident()
                .and_then(|name| arguments.iter().enumerate().find(|(_, a)| a.name == *name));
            let Some((index, arg)) = argument else {
                // The bytes of a constant integer.
                return names_constant(p, fields, arguments).then_some(Seed::Constant);
            };
            let syn::Type::Path(ty) = &arg.ty else {
                return None;
            };
            // A primitive integer is named here. Any other path may be one
            // behind a type alias, and only the program crate can tell. It
            // is written as `?`, and the export puts the integer in from
            // the argument's decoder, or leaves the recipe out when the
            // type is no integer.
            let kind = match ty.path.get_ident().map(|ident| ident.to_string()) {
                Some(kind)
                    if matches!(
                        kind.as_str(),
                        "u8" | "u16"
                            | "u32"
                            | "u64"
                            | "u128"
                            | "i8"
                            | "i16"
                            | "i32"
                            | "i64"
                            | "i128"
                    ) =>
                {
                    kind
                }
                _ => "?".to_string(),
            };
            Some(Seed::Operand(
                json!({"argument":index, "type":kind, "endian":endian}),
            ))
        }
        _ => None,
    }
}

/// The recipe for `field`'s address, and the constant seeds it names by
/// their place: `{"constant": 0}` is the first of them.
fn recipe(
    field: &ContextField,
    fields: &[ContextField],
    arguments: &[InstructionArgDecl],
) -> Option<(Value, Vec<Expr>)> {
    if option_inner_type(&field.ty).is_some() {
        return None;
    }
    let mut constants = Vec::new();
    let a = &field.attr;
    let (program, seeds) = if let (Some(wallet), Some(mint)) =
        (&a.associated_token_authority, &a.associated_token_mint)
    {
        if a.seeds.is_some() {
            return None;
        }
        let token = match &a.associated_token_token_program {
            Some(expr) => key(expr, fields)?,
            None => json!({"address":TOKEN}),
        };
        (
            json!({"address":ATA}),
            vec![key(wallet, fields)?, token, key(mint, fields)?],
        )
    } else {
        // Whatever the bump form: the recipe is the canonical address,
        // which is where `init` puts an account. A context that checks no
        // bump checks no address, and gets no recipe.
        a.bump.as_ref()?;
        let expressions = a.seeds.as_ref()?;
        let seeds = expressions
            .iter()
            .map(|e| {
                Some(match seed(e, fields, arguments)? {
                    Seed::Operand(value) => value,
                    Seed::Constant => {
                        // The whole seed as it is written, so the export
                        // evaluates what the context does when it binds.
                        constants.push(e.clone());
                        json!({"constant":constants.len() - 1})
                    }
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let program = match &a.seeds_program {
            Some(expr) => key(expr, fields)?,
            None if !constants.is_empty()
                || seeds
                    .iter()
                    .any(|s| s.get("argument").is_some() || s.get("address").is_some())
                || expressions
                    .iter()
                    .any(|e| quote!(#e).to_string().contains('\\')) =>
            {
                json!({"executingProgram":true})
            }
            None => return None, // Static local seed lists already have a base client builder.
        };
        (program, seeds)
    };
    Some((
        json!({"role":crate::names::plain(&field.name), "program":program, "seeds":seeds}),
        constants,
    ))
}

/// The bytes of a `hopper::address!("..")` literal.
pub(crate) fn address_literal(expr: &Expr) -> Option<[u8; 32]> {
    let Expr::Macro(m) = inner(expr) else {
        return None;
    };
    if !m
        .mac
        .path
        .segments
        .iter()
        .map(|s| s.ident.to_string())
        .eq(["hopper", "address"].map(String::from))
    {
        return None;
    }
    crate::pda::program_bytes(&m.mac.parse_body::<syn::LitStr>().ok()?).ok()
}

/// The one address `field` can have, as an expression that has a value
/// where the manifest is exported.
///
/// Two kinds of account have one. A required `Program<'info, P>` is at
/// `P`'s address. An account the context checks with `address = ..` is at
/// that address when the expression is a literal or names a constant: any
/// other expression reads an account or an argument, and is a different
/// address from one call to the next.
///
/// A derived account has a recipe and no fixed address. An optional one has
/// two: its own, and the program's when the caller leaves it out.
fn fixed(
    field: &ContextField,
    fields: &[ContextField],
    arguments: &[InstructionArgDecl],
    fixes_programs: bool,
) -> Option<TokenStream> {
    let a = &field.attr;
    if option_inner_type(&field.ty).is_some()
        || a.seeds.is_some()
        || a.associated_token_authority.is_some()
    {
        return None;
    }
    let Some(expr) = &a.address else {
        let program = super::ix_keys::fixed_program(field).filter(|_| fixes_programs)?;
        return Some(quote!(<#program as ::hopper::__runtime::ProgramId>::ID));
    };
    if let Some(bytes) = address_literal(expr) {
        let bytes = bytes.iter();
        return Some(quote!([#(#bytes),*]));
    }
    match inner(expr) {
        Expr::Path(p) if names_constant(p, fields, arguments) => Some(quote!(#p)),
        _ => None,
    }
}

/// One call per account whose address the context fixes: the account and
/// the bytes of the address.
pub(super) fn fixed_visitors(
    fields: &[ContextField],
    arguments: &[InstructionArgDecl],
    fixes_programs: bool,
) -> syn::Result<Vec<TokenStream>> {
    let mut calls = Vec::new();
    for field in fields {
        if field.attr.composite {
            let spec = composite_spec_ty(&field.ty)?;
            calls.push(quote!(#spec::__hopper_visit_fixed_addresses(emit);));
        } else if let Some(address) = fixed(field, fields, arguments, fixes_programs) {
            let role = crate::names::plain(&field.name);
            calls.push(quote!(emit(
                #role,
                ::core::convert::AsRef::<[u8]>::as_ref(&(#address)),
            );));
        }
    }
    Ok(calls)
}

pub(super) fn visitors(
    fields: &[ContextField],
    arguments: &[InstructionArgDecl],
) -> syn::Result<Vec<TokenStream>> {
    let mut calls = Vec::new();
    for field in fields {
        if field.attr.composite {
            let spec = composite_spec_ty(&field.ty)?;
            calls.push(quote!(#spec::__hopper_visit_address_recipes(emit);));
        } else if let Some((recipe, constants)) = recipe(field, fields, arguments) {
            let role = crate::names::plain(&field.name);
            let named = recipe["program"]
                .get("account")
                .into_iter()
                .chain(
                    recipe["seeds"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|s| s.get("account")),
                )
                .filter_map(Value::as_str);
            let serialized = recipe.to_string();
            calls.push(quote!(emit(
                #serialized,
                &[#role, #(#named),*],
                &[#( ::core::convert::AsRef::<[u8]>::as_ref(&(#constants)) ),*],
            );));
        }
    }
    Ok(calls)
}

/// One call per derived account with a seed whose text does not say its
/// bytes: a constant of the program, or a literal with an escape in it.
/// The call names the account, then the accounts its seeds name, and gives
/// each such seed as its place among the account's seeds and its bytes.
///
/// A row holds the seeds of an account derived under the program itself,
/// so only such an account is reported. The same rule as a recipe decides
/// whether a client can derive it at all.
pub(super) fn seed_bytes_visitors(
    fields: &[ContextField],
    arguments: &[InstructionArgDecl],
) -> syn::Result<Vec<TokenStream>> {
    let mut calls = Vec::new();
    for field in fields {
        if field.attr.composite {
            let spec = composite_spec_ty(&field.ty)?;
            calls.push(quote!(#spec::__hopper_visit_seed_bytes(emit);));
            continue;
        }
        let (Some(expressions), None) = (&field.attr.seeds, &field.attr.seeds_program) else {
            continue;
        };
        let Some((recipe, constants)) = recipe(field, fields, arguments) else {
            continue;
        };
        let Some(seeds) = recipe["seeds"].as_array() else {
            continue;
        };
        let mut places = Vec::new();
        let mut values = Vec::new();
        for (place, (seed, expression)) in seeds.iter().zip(expressions).enumerate() {
            if let Some(constant) = seed
                .get("constant")
                .and_then(Value::as_u64)
                .and_then(|at| constants.get(at as usize))
            {
                places.push(place);
                values.push(quote!(::core::convert::AsRef::<[u8]>::as_ref(&(#constant))));
            } else if let Some(bytes) = seed.get("bytes").and_then(Value::as_array) {
                // A literal says its bytes unless it is spelled with an
                // escape, which no two languages read the same way.
                if quote!(#expression).to_string().contains('\\') {
                    let bytes = bytes
                        .iter()
                        .filter_map(Value::as_u64)
                        .map(|byte| byte as u8);
                    places.push(place);
                    values.push(quote!(&[#(#bytes),*] as &[u8]));
                }
            }
        }
        if places.is_empty() {
            continue;
        }
        let role = crate::names::plain(&field.name);
        let named = seeds
            .iter()
            .filter_map(|seed| seed.get("account"))
            .filter_map(Value::as_str);
        calls.push(quote!(emit(
            &[#role, #(#named),*],
            &[#( (#places, #values) ),*],
        );));
    }
    Ok(calls)
}

#[cfg(test)]
mod tests {
    use proc_macro2::TokenStream;
    use quote::quote;

    /// The generated visitor for `item`, with no whitespace, so a test reads
    /// the same whatever spacing the token printer picks.
    fn visitor(item: TokenStream) -> String {
        generated("__hopper_visit_address_recipes", item)
    }

    /// The generated function `name` for `item`, the same way.
    fn generated(name: &str, item: TokenStream) -> String {
        let text = super::super::expand(TokenStream::new(), item)
            .expect("the context expands")
            .to_string();
        let start = text
            .find(&format!("fn {name}"))
            .expect("every context has a visitor");
        let tail = &text[start + 3..];
        let end = tail.find("fn ").unwrap_or(tail.len());
        tail[..end].split_whitespace().collect()
    }

    /// How many recipes the visitor hands over.
    fn recipes(visitor: &str) -> usize {
        visitor.matches("emit(\"").count()
    }

    #[test]
    fn a_constant_seed_is_named_by_its_place_and_read_at_export() {
        let v = visitor(quote! {
            pub struct Light<'info> {
                #[account(mut)]
                pub keeper: Signer<'info>,
                #[account(init, payer = keeper, seeds = [BEACON, keeper], bump)]
                pub beacon: Account<'info, Beacon>,
                pub system_program: Program<'info, System>,
            }
        });
        assert_eq!(recipes(&v), 1, "{v}");
        assert!(v.contains(r#"\"role\":\"beacon\""#), "{v}");
        assert!(
            v.contains(r#"\"program\":{\"executingProgram\":true}"#),
            "{v}"
        );
        assert!(
            v.contains(r#"\"seeds\":[{\"constant\":0},{\"account\":\"keeper\"}]"#),
            "{v}"
        );
        // The roles a client must hold, then the constant as the context
        // itself evaluates it.
        assert!(v.contains(r#"&["beacon","keeper"]"#), "{v}");
        assert!(
            v.contains("&[::core::convert::AsRef::<[u8]>::as_ref(&(BEACON))]"),
            "{v}"
        );
    }

    #[test]
    fn a_seed_whose_text_leaves_out_its_bytes_is_reported_by_its_place() {
        let v = generated(
            "__hopper_visit_seed_bytes",
            quote! {
                #[instruction(round: u64)]
                pub struct Open<'info> {
                    pub keeper: Signer<'info>,
                    #[account(
                        seeds = [
                            BEACON,
                            keeper,
                            b"a\x01",
                            b"plain",
                            &round.to_le_bytes(),
                            &SERIES.to_be_bytes(),
                        ],
                        bump
                    )]
                    pub ledger: UncheckedAccount<'info>,
                    /// Every seed says its bytes.
                    #[account(seeds = [b"plain", keeper], bump)]
                    pub shelf: UncheckedAccount<'info>,
                    /// Derived under another program, and its row has no
                    /// seeds to write into.
                    #[account(seeds = [BEACON], bump, seeds::program = other)]
                    pub abroad: UncheckedAccount<'info>,
                    pub other: UncheckedAccount<'info>,
                }
            },
        );
        assert_eq!(v.matches("emit(").count(), 1, "{v}");
        // The account, then the account its seeds name. The constant, the
        // literal with an escape and the constant integer, each by its
        // place. The plain literal and the argument are not reported.
        assert!(
            v.contains(concat!(
                r#"emit(&["ledger","keeper"],&["#,
                "(0usize,::core::convert::AsRef::<[u8]>::as_ref(&(BEACON))),",
                "(2usize,&[97u8,1u8]as&[u8]),",
                "(5usize,::core::convert::AsRef::<[u8]>::as_ref(&(&SERIES.to_be_bytes())))",
                "],);",
            )),
            "{v}"
        );
    }

    #[test]
    fn each_constant_keeps_the_whole_seed_as_written() {
        let v = visitor(quote! {
            #[instruction(round: u64)]
            pub struct Open<'info> {
                pub keeper: Signer<'info>,
                #[account(
                    seeds = [
                        PREFIX.as_bytes(),
                        &crate::seeds::REALM,
                        keeper.address().as_ref(),
                        &round.to_le_bytes(),
                        VERSION.to_be_bytes().as_ref(),
                    ],
                    bump
                )]
                pub ledger: UncheckedAccount<'info>,
            }
        });
        assert_eq!(recipes(&v), 1, "{v}");
        assert!(
            v.contains(concat!(
                r#"\"seeds\":[{\"constant\":0},{\"constant\":1},{\"account\":\"keeper\"},"#,
                r#"{\"argument\":0,\"endian\":\"le\",\"type\":\"u64\"},{\"constant\":2}]"#
            )),
            "{v}"
        );
        assert!(
            v.contains(concat!(
                "&[::core::convert::AsRef::<[u8]>::as_ref(&(PREFIX.as_bytes())),",
                "::core::convert::AsRef::<[u8]>::as_ref(&(&crate::seeds::REALM)),",
                "::core::convert::AsRef::<[u8]>::as_ref(&(VERSION.to_be_bytes().as_ref()))",
            )),
            "{v}"
        );
    }

    #[test]
    fn a_recipe_is_written_whatever_the_bump_form() {
        // No `bump` on a typed account: the address is checked against what
        // the account stores, and a client still derives it.
        let stored = visitor(quote! {
            pub struct Tune<'info> {
                pub keeper: Signer<'info>,
                #[account(seeds = [BEACON, keeper])]
                pub beacon: Account<'info, Beacon>,
            }
        });
        assert_eq!(recipes(&stored), 1, "{stored}");
        assert!(stored.contains(r#"{\"constant\":0}"#), "{stored}");

        let supplied = visitor(quote! {
            #[instruction(bump: u8)]
            pub struct Read<'info> {
                pub keeper: Signer<'info>,
                #[account(seeds = [BEACON, keeper], bump = bump)]
                pub beacon: UncheckedAccount<'info>,
            }
        });
        assert_eq!(recipes(&supplied), 1, "{supplied}");

        // The same for a seed that was always readable, an argument.
        let argument = visitor(quote! {
            #[instruction(round: u64, bump: u8)]
            pub struct Count<'info> {
                #[account(seeds = [b"round", &round.to_le_bytes()], bump = bump)]
                pub ledger: UncheckedAccount<'info>,
            }
        });
        assert_eq!(recipes(&argument), 1, "{argument}");
        assert!(
            argument.contains(r#"{\"argument\":0,\"endian\":\"le\",\"type\":\"u64\"}"#),
            "{argument}"
        );
    }

    #[test]
    fn what_is_not_a_constant_gets_no_recipe() {
        for seeds in [
            // An associated constant is another type's where the visitor
            // is generated.
            quote!([Self::SEED, keeper]),
            // A call can read anything.
            quote!([seed_of(), keeper]),
            // A lower-case name is not spelled like a constant.
            quote!([beacon_seed, keeper]),
            // A method the compiler does not know.
            quote!([BEACON.reversed(), keeper]),
        ] {
            let v = visitor(quote! {
                pub struct Light<'info> {
                    pub keeper: Signer<'info>,
                    #[account(seeds = #seeds, bump)]
                    pub beacon: UncheckedAccount<'info>,
                }
            });
            assert_eq!(recipes(&v), 0, "{seeds}: {v}");
        }
    }

    /// An argument seed spelled through a type the macro cannot read
    /// leaves the integer open. The export fills it in, or drops the
    /// recipe, from what the handler's argument declares.
    #[test]
    fn an_argument_spelled_through_an_alias_leaves_its_integer_open() {
        let v = visitor(quote! {
            #[instruction(page: Page, round: u64, lot: crate::Lot)]
            pub struct File<'info> {
                pub keeper: Signer<'info>,
                #[account(seeds = [b"folder", &page.to_be_bytes(), &round.to_le_bytes()], bump)]
                pub folder: UncheckedAccount<'info>,
                #[account(seeds = [b"lot", &lot.to_le_bytes()], bump)]
                pub lot_account: UncheckedAccount<'info>,
            }
        });
        assert_eq!(recipes(&v), 2, "{v}");
        assert!(
            v.contains(concat!(
                r#"{\"argument\":0,\"endian\":\"be\",\"type\":\"?\"},"#,
                r#"{\"argument\":1,\"endian\":\"le\",\"type\":\"u64\"}"#
            )),
            "{v}"
        );
        assert!(
            v.contains(r#"{\"argument\":2,\"endian\":\"le\",\"type\":\"?\"}"#),
            "{v}"
        );
        // A type that is no path has no decoder to ask.
        let slice = visitor(quote! {
            #[instruction(page: [u8; 4])]
            pub struct File<'info> {
                pub keeper: Signer<'info>,
                #[account(seeds = [b"folder", &page.to_be_bytes()], bump)]
                pub folder: UncheckedAccount<'info>,
            }
        });
        assert_eq!(recipes(&slice), 0, "{slice}");
    }

    #[test]
    fn seeds_the_text_already_carries_are_left_to_the_base_builder() {
        let v = visitor(quote! {
            pub struct Light<'info> {
                pub keeper: Signer<'info>,
                #[account(seeds = [b"beacon", keeper], bump)]
                pub beacon: UncheckedAccount<'info>,
            }
        });
        assert_eq!(recipes(&v), 0, "{v}");
    }

    #[test]
    fn a_bare_account_name_is_that_account_in_a_token_address() {
        let v = visitor(quote! {
            pub struct Hold<'info> {
                pub wallet: Signer<'info>,
                pub mint: UncheckedAccount<'info>,
                #[account(associated_token::mint = mint, associated_token::authority = wallet)]
                pub holding: UncheckedAccount<'info>,
            }
        });
        assert_eq!(recipes(&v), 1, "{v}");
        assert!(
            v.contains(concat!(
                r#"\"seeds\":[{\"account\":\"wallet\"},"#,
                r#"{\"address\":\"TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA\"},"#,
                r#"{\"account\":\"mint\"}]"#
            )),
            "{v}"
        );
        // No constant, so nothing to read at export.
        assert!(v.contains(r#"&["holding","wallet","mint"],&[],"#), "{v}");
    }

    /// The generated visitor of fixed addresses for `item`, with no
    /// whitespace.
    fn fixed_visitor(item: TokenStream) -> String {
        let text = super::super::expand(TokenStream::new(), item)
            .expect("the context expands")
            .to_string();
        let start = text
            .find("fn __hopper_visit_fixed_addresses")
            .expect("every context has a visitor");
        let tail = &text[start + 3..];
        let end = tail.find("fn ").unwrap_or(tail.len());
        tail[..end].split_whitespace().collect()
    }

    #[test]
    fn a_program_account_and_a_constant_address_are_fixed() {
        let v = fixed_visitor(quote! {
            pub struct Open<'info> {
                #[account(mut)]
                pub payer: Signer<'info>,
                #[account(address = SYSVAR_INSTRUCTIONS)]
                pub instructions: UncheckedAccount<'info>,
                #[account(address = hopper::address!("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"))]
                pub token_program: UncheckedAccount<'info>,
                pub system_program: Program<'info, System>,
            }
        });
        assert_eq!(v.matches("emit(\"").count(), 3, "{v}");
        // A constant is read where the manifest is exported, as written.
        assert!(
            v.contains(
                r#"emit("instructions",::core::convert::AsRef::<[u8]>::as_ref(&(SYSVAR_INSTRUCTIONS)),);"#
            ),
            "{v}"
        );
        // A literal is read here.
        assert!(
            v.contains(
                r#"emit("token_program",::core::convert::AsRef::<[u8]>::as_ref(&([6u8,221u8,246u8,"#
            ),
            "{v}"
        );
        // A program account is at its type's address.
        assert!(
            v.contains(
                r#"emit("system_program",::core::convert::AsRef::<[u8]>::as_ref(&(<Systemas::hopper::__runtime::ProgramId>::ID)),);"#
            ),
            "{v}"
        );
    }

    #[test]
    fn an_address_that_can_differ_from_call_to_call_is_not_fixed() {
        let v = fixed_visitor(quote! {
            #[instruction(admin: Address)]
            pub struct Close<'info> {
                pub authority: Signer<'info>,
                // An argument, and another account's address.
                #[account(address = admin)]
                pub named: UncheckedAccount<'info>,
                #[account(address = *authority.address())]
                pub twin: UncheckedAccount<'info>,
                // Derived: the seeds say where it is.
                #[account(seeds = [b"vault"], bump)]
                pub vault: UncheckedAccount<'info>,
                // Left out, an optional account is at the program's address.
                pub memo_program: Option<Program<'info, System>>,
            }
        });
        assert_eq!(v.matches("emit(\"").count(), 0, "{v}");
    }

    #[test]
    fn a_program_type_the_context_is_generic_over_is_not_fixed() {
        let v = fixed_visitor(quote! {
            pub struct Relay<'info, P: ProgramId> {
                pub authority: Signer<'info>,
                pub target: Program<'info, P>,
            }
        });
        assert_eq!(v.matches("emit(\"").count(), 0, "{v}");
    }
}
