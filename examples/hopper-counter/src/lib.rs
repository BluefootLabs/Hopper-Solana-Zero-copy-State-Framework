//! Minimal macro-first Hopper counter.
//!
//! This is the first-contact example: account, context, handler, done.

#![cfg_attr(target_os = "solana", no_std)]

use hopper::prelude::*;

hopper::nostd_runtime!();

#[account(discriminator = 1)]
pub struct Counter {
    pub authority: Address,
    pub value: u64,
}

#[derive(Accounts)]
pub struct Increment<'info> {
    #[account(has_one = authority)]
    pub counter: StateMut<'info, Counter>,
    pub authority: Signer<'info>,
}

#[program(profile = "tiny")]
mod counter_program {
    use super::*;

    #[instruction(0)]
    pub fn increment(ctx: Ctx<Increment>) -> ProgramResult {
        ctx.accounts.counter.value.checked_add_assign(1)
    }
}

// --- Program manifest (exported schema) ------------------------------
//
// `hopper compile --emit manifest --package hopper-counter` runs a tiny
// generated harness that prints `ManifestJson(&PROGRAM_MANIFEST)` and
// writes `hopper.manifest.json`; so the published schema is rendered
// from the SAME consts the runtime enforces (`Increment::SCHEMA_METADATA`,
// `STRICT_WRITES`, `WRITE_RANGES`, ...) and cannot drift from the code.
// Everything deep (instruction rows, account lists, layout fields) is
// macro-generated; this one block is the whole authoring surface.

hopper::program_manifest! {
    program = counter_program,
    layouts = [Counter],
}
