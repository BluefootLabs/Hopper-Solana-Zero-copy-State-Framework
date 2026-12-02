//! A `hopper_layout!` layout cannot take the discriminator of the layouts
//! that declare seeds either. Its typed view starts at byte 0 and its
//! compatible loads test the discriminator alone, so under that byte it
//! would load a seeded account and cover the seeds it stores.

use hopper::prelude::*;

hopper::hopper_layout! {
    pub struct Ledger, disc = 0x5D, version = 1 {
        balance: WireU64 = 8,
    }
}

fn main() {}
