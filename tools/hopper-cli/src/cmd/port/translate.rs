//! Rewrite an Anchor or Quasar program's source as a Hopper program.
//!
//! The IDL port keeps a deployed interface and leaves every handler to
//! write. This reads the source instead: the state, the account contexts
//! and the handlers are carried over, each construct rewritten to its
//! Hopper form. A construct with no mechanical form, or one that would do
//! something else once rewritten, is left as written and named in
//! `PORTING.md`, so the compiler and that list point at the same lines.
//!
//! The result is a new program with Hopper's own instruction tags and
//! account layout. A program that already has accounts on chain keeps its
//! interface with `hopper port --idl` instead.

use proc_macro2::{Delimiter, Spacing, TokenStream, TokenTree};
use quote::{format_ident, quote, ToTokens};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::visit_mut::{self, VisitMut};
use syn::{
    parse_quote, Attribute, BinOp, Expr, ExprMacro, Fields, FnArg, GenericArgument, ImplItem, Item,
    ItemEnum, ItemImpl, ItemStruct, Member, Pat, PathArguments, ReturnType, Stmt, Token, Type,
    UnOp, UseTree,
};

mod calls;
mod comments;
mod composite;
mod layout;
mod pinocchio;

use calls::{builds_cpi_context, sysvar_address, token_field, TokenField};

const CLOSE: &str = "`close` moves the lamports and zeroes the data as before, but the account keeps its owner and length, where the original gave it back to the System program. Creating the same address again in the same transaction fails";
const RELEASED: &str = "the account that receives the System transfer is released for the call: `release()` gives up the hold, so the handler can neither read nor write the account after it. Read and write its fields before the transfer, or use `lend_mut` to keep using it after the call";
const SEED_READ: &str = "a seed is read from account data each time the context binds. It works as written. A layout that stores its seeds (`#[account(seeds = [.., name: Type])]`) checks the address without the read";
const ALLOCATES: &str = "allocates, and `hopper::nostd_runtime!()` installs no allocator, so the first allocation aborts on chain. Use fixed arrays, or replace `nostd_runtime!` with an allocator of your own";

/// The most value arguments for which Hopper infers how many of a
/// handler's arguments its context takes. Past it the count is stated.
const INFERRED_ARGS: usize = 12;

/// What `#[account]` generates on a layout. An item of the same name in
/// the program's own `impl` collides with it.
const GENERATED: &[&str] = &[
    "new",
    "set_inner",
    "from_fields",
    "set_fields",
    "BODY_SIZE",
    "LEN",
    "DISC",
    "VERSION",
    "LAYOUT_ID",
    "INIT_SPACE",
];

/// `std` modules `core` has under the same name.
const CORE: &[&str] = &[
    "any",
    "array",
    "borrow",
    "cell",
    "char",
    "clone",
    "cmp",
    "convert",
    "default",
    "fmt",
    "hash",
    "hint",
    "iter",
    "marker",
    "mem",
    "num",
    "ops",
    "option",
    "primitive",
    "ptr",
    "result",
    "slice",
    "str",
    "time",
    "u8",
    "u16",
    "u32",
    "u64",
    "u128",
    "i8",
    "i16",
    "i32",
    "i64",
    "i128",
    "usize",
    "isize",
];

/// What became of Anchor's `ctx.remaining_accounts`.
const REMAINING: &str = "`ctx.remaining_accounts` became `ctx.remaining_accounts_raw()`, the accounts after the context as the original took them, none refused. Each is Hopper's `AccountView`, whose fields are methods: `is_signer()`, `is_writable()`, `executable()`, `address()` and `read_owner()`. The slice borrows the bound context, so the handler cannot write an account of the context while it still reads the slice: read what it needs from the slice first. An account the context holds in place cannot be borrowed again through the slice either: Hopper refuses that borrow with `AccountBorrowFailed`. `ctx.remaining_accounts()` also refuses an account passed twice or one the context declares, where the program never takes one twice";

/// Methods that only read the bound context.
const READS: &[&str] = &[
    "get",
    "key",
    "address",
    "as_account",
    "lamports",
    "load",
    "program_id",
    "remaining_accounts",
    "remaining_accounts_raw",
    "bumps",
    "to_le_bytes",
    "clone",
    "len",
    "iter",
    "is_empty",
    "as_ref",
    "as_array",
    "data_len",
    "owned_by",
    "read_owner",
    "is_signer",
    "is_writable",
    "executable",
    "is_data_empty",
    "try_borrow",
    "instruction_data",
    "account",
];

// ---------------------------------------------------------------------
// Field shapes

/// How a layout field reads once Hopper's `#[account]` has lowered it.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    /// An integer wider than a byte, or a `bool`: a wire value, read with
    /// `.get()` and written with `.set(..)`.
    Wire,
    /// One byte, by value.
    Byte,
    /// An address, or an array of bytes or addresses, by reference.
    Borrowed,
    /// A pod struct of the crate, or an array of wire values or of pod
    /// structs, by reference: held in place, its wire values read with
    /// `.get()`.
    Pod,
    /// A shape a fixed layout does not take.
    Other,
}

/// How a field of an event over borrowed text is logged.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Logged {
    /// An integer, a `bool`, an address or a byte array, by value.
    Fixed,
    /// A `String`, borrowed as `&str`: a 4-byte length, then its bytes.
    Text,
    /// A `Vec<u8>`, borrowed as `&[u8]`: a 4-byte length, then its bytes.
    Bytes,
}

fn kind(ty: &Type) -> Kind {
    match ty {
        Type::Path(p) if p.qself.is_none() => {
            let Some(last) = p.path.segments.last() else {
                return Kind::Other;
            };
            let plain = p.path.segments.len() == 1 && last.arguments.is_empty();
            match last.ident.to_string().as_str() {
                "u16" | "u32" | "u64" | "u128" | "i16" | "i32" | "i64" | "i128" | "bool"
                    if plain =>
                {
                    Kind::Wire
                }
                "u8" | "i8" if plain => Kind::Byte,
                "Pubkey" | "Address" if last.arguments.is_empty() => Kind::Borrowed,
                _ => Kind::Other,
            }
        }
        Type::Array(array) if matches!(kind(&array.elem), Kind::Byte | Kind::Borrowed) => {
            Kind::Borrowed
        }
        _ => Kind::Other,
    }
}

fn integer(ty: &Type) -> bool {
    kind(ty) == Kind::Wire && last_ident(ty).as_deref() != Some("bool")
}

/// The bytes Anchor gives a field, when the field has a fixed size.
fn anchor_size(ty: &Type) -> Option<u128> {
    match ty {
        Type::Array(array) => {
            let Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Int(len),
                ..
            }) = &array.len
            else {
                return None;
            };
            anchor_size(&array.elem)?.checked_mul(len.base10_parse().ok()?)
        }
        _ if kind(ty) == Kind::Other => None,
        _ => Some(match last_ident(ty)?.as_str() {
            "u8" | "i8" | "bool" => 1,
            "u16" | "i16" => 2,
            "u32" | "i32" => 4,
            "u64" | "i64" => 8,
            "u128" | "i128" => 16,
            "Pubkey" | "Address" => 32,
            _ => return None,
        }),
    }
}

/// The value of a sum of integer literals.
fn evaluate(expr: &Expr) -> Option<u128> {
    match expr {
        Expr::Lit(syn::ExprLit {
            lit: syn::Lit::Int(int),
            ..
        }) => int.base10_parse().ok(),
        Expr::Paren(p) => evaluate(&p.expr),
        Expr::Binary(b) => {
            let (left, right) = (evaluate(&b.left)?, evaluate(&b.right)?);
            match b.op {
                BinOp::Add(_) => left.checked_add(right),
                BinOp::Sub(_) => left.checked_sub(right),
                BinOp::Mul(_) => left.checked_mul(right),
                _ => None,
            }
        }
        _ => None,
    }
}

/// The wire type Hopper lowers a native field to.
fn wire(ty: &Type) -> Option<Type> {
    if kind(ty) != Kind::Wire {
        return None;
    }
    let name = match last_ident(ty)?.as_str() {
        "u16" => "WireU16",
        "u32" => "WireU32",
        "u64" => "WireU64",
        "u128" => "WireU128",
        "i16" => "WireI16",
        "i32" => "WireI32",
        "i64" => "WireI64",
        "i128" => "WireI128",
        "bool" => "WireBool",
        _ => return None,
    };
    let name = format_ident!("{name}");
    Some(parse_quote!(#name))
}

/// Anchor's `#[zero_copy]` structs that are not accounts, by name, with
/// each field's type as written.
type Pods = BTreeMap<String, Vec<(String, Type)>>;

/// How a field reads, knowing the crate's pod structs: one Hopper holds in
/// place once its wire values are lowered is `Kind::Pod`.
fn shape(ty: &Type, pods: &Pods) -> Kind {
    match kind(ty) {
        Kind::Other if in_place(ty, pods) => Kind::Pod,
        found => found,
    }
}

/// A pod struct of the crate, or an array of anything a fixed layout
/// takes.
fn in_place(ty: &Type, pods: &Pods) -> bool {
    match ty {
        Type::Array(array) => kind(&array.elem) != Kind::Other || in_place(&array.elem, pods),
        Type::Paren(p) => in_place(&p.elem, pods),
        _ => pod_name(ty, pods).is_some(),
    }
}

/// The pod struct of the crate `ty` names.
fn pod_name(ty: &Type, pods: &Pods) -> Option<String> {
    let Type::Path(p) = ty else { return None };
    let last = p.path.segments.last()?;
    if p.qself.is_some() || !last.arguments.is_empty() {
        return None;
    }
    let name = last.ident.to_string();
    pods.contains_key(&name).then_some(name)
}

/// The type with each integer wider than a byte, and each `bool`, lowered
/// to its wire type, in arrays too. None when nothing lowers.
fn wire_deep(ty: &Type) -> Option<Type> {
    if let Some(wire) = wire(ty) {
        return Some(wire);
    }
    let Type::Array(array) = ty else { return None };
    let mut lowered = array.clone();
    lowered.elem = Box::new(wire_deep(&array.elem)?);
    Some(Type::Array(lowered))
}

/// `value`, given where a field declared `ty` became wire values: `.into()`
/// on a number or a `bool`, on each element of an array literal or a
/// repeat, and `.map(..)` on any other array. A value that took its type
/// from where it went, such as `x.into()`, is given the field's native
/// type first. In a constant, where neither conversion runs, each wire
/// value is built with its `const fn new`. None when `ty` holds no wire
/// value, when `value` is `Default::default()`, which gives the wire value
/// as it is, and for an array a constant cannot convert.
fn into_wire(value: &Expr, ty: &Type, constant: bool) -> Option<Expr> {
    if defaulted(value) {
        return None;
    }
    if let Some(wire) = wire(ty) {
        if constant {
            return Some(parse_quote!(#wire::new(#value)));
        }
        if inferred(value) {
            return Some(parse_quote!({ let value: #ty = #value; value.into() }));
        }
        let given = operand(value);
        return Some(parse_quote!(#given.into()));
    }
    let Type::Array(array) = ty else { return None };
    wire_deep(&array.elem)?;
    Some(match value {
        Expr::Repeat(repeat) => {
            let mut repeat = repeat.clone();
            *repeat.expr = into_wire(&repeat.expr, &array.elem, constant)?;
            Expr::Repeat(repeat)
        }
        Expr::Array(list) => {
            let mut list = list.clone();
            for element in &mut list.elems {
                *element = into_wire(element, &array.elem, constant)?;
            }
            Expr::Array(list)
        }
        _ if constant => return None,
        other => {
            fn each(ty: &Type) -> Expr {
                match ty {
                    Type::Array(array) => {
                        let inner = each(&array.elem);
                        parse_quote!(|v| v.map(#inner))
                    }
                    _ => parse_quote!(Into::into),
                }
            }
            let each = each(&array.elem);
            if inferred(other) {
                parse_quote!({ let value: #ty = #other; value.map(#each) })
            } else {
                let given = operand(other);
                parse_quote!(#given.map(#each))
            }
        }
    })
}

/// `Default::default()`, which takes its type from where it goes: in a
/// field that became a wire value it gives the wire value's default, zero,
/// as the native default was.
fn defaulted(value: &Expr) -> bool {
    let Expr::Call(call) = peeled(value) else {
        return false;
    };
    let Expr::Path(path) = call.func.as_ref() else {
        return false;
    };
    let names: Vec<String> = path
        .path
        .segments
        .iter()
        .map(|s| s.ident.to_string())
        .collect();
    call.args.is_empty()
        && path.qself.is_none()
        && matches!(
            names
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .as_slice(),
            ["Default", "default"] | ["core" | "std", "default", "Default", "default"]
        )
}

/// An expression whose type comes from where it goes, such as `x.into()`,
/// `x.try_into()?`, `s.parse().unwrap()` or `From::from(x)`: a `.into()` on
/// it would leave the type unknown.
fn inferred(value: &Expr) -> bool {
    match value {
        Expr::Paren(p) => inferred(&p.expr),
        Expr::Try(tried) => inferred(&tried.expr),
        Expr::MethodCall(call) => match call.method.to_string().as_str() {
            "into" | "try_into" | "parse" | "sum" | "product" | "collect" | "default" => true,
            "unwrap" | "expect" | "unwrap_or_default" | "unwrap_or" | "unwrap_or_else"
            | "map_err" | "ok_or" | "ok_or_else" => inferred(&call.receiver),
            _ => false,
        },
        Expr::Call(call) => {
            let Expr::Path(path) = call.func.as_ref() else {
                return false;
            };
            let names: Vec<String> = path
                .path
                .segments
                .iter()
                .map(|s| s.ident.to_string())
                .collect();
            matches!(
                names
                    .iter()
                    .rev()
                    .take(2)
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .as_slice(),
                ["into", "Into"]
                    | ["try_into", "TryInto"]
                    | ["from", "From"]
                    | ["try_from", "TryFrom"]
                    | ["default", "Default"]
            )
        }
        _ => false,
    }
}

/// The bytes a field takes, pod structs and arrays of them included, when
/// every length is a number or a constant of the crate. Anchor's
/// `#[zero_copy]` derives `bytemuck::Pod`, which refuses padding, so a pod
/// struct takes the sum of its fields.
fn pod_size(
    ty: &Type,
    pods: &Pods,
    consts: &BTreeMap<String, Option<u128>>,
    depth: u8,
) -> Option<u128> {
    if depth > 16 {
        return None;
    }
    if let Type::Array(array) = ty {
        let len = const_value(&array.len, consts)?;
        return pod_size(&array.elem, pods, consts, depth + 1)?.checked_mul(len);
    }
    if let Some(name) = pod_name(ty, pods) {
        return pods
            .get(&name)?
            .iter()
            .map(|(_, field)| pod_size(field, pods, consts, depth + 1))
            .try_fold(0u128, |sum, size| sum.checked_add(size?));
    }
    anchor_size(ty)
}

// ---------------------------------------------------------------------
// What the first pass learns

/// One part of a Quasar `#[seeds(..)]` recipe.
#[derive(Clone)]
enum Part {
    Fixed(TokenStream),
    Named { name: String, integer: bool },
}

/// A field a fixed layout does not take that a Hopper account holds in its
/// tail, after the fixed fields: a `String` or a `Vec` the original bounded
/// with `#[max_len(..)]`.
#[derive(Clone)]
enum Tail {
    /// A string of at most this many bytes.
    Text(u128),
    /// A vector of at most this many elements of the type.
    List(Box<Type>, u128),
}

impl Tail {
    /// The most bytes the field takes in the tail: a 2-byte length, then
    /// the bytes or the elements.
    fn bytes(&self) -> u128 {
        match self {
            Tail::Text(capacity) => 2 + capacity,
            Tail::List(element, capacity) => {
                2 + capacity.saturating_mul(element_size(element).unwrap_or(0))
            }
        }
    }
}

/// A layout the crate declares.
#[derive(Clone, Default)]
struct Layout {
    /// Every field, in declaration order, and how it reads.
    fields: Vec<(String, Kind)>,
    /// The field a context reads the bump from.
    bump: Option<String>,
    /// Quasar `owner = X`: the layout of another program's account.
    owner: Option<TokenStream>,
    /// The bytes Anchor gave the fields, when every field has a fixed
    /// size.
    size: Option<u128>,
    /// Every field a fixed layout does not take, in order, with the bound
    /// its `#[max_len(..)]` gave it.
    bounded: Vec<(String, Type, Option<Expr>)>,
    /// Where those fields go when each is a bounded string or a bounded
    /// vector of fixed elements: the account's tail, in this order. Empty
    /// for a fixed layout, and for one with a field Hopper holds neither
    /// way.
    tail: Vec<(String, Tail)>,
    /// Every field's type as written, in declaration order.
    types: Vec<(String, Type)>,
}

impl Layout {
    fn kind(&self, field: &str) -> Option<Kind> {
        self.fields
            .iter()
            .find(|(name, _)| name == field)
            .map(|(_, kind)| *kind)
    }

    fn tail(&self, field: &str) -> Option<&Tail> {
        self.tail
            .iter()
            .find(|(name, _)| name == field)
            .map(|(_, tail)| tail)
    }

    /// A layout with a tail, which a context holds as `Account<'info, T>`:
    /// its fixed fields read through `get()?` and its tail through the
    /// methods Hopper's `#[account]` generates.
    fn dynamic(&self) -> bool {
        !self.tail.is_empty()
    }

    /// A fixed field of a layout with a tail.
    fn fixed(&self, field: &str) -> bool {
        self.dynamic() && self.tail(field).is_none() && self.kind(field).is_some()
    }
}

/// The bytes a vector element takes in a Hopper tail, for an element type a
/// tail vector holds: integers but `i8`, `bool`, addresses, and byte arrays
/// of at most 32 bytes.
fn element_size(ty: &Type) -> Option<u128> {
    if let Type::Array(array) = ty {
        let Expr::Lit(syn::ExprLit {
            lit: syn::Lit::Int(len),
            ..
        }) = &array.len
        else {
            return None;
        };
        let len: u128 = len.base10_parse().ok()?;
        let bytes =
            matches!(&*array.elem, Type::Path(p) if p.qself.is_none() && p.path.is_ident("u8"));
        return (bytes && (1..=32).contains(&len)).then_some(len);
    }
    let Type::Path(p) = ty else { return None };
    let last = p.path.segments.last()?;
    if p.qself.is_some() || !last.arguments.is_empty() {
        return None;
    }
    let plain = p.path.segments.len() == 1;
    Some(match last.ident.to_string().as_str() {
        "u8" | "bool" if plain => 1,
        "u16" | "i16" if plain => 2,
        "u32" | "i32" if plain => 4,
        "u64" | "i64" if plain => 8,
        "u128" | "i128" if plain => 16,
        "Pubkey" | "Address" => 32,
        _ => return None,
    })
}

/// The tail field a bounded `String` or `Vec<T>` becomes.
fn tail_of(ty: &Type, capacity: u128) -> Option<Tail> {
    if is_string(ty) {
        return Some(Tail::Text(capacity));
    }
    let Type::Path(p) = ty else { return None };
    let last = p.path.segments.last()?;
    let vec = last.ident == "Vec"
        && p.qself.is_none()
        && matches!(
            p.path
                .segments
                .iter()
                .map(|s| s.ident.to_string())
                .collect::<Vec<_>>()
                .as_slice(),
            [_] | [_, _, _]
        );
    match type_args(ty).as_slice() {
        [element] if vec && element_size(element).is_some() => {
            Some(Tail::List(Box::new((*element).clone()), capacity))
        }
        _ => None,
    }
}

/// The value of a `#[max_len(..)]` bound: integers and the crate's
/// constants, which a tail field takes as a number.
fn capacity(bound: &Expr, consts: &BTreeMap<String, Option<u128>>) -> Option<u128> {
    // A Hopper tail writes each length in two bytes.
    const_value(bound, consts).filter(|capacity| (1..=u128::from(u16::MAX)).contains(capacity))
}

/// The value of a sum of integers and the crate's constants.
fn const_value(expr: &Expr, consts: &BTreeMap<String, Option<u128>>) -> Option<u128> {
    match expr {
        Expr::Path(p) if p.qself.is_none() => {
            *consts.get(&p.path.segments.last()?.ident.to_string())?
        }
        Expr::Paren(p) => const_value(&p.expr, consts),
        Expr::Cast(c) => const_value(&c.expr, consts),
        Expr::Binary(b) => {
            let (left, right) = (
                const_value(&b.left, consts)?,
                const_value(&b.right, consts)?,
            );
            match b.op {
                BinOp::Add(_) => left.checked_add(right),
                BinOp::Sub(_) => left.checked_sub(right),
                BinOp::Mul(_) => left.checked_mul(right),
                _ => None,
            }
        }
        other => evaluate(other),
    }
}

/// The Borsh structs whose every field has a fixed form, which become pod
/// structs. Borsh writes each field's bytes in order, with no length and
/// no padding: the bytes a `#[hopper::pod]` struct of wire fields holds.
/// Repeated until none moves, since one may hold another.
fn promote_borsh(facts: &mut Facts) {
    loop {
        let ready: Vec<String> = facts
            .borsh
            .iter()
            .filter(|(name, _)| {
                !facts.borsh_twice.contains(*name)
                    && !facts.pods.contains_key(*name)
                    && !facts.states.contains_key(*name)
            })
            .filter(|(_, fields)| {
                fields
                    .iter()
                    .all(|(_, ty)| shape(ty, &facts.pods) != Kind::Other)
            })
            .map(|(name, _)| name.clone())
            .collect();
        if ready.is_empty() {
            return;
        }
        for name in ready {
            let fields = facts.borsh[&name].clone();
            facts.pods.insert(name.clone(), fields);
            facts.borsh_pods.insert(name);
        }
    }
}

/// Each layout's fields that hold a pod struct or an array of wire values,
/// once every pod struct is known: read in place, not in the tail. And
/// each layout's size, pod structs and constant lengths counted.
fn in_place_fields(facts: &mut Facts) {
    let Facts {
        states,
        pods,
        consts,
        ..
    } = facts;
    for layout in states.values_mut() {
        if layout.owner.is_some() {
            continue;
        }
        for (name, kind) in &mut layout.fields {
            let ty = layout
                .types
                .iter()
                .find(|(field, _)| field == name)
                .map(|(_, ty)| ty);
            if *kind == Kind::Other && ty.is_some_and(|ty| in_place(ty, pods)) {
                *kind = Kind::Pod;
            }
        }
        let fields = &layout.fields;
        layout.bounded.retain(|(name, ..)| {
            fields
                .iter()
                .any(|(field, kind)| field == name && *kind == Kind::Other)
        });
        layout.size = layout
            .types
            .iter()
            .map(|(_, ty)| pod_size(ty, pods, consts, 0))
            .try_fold(0u128, |sum, size| sum.checked_add(size?));
    }
}

/// Each layout's tail, once every constant is known.
fn tails(facts: &mut Facts) {
    for layout in facts.states.values_mut() {
        if layout.owner.is_some() {
            continue;
        }
        let tail: Option<Vec<(String, Tail)>> = layout
            .bounded
            .iter()
            .map(|(name, ty, bound)| {
                let capacity = capacity(bound.as_ref()?, &facts.consts)?;
                Some((name.clone(), tail_of(ty, capacity)?))
            })
            .collect();
        layout.tail = tail.unwrap_or_default();
    }
}

/// An account a context holds through a layout this crate declares.
#[derive(Clone)]
struct Held {
    layout: String,
    /// The type as the original wrote it, without generic arguments.
    path: Type,
}

/// A `#[derive(Accounts)]` struct.
#[derive(Clone, Default)]
struct Context {
    /// The struct's name.
    name: String,
    /// Every field, in order.
    names: Vec<String>,
    held: BTreeMap<String, Held>,
    created: BTreeSet<String>,
    /// Fields whose address the context checks against seeds.
    seeded: BTreeSet<String>,
    /// `bump = arg` on an account created here: the field and the
    /// argument. The original refused an argument other than the
    /// canonical bump.
    bump_args: Vec<(String, String)>,
    /// The token programs, token accounts and mints, by field.
    tokens: BTreeMap<String, TokenField>,
    /// Sysvar accounts, by field, and the sysvar each is.
    sysvars: BTreeMap<String, String>,
    /// Fields that are the System program.
    systems: BTreeSet<String>,
    /// Quasar seed types, and the field whose address each derives.
    pdas: BTreeMap<String, String>,
    /// Fields Hopper's bound context signs for, with `sign_as_<field>`.
    signs: BTreeSet<String>,
    /// Held fields the context holds for writing.
    exclusive: BTreeSet<String>,
    /// How many instruction arguments the context declares.
    args: usize,
    /// Their names, in order. Anchor hands a context the handler's first
    /// arguments by place; Hopper checks that the names agree.
    arg_names: Vec<String>,
    /// Those that are a struct the context reads in place, `&T`, and `T`.
    arg_structs: BTreeMap<String, String>,
    /// One of them is borrowed, as a `String` the port passes as `&str`
    /// is. Hopper binds such a context only for a handler that states how
    /// many arguments it hands the context, with `ctx_args`.
    borrowed: bool,
    /// `Option<..>` fields, each with what it holds when that is a token
    /// program, a token account or a mint. Kept out of `tokens`, which
    /// names the accounts an `init` can use.
    optional: BTreeMap<String, Option<TokenField>>,
    /// The fields among `created` that `init_if_needed` creates.
    if_needed: BTreeSet<String>,
    /// Quasar's `Remaining<W>`, the accounts after the context, which
    /// Hopper reads with `ctx.remaining_accounts()`: the field, the
    /// wrapper each account was checked as, and whether each had to be
    /// writable. Not among `names`: the port drops the field.
    remaining: Option<(String, Option<String>, bool)>,
    /// Held fields that arrive zeroed (`zero`), which the context holds
    /// as `Account<'info, T>` and the handler writes the header of.
    zero: BTreeSet<String>,
    /// The context keeps no account and the original gave it no lifetime.
    /// The port gives it none either: a lifetime it never used would not
    /// compile.
    empty: bool,
    /// Held fields some function reads through Anchor's `load_init()`,
    /// and the ones it reads through `load_mut()`.
    load_init: BTreeSet<String>,
    load_mut: BTreeSet<String>,
    /// Held fields without `mut` that a function writes through
    /// `load_mut()` or `load_init()`, which the context holds for writing.
    loaded_mut: BTreeSet<String>,
    /// Fields Anchor read as the account's `AccountInfo`: `Signer`,
    /// `UncheckedAccount`, `AccountInfo`, `SystemAccount`, `Program` and
    /// `Interface`. Hopper's deref to its `AccountView`, whose fields are
    /// methods. Quasar's wrappers of those names read the account itself
    /// too.
    infos: BTreeSet<String>,
    /// `Option<..>` fields of one of those types: where the account is
    /// there, the name it is bound to is one.
    optional_infos: BTreeSet<String>,
}

#[derive(Default)]
struct Facts {
    /// The crate is a Quasar program.
    quasar: bool,
    /// The first segment of every `use` in the crate.
    roots: BTreeSet<String>,
    /// The crate has a `#[program]` module.
    program: bool,
    /// Modules the crate declares, by name.
    modules: BTreeSet<String>,
    states: BTreeMap<String, Layout>,
    /// Layout names declared more than once.
    twice: BTreeSet<String>,
    contexts: BTreeMap<String, Context>,
    /// Context names declared more than once, in different modules or
    /// under different `cfg`s. Their facts are those of one of them.
    contexts_twice: BTreeSet<String>,
    /// Quasar `#[seeds(..)]` recipes, by the struct that carries them.
    recipes: BTreeMap<String, Vec<Part>>,
    /// Quasar `#[derive(InstructionData)]` structs and their fields.
    arguments: BTreeMap<String, Vec<(syn::Ident, Type)>>,
    events: BTreeMap<String, Vec<(String, Kind)>>,
    /// Events with a `String` or a `Vec<u8>`, which the port writes over
    /// borrowed text: each field, how it is logged, and its type.
    borrowed_events: BTreeMap<String, Vec<(String, Logged, Type)>>,
    /// The events `emit_cpi!` sends, by name.
    sent_events: BTreeSet<String>,
    /// `(type, method)` for every method the crate's own impls define.
    methods: BTreeSet<(String, String)>,
    /// `(context, method)` for the methods of a context's impl that move
    /// to the bound context, which signs and holds the bumps, with the
    /// place of the `<Context>Bumps` parameter they no longer take.
    bound: BTreeMap<(String, String), Option<usize>>,
    /// Anchor helpers on a context that build a `CpiContext`:
    /// `(context, method)` and what they return.
    cpi_helpers: BTreeMap<(String, String), Expr>,
    /// Anchor's `impl From<&mut C<'info>> for CpiContext<.., S<'info>>`,
    /// which `ctx.accounts.into()` calls: `(C, S)` and the `CpiContext`
    /// it builds, with `self` for the accounts.
    cpi_froms: BTreeMap<(String, String), Expr>,
    /// Names a `use` binds to SPL Token's `AuthorityType`.
    authority_types: BTreeSet<String>,
    /// Enums with no data that Anchor serialized, which become
    /// `#[hopper::unit_enum]`s.
    unit_enums: BTreeSet<String>,
    /// `(type, name)` of each constant an inherent impl declares as a sum
    /// of integers, and its value.
    impl_consts: BTreeMap<(String, String), u128>,
    /// Names a `use` brings in from Anchor's token and System modules,
    /// and the module.
    imported: BTreeMap<String, String>,
    /// Quasar's `mul_div_floor` and `mul_div_ceil`, as imported, and
    /// Hopper's function for each.
    math: BTreeMap<String, &'static str>,
    /// Constants the crate declares as a sum of integers, by name: None
    /// for a name two declare with different values.
    consts: BTreeMap<String, Option<u128>>,
    /// The module each layout is declared in, from the crate root.
    modules_of: BTreeMap<String, Vec<String>>,
    /// Anchor's `#[zero_copy]` structs that are not accounts, and the
    /// Borsh structs among `borsh_pods`.
    pods: Pods,
    /// Structs Anchor serialized with Borsh, with named fields and no
    /// generics, and each field's type as written.
    borsh: Pods,
    /// Of those, the names declared more than once.
    borsh_twice: BTreeSet<String>,
    /// The ones that became pod structs: every field has a fixed form.
    borsh_pods: BTreeSet<String>,
    /// The types a `#[program]` handler takes an argument of, by the last
    /// segment of the path.
    handler_args: BTreeSet<String>,
    /// `(struct, field)` for each field Anchor's `#[accessor(Pubkey)]` read
    /// and wrote as an address through `get_<field>()` and
    /// `set_<field>(..)`, which the port declares as `Address`.
    accessors: BTreeSet<(String, String)>,
    /// Functions given `&Context<T>` that write an account through Anchor's
    /// `load_mut()` or `load_init()`, which take the bound context mutably.
    mut_helpers: BTreeSet<String>,
    /// The names of the functions the crate declares at any depth, which
    /// may shadow one Anchor's prelude brings in.
    functions: BTreeSet<String>,
    /// The names of the structs, enums, traits and type aliases the crate
    /// declares at any depth.
    types: BTreeSet<String>,
    /// The crate implements `TryFrom` or `TryInto` itself, so a `?` on a
    /// conversion may carry an error of its own.
    converts: bool,
    /// Functions that take Anchor's `AccountLoader` of a layout held in
    /// place, by name: whether they are methods, called as `x.f(..)`, and
    /// for each such parameter its place among the call's arguments and
    /// whether the function writes the layout.
    loader_helpers: BTreeMap<String, (bool, Vec<(usize, bool)>)>,
}

impl Facts {
    /// The type a layout's or a pod struct's field was declared with.
    fn field_type(&self, owner: &str, field: &str) -> Option<&Type> {
        let fields = match self.states.get(owner) {
            Some(layout) => &layout.types,
            None => self.pods.get(owner)?,
        };
        fields
            .iter()
            .find(|(name, _)| name == field)
            .map(|(_, ty)| ty)
    }

    /// How a layout's or a pod struct's field reads.
    fn field_kind(&self, owner: &str, field: &str) -> Option<Kind> {
        match self.states.get(owner) {
            Some(layout) => layout.kind(field),
            None => Some(shape(self.field_type(owner, field)?, &self.pods)),
        }
    }
}

/// The lines of `PORTING.md`, and the features the port turns on.
#[derive(Default)]
struct Notes {
    lines: Vec<String>,
    // Only the current file's unmet checks. Other notes describe valid
    // translations and should never prevent the port from building.
    required: BTreeSet<String>,
    features: BTreeSet<&'static str>,
    /// The layouts whose tail methods the file being rewritten calls, which
    /// it needs the trait for.
    tails: BTreeSet<String>,
    /// The layouts whose tail type, `<Layout>Tail`, the file names.
    tail_types: BTreeSet<String>,
}

impl Notes {
    fn emit_required(&mut self, file: &mut syn::File) -> usize {
        let count = self.required.len();
        for reason in std::mem::take(&mut self.required) {
            file.items
                .push(parse_quote!(::core::compile_error!(#reason);));
        }
        count
    }

    fn require_assignment(&mut self, place: &str) {
        self.require(place, "Check writability, ownership and permission to change the owner before calling `assign`. End every borrow of the old owner. Hopper leaves the call for review.");
    }

    fn require(&mut self, place: &str, reason: impl AsRef<str>) {
        let reason = reason.as_ref();
        self.add(place, format!("Build blocked. {reason}"));
        self.required
            .insert(format!("hopper port: {place} — {reason}"));
    }

    fn add(&mut self, place: &str, what: impl AsRef<str>) {
        let line = format!("- `{place}`: {}", what.as_ref());
        if !self.lines.contains(&line) {
            self.lines.push(line);
        }
    }
}

// ---------------------------------------------------------------------
// Small helpers

fn last_segment(attr: &Attribute) -> String {
    attr.path()
        .segments
        .last()
        .map(|s| s.ident.to_string())
        .unwrap_or_default()
}

fn has_attr(attrs: &[Attribute], name: &str) -> bool {
    attrs.iter().any(|a| last_segment(a) == name)
}

/// The names a `#[derive(..)]` lists, by their last segment.
fn derived(attrs: &[Attribute]) -> Vec<String> {
    attrs
        .iter()
        .filter(|a| a.path().is_ident("derive"))
        .filter_map(|a| {
            a.parse_args_with(Punctuated::<syn::Path, Token![,]>::parse_terminated)
                .ok()
        })
        .flatten()
        .filter_map(|p| p.segments.last().map(|s| s.ident.to_string()))
        .collect()
}

fn derives(attrs: &[Attribute], name: &str) -> bool {
    derived(attrs).iter().any(|d| d == name)
}

/// Removes the named derives, and a derive left with none.
fn strip_derives(attrs: &mut Vec<Attribute>, names: &[&str]) {
    let mut kept = Vec::new();
    for attr in attrs.drain(..) {
        if !attr.path().is_ident("derive") {
            kept.push(attr);
            continue;
        }
        let Ok(list) = attr.parse_args_with(Punctuated::<syn::Path, Token![,]>::parse_terminated)
        else {
            kept.push(attr);
            continue;
        };
        let left: Vec<syn::Path> = list
            .into_iter()
            .filter(|p| {
                !p.segments
                    .last()
                    .is_some_and(|s| names.contains(&s.ident.to_string().as_str()))
            })
            .collect();
        if !left.is_empty() {
            kept.push(parse_quote!(#[derive(#(#left),*)]));
        }
    }
    *attrs = kept;
}

fn last_ident(ty: &Type) -> Option<String> {
    match ty {
        Type::Path(p) => p.path.segments.last().map(|s| s.ident.to_string()),
        _ => None,
    }
}

/// The standard library's `String`, which `hopper::prelude` shadows with
/// a bounded string of its own.
fn is_string(ty: &Type) -> bool {
    let Type::Path(p) = ty else { return false };
    let names: Vec<String> = p
        .path
        .segments
        .iter()
        .map(|s| s.ident.to_string())
        .collect();
    p.qself.is_none()
        && p.path.segments.iter().all(|s| s.arguments.is_empty())
        && matches!(
            names
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .as_slice(),
            ["String"] | ["std" | "alloc", "string", "String"]
        )
}

/// The arguments of `#[instruction(name: Type, ..)]`, or None when the list
/// is not in that form.
fn instruction_args(tokens: TokenStream) -> Option<Vec<(syn::Ident, Type)>> {
    fn argument(input: syn::parse::ParseStream<'_>) -> syn::Result<(syn::Ident, Type)> {
        let name: syn::Ident = input.parse()?;
        input.parse::<Token![:]>()?;
        Ok((name, input.parse()?))
    }
    let parser = |input: syn::parse::ParseStream<'_>| {
        Punctuated::<(syn::Ident, Type), Token![,]>::parse_terminated_with(input, argument)
    };
    let args = syn::parse::Parser::parse2(parser, tokens).ok()?;
    Some(args.into_iter().collect())
}

/// `Option<String>`, which a handler takes as `&str`, empty for `None`.
fn is_optional_string(ty: &Type) -> bool {
    last_ident(ty).as_deref() == Some("Option")
        && type_args(ty).first().is_some_and(|inner| is_string(inner))
}

/// `Vec<u8>`.
fn is_byte_vec(ty: &Type) -> bool {
    last_ident(ty).as_deref() == Some("Vec")
        && matches!(type_args(ty).as_slice(), [inner] if last_ident(inner).as_deref() == Some("u8"))
}

/// A unit enum the program declares, which Hopper takes as its byte.
fn is_unit_enum(ty: &Type, facts: &Facts) -> bool {
    last_ident(ty).is_some_and(|name| facts.unit_enums.contains(&name)) && type_args(ty).is_empty()
}

/// The bound of Quasar's string argument, zeropod's `ArrayString<N>`.
fn array_string(ty: &Type) -> Option<Expr> {
    let Type::Path(p) = ty else { return None };
    let last = p.path.segments.last()?;
    if p.qself.is_some() || last.ident != "ArrayString" {
        return None;
    }
    let PathArguments::AngleBracketed(args) = &last.arguments else {
        return None;
    };
    match args.args.iter().collect::<Vec<_>>().as_slice() {
        [GenericArgument::Const(bound)] => Some(bound.clone()),
        // A constant's name parses as a type.
        [GenericArgument::Type(Type::Path(bound))] if bound.qself.is_none() => {
            let path = &bound.path;
            Some(parse_quote!(#path))
        }
        _ => None,
    }
}

/// A struct of the crate a handler takes by value that Hopper reads in
/// place, as `&T`: a pod struct, or a layout of fixed fields. Its name.
fn argument_struct(ty: &Type, facts: &Facts) -> Option<String> {
    if facts.quasar {
        return None;
    }
    let Type::Path(p) = ty else { return None };
    let last = p.path.segments.last()?;
    if p.qself.is_some() || !last.arguments.is_empty() {
        return None;
    }
    let name = last.ident.to_string();
    if !facts.handler_args.contains(&name) {
        return None;
    }
    let fixed = facts.states.get(&name).is_some_and(|layout| {
        layout.owner.is_none()
            && !layout.dynamic()
            && !facts.twice.contains(&name)
            && !layout.fields.is_empty()
            && layout.fields.iter().all(|(_, kind)| *kind != Kind::Other)
    });
    (facts.pods.contains_key(&name) || fixed).then_some(name)
}

/// The most instruction data a program is given: what a cross-program
/// call may carry. A transaction carries less.
const LARGEST_INSTRUCTION: usize = 10 * 1024;

/// The bytes a value of `ty` takes once Hopper has lowered it, which are
/// the bytes Borsh writes for it too. None for a shape of no fixed size.
fn wire_size(ty: &Type, facts: &Facts, depth: usize) -> Option<usize> {
    if depth > 16 {
        return None;
    }
    if let Some(size) = anchor_size(ty) {
        return usize::try_from(size).ok();
    }
    match ty {
        Type::Array(array) => {
            let Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Int(len),
                ..
            }) = &array.len
            else {
                return None;
            };
            wire_size(&array.elem, facts, depth + 1)?.checked_mul(len.base10_parse().ok()?)
        }
        Type::Paren(p) => wire_size(&p.elem, facts, depth + 1),
        _ => {
            let name = pod_name(ty, &facts.pods)?;
            facts.pods[&name]
                .iter()
                .try_fold(0usize, |sum, (_, field)| {
                    sum.checked_add(wire_size(field, facts, depth + 1)?)
                })
                .filter(|size| *size > 0)
        }
    }
}

/// A `Vec<T>` of fixed elements as Hopper reads it in place: a
/// `BoundedSlice<'_, W, N>` of the elements' wire type, with N the most
/// that fit in the largest instruction data, so the bound refuses nothing a
/// caller could send. The slice type, the element as Hopper holds it, and N.
fn bounded_vec(ty: &Type, facts: &Facts) -> Option<(Type, Type, usize)> {
    if last_ident(ty).as_deref() != Some("Vec") {
        return None;
    }
    let [inner] = type_args(ty)[..] else {
        return None;
    };
    let element = match shape(inner, &facts.pods) {
        Kind::Byte | Kind::Borrowed => inner.clone(),
        Kind::Wire => wire(inner)?,
        Kind::Pod => wire_deep(inner).unwrap_or_else(|| inner.clone()),
        Kind::Other => return None,
    };
    let size = wire_size(inner, facts, 0)?;
    let bound = (LARGEST_INSTRUCTION - 2) / size;
    if bound == 0 {
        return None;
    }
    let count = proc_macro2::Literal::usize_unsuffixed(bound);
    Some((
        parse_quote!(BoundedSlice<'_, #element, #count>),
        element,
        bound,
    ))
}

/// The type a Hopper handler takes for an argument the original declared
/// as `ty`, or None when it is the same: a string, present or not, as
/// `&str`; Quasar's bounded string as `BoundedStr<'_, N>`; a unit enum as
/// its byte, `EnumByte<E>`; a last `Vec<u8>` as `&[u8]`, the rest of the
/// instruction data; a struct of fixed fields as `&T`, read in place; any
/// other `Vec` of fixed elements as a `BoundedSlice`.
fn argument_type(ty: &Type, last: bool, facts: &Facts) -> Option<Type> {
    if is_string(ty) || is_optional_string(ty) {
        Some(parse_quote!(&str))
    } else if let Some(bound) = array_string(ty) {
        Some(parse_quote!(BoundedStr<'_, #bound>))
    } else if last && is_byte_vec(ty) {
        Some(parse_quote!(&[u8]))
    } else if is_unit_enum(ty, facts) {
        Some(parse_quote!(EnumByte<#ty>))
    } else if argument_struct(ty, facts).is_some() {
        Some(parse_quote!(&#ty))
    } else if let Some((slice, ..)) = bounded_vec(ty, facts) {
        Some(slice)
    } else {
        None
    }
}

/// `#[instruction(name: Type, ..)]` with each argument as the handler
/// takes it.
fn context_arguments(tokens: TokenStream, facts: &Facts) -> TokenStream {
    let Some(args) = instruction_args(tokens.clone()) else {
        return tokens;
    };
    let count = args.len();
    let types: Vec<Option<Type>> = args
        .iter()
        .enumerate()
        .map(|(at, (_, ty))| argument_type(ty, at + 1 == count, facts))
        .collect();
    if types.iter().all(Option::is_none) {
        return tokens;
    }
    let args = args.iter().zip(types).map(|((name, ty), taken)| {
        let ty = taken.unwrap_or_else(|| ty.clone());
        quote!(#name: #ty)
    });
    quote!(#(#args),*)
}

/// The type arguments of the last path segment, lifetimes dropped.
fn type_args(ty: &Type) -> Vec<&Type> {
    let Type::Path(p) = ty else { return Vec::new() };
    let Some(PathArguments::AngleBracketed(args)) = p.path.segments.last().map(|s| &s.arguments)
    else {
        return Vec::new();
    };
    args.args
        .iter()
        .filter_map(|a| match a {
            GenericArgument::Type(t) => Some(t),
            _ => None,
        })
        .collect()
}

/// The lifetime among the generic arguments of the type's last segment.
fn type_lifetime(ty: &Type) -> Option<&syn::Lifetime> {
    let Type::Path(p) = ty else { return None };
    let Some(PathArguments::AngleBracketed(args)) = p.path.segments.last().map(|s| &s.arguments)
    else {
        return None;
    };
    args.args.iter().find_map(|a| match a {
        GenericArgument::Lifetime(l) => Some(l),
        _ => None,
    })
}

/// The type without the generic arguments of its last segment.
fn bare(ty: &Type) -> Type {
    let mut ty = ty.clone();
    if let Type::Path(p) = &mut ty {
        if let Some(last) = p.path.segments.last_mut() {
            last.arguments = PathArguments::None;
        }
    }
    ty
}

/// The text without spaces, to compare two pieces of code.
fn text(tokens: &impl ToTokens) -> String {
    tokens.to_token_stream().to_string().replace(' ', "")
}

/// The text as a note shows it: a space between two words, after a comma
/// and around the operators a size or a check uses.
fn show(tokens: &impl ToTokens) -> String {
    let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '"' | '\'');
    let mut joined = String::new();
    for piece in tokens.to_token_stream().to_string().split_whitespace() {
        if joined.chars().last().is_some_and(word) && piece.chars().next().is_some_and(word) {
            joined.push(' ');
        }
        joined.push_str(piece);
    }
    let mut shown = joined.replace(',', ", ");
    for op in ["+", "==", "!=", "&&", ">=", "<="] {
        shown = shown.replace(op, &format!(" {op} "));
    }
    shown
}

fn idents(tokens: TokenStream, out: &mut BTreeSet<String>) {
    for tree in tokens {
        match tree {
            TokenTree::Ident(ident) => {
                out.insert(ident.to_string());
            }
            TokenTree::Group(group) => idents(group.stream(), out),
            _ => {}
        }
    }
}

/// Every identifier in the tokens.
fn words(tokens: &impl ToTokens) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    idents(tokens.to_token_stream(), &mut out);
    out
}

/// `Pubkey` is Hopper's `Address`, in tokens a pass over the syntax tree
/// does not reach: attribute arguments.
fn renamed(tokens: TokenStream) -> TokenStream {
    tokens
        .into_iter()
        .map(|tree| match tree {
            TokenTree::Ident(ident) if ident == "Pubkey" => {
                TokenTree::Ident(syn::Ident::new("Address", ident.span()))
            }
            TokenTree::Group(group) => {
                let mut inner = proc_macro2::Group::new(group.delimiter(), renamed(group.stream()));
                inner.set_span(group.span());
                TokenTree::Group(inner)
            }
            other => other,
        })
        .collect()
}

/// Hopper's constant for a program Anchor names by its id: `System::id()`,
/// `system_program::ID`, `token::ID`, `Token::id()` and their kin. None
/// when the crate declares the name itself.
fn known_program(names: &[String], called: bool, facts: &Facts) -> Option<&'static str> {
    let [.., owner, last] = names else {
        return None;
    };
    if last != if called { "id" } else { "ID" } || declares(facts, owner) {
        return None;
    }
    Some(match owner.as_str() {
        "System" | "SystemProgram" | "system_program" => "SYSTEM_PROGRAM_ID",
        "Token" | "token" | "spl_token" => "TOKEN_PROGRAM_ID",
        "Token2022" | "token_2022" | "spl_token_2022" => "TOKEN_2022_PROGRAM_ID",
        "AssociatedToken" | "associated_token" | "spl_associated_token_account" => "ATA_PROGRAM_ID",
        _ => return None,
    })
}

/// Whether the crate declares `name`: a module, a layout, a pod struct or
/// a context.
fn declares(facts: &Facts, name: &str) -> bool {
    facts.modules.contains(name)
        || facts.states.contains_key(name)
        || facts.pods.contains_key(name)
        || facts.contexts.contains_key(name)
}

/// The well-known program ids and `pubkey!(..)` in tokens a pass over the
/// syntax tree does not reach: attribute arguments.
fn known_names(tokens: TokenStream, facts: &Facts) -> TokenStream {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let mut out: Vec<TokenTree> = Vec::with_capacity(trees.len());
    let mut at = 0;
    while at < trees.len() {
        let TokenTree::Ident(first) = &trees[at] else {
            out.push(match &trees[at] {
                TokenTree::Group(group) => {
                    let mut inner = proc_macro2::Group::new(
                        group.delimiter(),
                        known_names(group.stream(), facts),
                    );
                    inner.set_span(group.span());
                    TokenTree::Group(inner)
                }
                other => other.clone(),
            });
            at += 1;
            continue;
        };
        // The path that starts here, `a::b::c`, and where it ends.
        let mut names = vec![first.to_string()];
        let mut end = at + 1;
        while let (
            Some(TokenTree::Punct(a)),
            Some(TokenTree::Punct(b)),
            Some(TokenTree::Ident(next)),
        ) = (trees.get(end), trees.get(end + 1), trees.get(end + 2))
        {
            if a.as_char() != ':' || b.as_char() != ':' {
                break;
            }
            names.push(next.to_string());
            end += 3;
        }
        let called = matches!(trees.get(end), Some(TokenTree::Group(g))
            if g.delimiter() == proc_macro2::Delimiter::Parenthesis && g.stream().is_empty());
        let bang = matches!(trees.get(end), Some(TokenTree::Punct(p)) if p.as_char() == '!');
        let replaced = if bang && names.last().is_some_and(|n| n == "pubkey") {
            Some(("address", 0))
        } else {
            known_program(&names, called, facts).map(|name| (name, usize::from(called)))
        };
        let Some((name, skip)) = replaced else {
            out.extend(trees[at..end].iter().cloned());
            at = end;
            continue;
        };
        // A leading `::` goes with the path it led.
        let led = out.len() >= 2
            && out[out.len() - 2..]
                .iter()
                .all(|t| matches!(t, TokenTree::Punct(p) if p.as_char() == ':'));
        if led {
            out.truncate(out.len() - 2);
        }
        out.push(TokenTree::Ident(syn::Ident::new(name, first.span())));
        at = end + skip;
    }
    out.into_iter().collect()
}

/// `tokens` with no place in the original, for code the port writes from
/// pieces of it: a statement put at the head of a handler that names a type
/// from an accounts struct is not taken for code from that struct, which
/// would move the blank lines and comments around it.
fn unplaced(tokens: &impl ToTokens) -> TokenStream {
    fn strip(tokens: TokenStream) -> TokenStream {
        tokens
            .into_iter()
            .map(|tree| match tree {
                TokenTree::Group(group) => TokenTree::Group(proc_macro2::Group::new(
                    group.delimiter(),
                    strip(group.stream()),
                )),
                mut other => {
                    other.set_span(proc_macro2::Span::call_site());
                    other
                }
            })
            .collect()
    }
    strip(tokens.to_token_stream())
}

/// The expression, in parentheses when an operator next to it would bind
/// it differently.
fn operand(expr: &Expr) -> Expr {
    match expr {
        Expr::Path(_)
        | Expr::Field(_)
        | Expr::MethodCall(_)
        | Expr::Call(_)
        | Expr::Lit(_)
        | Expr::Paren(_)
        | Expr::Index(_)
        | Expr::Macro(_)
        | Expr::Tuple(_)
        | Expr::Array(_)
        | Expr::Block(_) => expr.clone(),
        _ => parse_quote!((#expr)),
    }
}

/// Whether working out `expr` again gives the same value and does nothing
/// else: names, literals, fields, wire reads, and the arithmetic, casts and
/// indices of them.
fn plain(expr: &Expr) -> bool {
    match expr {
        Expr::Lit(_) | Expr::Path(_) => true,
        Expr::Field(field) => plain(&field.base),
        Expr::Index(index) => plain(&index.expr) && plain(&index.index),
        Expr::Binary(binary) => {
            compound(&binary.op).is_none() && plain(&binary.left) && plain(&binary.right)
        }
        Expr::Unary(unary) => plain(&unary.expr),
        Expr::Cast(cast) => plain(&cast.expr),
        Expr::Paren(p) => plain(&p.expr),
        Expr::Reference(r) => r.mutability.is_none() && plain(&r.expr),
        Expr::MethodCall(call) => {
            call.method == "get" && call.args.is_empty() && plain(&call.receiver)
        }
        _ => false,
    }
}

/// A name for a local the port adds, `base` or `base1`, `base2` and so on,
/// that none of `taken` is.
fn fresh(base: &str, taken: &BTreeSet<String>) -> syn::Ident {
    let mut name = base.to_owned();
    let mut n = 1;
    while taken.contains(&name) {
        name = format!("{base}{n}");
        n += 1;
    }
    format_ident!("{name}")
}

/// Takes each index of `place` that is not [`plain`] out into a `let`,
/// outer first, as they are worked out.
fn hoist_indices(place: &mut Expr, lets: &mut Vec<Stmt>, taken: &mut BTreeSet<String>) {
    match place {
        Expr::Index(index) => {
            hoist_indices(&mut index.expr, lets, taken);
            if !plain(&index.index) {
                let at = fresh("at", taken);
                taken.insert(at.to_string());
                let value = &index.index;
                lets.push(parse_quote!(let #at = #value;));
                *index.index = parse_quote!(#at);
            }
        }
        Expr::Field(field) => hoist_indices(&mut field.base, lets, taken),
        Expr::Paren(p) => hoist_indices(&mut p.expr, lets, taken),
        _ => {}
    }
}

fn compound(op: &BinOp) -> Option<TokenStream> {
    Some(match op {
        BinOp::AddAssign(_) => quote!(+),
        BinOp::SubAssign(_) => quote!(-),
        BinOp::MulAssign(_) => quote!(*),
        BinOp::DivAssign(_) => quote!(/),
        BinOp::RemAssign(_) => quote!(%),
        BinOp::BitAndAssign(_) => quote!(&),
        BinOp::BitOrAssign(_) => quote!(|),
        BinOp::BitXorAssign(_) => quote!(^),
        BinOp::ShlAssign(_) => quote!(<<),
        BinOp::ShrAssign(_) => quote!(>>),
        _ => return None,
    })
}

/// The names a pattern binds.
fn bound(pat: &Pat) -> Vec<String> {
    struct Names(Vec<String>);
    impl<'ast> Visit<'ast> for Names {
        fn visit_pat_ident(&mut self, ident: &'ast syn::PatIdent) {
            self.0.push(ident.ident.to_string());
            visit::visit_pat_ident(self, ident);
        }
    }
    let mut names = Names(Vec::new());
    names.visit_pat(pat);
    names.0
}

/// A statement macro with parentheses, `require!(..);`, as an expression,
/// so its arguments are rewritten like any other.
fn statement_macro(stmt: Stmt) -> Stmt {
    match stmt {
        Stmt::Macro(m) if matches!(m.mac.delimiter, syn::MacroDelimiter::Paren(_)) => Stmt::Expr(
            Expr::Macro(ExprMacro {
                attrs: m.attrs,
                mac: m.mac,
            }),
            m.semi_token,
        ),
        other => other,
    }
}

/// `let amount = amount;` after an argument read became the parameter.
fn names_itself(stmt: &Stmt) -> bool {
    let Stmt::Local(local) = stmt else {
        return false;
    };
    let (Pat::Ident(name), Some(init)) = (&local.pat, &local.init) else {
        return false;
    };
    name.mutability.is_none()
        && name.subpat.is_none()
        && local.attrs.is_empty()
        && init.diverge.is_none()
        && matches!(init.expr.as_ref(), Expr::Path(p) if p.path.is_ident(&name.ident))
}

// ---------------------------------------------------------------------
// Attribute arguments

/// One argument of a field's `#[account(..)]`, in Anchor's spelling.
#[derive(Clone, Default)]
struct Arg {
    key: String,
    value: TokenStream,
    /// The `@ error` after the value or the flag.
    error: Option<TokenStream>,
}

impl Arg {
    fn new(key: &str, value: TokenStream) -> Self {
        Arg {
            key: key.to_owned(),
            value,
            error: None,
        }
    }
}

/// Top-level comma-separated pieces of a token stream.
fn pieces(tokens: TokenStream) -> Vec<TokenStream> {
    let mut all = vec![TokenStream::new()];
    for tree in tokens {
        match &tree {
            TokenTree::Punct(p) if p.as_char() == ',' => all.push(TokenStream::new()),
            _ => all.last_mut().expect("one piece").extend([tree]),
        }
    }
    all.retain(|piece| !piece.is_empty());
    all
}

fn punct(tree: &TokenTree, c: char) -> bool {
    matches!(tree, TokenTree::Punct(p) if p.as_char() == c)
}

/// `value @ error` as its two sides.
fn split_error(tokens: TokenStream) -> (TokenStream, Option<TokenStream>) {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    match trees.iter().position(|t| punct(t, '@')) {
        Some(at) => (
            trees[..at].iter().cloned().collect(),
            Some(trees[at + 1..].iter().cloned().collect()),
        ),
        None => (trees.into_iter().collect(), None),
    }
}

/// `key = value @ error`, `key @ error` or `key`.
fn plain_arg(piece: TokenStream) -> Arg {
    let trees: Vec<TokenTree> = piece.into_iter().collect();
    let end = trees
        .iter()
        .position(|t| punct(t, '=') || punct(t, '@'))
        .unwrap_or(trees.len());
    let key: String = trees[..end].iter().map(ToString::to_string).collect();
    let rest: TokenStream = trees
        .get(end + 1..)
        .unwrap_or_default()
        .iter()
        .cloned()
        .collect();
    match trees.get(end) {
        Some(t) if punct(t, '=') => {
            let (value, error) = split_error(rest);
            Arg { key, value, error }
        }
        Some(_) => Arg {
            key,
            value: TokenStream::new(),
            error: Some(rest),
        },
        None => Arg {
            key,
            value: TokenStream::new(),
            error: None,
        },
    }
}

/// The arguments of an attribute, each `key = value @ error`.
fn account_args(attr: &Attribute) -> Vec<Arg> {
    match attr.meta.require_list() {
        Ok(list) => pieces(list.tokens.clone())
            .into_iter()
            .map(plain_arg)
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// `name = value` as its two sides.
fn assigned(piece: &TokenStream) -> Option<(String, TokenStream)> {
    let mut trees = piece.clone().into_iter();
    let name = trees.next()?.to_string();
    matches!(trees.next()?, TokenTree::Punct(p) if p.as_char() == '=')
        .then(|| (name, trees.collect()))
}

/// A field's `#[account(..)]` arguments in Anchor's spelling, whichever
/// framework wrote them. Quasar writes `init(payer = a, idempotent)`,
/// `has_one(a)`, `check(e @ err)`, `close(to = a)`, `seeds(a, bump = e)`
/// and `token(mint = m)`; its fixed seeds come from a `#[seeds(..)]`.
fn field_args(attr: &Attribute) -> Vec<Arg> {
    let Ok(list) = attr.meta.require_list() else {
        return Vec::new();
    };
    let mut args = Vec::new();
    for piece in pieces(list.tokens.clone()) {
        let trees: Vec<TokenTree> = piece.clone().into_iter().collect();
        let (name, group) = match trees.as_slice() {
            [TokenTree::Ident(name), TokenTree::Group(group)]
                if group.delimiter() == Delimiter::Parenthesis =>
            {
                (name.to_string(), group.stream())
            }
            _ => {
                args.push(plain_arg(piece));
                continue;
            }
        };
        let inner = pieces(group.clone());
        // Leave an unfamiliar group intact so the diagnostic includes
        // the full constraint. Never keep only the parts we recognize.
        if matches!(
            name.as_str(),
            "init" | "close" | "token" | "mint" | "associated_token"
        ) && (inner.iter().any(|part| {
            if name == "init" && text(part) == "idempotent" {
                return false;
            }
            match assigned(part) {
                Some((key, value)) => value.is_empty() || (name == "close" && key != "to"),
                None => true,
            }
        }) || (name == "close" && inner.len() != 1))
        {
            args.push(plain_arg(piece));
            continue;
        }
        match name.as_str() {
            "init" => {
                let idempotent = inner.iter().any(|piece| text(piece) == "idempotent");
                let key = if idempotent { "init_if_needed" } else { "init" };
                args.push(Arg::new(key, TokenStream::new()));
                args.extend(
                    inner
                        .iter()
                        .filter_map(assigned)
                        .map(|(key, value)| Arg::new(&key, value)),
                );
            }
            "has_one" | "check" => {
                let key = if name == "check" {
                    "constraint"
                } else {
                    "has_one"
                };
                for piece in inner {
                    let (value, error) = split_error(piece);
                    args.push(Arg {
                        key: key.to_owned(),
                        value,
                        error,
                    });
                }
            }
            "close" => args.extend(
                inner
                    .iter()
                    .filter_map(assigned)
                    .map(|(_, to)| Arg::new("close", to)),
            ),
            "seeds" => {
                let mut values = Vec::new();
                let mut bump = TokenStream::new();
                for piece in inner {
                    match assigned(&piece) {
                        Some((key, value)) if key == "bump" => bump = value,
                        _ => values.push(piece),
                    }
                }
                args.push(Arg::new("quasar_seeds", quote!(#(#values),*)));
                args.push(Arg::new("bump", bump));
            }
            "realloc" => args.push(Arg::new("quasar_realloc", group)),
            "migrate" => args.push(Arg::new("migrate", group)),
            "token" | "mint" | "associated_token" => {
                for piece in inner.iter().filter_map(assigned) {
                    let (value, error) = split_error(piece.1);
                    args.push(Arg {
                        key: format!("{name}::{}", piece.0),
                        value,
                        error,
                    });
                }
            }
            other => args.push(Arg::new(other, group)),
        }
    }
    args
}

/// A Quasar `#[seeds(b"vault", owner: Address)]`.
fn recipe(attrs: &[Attribute]) -> Option<Vec<Part>> {
    let attr = attrs.iter().find(|a| a.path().is_ident("seeds"))?;
    let list = attr.meta.require_list().ok()?;
    Some(
        pieces(list.tokens.clone())
            .into_iter()
            .map(|piece| {
                let mut trees = piece.clone().into_iter();
                match (trees.next(), trees.next()) {
                    (Some(TokenTree::Ident(name)), Some(TokenTree::Punct(p)))
                        if p.as_char() == ':' && p.spacing() == Spacing::Alone =>
                    {
                        let ty: TokenStream = trees.collect();
                        Part::Named {
                            name: name.to_string(),
                            integer: syn::parse2::<Type>(ty).is_ok_and(|ty| integer(&ty)),
                        }
                    }
                    _ => Part::Fixed(piece),
                }
            })
            .collect(),
    )
}

// ---------------------------------------------------------------------
// The first pass

fn roots(tree: &UseTree) -> Vec<String> {
    match tree {
        UseTree::Path(p) => vec![p.ident.to_string()],
        UseTree::Name(n) => vec![n.ident.to_string()],
        UseTree::Rename(r) => vec![r.ident.to_string()],
        UseTree::Glob(_) => Vec::new(),
        UseTree::Group(g) => g.items.iter().flat_map(roots).collect(),
    }
}

/// The names a `use` binds: the path before each, its name there, and
/// the name it binds.
fn leaves(tree: &UseTree, prefix: &mut Vec<String>, out: &mut Vec<(Vec<String>, String, String)>) {
    match tree {
        UseTree::Path(p) => {
            prefix.push(p.ident.to_string());
            leaves(&p.tree, prefix, out);
            prefix.pop();
        }
        UseTree::Name(n) => out.push((prefix.clone(), n.ident.to_string(), n.ident.to_string())),
        UseTree::Rename(r) => out.push((prefix.clone(), r.ident.to_string(), r.rename.to_string())),
        UseTree::Glob(_) => {}
        UseTree::Group(g) => {
            for item in &g.items {
                leaves(item, prefix, out);
            }
        }
    }
}

/// Hopper's function for one of Quasar's.
fn math_name(name: &str) -> Option<&'static str> {
    match name {
        "mul_div_floor" => Some("checked_mul_div"),
        "mul_div_ceil" => Some("checked_mul_div_ceil"),
        _ => None,
    }
}

/// `Pubkey::find_program_address` and the functions beside it, by the
/// name the same function has in Hopper. Each takes the same arguments.
fn program_address(func: &Expr) -> Option<&'static str> {
    let Expr::Path(p) = func else { return None };
    if p.qself.is_some() {
        return None;
    }
    let names: Vec<String> = p
        .path
        .segments
        .iter()
        .map(|s| s.ident.to_string())
        .collect();
    let [.., ty, name] = names.as_slice() else {
        return None;
    };
    if !matches!(ty.as_str(), "Pubkey" | "Address") {
        return None;
    }
    [
        "find_program_address",
        "create_program_address",
        "try_find_program_address",
    ]
    .into_iter()
    .find(|n| n == name)
}

/// The module a file of the crate is, from the crate root: `state.rs` and
/// `state/mod.rs` are `state`, `lib.rs` is the root.
fn file_module(relative: &Path) -> Vec<String> {
    let mut parts: Vec<String> = relative
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    if let Some(last) = parts.pop() {
        let stem = last.strip_suffix(".rs").unwrap_or(&last).to_owned();
        if !matches!(stem.as_str(), "lib" | "main" | "mod") {
            parts.push(stem);
        }
    }
    parts
}

/// Layouts, recipes, argument structs, events and impls, everywhere.
/// `module` is where `items` are, from the crate root.
fn declare(items: &[Item], facts: &mut Facts, module: &[String]) {
    for item in items {
        match item {
            Item::Const(c) => {
                if let Some(value) = evaluate(&c.expr) {
                    facts
                        .consts
                        .entry(c.ident.to_string())
                        .and_modify(|known| {
                            if *known != Some(value) {
                                *known = None;
                            }
                        })
                        .or_insert(Some(value));
                }
            }
            Item::Use(u) => {
                let found = roots(&u.tree);
                if found.iter().any(|root| root.starts_with("quasar")) {
                    facts.quasar = true;
                }
                facts.roots.extend(found);
                let mut bound = Vec::new();
                leaves(&u.tree, &mut Vec::new(), &mut bound);
                for (prefix, name, binds) in bound {
                    let (Some(first), Some(module)) = (prefix.first(), prefix.last()) else {
                        continue;
                    };
                    if name == "self" {
                        continue;
                    }
                    if name == "AuthorityType" && prefix.iter().any(|p| p.starts_with("spl_token"))
                    {
                        facts.authority_types.insert(binds.clone());
                    }
                    if matches!(first.as_str(), "anchor_spl" | "anchor_lang")
                        && matches!(
                            module.as_str(),
                            "token" | "token_interface" | "token_2022" | "system_program"
                        )
                    {
                        facts.imported.insert(binds.clone(), module.clone());
                    }
                    if first.starts_with("quasar") && module == "math" {
                        if let Some(hopper) = math_name(&name) {
                            facts.math.insert(binds, hopper);
                        }
                    }
                }
            }
            Item::Mod(m) => {
                facts.modules.insert(m.ident.to_string());
                let program = has_attr(&m.attrs, "program");
                facts.program |= program;
                if let Some((_, inner)) = &m.content {
                    if program {
                        handler_args(inner, facts);
                    }
                    let mut inside = module.to_vec();
                    inside.push(m.ident.to_string());
                    declare(inner, facts, &inside);
                }
            }
            Item::Struct(s) => {
                facts.types.insert(s.ident.to_string());
                declare_struct(s, facts);
                if has_attr(&s.attrs, "account") {
                    facts
                        .modules_of
                        .insert(s.ident.to_string(), module.to_vec());
                }
            }
            Item::Enum(e) => {
                facts.types.insert(e.ident.to_string());
                if unit_enum_of_anchor(e) {
                    facts.unit_enums.insert(e.ident.to_string());
                }
            }
            Item::Type(t) => {
                facts.types.insert(t.ident.to_string());
            }
            Item::Trait(t) => {
                facts.types.insert(t.ident.to_string());
            }
            Item::Fn(f) => {
                facts.functions.insert(f.sig.ident.to_string());
            }
            Item::Impl(i) if i.trait_.is_none() => {
                if let Some(name) = last_ident(&i.self_ty) {
                    for inner in &i.items {
                        match inner {
                            ImplItem::Fn(f) => {
                                facts
                                    .methods
                                    .insert((name.clone(), f.sig.ident.to_string()));
                            }
                            ImplItem::Const(c) => {
                                if let Some(value) = evaluate(&c.expr) {
                                    facts
                                        .impl_consts
                                        .insert((name.clone(), c.ident.to_string()), value);
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            Item::Impl(i) => {
                let conversion = i
                    .trait_
                    .as_ref()
                    .and_then(|(_, path, _)| path.segments.last());
                if conversion.is_some_and(|s| s.ident == "TryFrom" || s.ident == "TryInto") {
                    facts.converts = true;
                }
            }
            _ => {}
        }
    }
}

/// The types each `pub fn` of a `#[program]` module takes after its
/// context, a reference peeled.
fn handler_args(items: &[Item], facts: &mut Facts) {
    for item in items {
        let Item::Fn(f) = item else { continue };
        if !matches!(f.vis, syn::Visibility::Public(_)) {
            continue;
        }
        for input in f.sig.inputs.iter().skip(1) {
            let FnArg::Typed(typed) = input else { continue };
            let ty = match typed.ty.as_ref() {
                Type::Reference(r) => r.elem.as_ref(),
                other => other,
            };
            if let Some(name) = last_ident(ty) {
                facts.handler_args.insert(name);
            }
        }
    }
}

/// The derives that serialize a type for Anchor.
const SERIALIZED: &[&str] = &[
    "AnchorSerialize",
    "AnchorDeserialize",
    "BorshSerialize",
    "BorshDeserialize",
    "InitSpace",
];

fn serialized(attrs: &[Attribute]) -> bool {
    derived(attrs)
        .iter()
        .any(|d| SERIALIZED.contains(&d.as_str()))
}

/// An enum Anchor serialized as one byte, the place of its variant:
/// `#[hopper::unit_enum]` reads that byte the same. `UnitEnum` needs
/// `Copy`.
fn unit_enum(e: &mut syn::ItemEnum, notes: &mut Notes) {
    strip_derives(&mut e.attrs, SERIALIZED);
    let left = derived(&e.attrs);
    if !left.is_empty() {
        let missing: Vec<syn::Ident> = ["Clone", "Copy"]
            .iter()
            .filter(|d| !left.iter().any(|l| l == *d))
            .map(|d| format_ident!("{d}"))
            .collect();
        if !missing.is_empty() {
            e.attrs.push(parse_quote!(#[derive(#(#missing),*)]));
        }
    }
    // Ahead of the derives: an attribute macro sees only the attributes
    // after it, and `#[hopper::unit_enum]` adds its own derives when it
    // sees none.
    let at = e
        .attrs
        .iter()
        .position(|a| a.path().is_ident("derive"))
        .unwrap_or(e.attrs.len());
    e.attrs.insert(at, parse_quote!(#[hopper::unit_enum]));
    notes.add(&e.ident.to_string(), "became a `#[hopper::unit_enum]`, read from one byte, the place of the variant, as Borsh wrote it. A handler argument of this type is taken as `EnumByte<..>` and read with `.get()?`");
}

/// An enum Anchor serialized that `#[hopper::unit_enum]` reads the same:
/// no data, no written discriminants, so Borsh's one byte is the place of
/// the variant, and no `repr` but `u8`.
fn unit_enum_of_anchor(e: &syn::ItemEnum) -> bool {
    let serialized = derived(&e.attrs)
        .iter()
        .any(|d| SERIALIZED[..4].contains(&d.as_str()));
    let repr_u8 = e
        .attrs
        .iter()
        .filter(|a| a.path().is_ident("repr"))
        .all(|a| {
            a.parse_args::<syn::Ident>()
                .is_ok_and(|ident| ident == "u8")
        });
    serialized
        && repr_u8
        && !e.attrs.iter().any(error_attr)
        && e.generics.params.is_empty()
        && !e.variants.is_empty()
        && e.variants.len() <= 256
        && e.variants
            .iter()
            .all(|v| matches!(v.fields, Fields::Unit) && v.discriminant.is_none())
}

fn declare_struct(s: &ItemStruct, facts: &mut Facts) {
    let name = s.ident.to_string();
    let fields = || -> Vec<(String, Kind)> {
        s.fields
            .iter()
            .filter_map(|f| Some((f.ident.as_ref()?.to_string(), kind(&f.ty))))
            .collect()
    };
    let types = || -> Vec<(String, Type)> {
        s.fields
            .iter()
            .filter_map(|f| Some((f.ident.as_ref()?.to_string(), f.ty.clone())))
            .collect()
    };
    for field in &s.fields {
        if let (Some(ident), Some(_)) = (&field.ident, accessor_address(field)) {
            facts.accessors.insert((name.clone(), ident.to_string()));
        }
    }
    if derives(&s.attrs, "InstructionData") {
        facts.arguments.insert(
            name.clone(),
            s.fields
                .iter()
                .filter_map(|f| Some((f.ident.clone()?, f.ty.clone())))
                .collect(),
        );
    }
    if let Some(recipe) = recipe(&s.attrs) {
        facts.recipes.insert(name.clone(), recipe);
    }
    if derives(&s.attrs, "Accounts") {
        if facts.contexts.contains_key(&name) {
            facts.contexts_twice.insert(name.clone());
        }
        facts.contexts.entry(name).or_default();
    } else if has_attr(&s.attrs, "account") {
        if facts.states.contains_key(&name) {
            facts.twice.insert(name.clone());
        }
        let owner = s
            .attrs
            .iter()
            .filter(|a| last_segment(a) == "account")
            .flat_map(account_args)
            .find(|arg| arg.key == "owner")
            .map(|arg| arg.value);
        let size = s
            .fields
            .iter()
            .map(|f| anchor_size(&f.ty))
            .try_fold(0u128, |sum, size| sum.checked_add(size?));
        let bounded = s
            .fields
            .iter()
            .filter(|f| kind(&f.ty) == Kind::Other)
            .filter_map(|f| {
                let bound = f
                    .attrs
                    .iter()
                    .find(|a| a.path().is_ident("max_len"))
                    .and_then(|a| a.parse_args::<Expr>().ok());
                Some((f.ident.as_ref()?.to_string(), f.ty.clone(), bound))
            })
            .collect();
        facts.states.insert(
            name,
            Layout {
                fields: fields(),
                bump: None,
                owner,
                size,
                bounded,
                tail: Vec::new(),
                types: types(),
            },
        );
    } else if has_attr(&s.attrs, "event") {
        if let Some(logged) = logged_fields(s) {
            facts.borrowed_events.insert(name.clone(), logged);
        }
        facts.events.insert(name, fields());
    } else if has_attr(&s.attrs, "zero_copy") && s.generics.params.is_empty() {
        facts.pods.insert(name, types());
    } else if serialized(&s.attrs)
        && s.generics.params.is_empty()
        && matches!(&s.fields, Fields::Named(named) if !named.named.is_empty())
        && facts.borsh.insert(name.clone(), types()).is_some()
    {
        facts.borsh_twice.insert(name);
    }
}

/// The fields of an event that holds a `String` or a `Vec<u8>`, each with
/// how it is logged and its type, when every other field is an integer, a
/// `bool`, an address or a byte array. None for any other event.
fn logged_fields(s: &ItemStruct) -> Option<Vec<(String, Logged, Type)>> {
    let Fields::Named(named) = &s.fields else {
        return None;
    };
    if !s.generics.params.is_empty() {
        return None;
    }
    let mut fields = Vec::new();
    for field in &named.named {
        let ty = &field.ty;
        let logged = if is_string(ty) {
            Logged::Text
        } else if is_byte_vec(ty) {
            Logged::Bytes
        } else {
            let fixed = match (kind(ty), ty) {
                (Kind::Wire | Kind::Byte, _) => true,
                (Kind::Borrowed, Type::Array(array)) => {
                    last_ident(&array.elem).as_deref() == Some("u8")
                }
                (Kind::Borrowed, _) => true,
                _ => false,
            };
            if !fixed {
                return None;
            }
            Logged::Fixed
        };
        fields.push((field.ident.as_ref()?.to_string(), logged, ty.clone()));
    }
    fields
        .iter()
        .any(|(_, logged, _)| *logged != Logged::Fixed)
        .then_some(fields)
}

/// A `[u8; 32]` field Anchor's `#[accessor(Pubkey)]` reads and writes as an
/// address: the attribute.
fn accessor_address(field: &syn::Field) -> Option<&Attribute> {
    let attr = field.attrs.iter().find(|a| a.path().is_ident("accessor"))?;
    let named = attr
        .parse_args::<Type>()
        .ok()
        .and_then(|ty| last_ident(&ty))
        .is_some_and(|ty| matches!(ty.as_str(), "Pubkey" | "Address"));
    let bytes = matches!(&field.ty, Type::Array(array)
        if matches!(&*array.elem, Type::Path(p) if p.path.is_ident("u8"))
            && evaluate(&array.len) == Some(32));
    (named && bytes).then_some(attr)
}

/// The type an account wrapper holds: `Account<'info, T>`, `Box<..>`,
/// `Option<..>`, `AccountLoader<..>` or Quasar's `Pda<Account<T>>`.
fn account_type(ty: &Type) -> Option<&Type> {
    match last_ident(ty)?.as_str() {
        "Box" | "Option" | "Pda" => account_type(type_args(ty).first()?),
        "Account" | "AccountLoader" | "InterfaceAccount" => type_args(ty).last().copied(),
        _ => None,
    }
}

/// A path that names something in this crate.
fn local(path: &Type, facts: &Facts) -> bool {
    let Type::Path(p) = path else { return false };
    let first = p.path.segments.first().map(|s| s.ident.to_string());
    p.qself.is_none()
        && p.path.leading_colon.is_none()
        && (p.path.segments.len() == 1
            || first.as_deref().is_some_and(|first| {
                matches!(first, "crate" | "self" | "super") || facts.modules.contains(first)
            }))
}

/// The layout a context field holds, when this crate declares it.
fn held(ty: &Type, facts: &Facts) -> Option<Held> {
    let path = account_type(ty)?;
    let layout = last_ident(path)?;
    let state = facts.states.get(&layout)?;
    (state.owner.is_none() && !facts.twice.contains(&layout) && local(path, facts)).then(|| Held {
        layout,
        path: bare(path),
    })
}

/// `vault.bump` or Quasar's `vault.bump()`: a field of the account's own
/// layout.
fn own_field(value: &TokenStream, field: &str, layout: Option<&Layout>) -> Option<String> {
    let text = value.to_string().replace(' ', "");
    let rest = text.strip_prefix(&format!("{field}."))?;
    // Anchor's zero-copy `vault.load()?.bump`.
    let rest = ["load()?.", "load_mut()?."]
        .iter()
        .find_map(|load| rest.strip_prefix(load))
        .unwrap_or(rest);
    let name = rest.strip_suffix("()").unwrap_or(rest);
    layout?.kind(name).map(|_| name.to_owned())
}

/// The account under Anchor's `x.load()?`, `x.load_mut()?` or
/// `x.load_init()?`, and the same loads taken with `.unwrap()`,
/// `.expect(..)` or `.map_err(..)?`.
/// Whether `value` names the local a place starts from, `k` in `k.f[i]`.
fn reads_root(place: &Expr, value: &Expr) -> bool {
    let mut at = place;
    loop {
        match at {
            Expr::Field(field) => at = &field.base,
            Expr::Index(index) => at = &index.expr,
            Expr::Paren(p) => at = &p.expr,
            Expr::Unary(u) => at = &u.expr,
            Expr::MethodCall(call) => at = &call.receiver,
            Expr::Try(tried) => at = &tried.expr,
            Expr::Path(p) => {
                return p.path.get_ident().is_some_and(|root| {
                    root != "self" && words(value).contains(&root.to_string())
                });
            }
            _ => return false,
        }
    }
}

/// The layout `T` of `T::load(..)?` or `T::load_mut(..)?`, a layout's own
/// load of an account.
fn layout_load(expr: &Expr, facts: &Facts) -> Option<String> {
    let Expr::Try(tried) = expr else { return None };
    let Expr::Call(call) = tried.expr.as_ref() else {
        return None;
    };
    let Expr::Path(func) = call.func.as_ref() else {
        return None;
    };
    let segments: Vec<&syn::PathSegment> = func.path.segments.iter().collect();
    let [.., layout, method] = segments.as_slice() else {
        return None;
    };
    if !matches!(method.ident.to_string().as_str(), "load" | "load_mut") {
        return None;
    }
    let layout = layout.ident.to_string();
    facts.states.contains_key(&layout).then_some(layout)
}

fn loaded(expr: &Expr) -> Option<&Expr> {
    load_of(expr).map(|call| call.receiver.as_ref())
}

/// The load call under `x.load()?`, `x.load().unwrap()`,
/// `x.load().expect(..)` and `x.load().map_err(..)?`.
fn load_of(expr: &Expr) -> Option<&syn::ExprMethodCall> {
    let inner = match expr {
        Expr::Try(tried) => tried.expr.as_ref(),
        Expr::MethodCall(m) if matches!(m.method.to_string().as_str(), "unwrap" | "expect") => {
            m.receiver.as_ref()
        }
        _ => return None,
    };
    let inner = match inner {
        Expr::MethodCall(m) if m.method == "map_err" && m.args.len() == 1 => m.receiver.as_ref(),
        other => other,
    };
    let Expr::MethodCall(call) = inner else {
        return None;
    };
    let load = call.args.is_empty()
        && call.turbofish.is_none()
        && matches!(
            call.method.to_string().as_str(),
            "load" | "load_mut" | "load_init"
        );
    load.then_some(call)
}

fn load_of_mut(expr: &mut Expr) -> Option<&mut syn::ExprMethodCall> {
    load_of(expr)?;
    let mut inner = match expr {
        Expr::Try(tried) => tried.expr.as_mut(),
        Expr::MethodCall(m) => m.receiver.as_mut(),
        _ => return None,
    };
    if matches!(inner, Expr::MethodCall(m) if m.method == "map_err") {
        let Expr::MethodCall(m) = inner else {
            return None;
        };
        inner = m.receiver.as_mut();
    }
    match inner {
        Expr::MethodCall(call) => Some(call),
        _ => None,
    }
}

/// Whether a load maps its error, which a load in place no longer has.
fn maps_error(expr: &Expr) -> bool {
    let inner = match expr {
        Expr::Try(tried) => tried.expr.as_ref(),
        Expr::MethodCall(m) => m.receiver.as_ref(),
        _ => return false,
    };
    matches!(inner, Expr::MethodCall(m) if m.method == "map_err")
        || matches!(expr, Expr::MethodCall(m) if m.method == "expect")
}

/// `drop`, `mem::drop`, `std::mem::drop` or `core::mem::drop`.
fn dropper(func: &Expr) -> bool {
    let Expr::Path(path) = func else { return false };
    let names: Vec<String> = path
        .path
        .segments
        .iter()
        .map(|s| s.ident.to_string())
        .collect();
    path.qself.is_none()
        && matches!(
            names
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .as_slice(),
            ["drop"] | ["mem", "drop"] | ["std" | "core", "mem", "drop"]
        )
}

/// Methods `State` and `StateMut` have of their own, which a layout method
/// of the same name loses to once the layout is read through the account.
const WRAPPER_METHODS: &[&str] = &[
    "as_account",
    "address",
    "key",
    "lamports",
    "seed_pair",
    "seeds",
    "lend",
    "lend_mut",
    "release",
    "receive_system_transfer",
    "receive_system_transfer_signed",
    "data_len",
    "tail",
    "tail_mut",
    "tail_as",
    "tail_as_mut",
    "grow_paid_by",
    "resize",
    "resize_paid_by",
];

/// The note for a layout method called through the layout.
fn shadowed_note(method: &str) -> String {
    format!("the layout's own `{method}` is called as `(*x).{method}(..)`: `State` and `StateMut` have a `{method}` method too, which `x.{method}(..)` would call instead")
}

/// Anchor's `#[accessor(Pubkey)]` methods, on a field the port declares as
/// `Address`: `x.get_f()` reads the field and `x.set_f(&key)` writes it,
/// where `x` is the struct with the accessor. On a receiver `owner` cannot
/// place, only when no impl of the crate has a method of that name.
fn accessor_call(
    expr: &Expr,
    facts: &Facts,
    owner: impl Fn(&Expr) -> Option<String>,
) -> Option<Expr> {
    let Expr::MethodCall(call) = expr else {
        return None;
    };
    if call.turbofish.is_some() {
        return None;
    }
    let method = call.method.to_string();
    if !method.starts_with("get_") && !method.starts_with("set_") {
        return None;
    }
    let receiver = &call.receiver;
    let owner = owner(receiver);
    let has = |field: &str| match &owner {
        Some(owner) => facts.accessors.contains(&(owner.clone(), field.to_owned())),
        None => {
            facts.accessors.iter().any(|(_, f)| f == field)
                && !facts.methods.iter().any(|(_, m)| *m == method)
        }
    };
    if let Some(field) = method.strip_prefix("get_").filter(|f| has(f)) {
        let field = format_ident!("{field}");
        return call.args.is_empty().then(|| parse_quote!(#receiver.#field));
    }
    let field = method.strip_prefix("set_").filter(|f| has(f))?;
    let [value] = call.args.iter().collect::<Vec<_>>()[..] else {
        return None;
    };
    let value: Expr = match value {
        Expr::Reference(r) => r.expr.as_ref().clone(),
        other => parse_quote!(*#other),
    };
    let field = format_ident!("{field}");
    Some(parse_quote!(#receiver.#field = #value))
}

/// Quasar's bare `seeds` on an account it reads, of a layout with a
/// `bump: u8`: Quasar checks the address with the bump the layout stores,
/// one hash, as Hopper's `bump = stored` does.
fn quasar_stored_bump(args: &[Arg], holding: &Held, created: bool, facts: &Facts) -> bool {
    facts.quasar
        && !created
        && args.iter().any(|a| a.key == "seeds" && a.value.is_empty())
        && !args.iter().any(|a| a.key == "bump")
        && facts
            .states
            .get(&holding.layout)
            .and_then(|layout| layout.kind("bump"))
            == Some(Kind::Byte)
}

/// Contexts, read against the layouts.
fn bind_contexts(items: &[Item], facts: &mut Facts) {
    for item in items {
        match item {
            Item::Mod(m) => {
                if let Some((_, inner)) = &m.content {
                    bind_contexts(inner, facts);
                }
            }
            Item::Struct(s) if derives(&s.attrs, "Accounts") => {
                let mut context = Context {
                    name: s.ident.to_string(),
                    ..Context::default()
                };
                let borrows = |tokens: TokenStream| {
                    let text = tokens.to_string();
                    text.contains('&') || text.contains('\'')
                };
                for attr in &s.attrs {
                    if attr.path().is_ident("instruction") {
                        if let Ok(list) = attr.meta.require_list() {
                            // Counted as Hopper counts them: a comma inside
                            // `<..>` does not start an argument.
                            match instruction_args(list.tokens.clone()) {
                                Some(args) => {
                                    context.args = args.len();
                                    context.arg_names =
                                        args.iter().map(|(name, _)| name.to_string()).collect();
                                    context.arg_structs = args
                                        .iter()
                                        .filter_map(|(name, ty)| {
                                            Some((name.to_string(), argument_struct(ty, facts)?))
                                        })
                                        .collect();
                                }
                                None => context.args = pieces(list.tokens.clone()).len(),
                            }
                            context.borrowed =
                                borrows(context_arguments(list.tokens.clone(), facts));
                        }
                    } else if attr.path().is_ident("data") {
                        let fields = attr
                            .parse_args::<Type>()
                            .ok()
                            .as_ref()
                            .and_then(last_ident)
                            .and_then(|ty| facts.arguments.get(&ty));
                        context.borrowed = fields.is_some_and(|fields| {
                            let count = fields.len();
                            fields.iter().enumerate().any(|(at, (_, ty))| {
                                argument_type(ty, at + 1 == count, facts)
                                    .is_some_and(|taken| borrows(taken.to_token_stream()))
                                    || borrows(ty.to_token_stream())
                            })
                        });
                        context.args = fields.map_or(0, Vec::len);
                        context.arg_names = fields
                            .map(|fields| fields.iter().map(|(name, _)| name.to_string()).collect())
                            .unwrap_or_default();
                    }
                }
                let mut bumps = Vec::new();
                // Each seed type, and the field it derives: none when two do.
                let mut pdas: BTreeMap<String, Option<String>> = BTreeMap::new();
                for f in &s.fields {
                    let Some(id) = &f.ident else { continue };
                    let field = id.to_string();
                    let args: Vec<Arg> = f
                        .attrs
                        .iter()
                        .filter(|a| a.path().is_ident("account"))
                        .flat_map(field_args)
                        .collect();
                    if facts.quasar && last_ident(&f.ty).as_deref() == Some("Remaining") {
                        let each = type_args(&f.ty).first().and_then(|w| last_ident(w));
                        context.remaining = Some((field, each, writes_account(&args)));
                        continue;
                    }
                    context.names.push(field.clone());
                    let holding = held(&f.ty, facts);
                    let mut bump = None;
                    for arg in &args {
                        match arg.key.as_str() {
                            "init" | "init_if_needed" => {
                                context.created.insert(field.clone());
                                if arg.key == "init_if_needed" {
                                    context.if_needed.insert(field.clone());
                                }
                            }
                            "seeds" | "quasar_seeds" | "seeds_fn" => {
                                context.seeded.insert(field.clone());
                            }
                            "bump" => {
                                let layout =
                                    holding.as_ref().and_then(|h| facts.states.get(&h.layout));
                                if let (Some(name), Some(holding)) =
                                    (own_field(&arg.value, &field, layout), &holding)
                                {
                                    bumps.push((holding.layout.clone(), name));
                                }
                                bump = syn::parse2::<syn::Ident>(arg.value.clone()).ok();
                            }
                            _ => {}
                        }
                    }
                    if let Some(argument) = bump.filter(|_| context.created.contains(&field)) {
                        context
                            .bump_args
                            .push((field.clone(), argument.to_string()));
                    }
                    // Quasar's bare `seeds` on an account it reads checks the
                    // address with the bump the layout stores.
                    if let Some(holding) = &holding {
                        let created = context.created.contains(&field);
                        if quasar_stored_bump(&args, holding, created, facts) {
                            bumps.push((holding.layout.clone(), "bump".to_owned()));
                        }
                    }
                    let ty = &f.ty;
                    if holding.is_none() {
                        if let Some(token) = token_field(ty) {
                            context.tokens.insert(field.clone(), token);
                        }
                    }
                    let inner = type_args(ty).last().and_then(|t| last_ident(t));
                    match last_ident(ty).as_deref() {
                        Some("Sysvar") => {
                            if let Some(inner) = inner {
                                context.sysvars.insert(field.clone(), inner);
                            }
                        }
                        Some("Program")
                            if matches!(inner.as_deref(), Some("System" | "SystemProgram")) =>
                        {
                            context.systems.insert(field.clone());
                        }
                        _ => {}
                    }
                    if info_type(ty) {
                        context.infos.insert(field.clone());
                    }
                    let seed_type = match last_ident(ty).as_deref() {
                        Some("Pda") => type_args(ty).get(1).and_then(|s| last_ident(s)),
                        _ => None,
                    }
                    .or_else(|| {
                        holding
                            .as_ref()
                            .filter(|h| facts.recipes.contains_key(&h.layout))
                            .map(|h| h.layout.clone())
                    });
                    if let Some(seed_type) = seed_type {
                        pdas.entry(seed_type)
                            .and_modify(|found| *found = None)
                            .or_insert_with(|| Some(field.clone()));
                    }
                    let foreign = args.iter().any(|a| a.key == "seeds::program");
                    let optional = last_ident(ty).as_deref() == Some("Option");
                    if optional {
                        let token = type_args(ty).first().and_then(|inner| token_field(inner));
                        context.optional.insert(field.clone(), token);
                        if !facts.quasar
                            && type_args(ty).first().is_some_and(|inner| info_type(inner))
                        {
                            context.optional_infos.insert(field.clone());
                        }
                    }
                    let listed = args.iter().any(|a| {
                        a.key == "seeds" && syn::parse2::<syn::ExprArray>(a.value.clone()).is_ok()
                    });
                    let recipe = args.iter().any(|a| {
                        (a.key == "quasar_seeds" || (a.key == "seeds" && a.value.is_empty()))
                            && pda_recipe(ty, facts).is_some()
                    });
                    if (listed || recipe) && !foreign && !optional {
                        context.signs.insert(field.clone());
                    }
                    let zero = args
                        .iter()
                        .any(|a| matches!(a.key.as_str(), "zero" | "zeroed"));
                    if holding.is_some() && writes_account(&args) && !zero {
                        context.exclusive.insert(field.clone());
                    }
                    if holding.is_some() && zero {
                        context.zero.insert(field.clone());
                    }
                    if let Some(holding) = holding {
                        context.held.insert(field, holding);
                    }
                }
                context.pdas = pdas
                    .into_iter()
                    .filter_map(|(seeds, field)| Some((seeds, field?)))
                    .collect();
                context.empty = context.names.is_empty() && s.generics.lifetimes().next().is_none();
                for (layout, name) in bumps {
                    if let Some(layout) = facts.states.get_mut(&layout) {
                        layout.bump.get_or_insert(name);
                    }
                }
                facts.contexts.insert(s.ident.to_string(), context);
            }
            _ => {}
        }
    }
}

/// An Anchor helper on the accounts struct that builds a `CpiContext`:
/// `fn transfer_ctx(&self) -> CpiContext<..> { CpiContext::new(..) }`.
fn cpi_helper_body(f: &syn::ImplItemFn) -> Option<Expr> {
    let only_self =
        f.sig.inputs.len() == 1 && matches!(f.sig.inputs.first(), Some(FnArg::Receiver(_)));
    if !only_self {
        return None;
    }
    built_cpi_context(&f.block.stmts)
}

/// The `CpiContext` a function's statements build: the last one, with
/// the `let`s before it written in. Each `let` binds one name to a value
/// that only reads, so writing it in where the name was changes nothing.
fn built_cpi_context(stmts: &[Stmt]) -> Option<Expr> {
    let (Stmt::Expr(tail, None), lets) = stmts.split_last()? else {
        return None;
    };
    if !builds_cpi_context(tail) {
        return None;
    }
    let mut values: Vec<(String, Expr)> = Vec::new();
    for stmt in lets {
        let (name, value) = calls::simple_let(stmt)?;
        if !calls::pure(value) {
            return None;
        }
        let mut value = value.clone();
        Inline(&values).visit_expr_mut(&mut value);
        values.push((name, value));
    }
    let mut built = tail.clone();
    Inline(&values).visit_expr_mut(&mut built);
    Some(built)
}

/// Writes in the values of `let`s: a path that is one bound name becomes
/// the value. A later `let` of a name hides an earlier one.
struct Inline<'a>(&'a [(String, Expr)]);

impl VisitMut for Inline<'_> {
    fn visit_expr_mut(&mut self, expr: &mut Expr) {
        if let Expr::Path(p) = expr {
            let found = p
                .path
                .get_ident()
                .filter(|_| p.qself.is_none())
                .and_then(|ident| self.0.iter().rev().find(|(name, _)| ident == name));
            if let Some((_, value)) = found {
                *expr = enclosed(value);
                return;
            }
        }
        visit_mut::visit_expr_mut(self, expr);
    }

    fn visit_field_value_mut(&mut self, field: &mut syn::FieldValue) {
        let before = text(&field.expr);
        visit_mut::visit_field_value_mut(self, field);
        // `Transfer { from }` named the local: write the field out.
        if field.colon_token.is_none() && text(&field.expr) != before {
            field.colon_token = Some(Default::default());
        }
    }
}

/// `value` as one operand: in parentheses unless it already binds as
/// tightly as a method call's receiver.
fn enclosed(value: &Expr) -> Expr {
    match value {
        Expr::Path(_)
        | Expr::Field(_)
        | Expr::MethodCall(_)
        | Expr::Call(_)
        | Expr::Lit(_)
        | Expr::Struct(_)
        | Expr::Array(_)
        | Expr::Tuple(_)
        | Expr::Paren(_)
        | Expr::Index(_)
        | Expr::Macro(_) => value.clone(),
        _ => parse_quote!((#value)),
    }
}

/// Anchor's `impl From<&mut C<'info>> for CpiContext<.., S<'info>>`: the
/// context `C`, the accounts struct `S`, and the `CpiContext` its `from`
/// builds, with `self` for the accounts it is given.
fn cpi_from_impl(i: &ItemImpl, facts: &Facts) -> Option<((String, String), Expr)> {
    let (_, from, _) = i.trait_.as_ref()?;
    let last = from.segments.last()?;
    if last.ident != "From" || last_ident(&i.self_ty).as_deref() != Some("CpiContext") {
        return None;
    }
    let PathArguments::AngleBracketed(args) = &last.arguments else {
        return None;
    };
    let [syn::GenericArgument::Type(given)] = args.args.iter().collect::<Vec<_>>()[..] else {
        return None;
    };
    let given = match given {
        Type::Reference(r) => r.elem.as_ref(),
        other => other,
    };
    let context = last_ident(given).filter(|name| facts.contexts.contains_key(name))?;
    let accounts = type_args(&i.self_ty).last().and_then(|t| last_ident(t))?;
    let f = i.items.iter().find_map(|item| match item {
        ImplItem::Fn(f) if f.sig.ident == "from" => Some(f),
        _ => None,
    })?;
    let [FnArg::Typed(param)] = f.sig.inputs.iter().collect::<Vec<_>>()[..] else {
        return None;
    };
    let Pat::Ident(param) = param.pat.as_ref() else {
        return None;
    };
    let mut built = built_cpi_context(&f.block.stmts)?;
    // The accounts it is given are `self`, as in a helper.
    Inline(&[(param.ident.to_string(), parse_quote!(self))]).visit_expr_mut(&mut built);
    Some(((context, accounts), built))
}

/// The place, among the parameters after `self`, of one that takes the
/// context's bumps.
fn bumps_param(f: &syn::ImplItemFn, context: &str) -> Option<usize> {
    let bumps = format!("{context}Bumps");
    f.sig
        .inputs
        .iter()
        .filter(|input| matches!(input, FnArg::Typed(_)))
        .position(|input| {
            let FnArg::Typed(typed) = input else {
                return false;
            };
            let ty = match typed.ty.as_ref() {
                Type::Reference(r) => r.elem.as_ref(),
                other => other,
            };
            last_ident(ty).as_deref() == Some(bumps.as_str())
        })
}

/// Whether a method of a context signs as one of its accounts, or reads
/// a bump the bind found: both are on the bound context.
fn method_signs(f: &syn::ImplItemFn, context: &Context, facts: &Facts) -> bool {
    struct Signs<'a> {
        context: &'a Context,
        facts: &'a Facts,
        found: bool,
    }
    impl Signs<'_> {
        /// `self.<field>`: the field.
        fn own(&self, expr: &Expr) -> Option<String> {
            let Expr::Field(field) = calls::unparen(expr) else {
                return None;
            };
            let Member::Named(name) = &field.member else {
                return None;
            };
            let name = name.to_string();
            (matches!(field.base.as_ref(), Expr::Path(p) if p.path.is_ident("self"))
                && self.context.names.contains(&name))
            .then_some(name)
        }
    }
    impl<'ast> Visit<'ast> for Signs<'_> {
        fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
            let own = self.own(&call.receiver);
            match call.method.to_string().as_str() {
                "invoke_signed" | "with_signer" => self.found = true,
                "signer" if own.is_some() => self.found = true,
                "bump" => {
                    if let Some(field) = own {
                        let context = self.context;
                        if context.created.contains(&field)
                            || (context.seeded.contains(&field)
                                && !context.held.contains_key(&field))
                        {
                            self.found = true;
                        }
                    }
                }
                _ => {}
            }
            visit::visit_expr_method_call(self, call);
        }

        fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
            if let Expr::Path(p) = call.func.as_ref() {
                let names: Vec<String> = p
                    .path
                    .segments
                    .iter()
                    .map(|s| s.ident.to_string())
                    .collect();
                match names.as_slice() {
                    [.., c, n] if c == "CpiContext" && n == "new_with_signer" => self.found = true,
                    [.., seeds, n]
                        if n == "seeds"
                            && (self.context.pdas.contains_key(seeds)
                                || self.facts.recipes.contains_key(seeds)) =>
                    {
                        self.found = true
                    }
                    _ => {}
                }
            }
            visit::visit_expr_call(self, call);
        }
    }
    let mut signs = Signs {
        context,
        facts,
        found: false,
    };
    signs.visit_block(&f.block);
    signs.found
}

/// The methods of each context's own impl: helpers that build a
/// `CpiContext`, written out where they are called, and, in an impl with
/// a method that signs, every method, which moves to the bound context.
fn bind_methods(items: &[Item], facts: &mut Facts) {
    for item in items {
        match item {
            Item::Mod(m) => {
                if let Some((_, inner)) = &m.content {
                    bind_methods(inner, facts);
                }
            }
            Item::Impl(i) if i.trait_.is_some() => {
                if !facts.quasar {
                    if let Some((key, built)) = cpi_from_impl(i, facts) {
                        facts.cpi_froms.insert(key, built);
                    }
                }
            }
            Item::Impl(i) => {
                let Some(name) = last_ident(&i.self_ty) else {
                    continue;
                };
                let Some(context) = facts.contexts.get(&name) else {
                    continue;
                };
                let mut helpers = Vec::new();
                let mut methods = Vec::new();
                let mut signs = false;
                for inner in &i.items {
                    let ImplItem::Fn(f) = inner else { continue };
                    let method = f.sig.ident.to_string();
                    if !facts.quasar {
                        if let Some(built) = cpi_helper_body(f) {
                            helpers.push((method, built));
                            continue;
                        }
                    }
                    signs |= method_signs(f, context, facts);
                    methods.push((method, bumps_param(f, &name)));
                }
                for (method, built) in helpers {
                    facts.cpi_helpers.insert((name.clone(), method), built);
                }
                if signs {
                    for (method, at) in methods {
                        facts.bound.insert((name.clone(), method), at);
                    }
                }
            }
            _ => {}
        }
    }
}

/// The layout of Anchor's `AccountLoader<'info, T>`, behind a reference or
/// not, when `T` is a fixed layout of the crate: its name and the type as
/// written.
fn loader_layout(ty: &Type, facts: &Facts) -> Option<(String, Type)> {
    let ty = match ty {
        Type::Reference(r) => r.elem.as_ref(),
        other => other,
    };
    if last_ident(ty).as_deref() != Some("AccountLoader") {
        return None;
    }
    let layout = (*type_args(ty).last()?).clone();
    let name = last_ident(&layout)?;
    facts
        .states
        .get(&name)
        .filter(|l| l.owner.is_none() && !l.dynamic())?;
    Some((name, layout))
}

/// `Ref<'a, T>` and `RefMut<'a, T>` of a fixed layout in a return type
/// become `&'a T` and `&'a mut T`. Whether one did.
fn ref_returns(output: &mut syn::ReturnType, facts: &Facts) -> bool {
    struct Refs<'f> {
        facts: &'f Facts,
        changed: bool,
    }
    impl VisitMut for Refs<'_> {
        fn visit_type_mut(&mut self, ty: &mut Type) {
            visit_mut::visit_type_mut(self, ty);
            let Type::Path(p) = ty else { return };
            let Some(last) = p.path.segments.last() else {
                return;
            };
            let write = match last.ident.to_string().as_str() {
                "Ref" => false,
                "RefMut" => true,
                _ => return,
            };
            let PathArguments::AngleBracketed(args) = &last.arguments else {
                return;
            };
            let lifetime = args.args.iter().find_map(|a| match a {
                GenericArgument::Lifetime(l) => Some(l.clone()),
                _ => None,
            });
            let Some(layout) = args.args.iter().find_map(|a| match a {
                GenericArgument::Type(t) => Some(t.clone()),
                _ => None,
            }) else {
                return;
            };
            let fixed = last_ident(&layout)
                .and_then(|name| self.facts.states.get(&name))
                .is_some_and(|l| l.owner.is_none() && !l.dynamic());
            if !fixed {
                return;
            }
            *ty = match (write, lifetime) {
                (false, Some(l)) => parse_quote!(&#l #layout),
                (false, None) => parse_quote!(&#layout),
                (true, Some(l)) => parse_quote!(&#l mut #layout),
                (true, None) => parse_quote!(&mut #layout),
            };
            self.changed = true;
        }
    }
    let syn::ReturnType::Type(_, ty) = output else {
        return false;
    };
    let mut refs = Refs {
        facts,
        changed: false,
    };
    refs.visit_type_mut(ty);
    refs.changed
}

/// Functions that take one of Anchor's `AccountLoader`s, read before the
/// rewrite, which take the layout by reference instead.
fn loader_helpers(items: &[Item], facts: &mut Facts) {
    for item in items {
        match item {
            Item::Mod(m) => {
                if let Some((_, inner)) = &m.content {
                    loader_helpers(inner, facts);
                }
            }
            Item::Fn(f) => loader_fn(&f.sig, &f.block, facts),
            Item::Impl(i) if i.trait_.is_none() => {
                for inner in &i.items {
                    if let ImplItem::Fn(f) = inner {
                        loader_fn(&f.sig, &f.block, facts);
                    }
                }
            }
            _ => {}
        }
    }
}

fn loader_fn(sig: &syn::Signature, block: &syn::Block, facts: &mut Facts) {
    let method = matches!(sig.inputs.first(), Some(FnArg::Receiver(_)));
    let mut found = Vec::new();
    let typed = sig.inputs.iter().filter_map(|input| match input {
        FnArg::Typed(typed) => Some(typed),
        FnArg::Receiver(_) => None,
    });
    for (at, typed) in typed.enumerate() {
        let Pat::Ident(param) = typed.pat.as_ref() else {
            continue;
        };
        if loader_layout(&typed.ty, facts).is_some() {
            found.push((at, loads_mut(block, &param.ident.to_string())));
        }
    }
    if !found.is_empty() {
        let entry = facts
            .loader_helpers
            .entry(sig.ident.to_string())
            .or_insert((method, Vec::new()));
        entry.1.extend(found);
    }
}

/// The arguments a function passes where a helper takes an
/// `AccountLoader` that it writes.
fn written_loader_args<'b>(block: &'b syn::Block, facts: &Facts) -> Vec<&'b Expr> {
    struct Calls<'f, 'b> {
        facts: &'f Facts,
        found: Vec<&'b Expr>,
    }
    impl<'f, 'b> Calls<'f, 'b> {
        fn take(&mut self, name: &str, method: bool, args: &'b Punctuated<Expr, Token![,]>) {
            if let Some((is_method, params)) = self.facts.loader_helpers.get(name) {
                if *is_method == method {
                    for (at, write) in params {
                        if let (true, Some(arg)) = (*write, args.iter().nth(*at)) {
                            self.found.push(arg);
                        }
                    }
                }
            }
        }
    }
    impl<'f, 'b> Visit<'b> for Calls<'f, 'b> {
        fn visit_expr_call(&mut self, call: &'b syn::ExprCall) {
            if let Expr::Path(p) = call.func.as_ref() {
                if let Some(last) = p.path.segments.last() {
                    self.take(&last.ident.to_string(), false, &call.args);
                }
            }
            visit::visit_expr_call(self, call);
        }
        fn visit_expr_method_call(&mut self, call: &'b syn::ExprMethodCall) {
            self.take(&call.method.to_string(), true, &call.args);
            visit::visit_expr_method_call(self, call);
        }
    }
    let mut calls = Calls {
        facts,
        found: Vec::new(),
    };
    calls.visit_block(block);
    calls.found
}

/// Anchor's zero-copy loads, read before the rewrite: for each held field
/// of a context, whether a function reads it through `load_mut()` or
/// `load_init()`. A handler, a helper given the context and a method of
/// the context count, and so does a local that names the field.
fn zero_copy_loads(items: &[Item], facts: &mut Facts) {
    for item in items {
        match item {
            Item::Mod(m) => {
                if let Some((_, inner)) = &m.content {
                    zero_copy_loads(inner, facts);
                }
            }
            Item::Fn(f) => fn_loads(&f.sig, &f.block, None, facts),
            Item::Impl(i) if i.trait_.is_none() => {
                let context =
                    last_ident(&i.self_ty).filter(|name| facts.contexts.contains_key(name));
                for inner in &i.items {
                    if let ImplItem::Fn(f) = inner {
                        fn_loads(&f.sig, &f.block, context.as_deref(), facts);
                    }
                }
            }
            _ => {}
        }
    }
}

fn fn_loads(sig: &syn::Signature, block: &syn::Block, owner: Option<&str>, facts: &mut Facts) {
    // A free function given the context by shared reference.
    let shared = owner.is_none()
        && matches!(sig.inputs.first(), Some(FnArg::Typed(first))
            if matches!(first.ty.as_ref(), Type::Reference(r) if r.mutability.is_none()));
    // The context, and the names its accounts are read through.
    let (context, through) = match sig.inputs.first() {
        Some(FnArg::Receiver(_)) => match owner {
            Some(owner) => (owner.to_owned(), vec!["self".to_owned()]),
            None => return,
        },
        Some(FnArg::Typed(first)) => {
            let ty = match first.ty.as_ref() {
                Type::Reference(r) => r.elem.as_ref(),
                other => other,
            };
            if !matches!(last_ident(ty).as_deref(), Some("Context" | "Ctx")) {
                return;
            }
            let Some(name) = type_args(ty)
                .first()
                .and_then(|accounts| last_ident(&bare(accounts)))
                .filter(|name| facts.contexts.contains_key(name))
            else {
                return;
            };
            let Pat::Ident(param) = first.pat.as_ref() else {
                return;
            };
            (name, vec![param.ident.to_string(), "accounts".to_owned()])
        }
        None => return,
    };
    let tokens = flat_tokens(block.to_token_stream());
    let ident = |at: usize| match tokens.get(at) {
        Some(Flat::Ident(name)) => Some(name.as_str()),
        _ => None,
    };
    let punct = |at: usize, c: char| matches!(tokens.get(at), Some(Flat::Punct(p)) if *p == c);
    // `<through>.field` starting at `at`: the field and the token after it.
    let field_at = |at: usize| -> Option<(String, usize)> {
        let mut at = at;
        for (n, name) in through.iter().enumerate() {
            if n > 0 && !punct(at, '.') {
                return None;
            }
            if n > 0 {
                at += 1;
            }
            if ident(at)? != name.as_str() {
                return None;
            }
            at += 1;
        }
        if !punct(at, '.') {
            return None;
        }
        Some((ident(at + 1)?.to_owned(), at + 2))
    };
    let mut aliases: BTreeMap<String, String> = BTreeMap::new();
    let mut found: Vec<(String, String)> = Vec::new();
    for at in 0..tokens.len() {
        // `let x = &mut ctx.accounts.field;`
        if ident(at) == Some("let") {
            let mut next = at + 1;
            if ident(next) == Some("mut") {
                next += 1;
            }
            if let (Some(local), true) = (ident(next), punct(next + 1, '=')) {
                let mut value = next + 2;
                if punct(value, '&') {
                    value += 1;
                    if ident(value) == Some("mut") {
                        value += 1;
                    }
                }
                if let Some((field, after)) = field_at(value) {
                    if punct(after, ';') {
                        aliases.insert(local.to_owned(), field);
                    }
                }
            }
        }
        let (field, after) = match field_at(at) {
            Some(found) => found,
            None => match ident(at).and_then(|name| aliases.get(name)) {
                Some(field) if at == 0 || !punct(at - 1, '.') => (field.clone(), at + 1),
                _ => continue,
            },
        };
        if !punct(after, '.') {
            continue;
        }
        let Some(method) = ident(after + 1) else {
            continue;
        };
        let empty_call = matches!(
            tokens.get(after + 2),
            Some(Flat::Group(Delimiter::Parenthesis, true))
        );
        if empty_call && matches!(method, "load_mut" | "load_init") {
            found.push((field, method.to_owned()));
        }
    }
    // An account passed to a helper that writes it through its
    // `AccountLoader`.
    for arg in written_loader_args(block, facts) {
        let mut at = arg;
        while let Expr::Reference(r) = at {
            at = &r.expr;
        }
        let Expr::Field(field) = at else { continue };
        let Member::Named(name) = &field.member else {
            continue;
        };
        let named = match through.as_slice() {
            [this] => {
                matches!(field.base.as_ref(), Expr::Path(p) if p.path.is_ident(this.as_str()))
            }
            [ctx, accounts] => matches!(field.base.as_ref(), Expr::Field(inner)
                if matches!(&inner.member, Member::Named(m) if m == accounts.as_str())
                    && matches!(inner.base.as_ref(), Expr::Path(p) if p.path.is_ident(ctx.as_str()))),
            _ => false,
        };
        if named {
            found.push((name.to_string(), "load_mut".to_owned()));
        }
    }
    let Some(context) = facts.contexts.get_mut(&context) else {
        return;
    };
    if shared
        && found
            .iter()
            .any(|(field, _)| context.held.contains_key(field))
    {
        facts.mut_helpers.insert(sig.ident.to_string());
    }
    for (field, method) in found {
        if !context.held.contains_key(&field) {
            continue;
        }
        if method == "load_init" {
            context.load_init.insert(field);
        } else {
            context.load_mut.insert(field);
        }
    }
}

/// After every function was read: a held field written through a load
/// is held for writing, though its context gave it no `mut`.
fn settle_loads(facts: &mut Facts) {
    for context in facts.contexts.values_mut() {
        let written: Vec<String> = context
            .load_mut
            .union(&context.load_init)
            .cloned()
            .collect();
        for field in written {
            if context.zero.contains(&field) || context.exclusive.contains(&field) {
                continue;
            }
            context.exclusive.insert(field.clone());
            context.loaded_mut.insert(field);
        }
    }
}

/// A token of a flattened stream: a group appears as its delimiter, and
/// whether it is empty, ahead of the tokens inside it.
enum Flat {
    Ident(String),
    Punct(char),
    Group(Delimiter, bool),
    Literal,
}

fn flat_tokens(tokens: TokenStream) -> Vec<Flat> {
    let mut out = Vec::new();
    for tree in tokens {
        match tree {
            TokenTree::Ident(ident) => out.push(Flat::Ident(ident.to_string())),
            TokenTree::Punct(punct) => out.push(Flat::Punct(punct.as_char())),
            TokenTree::Literal(_) => out.push(Flat::Literal),
            TokenTree::Group(group) => {
                out.push(Flat::Group(group.delimiter(), group.stream().is_empty()));
                out.extend(flat_tokens(group.stream()));
            }
        }
    }
    out
}

// ---------------------------------------------------------------------
// Contexts

/// What a context's constraints can name.
struct Scope<'a> {
    facts: &'a Facts,
    context: &'a Context,
    /// Quasar `#[data(T)]` arguments, now the context's own.
    data: &'a BTreeSet<String>,
    /// Unit enum arguments, which the context takes as `EnumByte<E>`.
    bytes: &'a BTreeSet<String>,
}

/// One field of a context being rewritten.
struct FieldAt<'a> {
    scope: &'a Scope<'a>,
    name: String,
    place: String,
    holding: Option<&'a Held>,
    created: bool,
    written: bool,
    zero: bool,
    /// A check that reads the account as a token account or a mint, and
    /// so checks its owner too.
    pins_owner: bool,
    /// `token::token_program = ..`, or the same under `mint::` or
    /// `associated_token::`.
    program_given: bool,
    /// An associated token account.
    associated: bool,
}

impl FieldAt<'_> {
    /// The layout the field holds, when it has a tail.
    fn dynamic_layout(&self) -> Option<&Layout> {
        let layout = self.scope.facts.states.get(&self.holding?.layout)?;
        layout.dynamic().then_some(layout)
    }

    fn dynamic(&self) -> bool {
        self.dynamic_layout().is_some()
    }
}

enum Mapped {
    /// A layout this program declares. The flag asks for `mut`.
    Held(Type, bool),
    /// An account wrapper that takes `mut` as a flag.
    Plain(Type),
    /// A nested context.
    Nested(Type),
    /// Left as written.
    Kept,
}

fn context(s: &mut ItemStruct, facts: &Facts, notes: &mut Notes) {
    let name = s.ident.to_string();
    let info = facts.contexts.get(&name).cloned().unwrap_or_default();
    if s.generics.lifetimes().next().is_none() && !info.empty {
        s.generics = parse_quote!(<'info>);
    }
    if facts.contexts_twice.contains(&name) {
        notes.add(&name, "is declared more than once, and the translator keeps one set of facts per name: what it learned of one declaration was applied to each. Check each port against its original, or give the contexts different names before porting");
    }
    // Anchor's `#[event_cpi]` appends the event authority and the program.
    // Hopper's `event_cpi` appends the same two accounts, last. A helper
    // attribute goes after the derive that reads it.
    if let Some(at) = s.attrs.iter().position(|a| a.path().is_ident("event_cpi")) {
        s.attrs.remove(at);
        s.attrs.push(parse_quote!(#[accounts(event_cpi)]));
        notes.add(&name, "`#[event_cpi]` became `#[accounts(event_cpi)]`: Hopper appends the same two accounts last, the event authority and the program. The authority's address derives from `__hopper_event_authority`, not Anchor's `__event_authority`, so a client reads it from the new manifest. `ctx.emit_event_cpi(&event)` sends `[0xE0, 0x1E, tag, fields]`, where Anchor sent a 16-byte prefix and Borsh");
    }
    let mut data = BTreeSet::new();
    if let Some(at) = s.attrs.iter().position(|a| a.path().is_ident("data")) {
        let attr = s.attrs.remove(at);
        let fields = attr
            .parse_args::<Type>()
            .ok()
            .as_ref()
            .and_then(last_ident)
            .and_then(|ty| facts.arguments.get(&ty));
        match fields {
            Some(fields) => {
                let params = fields.iter().map(|(name, ty)| quote!(#name: #ty));
                s.attrs.push(parse_quote!(#[instruction(#(#params),*)]));
                data.extend(fields.iter().map(|(name, _)| name.to_string()));
            }
            None => notes.add(
                &name,
                "`#[data(..)]` names a type the translator did not find. Declare the arguments the constraints read with `#[instruction(name: Type, ..)]`",
            ),
        }
    }
    // Arguments the context takes as `EnumByte<E>`.
    let mut bytes = BTreeSet::new();
    for attr in &mut s.attrs {
        if attr.path().is_ident("instruction") {
            if let syn::Meta::List(list) = &mut attr.meta {
                let tokens = renamed(list.tokens.clone());
                let args = instruction_args(tokens.clone()).unwrap_or_default();
                let count = args.len();
                for (at, (argument, ty)) in args.iter().enumerate() {
                    if is_optional_string(ty) {
                        notes.add(&name, format!("the argument `{argument}: Option<String>` is `&str` here, the empty string for `None`. A constraint that read it as an `Option` reads `(!{argument}.is_empty()).then_some({argument})`"));
                    } else if is_unit_enum(ty, facts) {
                        bytes.insert(argument.to_string());
                        notes.add(&name, format!("the argument `{argument}` is `EnumByte<{}>` here, its byte: `{argument} as u8` became `{argument}.raw()`. A constraint that compares the variant reads `{argument}.get()?`. A byte that names no variant reaches the constraints, where Anchor refused it while decoding", show(ty)));
                    } else if is_byte_vec(ty) && at + 1 == count {
                        notes.add(&name, format!("the argument `{argument}: Vec<u8>` is `&[u8]` here, the rest of the instruction data, with no length before it"));
                    }
                }
                list.tokens = context_arguments(tokens, facts);
            }
        }
    }
    let scope = Scope {
        facts,
        context: &info,
        data: &data,
        bytes: &bytes,
    };
    let Fields::Named(fields) = &mut s.fields else {
        return;
    };
    // Quasar's `Remaining<W>` is the accounts after the context, which a
    // Hopper handler reads with `ctx.remaining_accounts()`.
    if let Some((field, each, writable)) = &info.remaining {
        fields.named = std::mem::take(&mut fields.named)
            .into_iter()
            .filter(|f| f.ident.as_ref().is_none_or(|ident| ident != field))
            .collect();
        let each = each.as_deref().unwrap_or("..");
        if !matches!(each, "Signer" | "UncheckedAccount") {
            notes.require(
                &format!("{name}.{field}"),
                format!("Validate each remaining account as `{each}` before use."),
            );
        }
        let checked = match (each == "Signer", *writable) {
            (true, true) => " The port checks that each one signed and is writable, where the body reads it.",
            (true, false) => " The port checks that each one signed, where the body reads it.",
            (false, true) => " The port checks that each one is writable, where the body reads it.",
            (false, false) if each == "UncheckedAccount" => "",
            (false, false) => " Each is an `AccountView`, not checked as the original's wrapper: check it before reading its data.",
        };
        notes.add(&format!("{name}.{field}"), format!("`Remaining<{each}>` is dropped: the accounts after the context are `ctx.remaining_accounts()`, which refuses one passed twice, or one the context declares, as the original did.{checked} See Remaining Accounts in docs/EXTERNAL_ACCOUNTS.md"));
    }
    // A written account is held for the whole handler, so a caller who
    // passes one account for two fields of a layout is refused at bind.
    let mut by_layout: BTreeMap<&str, Vec<(String, bool)>> = BTreeMap::new();
    for field in fields.named.iter() {
        let Some(id) = field.ident.as_ref().map(ToString::to_string) else {
            continue;
        };
        if let Some(held) = info.held.get(&id) {
            let args: Vec<Arg> = field
                .attrs
                .iter()
                .filter(|a| a.path().is_ident("account"))
                .flat_map(field_args)
                .collect();
            by_layout
                .entry(held.layout.as_str())
                .or_default()
                .push((id, writes_account(&args)));
        }
    }
    for (layout, fields) in by_layout {
        if fields.len() > 1 && fields.iter().any(|(_, written)| *written) {
            let names: Vec<String> = fields.iter().map(|(f, _)| format!("`{f}`")).collect();
            notes.add(&name, format!("{} hold `{layout}`. Passing one account for both is refused at bind, because a written account is held for the whole handler. Anchor accepted one account for a read field and a written one", names.join(" and ")));
        }
    }
    for field in &mut fields.named {
        account_field(field, &name, &scope, notes);
        // Hopper's bind checks a field before it builds the context, so a
        // private field the handler never reads, one a `has_one` names or
        // a program the context only lists, would be reported as never
        // read. A context's fields are public, as Hopper's own are.
        if matches!(field.vis, syn::Visibility::Inherited) {
            field.vis = parse_quote!(pub);
        }
    }
}

/// Whether the field's arguments write the account.
fn writes_account(args: &[Arg]) -> bool {
    args.iter().any(|a| {
        matches!(
            a.key.as_str(),
            "mut"
                | "init"
                | "init_if_needed"
                | "close"
                | "realloc"
                | "quasar_realloc"
                | "zero"
                | "zeroed"
                | "migrate"
        )
    })
}

fn account_field(field: &mut syn::Field, context: &str, scope: &Scope, notes: &mut Notes) {
    let name = field
        .ident
        .as_ref()
        .map(ToString::to_string)
        .unwrap_or_default();
    let mut args: Vec<Arg> = field
        .attrs
        .iter()
        .filter(|a| a.path().is_ident("account"))
        .flat_map(field_args)
        .collect();
    // On a token account, Anchor's `has_one = owner` compares the token
    // account's owner, which Hopper checks with `token::authority`.
    if matches!(token_field(&field.ty), Some(TokenField::Account { .. })) {
        for arg in &mut args {
            let key = match (arg.key.as_str(), text(&arg.value).as_str()) {
                ("has_one", "owner") => "token::authority",
                ("has_one", "mint") => "token::mint",
                _ => continue,
            };
            notes.add(&format!("{context}.{name}"), format!("`has_one = {}` on a token account became `{key} = {}`, which reads the same field", text(&arg.value), text(&arg.value)));
            arg.key = key.to_owned();
        }
    }
    let namespaced = |a: &&Arg| {
        ["token::", "mint::", "associated_token::"]
            .iter()
            .any(|namespace| a.key.starts_with(namespace))
    };
    let at = FieldAt {
        scope,
        place: format!("{context}.{name}"),
        holding: scope.context.held.get(&name),
        created: scope.context.created.contains(&name),
        written: writes_account(&args) || scope.context.loaded_mut.contains(&name),
        zero: args
            .iter()
            .any(|a| matches!(a.key.as_str(), "zero" | "zeroed")),
        pins_owner: args.iter().any(|a| {
            matches!(
                a.key.as_str(),
                "token::mint"
                    | "token::authority"
                    | "mint::authority"
                    | "mint::decimals"
                    | "mint::freeze_authority"
            )
        }),
        program_given: args
            .iter()
            .filter(namespaced)
            .any(|a| a.key.ends_with("::token_program")),
        associated: args.iter().any(|a| a.key.starts_with("associated_token::")),
        name,
    };
    let place = at.place.clone();
    let mut kept: Vec<TokenStream> = Vec::new();
    let mut seeded = false;
    let mut bumped = false;
    // `init` of a token account or a mint at an address no seeds derive:
    // the new account signs its own creation, as it did for the original.
    let token_type = matches!(
        token_field(&field.ty),
        Some(TokenField::Account { .. } | TokenField::Mint { .. })
    );
    if token_type
        && args.iter().any(|a| a.key == "init")
        && !args.iter().any(|a| {
            matches!(
                a.key.as_str(),
                "seeds" | "quasar_seeds" | "seeds_fn" | "signer"
            )
        })
        && !at.associated
    {
        kept.push(quote!(signer));
        notes.add(&place, "is created at an address no seeds derive, so it signs its own creation, as it did for the original. Hopper checks the signature when the context binds");
    }
    // A layout with a tail is created with room for the tail at every
    // bound, so it never grows.
    let sized_dynamic = at.dynamic_layout().zip(at.holding).filter(|_| at.created);
    let resized = args.iter().any(|a| {
        matches!(
            a.key.as_str(),
            "realloc"
                | "quasar_realloc"
                | "realloc::payer"
                | "realloc_payer"
                | "realloc::zero"
                | "realloc_zero"
        )
    });
    if at.dynamic() && resized {
        let path = at
            .holding
            .map(|holding| show(&holding.path))
            .unwrap_or_default();
        notes.add(&place, format!("`realloc` is dropped: Hopper creates an account with a tail at its full size, `{path}::ALLOC_SPACE`, room for each tail field at its bound, so the account never grows. Its creator pays that rent up front"));
    }
    for arg in &args {
        let value = &arg.value;
        if at.dynamic() && (arg.key.starts_with("realloc") || arg.key == "quasar_realloc") {
            continue;
        }
        match arg.key.as_str() {
            "mut" => {
                if arg.error.is_some() {
                    notes.add(&place, "`mut @ ..`: Hopper's `mut` takes no error, so a read-only account is refused with Hopper's code");
                }
            }
            "signer" => {
                kept.push(quote!(signer));
                if arg.error.is_some() {
                    notes.add(&place, "`signer @ ..`: Hopper's `signer` takes no error, so a missing signature is refused with Hopper's code");
                }
            }
            "init" => kept.push(quote!(init)),
            // Anchor's `load_init()` refused an account that was there
            // already, so a context it alone read created the account once.
            "init_if_needed" if at.holding.is_some() && scope.context.load_init.contains(&at.name) => {
                if scope.context.load_mut.contains(&at.name) {
                    kept.push(quote!(init_if_needed));
                    notes.require(&place, "The original uses both `load_init()` and `load_mut()`. Separate creation from updates so an existing account cannot be initialized again.");
                } else {
                    kept.push(quote!(init));
                    notes.add(&place, "`init_if_needed` became `init`. The handlers read the account only through `load_init()`, which refused one that was there already, so the original created it once and refused every later call. Hopper's `init_if_needed` takes an existing account as it is, and the handler would write over it. `init` refuses an existing account when the context binds, with the System program's error where Anchor gave `AccountDiscriminatorAlreadySet`");
                }
            }
            "init_if_needed" => kept.push(quote!(init_if_needed)),
            "payer" => {
                kept.push(quote!(payer = #value));
                if let Some((_, holding)) = sized_dynamic.filter(|_| !args.iter().any(|a| a.key == "space")) {
                    let path = &holding.path;
                    kept.push(quote!(space = #path::ALLOC_SPACE));
                    notes.add(&place, format!("is created with `space = {}::ALLOC_SPACE`: the fixed fields after Hopper's 16-byte header, and room for the tail at every bound", show(path)));
                }
            }
            "space" => space(value, &at, &mut kept, notes),
            "seeds" | "quasar_seeds" => {
                seeded = true;
                seeds(arg, &field.ty, &at, &mut kept, notes);
            }
            "bump" => {
                bumped = true;
                kept.push(bump(value, &at, notes));
            }
            "seeds::program" => {
                // Anchor derives under `.key()` of what it is given: for an
                // account of the context, its address.
                let program = match syn::parse2::<syn::Ident>(value.clone()) {
                    Ok(account) if scope.context.names.contains(&account.to_string()) => {
                        quote!(*#account.address())
                    }
                    _ => rewrite(value, scope),
                };
                kept.push(quote!(seeds::program = #program));
            }
            "has_one" => kept.push(with_error(quote!(has_one = #value), &arg.error)),
            "address" => address(arg, &at, &mut kept),
            "owner" => owner(arg, &at, &mut kept),
            "constraint" => {
                let check = rewrite(value, scope);
                kept.push(with_error(quote!(constraint = #check), &arg.error));
            }
            "close" => {
                kept.push(quote!(close = #value));
                notes.add(&place, CLOSE);
            }
            "realloc" => {
                let size = sized(value, scope.facts);
                kept.push(quote!(realloc = #size));
                notes.add(&place, "`realloc` is kept. Check the size: a Hopper layout counts a 16-byte header where Anchor counted 8");
            }
            "realloc::payer" | "realloc_payer" => kept.push(quote!(realloc::payer = #value)),
            "realloc::zero" | "realloc_zero" if text(value) == "false" => {
                kept.push(quote!(realloc::zero = true));
                notes.add(&place, "`realloc::zero = false` became `true`: Hopper always zero-fills the bytes an account grows by. Those bytes read as zero in the original too, unless it shrank the account and grew it again in one instruction");
            }
            "realloc::zero" | "realloc_zero" => kept.push(if value.is_empty() {
                quote!(realloc::zero)
            } else {
                quote!(realloc::zero = #value)
            }),
            "quasar_realloc" => notes.require(&place, "`realloc(..)` is not carried over. Hopper resizes with `realloc = <size>, realloc::payer = <account>`: see docs/COLLECTIONS_AND_RESIZING.md"),
            "zero" | "zeroed" => kept.push(quote!(zero)),
            "migrate" => notes.require(&place, "`migrate(..)` is not carried over. Hopper migrates with `migrate(from = OldLayout, with = transform)`: see docs/PROGRAM_MIGRATION.md"),
            "executable" => kept.push(quote!(executable)),
            "rent_exempt" => kept.push(quote!(rent_exempt = #value)),
            key if ["token::", "mint::", "associated_token::"]
                .iter()
                .any(|namespace| key.starts_with(namespace)) =>
            {
                let path: TokenStream = key.parse().unwrap_or_default();
                // A sibling's bare name is that account's address. Any other
                // expression sees the siblings as account views.
                let value = rewrite(value, scope);
                if matches!(key, "token::mint" | "token::authority") {
                    kept.push(with_error(quote!(#path = #value), &arg.error));
                } else {
                    kept.push(quote!(#path = #value));
                    if arg.error.is_some() {
                        notes.add(&place, format!("`{key} = .. @ ..`: Hopper's `{key}` takes no error, so a mismatch is refused with Hopper's code"));
                    }
                }
            }
            "dup" => notes.add(&place, "`dup` is not carried over. Hopper names the field an account may repeat: `dup = other_field`"),
            other => notes.require(&place, format!("Restore the account constraint `{other}` and its error before using this field.")),
        }
    }
    if scope.context.loaded_mut.contains(&at.name) {
        notes.add(&place, "has no `mut`, and a handler writes it through `load_mut()`, which checked that it was writable when the handler ran. It is held for writing now, and Hopper checks that when the context binds: a call that passes it read-only is refused before any handler runs, even one that only reads it");
    }
    if scope.context.load_init.contains(&at.name) && !at.created && !at.zero {
        notes.require(&place, "The original `load_init()` refused an existing discriminator. Require a new or zeroed account before writing this field.");
    }
    if seeded && !bumped {
        let stored = at.holding.is_some_and(|holding| {
            quasar_stored_bump(&args, holding, at.created, scope.facts)
                && scope
                    .facts
                    .states
                    .get(&holding.layout)
                    .is_some_and(|layout| layout.bump.as_deref() == Some("bump"))
        });
        kept.push(if stored {
            quote!(bump = stored)
        } else {
            quote!(bump)
        });
    }
    match map_type(&field.ty, &at, &mut kept, notes) {
        Mapped::Held(ty, flag) => {
            if flag && at.written {
                kept.insert(0, quote!(mut));
            }
            field.ty = ty;
        }
        Mapped::Plain(ty) => {
            if at.written {
                kept.insert(0, quote!(mut));
            }
            field.ty = ty;
        }
        Mapped::Nested(ty) => {
            field.ty = ty;
            field.attrs.push(parse_quote!(#[composite]));
            if !kept.is_empty() {
                notes.add(&place, "the constraints on this nested context are left in place, where Hopper refuses them: move each onto a field of the nested context");
            }
        }
        Mapped::Kept => {
            if at.written {
                kept.insert(0, quote!(mut));
            }
        }
    }
    field.attrs.retain(|a| !a.path().is_ident("account"));
    if !kept.is_empty() {
        let kept = known_names(renamed(quote!(#(#kept),*)), scope.facts);
        field.attrs.push(parse_quote!(#[account(#kept)]));
    }
}

fn with_error(base: TokenStream, error: &Option<TokenStream>) -> TokenStream {
    match error {
        Some(error) => quote!(#base @ #error),
        None => base,
    }
}

fn program_marker(program: &Type) -> Option<Type> {
    Some(match last_ident(program)?.as_str() {
        "System" | "SystemProgram" => parse_quote!(System),
        "Token" | "TokenProgram" => parse_quote!(TokenId),
        "Token2022" | "Token2022Program" => parse_quote!(Token2022Id),
        "AssociatedToken" | "AssociatedTokenProgram" => parse_quote!(AssociatedTokenId),
        _ => return None,
    })
}

fn map_type(ty: &Type, at: &FieldAt, kept: &mut Vec<TokenStream>, notes: &mut Notes) -> Mapped {
    let place = at.place.as_str();
    let Some(head) = last_ident(ty) else {
        notes.add(place, format!("`{}` is left as written", show(ty)));
        return Mapped::Kept;
    };
    let args = type_args(ty);
    match head.as_str() {
        "Option" => match args.first() {
            Some(inner) => match map_type(inner, at, kept, notes) {
                Mapped::Held(t, flag) => Mapped::Held(parse_quote!(Option<#t>), flag),
                Mapped::Plain(t) => Mapped::Plain(parse_quote!(Option<#t>)),
                other => other,
            },
            None => Mapped::Kept,
        },
        "Box" => match args.first() {
            Some(inner) => map_type(inner, at, kept, notes),
            None => Mapped::Kept,
        },
        "Signer" => Mapped::Plain(parse_quote!(Signer<'info>)),
        "SystemAccount" => Mapped::Plain(parse_quote!(SystemAccount<'info>)),
        "UncheckedAccount" | "AccountInfo" => Mapped::Plain(parse_quote!(UncheckedAccount<'info>)),
        "Program" => match args.last().and_then(|p| program_marker(p)) {
            Some(marker) => Mapped::Plain(parse_quote!(Program<'info, #marker>)),
            None => {
                notes.add(place, format!("`{}` is left as written. Hopper names a program with a marker type that implements `ProgramId`", show(ty)));
                // Quasar's wrappers take no lifetime, and Hopper's do.
                match args.last() {
                    Some(program) if type_lifetime(ty).is_none() => {
                        Mapped::Plain(parse_quote!(Program<'info, #program>))
                    }
                    _ => Mapped::Kept,
                }
            }
        },
        "Interface"
            if args.last().and_then(|a| last_ident(a)).as_deref() == Some("TokenInterface") =>
        {
            Mapped::Plain(parse_quote!(Interface<'info, TokenPrograms>))
        }
        "Sysvar" => {
            match args
                .last()
                .and_then(|a| last_ident(a))
                .and_then(|name| sysvar_address(&name))
            {
                Some(address) => {
                    kept.push(quote!(address = #address));
                    notes.add(place, "a sysvar account became `UncheckedAccount` with its address checked. Hopper reads sysvars with `Clock::get()` and `Rent::get()`: drop the account unless the interface needs it");
                }
                None => notes.require(
                    place,
                    format!(
                        "Check the address and data for `{}` before using this sysvar.",
                        show(ty)
                    ),
                ),
            }
            Mapped::Plain(parse_quote!(UncheckedAccount<'info>))
        }
        "Account" | "AccountLoader" | "InterfaceAccount" | "Pda" => {
            if let Some(holding) = at.holding {
                let path = &holding.path;
                if head == "AccountLoader" {
                    let shown = show(path);
                    if at.zero {
                        notes.add(place, format!("`AccountLoader` became `Account<'info, {shown}>`, which reads the layout through `load()?` and writes it through `load_mut()?` once the handler has written the header"));
                    } else {
                        notes.add(&holding.layout, format!("a context held it with `AccountLoader`, which became `State` where the context reads it and `StateMut` where it writes it. Both hold the layout in place from the bind, as every Hopper layout is zero-copy: the handlers read and write its fields with no `load()?`, `load_mut()?` or `load_init()?`. A constraint still reads it through `x.load::<{shown}>()?`, and a field that arrives zeroed is held as `Account`, which keeps `load()?` and `load_mut()?`"));
                    }
                }
                // A layout with a tail is read through the account, which
                // its tail methods take; `init` implies `mut`.
                if at.dynamic() {
                    return Mapped::Held(parse_quote!(Account<'info, #path>), !at.created);
                }
                return if at.zero {
                    Mapped::Held(parse_quote!(Account<'info, #path>), true)
                } else if at.written {
                    Mapped::Held(parse_quote!(StateMut<'info, #path>), false)
                } else {
                    Mapped::Held(parse_quote!(State<'info, #path>), false)
                };
            }
            // Quasar's `Pda<UncheckedAccount, Seeds>` holds no data.
            if head == "Pda" {
                if let Some(inner) = args.first() {
                    if account_type(inner).is_none() {
                        return map_type(inner, at, kept, notes);
                    }
                }
            }
            let inner = account_type(ty).and_then(last_ident);
            let facts = at.scope.facts;
            match inner.as_deref() {
                Some(token @ ("TokenAccount" | "Mint")) => {
                    let what = if token == "Mint" {
                        "mint"
                    } else {
                        "token account"
                    };
                    let either: TokenStream = quote!(
                        owner_any = [
                            hopper::token::TOKEN_PROGRAM_ID,
                            hopper::token::TOKEN_2022_PROGRAM_ID
                        ]
                    );
                    if head == "InterfaceAccount" {
                        interface_token(at, what, token == "Mint", either, kept, notes);
                    } else if !at.created && !at.pins_owner {
                        kept.push(quote!(owner = hopper::token::TOKEN_PROGRAM_ID));
                    }
                    if !at.created {
                        let field = format_ident!("{}", at.name);
                        let check = if token == "Mint" {
                            quote!(hopper::token::require_initialized_mint)
                        } else {
                            quote!(hopper::token::require_initialized_token_account)
                        };
                        kept.push(quote!(constraint = { #check(#field)?; true }));
                        notes.add(place, format!("The {what} is an `UncheckedAccount` with owner, layout and initialization checks. Set any extension policy the instruction requires."));
                    }
                    Mapped::Plain(parse_quote!(UncheckedAccount<'info>))
                }
                Some(name) if facts.twice.contains(name) => {
                    notes.add(place, format!("two layouts are named `{name}`, and the translator cannot tell which this is. The type is left as written"));
                    Mapped::Kept
                }
                Some(name) if facts.states.get(name).is_some_and(|l| l.owner.is_some()) => {
                    let owner = facts.states.get(name).and_then(|l| l.owner.clone());
                    kept.push(quote!(owner = #owner));
                    notes.require(place, format!("The owner check is present. Validate the external `{name}` layout with an overlay. See docs/EXTERNAL_ACCOUNTS.md."));
                    Mapped::Plain(parse_quote!(UncheckedAccount<'info>))
                }
                _ => {
                    notes.require(place, format!("Restore the owner and layout checks for `{}`. See docs/EXTERNAL_ACCOUNTS.md.", show(ty)));
                    Mapped::Plain(parse_quote!(UncheckedAccount<'info>))
                }
            }
        }
        "Remaining" => {
            let each = args.first().map(|w| show(*w)).unwrap_or_default();
            let signer = if args.first().and_then(|w| last_ident(w)).as_deref() == Some("Signer") {
                " Check that each one signed: `ctx.remaining_accounts()` does not."
            } else {
                ""
            };
            notes.add(place, format!("`Remaining<{each}>` is left as written: remove the field. The original read each account after the context as `{each}` and refused one passed twice. `ctx.remaining_accounts()` refuses repeats too.{signer} See Remaining Accounts in docs/EXTERNAL_ACCOUNTS.md"));
            Mapped::Kept
        }
        other if at.scope.facts.contexts.contains_key(other) => {
            let mut nested = bare(ty);
            let empty = at.scope.facts.contexts.get(other).is_some_and(|c| c.empty);
            if let (Type::Path(p), false) = (&mut nested, empty) {
                if let Some(last) = p.path.segments.last_mut() {
                    last.arguments = PathArguments::AngleBracketed(parse_quote!(<'info>));
                }
            }
            Mapped::Nested(nested)
        }
        _ => {
            notes.add(place, format!("`{}` is left as written", show(ty)));
            Mapped::Kept
        }
    }
}

/// An `InterfaceAccount` token account or mint, which either token
/// program may own. A check reads it under the program that owns it, as
/// the original did, and a creation goes to the token program the caller
/// passes, as the original's did.
fn interface_token(
    at: &FieldAt,
    what: &str,
    mint: bool,
    either: TokenStream,
    kept: &mut Vec<TokenStream>,
    notes: &mut Notes,
) {
    let namespace = if at.associated {
        "associated_token"
    } else if mint {
        "mint"
    } else {
        "token"
    };
    let key: TokenStream = format!("{namespace}::token_program")
        .parse()
        .unwrap_or_default();
    if !at.created {
        kept.push(either);
        if at.pins_owner && !at.program_given {
            let field = format_ident!("{}", at.name);
            kept.push(quote!(#key = #field.read_owner()));
        }
        return;
    }
    if at.program_given {
        return;
    }
    let programs: Vec<&String> = at
        .scope
        .context
        .tokens
        .iter()
        .filter(|(_, kind)| matches!(kind, TokenField::Program(_)))
        .map(|(field, _)| field)
        .collect();
    match programs.as_slice() {
        [program] => {
            let program = format_ident!("{program}");
            kept.push(quote!(#key = #program));
        }
        _ => notes.require(&at.place, format!("the {what} is created under SPL Token: the context has no single token program field to create it under. Add `{namespace}::token_program = <field>` to create it under the program the caller passes")),
    }
}

/// An expression in a constraint, an address or a bump: the accounts it
/// names are bound as `&AccountView`, so their data is read through
/// `load`.
fn rewrite(value: &TokenStream, scope: &Scope) -> TokenStream {
    match syn::parse2::<Expr>(value.clone()) {
        Ok(mut expr) => {
            DataSeed::new(scope).visit_expr_mut(&mut expr);
            renamed(expr.to_token_stream())
        }
        Err(_) => value.clone(),
    }
}

fn reads_siblings(value: &TokenStream, scope: &Scope) -> bool {
    let words = words(value);
    scope.context.names.iter().any(|name| words.contains(name))
}

fn address(arg: &Arg, at: &FieldAt, kept: &mut Vec<TokenStream>) {
    let value = &arg.value;
    if reads_siblings(value, at.scope) {
        // `address = config.treasury`: Hopper's `address` sees no other
        // account, a constraint does.
        let expected = rewrite(value, at.scope);
        let field = format_ident!("{}", at.name);
        kept.push(with_error(
            quote!(constraint = *#field.address() == #expected),
            &arg.error,
        ));
    } else {
        kept.push(with_error(quote!(address = #value), &arg.error));
    }
}

fn owner(arg: &Arg, at: &FieldAt, kept: &mut Vec<TokenStream>) {
    let value = &arg.value;
    let program = matches!(
        text(value).as_str(),
        "crate::ID" | "ID" | "id()" | "crate::id()" | "program_id" | "crate::ID_CONST"
    );
    if at.holding.is_some() && program {
        // `State` already checks that this program owns the account.
        return;
    }
    if at.holding.is_some() || reads_siblings(value, at.scope) {
        // Anchor tested this owner on top of its own program-id check.
        let program = rewrite(value, at.scope);
        let field = format_ident!("{}", at.name);
        kept.push(with_error(
            quote!(constraint = #field.owned_by(&(#program))),
            &arg.error,
        ));
    } else {
        kept.push(with_error(quote!(owner = #value), &arg.error));
    }
}

fn literal_sum(expr: &Expr) -> bool {
    match expr {
        Expr::Lit(lit) => matches!(lit.lit, syn::Lit::Int(_)),
        Expr::Paren(p) => literal_sum(&p.expr),
        Expr::Binary(b) => {
            matches!(b.op, BinOp::Add(_) | BinOp::Sub(_) | BinOp::Mul(_))
                && literal_sum(&b.left)
                && literal_sum(&b.right)
        }
        _ => false,
    }
}

/// A size expression with Anchor's sizes in Hopper's terms.
fn sized(value: &TokenStream, facts: &Facts) -> TokenStream {
    match syn::parse2::<Expr>(value.clone()) {
        Ok(mut size) => {
            Sizes { facts }.visit_expr_mut(&mut size);
            size.to_token_stream()
        }
        Err(_) => value.clone(),
    }
}

fn space(value: &TokenStream, at: &FieldAt, kept: &mut Vec<TokenStream>, notes: &mut Notes) {
    let Ok(mut size) = syn::parse2::<Expr>(value.clone()) else {
        kept.push(quote!(space = #value));
        return;
    };
    Sizes {
        facts: at.scope.facts,
    }
    .visit_expr_mut(&mut size);
    let Some(holding) = at.holding else {
        kept.push(quote!(space = #size));
        return;
    };
    let path = &holding.path;
    if at.dynamic() {
        kept.push(quote!(space = #path::ALLOC_SPACE));
        notes.add(&at.place, format!("`space = {}` became `{}::ALLOC_SPACE`: the fixed fields after Hopper's 16-byte header, and room for the tail at every bound", show(value), show(path)));
        return;
    }
    let own: Expr = parse_quote!(#path::LEN);
    if text(&size) == text(&own) {
        return;
    }
    // A hand-counted size: Anchor's 8-byte discriminator and the fields,
    // and any bytes reserved after them.
    let fields = at
        .scope
        .facts
        .states
        .get(&holding.layout)
        .and_then(|layout| layout.size);
    if let (Some(total), Some(fields)) = (evaluate(&size), fields) {
        let layout = fields + 8;
        if total == layout {
            notes.add(&at.place, format!("`space = {}` is dropped: it is the original layout's size, and Hopper sizes the account from its layout, `{}::LEN`", show(value), show(path)));
            return;
        }
        if total > layout {
            let extra = proc_macro2::Literal::u128_unsuffixed(total - layout);
            notes.add(&at.place, format!("`space = {}` became `{}::LEN + {extra}`: the layout and the bytes the original reserved after it", show(value), show(path)));
            kept.push(quote!(space = #path::LEN + #extra));
            return;
        }
    }
    if literal_sum(&size) {
        notes.add(&at.place, format!("`space = {}` is dropped: Hopper sizes the account from its layout, `{}::LEN`, which counts a 16-byte header. Add `space = ..` back if the original reserved bytes after the fields", show(value), show(path)));
        return;
    }
    notes.add(&at.place, format!("`space` is kept as `{}`. Check it against `{}::LEN`, which counts Hopper's 16-byte header", show(&size), show(path)));
    kept.push(quote!(space = #size));
}

/// The recipe a Quasar `Pda<W, S>` names: `S`'s, or the layout's.
fn pda_recipe<'a>(ty: &Type, facts: &'a Facts) -> Option<&'a Vec<Part>> {
    let mut ty = ty;
    while matches!(last_ident(ty).as_deref(), Some("Option" | "Box")) {
        ty = type_args(ty).first()?;
    }
    if last_ident(ty).as_deref() == Some("Pda") {
        let args = type_args(ty);
        if let Some(seeds) = args.get(1) {
            return facts.recipes.get(&last_ident(seeds)?);
        }
    }
    facts.recipes.get(&last_ident(account_type(ty)?)?)
}

fn seeds(arg: &Arg, ty: &Type, at: &FieldAt, kept: &mut Vec<TokenStream>, notes: &mut Notes) {
    let place = at.place.as_str();
    let scope = at.scope;
    if arg.key == "seeds" && !arg.value.is_empty() {
        let value = &arg.value;
        match syn::parse2::<syn::ExprArray>(value.clone()) {
            Ok(array) => {
                let list: Vec<Expr> = array
                    .elems
                    .iter()
                    .map(|e| seed(e, scope, place, notes))
                    .collect();
                kept.push(quote!(seeds = [#(#list),*]));
            }
            Err(_) if reads_siblings(value, scope) => {
                kept.push(quote!(seeds = #value));
                notes.add(place, "`seeds = <expression>` is left as written. It names another account, and Hopper's `seeds_fn` sees none: write the seeds as a list, `seeds = [..]`");
            }
            Err(_) => {
                kept.push(quote!(seeds_fn = #value));
                notes.add(place, "`seeds = <expression>` became `seeds_fn = <expression>`, Hopper's form for a seed list a function builds. Check that it gives the same list");
            }
        }
        return;
    }
    let Some(recipe) = pda_recipe(ty, scope.facts) else {
        notes.require(place, "the seeds come from a type whose `#[seeds(..)]` the translator did not find. Write them as `seeds = [..]`: until then the address is not checked");
        return;
    };
    // Bare `seeds` names each seed by name: the account's own field, else
    // the account or the argument of that name.
    let by_name = arg.key == "seeds";
    let mut values = Vec::new();
    for piece in pieces(arg.value.clone()) {
        match syn::parse2::<Expr>(piece.clone()) {
            Ok(value) => values.push(value),
            Err(_) => notes.require(
                place,
                format!("Restore the unrecognized PDA seed `{piece}`."),
            ),
        }
    }
    let mut given = values.into_iter();
    let mut list: Vec<Expr> = Vec::new();
    for part in recipe {
        match part {
            Part::Fixed(tokens) => match syn::parse2::<Expr>(tokens.clone()) {
                Ok(expr) => list.push(expr),
                Err(_) => notes.require(place, format!("the seed `{tokens}` is not an expression")),
            },
            Part::Named { name, integer } => {
                let value = if by_name {
                    named_seed(name, at)
                } else {
                    given.next()
                };
                let Some(value) = value else {
                    notes.require(place, format!("the seed `{name}` has no value the translator could find. Add it to `seeds = [..]`"));
                    continue;
                };
                list.push(if *integer && !text(&value).ends_with("to_le_bytes()") {
                    parse_quote!(#value.to_le_bytes())
                } else {
                    value
                });
            }
        }
    }
    if given.next().is_some() {
        notes.require(
            place,
            "the seeds list more values than the recipe names. Check `seeds = [..]`",
        );
    }
    let list: Vec<Expr> = list.iter().map(|e| seed(e, scope, place, notes)).collect();
    kept.push(quote!(seeds = [#(#list),*]));
}

fn named_seed(name: &str, at: &FieldAt) -> Option<Expr> {
    let scope = at.scope;
    let ident = format_ident!("{name}");
    if let Some(holding) = at.holding {
        if scope
            .facts
            .states
            .get(&holding.layout)
            .and_then(|l| l.kind(name))
            .is_some()
        {
            let field = format_ident!("{}", at.name);
            return Some(parse_quote!(#field.#ident));
        }
    }
    (scope.context.names.iter().any(|n| n == name) || scope.data.contains(name))
        .then(|| parse_quote!(#ident))
}

fn bump(value: &TokenStream, at: &FieldAt, notes: &mut Notes) -> TokenStream {
    if value.is_empty() {
        return quote!(bump);
    }
    if at.created {
        notes.add(&at.place, "`bump = ..` on an account created here became `bump`: Hopper finds the canonical bump at creation, the only bump the original accepted there");
        return quote!(bump);
    }
    let layout = at
        .holding
        .and_then(|h| at.scope.facts.states.get(&h.layout));
    if let (Some(name), Some(layout)) = (own_field(value, &at.name, layout), layout) {
        if layout.bump.as_deref() == Some(name.as_str()) {
            return quote!(bump = stored);
        }
    }
    let read = rewrite(value, at.scope);
    if text(&read) != text(value) {
        notes.add(
            &at.place,
            "the bump is read from account data with `load`. Check it",
        );
    }
    quote!(bump = #read)
}

/// One seed as Hopper writes it: the account's name for its key, and
/// `account.field` read from the account's data.
fn seed(expr: &Expr, scope: &Scope, place: &str, notes: &mut Notes) -> Expr {
    let mut inner = expr;
    loop {
        match inner {
            Expr::Reference(r) => inner = &r.expr,
            Expr::Paren(p) => inner = &p.expr,
            Expr::MethodCall(call)
                if call.args.is_empty()
                    && matches!(
                        call.method.to_string().as_str(),
                        "as_ref"
                            | "key"
                            | "address"
                            | "as_bytes"
                            | "to_bytes"
                            | "as_array"
                            | "to_account_info"
                    ) =>
            {
                inner = &call.receiver;
            }
            Expr::Field(field) if info_key(field, scope).is_some() => inner = &field.base,
            _ => break,
        }
    }
    if let Expr::Path(p) = inner {
        if p.path
            .get_ident()
            .is_some_and(|i| scope.context.names.contains(&i.to_string()))
        {
            return inner.clone();
        }
    }
    let mut read = DataSeed::new(scope);
    let mut rewritten = expr.clone();
    read.visit_expr_mut(&mut rewritten);
    if read.foreign {
        notes.add(place, "a seed reads the data of another program's account, which Hopper does not decode at bind. Read it in the handler, or keep it in this program's layout");
    }
    if read.loaded {
        notes.add(place, SEED_READ);
    }
    if let Some(constant) = constant_ref(&rewritten, scope) {
        return constant;
    }
    lasting(rewritten)
}

/// The constant under a seed `ID.as_ref()`. An address is both `[u8]` and
/// `[u8; 32]`, so the call names no one type, and the derive reads every
/// seed as bytes: the constant alone is the seed. A path that names an
/// argument or an account of the context keeps its call: a bounded string
/// is bytes only through `str`.
fn constant_ref(expr: &Expr, scope: &Scope) -> Option<Expr> {
    let at = match expr {
        Expr::Reference(r) if r.mutability.is_none() => r.expr.as_ref(),
        other => other,
    };
    let Expr::MethodCall(call) = unparen(at) else {
        return None;
    };
    if call.method != "as_ref" || !call.args.is_empty() || call.turbofish.is_some() {
        return None;
    }
    let Expr::Path(p) = unparen(&call.receiver) else {
        return None;
    };
    let given = p.path.get_ident().is_some_and(|ident| {
        let name = ident.to_string();
        scope.context.arg_names.contains(&name)
            || scope.data.contains(&name)
            || scope.context.names.contains(&name)
    });
    (p.qself.is_none() && !given).then(|| Expr::Path(p.clone()))
}

/// Hopper's derive binds each seed as `let seed = &(expr);`, which keeps
/// only the value of `expr` alive to the end of the binding. A slice of a
/// temporary array, as in Anchor's `n.to_le_bytes().as_ref()`, borrows an
/// array that dies first, so the seed borrows the array itself,
/// `&n.to_le_bytes()`. An address read through a load of another
/// account borrows the load's guard, so the seed copies its bytes out.
fn lasting(expr: Expr) -> Expr {
    let at = match &expr {
        Expr::Reference(r) if r.mutability.is_none() => r.expr.as_ref(),
        other => other,
    };
    let Expr::MethodCall(call) = unparen(at) else {
        return expr;
    };
    if !call.args.is_empty() {
        return expr;
    }
    let receiver = &call.receiver;
    let owned = matches!(unparen(receiver), Expr::MethodCall(m)
        if m.args.is_empty()
            && matches!(m.method.to_string().as_str(), "to_le_bytes" | "to_be_bytes" | "to_ne_bytes" | "to_bytes"));
    match call.method.to_string().as_str() {
        "as_ref" | "as_slice" if owned => parse_quote!(&#receiver),
        "as_array" if loads(receiver) => parse_quote!(&#receiver.to_bytes()),
        _ => expr,
    }
}

/// Whether `expr` reads through a load of an account, whose guard lives
/// to the end of the statement only.
fn loads(expr: &Expr) -> bool {
    match expr {
        Expr::MethodCall(m) => m.method == "load" || loads(&m.receiver),
        Expr::Field(f) => loads(&f.base),
        Expr::Try(t) => loads(&t.expr),
        Expr::Paren(p) => loads(&p.expr),
        _ => false,
    }
}

/// Anchor's `x.key` and `x.to_account_info().key`, for an account `x` of
/// the context: the account, when the field is the address its
/// `AccountInfo` holds and not a field of `x`'s layout.
fn info_key(field: &syn::ExprField, scope: &Scope) -> Option<syn::Ident> {
    if scope.facts.quasar || !matches!(&field.member, Member::Named(m) if m == "key") {
        return None;
    }
    let mut base = field.base.as_ref();
    let mut viewed = false;
    loop {
        match base {
            Expr::Paren(p) => base = &p.expr,
            Expr::MethodCall(m) if m.args.is_empty() && m.method == "to_account_info" => {
                viewed = true;
                base = &m.receiver;
            }
            _ => break,
        }
    }
    let Expr::Path(p) = base else { return None };
    let ident = p.path.get_ident()?;
    let name = ident.to_string();
    if !scope.context.names.contains(&name) {
        return None;
    }
    // `Account`, `InterfaceAccount` and `Sysvar` deref to their data, so
    // `.key` on one is a field of it, never the address.
    (viewed || scope.context.infos.contains(&name)).then(|| ident.clone())
}

/// Rewrites an expression in a context's attributes, where each account
/// it names is a `&AccountView`.
struct DataSeed<'a> {
    scope: &'a Scope<'a>,
    loaded: bool,
    foreign: bool,
}

impl<'a> DataSeed<'a> {
    fn new(scope: &'a Scope<'a>) -> Self {
        DataSeed {
            scope,
            loaded: false,
            foreign: false,
        }
    }

    fn sibling(&self, expr: &Expr) -> Option<String> {
        let Expr::Path(p) = expr else { return None };
        let name = p.path.get_ident()?.to_string();
        self.scope.context.names.contains(&name).then_some(name)
    }

    /// The type a read of an account's data was declared with: the layout
    /// of `x.load::<T>()?`, a field of it or of a pod inside it, or an
    /// element of an array.
    fn seed_type(&self, expr: &Expr) -> Option<Type> {
        match expr {
            Expr::Paren(p) => self.seed_type(&p.expr),
            Expr::Try(tried) => {
                let Expr::MethodCall(call) = tried.expr.as_ref() else {
                    return None;
                };
                if call.method != "load" || !call.args.is_empty() {
                    return None;
                }
                let account = self.sibling(&call.receiver)?;
                let layout = format_ident!("{}", self.scope.context.held.get(&account)?.layout);
                Some(parse_quote!(#layout))
            }
            Expr::Field(field) => {
                let Member::Named(name) = &field.member else {
                    return None;
                };
                let owner = last_ident(&self.seed_type(&field.base)?)?;
                self.scope
                    .facts
                    .field_type(&owner, &name.to_string())
                    .cloned()
            }
            Expr::Index(index) if !matches!(peeled(&index.index), Expr::Range(_)) => {
                match self.seed_type(&index.expr)? {
                    Type::Array(array) => Some(*array.elem),
                    _ => None,
                }
            }
            // A struct argument, read in place.
            Expr::Path(p) => {
                let name = p.path.get_ident()?.to_string();
                let declared = format_ident!("{}", self.scope.context.arg_structs.get(&name)?);
                Some(parse_quote!(#declared))
            }
            _ => None,
        }
    }

    /// Whether `expr` reads a field of a struct argument of the context.
    fn argument_field(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Path(p) => p.path.get_ident().is_some_and(|name| {
                self.scope
                    .context
                    .arg_structs
                    .contains_key(&name.to_string())
            }),
            Expr::Field(field) => self.argument_field(&field.base),
            Expr::Index(index) => self.argument_field(&index.expr),
            Expr::Paren(p) => self.argument_field(&p.expr),
            _ => false,
        }
    }
}

impl VisitMut for DataSeed<'_> {
    fn visit_expr_mut(&mut self, expr: &mut Expr) {
        let owner = |receiver: &Expr| {
            let account = self.sibling(loaded(receiver).unwrap_or(receiver))?;
            Some(self.scope.context.held.get(&account)?.layout.clone())
        };
        if let Some(read) = accessor_call(expr, self.scope.facts, owner) {
            *expr = read;
        }
        // Anchor's zero-copy `x.load()?`: the account, whose fields are
        // read below.
        match expr {
            Expr::Field(field) => {
                if let Some(account) = loaded(&field.base).filter(|r| self.sibling(r).is_some()) {
                    *field.base = account.clone();
                }
            }
            Expr::MethodCall(call) => {
                let held = loaded(&call.receiver)
                    .and_then(|r| self.sibling(r))
                    .and_then(|account| self.scope.context.held.get(&account));
                if let Some(held) = held {
                    let (account, path) = (loaded(&call.receiver).cloned(), &held.path);
                    if let Some(account) = account {
                        *call.receiver = parse_quote!(#account.load::<#path>()?);
                        self.loaded = true;
                    }
                } else if let Some(held) = self
                    .sibling(&call.receiver)
                    .and_then(|account| self.scope.context.held.get(&account))
                {
                    // A method of the layout's own impl, which Anchor reached
                    // through the account's deref to its data. `key` and
                    // `to_account_info` are the account's own.
                    let method = call.method.to_string();
                    if !matches!(method.as_str(), "key" | "to_account_info")
                        && self
                            .scope
                            .facts
                            .methods
                            .contains(&(held.layout.clone(), method))
                    {
                        let (account, path) = (call.receiver.clone(), &held.path);
                        *call.receiver = parse_quote!(#account.load::<#path>()?);
                        self.loaded = true;
                    }
                }
            }
            _ => {}
        }
        // A unit enum argument is its byte here: `side as u8` reads it.
        if let Expr::Cast(cast) = expr {
            let byte = matches!(cast.ty.as_ref(), Type::Path(p) if p.path.is_ident("u8"));
            if let Expr::Path(p) = peeled(&cast.expr) {
                if let Some(name) = p
                    .path
                    .get_ident()
                    .filter(|name| byte && self.scope.bytes.contains(&name.to_string()))
                {
                    let name = name.clone();
                    *expr = parse_quote!(#name.raw());
                    return;
                }
            }
        }
        // Anchor's `x.key`: the address.
        if let Expr::Field(field) = expr {
            if let Some(account) = info_key(field, self.scope) {
                *expr = parse_quote!(#account.address());
                return;
            }
        }
        // Quasar `#[data(T)]`: `data.amount` is the instruction argument.
        if let Expr::Field(field) = expr {
            if matches!(field.base.as_ref(), Expr::Path(p) if p.path.is_ident("data")) {
                if let Member::Named(name) = &field.member {
                    if self.scope.data.contains(&name.to_string()) {
                        let name = name.clone();
                        *expr = parse_quote!(#name);
                        return;
                    }
                }
            }
        }
        // Quasar's accessor `pool.mint_a()` reads the field.
        if self.scope.facts.quasar {
            if let Expr::MethodCall(call) = expr {
                let field = (call.args.is_empty())
                    .then(|| self.sibling(&call.receiver))
                    .flatten()
                    .and_then(|account| self.scope.context.held.get(&account))
                    .filter(|held| {
                        let method = call.method.to_string();
                        !self
                            .scope
                            .facts
                            .methods
                            .contains(&(held.layout.clone(), method.clone()))
                            && self
                                .scope
                                .facts
                                .states
                                .get(&held.layout)
                                .and_then(|l| l.kind(&method))
                                .is_some()
                    })
                    .is_some();
                if field {
                    let (receiver, name) = (call.receiver.clone(), call.method.clone());
                    *expr = parse_quote!(#receiver.#name);
                }
            }
        }
        if let Expr::Field(field) = expr {
            if let (Some(account), Member::Named(name)) = (self.sibling(&field.base), &field.member)
            {
                // A token account's or a mint's field, read in place.
                if let Some(kind) = self.scope.context.tokens.get(&account) {
                    let view = field.base.as_ref().clone();
                    if let Some(read) = calls::token_read(*kind, &view, &name.to_string()) {
                        *expr = read;
                        return;
                    }
                }
                match self.scope.context.held.get(&account) {
                    Some(held) => {
                        let (path, base) = (&held.path, &field.base);
                        let wire = self
                            .scope
                            .facts
                            .states
                            .get(&held.layout)
                            .and_then(|l| l.kind(&name.to_string()))
                            == Some(Kind::Wire);
                        let read: Expr = if wire {
                            parse_quote!(#base.load::<#path>()?.#name.get())
                        } else {
                            parse_quote!(#base.load::<#path>()?.#name)
                        };
                        *expr = read;
                        self.loaded = true;
                        return;
                    }
                    None => self.foreign = true,
                }
            }
        }
        let before = self.loaded;
        visit_mut::visit_expr_mut(self, expr);
        // A wire value inside the data, under a pod field or in an array:
        // its value.
        if matches!(expr, Expr::Field(_) | Expr::Index(_))
            && self
                .seed_type(expr)
                .is_some_and(|ty| shape(&ty, &self.scope.facts.pods) == Kind::Wire)
        {
            let read = expr.clone();
            *expr = parse_quote!(#read.get());
            return;
        }
        let address = |receiver: &Expr| {
            self.seed_type(receiver)
                .is_some_and(|ty| matches!(last_ident(&ty).as_deref(), Some("Address" | "Pubkey")))
        };
        if let Expr::MethodCall(call) = expr {
            if call.args.is_empty()
                && call.method == "as_ref"
                && ((self.loaded && !before) || self.argument_field(&call.receiver))
                && address(&call.receiver)
            {
                // An address is both `[u8]` and `[u8; 32]`: say which.
                call.method = format_ident!("as_array");
            } else if call.args.is_empty()
                && call.method == "key"
                && self.sibling(&call.receiver).is_some()
            {
                let receiver = call.receiver.clone();
                *expr = parse_quote!(*#receiver.address());
            } else if call.args.is_empty()
                && call.method == "to_account_info"
                && self.sibling(&call.receiver).is_some()
            {
                // The account is a view already.
                *expr = call.receiver.as_ref().clone();
            }
        }
    }
}

/// Anchor sizes an account as its 8-byte discriminator and
/// `T::INIT_SPACE`. A Hopper layout has `T::LEN`, its header included, and
/// `T::BODY_SIZE` for the fields alone.
struct Sizes<'a> {
    facts: &'a Facts,
}

impl Sizes<'_> {
    /// `T` and the constant of `T::<NAME>`, for a layout of this crate.
    fn constant(&self, expr: &Expr) -> Option<(syn::Path, String)> {
        let Expr::Path(p) = expr else { return None };
        if p.qself.is_some() || p.path.segments.len() < 2 {
            return None;
        }
        let name = p.path.segments.last()?.ident.to_string();
        let mut path = p.path.clone();
        path.segments.pop();
        if let Some(pair) = path.segments.pop() {
            path.segments.push_value(pair.into_value());
        }
        let ty: Type = parse_quote!(#path);
        held_path(&ty, self.facts).then_some((path, name))
    }

    /// `T::<NAME>`, a size constant of `T`'s own impl that is the size
    /// Anchor gave `T`: whether it counts the 8-byte discriminator.
    fn counted(&self, expr: &Expr) -> Option<(syn::Path, bool)> {
        let (path, name) = self.constant(expr)?;
        let layout = path.segments.last()?.ident.to_string();
        counted_size(self.facts, &layout, &name).map(|whole| (path, whole))
    }

    /// `T` of `T::INIT_SPACE` or `size_of::<T>()`, for a layout of this
    /// crate, or of a size constant of `T`'s that counts the same bytes.
    fn layout(&self, expr: &Expr, init_space_only: bool) -> Option<syn::Path> {
        match expr {
            Expr::Path(_) => {
                if let Some((path, false)) = self.counted(expr) {
                    return Some(path);
                }
                let (path, name) = self.constant(expr)?;
                (name == "INIT_SPACE").then_some(path)
            }
            Expr::Call(call) if !init_space_only && call.args.is_empty() => {
                let Expr::Path(func) = call.func.as_ref() else {
                    return None;
                };
                let last = func.path.segments.last()?;
                if last.ident != "size_of" {
                    return None;
                }
                let PathArguments::AngleBracketed(args) = &last.arguments else {
                    return None;
                };
                let Some(GenericArgument::Type(ty)) = args.args.first() else {
                    return None;
                };
                let Type::Path(p) = ty else { return None };
                held_path(ty, self.facts).then(|| p.path.clone())
            }
            _ => None,
        }
    }
}

fn held_path(ty: &Type, facts: &Facts) -> bool {
    last_ident(ty).is_some_and(|name| {
        facts.states.get(&name).is_some_and(|l| l.owner.is_none())
            && !facts.twice.contains(&name)
            && local(ty, facts)
    })
}

/// Names a layout's own impl gives the account's size.
const SIZE_NAMES: &[&str] = &[
    "LEN",
    "SIZE",
    "SPACE",
    "MAX_SIZE",
    "ACCOUNT_SIZE",
    "ACCOUNT_LEN",
    "ACCOUNT_SPACE",
    "DATA_SIZE",
    "DATA_LEN",
];

/// Whether `layout::name`, a constant of the layout's own impl, is the
/// size Anchor gave the layout: `Some(false)` for its fields alone,
/// `Some(true)` for its fields and the 8-byte discriminator.
fn counted_size(facts: &Facts, layout: &str, name: &str) -> Option<bool> {
    if !SIZE_NAMES.contains(&name) {
        return None;
    }
    let size = facts.states.get(layout)?.size?;
    let value = *facts
        .impl_consts
        .get(&(layout.to_owned(), name.to_owned()))?;
    if value == size {
        Some(false)
    } else if size.checked_add(8) == Some(value) {
        Some(true)
    } else {
        None
    }
}

impl VisitMut for Sizes<'_> {
    fn visit_expr_mut(&mut self, expr: &mut Expr) {
        if let Expr::Binary(binary) = expr {
            if matches!(binary.op, BinOp::Add(_)) {
                let eight = |e: &Expr| matches!(e, Expr::Lit(syn::ExprLit { lit: syn::Lit::Int(int), .. }) if int.base10_digits() == "8");
                // Anchor's `T::DISCRIMINATOR.len()`: the bytes before T's
                // fields, whose place Hopper's header takes.
                let prefix = |e: &Expr, layout: &syn::Path| {
                    let Expr::MethodCall(call) = e else {
                        return false;
                    };
                    let Expr::Path(p) = call.receiver.as_ref() else {
                        return false;
                    };
                    let mut segments = p.path.segments.iter().rev();
                    call.method == "len"
                        && call.args.is_empty()
                        && segments.next().is_some_and(|s| s.ident == "DISCRIMINATOR")
                        && segments
                            .next()
                            .zip(layout.segments.last())
                            .is_some_and(|(owner, layout)| owner.ident == layout.ident)
                };
                let layout = if eight(&binary.left) {
                    self.layout(&binary.right, false)
                } else if eight(&binary.right) {
                    self.layout(&binary.left, false)
                } else {
                    self.layout(&binary.right, false)
                        .filter(|path| prefix(&binary.left, path))
                        .or_else(|| {
                            self.layout(&binary.left, false)
                                .filter(|path| prefix(&binary.right, path))
                        })
                };
                if let Some(path) = layout {
                    *expr = parse_quote!(#path::LEN);
                    return;
                }
            }
        }
        // A constant that counted the discriminator is the whole account.
        if let Some((path, true)) = self.counted(expr) {
            *expr = parse_quote!(#path::LEN);
            return;
        }
        if let Some(path) = self.layout(expr, true) {
            *expr = parse_quote!(#path::BODY_SIZE);
            return;
        }
        visit_mut::visit_expr_mut(self, expr);
    }
}

// ---------------------------------------------------------------------
// Bodies

/// How a body reaches the accounts.
#[derive(Clone)]
enum Root {
    /// A handler or a helper: `<ctx>.accounts.<field>`.
    Ctx(String),
    /// A method of a context: `self.<field>`.
    Accounts,
    /// A method of a layout: `self.<field>` is a field.
    Layout(String),
    /// Anything else.
    Free,
}

/// Runs over a handler before the rewrite. A context taken apart with
/// `let Deposit { vault, .. } = &mut ctx.accounts;` is read through
/// `ctx.accounts` again, up to where a local of the same name takes the
/// name. A Quasar argument read through `ctx.data` is the handler's own
/// parameter.
struct Prepare {
    ctx: String,
    names: BTreeMap<String, syn::Ident>,
    data: BTreeMap<String, syn::Ident>,
}

impl Prepare {
    fn taken_apart(&self, stmt: &Stmt) -> Option<Vec<(String, syn::Ident)>> {
        let Stmt::Local(local) = stmt else {
            return None;
        };
        let Pat::Struct(pattern) = &local.pat else {
            return None;
        };
        let from = text(&local.init.as_ref()?.expr);
        let accounts = format!("{}.accounts", self.ctx);
        if from != accounts && from != format!("&mut{accounts}") && from != format!("&{accounts}") {
            return None;
        }
        pattern
            .fields
            .iter()
            .map(|field| match (&field.member, field.pat.as_ref()) {
                (Member::Named(account), Pat::Ident(local)) if local.subpat.is_none() => {
                    Some((local.ident.to_string(), account.clone()))
                }
                _ => None,
            })
            .collect()
    }

    /// `let Offer { deposit, receive } = ctx.data;`: each name binds the
    /// argument's parameter.
    fn data_apart(&self, stmt: &Stmt) -> Option<Vec<Stmt>> {
        let Stmt::Local(local) = stmt else {
            return None;
        };
        let Pat::Struct(pattern) = &local.pat else {
            return None;
        };
        let init = local.init.as_ref()?;
        if init.diverge.is_some() {
            return None;
        }
        if text(peeled(&init.expr)) != format!("{}.data", self.ctx) {
            return None;
        }
        pattern
            .fields
            .iter()
            .map(|field| {
                let Member::Named(name) = &field.member else {
                    return None;
                };
                let param = self.data.get(&name.to_string())?;
                let pat = &field.pat;
                Some(parse_quote!(let #pat = #param;))
            })
            .collect()
    }

    fn shadow(&mut self, pat: &Pat) {
        for name in bound(pat) {
            self.names.remove(&name);
        }
    }
}

/// The expression under any `&`, `*` and parentheses.
/// The note for a borrow of the data of an account the context holds in
/// place, which Hopper refuses while the context holds it.
fn held_borrow(method: &str, account: &Expr, write: bool) -> String {
    let account = show(account);
    if write {
        format!("`{account}.{method}()` is left as written: the context holds this account in place, and Hopper refuses a second borrow of its data with `AccountBorrowFailed`. Write the account through its layout, or, where the context holds it as `StateMut`, call `release()` and borrow the view it returns")
    } else {
        format!("`{account}.{method}()` is left as written: the context holds this account in place for writing, and Hopper refuses a second borrow of its data with `AccountBorrowFailed`. Read the account through its layout, or call `release()` and borrow the view it returns")
    }
}

fn peeled(expr: &Expr) -> &Expr {
    match expr {
        Expr::Reference(r) => peeled(&r.expr),
        Expr::Unary(u) if matches!(u.op, UnOp::Deref(_)) => peeled(&u.expr),
        Expr::Paren(p) => peeled(&p.expr),
        other => other,
    }
}

/// Anchor's `AccountInfo`, and its types that deref to it. Hopper's
/// deref to its `AccountView`, whose fields are methods.
fn info_type(ty: &Type) -> bool {
    matches!(
        last_ident(ty).as_deref(),
        Some(
            "AccountInfo"
                | "UncheckedAccount"
                | "Signer"
                | "SystemAccount"
                | "Program"
                | "Interface"
        )
    )
}

/// `&x.read_owner()`, the port's form of `AccountInfo`'s `owner`: the
/// read itself.
fn owner_read(expr: &Expr) -> Option<Expr> {
    let Expr::Reference(r) = expr else {
        return None;
    };
    match r.expr.as_ref() {
        Expr::MethodCall(m)
            if r.mutability.is_none() && m.method == "read_owner" && m.args.is_empty() =>
        {
            Some((*r.expr).clone())
        }
        _ => None,
    }
}

/// `x.owner` compared with an address, as the port first wrote it:
/// `&x.read_owner()` against a reference, or `x.read_owner()` against a
/// value. Hopper's `x.owned_by(..)` compares in place. Two owners compared
/// stay as they are.
fn owned_by(owner: &Expr, other: &Expr) -> Option<Expr> {
    let read = |expr: &Expr| matches!(expr, Expr::MethodCall(m) if m.method == "read_owner" && m.args.is_empty());
    if owner_read(other).is_some() || read(other) {
        return None;
    }
    if let Some(Expr::MethodCall(owner)) = owner_read(owner) {
        let account = &owner.receiver;
        return Some(parse_quote!(#account.owned_by(#other)));
    }
    let Expr::MethodCall(owner) = owner else {
        return None;
    };
    if owner.method != "read_owner" || !owner.args.is_empty() {
        return None;
    }
    let account = &owner.receiver;
    let other = operand(other);
    Some(parse_quote!(#account.owned_by(&#other)))
}

/// A receiver that reads the owner takes the read as it is: printed after
/// `&`, a method would bind first.
fn unref_owner(expr: &mut Expr) {
    if let Some(owner) = owner_read(expr) {
        *expr = owner;
    }
}

impl VisitMut for Prepare {
    fn visit_block_mut(&mut self, block: &mut syn::Block) {
        let saved = self.names.clone();
        let mut out = Vec::with_capacity(block.stmts.len());
        for stmt in block.stmts.drain(..) {
            if let Some(found) = self.taken_apart(&stmt) {
                self.names.extend(found);
                continue;
            }
            if let Some(lets) = self.data_apart(&stmt) {
                for stmt in &lets {
                    if let Stmt::Local(local) = stmt {
                        let pat = local.pat.clone();
                        self.shadow(&pat);
                    }
                }
                out.extend(lets);
                continue;
            }
            let mut stmt = statement_macro(stmt);
            match &mut stmt {
                Stmt::Local(local) => {
                    if let Some(init) = &mut local.init {
                        self.visit_expr_mut(&mut init.expr);
                        if let Some((_, diverge)) = &mut init.diverge {
                            self.visit_expr_mut(diverge);
                        }
                    }
                    let pat = local.pat.clone();
                    self.shadow(&pat);
                }
                other => self.visit_stmt_mut(other),
            }
            out.push(stmt);
        }
        block.stmts = out;
        self.names = saved;
    }

    fn visit_expr_closure_mut(&mut self, closure: &mut syn::ExprClosure) {
        let saved = self.names.clone();
        for input in closure.inputs.clone() {
            self.shadow(&input);
        }
        self.visit_expr_mut(&mut closure.body);
        self.names = saved;
    }

    fn visit_arm_mut(&mut self, arm: &mut syn::Arm) {
        let saved = self.names.clone();
        let pat = arm.pat.clone();
        self.shadow(&pat);
        if let Some((_, guard)) = &mut arm.guard {
            self.visit_expr_mut(guard);
        }
        self.visit_expr_mut(&mut arm.body);
        self.names = saved;
    }

    fn visit_expr_for_loop_mut(&mut self, looped: &mut syn::ExprForLoop) {
        self.visit_expr_mut(&mut looped.expr);
        let saved = self.names.clone();
        let pat = looped.pat.as_ref().clone();
        self.shadow(&pat);
        self.visit_block_mut(&mut looped.body);
        self.names = saved;
    }

    fn visit_expr_if_mut(&mut self, branch: &mut syn::ExprIf) {
        let saved = self.names.clone();
        self.visit_expr_mut(&mut branch.cond);
        self.visit_block_mut(&mut branch.then_branch);
        self.names = saved;
        if let Some((_, other)) = &mut branch.else_branch {
            self.visit_expr_mut(other);
        }
    }

    fn visit_expr_while_mut(&mut self, looped: &mut syn::ExprWhile) {
        let saved = self.names.clone();
        self.visit_expr_mut(&mut looped.cond);
        self.visit_block_mut(&mut looped.body);
        self.names = saved;
    }

    fn visit_expr_let_mut(&mut self, binding: &mut syn::ExprLet) {
        self.visit_expr_mut(&mut binding.expr);
        let pat = binding.pat.as_ref().clone();
        self.shadow(&pat);
    }

    fn visit_field_value_mut(&mut self, field: &mut syn::FieldValue) {
        visit_mut::visit_field_value_mut(self, field);
        if field.colon_token.is_none()
            && !matches!(&field.expr, Expr::Path(p) if p.path.get_ident().is_some())
        {
            field.colon_token = Some(Default::default());
        }
    }

    fn visit_expr_mut(&mut self, expr: &mut Expr) {
        match expr {
            Expr::Path(p) => {
                if let Some(account) = p
                    .path
                    .get_ident()
                    .and_then(|i| self.names.get(&i.to_string()))
                {
                    let ctx = format_ident!("{}", self.ctx);
                    *expr = parse_quote!(#ctx.accounts.#account);
                }
            }
            Expr::Field(field) if text(&field.base) == format!("{}.data", self.ctx) => {
                if let Member::Named(name) = &field.member {
                    if let Some(param) = self.data.get(&name.to_string()) {
                        *expr = parse_quote!(#param);
                    }
                }
            }
            Expr::Macro(mac) => {
                let parsed = mac
                    .mac
                    .parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated);
                if let Ok(mut args) = parsed {
                    for arg in &mut args {
                        self.visit_expr_mut(arg);
                    }
                    mac.mac.tokens = args.to_token_stream();
                }
            }
            _ => visit_mut::visit_expr_mut(self, expr),
        }
    }
}

/// For each parameter of a closure, the pod struct it binds an element of,
/// and whether `enumerate()` paired the element with its index.
type ClosureElements = Vec<Option<(String, bool)>>;

struct Body<'a> {
    facts: &'a Facts,
    root: Root,
    context: Option<&'a Context>,
    /// `let vault = &mut ctx.accounts.vault;` names the account again.
    aliases: BTreeMap<String, String>,
    place: String,
    notes: &'a mut Notes,
    /// Locals in scope bound once, and their values as rewritten: a call
    /// that names one reads what it was built from.
    lets: BTreeMap<String, Expr>,
    /// Locals in scope bound to a token account or a mint.
    tokens: BTreeMap<String, TokenField>,
    /// Locals a rewritten call read through, whose `let` may go.
    consumed: BTreeSet<String>,
    /// A handler's parameters after the context: its instruction
    /// arguments first.
    params: Option<Vec<syn::Ident>>,
    /// The body builds a token instruction Hopper marks deprecated.
    deprecated: bool,
    /// The body signs as an account it holds for writing, which
    /// `sign_as_..` lends, so it takes the bound context mutably.
    lends: bool,
    /// Parameters and locals that are a layout of this crate, by
    /// reference or by value, and the layout.
    layouts: BTreeMap<String, String>,
    /// Locals bound to an optional account that is there: `x` in
    /// `if let Some(x) = &ctx.accounts.x`, and the field.
    optionals: BTreeMap<String, String>,
    /// Locals bound to a copy of a tail field, `let mut v = x.f.clone();`,
    /// which hold a `HopperString` or a `HopperVec`.
    tail_locals: BTreeMap<String, &'a Tail>,
    /// Anchor's zero-copy guards bound by value, `let mut x =
    /// ctx.accounts.x.load_mut()?;`, which name the account now:
    /// `let x = &mut ctx.accounts.x;`.
    guards: BTreeSet<String>,
    /// Arguments that arrive as a `&str`, where no local hides them: a tail
    /// setter takes one as it is.
    texts: BTreeSet<String>,
    /// The body writes an account through one of Anchor's zero-copy
    /// loads, so it takes the accounts mutably.
    writes: bool,
    /// Locals bound to a copy of an array of pod structs, and its type.
    arrays: BTreeMap<String, Type>,
    /// The parameters of the closure about to be visited that bind an
    /// element of an array of pod structs, by place: the struct, and
    /// whether `enumerate()` paired it with its index.
    closure_elements: Option<ClosureElements>,
    /// The guard the statement being rewritten binds, which its own `let`
    /// does not hide.
    fresh_guard: Option<String>,
    /// Parameters that held Anchor's `AccountLoader` of a layout held in
    /// place, which take the layout by reference now, and whether the
    /// function writes it.
    loaders: BTreeMap<String, bool>,
    /// Locals bound to `AccountLoader::<T>::try_from(x)?`, which name the
    /// account now, and the layout `T` they load.
    views: BTreeMap<String, Type>,
    /// Locals and parameters that are an account Anchor read as its
    /// `AccountInfo`, Hopper's `AccountView` now: one of the accounts after
    /// the context, or one a parameter took.
    infos: BTreeSet<String>,
    /// Locals and parameters that hold the accounts after the context, a
    /// slice of `AccountInfo`, or an iterator over the accounts.
    slices: BTreeSet<String>,
    /// Locals bound to the view of an account the context holds in place,
    /// `let info = ctx.accounts.x.to_account_info();`, and whether it holds
    /// the account for writing. A borrow of its data is refused.
    held_views: BTreeMap<String, bool>,
    /// The parameters of the closure about to be visited that bind one of
    /// the accounts after the context, by place, and where the account
    /// sits in each.
    closure_info: Option<Vec<Option<Reach>>>,
}

/// Where the accounts after the context sit in what an iterator over them
/// yields: each element is one, or a run of them, as `chunks(n)` and
/// `windows(n)` yield, a slice, or a pair, as `enumerate()` and `zip(..)`
/// yield, with an account or a run on either side or both.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Reach {
    #[default]
    Account,
    Run,
    Pair(Option<Box<Reach>>, Option<Box<Reach>>),
}

impl Reach {
    /// Each element is one account.
    fn plain(&self) -> bool {
        *self == Reach::Account
    }

    /// The names a pattern for one element binds to accounts and to runs
    /// of them.
    fn bind(&self, pat: &Pat, bound: &mut Bound) {
        match self {
            Reach::Account => bound.infos.extend(single_name(pat)),
            Reach::Run => bound.slices.extend(single_name(pat)),
            Reach::Pair(first, second) => {
                let mut pat = pat;
                while let Pat::Reference(r) = pat {
                    pat = &r.pat;
                }
                let Pat::Tuple(tuple) = pat else { return };
                if tuple.elems.len() != 2 {
                    return;
                }
                for (side, reach) in [first, second].into_iter().enumerate() {
                    if let Some(reach) = reach {
                        reach.bind(&tuple.elems[side], bound);
                    }
                }
            }
        }
    }
}

/// The names a pattern binds to accounts Anchor read as its `AccountInfo`:
/// one account each, a run of them, and the view of an account the context
/// holds in place, with whether it holds it for writing.
#[derive(Default)]
struct Bound {
    infos: Vec<String>,
    slices: Vec<String>,
    held: Vec<(String, bool)>,
}

impl Bound {
    fn is_empty(&self) -> bool {
        self.infos.is_empty() && self.slices.is_empty() && self.held.is_empty()
    }
}

/// What the names of a scope stand for, saved where a block or a binding
/// starts and put back where it ends.
struct Saved<'a> {
    aliases: BTreeMap<String, String>,
    lets: BTreeMap<String, Expr>,
    tokens: BTreeMap<String, TokenField>,
    layouts: BTreeMap<String, String>,
    optionals: BTreeMap<String, String>,
    tail_locals: BTreeMap<String, &'a Tail>,
    guards: BTreeSet<String>,
    texts: BTreeSet<String>,
    arrays: BTreeMap<String, Type>,
    loaders: BTreeMap<String, bool>,
    views: BTreeMap<String, Type>,
    infos: BTreeSet<String>,
    slices: BTreeSet<String>,
    held_views: BTreeMap<String, bool>,
}

/// Where a tail value comes from.
enum TailSource<'a> {
    /// A tail field of a dynamic account, read with its getter.
    Field {
        account: Box<Expr>,
        field: syn::Ident,
        tail: &'a Tail,
        layout: &'a str,
    },
    /// A local the port bound to a copy of one, a `HopperString` or a
    /// `HopperVec`.
    Local(syn::Ident, &'a Tail),
}

impl TailSource<'_> {
    fn tail(&self) -> &Tail {
        match self {
            TailSource::Field { tail, .. } | TailSource::Local(_, tail) => tail,
        }
    }

    /// The owned copy: the getter's, or the local.
    fn owned(&self) -> Expr {
        match self {
            TailSource::Field { account, field, .. } => parse_quote!(#account.#field()?),
            TailSource::Local(local, _) => parse_quote!(#local),
        }
    }

    /// The value as the original read it: a `&str`, or a slice.
    fn view(&self) -> Expr {
        let owned = self.owned();
        match self.tail() {
            Tail::Text(_) => parse_quote!(#owned.as_str()?),
            Tail::List(..) => parse_quote!(#owned.as_slice()),
        }
    }

    /// `x.f = value`: the setter, or the tail read, changed and written
    /// back. `copied` says the value is a copy the port bound, which goes
    /// in whole; `text`, that it is a `&str` already.
    fn assigned(&self, value: &Expr, copied: bool, text: bool) -> Option<Expr> {
        let TailSource::Field {
            account,
            field,
            tail,
            ..
        } = self
        else {
            return None;
        };
        if let Tail::Text(_) = tail {
            let setter = format_ident!("set_{field}");
            let literal = matches!(
                value,
                Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Str(_),
                    ..
                })
            );
            return Some(if copied {
                parse_quote!(#account.#setter(#value.as_str()?)?)
            } else if literal || text {
                parse_quote!(#account.#setter(#value)?)
            } else {
                parse_quote!(#account.#setter(&#value)?)
            });
        }
        let copy = format_ident!(
            "{}",
            if words(value).contains("tail") {
                "whole_tail"
            } else {
                "tail"
            }
        );
        let change: Stmt = if empty_vec(value) {
            parse_quote!(#copy.#field.clear();)
        } else if copied {
            parse_quote!(#copy.#field = #value;)
        } else {
            parse_quote!(#copy.#field = HopperVec::from_slice(&#value)?;)
        };
        Some(parse_quote!({
            let mut #copy = #account.tail_read()?;
            #change
            #account.tail_write(&#copy)?;
        }))
    }

    /// `x.f.method(args)`, None for a method that changes the value and
    /// that a Hopper tail field does not have.
    fn method(&self, method: &str, args: &[Expr]) -> Option<Expr> {
        let owned = self.owned();
        let name = format_ident!("{method}");
        let local = matches!(self, TailSource::Local(..));
        // The tail read, changed and written back.
        let rewrite = |change: Stmt, value: bool| -> Option<Expr> {
            let TailSource::Field { account, .. } = self else {
                return None;
            };
            Some(if value {
                parse_quote!({
                    let mut tail = #account.tail_read()?;
                    let value = #change;
                    #account.tail_write(&tail)?;
                    value
                })
            } else {
                parse_quote!({
                    let mut tail = #account.tail_read()?;
                    #change
                    #account.tail_write(&tail)?;
                })
            })
        };
        let field = match self {
            TailSource::Field { field, .. } => quote!(tail.#field),
            TailSource::Local(local, _) => quote!(#local),
        };
        match self.tail() {
            Tail::Text(_) => match method {
                "len" | "is_empty" | "as_bytes" | "capacity" => {
                    Some(parse_quote!(#owned.#name(#(#args),*)))
                }
                "clone" | "to_string" | "to_owned" | "as_str" | "into" if args.is_empty() => {
                    Some(parse_quote!(#owned.as_str()?))
                }
                "clear" if local => Some(parse_quote!(#owned.clear())),
                "clear" => {
                    let TailSource::Field { account, field, .. } = self else {
                        return None;
                    };
                    let setter = format_ident!("set_{field}");
                    Some(parse_quote!(#account.#setter("")?))
                }
                "push_str"
                | "push"
                | "insert"
                | "insert_str"
                | "truncate"
                | "pop"
                | "remove"
                | "retain"
                | "drain"
                | "extend"
                | "make_ascii_lowercase"
                | "make_ascii_uppercase"
                | "as_mut_str"
                | "replace_range" => None,
                _ => Some(parse_quote!(#owned.as_str()?.#name(#(#args),*))),
            },
            Tail::List(..) => match method {
                "len" | "is_empty" | "contains" | "capacity" => {
                    Some(parse_quote!(#owned.#name(#(#args),*)))
                }
                "clone" | "to_vec" | "as_slice" | "into" if args.is_empty() => {
                    Some(parse_quote!(#owned.as_slice()))
                }
                "push" => {
                    let [value] = args else { return None };
                    match self {
                        TailSource::Field { account, field, .. } => {
                            let one = field.to_string();
                            let push =
                                format_ident!("push_{}", one.strip_suffix('s').unwrap_or(&one));
                            Some(parse_quote!(#account.#push(#value)?))
                        }
                        TailSource::Local(local, _) => Some(parse_quote!(#local.push(#value)?)),
                    }
                }
                "clear" if args.is_empty() => {
                    if local {
                        Some(parse_quote!(#owned.clear()))
                    } else {
                        rewrite(parse_quote!(#field.clear();), false)
                    }
                }
                "pop" if args.is_empty() => {
                    if local {
                        Some(parse_quote!(#owned.pop()))
                    } else {
                        let change: Expr = parse_quote!(#field.pop());
                        rewrite(Stmt::Expr(change, None), true)
                    }
                }
                "sort"
                | "sort_unstable"
                | "sort_by"
                | "sort_by_key"
                | "sort_unstable_by"
                | "sort_unstable_by_key"
                | "reverse"
                | "swap"
                | "fill"
                | "rotate_left"
                | "rotate_right" => {
                    if local {
                        Some(parse_quote!(#owned.as_mut_slice().#name(#(#args),*)))
                    } else {
                        rewrite(
                            parse_quote!(#field.as_mut_slice().#name(#(#args),*);),
                            false,
                        )
                    }
                }
                "insert" | "remove" | "swap_remove" | "retain" | "retain_mut" | "truncate"
                | "extend" | "extend_from_slice" | "append" | "drain" | "dedup" | "dedup_by"
                | "dedup_by_key" | "resize" | "resize_with" | "split_off" | "iter_mut"
                | "as_mut_slice" | "first_mut" | "last_mut" | "get_mut" | "shrink_to_fit"
                | "reserve" => None,
                _ => Some(parse_quote!(#owned.as_slice().#name(#(#args),*))),
            },
        }
    }
}

/// A value assigned to a tail field, without the conversions to an owned
/// `String` or `Vec` the original made: the setters take a `&str` and a
/// slice.
fn owned_value(expr: &Expr) -> Expr {
    match expr {
        Expr::Reference(r) if r.mutability.is_none() => owned_value(&r.expr),
        Expr::Paren(p) => owned_value(&p.expr),
        Expr::MethodCall(call)
            if call.args.is_empty()
                && matches!(
                    call.method.to_string().as_str(),
                    "clone" | "to_string" | "to_owned" | "to_vec" | "into" | "as_str" | "as_slice"
                ) =>
        {
            owned_value(&call.receiver)
        }
        Expr::Call(call) => {
            let func = text(&call.func);
            match (func.as_str(), call.args.len()) {
                ("String::from", 1) => owned_value(&call.args[0]),
                ("String::new", 0) => parse_quote!(""),
                _ => expr.clone(),
            }
        }
        other => other.clone(),
    }
}

/// `Vec::new()`, `vec![]` or `Vec::with_capacity(n)`.
fn empty_vec(expr: &Expr) -> bool {
    match expr {
        Expr::Call(call) => matches!(
            (text(&call.func).as_str(), call.args.len()),
            ("Vec::new", 0) | ("Vec::with_capacity", 1)
        ),
        Expr::Macro(mac) => mac.mac.path.is_ident("vec") && mac.mac.tokens.is_empty(),
        _ => false,
    }
}

/// What a rewritten body asks of the function around it.
struct Ran {
    deprecated: bool,
    lends: bool,
    writes: bool,
}

impl Ran {
    /// `#[allow(deprecated)]` on a function that builds a plain token
    /// instruction.
    fn allow(&self, attrs: &mut Vec<Attribute>) {
        if self.deprecated && !attrs.iter().any(|a| text(a) == "#[allow(deprecated)]") {
            attrs.push(parse_quote!(#[allow(deprecated)]));
        }
    }
}

impl<'a> Body<'a> {
    fn new(
        facts: &'a Facts,
        root: Root,
        context: Option<&'a Context>,
        place: String,
        notes: &'a mut Notes,
    ) -> Self {
        Body {
            facts,
            root,
            context,
            aliases: BTreeMap::new(),
            place,
            notes,
            lets: BTreeMap::new(),
            tokens: BTreeMap::new(),
            consumed: BTreeSet::new(),
            params: None,
            deprecated: false,
            lends: false,
            layouts: BTreeMap::new(),
            optionals: BTreeMap::new(),
            tail_locals: BTreeMap::new(),
            guards: BTreeSet::new(),
            texts: BTreeSet::new(),
            writes: false,
            arrays: BTreeMap::new(),
            closure_elements: None,
            fresh_guard: None,
            loaders: BTreeMap::new(),
            views: BTreeMap::new(),
            infos: BTreeSet::new(),
            slices: BTreeSet::new(),
            held_views: BTreeMap::new(),
            closure_info: None,
        }
    }

    fn save(&self) -> Saved<'a> {
        Saved {
            aliases: self.aliases.clone(),
            lets: self.lets.clone(),
            tokens: self.tokens.clone(),
            layouts: self.layouts.clone(),
            optionals: self.optionals.clone(),
            tail_locals: self.tail_locals.clone(),
            guards: self.guards.clone(),
            texts: self.texts.clone(),
            arrays: self.arrays.clone(),
            loaders: self.loaders.clone(),
            views: self.views.clone(),
            infos: self.infos.clone(),
            slices: self.slices.clone(),
            held_views: self.held_views.clone(),
        }
    }

    fn restore(&mut self, saved: Saved<'a>) {
        Saved {
            aliases: self.aliases,
            lets: self.lets,
            tokens: self.tokens,
            layouts: self.layouts,
            optionals: self.optionals,
            tail_locals: self.tail_locals,
            guards: self.guards,
            texts: self.texts,
            arrays: self.arrays,
            loaders: self.loaders,
            views: self.views,
            infos: self.infos,
            slices: self.slices,
            held_views: self.held_views,
        } = saved;
    }

    /// A binding of `name` hides whatever the name stood for.
    fn hide(&mut self, name: &str) {
        self.aliases.remove(name);
        self.lets.remove(name);
        self.tokens.remove(name);
        self.layouts.remove(name);
        self.optionals.remove(name);
        self.tail_locals.remove(name);
        self.guards.remove(name);
        self.texts.remove(name);
        self.arrays.remove(name);
        self.loaders.remove(name);
        self.views.remove(name);
        self.infos.remove(name);
        self.slices.remove(name);
        self.held_views.remove(name);
    }

    /// Gives the names in `bound` what they hold.
    fn bind(&mut self, bound: Bound) {
        self.infos.extend(bound.infos);
        self.slices.extend(bound.slices);
        for (name, exclusive) in bound.held {
            self.infos.insert(name.clone());
            self.held_views.insert(name, exclusive);
        }
    }

    /// The optional field `expr` reads, under `&`, `as_ref()` and
    /// `as_mut()`.
    fn optional_field(&self, expr: &Expr) -> Option<String> {
        let mut inner = expr;
        loop {
            match inner {
                Expr::Reference(r) => inner = &r.expr,
                Expr::Paren(p) => inner = &p.expr,
                Expr::MethodCall(m)
                    if m.args.is_empty()
                        && matches!(m.method.to_string().as_str(), "as_ref" | "as_mut") =>
                {
                    inner = &m.receiver
                }
                _ => break,
            }
        }
        let field = self.account(inner)?;
        self.context?.optional.contains_key(&field).then_some(field)
    }

    /// `Some(x)`: the name it binds.
    fn some_binding(pat: &Pat) -> Option<String> {
        let Pat::TupleStruct(some) = pat else {
            return None;
        };
        if !some.path.is_ident("Some") || some.elems.len() != 1 {
            return None;
        }
        match some.elems.first()? {
            Pat::Ident(ident) if ident.subpat.is_none() => Some(ident.ident.to_string()),
            _ => None,
        }
    }

    /// A local an optional account binds when it is there:
    /// `let Some(x) = &ctx.accounts.x else { .. };`,
    /// `let x = ctx.accounts.x.as_ref().unwrap();` and the same with
    /// `expect(..)`, `ok_or(..)?` and `ok_or_else(..)?`.
    fn optional_local(&self, local: &syn::Local) -> Option<(String, String)> {
        let init = local.init.as_ref()?;
        if init.diverge.is_some() {
            let name = Self::some_binding(&local.pat)?;
            return Some((name, self.optional_field(&init.expr)?));
        }
        let pat = match &local.pat {
            Pat::Type(typed) => typed.pat.as_ref(),
            other => other,
        };
        let Pat::Ident(ident) = pat else { return None };
        if ident.subpat.is_some() {
            return None;
        }
        let (value, tried) = match init.expr.as_ref() {
            Expr::Try(t) => (t.expr.as_ref(), true),
            other => (other, false),
        };
        let Expr::MethodCall(call) = value else {
            return None;
        };
        let unwraps = match call.method.to_string().as_str() {
            "unwrap" => !tried && call.args.is_empty(),
            "expect" => !tried && call.args.len() == 1,
            "ok_or" | "ok_or_else" => tried && call.args.len() == 1,
            _ => false,
        };
        if !unwraps {
            return None;
        }
        Some((
            ident.ident.to_string(),
            self.optional_field(&call.receiver)?,
        ))
    }

    /// The parameters of `sig` that are a layout of this crate.
    /// A parameter that held Anchor's `AccountLoader<'info, T>` of a
    /// layout held in place takes `&T` now, or `&mut T` where the function
    /// writes it: a call passes the account, which derefs to its layout.
    fn loader_params(mut self, sig: &mut syn::Signature) -> Self {
        // A guard the function returns is a reference to the layout.
        if ref_returns(&mut sig.output, self.facts) {
            self.note("returns a reference to the layout where Anchor returned a `Ref` or `RefMut` guard: the account holds its layout in place, and a reference to the account derefs to it");
        }
        let helper = self.facts.loader_helpers.get(&sig.ident.to_string());
        let typed = sig.inputs.iter_mut().filter_map(|input| match input {
            FnArg::Typed(typed) => Some(typed),
            FnArg::Receiver(_) => None,
        });
        let mut changed = Vec::new();
        for (at, typed) in typed.enumerate() {
            let Pat::Ident(param) = typed.pat.as_ref() else {
                continue;
            };
            let Some((name, layout)) = loader_layout(&typed.ty, self.facts) else {
                continue;
            };
            let write =
                helper.is_some_and(|(_, params)| params.iter().any(|(i, w)| *i == at && *w));
            *typed.ty = if write {
                parse_quote!(&mut #layout)
            } else {
                parse_quote!(&#layout)
            };
            let param = param.ident.to_string();
            self.layouts.insert(param.clone(), name.clone());
            self.loaders.insert(param.clone(), write);
            changed.push((param, name, write));
        }
        for (param, name, write) in changed {
            let taken = if write {
                format!("&mut {name}")
            } else {
                format!("&{name}")
            };
            let passed = if write {
                "`&mut ctx.accounts.x`"
            } else {
                "`&ctx.accounts.x`"
            };
            self.note(format!("`{param}` took Anchor's `AccountLoader<'_, {name}>`: it takes `{taken}`, the layout in place, and its loads are gone. A call passes the account, {passed}, which derefs to its layout"));
        }
        self
    }

    fn layout_params(mut self, sig: &mut syn::Signature) -> Self {
        let quasar = self.facts.quasar;
        // Type parameters bound as iterators over accounts.
        let mut iterators: BTreeSet<String> = sig
            .generics
            .type_params()
            .filter(|param| param.bounds.iter().any(iterator_of_infos))
            .map(|param| param.ident.to_string())
            .collect();
        if let Some(clause) = &sig.generics.where_clause {
            for predicate in &clause.predicates {
                if let syn::WherePredicate::Type(bounded) = predicate {
                    if bounded.bounds.iter().any(iterator_of_infos) {
                        iterators.extend(last_ident(&bounded.bounded_ty));
                    }
                }
            }
        }
        for input in &mut sig.inputs {
            let FnArg::Typed(typed) = input else { continue };
            let Pat::Ident(param) = typed.pat.as_ref() else {
                continue;
            };
            let name = param.ident.to_string();
            // An `AccountInfo` by value was a clone of the account. What
            // `x.to_account_info()` ports to is a reference to Hopper's
            // `AccountView`, which costs nothing to pass.
            if !quasar {
                if let Some(by_ref) = info_by_ref(&typed.ty) {
                    *typed.ty = by_ref;
                    self.note(format!("the parameter `{name}` took an `AccountInfo` by value, a clone of the account. It takes `&AccountView`, which is what `x.to_account_info()` ports to"));
                }
            }
            let ty = match typed.ty.as_ref() {
                Type::Reference(r) => r.elem.as_ref(),
                other => other,
            };
            if let Some(layout) = last_ident(ty).filter(|_| held_path(ty, self.facts)) {
                self.layouts.insert(name, layout);
            } else if let Some(pod) = pod_name(ty, &self.facts.pods) {
                self.layouts.insert(name, pod);
            } else if !quasar && info_type(ty) {
                self.infos.insert(name);
            } else if !quasar
                && (matches!(ty, Type::Slice(slice) if info_type(&slice.elem))
                    || info_iter(ty)
                    || (type_args(ty).is_empty()
                        && last_ident(ty).is_some_and(|t| iterators.contains(&t))))
            {
                // A run of accounts, or an iterator over them.
                self.slices.insert(name);
            }
        }
        self
    }

    /// Rewrites a function's body, then names any `CpiContext` left in it.
    fn run(mut self, block: &mut syn::Block) -> Ran {
        self.visit_block_mut(block);
        if words(&*block).contains("CpiContext") {
            self.note("a `CpiContext` call is left as written. Hopper builds a call from the callee's instruction struct and `.invoke()`: see docs/WRITING_HOPPER_PROGRAMS.md");
        }
        Ran {
            deprecated: self.deprecated,
            lends: self.lends,
            writes: self.writes,
        }
    }

    /// Anchor's `#[accessor(Pubkey)]` methods on a struct this body can
    /// place.
    fn accessor_call(&self, expr: &Expr) -> Option<Expr> {
        accessor_call(expr, self.facts, |receiver| self.struct_of(receiver))
    }

    /// `ctx.accounts.method(..)`, for a method that moved to the bound
    /// context: `ctx.method(..)`, without the bumps it took.
    fn bound_call(&self, expr: &Expr) -> Option<Expr> {
        let Root::Ctx(ctx) = &self.root else {
            return None;
        };
        let context = self.context?;
        let Expr::MethodCall(call) = expr else {
            return None;
        };
        let Expr::Field(accounts) = call.receiver.as_ref() else {
            return None;
        };
        let through = matches!(&accounts.member, Member::Named(m) if m == "accounts")
            && matches!(accounts.base.as_ref(), Expr::Path(p) if p.path.is_ident(ctx.as_str()));
        if !through {
            return None;
        }
        let at = self
            .facts
            .bound
            .get(&(context.name.clone(), call.method.to_string()))?;
        let mut call = call.clone();
        call.receiver = Box::new(accounts.base.as_ref().clone());
        if let Some(at) = *at {
            call.args = std::mem::take(&mut call.args)
                .into_iter()
                .enumerate()
                .filter(|(index, _)| *index != at)
                .map(|(_, arg)| arg)
                .collect();
        }
        Some(Expr::MethodCall(call))
    }

    /// Quasar's `mul_div_floor(a, b, c)` and `mul_div_ceil(a, b, c)`:
    /// Hopper's checked forms give the same values, as a `Result`.
    fn math(&self, expr: &Expr) -> Option<Expr> {
        if !self.facts.quasar {
            return None;
        }
        let Expr::Call(call) = expr else { return None };
        let Expr::Path(func) = call.func.as_ref() else {
            return None;
        };
        let names: Vec<String> = func
            .path
            .segments
            .iter()
            .map(|s| s.ident.to_string())
            .collect();
        // A `math` module of the crate's own is not Quasar's.
        let hopper = match names.as_slice() {
            [name] => *self.facts.math.get(name)?,
            [first, .., module, name] if module == "math" && first.starts_with("quasar") => {
                math_name(name)?
            }
            [module, name] if module == "math" && !self.facts.modules.contains(module) => {
                math_name(name)?
            }
            _ => return None,
        };
        let hopper = format_ident!("{hopper}");
        let args = &call.args;
        Some(parse_quote!(hopper::math::#hopper(#args).ok()))
    }

    fn note(&mut self, what: impl AsRef<str>) {
        let place = self.place.clone();
        self.notes.add(&place, what);
    }

    /// The context field `expr` names, directly or through a local.
    fn account(&self, expr: &Expr) -> Option<String> {
        let names = &self.context?.names;
        let found = match expr {
            Expr::Path(p) => return self.aliases.get(&p.path.get_ident()?.to_string()).cloned(),
            Expr::Paren(p) => return self.account(&p.expr),
            Expr::Field(field) => {
                let Member::Named(member) = &field.member else {
                    return None;
                };
                let through = match (&self.root, field.base.as_ref()) {
                    (Root::Ctx(ctx), Expr::Field(inner)) => {
                        matches!(&inner.member, Member::Named(m) if m == "accounts")
                            && matches!(inner.base.as_ref(), Expr::Path(p) if p.path.is_ident(ctx.as_str()))
                    }
                    (Root::Accounts, Expr::Path(p)) => p.path.is_ident("self"),
                    _ => false,
                };
                through.then(|| member.to_string())?
            }
            _ => return None,
        };
        names.contains(&found).then_some(found)
    }

    fn holding(&self, account: &str) -> Option<&'a Held> {
        self.context?.held.get(account)
    }

    /// The layout of the account `expr` names, when the layout has a tail.
    fn dynamic(&self, expr: &Expr) -> Option<(&'a Layout, &'a Held)> {
        let held = self.holding(&self.account(expr)?)?;
        let layout = self.facts.states.get(&held.layout)?;
        layout.dynamic().then_some((layout, held))
    }

    /// The layout of the account `expr` names, when the context holds it as
    /// `Account<'info, T>`, whose fields read through `get()?` and write
    /// through `get_mut()?`: a layout with a tail, or an account that
    /// arrives zeroed (`zero`).
    fn wrapped(&self, expr: &Expr) -> Option<&'a Layout> {
        let account = self.account(expr)?;
        let held = self.holding(&account)?;
        let layout = self.facts.states.get(&held.layout)?;
        let zero = self
            .context
            .is_some_and(|context| context.zero.contains(&account));
        (layout.dynamic() || zero).then_some(layout)
    }

    /// The account under `get()?` or `get_mut()?`, which `through` puts
    /// between a wrapped account and its fixed field.
    fn under_getter<'e>(&self, expr: &'e Expr) -> Option<&'e Expr> {
        let Expr::Try(tried) = expr else { return None };
        let Expr::MethodCall(call) = tried.expr.as_ref() else {
            return None;
        };
        let getter = call.args.is_empty()
            && call.turbofish.is_none()
            && matches!(call.method.to_string().as_str(), "get" | "get_mut");
        (getter && self.wrapped(&call.receiver).is_some()).then_some(call.receiver.as_ref())
    }

    /// `x.f`, a fixed field of a wrapped account `x`, reads through
    /// `x.get()?.f` and writes through `x.get_mut()?.f`, and so do the
    /// places inside it, `x.f.g` and `x.f[i]`.
    fn through(&self, expr: &mut Expr, write: bool) {
        match expr {
            Expr::Field(field) => {
                if let Some(layout) = self.wrapped(&field.base) {
                    let Member::Named(name) = &field.member else {
                        return;
                    };
                    let name = name.to_string();
                    if layout.tail(&name).is_some() || layout.kind(&name).is_none() {
                        return;
                    }
                    let base = &field.base;
                    *field.base = if write {
                        parse_quote!(#base.get_mut()?)
                    } else {
                        parse_quote!(#base.get()?)
                    };
                    return;
                }
                self.through(&mut field.base, write);
            }
            Expr::Index(index) => self.through(&mut index.expr, write),
            Expr::Paren(p) => self.through(&mut p.expr, write),
            _ => {}
        }
    }

    /// The fixed-field reads and writes of a dynamic account, before the
    /// rest of the rewrite sees them.
    fn through_fixed(&self, expr: &mut Expr) {
        match expr {
            Expr::Assign(assign) => self.through(&mut assign.left, true),
            // A wire field's compound write reads and writes it apart.
            Expr::Binary(binary) if compound(&binary.op).is_some() && !self.wire(&binary.left) => {
                self.through(&mut binary.left, true)
            }
            Expr::Reference(reference) if reference.mutability.is_some() => {
                self.through(&mut reference.expr, true)
            }
            _ => self.through(expr, false),
        }
    }

    /// Where a tail value comes from: a tail field of a dynamic account,
    /// read with its getter, or a local that holds a copy of one.
    fn tail_source(&self, expr: &Expr) -> Option<TailSource<'a>> {
        let (base, name) = match expr {
            Expr::Paren(p) => return self.tail_source(&p.expr),
            Expr::Path(p) => {
                let local = p.path.get_ident()?.to_string();
                let tail = self.tail_locals.get(&local)?;
                return Some(TailSource::Local(format_ident!("{local}"), tail));
            }
            Expr::Field(field) => match &field.member {
                Member::Named(name) => (field.base.as_ref(), name.to_string()),
                Member::Unnamed(_) => return None,
            },
            // Quasar's accessor `x.f()` reads the field.
            Expr::MethodCall(call)
                if self.facts.quasar && call.args.is_empty() && call.turbofish.is_none() =>
            {
                (call.receiver.as_ref(), call.method.to_string())
            }
            _ => return None,
        };
        let (layout, held) = self.dynamic(base)?;
        let tail = layout.tail(&name)?;
        if matches!(expr, Expr::MethodCall(_))
            && self
                .facts
                .methods
                .contains(&(held.layout.clone(), name.clone()))
        {
            return None;
        }
        Some(TailSource::Field {
            account: Box::new(base.clone()),
            field: format_ident!("{name}"),
            tail,
            layout: &held.layout,
        })
    }

    /// The tail methods of `layout` are called here, so the file needs the
    /// trait that has them.
    fn uses_tail(&mut self, source: &TailSource<'_>) {
        if let TailSource::Field { layout, .. } = source {
            self.notes.tails.insert((*layout).to_owned());
        }
    }

    /// Whether `value` names an argument that arrives as a `&str`, which
    /// goes where a `&str` is taken as it is.
    fn text(&self, value: &Expr) -> bool {
        matches!(value, Expr::Path(p) if p.qself.is_none()
            && p.path.get_ident().is_some_and(|name| self.texts.contains(&name.to_string())))
    }

    /// Rewrites an expression that reads or writes a tail field. Whether it
    /// did: the result needs no further rewriting.
    fn tail_expr(&mut self, expr: &mut Expr) -> bool {
        match expr {
            // An assignment writes the field.
            Expr::Assign(assign) => {
                let Some(source) = self.tail_source(&assign.left) else {
                    return false;
                };
                self.visit_expr_mut(&mut assign.right);
                let value = owned_value(&assign.right);
                let copied = matches!(self.tail_source(&value), Some(TailSource::Local(..)));
                let Some(written) = source.assigned(&value, copied, self.text(&value)) else {
                    return false;
                };
                self.uses_tail(&source);
                *expr = written;
                true
            }
            Expr::MethodCall(call) => {
                let Some(source) = self.tail_source(&call.receiver) else {
                    // The read itself: Quasar's `x.f()`.
                    return self.tail_read(expr);
                };
                for arg in &mut call.args {
                    self.visit_expr_mut(arg);
                }
                let method = call.method.to_string();
                let args: Vec<Expr> = call.args.iter().cloned().collect();
                match source.method(&method, &args) {
                    Some(rewritten) => {
                        self.uses_tail(&source);
                        *expr = rewritten;
                    }
                    None => {
                        let shown = show(&call.receiver);
                        self.note(format!("`{shown}.{method}(..)` is left as written: a Hopper tail field has no `{method}`. Read the tail with `tail_read()?`, change the copy, and write it back with `tail_write(&tail)?`"));
                    }
                }
                true
            }
            Expr::Index(index) => {
                let Some(source) = self.tail_source(&index.expr) else {
                    return false;
                };
                self.visit_expr_mut(&mut index.index);
                let view = source.view();
                let at = &index.index;
                self.uses_tail(&source);
                *expr = parse_quote!(#view[#at]);
                true
            }
            Expr::Reference(reference) => {
                let Some(source) = self.tail_source(&reference.expr) else {
                    return false;
                };
                if reference.mutability.is_some() {
                    let shown = show(&reference.expr);
                    self.note(format!("`&mut {shown}` is left as written: a Hopper tail field is written through its setters, or with `tail_read()?` and `tail_write(&tail)?`"));
                    return true;
                }
                self.uses_tail(&source);
                *expr = source.view();
                true
            }
            _ => self.tail_read(expr),
        }
    }

    /// Quasar's `Remaining<W>` field, which the port dropped: the accounts
    /// after the context, each checked as the original's wrapper checked
    /// it where the body reads it.
    fn remaining_read(&mut self, expr: &Expr) -> Option<Expr> {
        let Root::Ctx(ctx) = &self.root else {
            return None;
        };
        let (field, each, writable) = self.context?.remaining.as_ref()?;
        let ctx = format_ident!("{ctx}");
        let is_field = |expr: &Expr| {
            let mut expr = expr;
            while let Expr::Reference(r) = expr {
                expr = &r.expr;
            }
            let Expr::Field(f) = expr else { return false };
            matches!(&f.member, Member::Named(m) if m == field)
                && matches!(f.base.as_ref(), Expr::Field(inner)
                    if matches!(&inner.member, Member::Named(m) if m == "accounts")
                        && matches!(inner.base.as_ref(), Expr::Path(p) if p.path.is_ident(&ctx)))
        };
        let all: Expr = parse_quote!(#ctx.remaining_accounts());
        let each_one: Expr = match (each.as_deref() == Some("Signer"), *writable) {
            (true, false) => {
                parse_quote!(#all.iter().map(|account| account.and_then(Signer::try_new)))
            }
            (true, true) => parse_quote!(#all.iter().map(|account| {
                account.and_then(|account| Signer::try_new(account.check_writable()?))
            })),
            (false, true) => {
                parse_quote!(#all.iter().map(|account| account.and_then(|account| account.check_writable())))
            }
            (false, false) => parse_quote!(#all.iter()),
        };
        match expr {
            Expr::MethodCall(call) if is_field(&call.receiver) => {
                match (call.method.to_string().as_str(), call.args.is_empty()) {
                    ("len" | "is_empty", true) => {
                        let method = &call.method;
                        Some(parse_quote!(#all.#method()))
                    }
                    ("iter" | "into_iter", true) => Some(each_one),
                    // Quasar's `Remaining<W>` is one cursor, which a call
                    // like `next()` moves on. Each `iter()` of
                    // `ctx.remaining_accounts()` starts at the first account,
                    // so a second such call would read the first again.
                    ("next" | "nth" | "by_ref" | "next_back" | "nth_back" | "peekable", _) => {
                        let method = call.method.to_string();
                        self.note(format!("`{}.{method}(..)` is left as written: the accounts after the context are `ctx.remaining_accounts()`, and each `iter()` of them starts at the first account. Bind one iterator, `let mut rest = ctx.remaining_accounts().iter();`, and read on from it", show(&call.receiver)));
                        Some(expr.clone())
                    }
                    // An adapter or a consumer takes the iterator the port
                    // reads them with as it is.
                    _ => None,
                }
            }
            other if is_field(other) => Some(each_one),
            _ => None,
        }
    }

    /// `expr` is a tail field read as a value: the field's view.
    fn tail_read(&mut self, expr: &mut Expr) -> bool {
        let Some(source) = self.tail_source(expr) else {
            return false;
        };
        if matches!(source, TailSource::Local(..)) {
            return false;
        }
        self.uses_tail(&source);
        *expr = source.view();
        true
    }

    /// `let name = x.f;` and the same through `&`, `.clone()` and a view:
    /// the getter's copy is bound first, so the view the name holds lives
    /// as long as the name. `let mut name = x.f.clone();` binds the copy
    /// itself, which `x.f = name;` writes back.
    fn tail_let(&mut self, stmt: &Stmt) -> Option<Vec<Stmt>> {
        let Stmt::Local(local) = stmt else {
            return None;
        };
        let init = local.init.as_ref().filter(|init| init.diverge.is_none())?;
        let (Pat::Ident(name), ty) = (match &local.pat {
            Pat::Type(typed) => (typed.pat.as_ref().clone(), Some(typed.ty.clone())),
            other => (other.clone(), None),
        }) else {
            return None;
        };
        if name.by_ref.is_some() || name.subpat.is_some() || ty.is_some() {
            return None;
        }
        let mut value = init.expr.as_ref();
        if let Expr::Reference(r) = value {
            if r.mutability.is_none() {
                value = &r.expr;
            }
        }
        let (read, method) = match value {
            Expr::MethodCall(call) if call.args.is_empty() => {
                match self.tail_source(&call.receiver) {
                    Some(source) => (source, Some(call.method.to_string())),
                    None => (self.tail_source(value)?, None),
                }
            }
            other => (self.tail_source(other)?, None),
        };
        let TailSource::Field { tail, .. } = &read else {
            return None;
        };
        let tail = *tail;
        let owned = read.owned();
        let ident = &name.ident;
        if name.mutability.is_some() {
            if !matches!(
                method.as_deref(),
                None | Some("clone" | "to_vec" | "to_string" | "to_owned")
            ) {
                return None;
            }
            self.uses_tail(&read);
            self.tail_locals.insert(ident.to_string(), tail);
            return Some(vec![parse_quote!(let mut #ident = #owned;)]);
        }
        let view: Expr = match (tail, method.as_deref()) {
            (Tail::Text(_), None | Some("clone" | "to_string" | "to_owned" | "as_str")) => {
                parse_quote!(#ident.as_str()?)
            }
            (Tail::Text(_), Some("as_bytes")) => parse_quote!(#ident.as_bytes()),
            (Tail::List(..), None | Some("clone" | "to_vec" | "as_slice")) => {
                parse_quote!(#ident.as_slice())
            }
            (Tail::List(..), Some("iter")) => parse_quote!(#ident.as_slice().iter()),
            _ => return None,
        };
        self.uses_tail(&read);
        Some(vec![
            parse_quote!(let #ident = #owned;),
            parse_quote!(let #ident = #view;),
        ])
    }

    /// `expr` as a place in a layout or a pod struct, a field or an
    /// element: how it reads.
    fn field(&self, expr: &Expr) -> Option<Kind> {
        match expr {
            Expr::Field(field) => {
                let Member::Named(name) = &field.member else {
                    return None;
                };
                let owner = self.struct_of(&field.base)?;
                self.facts.field_kind(&owner, &name.to_string())
            }
            Expr::Index(_) => Some(shape(&self.place_type(expr)?, &self.facts.pods)),
            _ => None,
        }
    }

    /// The layout or pod struct `expr` is: `self` in its impl, a local or
    /// a parameter of its type, an account the context holds, or a field
    /// or an element that holds a pod struct.
    fn struct_of(&self, expr: &Expr) -> Option<String> {
        match expr {
            Expr::Paren(p) => return self.struct_of(&p.expr),
            Expr::Unary(u) if matches!(u.op, UnOp::Deref(_)) => return self.struct_of(&u.expr),
            Expr::Path(p) => {
                if let (Root::Layout(layout), true) = (&self.root, p.path.is_ident("self")) {
                    return Some(layout.clone());
                }
                let local = p
                    .path
                    .get_ident()
                    .and_then(|i| self.layouts.get(&i.to_string()));
                if let Some(local) = local {
                    return Some(local.clone());
                }
            }
            _ => {}
        }
        // A layout's own `load(..)?`, and a load of an account
        // `AccountLoader::try_from` checked.
        if let Some(layout) = layout_load(expr, self.facts) {
            return Some(layout);
        }
        if let Some(Expr::Path(p)) = loaded(expr) {
            if let Some(view) = p
                .path
                .get_ident()
                .and_then(|i| self.views.get(&i.to_string()))
            {
                return last_ident(view);
            }
        }
        // An account, read in place, through `get()?`, or through Anchor's
        // `load()?` on an account that arrived zeroed.
        let base = self
            .under_getter(expr)
            .or_else(|| loaded(expr))
            .unwrap_or(expr);
        if let Some(account) = self.account(base) {
            return Some(self.holding(&account)?.layout.clone());
        }
        pod_name(&self.place_type(expr)?, &self.facts.pods)
    }

    /// The type a field or an element of a layout or a pod struct was
    /// declared with.
    fn place_type(&self, expr: &Expr) -> Option<Type> {
        match expr {
            Expr::Paren(p) => self.place_type(&p.expr),
            Expr::Path(p) => self.arrays.get(&p.path.get_ident()?.to_string()).cloned(),
            Expr::Field(field) => {
                let Member::Named(name) = &field.member else {
                    return None;
                };
                let owner = self.struct_of(&field.base)?;
                self.facts.field_type(&owner, &name.to_string()).cloned()
            }
            // A range of an array is a slice, not one element.
            Expr::Index(index) if matches!(peeled(&index.index), Expr::Range(_)) => None,
            Expr::Index(index) => match self.place_type(&index.expr)? {
                Type::Array(array) => Some(*array.elem),
                _ => None,
            },
            _ => None,
        }
    }

    /// A fixed layout of this crate declared once, which a struct literal
    /// builds whole.
    fn fixed_layout(&self, name: &str) -> bool {
        self.facts.states.get(name).is_some_and(|layout| {
            layout.owner.is_none() && !layout.dynamic() && !self.facts.twice.contains(name)
        })
    }

    /// The index expressions inside a place, `i` in `x.f[i].g`, which the
    /// rewrite of the place as a whole would not visit.
    fn visit_indices(&mut self, expr: &mut Expr) {
        match expr {
            Expr::Field(field) => self.visit_indices(&mut field.base),
            Expr::Paren(p) => self.visit_indices(&mut p.expr),
            Expr::Index(index) => {
                self.visit_expr_mut(&mut index.index);
                self.visit_indices(&mut index.expr);
            }
            _ => {}
        }
    }

    fn wire(&self, expr: &Expr) -> bool {
        self.field(expr) == Some(Kind::Wire)
    }

    /// Whether `expr` is a field or an element that became an array of
    /// wire values.
    fn wire_array(&self, expr: &Expr) -> bool {
        self.place_type(expr)
            .is_some_and(|ty| matches!(ty, Type::Array(_)) && wire_deep(&ty).is_some())
    }

    /// Whether `expr` reads the accounts, so a write cannot borrow them
    /// while it runs.
    fn reads_accounts(&self, expr: &Expr) -> bool {
        let words = words(expr);
        let root = match &self.root {
            Root::Ctx(ctx) => Some(ctx.as_str()),
            Root::Accounts | Root::Layout(_) => Some("self"),
            Root::Free => None,
        };
        root.is_some_and(|root| words.contains(root))
            || self.aliases.keys().any(|alias| words.contains(alias))
            || self.optionals.keys().any(|local| words.contains(local))
    }

    /// `let vault = &mut ctx.accounts.vault;` names the account again: the
    /// name and the account.
    fn alias(&self, local: &syn::Local) -> Option<(String, String)> {
        let (Pat::Ident(name), Some(init)) = (&local.pat, &local.init) else {
            return None;
        };
        if init.diverge.is_some() || name.subpat.is_some() {
            return None;
        }
        let mut value = init.expr.as_ref();
        if let Expr::Reference(r) = value {
            value = &r.expr;
        }
        Some((name.ident.to_string(), self.account(value)?))
    }

    /// Quasar's accessor `vault.balance()` reads the field. Gives the
    /// field and how it reads.
    fn accessor(&self, expr: &Expr) -> Option<(Expr, Kind)> {
        if !self.facts.quasar {
            return None;
        }
        let Expr::MethodCall(call) = expr else {
            return None;
        };
        if !call.args.is_empty() || call.turbofish.is_some() {
            return None;
        }
        let account = self.account(&call.receiver)?;
        let method = call.method.to_string();
        // The account's own, not a field's.
        if matches!(method.as_str(), "address" | "owner" | "lamports" | "data") {
            return None;
        }
        let (receiver, name) = (&call.receiver, &call.method);
        let context = self.context?;
        // The bump of an account the context created or checked against
        // seeds is the one the bind found.
        if method == "bump"
            && (context.created.contains(&account)
                || (context.seeded.contains(&account) && !context.held.contains_key(&account)))
        {
            if let Root::Ctx(ctx) = &self.root {
                let (ctx, account) = (format_ident!("{ctx}"), format_ident!("{account}"));
                return Some((parse_quote!(#ctx.bumps.#account), Kind::Byte));
            }
        }
        let held = context.held.get(&account)?;
        if self
            .facts
            .methods
            .contains(&(held.layout.clone(), method.clone()))
        {
            return None;
        }
        let layout = self.facts.states.get(&held.layout)?;
        let kind = layout.kind(&method)?;
        // A dynamic account's fixed field reads through `get()?`. Its tail
        // fields are read by `tail_expr`.
        if layout.dynamic() {
            return layout
                .fixed(&method)
                .then(|| (parse_quote!(#receiver.get()?.#name), kind));
        }
        Some((parse_quote!(#receiver.#name), kind))
    }

    /// `vault.set_inner(Vault { .. })` writes every field, and Quasar's
    /// `vault.set_balance(n)?` writes one.
    fn writes(&mut self, stmt: &Stmt) -> Option<Vec<Stmt>> {
        let Stmt::Expr(expr, Some(_)) = stmt else {
            return None;
        };
        let call = match expr {
            Expr::Try(tried) => tried.expr.as_ref(),
            other => other,
        };
        let Expr::MethodCall(call) = call else {
            return None;
        };
        let account = self.account(&call.receiver)?;
        let held = self.holding(&account)?;
        let layout = self.facts.states.get(&held.layout)?;
        let receiver = &call.receiver;
        let method = call.method.to_string();
        let [value] = call.args.iter().collect::<Vec<_>>()[..] else {
            return None;
        };
        if method == "set_inner" {
            let whole = match value {
                Expr::Reference(r) => r.expr.as_ref(),
                other => other,
            };
            let Expr::Struct(whole) = whole else {
                self.note("`set_inner` with a value that is not written out is left as written. Hopper's `set_inner` takes each field, in declaration order");
                return None;
            };
            if whole.rest.is_some() {
                self.note("`set_inner(T { .., ..rest })` is left as written. Hopper's `set_inner` takes every field: write out the ones the rest supplied");
                return None;
            }
            let mut values = Vec::new();
            for (name, _) in &layout.fields {
                let found = whole
                    .fields
                    .iter()
                    .find(|f| matches!(&f.member, Member::Named(m) if m == name))?;
                values.push(found.expr.clone());
            }
            let names: Vec<syn::Ident> = layout
                .fields
                .iter()
                .map(|(name, _)| format_ident!("{name}"))
                .collect();
            if layout.dynamic() {
                return Some(self.set_whole(receiver, layout, &held.layout, &names, &values));
            }
            // Every value is worked out before the write, as the original
            // built the whole value first.
            let stmt: Stmt = if values.iter().any(|v| self.reads_accounts(v)) {
                parse_quote!({
                    let (#(#names),*) = (#(#values),*);
                    #receiver.set_inner(#(#names),*)?;
                })
            } else {
                parse_quote!(#receiver.set_inner(#(#values),*)?;)
            };
            return Some(vec![stmt]);
        }
        if !self.facts.quasar
            || self
                .facts
                .methods
                .contains(&(held.layout.clone(), method.clone()))
        {
            return None;
        }
        let name = method.strip_prefix("set_")?;
        layout.kind(name)?;
        let name = format_ident!("{name}");
        Some(vec![parse_quote!(#receiver.#name = #value;)])
    }

    /// `set_inner` on an account with a tail: the fixed fields through
    /// `get_mut()?`, in declaration order, and the tail in one write.
    fn set_whole(
        &mut self,
        receiver: &Expr,
        layout: &Layout,
        name: &str,
        names: &[syn::Ident],
        values: &[Expr],
    ) -> Vec<Stmt> {
        // Every value is worked out before the write, as the original
        // built the whole value first.
        let staged = values.iter().any(|v| self.reads_accounts(v));
        let mut fixed: Vec<Expr> = Vec::new();
        let mut tail: Vec<TokenStream> = Vec::new();
        for (((field, _), ident), value) in layout.fields.iter().zip(names).zip(values) {
            let text = self.text(&owned_value(value));
            let value: Expr = if staged {
                parse_quote!(#ident)
            } else {
                value.clone()
            };
            let built: Expr = match layout.tail(field) {
                None => {
                    fixed.push(value);
                    continue;
                }
                Some(Tail::Text(_)) => match owned_value(&value) {
                    Expr::Lit(syn::ExprLit {
                        lit: syn::Lit::Str(s),
                        ..
                    }) if s.value().is_empty() => parse_quote!(Default::default()),
                    literal @ Expr::Lit(syn::ExprLit {
                        lit: syn::Lit::Str(_),
                        ..
                    }) => parse_quote!(HopperString::from_str(#literal)?),
                    owned if text => parse_quote!(HopperString::from_str(#owned)?),
                    owned => parse_quote!(HopperString::from_str(&#owned)?),
                },
                Some(Tail::List(..)) => match owned_value(&value) {
                    owned if empty_vec(&owned) => parse_quote!(Default::default()),
                    owned => parse_quote!(HopperVec::from_slice(&#owned)?),
                },
            };
            tail.push(quote!(#ident: #built));
        }
        self.notes.tails.insert(name.to_owned());
        self.notes.tail_types.insert(name.to_owned());
        let tail_type = format_ident!("{name}Tail");
        let writes: Vec<Stmt> = vec![
            parse_quote!(#receiver.get_mut()?.set_inner(#(#fixed),*)?;),
            parse_quote!(#receiver.tail_write(&#tail_type { #(#tail),* })?;),
        ];
        if staged {
            vec![parse_quote!({
                let (#(#names),*) = (#(#values),*);
                #(#writes)*
            })]
        } else {
            writes
        }
    }

    /// `field = field.checked_add(n).ok_or(e)?` is one checked update in
    /// place.
    fn checked_update(&mut self, left: &Expr, right: &Expr) -> Option<Expr> {
        let Expr::Try(tried) = right else { return None };
        let Expr::MethodCall(ok_or) = tried.expr.as_ref() else {
            return None;
        };
        let Expr::MethodCall(checked) = ok_or.receiver.as_ref() else {
            return None;
        };
        let method = match checked.method.to_string().as_str() {
            "checked_add" => quote!(checked_add_assign),
            "checked_sub" => quote!(checked_sub_assign),
            _ => return None,
        };
        // The left side may already read through `get_mut()?`.
        let mut receiver = (*checked.receiver).clone();
        self.through(&mut receiver, true);
        if ok_or.method != "ok_or"
            || ok_or.args.len() != 1
            || checked.args.len() != 1
            || text(&receiver) != text(left)
        {
            return None;
        }
        let (mut amount, mut error) = (checked.args[0].clone(), ok_or.args[0].clone());
        self.visit_expr_mut(&mut amount);
        self.visit_expr_mut(&mut error);
        Some(
            if self.reads_accounts(&amount) || reads_root(left, &amount) {
                parse_quote!({
                    let amount = #amount;
                    #left.#method(amount).map_err(|_| #error)?
                })
            } else {
                parse_quote!(#left.#method(#amount).map_err(|_| #error)?)
            },
        )
    }

    fn arguments(&mut self, mac: &ExprMacro) -> Option<Vec<Expr>> {
        let parsed = mac
            .mac
            .parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated)
            .ok()?;
        let mut args: Vec<Expr> = parsed.into_iter().collect();
        // `{:?}` of an array of wire values or of a struct that holds them
        // shows each value in its wrapper.
        if let Some(Expr::Lit(syn::ExprLit {
            lit: syn::Lit::Str(format),
            ..
        })) = args.first()
        {
            let format = format.value();
            if format.contains(":?}") || format.contains(":#?}") {
                let shown: Vec<String> = args
                    .iter()
                    .skip(1)
                    .filter(|arg| {
                        self.wire_array(arg)
                            || self.struct_of(arg).is_some_and(|owner| {
                                self.facts.pods.contains_key(&owner)
                                    || self.facts.states.contains_key(&owner)
                            })
                    })
                    .map(|arg| format!("`{}`", show(arg)))
                    .collect();
                if !shown.is_empty() {
                    self.note(format!("`{{:?}}` of {} shows each wire value in its wrapper, `WireU64(5)` where the original showed `5`", joined(&shown)));
                }
            }
        }
        for arg in &mut args {
            self.visit_expr_mut(arg);
        }
        Some(args)
    }

    fn macro_call(&mut self, mac: &ExprMacro) -> Option<Expr> {
        let name = mac.mac.path.segments.last()?.ident.to_string();
        let args = self.arguments(mac);
        // Hopper's macros return the error as written, so a custom error
        // becomes a `ProgramError` first.
        let error = |e: &Expr| -> Expr {
            if text(e).starts_with("ProgramError::") {
                e.clone()
            } else {
                parse_quote!(ProgramError::from(#e))
            }
        };
        match name.as_str() {
            "err" => {
                let args = args?;
                let [e] = args.as_slice() else { return None };
                let e = error(e);
                Some(parse_quote!(Err(#e)))
            }
            "error" => {
                let args = args?;
                let [e] = args.as_slice() else { return None };
                Some(error(e))
            }
            "require" => match args?.as_slice() {
                [condition, e] => {
                    let e = error(e);
                    Some(parse_quote!(require!(#condition, #e)))
                }
                _ => None,
            },
            // Each operand stays its own expression, and the default
            // error keeps Anchor's number.
            "require_eq" | "require_neq" | "require_keys_eq" | "require_keys_neq"
            | "require_gt" | "require_gte" => {
                let code = proc_macro2::Literal::u32_unsuffixed(match name.as_str() {
                    "require_eq" => 2501,
                    "require_keys_eq" => 2502,
                    "require_neq" => 2503,
                    "require_keys_neq" => 2504,
                    "require_gt" => 2505,
                    _ => 2506,
                });
                let ident = format_ident!("{name}");
                match args?.as_slice() {
                    [a, b] => Some(parse_quote!(#ident!(#a, #b, ProgramError::Custom(#code)))),
                    [a, b, e] => {
                        let e = error(e);
                        Some(parse_quote!(#ident!(#a, #b, #e)))
                    }
                    _ => None,
                }
            }
            "emit" => {
                let args = args?;
                self.emit(&args)
            }
            "emit_cpi" => {
                let args = args?;
                self.emit_cpi(&args)
            }
            _ => {
                // Any other macro whose arguments parse gets them back
                // rewritten, with the comma after the last where it was: a
                // macro's arms can tell the two apart.
                let args = args?;
                let trailing = mac.mac.tokens.clone().into_iter().last().is_some_and(
                    |t| matches!(t, proc_macro2::TokenTree::Punct(p) if p.as_char() == ','),
                );
                let mut out = mac.clone();
                out.mac.tokens = if trailing {
                    quote!(#(#args),*,)
                } else {
                    quote!(#(#args),*)
                };
                Some(Expr::Macro(out))
            }
        }
    }

    /// `emit!(Event { .. })` logs the event in Hopper's tagged form, or
    /// through its own `emit()` when it is over borrowed text.
    fn emit(&mut self, args: &[Expr]) -> Option<Expr> {
        if let [Expr::Struct(event)] = args {
            let name = event.path.segments.last()?.ident.to_string();
            if let Some(fields) = self.facts.borrowed_events.get(&name) {
                let event = self.borrowed_literal(event, fields, &name, "emit")?;
                return Some(parse_quote!(#event.emit()));
            }
        }
        let event = self.event_literal(args, "emit")?;
        let path = &event.path;
        Some(parse_quote!(
            hopper::events::emit_event_tagged(#path::EVENT_TAG, &#event)?
        ))
    }

    /// `emit_cpi!(Event { .. })` sends the event through the self-CPI of a
    /// context declared with `event_cpi`.
    fn emit_cpi(&mut self, args: &[Expr]) -> Option<Expr> {
        let Root::Ctx(ctx) = self.root.clone() else {
            self.note("`emit_cpi!` outside a handler is left as written. Hopper emits a self-CPI event with `ctx.emit_event_cpi(&event)` on a context declared with `#[accounts(event_cpi)]`");
            return None;
        };
        let ctx = format_ident!("{ctx}");
        if let [Expr::Struct(event)] = args {
            let name = event.path.segments.last()?.ident.to_string();
            if let Some(fields) = self.facts.borrowed_events.get(&name) {
                let event = self.borrowed_literal(event, fields, &name, "emit_cpi")?;
                return Some(parse_quote!(#ctx.emit_event_cpi(&#event.written()?)?));
            }
        }
        let event = self.event_literal(args, "emit_cpi")?;
        Some(parse_quote!(#ctx.emit_event_cpi(&#event)?))
    }

    /// An event over borrowed text as `emit!` writes it out: each `String`
    /// given as the text it was built from, and each `Vec<u8>` as the
    /// bytes. None, with a note, for a value the port cannot borrow.
    fn borrowed_literal(
        &mut self,
        event: &syn::ExprStruct,
        fields: &[(String, Logged, Type)],
        name: &str,
        by: &str,
    ) -> Option<syn::ExprStruct> {
        if event.rest.is_some() {
            self.note(format!(
                "`{by}!({name} {{ .. }})` with `..` is left as written: write each field out"
            ));
            return None;
        }
        let mut event = event.clone();
        for field in &mut event.fields {
            let Member::Named(member) = &field.member else {
                continue;
            };
            let logged = fields
                .iter()
                .find(|(name, ..)| member == name)
                .map(|(_, logged, _)| *logged);
            let value = match logged {
                Some(Logged::Text) => self.borrowed_text(&field.expr),
                Some(Logged::Bytes) => borrowed_bytes(&field.expr),
                _ => continue,
            };
            let Some(value) = value else {
                self.note(format!("`{by}!({name} {{ .. }})` is left as written: `{}` builds the value of `{member}`, which the event borrows. Give it text or bytes that last to the end of the statement", show(&field.expr)));
                return None;
            };
            // `label` stays `label` when that is all it is.
            let shorthand = matches!(&value, Expr::Path(p) if p.path.is_ident(member));
            field.expr = value;
            field.colon_token = if shorthand {
                None
            } else {
                Some(Default::default())
            };
        }
        Some(event)
    }

    /// The text a `String` was built from, borrowed: a literal, an
    /// argument that arrives as `&str`, or a reference to a local or a
    /// field. None for a value it would take building a string to give.
    fn borrowed_text(&self, value: &Expr) -> Option<Expr> {
        let value = unparen(value);
        let (source, converted) = match value {
            Expr::MethodCall(call)
                if call.args.is_empty()
                    && matches!(
                        call.method.to_string().as_str(),
                        "to_string" | "to_owned" | "into" | "clone"
                    ) =>
            {
                (call.receiver.as_ref(), call.method == "to_string")
            }
            Expr::Call(call)
                if call.args.len() == 1
                    && text(&call.func).replace(' ', "").ends_with("String::from") =>
            {
                (&call.args[0], false)
            }
            other => (other, false),
        };
        match unparen(source) {
            Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(_),
                ..
            }) => Some(source.clone()),
            Expr::Path(p)
                if p.path
                    .get_ident()
                    .is_some_and(|i| self.texts.contains(&i.to_string())) =>
            {
                Some(source.clone())
            }
            // `n.to_string()` of a number writes it out.
            _ if converted => None,
            Expr::Path(_) | Expr::Field(_) => Some(parse_quote!(&#source)),
            _ => None,
        }
    }

    fn event_literal(&mut self, args: &[Expr], by: &str) -> Option<syn::ExprStruct> {
        let [Expr::Struct(event)] = args else {
            self.note(format!("`{by}!` with an event that is not written out is left as written. Hopper logs an event with `hopper::events::emit_event_tagged(Event::EVENT_TAG, &event)`, and sends one through a self-CPI with `ctx.emit_event_cpi(&event)`"));
            return None;
        };
        let name = event.path.segments.last()?.ident.to_string();
        let fields = self.facts.events.get(&name)?;
        if event.rest.is_some() || fields.iter().any(|(_, kind)| *kind == Kind::Other) {
            self.note(format!(
                "`{by}!({name} {{ .. }})` is left as written: see the note on `{name}`"
            ));
            return None;
        }
        let mut event = event.clone();
        for field in &mut event.fields {
            let Member::Named(member) = &field.member else {
                continue;
            };
            if fields
                .iter()
                .any(|(name, kind)| member == name && *kind == Kind::Wire)
            {
                let value = operand(&field.expr);
                field.expr = parse_quote!(#value.into());
                field.colon_token.get_or_insert_with(Default::default);
            }
        }
        Some(event)
    }

    /// Anchor's context members are methods of Hopper's bound context.
    fn context_member(&mut self, expr: &Expr) -> Option<Expr> {
        let Root::Ctx(ctx) = self.root.clone() else {
            return None;
        };
        let ident = format_ident!("{ctx}");
        match expr {
            Expr::Field(field) if matches!(field.base.as_ref(), Expr::Path(p) if p.path.is_ident(ctx.as_str())) =>
            {
                let Member::Named(member) = &field.member else {
                    return None;
                };
                match member.to_string().as_str() {
                    "program_id" => Some(parse_quote!(#ident.program_id())),
                    "remaining_accounts" => {
                        self.note(REMAINING);
                        Some(parse_quote!(#ident.remaining_accounts_raw()))
                    }
                    _ => None,
                }
            }
            Expr::MethodCall(call)
                if call.method == "get" && text(&call.receiver) == format!("{ctx}.bumps") =>
            {
                self.note("`ctx.bumps.get(\"..\")` is left as written. Hopper's bumps are fields: `ctx.bumps.vault`");
                None
            }
            _ => None,
        }
    }

    /// Rewrites that look at a call once its parts are rewritten.
    fn after(&mut self, expr: &mut Expr) {
        // `&x.read_owner()`, the port's `x.owner`, under a method or a
        // field is the read itself, which a receiver takes as it is, and
        // under `*` it is the owner by value.
        match expr {
            Expr::MethodCall(call) => unref_owner(&mut call.receiver),
            Expr::Field(field) => unref_owner(&mut field.base),
            Expr::Unary(unary) if matches!(unary.op, UnOp::Deref(_)) => {
                if let Some(owner) = owner_read(&unary.expr) {
                    *expr = owner;
                    return;
                }
            }
            _ => {}
        }
        if let Some(call) = self.call(expr) {
            *expr = call;
            return;
        }
        if let Some(math) = self.math(expr) {
            *expr = math;
            return;
        }
        match expr {
            Expr::MethodCall(call) if call.args.is_empty() => {
                let receiver = call.receiver.clone();
                match call.method.to_string().as_str() {
                    // Anchor's `key()` gives the address by value. On the
                    // owner, an address itself, it is the owner.
                    "key" if !self.facts.quasar => {
                        *expr = if matches!(receiver.as_ref(), Expr::MethodCall(m) if m.method == "read_owner" && m.args.is_empty()) {
                            *receiver
                        } else if self.account(&receiver).is_some() {
                            parse_quote!(*#receiver.key())
                        } else {
                            parse_quote!(*#receiver.address())
                        };
                    }
                    // An account after the context, or one a local or a
                    // parameter took, is Hopper's `AccountView` itself.
                    "to_account_info" if self.loose_view(&receiver) => {
                        *expr = match receiver.as_ref() {
                            Expr::Path(_) => *receiver,
                            _ => parse_quote!(&#receiver),
                        };
                    }
                    // A clone of an account after the context, or of one a
                    // local or a parameter took, is the account itself, as
                    // its `to_account_info()` is.
                    "clone" | "to_owned" if self.loose_view(&receiver) => {
                        *expr = match receiver.as_ref() {
                            Expr::Path(_) | Expr::Reference(_) => *receiver,
                            _ => parse_quote!(&#receiver),
                        };
                    }
                    "to_account_info" | "cpi_handle" | "cpi_handle_mut" => {
                        *expr = parse_quote!(#receiver.as_account());
                    }
                    "data_is_empty" if self.viewed(&receiver) => call.method = format_ident!("is_data_empty"),
                    "try_borrow_data" if self.unheld_view(&receiver, false) => call.method = format_ident!("try_borrow"),
                    "try_borrow_mut_data" if self.unheld_view(&receiver, true) => {
                        call.method = format_ident!("try_borrow_mut");
                    }
                    "try_borrow_data" | "try_borrow_mut_data" if self.held_view(&receiver).is_some() => {
                        let write = call.method == "try_borrow_mut_data";
                        self.note(held_borrow(&call.method.to_string(), &receiver, write));
                    }
                    // Anchor's `AccountInfo` keeps its data and its balance
                    // in `RefCell`s, which Hopper's `AccountView` borrows and
                    // reads through methods.
                    "borrow" | "borrow_mut" => {
                        let write = call.method == "borrow_mut";
                        if let Some(account) = self.info_cell(&receiver, "data") {
                            if self.unheld_view(&account, write) {
                                *expr = if write {
                                    parse_quote!(#account.try_borrow_mut()?)
                                } else {
                                    parse_quote!(#account.try_borrow()?)
                                };
                            } else if self.held_view(&account).is_some() {
                                self.note(held_borrow(&format!("data.{}", call.method), &account, write));
                            }
                        } else if self.info_cell(&receiver, "lamports").is_some() {
                            self.note(format!("`lamports.{}()` is left as written: Hopper reads the balance with `lamports()` and writes it with `set_lamports(..)`", call.method));
                        }
                    }
                    "get_lamports" => call.method = format_ident!("lamports"),
                    "owner" if self.facts.quasar && self.account(&receiver).is_some() => {
                        *expr = parse_quote!(&#receiver.as_account().read_owner());
                    }
                    "owner" if self.quasar_view(&receiver) == Some(false) => {
                        *expr = parse_quote!(&#receiver.read_owner());
                    }
                    // The entry of any account of the context, one held in
                    // place included, is its view.
                    "entry" | "entry_mut" if self.facts.quasar && self.account(&receiver).is_some() => {
                        *expr = parse_quote!(#receiver.as_account());
                    }
                    // Quasar's wrappers lend the account's data as a slice,
                    // and its entry in the input, which reads its flags.
                    // Hopper's `AccountView` lends the data through a
                    // checked borrow and is the entry itself.
                    "data" | "data_mut" | "entry" | "entry_mut" if self.quasar_view(&receiver).is_some() => {
                        let field = self.quasar_view(&receiver) == Some(true);
                        *expr = match call.method.to_string().as_str() {
                            "data" => parse_quote!(#receiver.try_borrow()?),
                            "data_mut" => parse_quote!(#receiver.try_borrow_mut()?),
                            _ if field => parse_quote!(#receiver.as_account()),
                            _ => *receiver,
                        };
                    }
                    // The length of the data a Quasar wrapper lent reads
                    // the length, which takes no borrow.
                    "len" | "is_empty" if self.facts.quasar => {
                        if let Expr::Try(tried) = receiver.as_ref() {
                            if let Expr::MethodCall(m) = tried.expr.as_ref() {
                                if m.method == "try_borrow" && m.args.is_empty() && self.quasar_view(&m.receiver).is_some() {
                                    let account = &m.receiver;
                                    *expr = if call.method == "len" {
                                        parse_quote!(#account.data_len())
                                    } else {
                                        parse_quote!(#account.is_data_empty())
                                    };
                                }
                            }
                        }
                    }
                    "reload" => self.note("`reload()` is left as written. A held account reads its data in place, so there is nothing to reload: drop the call"),
                    "bump" if self.account(&receiver).is_some() => self.note("`bump()` is left as written. Hopper's bumps are on the bound context: `ctx.bumps.<account>`"),
                    "try_borrow_lamports" | "try_borrow_mut_lamports" | "try_borrow_mut_data" | "try_borrow_data" => self.note(format!("`{}()` is left as written. Hopper reads the balance with `lamports()`, writes it with `set_lamports(..)` and moves lamports with `transfer_lamports(from, to, amount)`, and reads data through the layout", call.method)),
                    _ => {}
                }
            }
            // Anchor's error context adds a log line saying where the error
            // was made. The program returns the same error without it.
            Expr::MethodCall(call)
                if call.args.len() == 1
                    && matches!(
                        call.method.to_string().as_str(),
                        "with_source" | "with_account_name" | "with_pubkeys" | "with_values"
                    )
                    && text(&call.receiver).starts_with("ProgramError::") =>
            {
                let method = call.method.to_string();
                *expr = (*call.receiver).clone();
                self.note(format!("`.{method}(..)` is dropped: Anchor added a log line saying where the error was made, and the program returns the same error. Hopper's `check-logs` feature logs the place of each failed `require!`"));
            }
            // A failed conversion between integers is Anchor's error 4102,
            // `InvalidNumericConversion`, through its `From<TryFromIntError>`.
            Expr::Try(tried)
                if !self.facts.quasar
                    && !self.facts.converts
                    && numeric_conversion(&tried.expr) =>
            {
                let inner = (*tried.expr).clone();
                *tried.expr = parse_quote!(#inner.map_err(|_| ProgramError::Custom(4102)));
                self.note("`?` on a conversion between integers returns `ProgramError::Custom(4102)` when it fails: Anchor's `InvalidNumericConversion`, the same number");
            }
            // `realloc(len, zero)` is `resize(len)`, which zeroes what it
            // adds. On an account the context holds in place for writing,
            // the hold's own `resize`, which keeps the hold.
            Expr::MethodCall(call)
                if !self.facts.quasar
                    && ((call.method == "realloc" && call.args.len() == 2)
                        || (call.method == "resize" && call.args.len() == 1)) =>
            {
                let receiver = (*call.receiver).clone();
                let len = call.args[0].clone();
                let realloc = call.method == "realloc";
                if realloc
                    && !matches!(
                        unparen(&call.args[1]),
                        Expr::Lit(_) | Expr::Path(_) | Expr::Field(_)
                    )
                {
                    self.note("`realloc(len, ..)` with a flag that does work is left as written. Hopper's `resize(len)` zeroes what it adds");
                    return;
                }
                match self.held_view(&receiver) {
                    Some(true) => match peeled(&receiver) {
                        Expr::MethodCall(m) if m.method == "as_account" && m.args.is_empty() => {
                            let held = &m.receiver;
                            *expr = parse_quote!(#held.resize(#len));
                        }
                        _ => self.note(format!("`{}` is left as written: the context holds this account in place, and Hopper refuses a resize of its view while it does. Resize the account the context holds, `ctx.accounts.<account>.resize(len)`", show(&*call))),
                    },
                    Some(false) => self.note(format!("`{}` is left as written: the context holds this account in place for reading, and Hopper refuses a resize while it does. Declare the account `mut` and resize it as `ctx.accounts.<account>.resize(len)`", show(&*call))),
                    None if realloc && self.viewed(&receiver) => *expr = parse_quote!(#receiver.resize(#len)),
                    None => {}
                }
            }
            // Hopper's `assign` is `unsafe`: the caller makes sure the
            // program may give the account away.
            Expr::MethodCall(call)
                if !self.facts.quasar
                    && call.method == "assign"
                    && call.args.len() == 1
                    && self.viewed(&call.receiver) =>
            {
                self.notes.require_assignment(&self.place);
            }
            Expr::MethodCall(call) if call.method == "exit" => {
                self.note("`exit(..)` is left as written. A held account writes in place, so there is nothing to flush: drop the call");
            }
            // Anchor's `AccountInfo` has the address in its field `key`:
            // the wrapper's `key()`, or the view's `address()`.
            Expr::Field(field)
                if !self.facts.quasar
                    && matches!(&field.member, Member::Named(m) if m == "key") =>
            {
                let base = field.base.clone();
                // `Account`, `InterfaceAccount` and `Sysvar` deref to their
                // data, so `.key` on one is a field of it.
                let own = self.account(&base).filter(|account| {
                    self.context
                        .is_some_and(|context| context.infos.contains(account))
                });
                let viewed = matches!(base.as_ref(), Expr::MethodCall(m) if m.method == "as_account" && m.args.is_empty());
                if own.is_some() {
                    *expr = parse_quote!(#base.key());
                } else if viewed || self.viewed(&base) {
                    *expr = parse_quote!(#base.address());
                }
            }
            // `AccountInfo`'s flags are methods of Hopper's `AccountView`,
            // which reads the owner with `read_owner()`.
            Expr::Field(field) if self.viewed(&field.base) => {
                let base = field.base.clone();
                let Member::Named(member) = field.member.clone() else {
                    return;
                };
                match member.to_string().as_str() {
                    "is_signer" | "is_writable" | "executable" => {
                        *expr = parse_quote!(#base.#member())
                    }
                    "owner" => *expr = parse_quote!(&#base.read_owner()),
                    _ => {}
                }
            }
            // `x.owner == &id` is Hopper's `x.owned_by(&id)`.
            Expr::Binary(binary) if matches!(binary.op, BinOp::Eq(_) | BinOp::Ne(_)) => {
                let owned = owned_by(&binary.left, &binary.right)
                    .or_else(|| owned_by(&binary.right, &binary.left));
                if let Some(owned) = owned {
                    *expr = if matches!(binary.op, BinOp::Ne(_)) {
                        parse_quote!(!#owned)
                    } else {
                        owned
                    };
                }
            }
            Expr::Call(call) => {
                let func = text(&call.func);
                if func == "solana_program_log::log" || func.ends_with("::sol_log") {
                    let args = &call.args;
                    *expr = parse_quote!(msg!(#args));
                } else if (func == "set_return_data" || func.ends_with("program::set_return_data"))
                    && call.args.len() == 1
                {
                    let args = &call.args;
                    *expr = parse_quote!(hopper::cpi::set_return_data(#args));
                } else if func == "sol_log_data" || func.ends_with("::sol_log_data") {
                    // One log entry of the parts, as the original wrote.
                    let args = &call.args;
                    *expr = parse_quote!(hopper::events::emit_slices(#args));
                } else if call.args.len() == 1
                    && ((func.starts_with("anchor_lang::") && func.ends_with("::Error::from"))
                        || (func == "Error::from" && !self.facts.types.contains("Error")))
                {
                    let arg = &call.args[0];
                    *expr = if text(arg).starts_with("ProgramError::") {
                        arg.clone()
                    } else {
                        parse_quote!(ProgramError::from(#arg))
                    };
                } else if let Some(derived) = ata_address(&func, &call.args) {
                    *expr = derived;
                } else if let Some(sysvar) = sysvar_read(&func, call.args.len(), self.facts) {
                    let shown = show(&call.func);
                    let sysvar = format_ident!("{sysvar}");
                    *expr = parse_quote!(#sysvar::get());
                    self.note(format!("`{shown}` reads the sysvar with `{sysvar}::get()`, the same values. The context still checks the account it was given"));
                } else if let Some(name) = program_address(&call.func) {
                    let (shown, args) = (show(&call.func), call.args.clone());
                    let ident = format_ident!("{name}");
                    *expr = if name == "try_find_program_address" {
                        parse_quote!(hopper::hopper_runtime::pda::#ident(#args).ok())
                    } else {
                        parse_quote!(hopper::pda::#ident(#args))
                    };
                    if name != "create_program_address" {
                        self.note(format!("`{shown}` became `hopper::pda::{name}`, which searches for the bump on every call. An account the context declares with `seeds = [..], bump` has its bump found once, at bind: `ctx.bumps.<account>`"));
                    }
                } else if func.ends_with("find_program_address")
                    || func.ends_with("create_program_address")
                {
                    self.note(format!(
                        "`{}` is left as written. Hopper derives addresses with `hopper::pda`",
                        show(&call.func)
                    ));
                } else if call.args.len() == 1 && self.solana_next(&call.func) {
                    // The next account, or the refusal the original gave
                    // when there was none.
                    let iter = operand(&call.args[0]);
                    *expr = parse_quote!(#iter.next().ok_or(ProgramError::NotEnoughAccountKeys));
                } else if let Some(built) = self.wrapper_from(call) {
                    *expr = built;
                }
            }
            _ => {}
        }
    }

    /// `a.sub_lamports(n)?; b.add_lamports(n)?;`, and the same two steps on
    /// the balances, `**a.lamports.borrow_mut() -= n;` and `+= n`, which
    /// the port wrote as checked `set_lamports(..)`, is one direct move, in
    /// either order. Anchor's `sub_lamports` or `add_lamports` alone sets
    /// the balance, checked as Anchor checked it.
    fn lamport_moves(&mut self, block: &mut syn::Block) {
        let mut at = 0;
        while at < block.stmts.len() {
            let Some(step) = lamport_step(&block.stmts[at]) else {
                at += 1;
                continue;
            };
            let other = block.stmts.get(at + 1).and_then(lamport_step);
            match other {
                Some(other)
                    if step.add != other.add
                        && step.tried
                        && text(&step.amount) == text(&other.amount) =>
                {
                    let tried = other.tried;
                    let (debit, credit) = if step.add { (other, step) } else { (step, other) };
                    let anchor = debit.anchor;
                    let (from, to) = (self.lamport_view(debit.account), self.lamport_view(credit.account));
                    let amount = debit.amount;
                    let moved: Expr = parse_quote!(transfer_lamports(#from, #to, #amount));
                    block.stmts[at] = if tried {
                        parse_quote!(#moved?;)
                    } else {
                        Stmt::Expr(moved, None)
                    };
                    block.stmts.remove(at + 1);
                    let refused = if anchor {
                        "Anchor's `sub_lamports` returned `ArithmeticOverflow`"
                    } else {
                        "the original's subtraction from the balance panicked"
                    };
                    self.note(format!("`transfer_lamports` moves the lamports in one step. It refuses an overdraft with `InsufficientFunds`, where {refused}, and it refuses a read-only account with `Immutable` before it moves anything, even 0 lamports, where the runtime refused only a changed balance"));
                }
                _ if !step.anchor => self.note("a change to a balance through `lamports.borrow_mut()` became `set_lamports(..)` with the arithmetic checked: an overflow returns `ArithmeticOverflow`, where the original's arithmetic panicked"),
                _ => {
                    if step.tried && steady(&step.account) {
                        let account = self.lamport_receiver(step.account);
                        let amount = step.amount;
                        let checked = if step.add { format_ident!("checked_add") } else { format_ident!("checked_sub") };
                        block.stmts[at] = parse_quote!(#account.set_lamports(#account.lamports().#checked(#amount).ok_or(ProgramError::ArithmeticOverflow)?)?;);
                    } else {
                        self.note("`add_lamports` or `sub_lamports` without `?`, or on an account a call names, is left as written. Hopper writes a balance with `set_lamports(..)` and moves lamports between two accounts with `transfer_lamports(from, to, amount)`");
                    }
                }
            }
            at += 1;
        }
    }

    /// An account as `transfer_lamports` takes it, Hopper's `&AccountView`:
    /// an account of the context through `as_account()`, and one after the
    /// context, or one a local or a parameter took, as it is or borrowed.
    fn lamport_view(&self, account: Expr) -> Expr {
        if matches!(peeled(&account), Expr::MethodCall(m) if m.method == "as_account" && m.args.is_empty())
        {
            return account;
        }
        if self.loose_view(&account) {
            return match &account {
                Expr::Path(_) | Expr::Reference(_) => account,
                _ => parse_quote!(&#account),
            };
        }
        parse_quote!(#account.as_account())
    }

    /// An account whose balance a method sets: one of the context through
    /// `as_account()`, as `State` and `StateMut` deref to the layout.
    fn lamport_receiver(&self, account: Expr) -> Expr {
        let viewed = matches!(peeled(&account), Expr::MethodCall(m) if m.method == "as_account" && m.args.is_empty());
        if viewed || self.loose_view(&account) {
            account
        } else {
            parse_quote!(#account.as_account())
        }
    }

    /// Anchor's `AccountInfo` keeps its balance in a `RefCell`:
    /// `**x.lamports.borrow()`, `**x.try_borrow_lamports()?` and
    /// `x.try_lamports()?` read it, and `**x.lamports.borrow_mut() = v`,
    /// `-= n` and `+= n` write it. Hopper's `AccountView` reads the balance
    /// with `lamports()` and writes it with `set_lamports(..)`, the
    /// arithmetic checked as Anchor's own `sub_lamports` and `add_lamports`
    /// check it. A borrow of the data that only takes its length reads the
    /// length, which takes no borrow.
    fn balance_cell(&mut self, expr: &mut Expr) -> bool {
        if self.facts.quasar {
            return false;
        }
        // `x.try_lamports()?`
        if let Expr::Try(tried) = &*expr {
            if let Expr::MethodCall(m) = unparen(&tried.expr) {
                if m.method == "try_lamports" && m.args.is_empty() && self.viewed(&m.receiver) {
                    let mut account = (*m.receiver).clone();
                    self.visit_expr_mut(&mut account);
                    *expr = parse_quote!(#account.lamports());
                    return true;
                }
            }
        }
        // `x.data.borrow().len()` and `.is_empty()`, and the same through
        // `try_borrow_data()?`.
        if let Expr::MethodCall(m) = &*expr {
            let method = m.method.to_string();
            if m.args.is_empty() && matches!(method.as_str(), "len" | "is_empty") {
                if let Some(mut account) =
                    data_cell(&m.receiver).filter(|account| self.viewed(account))
                {
                    self.visit_expr_mut(&mut account);
                    *expr = if method == "len" {
                        parse_quote!(#account.data_len())
                    } else {
                        parse_quote!(#account.is_data_empty())
                    };
                    return true;
                }
            }
        }
        let (cell, change) = match &*expr {
            Expr::Assign(assign) => (assign.left.as_ref(), Some((None, (*assign.right).clone()))),
            Expr::Binary(binary)
                if matches!(binary.op, BinOp::AddAssign(_) | BinOp::SubAssign(_)) =>
            {
                (
                    binary.left.as_ref(),
                    Some((
                        Some(matches!(binary.op, BinOp::AddAssign(_))),
                        (*binary.right).clone(),
                    )),
                )
            }
            other => (other, None),
        };
        let Some((mut account, write)) = lamport_cell(cell) else {
            return false;
        };
        if !self.viewed(&account) || (change.is_some() && !write) {
            return false;
        }
        if matches!(change, Some((Some(_), _))) && !steady(&account) {
            self.note("a change to a balance through `lamports.borrow_mut()` on an account named by a call is left as written. Hopper writes the balance with `set_lamports(..)`");
            return false;
        }
        self.visit_expr_mut(&mut account);
        *expr = match change {
            None => parse_quote!(#account.lamports()),
            Some((None, mut value)) => {
                self.visit_expr_mut(&mut value);
                parse_quote!(#account.set_lamports(#value)?)
            }
            Some((Some(add), mut amount)) => {
                self.visit_expr_mut(&mut amount);
                let checked = if add {
                    format_ident!("checked_add")
                } else {
                    format_ident!("checked_sub")
                };
                parse_quote!(#account.set_lamports(#account.lamports().#checked(#amount).ok_or(ProgramError::ArithmeticOverflow)?)?)
            }
        };
        true
    }

    /// `Signer::try_from(x)` and the other wrappers Anchor builds over an
    /// `AccountInfo`: Hopper's constructor over the `AccountView`, which
    /// checks what Anchor's checked. `Account::<T>::try_from` of a layout
    /// of the crate is rewritten where it is bound to a name.
    fn wrapper_from(&mut self, call: &syn::ExprCall) -> Option<Expr> {
        if self.facts.quasar || call.args.len() != 1 {
            return None;
        }
        let Expr::Path(func) = call.func.as_ref() else {
            return None;
        };
        if func.qself.is_some() {
            return None;
        }
        let segments: Vec<&syn::PathSegment> = func.path.segments.iter().collect();
        let [.., wrapper, method] = segments.as_slice() else {
            return None;
        };
        let method = method.ident.to_string();
        if method != "try_from" && method != "try_from_unchecked" {
            return None;
        }
        let types: Vec<&Type> = match &wrapper.arguments {
            PathArguments::AngleBracketed(args) => args
                .args
                .iter()
                .filter_map(|a| match a {
                    GenericArgument::Type(t) => Some(t),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        let arg = &call.args[0];
        let wrapper = wrapper.ident.to_string();
        match (wrapper.as_str(), method.as_str()) {
            ("Signer", "try_from") => Some(parse_quote!(Signer::try_new(#arg))),
            ("SystemAccount", "try_from") => Some(parse_quote!(SystemAccount::try_new(#arg))),
            ("UncheckedAccount", "try_from") => Some(parse_quote!(UncheckedAccount::new(#arg))),
            ("Program", "try_from") => match types.last().and_then(|p| program_marker(p)) {
                Some(marker) => Some(parse_quote!(Program::<#marker>::try_new(#arg))),
                None => {
                    self.note(format!("`{}` is left as written. Hopper names a program with a marker type that implements `ProgramId`, and `Program::<P>::try_new(view)` checks the account against it", show(&call.func)));
                    None
                }
            },
            ("Interface", "try_from")
                if types.last().and_then(|a| last_ident(a)).as_deref()
                    == Some("TokenInterface") =>
            {
                Some(parse_quote!(Interface::<TokenPrograms>::try_new(#arg)))
            }
            ("Account" | "InterfaceAccount", _) => {
                let inner = types.last().and_then(|t| last_ident(t));
                match inner.as_deref() {
                    Some("TokenAccount" | "Mint") => self.note(format!("`{}` is left as written. Hopper checks a token account's or a mint's owner with `owned_by(&hopper::token::TOKEN_PROGRAM_ID)` and reads its fields with `hopper::token::InterfaceTokenAccount::from_data` and `InterfaceMint::from_data`", show(&call.func))),
                    _ if method == "try_from_unchecked" => self.note(format!("`{}` is left as written: it skipped the discriminator check, which Hopper's `State::try_new(view, &crate::ID)` makes", show(&call.func))),
                    _ => self.note(format!("`{}` is left as written. Bound to a name, `Account::<T>::try_from` of a layout of this crate becomes `State::<T>::try_new(view, &crate::ID)`, or `StateMut` where the handler writes it back with `exit(..)`", show(&call.func))),
                }
                None
            }
            _ => None,
        }
    }

    /// `let data = Account::<T>::try_from(info)?;` over a layout of the
    /// crate. Anchor checked the owner and the discriminator and copied the
    /// account, and only `data.exit(..)` wrote the copy back. Hopper's
    /// `State::try_new` checks both and holds the layout in place for
    /// reading. Where the statements after it write the copy back,
    /// `StateMut::try_new` also checks that the account is writable, and
    /// the writes land in place, so the `exit(..)` calls go. The name and
    /// `T`.
    fn account_let(&mut self, stmt: &mut Stmt, rest: &mut [Stmt]) -> Option<(String, String)> {
        if self.facts.quasar {
            return None;
        }
        let Stmt::Local(local) = stmt else {
            return None;
        };
        let (pat, annotated) = match &local.pat {
            Pat::Type(typed) => (typed.pat.as_ref(), Some(typed.ty.as_ref())),
            other => (other, None),
        };
        let Pat::Ident(name) = pat else { return None };
        if name.by_ref.is_some() || name.subpat.is_some() {
            return None;
        }
        let init = local.init.as_ref()?;
        if init.diverge.is_some() {
            return None;
        }
        let Expr::Try(tried) = init.expr.as_ref() else {
            return None;
        };
        let Expr::Call(call) = tried.expr.as_ref() else {
            return None;
        };
        let Expr::Path(func) = call.func.as_ref() else {
            return None;
        };
        let segments: Vec<&syn::PathSegment> = func.path.segments.iter().collect();
        let [.., wrapper, method] = segments.as_slice() else {
            return None;
        };
        if wrapper.ident != "Account" || method.ident != "try_from" || call.args.len() != 1 {
            return None;
        }
        let given = match &wrapper.arguments {
            PathArguments::AngleBracketed(args) => args.args.iter().find_map(|a| match a {
                GenericArgument::Type(t) => Some(t.clone()),
                _ => None,
            }),
            _ => None,
        };
        let layout = given
            .or_else(|| annotated.and_then(|ty| type_args(ty).last().map(|t| (*t).clone())))?;
        let layout_name = last_ident(&layout)?;
        if !self.fixed_layout(&layout_name) {
            return None;
        }
        let ident = name.ident.clone();
        let shown = show(&layout);
        let uses = local_uses(rest, &ident.to_string());
        let account = call.args[0].clone();
        if uses.exits > uses.top_exits || (uses.written && uses.exits == 0) {
            self.note(format!("`Account::<{shown}>::try_from` is left as written: Anchor copied the account, and the handler writes the copy without writing it back with `exit(..)` at the top of the block. Hopper's `StateMut::<{shown}>::try_new(view, &crate::ID)` writes in place"));
            return None;
        }
        if uses.exits > 0 {
            for later in rest.iter_mut() {
                if exit_of(later, &ident.to_string()) {
                    // A statement the walk skips.
                    *later = parse_quote!((););
                }
            }
            *stmt =
                parse_quote!(let mut #ident = StateMut::<#layout>::try_new(#account, &crate::ID)?;);
            self.note(format!("`Account::<{shown}>::try_from` became `StateMut::<{shown}>::try_new`, which checks the owner and the layout as Anchor did, and also that the account is writable. It holds the account in place, so the writes land as they happen and `exit(..)` is dropped. While it holds the account, any other borrow of the account is refused"));
        } else {
            *stmt = parse_quote!(let #ident = State::<#layout>::try_new(#account, &crate::ID)?;);
            self.note(format!("`Account::<{shown}>::try_from` became `State::<{shown}>::try_new`, which checks the owner and the layout as Anchor did and holds the account in place for reading, where Anchor read a copy. While it holds the account, a borrow of the account for writing is refused"));
        }
        Some((ident.to_string(), layout_name))
    }
}

/// One step of a lamport move: `x.sub_lamports(n)?` or `x.add_lamports(n)?`
/// as Anchor wrote it, or the checked `set_lamports(..)` the port wrote for
/// `**x.lamports.borrow_mut() -= n` or `+= n`.
struct LamportStep {
    account: Expr,
    amount: Expr,
    add: bool,
    /// The step ends in `?`.
    tried: bool,
    /// Anchor's `sub_lamports` or `add_lamports`, which Hopper's
    /// `AccountView` does not have.
    anchor: bool,
}

fn lamport_step(stmt: &Stmt) -> Option<LamportStep> {
    let (expr, last) = match stmt {
        Stmt::Expr(expr, semi) => (expr, semi.is_none()),
        _ => return None,
    };
    let (call, tried) = match expr {
        Expr::Try(t) => (t.expr.as_ref(), true),
        other => (other, false),
    };
    let Expr::MethodCall(call) = call else {
        return None;
    };
    if call.args.len() != 1 || !(tried || last) {
        return None;
    }
    let method = call.method.to_string();
    match method.as_str() {
        "sub_lamports" | "add_lamports" => Some(LamportStep {
            account: (*call.receiver).clone(),
            amount: call.args[0].clone(),
            add: method == "add_lamports",
            tried,
            anchor: true,
        }),
        // `x.set_lamports(x.lamports().checked_sub(n).ok_or(ProgramError::ArithmeticOverflow)?)?`
        "set_lamports" if tried => {
            let Expr::Try(value) = &call.args[0] else {
                return None;
            };
            let Expr::MethodCall(or) = value.expr.as_ref() else {
                return None;
            };
            if or.method != "ok_or"
                || or.args.len() != 1
                || text(&or.args[0]) != "ProgramError::ArithmeticOverflow"
            {
                return None;
            }
            let Expr::MethodCall(checked) = or.receiver.as_ref() else {
                return None;
            };
            let add = match checked.method.to_string().as_str() {
                "checked_add" => true,
                "checked_sub" => false,
                _ => return None,
            };
            let Expr::MethodCall(read) = checked.receiver.as_ref() else {
                return None;
            };
            if checked.args.len() != 1
                || read.method != "lamports"
                || !read.args.is_empty()
                || text(&read.receiver) != text(&call.receiver)
            {
                return None;
            }
            Some(LamportStep {
                account: (*call.receiver).clone(),
                amount: checked.args[0].clone(),
                add,
                tried,
                anchor: false,
            })
        }
        _ => None,
    }
}

/// The account whose balance `**cell` is, `**x.lamports.borrow()`,
/// `**x.lamports.borrow_mut()`, `**x.try_borrow_lamports()?` or
/// `**x.try_borrow_mut_lamports()?`, and whether it is borrowed for
/// writing.
fn lamport_cell(expr: &Expr) -> Option<(Expr, bool)> {
    let Expr::Unary(outer) = unparen(expr) else {
        return None;
    };
    let Expr::Unary(inner) = unparen(&outer.expr) else {
        return None;
    };
    if !matches!(outer.op, UnOp::Deref(_)) || !matches!(inner.op, UnOp::Deref(_)) {
        return None;
    }
    match unparen(&inner.expr) {
        Expr::MethodCall(m)
            if m.args.is_empty()
                && matches!(m.method.to_string().as_str(), "borrow" | "borrow_mut") =>
        {
            let Expr::Field(field) = unparen(&m.receiver) else {
                return None;
            };
            matches!(&field.member, Member::Named(n) if n == "lamports")
                .then(|| ((*field.base).clone(), m.method == "borrow_mut"))
        }
        Expr::Try(tried) => match unparen(&tried.expr) {
            Expr::MethodCall(m)
                if m.args.is_empty()
                    && matches!(
                        m.method.to_string().as_str(),
                        "try_borrow_lamports" | "try_borrow_mut_lamports"
                    ) =>
            {
                Some(((*m.receiver).clone(), m.method == "try_borrow_mut_lamports"))
            }
            _ => None,
        },
        _ => None,
    }
}

/// The account whose data `expr` borrows: `x.data.borrow()`,
/// `x.data.borrow_mut()`, `x.try_borrow_data()?` or
/// `x.try_borrow_mut_data()?`.
fn data_cell(expr: &Expr) -> Option<Expr> {
    match unparen(expr) {
        Expr::MethodCall(m)
            if m.args.is_empty()
                && matches!(m.method.to_string().as_str(), "borrow" | "borrow_mut") =>
        {
            let Expr::Field(field) = unparen(&m.receiver) else {
                return None;
            };
            matches!(&field.member, Member::Named(n) if n == "data").then(|| (*field.base).clone())
        }
        Expr::Try(tried) => match unparen(&tried.expr) {
            Expr::MethodCall(m)
                if m.args.is_empty()
                    && matches!(
                        m.method.to_string().as_str(),
                        "try_borrow_data" | "try_borrow_mut_data"
                    ) =>
            {
                Some((*m.receiver).clone())
            }
            _ => None,
        },
        _ => None,
    }
}

fn unparen(mut expr: &Expr) -> &Expr {
    loop {
        match expr {
            Expr::Paren(p) => expr = &p.expr,
            Expr::Group(g) => expr = &g.expr,
            other => return other,
        }
    }
}

/// Hopper's constructor of a wrapper that derefs to the `AccountView` it
/// wraps, as the port writes Anchor's `Signer::try_from(x)?` and the
/// others.
fn wrapper_built(expr: &Expr) -> bool {
    let call = match unparen(expr) {
        Expr::Try(tried) => unparen(&tried.expr),
        other => other,
    };
    let Expr::Call(call) = call else { return false };
    let Expr::Path(func) = call.func.as_ref() else {
        return false;
    };
    let names: Vec<String> = func
        .path
        .segments
        .iter()
        .map(|s| s.ident.to_string())
        .collect();
    match names.as_slice() {
        [wrapper, method] => {
            (method == "try_new"
                && matches!(
                    wrapper.as_str(),
                    "Signer" | "SystemAccount" | "Program" | "Interface"
                ))
                || (method == "new" && wrapper == "UncheckedAccount")
        }
        _ => false,
    }
}

/// Whether naming an account twice names the same account and does
/// nothing else: a name, a field of one, its view, or an element of a
/// slice at a name or a number.
fn steady(expr: &Expr) -> bool {
    match expr {
        Expr::Path(_) | Expr::Lit(_) => true,
        Expr::Paren(p) => steady(&p.expr),
        Expr::Group(g) => steady(&g.expr),
        Expr::Reference(r) => steady(&r.expr),
        Expr::Unary(u) if matches!(u.op, UnOp::Deref(_)) => steady(&u.expr),
        Expr::Field(f) => steady(&f.base),
        Expr::Index(i) => steady(&i.expr) && steady(&i.index),
        Expr::MethodCall(m) => {
            m.args.is_empty()
                && matches!(
                    m.method.to_string().as_str(),
                    "as_account" | "to_account_info" | "remaining_accounts_raw"
                )
                && steady(&m.receiver)
        }
        _ => false,
    }
}

/// How the statements after `let name = Account::<T>::try_from(..)?;` use
/// `name`: whether they write it, and how many calls to `name.exit(..)`
/// there are, in all and as statements of their own.
struct LocalUses {
    written: bool,
    exits: usize,
    top_exits: usize,
}

fn local_uses(stmts: &[Stmt], name: &str) -> LocalUses {
    struct Uses<'n> {
        name: &'n str,
        written: bool,
        exits: usize,
    }
    impl<'ast> Visit<'ast> for Uses<'_> {
        fn visit_expr(&mut self, expr: &'ast Expr) {
            match expr {
                Expr::Assign(a) if rooted(&a.left, self.name) => self.written = true,
                Expr::Binary(b)
                    if matches!(
                        b.op,
                        BinOp::AddAssign(_)
                            | BinOp::SubAssign(_)
                            | BinOp::MulAssign(_)
                            | BinOp::DivAssign(_)
                            | BinOp::RemAssign(_)
                            | BinOp::BitXorAssign(_)
                            | BinOp::BitAndAssign(_)
                            | BinOp::BitOrAssign(_)
                            | BinOp::ShlAssign(_)
                            | BinOp::ShrAssign(_)
                    ) && rooted(&b.left, self.name) =>
                {
                    self.written = true
                }
                Expr::Reference(r) if r.mutability.is_some() && rooted(&r.expr, self.name) => {
                    self.written = true
                }
                Expr::MethodCall(m) if m.method == "exit" && rooted(&m.receiver, self.name) => {
                    self.exits += 1
                }
                _ => {}
            }
            visit::visit_expr(self, expr);
        }
        fn visit_item(&mut self, _: &'ast Item) {}
    }
    let mut uses = Uses {
        name,
        written: false,
        exits: 0,
    };
    for stmt in stmts {
        uses.visit_stmt(stmt);
    }
    LocalUses {
        written: uses.written,
        exits: uses.exits,
        top_exits: stmts.iter().filter(|stmt| exit_of(stmt, name)).count(),
    }
}

/// `name.exit(..)?;` or `name.exit(..);` as a statement of its own.
fn exit_of(stmt: &Stmt, name: &str) -> bool {
    let Stmt::Expr(expr, Some(_)) = stmt else {
        return false;
    };
    let call = match expr {
        Expr::Try(t) => t.expr.as_ref(),
        other => other,
    };
    matches!(call, Expr::MethodCall(m) if m.method == "exit" && matches!(m.receiver.as_ref(), Expr::Path(p) if p.path.is_ident(name)))
}

/// Whether a place is `name` or a part of it.
fn rooted(expr: &Expr, name: &str) -> bool {
    match expr {
        Expr::Path(p) => p.path.is_ident(name),
        Expr::Paren(p) => rooted(&p.expr, name),
        Expr::Field(f) => rooted(&f.base, name),
        Expr::Index(i) => rooted(&i.expr, name),
        Expr::Unary(u) if matches!(u.op, UnOp::Deref(_)) => rooted(&u.expr, name),
        _ => false,
    }
}

impl Body<'_> {
    /// Runs `run` with `name` bound to the optional account `field`, which
    /// is there, and hiding anything else of that name.
    fn binding_optional(&mut self, name: Option<String>, field: &str, run: impl FnOnce(&mut Self)) {
        let Some(name) = name else {
            run(self);
            return;
        };
        let saved = self.save();
        self.hide(&name);
        // An optional account held in place is its layout where it is
        // there.
        let layout = self
            .holding(field)
            .filter(|held| {
                self.facts
                    .states
                    .get(&held.layout)
                    .is_some_and(|l| !l.dynamic())
            })
            .filter(|_| !self.context.is_some_and(|c| c.zero.contains(field)))
            .map(|held| held.layout.clone());
        if let Some(layout) = layout {
            self.layouts.insert(name.clone(), layout);
        }
        if self
            .context
            .is_some_and(|context| context.optional_infos.contains(field))
        {
            self.infos.insert(name.clone());
        }
        self.optionals.insert(name, field.to_owned());
        run(self);
        self.restore(saved);
    }

    /// `if let Some(x) = &ctx.accounts.x { .. }` and
    /// `match &ctx.accounts.x { Some(x) => .., None => .. }`: where the
    /// account is there, `x` is the account.
    fn optional_branches(&mut self, expr: &mut Expr) -> bool {
        match expr {
            Expr::If(branch) => {
                let Expr::Let(binding) = branch.cond.as_mut() else {
                    return false;
                };
                let (Some(name), Some(field)) = (
                    Self::some_binding(&binding.pat),
                    self.optional_field(&binding.expr),
                ) else {
                    return false;
                };
                // A branch that writes the account through a load takes
                // it mutably.
                if loads_mut(&branch.then_branch, &name) {
                    borrow_mut(&mut binding.expr);
                }
                self.visit_expr_mut(&mut branch.cond);
                let then = &mut branch.then_branch;
                self.binding_optional(Some(name), &field, |body| body.visit_block_mut(then));
                if let Some((_, other)) = &mut branch.else_branch {
                    self.visit_expr_mut(other);
                }
                true
            }
            Expr::Match(choice) => {
                let Some(field) = self.optional_field(&choice.expr) else {
                    return false;
                };
                let written = choice.arms.iter().any(|arm| {
                    Self::some_binding(&arm.pat).is_some_and(|name| loads_mut(&arm.body, &name))
                });
                if written {
                    borrow_mut(&mut choice.expr);
                }
                self.visit_expr_mut(&mut choice.expr);
                for arm in &mut choice.arms {
                    let name = Self::some_binding(&arm.pat);
                    self.binding_optional(name, &field, |body| {
                        if let Some((_, guard)) = &mut arm.guard {
                            body.visit_expr_mut(guard);
                        }
                        body.visit_expr_mut(&mut arm.body);
                    });
                }
                true
            }
            _ => false,
        }
    }
}

impl VisitMut for Body<'_> {
    fn visit_expr_mut(&mut self, expr: &mut Expr) {
        // A helper that writes through a load takes the context mutably.
        if let Expr::Call(call) = expr {
            let helper = matches!(call.func.as_ref(), Expr::Path(p)
                if p.path.segments.last().is_some_and(|s| self.facts.mut_helpers.contains(&s.ident.to_string())));
            if let (true, Some(Expr::Reference(r))) = (helper, call.args.first_mut()) {
                r.mutability.get_or_insert_with(Default::default);
            }
        }
        // A helper that writes the layout its `AccountLoader` loaded takes
        // the layout mutably.
        let loader_call = match expr {
            Expr::Call(call) => match call.func.as_ref() {
                Expr::Path(p) => p
                    .path
                    .segments
                    .last()
                    .map(|s| (s.ident.to_string(), false, &mut call.args)),
                _ => None,
            },
            Expr::MethodCall(call) => Some((call.method.to_string(), true, &mut call.args)),
            _ => None,
        };
        if let Some((name, method, args)) = loader_call {
            if let Some((is_method, params)) = self.facts.loader_helpers.get(&name) {
                if *is_method == method {
                    for (at, write) in params {
                        if let (true, Some(Expr::Reference(r))) = (*write, args.iter_mut().nth(*at))
                        {
                            r.mutability.get_or_insert_with(Default::default);
                        }
                    }
                }
            }
        }
        // A load of an account `AccountLoader::try_from` checked: the
        // layout's own `load` or `load_mut`.
        if let Expr::MethodCall(call) = expr {
            let view = match call.receiver.as_ref() {
                Expr::Path(p) => p
                    .path
                    .get_ident()
                    .and_then(|i| self.views.get(&i.to_string()))
                    .cloned(),
                _ => None,
            };
            let load = call.args.is_empty()
                && call.turbofish.is_none()
                && matches!(
                    call.method.to_string().as_str(),
                    "load" | "load_mut" | "load_init"
                );
            if let (Some(layout), true) = (view, load) {
                let receiver = &call.receiver;
                if call.method == "load_init" {
                    self.notes.require(&self.place, format!("The original `AccountLoader::try_from` required a discriminator and `{}.load_init()` refused it. Check initialization before writing.", show(receiver)));
                }
                *expr = if call.method == "load" {
                    parse_quote!(#layout::load(#receiver, &crate::ID))
                } else {
                    parse_quote!(#layout::load_mut(#receiver, &crate::ID))
                };
                return;
            }
        }
        if let Some(call) = self.bound_call(expr) {
            *expr = call;
        }
        if let Some(read) = self.accessor_call(expr) {
            *expr = read;
        }
        if self.balance_cell(expr) {
            return;
        }
        if self.optional_branches(expr) {
            return;
        }
        if let Some(read) = self.remaining_read(expr) {
            *expr = read;
            return;
        }
        if self.tail_expr(expr) {
            return;
        }
        self.through_fixed(expr);
        match expr {
            // A destructuring assignment that writes a wire field: the
            // values first, then each place in order, as Rust assigns them.
            Expr::Assign(assign) if matches!(assign.left.as_ref(), Expr::Tuple(t) if t.elems.iter().any(|e| self.wire(e))) =>
            {
                let Expr::Tuple(places) = assign.left.as_ref().clone() else {
                    return;
                };
                self.visit_expr_mut(&mut assign.right);
                let mut taken = words(&*assign);
                let mut names = Vec::new();
                let mut writes: Vec<Stmt> = Vec::new();
                for mut place in places.elems {
                    if matches!(place, Expr::Infer(_)) {
                        names.push(quote!(_));
                        continue;
                    }
                    let name = fresh("value", &taken);
                    taken.insert(name.to_string());
                    names.push(quote!(#name));
                    if self.wire(&place) {
                        self.visit_indices(&mut place);
                        self.through(&mut place, true);
                        writes.push(parse_quote!(#place.set(#name);));
                    } else {
                        self.visit_expr_mut(&mut place);
                        writes.push(parse_quote!(#place = #name;));
                    }
                }
                let right = &assign.right;
                let pattern = if names.len() == 1 {
                    quote!((#(#names),*,))
                } else {
                    quote!((#(#names),*))
                };
                *expr = parse_quote!({
                    let #pattern = #right;
                    #(#writes)*
                });
                return;
            }
            // An assignment writes the field. Its left side is not a read.
            Expr::Assign(assign) if self.wire(&assign.left) => {
                self.visit_indices(&mut assign.left);
                if let Some(update) = self.checked_update(&assign.left, &assign.right) {
                    *expr = update;
                    return;
                }
                self.visit_expr_mut(&mut assign.right);
                let (left, right) = (&assign.left, &assign.right);
                // The write borrows the account. A value that reads the
                // accounts, or the place's own local, a guard that derefs
                // mutably first, is worked out first.
                *expr = if self.reads_accounts(right) || reads_root(left, right) {
                    parse_quote!({
                        let value = #right;
                        #left.set(value)
                    })
                } else {
                    parse_quote!(#left.set(#right))
                };
                return;
            }
            Expr::Binary(binary) if self.wire(&binary.left) => {
                if let Some(op) = compound(&binary.op) {
                    self.visit_indices(&mut binary.left);
                    self.visit_expr_mut(&mut binary.right);
                    // The place is read and then written: an index worked
                    // out with a call is worked out once, after the value,
                    // as the original's compound write did.
                    let mut taken = words(&*binary);
                    taken.insert("value".to_owned());
                    let mut lets: Vec<Stmt> = Vec::new();
                    let mut left = (*binary.left).clone();
                    hoist_indices(&mut left, &mut lets, &mut taken);
                    let mut right = operand(&binary.right);
                    if !lets.is_empty() && !plain(&binary.right) {
                        let change = fresh("change", &taken);
                        lets.insert(0, parse_quote!(let #change = #right;));
                        right = parse_quote!(#change);
                    }
                    // A dynamic account reads through `get()?` and writes
                    // through `get_mut()?`, one borrow at a time.
                    let (mut read, mut write) = (left.clone(), left);
                    self.through(&mut read, false);
                    self.through(&mut write, true);
                    *expr = parse_quote!({
                        #(#lets)*
                        let value = #read.get() #op #right;
                        #write.set(value)
                    });
                    return;
                }
            }
            Expr::Reference(reference)
                if reference.mutability.is_some() && self.wire(&reference.expr) =>
            {
                let shown = show(&reference.expr);
                self.note(format!("`&mut {shown}` is left as written. A wire field reads with `.get()` and writes with `.set(..)`"));
                return;
            }
            // An array that became wire values takes wire values, unless
            // the value is such an array already.
            Expr::Assign(assign) if !self.wire_array(&assign.right) => {
                let given = self
                    .place_type(&assign.left)
                    .filter(|ty| matches!(ty, Type::Array(_)))
                    .and_then(|ty| into_wire(&assign.right, &ty, false));
                if let Some(given) = given {
                    *assign.right = given;
                }
            }
            _ => {}
        }
        if self.wire(expr) {
            self.visit_indices(expr);
            let field = expr.clone();
            *expr = parse_quote!(#field.get());
            return;
        }
        // `*vault.authority()` is the field itself.
        if let Expr::Unary(unary) = expr {
            if let (UnOp::Deref(_), Some((field, Kind::Borrowed))) =
                (&unary.op, self.accessor(&unary.expr))
            {
                *expr = field;
                return;
            }
        }
        if let Some((field, kind)) = self.accessor(expr) {
            *expr = match kind {
                Kind::Wire => parse_quote!(#field.get()),
                Kind::Byte => field,
                Kind::Borrowed | Kind::Pod | Kind::Other => parse_quote!(&#field),
            };
            return;
        }
        // A token account's or a mint's field, read in place, and a
        // sysvar account's, read from the sysvar.
        if let Expr::Unary(unary) = expr {
            if matches!(unary.op, UnOp::Deref(_)) {
                if let Some(read) = self.token_member(&unary.expr, true) {
                    *expr = read;
                    return;
                }
            }
        }
        if let Some(read) = self.token_member(expr, false) {
            *expr = read;
            return;
        }
        if let Some(read) = self.sysvar_member(expr) {
            *expr = read;
            return;
        }
        if let Expr::Macro(mac) = expr {
            if let Some(replacement) = self.macro_call(mac) {
                *expr = replacement;
            }
            return;
        }
        if let Some(member) = self.context_member(expr) {
            *expr = member;
            return;
        }
        // A name a loop, a closure, an `if let`, a `while let` or a match
        // arm binds hides what the body knew by that name. One that binds
        // an element of an array of pod structs is that struct, whose wire
        // fields read with `.get()`.
        match expr {
            Expr::ForLoop(looped) => {
                let element = self.iterated(&looped.expr).and_then(|(elem, enumerated)| {
                    Some((
                        element_binding(&looped.pat, enumerated)?,
                        pod_name(&elem, &self.facts.pods)?,
                    ))
                });
                // A loop over the accounts after the context binds each as
                // Anchor's `AccountInfo`, Hopper's `AccountView`, or a run
                // of them.
                let mut accounts = Bound::default();
                if let Some(reach) = self.remaining_iter(&looped.expr) {
                    reach.bind(&looped.pat, &mut accounts);
                }
                self.visit_expr_mut(&mut looped.expr);
                // Quasar's, each in the `Result` of its check until `?`
                // takes it out.
                if let Some(reach) = self.quasar_items(&looped.expr) {
                    reach.bind(&looped.pat, &mut accounts);
                }
                let names = bindings(&looped.pat, element);
                self.scoped_infos(names, accounts, |body| {
                    body.visit_block_mut(&mut looped.body)
                });
                return;
            }
            Expr::Closure(closure) => {
                let given = self.closure_elements.take().unwrap_or_default();
                let info = self.closure_info.take().unwrap_or_default();
                let mut names = Vec::new();
                let mut accounts = Bound::default();
                for (at, input) in closure.inputs.iter().enumerate() {
                    let (pat, ty) = match input {
                        Pat::Type(typed) => (typed.pat.as_ref(), Some(typed.ty.as_ref())),
                        other => (other, None),
                    };
                    // One of the accounts after the context, or a
                    // parameter typed as Anchor's `AccountInfo`.
                    let typed_info = !self.facts.quasar
                        && ty.is_some_and(|ty| match ty {
                            Type::Reference(r) => info_type(&r.elem),
                            other => info_type(other),
                        });
                    match info.get(at).cloned().flatten() {
                        Some(reach) => reach.bind(pat, &mut accounts),
                        None if typed_info => accounts.infos.extend(element_binding(pat, false)),
                        None => {}
                    }
                    // A parameter typed as a layout or a pod struct.
                    let typed = ty.and_then(|ty| {
                        let ty = match ty {
                            Type::Reference(r) => r.elem.as_ref(),
                            other => other,
                        };
                        pod_name(ty, &self.facts.pods)
                            .or_else(|| last_ident(ty).filter(|_| held_path(ty, self.facts)))
                    });
                    let element = match (typed, given.get(at).cloned().flatten()) {
                        (Some(owner), _) => match pat {
                            Pat::Ident(ident) => Some((ident.ident.to_string(), owner)),
                            _ => None,
                        },
                        (None, Some((pod, enumerated))) => {
                            element_binding(pat, enumerated).map(|name| (name, pod))
                        }
                        (None, None) => None,
                    };
                    names.extend(bindings(pat, element));
                }
                self.scoped_infos(names, accounts, |body| {
                    body.visit_expr_mut(&mut closure.body)
                });
                return;
            }
            Expr::If(branch) if matches!(branch.cond.as_ref(), Expr::Let(_)) => {
                let Expr::Let(binding) = branch.cond.as_mut() else {
                    return;
                };
                let element =
                    Self::some_binding(&binding.pat).zip(self.element_option(&binding.expr));
                let accounts = self.bound_accounts(&binding.pat, &binding.expr);
                self.visit_expr_mut(&mut binding.expr);
                let names = bindings(&binding.pat, element);
                let then = &mut branch.then_branch;
                self.scoped_infos(names, accounts, |body| body.visit_block_mut(then));
                if let Some((_, other)) = &mut branch.else_branch {
                    self.visit_expr_mut(other);
                }
                return;
            }
            Expr::While(looped) if matches!(looped.cond.as_ref(), Expr::Let(_)) => {
                let Expr::Let(binding) = looped.cond.as_mut() else {
                    return;
                };
                let element =
                    Self::some_binding(&binding.pat).zip(self.element_option(&binding.expr));
                let accounts = self.bound_accounts(&binding.pat, &binding.expr);
                self.visit_expr_mut(&mut binding.expr);
                let names = bindings(&binding.pat, element);
                let body = &mut looped.body;
                self.scoped_infos(names, accounts, |this| this.visit_block_mut(body));
                return;
            }
            Expr::Match(choice) => {
                self.visit_expr_mut(&mut choice.expr);
                for arm in &mut choice.arms {
                    let names = bindings(&arm.pat, None);
                    // An arm over one of the accounts after the context, or
                    // over a run of them, binds it as the `if let` does.
                    let accounts = self.bound_accounts(&arm.pat, &choice.expr);
                    self.scoped_infos(names, accounts, |body| {
                        if let Some((_, guard)) = &mut arm.guard {
                            body.visit_expr_mut(guard);
                        }
                        body.visit_expr_mut(&mut arm.body);
                    });
                }
                return;
            }
            // A closure given to an iterator over an array of pod structs
            // binds its elements.
            Expr::MethodCall(call) => {
                if let Some(params) = self.element_params(call) {
                    self.visit_expr_mut(&mut call.receiver);
                    for (at, arg) in call.args.iter_mut().enumerate() {
                        self.closure_elements = params.get(&at).cloned();
                        self.visit_expr_mut(arg);
                        self.closure_elements = None;
                    }
                    self.after(expr);
                    return;
                }
                // A closure given to an iterator over the accounts after
                // the context binds them.
                if let Some((at, params)) = self.remaining_params(call) {
                    self.visit_expr_mut(&mut call.receiver);
                    for (place, arg) in call.args.iter_mut().enumerate() {
                        if place == at && matches!(arg, Expr::Closure(_)) {
                            self.closure_info = Some(params.clone());
                        }
                        self.visit_expr_mut(arg);
                        self.closure_info = None;
                    }
                    self.after(expr);
                    return;
                }
            }
            _ => {}
        }
        visit_mut::visit_expr_mut(self, expr);
        self.after(expr);
    }

    fn visit_block_mut(&mut self, block: &mut syn::Block) {
        let saved = self.save();
        let mut out = Vec::with_capacity(block.stmts.len());
        let mut stmts: Vec<Stmt> = block.stmts.drain(..).map(statement_macro).collect();
        let mut at = 0;
        while at < stmts.len() {
            let (head, rest) = stmts.split_at_mut(at + 1);
            at += 1;
            let stmt = &mut head[head.len() - 1];
            self.fresh_guard = None;
            if let Some((guard, place)) = self.unload(stmt, rest) {
                // The guard is gone: the statements after it name the
                // account where they named the guard.
                let shadowed = self
                    .layout_of(&place)
                    .map(|layout| self.shadowed(&layout))
                    .unwrap_or_default();
                let mut inline = Unguard {
                    name: &guard,
                    place,
                    dropped: false,
                    shadowed,
                    called: BTreeSet::new(),
                };
                inline.stmts(rest);
                let shown = show(&inline.place);
                self.note(format!("the guard `{guard}` is gone: the statements after it read and write `{shown}` itself, as they also read the context around it, which a borrow held across them would not allow"));
                if inline.dropped {
                    self.note(format!("`drop({guard})` is dropped: `{shown}` holds its data from the bind to the end of the handler"));
                }
                for method in &inline.called {
                    self.note(shadowed_note(method));
                }
                continue;
            }
            let fresh = self.fresh_guard.take();
            let mut stmt = std::mem::replace(stmt, Stmt::Expr(parse_quote!(()), None));
            if emptied(&stmt) {
                continue;
            }
            let view = self.view_let(&mut stmt);
            let held = self.account_let(&mut stmt, rest);
            if let Some(guard) = self.dropped_guard(&stmt) {
                self.note(format!("`drop({guard})` is dropped: `{guard}` names the account, which holds its data from the bind to the end of the handler"));
                continue;
            }
            if self.reloads(&stmt) {
                self.note("`reload()` is dropped: a held account reads its data in place, so a read after a call sees what the call wrote");
                continue;
            }
            let aliased = match &stmt {
                Stmt::Local(local) => self.alias(local),
                _ => None,
            };
            // A local that names an account again hides what its name stood
            // for before, but a guard the statement itself bound.
            if let Some((name, account)) = &aliased {
                let guard = fresh.as_ref() == Some(name) && self.guards.contains(name);
                self.hide(name);
                self.aliases.insert(name.clone(), account.clone());
                if guard {
                    self.guards.insert(name.clone());
                }
            }
            let aliased = aliased.is_some();
            // A tail field bound to a name is rewritten whole here, and
            // its statements are not visited again: Quasar's accessor and
            // Hopper's getter share a name.
            let (mut produced, rewritten) = match self.tail_let(&stmt) {
                Some(lets) => (lets, true),
                None => match self.writes(&stmt) {
                    Some(writes) => (writes, false),
                    None => (vec![stmt], false),
                },
            };
            if !aliased {
                if !rewritten {
                    for stmt in &mut produced {
                        self.visit_stmt_mut(stmt);
                        if self.facts.quasar {
                            lend_mut(stmt);
                        }
                    }
                }
                // A local hides an alias, a value and a token local of its
                // name. What it binds of an account Anchor read as its
                // `AccountInfo` is read in the scope its value was written
                // in, before the names hide, as `let info = info.clone();`
                // reads the `info` before it.
                for stmt in &produced {
                    if let Stmt::Local(local) = stmt {
                        let accounts = match &local.init {
                            Some(init) => self.bound_accounts(&local.pat, &init.expr),
                            None => Bound::default(),
                        };
                        let renamed = self.typed_local(local);
                        for name in bound(&local.pat) {
                            // A tail local the rewrite bound, and a guard
                            // the statement bound, stay.
                            let tail = self.tail_locals.get(&name).copied().filter(|_| rewritten);
                            let guard =
                                fresh.as_ref() == Some(&name) && self.guards.contains(&name);
                            self.hide(&name);
                            if let Some(tail) = tail {
                                self.tail_locals.insert(name.clone(), tail);
                            }
                            if guard {
                                self.guards.insert(name.clone());
                            }
                            if let Some(layout) = view
                                .as_ref()
                                .filter(|(view, _)| *view == name)
                                .map(|(_, layout)| layout.clone())
                            {
                                self.views.insert(name.clone(), layout);
                            }
                        }
                        self.remember(local);
                        if let Some((name, field)) = self.optional_local(local) {
                            if self
                                .context
                                .is_some_and(|context| context.optional_infos.contains(&field))
                            {
                                self.infos.insert(name.clone());
                            }
                            self.optionals.insert(name, field);
                        }
                        if let Some((name, owner)) = renamed {
                            self.layouts.insert(name, owner);
                        }
                        if let Some((name, layout)) = held
                            .as_ref()
                            .filter(|(name, _)| bound(&local.pat).contains(name))
                        {
                            self.layouts.insert(name.clone(), layout.clone());
                        }
                        if let Some((name, ty)) = self.typed_array(local) {
                            self.arrays.insert(name, ty);
                        }
                        self.bind(accounts);
                    }
                }
            }
            out.extend(produced);
        }
        block.stmts = out;
        block.stmts.retain(|stmt| !names_itself(stmt));
        self.lamport_moves(block);
        self.prune(block);
        self.restore(saved);
    }
}

/// `let data = x.try_borrow_mut()?;` where Quasar's `data_mut()` lent a
/// slice to write through: Hopper's borrow is a guard, which the binding
/// holds `mut` to write through.
fn lend_mut(stmt: &mut Stmt) {
    let Stmt::Local(local) = stmt else { return };
    let Some(init) = &local.init else { return };
    let Expr::Try(tried) = init.expr.as_ref() else {
        return;
    };
    if !matches!(tried.expr.as_ref(), Expr::MethodCall(m) if m.method == "try_borrow_mut" && m.args.is_empty())
    {
        return;
    }
    if let Pat::Ident(ident) = &mut local.pat {
        if ident.by_ref.is_none() && ident.mutability.is_none() {
            ident.mutability = Some(Default::default());
        }
    }
}

/// The check `remaining_read` adds to each of Quasar's accounts after the
/// context, `.map(|account| account.and_then(..))`, which keeps one
/// account's `Result` each.
fn checks_each(arg: &Expr) -> bool {
    let Expr::Closure(closure) = arg else {
        return false;
    };
    if closure.inputs.len() != 1 {
        return false;
    }
    let body = match closure.body.as_ref() {
        Expr::Block(block) if block.block.stmts.len() == 1 => match &block.block.stmts[0] {
            Stmt::Expr(expr, None) => expr,
            _ => return false,
        },
        other => other,
    };
    matches!(body, Expr::MethodCall(m) if m.method == "and_then" && m.args.len() == 1)
}

/// Anchor's zero-copy loads, on the accounts of a context. On one the port
/// holds as `State` or `StateMut`, which deref to the layout, a load names
/// the account: `x` under a field, a method or `*`, and `&x` or `&mut x`
/// where the original kept the guard as a value. `x.load()?.clone()` is a
/// copy of the layout, `*x`. On one that arrived zeroed, held as
/// `Account`, `x.load_init()?` is `x.load_mut()?`: the handler wrote the
/// header first. A guard bound by value names the account now, so `*guard`
/// reads `**guard`. A block inside the statement is left to the rewrite of
/// its own statements, which sees the guards it binds.
struct Unloader<'b, 'a> {
    body: &'b Body<'a>,
    /// Guards a `drop(..)` inside an expression dropped.
    dropped: Vec<String>,
    /// A load mapped its error, which a load in place no longer has.
    mapped: bool,
    /// A load wrote an account the context holds for writing.
    writes: bool,
    /// Methods of a layout called through the layout, as the account has
    /// methods of those names too.
    called: BTreeSet<String>,
}

impl Unloader<'_, '_> {
    fn guard(&self, expr: &Expr) -> bool {
        matches!(expr, Expr::Path(p) if p.path.get_ident().is_some_and(|i| self.body.guards.contains(&i.to_string())))
    }

    /// Whether `receiver.method(..)` called the layout's own method of a
    /// name the account has a method of too: on a load of an account held
    /// in place, or on a guard.
    fn shadows(&self, receiver: &Expr, method: &syn::Ident) -> bool {
        let method = method.to_string();
        if !WRAPPER_METHODS.contains(&method.as_str()) {
            return false;
        }
        let layout = if self.guard(receiver) {
            self.body.layout_of(receiver).or_else(|| {
                let Expr::Path(p) = receiver else { return None };
                self.body
                    .layouts
                    .get(&p.path.get_ident()?.to_string())
                    .cloned()
            })
        } else {
            load_of(receiver)
                .filter(|call| self.body.in_place(&call.receiver) == Some(true))
                .and_then(|call| self.body.layout_of(&call.receiver))
        };
        layout.is_some_and(|layout| self.body.facts.methods.contains(&(layout, method)))
    }

    /// The place a load of an account held in place names, and whether
    /// the load wrote it.
    fn held_load(&mut self, expr: &Expr) -> Option<(Expr, bool)> {
        let call = load_of(expr)?;
        if self.body.in_place(&call.receiver) != Some(true) {
            return None;
        }
        let write = call.method != "load" && self.body.exclusive(&call.receiver);
        self.mapped |= maps_error(expr);
        self.writes |= write && self.body.loader(&call.receiver).is_none();
        Some((self.body.place_of(&call.receiver, write), write))
    }

    /// A load under a field, a method or `*`: the account itself.
    fn bare(&mut self, expr: &mut Expr) -> bool {
        match self.held_load(expr) {
            Some((place, _)) => {
                *expr = place;
                true
            }
            None => false,
        }
    }
}

impl VisitMut for Unloader<'_, '_> {
    fn visit_block_mut(&mut self, _: &mut syn::Block) {}

    fn visit_item_mut(&mut self, _: &mut Item) {}

    fn visit_macro_mut(&mut self, mac: &mut syn::Macro) {
        each_argument(mac, |expr| self.visit_expr_mut(expr));
    }

    fn visit_expr_mut(&mut self, expr: &mut Expr) {
        match expr {
            // A guard taken again names the other account.
            Expr::Assign(assign) if self.guard(&assign.left) => {
                if let Some((place, write)) = self.held_load(&assign.right) {
                    *assign.right = self.body.reference(&place, write);
                    return;
                }
            }
            Expr::Field(field) => {
                if !self.bare(&mut field.base) {
                    self.visit_expr_mut(&mut field.base);
                }
                return;
            }
            Expr::MethodCall(call) => {
                // A copy of the layout.
                if call.method == "clone" && call.args.is_empty() {
                    if let Some((place, _)) = self.held_load(&call.receiver) {
                        *expr = parse_quote!(*#place);
                        return;
                    }
                    if self.guard(&call.receiver) {
                        let guard = &call.receiver;
                        *expr = parse_quote!(**#guard);
                        return;
                    }
                }
                let shadowed = self.shadows(&call.receiver, &call.method);
                if !self.bare(&mut call.receiver) {
                    self.visit_expr_mut(&mut call.receiver);
                }
                // The layout's method, which the account's of the same
                // name would hide: a local names the account by reference.
                if shadowed {
                    let receiver = &call.receiver;
                    *call.receiver = if matches!(receiver.as_ref(), Expr::Path(_)) {
                        parse_quote!((**#receiver))
                    } else {
                        parse_quote!((*#receiver))
                    };
                    self.called.insert(call.method.to_string());
                }
                for arg in call.args.iter_mut() {
                    self.visit_expr_mut(arg);
                }
                return;
            }
            Expr::Unary(unary) if matches!(unary.op, UnOp::Deref(_)) => {
                if self.guard(&unary.expr) {
                    let guard = &unary.expr;
                    *expr = parse_quote!(**#guard);
                    return;
                }
                if !self.bare(&mut unary.expr) {
                    self.visit_expr_mut(&mut unary.expr);
                }
                return;
            }
            Expr::Reference(reference) => {
                if reference.mutability.is_some() && self.guard(&reference.expr) {
                    let guard = &reference.expr;
                    *expr = parse_quote!(&mut **#guard);
                    return;
                }
                if !self.bare(&mut reference.expr) {
                    self.visit_expr_mut(&mut reference.expr);
                }
                return;
            }
            // A guard dropped inside an expression: the account holds its
            // data to the end of the handler.
            Expr::Call(call)
                if dropper(&call.func) && call.args.len() == 1 && self.guard(&call.args[0]) =>
            {
                self.dropped.push(text(&call.args[0]));
                *expr = parse_quote!(());
                return;
            }
            _ => {}
        }
        // A load anywhere else stood for the guard as a value: a reference
        // to the account.
        if let Some((place, write)) = self.held_load(expr) {
            *expr = self.body.reference(&place, write);
            return;
        }
        visit_mut::visit_expr_mut(self, expr);
        if let Some(call) = load_of_mut(expr) {
            if call.method == "load_init" && self.body.in_place(&call.receiver) == Some(false) {
                call.method = format_ident!("load_mut");
            }
        }
    }
}

/// Runs `visit` over each argument of a macro whose arguments are
/// expressions, and writes the arguments back when one changed.
fn each_argument(mac: &mut syn::Macro, mut visit: impl FnMut(&mut Expr)) {
    let Ok(mut args) = mac.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated) else {
        return;
    };
    let before = args.to_token_stream().to_string();
    for arg in args.iter_mut() {
        visit(arg);
    }
    let after = args.to_token_stream();
    if after.to_string() != before {
        mac.tokens = after;
    }
}

/// The uses of a guard the port took out, `x` after
/// `let mut x = ctx.accounts.x.load_mut()?;`: each names the account, up
/// to where a binding of the same name hides the guard. A `drop(x)` goes.
struct Unguard<'n> {
    name: &'n str,
    place: Expr,
    dropped: bool,
    /// Methods of the layout named as one of the account's.
    shadowed: BTreeSet<String>,
    /// Those the statements call, through the layout.
    called: BTreeSet<String>,
}

impl Unguard<'_> {
    fn binds(&self, pat: &Pat) -> bool {
        bound(pat).iter().any(|name| name == self.name)
    }

    /// Whether an `if` or `while` condition binds the name for the block
    /// it guards.
    fn cond_binds(&self, cond: &Expr) -> bool {
        match cond {
            Expr::Let(l) => self.binds(&l.pat),
            Expr::Binary(b) if matches!(b.op, BinOp::And(_)) => {
                self.cond_binds(&b.left) || self.cond_binds(&b.right)
            }
            Expr::Paren(p) => self.cond_binds(&p.expr),
            _ => false,
        }
    }

    fn drops(&self, expr: &Expr) -> bool {
        matches!(expr, Expr::Call(call)
            if dropper(&call.func)
                && call.args.len() == 1
                && matches!(&call.args[0], Expr::Path(p) if p.path.is_ident(self.name)))
    }

    /// The statements in order, up to one that binds the name again. A
    /// `drop(x);` becomes `();`, which the block leaves out.
    fn stmts(&mut self, stmts: &mut [Stmt]) {
        for stmt in stmts {
            if let Stmt::Expr(expr, Some(_)) = stmt {
                if self.drops(expr) {
                    self.dropped = true;
                    *stmt = Stmt::Expr(parse_quote!(()), Some(Default::default()));
                    continue;
                }
            }
            self.visit_stmt_mut(stmt);
            if let Stmt::Local(local) = stmt {
                if self.binds(&local.pat) {
                    return;
                }
            }
        }
    }
}

/// `();`, which stands for a statement the port took out.
fn emptied(stmt: &Stmt) -> bool {
    matches!(stmt, Stmt::Expr(Expr::Tuple(t), Some(_)) if t.elems.is_empty())
}

impl VisitMut for Unguard<'_> {
    fn visit_block_mut(&mut self, block: &mut syn::Block) {
        self.stmts(&mut block.stmts);
        block.stmts.retain(|stmt| !emptied(stmt));
    }

    fn visit_item_mut(&mut self, _: &mut Item) {}

    fn visit_macro_mut(&mut self, mac: &mut syn::Macro) {
        each_argument(mac, |expr| self.visit_expr_mut(expr));
    }

    fn visit_expr_mut(&mut self, expr: &mut Expr) {
        if self.drops(expr) {
            self.dropped = true;
            *expr = parse_quote!(());
            return;
        }
        match expr {
            Expr::Path(p) if p.qself.is_none() && p.path.is_ident(self.name) => {
                *expr = self.place.clone();
                return;
            }
            Expr::MethodCall(call)
                if matches!(call.receiver.as_ref(), Expr::Path(p) if p.qself.is_none() && p.path.is_ident(self.name))
                    && self.shadowed.contains(&call.method.to_string()) =>
            {
                let place = &self.place;
                *call.receiver = parse_quote!((*#place));
                self.called.insert(call.method.to_string());
                for arg in call.args.iter_mut() {
                    self.visit_expr_mut(arg);
                }
                return;
            }
            Expr::Closure(c) if c.inputs.iter().any(|p| self.binds(p)) => return,
            Expr::ForLoop(f) if self.binds(&f.pat) => {
                self.visit_expr_mut(&mut f.expr);
                return;
            }
            Expr::If(i) if self.cond_binds(&i.cond) => {
                self.visit_expr_mut(&mut i.cond);
                if let Some((_, other)) = &mut i.else_branch {
                    self.visit_expr_mut(other);
                }
                return;
            }
            Expr::While(w) if self.cond_binds(&w.cond) => {
                self.visit_expr_mut(&mut w.cond);
                return;
            }
            Expr::Match(m) => {
                self.visit_expr_mut(&mut m.expr);
                for arm in &mut m.arms {
                    if self.binds(&arm.pat) {
                        continue;
                    }
                    if let Some((_, guard)) = &mut arm.guard {
                        self.visit_expr_mut(guard);
                    }
                    self.visit_expr_mut(&mut arm.body);
                }
                return;
            }
            _ => {}
        }
        visit_mut::visit_expr_mut(self, expr);
    }
}

/// Whether a statement assigns the name again, `x = ..`.
fn reassigned(stmts: &[Stmt], name: &str) -> bool {
    struct Finds<'n> {
        name: &'n str,
        found: bool,
    }
    impl<'ast> Visit<'ast> for Finds<'_> {
        fn visit_expr_assign(&mut self, assign: &'ast syn::ExprAssign) {
            if matches!(assign.left.as_ref(), Expr::Path(p) if p.path.is_ident(self.name)) {
                self.found = true;
            }
            visit::visit_expr_assign(self, assign);
        }
    }
    let mut finds = Finds { name, found: false };
    for stmt in stmts {
        finds.visit_stmt(stmt);
    }
    finds.found
}

impl Body<'_> {
    /// How Anchor's `x.load()?` ports, for an account `x` the context
    /// holds: `Some(true)` when it is held as `State` or `StateMut`, which
    /// deref to the layout; `Some(false)` when it is held as `Account`,
    /// which keeps `load()?` and `load_mut()?`.
    fn in_place(&self, account: &Expr) -> Option<bool> {
        if self.loader(account).is_some() {
            return Some(true);
        }
        let name = self
            .account(account)
            .or_else(|| self.optional_binding(account))?;
        let held = self.holding(&name)?;
        let layout = self.facts.states.get(&held.layout)?;
        let zero = self
            .context
            .is_some_and(|context| context.zero.contains(&name));
        Some(!layout.dynamic() && !zero)
    }

    /// The optional field a local binds where the account is there.
    fn optional_binding(&self, expr: &Expr) -> Option<String> {
        let Expr::Path(p) = expr else { return None };
        self.optionals
            .get(&p.path.get_ident()?.to_string())
            .cloned()
    }

    /// A parameter that held an `AccountLoader`, and whether the function
    /// writes the layout it takes now.
    fn loader(&self, expr: &Expr) -> Option<bool> {
        let Expr::Path(p) = expr else { return None };
        self.loaders.get(&p.path.get_ident()?.to_string()).copied()
    }

    /// Whether the context holds the account `expr` names for writing.
    fn exclusive(&self, account: &Expr) -> bool {
        if let Some(write) = self.loader(account) {
            return write;
        }
        self.account(account)
            .or_else(|| self.optional_binding(account))
            .zip(self.context)
            .is_some_and(|(field, context)| context.exclusive.contains(&field))
    }

    /// `&x` or `&mut x`, where a load's guard was: `&*x` or `&mut *x` when
    /// `x` is a reference already, an optional account bound where it is
    /// there or a layout a parameter takes.
    fn reference(&self, place: &Expr, write: bool) -> Expr {
        let reborrow = self.optional_binding(place).is_some() || self.loader(place).is_some();
        match (reborrow, write) {
            (true, true) => parse_quote!(&mut *#place),
            (true, false) => parse_quote!(&*#place),
            (false, true) => parse_quote!(&mut #place),
            (false, false) => parse_quote!(&#place),
        }
    }

    /// `ctx.accounts.field`, or `self.field` in a method of the context.
    fn field_place(&self, field: &str) -> Option<Expr> {
        let field = format_ident!("{field}");
        match &self.root {
            Root::Ctx(ctx) => {
                let ctx = format_ident!("{ctx}");
                Some(parse_quote!(#ctx.accounts.#field))
            }
            Root::Accounts => Some(parse_quote!(self.#field)),
            _ => None,
        }
    }

    /// The place a load's account is named by: as the original wrote it,
    /// or, for a write through a local that names the account, the
    /// account itself, which the local may hold only for reading.
    fn place_of(&self, receiver: &Expr, write: bool) -> Expr {
        if write && matches!(receiver, Expr::Path(_)) {
            if let Some(place) = self
                .account(receiver)
                .and_then(|field| self.field_place(&field))
            {
                return place;
            }
        }
        receiver.clone()
    }

    /// Whether the statements after a guard of `field` read the context
    /// around the account: anything of the context but another of its
    /// accounts or its bumps, such as `ctx.program_id`,
    /// `ctx.remaining_accounts`, a method of the context, or the account
    /// itself.
    fn reads_around(&self, rest: &[Stmt], field: &str) -> bool {
        let root = match &self.root {
            Root::Ctx(ctx) => ctx.as_str(),
            Root::Accounts => "self",
            _ => return false,
        };
        let tokens = flat_tokens(quote!(#(#rest)*));
        let ident = |at: usize| match tokens.get(at) {
            Some(Flat::Ident(name)) => Some(name.as_str()),
            _ => None,
        };
        let punct = |at: usize, c: char| matches!(tokens.get(at), Some(Flat::Punct(p)) if *p == c);
        for at in 0..tokens.len() {
            if ident(at) != Some(root) || (at > 0 && punct(at - 1, '.')) {
                continue;
            }
            let mut next = at + 1;
            if matches!(self.root, Root::Ctx(_)) {
                if !punct(next, '.') {
                    return true;
                }
                match ident(next + 1) {
                    Some("bumps") => continue,
                    Some("accounts") => next += 2,
                    _ => return true,
                }
            }
            if !punct(next, '.') {
                return true;
            }
            let called = matches!(
                tokens.get(next + 2),
                Some(Flat::Group(Delimiter::Parenthesis, _))
            );
            match ident(next + 1) {
                Some(other) if other != field && !called => {}
                _ => return true,
            }
        }
        false
    }

    /// Anchor's zero-copy loads in a statement, before the rest of the
    /// rewrite sees it. A guard of an account held in place, `let mut x =
    /// ctx.accounts.x.load_mut()?;`, names the account: `let x = &mut
    /// ctx.accounts.x;`, which reads and writes the fields as any other.
    /// When the statements after a guard that writes read the context
    /// around the account, which a borrow held across them would not
    /// allow, the guard goes: its name and the account are given back for
    /// the caller to put in its place, and the statement is dropped.
    fn unload(&mut self, stmt: &mut Stmt, rest: &[Stmt]) -> Option<(String, Expr)> {
        if self.dropped_guard(stmt).is_some() {
            return None;
        }
        if let Stmt::Local(local) = stmt {
            if let Some(inlined) = self.guard_let(local, rest) {
                return Some(inlined);
            }
        }
        let mut unloader = Unloader {
            body: &*self,
            dropped: Vec::new(),
            mapped: false,
            writes: false,
            called: BTreeSet::new(),
        };
        unloader.visit_stmt_mut(stmt);
        let Unloader {
            dropped,
            mapped,
            writes,
            called,
            ..
        } = unloader;
        self.writes |= writes;
        if mapped {
            self.note(MAPPED_LOAD);
        }
        for method in &called {
            self.note(shadowed_note(method));
        }
        for guard in dropped {
            self.note(format!("`drop({guard})` is dropped: `{guard}` names the account, which holds its data from the bind to the end of the handler"));
        }
        None
    }

    /// A `let` of a guard: `let mut x = ctx.accounts.x.load_mut()?;`, with
    /// or without a `RefMut<T>` annotation, which goes with the guard.
    fn guard_let(&mut self, local: &mut syn::Local, rest: &[Stmt]) -> Option<(String, Expr)> {
        let (pat, annotated) = match &local.pat {
            Pat::Type(typed) => (typed.pat.as_ref(), Some(typed.ty.as_ref())),
            other => (other, None),
        };
        let Pat::Ident(name) = pat else { return None };
        let init = local.init.as_ref()?;
        if init.diverge.is_some() || name.subpat.is_some() || name.by_ref.is_some() {
            return None;
        }
        let (value, by_value) = match init.expr.as_ref() {
            Expr::Reference(r) => (r.expr.as_ref(), false),
            other => (other, true),
        };
        let call = load_of(value)?;
        if self.in_place(&call.receiver) != Some(true) {
            return None;
        }
        let guard_type =
            annotated.is_some_and(|ty| matches!(last_ident(ty).as_deref(), Some("Ref" | "RefMut")));
        if annotated.is_some() && !guard_type && by_value {
            return None;
        }
        let write = call.method != "load" && self.exclusive(&call.receiver);
        let place = self.place_of(&call.receiver, write);
        // An optional account bound where it is there borrows the field
        // already: its guard is a reborrow, never in the way.
        let field = self.account(&call.receiver);
        let loader = self.loader(&call.receiver).is_some();
        if field.is_none() && self.optional_binding(&call.receiver).is_none() && !loader {
            return None;
        }
        let ident = name.ident.to_string();
        let mut name = name.clone();
        let mapped = maps_error(value);
        self.writes |= write && !loader;
        if mapped {
            self.note(MAPPED_LOAD);
        }
        if write && by_value && field.is_some_and(|field| self.reads_around(rest, &field)) {
            return Some((ident, place));
        }
        if name.mutability.is_some() && !reassigned(rest, &ident) {
            name.mutability = None;
        }
        local.pat = match (&local.pat, guard_type) {
            (Pat::Type(typed), false) => {
                let mut typed = typed.clone();
                *typed.pat = Pat::Ident(name);
                Pat::Type(typed)
            }
            _ => Pat::Ident(name),
        };
        let reference = self.reference(&place, write);
        if let Some(init) = &mut local.init {
            *init.expr = reference;
        }
        // A layout a parameter takes is no account: `*x` reads it.
        if by_value && !loader {
            self.guards.insert(ident.clone());
            self.fresh_guard = Some(ident);
        } else {
            self.guards.remove(&ident);
        }
        None
    }

    /// The layout the account `expr` names holds, directly, through a
    /// local or as an optional account that is there.
    fn layout_of(&self, expr: &Expr) -> Option<String> {
        let name = self.account(expr).or_else(|| self.optional_binding(expr))?;
        Some(self.holding(&name)?.layout.clone())
    }

    /// The methods of `layout` named as one of `State`'s or `StateMut`'s,
    /// which a call through the account would not reach.
    fn shadowed(&self, layout: &str) -> BTreeSet<String> {
        WRAPPER_METHODS
            .iter()
            .filter(|m| {
                self.facts
                    .methods
                    .contains(&(layout.to_owned(), (**m).to_owned()))
            })
            .map(|m| (*m).to_owned())
            .collect()
    }

    /// `drop(x);` of a guard that names the account now.
    fn dropped_guard(&self, stmt: &Stmt) -> Option<String> {
        let Stmt::Expr(Expr::Call(call), Some(_)) = stmt else {
            return None;
        };
        let [Expr::Path(guard)] = call.args.iter().collect::<Vec<_>>()[..] else {
            return None;
        };
        let guard = guard.path.get_ident()?.to_string();
        (dropper(&call.func) && self.guards.contains(&guard)).then_some(guard)
    }

    /// The layout or pod struct a `let` binds one name to: a declared
    /// type, a struct literal, a copy of a place that holds one, or a guard
    /// of Anchor's `load()?` on an account held as `Account`.
    fn typed_local(&self, local: &syn::Local) -> Option<(String, String)> {
        let (pat, declared) = match &local.pat {
            Pat::Type(typed) => (typed.pat.as_ref(), Some(typed.ty.as_ref())),
            other => (other, None),
        };
        let Pat::Ident(name) = pat else { return None };
        if name.subpat.is_some() {
            return None;
        }
        let owner = match declared {
            Some(ty) => {
                let ty = match ty {
                    Type::Reference(r) => r.elem.as_ref(),
                    other => other,
                };
                pod_name(ty, &self.facts.pods)
                    .or_else(|| last_ident(ty).filter(|_| held_path(ty, self.facts)))
            }
            None => {
                let init = local.init.as_ref()?;
                let value = peeled(&init.expr);
                // `*x` of an account held in place, or `**guard`, copies
                // the layout.
                let copied =
                    matches!(init.expr.as_ref(), Expr::Unary(u) if matches!(u.op, UnOp::Deref(_)));
                match value {
                    Expr::Struct(literal) => literal
                        .path
                        .segments
                        .last()
                        .map(|s| s.ident.to_string())
                        .filter(|name| {
                            self.facts.pods.contains_key(name) || self.fixed_layout(name)
                        }),
                    // Another name for a layout local.
                    Expr::Path(p)
                        if p.path
                            .get_ident()
                            .is_some_and(|i| self.layouts.contains_key(&i.to_string())) =>
                    {
                        self.layouts.get(&p.path.get_ident()?.to_string()).cloned()
                    }
                    _ if loaded(value).is_some() => self.struct_of(value),
                    _ if layout_load(value, self.facts).is_some() => layout_load(value, self.facts),
                    _ if copied && self.in_place(value) == Some(true) => self.struct_of(value),
                    _ => self
                        .element_of(&init.expr)
                        .or_else(|| pod_name(&self.place_type(value)?, &self.facts.pods)),
                }
            }
        }?;
        Some((name.ident.to_string(), owner))
    }

    /// The element type of an array an iterator walks, through `iter()`,
    /// `iter_mut()`, `into_iter()` and the adaptors that keep its elements,
    /// and whether `enumerate()` pairs each with its index. An array place
    /// itself counts, for a loop over it and the slice methods.
    fn iterated(&self, expr: &Expr) -> Option<(Type, bool)> {
        let mut at = peeled(expr);
        let mut enumerated = false;
        while let Expr::MethodCall(call) = at {
            match call.method.to_string().as_str() {
                "enumerate" => enumerated = true,
                "rev" | "skip" | "take" | "step_by" | "filter" | "skip_while" | "take_while"
                | "copied" | "cloned" | "by_ref" | "peekable" | "fuse" | "inspect" | "cycle" => {}
                "iter" | "iter_mut" | "into_iter" if call.args.is_empty() => {
                    at = peeled(&call.receiver);
                    break;
                }
                _ => return None,
            }
            at = peeled(&call.receiver);
        }
        match self.place_type(at)? {
            Type::Array(array) => Some((*array.elem, enumerated)),
            _ => None,
        }
    }

    /// The accounts after the context: Anchor's `ctx.remaining_accounts`,
    /// as written or as the port rewrote it, a range of them, or a local
    /// or a parameter that holds them.
    fn remaining_slice(&self, expr: &Expr) -> bool {
        if self.facts.quasar {
            return false;
        }
        let ctx = match &self.root {
            Root::Ctx(ctx) => Some(ctx.as_str()),
            _ => None,
        };
        let on_ctx = |base: &Expr| {
            ctx.is_some_and(|ctx| matches!(base, Expr::Path(p) if p.path.is_ident(ctx)))
        };
        match expr {
            Expr::Paren(p) => self.remaining_slice(&p.expr),
            Expr::Reference(r) => self.remaining_slice(&r.expr),
            Expr::Path(p) => p
                .path
                .get_ident()
                .is_some_and(|i| self.slices.contains(&i.to_string())),
            Expr::Field(field) => {
                matches!(&field.member, Member::Named(m) if m == "remaining_accounts")
                    && on_ctx(&field.base)
            }
            Expr::MethodCall(call) => {
                call.method == "remaining_accounts_raw"
                    && call.args.is_empty()
                    && on_ctx(&call.receiver)
            }
            Expr::Index(index) => {
                matches!(peeled(&index.index), Expr::Range(_)) && self.remaining_slice(&index.expr)
            }
            _ => false,
        }
    }

    /// An iterator over the accounts after the context, through adapters
    /// that keep its elements, and where each account sits in what it
    /// yields: `enumerate()` pairs it with its index, `zip(..)` with another
    /// value, and `chunks(n)` and `windows(n)` yield runs of them.
    fn remaining_iter(&self, expr: &Expr) -> Option<Reach> {
        let at = peeled(expr);
        if self.remaining_slice(at) {
            return Some(Reach::default());
        }
        let Expr::MethodCall(call) = at else {
            return None;
        };
        let inner = || self.remaining_iter(&call.receiver);
        match (call.method.to_string().as_str(), call.args.len()) {
            ("iter" | "into_iter" | "rev" | "peekable" | "cloned" | "fuse" | "by_ref", 0) => {
                inner()
            }
            (
                "skip" | "take" | "step_by" | "filter" | "skip_while" | "take_while" | "inspect",
                1,
            ) => inner(),
            ("enumerate", 0) => inner().map(|reach| Reach::Pair(None, Some(Box::new(reach)))),
            ("chunks" | "chunks_exact" | "rchunks" | "rchunks_exact" | "windows", 1) => {
                self.remaining_slice(&call.receiver).then_some(Reach::Run)
            }
            ("zip", 1) => {
                let (first, second) = (inner(), self.remaining_iter(&call.args[0]));
                (first.is_some() || second.is_some())
                    .then(|| Reach::Pair(first.map(Box::new), second.map(Box::new)))
            }
            _ => None,
        }
    }

    /// An `Option` of one of the accounts after the context: `.get(i)`,
    /// `.first()` or `.last()` of them, or `.find(..)`, `.next()`,
    /// `.peek()`, `.last()`, `.nth(i)`, `.reduce(..)` or the least or
    /// greatest by some measure, of an iterator over them.
    fn remaining_option(&self, expr: &Expr) -> bool {
        let Expr::MethodCall(call) = peeled(expr) else {
            return false;
        };
        let plain = || {
            self.remaining_iter(&call.receiver)
                .is_some_and(|reach| reach.plain())
        };
        match (call.method.to_string().as_str(), call.args.len()) {
            ("get", 1) => {
                !matches!(peeled(&call.args[0]), Expr::Range(_))
                    && self.remaining_slice(&call.receiver)
            }
            ("first" | "last", 0) if self.remaining_slice(&call.receiver) => true,
            ("next" | "next_back" | "last" | "peek", 0)
            | ("find" | "nth" | "reduce" | "max_by" | "min_by" | "max_by_key" | "min_by_key", 1) => {
                plain()
            }
            _ => false,
        }
    }

    /// An iterator over Quasar's accounts after the context as the port
    /// reads them, `ctx.remaining_accounts().iter()` with the check the
    /// original's wrapper made of each, through adapters that keep its
    /// elements: where each account's `Result` sits in what it yields.
    fn quasar_items(&self, expr: &Expr) -> Option<Reach> {
        if !self.facts.quasar {
            return None;
        }
        let Root::Ctx(ctx) = &self.root else {
            return None;
        };
        let Expr::MethodCall(call) = peeled(expr) else {
            return None;
        };
        let inner = || self.quasar_items(&call.receiver);
        match (call.method.to_string().as_str(), call.args.len()) {
            ("iter", 0) => matches!(peeled(&call.receiver), Expr::MethodCall(all)
                if all.method == "remaining_accounts"
                    && all.args.is_empty()
                    && matches!(all.receiver.as_ref(), Expr::Path(p) if p.path.is_ident(ctx.as_str())))
            .then_some(Reach::Account),
            ("map", 1) if checks_each(&call.args[0]) => inner(),
            ("into_iter" | "rev" | "fuse", 0) => inner(),
            ("skip" | "take" | "step_by" | "filter" | "skip_while" | "take_while" | "inspect", 1) => inner(),
            ("enumerate", 0) => inner().map(|reach| Reach::Pair(None, Some(Box::new(reach)))),
            ("zip", 1) => {
                let (first, second) = (inner(), self.quasar_items(&call.args[0]));
                (first.is_some() || second.is_some())
                    .then(|| Reach::Pair(first.map(Box::new), second.map(Box::new)))
            }
            _ => None,
        }
    }

    /// A Quasar account the port reads as Hopper's `AccountView` or as a
    /// wrapper that derefs to one: an account the context declares as
    /// `UncheckedAccount`, `Signer`, `SystemAccount`, `Program` or
    /// `Interface`, one of the accounts after the context taken out of the
    /// `Result` of its check, or a local bound to one. Whether it is an
    /// account of the context.
    fn quasar_view(&self, expr: &Expr) -> Option<bool> {
        if !self.facts.quasar {
            return None;
        }
        let local = |expr: &Expr| {
            matches!(peeled(expr), Expr::Path(p)
                if p.path.get_ident().is_some_and(|name| self.infos.contains(&name.to_string())))
        };
        match peeled(expr) {
            Expr::Try(tried) if local(&tried.expr) => Some(false),
            other if local(other) => Some(false),
            other => {
                let account = self.account(other)?;
                self.context?.infos.contains(&account).then_some(true)
            }
        }
    }

    /// The parts of a split of the accounts after the context, and whether
    /// each is a run of them: `split_first()` and `split_last()` give one
    /// account and the rest, `split_at(n)` two runs. Taken out of the
    /// `Option` by `unwrap()`, `expect(..)`, `ok_or(..)?` or
    /// `ok_or_else(..)?` when `taken`, and as the `Option` otherwise.
    fn split_of(&self, expr: &Expr, taken: bool) -> Option<[bool; 2]> {
        let mut at = peeled(expr);
        let mut unwrapped = false;
        if taken {
            loop {
                match at {
                    Expr::Try(tried) => match peeled(&tried.expr) {
                        Expr::MethodCall(m)
                            if matches!(m.method.to_string().as_str(), "ok_or" | "ok_or_else")
                                && m.args.len() == 1 =>
                        {
                            at = peeled(&m.receiver);
                            unwrapped = true;
                        }
                        _ => return None,
                    },
                    Expr::MethodCall(m)
                        if (m.method == "unwrap" && m.args.is_empty())
                            || (m.method == "expect" && m.args.len() == 1) =>
                    {
                        at = peeled(&m.receiver);
                        unwrapped = true;
                    }
                    _ => break,
                }
            }
        }
        let Expr::MethodCall(call) = at else {
            return None;
        };
        if !self.remaining_slice(&call.receiver) {
            return None;
        }
        match (call.method.to_string().as_str(), call.args.len()) {
            ("split_first" | "split_last", 0) if unwrapped == taken => Some([false, true]),
            ("split_at", 1) if taken && !unwrapped => Some([true, true]),
            _ => None,
        }
    }

    /// `Ok(a)` over one of the accounts after the context taken out of its
    /// `Option`: `ok_or(..)` of one, or `next_account_info(it)` on an
    /// iterator over them.
    fn ok_account(&self, expr: &Expr) -> bool {
        match peeled(expr) {
            Expr::MethodCall(m)
                if matches!(m.method.to_string().as_str(), "ok_or" | "ok_or_else")
                    && m.args.len() == 1 =>
            {
                self.remaining_option(&m.receiver)
            }
            Expr::Call(call) if call.args.len() == 1 && self.solana_next(&call.func) => self
                .remaining_iter(&call.args[0])
                .is_some_and(|reach| reach.plain()),
            _ => false,
        }
    }

    /// Solana's `next_account_info`: the bare name, where the crate declares
    /// no function of its own by that name, or a path through
    /// `solana_program`, `anchor_lang` or `solana_account_info`.
    fn solana_next(&self, func: &Expr) -> bool {
        if self.facts.quasar {
            return false;
        }
        let Expr::Path(path) = func else { return false };
        if path.qself.is_some() || path.path.segments.iter().any(|s| !s.arguments.is_empty()) {
            return false;
        }
        let names: Vec<String> = path
            .path
            .segments
            .iter()
            .map(|s| s.ident.to_string())
            .collect();
        match names.as_slice() {
            [only] => only == "next_account_info" && !self.facts.functions.contains(only),
            [first, .., last] => {
                last == "next_account_info"
                    && matches!(
                        first.as_str(),
                        "solana_program" | "anchor_lang" | "solana_account_info"
                    )
            }
            [] => false,
        }
    }

    /// A method of an iterator over the accounts after the context that
    /// hands them to a closure: the closure's place among the arguments,
    /// and where an account sits in each of its parameters.
    fn remaining_params(&self, call: &syn::ExprMethodCall) -> Option<(usize, Vec<Option<Reach>>)> {
        let method = call.method.to_string();
        let (at, params) = match method.as_str() {
            "filter" | "find" | "map" | "any" | "all" | "position" | "rposition" | "for_each"
            | "inspect" | "take_while" | "skip_while" | "map_while" | "filter_map" | "find_map"
            | "flat_map" | "max_by_key" | "min_by_key" | "partition" | "try_for_each" => (0, 1),
            "max_by" | "min_by" | "reduce" | "is_sorted_by" => (0, 2),
            "fold" | "try_fold" => (1, 2),
            _ => return None,
        };
        if call.args.len() != at + 1 {
            return None;
        }
        let reach = self.remaining_iter(&call.receiver)?;
        let given = match (method.as_str(), params) {
            ("fold" | "try_fold", _) => vec![None, Some(reach)],
            (_, 2) => vec![Some(reach.clone()), Some(reach)],
            _ => vec![Some(reach)],
        };
        Some((at, given))
    }

    /// Whether `expr` is an account Anchor read as its `AccountInfo`,
    /// Hopper's `AccountView` or a wrapper that derefs to one, whose fields
    /// are methods: an account the context holds as one, `x.as_account()`,
    /// one of the accounts after the context, or a local or a parameter
    /// bound to one, or a clone of one.
    fn viewed(&self, expr: &Expr) -> bool {
        if self.facts.quasar {
            return false;
        }
        match expr {
            Expr::Paren(p) => self.viewed(&p.expr),
            Expr::Reference(r) => self.viewed(&r.expr),
            Expr::Unary(u) if matches!(u.op, UnOp::Deref(_)) => self.viewed(&u.expr),
            Expr::Path(p)
                if p.path.get_ident().is_some_and(|i| {
                    let name = i.to_string();
                    self.infos.contains(&name) || self.views.contains_key(&name)
                }) =>
            {
                true
            }
            Expr::Path(_) | Expr::Field(_) => self.account(expr).is_some_and(|account| {
                self.context
                    .is_some_and(|context| context.infos.contains(&account))
            }),
            Expr::MethodCall(call) => match (call.method.to_string().as_str(), call.args.len()) {
                ("as_account" | "to_account_info", 0) => true,
                ("clone" | "to_owned", 0) => self.viewed(&call.receiver),
                ("unwrap", 0) | ("expect", 1) => self.remaining_option(&call.receiver),
                _ => false,
            },
            Expr::Try(tried) => matches!(tried.expr.as_ref(), Expr::MethodCall(call)
                if matches!(call.method.to_string().as_str(), "ok_or" | "ok_or_else")
                    && call.args.len() == 1
                    && self.remaining_option(&call.receiver)),
            Expr::Index(index) => {
                !matches!(peeled(&index.index), Expr::Range(_)) && self.remaining_slice(&index.expr)
            }
            _ => false,
        }
    }

    /// An account Anchor read as its `AccountInfo` that is no account of
    /// the context: one after it, or one a local or a parameter took,
    /// Hopper's `AccountView` itself.
    fn loose_view(&self, expr: &Expr) -> bool {
        self.viewed(expr)
            && self.account(expr).is_none()
            && !matches!(peeled(expr), Expr::MethodCall(m) if m.method == "as_account")
    }

    /// The view of an account the context holds in place as `State` or
    /// `StateMut`, `x.as_account()` or a local bound to one: whether the
    /// context holds it for writing.
    fn held_view(&self, expr: &Expr) -> Option<bool> {
        match peeled(expr) {
            Expr::MethodCall(m) if m.method == "as_account" && m.args.is_empty() => {
                (self.in_place(&m.receiver) == Some(true)).then(|| self.exclusive(&m.receiver))
            }
            Expr::Path(p) => self
                .held_views
                .get(&p.path.get_ident()?.to_string())
                .copied(),
            _ => None,
        }
    }

    /// `x.data` or `x.lamports` of an account Anchor read as its
    /// `AccountInfo`, which keeps both in a `RefCell` that Hopper's
    /// `AccountView` reaches through methods: the account.
    fn info_cell(&self, expr: &Expr, field: &str) -> Option<Expr> {
        let Expr::Field(cell) = peeled(expr) else {
            return None;
        };
        let syn::Member::Named(name) = &cell.member else {
            return None;
        };
        (name == field && (self.viewed(&cell.base) || self.held_view(&cell.base).is_some()))
            .then(|| (*cell.base).clone())
    }

    /// An account Anchor read as its `AccountInfo` whose data a borrow
    /// reads as the original's did: one no layout holds, one held as
    /// `Account`, which keeps no borrow between its loads, or, to read it,
    /// one held as `State`, which lends another read.
    fn unheld_view(&self, expr: &Expr, write: bool) -> bool {
        if let Some(exclusive) = self.held_view(expr) {
            return !write && !exclusive;
        }
        match peeled(expr) {
            Expr::MethodCall(m) if m.method == "as_account" && m.args.is_empty() => {
                self.account(&m.receiver).is_some_and(|account| {
                    self.context
                        .is_some_and(|context| context.infos.contains(&account))
                }) || self.in_place(&m.receiver) == Some(false)
            }
            other => self.viewed(other),
        }
    }

    /// What a pattern matched against `expr` binds to accounts Anchor read
    /// as its `AccountInfo`: a name for one, as in `let a =
    /// &ctx.remaining_accounts[0];` or `let a = x.to_account_info();`, a
    /// name for a run of them or an iterator over them, as in `let rest =
    /// &ctx.remaining_accounts[1..];`, and the names `Some(a)`, `Ok(a)`, a
    /// slice pattern and the pair of a split bind.
    fn bound_accounts(&self, pat: &Pat, expr: &Expr) -> Bound {
        let mut bound = Bound::default();
        if !self.facts.quasar {
            self.bind_pattern(pat, expr, &mut bound);
        } else if self.quasar_view(expr) == Some(false) {
            // `let account = account?;` over one of Quasar's accounts after
            // the context, and a local bound to one.
            bound.infos.extend(single_name(pat));
        }
        bound
    }

    fn bind_pattern(&self, pat: &Pat, expr: &Expr, bound: &mut Bound) {
        match pat {
            Pat::Paren(p) => self.bind_pattern(&p.pat, expr, bound),
            Pat::Type(typed) => {
                // A declared type says what the name holds.
                let ty = match typed.ty.as_ref() {
                    Type::Reference(r) => r.elem.as_ref(),
                    other => other,
                };
                if let Some(name) = single_name(&typed.pat) {
                    if info_type(ty) {
                        bound.infos.push(name);
                        return;
                    }
                    if matches!(ty, Type::Slice(slice) if info_type(&slice.elem)) || info_iter(ty) {
                        bound.slices.push(name);
                        return;
                    }
                }
                self.bind_pattern(&typed.pat, expr, bound);
            }
            Pat::Ident(ident) if ident.subpat.is_none() && ident.by_ref.is_none() => {
                let name = ident.ident.to_string();
                if self.remaining_slice(expr)
                    || self.remaining_iter(expr).is_some_and(|reach| reach.plain())
                {
                    bound.slices.push(name);
                } else if let Some(exclusive) = self.held_view(expr) {
                    bound.held.push((name, exclusive));
                } else if self.viewed(expr) || wrapper_built(expr) {
                    bound.infos.push(name);
                }
            }
            Pat::TupleStruct(wrapped) if wrapped.qself.is_none() && wrapped.elems.len() == 1 => {
                let inner = &wrapped.elems[0];
                if wrapped.path.is_ident("Some") {
                    if self.remaining_option(expr) {
                        bound.infos.extend(single_name(inner));
                    } else if let (Pat::Tuple(pair), Some(runs)) =
                        (inner, self.split_of(expr, false))
                    {
                        split_names(pair, runs, bound);
                    }
                } else if wrapped.path.is_ident("Ok") && self.ok_account(expr) {
                    bound.infos.extend(single_name(inner));
                }
            }
            Pat::Tuple(pair) => {
                if let Some(runs) = self.split_of(expr, true) {
                    split_names(pair, runs, bound);
                }
            }
            Pat::Slice(slice) if self.remaining_slice(expr) => {
                for elem in &slice.elems {
                    match elem {
                        Pat::Ident(ident) if matches!(&ident.subpat, Some((_, rest)) if matches!(rest.as_ref(), Pat::Rest(_))) =>
                        {
                            bound.slices.push(ident.ident.to_string());
                        }
                        other => bound.infos.extend(single_name(other)),
                    }
                }
            }
            _ => {}
        }
    }

    /// `scoped`, with the names in `bound`, among `names`, bound to
    /// accounts Anchor read as its `AccountInfo`.
    fn scoped_infos<T>(
        &mut self,
        names: Vec<(String, Option<String>)>,
        bound: Bound,
        visit: impl FnOnce(&mut Self) -> T,
    ) -> T {
        if bound.is_empty() {
            return self.scoped(names, visit);
        }
        self.scoped(names, |body| {
            body.bind(bound);
            visit(body)
        })
    }

    /// The pod struct an `Option` of one element of an array holds:
    /// `items.get(i)`, `items.first_mut()`, `items.iter().find(..)`.
    fn element_option(&self, expr: &Expr) -> Option<String> {
        let Expr::MethodCall(call) = peeled(expr) else {
            return None;
        };
        let method = call.method.to_string();
        let elem = match method.as_str() {
            "get" | "get_mut" | "first" | "last" | "first_mut" | "last_mut" => {
                let ranged = call
                    .args
                    .iter()
                    .any(|arg| matches!(peeled(arg), Expr::Range(_)));
                match self.place_type(peeled(&call.receiver)) {
                    Some(Type::Array(array)) if !ranged => *array.elem,
                    _ if method == "last" => self.iterated(&call.receiver).filter(|(_, e)| !e)?.0,
                    _ => return None,
                }
            }
            "find" | "next" | "next_back" | "nth" | "max_by_key" | "min_by_key" | "max_by"
            | "min_by" => {
                self.iterated(&call.receiver)
                    .filter(|(_, enumerated)| !enumerated)?
                    .0
            }
            _ => return None,
        };
        pod_name(&elem, &self.facts.pods)
    }

    /// The pod struct one element of an array is, taken out of its
    /// `Option`: `items.get_mut(i).ok_or(..)?`, `items.first().unwrap()`.
    fn element_of(&self, expr: &Expr) -> Option<String> {
        let mut at = peeled(expr);
        loop {
            match at {
                Expr::Try(tried) => at = peeled(&tried.expr),
                Expr::MethodCall(call)
                    if matches!(
                        call.method.to_string().as_str(),
                        "unwrap" | "expect" | "ok_or" | "ok_or_else" | "copied" | "cloned"
                    ) =>
                {
                    at = peeled(&call.receiver);
                }
                _ => break,
            }
        }
        self.element_option(at)
    }

    /// For an iterator or slice method over an array of pod structs, each
    /// closure it is given, by place, and which of the closure's
    /// parameters bind an element.
    fn element_params(
        &self,
        call: &syn::ExprMethodCall,
    ) -> Option<BTreeMap<usize, ClosureElements>> {
        let method = call.method.to_string();
        let (at, params) = match method.as_str() {
            "filter"
            | "find"
            | "map"
            | "any"
            | "all"
            | "position"
            | "rposition"
            | "for_each"
            | "inspect"
            | "take_while"
            | "skip_while"
            | "map_while"
            | "filter_map"
            | "find_map"
            | "flat_map"
            | "max_by_key"
            | "min_by_key"
            | "partition"
            | "try_for_each"
            | "sort_by_key"
            | "sort_unstable_by_key"
            | "sort_by_cached_key" => (0, 1),
            "max_by" | "min_by" | "sort_by" | "sort_unstable_by" | "is_sorted_by" => (0, 2),
            "fold" | "try_fold" => (1, 2),
            _ => return None,
        };
        let (elem, enumerated) = self.iterated(&call.receiver)?;
        let pod = pod_name(&elem, &self.facts.pods)?;
        let one = Some((pod, enumerated));
        let given = match (method.as_str(), params) {
            ("fold" | "try_fold", _) => vec![None, one],
            (_, 2) => vec![one.clone(), one],
            _ => vec![one],
        };
        Some(BTreeMap::from([(at, given)]))
    }

    /// Runs `visit` with each name hidden from what the body knows of its
    /// locals, then given the layout or pod struct it is, where known.
    fn scoped<T>(
        &mut self,
        names: Vec<(String, Option<String>)>,
        visit: impl FnOnce(&mut Self) -> T,
    ) -> T {
        if names.is_empty() {
            return visit(self);
        }
        let saved = self.save();
        for (name, owner) in &names {
            self.hide(name);
            if let Some(owner) = owner {
                self.layouts.insert(name.clone(), owner.clone());
            }
        }
        let out = visit(self);
        self.restore(saved);
        out
    }

    /// `let x = AccountLoader::<T>::try_from(account)?;`: Anchor checked the
    /// account's owner and discriminator. The layout's `load` checks both,
    /// and `x` names the account, which its loads read through
    /// `T::load(x, &crate::ID)?`. The name and `T`.
    fn view_let(&mut self, stmt: &mut Stmt) -> Option<(String, Type)> {
        let Stmt::Local(local) = stmt else {
            return None;
        };
        let (pat, annotated) = match &local.pat {
            Pat::Type(typed) => (typed.pat.as_ref(), Some(typed.ty.as_ref())),
            other => (other, None),
        };
        let Pat::Ident(name) = pat else { return None };
        if name.by_ref.is_some() || name.subpat.is_some() {
            return None;
        }
        let init = local.init.as_ref()?;
        if init.diverge.is_some() {
            return None;
        }
        let Expr::Try(tried) = init.expr.as_ref() else {
            return None;
        };
        let Expr::Call(call) = tried.expr.as_ref() else {
            return None;
        };
        let Expr::Path(func) = call.func.as_ref() else {
            return None;
        };
        let segments: Vec<&syn::PathSegment> = func.path.segments.iter().collect();
        let [.., loader, method] = segments.as_slice() else {
            return None;
        };
        if loader.ident != "AccountLoader" || method.ident != "try_from" || call.args.len() != 1 {
            return None;
        }
        let given = match &loader.arguments {
            PathArguments::AngleBracketed(args) => args.args.iter().find_map(|a| match a {
                GenericArgument::Type(t) => Some(t.clone()),
                _ => None,
            }),
            _ => None,
        };
        let layout = given
            .or_else(|| annotated.and_then(|ty| type_args(ty).last().map(|t| (*t).clone())))?;
        if !self.fixed_layout(&last_ident(&layout)?) {
            return None;
        }
        let account = &call.args[0];
        let ident = name.ident.clone();
        let checked: Expr = parse_quote!({
            let account = #account;
            #layout::load(account, &crate::ID)?;
            account
        });
        *stmt = parse_quote!(let #ident = #checked;);
        self.note(format!("`AccountLoader::<{}>::try_from` checked the account's owner and discriminator: `{}::load(..)?` checks them, and `{ident}` names the account. Its loads are `{}::load({ident}, &crate::ID)?` and `load_mut`, which also checks that it is writable", show(&layout), show(&layout), show(&layout)));
        Some((ident.to_string(), layout))
    }

    /// A local bound to a copy of an array of pod structs, `let items =
    /// x.items;`, and the array's type.
    fn typed_array(&self, local: &syn::Local) -> Option<(String, Type)> {
        let Pat::Ident(name) = &local.pat else {
            return None;
        };
        let init = local.init.as_ref()?;
        if name.subpat.is_some() || init.diverge.is_some() {
            return None;
        }
        let ty = self.place_type(peeled(&init.expr))?;
        let Type::Array(array) = &ty else { return None };
        pod_name(&array.elem, &self.facts.pods)?;
        Some((name.ident.to_string(), ty))
    }

    /// `vault.reload()?;` on an account of the context.
    fn reloads(&self, stmt: &Stmt) -> bool {
        let Stmt::Expr(expr, Some(_)) = stmt else {
            return false;
        };
        let call = match expr {
            Expr::Try(tried) => tried.expr.as_ref(),
            other => other,
        };
        matches!(call, Expr::MethodCall(m)
            if m.method == "reload" && m.args.is_empty() && self.account(&m.receiver).is_some())
    }

    /// A `let`, rewritten: its value, when it binds one name that does not
    /// change, and the token accounts and mints it binds.
    fn remember(&mut self, local: &syn::Local) {
        let Some(init) = &local.init else { return };
        if init.diverge.is_some() {
            return;
        }
        let pat = match &local.pat {
            Pat::Type(typed) => typed.pat.as_ref(),
            other => other,
        };
        if let Pat::Ident(ident) = pat {
            if ident.mutability.is_none() && ident.by_ref.is_none() && ident.subpat.is_none() {
                self.lets
                    .insert(ident.ident.to_string(), init.expr.as_ref().clone());
            }
        }
        for (name, kind) in self.token_locals(&local.pat, &init.expr) {
            self.tokens.insert(name, kind);
        }
    }
}

/// Whether code writes through `name.load_mut()` or `name.load_init()`.
fn loads_mut(code: &impl ToTokens, name: &str) -> bool {
    let tokens = flat_tokens(code.to_token_stream());
    tokens.windows(4).any(|w| {
        matches!(&w[0], Flat::Ident(n) if n == name)
            && matches!(&w[1], Flat::Punct('.'))
            && matches!(&w[2], Flat::Ident(m) if m == "load_mut" || m == "load_init")
            && matches!(&w[3], Flat::Group(Delimiter::Parenthesis, true))
    })
}

/// `&x` becomes `&mut x`, and `x.as_ref()` becomes `x.as_mut()`.
fn borrow_mut(expr: &mut Expr) {
    match expr {
        Expr::Reference(r) => {
            r.mutability.get_or_insert_with(Default::default);
        }
        Expr::MethodCall(m) if m.method == "as_ref" && m.args.is_empty() => {
            m.method = format_ident!("as_mut");
        }
        Expr::Paren(p) => borrow_mut(&mut p.expr),
        _ => {}
    }
}

/// Each name a pattern binds, none known but the element's.
fn bindings(pat: &Pat, element: Option<(String, String)>) -> Vec<(String, Option<String>)> {
    bound(pat)
        .into_iter()
        .map(|name| {
            let owner = element
                .as_ref()
                .filter(|(element, _)| *element == name)
                .map(|(_, owner)| owner.clone());
            (name, owner)
        })
        .collect()
}

/// The name that binds an element: `x`, `&x`, or `(i, x)` after
/// `enumerate()`, also as `&(i, x)`, which a closure given a reference to
/// the pair binds.
fn element_binding(pat: &Pat, enumerated: bool) -> Option<String> {
    let pat = match (pat, enumerated) {
        (Pat::Reference(r), true) => return element_binding(&r.pat, true),
        (Pat::Tuple(tuple), true) if tuple.elems.len() == 2 => &tuple.elems[1],
        (_, true) => return None,
        (other, false) => other,
    };
    let pat = match pat {
        Pat::Reference(r) => r.pat.as_ref(),
        other => other,
    };
    match pat {
        Pat::Ident(ident) if ident.subpat.is_none() => Some(ident.ident.to_string()),
        _ => None,
    }
}

/// The one name a pattern binds: `x`, or `&x`.
fn single_name(pat: &Pat) -> Option<String> {
    match pat {
        Pat::Reference(r) => single_name(&r.pat),
        Pat::Paren(p) => single_name(&p.pat),
        Pat::Ident(ident) if ident.subpat.is_none() && ident.by_ref.is_none() => {
            Some(ident.ident.to_string())
        }
        _ => None,
    }
}

/// The names of the pair a split of the accounts after the context gives,
/// each bound to a run of them or to one.
fn split_names(pair: &syn::PatTuple, runs: [bool; 2], bound: &mut Bound) {
    if pair.elems.len() != 2 {
        return;
    }
    for (pat, run) in pair.elems.iter().zip(runs) {
        if let Some(name) = single_name(pat) {
            if run {
                bound.slices.push(name);
            } else {
                bound.infos.push(name);
            }
        }
    }
}

/// An iterator over Anchor's `AccountInfo`s, as a helper takes one: a
/// slice's `Iter`, an adapter over one, or `impl Iterator<Item =
/// &AccountInfo>`.
fn info_iter(ty: &Type) -> bool {
    let item =
        |bounds: &Punctuated<syn::TypeParamBound, Token![+]>| bounds.iter().any(iterator_of_infos);
    match ty {
        Type::Reference(r) => info_iter(&r.elem),
        Type::Paren(p) => info_iter(&p.elem),
        Type::ImplTrait(t) => item(&t.bounds),
        Type::TraitObject(t) => item(&t.bounds),
        Type::Path(_) => {
            matches!(
                last_ident(ty).as_deref(),
                Some("Iter" | "Peekable" | "Skip" | "Take" | "Rev" | "StepBy" | "Cloned" | "Fuse")
            ) && type_args(ty).first().is_some_and(|inner| {
                let inner = match inner {
                    Type::Reference(r) => r.elem.as_ref(),
                    other => other,
                };
                last_ident(inner).as_deref() == Some("AccountInfo") || info_iter(inner)
            })
        }
        _ => false,
    }
}

/// `Iterator<Item = &AccountInfo>`.
fn iterator_of_infos(bound: &syn::TypeParamBound) -> bool {
    let syn::TypeParamBound::Trait(t) = bound else {
        return false;
    };
    let Some(last) = t.path.segments.last() else {
        return false;
    };
    if last.ident != "Iterator" {
        return false;
    }
    let PathArguments::AngleBracketed(args) = &last.arguments else {
        return false;
    };
    args.args.iter().any(|arg| match arg {
        GenericArgument::AssocType(assoc) if assoc.ident == "Item" => {
            let ty = match &assoc.ty {
                Type::Reference(r) => r.elem.as_ref(),
                other => other,
            };
            last_ident(ty).as_deref() == Some("AccountInfo")
        }
        _ => false,
    })
}

/// Anchor's `AccountInfo<'info>` taken by value, or an `Option` of one, as
/// a reference: what `x.to_account_info()` ports to is one.
fn info_by_ref(ty: &Type) -> Option<Type> {
    match last_ident(ty).as_deref() {
        Some("AccountInfo") => Some(parse_quote!(&#ty)),
        Some("Option") => {
            let inner = *type_args(ty).first()?;
            (last_ident(inner).as_deref() == Some("AccountInfo"))
                .then(|| parse_quote!(Option<&#inner>))
        }
        _ => None,
    }
}

/// Puts `'_` for the lifetimes a handler no longer declares, in its body.
/// A nested item declares its own; a loop label is not a lifetime.
struct Unlifetime<'c> {
    cleared: &'c BTreeSet<String>,
}

impl VisitMut for Unlifetime<'_> {
    fn visit_lifetime_mut(&mut self, lifetime: &mut syn::Lifetime) {
        if self.cleared.contains(&lifetime.ident.to_string()) {
            *lifetime = syn::Lifetime::new("'_", lifetime.span());
        }
    }

    fn visit_label_mut(&mut self, _: &mut syn::Label) {}

    fn visit_expr_break_mut(&mut self, expr: &mut syn::ExprBreak) {
        if let Some(value) = &mut expr.expr {
            self.visit_expr_mut(value);
        }
    }

    fn visit_expr_continue_mut(&mut self, _: &mut syn::ExprContinue) {}

    fn visit_item_mut(&mut self, _: &mut Item) {}
}

/// Whether a helper's body changes its bound context, so the parameter
/// needs `mut`.
fn mutates(block: &syn::Block, ctx: &str) -> bool {
    fn root(expr: &Expr) -> Option<String> {
        match expr {
            Expr::Path(p) => p.path.get_ident().map(ToString::to_string),
            Expr::Field(f) => root(&f.base),
            Expr::MethodCall(m) => root(&m.receiver),
            Expr::Index(i) => root(&i.expr),
            Expr::Paren(p) => root(&p.expr),
            Expr::Unary(u) => root(&u.expr),
            _ => None,
        }
    }
    struct Finds<'a> {
        ctx: &'a str,
        found: bool,
    }
    impl<'ast> Visit<'ast> for Finds<'_> {
        fn visit_expr(&mut self, expr: &'ast Expr) {
            let ctx = |e: &Expr| root(e).as_deref() == Some(self.ctx);
            match expr {
                Expr::Assign(a) if ctx(&a.left) => self.found = true,
                Expr::Binary(b) if compound(&b.op).is_some() && ctx(&b.left) => self.found = true,
                Expr::Reference(r) if r.mutability.is_some() && ctx(&r.expr) => self.found = true,
                Expr::MethodCall(m)
                    if ctx(&m.receiver) && !READS.contains(&m.method.to_string().as_str()) =>
                {
                    self.found = true
                }
                _ => {}
            }
            visit::visit_expr(self, expr);
        }
    }
    let mut finds = Finds { ctx, found: false };
    finds.visit_block(block);
    finds.found
}

/// The parameter each Quasar argument becomes. One the body binds again
/// takes another name, so every `ctx.data.x` still reads the argument.
fn argument_names(
    block: &syn::Block,
    ctx: &str,
    given: &[(syn::Ident, Type)],
) -> BTreeMap<String, syn::Ident> {
    struct Bindings {
        ctx: String,
        all: BTreeMap<String, usize>,
        /// `let amount = ctx.data.amount;` only reads the argument.
        reads: BTreeMap<String, usize>,
    }
    impl<'ast> Visit<'ast> for Bindings {
        fn visit_pat_ident(&mut self, ident: &'ast syn::PatIdent) {
            *self.all.entry(ident.ident.to_string()).or_default() += 1;
            visit::visit_pat_ident(self, ident);
        }
        fn visit_local(&mut self, local: &'ast syn::Local) {
            let plain = |pat: &Pat, field: &str| {
                matches!(pat, Pat::Ident(name) if name.mutability.is_none()
                    && name.by_ref.is_none()
                    && name.subpat.is_none()
                    && name.ident == field)
            };
            match (&local.pat, &local.init) {
                (Pat::Ident(name), Some(init))
                    if plain(&local.pat, &name.ident.to_string())
                        && text(&init.expr) == format!("{}.data.{}", self.ctx, name.ident) =>
                {
                    *self.reads.entry(name.ident.to_string()).or_default() += 1;
                }
                // `let Offer { deposit, receive } = ctx.data;`
                (Pat::Struct(pattern), Some(init))
                    if text(peeled(&init.expr)) == format!("{}.data", self.ctx) =>
                {
                    for field in &pattern.fields {
                        if let Member::Named(name) = &field.member {
                            if plain(&field.pat, &name.to_string()) {
                                *self.reads.entry(name.to_string()).or_default() += 1;
                            }
                        }
                    }
                }
                _ => {}
            }
            visit::visit_local(self, local);
        }
    }
    let mut bindings = Bindings {
        ctx: ctx.to_owned(),
        all: BTreeMap::new(),
        reads: BTreeMap::new(),
    };
    bindings.visit_block(block);
    given
        .iter()
        .map(|(field, _)| {
            let name = field.to_string();
            let all = bindings.all.get(&name).copied().unwrap_or(0);
            let reads = bindings.reads.get(&name).copied().unwrap_or(0);
            let param = if all > reads {
                let mut renamed = format!("{name}_arg");
                while bindings.all.contains_key(&renamed) {
                    renamed.push('_');
                }
                format_ident!("{renamed}")
            } else {
                field.clone()
            };
            (name, param)
        })
        .collect()
}

fn result_type(output: &mut ReturnType) {
    let ReturnType::Type(_, ty) = output else {
        return;
    };
    if last_ident(ty).as_deref() != Some("Result") {
        return;
    }
    let unit = |t: &Type| matches!(t, Type::Tuple(t) if t.elems.is_empty());
    match type_args(ty).as_slice() {
        [only] if unit(only) => **ty = parse_quote!(ProgramResult),
        [only] => {
            let only = (*only).clone();
            **ty = parse_quote!(Result<#only, ProgramError>);
        }
        [ok, error] if unit(ok) && last_ident(error).as_deref() == Some("ProgramError") => {
            **ty = parse_quote!(ProgramResult);
        }
        _ => {}
    }
}

/// `TCtx<'_, '_>`: the bound context a `#[program]` handler holds for
/// `Ctx<T>`.
fn bound_type(accounts: &Type) -> Type {
    let mut bound = bare(accounts);
    if let Type::Path(p) = &mut bound {
        if let Some(last) = p.path.segments.last_mut() {
            last.ident = format_ident!("{}Ctx", last.ident);
            last.arguments = PathArguments::AngleBracketed(parse_quote!(<'_, '_>));
        }
    }
    bound
}

/// Gives a handler's first arguments the names its context declares them
/// under. Anchor hands a context the handler's first arguments by place;
/// Hopper checks that the names agree, less one leading `_`. A later
/// argument that would share a name takes another. Each renamed one is
/// pushed to `olds` (the body's name) and `news` (the parameter's).
fn context_names(
    sig: &mut syn::Signature,
    context: &Context,
    place: &str,
    notes: &mut Notes,
    olds: &mut Vec<syn::PatIdent>,
    news: &mut Vec<syn::Ident>,
) {
    let wanted = &context.arg_names;
    if wanted.is_empty() || wanted.len() != context.args {
        return;
    }
    let wire = |name: &str| name.strip_prefix('_').unwrap_or(name).to_owned();
    let mut params = Vec::new();
    for input in sig.inputs.iter_mut().skip(1) {
        let FnArg::Typed(typed) = input else { return };
        let Pat::Ident(param) = typed.pat.as_mut() else {
            notes.add(place, format!("an argument is a pattern, so the translator could not check its name against `{}`, which declares {}. Hopper hands a context its arguments by name", context.name, wanted.join(", ")));
            return;
        };
        params.push(param);
    }
    if params.len() < wanted.len() {
        return;
    }
    let mut taken: BTreeSet<String> = params
        .iter()
        .map(|p| p.ident.to_string())
        .chain(wanted.iter().cloned())
        .collect();
    for (at, param) in params.into_iter().enumerate() {
        let name = param.ident.to_string();
        let new = match wanted.get(at) {
            Some(want) if wire(&name) == *want => continue,
            Some(want) => {
                notes.add(place, format!("the argument `{name}` is named `{want}`, as `{}` declares it: Anchor handed the context its arguments by place, and Hopper checks their names. The body reads it as `{name}`", context.name));
                want.clone()
            }
            None if wanted.contains(&wire(&name)) => {
                let mut fresh = format!("{}_arg", wire(&name));
                while taken.contains(&fresh) {
                    fresh.push('_');
                }
                taken.insert(fresh.clone());
                notes.add(place, format!("the argument `{name}` is named `{fresh}`: `{}` gives its name to an earlier argument. The body reads it as `{name}`", context.name));
                fresh
            }
            None => continue,
        };
        olds.push(syn::PatIdent {
            attrs: Vec::new(),
            by_ref: None,
            mutability: param.mutability.take(),
            ident: param.ident.clone(),
            subpat: None,
        });
        param.ident = format_ident!("{new}");
        news.push(param.ident.clone());
    }
}

/// Rewrites a function whose first parameter is an Anchor `Context<T>` or
/// a Quasar `Ctx<T>`. In a `#[program]` module it is a handler, which
/// Hopper reads as `Ctx<T>`. Anywhere else it takes the bound context a
/// handler holds, `TCtx`. False for any other function.
fn context_fn(
    attrs: &mut Vec<Attribute>,
    sig: &mut syn::Signature,
    block: &mut syn::Block,
    facts: &Facts,
    notes: &mut Notes,
    handler: bool,
) -> bool {
    let Some(FnArg::Typed(first)) = sig.inputs.first() else {
        return false;
    };
    let (reference, ty) = match first.ty.as_ref() {
        Type::Reference(r) => (Some(r.mutability.is_some()), r.elem.as_ref()),
        other => (None, other),
    };
    if !matches!(last_ident(ty).as_deref(), Some("Context" | "Ctx")) {
        return false;
    }
    let args = type_args(ty);
    let Some(accounts) = args.first().map(|t| bare(t)) else {
        return false;
    };
    let Some(context) = last_ident(&accounts).and_then(|name| facts.contexts.get(&name)) else {
        return false;
    };
    let given = args
        .get(1)
        .and_then(|data| last_ident(data))
        .and_then(|data| facts.arguments.get(&data))
        .cloned()
        .unwrap_or_default();
    let Pat::Ident(param) = first.pat.as_ref() else {
        return false;
    };
    let ctx = param.ident.to_string();
    let place = sig.ident.to_string();
    // Anchor runs `#[access_control(..)]` before the body.
    let mut gates = Vec::new();
    attrs.retain(|a| {
        if last_segment(a) != "access_control" {
            return true;
        }
        if let Ok(list) = a.parse_args_with(Punctuated::<Expr, Token![,]>::parse_terminated) {
            gates.extend(list);
        }
        false
    });
    if !gates.is_empty() {
        notes.add(&place, "`#[access_control(..)]` became calls at the top of the body, which run before it as Anchor ran them");
        for (at, gate) in gates.into_iter().enumerate() {
            block.stmts.insert(at, parse_quote!(#gate?;));
        }
    }
    let data = argument_names(block, &ctx, &given);
    if let Some(FnArg::Typed(first)) = sig.inputs.first_mut() {
        if handler {
            *first.ty = parse_quote!(Ctx<#accounts>);
        } else {
            let bound = bound_type(&accounts);
            *first.ty = match reference {
                Some(true) => parse_quote!(&mut #bound),
                Some(false) => parse_quote!(&#bound),
                None => parse_quote!(#bound),
            };
        }
        if let Pat::Ident(param) = first.pat.as_mut() {
            param.mutability = None;
        }
    }
    // The parameter keeps the argument's name, which the context checks.
    // One the body binds again is read under another name, bound first.
    let mut olds: Vec<syn::PatIdent> = Vec::new();
    let mut news: Vec<syn::Ident> = Vec::new();
    for (field, ty) in &given {
        let param = &data[&field.to_string()];
        sig.inputs.push(parse_quote!(#field: #ty));
        if param != field {
            olds.push(syn::PatIdent {
                attrs: Vec::new(),
                by_ref: None,
                mutability: None,
                ident: param.clone(),
                subpat: None,
            });
            news.push(field.clone());
            notes.add(
                &place,
                format!(
                    "the argument `{field}` is read as `{param}`: the body binds its own `{field}`"
                ),
            );
        }
    }
    if handler && !facts.contexts_twice.contains(&context.name) {
        context_names(sig, context, &place, notes, &mut olds, &mut news);
    }
    // Statements put ahead of the body, which the bindings follow.
    let mut front = 0;
    // The original checked these before the handler ran.
    if handler {
        let ctx_ident = format_ident!("{ctx}");
        for (field, argument) in context.bump_args.iter().rev() {
            let param = format_ident!("{argument}");
            let given = sig.inputs.iter().skip(1).any(|input| {
                matches!(input, FnArg::Typed(t) if matches!(t.pat.as_ref(), Pat::Ident(p) if p.ident == param))
            });
            if given {
                front += 1;
                let account = format_ident!("{field}");
                block.stmts.insert(
                    0,
                    parse_quote!(require_eq!(#param, #ctx_ident.bumps.#account, ProgramError::InvalidSeeds);),
                );
                notes.add(&place, format!("the original refused a `{argument}` other than the canonical bump of `{field}`. The handler checks it first, against the bump the bind found"));
            } else {
                notes.add(&place, format!("the original refused a `{argument}` other than the canonical bump of `{field}`. Hopper creates `{field}` at the canonical bump, `ctx.bumps.{field}`: check `{argument}` against it if the handler keeps it"));
            }
        }
    }
    if handler
        && sig
            .generics
            .params
            .iter()
            .all(|p| matches!(p, syn::GenericParam::Lifetime(_)))
    {
        let cleared: BTreeSet<String> = sig
            .generics
            .lifetimes()
            .map(|l| l.lifetime.ident.to_string())
            .collect();
        sig.generics = syn::Generics::default();
        // A type in the body that named one, as `AccountInfo<'info>`
        // does, takes the one the compiler infers.
        if !cleared.is_empty() {
            Unlifetime { cleared: &cleared }.visit_block_mut(block);
        }
    }
    result_type(&mut sig.output);
    // A unit enum argument arrives as its byte, `EnumByte<E>`, and is read
    // once, before anything else runs. A string arrives borrowed from the
    // instruction data, and an absent string is the empty one.
    if handler {
        let mut reads: Vec<Stmt> = Vec::new();
        let count = sig.inputs.len().saturating_sub(1);
        for (at, input) in sig.inputs.iter_mut().skip(1).enumerate() {
            let FnArg::Typed(typed) = input else { continue };
            let Pat::Ident(param) = typed.pat.as_mut() else {
                continue;
            };
            let name = param.ident.to_string();
            if let Some(bound) = array_string(&typed.ty) {
                let shown = show(&typed.ty);
                *typed.ty = parse_quote!(BoundedStr<'_, #bound>);
                notes.add(&place, format!("the argument `{name}: {shown}` became `{}`, read in place from the instruction data after a 2-byte length and refused when longer than its bound. It reads as a `&str`. Clients built from this program's manifest write it", show(&typed.ty)));
                continue;
            }
            if is_string(&typed.ty) {
                *typed.ty = parse_quote!(&str);
                notes.add(&place, format!("the argument `{name}: String` became `&str`, read in place from the instruction data after a 2-byte length. Clients built from this program's manifest write it"));
                continue;
            }
            if is_optional_string(&typed.ty) {
                *typed.ty = parse_quote!(&str);
                let (ident, mutability) = (param.ident.clone(), param.mutability.take());
                reads.push(
                    parse_quote!(let #mutability #ident = (!#ident.is_empty()).then_some(#ident);),
                );
                notes.add(&place, format!("the argument `{name}: Option<String>` became `&str`, where Hopper sends an absent string as the empty one, and the handler reads it back as an `Option`: `Some(\"\")` arrives as `None`"));
                continue;
            }
            if is_byte_vec(&typed.ty) && at + 1 == count {
                *typed.ty = parse_quote!(&[u8]);
                notes.add(&place, format!("the argument `{name}: Vec<u8>` became `&[u8]`, the rest of the instruction data, read in place with no length before it. Clients built from this program's manifest write it. A body that grows or moves the vector needs its own copy"));
                continue;
            }
            if let Some((slice, element, bound)) = bounded_vec(&typed.ty, facts) {
                let shown = show(&typed.ty);
                *typed.ty = slice;
                param.mutability = None;
                let reads_as = if name.starts_with('_') {
                    String::new()
                } else {
                    let ident = param.ident.clone();
                    reads.push(parse_quote!(let #ident = #ident.as_slice();));
                    let wire = if last_ident(&element).is_some_and(|e| e.starts_with("Wire")) {
                        format!(", each element a `{}` read with `.get()`", show(&element))
                    } else {
                        String::new()
                    };
                    format!(". The handler reads it as a slice{wire}")
                };
                notes.add(&place, format!("the argument `{name}: {shown}` became `BoundedSlice<'_, {}, {bound}>`, read in place from the instruction data after a 2-byte count, where Borsh wrote a 4-byte length. {bound} is the most that fit in {LARGEST_INSTRUCTION} bytes, the largest instruction data a program is given, so the bound refuses nothing a caller could send. Clients built from this program's manifest write it{reads_as}. A body that grows or changes the vector needs its own copy", show(&element)));
                continue;
            }
            if last_ident(&typed.ty).as_deref() == Some("Vec") {
                notes.add(&place, format!("the argument `{name}: {}` has no Hopper form: Hopper reads no `Vec` of these. Take a fixed `[T; N]`, a `BoundedSlice<'_, T, N>` of wire values or pod structs, or, as the last argument, `&[u8]`, the rest of the instruction data", show(&typed.ty)));
                continue;
            }
            if argument_struct(&typed.ty, facts).is_some() {
                let ty = typed.ty.as_ref().clone();
                *typed.ty = parse_quote!(&#ty);
                let shown = show(&ty);
                let copied = if name.starts_with('_') {
                    ""
                } else {
                    let (ident, mutability) = (param.ident.clone(), param.mutability.take());
                    reads.push(parse_quote!(let #mutability #ident: #ty = *#ident;));
                    ". The handler reads a copy"
                };
                notes.add(&place, format!("the argument `{name}: {shown}` became `&{shown}`, read in place from the instruction data: the bytes Borsh wrote for it, each field in order{copied}"));
                continue;
            }
            if !is_unit_enum(&typed.ty, facts) {
                continue;
            }
            let ty = typed.ty.as_ref().clone();
            *typed.ty = parse_quote!(EnumByte<#ty>);
            let (ident, mutability) = (param.ident.clone(), param.mutability.take());
            reads.push(parse_quote!(let #mutability #ident = #ident.get()?;));
        }
        front += reads.len();
        for (at, read) in reads.into_iter().enumerate() {
            block.stmts.insert(at, read);
        }
    }
    // The names the body used, bound from the parameters in one step, so
    // two that trade names do not clobber each other.
    match (olds.as_slice(), news.as_slice()) {
        ([], _) => {}
        ([old], [new]) => block.stmts.insert(front, parse_quote!(let #old = #new;)),
        _ => block
            .stmts
            .insert(front, parse_quote!(let (#(#olds),*) = (#(#news),*);)),
    }
    Prepare {
        ctx: ctx.clone(),
        names: BTreeMap::new(),
        data,
    }
    .visit_block_mut(block);
    let mut body = Body::new(
        facts,
        Root::Ctx(ctx.clone()),
        Some(context),
        place.clone(),
        notes,
    )
    .loader_params(sig)
    .layout_params(&mut *sig);
    if handler {
        // The instruction arguments, in order, ahead of any other.
        body.params = sig
            .inputs
            .iter()
            .skip(1)
            .map(|input| match input {
                FnArg::Typed(typed) => match typed.pat.as_ref() {
                    Pat::Ident(ident) => Some(ident.ident.clone()),
                    _ => None,
                },
                FnArg::Receiver(_) => None,
            })
            .collect();
        body.texts = sig
            .inputs
            .iter()
            .skip(1)
            .filter_map(|input| match input {
                FnArg::Typed(typed) => match (typed.pat.as_ref(), typed.ty.as_ref()) {
                    (Pat::Ident(ident), Type::Reference(r))
                        if r.mutability.is_none()
                            && matches!(r.elem.as_ref(), Type::Path(p) if p.qself.is_none() && p.path.is_ident("str")) =>
                    {
                        Some(ident.ident.to_string())
                    }
                    _ => None,
                },
                FnArg::Receiver(_) => None,
            })
            .collect();
    }
    let ran = body.run(block);
    ran.allow(attrs);
    if !handler && reference == Some(false) && ran.writes {
        if let Some(FnArg::Typed(first)) = sig.inputs.first_mut() {
            if let Type::Reference(r) = first.ty.as_mut() {
                r.mutability = Some(Default::default());
                notes.add(&place, format!("takes `&mut {}`: it writes an account through `load_mut()`, which Anchor allowed through `&Context`. Its calls pass `&mut {ctx}`", show(&r.elem)));
            }
        }
    }
    if handler {
        // A context the original never named, `_ctx`, is named now that the
        // handler writes an account first.
        let first = context.names.iter().any(|field| {
            let new = context.created.contains(field) || context.zero.contains(field);
            let dynamic = context
                .held
                .get(field)
                .and_then(|held| facts.states.get(&held.layout))
                .is_some_and(Layout::dynamic);
            context.zero.contains(field) || (new && dynamic)
        });
        let named = ctx.trim_start_matches('_');
        let used = words(&*block);
        let free = !named.is_empty() && !used.contains(named) && !used.contains(&ctx);
        let mut ctx = ctx.clone();
        if first && named != ctx && free {
            if let Some(FnArg::Typed(param)) = sig.inputs.first_mut() {
                if let Pat::Ident(param) = param.pat.as_mut() {
                    param.ident = format_ident!("{named}");
                    ctx = named.to_owned();
                }
            }
        }
        empty_tails(block, context, &ctx, facts, notes, &place);
        zero_headers(block, context, &ctx, facts, notes, &place);
    }
    if !handler && reference.is_none() && mutates(block, &ctx) {
        if let Some(FnArg::Typed(first)) = sig.inputs.first_mut() {
            if let Pat::Ident(param) = first.pat.as_mut() {
                param.mutability = Some(Default::default());
            }
        }
    }
    true
}

/// Hopper creates an account with a tail and leaves the tail unwritten,
/// where the original started every field of a new account empty. The
/// handler writes the empty tail before anything else runs; for one that
/// `init_if_needed` may have found already there, only when its tail was
/// never written, so a tail it cannot read is still refused.
fn empty_tails(
    block: &mut syn::Block,
    context: &Context,
    ctx: &str,
    facts: &Facts,
    notes: &mut Notes,
    place: &str,
) {
    let ctx = format_ident!("{ctx}");
    let mut writes: Vec<Stmt> = Vec::new();
    for field in &context.names {
        let new = context.created.contains(field) || context.zero.contains(field);
        let Some(held) = context.held.get(field).filter(|_| new) else {
            continue;
        };
        if !facts.states.get(&held.layout).is_some_and(Layout::dynamic) {
            continue;
        }
        let (account, path) = (format_ident!("{field}"), unplaced(&held.path));
        if context.if_needed.contains(field) {
            writes.push(parse_quote! {
                if #path::tail_len(&#ctx.accounts.#account.as_account().try_borrow()?)? == 0 {
                    #ctx.accounts.#account.tail_write(&Default::default())?;
                }
            });
            notes.add(place, format!("`{field}` may be new, and Hopper creates an account with its tail unwritten. The handler first writes the empty tail when none was written, as the original started a new account empty"));
        } else if context.zero.contains(field) {
            writes.push(parse_quote!(#ctx.accounts.#account.tail_write(&Default::default())?;));
            notes.add(place, format!("`{field}` arrives zeroed, its tail unwritten. The handler writes the empty tail after the header, as the original started a new account empty"));
        } else {
            writes.push(parse_quote!(#ctx.accounts.#account.tail_write(&Default::default())?;));
            notes.add(place, format!("Hopper creates `{field}` with its tail unwritten. The handler first writes the empty tail, as the original started a new account empty"));
        }
        notes.tails.insert(held.layout.clone());
    }
    for (at, write) in writes.into_iter().enumerate() {
        block.stmts.insert(at, write);
    }
}

/// Anchor checked that a `zero` account arrived zeroed and wrote its
/// discriminator when the handler returned, whether or not the handler
/// loaded it. Hopper's bind makes the same check and leaves the header to
/// the handler, which writes it before anything else runs.
fn zero_headers(
    block: &mut syn::Block,
    context: &Context,
    ctx: &str,
    facts: &Facts,
    notes: &mut Notes,
    place: &str,
) {
    let ctx = format_ident!("{ctx}");
    let mut writes: Vec<Stmt> = Vec::new();
    for field in &context.names {
        let Some(held) = context
            .held
            .get(field)
            .filter(|_| context.zero.contains(field))
        else {
            continue;
        };
        let account = format_ident!("{field}");
        let path = unplaced(&held.path);
        writes.push(parse_quote!(#ctx.accounts.#account.init_layout::<#path>()?;));
        let size = if facts.states.get(&held.layout).is_some_and(Layout::dynamic) {
            format!(
                "`{}::ALLOC_SPACE` bytes: the header, the fields and room for the tail",
                show(&held.path)
            )
        } else {
            format!(
                "`{}::LEN` bytes, the header and the fields",
                show(&held.path)
            )
        };
        notes.add(place, format!("`{field}` arrives zeroed (`zero`). Hopper's bind checks that, and the handler first writes the account's 16-byte header, where Anchor wrote its discriminator when the handler returned. The caller creates the account with {size}, where Anchor's client counted an 8-byte discriminator"));
    }
    for (at, write) in writes.into_iter().enumerate() {
        block.stmts.insert(at, write);
    }
}

// ---------------------------------------------------------------------
// Items

fn framework(name: &str) -> bool {
    matches!(name, "anchor_lang" | "anchor_spl") || name.starts_with("quasar_")
}

/// Drops the parts of a `use` that name the framework being left. Whether
/// anything is left.
fn keep_use(tree: &mut UseTree) -> bool {
    match tree {
        UseTree::Path(p) => !framework(&p.ident.to_string()),
        UseTree::Name(n) => !framework(&n.ident.to_string()),
        UseTree::Rename(r) => !framework(&r.ident.to_string()),
        UseTree::Glob(_) => true,
        UseTree::Group(g) => {
            let items = std::mem::take(&mut g.items);
            g.items = items
                .into_iter()
                .filter_map(|mut tree| keep_use(&mut tree).then_some(tree))
                .collect();
            !g.items.is_empty()
        }
    }
}

fn imports_prelude(items: &[Item]) -> bool {
    items
        .iter()
        .any(|item| matches!(item, Item::Use(u) if text(&u.tree).starts_with("hopper::prelude")))
}

/// Names `hopper::prelude` exports that a port reads. The std names it
/// also exports, `String`, `Vec` and `Result`, are left out: a file that
/// reads only those does not need the prelude.
const PRELUDE: &[&str] = &[
    "Account",
    "AccountChoice",
    "AccountFields",
    "AccountGroup",
    "AccountView",
    "Accounts",
    "Address",
    "AssociatedTokenId",
    "BoundedSlice",
    "BoundedStr",
    "Clock",
    "Context",
    "Ctx",
    "EnumByte",
    "ExternalAccount",
    "HopperString",
    "HopperVec",
    "InTurn",
    "InitAccount",
    "Interface",
    "InterfaceAccount",
    "InterfaceMint",
    "InterfaceTokenAccount",
    "List",
    "Memo",
    "OneOf",
    "OptionByte",
    "Pod",
    "Program",
    "ProgramError",
    "ProgramId",
    "ProgramResult",
    "Pubkey",
    "Rent",
    "Rest",
    "Signer",
    "State",
    "StateMut",
    "System",
    "SystemAccount",
    "SystemId",
    "TailBytes",
    "TailCodec",
    "TailElement",
    "TailStr",
    "Text",
    "Token2022Id",
    "TokenId",
    "TokenProgramKind",
    "TokenPrograms",
    "UncheckedAccount",
    "UnitEnum",
    "WireBool",
    "WireI128",
    "WireI16",
    "WireI32",
    "WireI64",
    "WireU128",
    "WireU16",
    "WireU32",
    "WireU64",
    "Zeroable",
    "ATA_PROGRAM_ID",
    "SYSTEM_PROGRAM_ID",
    "TOKEN_PROGRAM_ID",
    "TOKEN_2022_PROGRAM_ID",
    "transfer_lamports",
    "account",
    "accounts",
    "args",
    "error_code",
    "event",
    "program",
    "instruction",
    "msg",
    "require",
    "require_eq",
    "require_gt",
    "require_gte",
    "require_keys_eq",
    "require_keys_neq",
    "require_lt",
    "require_lte",
    "require_neq",
    "err",
    "declare_id",
    "address",
    "cpi",
    "crypto",
    "events",
    "memo",
    "pda",
    "return_data",
    "system",
    "sysvar",
    "token",
    "token_2022",
    "associated_token",
];

/// The names the code of `items` resolves, outside their `use` items: the
/// first segment of each path, and the names in macro and attribute
/// arguments, which are tokens. A field or method of the same name is not
/// one.
fn resolved_names(items: &[Item]) -> BTreeSet<String> {
    struct Heads(BTreeSet<String>);
    impl<'ast> Visit<'ast> for Heads {
        fn visit_item_use(&mut self, _: &'ast syn::ItemUse) {}

        fn visit_path(&mut self, path: &'ast syn::Path) {
            if path.leading_colon.is_none() {
                if let Some(first) = path.segments.first() {
                    self.0.insert(first.ident.to_string());
                }
            }
            visit::visit_path(self, path);
        }

        fn visit_macro(&mut self, mac: &'ast syn::Macro) {
            self.0.extend(words(&mac.tokens));
            visit::visit_macro(self, mac);
        }

        fn visit_meta_list(&mut self, list: &'ast syn::MetaList) {
            self.0.extend(words(&list.tokens));
            visit::visit_meta_list(self, list);
        }

        fn visit_meta_name_value(&mut self, value: &'ast syn::MetaNameValue) {
            self.0.extend(words(&value.value));
            visit::visit_meta_name_value(self, value);
        }
    }
    let mut heads = Heads(BTreeSet::new());
    for item in items {
        heads.visit_item(item);
    }
    heads.0
}

/// Whether the code of `items` reads a name `hopper::prelude` exports.
fn needs_prelude(items: &[Item]) -> bool {
    let names = resolved_names(items);
    PRELUDE.iter().any(|name| names.contains(*name))
}

/// Drops the names a private `use` imports that the original read and the
/// port no longer does: a call rewritten to Hopper's form leaves its import
/// behind. An import the original never read by name, such as a trait for
/// its methods, stays. Whether anything is left.
fn keep_read(tree: &mut UseTree, original: &BTreeSet<String>, now: &BTreeSet<String>) -> bool {
    let unread = |name: String| name != "self" && original.contains(&name) && !now.contains(&name);
    match tree {
        UseTree::Path(p) => keep_read(&mut p.tree, original, now),
        UseTree::Name(n) => !unread(n.ident.to_string()),
        UseTree::Rename(r) => !unread(r.rename.to_string()),
        UseTree::Glob(_) => true,
        UseTree::Group(g) => {
            let items = std::mem::take(&mut g.items);
            g.items = items
                .into_iter()
                .filter_map(|mut tree| keep_read(&mut tree, original, now).then_some(tree))
                .collect();
            !g.items.is_empty()
        }
    }
}

/// `keep_read` for every private `use` of `items` and of the modules they
/// hold.
fn tidy_uses(items: &mut Vec<Item>, original: &BTreeSet<String>) {
    let now = resolved_names(items);
    items.retain_mut(|item| match item {
        Item::Use(u) if matches!(u.vis, syn::Visibility::Inherited) => {
            keep_read(&mut u.tree, original, &now)
        }
        _ => true,
    });
    for item in items.iter_mut() {
        if let Item::Mod(m) = item {
            if let Some((_, inner)) = &mut m.content {
                tidy_uses(inner, original);
            }
        }
    }
}

/// Returns whether a framework import was removed here.
fn items(items: &mut Vec<Item>, facts: &Facts, notes: &mut Notes, handlers: &mut usize) -> bool {
    let mut removed = false;
    items.retain_mut(|item| match item {
        Item::Use(u) => {
            let before = text(&u.tree);
            let keep = keep_use(&mut u.tree);
            removed |= !keep || text(&u.tree) != before;
            keep
        }
        // Each `.into()` that called one is written out as the call it
        // made.
        Item::Impl(i) if !facts.quasar => match cpi_from_impl(i, facts) {
            Some(((context, accounts), _)) => {
                notes.add(&context, format!("`impl From<&mut {context}> for CpiContext<.., {accounts}>` is dropped: each `.into()` that used it is written out as the Hopper call it made"));
                false
            }
            None => true,
        },
        _ => true,
    });
    // An impl whose items all moved or were dropped goes too.
    let filled: Vec<bool> = items
        .iter()
        .map(|item| matches!(item, Item::Impl(i) if !i.items.is_empty()))
        .collect();
    let mut follows = Vec::new();
    for item in items.iter_mut() {
        match item {
            Item::Mod(m) if has_attr(&m.attrs, "program") => program(m, facts, notes, handlers),
            Item::Mod(m) => {
                if let Some((_, inner)) = &mut m.content {
                    if self::items(inner, facts, notes, handlers)
                        && !imports_prelude(inner)
                        && needs_prelude(inner)
                    {
                        inner.insert(
                            0,
                            parse_quote!(
                                use hopper::prelude::*;
                            ),
                        );
                    }
                }
            }
            Item::Fn(f) => {
                let place = f.sig.ident.to_string();
                if !context_fn(&mut f.attrs, &mut f.sig, &mut f.block, facts, notes, false) {
                    Body::new(facts, Root::Free, None, place, notes)
                        .loader_params(&mut f.sig)
                        .layout_params(&mut f.sig)
                        .run(&mut f.block)
                        .allow(&mut f.attrs);
                }
            }
            Item::Impl(i) => impl_block(i, facts, notes),
            other => follows.extend(declared_item(other, facts, notes)),
        }
    }
    let mut at = 0;
    items.retain(|item| {
        let emptied =
            filled[at] && matches!(item, Item::Impl(i) if i.trait_.is_none() && i.items.is_empty());
        at += 1;
        !emptied
    });
    place_after(items, follows);
    removed
}

/// A struct, an enum, a constant or a macro, in any module, the
/// `#[program]` module included.
/// An item that goes after the struct it belongs to is returned, with the
/// struct's name.
fn declared_item(item: &mut Item, facts: &Facts, notes: &mut Notes) -> Vec<(String, Item)> {
    match item {
        Item::Struct(s) if derives(&s.attrs, "Accounts") => context(s, facts, notes),
        Item::Struct(s) if has_attr(&s.attrs, "account") => state(s, facts, notes),
        Item::Struct(s) if has_attr(&s.attrs, "event") => {
            return event(s, facts, notes)
                .into_iter()
                .map(|follow| (s.ident.to_string(), follow))
                .collect();
        }
        // Their fields became arguments and seeds. The structs stay, as
        // plain structs, so the paths that import them still resolve.
        Item::Struct(s) if derives(&s.attrs, "InstructionData") || derives(&s.attrs, "Seeds") => {
            strip_derives(&mut s.attrs, &["InstructionData", "Seeds"]);
            s.attrs.retain(|a| !a.path().is_ident("seeds"));
            // A bounded string field takes the type its argument
            // became, so the struct still names a type that exists.
            let lifetime = s
                .generics
                .lifetimes()
                .next()
                .map(|l| l.lifetime.clone())
                .unwrap_or_else(|| parse_quote!('a));
            let mut borrowed = false;
            for field in &mut s.fields {
                if let Some(bound) = array_string(&field.ty) {
                    field.ty = parse_quote!(BoundedStr<#lifetime, #bound>);
                    borrowed = true;
                }
            }
            if borrowed && s.generics.lifetimes().next().is_none() {
                s.generics.params.insert(0, parse_quote!(#lifetime));
            }
        }
        Item::Struct(s) if has_attr(&s.attrs, "zero_copy") => {
            if facts.pods.contains_key(&s.ident.to_string()) {
                pod_struct(s, facts, notes);
            } else {
                s.attrs.retain(|a| last_segment(a) != "zero_copy");
                notes.add(&s.ident.to_string(), "a generic `#[zero_copy]` struct is left as a plain struct. Write it as a `#[hopper::pod]` struct with wire fields: see docs/BOUNDED_FIELDS.md");
            }
        }
        Item::Enum(e) if e.attrs.iter().any(error_attr) => errors(e, notes),
        Item::Enum(e) if facts.unit_enums.contains(&e.ident.to_string()) => unit_enum(e, notes),
        // Hopper reads arguments in place, without Borsh.
        Item::Enum(e) if serialized(&e.attrs) => {
            strip_derives(&mut e.attrs, SERIALIZED);
            notes.add(&e.ident.to_string(), "Anchor serialized this enum with Borsh, and it carries data or written discriminants, which Hopper's one-byte `#[hopper::unit_enum]` does not. The derives are dropped: an argument of this type needs its bytes read by hand, from a `&[u8]` argument. See docs/BORROWED_ARGUMENTS.md");
        }
        Item::Struct(s) if serialized(&s.attrs) => {
            let name = s.ident.to_string();
            if facts.borsh_pods.contains(&name) {
                notes.add(&name, "Anchor serialized this struct with Borsh, which writes each field's bytes in order, with no length and no padding: the bytes a `#[hopper::pod]` struct of wire fields holds");
                pod_struct(s, facts, notes);
            } else {
                let why = unfixed(s, facts);
                strip_derives(&mut s.attrs, SERIALIZED);
                notes.add(&name, why);
            }
        }
        Item::Const(c) if has_attr(&c.attrs, "constant") => {
            for attr in &mut c.attrs {
                if last_segment(attr) == "constant" {
                    *attr = parse_quote!(#[hopper::constant]);
                }
            }
        }
        Item::Macro(m)
            if m.mac
                .path
                .segments
                .last()
                .is_some_and(|s| s.ident == "declare_id") =>
        {
            m.mac.path = parse_quote!(hopper::declare_id);
        }
        _ => {}
    }
    Vec::new()
}

/// The bytes a `Vec<u8>` was built from, borrowed: `vec![..]` as an array,
/// a copy as what it copied. None for any other value.
fn borrowed_bytes(value: &Expr) -> Option<Expr> {
    match unparen(value) {
        Expr::Macro(mac) if mac.mac.path.is_ident("vec") => {
            let tokens = &mac.mac.tokens;
            let array = syn::parse2::<Expr>(quote!([#tokens])).ok()?;
            Some(parse_quote!(&#array))
        }
        Expr::MethodCall(call)
            if call.args.is_empty()
                && matches!(
                    call.method.to_string().as_str(),
                    "to_vec" | "to_owned" | "into" | "clone"
                ) =>
        {
            let source = &call.receiver;
            Some(parse_quote!(&#source[..]))
        }
        source @ (Expr::Path(_) | Expr::Field(_)) => Some(parse_quote!(&#source[..])),
        _ => None,
    }
}

/// Puts each item after the struct of the name it came with, or last when
/// no struct of that name is there.
fn place_after(items: &mut Vec<Item>, follows: Vec<(String, Item)>) {
    for (name, follow) in follows {
        let at = items
            .iter()
            .position(|item| matches!(item, Item::Struct(s) if s.ident == name))
            .map_or(items.len(), |at| at + 1);
        items.insert(at, follow);
    }
}

/// Why a struct Anchor serialized stays a plain struct.
fn unfixed(s: &ItemStruct, facts: &Facts) -> String {
    let why = if !s.generics.params.is_empty() {
        "it is generic, and a `#[hopper::pod]` struct cannot be".to_owned()
    } else if !matches!(&s.fields, Fields::Named(named) if !named.named.is_empty()) {
        "a `#[hopper::pod]` struct has named fields, at least one".to_owned()
    } else {
        let open: Vec<String> = s
            .fields
            .iter()
            .filter(|f| shape(&f.ty, &facts.pods) == Kind::Other)
            .map(|f| {
                let field = f
                    .ident
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_default();
                format!("`{field}: {}`", show(&f.ty))
            })
            .collect();
        if open.is_empty() || facts.borsh_twice.contains(&s.ident.to_string()) {
            "another type of this name is declared too, and the translator could not tell which one each use names".to_owned()
        } else {
            let is = if open.len() == 1 { "is" } else { "are" };
            format!(
                "{} {is} not a type a `#[hopper::pod]` struct holds",
                joined(&open)
            )
        }
    };
    format!("Anchor serialized this struct with Borsh. The derives are dropped and it stays a plain struct: {why}. So a layout cannot hold it in place and a handler cannot take it as an argument. A struct of integers, `bool`, addresses, byte arrays and other such structs becomes a `#[hopper::pod]` struct, which both can. See docs/BORROWED_ARGUMENTS.md")
}

fn program(m: &mut syn::ItemMod, facts: &Facts, notes: &mut Notes, handlers: &mut usize) {
    m.vis = syn::Visibility::Inherited;
    let Some((_, inner)) = &mut m.content else {
        return;
    };
    inner.retain_mut(|item| match item {
        Item::Use(u) => keep_use(&mut u.tree),
        _ => true,
    });
    // Anchor makes every `pub fn` an instruction. Quasar makes only the
    // ones it numbers, as Hopper does.
    let handler = |f: &syn::ItemFn| {
        matches!(f.vis, syn::Visibility::Public(_))
            && (!facts.quasar || has_attr(&f.attrs, "instruction"))
    };
    // The numbers the original wrote, kept, so the positional ones go
    // around them.
    let mut written: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut handler_names = BTreeSet::new();
    for item in inner.iter_mut() {
        let Item::Fn(f) = item else { continue };
        if !handler(f) {
            continue;
        }
        let place = f.sig.ident.to_string();
        handler_names.insert(place.clone());
        let Some(at) = f
            .attrs
            .iter()
            .position(|a| a.path().is_ident("instruction"))
        else {
            continue;
        };
        let attr = f.attrs.remove(at);
        match instruction_tag(&attr) {
            Some(bytes) => {
                written.insert(place, bytes);
            }
            None => notes.add(&place, format!("`{}` is not a discriminator Hopper reads (`N`, or up to eight literal bytes), so the handler takes a number of its own", show(&attr.meta))),
        }
    }
    let taken: BTreeSet<u8> = written
        .values()
        .filter_map(|b| b.first().copied())
        .collect();
    let mut next: u16 = 0;
    let mut follows = Vec::new();
    for item in inner.iter_mut() {
        let f = match item {
            Item::Fn(f) => f,
            // A struct or an enum declared among the handlers.
            other => {
                follows.extend(declared_item(other, facts, notes));
                continue;
            }
        };
        let place = f.sig.ident.to_string();
        let is_handler = handler_names.contains(&place);
        if context_fn(
            &mut f.attrs,
            &mut f.sig,
            &mut f.block,
            facts,
            notes,
            is_handler,
        ) {
            if !is_handler {
                continue;
            }
            *handlers += 1;
            let bytes = match written.get(&place) {
                Some(bytes) => bytes.clone(),
                None => {
                    while next <= u8::MAX as u16 && taken.contains(&(next as u8)) {
                        next += 1;
                    }
                    let Ok(tag) = u8::try_from(next) else {
                        notes.add(&place, "has no free one-byte number left. Give it `#[instruction(discriminator = [..])]`");
                        continue;
                    };
                    next += 1;
                    vec![tag]
                }
            };
            // A context that borrows an argument is bound with the count
            // stated: Hopper infers it only for arguments it can name, and
            // only for a handler of at most `INFERRED_ARGS` values.
            let values = f.sig.inputs.len().saturating_sub(1);
            let context = f
                .sig
                .inputs
                .first()
                .and_then(|input| match input {
                    FnArg::Typed(t) => type_args(&t.ty).first().and_then(|ty| last_ident(ty)),
                    FnArg::Receiver(_) => None,
                })
                .filter(|name| {
                    let twice = facts.contexts_twice.contains(name);
                    if twice {
                        notes.add(&place, format!("`{name}` is declared more than once, so the translator could not tell which one this handler binds, and stated no `ctx_args`. A context that declares arguments needs `ctx_args = N`, N its count, when one of them is borrowed or the handler takes more than {INFERRED_ARGS}"));
                    }
                    !twice
                })
                .and_then(|name| facts.contexts.get(&name));
            let stated = context
                .filter(|context| context.args > 0 && (context.borrowed || values > INFERRED_ARGS))
                .map(|context| {
                    let count = proc_macro2::Literal::usize_unsuffixed(context.args);
                    quote!(, ctx_args = #count)
                });
            f.attrs.push(match bytes.as_slice() {
                [tag] => {
                    let tag = proc_macro2::Literal::u8_unsuffixed(*tag);
                    parse_quote!(#[instruction(#tag #stated)])
                }
                _ => {
                    let bytes = bytes
                        .iter()
                        .map(|b| proc_macro2::Literal::u8_unsuffixed(*b));
                    parse_quote!(#[instruction(discriminator = [#(#bytes),*] #stated)])
                }
            });
        } else {
            Body::new(facts, Root::Free, None, place, notes)
                .loader_params(&mut f.sig)
                .layout_params(&mut f.sig)
                .run(&mut f.block)
                .allow(&mut f.attrs);
        }
    }
    place_after(inner, follows);
}

/// An instruction number the original wrote, as bytes: Quasar's `N` or
/// `[a, b]`, Anchor's `discriminator = ..`. None for a form Hopper cannot
/// read: Hopper takes one to eight literal bytes.
fn instruction_tag(attr: &Attribute) -> Option<Vec<u8>> {
    let tokens = attr.meta.require_list().ok()?.tokens.clone();
    let expr = match assigned(&tokens) {
        Some((key, value)) if key == "discriminator" => syn::parse2::<Expr>(value).ok()?,
        Some(_) => return None,
        None => syn::parse2::<Expr>(tokens).ok()?,
    };
    let bytes = match peeled(&expr) {
        Expr::Lit(syn::ExprLit {
            lit: syn::Lit::Int(int),
            ..
        }) => vec![int.base10_parse::<u8>().ok()?],
        Expr::Lit(syn::ExprLit {
            lit: syn::Lit::ByteStr(bytes),
            ..
        }) => bytes.value(),
        Expr::Array(array) => array
            .elems
            .iter()
            .map(|e| match e {
                Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Int(int),
                    ..
                }) => int.base10_parse::<u8>().ok(),
                _ => None,
            })
            .collect::<Option<Vec<u8>>>()?,
        _ => return None,
    };
    (1..=8).contains(&bytes.len()).then_some(bytes)
}

fn impl_block(i: &mut ItemImpl, facts: &Facts, notes: &mut Notes) {
    let Some(name) = last_ident(&i.self_ty) else {
        return;
    };
    if let Some((_, path, _)) = &i.trait_ {
        if path
            .segments
            .first()
            .is_some_and(|s| framework(&s.ident.to_string()))
        {
            notes.add(
                &name,
                format!(
                    "`impl {} for {name}` is left as written: the trait is the framework's",
                    show(path)
                ),
            );
            return;
        }
        // A trait of the crate's own or of the standard library: its
        // methods read the wire fields of a layout or a pod struct, `self`
        // or a parameter, as an inherent impl's do.
        let held = facts.pods.contains_key(&name)
            || (facts.states.contains_key(&name) && !facts.twice.contains(&name));
        let shown = show(path);
        for item in &mut i.items {
            if let ImplItem::Fn(f) = item {
                let place = format!("<{name} as {shown}>::{}", f.sig.ident);
                let root = if held {
                    Root::Layout(name.clone())
                } else {
                    Root::Free
                };
                Body::new(facts, root, None, place, notes)
                    .layout_params(&mut f.sig)
                    .run(&mut f.block)
                    .allow(&mut f.attrs);
            }
        }
        return;
    }
    if let Some(context) = facts.contexts.get(&name) {
        context_impl(i, &name, context, facts, notes);
        return;
    }
    let layout = facts.states.contains_key(&name) && !facts.twice.contains(&name);
    // A size constant named as one `#[account]` generates goes, and its
    // uses read Hopper's.
    if layout {
        i.items.retain(|item| {
            let ImplItem::Const(c) = item else { return true };
            let constant = c.ident.to_string();
            if !GENERATED.contains(&constant.as_str()) {
                return true;
            }
            let Some(whole) = counted_size(facts, &name, &constant) else {
                return true;
            };
            let what = if whole {
                format!("it was the account's size, the fields and Anchor's 8-byte discriminator. Its uses read Hopper's `{name}::LEN`, the account's size with Hopper's 16-byte header")
            } else {
                format!("it was the size of the fields, Hopper's `{name}::BODY_SIZE`. A use of it alone reads that, and a use that adds Anchor's 8-byte discriminator reads Hopper's `{name}::LEN`, the account's size with its 16-byte header")
            };
            notes.add(&format!("{name}::{constant}"), format!("is dropped: {what}"));
            false
        });
    }
    for item in &mut i.items {
        let generated = match item {
            ImplItem::Fn(f) => Some(f.sig.ident.to_string()),
            ImplItem::Const(c) => Some(c.ident.to_string()),
            _ => None,
        };
        if layout {
            if let Some(generated) = generated.filter(|g| GENERATED.contains(&g.as_str())) {
                notes.add(&format!("{name}::{generated}"), format!("collides with the `{generated}` Hopper's `#[account]` generates. Rename yours and its uses: Hopper's sizes count a 16-byte header"));
            }
        }
        if let ImplItem::Fn(f) = item {
            let place = format!("{name}::{}", f.sig.ident);
            let root = if layout || facts.pods.contains_key(&name) {
                Root::Layout(name.clone())
            } else {
                Root::Free
            };
            Body::new(facts, root, None, place, notes)
                .loader_params(&mut f.sig)
                .layout_params(&mut f.sig)
                .run(&mut f.block)
                .allow(&mut f.attrs);
        }
    }
}

/// The note on a method that writes through a load and took `&self`.
const WRITES_THROUGH_SELF: &str = "takes `&mut self`: it writes an account through `load_mut()`, which Anchor allowed through `&self`. A call through `ctx.accounts` works as before";

/// `&self` becomes `&mut self`. False when the receiver was not `&self`.
fn mutable_receiver(sig: &mut syn::Signature) -> bool {
    match sig.inputs.first_mut() {
        Some(FnArg::Receiver(receiver))
            if receiver.reference.is_some() && receiver.mutability.is_none() =>
        {
            receiver.mutability = Some(Default::default());
            if let Type::Reference(r) = receiver.ty.as_mut() {
                r.mutability = Some(Default::default());
            }
            true
        }
        _ => false,
    }
}

/// A context's own impl. Its methods read the accounts as fields. When
/// one signs as an account or reads a bump, they all move to the bound
/// context, where `sign_as_<account>` and the bumps are.
fn context_impl(i: &mut ItemImpl, name: &str, context: &Context, facts: &Facts, notes: &mut Notes) {
    let key = |f: &syn::ImplItemFn| (name.to_owned(), f.sig.ident.to_string());
    // Helpers that built a `CpiContext` are written out where they are
    // called.
    let helpers: Vec<String> = i
        .items
        .iter()
        .filter_map(|item| match item {
            ImplItem::Fn(f) if facts.cpi_helpers.contains_key(&key(f)) => {
                Some(format!("`{}`", f.sig.ident))
            }
            _ => None,
        })
        .collect();
    if !helpers.is_empty() {
        i.items.retain(
            |item| !matches!(item, ImplItem::Fn(f) if facts.cpi_helpers.contains_key(&key(f))),
        );
        notes.add(name, format!("{} built a `CpiContext`, and each call to it is written out as the Hopper call it made", helpers.join(", ")));
    }
    let moved = i
        .items
        .iter()
        .any(|item| matches!(item, ImplItem::Fn(f) if facts.bound.contains_key(&key(f))));
    if moved {
        let bound = bound_type(&i.self_ty);
        *i.self_ty = bound;
        i.generics = syn::Generics::default();
        notes.add(name, format!("its methods moved to `{name}Ctx`, the bound context, which signs as its accounts and holds the bumps. Call them as `ctx.method(..)`"));
    } else if i.generics.lifetimes().next().is_none() && !context.empty {
        // Hopper's contexts take a lifetime. Quasar's take none.
        i.generics = parse_quote!(<'info>);
        if let Type::Path(p) = i.self_ty.as_mut() {
            if let Some(last) = p.path.segments.last_mut() {
                last.arguments = PathArguments::AngleBracketed(parse_quote!(<'info>));
            }
        }
    }
    for item in &mut i.items {
        let ImplItem::Fn(f) = item else { continue };
        // A function given the context, as an `#[access_control]` check
        // is, takes the bound context.
        if !matches!(f.sig.inputs.first(), Some(FnArg::Receiver(_)))
            && context_fn(&mut f.attrs, &mut f.sig, &mut f.block, facts, notes, false)
        {
            continue;
        }
        result_type(&mut f.sig.output);
        let place = format!("{name}::{}", f.sig.ident);
        if !moved {
            let ran = Body::new(facts, Root::Accounts, Some(context), place.clone(), notes)
                .loader_params(&mut f.sig)
                .layout_params(&mut f.sig)
                .run(&mut f.block);
            if ran.writes && mutable_receiver(&mut f.sig) {
                notes.add(&place, WRITES_THROUGH_SELF);
            }
            ran.allow(&mut f.attrs);
            continue;
        }
        // The bumps it took are the bound context's.
        let mut bumps = None;
        if let Some(Some(at)) = facts.bound.get(&key(f)).copied() {
            let mut index = 0;
            for input in std::mem::take(&mut f.sig.inputs) {
                if let FnArg::Typed(typed) = &input {
                    index += 1;
                    if index - 1 == at {
                        if let Pat::Ident(ident) = typed.pat.as_ref() {
                            let by_ref = matches!(typed.ty.as_ref(), Type::Reference(_));
                            bumps = Some((ident.ident.to_string(), by_ref));
                        }
                        continue;
                    }
                }
                f.sig.inputs.push(input);
            }
        }
        SelfFields {
            names: &context.names,
            bumps,
        }
        .visit_block_mut(&mut f.block);
        let ran = Body::new(
            facts,
            Root::Ctx("self".to_owned()),
            Some(context),
            place,
            notes,
        )
        .loader_params(&mut f.sig)
        .layout_params(&mut f.sig)
        .run(&mut f.block);
        if ran.lends {
            mutable_receiver(&mut f.sig);
        } else if ran.writes && mutable_receiver(&mut f.sig) {
            notes.add(&key(f).1, WRITES_THROUGH_SELF);
        }
        ran.allow(&mut f.attrs);
    }
}

/// In a method that moved to the bound context, `self.<field>` is
/// `self.accounts.<field>`, and the bumps it took are `self.bumps`.
struct SelfFields<'a> {
    names: &'a [String],
    /// The bumps parameter's name, and whether it was a reference.
    bumps: Option<(String, bool)>,
}

impl VisitMut for SelfFields<'_> {
    fn visit_expr_mut(&mut self, expr: &mut Expr) {
        match expr {
            Expr::Field(field) => {
                if let (Expr::Path(p), Member::Named(member)) = (field.base.as_ref(), &field.member)
                {
                    if p.path.is_ident("self") && self.names.contains(&member.to_string()) {
                        let member = member.clone();
                        *expr = parse_quote!(self.accounts.#member);
                        return;
                    }
                    if self
                        .bumps
                        .as_ref()
                        .is_some_and(|(bumps, _)| p.path.is_ident(bumps.as_str()))
                    {
                        let member = member.clone();
                        *expr = parse_quote!(self.bumps.#member);
                        return;
                    }
                }
            }
            Expr::Path(p) => {
                if let Some((bumps, by_ref)) = &self.bumps {
                    if p.path.is_ident(bumps.as_str()) {
                        *expr = if *by_ref {
                            parse_quote!(&self.bumps)
                        } else {
                            parse_quote!(self.bumps)
                        };
                        return;
                    }
                }
            }
            _ => {}
        }
        visit_mut::visit_expr_mut(self, expr);
    }

    fn visit_macro_mut(&mut self, mac: &mut syn::Macro) {
        if let Ok(mut args) = mac.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated) {
            for arg in &mut args {
                self.visit_expr_mut(arg);
            }
            mac.tokens = args.to_token_stream();
        }
    }
}

fn discriminator(value: &TokenStream, place: &str, notes: &mut Notes) -> Option<TokenStream> {
    let expr = syn::parse2::<Expr>(value.clone()).ok()?;
    let number = match &expr {
        Expr::Lit(syn::ExprLit {
            lit: syn::Lit::Int(int),
            ..
        }) => int.base10_parse::<u8>().ok(),
        Expr::Array(array) if array.elems.len() == 1 => match &array.elems[0] {
            Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Int(int),
                ..
            }) => int.base10_parse::<u8>().ok(),
            _ => None,
        },
        _ => None,
    };
    match number {
        Some(0x5D) => {
            notes.add(place, "discriminator 0x5D is reserved by Hopper for layouts that store their seeds, so Hopper picks one");
            None
        }
        Some(number) => {
            let number = proc_macro2::Literal::u8_unsuffixed(number);
            Some(quote!(#number))
        }
        None => {
            notes.add(place, format!("discriminator `{}` is not one byte, so Hopper picks one. A Hopper discriminator is one byte: `#[account(discriminator = N)]`", show(value)));
            None
        }
    }
}

fn state(s: &mut ItemStruct, facts: &Facts, notes: &mut Notes) {
    let name = s.ident.to_string();
    if facts
        .states
        .get(&name)
        .is_some_and(|layout| layout.owner.is_some())
    {
        s.attrs
            .retain(|a| last_segment(a) != "account" && !a.path().is_ident("seeds"));
        notes.add(&name, "is another program's account (`owner = ..`). It is left as a plain struct: read it with an overlay, see docs/EXTERNAL_ACCOUNTS.md");
        return;
    }
    let args: Vec<Arg> = s
        .attrs
        .iter()
        .filter(|a| last_segment(a) == "account")
        .flat_map(account_args)
        .collect();
    let mut number = None;
    for arg in &args {
        match arg.key.as_str() {
            "discriminator" => number = discriminator(&arg.value, &name, notes),
            "zero_copy" => {}
            other => notes.add(
                &name,
                format!("`{other}` on the layout is not carried over"),
            ),
        }
    }
    let dropped: Vec<String> = derived(&s.attrs)
        .into_iter()
        .filter(|d| {
            !matches!(
                d.as_str(),
                "AnchorSerialize"
                    | "AnchorDeserialize"
                    | "BorshSerialize"
                    | "BorshDeserialize"
                    | "InitSpace"
                    | "Clone"
                    | "Copy"
            )
        })
        .collect();
    if !dropped.is_empty() {
        notes.add(&name, format!("`#[derive({})]` is not carried over: Hopper's `#[account]` lowers the fields to wire types and derives what the layout needs", dropped.join(", ")));
    }
    s.attrs.retain(|a| {
        last_segment(a) != "account"
            && !a.path().is_ident("derive")
            && !a.path().is_ident("seeds")
            && !a.path().is_ident("repr")
    });
    s.attrs.push(match number {
        Some(number) => parse_quote!(#[account(discriminator = #number)]),
        None => parse_quote!(#[account]),
    });
    // After `#[account]`, which lowers the fields and gives the struct
    // `#[repr(C)]`.
    let ident = s.ident.clone();
    if argument_struct(&parse_quote!(#ident), facts).is_some() {
        s.attrs.push(parse_quote!(#[hopper::args]));
        notes.add(&name, "is an instruction argument too: `#[hopper::args]` reads its fields in place from the instruction data, the bytes Borsh wrote for them, in order, with no header");
    }
    let bump = facts.states.get(&name).and_then(|l| l.bump.clone());
    let dynamic = facts.states.get(&name).filter(|l| l.dynamic());
    if s.fields.is_empty() {
        // Anchor's account of no fields is its discriminator alone.
        s.fields = Fields::Named(parse_quote!({ pub reserved: u8 }));
        s.semi_token = None;
        notes.add(&name, "has no fields, and a Hopper layout needs one: the port gave it `pub reserved: u8`, a byte the program never reads. The account is Hopper's 16-byte header and that byte");
    }
    for field in &mut s.fields {
        let id = field
            .ident
            .as_ref()
            .map(ToString::to_string)
            .unwrap_or_default();
        let bound = field
            .attrs
            .iter()
            .find(|a| a.path().is_ident("max_len"))
            .and_then(|a| a.meta.require_list().ok().map(|l| l.tokens.to_string()));
        field.attrs.retain(|a| !a.path().is_ident("max_len"));
        if let Some(tail) = dynamic.and_then(|layout| layout.tail(&id)) {
            let (ty, capacity): (Type, u128) = match tail {
                Tail::Text(capacity) => {
                    let n = proc_macro2::Literal::u128_unsuffixed(*capacity);
                    (parse_quote!(String<'a, #n>), *capacity)
                }
                Tail::List(element, capacity) => {
                    let n = proc_macro2::Literal::u128_unsuffixed(*capacity);
                    (parse_quote!(Vec<'a, #element, #n>), *capacity)
                }
            };
            field.ty = ty;
            if let Some(bound) = bound.filter(|b| b.parse::<u128>().is_err()) {
                notes.add(&format!("{name}.{id}"), format!("`#[max_len({bound})]` is written as its value, {capacity}: a tail field takes its bound as a number"));
            }
        } else if accessor_address(field).is_some() {
            field.ty = parse_quote!(Address);
            notes.add(&format!("{name}.{id}"), ACCESSOR);
        } else if facts.states.get(&name).and_then(|l| l.kind(&id)) == Some(Kind::Pod) {
            // Hopper's `#[account]` lowers a field's own integers, not
            // those in an array.
            if let Some(wire) = wire_deep(&field.ty) {
                field.ty = wire;
                notes.add(&format!("{name}.{id}"), format!("an array of integers or `bool`s became an array of wire values, each read with `.get()` and written with `.set(..)`. {WIRE_ITER}"));
            }
        } else if kind(&field.ty) == Kind::Other {
            let bound = bound
                .map(|b| format!(" (the original bound it with `#[max_len({b})]`)"))
                .unwrap_or_default();
            notes.add(&format!("{name}.{id}"), format!("`{}` is left as written{bound}. A fixed layout takes integers, `bool`, addresses, byte arrays, `#[zero_copy]` structs and arrays of these, and a tail takes a `String` or a `Vec` of those with `#[max_len(..)]`: see docs/BOUNDED_FIELDS.md and docs/DYNAMIC_TAILS.md", show(&field.ty)));
        }
        field.attrs.retain(|a| !a.path().is_ident("accessor"));
        if bump.as_deref() == Some(id.as_str()) {
            field.attrs.push(parse_quote!(#[bump]));
        }
    }
    let Some(layout) = dynamic else { return };
    if s.generics.lifetimes().next().is_none() {
        s.generics = parse_quote!(<'a>);
    }
    let mut calls = Vec::new();
    for (field, tail) in &layout.tail {
        match tail {
            Tail::Text(_) => calls.extend([format!("`{field}()?`"), format!("`set_{field}(..)?`")]),
            Tail::List(..) => {
                let one = field.strip_suffix('s').unwrap_or(field);
                calls.extend([format!("`{field}()?`"), format!("`push_{one}(..)?`")]);
            }
        }
    }
    let fields: Vec<String> = layout
        .tail
        .iter()
        .map(|(field, _)| format!("`{field}`"))
        .collect();
    notes.add(&name, format!("holds {} in its tail, after the fixed fields, with room for each at its bound. A context holds it as `Account<'info, {name}>`, which reads the fixed fields through `get()?`, writes them through `get_mut()?`, and reads and writes the tail with {}: see docs/DYNAMIC_TAILS.md", joined(&fields), joined(&calls)));
    if layout.tail.len() == layout.fields.len() {
        notes.add(&name, "has only tail fields, and a Hopper layout needs a fixed field ahead of its tail: add one, such as the bump the account's seeds use");
    }
    let bytes: u128 = layout.tail.iter().map(|(_, tail)| tail.bytes()).sum();
    if bytes > 2048 {
        notes.add(&name, format!("its tail holds up to {bytes} bytes. `tail_read()` and the getters copy the whole tail onto the stack, which has 4 KB for each call: read a large field in place, `{name}::<field>(&data)?` on the bytes `as_account().try_borrow()?` gives"));
    }
}

/// An Anchor `#[zero_copy]` struct, which a layout or another pod struct
/// holds in place: a `#[hopper::pod]` struct, with alignment 1, its
/// integers and `bool`s lowered to wire types.
fn pod_struct(s: &mut ItemStruct, facts: &Facts, notes: &mut Notes) {
    let name = s.ident.to_string();
    let ident = s.ident.clone();
    // Where `#[zero_copy]` was, or ahead of the derives: an attribute macro
    // sees only the attributes after it.
    let at = match s.attrs.iter().position(|a| last_segment(a) == "zero_copy") {
        Some(at) => {
            s.attrs[at] = parse_quote!(#[hopper::pod]);
            at
        }
        None => {
            let at = s
                .attrs
                .iter()
                .position(|a| a.path().is_ident("derive"))
                .unwrap_or(s.attrs.len());
            s.attrs.insert(at, parse_quote!(#[hopper::pod]));
            at
        }
    };
    if argument_struct(&parse_quote!(#ident), facts).is_some() {
        s.attrs.insert(at + 1, parse_quote!(#[hopper::args]));
        notes.add(&name, "is an instruction argument too: `#[hopper::args]` reads it in place from the instruction data, the bytes Borsh wrote, each field in order");
    }
    s.attrs.retain(|a| !a.path().is_ident("repr"));
    strip_derives(&mut s.attrs, SERIALIZED);
    // A derive a field's wire value does not have goes.
    let lacking: Vec<&str> = ["Hash", "PartialOrd", "Ord"]
        .into_iter()
        .filter(|derive| derives(&s.attrs, derive))
        .filter(|derive| s.fields.iter().any(|f| lacks(&f.ty, derive, &facts.pods)))
        .collect();
    if !lacking.is_empty() {
        strip_derives(&mut s.attrs, &lacking);
        let listed = joined(&lacking.iter().map(|d| format!("`{d}`")).collect::<Vec<_>>());
        let (is, it) = if lacking.len() == 1 {
            ("is", "it")
        } else {
            ("are", "them")
        };
        notes.add(&name, format!("{listed} {is} gone from its derive: a field became a wire value, which does not implement {it}. Where the original relied on {it}, compare the fields' values, read with `.get()`"));
    }
    let left = derived(&s.attrs);
    let missing: Vec<syn::Ident> = ["Clone", "Copy"]
        .iter()
        .filter(|d| !left.iter().any(|l| l == *d))
        .map(|d| format_ident!("{d}"))
        .collect();
    if !missing.is_empty() {
        // Into the struct's own derive, when it has one.
        let mut own = s.attrs.iter_mut().filter(|a| a.path().is_ident("derive"));
        let single = match (own.next(), own.next()) {
            (Some(derive), None) => Some(derive),
            _ => None,
        };
        let listed = single.and_then(|derive| {
            let list = derive
                .parse_args_with(Punctuated::<syn::Path, Token![,]>::parse_terminated)
                .ok()?;
            Some((derive, list))
        });
        match listed {
            Some((derive, mut list)) => {
                list.extend(
                    missing
                        .iter()
                        .map(|name| -> syn::Path { parse_quote!(#name) }),
                );
                *derive = parse_quote!(#[derive(#list)]);
            }
            None => s.attrs.push(parse_quote!(#[derive(#(#missing),*)])),
        }
    }
    s.attrs.push(parse_quote!(#[repr(C)]));
    // The fields that became wire values, one each and arrays of them.
    let (mut values, mut arrays) = (Vec::new(), Vec::new());
    for field in &mut s.fields {
        let id = field
            .ident
            .as_ref()
            .map(ToString::to_string)
            .unwrap_or_default();
        if accessor_address(field).is_some() {
            field.ty = parse_quote!(Address);
            notes.add(&format!("{name}.{id}"), ACCESSOR);
        }
        field.attrs.retain(|a| !a.path().is_ident("accessor"));
        if let Some(wire) = wire_deep(&field.ty) {
            let lowered = if matches!(field.ty, Type::Array(_)) {
                &mut arrays
            } else {
                &mut values
            };
            lowered.push(format!("`{id}`"));
            field.ty = wire;
        } else if shape(&field.ty, &facts.pods) == Kind::Other {
            notes.add(&format!("{name}.{id}"), format!("`{}` is left as written. A `#[hopper::pod]` struct takes integers, `bool`, addresses, byte arrays, other pod structs and arrays of them", show(&field.ty)));
        }
    }
    let mut became = Vec::new();
    match values.as_slice() {
        [] => {}
        [one] => became.push(format!("{one} is a wire value")),
        many => became.push(format!("{} are wire values", joined(many))),
    }
    match arrays.as_slice() {
        [] => {}
        [one] => became.push(format!("{one} holds wire values")),
        many => became.push(format!("{} hold wire values", joined(many))),
    }
    let wires = if became.is_empty() {
        String::new()
    } else {
        let read = if values.len() == 1 && arrays.is_empty() {
            "it"
        } else {
            "one"
        };
        format!(". {} now: read {read} with `.get()`, write it with `.set(..)`, and give it in a struct literal with `.into()`, or in a constant with the wire type's `new(..)`, as the port did", joined(&became))
    };
    let iterated = if arrays.is_empty() {
        String::new()
    } else {
        format!(". {WIRE_ITER}")
    };
    notes.add(&name, format!("became a `#[hopper::pod]` struct, with alignment 1, which a layout holds in place{wires}{iterated}"));
}

/// Whether a field of this type, as the port lowers it, lacks `derive`:
/// no wire value is `Hash`, and a wire `bool` is not `PartialOrd` or
/// `Ord`. A pod struct inside lacks what one of its fields lacks.
fn lacks(ty: &Type, derive: &str, pods: &Pods) -> bool {
    match ty {
        Type::Array(array) => lacks(&array.elem, derive, pods),
        Type::Paren(p) => lacks(&p.elem, derive, pods),
        Type::Group(g) => lacks(&g.elem, derive, pods),
        _ if wire(ty).is_some() => derive == "Hash" || last_ident(ty).as_deref() == Some("bool"),
        _ => last_ident(ty)
            .and_then(|name| pods.get(&name))
            .is_some_and(|fields| fields.iter().any(|(_, t)| lacks(t, derive, pods))),
    }
}

/// The note on an `#[accessor(Pubkey)]` field.
const ACCESSOR: &str = "Anchor's `#[accessor(Pubkey)]` read and wrote these 32 bytes as an address. The field is an `Address` now, the same bytes: `get_..()` and `set_..(..)` became reads and writes of the field";

/// The note on a load that mapped its error.
const MAPPED_LOAD: &str = "a load's `.map_err(..)` or `.expect(..)` is gone with the load: Hopper checks the account and its layout when the context binds and refuses a bad one with its own code, so the handler's error for a failed load is never returned";

/// The note on an array of wire values.
const WIRE_ITER: &str = "An iterator over an array of wire values yields wire values: `.iter().map(|v| v.get())` gives the numbers";

/// A struct literal of a pod struct, or of a fixed layout, gives each wire
/// field its wire value, `.into()` the native one, as the port lowered the
/// field.
struct PodLiterals<'a> {
    pods: &'a Pods,
    /// The fixed layouts of this program declared once, with each field's
    /// type as written. A literal of one with `..rest` is left as written.
    layouts: Pods,
    /// The type of the impl being read, which `Self` names.
    this: Option<String>,
    /// In a `const`, a `static` or a `const fn`, where `.into()` does not
    /// run: a wire value is built with `new`.
    constant: bool,
    /// The structs whose literal in a constant kept an array of native
    /// values, which only a function can convert.
    kept: BTreeSet<String>,
}

impl<'a> PodLiterals<'a> {
    fn new(facts: &'a Facts) -> Self {
        let layouts = facts
            .states
            .iter()
            .filter(|(name, layout)| {
                layout.owner.is_none()
                    && !layout.dynamic()
                    && !facts.twice.contains(*name)
                    && !facts.pods.contains_key(*name)
            })
            .map(|(name, layout)| (name.clone(), layout.types.clone()))
            .collect();
        PodLiterals {
            pods: &facts.pods,
            layouts,
            this: None,
            constant: false,
            kept: BTreeSet::new(),
        }
    }

    fn constant<T>(&mut self, constant: bool, visit: impl FnOnce(&mut Self) -> T) -> T {
        let outer = std::mem::replace(&mut self.constant, constant);
        let out = visit(self);
        self.constant = outer;
        out
    }
}

impl VisitMut for PodLiterals<'_> {
    fn visit_item_impl_mut(&mut self, i: &mut ItemImpl) {
        let outer = std::mem::replace(&mut self.this, last_ident(&i.self_ty));
        visit_mut::visit_item_impl_mut(self, i);
        self.this = outer;
    }

    fn visit_item_const_mut(&mut self, i: &mut syn::ItemConst) {
        self.constant(true, |this| visit_mut::visit_item_const_mut(this, i));
    }

    fn visit_item_static_mut(&mut self, i: &mut syn::ItemStatic) {
        self.constant(true, |this| visit_mut::visit_item_static_mut(this, i));
    }

    fn visit_impl_item_const_mut(&mut self, i: &mut syn::ImplItemConst) {
        self.constant(true, |this| visit_mut::visit_impl_item_const_mut(this, i));
    }

    fn visit_item_fn_mut(&mut self, i: &mut syn::ItemFn) {
        let constant = i.sig.constness.is_some();
        self.constant(constant, |this| visit_mut::visit_item_fn_mut(this, i));
    }

    fn visit_impl_item_fn_mut(&mut self, i: &mut syn::ImplItemFn) {
        let constant = i.sig.constness.is_some();
        self.constant(constant, |this| visit_mut::visit_impl_item_fn_mut(this, i));
    }

    fn visit_expr_closure_mut(&mut self, i: &mut syn::ExprClosure) {
        self.constant(false, |this| visit_mut::visit_expr_closure_mut(this, i));
    }

    fn visit_expr_const_mut(&mut self, i: &mut syn::ExprConst) {
        self.constant(true, |this| visit_mut::visit_expr_const_mut(this, i));
    }

    fn visit_expr_struct_mut(&mut self, literal: &mut syn::ExprStruct) {
        visit_mut::visit_expr_struct_mut(self, literal);
        let Some(mut name) = literal.path.segments.last().map(|s| s.ident.to_string()) else {
            return;
        };
        if name == "Self" {
            let Some(this) = self.this.clone() else {
                return;
            };
            name = this;
        }
        let fields = match self.pods.get(&name) {
            Some(fields) => fields,
            None => match self.layouts.get(&name) {
                Some(fields) if literal.rest.is_none() => fields,
                _ => return,
            },
        };
        let mut kept = false;
        for value in &mut literal.fields {
            let Member::Named(member) = &value.member else {
                continue;
            };
            let Some((_, ty)) = fields.iter().find(|(field, _)| member == field) else {
                continue;
            };
            let Some(given) = into_wire(&value.expr, ty, self.constant) else {
                kept |= self.constant && matches!(ty, Type::Array(_)) && wire_deep(ty).is_some();
                continue;
            };
            value.expr = given;
            value.colon_token.get_or_insert_with(Default::default);
        }
        if kept {
            self.kept.insert(name);
        }
    }
}

/// `a`, `a and b`, `a, b and c`.
fn joined(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// An event, and the impl an event over borrowed text is logged through,
/// which goes after the struct.
fn event(s: &mut ItemStruct, facts: &Facts, notes: &mut Notes) -> Option<Item> {
    let name = s.ident.to_string();
    let fields = facts.events.get(&name).cloned().unwrap_or_default();
    let numbered = s
        .attrs
        .iter()
        .filter(|a| last_segment(a) == "event")
        .flat_map(account_args)
        .find(|arg| arg.key == "discriminator")
        .map(|arg| arg.value);
    s.attrs.retain(|a| last_segment(a) != "event");
    // Quasar logs the bytes it was given ahead of the fields. Hopper's
    // tag is one byte.
    let tag = numbered.as_ref().and_then(|value| {
        let expr = syn::parse2::<Expr>(value.clone()).ok()?;
        match peeled(&expr) {
            Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Int(int),
                ..
            }) => int.base10_parse::<u8>().ok(),
            Expr::Array(array) if array.elems.len() == 1 => match &array.elems[0] {
                Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Int(int),
                    ..
                }) => int.base10_parse::<u8>().ok(),
                _ => None,
            },
            _ => None,
        }
    });
    if let Some(logged) = facts.borrowed_events.get(&name) {
        let sent = facts.sent_events.contains(&name);
        return Some(borrowed_event(s, logged, tag, sent, notes));
    }
    if fields.is_empty() || fields.iter().any(|(_, kind)| *kind == Kind::Other) {
        notes.add(&name, "an event with a field a fixed event cannot hold is left as a plain struct. A Hopper event takes integers, `bool`, addresses and byte arrays: see docs/WRITING_HOPPER_PROGRAMS.md");
        return None;
    }
    s.attrs
        .retain(|a| !a.path().is_ident("derive") && !a.path().is_ident("repr"));
    for field in &mut s.fields {
        if let Some(wire) = wire(&field.ty) {
            field.ty = wire;
        }
    }
    s.attrs.push(parse_quote!(#[hopper::pod]));
    s.attrs.push(match tag {
        Some(tag) => {
            let tag = proc_macro2::Literal::u8_unsuffixed(tag);
            parse_quote!(#[hopper::event(tag = #tag)])
        }
        None => parse_quote!(#[hopper::event]),
    });
    s.attrs.push(parse_quote!(#[derive(Clone, Copy)]));
    s.attrs.push(parse_quote!(#[repr(C)]));
    match (&numbered, tag) {
        (Some(_), Some(tag)) => notes.add(&name, format!("is logged as Hopper's tagged event: one `sol_log_data` entry of two parts, the tag byte {tag} and the fields' bytes. Check how your indexer reads it")),
        (Some(value), None) => notes.add(&name, format!("is logged as Hopper's tagged event: one `sol_log_data` entry of two parts, a tag byte Hopper picks and the fields' bytes, where the original logged `{}` first. Give it `#[hopper::event(tag = N)]` to pick the byte", show(value))),
        (None, _) => notes.add(&name, "is logged as Hopper's tagged event: one `sol_log_data` entry of two parts, a tag byte and the fields' bytes, where the original logged an 8-byte discriminator and Borsh. Indexers read the new form from the manifest"),
    }
    None
}

/// An event with a `String` or a `Vec<u8>`, which a `#[hopper::event]`
/// cannot hold: a struct over borrowed text and bytes, and the impl whose
/// `emit()` logs it.
fn borrowed_event(
    s: &mut ItemStruct,
    logged: &[(String, Logged, Type)],
    tag: Option<u8>,
    sent: bool,
    notes: &mut Notes,
) -> Item {
    let name = s.ident.to_string();
    strip_derives(&mut s.attrs, SERIALIZED);
    s.attrs.retain(|a| !a.path().is_ident("repr"));
    for field in &mut s.fields {
        field.attrs.retain(|a| !a.path().is_ident("index"));
        if is_string(&field.ty) {
            field.ty = parse_quote!(&'a str);
        } else if is_byte_vec(&field.ty) {
            field.ty = parse_quote!(&'a [u8]);
        }
    }
    s.generics.params.insert(0, parse_quote!('a));
    let tag = tag.unwrap_or_else(|| event_tag(&name));
    let byte = proc_macro2::Literal::u8_unsuffixed(tag);
    let mut parts: Vec<Expr> = vec![parse_quote!(&[Self::EVENT_TAG])];
    for (field, logged, ty) in logged {
        let field = format_ident!("{field}");
        match logged {
            Logged::Text => {
                parts.push(parse_quote!(&(self.#field.len() as u32).to_le_bytes()));
                parts.push(parse_quote!(self.#field.as_bytes()));
            }
            Logged::Bytes => {
                parts.push(parse_quote!(&(self.#field.len() as u32).to_le_bytes()));
                parts.push(parse_quote!(self.#field));
            }
            Logged::Fixed => parts.push(match (kind(ty), last_ident(ty).as_deref()) {
                (Kind::Wire, Some("bool")) | (Kind::Byte, Some("i8")) => {
                    parse_quote!(&[self.#field as u8])
                }
                (Kind::Wire, _) => parse_quote!(&self.#field.to_le_bytes()),
                (Kind::Byte, _) => parse_quote!(&[self.#field]),
                _ if matches!(ty, Type::Array(_)) => parse_quote!(&self.#field),
                _ => parse_quote!(self.#field.as_array()),
            }),
        }
    }
    let cpi = if sent {
        format!(". `emit_cpi!` of it sends the same fields through Hopper's self-CPI, `[0xE0, 0x1E, {tag}]` and then the fields, written out by `written()`: more than 512 bytes of fields is refused with `InvalidInstructionData`, where the original sent any size")
    } else {
        String::new()
    };
    notes.add(&name, format!("holds a `String` or a `Vec<u8>`, which a `#[hopper::event]` cannot. It is a struct over borrowed text, and its `emit()` logs one `sol_log_data` entry: the tag byte {tag}, then each field as Borsh writes it, a string or a byte vector as a 4-byte length and its bytes. The original logged an 8-byte discriminator and Borsh. The event is not in the manifest, so an indexer reads it by hand{cpi}"));
    let ident = &s.ident;
    let fields = &parts[1..];
    let written: Option<syn::ImplItemFn> = sent.then(|| {
        parse_quote! {
            /// The fields as Borsh writes them, which `ctx.emit_event_cpi`
            /// sends after the tag. Refused past 512 bytes.
            pub fn written(&self) -> Result<crate::EventBytes<#byte>, ProgramError> {
                crate::EventBytes::of(&[#(#fields),*])
            }
        }
    });
    parse_quote! {
        impl #ident<'_> {
            /// The byte the event's log entry starts with.
            pub const EVENT_TAG: u8 = #byte;

            /// Logs the event as one `sol_log_data` entry: the tag byte,
            /// then each field as Borsh writes it.
            pub fn emit(&self) {
                hopper::events::emit_slices(&[#(#parts),*]);
            }

            #written
        }
    }
}

/// The events `emit_cpi!` sends, by name.
fn sent_events(file: &syn::File, facts: &mut Facts) {
    struct Sent<'a>(&'a mut BTreeSet<String>);
    impl<'ast> Visit<'ast> for Sent<'_> {
        fn visit_macro(&mut self, mac: &'ast syn::Macro) {
            if mac
                .path
                .segments
                .last()
                .is_some_and(|s| s.ident == "emit_cpi")
            {
                if let Ok(Expr::Struct(event)) = mac.parse_body::<Expr>() {
                    if let Some(last) = event.path.segments.last() {
                        self.0.insert(last.ident.to_string());
                    }
                }
            }
            visit::visit_macro(self, mac);
        }
    }
    Sent(&mut facts.sent_events).visit_file(file);
}

/// Whether a self-CPI sends an event over borrowed text, which the crate
/// root then gives `EventBytes` for.
fn sends_text_events(facts: &Facts) -> bool {
    facts
        .sent_events
        .iter()
        .any(|name| facts.borrowed_events.contains_key(name))
}

/// `EventBytes<TAG>`: an event's fields as Borsh writes them, which
/// Hopper's self-CPI sends. At most 512 bytes, the most
/// `emit_event_cpi` sends.
fn event_bytes() -> Vec<Item> {
    vec![
        parse_quote! {
            /// An event's fields as Borsh writes them, which Hopper's
            /// self-CPI sends after the tag `BYTE`. At most 512 bytes.
            pub struct EventBytes<const BYTE: u8> {
                len: usize,
                bytes: [u8; hopper::hopper_runtime::cpi_event::MAX_EVENT_PAYLOAD],
            }
        },
        parse_quote! {
            impl<const BYTE: u8> EventBytes<BYTE> {
                /// The parts one after another, refused when they take more
                /// than 512 bytes.
                pub fn of(parts: &[&[u8]]) -> Result<Self, ProgramError> {
                    let mut written = Self {
                        len: 0,
                        bytes: [0; hopper::hopper_runtime::cpi_event::MAX_EVENT_PAYLOAD],
                    };
                    for part in parts {
                        let end = written.len.saturating_add(part.len());
                        let Some(slot) = written.bytes.get_mut(written.len..end) else {
                            return Err(ProgramError::InvalidInstructionData);
                        };
                        for (to, from) in slot.iter_mut().zip(part.iter()) {
                            *to = *from;
                        }
                        written.len = end;
                    }
                    Ok(written)
                }
            }
        },
        parse_quote! {
            impl<const BYTE: u8> hopper::hopper_runtime::cpi_event::CpiEvent for EventBytes<BYTE> {
                const TAG: u8 = BYTE;

                fn payload_bytes(&self) -> &[u8] {
                    match self.bytes.get(..self.len) {
                        Some(bytes) => bytes,
                        None => &[],
                    }
                }
            }
        },
    ]
}

/// The tag `#[hopper::event]` gives an event of this name: the first byte
/// of SHA-256 over `hopper:event:` and the name that is not zero.
fn event_tag(name: &str) -> u8 {
    use sha2::{Digest, Sha256};
    let digest = Sha256::new()
        .chain_update(b"hopper:event:")
        .chain_update(name.as_bytes())
        .finalize();
    digest.iter().copied().find(|byte| *byte != 0).unwrap_or(1)
}

/// Anchor's attribute on its custom error enum: `#[error_code]`, or
/// `#[error]`, its name before Anchor 0.22. `#[error("..")]` on a type is
/// `thiserror`'s, and is not this.
fn error_attr(attr: &Attribute) -> bool {
    match last_segment(attr).as_str() {
        "error_code" => true,
        "error" => match &attr.meta {
            syn::Meta::Path(_) => true,
            syn::Meta::List(list) => list.tokens.to_string().trim_start().starts_with("offset"),
            syn::Meta::NameValue(_) => false,
        },
        _ => false,
    }
}

/// Anchor and Quasar number custom errors from 6000. The numbers are
/// written on the variants, which Hopper keeps as the codes.
fn errors(e: &mut ItemEnum, notes: &mut Notes) {
    let name = e.ident.to_string();
    let offset = e
        .attrs
        .iter()
        .filter(|a| error_attr(a))
        .flat_map(account_args)
        .find(|arg| arg.key == "offset")
        .and_then(|arg| syn::parse2::<syn::LitInt>(arg.value).ok())
        .and_then(|lit| lit.base10_parse::<u32>().ok());
    if offset.is_none()
        && e.attrs
            .iter()
            .any(|a| error_attr(a) && last_segment(a) == "error")
    {
        notes.add(&name, "`#[error]` is Anchor's name for `#[error_code]` before 0.22. The codes count from 6000, as Anchor 0.19 and later numbered them. A program built with Anchor 0.18 or older counted from 300: take 5700 from each code to keep its numbers");
    }
    let offset = offset.unwrap_or(6000);
    e.attrs
        .retain(|a| !error_attr(a) && !a.path().is_ident("derive") && !a.path().is_ident("repr"));
    let mut next: u32 = 0;
    for variant in &mut e.variants {
        let index = match &variant.discriminant {
            Some((
                _,
                Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Int(int),
                    ..
                }),
            )) => int.base10_parse::<u32>().unwrap_or(next),
            Some((_, other)) => {
                notes.add(&format!("{name}::{}", variant.ident), format!("the discriminant `{}` is not a number, so the code counts on from the variant before. Check it", show(other)));
                next
            }
            None => next,
        };
        next = index.saturating_add(1);
        let code = offset.saturating_add(index);
        if (0xB000..=0xEFFF).contains(&code) {
            notes.add(&format!("{name}::{}", variant.ident), format!("code {code} falls in the range Hopper keeps for its own refusals (0xB000 to 0xEFFF). Give the variant another number"));
        }
        let code = proc_macro2::Literal::u32_unsuffixed(code);
        variant.discriminant = Some((Default::default(), parse_quote!(#code)));
    }
    e.attrs.insert(0, parse_quote!(#[hopper::error_code]));
    e.attrs.push(parse_quote!(#[repr(u32)]));
    e.attrs
        .push(parse_quote!(#[derive(Clone, Copy, Debug, PartialEq, Eq)]));
}

// ---------------------------------------------------------------------
// Whole files

/// `Pubkey` is Hopper's `Address`, SPL Token's `AuthorityType` is
/// Hopper's `TokenAuthorityType`, a `std` module that `core` has is read
/// from `core`, `pubkey!` is `address!`, and a well-known program's id is
/// Hopper's constant for it.
struct Paths<'a> {
    facts: &'a Facts,
    /// `std` modules `core` does not have.
    std: BTreeSet<String>,
    /// Names a `use` bound to SPL Token's `AuthorityType`.
    authority: BTreeSet<String>,
    /// Authority types Token-2022 has and `TokenAuthorityType` does not.
    missing: BTreeSet<String>,
}

impl<'a> Paths<'a> {
    fn new(facts: &'a Facts) -> Self {
        Paths {
            facts,
            std: BTreeSet::new(),
            authority: facts.authority_types.clone(),
            missing: BTreeSet::new(),
        }
    }

    /// `System::id()` or `token::ID` as Hopper's constant.
    fn program_id(&self, expr: &Expr) -> Option<Expr> {
        let (path, called) = match expr {
            Expr::Call(call) if call.args.is_empty() => match call.func.as_ref() {
                Expr::Path(p) if p.qself.is_none() => (&p.path, true),
                _ => return None,
            },
            Expr::Path(p) if p.qself.is_none() => (&p.path, false),
            _ => return None,
        };
        if path.segments.iter().any(|s| !s.arguments.is_empty()) {
            return None;
        }
        let names: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
        let name = format_ident!("{}", known_program(&names, called, self.facts)?);
        Some(parse_quote!(#name))
    }
    /// `spl_token::instruction::AuthorityType::X` and an imported
    /// `AuthorityType::X` as `hopper::token::TokenAuthorityType::X`.
    fn authority_type(&mut self, path: &mut syn::Path) {
        let names: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
        let at = match names.first() {
            Some(first) if self.authority.contains(first) => 0,
            _ => match names.iter().position(|n| n == "AuthorityType") {
                Some(at) if names[..at].iter().any(|n| n.starts_with("spl_token")) => at,
                _ => return,
            },
        };
        if let Some(variant) = names.get(at + 1) {
            if !matches!(
                variant.as_str(),
                "MintTokens" | "FreezeAccount" | "AccountOwner" | "CloseAccount"
            ) {
                self.missing.insert(variant.clone());
                return;
            }
        }
        let rest: Vec<syn::PathSegment> = path.segments.iter().skip(at + 1).cloned().collect();
        let mut out: syn::Path = parse_quote!(hopper::token::TokenAuthorityType);
        out.segments.extend(rest);
        *path = out;
    }
}

impl VisitMut for Paths<'_> {
    fn visit_expr_mut(&mut self, expr: &mut Expr) {
        if let Some(id) = self.program_id(expr) {
            *expr = id;
            return;
        }
        if let Some(known) = known_value(expr, self.facts) {
            *expr = known;
            return;
        }
        visit_mut::visit_expr_mut(self, expr);
    }

    /// Anchor's serialization bounds on a type's parameters: Hopper reads
    /// values in place, without Borsh.
    fn visit_generics_mut(&mut self, generics: &mut syn::Generics) {
        drop_serialize_bounds(generics);
        visit_mut::visit_generics_mut(self, generics);
    }

    /// `pubkey!` is `address!`, and a macro's arguments that parse as
    /// expressions are read as any other.
    fn visit_macro_mut(&mut self, mac: &mut syn::Macro) {
        if mac
            .path
            .segments
            .last()
            .is_some_and(|s| s.ident == "pubkey")
        {
            mac.path = parse_quote!(address);
            return;
        }
        visit_mut::visit_macro_mut(self, mac);
        if let Ok(mut args) = mac.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated) {
            for arg in &mut args {
                self.visit_expr_mut(arg);
            }
            mac.tokens = args.to_token_stream();
        }
    }

    fn visit_path_mut(&mut self, path: &mut syn::Path) {
        visit_mut::visit_path_mut(self, path);
        self.authority_type(path);
        if let Some(at) = path.segments.iter().position(|s| s.ident == "Pubkey") {
            let rest: Vec<syn::PathSegment> = path.segments.iter().skip(at).cloned().collect();
            path.leading_colon = None;
            path.segments = rest.into_iter().collect();
            if let Some(first) = path.segments.first_mut() {
                first.ident = format_ident!("Address");
            }
        }
        // Anchor's `AccountInfo` is Hopper's `AccountView`.
        if !self.facts.quasar {
            if let Some(at) = path.segments.iter().position(|s| s.ident == "AccountInfo") {
                let rest: Vec<syn::PathSegment> = path.segments.iter().skip(at).cloned().collect();
                path.leading_colon = None;
                path.segments = rest.into_iter().collect();
                if let Some(first) = path.segments.first_mut() {
                    first.ident = format_ident!("AccountView");
                }
            }
        }
        if path.segments.len() >= 2 && path.segments[0].ident == "std" {
            let module = path.segments[1].ident.to_string();
            if CORE.contains(&module.as_str()) {
                path.segments[0].ident = format_ident!("core");
            } else {
                self.std.insert(module);
            }
        }
    }

    fn visit_use_tree_mut(&mut self, tree: &mut UseTree) {
        if let UseTree::Path(p) = tree {
            if p.ident == "std" {
                let modules = roots(&p.tree);
                if !modules.is_empty() && modules.iter().all(|m| CORE.contains(&m.as_str())) {
                    p.ident = format_ident!("core");
                } else {
                    self.std.extend(modules);
                }
                return;
            }
        }
        visit_mut::visit_use_tree_mut(self, tree);
    }
}

/// A value SPL's and Anchor's crates name that Hopper writes otherwise:
/// `Pubkey::from_str_const(s)`, the native mints, and the lengths of a
/// token account and a mint.
fn known_value(expr: &Expr, facts: &Facts) -> Option<Expr> {
    let names = |path: &syn::Path| -> Vec<String> {
        path.segments.iter().map(|s| s.ident.to_string()).collect()
    };
    let native = |names: &[String]| -> Expr {
        if names
            .iter()
            .any(|n| n == "spl_token_2022" || n == "token_2022")
        {
            parse_quote!(hopper::address!(
                "9pan9bMn5HatX4EJdBwg9VgCa7Uz5HL8N1m5D3NdXejP"
            ))
        } else {
            parse_quote!(hopper::address!(
                "So11111111111111111111111111111111111111112"
            ))
        }
    };
    match expr {
        Expr::Call(call) => {
            let Expr::Path(func) = call.func.as_ref() else {
                return None;
            };
            let names = names(&func.path);
            match names.as_slice() {
                [.., owner, last]
                    if last == "from_str_const"
                        && matches!(owner.as_str(), "Pubkey" | "Address")
                        && call.args.len() == 1 =>
                {
                    let text = &call.args[0];
                    Some(parse_quote!(hopper::address!(#text)))
                }
                [.., module, last]
                    if module == "native_mint" && last == "id" && call.args.is_empty() =>
                {
                    Some(native(&names))
                }
                _ => None,
            }
        }
        Expr::Path(p) if p.qself.is_none() => {
            let names = names(&p.path);
            match names.as_slice() {
                [.., module, last] if module == "native_mint" && last == "ID" => {
                    Some(native(&names))
                }
                [.., kind, last] if last == "LEN" => {
                    let spl = names.len() > 2
                        && names[names.len() - 3] == "state"
                        && names.iter().any(|n| n.starts_with("spl_token"));
                    let imported = names.len() == 2
                        && !facts.types.contains(kind)
                        && (facts.imported.contains_key(kind)
                            || ["anchor_spl", "spl_token", "spl_token_2022"]
                                .iter()
                                .any(|root| facts.roots.contains(*root)));
                    let anchor = names.first().is_some_and(|n| n == "anchor_spl");
                    if !(spl || imported || anchor) {
                        return None;
                    }
                    match kind.as_str() {
                        "Account" if spl => {
                            Some(parse_quote!(hopper::token::SPL_TOKEN_ACCOUNT_LEN))
                        }
                        "TokenAccount" if !spl => {
                            Some(parse_quote!(hopper::token::SPL_TOKEN_ACCOUNT_LEN))
                        }
                        "Mint" => Some(parse_quote!(hopper::token::SPL_MINT_LEN)),
                        _ => None,
                    }
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// Removes the bounds that name Anchor's or Borsh's serialization traits,
/// a bound list left empty, and a `where` clause left with none.
fn drop_serialize_bounds(generics: &mut syn::Generics) {
    let serial = |bound: &syn::TypeParamBound| {
        matches!(bound, syn::TypeParamBound::Trait(t)
            if t.path.segments.last().is_some_and(|s| SERIALIZED[..4].contains(&s.ident.to_string().as_str())))
    };
    for param in &mut generics.params {
        if let syn::GenericParam::Type(t) = param {
            if t.bounds.iter().any(serial) {
                t.bounds = t.bounds.iter().filter(|b| !serial(b)).cloned().collect();
                if t.bounds.is_empty() {
                    t.colon_token = None;
                }
            }
        }
    }
    if let Some(clause) = &mut generics.where_clause {
        let predicates = std::mem::take(&mut clause.predicates);
        clause.predicates = predicates
            .into_iter()
            .filter_map(|mut predicate| {
                if let syn::WherePredicate::Type(t) = &mut predicate {
                    if t.bounds.iter().any(serial) {
                        t.bounds = t.bounds.iter().filter(|b| !serial(b)).cloned().collect();
                        if t.bounds.is_empty() {
                            return None;
                        }
                    }
                }
                Some(predicate)
            })
            .collect();
        if clause.predicates.is_empty() {
            generics.where_clause = None;
        }
    }
}

/// The first thing a function or an impl uses that allocates, and whether
/// it is a bare `String` or `Vec`, which `hopper::prelude::*` names as
/// Hopper's bounded types.
#[derive(Default)]
struct Allocates(Option<String>, bool);

impl<'ast> Visit<'ast> for Allocates {
    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        if let Some(name) = mac.path.segments.last().map(|s| s.ident.to_string()) {
            if matches!(name.as_str(), "vec" | "format") {
                self.0.get_or_insert(format!("{name}!"));
            }
        }
        visit::visit_macro(self, mac);
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        if let Some(name) = path
            .segments
            .iter()
            .map(|s| s.ident.to_string())
            .find(|name| matches!(name.as_str(), "Vec" | "String" | "Box"))
        {
            if self.0.is_none() {
                let first = path.segments.first().map(|s| s.ident.to_string());
                self.1 = name != "Box" && first.as_deref() == Some(name.as_str());
                self.0 = Some(name);
            }
        }
        visit::visit_path(self, path);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        if matches!(
            call.method.to_string().as_str(),
            "to_string"
                | "to_vec"
                | "to_owned"
                | "to_uppercase"
                | "to_lowercase"
                | "repeat"
                | "concat"
                | "join"
                | "into_owned"
        ) {
            self.0.get_or_insert(format!(".{}()", call.method));
        }
        visit::visit_expr_method_call(self, call);
    }
}

/// Whether `expr` converts between types with `try_into()` or
/// `T::try_from(x)`: under Anchor, between integers, the only conversions
/// whose error its `?` takes.
fn numeric_conversion(expr: &Expr) -> bool {
    match expr {
        Expr::MethodCall(m) => m.method == "try_into" && m.args.is_empty(),
        Expr::Call(c) => {
            c.args.len() == 1
                && matches!(c.func.as_ref(), Expr::Path(p) if p.qself.is_some() || p.path.segments.len() > 1)
                && matches!(c.func.as_ref(), Expr::Path(p) if p.path.segments.last().is_some_and(|s| s.ident == "try_from"))
        }
        _ => false,
    }
}

/// SPL's `get_associated_token_address(wallet, mint)`, and its form with a
/// token program, as Hopper's derivation, which finds the same address.
fn ata_address(func: &str, args: &Punctuated<Expr, Token![,]>) -> Option<Expr> {
    let named = |name: &str| func == name || func.ends_with(&format!("::{name}"));
    let args: Vec<&Expr> = args.iter().collect();
    match args.as_slice() {
        [wallet, mint] if named("get_associated_token_address") => {
            Some(parse_quote!(hopper::associated_token::derive_ata(#wallet, #mint).0))
        }
        [wallet, mint, program] if named("get_associated_token_address_with_program_id") => Some(
            parse_quote!(hopper::associated_token::derive_ata_for_program(#wallet, #mint, #program).0),
        ),
        _ => None,
    }
}

/// The sysvar a `Rent::from_account_info(account)` reads, when the crate
/// declares no type of that name.
fn sysvar_read(func: &str, args: usize, facts: &Facts) -> Option<&'static str> {
    let names: Vec<&str> = func.split("::").collect();
    let [.., sysvar, "from_account_info"] = names.as_slice() else {
        return None;
    };
    let sysvar = match *sysvar {
        "Rent" => "Rent",
        "Clock" => "Clock",
        _ => return None,
    };
    (args == 1 && !facts.types.contains(sysvar)).then_some(sysvar)
}

/// The standard library's `String` and one-argument `Vec<T>` in a plain
/// type, written `alloc::string::String` and `alloc::vec::Vec<T>`:
/// `hopper::prelude` names its bounded tail types `String<'a, N>` and
/// `Vec<'a, T, N>`, which hide the standard library's.
#[derive(Default)]
struct StdCollections {
    strings: bool,
    vecs: bool,
}

impl VisitMut for StdCollections {
    fn visit_type_mut(&mut self, ty: &mut Type) {
        visit_mut::visit_type_mut(self, ty);
        if is_string(ty) {
            *ty = parse_quote!(alloc::string::String);
            self.strings = true;
        } else if let Some(each) = std_vec(ty) {
            *ty = parse_quote!(alloc::vec::Vec<#each>);
            self.vecs = true;
        }
    }

    fn visit_item_mut(&mut self, _: &mut Item) {}
}

/// The element of the standard library's `Vec<T>`, written `Vec`,
/// `std::vec::Vec` or `alloc::vec::Vec` with one type argument.
fn std_vec(ty: &Type) -> Option<Type> {
    let Type::Path(p) = ty else { return None };
    let names: Vec<String> = p
        .path
        .segments
        .iter()
        .map(|s| s.ident.to_string())
        .collect();
    let named = matches!(
        names
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .as_slice(),
        ["Vec"] | ["std" | "alloc", "vec", "Vec"]
    );
    let led = p
        .path
        .segments
        .iter()
        .rev()
        .skip(1)
        .all(|s| s.arguments.is_empty());
    if p.qself.is_some() || !named || !led {
        return None;
    }
    let PathArguments::AngleBracketed(args) = &p.path.segments.last()?.arguments else {
        return None;
    };
    match args.args.iter().collect::<Vec<_>>().as_slice() {
        [GenericArgument::Type(each)] => Some(each.clone()),
        _ => None,
    }
}

/// Writes the standard library's collections in each plain struct, enum
/// and type alias as `alloc`'s, and says whether any was. A struct the port
/// turns into a context, a layout, an event or arguments is not plain.
fn std_collections(items: &mut [Item], notes: &mut Notes) -> bool {
    let mut any = false;
    for item in items {
        let mut found = StdCollections::default();
        let name = match item {
            Item::Mod(m) => {
                if let Some((_, inner)) = &mut m.content {
                    any |= std_collections(inner, notes);
                }
                continue;
            }
            Item::Struct(s) => {
                let attrs = &s.attrs;
                let plain = !derives(attrs, "Accounts")
                    && !has_attr(attrs, "account")
                    && !has_attr(attrs, "event")
                    && !has_attr(attrs, "zero_copy")
                    && !derives(attrs, "InstructionData")
                    && !derives(attrs, "Seeds");
                if !plain {
                    continue;
                }
                found.visit_fields_mut(&mut s.fields);
                s.ident.to_string()
            }
            Item::Enum(e) if !e.attrs.iter().any(error_attr) => {
                for variant in &mut e.variants {
                    found.visit_fields_mut(&mut variant.fields);
                }
                e.ident.to_string()
            }
            Item::Type(t) => {
                found.visit_type_mut(&mut t.ty);
                t.ident.to_string()
            }
            _ => continue,
        };
        let written: Vec<&str> = [
            (found.strings, "`String` as `alloc::string::String`"),
            (found.vecs, "`Vec<T>` as `alloc::vec::Vec<T>`"),
        ]
        .into_iter()
        .filter_map(|(found, what)| found.then_some(what))
        .collect();
        if written.is_empty() {
            continue;
        }
        any = true;
        notes.add(&name, format!("uses the standard library's collections, written {}: `hopper::prelude` names its bounded tail types `String<'a, N>` and `Vec<'a, T, N>`. The type compiles. Building a value {ALLOCATES}", written.join(" and ")));
    }
    any
}

fn allocations(items: &[Item], notes: &mut Notes) {
    for item in items {
        let (place, found) = match item {
            Item::Fn(f) => {
                let mut found = Allocates::default();
                found.visit_item_fn(f);
                (f.sig.ident.to_string(), found)
            }
            Item::Impl(i) => {
                let mut found = Allocates::default();
                found.visit_item_impl(i);
                (last_ident(&i.self_ty).unwrap_or_default(), found)
            }
            Item::Mod(m) => {
                if let Some((_, inner)) = &m.content {
                    allocations(inner, notes);
                }
                continue;
            }
            _ => continue,
        };
        match found {
            Allocates(Some(found), true) => notes.add(&place, format!("uses `{found}`, which under `hopper::prelude::*` is Hopper's bounded `{found}` of the account tails, with no `from` or `new`, not the standard library's. Take text as a `&str` and keep a copy in a `HopperString<N>`, a list in a fixed array or a `HopperVec<T, N>`. The standard library's `{found}` {ALLOCATES}")),
            // `to_owned()` copies a value, and allocates only for a `&str`
            // or a slice, which the port cannot tell apart.
            Allocates(Some(found), false) if matches!(found.as_str(), ".to_owned()" | ".into_owned()") => {
                notes.add(&place, format!("uses `{found}`. On a value it copies the value; on a `&str` or a slice it {ALLOCATES}"))
            }
            Allocates(Some(found), false) => notes.add(&place, format!("uses `{found}`: it {ALLOCATES}")),
            Allocates(None, _) => {}
        }
    }
}

/// Where the parse failed, as `file:line:column: message`.
fn located(path: &Path, error: &syn::Error) -> String {
    let start = error.span().start();
    format!(
        "{}:{}:{}: {error}",
        path.display(),
        start.line,
        start.column + 1
    )
}

/// A `#[path = ".."]` that stays under `src`.
fn module_path(attrs: &[Attribute]) -> Option<Result<PathBuf, String>> {
    let attr = attrs.iter().find(|a| a.path().is_ident("path"))?;
    let syn::Meta::NameValue(pair) = &attr.meta else {
        return Some(Err(show(attr)));
    };
    let Expr::Lit(syn::ExprLit {
        lit: syn::Lit::Str(path),
        ..
    }) = &pair.value
    else {
        return Some(Err(show(attr)));
    };
    let path = PathBuf::from(path.value());
    let plain = path
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)));
    Some(if plain { Ok(path) } else { Err(show(attr)) })
}

/// The files `mod name;` declarations name, queued with the directory
/// their own modules are in.
fn declared(
    items: &[Item],
    dir: &Path,
    here: &Path,
    src: &Path,
    queue: &mut Vec<(PathBuf, PathBuf)>,
    missing: &mut Vec<String>,
) {
    for item in items {
        let Item::Mod(m) = item else { continue };
        let name = m.ident.to_string();
        if let Some((_, inner)) = &m.content {
            declared(inner, &dir.join(&name), here, src, queue, missing);
            continue;
        }
        let candidates = match module_path(&m.attrs) {
            Some(Ok(path)) => vec![here.join(path)],
            Some(Err(attr)) => {
                missing.push(format!(
                    "- `mod {name}`: `{attr}` leaves `src`, so the module was not carried over"
                ));
                continue;
            }
            None => vec![
                dir.join(format!("{name}.rs")),
                dir.join(&name).join("mod.rs"),
            ],
        };
        match candidates.into_iter().find(|c| src.join(c).is_file()) {
            Some(found) => {
                let own = if found.file_name() == Some("mod.rs".as_ref()) {
                    found.parent().map(Path::to_path_buf).unwrap_or_default()
                } else {
                    found.with_extension("")
                };
                queue.push((found, own));
            }
            None => missing.push(format!(
                "- `mod {name}`: the translator found no file for it under `{}`, so it was not carried over",
                dir.display().to_string().replace('\\', "/")
            )),
        }
    }
}

/// Each file of a crate by its path under `src`, with its text.
type Files = Vec<(PathBuf, String)>;

/// The crate's files, read from `lib.rs` down its `mod` declarations,
/// each relative to `src`, and the modules it could not find.
fn modules(src: &Path) -> Result<(Files, Vec<String>), String> {
    let mut files = Vec::new();
    let mut missing = Vec::new();
    let mut queue = vec![(PathBuf::from("lib.rs"), PathBuf::new())];
    let mut seen = BTreeSet::new();
    while let Some((relative, dir)) = queue.pop() {
        if !seen.insert(relative.clone()) {
            continue;
        }
        let path = src.join(&relative);
        let body = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let file = syn::parse_file(&body).map_err(|e| located(&path, &e))?;
        let here = relative.parent().map(Path::to_path_buf).unwrap_or_default();
        declared(&file.items, &dir, &here, src, &mut queue, &mut missing);
        files.push((relative, body));
    }
    files.sort();
    Ok((files, missing))
}

/// The translated files, by path under `src`, the notes, and the features
/// of `hopper` the port turns on.
pub struct Translation {
    pub files: Vec<(PathBuf, String)>,
    pub notes: Vec<String>,
    pub required: usize,
    pub handlers: usize,
    pub features: Vec<String>,
    /// Where the original is a Pinocchio program, ported to Hopper's raw
    /// layer: how its handlers took the accounts.
    pub pinocchio: Option<Views>,
}

/// How a Pinocchio program's handlers took the accounts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Views {
    /// 0.8 and 0.9: `&[AccountInfo]`, with an address written as its
    /// bytes, `[u8; 32]`.
    Info,
    /// 0.10: `&[AccountView]`.
    Shared,
    /// 0.11 and later: `&mut [AccountView]`.
    Exclusive,
}

impl Translation {
    /// The dependencies Hopper replaces, which the port drops whether or
    /// not its source still names them.
    pub fn replaced(&self) -> &'static [&'static str] {
        if self.pinocchio.is_some() {
            pinocchio::REPLACED
        } else {
            &[]
        }
    }

    /// Whether the port's source names `ident` anywhere outside comments and
    /// string literals: a dependency it never names is one it no longer uses.
    /// A file that does not tokenize answers yes for every name.
    pub fn names(&self) -> impl Fn(&str) -> bool {
        let mut seen = Some(BTreeSet::new());
        for (_, text) in &self.files {
            match (text.parse::<TokenStream>(), seen.as_mut()) {
                (Ok(tokens), Some(into)) => idents(tokens, into),
                _ => seen = None,
            }
        }
        move |ident| {
            seen.as_ref()
                .is_none_or(|seen| seen.contains(ident) || seen.contains(&format!("r#{ident}")))
        }
    }
}

pub fn translate(root: &Path) -> Result<Translation, String> {
    let src = root.join("src");
    if !src.join("lib.rs").is_file() {
        let programs = root.join("programs");
        let mut crates: Vec<String> = fs::read_dir(&programs)
            .map(|entries| {
                entries
                    .filter_map(|e| e.ok())
                    .filter(|e| e.path().join("Cargo.toml").is_file())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        crates.sort();
        return Err(if crates.is_empty() {
            format!(
                "no src/lib.rs under {}. Pass the program's crate directory",
                root.display()
            )
        } else {
            format!(
                "{} is a workspace. Pass one program's crate: {}",
                root.display(),
                crates
                    .iter()
                    .map(|name| programs.join(name).display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        });
    }
    let (files, missing) = modules(&src)?;
    let mut translation = translate_files(&src, files, &|| pinocchio::release(root))?;
    translation.notes.extend(missing);
    Ok(translation)
}

/// The printer writes an attribute's arguments token by token, with a
/// space after every `=`, which splits `==` and `=>` in a constraint.
/// Joins them again outside string literals, and spaces the `@` that
/// names an error.
fn attribute_tokens(printed: &str) -> String {
    let mut out = String::with_capacity(printed.len());
    let mut depth = 0usize;
    for line in printed.split_inclusive('\n') {
        let start = line.trim_start();
        if depth == 0 && !(start.starts_with("#[") || start.starts_with("#![")) {
            out.push_str(line);
            continue;
        }
        let mut fixed = String::with_capacity(line.len() + 8);
        let (mut quoted, mut escaped) = (false, false);
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if quoted {
                fixed.push(c);
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == '"' {
                    quoted = false;
                }
                continue;
            }
            match c {
                '"' => quoted = true,
                '[' | '(' | '{' => depth += 1,
                ']' | ')' | '}' => depth = depth.saturating_sub(1),
                _ => {}
            }
            if matches!(c, '=' | '>') && fixed.ends_with("= ") {
                fixed.truncate(fixed.len() - 2);
                if !fixed.is_empty() && !fixed.ends_with(' ') {
                    fixed.push(' ');
                }
                fixed.push('=');
            }
            if c == '@' {
                while fixed.ends_with(' ') {
                    fixed.pop();
                }
                fixed.push_str(" @ ");
                while chars.peek() == Some(&' ') {
                    chars.next();
                }
                continue;
            }
            fixed.push(c);
        }
        out.push_str(&fixed);
    }
    out
}

thread_local! {
    /// Set while this thread prints, so the printer's panic stays quiet.
    static PRINTING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Prints a file. A construct the printer has no form for is an error
/// that names the file, not a panic.
fn print(file: &syn::File, place: &str) -> Result<String, String> {
    static QUIET: std::sync::Once = std::sync::Once::new();
    QUIET.call_once(|| {
        let report = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if !PRINTING.with(std::cell::Cell::get) {
                report(info);
            }
        }));
    });
    PRINTING.with(|printing| printing.set(true));
    let printed =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| prettyplease::unparse(file)));
    PRINTING.with(|printing| printing.set(false));
    printed.map_err(|_| {
        format!("{place}: holds syntax the printer cannot write back. Port this file by hand")
    })
}

/// The Pinocchio release of the crate being translated, read when the
/// crate turns out to be a Pinocchio program.
type Release<'a> = &'a dyn Fn() -> Result<Option<pinocchio::Version>, String>;

/// A file that calls a layout's tail methods needs the trait that has them,
/// `<Layout>AccountTailExt`, and one that names the tail type needs
/// `<Layout>Tail`: Hopper's `#[account]` declares both next to the layout.
/// Each is imported from the layout's module, unless the file declares the
/// layout at its top, which a `use super::*` below it reaches, or already
/// imports the name.
fn tail_imports(items: &mut Vec<Item>, notes: &mut Notes, facts: &Facts, here: &[String]) {
    /// The paths of the globs a `use` imports, each up to its `*`.
    fn globs(tree: &UseTree, prefix: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
        match tree {
            UseTree::Path(p) => {
                prefix.push(p.ident.to_string());
                globs(&p.tree, prefix, out);
                prefix.pop();
            }
            UseTree::Glob(_) => out.push(prefix.clone()),
            UseTree::Group(g) => {
                for item in &g.items {
                    globs(item, prefix, out);
                }
            }
            UseTree::Name(_) | UseTree::Rename(_) => {}
        }
    }
    let traits = std::mem::take(&mut notes.tails);
    let types = std::mem::take(&mut notes.tail_types);
    let mut imported = BTreeSet::new();
    // The modules whose every item a glob brings in, from the crate root.
    let mut globbed: Vec<Vec<String>> = Vec::new();
    for item in items.iter() {
        if let Item::Use(u) = item {
            let mut bound = Vec::new();
            leaves(&u.tree, &mut Vec::new(), &mut bound);
            imported.extend(bound.into_iter().map(|(_, _, binds)| binds));
            let mut found = Vec::new();
            globs(&u.tree, &mut Vec::new(), &mut found);
            for path in found {
                let mut module = here.to_vec();
                let mut rest = path.as_slice();
                match rest.first().map(String::as_str) {
                    Some("crate") => {
                        module.clear();
                        rest = &rest[1..];
                    }
                    Some("self") => rest = &rest[1..],
                    _ => {}
                }
                while rest.first().is_some_and(|first| first == "super") {
                    module.pop();
                    rest = &rest[1..];
                }
                module.extend(rest.iter().cloned());
                globbed.push(module);
            }
        }
    }
    let wanted = traits
        .iter()
        .map(|layout| (layout, format!("{layout}AccountTailExt")))
        .chain(types.iter().map(|layout| (layout, format!("{layout}Tail"))));
    let mut uses: Vec<Item> = Vec::new();
    for (layout, name) in wanted {
        let Some(module) = facts.modules_of.get(layout) else {
            continue;
        };
        if module.as_slice() == here || imported.contains(&name) || globbed.contains(module) {
            continue;
        }
        let segments = module.iter().map(|m| format_ident!("{m}"));
        let name = format_ident!("{name}");
        uses.push(parse_quote!(use crate::#(#segments::)*#name;));
    }
    let at = items
        .iter()
        .rposition(|item| matches!(item, Item::Use(_)))
        .map_or(0, |at| at + 1);
    for (offset, item) in uses.into_iter().enumerate() {
        items.insert(at + offset, item);
    }
}

/// The same, for files already read: each path is relative to `src`.
fn translate_files(
    src: &Path,
    files: Vec<(PathBuf, String)>,
    release: Release<'_>,
) -> Result<Translation, String> {
    let mut parsed = Vec::new();
    for (relative, body) in files {
        let file = syn::parse_file(&body).map_err(|e| located(&src.join(&relative), &e))?;
        // A span of this parse: it tells the tokens that came from this
        // file once the port is printed.
        let reference = file.to_token_stream().into_iter().next().map(|t| t.span());
        parsed.push((relative, file, body, reference));
    }
    let mut facts = Facts::default();
    for (relative, file, ..) in &parsed {
        declare(&file.items, &mut facts, &file_module(relative));
    }
    promote_borsh(&mut facts);
    for (_, file, ..) in &parsed {
        sent_events(file, &mut facts);
    }
    in_place_fields(&mut facts);
    tails(&mut facts);
    // Anchor's nested accounts structs, written out before any fact about
    // a context is gathered.
    let flattened = if !facts.quasar && facts.roots.contains("anchor_lang") {
        let mut files: Vec<&mut syn::File> = parsed.iter_mut().map(|(_, file, ..)| file).collect();
        composite::flatten(&mut files, &facts)
    } else {
        Vec::new()
    };
    for (_, file, ..) in &parsed {
        bind_contexts(&file.items, &mut facts);
    }
    for (_, file, ..) in &parsed {
        bind_methods(&file.items, &mut facts);
    }
    for (_, file, ..) in &parsed {
        loader_helpers(&file.items, &mut facts);
    }
    for (_, file, ..) in &parsed {
        zero_copy_loads(&file.items, &mut facts);
    }
    settle_loads(&mut facts);
    let anchor = facts
        .roots
        .iter()
        .any(|root| matches!(root.as_str(), "anchor_lang" | "anchor_spl"));
    if !anchor && !facts.quasar && !facts.program {
        let files: Vec<&syn::File> = parsed.iter().map(|(_, file, ..)| file).collect();
        if !facts.roots.contains("pina") && pinocchio::is_pinocchio(&files) {
            return pinocchio::translate(src, parsed, release()?);
        }
        let found = if facts.roots.contains("pina") {
            Some("Pina")
        } else if facts.roots.contains("solana_program") {
            Some("solana-program")
        } else {
            None
        };
        return Err(match found {
            Some(found) => format!(
                "{} holds a {found} program. This command reads Anchor, Quasar and Pinocchio programs: docs/FROM_PINOCCHIO.md moves a {found} program by hand",
                src.display()
            ),
            None => format!(
                "no Anchor, Quasar or Pinocchio import under {}. This command reads Anchor, Quasar and Pinocchio programs",
                src.display()
            ),
        });
    }
    if facts.contexts.is_empty() {
        return Err(format!(
            "no `#[derive(Accounts)]` struct under {}. This command reads Anchor and Quasar programs",
            src.display()
        ));
    }
    let mut notes = Notes::default();
    for (place, note) in flattened {
        notes.add(&place, note);
    }
    let mut alloc = false;
    for (_, file, ..) in &mut parsed {
        alloc |= std_collections(&mut file.items, &mut notes);
    }
    let mut files = Vec::new();
    let mut handlers = 0;
    let mut required = 0;
    for (relative, mut file, body, reference) in parsed {
        let original = resolved_names(&file.items);
        let removed = items(&mut file.items, &facts, &mut notes, &mut handlers);
        tail_imports(&mut file.items, &mut notes, &facts, &file_module(&relative));
        let mut literals = PodLiterals::new(&facts);
        literals.visit_file_mut(&mut file);
        let mut paths = Paths::new(&facts);
        paths.visit_file_mut(&mut file);
        Sizes { facts: &facts }.visit_file_mut(&mut file);
        allocations(&file.items, &mut notes);
        tidy_uses(&mut file.items, &original);
        let place = relative.display().to_string().replace('\\', "/");
        for name in &literals.kept {
            notes.add(&place, format!("a constant `{name} {{ .. }}` gives an array field native values, and its field holds wire values now. A constant cannot call `.map(Into::into)`: write the array's elements out, each as `WireU64::new(..)` or the wire type its field holds"));
        }
        if !paths.std.is_empty() {
            let modules: Vec<String> = paths.std.iter().map(|m| format!("`std::{m}`")).collect();
            notes.add(
                &place,
                format!(
                    "uses {}, which a no_std program does not have",
                    modules.join(", ")
                ),
            );
        }
        if !paths.missing.is_empty() {
            let missing: Vec<String> = paths
                .missing
                .iter()
                .map(|m| format!("`AuthorityType::{m}`"))
                .collect();
            notes.add(&place, format!("{} is left as written: `hopper::token::SetAuthority` sets the four authorities SPL Token has (`MintTokens`, `FreezeAccount`, `AccountOwner`, `CloseAccount`), and Hopper has no builder for a Token-2022 extension's authority", missing.join(", ")));
        }
        if relative == Path::new("lib.rs") {
            file.attrs.retain(|attr| {
                let attr = text(attr);
                let unsafe_code = attr.contains("unsafe_code")
                    && (attr.starts_with("#![forbid") || attr.starts_with("#![deny"));
                if unsafe_code {
                    notes.add(&place, format!("`{attr}` is not carried over: the layouts Hopper generates implement unsafe traits in this crate"));
                }
                attr != "#![no_std]" && !unsafe_code
            });
            file.attrs
                .push(parse_quote!(#![cfg_attr(target_os = "solana", no_std)]));
            file.items.insert(
                0,
                parse_quote!(
                    use hopper::prelude::*;
                ),
            );
            file.items
                .insert(1, parse_quote!(hopper::nostd_runtime!();));
            // `alloc` in every module of the crate, for the collections
            // written as its.
            if alloc {
                file.items.insert(
                    0,
                    parse_quote!(
                        extern crate alloc;
                    ),
                );
            }
            if sends_text_events(&facts) {
                file.items.extend(event_bytes());
            }
        } else if removed && !imports_prelude(&file.items) && needs_prelude(&file.items) {
            file.items.insert(
                0,
                parse_quote!(
                    use hopper::prelude::*;
                ),
            );
        }
        required += notes.emit_required(&mut file);
        let printed = attribute_tokens(&print(&file, &place)?);
        let printed = layout::generics(&layout::chains(&layout::macros(&layout::attributes(
            &printed,
        ))));
        let printed = match reference {
            Some(reference) => match comments::carry(&body, &file, &printed, reference) {
                Some(carried) => carried,
                None => {
                    notes.add(&place, "its comments that are not doc comments are left out: the translator could not place them without changing the code");
                    printed
                }
            },
            None => printed,
        };
        files.push((relative, printed));
    }
    if handlers == 0 {
        return Err(format!(
            "no handler under {}: a `pub fn` in the `#[program]` module that takes `Context<..>` or `Ctx<..>`",
            src.display()
        ));
    }
    Ok(Translation {
        files,
        notes: notes.lines,
        required,
        handlers,
        features: notes.features.iter().map(|f| (*f).to_owned()).collect(),
        pinocchio: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text without whitespace, so a check does not depend on where
    /// the printer breaks lines.
    fn squeeze(text: &str) -> String {
        let bare: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        bare.replace(",)", ")")
            .replace(",}", "}")
            .replace(",]", "]")
    }

    /// Translates one file. Every file written parses back as Rust.
    fn run(source: &str) -> Result<Translation, String> {
        let translation = translate_files(
            Path::new("src"),
            vec![(PathBuf::from("lib.rs"), source.to_owned())],
            &|| Ok(Some(pinocchio::Version::Twelve)),
        )?;
        for (path, text) in &translation.files {
            if let Err(e) = syn::parse_file(text) {
                panic!("{} does not parse back: {e}\n{text}", path.display());
            }
        }
        Ok(translation)
    }

    fn file(translation: &Translation, name: &str) -> String {
        let (_, text) = translation
            .files
            .iter()
            .find(|(path, _)| path == Path::new(name))
            .expect("file");
        text.clone()
    }

    fn lib(translation: &Translation) -> String {
        file(translation, "lib.rs")
    }

    /// A piece that ends a list loses its trailing comma when squeezed.
    #[track_caller]
    fn has(text: &str, piece: &str) {
        let squeezed = squeeze(piece);
        assert!(
            squeeze(text).contains(squeezed.trim_end_matches(',')),
            "missing `{piece}` in\n{text}"
        );
    }

    #[track_caller]
    fn lacks(text: &str, piece: &str) {
        assert!(
            !squeeze(text).contains(&squeeze(piece)),
            "unexpected `{piece}` in\n{text}"
        );
    }

    #[track_caller]
    fn noted(translation: &Translation, place: &str, piece: &str) {
        assert!(
            translation
                .notes
                .iter()
                .any(|n| n.starts_with(&format!("- `{place}`:")) && n.contains(piece)),
            "no note on `{place}` with `{piece}` in {:#?}",
            translation.notes
        );
    }

    #[test]
    fn private_readers_of_a_single_nested_layout_keep_the_outer_checks() {
        let source = r#"
use anchor_lang::prelude::*;
#[program]
pub mod sample {
    use super::*;
    pub fn read(ctx: Context<Check>) -> Result<()> { inspect(&ctx.accounts.hold) }
}
fn inspect(group: &Group) -> Result<()> {
    require!(group.pool.total > 0, ProgramError::InvalidArgument);
    Ok(())
}
#[derive(Accounts)]
pub struct Check<'info> { pub hold: Group<'info> }
#[derive(Accounts)]
pub struct Group<'info> {
    pub actor: Signer<'info>,
    #[account(has_one = actor)]
    pub pool: Account<'info,Pool>,
}
#[account]
pub struct Pool { pub actor: Pubkey, pub total: u64 }
"#;
        let result = lib(&run(source).unwrap());
        has(&result, "fn inspect(group: &Pool)");
        has(&result, "inspect(&ctx.accounts.hold_pool)");
        has(&result, "group.total.get()");
        has(&result, "hold_actor: Signer<'info>");
        has(
            &result,
            "hold_pool.load::<Pool>()?.actor == *hold_actor.address()",
        );
        for other in [
            source.replace("Ok(())", "let _key = group.actor.key(); Ok(())"),
            source.replace(
                "inspect(&ctx.accounts.hold)",
                "let f = inspect; f(&ctx.accounts.hold)",
            ),
            source.replace("fn inspect", "pub fn inspect"),
            source
                .replace("&Group", "&mut Group")
                .replace("&ctx.accounts.hold", "&mut ctx.accounts.hold"),
        ] {
            lacks(&lib(&run(&other).unwrap()), "group: &Pool");
        }
        let indirect = translate_files(
            Path::new("src"),
            vec![
                (PathBuf::from("lib.rs"), source.into()),
                (
                    PathBuf::from("other.rs"),
                    "use super::inspect as lookup;".into(),
                ),
            ],
            &|| Ok(Some(pinocchio::Version::Twelve)),
        )
        .unwrap();
        lacks(&lib(&indirect), "group: &Pool");
    }

    #[test]
    fn grouped_constraints_cannot_partially_disappear() {
        for constraint in [
            "token(mint = payer, frozen)",
            "init(payer = payer, extra_guard)",
            "close(recipient = payer)",
        ] {
            let source = r#"
use anchor_lang::prelude::*;
#[program]
pub mod demo {
    use super::*;
    pub fn read(_ctx: Context<Read>) -> Result<()> { Ok(()) }
}
#[derive(Accounts)]
pub struct Read<'info> {
    #[account(GROUP)]
    pub vault: UncheckedAccount<'info>,
    pub payer: Signer<'info>,
}
"#
            .replace("GROUP", constraint);
            let port = run(&source).unwrap();
            assert_eq!(port.required, 1);
            noted(&port, "Read.vault", "Build blocked");
            has(&lib(&port), "compile_error!");
        }
    }

    #[test]
    fn constraints_that_would_disappear_are_build_errors() {
        let port = run(r#"
use anchor_lang::prelude::*;
#[program]
pub mod sample {
    use super::*;
    pub fn read(_ctx: Context<Read>) -> Result<()> { Ok(()) }
}
#[derive(Accounts)]
pub struct Read<'info> {
    #[account(extensions::group_pointer::authority = authority)]
    pub mint: InterfaceAccount<'info, Mint>,
    pub authority: Signer<'info>,
    pub foreign: Account<'info, ExternalPool>,
    pub history: Sysvar<'info, OtherHistory>,
}
"#)
        .unwrap();
        let source = lib(&port);
        assert_eq!(port.required, 3, "{source}");
        assert_eq!(source.matches("compile_error!").count(), 3);
        for field in ["Read.mint", "Read.foreign", "Read.history"] {
            noted(&port, field, "Build blocked");
            has(&source, field);
        }
        has(&source, "hopper::token::require_initialized_mint(mint)?");
        has(&source, "pub authority: Signer<'info>");
    }

    #[test]
    fn a_load_init_cannot_become_a_write_to_an_existing_account() {
        let source = r#"
use anchor_lang::prelude::*;
#[program]
pub mod vault {
    use super::*;
    pub fn start(ctx: Context<Start>) -> Result<()> {
        let mut state = ctx.accounts.state.load_init()?;
        state.total = 1;
        Ok(())
    }
}
#[account(zero_copy)]
pub struct StateData { pub total: u64 }
#[derive(Accounts)]
pub struct Start<'info> {
    #[account(mut)]
    pub state: AccountLoader<'info, StateData>,
}
"#;
        let bad = run(source).unwrap();
        assert_eq!(bad.required, 1);
        noted(&bad, "Start.state", "load_init()");
        has(&lib(&bad), "compile_error!");
        let valid = run(&source.replace("#[account(mut)]", "#[account(zero)]")).unwrap();
        assert_eq!(valid.required, 0);
        lacks(&lib(&valid), "compile_error!");
    }

    const LEDGER: &str = r#"
use anchor_lang::prelude::*;

declare_id!("Ledger1111111111111111111111111111111111111");

#[program]
pub mod ledger {
    use super::*;

    pub fn open(ctx: Context<Open>) -> Result<()> {
        let ledger = &mut ctx.accounts.ledger;
        ledger.owner = ctx.accounts.owner.key();
        ledger.entries = 0;
        ledger.bump = ctx.bumps.ledger;
        Ok(())
    }

    pub fn record(ctx: Context<Record>, weight: u32) -> Result<()> {
        require!(weight > 0, LedgerError::Empty);
        ctx.accounts.ledger.entries = ctx
            .accounts
            .ledger
            .entries
            .checked_add(1)
            .ok_or(LedgerError::Full)?;
        ctx.accounts.ledger.weight += weight;
        Ok(())
    }

    pub fn fund(ctx: Context<Fund>, lamports: u64) -> Result<()> {
        system_program::transfer(
            CpiContext::new(
                ctx.accounts.system_program.to_account_info(),
                system_program::Transfer {
                    from: ctx.accounts.owner.to_account_info(),
                    to: ctx.accounts.ledger.to_account_info(),
                },
            ),
            lamports,
        )
    }

    pub fn refund(ctx: Context<Refund>, lamports: u64) -> Result<()> {
        ctx.accounts.ledger.sub_lamports(lamports)?;
        ctx.accounts.owner.add_lamports(lamports)?;
        Ok(())
    }
}

#[account]
pub struct Ledger {
    pub owner: Pubkey,
    pub entries: u64,
    pub weight: u32,
    pub bump: u8,
}

#[derive(Accounts)]
pub struct Open<'info> {
    #[account(mut)]
    pub owner: Signer<'info>,
    #[account(init, payer = owner, space = 8 + 32 + 8 + 4 + 1, seeds = [b"ledger", owner.key().as_ref()], bump)]
    pub ledger: Account<'info, Ledger>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Record<'info> {
    pub owner: Signer<'info>,
    #[account(mut, has_one = owner, seeds = [b"ledger", owner.key().as_ref()], bump = ledger.bump)]
    pub ledger: Account<'info, Ledger>,
}

#[derive(Accounts)]
pub struct Fund<'info> {
    #[account(mut)]
    pub owner: Signer<'info>,
    #[account(mut, has_one = owner)]
    pub ledger: Account<'info, Ledger>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Refund<'info> {
    #[account(mut)]
    pub owner: Signer<'info>,
    #[account(mut, has_one = owner, close = owner)]
    pub ledger: Account<'info, Ledger>,
}

#[error_code]
pub enum LedgerError {
    #[msg("nothing to record")]
    Empty,
    #[msg("the ledger is full")]
    Full,
}
"#;

    #[test]
    fn an_anchor_program_becomes_a_hopper_program() {
        let translation = run(LEDGER).unwrap();
        let text = lib(&translation);
        // State: addresses and wide integers in Hopper's forms, the bump
        // a context reads marked on the layout.
        has(&text, "#[account] pub struct Ledger { pub owner: Address,");
        has(&text, "#[bump] pub bump: u8 }");
        // Contexts. The hand-counted size is Anchor's, so it goes.
        has(&text, "#[account(init, payer = owner, seeds = [b\"ledger\", owner], bump)] pub ledger: StateMut<'info, Ledger>,");
        has(&text, "#[account(has_one = owner, seeds = [b\"ledger\", owner], bump = stored)] pub ledger: StateMut<'info, Ledger>,");
        has(
            &text,
            "#[account(has_one = owner, close = owner)] pub ledger: StateMut<'info, Ledger>,",
        );
        has(&text, "pub system_program: Program<'info, System>,");
        noted(
            &translation,
            "Open.ledger",
            "`space = 8 + 32 + 8 + 4 + 1` is dropped",
        );
        noted(&translation, "Refund.ledger", "keeps its owner and length");
        // Handlers: one tag each, in declaration order.
        has(
            &text,
            "#[instruction(0)] pub fn open(ctx: Ctx<Open>) -> ProgramResult",
        );
        has(
            &text,
            "#[instruction(1)] pub fn record(ctx: Ctx<Record>, weight: u32) -> ProgramResult",
        );
        assert_eq!(translation.handlers, 4);
        // Bodies.
        has(&text, "ledger.owner = *ctx.accounts.owner.key();");
        has(
            &text,
            ".entries.checked_add_assign(1).map_err(|_| LedgerError::Full)?;",
        );
        has(
            &text,
            "require!(weight > 0, ProgramError::from(LedgerError::Empty));",
        );
        has(&text, "let value = ctx.accounts.ledger.weight.get() + weight; ctx.accounts.ledger.weight.set(value)");
        has(&text, "hopper::system::Transfer { from: ctx.accounts.owner.as_account(), to: ctx.accounts.ledger.release(), lamports, }.invoke()");
        has(&text, "transfer_lamports(ctx.accounts.ledger.as_account(), ctx.accounts.owner.as_account(), lamports)?;");
        // Errors keep Anchor's numbers.
        has(&text, "#[hopper::error_code] #[repr(u32)] #[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum LedgerError { #[msg(\"nothing to record\")] Empty = 6000, #[msg(\"the ledger is full\")] Full = 6001,");
        has(&text, "hopper::declare_id!(");
        has(&text, "#![cfg_attr(target_os = \"solana\", no_std)] use hopper::prelude::*; hopper::nostd_runtime!();");
        assert!(!text.contains("anchor_lang"), "{text}");
        assert!(!text.contains("Pubkey"), "{text}");
    }

    const TALLY: &str = r#"
#![no_std]

use quasar_lang::prelude::*;

declare_id!("Ta11y11111111111111111111111111111111111111");

#[account(discriminator = 7)]
#[seeds(b"tally", owner: Address)]
pub struct Tally {
    pub bump: u8,
    pub owner: Address,
    pub count: u64,
    pub limit: u32,
}

#[derive(InstructionData)]
pub struct Limit {
    pub limit: u32,
}

#[derive(Accounts)]
pub struct Open {
    #[account(mut)]
    pub owner: Signer,
    #[account(init(payer = owner), seeds(owner))]
    pub tally: Pda<Account<Tally>>,
    pub system_program: Program<SystemProgram>,
}

#[derive(Accounts)]
pub struct Count {
    pub owner: Signer,
    #[account(mut, has_one(owner), seeds(owner, bump = tally.bump()))]
    pub tally: Pda<Account<Tally>>,
}

#[program]
mod tally {
    use super::*;

    #[instruction(0)]
    pub fn open(mut ctx: Ctx<Open, Limit>) -> Result<()> {
        let owner = *ctx.accounts.owner.address();
        let bump = ctx.accounts.tally.bump();
        ctx.accounts.tally.set_inner(&Tally {
            bump,
            owner,
            count: 0,
            limit: ctx.data.limit,
        })?;
        Ok(())
    }

    #[instruction(1)]
    pub fn count(mut ctx: Ctx<Count>) -> Result<()> {
        let Count { tally, .. } = &mut ctx.accounts;
        let next = tally
            .count()
            .checked_add(1)
            .ok_or(ProgramError::ArithmeticOverflow)?;
        require!(next <= tally.limit() as u64, ProgramError::InvalidArgument);
        tally.set_count(next)?;
        Ok(())
    }
}
"#;

    #[test]
    fn a_quasar_program_becomes_a_hopper_program() {
        let translation = run(TALLY).unwrap();
        let text = lib(&translation);
        // The number and the bump field carry over. The seed recipe moves
        // to the contexts.
        has(
            &text,
            "#[account(discriminator = 7)] pub struct Tally { #[bump] pub bump: u8,",
        );
        assert!(!text.contains("#[seeds"), "{text}");
        has(&text, "#[account(init, payer = owner, seeds = [b\"tally\", owner], bump)] pub tally: StateMut<'info, Tally>,");
        has(&text, "#[account(has_one = owner, seeds = [b\"tally\", owner], bump = stored)] pub tally: StateMut<'info, Tally>,");
        // The argument struct becomes the handler's arguments.
        has(
            &text,
            "#[instruction(0)] pub fn open(ctx: Ctx<Open>, limit: u32) -> ProgramResult",
        );
        assert!(!text.contains("InstructionData"), "{text}");
        // A created account's bump is the one the bind found, and
        // `set_inner` takes every field in declaration order.
        has(&text, "let bump = ctx.bumps.tally;");
        has(&text, "let owner = *ctx.accounts.owner.address();");
        has(
            &text,
            "ctx.accounts.tally.set_inner(bump, owner, 0, limit)?;",
        );
        // Accessors read the field, setters write it.
        has(
            &text,
            "let next = ctx.accounts.tally.count.get().checked_add(1)",
        );
        has(&text, "require!(next <= ctx.accounts.tally.limit.get() as u64, ProgramError::InvalidArgument);");
        has(&text, "ctx.accounts.tally.count.set(next);");
        assert!(!text.contains("quasar_lang"), "{text}");
        assert!(translation.notes.is_empty(), "{:?}", translation.notes);
    }

    #[test]
    fn a_crate_of_another_framework_is_refused() {
        // A Pinocchio crate is read by its own front end, which needs a
        // function that takes the accounts.
        let error = run("use pinocchio::account::AccountView;\nfn main() {}\n")
            .err()
            .expect("refused");
        assert!(
            error.contains("no function under src takes the accounts"),
            "{error}"
        );
        // Pina names its contexts as Anchor does.
        let error = run("use pina::*;\n#[derive(Accounts, Debug)]\npub struct Open<'a> { pub owner: &'a AccountView }\n")
            .err()
            .expect("refused");
        assert!(error.contains("holds a Pina program"), "{error}");
        let error = run("use anchor_lang::prelude::*;\nfn helper() {}\n")
            .err()
            .expect("refused");
        assert!(error.contains("no `#[derive(Accounts)]`"), "{error}");
    }

    #[test]
    fn a_file_that_does_not_parse_is_named_with_its_line() {
        let error = translate_files(
            Path::new("src"),
            vec![(PathBuf::from("state.rs"), "\npub struct {".to_owned())],
            &|| Ok(None),
        )
        .err()
        .expect("refused");
        assert!(error.contains("state.rs:2:12"), "{error}");
    }

    #[test]
    fn attribute_operators_are_joined_again() {
        assert_eq!(
            attribute_tokens("    #[account(constraint = a = = b@E::X)]\n    pub a: u8,\n"),
            "    #[account(constraint = a == b @ E::X)]\n    pub a: u8,\n"
        );
        assert_eq!(
            attribute_tokens("#[account(\n    constraint = *v.address()= = k,\n)]\nfn f() { let s = \"= =\"; }\n"),
            "#[account(\n    constraint = *v.address() == k,\n)]\nfn f() { let s = \"= =\"; }\n"
        );
        assert_eq!(
            attribute_tokens("#[msg(\"a = = b\")]\n"),
            "#[msg(\"a = = b\")]\n"
        );
    }

    #[test]
    fn a_bump_the_caller_passes_is_checked_against_the_canonical_one() {
        let source = LEDGER
            .replace(
                "pub fn open(ctx: Context<Open>) -> Result<()> {",
                "pub fn open(ctx: Context<Open>, bump: u8) -> Result<()> {",
            )
            .replace(
                "#[derive(Accounts)]\npub struct Open<'info> {",
                "#[derive(Accounts)]\n#[instruction(bump: u8)]\npub struct Open<'info> {",
            )
            .replace(
                "seeds = [b\"ledger\", owner.key().as_ref()], bump)]\n    pub ledger: Account<'info, Ledger>,\n    pub system_program",
                "seeds = [b\"ledger\", owner.key().as_ref()], bump = bump)]\n    pub ledger: Account<'info, Ledger>,\n    pub system_program",
            );
        let translation = run(&source).unwrap();
        let text = lib(&translation);
        has(&text, "#[account(init, payer = owner, seeds = [b\"ledger\", owner], bump)] pub ledger: StateMut<'info, Ledger>,");
        has(&text, "pub fn open(ctx: Ctx<Open>, bump: u8) -> ProgramResult { require_eq!(bump, ctx.bumps.ledger, ProgramError::InvalidSeeds);");
        noted(
            &translation,
            "open",
            "other than the canonical bump of `ledger`",
        );
    }

    #[test]
    fn instruction_numbers_the_original_wrote_are_kept() {
        let source = TALLY
            .replace("#[instruction(1)]", "#[instruction([1, 9])]")
            .replace(
                "#[instruction(0)]",
                "pub fn helper(ctx: Ctx<Count>) -> Result<()> {\n        Ok(())\n    }\n\n    #[instruction(0)]",
            );
        let text = lib(&run(&source).unwrap());
        has(
            &text,
            "#[instruction(discriminator = [1, 9])] pub fn count(",
        );
        // Quasar does not make an unnumbered function an instruction.
        has(
            &text,
            "pub fn helper(ctx: CountCtx<'_, '_>) -> ProgramResult",
        );
        // Anchor numbers every handler; the positional numbers go around
        // the ones written.
        let source = LEDGER.replace(
            "pub fn record(",
            "#[instruction(discriminator = 0)]\n    pub fn record(",
        );
        let text = lib(&run(&source).unwrap());
        has(&text, "#[instruction(1)] pub fn open(");
        has(&text, "#[instruction(0)] pub fn record(");
        has(&text, "#[instruction(2)] pub fn fund(");
    }

    #[test]
    fn quasar_events_constants_and_arguments_carry_over() {
        let source = TALLY
            .replace(
                "#[derive(InstructionData)]",
                "#[event(discriminator = 4)]\npub struct Opened {\n    pub limit: u32,\n}\n\n#[constant]\npub const MAX: u32 = 9;\n\n#[derive(InstructionData)]",
            )
            .replace(
                "let owner = *ctx.accounts.owner.address();",
                "let Limit { limit } = ctx.data;\n        let owner = *ctx.accounts.owner.address();",
            )
            .replace("limit: ctx.data.limit,", "limit,");
        let translation = run(&source).unwrap();
        let text = lib(&translation);
        has(&text, "#[hopper::pod] #[hopper::event(tag = 4)] #[derive(Clone, Copy)] #[repr(C)] pub struct Opened { pub limit: WireU32, }");
        has(&text, "#[hopper::constant] pub const MAX: u32 = 9;");
        has(
            &text,
            "pub fn open(ctx: Ctx<Open>, limit: u32) -> ProgramResult",
        );
        lacks(&text, "ctx.data");
        has(
            &text,
            "ctx.accounts.tally.set_inner(bump, owner, 0, limit)?;",
        );
    }

    #[test]
    fn events_become_tagged_events() {
        let source = LEDGER.replace(
            "require!(weight > 0, LedgerError::Empty);",
            "require!(weight > 0, LedgerError::Empty);\n        emit!(Recorded { weight, by: ctx.accounts.owner.key() });",
        ) + "\n#[event]\npub struct Recorded {\n    pub weight: u32,\n    pub by: Pubkey,\n}\n";
        let translation = run(&source).unwrap();
        let text = lib(&translation);
        has(&text, "#[hopper::pod] #[hopper::event] #[derive(Clone, Copy)] #[repr(C)] pub struct Recorded { pub weight: WireU32, pub by: Address, }");
        has(&text, "hopper::events::emit_event_tagged(Recorded::EVENT_TAG, &Recorded { weight: weight.into(), by: *ctx.accounts.owner.key(), })?;");
        noted(&translation, "Recorded", "tagged event");
    }

    /// A program that leans on what the translator must not get wrong.
    const VAULT: &str = r#"
#![forbid(unsafe_code)]
//! A vault.

use anchor_lang::prelude::*;
use anchor_spl::token::{Token, TokenAccount};
use std::mem::size_of;

declare_id!("Vau1t11111111111111111111111111111111111111");

#[program]
pub mod vault {
    use super::*;

    pub fn deposit(ctx: Context<Deposit>, amount: u64) -> Result<()> {
        require_eq!(ctx.accounts.vault.open || ctx.accounts.vault.locked, true);
        require_gte!(ctx.accounts.vault.balance, amount, VaultError::Low);
        ctx.accounts.vault.open = true;
        if !ctx.accounts.vault.locked {
            ctx.accounts.vault.balance |= amount;
        }
        let pending = &mut ctx.accounts.vault.pending;
        ctx.accounts.vault.set_threshold(amount)?;
        let total = 8 + Vault::INIT_SPACE;
        msg!("{}", total);
        Ok(())
    }

    pub fn withdraw(ctx: Context<Withdraw>, amount: u64) -> Result<()> {
        system_program::transfer(
            CpiContext::new_with_signer(
                ctx.accounts.system_program.to_account_info(),
                system_program::Transfer {
                    from: ctx.accounts.purse.to_account_info(),
                    to: ctx.accounts.user.to_account_info(),
                },
                &[&[b"purse", ctx.accounts.user.key().as_ref(), &[ctx.bumps.purse]]],
            ),
            amount,
        )?;
        ctx.accounts.vault.sub_lamports(amount)?;
        ctx.accounts.user.add_lamports(amount - 1)?;
        ctx.accounts.vault.set_inner(Vault { balance: 0, ..Default::default() });
        Ok(())
    }
}

#[account]
#[derive(InitSpace, Default)]
pub struct Vault {
    pub owner: Pubkey,
    pub balance: u64,
    pub pending: u64,
    pub open: bool,
    pub locked: bool,
    pub threshold: u64,
}

impl Vault {
    pub const LEN: usize = 8 + 32;
    pub fn set_threshold(&mut self, threshold: u64) -> Result<()> {
        require!(threshold > 0, VaultError::Low);
        self.threshold = threshold;
        Ok(())
    }
}

#[derive(Accounts)]
pub struct Deposit<'info> {
    #[account(mut @ VaultError::Low, signer)]
    pub user: AccountInfo<'info>,
    #[account(mut, owner = crate::ID, constraint = vault.balance > 0 @ VaultError::Low)]
    pub vault: Account<'info, Vault>,
    #[account(token::mint = vault.owner, token::authority = user)]
    pub user_ta: Account<'info, TokenAccount>,
    pub token_program: Program<'info, Token>,
}

#[derive(Accounts)]
pub struct Withdraw<'info> {
    #[account(mut)]
    pub user: Signer<'info>,
    #[account(mut, seeds = [b"purse", user.key().as_ref()], bump)]
    pub purse: SystemAccount<'info>,
    #[account(mut, address = vault.owner @ VaultError::Low)]
    pub vault: Account<'info, Vault>,
    pub system_program: Program<'info, System>,
}

#[error_code(offset = 7000)]
pub enum VaultError {
    Low,
    High = 10,
    Higher,
}
"#;

    #[test]
    fn what_would_change_meaning_is_kept_or_named() {
        let translation = run(VAULT).unwrap();
        let text = lib(&translation);
        // A bool is a wire value.
        has(&text, "ctx.accounts.vault.open.set(true);");
        has(&text, "if !ctx.accounts.vault.locked.get() {");
        // Every compound operator works out the value before the write.
        has(&text, "let value = ctx.accounts.vault.balance.get() | amount; ctx.accounts.vault.balance.set(value)");
        // Each operand of a comparison stays whole, and the default
        // error keeps Anchor's number.
        has(&text, "require_eq!(ctx.accounts.vault.open.get() || ctx.accounts.vault.locked.get(), true, ProgramError::Custom(2501));");
        has(&text, "require_gte!(ctx.accounts.vault.balance.get(), amount, ProgramError::from(VaultError::Low));");
        // A field borrowed `&mut` is left for the author.
        has(&text, "let pending = &mut ctx.accounts.vault.pending;");
        noted(
            &translation,
            "deposit",
            "`&mut ctx.accounts.vault.pending` is left as written",
        );
        // The program's own method is called, not bypassed.
        has(&text, "ctx.accounts.vault.set_threshold(amount)?;");
        has(&text, "self.threshold.set(threshold);");
        has(
            &text,
            "require!(threshold > 0, ProgramError::from(VaultError::Low));",
        );
        noted(&translation, "Vault::LEN", "collides");
        // Anchor's sizes in Hopper's terms.
        has(&text, "let total = Vault::LEN;");
        // A signed transfer signs with the PDA's declared seeds.
        has(&text, "ctx.sign_as_purse(|signers| { hopper::system::Transfer { from: ctx.accounts.purse.as_account(), to: ctx.accounts.user.as_account(), lamports: amount, }.invoke_signed(signers) })?;");
        noted(
            &translation,
            "withdraw",
            "signs with the seeds declared on `purse`",
        );
        // Lamport steps of different amounts are no move: each sets its
        // balance, checked as Anchor's `sub_lamports` and `add_lamports`.
        has(&text, "ctx.accounts.vault.as_account().set_lamports(ctx.accounts.vault.as_account().lamports().checked_sub(amount).ok_or(ProgramError::ArithmeticOverflow)?)?;");
        has(&text, "ctx.accounts.user.as_account().set_lamports(ctx.accounts.user.as_account().lamports().checked_add(amount - 1).ok_or(ProgramError::ArithmeticOverflow)?)?;");
        // `..rest` would drop fields: left.
        has(
            &text,
            "ctx.accounts.vault.set_inner(Vault { balance: 0, ..Default::default() });",
        );
        noted(
            &translation,
            "withdraw",
            "`set_inner(T { .., ..rest })` is left as written",
        );
        // Contexts: `mut @ err` keeps `mut`, `signer` stays, the owner is
        // the program's own, a constraint reads the account's data.
        has(
            &text,
            "#[account(mut, signer)] pub user: UncheckedAccount<'info>,",
        );
        noted(&translation, "Deposit.user", "`mut @ ..`");
        has(&text, "#[account(constraint = vault.load::<Vault>()?.balance.get() > 0 @ VaultError::Low)] pub vault: StateMut<'info, Vault>,");
        // The token checks read the account under SPL Token, which checks
        // its owner.
        has(&text, "#[account(token::mint = vault.load::<Vault>()?.owner, token::authority = user, constraint = { hopper::token::require_initialized_token_account(user_ta)?; true })] pub user_ta: UncheckedAccount<'info>,");
        has(&text, "pub token_program: Program<'info, TokenId>,");
        has(
            &text,
            "#[account(mut, seeds = [b\"purse\", user], bump)] pub purse: SystemAccount<'info>,",
        );
        has(&text, "#[account(constraint = *vault.address() == vault.load::<Vault>()?.owner @ VaultError::Low)] pub vault: StateMut<'info, Vault>,");
        // Errors keep their numbers, the offset included.
        has(&text, "Low = 7000, High = 7010, Higher = 7011,");
        // Inner attributes and docs stay; the unsafe lint cannot.
        has(&text, "//! A vault.");
        lacks(&text, "forbid(unsafe_code)");
        noted(
            &translation,
            "lib.rs",
            "`#![forbid(unsafe_code)]` is not carried over",
        );
        has(&text, "use core::mem::size_of;");
        lacks(&text, "anchor_spl");
        noted(
            &translation,
            "Vault",
            "`#[derive(Default)]` is not carried over",
        );
    }

    #[test]
    fn handlers_outside_the_program_module_are_rewritten() {
        let lib = r#"
use anchor_lang::prelude::*;
pub mod instructions;
pub use instructions::*;

declare_id!("Sp1it11111111111111111111111111111111111111");

#[program]
pub mod split {
    use super::*;

    pub fn deposit(ctx: Context<Deposit>, amount: u64) -> Result<()> {
        instructions::deposit::handler(ctx, amount)
    }

    pub fn bump(ctx: Context<Deposit>) -> Result<()> {
        ctx.accounts.add(1)
    }
}
"#;
        let deposit = r#"
use anchor_lang::prelude::*;
use crate::state::*;

#[derive(Accounts)]
pub struct Deposit<'info> {
    pub user: Signer<'info>,
    #[account(mut, has_one = user)]
    pub pot: Account<'info, Pot>,
}

impl<'info> Deposit<'info> {
    pub fn add(&mut self, amount: u64) -> Result<()> {
        self.pot.total += amount;
        Ok(())
    }
}

pub fn handler(ctx: Context<Deposit>, amount: u64) -> Result<()> {
    ctx.accounts.pot.total = ctx.accounts.pot.total.checked_add(amount).unwrap();
    Ok(())
}
"#;
        let state = r#"
use anchor_lang::prelude::*;

#[account]
pub struct Pot {
    pub user: Pubkey,
    pub total: u64,
}
"#;
        let translation = translate_files(
            Path::new("src"),
            vec![
                (PathBuf::from("lib.rs"), lib.to_owned()),
                (PathBuf::from("instructions/deposit.rs"), deposit.to_owned()),
                (PathBuf::from("state.rs"), state.to_owned()),
            ],
            &|| Ok(None),
        )
        .unwrap();
        let text = file(&translation, "instructions/deposit.rs");
        has(&text, "use hopper::prelude::*; use crate::state::*;");
        has(
            &text,
            "pub fn handler(mut ctx: DepositCtx<'_, '_>, amount: u64) -> ProgramResult",
        );
        has(&text, "let value = ctx.accounts.pot.total.get().checked_add(amount).unwrap(); ctx.accounts.pot.total.set(value)");
        has(&text, "pub fn add(&mut self, amount: u64) -> ProgramResult { { let value = self.pot.total.get() + amount; self.pot.total.set(value) };");
        has(
            &file(&translation, "state.rs"),
            "#[account] pub struct Pot { pub user: Address, pub total: u64, }",
        );
        assert_eq!(translation.handlers, 2);
    }

    #[test]
    fn a_quasar_argument_a_local_hides_keeps_its_value() {
        let source = TALLY.replace(
            "pub fn count(mut ctx: Ctx<Count>) -> Result<()> {",
            "pub fn count(mut ctx: Ctx<Count, Limit>) -> Result<()> {\n        let limit = 1u32;\n        require!(ctx.data.limit > limit, ProgramError::InvalidArgument);",
        );
        let translation = run(&source).unwrap();
        let text = lib(&translation);
        // The parameter keeps the name the context checks it under.
        has(&text, "pub fn count(ctx: Ctx<Count>, limit: u32) -> ProgramResult { let limit_arg = limit; let limit = 1u32;");
        has(
            &text,
            "require!(limit_arg > limit, ProgramError::InvalidArgument);",
        );
        noted(
            &translation,
            "count",
            "the argument `limit` is read as `limit_arg`",
        );
    }

    #[test]
    fn quasar_seeds_types_and_checks_carry_over() {
        let source = r#"
use quasar_lang::prelude::*;

#[derive(Seeds)]
#[seeds(b"vault", user: Address)]
pub struct VaultPda;

#[account(discriminator = 2)]
#[seeds(b"order", maker: Address, id: u64)]
pub struct Order {
    pub maker: Address,
    pub id: u64,
    pub amount: u64,
}

#[derive(InstructionData)]
pub struct Place {
    pub id: u64,
}

#[derive(Accounts)]
#[data(Place)]
pub struct PlaceOrder {
    #[account(mut)]
    pub maker: Signer,
    #[account(init(payer = maker, idempotent), seeds(maker, data.id))]
    pub order: Pda<Account<Order>>,
    #[account(mut, seeds(maker))]
    pub vault: Pda<UncheckedAccount, VaultPda>,
    pub system_program: Program<SystemProgram>,
}

#[derive(Accounts)]
pub struct Fill {
    pub maker: Signer,
    #[account(mut, has_one(maker), check(order.amount() > 0 @ ProgramError::InvalidArgument), seeds)]
    pub order: Pda<Account<Order>>,
}

#[program]
mod book {
    use super::*;

    #[instruction(0)]
    pub fn place(mut ctx: Ctx<PlaceOrder, Place>) -> Result<(), ProgramError> {
        let PlaceOrder { maker, vault, system_program, .. } = &mut ctx.accounts;
        system_program.transfer(maker, vault, ctx.data.id).invoke()
    }
}
"#;
        let translation = run(source).unwrap();
        let text = lib(&translation);
        has(
            &text,
            "#[instruction(id: u64)] pub struct PlaceOrder<'info>",
        );
        has(&text, "#[account(init_if_needed, payer = maker, seeds = [b\"order\", maker, id.to_le_bytes()], bump)] pub order: StateMut<'info, Order>,");
        has(&text, "#[account(mut, seeds = [b\"vault\", maker], bump)] pub vault: UncheckedAccount<'info>,");
        has(&text, "#[account(has_one = maker, constraint = order.load::<Order>()?.amount.get() > 0 @ ProgramError::InvalidArgument, seeds = [b\"order\", order.load::<Order>()?.maker, order.load::<Order>()?.id.get().to_le_bytes()], bump)] pub order: StateMut<'info, Order>,");
        has(&text, "pub struct VaultPda;");
        has(&text, "hopper::system::Transfer { from: ctx.accounts.maker.as_account(), to: ctx.accounts.vault.as_account(), lamports: id, }.invoke()");
        has(
            &text,
            "pub fn place(ctx: Ctx<PlaceOrder>, id: u64) -> ProgramResult",
        );
    }

    #[test]
    fn a_context_that_borrows_an_argument_is_handed_it_by_count() {
        let source = r#"
use anchor_lang::prelude::*;

declare_id!("11111111111111111111111111111111");

#[program]
pub mod shelf {
    use super::*;

    pub fn label(ctx: Context<Label>, title: String, width: u16) -> Result<()> {
        let _ = (ctx, title, width);
        Ok(())
    }

    pub fn widen(ctx: Context<Widen>, width: u16) -> Result<()> {
        let _ = (ctx, width);
        Ok(())
    }
}

#[derive(Accounts)]
#[instruction(title: String)]
pub struct Label<'info> {
    pub keeper: Signer<'info>,
    #[account(seeds = [b"board", title.as_bytes()], bump)]
    pub board: Account<'info, Board>,
}

#[derive(Accounts)]
#[instruction(width: u16)]
pub struct Widen<'info> {
    #[account(constraint = width > 0)]
    pub keeper: Signer<'info>,
}

#[account]
pub struct Board {
    pub keeper: Pubkey,
}
"#;
        let text = lib(&run(source).unwrap());
        has(&text, "#[instruction(0, ctx_args = 1)] pub fn label(ctx: Ctx<Label>, title: &str, width: u16) -> ProgramResult");
        has(&text, "#[instruction(title: &str)] pub struct Label<'info>");
        // An argument the context can name is inferred, as before.
        has(
            &text,
            "#[instruction(1)] pub fn widen(ctx: Ctx<Widen>, width: u16) -> ProgramResult",
        );
    }

    const GALLERY: &str = r#"
use anchor_lang::prelude::*;

declare_id!("11111111111111111111111111111111");

#[program]
pub mod gallery {
    use super::*;

    pub fn hang(ctx: Context<Hang>, caption: Option<String>, wall: Wall, frame: u8) -> Result<()> {
        let _ = (ctx, caption, wall, frame);
        Ok(())
    }

    pub fn rehang(ctx: Context<Hang>, label: Option<String>, mut side: Wall) -> Result<()> {
        side = Wall::South;
        let _ = (ctx, label, side);
        Ok(())
    }

    pub fn sketch(ctx: Context<Sketch>, stroke: u8, ink: Vec<u8>) -> Result<()> {
        let _ = (ctx, stroke, ink.len());
        Ok(())
    }

    pub fn tint(ctx: Context<Tint>, shades: Vec<u16>, depth: u8) -> Result<()> {
        let _ = (ctx, shades.len(), depth);
        Ok(())
    }

    pub fn letter(ctx: Context<Tint>, lines: Vec<String>) -> Result<()> {
        let _ = (ctx, lines.len());
        Ok(())
    }
}

#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy)]
pub enum Wall {
    North,
    South,
}

#[derive(Accounts)]
#[instruction(caption: Option<String>, wall: Wall)]
pub struct Hang<'info> {
    pub curator: Signer<'info>,
    #[account(seeds = [b"hook", &[wall as u8]], bump)]
    pub hook: Account<'info, Hook>,
}

#[derive(Accounts)]
#[instruction(stroke: u8, ink: Vec<u8>)]
pub struct Sketch<'info> {
    pub artist: Signer<'info>,
}

#[derive(Accounts)]
pub struct Tint<'info> {
    pub artist: Signer<'info>,
}

#[account]
pub struct Hook {
    pub curator: Pubkey,
}
"#;

    #[test]
    fn a_context_takes_each_argument_as_its_handler_does() {
        let translation = run(GALLERY).unwrap();
        let text = lib(&translation);
        // A string, present or not, and a unit enum, in the context too.
        has(
            &text,
            "#[instruction(caption: &str, wall: EnumByte<Wall>)] pub struct Hang<'info>",
        );
        has(&text, "&[wall.raw()]");
        has(&text, "#[instruction(0, ctx_args = 2)] pub fn hang(ctx: Ctx<Hang>, caption: &str, wall: EnumByte<Wall>, frame: u8) -> ProgramResult { let caption = (!caption.is_empty()).then_some(caption); let wall = wall.get()?;");
        noted(
            &translation,
            "Hang",
            "the argument `caption: Option<String>` is `&str` here",
        );
        noted(&translation, "Hang", "`wall as u8` became `wall.raw()`");
        // A last `Vec<u8>` is the rest of the data, in both places.
        has(
            &text,
            "#[instruction(stroke: u8, ink: &[u8])] pub struct Sketch<'info>",
        );
        has(
            &text,
            "pub fn sketch(ctx: Ctx<Sketch>, stroke: u8, ink: &[u8]) -> ProgramResult",
        );
        noted(
            &translation,
            "sketch",
            "the argument `ink: Vec<u8>` became `&[u8]`",
        );
        // A `Vec` of fixed elements is a bounded slice, read in place.
        has(&text, "pub fn tint(ctx: Ctx<Tint>, shades: BoundedSlice<'_, WireU16, 5119>, depth: u8) -> ProgramResult { let shades = shades.as_slice();");
        noted(
            &translation,
            "tint",
            "the argument `shades: Vec<u16>` became `BoundedSlice<'_, WireU16, 5119>`",
        );
        // Any other `Vec` is named, with what Hopper reads instead.
        noted(
            &translation,
            "letter",
            "the argument `lines: Vec<String>` has no Hopper form",
        );
    }

    #[test]
    fn a_handler_names_its_arguments_as_its_context_does() {
        let translation = run(GALLERY).unwrap();
        let text = lib(&translation);
        // Anchor handed `Hang` the first two by place. Hopper checks names,
        // so they take the context's, and the body keeps its own.
        has(&text, "pub fn rehang(ctx: Ctx<Hang>, caption: &str, wall: EnumByte<Wall>) -> ProgramResult { let caption = (!caption.is_empty()).then_some(caption); let wall = wall.get()?; let (label, mut side) = (caption, wall);");
        noted(
            &translation,
            "rehang",
            "the argument `label` is named `caption`, as `Hang` declares it",
        );
        // A later argument that would share a context's name takes another.
        let source = r#"
use anchor_lang::prelude::*;

declare_id!("11111111111111111111111111111111");

#[program]
pub mod easel {
    use super::*;

    pub fn prime(ctx: Context<Prime>, coat: u8, layer: u8) -> Result<()> {
        let _ = (ctx, coat, layer);
        Ok(())
    }
}

#[derive(Accounts)]
#[instruction(layer: u8)]
pub struct Prime<'info> {
    #[account(constraint = layer > 0)]
    pub artist: Signer<'info>,
}
"#;
        let translation = run(source).unwrap();
        let text = lib(&translation);
        has(&text, "pub fn prime(ctx: Ctx<Prime>, layer: u8, layer_arg: u8) -> ProgramResult { let (coat, layer) = (layer, layer_arg);");
        noted(
            &translation,
            "prime",
            "the argument `layer` is named `layer_arg`",
        );
    }

    #[test]
    fn a_context_count_is_stated_where_hopper_cannot_infer_it() {
        let source = r#"
use anchor_lang::prelude::*;

declare_id!("11111111111111111111111111111111");

#[program]
pub mod dials {
    use super::*;

    pub fn tune(
        ctx: Context<Tune>,
        id: u64,
        a: u8, b: u8, c: u8, d: u8, e: u8, f: u8,
        g: u8, h: u8, i: u8, j: u8, k: u8, l: u8,
    ) -> Result<()> {
        let _ = (ctx, id, a, b, c, d, e, f, g, h, i, j, k, l);
        Ok(())
    }

    pub fn nudge(ctx: Context<Nudge>, label: String, pair: Pair<u8, u16>) -> Result<()> {
        let _ = (ctx, label, pair);
        Ok(())
    }

    pub fn open_pool(ctx: Context<pool::Open>, name: String) -> Result<()> {
        let _ = (ctx, name);
        Ok(())
    }
}

pub mod pool {
    use super::*;

    #[derive(Accounts)]
    #[instruction(name: String)]
    pub struct Open<'info> {
        pub owner: Signer<'info>,
    }
}

pub mod vault {
    use super::*;

    #[derive(Accounts)]
    pub struct Open<'info> {
        pub owner: Signer<'info>,
    }
}

#[derive(Accounts)]
#[instruction(id: u64)]
pub struct Tune<'info> {
    #[account(constraint = id > 0)]
    pub keeper: Signer<'info>,
}

#[derive(Accounts)]
#[instruction(label: String, pair: Pair<u8, u16>)]
pub struct Nudge<'info> {
    pub keeper: Signer<'info>,
}
"#;
        let translation = run(source).unwrap();
        let text = lib(&translation);
        // Thirteen values: past what Hopper infers, so the count is stated.
        has(&text, "#[instruction(0, ctx_args = 1)] pub fn tune(");
        // A comma inside `<..>` does not start an argument.
        has(&text, "#[instruction(1, ctx_args = 2)] pub fn nudge(");
        // Two contexts named `Open`: which one binds is not known here.
        has(&text, "#[instruction(2)] pub fn open_pool(");
        noted(
            &translation,
            "open_pool",
            "`Open` is declared more than once",
        );
        noted(&translation, "Open", "is declared more than once");
    }

    /// A class roll: bounded text and a bounded list of addresses, held
    /// after the fixed fields.
    const ROLL: &str = r#"
use anchor_lang::prelude::*;

declare_id!("Ro11111111111111111111111111111111111111111");

pub const MAX_CLASS: usize = 20;

#[program]
pub mod roll {
    use super::*;

    pub fn open(ctx: Context<Open>, class: String) -> Result<()> {
        let roll = &mut ctx.accounts.roll;
        roll.teacher = ctx.accounts.teacher.key();
        roll.bump = ctx.bumps.roll;
        roll.class = class;
        Ok(())
    }

    pub fn enrol(ctx: Context<Keep>, pupil: Pubkey) -> Result<()> {
        let roll = &mut ctx.accounts.roll;
        require!(!roll.pupils.contains(&pupil), RollError::Enrolled);
        roll.pupils.push(pupil);
        roll.size += 1;
        Ok(())
    }

    pub fn rename(ctx: Context<Keep>, class: String) -> Result<()> {
        let before = ctx.accounts.roll.class.clone();
        require!(before != class, RollError::Same);
        ctx.accounts.roll.class = class;
        Ok(())
    }

    pub fn clear(ctx: Context<Keep>) -> Result<()> {
        let roll = &mut ctx.accounts.roll;
        roll.pupils.clear();
        roll.class = String::new();
        roll.size = 0;
        Ok(())
    }

    pub fn restart(ctx: Context<Keep>, class: String) -> Result<()> {
        let teacher = ctx.accounts.roll.teacher;
        let bump = ctx.accounts.roll.bump;
        ctx.accounts.roll.set_inner(Roll { teacher, bump, size: 0, class, pupils: Vec::new() });
        Ok(())
    }

    pub fn mark(ctx: Context<Mark>, grade: u16) -> Result<()> {
        ctx.accounts.sheet.grades.push(grade);
        Ok(())
    }
}

#[account]
#[derive(InitSpace)]
pub struct Roll {
    pub teacher: Pubkey,
    pub bump: u8,
    pub size: u32,
    #[max_len(MAX_CLASS)]
    pub class: String,
    #[max_len(MAX_CLASS * 2)]
    pub pupils: Vec<Pubkey>,
}

#[account]
#[derive(InitSpace)]
pub struct Sheet {
    pub term: u8,
    #[max_len(12)]
    pub grades: Vec<u16>,
}

#[derive(Accounts)]
pub struct Open<'info> {
    #[account(mut)]
    pub teacher: Signer<'info>,
    #[account(init, payer = teacher, space = 8 + Roll::INIT_SPACE, seeds = [b"roll", teacher.key().as_ref()], bump)]
    pub roll: Account<'info, Roll>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Keep<'info> {
    pub teacher: Signer<'info>,
    #[account(mut, has_one = teacher, seeds = [b"roll", teacher.key().as_ref()], bump = roll.bump)]
    pub roll: Account<'info, Roll>,
}

#[derive(Accounts)]
pub struct Mark<'info> {
    #[account(mut)]
    pub teacher: Signer<'info>,
    #[account(init_if_needed, payer = teacher, space = 8 + Sheet::INIT_SPACE, seeds = [b"sheet", teacher.key().as_ref()], bump)]
    pub sheet: Account<'info, Sheet>,
    pub system_program: Program<'info, System>,
}

#[error_code]
pub enum RollError {
    #[msg("already on the roll")]
    Enrolled,
    #[msg("the class name did not change")]
    Same,
}
"#;

    #[test]
    fn bounded_strings_and_vectors_go_to_the_tail() {
        let translation = run(ROLL).unwrap();
        let text = lib(&translation);
        // Each bound is a number, worked out from the crate's constants.
        has(&text, "#[account] pub struct Roll<'a> { pub teacher: Address, #[bump] pub bump: u8, pub size: u32, pub class: String<'a, 20>, pub pupils: Vec<'a, Address, 40>, }");
        has(
            &text,
            "pub struct Sheet<'a> { pub term: u8, pub grades: Vec<'a, u16, 12>, }",
        );
        noted(&translation, "Roll.pupils", "is written as its value, 40");
        noted(
            &translation,
            "Roll",
            "holds `class` and `pupils` in its tail",
        );
        // The account is held whole, created at its full size.
        has(&text, "#[account(init, payer = teacher, space = Roll::ALLOC_SPACE, seeds = [b\"roll\", teacher], bump)] pub roll: Account<'info, Roll>,");
        has(&text, "#[account(mut, has_one = teacher, seeds = [b\"roll\", teacher], bump = stored)] pub roll: Account<'info, Roll>,");
        has(&text, "space = Sheet::ALLOC_SPACE,");
        lacks(&text, "INIT_SPACE");
        // A new account starts with the empty tail, written first.
        has(&text, "pub fn open(ctx: Ctx<Open>, class: &str) -> ProgramResult { ctx.accounts.roll.tail_write(&Default::default())?; let roll = &mut ctx.accounts.roll;");
        noted(
            &translation,
            "open",
            "Hopper creates `roll` with its tail unwritten",
        );
        has(&text, "if Sheet::tail_len(&ctx.accounts.sheet.as_account().try_borrow()?)? == 0 { ctx.accounts.sheet.tail_write(&Default::default())?; }");
        noted(&translation, "mark", "`sheet` may be new");
        // Fixed fields through the getters, the tail through its methods.
        has(
            &text,
            "roll.get_mut()?.teacher = *ctx.accounts.teacher.key();",
        );
        has(&text, "roll.get_mut()?.bump = ctx.bumps.roll;");
        // A `&str` argument goes to the setter as it is.
        has(&text, "roll.set_class(class)?;");
        lacks(&text, "(&class)");
        has(
            &text,
            "require!(!roll.pupils()?.contains(&pupil), ProgramError::from(RollError::Enrolled));",
        );
        has(&text, "roll.push_pupil(pupil)?;");
        has(
            &text,
            "let value = roll.get()?.size.get() + 1; roll.get_mut()?.size.set(value)",
        );
        has(
            &text,
            "let before = ctx.accounts.roll.class()?; let before = before.as_str()?;",
        );
        has(
            &text,
            "let mut tail = roll.tail_read()?; tail.pupils.clear(); roll.tail_write(&tail)?;",
        );
        has(&text, "roll.set_class(\"\")?;");
        has(&text, "roll.get_mut()?.size.set(0);");
        has(&text, "ctx.accounts.sheet.push_grade(grade)?;");
        // `set_inner` writes the fixed fields, then the whole tail.
        has(
            &text,
            "ctx.accounts.roll.get_mut()?.set_inner(teacher, bump, 0)?;",
        );
        has(&text, "ctx.accounts.roll.tail_write(&RollTail { class: HopperString::from_str(class)?, pupils: Default::default(), })?;");
        lacks(&text, "Pubkey");
    }

    /// A kiln held zero-copy: an account that arrives zeroed, arrays of
    /// numbers and of pod structs, a pod struct inside a layout, an
    /// accessor, and guards bound by value and dropped.
    const KILN: &str = r#"
use anchor_lang::prelude::*;

declare_id!("Ki1n111111111111111111111111111111111111111");

pub const SHELVES: usize = 8;
pub const SEASONS: usize = 4;

#[program]
pub mod kiln {
    use super::*;

    pub fn light(ctx: Context<Light>) -> Result<()> {
        let mut kiln = ctx.accounts.kiln.load_init()?;
        kiln.potter = ctx.accounts.potter.key();
        kiln.set_owner(&ctx.accounts.potter.key());
        Ok(())
    }

    pub fn shelve(ctx: Context<Tend>, slot: u8, temp: u16) -> Result<()> {
        let studio = ctx.accounts.studio.load()?;
        require!(temp <= studio.rules.max_temp, KilnError::TooHot);
        let mut kiln = ctx.accounts.kiln.load_mut()?;
        kiln.shelves[slot as usize] = Shelf {
            pot: ctx.accounts.potter.key(),
            temp,
            glazed: 0,
            _pad: [0; 5],
        };
        kiln.firings += 1;
        Ok(())
    }

    pub fn fire(ctx: Context<Tend>, slot: u8, degrees: u16) -> Result<()> {
        let kiln = &mut ctx.accounts.kiln.load_mut()?;
        let season = (kiln.firings % SEASONS as u64) as usize;
        let shelf = &mut kiln.shelves[slot as usize];
        shelf.temp += degrees;
        shelf.glazed = 1;
        kiln.heat[season] += degrees as u64;
        Ok(())
    }

    pub fn count(ctx: Context<Count>) -> Result<()> {
        let kiln = ctx.accounts.kiln.load()?;
        let mut total: u64 = 0;
        for shelf in kiln.shelves.iter() {
            if shelf.hot() {
                total += shelf.temp as u64;
            }
        }
        msg!("{} degrees on hot shelves", total);
        Ok(())
    }

    pub fn cool(ctx: Context<Cool>) -> Result<()> {
        let mut kiln = ctx.accounts.kiln.load_mut()?;
        kiln.heat = [0; SEASONS];
        drop(kiln);
        Ok(())
    }
}

#[derive(Accounts)]
pub struct Light<'info> {
    #[account(zero)]
    pub kiln: AccountLoader<'info, Kiln>,
    pub potter: Signer<'info>,
}

#[derive(Accounts)]
pub struct Tend<'info> {
    #[account(mut, has_one = potter)]
    pub kiln: AccountLoader<'info, Kiln>,
    #[account(seeds = [b"studio", potter.key().as_ref()], bump = studio.load()?.bump)]
    pub studio: AccountLoader<'info, Studio>,
    pub potter: Signer<'info>,
}

#[derive(Accounts)]
pub struct Count<'info> {
    #[account(constraint = kiln.load()?.firings > 0 @ KilnError::Cold)]
    pub kiln: AccountLoader<'info, Kiln>,
}

#[derive(Accounts)]
pub struct Cool<'info> {
    #[account(mut, constraint = &kiln.load()?.get_owner() == potter.key)]
    pub kiln: AccountLoader<'info, Kiln>,
    pub potter: Signer<'info>,
}

#[account(zero_copy)]
pub struct Kiln {
    pub potter: Pubkey,
    #[accessor(Pubkey)]
    pub owner: [u8; 32],
    pub firings: u64,
    pub heat: [u64; SEASONS],
    pub shelves: [Shelf; SHELVES],
}

#[account(zero_copy)]
pub struct Studio {
    pub potter: Pubkey,
    pub rules: Rules,
    pub bump: u8,
    pub _pad: [u8; 5],
}

#[zero_copy]
pub struct Rules {
    pub max_temp: u16,
}

#[zero_copy]
#[derive(Default)]
pub struct Shelf {
    pub pot: Pubkey,
    pub temp: u16,
    pub glazed: u8,
    pub _pad: [u8; 5],
}

impl Shelf {
    pub fn hot(&self) -> bool {
        self.glazed == 1 && self.temp > 1000
    }
}

#[error_code]
pub enum KilnError {
    #[msg("Hotter than the studio allows")]
    TooHot,
    #[msg("The kiln was never fired")]
    Cold,
}
"#;

    #[test]
    fn zero_copy_accounts_are_held_in_place() {
        let translation = run(KILN).unwrap();
        let text = lib(&translation);
        // The layouts: an accessor's bytes are an address, an array of
        // numbers holds wire values, and an array of pod structs stays.
        has(&text, "#[account] pub struct Kiln { pub potter: Address, pub owner: Address, pub firings: u64, pub heat: [WireU64; SEASONS], pub shelves: [Shelf; SHELVES], }");
        has(&text, "#[account] pub struct Studio { pub potter: Address, pub rules: Rules, #[bump] pub bump: u8, pub _pad: [u8; 5], }");
        // The pod structs: alignment 1, `Clone` and `Copy` joined to the
        // derive the original wrote.
        has(&text, "#[hopper::pod] #[derive(Clone, Copy)] #[repr(C)] pub struct Rules { pub max_temp: WireU16, }");
        has(&text, "#[hopper::pod] #[derive(Default, Clone, Copy)] #[repr(C)] pub struct Shelf { pub pot: Address, pub temp: WireU16, pub glazed: u8, pub _pad: [u8; 5], }");
        has(&text, "self.glazed == 1 && self.temp.get() > 1000");
        noted(
            &translation,
            "Shelf",
            "`temp` is a wire value now: read it with `.get()`",
        );
        noted(&translation, "Kiln.heat", "became an array of wire values");
        noted(&translation, "Kiln.owner", "`#[accessor(Pubkey)]`");
        // A context holds the account in place; one that arrives zeroed
        // is an `Account`, whose header the handler writes first.
        has(
            &text,
            "#[account(mut, zero)] pub kiln: Account<'info, Kiln>,",
        );
        has(
            &text,
            "#[account(has_one = potter)] pub kiln: StateMut<'info, Kiln>,",
        );
        has(&text, "#[account(seeds = [b\"studio\", potter], bump = stored)] pub studio: State<'info, Studio>,");
        has(&text, "#[account(constraint = kiln.load::<Kiln>()?.firings.get() > 0 @ KilnError::Cold)] pub kiln: State<'info, Kiln>,");
        has(&text, "#[account(constraint = &kiln.load::<Kiln>()?.owner == potter.address())] pub kiln: StateMut<'info, Kiln>,");
        noted(
            &translation,
            "Kiln",
            "a context held it with `AccountLoader`",
        );
        has(&text, "pub fn light(ctx: Ctx<Light>) -> ProgramResult { ctx.accounts.kiln.init_layout::<Kiln>()?; let mut kiln = ctx.accounts.kiln.load_mut()?; kiln.potter = *ctx.accounts.potter.key(); kiln.owner = *ctx.accounts.potter.key(); Ok(()) }");
        noted(&translation, "light", "`kiln` arrives zeroed (`zero`)");
        // The handlers read and write the fields where they lie: a guard
        // bound by value names the account, nested and indexed places
        // read with `.get()`, and a literal gives wire values.
        has(
            &text,
            "let studio = &ctx.accounts.studio; require!(temp <= studio.rules.max_temp.get(),",
        );
        has(&text, "let kiln = &mut ctx.accounts.kiln; kiln.shelves[slot as usize] = Shelf { pot: *ctx.accounts.potter.key(), temp: temp.into(), glazed: 0, _pad: [0; 5], };");
        has(
            &text,
            "let value = kiln.firings.get() + 1; kiln.firings.set(value)",
        );
        has(&text, "let season = (kiln.firings.get() % SEASONS as u64) as usize; let shelf = &mut kiln.shelves[slot as usize]; { let value = shelf.temp.get() + degrees; shelf.temp.set(value) }; shelf.glazed = 1;");
        has(
            &text,
            "let value = kiln.heat[season].get() + (degrees as u64); kiln.heat[season].set(value)",
        );
        has(&text, "let kiln = &ctx.accounts.kiln; let mut total: u64 = 0; for shelf in kiln.shelves.iter() { if shelf.hot() { total += shelf.temp.get() as u64; } }");
        has(
            &text,
            "let kiln = &mut ctx.accounts.kiln; kiln.heat = [0.into(); SEASONS]; Ok(())",
        );
        noted(&translation, "cool", "`drop(kiln)` is dropped");
        for gone in [
            "AccountLoader",
            "load_init",
            "zero_copy",
            "Pubkey",
            "accessor",
            "get_owner",
            "set_owner",
            "drop(",
            ".bump)",
        ] {
            lacks(&text, gone);
        }
    }

    /// A furnace Anchor held with `AccountLoader`: helpers that load it,
    /// an optional one, and accounts after the context checked with
    /// `try_from`.
    const FOUNDRY: &str = r#"
use anchor_lang::prelude::*;

declare_id!("Foundry111111111111111111111111111111111111");

pub const MOLDS: usize = 3;

#[program]
pub mod foundry {
    use super::*;

    pub fn open(ctx: Context<Open>) -> Result<()> {
        let mut furnace = ctx.accounts.furnace.load_init()?;
        furnace.keeper = ctx.accounts.keeper.key();
        furnace.molds = [EMPTY; MOLDS];
        Ok(())
    }

    pub fn stoke(ctx: Context<Stoke>, by: u64) -> Result<()> {
        let mut furnace = ctx.accounts.furnace.load_mut()?;
        let mut cursor = 0usize;
        furnace.heat[next(&mut cursor)] += by;
        for (i, mold) in furnace.molds.iter_mut().enumerate() {
            mold.size = i as u16 + 1;
        }
        if let Some(mold) = furnace.molds.get_mut(1) {
            mold.sealed = true;
        }
        let sealed = furnace.molds.iter().filter(|m| m.sealed).count();
        furnace.melts = furnace.heat[0] * 2 + sealed as u64;
        Ok(())
    }

    pub fn peek(ctx: Context<Peek>) -> Result<()> {
        let furnace = ctx.accounts.furnace.load()?;
        let due = furnace.lamports();
        let again = ctx.accounts.furnace.load()?.lamports();
        require!(due == again, FoundryError::Cold);
        Ok(())
    }

    pub fn tend(ctx: Context<Tend>) -> Result<()> {
        bump(&ctx.accounts.furnace)?;
        let melts = read(&ctx.accounts.furnace)?;
        msg!("{}", melts);
        Ok(())
    }

    pub fn spare(ctx: Context<Spare>) -> Result<()> {
        if let Some(furnace) = &ctx.accounts.furnace {
            let mut f = furnace.load_mut()?;
            f.melts += 1;
        }
        Ok(())
    }

    pub fn sweep(ctx: Context<Peek>) -> Result<()> {
        let mut total = 0u64;
        for info in ctx.remaining_accounts.iter() {
            let loader = AccountLoader::<Furnace>::try_from(info)?;
            let f = loader.load()?;
            total += f.melts;
        }
        require!(total > 0, FoundryError::Cold);
        Ok(())
    }
}

fn next(cursor: &mut usize) -> usize {
    *cursor += 1;
    *cursor - 1
}

fn bump(loader: &AccountLoader<Furnace>) -> Result<()> {
    let mut f = loader.load_mut()?;
    f.melts += 1;
    Ok(())
}

fn read(loader: &AccountLoader<Furnace>) -> Result<u64> {
    let f = loader.load()?;
    Ok(f.melts)
}

#[derive(Accounts)]
pub struct Open<'info> {
    #[account(init_if_needed, payer = keeper, space = 8 + std::mem::size_of::<Furnace>())]
    pub furnace: AccountLoader<'info, Furnace>,
    #[account(mut)]
    pub keeper: Signer<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Stoke<'info> {
    #[account(mut, has_one = keeper)]
    pub furnace: AccountLoader<'info, Furnace>,
    pub keeper: Signer<'info>,
}

#[derive(Accounts)]
pub struct Peek<'info> {
    pub furnace: AccountLoader<'info, Furnace>,
}

#[derive(Accounts)]
pub struct Tend<'info> {
    pub furnace: AccountLoader<'info, Furnace>,
}

#[derive(Accounts)]
pub struct Spare<'info> {
    #[account(mut)]
    pub furnace: Option<AccountLoader<'info, Furnace>>,
}

#[account(zero_copy)]
pub struct Furnace {
    pub keeper: Pubkey,
    pub melts: u64,
    pub heat: [u64; 4],
    pub molds: [Mold; MOLDS],
}

impl Furnace {
    pub fn lamports(&self) -> u64 {
        self.melts * 10
    }
}

#[zero_copy]
#[derive(Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Mold {
    pub size: u16,
    pub sealed: bool,
    pub _pad: [u8; 5],
}

pub const EMPTY: Mold = Mold {
    size: 0,
    sealed: false,
    _pad: [0; 5],
};

#[error_code]
pub enum FoundryError {
    #[msg("The furnace is cold")]
    Cold,
}
"#;

    #[test]
    fn zero_copy_loads_in_helpers_and_views_are_held_in_place() {
        let translation = run(FOUNDRY).unwrap();
        let text = lib(&translation);
        // An account the handlers only read through `load_init()` was
        // created once: `init` refuses one that is there.
        has(
            &text,
            "#[account(init, payer = keeper)] pub furnace: StateMut<'info, Furnace>,",
        );
        noted(
            &translation,
            "Open.furnace",
            "`init_if_needed` became `init`",
        );
        has(&text, "let furnace = &mut ctx.accounts.furnace; furnace.keeper = *ctx.accounts.keeper.key(); furnace.molds = [EMPTY; MOLDS];");
        // An index worked out with a call is worked out once, as the
        // compound write did.
        has(&text, "let at = next(&mut cursor); let value = furnace.heat[at].get() + by; furnace.heat[at].set(value)");
        // Elements of an array of pod structs read and write wire values,
        // in a loop, an `if let` and a closure.
        has(&text, "for (i, mold) in furnace.molds.iter_mut().enumerate() { mold.size.set(i as u16 + 1); }");
        has(
            &text,
            "if let Some(mold) = furnace.molds.get_mut(1) { mold.sealed.set(true); }",
        );
        has(&text, ".filter(|m| m.sealed.get()).count()");
        has(
            &text,
            "let value = furnace.heat[0].get() * 2 + sealed as u64; furnace.melts.set(value)",
        );
        // The layout's own method, where the account has one of its name.
        has(
            &text,
            "let due = (**furnace).lamports(); let again = (*ctx.accounts.furnace).lamports();",
        );
        noted(
            &translation,
            "peek",
            "`State` and `StateMut` have a `lamports` method too",
        );
        // A helper that took the loader takes the layout, and a call to one
        // that writes passes the account mutably.
        has(
            &text,
            "bump(&mut ctx.accounts.furnace)?; let melts = read(&ctx.accounts.furnace)?;",
        );
        has(
            &text,
            "fn bump(loader: &mut Furnace) -> Result<()> { let f = &mut *loader;",
        );
        has(
            &text,
            "fn read(loader: &Furnace) -> Result<u64> { let f = &*loader; Ok(f.melts.get()) }",
        );
        noted(&translation, "bump", "it takes `&mut Furnace`");
        noted(&translation, "read", "it takes `&Furnace`");
        has(
            &text,
            "pub struct Tend<'info> { pub furnace: StateMut<'info, Furnace>, }",
        );
        noted(&translation, "Tend.furnace", "held for writing now");
        // An optional account that is there holds its layout in place.
        has(&text, "pub furnace: Option<StateMut<'info, Furnace>>,");
        has(
            &text,
            "if let Some(furnace) = &mut ctx.accounts.furnace { let f = &mut *furnace;",
        );
        // `try_from` checked the owner and the discriminator, as `load`
        // does, over the accounts after the context.
        has(&text, "for info in ctx.remaining_accounts_raw().iter() { let loader = { let account = info; Furnace::load(account, &crate::ID)?; account }; let f = Furnace::load(loader, &crate::ID)?; total += f.melts.get(); }");
        noted(
            &translation,
            "sweep",
            "`AccountLoader::<Furnace>::try_from` checked the account's owner and discriminator",
        );
        // The pod struct drops the derives a wire field lacks, and its
        // constant gives wire values with `new`.
        has(&text, "#[hopper::pod] #[derive(Default, PartialEq, Eq, Clone, Copy)] #[repr(C)] pub struct Mold { pub size: WireU16, pub sealed: WireBool, pub _pad: [u8; 5], }");
        noted(
            &translation,
            "Mold",
            "`Hash`, `PartialOrd` and `Ord` are gone from its derive",
        );
        has(&text, "pub const EMPTY: Mold = Mold { size: WireU16::new(0), sealed: WireBool::new(false), _pad: [0; 5], };");
        for gone in [
            "AccountLoader",
            "load_init",
            "load_mut",
            ".load()",
            "init_if_needed",
            "Hash",
            "Pubkey",
            "zero_copy",
        ] {
            lacks(&text, gone);
        }
    }

    /// Accounts Anchor read as `AccountInfo`: the accounts after the
    /// context, accounts of the context, and a helper's parameter.
    const ASSAY: &str = r#"
use anchor_lang::prelude::*;
use anchor_lang::solana_program::account_info::next_account_info;

declare_id!("Assay11111111111111111111111111111111111111");

#[program]
pub mod assay {
    use super::*;

    pub fn weigh(ctx: Context<Weigh>, floor: u64) -> Result<()> {
        let mut total = 0u64;
        let iter = &mut ctx.remaining_accounts.iter();
        let head = next_account_info(iter)?;
        require!(head.is_writable, AssayError::Light);
        for (i, info) in ctx.remaining_accounts.iter().enumerate() {
            require!(info.is_writable || i > 0, AssayError::Light);
            require!(!info.executable, AssayError::Light);
            total += info.lamports();
        }
        for info in ctx.remaining_accounts {
            require!(info.owner == &crate::ID, AssayError::Light);
            require!(info.key() != ctx.accounts.assayer.key(), AssayError::Light);
            require!(*info.key != ctx.accounts.sample.key(), AssayError::Light);
            require!(!info.is_signer, AssayError::Light);
        }
        let first = &ctx.remaining_accounts[0];
        require!(first.data_is_empty(), AssayError::Light);
        let signed = ctx.remaining_accounts.iter().filter(|a| a.is_signer).count();
        require!(ctx.remaining_accounts.iter().all(|a| *a.owner == crate::ID), AssayError::Light);
        if let Some(last) = ctx.remaining_accounts.last() {
            let data = last.try_borrow_data()?;
            require!(data.len() >= 8, AssayError::Light);
        }
        let rest = &ctx.remaining_accounts[1..];
        for info in rest.iter() {
            check(info)?;
        }
        require!(total >= floor, AssayError::Light);
        let count = ctx.remaining_accounts.len() as u32 + signed as u32;
        let record = &mut ctx.accounts.record;
        record.samples += count;
        record.weight = total;
        Ok(())
    }

    pub fn check_sample(ctx: Context<Check>) -> Result<()> {
        require!(ctx.accounts.sample.is_writable, AssayError::Light);
        require!(ctx.accounts.assayer.is_signer, AssayError::Light);
        require!(ctx.accounts.sample.owner == &System::id(), AssayError::Light);
        require!(ctx.accounts.sample.lamports() > 0, AssayError::Light);
        let info = ctx.accounts.sample.to_account_info();
        require!(info.is_writable, AssayError::Light);
        let len = ctx.accounts.sample.data_len();
        msg!("{}", len);
        Ok(())
    }
}

fn check(info: &AccountInfo) -> Result<()> {
    require!(info.owner == &crate::ID && !info.executable, AssayError::Light);
    Ok(())
}

#[derive(Accounts)]
pub struct Weigh<'info> {
    #[account(mut, has_one = assayer)]
    pub record: Account<'info, Record>,
    pub assayer: Signer<'info>,
    /// CHECK: compared by address only
    pub sample: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct Check<'info> {
    pub assayer: Signer<'info>,
    /// CHECK: only its flags are read
    #[account(mut)]
    pub sample: AccountInfo<'info>,
}

#[account]
pub struct Record {
    pub assayer: Pubkey,
    pub samples: u32,
    pub weight: u64,
}

#[error_code]
pub enum AssayError {
    #[msg("Too light")]
    Light,
}
"#;

    #[test]
    fn account_info_fields_and_remaining_accounts_carry_over() {
        let translation = run(ASSAY).unwrap();
        let text = lib(&translation);
        // The accounts after the context are a slice, as in Anchor, and an
        // account's fields are methods, in loops, closures, an index, an
        // `if let` and a range.
        has(&text, "let iter = &mut ctx.remaining_accounts_raw().iter(); let head = iter.next().ok_or(ProgramError::NotEnoughAccountKeys)?; require!(head.is_writable(),");
        has(&text, "for (i, info) in ctx.remaining_accounts_raw().iter().enumerate() { require!(info.is_writable() || i > 0,");
        has(&text, "require!(!info.executable(),");
        has(&text, "total += info.lamports();");
        has(
            &text,
            "for info in ctx.remaining_accounts_raw() { require!(info.owned_by(&crate::ID),",
        );
        has(&text, "*info.address() != *ctx.accounts.assayer.key()");
        has(&text, "*info.address() != *ctx.accounts.sample.key()");
        has(&text, "require!(!info.is_signer(),");
        has(
            &text,
            "let first = &ctx.remaining_accounts_raw()[0]; require!(first.is_data_empty(),",
        );
        has(&text, ".iter().filter(|a| a.is_signer()).count()");
        has(
            &text,
            "ctx.remaining_accounts_raw().iter().all(|a| a.owned_by(&crate::ID))",
        );
        has(&text, "if let Some(last) = ctx.remaining_accounts_raw().last() { let data = last.try_borrow()?;");
        has(&text, "let rest = &ctx.remaining_accounts_raw()[1..]; for info in rest.iter() { check(info)?; }");
        has(
            &text,
            "let count = ctx.remaining_accounts_raw().len() as u32 + signed as u32;",
        );
        noted(
            &translation,
            "weigh",
            "`ctx.remaining_accounts` became `ctx.remaining_accounts_raw()`",
        );
        // Accounts of the context that deref to the account's own view.
        has(&text, "ctx.accounts.sample.is_writable()");
        has(&text, "ctx.accounts.assayer.is_signer()");
        has(&text, "ctx.accounts.sample.owned_by(&SYSTEM_PROGRAM_ID)");
        has(
            &text,
            "let info = ctx.accounts.sample.as_account(); require!(info.is_writable(),",
        );
        // A helper's `AccountInfo` is Hopper's `AccountView`.
        has(&text, "fn check(info: &AccountView) -> Result<()> { require!(info.owned_by(&crate::ID) && !info.executable(),");
        for gone in [
            "AccountInfo",
            ".owner",
            "data_is_empty",
            "try_borrow_data",
            "remaining_accounts()",
            ".is_signer,",
            ".is_writable,",
            "next_account_info",
            "anchor_lang",
        ] {
            lacks(&text, gone);
        }
    }

    /// Balances, data and wrappers Anchor reached through `AccountInfo`:
    /// moves, a hand close, wrappers built over the accounts after the
    /// context, the shapes iterators give them in, an optional account, a
    /// helper's parameters, and resizes.
    const RELAY: &str = r#"
use anchor_lang::prelude::*;
use anchor_lang::solana_program::account_info::next_account_info;
use std::slice::Iter;

declare_id!("Re1ay11111111111111111111111111111111111111");

#[program]
pub mod relay {
    use super::*;

    pub fn forward(ctx: Context<Forward>, amount: u64) -> Result<()> {
        ctx.accounts.vault.to_account_info().sub_lamports(amount)?;
        ctx.accounts.user.to_account_info().add_lamports(amount)?;
        ctx.remaining_accounts[0].sub_lamports(amount)?;
        ctx.remaining_accounts[1].add_lamports(amount)?;
        pay(ctx.accounts.user.to_account_info(), ctx.accounts.vault.to_account_info(), 1)?;
        let payer = ctx.accounts.user.to_account_info();
        require!(payer.is_writable, RelayError::Locked);
        Ok(())
    }

    pub fn sweep(ctx: Context<Sweep>) -> Result<()> {
        let dest = ctx.accounts.user.to_account_info();
        let spare = ctx.accounts.spare.to_account_info();
        let total = dest.lamports().checked_add(spare.lamports()).unwrap();
        **dest.lamports.borrow_mut() = total;
        **spare.lamports.borrow_mut() = 0;
        **ctx.accounts.user.try_borrow_mut_lamports()? -= 1;
        **ctx.accounts.spare.try_borrow_mut_lamports()? += 1;
        let size = ctx.accounts.probe.data.borrow().len();
        let head = ctx.accounts.probe.try_borrow_data()?;
        require!(head.len() >= 8 && head[..8] != [0u8; 8], RelayError::Empty);
        let seen = **ctx.accounts.spare.lamports.borrow();
        let left = ctx.accounts.user.try_lamports()?;
        msg!("{} {} {}", size, seen, left);
        Ok(())
    }

    pub fn tally(ctx: Context<Tally>) -> Result<()> {
        let mut pool = Account::<Pool>::try_from(&ctx.remaining_accounts[0])?;
        pool.count += 1;
        pool.exit(&crate::ID)?;
        let seen = Account::<Pool>::try_from(&ctx.remaining_accounts[1])?;
        require!(seen.count > 0, RelayError::Empty);
        let signer = Signer::try_from(&ctx.remaining_accounts[2])?;
        require!(signer.key() == pool.owner, RelayError::Stranger);
        let spare = UncheckedAccount::try_from(&ctx.remaining_accounts[3]);
        require!(spare.is_writable, RelayError::Locked);
        let system = Program::<System>::try_from(&ctx.remaining_accounts[4])?;
        require!(system.executable, RelayError::Locked);
        require!(ctx.accounts.user.is_signer, RelayError::Stranger);
        Ok(())
    }

    pub fn survey(ctx: Context<Survey>, floor: u64) -> Result<()> {
        let accounts = &ctx.remaining_accounts;
        for (a, b) in accounts.iter().zip(accounts.iter().skip(1)) {
            require!(a.key != b.key, RelayError::Twice);
        }
        for pair in accounts.windows(2) {
            require!(pair[0].key != pair[1].key, RelayError::Twice);
        }
        for chunk in accounts.chunks(2) {
            require!(chunk[0].is_writable, RelayError::Locked);
        }
        if let Some((head, tail)) = accounts.split_first() {
            require!(head.is_signer || tail.is_empty(), RelayError::Stranger);
        }
        match accounts.first() {
            Some(first) => require!(first.lamports() >= floor, RelayError::Empty),
            None => return err!(RelayError::Empty),
        }
        let [lead, ..] = ctx.remaining_accounts else {
            return err!(RelayError::Empty);
        };
        require!(!lead.executable, RelayError::Locked);
        let total = accounts
            .iter()
            .fold(0u64, |sum, a| if a.is_writable { sum + a.lamports() } else { sum });
        if let Some(poor) = accounts.iter().min_by(|a, b| a.is_signer.cmp(&b.is_signer)) {
            require!(poor.lamports() > 0 || !poor.is_writable, RelayError::Empty);
        }
        let writable = accounts
            .iter()
            .enumerate()
            .filter(|&(i, a)| i > 0 && a.is_writable)
            .count();
        let head = take(&mut accounts.iter())?;
        msg!("{} {} {}", total, writable, head.lamports());
        require!(ctx.accounts.user.is_signer, RelayError::Stranger);
        Ok(())
    }

    pub fn inspect<'info>(ctx: Context<'_, '_, '_, 'info, Inspect<'info>>) -> Result<()> {
        if let Some(witness) = &ctx.accounts.witness {
            require!(witness.is_signer, RelayError::Stranger);
        }
        let first: &AccountInfo<'info> = &ctx.remaining_accounts[0];
        require!(!first.executable, RelayError::Locked);
        let data = ctx.accounts.pool.to_account_info().try_borrow_data()?;
        require!(data.len() > 8, RelayError::Empty);
        Ok(())
    }

    pub fn grow(ctx: Context<Grow>, len: u64) -> Result<()> {
        let scratch = ctx.accounts.scratch.to_account_info();
        scratch.realloc(len as usize, false)?;
        scratch.assign(&crate::ID);
        ctx.accounts.ledger.count += 1;
        ctx.accounts.ledger.to_account_info().realloc(64, false)?;
        Ok(())
    }
}

fn pay<'info>(from: AccountInfo<'info>, to: AccountInfo<'info>, amount: u64) -> Result<()> {
    from.sub_lamports(amount)?;
    to.add_lamports(amount)?;
    Ok(())
}

fn take<'a, 'info>(iter: &mut Iter<'a, AccountInfo<'info>>) -> Result<&'a AccountInfo<'info>> {
    let next = next_account_info(iter)?;
    require!(next.is_writable, RelayError::Locked);
    Ok(next)
}

#[derive(Accounts)]
pub struct Forward<'info> {
    #[account(mut)]
    pub vault: Account<'info, Pool>,
    #[account(mut)]
    pub user: Signer<'info>,
}

#[derive(Accounts)]
pub struct Sweep<'info> {
    #[account(mut)]
    pub user: Signer<'info>,
    /// CHECK: emptied by hand
    #[account(mut)]
    pub spare: UncheckedAccount<'info>,
    /// CHECK: only its data is read
    pub probe: AccountInfo<'info>,
}

#[derive(Accounts)]
pub struct Tally<'info> {
    pub user: Signer<'info>,
}

#[derive(Accounts)]
pub struct Survey<'info> {
    pub user: Signer<'info>,
}

#[derive(Accounts)]
pub struct Inspect<'info> {
    pub pool: Account<'info, Pool>,
    /// CHECK: only its flags are read
    pub witness: Option<UncheckedAccount<'info>>,
}

#[derive(Accounts)]
pub struct Grow<'info> {
    /// CHECK: grown and handed to this program
    #[account(mut)]
    pub scratch: UncheckedAccount<'info>,
    #[account(mut)]
    pub ledger: Account<'info, Pool>,
}

#[account]
pub struct Pool {
    pub owner: Pubkey,
    pub count: u64,
}

#[error_code]
pub enum RelayError {
    #[msg("Nothing to move")]
    Empty,
    #[msg("Not writable")]
    Locked,
    #[msg("Unknown signer")]
    Stranger,
    #[msg("Same account twice")]
    Twice,
}
"#;

    #[test]
    fn balances_wrappers_and_iterator_shapes_carry_over() {
        let translation = run(RELAY).unwrap();
        let text = lib(&translation);
        // A debit and a credit of one amount are one move, whatever names
        // the accounts; a helper's accounts are references.
        has(&text, "transfer_lamports(ctx.accounts.vault.as_account(), ctx.accounts.user.as_account(), amount)?;");
        has(&text, "transfer_lamports(&ctx.remaining_accounts_raw()[0], &ctx.remaining_accounts_raw()[1], amount)?;");
        has(
            &text,
            "pay(ctx.accounts.user.as_account(), ctx.accounts.vault.as_account(), 1)?;",
        );
        has(&text, "fn pay<'info>(from: &AccountView<'info>, to: &AccountView<'info>, amount: u64) -> Result<()> { transfer_lamports(from, to, amount)?;");
        noted(
            &translation,
            "pay",
            "the parameter `from` took an `AccountInfo` by value",
        );
        noted(
            &translation,
            "forward",
            "where Anchor's `sub_lamports` returned `ArithmeticOverflow`",
        );
        // The balance and the data behind Anchor's `RefCell`s.
        has(&text, "dest.set_lamports(total)?; spare.set_lamports(0)?; transfer_lamports(ctx.accounts.user.as_account(), ctx.accounts.spare.as_account(), 1)?;");
        noted(
            &translation,
            "sweep",
            "where the original's subtraction from the balance panicked",
        );
        has(&text, "let size = ctx.accounts.probe.data_len(); let head = ctx.accounts.probe.try_borrow()?;");
        has(
            &text,
            "let seen = ctx.accounts.spare.lamports(); let left = ctx.accounts.user.lamports();",
        );
        // Wrappers built over the accounts after the context check what
        // Anchor's did; a layout written back with `exit` is held mutably.
        has(&text, "let mut pool = StateMut::<Pool>::try_new(&ctx.remaining_accounts_raw()[0], &crate::ID)?; { let value = pool.count.get() + 1; pool.count.set(value) }; let seen = State::<Pool>::try_new(&ctx.remaining_accounts_raw()[1], &crate::ID)?; require!(seen.count.get() > 0,");
        noted(&translation, "tally", "`exit(..)` is dropped");
        has(&text, "let signer = Signer::try_new(&ctx.remaining_accounts_raw()[2])?; require!(*signer.address() == pool.owner,");
        has(&text, "let spare = UncheckedAccount::new(&ctx.remaining_accounts_raw()[3]); require!(spare.is_writable(),");
        has(&text, "let system = Program::<System>::try_new(&ctx.remaining_accounts_raw()[4])?; require!(system.executable(),");
        // Both sides of a zip, runs, a split, a match, a slice pattern and
        // the closures of `fold`, `min_by` and `filter`.
        has(&text, "for (a, b) in accounts.iter().zip(accounts.iter().skip(1)) { require!(a.address() != b.address(),");
        has(&text, "require!(pair[0].address() != pair[1].address(),");
        has(&text, "require!(chunk[0].is_writable(),");
        has(&text, "require!(head.is_signer() || tail.is_empty(),");
        has(&text, "require!(first.lamports() >= floor,");
        has(&text, "let [lead, ..] = ctx.remaining_accounts_raw() else { return Err(ProgramError::from(RelayError::Empty)); }; require!(!lead.executable(),");
        has(
            &text,
            ".fold(0u64, |sum, a| if a.is_writable() { sum + a.lamports() } else { sum });",
        );
        has(&text, ".min_by(|a, b| a.is_signer().cmp(&b.is_signer()))");
        has(
            &text,
            "require!(poor.lamports() > 0 || !poor.is_writable(),",
        );
        has(&text, ".filter(|&(i, a)| i > 0 && a.is_writable())");
        has(&text, "fn take<'a, 'info>(iter: &mut Iter<'a, AccountView<'info>>) -> Result<&'a AccountView<'info>> { let next = iter.next().ok_or(ProgramError::NotEnoughAccountKeys)?; require!(next.is_writable(),");
        // An optional account, a lifetime the handler no longer declares,
        // and a second read of a layout held for reading.
        has(&text, "pub fn inspect(ctx: Ctx<Inspect>) -> ProgramResult { if let Some(witness) = &ctx.accounts.witness { require!(witness.is_signer(),");
        has(&text, "let first: &AccountView<'_> = &ctx.remaining_accounts_raw()[0]; require!(!first.executable(),");
        has(
            &text,
            "let data = ctx.accounts.pool.as_account().try_borrow()?;",
        );
        // Resizes, and an owner change, which Hopper marks `unsafe`.
        has(
            &text,
            "scratch.resize(len as usize)?; scratch.assign(&crate::ID);",
        );
        has(&text, "ctx.accounts.ledger.resize(64)?;");
        noted(&translation, "grow", "Build blocked");
        has(&text, "compile_error!");
        lacks(&text, "unsafe { scratch.assign");
        for gone in [
            "sub_lamports",
            "add_lamports",
            "lamports.borrow",
            "try_borrow_data",
            "try_borrow_mut_lamports",
            "try_lamports",
            "realloc",
            ".exit(",
            "try_from",
            "AccountInfo",
            "next_account_info",
            "'info, Inspect",
        ] {
            lacks(&text, gone);
        }
    }

    /// A second borrow of an account the context holds in place, and
    /// resizes the port cannot carry.
    const HELD: &str = r#"
use anchor_lang::prelude::*;

declare_id!("He1d111111111111111111111111111111111111111");

#[program]
pub mod held {
    use super::*;

    pub fn poke(ctx: Context<Poke>, len: u64, zero: bool) -> Result<()> {
        ctx.accounts.pool.count += 1;
        let info = ctx.accounts.pool.to_account_info();
        let bytes = info.try_borrow_mut_data()?;
        let first = ctx.accounts.pool.to_account_info().try_borrow_data()?;
        ctx.accounts.other.to_account_info().realloc(len as usize, zero && len > 0)?;
        ctx.accounts.reader.to_account_info().realloc(8, false)?;
        msg!("{} {}", bytes.len(), first.len());
        Ok(())
    }
}

#[derive(Accounts)]
pub struct Poke<'info> {
    #[account(mut)]
    pub pool: Account<'info, Pool>,
    /// CHECK: grown
    #[account(mut)]
    pub other: UncheckedAccount<'info>,
    pub reader: Account<'info, Pool>,
}

#[account]
pub struct Pool {
    pub count: u64,
}
"#;

    #[test]
    fn a_second_borrow_of_a_held_account_is_named() {
        let translation = run(HELD).unwrap();
        let text = lib(&translation);
        // Hopper refuses these at run time, so the port leaves them.
        has(&text, "let bytes = info.try_borrow_mut_data()?;");
        noted(&translation, "poke", "`info.try_borrow_mut_data()` is left as written: the context holds this account in place");
        has(
            &text,
            "let first = ctx.accounts.pool.as_account().try_borrow_data()?;",
        );
        noted(&translation, "poke", "holds this account in place for writing, and Hopper refuses a second borrow of its data");
        // A flag that does work, and a resize of an account held for
        // reading.
        has(
            &text,
            "ctx.accounts.other.as_account().realloc(len as usize, zero && len > 0)?;",
        );
        noted(
            &translation,
            "poke",
            "with a flag that does work is left as written",
        );
        has(
            &text,
            "ctx.accounts.reader.as_account().realloc(8, false)?;",
        );
        noted(
            &translation,
            "poke",
            "holds this account in place for reading, and Hopper refuses a resize",
        );
    }

    /// A club whose members sign as the accounts after the context.
    const CLUB: &str = r#"
#![no_std]

use quasar_lang::{prelude::*, zeropod::ArrayString};

declare_id!("C1ub111111111111111111111111111111111111111");

pub const SEATS: usize = 5;

#[account(discriminator = 3)]
#[seeds(b"club", founder: Address)]
pub struct Club {
    pub founder: Address,
    pub quorum: u8,
    pub bump: u8,
    #[max_len(16)]
    pub motto: String,
    #[max_len(5)]
    pub seats: Vec<Address>,
}

#[derive(InstructionData)]
pub struct Quorum {
    pub quorum: u8,
}

#[derive(InstructionData)]
pub struct Motto {
    pub motto: ArrayString<16>,
}

#[derive(Accounts)]
pub struct Found {
    #[account(mut)]
    pub founder: Signer,
    #[account(init(payer = founder), seeds(founder))]
    pub club: Pda<Account<Club>>,
    pub system_program: Program<SystemProgram>,
    pub seated: Remaining<Signer>,
}

#[derive(Accounts)]
pub struct Rename {
    #[account(mut)]
    pub founder: Signer,
    #[account(mut, has_one(founder), seeds(founder), realloc(payer = founder))]
    pub club: Pda<Account<Club>>,
    pub system_program: Program<SystemProgram>,
}

#[derive(Accounts)]
pub struct Vote {
    #[account(has_one(founder), seeds(founder))]
    pub club: Pda<Account<Club>>,
    pub founder: UncheckedAccount,
    pub voters: Remaining<Signer>,
}

#[program]
mod club {
    use super::*;

    #[instruction(0)]
    pub fn found(mut ctx: Ctx<Found, Quorum>) -> Result<()> {
        let mut seats = [Address::default(); SEATS];
        let mut count = 0;
        for seated in &mut ctx.accounts.seated {
            let seat = seats.get_mut(count).ok_or(ProgramError::InvalidArgument)?;
            *seat = *seated?.address();
            count += 1;
        }
        let club = &mut ctx.accounts.club;
        club.set_founder(*ctx.accounts.founder.address())?;
        club.set_quorum(ctx.data.quorum)?;
        club.set_seats(&seats[..count])?;
        Ok(())
    }

    #[instruction(1)]
    pub fn rename(mut ctx: Ctx<Rename, Motto>) -> Result<()> {
        ctx.accounts.club.set_motto(&ctx.data.motto)?;
        Ok(())
    }

    #[instruction(2)]
    pub fn vote(ctx: Ctx<Vote>) -> Result<()> {
        require!(ctx.accounts.voters.len() <= SEATS, ProgramError::InvalidArgument);
        let mut ayes = 0u8;
        for voter in ctx.accounts.voters {
            if ctx.accounts.club.seats().contains(voter?.address()) {
                ayes += 1;
            }
        }
        require!(ayes >= ctx.accounts.club.quorum(), ProgramError::MissingRequiredSignature);
        Ok(())
    }
}
"#;

    #[test]
    fn quasar_remaining_signers_and_bounded_fields_carry_over() {
        let translation = run(CLUB).unwrap();
        let text = lib(&translation);
        has(&text, "pub struct Club<'a> { pub founder: Address, pub quorum: u8, pub bump: u8, pub motto: String<'a, 16>, pub seats: Vec<'a, Address, 5>, }");
        // Quasar's bounded string argument is read in place, bounded.
        has(
            &text,
            "pub struct Motto<'a> { pub motto: BoundedStr<'a, 16>, }",
        );
        has(&text, "pub fn rename(ctx: Ctx<Rename>, motto: BoundedStr<'_, 16>) -> ProgramResult { ctx.accounts.club.set_motto(&motto)?;");
        noted(&translation, "rename", "became `BoundedStr<'_, 16>`");
        lacks(&text, "ArrayString");
        // The remaining accounts are the bound context's, each checked as
        // the wrapper the original named, where the body reads it.
        lacks(&text, "Remaining<");
        noted(
            &translation,
            "Found.seated",
            "`Remaining<Signer>` is dropped",
        );
        noted(
            &translation,
            "Vote.voters",
            "The port checks that each one signed",
        );
        has(&text, "for seated in ctx.remaining_accounts().iter().map(|account| account.and_then(Signer::try_new)) {");
        has(&text, "for voter in ctx.remaining_accounts().iter().map(|account| account.and_then(Signer::try_new)) {");
        has(
            &text,
            "require!(ctx.remaining_accounts().len() <= SEATS, ProgramError::InvalidArgument);",
        );
        // Created whole, never grown.
        has(&text, "space = Club::ALLOC_SPACE,");
        noted(&translation, "Rename.club", "`realloc` is dropped");
        lacks(&text, "realloc");
        // Setters and accessors: the fixed fields through the getters, the
        // tail through its methods.
        has(&text, "pub fn found(ctx: Ctx<Found>, quorum: u8) -> ProgramResult { ctx.accounts.club.tail_write(&Default::default())?;");
        has(
            &text,
            "club.get_mut()?.founder = *ctx.accounts.founder.address();",
        );
        has(&text, "club.get_mut()?.quorum = quorum;");
        has(&text, "let mut tail = club.tail_read()?; tail.seats = HopperVec::from_slice(&seats[..count])?; club.tail_write(&tail)?;");
        has(
            &text,
            "if ctx.accounts.club.seats()?.contains(voter?.address()) {",
        );
        has(&text, "require!(ayes >= ctx.accounts.club.get()?.quorum, ProgramError::MissingRequiredSignature);");
        lacks(&text, "quasar_lang");
    }

    /// A roll call, Quasar's: the accounts after the context with their
    /// entries, data and owners, a board written through `data_mut()`, and
    /// a copy of the clock.
    const ROSTER: &str = r#"
#![no_std]

use quasar_lang::prelude::*;

declare_id!("Rost3r1111111111111111111111111111111111111");

#[account(discriminator = 1)]
pub struct Roll {
    pub keeper: Address,
    pub seen: u64,
    pub stamp: i64,
}

#[error_code]
pub enum RosterError {
    Keeper,
    Short,
}

#[derive(Accounts)]
pub struct Call {
    pub keeper: Signer,
    #[account(mut, has_one(keeper))]
    pub roll: Account<Roll>,
    #[account(mut)]
    pub board: UncheckedAccount,
    pub clock: Sysvar<Clock>,
    pub members: Remaining<UncheckedAccount>,
}

#[derive(Accounts)]
pub struct Pick {
    pub keeper: Signer,
    pub members: Remaining<UncheckedAccount>,
}

#[program]
mod roster {
    use super::*;

    #[instruction(0)]
    pub fn call(mut ctx: Ctx<Call>) -> Result<()> {
        let now = ctx.accounts.clock.to_owned();
        let keeper = *ctx.accounts.keeper.address();
        let board = ctx.accounts.board.data_mut();
        let mut seen = 0u64;
        for (slot, member) in ctx.accounts.members.enumerate() {
            let member = member?;
            let entry = member.entry();
            if entry.is_writable() && member.data().is_empty() {
                board[slot] = u8::from(entry.is_signer());
                seen += 1;
            }
            require!(*member.owner() != keeper, RosterError::Keeper);
        }
        let total = ctx.accounts.roll.seen() + seen;
        ctx.accounts.roll.set_seen(total)?;
        ctx.accounts.roll.set_stamp(now.unix_timestamp)?;
        Ok(())
    }

    #[instruction(1)]
    pub fn pick(ctx: Ctx<Pick>) -> Result<()> {
        let first = ctx.accounts.members.next().ok_or(RosterError::Short)??;
        require!(first.address() != ctx.accounts.keeper.address(), RosterError::Keeper);
        Ok(())
    }
}
"#;

    #[test]
    fn quasar_entries_data_and_sysvar_copies_carry_over() {
        let translation = run(ROSTER).unwrap();
        let text = lib(&translation);
        // A copy of the clock is the sysvar.
        has(&text, "let now = Clock::get()?;");
        // A wrapper field's data is a checked borrow, bound `mut` to write
        // through.
        has(
            &text,
            "let mut board = ctx.accounts.board.try_borrow_mut()?;",
        );
        // The accounts after the context: the adapter carries over, each
        // account out of its `Result` is the view, its entry is itself, and
        // the length of its data takes no borrow.
        has(&text, "for (slot, member) in ctx.remaining_accounts().iter().enumerate() { let member = member?; let entry = member; if entry.is_writable() && member.is_data_empty() { board[slot] = u8::from(entry.is_signer());");
        has(
            &text,
            "require!(!member.owned_by(&keeper), ProgramError::from(RosterError::Keeper));",
        );
        for gone in [
            ".entry()",
            ".data()",
            "data_mut",
            "to_owned",
            "Sysvar<",
            "Remaining<",
        ] {
            lacks(&text, gone);
        }
        assert!(
            !translation.notes.iter().any(|n| n.contains("enumerate")),
            "{:#?}",
            translation.notes
        );
        // A call that reads on from the cursor would start over on each new
        // iterator, so it is left as written, and named.
        has(
            &text,
            "let first = ctx.accounts.members.next().ok_or(RosterError::Short)??;",
        );
        noted(
            &translation,
            "pick",
            "`ctx.accounts.members.next(..)` is left as written",
        );
        noted(
            &translation,
            "pick",
            "Bind one iterator, `let mut rest = ctx.remaining_accounts().iter();`",
        );
    }

    /// Seeds that slice a temporary, an argument's bytes and a field of
    /// another account read through its load.
    const MINTED: &str = r#"
use anchor_lang::prelude::*;

declare_id!("Mint3d1111111111111111111111111111111111111");

#[program]
pub mod minted {
    use super::*;

    pub fn stamp(ctx: Context<Stamp>, serial: u64) -> Result<()> {
        ctx.accounts.ticket.serial = serial;
        Ok(())
    }
}

#[derive(Accounts)]
#[instruction(serial: u64)]
pub struct Stamp<'info> {
    #[account(mut)]
    pub owner: Signer<'info>,
    pub book: Account<'info, Book>,
    #[account(
        init,
        payer = owner,
        space = 8 + 8,
        seeds = [b"ticket", serial.to_le_bytes().as_ref(), book.edition.to_be_bytes().as_ref(), book.keeper.as_ref()],
        bump
    )]
    pub ticket: Account<'info, Ticket>,
    pub system_program: Program<'info, System>,
}

#[account]
pub struct Book {
    pub keeper: Pubkey,
    pub edition: u32,
}

#[account]
pub struct Ticket {
    pub serial: u64,
}
"#;

    #[test]
    fn a_seed_that_slices_a_temporary_borrows_what_lasts() {
        let translation = run(MINTED).unwrap();
        let text = lib(&translation);
        // Hopper's derive keeps the value of each seed alive, not what a
        // slice of it borrows.
        has(&text, "&serial.to_le_bytes(),");
        has(&text, ".edition.get().to_be_bytes(),");
        has(&text, ".keeper.to_bytes()");
        lacks(&text, "to_le_bytes().as_ref()");
        lacks(&text, "to_be_bytes().as_ref()");
        lacks(&text, ".keeper.as_array()");
    }

    #[test]
    fn a_file_that_calls_tail_methods_imports_their_trait() {
        let files = vec![
            (
                PathBuf::from("lib.rs"),
                r#"
use anchor_lang::prelude::*;

pub mod instructions;
pub mod state;

use instructions::*;
pub use state::*;

declare_id!("She1f11111111111111111111111111111111111111");

#[program]
pub mod shelf {
    use super::*;

    pub fn open(ctx: Context<Open>, label: String) -> Result<()> {
        instructions::open::handler(ctx, label)
    }
}
"#
                .to_owned(),
            ),
            (
                PathBuf::from("state.rs"),
                r#"
use anchor_lang::prelude::*;

#[account]
#[derive(InitSpace)]
pub struct Shelf {
    pub keeper: Pubkey,
    #[max_len(12)]
    pub label: String,
}
"#
                .to_owned(),
            ),
            (
                PathBuf::from("instructions/mod.rs"),
                "pub mod open;\npub use open::*;\n".to_owned(),
            ),
            (
                PathBuf::from("instructions/open.rs"),
                r#"
use anchor_lang::prelude::*;

use crate::state::Shelf;

#[derive(Accounts)]
pub struct Open<'info> {
    #[account(mut)]
    pub keeper: Signer<'info>,
    #[account(init, payer = keeper, space = 8 + Shelf::INIT_SPACE)]
    pub shelf: Account<'info, Shelf>,
    pub system_program: Program<'info, System>,
}

pub fn handler(ctx: Context<Open>, label: String) -> Result<()> {
    ctx.accounts.shelf.keeper = ctx.accounts.keeper.key();
    ctx.accounts.shelf.label = label;
    Ok(())
}
"#
                .to_owned(),
            ),
        ];
        let translation = translate_files(Path::new("src"), files, &|| {
            Ok(Some(pinocchio::Version::Twelve))
        })
        .unwrap();
        for (path, text) in &translation.files {
            if let Err(e) = syn::parse_file(text) {
                panic!("{} does not parse back: {e}\n{text}", path.display());
            }
        }
        // The handler writes the empty tail. The root's glob of the
        // layout's module brings the trait in.
        let root = lib(&translation);
        has(
            &root,
            "ctx.accounts.shelf.tail_write(&Default::default())?;",
        );
        lacks(&root, "ShelfAccountTailExt");
        // The file that sets the text imports it next to the layout.
        let open = file(&translation, "instructions/open.rs");
        has(
            &open,
            "use crate::state::Shelf; use crate::state::ShelfAccountTailExt;",
        );
        has(
            &open,
            "ctx.accounts.shelf.get_mut()?.keeper = *ctx.accounts.keeper.key();",
        );
        has(&open, "ctx.accounts.shelf.set_label(&label)?;");
        // The layout's own module has it already.
        lacks(&file(&translation, "state.rs"), "AccountTailExt");
        lacks(&file(&translation, "instructions/mod.rs"), "AccountTailExt");
    }

    const LANTERN: &str = r#"
use anchor_lang::prelude::*;

declare_id!("Lantern111111111111111111111111111111111111");

#[program]
pub mod lantern {
    use super::*;

    pub fn trim(ctx: Context<Trim>, length: u64) -> Result<()> {
        ctx.accounts.lamp.wick.length = length;
        let bump = ctx.bumps.lamp.wick;
        msg!("trimmed {} at {}", ctx.accounts.lamp.wick.key(), bump);
        Ok(())
    }

    pub fn refill(ctx: Context<Refill>, amount: u64) -> Result<()> {
        let lamp = &mut ctx.accounts.lamp;
        lamp.oil.level += amount;
        require!(lamp.oil.level <= 100, LanternError::Spilled);
        Ok(())
    }

    pub fn inspect(ctx: Context<Refill>, _amount: u64) -> Result<()> {
        look(&ctx.accounts.lamp)
    }
}

fn look(lamp: &Lamp) -> Result<()> {
    require!(lamp.oil.level > 0, LanternError::Dry);
    Ok(())
}

#[derive(Accounts)]
#[instruction(length: u64)]
pub struct Lamp<'info> {
    pub keeper: Signer<'info>,
    #[account(mut, has_one = keeper, seeds = [b"wick", keeper.key().as_ref()], bump)]
    pub wick: Account<'info, Wick>,
    #[account(mut, has_one = wick @ LanternError::Mismatch)]
    pub oil: Account<'info, Oil>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Trim<'info> {
    #[account(constraint = lamp.oil.level > 0 @ LanternError::Dry)]
    pub lamp: Lamp<'info>,
    #[account(mut)]
    pub payer: Signer<'info>,
}

#[derive(Accounts)]
pub struct Refill<'info> {
    pub lamp: Lamp<'info>,
    pub system_program: Program<'info, System>,
}

#[account]
pub struct Wick {
    pub keeper: Pubkey,
    pub length: u64,
}

#[account]
pub struct Oil {
    pub wick: Pubkey,
    pub level: u64,
}

#[error_code]
pub enum LanternError {
    #[msg("the lamp is dry")]
    Dry,
    #[msg("the oil is not this wick's")]
    Mismatch,
    #[msg("the lamp spilled")]
    Spilled,
}
"#;

    #[test]
    fn nested_accounts_are_written_out_in_place() {
        let translation = run(LANTERN).unwrap();
        let text = lib(&translation);
        if std::env::var_os("HOPPER_PORT_SHOW").is_some() {
            eprintln!("{text}\n{:#?}", translation.notes);
        }
        // The nested accounts take the nested field's place, in order. The
        // System program keeps its name where the outer struct has none.
        has(
            &text,
            "pub struct Trim<'info> { pub lamp_keeper: Signer<'info>,",
        );
        lacks(&text, "#[composite]");
        lacks(&text, "pub lamp: Lamp<'info>");
        has(&text, "pub lamp_oil: StateMut<'info, Oil>,");
        has(&text, "pub system_program: Program<'info, System>, #[account(mut)] pub payer: Signer<'info>, }");
        has(&text, "pub lamp_system_program: Program<'info, System>, pub system_program: Program<'info, System>, }");
        // Each outer struct reads the nested struct's argument list.
        has(&text, "#[instruction(length: u64)] pub struct Trim<'info>");
        has(
            &text,
            "#[instruction(length: u64)] pub struct Refill<'info>",
        );
        // `has_one` across a renamed account is a constraint now, with the
        // original's error when it named one.
        has(&text, "constraint = lamp_wick.load::<Wick>()?.keeper == *lamp_keeper.address() @ ProgramError::InvalidAccountData, seeds = [b\"wick\", lamp_keeper], bump");
        has(&text, "constraint = lamp_oil.load::<Oil>()?.wick == *lamp_wick.address() @ LanternError::Mismatch");
        lacks(&text, "has_one = lamp_");
        noted(
            &translation,
            "Trim.lamp_wick",
            "`has_one = keeper` became the constraint `lamp_wick.keeper == lamp_keeper.key()`",
        );
        // The constraint on the nested field checks on its last account.
        noted(&translation, "Trim.lamp", "the last of its accounts");
        has(&text, "#[account(constraint = lamp_oil.load::<Oil>()?.level.get() > 0 @ LanternError::Dry)] pub system_program: Program<'info, System>,");
        // Bodies read the accounts by their new names, through a local
        // that stood for the nested struct too.
        lacks(&text, "ctx.accounts.lamp.");
        lacks(&text, "ctx.bumps.lamp.");
        has(&text, "ctx.accounts.lamp_wick.length.set(length);");
        has(&text, "let bump = ctx.bumps.lamp_wick;");
        lacks(&text, "let lamp = &mut ctx.accounts.lamp;");
        has(&text, "require!(ctx.accounts.lamp_oil.level.get() <= 100,");
        noted(
            &translation,
            "Trim.lamp",
            "`lamp_keeper`, `lamp_wick`, `lamp_oil`, `system_program`",
        );
        noted(
            &translation,
            "Refill.lamp",
            "`lamp_keeper`, `lamp_wick`, `lamp_oil`, `lamp_system_program`",
        );
        has(&text, "look(&ctx.accounts.lamp_oil)");
        has(&text, "fn look(lamp: &Oil)");
        has(&text, "lamp.level.get()");
        noted(&translation, "look", "borrows the");
        // The nested struct stays a context of its own.
        has(&text, "pub struct Lamp<'info> { pub keeper: Signer<'info>,");
    }

    const BELLOWS: &str = r#"
use anchor_lang::prelude::*;
use anchor_lang::solana_program::log::sol_log_data;
use anchor_spl::associated_token::get_associated_token_address;
use anchor_spl::token::TokenAccount;

declare_id!("Smithy1111111111111111111111111111111111111");

pub const FORGE: Pubkey = Pubkey::from_str_const("Forge111111111111111111111111111111111111111");

#[program]
pub mod bellows {
    use super::*;

    pub fn pump(ctx: Context<Pump>, big: u64) -> Result<()> {
        let small: u8 = big.try_into()?;
        let wide = u32::try_from(big)?;
        if small == 0 {
            return Err(Error::from(BellowsError::Cold).with_source(source!()));
        }
        let rent = Rent::from_account_info(&ctx.accounts.rent)?;
        let floor = rent.minimum_balance(TokenAccount::LEN);
        let wrapped = spl_token::native_mint::id();
        let expected = get_associated_token_address(&ctx.accounts.smith.key(), &wrapped);
        require_keys_eq!(expected, FORGE, BellowsError::Cold);
        sol_log_data(&[&floor.to_le_bytes(), &wide.to_le_bytes()]);
        Ok(())
    }
}

#[derive(Accounts)]
pub struct Pump<'info> {
    pub smith: Signer<'info>,
    pub rent: Sysvar<'info, Rent>,
}

pub struct Tongs<T: AnchorSerialize + Clone> {
    pub grip: T,
}

pub struct Apron {
    pub owner: String,
    pub stains: Vec<u64>,
}

pub type Sparks = Vec<u8>;

#[error_code]
pub enum BellowsError {
    #[msg("the forge is cold")]
    Cold,
}
"#;

    const KESTREL: &str = r#"
use anchor_lang::prelude::*;

declare_id!("Kestre1111111111111111111111111111111111111");

pub const PERCH: Pubkey = Pubkey::from_str_const("Perch11111111111111111111111111111111111111");

#[program]
pub mod kestrel {
    use super::*;

    pub fn band(ctx: Context<Band>, ring: Ring, window: Window) -> Result<()> {
        require!(window.closes > window.opens, KestrelError::Backwards);
        let nest = &mut ctx.accounts.nest;
        nest.keeper = ctx.accounts.keeper.key();
        nest.ring = ring;
        nest.hatched = window.opens;
        nest.bump = ctx.bumps.nest;
        emit!(Banded {
            ring_code: ring.code,
            site: "north".to_string(),
        });
        Ok(())
    }

    pub fn rename(ctx: Context<Rename>, label: String) -> Result<()> {
        emit!(Renamed {
            nest: ctx.accounts.nest.key(),
            label: label.clone(),
            weight: 3,
        });
        emit_cpi!(Renamed {
            nest: ctx.accounts.nest.key(),
            label: label.clone(),
            weight: 4,
        });
        Ok(())
    }

    pub fn audit(ctx: Context<Audit>, sample: Nest) -> Result<()> {
        require!(sample.hatched == ctx.accounts.nest.hatched, KestrelError::Backwards);
        Ok(())
    }

    pub fn roost(ctx: Context<Roost>) -> Result<()> {
        msg!("roost {}", ctx.accounts.perch.key());
        Ok(())
    }

    pub fn flock(
        _ctx: Context<Audit>,
        rings: Vec<Ring>,
        weights: Vec<u16>,
        keepers: Vec<Pubkey>,
        _tags: Vec<u8>,
        note: Vec<u8>,
    ) -> Result<()> {
        require!(rings.len() == weights.len(), KestrelError::Backwards);
        msg!("{} keepers, {} bytes", keepers.len(), note.len());
        Ok(())
    }

    #[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy)]
    pub struct Window {
        pub opens: i64,
        pub closes: i64,
    }
}

#[derive(Accounts)]
#[instruction(ring: Ring)]
pub struct Band<'info> {
    #[account(mut)]
    pub keeper: Signer<'info>,
    #[account(
        init,
        payer = keeper,
        space = 8 + Nest::INIT_SPACE,
        seeds = [b"nest", keeper.key().as_ref(), &ring.code.to_le_bytes()],
        bump
    )]
    pub nest: Account<'info, Nest>,
    pub system_program: Program<'info, System>,
}

#[event_cpi]
#[derive(Accounts)]
pub struct Rename<'info> {
    pub nest: Account<'info, Nest>,
}

#[derive(Accounts)]
pub struct Audit<'info> {
    pub nest: Account<'info, Nest>,
}

#[derive(Accounts)]
pub struct Roost<'info> {
    #[account(seeds = [b"perch", PERCH.as_ref()], seeds::program = registry, bump)]
    pub perch: UncheckedAccount<'info>,
    /// CHECK: the registry program the perch derives under.
    pub registry: UncheckedAccount<'info>,
    pub nest: Account<'info, Nest>,
    #[account(constraint = nest.keeper() == keeper.key() @ KestrelError::Stranger)]
    pub keeper: Signer<'info>,
}

#[derive(AnchorSerialize, AnchorDeserialize, InitSpace, Clone, Copy, PartialEq, Eq, Debug)]
pub struct Ring {
    pub code: u32,
    pub color: [u8; 3],
    pub banded: bool,
}

#[account]
#[derive(InitSpace)]
pub struct Nest {
    pub keeper: Pubkey,
    pub ring: Ring,
    pub hatched: i64,
    pub bump: u8,
}

impl Nest {
    pub fn keeper(&self) -> Pubkey {
        self.keeper
    }
}

#[derive(AnchorSerialize, AnchorDeserialize, Clone)]
pub struct Logbook {
    pub entries: Vec<u64>,
    pub keeper: Pubkey,
}

#[event]
pub struct Banded {
    pub ring_code: u32,
    pub site: String,
}

#[event]
pub struct Renamed {
    pub nest: Pubkey,
    pub label: String,
    pub weight: u8,
}

#[error_code]
pub enum KestrelError {
    #[msg("the window closes before it opens")]
    Backwards,
    #[msg("not the keeper of this nest")]
    Stranger,
}
"#;

    #[test]
    fn borsh_structs_arguments_and_text_events_take_hoppers_forms() {
        let translation = run(KESTREL).unwrap();
        let text = lib(&translation);
        if std::env::var_os("HOPPER_PORT_SHOW").is_some() {
            eprintln!("{text}\n{:#?}", translation.notes);
        }
        // A Borsh struct of fixed fields is a pod, and an argument too.
        has(&text, "#[hopper::pod] #[hopper::args] #[derive(Clone, Copy, PartialEq, Eq, Debug)] #[repr(C)] pub struct Ring {");
        has(
            &text,
            "pub code: WireU32, pub color: [u8; 3], pub banded: WireBool,",
        );
        noted(
            &translation,
            "Ring",
            "the bytes a `#[hopper::pod]` struct of wire fields holds",
        );
        // One declared among the handlers is too.
        has(
            &text,
            "#[hopper::pod] #[hopper::args] #[derive(Clone, Copy)] #[repr(C)] pub struct Window {",
        );
        has(&text, "pub opens: WireI64,");
        // The handler takes each by reference and reads a copy.
        has(
            &text,
            "pub fn band(ctx: Ctx<Band>, ring: &Ring, window: &Window) -> ProgramResult {",
        );
        has(&text, "let ring: Ring = *ring;");
        has(&text, "let window: Window = *window;");
        has(&text, "window.closes.get() > window.opens.get()");
        noted(
            &translation,
            "band",
            "became `&Ring`, read in place from the instruction data",
        );
        // The context takes it the same way, and its seed reads the field.
        has(&text, "#[instruction(ring: &Ring)]");
        has(&text, "&ring.code.get().to_le_bytes()");
        has(&text, "#[instruction(0, ctx_args = 1)]");
        // A layout of fixed fields is an argument as itself.
        has(&text, "#[account] #[hopper::args] pub struct Nest {");
        has(
            &text,
            "pub fn audit(ctx: Ctx<Audit>, sample: &Nest) -> ProgramResult {",
        );
        has(&text, "let sample: Nest = *sample;");
        has(&text, "sample.hatched.get()");
        // A constant seed, the program an account names, a layout's method.
        has(
            &text,
            "seeds = [b\"perch\", PERCH], seeds::program = *registry.address(), bump",
        );
        has(&text, "constraint = nest.load::<Nest>()?.keeper() == *keeper.address() @ KestrelError::Stranger");
        // A struct that holds a vector stays plain, and says why.
        noted(
            &translation,
            "Logbook",
            "`entries: alloc::vec::Vec<u64>` is not a type a `#[hopper::pod]` struct holds",
        );
        has(&text, "pub entries: alloc::vec::Vec<u64>,");
        // An event with text is a struct over borrowed text, logged by its
        // own `emit()`.
        has(
            &text,
            "pub struct Banded<'a> { pub ring_code: u32, pub site: &'a str, }",
        );
        let tag = event_tag("Banded");
        has(&text, &format!("pub const EVENT_TAG: u8 = {tag};"));
        has(&text, "hopper::events::emit_slices(&[&[Self::EVENT_TAG], &self.ring_code.to_le_bytes(), &(self.site.len() as u32).to_le_bytes(), self.site.as_bytes()]);");
        has(
            &text,
            "Banded { ring_code: ring.code.get(), site: \"north\" }.emit();",
        );
        has(&text, "pub label: &'a str,");
        has(&text, "&[self.weight]");
        has(&text, "self.nest.as_array()");
        has(&text, "label, weight: 3 }.emit();");
        lacks(&text, "emit!(");
        noted(
            &translation,
            "Banded",
            "its `emit()` logs one `sol_log_data` entry",
        );
        // A vector of fixed elements is a bounded slice, read in place, its
        // bound the most that fit in the largest instruction data. A last
        // vector of bytes is the rest of the data.
        has(&text, "rings: BoundedSlice<'_, Ring, 1279>, weights: BoundedSlice<'_, WireU16, 5119>, keepers: BoundedSlice<'_, Address, 319>, _tags: BoundedSlice<'_, u8, 10238>, note: &[u8],");
        has(&text, "let rings = rings.as_slice(); let weights = weights.as_slice(); let keepers = keepers.as_slice();");
        lacks(&text, "let _tags");
        noted(
            &translation,
            "flock",
            "each element a `WireU16` read with `.get()`",
        );
        noted(&translation, "flock", "where Borsh wrote a 4-byte length");
        // A self-CPI sends a text event's fields, written out once.
        has(&text, "label, weight: 4 }.written()?)?;");
        has(&text, "pub fn written(&self) -> Result<crate::EventBytes<");
        assert_eq!(text.matches("pub fn written(").count(), 1);
        has(&text, "pub struct EventBytes<const BYTE: u8> {");
        has(&text, "impl<const BYTE: u8> hopper::hopper_runtime::cpi_event::CpiEvent for EventBytes<BYTE> {");
        noted(
            &translation,
            "Renamed",
            "`emit_cpi!` of it sends the same fields",
        );
    }

    #[test]
    fn library_names_and_conversions_take_hoppers_forms() {
        let translation = run(BELLOWS).unwrap();
        let text = lib(&translation);
        if std::env::var_os("HOPPER_PORT_SHOW").is_some() {
            eprintln!("{text}\n{:#?}", translation.notes);
        }
        // Anchor's error value, without the log line it added.
        has(&text, "return Err(ProgramError::from(BellowsError::Cold));");
        lacks(&text, "source!");
        lacks(&text, "with_source");
        // A failed integer conversion is Anchor's 4102.
        has(
            &text,
            "let small: u8 = big.try_into().map_err(|_| ProgramError::Custom(4102))?;",
        );
        has(
            &text,
            "let wide = u32::try_from(big).map_err(|_| ProgramError::Custom(4102))?;",
        );
        noted(&translation, "pump", "`InvalidNumericConversion`");
        // The sysvar, the token length, the native mint and the ATA.
        has(&text, "let rent = Rent::get()?;");
        has(&text, "hopper::token::SPL_TOKEN_ACCOUNT_LEN");
        has(
            &text,
            "let wrapped = hopper::address!(\"So11111111111111111111111111111111111111112\");",
        );
        has(&text, "hopper::associated_token::derive_ata(");
        lacks(&text, "get_associated_token_address(");
        // One log entry of the parts.
        has(
            &text,
            "hopper::events::emit_slices(&[&floor.to_le_bytes(), &wide.to_le_bytes()]);",
        );
        // A constant address.
        has(&text, "pub const FORGE: Address = hopper::address!(\"Forge111111111111111111111111111111111111111\");");
        // Borsh bounds go; plain types keep the standard collections.
        has(&text, "pub struct Tongs<T: Clone>");
        lacks(&text, "AnchorSerialize");
        has(&text, "extern crate alloc;");
        has(&text, "pub owner: alloc::string::String,");
        has(&text, "pub stains: alloc::vec::Vec<u64>,");
        has(&text, "pub type Sparks = alloc::vec::Vec<u8>;");
        noted(
            &translation,
            "Apron",
            "`String` as `alloc::string::String` and `Vec<T>` as `alloc::vec::Vec<T>`",
        );
    }
}
