//! A layout with no header is loaded only at the length of one of its
//! revisions, with its tag last, and `realloc` moves no tag. The derive
//! refuses the pair when the program builds and names the growth that
//! does: a generated paid setter or `grow_paid_by`.

use hopper::prelude::*;

pub const SEED: &[u8] = b"slip";

#[account(tag0, seeds = [SEED, keeper: Address])]
pub struct Slip {
    pub calls: u64,
    #[since(2)]
    pub class: u8,
}

#[derive(Accounts)]
pub struct Grow<'info> {
    #[account(mut)]
    pub keeper: Signer<'info>,

    #[account(
        seeds = [SEED, keeper],
        realloc = Slip::NEWEST_LEN,
        realloc_payer = keeper,
        realloc_zero = true
    )]
    pub slip: StateMut<'info, Slip>,

    pub system_program: Program<'info, System>,
}

fn main() {}
