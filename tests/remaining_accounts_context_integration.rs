#![cfg(feature = "proc-macros")]

use hopper::prelude::*;

#[hopper::context]
pub struct UsesRemainingAccounts {
    pub authority: AccountView<'static>,
}

fn accessors_typecheck(
    ctx: &UsesRemainingAccountsCtx<'_, '_>,
) -> hopper::hopper_runtime::RemainingMode {
    let strict = ctx.remaining_accounts();
    let passthrough = ctx.remaining_accounts_passthrough();
    let raw = ctx.remaining_accounts_raw();

    let _ = strict.as_slice();
    let _ = passthrough.as_slice();
    let _ = raw.len();
    let _ = strict.account_views::<4>();
    let _ = ctx.remaining_accounts().signers::<4>();

    strict.mode()
}

/// A handler relays its remaining accounts as the slice they arrived in.
fn relay_typecheck(
    ctx: &UsesRemainingAccountsCtx<'_, '_>,
    target: &Address,
    bytes: &[u8],
    flags: &[u8],
) -> ProgramResult {
    hopper::cpi::forward::<16>(target, ctx.remaining_accounts_raw(), bytes)?;
    hopper::cpi::forward_with_flags::<16>(
        target,
        ctx.remaining_accounts_passthrough().as_slice(),
        flags,
        bytes,
        &[],
    )
}

#[test]
fn context_generates_remaining_account_modes() {
    let _ = accessors_typecheck;
    let _ = relay_typecheck;
}
