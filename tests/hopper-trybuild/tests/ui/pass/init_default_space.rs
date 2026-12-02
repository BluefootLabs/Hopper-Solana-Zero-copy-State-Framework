use hopper::prelude::*;

// A layout with no tail is one size for every account, so `init` needs no
// `space`: the field allocates `Counter::LEN`.
#[derive(Clone, Copy)]
#[repr(C)]
#[account(discriminator = 1, version = 1)]
pub struct Counter {
    pub count: WireU64,
}

#[derive(Accounts)]
pub struct Open<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,

    #[account(init, payer = payer)]
    pub counter: InitAccount<'info, Counter>,

    pub system_program: Program<'info, System>,
}

// Stating it still works, and is how a larger allocation is asked for.
#[derive(Accounts)]
pub struct OpenWithRoom<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,

    #[account(init, payer = payer, space = Counter::LEN + 64)]
    pub counter: InitAccount<'info, Counter>,

    pub system_program: Program<'info, System>,
}

const _: () = assert!(
    <Counter as hopper::hopper_runtime::layout::FixedSpace>::SPACE == Counter::LEN,
    "the default allocation is the layout's length"
);

fn main() {}
