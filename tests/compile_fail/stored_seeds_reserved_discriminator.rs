//! Layouts that declare seeds carry one reserved discriminator and are told
//! apart by their fingerprints, so one cannot choose another. The bump is
//! stored with the seeds, so the layout keeps none of its own, and the names
//! the seed block takes are not free for fields.

use hopper::prelude::*;

pub const SEED: &[u8] = b"counter";

#[derive(Clone, Copy)]
#[repr(C)]
#[account(discriminator = 7, version = 1, seeds = [SEED, authority: Address])]
pub struct Counter {
    pub count: WireU64,
}

#[derive(Clone, Copy)]
#[repr(C)]
#[account(version = 1, seeds = [SEED, authority: Address])]
pub struct KeepsItsOwnBump {
    #[bump]
    pub bump: u8,
    pub count: WireU64,
}

#[derive(Clone, Copy)]
#[repr(C)]
#[account(version = 1, seeds = [SEED, authority: Address])]
pub struct NamesAFieldBump {
    pub bump: u8,
    pub count: WireU64,
}

#[derive(Clone, Copy)]
#[repr(C)]
#[account(version = 1, seeds = [SEED, authority: Address])]
pub struct NamesAFieldSeeds {
    pub seeds: WireU64,
}

fn main() {}
