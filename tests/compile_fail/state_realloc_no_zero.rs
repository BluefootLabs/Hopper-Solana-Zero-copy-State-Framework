//! `#[account(realloc = ...)]` without `realloc_zero` must be rejected.
//! The resize zero-fills the bytes it adds on every path, so the
//! attribute emits no code. It stays required so that a context says in
//! its own source what happens to the bytes a grow adds, the way a ported
//! Anchor context does with `realloc::zero`. `realloc_zero = false` is
//! refused the same way: no safe resize leaves those bytes unwritten.

use hopper::prelude::*;
use hopper::{context, state};

#[state(disc = 1, version = 1)]
#[derive(Copy, Clone)]
#[repr(C)]
pub struct Vault {
    pub balance: WireU64,
}

#[context]
pub struct ReallocNoZero {
    pub payer: AccountView,

    #[account(realloc = 128, realloc_payer = payer)]
    pub vault: Vault,
}

fn main() {}
