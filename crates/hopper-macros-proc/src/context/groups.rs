//! Account groups as a context's last fields.
//!
//! A field typed `[G; N]` takes exactly `N` groups of `G`. A field typed
//! `Rest<G, MAX>` or `InTurn<'info, G, MAX>` takes every group the
//! transaction still has, up to `MAX`: a `Rest` binds them all before the
//! handler runs, an `InTurn` binds each as the handler takes it.
//! `G` is a struct with `#[derive(AccountGroup)]`. The fields sit after the
//! context's own accounts and are not account slots of it: nothing the
//! context generates per slot (validators, the schema row, a write range)
//! exists for them. What they add is written here: the binding of the typed
//! accounts, the room the context takes, and the caller's keys.

use proc_macro2::{TokenStream, TokenTree};
use quote::{format_ident, quote, ToTokens};
use syn::{Expr, GenericArgument, Ident, PathArguments, Result, Type, TypePath};

/// How many of its group a field takes.
pub(super) enum GroupCount {
    /// `[G; N]`: exactly `N`.
    Exactly(Expr),
    /// `Rest<G, MAX>`: as many as the transaction brings, at most `MAX`.
    UpTo(TokenStream),
    /// `InTurn<'info, G, MAX>`: the same accounts, each group bound when
    /// the handler takes it.
    InTurn(TokenStream),
}

/// One group field of a context.
pub(super) struct GroupField {
    pub(super) name: Ident,
    /// The group, as the field spells it: `Berth<'info>`.
    pub(super) group: Type,
    pub(super) count: GroupCount,
}

impl GroupField {
    /// Whether the field takes every account the transaction has left.
    pub(super) fn takes_the_rest(&self) -> bool {
        !matches!(self.count, GroupCount::Exactly(_))
    }

