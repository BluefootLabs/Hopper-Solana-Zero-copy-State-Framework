#![cfg(feature = "proc-macros")]

hopper::declare_program!(old, "audit/whirlpool-wire-2026-12-11/historical-idl.json");
hopper::declare_program!(now, "audit/whirlpool-wire-2026-12-11/current-idl.json");

#[test]
fn the_subscribers_trade_fields_encode_to_the_original_mainnet_log() {
    let event = now::events::Traded {
        whirlpool: &hopper::address!("7vWRTPPBq3aNaJZsrfterTz1BSjht4YSHBXJwnbuV6SC"),
        a_to_b: true,
        pre_sqrt_price: 1_180_822_891_908_065_647_011,
        post_sqrt_price: 1_179_684_540_370_329_916_552,
        input_amount: 221_378,
        output_amount: 897_181_738,
        input_transfer_fee: 0,
        output_transfer_fee: 0,
        lp_fee: 1_927,
        protocol_fee: 287,
    };
    let mut wire = [0; now::events::Traded::WIRE_LEN];
    event.encode_into(&mut wire).unwrap();
    assert_eq!(
        &wire,
        include_bytes!("../audit/whirlpool-wire-2026-12-11/traded.bin")
    );
}

// The pool kept its address and discriminator while its reward authority
// storage acquired a different meaning. The slot selects the schema.
macro_rules! round_trip {
    ($schema:ident, $seed:ident, $wire:expr) => {{
        let pool = $schema::accounts::Whirlpool::from_bytes($wire).unwrap();
        let fields = $schema::writes::Whirlpool {
            whirlpools_config: &pool.whirlpools_config,
            whirlpool_bump: &pool.whirlpool_bump,
            tick_spacing: pool.tick_spacing.get(),
            $seed: &pool.$seed,
            fee_rate: pool.fee_rate.get(),
            protocol_fee_rate: pool.protocol_fee_rate.get(),
            liquidity: pool.liquidity.get(),
            sqrt_price: pool.sqrt_price.get(),
            tick_current_index: pool.tick_current_index.get(),
            protocol_fee_owed_a: pool.protocol_fee_owed_a.get(),
            protocol_fee_owed_b: pool.protocol_fee_owed_b.get(),
            token_mint_a: &pool.token_mint_a,
            token_vault_a: &pool.token_vault_a,
            fee_growth_global_a: pool.fee_growth_global_a.get(),
            token_mint_b: &pool.token_mint_b,
            token_vault_b: &pool.token_vault_b,
            fee_growth_global_b: pool.fee_growth_global_b.get(),
            reward_last_updated_timestamp: pool.reward_last_updated_timestamp.get(),
            reward_infos: &pool.reward_infos,
        };
        let mut copy = [0; 653];
        fields.initialize(&mut copy).unwrap();
        assert_eq!(&copy, $wire);
        pool
    }};
}

#[test]
fn both_deployed_whirlpool_layouts_round_trip_with_their_own_schema() {
    let old = round_trip!(
        old,
        tick_spacing_seed,
        include_bytes!("../audit/whirlpool-wire-2026-12-11/historical.bin")
    );
    let new = round_trip!(
        now,
        fee_tier_index_seed,
        include_bytes!("../audit/whirlpool-wire-2026-12-11/current.bin")
    );
    assert_eq!(old.token_mint_a, new.token_mint_a);
    assert_eq!(old.token_mint_b, new.token_mint_b);
    assert_eq!(old.tick_spacing.get(), new.tick_spacing.get());
    assert_eq!(old.reward_infos[0].authority, old.reward_infos[1].authority);
    assert_ne!(
        old.reward_infos[1].authority.as_array(),
        &new.reward_infos[1].extension
    );
}
