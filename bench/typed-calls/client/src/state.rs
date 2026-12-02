use hopper::prelude::*;

/// The client's own account: it remembers the last quote it was given.
#[derive(Clone, Copy)]
#[repr(C)]
#[account(discriminator = 7, version = 1)]
pub struct Ledger {
    pub last: WireU64,
}