    /// The most groups the field takes, as a const expression.
    fn most(&self) -> TokenStream {
        match &self.count {
            GroupCount::Exactly(count) => quote! { (#count) },
            GroupCount::UpTo(most) | GroupCount::InTurn(most) => quote! { (#most) },
        }
    }

    /// The local that names the field's accounts while a context binds.
    fn accounts_local(&self) -> Ident {
        format_ident!("__hopper_group_{}", self.name)
    }

    /// The group with its lifetime left to be inferred: `Berth<'_>`.
    fn group_inferred(&self) -> TokenStream {
        with_lifetime(self.group.to_token_stream(), "_")
    }

    /// `Berth<'info>` to `BerthKeys`, module path kept: the caller's side
    /// of the group, which `#[derive(AccountGroup)]` writes next to it.
    fn keys_ty(&self) -> Result<TokenStream> {
        let Type::Path(TypePath { qself: None, path }) = &self.group else {
            return Err(syn::Error::new_spanned(
                &self.group,
                "an account group is named by a path, such as `Berth<'info>`",
            ));
        };
        let mut path = path.clone();
        let Some(last) = path.segments.last_mut() else {
            return Err(syn::Error::new_spanned(
                &self.group,
                "an account group is named by a path, such as `Berth<'info>`",
            ));
        };
        last.ident = format_ident!("{}Keys", last.ident);
        last.arguments = PathArguments::None;
        Ok(quote! { #path })
    }

    /// How many accounts one group takes, read from the group itself.
    fn accounts_each(&self) -> TokenStream {
        let group = with_lifetime(self.group.to_token_stream(), "static");
        quote! { <#group as ::hopper::__runtime::group::AccountGroup<'static>>::COUNT }
    }
}

/// What the accounts of each group field can hold, for the program-wide
/// layout comparison.
pub(super) fn layout_rows(groups: &[GroupField]) -> Vec<TokenStream> {
    groups
        .iter()
        .map(|field| {
            let group = with_lifetime(field.group.to_token_stream(), "static");
            quote! { <#group as ::hopper::__runtime::group::AccountGroup<'static>>::LAYOUTS }
        })
        .collect()
}

/// `tokens` with every named lifetime written `'<to>`.
fn with_lifetime(tokens: TokenStream, to: &str) -> TokenStream {
    let mut out = Vec::new();
    let mut after_tick = false;
    for token in tokens {
        match token {
            TokenTree::Ident(ident) if after_tick => {
                out.push(TokenTree::Ident(proc_macro2::Ident::new(to, ident.span())));
                after_tick = false;
            }
            TokenTree::Group(group) => {
                let mut inner =
                    proc_macro2::Group::new(group.delimiter(), with_lifetime(group.stream(), to));
                inner.set_span(group.span());
                out.push(TokenTree::Group(inner));
                after_tick = false;
            }
            TokenTree::Punct(punct) => {
                after_tick = punct.as_char() == '\'';
                out.push(TokenTree::Punct(punct));
            }
            other => {
                after_tick = false;
                out.push(other);
            }
        }
    }
    out.into_iter().collect()
}

/// The group field a context field is, when its type spells one.
pub(super) fn classify(name: &Ident, ty: &Type) -> Result<Option<GroupField>> {
    match ty {
        Type::Array(array) => Ok(Some(GroupField {
            name: name.clone(),
            group: (*array.elem).clone(),
            count: GroupCount::Exactly(array.len.clone()),
        })),
        Type::Path(TypePath { qself: None, path }) => {
            let Some(last) = path.segments.last() else {
                return Ok(None);
            };
            let in_turn = if last.ident == "InTurn" {
                true
            } else if last.ident == "Rest" {
                false
            } else {
                return Ok(None);
            };
            let spelled_wrong = || {
                let example = if in_turn {
                    "InTurn<'info, Berth<'info>, 6>"
                } else {
                    "Rest<Berth<'info>, 6>"
                };
                syn::Error::new_spanned(
                    ty,
                    format!(
                        "`{name}` names the account group and the most of it the context takes: \
                         `{example}`"
                    ),
                )
            };
            // A type of the program's own that happens to share the name
            // takes no arguments and is not one of these.
            let PathArguments::AngleBracketed(args) = &last.arguments else {
                return Ok(None);
            };
            // An `InTurn` names the accounts' lifetime first.
            let mut args = args
                .args
                .iter()
                .filter(|arg| !matches!(arg, GenericArgument::Lifetime(_)));
            let (Some(GenericArgument::Type(group)), Some(most), None) =
                (args.next(), args.next(), args.next())
            else {
                return Err(spelled_wrong());
            };
            // A bound that is a named constant parses as a type.
            let most = match most {
                GenericArgument::Const(most) => most.to_token_stream(),
                GenericArgument::Type(most) => most.to_token_stream(),
                _ => return Err(spelled_wrong()),
            };
            Ok(Some(GroupField {
                name: name.clone(),
                group: group.clone(),
                count: if in_turn {
                    GroupCount::InTurn(most)
                } else {
                    GroupCount::UpTo(most)
                },
            }))
        }
        _ => Ok(None),
    }
}

/// The accounts the group fields take at their fullest, as a const
/// expression: what the context's room adds to its own account count.
pub(super) fn room(groups: &[GroupField]) -> TokenStream {
    let terms = groups.iter().map(|field| {
        let most = field.most();
        let each = field.accounts_each();
        quote! { #most * #each }
    });
    quote! { 0usize #( + #terms )* }
}

/// The accounts a transaction has to bring for the group fields: the
/// arrays in full. A `Rest` or an `InTurn` can be empty.
pub(super) fn required(groups: &[GroupField]) -> TokenStream {
    let terms = groups
        .iter()
        .filter(|field| !field.takes_the_rest())
        .map(|field| {
            let most = field.most();
            let each = field.accounts_each();
            quote! { #most * #each }
        });
    quote! { 0usize #( + #terms )* }
}

/// Placed before the typed accounts are built: the accounts of each group
/// field, named, and what is `distinct` in them compared with the accounts
/// the context itself writes. `first` is where the context's own accounts
/// end and `writable` are the expressions of the accounts it writes.
///
/// The comparison reads the accounts and binds nothing, so a `distinct`
/// account that is one of the context's is refused before any group is
/// held.
pub(super) fn accounts_stmts(
    groups: &[GroupField],
    first: &TokenStream,
    writable: &[TokenStream],
) -> TokenStream {
    let steps = groups.iter().map(|field| {
        let local = field.accounts_local();
        let group = field.group_inferred();
        let take = match &field.count {
            GroupCount::Exactly(count) => quote! {
                let (#local, __hopper_group_accounts) =
                    ::hopper::__runtime::group::split_groups::<#group, { #count }>(
                        __hopper_group_accounts,
                    )?;
            },
            GroupCount::UpTo(_) | GroupCount::InTurn(_) => quote! {
                let #local = __hopper_group_accounts;
            },
        };
        let distinct = writable.iter().map(|account| {
            quote! {
                ::hopper::__runtime::group::distinct_from_account::<#group>(#local, #account)?;
            }
        });
        quote! {
            #take
            #( #distinct )*
        }
    });
    quote! {
        let __hopper_group_accounts = ctx.remaining_accounts(#first);
        #( #steps )*
        let _ = __hopper_group_accounts;
    }
}

/// One group field of the typed accounts struct, from the accounts
/// [`accounts_stmts`] named for it. An array is bound here. An `InTurn`
/// counts its accounts and binds none. A `Rest` starts empty and is bound
/// by [`fill_stmts`], once it stands where it will stay.
pub(super) fn field_init(field: &GroupField) -> TokenStream {
    let name = &field.name;
    let local = field.accounts_local();
    match field.count {
        GroupCount::Exactly(_) => quote! {
            #name: ::hopper::__runtime::group::bind_exactly(#local, ctx.program_id)?
        },
        GroupCount::UpTo(_) => quote! {
            #name: ::hopper::__runtime::group::Rest::new()
        },
        GroupCount::InTurn(_) => quote! {
            #name: ::hopper::__runtime::group::InTurn::bind(#local, ctx.program_id)?
        },
    }
}

/// Placed after the bound context is built: each `Rest` binds its groups
/// into the field it is, so they are written once and never moved. Empty
/// when no field is a `Rest`.
pub(super) fn fill_stmts(groups: &[GroupField]) -> TokenStream {
    let fills = groups
        .iter()
        .filter(|field| matches!(field.count, GroupCount::UpTo(_)))
        .map(|field| {
            let name = &field.name;
            let local = field.accounts_local();
            quote! {
                __hopper_bound
                    .accounts
                    .#name
                    .bind_in_place(#local, __hopper_bound.ctx.program_id)?;
            }
        });
    quote! { #( #fills )* }
}

/// What `validate()` runs for the group fields: each group is bound and
/// let go of, so it is checked exactly as a bind checks it. An `InTurn` is
/// taken to its end.
pub(super) fn validate_stmts(
    groups: &[GroupField],
    first: &TokenStream,
    writable: &[TokenStream],
) -> TokenStream {
    let accounts = accounts_stmts(groups, first, writable);
    let steps = groups.iter().map(|field| {
        let local = field.accounts_local();
        let group = field.group_inferred();
        let most = field.most();
        match field.count {
            GroupCount::Exactly(_) => quote! {
                ::hopper::__runtime::group::bind_exactly::<#group, { #most }>(
                    #local,
                    ctx.program_id,
                )?;
            },
            GroupCount::UpTo(_) => quote! {
                ::hopper::__runtime::group::bind_rest::<#group, { #most }>(
                    #local,
                    ctx.program_id,
                )?;
            },
            GroupCount::InTurn(_) => quote! {
                {
                    let mut __hopper_turns =
                        ::hopper::__runtime::group::InTurn::<#group, { #most }>::bind(
                            #local,
                            ctx.program_id,
                        )?;
                    while __hopper_turns.next()?.is_some() {}
                }
            },
        }
    });
    quote! {
        {
            #accounts
            #( #steps )*
        }
    }
}

/// What the group fields add to a context's keys struct.
/// One manifest row for each group field: what the field is called, the
/// accounts of one group, and how few and how many groups an instruction
/// passes. The accounts are the ones the group's keys declare.
pub(super) fn schema_items(groups: &[GroupField]) -> Result<Vec<TokenStream>> {
    groups
        .iter()
        .map(|field| {
            let name = crate::names::plain(&field.name);
            let keys = field.keys_ty()?;
            let most = field.most();
            let least = match &field.count {
                GroupCount::Exactly(count) => quote! { (#count) },
                GroupCount::UpTo(_) | GroupCount::InTurn(_) => quote! { 0usize },
            };
            Ok(quote! {
                ::hopper::hopper_schema::AccountGroupDescriptor {
                    name: #name,
                    group: <#keys as ::hopper::__runtime::group::GroupKeys>::NAME,
                    accounts: <#keys as ::hopper::__runtime::group::GroupKeys>::ACCOUNTS,
                    min: (#least) as u16,
                    max: (#most) as u16,
                }
            })
        })
        .collect()
}

/// One call for each group field: every account its group fixes the
/// address of, handed on under the field's name.
pub(super) fn address_visitors(groups: &[GroupField]) -> Result<Vec<TokenStream>> {
    groups
        .iter()
        .map(|field| {
            let name = crate::names::plain(&field.name);
            let keys = field.keys_ty()?;
            Ok(quote! {
                <#keys as ::hopper::__runtime::group::GroupKeys>::fixed_addresses(
                    &mut |account, bytes| emit(#name, account, bytes),
                );
            })
        })
        .collect()
}

pub(super) struct GroupKeyItems {
    /// The fields of the keys struct, one per group field.
    pub(super) declarations: Vec<TokenStream>,
    /// The statements that write the groups' metas after the context's own.
    pub(super) metas: TokenStream,
    /// What the arrays add to `IxKeys::COUNT`.
    pub(super) count: TokenStream,
    /// `IxKeys::count`, when a `Rest` makes it depend on the keys.
    pub(super) count_fn: TokenStream,
}

pub(super) fn key_items(groups: &[GroupField], fixed: &TokenStream) -> Result<GroupKeyItems> {
    let mut declarations = Vec::with_capacity(groups.len());
    let mut writes = Vec::with_capacity(groups.len());
    let mut fixed_terms = Vec::new();
    let mut rest_terms = Vec::new();
    for field in groups {
        let name = &field.name;
        let keys_ty = field.keys_ty()?;
        let group = with_lifetime(field.group.to_token_stream(), "_").to_string();
        let each = quote! { <#keys_ty as ::hopper::__runtime::group::GroupKeys>::COUNT };
        match &field.count {
            GroupCount::Exactly(count) => {
                let doc = format!("The accounts of each `{group}`, in order.");
                declarations.push(quote! {
                    #[doc = #doc]
                    pub #name: [#keys_ty; #count]
                });
                fixed_terms.push(quote! { (#count) * #each });
            }
            GroupCount::UpTo(most) | GroupCount::InTurn(most) => {
                let doc = format!(
                    "The accounts of each `{group}` the instruction passes, in order. None, or \
                     as many as the context takes."
                );
                declarations.push(quote! {
                    #[doc = #doc]
                    pub #name: ::hopper::__runtime::group::RestKeys<#keys_ty, { #most }>
                });
                rest_terms.push(quote! { self.#name.len() * #each });
            }
        }
        writes.push(quote! {
            __hopper_at += ::hopper::__runtime::group::write_group_metas(
                self.#name.iter(),
                out.get_mut(__hopper_at..).unwrap_or(&mut []),
            );
        });
    }
    let metas = if groups.is_empty() {
        TokenStream::new()
    } else {
        quote! {
            let mut __hopper_at: usize = #fixed;
            #( #writes )*
            let _ = __hopper_at;
        }
    };
    let count_fn = if rest_terms.is_empty() {
        TokenStream::new()
    } else {
        quote! {
            #[inline]
            fn count(&self) -> usize {
                <Self as ::hopper::__runtime::ix::IxKeys>::COUNT #( + #rest_terms )*
            }
        }
    };
    Ok(GroupKeyItems {
        declarations,
        metas,
        count: quote! { #( + #fixed_terms )* },
        count_fn,
    })
}

#[cfg(test)]
mod tests {
    use super::super::{expand, expand_for_derive};
    use proc_macro2::TokenStream;
    use quote::quote;

    fn expanded(item: TokenStream) -> String {
        expand_for_derive(item)
            .expect("expands")
            .to_string()
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect()
    }

    fn refused(item: TokenStream) -> String {
        expand_for_derive(item).expect_err("refused").to_string()
    }

    fn pay_crew() -> String {
        expanded(quote! {
            #[derive(Accounts)]
            pub struct PayCrew<'info> {
                pub paymaster: Signer<'info>,
                #[account(mut)]
                pub payroll: StateMut<'info, Payroll>,
                pub watches: [Watch<'info>; 2],
                pub crew: Rest<Hand<'info>, MOST_HANDS>,
            }
        })
    }

    /// The groups are not account slots. The context still counts two
    /// accounts of its own, and says what the groups add.
    #[test]
    fn a_contexts_counts_keep_its_own_accounts_apart_from_its_groups() {
        let out = pay_crew();
        assert!(out.contains("pubconstACCOUNT_COUNT:usize=2usize;"), "{out}");
        assert!(
            out.contains(
                "pubconstGROUP_ROOM:usize=0usize\
                 +(2)*<Watch<'static>as::hopper::__runtime::group::AccountGroup<'static>>::COUNT\
                 +(MOST_HANDS)*<Hand<'static>as::hopper::__runtime::group::AccountGroup<'static>>::COUNT;"
            ),
            "{out}"
        );
        assert!(
            out.contains("pubconstACCOUNT_ROOM:usize=Self::ACCOUNT_COUNT+Self::GROUP_ROOM;"),
            "{out}"
        );
        // An array is required in full. A `Rest` may be empty.
        assert!(
            out.contains(
                "pubconstREQUIRED_ACCOUNT_COUNT:usize=(2usize)-0usize+(0usize\
                 +(2)*<Watch<'static>as::hopper::__runtime::group::AccountGroup<'static>>::COUNT);"
            ),
            "{out}"
        );
        assert!(
            out.contains("pubconst__HOPPER_GROUPS_TAKE_THE_REST:bool=true;"),
            "{out}"
        );
        assert!(
            out.contains("pubconst__HOPPER_EMBEDDABLE:bool=false;"),
            "{out}"
        );
        // No validator, accessor or schema row is written for a group.
        assert!(!out.contains("validate_watches"), "{out}");
        assert!(!out.contains("fncrew_account"), "{out}");
    }

    /// The accounts of each group field are named before anything is bound,
    /// and what is `distinct` in them is compared with what the context
    /// writes. The typed accounts then bind the context's own fields and the
    /// array, and the `Rest` binds where it stands in the bound context.
    #[test]
    fn the_groups_are_bound_into_the_typed_accounts_after_the_contexts_own() {
        let out = pay_crew();
        let after = out
            .find("let__hopper_group_accounts=ctx.remaining_accounts(__HOPPER_BASE+Self::ACCOUNT_COUNT);")
            .unwrap_or_else(|| panic!("{out}"));
        let split = out[after..]
            .find(
                "let(__hopper_group_watches,__hopper_group_accounts)=\
                 ::hopper::__runtime::group::split_groups::<Watch<'_>,{2}>(__hopper_group_accounts,)?;",
            )
            .unwrap_or_else(|| panic!("{out}"));
        let rest_accounts = out[after..]
            .find("let__hopper_group_crew=__hopper_group_accounts;")
            .unwrap_or_else(|| panic!("{out}"));
        let own = out[after..].find("paymaster:").unwrap();
        let array = out[after..]
            .find("watches:::hopper::__runtime::group::bind_exactly(__hopper_group_watches,ctx.program_id)?")
            .unwrap_or_else(|| panic!("{out}"));
        let rest = out[after..]
            .find("crew:::hopper::__runtime::group::Rest::new()")
            .unwrap_or_else(|| panic!("{out}"));
        let bound = out[after..]
            .find("letmut__hopper_bound=")
            .unwrap_or_else(|| panic!("{out}"));
        let fill = out[after..]
            .find(
                "__hopper_bound.accounts.crew.bind_in_place(__hopper_group_crew,\
                 __hopper_bound.ctx.program_id)?;",
            )
            .unwrap_or_else(|| panic!("{out}"));
        assert!(split < rest_accounts && rest_accounts < own, "{out}");
        assert!(
            own < array && array < rest && rest < bound && bound < fill,
            "{out}"
        );

        // `payroll` is the one account the context declares writable.
        for (field, group) in [("watches", "Watch"), ("crew", "Hand")] {
            assert!(
                out.contains(&format!(
                    "::hopper::__runtime::group::distinct_from_account::<{group}<'_>>(\
                     __hopper_group_{field},ctx.account(__HOPPER_BASE+1usize)?)?;"
                )),
                "{out}"
            );
        }
    }

    /// `validate()` binds each group and lets go of it, with the same
    /// comparison against the context's own accounts, and the remaining
    /// accounts start after the groups.
    #[test]
    fn validate_and_the_remaining_accounts_know_about_the_groups() {
        let out = pay_crew();
        assert!(
            out.contains(
                "Self::__hopper_validate_sited::<0>(ctx)?;\
                 {let__hopper_group_accounts=ctx.remaining_accounts(Self::ACCOUNT_COUNT);"
            ),
            "{out}"
        );
        assert!(
            out.contains(
                "::hopper::__runtime::group::bind_exactly::<Watch<'_>,{(2)}>(\
                 __hopper_group_watches,ctx.program_id,)?;"
            ),
            "{out}"
        );
        assert!(
            out.contains(
                "::hopper::__runtime::group::bind_rest::<Hand<'_>,{(MOST_HANDS)}>(\
                 __hopper_group_crew,ctx.program_id,)?;"
            ),
            "{out}"
        );
        assert!(
            out.contains(
                "::hopper::__runtime::group::distinct_from_account::<Hand<'_>>(\
                 __hopper_group_crew,ctx.account(1usize)?)?;"
            ),
            "{out}"
        );
        // Once in the bind and once in `validate`, for each of two fields.
        assert_eq!(
            out.matches("group::distinct_from_account::<").count(),
            4,
            "{out}"
        );
        assert!(
            out.contains("self.ctx.remaining_accounts_strict(PayCrew::ACCOUNT_ROOM)"),
            "{out}"
        );
        assert!(
            out.contains("self.ctx.remaining_accounts(PayCrew::ACCOUNT_ROOM)"),
            "{out}"
        );
    }

    /// An `InTurn` takes the accounts a `Rest` would and binds none of them
    /// for the handler: it counts them, and the handler takes each group.
    #[test]
    fn an_in_turn_field_counts_its_accounts_and_leaves_the_binding_to_the_handler() {
        let out = expanded(quote! {
            #[derive(Accounts)]
            pub struct PayCrew<'info> {
                pub paymaster: Signer<'info>,
                #[account(mut)]
                pub payroll: StateMut<'info, Payroll>,
                pub crew: InTurn<'info, Hand<'info>, MOST_HANDS>,
            }
        });
        assert!(
            out.contains(
                "pubconstGROUP_ROOM:usize=0usize\
                 +(MOST_HANDS)*<Hand<'static>as::hopper::__runtime::group::AccountGroup<'static>>::COUNT;"
            ),
            "{out}"
        );
        assert!(
            out.contains("pubconst__HOPPER_GROUPS_TAKE_THE_REST:bool=true;"),
            "{out}"
        );
        assert!(
            out.contains("pubconstREQUIRED_ACCOUNT_COUNT:usize=(2usize)-0usize+(0usize);"),
            "{out}"
        );
        assert!(
            out.contains(
                "crew:::hopper::__runtime::group::InTurn::bind(__hopper_group_crew,ctx.program_id)?"
            ),
            "{out}"
        );
        // Nothing is bound after the context is built, so it is not `mut`.
        assert!(out.contains("let__hopper_bound="), "{out}");
        assert!(!out.contains("bind_in_place"), "{out}");
        assert!(
            out.contains(
                "::hopper::__runtime::group::distinct_from_account::<Hand<'_>>(\
                 __hopper_group_crew,ctx.account(__HOPPER_BASE+1usize)?)?;"
            ),
            "{out}"
        );
        // `validate()` takes it to its end.
        assert!(
            out.contains(
                "letmut__hopper_turns=::hopper::__runtime::group::InTurn::<Hand<'_>,{(MOST_HANDS)}>::bind(\
                 __hopper_group_crew,ctx.program_id,)?;while__hopper_turns.next()?.is_some(){}"
            ),
            "{out}"
        );
        // The caller passes the same keys a `Rest` asks for.
        assert!(
            out.contains("pubcrew:::hopper::__runtime::group::RestKeys<HandKeys,{MOST_HANDS}>"),
            "{out}"
        );
    }

    /// The keys hold one set of group keys per group, and a `Rest` makes
    /// the number of accounts depend on the keys.
    #[test]
    fn the_keys_ask_for_each_groups_keys() {
        let out = pay_crew();
        assert!(out.contains("pubwatches:[WatchKeys;2]"), "{out}");
        assert!(
            out.contains("pubcrew:::hopper::__runtime::group::RestKeys<HandKeys,{MOST_HANDS}>"),
            "{out}"
        );
        assert!(
            out.contains(
                "constCOUNT:usize=2usize+(2)*<WatchKeysas::hopper::__runtime::group::GroupKeys>::COUNT;"
            ),
            "{out}"
        );
        assert!(
            out.contains(
                "fncount(&self)->usize{<Selfas::hopper::__runtime::ix::IxKeys>::COUNT\
                 +self.crew.len()*<HandKeysas::hopper::__runtime::group::GroupKeys>::COUNT}"
            ),
            "{out}"
        );
        assert!(
            out.contains(
                "letmut__hopper_at:usize=2usize;\
                 __hopper_at+=::hopper::__runtime::group::write_group_metas(self.watches.iter(),"
            ),
            "{out}"
        );
    }

    /// A context without groups is written as it always was.
    #[test]
    fn a_context_without_groups_gains_three_constants_and_nothing_else() {
        let out = expanded(quote! {
            #[derive(Accounts)]
            pub struct Deposit<'info> {
                pub owner: Signer<'info>,
                #[account(mut)]
                pub vault: StateMut<'info, Vault>,
                pub note: Option<UncheckedAccount<'info>>,
            }
        });
        assert!(out.contains("pubconstGROUP_ROOM:usize=0usize;"), "{out}");
        assert!(
            out.contains("pubconstACCOUNT_ROOM:usize=Self::ACCOUNT_COUNT+Self::GROUP_ROOM;"),
            "{out}"
        );
        assert!(
            out.contains("pubconst__HOPPER_GROUPS_TAKE_THE_REST:bool=false;"),
            "{out}"
        );
        assert!(out.contains("let__hopper_bound="), "{out}");
        assert!(
            out.contains("pubconstREQUIRED_ACCOUNT_COUNT:usize=(3usize)-1usize;"),
            "{out}"
        );
        assert!(
            out.contains("self.ctx.remaining_accounts_strict(3usize)"),
            "{out}"
        );
        assert!(!out.contains("__hopper_group_accounts"), "{out}");
        assert!(!out.contains("fncount(&self)"), "{out}");
        assert!(out.contains("constCOUNT:usize=3usize;"), "{out}");
    }

    /// An optional account in front of groups is always passed, since the
    /// groups are read from where the context's own accounts end.
    #[test]
    fn an_optional_account_before_groups_cannot_be_left_off_the_end() {
        let out = expanded(quote! {
            #[derive(Accounts)]
            pub struct Tip<'info> {
                pub payer: Signer<'info>,
                pub note: Option<UncheckedAccount<'info>>,
                pub crew: Rest<Hand<'info>, 3>,
            }
        });
        assert!(
            out.contains("pubconstREQUIRED_ACCOUNT_COUNT:usize=(2usize)-0usize+(0usize);"),
            "{out}"
        );
    }

    #[test]
    fn where_a_group_field_may_not_stand_is_said_with_the_fields_name() {
        let after = refused(quote! {
            #[derive(Accounts)]
            pub struct PayCrew<'info> {
                pub crew: [Hand<'info>; 2],
                pub paymaster: Signer<'info>,
            }
        });
        assert!(
            after.contains("`paymaster` is declared after the account groups in `crew`"),
            "{after}"
        );

        let rest_first = refused(quote! {
            #[derive(Accounts)]
            pub struct PayCrew<'info> {
                pub crew: Rest<Hand<'info>, 4>,
                pub watches: [Watch<'info>; 2],
            }
        });
        assert!(
            rest_first.contains(
                "`crew` takes every account the transaction has left, so `watches` cannot come \
                 after it"
            ),
            "{rest_first}"
        );

        let ruled = refused(quote! {
            #[derive(Accounts)]
            pub struct PayCrew<'info> {
                pub paymaster: Signer<'info>,
                #[account(mut)]
                pub crew: Rest<Hand<'info>, 4>,
            }
        });
        assert!(
            ruled.contains(
                "is declared on the group: put `#[account(..)]` on the fields of the struct"
            ),
            "{ruled}"
        );

        let unbounded = refused(quote! {
            #[derive(Accounts)]
            pub struct PayCrew<'info> {
                pub crew: Rest<Hand<'info>>,
            }
        });
        assert!(
            unbounded.contains(
                "names the account group and the most of it the context takes: \
                 `Rest<Berth<'info>, 6>`"
            ),
            "{unbounded}"
        );

        let turn_first = refused(quote! {
            #[derive(Accounts)]
            pub struct PayCrew<'info> {
                pub crew: InTurn<'info, Hand<'info>, 4>,
                pub late: Rest<Hand<'info>, 4>,
            }
        });
        assert!(
            turn_first.contains(
                "`crew` takes every account the transaction has left, so `late` cannot come \
                 after it"
            ),
            "{turn_first}"
        );

        let turn_unbounded = refused(quote! {
            #[derive(Accounts)]
            pub struct PayCrew<'info> {
                pub crew: InTurn<'info, Hand<'info>>,
            }
        });
        assert!(
            turn_unbounded.contains("`InTurn<'info, Berth<'info>, 6>`"),
            "{turn_unbounded}"
        );
    }

    #[test]
    fn what_a_context_with_groups_cannot_also_be_is_refused() {
        let nested = refused(quote! {
            #[derive(Accounts)]
            pub struct PayCrew<'info> {
                #[composite]
                pub office: Office<'info>,
                pub crew: Rest<Hand<'info>, 4>,
            }
        });
        assert!(
            nested.contains("a context with account groups (`crew`) does not also nest a context"),
            "{nested}"
        );

        let strict = expand(
            quote! { strict_writes },
            quote! {
                pub struct PayCrew<'info> {
                    #[account(mut)]
                    pub payroll: StateMut<'info, Payroll>,
                    pub crew: Rest<Hand<'info>, 4>,
                }
            },
        )
        .expect_err("refused")
        .to_string();
        assert!(
            strict.contains("the accounts of `crew` are not known until the transaction arrives"),
            "{strict}"
        );

        // A raw account view has no place in the typed accounts, and the
        // typed accounts are where the groups are bound.
        let raw = refused(quote! {
            #[derive(Accounts)]
            pub struct PayCrew<'info> {
                pub payroll: AccountView,
                pub crew: Rest<Hand<'info>, 4>,
            }
        });
        assert!(
            raw.contains("the groups of `crew` are bound into `ctx.accounts`"),
            "{raw}"
        );
    }

    /// A type of the program's own called `Rest`, with no arguments, is
    /// not one of these and is left to the rest of the derive.
    #[test]
    fn a_bare_type_named_rest_is_not_a_group_field() {
        let ty: syn::Type = syn::parse_quote!(Rest);
        let name: syn::Ident = syn::parse_quote!(leftover);
        assert!(super::classify(&name, &ty).unwrap().is_none());
        let ty: syn::Type = syn::parse_quote!(StateMut<'info, Rest>);
        assert!(super::classify(&name, &ty).unwrap().is_none());
        let ty: syn::Type = syn::parse_quote!(InTurn);
        assert!(super::classify(&name, &ty).unwrap().is_none());
    }
}
