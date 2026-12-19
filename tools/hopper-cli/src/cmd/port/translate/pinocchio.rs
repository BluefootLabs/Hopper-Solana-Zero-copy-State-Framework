//! Pinocchio programs. Hopper's raw layer has Pinocchio's shape: an
//! entrypoint hands one function the program id, the accounts and the
//! instruction data, and each account is a view into the loader's input.
//! A Pinocchio program therefore ports name by name and stays the same
//! program, with the same instruction bytes, account bytes and error
//! codes. Where a Hopper call behaves differently, `PORTING.md` says so,
//! and only for the calls the program makes.

use super::{attribute_tokens, comments, layout, print, Notes, Translation, Views};
use proc_macro2::{Span, TokenStream};
use quote::{quote, ToTokens};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::visit_mut::{self, VisitMut};
use syn::{
    parse_quote, Expr, FnArg, GenericArgument, GenericParam, Item, Member, Pat, PathArguments,
    ReturnType, Stmt, Token, Type, UnOp, UseTree,
};

mod token;

/// The Pinocchio release a program was written for. The account view's
/// methods changed between them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Version {
    /// 0.8: the handler takes `&[AccountInfo]`, an address is `Pubkey`, a
    /// plain `[u8; 32]`, and `owner()` is unsafe.
    Eight,
    /// 0.9: as 0.8, with a safe `owner()`.
    Nine,
    /// 0.10: the handler takes `&[AccountView]`, and `owner()` is unsafe
    /// and returns a reference.
    Ten,
    /// 0.11: the handler takes `&mut [AccountView]`, and `owner()` is safe
    /// and returns a reference.
    Eleven,
    /// 0.12: `owner()` returns the address by value, and `assign` is safe.
    Twelve,
}

/// The crates of Pinocchio and of the Solana interfaces it re-exports. A
/// path that starts with one of them is the original's, not the port's.
const ROOTS: &[&str] = &[
    "pinocchio",
    "pinocchio_pubkey",
    "pinocchio_system",
    "pinocchio_token",
    "solana_account_view",
    "solana_address",
    "solana_program_error",
    "solana_instruction_view",
];

/// What Hopper replaces in the manifest, whether or not the port's source
/// still names it.
pub const REPLACED: &[&str] = &[
    "pinocchio",
    "pinocchio-pubkey",
    "pinocchio-system",
    "pinocchio-token",
    "solana-account-view",
    "solana-address",
    "solana-program-error",
    "solana-instruction-view",
];

/// Pinocchio's own paths to the crates it re-exports. 0.8 and 0.9 named
/// the same items in modules of their own, which lead to the same place:
/// `AccountInfo` is the view, `Pubkey` the address, and the instruction
/// types are the ones 0.10 moved to `solana-instruction-view`.
const ALIASES: &[(&str, &str)] = &[
    ("pinocchio::account", "solana_account_view"),
    ("pinocchio::AccountView", "solana_account_view::AccountView"),
    ("pinocchio::address", "solana_address"),
    ("pinocchio::Address", "solana_address::Address"),
    ("pinocchio::error", "solana_program_error"),
    (
        "pinocchio::ProgramResult",
        "solana_program_error::ProgramResult",
    ),
    ("pinocchio::instruction", "solana_instruction_view"),
    ("pinocchio::cpi", "solana_instruction_view::cpi"),
    ("pinocchio::entrypoint::lazy", "pinocchio::entrypoint"),
    (
        "pinocchio::entrypoint::ProgramResult",
        "solana_program_error::ProgramResult",
    ),
    ("pinocchio::entrypoint::SUCCESS", "pinocchio::SUCCESS"),
    // 0.8 and 0.9.
    ("pinocchio::account_info", "solana_account_view"),
    (
        "solana_account_view::AccountInfo",
        "solana_account_view::AccountView",
    ),
    ("pinocchio::pubkey", "solana_address"),
    ("solana_address::Pubkey", "solana_address::Address"),
    (
        "solana_address::PUBKEY_BYTES",
        "solana_address::ADDRESS_BYTES",
    ),
    (
        "solana_address::find_program_address",
        "solana_address::Address::find_program_address",
    ),
    (
        "solana_address::try_find_program_address",
        "solana_address::Address::try_find_program_address",
    ),
    (
        "solana_address::create_program_address",
        "solana_address::Address::create_program_address",
    ),
    ("pinocchio::program_error", "solana_program_error"),
    ("pinocchio::program", "solana_instruction_view::cpi"),
    (
        "solana_instruction_view::Instruction",
        "solana_instruction_view::InstructionView",
    ),
    (
        "solana_instruction_view::AccountMeta",
        "solana_instruction_view::InstructionAccount",
    ),
    (
        "solana_instruction_view::Account",
        "solana_instruction_view::cpi::CpiAccount",
    ),
    (
        "solana_instruction_view::Seed",
        "solana_instruction_view::cpi::Seed",
    ),
    (
        "solana_instruction_view::Signer",
        "solana_instruction_view::cpi::Signer",
    ),
    // `pinocchio::lazy_entrypoint` is a module and a macro both, so only
    // the items under it are aliased.
    (
        "pinocchio::lazy_entrypoint::InstructionContext",
        "pinocchio::entrypoint::InstructionContext",
    ),
    (
        "pinocchio::lazy_entrypoint::MaybeAccount",
        "pinocchio::entrypoint::MaybeAccount",
    ),
    ("pinocchio_pubkey::pinocchio", "pinocchio"),
    (
        "pinocchio_pubkey::reexport::Pubkey",
        "solana_address::Address",
    ),
];

/// Each Pinocchio item with a Hopper item of the same use, by the path
/// [`canonical`] gives it. A prefix maps everything under it.
const NAMES: &[(&str, &str)] = &[
    (
        "solana_account_view::AccountView",
        "hopper::prelude::AccountView",
    ),
    ("solana_account_view::Ref", "hopper::substrate::Ref"),
    ("solana_account_view::RefMut", "hopper::substrate::RefMut"),
    ("solana_address::Address", "hopper::prelude::Address"),
    ("solana_address::address", "hopper::address"),
    ("solana_address::declare_id", "hopper::declare_id"),
    (
        "solana_program_error::ProgramError",
        "hopper::prelude::ProgramError",
    ),
    (
        "solana_program_error::ProgramResult",
        "hopper::prelude::ProgramResult",
    ),
    (
        "solana_instruction_view::InstructionView",
        "hopper::cpi::InstructionView",
    ),
    (
        "solana_instruction_view::InstructionAccount",
        "hopper::cpi::InstructionAccount",
    ),
    ("solana_instruction_view::seeds", "hopper::seeds"),
    ("solana_instruction_view::cpi::Seed", "hopper::cpi::Seed"),
    (
        "solana_instruction_view::cpi::Signer",
        "hopper::cpi::Signer",
    ),
    ("solana_instruction_view::cpi::seeds", "hopper::seeds"),
    (
        "solana_instruction_view::cpi::invoke",
        "hopper::cpi::invoke_borrow_checked",
    ),
    (
        "solana_instruction_view::cpi::invoke_signed",
        "hopper::cpi::invoke_signed_borrow_checked",
    ),
    (
        "solana_instruction_view::cpi::invoke_unchecked",
        "hopper::cpi::invoke_unchecked",
    ),
    (
        "solana_instruction_view::cpi::invoke_signed_unchecked",
        "hopper::cpi::invoke_signed_unchecked",
    ),
    (
        "solana_instruction_view::cpi::invoke_with_bounds",
        "hopper::cpi::invoke_with_bounds",
    ),
    (
        "solana_instruction_view::cpi::invoke_signed_with_bounds",
        "hopper::cpi::invoke_signed_with_bounds",
    ),
    (
        "solana_instruction_view::cpi::set_return_data",
        "hopper::cpi::set_return_data",
    ),
    (
        "solana_instruction_view::cpi::get_return_data",
        "hopper::cpi::get_return_data",
    ),
    (
        "solana_instruction_view::cpi::ReturnData",
        "hopper::cpi::ReturnData",
    ),
    (
        "solana_instruction_view::cpi::MAX_RETURN_DATA",
        "hopper::cpi::MAX_RETURN_DATA",
    ),
    (
        "solana_instruction_view::cpi::MAX_STATIC_CPI_ACCOUNTS",
        "hopper::cpi::MAX_STATIC_CPI_ACCOUNTS",
    ),
    (
        "solana_instruction_view::cpi::CpiAccount",
        "hopper::cpi::CpiAccount",
    ),
    ("pinocchio::sysvars::rent::Rent", "hopper::sysvar::Rent"),
    (
        "pinocchio::sysvars::rent::ACCOUNT_STORAGE_OVERHEAD",
        "hopper::sysvar::ACCOUNT_STORAGE_OVERHEAD",
    ),
    ("pinocchio::sysvars::clock::Clock", "hopper::sysvar::Clock"),
    ("pinocchio::SUCCESS", "hopper::substrate::SUCCESS"),
    (
        "pinocchio::entrypoint::InstructionContext",
        "hopper::prelude::LazyContext",
    ),
    ("pinocchio_system::instructions", "hopper::system"),
    ("pinocchio_system::ID", "hopper::system::SYSTEM_PROGRAM_ID"),
    ("pinocchio_token::instructions", "hopper::token"),
    (
        "pinocchio_token::instructions::AuthorityType",
        "hopper::token::TokenAuthorityType",
    ),
    (
        "pinocchio_token::instructions::MAX_MULTISIG_SIGNERS",
        "hopper::token::MAX_TOKEN_MULTISIG_SIGNERS",
    ),
    ("pinocchio_token::ID", "hopper::token::TOKEN_PROGRAM_ID"),
    (
        "solana_address::ADDRESS_BYTES",
        "hopper::hopper_runtime::address::ADDRESS_BYTES",
    ),
    (
        "solana_address::MAX_SEED_LEN",
        "hopper::hopper_runtime::address::MAX_SEED_LEN",
    ),
    (
        "solana_address::MAX_SEEDS",
        "hopper::hopper_runtime::address::MAX_SEEDS",
    ),
    (
        "solana_address::PDA_MARKER",
        "hopper::hopper_runtime::address::PDA_MARKER",
    ),
    (
        "solana_address::create_with_seed",
        "hopper::pda::create_with_seed",
    ),
    // 0.8 and 0.9 derived with free functions, which a program imports:
    // Hopper's of the same shape. A call is written in full instead.
    (
        "solana_address::Address::find_program_address",
        "hopper::pda::find_program_address",
    ),
    (
        "solana_address::Address::create_program_address",
        "hopper::pda::create_program_address",
    ),
    (
        "solana_address::Address::try_find_program_address",
        "hopper::hopper_runtime::pda::try_find_program_address",
    ),
    ("pinocchio::msg", "hopper::msg"),
    ("pinocchio::seeds", "hopper::seeds"),
    (
        "pinocchio::log::sol_log_64",
        "hopper::substrate::log::log_64",
    ),
    (
        "pinocchio::log::sol_log_data",
        "hopper::substrate::log::log_data",
    ),
    (
        "pinocchio::log::sol_log_compute_units",
        "hopper::substrate::log::log_compute_units",
    ),
    // The raw syscalls, which Hopper declares under the same names.
    ("pinocchio::syscalls", "hopper::substrate::syscalls"),
    (
        "pinocchio::entrypoint::HEAP_LENGTH",
        "hopper::heap::HEAP_LENGTH",
    ),
    ("pinocchio_pubkey::pubkey", "hopper::address"),
    ("pinocchio_pubkey::declare_id", "hopper::declare_id"),
    (
        "pinocchio_pubkey::decode_32_const",
        "hopper::substrate::address::decode_base58_32",
    ),
];

/// Items under a prefix [`NAMES`] maps that Hopper has no counterpart for.
const UNMAPPED: &[&str] = &[
    "pinocchio_token::instructions::Batch",
    "pinocchio_token::instructions::BatchState",
    "pinocchio_token::instructions::IntoBatch",
];

/// Pinocchio constants that Hopper does not name, or whose Hopper
/// namesake has another value, written as the original's number.
const NUMBERS: &[(&str, &str, &str)] = &[
    ("pinocchio::MAX_TX_ACCOUNTS", "255", "usize"),
    (
        "solana_instruction_view::cpi::MAX_CPI_ACCOUNTS",
        "128",
        "usize",
    ),
    (
        "solana_account_view::MAX_PERMITTED_DATA_INCREASE",
        "10240",
        "usize",
    ),
    ("pinocchio::sysvars::clock::Clock::LEN", "40", "usize"),
    ("pinocchio::sysvars::rent::Rent::LEN", "17", "usize"),
    (
        "pinocchio::sysvars::rent::DEFAULT_LAMPORTS_PER_BYTE_YEAR",
        "3480",
        "u64",
    ),
    (
        "pinocchio::sysvars::rent::DEFAULT_LAMPORTS_PER_BYTE",
        "6960",
        "u64",
    ),
    ("pinocchio::sysvars::rent::DEFAULT_BURN_PERCENT", "50", "u8"),
    (
        "pinocchio::sysvars::clock::DEFAULT_TICKS_PER_SLOT",
        "64",
        "u64",
    ),
    (
        "pinocchio::sysvars::clock::DEFAULT_TICKS_PER_SECOND",
        "160",
        "u64",
    ),
    (
        "pinocchio::sysvars::clock::DEFAULT_MS_PER_SLOT",
        "400",
        "u64",
    ),
    ("pinocchio::entrypoint::NON_DUP_MARKER", "255", "u8"),
    (
        "pinocchio::entrypoint::HEAP_START_ADDRESS",
        "0x300000000",
        "u64",
    ),
];

/// The constants whose value an older release had another of, with that
/// value, for the releases up to and including the one named.
const OLDER_NUMBERS: &[(&str, Version, &str)] = &[
    ("pinocchio::MAX_TX_ACCOUNTS", Version::Eight, "128"),
    (
        "solana_instruction_view::cpi::MAX_CPI_ACCOUNTS",
        Version::Nine,
        "64",
    ),
];

/// Pinocchio's sysvar addresses, written as Hopper addresses. Hopper's
/// `hopper::sysvar` constants of these names are the substrate's own
/// address type, not the one the program compares.
const ADDRESSES: &[(&str, &str)] = &[
    (
        "pinocchio::sysvars::clock::CLOCK_ID",
        "SysvarC1ock11111111111111111111111111111111",
    ),
    (
        "pinocchio::sysvars::rent::RENT_ID",
        "SysvarRent111111111111111111111111111111111",
    ),
    (
        "pinocchio::sysvars::instructions::INSTRUCTIONS_ID",
        "Sysvar1nstructions1111111111111111111111111",
    ),
    (
        "pinocchio::sysvars::slot_hashes::SLOTHASHES_ID",
        "SysvarS1otHashes111111111111111111111111111",
    ),
];

/// What to use in Hopper for a Pinocchio item the port leaves as written.
const HINTS: &[(&str, &str)] = &[
    (
        "pinocchio_token::state::TokenAccount",
        "Hopper reads a token account with `hopper::token::SplTokenAccount::load_view(&account)?` (trait `hopper::prelude::ExternalZeroCopy`), which checks the owner and the length. Its `mint()` and `authority()` return the addresses by value",
    ),
    (
        "pinocchio_token::state::Account",
        "Hopper reads a token account with `hopper::token::SplTokenAccount::load_view(&account)?` (trait `hopper::prelude::ExternalZeroCopy`), which checks the owner and the length. Its `mint()` and `authority()` return the addresses by value",
    ),
    (
        "pinocchio_token::state::Mint",
        "Hopper reads a mint with `hopper::token::SplMint::load_view(&account)?` (trait `hopper::prelude::ExternalZeroCopy`), which checks the owner and the length",
    ),
    (
        "solana_instruction_view::cpi::invoke_with_slice",
        "Hopper's `hopper::cpi::invoke_with_bounds::<N>` takes the views as references, `&[&AccountView]`, with `N` at least their number",
    ),
    (
        "solana_instruction_view::cpi::invoke_signed_with_slice",
        "Hopper's `hopper::cpi::invoke_signed_with_bounds::<N>` takes the views as references, `&[&AccountView]`, with `N` at least their number",
    ),
];

/// Functions of a Pinocchio type [`NAMES`] maps whose Hopper counterpart
/// does not have them, by the canonical path, with what to write instead.
/// The port rewrites the type's path, so the call would fail to build
/// with no word on why.
const MISSING: &[(&str, &str)] = &[
    ("solana_account_view::Ref::map", "Hopper's `Ref` has no `map`: borrow the data and read the part the program needs from it"),
    ("solana_account_view::Ref::try_map", "Hopper's `Ref` has no `try_map`: borrow the data and read the part the program needs from it"),
    ("solana_account_view::Ref::filter_map", "Hopper's `Ref` has no `filter_map`: borrow the data and read the part the program needs from it"),
    ("solana_account_view::RefMut::map", "Hopper's `RefMut` has no `map`: borrow the data mutably and write the part the program needs"),
    ("solana_account_view::RefMut::try_map", "Hopper's `RefMut` has no `try_map`: borrow the data mutably and write the part the program needs"),
    ("solana_account_view::RefMut::filter_map", "Hopper's `RefMut` has no `filter_map`: borrow the data mutably and write the part the program needs"),
    ("pinocchio::sysvars::rent::Rent::from_bytes", "Hopper's `Rent` is read with `hopper::sysvar::Rent::get()`, not from bytes"),
    ("pinocchio::sysvars::rent::Rent::from_bytes_unchecked", "Hopper's `Rent` is read with `hopper::sysvar::Rent::get()`, not from bytes"),
    ("pinocchio::sysvars::rent::Rent::from_account_view_unchecked", "Hopper's `Rent` is read with `hopper::sysvar::Rent::get()`, which needs no account"),
    ("pinocchio::sysvars::clock::Clock::from_bytes", "Hopper's `Clock` is read with `hopper::sysvar::Clock::get()`, not from bytes"),
    ("pinocchio::sysvars::clock::Clock::from_bytes_unchecked", "Hopper's `Clock` is read with `hopper::sysvar::Clock::get()`, not from bytes"),
    ("pinocchio::sysvars::clock::Clock::from_account_view_unchecked", "Hopper's `Clock` is read with `hopper::sysvar::Clock::get()`, which needs no account"),
    ("solana_address::Address::try_derive_address", "write `hopper::pda::const_program_address(program_id, seeds, bump)`, which panics on a seed over 32 bytes where this returned an error"),
    ("solana_address::Address::from_str_const", "write `hopper::address!(\"...\")` with the address as a string literal"),
    ("solana_instruction_view::cpi::CpiAccount::init_from_account_view", "Hopper builds its `CpiAccount`s inside `hopper::cpi::invoke_borrow_checked` and its siblings"),
];

/// Type aliases Pinocchio declares and Hopper does not.
const ALIASED: &[(&str, &str)] = &[
    ("pinocchio::sysvars::clock::Slot", "u64"),
    ("pinocchio::sysvars::clock::Epoch", "u64"),
    ("pinocchio::sysvars::clock::UnixTimestamp", "i64"),
];

/// Imports the port has no use for: a trait Hopper's methods do not need,
/// or a macro the port writes in full.
const DROPPED: &[&str] = &[
    "pinocchio::sysvars::Sysvar",
    "pinocchio::Resize",
    "pinocchio::UnsafeResize",
    "pinocchio::entrypoint",
    "pinocchio::program_entrypoint",
    "pinocchio::lazy_program_entrypoint",
    "pinocchio::entrypoint_with_r2",
    "pinocchio::program_entrypoint_with_r2",
    "pinocchio::no_allocator",
    "pinocchio::default_allocator",
    "pinocchio::nostd_panic_handler",
    "pinocchio::default_panic_handler",
    "pinocchio_system::instructions::Funding",
    "pinocchio::entrypoint::InstructionContext",
    "pinocchio::lazy_entrypoint",
    "pinocchio::signer",
    "solana_account_view::BorrowState",
];

/// What a name stands for, as far as the port needs to know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// One account view, or a reference to one.
    Account,
    /// A slice of account views.
    Accounts,
    Address,
    /// The lazy entrypoint's context.
    Lazy,
    /// A byte array or a slice of bytes. Pinocchio 0.8 and 0.9 wrote an
    /// address as a `[u8; 32]`, so a program of theirs passes one for the
    /// other; the port tells them apart where they meet.
    Bytes,
}

/// The values an expression yields, where they are accounts or addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    One(Kind),
    /// A tuple, element by element. Elements past the eighth are not
    /// tracked.
    Tuple(usize, [Option<Kind>; 8]),
}

impl Shape {
    fn pair(first: Option<Kind>, second: Option<Kind>) -> Self {
        Shape::tuple(&[first, second])
    }

    fn tuple(elements: &[Option<Kind>]) -> Self {
        let mut kinds = [None; 8];
        for (slot, kind) in kinds.iter_mut().zip(elements) {
            *slot = *kind;
        }
        Shape::Tuple(elements.len(), kinds)
    }
}

/// The runtime pieces a Pinocchio macro declares.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Runtime {
    Entry,
    Lazy,
    Fast,
    NoAllocator,
    Allocator,
    Panic,
    StdPanic,
}

/// What each Pinocchio runtime macro is made of.
fn runtime(name: &str) -> Option<&'static [Runtime]> {
    Some(match name {
        "program_entrypoint" => &[Runtime::Entry],
        "entrypoint" => &[Runtime::Entry, Runtime::Allocator, Runtime::StdPanic],
        // 0.8 and 0.9 kept `lazy_entrypoint!`, deprecated, as another name
        // for it.
        "lazy_program_entrypoint" | "lazy_entrypoint" => &[Runtime::Lazy],
        "program_entrypoint_with_r2" => &[Runtime::Fast],
        "entrypoint_with_r2" => &[Runtime::Fast, Runtime::Allocator, Runtime::StdPanic],
        "no_allocator" => &[Runtime::NoAllocator],
        "default_allocator" => &[Runtime::Allocator],
        "nostd_panic_handler" => &[Runtime::Panic],
        "default_panic_handler" => &[Runtime::StdPanic],
        _ => return None,
    })
}

fn segments(path: &syn::Path) -> Vec<String> {
    path.segments.iter().map(|s| s.ident.to_string()).collect()
}

/// Whether `path` starts with `prefix`, segment by segment.
fn under(path: &[String], prefix: &str) -> bool {
    let prefix: Vec<&str> = prefix.split("::").collect();
    path.len() >= prefix.len() && path.iter().zip(&prefix).all(|(a, b)| a == b)
}

fn replace_prefix(path: &[String], prefix: &str, with: &str) -> Vec<String> {
    let skip = prefix.split("::").count();
    with.split("::")
        .map(str::to_owned)
        .chain(path[skip..].iter().cloned())
        .collect()
}

/// The path with Pinocchio's re-exports spelled as the crates they name.
fn canonical(path: &[String]) -> Vec<String> {
    let mut best: Option<&(&str, &str)> = None;
    for alias in ALIASES {
        if under(path, alias.0) && best.is_none_or(|b| alias.0.len() > b.0.len()) {
            best = Some(alias);
        }
    }
    match best {
        Some((prefix, with)) => canonical(&replace_prefix(path, prefix, with)),
        None => path.to_vec(),
    }
}

/// The Hopper path for a canonical Pinocchio path, if it has one.
fn hopper_path(path: &[String]) -> Option<Vec<String>> {
    if UNMAPPED.iter().any(|u| under(path, u)) {
        return None;
    }
    // pinocchio-token 0.8's modules hold the generic builders its root
    // names; Hopper has the root's.
    if under(path, "pinocchio_token::instructions")
        && path
            .get(2)
            .is_some_and(|m| m.starts_with(|c: char| c.is_ascii_lowercase()))
    {
        return None;
    }
    NAMES
        .iter()
        .filter(|(from, _)| under(path, from))
        .max_by_key(|(from, _)| from.len())
        .map(|(from, to)| replace_prefix(path, from, to))
}

fn number(path: &[String], version: Version) -> Option<(&'static str, &'static str)> {
    let joined = path.join("::");
    let (value, ty) = NUMBERS
        .iter()
        .find(|(from, ..)| joined == *from)
        .map(|(_, value, ty)| (*value, *ty))?;
    let older = OLDER_NUMBERS
        .iter()
        .find(|(from, upto, _)| joined == *from && version <= *upto)
        .map(|(.., value)| *value);
    Some((older.unwrap_or(value), ty))
}

fn aliased(path: &[String]) -> Option<&'static str> {
    ALIASED
        .iter()
        .find(|(from, _)| path.join("::") == *from)
        .map(|(_, ty)| *ty)
}

fn dropped(path: &[String]) -> bool {
    DROPPED.iter().any(|d| path.join("::") == *d)
}

fn to_path(parts: &[String]) -> syn::Path {
    syn::parse_str(&parts.join("::")).expect("a path the table holds")
}

fn is_root(name: &str) -> bool {
    ROOTS.contains(&name)
}

/// The first segment of an import that takes a name from another module of
/// the crate: `use super::AccountInfo;`.
fn relay(name: &str) -> bool {
    matches!(name, "super" | "crate" | "self")
}

/// Whether the crate is a Pinocchio program: one of its paths starts at a
/// Pinocchio crate.
pub fn is_pinocchio(files: &[&syn::File]) -> bool {
    struct Find(bool);
    impl<'ast> Visit<'ast> for Find {
        fn visit_path(&mut self, path: &'ast syn::Path) {
            if path
                .segments
                .first()
                .is_some_and(|s| s.ident.to_string().starts_with("pinocchio"))
            {
                self.0 = true;
            }
            visit::visit_path(self, path);
        }
        fn visit_use_tree(&mut self, tree: &'ast UseTree) {
            if let UseTree::Path(p) = tree {
                if p.ident.to_string().starts_with("pinocchio") {
                    self.0 = true;
                }
            }
            visit::visit_use_tree(self, tree);
        }
    }
    let mut find = Find(false);
    for file in files {
        find.visit_file(file);
    }
    find.0
}

// ---------------------------------------------------------------------
// The Pinocchio release

/// The minor version in a version or a requirement: `0.12` from
/// `=0.12.0`, `^0.11` or `0.10.2`.
fn minor(text: &str) -> Option<u64> {
    let text = text.trim_start_matches(|c: char| !c.is_ascii_digit());
    let mut parts = text.split('.');
    (parts.next()? == "0").then_some(())?;
    parts
        .next()?
        .trim_end_matches(|c: char| !c.is_ascii_digit())
        .parse()
        .ok()
}

fn read_toml(path: &Path) -> Option<toml::Table> {
    fs::read_to_string(path).ok()?.parse().ok()
}

/// The Pinocchio release the crate at `root` builds with: the version its
/// lock file holds, or else the one its manifest asks for.
pub fn release(root: &Path) -> Result<Option<Version>, String> {
    let root = std::path::absolute(root).map_err(|e| e.to_string())?;
    let own = read_toml(&root.join("Cargo.toml"));
    let package = own
        .as_ref()
        .and_then(|t| t.get("package")?.get("name")?.as_str().map(str::to_owned));
    let mut found = None;
    let mut dir = Some(root.as_path());
    while let Some(here) = dir {
        if let Some(lock) = read_toml(&here.join("Cargo.lock")) {
            let packages = lock.get("package").and_then(toml::Value::as_array);
            // A lock file above the crate that does not list it belongs to
            // another workspace, and says nothing of this crate.
            let ours = package.as_deref().is_none_or(|name| {
                packages
                    .into_iter()
                    .flatten()
                    .any(|p| p.get("name").and_then(toml::Value::as_str) == Some(name))
            });
            if ours {
                let versions: BTreeSet<u64> = packages
                    .into_iter()
                    .flatten()
                    .filter(|p| p.get("name").and_then(toml::Value::as_str) == Some("pinocchio"))
                    .filter_map(|p| p.get("version").and_then(toml::Value::as_str))
                    .filter_map(minor)
                    .collect();
                if versions.len() == 1 {
                    found = versions.first().copied();
                }
                break;
            }
        }
        dir = here.parent();
    }
    if found.is_none() {
        let requirement = |table: &toml::Table| -> Option<String> {
            match table.get("dependencies")?.get("pinocchio")? {
                toml::Value::String(v) => Some(v.clone()),
                toml::Value::Table(t) => {
                    if t.get("workspace").and_then(toml::Value::as_bool) == Some(true) {
                        Some("workspace".into())
                    } else {
                        t.get("version")
                            .and_then(toml::Value::as_str)
                            .map(str::to_owned)
                    }
                }
                _ => None,
            }
        };
        if let Some(own) = &own {
            match requirement(own).as_deref() {
                Some("workspace") => {
                    let mut dir = root.parent();
                    while let Some(here) = dir {
                        if let Some(workspace) = read_toml(&here.join("Cargo.toml")).and_then(|t| {
                            t.get("workspace").and_then(toml::Value::as_table).cloned()
                        }) {
                            found = requirement(&workspace).as_deref().and_then(minor);
                            break;
                        }
                        dir = here.parent();
                    }
                }
                Some(other) => found = minor(other),
                None => {}
            }
        }
    }
    match found {
        None => Ok(None),
        Some(8) => Ok(Some(Version::Eight)),
        Some(9) => Ok(Some(Version::Nine)),
        Some(10) => Ok(Some(Version::Ten)),
        Some(11) => Ok(Some(Version::Eleven)),
        Some(12) => Ok(Some(Version::Twelve)),
        Some(older) if older < 8 => Err(format!(
            "{} builds with Pinocchio 0.{older}, which this command does not read. It reads Pinocchio 0.8 to 0.12: move the program to 0.8 or later first, or port it by hand with docs/FROM_PINOCCHIO.md",
            root.display()
        )),
        Some(newer) => Err(format!(
            "{} builds with Pinocchio 0.{newer}, which this command does not know yet. It reads Pinocchio 0.8 to 0.12",
            root.display()
        )),
    }
}

// ---------------------------------------------------------------------
// What the crate declares

/// What the port learns from the whole crate before it rewrites a file.
#[derive(Default)]
struct Crate {
    /// Each name a `use` binds to a Pinocchio item or module, with the
    /// canonical path it names.
    imports: BTreeMap<String, Vec<String>>,
    /// The canonical paths of the modules a `use pinocchio..::*` brings
    /// every name of. [`GLOB_ITEMS`] lists the names the port knows.
    globs: BTreeSet<Vec<String>>,
    /// Fields of the crate's structs that hold an account view or a
    /// slice of them, in every struct with a field of that name.
    account_fields: BTreeMap<String, Kind>,
    /// Fields of the crate's structs that hold an `Address`, in every
    /// struct with a field of that name.
    address_fields: BTreeSet<String>,
    /// Fields of the crate's structs that hold bytes, in every struct with
    /// a field of that name.
    bytes_fields: BTreeSet<String>,
    /// What each function of the crate takes and gives, by name. `None`
    /// where two functions share the name and differ.
    functions: BTreeMap<String, Option<Signature>>,
    /// The same for the methods the crate defines, without the receiver.
    method_signatures: BTreeMap<String, Option<Signature>>,
    /// What each field name holds, struct by struct, until
    /// [`Crate::finish`] reads the names all structs agree on.
    field_kinds: BTreeMap<String, Vec<Option<Kind>>>,
    /// Structs and enums with a lifetime parameter, or that get one: those
    /// in [`Crate::owning`].
    lifetimes: BTreeSet<String>,
    /// Structs and enums with an account view of their own, not behind a
    /// reference. Hopper's view names the lifetime of the input it reads,
    /// so each of them takes a lifetime parameter.
    owning: BTreeSet<String>,
    /// Constants of type `Address`, and the `ID` that `declare_id!`
    /// writes.
    addresses: BTreeSet<String>,
    /// Constants and statics of bytes, `[u8; N]` or a reference to bytes,
    /// with whether each is a reference: seeds, and keys 0.8 and 0.9 wrote
    /// as arrays.
    byte_consts: BTreeMap<String, bool>,
    /// The functions a lazy entrypoint calls.
    lazy: BTreeSet<String>,
    /// The names of the methods the crate defines itself.
    methods: BTreeSet<String>,
    /// The program names `pinocchio::hint`, which the port writes as a
    /// module of its own.
    hint: bool,
}

/// Where a function takes or gives an address or bytes: each parameter's
/// kind, with whether it is a reference, and the same for what it returns
/// through a `Result` or an `Option`.
#[derive(Clone, PartialEq)]
struct Signature {
    params: Vec<Option<(Kind, bool)>>,
    output: Option<(Kind, bool)>,
    /// What a tuple it returns holds, element by element.
    tuple: Option<Shape>,
}

impl Signature {
    fn of(sig: &syn::Signature, krate: &Crate) -> Self {
        let slot = |ty: &Type| {
            view_kind(ty, krate)
                .filter(|k| matches!(k, Kind::Address | Kind::Bytes))
                .map(|k| (k, matches!(ty, Type::Reference(_))))
        };
        let params = sig
            .inputs
            .iter()
            .filter_map(|input| match input {
                FnArg::Typed(t) => Some(slot(&t.ty)),
                FnArg::Receiver(_) => None,
            })
            .collect();
        let (output, tuple) = match &sig.output {
            ReturnType::Type(_, ty) => (slot(carried(ty)), tuple_kinds(carried(ty), krate)),
            ReturnType::Default => (None, None),
        };
        Signature {
            params,
            output,
            tuple,
        }
    }
}

/// The type a `Result` or an `Option` carries, or the type itself.
fn carried(ty: &Type) -> &Type {
    if let Type::Path(p) = ty {
        if let Some(last) = p.path.segments.last() {
            if last.ident == "Result" || last.ident == "Option" {
                if let PathArguments::AngleBracketed(a) = &last.arguments {
                    if let Some(GenericArgument::Type(inner)) = a.args.first() {
                        return inner;
                    }
                }
            }
        }
    }
    ty
}

/// One name a `use` tree binds, with the full path it imports.
struct Leaf {
    path: Vec<String>,
    /// `None` for a glob.
    name: Option<syn::Ident>,
    rename: Option<syn::Ident>,
}

fn leaves(tree: &UseTree, prefix: &mut Vec<String>, out: &mut Vec<Leaf>) {
    match tree {
        UseTree::Path(p) => {
            prefix.push(p.ident.to_string());
            leaves(&p.tree, prefix, out);
            prefix.pop();
        }
        UseTree::Name(n) => {
            let mut path = prefix.clone();
            if n.ident != "self" {
                path.push(n.ident.to_string());
            }
            let name = if n.ident == "self" {
                prefix
                    .last()
                    .map(|last| syn::Ident::new(last, n.ident.span()))
            } else {
                Some(n.ident.clone())
            };
            out.push(Leaf {
                path,
                name,
                rename: None,
            });
        }
        UseTree::Rename(r) => {
            let mut path = prefix.clone();
            if r.ident != "self" {
                path.push(r.ident.to_string());
            }
            out.push(Leaf {
                path,
                name: Some(r.ident.clone()),
                rename: Some(r.rename.clone()),
            });
        }
        UseTree::Glob(_) => out.push(Leaf {
            path: prefix.clone(),
            name: None,
            rename: None,
        }),
        UseTree::Group(g) => {
            for item in &g.items {
                leaves(item, prefix, out);
            }
        }
    }
}

/// The name a leaf binds in its module.
fn bound(leaf: &Leaf) -> Option<String> {
    leaf.rename
        .as_ref()
        .or(leaf.name.as_ref())
        .map(|i| i.to_string())
        .filter(|n| n != "_")
}

/// Whether the type is Pinocchio's account view, written bare.
fn bare_view(ty: &Type, krate: &Crate) -> bool {
    let Type::Path(p) = ty else { return false };
    if p.qself.is_some() {
        return false;
    }
    let names = segments(&p.path);
    let last = p.path.segments.last().expect("a path has a segment");
    last.ident == "AccountView"
        && matches!(last.arguments, PathArguments::None)
        && krate
            .pinocchio_path(&names)
            .is_some_and(|c| c.last().is_some_and(|l| l == "AccountView"))
}

/// Whether the type is `u8`.
fn is_u8(ty: &Type) -> bool {
    matches!(ty, Type::Path(p) if p.qself.is_none() && p.path.is_ident("u8"))
}

fn view_kind(ty: &Type, krate: &Crate) -> Option<Kind> {
    match ty {
        Type::Reference(r) => view_kind(&r.elem, krate),
        Type::Slice(s) if view_kind(&s.elem, krate) == Some(Kind::Account) => Some(Kind::Accounts),
        Type::Array(a) if view_kind(&a.elem, krate) == Some(Kind::Account) => Some(Kind::Accounts),
        Type::Slice(s) if is_u8(&s.elem) => Some(Kind::Bytes),
        Type::Array(a) if is_u8(&a.elem) => Some(Kind::Bytes),
        Type::Path(p) => {
            let last = p.path.segments.last()?;
            let names = segments(&p.path);
            if last.ident == "AccountView" {
                krate.pinocchio_path(&names).map(|_| Kind::Account)
            } else if krate
                .pinocchio_path(&names)
                .is_some_and(|c| c.len() == 2 && c[0] == "solana_address" && c[1] == "Address")
            {
                // Pinocchio's address, by whatever name the program gave it.
                Some(Kind::Address)
            } else if last.ident == "InstructionContext" || last.ident == "LazyContext" {
                Some(Kind::Lazy)
            } else {
                None
            }
        }
        Type::Paren(p) => view_kind(&p.elem, krate),
        _ => None,
    }
}

