#![cfg_attr(target_os = "solana", no_std)]

use hopper::prelude::*;

hopper::nostd_runtime!();
hopper::declare_program!(orca, "idl/current.json");

#[program]
mod subscriber_probe {
    use super::*;

    #[instruction(0)]
    #[allow(clippy::too_many_arguments)]
    pub fn trade(
        _ctx: &mut Context,
        whirlpool: Address,
        a_to_b: bool,
        pre_sqrt_price: u128,
        post_sqrt_price: u128,
        input_amount: u64,
        output_amount: u64,
        input_transfer_fee: u64,
        output_transfer_fee: u64,
        lp_fee: u64,
        protocol_fee: u64,
    ) -> ProgramResult {
        let event = orca::events::Traded {
            whirlpool: &whirlpool,
            a_to_b,
            pre_sqrt_price,
            post_sqrt_price,
            input_amount,
            output_amount,
            input_transfer_fee,
            output_transfer_fee,
            lp_fee,
            protocol_fee,
        };
        event.emit(&mut [0; orca::events::Traded::WIRE_LEN])
    }
}
