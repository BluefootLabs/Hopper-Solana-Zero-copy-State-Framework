use hopper::prelude::*;

#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 96, indexed(field = units, lanes = 4))]
pub struct StockPage {
    pub units: [WireU64; 16],
}