/// Whether the type holds an account view of its own, not behind a
/// reference: a field of this type needs a lifetime in Hopper.
fn owned_view(ty: &Type, krate: &Crate) -> bool {
    match ty {
        Type::Path(p) => {
            bare_view(ty, krate)
                || p.path.segments.iter().any(|s| match &s.arguments {
                    PathArguments::AngleBracketed(a) => a.args.iter().any(|g| match g {
                        GenericArgument::Type(t) => owned_view(t, krate),
                        _ => false,
                    }),
                    _ => false,
                })
        }
        Type::Slice(s) => owned_view(&s.elem, krate),
        Type::Array(a) => owned_view(&a.elem, krate),
        Type::Tuple(t) => t.elems.iter().any(|e| owned_view(e, krate)),
        Type::Paren(p) => owned_view(&p.elem, krate),
        Type::Group(g) => owned_view(&g.elem, krate),
        _ => false,
    }
}

impl Crate {
    /// The canonical Pinocchio path a path in the program names, through
    /// the crate's imports.
    fn pinocchio_path(&self, names: &[String]) -> Option<Vec<String>> {
        let first = names.first()?;
        if is_root(first) {
            return Some(canonical(names));
        }
        if let Some(target) = self.imports.get(first) {
            let mut full = target.clone();
            full.extend(names[1..].iter().cloned());
            return Some(canonical(&full));
        }
        for glob in &self.globs {
            let joined = glob.join("::");
            let listed = |table: &[(&str, &[&str])]| {
                table
                    .iter()
                    .find(|(module, _)| joined == *module)
                    .is_some_and(|(_, names)| names.contains(&first.as_str()))
            };
            // A module a glob brings in is read only where a path goes on
            // through it: a bare name is a local's as often as not.
            if listed(GLOB_ITEMS) || (names.len() > 1 && listed(GLOB_MODULES)) {
                let mut full = glob.clone();
                full.extend(names.iter().cloned());
                return Some(canonical(&full));
            }
        }
        None
    }

