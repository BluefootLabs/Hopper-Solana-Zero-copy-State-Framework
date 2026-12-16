#[test]
#[ignore = "requires HOPPER_TREASURY_FIXTURE_SBF"]
fn zero_filled_regrowth() {
    let t = Treasury::new();
    let (flow, _) = run_to_creation(&t, MEMBER_FIELDS);
    assert_eq!(flow.proposal.data.len(), 146);
    for at in 107..146 {
        let mut f = clone(&flow);
        f.proposal.data[at..].fill(0);
        let approve = vote(&t, &f, MEMBER_TWO);
        if approve.raw_result.is_err() {
            assert_eq!(approve.raw_result, Err(InstructionError::InvalidSeeds));
            assert_eq!(account(&approve, &t.proposal.0), f.proposal);
        }
        println!(
            "regrowth {}",
            serde_json::json!({
                "at":at,"result":format!("{:?}",approve.raw_result),
                "cu":approve.compute_units_consumed
            })
        );
    }
}
