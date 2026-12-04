//! A second wire layout with the fields of `Config` under its own identity.
#[derive(Clone, Copy)]
#[hopper::state(disc = 2, version = 1)]
#[repr(C)]
pub struct Ledger {
    pub value: u8,
}