    /// The imports, wherever a `use` stands, even in a function's body,
    /// and the names of the types and methods the crate defines.
    fn learn(&mut self, items: &[Item]) {
        struct Learn<'a>(&'a mut Crate);
        impl<'ast> Visit<'ast> for Learn<'_> {
            fn visit_item_use(&mut self, u: &'ast syn::ItemUse) {
                let mut found = Vec::new();
                leaves(&u.tree, &mut Vec::new(), &mut found);
                for leaf in found {
                    if !leaf.path.first().is_some_and(|f| is_root(f)) {
                        continue;
                    }
                    if under(&canonical(&leaf.path), "pinocchio::hint") {
                        self.0.hint = true;
                    }
                    match bound(&leaf) {
                        Some(name) if leaf.name.is_some() => {
                            let full = canonical(&leaf.path);
                            // An imported sysvar id becomes an address
                            // constant of the same name.
                            if address(&full).is_some() {
                                self.0.addresses.insert(name.clone());
                            }
                            self.0.imports.insert(name, full);
                        }
                        _ if leaf.name.is_none() => {
                            self.0.globs.insert(canonical(&leaf.path));
                        }
                        _ => {}
                    }
                }
            }
            fn visit_item_struct(&mut self, s: &'ast syn::ItemStruct) {
                if s.generics.lifetimes().next().is_some() {
                    self.0.lifetimes.insert(s.ident.to_string());
                }
                visit::visit_item_struct(self, s);
            }
            fn visit_item_enum(&mut self, e: &'ast syn::ItemEnum) {
                if e.generics.lifetimes().next().is_some() {
                    self.0.lifetimes.insert(e.ident.to_string());
                }
                visit::visit_item_enum(self, e);
            }
            fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
                self.0.methods.insert(f.sig.ident.to_string());
                visit::visit_impl_item_fn(self, f);
            }
            fn visit_trait_item_fn(&mut self, f: &'ast syn::TraitItemFn) {
                self.0.methods.insert(f.sig.ident.to_string());
                visit::visit_trait_item_fn(self, f);
            }
        }
        let mut learn = Learn(self);
        for item in items {
            learn.visit_item(item);
        }
    }

    /// Reads the field names every struct agrees on, once every file has
    /// been learned.
    fn finish(&mut self) {
        for (name, kinds) in std::mem::take(&mut self.field_kinds) {
            let first = kinds[0];
            if kinds.iter().any(|k| *k != first) {
                continue;
            }
            match first {
                Some(kind @ (Kind::Account | Kind::Accounts)) => {
                    self.account_fields.insert(name, kind);
                }
                Some(Kind::Address) => {
                    self.address_fields.insert(name);
                }
                Some(Kind::Bytes) => {
                    self.bytes_fields.insert(name);
                }
                _ => {}
            }
        }
    }

    /// Records what a function takes and gives under its name. Two that
    /// share a name and differ leave the port nothing to go on.
    fn sign(table: &mut BTreeMap<String, Option<Signature>>, name: String, signature: Signature) {
        match table.get_mut(&name) {
            Some(known) => {
                if known.as_ref() != Some(&signature) {
                    *known = None;
                }
            }
            None => {
                table.insert(name, Some(signature));
            }
        }
    }

    /// What the field holds, by its name, where all structs agree.
    fn field_kind(&self, name: &str) -> Option<Kind> {
        if let Some(kind) = self.account_fields.get(name) {
            return Some(*kind);
        }
        if self.address_fields.contains(name) {
            return Some(Kind::Address);
        }
        self.bytes_fields.contains(name).then_some(Kind::Bytes)
    }

    /// What needs the imports: the fields, constants and lazy handlers.
    fn learn_types(&mut self, items: &[Item]) {
        struct Hints<'a>(&'a Crate, bool);
        impl<'ast> Visit<'ast> for Hints<'_> {
            fn visit_path(&mut self, path: &'ast syn::Path) {
                if self
                    .0
                    .pinocchio_path(&segments(path))
                    .is_some_and(|c| under(&c, "pinocchio::hint"))
                {
                    self.1 = true;
                }
                visit::visit_path(self, path);
            }
        }
        let mut hints = Hints(self, false);
        for item in items {
            hints.visit_item(item);
        }
        if hints.1 {
            self.hint = true;
        }
        for item in items {
            match item {
                Item::Struct(s) => {
                    for field in &s.fields {
                        if let Some(name) = &field.ident {
                            let kind = view_kind(&field.ty, self).filter(|k| *k != Kind::Lazy);
                            self.field_kinds
                                .entry(name.to_string())
                                .or_default()
                                .push(kind);
                        }
                    }
                    if s.fields.iter().any(|f| owned_view(&f.ty, self)) {
                        self.owning.insert(s.ident.to_string());
                        self.lifetimes.insert(s.ident.to_string());
                    }
                }
                Item::Enum(e) => {
                    let fields = e.variants.iter().flat_map(|v| v.fields.iter());
                    if fields.into_iter().any(|f| owned_view(&f.ty, self)) {
                        self.owning.insert(e.ident.to_string());
                        self.lifetimes.insert(e.ident.to_string());
                    }
                }
                Item::Const(c) => match view_kind(&c.ty, self) {
                    Some(Kind::Address) => {
                        self.addresses.insert(c.ident.to_string());
                    }
                    Some(Kind::Bytes) => {
                        self.byte_consts
                            .insert(c.ident.to_string(), matches!(*c.ty, Type::Reference(_)));
                    }
                    _ => {}
                },
                Item::Macro(m) => {
                    let names = segments(&m.mac.path);
                    let last = self.pinocchio_path(&names).and_then(|p| p.last().cloned());
                    if last.as_deref() == Some("declare_id") {
                        self.addresses.insert("ID".to_owned());
                    }
                    if matches!(
                        last.as_deref(),
                        Some("lazy_program_entrypoint" | "lazy_entrypoint")
                    ) {
                        if let Ok(Expr::Path(handler)) = m.mac.parse_body::<Expr>() {
                            if let Some(last) = handler.path.segments.last() {
                                self.lazy.insert(last.ident.to_string());
                            }
                        }
                    }
                }
                Item::Mod(m) => {
                    if let Some((_, inner)) = &m.content {
                        self.learn_types(inner);
                    }
                }
                Item::Fn(f) => {
                    let signature = Signature::of(&f.sig, self);
                    Crate::sign(&mut self.functions, f.sig.ident.to_string(), signature);
                }
                Item::Impl(i) => {
                    for item in &i.items {
                        if let syn::ImplItem::Fn(f) = item {
                            let signature = Signature::of(&f.sig, self);
                            Crate::sign(
                                &mut self.method_signatures,
                                f.sig.ident.to_string(),
                                signature,
                            );
                        }
                    }
                }
                Item::Static(s) => match view_kind(&s.ty, self) {
                    Some(Kind::Address) => {
                        self.addresses.insert(s.ident.to_string());
                    }
                    Some(Kind::Bytes) => {
                        self.byte_consts
                            .insert(s.ident.to_string(), matches!(*s.ty, Type::Reference(_)));
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }
}

/// The modules a glob import of each Pinocchio module brings in, by the
/// module's canonical path.
const GLOB_MODULES: &[(&str, &[&str])] = &[
    (
        "pinocchio",
        &[
            "account",
            "address",
            "error",
            "account_info",
            "pubkey",
            "program_error",
            "instruction",
            "cpi",
            "program",
            "sysvars",
            "entrypoint",
            "log",
            "memory",
            "syscalls",
            "hint",
            "lazy_entrypoint",
        ],
    ),
    ("solana_instruction_view", &["cpi"]),
    (
        "pinocchio::sysvars",
        &["rent", "clock", "instructions", "slot_hashes", "fees"],
    ),
];

/// The items a glob import of each Pinocchio module brings in, by the
/// module's canonical path, in every release the port reads.
const GLOB_ITEMS: &[(&str, &[&str])] = &[
    (
        "pinocchio",
        &[
            "AccountView",
            "Address",
            "ProgramResult",
            "SUCCESS",
            "MAX_TX_ACCOUNTS",
            "msg",
            "seeds",
            "signer",
            "entrypoint",
            "program_entrypoint",
            "lazy_program_entrypoint",
            "lazy_entrypoint",
            "program_entrypoint_with_r2",
            "entrypoint_with_r2",
            "default_allocator",
            "no_allocator",
            "default_panic_handler",
            "nostd_panic_handler",
        ],
    ),
    (
        "solana_account_view",
        &[
            "AccountView",
            "AccountInfo",
            "Ref",
            "RefMut",
            "BorrowState",
            "MAX_PERMITTED_DATA_INCREASE",
        ],
    ),
    (
        "solana_address",
        &[
            "Address",
            "Pubkey",
            "find_program_address",
            "try_find_program_address",
            "create_program_address",
            "checked_create_program_address",
            "create_with_seed",
            "pubkey_eq",
            "log",
            "PUBKEY_BYTES",
            "ADDRESS_BYTES",
            "MAX_SEED_LEN",
            "MAX_SEEDS",
            "PDA_MARKER",
            "address",
            "declare_id",
        ],
    ),
    (
        "solana_program_error",
        &["ProgramError", "ProgramResult", "ToStr"],
    ),
    (
        "solana_instruction_view",
        &[
            "Instruction",
            "AccountMeta",
            "Account",
            "Seed",
            "Signer",
            "InstructionView",
            "InstructionAccount",
            "ProcessedSiblingInstruction",
            "seeds",
        ],
    ),
    (
        "solana_instruction_view::cpi",
        &[
            "invoke",
            "invoke_signed",
            "invoke_unchecked",
            "invoke_signed_unchecked",
            "invoke_with_bounds",
            "invoke_signed_with_bounds",
            "invoke_with_slice",
            "invoke_signed_with_slice",
            "slice_invoke",
            "slice_invoke_signed",
            "set_return_data",
            "get_return_data",
            "ReturnData",
            "MAX_RETURN_DATA",
            "MAX_CPI_ACCOUNTS",
            "MAX_STATIC_CPI_ACCOUNTS",
            "Seed",
            "Signer",
            "CpiAccount",
            "seeds",
        ],
    ),
    ("pinocchio::sysvars", &["Sysvar"]),
    (
        "pinocchio::sysvars::rent",
        &[
            "Rent",
            "RENT_ID",
            "ACCOUNT_STORAGE_OVERHEAD",
            "DEFAULT_LAMPORTS_PER_BYTE_YEAR",
            "DEFAULT_LAMPORTS_PER_BYTE",
            "DEFAULT_EXEMPTION_THRESHOLD",
            "DEFAULT_BURN_PERCENT",
        ],
    ),
    (
        "pinocchio::sysvars::clock",
        &[
            "Clock",
            "CLOCK_ID",
            "Slot",
            "Epoch",
            "UnixTimestamp",
            "DEFAULT_TICKS_PER_SLOT",
            "DEFAULT_TICKS_PER_SECOND",
            "DEFAULT_MS_PER_SLOT",
        ],
    ),
    (
        "pinocchio_system::instructions",
        &[
            "CreateAccount",
            "CreateAccountWithSeed",
            "CreateAccountAllowPrefund",
            "Funding",
            "Transfer",
            "TransferWithSeed",
            "Allocate",
            "AllocateWithSeed",
            "Assign",
            "AssignWithSeed",
            "AdvanceNonceAccount",
            "AuthorizeNonceAccount",
            "InitializeNonceAccount",
            "UpdateNonceAccount",
            "UpgradeNonceAccount",
            "WithdrawNonceAccount",
        ],
    ),
];

// ---------------------------------------------------------------------
// Rewriting

/// What a name in scope holds, as far as the port needs to know.
#[derive(Clone, Default)]
struct Binding {
    kind: Option<Kind>,
    /// The name holds a view itself, not a reference to one: a copy out
    /// of the slice, or a view the lazy context read.
    owned: bool,
    /// The pinocchio-token instruction the name holds.
    builder: Option<Held>,
    /// Whether the name holds a reference, where the port can tell.
    reference: Option<bool>,
}

/// A pinocchio-token instruction a name holds.
#[derive(Clone)]
struct Held {
    name: &'static str,
    /// The signers `with_multisig_signers` was given.
    multisig: Option<Expr>,
    /// Whether a call sends it, which takes the signers.
    sent: bool,
}

/// Rewrites one file's code. Items are rewritten in [`Items`].
struct Port<'a> {
    krate: &'a Crate,
    version: Version,
    place: String,
    notes: &'a mut Notes,
    /// What the port used, for the notes on behavior that differs.
    used: &'a mut BTreeSet<&'static str>,
    /// Names in scope, innermost last. A name bound with no kind shadows
    /// an outer one.
    scopes: Vec<BTreeMap<String, Binding>>,
    /// Whether each enclosing function returns a `Result`.
    results: Vec<bool>,
    /// How many `unsafe` blocks enclose the code being rewritten.
    unsafe_depth: usize,
    /// How many `if`, `while` and `match` heads enclose the code, where a
    /// struct literal needs parentheses.
    in_condition: usize,
    /// What the parameters of the closure about to be visited hold: the
    /// items of the iterator a method like `any` or `map` hands it.
    closure_items: Option<Shape>,
    /// How many unsafe calls the port has replaced with safe ones. An
    /// `unsafe` block that held only those loses its `unsafe`.
    made_safe: usize,
    /// The lifetime of the views a type in [`Crate::owning`] holds, in an
    /// `impl` of it. A constructor's views take it.
    impl_lifetime: Option<syn::Lifetime>,
    /// The names the function being rewritten may change: see [`changed`].
    changed: BTreeSet<String>,
    /// What each enclosing function returns, where it is an address or
    /// bytes, innermost last: the kind, whether it is lent, and whether a
    /// `Result` or an `Option` carries it. A closure's is unknown.
    outputs: Vec<Option<(Kind, bool, bool)>>,
    /// The block about to be visited is a function's body, whose last
    /// expression is what the function returns.
    tail: bool,
}

impl Port<'_> {
    fn note(&mut self, what: impl AsRef<str>) {
        self.notes.add(&self.place, what);
    }

    fn bind(&mut self, name: String, kind: Option<Kind>) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(
                name,
                Binding {
                    kind,
                    ..Binding::default()
                },
            );
        }
    }

    /// Records that the name `local`, just bound, holds a view itself.
    fn own(&mut self, local: &str) {
        if let Some(binding) = self.scopes.last_mut().and_then(|s| s.get_mut(local)) {
            binding.owned = true;
        }
    }

    /// Whether a name in scope holds a view itself.
    fn owned(&self, name: &str) -> bool {
        for scope in self.scopes.iter().rev() {
            if let Some(binding) = scope.get(name) {
                return binding.owned;
            }
        }
        false
    }

    /// Whether an expression yields a view itself, not a reference: a copy
    /// out of a slice, a dereference, a clone, a view the lazy context
    /// read, or a name that holds one.
    fn yields_view(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Paren(p) => self.yields_view(&p.expr),
            Expr::Group(g) => self.yields_view(&g.expr),
            Expr::Unsafe(u) => match u.block.stmts.as_slice() {
                [Stmt::Expr(inner, None)] => self.yields_view(inner),
                _ => false,
            },
            Expr::Path(p) if p.qself.is_none() => p
                .path
                .get_ident()
                .is_some_and(|name| self.owned(&name.to_string())),
            Expr::Index(_) => self.kind_of(expr) == Some(Kind::Account),
            Expr::Unary(u) if matches!(u.op, UnOp::Deref(_)) => {
                self.kind_of(&u.expr) == Some(Kind::Account)
            }
            Expr::Try(t) => match &*t.expr {
                Expr::MethodCall(m) => {
                    matches!(
                        m.method.to_string().as_str(),
                        "next_account" | "next_account_unchecked"
                    ) && self.kind_of(&m.receiver) == Some(Kind::Lazy)
                }
                _ => false,
            },
            Expr::MethodCall(m) => match m.method.to_string().as_str() {
                "clone" if m.args.is_empty() => self.kind_of(&m.receiver) == Some(Kind::Account),
                "assume_account" if m.args.is_empty() => {
                    self.kind_of(&m.receiver) == Some(Kind::Account)
                }
                _ => false,
            },
            _ => false,
        }
    }

    fn push_scope(&mut self, scope: BTreeMap<String, Binding>) {
        self.scopes.push(scope);
    }

    /// Leaves a scope. A name that held an instruction built with multisig
    /// signers and was never sent loses them, so the program is told.
    fn pop_scope(&mut self) {
        let Some(scope) = self.scopes.pop() else {
            return;
        };
        for (local, binding) in scope {
            if let Some(held) = binding.builder.filter(|h| h.multisig.is_some() && !h.sent) {
                self.note(format!(
                    "`{local}` holds a `{}` built with multisig signers, and no call here sends it. Hopper takes the signers where the instruction is sent: `{local}.invoke_on(hopper::token::TokenProgram::Legacy, signers, &[])`. Pass them there by hand",
                    held.name
                ));
            }
        }
    }

    fn lookup(&self, name: &str) -> Option<Kind> {
        for scope in self.scopes.iter().rev() {
            if let Some(binding) = scope.get(name) {
                return binding.kind;
            }
        }
        if self.krate.addresses.contains(name) {
            return Some(Kind::Address);
        }
        self.krate
            .byte_consts
            .contains_key(name)
            .then_some(Kind::Bytes)
    }

    /// Records that the name `local`, just bound, holds an instruction.
    fn hold(&mut self, local: &str, name: &'static str, multisig: Option<Expr>) {
        if let Some(binding) = self.scopes.last_mut().and_then(|s| s.get_mut(local)) {
            binding.builder = Some(Held {
                name,
                multisig,
                sent: false,
            });
        }
    }

    /// The instruction a name in scope holds, with its multisig signers.
    /// The call that asks sends it.
    fn held(&mut self, local: &str) -> Option<(&'static str, Option<Expr>)> {
        for scope in self.scopes.iter_mut().rev() {
            if let Some(binding) = scope.get_mut(local) {
                let held = binding.builder.as_mut()?;
                held.sent = true;
                return Some((held.name, held.multisig.clone()));
            }
        }
        None
    }

    /// What an expression is, where the port can tell.
    fn kind_of(&self, expr: &Expr) -> Option<Kind> {
        match self.shape_of(expr)? {
            Shape::One(kind) => Some(kind),
            Shape::Tuple(..) => None,
        }
    }

    /// What a block ends in. A name its own `let` bound is read through
    /// that `let`, which the scope does not hold yet.
    fn block_shape(&self, block: &syn::Block) -> Option<Shape> {
        let Some(Stmt::Expr(tail, None)) = block.stmts.last() else {
            return None;
        };
        let named = match tail {
            Expr::Call(c) if some_call(c) => &c.args[0],
            other => other,
        };
        if let Some(shape) = self.block_local(block, named) {
            return shape;
        }
        // `(cfg[0], a, d)`, each name read through its own `let`.
        if let Expr::Tuple(t) = named {
            if (2..=8).contains(&t.elems.len()) {
                let kinds: Vec<Option<Kind>> = t
                    .elems
                    .iter()
                    .map(|elem| match self.block_local(block, elem) {
                        Some(Some(Shape::One(kind))) => Some(kind),
                        Some(_) => None,
                        None => self.kind_of(elem),
                    })
                    .collect();
                return kinds
                    .iter()
                    .any(Option::is_some)
                    .then(|| Shape::tuple(&kinds));
            }
        }
        self.shape_of(tail)
    }

    /// What a name the block's own `let` bound holds, from its type or its
    /// value: `Some(None)` where the block binds it to something the port
    /// cannot tell, and `None` where the block does not bind it.
    fn block_local(&self, block: &syn::Block, expr: &Expr) -> Option<Option<Shape>> {
        let Expr::Path(p) = expr else { return None };
        let name = p
            .path
            .get_ident()
            .filter(|_| p.qself.is_none())?
            .to_string();
        let local = block.stmts.iter().rev().find_map(|stmt| match stmt {
            Stmt::Local(local) if pattern_name(&local.pat).as_ref() == Some(&name) => Some(local),
            _ => None,
        })?;
        let declared = match &local.pat {
            Pat::Type(t) => view_kind(&t.ty, self.krate).map(Shape::One),
            _ => None,
        };
        let value = local
            .init
            .as_ref()
            .filter(|init| init.diverge.is_none())
            .and_then(|init| self.shape_of(&init.expr));
        Some(merge(declared, value))
    }

    fn shape_of(&self, expr: &Expr) -> Option<Shape> {
        match expr {
            // An `Option` reads as what it holds.
            Expr::Call(c) if some_call(c) => self.shape_of(&c.args[0]),
            // A block, an `if` and a `match` yield what their branches end
            // in: `if a { ..; Some(view) } else { None }`.
            Expr::Block(b) => self.block_shape(&b.block),
            Expr::If(i) => merge(
                self.block_shape(&i.then_branch),
                i.else_branch
                    .as_ref()
                    .and_then(|(_, other)| self.shape_of(other)),
            ),
            Expr::Match(m) => {
                let scrutinee = self.shape_of(&m.expr);
                m.arms.iter().fold(None, |known, arm| {
                    // `Some(v) => v` hands on what the scrutinee holds.
                    let held = match (&arm.pat, &*arm.body) {
                        (Pat::TupleStruct(t), Expr::Path(body))
                            if t.elems.len() == 1
                                && t.path
                                    .segments
                                    .last()
                                    .is_some_and(|s| s.ident == "Some" || s.ident == "Ok") =>
                        {
                            matches!(&t.elems[0], Pat::Ident(p) if body.qself.is_none() && body.path.is_ident(&p.ident))
                        }
                        _ => false,
                    };
                    let this = if held {
                        scrutinee
                    } else {
                        self.shape_of(&arm.body)
                    };
                    merge(known, this)
                })
            }
            Expr::Path(p) if p.qself.is_none() && p.path.segments.len() == 1 => self
                .lookup(&p.path.segments[0].ident.to_string())
                .map(Shape::One),
            // `crate::ID` and `self::SYSTEM`: an address constant of this
            // crate, named through its own root.
            Expr::Path(p)
                if p.qself.is_none()
                    && p.path.segments.len() == 2
                    && matches!(
                        p.path.segments[0].ident.to_string().as_str(),
                        "crate" | "self" | "super"
                    ) =>
            {
                let name = p.path.segments[1].ident.to_string();
                self.krate
                    .addresses
                    .contains(&name)
                    .then_some(Shape::One(Kind::Address))
            }
            Expr::Reference(r) => self.shape_of(&r.expr),
            Expr::Paren(p) => self.shape_of(&p.expr),
            Expr::Group(g) => self.shape_of(&g.expr),
            Expr::Try(t) => self.shape_of(&t.expr),
            Expr::Unary(u) if matches!(u.op, UnOp::Deref(_)) => self.shape_of(&u.expr),
            Expr::Unsafe(u) => match u.block.stmts.as_slice() {
                [Stmt::Expr(inner, None)] => self.shape_of(inner),
                _ => None,
            },
            Expr::Index(i) => match self.kind_of(&i.expr) {
                Some(Kind::Accounts) if matches!(*i.index, Expr::Range(_)) => {
                    Some(Shape::One(Kind::Accounts))
                }
                Some(Kind::Accounts) => Some(Shape::One(Kind::Account)),
                // A range of bytes, or of anything a key could meet: an
                // address is compared with bytes this way, never with a
                // range of addresses.
                Some(Kind::Bytes | Kind::Address) | None if matches!(*i.index, Expr::Range(_)) => {
                    Some(Shape::One(Kind::Bytes))
                }
                _ => None,
            },
            Expr::Repeat(r) if int_literal(&r.expr) => Some(Shape::One(Kind::Bytes)),
            Expr::Array(a) if !a.elems.is_empty() && a.elems.iter().all(int_literal) => {
                Some(Shape::One(Kind::Bytes))
            }
            Expr::Lit(l) if matches!(l.lit, syn::Lit::ByteStr(_)) => Some(Shape::One(Kind::Bytes)),
            Expr::Macro(m) => {
                let names = segments(&m.mac.path);
                let address = names == ["hopper", "address"]
                    || self.krate.pinocchio_path(&names).is_some_and(|c| {
                        matches!(
                            c.join("::").as_str(),
                            "pinocchio_pubkey::pubkey" | "solana_address::address"
                        )
                    });
                address.then_some(Shape::One(Kind::Address))
            }
            Expr::Field(f) => match &f.member {
                Member::Named(name) => self.krate.field_kind(&name.to_string()).map(Shape::One),
                Member::Unnamed(_) => None,
            },
            Expr::Tuple(t) if (2..=8).contains(&t.elems.len()) => {
                let kinds: Vec<Option<Kind>> = t.elems.iter().map(|e| self.kind_of(e)).collect();
                kinds
                    .iter()
                    .any(Option::is_some)
                    .then(|| Shape::tuple(&kinds))
            }
            Expr::MethodCall(m) => {
                let method = m.method.to_string();
                let receiver = || self.kind_of(&m.receiver);
                match method.as_str() {
                    "unwrap" | "expect" | "ok_or" | "ok_or_else" | "unwrap_unchecked"
                    | "as_deref" | "map_err" => self.shape_of(&m.receiver),
                    // `a.or(b)` of two options holds either.
                    "or" if m.args.len() == 1 => {
                        merge(self.shape_of(&m.receiver), self.shape_of(&m.args[0]))
                    }
                    "address" => Some(Shape::One(Kind::Address)),
                    // 0.8 and 0.9 named the address `key()`.
                    "key"
                        if self.version <= Version::Nine
                            && m.args.is_empty()
                            && receiver() == Some(Kind::Account) =>
                    {
                        Some(Shape::One(Kind::Address))
                    }
                    "owner" | "read_owner"
                        if m.args.is_empty() && receiver() == Some(Kind::Account) =>
                    {
                        Some(Shape::One(Kind::Address))
                    }
                    "to_le_bytes" | "to_be_bytes" | "to_ne_bytes" if m.args.is_empty() => {
                        Some(Shape::One(Kind::Bytes))
                    }
                    "to_bytes" | "as_array" | "as_bytes"
                        if m.args.is_empty() && receiver() == Some(Kind::Address) =>
                    {
                        Some(Shape::One(Kind::Bytes))
                    }
                    "try_borrow"
                    | "try_borrow_mut"
                    | "try_borrow_data"
                    | "try_borrow_mut_data"
                    | "borrow_unchecked"
                    | "borrow_unchecked_mut"
                    | "borrow_data_unchecked"
                    | "borrow_mut_data_unchecked"
                        if m.args.is_empty() && receiver() == Some(Kind::Account) =>
                    {
                        Some(Shape::One(Kind::Bytes))
                    }
                    _ if self.version <= Version::Nine
                        && self.krate.methods.contains(&method)
                        && !matches!(
                            receiver(),
                            Some(Kind::Account | Kind::Accounts | Kind::Lazy)
                        ) =>
                    {
                        let signature = self.krate.method_signatures.get(&method)?.as_ref()?;
                        signature
                            .output
                            .map(|(kind, _)| Shape::One(kind))
                            .or(signature.tuple)
                    }
                    _ => match self.kind_of(&m.receiver)? {
                        Kind::Accounts => match method.as_str() {
                            "get" | "get_mut" | "first" | "first_mut" | "last" | "last_mut"
                            | "get_unchecked" | "get_unchecked_mut" => {
                                if m.args.first().is_some_and(|a| matches!(a, Expr::Range(_))) {
                                    Some(Shape::One(Kind::Accounts))
                                } else {
                                    Some(Shape::One(Kind::Account))
                                }
                            }
                            "split_first" | "split_first_mut" | "split_last" | "split_last_mut" => {
                                Some(Shape::pair(Some(Kind::Account), Some(Kind::Accounts)))
                            }
                            "split_at" | "split_at_mut" => {
                                Some(Shape::pair(Some(Kind::Accounts), Some(Kind::Accounts)))
                            }
                            _ => None,
                        },
                        Kind::Lazy
                            if method == "next_account" || method == "next_account_unchecked" =>
                        {
                            Some(Shape::One(Kind::Account))
                        }
                        Kind::Account if method == "assume_account" => {
                            Some(Shape::One(Kind::Account))
                        }
                        _ => None,
                    },
                }
            }
            Expr::Call(c) => {
                let Expr::Path(func) = &*c.func else {
                    return None;
                };
                if func.qself.is_some() {
                    return None;
                }
                let names = segments(&func.path);
                let last = names.last()?.as_str();
                if matches!(last, "find_program_address" | "try_find_program_address") {
                    return Some(Shape::pair(Some(Kind::Address), None));
                }
                if matches!(
                    last,
                    "create_program_address"
                        | "checked_create_program_address"
                        | "create_with_seed"
                        | "new_from_array"
                ) && (names.len() == 1
                    || self.krate.pinocchio_path(&names).is_some()
                    || names[0] == "hopper")
                {
                    return Some(Shape::One(Kind::Address));
                }
                // `Address::default()` and the like, on Pinocchio's address
                // or Hopper's.
                if names.len() >= 2 && matches!(last, "new" | "default" | "from") {
                    let ty = &names[..names.len() - 1];
                    let address = self.krate.pinocchio_path(ty).is_some_and(|c| {
                        c.len() == 2 && c[0] == "solana_address" && c[1] == "Address"
                    }) || (ty[0] == "hopper"
                        && ty.last().is_some_and(|l| l == "Address"));
                    if address {
                        return Some(Shape::One(Kind::Address));
                    }
                }
                // A function of the crate's own.
                if self.version <= Version::Nine {
                    let own = match names.as_slice() {
                        [name] => Some(name),
                        [root, name] if matches!(root.as_str(), "crate" | "self" | "super") => {
                            Some(name)
                        }
                        _ => None,
                    };
                    if let Some(signature) = own
                        .and_then(|n| self.krate.functions.get(n))
                        .and_then(Option::as_ref)
                    {
                        return signature
                            .output
                            .map(|(kind, _)| Shape::One(kind))
                            .or(signature.tuple);
                    }
                }
                None
            }
            _ => None,
        }
    }

    /// What an iterator over `expr` hands out, item by item, where the
    /// items are accounts: `accounts.iter()`, through `enumerate`, `zip`,
    /// `rev`, `skip` and their kind.
    fn items_of(&self, expr: &Expr) -> Option<Shape> {
        match expr {
            Expr::Paren(p) => self.items_of(&p.expr),
            Expr::Reference(r) => self.items_of(&r.expr),
            Expr::MethodCall(m) => {
                let method = m.method.to_string();
                match method.as_str() {
                    "iter" | "iter_mut" | "into_iter" if m.args.is_empty() => {
                        (self.kind_of(&m.receiver) == Some(Kind::Accounts))
                            .then_some(Shape::One(Kind::Account))
                    }
                    "chunks" | "chunks_mut" | "chunks_exact" | "chunks_exact_mut" | "windows"
                    | "rchunks" => (self.kind_of(&m.receiver) == Some(Kind::Accounts))
                        .then_some(Shape::One(Kind::Accounts)),
                    "enumerate" => {
                        let Shape::One(kind) = self.items_of(&m.receiver)? else {
                            return None;
                        };
                        Some(Shape::pair(None, Some(kind)))
                    }
                    "zip" => {
                        let first = match self.items_of(&m.receiver) {
                            Some(Shape::One(kind)) => Some(kind),
                            _ => None,
                        };
                        let second = match m.args.first().and_then(|a| self.items_of(a)) {
                            Some(Shape::One(kind)) => Some(kind),
                            _ => None,
                        };
                        (first.is_some() || second.is_some()).then(|| Shape::pair(first, second))
                    }
                    "rev" | "skip" | "take" | "step_by" | "filter" | "skip_while"
                    | "take_while" | "peekable" | "by_ref" | "copied" | "cloned" | "fuse"
                    | "inspect" => self.items_of(&m.receiver),
                    "chain" => {
                        let items = self.items_of(&m.receiver)?;
                        (m.args.first().and_then(|a| self.items_of(a)) == Some(items))
                            .then_some(items)
                    }
                    _ => None,
                }
            }
            other => {
                (self.kind_of(other) == Some(Kind::Accounts)).then_some(Shape::One(Kind::Account))
            }
        }
    }

    /// Binds the names a pattern introduces, each with what it holds.
    fn bind_pat(&mut self, pat: &Pat, shape: Option<Shape>) {
        match pat {
            Pat::Ident(p) => {
                let kind = match shape {
                    Some(Shape::One(kind)) => Some(kind),
                    _ => None,
                };
                self.bind(p.ident.to_string(), kind);
                if let Some((_, sub)) = &p.subpat {
                    self.bind_pat(sub, shape);
                }
            }
            Pat::Slice(s) => {
                let element = (shape == Some(Shape::One(Kind::Accounts)))
                    .then_some(Shape::One(Kind::Account));
                for elem in &s.elems {
                    match elem {
                        Pat::Rest(_) => {}
                        Pat::Ident(p)
                            if matches!(
                                p.subpat.as_ref().map(|(_, s)| &**s),
                                Some(Pat::Rest(_))
                            ) =>
                        {
                            let rest = (shape == Some(Shape::One(Kind::Accounts)))
                                .then_some(Kind::Accounts);
                            self.bind(p.ident.to_string(), rest);
                        }
                        other => self.bind_pat(other, element),
                    }
                }
            }
            Pat::Tuple(t) => {
                let parts = match shape {
                    Some(Shape::Tuple(len, kinds)) if t.elems.len() == len => kinds,
                    _ => [None; 8],
                };
                for (i, elem) in t.elems.iter().enumerate() {
                    let part = parts.get(i).copied().flatten().map(Shape::One);
                    self.bind_pat(elem, part);
                }
            }
            Pat::TupleStruct(t) => {
                let is_some = t
                    .path
                    .segments
                    .last()
                    .is_some_and(|s| s.ident == "Some" || s.ident == "Ok");
                for elem in &t.elems {
                    self.bind_pat(elem, if is_some { shape } else { None });
                }
            }
            Pat::Reference(r) => self.bind_pat(&r.pat, shape),
            Pat::Paren(p) => self.bind_pat(&p.pat, shape),
            Pat::Type(t) => {
                let declared = view_kind(&t.ty, self.krate)
                    .map(Shape::One)
                    .or_else(|| tuple_kinds(&t.ty, self.krate));
                self.bind_pat(&t.pat, merge(declared, shape));
            }
            Pat::Or(o) => {
                for case in &o.cases {
                    self.bind_pat(case, shape);
                }
            }
            Pat::Struct(s) => {
                for field in &s.fields {
                    let kind = match &field.member {
                        Member::Named(name) => self.krate.field_kind(&name.to_string()),
                        Member::Unnamed(_) => None,
                    };
                    self.bind_pat(&field.pat, kind.map(Shape::One));
                }
            }
            _ => {}
        }
    }

    /// Binds a function's parameters and rewrites their types.
    fn enter_fn(&mut self, sig: &mut syn::Signature) {
        let handler = self.krate.lazy.contains(&sig.ident.to_string());
        let mut scope = BTreeMap::new();
        let mut context = None;
        for (at, input) in sig.inputs.iter_mut().enumerate() {
            let FnArg::Typed(typed) = input else { continue };
            let mut kind = view_kind(&typed.ty, self.krate);
            // Pinocchio hands the lazy context over by value; Hopper lends
            // it. A shared borrow of it stays shared.
            if is_instruction_context(&typed.ty, self.krate) {
                let (lifetime, shared, by_value) = match &*typed.ty {
                    Type::Reference(r) => (
                        r.lifetime.clone().filter(|l| l.ident != "_"),
                        r.mutability.is_none(),
                        false,
                    ),
                    _ => (None, false, true),
                };
                *typed.ty = match (shared, lifetime) {
                    (true, Some(l)) => parse_quote!(&#l hopper::prelude::LazyContext<'_, '_>),
                    (true, None) => parse_quote!(&hopper::prelude::LazyContext<'_, '_>),
                    (false, Some(l)) => parse_quote!(&#l mut hopper::prelude::LazyContext<'_, '_>),
                    (false, None) => parse_quote!(&mut hopper::prelude::LazyContext<'_, '_>),
                };
                if let Pat::Ident(p) = &mut *typed.pat {
                    p.mutability = None;
                }
                kind = Some(Kind::Lazy);
                context = Some((at, by_value));
            }
            if let Pat::Ident(p) = &*typed.pat {
                // A view taken by value is the function's own.
                let owned = kind == Some(Kind::Account) && bare_view(&typed.ty, self.krate);
                let reference = Some(matches!(*typed.ty, Type::Reference(_)));
                scope.insert(
                    p.ident.to_string(),
                    Binding {
                        kind,
                        owned,
                        builder: None,
                        reference,
                    },
                );
            } else {
                let mut names = Vec::new();
                pattern_names(&typed.pat, &mut names);
                for name in names {
                    scope.insert(name, Binding::default());
                }
            }
        }
        self.push_scope(scope);
        self.results.push(returns_result(&sig.output));
        let output = match &sig.output {
            ReturnType::Type(_, ty) => Signature::of(sig, self.krate)
                .output
                .map(|(kind, lent)| (kind, lent, !std::ptr::eq(carried(ty), &**ty))),
            ReturnType::Default => None,
        };
        self.outputs.push(output);
        if let Some((at, by_value)) = context.filter(|_| !handler) {
            lazy_lifetimes(sig, at, by_value, self.krate);
        }
        // A constructor of a type that holds views of its own reads them
        // from views that live as long: `fn new(accounts: &'info
        // [AccountView<'info>]) -> Self`.
        if let Some(lifetime) = &self.impl_lifetime {
            if sig.receiver().is_none() && returns_self(&sig.output, self.krate) {
                for input in sig.inputs.iter_mut() {
                    if let FnArg::Typed(t) = input {
                        NameViewReferences {
                            krate: self.krate,
                            lifetime,
                        }
                        .visit_type_mut(&mut t.ty);
                    }
                }
            }
        }
        elide(sig, self.krate);
    }

    fn leave_fn(&mut self) {
        self.pop_scope();
        self.results.pop();
        self.outputs.pop();
    }

    /// Records whether the name `local`, just bound, holds a reference.
    fn refer(&mut self, local: &str, reference: Option<bool>) {
        if let Some(binding) = self.scopes.last_mut().and_then(|s| s.get_mut(local)) {
            binding.reference = reference;
        }
    }

    /// Whether an expression yields a reference, where the port can tell:
    /// how an address and bytes meet in a comparison.
    fn ref_level(&self, expr: &Expr) -> Option<bool> {
        match expr {
            Expr::Reference(_) => Some(true),
            Expr::Unary(u) if matches!(u.op, UnOp::Deref(_)) => Some(false),
            Expr::Paren(p) => self.ref_level(&p.expr),
            Expr::Group(g) => self.ref_level(&g.expr),
            Expr::Try(t) => self.ref_level(&t.expr),
            Expr::Lit(l) => matches!(l.lit, syn::Lit::ByteStr(_)).then_some(true),
            Expr::Repeat(_) | Expr::Array(_) | Expr::Field(_) | Expr::Index(_) | Expr::Macro(_) => {
                Some(false)
            }
            Expr::MethodCall(m) => match m.method.to_string().as_str() {
                "address" | "key" | "as_array" | "as_ref" | "as_slice" | "owner" | "as_bytes" => {
                    Some(true)
                }
                "to_bytes" | "read_owner" | "to_le_bytes" | "to_be_bytes" | "to_ne_bytes" => {
                    Some(false)
                }
                method => self
                    .krate
                    .method_signatures
                    .get(method)
                    .and_then(Option::as_ref)
                    .and_then(|s| s.output)
                    .map(|(_, reference)| reference),
            },
            Expr::Path(p) if p.qself.is_none() && p.path.segments.len() == 1 => {
                let name = p.path.segments[0].ident.to_string();
                for scope in self.scopes.iter().rev() {
                    if let Some(binding) = scope.get(&name) {
                        return binding.reference;
                    }
                }
                if self.krate.addresses.contains(&name) {
                    return Some(false);
                }
                self.krate.byte_consts.get(&name).copied()
            }
            Expr::Call(c) => {
                let Expr::Path(func) = &*c.func else {
                    return None;
                };
                let names = segments(&func.path);
                match names.as_slice() {
                    [name] => self
                        .krate
                        .functions
                        .get(name)
                        .and_then(Option::as_ref)
                        .and_then(|s| s.output)
                        .map(|(_, reference)| reference),
                    [.., last] if last == "new_from_array" || last == "default" => Some(false),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn in_result(&self) -> bool {
        self.results.last().copied().unwrap_or(false)
    }

    /// The patterns a condition's `let`s bind, each with what its value
    /// holds, read before the condition is rewritten.
    fn lets(&self, cond: &Expr) -> Vec<(Pat, Option<Shape>)> {
        let mut lets = Vec::new();
        collect_lets(cond, &mut lets);
        lets.into_iter()
            .map(|(pat, expr)| (pat, self.shape_of(&expr)))
            .collect()
    }

    /// Whether a path starts at a Pinocchio crate or at a module the
    /// program imported from one, rather than at an item it imported.
    fn qualified(&self, path: &syn::Path) -> bool {
        path.segments.first().is_some_and(|first| {
            let first = first.ident.to_string();
            is_root(&first)
                || self
                    .krate
                    .imports
                    .get(&first)
                    .is_some_and(|target| module_import(target))
        })
    }

    /// Rewrites a method call on an account, a slice of them or the lazy
    /// context. Returns the replacement.
    fn method(&mut self, call: &mut syn::ExprMethodCall) -> Option<Expr> {
        let method = call.method.to_string();
        let receiver = self.kind_of(&call.receiver);
        // 0.8 and 0.9 named the view's methods for its parts: the key, the
        // data. Each is 0.10's under its new name, and is ported as that.
        if self.version <= Version::Nine && receiver == Some(Kind::Account) {
            let renamed = match (method.as_str(), call.args.len()) {
                ("key", 0) => Some("address"),
                ("data_is_empty", 0) => Some("is_data_empty"),
                ("is_owned_by", 1) => Some("owned_by"),
                ("try_borrow_data", 0) => Some("try_borrow"),
                ("try_borrow_mut_data", 0) => Some("try_borrow_mut"),
                ("borrow_data_unchecked", 0) => Some("borrow_unchecked"),
                ("borrow_mut_data_unchecked", 0) => Some("borrow_unchecked_mut"),
                ("can_borrow_data" | "check_borrow_data", 0) => Some("check_borrow"),
                ("can_borrow_mut_data" | "check_borrow_mut_data", 0) => Some("check_borrow_mut"),
                // `realloc` grew the account as `resize` does; the flag it
                // took was ignored by 0.9 and is by Hopper, which zero-fills.
                ("realloc", 2) if pure(&call.args[1]) => {
                    call.args.pop();
                    call.args.pop_punct();
                    Some("resize")
                }
                _ => None,
            };
            if let Some(to) = renamed {
                call.method = syn::Ident::new(to, call.method.span());
                return self.method(call);
            }
            match (method.as_str(), call.args.len()) {
                // Pinocchio counted lamport borrows; Hopper writes lamports
                // in place and has none to refuse.
                (
                    "can_borrow_lamports"
                    | "check_borrow_lamports"
                    | "can_borrow_mut_lamports"
                    | "check_borrow_mut_lamports",
                    0,
                ) => {
                    self.used.insert("lamport_borrows");
                    return Some(parse_quote!(::core::result::Result::<
                        (),
                        hopper::prelude::ProgramError,
                    >::Ok(())));
                }
                ("realloc", 2) => {
                    self.note("`realloc(len, zero)` is left as written: its flag is an expression the port would drop. Write `resize(len)`, which zero-fills what it grows");
                    return None;
                }
                // A guard the program holds across statements. One read or
                // written in place was rewritten before this.
                (
                    "try_borrow_lamports"
                    | "try_borrow_mut_lamports"
                    | "borrow_lamports_unchecked"
                    | "borrow_mut_lamports_unchecked",
                    0,
                ) => {
                    self.note(format!(
                        "`{method}()` is left as written: Hopper puts no guard on the lamports. Read them with `lamports()` and write them with `set_lamports(..)` where the guard was used"
                    ));
                    return None;
                }
                ("is_borrowed", 1) => {
                    let state = token::text(&call.args[0]).replace(' ', "");
                    let recv = &call.receiver;
                    if state.ends_with("MutablyBorrowed") {
                        return Some(parse_quote!(#recv.check_borrow().is_err()));
                    }
                    if state == "Borrowed" || state.ends_with("::Borrowed") {
                        return Some(parse_quote!(#recv.check_borrow_mut().is_err()));
                    }
                    self.note(format!(
                        "`is_borrowed({state})` is left as written: write `check_borrow_mut().is_err()` for any borrow, or `check_borrow().is_err()` for a mutable one"
                    ));
                    return None;
                }
                _ => {}
            }
        }
        match (receiver, method.as_str()) {
            (Some(Kind::Account), "owner") if call.args.is_empty() => {
                let recv = &call.receiver;
                match self.version {
                    Version::Eight | Version::Ten => None,
                    // Borrow the copy so a later assignment cannot
                    // invalidate an address the handler still uses.
                    Version::Nine | Version::Eleven => {
                        self.used.insert("owner");
                        Some(parse_quote!(&#recv.read_owner()))
                    }
                    Version::Twelve => Some(parse_quote!(#recv.read_owner())),
                }
            }
            (Some(Kind::Account), "assign") => {
                if self.unsafe_depth == 0 {
                    self.notes.require_assignment(&self.place);
                } else {
                    self.used.insert("assign");
                }
                None
            }
            (Some(Kind::Account), "is_borrowed") if call.args.is_empty() => {
                let recv = &call.receiver;
                Some(parse_quote!(#recv.check_borrow_mut().is_err()))
            }
            (Some(Kind::Account), "is_borrowed_mut") if call.args.is_empty() => {
                let recv = &call.receiver;
                Some(parse_quote!(#recv.check_borrow().is_err()))
            }
            (Some(Kind::Account), "has_same_owner") if call.args.len() == 1 => {
                let recv = &call.receiver;
                let other = &call.args[0];
                Some(parse_quote!(#recv.owned_by(&#other.read_owner())))
            }
            (Some(Kind::Account), "close" | "close_unchecked") => {
                self.used.insert("close");
                None
            }
            (Some(Kind::Account), "resize") => {
                self.used.insert("resize");
                // In an `unsafe` block, `resize` is `UnsafeResize`'s, which
                // checked nothing. Hopper's checks, and is safe.
                if self.unsafe_depth > 0 {
                    self.used.insert("unsafe_resize");
                    self.made_safe += 1;
                }
                None
            }
            // Pinocchio's unchecked resize skipped the borrow check alone:
            // it checked the growth and zero-filled. Hopper's `resize`
            // does both. Its `resize_unchecked` sets the length and no
            // more, which leaves grown memory unwritten.
            (Some(Kind::Account), "resize_unchecked") if call.args.len() == 1 => {
                self.used.insert("resize");
                self.used.insert("resize_unchecked");
                self.made_safe += 1;
                call.method = syn::Ident::new("resize", call.method.span());
                None
            }
            (
                Some(Kind::Account),
                "data_ptr" | "data_mut_ptr" | "account_ptr" | "account_mut_ptr" | "resize_delta",
            ) => {
                self.note(format!("`{method}()` on an account view has no Hopper counterpart and is left as written. Port it by hand"));
                None
            }
            (Some(Kind::Account), "assume_account") if call.args.is_empty() => {
                self.used.insert("assume_account");
                Some((*call.receiver).clone())
            }
            (Some(Kind::Accounts), _) => {
                let shared = match method.as_str() {
                    "iter_mut" => "iter",
                    "get_mut" => "get",
                    "first_mut" => "first",
                    "last_mut" => "last",
                    "split_first_mut" => "split_first",
                    "split_last_mut" => "split_last",
                    "split_at_mut" => "split_at",
                    "chunks_mut" => "chunks",
                    "chunks_exact_mut" => "chunks_exact",
                    "get_unchecked_mut" => "get_unchecked",
                    _ => return None,
                };
                call.method = syn::Ident::new(shared, call.method.span());
                None
            }
            (Some(Kind::Lazy), "remaining") if call.args.is_empty() => {
                Some(parse_quote!((#call as u64)))
            }
            // 0.10 and 0.11 refused the data and the program id while an
            // account was left unread. Hopper's are there at any time, so
            // the port keeps the refusal.
            (Some(Kind::Lazy), "instruction_data" | "program_id")
                if call.args.is_empty() && self.version < Version::Twelve =>
            {
                self.used.insert("lazy_read");
                let recv = &call.receiver;
                Some(parse_quote! {
                    if #recv.remaining() != 0 {
                        Err(hopper::prelude::ProgramError::InvalidInstructionData)
                    } else {
                        Ok(#call)
                    }
                })
            }
            (Some(Kind::Lazy), "instruction_data_unchecked" | "program_id_unchecked")
                if call.args.is_empty() =>
            {
                let checked = method.trim_end_matches("_unchecked").to_owned();
                call.method = syn::Ident::new(&checked, call.method.span());
                self.made_safe += 1;
                None
            }
            (Some(Kind::Lazy), "next_account_unchecked") if call.args.is_empty() => {
                self.used.insert("next_unchecked");
                call.method = syn::Ident::new("next_account", call.method.span());
                if self.in_result() {
                    self.made_safe += 1;
                    Some(parse_quote!(#call?))
                } else {
                    self.note("`next_account_unchecked()` became `next_account()`, which returns a `Result` in Hopper. Pass its error on where the function cannot");
                    None
                }
            }
            // The bytes of an address, as the one `AsRef` Pinocchio's had.
            (Some(Kind::Address), "as_ref") if call.args.is_empty() => {
                let recv = &call.receiver;
                Some(parse_quote!(#recv.as_array().as_slice()))
            }
            (Some(Kind::Address), "is_on_curve") if call.args.is_empty() => {
                self.note("`is_on_curve()` has no Hopper counterpart and is left as written. `hopper::pda::find_program_address` and `create_program_address` give addresses off the curve; port the check by hand");
                None
            }
            // Hopper has no base58 log of an address, and a formatted
            // `msg!` would link the formatting code.
            (Some(Kind::Address), "log") if call.args.is_empty() => {
                let recv = &call.receiver;
                self.note("`log()` on an address became `hopper::substrate::log::log_data`, which logs its 32 bytes as `Program data:` in base64. Pinocchio logged it in base58");
                Some(parse_quote!(hopper::substrate::log::log_data(&[#recv.as_array()])))
            }
            (_, "try_minimum_balance") if call.args.len() == 1 => {
                self.used.insert("rent");
                self.used.insert("rent_limit");
                call.method = syn::Ident::new("minimum_balance", call.method.span());
                Some(
                    parse_quote!(::core::result::Result::<u64, hopper::prelude::ProgramError>::Ok(#call)),
                )
            }
            (_, "is_exempt")
                if call.args.len() == 2 && !self.krate.methods.contains("is_exempt") =>
            {
                self.used.insert("rent");
                let recv = &call.receiver;
                let (lamports, len) = (&call.args[0], &call.args[1]);
                Some(parse_quote!(#lamports >= #recv.minimum_balance(#len)))
            }
            (
                None,
                "owner"
                | "assign"
                | "is_borrowed"
                | "is_borrowed_mut"
                | "has_same_owner"
                | "key"
                | "data_is_empty"
                | "is_owned_by"
                | "try_borrow_data"
                | "try_borrow_mut_data"
                | "borrow_data_unchecked"
                | "borrow_mut_data_unchecked"
                | "realloc"
                | "try_borrow_lamports"
                | "try_borrow_mut_lamports",
            ) if !self.krate.methods.contains(&method) => {
                let legacy = self.version <= Version::Nine;
                let hint = match (method.as_str(), self.version) {
                    ("owner", Version::Nine | Version::Eleven) => {
                        "`&x.read_owner()`, which borrows an owner snapshot"
                    }
                    ("owner", Version::Twelve) => "`x.read_owner()`, which copies it as 0.12's did",
                    ("assign", Version::Twelve) => {
                        "an owner change that needs an authorization check"
                    }
                    ("is_borrowed", _) => "`x.check_borrow_mut().is_err()`",
                    ("is_borrowed_mut", _) => "`x.check_borrow().is_err()`",
                    ("has_same_owner", _) => "`x.owned_by(&other.read_owner())`",
                    ("key", _) if legacy => "`x.address()`",
                    ("data_is_empty", _) if legacy => "`x.is_data_empty()`",
                    ("is_owned_by", _) if legacy => "`x.owned_by(program)`",
                    ("try_borrow_data", _) if legacy => "`x.try_borrow()`",
                    ("try_borrow_mut_data", _) if legacy => "`x.try_borrow_mut()`",
                    ("borrow_data_unchecked", _) if legacy => "`x.borrow_unchecked()`",
                    ("borrow_mut_data_unchecked", _) if legacy => "`x.borrow_unchecked_mut()`",
                    ("realloc", _) if legacy => "`x.resize(len)`, which zero-fills what it grows",
                    ("try_borrow_lamports", _) if legacy => {
                        "`x.lamports()`, which reads them in place"
                    }
                    ("try_borrow_mut_lamports", _) if legacy => {
                        "`x.set_lamports(..)`, which writes them in place"
                    }
                    _ => return None,
                };
                let receiver = token::text(&call.receiver);
                self.note(format!(
                    "`{receiver}.{method}(..)` is left as written: the port could not tell whether `{receiver}` is an account view. If it is, write {hint}"
                ));
                None
            }
            (_, "minimum_balance_unchecked") if call.args.len() == 1 => {
                self.used.insert("rent");
                call.method = syn::Ident::new("minimum_balance", call.method.span());
                None
            }
            (_, "minimum_balance") if call.args.len() == 1 => {
                self.used.insert("rent");
                None
            }
            _ => None,
        }
    }

    /// Rewrites a call to a Pinocchio function Hopper spells another way.
    fn call(&mut self, call: &mut syn::ExprCall) -> Option<Expr> {
        let Expr::Path(func) = &*call.func else {
            return None;
        };
        if func.qself.is_some() {
            return None;
        }
        let path = self.krate.pinocchio_path(&segments(&func.path))?;
        let joined = path.join("::");
        let args = &call.args;
        match joined.as_str() {
            // 0.8 and 0.9 passed the syscall's code on, `Custom(1)` for an
            // address on the curve, the one failure they returned.
            "solana_address::Address::create_program_address" if self.version <= Version::Nine => {
                self.used.insert("create_address");
                Some(parse_quote!(
                    hopper::pda::create_program_address(#args).map_err(|_| hopper::prelude::ProgramError::Custom(1))
                ))
            }
            "solana_address::Address::create_program_address" => {
                self.used.insert("create_address");
                Some(parse_quote!(hopper::pda::create_program_address(#args)))
            }
            // 0.9's checked form refused more than 16 seeds, or a seed past
            // 32 bytes, before the syscall.
            "solana_address::checked_create_program_address" if args.len() == 2 => {
                self.used.insert("create_address");
                let (seeds, program) = (&args[0], &args[1]);
                let local = unused("seeds", &[seeds, program]);
                Some(parse_quote!({
                    let #local: &[&[u8]] = #seeds;
                    if #local.len() > 16 || #local.iter().any(|seed| seed.len() > 32) {
                        Err(hopper::prelude::ProgramError::MaxSeedLengthExceeded)
                    } else {
                        hopper::pda::create_program_address(#local, #program)
                            .map_err(|_| hopper::prelude::ProgramError::Custom(1))
                    }
                }))
            }
            "solana_address::pubkey_eq" if args.len() == 2 => {
                let (left, right) = (&args[0], &args[1]);
                Some(parse_quote!(#left == #right))
            }
            "pinocchio_pubkey::from_str"
                if args.len() == 1
                    && matches!(&args[0], Expr::Lit(l) if matches!(l.lit, syn::Lit::Str(_))) =>
            {
                let text = &args[0];
                Some(parse_quote!(hopper::address!(#text)))
            }
            "pinocchio::log::sol_log" if args.len() == 1 => {
                let message = &args[0];
                Some(parse_quote!(hopper::msg!(#message)))
            }
            "pinocchio_system::check_id" if args.len() == 1 => {
                let id = &args[0];
                Some(parse_quote!(#id == &hopper::system::SYSTEM_PROGRAM_ID))
            }
            "pinocchio_token::check_id" if args.len() == 1 => {
                let id = &args[0];
                Some(parse_quote!(#id == &hopper::token::TOKEN_PROGRAM_ID))
            }
            // 0.8's and 0.9's slice forms, bounded by their 64 accounts.
            "solana_instruction_view::cpi::slice_invoke" if args.len() == 2 => {
                self.used.insert("bounds");
                self.used.insert("slice_invoke");
                let (instruction, views) = (&args[0], &args[1]);
                Some(parse_quote!(hopper::cpi::invoke_with_bounds::<64>(#instruction, #views)))
            }
            "solana_instruction_view::cpi::slice_invoke_signed" if args.len() == 3 => {
                self.used.insert("bounds");
                self.used.insert("slice_invoke");
                let (instruction, views, signers) = (&args[0], &args[1], &args[2]);
                Some(
                    parse_quote!(hopper::cpi::invoke_signed_with_bounds::<64>(#instruction, #views, #signers)),
                )
            }
            "solana_address::Address::find_program_address" => {
                self.used.insert("find");
                Some(parse_quote!(hopper::pda::find_program_address(#args)))
            }
            "solana_address::Address::try_find_program_address" => {
                self.used.insert("find");
                Some(
                    parse_quote!(hopper::hopper_runtime::pda::try_find_program_address(#args).ok()),
                )
            }
            // The address with a known bump, hashed with no curve check,
            // as Pinocchio's was. Both panic on a seed over 32 bytes.
            "solana_address::Address::derive_address"
            | "solana_address::Address::derive_address_const"
                if args.len() == 3 =>
            {
                let (seeds, bump, program) = (&args[0], &args[1], &args[2]);
                match bump {
                    Expr::Call(c) if is_named(&c.func, "Some") && c.args.len() == 1 => {
                        let bump = &c.args[0];
                        Some(
                            parse_quote!(hopper::pda::const_program_address(#program, #seeds, #bump)),
                        )
                    }
                    _ => {
                        self.note(format!(
                            "`{}` is left as written: Hopper's `hopper::pda::const_program_address(program_id, seeds, bump)` takes the bump itself, and this call passed `{}`. Port it by hand",
                            token::text(&call.func),
                            token::text(bump)
                        ));
                        None
                    }
                }
            }
            "solana_address::Address::create_with_seed" if args.len() == 3 => {
                self.used.insert("with_seed");
                let (base, seed, owner) = (&args[0], atom(&args[1]), &args[2]);
                Some(parse_quote!(hopper::pda::create_with_seed(#base, #seed.as_bytes(), #owner)))
            }
            "solana_address::Address::from_str_const"
                if args.len() == 1
                    && matches!(&args[0], Expr::Lit(l) if matches!(l.lit, syn::Lit::Str(_))) =>
            {
                let text = &args[0];
                Some(parse_quote!(hopper::address!(#text)))
            }
            // The sysvar, read with a syscall. The account had to be the
            // sysvar's, and still has to be. The type is named as the
            // program named it, so its import stays in use. Hopper's
            // sysvar reads fail with the substrate's error, which the
            // other arm's fixes as the prelude's.
            "pinocchio::sysvars::rent::Rent::from_account_view"
            | "pinocchio::sysvars::clock::Clock::from_account_view"
                if args.len() == 1 =>
            {
                self.used.insert("sysvar_account");
                let id = if joined.contains("rent") {
                    "SysvarRent111111111111111111111111111111111"
                } else {
                    "SysvarC1ock11111111111111111111111111111111"
                };
                let mut getter = func.path.clone();
                for segment in getter.segments.iter_mut() {
                    segment.arguments = PathArguments::None;
                }
                if let Some(last) = getter.segments.last_mut() {
                    last.ident = syn::Ident::new("get", last.ident.span());
                }
                let account = atom(&args[0]);
                Some(parse_quote! {
                    if #account.address() != &hopper::address!(#id) {
                        Err(hopper::prelude::ProgramError::InvalidArgument)
                    } else {
                        #getter().map_err(Into::into)
                    }
                })
            }
            "pinocchio_system::id" => Some(parse_quote!(hopper::system::SYSTEM_PROGRAM_ID)),
            "pinocchio_token::id" => Some(parse_quote!(hopper::token::TOKEN_PROGRAM_ID)),
            _ => {
                if let Some((_, why)) = MISSING.iter().find(|(path, _)| *path == joined) {
                    self.note(format!(
                        "`{}` is left as written: {why}",
                        token::text(&call.func)
                    ));
                }
                if joined.starts_with("solana_instruction_view::cpi::invoke") {
                    self.cpi(call, &joined);
                }
                None
            }
        }
    }

    /// A call to one of Pinocchio's CPI functions. Hopper's take references
    /// to views, `&[&AccountView]`, and one const generic.
    fn cpi(&mut self, call: &mut syn::ExprCall, joined: &str) {
        let unchecked = joined.ends_with("unchecked");
        if unchecked {
            self.used.insert("unchecked");
            return;
        }
        if joined.contains("with_slice") {
            return;
        }
        self.used.insert(if joined.contains("bounds") {
            "bounds"
        } else {
            "invoke"
        });
        // 0.11 and later name the views' type as a second generic.
        if let Expr::Path(func) = &mut *call.func {
            if let Some(last) = func.path.segments.last_mut() {
                if let PathArguments::AngleBracketed(angle) = &mut last.arguments {
                    if angle.args.len() == 2 {
                        angle.args.pop();
                        angle.args.pop_punct();
                    }
                }
            }
        }
        let Some(accounts) = call.args.iter_mut().nth(1) else {
            return;
        };
        match accounts {
            // A view the program holds itself is lent.
            Expr::Reference(r) => {
                if let Expr::Array(array) = &mut *r.expr {
                    for element in array.elems.iter_mut() {
                        if self.yields_view(element) {
                            let lent = atom(element);
                            *element = parse_quote!(&#lent);
                        }
                    }
                }
            }
            other if self.kind_of(other) == Some(Kind::Accounts) => {
                let text = token::text(other);
                self.note(format!(
                    "`{text}` is a slice of account views. Hopper's CPI functions take references to them, `&[&AccountView]`: pass `&[&a, &b, ..]` with the views the instruction lists, in its order"
                ));
            }
            _ => {}
        }
    }

    /// Rewrites the fields of a System instruction written as a struct.
    fn system_struct(&mut self, expr: &mut syn::ExprStruct) -> Option<Expr> {
        let path = self.krate.pinocchio_path(&segments(&expr.path))?;
        let name = path.last()?.clone();
        if !under(&path, "pinocchio_system::instructions") {
            return None;
        }
        if name == "Funding" {
            let field = |wanted: &str| {
                expr.fields.iter().find_map(|f| match &f.member {
                    Member::Named(n) if n == wanted => Some(f.expr.clone()),
                    _ => None,
                })
            };
            let (from, lamports) = (field("from")?, field("lamports")?);
            return Some(parse_quote!((#from, #lamports)));
        }
        let renames: &[(&str, &str)] = match name.as_str() {
            "TransferWithSeed" => &[("seed", "from_seed"), ("owner", "from_owner")],
            "AdvanceNonceAccount" => &[
                ("account", "nonce"),
                ("recent_blockhashes_sysvar", "recent_blockhashes"),
            ],
            "WithdrawNonceAccount" => &[
                ("account", "nonce"),
                ("recipient", "to"),
                ("recent_blockhashes_sysvar", "recent_blockhashes"),
                ("rent_sysvar", "rent"),
            ],
            "InitializeNonceAccount" => &[
                ("account", "nonce"),
                ("recent_blockhashes_sysvar", "recent_blockhashes"),
                ("rent_sysvar", "rent"),
            ],
            "AuthorizeNonceAccount" | "UpgradeNonceAccount" => &[("account", "nonce")],
            _ => &[],
        };
        let seeded = matches!(
            name.as_str(),
            "CreateAccountWithSeed" | "AllocateWithSeed" | "AssignWithSeed" | "TransferWithSeed"
        );
        let from = expr.fields.iter().find_map(|f| match &f.member {
            Member::Named(n) if n == "from" => Some(f.expr.clone()),
            _ => None,
        });
        for field in expr.fields.iter_mut() {
            let Member::Named(member) = &field.member else {
                continue;
            };
            let original = member.to_string();
            if seeded && original == "seed" {
                let value = atom(&field.expr);
                field.expr = parse_quote!(#value.as_bytes());
                field.colon_token = Some(Default::default());
            }
            if name == "CreateAccountWithSeed" && original == "base" {
                let value = field.expr.clone();
                field.expr = match (&value, &from) {
                    (Expr::Call(c), _) if is_named(&c.func, "Some") && c.args.len() == 1 => {
                        c.args[0].clone()
                    }
                    (Expr::Path(p), Some(from)) if p.path.is_ident("None") => from.clone(),
                    (_, Some(from)) => parse_quote!(#value.unwrap_or(#from)),
                    (_, None) => value,
                };
                field.colon_token = Some(Default::default());
            }
            if name == "CreateAccountAllowPrefund" && original == "funding" {
                let value = field.expr.clone();
                let tupled = match &value {
                    Expr::Call(c) if is_named(&c.func, "Some") && c.args.len() == 1 => {
                        let inner = &c.args[0];
                        if matches!(inner, Expr::Struct(_) | Expr::Tuple(_)) {
                            None
                        } else {
                            Some(parse_quote!(Some((#inner.from, #inner.lamports))))
                        }
                    }
                    Expr::Path(p) if p.path.is_ident("None") => None,
                    // Each branch writes its own funding, and the `Funding`
                    // literals in it become pairs.
                    Expr::If(_) | Expr::Match(_) | Expr::Block(_) => None,
                    _ => {
                        let value = atom(&value);
                        Some(parse_quote!(#value.map(|funding| (funding.from, funding.lamports))))
                    }
                };
                if let Some(tupled) = tupled {
                    field.expr = tupled;
                    field.colon_token = Some(Default::default());
                }
            }
            if let Some((_, to)) = renames.iter().find(|(from, _)| *from == original) {
                let value = field.expr.clone();
                field.member = Member::Named(syn::Ident::new(to, member.span()));
                field.expr = value;
                field.colon_token = Some(Default::default());
            }
        }
        None
    }

    /// `CreateAccount::with_minimum_balance(..)` and its two siblings, as
    /// Hopper's builder with the rent-exempt balance read from the rent
    /// sysvar. `tried` is whether a `?` followed the call: the port then
    /// writes the `?` on the rent it reads.
    fn minimum_balance_builder(&mut self, call: &syn::ExprCall, tried: bool) -> Option<Expr> {
        let Expr::Path(func) = &*call.func else {
            return None;
        };
        if func.qself.is_some() {
            return None;
        }
        let path = self.krate.pinocchio_path(&segments(&func.path))?;
        let (constructor, builder) = path.split_last()?;
        if constructor != "with_minimum_balance"
            || builder.len() != 3
            || !under(builder, "pinocchio_system::instructions")
        {
            return None;
        }
        let args: Vec<&Expr> = call.args.iter().collect();
        let name = builder[2].as_str();
        let (from, to, base, seed, space, owner, rent) = match (name, args.as_slice()) {
            ("CreateAccount" | "CreateAccountAllowPrefund", [from, to, space, owner, rent]) => {
                (*from, *to, None, None, *space, *owner, *rent)
            }
            ("CreateAccountWithSeed", [from, to, base, seed, space, owner, rent]) => {
                (*from, *to, Some(*base), Some(*seed), *space, *owner, *rent)
            }
            _ => return None,
        };
        self.used.insert("rent");
        self.used.insert("minimum_balance");
        // The rent account the original could pass had to be the rent
        // sysvar's, and still has to be. The rent is read with a syscall,
        // which fails with the substrate's error; the original failed
        // with the error the rest of the port names, the prelude's.
        const RENT: &str = "SysvarRent111111111111111111111111111111111";
        let read: Expr = match rent {
            Expr::Path(p) if p.path.is_ident("None") => {
                if tried {
                    parse_quote!(hopper::sysvar::Rent::get())
                } else {
                    parse_quote!(
                        hopper::sysvar::Rent::get().map_err(hopper::prelude::ProgramError::from)
                    )
                }
            }
            Expr::Call(c) if is_named(&c.func, "Some") && c.args.len() == 1 => {
                let account = atom(&c.args[0]);
                parse_quote! {
                    (if #account.address() != &hopper::address!(#RENT) {
                        Err(hopper::prelude::ProgramError::InvalidArgument)
                    } else {
                        hopper::sysvar::Rent::get().map_err(Into::into)
                    })
                }
            }
            other => {
                let binding = unused("rent", &args);
                parse_quote! {
                    (match #other {
                        Some(#binding) if #binding.address() != &hopper::address!(#RENT) => {
                            Err(hopper::prelude::ProgramError::InvalidArgument)
                        }
                        _ => hopper::sysvar::Rent::get().map_err(Into::into),
                    })
                }
            }
        };
        // `space` is read twice, for the balance and the field. A value
        // with a side effect is read once, first, in a block of its own.
        let mut lets: Vec<Stmt> = Vec::new();
        let space: Expr = if pure(space) {
            space.clone()
        } else {
            let local = unused("space", &args);
            lets.push(parse_quote!(let #local: u64 = #space;));
            parse_quote!(#local)
        };
        let rent_name = unused("rent", &args);
        let rent_value: Expr = if tried {
            parse_quote!(#read?)
        } else {
            parse_quote!(#rent_name)
        };
        // A number needs no cast: it takes the type the call asks for.
        let len: Expr = match &space {
            Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Int(int),
                ..
            }) if int.suffix().is_empty() => space.clone(),
            other => {
                let other = atom(other);
                parse_quote!(#other as usize)
            }
        };
        let balance: Expr = parse_quote!(#rent_value.minimum_balance(#len));
        // The literal is pinocchio-system's, through the path the program
        // wrote, so its import stays in use. The port then rewrites it as it
        // rewrites any: a seed as bytes, a base or funding as Hopper's.
        let mut builder_path = func.path.clone();
        builder_path.segments.pop();
        builder_path.segments.pop_punct();
        for segment in builder_path.segments.iter_mut() {
            segment.arguments = PathArguments::None;
        }
        let field = |name: &str, value: Expr| (name.to_owned(), value);
        let value: Expr = match name {
            "CreateAccount" => token::literal(
                builder_path,
                vec![
                    field("from", from.clone()),
                    field("to", to.clone()),
                    field("lamports", balance),
                    field("space", space.clone()),
                    field("owner", owner.clone()),
                ],
            ),
            "CreateAccountWithSeed" => token::literal(
                builder_path,
                vec![
                    field("from", from.clone()),
                    field("to", to.clone()),
                    field("base", base.expect("a seeded builder has a base").clone()),
                    field("seed", seed.expect("a seeded builder has a seed").clone()),
                    field("lamports", balance),
                    field("space", space.clone()),
                    field("owner", owner.clone()),
                ],
            ),
            // Funds what the account lacks, and lists no payer when it
            // lacks nothing, as pinocchio-system's did.
            _ => {
                let lamports = unused("lamports", &args);
                let to_atom = atom(to);
                let payer = token::literal(
                    parse_quote!(pinocchio_system::instructions::Funding),
                    vec![
                        field("from", from.clone()),
                        field("lamports", parse_quote!(#lamports)),
                    ],
                );
                let funding: Expr = parse_quote! {{
                    let #lamports = #balance.saturating_sub(#to_atom.lamports());
                    if #lamports == 0 { None } else { Some(#payer) }
                }};
                token::literal(
                    builder_path,
                    vec![
                        field("to", to.clone()),
                        field("funding", funding),
                        field("space", space.clone()),
                        field("owner", owner.clone()),
                    ],
                )
            }
        };
        let value: Expr = if tried {
            value
        } else {
            let read = atom(&read);
            parse_quote!(#read.map(|#rent_name| #value))
        };
        // The printer puts the block in parentheses where it starts a
        // statement, and only there.
        Some(if lets.is_empty() {
            value
        } else {
            parse_quote!({ #(#lets)* #value })
        })
    }

    /// A Pinocchio constant written as its value: a number Hopper does not
    /// name, or a sysvar's address.
    fn constant(&self, path: &syn::Path) -> Option<Expr> {
        let full = self.krate.pinocchio_path(&segments(path))?;
        if let Some((value, ty)) = number(&full, self.version) {
            let literal: syn::LitInt = syn::parse_str(&format!("{value}{ty}")).expect("a number");
            return Some(parse_quote!(#literal));
        }
        let text = address(&full)?;
        Some(parse_quote!(hopper::address!(#text)))
    }

    /// A view copied out of a slice where a value is moved, `f(accounts[i])`:
    /// Pinocchio 0.11 and later copied it, and Hopper's view is cloned.
    fn copy_views(&mut self, expr: &mut Expr) {
        let slots: Vec<&mut Expr> = match expr {
            Expr::Call(c) => c.args.iter_mut().collect(),
            Expr::MethodCall(m) => m.args.iter_mut().collect(),
            Expr::Struct(s) => s.fields.iter_mut().map(|f| &mut f.expr).collect(),
            Expr::Array(a) => a.elems.iter_mut().collect(),
            Expr::Tuple(t) => t.elems.iter_mut().collect(),
            Expr::Assign(a) => vec![&mut *a.right],
            Expr::Return(r) => r.expr.as_deref_mut().into_iter().collect(),
            _ => Vec::new(),
        };
        for slot in slots {
            if self.copies_view(slot) {
                self.used.insert("copied");
                let copied = slot.clone();
                *slot = parse_quote!(#copied.clone());
            }
        }
    }

    /// Whether an expression copies a view out of a slice.
    fn copies_view(&self, expr: &Expr) -> bool {
        matches!(expr, Expr::Index(_)) && self.kind_of(expr) == Some(Kind::Account)
    }

    /// A call Pinocchio returned nothing from that returns a `ProgramResult`
    /// in Hopper, as a statement: it passes the error on, or ignores it
    /// where the function returns no result. `set_lamports` fails only
    /// under a write gate, which the port does not install. `resize` in an
    /// `unsafe` block was `UnsafeResize`'s, which checked nothing.
    fn result_statement(&mut self, expr: &Expr) -> Option<Stmt> {
        let Expr::MethodCall(call) = expr else {
            return None;
        };
        let method = call.method.to_string();
        let kind = self.kind_of(&call.receiver);
        let wanted = match method.as_str() {
            "set_lamports" if call.args.len() == 1 => {
                kind == Some(Kind::Account)
                    || (kind.is_none() && !self.krate.methods.contains("set_lamports"))
            }
            "resize" if call.args.len() == 1 => {
                kind == Some(Kind::Account) && self.unsafe_depth > 0
            }
            _ => false,
        };
        if !wanted {
            return None;
        }
        if method == "set_lamports" {
            self.used.insert("lamports");
        }
        if self.in_result() {
            return Some(parse_quote!(#expr?;));
        }
        if method == "resize" {
            let receiver = token::text(&call.receiver);
            self.note(format!(
                "`{receiver}.resize(..)` refuses growth past the limit in Hopper, and this function returns no `Result`, so the port ignores the error. The account keeps its length when it is refused: pass the error on by hand"
            ));
        }
        Some(parse_quote!(let _ = #expr;))
    }

    /// Whether an expression holds nothing unsafe once the port has
    /// rewritten it: a call it made safe, on names and plain values.
    fn safe_now(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Try(t) => self.safe_now(&t.expr),
            Expr::Paren(p) => self.safe_now(&p.expr),
            Expr::MethodCall(m) => {
                matches!(
                    m.method.to_string().as_str(),
                    "next_account" | "instruction_data" | "program_id" | "resize"
                ) && self.simple(&m.receiver)
                    && m.args.iter().all(|a| self.simple(a))
            }
            _ => false,
        }
    }

    /// Whether an expression does nothing unsafe: names, literals, the
    /// arithmetic on them, fields, indexing and a few lengths.
    fn simple(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Path(_) | Expr::Lit(_) => true,
            Expr::Field(f) => self.simple(&f.base),
            Expr::Reference(r) => self.simple(&r.expr),
            Expr::Paren(p) => self.simple(&p.expr),
            Expr::Group(g) => self.simple(&g.expr),
            Expr::Cast(c) => self.simple(&c.expr),
            Expr::Index(i) => self.simple(&i.expr) && self.simple(&i.index),
            Expr::Binary(b) => self.simple(&b.left) && self.simple(&b.right),
            Expr::Unary(u) => !matches!(u.op, UnOp::Deref(_)) && self.simple(&u.expr),
            Expr::MethodCall(m) => {
                let method = m.method.to_string();
                matches!(
                    method.as_str(),
                    "len" | "data_len" | "lamports" | "remaining"
                ) && !self.krate.methods.contains(&method)
                    && m.args.is_empty()
                    && self.simple(&m.receiver)
            }
            _ => false,
        }
    }
}

fn is_named(expr: &Expr, name: &str) -> bool {
    matches!(expr, Expr::Path(p) if p.path.is_ident(name))
}

/// Whether an expression is an integer literal, or one cast: an element of
/// a byte array.
fn int_literal(expr: &Expr) -> bool {
    match expr {
        Expr::Lit(l) => matches!(l.lit, syn::Lit::Int(_)),
        Expr::Cast(c) => int_literal(&c.expr),
        Expr::Group(g) => int_literal(&g.expr),
        _ => false,
    }
}

/// The expression as a method's receiver or a cast's operand: in
/// parentheses unless nothing can bind tighter. The port builds new code
/// from tokens, which the parser reads by precedence, not by the tree the
/// expression came from.
fn atom(expr: &Expr) -> Expr {
    match expr {
        Expr::Path(_)
        | Expr::Lit(_)
        | Expr::Call(_)
        | Expr::MethodCall(_)
        | Expr::Field(_)
        | Expr::Index(_)
        | Expr::Paren(_)
        | Expr::Tuple(_)
        | Expr::Array(_)
        | Expr::Macro(_)
        | Expr::Try(_) => expr.clone(),
        other => parse_quote!((#other)),
    }
}

/// The names a function body may change, read before the port rewrites
/// it: each assigned, lent as `&mut`, handed a method the crate defines,
/// which may take `&mut self`, or named in a macro's arguments. The read
/// is by name alone, so a name shadowed anywhere counts for every binding
/// of it.
fn changed(block: &syn::Block, krate: &Crate) -> BTreeSet<String> {
    struct Find<'a> {
        krate: &'a Crate,
        names: BTreeSet<String>,
    }
    fn roots(expr: &Expr, out: &mut BTreeSet<String>) {
        match expr {
            Expr::Path(p) => {
                if let Some(name) = p.path.get_ident() {
                    out.insert(name.to_string());
                }
            }
            Expr::Field(f) => roots(&f.base, out),
            Expr::Index(i) => roots(&i.expr, out),
            Expr::Paren(p) => roots(&p.expr, out),
            Expr::Group(g) => roots(&g.expr, out),
            Expr::Unary(u) => roots(&u.expr, out),
            Expr::Tuple(t) => t.elems.iter().for_each(|e| roots(e, out)),
            Expr::Array(a) => a.elems.iter().for_each(|e| roots(e, out)),
            _ => {}
        }
    }
    impl<'ast> Visit<'ast> for Find<'_> {
        fn visit_expr_assign(&mut self, e: &'ast syn::ExprAssign) {
            roots(&e.left, &mut self.names);
            visit::visit_expr_assign(self, e);
        }
        fn visit_expr_binary(&mut self, e: &'ast syn::ExprBinary) {
            use syn::BinOp::*;
            if matches!(
                e.op,
                AddAssign(_)
                    | SubAssign(_)
                    | MulAssign(_)
                    | DivAssign(_)
                    | RemAssign(_)
                    | BitXorAssign(_)
                    | BitAndAssign(_)
                    | BitOrAssign(_)
                    | ShlAssign(_)
                    | ShrAssign(_)
            ) {
                roots(&e.left, &mut self.names);
            }
            visit::visit_expr_binary(self, e);
        }
        fn visit_expr_reference(&mut self, e: &'ast syn::ExprReference) {
            if e.mutability.is_some() {
                roots(&e.expr, &mut self.names);
            }
            visit::visit_expr_reference(self, e);
        }
        fn visit_expr_method_call(&mut self, e: &'ast syn::ExprMethodCall) {
            if self.krate.methods.contains(&e.method.to_string()) {
                roots(&e.receiver, &mut self.names);
            }
            visit::visit_expr_method_call(self, e);
        }
        fn visit_macro(&mut self, m: &'ast syn::Macro) {
            token::idents(m.tokens.clone(), &mut self.names);
        }
    }
    let mut find = Find {
        krate,
        names: BTreeSet::new(),
    };
    find.visit_block(block);
    find.names
}

/// An `if`, `match` or block that a `?`, a field or a method call follows,
/// in parentheses: it reads as one value, and rustc's `unused_parens` does
/// not look there.
fn enclose(expr: &mut Expr) {
    if matches!(expr, Expr::If(_) | Expr::Match(_) | Expr::Block(_)) {
        let inner = std::mem::replace(expr, Expr::Verbatim(TokenStream::new()));
        *expr = Expr::Paren(syn::ExprParen {
            attrs: Vec::new(),
            paren_token: Default::default(),
            expr: Box::new(inner),
        });
    }
}

/// Whether reading an expression twice does what reading it once does:
/// names, numbers and the arithmetic, casts and lengths of them.
fn pure(expr: &Expr) -> bool {
    match expr {
        Expr::Cast(c) => pure(&c.expr),
        Expr::Binary(b) => pure(&b.left) && pure(&b.right),
        Expr::Paren(p) => pure(&p.expr),
        Expr::MethodCall(m) => {
            matches!(m.method.to_string().as_str(), "len" | "data_len")
                && m.args.is_empty()
                && pure(&m.receiver)
        }
        other => token::plain(other),
    }
}

/// The base58 address of a Pinocchio sysvar id, by the canonical path.
fn address(path: &[String]) -> Option<&'static str> {
    ADDRESSES
        .iter()
        .find(|(from, _)| path.join("::") == *from)
        .map(|(_, text)| *text)
}

/// A name for a local the port writes that none of `exprs` uses:
/// `{base}`, or `{base}_2` and on.
fn unused(base: &str, exprs: &[&Expr]) -> syn::Ident {
    let mut taken = BTreeSet::new();
    for expr in exprs {
        token::idents(expr.to_token_stream(), &mut taken);
    }
    let name = std::iter::once(base.to_owned())
        .chain((2..).map(|i| format!("{base}_{i}")))
        .find(|n| !taken.contains(n))
        .expect("an unused name");
    syn::Ident::new(&name, Span::call_site())
}

/// Whether a function returns its type, or a result or option of it: a
/// constructor.
fn returns_self(output: &ReturnType, krate: &Crate) -> bool {
    struct Find<'a>(&'a Crate, bool);
    impl<'ast> Visit<'ast> for Find<'_> {
        fn visit_path_segment(&mut self, s: &'ast syn::PathSegment) {
            let name = s.ident.to_string();
            if name == "Self" || self.0.owning.contains(&name) {
                self.1 = true;
            }
            visit::visit_path_segment(self, s);
        }
    }
    let ReturnType::Type(_, ty) = output else {
        return false;
    };
    let mut find = Find(krate, false);
    find.visit_type(ty);
    find.1
}

/// Names `lifetime` on every reference to a view, or to a slice or array of
/// them, that leaves its lifetime to the compiler.
struct NameViewReferences<'a> {
    krate: &'a Crate,
    lifetime: &'a syn::Lifetime,
}

impl VisitMut for NameViewReferences<'_> {
    fn visit_type_reference_mut(&mut self, r: &mut syn::TypeReference) {
        if r.lifetime.as_ref().is_none_or(|l| l.ident == "_")
            && contains_bare_view(&r.elem, self.krate)
        {
            r.lifetime = Some(self.lifetime.clone());
        }
        visit_mut::visit_type_reference_mut(self, r);
    }
}

/// The single name a pattern binds, through a type ascription.
fn pattern_name(pat: &Pat) -> Option<String> {
    match pat {
        Pat::Ident(p) if p.subpat.is_none() => Some(p.ident.to_string()),
        Pat::Type(t) => pattern_name(&t.pat),
        _ => None,
    }
}

fn is_instruction_context(ty: &Type, krate: &Crate) -> bool {
    let inner = match ty {
        Type::Reference(r) => &*r.elem,
        other => other,
    };
    let Type::Path(p) = inner else { return false };
    let names = segments(&p.path);
    krate
        .pinocchio_path(&names)
        .is_some_and(|c| c.last().is_some_and(|l| l == "InstructionContext"))
}

fn pattern_names(pat: &Pat, out: &mut Vec<String>) {
    struct Names<'a>(&'a mut Vec<String>);
    impl<'ast> Visit<'ast> for Names<'_> {
        fn visit_pat_ident(&mut self, p: &'ast syn::PatIdent) {
            self.0.push(p.ident.to_string());
            visit::visit_pat_ident(self, p);
        }
    }
    Names(out).visit_pat(pat);
}

fn returns_result(output: &ReturnType) -> bool {
    match output {
        ReturnType::Default => false,
        ReturnType::Type(_, ty) => match &**ty {
            Type::Path(p) => p
                .path
                .segments
                .last()
                .is_some_and(|s| s.ident == "ProgramResult" || s.ident == "Result"),
            _ => false,
        },
    }
}

/// Whether a type has a lifetime the compiler would infer.
fn has_elided(ty: &Type, krate: &Crate) -> bool {
    struct Find<'a> {
        krate: &'a Crate,
        found: bool,
    }
    impl<'ast> Visit<'ast> for Find<'_> {
        fn visit_type_reference(&mut self, r: &'ast syn::TypeReference) {
            let named = r.lifetime.as_ref().is_some_and(|l| l.ident != "_");
            if !named {
                self.found = true;
            }
            // A view behind a named reference takes that lifetime, as
            // `view_lifetimes` writes it, so it leaves nothing to infer.
            let viewed = match &*r.elem {
                Type::Slice(s) => bare_view(&s.elem, self.krate),
                Type::Array(a) => bare_view(&a.elem, self.krate),
                elem => bare_view(elem, self.krate),
            };
            if named && viewed {
                return;
            }
            visit::visit_type_reference(self, r);
        }
        fn visit_lifetime(&mut self, l: &'ast syn::Lifetime) {
            if l.ident == "_" {
                self.found = true;
            }
        }
        fn visit_type_path(&mut self, p: &'ast syn::TypePath) {
            if let Some(last) = p.path.segments.last() {
                let bare = matches!(last.arguments, PathArguments::None)
                    || matches!(&last.arguments, PathArguments::AngleBracketed(a)
                        if !a.args.iter().any(|g| matches!(g, GenericArgument::Lifetime(_))));
                if bare
                    && (self.krate.lifetimes.contains(&last.ident.to_string())
                        || (last.ident == "AccountView"
                            && matches!(last.arguments, PathArguments::None)))
                {
                    self.found = true;
                }
            }
            visit::visit_type_path(self, p);
        }
    }
    let mut find = Find {
        krate,
        found: false,
    };
    find.visit_type(ty);
    find.found
}

/// Gives every bare account view under a reference that names a lifetime
/// that lifetime, and lets a reference to a view or a slice of them be
/// shared.
fn view_lifetimes(ty: &mut Type, krate: &Crate) {
    struct Lend<'a>(&'a Crate);
    impl VisitMut for Lend<'_> {
        fn visit_type_reference_mut(&mut self, r: &mut syn::TypeReference) {
            visit_mut::visit_type_reference_mut(self, r);
            let viewed = match &*r.elem {
                elem @ Type::Path(_) => bare_view(elem, self.0) || is_view_path(elem, self.0),
                Type::Slice(s) => bare_view(&s.elem, self.0) || is_view_path(&s.elem, self.0),
                Type::Array(a) => bare_view(&a.elem, self.0) || is_view_path(&a.elem, self.0),
                _ => false,
            };
            if !viewed {
                return;
            }
            r.mutability = None;
            if let Some(lifetime) = r.lifetime.clone().filter(|l| l.ident != "_") {
                let elem = match &mut *r.elem {
                    Type::Slice(s) => &mut *s.elem,
                    Type::Array(a) => &mut *a.elem,
                    other => other,
                };
                if bare_view(elem, self.0) {
                    if let Type::Path(p) = elem {
                        let last = p.path.segments.last_mut().expect("a segment");
                        last.arguments = PathArguments::AngleBracketed(parse_quote!(<#lifetime>));
                    }
                }
            }
        }
    }
    Lend(krate).visit_type_mut(ty);
}

/// A path to the account view, with or without arguments.
fn is_view_path(ty: &Type, krate: &Crate) -> bool {
    let Type::Path(p) = ty else { return false };
    p.path
        .segments
        .last()
        .is_some_and(|l| l.ident == "AccountView")
        && krate
            .pinocchio_path(&segments(&p.path))
            .is_some_and(|c| c.last().is_some_and(|l| l == "AccountView"))
}

/// A function that returns a borrow it inferred from one account slice
/// now has two lifetimes to infer it from: the slice's and its views'.
/// Names one lifetime for both, the way Hopper's own signatures do.
fn elide(sig: &mut syn::Signature, krate: &Crate) {
    if sig.receiver().is_some() {
        for input in sig.inputs.iter_mut() {
            if let FnArg::Typed(t) = input {
                view_lifetimes(&mut t.ty, krate);
            }
        }
        if let ReturnType::Type(_, ty) = &mut sig.output {
            view_lifetimes(ty, krate);
        }
        return;
    }
    let output_elided = match &sig.output {
        ReturnType::Type(_, ty) => has_elided(ty, krate),
        ReturnType::Default => false,
    };
    let views_in = sig.inputs.iter().any(|i| match i {
        FnArg::Typed(t) => contains_bare_view(&t.ty, krate),
        FnArg::Receiver(_) => false,
    });
    if output_elided && views_in {
        let taken: BTreeSet<String> = sig
            .generics
            .lifetimes()
            .map(|l| l.lifetime.ident.to_string())
            .collect();
        let name = ["a", "info", "v", "accounts"]
            .iter()
            .find(|n| !taken.contains(**n))
            .copied()
            .unwrap_or("view");
        let lifetime = syn::Lifetime::new(&format!("'{name}"), Span::call_site());
        sig.generics.params.insert(
            0,
            GenericParam::Lifetime(syn::LifetimeParam::new(lifetime.clone())),
        );
        struct Name<'a> {
            krate: &'a Crate,
            lifetime: syn::Lifetime,
            only_views: bool,
        }
        impl VisitMut for Name<'_> {
            fn visit_type_reference_mut(&mut self, r: &mut syn::TypeReference) {
                if r.lifetime.as_ref().is_none_or(|l| l.ident == "_")
                    && (!self.only_views || contains_bare_view(&r.elem, self.krate))
                {
                    r.lifetime = Some(self.lifetime.clone());
                }
                visit_mut::visit_type_reference_mut(self, r);
            }
            fn visit_type_path_mut(&mut self, p: &mut syn::TypePath) {
                if let Some(last) = p.path.segments.last_mut() {
                    let name = last.ident.to_string();
                    if matches!(last.arguments, PathArguments::None)
                        && (self.krate.lifetimes.contains(&name)
                            || (name == "AccountView" && !self.only_views))
                    {
                        let lifetime = &self.lifetime;
                        last.arguments = PathArguments::AngleBracketed(parse_quote!(<#lifetime>));
                    }
                }
                visit_mut::visit_type_path_mut(self, p);
            }
        }
        for input in sig.inputs.iter_mut() {
            if let FnArg::Typed(t) = input {
                Name {
                    krate,
                    lifetime: lifetime.clone(),
                    only_views: true,
                }
                .visit_type_mut(&mut t.ty);
            }
        }
        if let ReturnType::Type(_, ty) = &mut sig.output {
            Name {
                krate,
                lifetime: lifetime.clone(),
                only_views: false,
            }
            .visit_type_mut(ty);
        }
    }
    for input in sig.inputs.iter_mut() {
        if let FnArg::Typed(t) = input {
            view_lifetimes(&mut t.ty, krate);
        }
    }
    if let ReturnType::Type(_, ty) = &mut sig.output {
        view_lifetimes(ty, krate);
    }
}

/// Whether a return type holds a view the lazy context read (`views`), or
/// a borrow the compiler would infer (`!views`).
fn returns_lazy(ty: &Type, krate: &Crate, views: bool) -> bool {
    struct Find<'a> {
        krate: &'a Crate,
        views: bool,
        found: bool,
    }
    impl<'ast> Visit<'ast> for Find<'_> {
        fn visit_type_reference(&mut self, r: &'ast syn::TypeReference) {
            if !self.views && r.lifetime.as_ref().is_none_or(|l| l.ident == "_") {
                self.found = true;
            }
            visit::visit_type_reference(self, r);
        }
        fn visit_lifetime(&mut self, l: &'ast syn::Lifetime) {
            if !self.views && l.ident == "_" {
                self.found = true;
            }
        }
        fn visit_type_path(&mut self, p: &'ast syn::TypePath) {
            if let Some(last) = p.path.segments.last() {
                if matches!(last.arguments, PathArguments::None) {
                    let name = last.ident.to_string();
                    let view = name == "AccountView" || self.krate.owning.contains(&name);
                    if (self.views && view)
                        || (!self.views && !view && self.krate.lifetimes.contains(&name))
                    {
                        self.found = true;
                    }
                }
            }
            visit::visit_type_path(self, p);
        }
    }
    let mut find = Find {
        krate,
        views,
        found: false,
    };
    find.visit_type(ty);
    find.found
}

/// A lifetime named `'{wanted}`, or the first free one after it.
fn free_lifetime(taken: &mut BTreeSet<String>, wanted: &[&str]) -> syn::Lifetime {
    let name = wanted
        .iter()
        .map(|w| (*w).to_owned())
        .chain((1..).map(|i| format!("l{i}")))
        .find(|n| !taken.contains(n))
        .expect("a free lifetime");
    taken.insert(name.clone());
    syn::Lifetime::new(&format!("'{name}"), Span::call_site())
}

/// A helper that takes the lazy context and returns a view it read, or
/// something borrowed from it, names the lifetimes Hopper's context has.
/// A view lives as long as the input it reads, `'info`, so the context
/// can lend the next one while the program holds it. A borrow lives as
/// long as the context is lent.
fn lazy_lifetimes(sig: &mut syn::Signature, at: usize, by_value: bool, krate: &Crate) {
    let ReturnType::Type(_, output) = &sig.output else {
        return;
    };
    let views = returns_lazy(output, krate, true);
    let borrows = returns_lazy(output, krate, false);
    if !views && !borrows {
        return;
    }
    let mut taken: BTreeSet<String> = sig
        .generics
        .lifetimes()
        .map(|l| l.lifetime.ident.to_string())
        .collect();
    let others =
        sig.inputs.iter().enumerate().any(|(i, input)| {
            i != at && matches!(input, FnArg::Typed(t) if has_elided(&t.ty, krate))
        });
    let mut added = Vec::new();
    let FnArg::Typed(typed) = &mut sig.inputs[at] else {
        return;
    };
    let Type::Reference(reference) = &mut *typed.ty else {
        return;
    };
    let mut lent = reference.lifetime.clone();
    // Pinocchio's context was a value with no lifetime, so a borrow the
    // original returned came from another parameter. The context then
    // names each of its lifetimes and gives the compiler none to infer
    // from.
    let name_all = borrows && lent.is_none() && by_value && others;
    if borrows && lent.is_none() {
        let name = free_lifetime(&mut taken, &["c", "ctx"]);
        reference.lifetime = Some(name.clone());
        added.push(name.clone());
        if !name_all {
            lent = Some(name);
        }
    } else if !borrows {
        lent = None;
    }
    let inner: syn::Lifetime = if name_all {
        let name = free_lifetime(&mut taken, &["l"]);
        added.push(name.clone());
        name
    } else {
        parse_quote!('_)
    };
    let info = if views || name_all {
        let name = free_lifetime(&mut taken, &["info"]);
        added.push(name.clone());
        Some(name)
    } else {
        None
    };
    if let Type::Path(p) = &mut *reference.elem {
        if let Some(last) = p.path.segments.last_mut() {
            let second: syn::Lifetime = info.clone().unwrap_or_else(|| parse_quote!('_));
            last.arguments = PathArguments::AngleBracketed(parse_quote!(<#inner, #second>));
        }
    }
    for (i, lifetime) in added.into_iter().enumerate() {
        sig.generics
            .params
            .insert(i, GenericParam::Lifetime(syn::LifetimeParam::new(lifetime)));
    }
    struct Name<'a> {
        krate: &'a Crate,
        info: Option<syn::Lifetime>,
        lent: Option<syn::Lifetime>,
    }
    impl VisitMut for Name<'_> {
        fn visit_type_reference_mut(&mut self, r: &mut syn::TypeReference) {
            if let Some(lent) = &self.lent {
                if r.lifetime.as_ref().is_none_or(|l| l.ident == "_") {
                    r.lifetime = Some(lent.clone());
                }
            }
            visit_mut::visit_type_reference_mut(self, r);
        }
        fn visit_lifetime_mut(&mut self, l: &mut syn::Lifetime) {
            if let Some(lent) = &self.lent {
                if l.ident == "_" {
                    *l = lent.clone();
                }
            }
        }
        fn visit_type_path_mut(&mut self, p: &mut syn::TypePath) {
            if let Some(last) = p.path.segments.last_mut() {
                if matches!(last.arguments, PathArguments::None) {
                    let name = last.ident.to_string();
                    let lifetime = if name == "AccountView" || self.krate.owning.contains(&name) {
                        self.info.clone()
                    } else if self.krate.lifetimes.contains(&name) {
                        self.lent.clone()
                    } else {
                        None
                    };
                    if let Some(lifetime) = lifetime {
                        last.arguments = PathArguments::AngleBracketed(parse_quote!(<#lifetime>));
                    }
                }
            }
            visit_mut::visit_type_path_mut(self, p);
        }
    }
    if let ReturnType::Type(_, ty) = &mut sig.output {
        Name { krate, info, lent }.visit_type_mut(ty);
    }
}

/// Gives a struct or enum that holds an account view of its own a
/// lifetime for it: its first lifetime parameter, or a new `'info`.
fn own_lifetime(generics: &mut syn::Generics) -> syn::Lifetime {
    if let Some(first) = generics.lifetimes().next() {
        return first.lifetime.clone();
    }
    let mut taken: BTreeSet<String> = generics
        .params
        .iter()
        .filter_map(|p| match p {
            GenericParam::Lifetime(l) => Some(l.lifetime.ident.to_string()),
            _ => None,
        })
        .collect();
    let lifetime = free_lifetime(&mut taken, &["info"]);
    generics.params.insert(
        0,
        GenericParam::Lifetime(syn::LifetimeParam::new(lifetime.clone())),
    );
    lifetime
}

/// Names `lifetime` on every account view a field's type holds of its own.
fn name_owned_views(ty: &mut Type, lifetime: &syn::Lifetime, krate: &Crate) {
    struct Name<'a> {
        krate: &'a Crate,
        lifetime: &'a syn::Lifetime,
    }
    impl VisitMut for Name<'_> {
        fn visit_type_mut(&mut self, ty: &mut Type) {
            // A view behind a reference takes the reference's lifetime.
            if matches!(ty, Type::Reference(_)) {
                return;
            }
            let owned = bare_view(ty, self.krate);
            if let Type::Path(p) = ty {
                let name = p.path.segments.last().map(|s| s.ident.to_string());
                if let Some(last) = p.path.segments.last_mut() {
                    if matches!(last.arguments, PathArguments::None)
                        && (owned || name.is_some_and(|n| self.krate.owning.contains(&n)))
                    {
                        let lifetime = self.lifetime;
                        last.arguments = PathArguments::AngleBracketed(parse_quote!(<#lifetime>));
                    }
                }
            }
            if !owned {
                visit_mut::visit_type_mut(self, ty);
            }
        }
    }
    Name { krate, lifetime }.visit_type_mut(ty);
}

fn contains_bare_view(ty: &Type, krate: &Crate) -> bool {
    struct Find<'a>(&'a Crate, bool);
    impl<'ast> Visit<'ast> for Find<'_> {
        fn visit_type(&mut self, ty: &'ast Type) {
            if bare_view(ty, self.0) {
                self.1 = true;
            }
            visit::visit_type(self, ty);
        }
    }
    let mut find = Find(krate, false);
    find.visit_type(ty);
    find.1
}

// ---------------------------------------------------------------------
// Keys and bytes
//
// Pinocchio 0.8 and 0.9 wrote an address as `[u8; 32]`, so a program
// indexed a key, sliced it, copied it into data and compared it with
// bytes. Hopper's address is a type of its own. Where the two meet, the
// port writes the address's bytes, `key.as_array()` or `key.to_bytes()`,
// or makes an address of the bytes, `Address::new_from_array(bytes)`.

/// Slice methods a 0.8 or 0.9 program could call on a key, which reach
/// Hopper's address through its bytes.
const SLICE_METHODS: &[&str] = &[
    "iter",
    "len",
    "is_empty",
    "first",
    "last",
    "get",
    "get_unchecked",
    "starts_with",
    "ends_with",
    "contains",
    "to_vec",
    "split_at",
    "split_first",
    "split_last",
    "chunks",
    "chunks_exact",
    "windows",
    "rchunks",
    "as_ptr",
    "as_slice",
    "binary_search",
];

/// The slice methods that write.
const WRITING_METHODS: &[&str] = &[
    "copy_from_slice",
    "clone_from_slice",
    "fill",
    "fill_with",
    "iter_mut",
    "as_mut_ptr",
    "as_mut_slice",
    "swap",
    "reverse",
    "split_at_mut",
    "first_mut",
    "last_mut",
    "get_mut",
    "get_unchecked_mut",
    "copy_within",
    "rotate_left",
    "rotate_right",
    "chunks_mut",
    "chunks_exact_mut",
    "sort",
    "sort_unstable",
];

/// Fields of Pinocchio's instruction types that take an address: the
/// program, an account record's address, an owner, an authority.
const ADDRESS_FIELDS: &[&str] = &[
    "program_id",
    "address",
    "owner",
    "new_authority",
    "from_owner",
    "mint_authority",
    "authority",
];

/// The expression under a shared `&`, a `*` and parentheses: a method call
/// reaches the same place through any of them.
fn bare(expr: &Expr) -> &Expr {
    match expr {
        Expr::Reference(r) if r.mutability.is_none() => bare(&r.expr),
        Expr::Unary(u) if matches!(u.op, UnOp::Deref(_)) => bare(&u.expr),
        Expr::Paren(p) => bare(&p.expr),
        Expr::Group(g) => bare(&g.expr),
        other => other,
    }
}

/// An address's bytes, lent: `key.as_array()`, a `&[u8; 32]`.
fn lent_bytes(address: &Expr) -> Expr {
    let base = atom(bare(address));
    parse_quote!(#base.as_array())
}

/// An address's bytes, copied: `key.to_bytes()`, a `[u8; 32]`.
fn copied_bytes(address: &Expr) -> Expr {
    let base = atom(bare(address));
    parse_quote!(#base.to_bytes())
}

/// Whether the expression is a range of something, `&data[a..b]`: bytes
/// no address is made of without a check of their length.
fn ranged(expr: &Expr) -> bool {
    matches!(bare(expr), Expr::Index(i) if matches!(*i.index, Expr::Range(_)))
}

/// The operator an assignment like `+=` applies, or `None` for any other
/// operator.
fn compound(op: &syn::BinOp) -> Option<syn::BinOp> {
    use syn::BinOp as B;
    Some(match op {
        B::AddAssign(_) => B::Add(Default::default()),
        B::SubAssign(_) => B::Sub(Default::default()),
        B::MulAssign(_) => B::Mul(Default::default()),
        B::DivAssign(_) => B::Div(Default::default()),
        B::RemAssign(_) => B::Rem(Default::default()),
        B::BitXorAssign(_) => B::BitXor(Default::default()),
        B::BitAndAssign(_) => B::BitAnd(Default::default()),
        B::BitOrAssign(_) => B::BitOr(Default::default()),
        B::ShlAssign(_) => B::Shl(Default::default()),
        B::ShrAssign(_) => B::Shr(Default::default()),
        _ => return None,
    })
}

/// The array a list is written as in place, under `&` and parentheses.
fn seed_array(seeds: &mut Expr) -> Option<&mut syn::ExprArray> {
    match seeds {
        Expr::Reference(r) => seed_array(&mut r.expr),
        Expr::Paren(p) => seed_array(&mut p.expr),
        Expr::Group(g) => seed_array(&mut g.expr),
        Expr::Array(a) => Some(a),
        _ => None,
    }
}

/// The element type of an array, a slice, or a reference to either.
fn list_element(ty: &Type) -> Option<&Type> {
    match ty {
        Type::Reference(r) => list_element(&r.elem),
        Type::Paren(p) => list_element(&p.elem),
        Type::Array(a) => Some(&a.elem),
        Type::Slice(s) => Some(&s.elem),
        _ => None,
    }
}

/// The view whose lamports a place reaches through 0.8's and 0.9's borrow
/// guard, `*a.try_borrow_mut_lamports()?`, and whether the guard was the
/// unchecked one, which needed `unsafe`. A write takes the mutable guard.
fn lamport_place(place: &Expr, write: bool) -> Option<(&Expr, bool)> {
    let Expr::Unary(u) = place else { return None };
    if !matches!(u.op, UnOp::Deref(_)) {
        return None;
    }
    let (call, unchecked) = match &*u.expr {
        Expr::Try(t) => (&*t.expr, false),
        Expr::MethodCall(m) if m.method == "unwrap" || m.method == "expect" => {
            (&*m.receiver, false)
        }
        other => (other, true),
    };
    let Expr::MethodCall(m) = call else {
        return None;
    };
    let names: &[&str] = match (write, unchecked) {
        (true, false) => &["try_borrow_mut_lamports"],
        (true, true) => &["borrow_mut_lamports_unchecked"],
        (false, false) => &["try_borrow_lamports", "try_borrow_mut_lamports"],
        (false, true) => &["borrow_lamports_unchecked", "borrow_mut_lamports_unchecked"],
    };
    (m.args.is_empty() && names.iter().any(|name| m.method == *name))
        .then_some((&*m.receiver, unchecked))
}

/// Two shapes of one value, from two branches, or from its type and its
/// value: what either tells, element by element in a tuple.
fn merge(first: Option<Shape>, second: Option<Shape>) -> Option<Shape> {
    match (first, second) {
        (Some(Shape::Tuple(len, mut kinds)), Some(Shape::Tuple(other_len, others)))
            if len == other_len =>
        {
            for (kind, other) in kinds.iter_mut().zip(others) {
                if kind.is_none() {
                    *kind = other;
                }
            }
            Some(Shape::Tuple(len, kinds))
        }
        (Some(first), _) => Some(first),
        (None, second) => second,
    }
}

/// What a tuple type declares, element by element: an `Option` of a view
/// reads as the view, as its value does.
fn tuple_kinds(ty: &Type, krate: &Crate) -> Option<Shape> {
    let Type::Tuple(tuple) = ty else {
        return None;
    };
    if !(2..=8).contains(&tuple.elems.len()) {
        return None;
    }
    let kinds: Vec<Option<Kind>> = tuple
        .elems
        .iter()
        .map(|elem| view_kind(optional(elem), krate))
        .collect();
    kinds
        .iter()
        .any(Option::is_some)
        .then(|| Shape::tuple(&kinds))
}

/// The type an `Option` holds, or the type itself.
fn optional(ty: &Type) -> &Type {
    if let Type::Path(p) = ty {
        if let Some(last) = p.path.segments.last().filter(|s| s.ident == "Option") {
            if let PathArguments::AngleBracketed(args) = &last.arguments {
                if let Some(GenericArgument::Type(inner)) = args.args.first() {
                    return inner;
                }
            }
        }
    }
    ty
}

/// `Some(x)`.
fn some_call(call: &syn::ExprCall) -> bool {
    call.args.len() == 1
        && matches!(&*call.func, Expr::Path(f) if f.qself.is_none() && f.path.is_ident("Some"))
}

/// The uses of a lamport guard held across statements, rewritten to read
/// and write the lamports in place. `kept` is set by a use that hands the
/// guard on, or binds its name again, which the port leaves as written.
struct LamportGuard<'a> {
    name: &'a str,
    view: Expr,
    kept: bool,
}

impl LamportGuard<'_> {
    fn named(&self, expr: &Expr) -> bool {
        matches!(expr, Expr::Path(p) if p.qself.is_none() && p.path.is_ident(self.name))
    }

    /// `*l`, what the guard lends.
    fn lent(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Unary(u) => matches!(u.op, UnOp::Deref(_)) && self.named(&u.expr),
            Expr::Paren(p) => self.lent(&p.expr),
            _ => false,
        }
    }
}

impl VisitMut for LamportGuard<'_> {
    fn visit_expr_mut(&mut self, expr: &mut Expr) {
        let view = self.view.clone();
        match expr {
            // `*l = v` and `*l += v` write the lamports.
            Expr::Assign(a) if self.lent(&a.left) => {
                self.visit_expr_mut(&mut a.right);
                let value = &a.right;
                *expr = parse_quote!(#view.set_lamports(#value));
                return;
            }
            Expr::Binary(b) if self.lent(&b.left) => {
                if let Some(op) = compound(&b.op) {
                    self.visit_expr_mut(&mut b.right);
                    let value = atom(&b.right);
                    *expr = parse_quote!(#view.set_lamports(#view.lamports() #op #value));
                    return;
                }
            }
            // `&mut *l` lends the guard on.
            Expr::Reference(r) if r.mutability.is_some() && self.lent(&r.expr) => {
                self.kept = true;
                return;
            }
            // `*l` reads them, and so does a method through the guard.
            _ if self.lent(expr) => {
                *expr = parse_quote!(#view.lamports());
                return;
            }
            Expr::MethodCall(m) if self.named(&m.receiver) => {
                *m.receiver = parse_quote!(#view.lamports());
                for arg in &mut m.args {
                    self.visit_expr_mut(arg);
                }
                return;
            }
            // Any other use of the guard hands it on.
            Expr::Path(_) if self.named(expr) => {
                self.kept = true;
                return;
            }
            _ => {}
        }
        visit_mut::visit_expr_mut(self, expr);
    }

    fn visit_pat_ident_mut(&mut self, p: &mut syn::PatIdent) {
        if p.ident == self.name {
            self.kept = true;
        }
        visit_mut::visit_pat_ident_mut(self, p);
    }

    // A use in a macro's tokens is out of the port's reach.
    fn visit_macro_mut(&mut self, mac: &mut syn::Macro) {
        if mentions(mac.tokens.clone(), self.name) {
            self.kept = true;
        }
    }
}

/// Whether the tokens name `name`, in any group.
fn mentions(tokens: TokenStream, name: &str) -> bool {
    tokens.into_iter().any(|tree| match tree {
        proc_macro2::TokenTree::Ident(ident) => ident == name,
        proc_macro2::TokenTree::Group(group) => mentions(group.stream(), name),
        _ => false,
    })
}

/// `drop(l);`.
fn drops_guard(stmt: &Stmt, name: &str) -> bool {
    let Stmt::Expr(Expr::Call(call), Some(_)) = stmt else {
        return false;
    };
    matches!(&*call.func, Expr::Path(f) if f.path.is_ident("drop"))
        && matches!(call.args.iter().collect::<Vec<_>>().as_slice(), [Expr::Path(p)] if p.path.is_ident(name))
}

impl Port<'_> {
    /// `expr`, which holds an address or bytes, as the other kind, where a
    /// 0.8 or 0.9 program wrote one for the other. The program compiled
    /// with an address of bytes, so the expression lent what it held where
    /// its place took a reference, and the result lends the same way.
    /// `lent`, what the place takes, stands in where the port cannot tell.
    /// `None` where nothing changes, or the port cannot say what would.
    fn as_kind(&self, expr: &Expr, want: Kind, lent: Option<bool>) -> Option<Expr> {
        let have = self.kind_of(expr)?;
        if have == want {
            return None;
        }
        let lends = self.ref_level(expr).or(lent)?;
        match (have, want) {
            (Kind::Address, Kind::Bytes) => Some(if lends {
                lent_bytes(expr)
            } else {
                copied_bytes(expr)
            }),
            (Kind::Bytes, Kind::Address) if !ranged(expr) => {
                let value: Expr = match expr {
                    Expr::Reference(r) if r.mutability.is_none() => (*r.expr).clone(),
                    other if lends => {
                        let inner = atom(other);
                        parse_quote!(*#inner)
                    }
                    other => other.clone(),
                };
                let made: Expr = parse_quote!(hopper::prelude::Address::new_from_array(#value));
                Some(if lends { parse_quote!(&#made) } else { made })
            }
            _ => None,
        }
    }

    /// An initializer fitted to the type it was declared with: an address
    /// of bytes, the bytes of an address, or a list of either.
    fn fit_typed(&self, ty: &Type, expr: &mut Expr) {
        if let Some(want @ (Kind::Address | Kind::Bytes)) = view_kind(ty, self.krate) {
            if let Some(fitted) = self.as_kind(expr, want, Some(matches!(ty, Type::Reference(_)))) {
                *expr = fitted;
            }
            return;
        }
        let Some(element) = list_element(ty) else {
            return;
        };
        let Some(want @ (Kind::Address | Kind::Bytes)) = view_kind(element, self.krate) else {
            return;
        };
        let lent = matches!(element, Type::Reference(_));
        if let Some(array) = seed_array(expr) {
            for item in array.elems.iter_mut() {
                if let Some(fitted) = self.as_kind(item, want, Some(lent)) {
                    *item = fitted;
                }
            }
        }
    }

    /// A call's arguments fitted to what the function's parameters hold.
    fn fit_args<'e>(
        &self,
        args: impl Iterator<Item = &'e mut Expr>,
        params: &[Option<(Kind, bool)>],
    ) {
        for (arg, param) in args.zip(params) {
            let Some((want, lent)) = *param else { continue };
            if let Some(fitted) = self.as_kind(arg, want, Some(lent)) {
                *arg = fitted;
            }
        }
    }

    /// What a function returns, fitted to the type it declares: the value
    /// itself, or the one `Ok` or `Some` carries.
    fn returned(&mut self, value: &mut Expr) {
        let Some((want, lent, wrapped)) = self.outputs.last().copied().flatten() else {
            return;
        };
        let target: &mut Expr = match value {
            Expr::Call(c)
                if wrapped
                    && (is_named(&c.func, "Ok") || is_named(&c.func, "Some"))
                    && c.args.len() == 1 =>
            {
                &mut c.args[0]
            }
            _ if wrapped => return,
            other => other,
        };
        if want == Kind::Address && lent && self.kind_of(target) == Some(Kind::Bytes) {
            let text = token::text(target);
            self.note(format!(
                "`{text}` is returned as a reference to an address, and Hopper's address is not an array of bytes. Return the address by value, `hopper::prelude::Address::new_from_array(..)`, or a reference to one the program holds"
            ));
            return;
        }
        if let Some(fitted) = self.as_kind(target, want, Some(lent)) {
            *target = fitted;
        }
    }

    /// `key[i] = b` and `key[i] += b`, once `key[i]` reads
    /// `key.as_array()[i]`: the write goes through `key.as_mut()`.
    fn write_through(&self, place: &mut Expr) {
        let Expr::Index(index) = place else { return };
        if let Expr::MethodCall(m) = &mut *index.expr {
            if m.method == "as_array"
                && m.args.is_empty()
                && self.kind_of(&m.receiver) == Some(Kind::Address)
            {
                m.method = syn::Ident::new("as_mut", m.method.span());
            }
        }
    }

    /// `==` and `!=` between an address and bytes: the address's bytes,
    /// lent or copied as the bytes are, or both compared as slices where
    /// the port cannot tell.
    fn compared(&self, b: &syn::ExprBinary) -> Option<Expr> {
        let address_left = match (self.kind_of(&b.left), self.kind_of(&b.right)) {
            (Some(Kind::Address), Some(Kind::Bytes)) => true,
            (Some(Kind::Bytes), Some(Kind::Address)) => false,
            _ => return None,
        };
        let (address, bytes) = if address_left {
            (&*b.left, &*b.right)
        } else {
            (&*b.right, &*b.left)
        };
        let fitted = match self.ref_level(bytes) {
            Some(true) => lent_bytes(address),
            Some(false) => copied_bytes(address),
            None => {
                let lent = lent_bytes(address);
                let bytes = atom(bytes);
                let equal: Expr = parse_quote!(hopper::memory::bytes_eq(#lent, &#bytes[..]));
                return Some(match b.op {
                    syn::BinOp::Ne(_) => parse_quote!(!#equal),
                    _ => equal,
                });
            }
        };
        let mut compared = b.clone();
        if address_left {
            *compared.left = fitted;
        } else {
            *compared.right = fitted;
        }
        Some(Expr::Binary(compared))
    }

    /// A method call where a key meets bytes.
    fn bytes_method(&mut self, m: &mut syn::ExprMethodCall) {
        let method = m.method.to_string();
        let writes = WRITING_METHODS.contains(&method.as_str());
        if writes || SLICE_METHODS.contains(&method.as_str()) {
            if self.kind_of(&m.receiver) == Some(Kind::Address) {
                let base = atom(bare(&m.receiver));
                *m.receiver = if writes {
                    parse_quote!(#base.as_mut())
                } else {
                    parse_quote!(#base.as_array())
                };
            } else if writes {
                // `key[..8].copy_from_slice(..)` writes through `as_mut()`.
                self.write_through(&mut m.receiver);
            }
        }
        // A key handed to a slice method that takes bytes.
        if matches!(
            method.as_str(),
            "copy_from_slice"
                | "clone_from_slice"
                | "extend_from_slice"
                | "starts_with"
                | "ends_with"
        ) && m.args.len() == 1
            && self.kind_of(&m.args[0]) == Some(Kind::Address)
        {
            m.args[0] = lent_bytes(&m.args[0]);
        }
        match method.as_str() {
            // `is_owned_by(&OWNER)` became `owned_by`, which takes an address.
            "owned_by" if m.args.len() == 1 && self.kind_of(&m.receiver) == Some(Kind::Account) => {
                if let Some(fitted) = self.as_kind(&m.args[0], Kind::Address, Some(true)) {
                    m.args[0] = fitted;
                }
            }
            // A method of the crate's own, by what its parameters hold.
            _ if self.krate.methods.contains(&method)
                && !matches!(
                    self.kind_of(&m.receiver),
                    Some(Kind::Account | Kind::Accounts | Kind::Lazy)
                ) =>
            {
                if let Some(signature) =
                    self.krate.method_signatures.get(&method).cloned().flatten()
                {
                    self.fit_args(m.args.iter_mut(), &signature.params);
                }
            }
            _ => {}
        }
    }

    /// A call where a key meets bytes.
    fn bytes_call(&mut self, c: &mut syn::ExprCall) {
        let Expr::Path(func) = &*c.func else { return };
        if func.qself.is_some() {
            return;
        }
        let names = segments(&func.path);
        let Some(last) = names.last().map(String::as_str) else {
            return;
        };
        let owner = names.len().checked_sub(2).map(|at| names[at].as_str());
        match (owner, last) {
            // `Seed::from(key)`: a seed of the address's bytes.
            (Some("Seed"), "from") if c.args.len() == 1 => {
                if self.kind_of(&c.args[0]) == Some(Kind::Address) {
                    c.args[0] = lent_bytes(&c.args[0]);
                }
            }
            // An instruction's account record takes the address first.
            (
                Some("InstructionAccount" | "AccountMeta"),
                "new" | "readonly" | "writable" | "readonly_signer" | "writable_signer",
            ) if !c.args.is_empty() => {
                if let Some(fitted) = self.as_kind(&c.args[0], Kind::Address, Some(true)) {
                    c.args[0] = fitted;
                }
            }
            (
                _,
                "find_program_address"
                | "try_find_program_address"
                | "create_program_address"
                | "checked_create_program_address",
            ) if c.args.len() == 2 => {
                if let Some(array) = seed_array(&mut c.args[0]) {
                    for seed in array.elems.iter_mut() {
                        if let Some(fitted) = self.as_kind(seed, Kind::Bytes, Some(true)) {
                            *seed = fitted;
                        }
                    }
                }
                if let Some(fitted) = self.as_kind(&c.args[1], Kind::Address, Some(true)) {
                    c.args[1] = fitted;
                }
            }
            (_, "create_with_seed") if c.args.len() == 3 => {
                for at in [0, 2] {
                    if let Some(fitted) = self.as_kind(&c.args[at], Kind::Address, Some(true)) {
                        c.args[at] = fitted;
                    }
                }
            }
            _ => {}
        }
        // A function of the crate's own, by what its parameters hold.
        let own = match names.as_slice() {
            [name] => Some(name),
            [root, name] if matches!(root.as_str(), "crate" | "self" | "super") => Some(name),
            _ => None,
        };
        if let Some(signature) = own
            .and_then(|name| self.krate.functions.get(name))
            .cloned()
            .flatten()
        {
            self.fit_args(c.args.iter_mut(), &signature.params);
        }
    }

    /// An array literal with keys among bytes, `[SEED, owner.key()]`, whose
    /// keys 0.9 read as bytes.
    fn bytes_array(&self, array: &mut syn::ExprArray) {
        let kinds: Vec<Option<Kind>> = array.elems.iter().map(|e| self.kind_of(e)).collect();
        if !(kinds.contains(&Some(Kind::Address)) && kinds.contains(&Some(Kind::Bytes))) {
            return;
        }
        for (element, kind) in array.elems.iter_mut().zip(kinds) {
            if kind == Some(Kind::Address) {
                if let Some(fitted) = self.as_kind(element, Kind::Bytes, Some(true)) {
                    *element = fitted;
                }
            }
        }
    }

    /// A struct literal's fields where a key meets bytes, and 0.9's
    /// `AccountMeta { pubkey, .. }`, whose field Hopper names `address`.
    fn bytes_struct(&mut self, s: &mut syn::ExprStruct) {
        let names = segments(&s.path);
        let canonical = self.krate.pinocchio_path(&names);
        let api = canonical.is_some() || names.first().is_some_and(|first| first == "hopper");
        let record = canonical
            .as_ref()
            .and_then(|c| c.last())
            .is_some_and(|last| last == "InstructionAccount")
            || (api
                && names
                    .last()
                    .is_some_and(|last| last == "InstructionAccount"));
        for field in s.fields.iter_mut() {
            let Member::Named(member) = &field.member else {
                continue;
            };
            let mut name = member.to_string();
            if record && name == "pubkey" {
                let span = member.span();
                field.member = Member::Named(syn::Ident::new("address", span));
                field.colon_token = Some(field.colon_token.unwrap_or_default());
                name = "address".to_owned();
            }
            let want = if api {
                ADDRESS_FIELDS
                    .contains(&name.as_str())
                    .then_some(Kind::Address)
            } else {
                self.krate
                    .field_kind(&name)
                    .filter(|kind| matches!(kind, Kind::Address | Kind::Bytes))
            };
            if let Some(fitted) = want.and_then(|want| self.as_kind(&field.expr, want, None)) {
                field.expr = fitted;
                field.colon_token = Some(field.colon_token.unwrap_or_default());
            }
        }
    }

    /// `signer!(a, b)`, which 0.8 deprecated: Hopper's signer of the seeds
    /// `seeds!(a, b)` makes. The macro's visit fitted the seeds.
    fn signer_macro(&self, m: &syn::ExprMacro) -> Option<Expr> {
        let full = self.krate.pinocchio_path(&segments(&m.mac.path))?;
        if full.join("::") != "pinocchio::signer" {
            return None;
        }
        let seeds = &m.mac.tokens;
        Some(parse_quote!(hopper::cpi::Signer::from(
            &hopper::seeds!(#seeds)
        )))
    }

    /// Where a key meets bytes in a 0.8 or 0.9 program, once the parts of
    /// `expr` are rewritten.
    fn keys_and_bytes(&mut self, expr: &mut Expr) {
        match expr {
            // `key[i]` and `&key[a..b]` read the address's bytes.
            Expr::Index(index) if self.kind_of(&index.expr) == Some(Kind::Address) => {
                *index.expr = lent_bytes(&index.expr);
            }
            Expr::Assign(assign) => {
                self.write_through(&mut assign.left);
                if let Some(want @ (Kind::Address | Kind::Bytes)) = self.kind_of(&assign.left) {
                    if let Some(fitted) = self.as_kind(&assign.right, want, None) {
                        *assign.right = fitted;
                    }
                }
            }
            Expr::Binary(binary) if compound(&binary.op).is_some() => {
                self.write_through(&mut binary.left)
            }
            Expr::Binary(binary) if matches!(binary.op, syn::BinOp::Eq(_) | syn::BinOp::Ne(_)) => {
                if let Some(compared) = self.compared(binary) {
                    *expr = compared;
                }
            }
            Expr::MethodCall(call) => self.bytes_method(call),
            Expr::Call(call) => self.bytes_call(call),
            Expr::Array(array) => self.bytes_array(array),
            Expr::Struct(literal) => self.bytes_struct(literal),
            Expr::Return(ret) => {
                if let Some(value) = &mut ret.expr {
                    self.returned(value);
                }
            }
            Expr::Macro(mac) => {
                if let Some(signer) = self.signer_macro(mac) {
                    *expr = signer;
                }
            }
            _ => {}
        }
    }

    /// The lamports 0.8 and 0.9 lent behind a borrow guard, read or written
    /// in place: `*a.try_borrow_mut_lamports()? += n` is
    /// `a.set_lamports(a.lamports() + n)`, and `*a.try_borrow_lamports()?`
    /// is `a.lamports()`.
    fn lamport_guard(&mut self, expr: &Expr) -> Option<Expr> {
        let written = match expr {
            Expr::Assign(a) => Some((&*a.left, None, &*a.right)),
            Expr::Binary(b) => compound(&b.op).map(|op| (&*b.left, Some(op), &*b.right)),
            _ => None,
        };
        let (view, unchecked, lamports) = match written {
            Some((place, op, value)) => {
                let (view, unchecked) = lamport_place(place, true)?;
                let lamports: Expr = match op {
                    None => value.clone(),
                    Some(op) => {
                        let (recv, value) = (atom(view), atom(value));
                        parse_quote!(#recv.lamports() #op #value)
                    }
                };
                (view, unchecked, Some(lamports))
            }
            None => {
                let (view, unchecked) = lamport_place(expr, false)?;
                (view, unchecked, None)
            }
        };
        if self.kind_of(view) != Some(Kind::Account) {
            return None;
        }
        if unchecked {
            self.made_safe += 1;
        }
        self.used.insert("lamport_borrows");
        let recv = atom(view);
        Some(match lamports {
            Some(lamports) => parse_quote!(#recv.set_lamports(#lamports)),
            None => parse_quote!(#recv.lamports()),
        })
    }
}

impl Port<'_> {
    /// A lamport guard 0.8 or 0.9 bound and used in the statements after
    /// it, `let mut l = a.try_borrow_mut_lamports()?;`: each use reads or
    /// writes the lamports in place, as one in a single expression does,
    /// and the binding goes. False, with nothing changed, where a use hands
    /// the guard on.
    fn held_lamports(&mut self, stmt: &Stmt, rest: &mut std::collections::VecDeque<Stmt>) -> bool {
        let Stmt::Local(local) = stmt else {
            return false;
        };
        let Some(name) = pattern_name(&local.pat) else {
            return false;
        };
        let Some(init) = local.init.as_ref().filter(|init| init.diverge.is_none()) else {
            return false;
        };
        let guard = &init.expr;
        let place: Expr = parse_quote!(*#guard);
        let Some((view, unchecked)) = lamport_place(&place, false) else {
            return false;
        };
        if unchecked || self.kind_of(view) != Some(Kind::Account) {
            return false;
        }
        let mut held = LamportGuard {
            name: &name,
            view: atom(view),
            kept: false,
        };
        let mut rewritten = Vec::with_capacity(rest.len());
        for stmt in rest.iter() {
            // `drop(l);` lets the guard go.
            if drops_guard(stmt, &name) {
                continue;
            }
            let mut stmt = stmt.clone();
            held.visit_stmt_mut(&mut stmt);
            if held.kept {
                return false;
            }
            rewritten.push(stmt);
        }
        self.used.insert("lamport_borrows");
        *rest = rewritten.into();
        true
    }
}

impl VisitMut for Port<'_> {
    // `const ADMIN: Pubkey = [7; 32];` in 0.9 is an address of bytes. The
    // declared type is read before the visit rewrites its path.
    fn visit_item_const_mut(&mut self, c: &mut syn::ItemConst) {
        let ty = (*c.ty).clone();
        visit_mut::visit_item_const_mut(self, c);
        if self.version <= Version::Nine {
            self.fit_typed(&ty, &mut c.expr);
        }
    }

    fn visit_item_static_mut(&mut self, s: &mut syn::ItemStatic) {
        let ty = (*s.ty).clone();
        visit_mut::visit_item_static_mut(self, s);
        if self.version <= Version::Nine {
            self.fit_typed(&ty, &mut s.expr);
        }
    }

    fn visit_impl_item_const_mut(&mut self, c: &mut syn::ImplItemConst) {
        let ty = c.ty.clone();
        visit_mut::visit_impl_item_const_mut(self, c);
        if self.version <= Version::Nine {
            self.fit_typed(&ty, &mut c.expr);
        }
    }

    fn visit_item_fn_mut(&mut self, f: &mut syn::ItemFn) {
        for attr in &mut f.attrs {
            self.visit_attribute_mut(attr);
        }
        let outer = std::mem::replace(&mut self.changed, changed(&f.block, self.krate));
        self.enter_fn(&mut f.sig);
        self.visit_signature_mut(&mut f.sig);
        self.tail = true;
        self.visit_block_mut(&mut f.block);
        self.leave_fn();
        self.changed = outer;
    }

    fn visit_impl_item_fn_mut(&mut self, f: &mut syn::ImplItemFn) {
        let outer = std::mem::replace(&mut self.changed, changed(&f.block, self.krate));
        self.enter_fn(&mut f.sig);
        self.visit_signature_mut(&mut f.sig);
        self.tail = true;
        self.visit_block_mut(&mut f.block);
        self.leave_fn();
        self.changed = outer;
    }

    fn visit_trait_item_fn_mut(&mut self, f: &mut syn::TraitItemFn) {
        let inner = f
            .default
            .as_ref()
            .map(|block| changed(block, self.krate))
            .unwrap_or_default();
        let outer = std::mem::replace(&mut self.changed, inner);
        self.enter_fn(&mut f.sig);
        self.visit_signature_mut(&mut f.sig);
        if let Some(block) = &mut f.default {
            self.tail = true;
            self.visit_block_mut(block);
        }
        self.leave_fn();
        self.changed = outer;
    }

    fn visit_expr_closure_mut(&mut self, c: &mut syn::ExprClosure) {
        // An iterator's closure gets its items: `accounts.iter().any(|a| ..)`.
        let items = self.closure_items.take();
        self.push_scope(BTreeMap::new());
        for (at, input) in c.inputs.iter().enumerate() {
            self.bind_pat(input, if at == 0 { items } else { None });
        }
        for input in c.inputs.iter_mut() {
            self.visit_pat_mut(input);
        }
        self.results.push(returns_result(&c.output));
        self.outputs.push(None);
        if let ReturnType::Type(_, ty) = &mut c.output {
            self.visit_type_mut(ty);
        }
        self.visit_expr_mut(&mut c.body);
        if let Some(stmt) = self.result_statement(&c.body) {
            *c.body = parse_quote!({ #stmt });
        }
        self.outputs.pop();
        self.results.pop();
        self.pop_scope();
    }

    fn visit_block_mut(&mut self, block: &mut syn::Block) {
        // Only a function's own body ends in what the function returns.
        let tail = std::mem::take(&mut self.tail);
        self.push_scope(BTreeMap::new());
        let mut rest: std::collections::VecDeque<Stmt> = std::mem::take(&mut block.stmts).into();
        let mut out = Vec::with_capacity(rest.len());
        while let Some(mut stmt) = rest.pop_front() {
            let last = rest.is_empty();
            // A lamport guard held across statements: its uses read and
            // write the lamports in place, and the binding goes.
            if self.version <= Version::Nine && self.held_lamports(&stmt, &mut rest) {
                continue;
            }
            // A `use` in a function's body is rewritten as one at the top is.
            if let Stmt::Item(Item::Use(u)) = &stmt {
                let (rewritten, extra) = Items {
                    krate: self.krate,
                    version: self.version,
                    place: self.place.clone(),
                    notes: &mut *self.notes,
                    used: &mut *self.used,
                }
                .rewrite_use(u.clone());
                out.extend(rewritten.into_iter().chain(extra).map(Stmt::Item));
                continue;
            }
            // An `unsafe` block whose unsafe calls the port all made safe
            // is spliced into this one.
            if let Stmt::Expr(Expr::Unsafe(u), semi) = &mut stmt {
                let before = self.made_safe;
                self.unsafe_depth += 1;
                self.visit_block_mut(&mut u.block);
                self.unsafe_depth -= 1;
                let safe = self.made_safe > before
                    && !u.block.stmts.is_empty()
                    && u.block
                        .stmts
                        .iter()
                        .all(|s| matches!(s, Stmt::Expr(e, _) if self.safe_now(e)));
                if safe {
                    let ends = semi.is_some() || !last;
                    let inner = std::mem::take(&mut u.block.stmts);
                    let n = inner.len();
                    for (i, mut inner) in inner.into_iter().enumerate() {
                        if let Stmt::Expr(_, inner_semi) = &mut inner {
                            if i + 1 == n && inner_semi.is_none() && ends {
                                *inner_semi = Some(Default::default());
                            }
                        }
                        out.push(inner);
                    }
                } else {
                    out.push(stmt);
                }
                continue;
            }
            self.visit_stmt_mut(&mut stmt);
            if let Stmt::Expr(expr, semi) = &mut stmt {
                if tail && last && semi.is_none() && self.version <= Version::Nine {
                    self.returned(expr);
                }
                if let Some(rewritten) = self.result_statement(expr) {
                    stmt = rewritten;
                } else if last && semi.is_none() && self.copies_view(expr) {
                    // The block's value, copied out of the slice.
                    self.used.insert("copied");
                    let copied = expr.clone();
                    *expr = parse_quote!(#copied.clone());
                }
            }
            out.push(stmt);
        }
        block.stmts = out;
        self.pop_scope();
    }

    fn visit_local_mut(&mut self, local: &mut syn::Local) {
        let shape = local
            .init
            .as_ref()
            .and_then(|init| self.shape_of(&init.expr));
        let owned = local
            .init
            .as_ref()
            .is_some_and(|init| self.yields_view(&init.expr));
        let reference = match &local.pat {
            Pat::Type(t) => Some(matches!(*t.ty, Type::Reference(_))),
            _ => local
                .init
                .as_ref()
                .and_then(|init| self.ref_level(&init.expr)),
        };
        let name = pattern_name(&local.pat);
        let mut hold = None;
        if let Some(init) = &mut local.init {
            // A copy out of the slice is a clone of Hopper's view.
            if self.copies_view(&init.expr) {
                self.used.insert("copied");
                let copied = (*init.expr).clone();
                *init.expr = parse_quote!(#copied.clone());
            }
            // A pinocchio-token instruction the name holds until a call
            // sends it, which then takes the multisig signers.
            let mut built_here = false;
            if let Some(built) = token::built(self, &init.expr) {
                match built.refusal(self) {
                    Some(why) => self.note(why),
                    None => {
                        match &name {
                            Some(name) => hold = Some((name.clone(), built.name, built.multisig.clone())),
                            None if built.multisig.is_some() => self.note(format!(
                                "`{}::with_multisig_signers` is bound to a pattern, and Hopper takes the multisig signers where an instruction is sent: pass them to `invoke_on` there by hand",
                                built.name
                            )),
                            None => {}
                        }
                        *init.expr = built.literal(self, None);
                        built_here = true;
                    }
                }
            }
            if built_here {
                visit_mut::visit_expr_mut(self, &mut init.expr);
            } else {
                self.visit_expr_mut(&mut init.expr);
            }
            if let Some((_, diverge)) = &mut init.diverge {
                self.visit_expr_mut(diverge);
            }
            // `let k: Pubkey = [0; 32];` in 0.9 is an address of bytes.
            if let Pat::Type(t) = &local.pat {
                if self.version <= Version::Nine {
                    self.fit_typed(&t.ty, &mut init.expr);
                }
            }
        }
        self.bind_pat(&local.pat, shape);
        if let Some(name) = &name {
            self.refer(name, reference);
            if owned {
                self.own(name);
            }
            if let Some((local_name, builder, multisig)) = hold {
                self.hold(&local_name, builder, multisig);
            }
            // Pinocchio 0.11 and later change a view through `&mut self`;
            // Hopper's methods take `&self`. A view the function never
            // assigns, lends as `&mut` or hands a method of its own needs no
            // `mut`.
            if self.lookup(name) == Some(Kind::Account) && !self.changed.contains(name) {
                let mut pat = &mut local.pat;
                if let Pat::Type(t) = pat {
                    pat = &mut *t.pat;
                }
                if let Pat::Ident(p) = pat {
                    if p.by_ref.is_none() {
                        p.mutability = None;
                    }
                }
            }
        }
        self.visit_pat_mut(&mut local.pat);
    }

    fn visit_expr_if_mut(&mut self, e: &mut syn::ExprIf) {
        let bindings = self.lets(&e.cond);
        self.push_scope(BTreeMap::new());
        self.in_condition += 1;
        self.visit_expr_mut(&mut e.cond);
        self.in_condition -= 1;
        for (pat, shape) in bindings {
            self.bind_pat(&pat, shape);
        }
        self.visit_block_mut(&mut e.then_branch);
        self.pop_scope();
        if let Some((_, other)) = &mut e.else_branch {
            self.visit_expr_mut(other);
        }
    }

    fn visit_expr_while_mut(&mut self, e: &mut syn::ExprWhile) {
        let bindings = self.lets(&e.cond);
        self.push_scope(BTreeMap::new());
        self.in_condition += 1;
        self.visit_expr_mut(&mut e.cond);
        self.in_condition -= 1;
        for (pat, shape) in bindings {
            self.bind_pat(&pat, shape);
        }
        self.visit_block_mut(&mut e.body);
        self.pop_scope();
    }

    fn visit_expr_match_mut(&mut self, e: &mut syn::ExprMatch) {
        let shape = self.shape_of(&e.expr);
        self.in_condition += 1;
        self.visit_expr_mut(&mut e.expr);
        self.in_condition -= 1;
        for arm in &mut e.arms {
            self.push_scope(BTreeMap::new());
            self.bind_pat(&arm.pat, shape);
            self.visit_pat_mut(&mut arm.pat);
            if let Some((_, guard)) = &mut arm.guard {
                self.visit_expr_mut(guard);
            }
            self.visit_expr_mut(&mut arm.body);
            if let Some(stmt) = self.result_statement(&arm.body) {
                *arm.body = parse_quote!({ #stmt });
            }
            self.pop_scope();
        }
    }

    fn visit_expr_for_loop_mut(&mut self, e: &mut syn::ExprForLoop) {
        let element = self.items_of(&e.expr);
        self.visit_expr_mut(&mut e.expr);
        self.push_scope(BTreeMap::new());
        self.bind_pat(&e.pat, element);
        self.visit_pat_mut(&mut e.pat);
        self.visit_block_mut(&mut e.body);
        self.pop_scope();
    }

    /// The closures an iterator method takes get the iterator's items.
    fn visit_expr_method_call_mut(&mut self, call: &mut syn::ExprMethodCall) {
        let method = call.method.to_string();
        let items = match method.as_str() {
            "any" | "all" | "find" | "find_map" | "filter" | "filter_map" | "map" | "for_each"
            | "position" | "rposition" | "try_for_each" | "skip_while" | "take_while"
            | "map_while" | "inspect" | "flat_map" | "max_by_key" | "min_by_key" | "partition"
            | "and_then" | "is_some_and" | "is_none_or" | "map_or" | "map_or_else" => {
                self.items_of(&call.receiver).or_else(|| {
                    // An option of one: `accounts.first().map(|a| ..)`.
                    matches!(
                        method.as_str(),
                        "map"
                            | "and_then"
                            | "is_some_and"
                            | "is_none_or"
                            | "filter"
                            | "inspect"
                            | "map_or"
                            | "map_or_else"
                    )
                    .then(|| self.shape_of(&call.receiver))
                    .flatten()
                })
            }
            _ => None,
        };
        for attr in &mut call.attrs {
            self.visit_attribute_mut(attr);
        }
        self.visit_expr_mut(&mut call.receiver);
        if let Some(turbofish) = &mut call.turbofish {
            self.visit_angle_bracketed_generic_arguments_mut(turbofish);
        }
        for arg in call.args.iter_mut() {
            if matches!(arg, Expr::Closure(_)) {
                self.closure_items = items;
            }
            self.visit_expr_mut(arg);
            self.closure_items = None;
        }
    }

    fn visit_type_mut(&mut self, ty: &mut Type) {
        view_lifetimes(ty, self.krate);
        visit_mut::visit_type_mut(self, ty);
    }

    /// A type that holds views of its own names the lifetime they live for.
    fn visit_item_struct_mut(&mut self, s: &mut syn::ItemStruct) {
        if self.krate.owning.contains(&s.ident.to_string()) {
            let lifetime = own_lifetime(&mut s.generics);
            for field in s.fields.iter_mut() {
                name_owned_views(&mut field.ty, &lifetime, self.krate);
            }
        }
        visit_mut::visit_item_struct_mut(self, s);
    }

    fn visit_item_enum_mut(&mut self, e: &mut syn::ItemEnum) {
        if self.krate.owning.contains(&e.ident.to_string()) {
            let lifetime = own_lifetime(&mut e.generics);
            for variant in e.variants.iter_mut() {
                for field in variant.fields.iter_mut() {
                    name_owned_views(&mut field.ty, &lifetime, self.krate);
                }
            }
        }
        visit_mut::visit_item_enum_mut(self, e);
    }

    /// An `impl` of a type that holds views names their lifetime, and the
    /// trait it implements names it on its views: `impl<'info>
    /// TryFrom<&'info [AccountView<'info>]> for Accounts<'info>`.
    fn visit_item_impl_mut(&mut self, i: &mut syn::ItemImpl) {
        let mut lifetime = None;
        if let Type::Path(p) = &*i.self_ty {
            if let Some(last) = p.path.segments.last() {
                if p.qself.is_none() && self.krate.owning.contains(&last.ident.to_string()) {
                    lifetime = match &last.arguments {
                        PathArguments::None => Some(own_lifetime(&mut i.generics)),
                        PathArguments::AngleBracketed(a) => a.args.iter().find_map(|g| match g {
                            GenericArgument::Lifetime(l) if l.ident != "_" => Some(l.clone()),
                            _ => None,
                        }),
                        PathArguments::Parenthesized(_) => None,
                    };
                }
            }
        }
        if let Some(lifetime) = &lifetime {
            if let Type::Path(p) = &mut *i.self_ty {
                if let Some(last) = p.path.segments.last_mut() {
                    if matches!(last.arguments, PathArguments::None) {
                        last.arguments = PathArguments::AngleBracketed(parse_quote!(<#lifetime>));
                    }
                }
            }
            if let Some((_, path, _)) = &mut i.trait_ {
                NameViewReferences {
                    krate: self.krate,
                    lifetime,
                }
                .visit_path_mut(path);
            }
        }
        let outer = std::mem::replace(&mut self.impl_lifetime, lifetime);
        visit_mut::visit_item_impl_mut(self, i);
        self.impl_lifetime = outer;
    }

    fn visit_expr_mut(&mut self, expr: &mut Expr) {
        // An `unsafe` block around calls the port made safe loses its
        // `unsafe` when nothing else is left in it.
        if let Expr::Unsafe(u) = expr {
            let before = self.made_safe;
            self.unsafe_depth += 1;
            visit_mut::visit_expr_unsafe_mut(self, u);
            self.unsafe_depth -= 1;
            if self.made_safe > before {
                if let [Stmt::Expr(inner, None)] = u.block.stmts.as_slice() {
                    if self.safe_now(inner) {
                        *expr = inner.clone();
                    }
                }
            }
            return;
        }
        if let Expr::Try(t) = expr {
            // `x.try_minimum_balance(n)?` reads the rent without the `?`.
            if let Expr::MethodCall(m) = &*t.expr {
                if m.method == "try_minimum_balance" && m.args.len() == 1 {
                    let mut inner = (*t.expr).clone();
                    if let Expr::MethodCall(m) = &mut inner {
                        m.method = syn::Ident::new("minimum_balance", m.method.span());
                    }
                    self.used.insert("rent");
                    self.used.insert("rent_limit");
                    *expr = inner;
                    self.visit_expr_mut(expr);
                    return;
                }
            }
            // `CreateAccount::with_minimum_balance(..)?` builds the
            // instruction with the balance read in place, and the literal
            // is ported as the program's own would be.
            if let Expr::Call(c) = &*t.expr {
                if let Some(built) = self.minimum_balance_builder(c, true) {
                    *expr = built;
                    self.visit_expr_mut(expr);
                    return;
                }
            }
        }
        // 0.8 and 0.9 lent the lamports behind a borrow guard. Hopper reads
        // and writes them in place. A write is read whole, before its parts.
        if self.version <= Version::Nine {
            if let Some(lamports) = self.lamport_guard(expr) {
                *expr = lamports;
                self.visit_expr_mut(expr);
                return;
            }
        }
        // `&mut *view` and `&mut accounts[i]` only borrow what is shared.
        if let Expr::Reference(r) = expr {
            if r.mutability.is_some() {
                if let Expr::Unary(u) = &*r.expr {
                    if matches!(u.op, UnOp::Deref(_))
                        && matches!(
                            self.kind_of(&u.expr),
                            Some(Kind::Account | Kind::Accounts | Kind::Lazy)
                        )
                    {
                        *expr = (*u.expr).clone();
                        self.visit_expr_mut(expr);
                        return;
                    }
                }
                match self.kind_of(&r.expr) {
                    Some(Kind::Account | Kind::Accounts) => r.mutability = None,
                    Some(Kind::Lazy) if matches!(&*r.expr, Expr::Path(_)) => {
                        *expr = (*r.expr).clone();
                        self.visit_expr_mut(expr);
                        return;
                    }
                    _ => {}
                }
            }
        }
        // A pinocchio-token instruction and the call that sends it.
        if let Expr::MethodCall(call) = expr {
            if let Some(sent) = token::send(self, call) {
                *expr = sent;
                visit_mut::visit_expr_mut(self, expr);
                return;
            }
        }
        if matches!(expr, Expr::Struct(_) | Expr::Call(_)) {
            if let Some(built) = token::built(self, expr) {
                if let Some(why) = built.refusal(self) {
                    self.note(why);
                    visit_mut::visit_expr_mut(self, expr);
                    return;
                }
                // Neither sent here nor held by a name: the signers given
                // to the builder have nowhere to go.
                if built.multisig.is_some() {
                    self.note(format!(
                        "`{}::with_multisig_signers` is built here and sent elsewhere, and Hopper takes the multisig signers where an instruction is sent: pass them to `invoke_on` there by hand",
                        built.name
                    ));
                }
                *expr = built.literal(self, None);
                visit_mut::visit_expr_mut(self, expr);
                return;
            }
        }
        // `!check_id(x)` and `!pubkey_eq(a, b)` become comparisons, which
        // read as `!=` under the `!`.
        let negated_call = matches!(expr, Expr::Unary(u) if matches!(u.op, UnOp::Not(_)) && matches!(&*u.expr, Expr::Call(_)));
        // What a Pinocchio path names is read before the path is rewritten.
        let before = match expr {
            Expr::Call(call) => log_call(call)
                .or_else(|| self.minimum_balance_builder(call, false))
                .or_else(|| self.call(call)),
            Expr::Struct(s) => self.system_struct(s),
            // A constant the module imported keeps its name: the import
            // became a constant of the original's value. One named through
            // a module or a type, `Clock::LEN`, is written as its value.
            Expr::Path(p)
                if p.qself.is_none() && (p.path.segments.len() > 1 || self.qualified(&p.path)) =>
            {
                self.constant(&p.path)
            }
            _ => None,
        };
        if let Some(replaced) = before {
            *expr = replaced;
        }
        self.copy_views(expr);
        visit_mut::visit_expr_mut(self, expr);
        if let Expr::MethodCall(call) = expr {
            if let Some(replaced) = self.method(call) {
                *expr = replaced;
            }
        }
        if self.version <= Version::Nine {
            self.keys_and_bytes(expr);
        }
        if negated_call {
            if let Expr::Unary(u) = expr {
                let inner = match &*u.expr {
                    Expr::Paren(p) => &*p.expr,
                    other => other,
                };
                if let Expr::Binary(b) = inner {
                    if matches!(b.op, syn::BinOp::Eq(_)) {
                        let (left, right) = (&b.left, &b.right);
                        *expr = parse_quote!(#left != #right);
                    }
                }
            }
        }
        match expr {
            Expr::Try(t) => enclose(&mut t.expr),
            Expr::MethodCall(m) => enclose(&mut m.receiver),
            Expr::Field(f) => enclose(&mut f.base),
            _ => {}
        }
    }

    fn visit_path_mut(&mut self, path: &mut syn::Path) {
        visit_mut::visit_path_mut(self, path);
        let full = self.krate.pinocchio_path(&segments(path));
        if let Some(renamed) = full.as_deref().and_then(token::renamed) {
            *path = renamed;
            return;
        }
        // A builder's type keeps the lifetimes Hopper's takes, and no more.
        if let Some((name, after)) = full.as_deref().and_then(token::builder_type) {
            let at = path.segments.len().checked_sub(after + 1);
            if let Some(segment) = at.and_then(|at| path.segments.iter_mut().nth(at)) {
                segment.arguments = token::builder_arguments(name, &segment.arguments);
            }
        }
        // A name the module imports keeps its name: the import is
        // rewritten instead. A qualified path is rewritten here.
        if !self.qualified(path) {
            return;
        }
        let Some(full) = full else { return };
        if let Some(ty) = aliased(&full) {
            *path = syn::parse_str(ty).expect("a type");
            return;
        }
        let mapped = if under(&full, "pinocchio::hint") {
            let mut local = vec!["crate".to_owned(), "hint".to_owned()];
            local.extend(full[2..].iter().cloned());
            local
        } else {
            match hopper_path(&full) {
                Some(mapped) => mapped,
                // A path through a module the program imported is written
                // in full: the import goes, and the note on what is left
                // names the path.
                None if !path
                    .segments
                    .first()
                    .is_some_and(|s| is_root(&s.ident.to_string())) =>
                {
                    full
                }
                None => return,
            }
        };
        // The arguments a segment had stay on the segment of the same name,
        // matched from the end.
        let mut rewritten = to_path(&mapped);
        for (from, to) in path
            .segments
            .iter()
            .rev()
            .zip(rewritten.segments.iter_mut().rev())
        {
            if from.ident != to.ident {
                break;
            }
            to.arguments = from.arguments.clone();
        }
        *path = rewritten;
    }

    fn visit_macro_mut(&mut self, mac: &mut syn::Macro) {
        let names = segments(&mac.path);
        // 0.8 and 0.9 seeded with a key as its bytes. Hopper's seed takes
        // the address's bytes, `key.as_array()`.
        let mut seeds = false;
        if let Some(full) = self.krate.pinocchio_path(&names) {
            let joined = full.join("::");
            seeds = self.version <= Version::Nine
                && matches!(joined.as_str(), "pinocchio::seeds" | "pinocchio::signer");
            if let Some(mapped) = hopper_path(&full) {
                mac.path = to_path(&mapped);
            }
        }
        // A macro whose arguments are expressions gets them rewritten too.
        let Ok(args) = mac.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated) else {
            return;
        };
        let before = args.to_token_stream().to_string();
        let mut args = args;
        for arg in args.iter_mut() {
            self.visit_expr_mut(arg);
            if seeds && self.kind_of(arg) == Some(Kind::Address) {
                *arg = lent_bytes(arg);
            }
        }
        if args.to_token_stream().to_string() != before {
            mac.tokens = args.to_token_stream();
        }
    }
}

/// A Pinocchio import of a module, not of an item.
fn module_import(target: &[String]) -> bool {
    let joined = target.join("::");
    matches!(
        joined.as_str(),
        "pinocchio"
            | "solana_account_view"
            | "solana_address"
            | "solana_program_error"
            | "solana_instruction_view"
            | "solana_instruction_view::cpi"
            | "pinocchio::sysvars"
            | "pinocchio::sysvars::rent"
            | "pinocchio::sysvars::clock"
            | "pinocchio::entrypoint"
            | "pinocchio::lazy_entrypoint"
            | "pinocchio::log"
            | "pinocchio::hint"
            | "pinocchio_system"
            | "pinocchio_system::instructions"
            | "pinocchio_token"
            | "pinocchio_token::instructions"
    )
}

/// `solana_program_log::log(message)` is `hopper::msg!(message)`.
fn log_call(call: &syn::ExprCall) -> Option<Expr> {
    let Expr::Path(func) = &*call.func else {
        return None;
    };
    let names = segments(&func.path);
    (names == ["solana_program_log", "log"] && call.args.len() == 1).then(|| {
        let message = &call.args[0];
        parse_quote!(hopper::msg!(#message))
    })
}

fn collect_lets(cond: &Expr, out: &mut Vec<(Pat, Expr)>) {
    match cond {
        Expr::Let(l) => out.push(((*l.pat).clone(), (*l.expr).clone())),
        Expr::Binary(b) if matches!(b.op, syn::BinOp::And(_)) => {
            collect_lets(&b.left, out);
            collect_lets(&b.right, out);
        }
        Expr::Paren(p) => collect_lets(&p.expr, out),
        _ => {}
    }
}

// ---------------------------------------------------------------------
// Items: imports and the runtime macros

/// The runtime macros of one item list, and whether it declares a panic
/// handler of its own.
fn runtime_of(items: &[Item], krate: &Crate) -> Vec<(usize, &'static [Runtime])> {
    items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| {
            let Item::Macro(m) = item else { return None };
            let full = krate.pinocchio_path(&segments(&m.mac.path))?;
            if !under(&full, "pinocchio") || full.len() != 2 {
                return None;
            }
            runtime(&full[1]).map(|parts| (i, parts))
        })
        .collect()
}

/// What the port records while it rewrites items.
struct Items<'a> {
    krate: &'a Crate,
    version: Version,
    place: String,
    notes: &'a mut Notes,
    used: &'a mut BTreeSet<&'static str>,
}

impl Items<'_> {
    fn note(&mut self, what: impl AsRef<str>) {
        self.notes.add(&self.place, what);
    }

    /// Rewrites one item list: the runtime macros become Hopper's, and each
    /// Pinocchio import becomes the Hopper import of the same name.
    fn rewrite(&mut self, items: &mut Vec<Item>) {
        let runtime = runtime_of(items, self.krate);
        let explicit_panic = runtime
            .iter()
            .any(|(_, parts)| parts.contains(&Runtime::Panic));
        let mut panic_written = false;
        let mut out = Vec::with_capacity(items.len());
        let mut extra = Vec::new();
        for (i, item) in items.drain(..).enumerate() {
            if let Some((_, parts)) = runtime.iter().find(|(at, _)| *at == i) {
                let Item::Macro(m) = &item else {
                    unreachable!()
                };
                let attrs = &m.attrs;
                let args = &m.mac.tokens;
                for part in *parts {
                    let written: Option<Item> = match part {
                        // Pinocchio's walked every account record. Hopper's
                        // fast entrypoint reads the table the loader writes,
                        // as a Hopper program does, and walks only where the
                        // runtime passes no instruction pointer.
                        Runtime::Entry => {
                            self.used.insert("table_entry");
                            Some(parse_quote!(#(#attrs)* hopper::fast_entrypoint!(#args);))
                        }
                        Runtime::Lazy => {
                            self.used.insert("lazy");
                            Some(parse_quote!(#(#attrs)* hopper::lazy_entrypoint!(#args);))
                        }
                        Runtime::Fast => {
                            Some(parse_quote!(#(#attrs)* hopper::fast_entrypoint!(#args);))
                        }
                        Runtime::NoAllocator => {
                            self.used.insert("no_allocator");
                            Some(parse_quote!(#(#attrs)* hopper::no_allocator!();))
                        }
                        // Pinocchio's allocator used the whole heap: 32 KiB
                        // up to 0.9, and from 0.10 the most a transaction can
                        // ask for.
                        Runtime::Allocator if self.version <= Version::Nine => {
                            self.used.insert("allocator");
                            Some(parse_quote!(#(#attrs)* hopper::default_allocator!();))
                        }
                        Runtime::Allocator => {
                            self.used.insert("allocator");
                            Some(
                                parse_quote!(#(#attrs)* hopper::default_allocator!(heap = 256 * 1024);),
                            )
                        }
                        Runtime::Panic => {
                            panic_written = true;
                            self.used.insert("panic");
                            Some(parse_quote!(#(#attrs)* hopper::nostd_panic_handler!();))
                        }
                        Runtime::StdPanic if !explicit_panic && !panic_written => {
                            panic_written = true;
                            self.used.insert("panic");
                            self.used.insert("std_panic");
                            Some(parse_quote!(#(#attrs)* hopper::nostd_panic_handler!();))
                        }
                        Runtime::StdPanic => None,
                    };
                    out.extend(written);
                }
                continue;
            }
            match item {
                Item::Use(u) => {
                    let (rewritten, more) = self.rewrite_use(u);
                    out.extend(rewritten);
                    extra.extend(more);
                }
                Item::Mod(mut m) => {
                    if let Some((_, inner)) = &mut m.content {
                        self.rewrite(inner);
                    }
                    out.push(Item::Mod(m));
                }
                other => out.push(other),
            }
        }
        // Declarations an import stood for go after the imports.
        let at = out.iter().take_while(|i| matches!(i, Item::Use(_))).count();
        for (offset, item) in extra.into_iter().enumerate() {
            out.insert(at + offset, item);
        }
        *items = out;
    }

    /// The Hopper imports for one `use`, and the declarations that stand
    /// for the Pinocchio names Hopper does not have.
    fn rewrite_use(&mut self, item: syn::ItemUse) -> (Vec<Item>, Vec<Item>) {
        let mut found = Vec::new();
        leaves(&item.tree, &mut Vec::new(), &mut found);
        if !found
            .iter()
            .any(|l| l.path.first().is_some_and(|f| is_root(f)))
        {
            return (vec![Item::Use(item)], Vec::new());
        }
        let attrs = &item.attrs;
        let vis = &item.vis;
        // Kept imports, grouped under their parent path in order.
        let mut groups: Vec<(Vec<String>, Vec<TokenStream>)> = Vec::new();
        let mut extra = Vec::new();
        let mut push = |parent: Vec<String>, leaf: TokenStream| match groups
            .iter_mut()
            .find(|(p, _)| *p == parent)
        {
            Some((_, list)) => list.push(leaf),
            None => groups.push((parent, vec![leaf])),
        };
        for leaf in found {
            if !leaf.path.first().is_some_and(|f| is_root(f)) {
                let (parent, last) = match &leaf.name {
                    Some(name)
                        if leaf.path.last().map(String::as_str) == Some(&name.to_string()) =>
                    {
                        (leaf.path[..leaf.path.len() - 1].to_vec(), quote!(#name))
                    }
                    Some(_) => (leaf.path.clone(), quote!(self)),
                    None => (leaf.path.clone(), quote!(*)),
                };
                let last = match &leaf.rename {
                    Some(rename) => quote!(#last as #rename),
                    None => last,
                };
                push(parent, last);
                continue;
            }
            let full = canonical(&leaf.path);
            let Some(name) = &leaf.name else {
                self.note(format!("`use {}::*` is left out: name what the program uses from it, and the port maps each name", leaf.path.join("::")));
                continue;
            };
            let local = leaf.rename.clone().unwrap_or_else(|| name.clone());
            if dropped(&full) || module_import(&full) || token::imported_away(&full) {
                continue;
            }
            if let Some((value, ty)) = number(&full, self.version) {
                let value: syn::LitInt = syn::parse_str(&format!("{value}{ty}")).expect("a number");
                let ty: syn::Ident = syn::parse_str(ty).expect("a type");
                extra.push(parse_quote!(#(#attrs)* #vis const #local: #ty = #value;));
                continue;
            }
            if let Some(text) = address(&full) {
                extra.push(parse_quote!(#(#attrs)* #vis const #local: hopper::prelude::Address = hopper::address!(#text);));
                continue;
            }
            if let Some(ty) = aliased(&full) {
                let ty: Type = syn::parse_str(ty).expect("a type");
                extra.push(parse_quote!(#(#attrs)* #vis type #local = #ty;));
                continue;
            }
            if under(&full, "pinocchio::hint") {
                self.used.insert("hint");
                let target = syn::Ident::new(&full[2], Span::call_site());
                push(
                    vec!["crate".into(), "hint".into()],
                    if local == target {
                        quote!(#target)
                    } else {
                        quote!(#target as #local)
                    },
                );
                continue;
            }
            let Some(mapped) = hopper_path(&full) else {
                let original = leaf.path.join("::");
                let path: syn::Path = syn::parse_str(&original).expect("a path");
                extra.push(parse_quote!(#(#attrs)* #vis use #path;));
                continue;
            };
            let (parent, target) = mapped.split_at(mapped.len() - 1);
            let target = syn::Ident::new(&target[0], Span::call_site());
            if target == local {
                push(parent.to_vec(), quote!(#target));
            } else {
                push(parent.to_vec(), quote!(#target as #local));
            }
        }
        let mut out = Vec::new();
        for (parent, list) in groups {
            let parent = if parent.is_empty() {
                None
            } else {
                Some(to_path(&parent))
            };
            let tree: TokenStream = match (parent, list.as_slice()) {
                (Some(parent), [one]) => quote!(#parent::#one),
                (Some(parent), many) => quote!(#parent::{#(#many),*}),
                (None, [one]) => quote!(#one),
                (None, many) => quote!({#(#many),*}),
            };
            out.push(parse_quote!(#(#attrs)* #vis use #tree;));
        }
        (out, extra)
    }
}

/// Removes each private import of a Pinocchio item that nothing in the
/// file names any more: the port rewrote every use of it. An import the
/// port wrote, under `hopper::`, loses each name that neither the file nor
/// any other file names: a macro or a call the port wrote in full. A module
/// in another file can reach this one's imports, so a name it uses stays.
/// An import through `super` or `crate` of a name the crate imported from
/// Pinocchio, `relayed`, is read the same way: the import it took the name
/// from may be gone.
fn prune_imports(
    items: &mut Vec<Item>,
    named: &BTreeSet<String>,
    elsewhere: &BTreeSet<String>,
    relayed: &BTreeSet<String>,
) {
    items.retain_mut(|item| match item {
        Item::Use(u) if matches!(u.vis, syn::Visibility::Inherited) => {
            let mut found = Vec::new();
            leaves(&u.tree, &mut Vec::new(), &mut found);
            let pinocchio = !found.is_empty()
                && found
                    .iter()
                    .all(|l| l.path.first().is_some_and(|f| is_root(f)));
            if pinocchio {
                return found
                    .iter()
                    .any(|l| bound(l).is_none_or(|name| named.contains(&name)));
            }
            match &mut u.tree {
                UseTree::Path(p) if p.ident == "hopper" => keep_named(&mut p.tree, &|name| {
                    named.contains(name) || elsewhere.contains(name)
                }),
                UseTree::Path(p) if relay(&p.ident.to_string()) => {
                    keep_named(&mut p.tree, &|name| {
                        !relayed.contains(name) || named.contains(name) || elsewhere.contains(name)
                    })
                }
                _ => true,
            }
        }
        Item::Mod(m) => {
            if let Some((_, inner)) = &mut m.content {
                prune_imports(inner, named, elsewhere, relayed);
            }
            true
        }
        _ => true,
    });
}

/// Drops each name of an import tree that `named` does not hold, and says
/// whether any is left. A glob, `self` and `_` stay: a file uses them
/// without naming them. A group left with one name loses its braces, but
/// for `self`, which is only written inside them.
fn keep_named(tree: &mut UseTree, named: &dyn Fn(&str) -> bool) -> bool {
    match tree {
        UseTree::Path(p) => keep_named(&mut p.tree, named),
        UseTree::Name(n) => n.ident == "self" || named(&n.ident.to_string()),
        UseTree::Rename(r) => r.rename == "_" || named(&r.rename.to_string()),
        UseTree::Glob(_) => true,
        UseTree::Group(g) => {
            for mut item in std::mem::take(&mut g.items) {
                if keep_named(&mut item, named) {
                    g.items.push(item);
                }
            }
            let braced = |only: &UseTree| match only {
                UseTree::Name(n) => n.ident == "self",
                UseTree::Rename(r) => r.ident == "self",
                _ => false,
            };
            match g.items.len() {
                0 => false,
                1 if !braced(&g.items[0]) => {
                    let only = g.items.pop().expect("one name is left").into_value();
                    *tree = only;
                    true
                }
                _ => true,
            }
        }
    }
}

/// The first name of every path in the file outside its imports, and every
/// name in a macro's arguments.
fn names(file: &syn::File) -> BTreeSet<String> {
    struct Names(BTreeSet<String>);
    fn tokens(stream: TokenStream, out: &mut BTreeSet<String>) {
        for tree in stream {
            match tree {
                proc_macro2::TokenTree::Ident(ident) => {
                    out.insert(ident.to_string());
                }
                proc_macro2::TokenTree::Group(group) => tokens(group.stream(), out),
                _ => {}
            }
        }
    }
    impl<'ast> Visit<'ast> for Names {
        fn visit_path(&mut self, path: &'ast syn::Path) {
            if let Some(first) = path.segments.first() {
                self.0.insert(first.ident.to_string());
            }
            visit::visit_path(self, path);
        }
        fn visit_macro(&mut self, mac: &'ast syn::Macro) {
            tokens(mac.tokens.clone(), &mut self.0);
            visit::visit_macro(self, mac);
        }
        fn visit_item_use(&mut self, _: &'ast syn::ItemUse) {}
    }
    let mut names = Names(BTreeSet::new());
    names.visit_file(file);
    names.0
}

/// The names a file may take from another module's imports: each name on a
/// path through `crate` or `super`, and every name the file uses where it
/// imports all of one of those modules.
fn reached(file: &syn::File) -> BTreeSet<String> {
    struct Reach {
        names: BTreeSet<String>,
        whole: bool,
    }
    impl<'ast> Visit<'ast> for Reach {
        fn visit_path(&mut self, path: &'ast syn::Path) {
            if path
                .segments
                .first()
                .is_some_and(|s| s.ident == "crate" || s.ident == "super")
            {
                self.names
                    .extend(path.segments.iter().map(|s| s.ident.to_string()));
            }
            visit::visit_path(self, path);
        }
        fn visit_item_use(&mut self, u: &'ast syn::ItemUse) {
            let mut found = Vec::new();
            leaves(&u.tree, &mut Vec::new(), &mut found);
            for leaf in found {
                if leaf
                    .path
                    .first()
                    .is_some_and(|f| f == "crate" || f == "super")
                {
                    match &leaf.name {
                        Some(name) => {
                            self.names.insert(name.to_string());
                        }
                        None => self.whole = true,
                    }
                }
            }
        }
    }
    let mut reach = Reach {
        names: BTreeSet::new(),
        whole: false,
    };
    reach.visit_file(file);
    if reach.whole {
        reach.names.extend(names(file));
    }
    reach.names
}

/// Paths the port left to the original's crates.
fn leftovers(file: &syn::File) -> BTreeSet<String> {
    struct Find(BTreeSet<String>);
    impl<'ast> Visit<'ast> for Find {
        fn visit_path(&mut self, path: &'ast syn::Path) {
            if path
                .segments
                .first()
                .is_some_and(|s| is_root(&s.ident.to_string()))
            {
                self.0.insert(segments(path).join("::"));
            }
            visit::visit_path(self, path);
        }
        fn visit_item_use(&mut self, u: &'ast syn::ItemUse) {
            let mut found = Vec::new();
            leaves(&u.tree, &mut Vec::new(), &mut found);
            for leaf in found {
                if leaf.path.first().is_some_and(|f| is_root(f)) {
                    self.0.insert(leaf.path.join("::"));
                }
            }
        }
    }
    let mut find = Find(BTreeSet::new());
    find.visit_file(file);
    find.0
}

/// Every function that takes the accounts or the lazy context, read from
/// the original's types before the port rewrites them.
fn handlers(file: &syn::File, krate: &Crate) -> usize {
    struct Count<'a> {
        krate: &'a Crate,
        count: usize,
    }
    impl<'ast> Visit<'ast> for Count<'_> {
        fn visit_signature(&mut self, sig: &'ast syn::Signature) {
            let takes = sig.inputs.iter().any(|i| match i {
                FnArg::Typed(t) => {
                    matches!(
                        view_kind(&t.ty, self.krate),
                        Some(Kind::Accounts | Kind::Lazy)
                    ) || is_instruction_context(&t.ty, self.krate)
                }
                FnArg::Receiver(_) => false,
            });
            if takes {
                self.count += 1;
            }
            visit::visit_signature(self, sig);
        }
    }
    let mut count = Count { krate, count: 0 };
    count.visit_file(file);
    count.count
}

/// Whether the file has a `no_std` attribute of any form.
fn no_std(attr: &syn::Attribute) -> bool {
    let text = attr.to_token_stream().to_string().replace(' ', "");
    text.starts_with("#![") && text.contains("no_std")
}

/// Helpers for `pinocchio::hint`, which Hopper does not have.
fn hint_module() -> Item {
    parse_quote! {
        /// Branch hints, as Pinocchio had them.
        #[allow(dead_code)]
        mod hint {
            #[cold]
            pub const fn cold_path() {}

            #[inline(always)]
            pub const fn likely(b: bool) -> bool {
                if !b {
                    cold_path();
                }
                b
            }

            #[inline(always)]
            pub const fn unlikely(b: bool) -> bool {
                if b {
                    cold_path();
                }
                b
            }
        }
    }
}

/// The notes on what Hopper does differently, for what the port used.
fn behavior(used: &BTreeSet<&'static str>, notes: &mut Notes, version: Version) {
    let place = "the program";
    if used.contains("rent") {
        let same = if version <= Version::Ten {
            "Where the threshold is 1.0, which is what every public cluster stores, or 2.0, as in Mollusk and older test validators, it asks for what Pinocchio asked for. Any other threshold up to 2.0 is charged as 2.0, where Pinocchio multiplied by it"
        } else {
            "Where the threshold is 1.0, which is what every public cluster stores, it asks for what Pinocchio asked for. Where it is 2.0, as in Mollusk and older test validators, it asks for the exempt minimum where Pinocchio asked for half of it. Any other threshold up to 2.0 is charged as 2.0"
        };
        notes.add(place, format!("`Rent::minimum_balance` reads the exemption threshold as well as the rate. {same}. One above 2.0, negative or NaN is charged as `u64::MAX`, which no payer can fund"));
    }
    if used.contains("rent_limit") {
        notes.add(place, "`try_minimum_balance` became `minimum_balance`, which gives a balance for any length. Pinocchio's refused a length past 10 MiB, and a rate high enough to overflow, with `InvalidArgument`");
    }
    if used.contains("minimum_balance") {
        notes.add(place, "`with_minimum_balance` became Hopper's builder with `lamports` read from `hopper::sysvar::Rent::get()`. Where the original passed the rent account, the port checks that it is the rent sysvar (`InvalidArgument`) and reads the rent with the syscall. Pinocchio also refused a rent account the program held a mutable borrow of; a syscall reads no account, so nothing is refused there");
    }
    if used.contains("sysvar_account") {
        notes.add(place, "`Rent::from_account_view` and `Clock::from_account_view` became `Rent::get()` and `Clock::get()`, which read the sysvar with a syscall, about 110 CU, where Pinocchio read the account's data. The port keeps the check that the account is the sysvar (`InvalidArgument`). Pinocchio also refused an account the program held a mutable borrow of; a syscall reads no account, so nothing is refused there");
    }
    if used.contains("close") {
        notes.add(place, "`close` refuses an account the transaction did not pass as writable, with `Immutable`. It clears the lamports, zeroes all of the data, then clears the length and the owner. Pinocchio cleared the 48-byte header only and left a read-only account to the runtime");
    }
    if used.contains("resize") {
        let checked = if version <= Version::Ten {
            "and refuses a read-only account, which Pinocchio left to the runtime"
        } else {
            "refuses a read-only account, and refuses growth past the 10 KiB the runtime allows in one instruction, which Pinocchio checked only through its `Resize` trait"
        };
        notes.add(place, format!("`resize` returns at once for an unchanged length, zero-fills what it grows, {checked}"));
    }
    if used.contains("resize_unchecked") {
        notes.add(place, "`resize_unchecked` became `resize`. Pinocchio's skipped the borrow check alone. Hopper's `resize_unchecked` also skips the growth check and the zero fill, so the port calls the checked one");
    }
    if used.contains("unsafe_resize") {
        notes.add(place, "`UnsafeResize::resize` checked nothing and returned nothing. The port calls Hopper's `resize`, which checks the borrow and the growth, and passes its error on");
    }
    if used.contains("owner") {
        let release = if version == Version::Nine {
            "0.9"
        } else {
            "0.11"
        };
        notes.add(place, format!("Pinocchio {release} lent the owner address. The port borrows a copy from `read_owner()`. Read it again after an ownership change."));
    }
    if used.contains("copied") {
        let when = if version <= Version::Nine {
            "in 0.8 and 0.9"
        } else {
            "by default from 0.11 and with the `copy` feature in 0.10"
        };
        notes.add(place, format!("Pinocchio's view is `Copy`, {when}, so `accounts[i]` copies it out of the slice. Hopper's view is not `Copy`, so the port writes `accounts[i].clone()`, which makes the same copy"));
    }
    if used.contains("find") {
        notes.add(place, "`hopper::pda::find_program_address` hashes and checks each bump in the program, where Pinocchio called the runtime's derivation syscall. The address and bump are the same; the compute cost is not, so measure it");
    }
    if used.contains("create_address") {
        if version <= Version::Nine {
            notes.add(place, "`create_program_address` failed with `Custom(1)` for an address on the curve, the code the runtime's syscall returned, and the port maps Hopper's errors to that code. A seed past 32 bytes, or more than 16 seeds, stopped the program in the syscall; Hopper refuses them, so they fail with `Custom(1)` too. `checked_create_program_address` keeps its `MaxSeedLengthExceeded`");
        } else {
            notes.add(place, "`hopper::pda::create_program_address` refuses every bad seed with `InvalidSeeds`. Pinocchio's refused a seed past 32 bytes with `MaxSeedLengthExceeded`");
        }
    }
    if used.contains("with_seed") {
        notes.add(place, "`Address::create_with_seed` became `hopper::pda::create_with_seed`, which takes the seed as bytes and returns a `ProgramError` (`MaxSeedLengthExceeded`, `IllegalOwner`) where solana-address returned an `AddressError`");
    }
    if used.contains("lamports") {
        notes.add(place, "`set_lamports` returns a `ProgramResult` in Hopper. The port passes it on with `?` where the function returns a result and ignores it where it does not: it fails only under a write gate, which a program on Hopper's raw layer does not install");
    }
    if used.contains("assign") {
        notes.add(place, "The source already calls `assign` in an unsafe block. Check write authority and end any borrow of the previous owner before the call.");
    }
    if used.contains("invoke") {
        let read_only = if version == Version::Eight {
            " 0.8 needed as many instruction accounts as views and Hopper needs as many views as instruction accounts, so pass one view for each account the instruction lists."
        } else if version <= Version::Ten {
            ""
        } else {
            " They also refuse, with `AccountBorrowFailed`, an account the instruction only reads while the program holds a mutable borrow of it, which Pinocchio 0.11 and later sent."
        };
        notes.add(place, format!("`invoke` and `invoke_signed` became `hopper::cpi::invoke_borrow_checked` and `invoke_signed_borrow_checked`, which check what Pinocchio's did: the account addresses and that no account the instruction writes is borrowed.{read_only} `hopper::cpi::invoke_signed` checks more before the call: a read-only account the instruction writes, one account in two writable places and, when no signer seeds are passed, a missing signature. It reports a wrong address as `InvalidAccountData`, where these give `InvalidArgument`"));
    }
    if used.contains("lazy_read") {
        notes.add(place, "Pinocchio before 0.12 refused the lazy context's `instruction_data()` and `program_id()` with `InvalidInstructionData` while an account was left unread. Hopper's read them at any time, so the port keeps the refusal: it checks `remaining()` first");
    }
    if used.contains("next_unchecked") {
        notes.add(place, "`next_account_unchecked()` became `next_account()`, which refuses a read past the last account where Pinocchio's read past it");
    }
    if used.contains("bounds") {
        notes.add(place, "`invoke_with_bounds` and `invoke_signed_with_bounds` are Hopper's checked forms: they refuse a missing signer, a read-only account the instruction writes and one account passed twice as writable before the call. Pinocchio left those to the runtime");
        if version <= Version::Nine {
            let bound = if version == Version::Eight {
                "0.8's bound counted the views too"
            } else {
                "0.9's counted the instruction's accounts"
            };
            notes.add(place, format!("Hopper's bound counts the views passed: more than the bound fail with `InvalidArgument`. {bound}. A view whose address is not the instruction account's fails with `InvalidAccountData`, where Pinocchio's failed with `InvalidArgument`"));
        }
    }
    if used.contains("slice_invoke") {
        notes.add(place, "`slice_invoke` and `slice_invoke_signed` became `hopper::cpi::invoke_with_bounds::<64>` and `invoke_signed_with_bounds::<64>`, bounded by the 64 accounts Pinocchio's were");
    }
    if used.contains("lamport_borrows") {
        notes.add(place, "Pinocchio 0.8 and 0.9 lent the lamports behind a borrow guard and refused a second mutable guard on them with `AccountBorrowFailed`. Hopper reads them with `lamports()` and writes them with `set_lamports(..)`, with no guard, so a transfer between two views of one account passed twice no longer fails there. If the program relied on that, compare the addresses first and return `AccountBorrowFailed`");
    }
    if used.contains("unchecked") {
        notes.add(place, "Hopper's `invoke_unchecked` and `invoke_signed_unchecked` return a `ProgramResult`, always `Ok` on chain, where Pinocchio's returned nothing. Add `?` where the compiler asks for it");
    }
    if used.contains("assume_account") {
        notes.add(place, "the lazy context resolves an account passed twice to its first view, so `next_account()?` takes the place of `next_account()?.assume_account()`. Pinocchio panicked on a duplicate there; check for one yourself if the program relied on that");
    }
    if used.contains("table_entry") {
        notes.add(place, "the entrypoint is `hopper::fast_entrypoint!`, the one a Hopper program gets. It takes the accounts from the table the loader writes after the program id instead of walking every account record, as Pinocchio's did. Mainnet-beta, devnet, testnet and current test validators write the table. A test runtime that passes the instruction pointer and writes no table fails there: build with the `account-walk` feature of `hopper` to walk the records instead");
    }
    if used.contains("lazy") {
        notes.add(place, "the lazy handler takes `&mut LazyContext` where Pinocchio passed `InstructionContext` by value, and `remaining()` counts in `usize`, so the port converts it to `u64`. A `MaybeAccount` match has no Hopper form: a duplicate comes back as the earlier view");
    }
    if used.contains("allocator") {
        notes.add(place, "Hopper keeps the first 20 KiB of the heap for its own state, so an allocator sees about 12 KiB of the 32 KiB a transaction gets by default. Pinocchio's allocator saw all of it. A program that allocates more asks for a larger heap with `RequestHeapFrame`");
    }
    if used.contains("std_panic") {
        notes.add(place, "Pinocchio's `default_panic_handler!` logged the panicking file from a `std` program. The port builds without `std` on chain and installs `hopper::nostd_panic_handler!()`, which logs the file, line and column with the `panic-location` feature, turned on here");
    } else if used.contains("panic") {
        notes.add(place, "the panic handler logs the file, line and column with Hopper's `panic-location` feature, which the port turns on, as Pinocchio's did");
    }
    if used.contains("token") {
        notes.add(place, "Hopper's token builders check before the call what Pinocchio left to the runtime and the token program. `invoke()`, and `invoke_on` without PDA seeds, refuse an authority or multisig signer that did not sign (`MissingRequiredSignature`), and the multisig form a read-only account in a writable role (`Immutable`). Every builder refuses one account in two writable roles. That includes a transfer to the account it comes from, which SPL Token accepts as a no-op and Hopper refuses with `AccountBorrowFailed`. Builders also refuse, with `AccountBorrowFailed`, an account they pass read-only, such as the authority, the mint or a multisig signer, while the program holds a mutable borrow of it; pinocchio-token checked the writable ones alone");
    }
    if used.contains("token_multisig") {
        notes.add(place, "Hopper's `InitializeMultisig` and `InitializeMultisig2` refuse, before the call, an `m` of 0, no signers, more than 11 signers, or an `m` above their number, with `InvalidArgument`. Pinocchio sent them, and SPL Token refused them");
    }
    if used.contains("token_mint") {
        notes.add(place, "Hopper's `InitializeMint2::invoke` refuses, before the call, a mint the chosen token program does not own (`IncorrectProgramId`) and a read-only mint (`InvalidArgument`). Pinocchio sent both, and the runtime or the token program refused them");
    }
    if used.contains("token_unverified") {
        notes.add(place, "`invoke_with_unverified_program` became `invoke_on`, which checks the program first: it takes SPL Token or Token-2022 alone and refuses any other with `IncorrectProgramId`, where Pinocchio sent the instruction to the address it was given");
    }
    if used.contains("token_rent") {
        notes.add(place, "Hopper's `SyncNative` sends the native account alone, as SPL Token reads it, so the port leaves out the rent account the original could pass");
    }
    if used.contains("legacy_token") {
        notes.add(place, "Hopper keeps `Transfer`, `MintTo`, `Burn` and `Approve` behind its `legacy-token-instructions` feature and marks them deprecated in favor of the checked forms, which also check the mint and its decimals. The port turns the feature on and allows the deprecation in lib.rs");
    }
    if used.contains("no_allocator") {
        notes.add(place, "`hopper::no_allocator!()` aborts on an allocation and reports no location. Pinocchio's panicked; its handler dropped the message and reported the panic's location, a line in Pinocchio's own source. Hopper's does not write Pinocchio's `allocate_unchecked`");
    }
}

/// Whether the crate names Pinocchio the way 0.8 and 0.9 did, through
/// `account_info`, `pubkey`, `program_error` or `pinocchio-pubkey`.
fn legacy_spelling(files: &[&syn::File]) -> bool {
    struct Find(bool);
    fn legacy(path: &[String]) -> bool {
        match path {
            [root, ..] if root == "pinocchio_pubkey" => true,
            [root, module, ..] if root == "pinocchio" => {
                matches!(
                    module.as_str(),
                    "account_info" | "pubkey" | "program_error" | "program" | "lazy_entrypoint"
                )
            }
            _ => false,
        }
    }
    impl<'ast> Visit<'ast> for Find {
        fn visit_path(&mut self, path: &'ast syn::Path) {
            if legacy(&segments(path)) {
                self.0 = true;
            }
            visit::visit_path(self, path);
        }
        fn visit_item_use(&mut self, u: &'ast syn::ItemUse) {
            let mut found = Vec::new();
            leaves(&u.tree, &mut Vec::new(), &mut found);
            if found.iter().any(|leaf| legacy(&leaf.path)) {
                self.0 = true;
            }
        }
    }
    let mut find = Find(false);
    for file in files {
        find.visit_file(file);
    }
    find.0
}

/// The names the crate gives items of its own, and the names it imports
/// from crates other than Pinocchio's.
fn own_names(items: &[Item], out: &mut BTreeSet<String>) {
    for item in items {
        let ident = match item {
            Item::Struct(s) => Some(&s.ident),
            Item::Enum(e) => Some(&e.ident),
            Item::Union(u) => Some(&u.ident),
            Item::Type(t) => Some(&t.ident),
            Item::Trait(t) => Some(&t.ident),
            Item::Fn(f) => Some(&f.sig.ident),
            Item::Const(c) => Some(&c.ident),
            Item::Static(s) => Some(&s.ident),
            Item::Mod(m) => {
                if let Some((_, inner)) = &m.content {
                    own_names(inner, out);
                }
                Some(&m.ident)
            }
            Item::Use(u) => {
                let mut found = Vec::new();
                leaves(&u.tree, &mut Vec::new(), &mut found);
                for leaf in found {
                    if !leaf.path.first().is_some_and(|f| is_root(f)) {
                        out.extend(bound(&leaf));
                    }
                }
                None
            }
            _ => None,
        };
        out.extend(ident.map(ToString::to_string));
    }
}

/// Whether a struct derives a trait of another crate, such as bytemuck's
/// `Pod` or borsh's: Hopper's `Address` implements none of them.
fn foreign_derive(attrs: &[syn::Attribute]) -> bool {
    const STD: &[&str] = &[
        "Clone",
        "Copy",
        "Debug",
        "Default",
        "PartialEq",
        "Eq",
        "PartialOrd",
        "Ord",
        "Hash",
    ];
    attrs
        .iter()
        .filter(|a| a.path().is_ident("derive"))
        .any(|attr| {
            let mut foreign = false;
            let _ = attr.parse_nested_meta(|meta| {
                let name = meta
                    .path
                    .segments
                    .last()
                    .map(|s| s.ident.to_string())
                    .unwrap_or_default();
                if meta.path.segments.len() > 1 || !STD.contains(&name.as_str()) {
                    foreign = true;
                }
                Ok(())
            });
            foreign
        })
}

/// 0.8 and 0.9 named the view `AccountInfo` and the address `Pubkey`, a
/// `[u8; 32]`. The port renames both where they name Pinocchio's, so the
/// rest of it reads the program as 0.10 code and writes Hopper's names. A
/// name the crate already uses for something of its own is not taken, and
/// a field of a struct that derives another crate's trait keeps its bytes.
fn legacy_names(files: &mut [(PathBuf, syn::File, String, Option<Span>)]) {
    let mut krate = Crate::default();
    for (_, file, ..) in files.iter() {
        krate.learn(&file.items);
    }
    let mut own = BTreeSet::new();
    for (_, file, ..) in files.iter() {
        own_names(&file.items, &mut own);
    }
    let renames: Vec<(&'static str, &'static str)> =
        [("AccountInfo", "AccountView"), ("Pubkey", "Address")]
            .into_iter()
            .filter(|(_, to)| !own.contains(*to))
            .collect();

    fn target(to: &str) -> [&'static str; 2] {
        if to == "AccountView" {
            ["solana_account_view", "AccountView"]
        } else {
            ["solana_address", "Address"]
        }
    }
    fn is_pubkey(ty: &Type, krate: &Crate) -> bool {
        matches!(ty, Type::Path(p) if p.qself.is_none()
            && krate.pinocchio_path(&segments(&p.path)).is_some_and(|c| c == ["solana_address", "Address"]))
    }
    fn rename_use(
        tree: &mut UseTree,
        prefix: &mut Vec<String>,
        renames: &[(&'static str, &'static str)],
    ) {
        let rename = |ident: &mut syn::Ident, prefix: &[String]| {
            for (from, to) in renames {
                if ident == from {
                    let mut path = prefix.to_vec();
                    path.push((*from).to_owned());
                    if canonical(&path) == target(to) {
                        *ident = syn::Ident::new(to, ident.span());
                    }
                }
            }
        };
        match tree {
            UseTree::Path(p) => {
                prefix.push(p.ident.to_string());
                rename_use(&mut p.tree, prefix, renames);
                prefix.pop();
            }
            UseTree::Name(n) => rename(&mut n.ident, prefix),
            UseTree::Rename(r) => rename(&mut r.ident, prefix),
            UseTree::Group(g) => {
                for item in g.items.iter_mut() {
                    rename_use(item, prefix, renames);
                }
            }
            UseTree::Glob(_) => {}
        }
    }
    /// `use super::AccountInfo;` takes the name another module imported
    /// from Pinocchio. That import is renamed, and every path that names it
    /// through the crate's imports, so this one is too.
    fn rename_relayed(
        tree: &mut UseTree,
        prefix: &mut Vec<String>,
        krate: &Crate,
        renames: &[(&'static str, &'static str)],
    ) {
        let relayed = prefix.first().is_some_and(|f| relay(f));
        let rename = |ident: &mut syn::Ident| {
            for (from, to) in renames {
                if ident == from
                    && krate
                        .pinocchio_path(&[(*from).to_owned()])
                        .is_some_and(|c| c == target(to))
                {
                    *ident = syn::Ident::new(to, ident.span());
                }
            }
        };
        match tree {
            UseTree::Path(p) => {
                prefix.push(p.ident.to_string());
                rename_relayed(&mut p.tree, prefix, krate, renames);
                prefix.pop();
            }
            UseTree::Name(n) if relayed => rename(&mut n.ident),
            UseTree::Rename(r) if relayed => rename(&mut r.ident),
            UseTree::Group(g) => {
                for item in g.items.iter_mut() {
                    rename_relayed(item, prefix, krate, renames);
                }
            }
            _ => {}
        }
    }
    struct Rename<'a> {
        krate: &'a Crate,
        renames: &'a [(&'static str, &'static str)],
    }
    impl VisitMut for Rename<'_> {
        fn visit_path_mut(&mut self, path: &mut syn::Path) {
            visit_mut::visit_path_mut(self, path);
            let names = segments(path);
            for at in 0..names.len() {
                for (from, to) in self.renames {
                    if names[at] == *from
                        && self
                            .krate
                            .pinocchio_path(&names[..=at])
                            .is_some_and(|c| c == target(to))
                    {
                        let segment = &mut path.segments[at];
                        segment.ident = syn::Ident::new(to, segment.ident.span());
                    }
                }
            }
        }
        fn visit_item_use_mut(&mut self, u: &mut syn::ItemUse) {
            let mut found = Vec::new();
            leaves(&u.tree, &mut Vec::new(), &mut found);
            if found
                .iter()
                .any(|l| l.path.first().is_some_and(|f| is_root(f)))
            {
                rename_use(&mut u.tree, &mut Vec::new(), self.renames);
            } else {
                rename_relayed(&mut u.tree, &mut Vec::new(), self.krate, self.renames);
            }
        }
        fn visit_item_struct_mut(&mut self, s: &mut syn::ItemStruct) {
            if foreign_derive(&s.attrs) {
                for field in s.fields.iter_mut() {
                    keep_bytes(&mut field.ty, self.krate);
                }
            }
            visit_mut::visit_item_struct_mut(self, s);
        }
        fn visit_macro_mut(&mut self, mac: &mut syn::Macro) {
            visit_mut::visit_macro_mut(self, mac);
            let Ok(mut args) = mac.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated)
            else {
                return;
            };
            let before = args.to_token_stream().to_string();
            for arg in args.iter_mut() {
                self.visit_expr_mut(arg);
            }
            if args.to_token_stream().to_string() != before {
                mac.tokens = args.to_token_stream();
            }
        }
    }
    /// A `Pubkey` field, or an array of them, as the bytes it was.
    fn keep_bytes(ty: &mut Type, krate: &Crate) {
        match ty {
            Type::Array(a) => keep_bytes(&mut a.elem, krate),
            other if is_pubkey(other, krate) => *other = parse_quote!([u8; 32]),
            _ => {}
        }
    }
    let mut rename = Rename {
        krate: &krate,
        renames: &renames,
    };
    for (_, file, ..) in files.iter_mut() {
        rename.visit_file_mut(file);
    }
}

/// Translates a Pinocchio crate.
pub fn translate(
    src: &Path,
    parsed: Vec<(PathBuf, syn::File, String, Option<Span>)>,
    release: Option<Version>,
) -> Result<Translation, String> {
    let mut parsed = parsed;
    // With no version to go on, a program that names `account_info` or
    // `pubkey` was written for 0.9 or 0.8, whose items the port reads as
    // 0.9's.
    let inferred = release.is_none()
        && legacy_spelling(&parsed.iter().map(|(_, f, ..)| f).collect::<Vec<_>>());
    let version = release.unwrap_or(if inferred {
        Version::Nine
    } else {
        Version::Twelve
    });
    if version <= Version::Nine {
        legacy_names(&mut parsed);
    }
    let mut krate = Crate::default();
    for (_, file, ..) in &parsed {
        krate.learn(&file.items);
    }
    for (_, file, ..) in &parsed {
        krate.learn_types(&file.items);
    }
    krate.finish();
    let mut notes = Notes::default();
    let mut required = 0;
    let mut used = BTreeSet::new();
    let mut files = Vec::new();
    let mut handled = 0;
    let mut std = false;
    // What each file takes from another module's imports, read before the
    // port: an import the port wrote another file reaches stays.
    let originally: Vec<BTreeSet<String>> =
        parsed.iter().map(|(_, file, ..)| reached(file)).collect();
    let relayed: BTreeSet<String> = krate.imports.keys().cloned().collect();
    for (index, (relative, mut file, body, reference)) in parsed.into_iter().enumerate() {
        let place = relative.display().to_string().replace('\\', "/");
        handled += handlers(&file, &krate);
        Items {
            krate: &krate,
            version,
            place: place.clone(),
            notes: &mut notes,
            used: &mut used,
        }
        .rewrite(&mut file.items);
        let mut port = Port {
            krate: &krate,
            version,
            place: place.clone(),
            notes: &mut notes,
            used: &mut used,
            scopes: vec![BTreeMap::new()],
            results: Vec::new(),
            unsafe_depth: 0,
            in_condition: 0,
            closure_items: None,
            made_safe: 0,
            impl_lifetime: None,
            changed: BTreeSet::new(),
            outputs: Vec::new(),
            tail: false,
        };
        for item in &mut file.items {
            port.visit_item_mut(item);
        }
        port.pop_scope();
        let named = names(&file);
        let elsewhere: BTreeSet<String> = originally
            .iter()
            .enumerate()
            .filter(|(at, _)| *at != index)
            .flat_map(|(_, names)| names.iter().cloned())
            .collect();
        prune_imports(&mut file.items, &named, &elsewhere, &relayed);
        if relative == Path::new("lib.rs") {
            std = !file.attrs.iter().any(no_std);
            file.attrs.retain(|attr| !no_std(attr));
            file.attrs
                .push(parse_quote!(#![cfg_attr(target_os = "solana", no_std)]));
            if krate.hint
                && !file
                    .items
                    .iter()
                    .any(|i| matches!(i, Item::Mod(m) if m.ident == "hint"))
            {
                file.items.push(hint_module());
            }
        }
        for path in leftovers(&file) {
            let full = canonical(&path.split("::").map(str::to_owned).collect::<Vec<_>>());
            let hint = HINTS
                .iter()
                .find(|(from, _)| under(&full, from))
                .map(|(_, hint)| format!(". {hint}"))
                .unwrap_or_default();
            notes.add(&place, format!("`{path}` is left as written: Hopper has no counterpart the translator knows. Port it by hand{hint}"));
        }
        required += notes.emit_required(&mut file);
        let printed = attribute_tokens(&print(&file, &place)?);
        let printed = layout::generics(&layout::chains(&layout::macros(&printed)));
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
    if handled == 0 {
        return Err(format!(
            "no function under {} takes the accounts: a Pinocchio program's entrypoint calls one that takes `&[AccountInfo]` (0.8 and 0.9), `&[AccountView]` (0.10), `&mut [AccountView]` (0.11 and later) or a lazy `InstructionContext`",
            src.display()
        ));
    }
    if inferred {
        notes.add("Cargo.toml", "the translator found no Pinocchio version in the lock file or the manifest. The program names `account_info` or `pubkey` as Pinocchio 0.8 and 0.9 did, so it read the program as 0.9. Where it was written for 0.8, check each `owner()` the port rewrote: 0.8's was unsafe");
    } else if release.is_none() {
        notes.add("Cargo.toml", "the translator found no Pinocchio version in the lock file or the manifest, so it read the program as Pinocchio 0.12. Where the program was written for 0.10 or 0.11, check each `owner()` and `assign()` the port rewrote, and the lazy context's `instruction_data()` and `program_id()`");
    }
    if std {
        notes.add("lib.rs", "the original built with `std`. The port builds without it on chain, as Hopper programs do: write `alloc::` or `core::` where the compiler names a `std` item, and add `extern crate alloc;` if the program allocates");
    }
    behavior(&used, &mut notes, version);
    let mut features = BTreeSet::new();
    if used.contains("panic") {
        features.insert("panic-location");
    }
    if used.contains("legacy_token") {
        features.insert("legacy-token-instructions");
        let attribute = "#![cfg_attr(target_os = \"solana\", no_std)]\n";
        if let Some((_, text)) = files
            .iter_mut()
            .find(|(path, _)| path == Path::new("lib.rs"))
        {
            if let Some(at) = text.find(attribute) {
                text.insert_str(at + attribute.len(), "#![allow(deprecated)]\n");
            }
        }
    }
    features.extend(notes.features.iter().copied());
    Ok(Translation {
        files,
        notes: notes.lines,
        required,
        handlers: handled,
        features: features.into_iter().map(str::to_owned).collect(),
        pinocchio: Some(match version {
            Version::Eight | Version::Nine => Views::Info,
            Version::Ten => Views::Shared,
            Version::Eleven | Version::Twelve => Views::Exclusive,
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn squeeze(text: &str) -> String {
        let bare: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        bare.replace(",)", ")")
            .replace(",}", "}")
            .replace(",]", "]")
    }

    #[track_caller]
    fn has(text: &str, piece: &str) {
        assert!(
            squeeze(text).contains(squeeze(piece).trim_end_matches(',')),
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
    fn noted(translation: &Translation, piece: &str) {
        assert!(
            translation.notes.iter().any(|n| n.contains(piece)),
            "no note with `{piece}` in {:#?}",
            translation.notes
        );
    }

    /// Ports one `lib.rs` as the given release. The port parses back.
    fn port(source: &str, release: Option<Version>) -> (Translation, String) {
        let file = syn::parse_file(source).expect("the fixture parses");
        let reference = file.to_token_stream().into_iter().next().map(|t| t.span());
        let translation = translate(
            Path::new("src"),
            vec![(PathBuf::from("lib.rs"), file, source.to_owned(), reference)],
            release,
        )
        .expect("ported");
        let text = translation.files[0].1.clone();
        if let Err(e) = syn::parse_file(&text) {
            panic!("the port does not parse back: {e}\n{text}");
        }
        (translation, text)
    }

    /// A meter: each owner keeps one account that counts readings and
    /// holds lamports the owner can take back.
    const METER: &str = r#"
#![no_std]

use pinocchio::{
    account::AccountView,
    address::Address,
    error::{ProgramError, ProgramResult},
    instruction::cpi::{Seed, Signer},
    nostd_panic_handler, no_allocator, program_entrypoint,
    sysvars::{clock::Clock, rent::Rent, Sysvar},
};
use pinocchio_system::instructions::{CreateAccount, Transfer};

program_entrypoint!(dispatch);
no_allocator!();
nostd_panic_handler!();

const METER_SEED: &[u8] = b"meter";
/// owner, readings, last reading, bump
const METER_LEN: usize = 49;
const SYSTEM: Address = Address::new_from_array([0; 32]);

pub struct Reading<'a> {
    pub owner: &'a mut AccountView,
    pub meter: &'a mut AccountView,
}

impl<'a> TryFrom<&'a mut [AccountView]> for Reading<'a> {
    type Error = ProgramError;

    fn try_from(accounts: &'a mut [AccountView]) -> Result<Self, ProgramError> {
        let [owner, meter, ..] = accounts else {
            return Err(ProgramError::NotEnoughAccountKeys);
        };
        Ok(Self { owner, meter })
    }
}

fn dispatch(program_id: &Address, accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    match data.split_first() {
        Some((0, rest)) => open(program_id, accounts, rest),
        Some((1, _)) => read(program_id, accounts),
        Some((2, rest)) => fund(accounts, rest),
        Some((3, rest)) => drain(program_id, accounts, rest),
        _ => Err(ProgramError::InvalidInstructionData),
    }
}

fn open(program_id: &Address, accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    let [owner, meter, system] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    let &[bump] = data else {
        return Err(ProgramError::InvalidInstructionData);
    };
    if system.address() != &SYSTEM {
        return Err(ProgramError::IncorrectProgramId);
    }
    let bump_bytes = [bump];
    let seeds = [
        Seed::from(METER_SEED),
        Seed::from(owner.address().as_ref()),
        Seed::from(&bump_bytes),
    ];
    CreateAccount {
        from: owner,
        to: &mut *meter,
        lamports: Rent::get()?.try_minimum_balance(METER_LEN)?,
        space: METER_LEN as u64,
        owner: program_id,
    }
    .invoke_signed(&[Signer::from(&seeds)])?;
    let mut bytes = meter.try_borrow_mut()?;
    bytes[..32].copy_from_slice(owner.address().as_ref());
    bytes[48] = bump;
    Ok(())
}

fn read(program_id: &Address, accounts: &mut [AccountView]) -> ProgramResult {
    let Reading { owner, meter } = Reading::try_from(accounts)?;
    if !owner.is_signer() {
        return Err(ProgramError::MissingRequiredSignature);
    }
    if meter.owner() != *program_id {
        return Err(ProgramError::IncorrectProgramId);
    }
    let now = Clock::get()?.unix_timestamp;
    let mut bytes = meter.try_borrow_mut()?;
    if &bytes[..32] != owner.address().as_ref() {
        return Err(ProgramError::IncorrectAuthority);
    }
    let readings = u64::from_le_bytes(bytes[32..40].try_into().unwrap()) + 1;
    bytes[32..40].copy_from_slice(&readings.to_le_bytes());
    bytes[40..48].copy_from_slice(&now.to_le_bytes());
    Ok(())
}

fn fund(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    let [owner, meter, _system] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    let lamports = u64::from_le_bytes(data.try_into().map_err(|_| ProgramError::InvalidInstructionData)?);
    Transfer { from: owner, to: meter, lamports }.invoke()
}

fn drain(program_id: &Address, accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    let (owner, rest) = accounts
        .split_first_mut()
        .ok_or(ProgramError::NotEnoughAccountKeys)?;
    let meter = rest.first_mut().ok_or(ProgramError::NotEnoughAccountKeys)?;
    let amount = u64::from_le_bytes(data.try_into().map_err(|_| ProgramError::InvalidInstructionData)?);
    let bump = meter.try_borrow()?[48];
    let expected = Address::create_program_address(
        &[METER_SEED, owner.address().as_ref(), &[bump]],
        program_id,
    )?;
    if meter.address() != &expected {
        return Err(ProgramError::InvalidSeeds);
    }
    // Lamports move without a transfer: the program owns the meter.
    meter.set_lamports(meter.lamports() - amount);
    owner.set_lamports(owner.lamports() + amount);
    if meter.lamports() == 0 {
        meter.close()?;
    }
    Ok(())
}
"#;

    #[test]
    fn a_pinocchio_program_becomes_the_same_program_on_hopper() {
        let (translation, text) = port(METER, Some(Version::Twelve));
        // The entrypoint, allocator and panic handler.
        has(&text, "#![cfg_attr(target_os = \"solana\", no_std)]");
        lacks(&text, "#![no_std]");
        has(&text, "hopper::fast_entrypoint!(dispatch); hopper::no_allocator!(); hopper::nostd_panic_handler!();");
        // Each import names Hopper's item of the same name.
        has(
            &text,
            "use hopper::prelude::{AccountView, Address, ProgramError, ProgramResult};",
        );
        has(&text, "use hopper::cpi::{Seed, Signer};");
        has(&text, "use hopper::sysvar::{Clock, Rent};");
        has(&text, "use hopper::system::{CreateAccount, Transfer};");
        lacks(&text, "Sysvar");
        lacks(&text, "pinocchio");
        // Views are shared, and a view in a struct names its lifetime.
        has(&text, "pub owner: &'a AccountView<'a>,");
        has(
            &text,
            "impl<'a> TryFrom<&'a [AccountView<'a>]> for Reading<'a>",
        );
        has(
            &text,
            "fn try_from(accounts: &'a [AccountView<'a>]) -> Result<Self, ProgramError>",
        );
        has(&text, "fn dispatch(program_id: &Address, accounts: &[AccountView], data: &[u8]) -> ProgramResult");
        has(&text, "to: meter,");
        has(&text, "accounts.split_first()");
        has(&text, "rest.first()");
        lacks(&text, "&mut");
        // The address's bytes, the rent, the owner and the derivation.
        has(&text, "Seed::from(owner.address().as_array().as_slice())");
        has(
            &text,
            "bytes[..32].copy_from_slice(owner.address().as_array().as_slice());",
        );
        has(
            &text,
            "&bytes[..32] != owner.address().as_array().as_slice()",
        );
        has(&text, "lamports: Rent::get()?.minimum_balance(METER_LEN),");
        has(&text, "if meter.read_owner() != *program_id");
        has(&text, "hopper::pda::create_program_address(&[METER_SEED, owner.address().as_array().as_slice(), &[bump]], program_id)?");
        noted(
            &translation,
            "`try_minimum_balance` became `minimum_balance`",
        );
        noted(&translation, "refuses every bad seed with `InvalidSeeds`");
        // Setting lamports can fail in Hopper.
        has(&text, "meter.set_lamports(meter.lamports() - amount)?;");
        has(&text, "owner.set_lamports(owner.lamports() + amount)?;");
        // Comments stay.
        has(
            &text,
            "// Lamports move without a transfer: the program owns the meter.",
        );
        assert_eq!(translation.handlers, 6, "{text}");
        assert_eq!(translation.pinocchio, Some(Views::Exclusive));
        assert_eq!(translation.features, ["panic-location"]);
        noted(
            &translation,
            "`Rent::minimum_balance` reads the exemption threshold",
        );
        noted(
            &translation,
            "`close` refuses an account the transaction did not pass as writable",
        );
        assert!(
            !translation
                .notes
                .iter()
                .any(|n| n.contains("left as written")),
            "{:#?}",
            translation.notes
        );
    }

    #[test]
    fn the_owner_is_read_the_way_each_release_returned_it() {
        let source = r#"
use pinocchio::{account::AccountView, address::Address, error::ProgramError, ProgramResult};
pinocchio::program_entrypoint!(check);
fn check(program_id: &Address, accounts: &mut [AccountView], _data: &[u8]) -> ProgramResult {
    let [account] = accounts else { return Err(ProgramError::NotEnoughAccountKeys) };
    if account.owner() != program_id {
        return Err(ProgramError::IncorrectProgramId);
    }
    account.assign(program_id);
    Ok(())
}
"#;
        let (translation, text) = port(source, Some(Version::Eleven));
        has(&text, "if &account.read_owner() != program_id");
        has(&text, "hopper::fast_entrypoint!(check);");
        noted(&translation, "borrows a copy");
        let (translation, text) = port(source, Some(Version::Twelve));
        has(&text, "if account.read_owner() != program_id");
        has(&text, "account.assign(program_id);");
        lacks(&text, "unsafe { account.assign");
        has(&text, "compile_error!");
        assert_eq!(translation.required, 1);
        noted(&translation, "Build blocked");
        let ten = source
            .replace(
                "account.owner() != program_id",
                "unsafe { account.owner() } != program_id",
            )
            .replace(
                "account.assign(program_id);",
                "unsafe { account.assign(program_id) };",
            )
            .replace("&mut [AccountView]", "&[AccountView]");
        let (_, text) = port(&ten, Some(Version::Ten));
        has(&text, "unsafe { account.owner() } != program_id");
        has(&text, "unsafe { account.assign(program_id) };");
        lacks(&text, "unsafe { unsafe");
        let (translation, text) = port(source, None);
        has(&text, "if account.read_owner() != program_id");
        noted(&translation, "found no Pinocchio version");
    }

    #[test]
    fn the_runtime_macros_become_one_set_of_hopper_macros() {
        let source = r#"
use pinocchio::{entrypoint, AccountView, Address, ProgramResult, MAX_TX_ACCOUNTS};
entrypoint!(process, { MAX_TX_ACCOUNTS });
pub fn process(_id: &Address, accounts: &mut [AccountView], _data: &[u8]) -> ProgramResult {
    if pinocchio::hint::unlikely(accounts.len() > MAX_TX_ACCOUNTS) {
        return Ok(());
    }
    solana_program_log::log("ok");
    Ok(())
}
"#;
        let (translation, text) = port(source, Some(Version::Twelve));
        has(
            &text,
            "hopper::fast_entrypoint!(process, { MAX_TX_ACCOUNTS });",
        );
        assert!(!text.contains("program_entrypoint"), "{text}");
        noted(
            &translation,
            "takes the accounts from the table the loader writes",
        );
        has(&text, "hopper::default_allocator!(heap = 256 * 1024);");
        has(&text, "hopper::nostd_panic_handler!();");
        has(&text, "const MAX_TX_ACCOUNTS: usize = 255usize;");
        has(
            &text,
            "use hopper::prelude::{AccountView, Address, ProgramResult};",
        );
        has(
            &text,
            "if crate::hint::unlikely(accounts.len() > MAX_TX_ACCOUNTS)",
        );
        has(&text, "mod hint {");
        has(&text, "hopper::msg!(\"ok\");");
        noted(&translation, "the original built with `std`");
        noted(&translation, "Hopper keeps the first 20 KiB of the heap");
        noted(&translation, "`default_panic_handler!`");
    }

    #[test]
    fn system_builders_take_hoppers_field_names() {
        let source = r#"
#![no_std]
use pinocchio::{AccountView, Address, ProgramResult};
use pinocchio_system::instructions::{CreateAccountWithSeed, CreateAccountAllowPrefund, Funding, WithdrawNonceAccount};
pinocchio::program_entrypoint!(run);
pinocchio::no_allocator!();
pinocchio::nostd_panic_handler!();
fn run(id: &Address, accounts: &mut [AccountView], _data: &[u8]) -> ProgramResult {
    let [payer, account, nonce, rent, recent, ..] = accounts else { return Ok(()) };
    let seed = "vault";
    CreateAccountWithSeed { from: payer, to: account, base: None, seed, lamports: 1, space: 8, owner: id }.invoke()?;
    CreateAccountAllowPrefund { to: account, space: 8, owner: id, funding: Some(Funding { from: payer, lamports: 5 }) }.invoke()?;
    WithdrawNonceAccount {
        account: nonce,
        recipient: payer,
        recent_blockhashes_sysvar: recent,
        rent_sysvar: rent,
        authority: payer,
        lamports: 1,
    }
    .invoke()
}
"#;
        let (_, text) = port(source, Some(Version::Twelve));
        has(&text, "use hopper::system::{CreateAccountWithSeed, CreateAccountAllowPrefund, WithdrawNonceAccount};");
        has(&text, "CreateAccountWithSeed { from: payer, to: account, base: payer, seed: seed.as_bytes(), lamports: 1, space: 8, owner: id }");
        has(&text, "funding: Some((payer, 5))");
        has(&text, "nonce: nonce, to: payer, recent_blockhashes: recent, rent: rent, authority: payer, lamports: 1");
        lacks(&text, "Funding");
    }

    #[test]
    fn the_lazy_context_is_lent() {
        let source = r#"
#![no_std]
use pinocchio::{entrypoint::InstructionContext, lazy_program_entrypoint, ProgramResult, error::ProgramError};
lazy_program_entrypoint!(process);
pinocchio::no_allocator!();
pinocchio::nostd_panic_handler!();
fn process(mut context: InstructionContext) -> ProgramResult {
    let payer = context.next_account()?.assume_account();
    if context.remaining() != 0 {
        return Err(ProgramError::InvalidArgument);
    }
    let data = context.instruction_data()?;
    if !payer.is_signer() || data.is_empty() {
        return Err(ProgramError::MissingRequiredSignature);
    }
    Ok(())
}
"#;
        let (translation, text) = port(source, Some(Version::Eleven));
        has(&text, "hopper::lazy_entrypoint!(process);");
        has(
            &text,
            "fn process(context: &mut hopper::prelude::LazyContext<'_, '_>) -> ProgramResult",
        );
        has(&text, "let payer = context.next_account()?;");
        has(&text, "if (context.remaining() as u64) != 0");
        // 0.11 refused the data while an account was left unread, and the
        // port keeps the refusal.
        has(&text, "let data = (if context.remaining() != 0 { Err(hopper::prelude::ProgramError::InvalidInstructionData) } else { Ok(context.instruction_data()) })?;");
        lacks(&text, "InstructionContext");
        noted(
            &translation,
            "the lazy context resolves an account passed twice",
        );
        noted(&translation, "so the port keeps the refusal");
        assert_eq!(translation.handlers, 1);

        // 0.12 reads the data at any time, as Hopper does.
        let twelve = source.replace("context.instruction_data()?", "context.instruction_data()");
        let (translation, text) = port(&twelve, Some(Version::Twelve));
        has(&text, "let data = context.instruction_data();");
        assert!(
            !translation
                .notes
                .iter()
                .any(|n| n.contains("keeps the refusal")),
            "{:#?}",
            translation.notes
        );
    }

    #[test]
    fn what_has_no_counterpart_is_named() {
        let source = r#"
use pinocchio::{AccountView, Address, ProgramResult};
use pinocchio::sysvars::fees::Fees;
pinocchio::program_entrypoint!(run);
fn run(_id: &Address, accounts: &mut [AccountView], _data: &[u8]) -> ProgramResult {
    let _ = accounts[0].data_ptr();
    let _ = core::mem::size_of::<Fees>();
    Ok(())
}
"#;
        let (translation, text) = port(source, Some(Version::Twelve));
        has(&text, "use pinocchio::sysvars::fees::Fees;");
        noted(
            &translation,
            "`pinocchio::sysvars::fees::Fees` is left as written",
        );
        noted(
            &translation,
            "`data_ptr()` on an account view has no Hopper counterpart",
        );

        // An import the program never used has nothing to port, so it goes.
        let unused = source.replace("    let _ = core::mem::size_of::<Fees>();\n", "");
        let (translation, text) = port(&unused, Some(Version::Twelve));
        lacks(&text, "Fees");
        assert!(
            !translation.notes.iter().any(|note| note.contains("Fees")),
            "{:#?}",
            translation.notes
        );
    }

    /// A tip jar: anyone tips tokens in, and its keeper sweeps them out,
    /// closes it or hands it on.
    const TIP_JAR: &str = r#"
#![no_std]
use pinocchio::{error::ProgramError, AccountView, Address, ProgramResult};
use pinocchio_token::instructions::{
    Amount, AuthorityType, CloseAccount, InitializeMint2, SetAuthority, Transfer, TransferChecked,
    UnwrapLamports,
};
use pinocchio_token::state::Account;

pinocchio::program_entrypoint!(run);
pinocchio::no_allocator!();
pinocchio::nostd_panic_handler!();

fn run(id: &Address, accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    let [tipper, jar, mint, keeper, token_program, first, second, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    let amount = u64::from_le_bytes(data[..8].try_into().unwrap());
    if jar.data_len() != Account::LEN {
        return Err(ProgramError::InvalidAccountData);
    }
    TransferChecked::new(tipper, mint, jar, keeper, amount, 6).invoke()?;
    let signers = [&*first, &*second];
    TransferChecked::with_multisig_signers(tipper, mint, jar, keeper, amount, 6, &signers)
        .invoke()?;
    let sweep = Transfer::new(jar, tipper, keeper, amount);
    sweep.invoke_signed_with_program(&[], token_program.address())?;
    let one = [&*first];
    let close = CloseAccount::with_multisig_signers(jar, tipper, keeper, &one);
    close.invoke()?;
    SetAuthority::new(jar, keeper, AuthorityType::CloseAccount, Some(id)).invoke()?;
    InitializeMint2::new(mint, 6, keeper.address(), None)
        .invoke_with_program(token_program.address())?;
    UnwrapLamports::new(jar, tipper, keeper, Amount::All).invoke()?;
    if TransferChecked::new(jar, mint, tipper, keeper, 1, 6).invoke().is_err() {
        return Err(ProgramError::Custom(7));
    }
    Ok(())
}
"#;

    #[test]
    fn token_builders_become_hoppers_struct_literals() {
        let (translation, text) = port(TIP_JAR, Some(Version::Twelve));
        has(&text, "#![allow(deprecated)]");
        has(&text, "use hopper::token::{TokenAuthorityType as AuthorityType, CloseAccount, InitializeMint2, SetAuthority, Transfer, TransferChecked, UnwrapLamports};");
        lacks(&text, "pinocchio");
        lacks(&text, "Amount");
        has(
            &text,
            "if jar.data_len() != hopper::token::SPL_TOKEN_ACCOUNT_LEN",
        );
        has(&text, "let signers = [&*first, &*second];");
        has(&text, "TransferChecked { from: tipper, mint, to: jar, authority: keeper, amount, decimals: 6 }.invoke()?;");
        // Multisig signers go to the call that sends the instruction.
        has(&text, "TransferChecked { from: tipper, mint, to: jar, authority: keeper, amount, decimals: 6 }.invoke_on(hopper::token::TokenProgram::Legacy, &signers, &[])?;");
        has(
            &text,
            "let sweep = Transfer { from: jar, to: tipper, authority: keeper, amount };",
        );
        // A program the call names is checked first, and refused unless it
        // is SPL Token or Token-2022.
        has(&text, "hopper::token::TokenProgram::from_address(token_program.address()).ok_or(hopper::prelude::ProgramError::IncorrectProgramId).and_then(|program| sweep.invoke_on(program, &[], &[]))?;");
        has(
            &text,
            "let close = CloseAccount { account: jar, destination: tipper, authority: keeper };",
        );
        has(
            &text,
            "close.invoke_on(hopper::token::TokenProgram::Legacy, &one, &[])?;",
        );
        has(&text, "SetAuthority { account: jar, current_authority: keeper, authority_type: AuthorityType::CloseAccount, new_authority: Some(id) }.invoke()?;");
        has(&text, "hopper::token::TokenProgram::from_address(token_program.address()).ok_or(hopper::prelude::ProgramError::IncorrectProgramId).and_then(|program| { InitializeMint2 { mint, program, config: hopper::token::MintConfig { decimals: 6, mint_authority: keeper.address(), freeze_authority: None } }.invoke() })?;");
        noted(&translation, "`InitializeMint2::invoke` refuses, before the call, a mint the chosen token program does not own");
        has(&text, "UnwrapLamports { source: jar, destination: tipper, authority: keeper, amount: None }.invoke()?;");
        // In a condition, the literal is parenthesized.
        has(&text, "if (TransferChecked { from: jar, mint, to: tipper, authority: keeper, amount: 1, decimals: 6 }).invoke().is_err()");
        assert_eq!(
            translation.features,
            ["legacy-token-instructions", "panic-location"]
        );
        noted(
            &translation,
            "Hopper's token builders check before the call",
        );
        noted(&translation, "`legacy-token-instructions` feature");
        assert!(
            !translation
                .notes
                .iter()
                .any(|n| n.contains("left as written")),
            "{:#?}",
            translation.notes
        );
    }

    #[test]
    fn token_literals_of_the_older_release_take_hoppers_field_names() {
        let source = r#"
#![no_std]
use pinocchio::{AccountView, Address, ProgramResult};
use pinocchio_token::instructions::{AuthorityType, SetAuthority, SyncNative};
pinocchio::program_entrypoint!(run);
pinocchio::no_allocator!();
pinocchio::nostd_panic_handler!();
fn run(_id: &Address, accounts: &[AccountView], _data: &[u8]) -> ProgramResult {
    let [wrapped, owner, ..] = accounts else { return Ok(()) };
    SyncNative { native_token: wrapped }.invoke()?;
    let authority = owner;
    SetAuthority { account: wrapped, authority, authority_type: AuthorityType::AccountOwner, new_authority: None }
        .invoke_signed(&[])
}
"#;
        let (translation, text) = port(source, Some(Version::Ten));
        has(&text, "SyncNative { account: wrapped }.invoke()?;");
        has(&text, "SetAuthority { account: wrapped, current_authority: authority, authority_type: AuthorityType::AccountOwner, new_authority: None }.invoke_signed(&[])");
        lacks(&text, "allow(deprecated)");
        assert_eq!(translation.features, ["panic-location"]);
    }

    #[test]
    fn the_release_is_read_from_the_lock_file_then_the_manifest() {
        assert_eq!(minor("=0.12.0"), Some(12));
        assert_eq!(minor("^0.11"), Some(11));
        assert_eq!(minor("0.10.2"), Some(10));
        assert_eq!(minor("1.0.0"), None);
        let dir = crate::sdk_dir::Staging::new(&std::env::temp_dir(), Path::new("")).unwrap();
        fs::write(
            dir.path().join("Cargo.toml"),
            "[package]\nname = \"meter\"\n\n[dependencies]\npinocchio = \"0.11\"\n",
        )
        .unwrap();
        assert_eq!(release(dir.path()).unwrap(), Some(Version::Eleven));
        fs::write(
            dir.path().join("Cargo.lock"),
            "version = 4\n\n[[package]]\nname = \"meter\"\nversion = \"0.1.0\"\n\n[[package]]\nname = \"pinocchio\"\nversion = \"0.10.2\"\n",
        )
        .unwrap();
        assert_eq!(release(dir.path()).unwrap(), Some(Version::Ten));
        // A lock file that does not list the crate is another workspace's.
        fs::write(
            dir.path().join("Cargo.lock"),
            "version = 4\n\n[[package]]\nname = \"other\"\nversion = \"0.1.0\"\n\n[[package]]\nname = \"pinocchio\"\nversion = \"0.10.2\"\n",
        )
        .unwrap();
        assert_eq!(release(dir.path()).unwrap(), Some(Version::Eleven));
        fs::write(
            dir.path().join("Cargo.lock"),
            "version = 4\n\n[[package]]\nname = \"meter\"\nversion = \"0.1.0\"\n\n[[package]]\nname = \"pinocchio\"\nversion = \"0.9.2\"\n",
        )
        .unwrap();
        assert_eq!(release(dir.path()).unwrap(), Some(Version::Nine));
        fs::write(
            dir.path().join("Cargo.lock"),
            "version = 4\n\n[[package]]\nname = \"meter\"\nversion = \"0.1.0\"\n\n[[package]]\nname = \"pinocchio\"\nversion = \"0.8.4\"\n",
        )
        .unwrap();
        assert_eq!(release(dir.path()).unwrap(), Some(Version::Eight));
        // Older releases spelled the entrypoint and the views another way.
        fs::write(
            dir.path().join("Cargo.lock"),
            "version = 4\n\n[[package]]\nname = \"meter\"\nversion = \"0.1.0\"\n\n[[package]]\nname = \"pinocchio\"\nversion = \"0.7.1\"\n",
        )
        .unwrap();
        let error = release(dir.path()).unwrap_err();
        assert!(
            error.contains("Pinocchio 0.7") && error.contains("0.8 to 0.12"),
            "{error}"
        );
    }

    /// A toll booth on Pinocchio 0.9, where a key is `[u8; 32]`: a keeper
    /// opens booths, collects their fares and relays a call a booth signs.
    const TOLLBOOTH: &str = r#"
use pinocchio::{
    account_info::AccountInfo,
    cpi::slice_invoke_signed,
    instruction::{AccountMeta, Instruction, Seed, Signer},
    msg,
    program_error::ProgramError,
    pubkey::{find_program_address, pubkey_eq, Pubkey},
    ProgramResult,
};
use pinocchio_system::instructions::CreateAccount;

pinocchio::entrypoint!(toll);

/// The one keeper who may open a booth.
const KEEPER: Pubkey = [7; 32];
const BOOTH_SEED: &[u8] = b"booth";
const FARE: u64 = 5_000;

fn toll(program_id: &Pubkey, accounts: &[AccountInfo], data: &[u8]) -> ProgramResult {
    match data.first() {
        Some(0) => open(program_id, accounts),
        Some(1) => collect(program_id, accounts),
        Some(2) => relay(program_id, accounts, &data[1..]),
        _ => Err(ProgramError::InvalidInstructionData),
    }
}

fn open(program_id: &Pubkey, accounts: &[AccountInfo]) -> ProgramResult {
    let [keeper, booth, system] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if !keeper.is_signer() || keeper.key() != &KEEPER || KEEPER[0] == 0 {
        return Err(ProgramError::MissingRequiredSignature);
    }
    if !pinocchio_system::check_id(system.key()) {
        return Err(ProgramError::IncorrectProgramId);
    }
    let (expected, bump) = find_program_address(&[BOOTH_SEED, keeper.key()], program_id);
    if booth.key() != &expected || !booth.data_is_empty() {
        return Err(ProgramError::InvalidSeeds);
    }
    let bump = [bump];
    let seeds = [Seed::from(BOOTH_SEED), Seed::from(keeper.key()), Seed::from(&bump)];
    CreateAccount { from: keeper, to: booth, lamports: 1_000_000, space: 40, owner: program_id }
        .invoke_signed(&[Signer::from(&seeds)])?;
    let mut record = booth.try_borrow_mut_data()?;
    record[..32].copy_from_slice(keeper.key());
    record[32..].copy_from_slice(&FARE.to_le_bytes());
    Ok(())
}

fn collect(program_id: &Pubkey, accounts: &[AccountInfo]) -> ProgramResult {
    let [keeper, booth] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if !booth.is_owned_by(program_id) {
        return Err(ProgramError::IllegalOwner);
    }
    let fare = {
        let record = booth.try_borrow_data()?;
        if !is_keeper(&record, keeper.key()) {
            return Err(ProgramError::IncorrectAuthority);
        }
        let mut stored = [0u8; 32];
        stored.copy_from_slice(&record[..32]);
        if stored != *keeper.key() {
            return Err(ProgramError::IncorrectAuthority);
        }
        let mut fare = [0u8; 8];
        fare.copy_from_slice(&record[32..40]);
        u64::from_le_bytes(fare)
    };
    *booth.try_borrow_mut_lamports()? -= fare;
    *keeper.try_borrow_mut_lamports()? += fare;
    msg!("collected");
    Ok(())
}

fn is_keeper(record: &[u8], key: &Pubkey) -> bool {
    &record[..32] == key
}

fn keeper_of(booth: &AccountInfo) -> Result<Pubkey, ProgramError> {
    let record = booth.try_borrow_data()?;
    let mut keeper = [0u8; 32];
    keeper.copy_from_slice(&record[..32]);
    Ok(keeper)
}

fn relay(program_id: &Pubkey, accounts: &[AccountInfo], payload: &[u8]) -> ProgramResult {
    let [keeper, booth, target, program] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if !pubkey_eq(&keeper_of(booth)?, keeper.key()) {
        return Err(ProgramError::IncorrectAuthority);
    }
    let zero: Pubkey = [0; 32];
    if target.key() == &zero {
        return Err(ProgramError::InvalidArgument);
    }
    let metas = [
        AccountMeta::new(booth.key(), true, true),
        AccountMeta { pubkey: target.key(), is_writable: false, is_signer: false },
    ];
    let instruction = Instruction { program_id: program.key(), accounts: &metas, data: payload };
    let (_, bump) = find_program_address(&[BOOTH_SEED, keeper.key()], program_id);
    let bump = [bump];
    slice_invoke_signed(&instruction, &[booth, target], &[pinocchio::signer!(BOOTH_SEED, keeper.key(), &bump)])
}
"#;

    #[test]
    fn a_0_9_program_ports_its_keys_as_addresses() {
        let (translation, text) = port(TOLLBOOTH, Some(Version::Nine));
        lacks(&text, "pinocchio");
        lacks(&text, "Pubkey");
        lacks(&text, "AccountInfo");
        lacks(&text, ".key()");
        // A key written as bytes is an address of them.
        has(
            &text,
            "const KEEPER: Address = hopper::prelude::Address::new_from_array([7; 32]);",
        );
        has(
            &text,
            "let zero: Address = hopper::prelude::Address::new_from_array([0; 32]);",
        );
        has(&text, "keeper.address() != &KEEPER");
        has(&text, "KEEPER.as_array()[0] == 0");
        // `!check_id(..)` and `!pubkey_eq(..)` read as `!=`.
        has(
            &text,
            "if system.address() != &hopper::system::SYSTEM_PROGRAM_ID {",
        );
        // A key among bytes is its bytes, lent or copied as the bytes are.
        has(&text, "hopper::pda::find_program_address(&[BOOTH_SEED, keeper.address().as_array()], program_id)");
        has(&text, "Seed::from(keeper.address().as_array())");
        has(
            &text,
            "record[..32].copy_from_slice(keeper.address().as_array());",
        );
        has(&text, "stored != keeper.address().to_bytes()");
        has(&text, "&record[..32] == key.as_array()");
        // A function that returned bytes as a key returns an address.
        has(
            &text,
            "Ok(hopper::prelude::Address::new_from_array(keeper))",
        );
        has(&text, "if &keeper_of(booth)? != keeper.address() {");
        // The views' methods under their new names.
        has(&text, "!booth.is_data_empty()");
        has(&text, "booth.owned_by(program_id)");
        has(&text, "let record = booth.try_borrow()?;");
        // Lamports are read and written in place.
        has(&text, "booth.set_lamports(booth.lamports() - fare)?;");
        has(&text, "keeper.set_lamports(keeper.lamports() + fare)?;");
        noted(&translation, "lent the lamports behind a borrow guard");
        // The meta's `pubkey` field is Hopper's `address`.
        has(&text, "address: target.address(),");
        lacks(&text, "pubkey:");
        has(
            &text,
            "hopper::cpi::invoke_signed_with_bounds::<64>(&instruction, &[booth, target],",
        );
        has(&text, "hopper::cpi::Signer::from(&hopper::seeds!(BOOTH_SEED, keeper.address().as_array(), &bump))");
        noted(
            &translation,
            "`slice_invoke` and `slice_invoke_signed` became",
        );
        noted(&translation, "0.9's counted the instruction's accounts");
        // Laid out as rustfmt would: the turbofish on one line, and the
        // seeds spaced as a call's arguments.
        assert!(
            text.contains("hopper::cpi::invoke_signed_with_bounds::<64>(\n"),
            "{text}"
        );
        assert!(
            text.contains("keeper.address().as_array(), &bump)"),
            "{text}"
        );
        // An import whose every use the port wrote in full goes; one the
        // program still names stays.
        lacks(&text, "use hopper::msg;");
        lacks(&text, "Address::find_program_address");
        has(&text, "use hopper::cpi::{InstructionAccount as AccountMeta, InstructionView as Instruction, Seed, Signer};");
        // 0.9's allocator used the 32 KiB heap a transaction gets.
        has(&text, "hopper::default_allocator!();");
        noted(&translation, "the original built with `std`");
    }

    #[test]
    fn an_import_the_port_wrote_keeps_the_names_the_file_uses() {
        let named = |name: &str| matches!(name, "Seed" | "Rent");
        let kept = |tree: &str| -> Option<String> {
            let mut tree: UseTree = syn::parse_str(tree).expect("an import");
            keep_named(&mut tree, &named)
                .then(|| tree.to_token_stream().to_string().replace(' ', ""))
        };
        assert_eq!(kept("cpi::{Seed, Signer}").as_deref(), Some("cpi::Seed"));
        assert_eq!(kept("cpi::{Signer, InstructionView as Instruction}"), None);
        assert_eq!(
            kept("{cpi::{Seed, Signer}, sysvar::Rent}").as_deref(),
            Some("{cpi::Seed,sysvar::Rent}")
        );
        // `self`, a glob and `_` name nothing the file writes.
        assert_eq!(
            kept("system::{self, Transfer}").as_deref(),
            Some("system::{self}")
        );
        assert_eq!(kept("prelude::*").as_deref(), Some("prelude::*"));
        assert_eq!(
            kept("prelude::ExternalZeroCopy as _").as_deref(),
            Some("prelude::ExternalZeroCopyas_")
        );
    }

    #[test]
    fn a_0_9_program_is_read_from_its_spelling() {
        let (translation, text) = port(TOLLBOOTH, None);
        lacks(&text, ".key()");
        has(&text, "booth.set_lamports(booth.lamports() - fare)?;");
        noted(&translation, "so it read the program as 0.9");
    }

    /// A pantry: a grocer opens a shelf, tops up a jar and seeds a bin, each
    /// funded to the rent-exempt minimum.
    const PANTRY: &str = r#"
#![no_std]
use pinocchio::{error::ProgramError, AccountView, Address, ProgramResult};
use pinocchio_system::instructions::{CreateAccount, CreateAccountAllowPrefund, CreateAccountWithSeed};

pinocchio::program_entrypoint!(stock);
pinocchio::no_allocator!();
pinocchio::nostd_panic_handler!();

fn stock(id: &Address, accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    let [grocer, shelf, jar, bin, rent, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    CreateAccount::with_minimum_balance(grocer, shelf, 64, id, None)?.invoke()?;
    let topped = CreateAccountAllowPrefund::with_minimum_balance(grocer, jar, data.len() as u64, id, Some(rent))?;
    topped.invoke()?;
    CreateAccountWithSeed::with_minimum_balance(grocer, bin, None, "bin", width(data), id, None)?.invoke()?;
    let later = CreateAccount::with_minimum_balance(grocer, bin, width(data), id, None);
    later?.invoke()?;
    label(grocer, shelf, id, Some(rent))
}

fn width(data: &[u8]) -> u64 {
    data.len() as u64 * 2
}

fn label(grocer: &AccountView, shelf: &AccountView, id: &Address, rent: Option<&AccountView>) -> ProgramResult {
    CreateAccount::with_minimum_balance(grocer, shelf, 8, id, rent)?.invoke()
}
"#;

    #[test]
    fn rent_exempt_builders_read_the_rent_where_the_original_did() {
        let (translation, text) = port(PANTRY, Some(Version::Twelve));
        lacks(&text, "pinocchio");
        lacks(&text, "with_minimum_balance");
        // No rent account: the rent is read with the syscall.
        has(&text, "use hopper::system::{CreateAccount, CreateAccountAllowPrefund, CreateAccountWithSeed};");
        has(&text, "CreateAccount { from: grocer, to: shelf, lamports: hopper::sysvar::Rent::get()?.minimum_balance(64), space: 64, owner: id }.invoke()?;");
        // A rent account the original passed is checked first, and the payer
        // funds only what the account lacks.
        has(&text, "let topped = CreateAccountAllowPrefund { to: jar, funding: { let lamports = (if rent.address() != &hopper::address!(\"SysvarRent111111111111111111111111111111111\") { Err(hopper::prelude::ProgramError::InvalidArgument) } else { hopper::sysvar::Rent::get().map_err(Into::into) })?.minimum_balance((data.len() as u64) as usize).saturating_sub(jar.lamports()); if lamports == 0 { None } else { Some((grocer, lamports)) } }, space: data.len() as u64, owner: id };");
        // A length read with a call is read once, before the rent.
        has(&text, "({ let space: u64 = width(data); CreateAccountWithSeed { from: grocer, to: bin, base: grocer, seed: \"bin\".as_bytes(), lamports: hopper::sysvar::Rent::get()?.minimum_balance(space as usize), space, owner: id } }).invoke()?;");
        // Without a `?` the builder stays a result.
        has(&text, "let later = { let space: u64 = width(data); hopper::sysvar::Rent::get().map_err(hopper::prelude::ProgramError::from).map(|rent| CreateAccount { from: grocer, to: bin, lamports: rent.minimum_balance(space as usize), space, owner: id }) };");
        has(&text, "later?.invoke()?;");
        // An optional rent account is matched, under a name of its own.
        has(&text, "lamports: (match rent { Some(rent_2) if rent_2.address() != &hopper::address!(\"SysvarRent111111111111111111111111111111111\") => { Err(hopper::prelude::ProgramError::InvalidArgument) } _ => hopper::sysvar::Rent::get().map_err(Into::into), })?.minimum_balance(8),");
        noted(
            &translation,
            "`with_minimum_balance` became Hopper's builder",
        );
        noted(
            &translation,
            "`Rent::minimum_balance` reads the exemption threshold",
        );
        assert!(
            !translation
                .notes
                .iter()
                .any(|n| n.contains("left as written")),
            "{:#?}",
            translation.notes
        );
    }

    #[test]
    fn sysvar_reads_and_addresses_become_hoppers() {
        let source = r#"
#![no_std]
use pinocchio::{
    error::ProgramError,
    sysvars::{clock::{Clock, CLOCK_ID}, rent::Rent},
    AccountView, Address, ProgramResult,
};
pinocchio::program_entrypoint!(stamp);
pinocchio::no_allocator!();
pinocchio::nostd_panic_handler!();

const KEEPER: Address = Address::from_str_const("MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr");

fn stamp(id: &Address, accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    let [clock, rent, ledger, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if clock.address() != &CLOCK_ID || rent.address() != &pinocchio::sysvars::rent::RENT_ID {
        return Err(ProgramError::InvalidArgument);
    }
    check(rent)?;
    let now = Clock::from_account_view(clock)?.unix_timestamp;
    let floor = Rent::from_account_view(rent)?.minimum_balance(Clock::LEN);
    let expected = Address::derive_address(&[b"ledger", KEEPER.as_ref()], Some(data[0]), id);
    if ledger.address() != &expected || ledger.lamports() < floor || now < 0 {
        return Err(ProgramError::InvalidSeeds);
    }
    let _ = Address::create_with_seed(&KEEPER, "ledger", id).map_err(|_| ProgramError::InvalidSeeds)?;
    Ok(())
}

fn check(rent: &AccountView) -> ProgramResult {
    pinocchio::sysvars::rent::Rent::from_account_view(rent)?;
    Ok(())
}
"#;
        let (translation, text) = port(source, Some(Version::Twelve));
        has(&text, "use hopper::sysvar::{Clock, Rent};");
        has(&text, "const CLOCK_ID: hopper::prelude::Address = hopper::address!(\"SysvarC1ock11111111111111111111111111111111\");");
        has(&text, "const KEEPER: Address = hopper::address!(\"MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr\");");
        has(&text, "clock.address() != &CLOCK_ID || rent.address() != &hopper::address!(\"SysvarRent111111111111111111111111111111111\")");
        // The account still has to be the sysvar's; the sysvar is read with
        // the syscall.
        has(&text, "let now = (if clock.address() != &hopper::address!(\"SysvarC1ock11111111111111111111111111111111\") { Err(hopper::prelude::ProgramError::InvalidArgument) } else { Clock::get().map_err(Into::into) })?.unix_timestamp;");
        has(&text, "let floor = (if rent.address() != &hopper::address!(\"SysvarRent111111111111111111111111111111111\") { Err(hopper::prelude::ProgramError::InvalidArgument) } else { Rent::get().map_err(Into::into) })?.minimum_balance(40usize);");
        // A read for its check alone keeps the check, as a statement. A
        // type named through its crate is named through Hopper's.
        has(&text, "(if rent.address() != &hopper::address!(\"SysvarRent111111111111111111111111111111111\") { Err(hopper::prelude::ProgramError::InvalidArgument) } else { hopper::sysvar::Rent::get().map_err(Into::into) })?; Ok(())");
        has(&text, "let expected = hopper::pda::const_program_address(id, &[b\"ledger\", KEEPER.as_array().as_slice()], data[0]);");
        has(&text, "hopper::pda::create_with_seed(&KEEPER, \"ledger\".as_bytes(), id).map_err(|_| ProgramError::InvalidSeeds)?");
        lacks(&text, "pinocchio");
        lacks(&text, "from_account_view");
        noted(&translation, "`Rent::from_account_view` and `Clock::from_account_view` became `Rent::get()` and `Clock::get()`");
        noted(
            &translation,
            "`Address::create_with_seed` became `hopper::pda::create_with_seed`",
        );
        assert!(
            !translation
                .notes
                .iter()
                .any(|n| n.contains("left as written")),
            "{:#?}",
            translation.notes
        );
    }

    #[test]
    fn views_a_program_holds_are_cloned_and_named() {
        let source = r#"
#![no_std]
use pinocchio::{error::ProgramError, AccountView, Address, ProgramResult};
pinocchio::program_entrypoint!(swap);
pinocchio::no_allocator!();
pinocchio::nostd_panic_handler!();

pub struct Pair {
    pub giver: AccountView,
    pub taker: AccountView,
}

impl Pair {
    fn new(accounts: &[AccountView]) -> Result<Self, ProgramError> {
        if accounts.len() < 2 {
            return Err(ProgramError::NotEnoughAccountKeys);
        }
        Ok(Self { giver: accounts[0], taker: accounts[1] })
    }

    fn shift(&mut self, amount: u64) {
        self.giver.set_lamports(self.giver.lamports() - amount);
        self.taker.set_lamports(self.taker.lamports() + amount);
    }
}

fn swap(id: &Address, accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
    let mut pair = Pair::new(accounts)?;
    if !accounts.iter().all(|a| a.owner() == *id) {
        return Err(ProgramError::IllegalOwner);
    }
    let mut first = accounts[0];
    match data.first() {
        Some(0) => pair.taker.set_lamports(0),
        Some(1) => first.set_lamports(first.lamports() + 1),
        _ => pair.shift(1),
    }
    Ok(())
}
"#;
        let (translation, text) = port(source, Some(Version::Twelve));
        // A type that holds views names their lifetime, and so does its
        // constructor's slice.
        has(&text, "pub struct Pair<'info> { pub giver: AccountView<'info>, pub taker: AccountView<'info> }");
        has(&text, "impl<'info> Pair<'info> {");
        has(
            &text,
            "fn new(accounts: &'info [AccountView<'info>]) -> Result<Self, ProgramError>",
        );
        // A copy out of the slice is a clone.
        has(
            &text,
            "Ok(Self { giver: accounts[0].clone(), taker: accounts[1].clone() })",
        );
        // Hopper changes a view through `&self`, so its binding needs no
        // `mut`. The pair keeps its own: `shift` takes `&mut self`.
        has(&text, "let first = accounts[0].clone();");
        has(&text, "let mut pair = Pair::new(accounts)?;");
        has(&text, "fn shift(&mut self, amount: u64)");
        // An iterator's closure reads the view it is handed.
        has(&text, "if !accounts.iter().all(|a| a.read_owner() == *id)");
        // `set_lamports` passes its error on where the function returns one,
        // in a match arm too, and is ignored where it returns none.
        has(
            &text,
            "let _ = self.giver.set_lamports(self.giver.lamports() - amount);",
        );
        has(&text, "Some(0) => { pair.taker.set_lamports(0)?; }");
        has(
            &text,
            "Some(1) => { first.set_lamports(first.lamports() + 1)?; }",
        );
        has(&text, "_ => pair.shift(1),");
        noted(&translation, "Hopper's view is not `Copy`");
        noted(
            &translation,
            "`set_lamports` returns a `ProgramResult` in Hopper",
        );
    }

    #[test]
    fn calls_the_port_makes_safe_leave_their_unsafe_block() {
        let source = r#"
#![no_std]
use pinocchio::{entrypoint::InstructionContext, lazy_program_entrypoint, ProgramResult, UnsafeResize};
lazy_program_entrypoint!(grow);
pinocchio::no_allocator!();
pinocchio::nostd_panic_handler!();

fn grow(mut context: InstructionContext) -> ProgramResult {
    let mut plot = unsafe { context.next_account_unchecked().assume_account() };
    let data = unsafe { context.instruction_data_unchecked() };
    let len = u16::from_le_bytes([data[0], data[1]]) as usize;
    unsafe { plot.resize(len) };
    Ok(())
}
"#;
        // 0.11's unchecked reads, which 0.12 dropped.
        let (translation, text) = port(source, Some(Version::Eleven));
        has(&text, "let plot = context.next_account()?;");
        has(&text, "let data = context.instruction_data();");
        has(&text, "plot.resize(len)?; Ok(())");
        lacks(&text, "unsafe");
        lacks(&text, "UnsafeResize");
        noted(
            &translation,
            "`next_account_unchecked()` became `next_account()`",
        );
        noted(
            &translation,
            "`UnsafeResize::resize` checked nothing and returned nothing",
        );

        // 0.10's unchecked resize skipped the borrow check alone: it checked
        // the growth and zero-filled, as Hopper's checked `resize` does.
        let ten = r#"
#![no_std]
use pinocchio::{AccountView, Address, ProgramResult};
pinocchio::program_entrypoint!(grow);
pinocchio::no_allocator!();
pinocchio::nostd_panic_handler!();
fn grow(_id: &Address, accounts: &[AccountView], data: &[u8]) -> ProgramResult {
    let [plot, ..] = accounts else { return Ok(()) };
    unsafe { plot.resize_unchecked(data.len())? };
    Ok(())
}
"#;
        let (translation, text) = port(ten, Some(Version::Ten));
        has(&text, "plot.resize(data.len())?; Ok(())");
        lacks(&text, "unsafe");
        noted(&translation, "`resize_unchecked` became `resize`");
    }

    #[test]
    fn multisig_signers_go_to_the_call_that_sends_the_instruction() {
        let source = r#"
#![no_std]
use pinocchio::{error::ProgramError, AccountView, Address, ProgramResult};
use pinocchio_token::instructions::{MintTo, Transfer};
use pinocchio_token::state::Multisig;
pinocchio::program_entrypoint!(pay);
pinocchio::no_allocator!();
pinocchio::nostd_panic_handler!();

fn pay(_id: &Address, accounts: &mut [AccountView], _data: &[u8]) -> ProgramResult {
    let [source, dest, owner, mint, first, second, rest @ ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if owner.data_len() != Multisig::LEN {
        return Err(ProgramError::InvalidAccountData);
    }
    let signers = [&*first, &*second];
    {
        let wage: Transfer<'_, '_, &AccountView> = Transfer::with_multisig_signers(source, dest, owner, 5, &signers);
        wage.invoke()?;
    }
    let bonus = MintTo::with_multisig_signers(mint, dest, owner, 1, &signers);
    MintTo::with_multisig_signers(mint, dest, owner, 2, rest).invoke()?;
    Ok(())
}
"#;
        let (translation, text) = port(source, Some(Version::Twelve));
        has(&text, "use hopper::token::{MintTo, Transfer};");
        lacks(&text, "state::Multisig");
        has(
            &text,
            "if owner.data_len() != hopper::token_2022::TOKEN_MULTISIG_LEN",
        );
        // The type keeps the lifetimes Hopper's builder takes, and the name
        // hands its signers to the call that sends it.
        has(&text, "let wage: Transfer = Transfer { from: source, to: dest, authority: owner, amount: 5 };");
        has(
            &text,
            "wage.invoke_on(hopper::token::TokenProgram::Legacy, &signers, &[])?;",
        );
        // A builder no call sends keeps no signers, and the port says so.
        has(
            &text,
            "let bonus = MintTo { mint, account: dest, mint_authority: owner, amount: 1 };",
        );
        noted(
            &translation,
            "`bonus` holds a `MintTo` built with multisig signers, and no call here sends it",
        );
        // Signers in a slice of views have no Hopper form, so the call stays.
        has(
            &text,
            "MintTo::with_multisig_signers(mint, dest, owner, 2, rest).invoke()?;",
        );
        noted(&translation, "`MintTo::with_multisig_signers` is left as written: its signers are a slice of account views");
        assert_eq!(
            translation.features,
            ["legacy-token-instructions", "panic-location"]
        );
    }

    #[test]
    fn bytes_a_block_or_a_function_hands_out_in_a_tuple_meet_addresses() {
        let source = r#"
use pinocchio::{
    account_info::AccountInfo,
    program_error::ProgramError,
    pubkey::Pubkey,
    ProgramResult,
};

pinocchio::entrypoint!(weigh);

fn weigh(_program_id: &Pubkey, accounts: &[AccountInfo], _data: &[u8]) -> ProgramResult {
    let [scale, keeper, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    let (mark, owner) = {
        let raw = scale.try_borrow_data()?;
        let mut owner = [0u8; 32];
        owner.copy_from_slice(&raw[1..33]);
        (raw[0], owner)
    };
    if mark == 0 || &owner != keeper.key() {
        return Err(ProgramError::IllegalOwner);
    }
    let (_, tare) = tare_of(scale)?;
    expect_owner(keeper, &tare)
}

fn tare_of(account: &AccountInfo) -> Result<(u64, [u8; 32]), ProgramError> {
    let raw = account.try_borrow_data()?;
    let mut tare = [0u8; 32];
    tare.copy_from_slice(&raw[33..65]);
    Ok((0, tare))
}

fn expect_owner(account: &AccountInfo, owner: &Pubkey) -> ProgramResult {
    if account.owner() != owner {
        return Err(ProgramError::IllegalOwner);
    }
    Ok(())
}
"#;
        let (_, text) = port(source, Some(Version::Nine));
        if std::env::var_os("HOPPER_PORT_SHOW").is_some() {
            eprintln!("{text}");
        }
        // A block's tuple of its own names, and a function's tuple type.
        has(
            &text,
            "if mark == 0 || &owner != keeper.address().as_array() {",
        );
        has(
            &text,
            "expect_owner(keeper, &hopper::prelude::Address::new_from_array(tare))",
        );
    }

    #[test]
    fn a_module_that_takes_pinocchio_names_from_its_parent_is_ported() {
        let source = r#"
use pinocchio::{
    account_info::AccountInfo,
    program_error::ProgramError,
    pubkey::{find_program_address, Pubkey},
    ProgramResult,
};

pinocchio::entrypoint!(route);

fn route(program_id: &Pubkey, accounts: &[AccountInfo], _data: &[u8]) -> ProgramResult {
    let [hub, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    spoke::check(hub, program_id)
}

mod spoke {
    use super::{find_program_address, AccountInfo, ProgramError, ProgramResult, Pubkey};

    pub(super) fn check(hub: &AccountInfo, program_id: &Pubkey) -> ProgramResult {
        let (expected, _) = find_program_address(&[b"hub"], program_id);
        if hub.key() != &expected {
            return Err(ProgramError::InvalidSeeds);
        }
        Ok(())
    }
}
"#;
        let (_, text) = port(source, Some(Version::Nine));
        lacks(&text, "AccountInfo");
        lacks(&text, "Pubkey");
        // The module's import follows its parent's, which the port renamed,
        // and loses the function each call now names in full.
        has(
            &text,
            "use super::{AccountView, ProgramError, ProgramResult, Address};",
        );
        has(
            &text,
            "pub(super) fn check(hub: &AccountView, program_id: &Address) -> ProgramResult {",
        );
        has(
            &text,
            "hopper::pda::find_program_address(&[b\"hub\"], program_id)",
        );
        lacks(&text, "super::find_program_address");
        lacks(&text, "find_program_address,");
    }

    const SLUICE: &str = r#"
use pinocchio::{
    account_info::AccountInfo,
    program_error::ProgramError,
    pubkey::Pubkey,
    ProgramResult,
};

pinocchio::entrypoint!(flow);

const KEEPER: Pubkey = [9; 32];

fn flow(_program_id: &Pubkey, accounts: &[AccountInfo], data: &[u8]) -> ProgramResult {
    if accounts.len() < 2 {
        return Err(ProgramError::NotEnoughAccountKeys);
    }
    let pool = &accounts[0];
    let spill = &accounts[1];
    let watched = data.first() == Some(&1);
    let warden = if watched {
        let found = accounts.get(2).ok_or(ProgramError::NotEnoughAccountKeys)?;
        Some(found)
    } else {
        None
    };
    if let Some(w) = warden {
        if !w.is_signer() || w.key() != &KEEPER {
            return Err(ProgramError::MissingRequiredSignature);
        }
    }
    let level = match warden {
        Some(w) => w.try_borrow_data()?.len(),
        None => 0,
    };
    let sealed = warden.ok_or(ProgramError::InvalidArgument)?;
    if !sealed.is_owned_by(&KEEPER) && level > 0 {
        return Err(ProgramError::IllegalOwner);
    }
    let (gates, spare): (&[AccountInfo], Option<&AccountInfo>) = match accounts.len() {
        2 => (&accounts[..2], None),
        3 => (&accounts[..2], Some(&accounts[2])),
        _ => return Err(ProgramError::NotEnoughAccountKeys),
    };
    let [inlet, outlet] = gates else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if inlet.key() == outlet.key() {
        return Err(ProgramError::InvalidArgument);
    }
    let (first, second, _) = if watched {
        (Some(accounts.get(0).ok_or(ProgramError::NotEnoughAccountKeys)?), None, 1u8)
    } else {
        (None, Some(accounts.get(1).ok_or(ProgramError::NotEnoughAccountKeys)?), 2u8)
    };
    if let (Some(a), Some(b)) = (first, spare.or(second)) {
        if a.data_is_empty() || b.data_is_empty() {
            return Err(ProgramError::UninitializedAccount);
        }
    }
    drain(pool, spill)?;
    let _ = digest(data);
    Ok(())
}

fn drain(from: &AccountInfo, to: &AccountInfo) -> ProgramResult {
    let amount = from.lamports();
    {
        let mut into = to.try_borrow_mut_lamports()?;
        *into = into.checked_add(amount).ok_or(ProgramError::ArithmeticOverflow)?;
    }
    let mut left = from.try_borrow_mut_lamports()?;
    *left -= amount;
    drop(left);
    Ok(())
}

fn digest(input: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    let vals: [&[u8]; 1] = [input];
    #[cfg(target_os = "solana")]
    unsafe {
        pinocchio::syscalls::sol_sha256(vals.as_ptr() as *const u8, vals.len() as u64, out.as_mut_ptr());
    }
    let _ = vals;
    out
}
"#;

    #[test]
    fn optional_views_held_lamports_and_syscalls_carry_over() {
        let (translation, text) = port(SLUICE, Some(Version::Nine));
        if std::env::var_os("HOPPER_PORT_SHOW").is_some() {
            eprintln!("{text}\n{:#?}", translation.notes);
        }
        lacks(&text, "pinocchio");
        lacks(&text, ".key()");
        // A view an `if` hands out in an `Option` is a view where it is
        // taken out again.
        has(&text, "w.address() != &KEEPER");
        has(&text, "Some(w) => w.try_borrow()?.len(),");
        has(&text, "!sealed.owned_by(&KEEPER)");
        // A tuple's views, from its type or from any branch that names one.
        has(&text, "if inlet.address() == outlet.address() {");
        has(&text, "if a.is_data_empty() || b.is_data_empty() {");
        // A guard held across statements reads and writes in place.
        has(&text, "to.set_lamports(to.lamports().checked_add(amount).ok_or(ProgramError::ArithmeticOverflow)?)?;");
        has(&text, "from.set_lamports(from.lamports() - amount)?;");
        lacks(&text, "try_borrow_mut_lamports");
        lacks(&text, "drop(left)");
        noted(&translation, "lent the lamports behind a borrow guard");
        // A raw syscall keeps its name.
        has(&text, "hopper::substrate::syscalls::sol_sha256(");
    }

    #[test]
    fn module_paths_and_imports_in_a_body_are_ported() {
        let source = r#"
#![no_std]
use pinocchio::{sysvars, AccountView, Address, ProgramResult};
use pinocchio::sysvars::Sysvar;
pinocchio::program_entrypoint!(tick);
pinocchio::no_allocator!();
pinocchio::nostd_panic_handler!();
fn tick(_id: &Address, _accounts: &mut [AccountView], _data: &[u8]) -> ProgramResult {
    use pinocchio::sysvars::rent::Rent;
    let rent = Rent::get()?;
    let slot = sysvars::clock::Clock::get()?.slot;
    let _ = core::mem::size_of::<sysvars::fees::Fees>();
    if rent.minimum_balance(0) == 0 || slot == 0 {
        return Ok(());
    }
    Ok(())
}
"#;
        let (translation, text) = port(source, Some(Version::Twelve));
        has(
            &text,
            "use hopper::prelude::{AccountView, Address, ProgramResult};",
        );
        has(&text, "use hopper::sysvar::Rent; let rent = Rent::get()?;");
        has(&text, "let slot = hopper::sysvar::Clock::get()?.slot;");
        // A path through the module with no Hopper counterpart is written in
        // full, so the note names it.
        has(
            &text,
            "core::mem::size_of::<pinocchio::sysvars::fees::Fees>()",
        );
        noted(
            &translation,
            "`pinocchio::sysvars::fees::Fees` is left as written",
        );
        lacks(&text, "use pinocchio");
        lacks(&text, "Sysvar;");
    }
}
